use super::*;

#[test]
fn legacy_bom_without_run_stops_rebooking_before_any_insert() {
    for (format, header, row) in [
        (
            Format::Csv,
            "txid,date,direction,asset,amount",
            "a,2025-01-02,inbound,BTC,0.02",
        ),
        (
            Format::BtcpayCsv,
            "TransactionId,Timestamp,Currency,Amount",
            "a,2025-01-02,BTC,0.02",
        ),
    ] {
        let conn = fixture();
        let input = format!("{header}\n{row}\n");
        import_kind(&conn, &format!("ignored_{input}"), format).unwrap();
        conn.execute_batch(
            "DELETE FROM import_batches;
            UPDATE transactions SET raw_json=replace(raw_json,'ignored_',char(65279));",
        )
        .unwrap();
        assert_eq!(
            scalar(&conn, "SELECT count(*) FROM import_batch_transactions"),
            0
        );
        let err = import_kind(&conn, &format!("\u{feff}{input}"), format).unwrap_err();
        assert_eq!(err.code, "conflict");
        assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 1);
        assert_eq!(scalar(&conn, "SELECT count(*) FROM import_batches"), 0);
        conn.execute_batch("UPDATE transactions SET excluded=1")
            .unwrap();
        import_kind(&conn, &input, format).unwrap();
        assert_eq!(
            scalar(&conn, "SELECT count(*) FROM transactions WHERE excluded=0"),
            1
        );
    }
}

#[test]
fn harmless_bom_memo_with_retained_id_does_not_lock_wallet() {
    let conn = fixture();
    import(&conn, "Memo,txid,date,amount\nfirst,a,2025-01-02,1").unwrap();
    conn.execute_batch(
        "UPDATE transactions SET raw_json=replace(raw_json,'Memo',char(65279)||'Memo')",
    )
    .unwrap();
    import(
        &conn,
        "Memo,txid,date,amount\nfirst,a,2025-01-02,1\nsecond,b,2025-01-03,2",
    )
    .unwrap();
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 2);
}

#[test]
fn older_descriptive_columns_do_not_require_excluding_valid_bookings() {
    for columns in [
        "Description,txid",
        "Account,txid",
        "Label,txid",
        "Memo,id",
        "Memo",
        "Wallet",
        "kind,txid",
        r#""Memo""#,
    ] {
        for has_batch in [true, false] {
            let conn = fixture();
            let id = if columns.contains(',') { ",a" } else { "" };
            let csv = format!("{columns},date,amount\nfirst{id},2025-01-02,1");
            import(&conn, &csv).unwrap();
            if !has_batch {
                conn.execute_batch("DELETE FROM import_batches").unwrap();
            }
            let heading = columns.split(',').next().unwrap();
            let raw: String = conn
                .query_row("SELECT raw_json FROM transactions", [], |row| row.get(0))
                .unwrap();
            let mut raw: Json = serde_json::from_str(&raw).unwrap();
            let object = raw.as_object_mut().unwrap();
            let name = heading.trim_matches('"');
            let cell = object.remove(name).unwrap();
            object.insert(format!("\u{feff}{heading}"), cell);
            conn.execute(
                "UPDATE transactions SET raw_json=?1,kind=NULL",
                [raw.to_string()],
            )
            .unwrap();
            import(&conn, &csv).unwrap_or_else(|e| panic!("{columns} batch={has_batch}: {e:?}"));
            assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 1);
            // Restore the old source heading in case enrichment replaced it.
            conn.execute(
                "UPDATE transactions SET excluded=1,raw_json=?1",
                [raw.to_string()],
            )
            .unwrap();
            let extra = if id.is_empty() { "" } else { ",b" };
            // An ID-less repeat may be matched by receipt instead of
            // fingerprint if the next export changes decimal padding.
            let padding = if has_batch && id.is_empty() {
                ".00"
            } else {
                ""
            };
            let result = import(
                &conn,
                &format!("{csv}{padding}\nsecond{extra},2025-01-03,2"),
            )
            .unwrap();
            assert_eq!(
                scalar(&conn, "SELECT count(*) FROM transactions WHERE excluded=1"),
                1
            );
            assert_eq!(
                scalar(
                    &conn,
                    "SELECT count(*) FROM transactions WHERE excluded=0 AND amount=200000000000"
                ),
                1
            );
            let ignored = kassiber_envelope::get(&result, "corrections_ignored").unwrap();
            assert!(
                wasabi::dump(ignored).unwrap().contains("excluded"),
                "{columns}: {result:?}"
            );
        }
    }
}

