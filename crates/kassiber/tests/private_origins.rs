#![cfg(feature = "test-harness")]

#[path = "../examples/psbt_transport_fixture/book.rs"]
mod book;
mod support;
use book::ReportBook;
use kassiber_envelope::AppError;
use kassiber_pyjson::{Options, Value as Py};
use kassiber_store::rusqlite::{params, Connection};
use serde_json::{json, Value};

const KIND: &str = "ui.reports.private_origins";

fn tx(n: u8) -> String {
    format!("{n:02x}").repeat(32)
}
fn point(n: u8) -> String {
    format!("{}:0", tx(n))
}
fn script(n: u8) -> String {
    format!("0014{}", format!("{n:02x}").repeat(20))
}

fn observe(db: &Connection, n: u8, inputs: &[u8], sats: i64, second: i64, key: u8) {
    let wallet = if n == 2 { "hot" } else { "cold" };
    let mut outputs = vec![json!({"value":sats,"scriptpubkey":script(key)})];
    if second > 0 {
        outputs.push(json!({"value":second,"scriptpubkey":script(50+n)}));
    }
    let vin = if inputs.is_empty() {
        vec![
            json!({"txid":tx(80+n),"vout":0,"prevout":{"value":sats+1000,"scriptpubkey":script(100+n)}}),
        ]
    } else {
        inputs
            .iter()
            .map(|&i| json!({"txid":tx(i),"vout":0}))
            .collect()
    };
    let raw = json!({"txid":tx(n),"vin":vin,"vout":outputs,"confirmations":3,"chain":"bitcoin","network":"main"});
    db.execute("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,asset,direction,amount,occurred_at,created_at,raw_json) VALUES(?1,'ws','p',?2,?1,?1,'BTC',?3,?4,?5,'fixed',?6)",params![tx(n),wallet,if inputs.is_empty() {"inbound"}else{"outbound"},sats*1000,format!("2025-01-{n:02}T00:00:00Z"),raw.to_string()]).unwrap();
    db.execute("INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,chain,network,asset,amount,txid,vout,outpoint,confirmation_status,confirmations,script_pubkey,first_seen_at,last_seen_at) VALUES(?1,'ws','p',?2,'bitcoin','main','BTC',?3,?1,0,?4,'confirmed',3,?5,'a','b')",params![tx(n),wallet,sats*1000,point(n),script(key)]).unwrap();
    for &i in inputs {
        db.execute(
            "UPDATE wallet_utxos SET spent_at='now',spent_by=? WHERE txid=?",
            params![tx(n), tx(i)],
        )
        .unwrap();
    }
}

fn book() -> ReportBook {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(include_str!(
        "../../reports/tests/data/privacy_hygiene_seed.sql"
    ))
    .unwrap();
    db.execute_batch(include_str!("../../reports/tests/data/book.sql"))
        .unwrap();
    observe(&db, 1, &[], 30_000_000, 0, 1);
    observe(&db, 2, &[], 20_000_000, 0, 2);
    ReportBook(db)
}

// Cached ancestors are graph evidence, not profile seeds. Each transaction
// adds two graph edges between the wallet transaction and its coinbase root.
fn with_ancestors(count: u8) -> ReportBook {
    let book = book();
    for (n, sats, length) in [(1, 30_000_000, count), (2, 20_000_000, 1)] {
        for i in 0..length {
            let id = 80 + n + 2 * i;
            let input = if i + 1 == length {
                json!({"is_coinbase":true})
            } else {
                json!({"txid":tx(id+2),"vout":0})
            };
            let output = json!({"value":sats + (i64::from(i)+1)*1000,"scriptpubkey":script(id+20)});
            let payload = json!({"txid":tx(id),"vin":[input],"vout":[output]});
            book.0.execute(
                "INSERT INTO transaction_graph_cache(schema_version,chain,network,txid,payload_json,created_at,updated_at)
                 VALUES(1,'bitcoin','main',?1,?2,'fixed','fixed')",
                params![tx(id), payload.to_string()],
            ).unwrap();
        }
    }
    book
}

