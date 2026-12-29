//! Source coverage kinds and the exchange attach path through the real
//! daemon (docs/reference/desktop.md#sources-live-sync-and-file-snapshots).

#![cfg(feature = "test-harness")]

mod support;

use kassiber_envelope::get;
use kassiber_net::test_support::{FakeService, Reply};
use kassiber_pyjson::Value;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use support::{kind_of, path, text, Desk};

fn data(record: &Value) -> &Value {
    assert_ne!(kind_of(record), "error", "{record:?}");
    get(record, "data").expect("data")
}

fn source<'a>(report: &'a Value, wallet: &str) -> &'a Value {
    let Some(Value::List(sources)) = get(report, "sources") else {
        panic!("sources: {report:?}")
    };
    sources
        .iter()
        .find(|source| path(source, &["wallet_id"]).and_then(text) == Some(wallet))
        .unwrap_or_else(|| panic!("{wallet} in {report:?}"))
}

#[test]
fn an_attestation_clears_the_warning_and_nothing_else() {
    let desk = Desk::new("desktop_sources_unrecorded");
    // A CSV run covered the exchange wallet through 30 June 2024; the user
    // states it was closed on that day, which closes the gap after it. The
    // rows that file held are in the book, created by that run: its range
    // rests on them.
    desk.change(
        "INSERT INTO import_batches(id,workspace_id,profile_id,wallet_id,source_format,imported_at,rows_inserted,first_row_at,last_row_at,rows_read)
         VALUES('csv-run','w','p','exchange','csv','2024-07-01T00:00:00Z',1,'2024-01-01T00:00:00Z','2024-06-30T12:00:00Z',2);
         INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,direction,asset,amount,fee,created_at)
         VALUES('csv-first','w','p','exchange','csv-first','csv-first','2024-01-01T00:00:00Z','inbound','BTC',100000000,0,'2024-07-01T00:00:00Z'),
               ('csv-last','w','p','exchange','csv-last','csv-last','2024-06-30T12:00:00Z','inbound','BTC',100000000,0,'2024-07-01T00:00:00Z');
         INSERT INTO import_batch_transactions(batch_id,transaction_id) VALUES('csv-run','csv-first'),('csv-run','csv-last');",
    );
    let before = desk.connection().query_row(
        "SELECT COUNT(*), (SELECT last_processed_input_version FROM profiles WHERE id='p') FROM transactions",
        [],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?)),
    );
    let set = desk.ask(
        "ui.sources.attest_coverage",
        r#"{"wallet": "Exchange", "kind": "closed_on", "date": "2024-06-30", "note": "account closed"}"#,
    );
    let result = data(&set);
    assert_eq!(
        path(result, &["source", "freshness_state"]).and_then(text),
        Some("current")
    );
    assert_eq!(
        path(result, &["source", "attestation", "kind"]).and_then(text),
        Some("closed_on")
    );
    let after = desk.connection().query_row(
        "SELECT COUNT(*), (SELECT last_processed_input_version FROM profiles WHERE id='p') FROM transactions",
        [],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?)),
    );
    assert_eq!(before.unwrap(), after.unwrap());

    let future = desk.ask(
        "ui.sources.attest_coverage",
        r#"{"wallet": "Exchange", "kind": "closed_on", "date": "9999-01-01"}"#,
    );
    assert_eq!(kind_of(&future), "error");
    let both = desk.ask(
        "ui.sources.attest_coverage",
        r#"{"wallet": "Exchange", "kind": "closed_on", "date": "2024-06-30", "clear": true}"#,
    );
    assert_eq!(kind_of(&both), "error");
    let cleared = desk.ask(
        "ui.sources.attest_coverage",
        r#"{"wallet": "Exchange", "clear": true}"#,
    );
    assert_eq!(
        path(data(&cleared), &["source", "attestation"]),
        Some(&Value::Null)
    );
}

#[test]
fn the_overview_status_follows_coverage() {
    let desk = Desk::new("desktop_sources_unrecorded");
    desk.change(
        "UPDATE wallets SET config_json='{\"network\":\"regtest\",\"addresses\":[\"x\"],\"last_synced_at\":\"2099-01-01T00:00:00Z\"}' WHERE id='cold';",
    );
    let overview = desk.ask("ui.overview.snapshot", "{}");
    let Some(Value::List(connections)) = get(data(&overview), "connections") else {
        panic!()
    };
    let status = |id: &str| {
        let connection = connections
            .iter()
            .find(|c| path(c, &["id"]).and_then(text) == Some(id))
            .unwrap();
        (
            path(connection, &["status"])
                .and_then(text)
                .unwrap()
                .to_owned(),
            path(connection, &["coverage", "freshness_state"])
                .and_then(text)
                .unwrap()
                .to_owned(),
        )
    };
    assert_eq!(status("cold"), ("synced".into(), "current".into()));
    // A file-style exchange wallet with rows that end long ago is behind,
    // not "synced" just because it holds transactions.
    let (exchange_status, exchange_state) = status("exchange");
    assert_ne!(exchange_status, "synced", "{exchange_state}");
}

