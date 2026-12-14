"""The coinjoin proof-of-funds story on a regtest Bitcoin Core node.

Every lane is the same story with a different middle part: exchange A and
exchange B each pay out to the owner's wallet, the coins go through the
lane's collaborative transaction (or a wallet Kassiber never sees), on to
a cold wallet, and the cold wallet deposits everything at exchange C.

The collaborative transactions are hand-built with each protocol's shape
and fee structure; no coordinator runs. Other participants' coins always
come from the miner, never from a wallet of the book. Every owner
transaction states its outputs and fee explicitly, so each amount the
acceptance test expects follows from the constants here, not from Core's
fee estimation. Exchange payouts and peer coins are ordinary Core sends;
their fees are not the owner's.

The builder is standard library only (run with `python3 -I`) and talks to
Core over its JSON-RPC port. It never opens a Kassiber book; see
`tests/integration/coinjoin_story.py` for that half.
"""
from __future__ import annotations

import base64
import ipaddress
import json
import time
import uuid
from decimal import Decimal
from typing import Any
from urllib import error, request
from urllib.parse import urlsplit

SAT = Decimal("0.00000001")
PAYOUT_A = 1_500_000
PAYOUT_B = 1_000_000
POOL = PAYOUT_A + PAYOUT_B
HOP_FEE = 1_000
# Seconds between blocks. The node's clock is moved with `setmocktime`, so
# no two steps share a timestamp. The story starts an hour back and ends
# before the real clock: Core skips blocks older than a wallet's birth time
# (less two hours), so every wallet is created at the story's clock and the
# whole story stays inside the window a later watch-only import rescans.
BLOCK_SPACING = 10
STORY_START = 3600

LANES = (
    "plain",
    "partial",
    "whirlpool",
    "wasabi",
    "joinmarket_taker",
    "joinmarket_maker",
    "payjoin_sent",
    "payjoin_received",
    "gap",
)


def check_core_url(url: str) -> None:
    parts = urlsplit(url)
    if not parts.hostname or parts.username is not None or parts.query or parts.fragment:
        raise ValueError("Invalid Core RPC endpoint")
    if parts.scheme == "https":
        return
    try:
        local = ipaddress.ip_address(parts.hostname).is_loopback
    except ValueError:
        local = parts.hostname == "localhost"
    if parts.scheme != "http" or not local:
        raise ValueError("Core RPC requires HTTPS outside loopback")


class Rpc:
    """A minimal Bitcoin Core JSON-RPC client."""

    def __init__(self, url: str, user: str, password: str, timeout: float = 300):
        check_core_url(url)
        self.url = url.rstrip("/")
        self.auth = "Basic " + base64.b64encode(f"{user}:{password}".encode()).decode()
        self.timeout = timeout

    def __call__(self, method: str, params: list | None = None, wallet: str | None = None) -> Any:
        endpoint = self.url + (f"/wallet/{wallet}" if wallet else "")
        body = json.dumps({"jsonrpc": "1.0", "id": "coinjoin-story", "method": method,
                           "params": params or []}).encode()
        req = request.Request(endpoint, data=body, headers={"Content-Type": "application/json"})
        req.add_unredirected_header("Authorization", self.auth)
        try:
            with request.urlopen(req, timeout=self.timeout) as response:
                decoded = json.loads(response.read())
        except error.HTTPError as exc:  # Core answers RPC errors with HTTP 500 and a body
            decoded = json.loads(exc.read() or b"{}")
        if decoded.get("error"):
            raise RuntimeError(f"Core {method} failed: {decoded['error']}")
        return decoded["result"]


def btc(sats: int) -> str:
    return format(Decimal(sats) * SAT, "f")


