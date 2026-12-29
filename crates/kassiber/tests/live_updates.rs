//! `ui.wallets.live_updates` end to end through the daemon against an owned
//! loopback Electrum server
//! (docs/reference/privacy-and-security.md#external-requests-complete-list).
#![cfg(feature = "test-harness")]
mod support;

use kassiber_net::test_support::FakeJsonRpc;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use support::{Daemon, Desk};

const KEY: &str = "tpubD6NzVbkrYhZ4YNMyR58196b7FMyx5eXHTt7rzpoicpbcr3t1iwGbvm2HNfVHDbmGx9XNVHv7NxJoqago4HyeuuQAeen37uT6K3juYEJzjF6";
/// Signet's genesis block header.
const GENESIS: &str = "0100000000000000000000000000000000000000000000000000000000000000\
                       000000003ba3edfd7a7b12b27ac72c3e67768f617fc81bc3888a51323a9fb8aa\
                       4b1e5e4a008f4d5fae77031e8ad22203";

const LIVE: &str = "ui.wallets.live_updates";
const SYNC: &str = "ui.wallets.sync_checked";
const DEFAULT: &str = "ui.backends.set_default";

/// A Signet server without any payment, recording each method it is asked. It
/// keeps new connections waiting while `silent`.
fn server(asked: Arc<Mutex<Vec<String>>>, silent: Arc<AtomicBool>) -> FakeJsonRpc {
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
        let greeting = method == "server.version";
        asked.lock().unwrap().push(method);
        // Not for ever: a failed test still has to end this thread.
        for _ in 0..4000 {
            if !greeting || !silent.load(SeqCst) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        json!({"id": request["id"], "result": result}).to_string()
    })
    .unwrap()
}

