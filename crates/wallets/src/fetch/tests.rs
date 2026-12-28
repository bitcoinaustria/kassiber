use super::*;
use crate::publication::testbook::{load, snapshot};
use kassiber_net::{Ledger, Offline};
use std::time::Duration;

fn book() -> Connection {
    let cases: Value = serde_json::from_str(include_str!(
        "../../tests/vectors/python_wallet_publication.json"
    ))
    .unwrap();
    load(&kassiber_pytext::loads(&cases["cases"][0]["before"].to_string()).unwrap())
}
fn backend(kind: &str) -> Value {
    json!({"name":"fixture","kind":kind,"url":if kind=="electrum"{"tcp://unresolvable.invalid:50001"}else{"http://unresolvable.invalid:80"}})
}
fn run(
    action: &Fetch,
    gate: &Gate,
    scope: &Scope,
    consent: Option<&FetchConsent>,
    cancel: &Cancellation,
) -> AppError {
    action
        .run(
            gate,
            scope,
            consent,
            Instant::now() + Duration::from_secs(1),
            cancel,
            100,
        )
        .unwrap_err()
}

#[test]
fn fetch_preflight_and_missing_foreign_revoked_consent_make_no_traffic_or_writes() {
    for (kind, url) in [
        ("electrum", "tcp://unresolvable.invalid:50001"),
        ("electrum", "ssl://unresolvable.invalid:50002"),
        ("electrum", "tcp://127.0.0.1:1"),
        ("electrum", "ssl://127.0.0.1:1"),
        ("esplora", "http://unresolvable.invalid:80"),
        ("esplora", "http://127.0.0.1:1"),
    ] {
        let conn = book();
        let before = snapshot(&conn);
        let ledger = Ledger::default();
        let gate = Gate::new(|| Offline::Online, ledger.clone());
        let mut backend = backend(kind);
        backend["url"] = json!(url);
        let action = Fetch::new(&conn, "p", "a", &backend, false, "fixture").unwrap();
        assert_eq!(snapshot(&conn), before);
        assert_eq!(
            run(
                &action,
                &gate,
                action.scope(),
                None,
                &Cancellation::default()
            )
            .code,
            "interaction_required"
        );
        let other = Fetch::new(&conn, "p", "a", &backend, false, "fixture").unwrap();
        let foreign = FetchConsent::explicit_trigger(&other);
        assert_eq!(
            run(
                &action,
                &gate,
                action.scope(),
                Some(&foreign),
                &Cancellation::default()
            )
            .code,
            "interaction_required"
        );
        let grant = FetchConsent::explicit_trigger(&action);
        grant.revoke();
        assert_eq!(
            run(
                &action,
                &gate,
                action.scope(),
                Some(&grant),
                &Cancellation::default()
            )
            .code,
            "interaction_required"
        );
        assert!(gate.attempts().records.is_empty());
        assert!(ledger.snapshot(0, 100).records.is_empty());
        assert_eq!(snapshot(&conn), before);
    }
}

#[test]
fn fetch_changed_scope_offline_and_cancelled_actions_make_no_traffic() {
    let conn = book();
    let action = Fetch::new(&conn, "p", "a", &backend("esplora"), false, "fixture").unwrap();
    let ledger = Ledger::default();
    let gate = Gate::new(|| Offline::Online, ledger.clone());
    for field in 0..5 {
        let mut scope = action.scope().clone();
        match field {
            0 => scope.database_instance.push('x'),
            1 => scope.profile_id.push('x'),
            2 => scope.wallet_id.push('x'),
            3 => scope.environment_id.push('x'),
            _ => scope.source_revision.push('x'),
        }
        let grant = FetchConsent::explicit_trigger(&action);
        assert_eq!(
            run(
                &action,
                &gate,
                &scope,
                Some(&grant),
                &Cancellation::default()
            )
            .code,
            "stale_context"
        );
        assert!(
            !grant.started.load(Ordering::SeqCst),
            "a stale scope must not consume the exact action's grant"
        );
        assert!(gate.attempts().records.is_empty());
    }
    let gate = Gate::new(|| Offline::Offline, ledger.clone());
    let grant = FetchConsent::explicit_trigger(&action);
    assert_eq!(
        run(
            &action,
            &gate,
            action.scope(),
            Some(&grant),
            &Cancellation::default()
        )
        .code,
        "network_egress_disabled"
    );
    let cancel = Cancellation::default();
    cancel.cancel();
    assert_eq!(
        run(&action, &gate, action.scope(), Some(&grant), &cancel).code,
        "cancelled"
    );
    assert!(gate.attempts().records.is_empty());
    assert!(ledger.snapshot(0, 100).records.is_empty());
}

#[test]
fn fetch_network_check_refuses_a_book_bound_after_preparation() {
    // The freshness runner checks this before every request instead of the
    // full revalidation, so a binding made mid-fetch must refuse on its own.
    let conn = book();
    let action = Fetch::new(&conn, "p", "a", &backend("electrum"), false, "fixture").unwrap();
    let kind: String = conn
        .query_row("SELECT kind FROM wallets WHERE id='a'", [], |row| {
            row.get(0)
        })
        .unwrap();
    action.check_network(&conn, &kind).unwrap();
    conn.execute("INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,acknowledgements_json,inventory_digest,created_at) VALUES('p','bound','main','[]','[]','fixed','fixed')",[]).unwrap();
    let before = snapshot(&conn);
    assert_eq!(
        action.check_network(&conn, &kind).unwrap_err().code,
        "stale_context"
    );
    assert_eq!(action.revalidate(&conn).unwrap_err().code, "stale_context");
    assert_eq!(snapshot(&conn), before);
}

#[test]
fn fetch_grant_revocation_reaches_every_protocol_stage() {
    let conn = book();
    let ledger = Ledger::default();
    let gate = Gate::new(|| Offline::Online, ledger.clone());
    let deadline = Instant::now() + Duration::from_secs(1);
    let cancel = Cancellation::default();
    let bdk = Fetch::new(&conn, "p", "a", &backend("electrum"), false, "fixture").unwrap();
    let grant = FetchConsent::explicit_trigger(&bdk);
    let Action::Bdk {
        action: execution, ..
    } = &bdk.observers[0].action
    else {
        panic!("Bitcoin Electrum uses BDK");
    };
    let inherited = ExecutionConsent::for_fetch(execution, grant.transport().unwrap());
    grant.revoke();
    assert!(
        matches!(execution.run(&gate,bdk.scope(),Some(&inherited),deadline,&cancel,100),Err(e) if e.code=="interaction_required")
    );
    let fetch = Fetch::new(&conn, "p", "a", &backend("esplora"), false, "fixture").unwrap();
    let grant = FetchConsent::explicit_trigger(&fetch);
    let discovery = fetch.compatibility.as_ref().unwrap();
    let inherited = DiscoveryConsent::for_fetch(discovery, grant.transport().unwrap());
    let acquisition = Acquisition::new_cached(
        fetch.scope().clone(),
        &fetch.backend,
        &[],
        "fixture",
        &json!({}),
        &json!({}),
        "main",
    )
    .unwrap();
    let acquired = AcquisitionConsent::for_fetch(&acquisition, grant.transport().unwrap());
    grant.revoke();
    assert_eq!(
        discovery
            .run(
                &gate,
                fetch.scope(),
                Some(&inherited),
                deadline,
                &cancel,
                |_| {}
            )
            .unwrap_err()
            .code,
        "interaction_required"
    );
    assert_eq!(
        acquisition
            .run(
                &gate,
                fetch.scope(),
                Some(&acquired),
                deadline,
                &cancel,
                |_| {}
            )
            .unwrap_err()
            .code,
        "interaction_required"
    );
    assert!(gate.attempts().records.is_empty());
    assert!(ledger.snapshot(0, 100).records.is_empty());
}

#[test]
fn fetch_grant_is_consumed_once_even_after_backend_failure() {
    let server = kassiber_net::test_support::FakeProvider::new("malformed").unwrap();
    let conn = book();
    let action = Fetch::new(
        &conn,
        "p",
        "a",
        &json!({"name":"fixture","kind":"esplora","url":server.base(),"batch_size":1}),
        false,
        "fixture",
    )
    .unwrap();
    let gate = Gate::new(|| Offline::Online, Ledger::default());
    let grant = FetchConsent::explicit_trigger(&action);
    assert_eq!(
        run(
            &action,
            &gate,
            action.scope(),
            Some(&grant),
            &Cancellation::default()
        )
        .code,
        "protocol_error"
    );
    let hits = server.requests().len();
    assert!(hits > 0);
    assert_eq!(
        run(
            &action,
            &gate,
            action.scope(),
            Some(&grant),
            &Cancellation::default()
        )
        .code,
        "interaction_required"
    );
    assert_eq!(server.requests().len(), hits);
}

#[test]
fn fetch_unsupported_routes_refuse_before_traffic_and_transactions() {
    let conn = book();
    let before = snapshot(&conn);
    let mut other = backend("esplora");
    other["name"] = json!("other");
    for config in [other, backend("custom")] {
        assert!(
            matches!(Fetch::new(&conn,"p","a",&config,false,"fixture"),Err(e) if e.code=="native_fallback_required")
        );
    }
    assert!(
        matches!(Fetch::new(&conn,"p","foreign",&backend("esplora"),false,"fixture"),Err(e) if e.code=="not_found")
    );
    assert_eq!(snapshot(&conn), before);
    conn.execute_batch("BEGIN").unwrap();
    assert!(
        matches!(Fetch::new(&conn,"p","a",&backend("esplora"),false,"fixture"),Err(e) if e.code=="observer_prepare_in_transaction")
    );
    conn.execute_batch("ROLLBACK").unwrap();
    // Another wallet in the profile is ownership evidence, not a refusal.
    conn.execute("INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('b','w','p','Other','descriptor','fixed')",[]).unwrap();
    let action = Fetch::new(&conn, "p", "a", &backend("esplora"), false, "fixture").unwrap();
    assert!(action.skip.is_none());
}

