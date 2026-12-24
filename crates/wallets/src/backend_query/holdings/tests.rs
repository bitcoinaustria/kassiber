use super::*;
use kassiber_net::{
    test_support::{FakeElectrum, FakeProvider},
    Ledger, Offline,
};

const TIP: &str = "000000000019d6689c085ae165831e934ff763ae46a2a6c172b3f1b60a8ce26f";
const OTHER_TIP: &str = "00000000839a8e6886ab5951d76f411475428afc90947ee320161bbf18eb6048";
const GENESIS_HEADER: &str = "0100000000000000000000000000000000000000000000000000000000000000\
000000003ba3edfd7a7b12b27ac72c3e67768f617fc81bc3888a51323a9fb8aa4b1e5e4a29ab5f49ffff001d1dac2b7c";
const SCRIPT: &str = "0014751e76e8199196d454941c45d1b3a323f1433bd6";

fn gate(offline: Offline) -> Gate {
    Gate::new(move || offline, Ledger::default())
}

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(5)
}

fn tx(n: u8) -> String {
    format!("{n:02x}").repeat(32)
}

fn known() -> Known {
    Known {
        unspent: vec![
            Output {
                txid: tx(1),
                vout: 0,
                amount_msat: 100_000_000,
            },
            Output {
                txid: tx(2),
                vout: 1,
                amount_msat: 5_000_000,
            },
        ],
        scripts: vec![SCRIPT.into()],
        unspent_without_script: 0,
    }
}

fn rpc(method: &str, result: Value) -> (u16, String) {
    (
        200,
        json!({"id": format!("kassiber-{method}"), "result": result, "error": null}).to_string(),
    )
}

fn core(url: &str) -> Value {
    json!({"name":"node","kind":"bitcoinrpc","url":url,"username":"u","password":"p","network":"regtest"})
}

fn ask(backend: &Value, known: &Known) -> Result<Observed> {
    observe(
        backend,
        known,
        &gate(Offline::Online),
        "fixture",
        deadline(),
    )
}

#[test]
fn core_asks_about_each_coin_the_book_holds() {
    let server = FakeProvider::replies(vec![
        rpc("getbestblockhash", json!(TIP)),
        rpc("getblockheader", json!({"hash":TIP,"height":120})),
        rpc(
            "gettxout",
            json!({"bestblock":TIP,"value":0.001,"confirmations":3}),
        ),
        rpc("gettxout", Value::Null),
        rpc("getbestblockhash", json!(TIP)),
    ])
    .unwrap();
    let observed = ask(&core(server.base()), &known()).unwrap();
    assert_eq!(observed.tip_height, 120);
    assert_eq!(observed.tip_hash, TIP);
    assert_eq!(observed.coverage, "known_outputs");
    assert_eq!(observed.balance_msat(), 100_000_000);
    let diff = differences(&known(), &observed);
    assert_eq!(diff["matched"], 1);
    assert_eq!(diff["spent_on_backend"]["count"], 1);
    assert_eq!(
        diff["spent_on_backend"]["items"][0]["outpoint"],
        format!("{}:1", tx(2))
    );
    assert_eq!(diff["not_in_book"]["count"], 0);
    let requests = server.requests();
    assert!(
        requests[2].contains(&format!("[\"{}\",0,true]", tx(1))),
        "{}",
        requests[2]
    );
}

/// Coins of the chain that split off in 2026 never become a balance checkpoint.
#[test]
fn a_backend_on_the_split_chain_is_refused_before_any_coin_question() {
    let height = split::HEIGHT;
    let server = FakeProvider::replies(vec![
        rpc("getbestblockhash", json!(TIP)),
        rpc("getblockheader", json!({"hash":TIP,"height":height})),
        rpc("getblockhash", json!(OTHER_TIP)),
    ])
    .unwrap();
    let mut backend = core(server.base());
    backend["network"] = json!("main");
    assert_eq!(
        ask(&backend, &known()).unwrap_err().code,
        "backend_chain_split"
    );
    assert_eq!(server.requests().len(), 3);

    let server = FakeProvider::replies(vec![
        (200, TIP.into()),
        (200, height.to_string()),
        (200, OTHER_TIP.into()),
    ])
    .unwrap();
    let backend = json!({"name":"esplora","kind":"esplora","url":server.base(),"network":"main"});
    assert_eq!(
        ask(&backend, &known()).unwrap_err().code,
        "backend_chain_split"
    );
    assert_eq!(server.requests().len(), 3);
}

#[test]
fn a_moving_tip_is_asked_again_then_refused() {
    let round = || {
        vec![
            rpc("getbestblockhash", json!(TIP)),
            rpc("getblockheader", json!({"hash":TIP,"height":120})),
            rpc("gettxout", Value::Null),
            rpc("gettxout", Value::Null),
            rpc("getbestblockhash", json!(OTHER_TIP)),
        ]
    };
    let server = FakeProvider::replies([round(), round()].concat()).unwrap();
    let error = ask(&core(server.base()), &known()).unwrap_err();
    assert_eq!(error.code, "chain_moved");
    assert_eq!(server.requests().len(), 10);
}

