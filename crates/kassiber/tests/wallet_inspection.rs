//! Both desktop editions can inspect local evidence, without payment authority.
#![cfg(feature = "test-harness")]
mod support;
use serde_json::{json, Value};
use support::Desk;

#[test]
fn setup_distinguishes_unbound_books_from_stale_scope_without_changing_history() {
    let desk = Desk::with_seed("setup-network", None);
    // An existing wallet and its observed chain do not bind an older book.
    kassiber_wallets::draft::fixture::seed(&desk.connection(), false, None);
    desk.change("");
    let before = desk.tables();
    let lookup = |profile: &str| {
        let args =
            json!({"action":"network","expected_scope":{"workspace_id":"ws","profile_id":profile}});
        let reply = desk.ask("ui.wallets.configuration", &args.to_string());
        serde_json::from_str::<Value>(&kassiber_pyjson::dumps(&reply, &Default::default()).unwrap())
            .unwrap()
    };
    assert_eq!(lookup("p")["error"]["code"], "book_network_unbound");
    assert_eq!(lookup("other")["error"]["code"], "stale_context");
    assert_eq!(before, desk.tables());
}

#[test]
fn setup_offers_the_recorded_network_and_saves_only_after_the_binding() {
    let desk = Desk::with_seed("setup-binding", None);
    kassiber_wallets::draft::fixture::seed(&desk.connection(), false, None);
    desk.change("");
    let ask = |kind: &str, mut args: Value| -> Value {
        args["expected_scope"] = json!({"workspace_id":"ws","profile_id":"p"});
        let reply = desk.ask(kind, &args.to_string());
        serde_json::from_str(&kassiber_pyjson::dumps(&reply, &Default::default()).unwrap()).unwrap()
    };
    let before = desk.tables();
    let inventory = ask("ui.networks.inventory", json!({}));
    assert_eq!(inventory["data"]["environments"], json!(["signet"]));
    let recipe = json!({"environment":"signet","chain_instance_id":null,"declared_wallet_ids":[]});
    let plan = ask("ui.networks.plan", recipe.clone());
    assert_eq!(plan["data"]["can_apply"], true, "{plan}");

    let setup = |network: &str| {
        json!({"action":"preview","network":network,"script_type":"p2wpkh","required":1,"signers":[{
            "key":"tpubDDNRbZGvdA33cgpY5uy2mmphT7sK4uciRjcQScSd64S5KRyZDxHcPuzs24or84Hywugb2JbEEt2jWH8fduiN9cmZzkSj8sSSx6txXkhXyZs",
            "fingerprint":"3442193e","path":"m/84'/1'/0'","custom_path":false,"name":""}]})
    };
    let preview = ask("ui.wallets.configuration", setup("signet"));
    let receive = preview["data"]["receive"].as_str().unwrap_or_default();
    assert!(receive.starts_with("tb1q"), "{preview}");
    // A local regtest chain has no identity until Settings binds one.
    assert!(ask("ui.wallets.configuration", setup("regtest"))["error"].is_object());

    let create = json!({"action":"create","label":"Trezor","material":preview["data"]["material"],
        "setup":setup("signet"),"backend":""});
    let refused = ask("ui.wallets.configuration", create.clone());
    assert_eq!(
        refused["error"]["code"], "book_network_unbound",
        "{refused}"
    );
    assert_eq!(before, desk.tables());

    let mut bind = recipe;
    bind["plan_id"] = plan["data"]["plan_id"].clone();
    let bound = ask("ui.networks.bind", bind);
    assert_eq!(bound["data"]["environment"], "signet", "{bound}");
    let created = ask("ui.wallets.configuration", create);
    assert!(created["data"]["wallet"].is_string(), "{created}");
}

