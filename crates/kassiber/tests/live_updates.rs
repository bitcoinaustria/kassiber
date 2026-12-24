//! `ui.wallets.live_updates` end to end through the daemon against an owned
//! loopback Electrum server
//! (docs/reference/privacy-and-security.md#external-requests-complete-list).
#![cfg(feature = "test-harness")]
mod support;

use kassiber_net::test_support::FakeJsonRpc;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use support::{Daemon, Desk};

const KEY: &str = "tpubD6NzVbkrYhZ4YNMyR58196b7FMyx5eXHTt7rzpoicpbcr3t1iwGbvm2HNfVHDbmGx9XNVHv7NxJoqago4HyeuuQAeen37uT6K3juYEJzjF6";
/// Signet's genesis block header.
const GENESIS: &str = "0100000000000000000000000000000000000000000000000000000000000000\
                       000000003ba3edfd7a7b12b27ac72c3e67768f617fc81bc3888a51323a9fb8aa\
                       4b1e5e4a008f4d5fae77031e8ad22203";

/// A Signet server without any payment, recording each method it is asked.
fn server(asked: Arc<Mutex<Vec<String>>>) -> FakeJsonRpc {
    FakeJsonRpc::start(0, move |line| {
        let request: Value = serde_json::from_str(line).unwrap();
        let method = request["method"].as_str().unwrap().to_owned();
        let result = match method.as_str() {
            "server.version" => json!(["Fulcrum", "1.4"]),
            "blockchain.headers.subscribe" => json!({"height": 0, "hex": GENESIS}),
            "blockchain.block.header" => json!(GENESIS),
            "blockchain.block.headers" => json!({"count": 1, "hex": GENESIS, "max": 2016}),
            "blockchain.scripthash.get_history" => json!([]),
            _ => Value::Null,
        };
        asked.lock().unwrap().push(method);
        json!({"id": request["id"], "result": result}).to_string()
    })
    .unwrap()
}

fn desk(url: &str) -> Desk {
    let mut desk = Desk::new("live_updates");
    desk.env.remove("KASSIBER_NO_EGRESS");
    let config = json!({"descriptor": format!("wpkh({KEY}/0/*)"), "change_descriptor": format!("wpkh({KEY}/1/*)"),
        "chain": "bitcoin", "network": "signet", "backend": "own"});
    desk.change(&format!(
        r#"INSERT INTO backends(name,kind,chain,network,url,config_json,created_at,updated_at) VALUES
        ('own','electrum','bitcoin','signet','{url}','{{"infrastructure_owner":"self"}}','2025','2025');
        INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,
        acknowledgements_json,inventory_digest,created_at) VALUES('p','network','signet','{{}}','{{}}','test','2025');
        INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
        ('live','w','p','Live','descriptor','{config}','2025');"#
    ));
    desk
}

fn parsed(line: &str) -> Value {
    serde_json::from_str(line).unwrap()
}

/// The terminal reply to one request; everything else read before it goes to
/// `events`.
fn ask(daemon: &mut Daemon, kind: &str, mut args: Value, events: &mut Vec<Value>) -> Value {
    args["expected_scope"] = json!({"workspace_id": "w", "profile_id": "p"});
    let id = format!("r{}", daemon.rows.len());
    daemon.request(kind, &id, Some(&args.to_string()));
    loop {
        let reply = parsed(&daemon.read());
        if reply["request_id"] == id && !reply["kind"].as_str().unwrap().ends_with(".progress") {
            return reply;
        }
        events.push(reply);
    }
}

#[test]
fn a_switched_on_wallet_connects_syncs_only_itself_and_stops_when_offline() {
    const LIVE: &str = "ui.wallets.live_updates";
    const SYNC: &str = "ui.wallets.sync_checked";
    let asked = Arc::new(Mutex::new(Vec::new()));
    let server = server(asked.clone());
    let desk = desk(server.url());
    let mut daemon = Daemon::spawn(&desk, &[]);
    let mut events = Vec::new();
    let sync = |binding: Option<&Value>| {
        let mut args = json!({"wallet": "Live", "expected_wallet_id": "live",
            "force_full": false, "process_journals": false});
        if let Some(binding) = binding {
            args["live_binding"] = binding.clone();
        }
        args
    };

    // A wallet that never synced is not offered.
    let list = ask(&mut daemon, LIVE, json!({}), &mut events);
    assert_eq!(list["data"]["wallets"], json!([]), "{list}");
    assert!(asked.lock().unwrap().is_empty());
    let synced = ask(&mut daemon, SYNC, sync(None), &mut events);
    assert_eq!(synced["data"]["results"][0]["status"], "synced", "{synced}");
    asked.lock().unwrap().clear();

    // Listing it, switching nothing on, and a consent for another server or
    // wallet reach nothing.
    let list = ask(&mut daemon, LIVE, json!({}), &mut events);
    let row = &list["data"]["wallets"][0];
    assert_eq!(
        (&row["wallet"], &row["state"]),
        (&json!("live"), &json!("off"))
    );
    assert!(!list.to_string().contains("tpub"));
    let binding = row["binding"].clone();
    let on = json!({"on": [{"wallet": "live", "binding": binding}]});
    for on in [json!([]), json!([{"wallet": "live", "binding": "0"}])] {
        let reply = ask(&mut daemon, LIVE, json!({"on": on}), &mut events);
        assert_eq!(reply["data"]["wallets"][0]["state"], "off");
    }
    let refused = ask(&mut daemon, SYNC, sync(Some(&json!("0"))), &mut events);
    assert_eq!(refused["error"]["code"], "stale_context", "{refused}");
    assert!(asked.lock().unwrap().is_empty(), "{:?}", asked.lock());

    // Switched on: it connects, subscribes and asks for a sync.
    events.clear();
    ask(&mut daemon, LIVE, on.clone(), &mut events);
    while !events
        .iter()
        .any(|e| e["kind"] == format!("{LIVE}.changed"))
    {
        events.push(parsed(&daemon.read()));
    }
    let event = events.pop().unwrap();
    assert_eq!(event["event"], true);
    assert_eq!(event["data"], json!({"wallets": ["live"], "state": "live"}));
    let subscribed = std::mem::take(&mut *asked.lock().unwrap());
    assert_eq!(subscribed[0], "server.version");
    assert!(subscribed.len() > 20);
    assert!(subscribed[1..]
        .iter()
        .all(|method| method == "blockchain.scripthash.subscribe"));
    let synced = ask(&mut daemon, SYNC, sync(Some(&binding)), &mut events);
    assert_eq!(synced["data"]["results"][0]["status"], "synced", "{synced}");

    // Offline mode ends it, and naming it again reaches nothing.
    let off = ask(
        &mut daemon,
        "ui.network.offline.set",
        json!({"enabled": true}),
        &mut events,
    );
    assert_eq!(off["data"]["offline"], true, "{off}");
    let list = ask(&mut daemon, LIVE, json!({}), &mut events);
    assert_eq!(list["data"]["wallets"][0]["state"], "off", "{list}");
    asked.lock().unwrap().clear();
    let reply = ask(&mut daemon, LIVE, on, &mut events);
    assert_eq!(reply["data"]["wallets"][0]["state"], "connecting");
    // An unrelated round trip after the attempt had its turn.
    let list = ask(&mut daemon, LIVE, json!({"on": []}), &mut events);
    assert_eq!(list["data"]["wallets"][0]["state"], "off");
    assert!(asked.lock().unwrap().is_empty());
    daemon.close_stdin();
    daemon.exit_cleanly();
}
