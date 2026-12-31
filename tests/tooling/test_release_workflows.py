import os
import re
import shutil
import subprocess
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def _checkout_with_blocks(workflow_text: str) -> list[dict[str, str]]:
    """Return active key/value mappings from each actions/checkout step's `with:` block."""
    blocks: list[dict[str, str]] = []
    lines = workflow_text.splitlines()
    index = 0
    while index < len(lines):
        line = lines[index]
        match = re.match(r"^(\s*)(?:-\s+)?uses:\s*actions/checkout@", line)
        if not match:
            index += 1
            continue
        # Sibling keys (`with:`) sit at the same column as `uses:` (or +2 after `- uses:`).
        key_indent = len(match.group(1)) + (2 if line.lstrip().startswith("-") else 0)
        index += 1
        values: dict[str, str] = {}
        while index < len(lines):
            cur = lines[index]
            stripped = cur.strip()
            if not stripped or stripped.startswith("#"):
                index += 1
                continue
            indent = len(cur) - len(cur.lstrip(" "))
            if indent < key_indent or re.match(r"^\s*-\s+", cur):
                break
            if stripped == "with:":
                with_indent = indent
                index += 1
                while index < len(lines):
                    wline = lines[index]
                    wstripped = wline.strip()
                    if not wstripped or wstripped.startswith("#"):
                        index += 1
                        continue
                    windent = len(wline) - len(wline.lstrip(" "))
                    if windent <= with_indent:
                        break
                    kv = re.match(r"^([A-Za-z0-9_-]+):\s*(.*)$", wstripped)
                    if kv:
                        val = re.sub(r"\s+#.*$", "", kv.group(2)).strip().strip("'\"")
                        values[kv.group(1)] = val
                    index += 1
                continue
            index += 1
        blocks.append(values)
    return blocks


def _extract_wait_action_script(action_text: str) -> str:
    marker = "        script: |\n"
    after = action_text.split(marker, 1)[1]
    lines: list[str] = []
    for line in after.splitlines():
        if line == "":
            lines.append("")
        elif line.startswith("          "):
            lines.append(line[10:])
        else:
            break
    return "\n".join(lines)


def _job_block(workflow_text: str, job_id: str) -> str:
    marker = f"\n  {job_id}:\n"
    after = workflow_text.split(marker, 1)[1]
    match = re.search(r"\n  [a-z0-9_-]+:\n", after)
    return after[: match.start()] if match else after


