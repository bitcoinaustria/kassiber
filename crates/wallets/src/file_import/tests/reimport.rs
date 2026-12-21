//! Re-importing a newer export (docs/reference/imports.md#re-importing-a-newer-export):
//! the same file again and an overlapping newer export add only new rows;
//! rows that look like a stored row under another id or amount refuse the
//! import until the user chooses `skip` or `import`; values the stored row
//! keeps are reported; identical ID-less rows of a generic file stay
//! separate rows, compatibly with books that stored them merged.
use super::*;

const HEADER: &str = "date,txid,direction,asset,amount,fee,kind\n";

fn csv(rows: &[&str]) -> String {
    format!("{HEADER}{}\n", rows.join("\n"))
}

fn run(conn: &Connection, content: &str, choice: Option<ChangedRows>) -> Result<Py, AppError> {
    // The sends' fees were paid on top.
    import_stated(conn, content, Format::Csv, "Source", choice, Some(false))
}

fn int(result: &Py, key: &str) -> i64 {
    match kassiber_envelope::get(result, key) {
        Some(Py::Int(n)) => n.to_string().parse().unwrap(),
        other => panic!("{key}: {other:?}"),
    }
}

fn detail(error: &AppError, key: &str) -> i64 {
    match error
        .details
        .as_ref()
        .and_then(|d| kassiber_envelope::get(d, key))
    {
        Some(Py::Int(n)) => n.to_string().parse().unwrap(),
        other => panic!("{key}: {other:?}"),
    }
}

fn dumped(result: &Py, key: &str) -> String {
    kassiber_pyjson::dumps(
        kassiber_envelope::get(result, key).unwrap_or(&Py::Null),
        &kassiber_pyjson::Options::new().sort_keys(true),
    )
    .unwrap()
}

fn rows(conn: &Connection) -> i64 {
    scalar(
        conn,
        "SELECT count(*) FROM transactions WHERE wallet_id='wallet'",
    )
}

#[test]
fn the_same_file_and_a_newer_overlapping_export_add_only_new_rows() {
    let conn = fixture();
    let first = csv(&[
        "2025-01-01,a,in,BTC,0.1,0,",
        "2025-01-02,b,out,BTC,0.05,0.0001,",
    ]);
    assert_eq!(int(&run(&conn, &first, None).unwrap(), "imported"), 2);
    let again = run(&conn, &first, None).unwrap();
    assert_eq!((int(&again, "imported"), int(&again, "unchanged")), (0, 2));
    // Nothing differs: no new keys in the result.
    for key in ["corrections_ignored", "changed_rows", "updated"] {
        assert_eq!(kassiber_envelope::get(&again, key), None, "{key}");
    }
    let newer = csv(&[
        "2025-01-01,a,in,BTC,0.1,0,",
        "2025-01-02,b,out,BTC,0.05,0.0001,",
        "2025-01-03,c,in,BTC,0.2,0,",
    ]);
    let result = run(&conn, &newer, None).unwrap();
    assert_eq!((int(&result, "imported"), int(&result, "skipped")), (1, 2));
    assert_eq!(rows(&conn), 3);
}

#[test]
fn padding_the_quantity_does_not_replace_the_statement_or_invalidate_journals() {
    let ledger = "Operation Date,Currency Ticker,Operation Type,Operation Amount,Operation Fees,Operation Hash\n2025-01-01T10:00:00Z,BTC,IN,0.10,0,";
    for (reader, first) in [
        (Format::LedgerLive, format!("{ledger}\n")),
        (Format::LedgerLive, format!("{ledger}receipt\n")),
        (Format::Csv, csv(&["2025-01-01,receipt,in,BTC,0.10,0,"])),
        (Format::BinanceHistory, "User_ID,UTC_Time,Account,Operation,Coin,Change,Remark\n99,2025-01-01 10:00:00,Spot,Deposit,BTC,0.10,\n".into()),
    ] {
        let conn = fixture();
        if reader == Format::BinanceHistory {
            provider_source(&conn, reader);
        }
        let load = |content: &str| import_into(&conn, content, reader, "Source").unwrap();
        let evidence = || conn.query_row("SELECT fingerprint, raw_json FROM transactions", [], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        }).unwrap();
        assert_eq!(int(&load(&first), "imported"), 1);
        let before = evidence();
        let repeat = load(&first.replace("0.10,", "0.10000,"));
        assert_eq!(int(&repeat, "unchanged"), 1, "{reader:?}: {repeat:?}");
        assert_eq!(dumped(&repeat, "journal_invalidated"), "false");
        assert_eq!(rows(&conn), 1);
        assert_eq!(evidence(), before);
    }
}

#[test]
fn an_extra_column_and_decimal_padding_keep_the_same_referenced_payment() {
    // Changing only the spelling of the amount must not turn a new,
    // unrelated column into a reason to rewrite old evidence.
    let first = "date,txid,amount,fee\n2025-01-01T10:00:00Z,a,0.10,0\n";
    let next = "date,txid,amount,fee,Extra\n2025-01-01T11:00:00+01:00,a,0.1000,0.00,note\n";
    for (a, b) in [(first, next), (next, first)] {
        let conn = fixture();
        run(&conn, a, None).unwrap();
        let repeat = run(&conn, b, None).unwrap();
        assert_eq!(int(&repeat, "unchanged"), 1, "{repeat:?}");
        assert_eq!(dumped(&repeat, "journal_invalidated"), "false");
        let confirmed = b
            .replace("date,", "confirmed_at,date,")
            .replace("\n2025", "\n2025-01-02T03:04:05Z,2025");
        let enriched = run(&conn, &confirmed, None).unwrap();
        assert_eq!(int(&enriched, "updated"), 1);
        assert_eq!(
            scalar(
                &conn,
                "SELECT count(*) FROM transactions WHERE confirmed_at IS NOT NULL"
            ),
            1
        );
        assert_eq!(rows(&conn), 1);
    }
}

#[test]
fn an_unchanged_quoted_price_is_not_an_update_but_a_new_quote_still_is() {
    let conn = fixture();
    conn.execute("UPDATE profiles SET fiat_currency='EUR' WHERE id='p'", [])
        .unwrap();
    let first = "date,txid,amount,fiat_currency,fiat_value,pricing_source_kind\n2025-01-01,a,0.10,EUR,50.00,exchange_execution\n";
    assert_eq!(int(&run(&conn, first, None).unwrap(), "imported"), 1);
    let version = || {
        scalar(
            &conn,
            "SELECT journal_input_version FROM profiles WHERE id='p'",
        )
    };
    let before = version();
    for again in [first.to_owned(), first.replace("0.10,", "0.10000,")] {
        let repeated = run(&conn, &again, None).unwrap();
        assert_eq!(int(&repeated, "unchanged"), 1, "{repeated:?}");
        assert_eq!(dumped(&repeated, "journal_invalidated"), "false");
        assert_eq!(version(), before);
    }
    let corrected = run(&conn, &first.replace("50.00", "52.00"), None).unwrap();
    assert_eq!(int(&corrected, "updated"), 1);
    assert_eq!(
        scalar(
            &conn,
            "SELECT CAST(fiat_value_exact AS INTEGER) FROM transactions"
        ),
        52
    );
    assert!(version() > before);
    assert_eq!(rows(&conn), 1);
}

