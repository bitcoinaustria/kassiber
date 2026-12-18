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
    daemon_call(root, "ui.connections.btcpay.create", args)
}

fn daemon_call(root: &Path, kind: &str, args: Value) -> Value {
    use std::io::Write;
    let request = json!({
        "request_id": "setup",
        "kind": kind,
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

#[test]
fn reviewed_conversion_reconciles_lightning_sweep_and_preserves_receipt() {
    reconcile_sweep(true);
}

#[test]
fn cli_converts_a_single_lightning_ledger_in_place() {
    reconcile_sweep(false);
}

fn reconcile_sweep(two_ledgers: bool) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let history = Arc::new(AtomicBool::new(false));
    let ready = history.clone();
    let empty = Arc::new(AtomicBool::new(two_ledgers));
    let empty_history = empty.clone();
    let read = Arc::new(AtomicBool::new(false));
    let read_history = read.clone();
    let correct_quote = Arc::new(Mutex::new(None::<&'static str>));
    let correct_during_read = correct_quote.clone();
    let current_quote = Arc::new(Mutex::new("50000"));
    let quote = current_quote.clone();
    let database = root.join("data/kassiber.sqlite3");
    let txid = "ab".repeat(32);
    let hash = "cd".repeat(32);
    let server = HandledProvider::start(move |request| {
        let target = request.target.as_str();
        if target.contains("wallet/transactions") {read_history.store(true,Ordering::Relaxed);}
        if let Some(rate) = target.contains("/payouts?").then(|| correct_during_read.lock().unwrap().take()).flatten() {
            // A second writer corrects the quote after the invoice fetch,
            // without touching the plan or even the record timestamp.
            let conn = kassiber_store::rusqlite::Connection::open(&database).unwrap();
            assert_eq!(conn.execute(
                "UPDATE btcpay_provenance_records SET fiat_rate_exact=?1,
                 raw_json=json_set(raw_json,'$.rate',?1)
                 WHERE store_id='shop' AND record_type='payment' AND invoice_id='inv-123'", [rate]
            ).unwrap(), 1);
            *quote.lock().unwrap() = rate;
        }
        let body = match target {
            "/api/v1/server/info" => json!({"version":"2.4.7","supportedPaymentMethods":["BTC-ARK","BTC-CHAIN","BTC-LN"]}),
            "/api/v1/api-keys/current" => json!({"permissions":["btcpay.store.canviewstoresettings","btcpay.store.canviewwallet","btcpay.store.canviewinvoices","btcpay.store.canviewpayouts"]}),
            "/api/v1/stores" => json!([{"id":"shop","name":"Ticket shop"}]),
            "/api/v1/stores/shop/payment-methods?onlyEnabled=true" => json!([
                {"paymentMethodId":"BTC-LN","enabled":true},
                {"paymentMethodId":"BTC-LNURL","enabled":true},
                {"paymentMethodId":"BTC-ARK","enabled":true}
            ]),
            "/api/v1/stores/shop/payment-methods/BTC-ARK/wallet" => json!({"balance":"0"}),
            path if path.starts_with("/api/v1/stores/shop/invoices?") => json!([{
                "id":"inv-123","metadata":{"orderId":"pretix-123"},"amount":"10","currency":"EUR",
                "status":"Settled","createdTime":1737000000,
                "paymentMethods":[{"paymentMethodId":"BTC-LN","rate":*quote.lock().unwrap(),"payments":[
                    {"id":hash,"status":"Settled","value":"0.0002","receivedDate":1737000001}
                ]}]
            }]),
            path if path.starts_with("/api/v1/stores/shop/payouts?") => json!([{
                "id":"supplier","payoutMethodId":"BTC-CHAIN","payoutCurrency":"BTC","payoutAmount":"0.000099",
                "state":"Completed","date":1737000300,"paymentProof":{"transactionId":"ef".repeat(32)}
            }]),
            path if path.contains("BTC-ARK/wallet/transactions") && empty_history.load(Ordering::Relaxed) => json!([]),
            path if path.contains("BTC-ARK/wallet/transactions") => json!([
                {"id":"supplier-ark","kind":"ark-send","amount":"-0.000098","fee":"0.000001","status":"Confirmed","timestamp":1737000150},
                {"id":"sweep","kind":"send-onchain","transactionHash":txid,"amount":"-0.000101","fee":"0.000001","status":"Confirmed","timestamp":1737000100},
                {"id":"payment","kind":"lightning-receive","paymentHash":hash,"amount":if ready.load(Ordering::Relaxed) {"0.000199"} else {"0.000099"},"fee":"0.000001","status":"Confirmed","timestamp":1737000001}
            ]),
            path if path.contains("BTC-CHAIN/wallet/transactions") => json!([
                {"transactionHash":"ef".repeat(32),"amount":"-0.0001","status":"Confirmed","timestamp":1737000300},
                {"transactionHash":txid,"amount":"0.0001","status":"Confirmed","timestamp":1737000200}
            ]),
            _ => return (400, json!({"code":"unexpected"}).to_string()),
        };
        (200, body.to_string())
    }).unwrap();
    init_book(root);
    save_backend(root, server.base());
    let mut setup = json!({
        "mode":"account","backend":"shop","label":"Shop","sync_provenance":false,
        "routes":[
            {"store_id":"shop","payment_method_id":"BTC-ARK","action":"payment_ledger","label":"Ark"},
            {"store_id":"shop","payment_method_id":"BTC-LN","action":"payment_ledger","label":"Lightning"},
            {"store_id":"shop","payment_method_id":"BTC-LNURL","action":"payment_ledger","label":"Lightning"},
            {"store_id":"shop","payment_method_id":"BTC-CHAIN","action":"wallet_source","network":"regtest","label":"Chain"}
        ]
    });
    if !two_ledgers {
        setup["routes"].as_array_mut().unwrap().remove(0);
    }
    let response = daemon_setup(root, setup);
    assert!(response["error"].is_null(), "{response}");
    let inspect = || kassiber(root, &["btcpay", "inspect", "--backend", "shop"], None);
    let conversion = || method(&inspect(), "shop", "BTC-ARK")["bark_conversion"].clone();
    let apply = |plan: &Value| {
        daemon_setup(
            root,
            json!({
                "mode":"account","backend":"shop","label":"Shop","sync_provenance":true,
                "routes":[{"store_id":"shop","payment_method_id":"BTC-ARK","action":"convert_bark","conversion_id":plan["id"],"store_name":plan["store_name"]}]
            }),
        )
    };
    let stale = conversion();
    // The invoice is new to both ledgers. Empty history and a mismatched
    // principal must both leave the ledger available for its first sync.
    assert_eq!(stale["payments"], 0);
    let refused = apply(&stale);
    assert_eq!(
        refused["error"]["code"], "bark_migration_conflict",
        "{refused}"
    );
    assert!(read.swap(false, Ordering::Relaxed));
    empty.store(false, Ordering::Relaxed);
    assert_eq!(conversion(), stale);
    assert_eq!(kassiber(root, &["transactions", "list"], None), json!([]));
    let sync = |label| kassiber(root, &["wallets", "sync", "--wallet", label], None);
    let lightning = sync("Lightning");
    assert_eq!(lightning[0]["ledger"]["payments"], 1, "{lightning}");
    let original = kassiber(root, &["transactions", "list"], None)[0].clone();
    assert_eq!(original["fiat_rate_exact"], "50000", "{original}");
    let plan = conversion();
    assert_eq!(plan["payments"], 1, "{plan}");
    if two_ledgers {
        let reset = daemon_call(
            root,
            "ui.profiles.reset_data",
            json!({
                "confirm":"RESET", "confirm_profile":"Book",
                "auth_response":{"plaintext_delete_ack":"DELETE LOCAL DATA"}
            }),
        );
        assert!(reset["error"].is_null(), "{reset}");
        assert!(conversion().is_null());
        assert_eq!(apply(&plan)["error"]["code"], "bark_migration_conflict");
        sync("Lightning");
        assert_eq!(
            kassiber(root, &["transactions", "list"], None)[0]["id"],
            original["id"]
        );
    }
    let plan = conversion();
    assert_eq!(plan["payments"], 1, "{plan}");
    assert_eq!(apply(&stale)["error"]["code"], "bark_migration_conflict");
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
            "shop:BTC-ARK=convert_bark",
            "--dry-run",
        ],
        None,
    );
    assert_eq!(dry_run["bark_conversion"], plan);
    assert!(dry_run.get("journals").is_none());
    assert!(!read.load(Ordering::Relaxed));
    let refused = apply(&plan);
    assert_eq!(
        refused["error"]["code"], "bark_migration_conflict",
        "{refused}"
    );
    assert_eq!(conversion(), plan);
    history.store(true, Ordering::Relaxed);
    // The desktop switch itself is the explicit import. It must price
    // fees and match a receiving wallet that already has the sweep.
    if two_ledgers {
        sync("Chain");
        kassiber(
            root,
            &["rates", "set", "BTC-EUR", "2025-01-16T00:00:00Z", "95000"],
            None,
        );
    }
    let plan = conversion();
    let converted = if two_ledgers {
        let stored_rate = || {
            let conn =
                kassiber_store::rusqlite::Connection::open(root.join("data/kassiber.sqlite3"))
                    .unwrap();
            conn.query_row(
                "SELECT fiat_rate_exact FROM btcpay_provenance_records WHERE record_type='payment' AND invoice_id='inv-123'",
                [], |r| r.get::<_, String>(0),
            ).unwrap()
        };
        *correct_quote.lock().unwrap() = Some("51000");
        let stale_refresh = daemon_call(
            root,
            "ui.btcpay.provenance.sync",
            json!({"backend":"shop","store_id":"shop"}),
        );
        assert_eq!(
            stale_refresh["error"]["code"], "conflict",
            "{stale_refresh}"
        );
        assert_eq!(stored_rate(), "51000");
        *correct_quote.lock().unwrap() = Some("52000");
        let refused = apply(&plan);
        assert_eq!(
            refused["error"]["code"], "bark_migration_conflict",
            "{refused}"
        );
        assert_eq!(conversion(), plan);
        assert_eq!(stored_rate(), "52000");
        apply(&plan)["data"].clone()
    } else {
        let route = format!("shop:BTC-ARK=convert_bark@{}", plan["id"].as_str().unwrap());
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
                &route,
            ],
            None,
        )
    };
    assert_eq!(
        converted["wallet_sources"][0]["config"]["payment_method_id"], "BTC-ARK",
        "{converted}"
    );
    assert_eq!(converted["journals"]["status"], "processed", "{converted}");
    if two_ledgers {
        assert_eq!(converted["journals"]["quarantines"], 0, "{converted}");
        // The supplier spends the unswept remainder. Its receipt must
        // already be traceable before the first incremental sync.
        let rows = kassiber(root, &["transactions", "list"], None);
        let receipt = rows
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == original["id"])
            .unwrap();
        assert_eq!(receipt["fiat_rate_exact"], "52000");
        let supplier = rows
            .as_array()
            .unwrap()
            .iter()
            .find(|t| {
                t["wallet"] == "Ark"
                    && t["direction"] == "outbound"
                    && t["amount_msat"] == 9_700_000
            })
            .unwrap();
        let proof = daemon_call(
            root,
            "ui.source_funds.review_context",
            json!({
                "target_transaction":supplier["id"], "reveal_mode":"labels_only","evidence_grades":true
            }),
        );
        assert_eq!(
            proof["data"]["btcpay_receipts"][0]["order_id"], "pretix-123",
            "{proof}"
        );
        let report = &proof["data"]["report"];
        assert_eq!(report["explain_gates"]["exportable"], true, "{report}");
        assert_eq!(
            report["allocations"]["gross_source_requirement"][0]["amount_msat"],
            9_800_000
        );
        let transfers = kassiber(root, &["journals", "transfers", "list"], None);
        assert_eq!(
            transfers["custody_transfers"][0]["custody_state"],
            "internal_verified"
        );
    }
    let active = kassiber(root, &["wallets", "list"], None);
    assert!(
        active.as_array().unwrap().iter().any(|w| {
            w["id"] == converted["wallet_sources"][0]["id"]
                && w["scan_bounds"]["last_synced_at"].is_string()
        }),
        "{active}"
    );
    assert!(conversion().is_null());
    let groups = daemon_call(root, "ui.sources.groups", json!({}));
    let group = &groups["data"]["groups"][0];
    assert_eq!(group["label"], "Ticket shop", "{groups}");
    let wallets = group["wallets"].as_array().unwrap();
    assert_eq!(wallets.len(), 2, "{group}");
    assert!(wallets.iter().all(|w| w["role"] == "wallet_source"));
    assert_eq!(group["records_only"][0]["id"], "BTC-LN");
    assert_eq!(group["records_only"][1]["id"], "BTC-LNURL");
    let target = if two_ledgers { "Ark" } else { "Lightning" };
    let again = sync(target);
    assert_eq!(again[0]["status"], "synced", "{again}");
    let chain = sync("Chain");
    assert_eq!(chain[0]["status"], "synced", "{chain}");
    let txs = kassiber(root, &["transactions", "list"], None);
    assert_eq!(txs.as_array().unwrap().len(), 6, "{txs}");
    let receipt = txs
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == original["id"])
        .unwrap();
    assert_eq!(receipt["wallet"], target);
    assert_eq!(
        receipt["description"],
        "BTCPay · Ticket shop · Order pretix-123 · Invoice inv-123"
    );
    assert_eq!(
        receipt["fiat_value_exact"],
        if two_ledgers { "10.4000" } else { "10.0000" }
    );
    assert_eq!(receipt["pricing_method"], "btcpay_payment_rate");
    assert_eq!(receipt["kind"], "deposit");
    assert_eq!(receipt["amount_msat"], 20_000_000);
    kassiber(
        root,
        &["rates", "set", "BTC-EUR", "2025-01-16T00:00:00Z", "95000"],
        None,
    );
    let processed = kassiber(root, &["journals", "process"], None);
    let transfers = kassiber(root, &["journals", "transfers", "list"], None);
    assert_eq!(processed["quarantined"], 0, "{processed}");
    assert_eq!(processed["custody_quantity"]["differences"], 0);
    assert_eq!(processed["transfers_detected"], 1);
    let custody = &transfers["custody_transfers"][0];
    assert_eq!(custody["basis_state"], "eligible", "{transfers}");
    assert_eq!(custody["custody_state"], "internal_verified");
    assert_eq!(custody["from_wallet"], target);
    assert_eq!(custody["to_wallet"], "Chain");
    let pair = &transfers["same_asset_transfers"][0];
    assert_eq!(pair["received_msat"], 10_000_000);
    assert_eq!(pair["fee_msat"], 100_000);
    let after = kassiber(root, &["transactions", "list"], None);
    let priced = after
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == original["id"])
        .unwrap();
    assert_eq!(
        priced["fiat_rate_exact"],
        if two_ledgers { "52000" } else { "50000" }
    );
    assert_eq!(priced["pricing_provider"], "btcpay");
    let sweep = after
        .as_array()
        .unwrap()
        .iter()
        .find(|t| {
            t["wallet"] == target && t["direction"] == "outbound" && t["amount_msat"] == 10_000_000
        })
        .unwrap();
    let proof = kassiber(
        root,
        &[
            "reports",
            "source-funds",
            "--target-transaction",
            sweep["id"].as_str().unwrap(),
            "--evidence-grades",
        ],
        None,
    );
    assert!(
        proof["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["btcpay_reference"]["order_id"] == "pretix-123"),
        "{proof}"
    );
    assert_eq!(proof["explain_gates"]["exportable"], true, "{proof}");
    let chain = after
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["wallet"] == "Chain" && t["direction"] == "outbound")
        .unwrap();
    assert_eq!(chain["fee_msat"], 100_000, "{chain}");
    assert_eq!(
        chain["description"],
        "BTCPay · Ticket shop · Payout supplier"
    );
    let review = daemon_call(
        root,
        "ui.source_funds.review_context",
        json!({
            "target_transaction":chain["id"],"reveal_mode":"labels_only","evidence_grades":true,
            "report_options":{"omit_sections":["identifying_details"]}
        }),
    );
    assert_eq!(
        review["data"]["btcpay_receipts"][0]["order_id"], "pretix-123",
        "{review}"
    );
    let summary = &review["data"]["report"];
    assert_eq!(summary["explain_gates"]["exportable"], true, "{summary}");
    assert!(!summary.to_string().contains("pretix-123"));
    assert!(!summary.to_string().contains("inv-123"));
    assert_eq!(
        summary["allocations"]["gross_source_requirement"][0]["amount_msat"], 10_100_000,
        "{summary}"
    );
    if two_ledgers {
        // The invoice can change after the wallet and its journals are current.
        // A store-only refresh must retire the old price without applying the new one.
        let state = || {
            let conn =
                kassiber_store::rusqlite::Connection::open(root.join("data/kassiber.sqlite3"))
                    .unwrap();
            conn.query_row(
                "SELECT p.journal_input_version, p.last_processed_at IS NULL, t.fiat_rate_exact
                 FROM transactions t JOIN profiles p ON p.id=t.profile_id WHERE t.id=?",
                [original["id"].as_str().unwrap()],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, bool>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ))
                },
            )
            .unwrap()
        };
        let refresh = || {
            daemon_call(
                root,
                "ui.btcpay.provenance.sync",
                json!({"backend":"shop","store_id":"shop"}),
            )
        };
        let before = state();
        assert_eq!(before.2.as_deref(), Some("52000"));
        assert!(!before.1);
        assert!(refresh()["error"].is_null());
        assert_eq!(state(), before);
        *current_quote.lock().unwrap() = "53000";
        let changed = refresh();
        let retired = state();
        assert_eq!(retired.2, None);
        assert!(retired.0 > before.0 && retired.1);
        assert_eq!(changed["data"]["journal_invalidated"], true, "{changed}");
        assert!(refresh()["error"].is_null());
        assert_eq!(state(), retired);
        assert_eq!(sync(target)[0]["status"], "synced");
        assert_eq!(state().2.as_deref(), Some("53000"));
    }
}
