"""Network questions and holdings checks against a live regtest stack.

`backends query` and `wallets checkpoints check` against Bitcoin Core RPC,
Fulcrum (Electrum) and the harness's Esplora shim, compared with what Core
itself reports (docs/reference/backends.md#asking-a-backend,
docs/reference/balance-checkpoints.md#checking-against-a-backend).
Run with `./scripts/integration-harness.sh backend-checks`.
"""

from __future__ import annotations

import base64
import json
import os
import tempfile
import time
import unittest
import uuid
from decimal import Decimal
from pathlib import Path
from urllib import request

from tests.integration import cli as cli_runner
from tests.integration.env import skip_unless_integration


ROOT = Path(__file__).resolve().parents[2]
RPC_TIMEOUT = float(os.environ.get("KASSIBER_REGTEST_RPC_TIMEOUT", "300"))
CORE_URL = os.environ.get("KASSIBER_REGTEST_CORE_URL", "http://127.0.0.1:18443")
RPC_USER = os.environ.get("KASSIBER_REGTEST_RPC_USER", "kassiber")
RPC_PASSWORD = os.environ.get("KASSIBER_REGTEST_RPC_PASSWORD", "kassiber")
ELECTRUM_URL = os.environ.get("KASSIBER_REGTEST_ELECTRUM_URL") or (
    f"tcp://127.0.0.1:{os.environ.get('KASSIBER_REGTEST_BITCOIN_ELECTRUM_PORT', '18543')}"
)
ESPLORA_URL = (
    f"http://127.0.0.1:{os.environ.get('KASSIBER_REGTEST_BITCOIN_MEMPOOL_PORT', '18544')}/api"
)
BACKENDS = ("my-core", "my-fulcrum", "my-esplora")


def rpc(method: str, params=None, wallet: str | None = None):
    endpoint = CORE_URL.rstrip("/") + (f"/wallet/{wallet}" if wallet else "")
    payload = json.dumps(
        {"jsonrpc": "1.0", "id": "kassiber-backend-checks", "method": method, "params": params or []}
    ).encode("utf-8")
    req = request.Request(endpoint, data=payload, headers={"Content-Type": "application/json"})
    token = base64.b64encode(f"{RPC_USER}:{RPC_PASSWORD}".encode("utf-8")).decode("ascii")
    req.add_header("Authorization", f"Basic {token}")
    with request.urlopen(req, timeout=RPC_TIMEOUT) as response:
        decoded = json.loads(response.read().decode("utf-8"))
    if decoded.get("error"):
        raise AssertionError(f"RPC {method} failed: {decoded['error']}")
    return decoded.get("result")


def kassiber(data_root: Path, *args: str, pass_fds: tuple[int, ...] = (), ok: bool = True) -> dict:
    env = dict(os.environ)
    env.pop("KASSIBER_NO_EGRESS", None)
    result = cli_runner.run(
        ["--data-root", str(data_root), "--machine", *args],
        cwd=ROOT,
        capture_output=True,
        text=True,
        check=False,
        pass_fds=pass_fds,
        env=env,
    )
    if ok and result.returncode != 0:
        raise AssertionError(
            f"kassiber {' '.join(args)} failed\nstdout={result.stdout}\nstderr={result.stderr}"
        )
    return json.loads(result.stdout)


def wait_until(check, what: str, timeout: float = 120.0):
    deadline = time.monotonic() + timeout
    last = None
    while time.monotonic() < deadline:
        try:
            value = check()
            if value:
                return value
        except Exception as exc:  # an indexer may still be catching up
            last = exc
        time.sleep(1)
    raise AssertionError(f"timed out waiting for {what}" + (f": {last}" if last else ""))


