//! End-to-end parity test: booking the same outgoing payment (0.5 BTC principal
//! + 0.01 BTC fee, 0.51 BTC wallet debit) either fee-on-top (`amount_includes_fee=false`)
//! or fee-inside (`amount_includes_fee=true`) must produce identical journals,
//! tax, Austrian E 1kv, reports, CSV exports, overview (before and after
//! processing), transfer suggestions, and transaction lists.

use serde_json::Value;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn command(root: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kassiber"));
    cmd.arg("--data-root")
        .arg(root)
        .arg("--machine")
        .args(args)
        .env("KASSIBER_NO_EGRESS", "1")
        .env_remove("KASSIBER_TEST_NO_EGRESS")
        .env_remove("KASSIBER_RUST_TEST_FAKE_STORE")
        .env("HOME", root)
        .env("XDG_DATA_HOME", root.join("data-home"))
        .env("XDG_CONFIG_HOME", root.join("config-home"));
    cmd
}

fn kassiber(root: &Path, args: &[&str]) -> Value {
    let output = command(root, args).output().expect("kassiber runs");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_str::<Value>(&stdout).unwrap()["data"].clone()
}

fn daemon(root: &Path, kind: &str) -> Value {
    let mut child = command(root, &["daemon"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("daemon starts");
    writeln!(
        child.stdin.take().unwrap(),
        r#"{{"request_id": "r", "kind": "{kind}", "args": {{}}}}"#
    )
    .unwrap();
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|record| record["request_id"] == "r")
        .unwrap_or_else(|| {
            panic!(
                "{kind}: {stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            )
        })["data"]
        .clone()
}

/// Strip volatile identifiers, timestamps, paths and hashes before comparing two books.
fn strip_volatile(v: &mut Value) {
    match v {
        Value::Object(map) => {
            map.retain(|k, _| {
                !(k == "id"
                    || k.ends_with("_id")
                    || k.ends_with("Id")
                    || k.ends_with("_at")
                    || k.ends_with("At")
                    || k.ends_with("_ids")
                    || k.contains("fingerprint")
                    || k.contains("hash")
                    || k.contains("sha256")
                    || k.contains("generated")
                    || k.contains("elapsed")
                    || k == "file"
                    || k == "path"
                    || k == "bytes"
                    || k == "signature"
                    || k == "cursor"
                    || k == "token"
                    || k == "version")
            });
            for val in map.values_mut() {
                strip_volatile(val);
            }
        }
        Value::Array(items) => {
            for item in items {
                strip_volatile(item);
            }
        }
        _ => {}
    }
}

fn read_exported_csv(root: &Path) -> String {
    let path = root.join("transactions.csv");
    kassiber(
        root,
        &[
            "transactions",
            "export",
            "--export-format",
            "csv",
            "--file",
            path.to_str().unwrap(),
        ],
    );
    std::fs::read_to_string(&path).expect("exported CSV")
}

#[test]
fn fee_on_top_and_fee_inclusive_produce_identical_accounting() {
    // 1. Generic book with value-only sale: covers Bugs 1, 2, 3, 5, 7.
    let run_sale = |country: &str, mode: &str, inclusive: bool| {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (amount, kind) = match (mode, inclusive) {
            ("fee", false) => ("0", "fee"),
            ("fee", true) => ("0.01", "fee"),
            (_, false) => ("0.5", "sell"),
            (_, true) => ("0.51", "sell"),
        };
        let flag = if inclusive { "true" } else { "false" };
        let (hdr, v1, v2) = match mode {
            "fee" => ("fiat_currency,fiat_value", "EUR,50000", "EUR,600"),
            "value" => ("fiat_currency,fiat_value", "EUR,50000", "EUR,30000"),
            "cache" => ("fiat_currency,fiat_rate", "EUR,50000", ","),
            _ => unreachable!(),
        };
        let csv = format!(
            "occurred_at,direction,asset,amount,fee,kind,{hdr}\n\
             2025-01-10T10:00:00Z,inbound,BTC,1,0,buy,{v1}\n\
             2025-06-10T10:00:00Z,outbound,BTC,{amount},0.01,{kind},{v2}\n"
        );
        let csv_path = root.join("tx.csv");
        std::fs::write(&csv_path, csv).unwrap();

        kassiber(root, &["init"]);
        kassiber(root, &["workspaces", "create", "W"]);
        kassiber(
            root,
            &[
                "profiles",
                "create",
                "P",
                "--workspace",
                "W",
                "--fiat-currency",
                "EUR",
                "--tax-country",
                country,
            ],
        );
        kassiber(
            root,
            &["wallets", "create", "--label", "A", "--kind", "custom"],
        );
        kassiber(
            root,
            &[
                "wallets",
                "import-csv",
                "--wallet",
                "A",
                "--file",
                csv_path.to_str().unwrap(),
                "--amount-includes-fee",
                flag,
            ],
        );

        let before = daemon(root, "ui.overview.snapshot");
        if mode == "cache" {
            kassiber(
                root,
                &["rates", "set", "BTC-EUR", "2025-06-10T09:59:00Z", "60000"],
            );
        }
        kassiber(root, &["journals", "process"]);
        let after = daemon(root, "ui.overview.snapshot");
        let desktop_txs = daemon(root, "ui.transactions.list");
        let txs = kassiber(root, &["transactions", "list"]);
        let summary = kassiber(root, &["reports", "summary"]);
        let tax_summary = kassiber(root, &["reports", "tax-summary"]);
        let balance_sheet = kassiber(root, &["reports", "balance-sheet"]);
        let portfolio = kassiber(root, &["reports", "portfolio-summary"]);
        let capital_gains = kassiber(root, &["reports", "capital-gains"]);
        let balance_history = kassiber(root, &["reports", "balance-history"]);
        let journal_entries = kassiber(root, &["reports", "journal-entries"]);
        let exit_tax = kassiber(
            root,
            &["reports", "exit-tax", "--departure-date", "2025-06-10"],
        );
        let e1kv = if country == "at" {
            kassiber(root, &["reports", "austrian-e1kv", "--year", "2025"])
        } else {
            Value::Null
        };
        let exported_csv = read_exported_csv(root);

        let mut bundle = serde_json::json!({
            "before": before,
            "after": after,
            "desktop_txs": desktop_txs,
            "txs": txs,
            "summary": summary,
            "tax_summary": tax_summary,
            "balance_sheet": balance_sheet,
            "portfolio": portfolio,
            "capital_gains": capital_gains,
            "balance_history": balance_history,
            "journal_entries": journal_entries,
            "exit_tax": exit_tax,
            "e1kv": e1kv,
        });
        strip_volatile(&mut bundle);
        (bundle, exported_csv)
    };

    // Generic value-only: Bugs 1, 2, 3, 5, 7
    let (top_val, top_csv) = run_sale("generic", "value", false);
    let (incl_val, incl_csv) = run_sale("generic", "value", true);
    assert_eq!(top_val, incl_val, "generic value-only parity");
    assert_eq!(top_csv, incl_csv, "generic value-only CSV export parity");
    assert_eq!(top_val["before"]["balanceSummary"]["totalBtc"], 0.49);
    assert_eq!(top_val["after"]["txs"][0]["amountSat"], -50_000_000);
    assert_eq!(top_val["after"]["portfolioSeries"][1]["priceEur"], 60_000.0);
    assert_eq!(top_val["txs"][0]["amount"], 0.5);
    assert_eq!(top_val["summary"]["realized"]["proceeds"], 30_000.0);
    assert_eq!(top_val["summary"]["realized"]["gain_loss"], 4_500.0);
    assert_eq!(top_val["summary"]["holdings"]["market_value"], 29_400.0);
    assert_eq!(top_val["summary"]["asset_flow"][0]["outbound_amount"], 0.5);
    assert!(
        top_csv.contains(",0.50000000,50000000000,0.01000000,1000000000,EUR,60000,30000,30000.0000000,600.0000000,"),
        "transactions.csv should export principal, unit rate 60000 and fiat_fee 600: {top_csv}"
    );

    // Generic cache-priced: Bug 4
    let (top_cache, _) = run_sale("generic", "cache", false);
    let (incl_cache, _) = run_sale("generic", "cache", true);
    assert_eq!(top_cache, incl_cache, "generic cache-priced parity");
    assert_eq!(top_cache["txs"][0]["fiat_value"], 30_000.0);
    assert_eq!(top_cache["after"]["txs"][0]["eur"], -30_000.0);

    // A send that only pays a fee.
    let (top_fee, _) = run_sale("generic", "fee", false);
    let (incl_fee, _) = run_sale("generic", "fee", true);
    assert_eq!(top_fee, incl_fee, "fee-only parity");

    // Austrian value-only: Bug 6 (E 1kv line 174 = 4,500.00 EUR)
    let (top_at, _) = run_sale("at", "value", false);
    let (incl_at, _) = run_sale("at", "value", true);
    assert_eq!(top_at, incl_at, "Austria value-only parity");
    assert_eq!(
        top_at["e1kv"]["kennzahl_totals"]["174"]["amount_eur_cents"],
        450_000
    );

    // Transfer suggestion with fee > 1% tolerance: Bug 8
    let run_transfer = |inclusive: bool| {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let amount = if inclusive { "0.51" } else { "0.5" };
        let flag = if inclusive { "true" } else { "false" };
        let txid = "a".repeat(64);
        let buy_id = "b".repeat(64);
        let a_csv = root.join("a.csv");
        let b_csv = root.join("b.csv");
        std::fs::write(
            &a_csv,
            format!(
                "occurred_at,txid,direction,asset,amount,fee,kind,fiat_currency,fiat_value\n\
                 2025-01-10T10:00:00Z,{buy_id},inbound,BTC,1,0,buy,EUR,50000\n\
                 2025-06-10T10:00:00Z,{txid},outbound,BTC,{amount},0.01,withdrawal,EUR,30000\n"
            ),
        )
        .unwrap();
        std::fs::write(
            &b_csv,
            format!(
                "occurred_at,txid,direction,asset,amount,fee,kind,fiat_currency,fiat_value\n\
                 2025-06-10T10:00:00Z,{txid},inbound,BTC,0.5,0,deposit,,\n"
            ),
        )
        .unwrap();
        kassiber(root, &["init"]);
        kassiber(root, &["workspaces", "create", "W"]);
        kassiber(
            root,
            &[
                "profiles",
                "create",
                "P",
                "--workspace",
                "W",
                "--fiat-currency",
                "EUR",
                "--tax-country",
                "generic",
            ],
        );
        for (wallet, file) in [("a", &a_csv), ("b", &b_csv)] {
            kassiber(
                root,
                &["wallets", "create", "--label", wallet, "--kind", "custom"],
            );
            kassiber(
                root,
                &[
                    "wallets",
                    "import-csv",
                    "--wallet",
                    wallet,
                    "--file",
                    file.to_str().unwrap(),
                    "--amount-includes-fee",
                    flag,
                ],
            );
        }
        let suggest = kassiber(root, &["transfers", "suggest"]);
        kassiber(
            root,
            &["transfers", "pair", "--tx-out", &txid, "--tx-in", &txid],
        );
        let listed = kassiber(root, &["transfers", "list"]);
        let mut out = serde_json::json!({
            "suggest": suggest,
            "listed": listed,
        });
        strip_volatile(&mut out);
        out
    };

    let top_txf = run_transfer(false);
    let incl_txf = run_transfer(true);
    assert_eq!(top_txf, incl_txf, "transfer suggestion & list parity");
    assert_eq!(top_txf["suggest"]["counts"]["total"], 1);
    assert_eq!(top_txf["suggest"]["candidates"][0]["out_amount"], 0.5);
    assert_eq!(top_txf["suggest"]["candidates"][0]["swap_fee"], 0.01);
    assert_eq!(top_txf["listed"][0]["out"]["full_amount"], 0.5);
}

/// Strike, Coinfinity, Pocket and Bull Bitcoin store the market rate beside a
/// total that holds the fee. The fee belongs to the cost and lowers the
/// proceeds, as for a trade stored by its total alone.
#[test]
fn a_trade_costs_its_total_whatever_rate_stands_beside_it() {
    let gains = |country: &str, buy_rate: &str, sell_rate: &str| {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let file = root.join("trades.csv");
        std::fs::write(
            &file,
            format!(
                "occurred_at,direction,asset,amount,fee,kind,fiat_currency,fiat_rate,fiat_value,pricing_source_kind,pricing_quality\n\
                 2025-01-10T10:00:00Z,inbound,BTC,1,0,buy,EUR,{buy_rate},50010,exchange_execution,exact\n\
                 2025-06-10T10:00:00Z,outbound,BTC,1,0,sell,EUR,{sell_rate},59990,exchange_execution,exact\n"
            ),
        )
        .unwrap();
        let file = file.to_str().unwrap();
        for args in [
            &["init"][..],
            &["workspaces", "create", "W"],
            &[
                "profiles",
                "create",
                "P",
                "--workspace",
                "W",
                "--fiat-currency",
                "EUR",
                "--tax-country",
                country,
            ],
            &["wallets", "create", "--label", "A", "--kind", "custom"],
            &["wallets", "import-csv", "--wallet", "A", "--file", file],
            &["journals", "process"],
        ] {
            kassiber(root, args);
        }
        let row = kassiber(root, &["reports", "capital-gains"])[0].clone();
        (row["cost_basis"].clone(), row["proceeds"].clone())
    };
    for country in ["at", "de", "generic"] {
        for (buy, sell) in [("50000", "60000"), ("", "")] {
            assert_eq!(
                gains(country, buy, sell),
                (50_010.0.into(), 59_990.0.into()),
                "{country} with the rate '{buy}'"
            );
        }
    }
}
