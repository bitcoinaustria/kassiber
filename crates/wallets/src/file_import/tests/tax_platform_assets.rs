//! CoinTracking and Blockpit exports under a wallet's asset scope
//! (docs/plan/24-crypto-assets.md): the `bitcoin` scope counts what it
//! leaves out, the `crypto` scope imports other crypto assets, swaps pair
//! once, third-asset fees get their own row, and anything unmapped is refused.
use super::*;

const CT: &str =
    "Type,Buy Amount,Buy Currency,Sell Amount,Sell Currency,Fee,Fee Currency,Exchange,Trade-Group,Comment,Date,Tx-ID\n";
const BP: &str = "Date (UTC),Integration Name,Label,Outgoing Asset,Outgoing Amount,Incoming Asset,Incoming Amount,Fee Asset,Fee Amount,Comments,Trx. ID\n";

/// A provider migration wallet ('Source') in an Austrian EUR book.
fn book(format: Format, scope: Option<&str>) -> Connection {
    let conn = fixture();
    conn.execute(
        "UPDATE wallets SET kind=? WHERE id='wallet'",
        [format.migration_kind()],
    )
    .unwrap();
    conn.execute_batch("UPDATE profiles SET tax_country='at', fiat_currency='EUR' WHERE id='p'")
        .unwrap();
    if let Some(scope) = scope {
        assets::Scope::parse(scope)
            .unwrap()
            .store(&conn, "p", "wallet")
            .unwrap();
    }
    conn
}