fn desk(url: &str) -> Desk {
    let mut desk = Desk::new("live_updates");
    desk.env.remove("KASSIBER_NO_EGRESS");
    let config = json!({"descriptor": format!("wpkh({KEY}/0/*)"), "change_descriptor": format!("wpkh({KEY}/1/*)"),
        "chain": "bitcoin", "network": "signet"});
    desk.change(&format!(
        r#"INSERT INTO backends(name,kind,chain,network,url,config_json,created_at,updated_at) VALUES
        ('own','electrum','bitcoin','signet','{url}','{{"infrastructure_owner":"self"}}','2025','2025'),
        ('other','electrum','bitcoin','signet','tcp://127.0.0.1:9','{{"infrastructure_owner":"self"}}','2025','2025');
        INSERT OR REPLACE INTO settings(key,value) VALUES('default_backend','own');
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

fn sync(binding: Option<&Value>) -> Value {
    let mut args = json!({"wallet": "Live", "expected_wallet_id": "live",
        "force_full": false, "process_journals": false});
    if let Some(binding) = binding {
        args["live_binding"] = binding.clone();
    }
    args
}

/// Reads until the wallet's connection reports `state`.
fn until_state(daemon: &mut Daemon, events: &mut Vec<Value>, state: &str) {
    let wanted = json!({"wallets": ["live"], "state": state});
    let kind = format!("{LIVE}.changed");
    while !events
        .iter()
        .any(|event| event["kind"] == kind.as_str() && event["data"] == wanted)
    {
        events.push(parsed(&daemon.read()));
    }
    events.clear();
}

#[test]
fn a_switched_on_wallet_connects_syncs_only_itself_and_stops_when_offline() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let server = server(asked.clone(), Default::default());
    let desk = desk(server.url());
    let mut daemon = Daemon::spawn(&desk, &[]);
    let mut events = Vec::new();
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
    let on = json!({"on": {"live": binding}});
    for on in [json!({}), json!({"live": "0"})] {
        let reply = ask(&mut daemon, LIVE, json!({"on": on}), &mut events);
        assert_eq!(reply["data"]["wallets"][0]["state"], "off");
    }
    let refused = ask(&mut daemon, SYNC, sync(Some(&json!("0"))), &mut events);
    assert_eq!(refused["error"]["code"], "stale_context", "{refused}");
    assert!(asked.lock().unwrap().is_empty(), "{:?}", asked.lock());

    // Switched on: it connects, subscribes and asks for a sync.
    events.clear();
    ask(&mut daemon, LIVE, on.clone(), &mut events);
    until_state(&mut daemon, &mut events, "live");
    let subscribed = std::mem::take(&mut *asked.lock().unwrap());
    assert_eq!(subscribed[0], "server.version");
    assert!(subscribed.len() > 20);
    assert!(subscribed[1..]
        .iter()
        .all(|method| method == "blockchain.scripthash.subscribe"));
    let synced = ask(&mut daemon, SYNC, sync(Some(&binding)), &mut events);
    assert_eq!(synced["data"]["results"][0]["status"], "synced", "{synced}");

    // Another default server was never consented to: the connection ends, and
    // the new server is not contacted under the old yes.
    let default = |name: &str| json!({"name": name});
    ask(&mut daemon, DEFAULT, default("other"), &mut events);
    until_state(&mut daemon, &mut events, "connecting");
    let moved = ask(&mut daemon, LIVE, on.clone(), &mut events);
    let row = &moved["data"]["wallets"][0];
    assert_eq!(
        (&row["backend"], &row["state"]),
        (&json!("other"), &json!("off"))
    );
    assert_ne!(row["binding"], binding);
    ask(&mut daemon, DEFAULT, default("own"), &mut events);
    ask(&mut daemon, LIVE, on.clone(), &mut events);
    until_state(&mut daemon, &mut events, "live");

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
    let list = ask(&mut daemon, LIVE, json!({"on": {}}), &mut events);
    assert_eq!(list["data"]["wallets"][0]["state"], "off");
    assert!(asked.lock().unwrap().is_empty());
    daemon.close_stdin();
    daemon.exit_cleanly();
}

/// The user did not ask for it: such a sync answers reads beside it, ends for
/// anything else, and leaves the wallet as it was unless it succeeds.
#[test]
fn a_live_sync_gives_way_and_leaves_nothing_behind() {
    let silent = Arc::new(AtomicBool::new(false));
    let asked = Arc::new(Mutex::new(Vec::new()));
    let server = server(asked.clone(), silent.clone());
    let desk = desk(server.url());
    let mut daemon = Daemon::spawn(&desk, &[]);
    let mut events = Vec::new();
    ask(&mut daemon, SYNC, sync(None), &mut events);
    let list = ask(&mut daemon, LIVE, json!({}), &mut events);
    let binding = list["data"]["wallets"][0]["binding"].clone();
    let state = || {
        let mut rows = desk.tables()["freshness_source_states"].clone();
        rows.retain(|row| row.contains("onchain_wallet:live"));
        assert_eq!(rows.len(), 1);
        rows
    };
    let fresh = state();
    // The user's sync of another wallet, cut off by a crash.
    desk.change(
        "INSERT INTO freshness_jobs(id,profile_id,job_type,source_key,source_type,source_label,
         status,phase,payload_json,created_at,updated_at) VALUES('cut','p','onchain_wallet_history',
         'onchain_wallet:two','onchain_wallet','Two','running','backend_fetch','{}','2025','2025')",
    );

    silent.store(true, SeqCst);
    asked.lock().unwrap().clear();
    let mut args = sync(Some(&binding));
    args["expected_scope"] = json!({"workspace_id": "w", "profile_id": "p"});
    daemon.request(SYNC, "quiet", Some(&args.to_string()));
    while parsed(&daemon.read())["data"]["phase"] != "backend_fetch" {}
    let patience = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while asked.lock().unwrap().is_empty() {
        assert!(std::time::Instant::now() < patience, "{:#?}", daemon.rows);
    }
    events.clear();
    let answered = |events: &[Value]| {
        events
            .iter()
            .find(|e| e["request_id"] == "quiet" && e["kind"] == SYNC)
            .cloned()
    };
    let read = ask(&mut daemon, "ui.wallets.list", json!({}), &mut events);
    assert!(read["data"]["wallets"].is_array(), "{read}");
    assert_eq!(answered(&events), None, "the sync goes on beside a read");
    let started = std::time::Instant::now();
    let change = json!({"name": "other"});
    let changed = ask(&mut daemon, DEFAULT, change, &mut events);
    assert!(changed["error"].is_null(), "{changed}");
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
    let ended = answered(&events).expect("ended before the change");
    assert_ne!(ended["data"]["results"][0]["status"], "synced");
    assert_eq!(state(), fresh);

    // An unreachable server is no reason either, except for the user's own sync.
    let back = json!({"name": "own"});
    ask(&mut daemon, DEFAULT, back, &mut events);
    silent.store(false, SeqCst);
    drop(server);
    let failed = ask(&mut daemon, SYNC, sync(Some(&binding)), &mut events);
    assert_eq!(failed["data"]["results"][0]["status"], "error", "{failed}");
    assert_eq!(state(), fresh);
    let states = desk.tables()["freshness_source_states"].join("");
    assert!(!states.contains("onchain_wallet:two"), "{states}");
    ask(&mut daemon, SYNC, sync(None), &mut events);
    assert_ne!(state(), fresh);
    daemon.close_stdin();
    daemon.exit_cleanly();
}

/// Every page stays readable while the user's own sync runs, the ones that
/// recalculate first included. A change still waits for it.
#[test]
fn pages_stay_readable_beside_the_users_sync() {
    let silent = Arc::new(AtomicBool::new(true));
    let asked = Arc::new(Mutex::new(Vec::new()));
    let server = server(asked.clone(), silent.clone());
    let desk = desk(server.url());
    let mut daemon = Daemon::spawn(&desk, &[]);
    let mut args = sync(None);
    args["expected_scope"] = json!({"workspace_id": "w", "profile_id": "p"});
    daemon.request(SYNC, "slow", Some(&args.to_string()));
    let patience = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while asked.lock().unwrap().is_empty() {
        assert!(std::time::Instant::now() < patience, "{:#?}", daemon.rows);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let mut events = Vec::new();
    for page in [
        "ui.overview.snapshot",
        "ui.transactions.list",
        "ui.wallets.list",
        "ui.review.badges",
        "ui.report.blockers",
        "ui.reports.capital_gains",
    ] {
        let read = ask(&mut daemon, page, json!({}), &mut events);
        assert!(read["error"].is_null(), "{page}: {read}");
    }
    let change = ask(&mut daemon, DEFAULT, json!({"name": "other"}), &mut events);
    assert_eq!(
        change["error"]["code"], "project_operation_in_progress",
        "{change}"
    );
    assert!(events.iter().all(|e| e["kind"] != SYNC), "{events:?}");
    silent.store(false, SeqCst);
    let synced = loop {
        let reply = parsed(&daemon.read());
        if reply["request_id"] == "slow" && reply["kind"] == SYNC {
            break reply;
        }
    };
    assert_eq!(synced["data"]["results"][0]["status"], "synced", "{synced}");
    daemon.close_stdin();
    daemon.exit_cleanly();
}

/// Kassiber syncs a wallet by itself instead of asking for it, but only over a
/// server the user chose, only once it synced before, and only when it is due.
#[test]
fn a_due_wallet_is_named_only_with_a_server_the_user_chose() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let server = server(asked.clone(), Default::default());
    let desk = desk(server.url());
    let mut daemon = Daemon::spawn(&desk, &[]);
    let mut events = Vec::new();
    let due = |daemon: &mut Daemon, events: &mut Vec<Value>| {
        ask(daemon, LIVE, json!({}), events)["data"]["due"].clone()
    };
    let old = "UPDATE freshness_source_states SET last_success_at='2025-01-01T00:00:00Z'";
    // It never synced: the first contact stays the user's own.
    assert_eq!(due(&mut daemon, &mut events), json!([]));
    ask(&mut daemon, SYNC, sync(None), &mut events);
    assert_eq!(due(&mut daemon, &mut events), json!([]), "just synced");
    desk.change(old);
    let row = due(&mut daemon, &mut events)[0].clone();
    assert_eq!(row["wallet"], "live");
    assert!(!row.to_string().contains("tpub"));

    // A default Kassiber seeded and nobody picked is no choice.
    desk.change(
        "INSERT INTO settings(key,value) VALUES('bootstrap_default_backend','fulcrum');
        UPDATE settings SET value='fulcrum' WHERE key='default_backend';
        UPDATE backends SET name='fulcrum' WHERE name='own';
        UPDATE backends SET config_json='{}'",
    );
    assert_eq!(due(&mut daemon, &mut events), json!([]));
    ask(
        &mut daemon,
        DEFAULT,
        json!({"name": "fulcrum"}),
        &mut events,
    );
    desk.change("DELETE FROM backends WHERE name='other'");
    // Nor is one Kassiber came with that takes the place of a deleted default.
    let default = |daemon: &mut Daemon, name: &str, events: &mut Vec<Value>| {
        ask(daemon, DEFAULT, json!({ "name": name }), events);
    };
    let own = json!({"name": "mine", "kind": "electrum", "url": server.url(),
        "chain": "bitcoin", "network": "regtest"});
    let made = ask(&mut daemon, "ui.backends.create", own, &mut events);
    assert!(made["error"].is_null(), "{made}");
    default(&mut daemon, "mine", &mut events);
    let args = json!({"name": "mine"});
    let gone = ask(&mut daemon, "ui.backends.delete", args, &mut events);
    assert_eq!(gone["data"]["default_backend"], "mempool", "{gone}");
    assert_eq!(due(&mut daemon, &mut events), json!([]));
    default(&mut daemon, "fulcrum", &mut events);
    let row = due(&mut daemon, &mut events)[0].clone();

    // Listing contacts nobody, and an outdated plan is refused.
    asked.lock().unwrap().clear();
    let stale = ask(&mut daemon, SYNC, sync(Some(&json!("0"))), &mut events);
    assert_eq!(stale["error"]["code"], "stale_context", "{stale}");
    assert!(asked.lock().unwrap().is_empty());
    desk.change(
        "UPDATE freshness_source_states SET blocking_reports=1, status='failed'
         WHERE source_key='onchain_wallet:live'",
    );
    let synced = ask(&mut daemon, SYNC, sync(Some(&row["binding"])), &mut events);
    assert_eq!(synced["data"]["results"][0]["status"], "synced", "{synced}");
    assert_eq!(due(&mut daemon, &mut events), json!([]), "healed");
    let blocked: i64 = (desk.connection())
        .query_row(
            "SELECT sum(blocking_reports) FROM freshness_source_states",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(blocked, 0);

    for rest in ["paused=1", "rate_limited_until='2999-01-01T00:00:00Z'"] {
        desk.change(&format!("{old}, {rest}"));
        assert_eq!(due(&mut daemon, &mut events), json!([]), "{rest}");
        desk.change("UPDATE freshness_source_states SET paused=0, rate_limited_until=NULL");
    }
    daemon.close_stdin();
    daemon.exit_cleanly();
}

/// The user's Cancel does not wait for a server that never answers.
#[test]
fn cancel_ends_a_sync_that_waits_for_an_answer() {
    let silent = Arc::new(AtomicBool::new(true));
    let asked = Arc::new(Mutex::new(Vec::new()));
    let server = server(asked.clone(), silent.clone());
    let desk = desk(server.url());
    let mut daemon = Daemon::spawn(&desk, &[]);
    let mut args = sync(None);
    args["expected_scope"] = json!({"workspace_id": "w", "profile_id": "p"});
    daemon.request(SYNC, "hangs", Some(&args.to_string()));
    let patience = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while asked.lock().unwrap().is_empty() {
        assert!(std::time::Instant::now() < patience, "{:#?}", daemon.rows);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let started = std::time::Instant::now();
    let target = json!({"target_request_id": "hangs"}).to_string();
    daemon.request("ui.freshness.cancel", "stop", Some(&target));
    let ended = loop {
        let reply = parsed(&daemon.read());
        if reply["request_id"] == "hangs" && reply["kind"] == SYNC {
            break reply;
        }
    };
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
    silent.store(false, SeqCst);
    assert_eq!(ended["data"]["results"][0]["code"], "cancelled", "{ended}");
    daemon.close_stdin();
    daemon.exit_cleanly();
}

/// Where the quick sync cannot help, Kassiber reads the whole history again by
/// itself: over the same chosen server, and only for a wallet it named.
#[test]
fn a_wallet_that_needs_its_whole_history_again_is_scanned_in_full() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let server = server(asked.clone(), Default::default());
    let desk = desk(server.url());
    let mut daemon = Daemon::spawn(&desk, &[]);
    let mut events = Vec::new();
    let due = |daemon: &mut Daemon, events: &mut Vec<Value>| {
        ask(daemon, LIVE, json!({}), events)["data"]["due"].clone()
    };
    let full = |row: &Value| {
        let mut args = sync(Some(&row["binding"]));
        args["force_full"] = json!(true);
        args
    };
    ask(&mut daemon, SYNC, sync(None), &mut events);

    // An unreadable sync state: every quick sync fails, a full one rebuilds it.
    desk.change("UPDATE chain_observer_instances SET state_version=99");
    let failed = ask(&mut daemon, SYNC, sync(None), &mut events);
    let code = "observer_state_rebuild_required";
    assert_eq!(failed["data"]["results"][0]["code"], code, "{failed}");
    let row = due(&mut daemon, &mut events)[0].clone();
    assert_eq!(row["full"], true);
    let quick = ask(&mut daemon, SYNC, sync(Some(&row["binding"])), &mut events);
    assert_eq!(quick["data"]["results"][0]["code"], code, "{quick}");
    let healed = ask(&mut daemon, SYNC, full(&row), &mut events);
    assert_eq!(healed["data"]["results"][0]["status"], "synced", "{healed}");
    assert_eq!(due(&mut daemon, &mut events), json!([]));

    // It is no longer due, so nobody asked for this one.
    asked.lock().unwrap().clear();
    let refused = ask(&mut daemon, SYNC, full(&row), &mut events);
    assert_eq!(refused["error"]["code"], "stale_context", "{refused}");
    assert!(asked.lock().unwrap().is_empty());

    // Payments from before Kassiber recorded its own inputs matter to source of
    // funds alone, and one full scan is all that can be done about them.
    desk.change(
        r#"DELETE FROM freshness_jobs;
        INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,occurred_at,created_at,raw_json)
        VALUES('old','w','p','live','old','BTC','outbound',1000,0,'2025-01-01T00:00:00Z','2025','{"vin":[{}]}');
        INSERT INTO chain_observation_provenance(transaction_id,workspace_id,profile_id,wallet_id,authority_version,
        observer_ids_json,observer_kinds_json,chain,network,application_revision,graph_hash,quantity_hash,
        fee_attribution,observed_at,updated_at)
        VALUES('old','w','p','live',1,'[]','[]','bitcoin','signet','1','g','q','exact','2025','2025');"#,
    );
    assert_eq!(due(&mut daemon, &mut events), json!([]));
    // What the app's assembly keeps when a case cannot follow this wallet's payments. A full
    // scan from before that answers nothing.
    let scanned = |id: &str, at: &str| {
        desk.change(&format!(
            "INSERT INTO freshness_jobs(id,profile_id,job_type,source_key,source_type,source_label,status,payload_json,created_at,updated_at)
             VALUES('{id}','p','wallet_sync','onchain_wallet:live','onchain_wallet','Live','done','{{\"force_full\":true}}','{at}','{at}')",
        ))
    };
    scanned("before", "2025-01-01T00:00:00Z");
    desk.change(
        r#"INSERT INTO settings(key,value) VALUES('source_funds_unrecorded.p','{"live":"2025-02-01T00:00:00Z","gone":"2025-02-01T00:00:00Z"}')"#,
    );
    let row = due(&mut daemon, &mut events)[0].clone();
    assert_eq!(
        (&row["wallet"], &row["full"]),
        (&json!("live"), &json!(true))
    );
    scanned("after", "2025-02-02T00:00:00Z");
    assert_eq!(due(&mut daemon, &mut events), json!([]));
    daemon.close_stdin();
    daemon.exit_cleanly();
}

/// A BTCPay store and a Lightning node are read again over the access the user
/// saved, by the same rules: only once each synced before, and only when due.
#[test]
fn a_store_and_a_node_that_are_due_are_read_again() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    let service = kassiber_net::test_support::HandledProvider::start(move |request| {
        seen.lock().unwrap().push(request.target.clone());
        let body = if request.target.contains("/v1/getinfo") {
            json!({"identity_pubkey": format!("02{}", "ab".repeat(32)), "alias": "node",
                "synced_to_chain": true, "block_height": 1,
                "chains": [{"chain": "bitcoin", "network": "signet"}]})
        } else if request.target.contains("/api/v1/") {
            json!([])
        } else {
            json!({})
        };
        (200, body.to_string())
    })
    .unwrap();
    let mut desk = desk("tcp://127.0.0.1:9");
    desk.env.remove("KASSIBER_NO_EGRESS");
    let url = service.base();
    let old = "2025-01-01T00:00:00Z";
    desk.change(&format!(
        r#"INSERT INTO backends(name,kind,chain,network,url,token,config_json,created_at,updated_at) VALUES
        ('shop','btcpay','bitcoin','signet','{url}','key','{{}}','2025','2025'),
        ('node','lnd','bitcoin','signet','{url}','00ff','{{}}','2025','2025');
        INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
        ('store1','w','p','Store','custom','{{"backend":"shop","sync_source":"btcpay","store_id":"s","payment_method_id":"BTC-CHAIN","chain":"bitcoin","network":"signet"}}','2025'),
        ('node1','w','p','Node','lnd','{{"backend":"node","chain":"bitcoin","network":"signet"}}','2025');"#
    ));
    let mut daemon = Daemon::spawn(&desk, &[]);
    let mut events = Vec::new();
    let due = |daemon: &mut Daemon, events: &mut Vec<Value>| {
        let due = ask(daemon, LIVE, json!({}), events)["data"]["due"].clone();
        let mut due = due.as_array().unwrap().clone();
        due.sort_by_key(|row| row["wallet"].to_string());
        due
    };
    // Neither synced before: the first contact stays the user's own.
    assert!(due(&mut daemon, &mut events).is_empty());
    let synced = |when: &str| {
        desk.change(&format!(
            "UPDATE wallets SET config_json=json_set(config_json,'$.last_synced_at','{when}') WHERE id IN ('node1','store1')"
        ));
    };
    synced("2999-01-01T00:00:00Z");
    assert!(due(&mut daemon, &mut events).is_empty(), "just synced");
    synced(old);
    let entered = |when: &str| {
        desk.change(&format!(
            "UPDATE backends SET updated_at='{when}' WHERE name IN ('shop','node')"
        ));
    };
    entered("2026-01-01T00:00:00Z");
    assert!(
        due(&mut daemon, &mut events).is_empty(),
        "a changed access is the user's to use first"
    );
    entered("2024-01-01T00:00:00Z");
    let rows = due(&mut daemon, &mut events);
    let names: Vec<_> = rows
        .iter()
        .map(|row| row["wallet"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["node1", "store1"]);
    assert!(asked.lock().unwrap().is_empty(), "listing contacts nobody");
    // Another store since the last sync, over the same access: the user's to read first.
    let changed = ask(
        &mut daemon,
        "ui.wallets.update",
        json!({"wallet": "store1", "expected_wallet_id": "store1", "store_id": "s2"}),
        &mut events,
    );
    assert!(changed["error"].is_null(), "{changed}");
    let left: Vec<_> = (due(&mut daemon, &mut events).iter())
        .map(|row| row["wallet"].clone())
        .collect();
    desk.change(
        r#"DELETE FROM settings WHERE key LIKE 'wallet_service_changed.%';
        UPDATE wallets SET config_json=json_set(config_json,'$.store_id','s','$.btcpay_provenance',
          json('[{"backend":"shop","store_id":"s","payment_method_id":"BTC-CHAIN"}]')) WHERE id='store1';
        INSERT INTO freshness_jobs(id,profile_id,job_type,source_key,source_type,source_label,status,payload_json,created_at,updated_at)
        VALUES('own','p','btcpay_provenance','btcpay_provenance:store1','btcpay_provenance','Store','running','{"wallet_id":"store1","wallet_label":"Store"}','2025','2025');
        INSERT INTO freshness_source_states(profile_id,source_key,source_type,source_label,status,state,updated_at)
        VALUES('p','onchain_wallet:live','onchain_wallet','Live','fresh','fresh','2025');
        INSERT INTO freshness_jobs(id,profile_id,job_type,source_key,source_type,source_label,status,created_at,updated_at)
        VALUES('cut','p','onchain_wallet_history','onchain_wallet:live','onchain_wallet','Live','running','2025','2025');"#,
    );
    assert_eq!(left, ["node1"]);
    let rows = due(&mut daemon, &mut events);

    for (row, path) in rows.iter().zip(["/v1/", "/api/v1/stores/s/"]) {
        let mut args = sync(Some(&row["binding"]));
        (args["wallet"], args["expected_wallet_id"]) =
            (row["wallet"].clone(), row["wallet"].clone());
        let mut stale = args.clone();
        stale["live_binding"] = json!("0");
        let refused = ask(&mut daemon, SYNC, stale, &mut events);
        assert_eq!(refused["error"]["code"], "stale_context", "{refused}");
        assert!(asked.lock().unwrap().is_empty());
        let reply = ask(&mut daemon, SYNC, args, &mut events);
        assert_eq!(reply["data"]["results"][0]["status"], "synced", "{reply}");
        // Its own second source goes on after an interruption.
        if row["wallet"] == "store1" {
            let sql = "SELECT status FROM freshness_jobs WHERE id='own'";
            let status: String = (desk.connection())
                .query_row(sql, [], |row| row.get(0))
                .unwrap();
            assert_eq!(status, "done");
        }
        let contacted = std::mem::take(&mut *asked.lock().unwrap());
        assert!(
            !contacted.is_empty() && contacted.iter().all(|target| target.contains(path)),
            "{contacted:?}"
        );
    }
    assert!(due(&mut daemon, &mut events).is_empty(), "both are current");
    // The wallet's own history synced since, its store did not.
    desk.change(&format!(
        "UPDATE freshness_source_states SET last_success_at='{old}' WHERE source_key='btcpay_provenance:store1'"
    ));
    let rows = due(&mut daemon, &mut events);
    assert_eq!(rows.len(), 1);
    // Another process reads it right now: its job is left alone.
    desk.change(
        "UPDATE freshness_jobs SET status='running',updated_at=strftime('%Y-%m-%dT%H:%M:%SZ','now') WHERE id='own'",
    );
    let mut args = sync(Some(&rows[0]["binding"]));
    (args["wallet"], args["expected_wallet_id"]) = (json!("store1"), json!("store1"));
    let busy = ask(&mut daemon, SYNC, args, &mut events);
    assert_eq!(busy["error"]["code"], "cancelled", "{busy}");
    assert!(asked.lock().unwrap().is_empty());
    // The interrupted sync of another wallet is not theirs to touch.
    let connection = desk.connection();
    let cut = |sql: &str| connection.query_row(sql, [], |row| row.get::<_, String>(0));
    assert_eq!(
        cut("SELECT status FROM freshness_jobs WHERE id='cut'").unwrap(),
        "running"
    );
    // Nor is the one that is still running.
    assert_eq!(
        cut("SELECT status FROM freshness_jobs WHERE id='own'").unwrap(),
        "running"
    );
    assert_eq!(
        cut("SELECT status||blocking_reports FROM freshness_source_states WHERE source_key='onchain_wallet:live'").unwrap(),
        "fresh0"
    );
    daemon.close_stdin();
    daemon.exit_cleanly();
}

/// A node or a store that does not answer keeps nobody waiting: what the user
/// does ends the read Kassiber started, and nothing of it stays.
#[test]
fn a_silent_service_gives_way_to_the_user() {
    for wallet in ["node1", "store1"] {
        gives_way(wallet);
    }
}

fn gives_way(wallet: &str) {
    let (arrived, started) = std::sync::mpsc::channel();
    let silent = Arc::new(AtomicBool::new(true));
    let held = silent.clone();
    let node = kassiber_net::test_support::HandledProvider::start(move |_| {
        let _ = arrived.send(());
        // Not for ever: a failed test still has to end this thread.
        for _ in 0..12_000 {
            if !held.load(SeqCst) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        (200, "{}".to_owned())
    })
    .unwrap();
    let url = node.base();
    let desk = desk("tcp://127.0.0.1:9");
    desk.change(&format!(
        r#"INSERT INTO backends(name,kind,chain,network,url,token,config_json,created_at,updated_at) VALUES
        ('shop','btcpay','bitcoin','signet','{url}','key','{{}}','2024','2024'),
        ('node','lnd','bitcoin','signet','{url}','00ff','{{}}','2024','2024');
        INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
        ('store1','w','p','Store','custom','{{"backend":"shop","sync_source":"btcpay","store_id":"s","payment_method_id":"BTC-CHAIN","chain":"bitcoin","network":"signet","last_synced_at":"2025-01-01T00:00:00Z"}}','2025'),
        ('node1','w','p','Node','lnd','{{"backend":"node","chain":"bitcoin","network":"signet","last_synced_at":"2025-01-01T00:00:00Z"}}','2025');"#
    ));
    let mut daemon = Daemon::spawn(&desk, &[]);
    let mut events = Vec::new();
    let list = ask(&mut daemon, LIVE, json!({}), &mut events);
    let due = list["data"]["due"].as_array().unwrap();
    let row = due.iter().find(|row| row["wallet"] == wallet).unwrap();
    let mut args = sync(Some(&row["binding"]));
    (args["wallet"], args["expected_wallet_id"]) = (json!(wallet), json!(wallet));
    args["expected_scope"] = json!({"workspace_id": "w", "profile_id": "p"});
    daemon.request(SYNC, "own", Some(&args.to_string()));
    let soon = std::time::Duration::from_secs(20);
    started.recv_timeout(soon).unwrap();
    let begun = std::time::Instant::now();
    let changed = ask(
        &mut daemon,
        "ui.wallets.update",
        json!({"wallet": "live", "expected_wallet_id": "live", "label": "Renamed"}),
        &mut events,
    );
    assert!(changed["error"].is_null(), "{changed}");
    assert!(begun.elapsed() < soon, "{:?}", begun.elapsed());
    let mut own = events.iter().filter(|event| event["request_id"] == "own");
    let ended = own.next_back().unwrap();
    silent.store(false, SeqCst);
    // A node is read directly, a store through a job.
    let cancelled = ended["error"]["code"] == "cancelled"
        || ended["data"]["completed"][0]["status"] == "cancelled";
    assert!(cancelled, "{ended}");
    let kept: i64 = desk
        .connection()
        .query_row(
            "SELECT count(*) FROM freshness_source_states WHERE blocking_reports OR status='failed'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(kept, 0);
    daemon.close_stdin();
    daemon.exit_cleanly();
}
