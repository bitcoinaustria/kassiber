use super::*;

fn book() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    init_book(&conn);
    conn
}

fn init_book(conn: &Connection) {
    conn.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    let creation: Json =
        serde_json::from_str(include_str!("../../../store/fixtures/creation.json")).unwrap();
    for sql in creation["statements"].as_array().unwrap() {
        conn.execute_batch(sql.as_str().unwrap()).unwrap();
    }
    conn.execute_batch(
        "INSERT INTO workspaces(id,label,created_at) VALUES('ws','Workspace','2025-01-01');
         INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p','ws','Book','2025-01-01');
         INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('other','ws','Other','2025-01-01');",
    )
    .unwrap();
}

fn test_backends() -> kassiber_setup::backends::Config {
    kassiber_setup::backends::Config::load_with_env(
        std::path::Path::new("tests/fixtures/no-btcpay-credentials.env"),
        &Default::default(),
    )
    .unwrap()
}

fn setup_scope(backends: &kassiber_setup::backends::Config) -> crate::btcpay::setup::Scope<'_> {
    crate::btcpay::setup::Scope {
        workspace_id: "ws",
        profile_id: "p",
        profile_label: "Book",
        backends,
        server_url: None,
    }
}

fn wallet(conn: &Connection, profile: &str, id: &str, label: &str, kind: &str, config: &str) {
    conn.execute(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES(?,'ws',?,?,?,?,'2025-01-01')",
        params![id, profile, label, kind, config],
    )
    .unwrap();
}

fn records_only(conn: &Connection, store: &str, method: &str, label: Option<&str>) {
    conn.execute(
        "INSERT INTO btcpay_account_routes(id,workspace_id,profile_id,backend_name,store_id,payment_method_id,action,label,created_at,updated_at) \
         VALUES(?,'ws','p','shop-btcpay',?,?,'provenance_only',?,'2025-01-01','2025-01-01')",
        params![format!("{store}-{method}"), store, method, label],
    )
    .unwrap();
}

/// The owner's shape: one store pays on-chain into the user's multisig, Ark
/// into an imported Bark wallet, and Lightning into a payment ledger; a second
/// store shares the multisig and keeps LNURL as invoice records.
fn shop(conn: &Connection) {
    wallet(
        conn,
        "p",
        "ms",
        "Shop multisig",
        "descriptor",
        r#"{"backend":"fulcrum","btcpay_provenance":[
            {"backend":"Shop-BTCPay","store_id":"S1","payment_method_id":"BTC-CHAIN"},
            {"backend":"shop-btcpay","store_id":"S2","payment_method_id":"BTC-CHAIN"}]}"#,
    );
    wallet(
        conn,
        "p",
        "ark",
        "Shop - Bark store - BTC-ARK",
        "custom",
        r#"{"backend":"shop-btcpay","store_id":"S1","payment_method_id":"BTC-ARK","sync_source":"btcpay"}"#,
    );
    wallet(
        conn,
        "p",
        "ln",
        "Shop - Bark store - Lightning",
        "custom",
        r#"{"backend":"shop-btcpay","store_id":"S1","payment_method_id":"BTC-LN","payment_method_ids":["BTC-LN","BTC-LNURL"],"source_mode":"payments","sync_source":"btcpay"}"#,
    );
    records_only(conn, "S2", "BTC-LNURL", Some("Cafe"));
    // Not a store wallet, and a store wallet of another book.
    wallet(
        conn,
        "p",
        "cold",
        "Cold storage",
        "descriptor",
        r#"{"backend":"fulcrum"}"#,
    );
    wallet(
        conn,
        "other",
        "x",
        "Other - Elsewhere - BTC-CHAIN",
        "custom",
        r#"{"backend":"shop-btcpay","store_id":"S9","payment_method_id":"BTC-CHAIN","sync_source":"btcpay"}"#,
    );
}

