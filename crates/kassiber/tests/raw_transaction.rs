//! `ui.transactions.raw` end to end through the daemon against owned
//! loopback Electrum fakes
//! (docs/reference/privacy-and-security.md#external-requests-complete-list).
//! Only an explicit lookup asks, only the wallet's own server, and never
//! while offline mode, `KASSIBER_NO_EGRESS` or the Privacy setting forbid it.
#![cfg(feature = "test-harness")]
mod support;

use kassiber_net::test_support::FakeElectrum;
use serde_json::{json, Value};
use std::fs;
use support::Desk;

const TXID: &str = "4b01e7b3c8b285c6b1151720d4467564813a8048a80b17f5b0521c9d0aedff66";
const GENESIS: &str = "0100000000000000000000000000000000000000000000000000000000000000\
                       000000003ba3edfd7a7b12b27ac72c3e67768f617fc81bc3888a51323a9fb8aa\
                       4b1e5e4a29ab5f49ffff001d1dac2b7c";

fn session(header: &str, tx: Option<&str>) -> Vec<(usize, String)> {
    [
        Some(json!(["Fulcrum", "1.4"])),
        Some(json!(header)),
        tx.map(|tx| json!(tx)),
    ]
    .into_iter()
    .flatten()
    .enumerate()
    .map(|(i, result)| (1, format!("{}\n", json!({"id": i + 1, "result": result}))))
    .collect()
}

