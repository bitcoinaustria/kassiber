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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const KEY: &str = "synthetic-btcpay-key";

/// A BTCPay 2.4 server supporting Lightning and optional Ark checkout.
/// `bark` serves its Bark wallet, `down` answers 503 (barkd unreachable).
fn btcpay(hits: Arc<Mutex<Vec<String>>>, ark_checkout: bool) -> (HandledProvider, Arc<AtomicBool>) {
    let payment_methods = |lnurl| {
        let mut methods = vec![json!({"paymentMethodId": "BTC-LN", "enabled": true})];
        if lnurl {
            methods.push(json!({"paymentMethodId": "BTC-LNURL", "enabled": true}));
        }
        if ark_checkout {
            methods.push(json!({"paymentMethodId": "BTC-ARK", "enabled": true}));
        }
        json!(methods)
    };
    let bark_methods = payment_methods(true);
    let down_methods = payment_methods(false);
    let recovered = Arc::new(AtomicBool::new(false));
    let ready = recovered.clone();
    let server = HandledProvider::start(move |request| {
        let target = request.target.as_str();
        hits.lock().unwrap().push(target.to_owned());
        let (status, body) = match target {
            "/api/v1/server/info" => (
                200,
                json!({"version": "2.4.7", "supportedPaymentMethods": ["BTC-LN", "BTC-ARK"]}),
            ),
            "/api/v1/api-keys/current" => (
                200,
                json!({"permissions": [
                    "btcpay.store.canviewstoresettings", "btcpay.store.canviewwallet",
                    "btcpay.store.canviewinvoices", "btcpay.store.canviewpayouts"
                ]}),
            ),
            "/api/v1/stores" => (
                200,
                json!([{"id": "bark", "name": "Bark shop"}, {"id": "down", "name": "Barkd down"}]),
            ),
            "/api/v1/stores/bark/payment-methods?onlyEnabled=true" => (
                200,
                bark_methods.clone(),
            ),
            "/api/v1/stores/down/payment-methods?onlyEnabled=true" => {
                (200, down_methods.clone())
            }
            "/api/v1/stores/bark/payment-methods/BTC-ARK/wallet" => (
                200,
                json!({"balance": "0.001", "confirmedBalance": "0.001", "unconfirmedBalance": "0"}),
            ),
            "/api/v1/stores/down/payment-methods/BTC-ARK/wallet" if ready.load(Ordering::Relaxed) => (
                200,
                json!({"balance": "0.001", "confirmedBalance": "0.001", "unconfirmedBalance": "0"}),
            ),
            "/api/v1/stores/down/payment-methods/BTC-ARK/wallet" => {
                (503, json!({"code": "service-unavailable"}))
            }
            path if path.starts_with("/api/v1/stores/down/invoices?") => (
                200,
                json!([
                    {
                        "id": "test-invoice", "status": "Settled", "currency": "EUR",
                        "amount": "10", "createdTime": 1737000000,
                        "payments": [
                            {"id": "ark-payment", "paymentMethodId": "BTC-ARK", "status": "Settled", "value": "0.0001", "receivedDate": 1737000001},
                            {"id": "lightning-payment", "paymentMethodId": "BTC-LN", "status": "Settled", "value": "0.0002", "receivedDate": 1737000002}
                        ]
                    }
                ]),
            ),
            path if path.starts_with("/api/v1/stores/down/payouts?") => (200, json!([])),
            _ => (400, json!({"code": "unexpected"})),
        };
        (status, body.to_string())
    })
    .unwrap();
    (server, recovered)
}

