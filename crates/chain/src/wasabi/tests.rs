use super::*;
use kassiber_net::test_support::HandledProvider;
use kassiber_net::{Ledger, Offline};
use std::sync::{Arc, Mutex};

const USER: &str = "fixture-user";
const PASSWORD: &str = "fixture-password";

fn gate(offline: Offline) -> Gate {
    Gate::new(move || offline, Ledger::default())
}
/// A Wasabi data directory whose settings are `config`.
fn root(config: &Value) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    // Wasabi writes its settings with a BOM.
    std::fs::write(root.path().join("Config.json"), format!("\u{feff}{config}")).unwrap();
    root
}
fn enabled(url: &str) -> Value {
    json!({"JsonRpcServerEnabled": true, "JsonRpcUser": USER, "JsonRpcPassword": PASSWORD,
        "JsonRpcServerPrefixes": [url]})
}

type Calls = Arc<Mutex<Vec<(String, String)>>>;
/// A Wasabi that answers `method` with `reply(method, path)`, after checking
/// the login; the calls it saw as `(method, path)`.
fn wasabi(reply: impl Fn(&str) -> Value + Send + 'static) -> (HandledProvider, Calls) {
    let calls = Calls::default();
    let seen = calls.clone();
    let login = format!(
        "Basic {}",
        encode_base64(format!("{USER}:{PASSWORD}").as_bytes())
    );
    let fake = HandledProvider::start(move |request| {
        if request.header("authorization") != Some(login.as_str()) {
            return (401, String::new());
        }
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let method = body["method"].as_str().unwrap().to_owned();
        let answer = reply(&method);
        seen.lock().unwrap().push((method, request.target.clone()));
        (200, answer.to_string())
    })
    .unwrap();
    (fake, calls)
}
fn running(method: &str) -> Value {
    match method {
        "getstatus" => json!({"result": {"network": "Main", "filtersLeft": 0}}),
        "listwallets" => {
            json!({"result": [{"walletName": "Main Wallet"}, {"walletName": "Büro/2"}]})
        }
        "gethistory" => json!({"result": [
            {"datetime": 1576568069, "height": "608514", "amount": 12345, "label": "", "tx": "aa", "islikelycoinjoin": true},
            {"datetime": 1576654469, "height": "Mempool", "amount": -5, "label": "", "tx": "bb", "islikelycoinjoin": false}
        ]}),
        "listcoins" => json!({"result": [{"txid": "aa", "index": 0, "keyPath": "84'/0'/0'/0/1"}]}),
        _ => json!({"error": {"code": -32601, "message": "method not found"}}),
    }
}

#[test]
fn a_running_wasabi_lists_its_wallets_and_returns_one_history() {
    let (fake, calls) = wasabi(running);
    let root = root(&enabled(&format!("{}/", fake.base())));
    let gate = gate(Offline::Online);
    let found = find(&gate, "fixture", root.path()).unwrap();
    assert_eq!(
        found,
        json!({"state": "ready", "wallets": ["Main Wallet", "Büro/2"]})
    );
    let read = history(&gate, "fixture", root.path(), &json!({"wallet": "Büro/2"})).unwrap();
    assert_eq!(read["state"], "ready");
    assert_eq!(read["transactions"], 2);
    assert_eq!(read["coinjoins"], 1);
    assert_eq!(read["unconfirmed"], 1);
    assert_eq!(read["first"], "2019-12-17T07:34:29Z");
    assert_eq!(read["last"], "2019-12-18T07:34:29Z");
    assert_eq!(read["syncing"], false);
    assert_eq!(read["bundle"]["gethistory"].as_array().unwrap().len(), 2);
    assert_eq!(
        read["bundle"]["listcoins"],
        json!([{"txid": "aa", "index": 0, "keyPath": "0/1"}])
    );
    // Only reads, the name as one encoded path segment, and never the login.
    assert_eq!(
        calls
            .lock()
            .unwrap()
            .iter()
            .map(|(method, path)| format!("{method} {path}"))
            .collect::<Vec<_>>(),
        [
            "getstatus /",
            "listwallets /",
            "getstatus /",
            "gethistory /B%C3%BCro%2F2",
            "listcoins /B%C3%BCro%2F2"
        ]
    );
    for answer in [&found, &read] {
        let text = answer.to_string();
        assert!(!text.contains(USER) && !text.contains(PASSWORD), "{text}");
    }
}

/// The heights the importer takes as blocks, and no others.
#[test]
fn only_block_heights_count_as_confirmed() {
    let max = i64::from(i32::MAX);
    for height in [json!(1), json!("608514"), json!(max - 2)] {
        assert!(mined(&height), "{height}");
    }
    for height in [
        json!(0),
        json!(-1),
        json!(max - 1),
        json!((max).to_string()),
        json!("Mempool"),
        json!(null),
    ] {
        assert!(!mined(&height), "{height}");
    }
}

