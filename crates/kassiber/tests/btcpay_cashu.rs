//! Cashu payments of a BTCPay store (docs/reference/backends.md#cashu-ecash),
//! as a Numo point of sale makes them: booked as bitcoin where the store
//! keeps the ecash, and never a second time where a tracked wallet already
//! receives them over Lightning. Through the binary against a loopback
//! BTCPay on a disposable data root; the answers follow the plugin's source.

use kassiber_net::test_support::HandledProvider;
use serde_json::{json, Value};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const KEY: &str = "synthetic-btcpay-key";
const CONFIG: &str = "/api/v1/stores/shop/cashu";

/// The basket Numo attaches to a sale of items, as JSON text.
fn basket() -> String {
    json!({
        "id": "basket", "checkoutTimestamp": 1737000000000i64,
        "currency": "EUR", "bitcoinPrice": 95000.0, "totalSatoshis": 10000,
        "items": [
            {"itemId": "a", "name": "Melange", "displayName": "Melange - Large", "quantity": 2},
            {"itemId": "b", "name": "Strudel", "displayName": "Strudel", "quantity": 1}
        ]
    })
    .to_string()
}

fn sale(id: &str, metadata: Value, sats: i64) -> Value {
    json!({
        "id": id, "status": "Settled", "currency": "SATS", "amount": sats.to_string(),
        "createdTime": 1737000000, "metadata": metadata,
        "payments": [{
            "id": format!("cashu-{id}"), "paymentMethodId": "CASHU", "status": "Settled",
            "value": format!("0.{sats:08}"), "rate": "100000000", "receivedDate": 1737000001
        }]
    })
}

struct Shop {
    server: HandledProvider,
    hits: Arc<Mutex<Vec<String>>>,
    /// The plugin's `paymentModel`; `None` answers 404 (an older plugin).
    mode: Arc<Mutex<Option<&'static str>>>,
    /// Lists one more sale.
    extra: Arc<AtomicBool>,
}

impl Shop {
    fn start(cashu: bool, mode: Option<&'static str>) -> Self {
        let hits = Arc::new(Mutex::new(Vec::new()));
        let mode = Arc::new(Mutex::new(mode));
        let extra = Arc::new(AtomicBool::new(false));
        let (seen, current, more) = (hits.clone(), mode.clone(), extra.clone());
        let server = HandledProvider::start(move |request| {
            let target = request.target.as_str();
            seen.lock().unwrap().push(target.to_owned());
            let (status, body) = match target {
                "/api/v1/server/info" => (200, json!({"version": "2.4.7"})),
                "/api/v1/api-keys/current" => (
                    200,
                    json!({"permissions": [
                        "btcpay.store.canviewstoresettings", "btcpay.store.canviewwallet",
                        "btcpay.store.canviewinvoices", "btcpay.store.canviewpayouts"
                    ]}),
                ),
                "/api/v1/stores" => (200, json!([{"id": "shop", "name": "Kiosk"}])),
                "/api/v1/stores/shop/payment-methods?onlyEnabled=true" => {
                    let mut methods = vec![json!({"paymentMethodId": "BTC-LN", "enabled": true})];
                    if cashu {
                        methods.push(json!({"paymentMethodId": "CASHU", "enabled": true}));
                    }
                    (200, json!(methods))
                }
                CONFIG => match *current.lock().unwrap() {
                    Some(mode) => (
                        200,
                        json!({
                            "enabled": true, "paymentModel": mode,
                            "trustedMintsUrls": ["https://private-mint.example"], "feeConfig": null
                        }),
                    ),
                    None => (404, json!({"code": "not-found"})),
                },
                path if path.starts_with("/api/v1/stores/shop/invoices?") => {
                    let mut sales = vec![
                        // 10,000 sats and a tip of 500 at the counter's rate.
                        sale("numo-sale", json!({"posData": basket()}), 10_500),
                        // The same basket on an ordered invoice is not Numo's,
                        // and a keypad sale has none: neither names a rate.
                        sale(
                            "ordered",
                            json!({"orderId": "o-1", "posData": basket()}),
                            20_000,
                        ),
                        sale(
                            "keypad",
                            json!({"itemDesc": "Payment of 30000 sats"}),
                            30_000,
                        ),
                    ];
                    if more.load(Ordering::Relaxed) {
                        sales.push(sale("meanwhile", json!({}), 40_000));
                    }
                    (200, json!(sales))
                }
                path if path.starts_with("/api/v1/stores/shop/payouts?") => (200, json!([])),
                _ => (400, json!({"code": "unexpected"})),
            };
            (status, body.to_string())
        })
        .unwrap();
        Shop {
            server,
            hits,
            mode,
            extra,
        }
    }