fn kassiber_command(root: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kassiber"));
    command
        .arg("--data-root")
        .arg(root.join("data"))
        .arg("--machine")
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
    let mut command = kassiber_command(root, args);
    let mut child = command.spawn().expect("the binary runs");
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

fn daemon_setup(root: &Path, args: Value) -> Value {
    use std::io::Write;
    let request = json!({
        "request_id": "setup",
        "kind": "ui.connections.btcpay.create",
        "args": args,
    });
    let mut child = kassiber_command(root, &["daemon"]).spawn().unwrap();
    writeln!(child.stdin.take().unwrap(), "{request}").unwrap();
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|response| response["request_id"] == "setup")
        .unwrap_or_else(|| panic!("{stdout}{}", String::from_utf8_lossy(&output.stderr)))
}

fn method<'a>(plan: &'a Value, store: &str, id: &str) -> &'a Value {
    plan["payment_methods"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["store_id"] == store && m["payment_method_id"] == id)
        .unwrap_or_else(|| panic!("no {store}:{id} in {plan}"))
}

fn init_book(root: &Path) {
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

fn save_backend(root: &Path, server: &str) {
    kassiber(
        root,
        &[
            "backends",
            "create",
            "shop",
            "--kind",
            "btcpay",
            "--url",
            server,
            "--network",
            "regtest",
            "--token-stdin",
        ],
        Some(KEY),
    );
}

#[test]
fn a_store_with_ark_checkout_off_sets_up_its_bark_wallet() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let hits = Arc::new(Mutex::new(Vec::new()));
    let (server, _) = btcpay(hits.clone(), false);
    init_book(root);
    save_backend(root, server.base());
    assert!(hits.lock().unwrap().is_empty(), "configuring asks nothing");

    let response = daemon_setup(
        root,
        json!({
            "mode": "account",
            "label": "Shop",
            "backend": "shop",
            "sync_provenance": false,
            "routes": [
                {"store_id": "bark", "payment_method_id": "BTC-ARK", "action": "wallet_source"},
                {"store_id": "bark", "payment_method_id": "BTC-LNURL", "action": "payment_ledger"},
            ],
        }),
    );
    assert_eq!(response["error"]["code"], "conflict", "{response}");
    assert_eq!(
        response["error"]["details"]["reason"], "bark_lightning_route_conflict",
        "{response}"
    );

    let plan = kassiber(root, &["btcpay", "inspect", "--backend", "shop"], None);
    let bark = method(&plan, "bark", "BTC-ARK");
    assert_eq!(bark["enabled"], false);
    assert_eq!(bark["wallet_history_available"], true);
    assert_eq!(bark["recommendation"]["action"], "wallet_source", "{bark}");
    assert_eq!(
        bark["recommendation"]["reason"], "import_bark_wallet_history",
        "{bark}"
    );
    for id in ["BTC-LN", "BTC-LNURL"] {
        let lightning = method(&plan, "bark", id);
        assert_eq!(
            lightning["recommendation"]["action"], "provenance_only",
            "{lightning}"
        );
        assert_eq!(lightning["actions"]["payment_ledger"]["available"], true);
    }
    // Keep booking the listed Lightning rail during the outage. A Bark
    // ledger remains available if the operator chooses it explicitly.
    let down = method(&plan, "down", "BTC-ARK");
    assert_eq!(down["wallet_history_error"], "unavailable", "{down}");
    assert_eq!(down["recommendation"]["action"], "skip", "{down}");
    assert_eq!(down["actions"]["payment_ledger"]["available"], true);
    assert_eq!(
        down["actions"]["wallet_source"]["reason"], "bark_wallet_history_unavailable",
        "{down}"
    );

    let applied = kassiber(
        root,
        &[
            "btcpay",
            "setup",
            "--backend",
            "shop",
            "--label",
            "Shop",
            "--recommended",
            "--no-sync",
        ],
        None,
    );
    let sources = applied["wallet_sources"].as_array().unwrap();
    assert_eq!(sources.len(), 1, "{applied}");
    assert_eq!(
        sources[0]["config"]["payment_method_id"], "BTC-ARK",
        "{applied}"
    );
    assert_eq!(sources[0]["config"]["store_id"], "bark", "{applied}");
    assert_eq!(sources[0]["config"]["network"], "regtest", "{applied}");
    let ledgers = applied["payment_ledgers"].as_array().unwrap();
    assert_eq!(ledgers.len(), 1, "{applied}");
    assert_eq!(ledgers[0]["config"]["store_id"], "down", "{applied}");
    assert_eq!(
        ledgers[0]["config"]["payment_method_id"], "BTC-LN",
        "{applied}"
    );
    let account_routes = applied["account_routes"].as_array().unwrap();
    assert_eq!(account_routes.len(), 2, "{applied}");
    for id in ["BTC-LN", "BTC-LNURL"] {
        assert!(
            account_routes
                .iter()
                .any(|route| route["store_id"] == "bark" && route["payment_method_id"] == id),
            "{applied}"
        );
    }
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

#[test]
fn a_store_with_ark_checkout_on_books_both_rails_during_an_outage() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let hits = Arc::new(Mutex::new(Vec::new()));
    let (server, recovered) = btcpay(hits.clone(), true);
    init_book(root);
    save_backend(root, server.base());

    let plan = kassiber(root, &["btcpay", "inspect", "--backend", "shop"], None);
    let bark = method(&plan, "down", "BTC-ARK");
    assert_eq!(
        bark["recommendation"]["reason"], "bark_payment_ledger_with_lightning",
        "{bark}"
    );

    let applied = kassiber(
        root,
        &[
            "btcpay",
            "setup",
            "--backend",
            "shop",
            "--label",
            "Shop",
            "--recommended",
            "--no-sync",
        ],
        None,
    );
    let sources = applied["wallet_sources"].as_array().unwrap();
    assert_eq!(sources.len(), 1, "{applied}");
    assert_eq!(sources[0]["config"]["store_id"], "bark", "{applied}");
    assert_eq!(
        sources[0]["config"]["payment_method_id"], "BTC-ARK",
        "{applied}"
    );
    let ledgers = applied["payment_ledgers"].as_array().unwrap();
    assert_eq!(ledgers.len(), 2, "{applied}");
    let account_routes = applied["account_routes"].as_array().unwrap();
    assert_eq!(account_routes.len(), 2, "{applied}");
    for (id, amount) in [("BTC-LN", 20_000_000), ("BTC-ARK", 10_000_000)] {
        let wallet = ledgers
            .iter()
            .find(|w| w["config"]["store_id"] == "down" && w["config"]["payment_method_id"] == id)
            .unwrap_or_else(|| panic!("{applied}"));
        let label = wallet["label"].as_str().unwrap();
        let synced = kassiber(root, &["wallets", "sync", "--wallet", label], None);
        assert_eq!(synced[0]["status"], "synced", "{synced}");
        assert_eq!(synced[0]["ledger"]["payments"], 1, "{synced}");
        assert_eq!(
            synced[0]["inserted_records"][0]["amount_msat"], amount,
            "{synced}"
        );

        if id == "BTC-ARK" {
            recovered.store(true, Ordering::Relaxed);
            let synced = kassiber(root, &["wallets", "sync", "--wallet", label], None);
            assert_eq!(synced[0]["source_mode"], "payments", "{synced}");
            assert_eq!(
                synced[0]["bark_wallet_history"], "lightning_ledger_review_required",
                "{synced}"
            );
        }
    }
    assert!(
        !hits
            .lock()
            .unwrap()
            .iter()
            .any(|hit| hit.contains("/wallet/transactions")),
        "conversion must wait for review"
    );
}

