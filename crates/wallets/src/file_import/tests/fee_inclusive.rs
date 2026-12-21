//! Sends whose export amount is the wallet debit with the fee already in it
//! (Ledger Live's Bitcoin `OUT`, Phoenix's payments out) are stored
//! fee-inclusive, a re-import repairs the copy an earlier run stored with the
//! fee on top, and a file's `amount_includes_fee` is an explicit true/false.
use super::*;

/// The stored row's custody amounts: (principal, fee, wallet movement).
fn booked(conn: &Connection, external: &str) -> (i64, i64, i64) {
    let row: Json = conn
        .query_row(
            "SELECT direction,amount,fee,amount_includes_fee FROM transactions WHERE external_id=?",
            [external],
            |r| {
                Ok(
                    json!({"direction":r.get::<_,String>(0)?,"amount":r.get::<_,i64>(1)?,
                    "fee":r.get::<_,i64>(2)?,"amount_includes_fee":r.get::<_,i64>(3)?}),
                )
            },
        )
        .unwrap();
    let amounts = kassiber_custody::components::review::boundary_amounts(&row).unwrap();
    let int = |key: &str| amounts[key].as_i64().unwrap();
    (
        int("principal_msat"),
        int("fee_msat"),
        int("wallet_movement_msat"),
    )
}

fn flag(conn: &Connection, external: &str) -> i64 {
    conn.query_row(
        "SELECT amount_includes_fee FROM transactions WHERE external_id=?",
        [external],
        |r| r.get(0),
    )
    .unwrap()
}

fn input_version(conn: &Connection) -> i64 {
    scalar(
        conn,
        "SELECT journal_input_version FROM profiles WHERE id='p'",
    )
}

const LEDGER_IN: &str = "2025-01-03T00:00:00Z,BTC,IN,0.00100000,0.00000500,ledger-in,Bitcoin,,,\n";

#[test]
fn ledgerlive_send_amount_includes_its_fee_and_a_receipt_does_not() {
    let conn = fixture();
    import_kind(
        &conn,
        &format!("{LEDGERLIVE_HEADER}{LEDGERLIVE_OUT}{LEDGER_IN}"),
        Format::LedgerLive,
    )
    .unwrap();
    // 0.002 BTC left the wallet, 0.00001 of it the miner fee.
    assert_eq!(flag(&conn, "ledger-out"), 1);
    assert_eq!(
        booked(&conn, "ledger-out"),
        (199_000_000, 1_000_000, 200_000_000)
    );
    assert_eq!(flag(&conn, "ledger-in"), 0);
    assert_eq!(booked(&conn, "ledger-in"), (100_000_000, 0, 100_000_000));
}

#[test]
fn ledgerlive_refuses_a_send_fee_larger_than_its_amount() {
    let conn = fixture();
    let row = "2025-01-02T00:00:00Z,BTC,OUT,-0.00000100,0.00001000,ledger-odd,Bitcoin,,,\n";
    let error = import_kind(
        &conn,
        &format!("{LEDGERLIVE_HEADER}{row}"),
        Format::LedgerLive,
    )
    .unwrap_err();
    assert_eq!(error.code, "validation");
    assert!(error.message.contains("larger fee"), "{}", error.message);
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 0);
}

#[test]
fn ledgerlive_reimport_repairs_a_send_stored_with_the_fee_on_top() {
    let conn = fixture();
    let file = format!("{LEDGERLIVE_HEADER}{LEDGERLIVE_OUT}{LEDGER_IN}");
    import_kind(&conn, &file, Format::LedgerLive).unwrap();
    // What a run before this fix stored.
    conn.execute("UPDATE transactions SET amount_includes_fee=0", [])
        .unwrap();
    let before = input_version(&conn);
    let result = import_kind(&conn, &file, Format::LedgerLive).unwrap();
    assert_eq!(
        kassiber_envelope::get(&result, "journal_invalidated"),
        Some(&Py::Bool(true))
    );
    assert_eq!(input_version(&conn), before + 1);
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 2);
    assert_eq!(flag(&conn, "ledger-out"), 1);
    assert_eq!(flag(&conn, "ledger-in"), 0);
    assert_eq!(
        booked(&conn, "ledger-out"),
        (199_000_000, 1_000_000, 200_000_000)
    );
    // Repaired once: the next run changes nothing.
    let result = import_kind(&conn, &file, Format::LedgerLive).unwrap();
    assert_eq!(
        kassiber_envelope::get(&result, "journal_invalidated"),
        Some(&Py::Bool(false))
    );
}

#[test]
fn ledgerlive_reimport_leaves_a_send_another_format_stored() {
    for legacy in [false, true] {
        check_other_format(legacy);
    }
}

