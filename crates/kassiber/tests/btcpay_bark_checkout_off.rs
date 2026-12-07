//! A store with Ark checkout off (docs/reference/backends.md#bark-wallets-btc-ark):
//! BTCPay lists only its Lightning, yet the inspection still finds the
//! store's Bark wallet and setup imports it, through the binary against a
//! loopback BTCPay on a disposable data root. Without it the store's
//! Lightning would live only in a payment ledger that never sees Bark sweep
//! the money on, so the sweep would book as new money.

use kassiber_net::test_support::HandledProvider;
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

const KEY: &str = "synthetic-btcpay-key";

/// A BTCPay 2.4 server supporting Bark whose stores take only Lightning:
/// `bark` serves its Bark wallet, `down` answers 503 (barkd unreachable).
fn btcpay(hits: Arc<Mutex<Vec<String>>>) -> HandledProvider {
    HandledProvider::start(move |request| {
        let target = request.target.as_str();
        hits.lock().unwrap().push(target.to_owned());
        let (status, body) = match target {
            "/api/v1/server/info" => (
                200,
                json!({"version": "2.4.7", "supportedPaymentMethods": ["BTC-LN", "BTC-ARK"]}),
            ),
            "/api/v1/api-keys/current" => (
                200,
                json!({"permissions": ["btcpay.store.canviewstoresettings", "btcpay.store.canviewwallet"]}),
            ),
            "/api/v1/stores" => (
                200,
                json!([{"id": "bark", "name": "Bark shop"}, {"id": "down", "name": "Barkd down"}]),
            ),
            "/api/v1/stores/bark/payment-methods?onlyEnabled=true"
            | "/api/v1/stores/down/payment-methods?onlyEnabled=true" => {
                (200, json!([{"paymentMethodId": "BTC-LN", "enabled": true}]))
            }
            "/api/v1/stores/bark/payment-methods/BTC-ARK/wallet" => (
                200,
                json!({"balance": "0.001", "confirmedBalance": "0.001", "unconfirmedBalance": "0"}),
            ),
            "/api/v1/stores/down/payment-methods/BTC-ARK/wallet" => {
                (503, json!({"code": "service-unavailable"}))
            }
            _ => (400, json!({"code": "unexpected"})),
        };
        (status, body.to_string())
    })
    .unwrap()
}

fn command(root: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kassiber"));
    command
        .arg("--data-root")
        .arg(root.join("data"))
        .args(args)
        // The test observer lets loopback through and stops anything else.
        .env("KASSIBER_TEST_NO_EGRESS", "1")
        .env_remove("KASSIBER_NO_EGRESS")
        .env_remove("KASSIBER_RUST_TEST_FAKE_STORE")
        .env("HOME", root)
        .env("XDG_DATA_HOME", root.join("data-home"))
        .env("XDG_CONFIG_HOME", root.join("config-home"))
        .env(
            "KASSIBER_OFFLINE_PREFERENCE_FILE",
            root.join("offline.json"),
        )
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    command
}

fn kassiber(root: &Path, args: &[&str], stdin: Option<&str>) -> Value {
    let mut all = vec!["--machine"];
    all.extend(args);
    let mut child = command(root, &all).spawn().expect("the binary runs");
    if let Some(text) = stdin {
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    } else {
        drop(child.stdin.take());
    }
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let value: Value = serde_json::from_str(&stdout).unwrap_or_else(|_| {
        panic!(
            "{args:?}: {stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        )
    });
    assert!(output.status.success(), "{args:?}: {value}");
    value["data"].clone()
}

fn method<'a>(plan: &'a Value, store: &str, id: &str) -> &'a Value {
    plan["payment_methods"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["store_id"] == store && m["payment_method_id"] == id)
        .unwrap_or_else(|| panic!("no {store}:{id} in {plan}"))
}

/// A fresh book with no network.
fn init(root: &Path) {
    for args in [
        &["init"][..],
        &["workspaces", "create", "Shop"],
        &[
            "profiles",
            "create",
            "--workspace",
            "Shop",
            "--fiat-currency",
            "EUR",
            "Book",
        ],
        &["context", "set", "--workspace", "Shop", "--profile", "Book"],
    ] {
        kassiber(root, args, None);
    }
}