class ReleaseWorkflowPerformanceAndSafetyTest(unittest.TestCase):
    def test_release_full_history_checkouts_are_blobless(self):
        workflows = (
            ".github/workflows/prerelease-binaries.yml",
            ".github/workflows/notarize-macos.yml",
            ".github/workflows/finalize-signed-release.yml",
            ".github/workflows/publish-linux-channels.yml",
        )
        for rel_path in workflows:
            text = (ROOT / rel_path).read_text(encoding="utf-8")
            with self.subTest(workflow=rel_path):
                full_history = [
                    block
                    for block in _checkout_with_blocks(text)
                    if block.get("fetch-depth") == "0"
                ]
                self.assertGreater(
                    len(full_history), 0, f"expected fetch-depth: 0 in {rel_path}"
                )
                for block in full_history:
                    self.assertEqual(
                        block.get("filter"),
                        "blob:none",
                        f"fetch-depth: 0 checkout in {rel_path} must set active filter: blob:none",
                    )

    def test_release_builds_take_no_cargo_cache_and_skip_unused_linux_host_rust(self):
        workflow = (ROOT / ".github/workflows/prerelease-binaries.yml").read_text(
            encoding="utf-8"
        )
        non_comment_lines = [
            line for line in workflow.splitlines() if not line.lstrip().startswith("#")
        ]
        active = "\n".join(non_comment_lines)
        for forbidden in ("cache-key:", "save-cache:", "actions/cache", "Swatinem/rust-cache"):
            self.assertNotIn(forbidden, active)
        for job_id in ("build-proof", "build-desktop"):
            job = _job_block(workflow, job_id)
            self.assertIn(
                "if: runner.os != 'Linux'\n        uses: ./.github/actions/setup-rust",
                job,
                f"{job_id} should skip unused host setup-rust on Linux",
            )

    def test_proof_and_platform_builds_overlap_cleanly(self):
        workflow = (ROOT / ".github/workflows/prerelease-binaries.yml").read_text(
            encoding="utf-8"
        )
        action = (ROOT / ".github/actions/wait-run-artifact/action.yml").read_text(
            encoding="utf-8"
        )
        header = workflow.split("\njobs:\n", 1)[0]
        proof_programs = _job_block(workflow, "proof-programs")
        proof_exports = _job_block(workflow, "proof-exports")
        build_proof = _job_block(workflow, "build-proof")
        build_cli = _job_block(workflow, "build-cli")
        build_desktop = _job_block(workflow, "build-desktop")
        publish = _job_block(workflow, "publish")

        source = _job_block(workflow, "source")
        self.assertIn("github.event.pull_request.head.sha || github.sha", source)
        self.assertIn("ref: refs/heads/main", source)
        self.assertIn("manifest source", source)
        self.assertIn('--tag-object "$object"', source)
        expected_build_ref = "${{ needs.source.outputs.commit }}"
        self.assertIn(expected_build_ref, publish)
        self.assertIn("--write-dir release", publish)
        self.assertIn("git/ref/tags/$TAG", publish)
        for job_id, job_text in (
            ("proof-programs", proof_programs),
            ("proof-exports", proof_exports),
            ("build-proof", build_proof),
            ("build-cli", build_cli),
            ("build-desktop", build_desktop),
        ):
            checkouts = _checkout_with_blocks(job_text)
            self.assertEqual(len(checkouts), 1, f"expected 1 checkout in {job_id}")
            self.assertEqual(
                checkouts[0].get("ref"),
                expected_build_ref,
                f"{job_id} must pin non-tag branch dispatches to github.sha",
            )

        # Only pull_request runs cancel superseded attempts; tags and manual runs never do.
        self.assertIn(
            "cancel-in-progress: ${{ github.event_name == 'pull_request' }}",
            header,
        )
        # Least-privilege permissions: top-level is contents: read only, while
        # build-cli and build-desktop request actions: read for artifact polling.
        self.assertNotIn("actions: read", header)
        self.assertIn("actions: read", build_cli)
        self.assertIn("actions: read", build_desktop)
        self.assertIn('".github/actions/wait-run-artifact/**"', header)

        # proof-programs uploads the checked guest ELFs immediately without running
        # the 13-minute host proof test suite; proof-exports runs both test suites
        # against the same guests, first directly and then via the packaged helper.
        self.assertNotIn("cargo test", proof_programs)
        self.assertIn("name: kassiber-proof-programs", proof_programs)
        self.assertIn("needs: [source, proof-programs]", proof_exports)
        self.assertIn("name: Run, prove and change them", proof_exports)
        self.assertIn("name: Export, open again and change them", proof_exports)
        self.assertIn(
            'KASSIBER_PROOF_PROGRAMS="$PWD/build/proof-programs" cargo test', proof_exports
        )
        self.assertRegex(
            proof_exports,
            r'scripts/build-proof\.sh [^\n]*--programs build/proof-programs\s*\\?\s*'
            r'--output "\$RUNNER_TEMP/proof-bin"',
        )
        self.assertIn(
            'KASSIBER_PROOF_TEST="$RUNNER_TEMP/proof-bin/kassiber-proof"', proof_exports
        )
        self.assertIn(
            'guests/check.sh --helper "$proof"', build_cli
        )

        # build-proof compiles kassiber-proof per OS once guest ELFs are ready.
        self.assertIn("needs: [source, proof-programs]", build_proof)
        self.assertIn(
            "name: kassiber-proof-binary-${{ matrix.triple }}-attempt-${{ github.run_attempt }}",
            build_proof,
        )

        # Both builds start in parallel as soon as the revision is pinned.
        for job in (proof_programs, build_cli, build_desktop):
            self.assertEqual(re.findall(r"^    needs: (.+)$", job, re.MULTILINE), ["source"])

        # build-cli builds kassiber first, then waits for its matching build-proof
        # job (aware of proof-programs as prereq-job), verifies the binary, smokes,
        # packages and uploads the sidecar last.
        self.assertIn("--no-install-recommends cpio rpm", build_cli)
        self.assertLess(
            build_cli.index("name: Build the Rust kassiber binary"),
            build_cli.index("name: Wait for proof program binary"),
        )
        self.assertLess(
            build_cli.index("name: Wait for proof program binary"),
            build_cli.index("name: Download proof program binary"),
        )
        self.assertLess(
            build_cli.index("name: Download proof program binary"),
            build_cli.index("name: Verify proof program binary"),
        )
        self.assertLess(
            build_cli.index("name: Package CLI-only release"),
            build_cli.index("name: Upload desktop sidecar"),
        )
        self.assertIn("prereq-job: Rebuild the proof programs the release signs", build_cli)
        self.assertIn(
            "artifact-ids: ${{ steps.wait_proof.outputs.artifact_id }}",
            build_cli,
        )
        self.assertIn(
            "name: kassiber-desktop-sidecar-${{ matrix.triple }}-attempt-${{ github.run_attempt }}",
            build_cli,
        )

        # build-desktop compiles Rune before waiting for its matching build-cli leg.
        self.assertIn(
            "if: github.event_name != 'pull_request' || github.event.label.name == 'ci-full'",
            build_desktop,
        )
        self.assertIn("timeout-minutes: 90", build_desktop)
        self.assertLess(
            build_desktop.index("name: Build the desktop app"),
            build_desktop.index("name: Wait for desktop CLI sidecar"),
        )
        self.assertLess(
            build_desktop.index("name: Wait for desktop CLI sidecar"),
            build_desktop.index("name: Download desktop CLI sidecar"),
        )
        self.assertIn(
            "artifact-ids: ${{ steps.wait_sidecar.outputs.artifact_id }}",
            build_desktop,
        )
        self.assertIn("digest-mismatch: error", build_cli)
        self.assertIn("digest-mismatch: error", build_desktop)
        # Composite action exposes the exact output name callers reference.
        self.assertIn("\n  artifact_id:\n", action)

        # Every build-cli proof_job matches a real build-proof matrix job name, and
        # every build-desktop cli_job matches a real build-cli matrix job name.
        proof_labels = re.findall(r"^\s+-\s+label:\s+(.+)$", build_proof, re.MULTILINE)
        expected_proof_jobs = {f"Build {label.strip()} proof program" for label in proof_labels}
        cli_proof_jobs = set(
            re.findall(r"^\s+proof_job:\s+(.+)$", build_cli, re.MULTILINE)
        )
        self.assertEqual(cli_proof_jobs, expected_proof_jobs)

        cli_labels = re.findall(r"^\s+-\s+label:\s+(.+)$", build_cli, re.MULTILINE)
        expected_cli_jobs = {f"Build {label.strip()} CLI" for label in cli_labels}
        desktop_cli_jobs = set(
            re.findall(r"^\s+cli_job:\s+(.+)$", build_desktop, re.MULTILINE)
        )
        self.assertEqual(desktop_cli_jobs, expected_cli_jobs)

        # publish gates on every build and proof verification job.
        for required_need in (
            "- build-cli",
            "- build-proof",
            "- build-desktop",
            "- proof-programs",
            "- proof-exports",
        ):
            self.assertIn(required_need, publish)

    @unittest.skipUnless(shutil.which("node"), "node is required to execute the wait script")
    def test_wait_run_artifact_action_handles_prereqs_reruns_and_api_errors(self):
        action = (ROOT / ".github/actions/wait-run-artifact/action.yml").read_text(
            encoding="utf-8"
        )
        script = _extract_wait_action_script(action)
        harness = r"""
const AsyncFunction = Object.getPrototypeOf(async function () {}).constructor;
const script = process.env.WAIT_SCRIPT;
const fn = new AsyncFunction('github', 'context', 'core', 'setTimeout', script);

let fakeNow = Date.parse('2026-12-25T11:00:00Z');
Date.now = () => fakeNow;

async function runCase({
  jobsByAttempt,
  jobsByAttemptSeq,
  jobsSeq,
  artifactsSeq,
  errorsSeq = [],
  attempt = '2',
  targetJob = 'Build Linux x86_64 CLI',
  prereqJob = '',
  artifactPrefix = 'kassiber-desktop-sidecar-x86_64-unknown-linux-gnu-attempt-',
  timeoutMinutes = '50',
}) {
  fakeNow = Date.parse('2026-12-25T11:00:00Z');
  let poll = 0;
  const outputs = {};
  const failed = [];
  const warnings = [];
  const listJobs = Symbol('listJobs');
  const listArtifacts = Symbol('listArtifacts');
  const github = {
    paginate: async (endpoint, params) => {
      if (errorsSeq[poll]) throw errorsSeq[poll];
      if (endpoint === listJobs) {
        if (jobsByAttemptSeq) {
          const table = jobsByAttemptSeq[Math.min(poll, jobsByAttemptSeq.length - 1)];
          return table[params.attempt_number] ?? [];
        }
        if (jobsByAttempt) return jobsByAttempt[params.attempt_number] ?? [];
        return jobsSeq[Math.min(poll, jobsSeq.length - 1)];
      }
      if (endpoint === listArtifacts) return artifactsSeq[Math.min(poll, artifactsSeq.length - 1)];
      throw new Error('unexpected endpoint');
    },
    rest: {
      actions: {
        listJobsForWorkflowRunAttempt: listJobs,
        listWorkflowRunArtifacts: listArtifacts,
      },
    },
  };
  const core = {
    info: () => {},
    warning: (msg) => { warnings.push(msg); },
    setOutput: (k, v) => { outputs[k] = v; },
    setFailed: (msg) => { failed.push(msg); },
  };
  const fastTimeout = (cb, ms = 30_000) => {
    poll += 1;
    fakeNow += ms;
    if (poll > 200) throw new Error('infinite poll loop');
    cb();
  };
  process.env.GITHUB_RUN_ATTEMPT = attempt;
  process.env.TARGET_JOB = targetJob;
  process.env.PREREQ_JOB = prereqJob;
  process.env.ARTIFACT_PREFIX = artifactPrefix;
  process.env.TIMEOUT_MINUTES = timeoutMinutes;
  await fn(github, { repo: { owner: 'o', repo: 'r' }, runId: 1 }, core, fastTimeout);
  return { outputs, failed, warnings, polls: poll };
}

(async () => {
  const prefix = 'kassiber-desktop-sidecar-x86_64-unknown-linux-gnu-attempt-';

  // 1. Normal arrival after one poll while target job is running.
  let r = await runCase({
    jobsSeq: [[{ name: 'Build Linux x86_64 CLI', started_at: '2026-12-25T10:00:00Z', conclusion: null }]],
    artifactsSeq: [
      [],
      [{ id: 42, name: `${prefix}2`, created_at: '2026-12-25T10:12:00Z', expired: false }],
    ],
  });
  if (r.outputs.artifact_id !== '42' || r.failed.length) {
    throw new Error('normal arrival failed: ' + JSON.stringify(r));
  }

  // 2. Full re-run ignores stale attempt-1 artifact even when its ID is higher.
  r = await runCase({
    jobsSeq: [[{ name: 'Build Linux x86_64 CLI', started_at: '2026-12-25T11:00:00Z', conclusion: null }]],
    artifactsSeq: [
      [{ id: 500, name: `${prefix}1`, created_at: '2026-12-25T10:12:00Z', expired: false }],
      [
        { id: 500, name: `${prefix}1`, created_at: '2026-12-25T10:12:00Z', expired: false },
        { id: 99, name: `${prefix}2`, created_at: '2026-12-25T11:10:00Z', expired: false },
      ],
    ],
  });
  if (r.outputs.artifact_id !== '99' || r.failed.length) {
    throw new Error('full rerun failed: ' + JSON.stringify(r));
  }

  // 3. Failed-jobs re-run immediately reuses already-succeeded attempt-1 CLI leg
  // when present in attempt 2's job list.
  r = await runCase({
    jobsSeq: [[{ name: 'Build Linux x86_64 CLI', started_at: '2026-12-25T10:00:00Z', conclusion: 'success' }]],
    artifactsSeq: [[{ id: 10, name: `${prefix}1`, created_at: '2026-12-25T10:12:00Z', expired: false }]],
  });
  if (r.outputs.artifact_id !== '10' || r.failed.length || r.polls !== 0) {
    throw new Error('failed-jobs rerun failed: ' + JSON.stringify(r));
  }

  // 4. Failed-jobs re-run falls back to earlier attempt after two consecutive
  // misses when attempt 2 omits the previously succeeded target job.
  r = await runCase({
    jobsByAttempt: {
      2: [{ name: 'Build Linux desktop preview', started_at: '2026-12-25T11:00:00Z', conclusion: null }],
      1: [{ name: 'Build Linux x86_64 CLI', started_at: '2026-12-25T10:00:00Z', conclusion: 'success' }],
    },
    artifactsSeq: [[{ id: 15, name: `${prefix}1`, created_at: '2026-12-25T10:12:00Z', expired: false }]],
  });
  if (r.outputs.artifact_id !== '15' || r.failed.length || r.polls !== 1) {
    throw new Error('earlier-attempt fallback failed: ' + JSON.stringify(r));
  }

  // 5. Full re-run where attempt 2's job registers after 1 poll does NOT pick
  // up attempt 1's stale artifact on poll 0.
  r = await runCase({
    jobsByAttemptSeq: [
      {
        2: [{ name: 'Build Linux desktop preview', started_at: '2026-12-25T11:00:00Z', conclusion: null }],
        1: [{ name: 'Build Linux x86_64 CLI', started_at: '2026-12-25T10:00:00Z', conclusion: 'success' }],
      },
      {
        2: [{ name: 'Build Linux x86_64 CLI', started_at: '2026-12-25T11:00:05Z', conclusion: null }],
        1: [{ name: 'Build Linux x86_64 CLI', started_at: '2026-12-25T10:00:00Z', conclusion: 'success' }],
      },
    ],
    artifactsSeq: [
      [{ id: 15, name: `${prefix}1`, created_at: '2026-12-25T10:12:00Z', expired: false }],
      [
        { id: 15, name: `${prefix}1`, created_at: '2026-12-25T10:12:00Z', expired: false },
        { id: 88, name: `${prefix}2`, created_at: '2026-12-25T11:15:00Z', expired: false },
      ],
    ],
  });
  if (r.outputs.artifact_id !== '88' || r.failed.length || r.polls !== 1) {
    throw new Error('full rerun lag guard failed: ' + JSON.stringify(r));
  }

  // 6. Prerequisite job still running in attempt 1 -> waits without failing,
  // then picks up target job once prereq finishes.
  const proofPrefix = 'kassiber-proof-binary-x86_64-unknown-linux-gnu-attempt-';
  r = await runCase({
    attempt: '1',
    targetJob: 'Build Linux x86_64 proof program',
    prereqJob: 'Rebuild the proof programs the release signs',
    artifactPrefix: proofPrefix,
    jobsSeq: [
      [{ name: 'Rebuild the proof programs the release signs', started_at: '2026-12-25T10:00:00Z', conclusion: null }],
      [
        { name: 'Rebuild the proof programs the release signs', started_at: '2026-12-25T10:00:00Z', conclusion: 'success' },
        { name: 'Build Linux x86_64 proof program', started_at: '2026-12-25T10:07:00Z', conclusion: 'success' },
      ],
    ],
    artifactsSeq: [
      [],
      [{ id: 301, name: `${proofPrefix}1`, created_at: '2026-12-25T10:20:00Z', expired: false }],
    ],
  });
  if (r.outputs.artifact_id !== '301' || r.failed.length || r.polls !== 1) {
    throw new Error('prereq waiting case failed: ' + JSON.stringify(r));
  }

  // 7. Prerequisite job fails -> fails fast on poll 0.
  r = await runCase({
    attempt: '1',
    targetJob: 'Build Linux x86_64 proof program',
    prereqJob: 'Rebuild the proof programs the release signs',
    artifactPrefix: proofPrefix,
    jobsSeq: [
      [{ name: 'Rebuild the proof programs the release signs', started_at: '2026-12-25T10:00:00Z', conclusion: 'failure' }],
    ],
    artifactsSeq: [[]],
  });
  if (!r.failed[0]?.includes('ended (failure)') || r.polls !== 0) {
    throw new Error('prereq failure case failed: ' + JSON.stringify(r));
  }

  // 8. Prerequisite job ran and succeeded in attempt 2 (full re-run) -> never
  // falls back to attempt 1's target job even across multiple misses.
  r = await runCase({
    attempt: '2',
    targetJob: 'Build Linux x86_64 proof program',
    prereqJob: 'Rebuild the proof programs the release signs',
    artifactPrefix: proofPrefix,
    jobsByAttemptSeq: [
      {
        2: [{ name: 'Rebuild the proof programs the release signs', started_at: '2026-12-25T11:00:00Z', conclusion: 'success' }],
        1: [{ name: 'Build Linux x86_64 proof program', started_at: '2026-12-25T10:07:00Z', conclusion: 'success' }],
      },
      {
        2: [{ name: 'Rebuild the proof programs the release signs', started_at: '2026-12-25T11:00:00Z', conclusion: 'success' }],
        1: [{ name: 'Build Linux x86_64 proof program', started_at: '2026-12-25T10:07:00Z', conclusion: 'success' }],
      },
      {
        2: [
          { name: 'Rebuild the proof programs the release signs', started_at: '2026-12-25T11:00:00Z', conclusion: 'success' },
          { name: 'Build Linux x86_64 proof program', started_at: '2026-12-25T11:07:00Z', conclusion: 'success' },
        ],
        1: [{ name: 'Build Linux x86_64 proof program', started_at: '2026-12-25T10:07:00Z', conclusion: 'success' }],
      },
    ],
    artifactsSeq: [
      [{ id: 301, name: `${proofPrefix}1`, created_at: '2026-12-25T10:20:00Z', expired: false }],
      [{ id: 301, name: `${proofPrefix}1`, created_at: '2026-12-25T10:20:00Z', expired: false }],
      [
        { id: 301, name: `${proofPrefix}1`, created_at: '2026-12-25T10:20:00Z', expired: false },
        { id: 302, name: `${proofPrefix}2`, created_at: '2026-12-25T11:20:00Z', expired: false },
      ],
    ],
  });
  if (r.outputs.artifact_id !== '302' || r.failed.length || r.polls !== 2) {
    throw new Error('prereq full-rerun isolation failed: ' + JSON.stringify(r));
  }

  // 9. Matching target job fails -> fails fast on poll 0.
  r = await runCase({
    jobsSeq: [[{ name: 'Build Linux x86_64 CLI', started_at: '2026-12-25T10:00:00Z', conclusion: 'failure' }]],
    artifactsSeq: [[]],
  });
  if (!r.failed[0]?.includes('ended (failure)') || r.polls !== 0) {
    throw new Error('target failure case failed: ' + JSON.stringify(r));
  }

  // 10a. Permission HTTP 403 -> fails immediately instead of looping.
  r = await runCase({
    jobsSeq: [[]],
    artifactsSeq: [[]],
    errorsSeq: [Object.assign(new Error('Resource not accessible'), { status: 403 })],
  });
  if (!r.failed[0]?.includes('403') || r.polls !== 0) {
    throw new Error('permanent 403 case failed: ' + JSON.stringify(r));
  }

  // 10b. Rate-limit HTTP 403 -> warns and retries instead of failing fast.
  r = await runCase({
    jobsSeq: [
      [],
      [{ name: 'Build Linux x86_64 CLI', started_at: '2026-12-25T10:00:00Z', conclusion: 'success' }],
    ],
    artifactsSeq: [
      [],
      [{ id: 66, name: `${prefix}2`, created_at: '2026-12-25T10:15:00Z', expired: false }],
    ],
    errorsSeq: [
      Object.assign(new Error('API rate limit exceeded'), {
        status: 403,
        response: { status: 403, headers: { 'x-ratelimit-remaining': '0' } },
      }),
    ],
  });
  if (r.outputs.artifact_id !== '66' || r.warnings.length !== 1 || r.failed.length) {
    throw new Error('rate-limit 403 retry case failed: ' + JSON.stringify(r));
  }

  // 11. Transient HTTP 502 retries and succeeds on next poll.
  r = await runCase({
    jobsSeq: [
      [],
      [{ name: 'Build Linux x86_64 CLI', started_at: '2026-12-25T10:00:00Z', conclusion: 'success' }],
    ],
    artifactsSeq: [
      [],
      [{ id: 77, name: `${prefix}2`, created_at: '2026-12-25T10:15:00Z', expired: false }],
    ],
    errorsSeq: [Object.assign(new Error('Bad Gateway'), { status: 502 })],
  });
  if (r.outputs.artifact_id !== '77' || r.warnings.length !== 1 || r.failed.length) {
    throw new Error('transient 502 case failed: ' + JSON.stringify(r));
  }

  // 12. Failed producer is rejected even if an artifact exists after its start.
  r = await runCase({
    jobsSeq: [[{ name: 'Build Linux x86_64 CLI', started_at: '2026-12-25T10:00:00Z', conclusion: 'failure' }]],
    artifactsSeq: [[{ id: 81, name: `${prefix}2`, created_at: '2026-12-25T10:12:00Z', expired: false }]],
  });
  if (!r.failed[0]?.includes('ended (failure)') || r.outputs.artifact_id || r.polls !== 0) {
    throw new Error('failed producer with artifact must fail fast: ' + JSON.stringify(r));
  }

  // 13. Carried-forward succeeded producer rejects a newer artifact created
  // outside its [started_at, completed_at] window (e.g. an intervening failed attempt).
  r = await runCase({
    attempt: '3',
    jobsSeq: [[{
      name: 'Build Linux x86_64 CLI',
      started_at: '2026-12-25T10:00:00Z',
      completed_at: '2026-12-25T10:15:00Z',
      conclusion: 'success',
    }]],
    artifactsSeq: [[
      { id: 10, name: `${prefix}1`, created_at: '2026-12-25T10:14:00Z', expired: false },
      { id: 20, name: `${prefix}2`, created_at: '2026-12-25T10:30:00Z', expired: false },
    ]],
  });
  if (r.outputs.artifact_id !== '10' || r.failed.length || r.polls !== 0) {
    throw new Error('completed_at window guard failed: ' + JSON.stringify(r));
  }

  // 14. Producer succeeded without publishing an artifact -> fails after 2 min.
  r = await runCase({
    jobsSeq: [[{
      name: 'Build Linux x86_64 CLI',
      started_at: '2026-12-25T10:00:00Z',
      completed_at: '2026-12-25T10:15:00Z',
      conclusion: 'success',
    }]],
    artifactsSeq: [[]],
  });
  if (!r.failed[0]?.includes('succeeded without publishing') || r.polls !== 4) {
    throw new Error('after-success deadline failed: ' + JSON.stringify(r));
  }

  // 15. Missing target job fails after 5 min.
  r = await runCase({
    attempt: '1',
    jobsSeq: [[]],
    artifactsSeq: [[]],
  });
  if (!r.failed[0]?.includes('appeared in this run attempt') || r.polls !== 10) {
    throw new Error('missing-job deadline failed: ' + JSON.stringify(r));
  }

  // 16. Overall timeout-minutes deadline triggers when job stays in progress.
  r = await runCase({
    attempt: '1',
    timeoutMinutes: '2',
    jobsSeq: [[{ name: 'Build Linux x86_64 CLI', started_at: '2026-12-25T10:00:00Z', conclusion: null }]],
    artifactsSeq: [[]],
  });
  if (!r.failed[0]?.includes('Timed out after 2m') || r.polls !== 4) {
    throw new Error('overall timeout deadline failed: ' + JSON.stringify(r));
  }
})();
"""
        node = shutil.which("node")
        self.assertIsNotNone(node)
        completed = subprocess.run(
            [node, "-e", harness],
            env={"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "WAIT_SCRIPT": script},
            capture_output=True,
            text=True,
            timeout=15,
        )
        self.assertEqual(
            completed.returncode,
            0,
            f"wait script test failed:\nstdout:\n{completed.stdout}\nstderr:\n{completed.stderr}",
        )


if __name__ == "__main__":
    unittest.main()
