"""Real Core movements plus synthetic Strike exports through production imports.

The fixture provider is not a live exchange connection. Explicitly reviewed
exports can explain custody, but never acquire native observer authority.
"""
from __future__ import annotations

import csv
from datetime import datetime, timezone
from decimal import Decimal
import json
from pathlib import Path
import uuid
from typing import Any, Callable, Mapping

from tests.integration.book import bitcoinrpc_wallet_name, daemon_call
from tests.integration.book import open_book as open_db

D = Decimal
HEADERS = ["Reference", "Date & Time (UTC)", "Transaction Type", "Amount EUR", "Fee EUR",
           "Amount BTC", "Fee BTC", "BTC Price", "Cost Basis (EUR)", "Destination",
           "Description", "Transaction Hash", "Note"]
# Independent arithmetic: buy 0.01 for 1001; withdraw 0.006 + 0.0001 charge;
# return 0.002 + 0.00001 network fee; sell 0.001 for 150 - 1 EUR. Strike's
# `Amount BTC` is the whole debit with `Fee BTC` in it, and a sale's
# `Amount EUR` is the proceeds it credited after `Fee EUR`
# (docs/reference/imports.md#strike).
EXPECTED = {
    "platform_quantity_msat": 490_000_000,
    "self_custody_quantity_msat": 399_000_000,
    "combined_quantity_msat": 889_000_000,
    "remaining_basis_eur": "889.889",
    "sale_proceeds_eur": "149",
    "sale_basis_eur": "100.1",
}


def _iso(timestamp: int) -> str:
    return datetime.fromtimestamp(timestamp, timezone.utc).isoformat().replace("+00:00", "Z")


def write_exports(
    artifact_dir: Path,
    *,
    txids: Mapping[str, str],
    times: Mapping[str, str],
) -> dict[str, Path]:
    artifact_dir.mkdir(parents=True, exist_ok=True)
    rows = [
        {
            "Reference": "demo-buy", "Date & Time (UTC)": times["buy_time"],
            "Transaction Type": "Buy", "Amount EUR": "-1000",
            "Fee EUR": "1", "Amount BTC": "0.01000000",
        },
        {
            "Reference": "demo-withdraw", "Date & Time (UTC)": times["withdrawal_time"],
            "Transaction Type": "Send", "Amount BTC": "-0.00610000",
            "Fee BTC": "0.00010000", "BTC Price": "100100",
            "Transaction Hash": txids["withdrawal"],
        },
        {
            "Reference": "demo-deposit", "Date & Time (UTC)": times["deposit_time"],
            "Transaction Type": "Receive", "Amount BTC": "0.00200000",
            "BTC Price": "100100", "Transaction Hash": txids["deposit"],
        },
        {
            "Reference": "demo-sell", "Date & Time (UTC)": times["sell_time"],
            "Transaction Type": "Sell", "Amount EUR": "149",
            "Fee EUR": "1", "Amount BTC": "-0.00100000",
        },
    ]
    files = {}
    for name, selected in (("incomplete", rows[1: ]), ("complete", rows)):
        path = artifact_dir / f"strike-{name}.csv"
        with path.open("w", newline="", encoding="utf-8") as stream:
            writer = csv.DictWriter(stream, fieldnames=HEADERS)
            writer.writeheader()
            writer.writerows(selected)
        files[name] = path
    return files


