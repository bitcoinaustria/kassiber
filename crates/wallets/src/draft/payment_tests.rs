use super::observed_tests::{empty, external, simulated};
use super::*;
use bitcoin::Psbt;

fn book(multisig: bool) -> (Connection, Value) {
    let c = empty();
    let args = fixture::seed(&c, multisig, Some("signet"));
    (c, args)
}

pub(super) fn export(c: &Connection, args: &mut Value) -> (Value, Psbt) {
    let before = c.total_changes();
    let view = prepare(c, args).unwrap();
    assert!(view.get("psbt").is_none());
    args["review_id"] = view["review_id"].clone();
    let result = prepare(c, args).unwrap();
    let bytes: Vec<u8> = serde_json::from_value(result["psbt"].clone()).unwrap();
    let p = Psbt::deserialize(&bytes).unwrap();
    assert_eq!(p.fee().unwrap().to_sat(), view["fee_sat"]);
    assert_eq!(p.unsigned_tx.is_explicitly_rbf(), view["rbf"] == true);
    assert_eq!(
        p.unsigned_tx.lock_time.to_consensus_u32(),
        view["lock_time"]
    );
    assert!(view["max_vbytes"].as_u64().unwrap() > p.unsigned_tx.vsize() as u64);
    assert_eq!(c.total_changes(), before);
    (view, p)
}

fn batch(args: &Value) -> Value {
    json!({"wallet":"w","outpoint":args["outpoint"],"sat_vb":"2.5","rbf":false,
       "recipients":[{"recipient":args["recipient"], "amount_sat":"60000"},
         {"recipient":"tb1qru0378clru0378clru0378clru0378clnfp0rf","amount_sat":"40000"}]})
}

#[test]
fn ordered_batch_binds_all_destinations_and_survives_queue_and_signing() {
    for multi in [false, true] {
        let keys = (1..=if multi { 2 } else { 1 })
            .map(|n| simulated(n, multi))
            .collect::<Vec<_>>();
        let (tmp, _) = book(false);
        let policy = setup::preview(
            &tmp,
            &json!({"network":"signet","required":keys.len(),
            "signers":keys.iter().map(|k|k.1.clone()).collect::<Vec<_>>()}),
        )
        .unwrap();
        let (receive, change) = policy["material"]
            .as_str()
            .unwrap()
            .split_once('\n')
            .unwrap();
        let conn = empty();
        let args = fixture::populate(&conn, Some("signet"), receive.into(), change.into());
        let mut proposal = batch(&args);
        let (view, p) = export(&conn, &mut proposal);
        assert!(view["recipient"].is_null());
        assert_eq!(view["amount_sat"], 100_000);
        assert_eq!(view["rate_tenths"], 25);
        assert_eq!(view["rbf"], false);
        assert_eq!(p.unsigned_tx.output.len(), 3);
        for (i, dest) in view["recipients"].as_array().unwrap().iter().enumerate() {
            let txout = &p.unsigned_tx.output[i];
            assert_eq!(
                Address::from_script(&txout.script_pubkey, bitcoin::Network::Signet)
                    .unwrap()
                    .to_string(),
                dest["recipient"]
            );
            assert_eq!(txout.value.to_sat(), dest["amount_sat"]);
        }
        let mut changed = proposal.clone();
        changed["recipients"].as_array_mut().unwrap().swap(0, 1);
        assert!(prepare(&conn, &changed).is_err());
        let mut changed = proposal.clone();
        changed["recipients"][1]["amount_sat"] = json!("39999");
        assert!(prepare(&conn, &changed).is_err());
        for (field, val) in [("rbf", json!(true)), ("sat_vb", json!("2.4"))] {
            let mut changed = proposal.clone();
            changed[field] = val;
            assert!(prepare(&conn, &changed).is_err());
        }
        let mut signed = external(&p, keys[0].0);
        if multi {
            let save = signers::dispatch(
                &conn,
                &json!({"action":"queue","wallet":"w","proposal":proposal,
                "previous":signed.serialize()}),
            )
            .unwrap();
            assert_eq!(save["queued"]["recipient_count"], 2);
            assert_eq!(save["queued"]["amount_sat"], 100000);
            assert!(save["queued"]["recipient"].is_null());
            let resume = signers::dispatch(
                &conn,
                &json!({"action":"resume","wallet":"w","revision":save["queued"]["revision"]}),
            )
            .unwrap();
            assert_eq!(resume["recipients"], view["recipients"]);
            assert_eq!(resume["review_id"], view["review_id"]);
            signed = external(&signed, keys[1].0);
        }
        let (ready, tx) = signatures::checked(
            &conn,
            &json!({"proposal":proposal,"signed":signed.serialize()}),
            false,
        )
        .unwrap();
        let tx = tx.unwrap();
        assert_eq!(ready["vbytes"], tx.vsize());
        assert_eq!(tx.output, p.unsigned_tx.output);
        assert_eq!(tx.compute_txid(), p.unsigned_tx.compute_txid());
    }
}