fn json(v: Py) -> Value {
    serde_json::from_str(&kassiber_pyjson::dumps(&v, &Options::new().compact()).unwrap()).unwrap()
}
fn daemon(book: &mut ReportBook, review: Option<&Value>) -> Result<Value, AppError> {
    let mut args = json!({"expected_scope":{"workspace_id":"ws","profile_id":"p"}});
    if let Some(review) = review {
        args["review"] = review.clone();
    }
    daemon_args(book, &args)
}
fn daemon_args(book: &mut ReportBook, args: &Value) -> Result<Value, AppError> {
    let args = kassiber_pytext::loads(&args.to_string()).unwrap();
    kassiber_daemon::fixture_reports(book, KIND, Some(&args)).map(json)
}
fn request(book: &mut ReportBook) -> Value {
    let snapshot = daemon(book, None).unwrap();
    json!({"schema_version":1,"network":"main","snapshot":snapshot["snapshot"],"selected":[point(1),point(2)],
    "batches":[{"revision":1,"author_ref":"owner","changes":[
        {"subject":point(1),"action":"confirm","method":"exchange","verification":"full","payment":"bank","other_exposure":false,"counterparty_ref":"sentinel-private-counterparty","account_ref":"sentinel-private-account"},
        {"subject":point(2),"action":"confirm","method":"p2p","verification":"none","payment":"cash","other_exposure":false,"evidence_ref":"sentinel-private-document"}
    ]}]})
}

#[test]
fn cli_only_omits_the_review_when_the_option_is_absent() {
    let desk = support::Desk::with_seed(
        "private_origins_file",
        Some(include_str!("../../reports/tests/data/book.sql")),
    );
    observe(&desk.connection(), 1, &[], 30_000_000, 0, 1);
    let inventory = desk.run(&["reports", "private-origins"], b"");
    let result: Value = serde_json::from_slice(&inventory.stdout).unwrap();
    assert!(inventory.status.success(), "{result}");
    assert_eq!(result["data"]["holdings"][0]["outpoint"], point(1));
    assert!(result["data"]["comparison"].is_null());

    let mut errors = Vec::new();
    for path in ["", "sentinel-missing-review.json"] {
        let output = desk.run(&["reports", "private-origins", "--review-file", path], b"");
        let failure: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(!output.status.success());
        assert_eq!(failure["error"]["code"], "validation");
        assert!(failure.get("data").is_none());
        assert!(failure["error"]["details"].is_null());
        assert!(!failure.to_string().contains("sentinel"));
        errors.push(failure["error"]["message"].clone());
    }
    assert_eq!(errors[0], errors[1]);
}

#[test]
fn product_routes_hold_scope_without_maintenance_or_network() {
    let mut desk = support::Desk::with_seed(
        "private_origins",
        Some(include_str!("../../reports/tests/data/book.sql")),
    );
    desk.env.remove("KASSIBER_NO_EGRESS");
    desk.env
        .insert("KASSIBER_TEST_NO_EGRESS".into(), "strict".into());
    let conn = desk.connection();
    observe(&conn, 1, &[], 30_000_000, 0, 1);
    observe(&conn, 2, &[], 20_000_000, 0, 2);
    drop(conn);
    desk.change(""); // Settle normal open-time backfills before taking the baseline.
    let before = desk.tables();
    let scope = json!({"workspace_id":"ws","profile_id":"p"});
    let ask = |args: Value| json(desk.ask(KIND, &args.to_string()));
    assert_eq!(ask(json!({}))["error"]["code"], "validation");
    assert_eq!(
        ask(json!({"expected_scope":{"workspace_id":"ws","profile_id":"other"}}))["error"]["code"],
        "stale_context"
    );
    for offline in [false, true] {
        std::fs::write(
            &desk.env["KASSIBER_OFFLINE_PREFERENCE_FILE"],
            json!({"schema_version":1,"enabled":offline}).to_string(),
        )
        .unwrap();
        let inventory = ask(json!({"expected_scope":scope}));
        assert_eq!(inventory["kind"], KIND, "{inventory}");
        let review = json!({"schema_version":1,"snapshot":inventory["data"]["snapshot"],
            "network":"main","selected":[point(1),point(2)]});
        let file = desk.base_path().join("private.json");
        std::fs::write(&file, review.to_string()).unwrap();
        let output = desk.run(
            &[
                "reports",
                "private-origins",
                "--workspace",
                "Main",
                "--profile",
                "Book",
                "--review-file",
                file.to_str().unwrap(),
            ],
            b"",
        );
        let cli: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(output.status.success(), "{cli}");
        let response = ask(json!({"expected_scope":scope,"review":review}));
        assert_eq!(response["kind"], KIND);
        assert_eq!(response["data"], cli["data"]);
        assert_eq!(
            response["data"]["comparison"]["pairs"][0]["owner_history"],
            "insufficient_coverage"
        );
    }
    assert_eq!(before, desk.tables());
}

