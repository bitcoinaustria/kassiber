"""Kassiber is Rust only (docs/plan/22-python-removal.md). The Python left
in the tree is tooling and the regtest harness: standard library only, run
with `python3 -I`, and never a package the product or the gate installs.
"""

from __future__ import annotations

import ast
import re
import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

PACKAGING_FILES = {
    "pyproject.toml",
    "uv.lock",
    "setup.py",
    "setup.cfg",
    "Pipfile",
    "Pipfile.lock",
    "poetry.lock",
    "tox.ini",
    ".python-version",
}

# A `python`/`python3` command: followed by a flag, `-` (stdin), a quoted or
# `$` path, or a `.py` file. A bare package name in an install list is not.
INVOCATION = re.compile(r"(?:^|[^\w./-])(python3?)[ \t]+(-\S*|[\"']|\$(?!\()|[\w./-]+\.py\b)")


def tracked() -> list[str]:
    out = subprocess.run(
        ["git", "ls-files", "-z"], cwd=ROOT, capture_output=True, check=True
    ).stdout.decode()
    return [path for path in out.split("\0") if path]


def isolated(match: re.Match[str], line: str) -> bool:
    """Whether the invocation's leading flags include -I."""
    for token in line[match.start(2):].split():
        if not token.startswith("-") or token == "-":
            return False
        if token.startswith("--"):
            continue
        if "I" in token[1:]:
            return True
        if token[1:2] in {"c", "m"}:
            return False
    return False


def invocations_without_isolation(path: str, text: str) -> list[str]:
    found = []
    for number, line in enumerate(text.splitlines(), 1):
        if line.lstrip().startswith("#"):
            continue
        for match in INVOCATION.finditer(line):
            if not isolated(match, line):
                found.append(f"{path}:{number}: {line.strip()}")
    return found


class PythonPolicyTest(unittest.TestCase):
    def test_no_python_packaging(self) -> None:
        stray = [path for path in tracked() if Path(path).name in PACKAGING_FILES]
        stray += [path for path in tracked() if re.search(r"(^|/)requirements[^/]*\.txt$", path)]
        self.assertEqual(stray, [], "Python packaging returned; the product and the gate are Rust only")

    def test_python_imports_only_the_standard_library(self) -> None:
        files = [path for path in tracked() if path.endswith(".py")]
        local = {part for path in files for part in Path(path).with_suffix("").parts}
        allowed = set(sys.stdlib_module_names) | {"__future__"} | local
        foreign = []
        for path in files:
            tree = ast.parse((ROOT / path).read_text(encoding="utf-8"), path)
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    names = [alias.name for alias in node.names]
                elif isinstance(node, ast.ImportFrom) and node.level == 0 and node.module:
                    names = [node.module]
                else:
                    continue
                foreign += [f"{path}:{node.lineno}: {name}" for name in names if name.split(".")[0] not in allowed]
        self.assertEqual(foreign, [], "tooling Python is standard library only")

    def test_every_python_invocation_is_isolated(self) -> None:
        suffixes = (".sh", ".bash", ".yml", ".yaml", ".toml", ".rs", ".service")
        found = []
        for path in tracked():
            if path.endswith(suffixes) or path.startswith("scripts/") and "." not in Path(path).name:
                try:
                    text = (ROOT / path).read_text(encoding="utf-8")
                except (UnicodeDecodeError, FileNotFoundError):
                    continue
                found += invocations_without_isolation(path, text)
        self.assertEqual(found, [], "run Python as `python3 -I ...` (isolated: no user site, no PYTHON* env)")

    def test_the_invocation_check_sees_missing_isolation(self) -> None:
        bad = 'x="$(python3 -c \'import json\')"\npython3 - "$f" <<PY\npython3 tool.py\npython "$ROOT/x.py"\n'
        good = "python3 -I -c 'import json'\npython3 -IB - <<PY\napt-get install -y python3 \\\n  python3 git\n"
        self.assertEqual(len(invocations_without_isolation("bad.sh", bad)), 4)
        self.assertEqual(invocations_without_isolation("good.sh", good), [])


if __name__ == "__main__":
    unittest.main()