#[test]
fn three_thousand_outputs_fit_the_wire_preserve_order_and_complete_two_signatures() {
    use bitcoin::{
        base64::{engine::general_purpose::STANDARD, Engine},
        hashes::Hash,
        Network, ScriptBuf, WPubkeyHash,
    };
    let keys = [simulated(1, true), simulated(2, true)];
    let (setup_db, _) = book(false);
    let policy = setup::preview(
        &setup_db,
        &json!({"network":"signet","required":2,"signers":[keys[0].1,keys[1].1]}),
    )
    .unwrap();
    let (receive, change) = policy["material"]
        .as_str()
        .unwrap()
        .split_once('\n')
        .unwrap();
    let conn = empty();
    let args = fixture::populate_with_amount(
        &conn,
        Some("signet"),
        receive.into(),
        change.into(),
        20_000_000,
    );
    let rows=(0..3000u32).map(|i|{
        let mut a=[3u8;20];a[..4].copy_from_slice(&i.to_le_bytes());
        let script=ScriptBuf::new_p2wpkh(&WPubkeyHash::from_byte_array(a));
        json!({"recipient":Address::from_script(&script,Network::Signet).unwrap().to_string(),"amount_sat":(2000+i).to_string()})
    }).collect::<Vec<_>>();
    let mut proposal =
        json!({"wallet":"w","outpoint":args["outpoint"],"sat_vb":"2","recipients":rows});
    assert_eq!(
        prepare(&conn, &proposal).unwrap_err().code,
        "draft_fee_limit"
    );
    let mut preview = proposal.clone();
    preview["fee_preview"] = json!(true);
    let estimate = prepare(&conn, &preview).unwrap();
    assert!(estimate["fee_sat"].as_u64().unwrap() > 10_000);
    assert!(
        estimate["fee_preview"] == true
            && estimate.get("review_id").is_none()
            && estimate.get("psbt").is_none()
            && estimate.get("batch_fee_limit_sat").is_none()
    );
    assert!(signatures::checked(&conn, &json!({"proposal":preview}), true).is_err());
    preview["review_id"] = json!("fake");
    assert!(prepare(&conn, &preview).is_err());
    proposal["batch_fee_limit_sat"] = json!("200000");
    let mut heavy = proposal.clone();
    for (i, payee) in heavy["recipients"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        let mut a = [3u8; 32];
        a[..4].copy_from_slice(&(i as u32).to_le_bytes());
        let script = ScriptBuf::new_p2wsh(&bitcoin::WScriptHash::from_byte_array(a));
        payee["recipient"] = json!(Address::from_script(&script, Network::Signet)
            .unwrap()
            .to_string());
    }
    assert_eq!(prepare(&conn, &heavy).unwrap_err().code, "draft_too_large");
    let (view, unsigned) = export(&conn, &mut proposal);
    assert_eq!(unsigned.outputs.len(), 3001);
    assert_eq!(view["amount_sat"], 10_498_500);
    assert_eq!(view["fee_sat"], estimate["fee_sat"]);
    assert_eq!(view["batch_fee_limit_sat"], 200000);
    let mut changed = proposal.clone();
    changed["recipients"][2998]["amount_sat"] = json!("4999");
    assert_eq!(prepare(&conn, &changed).unwrap_err().code, "draft_stale");
    let one = external(&unsigned, keys[0].0);
    let partial = STANDARD.encode(one.serialize());
    let saved = signers::dispatch(
        &conn,
        &json!({"action":"queue","wallet":"w","proposal":proposal,"previous":partial}),
    )
    .unwrap();
    assert_eq!(saved["queued"]["recipient_count"], 3000);
    let resumed = signers::dispatch(
        &conn,
        &json!({"action":"resume","wallet":"w","revision":saved["queued"]["revision"]}),
    )
    .unwrap();
    assert_eq!(resumed["review_id"], view["review_id"]);
    assert_eq!(resumed["recipients"], view["recipients"]);
    let two = external(&one, keys[1].0);
    let request =
        json!({"proposal":proposal,"previous":partial,"signed":STANDARD.encode(two.serialize())});
    assert!(request.to_string().len() < 950_000);
    let (review, tx) = signatures::checked(&conn, &request, false).unwrap();
    let tx = tx.unwrap();
    assert_eq!(review["signed_by"].as_array().unwrap().len(), 2);
    assert_eq!(tx.output, unsigned.unsigned_tx.output);
    assert!(tx.weight() <= bitcoin::Transaction::MAX_STANDARD_WEIGHT);
    assert_eq!(review["vbytes"], tx.vsize());
    assert_eq!(review["txid"], tx.compute_txid().to_string());
    for (i, d) in rows.iter().enumerate() {
        assert_eq!(tx.output[i].value.to_sat(), 2000 + i as u64);
        assert_eq!(
            d["recipient"],
            Address::from_script(&tx.output[i].script_pubkey, Network::Signet)
                .unwrap()
                .to_string()
        );
    }
}

