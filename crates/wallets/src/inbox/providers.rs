//! Synthetic exports only. The native file reader and the restricted
//! in-memory handoff must agree on amounts, identities and raw evidence.
use super::*;

const BINANCE: &str = include_str!("../../../../docs/exchanges/samples/binance/history.csv");
const VAVO: &str = include_str!("../../../../docs/exchanges/samples/bitvavo/transactions.csv");
const BITCOINDE: &str =
    include_str!("../../../../docs/exchanges/samples/bitcoinde/transactions.csv");
const FINEX: &str = include_str!("../../../../docs/exchanges/samples/bitfinex/deposit.csv");
const LEDGER: &str = include_str!("../../../../docs/exchanges/samples/ledger-live/operations.csv");

#[test]
fn original_references_match_across_readers_without_trimming_provider_data() {
    let dir = Folder::new();
    let swap = format!(
        "{}\nEurope/Amsterdam,2024-01-02,10:00:00.250,buy,ETH,0.2,BTC,0.05,BTC,-0.01,BNB,0.001,Completed,bitvavo:sample:out\n",
        VAVO.lines().next().unwrap()
    );
    for (native, row, count) in [
        (
            swap.as_str(),
            "2024-01-02T09:00:00Z,Bitvavo,Trade,BTC,0.01,ETH,0.2,BNB,0.001,,bitvavo:sample:out",
            3,
        ),
        (
            BITCOINDE,
            "2024-01-02T09:00:00Z,Bitcoin.de,Trade,EUR,398,BTC,0.0099,,,,TRADE1",
            1,
        ),
        (
            FINEX,
            "2024-01-01T00:00:00Z,Bitfinex,Deposit,,,BTC,0.05,,,,301",
            1,
        ),
    ] {
        let history = format!("{}\n{row}\n", BP.lines().next().unwrap());
        let first = dir.put("first", native);
        let result = preview(&[first.clone(), dir.put("second", &history)]);
        assert_eq!(
            result["files"][0]["overlaps"],
            json!([{"index":2,"matches":count,"conflicts":0}]),
            "{result}"
        );
        let changed = history
            .replace("bitvavo:sample:out", "sample")
            .replace("TRADE1", "TRADE2")
            .replace(",,,,301", ",,,,302");
        let conflict = preview(&[first, dir.put("second", changed)]);
        assert_eq!(
            conflict["files"][0]["overlaps"],
            json!([{"index":2,"matches":0,"conflicts":count,"reasons":["reference"]}]),
            "{conflict}"
        );
    }
}

#[test]
fn ledger_overlap_requires_exact_bitcoin_amounts_and_fees() {
    let dir = Folder::new();
    let header = LEDGER.lines().next().unwrap();
    for asset in ["BTC", "LBTC"] {
        let export = |amount: &str, fee: &str| {
            format!("{header}\n2024-01-03T02:00:00Z,{asset},OUT,{amount},{fee},sample-out\n")
        };
        let single = dir.put("first", export("0.01", "0.0001"));
        for (amount, fee, exact) in [
            ("0.01", "0.0001", true),
            ("0.010000000001", "0.0001", false),
            ("0.01", "0.000100000001", false),
        ] {
            let extra = format!("2024-01-04T02:00:00Z,{asset},IN,0.02,0,sample-in\n");
            let more = dir.put("second", export(amount, fee) + &extra);
            let result = preview(&[single.clone(), more]);
            let rows = &result["files"];
            assert_eq!(rows[0]["status"], "ready", "{result}");
            if exact {
                assert_eq!(rows[0]["suggested_source"], 2, "{result}");
                assert_eq!(rows[1]["suggested_source"], 2, "{result}");
            } else {
                assert_eq!(rows[1]["status"], "needs_input", "{result}");
                assert_eq!(rows[1]["reason"], "review_rows");
                assert_eq!(rows[1]["detail"]["reason"], "amount");
                for row in rows.as_array().unwrap() {
                    assert!(row.get("suggested_source").is_none());
                    assert!(row.get("suggested_sources").is_none());
                }
            }
        }
    }
}