    fn mode_reads(&self) -> usize {
        self.hits
            .lock()
            .unwrap()
            .iter()
            .filter(|hit| *hit == CONFIG)
            .count()
    }
}

/// The envelope of one command, successful or not.
fn run(root: &Path, args: &[&str], stdin: Option<&str>) -> Value {
    let stdout = output(root, args, stdin.unwrap_or_default());
    serde_json::from_str(&stdout).unwrap_or_else(|_| panic!("{args:?}: {stdout}"))
}

/// The daemon's reply to one request.
fn daemon(root: &Path, kind: &str, args: Value) -> Value {
    let request = json!({"request_id": "ask", "kind": kind, "args": args});
    let stdout = output(root, &["daemon"], &format!("{request}\n"));
    stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|reply| reply["request_id"] == "ask")
        .unwrap_or_else(|| panic!("{stdout}"))
}

fn output(root: &Path, args: &[&str], stdin: &str) -> String {
    use std::io::Write;
    let mut child = Command::new(env!("CARGO_BIN_EXE_kassiber"))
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
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the binary runs");
    let mut input = child.stdin.take().unwrap();
    input.write_all(stdin.as_bytes()).unwrap();
    drop(input);
    let output = child.wait_with_output().unwrap();
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn ok(root: &Path, args: &[&str]) -> Value {
    let value = run(root, args, None);
    assert_ne!(value["kind"], "error", "{args:?}: {value}");
    value["data"].clone()
}

fn book(root: &Path, shop: &Shop) {
    ok(root, &["init"]);
    ok(root, &["workspaces", "create", "Shop"]);
    ok(
        root,
        &[
            "profiles",
            "create",
            "--workspace",
            "Shop",
            "--fiat-currency",
            "EUR",
            "Book",
        ],
    );
    ok(
        root,
        &["context", "set", "--workspace", "Shop", "--profile", "Book"],
    );
    let saved = run(
        root,
        &[
            "backends",
            "create",
            "shop",
            "--kind",
            "btcpay",
            "--url",
            shop.server.base(),
            "--network",
            "regtest",
            "--token-stdin",
        ],
        Some(KEY),
    );
    assert_ne!(saved["kind"], "error", "{saved}");
    assert!(
        shop.hits.lock().unwrap().is_empty(),
        "configuring asks nothing"
    );
}

fn cashu(root: &Path) -> Value {
    let plan = ok(root, &["btcpay", "inspect", "--backend", "shop"]);
    assert!(!plan.to_string().contains("private-mint"), "{plan}");
    plan["payment_methods"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["payment_method_id"] == "BTC-CASHU")
        .unwrap_or_else(|| panic!("no Cashu in {plan}"))
        .clone()
}

/// Books the store's Cashu as a ledger and returns the wallet's label.
fn ledger(root: &Path) -> String {
    let applied = ok(
        root,
        &[
            "btcpay",
            "setup",
            "--backend",
            "shop",
            "--label",
            "Kiosk",
            "--route",
            // The plugin's own name for the method works too.
            "shop:CASHU=payment_ledger",
            "--no-sync",
        ],
    );
    let ledgers = applied["payment_ledgers"].as_array().unwrap();
    assert_eq!(ledgers.len(), 1, "{applied}");
    assert_eq!(
        ledgers[0]["config"]["payment_method_id"], "BTC-CASHU",
        "{applied}"
    );
    ledgers[0]["label"].as_str().unwrap().to_owned()
}

fn create_phoenix(root: &Path) {
    ok(
        root,
        &[
            "wallets", "create", "--label", "Phoenix", "--kind", "phoenix",
        ],
    );
}

/// Links the store's Lightning to the tracked wallet `Phoenix`.
fn link_lightning(root: &Path) {
    create_phoenix(root);
    ok(
        root,
        &[
            "wallets",
            "attach-btcpay",
            "--backend",
            "shop",
            "--store-id",
            "shop",
            "--payment-method-id",
            "BTC-LN",
            "--wallet",
            "Phoenix",
        ],
    );
}

#[test]
fn ecash_the_store_keeps_books_as_bitcoin_with_its_items() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let shop = Shop::start(true, Some("TrustedMintsOnly"));
    book(root, &shop);
    let method = cashu(root);
    assert_eq!(method["label"], "Cashu ecash", "{method}");
    assert_eq!(method["cashu_mode"], "held", "{method}");
    assert_eq!(
        method["recommendation"]["action"], "payment_ledger",
        "{method}"
    );

    let label = ledger(root);
    let synced = ok(root, &["wallets", "sync", "--wallet", &label]);
    assert_eq!(synced[0]["status"], "synced", "{synced}");
    assert_eq!(synced[0]["ledger"]["payments"], 3, "{synced}");

    let rows = ok(root, &["transactions", "list", "--wallet", &label]);
    let row = |id: &str| {
        rows.as_array()
            .unwrap()
            .iter()
            .find(|r| r["external_id"] == format!("btcpay:shop:invoice:{id}:payment:cashu-{id}"))
            .unwrap_or_else(|| panic!("no {id} in {rows}"))
    };
    let sale = row("numo-sale");
    assert_eq!(sale["asset"], "BTC", "{sale}");
    assert_eq!(sale["amount_msat"], 10_500_000, "{sale}");
    // The rate the customer paid at, over the tip as well.
    assert_eq!(sale["fiat_rate"], 95000.0, "{sale}");
    assert_eq!(sale["fiat_value"], 9.975, "{sale}");
    assert_eq!(sale["pricing_method"], "btcpay_payment_rate", "{sale}");
    for id in ["ordered", "keypad"] {
        assert_eq!(row(id)["fiat_value"], Value::Null, "{rows}");
    }

    let records = ok(root, &["btcpay", "provenance", "list"]).to_string();
    assert!(records.contains("Melange - Large, Strudel"), "{records}");
    let shown = daemon(root, "ui.transactions.list", json!({}));
    for tx in shown["data"]["txs"].as_array().unwrap() {
        assert_eq!(tx["paymentMethod"], "Ecash", "{shown}");
    }
    // A second sync finds the same payment.
    let again = ok(root, &["wallets", "sync", "--wallet", &label]);
    assert_eq!(again[0]["imported"], 0, "{again}");
}

