use super::*;

#[test]
fn retained_aliases_use_the_last_value_without_admitting_ambiguous_files() {
    let row = csv::Row {
        headers: vec!["Amount".into(), "AMOUNT".into()],
        data: json!({"Amount":"1", "AMOUNT":"2"}),
        rest: None,
        original: None,
    };
    assert_eq!(
        exchange::Columns::new(&row).get(&["amount"]).as_deref(),
        Some("2")
    );
    assert!(csv::rows("Amount,AMOUNT\n1,2").is_err());
}

#[test]
fn missing_wasabi_datetime_uses_an_alternate_date_without_inventing_a_confirmation() {
    for (datetime, alternate) in [("0", "date"), ("false", "time")] {
        let conn = fixture();
        let input = format!(
            r#"{{"gethistory":[{{"datetime":{datetime},"{alternate}":"2025-01-02","height":0,"amount":123}}]}}"#
        );
        import_kind(&conn, &input, Format::Wasabi).unwrap();
        assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions WHERE occurred_at='2025-01-02T00:00:00Z' AND confirmed_at IS NULL"), 1);
        for invalid in ["true", "0.0"] {
            let bad = input.replacen(datetime, invalid, 1);
            assert!(import_kind(&conn, &bad, Format::Wasabi).is_err());
        }
    }
}

#[test]
fn bull_refuses_conflicting_transaction_ids() {
    let csv = "ORDER_STATUS,PAYIN_AMOUNT,PAYIN_CURRENCY,PAYOUT_AMOUNT,PAYOUT_CURRENCY,COMPLETED_AT (UTC),TRANSACTION_ID,transaction_id\ncompleted,1,CAD,0.00001,BTC,2025-01-02,a,b\n";
    let error = csv::rows(csv).unwrap_err();
    assert_eq!(error.code, "validation");
    assert!(error.message.contains("Duplicate column"));
}

#[test]
fn river_refuses_spacing_collisions_even_without_data_rows() {
    for duplicate in [" Sent Amount ", "Sent  Amount", "Sent\tAmount"] {
        let header = format!(
            "Date,Sent Amount,Sent Currency,Received Amount,Received Currency,{duplicate}\n"
        );
        let error = csv::rows(&header).unwrap_err();
        assert_eq!(error.code, "validation");
        assert!(error.message.contains("Duplicate column"));
    }
}

