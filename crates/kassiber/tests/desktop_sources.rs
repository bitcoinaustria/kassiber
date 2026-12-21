//! Source coverage kinds and the exchange attach path through the real
//! daemon (docs/reference/desktop.md#sources-live-sync-and-file-snapshots).

#![cfg(feature = "test-harness")]

mod support;

use kassiber_envelope::get;
use kassiber_pyjson::Value;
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
        r#"{"exchange": "coinbase", "wallet": "exchange", "api_key": "synthetic-key", "api_secret": "c3ludGhldGlj"}"#,
    );
    assert_eq!(kind_of(&wrong), "error");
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
