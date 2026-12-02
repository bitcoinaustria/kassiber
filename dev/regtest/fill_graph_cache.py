"""Fill the demo book's transaction graph cache while its regtest backends run.

The bundled demo opens offline, so a graph can only show an outside input's
amount if the payload already holds that prevout (docs/reference/demo.md). The
daemon fetches graph references only as the follow-up of a sync the user asked
for: at most 50 transactions and 250 prevouts per pass, from that wallet's own
backend. This drives the product daemon over its JSONL protocol, syncing each
wallet again until its follow-up reports nothing left to fetch.

    python3 -I -c 'import runpy,sys; sys.path.insert(0, "."); \
        runpy.run_module("dev.regtest.fill_graph_cache", run_name="__main__")' \
        --data-root ~/.kassiber/regtest-demo/data

Developer tool for the regtest demo book only; it reaches only the local
backends the book is configured with.
"""
from __future__ import annotations

import argparse
import json
import os
import queue
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

from tests.integration import cli as cli_runner

MAX_PASSES = 40
EVENT_WAIT = 120.0


class Daemon:
    def __init__(self, binary: str, data_root: Path, env: dict[str, str]) -> None:
        self.proc = subprocess.Popen(
            [binary, "--data-root", str(data_root), "daemon"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            env=env,
        )
        self.lines: queue.Queue[dict] = queue.Queue()
        threading.Thread(target=self._read, daemon=True).start()
        self.counter = 0

    def _read(self) -> None:
        assert self.proc.stdout is not None
        for line in self.proc.stdout:
            line = line.strip()
            if line:
                try:
                    self.lines.put(json.loads(line))
                except json.JSONDecodeError:
                    pass

    def send(self, kind: str, args: dict) -> str:
        self.counter += 1
        request_id = f"fill-{self.counter}"
        assert self.proc.stdin is not None
        self.proc.stdin.write(json.dumps({"request_id": request_id, "kind": kind, "args": args}) + "\n")
        self.proc.stdin.flush()
        return request_id

    def until(self, match, timeout: float) -> dict | None:
        deadline = time.monotonic() + timeout
        while True:
            left = deadline - time.monotonic()
            if left <= 0:
                return None
            try:
                record = self.lines.get(timeout=left)
            except queue.Empty:
                return None
            if match(record):
                return record

    def close(self) -> None:
        if self.proc.stdin:
            self.proc.stdin.close()
        try:
            self.proc.wait(timeout=30)
        except subprocess.TimeoutExpired:
            self.proc.kill()


def count(value, key: str) -> int:
    """The sum of every integer `key` in a follow-up result, however nested."""
    if isinstance(value, dict):
        own = value.get(key)
        return (own if isinstance(own, int) else 0) + sum(count(v, key) for k, v in value.items() if k != key)
    if isinstance(value, list):
        return sum(count(v, key) for v in value)
    return 0


def graph_rows(data_root: Path) -> int:
    with sqlite3.connect(data_root / "kassiber.sqlite3") as conn:
        return conn.execute("SELECT count(*) FROM transaction_graph_cache").fetchone()[0]


def wallets(data_root: Path) -> list[str]:
    with sqlite3.connect(data_root / "kassiber.sqlite3") as conn:
        return [
            row[0]
            for row in conn.execute(
                "SELECT w.label FROM wallets w JOIN profiles p ON p.id = w.profile_id "
                "WHERE w.kind IN ('address', 'descriptor', 'xpub') ORDER BY w.label"
            )
        ]


def fill(data_root: Path) -> dict[str, int]:
    binary = cli_runner.binary()
    with tempfile.TemporaryDirectory(prefix="kassiber-fill-prefs-") as prefs:
        env = dict(os.environ)
        env.pop("KASSIBER_NO_EGRESS", None)
        env["KASSIBER_OFFLINE_PREFERENCE_FILE"] = str(Path(prefs) / "offline-mode.json")
        env["KASSIBER_AGENT_ACCESS_FILE"] = str(Path(prefs) / "agent-access.json")
        env["KASSIBER_WALLET_BACKEND_LOOKUP_FILE"] = str(Path(prefs) / "wallet-backend-lookup.json")
        daemon = Daemon(binary, data_root, env)
        passes: dict[str, int] = {}
        try:
            for label in wallets(data_root):
                passes[label] = 0
                for _ in range(MAX_PASSES):
                    request_id = daemon.send("ui.wallets.sync", {"wallet": label, "process_journals": False})
                    reply = daemon.until(lambda r: r.get("request_id") == request_id and not r.get("event"), 600)
                    if reply is None or reply.get("kind") == "error":
                        code = ((reply or {}).get("error") or {}).get("code")
                        if code != "not_found":  # a wallet of another profile
                            print(f"{label}: sync failed: {reply}", file=sys.stderr)
                        break
                    event = daemon.until(
                        lambda r: r.get("event") and r.get("kind") in ("ui.freshness.background", "ui.freshness.worker"),
                        EVENT_WAIT,
                    )
                    passes[label] += 1
                    if event is None or event.get("kind") != "ui.freshness.background":
                        break
                    fetched = count(event.get("data"), "cached")
                    attempted = count(event.get("data"), "attempted")
                    print(f"{label}: pass {passes[label]} attempted {attempted} cached {fetched}", file=sys.stderr)
                    if attempted == 0 or fetched == 0:
                        break
            # The payload ships processed journals: a demo opening with "Journals need
            # processing" would be the first thing anyone sees.
            request_id = daemon.send("ui.journals.process", {})
            # Its progress lines carry the same request id; the answer is the final kind.
            reply = daemon.until(
                lambda r: r.get("request_id") == request_id and r.get("kind") in ("ui.journals.process", "error"),
                1800,
            )
            if reply is None or reply.get("kind") == "error":
                raise SystemExit(f"journal processing failed: {reply}")
        finally:
            daemon.close()
    return passes


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--data-root", type=Path, required=True)
    args = parser.parse_args()
    data_root = args.data_root.expanduser()
    before = graph_rows(data_root)
    passes = fill(data_root)
    after = graph_rows(data_root)
    print(json.dumps({"graph_rows_before": before, "graph_rows_after": after, "passes": passes}, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