fn check_other_format(legacy: bool) {
    let conn = fixture();
    // The same send, typed in through the generic CSV with its fee on top.
    import(
        &conn,
        "date,txid,direction,asset,amount,fee,amount_includes_fee\n2025-01-02T00:02:03Z,ledger-out,outbound,BTC,0.002,0.00001,false\n",
    )
    .unwrap();
    if legacy {
        // Generic exports from before the fee question had no statement
        // in raw_json. Only the original reader can establish the default.
        conn.execute(
            "UPDATE transactions SET raw_json=json_remove(raw_json,'$.amount_includes_fee','$._kassiber_amount_includes_fee') WHERE external_id='ledger-out'",
            [],
        )
        .unwrap();
    }
    let result = import_kind(
        &conn,
        &format!("{LEDGERLIVE_HEADER}{LEDGERLIVE_OUT}"),
        Format::LedgerLive,
    )
    .unwrap();
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 1);
    assert_eq!(flag(&conn, "ledger-out"), 0);
    // The kept value is reported, not dropped silently.
    let Some(Py::List(kept)) = kassiber_envelope::get(&result, "corrections_ignored") else {
        panic!("corrections_ignored: {result:?}");
    };
    assert!(
        kept.iter().any(|entry| {
            kassiber_envelope::get(entry, "field") == Some(&s("amount_includes_fee"))
                && kassiber_envelope::get(entry, "stored") == Some(&s("false"))
                && kassiber_envelope::get(entry, "file") == Some(&s("true"))
        }),
        "{kept:?}"
    );
}

const PHOENIX_HEADER: &str = "date,id,type,amount_msat,amount_fiat,fee_credit_msat,mining_fee_sat,mining_fee_fiat,service_fee_msat,service_fee_fiat,payment_hash,tx_id,confirmed_at,destination,description\n";

/// One row per Phoenix payment type, amounts as lightning-kmp defines them:
/// out, what left the wallet with its fees; in, what arrived after them.
const PHOENIX_ROWS: &str = "\
2025-01-01T00:00:00Z,sent,lightning_sent,-101000,,0,0,,1000,,,,,,\n\
2025-01-01T00:00:01Z,splice,swap_out,-50300000,,0,300,,0,,,,,,\n\
2025-01-01T00:00:02Z,legacy,legacy_swap_out,-40500000,,0,500,,0,,,,,,\n\
2025-01-01T00:00:03Z,close,channel_close,-20200000,,0,200,,0,,,,,,\n\
2025-01-01T00:00:04Z,bump,fee_bumping,-150000,,0,150,,0,,,,,,\n\
2025-01-01T00:00:05Z,liquidity,liquidity_purchase,-1300000,,-5000,300,,1000000,,,,,,\n\
2025-01-01T00:00:06Z,received,lightning_received,97000000,,0,1000,,2000000,,,,,,\n\
2025-01-01T00:00:07Z,swapin,swap_in,99000000,,0,500,,500000,,,,,,\n\
2025-01-01T00:00:08Z,credit,lightning_received,4000,,4000,0,,0,,,,,,\n";

#[test]
fn phoenix_payments_out_include_their_fees_and_payments_in_are_net() {
    let conn = fixture();
    import_format(&conn, &format!("{PHOENIX_HEADER}{PHOENIX_ROWS}"), true).unwrap();
    // (id, principal, fee, wallet movement, fee-inclusive)
    for (id, principal, fee, movement, inclusive) in [
        ("sent", 100_000, 1_000, 101_000, 1),
        ("splice", 50_000_000, 300_000, 50_300_000, 1),
        ("legacy", 40_000_000, 500_000, 40_500_000, 1),
        ("close", 20_000_000, 200_000, 20_200_000, 1),
        ("bump", 0, 150_000, 150_000, 1),
        ("liquidity", 0, 1_300_000, 1_300_000, 1),
        ("received", 97_000_000, 3_000_000, 97_000_000, 0),
        ("swapin", 99_000_000, 1_000_000, 99_000_000, 0),
        ("credit", 4_000, 0, 4_000, 0),
    ] {
        assert_eq!(flag(&conn, id), inclusive, "{id}");
        assert_eq!(booked(&conn, id), (principal, fee, movement), "{id}");
    }
}

#[test]
fn phoenix_refuses_a_payment_out_fee_larger_than_its_amount() {
    let conn = fixture();
    let row = "2025-01-01T00:00:00Z,odd,lightning_sent,-100,,0,0,,1000,,,,,,\n";
    let error = import_format(&conn, &format!("{PHOENIX_HEADER}{row}"), true).unwrap_err();
    assert_eq!(error.code, "validation");
    assert!(error.message.contains("larger fee"), "{}", error.message);
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 0);
}