/// Each stored row of the wallet, in a readable line.
fn stored(conn: &Connection) -> Vec<String> {
    let mut statement = conn
        .prepare(
            "SELECT direction,asset,amount,fee,COALESCE(kind,''),COALESCE(fiat_value_exact,''),\
             CASE WHEN fiat_value_exact IS NULL THEN '' ELSE fiat_currency END,pricing_quality,COALESCE(pricing_pair,'') FROM transactions \
             WHERE wallet_id='wallet' ORDER BY occurred_at,direction DESC,asset",
        )
        .unwrap();
    statement
        .query_map([], |r| {
            Ok(format!(
                "{} {} {} fee={} {} {}{} {} {}",
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
            )
            .trim_end()
            .to_owned())
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn envelope(result: &Py, key: &str) -> String {
    kassiber_pyjson::dumps(
        kassiber_envelope::get(result, key).unwrap_or(&Py::Null),
        &Default::default(),
    )
    .unwrap()
}

fn pairs(conn: &Connection) -> usize {
    let scope = kassiber_transfers::Scope {
        workspace_id: "ws",
        profile_id: "p",
    };
    kassiber_transfers::paired_transaction_ids(conn, &scope)
        .unwrap()
        .len()
}

#[test]
fn bitcoin_scope_keeps_bitcoin_and_counts_what_it_skips() {
    for (format, body) in [
        (
            Format::CoinTracking,
            format!(
                "{CT}Trade,0.1,BTC,3000,EUR,,,Kraken,,,2025-02-01,t-btc\n\
                 Trade,2,ETH,4000,EUR,,,Kraken,,,2025-02-02,t-eth\n\
                 Trade,100,SOL,1,ETH,,,Kraken,,,2025-02-03,t-sol\n\
                 Deposit,50,USDT,,,,,Kraken,,,2025-02-04,\n\
                 Deposit,100,EUR,,,,,Kraken,,,2025-02-05,\n\
                 Trade,500,EUR,1,ETH,0.0001,BTC,Kraken,,,2025-02-06,\n"
            ),
        ),
        (
            Format::Blockpit,
            format!(
                "{BP}2025-02-01,Kraken,Trade,EUR,3000,BTC,0.1,,,,t-btc\n\
                 2025-02-02,Kraken,Trade,EUR,4000,ETH,2,,,,t-eth\n\
                 2025-02-03,Kraken,Trade,ETH,1,SOL,100,,,,t-sol\n\
                 2025-02-04,Kraken,Deposit,,,USDT,50,,,,\n\
                 2025-02-05,Kraken,Deposit,,,EUR,100,,,,\n\
                 2025-02-06,Kraken,Trade,ETH,1,EUR,500,BTC,0.0001,,\n"
            ),
        ),
    ] {
        let conn = book(format, None);
        let result = import_kind(&conn, &body, format).unwrap();
        // BTC behaves as before: the buy, and the standalone BTC fee row of
        // a trade the scope skips.
        assert_eq!(
            kassiber_envelope::get(&result, "imported"),
            Some(&Py::from(2))
        );
        assert_eq!(
            stored(&conn)[0],
            "inbound BTC 10000000000 fee=0 buy 3000EUR exact BTC-EUR",
            "{format:?}"
        );
        assert_eq!(
            envelope(&result, "assets"),
            r#"{"scope": "bitcoin", "skipped": {"ETH": 3, "SOL": 1, "USDT": 1}, "excluded": {}, "next_step": "kassiber wallets update --wallet 'Source' --config '{\"asset_scope\": \"crypto\"}', then sync or import again to keep ETH, SOL, USDT"}"#,
            "{format:?}"
        );
        assert_eq!(envelope(&result, "swap_pairs"), "0");
    }
}

#[test]
fn bitcoin_scope_refusals_name_the_scope_that_imports_them() {
    let conn = book(Format::CoinTracking, None);
    for (row, code, message) in [
        (
            "Trade,0.5,ETH,0.01,BTC,,,Kraken,,,2025-02-01,s",
            "ETH",
            "CoinTracking row 1 trades Bitcoin against unsupported asset ETH",
        ),
        (
            "Trade,0.01,BTC,300,EUR,0.1,BNB,Binance,,,2025-02-01,f",
            "BNB",
            "CoinTracking row 1 has a fee in unsupported asset BNB",
        ),
    ] {
        let error = import_kind(&conn, &format!("{CT}{row}\n"), Format::CoinTracking).unwrap_err();
        assert_eq!(error.message, message);
        assert_eq!(
            error.hint.unwrap().to_string(),
            format!("This wallet imports Bitcoin only. To import {code} and the other crypto assets in this file, run kassiber wallets update --wallet 'Source' --config '{{\"asset_scope\": \"crypto\"}}', then import the file again.")
        );
    }
    // A Bitcoin unit or a fiat currency is no crypto asset: no scope helps.
    let error = import_kind(
        &conn,
        &format!("{CT}Trade,0.01,BTC,300,USD,1,EUR,Kraken,,,2025-02-01,u\n"),
        Format::CoinTracking,
    )
    .unwrap_err();
    assert!(!error.hint.unwrap().contains("asset_scope"));
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 0);
}

#[test]
fn crypto_scope_imports_every_row_kind_for_any_crypto_asset() {
    let conn = book(Format::CoinTracking, Some("crypto"));
    let body = format!(
        "{CT}Trade,2,ETH,4000,EUR,0.01,ETH,Kraken,,,2025-02-02,t-eth\n\
         Trade,1000,EUR,0.5,ETH,5,EUR,Kraken,,,2025-02-03,t-sell\n\
         Staking,0.05,ETH,,,,,Kraken,,,2025-02-04,\n\
         Deposit,10,SOL,,,,,Kraken,,,2025-02-05,0xabc\n\
         Withdrawal,,,3,SOL,0.01,SOL,Kraken,,,2025-02-06,\n\
         Airdrop,100,ARB,,,,,Kraken,,,2025-02-07,\n\
         Mining,0.5,XMR,,,,,Pool,,,2025-02-08,\n\
         Income,5,USDT,,,,,Kraken,,,2025-02-09,\n\
         Lost,,,1,ARB,,,Kraken,,,2025-02-10,\n\
         Deposit,100,EUR,,,,,Kraken,,,2025-02-11,\n"
    );
    let result = import_kind(&conn, &body, Format::CoinTracking).unwrap();
    assert_eq!(
        kassiber_envelope::get(&result, "imported"),
        Some(&Py::from(9))
    );
    assert_eq!(
        stored(&conn),
        [
            // Fiat trades carry the exchange's execution value. CoinTracking's
            // amounts already contain the fee.
            "inbound ETH 200000000000 fee=0 buy 4000EUR exact ETH-EUR",
            "outbound ETH 50000000000 fee=0 sell 1000EUR exact ETH-EUR",
            // Everything else stays unpriced until priced in review.
            "inbound ETH 5000000000 fee=0 staking  missing",
            "inbound SOL 1000000000000 fee=0 deposit  missing",
            "outbound SOL 300000000000 fee=1000000000 withdrawal  missing",
            "inbound ARB 10000000000000 fee=0 airdrop  missing",
            "inbound XMR 50000000000 fee=0 mining  missing",
            "inbound USDT 500000000000 fee=0 income  missing",
            "outbound ARB 100000000000 fee=0 lost  missing",
        ]
    );
    assert_eq!(
        envelope(&result, "assets"),
        r#"{"scope": "crypto", "skipped": {}, "excluded": {}}"#
    );
    // Blockpit labels map the same way.
    let conn = book(Format::Blockpit, Some("crypto"));
    let body = format!(
        "{BP}2025-02-02,Kraken,Trade,EUR,4000,ETH,2,ETH,0.01,,t-eth\n\
         2025-02-04,Kraken,Staking,,,ETH,0.05,,,,\n\
         2025-02-05,Kraken,Deposit,,,SOL,10,,,,\n\
         2025-02-06,Kraken,Withdrawal,SOL,3,,,SOL,0.01,,\n\
         2025-02-07,Kraken,Airdrop,,,ARB,100,,,,\n\
         2025-02-08,Pool,Mining,,,XMR,0.5,,,,\n\
         2025-02-09,Kraken,Hard Fork,,,ETHW,2,,,,\n"
    );
    import_kind(&conn, &body, Format::Blockpit).unwrap();
    assert_eq!(
        stored(&conn),
        [
            "inbound ETH 199000000000 fee=0 buy 4000EUR exact ETH-EUR",
            "inbound ETH 5000000000 fee=0 staking  missing",
            "inbound SOL 1000000000000 fee=0 deposit  missing",
            "outbound SOL 300000000000 fee=1000000000 withdrawal  missing",
            "inbound ARB 10000000000000 fee=0 airdrop  missing",
            "inbound XMR 50000000000 fee=0 mining  missing",
            "inbound ETHW 200000000000 fee=0 hardfork  missing",
        ]
    );
}

#[test]
fn a_tax_tool_cannot_silently_repeat_or_reprice_an_idless_purchase() {
    for (format, source) in [
        (
            Format::CoinTracking,
            format!("{CT}Trade,0.01,BTC,200,EUR,,,Cash,,,2023-02-01T10:00:00Z,\n"),
        ),
        (
            Format::Blockpit,
            format!("{BP}2023-02-01T10:00:00Z,Cash,Trade,EUR,200,BTC,0.01,,,,\n"),
        ),
    ] {
        let conn = book(format, Some("crypto"));
        import_kind(&conn, &source, format).unwrap();
        let before = stored(&conn);
        let copy = source.replace("10:00:00Z", "11:00:00+01:00");
        assert_eq!(
            envelope(&import_kind(&conn, &copy, format).unwrap(), "imported"),
            "0"
        );
        assert_eq!(stored(&conn), before);
        for changed in [
            source.replace("Cash", "Elsewhere"),
            source.replace(",200,", ",510,"),
        ] {
            assert!(import_kind(&conn, &changed, format).is_err());
            assert_eq!(stored(&conn), before);
        }
    }
}

#[test]
fn a_shifted_swap_with_the_same_reference_cannot_add_three_new_legs() {
    for (format, source) in [
        (
            Format::CoinTracking,
            format!("{CT}Trade,2100,USDT,2,ETH,0.01,BNB,Market,,,2021-02-02,t2\n"),
        ),
        (
            Format::Blockpit,
            format!("{BP}2021-02-02,Market,Trade,ETH,2,USDT,2100,BNB,0.01,,t2\n"),
        ),
    ] {
        let conn = book(format, Some("crypto"));
        import_kind(&conn, &source, format).unwrap();
        let before = stored(&conn);
        let noted = source
            .replace("Market,,,", "Market,,reviewed,")
            .replace("0.01,,t2", "0.01,reviewed,t2");
        assert_eq!(
            envelope(&import_kind(&conn, &noted, format).unwrap(), "imported"),
            "0"
        );
        let shifted = source.replace("02-02", "02-03");
        assert!(import_kind(&conn, &shifted, format).is_err());
        let fresh = book(format, Some("crypto"));
        let both = format!("{source}{}", shifted.split_once('\n').unwrap().1);
        assert!(import_kind(&fresh, &both, format).is_err());
        assert!(stored(&fresh).is_empty());
        assert_eq!(stored(&conn), before);
    }
}

#[test]
fn reformatting_a_tax_swap_preserves_both_legs_and_the_third_asset_fee() {
    for (format, source) in [
        (
            Format::CoinTracking,
            format!("{CT}Trade,2100,USDT,2,ETH,0.01,BNB,Market,,,2021-02-02,t2\n"),
        ),
        (
            Format::Blockpit,
            format!("{BP}2021-02-02,Market,Trade,ETH,2,USDT,2100,BNB,0.01,,t2\n"),
        ),
    ] {
        let conn = book(format, Some("crypto"));
        let first = import_kind(&conn, &source, format).unwrap();
        assert_eq!(envelope(&first, "imported"), "3");
        let before = stored(&conn);
        let copy = source.replace(",2,", ",2.00,").replace(",0.01,", ",0.010,");
        let result = import_kind(&conn, &copy, format).unwrap();
        assert_eq!(envelope(&result, "imported"), "0");
        assert_eq!(envelope(&result, "swap_pairs"), "0");
        assert_eq!(stored(&conn), before);
        for conflict in [copy.replace("t2", "t3"), copy.replace(",0.010,", ",0.011,")] {
            assert!(import_kind(&conn, &conflict, format).is_err());
            assert_eq!(stored(&conn), before);
        }
    }
}

#[test]
fn crypto_swaps_pair_once_and_reimports_add_nothing() {
    for (format, body) in [
        (
            Format::CoinTracking,
            format!(
                "{CT}Trade,0.1,BTC,3000,EUR,,,Kraken,,,2025-02-01,t-btc\n\
                 Trade,1.5,ETH,0.05,BTC,0.0001,BTC,Kraken,,,2025-03-01,\n\
                 Trade,1.5,ETH,0.05,BTC,0.0001,BTC,Kraken,,,2025-03-01,\n\
                 Trade,100,USDC,0.04,ETH,1,USDC,Kraken,,,2025-03-02,t-usdc\n"
            ),
        ),
        (
            Format::Blockpit,
            format!(
                "{BP}2025-02-01,Kraken,Trade,EUR,3000,BTC,0.1,,,,t-btc\n\
                 2025-03-01,Kraken,Trade,BTC,0.05,ETH,1.5,BTC,0.0001,,\n\
                 2025-03-01,Kraken,Trade,BTC,0.05,ETH,1.5,BTC,0.0001,,\n\
                 2025-03-02,Kraken,Trade,ETH,0.04,USDC,100,USDC,1,,t-usdc\n"
            ),
        ),
    ] {
        let conn = book(format, Some("crypto"));
        let first = import_kind(&conn, &body, format).unwrap();
        assert_eq!(
            kassiber_envelope::get(&first, "imported"),
            Some(&Py::from(7))
        );
        assert_eq!(envelope(&first, "swap_pairs"), "3", "{format:?}");
        assert_eq!(pairs(&conn), 6);
        assert_eq!(
            stored(&conn),
            [
                "inbound BTC 10000000000 fee=0 buy 3000EUR exact BTC-EUR",
                // A fee in a leg's own asset stays on that leg; two identical
                // trades stay two swaps.
                "outbound BTC 5000000000 fee=10000000 swap  missing",
                "outbound BTC 5000000000 fee=10000000 swap  missing",
                "inbound ETH 150000000000 fee=0 swap  missing",
                "inbound ETH 150000000000 fee=0 swap  missing",
                "outbound ETH 4000000000 fee=0 swap  missing",
                // CoinTracking states what arrived, Blockpit what was credited
                // before its fee.
                if format == Format::CoinTracking {
                    "inbound USDC 10000000000000 fee=0 swap  missing"
                } else {
                    "inbound USDC 9900000000000 fee=0 swap  missing"
                },
            ],
            "{format:?}"
        );
        // Each swap's legs share a reference and are told apart by direction.
        let prefix = format.migration_kind();
        assert_eq!(
            scalar(
                &conn,
                &format!(
                    "SELECT count(*) FROM transactions o JOIN transactions i \
                  ON i.external_id=substr(o.external_id,1,length(o.external_id)-4)||':in' \
                  AND i.direction='inbound' AND o.direction='outbound' \
                  WHERE o.external_id LIKE '{prefix}-swap:%:out'"
                )
            ),
            3
        );
        let again = import_kind(&conn, &body, format).unwrap();
        assert_eq!(
            kassiber_envelope::get(&again, "imported"),
            Some(&Py::from(0))
        );
        assert_eq!(envelope(&again, "swap_pairs"), "0");
        assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 7);
        assert_eq!(pairs(&conn), 6);
    }
}

#[test]
fn third_asset_fees_become_their_own_rows() {
    let conn = book(Format::CoinTracking, Some("crypto"));
    let body = format!(
        "{CT}Trade,0.1,BTC,3000,EUR,0.5,BNB,Binance,,,2025-02-01,t-1\n\
         Trade,2,ETH,0.1,BTC,0.2,BNB,Binance,,,2025-02-02,\n\
         Trade,100,USDC,0.04,ETH,0.00001,BTC,Binance,,,2025-02-03,\n"
    );
    let result = import_kind(&conn, &body, Format::CoinTracking).unwrap();
    assert_eq!(
        kassiber_envelope::get(&result, "imported"),
        Some(&Py::from(8))
    );
    assert_eq!(
        stored(&conn),
        [
            "outbound BNB 0 fee=50000000000 fee  missing",
            "inbound BTC 10000000000 fee=0 buy 3000EUR exact BTC-EUR",
            "outbound BNB 0 fee=20000000000 fee  missing",
            "outbound BTC 10000000000 fee=0 swap  missing",
            "inbound ETH 200000000000 fee=0 swap  missing",
            "outbound BTC 0 fee=1000000 fee  missing",
            "outbound ETH 4000000000 fee=0 swap  missing",
            "inbound USDC 10000000000000 fee=0 swap  missing",
        ]
    );
    // A fiat trade's fee row shares the trade's provider id; a swap's fee
    // row shares the swap's reference.
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE external_id='t-1'"
        ),
        2
    );
    assert_eq!(
        scalar(&conn, "SELECT count(*) FROM transactions WHERE kind='fee' AND external_id LIKE 'cointracking-swap:%:fee'"),
        2
    );
    assert_eq!(envelope(&result, "swap_pairs"), "2");
    let again = import_kind(&conn, &body, Format::CoinTracking).unwrap();
    assert_eq!(
        kassiber_envelope::get(&again, "imported"),
        Some(&Py::from(0))
    );
}

