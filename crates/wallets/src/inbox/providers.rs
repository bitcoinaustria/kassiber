//! Synthetic exports only. The native file reader and the restricted
//! in-memory handoff must agree on amounts, identities and raw evidence.
use super::*;

const BINANCE: &str = include_str!("../../../kassiber/tests/fixtures/smart_providers/binance.csv");
const VAVO: &str = include_str!("../../../kassiber/tests/fixtures/smart_providers/bitvavo.csv");
const BITCOINDE: &str =
    include_str!("../../../kassiber/tests/fixtures/smart_providers/bitcoinde.csv");
const FINEX: &str = include_str!("../../../kassiber/tests/fixtures/smart_providers/bitfinex.csv");
const LEDGER: &str = include_str!("../../../kassiber/tests/fixtures/smart_providers/ledger.csv");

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
                assert!(rows[1].get("digest").is_none());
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
        let (checked, tally) = captured.load(target).unwrap();
        assert_eq!(tally, expected_tally);
        assert_eq!(checked.len(), count);
        assert_eq!(checked.len(), original.len());
        for (a, b) in checked.iter().zip(original) {
            assert_eq!(a.data, b.data);
            assert_eq!(a.original, b.original);
        }
    }
}

#[test]
fn unsupported_partial_or_conflicting_providers_never_issue_tokens() {
    let dir = Folder::new();
    for invalid in [
        BINANCE.replacen("100,", "200,", 1),
        BINANCE.replace("100,2025", ",2025"),
        BINANCE.replace("Transaction Buy", "Unknown"),
        BINANCE.replace("Transaction Spend", "P2P Trading"),
        BINANCE.replace(',', ";"),
        VAVO.replacen("Completed", "Canceled", 1),
        VAVO.replacen("Completed", "Pending", 1),
        VAVO.replace("0.04,", "0.040000000001,"),
        FINEX.replace("COMPLETED", "PROCESSING"),
        FINEX.replace("BTC", "ETH"),
        BITCOINDE.replace(';', ","),
        BITCOINDE.replace("0.00990000\n", "0.00890000\n"),
        LEDGER.replace("ETH,IN,0.071,0", "ETH,OUT,0.071,0.05"),
        LEDGER.replace("2024-01-03T02:00:00Z", ""),
        LEDGER.replace("sample-token", WORDS),
        CT.replace("Comment", "Fee Amount"),
        BP.replace("Comments", "Fee Asset (optional)"),
    ] {
        let path = dir.put("invalid", &invalid);
        let paths = [path];
        let result = preview(&paths);
        let first = &result["files"][0];
        assert_ne!(first["status"], "ready", "{invalid}");
        assert!(first.get("digest").is_none());
        assert!(!result.to_string().contains("sample-"));
    }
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
        include_str!("../../../kassiber/tests/fixtures/smart_providers/bitpanda.csv");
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
    let (rows, tally) = captured.load(target).unwrap();
    let native = Format::Bitpanda
        .load_for(paths[0].to_str().unwrap(), target)
        .unwrap();
    assert_eq!(tally, native.1);
    assert_eq!(rows.len(), 3);
    for (a, b) in rows.iter().zip(native.0) {
        assert_eq!(a.original, b.original);
    }
}