#[test]
fn signatures_preserve_stored_facts_and_reimport_identity() {
    for (format, content, expected) in [
        (Format::Csv, "\"direction\",date,amount,txid\r\noutbound,2025-01-02,1,a\r\n", "direction='outbound'"),
        (Format::Csv, "asset,date,amount\rLBTC,2025-01-02,1\r", "asset='LBTC'"),
        (Format::Csv, "fee,date,amount\n0.000001,2025-01-02,1\n", "fee=100000"),
        (Format::Csv, "txid,date,amount\nabc,2025-01-02,1\n", "external_id='abc'"),
        (Format::Phoenix, "service_fee_msat,date,id,type,amount_msat\n500,2025-01-02,ln,lightning_received,3001\n", "fee=500"),
        (Format::BtcpayCsv, "Currency,Timestamp,Amount,TransactionId\nLBTC,2025-01-02,1,abc\n", "asset='LBTC'"),
        (Format::Json, r#"[{"date":"2025-01-02","amount":"0.001","txid":"abc"}]"#, "amount=100000000"),
        (Format::BtcpayJson, r#"[{"Timestamp":"2025-01-02","Amount":"-0.002 BTC","TransactionId":"abc"}]"#, "direction='outbound'"),
    ] {
        let conn = fixture();
        let signed = format!("\u{feff}{content}");
        for input in [signed.as_str(), content, signed.as_str()] {
            import_kind(&conn, input, format).unwrap();
            assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 1);
            assert_eq!(scalar(&conn, &format!("SELECT count(*) FROM transactions WHERE {expected}")), 1, "{content}");
        }
        assert_eq!(scalar(&conn, "SELECT sum(rows_inserted) FROM import_batches"), 1);
    }
}

#[test]
fn wasabi_seconds_are_utc_and_only_confirmed_at_block_height() {
    for (height, confirmed) in [
        ("null", false),
        ("0", false),
        (r#"0,"blockHeight":608500"#, false),
        ("-1", false),
        ("2147483646", false),
        ("2147483647", false),
        ("608500", true),
    ] {
        let conn = fixture();
        let body = format!(
            r#"{{"gethistory":{{"result":[{{"datetime":1576568069,"height":{height},"tx":"{}","amount":12345,"islikelycoinjoin":true}}]}}}}"#,
            "ab".repeat(32)
        );
        import_kind(&conn, &format!("\u{feff}{body}"), Format::Wasabi).unwrap();
        let request = Request {
            profile_id: "p".into(),
            wallet: "Source".into(),
            file: "inline:wasabi_bundle".into(),
            format: Format::Wasabi,
            mode: None,
            companion: None,
            timezone: None,
            changed_rows: None,
            amount_includes_fee: None,
        };
        execute_wasabi_payload(&conn, request, kassiber_pytext::loads(&body).unwrap(), None)
            .unwrap();
        let iso = body.replace("1576568069", r#""2019-12-17T07:34:29Z""#);
        import_kind(&conn, &iso, Format::Wasabi).unwrap();
        assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 1);
        assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions WHERE kind='coinjoin' AND review_status='review'"), 1);
        assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions WHERE occurred_at='2019-12-17T07:34:29Z' AND amount=12345000"), 1);
        assert_eq!(
            scalar(
                &conn,
                "SELECT count(*) FROM transactions WHERE confirmed_at=occurred_at"
            ),
            i64::from(confirmed)
        );
        assert_eq!(
            scalar(
                &conn,
                "SELECT count(*) FROM transactions WHERE confirmed_at IS NULL"
            ),
            i64::from(!confirmed)
        );
    }
}

#[test]
fn generic_date_precision_and_explicit_offsets() {
    let conn = fixture();
    conn.execute("UPDATE wallets SET kind='kraken'", [])
        .unwrap();
    import(
        &conn,
        "date,amount\n31.12.2025,1\n31.12.2025 23:30:00-02:00,2",
    )
    .unwrap();
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions WHERE occurred_at='2025-12-31T00:00:00Z' AND json_extract(raw_json,'$._kassiber_time_precision')='day'"),1);
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions WHERE occurred_at='2026-01-01T01:30:00Z' AND json_extract(raw_json,'$._kassiber_time_precision') IS NULL"),1);
}

#[test]
fn invalid_units_and_ambiguous_columns_write_nothing() {
    let conn = fixture();
    for value in [
        "1576568069000",
        "1576568069.0",
        "1.576568069e9",
        "true",
        "false",
        "0",
        "-1",
        "99999999999999999999999",
        r#""1576568069""#,
    ] {
        let body = format!(r#"{{"gethistory":[{{"datetime":{value},"amount":123}}]}}"#);
        assert!(
            import_kind(&conn, &body, Format::Wasabi).is_err(),
            "{value}"
        );
    }
    for content in [
        "date,amount\n2025-01-02,1\0",
        "date,amount,amount\n2025-01-02,1,2",
        "date,amount, AMOUNT \n2025-01-02,1,2",
        "\u{feff}\u{feff}direction,date,amount\noutbound,2025-01-02,1",
        "date,amount\n01/02/2025,1",
        "date,amount\n20250101123,1",
    ] {
        assert!(import(&conn, content).is_err(), "{content}");
    }
    let dividends = |time| format!("id,amount,asset,divTime\nreward,0.00001,BTC,{time}\n");
    assert!(binance_import(&conn, &dividends(1576568069_i64), "full", "Source").is_err());
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 0);
    assert_eq!(scalar(&conn, "SELECT count(*) FROM import_batches"), 0);
    binance_import(&conn, &dividends(1576568069123), "full", "Source").unwrap();
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE occurred_at='2019-12-17T07:34:29Z'"
        ),
        1
    );
}

#[test]
fn ledger_preview_and_import_decode_the_same_bytes() {
    for little in [true, false] {
        let mut bytes = vec![];
        for unit in "\u{feff}Date,Type,Amount,Asset\n31.12.2025,Deposit,1,BTC\n".encode_utf16() {
            bytes.extend(if little {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            });
        }
        analysis::analyze_upload(&bytes, ".csv", None, 2).unwrap();
        let temp = super::super::document::files::Temp::new("ledger-utf16").unwrap();
        let path = temp.path().join("ledger.csv");
        std::fs::write(&path, bytes).unwrap();
        let rows = ledger::load(path.to_str().unwrap(), None).unwrap();
        assert_eq!(
            string(&normalize(&rows[0]).unwrap().fields, "occurred_at"),
            "2025-12-31T00:00:00Z"
        );
    }
    for bytes in [
        b"\xff\xfe1".as_slice(),
        b"\xfe\xff\xd8\x00",
        b"\xef\xbb\xbf\xff",
        b"a\x00b",
        b"\x80",
    ] {
        assert!(workbook::table_text(bytes).is_err());
    }
}

#[test]
fn old_bom_direction_cannot_be_duplicated_by_a_corrected_file() {
    let conn = fixture();
    import(&conn, "date,txid,amount\n2025-01-02,a,1").unwrap();
    conn.execute(
        "UPDATE transactions SET raw_json=?",
        [r#"{"\ufeffdirection":"outbound","amount":"1"}"#],
    )
    .unwrap();
    let content = "direction,date,txid,amount\noutbound,2025-01-02,a,1";
    let error = import(&conn, content).unwrap_err();
    assert_eq!(error.code, "conflict");
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE direction='inbound'"
        ),
        1
    );
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 1);
    assert_eq!(scalar(&conn, "SELECT count(*) FROM import_batches"), 1);
    conn.execute_batch(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
        VALUES('another','ws','p','Another','custom','{}','2025-01-01')",
    )
    .unwrap();
    import_into(&conn, content, Format::Csv, "Another").unwrap();
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE wallet_id='another' AND direction='outbound'"
        ),
        1
    );
}