#[test]
fn a_later_quote_checks_and_normalizes_the_total_before_updating_a_payment() {
    // The unit rate fits in both cases. Multiplication puts the total
    // above the supported range, or below its smallest nonzero value.
    for (quantity, rate) in [("10", "1e18"), ("1e-11", "0.001")] {
        let conn = fixture();
        let load = |rows: Json| import_kind(&conn, &rows.to_string(), Format::Json);
        let mut existing = json!({"date":"2025-01-01","txid":"old","amount":quantity});
        load(json!([existing])).unwrap();
        existing["fiat_rate"] = json!(rate);
        let later = json!([{"date":"2025-01-02","txid":"new","amount":1}, existing]);
        let error = load(later).unwrap_err();
        assert_eq!(error.code, "validation");
        assert!(error.message.contains("fiat_value"));
        assert_eq!(rows(&conn), 1);
        assert_eq!(
            scalar(&conn, "SELECT count(*) FROM transactions WHERE fiat_rate_exact IS NOT NULL OR fiat_value_exact IS NOT NULL"),
            0
        );
        // A genuine zero, unlike an underflow, is a valid quote. Both
        // exact fields use the same zero regardless of the amount's scale.
        existing["fiat_rate"] = json!("0.00");
        assert_eq!(int(&load(json!([existing])).unwrap(), "updated"), 1);
        assert_eq!(
            scalar(&conn, "SELECT count(*) FROM transactions WHERE fiat_rate_exact='0' AND fiat_value_exact='0'"),
            1
        );
    }
}

#[test]
fn overlapping_idless_exports_keep_the_largest_actual_count_across_decimal_spellings() {
    let conn = fixture();
    let first = csv(&[
        "2025-01-01,,in,BTC,0.10,0.0,",
        "2025-01-01,,in,BTC,0.1000,0,",
        "2025-01-02,,out,BTC,0.03,0.0001000,",
    ]);
    assert_eq!(int(&run(&conn, &first, None).unwrap(), "imported"), 3);
    let next = csv(&[
        "2025-01-03,,in,BTC,0.03,0,",
        "2025-01-02,,out,BTC,0.030000,0.0001,",
        "2025-01-01,,in,BTC,0.1,0,",
        "2025-01-01,,in,BTC,0.1,0,",
        "2025-01-01,,in,BTC,0.1,0,",
    ]);
    let result = run(&conn, &next, None).unwrap();
    assert_eq!((int(&result, "imported"), int(&result, "skipped")), (2, 3));
    for again in [first, next, csv(&["2025-01-01,,in,BTC,0.10000000,0,"])] {
        assert_eq!(int(&run(&conn, &again, None).unwrap(), "imported"), 0);
    }
    assert_eq!(rows(&conn), 5);
    assert_eq!(
        scalar(&conn, "SELECT sum(fee) FROM transactions"),
        10_000_000
    );
}

#[test]
fn a_new_export_can_switch_between_fixed_and_scientific_notation() {
    let conn = fixture();
    let statement = |quantity: &str, fee: &str| {
        format!("date,direction,amount,fee,description\n2025-01-01,out,{quantity},{fee},0012\n")
    };
    let a = statement("0.00000010", "0.000000001");
    run(&conn, &a, None).unwrap();
    for b in [
        statement("1e-7", "1.0E-9"),
        statement("000.0000001000000", "0.00000000100"),
    ] {
        let again = run(&conn, &b, None).unwrap();
        assert_eq!(int(&again, "unchanged"), 1);
        assert!(run(&conn, &b.replace(",0012", ",12"), None).is_err());
    }
    assert_eq!(rows(&conn), 1);
}

#[test]
fn a_reformatted_subset_matches_its_own_payment_and_price_even_when_the_ordinal_changes() {
    for amount in ["0.1000", "0.10"] {
        let conn = fixture();
        conn.execute("UPDATE profiles SET fiat_currency='EUR' WHERE id='p'", [])
            .unwrap();
        let head = "date,direction,asset,amount,fee,fiat_currency,fiat_value,description";
        let a = "2025-01-01,in,BTC,0.10,0,EUR,100,A";
        let b = "2025-01-01,in,BTC,0.10,0,EUR,200,B";
        run(&conn, &format!("{head}\n{a}\n{b}\n"), None).unwrap();
        // Force creation order and occurrence number to point at A.
        conn.execute("UPDATE transactions SET created_at=description", [])
            .unwrap();
        let subset = format!("{head}\n2025-01-01,in,BTC,{amount},0,EUR,200,B\n");
        let with_note = format!("{head},ExportNote\n2025-01-01,in,BTC,{amount},0,EUR,200,B,new\n");
        for export in [&subset, &with_note, &subset] {
            assert_eq!(int(&run(&conn, export, None).unwrap(), "imported"), 0);
        }
        assert_eq!(
            scalar(
                &conn,
                "SELECT CAST(sum(fiat_value_exact) AS INTEGER) FROM transactions"
            ),
            300
        );
        assert_eq!(scalar(&conn,"SELECT count(*) FROM transactions WHERE description='A' AND CAST(fiat_value_exact AS INTEGER)=100"),1);
    }
    let conn = fixture();
    let payment = |hash: char, qty: &str| {
        format!(
            "date,amount,payment_hash\n2025-01-01,{qty},{}\n",
            hash.to_string().repeat(64)
        )
    };
    run(&conn, &payment('a', "0.10"), None).unwrap();
    assert_eq!(
        int(&run(&conn, &payment('b', "0.1"), None).unwrap(), "imported"),
        1
    );
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(DISTINCT payment_hash) FROM transactions"
        ),
        2
    );
}

#[test]
fn a_new_payment_cannot_reuse_an_old_payments_ordinal_or_take_its_price() {
    let payment = |hash: char| {
        format!(
            "2025-01-01T10:00:00Z,0.10,{}\n",
            hash.to_string().repeat(64)
        )
    };
    let head = "date,amount,payment_hash";
    let (a, b) = (payment('a'), payment('b'));
    for more in [b.clone(), format!("{b}{a}"), format!("{a}{b}")] {
        let conn = fixture();
        run(&conn, &format!("{head}\n{a}"), None).unwrap();
        let other = run(&conn, &format!("{head}\n{more}"), None).unwrap();
        assert_eq!(int(&other, "imported"), 1, "{more}");
        for again in [format!("{a}{b}"), format!("{b}{a}"), a.clone(), b.clone()] {
            assert_eq!(
                int(
                    &run(&conn, &format!("{head}\n{again}"), None).unwrap(),
                    "imported"
                ),
                0
            );
        }
        assert_eq!(rows(&conn), 2);
        assert_eq!(
            scalar(
                &conn,
                "SELECT count(DISTINCT payment_hash) FROM transactions"
            ),
            2
        );
    }
    let conn = fixture();
    conn.execute("UPDATE profiles SET fiat_currency='EUR' WHERE id='p'", [])
        .unwrap();
    let head = "date,amount,fiat_currency,fiat_value,description";
    let a = "2025-01-01,0.10,EUR,100,A";
    let b = "2025-01-01,0.10,EUR,200,B";
    run(&conn, &format!("{head}\n{a}\n"), None).unwrap();
    let expanded = format!("{head}\n{b}\n{a}\n");
    assert_eq!(int(&run(&conn, &expanded, None).unwrap(), "imported"), 1);
    assert_eq!(int(&run(&conn, &expanded, None).unwrap(), "imported"), 0);
    assert_eq!(
        scalar(
            &conn,
            "SELECT CAST(sum(fiat_value_exact) AS INTEGER) FROM transactions"
        ),
        300
    );
}