def _read_state(
    data_root: Path, profile_id: str, native_wallet_id: str,
) -> dict[str, Any]:
    conn = open_db(str(data_root))
    try:
        holdings = conn.execute(
            "SELECT wallet_id, quantity, cost_basis FROM journal_wallet_holdings WHERE profile_id=?",
            (profile_id,),
        ).fetchall()
        platform = sum(int(row["quantity"]) for row in holdings if row["wallet_id"] != native_wallet_id)
        own = sum(int(row["quantity"]) for row in holdings if row["wallet_id"] == native_wallet_id)
        sale = conn.execute(
            "SELECT j.proceeds, j.cost_basis FROM journal_entries j "
            "JOIN transactions t ON t.id=j.transaction_id "
            "WHERE j.profile_id=? AND t.external_id='strike:demo-sell' AND j.entry_type='disposal'",
            (profile_id,),
        ).fetchall()
        excluded = conn.execute(
            "SELECT count(*) FROM transactions WHERE profile_id=? AND excluded=1",
            (profile_id,),
        ).fetchone()[0]
        return {
            "platform_quantity_msat": platform, "self_custody_quantity_msat": own,
            "combined_quantity_msat": platform+own,
            "remaining_basis_eur": str(sum((D(str(row["cost_basis"])) for row in holdings), D(0))),
            "sale_proceeds_eur": str(sum((D(str(row["proceeds"])) for row in sale), D(0))),
            "sale_basis_eur": str(sum((D(str(row["cost_basis"])) for row in sale), D(0))),
            "excluded_transactions": excluded,
        }
    finally:
        conn.close()


def _withdrawal_evidence(data_root: Path, profile_id: str, txid: str) -> list[str]:
    conn = open_db(str(data_root))
    try:
        return [
            row["reason"]
            for row in conn.execute(
                "SELECT d.reason FROM journal_custody_decisions d "
                "JOIN transactions t ON t.id = d.target_transaction_id "
                "WHERE d.profile_id=? AND t.external_id=? ORDER BY d.decision_id",
                (profile_id, txid),
            )
        ]
    finally:
        conn.close()


def price_native_fixture_rows(
    data_root: Path,
    profile: Mapping[str, Any],
    native_wallet: Mapping[str, Any],
) -> None:
    """Audit row-specific synthetic valuations without touching shared rate cache.

    The product's metadata update (`ui.transactions.metadata.update`) records
    each price as an exact manual override with this reason.
    """
    conn = open_db(str(data_root), readonly=True)
    try:
        rows = conn.execute("SELECT id FROM transactions WHERE profile_id=? AND wallet_id=?",
                            (profile["id"], native_wallet["id"])).fetchall()
    finally:
        conn.close()
    if len(rows) != 2:
        raise RuntimeError("Exchange native wallet must contain exactly two observed movements")
    for row in rows:
        daemon_call(data_root, "ui.transactions.metadata.update", {
            "transaction": row["id"],
            "fiat_rate": "100100",
            "pricing_source_kind": "manual_override",
            "pricing_quality": "exact",
            "source": "cli",
            "reason": "Synthetic exchange fixture valuation; independent of historical market data",
        })


