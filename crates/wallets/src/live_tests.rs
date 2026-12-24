use super::*;
use crate::addresses::tests::book;
use kassiber_net::{test_support::FakeElectrum, Ledger, Offline};
use std::sync::mpsc;

fn config() -> Config {
    Config::load_with_env(std::path::Path::new("/missing.env"), &Default::default()).unwrap()
}
fn gate(offline: Offline) -> Gate {
    Gate::new(move || offline, Ledger::default())
}
/// The one-wallet Signet book, on a server at `url`.
fn on_server(url: &str) -> Connection {
    let conn = book(Some("signet"));
    conn.execute(
        "INSERT OR REPLACE INTO settings(key,value) VALUES('database_instance_id','book-1')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO backends(name,kind,network,url,config_json,created_at,updated_at)
         VALUES('own','electrum','signet',?,'{\"infrastructure_owner\":\"self\"}','2026','2026')",
        [url],
    )
    .unwrap();
    conn.execute(
        "UPDATE wallets SET config_json=json_set(config_json,'$.backend','own',
         '$.last_synced_at','2026')",
        [],
    )
    .unwrap();
    conn
}
fn wanted(offer: &Offer<'_>) -> BTreeMap<String, String> {
    offer
        .targets
        .iter()
        .map(|t| (t.wallet.clone(), t.binding.clone()))
        .collect()
}
fn sink() -> (Sink, mpsc::Receiver<Event>) {
    let (send, receive) = mpsc::channel();
    let send = Mutex::new(send);
    (
        Arc::new(move |event| send.lock().unwrap().send(event).is_ok()),
        receive,
    )
}
const LONG: Duration = Duration::from_secs(20);

#[test]
fn only_a_switched_on_wallet_connects_and_every_notice_names_it() {
    let probe = on_server("tcp://127.0.0.1:1");
    let scripts = offer(&probe, &config(), gate(Offline::Online))
        .unwrap()
        .scripts("w")
        .unwrap();
    let notice = |hash: &str| {
        json!({"method":"blockchain.scripthash.subscribe","params":[hash,"x"]}).to_string() + "\n"
    };
    let count = scripts.len();
    let mut steps = vec![(1, json!({"id":1,"result":["own","1.4"]}).to_string() + "\n")];
    steps.extend((0..count).map(|i| (1, json!({"id":i + 2,"result":null}).to_string() + "\n")));
    steps.push((
        0,
        notice(&"0f".repeat(32)) + &notice(scripts.last().unwrap()),
    ));
    steps.push((1, String::new()));
    let server = FakeElectrum::script(steps).unwrap();
    let conn = on_server(server.url());
    let config = config();
    let (sink, events) = sink();
    let mut sessions = Sessions::default();

    let offer = offer(&conn, &config, gate(Offline::Online)).unwrap();
    let [target] = offer.targets.as_slice() else {
        panic!("one wallet can have live updates")
    };
    assert_eq!(target.backend_name, "own");
    // Listing, an empty selection and an outdated consent open nothing.
    let outdated = BTreeMap::from([("w".to_owned(), "0".repeat(64))]);
    for none in [BTreeMap::new(), outdated] {
        sessions.apply(&offer, &none, &sink);
        assert_eq!(sessions.state(target), "off");
    }
    assert!(server.requests().is_empty());

    sessions.apply(&offer, &wanted(&offer), &sink);
    let changed = Event::Changed(["w".into()].into());
    assert_eq!(events.recv_timeout(LONG).unwrap(), changed);
    assert_eq!(sessions.state(target), "live");
    // The unknown script in between named no wallet.
    assert_eq!(events.recv_timeout(LONG).unwrap(), changed);
    // Asking again for the same wallets keeps the one connection.
    sessions.apply(&offer, &wanted(&offer), &sink);
    let requests = server.requests();
    assert_eq!(requests.len(), count + 1);
    for (request, script) in requests[1..].iter().zip(&scripts) {
        assert!(request.contains("blockchain.scripthash.subscribe"));
        assert!(request.contains(script.as_str()));
    }

    // Once the wallet moves to another server, the consent is gone.
    let shared = sessions.0[0].shared.clone();
    assert!(sessions.recheck(Some(&offer)).is_empty());
    conn.execute("UPDATE backends SET url='tcp://127.0.0.1:2'", [])
        .unwrap();
    let moved = super::offer(&conn, &config, gate(Offline::Online)).unwrap();
    assert_eq!(sessions.state(&moved.targets[0]), "off");
    assert_eq!(sessions.recheck(Some(&moved)), ["w".into()].into());
    assert!(sessions.is_empty() && shared.check().is_err());
}