#[test]
fn provider_snapshots_match_native_rows_and_never_reopen_the_path() {
    let dir = Folder::new();
    for (format, input, mixed, count) in [
        (Format::Bitstamp, STAMP, false, 1),
        (Format::CoinTracking, CT, false, 1),
        (Format::Blockpit, BP, false, 2),
        (Format::BinanceHistory, BINANCE, true, 2),
        (Format::Bitvavo, VAVO, true, 2),
        (Format::Bitcoinde, BITCOINDE, false, 1),
        (Format::Bitfinex, FINEX, false, 1),
        (Format::LedgerLive, LEDGER, true, 2),
    ] {
        let path = dir.put(format.name(), input);
        let copy = dir.put("copy", format!("\u{feff}{}", input.replace('\n', "\r\n")));
        let paths = [path.clone(), copy];
        let result = preview(&paths);
        let first = &result["files"][0];
        assert_eq!(first["status"], "ready", "{format:?} {result}");
        assert_eq!(first["format"], format.name());
        assert_eq!(
            first["reason"],
            if mixed {
                "crypto_history"
            } else {
                "recognized"
            }
        );
        assert_eq!(first["coverage"]["asset_count"], if mixed { 2 } else { 1 });
        assert_eq!(first["rows"], input.lines().count() - 1);
        assert_eq!(result["files"][1]["duplicate_of"], 1);
        assert!(result["files"][1].get("digest").is_none());
        for marker in ["sample-", "synthetic", "TRADE1", "inbox-test-"] {
            assert!(!result.to_string().contains(marker));
        }
        let path = path.to_str().unwrap();
        let target = tax_platform::Target {
            scope: if mixed {
                assets::Scope::Crypto
            } else {
                assets::Scope::Bitcoin
            },
            wallet: "test",
        };
        let (original, expected_tally) = format.load_for(path, target).unwrap();
        let captured = Scan::run(&paths, true).batch.unwrap().remove(&1).unwrap();
        fs::write(path, WORDS).unwrap();
        let load = captured.load(target).unwrap();
        let (checked, tally, voided) = (load.rows, load.tally, load.voided);
        assert_eq!(tally, expected_tally);
        assert!(voided.is_empty());
        assert_eq!(checked.len(), count);
        assert_eq!(checked.len(), original.len());
        for (a, b) in checked.iter().zip(original) {
            assert_eq!(a.data, b.data);
            assert_eq!(a.original, b.original);
        }
    }
}

/// The status, the scope and what was left out of one export.
fn outcome(input: &str) -> (Candidate, BTreeMap<&'static str, i64>) {
    let dir = Folder::new();
    let path = dir.put("export", input);
    let item = detect::classify(input.as_bytes());
    let mut batch = Scan::run(&[path], true).batch.unwrap();
    assert_eq!(batch.contains_key(&1), item.status == "ready", "{input}");
    let left_out = batch.remove(&1).map(|file| {
        let scope = if file.crypto {
            assets::Scope::Crypto
        } else {
            assets::Scope::Bitcoin
        };
        let target = tax_platform::Target { scope, wallet: "" };
        file.read(Some(target)).unwrap().left_out
    });
    (item, left_out.unwrap_or_default())
}

