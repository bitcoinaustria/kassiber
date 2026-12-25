//! The coins of a BTCPay store's on-chain wallet
//! (docs/reference/backends.md#coins-of-a-btcpay-wallet): every sync brings
//! them with the key that reads the wallet's history, a failed list never
//! fails the sync, and nothing the server lists becomes ownership evidence.
//! Through the binary against a loopback BTCPay on a disposable data root.

use kassiber_net::test_support::HandledProvider;
use kassiber_store::rusqlite::Connection;
use serde_json::{json, Value};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

const KEY: &str = "synthetic-btcpay-key";
const PAID: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";
const OPEN: &str = "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2";
const COINS: &str = "/api/v1/stores/shop/payment-methods/BTC-CHAIN/wallet/utxos";

fn coins() -> Value {
    json!([
        {"outpoint": format!("{OPEN}-1"), "amount": "0.00020000", "timestamp": 1737000900,
         "confirmations": 0, "keyPath": "1/4", "address": "bcrt1qchange", "comment": "secret note"},
        {"outpoint": format!("{PAID}-0"), "amount": "0.001", "timestamp": 1737000000,
         "confirmations": 6, "keyPath": "0/7", "address": "bcrt1qreceive"},
    ])
}

struct Shop {
    root: tempfile::TempDir,
    server: HandledProvider,
    hits: Arc<Mutex<Vec<String>>>,
    /// What the coin list answers.
    list: Arc<Mutex<(u16, Value)>>,
}

impl Shop {
    fn start() -> Self {
        let hits = Arc::new(Mutex::new(Vec::new()));
        let list = Arc::new(Mutex::new((200, coins())));
        let (seen, answer) = (hits.clone(), list.clone());
        let server = HandledProvider::start(move |request| {
            let target = request.target.as_str();
            seen.lock().unwrap().push(target.to_owned());
            let (status, body) = match target {
                COINS => answer.lock().unwrap().clone(),
                path if path.contains("/BTC-CHAIN/wallet/transactions?") => (
                    200,
                    json!([{"transactionHash": PAID, "amount": "0.001", "timestamp": 1737000000,
                            "confirmations": 6, "status": "Confirmed"}]),
                ),
                _ => (200, json!([])),
            };
            (status, body.to_string())
        })
        .unwrap();
        let shop = Self {
            root: tempfile::tempdir().unwrap(),
            server,
            hits,
            list,
        };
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
            shop.ok(args);
        }
        let url = shop.server.base().to_owned();
        shop.run(
            &[
                "backends",
                "create",
                "shop",
                "--kind",
                "btcpay",
                "--url",
                &url,
                "--network",
                "regtest",
                "--token-stdin",
            ],
            Some(KEY),
        );
        shop.ok(&["wallets", "create", "--label", "Till", "--kind", "custom"]);
        shop
    }

    fn command(&self, args: &[&str]) -> Command {
        let root = self.root.path();
        let mut command = Command::new(env!("CARGO_BIN_EXE_kassiber"));
        command
            .arg("--data-root")
            .arg(root.join("data"))
            .arg("--machine")
            .args(args)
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
            .stderr(Stdio::piped());
        command
    }

    fn run(&self, args: &[&str], stdin: Option<&str>) -> Value {
        use std::io::Write;
        let mut child = self.command(args).spawn().unwrap();
        let mut input = child.stdin.take().unwrap();
        if let Some(text) = stdin {
            input.write_all(text.as_bytes()).unwrap();
        }
        drop(input);
        let output = child.wait_with_output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {stdout}{stderr}");
        serde_json::from_str::<Value>(&stdout).unwrap()["data"].clone()
    }

    fn ok(&self, args: &[&str]) -> Value {
        self.run(args, None)
    }

    fn sync(&self) -> Value {
        let done = self.ok(&[
            "wallets",
            "sync-btcpay",
            "--wallet",
            "Till",
            "--backend",
            "shop",
            "--store-id",
            "shop",
        ]);
        let result = if done.is_array() { &done[0] } else { &done };
        assert_eq!(result["fetched"], 1, "{done}");
        result["coins"].clone()
    }

    /// `ui.wallets.utxos`, as the desktop's Coins tab reads it.
    fn inventory(&self) -> Value {
        use std::io::Write;
        let mut child = self.command(&["daemon"]).spawn().unwrap();
        let request =
            json!({"request_id": "coins", "kind": "ui.wallets.utxos", "args": {"wallet": "Till"}});
        writeln!(child.stdin.take().unwrap(), "{request}").unwrap();
        let output = child.wait_with_output().unwrap();
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find(|answer| answer["request_id"] == "coins")
            .expect("an answer")["data"]
            .clone()
    }

    fn asked(&self) -> usize {
        self.hits
            .lock()
            .unwrap()
            .iter()
            .filter(|h| *h == COINS)
            .count()
    }

    fn book(&self) -> Connection {
        Connection::open(self.root.path().join("data/kassiber.sqlite3")).unwrap()
    }

    fn count(&self, sql: &str) -> i64 {
        self.book().query_row(sql, [], |r| r.get(0)).unwrap()
    }
}