class Chain:
    """Wallets, coins and hand-built transactions on one regtest node."""

    def __init__(self, rpc: Rpc, tag: str | None = None):
        self.rpc = rpc
        if rpc("getblockchaininfo")["chain"] != "regtest":
            raise RuntimeError("The coinjoin story needs a regtest node")
        # Core wallet names are unique per run, so a reused node keeps working.
        self.tag = tag or f"cj{uuid.uuid4().hex[:8]}"
        self.wallets: set[str] = set()
        tip = rpc("getblockheader", [rpc("getbestblockhash")])
        self.clock = max(int(tip["time"]), int(time.time()) - STORY_START)

    def start(self) -> None:
        self.rpc("setmocktime", [self.clock])
        self.miner = self.wallet("miner")
        self.miner_address = self.address("miner")
        self.mine(110)

    # -- primitives ---------------------------------------------------------

    def wallet(self, name: str) -> str:
        full = f"{self.tag}-{name}"
        if full not in self.wallets:
            self.rpc("createwallet", [full, False, False, "", False, True, False])
            self.wallets.add(full)
        return full

    def address(self, name: str, change: bool = False) -> str:
        wallet = self.wallet(name)
        if change:
            return self.rpc("getrawchangeaddress", ["bech32"], wallet)
        return self.rpc("getnewaddress", ["", "bech32"], wallet)

    def mine(self, blocks: int = 1) -> int:
        for _ in range(blocks):
            self.clock += BLOCK_SPACING
            self.rpc("setmocktime", [self.clock])
            self.rpc("generatetoaddress", [1, self.miner_address])
        return self.clock

    def descriptors(self, name: str) -> dict[str, str]:
        found = {}
        for item in self.rpc("listdescriptors", [], self.wallet(name))["descriptors"]:
            if item["desc"].startswith("wpkh(") and item.get("active"):
                found["change" if item.get("internal") else "receive"] = item["desc"]
        if set(found) != {"receive", "change"}:
            raise RuntimeError(f"{name} has no active wpkh receive and change descriptors")
        return found

    def coins(self, name: str, txid: str | None = None) -> list[dict]:
        found = []
        for item in self.rpc("listunspent", [1], self.wallet(name)):
            if txid is None or item["txid"] == txid:
                found.append({"wallet": name, "txid": item["txid"], "vout": item["vout"],
                              "address": item["address"],
                              "sats": int(Decimal(str(item["amount"])) / SAT)})
        return sorted(found, key=lambda coin: (coin["txid"], coin["vout"]))

    def fund(self, name: str, sats: int) -> dict:
        """One coin of exactly `sats` for `name`, paid by the miner."""
        address = self.address(name)
        txid = self.rpc("sendtoaddress", [address, btc(sats)], self.miner)
        self.mine()
        return next(coin for coin in self.coins(name, txid) if coin["address"] == address)

    def send(self, inputs: list[dict], outputs: list[tuple[str, int]], *,
             fee: int, data: str | None = None) -> dict:
        """Sign `inputs` with every wallet that owns one; the fee must balance."""
        if sum(coin["sats"] for coin in inputs) - sum(value for _, value in outputs) != fee:
            raise RuntimeError(f"Transaction does not balance to fee {fee}: {inputs} -> {outputs}")
        outs: list[dict] = [{address: btc(value)} for address, value in outputs]
        if data:
            outs.append({"data": data})
        raw = self.rpc("createrawtransaction",
                       [[{"txid": coin["txid"], "vout": coin["vout"]} for coin in inputs], outs])
        complete = False
        for name in dict.fromkeys(coin["wallet"] for coin in inputs):
            signed = self.rpc("signrawtransactionwithwallet", [raw], self.wallet(name))
            raw, complete = signed["hex"], signed["complete"]
        if not complete:
            raise RuntimeError("Collaborative transaction is not fully signed")
        txid = self.rpc("sendrawtransaction", [raw, 0])
        at = self.mine()
        vouts = {}
        for vout, (address, _) in enumerate(outputs):
            vouts.setdefault(address, []).append(vout)
        return {"txid": txid, "fee": fee, "time": at,
                "outputs": [{"address": address, "sats": value, "vout": vout}
                            for vout, (address, value) in enumerate(outputs)]}

    def sweep(self, sources: list[str], to: str, fee: int = HOP_FEE) -> dict:
        inputs = [coin for name in sources for coin in self.coins(name)]
        return self.send(inputs, [(to, sum(coin["sats"] for coin in inputs) - fee)], fee=fee)


# -- the story ---------------------------------------------------------------


