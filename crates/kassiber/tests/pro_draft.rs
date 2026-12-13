//! Exercise the desktop request and response over the real daemon wire.
#![cfg(all(feature = "pro", feature = "test-harness"))]

mod support;

use serde_json::{json, Value};
use support::Desk;

fn ask(desk: &Desk, args: &Value) -> Value {
    call(desk, "ui.wallets.draft", args)
}
fn call(desk: &Desk, kind: &str, args: &Value) -> Value {
    let reply = desk.ask(kind, &args.to_string());
    serde_json::from_str(&kassiber_pyjson::dumps(&reply, &Default::default()).unwrap()).unwrap()
}

#[test]
fn scoped_review_and_export_stay_local_and_leave_the_book_unchanged() {
    let desk = Desk::with_seed("pro_draft", None);
    let mut args = kassiber_wallets::draft::fixture::seed(&desk.connection(), true, Some("signet"));
    desk.setup(&[("ui.backends.create", r#"{"name":"testserver","kind":"electrum","network":"signet","url":"ssl://electrum.example:50002"}"#)]);
    desk.change("");
    let before = desk.tables();
    let inventory = desk.ask("ui.wallets.utxos", r#"{"wallet":"w"}"#);
    let inventory: Value =
        serde_json::from_str(&kassiber_pyjson::dumps(&inventory, &Default::default()).unwrap())
            .unwrap();
    let data = &inventory["data"];
    assert_eq!(data["freshness"]["status"], "current", "{inventory}");
    assert_eq!(data["wallet"]["backend"]["kind"], "electrum");
    assert!(data["utxos"]
        .as_array()
        .unwrap()
        .iter()
        .any(|u| u["outpoint"] == args["outpoint"]
            && u["amount_sat"] == 200000
            && u["asset"] == "BTC"));
    assert_eq!(ask(&desk, &args)["error"]["code"], "validation");
    args["expected_scope"] = json!({"workspace_id":"ws","profile_id":"p"});
    let review = ask(&desk, &args);
    assert_eq!(review["kind"], "ui.wallets.draft", "{review}");
    let review = &review["data"];
    assert_eq!(review["input_sat"], 200000);
    assert!(review.get("psbt").is_none());
    args["review_id"] = review["review_id"].clone();
    let exported = ask(&desk, &args);
    let bytes: Vec<u8> = serde_json::from_value(exported["data"]["psbt"].clone()).unwrap();
    let structure = kassiber_wallets::psbt::decode_structure(&bytes).unwrap();
    assert_eq!(structure["inputs"].as_array().unwrap().len(), 1);
    let scope = args
        .as_object_mut()
        .unwrap()
        .remove("expected_scope")
        .unwrap();
    let usb = call(
        &desk,
        "ui.wallets.signatures",
        &json!({"proposal":args,"hardware":true,"expected_scope":scope}),
    );
    assert_eq!(usb["data"]["psbt"], exported["data"]["psbt"], "{usb}");
    assert!(usb["data"]["policy"].as_str().unwrap().contains("/<0;1>/*"));
    let next = call(
        &desk,
        "ui.wallets.policy",
        &json!({"wallet":"w","expected_scope":scope}),
    );
    assert_eq!(next["data"]["index"], 2, "{next}");
    for branch in [0, 1] {
        let request = json!({"wallet":"w","expected_scope":scope,"address_page":{"branch":branch,"index":0,"count":50}});
        let page = call(&desk, "ui.wallets.policy", &request);
        let data = &page["data"];
        assert_eq!(data["rows"].as_array().unwrap().len(), 50);
        assert_eq!(data["branch"], branch);
        let selection = json!({"wallet":"w","expected_scope":scope,"inspect":{"network":data["network"],"branch":branch,"index":0,"address":data["rows"][0]["address"]}});
        let detail = call(&desk, "ui.wallets.policy", &selection);
        assert_eq!(detail["data"]["inspected"], true);
        assert!(detail["data"].get("accounts").is_none());
        assert!(detail["data"]["utxos"].is_array());
        let mut stale = request;
        stale["expected_scope"]["profile_id"] = json!("elsewhere");
        assert_eq!(
            call(&desk, "ui.wallets.policy", &stale)["error"]["code"],
            "stale_context"
        );
    }
    args["expected_scope"] = scope;
    args["expected_scope"]["profile_id"] = json!("elsewhere");
    assert_eq!(ask(&desk, &args)["error"]["code"], "stale_context");
    assert_eq!(before, desk.tables());
    args.as_object_mut().unwrap().remove("expected_scope");
    let scope = json!({"workspace_id":"ws","profile_id":"p"});
    let queued = call(
        &desk,
        "ui.wallets.signers",
        &json!({"wallet":"w","action":"queue","proposal":args,"expected_scope":scope}),
    );
    let rev = &queued["data"]["queued"]["revision"];
    assert!(rev.is_string(), "{queued}");
    let summary = call(
        &desk,
        "ui.wallets.policy",
        &json!({"wallet":"w","summary":true,"include_queue":true,"expected_scope":scope}),
    );
    assert_eq!(summary["data"]["queued"]["revision"], *rev);
    assert_eq!(summary["data"]["queued"]["signed_count"], 0);
    for field in ["signed_by", "names", "fingerprints"] {
        assert!(summary["data"].get(field).is_none());
        assert!(summary["data"]["queued"].get(field).is_none());
    }
    assert!(!summary["data"].to_string().contains("psbt"));
    let resumed = call(
        &desk,
        "ui.wallets.signers",
        &json!({"action":"resume","wallet":"w","revision":rev,"expected_scope":scope}),
    );
    assert_eq!(resumed["data"]["psbt"], exported["data"]["psbt"]);
}

#[test]
fn large_inventory_pages_are_bounded_and_keep_whole_wallet_totals() {
    let desk = Desk::with_seed("pro_many_coins", None);
    let conn = desk.connection();
    kassiber_wallets::draft::fixture::seed(&conn, true, Some("signet"));
    conn.execute_batch("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<5000)
      INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,backend_name,backend_kind,chain,network,asset,amount,txid,vout,outpoint,confirmation_status,block_height,script_pubkey,first_seen_at,last_seen_at)
      SELECT 'many-'||i,'ws','p','w','testserver','electrum','bitcoin','signet','BTC',1000000,printf('%064x',i),0,printf('%064x:0',i),'confirmed',100,'00','2026','2026' FROM n").unwrap();
    drop(conn);
    desk.setup(&[("ui.backends.create", r#"{"name":"testserver","kind":"electrum","network":"signet","url":"ssl://electrum.example:50002"}"#)]);
    desk.change("");
    let mut seen = std::collections::BTreeSet::new();
    let mut totals = None;
    for page in 0..11 {
        let r = call(
            &desk,
            "ui.wallets.utxos",
            &json!({"wallet":"w","inventory_page":page}),
        );
        let data = &r["data"];
        assert_eq!(data["summary"]["count"], 5002);
        assert_eq!(
            &data["totals"],
            totals.get_or_insert_with(|| data["totals"].clone())
        );
        let rows = data["utxos"].as_array().unwrap();
        assert!(rows.len() <= 500);
        for r in rows {
            assert!(seen.insert(r["outpoint"].as_str().unwrap().to_owned()));
        }
    }
    assert_eq!(seen.len(), 5002);
}

#[test]
fn public_key_review_creates_a_descriptor_wallet_without_sync() {
    let desk = Desk::with_seed("pro_setup", None);
    kassiber_wallets::draft::fixture::seed(&desk.connection(), false, Some("signet"));
    desk.change("");
    let scope = json!({"workspace_id":"ws","profile_id":"p"});
    let network = call(&desk, "ui.wallets.policy", &json!({"expected_scope":scope}));
    assert_eq!(network["data"]["network"], "signet", "{network}");
    let setup = json!({"signers":[{"key":"tpubDCdXCCt6F9BvmsPk8R6rmZLiFz6jYKcgSNEGvmV7U44XTBe46A6kHMCrRg45ZoiQ3aPCFWczELYvhq66vp2GXRLZEXaTTJ4XcZiT21Uvy92","path":"m/84'/1'/0'","fingerprint":"aa00bb11","name":"Board Chair"}],"network":"signet","required":1,"expected_scope":scope});
    let policy = call(&desk, "ui.wallets.policy", &setup);
    let material = policy["data"]["material"].as_str().unwrap();
    let kind = "ui.wallets.signers";
    let mut args = json!({"action":"create","label":"Treasury","material":material,"setup":setup});
    assert_eq!(call(&desk, kind, &args)["error"]["code"], "validation");
    args["expected_scope"] = scope.clone();
    let created = call(&desk, kind, &args);
    assert_eq!(created["kind"], kind, "{created}");
    let id = &created["data"]["wallet"];
    let mut list = json!({"action":"list","wallet":id,"expected_scope":scope});
    let roster = call(&desk, kind, &list);
    assert_eq!(
        roster["data"]["names"]["aa00bb11"], "Board Chair",
        "{roster}"
    );
    let before = desk.tables();
    let summary = call(
        &desk,
        "ui.wallets.policy",
        &json!({"summary":true,"wallet":id,"expected_scope":scope}),
    );
    assert_eq!(summary["data"], json!({"wallet":id,"required":1,"total":1}));
    let detail = call(
        &desk,
        "ui.wallets.policy",
        &json!({"summary":true,"include_names":true,"wallet":id,"expected_scope":scope}),
    );
    assert_eq!(
        detail["data"],
        json!({"wallet":id,"required":1,"total":1,"names":{"aa00bb11":"Board Chair"}})
    );
    let mut export = json!({"action":"export","wallet":id,"policy":roster["data"]["policy"],"expected_scope":scope});
    let config = call(&desk, kind, &export);
    assert!(config["data"]["multipath"]
        .as_str()
        .unwrap()
        .contains("/<0;1>/*"));
    assert!(config["data"]["bsms"].is_null());
    export["policy"] = json!("stale");
    assert!(call(&desk, kind, &export)["error"].is_object());
    assert_eq!(before, desk.tables());
    list["expected_scope"]["profile_id"] = json!("another");
    assert_eq!(call(&desk, kind, &list)["error"]["code"], "stale_context");
    let wallets = call(&desk, "ui.wallets.list", &json!({}));
    assert!(
        wallets["error"].is_null() && !wallets.to_string().contains("Board Chair"),
        "{wallets}"
    );
    let config: String = desk
        .connection()
        .query_row(
            "SELECT config_json FROM wallets WHERE label='Treasury'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let config: Value = serde_json::from_str(&config).unwrap();
    for (field, branch) in [("descriptor", "/0/*"), ("change_descriptor", "/1/*")] {
        let d = config[field].as_str().unwrap();
        assert!(d.contains("aa00bb11") && d.contains(branch));
    }
}

#[test]
fn three_thousand_output_review_export_and_resume_use_the_real_wire() {
    let desk = Desk::with_seed("pro_batch", None);
    let mut args = kassiber_wallets::draft::fixture::seed_batch(&desk.connection());
    desk.setup(&[("ui.backends.create",r#"{"name":"testserver","kind":"electrum","network":"signet","url":"ssl://electrum.example:50002"}"#)]);
    desk.change("");
    let scope = json!({"workspace_id":"ws","profile_id":"p"});
    args["expected_scope"] = scope.clone();
    let review = ask(&desk, &args);
    assert_eq!(
        review["data"]["amount_sat"], 10_498_500,
        "{}",
        review["error"]
    );
    assert_eq!(review["data"]["recipients"].as_array().unwrap().len(), 3000);
    assert!(review["data"].get("psbt").is_none());
    args["review_id"] = review["data"]["review_id"].clone();
    let exported = ask(&desk, &args);
    let bytes = exported["data"]["psbt"].as_array().unwrap();
    assert!((93000..=131072).contains(&bytes.len()));
    args.as_object_mut().unwrap().remove("expected_scope");
    let queued = call(
        &desk,
        "ui.wallets.signers",
        &json!({"action":"queue","wallet":"w","proposal":args,"expected_scope":scope}),
    );
    let rev = &queued["data"]["queued"]["revision"];
    assert!(rev.is_string(), "{}", queued["error"]);
    let reopened = call(
        &desk,
        "ui.wallets.signers",
        &json!({"action":"resume","wallet":"w","revision":rev,"expected_scope":scope}),
    );
    assert_eq!(
        reopened["data"]["review_id"], args["review_id"],
        "{}",
        reopened["error"]
    );
    assert_eq!(reopened["data"]["recipients"], review["data"]["recipients"]);
    assert!(reopened["data"]["psbt"] == exported["data"]["psbt"]);
}