#[test]
fn phoenix_reimport_repairs_payments_out_stored_with_the_fee_on_top() {
    let conn = fixture();
    let file = format!("{PHOENIX_HEADER}{PHOENIX_ROWS}");
    import_format(&conn, &file, true).unwrap();
    conn.execute("UPDATE transactions SET amount_includes_fee=0", [])
        .unwrap();
    let before = input_version(&conn);
    let result = import_format(&conn, &file, true).unwrap();
    assert_eq!(
        kassiber_envelope::get(&result, "journal_invalidated"),
        Some(&Py::Bool(true))
    );
    assert_eq!(input_version(&conn), before + 1);
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 9);
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE amount_includes_fee=1"
        ),
        6
    );
    assert_eq!(booked(&conn, "sent"), (100_000, 1_000, 101_000));
}

#[test]
fn amount_includes_fee_is_an_explicit_true_or_false_in_csv_and_json() {
    use crate::file_import::fee_convention::statement;
    // The cell: a blank says nothing (`None`), so a fee-bearing send is
    // refused rather than read with its fee on top; anything but an explicit
    // true or false is refused.
    for (value, expected) in [
        ("", Some(None)),
        (" ", Some(None)),
        ("false", Some(Some(false))),
        ("FALSE", Some(Some(false))),
        ("0", Some(Some(false))),
        ("no", Some(Some(false))),
        ("true", Some(Some(true))),
        (" True ", Some(Some(true))),
        ("1", Some(Some(true))),
        ("yes", Some(Some(true))),
        ("maybe", None),
        ("2", None),
        ("0.0", None),
    ] {
        match (statement(value), expected) {
            (Ok(read), Some(expected)) => assert_eq!(read, expected, "{value:?}"),
            (Err(error), None) => {
                assert_eq!(error.code, "validation", "{value:?}");
                assert_eq!(
                    error.message,
                    format!(
                        "amount_includes_fee must be true or false, not '{}'",
                        value.trim()
                    )
                );
            }
            (read, _) => panic!("{value:?}: {read:?}"),
        }
    }
    // End to end, CSV and JSON text: true and false are stored, a blank
    // refuses the send, a bad value the file; a refusal stores nothing.
    let send = |id: &str, value: &str| (id.to_owned(), value.to_owned());
    for format in [Format::Csv, Format::Json] {
        let file = |rows: &[(String, String)]| match format {
            Format::Csv => rows.iter().fold(
                "date,txid,direction,asset,amount,fee,amount_includes_fee\n".to_owned(),
                |file, (id, value)| {
                    format!("{file}2025-01-02,{id},outbound,BTC,0.002,0.00001,{value}\n")
                },
            ),
            _ => json!(rows
                .iter()
                .map(
                    |(id, value)| json!({"date":"2025-01-02","txid":id,"direction":"outbound",
                    "asset":"BTC","amount":"0.002","fee":"0.00001","amount_includes_fee":value})
                )
                .collect::<Vec<_>>())
            .to_string(),
        };
        let conn = fixture();
        import_kind(
            &conn,
            &file(&[send("in", " True "), send("on-top", "no")]),
            format,
        )
        .unwrap_or_else(|e| panic!("{format:?}: {}", e.message));
        assert_eq!(
            (flag(&conn, "in"), flag(&conn, "on-top")),
            (1, 0),
            "{format:?}"
        );
        for (value, code) in [("", "fee_convention_unstated"), ("maybe", "validation")] {
            let conn = fixture();
            let error = import_kind(&conn, &file(&[send("send", value)]), format).unwrap_err();
            assert_eq!(error.code, code, "{value:?} {format:?}");
            assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 0);
        }
    }
    // JSON's own values: booleans, 0 and 1, null; anything else is refused.
    let conn = fixture();
    let rows = [
        ("true", json!(true)),
        ("false", json!(false)),
        ("one", json!(1)),
        ("zero", json!(0)),
    ];
    let json = json!(rows
        .iter()
        .map(
            |(id, value)| json!({"date":"2025-01-02","txid":id,"direction":"outbound","asset":"BTC",
            "amount":"0.002","fee":"0.00001","amount_includes_fee":value})
        )
        .collect::<Vec<_>>())
    .to_string();
    import_kind(&conn, &json, Format::Json).unwrap();
    for ((id, _), expected) in rows.iter().zip([1, 0, 1, 0]) {
        assert_eq!(flag(&conn, id), expected, "{id}");
    }
    for (value, code) in [
        (Json::Null, "fee_convention_unstated"),
        (json!(1.0), "validation"),
        (json!([1]), "validation"),
        (json!({}), "validation"),
    ] {
        let conn = fixture();
        let json = json!([{"date":"2025-01-02","txid":"send","direction":"outbound","asset":"BTC",
            "amount":"0.002","fee":"0.00001","amount_includes_fee":value}])
        .to_string();
        assert_eq!(
            import_kind(&conn, &json, Format::Json).unwrap_err().code,
            code,
            "{value}"
        );
    }
}