def _payouts(chain: Chain, target: str) -> dict:
    """Exchange A and B each pay `target` in a transaction of their own."""
    result = {}
    for key, sats in (("A", PAYOUT_A), ("B", PAYOUT_B)):
        address = chain.address(target)
        txid = chain.rpc("sendtoaddress", [address, btc(sats)], chain.wallet(f"exchange-{key.lower()}"))
        result[key] = {"txid": txid, "sats": sats, "time": chain.mine()}
    return result


def _deposit(chain: Chain, cold: str) -> dict:
    step = chain.sweep([cold], chain.address("exchange-c"))
    step["credit"] = step["outputs"][0]["sats"]
    return step


class Lane:
    def __init__(self, chain: Chain, name: str, prefix: str):
        self.chain = chain
        self.name = name
        self.prefix = prefix
        self.owned: list[str] = []
        self.steps: dict[str, dict] = {}
        self.peer_txids: set[str] = set()
        self.peer_addresses: set[str] = set()
        self.peer_outpoints: set[str] = set()
        self.facts: dict[str, Any] = {}

    def own(self, role: str) -> str:
        name = f"{self.prefix}-{role}"
        if name not in self.owned:
            self.chain.wallet(name)
            self.owned.append(name)
        return name

    def peer(self, role: str, sats: int) -> dict:
        coin = self.chain.fund(f"{self.prefix}-peer-{role}", sats)
        self.peer_txids.add(coin["txid"])
        self.peer_addresses.add(coin["address"])
        self.peer_outpoints.add(f"{coin['txid']}:{coin['vout']}")
        return coin

    def peer_address(self, role: str) -> str:
        address = self.chain.address(f"{self.prefix}-peer-{role}")
        self.peer_addresses.add(address)
        return address

    def record_shared(self, step: str, result: dict) -> dict:
        """Remember the peers' outputs of a collaborative transaction."""
        for output in result["outputs"]:
            if output["address"] in self.peer_addresses:
                self.peer_outpoints.add(f"{result['txid']}:{output['vout']}")
        self.steps[step] = result
        return result

    def payouts(self, role: str) -> list[dict]:
        name = self.own(role)
        self.payout = _payouts(self.chain, name)
        coins = self.chain.coins(name)
        by_txid = {coin["txid"]: coin for coin in coins}
        for payout in self.payout.values():
            payout["vout"] = by_txid[payout["txid"]]["vout"]
        return [by_txid[self.payout["A"]["txid"]], by_txid[self.payout["B"]["txid"]]]

    def deposit(self, cold: str) -> None:
        self.steps["deposit"] = _deposit(self.chain, cold)

    def describe(self) -> dict:
        return {
            "name": self.name,
            "wallets": {name.split("-", 1)[1]: self.chain.descriptors(name) for name in self.owned},
            "payouts": self.payout,
            "steps": self.steps,
            "facts": self.facts,
            "peers": {"txids": sorted(self.peer_txids), "addresses": sorted(self.peer_addresses),
                      "outpoints": sorted(self.peer_outpoints)},
        }


def lane_plain(lane: Lane) -> None:
    lane.payouts("main")
    lane.steps["to_cold"] = lane.chain.sweep([lane.own("main")], lane.chain.address(lane.own("cold")))
    lane.deposit(lane.own("cold"))


def lane_partial(lane: Lane) -> None:
    """Only 2,000,000 of the pooled payouts move on; the change stays."""
    pool = lane.payouts("main")
    chain = lane.chain
    lane.steps["to_cold"] = chain.send(pool, [
        (chain.address(lane.own("cold")), 2_000_000),
        (chain.address(lane.own("main"), change=True), POOL - 2_000_000 - HOP_FEE),
    ], fee=HOP_FEE)
    lane.deposit(lane.own("cold"))


WHIRLPOOL_DENOMINATION = 1_000_000
WHIRLPOOL_PREMIX = 1_000_302  # the pool denomination plus the newcomer's mining-fee share
TX0_FEE = 500
COORDINATOR_FEE = 50_000