#[test]
fn wasabi_malformed_sections_cannot_clear_a_previous_inventory() {
    let conn = fixture();
    import_kind(&conn, WASABI_HISTORY, Format::Wasabi).unwrap();
    for invalid in [
        r#"{"gethistory":[],"listcoins":null}"#,
        r#"{"rpc":{"listunspentcoins":null}}"#,
        r#"{"listcoins":[null]}"#,
        r#"{"coins":[],"listcoins":null}"#,
        r#"{"listcoins":[],"responses":{"coins":[null]}}"#,
        r#"{"listcoins":{"items":[],"coins":null}}"#,
        r#"{"wallet":"x"}"#,
        r#"{"getwalletinfo":"x"}"#,
        r#"{"listcoins":{"result":[{"txid":"x","vout":0,"amount":1},false]}}"#,
        r#"{"gethistory":null}"#,
        r#"{"gethistory":["x"]}"#,
        r#"[1]"#,
        "{}",
        r#"{"foo":1}"#,
    ] {
        assert!(
            matches!(import_kind(&conn,invalid,Format::Wasabi),Err(e) if e.code=="validation"),
            "{invalid}"
        );
        assert_eq!(
            scalar(
                &conn,
                "SELECT count(*) FROM wallet_utxos WHERE spent_at IS NULL"
            ),
            1
        );
        assert_eq!(scalar(&conn, "SELECT count(*) FROM import_batches"), 1);
    }
    import_kind(&conn, r#"{"gethistory":[]}"#, Format::Wasabi).unwrap();
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM wallet_utxos WHERE spent_at IS NULL"
        ),
        1
    );
    import_kind(&conn, r#"{"listcoins":[]}"#, Format::Wasabi).unwrap();
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM wallet_utxos WHERE spent_at IS NULL"
        ),
        0
    );
}

#[test]
fn pending_wasabi_evidence_marks_a_confirmed_csv_row_for_review() {
    let conn = fixture();
    let tx = "ab".repeat(32);
    import(
        &conn,
        &format!("date,confirmed_at,txid,amount\n2025-01-02,2025-01-02,{tx},0.00012345"),
    )
    .unwrap();
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE confirmed_at IS NOT NULL"
        ),
        1
    );
    import_kind(&conn, WASABI_HISTORY, Format::Wasabi).unwrap();
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 1);
    assert_eq!(scalar(&conn,"SELECT count(*) FROM transactions WHERE confirmed_at IS NOT NULL AND kind='coinjoin' AND review_status='review'"),1);
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transaction_tags"), 3);
}

#[test]
fn stale_wasabi_history_cannot_reopen_a_confirmed_csv_row_with_a_description() {
    let conn = fixture();
    let tx = "ab".repeat(32);
    import(&conn,&format!("date,confirmed_at,txid,amount,kind,description\n2025-01-02,2025-01-02,{tx},0.00012345,deposit,original")).unwrap();
    let mined = WASABI_HISTORY
        .replace("\"amount\":12345", "\"amount\":12345,\"height\":100")
        .replace("true", "false");
    import_kind(&conn, &mined, Format::Wasabi).unwrap();
    import_kind(&conn, WASABI_HISTORY, Format::Wasabi).unwrap();
    assert_eq!(scalar(&conn,"SELECT count(*) FROM transactions WHERE review_status IS NULL AND kind='deposit' AND description='original'"),1);
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transaction_tags"), 1);
}

#[test]
fn wasabi_skip_keeps_the_fee_and_marks_the_coinjoin_without_rebooking() {
    let conn = fixture();
    let tx = "ab".repeat(32);
    import(&conn,&format!("date,confirmed_at,txid,amount,fee,kind,description\n2025-01-02,2025-01-02,{tx},0.00012345,0.00000001,deposit,original")).unwrap();
    let mined = WASABI_HISTORY.replace("\"amount\":12345", "\"amount\":12345,\"height\":100");
    import_with(
        &conn,
        &mined,
        Format::Wasabi,
        "Source",
        Some(ChangedRows::Skip),
    )
    .unwrap();
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 1);
    assert_eq!(scalar(&conn,"SELECT count(*) FROM transactions WHERE fee=1000 AND kind='deposit' AND review_status='review'"),1);
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transaction_tags"), 3);
}