#[test]
fn crypto_scope_refuses_what_it_cannot_map_and_names_the_row() {
    let conn = book(Format::CoinTracking, Some("crypto"));
    for (row, message) in [
        // Unknown types and tickers.
        (
            "Margin Trade,1,ETH,2000,EUR,,,Kraken,,,2025-02-01,",
            "CoinTracking transaction type 'Margin Trade' needs review before import",
        ),
        (
            "Deposit,1000,SATS,,,,,Kraken,,,2025-02-01,",
            "CoinTracking row 1 has unsupported asset SATS",
        ),
        (
            "Trade,1,ETH,15000000,IDR,,,Indodax,,,2025-02-01,",
            "CoinTracking row 1 has unsupported asset IDR",
        ),
        (
            "Deposit,1,XAU,,,,,Kraken,,,2025-02-01,",
            "CoinTracking row 1 has unsupported asset XAU",
        ),
        (
            "Deposit,1,ET H,,,,,Kraken,,,2025-02-01,",
            "CoinTracking row 1 has unsupported asset ET H",
        ),
        // Finer than 11 decimals, on a leg and on a third-asset fee.
        (
            "Deposit,1.000000000001,ETH,,,,,Kraken,,,2025-02-01,",
            "CoinTracking row 1: ETH amount 1.000000000001 has more than 11 decimal places",
        ),
        (
            "Trade,1,ETH,0.1,BTC,0.000000000001,BNB,Kraken,,,2025-02-01,",
            "CoinTracking row 1: BNB fee 1E-12 has more than 11 decimal places",
        ),
        // A tail past the 32 digits a rounded operation keeps is still found.
        (
            "Deposit,1.0000000000000000000000000000000000000001,ETH,,,,,Kraken,,,2025-02-01,",
            "CoinTracking row 1: ETH amount 1.0000000000000000000000000000000000000001 has more than 11 decimal places",
        ),
        (
            "Trade,1.0000000000000000000000000000000000000001,ETH,0.1,BTC,,,Kraken,,,2025-02-01,",
            "CoinTracking row 1: ETH amount 1.0000000000000000000000000000000000000001 has more than 11 decimal places",
        ),
        (
            "Trade,1,ETH,0.1,BTC,0.5000000000000000000000000000000000000001,BNB,Kraken,,,2025-02-01,",
            "CoinTracking row 1: BNB fee 0.5000000000000000000000000000000000000001 has more than 11 decimal places",
        ),
        // Swaps: only a trade, with two assets, both amounts, and no fiat fee.
        (
            "Deposit,1,ETH,0.1,BTC,,,Kraken,,,2025-02-01,",
            "CoinTracking row 1 exchanges BTC for ETH under type 'Deposit'",
        ),
        (
            "Trade,1,ETH,1,ETH,,,Kraken,,,2025-02-01,",
            "CoinTracking row 1 trades ETH for itself",
        ),
        (
            "Trade,,ETH,0.1,BTC,,,Kraken,,,2025-02-01,",
            "CoinTracking row 1: a swap needs both amounts, but its ETH amount is missing or zero",
        ),
        (
            "Trade,1,ETH,0.1,BTC,2,EUR,Kraken,,,2025-02-01,",
            "CoinTracking row 1 has a fee in unsupported asset EUR",
        ),
        (
            "Trade,1,ETH,0.1,BTC,2,,Kraken,,,2025-02-01,",
            "CoinTracking row 1 has a fee in unsupported asset None",
        ),
        // A fiat fee in another currency than the trade's.
        (
            "Trade,1,ETH,2000,EUR,2,USD,Kraken,,,2025-02-01,",
            "CoinTracking row 1 has a fee in unsupported asset USD",
        ),
        // Bitcoin on both sides stays refused.
        (
            "Trade,1,LBTC,1,BTC,,,Kraken,,,2025-02-01,",
            "CoinTracking row 1 has Bitcoin on both sides",
        ),
    ] {
        let error = import_kind(&conn, &format!("{CT}{row}\n"), Format::CoinTracking).unwrap_err();
        assert_eq!(error.code, "validation", "{row}");
        assert_eq!(error.message, message, "{row}");
    }
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 0);
}