fn duplicate(conn: &Connection, label: &str) {
    conn.execute(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
         SELECT 'b','w','p',?,'descriptor',config_json,'fixed' FROM wallets WHERE id='a'",
        [label],
    )
    .unwrap();
}

#[test]
fn fetch_overlap_skip_makes_no_request_even_offline() {
    for kind in ["electrum", "esplora"] {
        let conn = book();
        duplicate(&conn, "Alpha");
        let before = snapshot(&conn);
        let ledger = Ledger::default();
        let gate = Gate::new(|| Offline::Offline, ledger.clone());
        let action = Fetch::new(&conn, "p", "a", &backend(kind), true, "fixture").unwrap();
        let targets = action.targets.len();
        assert_eq!(action.skip, Some(targets));
        let consent = FetchConsent::explicit_trigger(&action);
        action.check_permission(&gate, Some(&consent)).unwrap();
        let fetch = action
            .run(
                &gate,
                action.scope(),
                Some(&consent),
                Instant::now() + Duration::from_secs(1),
                &Cancellation::default(),
                100,
            )
            .unwrap();
        // The skip reports its own wall time, as Python's discovery does.
        let mut skip = fetch["skip_outcome"].clone();
        assert!(skip["elapsed_ms"].is_u64(), "{skip}");
        assert_eq!(skip["elapsed_ms"], fetch["elapsed_ms"]);
        skip["elapsed_ms"] = json!(0);
        assert_eq!(
            skip,
            json!({"wallet":"Cold","status":"skipped",
                "reason":"all sync targets are already covered by canonical wallet sources",
                "target_count":0,"filtered_overlap_targets":targets,"elapsed_ms":0,"force_full":true})
        );
        assert!(fetch["sync_state"].is_null());
        assert!(ledger.snapshot(0, 100).records.is_empty());
        assert_eq!(snapshot(&conn), before);
        // The grant is still single use.
        assert_eq!(
            run(
                &action,
                &gate,
                action.scope(),
                Some(&consent),
                &Cancellation::default()
            )
            .code,
            "interaction_required"
        );
        action.revalidate(&conn).unwrap();
    }
}

#[test]
fn fetch_trimmed_electrum_descriptor_takes_the_compatibility_route() {
    let conn = book();
    let action = Fetch::new(&conn, "p", "a", &backend("electrum"), false, "fixture").unwrap();
    assert_eq!((action.reason, action.observers.len()), ("", 1));
    let script = action.targets[1]["script_pubkey"]
        .as_str()
        .unwrap()
        .to_owned();
    conn.execute(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
        VALUES('b','w','p','Alpha','descriptor','{}','fixed')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,txid,vout,outpoint,asset,amount,chain,network,
         script_pubkey,confirmation_status,first_seen_at,last_seen_at) VALUES('u','w','p','b','t',0,'t:0','BTC',1,
         'bitcoin',?,?,'confirmed','fixed','fixed')",
        [action.network.clone(), script],
    )
    .unwrap();
    let before = snapshot(&conn);
    let ledger = Ledger::default();
    let gate = Gate::new(|| Offline::Offline, ledger.clone());
    // BDK scans whole descriptors: no observer is prepared, and the
    // compatibility observer discovers online. A transport reason wins.
    let trimmed = Fetch::new(&conn, "p", "a", &backend("electrum"), false, "fixture").unwrap();
    assert_eq!(trimmed.reason, "source_overlap_partial_descriptor");
    assert!(trimmed.observers.is_empty() && trimmed.compatibility.is_some());
    // Revalidation, which leaves the index out, keeps the prepared route.
    trimmed.revalidate(&conn).unwrap();
    let mut proxied = backend("electrum");
    proxied["proxy"] = json!("socks5h://127.0.0.1:9050");
    let proxied = Fetch::new(&conn, "p", "a", &proxied, false, "fixture").unwrap();
    assert_eq!(proxied.reason, "proxy_transport");
    let grant = FetchConsent::explicit_trigger(&trimmed);
    assert_eq!(
        run(
            &trimmed,
            &gate,
            trimmed.scope(),
            Some(&grant),
            &Cancellation::default()
        )
        .code,
        "network_egress_disabled"
    );
    assert!(ledger.snapshot(0, 100).records.is_empty());
    assert_eq!(snapshot(&conn), before);
    let esplora = Fetch::new(&conn, "p", "a", &backend("esplora"), false, "fixture").unwrap();
    assert_eq!(esplora.reason, "http_route_policy");
}

#[test]
fn electrum_compatibility_reasons_follow_python_order() {
    let conn = book();
    let reason = |extra: Value| {
        let mut config = backend("electrum");
        for (key, value) in extra.as_object().unwrap() {
            config[key] = value.clone();
        }
        let action = Fetch::new(&conn, "p", "a", &config, false, "fixture")
            .unwrap_or_else(|e| panic!("{extra}: {e:?}"));
        // A compatibility route prepares no BDK observer.
        assert_eq!(
            action.observers.is_empty(),
            !action.reason.is_empty(),
            "{extra}"
        );
        action.reason
    };
    for (extra, expected) in [
        (json!({}), ""),
        (json!({"timeout": 45, "insecure": true}), ""),
        (json!({"proxy": ""}), ""),
        (
            json!({"proxy": "socks5h://127.0.0.1:9050"}),
            "proxy_transport",
        ),
        (json!({"tor_proxy": "127.0.0.1:9050"}), "proxy_transport"),
        (
            json!({"config": {"proxy": "127.0.0.1:9050"}}),
            "proxy_transport",
        ),
        (json!({"url": "tcp://abc.onion:50001"}), "proxy_transport"),
        (json!({"url": "ABC.ONION:50001"}), "proxy_transport"),
        (json!({"url": "tcp://onion.example:50001"}), ""),
        (json!({"certificate": "/ca.pem"}), "custom_ca"),
        // A shipped certificate needs Kassiber's own client, as a configured one does.
        (json!({"url": "ssl://electrum.emzy.de:50002"}), "custom_ca"),
        (json!({"url": "tcp://electrum.emzy.de:50001"}), ""),
        (
            json!({"url": "ssl://electrum.emzy.de:50002", "insecure": true}),
            "",
        ),
        (
            json!({"certificate": "/ca.pem", "proxy": "127.0.0.1:9050"}),
            "proxy_transport",
        ),
    ] {
        assert_eq!(reason(extra.clone()), expected, "{extra}");
    }
}

#[test]
fn fetch_esplora_output_facts_preserve_exact_amounts_depth_and_unknowns() {
    let mut acquired = json!({"freshness_checkpoint":{"highest_used":{"0":2}},"scripts_changed":1,"scripts_unchanged":3,
        "transactions":{"a":{}},"esplora_history_complete":true,"observer_retracted_external_ids":["old"],"tip_height":12,
        "scripts":[{"target":{"address":"bc1-fixture","script_pubkey":"51","branch_label":"receive","branch_index":0,"address_index":2},
            "utxos":[{"txid":"a","vout":1,"value":2100000000000000u64,"status":{"confirmed":true,"block_height":10,"block_time":1700000000}}]}]});
    let meta = esplora_metadata(&acquired, "compatibility", "http_route_policy", &|| {
        esplora_outputs(&acquired, "main")
    })
    .unwrap();
    assert_eq!(
        meta,
        json!({"observer_route":"compatibility","observer_compatibility_reason":"http_route_policy",
        "freshness_checkpoint":{"highest_used":{"0":2}},"scripts_changed":1,"scripts_unchanged":3,"known_txids":1,
        "esplora_history_complete":true,"observer_retracted_external_ids":["old"],"utxos":[{
            "txid":"a","vout":1,"asset":"BTC","amount_sats":2100000000000000u64,"confirmation_status":"confirmed",
            "confirmations":3,"block_height":10,"block_time":"2023-11-14T22:13:20Z","chain":"bitcoin","network":"main",
            "address":"bc1-fixture","script_pubkey":"51","address_label":"receive #2","branch_label":"receive","branch_index":0,"address_index":2,
            "raw":{"source":"esplora_scripthash_utxo","confirmed":true}}]})
    );
    acquired["tip_height"] = Value::Null;
    assert_eq!(
        esplora_metadata(&acquired, "compatibility", "http_route_policy", &|| {
            esplora_outputs(&acquired, "main")
        })
        .unwrap()["utxos"][0]["confirmations"],
        Value::Null
    );
    acquired["scripts"][0]["utxos"][0]["status"] = json!({"confirmed":false});
    let meta = esplora_metadata(&acquired, "compatibility", "http_route_policy", &|| {
        esplora_outputs(&acquired, "test")
    })
    .unwrap();
    assert_eq!(meta["utxos"][0]["network"], "test");
    assert_eq!(meta["utxos"][0]["confirmation_status"], "mempool");
    assert_eq!(meta["utxos"][0]["block_height"], Value::Null);
    for invalid in [json!(1.1), json!(-1), Value::Null, json!("ambiguous")] {
        acquired["scripts"][0]["utxos"][0]["value"] = invalid;
        assert_eq!(
            esplora_metadata(&acquired, "compatibility", "http_route_policy", &|| {
                esplora_outputs(&acquired, "main")
            })
            .unwrap_err()
            .code,
            "protocol_error"
        );
    }
    acquired["scripts"][0]["utxos"] = Value::Null;
    assert_eq!(
        esplora_metadata(&acquired, "compatibility", "http_route_policy", &|| {
            esplora_outputs(&acquired, "main")
        })
        .unwrap_err()
        .code,
        "native_fallback_required"
    );
    acquired["scripts"] = json!([]);
    assert_eq!(
        esplora_metadata(&acquired, "compatibility", "http_route_policy", &|| {
            esplora_outputs(&acquired, "main")
        })
        .unwrap()["utxos"],
        json!([])
    );
}

#[test]
fn fetch_esplora_unchanged_cache_retains_no_inventory_claim() {
    let acquired = json!({"utxos_skipped_unchanged":true,"freshness_checkpoint":{"previous":true},
        "scripts_changed":0,"scripts_unchanged":6,"transactions":{},"esplora_history_complete":true,"observer_retracted_external_ids":[]});
    let meta = esplora_metadata(&acquired, "compatibility", "http_route_policy", &|| {
        esplora_outputs(&acquired, "main")
    })
    .unwrap();
    assert_eq!(meta["utxos_skipped_unchanged"], true);
    assert!(meta.get("utxos").is_none());
    assert_eq!(meta["known_txids"], 0);
    assert_eq!(
        meta["freshness_checkpoint"],
        acquired["freshness_checkpoint"]
    );
}

