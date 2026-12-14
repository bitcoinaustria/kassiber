"""The coinjoin proof-of-funds story, end to end on a live regtest node.

One chain (tests/integration/coinjoin_chain.py), one book per lane and
backend (tests/integration/coinjoin_story.py). Each lane must meet its
target on both backends. See
docs/reference/testing.md#coinjoin-proof-of-funds-story.

Run through `./scripts/integration-harness.sh coinjoin-story`. Set
`KASSIBER_COINJOIN_STORY_OUT` to keep the books, and
`KASSIBER_COINJOIN_STORY_LANES` (comma separated) to run fewer lanes.
"""
from __future__ import annotations

import json
import os
import shutil
import tempfile
import unittest
from pathlib import Path

from tests.integration import cli
from tests.integration import coinjoin_chain as chain
from tests.integration import coinjoin_story as story
from tests.integration.book import wait_for_electrum_height
from tests.integration.env import skip_unless_integration


def _lanes() -> list[str]:
    selected = [name.strip() for name in os.environ.get("KASSIBER_COINJOIN_STORY_LANES", "").split(",")
                if name.strip()]
    unknown = sorted(set(selected) - set(chain.LANES))
    if unknown:
        raise ValueError(f"Unknown KASSIBER_COINJOIN_STORY_LANES: {unknown}")
    return list(dict.fromkeys(selected or chain.LANES))


@skip_unless_integration
@unittest.skipUnless(cli.configured(), cli.NO_BINARY)
class CoinjoinStoryTest(unittest.TestCase):
    maxDiff = None
    scenario: dict
    out: Path
    core: dict
    electrum_url: str

    @classmethod
    def setUpClass(cls):
        cls.core = {"url": os.environ["KASSIBER_REGTEST_CORE_URL"],
                    "user": os.environ["KASSIBER_REGTEST_RPC_USER"],
                    "password": os.environ["KASSIBER_REGTEST_RPC_PASSWORD"]}
        cls.electrum_url = os.environ.get("KASSIBER_REGTEST_ELECTRUM_URL") or (
            f"tcp://127.0.0.1:{os.environ.get('KASSIBER_REGTEST_BITCOIN_ELECTRUM_PORT', '18543')}")
        kept = os.environ.get("KASSIBER_COINJOIN_STORY_OUT")
        cls.out = Path(kept) if kept else Path(tempfile.mkdtemp(prefix="kassiber-coinjoin-story-"))
        cls.keep = bool(kept)
        if not cls.keep:
            cls.addClassCleanup(shutil.rmtree, cls.out)
        cls.out.mkdir(parents=True, exist_ok=True)
        if any(cls.out.iterdir()):
            raise ValueError(f"Coinjoin story output {cls.out} must be empty")
        rpc = chain.Rpc(cls.core["url"], cls.core["user"], cls.core["password"])
        cls.scenario = chain.build(rpc, _lanes())
        (cls.out / "scenario.json").write_text(json.dumps(cls.scenario, indent=1))
        cls.core["tag"] = cls.scenario["tag"]
        wait_for_electrum_height(cls.electrum_url, cls.scenario["height"])
        cls.results: dict = {}

    @classmethod
    def tearDownClass(cls):
        if cls.results:
            (cls.out / "summary.json").write_text(json.dumps(cls.results, indent=1, sort_keys=True))
            (cls.out / "today.json").write_text(
                json.dumps(story.today_table(cls.results), indent=1, sort_keys=True))
        if cls.keep:
            print(f"\ncoinjoin story books kept under {cls.out}")

    def run_lane(self, name: str) -> None:
        if name not in self.scenario["lanes"]:
            self.skipTest(f"lane {name} not selected")
        for backend in story.BACKENDS:
            with self.subTest(backend=backend):
                root = self.out / backend / name / "data"
                # If sync or evaluation raises, retain a failure without logging
                # exception text, URLs or wallet data in the summary.
                self.results[f"{name}/{backend}"] = {
                    "lane": name, "backend": backend, "failures": ["execution failed"],
                }
                result = story.run_lane(root, self.scenario["lanes"][name], backend,
                                        core=self.core, electrum_url=self.electrum_url)
                result["failures"] = story.evaluate(name, backend, result["measured"])
                self.results[f"{name}/{backend}"] = result
                self.assertEqual(result["failures"], [], json.dumps(result["measured"], indent=1))


for _name in chain.LANES:
    setattr(CoinjoinStoryTest, f"test_{_name}", lambda self, name=_name: self.run_lane(name))


if __name__ == "__main__":
    unittest.main()
