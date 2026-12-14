"""Coinjoin proof-of-funds acceptance story: books, owner answers, checks.

`tests/integration/coinjoin_chain.py` builds the story on a regtest node.
This module turns each lane into a Kassiber book through the public CLI only,
once with a Bitcoin Core RPC backend and once with Electrum (the harness's
Fulcrum), gives the owner's answers through the review surfaces the desktop
uses, and measures the result.
"""
from __future__ import annotations

import csv
import json
import os
import re
import shutil
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from tests.integration import cli as cli_runner
from tests.integration import coinjoin_chain as chain
from tests.integration.book import open_book, wait_for_electrum_height

BACKENDS = ("bitcoinrpc", "electrum")
EUR_PER_BTC = 30_000
MSAT = 1_000


class CliError(RuntimeError):
    def __init__(self, args: tuple[str, ...], envelope: Any, stderr: str):
        self.envelope = envelope
        error = envelope.get("error") if isinstance(envelope, dict) else None
        self.code = (error or {}).get("code") if isinstance(error, dict) else None
        self.message = (error or {}).get("message") if isinstance(error, dict) else None
        super().__init__(f"kassiber {' '.join(args)} failed: {json.dumps(envelope)[:2000]}\n{stderr[-1000:]}")


class Book:
    """One lane's data root, driven through `kassiber --machine`."""

    def __init__(self, root: Path):
        self.root = root

    def __call__(self, *args: str, secrets: dict[str, str] | None = None) -> Any:
        extra: list[Any] = []
        for flag, value in (secrets or {}).items():
            extra += [flag, cli_runner.InputFd(value.encode())]
        result = cli_runner.run(["--data-root", str(self.root), "--machine", *args, *extra],
                                capture_output=True, text=True, check=False, timeout=900)
        try:
            envelope = json.loads(result.stdout)
        except ValueError:
            envelope = {"raw": result.stdout[-2000:]}
        if result.returncode:
            raise CliError(args, envelope, result.stderr)
        return envelope.get("data")


