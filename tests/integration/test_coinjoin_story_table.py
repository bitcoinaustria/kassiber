"""The coinjoin story's accounting, evidence and privacy targets without a node."""
from __future__ import annotations

import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from threading import Barrier
from unittest.mock import patch

from tests.integration import coinjoin_chain as chain
from tests.integration import coinjoin_story as story


class CoinjoinStoryTableTest(unittest.TestCase):
    def test_only_one_run_can_claim_an_empty_story_directory(self):
        with tempfile.TemporaryDirectory() as root:
            out = Path(root)
            both_read = Barrier(2, timeout=5)
            listing = Path.iterdir

            def same_snapshot(path):
                entries = list(listing(path))
                if path == out:
                    both_read.wait()
                return iter(entries)

            def claim():
                try:
                    story.claim_output(out)
                except ValueError:
                    return False
                return True

            with patch.object(Path, "iterdir", same_snapshot), ThreadPoolExecutor(2) as pool:
                attempts = [pool.submit(claim) for _ in range(2)]
                self.assertEqual(sum(f.result() for f in attempts), 1)
            (out / "scenario.json").write_text("original")
            with self.assertRaises(ValueError):
                story.claim_output(out)
            self.assertEqual((out / "scenario.json").read_text(), "original")

    def test_core_transport_and_clock_cleanup(self):
        for endpoint in ("http://127.0.0.1:18443", "http://[::1]:18443", "https://node.example"):
            chain.Rpc(endpoint, "", "")
        with self.assertRaises(ValueError):
            chain.Rpc("http://node.example", "", "")
        calls = []

        def rpc(method, args=None):
            calls.append((method, args))
            if method == "createwallet":
                raise RuntimeError("wallet setup failed")
            return {"chain": "regtest", "time": 0}

        with self.assertRaisesRegex(RuntimeError, "wallet setup failed"):
            chain.build(rpc)
        self.assertEqual(calls[-1], ("setmocktime", [0]))

    def test_execution_error_is_not_a_passing_run(self):
        results = {"plain/bitcoinrpc": {"lane": "plain", "backend": "bitcoinrpc", "failures": ["execution failed"]},
                   "plain/electrum": {"lane": "plain", "backend": "electrum", "measured": story.targets("plain")}}
        self.assertEqual(story.today_table(results), {"plain": {"execution": {"bitcoinrpc": "failed"}}})

    def test_both_backends_must_meet_every_target(self):
        self.assertEqual(set(story.LANE_SPECS), set(chain.LANES))
        for name in chain.LANES:
            for backend in story.BACKENDS:
                measured = story.targets(name)
                self.assertEqual(story.evaluate(name, backend, measured), [])
                for check in measured:
                    failures = story.evaluate(name, backend, {**measured, check: None})
                    self.assertEqual(len(failures), 1, (name, backend, check))
                    self.assertIn(check, failures[0])

    def test_exchange_and_wallet_grade_the_same_deposit(self):
        for name in chain.LANES:
            expected = story.targets(name)
            deposit = expected["final.holdings_msat"]["Exchange C"]
            for prefix in ("sof", "exchange"):
                self.assertEqual(expected[f"{prefix}.graded_msat"], deposit)
                self.assertEqual(expected[f"{prefix}.gap_msat"], deposit if name == "gap" else 0)
                self.assertEqual(expected[f"{prefix}.roots_msat"], expected["sof.roots_msat"])

    def test_peer_references_are_found_as_text_and_as_outpoint_objects(self):
        lane = {"peers": {"txids": ["f" * 64], "addresses": ["bcrt1qpeer"], "outpoints": ["e" * 64 + ":3"]}}
        self.assertEqual(story.peer_references({"inputs": [{"txid": "e" * 64, "vout": 3}]}, lane),
                         ["e" * 64 + ":3"])
        point = "e" * 64 + ":3"
        self.assertEqual(story.peer_references({"note": f"paid {point}."}, lane), [point])
        self.assertEqual(story.peer_references({"own_outputs": [point + "1"]}, lane), [])
        self.assertEqual(story.peer_references({"note": "paid bcrt1qpeer"}, lane), ["bcrt1qpeer"])
        self.assertEqual(story.peer_references({"inputs": [{"txid": "e" * 64, "vout": 2}]}, lane), [])

    def test_expected_amounts_add_up(self):
        for name, spec in story.LANE_SPECS.items():
            expected = story.targets(name)
            roots = expected["sof.roots_msat"]
            self.assertTrue(all(isinstance(value, int) and value > 0 for value in roots.values()), name)
            held = sum(expected["final.holdings_msat"].values())
            self.assertEqual(held, (chain.POOL + spec["income"] - spec["fees"] - spec["disposals"]) * 1000, name)
        partial = story.targets("partial")["sof.roots_msat"]
        self.assertEqual(partial, {"A": 1_200_600_000, "B": 800_400_000})
        self.assertEqual(partial["A"] * chain.PAYOUT_B, partial["B"] * chain.PAYOUT_A)


if __name__ == "__main__":
    unittest.main()