#[test]
fn a_store_groups_the_wallets_it_pays_into_by_payment_method() {
    let conn = book();
    shop(&conn);
    let groups = groups(&conn, "p").unwrap();
    assert_eq!(groups.len(), 2);
    let bark = &groups[0];
    assert_eq!(bark.label.as_deref(), Some("Bark store"));
    assert_eq!(bark.label_source, Some("wallet_label"));
    assert_eq!(bark.key(), "btcpay:shop-btcpay:S1");
    let members: Vec<(&str, Role, Vec<&str>, usize)> = bark
        .wallets
        .iter()
        .map(|m| {
            (
                m.wallet_id.as_str(),
                m.role,
                m.payment_methods.iter().map(String::as_str).collect(),
                m.store_count,
            )
        })
        .collect();
    assert_eq!(
        members,
        vec![
            ("ms", Role::Mapped, vec!["BTC-CHAIN"], 2),
            ("ln", Role::PaymentLedger, vec!["BTC-LN", "BTC-LNURL"], 1),
            ("ark", Role::WalletSource, vec!["BTC-ARK"], 1),
        ]
    );
    assert!(bark.records_only.is_empty());
    let cafe = &groups[1];
    assert_eq!(cafe.label.as_deref(), Some("Cafe"));
    assert_eq!(cafe.label_source, Some("route"));
    assert_eq!(cafe.wallets.len(), 1);
    assert_eq!(cafe.wallets[0].wallet_id, "ms");
    assert_eq!(cafe.records_only, vec!["BTC-LNURL".to_owned()]);
}

#[test]
fn a_method_a_wallet_books_is_not_also_records_only() {
    let conn = book();
    shop(&conn);
    records_only(&conn, "S1", "BTC-LN", None);
    let groups = groups(&conn, "p").unwrap();
    assert!(groups[0].records_only.is_empty());
}

#[test]
fn the_report_lists_methods_with_their_rails() {
    let conn = book();
    shop(&conn);
    let report = report(&conn, "p").unwrap();
    let json: Json = serde_json::from_str(
        &kassiber_pyjson::dumps(&report, &kassiber_pyjson::Options::new()).unwrap(),
    )
    .unwrap();
    assert_eq!(json["summary"]["groups"], 2);
    assert_eq!(json["summary"]["backends"], 1);
    assert_eq!(json["summary"]["wallets"], 3);
    let ledger = &json["groups"][0]["wallets"][1];
    assert_eq!(ledger["role"], "payment_ledger");
    assert_eq!(ledger["payment_methods"][0]["rail"], "lightning");
    assert_eq!(ledger["payment_methods"][1]["settlement"], "lnurl");
    assert_eq!(
        json["groups"][0]["wallets"][2]["payment_methods"][0]["settlement"],
        "bark"
    );
    assert_eq!(json["groups"][1]["records_only"][0]["id"], "BTC-LNURL");
}