def iso(timestamp: int) -> str:
    return datetime.fromtimestamp(timestamp, timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


STRIKE_HEADERS = ["Reference", "Date & Time (UTC)", "Transaction Type", "Amount EUR", "Fee EUR",
                  "Amount BTC", "Fee BTC", "BTC Price", "Cost Basis (EUR)", "Destination",
                  "Description", "Transaction Hash", "Note"]


def _sats_btc(sats: int) -> str:
    return f"{sats / 100_000_000:.8f}"


def strike_exports(lane: dict, directory: Path) -> dict[str, Path]:
    """Synthetic Strike exports: A and B buy and withdraw their payout,
    C receives the deposit. Every row names its on-chain txid, so custody
    links them to the owner's observed rows on its own."""
    directory.mkdir(parents=True, exist_ok=True)
    rows: dict[str, list[dict]] = {}
    for key, payout in lane["payouts"].items():
        eur = payout["sats"] * EUR_PER_BTC // 100_000_000
        rows[key] = [
            {"Reference": f"{key.lower()}-buy", "Date & Time (UTC)": iso(payout["time"] - 3600),
             "Transaction Type": "Buy", "Amount EUR": f"-{eur}", "Fee EUR": "0",
             "Amount BTC": _sats_btc(payout["sats"]), "BTC Price": str(EUR_PER_BTC)},
            {"Reference": f"{key.lower()}-withdraw", "Date & Time (UTC)": iso(payout["time"]),
             "Transaction Type": "Send", "Amount BTC": f"-{_sats_btc(payout['sats'])}",
             "BTC Price": str(EUR_PER_BTC), "Transaction Hash": payout["txid"]},
        ]
    deposit = lane["steps"]["deposit"]
    rows["C"] = [
        {"Reference": "c-deposit", "Date & Time (UTC)": iso(deposit["time"] + 30),
         "Transaction Type": "Receive", "Amount BTC": _sats_btc(deposit["credit"]),
         "BTC Price": str(EUR_PER_BTC), "Transaction Hash": deposit["txid"]},
    ]
    files = {}
    for key, selected in rows.items():
        path = directory / f"strike-exchange-{key.lower()}.csv"
        with path.open("w", newline="", encoding="utf-8") as stream:
            writer = csv.DictWriter(stream, fieldnames=STRIKE_HEADERS)
            writer.writeheader()
            writer.writerows(selected)
        files[key] = path
    return files


def create_book(root: Path, lane: dict, backend: str, *, core: dict, electrum_url: str) -> Book:
    """Wallets, sync, exchange exports and prices; no journals yet."""
    book = Book(root)
    name = lane["name"]
    book("init")
    book("workspaces", "create", "Coinjoin story")
    book("profiles", "create", name, "--workspace", "Coinjoin story", "--fiat-currency", "EUR",
         "--tax-country", "generic", "--gains-algorithm", "FIFO")
    if backend == "bitcoinrpc":
        book("backends", "create", "node", "--kind", "bitcoinrpc", "--url", core["url"],
             "--chain", "bitcoin", "--network", "regtest", "--timeout", "120",
             "--wallet-prefix", f"{core['tag']}-{name}",
             secrets={"--username-fd": core["user"], "--password-fd": core["password"]})
    else:
        book("backends", "create", "node", "--kind", "electrum", "--url", electrum_url,
             "--chain", "bitcoin", "--network", "regtest", "--timeout", "60", "--batch-size", "25")
    descriptors = root.parent / "descriptors"
    descriptors.mkdir(parents=True, exist_ok=True)
    for label, pair in lane["wallets"].items():
        receive, change = descriptors / f"{label}.receive", descriptors / f"{label}.change"
        receive.write_text(pair["receive"] + "\n")
        change.write_text(pair["change"] + "\n")
        book("wallets", "create", "--label", label, "--kind", "descriptor", "--backend", "node",
             "--chain", "bitcoin", "--network", "regtest",
             "--descriptor-file", str(receive), "--change-descriptor-file", str(change))
    for key, path in strike_exports(lane, root.parent / "exports").items():
        label = f"Exchange {key}"
        book("wallets", "create", "--label", label, "--kind", "strike")
        book("wallets", "import-strike", "--wallet", label, "--file", str(path))
        # Strike exports default to mainnet; these name regtest transactions.
        book("wallets", "update", "--wallet", label, "--config",
             json.dumps({"chain": "bitcoin", "network": "regtest", "source_file": str(path),
                         "source_format": "strike_csv"}))
    # The exchange rows go in first: a Core sync asks for a receipt's input
    # values only when a send in the book names its txid
    # (docs/reference/backends.md#bitcoin-core-rpc).
    book("wallets", "sync", "--all")
    rows = book("transactions", "list", "--limit", "500")
    for stamp in sorted({row["occurred_at"] for row in rows}):
        book("rates", "set", "BTC-EUR", stamp, str(EUR_PER_BTC))
    return book




# -- reading a book ------------------------------------------------------------

BARRIER_REASONS = {"custody_basis_barrier", "transfer_pair_dependency_blocked"}


def pages(book: Book, *args: str, key: str) -> tuple[dict, list]:
    """Every page of a cursor-paginated read; returns the first page and all items."""
    first = book(*args, "--limit", "100")
    items, page = list(first[key]), first
    while page.get("next_cursor"):
        page = book(*args, "--limit", "100", "--cursor", page["next_cursor"])
        items += page[key]
    return first, items


class Names:
    """Story names for the book's rows: steps by txid, exchange rows by key."""

    def __init__(self, book: Book, lane: dict):
        self.rows = {row["id"]: row for row in book("transactions", "list", "--limit", "500")}
        self.steps = {step["txid"]: name for name, step in lane["steps"].items()}
        for key, payout in lane["payouts"].items():
            self.steps[payout["txid"]] = f"payout_{key}"

    def step(self, transaction_id: str) -> str:
        row = self.rows.get(transaction_id)
        if row is None:
            return f"unknown:{transaction_id}"
        external = row.get("external_id") or ""
        if external.startswith("strike:"):
            return f"buy_{row['wallet'][-1]}" if external.endswith("-buy") else external
        return self.steps.get(external, f"unknown:{external}")

    def label(self, transaction_id: str) -> str:
        row = self.rows.get(transaction_id) or {}
        return f"{self.step(transaction_id)}@{row.get('wallet')}/{row.get('direction')}"

    def find(self, step: str, wallet: str | None = None, direction: str | None = None) -> dict:
        found = [row for row in self.rows.values() if self.step(row["id"]) == step
                 and (wallet is None or row["wallet"] == wallet)
                 and (direction is None or row["direction"] == direction)]
        if len(found) != 1:
            raise AssertionError(f"Expected one row for {step} {wallet} {direction}, found {len(found)}")
        return found[0]


def own_outpoints_match(report: dict, lane: dict) -> bool:
    """Check both projections against the coins built on Core, including the free remix."""
    steps = lane["steps"]
    expected = {
        "whirlpool": ["mix1", "mix2", "remix"], "wasabi": ["round"],
        "joinmarket_maker": ["coinjoin"], "joinmarket_taker": ["coinjoin"],
        "payjoin_sent": ["payjoin"], "payjoin_received": ["payjoin"],
    }.get(lane["name"], [])
    rounds = report.get("shared_transactions", [])
    if sorted(row.get("txid", "") for row in rounds) != sorted(steps[k]["txid"] for k in expected):
        return False
    points = set()
    for row in rounds:
        txid = row["txid"]
        step = next(k for k in expected if steps[k]["txid"] == txid)
        outputs = {f"{txid}:{out['vout']}" for out in steps[step]["outputs"]
                   if out["address"] not in lane["peers"]["addresses"]}
        if sorted(row["own_outputs"]) != sorted(outputs):
            return False
        if lane["name"] == "whirlpool":
            parent, index = {"mix1": ("tx0", 2), "mix2": ("tx0", 3), "remix": ("mix1", 2)}[step]
            if row["own_inputs"] != [f"{steps[parent]['txid']}:{index}"]:
                return False
        else:
            keys = "A" if lane["name"] in ("joinmarket_maker", "payjoin_received") else "AB"
            payouts = [lane["payouts"][key] for key in keys]
            # Older retained scenarios did not persist Core's random change position.
            if sorted(p.split(":")[0] for p in row["own_inputs"]) != sorted(p["txid"] for p in payouts):
                return False
            for payout in payouts:
                if "vout" in payout and f"{payout['txid']}:{payout['vout']}" not in row["own_inputs"]:
                    return False
        points.update(outputs)
        points.update(row["own_inputs"])
    return sorted(report["disclosure_preview"].get("own_outpoints", [])) == sorted(points)


def held(book: Book, names: Names) -> list[str]:
    return sorted(f"{names.label(item['transaction_id'])}: {item.get('reason')}"
                  for item in book("journals", "quarantined"))


def questions(book: Book, names: Names) -> list[str]:
    """What the owner is asked: every held transaction that is not only
    waiting behind another one, and every missing-wallet gap candidate."""
    _, cases = pages(book, "review", "cases", key="cases")
    asked = {names.step(case["transaction_id"]) for case in cases if case["reason"] not in BARRIER_REASONS}
    gaps = book("transfers", "gaps", "list")["gaps"]
    asked |= {f"gap:{gap['source_wallet_label']}->{','.join(gap['destination_wallet_labels'])}"
              for gap in gaps if gap["status"] in ("needs_review", "conflicting")}
    return sorted(asked)


def exchange_links(book: Book) -> list[str]:
    linked = set()
    for pair in book("journals", "transfers", "list")["same_asset_transfers"]:
        if pair.get("pairing_source") == "exchange_txid_exact":
            for wallet in (pair["from_wallet"], pair["to_wallet"]):
                if wallet.startswith("Exchange "):
                    linked.add(wallet[-1])
    return sorted(linked)


def journal_totals(book: Book) -> dict[str, int]:
    """Journal quantities by entry type. Acquisitions in the owner's own
    wallets (a receipt the owner classified) are kept apart from the
    exchange purchases."""
    totals: dict[str, int] = {}
    for entry in book("journals", "list", "--limit", "5000"):
        kind = entry["entry_type"]
        if kind == "acquisition" and not entry["wallet"].startswith("Exchange "):
            kind = "acquisition_in_own_wallet"
        totals[kind] = totals.get(kind, 0) + int(entry["quantity_msat"])
    return dict(sorted(totals.items()))


def holdings(root: Path) -> dict[str, int]:
    """What the journals say each wallet holds at the end, in msat."""
    conn = open_book(root, readonly=True)
    try:
        rows = conn.execute(
            "SELECT w.label, h.quantity FROM journal_wallet_holdings h JOIN wallets w ON w.id = h.wallet_id"
        ).fetchall()
    finally:
        conn.close()
    found: dict[str, int] = {}
    for row in rows:
        found[row["label"]] = found.get(row["label"], 0) + int(row["quantity"])
    return dict(sorted((label, quantity) for label, quantity in found.items() if quantity))


# -- owner answers ---------------------------------------------------------------

SHARED_RESIDUAL_OPERATION = "shared_residual_classification"


def _review(book: Book, operations: list[dict], work: Path, key: str) -> str:
    work.mkdir(parents=True, exist_ok=True)
    cases = book("review", "cases", "--limit", "1")
    operations_file = work / f"{key}-operations.json"
    operations_file.write_text(json.dumps(operations, indent=2))
    try:
        plan = book("review", "plan", "--operations-file", str(operations_file),
                    "--expected-input-version", str(cases["input_version"]))
    except CliError as exc:
        return f"refused: {exc.code}: {exc.message}"
    plan_file = work / f"{key}-plan.json"
    plan_file.write_text(json.dumps({"kind": "review.plan", "data": plan}))
    book("review", "apply", "--artifact-file", str(plan_file), "--idempotency-key", f"coinjoin-story-{key}")
    return "applied"


def apply_answer(book: Book, names: Names, lane: dict, answer: dict, work: Path, index: int) -> str:
    kind = answer["type"]
    reason = answer["reason"]
    if kind == "shared_residual":
        operation = {"type": SHARED_RESIDUAL_OPERATION,
                     "txids": [lane["steps"][step]["txid"] for step in answer["steps"]],
                     "classification": answer["classification"], "reason": reason}
        if "amount_msat" in answer:
            operation["amount_msat"] = str(answer["amount_msat"])
        return _review(book, [operation], work, f"answer-{index}")
    if kind == "acquisition_kind":
        row = names.find(answer["step"], wallet=answer["wallet"], direction="inbound")
        try:
            book("metadata", "records", "kind", "set", "--transaction", row["id"],
                 "--kind", answer["kind"], "--reason", reason)
        except CliError as exc:
            return f"refused: {exc.code}: {exc.message}"
        return "applied"
    if kind == "gap_bridge":
        gaps = [gap for gap in book("transfers", "gaps", "list")["gaps"]
                if gap["source_wallet_label"] == answer["source"]
                and gap["destination_wallet_labels"] == answer["destinations"]]
        if len(gaps) != 1:
            return f"refused: {len(gaps)} matching gap candidates"
        gap_id = gaps[0]["gap_id"]
        for action, extra in (("create", []), ("classify_residual", ["--classification", answer["residual"]])):
            cases = book("review", "cases", "--limit", "1")
            try:
                book("transfers", "gaps", "plan", "--action", action, "--gap-id", gap_id, *extra,
                     "--reason", reason)
                book("transfers", "gaps", "apply", "--action", action, "--gap-id", gap_id, *extra,
                     "--reason", reason, "--expected-input-version", str(cases["input_version"]))
            except CliError as exc:
                return f"refused at {action}: {exc.code}: {exc.message}"
            book("journals", "process")
        return "applied"
    raise ValueError(f"Unknown answer type {kind}")


def report_roots(report: dict, names: Names) -> dict[str, int]:
    """Where the report's trace starts, by story name, with the amount it
    requires from each start: an exchange purchase is `A`/`B`, any other
    start its step name."""
    nodes = {node["id"]: node for node in report["graph"]["nodes"]}
    incoming = {edge["to"] for edge in report["graph"]["edges"]}
    outgoing: dict[str, list[str]] = {}
    for edge in report["graph"]["edges"]:
        outgoing.setdefault(edge["from"], []).append(edge["to"])
    roots: dict[str, int] = {}
    for node_id, node in nodes.items():
        if node_id in incoming:
            continue
        anchor = node
        if node["node_type"] == "source":
            targets = [nodes[target] for target in outgoing.get(node_id, []) if target in nodes]
            anchor = targets[0] if len(targets) == 1 else node
        if anchor.get("transaction_id"):
            step = names.step(anchor["transaction_id"])
            key = step[-1] if step.startswith("buy_") else step
        else:
            key = f"source:{node.get('source_type')}"
        roots[key] = roots.get(key, 0) + int(node.get("required_amount_msat") or 0)
    return dict(sorted(roots.items()))


def peer_references(report: dict, lane: dict) -> list[str]:
    """Every other participant's txid, address or outpoint the report names,
    as text (`txid:vout`) or as an object with `txid` and `vout`."""
    peers = lane["peers"]
    text = json.dumps(report)
    found = {ref for ref in [*peers["txids"], *peers["addresses"]] if ref in text}
    outpoints = set(peers["outpoints"])
    # Output 1 and output 14 can belong to different participants.
    found.update(outpoints.intersection(re.findall(r"[0-9a-f]{64}:[0-9]+", text)))

    def walk(value: Any) -> None:
        if isinstance(value, dict):
            if f"{value.get('txid')}:{value.get('vout')}" in outpoints:
                found.add(f"{value['txid']}:{value['vout']}")
            for item in value.values():
                walk(item)
        elif isinstance(value, list):
            for item in value:
                walk(item)

    walk(report)
    return sorted(found)


def source_funds(book: Book, names: Names, wallet: str) -> dict:
    target = names.find("deposit", wallet=wallet)["id"]
    book("source-funds", "assemble", "--target-transaction", target)
    report = book("reports", "source-funds", "--target-transaction", target, "--evidence-grades")
    return report


def blockers(report: dict) -> list[str]:
    return sorted({blocker["code"] for blocker in report["explain_gates"]["blockers"]})


# -- one lane ------------------------------------------------------------------------


def run_lane(root: Path, lane: dict, backend: str, *, core: dict | None = None,
             electrum_url: str | None = None, synced: Path | None = None) -> dict:
    """Build the lane's book, answer as the owner, measure every check.

    The book right after its sync is kept beside it (`synced`); passing such
    a copy as `synced` replays everything after the sync without a node."""
    if synced is None:
        book = create_book(root, lane, backend, core=core or {}, electrum_url=electrum_url or "")
        shutil.copytree(root, root.parent / "synced")
    else:
        shutil.copytree(synced, root.parent / "synced")
        shutil.copytree(synced, root)
        book = Book(root)
    spec = LANE_SPECS[lane["name"]]
    measured: dict[str, Any] = {}
    diagnostics: dict[str, Any] = {}
    automatic = book("journals", "process")
    names = Names(book, lane)
    measured["auto.exchange_links"] = exchange_links(book)
    measured["auto.questions"] = questions(book, names)
    diagnostics["auto.held"] = held(book, names)
    diagnostics["auto.custody"] = automatic["custody_quantity"]
    for index, answer in enumerate(spec["answers"]):
        measured[f"answer.{index}.{answer['type']}"] = apply_answer(
            book, names, lane, answer, root.parent / "answers", index)
    final = book("journals", "process")
    names = Names(book, lane)
    totals = journal_totals(book)
    diagnostics["final.held"] = held(book, names)
    diagnostics["final.journal_totals_msat"] = totals
    measured["final.quarantined"] = final["quarantined"]
    measured["final.custody_blocked"] = final["custody_quantity"]["blocked"]
    measured["final.acquisitions_msat"] = totals.get("acquisition", 0)
    # A receipt classified as income books an acquisition in its wallet and
    # an income entry of the same quantity; the income entry is the check.
    measured["final.income_msat"] = totals.get("income", 0)
    measured["final.disposals_msat"] = -totals.get("disposal", 0)
    measured["final.fees_msat"] = -sum(value for kind, value in totals.items()
                                       if kind == "fee" or kind.endswith("_fee"))
    measured["final.holdings_msat"] = holdings(root)
    for prefix, wallet in (("sof", "cold"), ("exchange", "Exchange C")):
        report = source_funds(book, names, wallet)
        roots = report_roots(report, names)
        if prefix == "sof":
            measured["sof.purchases_rooted_automatically"] = sorted(key for key in ("A", "B") if key in roots)
        measured[f"{prefix}.blockers"] = blockers(report)
        measured[f"{prefix}.exportable"] = report["explain_gates"]["exportable"]
        measured[f"{prefix}.roots_msat"] = roots
        measured[f"{prefix}.peer_references"] = peer_references(report, lane)
        breakdown = {row["grade"]: row["amount_msat"] for row in report["evidence_grades"]["breakdown"]}
        measured[f"{prefix}.graded_msat"] = sum(breakdown.values())
        measured[f"{prefix}.untraced"] = breakdown["untraced"]
        measured[f"{prefix}.gap_msat"] = breakdown["owner_declared_gap"]
        measured[f"{prefix}.confirmed_msat"] = breakdown["owner_confirmed"]
        measured[f"{prefix}.deferred"] = len(report["simplified_flow"]["deferred_privacy_hops"])
        rounds = report.get("shared_transactions", [])
        measured[f"{prefix}.shared"] = len(rounds)
        measured[f"{prefix}.classifications"] = sorted(row["classification"] for row in rounds)
        measured[f"{prefix}.rounds_reconcile"] = all(
            row["own_in_msat"] + row["acquisition_msat"]
            == row["own_out_msat"] + row["network_fee_msat"] + row["disposal_msat"]
            and row["evidence_grade"] == "proven"
            and (row["classification"] == "balanced" or row.get("classification_grade") == "owner_confirmed")
            for row in rounds)
        measured[f"{prefix}.purchase_grades"] = sorted(
            edge["evidence_grade"] for edge in report["graph"]["edges"]
            if edge.get("source_backing") == "exchange_record")
        measured[f"{prefix}.route_fee_msat"] = report["allocations"].get(
            "route_difference_explanation", {}).get("fee_msat")
        diagnostics[f"{prefix}.gates"] = report["explain_gates"]
    target = names.find("deposit", wallet="Exchange C")["id"]
    def disclosed(mode: str, *extra: str) -> dict:
        return book("reports", "source-funds", "--target-transaction", target, "--evidence-grades",
                    "--reveal-mode", mode, *extra)
    standard = disclosed("standard")
    measured["standard.private"] = (standard["reveal_mode"] == "standard"
                                    and not standard["disclosure_preview"].get("own_outpoints")
                                    and all(not row.get("own_inputs") and not row.get("own_outputs")
                                            for row in standard.get("shared_transactions", []))
                                    and not peer_references(standard, lane))
    full = disclosed("full")
    measured["full.peer_references"] = peer_references(full, lane)
    measured["full.outpoints"] = own_outpoints_match(full, lane)
    for mode in ("minimal", "labels_only"):
        hidden = disclosed(mode)
        refs = {step["txid"] for step in (*lane["steps"].values(), *lane["payouts"].values())}
        if mode == "minimal":
            refs.discard(lane["steps"]["deposit"]["txid"])
        encoded = json.dumps(hidden)
        measured[f"{mode}.hidden"] = (not any(ref in encoded for ref in refs)
                                      and not hidden["disclosure_preview"].get("own_outpoints")
                                      and not peer_references(hidden, lane))
    if lane["name"] == "whirlpool":
        # The remix's input must respect a hidden parent even in full mode.
        mix = lane["steps"]["mix1"]["txid"]
        overrides = [arg for row in names.rows.values() if row["external_id"] == mix
                     for arg in ("--reveal-override", row["id"] + "=hide")]
        measured["full.hidden_parent"] = bool(overrides) and mix not in json.dumps(disclosed("full", *overrides))
    result = {"lane": lane["name"], "backend": backend, "data_root": str(root),
              "measured": measured, "diagnostics": diagnostics}
    (root.parent / "result.json").write_text(json.dumps(result, indent=1, sort_keys=True))
    return result


# -- what each lane should come to -------------------------------------------------

def _msat(sats: int) -> int:
    return sats * MSAT


def _pro_rata(demand_sats: int) -> dict[str, int]:
    """Pooled payouts A and B fund a demand in proportion (decision 7)."""
    if (demand_sats * MSAT * chain.PAYOUT_A) % chain.POOL:
        raise ValueError("Story amounts must split into whole msat")
    a = demand_sats * MSAT * chain.PAYOUT_A // chain.POOL
    return {"A": a, "B": demand_sats * MSAT - a}


FULL = {"A": _msat(chain.PAYOUT_A), "B": _msat(chain.PAYOUT_B)}
HOPS = 2 * chain.HOP_FEE  # to the cold wallet, then the deposit
MIX_SHARE = chain.WHIRLPOOL_PREMIX - chain.WHIRLPOOL_DENOMINATION

# Each lane: the owner's answers in the order the owner gives them (`reason`
# is what the owner types), the questions Kassiber should ask before them,
# and the journals and report it should come to after them. Every amount is
# independent arithmetic over coinjoin_chain's constants. Fees are every
# network, coordinator-free mining and residual fee the owner paid;
# disposals are payments to someone else and service fees.
LANE_SPECS: dict[str, dict] = {
    "plain": {"questions": [], "answers": [], "fees": HOPS, "disposals": 0, "income": 0, "roots": FULL},
    "partial": {
        "questions": [], "answers": [], "fees": HOPS, "disposals": 0, "income": 0,
        "left": {"main": chain.POOL - 2_000_000 - chain.HOP_FEE},
        # Only the cold wallet's 2,000,000 and its fee leave the pool.
        "roots": _pro_rata(2_000_000 + chain.HOP_FEE),
    },
    "whirlpool": {
        # Two mixes cost a premix newcomer's fee share each and are one
        # batchable answer; the free remix needs none.
        "questions": ["mix1", "mix2"],
        "answers": [{"type": "shared_residual", "steps": ["mix1", "mix2"], "classification": "network_fee",
                     "reason": "My share of each Whirlpool round's mining fee"}],
        "fees": chain.TX0_FEE + 2 * MIX_SHARE + 3 * chain.HOP_FEE,
        "disposals": chain.COORDINATOR_FEE, "income": 0, "roots": FULL,
    },
    "wasabi": {
        "questions": ["round"],
        "answers": [{"type": "shared_residual", "steps": ["round"], "classification": "network_fee",
                     "reason": "My share of the Wasabi round's mining fee"}],
        "fees": chain.POOL - sum(chain.WASABI_OWN) + HOPS, "disposals": 0, "income": 0, "roots": FULL,
    },
    "joinmarket_taker": {
        "questions": ["coinjoin"],
        "answers": [{"type": "shared_residual", "steps": ["coinjoin"], "classification": "service_fee",
                     "amount_msat": _msat(3 * chain.JM_MAKER_FEE),
                     "reason": "Three maker fees; the rest is the mining fee I paid as taker"}],
        "fees": chain.JM_TAKER_MINING_FEE + HOPS, "disposals": 3 * chain.JM_MAKER_FEE, "income": 0, "roots": FULL,
    },
    "joinmarket_maker": {
        "questions": ["coinjoin"],
        "answers": [{"type": "acquisition_kind", "step": "coinjoin", "wallet": "wallet", "kind": "income",
                     "reason": "JoinMarket maker fee I earned"}],
        "fees": HOPS, "disposals": 0, "income": chain.JM_MAKER_FEE,
        "roots": {**FULL, "coinjoin": _msat(chain.JM_MAKER_FEE)},
    },
    "payjoin_sent": {
        "questions": ["payjoin"],
        "answers": [{"type": "shared_residual", "steps": ["payjoin"], "classification": "external_payment",
                     "amount_msat": _msat(chain.PAYJOIN_PAYMENT),
                     "reason": "Paid the merchant's invoice by Payjoin; the rest is the mining fee"}],
        "fees": chain.PAYJOIN_SENT_FEE + HOPS, "disposals": chain.PAYJOIN_PAYMENT, "income": 0,
        # Only the change goes on; the payment and its fee stay behind.
        "roots": _pro_rata(chain.POOL - chain.PAYJOIN_PAYMENT - chain.PAYJOIN_SENT_FEE),
    },
    "payjoin_received": {
        "questions": ["payjoin"],
        "answers": [{"type": "acquisition_kind", "step": "payjoin", "wallet": "wallet", "kind": "income",
                     "reason": "Invoice paid to me by Payjoin"}],
        "fees": HOPS, "disposals": 0, "income": chain.PAYJOIN_RECEIVED,
        "roots": {**FULL, "payjoin": _msat(chain.PAYJOIN_RECEIVED)},
    },
    "gap": {
        "questions": ["gap:main->cold"],
        "answers": [{"type": "gap_bridge", "source": "main", "destinations": ["cold"], "residual": "network_fee",
                     "reason": "My own wallets in between; the difference is their network fees"}],
        # To the first hidden wallet, the two hidden hops, the deposit.
        "fees": 4 * chain.HOP_FEE, "disposals": 0, "income": 0, "roots": FULL,
    },
}


def targets(name: str) -> dict[str, Any]:
    spec = LANE_SPECS[name]
    expected: dict[str, Any] = {
        "auto.exchange_links": ["A", "B", "C"],
        "auto.questions": spec["questions"],
    }
    for index, answer in enumerate(spec["answers"]):
        expected[f"answer.{index}.{answer['type']}"] = "applied"
    expected.update({
        "final.quarantined": 0,
        "final.custody_blocked": False,
        "final.acquisitions_msat": _msat(chain.POOL),
        "final.income_msat": _msat(spec["income"]),
        "final.disposals_msat": _msat(spec["disposals"]),
        "final.fees_msat": _msat(spec["fees"]),
        # Everything not spent ends at exchange C, except what a lane leaves behind.
        "final.holdings_msat": dict(sorted({
            "Exchange C": _msat(chain.POOL + spec["income"] - spec["fees"] - spec["disposals"]
                                - sum(spec.get("left", {}).values())),
            **{wallet: _msat(sats) for wallet, sats in spec.get("left", {}).items()},
        }.items())),
        "sof.purchases_rooted_automatically": ["A", "B"],
        "standard.private": True,
        "full.peer_references": [],
        "full.outpoints": True,
        "minimal.hidden": True,
        "labels_only.hidden": True,
    })
    if name == "whirlpool":
        expected["full.hidden_parent"] = True
    deposit = expected["final.holdings_msat"]["Exchange C"]
    for prefix in ("sof", "exchange"):
        expected.update({
            f"{prefix}.blockers": [],
            f"{prefix}.exportable": True,
            f"{prefix}.roots_msat": spec["roots"],
            f"{prefix}.peer_references": [],
            f"{prefix}.graded_msat": deposit,
            f"{prefix}.untraced": 0,
            f"{prefix}.gap_msat": deposit if name == "gap" else 0,
            f"{prefix}.confirmed_msat": {"joinmarket_maker": 499_600, "payjoin_received": 299_785_714}.get(name, 0),
            f"{prefix}.deferred": 0,
            f"{prefix}.purchase_grades": ["declared_source", "declared_source"],
            f"{prefix}.rounds_reconcile": True,
            f"{prefix}.route_fee_msat": _msat(HOPS if name == "payjoin_sent" else spec["fees"]),
            f"{prefix}.classifications": {
                "whirlpool": ["balanced", "network_fee", "network_fee"],
                "joinmarket_taker": ["service_fee"], "joinmarket_maker": ["income"],
                "payjoin_sent": ["external_payment"], "payjoin_received": ["income"],
                "wasabi": ["network_fee"],
            }.get(name, []),
            f"{prefix}.shared": {"whirlpool": 3, "plain": 0, "partial": 0, "gap": 0}.get(name, 1),
        })
    return expected


def evaluate(name: str, backend: str, measured: dict) -> list[str]:
    """Every check is required on both backends."""
    if backend not in BACKENDS:
        raise ValueError(f"Unknown backend {backend}")
    return [f"{check}: {measured.get(check, '<not measured>')!r}, target {target!r}"
            for check, target in targets(name).items() if measured.get(check) != target]


def today_table(results: dict) -> dict[str, dict[str, Any]]:
    """Every check short of its target, per lane, with its value per
    backend for diagnosing regressions."""
    table: dict[str, dict[str, Any]] = {}
    for result in results.values():
        name, backend = result["lane"], result["backend"]
        if "measured" not in result:
            table.setdefault(name, {}).setdefault("execution", {})[backend] = "failed"
            continue
        for check, target in targets(name).items():
            actual = result["measured"].get(check)
            if actual != target:
                table.setdefault(name, {}).setdefault(check, {})[backend] = actual
    for checks in table.values():
        for check, values in checks.items():
            if set(values) == set(BACKENDS) and values["bitcoinrpc"] == values["electrum"]:
                checks[check] = values["bitcoinrpc"]
    return table


def run_story(out: Path, scenario: dict, *, core: dict | None = None, electrum_url: str | None = None,
              lanes: list[str] | None = None, backends: list[str] | None = None,
              replay_from: Path | None = None) -> dict:
    results = {}
    for name in dict.fromkeys(lanes or scenario["lanes"]):
        selected = backends or BACKENDS
        if replay_from and not backends:
            selected = [b for b in BACKENDS if (replay_from / b / name / "synced").is_dir()]
            if not selected:
                # A retained replay may contain a subset of the scenario.
                if lanes:
                    raise ValueError(f"No synced books for {name}")
                continue
        for backend in dict.fromkeys(selected):
            root = out / backend / name / "data"
            synced = replay_from / backend / name / "synced" if replay_from else None
            result = run_lane(root, scenario["lanes"][name], backend, core=core, electrum_url=electrum_url,
                              synced=synced)
            result["failures"] = evaluate(name, backend, result["measured"])
            results[f"{name}/{backend}"] = result
    if not results:
        raise ValueError("No matching synced books for replay")
    (out / "summary.json").write_text(json.dumps(results, indent=1, sort_keys=True))
    (out / "today.json").write_text(json.dumps(today_table(results), indent=1, sort_keys=True))
    return results


def claim_output(out: Path) -> None:
    """Reserve an empty destination before building a chain or copying a replay."""
    out.mkdir(parents=True, exist_ok=True)
    if any(out.iterdir()):
        raise ValueError(f"Coinjoin story output {out} must be empty")
    try:
        # Two runs can both see an empty directory. Only one can create this file.
        (out / ".coinjoin-story").touch(exist_ok=False)
    except FileExistsError as exc:
        raise ValueError(f"Coinjoin story output {out} is already in use") from exc


def main(argv: list[str] | None = None) -> int:
    """Build the story on the node `KASSIBER_REGTEST_CORE_URL` names and keep
    the books under `--out` (`<out>/<backend>/<lane>/data`, the synced book
    before any journal run beside it as `synced`). `--replay-from` an earlier
    `--out` replays everything after the sync on copies, without a node."""
    import argparse

    parser = argparse.ArgumentParser(description=main.__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--replay-from", type=Path)
    parser.add_argument("--lane", action="append", choices=chain.LANES)
    parser.add_argument("--backend", action="append", choices=BACKENDS)
    args = parser.parse_args(argv)
    if args.lane:
        args.lane = list(dict.fromkeys(args.lane))
    try:
        claim_output(args.out)
    except (ValueError, OSError) as exc:
        parser.error(str(exc))
    if args.replay_from:
        # Everything after the sync is local; prove it.
        os.environ["KASSIBER_NO_EGRESS"] = "1"
        scenario = json.loads((args.replay_from / "scenario.json").read_text())
        shutil.copy(args.replay_from / "scenario.json", args.out / "scenario.json")
        results = run_story(args.out, scenario, lanes=args.lane, backends=args.backend,
                            replay_from=args.replay_from)
    else:
        core = {"url": os.environ["KASSIBER_REGTEST_CORE_URL"], "user": os.environ["KASSIBER_REGTEST_RPC_USER"],
                "password": os.environ["KASSIBER_REGTEST_RPC_PASSWORD"]}
        electrum_url = os.environ.get("KASSIBER_REGTEST_ELECTRUM_URL") or (
            f"tcp://127.0.0.1:{os.environ.get('KASSIBER_REGTEST_BITCOIN_ELECTRUM_PORT', '18543')}")
        rpc = chain.Rpc(core["url"], core["user"], core["password"])
        scenario = chain.build(rpc, args.lane or chain.LANES)
        (args.out / "scenario.json").write_text(json.dumps(scenario, indent=1))
        core["tag"] = scenario["tag"]
        if "electrum" in (args.backend or BACKENDS):
            wait_for_electrum_height(electrum_url, scenario["height"])
        results = run_story(args.out, scenario, core=core, electrum_url=electrum_url,
                            lanes=args.lane, backends=args.backend)
    failed = 0
    for key, result in results.items():
        print(f"{key}: {'ok' if not result['failures'] else 'FAIL'}")
        for failure in result["failures"]:
            failed += 1
            print(f"  {failure}")
    print(f"books: {args.out}")
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
