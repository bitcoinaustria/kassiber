import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
DATA_SCRIPT = ROOT / "scripts/macos-kassiber-data.sh"
BUILD_SCRIPT = ROOT / "scripts/build-macos-arm64-app.sh"
APP_ID = "at.bitcoinaustria.kassiber"


def _write_executable(path: Path, body: str) -> None:
    path.write_text(body, encoding="utf-8")
    path.chmod(0o755)


class MacosSnapshotScriptStructureTest(unittest.TestCase):
    def test_data_script_usage_and_process_rules(self):
        text = DATA_SCRIPT.read_text(encoding="utf-8")
        self.assertIn("$0 check", text)
        self.assertNotIn("-m kassiber", text)
        self.assertNotIn("~/.codex/config.toml", text)
        self.assertNotIn("before building", text)
        self.assertIn("kassiber operator lock && kassiber operator stop", text)
        self.assertIn("fingerprint.sha256", text)

    def test_build_script_fails_closed_on_backup_and_checks_install_early(self):
        text = BUILD_SCRIPT.read_text(encoding="utf-8")
        # Early install check happens before the Rust build.
        early_check_pos = text.index('require_install_target_closed "$INSTALL_TARGET"')
        rust_build_pos = text.index('scripts/build-rust-cli.sh')
        self.assertLess(early_check_pos, rust_build_pos)
        # Failed post-build snapshot exits non-zero instead of continuing to --install.
        self.assertIn('exit "$rc"', text)
        self.assertNotIn("Backup: FAILED", text)
        # Warns about lingering sidecars from the replaced bundle after --install.
        self.assertIn('warn_running_from_installed "$installed"', text)