#[test]
fn missing_bytes_only_ask_the_synced_wallets_own_server_on_request() {
    let hex = format!(
        "0200000001{}0000000000ffffffff01e803000000000000015100000000",
        "00".repeat(32)
    );
    let home = FakeElectrum::sessions(vec![
        session("00", None),
        session(GENESIS, Some(&hex.replace("e803", "e903"))),
        session(GENESIS, Some(&hex)),
    ])
    .unwrap();
    let spare = FakeElectrum::script(session(GENESIS, Some(&hex))).unwrap();
    let mut desk = Desk::new("raw_transaction");
    let preference = desk.env["KASSIBER_WALLET_BACKEND_LOOKUP_FILE"].clone();
    let offline = desk.env["KASSIBER_OFFLINE_PREFERENCE_FILE"].clone();
    desk.change(&format!(
        r#"INSERT INTO backends(name,kind,chain,network,url,config_json,created_at,updated_at) VALUES
        ('raw-home','electrum','bitcoin','main','{}','{{"infrastructure_owner":"self"}}','2025','2025'),
        ('raw-spare','electrum','bitcoin','main','{}','{{"infrastructure_owner":"self"}}','2025','2025');
        INSERT OR REPLACE INTO settings(key,value) VALUES ('default_backend','raw-spare');
        INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
        ('raw-wallet','w','p','Raw','address','{{"addresses":["bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu"],"chain":"bitcoin","network":"main","backend":"raw-home","last_synced_at":"2025-06-01T00:00:00Z"}}','2025');
        INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,
        occurred_at,direction,asset,amount,fee,created_at) VALUES('raw-row','w','p','raw-wallet','{TXID}','txid',
        'raw-fingerprint','2026','inbound','BTC',1000000,0,'2026');
        INSERT INTO wallet_utxo_refreshes(wallet_id,workspace_id,profile_id,backend_name,backend_kind,chain,network,last_seen_at)
        VALUES('raw-wallet','w','p','raw-home','electrum','bitcoin','main','2025');"#,
        home.url(),
        spare.url()
    ));
    let ask = |desk: &Desk, args: &Value| -> Value {
        let reply = desk.ask("ui.transactions.raw", &args.to_string());
        serde_json::from_str(&kassiber_pyjson::dumps(&reply, &Default::default()).unwrap()).unwrap()
    };
    let scope = json!({"profile_id": "p", "workspace_id": "w"});
    let plain = json!({"expected_scope": scope, "row": "raw-row"});
    let mut lookup = plain.clone();
    lookup["lookup"] = json!("wallet_electrum");
    let unavailable = json!({"supported": false});

    // Without the open book's scope nothing is read.
    assert!(ask(&desk, &json!({"row": "raw-row"}))["error"].is_object());
    let mut other = lookup.clone();
    other["expected_scope"]["profile_id"] = json!("other");
    assert!(ask(&desk, &other)["error"].is_object());

    assert_eq!(
        ask(&desk, &lookup)["data"],
        unavailable,
        "KASSIBER_NO_EGRESS"
    );
    desk.env.remove("KASSIBER_NO_EGRESS");
    fs::write(&offline, r#"{"enabled":true,"schema_version":1}"#).unwrap();
    assert_eq!(ask(&desk, &lookup)["data"], unavailable, "offline mode");
    fs::remove_file(offline).unwrap();
    for setting in [r#"{"enabled":false,"schema_version":1}"#, "{"] {
        fs::write(&preference, setting).unwrap();
        assert_eq!(ask(&desk, &lookup)["data"], unavailable, "{setting}");
    }
    fs::remove_file(preference).unwrap();
    assert_eq!(ask(&desk, &plain)["data"], unavailable, "no lookup asked");
    desk.change("UPDATE backends SET config_json='{}' WHERE name='raw-home'");
    assert_eq!(
        ask(&desk, &lookup)["data"],
        unavailable,
        "someone else's server"
    );
    desk.change(
        r#"UPDATE backends SET config_json='{"infrastructure_owner":"self"}' WHERE name='raw-home'"#,
    );
    // The wallet follows the book's default, which changed after its sync.
    let config = |sql: &str| {
        desk.change(&format!(
            "UPDATE wallets SET config_json={sql} WHERE id='raw-wallet'"
        ))
    };
    config("json_remove(config_json,'$.backend')");
    assert_eq!(
        ask(&desk, &lookup)["data"],
        unavailable,
        "a server never synced"
    );
    config("json_set(config_json,'$.backend','raw-home')");
    desk.change(&format!(
        r#"UPDATE transactions SET raw_json='{{"raw_hex":"{hex}"}}' WHERE id='raw-row'"#
    ));
    let stored = ask(&desk, &lookup);
    assert_eq!(stored["data"]["hex"], hex, "stored bytes need no server");
    assert_eq!(stored["data"]["source"], "local");
    desk.change("UPDATE transactions SET raw_json='{}' WHERE id='raw-row'");
    assert!(home.requests().is_empty() && spare.requests().is_empty());

    assert_eq!(ask(&desk, &lookup)["data"]["reason"], "electrum_failed");
    assert_eq!(
        home.requests().len(),
        2,
        "the wrong network never learns the transaction ID"
    );
    assert!(
        ask(&desk, &lookup)["error"].is_object(),
        "another transaction's bytes"
    );
    let reply = ask(&desk, &lookup);
    assert_eq!(reply["data"]["hex"], hex, "{reply}");
    assert_eq!(reply["data"]["source"], "wallet_electrum");
    assert!(!reply["data"]["fields"].as_array().unwrap().is_empty());
    let requests = home.requests();
    assert_eq!(requests.len(), 8);
    let last: Value = serde_json::from_str(&requests[7]).unwrap();
    assert_eq!(last["method"], "blockchain.transaction.get");
    assert_eq!(last["params"], json!([TXID]));
    assert!(spare.requests().is_empty(), "never the default server");
    assert_eq!(ask(&desk, &plain)["data"], unavailable, "nothing is stored");
}

/// serde_json before 1.0.157 followed its private raw-value key without a
/// depth limit, so one short server reply aborted the whole process
/// (RUSTSEC-2026-0650).
#[test]
fn a_deeply_nested_server_reply_is_an_error_and_not_a_crash() {
    let mut nested = "1".to_string();
    for _ in 0..400 {
        let text = format!("{}{nested}{}", "[".repeat(120), "]".repeat(120))
            .replace('\\', "\\u005c")
            .replace('"', "\\u0022");
        nested = format!(r#"{{"$serde_json::private::RawValue":"{text}"}}"#);
    }
    let server = FakeElectrum::script(vec![(1, nested + "\n")]).unwrap();
    let mut desk = Desk::new("nested_server_reply");
    desk.env.remove("KASSIBER_NO_EGRESS");
    let reply = desk.ask(
        "ui.backends.electrum.test",
        &json!({"url": server.url()}).to_string(),
    );
    let reply = kassiber_pyjson::dumps(&reply, &Default::default()).unwrap();
    assert_eq!(server.requests().len(), 1, "{reply}");
    assert!(
        reply.contains("did not respond with Electrum-format JSON"),
        "{reply}"
    );
}