#[test]
fn a_lightning_node_linked_to_a_store_is_its_member_not_records_only() {
    let conn = book();
    shop(&conn);
    // The second store's LNURL, kept as invoice records, now settles in the
    // user's own node.
    wallet(
        &conn,
        "p",
        "lnd",
        "Cafe node",
        "lnd",
        r#"{"backend":"cafe-lnd","btcpay_lightning":[
            {"backend":"Shop-BTCPay","store_id":"S2","payment_method_id":"BTC-LNURL"}]}"#,
    );
    let groups = groups(&conn, "p").unwrap();
    let cafe = &groups[1];
    let members: Vec<(&str, Role, Vec<&str>)> = cafe
        .wallets
        .iter()
        .map(|m| {
            (
                m.wallet_id.as_str(),
                m.role,
                m.payment_methods.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    assert_eq!(
        members,
        vec![
            ("ms", Role::Mapped, vec!["BTC-CHAIN"]),
            ("lnd", Role::Mapped, vec!["BTC-LNURL"]),
        ]
    );
    assert!(cafe.records_only.is_empty());
    // The other store is unchanged.
    assert_eq!(groups[0].wallets.len(), 3);
}

#[test]
fn a_lightning_link_guards_the_whole_ledger_group_and_names_its_wallet() {
    use crate::btcpay::setup;
    let conn = book();
    wallet(
        &conn,
        "p",
        "lnd",
        "Cafe node",
        "lnd",
        r#"{"backend":"cafe-lnd","btcpay_lightning":[
            {"backend":"shop-btcpay","store_id":"S1","payment_method_id":"BTC-LN"}]}"#,
    );
    let routes = setup::existing_routes(&conn, "p", &["shop-btcpay".to_owned()]).unwrap();
    let mut linked: Vec<String> = routes
        .iter()
        .filter(|r| setup::field(r, "action") == &kassiber_envelope::s("lightning_wallet"))
        .map(|r| kassiber_envelope::py_str(setup::field(r, "payment_method_id")))
        .collect();
    linked.sort();
    // A ledger books BTC-LN and BTC-LNURL together, so a link to one stands for both.
    assert_eq!(linked, ["BTC-LN", "BTC-LNURL"]);
    assert_eq!(
        setup::lightning_link_owner(&conn, "p", "shop-btcpay", "S1").unwrap(),
        Some("Cafe node".to_owned())
    );
    assert_eq!(
        setup::lightning_link_owner(&conn, "p", "shop-btcpay", "S2").unwrap(),
        None
    );
}

#[test]
fn unsupported_plugin_does_not_change_lightning_setup() {
    use crate::btcpay::setup::{field, plan, routes_from_plan};
    use kassiber_chain::btcpay::{discovery::Inspection, normalize::normalize_payment_method};
    use kassiber_pyjson::PyStr;
    let methods = ["ARKADE", "BTC-LN", "BTC-LNURL"].map(|id| {
        normalize_payment_method(
            &PyStr::from("store"),
            &dict([("paymentMethodId", s(id)), ("enabled", Value::Bool(true))]),
        )
        .unwrap()
    });
    let inspection = Inspection {
        public: dict([
            ("payment_methods", Value::List(methods.into())),
            ("stores", Value::List(vec![dict([("id", s("store"))])])),
        ]),
        grant: Default::default(),
        previews: vec![],
    };
    let plan = plan(&book(), "p", &inspection, "shop", &test_backends(), None).unwrap();
    let routes = routes_from_plan(&plan, &[], true).unwrap();
    assert_eq!(routes.len(), 2, "{routes:?}");
    for route in routes {
        assert_ne!(field(&route, "payment_method_id"), &s("ARKADE"));
        assert_eq!(field(&route, "action"), &s("payment_ledger"));
    }
}

