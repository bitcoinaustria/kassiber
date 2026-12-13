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