#[test]
fn ecash_paid_on_to_lightning_is_not_offered_twice() {
    for mode in [
        Some("AutoConvert"),
        Some("HoldWhenTrusted"),
        Some("NewMode"),
        None,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let shop = Shop::start(true, mode);
        book(root, &shop);
        // Nothing in the book receives the Lightning: the ledger is the only record.
        let method = cashu(root);
        assert_eq!(
            method["recommendation"]["action"], "payment_ledger",
            "{mode:?} {method}"
        );

        // A Lightning wallet that may be the store's: provenance by default,
        // the ledger by choice.
        ok(
            root,
            &["wallets", "create", "--label", "Own", "--kind", "phoenix"],
        );
        let method = cashu(root);
        assert_eq!(
            method["recommendation"]["action"], "provenance_only",
            "{mode:?} {method}"
        );
        assert_eq!(
            method["recommendation"]["reason"],
            "cashu_settles_in_lightning"
        );
        assert_eq!(
            method["actions"]["payment_ledger"]["available"], true,
            "{method}"
        );

        // The store's own Lightning wallet: no ledger at all.
        link_lightning(root);
        let method = cashu(root);
        assert_eq!(
            method["recommendation"]["action"], "provenance_only",
            "{mode:?} {method}"
        );
        assert_eq!(
            method["actions"]["payment_ledger"],
            json!({
                "available": false, "reason": "cashu_lightning_tracked",
                "reason_text": method["recommendation"]["reason_text"],
            }),
            "{method}"
        );
    }
}

fn state_held_since(root: &Path, label: &str, date: &str) {
    let config = json!({"cashu_held_since": date}).to_string();
    ok(
        root,
        &["wallets", "update", "--wallet", label, "--config", &config],
    );
}

#[test]
fn sales_from_before_the_store_kept_its_ecash_are_held_back() {
    // Linked to the store or not, the Lightning wallet may hold old sales.
    for linked in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let shop = Shop::start(true, Some("TrustedMintsOnly"));
        book(root, &shop);
        if linked {
            link_lightning(root);
        } else {
            create_phoenix(root);
        }
        let method = cashu(root);
        assert_eq!(method["recommendation"]["action"], "payment_ledger");
        assert_eq!(
            method["recommendation"]["reason"], "cashu_payment_ledger_from_now",
            "{method}"
        );
        let label = ledger(root);
        for _ in 0..2 {
            let synced = ok(root, &["wallets", "sync", "--wallet", &label]);
            let counts = &synced[0]["ledger"];
            assert_eq!(synced[0]["imported"], 0, "{synced}");
            assert_eq!(counts["held_before_cashu_date"], 3, "{synced}");
            assert!(counts["cashu_held_since"].is_string(), "{synced}");
        }
        // The user knows the store never converted these.
        state_held_since(root, &label, "2025-01-16");
        let synced = ok(root, &["wallets", "sync", "--wallet", &label]);
        assert_eq!(synced[0]["imported"], 3, "{synced}");
        assert_eq!(synced[0]["ledger"]["held_before_cashu_date"], 0);
    }
}