#[test]
fn what_the_user_can_fix_is_a_state_and_sends_nothing() {
    let gate = gate(Offline::Online);
    let empty = tempfile::tempdir().unwrap();
    let state = |root: &Path| find(&gate, "fixture", root).unwrap();
    assert_eq!(state(empty.path()), json!({"state": "not_installed"}));
    let off = root(&json!({"JsonRpcServerEnabled": false}));
    assert_eq!(state(off.path()), json!({"state": "rpc_off"}));
    // The file, not the user, names the address: only this computer counts.
    for remote in [
        "http://192.0.2.1:37128/",
        "https://127.0.0.1:37128/",
        "http://127.example.com:37128/",
        "http://+.example.com:37128/",
    ] {
        let remote = root(&enabled(remote));
        assert_eq!(state(remote.path()), json!({"state": "remote_address"}));
    }
    let test = root(&enabled(DEFAULT_ADDRESS));
    std::fs::write(test.path().join("network"), "TestNet\n").unwrap();
    assert_eq!(
        state(test.path()),
        json!({"state": "other_network", "network": "TestNet"})
    );
    assert!(gate.attempts().records.is_empty());
    let broken = tempfile::tempdir().unwrap();
    std::fs::write(broken.path().join("Config.json"), "{").unwrap();
    assert_eq!(
        find(&gate, "fixture", broken.path()).unwrap_err().code,
        "validation"
    );
}

#[test]
fn addresses_prefer_this_computers_ip_literal() {
    assert_eq!(address(&json!([])).unwrap(), DEFAULT_ADDRESS);
    assert_eq!(address(&Value::Null).unwrap(), DEFAULT_ADDRESS);
    assert_eq!(
        address(&json!(["http://localhost:1/", "http://127.0.0.1:2/"])).unwrap(),
        "http://127.0.0.1:2/"
    );
    assert_eq!(
        address(&json!(["http://+:37128/"])).unwrap(),
        "http://127.0.0.1:37128/"
    );
}

#[test]
fn a_wasabi_that_cannot_answer_says_why() {
    let online = gate(Offline::Online);
    let args = json!({"wallet": "Main Wallet"});
    // Enabled, but nothing listens.
    let gone = wasabi(running).0.base().to_owned();
    let closed = root(&enabled(&gone));
    assert_eq!(
        find(&online, "fixture", closed.path()).unwrap(),
        json!({"state": "not_running"})
    );
    // A running Wasabi with an older login.
    let (fake, _) = wasabi(running);
    let mut other = enabled(fake.base());
    other["JsonRpcPassword"] = json!("changed");
    let other = root(&other);
    assert_eq!(
        find(&online, "fixture", other.path()).unwrap(),
        json!({"state": "login_refused"})
    );
    // Offline mode refuses before anything is sent.
    let offline = gate(Offline::Offline);
    let on = root(&enabled(fake.base()));
    for result in [
        find(&offline, "fixture", on.path()),
        history(&offline, "fixture", on.path(), &args),
    ] {
        assert_eq!(result.unwrap_err().code, "network_egress_disabled");
    }
    assert!(offline.attempts().records.is_empty());

    for (message, state) in [
        ("There is no wallet loaded.", "not_loaded"),
        ("Wallet 'Main Wallet' not found.", "not_found"),
        ("Something else", "unexpected_answer"),
    ] {
        let (fake, _) = wasabi(move |method| match method {
            "gethistory" => json!({"error": {"code": -32603, "message": message}}),
            method => running(method),
        });
        let root = root(&enabled(fake.base()));
        assert_eq!(
            history(&online, "fixture", root.path(), &args).unwrap()["state"],
            state
        );
    }
    // An unknown method says nothing about the wallet.
    let (fake, _) = wasabi(|method| match method {
        "gethistory" => json!({"error": {"code": -32601, "message": "Method not found"}}),
        method => running(method),
    });
    let old = root(&enabled(fake.base()));
    assert_eq!(
        history(&online, "fixture", old.path(), &args).unwrap(),
        json!({"state": "unexpected_answer"})
    );
    // Connected, but no answer in time.
    let (silent, _) = wasabi(|method| {
        std::thread::sleep(Duration::from_secs(6));
        running(method)
    });
    let busy = root(&enabled(silent.base()));
    assert_eq!(
        find(&online, "fixture", busy.path()).unwrap(),
        json!({"state": "busy"})
    );
    // The running network decides, whatever the settings file says.
    let (fake, _) = wasabi(|_| json!({"result": {"network": "RegTest"}}));
    let reg = root(&enabled(fake.base()));
    assert_eq!(
        history(&online, "fixture", reg.path(), &args).unwrap(),
        json!({"state": "other_network", "network": "RegTest"})
    );
}

/// Coins missing from a list count as spent: one that failed, or that Wasabi
/// has not finished, is left out.
#[test]
fn a_failed_or_unfinished_coin_list_is_left_out_of_the_bundle() {
    for left in [0, 12] {
        let (fake, calls) = wasabi(move |method| match method {
            "listcoins" => json!({"error": {"code": -32603, "message": "busy"}}),
            "getstatus" => json!({"result": {"network": "Main", "filtersLeft": left}}),
            method => running(method),
        });
        let root = root(&enabled(fake.base()));
        let read = history(
            &gate(Offline::Online),
            "fixture",
            root.path(),
            &json!({"wallet": "Main Wallet"}),
        )
        .unwrap();
        assert_eq!(read["coins_unavailable"], true);
        assert_eq!(read["syncing"], left > 0);
        assert!(read["bundle"].get("listcoins").is_none());
        let asked = calls.lock().unwrap().iter().any(|(m, _)| m == "listcoins");
        assert_eq!(asked, left == 0);
    }
}
