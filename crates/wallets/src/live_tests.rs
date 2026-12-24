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
        "INSERT INTO backends(name,kind,url,config_json,created_at,updated_at)
         VALUES('own','electrum',?,'{\"infrastructure_owner\":\"self\"}','2026','2026')",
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
        sessions.apply(&offer, &none, &sink).unwrap();
        assert_eq!(sessions.state("w"), "off");
    }
    assert!(server.requests().is_empty());

    sessions.apply(&offer, &wanted(&offer), &sink).unwrap();
    let changed = Event::Changed(vec!["w".into()]);
    assert_eq!(events.recv_timeout(LONG).unwrap(), changed);
    assert_eq!(sessions.state("w"), "live");
    // The unknown script in between named no wallet.
    assert_eq!(events.recv_timeout(LONG).unwrap(), changed);
    // Asking again for the same wallets keeps the one connection.
    sessions.apply(&offer, &wanted(&offer), &sink).unwrap();
    let requests = server.requests();
    assert_eq!(requests.len(), count + 1);
    for (request, script) in requests[1..].iter().zip(&scripts) {
        assert!(request.contains("blockchain.scripthash.subscribe"));
        assert!(request.contains(script.as_str()));
    }

    // Pausing the wallet ends its connection for good.
    conn.execute("UPDATE freshness_source_states SET paused=1", [])
        .unwrap();
    let paused = super::offer(&conn, &config, gate(Offline::Online)).unwrap();
    assert!(paused.targets.is_empty());
    let shared = sessions.0[0].shared.clone();
    sessions.apply(&paused, &wanted(&offer), &sink).unwrap();
    assert_eq!(sessions.state("w"), "off");
    assert!(shared.check().is_err());
}

#[test]
fn offline_mode_blocks_a_switched_on_wallet() {
    let server = FakeElectrum::script(vec![(1, String::new())]).unwrap();
    let conn = on_server(server.url());
    let config = config();
    for state in [Offline::Offline, Offline::Unavailable] {
        let offer = offer(&conn, &config, gate(state)).unwrap();
        let session = start(
            &offer.targets[0].backend,
            wanted(&offer),
            BTreeMap::from([("w".into(), offer.scripts("w").unwrap())]),
            &offer.gate,
            sink().0,
        )
        .unwrap();
        let backend = Backend::new(&session.backend, true).unwrap();
        let shared = Shared::default();
        assert!(listen(
            &backend,
            &Consent::narrowly_scoped(backend.request()),
            &offer.gate,
            &shared,
            &sink().0
        )
        .is_err());
        assert!(!shared.live.load(Ordering::SeqCst));
    }
    assert!(server.requests().is_empty());
}

#[test]
fn consent_covers_one_wallet_on_one_server_of_the_users_own() {
    let wallet = json!({"descriptor":"wpkh(tpub/0/*)","network":"signet"});
    let server = json!({"kind":"electrum","url":"tcp://127.0.0.1:1","network":"signet",
        "infrastructure_owner":"self"});
    let with = |base: &Value, key: &str, value: Value| {
        let mut changed = base.clone();
        changed[key] = value;
        changed
    };
    let of = |wallet: &Value, server: &Value| binding("b", "p", "w", wallet, server);
    let granted = of(&wallet, &server).unwrap();
    assert_eq!(
        of(&wallet, &with(&server, "notes", json!("mine"))).as_ref(),
        Some(&granted)
    );
    for (wallet, server) in [
        (
            wallet.clone(),
            with(&server, "url", json!("tcp://127.0.0.1:2")),
        ),
        (
            wallet.clone(),
            with(&server, "tor_proxy", json!("127.0.0.1:9050")),
        ),
        (
            wallet.clone(),
            with(&server, "proxy", json!("127.0.0.1:9050")),
        ),
        (wallet.clone(), with(&server, "insecure", json!(true))),
        (
            with(&wallet, "descriptor", json!("wpkh(tpub/2/*)")),
            server.clone(),
        ),
    ] {
        let other = of(&wallet, &server);
        assert!(other.is_some() && other.as_ref() != Some(&granted));
    }
    for (book, profile, id) in [("x", "p", "w"), ("b", "x", "w"), ("b", "p", "x")] {
        assert_ne!(
            binding(book, profile, id, &wallet, &server),
            Some(granted.clone())
        );
    }
    for (wallet, server) in [
        (
            wallet.clone(),
            with(&server, "infrastructure_owner", json!("third_party")),
        ),
        (
            wallet.clone(),
            with(&server, "infrastructure_owner", Value::Null),
        ),
        (wallet.clone(), with(&server, "kind", json!("esplora"))),
        (
            with(&wallet, "btcpay_provenance", json!([{"store_id":"s"}])),
            server.clone(),
        ),
        (with(&wallet, "chain", json!("liquid")), server.clone()),
        (with(&wallet, "deprecated", json!(true)), server.clone()),
    ] {
        assert_eq!(of(&wallet, &server), None);
    }
}