#[test]
fn a_rounded_bitcoin_value_cannot_prove_that_another_payment_is_a_repeat() {
    for raw in ["{}", r#""{""amount"":""0.1""}""#] {
        let conn = fixture();
        let first = format!("date,amount,raw_json\n2025-01-01,0.1000000000001,{raw}\n");
        run(&conn, &first, None).unwrap();
        // Only the original fingerprint can identify this precise input.
        // Its rounded msat and user-supplied raw data cannot do so.
        let again = run(&conn, &first, None).unwrap();
        assert_eq!((int(&again, "imported"), int(&again, "unchanged")), (0, 1));
        let distinct = first.replace("000001,", "000002,");
        assert_eq!(int(&run(&conn, &distinct, None).unwrap(), "imported"), 1);
        let exact = first.replace("0.1000000000001", "0.1");
        assert_eq!(
            int(&run(&conn, &exact, None).unwrap(), "imported"),
            1,
            "{raw}"
        );
        assert_eq!(rows(&conn), 3);
    }
}

#[test]
fn a_reordered_price_enrichment_without_a_hash_requires_one_matching_purchase() {
    for amount in ["0.10", "0.1000"] {
        for outpoint in [false, true] {
            let conn = fixture();
            conn.execute("UPDATE profiles SET fiat_currency='EUR' WHERE id='p'", [])
                .unwrap();
            let header="date,amount,description,swap_refund_funding_txid,swap_refund_funding_vout,fiat_currency,fiat_value";
            let payment = |name: &str, qty: &str, value: &str| {
                let key = if outpoint {
                    format!("{},0", name.to_lowercase().repeat(64))
                } else {
                    ",".into()
                };
                format!("2025-01-01,{qty},{name},{key},{value}\n")
            };
            let first = format!(
                "{header}\n{}{}",
                payment("A", "0.10", "EUR,100"),
                payment("B", "0.10", ",")
            );
            run(&conn, &first, None).unwrap();
            let later = format!("{header}\n{}", payment("B", amount, "EUR,200"));
            for _ in 0..2 {
                let result = run(&conn, &later, None).unwrap();
                assert_eq!(int(&result, "imported"), 0);
                assert_eq!(scalar(&conn,"SELECT count(*) FROM transactions WHERE description='A' AND CAST(fiat_value_exact AS INTEGER)=100"),1);
                assert_eq!(scalar(&conn,"SELECT count(*) FROM transactions WHERE description='B' AND CAST(fiat_value_exact AS INTEGER)=200"),1);
            }
            assert_eq!(rows(&conn), 2);
        }
    }
    let conn = fixture();
    conn.execute("UPDATE profiles SET fiat_currency='EUR' WHERE id='p'", [])
        .unwrap();
    let header = "date,amount,fiat_currency,fiat_value";
    run(
        &conn,
        &format!("{header}\n2025-01-01,0.10,,\n2025-01-01,0.10,,\n"),
        None,
    )
    .unwrap();
    assert!(run(&conn, &format!("{header}\n2025-01-01,0.10,EUR,200\n"), None).is_err());
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE fiat_value_exact IS NOT NULL"
        ),
        0
    );
}

#[test]
fn a_new_column_does_not_hide_the_stated_price_of_one_of_two_equal_payments() {
    let conn = fixture();
    conn.execute("UPDATE profiles SET fiat_currency='EUR' WHERE id='p'", [])
        .unwrap();
    let header = "date,amount,fiat_currency,fiat_value";
    let first = format!("{header}\n2025-01-01,0.10,EUR,100\n2025-01-01,0.10,EUR,200\n");
    run(&conn, &first, None).unwrap();
    let latest = format!("{header},ExportNote\n2025-01-01,0.1000,EUR,200.00,fresh\n");
    let again = run(&conn, &latest, None).unwrap();
    assert_eq!(int(&again, "imported"), 0);
    assert_eq!(rows(&conn), 2);
    assert_eq!(
        scalar(
            &conn,
            "SELECT CAST(sum(fiat_value_exact) AS INTEGER) FROM transactions"
        ),
        300
    );
    // A conflicting price cannot select a row to update by position.
    let conflict = latest.replace("200.00", "201.00");
    assert!(run(&conn, &conflict, None).is_err());
    assert_eq!(
        scalar(
            &conn,
            "SELECT CAST(sum(fiat_value_exact) AS INTEGER) FROM transactions"
        ),
        300
    );
}

#[test]
fn generic_and_river_exports_keep_their_own_amount_and_time_columns_on_a_repeat() {
    for (reader, csv) in [
        (Format::Ledger, "Timestamp,Type,Buy Amount,Buy Asset,Sell Amount,Sell Asset,Fee,Fee Asset\n2025-01-01T10:00:00Z,Deposit,0.10,BTC,,,0.00,BTC\n"),
        (Format::River, "Date,Sent Amount,Sent Currency,Received Amount,Received Currency,Bitcoin Price Amount,Bitcoin Price Currency\n2025-01-01T10:00:00Z,,,0.10,BTC,21000.0,EUR\n"),
    ] {
        let conn = fixture();
        conn.execute("UPDATE profiles SET fiat_currency='EUR' WHERE id='p'", []).unwrap();
        let load = |content: &str| import_kind(&conn, content, reader).unwrap();
        assert_eq!(int(&load(csv), "imported"), 1);
        let later = csv.replace("10:00:00Z", "11:00:00+01:00").replace("0.10,", "0.10000,")
            .replace("0.00,", "0.0000,").replace("21000.0,", "21000.00,");
        assert_eq!(int(&load(&later), "imported"), 0, "{reader:?}");
        assert_eq!(rows(&conn), 1);
    }
}

#[test]
fn a_new_payment_hash_or_description_enriches_one_matching_unreferenced_row() {
    let payment = "a".repeat(64);
    for field in ["payment_hash", "description"] {
        let conn = fixture();
        let before = "date,amount\n2025-01-01,0.10\n";
        let after = format!("date,amount,{field}\n2025-01-01,0.10000,{payment}\n");
        run(&conn, before, None).unwrap();
        let result = run(&conn, &after, None).unwrap();
        assert_eq!(int(&result, "imported"), 0, "{field}");
        assert_eq!(int(&result, "updated"), 1);
        let stored: String = conn
            .query_row(&format!("SELECT {field} FROM transactions"), [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(stored, payment);
        // Returning to the original statement cannot erase the new detail.
        assert_eq!(int(&run(&conn, before, None).unwrap(), "imported"), 0);
        assert_eq!(rows(&conn), 1);
    }
}

#[test]
fn generic_payments_cannot_take_a_conflicting_price_by_position_or_decimal_spelling() {
    for qty in ["0.10", "0.10000"] {
        let conn = fixture();
        conn.execute("UPDATE profiles SET fiat_currency='EUR' WHERE id='p'", [])
            .unwrap();
        let header = "date,amount,description,fiat_currency,fiat_value";
        let a = format!("{header}\n2025-01-01,0.10,first,EUR,100\n");
        run(&conn, &a, None).unwrap();
        let b = format!("{header}\n2025-01-01,{qty},different,EUR,200\n");
        assert!(run(&conn, &b, None).is_err(), "{qty}");
        assert_eq!(rows(&conn), 1);
        assert_eq!(
            scalar(
                &conn,
                "SELECT CAST(fiat_value_exact AS INTEGER) FROM transactions"
            ),
            100
        );
    }
}

#[test]
fn a_local_description_does_not_make_a_reformatted_source_row_new() {
    let conn = fixture();
    let first = "date,amount,description\n2025-01-01,0.10,original\n";
    run(&conn, first, None).unwrap();
    conn.execute("UPDATE transactions SET description='mine'", [])
        .unwrap();
    let result = run(&conn, &first.replace("0.10,", "0.1000,"), None).unwrap();
    assert_eq!(int(&result, "imported"), 0);
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE description='mine'"
        ),
        1
    );
    assert_eq!(rows(&conn), 1);
}

