//! The desktop's automatic transaction-graph lookup from the wallet's own
//! sync backend (`ui.transactions.graph` with `lookup: "wallet_backend"`),
//! end to end through the daemon against owned loopback Esplora fakes
//! (docs/reference/privacy-and-security.md#external-requests-complete-list).
//! Offline mode, `KASSIBER_NO_EGRESS`, the preference turned off, a wallet
//! without a synced backend and plain reads contact nothing; an allowed
//! lookup contacts only the wallet's backend, never the book's default or
//! another configured backend, and a cached result is reused.

#![cfg(feature = "test-harness")]

mod support;

use std::fs;

use kassiber_net::test_support::{FakeService, Reply};
use kassiber_pyjson::Value;
use support::{list, path, text, Desk};

const TX: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";
const UNSYNCED: &str = "c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3";
const PARENT: &str = "d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4";
const OWN: &str = "0014c0cebcd6c3d3ca8c75dc5ec62ebe55330ef910e2";
const ADDRESS: &str = "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu";

/// An Esplora `tx/<txid>` answer with every spent output's amount.
fn esplora_tx(txid: &str) -> String {
    format!(
        r#"{{"txid": "{txid}", "version": 2, "locktime": 0, "size": 222, "weight": 561, "fee": 1000,
            "status": {{"confirmed": true, "block_height": 800000}},
            "vin": [{{"txid": "{PARENT}", "vout": 0, "sequence": 4294967295,
                      "prevout": {{"scriptpubkey": "{OWN}", "scriptpubkey_address": "{ADDRESS}", "value": 60000}}}}],
            "vout": [{{"scriptpubkey": "00143e34985dca6fddc9fb369940e4c7d8e2873f529c", "value": 40000}},
                     {{"scriptpubkey": "{OWN}", "value": 19000}}]}}"#
    )
}

fn esplora() -> FakeService {
    FakeService::start(|request| match request.target.rsplit_once("/tx/") {
        Some((_, txid)) if txid.len() == 64 => Reply::json(200, &esplora_tx(txid)),
        _ => Reply::json(404, "{}"),
    })
    .unwrap()
}

fn failing() -> FakeService {
    FakeService::start(|_| Reply::json(503, "{}")).unwrap()
}

/// A stored transaction whose spent output has no amount: the graph needs a
/// lookup to show input amounts and the fee.
fn row(id: &str, wallet: &str, txid: &str) -> String {
    format!(
        r#"('{id}','w','p','{wallet}','{id}','{txid}','BTC','outbound',41000000,1000000,'2025-05-01T00:00:00Z','2025','2025','withdrawal','{{"txid": "{txid}", "vin": [{{"txid": "{PARENT}", "vout": 0}}], "vout": [{{"n": 0, "scriptpubkey": "00143e34985dca6fddc9fb369940e4c7d8e2873f529c", "value_sats": 40000}}, {{"n": 1, "scriptpubkey": "{OWN}", "value_sats": 19000}}]}}')"#
    )
}

/// A book whose `home` wallet syncs from the `home` backend, while the book's
/// default is `other`; `fresh` names a backend but never synced.
fn desk(home: &FakeService, other: &FakeService) -> Desk {
    let mut desk = Desk::new("graph_wallet_backend");
    desk.env.insert(
        "KASSIBER_WALLET_BACKEND_LOOKUP_FILE".into(),
        desk.base_path()
            .join("preferences/wallet-backend-lookup.json")
            .display()
            .to_string(),
    );
    for (name, service) in [("home", home), ("other", other)] {
        desk.setup_cli(&[
            "backends",
            "create",
            name,
            "--kind",
            "esplora",
            "--url",
            &format!("{}/api", service.origin()),
        ]);
    }
    desk.setup_cli(&["backends", "set-default", "other"]);
    desk.change(&format!(
        r#"INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
 ('home','w','p','Home','address','{{"addresses":["{ADDRESS}"],"chain":"bitcoin","network":"mainnet","backend":"home","last_synced_at":"2025-06-01T00:00:00Z"}}','2025'),
 ('fresh','w','p','Fresh','address','{{"addresses":["{ADDRESS}"],"chain":"bitcoin","network":"mainnet","backend":"home"}}','2025');
INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id,asset,direction,amount,fee,occurred_at,confirmed_at,created_at,kind,raw_json) VALUES
 {},
 {};"#,
        row("t1", "home", TX),
        row("t2", "fresh", UNSYNCED),
    ));
    desk
}