#[test]
fn skipped_rows_are_counted_and_the_rest_imports() {
    let phoenix = "date,id,type,amount_msat,amount_fiat,fee_credit_msat,mining_fee_sat,mining_fee_fiat,service_fee_msat,service_fee_fiat,payment_hash,tx_id,destination,description\n2024-05-01T10:00:00Z,sample-1,lightning_received,100000000,,0,0,,0,,,,,\n";
    let river = "Date,Sent Amount,Sent Currency,Received Amount,Received Currency,Fee Amount,Fee Currency,Tag\n2024-05-01 10:00:00,100,USD,0.002,BTC,1,USD,Buy\n2024-05-02 10:00:00,,,100,USD,,,Cash Deposit\n";
    let bull = "ORDER_STATUS,PAYIN_AMOUNT,PAYIN_CURRENCY,PAYOUT_AMOUNT,PAYOUT_CURRENCY,COMPLETED_AT (UTC),TRANSACTION_ID\nCompleted,100,EUR,0.002,BTC,2024-05-01T10:00:00Z,sample-1\nCancelled,100,EUR,0.002,BTC,2024-05-02T10:00:00Z,sample-2\nIn progress,100,EUR,0.002,BTC,2024-05-03T10:00:00Z,sample-3\n";
    let ledger = format!("{LEDGER}2024-01-05T02:00:00Z,BTC,OUT,0,0.0001,sample-fee\n");
    let strike = "Reference,Date & Time (UTC),Transaction Type,Amount EUR,Fee EUR,Amount BTC,Fee BTC,BTC Price,Destination,Description,Transaction Hash,Note\n\
        s-in,4/6/2026 11:09,Receive,,,0.01,,,,,,\n\
        s-sold,8/21/2026 21:45,Sale,198,,,,99000,,Executed target order,,\n\
        s-sold,8/21/2026 21:42,Sale,,,-0.00202,0.00002,100000,,Initiated target order,,\n\
        s-gone,8/22/2026 21:45,Sale,,,0.00202,,100000,,Cancelled/expired target order,,\n\
        s-gone,8/22/2026 21:42,Sale,,,-0.00202,0.00002,100000,,Initiated target order,,\n\
        s-open,8/23/2026 21:42,Sale,,,-0.00202,0.00002,100000,,Initiated target order,,\n\
        s-cash,8/24/2026 21:42,Deposit,50,,,,,,,,\n";
    let pocket = "type,date,reference,price.currency,price.amount,cost.currency,cost.amount,fee.currency,fee.amount,value.currency,value.amount\n\
        exchange,2025-01-02,order,EUR,,EUR,100,EUR,1.2,BTC,0.002\n\
        withdrawal,2025-01-03,joined,EUR,,EUR,0,BTC,0.00001,BTC,0.00199\n\
        withdrawal,2025-02-03,alone,EUR,,EUR,0,BTC,0.00001,BTC,0.00599\n\
        deposit,2025-01-01,cash,EUR,,EUR,100,EUR,0,EUR,100\n";
    let vavo = |status: &str| VAVO.replacen("Completed", status, 1);
    for (input, rows, crypto, left_out) in [
        (vavo("Canceled"), 1, false, vec![("cancelled", 1)]),
        (vavo("Pending"), 1, false, vec![("other", 1)]),
        (ledger, 2, true, vec![("other", 1)]),
        (
            format!("{BP}2023-04-05,Manual,Deposit,,,EUR,20,,,,\n"),
            2,
            false,
            vec![("fiat_only", 1)],
        ),
        (
            format!("{CT}Deposit,20,EUR,,,,,2023-04-05,,\n"),
            1,
            false,
            vec![("fiat_only", 1)],
        ),
        (phoenix.into(), 1, false, vec![]),
        (river.into(), 1, false, vec![("fiat_only", 1)]),
        (
            strike.into(),
            2,
            false,
            vec![("cancelled", 2), ("fiat_only", 1), ("other", 1)],
        ),
        (
            pocket.into(),
            1,
            false,
            vec![("fiat_only", 1), ("other", 1)],
        ),
        (bull.into(), 1, false, vec![("cancelled", 1), ("other", 1)]),
    ] {
        let (item, counted) = outcome(&input);
        assert_eq!(item.status, "ready", "{input} {:?}", item.issue);
        assert_eq!((item.stored(), item.crypto), (rows, crypto), "{input}");
        assert_eq!(counted, left_out.into_iter().collect(), "{input}");
    }
}

#[test]
fn fiat_only_exports_explain_why_they_have_no_import() {
    let cash = format!(
        "{}\nDeposit,20,EUR,,,,,2023-04-05,,\n",
        CT.lines().next().unwrap()
    );
    let item = detect::classify(cash.as_bytes());
    assert_eq!(
        (item.status, item.reason, item.rows),
        ("skipped", "no_movements", Some(1))
    );
    assert!(item.reading.is_none());
}

#[test]
fn mixed_exports_require_a_decision_before_omitting_coins() {
    for input in [
        VAVO.replace("0.04,", "0.040000000001,"),
        LEDGER.replace("ETH,IN,0.071,0", "ETH,OUT,0.071,0.05"),
    ] {
        let item = detect::classify(input.as_bytes());
        assert_eq!(item.status, "needs_input");
        assert_eq!(item.stored(), 0);
        assert!(item.issue.is_some());
    }
}

#[test]
fn unreadable_or_ambiguous_exports_are_named_and_never_planned() {
    for (invalid, reason) in [
        (BINANCE.replacen("100,", "200,", 1), "other_account"),
        (BINANCE.replace("Transaction Buy", "Unknown"), "type"),
        (BINANCE.replace("Transaction Spend", "P2P Trading"), "other"),
        (
            FINEX.replace("COMPLETED", "PROCESSING"),
            "nothing_to_import",
        ),
        (FINEX.replace("BTC", "ETH"), "nothing_to_import"),
        (BITCOINDE.replace("0.00990000\n", "0.00890000\n"), "asset"),
        (LEDGER.replace("2024-01-03T02:00:00Z", ""), "date"),
    ] {
        let (item, _) = outcome(&invalid);
        assert_eq!(item.status, "needs_input", "{invalid}");
        let (_, found) = item.issue.expect("a named issue");
        if reason != "other" {
            assert_eq!(found, reason, "{invalid}");
        }
        assert!(item.reading.is_none());
    }
    for ambiguous in [
        CT.replace("Comment", "Fee Amount"),
        BP.replace("Comments", "Fee Asset (optional)"),
    ] {
        assert_eq!(outcome(&ambiguous).0.reason, "ambiguous");
    }
    let secret = LEDGER.replace("sample-token", WORDS);
    assert_eq!(outcome(&secret).0.reason, "private_material");
}

