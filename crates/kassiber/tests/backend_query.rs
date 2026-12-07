//! `ui.backends.query` end to end through the daemon against owned loopback
//! Esplora fakes (docs/reference/backends.md#asking-a-backend): the request
//! asks only the named backend (else the book's default), never another;
//! `KASSIBER_NO_EGRESS`, offline mode, an unsupported question and refused
//! arguments contact nothing; and the answer carries no backend URL.

#![cfg(feature = "test-harness")]

mod support;

use std::fs;

use kassiber_net::test_support::{FakeService, Reply};
use kassiber_pyjson::Value;
use support::{path, text, Desk};

const TXID: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";

fn esplora() -> FakeService {
    FakeService::start(|request| {
        let target = request.target.as_str();
        if target.ends_with(&format!("/tx/{TXID}")) {
            Reply::json(
                200,
                &format!(
                    r#"{{"txid":"{TXID}","weight":561,"fee":705,
                        "status":{{"confirmed":true,"block_height":800000,"block_time":1690000000}}}}"#
                ),
            )
        } else if target.ends_with("/blocks/tip/height") {
            Reply::raw(200, "text/plain", b"800009")
        } else if target.ends_with("/fee-estimates") {
            Reply::json(200, r#"{"1":20.5,"3":12.0,"6":8.25,"144":1.0}"#)
        } else {
            Reply::json(404, "{}")
        }
    })
    .unwrap()
}

/// A book with Esplora backends `home` and `other`; `other` is the default.
fn desk(home: &FakeService, other: &FakeService) -> Desk {
    let desk = Desk::new("backend_query");
    for (name, service) in [("home", home), ("other", other)] {
        desk.setup_cli(&[
            "backends",
            "create",
            name,
            "--kind",
            "esplora",
            "--url",
            &format!("{}/api", service.origin()),
            "--network",
            "regtest",
        ]);
    }
    desk.setup_cli(&["backends", "set-default", "other"]);
    desk
}

fn answer(desk: &Desk, args: &str) -> Value {
    answer_of(desk, "ui.backends.query", args)
}

fn answer_of(desk: &Desk, kind: &str, args: &str) -> Value {
    let response = desk.ask(kind, args);
    assert_eq!(support::kind_of(&response), kind, "{response:?}");
    path(&response, &["data"]).unwrap().clone()
}

