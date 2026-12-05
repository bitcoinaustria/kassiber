//! A generic file states whether a send's amount includes its fee
//! (`fee_convention`): an outgoing row with a fee and no statement is refused,
//! the file-wide statement fills blank cells, a row's own value wins, a
//! derived price values what the send moved, and a stated `true` repairs the
//! copy an earlier run stored with the old default, never a stated reading.
use super::*;

const HEADER: &str = "date,txid,direction,asset,amount,fee,fiat_rate\n";
/// 0.002 BTC debited, 0.00001 of it the fee, priced at 50,000 per BTC.
const SEND: &str = "2025-01-02,send,outbound,BTC,0.002,0.00001,50000\n";
const RECEIVE: &str = "2025-01-01,receive,inbound,BTC,0.01,0.0001,\n";

fn stored(conn: &Connection, external: &str) -> (i64, i64, i64, Option<f64>, Json) {
    conn.query_row(
        "SELECT amount,fee,amount_includes_fee,fiat_value,raw_json FROM transactions WHERE external_id=?",
        [external],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                serde_json::from_str(&r.get::<_, String>(4)?).unwrap(),
            ))
        },
    )
    .unwrap()
}

fn csv_file(stated: Option<bool>) -> (String, Option<bool>) {
    (format!("{HEADER}{RECEIVE}{SEND}"), stated)
}

#[test]
fn a_fee_bearing_send_without_a_statement_is_refused_and_nothing_is_stored() {
    let conn = fixture();
    let (file, _) = csv_file(None);
    let error = import_kind(&conn, &file, Format::Csv).unwrap_err();
    assert_eq!(error.code, "fee_convention_unstated");
    assert!(error.message.contains("first: row 2"), "{}", error.message);
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 0);
    // Receipts, fee-free sends and fee-only rows read the same either way.
    let quiet = format!(
        "{HEADER}{RECEIVE}2025-01-03,free,outbound,BTC,0.001,0,\n2025-01-04,fee-only,outbound,BTC,0,0.00001,\n"
    );
    import_kind(&conn, &quiet, Format::Csv).unwrap();
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 3);
}

#[test]
fn the_file_statement_fills_blank_cells_and_a_rows_own_value_wins() {
    for stated in [true, false] {
        let conn = fixture();
        let (file, _) = csv_file(None);
        import_stated(&conn, &file, Format::Csv, "Source", None, Some(stated)).unwrap();
        let (amount, fee, flag, value, raw) = stored(&conn, "send");
        assert_eq!(
            (amount, fee, flag),
            (200_000_000, 1_000_000, i64::from(stated))
        );
        // A derived value prices what the send moved: 0.00199 BTC when the
        // fee is in the amount, 0.002 BTC when it was paid on top.
        assert_eq!(value, Some(if stated { 99.5 } else { 100.0 }));
        // The raw record keeps the file's statement, never the run's marker.
        assert_eq!(raw["_kassiber_amount_includes_fee"], json!(stated));
        assert!(raw
            .get(crate::file_import::fee_convention::FILE_STATEMENT)
            .is_none());
        // The statement is about sends: a receipt keeps its own reading.
        assert_eq!(stored(&conn, "receive").2, 0);
        assert!(stored(&conn, "receive")
            .4
            .get("_kassiber_amount_includes_fee")
            .is_none());
    }
    // A row's own value wins over the file's.
    let conn = fixture();
    let file = "date,txid,direction,asset,amount,fee,amount_includes_fee\n\
        2025-01-02,own,outbound,BTC,0.002,0.00001,false\n\
        2025-01-03,blank,outbound,BTC,0.002,0.00001,\n";
    import_stated(&conn, file, Format::Csv, "Source", None, Some(true)).unwrap();
    assert_eq!(stored(&conn, "own").2, 0);
    assert!(stored(&conn, "own")
        .4
        .get("_kassiber_amount_includes_fee")
        .is_none());
    assert_eq!(stored(&conn, "blank").2, 1);
    // JSON rows take it too.
    let conn = fixture();
    let json = r#"[{"date":"2025-01-02","txid":"send","direction":"outbound","asset":"BTC","amount":"0.002","fee":"0.00001"}]"#;
    import_stated(&conn, json, Format::Json, "Source", None, Some(true)).unwrap();
    assert_eq!(stored(&conn, "send").2, 1);
}

#[test]
fn a_template_or_mapped_ledger_must_state_it_too() {
    let file = "Type,Date,Sent Amount,Sent Asset,Fee Amount,Fee Asset,Tx-ID\n\
        Withdrawal,2025-01-02,0.002,BTC,0.00001,BTC,ledger-send\n";
    let conn = fixture();
    let error = import_kind(&conn, file, Format::Ledger).unwrap_err();
    assert_eq!(error.code, "fee_convention_unstated");
    import_stated(&conn, file, Format::Ledger, "Source", None, Some(true)).unwrap();
    assert_eq!(
        scalar(&conn, "SELECT amount_includes_fee FROM transactions"),
        1
    );
}