#[test]
fn turning_the_scope_on_keeps_bitcoin_rows_and_adds_the_rest() {
    let conn = book(Format::Blockpit, None);
    let body = format!(
        "{BP}2025-02-01,Kraken,Trade,EUR,3000,BTC,0.1,,,,t-btc\n\
         2025-02-02,Kraken,Trade,EUR,4000,ETH,2,,,,t-eth\n\
         2025-02-03,Kraken,Deposit,,,BTC,0.2,,,,\n\
         2025-02-04,Kraken,Staking,,,ETH,0.05,,,,\n"
    );
    let first = import_kind(&conn, &body, Format::Blockpit).unwrap();
    assert_eq!(
        kassiber_envelope::get(&first, "imported"),
        Some(&Py::from(2))
    );
    let before = stored(&conn);
    assets::Scope::Crypto.store(&conn, "p", "wallet").unwrap();
    let second = import_kind(&conn, &body, Format::Blockpit).unwrap();
    assert_eq!(
        kassiber_envelope::get(&second, "imported"),
        Some(&Py::from(2))
    );
    let after = stored(&conn);
    assert!(before.iter().all(|row| after.contains(row)), "{after:?}");
    assert_eq!(after.len(), 4);
}

/// docs/plan/24-crypto-assets.md: another asset arriving with a fee in
/// itself stores what the wallet gained, so the book holds the net quantity
/// (custody counts only an inbound row's amount); the buy's value covers it.
/// A swap's inbound leg does the same. Bitcoin rows keep their fee.
#[test]
fn inbound_fees_in_the_same_asset_leave_the_net_quantity() {
    let conn = book(Format::Blockpit, Some("crypto"));
    let body = format!(
        "{BP}2025-02-01,Kraken,Trade,EUR,500,DOT,100,DOT,0.1,,b-1\n\
         2025-02-02,Kraken,Trade,BTC,0.1,ETH,2,ETH,0.02,,\n\
         2025-02-03,Kraken,Deposit,,,BTC,0.5,BTC,0.0001,,d-1\n"
    );
    import_kind(&conn, &body, Format::Blockpit).unwrap();
    assert_eq!(
        stored(&conn),
        [
            "inbound DOT 9990000000000 fee=0 buy 500EUR exact DOT-EUR",
            "outbound BTC 10000000000 fee=0 swap  missing",
            "inbound ETH 198000000000 fee=0 swap  missing",
            "inbound BTC 50000000000 fee=10000000 deposit  missing",
        ]
    );
    // A fee that takes the whole amount is refused, naming the row.
    let conn = book(Format::Blockpit, Some("crypto"));
    let error = import_kind(
        &conn,
        &format!("{BP}2025-02-01,Kraken,Deposit,,,ETH,1,ETH,1,,\n"),
        Format::Blockpit,
    )
    .unwrap_err();
    assert_eq!(
        error.message,
        "Blockpit row 1 receives 1 ETH but charges a fee of 1 ETH"
    );
}