#[test]
fn a_store_with_a_lightning_ledger_requires_review_before_adding_bark() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (server, _) = btcpay(Arc::new(Mutex::new(Vec::new())), false);
    init_book(root);
    save_backend(root, server.base());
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
            "bark:BTC-LN=payment_ledger",
            "--no-sync",
        ],
        None,
    );

    let plan = kassiber(root, &["btcpay", "inspect", "--backend", "shop"], None);
    let bark = method(&plan, "bark", "BTC-ARK");
    assert_eq!(bark["recommendation"]["action"], "skip", "{bark}");
    assert_eq!(
        bark["recommendation"]["reason"],
        "bark_ledger_review_required"
    );
    assert_eq!(
        method(&plan, "down", "BTC-ARK")["recommendation"]["action"],
        "skip"
    );
    assert_eq!(
        method(&plan, "down", "BTC-LN")["recommendation"]["action"],
        "payment_ledger"
    );
    assert_eq!(
        bark["actions"]["wallet_source"]["available"], false,
        "{bark}"
    );
    let response = daemon_setup(
        root,
        json!({
            "mode": "account",
            "label": "Shop",
            "backend": "shop",
            "sync_provenance": false,
            "routes": [{"store_id": "bark", "payment_method_id": "BTC-ARK", "action": "wallet_source"}],
        }),
    );
    assert_eq!(response["error"]["code"], "conflict", "{response}");
    assert_eq!(
        response["error"]["details"]["reason"], "bark_ledger_review_required",
        "{response}"
    );
}