const LWK_DESCRIPTOR: &str = "ct(slip77(L5QrJcTEfb3mLzWWobx79wu3pLvHdKdqcPDsoqoU5RNn4RSE8gv3),elwpkh(xpub6Bm9M1SxZdzL3TxdNV8897FgtTLBgehR1wVNnMyJ5VLRK5n3tFqXxrCVnVQj4zooN4eFSkf6Sma84reWc5ZCXMxPbLXQs3BcaBdTd4YQa3B/<0;1>/*))";

fn liquid_book(extra: Value) -> Connection {
    let conn = book();
    let mut config = json!({"chain":"liquid","network":"liquidv1","descriptor":LWK_DESCRIPTOR,
        "gap_limit":3,"backend":"fixture"});
    config
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    for (key, value) in extra.as_object().unwrap() {
        if value.is_null() {
            config.as_object_mut().unwrap().remove(key);
        }
    }
    conn.execute(
        "UPDATE wallets SET config_json=? WHERE id='a'",
        [config.to_string()],
    )
    .unwrap();
    conn
}

#[test]
fn fetch_liquid_builds_one_lwk_observer_or_names_its_compatibility_route() {
    let conn = liquid_book(json!({}));
    let before = snapshot(&conn);
    let action = Fetch::new(&conn, "p", "a", &backend("electrum"), false, "fixture").unwrap();
    assert_eq!(action.observers.len(), 1);
    assert!(matches!(action.observers[0].action, Action::Lwk(_)));
    assert_eq!(action.observers[0].identity["observer_kind"], "lwk");
    assert_eq!(action.observers[0].identity["chain"], "liquid");
    assert_eq!(
        action.observers[0].identity["branch_keys"],
        json!(["receive", "change"])
    );
    assert_eq!(action.reason, "");
    assert_eq!(
        action.policy_asset,
        "6f0279e9ed041c3d710a9f57d0c02928416460c4b722ae3457a11eec381c526d"
    );
    assert_eq!(snapshot(&conn), before);
    // `lwk_compatibility_reason` selects Python's Liquid compatibility
    // observer, which prepares no LWK observer and discovers online.
    let route = |config: &Value| {
        let action = Fetch::new(&conn, "p", "a", config, false, "f").unwrap();
        assert!(action.observers.is_empty() && action.compatibility.is_some());
        action.reason
    };
    let mut timeout = backend("electrum");
    timeout["timeout"] = json!(5);
    assert_eq!(route(&timeout), "custom_timeout");
    let mut insecure = backend("electrum");
    insecure["url"] = json!("ssl://unresolvable.invalid:50002");
    insecure["insecure"] = json!("yes");
    assert_eq!(route(&insecure), "insecure_tls");
    assert_eq!(route(&backend("esplora")), "http_route_policy");
    let mut proxied = backend("electrum");
    proxied["proxy"] = json!("socks5h://127.0.0.1:9050");
    assert_eq!(route(&proxied), "proxy_transport");
    assert_eq!(snapshot(&conn), before);
    let mut chain = backend("electrum");
    chain["chain"] = json!("bitcoin");
    let error = Fetch::new(&conn, "p", "a", &chain, false, "f")
        .err()
        .unwrap();
    assert_eq!(
        error.message,
        "Backend 'fixture' is configured for bitcoin, but source refresh requires liquid"
    );
    let unnamed = liquid_book(json!({"backend": null}));
    let error = Fetch::new(&unnamed, "p", "a", &backend("electrum"), false, "f")
        .err()
        .unwrap();
    assert_eq!(
        error.message,
        "Liquid wallets must name a backend explicitly; no public Liquid default is built in"
    );
    let regtest = liquid_book(json!({"network":"elementsregtest","policy_asset":"lbtc"}));
    if let Ok(action) = Fetch::new(&regtest, "p", "a", &backend("electrum"), false, "f") {
        assert_eq!(
            action.policy_asset,
            "5ac9f65c0efcc4775e0baec4ec03abdde22473cd3cf33c0419ca290e0751b225"
        );
    }
}

#[test]
fn fetch_liquid_loads_versioned_values_and_revalidates_them() {
    let conn = liquid_book(json!({}));
    let id = observer_state::instance_id("a", "a", "descriptor:default");
    conn.execute(
        "INSERT INTO chain_observer_instances(id,workspace_id,profile_id,logical_wallet_id,source_wallet_id,
         source_key,observer_kind,chain,network,state_version,state_epoch,state_json,created_at,updated_at)
         VALUES(?,'w','p','a','a','descriptor:default','lwk','liquid','liquidv1',1,1,'{\"schema_version\":1}','t','t')",
        [&id],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO chain_observer_values(observer_id,namespace_version,key,value,updated_at) VALUES(?,2,'k',x'00','t')",
        [&id],
    )
    .unwrap();
    let error = Fetch::new(&conn, "p", "a", &backend("electrum"), false, "f")
        .err()
        .unwrap();
    assert_eq!(error.code, "observer_state_rebuild_required");
    // A forced rebuild never loads the opaque store.
    let forced = Fetch::new(&conn, "p", "a", &backend("electrum"), true, "f").unwrap();
    assert_eq!(forced.observers[0].values, Some(BTreeMap::new()));
    conn.execute("UPDATE chain_observer_values SET namespace_version=1", [])
        .unwrap();
    let action = Fetch::new(&conn, "p", "a", &backend("electrum"), false, "f").unwrap();
    assert_eq!(
        action.observers[0].values,
        Some(BTreeMap::from([("k".to_owned(), vec![0u8])]))
    );
    action.revalidate(&conn).unwrap();
    conn.execute("UPDATE chain_observer_values SET value=x'01'", [])
        .unwrap();
    assert_eq!(
        action.revalidate(&conn).err().unwrap().code,
        "stale_context"
    );
}

#[test]
fn esplora_compatibility_reasons_follow_python_order() {
    let reason = |extra: Value| {
        let mut backend = backend("esplora");
        for (key, value) in extra.as_object().unwrap() {
            backend[key] = value.clone();
        }
        esplora_reason(&backend).map_err(|e| e.message)
    };
    for (extra, expected) in [
        (json!({}), "http_route_policy"),
        (json!({"timeout": "30"}), "http_route_policy"),
        (json!({"timeout": " 30 "}), "http_route_policy"),
        (json!({"timeout": 45}), "custom_timeout"),
        (json!({"timeout": "30.0"}), "custom_timeout"),
        (json!({"timeout": "soon"}), "custom_timeout"),
        (json!({"token": "t", "timeout": 45}), "custom_http_auth"),
        (json!({"auth_header": "Basic x"}), "custom_http_auth"),
        (
            json!({"proxy": "127.0.0.1:9050", "token": "t"}),
            "proxy_transport",
        ),
        (json!({"url": "http://abc.onion./"}), "proxy_transport"),
        (
            json!({"url": "http://user@ABC.ONION:80/x"}),
            "proxy_transport",
        ),
        (json!({"url": "http://onion.example/"}), "http_route_policy"),
        (json!({"certificate": "/ca.pem", "proxy": "p"}), "custom_ca"),
        (
            json!({"insecure": "yes", "certificate": "/ca.pem"}),
            "insecure_tls",
        ),
        (json!({"insecure": false, "timeout": 45}), "custom_timeout"),
        (json!({"insecure": "", "timeout": 45}), "custom_timeout"),
        (json!({"config": {"timeout": 45}}), "http_route_policy"),
    ] {
        assert_eq!(reason(extra.clone()), Ok(expected), "{extra}");
    }
    assert_eq!(
        reason(json!({"insecure": "maybe"})),
        Err("Invalid boolean value: maybe".into())
    );
    // Esplora takes these natively; only Electrum's refuse.
    let conn = book();
    for extra in [
        json!({"timeout": 45}),
        json!({"proxy": "127.0.0.1:9050"}),
        json!({"token": "t"}),
    ] {
        let mut config = backend("esplora");
        for (key, value) in extra.as_object().unwrap() {
            config[key] = value.clone();
        }
        let action = Fetch::new(&conn, "p", "a", &config, false, "fixture").unwrap();
        assert_ne!(action.reason, "http_route_policy");
    }
}

#[test]
fn address_lists_prepare_their_targets_without_a_request() {
    let conn = book();
    let descriptor = Fetch::new(&conn, "p", "a", &backend("esplora"), false, "fixture").unwrap();
    let address = descriptor.targets[0]["address"]
        .as_str()
        .unwrap()
        .to_owned();
    let script = descriptor.targets[0]["script_pubkey"].clone();
    let set = |config: Value| {
        conn.execute(
            "UPDATE wallets SET config_json=? WHERE id='a'",
            [config.to_string()],
        )
        .unwrap();
    };
    set(json!({"addresses": [address, " ", address], "network": "main"}));
    let action = Fetch::new(&conn, "p", "a", &backend("esplora"), false, "fixture").unwrap();
    assert!(action.plan.is_none() && action.skip.is_none());
    assert_eq!(action.reason, "address_list");
    assert_eq!(
        action.targets,
        vec![
            json!({"chain":"bitcoin","network":"main","branch_index":0,"branch_label":"address",
            "address_index":0,"address":address,"unconfidential_address":null,"script_pubkey":script})
        ]
    );
    let refused = |config: Value, kind: &str| {
        set(config);
        Fetch::new(&conn, "p", "a", &backend(kind), false, "fixture")
            .err()
            .map(|e| (e.code, e.message))
            .unwrap()
    };
    // Python's compatibility Electrum observer serves address lists too.
    set(json!({"addresses": [address], "network": "main"}));
    let electrum = Fetch::new(&conn, "p", "a", &backend("electrum"), false, "fixture").unwrap();
    assert_eq!(
        (electrum.reason, electrum.targets.len()),
        ("address_list", 1)
    );
    assert_eq!(
        refused(json!({"addresses": [address], "chain": "liquid", "network": "liquidv1"}), "esplora"),
        ("app_error".into(), "Liquid live refresh currently requires descriptor-backed wallets so outputs can be unblinded locally".into())
    );
    assert_eq!(
        refused(json!({"addresses": ["not-an-address"]}), "esplora"),
        (
            "app_error".into(),
            "Invalid Bitcoin address: not-an-address".into()
        )
    );
    let mut regtest = backend("esplora");
    regtest["network"] = json!("regtest");
    set(json!({"addresses": [address], "network": "main"}));
    assert_eq!(
        Fetch::new(&conn, "p", "a", &regtest, false, "fixture")
            .err()
            .unwrap()
            .message,
        "Backend 'fixture' is configured for regtest, but source refresh requires main"
    );
}