#[test]
fn ledgerlive_reimport_repairs_a_hashless_send_stored_under_its_old_positional_id() {
    let conn = fixture();
    let row = "2025-01-02T01:02:03+01:00,BTC,OUT,-0.00200000,0.00001000,,Bitcoin,,,\n";
    let file = format!("{LEDGERLIVE_HEADER}{row}");
    import_kind(&conn, &file, Format::LedgerLive).unwrap();
    // What an older build stored: a positional id and the fee on top.
    conn.execute(
        "UPDATE transactions SET external_id='ledgerlive:2025-01-02T01:02:03+01:00:OUT:BTC:-0.00200000:1', fingerprint='old', amount_includes_fee=0",
        [],
    )
    .unwrap();
    let id: String = conn
        .query_row("SELECT id FROM transactions", [], |r| r.get(0))
        .unwrap();
    let before = input_version(&conn);
    let result = import_kind(&conn, &file, Format::LedgerLive).unwrap();
    assert_eq!(
        kassiber_envelope::get(&result, "journal_invalidated"),
        Some(&Py::Bool(true))
    );
    assert_eq!(input_version(&conn), before + 1);
    let stored: (String, i64, i64) = conn
        .query_row(
            "SELECT id, amount_includes_fee, (SELECT count(*) FROM transactions) FROM transactions",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(stored, (id, 1, 1));
}

#[test]
fn ledgerlive_reimport_repairs_a_send_stored_before_import_runs_were_recorded() {
    let conn = fixture();
    let file = format!("{LEDGERLIVE_HEADER}{LEDGERLIVE_OUT}");
    import_kind(&conn, &file, Format::LedgerLive).unwrap();
    conn.execute_batch(
        "UPDATE transactions SET amount_includes_fee=0; DELETE FROM import_batch_transactions; DELETE FROM import_batches;",
    )
    .unwrap();
    import_kind(&conn, &file, Format::LedgerLive).unwrap();
    // The stored row is Ledger Live's own operation record.
    assert_eq!(flag(&conn, "ledger-out"), 1);
}

#[test]
fn phoenix_refuses_negative_fees_and_fee_only_payments_with_a_principal() {
    for (row, needle) in [
        (
            "2025-01-01T00:00:00Z,neg,lightning_sent,-1000,,0,0,,-2000,,,,,,\n",
            "negative service_fee_msat",
        ),
        (
            "2025-01-01T00:00:00Z,neg,swap_in,1000,,0,-1,,0,,,,,,\n",
            "negative mining_fee_sat",
        ),
        (
            "2025-01-01T00:00:00Z,bump,fee_bumping,-150000,,0,100,,0,,,,,,\n",
            "states 100000 msat of fees",
        ),
        (
            "2025-01-01T00:00:00Z,buy,liquidity_purchase,-1300000,,0,300,,0,,,,,,\n",
            "states 300000 msat of fees",
        ),
    ] {
        let conn = fixture();
        let error = import_format(&conn, &format!("{PHOENIX_HEADER}{row}"), true).unwrap_err();
        assert_eq!(error.code, "validation", "{row}");
        assert!(error.message.contains(needle), "{}", error.message);
        assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 0);
    }
}

#[test]
fn phoenix_signed_amount_and_zero_amount_type_decide_direction() {
    for (kind, amount, direction) in [
        ("lightning_received", "0", "inbound"),
        ("legacy_pay_to_open", "0", "inbound"),
        ("swap_in", "0", "inbound"),
        ("unknown", "0", "outbound"),
        ("lightning_sent", "0", "outbound"),
        ("lightning_received", "-1", "outbound"),
        ("lightning_sent", "1", "inbound"),
    ] {
        let conn = fixture();
        let row = format!("2025-01-01T00:00:00Z,p,{kind},{amount},,0,0,,0,,,,,,\n");
        import_format(&conn, &format!("{PHOENIX_HEADER}{row}"), true).unwrap();
        let stored: String = conn
            .query_row("SELECT direction FROM transactions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(stored, direction, "{kind} {amount}");
    }
}