#[test]
fn a_batch_budget_cannot_unlock_single_payments_or_replace_the_fee_checks() {
    let (c, args) = book(false);
    let mut single = args.clone();
    single["batch_fee_limit_sat"] = json!("900000");
    assert!(prepare(&c, &single).is_err());
    let mut proposal = batch(&args);
    proposal["batch_fee_limit_sat"] = json!("3");
    assert_eq!(prepare(&c, &proposal).unwrap_err().code, "draft_fee_limit");
    proposal["batch_fee_limit_sat"] = json!("900000");
    proposal["fee_sat"] = json!("12000");
    proposal.as_object_mut().unwrap().remove("sat_vb");
    assert!(prepare(&c, &proposal).is_err());
    for bad in [
        json!("0"),
        json!(29500),
        json!(false),
        json!("12.3"),
        json!("10000001"),
    ] {
        proposal["batch_fee_limit_sat"] = bad;
        assert!(prepare(&c, &proposal).is_err());
    }
    for bad in [
        json!("!"),
        json!("a".repeat(200_000)),
        json!([999]),
        json!(1),
    ] {
        assert!(signatures::wire_bytes(&bad).is_err());
    }
}

#[test]
fn sweep_drains_only_explicit_inputs_and_never_adds_an_unreviewed_coin() {
    for multi in [false, true] {
        for fixed in [false, true] {
            let (c, args) = book(multi);
            let mut intent = json!({"wallet":"w","outpoint":args["outpoint"],"recipient":args["recipient"],"send_max":true});
            if fixed {
                intent["fee_sat"] = json!("500");
            } else {
                intent["sat_vb"] = json!("1.3");
            }
            let (view, p) = export(&c, &mut intent);
            assert!(view["change"].is_null() && view["send_max"] == true);
            assert_eq!(view["change_sat"], 0);
            assert_eq!(p.inputs.len(), 1);
            assert_eq!(p.outputs.len(), 1);
            assert_eq!(
                view["amount_sat"].as_u64().unwrap() + view["fee_sat"].as_u64().unwrap(),
                200000
            );
            if fixed {
                assert_eq!(view["fee_sat"], 500);
            }
            let mut changed = intent.clone();
            changed["amount_sat"] = view["amount_sat"].clone();
            assert!(prepare(&c, &changed).is_err());
            let mut changed = intent.clone();
            changed["additional"] = json!([args["outpoint"].as_str().unwrap().replace(":0", ":1")]);
            assert!(prepare(&c, &changed).is_err());
        }
    }
}

#[test]
fn suggestion_is_bounded_to_the_pool_and_has_no_export_authority() {
    let (c, args) = book(true);
    let first = args["outpoint"].as_str().unwrap();
    let last = first.replace(":0", ":1");
    let before = c.total_changes();
    for mode in ["largest", "oldest"] {
        let mut ask = json!({"wallet":"w","recipient":args["recipient"],"amount_sat":"100000",
           "fee_sat":"900","selection":mode,"candidates":[last]});
        assert!(prepare(&c, &ask).is_err());
        ask["candidates"] = json!([first, last]);
        ask["amount_sat"] = json!("220000");
        let s = prepare(&c, &ask).unwrap();
        assert_eq!(s["outpoints"].as_array().unwrap().len(), 2);
        for field in ["review_id", "psbt", "policy"] {
            assert!(s.get(field).is_none());
        }
        ask["amount_sat"] = json!("30000");
        let s = prepare(&c, &ask).unwrap();
        if mode == "largest" {
            assert_eq!(s["outpoints"], json!([first]));
        }
        ask["candidates"] = json!([last]);
        assert_eq!(prepare(&c, &ask).unwrap()["outpoints"], json!([last]));
        for (key, value) in [
            ("candidates", json!([first, first])),
            ("outpoint", json!(last)),
            ("review_id", json!("test")),
            ("selection", json!("all")),
            ("send_max", json!(true)),
        ] {
            let mut x = ask.clone();
            x[key] = value;
            assert!(prepare(&c, &x).is_err());
        }
    }
    assert_eq!(before, c.total_changes());
}