def reconcile_exports(
    *,
    data_root: Path,
    artifact_dir: Path,
    workspace: str,
    profile: Mapping[str, Any],
    native_wallet: Mapping[str, Any],
    txids: Mapping[str, str],
    times: Mapping[str, str],
    cli: Callable[..., dict[str, Any]],
    observed_native: bool = True,
) -> dict[str, Any]:
    """Public CLI import, missing-history hold, portable review and exact oracle.

    ``observed_native`` says the native rows came from watch-only sync with
    their transaction graphs; imported native rows prove no owned output, so
    the withdrawal is reviewed like the deposit.
    """
    scope = ("--workspace", workspace, "--profile", profile["id"])
    files = write_exports(artifact_dir, txids=txids, times=times)
    partial = cli(data_root, "wallets", "import-strike", *scope, "--file", str(files["incomplete"]))["data"]
    # These synthetic exchange references name genuine regtest transactions.
    # Ordinary Strike imports default to mainnet; configure the fixture's
    # actual connection scope before asking custody validation to join them.
    cli(data_root, "wallets", "update", *scope, "--wallet", partial["wallet"],
        "--config", json.dumps({"chain": "bitcoin", "network": "regtest",
                                "source_file": str(files["incomplete"]), "source_format": "strike_csv"}))
    cli(data_root, "journals", "process", *scope)
    incomplete = cli(data_root, "review", "cases", *scope, "--limit", "100")["data"]
    partial_rows = cli(data_root, "transactions", "list", *scope, "--limit", "100")["data"]
    withdrawal_ids = {row["id"] for row in partial_rows if row["external_id"] == txids["withdrawal"]
                      and row["wallet"] != native_wallet["label"]}
    rows = partial_rows
    def anchor(txid: str, owned: bool) -> str:
        matches = [row for row in rows if row["external_id"] == txid
                   and (row["wallet"] == native_wallet["label"]) == owned]
        if len(matches) != 1:
            raise RuntimeError(f"Expected one {'native' if owned else 'platform'} anchor for {txid}")
        return matches[0]["id"]
    components = []
    # Both routes are reviewed. Strike names the withdrawal's txid, but exact
    # automatic pairing needs the receipt's inputs valued, which a CLI sync
    # does not store; until then statement and observation hold as a recorded
    # transfer authority conflict. A deposit from the owned wallet to the
    # platform needs a component as well.
    routes = (
        ("withdrawal", False, 600_000_000, 10_000_000),
        ("deposit", True, 200_000_000, 1_000_000),
    )
    for key, source_owned, principal, fee in routes:
        components.append({
            "component_type": "manual_bridge", "evidence_kind": "manual_claim", "evidence_grade": "reviewed",
            "change_reason": "Synthetic Strike export reference and regtest transaction reviewed",
            "notes": f"Exchange {key}; reviewed export evidence, not native observer authority.",
            "legs": [
                {
                    "id": f"exchange-{key}-source", "role": "source",
                    "transaction": anchor(txids[key], source_owned),
                    "amount_msat": str(principal + fee),
                },
                {
                    "id": f"exchange-{key}-destination", "role": "destination",
                    "transaction": anchor(txids[key], not source_owned),
                    "amount_msat": str(principal),
                },
                {"id": f"exchange-{key}-fee", "role": "fee", "amount_msat": str(fee)},
            ],
        })
    operations = [{
        "type": "custody_component",
        "request": {"action": "create", "components": components, "activate": True},
    }]
    operations_file = artifact_dir / "review-operations.json"
    operations_file.write_text(json.dumps(operations, indent=2))
    # The platform's deposit row is graphless, so it cannot be paired
    # automatically with the genuine Core spend. Explain custody in a dry run
    # first, then prove that the missing purchase still blocks basis.
    incomplete_plan = cli(
        data_root, "review", "plan", *scope, "--operations-file", str(operations_file),
        "--expected-input-version", str(incomplete["input_version"]),
    )
    incomplete_plan_file = artifact_dir / "incomplete-review-plan.json"
    incomplete_plan_file.write_text(json.dumps(incomplete_plan, indent=2))
    incomplete_projection = incomplete_plan["data"]["after"]
    # The core names the missing purchase by how it surfaces: too few lots, the
    # reviewed route's basis barrier, or the statement/observation hold.
    missing_basis = {"insufficient_lots", "custody_basis_barrier", "recorded_transfer_authority_conflict"}
    if incomplete_projection["report_ready"] or not any(
        case["transaction_id"] in withdrawal_ids and case["reason"] in missing_basis
        for case in incomplete_projection["quarantines"]
    ):
        raise RuntimeError(
            "Missing purchase must hold the reviewed platform withdrawal for insufficient_lots: "
            f"{incomplete_projection}"
        )
    complete = cli(data_root, "wallets", "import-strike", *scope, "--file", str(files["complete"]))["data"]
    cases = cli(data_root, "review", "cases", *scope)["data"]
    plan = cli(data_root, "review", "plan", *scope, "--operations-file", str(operations_file),
               "--expected-input-version", str(cases["input_version"]))
    plan_file = artifact_dir / "review-plan.json"
    plan_file.write_text(json.dumps(plan, indent=2))
    receipt = cli(data_root, "review", "apply", *scope, "--artifact-file", str(plan_file),
                  "--idempotency-key", "regtest-exchange-lifecycle")["data"]
    if not receipt["verification"]["report_ready"]:
        raise RuntimeError(
            f"Complete exchange export and reviewed custody remain blocked: {receipt['verification']}"
        )
    withdrawal_reasons = _withdrawal_evidence(data_root, profile["id"], txids["withdrawal"])
    # Automatic txid pairing needs the receipt's graph fully valued; a CLI
    # sync leaves the exchange's inputs without amounts (the daemon's graph
    # follow-up fills them), so the reviewed component carries the route.
    if withdrawal_reasons not in (["exchange_txid_exact"], ["reviewed_custody_component"]):
        raise RuntimeError(
            f"The Strike withdrawal must book by its txid or the reviewed route: {withdrawal_reasons}"
        )
    actual = _read_state(data_root, profile["id"], native_wallet["id"])
    for key, expected in EXPECTED.items():
        matches = (
            actual[key] == expected
            if isinstance(expected, int)
            else abs(D(str(actual[key])) - D(expected)) <= D("0.00000001")
        )
        if not matches:
            raise RuntimeError(f"Independent exchange oracle {key}: {actual[key]} != {expected}")
    if actual["excluded_transactions"]:
        raise RuntimeError("Exchange scenario must never clear quarantine by exclusion")
    cli(data_root, "wallets", "update", *scope, "--wallet", complete["wallet"],
        "--config", json.dumps({"chain": "bitcoin", "network": "regtest",
                                "source_file": str(files["complete"]), "source_format": "strike_csv"}))
    repeated = cli(data_root, "wallets", "import-strike", *scope, "--file", str(files["complete"]))["data"]
    if int(repeated.get("imported") or 0) != 0:
        raise RuntimeError("Repeated exchange export imported duplicate transactions")
    file_sync = cli(data_root, "wallets", "sync", *scope, "--wallet", complete["wallet"])["data"]
    if any(int(item.get("imported") or 0) for item in file_sync):
        raise RuntimeError("Refreshing the exchange CSV connection imported duplicate transactions")
    cli(data_root, "journals", "process", *scope)
    if _read_state(data_root, profile["id"], native_wallet["id"]) != actual:
        raise RuntimeError("Repeated exchange export changed accounting")
    return {
        "profile": profile, "connection_kind": "synthetic Strike CSV import", "expected": EXPECTED,
        "actual": actual, "pre_review_cases": incomplete["cases"],
        "incomplete_export_cases": incomplete_projection["quarantines"],
        "imports": {
            "incomplete": partial, "complete": complete, "repeat": repeated, "file_sync": file_sync,
        },
        "review_receipt_id": receipt["id"],
        "artifacts": {**{key: str(path) for key, path in files.items()}, "review_plan": str(plan_file),
                      "incomplete_review_plan": str(incomplete_plan_file)},
        "case_cards": [
            {
                "id": "exchange-missing-purchase", "title": "Missing exchange purchase export",
                "before": "unresolved", "after": "resolved",
                "evidence": "Complete synthetic Strike CSV through production importer",
            },
            {
                "id": "exchange-custody-roundtrip", "title": "Exchange withdrawal and redeposit",
                "status": "verified",
                "evidence": (
                    "Withdrawal and deposit reviewed against the export txids"
                    if observed_native
                    else "Reviewed export references; no native authority upgrade"
                ),
            },
            {
                "id": "exchange-trade-basis", "title": "Trade price and carried basis",
                "status": "verified", "evidence": "Independent decimal oracle",
            },
        ],
    }