/// A fresh book with no network and the BTCPay backend `shop`, declared on
/// `network` when given.
fn book(root: &Path, server: &str, network: Option<&str>) {
    init(root);
    let mut args = vec![
        "backends",
        "create",
        "shop",
        "--kind",
        "btcpay",
        "--url",
        server,
        "--token-stdin",
    ];
    if let Some(network) = network {
        args.extend(["--network", network]);
    }
    kassiber(root, &args, Some(KEY));
}

fn setup_bark_and_lightning(root: &Path) -> Value {
    kassiber(
        root,
        &[
            "btcpay",
            "setup",
            "--backend",
            "shop",
            "--label",
            "Shop",
            "--route",
            "bark:BTC-ARK=wallet_source",
            "--route",
            "bark:BTC-LN=payment_ledger",
            "--no-sync",
        ],
        None,
    )
}

/// The network each wallet the setup created was saved with.
fn networks(applied: &Value) -> Vec<(String, String)> {
    ["wallet_sources", "payment_ledgers"]
        .iter()
        .flat_map(|key| applied[*key].as_array().cloned().unwrap_or_default())
        .map(|w| {
            (
                w["config"]["payment_method_id"]
                    .as_str()
                    .unwrap_or("")
                    .to_owned(),
                w["config"]["network"].as_str().unwrap_or("").to_owned(),
            )
        })
        .collect()
}

#[test]
fn a_store_with_ark_checkout_off_sets_up_its_bark_wallet() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let hits = Arc::new(Mutex::new(Vec::new()));
    let server = btcpay(hits.clone());
    book(root, server.base(), Some("regtest"));
    assert!(hits.lock().unwrap().is_empty(), "configuring asks nothing");

    let plan = kassiber(root, &["btcpay", "inspect", "--backend", "shop"], None);
    let bark = method(&plan, "bark", "BTC-ARK");
    assert_eq!(bark["enabled"], false);
    assert_eq!(bark["wallet_history_available"], true);
    assert_eq!(bark["recommendation"]["action"], "wallet_source", "{bark}");
    assert_eq!(
        bark["recommendation"]["reason"], "import_bark_wallet_history",
        "{bark}"
    );
    // barkd down: offered with its error, kept as a ledger that switches to
    // the Bark wallet once it answers.
    let down = method(&plan, "down", "BTC-ARK");
    assert_eq!(down["wallet_history_error"], "unavailable", "{down}");
    assert_eq!(down["recommendation"]["action"], "payment_ledger", "{down}");
    assert_eq!(
        down["actions"]["wallet_source"]["reason"], "bark_wallet_history_unavailable",
        "{down}"
    );

    let applied = setup_bark_and_lightning(root);
    let sources = applied["wallet_sources"].as_array().unwrap();
    assert_eq!(sources.len(), 1, "{applied}");
    assert_eq!(
        sources[0]["config"]["payment_method_id"], "BTC-ARK",
        "{applied}"
    );
    assert_eq!(sources[0]["config"]["store_id"], "bark", "{applied}");
    // No store address proves the network and the book has none: the
    // backend's declared regtest stands in, not `main`.
    assert_eq!(
        networks(&applied),
        [
            ("BTC-ARK".to_owned(), "regtest".to_owned()),
            ("BTC-LN".to_owned(), "regtest".to_owned())
        ],
        "{applied}"
    );
    let asked = hits.lock().unwrap().clone();
    for store in ["bark", "down"] {
        let wallet = format!("/api/v1/stores/{store}/payment-methods/BTC-ARK/wallet");
        assert!(asked.contains(&wallet), "{asked:?}");
    }
    assert!(
        !asked.iter().any(|hit| hit.contains("/wallet/transactions")),
        "setup without sync reads no wallet history: {asked:?}"
    );
}

