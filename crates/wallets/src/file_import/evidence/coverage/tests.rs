use super::*;

#[test]
fn every_sample_preserves_all_records_including_repeated_ones() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/exchanges/samples");
    let mut count = 0;
    for provider in std::fs::read_dir(dir).unwrap().flatten() {
        let path = provider.path();
        if !path.is_dir() {
            continue;
        }
        let format = if provider.file_name() == "bitpanda" {
            Format::Bitpanda
        } else {
            Format::Csv
        };
        for sample in std::fs::read_dir(path).unwrap().flatten() {
            let path = sample.path();
            if path.extension().is_none_or(|s| s != "csv") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let text = text.trim_end_matches(['\r', '\n']);
            let last = text.lines().last().unwrap();
            let extended = format!("{text}\n{last}\n");
            let read =
                |s: &str| Table::read(s.as_bytes(), format).unwrap_or_else(|| panic!("{path:?}"));
            let (small, large) = (read(text), read(&extended));
            assert!(large.covers(&small), "{path:?}");
            assert!(!small.covers(&large), "{path:?}");
            count += 1;
        }
    }
    assert!(count >= 131, "only tested {count} examples");
}

#[test]
fn whole_fields_not_physical_lines_counts_or_ids() {
    let read = |s: &str| Table::read(s.as_bytes(), Format::Csv).unwrap();
    let a = read("id,note\n1,\"a\n2,b\"\n3, x\n3, x");
    assert!(read("id,note\n3, x\n1,\"a\n2,b\"\n3, x\n4,more").covers(&a));
    for text in [
        "id,note\n1,a\n2,b\n3, x\n3, x",
        "id,note\n1,\"a\n2,b\"\n3, x\n4,more",
        "id,note\n1,\"a\n2,b\"\n3, x\n3,x",
        "id,other\n1,\"a\n2,b\"\n3, x\n3, x",
    ] {
        assert!(!read(text).covers(&a), "{text}");
    }
    assert!(Table::read(b"id,note\na,\"unfinished", Format::Csv).is_none());
    assert!(!read("a,b\na,bc\n2,d").covers(&read("a,b\nab,c")));
    let report = read("Account A\r\nid,qty\r\n1,2\r\n");
    assert!(read("Account A\nid,qty\n1,2\n3,4").covers(&report));
    assert!(!read("Account B\nid,qty\n1,2\n3,4").covers(&report));
    let bitpanda =
        include_str!("../../../../../../docs/exchanges/samples/bitpanda/transactions.csv");
    let read = |s: &str| Table::read(s.as_bytes(), Format::Bitpanda).unwrap();
    assert!(!read(&bitpanda.replace("SAMPLE PERSON", "OTHER")).covers(&read(bitpanda)));
}

#[test]
fn archived_workbook_screens_decoded_text_in_unused_sheets() {
    let book = kassiber_test_support::xlsx::workbook(&[
        ("Sheet", &[&["id", "amount"], &["a", "1"]]),
        ("Notes", &[&["memo"]]),
    ]);
    assert!(safe_original(&book));
    let mut parts = ledger::xlsx::unpack(book).unwrap();
    let xml = parts.get_mut("xl/sharedStrings.xml").unwrap();
    let encoded = format!("ca&#115;huB{}", "x".repeat(48));
    *xml = std::str::from_utf8(xml)
        .unwrap()
        .replace("memo", &encoded)
        .into_bytes();
    let bytes = kassiber_xlsx::archive(&parts.into_iter().collect::<Vec<_>>()).unwrap();
    let parsed = workbook::Workbook::spreadsheet_bytes(bytes.clone(), ".xlsx".into()).unwrap();
    assert!(ecash::without_tokens(&parsed.sheets[1].cell(1, 1).unwrap().text).is_some());
    assert!(!safe_original(&bytes));
}

#[test]
fn workbook_needs_every_sheet_and_archives_need_every_report() {
    let book = |more: bool, other: &str| {
        let first = &[&["id", "value"][..], &["a", "1"], &["b", "2"]];
        let xlsx = kassiber_test_support::xlsx::workbook(&[
            ("Sheet", &first[..if more { 3 } else { 2 }]),
            ("Other", &[&[other]]),
        ]);
        Contents::read(&xlsx, Format::Ledger).unwrap()
    };
    let old = book(false, "memo");
    assert!(book(true, "memo").covers(&old));
    assert!(!book(true, "edit").covers(&old));
    assert!(!old.covers(&book(true, "memo")));
    let reports = |s: &str, second: bool| {
        let mut files = vec![("a.csv".into(), s.as_bytes().to_vec())];
        if second {
            files.push(("b.csv".into(), b"id,qty\n1,2".to_vec()));
        }
        Contents::read(&kassiber_xlsx::archive(&files).unwrap(), Format::Bitfinex).unwrap()
    };
    let old = reports("id,qty\n1,1", true);
    assert!(reports("id,qty\n1,1\n2,2", true).covers(&old));
    assert!(!reports("id,qty\n1,1\n2,2", false).covers(&old));
    assert!(!reports("id,qty\n1,9\n2,2", true).covers(&old));
}

#[test]
fn direct_csv_import_keeps_shared_bytes_until_the_last_wallet_is_covered() {
    use crate::file_import::tests::{fixture_codec, import_into, scalar};
    let conn = fixture_codec(true);
    conn.execute_batch(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
        VALUES ('other','ws','p','Second','custom','{}','2025')",
    )
    .unwrap();
    let first = "date,txid,direction,asset,amount,fee,kind\n2025-01-01,a,in,BTC,0.1,0,\n";
    let next = format!("{first}2025-01-02,b,in,BTC,0.2,0,\n");
    let apply = |wallet, body: &str| import_into(&conn, body, Format::Csv, wallet).unwrap();
    apply("Source", first);
    apply("Second", first);
    let count = || scalar(&conn, "SELECT count(*) FROM import_originals");
    assert_eq!(count(), 1);
    apply("Source", &next);
    assert_eq!(count(), 2);
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM import_sources s JOIN import_batches b ON b.id=s.batch_id
         WHERE b.wallet_id='other' AND s.sha256=b.file_sha256"
        ),
        1
    );
    apply("Second", &next);
    assert_eq!(count(), 1);
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 4);
}

#[test]
fn direct_import_rolls_back_the_whole_replacement_on_a_storage_error() {
    use crate::file_import::tests::{fixture_codec, import_into, scalar};
    let conn = fixture_codec(true);
    let first = "date,txid,direction,asset,amount,fee,kind\n2025-01-01,a,in,BTC,0.1,0,\n";
    import_into(&conn, first, Format::Csv, "Source").unwrap();
    conn.execute_batch(
        "CREATE TRIGGER reject_cleanup BEFORE DELETE ON import_originals
        BEGIN SELECT RAISE(ABORT,'disk error'); END;",
    )
    .unwrap();
    let next = format!("{first}2025-01-02,b,in,BTC,0.2,0,\n");
    assert!(import_into(&conn, &next, Format::Csv, "Source").is_err());
    for name in [
        "transactions",
        "import_originals",
        "import_batches",
        "import_sources",
        "import_evidence_links",
    ] {
        assert_eq!(
            scalar(&conn, &format!("SELECT count(*) FROM {name}")),
            1,
            "{name}"
        );
    }
    let bytes: Vec<u8> = conn
        .query_row("SELECT content FROM import_originals", [], |row| row.get(0))
        .unwrap();
    assert_eq!(bytes, first.as_bytes());
}