fn header(time: u32) -> String {
    let mut header = [0u8; 80];
    header[68..72].copy_from_slice(&time.to_le_bytes());
    hex(&header)
}

#[test]
fn electrum_address_list_fetch_builds_python_records_and_outputs() {
    let conn = book();
    let descriptor = Fetch::new(&conn, "p", "a", &backend("esplora"), false, "fixture").unwrap();
    let address = descriptor.targets[0]["address"].clone();
    let script = descriptor.targets[0]["script_pubkey"]
        .as_str()
        .unwrap()
        .to_owned();
    conn.execute(
        "UPDATE wallets SET config_json=? WHERE id='a'",
        [json!({"addresses":[address],"network":"main","backend":"fixture"}).to_string()],
    )
    .unwrap();
    let tx = bitcoin::Transaction {
        version: bitcoin::transaction::Version::TWO,
        lock_time: bitcoin::absolute::LockTime::ZERO,
        input: vec![bitcoin::TxIn::default()],
        output: vec![bitcoin::TxOut {
            value: bitcoin::Amount::from_sat(10_000),
            script_pubkey: bitcoin::ScriptBuf::from_hex(&script).unwrap(),
        }],
    };
    let id = tx.compute_txid().to_string();
    let reply = |id: u64, v: Value| format!("{}\n", json!({"id":id,"result":v}));
    let block = header(1_700_000_000);
    // Histories, graphs, headers, and outputs over one connection. Because the
    // UTXO phase observes a newer tip (height 6 vs height 5), it fetches a fresh
    // height-3 header instead of reusing the earlier-phase cache.
    let server = kassiber_net::test_support::FakeElectrum::sessions(vec![vec![
        (1, reply(1, json!(["fixture", "1.6"]))),
        (1, reply(2, json!({"height":5,"hex":"00".repeat(80)}))),
        (1, reply(3, json!("status"))),
        (1, reply(4, json!([{"tx_hash":id,"height":3}]))),
        (
            1,
            reply(5, json!(bitcoin::consensus::encode::serialize_hex(&tx))),
        ),
        (1, reply(6, json!(block))),
        (1, reply(7, json!({"height":6,"hex":"00".repeat(80)}))),
        (
            1,
            reply(
                8,
                json!([{"tx_hash":id,"tx_pos":0,"value":10_000,"height":3}]),
            ),
        ),
        (1, reply(9, json!(block))),
    ]])
    .unwrap();
    let mut config = backend("electrum");
    config["url"] = json!(server.url());
    let action = Fetch::new(&conn, "p", "a", &config, false, "fixture").unwrap();
    let grant = FetchConsent::explicit_trigger(&action);
    let gate = Gate::new(|| Offline::Online, Ledger::default());
    let fetch = action
        .run(
            &gate,
            action.scope(),
            Some(&grant),
            Instant::now() + Duration::from_secs(10),
            &Cancellation::default(),
            100,
        )
        .unwrap();
    assert_eq!(server.requests().len(), 9);
    let meta = &fetch["adapter_meta"];
    assert_eq!(
        (
            &meta["observer_route"],
            &meta["observer_compatibility_reason"]
        ),
        (&json!("bitcoin_script"), &json!("address_list"))
    );
    assert_eq!(
        (
            &meta["transactions_fetched"],
            &meta["known_txids"],
            &meta["header_cache_hits"]
        ),
        (&json!(1), &json!(1), &json!(0))
    );
    assert_eq!(
        meta["freshness_checkpoint"]["electrum_headers"],
        json!({"3":1_700_000_000})
    );
    let utxo = &meta["utxos"][0];
    assert_eq!(
        (
            &utxo["txid"],
            &utxo["confirmations"],
            &utxo["block_time"],
            &utxo["address_label"]
        ),
        (
            &json!(id),
            &json!(4),
            &json!("2023-11-14T22:13:20Z"),
            &json!("address #0")
        )
    );
    assert_eq!(utxo["raw"]["source"], "electrum_scripthash_listunspent");
    let records = fetch["normalized_records"].as_array().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(
        (
            &records[0]["txid"],
            &records[0]["occurred_at"],
            &records[0]["direction"]
        ),
        (
            &json!(id),
            &json!("2023-11-14T22:13:20Z"),
            &json!("inbound")
        )
    );
    assert_eq!(fetch["sync_state"]["targets"].as_array().unwrap().len(), 1);
}