FAST_TXIDS = {"withdrawal": "a" * 64, "deposit": "b" * 64}
FAST_TIMES = {"buy_time": "2020-01-01T00:00:00Z", "withdrawal_time": "2020-01-02T00:00:00Z",
              "deposit_time": "2020-01-03T00:00:00Z", "sell_time": "2020-01-04T00:00:00Z"}


def native_replay_lifecycle(root: Path, cli: Callable[..., dict[str, Any]]) -> dict[str, Any]:
    """The fast lane's exchange book: CSV-imported native rows, then the exports.

    The Docker runner supplies the two native rows through actual Core-backed
    watch-only sync; here they are imported explicitly.
    """
    cli(root, "init")
    cli(root, "workspaces", "create", "Exchange tests")
    profile = cli(root, "profiles", "create", "Exchange lifecycle", "--workspace", "Exchange tests",
                  "--fiat-currency", "EUR", "--tax-country", "generic", "--gains-algorithm", "FIFO")["data"]
    scope = ("--workspace", "Exchange tests", "--profile", profile["id"])
    wallet = cli(root, "wallets", "create", *scope, "--label", "Native replay", "--kind", "custom",
                 "--chain", "bitcoin", "--network", "regtest")["data"]
    source = root / "native-replay.csv"
    with source.open("w", newline="") as stream:
        writer = csv.writer(stream)
        writer.writerow(["txid", "occurred_at", "direction", "asset", "amount", "fee"])
        writer.writerow([FAST_TXIDS["withdrawal"], FAST_TIMES["withdrawal_time"], "inbound", "BTC", "0.006", "0"])
        writer.writerow([FAST_TXIDS["deposit"], FAST_TIMES["deposit_time"], "outbound", "BTC", "0.002", "0.00001"])
    cli(
        root,
        "wallets",
        "import-csv",
        *scope,
        "--wallet",
        wallet["id"],
        "--file",
        str(source),
        "--amount-includes-fee",
        "false",
    )
    price_native_fixture_rows(root, profile, wallet)
    return reconcile_exports(data_root=root, artifact_dir=root / "evidence", workspace="Exchange tests",
                             profile=profile, native_wallet=wallet, txids=FAST_TXIDS, times=FAST_TIMES, cli=cli,
                             observed_native=False)