#[test]
fn an_original_receipt_can_repeat_after_a_manual_valuation() {
    for (field, price, changed) in [("fiat_value", "100", "150"), ("fiat_rate", "1000", "1500")] {
        let conn = fixture();
        conn.execute("UPDATE profiles SET fiat_currency='EUR' WHERE id='p'", [])
            .unwrap();
        let statement = |quantity, value| {
            format!("date,amount,fiat_currency,{field}\n2025-01-01,{quantity},EUR,{value}\n")
        };
        run(&conn, &statement("0.10", price), None).unwrap();
        conn.execute("UPDATE transactions SET pricing_source_kind='manual_override', fiat_value=150, fiat_value_exact='150', fiat_rate=1500, fiat_rate_exact='1500'", []).unwrap();
        let padded = format!("{price}.00");
        let again = statement("0.1000", &padded);
        let result = run(&conn, &again, None).unwrap();
        assert_eq!(int(&result, "unchanged"), 1);
        assert_eq!(rows(&conn), 1);
        assert_eq!(
            scalar(
                &conn,
                "SELECT CAST(fiat_value_exact AS INTEGER) FROM transactions"
            ),
            150
        );
        // Compare with the receipt even when the altered statement shows
        // today's manual valuation.
        assert!(run(&conn, &statement("0.10", changed), None).is_err());
    }
}

#[test]
fn even_a_matching_hash_cannot_redirect_a_refund_to_another_funding_output() {
    let hash = "a".repeat(64);
    let funding = "b".repeat(64);
    for payment in ["", hash.as_str()] {
        let conn = fixture();
        conn.execute("UPDATE profiles SET fiat_currency='EUR' WHERE id='p'", [])
            .unwrap();
        let header = "date,amount,payment_hash,swap_refund_funding_txid,swap_refund_funding_vout,fiat_currency,fiat_value,raw_json";
        let record = |vout, price| {
            format!("{header}\n2025-01-01,0.10,{payment},{funding},{vout},EUR,{price},{{}}\n")
        };
        run(&conn, &record(0, ""), None).unwrap();
        assert!(run(&conn, &record(1, "100"), None).is_err(), "{payment}");
        assert_eq!(scalar(&conn,"SELECT count(*) FROM transactions WHERE swap_refund_funding_vout=0 AND fiat_value_exact IS NULL"), 1);
    }
}

#[test]
fn adding_a_column_to_identical_payments_still_adds_only_excess_occurrences() {
    for (old, new) in [(1, 2), (2, 1), (2, 2), (2, 3)] {
        let conn = fixture();
        let first = format!("date,amount\n{}", "2025-01-01,0.10\n".repeat(old));
        run(&conn, &first, None).unwrap();
        let later = format!(
            "date,amount,ExportNote\n{}",
            "2025-01-01,0.1000,fresh\n".repeat(new)
        );
        let result = run(&conn, &later, None).unwrap();
        assert_eq!(int(&result, "imported"), new.saturating_sub(old) as i64);
        assert_eq!(int(&run(&conn, &later, None).unwrap(), "imported"), 0);
        assert_eq!(rows(&conn), old.max(new) as i64);
    }
}

#[test]
fn a_missing_column_cannot_choose_between_a_named_payment_and_one_without_a_hash() {
    let conn = fixture();
    conn.execute("UPDATE profiles SET fiat_currency='EUR' WHERE id='p'", [])
        .unwrap();
    let first = format!(
        "date,amount,payment_hash\n2025-01-01,0.10,{}\n2025-01-01,0.10,\n",
        "a".repeat(64)
    );
    run(&conn, &first, None).unwrap();
    let next = "date,amount,fiat_currency,fiat_value\n2025-01-01,0.10,EUR,200\n";
    assert!(run(&conn, next, None).is_err());
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE fiat_value_exact IS NOT NULL"
        ),
        0
    );
}

#[test]
fn a_change_of_fee_convention_cannot_double_book_the_same_hash() {
    let conn = fixture();
    let first = format!("date,direction,amount,fee,amount_includes_fee,payment_hash\n2025-01-01,out,0.10,0.01,false,{}\n", "a".repeat(64));
    run(&conn, &first, None).unwrap();
    let next = first
        .replace(",false,", ",true,")
        .replace("0.10,", "0.1000,");
    if let Ok(result) = run(&conn, &next, None) {
        assert_eq!(int(&result, "imported"), 0);
        assert!(dumped(&result, "corrections_ignored").contains("amount_includes_fee"));
    }
    assert_eq!(rows(&conn), 1);
    assert_eq!(
        scalar(&conn, "SELECT amount_includes_fee FROM transactions"),
        0
    );
}

