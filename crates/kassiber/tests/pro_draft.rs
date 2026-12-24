//! Exercise the desktop request and response over the real daemon wire.
#![cfg(all(feature = "pro", feature = "test-harness"))]

mod support;

use serde_json::{json, Value};
use support::Desk;

fn pro_desk(name: &str) -> Desk {
    let mut desk = Desk::with_seed(name, None);
    let path = desk.base.path().join("experimental-pro.json");
    std::fs::write(&path, "true\n").unwrap();
    std::fs::write(path.with_extension("experimental-sharing"), "true\n").unwrap();
    desk.env.insert(
        "KASSIBER_EXPERIMENTAL_PRO_FILE".into(),
        path.to_str().unwrap().into(),
    );
    desk
}

#[test]
fn experimental_mode_is_checked_on_every_request_in_the_same_daemon() {
    let desk = pro_desk("mode");
    let path = desk.base.path().join("experimental-pro.json");
    let mut daemon = support::Daemon::spawn(&desk, &[]);
    for value in ["false\n", "true", "true\nextra", "true\n", "false\n"] {
        std::fs::write(&path, value).unwrap();
        for kind in kassiber_daemon::PRO_KINDS {
            daemon.request(kind, "gate", Some(r#"{"enabled":true}"#));
            let reply: Value = serde_json::from_str(&daemon.terminal("gate")).unwrap();
            let code = if value == "true\n" {
                "validation"
            } else {
                "pro_disabled"
            };
            assert_eq!(reply["error"]["code"], code, "{kind}: {reply}");
        }
    }
    daemon.wait();
}

fn ask(desk: &Desk, args: &Value) -> Value {
    call(desk, "ui.wallets.draft", args)
}
fn call(desk: &Desk, kind: &str, args: &Value) -> Value {
    let reply = desk.ask(kind, &args.to_string());
    serde_json::from_str(&kassiber_pyjson::dumps(&reply, &Default::default()).unwrap()).unwrap()
}

#[test]
fn scoped_review_and_export_stay_local_and_leave_the_book_unchanged() {
    let desk = pro_desk("pro_draft");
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
    let mut privacy = args.clone();
    privacy["amount_sat"] = json!("40000");
    privacy["self_spend"] = json!(true);
    let quote = ask(&desk, &privacy);
    assert_eq!(quote["data"]["self_spend"]["amount_sat"], 40000, "{quote}");
    assert_eq!(quote["data"]["amount_sat"], 40000);
    assert_eq!(quote["data"]["rbf"], true);
    assert!(quote["data"].get("psbt").is_none());
    let mut sweep = args.clone();
    sweep.as_object_mut().unwrap().remove("amount_sat");
    sweep["send_max"] = json!(true);
    sweep["additional"] = json!([args["outpoint"].as_str().unwrap().replace(":0", ":1")]);
    let quote = ask(&desk, &sweep);
    let payout = &quote["data"];
    assert_eq!(payout["input_sat"], 250000, "{quote}");
    assert_eq!(
        payout["amount_sat"].as_u64().unwrap() + payout["fee_sat"].as_u64().unwrap(),
        250000
    );
    assert_eq!(payout["change_sat"], 0);
    let review = ask(&desk, &args);
    assert_eq!(review["kind"], "ui.wallets.draft", "{review}");
    let review = &review["data"];
    assert_eq!(review["input_sat"], 200000);
    assert_eq!(review["hints"]["batch"], false);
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
    let document = |kind: &str| {
        call(
            &desk,
            "ui.wallets.signatures",
            &json!({"proposal":args,"document":kind,"expected_scope":scope}),
        )
    };
    let privacy = document("privacy");
    assert_eq!(privacy["data"]["review_id"], args["review_id"], "{privacy}");
    assert!(privacy["data"]["privacy"]["links"].is_u64() && privacy["data"].get("psbt").is_none());
    let pdf = document("de");
    assert!(
        pdf["data"]["pdf"]
            .as_str()
            .is_some_and(|s| s.starts_with("25504446")),
        "{:?}",
        pdf["error"]
    );
    let opened = call(
        &desk,
        "ui.wallets.signatures",
        &json!({"wallet":"w","open":bytes,"expected_scope":scope}),
    );
    assert_eq!(opened["data"]["external"], true, "{opened}");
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
        "ui.wallets.signing",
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
    assert_eq!(
        summary["data"]["held"][args["outpoint"].as_str().unwrap()],
        review["proposal_txid"]
    );
    for field in ["signed_by", "names", "fingerprints"] {
        assert!(summary["data"].get(field).is_none());
        assert!(summary["data"]["queued"].get(field).is_none());
    }
    assert!(!summary["data"].to_string().contains("psbt"));
    let resumed = call(
        &desk,
        "ui.wallets.signing",
        &json!({"action":"resume","wallet":"w","revision":rev,"expected_scope":scope}),
    );
    assert_eq!(resumed["data"]["psbt"], exported["data"]["psbt"]);

    // Desk::ask opens a new daemon for every request. Prove the reservations
    // survive restart and removing a sibling cannot move the change output.
    args.as_object_mut().unwrap().remove("review_id");
    args["outpoint"] = json!(args["outpoint"].as_str().unwrap().replace(":0", ":1"));
    args["amount_sat"] = json!("30000");
    args["expected_scope"] = scope.clone();
    let second = ask(&desk, &args);
    assert!(second["data"]["review_id"].is_string(), "{second}");
    assert_ne!(second["data"]["change"], review["change"]);
    args["review_id"] = second["data"]["review_id"].clone();
    args.as_object_mut().unwrap().remove("expected_scope");
    let operate = |op: &str, rev: &Value| {
        call(
            &desk,
            "ui.wallets.signing",
            &json!({"wallet":"w","action":op,"revision":rev,"expected_scope":scope}),
        )
    };
    let saved = call(
        &desk,
        "ui.wallets.signing",
        &json!({"wallet":"w","action":"queue","proposal":args,"expected_scope":scope}),
    );
    let active = &saved["data"]["queued"]["revision"];
    assert!(active.is_string(), "{saved}");
    assert_eq!(saved["data"]["queued"]["others"][0]["revision"], *rev);
    assert_eq!(
        operate("discard", rev)["data"]["queued"]["revision"],
        *active
    );
    assert_eq!(
        operate("resume", active)["data"]["change"],
        second["data"]["change"]
    );
    desk.connection()
        .execute(
            "DELETE FROM wallet_utxos WHERE outpoint=?",
            [args["outpoint"].as_str().unwrap()],
        )
        .unwrap();
    assert!(operate("resume", active)["error"].is_object());
    assert_eq!(operate("discard", active)["data"]["discarded"], true);
}

#[test]
fn large_inventory_pages_are_bounded_and_keep_whole_wallet_totals() {
    let desk = pro_desk("pro_many_coins");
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
    let desk = pro_desk("pro_setup");
    kassiber_wallets::draft::fixture::seed(&desk.connection(), false, Some("signet"));
    desk.change("");
    let scope = json!({"workspace_id":"ws","profile_id":"p"});
    let network = call(&desk, "ui.wallets.policy", &json!({"expected_scope":scope}));
    assert_eq!(network["data"]["network"], "signet", "{network}");
    let setup = json!({"signers":[{"key":"tpubDCdXCCt6F9BvmsPk8R6rmZLiFz6jYKcgSNEGvmV7U44XTBe46A6kHMCrRg45ZoiQ3aPCFWczELYvhq66vp2GXRLZEXaTTJ4XcZiT21Uvy92","path":"m/84'/1'/0'","fingerprint":"aa00bb11","name":"Board Chair"}],"network":"signet","required":1,"expected_scope":scope});
    let policy = call(&desk, "ui.wallets.policy", &setup);
    let material = policy["data"]["material"].as_str().unwrap();
    let kind = "ui.wallets.signing";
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
    let test = json!({"wallet":id,"action":"health","policy":roster["data"]["policy"],
        "fingerprint":"aa00bb11","expected_scope":scope});
    let first = call(&desk, kind, &test);
    let second = call(&desk, kind, &test);
    assert_eq!(first["data"]["path"], "m/84'/1'/0'/0/0");
    assert_eq!(first["data"]["usb"], true);
    assert_ne!(first["data"]["nonce"], second["data"]["nonce"]);
    assert!(!first.to_string().contains("tpub"));
    assert!(first["data"].get("psbt").is_none());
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
    let desk = pro_desk("pro_batch");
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
        "ui.wallets.signing",
        &json!({"action":"queue","wallet":"w","proposal":args,"expected_scope":scope}),
    );
    let rev = &queued["data"]["queued"]["revision"];
    assert!(rev.is_string(), "{}", queued["error"]);
    let reopened = call(
        &desk,
        "ui.wallets.signing",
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

#[test]
fn two_scoped_daemons_pair_and_exchange_one_reviewed_psbt() {
    use support::Daemon;
    const PEER: &str = "ui.wallets.peer";
    fn step(d: &mut Daemon, kind: &str, mut args: Value) -> Value {
        args["expected_scope"] = json!({"workspace_id":"ws","profile_id":"p"});
        d.request(kind, "peer-test", Some(&args.to_string()));
        serde_json::from_str(&d.terminal("peer-test")).unwrap()
    }
    fn peer(d: &mut Daemon, mut args: Value) -> Value {
        args["wallet"] = json!("w");
        step(d, PEER, args)
    }
    fn wait(d: &mut Daemon, id: &Value, state: &str) -> Value {
        let start = std::time::Instant::now();
        loop {
            let reply = peer(d, json!({"action":"poll","session":id}));
            assert_eq!(reply["kind"], PEER, "{}", reply["error"]);
            if reply["data"]["state"] == state {
                return reply["data"].clone();
            }
            assert!(
                start.elapsed().as_secs() < 8,
                "waiting for {state}, got {}",
                reply["data"]["state"]
            );
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    }
    let one = pro_desk("peer-a");
    let two = pro_desk("peer-b");
    let mut args = kassiber_wallets::draft::fixture::seed(&one.connection(), true, Some("signet"));
    kassiber_wallets::draft::fixture::seed(&two.connection(), true, Some("signet"));
    for d in [&one, &two] {
        d.change("");
    }
    let networks = json!({"action":"networks"});
    assert_eq!(call(&one, PEER, &networks)["kind"], "error");
    let mut blocked = Daemon::spawn(&one, &[]);
    assert_eq!(peer(&mut blocked, networks.clone())["kind"], "error");
    blocked.wait();
    let env = [("KASSIBER_NO_EGRESS", "0")];
    let mut a = Daemon::spawn(&one, &env);
    let mut b = Daemon::spawn(&two, &env);
    assert_eq!(
        peer(&mut a, networks)["data"]["networks"],
        json!(["127.0.0.1"])
    );
    let review = step(&mut a, "ui.wallets.draft", args.clone());
    let id = &review["data"]["review_id"];
    assert!(id.is_string(), "{}", review["error"]);
    args["review_id"] = id.clone();
    let host = peer(
        &mut a,
        json!({"action":"invite","local":"127.0.0.1","review_id":id}),
    );
    let sid = &host["data"]["session"];
    assert!(sid.is_string(), "{}", host["error"]);
    for scope in [
        json!({"workspace_id":"ws","profile_id":"other"}),
        json!({"workspace_id":"other","profile_id":"p"}),
    ] {
        let bad = json!({"expected_scope":scope,"action":"poll","wallet":"w","session":sid});
        a.request(PEER, "bad-scope", Some(&bad.to_string()));
        let rejection: Value = serde_json::from_str(&a.terminal("bad-scope")).unwrap();
        assert_eq!(rejection["kind"], "error");
    }
    assert_eq!(
        step(
            &mut a,
            PEER,
            json!({"action":"poll","wallet":"other","session":sid})
        )["kind"],
        "error"
    );
    let invite = wait(&mut a, sid, "inviting");
    let guest = peer(
        &mut b,
        json!({"action":"join","invitation":invite["invitation"]}),
    );
    let gid = &guest["data"]["session"];
    assert!(gid.is_string(), "{}", guest["error"]);
    let cmp = wait(&mut a, sid, "compare");
    assert_eq!(cmp["code"], wait(&mut b, gid, "compare")["code"]);
    let send = json!({"action":"share","session":sid,"proposal":args});
    assert_eq!(peer(&mut a, send.clone())["kind"], "error");
    assert_eq!(
        peer(
            &mut b,
            json!({"action":"confirm","session":gid,"code":"wrong"})
        )["kind"],
        "error"
    );
    for (d, s) in [(&mut a, sid), (&mut b, gid)] {
        assert_eq!(
            peer(
                d,
                json!({"action":"confirm","session":s,"code":cmp["code"]})
            )["kind"],
            PEER
        );
    }
    wait(&mut a, sid, "ready");
    let mut wrong = send.clone();
    wrong["proposal"]["amount_sat"] = json!("1234");
    assert_eq!(peer(&mut a, wrong)["kind"], "error");
    let sent = peer(&mut a, send.clone());
    assert_eq!(sent["kind"], PEER, "{}", sent["error"]);
    let received = wait(&mut b, gid, "received");
    if sent["data"]["state"] != "sent" {
        wait(&mut a, sid, "sent");
    }
    assert_eq!(peer(&mut a, send)["kind"], "error");
    assert_eq!(
        peer(&mut b, json!({"action":"poll","session":gid}))["kind"],
        "error"
    );
    let opened = step(
        &mut b,
        "ui.wallets.signatures",
        json!({"wallet":"w","open":received["psbt"]}),
    );
    assert_eq!(
        opened["data"]["proposal_txid"], review["data"]["proposal_txid"],
        "{}",
        opened["error"]
    );
    assert_eq!(opened["data"]["signed_by"], json!([]));
    assert!(opened["data"].get("confirmation").is_none());

    // A book switch revokes even the original invitation and session ID.
    let second = peer(
        &mut a,
        json!({"action":"invite","local":"127.0.0.1","review_id":id}),
    );
    let second_id = &second["data"]["session"];
    assert!(second_id.is_string() && second_id != sid);
    let cancel = json!({"action":"cancel","session":second_id});
    assert_eq!(peer(&mut a, cancel)["data"]["state"], "closed");
    assert_eq!(
        peer(&mut a, json!({"action":"poll","session":second_id}))["kind"],
        "error"
    );
    let last = peer(
        &mut a,
        json!({"action":"invite","local":"127.0.0.1","review_id":id}),
    );
    let last_id = &last["data"]["session"];
    assert!(last_id.is_string());
    let switched = step(
        &mut a,
        "ui.profiles.switch",
        json!({"workspace_id":"ws","profile_id":"p"}),
    );
    assert_eq!(
        switched["kind"], "ui.profiles.switch",
        "{}",
        switched["error"]
    );
    assert_eq!(
        peer(&mut a, json!({"action":"poll","session":last_id}))["kind"],
        "error"
    );
}

#[test]
fn independent_device_permissions_are_live_and_default_off() {
    let desk = pro_desk("device-gates");
    let path = desk.base.path().join("experimental-pro.json");
    let sync = path.with_extension("experimental-sync");
    let sharing = path.with_extension("experimental-sharing");
    std::fs::write(&sharing, "false\n").unwrap();
    let mut d = support::Daemon::spawn(&desk, &[]);
    assert!(!d.ready.contains("ui.books.exchange") && !d.ready.contains("ui.wallets.peer"));
    for (enabled, code) in [
        ("false\n", "exchange_disabled"),
        ("true", "exchange_disabled"),
        ("true\n", "validation"),
        ("false\n", "exchange_disabled"),
    ] {
        for (marker, kind) in [(&sync, "ui.books.exchange"), (&sharing, "ui.wallets.peer")] {
            std::fs::write(marker, enabled).unwrap();
            d.request(kind, "check", Some("{}"));
            let r: Value = serde_json::from_str(&d.terminal("check")).unwrap();
            assert_eq!(r["error"]["code"], code);
        }
    }
    d.wait();
}

#[test]
fn watch_only_devices_transfer_an_encrypted_set_then_preview_and_confirm_restore() {
    use support::Daemon;
    const KIND: &str = "ui.books.exchange";
    fn setup(name: &str) -> Desk {
        let mut desk = pro_desk(name);
        let path = desk.base.path().join("experimental-pro.json");
        std::fs::write(&path, "false\n").unwrap();
        std::fs::write(path.with_extension("experimental-sync"), "true\n").unwrap();
        desk.encrypt("database-passphrase");
        kassiber_wallets::draft::fixture::seed(&desk.connection(), true, Some("signet"));
        desk.change("");
        desk
    }
    fn start(d: &Desk) -> Daemon {
        let mut daemon = Daemon::spawn(d, &[("KASSIBER_NO_EGRESS", "0")]);
        assert!(daemon.ready.contains(KIND) && !daemon.ready.contains("ui.wallets.peer"));
        daemon.request(
            "daemon.unlock",
            "unlock",
            Some(r#"{"auth_response":{"passphrase_secret":"database-passphrase"}}"#),
        );
        daemon.terminal("unlock");
        daemon
    }
    fn step(d: &mut Daemon, mut args: Value) -> Value {
        args["expected_scope"] = json!({"workspace_id":"ws","profile_id":"p"});
        d.request(KIND, "exchange", Some(&args.to_string()));
        let r: Value = serde_json::from_str(&d.terminal("exchange")).unwrap();
        assert_eq!(
            r["kind"], KIND,
            "action {} failed: {}",
            args["action"], r["error"]
        );
        r["data"].clone()
    }
    fn wait(d: &mut Daemon, id: &Value, state: &str) -> Value {
        for _ in 0..250 {
            let reply = step(d, json!({"action":"poll","session":id}));
            if reply["state"] == state {
                return reply;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        panic!("no {state}")
    }
    let one = setup("books-host");
    let two = setup("books-guest");
    two.change("UPDATE workspaces SET label='Previous' WHERE id='ws'");
    let config = one.root.parent().unwrap().join("config");
    std::fs::create_dir_all(&config).unwrap();
    kassiber_store::layout::write_private_preference(
        &config.join("backends.env"),
        b"# stays local",
    )
    .unwrap();
    kassiber_store::layout::write_private_preference(
        &config.join("settings.json"),
        br#"{"schema_version":1,"sender_only":true}"#,
    )
    .unwrap();
    let mut a = start(&one);
    let mut b = start(&two);
    let initial = step(&mut a, json!({"action":"register","name":"Alice Mac"}));
    assert_eq!(initial["items"][0]["seq"], 1);
    step(&mut b, json!({"action":"register","name":"Earlier device"}));
    let mut reject = |args: Value, code: &str| {
        a.request(KIND, "blocked", Some(&args.to_string()));
        assert!(a.terminal("blocked").contains(code));
    };
    reject(
        json!({"action":"invite","local":"127.0.0.1","backup_passphrase_secret":"database-passphrase","expected_scope":{"workspace_id":"ws","profile_id":"p"}}),
        "backup_passphrase_required",
    );
    reject(
        json!({"action":"networks","expected_scope":{"workspace_id":"ws","profile_id":"other"}}),
        "stale_context",
    );
    let host = step(
        &mut a,
        json!({"action":"invite","local":"127.0.0.1","backup_passphrase_secret":"archive-passphrase"}),
    );
    let sid = &host["session"];
    let ticket = wait(&mut a, sid, "inviting");
    assert!(ticket["invitation"]
        .as_str()
        .unwrap()
        .starts_with("kassiber-books:1:"));
    let guest = step(
        &mut b,
        json!({"action":"join","invitation":ticket["invitation"]}),
    );
    let gid = &guest["session"];
    let code = wait(&mut a, sid, "compare")["code"].clone();
    assert_eq!(wait(&mut b, gid, "compare")["code"], code);
    step(
        &mut a,
        json!({"action":"confirm","session":sid,"code":code}),
    );
    step(
        &mut b,
        json!({"action":"confirm","session":gid,"code":code}),
    );
    wait(&mut a, sid, "ready");
    step(&mut a, json!({"action":"share","session":sid}));
    let received = wait(&mut b, gid, "received");
    assert_eq!(received["bytes"], host["bytes"]);
    let existing = two.base.path().join("used.kassiber");
    std::fs::write(&existing, b"original").unwrap();
    for invalid in [existing.clone(), two.root.join("inside.kassiber")] {
        b.request(KIND,"invalid",Some(&json!({"action":"save","session":gid,"path":invalid,"expected_scope":{"workspace_id":"ws","profile_id":"p"}}).to_string()));
        assert!(b.terminal("invalid").contains("invalid_backup_destination"));
    }
    assert_eq!(std::fs::read(existing).unwrap(), b"original");
    assert_eq!(
        step(&mut b, json!({"action":"poll","session":gid}))["state"],
        "received"
    );
    let path = two.base.path().join("received.kassiber");
    assert!(!path.exists());
    step(&mut b, json!({"action":"save","session":gid,"path":path}));
    assert!(std::fs::read(&path)
        .unwrap()
        .starts_with(b"age-encryption.org/v1\n"));
    let args = json!({"path":path,"backup_passphrase_secret":"archive-passphrase","database_passphrase_secret":"database-passphrase"});
    b.request("ui.backup.preview", "preview", Some(&args.to_string()));
    let preview: Value = serde_json::from_str(&b.terminal("preview")).unwrap();
    assert!(preview["data"]["token"].is_string(), "{}", preview["error"]);
    assert_eq!(preview["data"]["revision_comparison"][0]["incoming"], 1);
    assert_eq!(preview["data"]["target"]["workspaces"][0], "Previous");
    assert_eq!(preview["data"]["incoming"]["workspaces"][0], "Workspace");
    let mut apply = json!({"token":preview["data"]["token"]});
    b.request("ui.backup.apply", "unconfirmed", Some(&apply.to_string()));
    assert!(b
        .terminal("unconfirmed")
        .contains("backup_confirmation_required"));
    apply["confirm"] = json!("RESTORE");
    assert_eq!(preview["data"]["revision_comparison"][0]["local"], 1);
    assert_eq!(preview["data"]["revision_comparison"][0]["common"], 0);
    assert_eq!(preview["data"]["replaces_versions"], true);
    b.request(
        "ui.backup.apply",
        "unacknowledged",
        Some(&apply.to_string()),
    );
    assert!(b
        .terminal("unacknowledged")
        .contains("backup_confirmation_required"));
    apply["acknowledge_local_versions"] = json!(true);
    b.request("ui.backup.apply", "confirmed", Some(&apply.to_string()));
    let result: Value = serde_json::from_str(&b.terminal("confirmed")).unwrap();
    assert_eq!(result["data"]["restored"], true, "{}", result["error"]);
    assert_eq!(result["data"]["locked"], true);
    assert!(result["data"]["pre_restore_backup"].is_string());
    a.wait();
    b.wait();
    let dest = two.root.parent().unwrap().join("config");
    assert!(!dest.join("backends.env").exists());
    // Restore creates local settings when disabling the old unlock policy.
    let settings = kassiber_paths::load_settings(&dest.join("settings.json")).unwrap();
    assert!(!settings.contains_key("sender_only"));
    let restored: String = two
        .connection()
        .query_row("SELECT label FROM workspaces WHERE id='ws'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(restored, "Workspace");
    let mut b = start(&two);
    let shared = step(&mut b, json!({"action":"history"}));
    assert_eq!(shared["items"], initial["items"]);
    assert!(shared["local"].is_null());
    let bob = step(&mut b, json!({"action":"register","name":"Bob Thinkpad"}));
    assert_eq!(bob["items"][1], initial["items"][0]);
    assert_ne!(bob["items"][0]["key"], initial["items"][0]["key"]);
    b.wait();
    one.change("INSERT INTO workspaces(id,label,created_at) VALUES('other','Other','2026')");
    let mut a = start(&one);
    a.request(
        KIND,
        "check",
        Some(r#"{"action":"networks","expected_scope":{"workspace_id":"ws","profile_id":"p"}}"#),
    );
    assert!(a.terminal("check").contains("single_set_required"));
    a.wait();
}

#[test]
fn offline_book_versions_record_file_import_and_confirmed_rollback_only_once() {
    let mut d = pro_desk("versioned-import");
    d.set_seed(&format!("{}INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('imports','w','p','Imports','custom','{{}}','2025');",support::DESKTOP_SQL));
    let path = d.base.path().join("experimental-pro.json");
    std::fs::write(path.with_extension("experimental-sync"), "true\n").unwrap();
    let scope = json!({"workspace_id":"w","profile_id":"p"});
    let ask = |kind: &str, mut args: Value| {
        args["expected_scope"] = scope.clone();
        let reply = call(&d, kind, &args);
        assert_eq!(reply["kind"], kind, "{}", reply["error"]);
        reply["data"].clone()
    };
    let history = || {
        ask(
            "ui.books.exchange",
            json!({"action":"history","edits":true}),
        )
    };
    assert!(history()["items"].as_array().unwrap().is_empty());
    ask(
        "ui.books.exchange",
        json!({"action":"register","name":"Alice Mac"}),
    );
    ask(
        "ui.transactions.metadata.update",
        json!({"transaction":"c","note":"Hosting"}),
    );
    let event = history()["items"][0].clone();
    assert_eq!(event["edit"]["fields"][0]["field"], "note");
    assert_eq!(event["alias"], "Alice Mac");
    let list = ask(
        "ui.books.exchange",
        json!({"action":"devices","query":"alice"}),
    );
    assert_eq!(list["items"][0]["alias"], "Alice Mac");
    let year = &event["at"].as_str().unwrap()[..4];
    let filtered = ask(
        "ui.books.exchange",
        json!({"action":"history","device":list["items"][0]["registration"],"year":year,"edits":true}),
    );
    assert_eq!(filtered["items"][0], event);
    assert!(ask(
        "ui.books.exchange",
        json!({"action":"history","year":"1990"})
    )["items"]
        .as_array()
        .unwrap()
        .is_empty());
    ask(
        "ui.transactions.history.revert",
        json!({"transaction":"c","event":event["event"]}),
    );
    assert_eq!(history()["items"][0]["kind"], "revert");
    let file = d.base.path().join("rows.csv");
    std::fs::write(&file,"txid,occurred_at,direction,asset,amount,fee,fiat_rate,description\ncsv-1,2025-03-01T00:00:00Z,inbound,BTC,0.25,0,40000,First\n").unwrap();
    let mut import = support::Daemon::spawn(&d, &[]);
    let args = json!({"source_format":"csv","source_file":file,"wallet":"imports","amount_includes_fee":false,"expected_scope":scope});
    import.request("ui.wallets.import_file", "import", Some(&args.to_string()));
    let answer: Value = serde_json::from_str(&import.terminal("import")).unwrap();
    assert_eq!(answer["data"]["imported"], 1);
    import.exit_cleanly();
    let imported = history()["items"][0].clone();
    assert_eq!(imported["kind"], "import");
    assert_eq!(imported["wallet"], "imports");
    let plan = ask(
        "ui.imports.rollback",
        json!({"batch":imported["batch"],"dry_run":true}),
    );
    assert_eq!(plan["transactions_to_delete"], 1);
    assert_eq!(history()["items"][0], imported);
    let mut rollback = support::Daemon::spawn(&d, &[]);
    let args = json!({"batch":imported["batch"],"confirm":"DELETE",
        "plan_digest":plan["plan_digest"],"expected_scope":scope});
    rollback.request("ui.imports.rollback", "rollback", Some(&args.to_string()));
    let answer: Value = serde_json::from_str(&rollback.terminal("rollback")).unwrap();
    assert_eq!(answer["data"]["rolled_back"], true);
    rollback.exit_cleanly();
    let after = history();
    assert_eq!(after["items"][0]["kind"], "rollback");
    assert_eq!(after["items"][1]["kind"], "import");
    assert!(after["items"][1]["batch"].is_null());
    assert_eq!(after["items"].as_array().unwrap().len(), 5);
}

#[test]
fn btcpay_store_link_is_recorded_separately_from_fetch_attempts() {
    let mut d = pro_desk("versioned-store");
    d.set_seed(support::DESKTOP_SQL);
    d.setup(&[("ui.backends.create",r#"{"name":"shop","kind":"btcpay","url":"https://pay.example","token":"synthetic-api-key"}"#)]);
    d.change(r#"INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES ('node','w','p','Shop node','lnd','{"backend":"node"}','2025')"#);
    std::fs::write(
        d.base.path().join("experimental-pro.experimental-sync"),
        "true\n",
    )
    .unwrap();
    let scoped = |kind: &str, mut args: Value| {
        args["expected_scope"] = json!({"workspace_id":"w","profile_id":"p"});
        call(&d, kind, &args)
    };
    let history =
        || scoped("ui.books.exchange", json!({"action":"history"}))["data"]["items"].clone();
    assert!(scoped(
        "ui.books.exchange",
        json!({"action":"register","name":"Server"})
    )["data"]["items"]
        .is_array());
    let args =
        json!({"wallet":"Shop node","backend":"shop","store_id":"S1","payment_method_id":"BTC-LN"});
    let link = scoped("ui.connections.btcpay.attach", args.clone());
    assert_eq!(
        link["kind"], "ui.connections.btcpay.attach",
        "{}",
        link["error"]
    );
    let linked = history();
    assert_eq!(linked[0]["btcpay"], true);
    assert_eq!(linked[0]["kind"], "update");
    assert_eq!(linked.as_array().unwrap().len(), 2);
    {
        let c = d.connection();
        let invoice = kassiber_pytext::loads(
            r#"{"invoice_id":"demo","store_id":"S1","status":"Settled","currency":"EUR"}"#,
        )
        .unwrap();
        let scope = kassiber_transactions::Scope {
            workspace_id: "w",
            profile_id: "p",
        };
        kassiber_transactions::btcpay_records::upsert_provenance(&c, &scope, "shop", &[invoice])
            .unwrap();
        kassiber_transactions::btcpay_records::record_store_sync(
            &c,
            "p",
            "shop",
            "S1",
            None,
            (Some(1), Some(0)),
        )
        .unwrap();
    }
    assert_eq!(history(), linked);
    let fetch = scoped(
        "ui.btcpay.provenance.sync",
        json!({"backend":"shop","store_id":"S1"}),
    );
    assert_eq!(fetch["kind"], "error");
    assert_eq!(history(), linked);
    let detach = scoped("ui.connections.btcpay.detach", args);
    assert_eq!(
        detach["kind"], "ui.connections.btcpay.detach",
        "{}",
        detach["error"]
    );
    assert_eq!(history()[0]["btcpay"], true);
    assert_eq!(history().as_array().unwrap().len(), 3);
}

#[test]
fn a_changed_wallet_key_is_recorded_once_in_the_book_history() {
    const KEY: &str = "wpkh(0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798)";
    let mut d = pro_desk("versioned-keys");
    d.set_seed(support::DESKTOP_SQL);
    d.change(r#"INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES ('file','w','p','File','wasabi','{}','2025')"#);
    std::fs::write(
        d.base.path().join("experimental-pro.experimental-sync"),
        "true\n",
    )
    .unwrap();
    let scoped = |kind: &str, mut args: Value| {
        args["expected_scope"] = json!({"workspace_id":"w","profile_id":"p"});
        let reply = call(&d, kind, &args);
        assert_eq!(reply["kind"], kind, "{}", reply["error"]);
        reply["data"].clone()
    };
    let history = || scoped("ui.books.exchange", json!({"action":"history"}))["items"].clone();
    scoped(
        "ui.books.exchange",
        json!({"action":"register","name":"Desk"}),
    );
    let add = json!({"wallet":"file","expected_wallet_id":"file","wallet_material":KEY});
    scoped("ui.wallets.add_key", add.clone());
    let added = history();
    assert_eq!(added[0]["kind"], "update", "{added}");
    assert_eq!(added.as_array().unwrap().len(), 2);
    assert!(!added.to_string().contains("0279be66"));
    // The same key again changes nothing, so it adds no entry.
    let mut again = add;
    again["expected_scope"] = json!({"workspace_id":"w","profile_id":"p"});
    call(&d, "ui.wallets.add_key", &again);
    assert_eq!(history(), added);
}

#[test]
fn setup_without_a_book_installs_a_separate_copy_under_a_new_key() {
    use support::Daemon;
    const HOST: &str = "ui.books.exchange";
    const GUEST: &str = "ui.onboarding.receive";
    fn request(d: &mut Daemon, kind: &str, mut args: Value) -> Value {
        if kind == HOST {
            args["expected_scope"] = json!({"workspace_id":"ws","profile_id":"p"})
        }
        d.request(kind, "setup", Some(&args.to_string()));
        let r: Value = serde_json::from_str(&d.terminal("setup")).unwrap();
        assert_eq!(
            r["kind"], kind,
            "{} {:?}",
            args["action"], r["error"]["code"]
        );
        r["data"].clone()
    }
    fn wait(d: &mut Daemon, kind: &str, id: &Value, state: &str) -> Value {
        for _ in 0..250 {
            let reply = request(d, kind, json!({"action":"poll","session":id}));
            if reply["state"] == state {
                return reply;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        panic!("no {state}")
    }
    let mut alice = pro_desk("setup-alice");
    let bob = pro_desk("setup-bob");
    for desk in [&alice, &bob] {
        let file = desk.base.path().join("experimental-pro.json");
        std::fs::write(&file, "false\n").unwrap();
        std::fs::write(file.with_extension("experimental-sync"), "true\n").unwrap();
    }
    alice.encrypt("only-alice-knows");
    kassiber_wallets::draft::fixture::seed(&alice.connection(), true, Some("signet"));
    alice.change("INSERT INTO backends(name,kind,url,token,created_at,updated_at) VALUES('setup-source','electrum','ssl://example.org','fixture','2026','2026');
    INSERT INTO ai_providers(name,kind,base_url,api_key,created_at,updated_at) VALUES('setup-source','openai','https://example.org','fixture','2026','2026');");
    let attachments = alice.root.parent().unwrap().join("attachments");
    std::fs::create_dir_all(&attachments).unwrap();
    std::fs::write(attachments.join("receipt"), "sample").unwrap();
    let mut a = Daemon::spawn(&alice, &[("KASSIBER_NO_EGRESS", "0")]);
    let mut b = Daemon::spawn(&bob, &[("KASSIBER_NO_EGRESS", "0")]);
    a.request(
        "daemon.unlock",
        "unlock",
        Some(r#"{"auth_response":{"passphrase_secret":"only-alice-knows"}}"#),
    );
    a.terminal("unlock");
    b.request(
        GUEST,
        "blocked",
        Some(r#"{"action":"invite","mode":"lan"}"#),
    );
    assert!(b.terminal("blocked").contains("exchange_failed"));
    let host = request(
        &mut a,
        HOST,
        json!({"action":"invite","setup":true,"local":"127.0.0.1"}),
    );
    let sid = &host["session"];
    let ticket = wait(&mut a, HOST, sid, "inviting");
    let guest = request(
        &mut b,
        GUEST,
        json!({"action":"join","mode":"lan","invitation":ticket["invitation"]}),
    );
    let gid = &guest["session"];
    let code = wait(&mut a, HOST, sid, "compare")["code"].clone();
    assert_eq!(code, wait(&mut b, GUEST, gid, "compare")["code"]);
    request(
        &mut a,
        HOST,
        json!({"action":"confirm","session":sid,"code":code}),
    );
    request(
        &mut b,
        GUEST,
        json!({"action":"confirm","session":gid,"code":code}),
    );
    wait(&mut a, HOST, sid, "ready");
    request(&mut a, HOST, json!({"action":"share","session":sid}));
    let reply = wait(&mut b, GUEST, gid, "preview");
    assert_eq!(reply["summary"]["workspaces"][0], "Workspace");
    let parent = bob.base.path().join("copies");
    std::fs::create_dir(&parent).unwrap();
    let mut args = json!({"action":"install","session":gid,"path":parent,"device":"Bob ThinkPad","database_passphrase_secret":"short"});
    b.request(GUEST, "blocked", Some(&args.to_string()));
    assert!(b.terminal("blocked").contains("invalid_backup_destination"));
    assert_eq!(std::fs::read_dir(&parent).unwrap().count(), 0);
    args["database_passphrase_secret"] = json!("only-bob-knows");
    let result = request(&mut b, GUEST, args.clone());
    let dir = std::path::Path::new(result["path"].as_str().unwrap());
    assert!(dir.starts_with(&parent));
    let db = dir.join("data/kassiber.sqlite3");
    assert!(kassiber_store::encryption::open_backup_container(&db, "only-alice-knows").is_err());
    let conn = kassiber_store::encryption::open_backup_container(&db, "only-bob-knows").unwrap();
    for table in ["backends", "ai_providers"] {
        let sql = format!("SELECT COUNT(*) FROM {table} WHERE name='setup-source'");
        assert_eq!(conn.query_row(&sql, [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert_eq!(
            alice
                .connection()
                .query_row(&sql, [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
    }
    assert_eq!(
        kassiber_backup::desktop::single_set(&conn, "ws").unwrap().0,
        "Workspace"
    );
    assert_eq!(
        kassiber_store::revisions::page(&conn, "p", i64::MAX).unwrap()["local"],
        "Bob ThinkPad"
    );
    assert_eq!(
        std::fs::read(dir.join("attachments/receipt")).unwrap(),
        b"sample"
    );
    b.request(GUEST, "blocked", Some(&args.to_string()));
    assert!(b.terminal("blocked").contains("exchange_failed"));
    // The local password, credentials and attachment must survive a selective update.
    drop(conn);
    b.wait();
    let mut existing = pro_desk("setup-delta");
    existing.root = dir.join("data");
    existing.passphrase = Some("only-bob-knows".into());
    let file = existing.base.path().join("experimental-pro.json");
    std::fs::write(&file, "false\n").unwrap();
    std::fs::write(file.with_extension("experimental-sync"), "true\n").unwrap();
    existing.change("INSERT INTO backends(name,kind,url,token,created_at,updated_at) VALUES('local-bob','electrum','ssl://example.org','private','2026','2026');");
    std::fs::write(dir.join("attachments/receipt"), b"local").unwrap();
    alice.change("UPDATE workspaces SET label='Revised' WHERE id='ws'");
    let mut b = Daemon::spawn(&existing, &[("KASSIBER_NO_EGRESS", "0")]);
    b.request(
        "daemon.unlock",
        "unlock",
        Some(r#"{"auth_response":{"passphrase_secret":"only-bob-knows"}}"#),
    );
    assert!(!b.terminal("unlock").contains("\"kind\":\"error\""));
    let host = request(
        &mut a,
        HOST,
        json!({"action":"invite","setup":true,"options":0,"local":"127.0.0.1"}),
    );
    let sid = &host["session"];
    let ticket = wait(&mut a, HOST, sid, "inviting");
    let other = request(
        &mut b,
        HOST,
        json!({"action":"join","mode":"lan","update":true,"invitation":ticket["invitation"]}),
    );
    let gid = &other["session"];
    let code = wait(&mut a, HOST, sid, "compare")["code"].clone();
    assert_eq!(code, wait(&mut b, HOST, gid, "compare")["code"]);
    request(
        &mut a,
        HOST,
        json!({"action":"confirm","session":sid,"code":code}),
    );
    request(
        &mut b,
        HOST,
        json!({"action":"confirm","session":gid,"code":code}),
    );
    wait(&mut a, HOST, sid, "ready");
    request(&mut a, HOST, json!({"action":"share","session":sid}));
    let done = wait(&mut b, HOST, gid, "update_received");
    assert_eq!(done["options"], 0);
    assert!(done["reused"].as_u64().unwrap() > 0);
    assert!(done["reused"].as_u64() < done["bytes"].as_u64());
    let preview = request(
        &mut b,
        HOST,
        json!({"action":"preview_update","session":gid}),
    );
    let p = &preview["preview"];
    assert_eq!(p["target"]["workspaces"][0], "Workspace");
    assert_eq!(p["incoming"]["workspaces"][0], "Revised");
    assert_eq!(p["replaces_versions"], true);
    let mut apply = json!({"confirm":"RESTORE","token":p["token"]});
    b.request("ui.backup.apply", "bad", Some(&apply.to_string()));
    assert!(b.terminal("bad").contains("backup_confirmation_required"));
    apply["acknowledge_local_versions"] = json!(true);
    b.request("ui.backup.apply", "ok", Some(&apply.to_string()));
    let answer: Value = serde_json::from_str(&b.terminal("ok")).unwrap();
    assert_eq!(answer["data"]["restored"], true, "{}", answer["error"]);
    assert!(answer["data"]["pre_restore_backup"].is_string());
    b.wait();
    let c = existing.connection();
    assert_eq!(
        c.query_row("SELECT label FROM workspaces WHERE id='ws'", [], |r| r
            .get::<_, String>(
            0
        ))
        .unwrap(),
        "Revised"
    );
    assert_eq!(
        c.query_row(
            "SELECT token FROM backends WHERE name='local-bob'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "private"
    );
    assert_eq!(
        c.query_row(
            "SELECT COUNT(*) FROM backends WHERE name='setup-source'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    assert_eq!(
        std::fs::read(dir.join("attachments/receipt")).unwrap(),
        b"local"
    );
    a.wait();
}

#[test]
fn signing_queue_exchange_releases_both_sides_then_requires_local_apply() {
    use support::Daemon;
    fn step(d: &mut Daemon, mut args: Value) -> Value {
        let kind = match args["action"].as_str() {
            Some("inbox" | "queue") => "ui.wallets.signing",
            None => "ui.wallets.draft",
            _ => {
                args["purpose"] = json!("queue");
                "ui.wallets.peer"
            }
        };
        args["expected_scope"] = json!({"workspace_id":"ws","profile_id":"p"});
        d.request(kind, "queue", Some(&args.to_string()));
        serde_json::from_str(&d.terminal("queue")).unwrap()
    }
    fn wait(d: &mut Daemon, sid: &Value, phase: &str) -> Value {
        for _ in 0..180 {
            let r = step(d, json!({"action":"poll","session":sid}));
            assert_eq!(r["kind"], "ui.wallets.peer", "{}", r["error"]);
            if r["data"]["state"] == phase {
                return r["data"].clone();
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        panic!("missing phase {phase}")
    }
    let one = pro_desk("queue-one");
    let two = pro_desk("queue-two");
    let mut p = kassiber_wallets::draft::fixture::seed(&one.connection(), true, Some("signet"));
    kassiber_wallets::draft::fixture::seed(&two.connection(), true, Some("signet"));
    for desk in [&one, &two] {
        desk.change("UPDATE settings SET value='0123456789abcdef0123456789abcdef' WHERE key='database_instance_id'")
    }
    let mut blocked = Daemon::spawn(&one, &[]);
    let invite = json!({"action":"invite","local":"127.0.0.1","mode":"lan"});
    assert_eq!(step(&mut blocked, invite.clone())["kind"], "error");
    blocked.wait();
    let env = [("KASSIBER_NO_EGRESS", "0")];
    let mut a = Daemon::spawn(&one, &env);
    let mut b = Daemon::spawn(&two, &env);
    p["review_id"] = step(&mut a, p.clone())["data"]["review_id"].clone();
    assert!(
        step(&mut a, json!({"action":"queue","wallet":"w","proposal":p}))["data"]["queued"]
            ["revision"]
            .is_string()
    );
    let host = step(&mut a, invite);
    let x = &host["data"]["session"];
    assert!(x.is_string(), "{}", host["error"]);
    let ticket = wait(&mut a, x, "inviting")["invitation"].clone();
    assert!(ticket.as_str().unwrap().starts_with("kassiber-queue:1:"));
    let guest = step(
        &mut b,
        json!({"action":"join","mode":"lan","local":"","invitation":ticket}),
    );
    let y = &guest["data"]["session"];
    let code = wait(&mut a, x, "compare")["code"].clone();
    assert_eq!(code, wait(&mut b, y, "compare")["code"]);
    assert_eq!(
        step(
            &mut a,
            json!({"action":"share","session":x,"token":"premature"})
        )["kind"],
        "error"
    );
    for (d, s) in [(&mut a, x), (&mut b, y)] {
        assert_eq!(
            step(d, json!({"action":"confirm","session":s,"code":code}))["kind"],
            "ui.wallets.peer"
        );
    }
    let offer = wait(&mut a, x, "ready");
    assert_eq!(offer["offer"]["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        step(
            &mut a,
            json!({"action":"share","session":x,"token":"wrong"})
        )["kind"],
        "error"
    );
    step(
        &mut a,
        json!({"action":"share","session":x,"token":offer["offer"]["token"]}),
    );
    let empty = wait(&mut b, y, "ready");
    assert_eq!(empty["offer"]["items"], json!([]));
    step(
        &mut b,
        json!({"action":"share","session":y,"token":empty["offer"]["token"]}),
    );
    assert_eq!(wait(&mut a, x, "queue_preview")["preview"]["changes"], 0);
    let plan = wait(&mut b, y, "queue_preview");
    assert_eq!(plan["preview"]["items"][0]["state"], "new");
    assert!(plan["psbt"].is_null() && plan["proposal"].is_null());
    let inbox = json!({"action":"inbox","offset":0});
    assert_eq!(step(&mut b, inbox.clone())["data"]["count"], 0);
    assert_eq!(
        step(
            &mut b,
            json!({"action":"apply","session":y,"token":"wrong"})
        )["kind"],
        "error"
    );
    let apply = json!({"action":"apply","session":y,"token":plan["preview"]["token"]});
    let result = step(&mut b, apply.clone());
    assert_eq!(result["data"]["state"], "applied", "{}", result["error"]);
    assert_eq!(step(&mut b, apply)["kind"], "error");
    let list = step(&mut b, inbox);
    assert_eq!(list["data"]["count"], 1);
    let resumed = step(
        &mut b,
        json!({"action":"resume","wallet":"w","revision":list["data"]["items"][0]["revision"]}),
    );
    assert_eq!(
        resumed["data"]["proposal_txid"],
        plan["preview"]["items"][0]["txid"]
    );
    a.wait();
    b.wait();
}
