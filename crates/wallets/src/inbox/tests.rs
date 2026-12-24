use super::*;
use std::fs;

#[path = "providers.rs"]
mod providers;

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
fn wasabi_history_needs_wallet_review_and_never_projects_payload() {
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
        assert_eq!(files[i]["status"], "needs_input");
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
        None,
        Some(&captured),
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
    for secret in [
        WORDS,
        "xprv-test",
        "{\"mnemonic\":\"private\"}",
        "API_KEY=SENSITIVE",
    ] {
        let value = CT.replace("private-comment", secret);
        assert_eq!(
            detect::classify(value.as_bytes()).reason,
            "private_material"
        );
    }
    let folder = Folder::new();
    folder.put("public", PUBLIC);
    folder.put("secret", format!("{PUBLIC}\n{WORDS}"));
    let paths = std::slice::from_ref(&folder.0);
    let result = preview(paths);
    // The policy is public. Only its canonical form reaches a handoff.
    assert_eq!(result["files"][0]["reason"], "setup_wallet");
    assert_eq!(result["files"][1]["status"], "blocked");
    assert!(result["files"][1].get("digest").is_none());
    for marker in ["xpub", "abandon"] {
        assert!(!result.to_string().contains(marker));
    }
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
fn mixed_assets_infer_crypto_history_and_unconfirmed_rows_are_never_ready() {
    let mixed = CT.replace("BTC", "ETH");
    assert_eq!(detect::classify(mixed.as_bytes()).reason, "crypto_history");
    for value in [
        CT.lines().next().unwrap().to_string(),
        CT.replace("Comment", "Type"),
        CT.replace("private-comment", "a,b"),
        CT.replace("private-comment", "\"unfinished"),
        CT.replace("private-comment", "\"quoted\"trailing"),
        CT.replace("0.01", "invalid"),
        STAMP.replace("private-account", ""),
        STAMP.replace(",,,9001", ""),
        STAMP.replace(',', ";"),
    ] {
        assert_ne!(
            detect::classify(value.as_bytes()).status,
            "ready",
            "{value}"
        );
    }
    assert_eq!(
        detect::classify("a,".repeat(130).as_bytes()).reason,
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
    assert!(row.get("digest").is_none());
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
fn provider_csv_hints_dont_authorize_imports_and_ambiguous_headers_stay_unresolved() {
    for (format, csv) in [
        (
            "bitfinex_csv",
            include_str!("../../../../docs/exchanges/samples/bitfinex/ledgers.csv"),
        ),
        (
            "bitfinex_csv",
            include_str!("../../../../docs/exchanges/samples/bitfinex/movements.csv"),
        ),
        (
            "bitfinex_csv",
            include_str!("../../../../docs/exchanges/samples/bitfinex/trades.csv"),
        ),
        (
            "binance_supplemental_csv",
            "id,amount,asset,divTime\n1,0.2,BTC,2025-01-01",
        ),
        ("bank_csv", "Buchungsdatum;Betrag (EUR)\n2024-01-01;25"),
    ] {
        let candidate = detect::classify(csv.as_bytes());
        assert_eq!(
            (candidate.format, candidate.status),
            (format, "needs_input")
        );
        assert!(candidate.parsed.is_empty());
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
fn sparrow_export_must_agree_on_both_branches_before_prefill() {
    let both = PUBLIC.replace("/0/*", "/<0;1>/*");
    let change = PUBLIC.replace("/0/*", "/1/*");
    let sparrow = format!("# Combined\n{both}\n# Receive\n{PUBLIC}\n# Change\n{change}");
    let public = detect::classify(sparrow.as_bytes()).public.unwrap();
    assert_eq!(
        detect::classify(both.as_bytes()).public.as_deref(),
        Some(public.as_str())
    );
    assert!(
        detect::classify(format!("{both}\n{PUBLIC}\n{PUBLIC}").as_bytes())
            .public
            .is_none()
    );
}

#[test]
fn public_policy_discards_comments_and_deduplicates_before_handoff() {
    let dir = Folder::new();
    let input = format!("# password: private-marker\n{PUBLIC}\n# {WORDS}");
    let file = dir.put("one", &input);
    let paths = [
        file.clone(),
        dir.put("copy", PUBLIC),
        dir.put("mixed", format!("{PUBLIC}\n{WORDS}")),
    ];
    let result = preview(&paths);
    let rows = &result["files"];
    assert_eq!(rows[0]["reason"], "setup_wallet");
    assert_eq!(rows[1]["duplicate_of"], 1);
    assert_eq!(rows[1]["reason"], "same_descriptor");
    assert_eq!(rows[2]["status"], "blocked");
    for marker in ["private-marker", "xpub", "abandon"] {
        assert!(!result.to_string().contains(marker));
    }
    let digest = rows[0]["digest"].as_str().unwrap();
    let Handoff::Public(public) = handoff(&paths, 1, digest).unwrap() else {
        panic!()
    };
    assert!(public
        .parse::<miniscript::Descriptor<miniscript::DescriptorPublicKey>>()
        .is_ok());
    assert!(!public.contains("private-marker") && !public.contains("abandon"));
    assert_eq!(fs::read_to_string(&file).unwrap(), input);
    assert!(handoff(&paths, 2, digest).is_err());
    for invalid in [
        format!("{PUBLIC}\nseed: {WORDS}"),
        format!("{PUBLIC}#wrong"),
        PUBLIC.replace("wpkh(", "pkh("),
        format!("{PUBLIC}\n{PUBLIC}"),
        format!("{{\"descriptor\":\"{PUBLIC}\",\"seed\":\"{WORDS}\"}}"),
    ] {
        fs::write(&file, invalid).unwrap();
        assert!(handoff(&paths, 1, digest).is_err());
    }
}

#[test]
fn mixed_wallet_only_releases_public_policy_and_deduplicates_both_ways() {
    let dir = Folder::new();
    let mixed = json!({"descriptor":PUBLIC,"seed":WORDS,"xprv":"secret","passphrase":"secret-phrase","label":"secret-name"}).to_string();
    let plain = dir.put("export", PUBLIC);
    let hot = dir.put("wallet", &mixed);
    for order in [[hot.clone(), plain.clone()], [plain.clone(), hot.clone()]] {
        let result = preview(&order);
        let rows = &result["files"];
        assert_eq!(
            rows[0]["reason"],
            if order[0] == hot {
                "public_only"
            } else {
                "setup_wallet"
            }
        );
        assert_eq!(rows[1]["reason"], "same_descriptor");
        assert_eq!(rows[1]["duplicate_of"], 1);
        assert!(rows[1].get("digest").is_none());
        for marker in ["abandon", "secret", "xpub"] {
            assert!(!result.to_string().contains(marker));
        }
        let digest = rows[0]["digest"].as_str().unwrap();
        let Handoff::Public(public) = handoff(&order, 1, digest).unwrap() else {
            panic!()
        };
        assert_eq!(Some(public), detect::public_export(PUBLIC));
        assert_eq!(fs::read_to_string(&hot).unwrap(), mixed);
    }
    let paths = [hot.clone()];
    let result = preview(&paths);
    let digest = result["files"][0]["digest"].as_str().unwrap();
    for changed in [PUBLIC.to_owned(), mixed.replace("wpkh(", "pkh(")] {
        fs::write(&hot, changed).unwrap();
        assert!(handoff(&paths, 1, digest).is_err());
    }
}

#[test]
fn mixed_wallet_rejects_ambiguous_or_missing_public_policy() {
    let change = PUBLIC.replace("/0/*", "/1/*");
    let pair = json!({"descriptor":PUBLIC,"change_descriptor":change,"private_key":"ignored"});
    let item = detect::classify(pair.to_string().as_bytes());
    assert_eq!(item.reason, "public_only");
    assert_eq!(
        item.public,
        detect::public_export(&PUBLIC.replace("/0/*", "/<0;1>/*"))
    );
    for file in [
        json!({"descriptor":PUBLIC,"change_descriptor":PUBLIC,"seed":WORDS}).to_string(),
        json!({"descriptor":PUBLIC,"keystores":[],"seed":WORDS}).to_string(),
        json!({"descriptor":PUBLIC.replace("xpub","xprv"),"seed":WORDS}).to_string(),
        json!({"descriptor":format!("{PUBLIC}\n{WORDS}"),"seed":WORDS}).to_string(),
        format!(r#"{{"descriptor":"{PUBLIC}","descriptor":"{PUBLIC}","seed":true}}"#),
        format!(r#"{{"descriptor":"{PUBLIC}","seed":"unfinished"#),
    ] {
        let item = detect::classify(file.as_bytes());
        assert_eq!(item.status, "blocked");
        assert!(item.public.is_none());
    }
}

#[test]
fn standard_electrum_uses_public_version_and_checks_origin() {
    let xpub = PUBLIC
        .strip_prefix("wpkh(")
        .unwrap()
        .strip_suffix("/0/*)")
        .unwrap();
    let mut raw = bitcoin::base58::decode_check(xpub).unwrap();
    let mut wallet = json!({"wallet_type":"standard","keystore":{"type":"bip32","xpub":xpub,"seed":WORDS,"passphrase":"ignored"}});
    for (version, script) in [
        (0x0488b21eu32, "pkh("),
        (0x049d7cb2, "sh(wpkh("),
        (0x04b24746, "wpkh("),
    ] {
        raw[..4].copy_from_slice(&version.to_be_bytes());
        wallet["keystore"]["xpub"] = json!(bitcoin::base58::encode_check(&raw));
        let public = reader::read(wallet.to_string().as_bytes()).unwrap();
        assert!(public.starts_with(&format!("{script}{xpub}/<0;1>/*")));
    }
    for (field, val) in [
        ("wallet_type", json!("2of2")),
        ("x1/", json!({})),
        ("x12/", json!({})),
        ("descriptor", json!(PUBLIC)),
    ] {
        let mut bad = wallet.clone();
        bad[field] = val;
        assert!(reader::read(bad.to_string().as_bytes()).is_none());
    }
    let key = bitcoin::bip32::Xpub::decode(&bitcoin::base58::decode_check(xpub).unwrap()).unwrap();
    let path = format!("m/84'/0'/{}", key.child_number);
    wallet["keystore"]["root_fingerprint"] = json!("aabbccdd");
    wallet["keystore"]["derivation"] = json!(path);
    assert!(reader::read(wallet.to_string().as_bytes())
        .unwrap()
        .starts_with("wpkh([aabbccdd/"));
    for (field, val) in [
        ("derivation", "m/0"),
        ("root_fingerprint", "bad"),
        ("type", "hardware"),
        ("xpub", "xprv"),
    ] {
        let mut bad = wallet.clone();
        bad["keystore"][field] = json!(val);
        assert!(reader::read(bad.to_string().as_bytes()).is_none());
    }
}

#[test]
fn sparrow_recognition_never_produces_a_selection() {
    use bitcoin::base64::{engine::general_purpose::STANDARD, Engine};
    let dir = Folder::new();
    let paths=[
        dir.put("legacy",format!("{}opaque",STANDARD.encode(b"SPRW10123456789abcdef"))),
        dir.put("db.mv.db",b"H:2,blockSize:1000,format:3\0"),
        dir.put("legacy.json",json!({"policyType":"SINGLE","scriptType":"P2WPKH","keystores":[{"seed":WORDS,"passphrase":"secret"}]}).to_string()),
        dir.put("db",b"H2encrypt\n12345678SPRW1\n0123456789abcdef"),
    ];
    let result = preview(&paths);
    for (i, reason) in [
        "unlock_sparrow",
        "check_sparrow",
        "check_sparrow",
        "unlock_sparrow",
    ]
    .iter()
    .enumerate()
    {
        let row = &result["files"][i];
        assert_eq!(row["format"], "sparrow_wallet");
        assert_eq!(row["reason"], *reason);
        assert!(row.get("digest").is_none());
        assert!(handoff(
            &paths,
            i + 1,
            &super::super::sha256_hex(&fs::read(&paths[i]).unwrap())
        )
        .is_err());
    }
    assert!(!result.to_string().contains("abandon"));
    let other = format!("{}opaque", STANDARD.encode(b"SPRW20123456789abcdef"));
    assert_ne!(detect::classify(other.as_bytes()).format, "sparrow_wallet");
}

#[test]
fn a_statement_hands_over_only_its_reviewed_bytes_and_an_export_never_does() {
    let dir = Folder::new();
    let statement = "Booking Date;Amount;Currency;Description\n2024-01-01;-50.00;EUR;example\n";
    let paths = [dir.put("bank.csv", statement), dir.put("trades.csv", CT)];
    let result = preview(&paths);
    let digest = |i: usize| result["files"][i]["digest"].as_str().unwrap();
    let Handoff::Statement { format, bytes } = handoff(&paths, 1, digest(0)).unwrap() else {
        panic!()
    };
    assert_eq!((format, bytes), ("bank_csv", statement.as_bytes().to_vec()));
    assert!(handoff(&paths, 2, digest(1)).is_err());
    fs::write(&paths[0], statement.replace("50.00", "51.00")).unwrap();
    assert!(handoff(&paths, 1, digest(0)).is_err());
}