#[test]
fn an_exact_json_quantity_can_move_between_a_number_and_text() {
    for (a, b) in [("0.1", "\"0.1000\""), ("\"0.1000\"", "0.1")] {
        let conn = fixture();
        let load = |content: String| import_kind(&conn, &content, Format::Json).unwrap();
        let first = format!(r#"[{{"date":"2025-01-01","amount":{a}}}]"#);
        let later = format!(
            r#"[{{"date":"2025-01-01","amount":{b}}},{{"date":"2025-01-02","amount":"0.2"}}]"#
        );
        assert_eq!(int(&load(first), "imported"), 1);
        assert_eq!(int(&load(later), "imported"), 1);
        assert_eq!(rows(&conn), 2);
    }
}

#[test]
fn missing_earlier_occurrences_do_not_make_a_later_payment_new_again() {
    let a = "a".repeat(64);
    let b = "b".repeat(64);
    for (two_conventions, name, data) in [
        (false, "", ""),
        (true, "", ""),
        (false, ",raw_json", ",{}"),
        (true, ",raw_json", ",{}"),
    ] {
        let conn = fixture();
        let header = format!("date,direction,amount,fee,amount_includes_fee,payment_hash{name}");
        let first = format!("2025-01-01,out,0.10,0.01,true,{a}{data}\n");
        let later = format!("2025-01-01,out,0.10,0.01,{},{b}{data}\n", !two_conventions);
        if two_conventions {
            run(&conn, &format!("{header}\n{first}{later}"), None).unwrap();
        } else {
            let original = run(&conn, &format!("{header}\n{first}"), None).unwrap();
            let batch = kassiber_envelope::py_str(
                kassiber_envelope::get(&original, "import_batch_id").unwrap(),
            );
            run(&conn, &format!("{header}\n{later}"), None).unwrap();
            conn.execute("DELETE FROM transactions WHERE id IN (SELECT transaction_id FROM import_batch_transactions WHERE batch_id=?)", [&batch]).unwrap();
            conn.execute("DELETE FROM import_batches WHERE id=?", [&batch])
                .unwrap();
        }
        let again = run(&conn, &format!("{header}\n{later}"), None).unwrap();
        assert_eq!(int(&again, "imported"), 0);
        assert_eq!(
            scalar(
                &conn,
                "SELECT count(*) FROM transactions WHERE substr(payment_hash,1,1)='b'"
            ),
            1
        );
    }
}

#[test]
fn an_overlapping_statement_keeps_its_second_payment_after_rollback_of_the_first() {
    for (quantity, column, raw) in [
        ("0.10", "", ""),
        ("0.1000", ",raw_json", ",{}"),
        ("0.100000000000000000", ",raw_json", ",{}"),
    ] {
        let conn = fixture();
        let header = format!("date,amount,payment_hash{column}");
        let a = format!("2025-01-01,{quantity},{}{raw}\n", "a".repeat(64));
        let b = format!("2025-01-01,{quantity},{}{raw}\n", "b".repeat(64));
        let first = run(&conn, &format!("{header}\n{a}"), None).unwrap();
        let batch =
            kassiber_envelope::py_str(kassiber_envelope::get(&first, "import_batch_id").unwrap());
        let both = run(&conn, &format!("{header}\n{a}{b}"), None).unwrap();
        assert_eq!((int(&both, "imported"), int(&both, "skipped")), (1, 1));
        conn.execute("DELETE FROM transactions WHERE id IN (SELECT transaction_id FROM import_batch_transactions WHERE batch_id=?)", [&batch]).unwrap();
        conn.execute("DELETE FROM import_batches WHERE id=?", [&batch])
            .unwrap();
        let later = format!("{header}\n{}", b.replace(quantity, "0.1"));
        assert_eq!(
            int(&run(&conn, &later, None).unwrap(), "imported"),
            0,
            "{quantity}"
        );
        assert_eq!(rows(&conn), 1);
    }
}

#[test]
fn separate_raw_data_cannot_assign_a_confirmation_or_privacy_boundary_by_ordinal() {
    for (column, value) in [
        ("confirmed_at", "2025-01-02T03:04:05Z"),
        ("privacy_boundary", "payjoin"),
    ] {
        let conn = fixture();
        let first = "date,amount,raw_json\n2025-01-01,0.10,{}\n2025-01-01,0.10,{}\n";
        run(&conn, first, None).unwrap();
        let next = format!("date,amount,raw_json,{column}\n2025-01-01,0.10,{{}},{value}\n");
        assert!(run(&conn, &next, None).is_err(), "{column}");
        assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions WHERE confirmed_at IS NOT NULL OR privacy_boundary IS NOT NULL"), 0);
    }
}

#[test]
fn a_growing_ledger_export_can_reformat_the_previous_accounts_timestamp() {
    let conn = fixture();
    let head="Operation Date,Currency Ticker,Operation Type,Operation Amount,Operation Fees,Operation Hash,Account Name";
    let a = "2025-01-01T10:00:00Z,BTC,IN,0.10,0,,A\n";
    let b = a.replace(",,A", ",,B");
    let other = a.replace("10:00:00Z", "11:00:00+01:00");
    let load = |rows: &str| {
        import_into(
            &conn,
            &format!("{head}\n{rows}"),
            Format::LedgerLive,
            "Source",
        )
    };
    load(a).unwrap();
    assert_eq!(int(&load(&format!("{b}{other}")).unwrap(), "imported"), 1);
    for export in [
        format!("{b}{a}"),
        format!("{a}{b}"),
        format!("{other}{b}"),
        b,
    ] {
        assert_eq!(int(&load(&export).unwrap(), "imported"), 0);
    }
    assert_eq!(rows(&conn), 2);
}

#[test]
fn matching_hashes_enrich_the_right_payment_across_price_and_format_changes() {
    for with_other in [true, false] {
        let conn = fixture();
        conn.execute("UPDATE profiles SET fiat_currency='EUR' WHERE id='p'", [])
            .unwrap();
        let head = "date,amount,payment_hash,fiat_currency,fiat_value";
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        let first = if with_other {
            format!("2025-01-01T10:00:00Z,0.10,{a},,\n")
        } else {
            String::new()
        };
        run(
            &conn,
            &format!("{head}\n{first}2025-01-01T10:00:00Z,0.10,{b},,\n"),
            None,
        )
        .unwrap();
        for qty in ["0.1000", "0.10"] {
            let result = run(
                &conn,
                &format!("{head}\n2025-01-01T10:00:00Z,{qty},{b},EUR,200\n"),
                None,
            )
            .unwrap();
            assert_eq!(int(&result, "imported"), 0, "{with_other} {qty}");
            assert_eq!(scalar(&conn,"SELECT count(*) FROM transactions WHERE substr(payment_hash,1,1)='b' AND CAST(fiat_value_exact AS INTEGER)=200"),1);
            assert_eq!(scalar(&conn,"SELECT count(*) FROM transactions WHERE substr(payment_hash,1,1)='a' AND fiat_value_exact IS NOT NULL"),0);
        }
    }
}

#[test]
fn a_new_ledger_line_cannot_be_absorbed_by_the_earlier_accounts_synthetic_id() {
    let conn = fixture();
    let head="Operation Date,Currency Ticker,Operation Type,Operation Amount,Operation Fees,Operation Hash,Account Name";
    let row = "2025-01-01T10:00:00Z,BTC,IN,0.10,0,,";
    let load = |rows: &str| {
        import_into(
            &conn,
            &format!("{head}\n{rows}"),
            Format::LedgerLive,
            "Source",
        )
    };
    load(&format!("{row}A\n")).unwrap();
    let b = format!("{row}B\n");
    assert!(load(&b).is_err());
    let both = format!("{row}B\n{row}A\n");
    assert_eq!(int(&load(&both).unwrap(), "imported"), 1);
    for repeat in [both, b, format!("{row}A\n{row}B\n")] {
        assert_eq!(int(&load(&repeat).unwrap(), "imported"), 0);
    }
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(DISTINCT description) FROM transactions"
        ),
        2
    );
    assert_eq!(rows(&conn), 2);
}

#[test]
fn hashless_ledger_entries_keep_their_distinct_subseconds_and_date_precision() {
    let conn = fixture();
    let load = |when: &str| {
        import_into(&conn,&format!("Operation Date,Currency Ticker,Operation Type,Operation Amount,Operation Fees,Operation Hash\n{when},BTC,IN,0.10,0,\n"),Format::LedgerLive,"Source")
    };
    load("2025-01-01T00:00:00.100Z").unwrap();
    assert_eq!(
        int(&load("2025-01-01T01:00:00.100+01:00").unwrap(), "imported"),
        0
    );
    for when in [
        "2025-01-01T00:00:00.900Z",
        "2025-01-01",
        "2025-01-01T00:00:00.1000001Z",
    ] {
        assert_eq!(load(when).unwrap_err().code, "import_changed_rows");
    }
    assert_eq!(rows(&conn), 1);
}

#[test]
fn own_raw_metadata_does_not_make_an_idless_payment_new_when_only_decimal_padding_changes() {
    let conn = fixture();
    let first = "date,direction,asset,amount,fee,raw_json\n2025-01-01,in,BTC,0.10,0,{}\n";
    run(&conn, first, None).unwrap();
    let again = run(&conn, &first.replace("0.10,", "0.1000,"), None).unwrap();
    assert_eq!(int(&again, "imported"), 0);
    assert_eq!(rows(&conn), 1);
}