def lane_whirlpool(lane: Lane) -> None:
    """Samourai Whirlpool: Tx0 (coordinator fee, OP_RETURN, badbank), two
    mixes, one free remix, then postmix and badbank to the cold wallet."""
    pool = lane.payouts("main")
    chain = lane.chain
    badbank = POOL - 2 * WHIRLPOOL_PREMIX - COORDINATOR_FEE - TX0_FEE
    coordinator = lane.peer_address("coordinator")
    tx0 = chain.send(pool, [
        (coordinator, COORDINATOR_FEE),
        (chain.address(lane.own("badbank")), badbank),
        (chain.address(lane.own("premix")), WHIRLPOOL_PREMIX),
        (chain.address(lane.own("premix")), WHIRLPOOL_PREMIX),
    ], fee=TX0_FEE, data="00" * 46)
    lane.record_shared("tx0", tx0)
    lane.facts.update(coordinator_fee=COORDINATOR_FEE, badbank=badbank)

    def mix(step: str, own: dict) -> dict:
        # A round always has premix newcomers paying the mining fee; a
        # remixing postmix coin pays nothing.
        newcomers = 3 if own["sats"] == WHIRLPOOL_DENOMINATION else 2
        peers = [lane.peer(f"{step}-{index}", WHIRLPOOL_PREMIX if index < newcomers else WHIRLPOOL_DENOMINATION)
                 for index in range(4)]
        inputs = [peers[0], own, *peers[1:]]
        outputs = [(lane.peer_address(f"{step}-{index}"), WHIRLPOOL_DENOMINATION) for index in range(4)]
        outputs.insert(2, (chain.address(lane.own("postmix")), WHIRLPOOL_DENOMINATION))
        fee = sum(coin["sats"] for coin in inputs) - 5 * WHIRLPOOL_DENOMINATION
        return lane.record_shared(step, chain.send(inputs, outputs, fee=fee))

    premix = chain.coins(lane.own("premix"))
    mix("mix1", premix[0])
    mix("mix2", premix[1])
    remixed = chain.coins(lane.own("postmix"), lane.steps["mix1"]["txid"])[0]
    mix("remix", remixed)
    lane.facts["own_mix_loss"] = WHIRLPOOL_PREMIX - WHIRLPOOL_DENOMINATION
    cold = chain.address(lane.own("cold"))
    lane.steps["postmix_to_cold"] = chain.sweep([lane.own("postmix")], cold)
    lane.steps["badbank_to_cold"] = chain.sweep([lane.own("badbank")], chain.address(lane.own("cold")))
    lane.deposit(lane.own("cold"))


# Wasabi 2 standard denominations for the owner's 2,500,000 sats; the
# remaining 398 sats are the owner's share of the round's mining fee.
WASABI_OWN = [1_062_882, 1_048_576, 262_144, 100_000, 20_000, 5_000, 1_000]
WASABI_PEERS = [
    ([2_500_000], [1_062_882, 1_048_576, 200_000, 100_000, 50_000]),
    ([1_200_000, 900_000], [1_062_882, 531_441, 500_000]),
    ([3_100_000], [1_048_576, 1_062_882, 531_441, 200_000, 100_000]),
    ([700_000, 650_000, 400_000], [1_048_576, 500_000, 200_000]),
    ([1_600_000], [1_062_882, 531_441]),
]
WASABI_PEER_FEE = 500


def lane_wasabi(lane: Lane) -> None:
    """WabiSabi round inside one wallet: both payouts in, standard
    denominations out, every peer adds its own change."""
    pool = lane.payouts("wallet")
    chain = lane.chain
    own_outputs = [(chain.address(lane.own("wallet"), change=True), value) for value in WASABI_OWN]
    peer_inputs, peer_outputs = [], []
    for index, (ins, outs) in enumerate(WASABI_PEERS):
        coins = [lane.peer(f"{index}-{n}", value) for n, value in enumerate(ins)]
        change = sum(ins) - WASABI_PEER_FEE - sum(outs)
        peer_inputs += coins
        peer_outputs += [(lane.peer_address(f"{index}-out"), value) for value in [*outs, change]]
    inputs = sorted(pool + peer_inputs, key=lambda coin: (-coin["sats"], coin["txid"]))
    outputs = sorted(own_outputs + peer_outputs, key=lambda output: (-output[1], output[0]))
    own_loss = POOL - sum(WASABI_OWN)
    fee = own_loss + WASABI_PEER_FEE * len(WASABI_PEERS)
    lane.record_shared("round", chain.send(inputs, outputs, fee=fee))
    lane.facts["own_loss"] = own_loss
    lane.steps["to_cold"] = chain.sweep([lane.own("wallet")], chain.address(lane.own("cold")))
    lane.deposit(lane.own("cold"))