#[test]
fn skipped_confirmed_wasabi_correction_blocks_a_stale_coinjoin_hint() {
    let conn = fixture();
    let tx = "ab".repeat(32);
    let csv = format!("date,confirmed_at,txid,amount,fee,kind,description\n2025-01-02,2025-01-02,{tx},0.00012345,0.00000001,deposit,original");
    import(&conn, &csv).unwrap();
    let mined = WASABI_HISTORY
        .replace("\"amount\":12345", "\"amount\":12345,\"height\":100")
        .replace("true", "false");
    for snapshot in [mined.as_str(), WASABI_HISTORY] {
        import_with(
            &conn,
            snapshot,
            Format::Wasabi,
            "Source",
            Some(ChangedRows::Skip),
        )
        .unwrap();
    }
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 1);
    assert_eq!(scalar(&conn,"SELECT count(*) FROM transactions WHERE fee=1000 AND kind='deposit' AND review_status IS NULL AND coalesce(note,'')=''"),1);
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transaction_tags"), 1);
    // Keeping a later correction cannot clear a review the owner still needs.
    let confirmed_coinjoin = mined.replace("false", "true");
    for snapshot in [confirmed_coinjoin.as_str(), mined.as_str()] {
        import_with(
            &conn,
            snapshot,
            Format::Wasabi,
            "Source",
            Some(ChangedRows::Skip),
        )
        .unwrap();
    }
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE review_status='review'"
        ),
        1
    );
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transaction_tags"), 3);
}

#[test]
fn blank_spacers_do_not_hide_data_or_change_import_identity() {
    let conn = fixture();
    import(
        &conn,
        "date,txid,direction,asset,amount,,,\n2025-01-01,a,inbound,BTC,1,,,",
    )
    .unwrap();
    import(
        &conn,
        "date, ,txid,,direction,asset,amount\n2025-01-01,,a,,inbound,BTC,1",
    )
    .unwrap();
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 1);
    assert!(csv::rows("date,amount,,,\n2025-01-01,1,,hidden,").is_err());
}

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
        (r#""Mempool""#, false),
        (r#""Unknown""#, false),
        (r#""608500""#, true),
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
fn wasabi_rpc_result_imports_once_and_errors_never_look_like_empty_wallets() {
    let conn = fixture();
    for invalid in [
        r#"{"WalletName":"private-value","HdPubKeys":[],"MinGapLimit":21}"#,
        r#"{"error":{"message":"private-value"},"result":null}"#,
        r#"{"rpc":{"gethistory":{"error":{"message":"private-value"},"result":[]}}}"#,
        r#"{"gethistory":{"result":null}}"#,
        r#"{"result":[{"txid":"private-value","index":1,"amount":12}]}"#,
    ] {
        let error = import_kind(&conn, invalid, Format::Wasabi).unwrap_err();
        assert_eq!(error.code, "validation");
        assert!(!format!("{error:?}").contains("private-value"));
    }
    assert_eq!(scalar(&conn, "SELECT count(*) FROM import_batches"), 0);
    let response = format!(
        r#"{{"jsonrpc":"2.0","id":1,"result":[{{"tx":"{}","datetime":1576568069,"height":3,"amount":12345}}]}}"#,
        "aa".repeat(32)
    );
    import_kind(&conn, &response, Format::Wasabi).unwrap();
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 1);
    let bundle = response.replace("result", "gethistory");
    let with_error = |name| {
        bundle.replace(
            r#""id":1"#,
            &format!(r#""{name}":{{"error":{{"message":"private-value"}}}}"#),
        )
    };
    assert!(import_kind(&conn, &with_error("listcoins"), Format::Wasabi).is_err());
    let outcome = import_kind(&conn, &with_error("getwalletinfo"), Format::Wasabi).unwrap();
    assert_eq!(
        kassiber_envelope::get(&outcome, "wasabi_wallet_info_unavailable"),
        Some(&Py::Bool(true))
    );
    assert!(!format!("{outcome:?}").contains("private-value"));
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 1);
}

#[test]
fn wasabi_confirmation_advances_height_and_stale_snapshots_cannot_revert_it() {
    let conn = fixture();
    let pending = format!(
        r#"{{"gethistory":[{{"tx":"{}","datetime":1576568069,"height":2147483646,"amount":12345,"islikelycoinjoin":true}}]}}"#,
        "aa".repeat(32)
    );
    let mined = pending
        .replace("2147483646", "608500")
        .replace("true", "false");
    for snapshot in [&pending, &mined, &pending] {
        import_kind(&conn, snapshot, Format::Wasabi).unwrap();
    }
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 1);
    let correct = || {
        scalar(&conn,"SELECT count(*) FROM transactions WHERE confirmed_at IS NOT NULL AND json_extract(raw_json,'$.height')=608500 AND kind='deposit' AND review_status IS NULL")
    };
    assert_eq!(correct(), 1);
    conn.execute_batch("UPDATE transactions SET raw_json=json_set(raw_json,'$.height',2147483646)")
        .unwrap();
    import_kind(&conn, &mined, Format::Wasabi).unwrap();
    assert_eq!(correct(), 1);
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