#[test]
fn an_id_column_that_appears_or_disappears_waits_for_the_users_choice() {
    for (before, after) in [("", "tx-"), ("tx-", "")] {
        let conn = fixture();
        let id = |prefix: &str, n: &str| {
            if prefix.is_empty() {
                String::new()
            } else {
                format!("{prefix}{n}")
            }
        };
        let file = |prefix: &str, extra: bool| {
            let mut lines = vec![
                format!("2025-01-01,{},in,BTC,0.1,0,", id(prefix, "1")),
                format!("2025-01-02,{},out,BTC,0.05,0.0001,", id(prefix, "2")),
            ];
            if extra {
                lines.push(format!("2025-01-03,{},in,BTC,0.2,0,", id(prefix, "3")));
            }
            csv(&lines.iter().map(String::as_str).collect::<Vec<_>>())
        };
        run(&conn, &file(before, false), None).unwrap();
        let newer = file(after, true);
        let error = run(&conn, &newer, None).unwrap_err();
        assert_eq!(error.code, "import_changed_rows");
        assert_eq!(
            error.message,
            "This export identifies 2 rows differently from the earlier import (same date, direction, asset, amount and fee as a stored row under another id)"
        );
        assert!(error
            .hint
            .as_deref()
            .unwrap()
            .contains("--changed-rows skip"));
        assert!(error.hint.as_deref().unwrap().contains("imports rollback"));
        assert_eq!(
            (detail(&error, "reidentified"), detail(&error, "corrected")),
            (2, 0)
        );
        // Nothing was written.
        assert_eq!(rows(&conn), 2);
        assert_eq!(scalar(&conn, "SELECT count(*) FROM import_batches"), 1);
        // Skip: the stored rows stay, only the new one is imported.
        let skipped = run(&conn, &newer, Some(ChangedRows::Skip)).unwrap();
        assert_eq!(
            (int(&skipped, "imported"), int(&skipped, "skipped")),
            (1, 2)
        );
        assert_eq!(
            dumped(&skipped, "changed_rows"),
            r#"{"action": "skip", "corrected": 0, "reidentified": 2}"#
        );
        assert_eq!(rows(&conn), 3);
        // The answer is remembered: the same export again asks nothing.
        assert_eq!(int(&run(&conn, &newer, None).unwrap(), "imported"), 0);
        // Import: they are separate transactions.
        let imported = run(&conn, &newer, Some(ChangedRows::Import)).unwrap();
        assert_eq!(int(&imported, "imported"), 2);
        assert_eq!(rows(&conn), 5);
    }
}