JM_TAKER_AMOUNT = 2_000_000
JM_MAKER_FEE = 500
JM_TAKER_MINING_FEE = 800


def lane_joinmarket_taker(lane: Lane) -> None:
    """JoinMarket taker: the equal output goes to the owner's cold wallet;
    the owner pays three maker fees and the whole mining fee."""
    pool = lane.payouts("wallet")
    chain = lane.chain
    makers = [lane.peer(f"maker{index}", value) for index, value in enumerate([3_000_000, 2_500_000, 4_000_000])]
    own_change = POOL - JM_TAKER_AMOUNT - 3 * JM_MAKER_FEE - JM_TAKER_MINING_FEE
    outputs = [(chain.address(lane.own("cold")), JM_TAKER_AMOUNT)]
    for index, maker in enumerate(makers):
        outputs += [(lane.peer_address(f"maker{index}"), JM_TAKER_AMOUNT),
                    (lane.peer_address(f"maker{index}"), maker["sats"] - JM_TAKER_AMOUNT + JM_MAKER_FEE)]
    outputs.append((chain.address(lane.own("wallet"), change=True), own_change))
    lane.record_shared("coinjoin", chain.send(pool + makers, outputs, fee=JM_TAKER_MINING_FEE))
    lane.facts.update(maker_fees=3 * JM_MAKER_FEE, mining_fee=JM_TAKER_MINING_FEE,
                      own_loss=3 * JM_MAKER_FEE + JM_TAKER_MINING_FEE)
    lane.steps["change_to_cold"] = chain.sweep([lane.own("wallet")], chain.address(lane.own("cold")))
    lane.deposit(lane.own("cold"))


JM_MAKER_AMOUNT = 1_000_000


def lane_joinmarket_maker(lane: Lane) -> None:
    """JoinMarket maker: the owner offers payout A's coin and earns 500."""
    pool = lane.payouts("wallet")
    chain = lane.chain
    own = pool[0]  # payout A
    takers = [lane.peer("taker0", 1_000_000), lane.peer("taker1", 1_600_000)]
    other = lane.peer("maker", 2_200_000)
    taker_fee = 700
    outputs = [
        (lane.peer_address("taker-dest"), JM_MAKER_AMOUNT),
        (chain.address(lane.own("wallet")), JM_MAKER_AMOUNT),
        (lane.peer_address("maker"), JM_MAKER_AMOUNT),
        (chain.address(lane.own("wallet"), change=True), own["sats"] - JM_MAKER_AMOUNT + JM_MAKER_FEE),
        (lane.peer_address("maker"), other["sats"] - JM_MAKER_AMOUNT + JM_MAKER_FEE),
        (lane.peer_address("taker-change"),
         sum(coin["sats"] for coin in takers) - JM_MAKER_AMOUNT - 2 * JM_MAKER_FEE - taker_fee),
    ]
    lane.record_shared("coinjoin", chain.send([takers[0], own, other, takers[1]], outputs, fee=taker_fee))
    lane.facts["own_gain"] = JM_MAKER_FEE
    lane.steps["to_cold"] = chain.sweep([lane.own("wallet")], chain.address(lane.own("cold")))
    lane.deposit(lane.own("cold"))


PAYJOIN_PAYMENT = 600_000
PAYJOIN_SENT_FEE = 1_200


