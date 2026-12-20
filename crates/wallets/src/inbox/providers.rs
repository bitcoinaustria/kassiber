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
fn provider_snapshots_match_native_rows_and_never_reopen_the_path() {
    let dir = Folder::new();
    for (format, input, mixed, count) in [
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
        let token = token("first", format, input.as_bytes());
        let target = tax_platform::Target {
            scope: if mixed {
                assets::Scope::Crypto
            } else {
                assets::Scope::Bitcoin
            },
            wallet: "test",
        };
        let (original, expected_tally) = format.load_for(path, target).unwrap();
        let captured = Reviewed::capture("first", format, path, &token).unwrap();
        assert!(Reviewed::capture("other", format, path, &token).is_err());
        fs::write(path, WORDS).unwrap();
        assert!(Reviewed::capture("first", format, path, &token).is_err());
        let (checked, tally) = captured.load(target).unwrap();
        assert_eq!(tally, expected_tally);
        assert_eq!(checked.len(), count);
        assert_eq!(checked.len(), original.len());
        for (a, b) in checked.iter().zip(original) {
            assert_eq!(a.data, b.data);
            assert_eq!(a.original, b.original);
        }
        captured.preview("test").unwrap();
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
        assert!(reviewed_selection(
            &paths,
            1,
            &super::super::super::sha256_hex(invalid.as_bytes())
        )
        .is_err());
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
