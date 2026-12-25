import re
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
                        # Strip trailing inline YAML comment when unquoted.
                        val = re.sub(r"\s+#.*$", "", kv.group(2)).strip().strip("'\"")
                        values[kv.group(1)] = val
                    index += 1
                continue
            index += 1
        blocks.append(values)
    return blocks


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


if __name__ == "__main__":
    unittest.main()