#[test]
fn refuses_ambiguous_payments_unsafe_absolute_fees_and_malformed_rates() {
    let (c, args) = book(false);
    let mut fixed = args.clone();
    fixed.as_object_mut().unwrap().remove("sat_vb");
    fixed["fee_sat"] = json!("601");
    let (v, p) = export(&c, &mut fixed);
    assert_eq!(v["fee_sat"], 601);
    assert_eq!(p.unsigned_tx.output[1].value.to_sat(), 99399);
    for fee in ["0", "1", "10001", "800.0", "+200"] {
        let mut x = fixed.clone();
        x.as_object_mut().unwrap().remove("review_id");
        x["fee_sat"] = json!(fee);
        assert!(prepare(&c, &x).is_err(), "{fee}");
    }
    for (field, val) in [
        ("sat_vb", json!("0.9")),
        ("sat_vb", json!("100.1")),
        ("sat_vb", json!("1.25")),
        ("sat_vb", json!("+2")),
        ("sat_vb", json!("1.")),
        ("sat_vb", json!("2e1")),
        ("fee_sat", json!("501")),
        ("send_max", json!(true)),
        ("rbf", json!(1)),
        ("recipients", batch(&args)["recipients"].clone()),
    ] {
        let mut x = args.clone();
        x[field] = val;
        assert!(prepare(&c, &x).is_err());
    }
    let b = batch(&args);
    let mut duplicate = b.clone();
    duplicate["recipients"][1]["recipient"] =
        json!(args["recipient"].as_str().unwrap().to_ascii_uppercase());
    assert!(prepare(&c, &duplicate).is_err());
    let mut wrong = b.clone();
    wrong["recipients"][0]["other"] = json!(true);
    assert!(prepare(&c, &wrong).is_err());
    for destination in [
        json!("1BoatSLRHtKNngkdXEeobR76b53LETtpyT"),
        prepare(&c, &args).unwrap()["change"].clone(),
    ] {
        let mut x = b.clone();
        x["recipients"][1]["recipient"] = destination;
        assert!(prepare(&c, &x).is_err());
    }
}

#[test]
fn inclusive_fee_is_bound_to_one_output_and_rechecked_on_export() {
    for multi in [false, true] {
        let (c, args) = book(multi);
        for i in [0, 1] {
            let mut p = batch(&args);
            p["subtract_fee_from"] = json!(i);
            let (view, psbt) = export(&c, &mut p);
            let fee = view["fee_sat"].as_u64().unwrap();
            assert_eq!(view["change_sat"], 100000);
            for (j, out) in psbt.unsigned_tx.output.iter().take(2).enumerate() {
                assert_eq!(
                    out.value.to_sat() + if j == i { fee } else { 0 },
                    [60000, 40000][j]
                );
            }
            p["subtract_fee_from"] = json!(1 - i);
            assert!(prepare(&c, &p).is_err());
        }
        let mut exact = json!({"wallet":"w","outpoint":args["outpoint"],"recipient":args["recipient"],"amount_sat":"200000","fee_sat":"600","subtract_fee_from":0});
        let (view, psbt) = export(&c, &mut exact);
        assert_eq!(view["amount_sat"], 199400);
        assert_eq!(psbt.unsigned_tx.output.len(), 1);
        let mut ask = json!({"wallet":"w","selection":"privacy","candidates":[args["outpoint"],args["outpoint"].as_str().unwrap().replace(":0",":1")],"recipient":args["recipient"],"amount_sat":"220000","sat_vb":"2","subtract_fee_from":0});
        assert!(prepare(&c, &ask).is_err());
        ask["amount_sat"] = json!("200000");
        assert_eq!(
            prepare(&c, &ask).unwrap()["outpoints"],
            json!([args["outpoint"]])
        );
        ask["subtract_fee_from"] = json!(1);
        assert!(prepare(&c, &ask).is_err());
    }
}

#[test]
fn next_address_is_bounded_and_does_not_change_the_book() {
    let (c, _) = book(false);
    let before = c.total_changes();
    let first = setup::preview(&c, &json!({"wallet":"w"})).unwrap();
    let next = setup::preview(
        &c,
        &json!({"wallet":"w","receive_index":first["next_index"]}),
    )
    .unwrap();
    assert_ne!(first["address"], next["address"]);
    assert_eq!(next["index"], first["next_index"]);
    for i in [0, 1 << 30] {
        assert!(setup::preview(&c, &json!({"wallet":"w","receive_index":i})).is_err());
    }
    assert_eq!(before, c.total_changes());
}