#[test]
fn cli_daemon_replay_and_comparison_are_private_and_read_only() {
    kassiber_wallets::psbt_privacy::fixture_no_egress(|| {
        let mut book = with_ancestors(1);
        book.0.execute_batch(r#"UPDATE wallets SET config_json='{"descriptor":"sentinel-private-config","xpub":"sentinel-private-key"}'"#).unwrap();
        let before = book.0.total_changes();
        book.0.execute_batch("PRAGMA query_only=ON").unwrap();
        let mut review = request(&mut book);
        let report = daemon(&mut book, Some(&review)).unwrap();
        assert_eq!(
            report["comparison"]["pairs"][0]["public_observer"],
            "new_link_possible"
        );
        assert_eq!(
            report["comparison"]["pairs"][0]["owner_history"],
            "different_identity_exposure"
        );
        assert_eq!(report["holdings"][0]["coverage"], "verified_identity");
        assert_eq!(report["holdings"][1]["coverage"], "no_verification");
        assert_eq!(
            report["wallets"][0]["coverage_msat"]["verified_identity"],
            "30000000000"
        );
        assert_eq!(
            report["wallets"][1]["coverage_msat"]["no_verification"],
            "20000000000"
        );
        assert!(!report.to_string().contains("sentinel-private"));
        assert!(!report.to_string().contains(&script(1)));
        assert_eq!(report["signing_supported"], false);
        let files = tempfile::tempdir().unwrap();
        let file = files.path().join("sentinel-private-review.json");
        std::fs::write(&file, review.to_string()).unwrap();
        let args = kassiber_cli::argparse::parse_args(
            &[
                "--machine".into(),
                "reports".into(),
                "private-origins".into(),
                "--review-file".into(),
                file.to_str().unwrap().into(),
            ],
            kassiber_cli::argparse::Context {
                width: 78,
                version: "test",
            },
        )
        .unwrap();
        assert_eq!(
            json(
                kassiber_cli::fixture_reports(&mut book, "reports.private-origins", &args).unwrap()
            ),
            report
        );
        for invalid in [
            b"sentinel-private".to_vec(),
            b"[]".to_vec(),
            vec![0xff],
            vec![b' '; 1_048_577],
        ] {
            std::fs::write(&file, invalid).unwrap();
            let err = kassiber_cli::fixture_reports(&mut book, "reports.private-origins", &args)
                .unwrap_err();
            assert_eq!(err.code, "validation");
            assert!(!err.message.contains("sentinel"));
            assert!(err.details.is_none());
        }
        review["batches"].as_array_mut().unwrap().push(json!({"revision":2,"author_ref":"owner","changes":[{"subject":point(1),"action":"dispute"}]}));
        let disputed = daemon(&mut book, Some(&review)).unwrap();
        assert_eq!(
            disputed["comparison"]["pairs"][0]["public_observer"],
            "new_link_possible"
        );
        assert_eq!(
            disputed["comparison"]["pairs"][0]["owner_history"],
            "insufficient_coverage"
        );
        assert_eq!(disputed["holdings"][0]["coverage"], "unknown");
        review["batches"]
            .as_array_mut()
            .unwrap()
            .push(json!({"revision":3,"author_ref":"owner","undo":2}));
        assert_eq!(
            daemon(&mut book, Some(&review)).unwrap()["holdings"],
            report["holdings"]
        );
        review["collaborative"] = json!(true);
        assert_eq!(
            daemon(&mut book, Some(&review)).unwrap()["comparison"]["pairs"][0]["public_observer"],
            "insufficient_coverage"
        );
        assert_eq!(book.0.total_changes(), before);
        assert!(kassiber_daemon::supported_kinds().contains(&KIND));
        assert!(!kassiber_ai::catalog::tools()
            .iter()
            .any(|entry| entry.daemon_kind.as_deref() == Some(KIND)));
    });
}

#[test]
fn private_read_requires_the_active_book_and_never_takes_a_path_or_selector() {
    let mut book = book();
    let scope = json!({"workspace_id":"ws","profile_id":"p"});
    for args in [
        json!({}),
        json!({"expected_scope":scope,"review_file":"sentinel-private"}),
        json!({"expected_scope":scope,"review":"sentinel-private"}),
        json!({"expected_scope":scope,"review":{"path":"sentinel-private"}}),
        json!({"expected_scope":scope,"profile":"other"}),
        json!({"expected_scope":scope,"workspace":"ws"}),
    ] {
        let err = daemon_args(&mut book, &args).unwrap_err();
        assert_eq!(err.code, "validation");
        assert!(!err.message.contains("sentinel"));
        assert!(err.details.is_none());
    }
    let review = request(&mut book);
    book.0
        .execute_batch("UPDATE settings SET value='other' WHERE key='context_profile'")
        .unwrap();
    assert_eq!(daemon(&mut book, None).unwrap_err().code, "stale_context");
    book.0.execute_batch("UPDATE settings SET value='p' WHERE key='context_profile';
        UPDATE settings SET value='fedcba9876543210fedcba9876543210' WHERE key='database_instance_id'").unwrap();
    assert!(daemon(&mut book, Some(&review)).is_err());
}

#[test]
fn revisions_are_sequential_subject_specific_and_undone_in_reverse_order() {
    let mut book = book();
    let mut review = request(&mut book);
    let change = review["batches"][0]["changes"][0].clone();
    review["batches"].as_array_mut().unwrap().push(Value::Null);
    for invalid in [
        json!({"revision":3,"author_ref":"owner","undo":1}),
        json!({"revision":2,"author_ref":"owner","changes":[change]}),
        json!({"revision":2,"author_ref":"owner","changes":[{"subject":point(3),"action":"continue"}]}),
        json!({"revision":2,"author_ref":"owner","changes":[{"subject":point(2),"action":"dispute"},{"subject":point(2),"action":"reject"}]}),
    ] {
        review["batches"][1] = invalid;
        assert!(daemon(&mut book, Some(&review)).is_err());
    }
    let mut revised = change.clone();
    revised["action"] = json!("revise");
    revised["verification"] = json!("none");
    review["batches"][1] = json!({"revision":2,"author_ref":"owner","changes":[revised]});
    let result = daemon(&mut book, Some(&review)).unwrap();
    assert_eq!(result["holdings"][0]["coverage"], "no_verification");
    assert_eq!(result["holdings"][0]["possible_origins"][0]["revision"], 2);
    assert_eq!(result["holdings"][1]["possible_origins"][0]["revision"], 1);
    review["batches"]
        .as_array_mut()
        .unwrap()
        .push(json!({"revision":3,"author_ref":"owner","undo":1}));
    assert!(daemon(&mut book, Some(&review)).is_err());
}

#[test]
fn reviewed_change_then_joint_history_has_no_economic_split() {
    let mut book = book();
    observe(&book.0, 3, &[1], 29_000_000, 999_000, 3);
    observe(&book.0, 4, &[2, 3], 32_000_000, 16_999_000, 4);
    let mut review = request(&mut book);
    review.as_object_mut().unwrap().remove("selected");
    review["batches"]
        .as_array_mut()
        .unwrap()
        .push(json!({"revision":2,"author_ref":"owner","changes":[
        {"subject":point(3),"action":"continue"},{"subject":point(4),"action":"continue"}]}));
    let report = daemon(&mut book, Some(&review)).unwrap();
    assert_eq!(report["holdings"].as_array().unwrap().len(), 1);
    let holding = &report["holdings"][0];
    assert_eq!(holding["coverage"], "mixed", "{report}");
    assert_eq!(holding["first_observed_identity_link"]["txid"], tx(4));
    assert_eq!(holding["amount_msat"], "32000000000");
    assert_eq!(holding["possible_origins"].as_array().unwrap().len(), 2);
    for origin in holding["possible_origins"].as_array().unwrap() {
        assert!(origin.get("amount_msat").is_none());
    }
    book.0
        .execute(
            "UPDATE transactions SET privacy_boundary='coinjoin' WHERE id=?",
            [tx(4)],
        )
        .unwrap();
    assert!(daemon(&mut book, Some(&review)).is_err());
    review["snapshot"] = daemon(&mut book, None).unwrap()["snapshot"].clone();
    let boundary = daemon(&mut book, Some(&review)).unwrap();
    assert_eq!(boundary["holdings"][0]["coverage"], "unknown");
    assert!(boundary["holdings"][0]["first_observed_identity_link"].is_null());
}

#[test]
fn stale_duplicate_spent_missing_and_wrong_network_cannot_clear_a_selection() {
    let mut book = book();
    let mut review = request(&mut book);
    review["selected"] = json!([point(1), point(1)]);
    assert!(daemon(&mut book, Some(&review)).is_err());
    review["selected"] = json!([point(1), point(2)]);
    review["network"] = json!("test");
    assert!(daemon(&mut book, Some(&review)).is_err());
    review["network"] = json!("main");
    book.0
        .execute(
            "UPDATE wallet_utxos SET spent_at='now' WHERE txid=?",
            [tx(1)],
        )
        .unwrap();
    assert!(daemon(&mut book, Some(&review)).is_err());
    review["snapshot"] = daemon(&mut book, None).unwrap()["snapshot"].clone();
    assert!(daemon(&mut book, Some(&review)).is_err());
    book.0
        .execute_batch("UPDATE wallet_utxos SET spent_at=NULL")
        .unwrap();
    book.0
        .execute("DELETE FROM transactions WHERE id=?", [tx(1)])
        .unwrap();
    review["snapshot"] = daemon(&mut book, None).unwrap()["snapshot"].clone();
    let report = daemon(&mut book, Some(&review)).unwrap();
    assert_eq!(
        report["comparison"]["pairs"][0]["public_observer"],
        "insufficient_coverage"
    );
    assert_eq!(report["holdings"][0]["coverage"], "partial");
}

#[test]
fn depth_stop_limits_public_history_without_exhausting_the_budget() {
    use kassiber_wallets::analysis_index::{sources, traversal};
    use kassiber_wallets::psbt_privacy::history;

    for (count, bounded) in [(5, false), (7, true)] {
        let mut book = with_ancestors(count);
        let index = sources::build_index(&book.0, "p", "public").unwrap();
        let mut query = kassiber_pytext::loads(r#"{"observer":"public","chain":"bitcoin","network":"main","depth":12,"node_limit":2000,"edge_limit":6000,"include_relations":false,"include_hypotheses":true}"#).unwrap();
        let walk = json(traversal::query_index(&index, &query).unwrap());
        assert_eq!(walk["coverage"]["budget_exhausted"], false);
        let stops = walk["frontier"].as_array().unwrap();
        assert!(
            stops
                .iter()
                .all(|s| s["reason"] == "unobserved_successor" || s["reason"] == "depth_limit"),
            "{stops:?}"
        );
        assert_eq!(
            stops
                .iter()
                .any(|s| s["reason"] == "depth_limit" && s["depth"] == 12),
            bounded
        );
        // Check the ancestry alone as well. Unlike the two-way walk, it
        // doesn't ask about future spends at the two unspent tips.
        kassiber_envelope::set(&mut query, "direction", kassiber_envelope::s("backward"));
        let history = json(traversal::query_index(&index, &query).unwrap());
        assert_eq!(history["coverage"]["complete"], !bounded);
        assert_eq!(
            history::capture(&book.0, "p")
                .unwrap()
                .historical_linkage_bounded,
            bounded
        );
        let review = request(&mut book);
        let comparison = &daemon(&mut book, Some(&review)).unwrap()["comparison"];
        assert_eq!(comparison["historical_linkage_bounded"], bounded);
        assert_eq!(
            comparison["pairs"][0]["public_observer"],
            if bounded {
                "insufficient_coverage"
            } else {
                "new_link_possible"
            }
        );
        assert_eq!(
            comparison["pairs"][0]["owner_history"],
            "different_identity_exposure"
        );
    }
}

#[test]
fn missing_or_retracted_ancestors_do_not_establish_a_new_link() {
    let stale = with_ancestors(1);
    stale.0.execute("UPDATE transaction_graph_cache SET payload_json=json_set(payload_json,'$.removed',json('true')) WHERE txid=?", [tx(81)]).unwrap();
    for mut book in [book(), stale] {
        let review = request(&mut book);
        let comparison = &daemon(&mut book, Some(&review)).unwrap()["comparison"];
        assert_eq!(comparison["historical_linkage_bounded"], true);
        assert_eq!(
            comparison["pairs"][0]["public_observer"],
            "insufficient_coverage"
        );
        assert_eq!(
            comparison["pairs"][0]["owner_history"],
            "different_identity_exposure"
        );
    }
}

#[test]
fn existing_public_reuse_is_independent_of_identity_review() {
    let mut book = with_ancestors(1);
    book.0
        .execute(
            "UPDATE transactions SET raw_json=replace(raw_json,?1,?2) WHERE id=?3",
            params![script(2), script(1), tx(2)],
        )
        .unwrap();
    book.0
        .execute(
            "UPDATE wallet_utxos SET script_pubkey=?1 WHERE txid=?2",
            params![script(1), tx(2)],
        )
        .unwrap();
    let mut review = request(&mut book);
    review["batches"][0]["changes"][1]["verification"] = json!("third_party");
    let report = daemon(&mut book, Some(&review)).unwrap();
    assert_eq!(
        report["comparison"]["pairs"][0]["public_observer"],
        "already_linked"
    );
    assert_eq!(report["holdings"][1]["coverage"], "third_party");
    review["batches"][0]["changes"][1]["verification"] = json!("unknown");
    let report = daemon(&mut book, Some(&review)).unwrap();
    assert_eq!(report["holdings"][1]["coverage"], "unknown");
    assert_eq!(
        report["comparison"]["pairs"][0]["owner_history"],
        "insufficient_coverage"
    );
    assert_eq!(
        report["comparison"]["pairs"][0]["public_observer"],
        "already_linked"
    );
    review["batches"][0]["changes"][1]["verification"] = json!("sentinel-private-invalid");
    let error = daemon(&mut book, Some(&review)).unwrap_err();
    assert!(!error.message.contains("sentinel"));
    assert!(error.details.is_none());
}

#[test]
fn service_exposure_is_separate_from_verification_and_retraction_blocks_use() {
    let mut book = book();
    observe(&book.0, 3, &[2], 19_000_000, 999_000, 3);
    let mut review = request(&mut book);
    review["selected"] = json!([point(1), point(3)]);
    review["batches"].as_array_mut().unwrap().push(json!({"revision":2,"author_ref":"owner","changes":[
        {"subject":point(3),"action":"continue"},
        {"subject":format!("spend:{}",tx(3)),"action":"confirm","method":"service","payment":"bank","verification":"none","other_exposure":true}]}));
    let report = daemon(&mut book, Some(&review)).unwrap();
    assert_eq!(report["holdings"][1]["coverage"], "no_verification");
    assert_eq!(
        report["holdings"][1]["first_observed_identity_link"]["txid"],
        tx(3)
    );
    review["batches"].as_array_mut().unwrap().push(json!({"revision":3,"author_ref":"owner","changes":[{"subject":point(2),"action":"reject"}]}));
    let report = daemon(&mut book, Some(&review)).unwrap();
    assert_eq!(report["holdings"][1]["coverage"], "unknown");
    assert!(report["holdings"][1]["first_observed_identity_link"].is_null());
    book.0.execute("UPDATE transactions SET raw_json=json_set(raw_json,'$.removed',json('true')) WHERE id=?",[tx(3)]).unwrap();
    let latest = daemon(&mut book, None).unwrap();
    assert_eq!(latest["omitted_inventory_rows"], 1);
    review["snapshot"] = latest["snapshot"].clone();
    assert!(daemon(&mut book, Some(&review)).is_err());
}

#[test]
fn a_retracted_spend_does_not_hide_inventory_or_its_replacement() {
    let mut book = book();
    observe(&book.0, 3, &[1], 29_999_000, 0, 3);
    book.0.execute("UPDATE transactions SET raw_json=json_set(raw_json,'$.removed',json('true')) WHERE id=?", [tx(3)]).unwrap();
    book.0
        .execute(
            "UPDATE wallet_utxos SET spent_by=NULL, spent_at=NULL WHERE txid=?",
            [tx(1)],
        )
        .unwrap();
    let result = daemon(&mut book, None).unwrap();
    let points = result["holdings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["outpoint"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(points, [point(1), point(2)]);
    observe(&book.0, 4, &[1], 29_998_000, 0, 4);
    let result = daemon(&mut book, None).unwrap();
    let subjects = result["worklist"].as_array().unwrap();
    assert!(subjects
        .iter()
        .any(|r| r["subject"] == format!("spend:{}", tx(4))));
    assert!(!subjects
        .iter()
        .any(|r| r["subject"] == format!("spend:{}", tx(3))));
}