/// `ui.wallets.import_preview` (docs/reference/imports.md#choosing-the-assets-before-the-first-import):
/// the other crypto assets a file holds, read before its wallet exists.
#[test]
fn the_preview_names_other_crypto_assets_and_whether_bitcoin_only_can_import() {
    let preview = |content: &str, format: Format| {
        let file = std::env::temp_dir().join(format!(
            "kassiber-preview-{}-{:?}.csv",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::write(&file, content).unwrap();
        let result = preview_assets(file.to_str().unwrap(), format, "History");
        std::fs::remove_file(file).unwrap();
        result.map(|r| {
            kassiber_pyjson::dumps(&r, &kassiber_pyjson::Options::new().sort_keys(true)).unwrap()
        })
    };
    let mixed = format!(
        "{CT}Trade,0.1,BTC,3000,EUR,,,Kraken,,,2025-02-01,t-btc\n\
         Trade,2,ETH,4000,EUR,,,Kraken,,,2025-02-02,t-eth\n\
         Deposit,3,ETH,,,,,Kraken,,,2025-02-03,d-eth\n\
         Deposit,10,SOL,,,,,Kraken,,,2025-02-04,d-sol\n"
    );
    assert_eq!(
        preview(&mixed, Format::CoinTracking).unwrap(),
        r#"{"bitcoin_only": true, "choice": true, "excluded": {}, "other_assets": {"ETH": 2, "SOL": 1}, "source_format": "cointracking_csv", "unread": {}}"#
    );
    // A Bitcoin-only history asks nothing.
    let bitcoin = format!("{CT}Trade,0.1,BTC,3000,EUR,,,Kraken,,,2025-02-01,t-btc\n");
    assert!(preview(&bitcoin, Format::CoinTracking)
        .unwrap()
        .contains(r#""choice": false"#));
    // A trade of BTC against another coin: only the crypto scope imports it.
    let swap = format!("{CT}Trade,100,SOL,0.1,BTC,,,Kraken,,,2025-02-03,t-sol\n");
    let swapped = preview(&swap, Format::CoinTracking).unwrap();
    assert!(swapped.contains(r#""bitcoin_only": false"#), "{swapped}");
    assert!(
        swapped.contains(r#""choice": true"#) && swapped.contains(r#""SOL": 1"#),
        "{swapped}"
    );
    assert!(swapped.contains(r#""bitcoin_only_error": ""#), "{swapped}");
    // Bitcoin readable, the crypto scope not (a fiat fee on a crypto trade):
    // the other assets are named with the reason, not dropped silently.
    let fiat_fee = format!("{CT}Trade,100,SOL,1,ETH,1,EUR,Kraken,,,2025-02-03,t-x\nTrade,0.1,BTC,3000,EUR,,,Kraken,,,2025-02-01,t-btc\n");
    let refused = preview(&fiat_fee, Format::CoinTracking).unwrap();
    assert!(
        refused.contains(r#""choice": false"#) && refused.contains(r#""crypto_error": ""#),
        "{refused}"
    );
    // The token binds the file's bytes.
    let file = std::env::temp_dir().join(format!("kassiber-token-{}.csv", std::process::id()));
    std::fs::write(&file, &mixed).unwrap();
    let path = file.to_str().unwrap();
    let token = file_preview_token("p", Format::CoinTracking, path).unwrap();
    check_file_preview("p", Format::CoinTracking, path, &token).unwrap();
    assert_ne!(
        file_preview_token("q", Format::CoinTracking, path).unwrap(),
        token
    );
    std::fs::write(
        &file,
        format!("{mixed}Deposit,1,DOT,,,,,Kraken,,,2025-02-05,d-dot\n"),
    )
    .unwrap();
    assert_eq!(
        check_file_preview("p", Format::CoinTracking, path, &token)
            .unwrap_err()
            .code,
        "import_preview_stale"
    );
    std::fs::remove_file(file).unwrap();
    // A generic file keeps no tally and offers nothing.
    assert!(preview("date,amount\n2025-01-01,1\n", Format::Csv)
        .unwrap()
        .contains(r#""choice": false"#));
}

/// A fiat deposit charging a fee in another crypto asset stores a fee-only,
/// unpriced spend of that asset: the deposited euros are not its proceeds.
#[test]
fn a_fiat_rows_crypto_fee_is_an_unpriced_fee_only_spend() {
    let conn = book(Format::CoinTracking, Some("crypto"));
    let body = format!("{CT}Deposit,1000,EUR,,,1,BNB,Binance,,,2025-02-01,d-1\n");
    import_kind(&conn, &body, Format::CoinTracking).unwrap();
    assert_eq!(
        stored(&conn),
        ["outbound BNB 0 fee=100000000000 fee  missing"]
    );
}

/// A Bitcoin fee on another asset's fiat trade is the same row in either
/// scope, so widening the scope adds the other asset's trade and never a
/// second copy of the fee.
#[test]
fn widening_the_scope_keeps_one_bitcoin_fee_row() {
    let conn = book(Format::CoinTracking, Some("bitcoin"));
    let body = format!("{CT}Trade,3000,EUR,1,ETH,0.0001,BTC,Binance,,,2025-02-01,t-2\n");
    import_kind(&conn, &body, Format::CoinTracking).unwrap();
    let narrow = stored(&conn);
    assert_eq!(narrow.len(), 1);
    assert!(
        narrow[0].starts_with("outbound BTC 10000000 fee=0 spend"),
        "{narrow:?}"
    );
    assets::Scope::parse("crypto")
        .unwrap()
        .store(&conn, "p", "wallet")
        .unwrap();
    import_kind(&conn, &body, Format::CoinTracking).unwrap();
    let wide = stored(&conn);
    assert_eq!(
        wide.iter()
            .filter(|row| row.contains(" BTC "))
            .collect::<Vec<_>>(),
        [&narrow[0]],
        "{wide:?}"
    );
    assert!(
        wide.iter()
            .any(|row| row.starts_with("outbound ETH 100000000000 fee=0 sell")),
        "{wide:?}"
    );
}

/// `amount fee flag value` of every stored row, in export order.
fn booked(conn: &Connection) -> Vec<String> {
    let mut statement = conn
        .prepare(
            "SELECT direction||' '||asset||' '||amount||' fee='||fee||' in='||amount_includes_fee||' '||COALESCE(fiat_value_exact,'-') \
             FROM transactions WHERE wallet_id='wallet' ORDER BY occurred_at,direction DESC,asset",
        )
        .unwrap();
    statement
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// The entries of CoinTracking's own help on fees: amounts already contain a
/// fee in their currency, the fee column only informs.
/// <https://cointracking.freshdesk.com/en/support/solutions/articles/29000007202-entering-fees>
/// <https://cointracking.freshdesk.com/en/support/solutions/articles/29000039588-how-fees-are-handled-within-cointracking>
#[test]
fn cointracking_amounts_already_contain_their_fee() {
    let conn = book(Format::CoinTracking, Some("crypto"));
    let body = format!(
        "{CT}Trade,1,BTC,505,EUR,5,EUR,X,,,2025-01-01,a\n\
         Trade,0.99,BTC,500,EUR,0.01,BTC,X,,,2025-01-02,b\n\
         Spend,,,0.201,BTC,0.001,BTC,X,,,2025-01-03,c\n\
         Withdrawal,,,1.001,BTC,0.001,BTC,X,,,2025-01-04,d\n\
         Trade,995,EUR,0.5,ETH,5,EUR,X,,,2025-01-05,e\n\
         Trade,500,EUR,0.101,BTC,0.001,BTC,X,,,2025-01-06,f\n\
         Trade,0.99,ETH,3000,EUR,0.01,ETH,X,,,2025-01-07,g\n\
         Trade,1,BTC,15.01,ETH,0.01,ETH,X,,,2025-01-08,h\n\
         Trade,0.999,ETH,0.05,BTC,0.001,ETH,X,,,2025-01-09,i\n"
    );
    import_kind(&conn, &body, Format::CoinTracking).unwrap();
    let first = booked(&conn);
    assert_eq!(
        first,
        [
            "inbound BTC 100000000000 fee=0 in=0 505",
            "inbound BTC 99000000000 fee=1000000000 in=0 500",
            "outbound BTC 20100000000 fee=100000000 in=1 -",
            "outbound BTC 100100000000 fee=100000000 in=1 -",
            "outbound ETH 50000000000 fee=0 in=0 995",
            "outbound BTC 10100000000 fee=100000000 in=1 500",
            "inbound ETH 99000000000 fee=0 in=0 3000",
            "outbound ETH 1501000000000 fee=1000000000 in=1 -",
            "inbound BTC 100000000000 fee=0 in=0 -",
            "outbound BTC 5000000000 fee=0 in=0 -",
            "inbound ETH 99900000000 fee=0 in=0 -",
        ]
    );
    // The sale's unit price is what the sold 0.1 BTC brought.
    let rate: f64 = conn
        .query_row(
            "SELECT fiat_rate FROM transactions WHERE external_id='f'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(rate, 5000.0);
    import_kind(&conn, &body, Format::CoinTracking).unwrap();
    assert_eq!(booked(&conn), first);
}

/// Blockpit's rule is the opposite: "outgoing, incoming and fee together must
/// exactly match the movement on your account". Its two worked fiat examples
/// and a withdrawal.
/// <https://intercom.help/blockpit/en/articles/18487966-transfer-an-unsupported-exchange-csv-file-into-the-blockpit-excel-template-guide>
#[test]
fn blockpit_amounts_leave_the_fee_out() {
    let conn = book(Format::Blockpit, Some("crypto"));
    let body = format!(
        "{BP}2025-01-01,X,Trade,EUR,12.47,ETH,0.005,EUR,0.03,,a\n\
         2025-01-02,X,Trade,ETH,0.04,EUR,101.65,EUR,0.25,,b\n\
         2025-01-03,X,Withdrawal,BTC,1,,,BTC,0.0001,,c\n\
         2025-01-04,X,Trade,EUR,1000,ETH,1,ETH,0.01,,d\n"
    );
    import_kind(&conn, &body, Format::Blockpit).unwrap();
    assert_eq!(
        booked(&conn),
        [
            "inbound ETH 500000000 fee=0 in=0 12.50",
            "outbound ETH 4000000000 fee=0 in=0 101.40",
            "outbound BTC 100000000000 fee=10000000 in=0 -",
            "inbound ETH 99000000000 fee=0 in=0 1000",
        ]
    );
}

/// A fee in a third currency leaves CoinTracking's balance only through an
/// `Other Fee` row, which its Binance import writes by itself. Such a row and
/// the fee its trade names are one fee; without the row the trade's own fee
/// is kept.
#[test]
fn a_third_currency_fee_is_booked_once() {
    let conn = book(Format::CoinTracking, Some("crypto"));
    let fees = |conn: &Connection| {
        scalar(
            conn,
            "SELECT count(*) FROM transactions WHERE asset='BNB' AND direction='outbound'",
        )
    };
    let trade = |id: &str| format!("Trade,0.1,BTC,3000,EUR,0.50,BNB,Binance,,,2025-02-01,{id}\n");
    let other = "Other Fee,,,0.5,BNB,,,Binance,,,2025-02-01,\n";
    // Two alike trades and one `Other Fee`: the row answers for one of them.
    let body = format!("{CT}{}{other}{}", trade("t1"), trade("t2"));
    import_kind(&conn, &body, Format::CoinTracking).unwrap();
    assert_eq!(fees(&conn), 2);
    // Either way it is a fee, not a sale.
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE asset='BNB' AND amount=0 AND fee=50000000000 AND kind='fee'"
        ),
        2
    );
    import_kind(&conn, &body, Format::CoinTracking).unwrap();
    assert_eq!(fees(&conn), 2);
    // A reordered export picks the same trade.
    let body = format!("{CT}{}{}{other}", trade("t2"), trade("t1"));
    let again = import_kind(&conn, &body, Format::CoinTracking).unwrap();
    assert_eq!(envelope(&again, "imported"), "0");
    assert_eq!(fees(&conn), 2);
    // A fee cell naming another unit is refused, not matched by its number.
    let odd = format!("{CT}{}{other}", trade("t1").replace("0.50,", "0.50 BTC,"));
    let fresh = book(Format::CoinTracking, Some("crypto"));
    assert!(import_kind(&fresh, &odd, Format::CoinTracking).is_err());
    assert!(booked(&fresh).is_empty());
    // Another exchange, moment or quantity is another fee.
    for (n, row) in [
        other.replace("Binance", "Kraken"),
        other.replace("2025-02-01", "2025-02-02"),
        other.replace("0.5", "0.4"),
    ]
    .iter()
    .enumerate()
    {
        let conn = book(Format::CoinTracking, Some("crypto"));
        let body = format!("{CT}{}{row}", trade("t1"));
        import_kind(&conn, &body, Format::CoinTracking).unwrap();
        assert_eq!(fees(&conn), 2, "{n}");
    }
}

#[test]
fn a_fee_larger_than_the_amount_that_contains_it_is_refused() {
    for (row, sent) in [
        ("Withdrawal,,,0.001,BTC,0.002,BTC,X,,,2025-01-01,a", "BTC"),
        ("Trade,1,ETH,0.001,BTC,0.002,BTC,X,,,2025-01-01,a", "BTC"),
        ("Trade,1,ETH,0.001,EUR,0.002,EUR,X,,,2025-01-01,a", "EUR"),
    ] {
        let conn = book(Format::CoinTracking, Some("crypto"));
        let error = import_kind(&conn, &format!("{CT}{row}\n"), Format::CoinTracking).unwrap_err();
        assert_eq!(
            error.message,
            format!("CoinTracking row 1 sends 0.001 {sent} with a larger fee of 0.002")
        );
        assert!(booked(&conn).is_empty());
    }
}

/// A book whose rows an earlier build stored from `rows`, with the fee on top.
fn earlier_book(rows: &str) -> (Connection, String) {
    let conn = book(Format::CoinTracking, Some("crypto"));
    let body = format!("{CT}{rows}");
    tax_platform::FEES_ON_TOP.with(|on_top| on_top.set(true));
    import_kind(&conn, &body, Format::CoinTracking).unwrap();
    tax_platform::FEES_ON_TOP.with(|on_top| on_top.set(false));
    conn.execute(
        "UPDATE profiles SET last_processed_input_version=journal_input_version",
        [],
    )
    .unwrap();
    (conn, body)
}

/// Sends and prices an earlier build stored are repaired by importing the
/// export again, with or without a transaction id.
#[test]
fn importing_the_export_again_repairs_earlier_fee_readings() {
    for id in ["", "id"] {
        let (conn, body) = earlier_book(&format!(
            "Trade,1,BTC,505,EUR,5,EUR,X,,,2025-01-01,{id}\n\
             Trade,995,EUR,1,BTC,5,EUR,X,,,2025-01-02,{id}\n\
             Withdrawal,,,1.001,BTC,0.001,BTC,X,,,2025-01-03,{id}\n"
        ));
        assert_eq!(
            booked(&conn),
            [
                "inbound BTC 100000000000 fee=0 in=0 510",
                "outbound BTC 100000000000 fee=0 in=0 990",
                "outbound BTC 100100000000 fee=100000000 in=0 -",
            ]
        );
        import_kind(&conn, &body, Format::CoinTracking).unwrap();
        assert_eq!(
            booked(&conn),
            [
                "inbound BTC 100000000000 fee=0 in=0 505",
                "outbound BTC 100000000000 fee=0 in=0 995",
                "outbound BTC 100100000000 fee=100000000 in=1 -",
            ]
        );
        assert_eq!(
            scalar(
                &conn,
                "SELECT last_processed_input_version<journal_input_version FROM profiles WHERE id='p'"
            ),
            1,
            "the journals need another run"
        );
    }
}

/// Rows whose quantity changes would be booked beside their earlier selves.
/// The import names them and writes nothing, however the export now spells the
/// amounts; once the earlier rows are gone it reads the whole file.
#[test]
fn an_earlier_reading_with_other_quantities_is_never_booked_beside_the_new_one() {
    let bnb = "Other Fee,,,0.5,BNB,,,Binance,,,2025-02-01,\n";
    for (rows, count) in [
        (
            "Trade,0.99,ETH,3000,EUR,0.01,ETH,X,,,2025-01-07,\n".to_owned(),
            1,
        ),
        (
            "Trade,0.99,ETH,3000,EUR,0.01,ETH,X,,,2025-01-07,g\n".to_owned(),
            1,
        ),
        (
            "Deposit,0.99,ETH,,,0.01,ETH,X,,,2025-01-07,\n".to_owned(),
            1,
        ),
        (
            "Trade,0.99,ETH,0.05,BTC,0.01,ETH,X,,,2025-01-09,\n".to_owned(),
            1,
        ),
        (
            "Trade,1,ETH,0.05,BTC,0.001,BTC,X,,,2025-01-09,\n".to_owned(),
            1,
        ),
        // The trade's own fee row, and the sale the Other Fee row was.
        (
            format!("Trade,0.1,BTC,3000,EUR,0.5,BNB,Binance,,,2025-02-01,t\n{bnb}"),
            2,
        ),
        (
            format!("Trade,1,ETH,0.05,BTC,0.5,BNB,Binance,,,2025-02-01,\n{bnb}"),
            2,
        ),
    ] {
        let (conn, body) = earlier_book(&rows);
        let before = booked(&conn);
        for body in [body.clone(), body.replace("0.99,", "0.990,")] {
            let error = import_kind(&conn, &body, Format::CoinTracking).unwrap_err();
            assert_eq!(error.code, "import_earlier_fee_reading", "{rows}");
            assert!(
                error.message.starts_with(&format!("{count} transaction")),
                "{rows}: {}",
                error.message
            );
            assert_eq!(booked(&conn), before, "{rows}");
        }
        conn.execute("DELETE FROM transactions", []).unwrap();
        import_kind(&conn, &body, Format::CoinTracking).unwrap();
        let now = booked(&conn);
        assert_ne!(now, before, "{rows}");
        // The present reading never refuses itself.
        import_kind(&conn, &body, Format::CoinTracking).unwrap();
        assert_eq!(booked(&conn), now, "{rows}");
    }
}