#[test]
fn separate_proposals_reserve_inputs_and_keep_their_own_change() {
    let (c, mut a) = book(false);
    let mut b = a.clone();
    b["outpoint"] = json!(a["outpoint"].as_str().unwrap().replace(":0", ":1"));
    b["amount_sat"] = json!("30000");
    let old = prepare(&c, &b).unwrap();
    let first = prepare(&c, &a).unwrap();
    a["review_id"] = first["review_id"].clone();
    let hold =
        |p: &Value| signers::dispatch(&c, &json!({"action":"queue","wallet":"w","proposal":p}));
    let one = hold(&a).unwrap();
    let inbox = || signers::dispatch(&c, &json!({"action":"inbox","offset":0})).unwrap();
    assert_eq!(inbox()["count"], 1);
    let first_item = inbox()["items"][0].clone();
    assert_eq!(first_item["revision"], one["queued"]["revision"]);
    assert_eq!(first_item["conflict"], false);
    assert_eq!(first_item.as_object().unwrap().len(), 6);
    assert!(signers::inspection(&c, &json!({"action":"inbox","offset":0})).is_err());
    let mut conflicting = b.clone();
    conflicting["recipient"] = first["change"].clone();
    assert_eq!(prepare(&c, &conflicting).unwrap_err().code, "draft_queued");
    assert!(hold(&a).is_err());
    b["review_id"] = old["review_id"].clone();
    assert!(hold(&b).is_err());
    b.as_object_mut().unwrap().remove("review_id");
    let second = prepare(&c, &b).unwrap();
    assert_ne!(first["change"], second["change"]);
    b["review_id"] = second["review_id"].clone();
    let two = hold(&b).unwrap();
    assert_eq!(two["queued"]["others"][0], one["queued"]);
    assert_eq!(two["held"].as_object().unwrap().len(), 2);
    assert_eq!(
        two["held"][b["outpoint"].as_str().unwrap()],
        second["proposal_txid"]
    );
    let action = |s: &str, p: &Value| {
        signers::dispatch(
            &c,
            &json!({"action":s,"wallet":"w","revision":p["queued"]["revision"]}),
        )
    };
    assert_eq!(action("resume", &one).unwrap()["change"], first["change"]);
    assert_eq!(
        action("discard", &one).unwrap()["queued"]["revision"],
        two["queued"]["revision"]
    );
    let resumed = action("resume", &two).unwrap();
    assert_eq!(resumed["change"], second["change"]);
    assert_eq!(resumed["revision"], two["queued"]["revision"]);
    assert!(action("discard", &one).is_err());
    let other = "ab".repeat(32);
    c.execute(
        "UPDATE wallet_utxos SET spent_by=? WHERE outpoint=?",
        params![other, b["outpoint"].as_str().unwrap()],
    )
    .unwrap();
    let queued = queue::for_wallet(&c, "p", "w").unwrap().unwrap();
    assert_eq!(queued["conflict_txids"], json!([other]));
    assert_eq!(inbox()["items"][0].as_object().unwrap().len(), 6);
    assert!(action("resume", &two).is_err());
    c.execute(
        "UPDATE wallet_utxos SET spent_by='other' WHERE outpoint=?",
        [b["outpoint"].as_str().unwrap()],
    )
    .unwrap();
    assert_eq!(inbox()["items"][0]["conflict"], true);
    assert!(action("resume", &two).is_err());
    assert!(action("discard", &two).unwrap()["queued"].is_null());
    assert_eq!(inbox()["count"], 0);
}

#[test]
fn organizer_is_local_revision_bound_and_applies_to_rebuilt_transactions() {
    let (c, mut args) = book(false);
    args["recipient"] = json!("tb1qru0378clru0378clru0378clru0378clnfp0rf");
    let edit = |rev: u64, k: &str, key: &Value, value: Value| {
        signers::dispatch(
            &c,
            &json!({"action":"organize","wallet":"w","revision":rev,"kind":k,"subjects":[key],"detail":value}),
        )
    };
    let op = &args["outpoint"];
    let address = &args["recipient"];
    let mut exported = args.clone();
    export(&c, &mut exported);
    edit(0, "coin", op, json!({"locked":true,"tag":"Cold"})).unwrap();
    assert!(prepare(&c, &exported).is_err());
    assert!(edit(0, "coin", op, json!({"locked":false})).is_err());
    edit(1, "coin", op, json!({"locked":false})).unwrap();
    edit(
        2,
        "collection",
        &json!("Cold"),
        json!({"color":1,"locked":true}),
    )
    .unwrap();
    assert!(prepare(&c, &args).is_err());
    edit(3, "coin", op, json!({"tag":""})).unwrap();
    prepare(&c, &args).unwrap();
    assert!(edit(
        4,
        "policy",
        &json!("send"),
        json!({"limit":null,"allowlist":true})
    )
    .is_err());
    assert!(edit(
        4,
        "contact",
        address,
        json!({"favorite":true,"name":"Vendor","amount":4500})
    )
    .is_err());
    edit(4, "policy", &json!("send"), json!({"limit":1})).unwrap();
    assert!(prepare(&c, &exported).is_err());
    edit(5, "policy", &json!("send"), json!({"limit":null})).unwrap();
    prepare(&c, &exported).unwrap();
    assert!(signers::inspection(&c, &json!({"wallet":"w","action":"organize"})).is_err());
    assert!(
        signers::inspection(&c, &json!({"wallet":"w","action":"summary"}))
            .unwrap()
            .get("workspace")
            .is_none()
    );
}

