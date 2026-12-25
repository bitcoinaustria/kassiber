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


def _extract_wait_sidecar_script(workflow_text: str) -> str:
    marker = "      - name: Wait for desktop CLI sidecar\n"
    section = workflow_text.split(marker, 1)[1]
    script_marker = "          script: |\n"
    after = section.split(script_marker, 1)[1]
    lines: list[str] = []
    for line in after.splitlines():
        if line == "":
            lines.append("")
        elif line.startswith("            "):
            lines.append(line[12:])
        else:
            break
    return "\n".join(lines)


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
        build_desktop = workflow.split("\n  build-desktop:\n", 1)[1].split(
            "\n  publish:\n", 1
        )[0]
        self.assertIn(
            "if: runner.os != 'Linux'\n        uses: ./.github/actions/setup-rust",
            build_desktop,
        )

    def test_desktop_builds_overlap_cli_and_bind_sidecar_by_attempt_and_id(self):
        workflow = (ROOT / ".github/workflows/prerelease-binaries.yml").read_text(
            encoding="utf-8"
        )
        build_cli = workflow.split("\n  build-cli:\n", 1)[1].split(
            "\n  build-desktop:\n", 1
        )[0]
        build_desktop = workflow.split("\n  build-desktop:\n", 1)[1].split(
            "\n  publish:\n", 1
        )[0]

        header = workflow.split("\njobs:\n", 1)[0]
        self.assertIn("actions: read", header)

        # CLI packaging finishes before the sidecar upload so a failed CLI
        # package step cannot leave a mismatched sidecar on a partial re-run.
        self.assertLess(
            build_cli.index("name: Package CLI-only release"),
            build_cli.index("name: Upload desktop sidecar"),
        )
        self.assertIn(
            "name: kassiber-desktop-sidecar-${{ matrix.triple }}-attempt-${{ github.run_attempt }}",
            build_cli,
        )

        # build-desktop runs alongside build-cli with the same PR label gate and
        # enough job timeout to cover both compilation and the wait step.
        self.assertNotIn("needs:\n      - build-cli", build_desktop)
        # Jobs that still wait for another one are not in the list the wait
        # step reads. Both jobs start together, or it gives up too early.
        needs = re.compile(r"^    needs: (.+)$", re.MULTILINE)
        self.assertEqual(needs.findall(build_cli), ["proof-programs"])
        self.assertEqual(needs.findall(build_desktop), ["proof-programs"])
        self.assertIn(
            "if: github.event_name != 'pull_request' || github.event.label.name == 'ci-full'",
            build_desktop,
        )
        self.assertIn("timeout-minutes: 90", build_desktop)

        # Desktop compiles Rune before waiting for and downloading the sidecar.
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
        self.assertIn("digest-mismatch: error", build_desktop)

        # Every build-desktop cli_job matches a real build-cli matrix job name.
        cli_labels = re.findall(r"^\s+-\s+label:\s+(.+)$", build_cli, re.MULTILINE)
        expected_cli_jobs = {f"Build {label.strip()} CLI" for label in cli_labels}
        desktop_cli_jobs = set(
            re.findall(r"^\s+cli_job:\s+(.+)$", build_desktop, re.MULTILINE)
        )
        self.assertEqual(desktop_cli_jobs, expected_cli_jobs)

    @unittest.skipUnless(shutil.which("node"), "node is required to execute the wait script")
    def test_wait_sidecar_script_handles_reruns_and_api_errors(self):
        workflow = (ROOT / ".github/workflows/prerelease-binaries.yml").read_text(
            encoding="utf-8"
        )
        script = _extract_wait_sidecar_script(workflow)
        harness = r"""
const AsyncFunction = Object.getPrototypeOf(async function () {}).constructor;
const script = process.env.WAIT_SCRIPT;
const fn = new AsyncFunction('github', 'context', 'core', 'setTimeout', script);

async function runCase({ jobsByAttempt, jobsSeq, artifactsSeq, errorsSeq = [], attempt = '2' }) {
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
  const fastTimeout = (cb) => { poll += 1; cb(); };
  process.env.GITHUB_RUN_ATTEMPT = attempt;
  process.env.CLI_JOB = 'Build Linux x86_64 CLI';
  process.env.ARTIFACT_PREFIX = 'kassiber-desktop-sidecar-x86_64-unknown-linux-gnu-attempt-';
  await fn(github, { repo: { owner: 'o', repo: 'r' }, runId: 1 }, core, fastTimeout);
  return { outputs, failed, warnings, polls: poll };
}

(async () => {
  const prefix = 'kassiber-desktop-sidecar-x86_64-unknown-linux-gnu-attempt-';

  // 1. Normal arrival after one poll while CLI job is running.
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

  // 4. Failed-jobs re-run falls back to earlier attempt when attempt 2 omits
  // the previously succeeded CLI job.
  r = await runCase({
    jobsByAttempt: {
      2: [{ name: 'Build Linux desktop preview', started_at: '2026-12-25T11:00:00Z', conclusion: null }],
      1: [{ name: 'Build Linux x86_64 CLI', started_at: '2026-12-25T10:00:00Z', conclusion: 'success' }],
    },
    artifactsSeq: [[{ id: 15, name: `${prefix}1`, created_at: '2026-12-25T10:12:00Z', expired: false }]],
  });
  if (r.outputs.artifact_id !== '15' || r.failed.length || r.polls !== 0) {
    throw new Error('earlier-attempt fallback failed: ' + JSON.stringify(r));
  }

  // 5. Matching CLI job fails -> fails fast on poll 0.
  r = await runCase({
    jobsSeq: [[{ name: 'Build Linux x86_64 CLI', started_at: '2026-12-25T10:00:00Z', conclusion: 'failure' }]],
    artifactsSeq: [[]],
  });
  if (!r.failed[0]?.includes('ended (failure)') || r.polls !== 0) {
    throw new Error('cli failure case failed: ' + JSON.stringify(r));
  }

  // 6. Permanent HTTP 403 -> fails immediately instead of looping.
  r = await runCase({
    jobsSeq: [[]],
    artifactsSeq: [[]],
    errorsSeq: [Object.assign(new Error('Resource not accessible'), { status: 403 })],
  });
  if (!r.failed[0]?.includes('403') || r.polls !== 0) {
    throw new Error('permanent 403 case failed: ' + JSON.stringify(r));
  }

  // 7. Transient HTTP 502 retries and succeeds on next poll.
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
})();
"""
        node = shutil.which("node")
        self.assertIsNotNone(node)
        completed = subprocess.run(
            [node, "-e", harness],
            env={"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "WAIT_SCRIPT": script},
            capture_output=True,
            text=True,
        )
        self.assertEqual(
            completed.returncode,
            0,
            f"wait script test failed:\nstdout:\n{completed.stdout}\nstderr:\n{completed.stderr}",
        )


if __name__ == "__main__":
    unittest.main()