#[test]
fn a_connection_that_cannot_be_made_says_why() {
    let conn = on_server("tcp://127.0.0.1:1");
    let config = config();
    let (sink, events) = sink();
    let mut sessions = Sessions::default();
    let offer = offer(&conn, &config, gate(Offline::Online)).unwrap();
    sessions.apply(&offer, &wanted(&offer), &sink);
    let Event::Lost(wallets, Some(why)) = events.recv_timeout(LONG).unwrap() else {
        panic!("no reason")
    };
    assert_eq!(wallets, ["w".into()].into());
    assert!(!why.is_empty());
}

#[test]
fn offline_mode_blocks_a_switched_on_wallet() {
    let server = FakeElectrum::script(vec![(1, String::new())]).unwrap();
    let conn = on_server(server.url());
    let config = config();
    for state in [Offline::Offline, Offline::Unavailable] {
        let offer = offer(&conn, &config, gate(state)).unwrap();
        let backend = Backend::new(&offer.targets[0].backend, true).unwrap();
        let consent = Consent::narrowly_scoped(backend.request());
        let shared = Shared::default();
        assert!(listen(&backend, &consent, &offer.gate, &shared, &sink().0).is_err());
        assert!(!shared.live.load(Ordering::SeqCst));
    }
    assert!(server.requests().is_empty());
}

#[test]
fn consent_covers_one_wallet_on_one_server_of_the_users_own() {
    let config = config();
    let binding = |change: &str| {
        let conn = on_server("tcp://127.0.0.1:1");
        conn.execute_batch(change).unwrap();
        let offer = offer(&conn, &config, gate(Offline::Online)).unwrap();
        offer.targets.first().map(|target| target.binding.clone())
    };
    let server = |key: &str, value: &str| {
        format!("UPDATE backends SET config_json=json_set(config_json,'$.{key}',{value})")
    };
    let wallet = |key: &str, value: &str| {
        format!("UPDATE wallets SET config_json=json_set(config_json,'$.{key}',{value})")
    };
    let granted = binding("").unwrap();
    assert_eq!(
        binding(&server("display_name", "'Home'")).as_ref(),
        Some(&granted)
    );
    for change in [
        "UPDATE backends SET url='tcp://127.0.0.1:2'".into(),
        "UPDATE backends SET tor_proxy='127.0.0.1:9050'".into(),
        server("proxy", "'127.0.0.1:9050'"),
        server("insecure", "json('true')"),
        "UPDATE settings SET value='book-2' WHERE key='database_instance_id'".into(),
    ] {
        let other = binding(&change);
        assert!(
            other.is_some() && other != Some(granted.clone()),
            "{change}"
        );
    }
    for change in [
        server("infrastructure_owner", "'third_party'"),
        server("infrastructure_owner", "NULL"),
        "UPDATE backends SET kind='esplora'".into(),
        wallet("btcpay_provenance", "json('[{\"store_id\":\"s\"}]')"),
        wallet("chain", "'liquid'"),
        wallet("deprecated", "json('true')"),
        "UPDATE freshness_source_states SET paused=1".into(),
        "UPDATE freshness_source_states SET last_success_at=NULL".into(),
    ] {
        assert_eq!(binding(&change), None, "{change}");
    }
}