#[test]
fn external_review_requires_exact_bdk_reconstruction_and_wallet_prevouts() {
    for multi in [true, false] {
        let (c, mut args) = book(multi);
        let (_, mut p) = export(&c, &mut args);
        let open = |p: &Psbt| external::open(&c, &json!({"wallet":"w","open":p.serialize()}));
        let request = open(&p).unwrap();
        let review = signatures::checked(&c, &request, false).unwrap().0;
        assert_eq!(review["external"], true);
        assert!(review["signed_by"].as_array().unwrap().is_empty());
        let before = p.clone();
        p.inputs[0].witness_utxo.as_mut().unwrap().value = Amount::from_sat(1);
        assert!(open(&p).is_err());
        p = before.clone();
        p.unsigned_tx.output.swap(0, 1);
        assert!(open(&p).is_err());
        p = before.clone();
        p.unsigned_tx.input[0].sequence = bitcoin::Sequence::MAX;
        assert!(open(&p).is_err());
        p = before.clone();
        p.unsigned_tx.input[0].previous_output = OutPoint::null();
        assert!(open(&p).is_err());
        p = before;
        p.unsigned_tx.lock_time = bitcoin::absolute::LockTime::ZERO;
        assert!(open(&p).is_ok());
    }
}

#[test]
fn taproot_key_path_uses_local_origins_and_refuses_tampering() {
    use bitcoin::{
        bip32::{DerivationPath, Xpriv, Xpub},
        secp256k1::Secp256k1,
        Network,
    };
    let secp = Secp256k1::new();
    let master = Xpriv::new_master(Network::Signet, &[19; 32]).unwrap();
    let account = master
        .derive_priv(&secp, &"m/86'/1'/0'".parse::<DerivationPath>().unwrap())
        .unwrap();
    let fp = master.fingerprint(&secp);
    let pk = Xpub::from_priv(&secp, &account);
    let desc = |branch| format!("tr([{fp}/86'/1'/0']{pk}/{branch}/*)");
    let c = empty();
    let mut args = fixture::populate(&c, Some("signet"), desc(0), desc(1));
    args["recipient"] = json!("tb1qru0378clru0378clru0378clru0378clnfp0rf");
    let (view, mut p) = export(&c, &mut args);
    assert_eq!(view["taproot"], true);
    let receive = setup::preview(&c, &json!({"wallet":"w"})).unwrap();
    assert_eq!(receive["device_display"], false);
    assert!(p.sign(&master, &secp).is_ok());
    let check =
        |p: &Psbt| signatures::checked(&c, &json!({"proposal":args,"signed":p.serialize()}), false);
    let (review, tx) = check(&p).unwrap();
    assert_eq!(review["signed_by"], json!([fp.to_string()]));
    let tx = tx.unwrap();
    let mut bad = p.clone();
    bad.inputs[0].tap_key_sig.as_mut().unwrap().sighash_type =
        bitcoin::sighash::TapSighashType::None;
    assert!(check(&bad).is_err());
    let mut corrupt = p.inputs[0].tap_key_sig.unwrap().signature.serialize();
    corrupt[12] ^= 1;
    bad.inputs[0].tap_key_sig = p.inputs[0].tap_key_sig;
    bad.inputs[0].tap_key_sig.as_mut().unwrap().signature =
        bitcoin::secp256k1::schnorr::Signature::from_slice(&corrupt).unwrap();
    assert!(check(&bad).is_err());
    p.inputs[0].tap_key_sig = None;
    p.inputs[0].final_script_witness = Some(tx.input[0].witness.clone());
    assert!(check(&p).unwrap().1.is_some());
    assert!(signatures::checked(&c, &json!({"proposal":args}), true).is_err());
    super::observed_tests::verify_synced(&c, tx, 1, &fp.to_string(), "");
}

#[test]
fn note_and_change_collection_are_bound_to_the_actual_transaction() {
    let (c, mut args) = book(false);
    let (view, p) = export(&c, &mut args);
    let txid = p.unsigned_tx.compute_txid().to_string();
    let note = |id: &str| {
        signers::dispatch(
            &c,
            &json!({"wallet":"w","action":"organize","kind":"note","revision":0,"proposal":args,"subjects":[id],"detail":{"text":"Invoice 82","change":"Reserve"}}),
        )
    };
    assert!(note(&"00".repeat(32)).is_err());
    let saved = note(&txid).unwrap();
    assert_eq!(saved["workspace"]["note"][&txid], "Invoice 82");
    assert_eq!(
        saved["workspace"]["coin"][format!("{txid}:1")]["tag"],
        "Reserve"
    );
    let unchanged = prepare(&c, &args).unwrap();
    assert_eq!(unchanged["review_id"], view["review_id"]);
    assert!(!unchanged.to_string().contains("Invoice 82"));
}