#[test]
fn esplora_lists_coins_on_known_scripts_including_ones_the_book_lacks() {
    let server = FakeProvider::replies(vec![
        (200, TIP.into()),
        (200, "120".into()),
        (
            200,
            json!([
                {"txid":tx(1),"vout":0,"value":100_000,"status":{"confirmed":true}},
                {"txid":tx(3),"vout":2,"value":7,"status":{"confirmed":false}}
            ])
            .to_string(),
        ),
        (200, TIP.into()),
        (200, "120".into()),
    ])
    .unwrap();
    let backend = json!({"name":"e","kind":"esplora","url":format!("{}/api", server.base())});
    let observed = ask(&backend, &known()).unwrap();
    assert_eq!(observed.coverage, "known_scripts");
    assert_eq!(observed.balance_msat(), 100_007_000);
    let diff = differences(&known(), &observed);
    assert_eq!(diff["not_in_book"]["count"], 1);
    assert_eq!(diff["spent_on_backend"]["count"], 1);
    let hash = crate::scan::esplora_query_hash(SCRIPT).unwrap();
    assert!(server.requests()[2].starts_with(&format!("GET /api/scripthash/{hash}/utxo ")));
}

fn electrum_reply(id: u64, result: Value) -> (usize, String) {
    (
        1,
        format!("{}\n", json!({"jsonrpc":"2.0","id":id,"result":result})),
    )
}

#[test]
fn electrum_lists_unspent_coins_per_script() {
    let server = FakeElectrum::script(vec![
        electrum_reply(1, json!(["Fulcrum 1.11", "1.4"])),
        electrum_reply(2, json!({"height":0,"hex":GENESIS_HEADER})),
        electrum_reply(
            3,
            json!([{"tx_hash":tx(1),"tx_pos":0,"value":100_000,"height":5},
                   {"tx_hash":tx(2),"tx_pos":1,"value":4_000,"height":0}]),
        ),
        electrum_reply(4, json!({"height":0,"hex":GENESIS_HEADER})),
    ])
    .unwrap();
    let backend = json!({"name":"f","kind":"electrum","url":server.url()});
    let observed = ask(&backend, &known()).unwrap();
    assert_eq!(observed.tip_hash, TIP);
    let diff = differences(&known(), &observed);
    assert_eq!(diff["matched"], 1);
    assert_eq!(diff["amount_differs"]["count"], 1);
    assert_eq!(
        diff["amount_differs"]["items"][0]["backend_msat"],
        4_000_000
    );
    let requests = server.requests();
    assert!(requests[2].contains("blockchain.scripthash.listunspent"));
    assert!(requests[2].contains(&crate::scan::script_hash(SCRIPT).unwrap()));
}

#[test]
fn oversized_wallets_and_offline_mode_contact_nothing() {
    let server = FakeProvider::replies(vec![rpc("getbestblockhash", json!(TIP))]).unwrap();
    let mut big = known();
    big.unspent = (0..=MAX_ITEMS)
        .map(|n| Output {
            txid: tx(1),
            vout: n as u32,
            amount_msat: 1000,
        })
        .collect();
    let error = ask(&core(server.base()), &big).unwrap_err();
    assert_eq!(error.code, "validation");
    let offline = gate(Offline::Offline);
    assert!(observe(
        &core(server.base()),
        &known(),
        &offline,
        "fixture",
        deadline()
    )
    .is_err());
    assert!(server.requests().is_empty());
}

#[test]
fn esplora_refuses_http_404_and_non_array_coin_lists() {
    for reply in [
        (404, "not found".to_owned()),
        (200, "{}".to_owned()),
        (200, "null".to_owned()),
    ] {
        let server =
            FakeProvider::replies(vec![(200, TIP.into()), (200, "120".into()), reply]).unwrap();
        let backend = json!({"name":"e","kind":"esplora","url":format!("{}/api", server.base())});
        assert!(
            ask(&backend, &known()).is_err(),
            "missing or non-array Esplora UTXO reply must fail closed"
        );
    }
}

#[test]
fn script_indexed_backends_refuse_coins_without_scripts_while_core_checks_them() {
    let mut partial = known();
    partial.unspent_without_script = 1;

    let esplora_server = FakeProvider::replies(vec![(200, TIP.into())]).unwrap();
    let esplora =
        json!({"name":"e","kind":"esplora","url":format!("{}/api", esplora_server.base())});
    let err = ask(&esplora, &partial).unwrap_err();
    assert_eq!(err.code, "validation");
    assert!(esplora_server.requests().is_empty());

    let electrum_server = FakeElectrum::script(vec![]).unwrap();
    let electrum = json!({"name":"f","kind":"electrum","url":electrum_server.url()});
    let err = ask(&electrum, &partial).unwrap_err();
    assert_eq!(err.code, "validation");
    assert!(electrum_server.requests().is_empty());

    // Bitcoin Core checks by outpoint (`gettxout`), so missing scripts still work.
    let core_server = FakeProvider::replies(vec![
        rpc("getbestblockhash", json!(TIP)),
        rpc("getblockheader", json!({"hash":TIP,"height":120})),
        rpc(
            "gettxout",
            json!({"bestblock":TIP,"value":0.001,"confirmations":3}),
        ),
        rpc("gettxout", Value::Null),
        rpc("getbestblockhash", json!(TIP)),
    ])
    .unwrap();
    let observed = ask(&core(core_server.base()), &partial).unwrap();
    assert_eq!(observed.coverage, "known_outputs");
    assert_eq!(observed.balance_msat(), 100_000_000);
}