#[test]
fn existing_wallet_import_reviews_and_saves_offline_in_the_selected_book() {
    let desk = Desk::with_seed("public-import", None);
    kassiber_wallets::draft::fixture::seed(&desk.connection(), true, Some("signet"));
    desk.change("");
    let ask = |kind: &str, args: Value| -> Value {
        let reply = desk.ask(kind, &args.to_string());
        serde_json::from_str(&kassiber_pyjson::dumps(&reply, &Default::default()).unwrap()).unwrap()
    };
    let scope = json!({"workspace_id":"ws","profile_id":"p"});
    let material = "wpkh([3442193e/84'/1'/0']tpubDDNRbZGvdA33cgpY5uy2mmphT7sK4uciRjcQScSd64S5KRyZDxHcPuzs24or84Hywugb2JbEEt2jWH8fduiN9cmZzkSj8sSSx6txXkhXyZs/<0;1>/*)#hvc6s07u";
    let args = json!({"action":"import_preview","wallet_material":material,"expected_scope":scope});
    let before = desk.tables();
    let preview = ask("ui.wallets.configuration", args);
    assert_eq!(preview["data"]["network"], "signet", "{preview}");
    assert_eq!(
        preview["data"]["addresses"][0]["origins"][0]["fingerprint"],
        "3442193e"
    );
    assert_eq!(desk.tables(), before);
    let created = ask(
        "ui.wallets.create",
        json!({
            "kind":"descriptor","label":"Public import","chain":"bitcoin","network":preview["data"]["network"],
            "gap_limit":40,"wallet_material":material,"expected_scope":scope
        }),
    );
    assert!(created["data"].is_object(), "{created}");
    assert!(!created.to_string().contains("tpubDDNR"));
    let config: String = desk
        .connection()
        .query_row(
            "SELECT config_json FROM wallets WHERE label='Public import'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let saved: Value = serde_json::from_str(&config).unwrap();
    assert_eq!(saved["network"], "signet");
    assert!(saved
        .get("backend")
        .is_none_or(|b| b.as_str().unwrap_or_default().is_empty()));
}

#[test]
fn inspection_is_scoped_and_excludes_payment_and_setup_operations() {
    let desk = Desk::with_seed("inspection", None);
    let seed = kassiber_wallets::draft::fixture::seed(&desk.connection(), true, Some("signet"));
    desk.setup(&[("ui.backends.create", r#"{"name":"testserver","kind":"electrum","network":"signet","url":"ssl://electrum.example:50002"}"#)]);
    desk.change("");
    let ask = |kind: &str, args: &Value| -> Value {
        let reply = desk.ask(kind, &args.to_string());
        serde_json::from_str(&kassiber_pyjson::dumps(&reply, &Default::default()).unwrap()).unwrap()
    };
    let inspect = |v: &Value| ask("ui.wallets.inspection", v);
    let txid = "c1".repeat(32);
    desk.connection().execute("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,occurred_at,
        direction,asset,amount,fee,created_at) VALUES('payment','ws','p','w',?1,'txid','receipt','2026','outbound','BTC',100000000,4000,'2026')",
        [&txid]).unwrap();
    let mut args = json!({"wallet":"w","action":"summary"});
    assert_eq!(inspect(&args)["error"]["code"], "validation");
    args["expected_scope"] = json!({"workspace_id":"ws","profile_id":"other"});
    assert_eq!(inspect(&args)["error"]["code"], "stale_context");
    args["expected_scope"]["profile_id"] = json!("p");
    for mut action in [
        json!({"action":"transaction","row":"payment","txid":txid}),
        json!({"action":"transaction_hex","row":"payment","txid":txid}),
        json!({"action":"statuses","wallet":"w","rows":["payment"]}),
        json!({"action":"transactions","wallet":"w"}),
    ] {
        assert_eq!(inspect(&action)["error"]["code"], "validation");
        action["expected_scope"] = json!({"workspace_id":"ws","profile_id":"other"});
        assert_eq!(inspect(&action)["error"]["code"], "stale_context");
        action["expected_scope"] = args["expected_scope"].clone();
        let reply = inspect(&action);
        let data = &reply["data"];
        assert!(data.is_object(), "{reply}");
        for key in [
            "psbt",
            "proposal",
            "queued",
            "signers",
            "descriptor",
            "material",
        ] {
            assert!(data.get(key).is_none());
        }
        match action["action"].as_str().unwrap() {
            "transaction" => {
                assert_eq!(data["supported"], true);
                assert_eq!(data["required"], 2);
                assert_eq!(data["total"], 3);
                assert_eq!(data["events"], json!([]));
                assert!(data.get("names").is_none());
                assert!(data.get("identity").is_none());
                let mut verify = action.clone();
                verify["action"] = json!("verify_transaction");
                verify["wallet"] = json!("w");
                verify["policy"] = data["policy"].clone();
                assert!(
                    inspect(&verify)["error"].is_object(),
                    "no observed transaction with this txid"
                );
            }
            "transaction_hex" => assert_eq!(data, &json!({"supported":false})),
            "statuses" => assert_eq!(data, &json!({"wallet":"w","rows":{}})),
            _ => assert_eq!(data["events"], json!([])),
        }
        action["proposal"] = json!({});
        assert!(inspect(&action)["error"].is_object());
    }
    let incoming = seed["outpoint"]
        .as_str()
        .unwrap()
        .split_once(':')
        .unwrap()
        .0;
    desk.connection().execute("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,occurred_at,
        direction,asset,amount,fee,created_at) VALUES('deposit','ws','p','w',?1,'txid','incoming','2026','inbound','BTC',100000000,0,'2026')",
        [incoming]).unwrap();
    let mut request = json!({"expected_scope":args["expected_scope"],"action":"transaction_hex","row":"deposit","txid":incoming});
    let reply = inspect(&request);
    assert_eq!(reply["data"]["txid"], incoming, "{reply}");
    assert_eq!(reply["data"]["network"], "signet");
    assert!(reply["data"]["transaction_hex"].is_string());
    // The test daemon has egress disabled. Pausing sync cannot hide the
    // already stored BDK bytes, even when the desktop allows a lookup.
    desk.change("UPDATE freshness_source_states SET paused=1 WHERE source_key='onchain_wallet:w'");
    let mut expanded = request.clone();
    expanded["lookup"] = json!("wallet_electrum");
    assert_eq!(inspect(&expanded)["data"], reply["data"]);
    desk.change("UPDATE freshness_source_states SET paused=0 WHERE source_key='onchain_wallet:w'");
    request["row"] = json!("payment");
    assert_eq!(inspect(&request)["data"], json!({"supported":false}));
    let setup = "ui.wallets.configuration";
    assert!(ask(setup, &json!({"action":"network"}))["error"].is_object());
    let scope = args["expected_scope"].clone();
    assert_eq!(
        ask(setup, &json!({"action":"network","expected_scope":scope}))["data"]["network"],
        "signet"
    );
    for action in ["queue", "sign", "broadcast", "resume", "discard", "display"] {
        assert!(ask(
            setup,
            &json!({"wallet":"w","action":action,"expected_scope":scope})
        )["error"]
            .is_object());
    }
    assert!(ask(
        setup,
        &json!({"action":"preview","wallet":"w","expected_scope":scope})
    )["error"]
        .is_object());
    let watch = "ui.wallets.watch";
    assert_eq!(
        ask(watch, &json!({"action":"catalog"}))["error"]["code"],
        "validation"
    );
    let list = ask(watch, &json!({"action":"catalog","expected_scope":scope}));
    let target = &list["data"]["wallets"][0];
    assert_eq!(target["id"], "w", "{list}");
    assert_eq!(target["backend"], "testserver");
    assert_eq!(target.as_object().unwrap().len(), 3);
    assert!(ask(
        watch,
        &json!({"action":"start","wallet":"w","binding":target["binding"],"expected_scope":scope})
    )["error"]
        .is_object());
    assert_eq!(
        ask(
            "ui.wallets.sync",
            &json!({"wallet":"w","process_journals":false,"watch_binding":"stale","expected_scope":scope})
        )["error"]["code"],
        "stale_context"
    );
    let before = desk.tables();
    let summary = inspect(&args);
    assert_eq!(summary["data"]["required"], 2, "{summary}");
    for key in [
        "queued",
        "descriptor",
        "psbt",
        "accounts",
        "material",
        "names",
        "fingerprints",
    ] {
        assert!(summary["data"].get(key).is_none());
    }
    for action in [
        "create",
        "queue",
        "resume",
        "discard",
        "export",
        "output_descriptor",
        "sign",
        "broadcast",
    ] {
        args["action"] = json!(action);
        assert!(inspect(&args)["error"].is_object(), "{action}");
    }
    args["action"] = json!("list");
    let roster = inspect(&args);
    let cfg = ask(
        setup,
        &json!({"wallet":"w","action":"export","policy":roster["data"]["policy"],"expected_scope":scope}),
    );
    assert!(cfg["data"]["combined"].is_string());
    let descriptor_kind = "ui.wallets.output_descriptor";
    let mut public = json!({"wallet":"w"});
    assert_eq!(ask(descriptor_kind, &public)["error"]["code"], "validation");
    public["expected_scope"] = scope.clone();
    let result = ask(descriptor_kind, &public);
    let account = inspect(&json!({"wallet":"w","action":"transactions","expected_scope":scope}))
        ["data"]["identity"]
        .clone();
    assert_eq!(account["account"].as_str().unwrap().len(), 64);
    assert_eq!(account["keys"].as_object().unwrap().len(), 3);
    assert_eq!(
        result["data"],
        json!({"wallet":"w","account_id":account["account"],"policy_id":roster["data"]["policy"],"descriptor":cfg["data"]["combined"].as_str().unwrap().trim()})
    );
    public["material"] = json!("unexpected");
    assert!(ask(descriptor_kind, &public)["error"].is_object());
    assert!(cfg["data"]["bsms"].is_string());
    let rows: Value = serde_json::from_str(cfg["data"]["core"].as_str().unwrap()).unwrap();
    let accounts = ask(
        setup,
        &json!({"action":"accounts","descriptors":rows,"expected_scope":scope}),
    );
    assert_eq!(accounts["data"]["accounts"].as_array().unwrap().len(), 1);
    assert!(ask(
        setup,
        &json!({"action":"export","wallet":"w","policy":"stale","expected_scope":scope})
    )["error"]
        .is_object());
    let mut bad = args.clone();
    bad["proposal"] = json!({});
    assert!(inspect(&bad)["error"].is_object());
    for kind in kassiber_daemon::PRO_KINDS {
        assert_eq!(ask(kind, &args)["error"]["code"], "pro_disabled");
    }
    let mut verify = args.clone();
    verify["action"] = json!("verify");
    verify["txid"] = json!("00".repeat(32));
    assert_eq!(inspect(&verify)["error"]["code"], "draft_stale");
    verify["policy"] = roster["data"]["policy"].clone();
    assert_eq!(inspect(&verify)["error"]["code"], "signature_invalid");
    for branch in [0, 1] {
        let mut page = args.clone();
        page["action"] = json!("addresses");
        page["address_page"] = json!({"branch":branch,"index":10,"count":3});
        let answer = inspect(&page);
        assert_eq!(answer["data"]["branch"], branch, "{answer}");
        assert_eq!(answer["data"]["rows"][2]["index"], 12);
        page["address_page"]["count"] = json!(250);
        assert!(inspect(&page)["error"].is_object());
        page["action"] = json!("address_export");
        let export = inspect(&page);
        assert_eq!(export["data"]["rows"][249]["index"], 259, "{export}");
        assert_eq!(export["data"]["rows"][2], answer["data"]["rows"][2]);
        page["address_page"]["count"] = json!(1001);
        assert!(inspect(&page)["error"].is_object());
        page["address_page"] = json!({"branch":branch,"index":2147483647,"count":2});
        assert!(inspect(&page)["error"].is_object());
    }
    assert_eq!(before, desk.tables());
    let data = &roster["data"];
    args["action"] = json!("rename");
    args["revision"] = data["revision"].clone();
    args["policy"] = data["policy"].clone();
    let fp = data["names"].as_object().unwrap().keys().next().unwrap();
    args["names"] = data["names"].clone();
    args["names"][fp] = json!("Finance");
    let renamed = inspect(&args);
    assert_eq!(renamed["data"]["names"][fp], "Finance", "{renamed}");
    assert!(inspect(&args)["error"].is_object());

    // Only the scoped private roster should receive book history. Keep a
    // real record present while exercising the CLI and Assistant below.
    let mut checks = json!({"wallet":"w","action":"checks","account":account["account"],
         "policy":account["policy"],"revision":null,"edit":{"Exports":true}});
    assert_eq!(inspect(&checks)["error"]["code"], "validation");
    checks["expected_scope"] = json!({"workspace_id":"ws","profile_id":"other"});
    assert_eq!(inspect(&checks)["error"]["code"], "stale_context");
    checks["expected_scope"] = scope.clone();
    let recorded = inspect(&checks);
    assert_eq!(
        recorded["data"]["checks_history"]["exports"], true,
        "{recorded}"
    );
    let history = inspect(&json!({"wallet":"w","action":"transactions","expected_scope":scope}));
    assert_eq!(
        history["data"]["checks_history"],
        recorded["data"]["checks_history"]
    );
    let descriptor = ask(
        descriptor_kind,
        &json!({"wallet":"w","expected_scope":scope}),
    );
    assert_eq!(descriptor["data"]["record_exports"], true);
    assert!(descriptor["data"].get("checks_history").is_none());
    let mut preview = json!({"action":"preview","signers":[{"key":"tpubDCdXCCt6F9BvmsPk8R6rmZLiFz6jYKcgSNEGvmV7U44XTBe46A6kHMCrRg45ZoiQ3aPCFWczELYvhq66vp2GXRLZEXaTTJ4XcZiT21Uvy92","path":"m/84'/1'/0'","fingerprint":"aa00bb11","name":"Board Chair"}],"network":"signet","required":1,"expected_scope":scope});
    let reviewed = ask(setup, &preview);
    assert!(reviewed["data"]["material"].is_string(), "{reviewed}");
    preview.as_object_mut().unwrap().remove("expected_scope");
    let mut create = json!({"action":"create","label":"Treasury","material":"changed","setup":preview,"expected_scope":scope});
    assert!(ask(setup, &create)["error"].is_object());
    create["material"] = reviewed["data"]["material"].clone();
    let created = ask(setup, &create);
    let list = inspect(
        &json!({"wallet":created["data"]["wallet"],"action":"list","expected_scope":scope}),
    );
    assert_eq!(list["data"]["names"]["aa00bb11"], "Board Chair");

    // Grouping is a separate, local configuration action. Neither edition
    // accepts a group as a payment source or a substitute for scope.
    let id = &created["data"]["wallet"];
    let opts = ask(
        setup,
        &json!({"action":"group_options","wallet":id,"expected_scope":scope}),
    );
    assert_eq!(opts["data"]["next_index"], 1, "{opts}");
    let mut group = json!({"action":"group_save","wallet":id,"label":"Board","members":["w",id],
        "revision":opts["data"]["revision"]});
    assert_eq!(ask(setup, &group)["error"]["code"], "validation");
    group["expected_scope"] = json!({"workspace_id":"ws","profile_id":"other"});
    assert_eq!(ask(setup, &group)["error"]["code"], "stale_context");
    group["expected_scope"] = scope.clone();
    assert!(inspect(&group)["error"].is_object());
    let saved = ask(setup, &group);
    let parent = &saved["data"]["group"];
    assert!(parent.is_string(), "{saved}");
    assert!(ask(setup, &group)["error"].is_object());
    assert!(
        inspect(&json!({"action":"summary","wallet":parent,"expected_scope":scope}))["error"]
            .is_object()
    );
    let summary = ask(
        setup,
        &json!({"action":"group_list","expected_scope":scope}),
    );
    assert_eq!(
        summary["data"]["groups"][0]["accounts"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(summary["data"]["groups"][0]["balance_msat"].is_null());
    let rows = ask("ui.wallets.list", &json!({}));
    assert_eq!(
        rows["data"]["wallets"][0]["wallet_group"]["label"], "Board",
        "{rows}"
    );
    // Both clients use the same local grouping, without a third balance
    // source. Check the actual model-visible payload after AI redaction.
    let cli = desk.setup_cli(&["wallets", "list"]);
    let cli: Value =
        serde_json::from_str(&kassiber_pyjson::dumps(&cli, &Default::default()).unwrap()).unwrap();
    let tool = ask(
        "test.ai_tool",
        &json!({
            "name":"ui_wallets_list","arguments":{},"call_id":"inventory",
            "state":{"provider_kind":"remote","provider_on_device":false,
                     "scope_workspace_id":"ws","scope_profile_id":"p",
                     "consented_call_ids":["inventory"]}
        }),
    );
    let ai: Value = serde_json::from_str(tool["data"]["output"].as_str().unwrap()).unwrap();
    assert_eq!(ai["ok"], true, "{ai}");
    for inventory in [
        &cli,
        &rows["data"]["wallets"],
        &ai["envelope"]["data"]["wallets"],
    ] {
        let visible = inventory.as_array().unwrap();
        assert_eq!(visible.len(), 2);
        for account in visible {
            assert_eq!(
                account["wallet_group"],
                json!({"id":parent,"label":"Board"})
            );
        }
    }
    for data in [&rows["data"], &summary["data"], &opts["data"], &cli, &ai] {
        let text = data.to_string();
        for secret in [
            "tpub",
            "aa00bb11",
            "Board Chair",
            "bitcoin_proposals",
            "checks_history",
            "checks_revision",
            "record_exports",
            account["account"].as_str().unwrap(),
            "raw_json",
        ] {
            assert!(!text.contains(secret));
        }
    }
    let opts = ask(
        setup,
        &json!({"action":"group_options","wallet":id,"expected_scope":scope}),
    );
    checks["edit"] = json!("Clear");
    assert!(inspect(&checks)["error"].is_object());
    checks["revision"] = recorded["data"]["checks_revision"].clone();
    assert_eq!(inspect(&checks)["data"]["wallet"], "w");
    let cleared = inspect(&json!({"wallet":"w","action":"transactions","expected_scope":scope}));
    assert!(cleared["data"].get("checks_history").is_none());
    let dissolve = ask(
        setup,
        &json!({"action":"group_dissolve","wallet":id,"expected_scope":scope,"revision":opts["data"]["revision"]}),
    );
    assert_eq!(dissolve["data"]["dissolved"], true, "{dissolve}");
    assert_eq!(
        inspect(&json!({"wallet":id,"action":"list","expected_scope":scope}))["data"]["names"]
            ["aa00bb11"],
        "Board Chair"
    );
}

#[test]
fn missing_hex_only_asks_the_synced_wallets_own_electrum_after_expansion() {
    use kassiber_net::test_support::FakeElectrum;
    use std::fs;
    const ID: &str = "4b01e7b3c8b285c6b1151720d4467564813a8048a80b17f5b0521c9d0aedff66";
    const HEADER: &str = "0100000000000000000000000000000000000000000000000000000000000000\
                          000000003ba3edfd7a7b12b27ac72c3e67768f617fc81bc3888a51323a9fb8aa\
                          4b1e5e4a29ab5f49ffff001d1dac2b7c";
    let hex = format!(
        "0200000001{}0000000000ffffffff01e803000000000000015100000000",
        "00".repeat(32)
    );
    let script = |header: &str, tx: &str| {
        [json!(["Fulcrum", "1.4"]), json!(header), json!(tx)]
            .into_iter()
            .enumerate()
            .map(|(i, result)| (1, format!("{}\n", json!({"id":i+1,"result":result}))))
            .collect::<Vec<_>>()
    };
    let mut wrong_chain = script("00", &hex);
    wrong_chain.pop();
    let home = FakeElectrum::sessions(vec![
        wrong_chain,
        script(HEADER, &hex.replace("e803", "e903")),
        script(HEADER, &hex),
    ])
    .unwrap();
    let spare = FakeElectrum::script(script(HEADER, &hex)).unwrap();
    let mut desk = Desk::new("wallet_hex");
    let pref = desk
        .base_path()
        .join("preferences/wallet-backend-lookup.json");
    desk.env.insert(
        "KASSIBER_WALLET_BACKEND_LOOKUP_FILE".into(),
        pref.display().to_string(),
    );
    let offline = desk.env["KASSIBER_OFFLINE_PREFERENCE_FILE"].clone();
    desk.change(&format!(r#"
        INSERT INTO backends(name,kind,chain,network,url,config_json,created_at,updated_at) VALUES
        ('hex-home','electrum','bitcoin','main','{}','{{"infrastructure_owner":"self"}}','2025','2025'),
        ('hex-spare','electrum','bitcoin','main','{}','{{"infrastructure_owner":"self"}}','2025','2025');
        INSERT OR REPLACE INTO settings(key,value) VALUES ('default_backend','hex-spare');
        INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
        ('hex-wallet','w','p','Hex','address','{{"addresses":["bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu"],"chain":"bitcoin","network":"main","backend":"hex-home","last_synced_at":"2025-06-01T00:00:00Z"}}','2025');
        INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,occurred_at,
        direction,asset,amount,fee,created_at) VALUES('hex-row','w','p','hex-wallet','{ID}','txid','hex-fingerprint','2026','inbound','BTC',1000000,0,'2026');
    "#,home.url(),spare.url()));
    let ask = |desk: &Desk, args: &Value| -> Value {
        let reply = desk.ask("ui.wallets.inspection", &args.to_string());
        serde_json::from_str(&kassiber_pyjson::dumps(&reply, &Default::default()).unwrap()).unwrap()
    };
    let mut args = json!({"expected_scope":{"profile_id":"p","workspace_id":"w"},"action":"transaction_hex","row":"hex-row","txid":ID,"lookup":"wallet_electrum"});
    let unavailable = json!({"supported":false});
    assert_eq!(ask(&desk, &args)["data"], unavailable);
    desk.env.remove("KASSIBER_NO_EGRESS");
    fs::write(&offline, r#"{"enabled":true,"schema_version":1}"#).unwrap();
    assert_eq!(ask(&desk, &args)["data"], unavailable);
    fs::remove_file(offline).unwrap();
    for setting in [r#"{"enabled":false,"schema_version":1}"#, "{"] {
        fs::write(&pref, setting).unwrap();
        assert_eq!(ask(&desk, &args)["data"], unavailable);
    }
    fs::remove_file(pref).unwrap();
    let mut plain = args.clone();
    plain.as_object_mut().unwrap().remove("lookup");
    assert_eq!(ask(&desk, &plain)["data"], unavailable);
    args["txid"] = json!("01".repeat(32));
    assert_eq!(ask(&desk, &args)["data"], unavailable);
    args["txid"] = json!(ID);
    desk.change("UPDATE backends SET config_json='{}' WHERE name='hex-home'");
    assert_eq!(ask(&desk, &args)["data"], unavailable);
    desk.change(r#"UPDATE backends SET config_json='{"infrastructure_owner":"self"}' WHERE name='hex-home'"#);
    desk.change(&format!(
        r#"UPDATE transactions SET raw_json='{{"raw_hex":"{hex}"}}' WHERE id='hex-row'"#
    ));
    assert_eq!(ask(&desk, &args)["data"]["transaction_hex"], hex);
    desk.change("UPDATE transactions SET raw_json='{}' WHERE id='hex-row'");
    assert!(home.requests().is_empty() && spare.requests().is_empty());

    assert_eq!(ask(&desk, &args)["data"]["reason"], "electrum_failed");
    assert_eq!(
        home.requests().len(),
        2,
        "wrong genesis must stop before disclosing the txid"
    );
    assert!(
        ask(&desk, &args)["error"].is_object(),
        "different transaction bytes"
    );
    let reply = ask(&desk, &args);
    assert_eq!(reply["data"]["transaction_hex"], hex, "{reply}");
    assert_eq!(reply["data"]["source"], "wallet_electrum");
    let requests = home.requests();
    assert_eq!(requests.len(), 8);
    let last: Value = serde_json::from_str(&requests[7]).unwrap();
    assert_eq!(last["method"], "blockchain.transaction.get");
    assert_eq!(last["params"], json!([ID]));
    assert!(spare.requests().is_empty());
    assert_eq!(
        ask(&desk, &plain)["data"],
        unavailable,
        "lookup does not rewrite the observation"
    );
}