fn graph(desk: &Desk, args: &str) -> Value {
    let response = desk.ask("ui.transactions.graph", args);
    assert_eq!(
        support::kind_of(&response),
        "ui.transactions.graph",
        "{response:?}"
    );
    path(&response, &["data"]).unwrap().clone()
}

fn codes(graph: &Value) -> Vec<String> {
    list(graph, &["warnings"])
        .iter()
        .filter_map(|w| path(w, &["code"]).and_then(text).map(str::to_owned))
        .collect()
}

/// The spent output's amount, which only a lookup can supply here.
fn input_sats(graph: &Value) -> Option<&Value> {
    list(graph, &["inputs"])
        .first()
        .and_then(|input| path(input, &["valueSats"]))
        .filter(|v| **v != Value::Null)
}

fn preference(desk: &Desk) -> std::path::PathBuf {
    desk.base_path()
        .join("preferences/wallet-backend-lookup.json")
}

const AUTO: &str = r#"{"transaction": "t1", "lookup": "wallet_backend"}"#;

#[test]
fn refusals_contact_nothing() {
    let (home, other) = (esplora(), esplora());
    let mut desk = desk(&home, &other);

    // Plain reads stay local.
    let local = graph(&desk, r#"{"transaction": "t1"}"#);
    assert!(input_sats(&local).is_none());

    // KASSIBER_NO_EGRESS (the desk's default environment) refuses first.
    let refused = graph(&desk, AUTO);
    assert!(
        codes(&refused).contains(&"wallet_backend_lookup_offline".into()),
        "{:?}",
        codes(&refused)
    );

    desk.env.remove("KASSIBER_NO_EGRESS");

    // Offline mode refuses before any request.
    let offline = desk.env["KASSIBER_OFFLINE_PREFERENCE_FILE"].clone();
    fs::write(&offline, "{\"enabled\": true, \"schema_version\": 1}\n").unwrap();
    let refused = graph(&desk, AUTO);
    assert!(codes(&refused).contains(&"wallet_backend_lookup_offline".into()));
    fs::remove_file(&offline).unwrap();

    // So does a damaged offline preference, failing closed.
    fs::write(&offline, "not json").unwrap();
    let refused = graph(&desk, AUTO);
    assert!(codes(&refused).contains(&"wallet_backend_lookup_offline".into()));
    fs::remove_file(&offline).unwrap();

    // The preference turned off, and a damaged preference file, failing closed.
    for content in ["{\"enabled\": false, \"schema_version\": 1}\n", "{"] {
        fs::write(preference(&desk), content).unwrap();
        let refused = graph(&desk, AUTO);
        assert!(codes(&refused).contains(&"wallet_backend_lookup_disabled".into()));
    }
    fs::remove_file(preference(&desk)).unwrap();

    // A wallet that never synced from a backend gets no automatic lookup, nor
    // does another server get asked for it.
    desk.change("UPDATE transactions SET external_id_kind='txid' WHERE id='t2'");
    let unsynced = graph(
        &desk,
        r#"{"transaction": "t2", "lookup": "wallet_backend"}"#,
    );
    assert!(codes(&unsynced).contains(&"wallet_backend_lookup_unavailable".into()));

    // Conflicting flags are refused before anything else.
    let conflict = desk.ask(
        "ui.transactions.graph",
        r#"{"transaction": "t1", "lookup": "wallet_backend", "allowPublicLookup": true}"#,
    );
    assert_eq!(support::kind_of(&conflict), "error");

    assert_eq!(
        home.paths(),
        Vec::<String>::new(),
        "no traffic to the wallet's backend"
    );
    assert_eq!(
        other.paths(),
        Vec::<String>::new(),
        "no traffic to the default backend"
    );
}

#[test]
fn only_the_wallets_backend_is_asked_and_the_result_is_cached() {
    let (home, other) = (esplora(), esplora());
    let mut desk = desk(&home, &other);
    desk.env.remove("KASSIBER_NO_EGRESS");

    // On by default: no preference file has been written.
    assert!(!preference(&desk).exists());
    let filled = graph(&desk, AUTO);
    assert_eq!(
        input_sats(&filled),
        Some(&Value::Int(60000.into())),
        "{filled:?}"
    );
    assert_eq!(
        path(&filled, &["fee", "valueSats"]),
        Some(&Value::Int(1000.into()))
    );
    assert_eq!(home.paths(), vec![format!("GET /api/tx/{TX}")]);
    assert!(other.paths().is_empty(), "never the book's default backend");

    // The cached references answer the next opening without a request.
    let again = graph(&desk, AUTO);
    assert_eq!(input_sats(&again), Some(&Value::Int(60000.into())));
    // So does a plain local read now.
    let local = graph(&desk, r#"{"transaction": "t1"}"#);
    assert_eq!(input_sats(&local), Some(&Value::Int(60000.into())));
    assert_eq!(home.paths().len(), 1);
    assert!(other.paths().is_empty());
}

#[test]
fn a_failing_wallet_backend_does_not_fall_back() {
    let (home, other) = (failing(), esplora());
    let mut desk = desk(&home, &other);
    desk.env.remove("KASSIBER_NO_EGRESS");

    let failed = graph(&desk, AUTO);
    assert!(input_sats(&failed).is_none());
    assert!(
        codes(&failed)
            .iter()
            .any(|code| code.starts_with("bitcoin_reference_lookup_failed")),
        "{:?}",
        codes(&failed)
    );
    assert!(!home.paths().is_empty());
    assert!(other.paths().is_empty(), "no fallback to another backend");
}

const BARK_TX: &str = "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2";
const PAYMENT_HASH: &str = "e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5";

/// A store's BTCPay on-chain and Bark wallets and its Lightning ledger beside
/// [`desk`]'s wallets: `pay` and `bark` name a transaction, `ark` a VTXO and
/// `hash` a Lightning payment hash.
fn btcpay_desk(home: &FakeService, other: &FakeService) -> Desk {
    let mut desk = desk(home, other);
    let wallet = |id: &str, method: &str, mode: &str| {
        format!(
            r#"('{id}','w','p','{id}','custom','{{"sync_source":"btcpay","backend":"shop","store_id":"s1","payment_method_id":"{method}","chain":"bitcoin","network":"main"{mode}}}','2025')"#
        )
    };
    let bark = |id: &str, kind: &str, hash: &str| {
        format!(
            r#"('{id}','w','p','w-bark','{id}','btcpay-bark:s1:{id}',NULL,NULL,'BTC','outbound',40000000,1000000,'2025-05-01T00:00:00Z','2025','2025','withdrawal','{{"source": "btcpay_bark_wallet", "part": "principal", "kind": "{kind}", "transaction_hash": "{hash}"}}')"#
        )
    };
    desk.change(&format!(
        r#"INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES {}, {}, {};
INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id,external_id_kind,payment_hash,asset,direction,amount,fee,occurred_at,confirmed_at,created_at,kind,raw_json) VALUES
 ('pay','w','p','w-pay','pay','{TX}','txid',NULL,'BTC','outbound',41000000,0,'2025-05-01T00:00:00Z','2025','2025','withdrawal','{{"TransactionId": "{TX}", "Amount": "-0.00041"}}'),
 {}, {},
 ('hash','w','p','w-ln','hash','{PAYMENT_HASH}',NULL,'{PAYMENT_HASH}','BTC','inbound',40000000,0,'2025-05-01T00:00:00Z','2025','2025','deposit','{{}}');"#,
        wallet("w-pay", "BTC-CHAIN", ""),
        wallet("w-bark", "BTC-ARK", ""),
        wallet("w-ln", "BTC-LN", r#","source_mode":"payments""#),
        bark("bark", "offboard", BARK_TX),
        bark("ark", "ark-send", PAYMENT_HASH),
    ));
    desk.env.remove("KASSIBER_NO_EGRESS");
    desk
}

fn own(desk: &Desk, name: &str) {
    desk.change(&format!(
        "UPDATE backends SET config_json=json_set(COALESCE(NULLIF(config_json,''),'{{}}'),'$.infrastructure_owner','self') WHERE name='{name}'"
    ));
}

fn auto(desk: &Desk, id: &str) -> Value {
    graph(
        desk,
        &format!(r#"{{"transaction": "{id}", "lookup": "wallet_backend"}}"#),
    )
}

#[test]
fn a_wallet_without_a_backend_asks_the_users_server_and_no_other() {
    let (home, other) = (esplora(), esplora());
    let mut desk = btcpay_desk(&home, &other);

    // The switches come first.
    fs::create_dir_all(preference(&desk).parent().unwrap()).unwrap();
    fs::write(
        preference(&desk),
        "{\"enabled\": false, \"schema_version\": 1}\n",
    )
    .unwrap();
    assert!(codes(&auto(&desk, "pay")).contains(&"wallet_backend_lookup_disabled".into()));
    fs::remove_file(preference(&desk)).unwrap();
    desk.env.insert("KASSIBER_NO_EGRESS".into(), "1".into());
    assert!(codes(&auto(&desk, "pay")).contains(&"wallet_backend_lookup_offline".into()));
    desk.env.remove("KASSIBER_NO_EGRESS");
    // A VTXO and a payment hash are no transaction a server could know.
    for id in ["ark", "hash"] {
        assert!(input_sats(&auto(&desk, id)).is_none());
    }
    assert!(home.paths().is_empty() && other.paths().is_empty());

    // The server chosen for the book, and only that one.
    assert_eq!(
        input_sats(&auto(&desk, "pay")),
        Some(&Value::Int(60000.into()))
    );
    assert_eq!(other.paths(), vec![format!("GET /api/tx/{TX}")]);
    assert!(home.paths().is_empty());
    // Cached: opening it again sends nothing.
    assert!(input_sats(&auto(&desk, "pay")).is_some());
    assert_eq!(other.paths().len(), 1);

    // A server marked as the user's own comes before it.
    own(&desk, "home");
    assert!(input_sats(&auto(&desk, "bark")).is_some());
    assert_eq!(home.paths(), vec![format!("GET /api/tx/{BARK_TX}")]);
    assert_eq!(other.paths().len(), 1);
}

#[test]
fn a_shipped_server_nobody_chose_is_never_asked() {
    let (home, other) = (failing(), esplora());
    let desk = btcpay_desk(&home, &other);
    // Someone else's server that fails: no second one is tried.
    desk.setup_cli(&["backends", "set-default", "home"]);
    assert!(input_sats(&auto(&desk, "pay")).is_none());
    assert!(!home.paths().is_empty() && other.paths().is_empty());

    // Only the shipped defaults left.
    desk.change("DELETE FROM backends; DELETE FROM settings WHERE key IN ('default_backend','bootstrap_default_backend');");
    assert!(codes(&auto(&desk, "pay")).contains(&"wallet_backend_lookup_no_server".into()));
}

#[test]
fn several_added_servers_without_a_default_are_no_choice() {
    let (home, other) = (esplora(), esplora());
    let desk = btcpay_desk(&home, &other);
    desk.change("UPDATE settings SET value='fulcrum' WHERE key IN ('default_backend','bootstrap_default_backend')");
    assert!(codes(&auto(&desk, "pay")).contains(&"wallet_backend_lookup_no_server".into()));
    assert!(home.paths().is_empty() && other.paths().is_empty());

    // The only one left is the one they mean.
    desk.change("UPDATE backends SET network='testnet' WHERE name='home'");
    assert!(input_sats(&auto(&desk, "pay")).is_some());
    assert!(home.paths().is_empty() && other.paths().len() == 1);
}

/// The seeded default, pointed at a loopback fake, as the only server.
fn seeded_desk(home: &FakeService, other: &FakeService) -> Desk {
    let desk = btcpay_desk(home, other);
    desk.change(&format!(
        "DELETE FROM backends WHERE name IN ('home','other');
UPDATE backends SET kind='esplora', url='{}/api' WHERE name='fulcrum';
UPDATE settings SET value='fulcrum' WHERE key IN ('default_backend','bootstrap_default_backend');",
        other.origin()
    ));
    assert!(codes(&auto(&desk, "pay")).contains(&"wallet_backend_lookup_no_server".into()));
    assert!(other.paths().is_empty(), "seeded is not chosen");
    desk
}

#[test]
fn choosing_the_seeded_default_is_remembered() {
    let (home, other) = (esplora(), esplora());
    let desk = seeded_desk(&home, &other);
    let set = desk.ask("ui.backends.set_default", r#"{"name": "fulcrum"}"#);
    assert_eq!(support::kind_of(&set), "ui.backends.set_default", "{set:?}");
    assert!(input_sats(&auto(&desk, "pay")).is_some());
    assert_eq!(other.paths(), vec![format!("GET /api/tx/{TX}")]);
}

#[test]
fn setups_public_servers_are_a_choice() {
    let (home, other) = (esplora(), esplora());
    let desk = seeded_desk(&home, &other);
    desk.change(
        "INSERT OR REPLACE INTO settings(key,value) VALUES('backend_bootstrap_mode','public')",
    );
    assert!(input_sats(&auto(&desk, "pay")).is_some());
    assert_eq!(other.paths().len(), 1);
}

#[test]
fn a_failing_own_server_only_falls_back_to_another_own_server() {
    let (home, other) = (esplora(), failing());
    let desk = btcpay_desk(&home, &other);
    own(&desk, "other");
    let failed = auto(&desk, "pay");
    assert!(input_sats(&failed).is_none());
    assert!(codes(&failed)
        .iter()
        .any(|code| code.starts_with("bitcoin_reference_lookup_failed")));
    assert!(!other.paths().is_empty() && home.paths().is_empty());

    own(&desk, "home");
    assert!(input_sats(&auto(&desk, "pay")).is_some());
}