@skip_unless_integration
class LiveBackendChecksTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        chain = rpc("getblockchaininfo")
        assert chain["chain"] == "regtest", chain
        run = uuid.uuid4().hex[:10]
        cls.miner = f"kassiber-checks-miner-{run}"
        cls.holder = f"kassiber-checks-holder-{run}"
        rpc("createwallet", [cls.miner])
        rpc("createwallet", [cls.holder])
        mine_to = rpc("getnewaddress", [], wallet=cls.miner)
        rpc("generatetoaddress", [101, mine_to])
        cls.addresses = [rpc("getnewaddress", ["", "bech32"], wallet=cls.holder) for _ in range(3)]
        cls.funding = [
            rpc("sendtoaddress", [address, str(amount)], wallet=cls.miner)
            for address, amount in zip(cls.addresses, (Decimal("1.5"), Decimal("0.25"), Decimal("0.0042")))
        ]
        rpc("generatetoaddress", [1, mine_to])
        cls.mine_to = mine_to
        cls.tmp = tempfile.TemporaryDirectory(prefix="kassiber-backend-checks-")
        cls.root = Path(cls.tmp.name) / "data"
        root = cls.root
        kassiber(root, "init")
        kassiber(root, "workspaces", "create", "Checks")
        kassiber(
            root, "profiles", "create", "Default", "--workspace", "Checks",
            "--fiat-currency", "EUR", "--tax-country", "generic", "--gains-algorithm", "FIFO",
        )
        common = ["--chain", "bitcoin", "--network", "regtest", "--timeout", "30"]
        with tempfile.TemporaryFile("w+") as user, tempfile.TemporaryFile("w+") as password:
            for handle, value in ((user, RPC_USER), (password, RPC_PASSWORD)):
                handle.write(value)
                handle.flush()
                handle.seek(0)
            kassiber(
                root, "backends", "create", "my-core", "--kind", "bitcoinrpc", "--url", CORE_URL, *common,
                "--username-fd", str(user.fileno()), "--password-fd", str(password.fileno()),
                pass_fds=(user.fileno(), password.fileno()),
            )
        kassiber(root, "backends", "create", "my-fulcrum", "--kind", "electrum", "--url", ELECTRUM_URL, *common)
        kassiber(root, "backends", "create", "my-esplora", "--kind", "esplora", "--url", ESPLORA_URL, *common)
        kassiber(root, "backends", "set-default", "my-fulcrum")
        tip = rpc("getblockcount")
        for name in ("my-fulcrum", "my-esplora"):
            wait_until(
                lambda name=name: kassiber(root, "backends", "query", "tip", "--backend", name)["data"]["answer"]["height"] >= tip,
                f"{name} at height {tip}",
            )
        address_args = [arg for address in cls.addresses for arg in ("--address", address)]
        kassiber(
            root, "wallets", "create", "--workspace", "Checks", "--profile", "Default",
            "--label", "Hot", "--kind", "address", "--backend", "my-fulcrum", *common[:4], *address_args,
        )
        kassiber(root, "wallets", "sync", "--wallet", "Hot")
        kassiber(root, "journals", "process")

    @classmethod
    def tearDownClass(cls):
        for wallet in (cls.miner, cls.holder):
            try:
                rpc("unloadwallet", [wallet])
            except Exception:
                pass
        cls.tmp.cleanup()

    def ask(self, backend: str, question: str, *extra: str) -> dict:
        out = kassiber(self.root, "backends", "query", question, "--backend", backend, *extra)
        data = out["data"]
        self.assertEqual(data["backend"]["name"], backend)
        self.assertNotIn("127.0.0.1", json.dumps(data))
        return data

    def check(self, backend: str) -> dict:
        out = kassiber(self.root, "wallets", "checkpoints", "check", "--wallet", "Hot", "--backend", backend)
        data = out["data"]
        self.assertEqual(data["origin"], "node")
        self.assertNotIn("127.0.0.1", json.dumps(data))
        for address in self.addresses:
            self.assertNotIn(address, json.dumps(data["check"]))
        return data

    def test_1_every_backend_agrees_with_core_on_the_tip_and_a_transaction(self):
        best = rpc("getbestblockhash")
        height = rpc("getblockcount")
        for backend in BACKENDS:
            tip = self.ask(backend, "tip")["answer"]
            self.assertEqual((tip["height"], tip["hash"]), (height, best), backend)
            status = self.ask(backend, "tx_status", "--txid", self.funding[0])["answer"]
            self.assertTrue(status["found"], backend)
            self.assertEqual(status["confirmations"], 1, backend)
            self.assertEqual(status["block_hash"], best, backend)
            block = self.ask(backend, "block", "--height", str(height))["answer"]
            self.assertEqual(block["hash"], best, backend)
        sync = self.ask("my-core", "sync_status")["answer"]
        self.assertEqual(sync["blocks"], height)
        unsupported = self.ask("my-esplora", "sync_status")
        self.assertFalse(unsupported["supported"])
        self.assertTrue(self.ask("my-core", "node_info")["answer"]["version"])
        self.assertTrue(self.ask("my-fulcrum", "node_info")["answer"]["software"])
        self.assertIn("estimates", self.ask("my-core", "fees")["answer"])

    def test_2_fee_bump_matches_the_wallets_own_fee(self):
        stuck = rpc(
            "send",
            [{self.addresses[0]: "0.01"}, None, "unset", 2],
            wallet=self.miner,
        )["txid"]
        fee_sat = round(-Decimal(str(rpc("gettransaction", [stuck], wallet=self.miner)["fee"])) * 100_000_000)
        vsize = rpc("getmempoolentry", [stuck])["vsize"]
        for backend in ("my-core", "my-esplora"):
            answer = wait_until(
                lambda backend=backend: self.ask(backend, "fee_bump", "--txid", stuck)["answer"],
                f"{backend} sees {stuck}",
            )
            self.assertTrue(answer["found"], backend)
            self.assertFalse(answer["confirmed"], backend)
            self.assertEqual(answer["fee_sat"], fee_sat, backend)
            self.assertEqual(answer["vsize"], vsize, backend)
            self.assertTrue(answer["signals_rbf"], backend)
            self.assertAlmostEqual(answer["sat_per_vb"], fee_sat / vsize, places=1)
        rpc("generatetoaddress", [1, self.mine_to])
        done = self.ask("my-core", "fee_bump", "--txid", stuck)["answer"]
        self.assertTrue(done["confirmed"])
        self.assertIsNone(done["options"])

    def test_3_holdings_check_matches_then_sees_a_spend_and_a_new_coin(self):
        # Wait until every indexer has the latest block (test 2 mined one).
        height = rpc("getblockcount")
        for backend in ("my-fulcrum", "my-esplora"):
            wait_until(lambda backend=backend: self.ask(backend, "tip")["answer"]["height"] >= height, backend)
        kassiber(self.root, "wallets", "sync", "--wallet", "Hot")
        kassiber(self.root, "journals", "process")
        coins = len(rpc("listunspent", [0], wallet=self.holder))
        best = rpc("getbestblockhash")
        for backend in BACKENDS:
            checked = self.check(backend)
            diff = checked["check"]["differences"]
            self.assertEqual(diff["matched"], coins, backend)
            for key in ("spent_on_backend", "not_in_book", "amount_differs"):
                self.assertEqual(diff[key]["count"], 0, (backend, key))
            self.assertEqual(checked["check"]["tip_hash"], best, backend)
            self.assertEqual(checked["status"], "matches", (backend, checked["message"]))

        # Spend the 0.25 BTC coin away from the wallet and pay a known address,
        # without syncing: every backend sees the spend; only the script-based
        # ones see the new coin.
        spend = next(u for u in rpc("listunspent", [0], wallet=self.holder) if Decimal(str(u["amount"])) == Decimal("0.25"))
        rpc(
            "send",
            [{self.mine_to: "0.2"}, None, "unset", 5,
             {"inputs": [{"txid": spend["txid"], "vout": spend["vout"]}], "change_address": self.mine_to}],
            wallet=self.holder,
        )
        received = rpc("sendtoaddress", [self.addresses[2], "0.003"], wallet=self.miner)
        rpc("generatetoaddress", [1, self.mine_to])
        height = rpc("getblockcount")
        for backend in ("my-fulcrum", "my-esplora"):
            wait_until(lambda backend=backend: self.ask(backend, "tip")["answer"]["height"] >= height, backend)
        for backend in BACKENDS:
            diff = self.check(backend)["check"]["differences"]
            self.assertEqual(diff["spent_on_backend"]["count"], 1, backend)
            self.assertEqual(
                diff["spent_on_backend"]["items"][0]["outpoint"], f"{spend['txid']}:{spend['vout']}", backend
            )
            unknown = diff["not_in_book"]
            if backend == "my-core":
                self.assertEqual(unknown["count"], 0)
            else:
                self.assertEqual(unknown["count"], 1, backend)
                self.assertTrue(unknown["items"][0]["outpoint"].startswith(received), backend)
        # The stored backend checkpoints now differ from the book: a readiness
        # warning, not a correction.
        listed = kassiber(self.root, "wallets", "checkpoints", "list", "--wallet", "Hot")["data"]
        self.assertIn("known_scripts_unspent_at_tip", json.dumps(listed))
        self.assertIn("differs", json.dumps(listed))
        # After a sync the book agrees again.
        kassiber(self.root, "wallets", "sync", "--wallet", "Hot")
        kassiber(self.root, "journals", "process")
        diff = self.check("my-fulcrum")["check"]["differences"]
        self.assertEqual(
            [diff[k]["count"] for k in ("spent_on_backend", "not_in_book", "amount_differs")], [0, 0, 0]
        )

    def test_4_offline_mode_refuses_before_any_request(self):
        kassiber(self.root, "offline", "on")
        try:
            before = kassiber(self.root, "wallets", "checkpoints", "list", "--wallet", "Hot", "--history")
            refused = kassiber(
                self.root, "wallets", "checkpoints", "check", "--wallet", "Hot", "--backend", "my-core", ok=False
            )
            self.assertEqual(refused["kind"], "error")
            refused = kassiber(self.root, "backends", "query", "tip", "--backend", "my-core", ok=False)
            self.assertEqual(refused["kind"], "error")
            after = kassiber(self.root, "wallets", "checkpoints", "list", "--wallet", "Hot", "--history")
            self.assertEqual(before["data"], after["data"])
        finally:
            kassiber(self.root, "offline", "off")


if __name__ == "__main__":
    unittest.main()