fn error_code(desk: &Desk, kind: &str, args: &str) -> String {
    let response = desk.ask(kind, args);
    assert_eq!(support::kind_of(&response), "error", "{response:?}");
    path(&response, &["error", "code"])
        .and_then(text)
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn refusals_contact_nothing() {
    let (home, other) = (esplora(), esplora());
    let mut desk = desk(&home, &other);

    // KASSIBER_NO_EGRESS (the desk's default environment) refuses at the gate.
    let code = error_code(&desk, "ui.backends.query", r#"{"question": "fees"}"#);
    assert_ne!(code, "validation");

    desk.env.remove("KASSIBER_NO_EGRESS");

    // Offline mode refuses before any request.
    let offline = desk.env["KASSIBER_OFFLINE_PREFERENCE_FILE"].clone();
    fs::write(&offline, "{\"enabled\": true, \"schema_version\": 1}\n").unwrap();
    let code = error_code(&desk, "ui.backends.query", r#"{"question": "fees"}"#);
    assert_ne!(code, "validation");
    fs::remove_file(&offline).unwrap();

    // A hidden parameter or an unknown question is refused first.
    for args in [
        r#"{"question": "fees", "path": "/admin"}"#,
        r#"{"question": "getpeerinfo"}"#,
        r#"{"question": "tx_status", "txid": "zz"}"#,
        r#"{"question": "fees", "backend": "missing"}"#,
    ] {
        error_code(&desk, "ui.backends.query", args);
    }

    // Esplora cannot answer sync progress: said without contacting it.
    let unsupported = answer(&desk, r#"{"question": "sync_status", "backend": "home"}"#);
    assert_eq!(
        path(&unsupported, &["supported"]),
        Some(&Value::Bool(false))
    );
    assert!(path(&unsupported, &["reason"]).and_then(text).is_some());

    assert!(home.paths().is_empty(), "{:?}", home.paths());
    assert!(other.paths().is_empty(), "{:?}", other.paths());
}

#[test]
fn only_the_chosen_backend_is_asked() {
    let (home, other) = (esplora(), esplora());
    let mut desk = desk(&home, &other);
    desk.env.remove("KASSIBER_NO_EGRESS");

    // Without a name, the book's default answers.
    let fees = answer(&desk, r#"{"question": "fees"}"#);
    assert_eq!(
        path(&fees, &["backend", "name"]).and_then(text),
        Some("other")
    );
    let first = &support::list(&fees, &["answer", "estimates"])[0];
    assert_eq!(path(first, &["sat_per_vb"]), Some(&Value::Float(20.5)));
    assert_eq!(other.paths(), vec!["GET /api/fee-estimates".to_owned()]);
    assert!(home.paths().is_empty());

    // A named backend answers alone.
    let status = answer(
        &desk,
        &format!(r#"{{"question": "tx_status", "txid": "{TXID}", "backend": "home"}}"#),
    );
    assert_eq!(
        path(&status, &["answer", "confirmations"]),
        Some(&Value::Int(10.into()))
    );
    assert_eq!(
        path(&status, &["answer", "fee_sat"]),
        Some(&Value::Int(705.into()))
    );
    assert_eq!(
        home.paths(),
        vec![
            format!("GET /api/tx/{TXID}"),
            "GET /api/blocks/tip/height".to_owned()
        ]
    );
    assert_eq!(other.paths().len(), 1);

    // No URL in any answer.
    let shown = format!("{fees:?}{status:?}");
    assert!(!shown.contains("127.0.0.1"), "{shown}");
}

const SCRIPT: &str = "0014751e76e8199196d454941c45d1b3a323f1433bd6";
const TIP: &str = "000000000019d6689c085ae165831e934ff763ae46a2a6c172b3f1b60a8ce26f";

fn coin(n: u8) -> String {
    format!("{n:02x}").repeat(32)
}

/// An Esplora fake that sees coin 1 (as the book does) and an extra coin 3
/// on the wallet's script; coin 2, which the book holds, is spent.
fn node() -> FakeService {
    FakeService::start(|request| {
        let target = request.target.as_str();
        if target.ends_with("/blocks/tip/hash") {
            Reply::raw(200, "text/plain", TIP.as_bytes())
        } else if target.ends_with("/blocks/tip/height") {
            Reply::raw(200, "text/plain", b"321")
        } else if target.contains("/scripthash/") && target.ends_with("/utxo") {
            Reply::json(
                200,
                &format!(
                    r#"[{{"txid":"{}","vout":0,"value":100000,"status":{{"confirmed":true}}}},
                        {{"txid":"{}","vout":2,"value":7,"status":{{"confirmed":false}}}}]"#,
                    coin(1),
                    coin(3)
                ),
            )
        } else {
            Reply::json(404, "{}")
        }
    })
    .unwrap()
}

/// A descriptor wallet `hot` synced from `home`, holding coins 1 and 2.
fn chain_wallet(desk: &Desk) {
    desk.change(&format!(
        r#"INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
            ('hot','w','p','Hot','descriptor','{{"backend":"home","descriptor":"wpkh(synthetic)","network":"regtest"}}','2025');
           INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,backend_name,backend_kind,chain,network,asset,amount,
             txid,vout,outpoint,confirmation_status,script_pubkey,anon_history_json,first_seen_at,last_seen_at,raw_json) VALUES
            ('c1','w','p','hot','home','esplora','bitcoin','regtest','BTC',100000000,'{a}',0,'{a}:0','confirmed','{SCRIPT}','[]','2025','2025','{{}}'),
            ('c2','w','p','hot','home','esplora','bitcoin','regtest','BTC',5000000,'{b}',1,'{b}:1','confirmed','{SCRIPT}','[]','2025','2025','{{}}');
           INSERT INTO wallet_utxo_refreshes(wallet_id,workspace_id,profile_id,backend_name,backend_kind,chain,network,observed_count,
             active_count,last_seen_at) VALUES ('hot','w','p','home','esplora','bitcoin','regtest',2,2,'2025-03-05');"#,
        a = coin(1),
        b = coin(2),
    ));
}

#[test]
fn a_holdings_check_stores_the_backends_total_and_lists_differences() {
    let (home, other) = (node(), esplora());
    let mut desk = desk(&home, &other);
    chain_wallet(&desk);

    // Refused before anything is contacted: no egress, an unknown argument,
    // a wallet that is not chain-synced.
    let code = error_code(
        &desk,
        "ui.wallets.checkpoints.check",
        r#"{"wallet": "hot", "backend": "home"}"#,
    );
    assert_ne!(code, "validation");
    desk.env.remove("KASSIBER_NO_EGRESS");
    for args in [
        r#"{"wallet": "hot", "url": "http://elsewhere"}"#,
        r#"{"wallet": "Lightning"}"#,
    ] {
        assert_eq!(
            error_code(&desk, "ui.wallets.checkpoints.check", args),
            "validation"
        );
    }
    assert!(home.paths().is_empty(), "{:?}", home.paths());

    let checked = answer_of(
        &desk,
        "ui.wallets.checkpoints.check",
        r#"{"wallet": "hot", "backend": "home"}"#,
    );
    assert_eq!(path(&checked, &["origin"]).and_then(text), Some("node"));
    assert_eq!(
        path(&checked, &["scope"]).and_then(text),
        Some("known_scripts_unspent_at_tip")
    );
    assert_eq!(
        path(&checked, &["note"]).and_then(text),
        Some(format!("Block 321 ({TIP})").as_str())
    );
    let check = path(&checked, &["check"]).unwrap();
    assert_eq!(path(check, &["tip_height"]), Some(&Value::Int(321.into())));
    let differences = path(check, &["differences"]).unwrap();
    for (key, count) in [
        ("spent_on_backend", 1),
        ("not_in_book", 1),
        ("amount_differs", 0),
    ] {
        assert_eq!(
            path(differences, &[key, "count"]),
            Some(&Value::Int(count.into())),
            "{key}"
        );
    }
    let shown = format!("{checked:?}");
    assert!(
        !shown.contains("127.0.0.1") && !shown.contains(SCRIPT),
        "{shown}"
    );
    // One script, asked once; the tip before and after.
    assert_eq!(home.paths().len(), 5, "{:?}", home.paths());
    assert!(other.paths().is_empty());

    // Stored: the list shows it as the wallet's backend checkpoint.
    let listed = answer_of(&desk, "ui.wallets.checkpoints.list", r#"{"wallet": "hot"}"#);
    assert!(format!("{listed:?}").contains("known_scripts_unspent_at_tip"));
}

#[test]
fn holdings_check_refuses_esplora_when_a_stored_coin_lacks_script_and_address() {
    let (home, other) = (node(), esplora());
    let mut desk = desk(&home, &other);
    chain_wallet(&desk);
    desk.change(&format!(
        r#"INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,backend_name,backend_kind,chain,network,asset,amount,
             txid,vout,outpoint,confirmation_status,script_pubkey,address,anon_history_json,first_seen_at,last_seen_at,raw_json) VALUES
            ('c3','w','p','hot','home','esplora','bitcoin','regtest','BTC',25000000,'{c}',0,'{c}:0','confirmed','','','[]','2025','2025','{{}}');"#,
        c = coin(9),
    ));
    desk.env.remove("KASSIBER_NO_EGRESS");

    assert_eq!(
        error_code(
            &desk,
            "ui.wallets.checkpoints.check",
            r#"{"wallet": "hot", "backend": "home"}"#,
        ),
        "validation"
    );
    assert!(home.paths().is_empty(), "{:?}", home.paths());
    let listed = answer_of(&desk, "ui.wallets.checkpoints.list", r#"{"wallet": "hot"}"#);
    assert!(!format!("{listed:?}").contains("known_scripts_unspent_at_tip"));
}

#[test]
fn deleted_seeded_backend_is_refused_before_any_request() {
    let (home, other) = (esplora(), esplora());
    let mut desk = desk(&home, &other);
    desk.env.remove("KASSIBER_NO_EGRESS");

    // Delete the built-in seeded `mempool` backend; querying it by name must
    // fail closed instead of falling back to the unmerged runtime seed.
    desk.setup_cli(&["backends", "delete", "mempool"]);
    let code = error_code(
        &desk,
        "ui.backends.query",
        r#"{"question": "fees", "backend": "mempool"}"#,
    );
    assert_ne!(code, "validation");
    assert!(home.paths().is_empty());
    assert!(other.paths().is_empty());
}

#[test]
fn sync_status_known_blocks_survives_ai_redaction() {
    let payload = kassiber_pytext::loads(
        r#"{"question":"sync_status","supported":true,"answer":{"chain":"main","blocks":850000,"known_blocks":850010,"verification_progress":0.9999,"synced":false}}"#,
    )
    .unwrap();
    let redacted = kassiber_ai::redact::redact_ai_tool_result(&payload);
    assert_eq!(
        path(&redacted, &["answer", "blocks"]),
        Some(&Value::Int(850000.into()))
    );
    assert_eq!(
        path(&redacted, &["answer", "known_blocks"]),
        Some(&Value::Int(850010.into()))
    );
}