#[test]
fn a_mode_changed_after_setup_stops_the_ledger() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let shop = Shop::start(true, Some("TrustedMintsOnly"));
    book(root, &shop);
    let label = ledger(root);
    let before = shop.mode_reads();
    let sync = || run(root, &["wallets", "sync", "--wallet", &label], None).to_string();
    let synced = ok(root, &["wallets", "sync", "--wallet", &label]);
    assert_eq!(synced[0]["imported"], 3, "{synced}");
    assert_eq!(
        shop.mode_reads(),
        before,
        "no tracked Lightning, nothing to ask"
    );

    // The linked wallet may already hold the sales booked here.
    link_lightning(root);
    let refused = sync();
    assert!(refused.contains("cashu_history_unproven"), "{refused}");
    assert_eq!(shop.mode_reads(), before + 1);
    state_held_since(root, &label, "2025-01-16");
    let synced = ok(root, &["wallets", "sync", "--wallet", &label]);
    assert_eq!(synced[0]["status"], "synced", "{synced}");

    // A sale from after the store starts converting is held back, and stays
    // so once it keeps its ecash again; what was booked before stays.
    shop.extra.store(true, Ordering::Relaxed);
    for mode in ["AutoConvert", "TrustedMintsOnly", "TrustedMintsOnly"] {
        *shop.mode.lock().unwrap() = Some(mode);
        let synced = ok(root, &["wallets", "sync", "--wallet", &label]);
        assert_eq!(synced[0]["imported"], 0, "{mode} {synced}");
        assert_eq!(
            synced[0]["ledger"]["held_before_cashu_date"], 1,
            "{mode} {synced}"
        );
    }
    let rows = ok(root, &["transactions", "list", "--wallet", &label]);
    assert_eq!(rows.as_array().unwrap().len(), 3, "{rows}");
}

#[test]
fn a_store_without_cashu_is_never_asked_about_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let shop = Shop::start(false, Some("AutoConvert"));
    book(root, &shop);
    ok(root, &["btcpay", "inspect", "--backend", "shop"]);
    assert_eq!(shop.mode_reads(), 0);
}

#[test]
fn an_import_never_brings_a_spendable_token_into_the_book() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let shop = Shop::start(false, None);
    book(root, &shop);
    let token = format!("cashuB{}", "oGFteBhodHRwczovL21pbnQ".repeat(8));
    let file = root.join("activity.csv");
    std::fs::write(
        &file,
        format!(
            "date,direction,asset,amount,fee,txid,description,reference\n\
             2026-12-01T10:00:00Z,outbound,BTC,0.0001,0,w-1,Paid out {token},{token}\n"
        ),
    )
    .unwrap();
    ok(
        root,
        &["wallets", "create", "--label", "Phone", "--kind", "custom"],
    );
    let path = file.to_str().unwrap();
    let import = ["wallets", "import-csv", "--wallet", "Phone", "--file", path];
    let imported = ok(root, &import);
    assert_eq!(imported["imported"], 1, "{imported}");
    assert!(!imported.to_string().contains(&token), "{imported}");
    let listed = ok(root, &["transactions", "list"]);
    let description = listed[0]["description"].as_str().unwrap();
    assert!(
        description.starts_with("Paid out ecash-token-removed:"),
        "{listed}"
    );
    // The same file again finds its row, and no file of the book holds the token.
    assert_eq!(ok(root, &import)["imported"], 0);
    let mut folders = vec![root.join("data")];
    let mut files = 0;
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                files += 1;
                let bytes = std::fs::read(&path).unwrap();
                let held = bytes.windows(token.len()).any(|w| w == token.as_bytes());
                assert!(!held, "{}", path.display());
            }
        }
    }
    assert!(files > 0);
}

#[test]
fn a_ledger_the_store_never_kept_ecash_for_stops_beside_its_lightning() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let shop = Shop::start(true, Some("AutoConvert"));
    book(root, &shop);
    let label = ledger(root);
    link_lightning(root);
    let refused = run(root, &["wallets", "sync", "--wallet", &label], None).to_string();
    assert!(
        refused.contains("may pay its Cashu payments on to 'Phoenix'"),
        "{refused}"
    );
    let rows = ok(root, &["transactions", "list"]);
    assert_eq!(rows, json!([]), "{rows}");
    // It does not block the rest of the recommended setup.
    let method = cashu(root);
    assert_eq!(method["recommendation"]["action"], "skip", "{method}");
    assert_eq!(
        method["recommendation"]["reason"],
        "cashu_lightning_tracked"
    );
    let recommended = [
        "btcpay",
        "setup",
        "--backend",
        "shop",
        "--label",
        "Kiosk",
        "--recommended",
        "--no-sync",
    ];
    ok(root, &recommended);
}
