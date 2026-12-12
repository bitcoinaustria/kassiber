"""The coinjoin story's targets and known-gap table, without a node.

The live lane (test_live_coinjoin_story.py) needs Docker; these checks keep
its bookkeeping honest in the fast lane: a known gap that silently meets its
target, or moves, fails, and the lanes' expected amounts add up.
"""
from __future__ import annotations

import unittest

from tests.integration import coinjoin_chain as chain
from tests.integration import coinjoin_story as story


def today(name: str, backend: str) -> dict:
    """The measurement a run on main produces: targets, with every known gap
    at its recorded value."""
    measured = dict(story.targets(name))
    for check, gap in story.known_gaps(name).items():
        value = gap.today[check]
        if isinstance(value, story.ByBackend):
            if backend not in value:
                continue
            value = value[backend]
        measured[check] = value
    return measured


class CoinjoinStoryTableTest(unittest.TestCase):
    def test_every_lane_has_a_spec_and_every_gap_names_a_check(self):
        self.assertEqual(set(story.LANE_SPECS), set(chain.LANES))
        self.assertLessEqual(set(story.KNOWN_GAPS), set(chain.LANES))
        for name in chain.LANES:
            gaps = story.known_gaps(name)
            self.assertLessEqual(set(gaps), set(story.targets(name)), name)
            for check, gap in gaps.items():
                self.assertTrue(gap.layer and gap.why, (name, check))
                value = gap.today[check]
                if isinstance(value, story.ByBackend):
                    self.assertLessEqual(set(value), set(story.BACKENDS), (name, check))

    def test_todays_values_pass(self):
        for name in chain.LANES:
            for backend in story.BACKENDS:
                self.assertEqual(story.evaluate(name, backend, today(name, backend)), [], (name, backend))

    def test_a_gap_that_meets_its_target_fails(self):
        for name in chain.LANES:
            for backend in story.BACKENDS:
                measured = today(name, backend)
                for check in story.known_gaps(name):
                    if measured[check] == story.targets(name)[check]:
                        continue  # the gap names only the other backend
                    fixed = {**measured, check: story.targets(name)[check]}
                    failures = story.evaluate(name, backend, fixed)
                    self.assertEqual(len(failures), 1, (name, backend, check, failures))
                    self.assertIn("meets its target now", failures[0])

    def test_a_gap_whose_value_moves_fails(self):
        measured = today("whirlpool", "bitcoinrpc")
        measured["final.quarantined"] = 3
        failures = story.evaluate("whirlpool", "bitcoinrpc", measured)
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("differs from today's 11", failures[0])

    def test_a_check_without_a_gap_must_meet_its_target(self):
        measured = today("plain", "electrum")
        measured["sof.peer_references"] = ["some-peer-txid"]
        self.assertEqual(story.evaluate("plain", "electrum", measured),
                         ["sof.peer_references: ['some-peer-txid'], target []"])

    def test_peer_references_are_found_as_text_and_as_outpoint_objects(self):
        lane = {"peers": {"txids": ["f" * 64], "addresses": ["bcrt1qpeer"], "outpoints": ["e" * 64 + ":3"]}}
        self.assertEqual(story.peer_references({"inputs": [{"txid": "e" * 64, "vout": 3}]}, lane),
                         ["e" * 64 + ":3"])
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