#[test]
fn tax_platform_variants_use_the_same_aliases_as_the_native_reader() {
    let ct = CT
        .replace("Fee,Fee Currency", "Fee Amount,Fee Cur.")
        .replace("Tx-ID", "Tx-ID (optional)")
        .replace(',', ";");
    let bp = BP
        .replace(
            "Fee Asset,Fee Amount,Comments,Trx. ID",
            "Fee Asset (optional),Fee Amount (optional),Comment (optional),Trx. ID (optional)",
        )
        .replace(',', "\t");
    for (format, input) in [(Format::CoinTracking, ct), (Format::Blockpit, bp)] {
        let item = detect::classify(input.as_bytes());
        assert_eq!(item.format, format.name());
        assert_eq!(item.status, "ready");
    }
}

/// Bitpanda names the account's owner above its header.
#[test]
fn a_bitpanda_history_is_recognized_below_its_owner_lines() {
    const BITPANDA: &str =
        include_str!("../../../../docs/exchanges/samples/bitpanda/transactions.csv");
    let dir = Folder::new();
    let paths = [dir.put("bitpanda", BITPANDA)];
    let result = preview(&paths);
    let file = &result["files"][0];
    assert_eq!(file["format"], "bitpanda_csv", "{result}");
    assert_eq!(file["status"], "ready", "{result}");
    assert_eq!(file["reason"], "crypto_history");
    assert_eq!(file["rows"], 4);
    assert!(!result.to_string().contains("sample"), "{result}");
    let target = tax_platform::Target {
        scope: assets::Scope::Crypto,
        wallet: "test",
    };
    let captured = Scan::run(&paths, true).batch.unwrap().remove(&1).unwrap();
    let super::Reading { rows, tally, .. } = captured.read(Some(target)).unwrap();
    let native = Format::Bitpanda
        .load_for(paths[0].to_str().unwrap(), target)
        .unwrap();
    assert_eq!(tally, native.1);
    assert_eq!(rows.len(), 3);
    for (a, b) in rows.iter().zip(native.0) {
        assert_eq!(a.original, b.original);
    }
}

#[test]
fn binance_only_an_empty_final_remark_may_be_absent() {
    let short = BINANCE.replace(",\n", "\n");
    let item = detect::classify(short.as_bytes());
    assert_eq!(item.stored(), 2);
    assert!(item.crypto);
    assert!(!item.native);
    let no_change = short.replace(",-100\n", "\n");
    let item = detect::classify(no_change.as_bytes());
    assert_eq!(item.issue, Some((Some(3), "columns")));
}

#[test]
fn an_extra_pending_field_stops_smart_and_dedicated_imports() {
    let dir = Folder::new();
    let kraken = "txid,refid,time,type,subtype,aclass,asset,amount,fee,balance\nK1,R1,2024-01-03 10:00:00,deposit,,currency,XXBT,0.02,0,0.02\n";
    for (format, input) in [
        (Format::Bitstamp, STAMP),
        (Format::CoinTracking, CT),
        (Format::Blockpit, BP),
        (Format::Bitvavo, VAVO),
        (Format::Bitcoinde, BITCOINDE),
        (Format::LedgerLive, LEDGER),
        (Format::Kraken, kraken),
    ] {
        let sep = if format == Format::Bitcoinde {
            ';'
        } else {
            ','
        };
        let shown = input
            .lines()
            .enumerate()
            .map(|(i, line)| {
                let value = if i == 0 {
                    "Transaction Status"
                } else if i == 1 {
                    "Pending"
                } else {
                    "Completed"
                };
                format!("{line}{sep}{value}\n")
            })
            .collect::<String>();
        let path = dir.put(format.name(), &shown);
        let target = tax_platform::Target {
            scope: assets::Scope::Crypto,
            wallet: "test",
        };
        let item = detect::classify(shown.as_bytes());
        assert_eq!(item.status, "needs_input", "{format:?} {shown}");
        assert!(item.reading.is_none());
        assert!(
            format.load_for(path.to_str().unwrap(), target).is_err(),
            "{format:?}"
        );
    }
}
