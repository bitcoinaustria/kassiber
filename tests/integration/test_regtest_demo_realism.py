from __future__ import annotations

from decimal import Decimal
from pathlib import Path
import unittest
import sqlite3
from unittest.mock import patch

from tests.integration import regtest_demo


class RegtestDemoRealismTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.scenario = regtest_demo.load_scenario(
            Path("dev/regtest/scenarios/full_accounting.json")
        )

    def test_fiat_recurring_amount_tracks_historical_kraken_rate(self) -> None:
        history = regtest_demo._load_bundled_daily_rates("BTC-EUR")
        early_ts = regtest_demo._parse_iso_to_ts("2019-01-18T12:00:00Z")
        late_ts = regtest_demo._parse_iso_to_ts("2025-11-01T12:00:00Z")
        early = regtest_demo._recurring_btc(
            {"amount_eur": "8000.00"},
            rate=regtest_demo._cached_rate_at_or_before(history, early_ts),
            label="payroll",
        )
        late = regtest_demo._recurring_btc(
            {"amount_eur": "8000.00"},
            rate=regtest_demo._cached_rate_at_or_before(history, late_ts),
            label="payroll",
        )

        self.assertGreater(early / late, Decimal("25"))
        self.assertEqual(
            (early * regtest_demo._cached_rate_at_or_before(history, early_ts)).quantize(Decimal("0.01")),
            Decimal("8000.00"),
        )
        self.assertEqual(
            (late * regtest_demo._cached_rate_at_or_before(history, late_ts)).quantize(Decimal("0.01")),
            Decimal("8000.00"),
        )

    def test_cycle_clock_and_activity_modes_are_deterministic(self) -> None:
        cycles = range(1, int(self.scenario["stress"]["cycles"]) + 1)
        skipped = [cycle for cycle in cycles if regtest_demo._cycle_activity_mode(cycle) == "skip"]
        doubled = [cycle for cycle in cycles if regtest_demo._cycle_activity_mode(cycle) == "double"]

        self.assertEqual(skipped, [46, 56, 91, 101, 110])
        self.assertEqual(doubled, [26, 36, 45, 55, 81, 90, 100])
        self.assertEqual(regtest_demo._cycle_activity_mode(1), "normal")

        # The stress clock starts two days after the setup (see run_demo).
        first_target = regtest_demo._parse_iso_to_ts(self.scenario["base_time"]) + 2 * regtest_demo.SECONDS_PER_DAY
        timestamps = [
            regtest_demo._cycle_timestamp(first_target, cycle, 30, True)
            for cycle in cycles
        ]
        self.assertEqual(timestamps, sorted(timestamps))
        # One cycle per calendar month, so each monthly bill covers its own month.
        months = [regtest_demo._iso_from_ts(ts)[:7] for ts in timestamps]
        self.assertEqual(len(set(months)), len(months))
        self.assertTrue(self.scenario["stress"]["calendar_months"])
        self.assertGreater(len({timestamp % regtest_demo.SECONDS_PER_DAY for timestamp in timestamps}), 12)

    def test_a_cycles_events_spread_over_its_month_in_working_hours(self) -> None:
        first_target = regtest_demo._parse_iso_to_ts(self.scenario["base_time"])
        cycle_ts = regtest_demo._cycle_timestamp(first_target, 40, 30, True)
        window_end = regtest_demo._cycle_timestamp(first_target, 41, 30, True)
        events = [regtest_demo._event_timestamp(cycle_ts, 40, slot, window_end) for slot in range(1, 31)]
        days = {ts // regtest_demo.SECONDS_PER_DAY for ts in events}
        self.assertGreaterEqual(len(days), 12)
        self.assertLess(max(events), window_end - regtest_demo.SECONDS_PER_DAY)
        for ts in events:
            self.assertGreaterEqual(ts % regtest_demo.SECONDS_PER_DAY, 8 * 3600)
            self.assertLess(ts % regtest_demo.SECONDS_PER_DAY, 18 * 3600)
        # Without a window (the last cycle) the events stay close together.
        self.assertEqual(
            regtest_demo._event_timestamp(cycle_ts, 40, 3) - cycle_ts,
            3 * 3600 + regtest_demo._stress_jitter_bp(40, 104, 45) * 60,
        )

    def test_cold_storage_stays_cold_and_hot_wallets_are_swept(self) -> None:
        stress = self.scenario["stress"]
        self.assertNotIn("cold", stress["receipt_btc"])
        self.assertNotIn("cold", stress["payment_btc"])
        self.assertNotIn("cold", {expense["role"] for expense in stress["business_expenses"]["schedule"]})
        sweeps = {rule["id"]: rule for rule in stress["internal_transfers"]}
        for rule_id in ("merchant_excess_sweep", "spending_excess_sweep", "cold_reserve_allocation"):
            self.assertGreater(int(sweeps[rule_id]["max_events"]), 10)
        self.assertEqual(sweeps["cold_reserve_allocation"]["to_role"], "cold")
        # Wallet names read like an organization's, not the generator's.
        self.assertFalse([wallet["label"] for wallet in self.scenario["wallets"] if "Regtest" in wallet["label"]])
        # Bills carry what their documents need.
        for expense in stress["business_expenses"]["schedule"]:
            self.assertIn(expense["document"], {"invoice", "payslip"})
            self.assertTrue(expense["vendor"] and expense["item"])

    def test_timeline_reaches_every_month_through_november_2026(self) -> None:
        stress = self.scenario["stress"]
        # The stress clock starts two days after the pre-cycle setup mines.
        first_target = regtest_demo._parse_iso_to_ts(self.scenario["base_time"]) + 3 * 600
        first_target += sum(1 for op in self.scenario["operations"] if op.get("cycle") is None) * 600
        first_target += 2 * regtest_demo.SECONDS_PER_DAY
        months = {
            regtest_demo._iso_from_ts(
                regtest_demo._cycle_timestamp(
                    first_target, cycle, int(stress["days_between_cycles"]), bool(stress.get("calendar_months"))
                )
            )[:7]
            for cycle in range(1, int(stress["cycles"]) + 1)
        }
        expected_months = self.scenario["expected"]["activity_months"]
        self.assertEqual(expected_months["through"], "2026-11")
        for month in range(1, 12):
            self.assertIn(f"2026-{month:02d}", months)
        self.assertLessEqual(
            regtest_demo.estimate_scenario_end_ts(self.scenario),
            regtest_demo._parse_iso_to_ts(self.scenario["latest_time"]),
        )
        self.assertLessEqual(self.scenario["latest_time"], "2026-11-16T00:00:00Z")
        self.assertIn(2026, self.scenario["expected"]["realized_gain_years"])
        sale = next(op for op in self.scenario["operations"] if op["id"] == "treasury_exchange_sale_2026")
        self.assertEqual((sale["kind"], sale["to"]), ("payment", "external"))

    def test_synthetic_rate_continuation_is_labelled_deterministic_and_bounded(self) -> None:
        spec = self.scenario["pricing"]["synthetic_continuation"]
        self.assertNotEqual(spec["source"], "kraken-csv")
        self.assertIn("SYNTHETIC", spec["note"])
        history = regtest_demo._load_bundled_daily_rates("BTC-EUR")
        rows = regtest_demo._synthetic_continuation_rows(self.scenario, history)
        self.assertEqual(rows, regtest_demo._synthetic_continuation_rows(self.scenario, history))
        self.assertEqual(rows[0][0], history[-1][0] + regtest_demo.SECONDS_PER_DAY)
        self.assertEqual(rows[-1][0], regtest_demo._parse_iso_to_ts(self.scenario["latest_time"]))
        self.assertEqual(
            [b[0] - a[0] for a, b in zip(rows, rows[1:])],
            [regtest_demo.SECONDS_PER_DAY] * (len(rows) - 1),
        )
        rates = [rate for _ts, rate in rows]
        waypoint_rates = [Decimal(row["rate"]) for row in spec["waypoints"]]
        jitter = Decimal(spec["daily_jitter_bp"]) / Decimal(10_000)
        self.assertGreaterEqual(min(rates), min([history[-1][1], *waypoint_rates]) * (1 - jitter))
        self.assertLessEqual(max(rates), max([history[-1][1], *waypoint_rates]) * (1 + jitter))
        # The local mempool-compatible stack's "live" quote continues the path.
        backend_stack = Path("dev/regtest/backend_stack.py").read_text(encoding="utf-8")
        self.assertIn(f'DEFAULT_BTC_EUR_PRICE = Decimal("{rows[-1][1]:.2f}")', backend_stack)
        combined = regtest_demo._scenario_daily_rates(self.scenario)
        late_ts = regtest_demo._parse_iso_to_ts("2026-11-03T12:00:00Z")
        self.assertEqual(
            regtest_demo._cached_rate_at_or_before(combined, late_ts),
            dict(rows)[regtest_demo._parse_iso_to_ts("2026-11-03T00:00:00Z")],
        )

    def test_closed_demo_loans_return_full_collateral(self) -> None:
        balances: dict[str, Decimal] = {}
        returned: set[str] = set()
        for operation in sorted(self.scenario["operations"], key=lambda item: item.get("cycle", 0)):
            kind = operation["kind"]
            if kind not in {"loan_collateral_lock", "loan_collateral_release"}:
                continue
            loan = operation["loan_id"]
            amount = Decimal(operation["amount_btc"])
            if kind == "loan_collateral_release":
                returned.add(loan)
                amount = -amount
            balances[loan] = balances.get(loan, Decimal(0)) + amount
            self.assertGreaterEqual(balances[loan], Decimal(0), loan)

        self.assertTrue(returned)
        for loan in returned:
            self.assertEqual(balances[loan], Decimal(0), loan)
        self.assertEqual(
            sum(balance > 0 for balance in balances.values()),
            self.scenario["expected"]["open_collateral_locks"],
        )

    def test_manifest_covers_realism_contract(self) -> None:
        stress = self.scenario["stress"]
        scheduled = [operation for operation in self.scenario["operations"] if operation.get("cycle")]
        self.assertTrue(scheduled)
        self.assertTrue(all("amount_eur" in value for value in stress["receipt_btc"].values()))
        self.assertTrue(all("amount_eur" in value for value in stress["payment_btc"].values()))
        self.assertTrue(all("amount_eur" in expense for expense in stress["business_expenses"]["schedule"]))
        self.assertEqual(self.scenario["expected"]["open_collateral_locks"], 1)
        self.assertEqual(len(stress["fee_curve"]), 7)
        self.assertTrue(stress["pool_payouts"]["enabled"])
        self.assertEqual(len(stress["internal_transfers"]), 5)
        self.assertTrue(all(rotation["mode"] == "sweep" for rotation in stress["wallet_rotations"]))
        self.assertEqual(len(stress["liquid_wallet_rotations"]), 1)
        consolidations = [
            operation
            for operation in self.scenario["operations"]
            if operation["kind"] == "many_input_consolidation"
        ]
        self.assertEqual(len(consolidations), 4)
        self.assertTrue(all(operation["fee_curve"] for operation in consolidations))
        self.assertEqual(self.scenario["expected"]["deprecated_wallet_max_utxos"], 1)

        script_types = {
            wallet.get("address_type")
            for wallet in self.scenario["wallets"]
            if wallet.get("address_type")
        }
        self.assertTrue({"legacy", "p2sh-segwit", "bech32", "bech32m"}.issubset(script_types))
        self.assertGreaterEqual(
            min(
                int(wallet["addresses"])
                for wallet in self.scenario["wallets"]
                if wallet.get("address_type")
            ),
            8,
        )

    def test_fee_curve_changes_by_era(self) -> None:
        stress = self.scenario["stress"]
        multiplier = lambda value: regtest_demo._fee_curve_multiplier(
            stress, regtest_demo._parse_iso_to_ts(value)
        )
        self.assertEqual(multiplier("2019-06-01T00:00:00Z"), Decimal("0.55"))
        self.assertEqual(multiplier("2021-06-01T00:00:00Z"), Decimal("2.40"))
        self.assertEqual(multiplier("2023-06-01T00:00:00Z"), Decimal("3.20"))
        self.assertEqual(multiplier("2025-06-01T00:00:00Z"), Decimal("1.35"))

    def test_internal_transfer_policy_uses_fiat_thresholds(self) -> None:
        sweep = {
            "kind": "sweep_excess",
            "source_reserve_eur": "20000",
            "min_amount_eur": "1000",
            "fraction": "0.50",
        }
        self.assertEqual(
            regtest_demo._internal_transfer_amount(
                sweep,
                rate=Decimal("40000"),
                source_balance=Decimal("2"),
                target_balance=Decimal("0"),
                fee=Decimal("0.00001"),
            ),
            Decimal("0.74999500"),
        )
        refill = {
            "kind": "refill_to_target",
            "source_reserve_eur": "20000",
            "target_balance_eur": "18000",
            "min_amount_eur": "1000",
        }
        self.assertEqual(
            regtest_demo._internal_transfer_amount(
                refill,
                rate=Decimal("40000"),
                source_balance=Decimal("2"),
                target_balance=Decimal("0.20"),
                fee=Decimal("0.00001"),
            ),
            Decimal("0.25000000"),
        )

    def test_core_rotation_sweeps_every_utxo_without_change(self) -> None:
        sender = regtest_demo.DemoWallet(
            key="old",
            label="Old",
            account="treasury",
            core_wallet="old-core",
            address="old-address",
            addresses=["old-address"],
        )
        receiver = regtest_demo.DemoWallet(
            key="new",
            label="New",
            account="treasury",
            core_wallet="new-core",
            address="new-address",
            addresses=["new-address"],
        )
        utxos = [
            {"txid": "a" * 64, "vout": 0, "amount": "1.25"},
            {"txid": "b" * 64, "vout": 1, "amount": "0.75"},
        ]
        with patch.object(regtest_demo, "_wallet_utxos", return_value=utxos), patch.object(
            regtest_demo,
            "_send_raw_transaction",
            return_value="c" * 64,
        ) as send:
            txid = regtest_demo._sweep_core_wallet(
                "http://127.0.0.1",
                "user",
                "pass",
                sender,
                receiver,
                Decimal("0.00001000"),
            )

        self.assertEqual(txid, "c" * 64)
        self.assertEqual(
            send.call_args.args[4],
            {"new-address": Decimal("1.99999000")},
        )
        self.assertEqual(len(send.call_args.args[3]), 2)

    def test_core_rotation_keeps_configured_residual_as_an_output(self) -> None:
        sender = regtest_demo.DemoWallet(
            key="old",
            label="Old",
            account="merchant",
            core_wallet="old-core",
            address="old-address",
            addresses=["old-address"],
        )
        receiver = regtest_demo.DemoWallet(
            key="new",
            label="New",
            account="merchant",
            core_wallet="new-core",
            address="new-address",
            addresses=["new-address"],
        )
        with patch.object(
            regtest_demo,
            "_wallet_utxos",
            return_value=[{"txid": "a" * 64, "vout": 0, "amount": "1.00"}],
        ), patch.object(regtest_demo, "_send_raw_transaction", return_value="b" * 64) as send:
            regtest_demo._sweep_core_wallet(
                "http://127.0.0.1",
                "user",
                "pass",
                sender,
                receiver,
                Decimal("0.00001000"),
                residual=Decimal("0.00080000"),
            )

        self.assertEqual(
            send.call_args.args[4],
            {
                "new-address": Decimal("0.99919000"),
                "old-address": Decimal("0.00080000"),
            },
        )


    @staticmethod
    def _native_graph(*, foreign: bool = True):
        def output(value, script, n=0):
            return {"value": value, "scriptPubKey": {"hex": script}, "n": n}
        previous = {("a", 0): output("0.2", "own-a"),
                    ("b", 0): output("0.3", "own-b")}
        outputs = [output("0.15", "own-a", 0), output("0.25", "own-b", 1),
                   output("0.05", "own-c", 2), output("0.05", "own-d", 3)]
        if foreign:
            previous[("foreign", 0)] = output("0.4", "foreign")
            outputs.append(output("0.39998", "foreign", 4))
        else:
            outputs[0]["value"] = "0.14998"
        tx = {"txid": "joint", "vin": [{"txid": txid, "vout": vout} for txid, vout in previous],
              "vout": outputs}
        return tx, previous, {"own-" + key: key for key in "abcd"}

    def test_native_oracle_keeps_foreign_fee_out_of_own_conserving_graph(self) -> None:
        event = regtest_demo._native_event_from_graph(*self._native_graph())
        self.assertEqual(event["wallet_deltas_msat"],
                         {"a": -5_000_000_000, "b": -5_000_000_000,
                          "c": 5_000_000_000, "d": 5_000_000_000})
        self.assertEqual(event["network_fee_msat"], 2_000_000)
        self.assertEqual(event["own_fee_msat"], 0)
        self.assertEqual(event["foreign_input_count"], 1)

    def test_native_oracle_counts_all_owned_fee_once_and_rejects_unknown_split(self) -> None:
        event = regtest_demo._native_event_from_graph(*self._native_graph(foreign=False))
        self.assertEqual(event["own_fee_msat"], 2_000_000)
        tx, previous, scripts = self._native_graph()
        tx["vout"][0]["value"] = "0.14999"
        with self.assertRaisesRegex(RuntimeError, "unexplained own principal"):
            regtest_demo._native_event_from_graph(tx, previous, scripts)

    @staticmethod
    def _native_wallets():
        return {key: regtest_demo.DemoWallet(
            key=key, label=key, account="asset", core_wallet="core-" + key,
            address="address-" + key, addresses=["address-" + key], kassiber_id=key,
        ) for key in "abcd"}

    def test_coinjoin_builder_conserves_own_inputs_and_uses_foreign_signer(self) -> None:
        wallets = self._native_wallets()
        operation = {"signers": ["a", "b"], "outputs": [{"to": "c"}, {"to": "d"}],
                     "equal_output_btc": "0.05", "fee_btc": "0.00002"}
        inputs = [{"txid": key, "vout": 0, "amount": amount}
                  for key, amount in [("a", "0.2"), ("b", "0.3"), ("foreign", "0.4")]]
        foreign_utxo = {**inputs[-1], "confirmations": 2, "spendable": True}
        with patch.object(regtest_demo, "_select_one_utxo", side_effect=inputs[:2]), patch.object(
            regtest_demo, "rpc", return_value=[foreign_utxo]
        ), patch.object(regtest_demo, "_send_raw_transaction", return_value="joint") as send:
            regtest_demo._send_coinjoin_shape("url", "user", "pass", wallets, operation,
                                              "foreign-address", "foreign-core")
        outputs, signers = send.call_args.args[4:6]
        self.assertEqual(signers, ["core-a", "core-b", "foreign-core"])
        self.assertEqual(sum(value for key, value in outputs.items() if key != "foreign-address"),
                         Decimal("0.5"))
        self.assertEqual(outputs["foreign-address"], Decimal("0.39998"))
        self.assertEqual(Decimal("0.9") - sum(outputs.values()), Decimal("0.00002"))

    def test_coinjoin_foreign_payer_spends_confirmed_wallet_change_outside_initial_address(self) -> None:
        wallets = self._native_wallets()
        operation = {"signers": ["a", "b"], "outputs": [{"to": "c"}, {"to": "d"}],
                     "equal_output_btc": "0.05", "fee_btc": "0.00002"}
        def listunspent(_url, _username, _password, method, params, *, wallet):
            self.assertEqual(method, "listunspent")
            if wallet != "foreign-core":
                return [{"txid": wallet, "vout": 0, "amount": "0.2", "spendable": True}]
            # Core sendmany consumed the original funded address and generated
            # wallet change. An initial-address filter therefore returns nothing.
            if len(params) > 2 and params[2]:
                return []
            return [
                {"txid": "unconfirmed", "vout": 0, "amount": "2", "confirmations": 0, "spendable": True},
                {"txid": "unspendable", "vout": 0, "amount": "1", "confirmations": 4, "spendable": False},
                {"txid": "foreign-change", "vout": 1, "amount": "0.4", "confirmations": 3,
                 "spendable": True, "address": "new-foreign-change-address"},
            ]
        with patch.object(regtest_demo, "rpc", side_effect=listunspent) as rpc, patch.object(
            regtest_demo, "_send_raw_transaction", return_value="joint"
        ) as send:
            regtest_demo._send_coinjoin_shape("url", "user", "pass", wallets, operation,
                                              "foreign-initial-address", "foreign-core")
        self.assertEqual(send.call_args.args[3][-1], {"txid": "foreign-change", "vout": 1})
        self.assertEqual(send.call_args.args[4]["foreign-initial-address"], Decimal("0.39998"))
        self.assertEqual(rpc.call_args.args[4][:3], [1, 9999999, []])

    def test_payjoin_builder_and_truth_use_net_merchant_receipt(self) -> None:
        wallets = self._native_wallets()
        operation = {"id": "payjoin", "kind": "payjoin_shape", "payer": "a", "merchant": "b",
                     "payment_btc": "0.0008", "fee_btc": "0.00002310"}
        inputs = [{"txid": "a", "vout": 0, "amount": "0.1"},
                  {"txid": "b", "vout": 0, "amount": "0.02"}]
        truth = regtest_demo.DemoTruth("native")
        with patch.object(regtest_demo, "_select_one_utxo", side_effect=inputs), patch.object(
            regtest_demo, "_send_raw_transaction", return_value="payjoin"
        ) as send:
            regtest_demo._execute_scenario_operation(
                "url", "user", "pass", wallets, operation,
                counterparty_wallets={"customer_pool": "foreign-core"},
                counterparty_addresses={"supplier": "foreign-address"}, txids={}, truth=truth,
            )
        outputs = send.call_args.args[4]
        self.assertEqual(outputs["address-b"] - Decimal("0.02"), Decimal("0.0008"))
        self.assertEqual(Decimal("0.1") - outputs["address-a"], Decimal("0.00082310"))
        self.assertEqual({row["wallet_key"]: row["direction"] for row in truth.transaction_rows},
                         {"a": "outbound", "b": "inbound"})

    def test_custody_oracle_fails_on_missing_authored_or_fee_inflated_decisions(self) -> None:
        # Minimal persistence contract: the independent graph oracle must reject
        # incorrect stored accounting even if aggregate report counts look fine.
        for failure in (None, "missing", "authored", "fee"):
            with self.subTest(failure=failure):
                conn = sqlite3.connect(":memory:")
                conn.row_factory = sqlite3.Row
                conn.executescript("""
                    CREATE TABLE transactions(id TEXT, external_id TEXT);
                    CREATE TABLE journal_custody_decisions(
                        source_wallet_id TEXT,target_wallet_id TEXT,source_start_msat INTEGER,
                        source_end_msat INTEGER,state TEXT,component_id TEXT,
                        source_transaction_id TEXT,target_transaction_id TEXT,
                        source_asset TEXT,target_asset TEXT);
                    CREATE TABLE journal_entries(transaction_id TEXT,entry_type TEXT,quantity INTEGER,asset TEXT);
                    INSERT INTO transactions VALUES ('out','joint'),('in','joint');
                """)
                if failure != "missing":
                    conn.execute("INSERT INTO journal_custody_decisions VALUES(?,?,?,?,?,?,?,?,?,?)",
                                 ("a", "b", 0, 100, "internal_verified",
                                  "manual-review" if failure == "authored" else None,
                                  "out", "in", "BTC", "BTC"))
                conn.execute("INSERT INTO journal_entries VALUES('out','transfer_fee',?,'BTC')",
                             (-3 if failure == "fee" else -2,))
                truth = regtest_demo.DemoTruth("native")
                truth.native_transfers = [{"txid": "joint", "operation_ids": ["native"],
                    "wallet_deltas_msat": {"a": -102, "b": 100},
                    "own_fee_msat": 2, "network_fee_msat": 2, "foreign_input_count": 0}]
                with patch.object(regtest_demo, "open_db", return_value=conn):
                    if failure is None:
                        result = regtest_demo._assert_native_transfer_truth(Path("/unused"), truth, require_fees=True)
                        self.assertEqual(result["own_fees_msat"], 2)
                    else:
                        with self.assertRaises(RuntimeError):
                            regtest_demo._assert_native_transfer_truth(Path("/unused"), truth, require_fees=True)
        with self.assertRaisesRegex(RuntimeError, "truth is empty"):
            regtest_demo._assert_native_transfer_truth(Path("/unused"), regtest_demo.DemoTruth("empty"), require_fees=True)

    def test_native_operations_cannot_gain_authored_transfer_pairs(self) -> None:
        txids = {f"{bridge['id']}_{leg}": f"{bridge['id']}-{leg}"
                 for bridge in self.scenario["stress"]["swap_bridges"] for leg in ["out", "in"]}
        truth = regtest_demo.DemoTruth("native")
        with patch.object(regtest_demo, "run_cli", return_value={"data": {}}) as cli:
            pairs = regtest_demo._pair_transfers(Path("/unused"), self.scenario, txids, truth)
        self.assertEqual(len(pairs), 4)
        self.assertEqual(cli.call_count, 4)
        self.assertTrue(all(row["out_external_id"] != row["in_external_id"] for row in truth.transfer_pairs))


if __name__ == "__main__":
    unittest.main()
