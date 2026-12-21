//! The desktop's one Coinos setup through the real daemon
//! (docs/reference/coinos.md#desktop-setup): recognition, the local plan, the
//! main token refused before any request, and the wallets `create` makes.
//! Only the cancellation test enables a synthetic loopback provider.

#![cfg(feature = "test-harness")]

mod support;

use kassiber_envelope::get;
use kassiber_pyjson::Value;
use support::{kind_of, path, text, Desk};

const SAMPLE: &str =
    include_str!("../../../docs/exchanges/samples/coinosv3/coinos-history-2026-01-15.csv");
const BOARD: &str = "e268b9b4aec632f82850c83b8e7be0c25e7506564bcee6cc80dd5d39afd59540";
const ZPUB: &str = "zpub6rFR7y4Q2AijBEqTUquhVz398htDFrtymD9xYYfG1m4wAcvPhXNfE3EfH1r1ADqtfSdVCToUG868RvUUkgDKf31mGDtKsAYz2oz2AGutZYs";

fn data(record: &Value) -> &Value {
    assert_ne!(kind_of(record), "error", "{record:?}");
    get(record, "data").expect("data")
}

fn error_code(record: &Value) -> &str {
    assert_eq!(kind_of(record), "error", "{record:?}");
    path(record, &["error", "code"]).and_then(text).unwrap()
}

fn list(value: &Value, key: &str) -> Vec<Value> {
    match get(value, key) {
        Some(Value::List(items)) => items.clone(),
        other => panic!("{key}: {other:?}"),
    }
}