def lane_payjoin_sent(lane: Lane) -> None:
    """BIP 78 Payjoin the owner sends: the merchant adds an input and takes
    it back in its output; the owner pays the whole mining fee."""
    pool = lane.payouts("wallet")
    chain = lane.chain
    merchant = lane.peer("merchant", 800_000)
    own_change = POOL - PAYJOIN_PAYMENT - PAYJOIN_SENT_FEE
    outputs = [(lane.peer_address("merchant"), merchant["sats"] + PAYJOIN_PAYMENT),
               (chain.address(lane.own("wallet"), change=True), own_change)]
    lane.record_shared("payjoin", chain.send([pool[0], merchant, pool[1]], outputs, fee=PAYJOIN_SENT_FEE))
    lane.facts.update(payment=PAYJOIN_PAYMENT, mining_fee=PAYJOIN_SENT_FEE, own_change=own_change)
    lane.steps["to_cold"] = chain.sweep([lane.own("wallet")], chain.address(lane.own("cold")))
    lane.deposit(lane.own("cold"))


PAYJOIN_RECEIVED = 300_000


def lane_payjoin_received(lane: Lane) -> None:
    """BIP 78 Payjoin the owner receives for an invoice: the owner adds
    payout A's coin; the payer pays the fee."""
    pool = lane.payouts("wallet")
    chain = lane.chain
    payer = lane.peer("payer", 500_000)
    payer_fee = 900
    outputs = [(chain.address(lane.own("wallet")), pool[0]["sats"] + PAYJOIN_RECEIVED),
               (lane.peer_address("payer"), payer["sats"] - PAYJOIN_RECEIVED - payer_fee)]
    lane.record_shared("payjoin", chain.send([payer, pool[0]], outputs, fee=payer_fee))
    lane.facts["own_gain"] = PAYJOIN_RECEIVED
    lane.steps["to_cold"] = chain.sweep([lane.own("wallet")], chain.address(lane.own("cold")))
    lane.deposit(lane.own("cold"))


def lane_gap(lane: Lane) -> None:
    """Two wallets the book does not have sit between main and cold."""
    lane.payouts("main")
    chain = lane.chain
    lane.steps["to_hidden"] = chain.sweep([lane.own("main")], chain.address(f"{lane.prefix}-hidden"))
    lane.steps["hidden_hop"] = chain.sweep([f"{lane.prefix}-hidden"], chain.address(f"{lane.prefix}-hidden2"))
    lane.steps["to_cold"] = chain.sweep([f"{lane.prefix}-hidden2"], chain.address(lane.own("cold")))
    lane.facts["hidden_fees"] = 2 * HOP_FEE
    lane.deposit(lane.own("cold"))


BUILDERS = {
    "plain": lane_plain,
    "partial": lane_partial,
    "whirlpool": lane_whirlpool,
    "wasabi": lane_wasabi,
    "joinmarket_taker": lane_joinmarket_taker,
    "joinmarket_maker": lane_joinmarket_maker,
    "payjoin_sent": lane_payjoin_sent,
    "payjoin_received": lane_payjoin_received,
    "gap": lane_gap,
}
PREFIXES = {
    "plain": "plain", "partial": "part", "whirlpool": "wp", "wasabi": "ws",
    "joinmarket_taker": "jt", "joinmarket_maker": "jm", "payjoin_sent": "pjs",
    "payjoin_received": "pjr", "gap": "gap",
}


def build(rpc: Rpc, lanes: list[str] | tuple[str, ...] = LANES, tag: str | None = None) -> dict:
    """Build every requested lane; return the scenario the books are made from."""
    unknown = [name for name in lanes if name not in BUILDERS]
    if unknown:
        raise ValueError(f"Unknown coinjoin story lanes: {unknown}")
    chain = Chain(rpc, tag)
    try:
        chain.start()
        return _build(chain, lanes)
    finally:
        rpc("setmocktime", [0])


def _build(chain: Chain, lanes: list[str] | tuple[str, ...]) -> dict:
    rpc = chain.rpc
    for exchange in ("exchange-a", "exchange-b"):
        rpc("sendtoaddress", [chain.address(exchange), "5"], chain.miner)
    chain.mine()
    scenario: dict[str, Any] = {"tag": chain.tag, "lanes": {}}
    for name in lanes:
        lane = Lane(chain, name, PREFIXES[name])
        BUILDERS[name](lane)
        scenario["lanes"][name] = lane.describe()
    scenario["height"] = rpc("getblockcount")
    scenario["clock"] = chain.clock
    return scenario