#[test]
fn inline_setup_refuses_an_ambiguous_network_before_saving_the_backend() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (server, _) = btcpay(Arc::new(Mutex::new(Vec::new())), false);
    init_book(root);
    let mut args = json!({
        "mode": "account",
        "label": "Shop",
        "backend_label": "shop",
        "server_url": server.base(),
        "api_key": KEY,
        "network": "signet",
        "sync_provenance": false,
        "routes": [{"store_id": "bark", "payment_method_id": "BTC-ARK", "action": "wallet_source"}],
    });
    let response = daemon_setup(root, args.clone());
    assert_eq!(
        response["error"]["code"], "btcpay_network_ambiguous",
        "{response}"
    );
    args["network"] = json!("regtest");
    let response = daemon_setup(root, args);
    let source = &response["data"]["wallet_sources"][0];
    assert_eq!(source["config"]["network"], "regtest", "{response}");
}

#[test]
fn omitted_and_legacy_main_networks_are_not_copied_into_balance_routes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (server, _) = btcpay(Arc::new(Mutex::new(Vec::new())), false);
    init_book(root);
    let mut args = json!({
        "mode": "account",
        "label": "Shop",
        "backend_label": "shop",
        "server_url": server.base(),
        "api_key": KEY,
        "sync_provenance": false,
        "routes": [{"store_id": "bark", "payment_method_id": "BTC-ARK", "action": "wallet_source"}],
    });
    let response = daemon_setup(root, args.clone());
    assert!(response["error"].is_null(), "{response}");
    assert_eq!(response["data"]["backend"]["network"], "", "{response}");
    assert!(
        response["data"]["routes"][0]["network"].is_null(),
        "{response}"
    );
    // The wallet still gets the same effective default as before. Setup
    // leaves the route and backend declaration unspecified.
    assert_eq!(
        response["data"]["wallet_sources"][0]["config"]["network"],
        "main"
    );

    // Older inline setup stored its mainnet default as the backend's network.
    kassiber(
        root,
        &["backends", "update", "shop", "--network", "main"],
        None,
    );
    let dry_run = kassiber(
        root,
        &[
            "btcpay",
            "setup",
            "--backend",
            "shop",
            "--label",
            "Shop",
            "--route",
            "down:BTC-LN=payment_ledger",
            "--dry-run",
        ],
        None,
    );
    assert!(dry_run["routes"][0]["network"].is_null(), "{dry_run}");
    for key in ["backend_label", "server_url", "api_key"] {
        args.as_object_mut().unwrap().remove(key);
    }
    args["backend"] = json!("shop");
    args["routes"][0] =
        json!({"store_id": "down", "payment_method_id": "BTC-LN", "action": "payment_ledger"});
    let response = daemon_setup(root, args);
    assert!(response["error"].is_null(), "{response}");
    assert!(
        response["data"]["routes"][0]["network"].is_null(),
        "{response}"
    );
}