#[test]
fn previous_recipient_rule_stays_private_and_requires_explicit_removal() {
    use kassiber_store::optional::{self, BITCOIN_WORKSPACE};
    let (c, mut args) = book(false);
    let addr = "tb1qru0378clru0378clru0378clru0378clnfp0rf";
    args["recipient"] = json!(addr);
    optional::ensure(&c, BITCOIN_WORKSPACE).unwrap();
    c.execute_batch(r#"INSERT INTO bitcoin_workspace_events VALUES
        ('w','p',1,'policy','send','{"limit":null,"allowlist":true}'),
        ('w','p',2,'contact','tb1qru0378clru0378clru0378clru0378clnfp0rf','{"name":"Private vendor","favorite":true}');"#).unwrap();
    let summary = signers::summary(&c, "w", false, true).unwrap();
    assert_eq!(summary["workspace"]["revision"], 2);
    assert!(summary["workspace"].get("contact").is_none());
    assert!(!summary.to_string().contains(addr));
    assert!(!summary.to_string().contains("Private vendor"));
    let save = |rev: u64, detail: Value| {
        signers::dispatch(
            &c,
            &json!({"wallet":"w","action":"organize","revision":rev,"kind":"policy","subjects":["send"],"detail":detail}),
        )
    };
    prepare(&c, &args).unwrap();
    let state = save(2, json!({"limit":null})).unwrap();
    assert_eq!(state["workspace"]["policy"]["send"]["allowlist"], true);
    assert!(save(3, json!({"limit":null,"allowlist":false})).is_err());
    c.execute(
        "INSERT INTO bitcoin_workspace_events VALUES ('w','p',4,'contact',?1,'null')",
        [addr],
    )
    .unwrap();
    assert!(prepare(&c, &args).is_err());
    assert!(save(3, json!({"limit":null,"clear_restriction":true})).is_err());
    save(4, json!({"limit":null,"clear_restriction":true})).unwrap();
    prepare(&c, &args).unwrap();
}

#[test]
fn absolute_height_is_bound_for_standard_and_fee_inclusive_outputs() {
    for inclusive in [true, false] {
        let (c, mut args) = book(false);
        if inclusive {
            args["subtract_fee_from"] = json!(0);
        }
        for value in [json!(0), json!(500000000), json!("120"), json!(-1)] {
            args["lock_height"] = value;
            assert!(prepare(&c, &args).is_err());
        }
        args["lock_height"] = json!(120);
        let (r, p) = export(&c, &mut args);
        assert!(p.unsigned_tx.is_lock_time_enabled());
        assert_eq!(r["lock_time"], 120);
        assert_eq!(r["waiting_height"], true);
        let imported = external::open(&c, &json!({"wallet":"w","open":p.serialize()})).unwrap();
        assert_eq!(imported["proposal"]["lock_height"], 120);
        args["lock_height"] = json!(100);
        assert!(prepare(&c, &args).is_err());
        args.as_object_mut().unwrap().remove("review_id");
        assert_eq!(prepare(&c, &args).unwrap()["waiting_height"], false);
    }
}

#[test]
fn previous_outputs_are_matched_by_script_in_review_order() {
    let (c, mut args) = book(false);
    let wallet = setup::synced(&c, "p", "w", "signet", None).unwrap();
    let (_, mut p) = export(&c, &mut args);
    assert!(signatures::reused_outputs(&wallet, &p, None).is_empty());
    p.unsigned_tx.output[0].script_pubkey = p.inputs[0]
        .witness_utxo
        .as_ref()
        .unwrap()
        .script_pubkey
        .clone();
    assert_eq!(signatures::reused_outputs(&wallet, &p, None), vec![0]);
    p.unsigned_tx.output.swap(0, 1);
    assert_eq!(signatures::reused_outputs(&wallet, &p, None), vec![1]);
    let original = p.unsigned_tx.input[0].previous_output.txid;
    assert!(signatures::reused_outputs(&wallet, &p, Some(original)).is_empty());
    p.unsigned_tx.output[0] = p.unsigned_tx.output[1].clone();
    assert_eq!(signatures::reused_outputs(&wallet, &p, None), vec![0, 1]);
}

#[test]
fn confirmation_tracking_follows_local_observations_and_reorganizations() {
    let (c, _) = book(false);
    let id = "ab".repeat(32);
    let status = || {
        signers::dispatch(&c,&json!({"action":"inbox","offset":0,"sent":[{"wallet":"w","txid":id},{"wallet":"x","txid":id}]})).unwrap()["tracked"].clone()
    };
    assert_eq!(status(), json!([null, null]));
    c.execute("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,occurred_at,
        direction,asset,amount,fee,created_at) VALUES('payment','ws','p','w',?1,'txid','receipt','2026','outbound','BTC',100000000,4000,'2026')",
        [&id]).unwrap();
    assert_eq!(status(), json!([{"id":"payment","confirmed":false},null]));
    c.execute(
        "UPDATE transactions SET confirmed_at='2026-12-01' WHERE id='payment'",
        [],
    )
    .unwrap();
    assert_eq!(status()[0]["confirmed"], true);
    c.execute(
        "UPDATE transactions SET confirmed_at=NULL WHERE id='payment'",
        [],
    )
    .unwrap();
    assert_eq!(status()[0]["confirmed"], false);
}