#[test]
fn a_fee_inclusive_ledger_sale_prices_its_principal() {
    // 0.002 BTC debited, 0.00001 of it the fee, sold for USD 100: the rate
    // is 100 / 0.00199, not 100 / 0.002.
    let file = "Type,Date,Received Amount,Received Asset,Sent Amount,Sent Asset,Fee Amount,Fee Asset,Tx-ID\n\
        Sell,2025-01-02,100,USD,0.002,BTC,0.00001,BTC,ledger-sale\n";
    let conn = fixture();
    import_stated(&conn, file, Format::Ledger, "Source", None, Some(true)).unwrap();
    let (rate, value): (String, String) = conn
        .query_row(
            "SELECT fiat_rate_exact,fiat_value_exact FROM transactions WHERE external_id='ledger-sale'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(value, "100");
    assert!(rate.starts_with("50251.256281407"), "{rate}");
}

#[test]
fn a_mapped_unit_rate_stays_and_reprices_the_principal() {
    // A mapped rate column states the price per BTC: 0.002 BTC debited,
    // 0.00001 of it the fee, at 50,000 is worth 99.5, at the same rate.
    let conn = fixture();
    let path = std::env::temp_dir().join(format!("ledger-mapped-rate-{}.csv", std::process::id()));
    std::fs::write(
        &path,
        "When,Units,Side,Fee,Rate,Currency,Ref\n2025-01-02,0.002,OUT,0.00001,50000,USD,mapped-send\n",
    )
    .unwrap();
    let mapping = ledger::ColumnMap::from_json(
        &json!({"date":"When","amount":"Units","type":"Side",
        "fee":"Fee","fiat_rate":"Rate","fiat_currency":"Currency","txid":"Ref","type_map":{"OUT":"Sell"}}),
    );
    let result = execute_with_ledger_map(
        &conn,
        Request {
            profile_id: "p".into(),
            wallet: "Source".into(),
            file: path.to_string_lossy().into_owned(),
            format: Format::Ledger,
            mode: None,
            companion: None,
            timezone: None,
            changed_rows: None,
            amount_includes_fee: Some(true),
        },
        Some(&mapping),
        None,
    );
    std::fs::remove_file(&path).unwrap();
    result.unwrap();
    let (rate, value, raw): (String, String, String) = conn
        .query_row(
            "SELECT fiat_rate_exact,fiat_value_exact,raw_json FROM transactions",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(rate.parse::<f64>().unwrap(), 50000.0, "{rate}");
    assert_eq!(value.parse::<f64>().unwrap(), 99.5, "{value}");
    // The marker never reaches the stored row.
    assert!(!raw.contains("rate_given"), "{raw}");
}

#[test]
fn the_ledger_preview_counts_the_sends_that_need_a_statement() {
    let path = std::env::temp_dir().join(format!(
        "ledger-preview-fee-convention-{}.csv",
        std::process::id()
    ));
    // A fee-bearing send counts; a receipt, a fee-free send and a fee-only
    // row read the same under either convention and do not.
    std::fs::write(
        &path,
        "Type,Date,Received Amount,Received Asset,Sent Amount,Sent Asset,Fee Amount,Fee Asset,Tx-ID\n\
         Withdrawal,2025-01-02,,,0.002,BTC,0.00001,BTC,send\n\
         Deposit,2025-01-01,0.01,BTC,,,0.0001,BTC,receive\n\
         Withdrawal,2025-01-03,,,0.001,BTC,0,BTC,free\n\
         Withdrawal,2025-01-04,,,0,BTC,0.00001,BTC,fee-only\n",
    )
    .unwrap();
    let preview = ledger::preview(path.to_str().unwrap(), None, 10).unwrap();
    std::fs::remove_file(&path).unwrap();
    let json: Json =
        serde_json::from_str(&kassiber_pyjson::dumps(&preview, &Default::default()).unwrap())
            .unwrap();
    assert_eq!(json["sends_with_fee"], 1, "{json}");
}

#[test]
fn an_inclusive_fee_larger_than_its_amount_is_refused_and_other_formats_refuse_the_option() {
    let conn = fixture();
    let file = format!("{HEADER}2025-01-02,send,outbound,BTC,0.00001,0.00002,\n");
    let error = import_stated(&conn, &file, Format::Csv, "Source", None, Some(true)).unwrap_err();
    assert_eq!(error.code, "validation");
    assert!(
        error.message.contains("fee exceeds its amount"),
        "{}",
        error.message
    );
    // A dedicated importer reads its own export's fees.
    let error = import_stated(
        &conn,
        &format!("{LEDGERLIVE_HEADER}{LEDGERLIVE_OUT}"),
        Format::LedgerLive,
        "Source",
        None,
        Some(false),
    )
    .unwrap_err();
    assert_eq!(error.code, "validation");
    assert!(
        error.message.contains("ledgerlive_csv"),
        "{}",
        error.message
    );
}

#[test]
fn a_stated_true_repairs_the_old_default_but_never_a_stated_reading() {
    let conn = fixture();
    let (file, _) = csv_file(None);
    import_stated(&conn, &file, Format::Csv, "Source", None, Some(true)).unwrap();
    // What an earlier build stored: the old default, no statement.
    conn.execute_batch(
        "UPDATE transactions SET amount_includes_fee=0, \
         raw_json=json_remove(raw_json,'$._kassiber_amount_includes_fee') WHERE external_id='send'",
    )
    .unwrap();
    let result = import_stated(&conn, &file, Format::Csv, "Source", None, Some(true)).unwrap();
    assert_eq!(stored(&conn, "send").2, 1);
    assert_eq!(
        kassiber_envelope::get(&result, "journal_invalidated"),
        Some(&Py::Bool(true))
    );
    // A send the user stated on top keeps that reading and is reported.
    let conn = fixture();
    import_stated(&conn, &file, Format::Csv, "Source", None, Some(false)).unwrap();
    let result = import_stated(&conn, &file, Format::Csv, "Source", None, Some(true)).unwrap();
    assert_eq!(stored(&conn, "send").2, 0);
    let ignored = kassiber_pyjson::dumps(
        kassiber_envelope::get(&result, "corrections_ignored").unwrap(),
        &Default::default(),
    )
    .unwrap();
    assert!(ignored.contains("amount_includes_fee"), "{ignored}");
    // The kept reading keeps its valuation and its statement, so the same
    // re-import again changes nothing.
    let (_, _, flag, value, raw) = stored(&conn, "send");
    assert_eq!((flag, value), (0, Some(100.0)));
    assert_eq!(raw["_kassiber_amount_includes_fee"], json!(false));
    import_stated(&conn, &file, Format::Csv, "Source", None, Some(true)).unwrap();
    let (_, _, flag, value, raw) = stored(&conn, "send");
    assert_eq!((flag, value), (0, Some(100.0)));
    assert_eq!(raw["_kassiber_amount_includes_fee"], json!(false));
}

#[test]
fn a_ledger_rows_own_statement_wins_over_the_file() {
    let file = "Type,Date,Sent Amount,Sent Asset,Fee Amount,Fee Asset,Tx-ID,amount_includes_fee\n\
        Withdrawal,2025-01-02,0.002,BTC,0.00001,BTC,on-top,false\n\
        Withdrawal,2025-01-03,0.002,BTC,0.00001,BTC,inside,\n";
    let conn = fixture();
    import_stated(&conn, file, Format::Ledger, "Source", None, Some(true)).unwrap();
    assert_eq!(stored(&conn, "on-top").2, 0);
    assert_eq!(stored(&conn, "inside").2, 1);
}

#[test]
fn a_file_statement_leaves_fee_only_rows_alone() {
    // Answering the question for the sends does not make a fee-only row
    // (no amount) a send whose fee exceeds its amount.
    let conn = fixture();
    let file = format!("{HEADER}{RECEIVE}{SEND}2025-01-04,fee-only,outbound,BTC,0,0.00001,\n");
    import_stated(&conn, &file, Format::Csv, "Source", None, Some(true)).unwrap();
    let (amount, fee, flag, _, raw) = stored(&conn, "fee-only");
    assert_eq!((amount, fee, flag), (0, 1_000_000, 0));
    assert!(raw.get("_kassiber_amount_includes_fee").is_none(), "{raw}");
    assert_eq!(stored(&conn, "send").2, 1);
}

#[test]
fn a_file_wallet_keeps_the_answer_for_its_own_format_only() {
    let conn = fixture();
    conn.execute(
        "UPDATE wallets SET config_json=? WHERE profile_id='p' AND label='Source'",
        [r#"{"source_format":"csv","source_amount_includes_fee":true}"#],
    )
    .unwrap();
    let (file, _) = csv_file(None);
    import_kind(&conn, &file, Format::Csv).unwrap();
    assert_eq!(stored(&conn, "send").2, 1);
    // Another kind of file into the same wallet asks again.
    let json = r#"[{"date":"2025-01-03","txid":"other","direction":"outbound","asset":"BTC","amount":"0.002","fee":"0.00001"}]"#;
    let error = import_kind(&conn, json, Format::Json).unwrap_err();
    assert_eq!(error.code, "fee_convention_unstated");
}