@unittest.skipUnless(sys.platform == "darwin", "macOS-only snapshot helper")
class MacosSnapshotScriptBehaviorTest(unittest.TestCase):
    def setUp(self):
        # Use /tmp directly so tests also work inside sandboxes where $TMPDIR is restricted.
        self._tmp = tempfile.TemporaryDirectory(prefix="kassiber-snap-test-", dir="/tmp")
        self.root = Path(self._tmp.name).resolve()
        self.home = self.root / "home"
        self.home.mkdir()
        self.state_root = self.home / "Library/Application Support" / APP_ID
        self.state_root.mkdir(parents=True)
        self.snap_dir = self.root / "snapshots"
        self.stub_bin = self.root / "stub-bin"
        self.stub_bin.mkdir()
        self._install_empty_ps_stub()

    def tearDown(self):
        self._tmp.cleanup()

    def _install_empty_ps_stub(self):
        _write_executable(
            self.stub_bin / "ps",
            "#!/usr/bin/env bash\nexit 0\n",
        )
        _write_executable(
            self.stub_bin / "lsof",
            "#!/usr/bin/env bash\nexit 0\n",
        )

    def _env(self, extra=None):
        env = os.environ.copy()
        env["HOME"] = str(self.home)
        env["KASSIBER_SNAPSHOT_DIR"] = str(self.snap_dir)
        env["KASSIBER_SNAPSHOT_RETRY_DELAY"] = "0"
        env["PATH"] = f"{self.stub_bin}:{env.get('PATH', '/usr/bin:/bin')}"
        if extra:
            env.update(extra)
        return env

    def _run(self, *args, extra_env=None):
        return subprocess.run(
            ["bash", str(DATA_SCRIPT), *args],
            env=self._env(extra_env),
            text=True,
            capture_output=True,
            check=False,
        )

    def _seed_book(self):
        (self.state_root / "data").mkdir(parents=True, exist_ok=True)
        (self.state_root / "data/book.sqlite").write_bytes(b"SQLite-v1-content")
        (self.state_root / "config").mkdir(parents=True, exist_ok=True)
        (self.state_root / "run").mkdir(parents=True, exist_ok=True)
        (self.state_root / "run/live.lock").write_text("lock", encoding="utf-8")

    def test_snapshot_restore_roundtrip_and_demo_marker_pruning(self):
        self._seed_book()

        # Marked finished demo copy under state root -> pruned.
        demo_ok = self.state_root / "demo/20260401T000000Z-aaaa1111"
        (demo_ok / "config").mkdir(parents=True)
        (demo_ok / "data").mkdir(parents=True)
        (demo_ok / "config/demo.json").write_text(
            json.dumps({"kassiber_demo": 1, "schema_version": 1}),
            encoding="utf-8",
        )
        (demo_ok / "data/demo.sqlite").write_bytes(b"demo-db")

        # Marked partial demo copy under state root -> pruned.
        demo_partial = self.state_root / "demo/.tmp-20260401T000000Z-bbbb2222"
        (demo_partial / "data").mkdir(parents=True)
        (demo_partial / ".kassiber-demo-partial").write_text("", encoding="utf-8")
        (demo_partial / "data/partial.sqlite").write_bytes(b"partial-db")

        # Unmarked directory under state root's demo/ -> MUST be preserved.
        user_in_demo = self.state_root / "demo/real-book/data"
        user_in_demo.mkdir(parents=True)
        (user_in_demo / "user.sqlite").write_bytes(b"important-user-data")

        # Symlink inside demo/ pointing to a marked dir -> symlink preserved, target not pruned.
        sym_target = self.root / "sym-demo-target"
        (sym_target / "config").mkdir(parents=True)
        (sym_target / "config/demo.json").write_text(
            json.dumps({"kassiber_demo": 1}),
            encoding="utf-8",
        )
        os.symlink(str(sym_target), self.state_root / "demo/link-entry")

        # External project registered in catalog (demo/ inside an external project is NOT pruned).
        ext_project = self.root / "external-project"
        (ext_project / "data").mkdir(parents=True)
        (ext_project / "data/ext.sqlite").write_bytes(b"external-book")
        (ext_project / "demo/not-state-root/config").mkdir(parents=True)
        (ext_project / "demo/not-state-root/config/demo.json").write_text(
            json.dumps({"kassiber_demo": 1}),
            encoding="utf-8",
        )
        (self.state_root / "config/projects.json").write_text(
            json.dumps({"projects": [{"path": str(ext_project)}]}),
            encoding="utf-8",
        )

        res = self._run("snapshot", "--label", "roundtrip")
        self.assertEqual(res.returncode, 0, res.stderr)

        snaps = sorted(self.snap_dir.iterdir())
        self.assertEqual(len(snaps), 1)
        snap = snaps[0]
        self.assertTrue((snap / "COMPLETE").is_file())
        self.assertTrue((snap / "fingerprint.sha256").is_file())
        manifest = json.loads((snap / "manifest.json").read_text(encoding="utf-8"))
        self.assertEqual(
            manifest["fingerprint_sha256"],
            (snap / "fingerprint.sha256").read_text(encoding="utf-8").strip(),
        )

        root0 = snap / "roots/source-0"
        root1 = snap / "roots/source-1"
        self.assertEqual((root0 / "data/book.sqlite").read_bytes(), b"SQLite-v1-content")
        self.assertFalse((root0 / "run").exists())
        self.assertFalse((root0 / "demo/20260401T000000Z-aaaa1111").exists())
        self.assertFalse((root0 / "demo/.tmp-20260401T000000Z-bbbb2222").exists())
        self.assertEqual(
            (root0 / "demo/real-book/data/user.sqlite").read_bytes(),
            b"important-user-data",
        )
        self.assertTrue((root0 / "demo/link-entry").is_symlink())
        self.assertEqual(os.readlink(root0 / "demo/link-entry"), str(sym_target))
        self.assertEqual((root1 / "data/ext.sqlite").read_bytes(), b"external-book")
        self.assertTrue((root1 / "demo/not-state-root/config/demo.json").is_file())

        # Mutate live files, restore, and check both restored data and .before-restore-*.
        (self.state_root / "data/book.sqlite").write_bytes(b"corrupted")
        (ext_project / "data/ext.sqlite").write_bytes(b"corrupted-ext")
        restore = self._run("restore", str(snap))
        self.assertEqual(restore.returncode, 0, restore.stderr)
        self.assertEqual((self.state_root / "data/book.sqlite").read_bytes(), b"SQLite-v1-content")
        self.assertEqual((ext_project / "data/ext.sqlite").read_bytes(), b"external-book")
        asides = list(self.state_root.parent.glob(f"{APP_ID}.before-restore-*"))
        self.assertEqual(len(asides), 1)
        self.assertEqual((asides[0] / "data/book.sqlite").read_bytes(), b"corrupted")

    def test_if_changed_fingerprint_detects_mtime_preserving_rewrite_and_rename_swap(self):
        self._seed_book()
        book = self.state_root / "data/book.sqlite"

        r1 = self._run("snapshot", "--label", "s1")
        self.assertEqual(r1.returncode, 0, r1.stderr)
        self.assertEqual(len(list(self.snap_dir.iterdir())), 1)

        # No change -> skipped.
        r2 = self._run("snapshot", "--if-changed", "--label", "s2")
        self.assertEqual(r2.returncode, 0, r2.stderr)
        self.assertIn("unchanged", r2.stdout)
        self.assertEqual(len(list(self.snap_dir.iterdir())), 1)

        # Adding a marked demo copy updates state_root/demo mtime but must NOT trigger a snapshot.
        demo_new = self.state_root / "demo/20260401T010000Z-dddd4444"
        (demo_new / "config").mkdir(parents=True)
        (demo_new / "config/demo.json").write_text('{"kassiber_demo": 1}', encoding="utf-8")
        r3 = self._run("snapshot", "--if-changed", "--label", "s3")
        self.assertEqual(r3.returncode, 0, r3.stderr)
        self.assertIn("unchanged", r3.stdout)
        self.assertEqual(len(list(self.snap_dir.iterdir())), 1)

        # Same-size, mtime-preserving rewrite -> ctime changes -> MUST create a new snapshot.
        orig_stat = book.stat()
        time.sleep(1.05)  # ensures distinct timestamp label
        book.write_bytes(b"SQLite-v2-content")
        os.utime(book, ns=(orig_stat.st_atime_ns, orig_stat.st_mtime_ns))
        r4 = self._run("snapshot", "--if-changed", "--label", "s4")
        self.assertEqual(r4.returncode, 0, r4.stderr)
        self.assertIn("Snapshot complete", r4.stdout)
        self.assertEqual(len(list(self.snap_dir.iterdir())), 2)

        # Whole-directory rename swap with identical mtimes -> inode changes -> MUST snapshot.
        alt_data = self.state_root / "data_alt"
        alt_data.mkdir()
        alt_book = alt_data / "book.sqlite"
        alt_book.write_bytes(b"SQLite-v2-content")
        cur_stat = book.stat()
        os.utime(alt_book, ns=(cur_stat.st_atime_ns, cur_stat.st_mtime_ns))
        dir_stat = (self.state_root / "data").stat()
        os.utime(alt_data, ns=(dir_stat.st_atime_ns, dir_stat.st_mtime_ns))
        shutil.rmtree(self.state_root / "data")
        alt_data.rename(self.state_root / "data")
        time.sleep(1.05)
        r5 = self._run("snapshot", "--if-changed", "--label", "s5")
        self.assertEqual(r5.returncode, 0, r5.stderr)
        self.assertIn("Snapshot complete", r5.stdout)
        self.assertEqual(len(list(self.snap_dir.iterdir())), 3)

    def test_process_classification_check_and_restore(self):
        self._seed_book()
        demo_ok = self.state_root / "demo/20260401T000000Z-aaaa1111"
        (demo_ok / "config").mkdir(parents=True)
        (demo_ok / "config/demo.json").write_text('{"kassiber_demo": 1}', encoding="utf-8")
        my_uid = os.getuid()

        # Keep a real live child PID so `kill -0` succeeds for fail-closed lsof tests.
        sleeper = subprocess.Popen(["sleep", "30"])
        self.addCleanup(lambda: (sleeper.terminate(), sleeper.wait()))
        pid = sleeper.pid

        def install_stubs(ps_rows, lsof_lines):
            # ps_rows: list of (pid, uid, comm, full_cmd)
            axo = "\n".join(f"{p} {u} {c}" for p, u, c, _ in ps_rows)
            cmd_cases = "\n".join(
                f'  {p}) printf "%s\\n" {json.dumps(cmd)} ;;'
                for p, _, _, cmd in ps_rows
            )
            _write_executable(
                self.stub_bin / "ps",
                f"""#!/usr/bin/env bash
if [ "$1" = "-axo" ]; then
  cat <<'EOF'
{axo}
EOF
  exit 0
fi
if [ "$1" = "-ww" ] && [ "$2" = "-o" ] && [ "$3" = "command=" ] && [ "$4" = "-p" ]; then
  case "$5" in
{cmd_cases}
  esac
  exit 0
fi
if [ "$1" = "-o" ] && [ "$2" = "ppid=" ]; then
  echo "1"
  exit 0
fi
if [ "$1" = "-o" ] && [ "$2" = "command=" ]; then
  echo "/usr/bin/parent-client"
  exit 0
fi
exit 0
""",
            )
            lsof_text = "\n".join(lsof_lines)
            _write_executable(
                self.stub_bin / "lsof",
                f"#!/usr/bin/env bash\ncat <<'EOF'\n{lsof_text}\nEOF\n",
            )

        # 1. Idle `mcp serve --desktop` with no snapshotted files open -> tolerated by check.
        install_stubs(
            [(pid, my_uid, "/opt/homebrew/bin/kassiber", "/opt/homebrew/bin/kassiber mcp serve --desktop")],
            [f"p{pid}", "n/dev/null"],
        )
        res = self._run("check")
        self.assertEqual(res.returncode, 0, res.stderr)

        # 2. Idle `kassiber-ui --cli mcp serve --desktop` -> tolerated by check.
        install_stubs(
            [
                (
                    pid,
                    my_uid,
                    "/Applications/Kassiber Dev.app/Contents/MacOS/kassiber-ui",
                    "/Applications/Kassiber Dev.app/Contents/MacOS/kassiber-ui --cli mcp serve --desktop",
                )
            ],
            [f"p{pid}", "n/dev/null"],
        )
        res = self._run("check")
        self.assertEqual(res.returncode, 0, res.stderr)

        # 3. `mcp serve` holding a file ONLY inside a marked demo copy -> tolerated by check.
        install_stubs(
            [
                (
                    pid,
                    my_uid,
                    "/Applications/Kassiber.app/Contents/Resources/binaries/kassiber-cli/kassiber-cli-aarch64-apple-darwin",
                    "/Applications/Kassiber.app/Contents/Resources/binaries/kassiber-cli/kassiber-cli-aarch64-apple-darwin --data-root /tmp/x mcp serve",
                )
            ],
            [f"p{pid}", f"n{demo_ok}/data/demo.sqlite"],
        )
        res = self._run("check")
        self.assertEqual(res.returncode, 0, res.stderr)

        # 4. `mcp serve` holding a snapshotted book file -> BLOCKED (exit 3).
        install_stubs(
            [(pid, my_uid, "/opt/homebrew/bin/kassiber", "/opt/homebrew/bin/kassiber mcp serve")],
            [f"p{pid}", f"n{self.state_root}/data/book.sqlite"],
        )
        res = self._run("check")
        self.assertEqual(res.returncode, 3)
        self.assertIn("open file:", res.stderr)

        # 5. Live `mcp serve` uninspectable by lsof -> FAILS CLOSED (exit 3).
        install_stubs(
            [(pid, my_uid, "/opt/homebrew/bin/kassiber", "/opt/homebrew/bin/kassiber mcp serve --desktop")],
            [],
        )
        res = self._run("check")
        self.assertEqual(res.returncode, 3)
        self.assertIn("could not inspect open files", res.stderr)

        # 6. Standalone non-MCP CLI -> BLOCKED (exit 3).
        install_stubs(
            [(pid, my_uid, "/opt/homebrew/bin/kassiber", "/opt/homebrew/bin/kassiber wallets sync")],
            [],
        )
        res = self._run("check")
        self.assertEqual(res.returncode, 3)

        # 7. Operator broker -> BLOCKED (exit 3) with exact stop command hint.
        install_stubs(
            [
                (
                    pid,
                    my_uid,
                    "/opt/homebrew/bin/kassiber",
                    "/opt/homebrew/bin/kassiber --operator-broker-server --socket /tmp/op.sock",
                )
            ],
            [],
        )
        res = self._run("check")
        self.assertEqual(res.returncode, 3)
        self.assertIn("kassiber operator lock && kassiber operator stop", res.stderr)

        # 8. Desktop GUI app -> BLOCKED (exit 3).
        install_stubs(
            [
                (
                    pid,
                    my_uid,
                    "/Applications/Kassiber Dev.app/Contents/MacOS/kassiber-ui",
                    "/Applications/Kassiber Dev.app/Contents/MacOS/kassiber-ui",
                )
            ],
            [],
        )
        res = self._run("check")
        self.assertEqual(res.returncode, 3)

        # 9. Different UID -> ignored (exit 0).
        install_stubs(
            [(pid, my_uid + 9999, "/opt/homebrew/bin/kassiber", "/opt/homebrew/bin/kassiber wallets sync")],
            [],
        )
        res = self._run("check")
        self.assertEqual(res.returncode, 0, res.stderr)

        # 10. Create a snapshot first, then verify `restore` blocks even on an idle `mcp serve`.
        self._install_empty_ps_stub()
        snap_res = self._run("snapshot", "--label", "for-restore")
        self.assertEqual(snap_res.returncode, 0, snap_res.stderr)
        snap = next(self.snap_dir.iterdir())
        install_stubs(
            [(pid, my_uid, "/opt/homebrew/bin/kassiber", "/opt/homebrew/bin/kassiber mcp serve --desktop")],
            [f"p{pid}", "n/dev/null"],
        )
        restore = self._run("restore", str(snap))
        self.assertEqual(restore.returncode, 3)
        self.assertIn("before restoring", restore.stderr)

        # 11. Failing `ps` fails closed (exit 3), never silently reports quiet.
        _write_executable(self.stub_bin / "ps", "#!/usr/bin/env bash\nexit 1\n")
        res = self._run("check")
        self.assertEqual(res.returncode, 3)
        self.assertIn("could not inspect running processes with ps", res.stderr)

    def test_snapshot_retries_and_fails_closed_on_mid_copy_mutation(self):
        self._seed_book()
        book = self.state_root / "data/book.sqlite"
        counter = self.root / "cp-counter"
        counter.write_text("0", encoding="utf-8")

        # Mutate book.sqlite on first copy attempt only -> attempt 2 must succeed cleanly.
        _write_executable(
            self.stub_bin / "cp",
            f"""#!/usr/bin/env bash
/bin/cp "$@"
n="$(cat {json.dumps(str(counter))})"
n=$((n + 1))
echo "$n" > {json.dumps(str(counter))}
if [ "$n" -eq 1 ]; then
  printf 'mutated-once' > {json.dumps(str(book))}
fi
""",
        )
        res = self._run("snapshot", "--label", "retry-ok")
        self.assertEqual(res.returncode, 0, res.stderr)
        self.assertIn("retrying", res.stderr)
        snaps = list(self.snap_dir.iterdir())
        self.assertEqual(len(snaps), 1)
        self.assertTrue((snaps[0] / "COMPLETE").is_file())
        self.assertEqual((snaps[0] / "roots/source-0/data/book.sqlite").read_bytes(), b"mutated-once")

        # Now mutate on every copy attempt -> fails closed with exit 4 and leaves no incomplete snapshot.
        _write_executable(
            self.stub_bin / "cp",
            f"""#!/usr/bin/env bash
/bin/cp "$@"
n="$(cat {json.dumps(str(counter))})"
n=$((n + 1))
echo "$n" > {json.dumps(str(counter))}
printf 'mutated-%s' "$n" > {json.dumps(str(book))}
""",
        )
        res_fail = self._run("snapshot", "--label", "retry-fail")
        self.assertEqual(res_fail.returncode, 4, res_fail.stderr)
        self.assertIn("changed while copying after 3 attempts", res_fail.stderr)
        # Only the earlier completed snapshot remains, and no .staging.* lingers.
        self.assertEqual(len(list(self.snap_dir.iterdir())), 1)

    def test_symlink_target_with_trailing_newline_and_leading_dash_roundtrips_and_verifies(self):
        self._seed_book()
        link_nl = self.state_root / "data/trailing-newline-link"
        target_nl = "relative-target\n\n"
        os.symlink(target_nl, link_nl)
        link_dash = self.state_root / "data/leading-dash-link"
        target_dash = "-notes"
        os.symlink(target_dash, link_dash)

        res = self._run("snapshot", "--label", "symlink-edge")
        self.assertEqual(res.returncode, 0, res.stderr)
        snap = next(self.snap_dir.iterdir())
        self.assertEqual(os.readlink(snap / "roots/source-0/data/trailing-newline-link"), target_nl)
        self.assertEqual(os.readlink(snap / "roots/source-0/data/leading-dash-link"), target_dash)

        link_nl.unlink()
        link_dash.unlink()
        restore = self._run("restore", str(snap))
        self.assertEqual(restore.returncode, 0, restore.stderr)
        self.assertTrue(link_nl.is_symlink())
        self.assertEqual(os.readlink(link_nl), target_nl)
        self.assertTrue(link_dash.is_symlink())
        self.assertEqual(os.readlink(link_dash), target_dash)

    def test_if_changed_recreates_snapshot_when_previous_snapshot_is_damaged(self):
        self._seed_book()
        r1 = self._run("snapshot", "--label", "s1")
        self.assertEqual(r1.returncode, 0, r1.stderr)
        snap1 = next(self.snap_dir.iterdir())

        # Damage ONLY the copied database inside snapshot 1 (live data unchanged).
        (snap1 / "roots/source-0/data/book.sqlite").write_bytes(b"corrupted-backup")

        # snapshot --if-changed must NOT reuse the damaged snapshot; it must
        # detect the failed verification and create a fresh verified snapshot.
        time.sleep(1.05)
        r2 = self._run("snapshot", "--if-changed", "--label", "s2")
        self.assertEqual(r2.returncode, 0, r2.stderr)
        self.assertIn("failed integrity verification", r2.stderr)
        self.assertIn("Snapshot complete", r2.stdout)
        snaps = sorted(self.snap_dir.iterdir())
        self.assertEqual(len(snaps), 2)
        snap2 = snaps[1]
        self.assertEqual(
            (snap2 / "roots/source-0/data/book.sqlite").read_bytes(),
            b"SQLite-v1-content",
        )
        # The damaged snap1 still fails restore, while fresh snap2 restores cleanly.
        self.assertNotEqual(self._run("restore", str(snap1)).returncode, 0)
        self.assertEqual(self._run("restore", str(snap2)).returncode, 0)

    def test_restore_rejects_swapped_or_duplicate_destinations_in_sources_tsv(self):
        self._seed_book()
        ext_project = self.root / "ext-book"
        (ext_project / "data").mkdir(parents=True)
        (ext_project / "data/ext.sqlite").write_bytes(b"external-original")
        (self.state_root / "config/projects.json").write_text(
            json.dumps({"projects": [{"path": str(ext_project)}]}),
            encoding="utf-8",
        )
        res = self._run("snapshot", "--label", "two-roots")
        self.assertEqual(res.returncode, 0, res.stderr)
        snap = next(self.snap_dir.iterdir())

        orig_sources = (snap / "sources.tsv").read_text(encoding="utf-8")
        orig_verify = (snap / "verify.tsv").read_text(encoding="utf-8")
        rows = [line.split("\t") for line in orig_sources.splitlines() if line]
        self.assertEqual(len(rows), 2)
        swapped_sources = f"{rows[0][0]}\t{rows[1][1]}\n{rows[1][0]}\t{rows[0][1]}\n"

        # 1. Swap destinations only in sources.tsv -> caught against verify.tsv.
        (snap / "sources.tsv").write_text(swapped_sources, encoding="utf-8")
        r_swap1 = self._run("restore", str(snap))
        self.assertNotEqual(r_swap1.returncode, 0)
        self.assertEqual((self.state_root / "data/book.sqlite").read_bytes(), b"SQLite-v1-content")
        self.assertEqual((ext_project / "data/ext.sqlite").read_bytes(), b"external-original")
        self.assertEqual(list(self.state_root.parent.glob(f"{APP_ID}.before-restore-*")), [])

        # 2. Swap destinations in BOTH sources.tsv and verify.tsv -> caught by manifest.json.
        v_rows = [line.split("\t") for line in orig_verify.splitlines() if line]
        swapped_verify = (
            f"{v_rows[0][0]}\t{rows[1][1]}\t{v_rows[0][2]}\n"
            f"{v_rows[1][0]}\t{rows[0][1]}\t{v_rows[1][2]}\n"
        )
        (snap / "verify.tsv").write_text(swapped_verify, encoding="utf-8")
        r_swap2 = self._run("restore", str(snap))
        self.assertNotEqual(r_swap2.returncode, 0)
        self.assertIn("manifest.json", r_swap2.stderr)
        self.assertEqual((self.state_root / "data/book.sqlite").read_bytes(), b"SQLite-v1-content")
        self.assertEqual((ext_project / "data/ext.sqlite").read_bytes(), b"external-original")
        self.assertEqual(list(self.state_root.parent.glob(f"{APP_ID}.before-restore-*")), [])

        # 3. Duplicate destination path in sources.tsv -> caught before moving live data.
        dup_sources = f"{rows[0][0]}\t{rows[0][1]}\n{rows[1][0]}\t{rows[0][1]}\n"
        (snap / "sources.tsv").write_text(dup_sources, encoding="utf-8")
        (snap / "verify.tsv").write_text(orig_verify, encoding="utf-8")
        r_dup = self._run("restore", str(snap))
        self.assertNotEqual(r_dup.returncode, 0)
        self.assertIn("Duplicate snapshot destination", r_dup.stderr)
        self.assertEqual(list(self.state_root.parent.glob(f"{APP_ID}.before-restore-*")), [])

    def test_catalog_with_newline_project_path_fails_snapshot_closed(self):
        self._seed_book()
        bad_dir = self.root / "project\nwith-newline"
        (bad_dir / "data").mkdir(parents=True)
        (bad_dir / "data/book.sqlite").write_bytes(b"must-not-be-omitted")
        (self.state_root / "config/projects.json").write_text(
            json.dumps({"projects": [{"path": str(bad_dir)}]}),
            encoding="utf-8",
        )
        res = self._run("snapshot", "--label", "newline-proj")
        self.assertNotEqual(res.returncode, 0)
        self.assertIn("Cannot read the project catalog", res.stderr)
        self.assertFalse(self.snap_dir.exists())

    def test_restore_verifies_integrity_before_moving_live_data_aside(self):
        self._seed_book()
        res = self._run("snapshot", "--label", "verify-test")
        self.assertEqual(res.returncode, 0, res.stderr)
        snap = next(self.snap_dir.iterdir())
        self.assertTrue((snap / "verify.tsv").is_file())

        # Modify live book so we can tell if restore wrongly moved it aside.
        live_book = self.state_root / "data/book.sqlite"
        live_book.write_bytes(b"live-current-data")

        # 1. Tamper with a file inside the snapshot -> restore must fail closed
        #    WITHOUT touching live data or creating .before-restore-*.
        snap_book = snap / "roots/source-0/data/book.sqlite"
        orig_bytes = snap_book.read_bytes()
        snap_book.write_bytes(b"tampered-snapshot")
        bad = self._run("restore", str(snap))
        self.assertNotEqual(bad.returncode, 0)
        self.assertIn("verification failed", bad.stderr)
        self.assertEqual(live_book.read_bytes(), b"live-current-data")
        self.assertEqual(list(self.state_root.parent.glob(f"{APP_ID}.before-restore-*")), [])

        # 2. Restore original bytes, then remove verify.tsv -> must fail closed.
        snap_book.write_bytes(orig_bytes)
        verify_tsv = snap / "verify.tsv"
        orig_verify = verify_tsv.read_text(encoding="utf-8")
        verify_tsv.unlink()
        missing = self._run("restore", str(snap))
        self.assertNotEqual(missing.returncode, 0)
        self.assertIn("missing verify.tsv", missing.stderr)
        self.assertEqual(live_book.read_bytes(), b"live-current-data")
        self.assertEqual(list(self.state_root.parent.glob(f"{APP_ID}.before-restore-*")), [])

        # 3. Duplicate/mismatched entry in verify.tsv -> must fail closed.
        verify_tsv.write_text(orig_verify + orig_verify, encoding="utf-8")
        dup = self._run("restore", str(snap))
        self.assertNotEqual(dup.returncode, 0)
        self.assertIn("does not match sources.tsv", dup.stderr)
        self.assertEqual(live_book.read_bytes(), b"live-current-data")
        self.assertEqual(list(self.state_root.parent.glob(f"{APP_ID}.before-restore-*")), [])

    def test_partial_lsof_output_with_nonzero_exit_fails_closed(self):
        self._seed_book()
        my_uid = os.getuid()
        sleeper = subprocess.Popen(["sleep", "30"])
        self.addCleanup(lambda: (sleeper.terminate(), sleeper.wait()))
        pid = sleeper.pid

        _write_executable(
            self.stub_bin / "ps",
            f"""#!/usr/bin/env bash
if [ "$1" = "-axo" ]; then
  printf '%s %s /opt/homebrew/bin/kassiber\\n' {pid} {my_uid}
  exit 0
fi
if [ "$1" = "-ww" ] && [ "$2" = "-o" ] && [ "$3" = "command=" ] && [ "$4" = "-p" ]; then
  printf '/opt/homebrew/bin/kassiber mcp serve --desktop\\n'
  exit 0
fi
exit 0
""",
        )
        # Emit a valid p<pid> header + benign file, THEN exit 1 (partial lsof failure).
        _write_executable(
            self.stub_bin / "lsof",
            f"""#!/usr/bin/env bash
printf 'p%s\\nn/dev/null\\n' {pid}
exit 1
""",
        )
        res = self._run("check")
        self.assertEqual(res.returncode, 3)
        self.assertIn("could not inspect open files", res.stderr)

    def test_retry_re_enumerates_newly_registered_external_project(self):
        self._seed_book()
        ext_project = self.root / "late-external-project"
        (ext_project / "data").mkdir(parents=True)
        (ext_project / "data/ext.sqlite").write_bytes(b"late-external-book")
        projects_json = self.state_root / "config/projects.json"
        counter = self.root / "cp-ext-counter"
        counter.write_text("0", encoding="utf-8")

        # Register the new external project mid-copy on attempt 1 so attempt 1
        # detects the source-list change and attempt 2 snapshots BOTH roots.
        payload = json.dumps({"projects": [{"path": str(ext_project)}]})
        _write_executable(
            self.stub_bin / "cp",
            f"""#!/usr/bin/env bash
/bin/cp "$@"
n="$(cat {json.dumps(str(counter))})"
n=$((n + 1))
echo "$n" > {json.dumps(str(counter))}
if [ "$n" -eq 1 ]; then
  printf '%s' {json.dumps(payload)} > {json.dumps(str(projects_json))}
fi
""",
        )
        res = self._run("snapshot", "--label", "new-project")
        self.assertEqual(res.returncode, 0, res.stderr)
        self.assertIn("retrying", res.stderr)
        snap = next(self.snap_dir.iterdir())
        sources_tsv = (snap / "sources.tsv").read_text(encoding="utf-8")
        self.assertIn(str(ext_project), sources_tsv)
        self.assertEqual(
            (snap / "roots/source-1/data/ext.sqlite").read_bytes(),
            b"late-external-book",
        )

    def test_same_second_snapshots_claim_distinct_directories(self):
        self._seed_book()
        _write_executable(
            self.stub_bin / "date",
            "#!/usr/bin/env bash\nprintf '20260401T120000Z\\n'\n",
        )
        r1 = self._run("snapshot", "--label", "same")
        self.assertEqual(r1.returncode, 0, r1.stderr)
        r2 = self._run("snapshot", "--label", "same")
        self.assertEqual(r2.returncode, 0, r2.stderr)
        names = sorted(p.name for p in self.snap_dir.iterdir())
        self.assertEqual(names, ["20260401T120000Z-same", "20260401T120000Z-same-2"])
        for name in names:
            self.assertTrue((self.snap_dir / name / "COMPLETE").is_file())
            self.assertTrue((self.snap_dir / name / "verify.tsv").is_file())

    def test_build_script_install_check_allows_idle_cli_mcp_forwarder_and_blocks_gui(self):
        text = BUILD_SCRIPT.read_text(encoding="utf-8")
        start = text.index("is_idle_gui_mcp_forwarder()")
        end = text.index("warn_running_from_installed()")
        funcs = text[start:end]
        my_uid = os.getuid()
        target = "/Applications/Kassiber Dev.app"
        gui_comm = f"{target}/Contents/MacOS/kassiber-ui"

        sleeper = subprocess.Popen(["sleep", "30"])
        self.addCleanup(lambda: (sleeper.terminate(), sleeper.wait()))
        pid = sleeper.pid

        def run_check(ps_body: str):
            _write_executable(self.stub_bin / "ps", ps_body)
            script = (
                "set -euo pipefail\n"
                'APP_PRODUCT_NAME="Kassiber Dev"\n'
                f"{funcs}\n"
                f'require_install_target_closed {json.dumps(target)}\n'
            )
            return subprocess.run(
                ["bash", "-c", script],
                env=self._env(),
                text=True,
                capture_output=True,
                check=False,
            )

        # 1. Idle `kassiber-ui --cli mcp serve --desktop` is tolerated.
        ok_res = run_check(
            f"""#!/usr/bin/env bash
if [ "$1" = "-axo" ]; then
  printf '%s %s %s\\n' {pid} {my_uid} {json.dumps(gui_comm)}
  exit 0
fi
printf '%s --cli mcp serve --desktop\\n' {json.dumps(gui_comm)}
"""
        )
        self.assertEqual(ok_res.returncode, 0, ok_res.stderr)

        # 2. Live GUI process (`kassiber-ui` without `--cli`) blocks `--install`.
        gui_res = run_check(
            f"""#!/usr/bin/env bash
if [ "$1" = "-axo" ]; then
  printf '%s %s %s\\n' {pid} {my_uid} {json.dumps(gui_comm)}
  exit 0
fi
printf '%s\\n' {json.dumps(gui_comm)}
"""
        )
        self.assertNotEqual(gui_res.returncode, 0)
        self.assertIn("Quit Kassiber Dev", gui_res.stderr)

        # 3. Non-MCP CLI (`kassiber-ui --cli status`) blocks `--install`.
        cli_res = run_check(
            f"""#!/usr/bin/env bash
if [ "$1" = "-axo" ]; then
  printf '%s %s %s\\n' {pid} {my_uid} {json.dumps(gui_comm)}
  exit 0
fi
printf '%s --cli status\\n' {json.dumps(gui_comm)}
"""
        )
        self.assertNotEqual(cli_res.returncode, 0)
        self.assertIn("Quit Kassiber Dev", cli_res.stderr)

        # 4. Failing `ps` fails closed.
        ps_fail = run_check("#!/usr/bin/env bash\nexit 1\n")
        self.assertNotEqual(ps_fail.returncode, 0)
        self.assertIn("Could not inspect running processes", ps_fail.stderr)


if __name__ == "__main__":
    unittest.main()
