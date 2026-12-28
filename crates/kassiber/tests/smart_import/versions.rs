//! Re-imports run through the same encrypted daemon as a desktop drop.
use super::*;

fn encrypted() -> (Desk, Session) {
    let mut desk = fresh_book();
    desk.encrypt("evidence-fixture");
    desk.change("INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at) VALUES('treasury','w','p','treasury','Treasury','asset','BTC','fixed')");
    let mut session = Session::new(&desk);
    session.ask(
        "daemon.unlock",
        &json!({"auth_response":{"passphrase_secret":"evidence-fixture"}}),
    );
    (desk, session)
}

fn originals(desk: &Desk) -> Vec<Vec<u8>> {
    desk.connection()
        .prepare("SELECT content FROM import_originals ORDER BY sha256")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn encrypted_document_exports_require_the_owning_document_and_book() {
    let mut desk = fresh_book();
    desk.encrypt("evidence-fixture");
    let old = desk.base_path().join("encrypted/attachments/p/a-note.txt");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    fs::write(&old, b"example").unwrap();
    let hash = kassiber_store::evidence::digest(b"example");
    desk.change(&format!("INSERT INTO external_documents(id,workspace_id,profile_id,document_type,label,created_at,updated_at)
        VALUES('d','w','p','invoice','Example','2025','2025');
        INSERT INTO attachments(id,workspace_id,profile_id,attachment_type,stored_relpath,original_filename,size_bytes,sha256,created_at)
        VALUES('a','w','p','file','p/a-note.txt','note.txt',7,'{hash}','2025');
        INSERT INTO external_document_attachments VALUES('d','a','2025')"));
    assert!(!old.exists());
    let path = desk.base_path().join("saved.txt");
    let kind = "ui.attachments.export_evidence";
    let args = json!({"document":"d","attachment":"a","path":path,
                      "expected_scope":{"workspace_id":"w","profile_id":"p"}});
    for edit in [
        json!({"document":"other"}),
        json!({"transaction":"wrong"}),
        json!({"expected_scope":{"workspace_id":"w","profile_id":"q"}}),
    ] {
        let mut bad = args.clone();
        bad.as_object_mut()
            .unwrap()
            .extend(edit.as_object().unwrap().clone());
        assert!(ask(&desk, kind, &bad)["error"].is_object());
        assert!(!path.exists());
    }
    let saved = ask(&desk, kind, &args);
    assert_eq!(saved["data"]["saved"], true, "{saved}");
    assert_eq!(fs::read(path).unwrap(), b"example");
}

#[test]
fn encrypted_full_export_replaces_the_file_but_undo_restores_the_original() {
    let (desk, mut session) = encrypted();
    let csv = include_str!("../../../../docs/exchanges/samples/kraken/spot-ledgers.csv");
    let small = csv.lines().take(4).collect::<Vec<_>>().join("\n") + "\n";
    let first = desk.base_path().join("january.csv");
    let next = desk.base_path().join("full.csv");
    fs::write(&first, &small).unwrap();
    fs::write(&next, csv).unwrap();
    let initial = session.import_files(json!([first]));
    assert_eq!(initial["imported"], 1);
    let tx: String = desk
        .connection()
        .query_row(
            "SELECT id FROM transactions WHERE external_id='kraken:b'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let args = json!({"transaction":tx,"expected_scope":{"workspace_id":"w","profile_id":"p"}});
    let source = |session: &mut Session| {
        let list = session.ask("ui.attachments.import_sources", &args);
        let files = list["data"]["sources"].as_array().unwrap();
        assert_eq!(files.len(), 1, "{list}");
        files[0].clone()
    };
    let before = source(&mut session);
    let expanded = session.import_files(json!([next]));
    assert_eq!(expanded["imported"], 1);
    assert_eq!(originals(&desk), [csv.as_bytes()]);
    assert_eq!(fs::read(&first).unwrap(), small.as_bytes());
    let after = source(&mut session);
    assert_eq!(after["name"], "full.csv");
    assert_ne!(before["sha256"], after["sha256"]);
    let mut preview = args.clone();
    preview["batch"] = after["batch"].clone();
    preview["sha256"] = after["sha256"].clone();
    let page = session.ask("ui.attachments.preview_original", &preview);
    assert_eq!(page["data"]["matched"], 2, "{page}");
    assert_eq!(page["data"]["total"], 4);
    let stored: String = desk
        .connection()
        .query_row(
            "SELECT file_sha256 FROM import_batches WHERE source_filename='january.csv'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(before["sha256"], stored);
    let repeat = session.import_files(json!([next]));
    assert_eq!(repeat["imported"], 0);
    assert_eq!(originals(&desk), [csv.as_bytes()]);
    let older = session.import_files(json!([first]));
    assert_eq!(older["imported"], 0);
    assert_eq!(originals(&desk), [csv.as_bytes()]);
    assert_eq!(source(&mut session)["name"], "full.csv");
    let undo = session.undo(&expanded["undo"]);
    assert_eq!(undo["kind"], UNDO, "{undo}");
    assert_eq!(source(&mut session), before);
    assert_eq!(originals(&desk), [small.as_bytes()]);
    let undo = session.undo(&initial["undo"]);
    assert_eq!(undo["kind"], UNDO, "{undo}");
    assert!(originals(&desk).is_empty());
    session.daemon.exit_cleanly();
}

#[test]
fn encrypted_partial_exports_stay_until_one_contains_every_occurrence() {
    let (desk, mut session) = encrypted();
    let path = desk.base_path().join("same-name.csv");
    for (ids, added, count) in [
        (&[1, 2][..], 2, 1),
        (&[2, 3], 1, 2),
        (&[2], 0, 2),
        (&[4], 1, 3),
        (&[4, 3, 2, 1], 0, 1),
        (&[1, 2, 3, 4, 5], 1, 1),
    ] {
        let csv = stamp_history(ids);
        fs::write(&path, &csv).unwrap();
        let receipt = session.import_files(json!([path]));
        assert_eq!(receipt["imported"], added, "{receipt}");
        let kept = originals(&desk);
        assert_eq!(kept.len(), count, "{ids:?}");
        if ids == [2] {
            let latest: Vec<u8> = desk.connection().query_row(
                "SELECT o.content FROM import_sources s JOIN import_batches b ON b.id=s.batch_id
                 JOIN import_originals o ON o.sha256=s.sha256 AND o.profile_id=s.profile_id
                 ORDER BY b.import_sequence DESC LIMIT 1", [], |r| r.get(0)
            ).unwrap();
            assert_eq!(latest, stamp_history(&[2, 3]).as_bytes());
        } else {
            assert!(kept.contains(&csv.into_bytes()));
        }
    }
    assert_eq!(desk.tables()["transactions"].len(), 5);
    session.daemon.exit_cleanly();
}

#[test]
fn encrypted_unused_fields_and_conflicting_amounts_preserve_the_old_file() {
    let (desk, mut session) = encrypted();
    let csv = include_str!("../../../../docs/exchanges/samples/kraken/spot-ledgers.csv");
    let path = desk.base_path().join("ledger.csv");
    for (index, body) in [csv.to_owned(), csv.replace("117,0,117,", "117,0,120,")]
        .iter()
        .enumerate()
    {
        fs::write(&path, body).unwrap();
        let receipt = session.import_files(json!([path]));
        assert_eq!(receipt["imported"], if index == 0 { 2 } else { 0 });
        assert_eq!(originals(&desk).len(), index + 1);
    }
    fs::write(&path, csv.replace("-0.0009,", "-0.0008,")).unwrap();
    let (plan, _) = plan_by(
        &mut |kind, args| session.ask(kind, args),
        json!([path]),
        json!([]),
    );
    assert_eq!(plan["decisions"][0]["need"], "overlap", "{plan}");
    assert_eq!(originals(&desk).len(), 2);
    session.daemon.exit_cleanly();
}

#[test]
fn encrypted_bisq_replaces_both_companions_together() {
    let (desk, mut session) = encrypted();
    let trades = BISQ_TRADES.lines().take(2).collect::<Vec<_>>().join("\n") + "\n";
    let chain = BISQ_CHAIN.lines().take(5).collect::<Vec<_>>().join("\n") + "\n";
    let path = folder(&desk, &[&trades, &chain]);
    session.import_files(json!([path]));
    assert_eq!(originals(&desk).len(), 2);
    fs::write(path.join("1"), BISQ_TRADES).unwrap();
    fs::write(path.join("2"), BISQ_CHAIN).unwrap();
    session.import_files(json!([path]));
    let kept = originals(&desk);
    assert_eq!(kept.len(), 2);
    assert!(kept.contains(&BISQ_TRADES.as_bytes().to_vec()));
    assert!(kept.contains(&BISQ_CHAIN.as_bytes().to_vec()));
    session.daemon.exit_cleanly();
}

#[test]
fn encrypted_price_only_evidence_tracks_an_expanded_orders_file() {
    let (desk, mut session) = encrypted();
    let file = desk.base_path().join("import.csv");
    let small = BULL_ORDERS.lines().take(2).collect::<Vec<_>>().join("\n") + "\n";
    for body in [BTCPAY, &small, BULL_ORDERS] {
        fs::write(&file, body).unwrap();
        session.import_files(json!([file]));
    }
    let kept = originals(&desk);
    assert_eq!(kept.len(), 2);
    assert!(kept.contains(&BTCPAY.as_bytes().to_vec()));
    assert!(kept.contains(&BULL_ORDERS.as_bytes().to_vec()));
    let conn = desk.connection();
    let created: i64 = conn
        .query_row("SELECT count(*) FROM import_batch_transactions", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(created, 1);
    let links: i64 = conn
        .query_row(
            "SELECT count(*) FROM import_evidence_links WHERE row_sha256 IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(links, 2);
    session.daemon.exit_cleanly();
}

#[test]
fn encrypted_expanding_history_works_in_csv_and_excel() {
    let short = include_str!("../../../../docs/exchanges/samples/bittytax/bittytax-deposit.csv");
    let full = format!(
        "{}\nDeposit,2,BTC,,,,,Wallet,2024-02-04T10:00:00Z\n",
        short.trim_end()
    );
    for xlsx in [true, false] {
        let (desk, mut session) = encrypted();
        let file = desk
            .base_path()
            .join(if xlsx { "history.xlsx" } else { "history.csv" });
        for data in [short, &full] {
            let bytes = if xlsx {
                trade_workbook(data)
            } else {
                data.as_bytes().to_vec()
            };
            fs::write(&file, &bytes).unwrap();
            let receipt = session.import_files(json!([file]));
            assert_eq!(receipt["imported"], 1, "{receipt}");
            let kept = originals(&desk);
            assert_eq!(kept.len(), 1, "{xlsx}");
            assert!(kept[0] == bytes);
        }
        session.daemon.exit_cleanly();
    }
}