#[test]
fn btcpay_shared_history_alternatives_require_access_and_no_existing_mapping() {
    use crate::btcpay::setup::{field, plan, routes_from_plan};
    use kassiber_chain::btcpay::discovery::Inspection;
    let conn = book();
    let config = test_backends();
    // Deliberately discover the stores in a different order than their names.
    let stores = [("C", true), ("A", true), ("B", false), ("D", true)];
    let methods = stores.map(|(id, _)| {
        dict([
            ("store_id", s(id)),
            ("payment_method_id", s("BTC-CHAIN")),
            ("rail", s("onchain")),
            ("bitcoin_asset", Value::Bool(true)),
            ("sync_supported", Value::Bool(true)),
            ("wallet_fingerprint", s("preview")),
        ])
    });
    let inspection = Inspection {
        public: dict([
            ("payment_methods", Value::List(methods.into())),
            (
                "stores",
                Value::List(
                    stores
                        .map(|(id, access)| {
                            dict([
                                ("id", s(id)),
                                ("name", s(id)),
                                (
                                    "capabilities",
                                    dict([("wallet_history", Value::Bool(access))]),
                                ),
                            ])
                        })
                        .into(),
                ),
            ),
        ]),
        grant: Default::default(),
        previews: vec![],
    };
    let discover = || plan(&conn, "p", &inspection, "shop", &config, None).unwrap();
    let fresh = discover();
    let Value::List(methods) = field(&fresh, "payment_methods") else {
        panic!()
    };
    let priority = |i: usize| field(&methods[i], "shared_source_priority");
    assert_eq!(priority(0), &Value::Int(2.into()));
    assert_eq!(priority(1), &Value::Null);
    assert_eq!(priority(2), &Value::Null);
    assert_eq!(priority(3), &Value::Int(3.into()));
    let recommended = routes_from_plan(&fresh, &[], true).unwrap();
    for r in &recommended {
        let expected = if field(r, "store_id") == &s("A") {
            "wallet_source"
        } else {
            "provenance_only"
        };
        assert_eq!(field(r, "action"), &s(expected));
    }

    wallet(
        &conn,
        "p",
        "one",
        "Online",
        "descriptor",
        r#"{"btcpay_provenance":[{"backend":"shop","store_id":"D","payment_method_id":"BTC-CHAIN"}]}"#,
    );
    let mapped = discover();
    let Value::List(methods) = field(&mapped, "payment_methods") else {
        panic!()
    };
    assert!(methods
        .iter()
        .all(|m| field(m, "shared_source_priority") == &Value::Null));
    let recommended = routes_from_plan(&mapped, &[], true).unwrap();
    assert!(recommended
        .iter()
        .all(|r| field(r, "action") != &s("wallet_source")));
    assert_eq!(field(&recommended[3], "action"), &s("existing_wallet"));
}

#[test]
fn same_store_id_on_another_backend_does_not_bypass_the_fingerprint_check() {
    use crate::btcpay::setup;
    use kassiber_chain::btcpay::discovery::Inspection;
    let conn = book();
    wallet(
        &conn,
        "p",
        "one",
        "Online",
        "custom",
        r#"{"backend":"first","store_id":"same","sync_source":"btcpay","payment_method_id":"BTC-CHAIN","btcpay_wallet_fingerprint":"preview"}"#,
    );
    let config = test_backends();
    let route = dict([
        ("store_id", s("same")),
        ("payment_method_id", s("BTC-CHAIN")),
        ("action", s("wallet_source")),
        ("rail", s("onchain")),
        ("bitcoin_asset", Value::Bool(true)),
        ("sync_supported", Value::Bool(true)),
        ("wallet_fingerprint", s("preview")),
    ]);
    let inspection = Inspection {
        public: dict([
            ("payment_methods", Value::List(vec![route.clone()])),
            ("stores", Value::List(vec![dict([("id", s("same"))])])),
        ]),
        grant: Default::default(),
        previews: vec![],
    };
    for (backend, action) in [("first", "wallet_source"), ("second", "provenance_only")] {
        let plan = setup::plan(&conn, "p", &inspection, backend, &config, None).unwrap();
        let Value::List(methods) = setup::field(&plan, "payment_methods") else {
            panic!()
        };
        let field = |key| setup::field(&methods[0], key);
        assert_eq!(setup::field(field("recommendation"), "action"), &s(action));
        assert_eq!(
            setup::field(setup::field(field("actions"), "wallet_source"), "available"),
            &Value::Bool(backend == "first")
        );
        let applied = setup::validate_routes(
            &conn,
            "p",
            std::slice::from_ref(&route),
            backend,
            &config,
            None,
        );
        if backend == "first" {
            applied.unwrap()
        } else {
            assert_eq!(applied.unwrap_err().code, "conflict")
        }
    }

    // Older books could have both copies. Recommended setup must still
    // work for a new store, without deleting or resubmitting either copy.
    wallet(
        &conn,
        "p",
        "two",
        "Legacy",
        "custom",
        r#"{"backend":"second","store_id":"same","sync_source":"btcpay","payment_method_id":"BTC-CHAIN","btcpay_wallet_fingerprint":"preview"}"#,
    );
    let mut inspection = inspection;
    let mut new = route.clone();
    kassiber_envelope::set(&mut new, "store_id", s("new"));
    kassiber_envelope::set(&mut new, "wallet_fingerprint", s("different"));
    kassiber_envelope::set(
        &mut inspection.public,
        "payment_methods",
        Value::List(vec![route, new]),
    );
    kassiber_envelope::set(
        &mut inspection.public,
        "stores",
        Value::List(vec![dict([("id", s("same"))]), dict([("id", s("new"))])]),
    );
    let plan = setup::plan(&conn, "p", &inspection, "second", &config, None).unwrap();
    let recommended = setup::routes_from_plan(&plan, &[], true).unwrap();
    assert_eq!(recommended.len(), 1);
    assert_eq!(setup::field(&recommended[0], "store_id"), &s("new"));
    let forced = (
        ("same".into(), "BTC-CHAIN".into()),
        ("wallet_source".into(), None),
    );
    assert!(setup::routes_from_plan(&plan, &[forced], true).is_err());
}