/// A mainnet backend saved without a network (the documented CLI flow) keeps
/// setting up a Lightning-only store's wallets on `main`, as before.
#[test]
fn an_undeclared_backend_keeps_the_mainnet_default() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let server = btcpay(Arc::new(Mutex::new(Vec::new())));
    book(root, server.base(), None);
    let applied = setup_bark_and_lightning(root);
    assert_eq!(
        networks(&applied),
        [
            ("BTC-ARK".to_owned(), "main".to_owned()),
            ("BTC-LN".to_owned(), "main".to_owned())
        ],
        "{applied}"
    );
}

/// Binds the book to a regtest instance.
fn bind_regtest(root: &Path) {
    let instance = "7f3b4d13-0000-4000-8000-000000000998";
    let plan = kassiber(
        root,
        &[
            "networks",
            "plan",
            "--environment",
            "regtest",
            "--chain-instance-id",
            instance,
        ],
        None,
    );
    kassiber(
        root,
        &[
            "networks",
            "bind",
            "--environment",
            "regtest",
            "--chain-instance-id",
            instance,
            "--plan-id",
            plan["plan_id"].as_str().unwrap(),
        ],
        None,
    );
}

/// The desktop's path (`ui.connections.btcpay.create`, account mode): a new
/// instance, named `network` when given, and the Bark wallet and Lightning
/// ledger of the Lightning-only store `bark`.
fn desktop_setup(root: &Path, server: &str, network: Option<&str>) -> Value {
    let mut args = json!({
        "mode": "account",
        "label": "Shop",
        "backend_label": "shop",
        "server_url": server,
        "api_key": KEY,
        "sync_provenance": false,
        "routes": [
            {"store_id": "bark", "payment_method_id": "BTC-ARK", "action": "wallet_source"},
            {"store_id": "bark", "payment_method_id": "BTC-LN", "action": "payment_ledger"}
        ]
    });
    if let Some(network) = network {
        args["network"] = json!(network);
    }
    let request = json!({
        "request_id": "1",
        "kind": "ui.connections.btcpay.create",
        "args": args,
    });
    let mut child = command(root, &["daemon"])
        .spawn()
        .expect("the daemon starts");
    {
        use std::io::Write;
        writeln!(child.stdin.take().unwrap(), "{request}").unwrap();
    }
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let answer = stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|record| record["request_id"] == "1")
        .unwrap_or_else(|| panic!("{stdout}{}", String::from_utf8_lossy(&output.stderr)));
    assert_eq!(answer["kind"], "ui.connections.btcpay.create", "{answer}");
    answer["data"].clone()
}

/// In a book with no network, a new instance's network reaches the
/// Lightning-only store's routes.
#[test]
fn the_desktop_setup_gives_routes_the_new_instance_network() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let server = btcpay(Arc::new(Mutex::new(Vec::new())));
    init(root);
    let applied = desktop_setup(root, server.base(), Some("regtest"));
    assert_eq!(
        networks(&applied),
        [
            ("BTC-ARK".to_owned(), "regtest".to_owned()),
            ("BTC-LN".to_owned(), "regtest".to_owned())
        ],
        "{applied}"
    );
}

/// A book bound to a network gives it to routes no address proves, as
/// before: neither the `main` a new instance saves by default nor a saved
/// backend's `main` overrides it.
#[test]
fn a_bound_book_keeps_giving_its_network() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let server = btcpay(Arc::new(Mutex::new(Vec::new())));
    init(root);
    bind_regtest(root);
    let applied = desktop_setup(root, server.base(), None);
    assert_eq!(
        networks(&applied),
        [
            ("BTC-ARK".to_owned(), "regtest".to_owned()),
            ("BTC-LN".to_owned(), "regtest".to_owned())
        ],
        "{applied}"
    );

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    book(root, server.base(), Some("main"));
    bind_regtest(root);
    let applied = setup_bark_and_lightning(root);
    assert_eq!(
        networks(&applied),
        [
            ("BTC-ARK".to_owned(), "regtest".to_owned()),
            ("BTC-LN".to_owned(), "regtest".to_owned())
        ],
        "{applied}"
    );
}