def run_exchange_cases(
    *,
    data_root: Path,
    artifact_dir: Path,
    workspace_label: str,
    rpc_url: str,
    username: str,
    password: str,
    faucet_wallet: str,
    mining_address: str,
    current_ts: int,
    config: Mapping[str, Any],
    core_wallets: list[str] | None = None,
) -> dict[str, Any]:
    """Run the small connected exchange book alongside the large main demo.

    ``core_wallets`` is the caller's cleanup list, updated immediately after
    each Core wallet is created so a later failed assertion cannot orphan it.
    """
    from tests.integration import regtest_demo as demo

    if not config.get("enabled", True):
        return {"enabled": False, "current_ts": current_ts, "core_wallets": []}
    def call(method: str, params: list | None = None, **kwargs: Any) -> Any:
        return demo.rpc(rpc_url, username, password, method, params, **kwargs)

    if call("getblockchaininfo")["chain"] != "regtest":
        raise RuntimeError("Exchange fixture requires a regtest Core node")
    created = []
    wallets = {}
    for key, label in (("native", "Exchange self custody"), ("hot", "Fixture exchange hot wallet")):
        name = f"kassiber-exchange-{uuid.uuid4().hex[: 10]}-{key}"
        demo._ensure_wallet(rpc_url, username, password, name)
        created.append(name)
        if core_wallets is not None:
            core_wallets.append(name)
        addresses = [call("getnewaddress", [f"{label} {index}", "bech32"], wallet=name) for index in range(2)]
        wallets[key] = demo.DemoWallet(key=key, label=label, account="exchange", core_wallet=name,
                                       address=addresses[0], addresses=addresses)
    hot, native = wallets["hot"], wallets["native"]
    call("sendtoaddress", [hot.address, D("0.02")], wallet=faucet_wallet)
    current_ts = demo._mine(rpc_url, username, password, faucet_wallet, mining_address, current_ts)
    times = {"buy_time": _iso(current_ts)}
    foreign = call("getnewaddress", ["Unrelated exchange customer", "bech32"], wallet=faucet_wallet)
    withdrawal = demo._send_from_wallet(
        rpc_url, username, password, hot,
        {native.address: D("0.006"), foreign: D("0.004")}, D("0.00002"),
    )
    current_ts = demo._mine(rpc_url, username, password, faucet_wallet, mining_address, current_ts)
    times["withdrawal_time"] = _iso(current_ts)
    deposit = demo._send_from_wallet(
        rpc_url, username, password, native, {hot.address: D("0.002")}, D("0.00001"),
    )
    current_ts = demo._mine(rpc_url, username, password, faucet_wallet, mining_address, current_ts)
    times["deposit_time"] = _iso(current_ts)
    times["sell_time"] = _iso(current_ts + 60)
    txids = {"withdrawal": withdrawal, "deposit": deposit}
    # Core is an independent network oracle, not an accounting-engine result.
    batch_fee = abs(D(str(call("gettransaction", [withdrawal], wallet=hot.core_wallet)["fee"])))
    native_fee = abs(D(str(call("gettransaction", [deposit], wallet=native.core_wallet)["fee"])))
    if batch_fee != D("0.00002") or native_fee != D("0.00001"):
        raise RuntimeError("Core transaction fee differs from the independent exchange fixture")
    profile = demo.run_cli(
        data_root, "profiles", "create", config.get("profile_label", "Exchange Reconciliation"),
        "--workspace", workspace_label, "--fiat-currency", "EUR",
        "--tax-country", "generic", "--gains-algorithm", "FIFO",
    )["data"]
    scope = ("--workspace", workspace_label, "--profile", profile["id"])
    address_args = [item for address in native.addresses for item in ("--address", address)]
    native_record = demo.run_cli(
        data_root, "wallets", "create", *scope, "--label", native.label,
        "--kind", "address", "--backend", config.get("backend", "core-regtest"),
        "--chain", "bitcoin", "--network", "regtest",
        "--birthday", times["buy_time"], *address_args,
    )["data"]
    observer_wallet = bitcoinrpc_wallet_name(
        {"wallet_prefix": config.get("wallet_prefix", "kassiber")}, native_record,
    )
    created.append(observer_wallet)
    if core_wallets is not None:
        core_wallets.append(observer_wallet)
    synced = demo.run_cli(data_root, "wallets", "sync", *scope, "--wallet", native_record["id"])["data"]
    price_native_fixture_rows(data_root, profile, native_record)
    result = reconcile_exports(
        data_root=data_root, artifact_dir=artifact_dir, workspace=workspace_label,
        profile=profile, native_wallet=native_record, txids=txids, times=times, cli=demo.run_cli,
    )
    synced_again = demo.run_cli(data_root, "wallets", "sync", *scope, "--wallet", native_record["id"])["data"]
    if any(int(item.get("imported") or 0) for item in synced_again):
        raise RuntimeError("Repeated native sync imported duplicate transactions")
    demo.run_cli(data_root, "journals", "process", *scope)
    if _read_state(data_root, profile["id"], native_record["id"]) != result["actual"]:
        raise RuntimeError("Repeated native sync changed exchange accounting")
    native_utxos = call("listunspent", [1, 9999999, native.addresses], wallet=native.core_wallet)
    native_balance = sum(D(str(row["amount"])) for row in native_utxos)
    if native_balance != D("0.00399"):
        raise RuntimeError("Core UTXO balance differs from the independent custody oracle")
    result.update({
        "enabled": True, "current_ts": current_ts, "core_wallets": created,
        "txids": txids, "times": times, "native_sync": synced, "native_resync": synced_again,
        "fee_evidence": {
            "platform_withdrawal_charge": {"btc": "0.0001", "source": "synthetic Strike CSV"},
            "foreign_batch_network_fee": {"btc": str(batch_fee), "source": "real Bitcoin Core regtest"},
            "owned_return_network_fee": {"btc": str(native_fee), "source": "real Bitcoin Core regtest"},
        },
    })
    result_file = artifact_dir / "exchange-case-results.json"
    result["artifacts"]["results"] = str(result_file)
    result_file.write_text(json.dumps(result, indent=2, sort_keys=True))
    return result