/// A JWT-shaped token with `payload` (the signature is the server's
/// business; Kassiber reads only the payload).
fn jwt(payload: &str) -> String {
    let part = |text: &str| {
        kassiber_chain::encode_base64(text.as_bytes())
            .trim_end_matches('=')
            .replace('+', "-")
            .replace('/', "_")
    };
    format!(
        "{}.{}.c2lnbmF0dXJl",
        part(r#"{"alg":"HS256"}"#),
        part(payload)
    )
}

fn export(desk: &Desk) -> String {
    let file = desk.base_path().join("coinos-history-2026-01-15.csv");
    std::fs::write(&file, SAMPLE).unwrap();
    file.to_string_lossy().into_owned()
}

/// The preview token Check hands out for `file`; `create` must carry it.
fn checked(desk: &Desk, file: &str) -> String {
    let plan = desk.ask(
        "ui.connections.coinos.discover",
        &format!(r#"{{"file": "{file}"}}"#),
    );
    path(data(&plan), &["file", "preview_token"])
        .and_then(text)
        .unwrap()
        .to_owned()
}

fn wallets(desk: &Desk) -> Vec<(String, String, String)> {
    let conn = desk.connection();
    let mut statement = conn
        .prepare("SELECT label,kind,config_json FROM wallets WHERE profile_id='p' ORDER BY created_at,label")
        .unwrap();
    statement
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// The main token (and anything that is no read-only token) is refused by
/// every kind before any request: the answer is `auth_error`, never the
/// `network_egress_disabled` a request would get. A read-only token reaches
/// the network only from `test` and `discover`.
#[test]
fn the_main_token_is_refused_before_any_request() {
    let desk = Desk::new("desktop_coinos_unrecorded");
    let main = jwt(r#"{"id":"5f0c3a2e-8d1b-4c6e-9a7f-2b4d6e8f0a1c"}"#);
    for kind in ["test", "discover", "create"] {
        let refused = desk.ask(
            &format!("ui.connections.coinos.{kind}"),
            &format!(r#"{{"token": "{main}"}}"#),
        );
        assert_eq!(error_code(&refused), "auth_error", "{kind}");
        let shown = format!("{refused:?}");
        assert!(!shown.contains(&main), "{kind}: {shown}");
        assert!(shown.contains("read-only token"), "{kind}: {shown}");
    }
    let read_only = jwt(r#"{"id":"0wner-ro"}"#);
    for kind in ["test", "discover"] {
        let blocked = desk.ask(
            &format!("ui.connections.coinos.{kind}"),
            &format!(r#"{{"token": "{read_only}"}}"#),
        );
        assert_eq!(error_code(&blocked), "network_egress_disabled", "{kind}");
    }
    assert!(wallets(&desk).iter().all(|(_, kind, _)| kind != "coinos"));
    assert_eq!(
        desk.connection()
            .query_row("SELECT count(*) FROM backends", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    let nothing = desk.ask("ui.connections.coinos.discover", "{}");
    assert_eq!(error_code(&nothing), "validation");
}

/// A coinos v3 export is planned locally: the rows it would import, its
/// held and Savings rows, the wallets to create with free labels, and the
/// on-chain rows no owned wallet observes.
#[test]
fn a_v3_export_is_planned_locally_with_its_counterparts() {
    let desk = Desk::new("desktop_coinos_unrecorded");
    let file = export(&desk);
    // An owned wallet already observes the board's funding transaction, and
    // a wallet holds the default Spending label.
    desk.change(&format!(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('spending','w','p','coinos v3 Spending','custom','{{}}','2025');
         INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id,asset,direction,amount,fee,occurred_at,created_at)
         VALUES('board','w','p','cold','board-fp','{BOARD}','BTC','outbound',100000000,0,'2026-01-06T10:00:00Z','2026');"
    ));
    let before = wallets(&desk);
    let plan = desk.ask(
        "ui.connections.coinos.discover",
        &format!(r#"{{"file": "{file}"}}"#),
    );
    let plan = data(&plan);
    assert_eq!(get(plan, "account"), Some(&Value::Null));
    let rows = |key: &str| path(plan, &["file", key]).cloned();
    assert_eq!(rows("rows"), Some(Value::from(11)));
    assert_eq!(rows("held"), Some(Value::from(1)));
    assert_eq!(rows("savings_rows"), Some(Value::from(5)));
    let labels: Vec<(String, String)> = list(plan, "wallets")
        .iter()
        .map(|w| {
            (
                path(w, &["role"]).and_then(text).unwrap().to_owned(),
                path(w, &["label"]).and_then(text).unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        labels,
        [
            ("coinosv3".to_owned(), "coinos v3 Spending 2".to_owned()),
            ("savings".to_owned(), "coinos Savings".to_owned()),
        ]
    );
    let counterparts: Vec<String> = list(plan, "counterparts")
        .iter()
        .map(|c| path(c, &["txid"]).and_then(text).unwrap()[..8].to_owned())
        .collect();
    assert_eq!(counterparts, ["732991d3", "4787030a"]);
    let codes: Vec<String> = list(plan, "prompts")
        .iter()
        .map(|p| path(p, &["code"]).and_then(text).unwrap().to_owned())
        .collect();
    assert_eq!(codes, ["savings_key", "held_rows", "counterparts"]);
    assert_eq!(wallets(&desk), before);
    // Another file is refused, naming the expected header.
    std::fs::write(&file, "date,amount\r\n2026-01-01,1\r\n").unwrap();
    let refused = desk.ask(
        "ui.connections.coinos.discover",
        &format!(r#"{{"file": "{file}"}}"#),
    );
    assert_eq!(error_code(&refused), "validation");
}

/// `create` makes the coinos v3 wallet on the export and the Savings
/// descriptor wallet from its zpub; a taken label or a bad key leaves
/// nothing behind.
#[test]
fn create_makes_the_spending_and_savings_wallets() {
    let desk = Desk::new("desktop_coinos_unrecorded");
    // The account a new wallet lands in, as every book has.
    desk.change("INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at) VALUES('treasury','w','p','treasury','Treasury','asset','BTC','2025');");
    let file = export(&desk);
    let before = wallets(&desk);
    // The export must still be the one Check planned (Codex review P1).
    let unchecked = desk.ask(
        "ui.connections.coinos.create",
        &format!(r#"{{"file": "{file}"}}"#),
    );
    assert_eq!(error_code(&unchecked), "validation");
    let checked = checked(&desk, &file);
    std::fs::write(&file, format!("{SAMPLE}\r\n")).unwrap();
    let changed = desk.ask(
        "ui.connections.coinos.create",
        &format!(r#"{{"file": "{file}", "preview_token": "{checked}"}}"#),
    );
    assert_eq!(error_code(&changed), "import_preview_stale");
    assert_eq!(wallets(&desk), before);
    std::fs::write(&file, SAMPLE).unwrap();
    let bad_key = desk.ask(
        "ui.connections.coinos.create",
        &format!(r#"{{"file": "{file}", "preview_token": "{checked}", "savings_key": "ypub-not-a-zpub"}}"#),
    );
    assert_eq!(error_code(&bad_key), "validation");
    let taken = desk.ask(
        "ui.connections.coinos.create",
        &format!(
            r#"{{"file": "{file}", "preview_token": "{checked}", "savings_key": "{ZPUB}", "labels": {{"savings": "Cold"}}}}"#
        ),
    );
    assert_eq!(error_code(&taken), "conflict");
    assert_eq!(wallets(&desk), before);
    let created = desk.ask(
        "ui.connections.coinos.create",
        &format!(r#"{{"file": "{file}", "preview_token": "{checked}", "savings_key": "{ZPUB}", "sync": true}}"#),
    );
    let created = data(&created);
    let made: Vec<(String, String)> = list(created, "wallets")
        .iter()
        .map(|w| {
            (
                path(w, &["kind"]).and_then(text).unwrap().to_owned(),
                path(w, &["label"]).and_then(text).unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        made,
        [
            ("coinosv3".to_owned(), "coinos v3 Spending".to_owned()),
            ("descriptor".to_owned(), "coinos Savings".to_owned()),
        ]
    );
    // No account wallet, so nothing synced here; both import on refresh.
    assert_eq!(get(created, "sync"), None);
    assert_eq!(list(created, "refresh").len(), 2);
    let after = wallets(&desk);
    let config = |label: &str| -> serde_json::Value {
        let (_, _, config) = after.iter().find(|(l, _, _)| l == label).unwrap();
        serde_json::from_str(config).unwrap()
    };
    let spending = config("coinos v3 Spending");
    assert_eq!(spending["source_format"], "coinosv3_csv");
    assert_eq!(spending["source_file"], file);
    let savings = config("coinos Savings");
    assert!(savings["descriptor"]
        .as_str()
        .unwrap()
        .starts_with("wpkh(xpub6CatWdiZ"));
    assert!(savings["change_descriptor"]
        .as_str()
        .unwrap()
        .ends_with("/1/*)"));
    // Nothing was imported: the rows arrive with the wallets' refresh.
    assert_eq!(
        desk.connection()
            .query_row("SELECT count(*) FROM transactions WHERE wallet_id IN (SELECT id FROM wallets WHERE kind IN ('coinosv3','descriptor'))", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}

const VPUB: &str = "vpub5Y6cjg78GGuNLsaPhmYsiw4gYX3HoQiRBiSwDaBXKUafCt9bNwWQiitDk5VZ5BVxYnQdwoTyXSs2JHRPAgjAvtbBrf8ZhDYe2jWAqvZVnsc";

fn treasury(desk: &Desk) {
    desk.change("INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at) VALUES('treasury','w','p','treasury','Treasury','asset','BTC','2025');");
}

#[test]
fn spending_refresh_follows_the_saved_id_after_its_label_is_reused() {
    let desk = Desk::new("desktop_coinos_unrecorded");
    treasury(&desk);
    let file = export(&desk);
    let preview = checked(&desk, &file);
    let created = desk.ask(
        "ui.connections.coinos.create",
        &serde_json::json!({"file":file, "preview_token":preview, "sync":true}).to_string(),
    );
    let wallets = list(data(&created), "wallets");
    let id = get(&wallets[0], "id").and_then(text).unwrap();
    assert_eq!(get(&wallets[0], "role").and_then(text), Some("coinosv3"));
    desk.change(
        "UPDATE wallets SET label='Renamed' WHERE kind='coinosv3';
         UPDATE wallets SET label='coinos v3 Spending' WHERE label='Cold';",
    );
    let synced = desk.ask(
        "ui.wallets.sync_checked",
        &serde_json::json!({
            "wallet":id, "expected_wallet_id":id, "process_journals":true,
            "expected_scope":{"workspace_id":"w","profile_id":"p"}
        })
        .to_string(),
    );
    let results = list(data(&synced), "results");
    assert_eq!(results.len(), 1);
    assert_eq!(get(&results[0], "wallet").and_then(text), Some("Renamed"));
    assert_eq!(get(&results[0], "status").and_then(text), Some("synced"));
    assert!(
        desk.connection()
            .query_row(
                "SELECT count(*) FROM transactions WHERE wallet_id=?",
                [id],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
            > 0
    );
}

#[test]
fn locking_during_account_sync_preserves_the_saved_bundle_and_refresh_targets() {
    use kassiber_net::test_support::{FakeService, Reply};
    use std::{sync::mpsc, time::Duration};
    let mut desk = Desk::new("desktop_coinos_unrecorded");
    treasury(&desk);
    let file = export(&desk);
    let preview = checked(&desk, &file);
    let (arrived, started) = mpsc::channel();
    let server = FakeService::start(move |_| {
        let _ = arrived.send(());
        Reply::json(200, "[]").chunked(1).held()
    })
    .unwrap();
    desk.env.remove("KASSIBER_NO_EGRESS");
    let mut daemon = support::Daemon::spawn(&desk, &[]);
    let args = serde_json::json!({
        "token":jwt(r#"{"id":"0wner-ro"}"#), "url":server.origin(),
        "file":file, "preview_token":preview, "savings_key":ZPUB, "sync":true
    });
    daemon.request(
        "ui.connections.coinos.create",
        "create",
        Some(&args.to_string()),
    );
    started.recv_timeout(Duration::from_secs(10)).unwrap();
    daemon.request("daemon.lock", "lock", None);
    let response = kassiber_pytext::loads(&daemon.terminal("create")).unwrap();
    let saved = data(&response);
    assert_eq!(
        path(saved, &["sync_error", "code"]).and_then(text),
        Some("cancelled")
    );
    let made = list(saved, "wallets");
    assert_eq!(made.len(), 3);
    let refresh = list(saved, "refresh");
    assert_eq!(refresh.len(), 2);
    for wallet in &made {
        let label = get(wallet, "label").unwrap();
        assert_eq!(
            refresh.contains(label),
            get(wallet, "role").and_then(text) != Some("coinos")
        );
        assert!(wallets(&desk)
            .iter()
            .any(|(name, _, _)| Some(name.as_str()) == text(label)));
    }
    let lock = kassiber_pytext::loads(&daemon.terminal("lock")).unwrap();
    assert_eq!(get(data(&lock), "locked"), Some(&Value::Bool(true)));
    daemon.step("stop", "daemon.shutdown", None);
    daemon.exit_cleanly();
    assert_eq!(server.requests().len(), 1);
}

fn backends(desk: &Desk) -> i64 {
    desk.connection()
        .query_row("SELECT count(*) FROM backends", [], |r| r.get(0))
        .unwrap()
}

/// A Savings key of another network family than the book's is refused
/// before any wallet is written; a key of the book's family gets the book's
/// own network (Codex review B1).
#[test]
fn a_savings_key_of_another_network_writes_nothing() {
    let desk = Desk::new("desktop_coinos_unrecorded");
    treasury(&desk);
    desk.change("INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,acknowledgements_json,inventory_digest,created_at) VALUES('p','env','regtest','[]','[]','','2025-01-01');");
    // An export naming no address or invoice, so the regtest book takes it.
    let file = desk.base_path().join("coinos-history-regtest.csv");
    std::fs::write(
        &file,
        format!("Date (UTC),Account,Type,Rail,Amount (sats),Fee (sats),Net (sats),Net (EUR at the time),Status,Transaction / payment hash,To,Invoice,Note\r\n2026-01-06 10:20:00,Spending,board,onchain,99500,0,99500,89.55,complete,{BOARD},,,\r\n"),
    )
    .unwrap();
    let file = file.to_string_lossy().into_owned();
    let checked = checked(&desk, &file);
    let before = wallets(&desk);
    let refused = desk.ask(
        "ui.connections.coinos.create",
        &format!(r#"{{"file": "{file}", "preview_token": "{checked}", "savings_key": "{ZPUB}"}}"#),
    );
    assert_eq!(error_code(&refused), "validation");
    assert!(format!("{refused:?}").contains("regtest"), "{refused:?}");
    assert_eq!(wallets(&desk), before);
    assert_eq!(backends(&desk), 0);
    let created = desk.ask(
        "ui.connections.coinos.create",
        &format!(r#"{{"file": "{file}", "preview_token": "{checked}", "savings_key": "{VPUB}"}}"#),
    );
    assert_eq!(list(data(&created), "wallets").len(), 2);
    let after = wallets(&desk);
    let (_, _, config) = after
        .iter()
        .find(|(l, _, _)| l == "coinos Savings")
        .unwrap();
    let config: serde_json::Value = serde_json::from_str(config).unwrap();
    assert_eq!(config["network"], "regtest");
}

/// A step that fails after earlier wallets were written undoes them all,
/// the account's key included, and answers with that step's own error.
#[test]
fn a_failure_after_a_write_leaves_nothing_behind() {
    let mut desk = Desk::new("desktop_coinos_unrecorded");
    treasury(&desk);
    let file = export(&desk);
    let checked = checked(&desk, &file);
    let token = jwt(r#"{"id":"0wner-ro"}"#);
    let before = wallets(&desk);
    desk.change(
        r#"INSERT OR REPLACE INTO settings VALUES('bootstrap_backend_tombstones','["coinos"]')"#,
    );
    let hidden = |desk: &Desk| {
        desk.connection()
            .query_row(
                "SELECT count(*) FROM settings, json_each(settings.value) AS names
         WHERE settings.key='bootstrap_backend_tombstones' AND names.value='coinos'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap()
    };
    for after in ["coinosv3", "savings"] {
        desk.env
            .insert("KASSIBER_RUST_TEST_COINOS_FAIL_AFTER".into(), after.into());
        let failed = desk.ask(
            "ui.connections.coinos.create",
            &format!(r#"{{"token": "{token}", "file": "{file}", "preview_token": "{checked}", "savings_key": "{ZPUB}"}}"#),
        );
        assert_eq!(error_code(&failed), "internal_error", "{after}");
        assert!(
            format!("{failed:?}").contains(&format!("after the {after} wallet")),
            "{failed:?}"
        );
        assert_eq!(wallets(&desk), before, "{after}");
        assert_eq!(backends(&desk), 0, "{after}");
        assert_eq!(
            hidden(&desk),
            1,
            "failed setup unhid an old backend after {after}"
        );
    }
    desk.env.remove("KASSIBER_RUST_TEST_COINOS_FAIL_AFTER");
    let created = desk.ask(
        "ui.connections.coinos.create",
        &format!(r#"{{"token": "{token}", "file": "{file}", "preview_token": "{checked}", "savings_key": "{ZPUB}"}}"#),
    );
    assert_eq!(list(data(&created), "wallets").len(), 3);
    assert_eq!(backends(&desk), 1);
    assert_eq!(hidden(&desk), 0);
}