#[test]
fn a_sync_brings_the_stores_coins_for_display_only() {
    let shop = Shop::start();
    assert_eq!(shop.sync(), json!({"status": "synced", "count": 2}));
    let before = shop.asked();
    let inventory = shop.inventory();
    assert_eq!(shop.asked(), before, "showing coins asks nothing");
    assert_eq!(inventory["support"]["supported"], true, "{inventory}");
    assert_eq!(inventory["freshness"]["status"], "current");
    assert_eq!(inventory["freshness"]["active_count"], 2);
    assert_eq!(inventory["totals"][0]["amount_sat"], 120_000);
    let rows = inventory["utxos"].as_array().unwrap();
    // Settled coins first; the wallet's own transaction is linked.
    assert_eq!(rows[0]["outpoint"], format!("{PAID}:0"));
    assert_eq!(rows[0]["amount_msat"], 100_000_000);
    assert_eq!(rows[0]["branch_label"], "receive");
    assert_eq!(rows[0]["address_index"], 7);
    assert_ne!(rows[0]["transaction_id"], "");
    assert_eq!(rows[1]["confirmation_status"], "mempool");
    assert_eq!(rows[1]["branch_label"], "change");
    assert!(!inventory.to_string().contains("secret note"));
    // The journals read ownership from `wallet_utxos`.
    assert_eq!(shop.count("SELECT count(*) FROM wallet_utxos"), 0);
}

#[test]
fn a_failed_list_keeps_the_last_coins_and_the_sync() {
    let shop = Shop::start();
    let set = |status: u16, body: Value| *shop.list.lock().unwrap() = (status, body);

    set(
        403,
        json!({"code": "missing-permission", "missingPermission": "btcpay.store.canviewwallet"}),
    );
    assert_eq!(
        shop.sync(),
        json!({"status": "unavailable", "reason": "permission"})
    );
    let never = shop.inventory();
    assert_eq!(never["freshness"]["failure"], "permission", "{never}");
    assert_eq!(never["freshness"]["last_seen_at"], Value::Null);
    assert_eq!(never["utxos"], json!([]));

    set(200, coins());
    assert_eq!(shop.sync()["count"], 2);
    for (status, body, reason) in [
        (404, json!({}), "not_served"),
        (500, json!({"message": "worker died"}), "unreachable"),
        // One coin without a usable amount refuses the whole list.
        (
            200,
            json!([{"outpoint": format!("{PAID}-0"), "amount": "0.0000000000001"}]),
            "unreadable",
        ),
    ] {
        set(status, body);
        assert_eq!(shop.sync()["reason"], reason);
        let kept = shop.inventory();
        assert_eq!(kept["utxos"].as_array().unwrap().len(), 2, "{kept}");
        assert_eq!(kept["freshness"]["stale"], true);
        assert_eq!(kept["freshness"]["failure"], reason);
    }

    // The next good list replaces the old one, an empty one too.
    set(200, json!([]));
    assert_eq!(shop.sync()["count"], 0);
    let empty = shop.inventory();
    assert_eq!(empty["freshness"]["status"], "current", "{empty}");
    assert_eq!(empty["utxos"], json!([]));
}

#[test]
fn a_changed_source_drops_the_coins() {
    let shop = Shop::start();
    shop.sync();
    assert_eq!(shop.count("SELECT count(*) FROM btcpay_coins"), 2);
    shop.ok(&["backends", "update", "shop", "--notes", "moved"]);
    assert_eq!(shop.count("SELECT count(*) FROM btcpay_coins"), 0);
    let inventory = shop.inventory();
    assert_eq!(inventory["freshness"]["status"], "never_refreshed");
    assert_eq!(inventory["support"]["supported"], true);

    shop.sync();
    shop.ok(&["wallets", "delete", "--wallet", "Till", "--cascade"]);
    assert_eq!(shop.count("SELECT count(*) FROM btcpay_coins"), 0);
    assert_eq!(shop.count("SELECT count(*) FROM btcpay_coin_reads"), 0);
}
