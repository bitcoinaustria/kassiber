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

fn kassiber(root: &Path, args: &[&str], stdin: Option<&str>) -> Value {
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

fn method<'a>(plan: &'a Value, store: &str, id: &str) -> &'a Value {
    plan["payment_methods"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["store_id"] == store && m["payment_method_id"] == id)
        .unwrap_or_else(|| panic!("no {store}:{id} in {plan}"))
}

#[test]
fn a_store_with_ark_checkout_off_sets_up_its_bark_wallet() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let hits = Arc::new(Mutex::new(Vec::new()));
    let server = btcpay(hits.clone());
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
    kassiber(
        root,
        &[
            "backends",
            "create",
            "shop",
            "--kind",
            "btcpay",
            "--url",
            server.base(),
            "--network",
            "regtest",
            "--token-stdin",
        ],
        Some(KEY),
    );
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

    let applied = kassiber(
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