#[test]
fn an_exchange_key_attaches_to_the_csv_wallet_of_the_same_exchange() {
    let desk = Desk::new("desktop_sources_unrecorded");
    // The wallet holds a CSV import run, as a desktop file import leaves it.
    desk.change(
        "INSERT INTO import_batches(id,workspace_id,profile_id,wallet_id,source_format,source_filename,imported_at,rows_inserted,first_row_at,last_row_at,rows_read)
         VALUES('csv-run','w','p','exchange','generic_ledger','kraken.csv','2025-03-01T00:00:00Z',1,'2024-01-01T00:00:00Z','2024-12-31T00:00:00Z',1);",
    );
    let conflict = desk.ask(
        "ui.connections.exchange.create",
        r#"{"exchange": "kraken", "label": "Exchange", "api_key": "synthetic-key", "api_secret": "c3ludGhldGlj"}"#,
    );
    assert_eq!(kind_of(&conflict), "error");
    assert_eq!(
        path(&conflict, &["error", "details", "attachable_wallet_id"]).and_then(text),
        Some("exchange")
    );
    // Another exchange's wallet cannot take the key.
    let wrong = desk.ask(
        "ui.connections.exchange.create",
        r#"{"exchange": "bitstamp", "wallet": "exchange", "api_key": "synthetic-key", "api_secret": "c3ludGhldGlj"}"#,
    );
    assert_eq!(
        path(&wrong, &["error", "code"]).and_then(text),
        Some("validation")
    );
    let attached = desk.ask(
        "ui.connections.exchange.create",
        r#"{"exchange": "kraken", "wallet": "exchange", "api_key": "synthetic-key", "api_secret": "c3ludGhldGlj"}"#,
    );
    let result = data(&attached);
    assert_eq!(get(result, "attached"), Some(&Value::Bool(true)));
    assert_eq!(
        path(result, &["wallet", "id"]).and_then(text),
        Some("exchange")
    );
    let backend: String = desk
        .connection()
        .query_row(
            "SELECT json_extract(config_json,'$.backend') FROM wallets WHERE id='exchange'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(backend, "kraken");
    let again = desk.ask(
        "ui.connections.exchange.create",
        r#"{"exchange": "kraken", "wallet": "exchange", "api_key": "synthetic-key", "api_secret": "c3ludGhldGlj"}"#,
    );
    assert_eq!(
        path(&again, &["error", "code"]).and_then(text),
        Some("conflict")
    );
    // No sync has run: the persisted status says so, after a fresh daemon.
    let status = desk.ask(
        "ui.connections.exchange.status",
        r#"{"wallet": "exchange"}"#,
    );
    let Some(Value::List(rows)) = get(data(&status), "connections") else {
        panic!()
    };
    assert_eq!(get(&rows[0], "last_sync"), Some(&Value::Null));
    let coverage = desk.ask("ui.sources.coverage", r#"{"wallet": "exchange"}"#);
    assert_eq!(
        path(source(data(&coverage), "exchange"), &["source_mode"]).and_then(text),
        Some("hybrid")
    );
}

#[test]
fn binance_never_offers_or_attaches_an_api_key_to_a_full_history_export() {
    let desk = Desk::new("desktop_sources_unrecorded");
    let args = json!({"exchange":"binance","api_key":"test-key","api_secret":"test-secret"});
    let mut by_label = args.clone();
    by_label["label"] = json!("Exchange");
    let mut by_wallet = args;
    by_wallet["wallet"] = json!("exchange");
    // Both an empty wallet reserved for a complete export and an older
    // wallet retaining only the export's rows are incompatible.
    desk.change(r#"UPDATE wallets SET kind='binance', config_json='{"source_format":"binance_history_csv"}' WHERE id='exchange'"#);
    for saved in [false, true] {
        if saved {
            desk.change(
                "UPDATE wallets SET config_json='{}' WHERE id='exchange';
                 INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,direction,asset,amount,fee,created_at)
                 VALUES('history-row','w','p','exchange','binance:csv:old','old','2024-01-01T00:00:00Z','inbound','BTC',100000000,0,'2024-01-01T00:00:00Z');"
            );
        }
        for request in [&by_label, &by_wallet] {
            let reply = desk.ask("ui.connections.exchange.create", &request.to_string());
            assert_eq!(
                path(&reply, &["error", "details", "reason"]).and_then(text),
                Some("exchange_export_conflict")
            );
            assert!(path(&reply, &["error", "details", "attachable_wallet_id"]).is_none());
            assert_eq!(
                desk.connection()
                    .query_row(
                        "SELECT count(*) FROM backends WHERE kind='binance'",
                        [],
                        |r| r.get::<_, i64>(0)
                    )
                    .unwrap(),
                0
            );
        }
    }
    // The supplemental export has different coverage and may still sync.
    desk.change(r#"UPDATE wallets SET config_json='{"source_format":"binance_supplemental_csv"}' WHERE id='exchange';
                   DELETE FROM transactions WHERE id='history-row'"#);
    let created = desk.ask("ui.connections.exchange.create", &by_wallet.to_string());
    assert_eq!(get(data(&created), "attached"), Some(&Value::Bool(true)));
}

fn exchange_desk() -> Desk {
    let desk = Desk::new("desktop_sources_unrecorded");
    desk.change(
        "INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at)
                 VALUES('treasury','w','p','treasury','Treasury','asset','BTC','2025')",
    );
    desk
}

const PREVIOUS_SYNC: &str = "2024-01-01T00:00:00Z";

fn seed_success(desk: &Desk, wallet: &str) {
    assert_eq!(
        desk.connection()
            .execute(
                "UPDATE wallets SET config_json=json_set(config_json,
             '$.exchange_sync', json_object('status','ok','at',?1),
             '$.last_synced_at', ?1) WHERE id=?2",
                [PREVIOUS_SYNC, wallet],
            )
            .unwrap(),
        1
    );
}

fn sync_config(desk: &Desk, wallet: &str) -> serde_json::Value {
    let config: String = desk
        .connection()
        .query_row(
            "SELECT config_json FROM wallets WHERE id=?",
            [wallet],
            |r| r.get(0),
        )
        .unwrap();
    serde_json::from_str(&config).unwrap()
}

/// Hold an actual signed response until a local request has been served.
/// A synchronous service loop cannot reach the local request in time.
#[test]
fn exchange_reads_leave_the_daemon_responsive_and_recheck_the_saved_source() {
    use std::{sync::mpsc, time::Duration};

    let mut desk = exchange_desk();
    desk.env.remove("KASSIBER_NO_EGRESS");
    let (arrived, started) = mpsc::channel();
    let (release, received) = mpsc::channel();
    let received = std::sync::Mutex::new(received);
    let server = FakeService::start(move |request| match request.target.as_str() {
        "/0/private/TradesHistory" => Reply::json(200, r#"{"error":[],"result":{"trades":{},"count":0}}"#),
        "/0/private/Ledgers" => {
            arrived.send(()).unwrap();
            if received.lock().unwrap().recv_timeout(Duration::from_secs(8)).is_err() {
                return Reply::json(400, "{}");
            }
            Reply::json(200, r#"{"error":[],"result":{"ledger":{"r1":{"type":"earn","subtype":"reward","asset":"XBT","amount":"0.001","time":1700000000,"fee":"0"}},"count":null}}"#)
        }
        _ => Reply::json(404, "{}"),
    }).unwrap();
    let mut daemon = support::Daemon::spawn(&desk, &[]);
    let writer = desk.connection();
    let key = kraken_key(&server).to_string();
    let created = daemon.step("save", "ui.connections.exchange.create", Some(&key));
    let wallet = path(data(&created), &["wallet", "id"])
        .and_then(text)
        .unwrap();
    seed_success(&desk, wallet);
    let args = json!({"wallet":wallet}).to_string();
    for (id, kind, query) in [
        ("probe", "ui.connections.exchange.test", &key),
        ("preview", "ui.connections.exchange.preview", &key),
        ("sync", "ui.connections.exchange.sync", &args),
    ] {
        daemon.request(kind, id, Some(query));
        started.recv_timeout(Duration::from_secs(10)).unwrap();
        let reply = daemon.step("status", "ui.connections.exchange.status", Some(&args));
        let rows = support::list(data(&reply), &["connections"]);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            get(&rows[0], "syncing"),
            (id == "sync").then_some(&Value::Bool(true))
        );
        assert!(
            !daemon.rows.iter().any(|r| {
                let v = kassiber_pytext::loads(r).unwrap();
                path(&v, &["request_id"]).and_then(text) == Some(id)
            }),
            "local requests queued behind the {id} network read"
        );
        if id == "sync" {
            // Another writer replaced the key after this request started.
            assert_eq!(
                writer
                    .execute(
                        "UPDATE backends SET token='replacement-key' WHERE kind='kraken'",
                        []
                    )
                    .unwrap(),
                1
            );
        }
        release.send(()).unwrap();
        let answer = kassiber_pytext::loads(&daemon.terminal(id)).unwrap();
        if id == "sync" {
            assert_eq!(
                path(&answer, &["error", "code"]).and_then(text),
                Some("exchange_source_changed")
            );
            let config = sync_config(&desk, wallet);
            assert_eq!(
                config["exchange_sync"],
                json!({"status":"ok","at":PREVIOUS_SYNC})
            );
            assert_eq!(config["last_synced_at"], PREVIOUS_SYNC);
        } else {
            data(&answer);
        }
    }
    assert_eq!(
        desk.connection()
            .query_row(
                "SELECT count(*) FROM transactions WHERE wallet_id=?",
                [wallet],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    daemon.step("stop", "daemon.shutdown", None);
    daemon.exit_cleanly();
}

/// Both file imports complete while the same wallet's signed read is
/// outstanding. The final publication must see the rows they committed.
#[test]
fn a_csv_can_finish_during_an_exchange_sync() {
    use std::{sync::mpsc, time::Duration};

    let mut desk = Desk::with_seed(
        "desktop_sources_unrecorded",
        Some(
            "INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','2025');
         INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,created_at)
         VALUES('p','w','Book','EUR','at','2025');
         INSERT INTO settings(key,value) VALUES('context_workspace','w'),('context_profile','p');
         INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at)
         VALUES('treasury','w','p','treasury','Treasury','asset','BTC','2025');",
        ),
    );
    desk.env.remove("KASSIBER_NO_EGRESS");
    let (arrived, started) = mpsc::channel();
    let (release, received) = mpsc::channel();
    let received = std::sync::Mutex::new(received);
    let server = FakeService::start(move |request| match request.target.as_str() {
        "/api/v2/user_transactions/" => {
            let history = [2, 3, 4].map(|id| {
                json!({"id":id,"type":"2",
                "datetime":format!("2024-01-{id:02} 10:00:00"),"btc":"0.02","eur":"-600.00",
                "btc_eur":"30000.00","fee":"0.00","order_id":8999+id})
            });
            Reply::json(200, &json!(history).to_string())
        }
        "/api/v2/account_balances/btc/" => {
            arrived.send(()).unwrap();
            if received
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(15))
                .is_err()
            {
                return Reply::json(400, "{}");
            }
            Reply::json(
                200,
                r#"{"currency":"btc","total":"0.06","available":"0.06","reserved":"0"}"#,
            )
        }
        _ => Reply::json(404, "{}"),
    })
    .unwrap();
    let mut daemon = support::Daemon::spawn(&desk, &[]);
    let key = json!({"exchange":"bitstamp","api_key":"test-key","api_secret":"test-secret","url":server.origin()});
    let saved = daemon.step(
        "save",
        "ui.connections.exchange.create",
        Some(&key.to_string()),
    );
    let wallet = path(data(&saved), &["wallet", "id"])
        .and_then(text)
        .unwrap();
    daemon.request(
        "ui.connections.exchange.sync",
        "api",
        Some(&json!({"wallet":wallet}).to_string()),
    );
    started.recv_timeout(Duration::from_secs(10)).unwrap();

    let content = "ID,Account,Type,Subtype,Datetime,Amount,Amount currency,Value,Value currency,Rate,Rate currency,Fee,Fee currency,Order ID\n2,Main Account,Market,Buy,2024-01-02T10:00:00Z,0.02000000,BTC,600.00,EUR,30000.00,EUR,0.00,EUR,9001\n";
    let file = desk.base_path().join("export.csv");
    std::fs::write(&file, content).unwrap();
    let args = json!({"source_file":file,"source_format":"bitstamp_csv","wallet":wallet});
    let added = daemon.step("csv", "ui.wallets.import_file", Some(&args.to_string()));
    assert_eq!(get(data(&added), "imported"), Some(&Value::from(1)));

    let extra = "3,Main Account,Market,Buy,2024-01-03T10:00:00Z,0.02,BTC,600.00,EUR,30000.00,EUR,0.00,EUR,9002\n";
    std::fs::write(&file, format!("{}\n{extra}", content.trim_end())).unwrap();
    let changed = daemon.step("newer", "ui.wallets.import_file", Some(&args.to_string()));
    assert_eq!(get(data(&changed), "imported"), Some(&Value::from(1)));
    assert_eq!(get(data(&changed), "skipped"), Some(&Value::from(1)));
    release.send(()).unwrap();
    let synced = kassiber_pytext::loads(&daemon.terminal("api")).unwrap();
    assert_eq!(get(data(&synced), "imported"), Some(&Value::from(1)));
    daemon.step("stop", "daemon.shutdown", None);
    daemon.exit_cleanly();
    let counts: (i64, i64) = desk
        .connection()
        .query_row(
            "SELECT count(*), count(DISTINCT external_id) FROM transactions WHERE wallet_id=?",
            [wallet],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(counts, (3, 3));
    assert_eq!(server.requests().len(), 2);
}

#[test]
fn locking_interrupts_an_in_flight_exchange_request_without_replaying_or_publishing_it() {
    use std::{sync::mpsc, time::Duration};
    let mut desk = exchange_desk();
    desk.env.remove("KASSIBER_NO_EGRESS");
    let (arrived, started) = mpsc::channel();
    let server = FakeService::start(move |_| {
        arrived.send(()).unwrap();
        // Send the JSON but hold the final chunk until the test releases
        // the fake. Only the daemon can interrupt this read in the meantime.
        Reply::json(200, r#"{"error":[],"result":{"trades":{},"count":0}}"#)
            .chunked(7)
            .held()
    })
    .unwrap();
    let mut daemon = support::Daemon::spawn(&desk, &[]);
    let saved = daemon.step(
        "save",
        "ui.connections.exchange.create",
        Some(&kraken_key(&server).to_string()),
    );
    let wallet = path(data(&saved), &["wallet", "id"])
        .and_then(text)
        .unwrap();
    let args = json!({"wallet":wallet}).to_string();
    daemon.request("ui.connections.exchange.sync", "active", Some(&args));
    started.recv_timeout(Duration::from_secs(10)).unwrap();
    let repeated = daemon.step("second", "ui.connections.exchange.sync", Some(&args));
    assert_eq!(
        path(&repeated, &["error", "code"]).and_then(text),
        Some("project_operation_in_progress")
    );
    let stop = daemon.step(
        "dismiss",
        "ui.connections.exchange.cancel",
        Some(r#"{"target_request_id":"active"}"#),
    );
    assert_eq!(
        get(data(&stop), "cancelled"),
        Some(&Value::Bool(false)),
        "closing setup cannot cancel a saved wallet's sync"
    );
    let (finished, answer) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        daemon.request("daemon.lock", "lock", None);
        let stopped = kassiber_pytext::loads(&daemon.terminal("active")).unwrap();
        let lock = kassiber_pytext::loads(&daemon.terminal("lock")).unwrap();
        let _ = finished.send((stopped, lock));
        daemon.step("stop", "daemon.shutdown", None);
        daemon.exit_cleanly();
    });
    let outcome = answer.recv_timeout(Duration::from_secs(8));
    let calls = server.requests().len();
    drop(server);
    reader.join().unwrap();
    let (stopped, lock) = outcome.expect("locking must not wait for an unresponsive provider");
    assert_eq!(get(data(&lock), "locked"), Some(&Value::Bool(true)));
    assert_eq!(
        path(&stopped, &["error", "code"]).and_then(text),
        Some("cancelled")
    );
    assert_eq!(calls, 1);
    let status = desk.ask("ui.connections.exchange.status", &args);
    assert_eq!(
        get(
            &support::list(data(&status), &["connections"])[0],
            "last_sync"
        ),
        Some(&Value::Null)
    );
}

#[test]
fn closing_setup_and_switching_offline_interrupt_the_active_socket_and_stop_paging() {
    use std::{sync::mpsc, time::Duration};
    for offline in [false, true] {
        let mut desk = exchange_desk();
        desk.env.remove("KASSIBER_NO_EGRESS");
        let (arrived, started) = mpsc::channel();
        let server = FakeService::start(move |_| {
            let _ = arrived.send(());
            Reply::json(200, r#"{"error":[],"result":{"trades":{},"count":0}}"#)
                .chunked(7)
                .held()
        })
        .unwrap();
        let mut daemon = support::Daemon::spawn(&desk, &[]);
        let key = kraken_key(&server).to_string();
        let mut saved_wallet = None;
        let (kind, args) = if offline {
            let saved = daemon.step("save", "ui.connections.exchange.create", Some(&key));
            let wallet = path(data(&saved), &["wallet", "id"])
                .and_then(text)
                .unwrap();
            seed_success(&desk, wallet);
            saved_wallet = Some(wallet.to_owned());
            (
                "ui.connections.exchange.sync",
                json!({"wallet":wallet}).to_string(),
            )
        } else {
            ("ui.connections.exchange.preview", key)
        };
        daemon.request(kind, "active", Some(&args));
        started.recv_timeout(Duration::from_secs(10)).unwrap();
        let (finished, answer) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            if offline {
                let switched =
                    daemon.step("off", "ui.network.offline.set", Some(r#"{"enabled":true}"#));
                assert_eq!(get(data(&switched), "offline"), Some(&Value::Bool(true)));
            } else {
                for (id, expected) in [("unrelated", false), ("active", true)] {
                    let stopped = daemon.step(
                        "stop-check",
                        "ui.connections.exchange.cancel",
                        Some(&json!({"target_request_id":id}).to_string()),
                    );
                    assert_eq!(
                        get(data(&stopped), "cancelled"),
                        Some(&Value::Bool(expected))
                    );
                }
            }
            let response = kassiber_pytext::loads(&daemon.terminal("active")).unwrap();
            let _ = finished.send(response);
            daemon.step("stop", "daemon.shutdown", None);
            daemon.exit_cleanly();
        });
        let result = answer.recv_timeout(Duration::from_secs(8));
        let requests = server.requests().len();
        drop(server);
        reader.join().unwrap();
        let response = result.expect("interruption must not wait for the provider");
        if let Some(wallet) = saved_wallet {
            let config = sync_config(&desk, &wallet);
            assert_eq!(config["exchange_sync"]["status"], "error");
            assert_eq!(config["exchange_sync"]["error"]["class"], "offline");
            assert_eq!(config["last_synced_at"], PREVIOUS_SYNC);
        }
        assert_eq!(
            path(&response, &["error", "code"]).and_then(text),
            Some(if offline {
                "network_egress_disabled"
            } else {
                "cancelled"
            })
        );
        assert_eq!(requests, 1);
    }
}

#[test]
fn switching_profiles_from_another_process_stops_setup_reads() {
    use std::{sync::mpsc, time::Duration};

    for kind in [
        "ui.connections.exchange.test",
        "ui.connections.exchange.preview",
        "ui.connections.coinos.test",
    ] {
        let mut desk = exchange_desk();
        desk.env.remove("KASSIBER_NO_EGRESS");
        desk.change(
            "INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,created_at)
                     VALUES('new-profile','w','Another','EUR','at','2025')",
        );
        let (arrived, started) = mpsc::channel();
        let server = FakeService::start(move |_| {
            let _ = arrived.send(());
            Reply::json(200, "{}").chunked(1).held()
        })
        .unwrap();
        let args = if kind == "ui.connections.coinos.test" {
            let payload = kassiber_chain::encode_base64(br#"{"id":"0wner-ro"}"#);
            let token = format!(
                "eyJhbGciOiJIUzI1NiJ9.{}.c2lnbmF0dXJl",
                payload.trim_end_matches('=')
            );
            json!({"token":token, "url":server.origin()})
        } else {
            kraken_key(&server)
        };
        let mut daemon = support::Daemon::spawn(&desk, &[]);
        let writer = desk.connection();
        daemon.request(kind, "active", Some(&args.to_string()));
        started.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(
            writer
                .execute(
                    "UPDATE settings SET value='new-profile' WHERE key='context_profile'",
                    []
                )
                .unwrap(),
            1
        );
        let (finished, answer) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            let response = kassiber_pytext::loads(&daemon.terminal("active")).unwrap();
            let _ = finished.send(response);
            daemon.step("stop", "daemon.shutdown", None);
            daemon.exit_cleanly();
        });
        let result = answer.recv_timeout(Duration::from_secs(8));
        let requests = server.requests().len();
        drop(server);
        reader.join().unwrap();
        let response = result.unwrap_or_else(|_| panic!("the old profile kept reading for {kind}"));
        assert_eq!(
            path(&response, &["error", "code"]).and_then(text),
            Some("exchange_source_changed"),
            "{kind}"
        );
        assert_eq!(requests, 1);
    }
}

/// A real JSON backoff must remain visible and cancellable. The wire may
/// describe the work but must not carry request or provider text.
#[test]
fn an_opted_in_preview_reports_its_wait_and_can_stop_before_the_retry() {
    let mut desk = exchange_desk();
    desk.env.remove("KASSIBER_NO_EGRESS");
    let ledger = AtomicUsize::new(0);
    let server = FakeService::start(move |request| match request.target.as_str() {
        "/0/private/TradesHistory" => {
            Reply::json(200, r#"{"error":[],"result":{"trades":{},"count":0}}"#)
        }
        "/0/private/Ledgers" if ledger.fetch_add(1, Ordering::SeqCst) == 0 => Reply::json(
            200,
            r#"{"error":["EAPI:Rate limit exceeded"],"result":null}"#,
        ),
        "/0/private/Ledgers" => {
            Reply::json(200, r#"{"error":[],"result":{"ledger":{},"count":0}}"#)
        }
        _ => Reply::json(404, "{}"),
    })
    .unwrap();
    let mut daemon = support::Daemon::spawn(&desk, &[]);
    let kind = "ui.connections.exchange.preview";
    daemon.send(
        &json!({"request_id":"progress-test","kind":kind,
        "report_progress":true,"args":kraken_key(&server)})
        .to_string(),
    );
    loop {
        let line = daemon.read();
        let event: serde_json::Value = serde_json::from_str(&line).unwrap();
        if event["request_id"] != "progress-test" {
            continue;
        }
        assert_eq!(event["kind"], format!("{kind}.progress"));
        let work = &event["data"];
        assert_eq!(work.as_object().unwrap().len(), 2);
        let requests = work["requests"].as_u64().unwrap();
        let wait = work["wait_seconds"].as_u64().unwrap();
        assert!((1..=2).contains(&requests));
        if wait > 0 {
            assert_eq!(requests, 2);
            assert!(wait <= 10);
            break;
        }
    }
    let stopped = daemon.step(
        "stop-check",
        "ui.connections.exchange.cancel",
        Some(r#"{"target_request_id":"progress-test"}"#),
    );
    assert_eq!(get(data(&stopped), "cancelled"), Some(&Value::Bool(true)));
    let result = kassiber_pytext::loads(&daemon.terminal("progress-test")).unwrap();
    assert_eq!(
        path(&result, &["error", "code"]).and_then(text),
        Some("cancelled")
    );
    assert_eq!(server.requests().len(), 2);
    daemon.step("stop", "daemon.shutdown", None);
    daemon.exit_cleanly();
}

fn changed_rows_digest(reply: &Value) -> &str {
    assert_eq!(
        path(reply, &["error", "code"]).and_then(text),
        Some("import_changed_rows"),
        "{reply:?}"
    );
    path(reply, &["error", "details", "changed_rows_digest"])
        .and_then(text)
        .expect("answer must refer to the displayed differences")
}

fn assert_changed_amount(reply: &Value, before: &str, after: &str) {
    let rows = support::list(reply, &["error", "details", "rows"]);
    assert_eq!(rows.len(), 1);
    let example = &rows[0];
    assert_eq!(get(example, "asset").and_then(text), Some("BTC"));
    assert_eq!(get(example, "stored_amount").and_then(text), Some(before));
    assert_eq!(get(example, "file_amount").and_then(text), Some(after));
    assert!(get(example, "occurred_at")
        .and_then(text)
        .is_some_and(|date| date.starts_with("20")));
}

#[test]
fn the_answer_to_a_file_conflict_covers_only_the_rows_in_that_question() {
    let desk = exchange_desk();
    desk.change(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
        VALUES('input','w','p','Input','custom','{}','2025')",
    );
    let file = desk.base_path().join("export.csv");
    let base = json!({"source_file":file,"source_format":"csv","wallet":"input","amount_includes_fee":false});
    let submit = |rows: &str, answer: Option<(&str, &str)>| {
        std::fs::write(&file, format!("date,txid,direction,asset,amount\n{rows}")).unwrap();
        let mut args = base.clone();
        if let Some((action, token)) = answer {
            args["changed_rows"] = json!(action);
            args["changed_rows_digest"] = json!(token);
        }
        let mut daemon = support::Daemon::spawn(&desk, &[]);
        let result = daemon.step("file", "ui.wallets.import_file", Some(&args.to_string()));
        if kind_of(&result) == "error" {
            daemon.step("stop", "daemon.shutdown", None);
        }
        daemon.exit_cleanly();
        result
    };
    let original = "2025-01-01,a,in,BTC,0.10\n2025-01-02,b,in,BTC,0.20\n";
    let kept = original.replace("0.10", "0.11");
    let next = kept.replace("0.20", "0.21");
    let changed_again = next.replace("0.21", "0.22");
    let added = submit(original, None);
    assert_eq!(get(data(&added), "imported"), Some(&Value::from(2)));
    let first = submit(&kept, None);
    let answer = submit(&kept, Some(("skip", changed_rows_digest(&first))));
    assert_eq!(get(data(&answer), "imported"), Some(&Value::from(0)));

    let second = submit(&next, None);
    assert_changed_amount(&second, "0.2", "0.21");
    let stale = submit(
        &changed_again,
        Some(("import", changed_rows_digest(&second))),
    );
    let latest = changed_rows_digest(&stale);
    assert_ne!(latest, changed_rows_digest(&second));
    let result = submit(&changed_again, Some(("import", latest)));
    assert_eq!(get(data(&result), "imported"), Some(&Value::from(1)));
    assert_eq!(get(data(&result), "skipped"), Some(&Value::from(1)));
    // A previous decision to keep A is absent from B's question.
    let amounts: (i64, i64) = desk
        .connection()
        .query_row(
            "SELECT COUNT(*),SUM(amount) FROM transactions WHERE wallet_id='input'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(amounts, (3, 52_000_000_000));
}

#[test]
fn the_answer_to_a_sync_conflict_cannot_accept_a_later_revision() {
    let mut desk = exchange_desk();
    desk.env.remove("KASSIBER_NO_EGRESS");
    let ledger = AtomicUsize::new(0);
    let server = FakeService::start(move |request| match request.target.as_str() {
        "/0/private/TradesHistory" => Reply::json(200, r#"{"error":[],"result":{"trades":{},"count":0}}"#),
        "/0/private/Ledgers" => {
            let amount = match ledger.fetch_add(1, Ordering::SeqCst) {
                0 => "0.001",
                1 => "0.002",
                _ => "0.003",
            };
            Reply::json(200,&json!({"error":[],"result":{"ledger":{"r1":{
                "type":"earn","subtype":"reward","asset":"XBT","amount":amount,"time":1700000000,"fee":"0"
            }},"count":1}}).to_string())
        }
        _ => Reply::json(404, "{}"),
    }).unwrap();
    let mut daemon = support::Daemon::spawn(&desk, &[]);
    let saved = daemon.step(
        "save",
        "ui.connections.exchange.create",
        Some(&kraken_key(&server).to_string()),
    );
    let wallet = path(data(&saved), &["wallet", "id"])
        .and_then(text)
        .unwrap();
    let mut args = json!({"wallet":wallet});
    let sync = "ui.connections.exchange.sync";
    let first = daemon.step("sync", sync, Some(&args.to_string()));
    assert_eq!(get(data(&first), "imported"), Some(&Value::from(1)));
    let conflict = daemon.step("refused", sync, Some(&args.to_string()));
    let original = changed_rows_digest(&conflict);
    assert_changed_amount(&conflict, "0.001", "0.002");
    // The setup dialog may already be gone. The saved card must ask the
    // same question, even if the answer is no longer valid at the provider.
    let status = daemon.step(
        "status",
        "ui.connections.exchange.status",
        Some(&args.to_string()),
    );
    let row = &support::list(data(&status), &["connections"])[0];
    assert_eq!(
        changed_rows_digest(get(row, "last_sync").unwrap()),
        original
    );
    assert_changed_amount(get(row, "last_sync").unwrap(), "0.001", "0.002");
    args["changed_rows"] = json!("import");
    args["changed_rows_digest"] = json!(original);
    let stale = daemon.step("stale", sync, Some(&args.to_string()));
    let latest = changed_rows_digest(&stale);
    assert_ne!(latest, original);
    args["changed_rows"] = json!("skip");
    args["changed_rows_digest"] = json!(latest);
    let done = daemon.step("reviewed", sync, Some(&args.to_string()));
    assert_eq!(get(data(&done), "imported"), Some(&Value::from(0)));
    daemon.step("stop", "daemon.shutdown", None);
    daemon.exit_cleanly();
    let amounts: (i64, i64) = desk
        .connection()
        .query_row(
            "SELECT COUNT(*),SUM(amount) FROM transactions WHERE wallet_id=?",
            [wallet],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(amounts, (1, 100_000_000));
}

fn kraken_key(server: &FakeService) -> serde_json::Value {
    json!({"exchange":"kraken","api_key":"test-key","api_secret":"c3ludGhldGlj","url":server.origin()})
}

/// The key was saved for another address than the environment names now.
#[test]
fn an_address_from_the_environment_gets_no_saved_key_without_the_user() {
    let server = FakeService::start(|_| Reply::json(500, "{}")).unwrap();
    let mut desk = exchange_desk();
    let mut daemon = support::Daemon::spawn(&desk, &[]);
    let key = kraken_key(&server).to_string();
    let created = daemon.step("save", "ui.connections.exchange.create", Some(&key));
    let wallet = path(data(&created), &["wallet", "id"])
        .and_then(text)
        .unwrap()
        .to_owned();
    daemon.step("stop", "daemon.shutdown", None);
    daemon.exit_cleanly();
    seed_success(&desk, &wallet);
    desk.change("UPDATE backends SET updated_at='2023-01-01T00:00:00Z' WHERE kind='kraken'");
    let name: String = (desk.connection())
        .query_row("SELECT name FROM backends WHERE kind='kraken'", [], |row| {
            row.get(0)
        })
        .unwrap();
    let variable = format!(
        "KASSIBER_BACKEND_{}_",
        name.to_uppercase().replace('-', "_")
    );
    desk.env.remove("KASSIBER_NO_EGRESS");
    for changed in [false, true] {
        if changed {
            desk.env.insert(format!("{variable}KIND"), "kraken".into());
            desk.env.insert(format!("{variable}URL"), server.origin());
        }
        let mut daemon = support::Daemon::spawn(&desk, &[]);
        let status = daemon.step("status", "ui.connections.exchange.status", None);
        let row = &support::list(data(&status), &["connections"])[0];
        assert_eq!(get(row, "due").is_some(), !changed);
        if changed {
            let quiet = json!({"wallet":wallet,"unattended":true}).to_string();
            let refused = daemon.step("quiet", "ui.connections.exchange.sync", Some(&quiet));
            let code = path(&refused, &["error", "code"]).and_then(text);
            assert_eq!(code, Some("stale_context"));
        }
        daemon.step("stop", "daemon.shutdown", None);
        daemon.exit_cleanly();
    }
    assert!(server.requests().is_empty());
}

/// The app can end a read it started by itself, which then leaves no trace. The user's own sync
/// goes on.
#[test]
fn only_a_read_kassiber_started_can_be_ended_from_outside() {
    use std::{sync::mpsc, time::Duration};
    for unattended in [true, false] {
        let mut desk = exchange_desk();
        desk.env.remove("KASSIBER_NO_EGRESS");
        let (arrived, started) = mpsc::channel();
        let server = FakeService::start(move |_| {
            arrived.send(()).unwrap();
            Reply::json(200, r#"{"error":[],"result":{"trades":{},"count":0}}"#)
                .chunked(7)
                .held()
        })
        .unwrap();
        let mut daemon = support::Daemon::spawn(&desk, &[]);
        let key = kraken_key(&server).to_string();
        let created = daemon.step("save", "ui.connections.exchange.create", Some(&key));
        let wallet = path(data(&created), &["wallet", "id"])
            .and_then(text)
            .unwrap();
        seed_success(&desk, wallet);
        desk.change("UPDATE backends SET updated_at='2023-01-01T00:00:00Z' WHERE kind='kraken'");
        let args = json!({"wallet":wallet,"unattended":unattended}).to_string();
        daemon.request("ui.connections.exchange.sync", "own", Some(&args));
        started.recv_timeout(Duration::from_secs(10)).unwrap();
        let stop = daemon.step(
            "stop-read",
            "ui.connections.exchange.cancel",
            Some(r#"{"target_request_id":"own"}"#),
        );
        assert_eq!(
            get(data(&stop), "cancelled"),
            Some(&Value::Bool(unattended))
        );
        if unattended {
            let ended = kassiber_pytext::loads(&daemon.terminal("own")).unwrap();
            assert_eq!(
                path(&ended, &["error", "code"]).and_then(text),
                Some("cancelled")
            );
            assert_eq!(
                sync_config(&desk, wallet)["exchange_sync"],
                json!({"status":"ok","at":PREVIOUS_SYNC})
            );
        }
        daemon.step("stop", "daemon.shutdown", None);
        daemon.exit_cleanly();
    }
}

/// Kassiber reads an exchange again by itself only once it synced before and is due. A failure that
/// passes leaves the exchange as it was; a refused key is said, and is not tried again.
#[test]
fn an_exchange_that_is_due_is_read_quietly_until_its_key_is_refused() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering::SeqCst},
        Arc,
    };
    let mut desk = exchange_desk();
    desk.env.remove("KASSIBER_NO_EGRESS");
    let answer = Arc::new(AtomicUsize::new(0));
    let current = answer.clone();
    let server =
        FakeService::start(
            move |request| match (current.load(SeqCst), &*request.target) {
                (0, _) => Reply::json(503, "{}"),
                (1, _) => Reply::json(200, r#"{"error":["EAPI:Invalid key"]}"#),
                (_, "/0/private/TradesHistory") => {
                    Reply::json(200, r#"{"error":[],"result":{"trades":{},"count":0}}"#)
                }
                _ => Reply::json(200, r#"{"error":[],"result":{"ledger":{},"count":0}}"#),
            },
        )
        .unwrap();
    let mut daemon = support::Daemon::spawn(&desk, &[]);
    let key = kraken_key(&server).to_string();
    let created = daemon.step("save", "ui.connections.exchange.create", Some(&key));
    let wallet = path(data(&created), &["wallet", "id"])
        .and_then(text)
        .unwrap();
    let quiet = json!({"wallet":wallet,"unattended":true}).to_string();
    let due = |daemon: &mut support::Daemon| {
        let reply = daemon.step("status", "ui.connections.exchange.status", None);
        get(&support::list(data(&reply), &["connections"])[0], "due") == Some(&Value::Bool(true))
    };
    let code = |reply: &Value| {
        path(reply, &["error", "code"])
            .and_then(text)
            .map(str::to_owned)
    };

    // It never synced: the first contact stays the user's own.
    assert!(!due(&mut daemon));
    let refused = daemon.step("early", "ui.connections.exchange.sync", Some(&quiet));
    assert_eq!(code(&refused).as_deref(), Some("stale_context"));
    assert!(server.requests().is_empty());

    seed_success(&desk, wallet);
    // The key was saved after that sync: its first use stays the user's own too.
    assert!(!due(&mut daemon));
    let changed = daemon.step("changed", "ui.connections.exchange.sync", Some(&quiet));
    assert_eq!(code(&changed).as_deref(), Some("stale_context"));
    assert!(server.requests().is_empty());
    desk.change("UPDATE backends SET updated_at='2023-01-01T00:00:00Z' WHERE kind='kraken'");
    assert!(due(&mut daemon));
    // The same for another account since then, until the user synced it.
    desk.change(&format!(
        "INSERT INTO settings(key,value) VALUES('wallet_service_changed.{wallet}','{PREVIOUS_SYNC}')"
    ));
    assert!(!due(&mut daemon));
    desk.change("DELETE FROM settings WHERE key LIKE 'wallet_service_changed.%'");
    // Only a file was read into the wallet since the key was saved.
    let record = |sql: &str| {
        desk.change(&format!(
            "UPDATE wallets SET config_json={sql} WHERE id='{wallet}'"
        ))
    };
    record("json_remove(config_json,'$.exchange_sync')");
    assert!(!due(&mut daemon));
    record(&format!(
        "json_set(config_json,'$.exchange_sync',json('{}'))",
        json!({"status":"ok","at":PREVIOUS_SYNC})
    ));
    let failed = daemon.step("down", "ui.connections.exchange.sync", Some(&quiet));
    assert!(code(&failed).is_some());
    let kept = json!({"status":"ok","at":PREVIOUS_SYNC});
    assert_eq!(sync_config(&desk, wallet)["exchange_sync"], kept);
    assert!(due(&mut daemon));

    answer.store(1, SeqCst);
    let denied = daemon.step("denied", "ui.connections.exchange.sync", Some(&quiet));
    assert_eq!(code(&denied).as_deref(), Some("auth_error"));
    let config = sync_config(&desk, wallet);
    assert_eq!(config["exchange_sync"]["error"]["class"], "auth");
    assert!(!due(&mut daemon), "a refused key waits for the user");

    answer.store(2, SeqCst);
    seed_success(&desk, wallet);
    let synced = daemon.step("synced", "ui.connections.exchange.sync", Some(&quiet));
    data(&synced);
    assert_ne!(sync_config(&desk, wallet)["last_synced_at"], PREVIOUS_SYNC);
    assert!(!due(&mut daemon), "just synced");
    daemon.step("stop", "daemon.shutdown", None);
    daemon.exit_cleanly();
}

#[test]
fn a_saved_exchange_survives_shutdown_and_an_oversized_final_line_drains_its_sync() {
    use std::{
        sync::{mpsc, Mutex},
        time::Duration,
    };
    for shutdown in [true, false] {
        let mut desk = exchange_desk();
        desk.env.remove("KASSIBER_NO_EGRESS");
        let (arrived, started) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let wait = Mutex::new(wait);
        let trades = AtomicUsize::new(0);
        let server = FakeService::start(move |request| match request.target.as_str() {
            "/0/private/TradesHistory" => {
                if trades.fetch_add(1, Ordering::SeqCst) == 1 {
                    arrived.send(()).unwrap();
                    wait.lock().unwrap().recv_timeout(Duration::from_secs(15)).unwrap();
                }
                Reply::json(200, r#"{"error":[],"result":{"trades":{},"count":0}}"#)
            }
            "/0/private/Ledgers" => Reply::json(200, r#"{"error":[],"result":{"ledger":{"r1":{"type":"earn","subtype":"reward","asset":"XBT","amount":"0.001","time":1700000000,"fee":"0"}},"count":null}}"#),
            _ => Reply::json(404, "{}"),
        }).unwrap();
        let mut args = kraken_key(&server);
        let mut daemon = support::Daemon::spawn(&desk, &[]);
        let preview = daemon.step(
            "preview",
            "ui.connections.exchange.preview",
            Some(&args.to_string()),
        );
        args["preview_token"] = json!(get(data(&preview), "preview_token").and_then(text).unwrap());
        args["asset_scope"] = json!("crypto");
        daemon.request(
            "ui.connections.exchange.create",
            "create",
            Some(&args.to_string()),
        );
        started.recv_timeout(Duration::from_secs(10)).unwrap();
        if shutdown {
            daemon.request("daemon.shutdown", "stop", None);
        } else {
            daemon.end_with_unterminated_line(&"x".repeat(1_000_001));
            let refusal = kassiber_pytext::loads(&daemon.read()).unwrap();
            assert_eq!(
                path(&refusal, &["error", "code"]).and_then(text),
                Some("request_too_large")
            );
            release.send(()).unwrap();
        }
        let response = kassiber_pytext::loads(&daemon.terminal("create")).unwrap();
        if shutdown {
            release.send(()).unwrap();
        }
        daemon.exit_cleanly();
        let saved = data(&response);
        let wallet = path(saved, &["wallet", "id"]).and_then(text).unwrap();
        let rows = || {
            desk.connection()
                .query_row(
                    "SELECT count(*) FROM transactions WHERE wallet_id=?",
                    [wallet],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap()
        };
        if shutdown {
            assert_eq!(
                path(saved, &["sync_error", "code"]).and_then(text),
                Some("cancelled")
            );
            assert_eq!(rows(), 0);
            let retry = desk.ask(
                "ui.connections.exchange.sync",
                &json!({"wallet":wallet}).to_string(),
            );
            assert_eq!(get(data(&retry), "imported"), Some(&Value::from(1)));
        } else {
            assert_eq!(path(saved, &["sync", "imported"]), Some(&Value::from(1)));
        }
        assert_eq!(rows(), 1);
    }
}

#[test]
fn kraken_first_sync_can_resume_from_the_saved_wallet_after_a_throttle() {
    let mut desk = exchange_desk();
    desk.env.remove("KASSIBER_NO_EGRESS");
    let ledger = AtomicUsize::new(0);
    let server = FakeService::start(move |request| {
        assert_eq!(request.method, "POST");
        assert!(request.header("API-Sign").is_some());
        match request.target.as_str() {
            "/0/private/TradesHistory" => Reply::json(200, r#"{"error":[],"result":{"trades":{},"count":0}}"#),
            "/0/private/Ledgers" => match ledger.fetch_add(1, Ordering::SeqCst) {
                // The probe succeeds. Preview meets a short throttle on the
                // last page. The first sync then gets a delay beyond its
                // budget, and Sync now gets the same row after reopening.
                1 => Reply::json(200, r#"{"error":["EService:Throttled: [1]"]}"#),
                3 => Reply::json(200, r#"{"error":["EService:Throttled: [9999999999]"]}"#),
                _ => Reply::json(200, r#"{"error":[],"result":{"ledger":{"r1":{"type":"earn","subtype":"reward","asset":"XBT","amount":"0.001","time":1700000000,"fee":"0"}},"count":null}}"#),
            },
            _ => Reply::json(404, "{}"),
        }
    }).unwrap();
    let mut args = kraken_key(&server);
    let tested = desk.ask("ui.connections.exchange.test", &args.to_string());
    assert_eq!(get(data(&tested), "ok"), Some(&Value::Bool(true)));
    assert_eq!(server.requests().len(), 2);
    let preview = desk.ask("ui.connections.exchange.preview", &args.to_string());
    let requests = server.requests();
    assert_eq!(requests.len(), 5);
    assert_eq!(requests[3].target, "/0/private/Ledgers");
    assert_eq!(requests[4].target, requests[3].target);
    assert_ne!(
        requests[3].header("API-Sign"),
        requests[4].header("API-Sign")
    );
    let token = path(data(&preview), &["preview_token"])
        .and_then(text)
        .unwrap();
    args["preview_token"] = json!(token);
    args["asset_scope"] = json!("crypto");
    let created = desk.ask("ui.connections.exchange.create", &args.to_string());
    let saved = data(&created);
    assert_eq!(
        path(saved, &["sync_error", "code"]).and_then(text),
        Some("rate_limited")
    );
    assert_eq!(
        path(saved, &["sync_error", "retryable"]),
        Some(&Value::Bool(true))
    );
    let wallet = path(saved, &["wallet", "id"]).and_then(text).unwrap();
    let rows = || {
        desk.connection()
            .query_row(
                "SELECT count(*) FROM transactions WHERE wallet_id=?",
                [wallet],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
    };
    assert_eq!(rows(), 0);
    let config: String = desk
        .connection()
        .query_row(
            "SELECT config_json FROM wallets WHERE id=?",
            [wallet],
            |r| r.get(0),
        )
        .unwrap();
    assert!(config.contains("rate_limited"));
    assert!(!config.contains("Throttled") && !config.contains("test-key"));
    let args = json!({"wallet":wallet}).to_string();
    let status = desk.ask("ui.connections.exchange.status", &args);
    assert_eq!(support::list(&status, &["data", "connections"]).len(), 1);
    assert_eq!(server.requests().len(), 7);
    let synced = desk.ask("ui.connections.exchange.sync", &args);
    assert_eq!(get(data(&synced), "imported"), Some(&Value::from(1)));
    assert_eq!(rows(), 1);
    assert_eq!(server.requests().len(), 9);

    // Reopening the same saved connection via the CLI must not duplicate
    // the row the desktop recovered after the throttle.
    let output = desk.run(
        &[
            "wallets",
            "sync-kraken",
            "--workspace",
            "Main",
            "--profile",
            "Book",
            "--wallet",
            path(saved, &["wallet", "label"]).and_then(text).unwrap(),
            "--backend",
            path(saved, &["backend", "name"]).and_then(text).unwrap(),
        ],
        b"",
    );
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(output.status.success(), "{result}");
    assert_eq!(result["data"]["imported"], 0);
    assert_eq!(rows(), 1);
    assert_eq!(server.requests().len(), 11);
}

#[test]
fn a_failed_sync_receipt_cannot_leave_unreported_rows_in_the_book() {
    let mut desk = exchange_desk();
    desk.env.remove("KASSIBER_NO_EGRESS");
    // Inject a transient storage failure during the read, once the book is open.
    // Always undo the fault before the next process validates its schema.
    let db = std::sync::Arc::new(std::sync::Mutex::new(desk.connection()));
    let writer = db.clone();
    let fault = AtomicUsize::new(0);
    let server = FakeService::start(move |request| match request.target.as_str() {
        "/0/private/TradesHistory" => Reply::json(200, r#"{"error":[],"result":{"trades":{},"count":0}}"#),
        "/0/private/Ledgers" => {
            if fault.fetch_add(1, Ordering::SeqCst) < 2 {
                writer.lock().unwrap().execute_batch("CREATE TRIGGER refuse_sync_status BEFORE UPDATE OF config_json ON wallets
                    WHEN json_extract(NEW.config_json, '$.exchange_sync.status')='ok'
                    BEGIN SELECT RAISE(ABORT, 'status unavailable'); END;").unwrap();
            }
            Reply::json(200, r#"{"error":[],"result":{"ledger":{"r1":{"type":"earn","subtype":"reward","asset":"XBT","amount":"0.001","time":1700000000,"fee":"0"}},"count":null}}"#)
        }
        _ => Reply::json(404, "{}"),
    }).unwrap();
    let created = desk.ask(
        "ui.connections.exchange.create",
        &kraken_key(&server).to_string(),
    );
    let saved = data(&created);
    let id = path(saved, &["wallet", "id"]).and_then(text).unwrap();
    let args = json!({"wallet":id}).to_string();
    let rows = || {
        desk.connection()
            .query_row(
                "SELECT count(*) FROM transactions WHERE wallet_id=?",
                [id],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
    };
    let result = desk.ask("ui.connections.exchange.sync", &args);
    assert_eq!(kind_of(&result), "error");
    assert_eq!(server.requests().len(), 2);
    db.lock()
        .unwrap()
        .execute_batch("DROP TRIGGER refuse_sync_status")
        .unwrap();
    assert_eq!(rows(), 0, "daemon left a partial sync");
    let output = desk.run(
        &[
            "wallets",
            "sync-kraken",
            "--workspace",
            "Main",
            "--profile",
            "Book",
            "--wallet",
            path(saved, &["wallet", "label"]).and_then(text).unwrap(),
            "--backend",
            path(saved, &["backend", "name"]).and_then(text).unwrap(),
        ],
        b"",
    );
    assert!(!output.status.success());
    assert_eq!(server.requests().len(), 4);
    assert_eq!(rows(), 0, "CLI left a partial sync");
    db.lock()
        .unwrap()
        .execute_batch("DROP TRIGGER refuse_sync_status")
        .unwrap();
    let retry = desk.ask("ui.connections.exchange.sync", &args);
    assert_eq!(get(data(&retry), "imported"), Some(&Value::from(1)));
    assert_eq!(rows(), 1);
}

#[test]
fn stale_exchange_preview_cleans_up_only_an_unchanged_new_connection() {
    use std::{sync::mpsc, time::Duration};
    #[derive(Clone, Copy, PartialEq)]
    enum Change {
        None,
        OtherWriter,
        SameDaemon,
    }
    for change in [Change::None, Change::OtherWriter, Change::SameDaemon] {
        let changed = change != Change::None;
        let (arrived, started) = mpsc::channel();
        let (release, received) = mpsc::channel();
        let received = std::sync::Mutex::new(received);
        let mut desk = exchange_desk();
        desk.env.remove("KASSIBER_NO_EGRESS");
        desk.change(r#"INSERT OR REPLACE INTO settings VALUES('bootstrap_backend_tombstones','["kraken"]')"#);
        let writer = std::sync::Mutex::new(desk.connection());
        let server =
            FakeService::start(move |request| {
                if request.target.ends_with("/Ledgers") {
                    if change == Change::SameDaemon {
                        arrived.send(()).unwrap();
                        received
                            .lock()
                            .unwrap()
                            .recv_timeout(Duration::from_secs(8))
                            .unwrap();
                    }
                    if change == Change::OtherWriter {
                        // This other writer must be able to commit during the read.
                        writer.lock().unwrap().execute(
                        "UPDATE wallets SET label='Renamed' WHERE label='Temporary connection'", [],
                    ).unwrap();
                    }
                    Reply::json(200, r#"{"error":[],"result":{"ledger":{},"count":null}}"#)
                } else {
                    Reply::json(200, r#"{"error":[],"result":{"trades":{},"count":0}}"#)
                }
            })
            .unwrap();
        let mut args = kraken_key(&server);
        args["preview_token"] = json!("v1.different.history");
        args["asset_scope"] = json!("crypto");
        args["label"] = json!("Temporary connection");
        let created = if change == Change::SameDaemon {
            // PRAGMA data_version cannot see a write made by this same daemon.
            let mut daemon = support::Daemon::spawn(&desk, &[]);
            daemon.request(
                "ui.connections.exchange.create",
                "create",
                Some(&args.to_string()),
            );
            started.recv_timeout(Duration::from_secs(10)).unwrap();
            let renamed = daemon.step(
                "edit",
                "ui.wallets.update",
                Some(r#"{"wallet":"Temporary connection","label":"Renamed"}"#),
            );
            release.send(()).unwrap();
            data(&renamed);
            let result = kassiber_pytext::loads(&daemon.terminal("create")).unwrap();
            daemon.step("stop", "daemon.shutdown", None);
            daemon.exit_cleanly();
            result
        } else {
            desk.ask("ui.connections.exchange.create", &args.to_string())
        };
        let conn = desk.connection();
        let count = |sql: &str| conn.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
        if changed {
            assert_eq!(
                path(data(&created), &["sync_error", "code"]).and_then(text),
                Some("import_preview_stale")
            );
            assert_eq!(
                count("SELECT count(*) FROM wallets WHERE label='Renamed'"),
                1
            );
        } else {
            assert_eq!(
                path(&created, &["error", "code"]).and_then(text),
                Some("import_preview_stale")
            );
            assert_eq!(
                count("SELECT count(*) FROM wallets WHERE label='Temporary connection'"),
                0
            );
            assert_eq!(count("SELECT count(*) FROM settings WHERE key='bootstrap_backend_tombstones' AND value LIKE '%kraken%'"), 1);
        }
        assert_eq!(
            count("SELECT count(*) FROM backends WHERE token='test-key'"),
            i64::from(changed)
        );
    }
}

#[test]
fn failed_exchange_setup_rolls_back_the_key_and_backend_settings() {
    let desk = exchange_desk();
    // Creating a backend also clears any tombstone for its name. Deleting
    // just the backend row after a failed attach cannot undo that write.
    desk.change(
        r#"INSERT OR REPLACE INTO settings VALUES('bootstrap_backend_tombstones','["kraken"]')"#,
    );
    let create = |target: &str| {
        desk.ask(
        "ui.connections.exchange.create",
        &format!(r#"{{"exchange":"kraken",{target},"api_key":"test-key","api_secret":"c3ludGhldGlj"}}"#),
    )
    };
    let state = || {
        desk.connection()
            .query_row(
                "SELECT (SELECT count(*) FROM backends WHERE token='test-key'),
                EXISTS(SELECT 1 FROM settings,json_each(settings.value) AS names
                       WHERE settings.key='bootstrap_backend_tombstones' AND names.value='kraken')",
                [],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, bool>(1)?)),
            )
            .unwrap()
    };
    assert_eq!(state(), (0, true));
    assert_eq!(kind_of(&create(r#""wallet":"missing""#)), "error");
    assert_eq!(state(), (0, true));
    let created = create(r#""label":"New connection""#);
    assert_eq!(
        path(data(&created), &["backend", "name"]).and_then(text),
        Some("kraken")
    );
    assert_eq!(state(), (1, false));
}

#[test]
fn exchange_setup_refuses_malformed_credentials_before_saving_or_reading() {
    let desk = Desk::new("desktop_sources_unrecorded");
    for (exchange, secret, reason) in [
        ("coinbase", "old-secret", "coinbase_cdp_key"),
        ("kraken", "c3ludGhldGlj!!", "kraken_secret"),
    ] {
        for action in ["test", "preview", "create"] {
            let args = json!({"exchange":exchange, "api_key":"old-key","api_secret":secret});
            let response = desk.ask(
                &format!("ui.connections.exchange.{action}"),
                &args.to_string(),
            );
            assert_eq!(
                path(&response, &["error", "details", "reason"]).and_then(text),
                Some(reason)
            );
            assert!(!format!("{response:?}").contains(secret));
        }
    }
    let count: i64 = desk
        .connection()
        .query_row(
            "SELECT count(*) FROM backends WHERE token='old-key'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);
}

/// Review finding 1: the title-bar refresh names its book on every exchange
/// request; the daemon refuses one meant for another book before any work.
#[test]
fn exchange_requests_for_another_book_are_refused() {
    let desk = Desk::new("desktop_sources_unrecorded");
    let same = desk.ask(
        "ui.connections.exchange.status",
        r#"{"expected_scope": {"workspace_id": "w", "profile_id": "p"}}"#,
    );
    assert_ne!(kind_of(&same), "error", "{same:?}");
    for kind in [
        "ui.connections.exchange.status",
        "ui.connections.exchange.sync",
    ] {
        let other = desk.ask(
            kind,
            r#"{"wallet": "exchange", "expected_scope": {"workspace_id": "w", "profile_id": "foreign"}}"#,
        );
        assert_eq!(
            path(&other, &["error", "code"]).and_then(text),
            Some("stale_context"),
            "{kind}: {other:?}"
        );
    }
}

#[test]
fn a_lightning_wallet_links_to_a_store_unless_a_ledger_books_it() {
    let desk = Desk::new("desktop_sources_unrecorded");
    desk.setup(&[(
        "ui.backends.create",
        r#"{"name": "shop", "kind": "btcpay", "url": "https://pay.example", "token": "synthetic-api-key"}"#,
    )]);
    desk.change(
        r#"INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
         ('node','w','p','Shop node','lnd','{"backend":"node"}','2025'),
         ('ledger','w','p','Shop - Other - Lightning','custom','{"backend":"shop","store_id":"S2","payment_method_id":"BTC-LN","payment_method_ids":["BTC-LN","BTC-LNURL"],"source_mode":"payments","sync_source":"btcpay"}','2025');"#,
    );
    // An on-chain wallet cannot take a store's Lightning.
    let refused = desk.ask(
        "ui.connections.btcpay.attach",
        r#"{"wallet": "cold", "backend": "shop", "store_id": "S1", "payment_method_id": "BTC-LN"}"#,
    );
    assert_eq!(
        path(&refused, &["error", "code"]).and_then(text),
        Some("validation")
    );
    let linked = desk.ask(
        "ui.connections.btcpay.attach",
        r#"{"wallet": "Shop node", "backend": "shop", "store_id": "S1", "payment_method_id": "BTC-LN"}"#,
    );
    data(&linked);
    let config: String = desk
        .connection()
        .query_row("SELECT config_json FROM wallets WHERE id='node'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert!(
        config.contains(
            r#""btcpay_lightning": [{"backend": "shop", "payment_method_id": "BTC-LN", "store_id": "S1"}]"#
        ),
        "{config}"
    );
    // The invoices stay records, linked by payment hash.
    let routes: i64 = desk
        .connection()
        .query_row(
            "SELECT COUNT(*) FROM btcpay_account_routes WHERE store_id='S1' AND payment_method_id='BTC-LN' AND action='provenance_only'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(routes, 1);
    let groups = desk.ask("ui.sources.groups", "{}");
    let report = data(&groups);
    let Some(Value::List(list)) = get(report, "groups") else {
        panic!("{report:?}")
    };
    let s1 = list
        .iter()
        .find(|g| path(g, &["store_id"]).and_then(text) == Some("S1"))
        .expect("S1");
    assert_eq!(
        path(s1, &["wallets"]).map(|w| match w {
            Value::List(items) => items
                .iter()
                .map(|m| {
                    (
                        path(m, &["wallet_id"])
                            .and_then(text)
                            .unwrap_or_default()
                            .to_owned(),
                        path(m, &["role"])
                            .and_then(text)
                            .unwrap_or_default()
                            .to_owned(),
                    )
                })
                .collect::<Vec<_>>(),
            _ => vec![],
        }),
        Some(vec![("node".to_owned(), "mapped".to_owned())])
    );
    assert_eq!(path(s1, &["records_only"]), Some(&Value::List(vec![])));
    // A payment ledger already books the other store's Lightning: linking the
    // node too would count those payments twice.
    let twice = desk.ask(
        "ui.connections.btcpay.attach",
        r#"{"wallet": "Shop node", "backend": "shop", "store_id": "S2", "payment_method_id": "BTC-LNURL"}"#,
    );
    assert_eq!(
        path(&twice, &["error", "code"]).and_then(text),
        Some("conflict")
    );
    assert_eq!(
        path(&twice, &["error", "details", "reason"]).and_then(text),
        Some("payment_ledger_books_lightning")
    );
}

#[test]
fn detaching_unlinks_a_wallet_then_stops_the_records() {
    let desk = Desk::new("desktop_sources_unrecorded");
    desk.setup(&[(
        "ui.backends.create",
        r#"{"name": "shop", "kind": "btcpay", "url": "https://pay.example", "token": "synthetic-api-key"}"#,
    )]);
    desk.change(
        r#"INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
         ('node','w','p','Shop node','lnd','{"backend":"node"}','2025');"#,
    );
    let linked = desk.ask(
        "ui.connections.btcpay.attach",
        r#"{"wallet": "node", "backend": "shop", "store_id": "S1", "payment_method_id": "BTC-LN"}"#,
    );
    data(&linked);
    let store = |desk: &Desk| -> Option<Value> {
        let groups = desk.ask("ui.sources.groups", "{}");
        let Some(Value::List(list)) = get(data(&groups), "groups").cloned() else {
            panic!()
        };
        list.into_iter()
            .find(|g| path(g, &["store_id"]).and_then(text) == Some("S1"))
    };
    // A wallet that was never linked there refuses; so does a missing route.
    let refused = desk.ask(
        "ui.connections.btcpay.detach",
        r#"{"wallet": "node", "backend": "shop", "store_id": "S1", "payment_method_id": "BTC-LNURL"}"#,
    );
    assert_eq!(
        path(&refused, &["error", "code"]).and_then(text),
        Some("validation")
    );
    let unlinked = desk.ask(
        "ui.connections.btcpay.detach",
        r#"{"wallet": "node", "backend": "shop", "store_id": "S1", "payment_method_id": "BTC-LN"}"#,
    );
    data(&unlinked);
    let config: String = desk
        .connection()
        .query_row("SELECT config_json FROM wallets WHERE id='node'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert!(!config.contains("btcpay_lightning"), "{config}");
    // The store keeps the invoices as records.
    let s1 = store(&desk).expect("S1");
    assert_eq!(path(&s1, &["wallets"]), Some(&Value::List(vec![])));
    assert_eq!(
        path(&s1, &["records_only"]).map(|r| matches!(r, Value::List(l) if l.len() == 1)),
        Some(true)
    );
    let stopped = desk.ask(
        "ui.connections.btcpay.detach",
        r#"{"backend": "shop", "store_id": "S1", "payment_method_id": "BTC-LN"}"#,
    );
    data(&stopped);
    assert!(store(&desk).is_none());
    let again = desk.ask(
        "ui.connections.btcpay.detach",
        r#"{"backend": "shop", "store_id": "S1", "payment_method_id": "BTC-LN"}"#,
    );
    assert_eq!(
        path(&again, &["error", "code"]).and_then(text),
        Some("validation")
    );
}

#[test]
fn a_store_switch_keeps_the_ledger_history_and_the_guards_hold() {
    let desk = Desk::new("desktop_sources_unrecorded");
    // Two saved keys for one BTCPay server.
    desk.setup(&[
        (
            "ui.backends.create",
            r#"{"name": "shop", "kind": "btcpay", "url": "https://pay.example", "token": "synthetic-api-key"}"#,
        ),
        (
            "ui.backends.create",
            r#"{"name": "shop2", "kind": "btcpay", "url": "https://pay.example", "token": "other-synthetic-key"}"#,
        ),
    ]);
    desk.change(
        r#"INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
         ('node','w','p','Shop node','lnd','{"backend":"node"}','2025'),
         ('ledger','w','p','Shop - Main - Lightning','custom','{"backend":"shop","store_id":"S1","payment_method_id":"BTC-LN","payment_method_ids":["BTC-LN","BTC-LNURL"],"source_mode":"payments","sync_source":"btcpay"}','2025');
         INSERT INTO btcpay_account_routes(id,workspace_id,profile_id,backend_name,store_id,payment_method_id,action,label,created_at,updated_at)
         VALUES('r1','w','p','shop2','S1','BTC-LNURL','provenance_only','Cafe','2025','2025');"#,
    );
    // The ledger was set up through the other key: linking through this one
    // still sees it.
    let twice = desk.ask(
        "ui.connections.btcpay.attach",
        r#"{"wallet": "node", "backend": "shop2", "store_id": "S1", "payment_method_id": "BTC-LNURL"}"#,
    );
    assert_eq!(
        path(&twice, &["error", "details", "reason"]).and_then(text),
        Some("payment_ledger_books_lightning")
    );
    // The store switched to the node: the ledger is archived and the node linked.
    desk.change(
        r#"UPDATE wallets SET config_json=json_set(config_json,'$.deprecated',json('true')) WHERE id='ledger';"#,
    );
    let linked = desk.ask(
        "ui.connections.btcpay.attach",
        r#"{"wallet": "node", "backend": "shop2", "store_id": "S1", "payment_method_id": "BTC-LNURL"}"#,
    );
    data(&linked);
    // The invoice route keeps the store's name.
    let label: Option<String> = desk
        .connection()
        .query_row(
            "SELECT label FROM btcpay_account_routes WHERE id='r1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(label.as_deref(), Some("Cafe"));
    // Unlinking what is already gone is a success with `if_present`.
    let again = desk.ask(
        "ui.connections.btcpay.detach",
        r#"{"wallet": "node", "backend": "shop2", "store_id": "S1", "payment_method_id": "BTC-LN", "if_present": true}"#,
    );
    data(&again);
}

#[test]
fn public_output_requires_the_active_book_and_returns_only_a_checked_policy() {
    const KIND: &str = "ui.wallets.output_descriptor";
    const ARGS: &str =
        r#"{"wallet":"exchange","expected_scope":{"workspace_id":"w","profile_id":"p"}}"#;
    let desk = Desk::new("desktop_sources_unrecorded");
    let policy = "wpkh(0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798)";
    let set = |kind: &str, config: serde_json::Value| {
        desk.connection()
            .execute(
                "UPDATE wallets SET kind=?, config_json=? WHERE id='exchange'",
                [kind, &config.to_string()],
            )
            .unwrap();
    };
    let config = serde_json::json!({"descriptor":policy,"other":"PRIVATE_MARKER"});
    set("address", config.clone());
    assert_eq!(kind_of(&desk.ask(KIND, ARGS)), "error");
    set("descriptor", config);
    let response = desk.ask(KIND, ARGS);
    let result = data(&response);
    assert!(matches!(result, Value::Dict(fields) if fields.len() == 2));
    assert_eq!(get(result, "wallet").and_then(text), Some("exchange"));
    assert!(get(result, "descriptor")
        .and_then(text)
        .unwrap()
        .starts_with(&format!("{policy}#")));
    assert!(!format!("{response:?}").contains("PRIVATE_MARKER"));
    for args in [
        r#"{"wallet":"exchange"}"#.into(),
        ARGS.replace("\"p\"", "\"other\""),
        ARGS.replace("\"exchange\"", "\"Exchange\""),
        ARGS.replace("\"wallet\":", "\"raw\":true,\"wallet\":"),
    ] {
        assert_eq!(kind_of(&desk.ask(KIND, &args)), "error");
    }
    for bad in [
        serde_json::json!({"descriptor":"PRIVATE_MARKER"}),
        serde_json::json!({"descriptor":policy,"blinding_key":"PRIVATE_MARKER"}),
        serde_json::json!({"descriptor":policy,"sp_descriptor":"PRIVATE_MARKER"}),
    ] {
        set("descriptor", bad);
        let refused = desk.ask(KIND, ARGS);
        assert_eq!(kind_of(&refused), "error");
        assert!(!format!("{refused:?}").contains("PRIVATE_MARKER"));
    }
}

#[test]
fn signature_kinds_need_the_active_book_and_reading_them_starts_no_history() {
    let desk = Desk::new("desktop_sources_unrecorded");
    let row: String = desk
        .connection()
        .query_row("SELECT id FROM transactions LIMIT 1", [], |r| r.get(0))
        .unwrap();
    let ask = |kind: &str, args: serde_json::Value| desk.ask(kind, &args.to_string());
    let scope = serde_json::json!({"workspace_id":"w","profile_id":"p"});
    let before = desk.tables();
    for (kind, args) in [
        ("ui.transactions.signatures", serde_json::json!({"row":row})),
        (
            "ui.wallets.signers",
            serde_json::json!({"wallet":"exchange"}),
        ),
    ] {
        assert_eq!(kind_of(&ask(kind, args.clone())), "error", "no scope");
        let mut other = args.clone();
        other["expected_scope"] = serde_json::json!({"workspace_id":"w","profile_id":"other"});
        assert_eq!(kind_of(&ask(kind, other)), "error", "another book");
        let mut args = args;
        args["expected_scope"] = scope.clone();
        let reply = ask(kind, args);
        assert!(
            matches!(get(data(&reply), "supported"), Some(Value::Bool(false))),
            "{kind}: {reply:?}"
        );
    }
    for (kind, args) in [
        (
            "ui.transactions.signatures.verify",
            serde_json::json!({"row":row,"policy":"x","expected_scope":scope}),
        ),
        (
            "ui.wallets.signers.rename",
            serde_json::json!({"wallet":"exchange","policy":"x","revision":0,"names":{},"expected_scope":scope}),
        ),
    ] {
        assert_eq!(kind_of(&ask(kind, args)), "error", "{kind}");
    }
    assert_eq!(desk.tables(), before);
}

#[test]
fn liquid_descriptor_json_preview_and_save_follow_the_selected_chain() {
    use serde_json::json;
    let desk = Desk::new("desktop_sources_unrecorded");
    desk.change("INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at) VALUES('treasury','w','p','treasury','Treasury','asset','BTC','2025');");
    let scope = json!({"workspace_id":"w","profile_id":"p"});
    let public = "0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798";
    let view = "13".repeat(32);
    let descriptor = format!("ct(slip77({view}),elwpkh({public}))");
    let ask = |kind, args: &serde_json::Value| {
        let response = desk.ask(kind, &args.to_string());
        let wire = format!("{response:?}");
        assert!(
            !wire.contains(&view) && !wire.contains(public) && !wire.contains("PRIVATE_MARKER")
        );
        response
    };
    let mut args = json!({"kind":"descriptor", "label":"Liquid export", "backend":"liquid",
        "chain":"liquid", "network":"liquidv1", "expected_scope":scope});
    for bad in [
        json!({"chain":"bitcoin", "descriptor":descriptor}),
        json!({"network":"liquidtestnet", "descriptor":descriptor}),
        json!({"network":"PRIVATE_MARKER", "descriptor":descriptor}),
        json!({"chain":"PRIVATE_MARKER", "descriptor":descriptor}),
    ] {
        args["wallet_material"] = json!(bad.to_string());
        for kind in ["ui.wallets.preview_descriptor", "ui.wallets.create"] {
            assert_eq!(kind_of(&ask(kind, &args)), "error");
        }
    }
    for (label, network, export) in [
        (
            "Chain only",
            "liquidv1",
            json!({"chain":"liquid", "descriptor":descriptor}),
        ),
        (
            "Network only",
            "liquidv1",
            json!({"network":"liquidv1", "descriptor":descriptor}),
        ),
        (
            "Test",
            "liquidtestnet",
            json!({"chain":"lbtc", "network":"testnet", "descriptor":descriptor}),
        ),
        (
            "Regtest",
            "elementsregtest",
            json!({"chain":"elements", "chain_network":"regtest", "descriptor":descriptor}),
        ),
    ] {
        args["network"] = json!(network);
        args["wallet_material"] = json!(export.to_string());
        args["label"] = json!(label);
        let refuse = json!({"expected_scope":scope, "wallet_material":args["wallet_material"]});
        assert_eq!(
            kind_of(&ask("ui.wallets.read_public_export", &refuse)),
            "error"
        );
        let preview = ask("ui.wallets.preview_descriptor", &args);
        let preview = data(&preview);
        assert_eq!(get(preview, "chain").and_then(text), Some("liquid"));
        assert_eq!(get(preview, "network").and_then(text), Some(network));
        assert!(matches!(get(preview, "addresses"), Some(Value::List(rows)) if !rows.is_empty()));
        data(&ask("ui.wallets.create", &args));
        let stored: String = desk
            .connection()
            .query_row(
                "SELECT config_json FROM wallets WHERE label=? AND profile_id='p'",
                [label],
                |row| row.get(0),
            )
            .unwrap();
        let cfg: serde_json::Value = serde_json::from_str(&stored).unwrap();
        assert_eq!(cfg["chain"], "liquid");
        assert_eq!(cfg["network"], network);
        assert!(cfg["descriptor"] == descriptor);
    }
    let bitcoin =
        json!({"chain":"btc","bitcoin_network":"mainnet","descriptor":format!("wpkh({public})")});
    let args = json!({"expected_scope":scope,"kind":"descriptor","label":"Bitcoin export",
        "wallet_material":bitcoin.to_string()});
    let preview = ask("ui.wallets.preview_descriptor", &args);
    assert_eq!(get(data(&preview), "chain").and_then(text), Some("bitcoin"));
    data(&ask("ui.wallets.create", &args));
}

#[test]
fn public_wallet_review_requires_scope_and_projects_only_the_checked_account() {
    const KIND: &str = "ui.wallets.read_public_export";
    let desk = Desk::new("desktop_sources_unrecorded");
    desk.change("INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at) VALUES('treasury','w','p','treasury','Treasury','asset','BTC','2025');");
    let file = desk.base.path().join("export.json");
    let policy = "wpkh(0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798)";
    let write = |v: serde_json::Value| std::fs::write(&file, v.to_string()).unwrap();
    write(serde_json::json!({"descriptor":policy,"label":"PRIVATE_MARKER"}));
    let scope = serde_json::json!({"workspace_id":"w","profile_id":"p"});
    let args = serde_json::json!({"source_file":file,"expected_scope":scope});
    let result = desk.ask(KIND, &args.to_string());
    let Some(Value::List(accounts)) = get(data(&result), "accounts") else {
        panic!("missing public accounts")
    };
    assert_eq!(accounts.len(), 1);
    let account = &accounts[0];
    assert_eq!(get(account, "script").and_then(text), Some("P2WPKH"));
    let checked = get(account, "wallet_material").and_then(text).unwrap();
    assert!(checked.starts_with(&format!("{policy}#")));
    assert!(!format!("{result:?}").contains("PRIVATE_MARKER"));
    for bad in [
        serde_json::json!({"source_file":file}),
        serde_json::json!({"source_file":file,"expected_scope":{"profile_id":"other","workspace_id":"w"}}),
        serde_json::json!({"source_file":file,"expected_scope":scope,"wallet_material":policy}),
        serde_json::json!({"source_file":file,"expected_scope":scope,"network":"signet"}),
        serde_json::json!({"source_file":format!("{} ",file.display()),"expected_scope":scope}),
    ] {
        assert_eq!(kind_of(&desk.ask(KIND, &bad.to_string())), "error");
    }
    write(serde_json::json!({"descriptor":policy,"seed":"PRIVATE_MARKER"}));
    let refused = desk.ask(KIND, &args.to_string());
    assert_eq!(kind_of(&refused), "error");
    assert!(!format!("{refused:?}").contains("PRIVATE_MARKER"));
    let create = serde_json::json!({"kind":"descriptor","label":"Reviewed","chain":"bitcoin","network":get(data(&result),"network").and_then(text),"wallet_material":checked,"expected_scope":scope});
    let saved = desk.ask("ui.wallets.create", &create.to_string());
    data(&saved);
    assert!(!format!("{saved:?}").contains(policy));
}

#[test]
fn a_file_of_qr_frames_is_reviewed_and_a_refusal_carries_only_its_reason() {
    use serde_json::json;
    let desk = Desk::new("desktop_sources_unrecorded");
    let file = desk.base.path().join("frames.txt");
    let policy = "wpkh(0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798)";
    let hex: String = policy.bytes().map(|b| format!("{b:02X}")).collect();
    let (a, b) = hex.split_at(80);
    let args = json!({"source_file":file,"expected_scope":{"workspace_id":"w","profile_id":"p"}});
    let ask = |frames: &str| {
        std::fs::write(&file, frames).unwrap();
        desk.ask("ui.wallets.read_public_export", &args.to_string())
    };
    let reply = ask(&format!("B$HU0201{b}\nB$HU0200{a}\n"));
    let Some(Value::List(accounts)) = get(data(&reply), "accounts") else {
        panic!("missing accounts: {reply:?}")
    };
    let checked = get(&accounts[0], "wallet_material").and_then(text).unwrap();
    assert!(checked.starts_with(&format!("{policy}#")));

    let refused = ask(&format!("B$HU0200{a}"));
    assert_eq!(kind_of(&refused), "error");
    let refused = format!("{refused:?}");
    assert!(refused.contains("missing_frames") && !refused.contains(a));
}

const PUBLIC_ACCOUNT: &str = "xpub6CUGRUonZSQ4TWtTMmzXdrXDtypWKiKrhko4egpiMZbpiaQL2jkwSB1icqYh2cfDfVxdx4df189oLKnC5fSwqPfgyP3hooxujYzAu3fDVmz";

#[test]
fn core_receive_only_scope_survives_worker_review_preview_save_and_reload() {
    use serde_json::json;
    let desk = Desk::new("desktop_sources_unrecorded");
    desk.change("INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at) VALUES('treasury','w','p','treasury','Treasury','asset','BTC','2025');");
    let scope = json!({"workspace_id":"w","profile_id":"p"});
    let receive = format!("wpkh({PUBLIC_ACCOUNT}/0/*)");
    let change = format!("wpkh({PUBLIC_ACCOUNT}/1/*)");
    let single =
        json!({"descriptors":[{"desc":receive,"internal":false,"active":true}]}).to_string();
    let pair = json!([{"desc":receive},{"desc":change,"internal":true}]).to_string();
    for (label, input, count) in [
        ("Core receive", single, 1),
        ("Core pair", pair, 2),
        ("Plain", receive, 2),
    ] {
        let request = json!({"expected_scope":scope,"wallet_material":input});
        let reply = desk.ask("ui.wallets.read_public_export", &request.to_string());
        let Some(Value::List(accounts)) = get(data(&reply), "accounts") else {
            panic!("missing accounts")
        };
        let [account] = accounts.as_slice() else {
            panic!("expected one account")
        };
        let Some(Value::List(addresses)) = get(account, "addresses") else {
            panic!("missing addresses")
        };
        assert_eq!(addresses.len(), count);
        assert_eq!(get(&addresses[0], "branch").and_then(text), Some("receive"));
        let checked = get(account, "wallet_material").and_then(text).unwrap();
        let args = json!({"kind":"descriptor","label":label,"wallet_material":checked,"expected_scope":scope});
        if count == 1 {
            assert!(checked.starts_with('{'));
            for field in ["descriptor", "change_descriptor"] {
                let mut bad = args.clone();
                bad[field] = json!(change);
                for kind in ["ui.wallets.preview_descriptor", "ui.wallets.create"] {
                    assert_eq!(kind_of(&desk.ask(kind, &bad.to_string())), "error");
                }
            }
        }
        let preview = desk.ask("ui.wallets.preview_descriptor", &args.to_string());
        assert_eq!(
            get(data(&preview), "has_change_branch"),
            Some(&Value::Bool(count == 2))
        );
        data(&desk.ask("ui.wallets.create", &args.to_string()));
        let raw: String = desk
            .connection()
            .query_row(
                "SELECT config_json FROM wallets WHERE profile_id='p' AND label=?",
                [label],
                |row| row.get(0),
            )
            .unwrap();
        let cfg = serde_json::from_str(&raw).unwrap();
        let plan = kassiber_wallets::descriptors::load(&cfg)
            .ok()
            .flatten()
            .expect("saved policy");
        assert_eq!(plan.branches.len(), count);
        for (i, address) in addresses.iter().enumerate() {
            let derived = plan
                .derive(Some(i as u32), 0, 1)
                .ok()
                .expect("derived address");
            assert_eq!(
                derived[0]["address"].as_str(),
                get(address, "address").and_then(text)
            );
        }
    }
}

#[test]
fn public_review_shows_fixed_key_origins_with_or_without_derivation() {
    use serde_json::json;
    let desk = Desk::new("desktop_sources_unrecorded");
    let key = "0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798";
    for (origin, expected) in [
        ("[deadbeef]", vec!["deadbeef"]),
        ("[deadbeef/1/2]", vec!["deadbeef · m/1/2"]),
        ("", vec![]),
    ] {
        let args = json!({"expected_scope":{"workspace_id":"w","profile_id":"p"},"wallet_material":format!("wpkh({origin}{key})")});
        let reply = desk.ask("ui.wallets.read_public_export", &args.to_string());
        let Some(Value::List(accounts)) = get(data(&reply), "accounts") else {
            panic!("missing accounts")
        };
        let Some(Value::List(origins)) = get(&accounts[0], "origins") else {
            panic!("missing origins")
        };
        assert_eq!(
            origins.iter().filter_map(text).collect::<Vec<_>>(),
            expected
        );
    }
}

#[test]
fn cli_repairs_an_older_raw_bsms_in_place_and_refuses_a_different_plan() {
    use kassiber_wallets::descriptors::load;
    use serde_json::json;
    let desk = Desk::new("desktop_sources_unrecorded");
    let receive = format!("wpkh({PUBLIC_ACCOUNT}/0/*)");
    let template = receive.replace("/0/*", "/**");
    let original =
        json!({"descriptor":receive,"synthesize_change":false,"network":"main","chain":"bitcoin"});
    let plan = load(&original).ok().flatten().unwrap();
    let targets = plan.derive(Some(0), 0, 1).ok().unwrap();
    let address = targets[0]["address"].as_str().unwrap();
    let record = |paths: &str, first: &str| format!("BSMS 1.0\n{template}\n{paths}\n{first}");
    let stored =
        json!({"descriptor":record("/0/*","wrong-address"),"chain":"bitcoin","network":"main"});
    desk.connection().execute("INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('legacy','w','p','Legacy','descriptor',?,'2025')",[stored.to_string()]).unwrap();
    let read = || {
        let config: String = desk
            .connection()
            .query_row(
                "SELECT config_json FROM wallets WHERE id='legacy' AND profile_id='p'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        serde_json::from_str::<serde_json::Value>(&config).unwrap()
    };
    let get = desk.run(&["wallets", "get", "--wallet", "legacy"], &[]);
    assert!(get.status.success());
    let projection = String::from_utf8(get.stdout).unwrap();
    assert!(projection.contains("invalid"));
    assert!(!projection.contains(PUBLIC_ACCOUNT));
    let file = desk.base.path().join("repair.json");
    let update = |cfg: serde_json::Value| {
        std::fs::write(&file, cfg.to_string()).unwrap();
        desk.run(
            &[
                "wallets",
                "update",
                "--wallet",
                "legacy",
                "--config-file",
                file.to_str().unwrap(),
            ],
            &[],
        )
    };
    for cfg in [
        json!({"descriptor":stored["descriptor"],"descriptor_source":"bsms","legacy":true}),
        json!({"descriptor":record("/0/*,/1/*",address)}),
        json!({"descriptor":receive}),
        json!({"descriptor":receive.replace("/0/*","/2/*"),"synthesize_change":false}),
    ] {
        let refused = update(cfg);
        assert!(!refused.status.success());
        assert!(!String::from_utf8_lossy(&refused.stdout).contains(PUBLIC_ACCOUNT));
        assert_eq!(read(), stored);
    }
    let corrected = record("/0/*", address);
    let repaired = update(json!({"descriptor":corrected}));
    assert!(
        repaired.status.success(),
        "{}",
        String::from_utf8_lossy(&repaired.stderr)
    );
    assert!(!String::from_utf8_lossy(&repaired.stdout).contains(PUBLIC_ACCOUNT));
    let saved = read();
    assert_eq!(saved["descriptor"], corrected);
    let reloaded = load(&saved).ok().flatten().unwrap();
    assert_eq!(reloaded.fingerprint, plan.fingerprint);
    assert_eq!(reloaded.branches.len(), 1);
    assert!(desk
        .run(&["wallets", "get", "--wallet", "legacy"], &[])
        .status
        .success());
}