#[test]
fn stored_electrum_graphs_follow_python_selection() {
    let conn = book();
    let graph = json!({"_kassiber_electrum_graph":{"kind":"bitcoin_electrum","version":2},"vin":[],"vout":[]})
        .to_string();
    let hash = observer_state::graph_hash(&graph).unwrap();
    let insert = |id: &str, wallet: &str, kind: Option<&str>, kinds: &str, hash: &str| {
        conn.execute(
            "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,
             occurred_at,direction,asset,amount,fee,raw_json,created_at)
             VALUES(?,'w','p',?,?,?,?,'2025-01-01T00:00:00Z','inbound','BTC',1,0,?,'fixed')",
            kassiber_store::rusqlite::params![id, wallet, format!("x-{id}"), kind, format!("f-{id}"), graph],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO chain_observation_provenance(transaction_id,workspace_id,profile_id,wallet_id,authority_version,
             observer_ids_json,observer_kinds_json,chain,network,application_revision,graph_hash,quantity_hash,
             fee_attribution,observed_at,updated_at)
             VALUES(?,'w','p',?,1,'[]',?,'bitcoin','main','r',?,'q','exact','fixed','fixed')",
            kassiber_store::rusqlite::params![id, wallet, kinds, hash],
        )
        .unwrap();
    };
    conn.execute("INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('b','w','p','Other','descriptor','fixed')", []).unwrap();
    insert("t1", "a", Some("txid"), r#"["bdk","electrum"]"#, &hash);
    insert("t2", "a", Some("txid"), r#"["bdk"]"#, &hash);
    insert("t3", "a", Some("txid"), r#"["electrum"]"#, "stale");
    insert("t4", "a", None, r#"["electrum"]"#, &hash);
    insert("t5", "b", Some("txid"), r#"["electrum"]"#, &hash);
    let config = json!({"backend":"fixture"});
    // Only a stored Electrum backend of that exact name selects the cache.
    assert_eq!(stored_history(&conn, "p", "a", &config).unwrap(), json!({}));
    conn.execute(
        "INSERT INTO backends(name,kind,url,config_json,created_at,updated_at)
         VALUES('fixture',' Electrum ','tcp://unresolvable.invalid:50001','{}','fixed','fixed')",
        [],
    )
    .unwrap();
    assert_eq!(
        stored_history(&conn, "p", "a", &config).unwrap(),
        json!({"x-t1": graph})
    );
    assert_eq!(
        stored_history(&conn, "p", "a", &json!({"backend":"FIXTURE"})).unwrap(),
        json!({})
    );
    assert_eq!(
        stored_history(&conn, "p", "a", &json!({})).unwrap(),
        json!({})
    );
    // A forced fetch reads none; its repair keeps the original's cache.
    let action = Fetch::new(&conn, "p", "a", &backend("electrum"), false, "fixture").unwrap();
    assert_eq!(action.history, json!({"x-t1": graph}));
    assert_eq!(action.repair(&conn).unwrap().history, action.history);
    let forced = Fetch::new(&conn, "p", "a", &backend("electrum"), true, "fixture").unwrap();
    assert_eq!(forced.history, json!({}));
    conn.execute("UPDATE backends SET kind='esplora'", [])
        .unwrap();
    assert_eq!(stored_history(&conn, "p", "a", &config).unwrap(), json!({}));
}

/// `identities_for_wallet`'s BDK instances: a Samourai child observes under
/// its parent with its role key and `change_descriptor`'s branch keys, a
/// parent observes nothing, xpubs one instance per script type, descriptors
/// one default instance.
#[test]
fn bdk_identities_follow_python_source_keys() {
    let keys = |config: Value| -> Vec<(String, String, Option<Vec<String>>)> {
        bdk_identities("w", &config)
            .into_iter()
            .map(|i| (i.logical_wallet_id, i.source_key, i.branch_keys))
            .collect()
    };
    let child = json!({"role":"child","parent_wallet_id":" parent ","section":"postmix",
        "script_type":"p2wpkh","root_path":"m/84'/0'/2147483646'"});
    assert_eq!(
        keys(json!({"descriptor":"d","change_descriptor":"c","samourai":child})),
        [(
            "parent".into(),
            "samourai:postmix:p2wpkh:m/84'/0'/2147483646'".into(),
            Some(vec!["receive".into(), "change".into()])
        )]
    );
    assert_eq!(
        keys(json!({"descriptor":"d","samourai":{"role":"child"}})),
        [(
            "w".into(),
            "samourai:source:descriptor:account".into(),
            Some(vec!["receive".into()])
        )]
    );
    assert!(keys(json!({"descriptor":"d","samourai":{"role":" parent "}})).is_empty());
    // Another role, or metadata that is not an object, observes as usual.
    for samourai in [json!({"role":"other"}), json!("child")] {
        assert_eq!(
            keys(json!({"descriptor":"d","samourai":samourai})),
            [("w".into(), "descriptor:default".into(), None)]
        );
    }
    assert_eq!(
        keys(json!({"xpub":"x","script_types":[" P2WPKH ","p2tr","",null],"descriptor":"d"})),
        [
            ("w".into(), "xpub:p2tr".into(), None),
            ("w".into(), "xpub:p2wpkh".into(), None)
        ]
    );
    assert_eq!(
        keys(json!({"xpub":"x","script_types":[],"descriptor":"d"})),
        [("w".into(), "descriptor:default".into(), None)]
    );
    assert!(keys(json!({"xpub":"x","script_types":[]})).is_empty());
}

/// Bitcoin's block at the height of the 2026 split, which every mainnet Core
/// sync asks for after checking the tip.
const SPLIT_BLOCK: &str = "00000000000000000000d1e01392faa65ceeaed307f0a3159144b84146ff24ba";

/// A node on the chain that split off in 2026 calls itself `main`. It is
/// refused before Core creates a wallet, on every sync: a node can change
/// sides between two syncs. A node still below the split passes.
#[test]
fn core_sync_refuses_a_node_on_the_split_chain_before_touching_its_wallets() {
    let ok = |hash: &str| json!({"result": hash, "error": null, "id": null});
    let below = json!({"result": null, "error": {"code": -8, "message": "Block height out of range"}, "id": null});
    for (reply, refused) in [
        (ok(&"b".repeat(64)), true),
        (ok(SPLIT_BLOCK), false),
        (below, false),
    ] {
        let conn = book();
        conn.execute(
            "UPDATE wallets SET config_json=? WHERE id='a'",
            [json!({"addresses":["bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4"],"network":"main","backend":"fixture"}).to_string()],
        )
        .unwrap();
        let tip = json!({"result":{"chain":"main","blocks":100,"headers":100,
            "initialblockdownload":false},"error":null,"id":null});
        let server = kassiber_net::test_support::FakeProvider::replies(vec![
            (200, tip.to_string()),
            (200, reply.to_string()),
            (401, String::new()),
        ])
        .unwrap();
        let config = json!({"name":"fixture","kind":"bitcoinrpc","url":server.base(),
            "username":"u","password":"p","wallet":"w"});
        let action = Fetch::new(&conn, "p", "a", &config, false, "fixture").unwrap();
        let grant = FetchConsent::explicit_trigger(&action);
        let gate = Gate::new(|| Offline::Online, Ledger::default());
        // The provider only answers preflight, so an accepted node fails later.
        let error = action
            .run(
                &gate,
                action.scope(),
                Some(&grant),
                Instant::now() + Duration::from_secs(3),
                &Cancellation::default(),
                100,
            )
            .unwrap_err();
        assert_eq!(error.code == "backend_chain_split", refused, "{error}");
        let requests = server.requests();
        assert!(requests[0].contains("getblockchaininfo"));
        assert!(requests[1].contains("getblockhash") && requests[1].contains("961632"));
        if refused {
            assert_eq!(requests.len(), 2);
        } else {
            assert!(requests[2].contains("listwallets"));
        }
    }
}

/// A Core backend saved for one testnet that reaches a node on the other is
/// refused before Core watches anything or a record is published, in both
/// directions, including a change between initial sync and import.
#[test]
fn core_sync_refuses_a_node_on_another_testnet_before_publication() {
    let address = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
    for (wallet, node, at_import) in [
        ("test", "testnet4", "testnet4"),
        ("testnet4", "test", "test"),
        ("testnet4", "testnet4", "test"),
        ("testnet4", "testnet4", "testnet4"),
    ] {
        let conn = book();
        conn.execute(
            "UPDATE wallets SET config_json=? WHERE id='a'",
            [json!({"addresses":[address],"network":wallet,"backend":"fixture"}).to_string()],
        )
        .unwrap();
        let reply = |v: Value| {
            (
                200,
                json!({"result": v, "error": null, "id": null}).to_string(),
            )
        };
        let server = kassiber_net::test_support::FakeProvider::replies(vec![
            reply(json!({"chain": node, "blocks": 1, "headers": 1, "initialblockdownload": false, "pruned": false})),
            reply(json!(["w"])),
            reply(json!({"iswatchonly": false, "ismine": false})),
            reply(json!({"descriptor": format!("addr({address})#00000000")})),
            reply(json!({"chain": at_import, "blocks": 1, "headers": 1, "initialblockdownload": false, "pruned": false})),
            // A matching node goes on to import the address.
            reply(json!([{"success": true}])),
        ])
        .unwrap();
        let config = json!({"name":"fixture","kind":"bitcoinrpc","url":server.base(),
            "username":"u","password":"p","wallet":"w"});
        let action = Fetch::new(&conn, "p", "a", &config, false, "fixture").unwrap();
        let grant = FetchConsent::explicit_trigger(&action);
        let gate = Gate::new(|| Offline::Online, Ledger::default());
        let before = snapshot(&conn);
        let result = action.run(
            &gate,
            action.scope(),
            Some(&grant),
            Instant::now() + Duration::from_secs(10),
            &Cancellation::default(),
            100,
        );
        let methods: Vec<String> = server
            .requests()
            .iter()
            .filter_map(|r| {
                r.split("\"method\":\"")
                    .nth(1)?
                    .split('"')
                    .next()
                    .map(str::to_owned)
            })
            .collect();
        if wallet != node || wallet != at_import {
            let error = result.unwrap_err();
            assert_eq!(
                error.code, "backend_network_mismatch",
                "{wallet} on {node}: {} {methods:?}",
                error.message
            );
            if wallet != node {
                assert_eq!(methods, ["getblockchaininfo"], "{wallet} on {node}");
            } else {
                assert_eq!(
                    methods,
                    [
                        "getblockchaininfo",
                        "listwallets",
                        "getaddressinfo",
                        "getdescriptorinfo",
                        "getblockchaininfo"
                    ]
                );
            }
        } else {
            if let Err(error) = &result {
                assert_ne!(error.code, "backend_network_mismatch");
            }
            assert!(
                methods.iter().any(|m| m == "importdescriptors"),
                "{methods:?}"
            );
        }
        assert_eq!(
            snapshot(&conn),
            before,
            "{wallet} on {node}: nothing published"
        );
    }
}

#[test]
fn core_sync_waits_for_a_confirmed_tip_before_accessing_any_wallet() {
    let conn = book();
    conn.execute(
        "UPDATE wallets SET config_json=? WHERE id='a'",
        [
            json!({"addresses":["bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4"],
            "network":"main","backend":"fixture"})
            .to_string(),
        ],
    )
    .unwrap();
    for info in [
        json!({"chain":"main","blocks":100,"headers":100,"initialblockdownload":true}),
        json!({"chain":"main","blocks":99,"headers":100,"initialblockdownload":false}),
        json!({"chain":"main","blocks":100,"headers":100}),
        json!({"chain":"main","initialblockdownload":false}),
    ] {
        let server = kassiber_net::test_support::FakeProvider::replies(vec![(
            200,
            json!({"result":info,"error":null,"id":null}).to_string(),
        )])
        .unwrap();
        let config = json!({"name":"fixture","kind":"bitcoinrpc","url":server.base(),
            "username":"u","password":"p","wallet":"w"});
        let action = Fetch::new(&conn, "p", "a", &config, false, "fixture").unwrap();
        let gate = Gate::new(|| Offline::Online, Ledger::default());
        let before = snapshot(&conn);
        let error = action
            .run(
                &gate,
                action.scope(),
                Some(&FetchConsent::explicit_trigger(&action)),
                Instant::now() + Duration::from_secs(3),
                &Cancellation::default(),
                100,
            )
            .unwrap_err();
        assert_eq!(error.code, "bitcoinrpc_syncing", "{info}");
        assert!(error.retryable);
        assert_eq!(server.requests().len(), 1);
        assert!(server.requests()[0].contains("getblockchaininfo"));
        assert_eq!(snapshot(&conn), before);
    }
}

#[test]
fn esplora_compatibility_fetch_reuses_discovery_stats_and_skips_empty_and_spent_scripts() {
    let conn = book();
    let mut cfg: Value = serde_json::from_str(
        &conn
            .query_row("SELECT config_json FROM wallets WHERE id='a'", [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
    )
    .unwrap();
    cfg["gap_limit"] = json!(3);
    conn.execute(
        "UPDATE wallets SET config_json=? WHERE id='a'",
        [cfg.to_string()],
    )
    .unwrap();

    // Derive targets up front to know which scripthashes represent spent,
    // unspent, and empty scripts.
    let preview = Fetch::new(&conn, "p", "a", &backend("esplora"), false, "fixture").unwrap();
    let spent_script = preview.targets[0]["script_pubkey"]
        .as_str()
        .unwrap()
        .to_owned();
    let unspent_script = preview.targets[1]["script_pubkey"]
        .as_str()
        .unwrap()
        .to_owned();
    let spent_hash = crate::scan::esplora_query_hash(&spent_script).unwrap();
    let unspent_hash = crate::scan::esplora_query_hash(&unspent_script).unwrap();
    let tx_spent = "11".repeat(32);
    let tx_unspent = "22".repeat(32);
    let tip_hash = "aa".repeat(32);

    let spent_stats = json!({
        "chain_stats": {"tx_count": 1, "funded_txo_count": 1, "spent_txo_count": 1},
        "mempool_stats": {"tx_count": 0, "funded_txo_count": 0, "spent_txo_count": 0}
    });
    let unspent_stats = json!({
        "chain_stats": {"tx_count": 1, "funded_txo_count": 1, "spent_txo_count": 0},
        "mempool_stats": {"tx_count": 0, "funded_txo_count": 0, "spent_txo_count": 0}
    });
    let empty_stats = json!({
        "chain_stats": {"tx_count": 0, "funded_txo_count": 0, "spent_txo_count": 0},
        "mempool_stats": {"tx_count": 0, "funded_txo_count": 0, "spent_txo_count": 0}
    });
    let tx_spent_json = json!({
        "txid": tx_spent,
        "vin": [],
        "vout": [{"scriptpubkey": spent_script, "value": 5000}],
        "status": {"confirmed": true, "block_height": 100, "block_time": 1_700_000_000}
    });
    let tx_unspent_json = json!({
        "txid": tx_unspent,
        "vin": [],
        "vout": [{"scriptpubkey": unspent_script, "value": 8000}],
        "status": {"confirmed": true, "block_height": 101, "block_time": 1_700_000_600}
    });

    let recorded = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let recorded_req = recorded.clone();
    let spent_hash_c = spent_hash.clone();
    let unspent_hash_c = unspent_hash.clone();
    let tx_unspent_c = tx_unspent.clone();
    let server = kassiber_net::test_support::HandledProvider::start(move |req| {
        let target = req.target.clone();
        recorded_req.lock().unwrap().push(target.clone());
        match target.as_str() {
            "/blocks/tip/hash" => (200, tip_hash.clone()),
            "/blocks/tip/height" => (200, "105".into()),
            "/block-height/105" => (200, tip_hash.clone()),
            p if p == format!("/scripthash/{spent_hash_c}") => (200, spent_stats.to_string()),
            p if p == format!("/scripthash/{spent_hash_c}/txs/chain") => {
                (200, json!([tx_spent_json]).to_string())
            }
            p if p == format!("/scripthash/{unspent_hash_c}") => (200, unspent_stats.to_string()),
            p if p == format!("/scripthash/{unspent_hash_c}/txs/chain") => {
                (200, json!([tx_unspent_json]).to_string())
            }
            p if p == format!("/scripthash/{unspent_hash_c}/utxo") => (
                200,
                json!([{"txid": tx_unspent_c, "vout": 0, "value": 8000,
                        "status": {"confirmed": true, "block_height": 101, "block_time": 1_700_000_600}}])
                    .to_string(),
            ),
            p if p.starts_with("/scripthash/")
                && !p.ends_with("/utxo")
                && !p.contains("/txs/") =>
            {
                (200, empty_stats.to_string())
            }
            other => (404, format!("unexpected request: {other}")),
        }
    })
    .unwrap();

    let mut config = backend("esplora");
    config["url"] = json!(server.base());
    let action = Fetch::new(&conn, "p", "a", &config, false, "fixture").unwrap();
    let grant = FetchConsent::explicit_trigger(&action);
    let gate = Gate::new(|| Offline::Online, Ledger::default());
    let fetch = action
        .run(
            &gate,
            action.scope(),
            Some(&grant),
            Instant::now() + Duration::from_secs(10),
            &Cancellation::default(),
            100,
        )
        .unwrap();

    let reqs = recorded.lock().unwrap();
    // Discovery sampled the pre-scan tip hash and acquisition validated that
    // the tip remained unchanged before reusing discovery stats.
    assert_eq!(
        reqs.iter()
            .filter(|r| r.as_str() == "/blocks/tip/hash")
            .count(),
        2,
        "{reqs:?}"
    );
    // Neither script had mempool activity, so zero `/txs/mempool` calls were made.
    assert!(!reqs.iter().any(|r| r.contains("/txs/mempool")), "{reqs:?}");
    // Only the single unspent script queried `/utxo` (empty and fully spent
    // scripts skipped `/utxo` entirely).
    let utxo_reqs: Vec<_> = reqs.iter().filter(|r| r.ends_with("/utxo")).collect();
    assert_eq!(
        utxo_reqs,
        vec![&format!("/scripthash/{unspent_hash}/utxo")],
        "{reqs:?}"
    );
    // Empty scripts were fetched once during discovery and never re-queried
    // for `before`, `after`, `/txs/chain`, `/txs/mempool`, or `/utxo`.
    let mut empty_stats_counts = std::collections::HashMap::<String, usize>::new();
    for r in reqs.iter() {
        if let Some(h) = r.strip_prefix("/scripthash/") {
            if !h.contains('/') && h != spent_hash && h != unspent_hash {
                *empty_stats_counts.entry(h.to_owned()).or_default() += 1;
            }
        }
    }
    assert!(!empty_stats_counts.is_empty());
    assert!(
        empty_stats_counts.values().all(|&c| c == 1),
        "empty scripts should be queried once: {empty_stats_counts:?}"
    );
    // Both transactions and the 1 unspent UTXO are accurately normalized.
    assert_eq!(fetch["normalized_records"].as_array().unwrap().len(), 2);
    let utxos = fetch["adapter_meta"]["utxos"].as_array().unwrap();
    assert_eq!(utxos.len(), 1);
    assert_eq!(utxos[0]["txid"], tx_unspent);
}

#[test]
fn electrum_compatibility_fetch_reuses_connection_statuses_and_skips_null_utxos() {
    let conn = book();
    let mut cfg: Value = serde_json::from_str(
        &conn
            .query_row("SELECT config_json FROM wallets WHERE id='a'", [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
    )
    .unwrap();
    cfg["gap_limit"] = json!(2);
    conn.execute(
        "UPDATE wallets SET config_json=? WHERE id='a'",
        [cfg.to_string()],
    )
    .unwrap();

    let preview = Fetch::new(&conn, "p", "a", &backend("esplora"), false, "fixture").unwrap();
    let used_script = preview.targets[0]["script_pubkey"]
        .as_str()
        .unwrap()
        .to_owned();
    let overlapped_script = preview.targets[1]["script_pubkey"]
        .as_str()
        .unwrap()
        .to_owned();
    // Give another wallet ownership of one empty script so `a` takes the
    // Electrum compatibility route (`source_overlap_partial_descriptor`) over
    // plain loopback TCP.
    conn.execute(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
         VALUES('b','w','p','Alpha','descriptor','{\"chain\":\"bitcoin\"}','fixed')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,txid,vout,outpoint,asset,amount,chain,network,
         script_pubkey,confirmation_status,first_seen_at,last_seen_at) VALUES('u-ov','w','p','b','t',0,'t:0','BTC',1,
         'bitcoin','main',?,'confirmed','fixed','fixed')",
        [&overlapped_script],
    )
    .unwrap();
    let used_hash = crate::scan::script_hash(&used_script).unwrap();
    let tx = bitcoin::Transaction {
        version: bitcoin::transaction::Version::TWO,
        lock_time: bitcoin::absolute::LockTime::ZERO,
        input: vec![bitcoin::TxIn::default()],
        output: vec![bitcoin::TxOut {
            value: bitcoin::Amount::from_sat(12_000),
            script_pubkey: bitcoin::ScriptBuf::from_hex(&used_script).unwrap(),
        }],
    };
    let txid = tx.compute_txid().to_string();
    let raw_tx = bitcoin::consensus::encode::serialize_hex(&tx);
    let block = header(1_700_000_000);

    // One-branch descriptor with gap_limit=2 and index 0 used:
    // Discovery batch 1: indices 0, 1 (2 subscribes: idx 0 -> "st0", idx 1 -> null)
    // Discovery batch 2: index 2 (1 subscribe: idx 2 -> null; gap of 2 satisfied)
    // Total targets = 3 (indices 0, 1, 2).
    // Acquisition reuses the open connection, tip, and all 3 statuses:
    //   - 0 duplicate `scripthash.subscribe` calls
    //   - `get_history` only for index 0
    //   - `transaction.get` for txid
    //   - `block.header` for height 3
    //   - `headers.subscribe` for UTXO depth
    //   - `listunspent` ONLY for the 1 non-null script (0 for null scripts)
    //   - 0 duplicate `block.header` calls for UTXO height 3 (reused from headers cache)
    let reply = |id: u64, v: Value| format!("{}\n", json!({"id": id, "result": v}));

    // Count branches so the script matches the exact descriptor in `book()`.
    let branches = preview.plan.as_ref().unwrap().branches.len();
    let mut session = vec![
        (1, reply(1, json!(["fixture", "1.6"]))),
        // Pre-discovery tip anchor used to validate prefetched statuses.
        (1, reply(2, json!({"height": 5, "hex": "00".repeat(80)}))),
        // Branch 0 batch 1 (idx 0 used, idx 1 empty), batch 2 (idx 2, 3 empty).
        (
            2,
            format!("{}{}", reply(3, json!("st0")), reply(4, Value::Null)),
        ),
        (
            2,
            format!("{}{}", reply(5, Value::Null), reply(6, Value::Null)),
        ),
    ];
    let mut next_id = 7u64;
    for _ in 1..branches {
        // Each remaining empty branch probes `gap_limit = 2` scripts once.
        session.push((
            2,
            format!(
                "{}{}",
                reply(next_id, Value::Null),
                reply(next_id + 1, Value::Null)
            ),
        ));
        next_id += 2;
    }
    // Acquisition on the SAME single session (zero reconnects, zero re-subscribes),
    // validating that the live acquisition tip still matches the discovery anchor:
    session.push((
        1,
        reply(next_id, json!({"height": 5, "hex": "00".repeat(80)})),
    ));
    next_id += 1;
    session.push((1, reply(next_id, json!([{"tx_hash": txid, "height": 3}]))));
    next_id += 1;
    session.push((1, reply(next_id, json!(raw_tx))));
    next_id += 1;
    session.push((1, reply(next_id, json!(block))));
    next_id += 1;
    session.push((
        1,
        reply(next_id, json!({"height": 5, "hex": "00".repeat(80)})),
    ));
    next_id += 1;
    session.push((
        1,
        reply(
            next_id,
            json!([{"tx_hash": txid, "tx_pos": 0, "value": 12_000, "height": 3}]),
        ),
    ));

    let server = kassiber_net::test_support::FakeElectrum::sessions(vec![session]).unwrap();
    let mut config = backend("electrum");
    config["url"] = json!(server.url());
    config["batch_size"] = json!(2);
    let action = Fetch::new(&conn, "p", "a", &config, false, "fixture").unwrap();
    assert_eq!(action.reason, "source_overlap_partial_descriptor");
    let grant = FetchConsent::explicit_trigger(&action);
    let gate = Gate::new(|| Offline::Online, Ledger::default());
    let fetch = action
        .run(
            &gate,
            action.scope(),
            Some(&grant),
            Instant::now() + Duration::from_secs(10),
            &Cancellation::default(),
            100,
        )
        .unwrap();

    let reqs = server.requests();
    // Single TCP handshake (`server.version` sent once, never 3 times).
    assert_eq!(
        reqs.iter().filter(|r| r.contains("server.version")).count(),
        1,
        "{reqs:?}"
    );
    // `listunspent` was only sent for the single non-null script.
    let listunspent: Vec<_> = reqs
        .iter()
        .filter(|r| r.contains("blockchain.scripthash.listunspent"))
        .collect();
    assert_eq!(listunspent.len(), 1, "{listunspent:?}");
    assert!(listunspent[0].contains(&used_hash));
    // Height-3 block header was fetched once and reused for the confirmed UTXO.
    assert_eq!(
        reqs.iter()
            .filter(|r| r.contains("blockchain.block.header"))
            .count(),
        1,
        "{reqs:?}"
    );
    assert_eq!(fetch["normalized_records"].as_array().unwrap().len(), 1);
    assert_eq!(fetch["adapter_meta"]["utxos"].as_array().unwrap().len(), 1);
}

/// The dependency observer holds one receive and one change branch. A wallet
/// with a second key takes the route that reads its whole plan, so a payment
/// to that key is found.
#[test]
fn electrum_reads_every_key_of_a_wallet() {
    let conn = book();
    let account = "xpub6BgBgsespWvERF3LHQu6CnqdvfEvtMcQjYrcRzx53QJjSxarj2afYWcLteoGVky7D3UKDP9QyrLprQ3VCECoY49yfdDEHGCtMMj92pReUsQ";
    let mut config: Value = serde_json::from_str(
        &conn
            .query_row("SELECT config_json FROM wallets WHERE id='a'", [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
    )
    .unwrap();
    config["gap_limit"] = json!(2);
    config["more_keys"] = json!([{"descriptor": format!("tr({account}/<0;1>/*)")}]);
    conn.execute(
        "UPDATE wallets SET config_json=? WHERE id='a'",
        [config.to_string()],
    )
    .unwrap();
    let preview = Fetch::new(&conn, "p", "a", &backend("electrum"), false, "fixture").unwrap();
    assert_eq!(preview.reason, "several_keys");
    let labels = preview.plan.as_ref().unwrap().branches.iter();
    let labels: Vec<String> = labels.map(|b| b.label.clone()).collect();
    let used = labels.iter().position(|l| l == "key 2 receive").unwrap();
    let script = preview
        .targets
        .iter()
        .find(|t| t["branch_label"] == "key 2 receive")
        .unwrap()["script_pubkey"]
        .as_str()
        .unwrap()
        .to_owned();
    let tx = bitcoin::Transaction {
        version: bitcoin::transaction::Version::TWO,
        lock_time: bitcoin::absolute::LockTime::ZERO,
        input: vec![bitcoin::TxIn::default()],
        output: vec![bitcoin::TxOut {
            value: bitcoin::Amount::from_sat(12_000),
            script_pubkey: bitcoin::ScriptBuf::from_hex(&script).unwrap(),
        }],
    };
    let txid = tx.compute_txid().to_string();
    let mut id = 0u64;
    let mut reply = |values: &[Value]| {
        let lines: String = values
            .iter()
            .map(|value| {
                id += 1;
                format!("{}\n", json!({"id": id, "result": value}))
            })
            .collect();
        (values.len(), lines)
    };
    let tip = json!({"height": 5, "hex": "00".repeat(80)});
    let mut session = vec![
        reply(&[json!(["fixture", "1.6"])]),
        reply(std::slice::from_ref(&tip)),
    ];
    for branch in 0..labels.len() {
        if branch == used {
            session.push(reply(&[json!("st0"), Value::Null]));
        }
        session.push(reply(&[Value::Null, Value::Null]));
    }
    for answer in [
        tip.clone(),
        json!([{"tx_hash": txid, "height": 3}]),
        json!(bitcoin::consensus::encode::serialize_hex(&tx)),
        json!(header(1_700_000_000)),
        tip,
        json!([{"tx_hash": txid, "tx_pos": 0, "value": 12_000, "height": 3}]),
    ] {
        session.push(reply(&[answer]));
    }
    let server = kassiber_net::test_support::FakeElectrum::sessions(vec![session]).unwrap();
    let mut config = backend("electrum");
    config["url"] = json!(server.url());
    config["batch_size"] = json!(2);
    let action = Fetch::new(&conn, "p", "a", &config, false, "fixture").unwrap();
    let grant = FetchConsent::explicit_trigger(&action);
    let gate = Gate::new(|| Offline::Online, Ledger::default());
    let fetch = action
        .run(
            &gate,
            action.scope(),
            Some(&grant),
            Instant::now() + Duration::from_secs(10),
            &Cancellation::default(),
            100,
        )
        .unwrap();
    assert_eq!(fetch["normalized_records"].as_array().unwrap().len(), 1);
    assert_eq!(fetch["adapter_meta"]["utxos"][0]["txid"], json!(txid));
}

#[test]
fn core_rpc_sync_batches_tx_and_utxo_lookups_into_fewer_http_posts() {
    let conn = book();
    let address = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
    conn.execute(
        "UPDATE wallets SET config_json=? WHERE id='a'",
        [json!({"addresses": [address], "network": "main", "backend": "fixture"}).to_string()],
    )
    .unwrap();

    let script = address
        .parse::<bitcoin::Address<_>>()
        .unwrap()
        .assume_checked()
        .script_pubkey();
    let make_tx = |sats: u64, lock: u32| {
        let tx = bitcoin::Transaction {
            version: bitcoin::transaction::Version::TWO,
            lock_time: bitcoin::absolute::LockTime::from_height(lock).unwrap(),
            input: vec![bitcoin::TxIn::default()],
            output: vec![bitcoin::TxOut {
                value: bitcoin::Amount::from_sat(sats),
                script_pubkey: script.clone(),
            }],
        };
        (
            tx.compute_txid().to_string(),
            bitcoin::consensus::encode::serialize_hex(&tx),
        )
    };
    let (tx1, hex1) = make_tx(10_000, 1);
    let (tx2, hex2) = make_tx(20_000, 2);
    let (tx3, hex3) = make_tx(30_000, 3);
    let blk1 = "b1".repeat(32);
    let blk2 = "b2".repeat(32);

    let batch_sizes = std::sync::Arc::new(std::sync::Mutex::new(Vec::<(String, usize)>::new()));
    let batch_sizes_srv = batch_sizes.clone();
    let ibd = Arc::new(AtomicBool::new(false));
    let ibd_srv = ibd.clone();
    let tx1_c = tx1.clone();
    let tx2_c = tx2.clone();
    let tx3_c = tx3.clone();
    let blk1_c = blk1.clone();
    let blk2_c = blk2.clone();
    let server = kassiber_net::test_support::HandledProvider::start(move |req| {
        let payload: Value = serde_json::from_slice(&req.body).unwrap();
        let handle_one = |item: &Value| -> Value {
            let method = item["method"].as_str().unwrap_or("");
            let params = item["params"].as_array().cloned().unwrap_or_default();
            let result = match method {
                "listwallets" => json!(["w"]),
                "getaddressinfo" => json!({"iswatchonly": true, "ismine": false}),
                "getdescriptorinfo" => {
                    let desc = params[0].as_str().unwrap_or("");
                    json!({"descriptor": format!("{desc}#00000000")})
                }
                "getblockchaininfo" => {
                    json!({"chain": "main", "blocks": 105, "headers": 105, "pruned": false,
                        "initialblockdownload":ibd_srv.load(Ordering::Relaxed)})
                }
                "importdescriptors" => json!([{"success": true}]),
                "getbestblockhash" => json!(blk2_c),
                "listtransactions" => json!([
                    {"txid": tx1_c, "category": "receive", "address": address, "amount": 0.0001, "confirmations": 10, "blockheight": 100, "blockhash": blk1_c, "blocktime": 1_700_000_000},
                    {"txid": tx2_c, "category": "receive", "address": address, "amount": 0.0002, "confirmations": 9, "blockheight": 101, "blockhash": blk2_c, "blocktime": 1_700_000_600},
                    {"txid": tx3_c, "category": "receive", "address": address, "amount": 0.0003, "confirmations": 9, "blockheight": 101, "blockhash": blk2_c, "blocktime": 1_700_000_600}
                ]),
                "listsinceblock" => json!({
                    "transactions": [
                        {"txid": tx1_c, "category": "receive", "address": address, "amount": 0.0001, "confirmations": 10, "blockheight": 100, "blockhash": blk1_c, "blocktime": 1_700_000_000},
                        {"txid": tx2_c, "category": "receive", "address": address, "amount": 0.0002, "confirmations": 9, "blockheight": 101, "blockhash": blk2_c, "blocktime": 1_700_000_600},
                        {"txid": tx3_c, "category": "receive", "address": address, "amount": 0.0003, "confirmations": 9, "blockheight": 101, "blockhash": blk2_c, "blocktime": 1_700_000_600}
                    ],
                    "lastblock": blk2_c
                }),
                "gettransaction" => {
                    let id = params[0].as_str().unwrap();
                    let (hex, blk, height, time, btc) = if id == tx1_c {
                        (&hex1, &blk1_c, 100, 1_700_000_000, 0.0001)
                    } else if id == tx2_c {
                        (&hex2, &blk2_c, 101, 1_700_000_600, 0.0002)
                    } else {
                        (&hex3, &blk2_c, 101, 1_700_000_600, 0.0003)
                    };
                    json!({
                        "txid": id,
                        "hex": hex,
                        "decoded": {
                            "txid": id,
                            "vin": [{"txid": "cc".repeat(32), "vout": 0}],
                            "vout": [{
                                "n": 0,
                                "value": btc,
                                "scriptPubKey": {"hex": crate::fetch::hex(script.as_bytes())}
                            }]
                        },
                        "blockhash": blk,
                        "blockheight": height,
                        "blocktime": time,
                        "time": time,
                        "confirmations": 10,
                        "details": [{"category": "receive", "address": address, "amount": btc, "vout": 0}]
                    })
                }
                "listunspent" => json!([
                    {"txid": tx1_c, "vout": 0, "address": address, "scriptPubKey": hex(script.as_bytes()), "amount": 0.0001, "confirmations": 10, "spendable": false},
                    {"txid": tx2_c, "vout": 0, "address": address, "scriptPubKey": hex(script.as_bytes()), "amount": 0.0002, "confirmations": 9, "spendable": false},
                    {"txid": tx3_c, "vout": 0, "address": address, "scriptPubKey": hex(script.as_bytes()), "amount": 0.0003, "confirmations": 9, "spendable": false}
                ]),
                "getblockheader" => {
                    let h = params[0].as_str().unwrap();
                    if h == blk1_c {
                        json!({"height": 100, "time": 1_700_000_000})
                    } else {
                        json!({"height": 101, "time": 1_700_000_600})
                    }
                }
                "getblockhash" => json!(SPLIT_BLOCK),
                other => panic!("unexpected Core RPC method: {other}"),
            };
            json!({"id": item["id"], "result": result, "error": null})
        };
        if let Some(arr) = payload.as_array() {
            let first_method = arr[0]["method"].as_str().unwrap_or("").to_owned();
            batch_sizes_srv
                .lock()
                .unwrap()
                .push((first_method, arr.len()));
            let out: Vec<Value> = arr.iter().map(handle_one).collect();
            (200, Value::Array(out).to_string())
        } else {
            let method = payload["method"].as_str().unwrap_or("").to_owned();
            batch_sizes_srv.lock().unwrap().push((method, 1));
            (200, handle_one(&payload).to_string())
        }
    })
    .unwrap();

    let config = json!({
        "name": "fixture",
        "kind": "bitcoinrpc",
        "url": server.base(),
        "username": "u",
        "password": "p",
        "wallet": "w"
    });
    let mut action = Fetch::new(&conn, "p", "a", &config, false, "fixture").unwrap();
    let grant = FetchConsent::explicit_trigger(&action);
    let gate = Gate::new(|| Offline::Online, Ledger::default());
    let mut progress = Vec::new();
    let fetch = action
        .run_with_progress(
            &gate,
            action.scope(),
            Some(&grant),
            Instant::now() + Duration::from_secs(10),
            &Cancellation::default(),
            100,
            &mut |event| {
                progress.push(event);
                Ok(())
            },
        )
        .unwrap();

    let calls = batch_sizes.lock().unwrap();
    assert_eq!(
        progress[0],
        json!({"phase":"backend_fetch","observer":"bitcoin_core_rpc","status":"scanning"})
    );
    assert_eq!(progress[1]["status"], "history");
    assert_eq!(progress[2]["phase"], "decode_enrich");
    assert_eq!(progress[2]["processed"], 3);
    assert_eq!(progress[2]["total"], 3);
    assert_eq!(
        calls
            .iter()
            .filter(|(method, _)| method == "getblockchaininfo")
            .count(),
        2
    );
    // All 3 `gettransaction` calls went in ONE batched HTTP POST (no singleton
    // cache-miss fallbacks), and both unique `getblockheader` calls went in ONE
    // batched HTTP POST.
    let gettx_calls: Vec<_> = calls
        .iter()
        .filter(|(m, _)| m == "gettransaction")
        .cloned()
        .collect();
    assert_eq!(
        gettx_calls,
        vec![("gettransaction".to_owned(), 3)],
        "expected exactly one batched gettransaction(3): {calls:?}"
    );
    let header_calls: Vec<_> = calls
        .iter()
        .filter(|(m, _)| m == "getblockheader")
        .cloned()
        .collect();
    assert_eq!(
        header_calls,
        vec![("getblockheader".to_owned(), 2)],
        "expected exactly one batched getblockheader(2): {calls:?}"
    );
    let records = fetch["normalized_records"].as_array().unwrap();
    assert_eq!(records.len(), 3);
    for record in records {
        let raw: Value = serde_json::from_str(record["raw_json"].as_str().unwrap()).unwrap();
        assert_eq!(raw["source"], "bitcoinrpc_gettransaction");
        assert_eq!(raw["vout"].as_array().unwrap().len(), 1);
    }
    assert_eq!(fetch["adapter_meta"]["utxos"].as_array().unwrap().len(), 3);

    // A previous history attestation does not imply the backend is still ready.
    drop(calls);
    batch_sizes.lock().unwrap().clear();
    ibd.store(true, Ordering::Relaxed);
    action.checkpoint = fetch["adapter_meta"]["freshness_checkpoint"].clone();
    assert!(action.checkpoint["bitcoinrpc_history_attestation"].is_object());
    let before = snapshot(&conn);
    let error = action
        .run(
            &gate,
            action.scope(),
            Some(&FetchConsent::explicit_trigger(&action)),
            Instant::now() + Duration::from_secs(3),
            &Cancellation::default(),
            100,
        )
        .unwrap_err();
    assert_eq!(error.code, "bitcoinrpc_syncing");
    assert_eq!(
        *batch_sizes.lock().unwrap(),
        [("getblockchaininfo".to_owned(), 1)]
    );
    assert_eq!(snapshot(&conn), before);
}

#[test]
fn core_rpc_optional_batch_propagates_http_auth_failures() {
    for status in [401_u16, 403, 405] {
        let conn = book();
        let addr = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
        conn.execute(
            "UPDATE wallets SET config_json=? WHERE id='a'",
            [json!({"addresses": [addr], "network": "main", "backend": "fixture"}).to_string()],
        )
        .unwrap();
        let script = addr
            .parse::<bitcoin::Address<_>>()
            .unwrap()
            .assume_checked()
            .script_pubkey();
        let tx = bitcoin::Transaction {
            version: bitcoin::transaction::Version::TWO,
            lock_time: bitcoin::absolute::LockTime::from_height(1).unwrap(),
            input: vec![bitcoin::TxIn::default()],
            output: vec![bitcoin::TxOut {
                value: bitcoin::Amount::from_sat(100_000),
                script_pubkey: script,
            }],
        };
        let txid = tx.compute_txid().to_string();
        let raw_hex = bitcoin::consensus::encode::serialize_hex(&tx);
        let blk = "a".repeat(64);
        let decoded = json!({
            "txid": txid,
            "vin": [{"coinbase": "00"}],
            "vout": [{"n": 0, "value": 0.001, "scriptPubKey": {"address": addr, "hex": "0014751e76e8199196d454941c45d1b3a323f1433bd6"}}]
        });
        let server = kassiber_net::test_support::HandledProvider::start(move |req| {
            let payload: Value = serde_json::from_slice(&req.body).unwrap();
            let is_getblockheader = match &payload {
                Value::Array(arr) => arr.iter().any(|item| item["method"] == "getblockheader"),
                _ => payload["method"] == "getblockheader",
            };
            if is_getblockheader {
                return (status, "private response text".to_owned());
            }
            let handle_one = |item: &Value| -> Value {
                let id = item["id"].clone();
                let method = item["method"].as_str().unwrap_or("");
                let params = item["params"].as_array().cloned().unwrap_or_default();
                let result = match method {
                    "getblockchaininfo" => {
                        json!({"chain": "main", "blocks": 100, "headers": 100, "pruned": false, "initialblockdownload":false})
                    }
                    "getblockhash" => json!(SPLIT_BLOCK),
                    "getbestblockhash" => json!(blk),
                    "listwallets" => json!(["w"]),
                    "getwalletinfo" => json!({"descriptors": true, "private_keys_enabled": false}),
                    "listdescriptors" => json!({"descriptors": []}),
                    "getaddressinfo" => json!({"ismine": false, "iswatchonly": true}),
                    "getdescriptorinfo" => {
                        let desc = params[0].as_str().unwrap_or("");
                        json!({"descriptor": format!("{desc}#00000000")})
                    }
                    "importdescriptors" => json!([{"success": true}]),
                    "listtransactions" => json!([
                        {"txid": txid, "address": addr, "category": "receive", "amount": 0.001, "vout": 0, "confirmations": 5, "time": 1_700_000_000, "blocktime": 1_700_000_000, "blockhash": blk}
                    ]),
                    "listsinceblock" => json!({
                        "transactions": [
                            {"txid": txid, "address": addr, "category": "receive", "amount": 0.001, "vout": 0, "confirmations": 5, "time": 1_700_000_000, "blocktime": 1_700_000_000, "blockhash": blk}
                        ],
                        "lastblock": blk
                    }),
                    "gettransaction" => json!({
                        "txid": txid,
                        "confirmations": 5,
                        "time": 1_700_000_000,
                        "blocktime": 1_700_000_000,
                        "blockhash": blk,
                        "hex": raw_hex,
                        "decoded": decoded
                    }),
                    "listunspent" => json!([
                        {"txid": txid, "vout": 0, "address": addr, "amount": 0.001, "confirmations": 5, "safe": true}
                    ]),
                    _ => panic!("unexpected RPC method {method}"),
                };
                json!({"result": result, "error": null, "id": id})
            };
            if let Value::Array(arr) = payload {
                (200, Value::Array(arr.iter().map(handle_one).collect()).to_string())
            } else {
                (200, handle_one(&payload).to_string())
            }
        })
        .unwrap();

        let config = json!({
            "name": "fixture",
            "kind": "bitcoinrpc",
            "url": server.base(),
            "username": "u",
            "password": "p",
            "wallet": "w"
        });
        let action = Fetch::new(&conn, "p", "a", &config, false, "fixture").unwrap();
        let grant = FetchConsent::explicit_trigger(&action);
        let gate = Gate::new(|| Offline::Online, Ledger::default());
        let before = snapshot(&conn);
        let result = action.run(
            &gate,
            action.scope(),
            Some(&grant),
            Instant::now() + Duration::from_secs(10),
            &Cancellation::default(),
            100,
        );
        if status == 405 {
            // An unsupported optional method still permits a wallet sync.
            result.unwrap();
            continue;
        }
        let err = result.expect_err("an optional RPC cannot hide a rejected login");
        assert_eq!(err.code, "bitcoinrpc_auth");
        assert!(err.message.contains(&format!("HTTP {status} ")));
        assert!(!err.message.contains("private response text"));
        assert_eq!(snapshot(&conn), before);
    }
}
