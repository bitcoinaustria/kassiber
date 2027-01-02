use super::*;
use std::fs;

#[path = "providers.rs"]
mod providers;

#[test]
fn planned_twins_distinguish_ledger_accounts_in_one_wallet() {
    use crate::file_import::tests::{fixture, import_into};
    let row = format!("2025-01-02T10:00:00Z,BTC,IN,0.10,0,{}", "a".repeat(64));
    let csv = format!("Operation Date,Currency Ticker,Operation Type,Operation Amount,Operation Fees,Operation Hash,Account Name\n{row},A\n{row},B\n");
    let load = || {
        let conn = fixture();
        import_into(&conn, &csv, Format::LedgerLive, "Source").unwrap();
        let id: String = conn.query_row(
            r#"SELECT id FROM transactions WHERE json_extract(raw_json,'$."Account Name"')='B'"#,
            [], |r| r.get(0)).unwrap();
        (conn, id)
    };
    let (trial, id) = load();
    let twin = same::Twin::of(&trial, &id).unwrap();
    let (book, actual) = load();
    let mut taken = Default::default();
    assert_eq!(twin.find(&book, "p", &mut taken).unwrap(), Some(actual));
    assert_eq!(twin.find(&book, "p", &mut taken).unwrap(), None);
}

#[test]
fn amount_lookup_finds_the_largest_supported_quantity() {
    let movement =
        |amount| same::Movement::new(0, "ETH".into(), "inbound".into(), [amount, 0], "deposit");
    let mut lookup = same::Lookup::default();
    lookup.add(0, &movement(1));
    lookup.add(1, &movement(i64::MAX - 1));
    lookup.add(2, &movement(i64::MAX));
    assert_eq!(lookup.near(&movement(i64::MAX), "inbound"), [1, 2].into());
}

impl Candidate {
    /// The rows an import would store.
    fn stored(&self) -> usize {
        self.reading.as_ref().map_or(0, |read| read.records.len())
    }
}

struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        let root = kassiber_paths::canonicalize(&std::env::temp_dir())
            .unwrap()
            .join(format!("inbox-test-{}", getrandom::u64().unwrap()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn put(&self, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const STAMP: &str = "ID,Account,Type,Subtype,Datetime,Amount,Amount currency,Value,Value currency,Rate,Rate currency,Fee,Fee currency,Order ID\n1,private-account,Market,Buy,2024-01-02T10:00:00Z,0.02,BTC,600.00,EUR,30000.00,EUR,,,9001\n";
const CT: &str = "Type,Buy Amount,Buy Currency,Sell Amount,Sell Currency,Fee,Fee Currency,Date,Tx-ID,Comment\nTrade,0.01,BTC,200,EUR,,,2023-04-04,,private-comment\n";
const BP: &str = "Date (UTC),Integration Name,Label,Outgoing Asset,Outgoing Amount,Incoming Asset,Incoming Amount,Fee Asset,Fee Amount,Comments,Trx. ID\n2024-01-02,Bitstamp,Trade,EUR,600,BTC,0.02,,,,1\n2023-04-04,Manual,Trade,EUR,200,BTC,0.01,,,,\n";
const PUBLIC: &str = "wpkh(xpub6CFtfy4QXsEUW5CtgE7mZe1Lvs15Yw7ctjdyaDRy89JdhtyM1wFf8uY2BdyJ3JmAFfrHdw77hEit1ebVXxB2dytGAvq9mmQJ2c83G1q8P7A/0/*)";
const WORDS: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

#[test]
fn wasabi_history_joins_the_plan_and_never_projects_payload() {
    let folder = Folder::new();
    let row = format!(
        r#"[{{"tx":"{}","datetime":1576568069,"amount":12345,"height":1,"label":"confidential"}}]"#,
        "aa".repeat(32)
    );
    folder.put("a", format!(r#"{{"gethistory":{row}}}"#));
    folder.put("b", format!(r#"{{"result":{row}}}"#));
    folder.put("c", row);
    folder.put("d", r#"{"HdPubKeys":[],"EncryptedSecret":"confidential"}"#);
    folder.put("e", r#"{"result":[{"txid":"x","index":0,"amount":1}]}"#);
    let result = preview(std::slice::from_ref(&folder.0));
    assert!(!result.to_string().contains("confidential"));
    let files = &result["files"];
    for i in 0..3 {
        assert_eq!(files[i]["format"], "wasabi_bundle");
        assert_eq!(files[i]["status"], "ready", "{result}");
        assert_eq!(files[i]["rows"], 1);
    }
    assert_eq!(files[3]["reason"], "private_material");
    assert_ne!(files[4]["format"], "wasabi_bundle");
}

#[test]
fn offline_folder_is_ordered_private_and_bound_to_the_reviewed_bytes() {
    let folder = Folder::new();
    folder.put("c-tax.pdf", BP);
    folder.put("b-copy", STAMP);
    folder.put("d-backup.csv", [255, 0, 9]);
    let first = folder.put("a-private.csv", STAMP);
    folder.put("e-other", CT);
    let paths = std::slice::from_ref(&folder.0);
    let result = preview(paths);
    let rows = &result["files"];
    assert_eq!(rows[0]["format"], "bitstamp_csv");
    assert_eq!(rows[0]["status"], "ready");
    assert_eq!(
        rows[1],
        json!({"index":2,"status":"duplicate","reason":"identical","duplicate_of":1,"format":"bitstamp_csv","rows":1})
    );
    assert_eq!(rows[2]["format"], "blockpit_csv");
    assert_eq!(rows[2]["status"], "ready");
    assert_eq!(rows[2]["rows"], 2);
    assert_eq!(rows[3]["reason"], "opaque_backup");
    assert_eq!(rows[4]["format"], "cointracking_csv");
    assert_eq!(rows[4]["status"], "ready");
    assert_eq!(result["truncated"], false);
    assert!(!result.to_string().contains("private"));
    assert!(!result.to_string().contains("inbox-test"));
    fs::write(first, STAMP.replace("600", "601")).unwrap();
    assert_ne!(preview(paths)["files"][0]["digest"], rows[0]["digest"]);
}

#[test]
fn import_run_records_the_screened_bytes_even_if_the_path_disappears() {
    use super::super as import;

    let dir = Folder::new();
    let path = dir.put("export", CT);
    let captured = Scan::run(std::slice::from_ref(&dir.0), true)
        .batch
        .unwrap()
        .remove(&1)
        .unwrap();
    // Simulate the path disappearing after the confirmation scan.
    fs::remove_file(&path).unwrap();
    let conn = import::tests::fixture();
    conn.execute("UPDATE profiles SET fiat_currency='EUR' WHERE id='p'", [])
        .unwrap();
    conn.execute(
        "UPDATE wallets SET kind='cointracking' WHERE id='wallet'",
        [],
    )
    .unwrap();
    import::run(
        &conn,
        import::Request {
            profile_id: "p".into(),
            wallet: "Source".into(),
            file: path.to_str().unwrap().into(),
            format: captured.format,
            mode: None,
            companion: None,
            timezone: None,
            changed_rows: None,
            amount_includes_fee: None,
        },
        None,
        &ledger::Table::default(),
        import::Input::Reviewed(&captured),
        None,
    )
    .unwrap();
    let run: (String, i64, i64) = conn
        .query_row(
            "SELECT file_sha256,file_size,rows_inserted FROM import_batches",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(run, (import::sha256_hex(CT.as_bytes()), CT.len() as i64, 1));
}

#[test]
fn malformed_signatures_and_colliding_columns_never_enter_a_smart_import_batch() {
    let dir = Folder::new();
    for original in [CT, STAMP, BP] {
        let (header, rows) = original.split_once('\n').unwrap();
        let first = header.split(',').next().unwrap().to_lowercase();
        let mut duplicate = format!("{header}, {first} \n");
        for row in rows.lines() {
            duplicate.push_str(&format!("{row},other\n"));
        }
        let paths = [
            dir.put("bad-signature", format!("\u{feff}\u{feff}{original}")),
            dir.put("duplicate-column", duplicate),
        ];
        let scan = Scan::run(&paths, true);
        assert_eq!(scan.files[0]["status"], "blocked");
        assert_ne!(scan.files[1]["status"], "ready");
        assert!(scan.batch.unwrap().is_empty());
    }
}

#[test]
fn identical_validated_tables_ignore_transport_differences_but_keep_the_original_binding() {
    let dir = Folder::new();
    for original in [CT, STAMP, BP] {
        let copy = format!("\u{feff}{}", original.replace('\n', "\r\n"));
        let paths = [dir.put("original", original), dir.put("copy", &copy)];
        for order in [
            [paths[0].clone(), paths[1].clone()],
            [paths[1].clone(), paths[0].clone()],
        ] {
            let result = preview(&order);
            let rows = &result["files"];
            assert_eq!(rows[0]["status"], "ready");
            assert_eq!(rows[1]["duplicate_of"], 1);
            assert!(rows[1].get("digest").is_none());
            assert!(rows[0].get("overlaps").is_none());
            let second = preview(&order[1..]);
            assert_ne!(rows[0]["digest"], second["files"][0]["digest"]);
        }
    }
}

#[test]
fn overlap_references_follow_the_direct_copy_without_renumbering_files() {
    let folder = Folder::new();
    folder.put("a", STAMP);
    folder.put("b", BP.replace("2024-01-02,", "2024-01-02T10:00:00Z,"));
    let direct = folder.put("c", STAMP);
    let result = preview(&[folder.0.clone(), direct]);
    let rows = &result["files"];
    for i in [0, 2] {
        assert_eq!(rows[i]["duplicate_of"], 4);
        assert!(rows[i].get("overlaps").is_none());
        assert!(rows[i].get("coverage").is_none());
    }
    assert_eq!(rows[1]["overlaps"][0]["index"], 4);
    assert_eq!(rows[3]["overlaps"][0]["index"], 2);
    assert_eq!(rows[3]["suggested_source"], 2);
}

#[test]
fn ties_and_partially_overlapping_exports_keep_all_choices_open() {
    let folder = Folder::new();
    let a = folder.put("first.csv", CT);
    let b = folder.put(
        "second.csv",
        CT.replace("private-comment", "different note"),
    );
    let tied = preview(&[a.clone(), b]);
    assert_eq!(tied["files"][0]["overlaps"][0]["matches"], 1);
    let c = folder.put("more.csv", BP);
    let d = folder.put("partial.csv", BP.replace("2023-04-04", "2022-01-01"));
    let partial = preview(&[a, c, d]);
    assert_eq!(partial["files"][1]["overlaps"].as_array().unwrap().len(), 2);
    for result in [tied, partial] {
        assert_eq!(result["truncated"], false);
        for item in result["files"].as_array().unwrap() {
            assert_eq!(item["status"], "ready");
            assert!(item.get("suggested_source").is_none());
        }
    }
}

#[test]
fn signing_material_is_never_an_import_candidate() {
    let key = [&[0x04, 0x88, 0xad, 0xe4][..], &[0; 41], &[0], &[7; 32]].concat();
    let extended = bitcoin::base58::encode_check(&key);
    let wif = bitcoin::base58::encode_check(&[&[0x80][..], &[7; 32], &[1]].concat());
    let nostr = format!("nsec1{}", "q".repeat(58));
    let bip38 = format!("6P{}", "R".repeat(56));
    for secret in [WORDS, &extended, &extended[..60], &wif, &nostr, &bip38] {
        let value = CT.replace("private-comment", secret);
        let item = detect::classify(value.as_bytes());
        assert_eq!(item.reason, "private_material", "{secret}");
        assert!(item.reading.is_none() && item.text.is_none() && item.table.is_none());
        let sheet = kassiber_test_support::xlsx::workbook(&[("Notes", &[&["Comment"], &[secret]])]);
        assert_eq!(detect::classify(&sheet).reason, "private_material");
    }
    // A note that only talks about a secret holds none, and a column of
    // ordinary words is no recovery phrase.
    let many = CT.lines().nth(1).unwrap();
    let many: Vec<_> = (0..14)
        .map(|_| many.replace("private-comment", "trade"))
        .collect();
    for note in [
        "password",
        "Seed phrase backup",
        "API_KEY=SENSITIVE",
        "xprv-test",
    ] {
        let value = CT.replace("private-comment", note);
        assert_eq!(detect::classify(value.as_bytes()).status, "ready", "{note}");
    }
    let value = format!("{}\n{}\n", CT.lines().next().unwrap(), many.join("\n"));
    assert_eq!(detect::classify(value.as_bytes()).status, "ready");
    let words = "trade\n".repeat(30);
    assert_ne!(detect::classify(words.as_bytes()).status, "blocked");
    let folder = Folder::new();
    folder.put("public", PUBLIC);
    folder.put("secret", format!("{PUBLIC}\n{WORDS}"));
    let paths = std::slice::from_ref(&folder.0);
    let result = preview(paths);
    // Only public keys: it opens its own review and never joins a plan.
    assert_eq!(result["files"][0]["reason"], "wallet_export");
    assert_eq!(result["files"][1]["status"], "blocked");
    assert!(result["files"][1].get("digest").is_none());
    for marker in ["xpub", "abandon"] {
        assert!(!result.to_string().contains(marker));
    }
}

#[test]
fn a_wallet_export_opens_its_review_once_and_never_with_private_keys() {
    let folder = Folder::new();
    let export = folder.put("a", format!("# Receive and change\n{PUBLIC}\n"));
    folder.put(
        "b",
        json!({"descriptor":PUBLIC,"label":"private-label"}).to_string(),
    );
    folder.put("c", json!({"descriptor":PUBLIC,"seed":WORDS}).to_string());
    folder.put("d", PUBLIC.replace("xpub", "xprv"));
    folder.put("e", format!("{PUBLIC}\nnot a wallet line"));
    let paths = std::slice::from_ref(&folder.0);
    let result = preview(paths);
    let files = &result["files"];
    assert_eq!(files[0]["format"], "wallet_export", "{result}");
    assert_eq!(files[0]["status"], "needs_input");
    // The same accounts in another layout are the same wallet.
    assert_eq!(files[1]["duplicate_of"], 1);
    assert!(files[1].get("digest").is_none());
    for i in 2..4 {
        assert_eq!(files[i]["reason"], "private_material", "{i}");
        assert!(files[i].get("digest").is_none());
    }
    // Public, but no wallet export the setup could read.
    assert_eq!(files[4]["status"], "unsupported");
    assert!(files[4].get("digest").is_none());
    for marker in ["xpub", "xprv", "abandon", "private-label"] {
        assert!(!result.to_string().contains(marker));
    }
    let digest = files[0]["digest"].as_str().unwrap();
    let source = reviewed_source(paths, 1, digest).ok().unwrap();
    assert_eq!((source.format, &source.path), ("wallet_export", &export));
    assert!(reviewed_source(paths, 2, digest).is_err());
    fs::write(&export, format!("{PUBLIC}\n")).unwrap();
    assert!(reviewed_source(paths, 1, digest).is_err());
}

#[test]
fn an_empty_private_field_is_no_key_and_any_value_in_it_still_blocks() {
    let export = |field: &str, value: &str| {
        let text = format!(r#"{{"descriptor":"{PUBLIC}","{field}" : {value},"label":"x"}}"#);
        detect::classify(text.as_bytes())
    };
    for field in ["xprv", "seed", "passphrase", "private_key", "mnemonic"] {
        for empty in ["null", r#""""#] {
            assert_eq!(export(field, empty).reason, "wallet_export", "{field}");
        }
        let words = format!(r#""{WORDS}""#);
        for value in [
            words.as_str(),
            r#"" ""#,
            r#""x""#,
            "0",
            "false",
            "[]",
            "{}",
            // A later empty copy of the field does not take the value back.
            r#""x","seed":null"#,
            r#""" "x""#,
        ] {
            let item = export(field, value);
            assert_eq!(item.reason, "private_material", "{field}: {value}");
        }
    }
    let huge = json!({"descriptor":PUBLIC,"label":"x ".repeat(200_000)}).to_string();
    assert_eq!(detect::classify(huge.as_bytes()).status, "blocked");
}

#[test]
fn a_latin1_file_is_only_ever_a_screened_bank_statement() {
    let latin1 = |text: &str| -> Vec<u8> { text.chars().map(|c| c as u8).collect() };
    let statement = "Buchungstag;Betrag;Währung;Verwendungszweck\n01.02.2024;-50,00;EUR;Kauf\n";
    let item = detect::classify(&latin1(statement));
    assert_eq!((item.format, item.status), ("bank_csv", "needs_input"));
    for text in [
        statement.replace("Kauf", WORDS),
        statement.replace("Kauf", "\0"),
        STAMP.replace("private-account", "Börse"),
        format!("# für mich\n{PUBLIC}"),
    ] {
        assert_eq!(detect::classify(&latin1(&text)).status, "blocked", "{text}");
    }
}

#[test]
fn an_export_for_another_test_network_never_hides_the_one_this_book_can_read() {
    let mut key = bitcoin::base58::decode_check(&PUBLIC[5..116]).unwrap();
    key[..4].copy_from_slice(&0x043587cfu32.to_be_bytes());
    let policy = format!("wpkh({}/0/*)", bitcoin::base58::encode_check(&key));
    let folder = Folder::new();
    for (name, network) in [("a", "test"), ("b", "signet"), ("c", "signet")] {
        let export = json!({"descriptor":policy,"network":network,"label":name});
        folder.put(name, export.to_string());
    }
    let paths = std::slice::from_ref(&folder.0);
    let result = preview(paths);
    let files = &result["files"];
    for i in [0, 1] {
        assert_eq!(files[i]["status"], "needs_input", "{result}");
        let digest = files[i]["digest"].as_str().unwrap();
        assert!(reviewed_source(paths, i + 1, digest).is_ok());
    }
    assert_eq!(files[2]["duplicate_of"], 2);
}

#[test]
fn every_readable_file_is_handed_over_only_as_reviewed() {
    let folder = Folder::new();
    let statement = "Booking Date;Amount;Currency;Description\n2024-01-01;-50.00;EUR;example\n";
    folder.put("bank.csv", statement);
    folder.put("trades.csv", STAMP);
    let paths = std::slice::from_ref(&folder.0);
    let result = preview(paths);
    let digest = |i: usize| result["files"][i]["digest"].as_str().unwrap();
    let source = reviewed_source(paths, 1, digest(0)).ok().unwrap();
    assert_eq!(source.format, "bank_csv");
    assert_eq!(&source.bytes[..], statement.as_bytes());
    // The manual setup opens any other file of the preview the same way, and
    // refuses it under another file's digest or once it changed.
    assert_eq!(result["files"][1]["status"], "ready");
    let trades = reviewed_source(paths, 2, digest(1)).ok().unwrap();
    assert!(!trades.is_statement());
    assert_eq!(&trades.bytes[..], STAMP.as_bytes());
    assert!(reviewed_source(paths, 2, digest(0)).is_err());
    folder.put("trades.csv", STAMP.replace("600.00", "601.00"));
    assert!(reviewed_source(paths, 2, digest(1)).is_err());
}

#[test]
fn sparrows_own_wallet_files_only_lead_to_an_export() {
    use bitcoin::base64::{engine::general_purpose::STANDARD, Engine};
    let folder = Folder::new();
    let old = json!({"policyType":"SINGLE","scriptType":"P2WPKH","keystores":[{"seed":WORDS}]});
    for (name, bytes) in [
        ("a", b"H2encrypt\n12345678SPRW1\n0123456789abcdef".to_vec()),
        ("b.mv.db", b"H:2,block:2,blockSize:1000,format:3\0".to_vec()),
        ("c", STANDARD.encode(b"SPRW10123456789abcdef").into_bytes()),
        ("d.json", old.to_string().into_bytes()),
        // Another program's database.
        ("e.db", b"H:2,block:2,blockSize:1000,format:3\0".to_vec()),
    ] {
        folder.put(name, bytes);
    }
    let paths = std::slice::from_ref(&folder.0);
    let result = preview(paths);
    for i in 0..4 {
        let row = &result["files"][i];
        assert_eq!(row["format"], "sparrow_wallet", "{i}");
        assert_eq!(row["reason"], "own_wallet_file");
        assert!(row.get("digest").is_none());
    }
    assert_ne!(result["files"][4]["format"], "sparrow_wallet");
    assert!(!result.to_string().contains("abandon"));
}

#[test]
fn evidence_and_unfamiliar_sheets_are_only_routing_hints() {
    let statement = r#"<Document xmlns="urn:iso:std:iso:20022:tech:xsd:camt.053.001.02"><BkToCstmrStmt/></Document>"#;
    for (input, format) in [
        (
            "{\"type\":\"tx\",\"ref\":\"example\",\"label\":\"private\"}",
            "bip329",
        ),
        (
            "Booking Date;Amount;Description\n2024-01-01;50;example",
            "bank_csv",
        ),
        (statement, "camt053"),
        ("%PDF-1.6", "document"),
        ("Date,Amount,Custom\n2025-01-01,2,example", "generic_ledger"),
        (
            "Handels-ID,Datum/Zeit,Käufer-Kaution,Verkäufer-Kaution\n1,2,3,4",
            "bisq_csv",
        ),
    ] {
        let item = detect::classify(input.as_bytes());
        assert_eq!((item.format, item.status), (format, "needs_input"));
    }
    assert_eq!(
        detect::classify(b"PK\x03\x04garbage").reason,
        "unsupported_archive"
    );
    assert_eq!(detect::classify(b"random").status, "unsupported");
    let book = kassiber_test_support::xlsx::journal_workbook();
    assert_eq!(detect::classify(&book).reason, "map_columns");
    let book = kassiber_test_support::xlsx::workbook(&[("Sheet", &[&[WORDS]])]);
    assert_eq!(detect::classify(&book).status, "blocked");
}

#[test]
fn a_bad_coin_cannot_turn_a_mixed_book_into_bitcoin_only() {
    let extra = "Trade,0.12,ETH,180,EUR,,,2023-04-05,,\n";
    let good = format!("{CT}{extra}");
    assert_eq!(detect::classify(good.as_bytes()).stored(), 2);
    let broken = format!("{good}Trade,0.123456789012,DOGE,20,EUR,,,2023-04-06,,\n");
    let item = detect::classify(broken.as_bytes());
    assert_eq!(item.status, "needs_input");
    assert_eq!(item.stored(), 0);
    assert_eq!(item.issue.unwrap().0, Some(3));
    let readable = detect::classify_readable(broken.as_bytes());
    assert_eq!(readable.stored(), 2);
    assert!(readable.crypto);
}

#[test]
fn mixed_assets_infer_crypto_history_and_unreadable_rows_are_named() {
    let mixed = CT.replace("BTC", "ETH");
    assert_eq!(detect::classify(mixed.as_bytes()).reason, "crypto_history");
    // Another account name, delimiter, blank lines, blank extra cells or a
    // title above the table change no value.
    for value in [
        STAMP.replace("private-account", ""),
        STAMP.replace(',', ";"),
        STAMP.replace("9001\n", "9001,,\n"),
        format!("\n{}\n\n", STAMP.replace("9001\n", "9001\n,,,,,,,,,,,,,\n")),
        format!("Account history\nPrepared for a customer\n{STAMP}"),
        CT.replace("private-comment", "\"two\nlines, one cell\""),
    ] {
        let item = detect::classify(value.as_bytes());
        assert_eq!((item.status, item.rows), ("ready", Some(1)), "{value}");
        assert_eq!(item.stored(), 1);
    }
    let second = STAMP.lines().nth(1).unwrap();
    let after = |row: &str| format!("{STAMP}{row}\n");
    let empty = detect::classify(CT.lines().next().unwrap().as_bytes());
    assert_eq!(
        (empty.status, empty.reason, empty.rows),
        ("skipped", "empty", Some(0))
    );
    for (value, issue) in [
        (CT.replace("private-comment", "a,b"), (Some(1), "columns")),
        (CT.replace("0.01", "invalid"), (Some(1), "amount")),
        (after(&second.replace(",,,9001", "")), (Some(2), "columns")),
        (
            after(&second.replace("0.02,", "0.0x,").replacen('1', "2", 1)),
            (Some(2), "amount"),
        ),
        (
            after(
                &second
                    .replace("2024-01-02T", "2024-13-02T")
                    .replacen('1', "2", 1),
            ),
            (Some(2), "date"),
        ),
    ] {
        let item = detect::classify(value.as_bytes());
        assert_eq!(item.status, "needs_input", "{value}");
        assert_eq!(item.issue, Some(issue), "{value}");
        assert!(item.reading.is_none());
    }
    for value in [
        CT.replace("Comment", "Type"),
        CT.replace("private-comment", "\"unfinished"),
        CT.replace("private-comment", "\"quoted\"trailing"),
    ] {
        assert_eq!(detect::classify(value.as_bytes()).status, "needs_input");
    }
    assert_eq!(
        detect::classify("a,".repeat(MAX_COLUMNS + 2).as_bytes()).reason,
        "limit"
    );
}

#[test]
fn out_of_range_bitcoin_cannot_be_selected_even_with_the_correct_digest() {
    let folder = Folder::new();
    let csv = "Type,Buy Amount,Buy Currency,Sell Amount,Sell Currency,Date\nDeposit,100000000,BTC,,,2024-01-01\n";
    let paths = [folder.put("history.csv", csv)];
    let result = preview(&paths);
    let row = &result["files"][0];
    assert_eq!(row["format"], "cointracking_csv");
    assert_eq!(row["status"], "needs_input");
    assert_eq!(row["reason"], "review_rows");
    assert_eq!(row["detail"], json!({"row":1,"reason":"amount"}));
    let scan = Scan::run(&paths, true);
    assert!(scan.batch.unwrap().is_empty());
    assert_eq!(result["truncated"], false);
}

#[test]
fn paths_and_walk_are_bounded() {
    let folder = Folder::new();
    let large = folder.put("huge", []);
    fs::OpenOptions::new()
        .write(true)
        .open(&large)
        .unwrap()
        .set_len(MAX_FILE + 1)
        .unwrap();
    assert_eq!(preview(&[large])["files"][0]["reason"], "limit");
    let mut nested = folder.0.clone();
    for _ in 0..MAX_DEPTH {
        nested.push("nested");
        fs::create_dir(&nested).unwrap();
    }
    let result = preview(std::slice::from_ref(&folder.0));
    assert_eq!(result["truncated"], true);
    assert_eq!(
        preview(&vec![PathBuf::new(); MAX_ENTRIES + 1])["files"]
            .as_array()
            .unwrap()
            .len(),
        MAX_ENTRIES
    );
    #[cfg(unix)]
    {
        let other = Folder::new();
        other.put("outside", STAMP);
        let link = folder.0.join("link");
        std::os::unix::fs::symlink(&other.0, &link).unwrap();
        for path in [
            link.clone(),
            link.join("outside"),
            folder.0.join("../outside"),
        ] {
            assert_eq!(preview(&[path])["files"][0]["reason"], "unsafe_path");
        }
    }
}

#[test]
fn provider_samples_state_what_they_still_need() {
    for (format, csv, status) in [
        (
            "bitfinex_csv",
            include_str!("../../../../docs/exchanges/samples/bitfinex/ledgers.csv"),
            "needs_input",
        ),
        (
            "bitfinex_csv",
            include_str!("../../../../docs/exchanges/samples/bitfinex/movements.csv"),
            "ready",
        ),
        (
            "bitfinex_csv",
            include_str!("../../../../docs/exchanges/samples/bitfinex/trades.csv"),
            // Only the ledgers export proves which trades were spot trades.
            "needs_input",
        ),
        (
            "binance_supplemental_csv",
            "id,amount,asset,divTime\n1,0.2,BTC,2025-01-01",
            "needs_input",
        ),
        (
            "bank_csv",
            "Buchungsdatum;Betrag (EUR)\n2024-01-01;25",
            "needs_input",
        ),
    ] {
        let candidate = detect::classify(csv.as_bytes());
        let found = (candidate.format, candidate.status);
        assert_eq!(found, (format, status), "{:?} {csv}", candidate.issue);
        assert_eq!(candidate.reading.is_none(), status != "ready");
    }
    let ambiguous = CT.replace("Comment", "Comment,Booking Date,Amount");
    assert_eq!(detect::classify(ambiguous.as_bytes()).reason, "ambiguous");
}

#[test]
fn complementary_files_cover_a_bridge_in_any_order_but_never_hide_conflicts() {
    let dir = Folder::new();
    let early = format!("{CT}Trade,0.01,BTC,200,EUR,,,2022-01-01,,early\n");
    let late = format!(
        "{}Trade,0.01,BTC,200,EUR,,,2024-01-01,,late\n",
        CT.replace("2023-04-04", "2023-05-04")
    );
    let bridge = format!("{CT}Trade,0.01,BTC,200,EUR,,,2023-05-04,,middle\n");
    let paths = [
        dir.put("early", &early),
        dir.put("bridge", &bridge),
        dir.put("late", &late),
    ];
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let expected: Vec<usize> = (0..3).filter(|&i| order[i] != 1).map(|i| i + 1).collect();
        let data = preview(&order.map(|i| paths[i].clone()));
        for file in data["files"].as_array().unwrap() {
            assert_eq!(file["status"], "ready");
            assert_eq!(file["suggested_sources"], json!(expected), "{data}");
            assert!(file.get("suggested_source").is_none());
        }
    }
    let reject = |data: Value| {
        for file in data["files"].as_array().unwrap() {
            assert!(
                file.get("suggested_sources").is_none() && file.get("suggested_source").is_none(),
                "{data}"
            );
        }
    };
    let mut truncated = paths.to_vec();
    truncated.resize(MAX_ENTRIES + 1, dir.0.join("missing"));
    let data = preview(&truncated);
    assert_eq!(data["truncated"], true);
    reject(data);
    for changed in [
        bridge.replacen("EUR,,,", "EUR,0.001,BTC,", 1),
        bridge.replacen("0.01", "0.02", 1),
        format!("{bridge}Trade,0.01,BTC,200,EUR,,,2023-04-04,,repeat\n"),
    ] {
        fs::write(&paths[1], changed).unwrap();
        let data = preview(&paths);
        assert_eq!(data["files"][1]["status"], "ready", "{data}");
        assert_eq!(data["files"][1]["overlaps"][0]["conflicts"], 1, "{data}");
        reject(data);
    }
}

#[test]
fn known_venues_and_original_ids_can_rule_out_identical_economics() {
    let dir = Folder::new();
    let stamp = dir.put("stamp", STAMP);
    let aligned = BP.replace("2024-01-02,", "2024-01-02T10:00:00Z,");
    for (reason, changed) in [
        ("reference", aligned.replace(",,,,1\n", ",,,,2\n")),
        ("source", aligned.replace("Bitstamp", "Kraken")),
    ] {
        let data = preview(&[stamp.clone(), dir.put("history", changed)]);
        let first = &data["files"][0];
        assert_eq!(first["overlaps"][0]["reasons"], json!([reason]), "{data}");
        assert!(first.get("suggested_source").is_none());
        assert!(!data.to_string().contains("Kraken"));
    }
}

#[test]
fn kraken_reports_the_bad_field_and_data_row_without_echoing_cells() {
    let ledger = "txid,refid,time,type,subtype,aclass,subclass,asset,wallet,amount,fee,balance,amountusd,feeusd,balanceusd,feecurrency\n\
        a,order,2025-01-02 12:00:00,spend,,currency,fiat,USD,spot,-100,1,0,-100,1,0,USD\n\
        b,order,2025-01-02 12:00:00,receive,,currency,crypto,BTC,spot,0.001,0,0.001,100,0,100,BTC\n\
        c,pay,2025-01-03 12:00:00,deposit,,currency,crypto,BTC,spot,0.002,0,0.003,100,0,200,BTC\n";
    for (from, to, reason) in [
        ("0.002,0,", "private,0,", "amount"),
        ("0.002,0,", "0.002,private,", "fee"),
        ("2025-01-03", "private", "date"),
        ("0.002,0,", "\"0,002\",private,", "fee"),
    ] {
        let csv = ledger.replace(from, to);
        let item = detect::classify(csv.as_bytes());
        assert_eq!(item.issue, Some((Some(3), reason)));
        assert_eq!(item.stored(), 0);
        assert_eq!(item.reason, "review_rows");
    }
}

#[test]
fn kraken_spot_ledger_never_suggests_booking_trade_legs_separately() {
    let ledger = "txid,refid,time,type,subtype,aclass,subclass,asset,wallet,amount,fee,balance,amountusd,feeusd,balanceusd,feecurrency\n\
        a,order,2025-01-02 12:00:00,spend,,currency,fiat,USD,spot,-100,1,0,-100,1,0,USD\n\
        b,order,2025-01-02 12:00:00,receive,,currency,crypto,BTC,spot,0.001,0,0.001,100,0,100,BTC\n";
    for read in [detect::classify, detect::classify_readable] {
        let candidate = read(ledger.as_bytes());
        assert_eq!(candidate.status, "ready", "{}", candidate.reason);
        assert_eq!(candidate.format, "kraken_csv");
        assert_eq!(candidate.rows, Some(2));
        assert_eq!(candidate.stored(), 1);
        for bad in [
            ledger.replace("b,order", "a,order"),
            ledger.replace("feecurrency", "fee_asset"),
            format!("{ledger}c,pay,2025-01-03 12:00:00,withdrawal,,currency,crypto,BTC,spot,0.001,0,0.002,100,0,200,BTC\n"),
            ledger.replace("b,order", "b,other"),
            ledger.replace(",1,0,USD", ",1,0,EUR"),
            ledger.replace(",1,0,USD", ",1,0,"),
            ledger.replace("-100,1,0", "100,1,0"),
            ledger.replace("0.001,0,", "0.001000000001,0,"),
        ] {
            let item = read(bad.as_bytes());
            assert_eq!(item.reason, "review_rows", "{bad}");
            assert_eq!(item.stored(), 0);
            assert!(!item.can_skip);
        }
    }
}

#[test]
fn skipping_requires_another_independent_movement() {
    let source = include_str!("../../../../docs/exchanges/samples/21bitcoin/tax-report.csv");
    let mut rows = source.lines();
    let header = rows.next().unwrap();
    let good = rows.next().unwrap();
    let fiat = rows.next().unwrap();
    for bad in [good.replace("0.002", "broken"), format!("{good},shifted")] {
        for rest in ["", fiat, &bad] {
            let file = format!("{header}\n{bad}\n{rest}\n");
            let candidate = detect::classify(file.as_bytes());
            assert_eq!(candidate.reason, "review_rows");
            assert!(!candidate.can_skip);
            assert_eq!(candidate.can_repair, bad.contains("broken"));
        }
        let file = format!("{header}\n{bad}\n{bad}\n{fiat}\n{fiat}\n{good}\n");
        assert!(detect::classify(file.as_bytes()).can_skip);
        let partial = detect::classify_readable(file.as_bytes());
        assert_eq!(partial.stored(), 1);
        assert_eq!(partial.unreadable, 2);
    }
}

#[test]
fn a_decimal_repair_only_changes_unambiguous_amount_fields() {
    let source = include_str!("../../../../docs/exchanges/samples/21bitcoin/tax-report.csv");
    let csv = source.replace(',', ";").replace("0.002", "0,002");
    let checked = detect::classify(csv.as_bytes());
    assert_eq!(checked.status, "ready", "{:?}", checked.issue);
    assert_eq!(checked.format, "21bitcoin_csv");
    assert!(!checked.native);
    let ambiguous = detect::classify(csv.replace("0,002", "1,234").as_bytes());
    assert_ne!(ambiguous.status, "ready");
    let mut records = vec![
        [
            "id",
            "note",
            "fee_id",
            "amount_sats",
            "buy_amount",
            "sell_amount",
            "fee",
            "amount",
            "date",
        ]
        .map(String::from)
        .to_vec(),
        [
            "0,12",
            "0,02",
            "0,11",
            "1,20",
            "0,002",
            "1,234",
            "-1,01",
            "1,234,000",
            "1,1",
        ]
        .map(String::from)
        .to_vec(),
    ];
    records.push(
        [
            "",
            "",
            "",
            "",
            "1.234,56",
            "1.2,3",
            "-3.456.789,91",
            "1,234.56",
            "",
        ]
        .map(String::from)
        .to_vec(),
    );
    assert!(issues::decimal_columns(&mut records));
    assert_eq!(
        &records[2][4..8],
        ["1234.56", "1.2,3", "-3456789.91", "1,234.56"]
    );
    assert_eq!(
        records[1],
        [
            "0,12",
            "0,02",
            "0,11",
            "1,20",
            "0.002",
            "1,234",
            "-1.01",
            "1,234,000",
            "1,1"
        ]
    );
}

#[test]
fn refusals_name_the_limit_without_disclosing_a_cell_or_path() {
    let folder = Folder::new();
    let wide = folder.put("private.csv", "private,".repeat(MAX_COLUMNS));
    let cells = folder.put(
        "cells.csv",
        format!("{}\n", ",".repeat(MAX_COLUMNS - 1)).repeat(MAX_CELLS / MAX_COLUMNS + 1),
    );
    let large = folder.put("large.csv", []);
    fs::OpenOptions::new()
        .write(true)
        .open(&large)
        .unwrap()
        .set_len(MAX_FILE + 1)
        .unwrap();
    let result = preview(&[wide, cells, large]);
    assert!(!result.to_string().contains("private"));
    for (row, (reason, maximum)) in result["files"].as_array().unwrap().iter().zip([
        ("columns", MAX_COLUMNS),
        ("cells", MAX_CELLS),
        ("file_mib", 32),
    ]) {
        assert_eq!(row["status"], "blocked");
        assert_eq!(row["reason"], "limit");
        assert_eq!(row["detail"], json!({"reason": reason, "maximum": maximum}));
    }
    assert_eq!(result["files"].as_array().unwrap().len(), 3);
}

#[test]
fn csv_row_limit_is_checked_before_normalization() {
    let rows = format!(
        "Date,Type,Amount\n{}",
        "2024-01-02,Deposit,1\n".repeat(CSV_ROWS + 1)
    );
    let result = detect::classify(rows.as_bytes());
    assert_eq!(result.reason, "limit");
    assert_eq!(result.limit, Some(("rows", CSV_ROWS)));
}

#[test]
fn metadata_never_hides_a_shifted_row_or_an_unknown_financial_field() {
    let source = "User_ID,UTC_Time,Account,Operation,Coin,Change,Remark\n100,2025-01-08 10:00:00,Spot,Deposit,ETH,0.5,sample-note\n";
    let extra = |heading: &str| {
        source
            .replace("Coin,Change", &format!("Coin,{heading},Change"))
            .replace("ETH,0.5", "ETH,cancelled,0.5")
    };
    let extended = extra("Export label");
    assert_eq!(detect::classify(extended.as_bytes()).status, "ready");
    for invalid in [
        extra("Payment Status"),
        extra("Extra fee"),
        extra("Change"),
        extended.replace("ETH,cancelled,", "ETH,"),
        extended.replace("ETH,", "ETH,extra,"),
    ] {
        assert_ne!(
            detect::classify(invalid.as_bytes()).status,
            "ready",
            "{invalid}"
        );
    }
    for (header, row) in [
        (
            "#,Metadata,,Time,Amount,Available",
            "test,foo,In,2024-01-03,1 BTC,1 BTC",
        ),
        (
            "#,,Metadata,Time,Amount,Available",
            "test,In,foo,2024-01-03,1 BTC,1 BTC",
        ),
    ] {
        let wirex = format!("{header}\n{row}\n");
        assert_eq!(detect::classify(wirex.as_bytes()).status, "ready");
        let conflict = wirex.replace("Metadata", "Transfer direction");
        assert_ne!(detect::classify(conflict.as_bytes()).status, "ready");
    }
}

#[test]
fn wide_tables_share_limits_and_keep_the_original_columns() {
    for delimiter in [",", ";", "\t", "|"] {
        let headings = (0..MAX_COLUMNS)
            .map(|i| format!("long_export_column_{i}"))
            .collect::<Vec<_>>()
            .join(delimiter);
        let values = (0..MAX_COLUMNS)
            .map(|i| format!("v{i}"))
            .collect::<Vec<_>>()
            .join(delimiter);
        let valid = format!("{headings}\r\n{values}\r\n");
        assert_ne!(detect::classify(valid.as_bytes()).reason, "limit");
        assert_eq!(
            platform_csv::text_rows(&valid).unwrap()[0].len(),
            MAX_COLUMNS
        );
        let original = table_match::original_rows(&valid).unwrap();
        assert_eq!(original.last().unwrap().1[MAX_COLUMNS - 1], "v511");
        let oversize = format!("{headings}{delimiter}one_more\n{values}{delimiter}extra");
        assert_eq!(detect::classify(oversize.as_bytes()).reason, "limit");
        assert!(platform_csv::text_rows(&oversize).is_err());
        let error = table_match::original_rows(&oversize).unwrap_err();
        assert!(error.message.contains("512 columns"));
    }
}