#[test]
fn a_reformatted_instant_matches_the_same_synthetic_row_but_a_real_change_still_asks() {
    let conn = fixture();
    let file = |date: &str| {
        format!("Order ID,Type,Date,Amount EUR,Amount Crypto,Crypto,Rate EUR,Mining Fee Crypto,Total Fee EUR,Transaction\n,buy,{date},100,0.002,BTC,,0,0,\n")
    };
    let coinfinity = |content: &str, choice| {
        let path = std::env::temp_dir().join(format!(
            "kassiber-reimport-{}-{:?}.csv",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::write(&path, content).unwrap();
        provider_source(&conn, Format::Coinfinity);
        let result = execute(
            &conn,
            Request {
                profile_id: "p".into(),
                wallet: "Source".into(),
                file: path.to_str().unwrap().into(),
                format: Format::Coinfinity,
                mode: Some("full".into()),
                companion: None,
                timezone: None,
                changed_rows: choice,
                amount_includes_fee: None,
            },
            None,
        );
        std::fs::remove_file(path).unwrap();
        result
    };
    conn.execute("UPDATE profiles SET fiat_currency='EUR' WHERE id='p'", [])
        .unwrap();
    assert_eq!(
        int(
            &coinfinity(&file("2025-01-02T01:00:00+01:00"), None).unwrap(),
            "imported"
        ),
        1
    );
    // The entire broker row agrees, only the date was formatted differently.
    let repeat = coinfinity(&file("2025-01-02T00:00:00Z"), None).unwrap();
    assert_eq!(int(&repeat, "imported"), 0);
    // A source which only supplied the day is weaker evidence. A midnight
    // instant must not be inferred from it, even where occurred_at agrees.
    let date_only = coinfinity(&file("2025-01-02"), None).unwrap_err();
    assert_eq!(date_only.code, "import_changed_rows");
    let different = file("2025-01-02T00:00:00Z").replace(",100,", ",125,");
    let error = coinfinity(&different, None).unwrap_err();
    assert_eq!(
        (error.code.as_str(), detail(&error, "reidentified")),
        ("import_changed_rows", 1)
    );
    let skipped = coinfinity(&different, Some(ChangedRows::Skip)).unwrap();
    assert_eq!(int(&skipped, "imported"), 0);
    assert_eq!(rows(&conn), 1);
}

#[test]
fn a_provider_correction_under_the_same_id_is_never_a_second_row_silently() {
    let conn = fixture();
    run(
        &conn,
        &csv(&[
            "2025-01-01,a,in,BTC,0.1,0,",
            "2025-01-02,b,out,BTC,0.05,0.0001,",
        ]),
        None,
    )
    .unwrap();
    let corrected = csv(&[
        "2025-01-01,a,in,BTC,0.11,0,",
        "2025-01-02,b,out,BTC,0.05,0.0002,",
        "2025-01-03,c,in,BTC,0.2,0,",
    ]);
    let error = run(&conn, &corrected, None).unwrap_err();
    assert_eq!(
        error.message,
        "2 rows have the id of a stored row with another amount or fee; first 'a': amount 0.1 in the book, 0.11 in the file"
    );
    assert_eq!(
        (detail(&error, "reidentified"), detail(&error, "corrected")),
        (0, 2)
    );
    assert_eq!(rows(&conn), 2);
    // Skip keeps the stored values, imports the rest and names what it kept.
    let skipped = run(&conn, &corrected, Some(ChangedRows::Skip)).unwrap();
    assert_eq!(int(&skipped, "imported"), 1);
    let ignored = dumped(&skipped, "corrections_ignored");
    assert!(
        ignored
            .contains(r#""external_id": "a", "field": "amount", "file": "0.11", "stored": "0.1""#),
        "{ignored}"
    );
    assert!(
        ignored.contains(
            r#""external_id": "b", "field": "fee", "file": "0.0002", "stored": "0.0001""#
        ),
        "{ignored}"
    );
    assert_eq!(
        scalar(
            &conn,
            "SELECT amount FROM transactions WHERE external_id='a'"
        ),
        10_000_000_000
    );
    // Import keeps both under the id (a second row the user asked for).
    let imported = run(&conn, &corrected, Some(ChangedRows::Import)).unwrap();
    assert_eq!(int(&imported, "imported"), 2);
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE external_id='a'"
        ),
        2
    );
}

#[test]
fn a_new_row_under_an_id_whose_stored_rows_all_match_is_imported() {
    // Two payments of one transaction: the stored one matches, the second is new.
    let conn = fixture();
    run(&conn, &csv(&["2025-01-01,tx,in,BTC,0.1,0,"]), None).unwrap();
    let result = run(
        &conn,
        &csv(&["2025-01-01,tx,in,BTC,0.1,0,", "2025-01-01,tx,in,BTC,0.2,0,"]),
        None,
    )
    .unwrap();
    assert_eq!(int(&result, "imported"), 1);
    // Within one file, no row counts as a correction of another.
    let conn = fixture();
    let result = run(
        &conn,
        &csv(&["2025-01-01,tx,in,BTC,0.1,0,", "2025-01-01,tx,in,BTC,0.2,0,"]),
        None,
    )
    .unwrap();
    assert_eq!(int(&result, "imported"), 2);
}

#[test]
fn values_the_stored_row_keeps_are_reported() {
    let conn = fixture();
    run(&conn, &csv(&["2025-01-01,a,in,BTC,0.1,0,income"]), None).unwrap();
    // A later export moves the date and relabels the row under the same id.
    let result = run(&conn, &csv(&["2025-01-02,a,in,BTC,0.1,0,interest"]), None).unwrap();
    assert_eq!(int(&result, "imported"), 0);
    let ignored = dumped(&result, "corrections_ignored");
    assert!(ignored.contains(r#""field": "occurred_at", "file": "2025-01-02T00:00:00Z", "stored": "2025-01-01T00:00:00Z""#), "{ignored}");
    assert!(
        ignored.contains(r#""field": "kind", "file": "interest", "stored": "income""#),
        "{ignored}"
    );
    // An exchange price relaxes the fee match: the stored fee stays, said so.
    let priced = |fee: &str| {
        format!("date,txid,direction,asset,amount,fee,fiat_value,pricing_source_kind\n2025-02-01,p,in,BTC,0.1,{fee},100,exchange_execution\n")
    };
    run(&conn, &priced("0"), None).unwrap();
    let result = run(&conn, &priced("0.0001"), None).unwrap();
    assert_eq!(int(&result, "imported"), 0);
    assert!(dumped(&result, "corrections_ignored")
        .contains(r#""field": "fee", "file": "0.0001", "stored": "0""#));
}

#[test]
fn identical_idless_rows_stay_separate_and_an_earlier_merged_import_gains_only_the_copies() {
    let conn = fixture();
    let three = csv(&[
        "2025-01-01,,in,BTC,0.1,0,",
        "2025-01-01,,in,BTC,0.1,0,",
        "2025-01-01,,in,BTC,0.1,0,",
    ]);
    // An earlier build stored such a file as one row: the first occurrence
    // keeps that row's identity.
    run(&conn, &csv(&["2025-01-01,,in,BTC,0.1,0,"]), None).unwrap();
    let result = run(&conn, &three, None).unwrap();
    assert_eq!(
        (int(&result, "imported"), int(&result, "unchanged")),
        (2, 1)
    );
    assert_eq!(rows(&conn), 3);
    // Again: nothing new, never a fourth copy.
    assert_eq!(int(&run(&conn, &three, None).unwrap(), "imported"), 0);
    assert_eq!(rows(&conn), 3);
    // Generic JSON and the generic ledger number them the same way.
    let conn = fixture();
    let json = r#"[{"date":"2025-01-01","amount":1},{"date":"2025-01-01","amount":1}]"#;
    assert_eq!(
        int(
            &import_with(&conn, json, Format::Json, "Source", None).unwrap(),
            "imported"
        ),
        2
    );
}

#[test]
fn every_identical_copy_of_a_corrected_row_gets_the_same_answer() {
    let conn = fixture();
    run(&conn, &csv(&["2025-01-01,a,in,BTC,0.1,0,"]), None).unwrap();
    let file = csv(&[
        "2025-01-01,a,in,BTC,0.2,0,",
        "2025-01-01,a,in,BTC,0.2,0,",
        "2025-01-02,c,in,BTC,0.3,0,",
    ]);
    let error = run(&conn, &file, None).unwrap_err();
    assert_eq!(detail(&error, "corrected"), 2);
    let skipped = run(&conn, &file, Some(ChangedRows::Skip)).unwrap();
    assert_eq!(int(&skipped, "imported"), 1);
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE external_id='a'"
        ),
        1
    );
    assert_eq!(
        scalar(
            &conn,
            "SELECT amount FROM transactions WHERE external_id='a'"
        ),
        10_000_000_000
    );
    // The same file again: the remembered answer covers both copies.
    let again = run(&conn, &file, None).unwrap();
    assert_eq!(int(&again, "imported"), 0);
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE external_id='a'"
        ),
        1
    );
}

#[test]
fn a_kept_difference_does_not_ask_again_but_a_new_difference_does() {
    let conn = fixture();
    run(&conn, &csv(&["2025-01-01,a,in,BTC,0.1,0,"]), None).unwrap();
    let corrected = csv(&["2025-01-01,a,in,BTC,0.11,0,"]);
    run(&conn, &corrected, Some(ChangedRows::Skip)).unwrap();
    let config: String = conn
        .query_row(
            "SELECT config_json FROM wallets WHERE id='wallet'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(config.contains("\"changed_rows_kept\""), "{config}");
    // Next import or sync of the same difference: no question, the kept value is named.
    let again = run(&conn, &corrected, None).unwrap();
    assert_eq!(int(&again, "imported"), 0);
    assert!(dumped(&again, "corrections_ignored")
        .contains(r#""field": "amount", "file": "0.11", "stored": "0.1""#));
    assert_eq!(kassiber_envelope::get(&again, "changed_rows"), None);
    // A new difference asks.
    let newer = csv(&["2025-01-01,a,in,BTC,0.12,0,"]);
    assert_eq!(
        detail(&run(&conn, &newer, None).unwrap_err(), "corrected"),
        1
    );
}

/// A remembered `skip` answer is bound to the import run that recorded it:
/// once that run is rolled back (`imports rollback` deletes its rows and the
/// run), the same difference asks again instead of being skipped unseen.
#[test]
fn a_kept_difference_asks_again_once_its_import_run_is_rolled_back() {
    let conn = fixture();
    run(&conn, &csv(&["2025-01-01,a,in,BTC,0.1,0,"]), None).unwrap();
    // The answering import also stores a new row, so it is a run to roll back.
    let corrected = csv(&["2025-01-01,a,in,BTC,0.11,0,", "2025-01-03,c,in,BTC,0.2,0,"]);
    let answered = run(&conn, &corrected, Some(ChangedRows::Skip)).unwrap();
    let batch =
        kassiber_envelope::py_str(kassiber_envelope::get(&answered, "import_batch_id").unwrap());
    let roll_back = |batch: &str| {
        conn.execute("DELETE FROM transactions WHERE id IN (SELECT transaction_id FROM import_batch_transactions WHERE batch_id=?)", [batch]).unwrap();
        conn.execute("DELETE FROM import_batches WHERE id=?", [batch])
            .unwrap();
    };
    roll_back(&batch);
    assert_eq!(rows(&conn), 1);
    let error = run(&conn, &corrected, None).unwrap_err();
    assert_eq!(error.code, "import_changed_rows");
    assert_eq!(detail(&error, "corrected"), 1);
    // A new answer binds the new run and stands while it does.
    let again = run(&conn, &corrected, Some(ChangedRows::Skip)).unwrap();
    assert_eq!(int(&again, "imported"), 1);
    let kept = run(&conn, &corrected, None).unwrap();
    assert_eq!(int(&kept, "imported"), 0);
    let config: String = conn
        .query_row(
            "SELECT config_json FROM wallets WHERE id='wallet'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    // The retired answer is gone; only the one bound to the live run stays.
    let live =
        kassiber_envelope::py_str(kassiber_envelope::get(&again, "import_batch_id").unwrap());
    assert!(
        config.contains(&format!("\"batch\": \"{live}\"")),
        "{config}"
    );
    assert!(!config.contains(&batch), "{config}");
}

/// A corrected swap imported as new rows (`--changed-rows import`) pairs
/// the legs this import stored, never the earlier rows that share their id,
/// direction and asset.
#[test]
fn a_corrected_swap_imported_as_new_rows_pairs_its_new_legs() {
    let conn = fixture();
    let swap = |amount: &str| {
        format!(
            "date,txid,direction,asset,amount,fee,kind,swap_ref\n2025-01-01,s-out,out,BTC,{amount},0,swap,S1\n2025-01-01,s-in,in,LBTC,{amount},0,swap,S1\n"
        )
    };
    let first = run(&conn, &swap("0.1"), None).unwrap();
    assert_eq!(
        kassiber_envelope::get(&first, "swap_pairs"),
        Some(&Py::from(1))
    );
    let corrected = run(&conn, &swap("0.2"), Some(ChangedRows::Import)).unwrap();
    assert_eq!(int(&corrected, "imported"), 2);
    assert_eq!(
        kassiber_envelope::get(&corrected, "swap_pairs"),
        Some(&Py::from(1))
    );
    let scope = kassiber_transfers::Scope {
        workspace_id: "ws",
        profile_id: "p",
    };
    let paired = kassiber_transfers::paired_transaction_ids(&conn, &scope).unwrap();
    let new_legs: Vec<String> = conn
        .prepare("SELECT id FROM transactions WHERE wallet_id='wallet' AND amount=20000000000")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(new_legs.len(), 2);
    for id in new_legs {
        assert!(paired.contains(&id), "{id} unpaired: {paired:?}");
    }
}

#[test]
fn ledger_live_keeps_each_named_account_sharing_an_operation_once() {
    let head = "Operation Date,Currency Ticker,Operation Type,Operation Amount,Operation Fees,Operation Hash,Account Name";
    let a = format!("2025-01-02T10:00:00Z,BTC,IN,0.10,0,{},A\n", "a".repeat(64));
    let b = a.replace(",A", ",B");
    for initial in [false, true] {
        let conn = fixture();
        let load = |rows: &str| {
            import_into(
                &conn,
                &format!("{head}\n{rows}"),
                Format::LedgerLive,
                "Source",
            )
        };
        if initial {
            load(&a).unwrap();
            assert_eq!(scalar(&conn, "SELECT count(*) FROM schema_migration_audits WHERE id='ledger-account-legs-v1'"), 0);
        }
        let both = load(&format!("{b}{a}{a}")).unwrap();
        assert_eq!(int(&both, "imported"), if initial { 1 } else { 2 });
        for next in [
            a.clone(),
            b.clone(),
            format!("{a}{b}").replace(",0.10,", ",0.1000,"),
        ] {
            assert_eq!(int(&load(&next).unwrap(), "imported"), 0);
        }
        assert_eq!(rows(&conn), 2);
        assert_eq!(
            scalar(
                &conn,
                "SELECT count(DISTINCT description) FROM transactions"
            ),
            2
        );
        assert_eq!(
            scalar(
                &conn,
                "SELECT count(DISTINCT external_id) FROM transactions"
            ),
            1
        );
        assert!(load(&a.replace(",A", ",")).is_err());
        assert_eq!(
            scalar(
                &conn,
                "SELECT count(*) FROM schema_migration_audits WHERE id='ledger-account-legs-v1'"
            ),
            1
        );
    }
}

#[test]
fn a_payment_hash_survives_a_time_shift_and_requires_review_for_changed_money() {
    let file = |second: u8, qty: &str, fee: &str, hash: char| {
        format!(
        "date,txid,direction,asset,amount,fee,payment_hash\n2025-01-01T10:00:0{second}Z,,out,BTC,{qty},{fee},{}\n", hash.to_string().repeat(64))
    };
    let conn = fixture();
    run(&conn, &file(0, "0.1", "0", 'a'), None).unwrap();
    let shifted = run(&conn, &file(1, "0.100", "0", 'a'), None).unwrap();
    assert_eq!(int(&shifted, "imported"), 0);
    assert!(dumped(&shifted, "corrections_ignored").contains("occurred_at"));
    assert_eq!(
        int(
            &run(&conn, &file(1, "0.100", "0", 'b'), None).unwrap(),
            "imported"
        ),
        1
    );
    for changed in [file(0, "0.1", "0.00001", 'a'), file(2, "0.11", "0", 'a')] {
        assert_eq!(
            detail(&run(&conn, &changed, None).unwrap_err(), "corrected"),
            1
        );
        run(&conn, &changed, Some(ChangedRows::Skip)).unwrap();
        assert_eq!(int(&run(&conn, &changed, None).unwrap(), "imported"), 0);
    }
    assert_eq!(rows(&conn), 2);
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE occurred_at='2025-01-01T10:00:00Z' AND fee=0"
        ),
        1
    );
}

#[test]
fn a_kept_correction_is_bound_to_the_payment_and_exact_source_price() {
    let conn = fixture();
    conn.execute("UPDATE profiles SET fiat_currency='EUR' WHERE id='p'", [])
        .unwrap();
    let file = |amount: &str, hash: char, price: &str| {
        format!(
        "date,txid,amount,payment_hash,fiat_currency,fiat_value\n2025-01-01,x,{amount},{},EUR,{price}\n", hash.to_string().repeat(64))
    };
    run(&conn, &file("0.10", 'a', "100"), None).unwrap();
    run(&conn, &file("0.11", 'a', "110"), Some(ChangedRows::Skip)).unwrap();
    assert_eq!(
        int(
            &run(&conn, &file("0.110", 'a', "110.00"), None).unwrap(),
            "imported"
        ),
        0
    );
    for changed in [file("0.11", 'a', "165"), file("0.11", 'b', "110")] {
        assert_eq!(
            detail(&run(&conn, &changed, None).unwrap_err(), "corrected"),
            1
        );
    }
    assert_eq!(rows(&conn), 1);
}

#[test]
fn copies_of_a_payment_stay_single_across_generic_formats_and_separate_by_direction() {
    let conn = fixture();
    let hash = "b".repeat(64);
    let head = "date,direction,amount,payment_hash";
    let row = format!("2025-01-01T10:00:00Z,in,0.10,{hash}");
    let duplicate = format!("{head}\n{row}\n{}\n", row.replace("00Z", "01Z"));
    assert_eq!(int(&run(&conn, &duplicate, None).unwrap(), "imported"), 1);
    let json = json!([{"date":"2025-01-01T10:00:02Z","direction":"in","amount":"0.1000","payment_hash":hash}]);
    assert_eq!(
        int(
            &import_kind(&conn, &json.to_string(), Format::Json).unwrap(),
            "imported"
        ),
        0
    );
    run(
        &conn,
        &format!("{head}\n{}\n", row.replace(",in,", ",out,")),
        None,
    )
    .unwrap();
    assert_eq!(rows(&conn), 2);
    let conflicting = format!("{head}\n{row}\n{}\n", row.replace("0.10,", "0.20,"));
    assert!(run(&conn, &conflicting, None).is_err());
    assert_eq!(rows(&conn), 2);
}

#[test]
fn a_remembered_price_correction_cannot_mask_another_revision_in_the_same_file() {
    let conn = fixture();
    conn.execute("UPDATE profiles SET fiat_currency='EUR' WHERE id='p'", [])
        .unwrap();
    let head = "date,txid,amount,fiat_currency,fiat_value";
    let old = "2025-01-01,x,0.10,EUR,100";
    let change = "2025-01-01,x,0.11,EUR,110";
    run(&conn, &format!("{head}\n{old}\n"), None).unwrap();
    run(
        &conn,
        &format!("{head}\n{change}\n"),
        Some(ChangedRows::Skip),
    )
    .unwrap();
    let conflict = format!("{head}\n{change}\n2025-01-01,x,0.11,EUR,165\n");
    assert!(run(&conn, &conflict, None).is_err());
    assert_eq!(rows(&conn), 1);
}