#[test]
fn quote_hints_distinguish_batches_change_and_named_groups() {
    let (c, mut args) = book(false);
    let (_, p) = export(&c, &mut args);
    let mut outputs = p.unsigned_tx.output;
    outputs[0].value = Amount::from_sat(200_000);
    outputs[1].value = Amount::from_sat(12345);
    let mut op = p.unsigned_tx.input[0].previous_output;
    let first = op;
    op.vout += 1;
    let tags =
        json!({"coin":{(first.to_string()):{"tag":"Savings"},(op.to_string()):{"tag":"Other"}}});
    let hints = |outputs: &[bitcoin::TxOut], mine: Value| {
        payment::privacy_hints(outputs, &[first, op], &tags, &mine)
    };
    let a = hints(&outputs, json!([false, true]));
    assert_eq!(a["round"], true);
    assert_eq!(a["groups"], true);
    assert_eq!(a["batch"], false);
    assert_eq!(hints(&outputs, json!([true, true]))["round"], false);
    outputs[0].script_pubkey =
        bitcoin::ScriptBuf::from_bytes(vec![0x51, 32].into_iter().chain([0; 32]).collect());
    let b = hints(&outputs, json!([false, false]));
    assert_eq!(b["mixed"], true);
    assert_eq!(b["batch"], true);
    assert_eq!(b["round"], false);
    outputs[1] = outputs[0].clone();
    assert_eq!(hints(&outputs, json!([false, false]))["repeated"], true);
}

#[test]
fn privacy_self_spend_is_separate_from_payment_and_binds_both_internal_outputs() {
    for multi in [false, true] {
        let (c, mut a) = book(multi);
        a["amount_sat"] = json!("40000");
        let mut b = a.clone();
        let normal = prepare(&c, &a).unwrap();
        a["self_spend"] = json!(true);
        let (view, psbt) = export(&c, &mut a);
        let own = &view["self_spend"];
        let i = own["index"].as_u64().unwrap() as usize;
        assert_eq!(view["rbf"], true);
        assert_eq!(view["amount_sat"], normal["amount_sat"]);
        assert_eq!(view["recipient"], normal["recipient"]);
        assert_eq!(own["amount_sat"], view["amount_sat"]);
        assert_ne!(own["address"], view["change"]);
        assert_eq!(view["wallet_outputs"][i], true);
        assert!(view["fee_sat"].as_u64().unwrap() > normal["fee_sat"].as_u64().unwrap());
        let outs = &psbt.unsigned_tx.output;
        assert_eq!(outs.len(), 3);
        assert_eq!(outs[i].value, outs[1 - i].value);
        assert_eq!(
            bitcoin::Address::from_script(&outs[i].script_pubkey, bitcoin::Network::Signet)
                .unwrap()
                .to_string(),
            own["address"]
        );
        let saved =
            signers::dispatch(&c, &json!({"action":"queue","wallet":"w","proposal":a})).unwrap();
        let resumed = signers::dispatch(
            &c,
            &json!({"action":"resume","wallet":"w","revision":saved["queued"]["revision"]}),
        )
        .unwrap();
        assert_eq!(resumed["self_spend"], *own);
        b["outpoint"] = json!(a["outpoint"].as_str().unwrap().replace(":0", ":1"));
        b["amount_sat"] = json!("15000");
        b["self_spend"] = json!(true);
        let next = prepare(&c, &b).unwrap();
        for address in [&next["change"], &next["self_spend"]["address"]] {
            assert_ne!(address, &view["change"]);
            assert_ne!(address, &own["address"]);
        }
        b["subtract_fee_from"] = json!(0);
        assert!(prepare(&c, &b).is_err());
        a.as_object_mut().unwrap().remove("self_spend");
        assert!(prepare(&c, &a).is_err());
    }
}