#[test]
fn a_waiting_import_checks_fingerprints_after_the_other_writer_commits() {
    use crate::btcpay::setup;
    // SQLite calls the busy handler on the waiting thread. Have the other
    // connection commit exactly when this import asks for the writer lock.
    thread_local! {
        static FIRST: std::cell::Cell<Option<Connection>> = const { std::cell::Cell::new(None) };
    }
    let dir = std::env::temp_dir().join(format!("kassiber-btcpay-{:x}", getrandom::u64().unwrap()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("book.sqlite3");
    let first = Connection::open(&path).unwrap();
    first.execute_batch("PRAGMA journal_mode=WAL").unwrap();
    init_book(&first);
    first
        .execute_batch(
            "INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,created_at)
         VALUES('a','ws','p','treasury','Treasury','asset','2025-01-01')",
        )
        .unwrap();
    let mut second = Connection::open(&path).unwrap();
    let backends = test_backends();
    let scope = setup_scope(&backends);
    let routes = [dict([
        ("store_id", s("same")),
        ("payment_method_id", s("BTC-CHAIN")),
        ("action", s("wallet_source")),
        ("wallet_fingerprint", s("shared")),
    ])];
    first.execute_batch("BEGIN IMMEDIATE").unwrap();
    setup::apply_routes(&first, &scope, "west", &routes, "West").unwrap();
    // The preview on the other connection cannot see the uncommitted source.
    setup::validate_routes(&second, "p", &routes, "east", &backends, None).unwrap();
    FIRST.set(Some(first));
    second
        .busy_handler(Some(|_| {
            FIRST
                .take()
                .is_some_and(|db| db.execute_batch("COMMIT").is_ok())
        }))
        .unwrap();
    let error = setup::apply_routes(&second, &scope, "east", &routes, "East").unwrap_err();
    assert_eq!(error.code, "conflict");
    assert!(error.message.contains("already imported"));
    assert!(second.is_autocommit());
    assert_eq!(
        second
            .query_row("SELECT count(*) FROM wallets", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    drop(second);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn generated_names_avoid_reserved_and_previous_batches_but_explicit_names_conflict() {
    use crate::btcpay::setup;
    let conn = book();
    conn.execute_batch(
        "INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,created_at)
        VALUES('a','ws','p','treasury','Treasury','asset','2025-01-01')",
    )
    .unwrap();
    let backends = test_backends();
    let scope = setup_scope(&backends);
    for (action, method, rail) in [
        ("wallet_source", "BTC-CHAIN", "BTC-CHAIN"),
        ("payment_ledger", "BTC-LN", "Lightning"),
    ] {
        let route = |store: &str| {
            dict([
                ("store_id", s(store)),
                ("store_name", s("Donations (A)")),
                ("action", s(action)),
                ("payment_method_id", s(method)),
            ])
        };
        let label = format!("Shop - Donations (A) - {rail}");
        let mut explicit = route("A");
        kassiber_envelope::set(&mut explicit, "label", s(label));
        setup::apply_routes(
            &conn,
            &scope,
            "shop",
            &[route("0"), explicit.clone()],
            "Shop",
        )
        .unwrap();
        setup::apply_routes(&conn, &scope, "shop", &[route("C")], "Shop").unwrap();
        kassiber_envelope::set(&mut explicit, "store_id", s("D"));
        assert_eq!(
            setup::apply_routes(&conn, &scope, "shop", &[explicit], "Shop")
                .unwrap_err()
                .code,
            "conflict"
        );
    }
    assert_eq!(
        conn.query_row("SELECT COUNT(DISTINCT label) FROM wallets", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        6
    );
}

#[test]
fn unavailable_payouts_clear_the_count_and_failures_preserve_the_last_observation() {
    use kassiber_transactions::btcpay_records::record_store_sync;
    let conn = book();
    records_only(&conn, "store", "BTC-LN", Some("Online"));
    let count = || {
        let raw =
            kassiber_pyjson::dumps(&report(&conn, "p").unwrap(), &Default::default()).unwrap();
        serde_json::from_str::<Json>(&raw).unwrap()["groups"][0]["record_sync"]["payouts_seen"]
            .clone()
    };
    let success =
        |n| record_store_sync(&conn, "p", "shop-btcpay", "store", None, (Some(2), n)).unwrap();
    success(Some(4));
    record_store_sync(
        &conn,
        "p",
        "shop-btcpay",
        "store",
        Some(("offline", "")),
        (None, None),
    )
    .unwrap();
    assert_eq!(count(), 4);
    success(None);
    assert!(count().is_null());
    success(Some(0));
    assert_eq!(count(), 0);
}

#[test]
fn a_partial_discovery_updates_the_whole_store_but_keeps_other_servers_separate() {
    use crate::btcpay::setup;
    let conn = book();
    wallet(
        &conn,
        "p",
        "btc",
        "A",
        "custom",
        r#"{"btcpay_provenance":[
        {"backend":"west","store_id":"S","store_name":"Old"},
        {"backend":"east","store_id":"S","store_name":"Other"}]}"#,
    );
    wallet(&conn, "p", "liquid", "Z", "custom", "{}");
    conn.execute_batch(
        "INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,txid,vout,outpoint,asset,
         amount,chain,network,confirmation_status,first_seen_at,last_seen_at)
         VALUES('u','ws','p','btc','t',0,'t:0','BTC',1,'bitcoin','main','confirmed','fixed','fixed');
         INSERT INTO wallet_utxo_refreshes(wallet_id,workspace_id,profile_id,backend_name,
         backend_kind,chain,network,observed_count,active_count,last_seen_at)
         VALUES('btc','ws','p','node','electrum','bitcoin','main',1,1,'fixed');",
    ).unwrap();
    let backends = test_backends();
    let scope = setup_scope(&backends);
    let route = dict([
        ("store_id", s("S")),
        ("store_name", s("New")),
        ("action", s("existing_wallet")),
        ("wallet", s("liquid")),
        ("payment_method_id", s("LBTC-CHAIN")),
    ]);
    setup::apply_routes(&conn, &scope, "west", &[route], "Shop").unwrap();
    let inventory = || {
        conn.query_row(
            "SELECT count(*) FROM wallet_utxos JOIN wallet_utxo_refreshes USING(wallet_id)
         WHERE wallet_id='btc' AND amount=1 AND active_count=1",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    };
    assert_eq!(inventory(), 1);
    let groups = groups(&conn, "p").unwrap();
    assert_eq!(groups.len(), 2);
    for g in groups {
        assert_eq!(
            g.label.as_deref(),
            Some(if g.backend == "west" { "New" } else { "Other" })
        );
    }
    // A real change to the set of linked stores still resets inventory.
    let link = dict([
        ("store_id", s("second")),
        ("action", s("existing_wallet")),
        ("wallet", s("btc")),
        ("payment_method_id", s("BTC-CHAIN")),
    ]);
    setup::apply_routes(&conn, &scope, "west", &[link], "Shop").unwrap();
    assert_eq!(inventory(), 0);
}

#[test]
fn preferred_store_label_stays_generated_even_after_normalization() {
    use crate::btcpay::setup;
    let conn = book();
    conn.execute_batch(
        "INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,created_at)
        VALUES('a','ws','p','treasury','Treasury','asset','2025-01-01')",
    )
    .unwrap();
    wallet(
        &conn,
        "p",
        "old",
        "Shop - Donations (A) - Lightning",
        "custom",
        "{}",
    );
    let route = dict([
        ("store_id", s("A")),
        ("store_name", s("Donations")),
        ("store_label", s("Donations (A)")),
        ("action", s("payment_ledger")),
        ("payment_method_id", s("BTC-LN")),
    ]);
    let normalized = setup::normalize_routes(&Value::List(vec![route]), true).unwrap();
    let backends = test_backends();
    let scope = setup_scope(&backends);
    setup::apply_routes(&conn, &scope, "west", &normalized, "Shop").unwrap();
    assert_eq!(groups(&conn, "p").unwrap()[0].wallets.len(), 1);
}

#[test]
fn mapped_store_names_and_sync_details_are_backend_scoped() {
    use crate::btcpay::setup;
    let conn = book();
    wallet(
        &conn,
        "p",
        "ms",
        "Treasury",
        "custom",
        r#"{"btcpay_provenance":[{"backend":"first","store_id":"S1"}]}"#,
    );
    let backends = test_backends();
    let scope = setup_scope(&backends);
    for (backend, name) in [
        ("first", "Old"),
        ("second", "Tickets"),
        ("first", "Donations"),
    ] {
        let route = dict([
            ("action", s("existing_wallet")),
            ("wallet", s("Treasury")),
            ("store_id", s("S1")),
            ("store_name", s(name)),
            ("payment_method_id", s("BTC-CHAIN")),
        ]);
        setup::apply_routes(&conn, &scope, backend, &[route], "Org").unwrap();
    }
    conn.execute_batch("INSERT INTO btcpay_store_sync_states(profile_id,backend_name,store_id,last_success_at,last_error_code,last_error_message,invoices_seen,payouts_seen,updated_at)
        VALUES('p','first','S1','2025-01-03','bad','do not disclose',12,3,'2025-01-04')").unwrap();
    let raw = kassiber_pyjson::dumps(&report(&conn, "p").unwrap(), &Default::default()).unwrap();
    assert!(!raw.contains("do not disclose"));
    let data: Json = serde_json::from_str(&raw).unwrap();
    let groups = &data["groups"];
    assert_eq!(groups[0]["label"], "Donations");
    assert_eq!(groups[1]["label"], "Tickets");
    assert_eq!(groups[0]["wallets"][0]["store_count"], 2);
    assert_eq!(data["summary"]["wallets"], 1);
    assert_eq!(groups[0]["record_sync"]["invoices_seen"], 12);
    assert_eq!(groups[0]["record_sync"]["failed"], true);
    assert!(groups[1].get("record_sync").is_none());
    let config: String = conn
        .query_row("SELECT config_json FROM wallets WHERE id='ms'", [], |r| {
            r.get(0)
        })
        .unwrap();
    let config: Json = serde_json::from_str(&config).unwrap();
    let routes = crate::config::provenance(&config["btcpay_provenance"]).unwrap();
    assert_eq!(routes.as_array().unwrap().len(), 2);
    assert_eq!(routes[0]["store_name"], "Donations");
}
