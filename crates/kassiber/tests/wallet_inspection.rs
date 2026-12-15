//! Both desktop editions can inspect local evidence, without payment authority.
#![cfg(feature = "test-harness")]
mod support;
use serde_json::{json, Value};
use support::Desk;

#[test]
fn inspection_is_scoped_and_excludes_payment_and_setup_operations() {
    let desk = Desk::with_seed("inspection", None);
    kassiber_wallets::draft::fixture::seed(&desk.connection(), true, Some("signet"));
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
                let mut verify = action.clone();
                verify["action"] = json!("verify_transaction");
                verify["wallet"] = json!("w");
                verify["policy"] = data["policy"].clone();
                assert!(
                    inspect(&verify)["error"].is_object(),
                    "no observed transaction with this txid"
                );
            }
            "statuses" => assert_eq!(data, &json!({"wallet":"w","rows":{}})),
            _ => assert_eq!(data["events"], json!([])),
        }
        action["proposal"] = json!({});
        assert!(inspect(&action)["error"].is_object());
    }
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
            "raw_json",
        ] {
            assert!(!text.contains(secret));
        }
    }
    let opts = ask(
        setup,
        &json!({"action":"group_options","wallet":id,"expected_scope":scope}),
    );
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
