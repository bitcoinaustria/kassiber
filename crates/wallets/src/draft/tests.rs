use super::fixture::{seed, A, B};
use super::observed_tests::{empty, external, simulated, verify_synced};
use super::*;
use bitcoin::{Network, Psbt};

fn book(multi: bool) -> (Connection, Value) {
    fixture(multi, Some("signet"))
}
fn fixture(multi: bool, binding: Option<&str>) -> (Connection, Value) {
    let conn = empty();
    let args = seed(&conn, multi, binding);
    (conn, args)
}

#[test]
fn address_pages_are_bounded_local_and_do_not_advance_the_wallet() {
    for multi in [false, true] {
        let (conn, _) = book(multi);
        let before = conn.total_changes();
        let current = setup::preview(&conn, &json!({"wallet":"w"})).unwrap();
        let snapshot = signers::policy_snapshot(&conn, "w").unwrap();
        assert_eq!(current["account_id"], snapshot.account_id);
        assert_eq!(current["policy_id"], snapshot.policy_id);
        let page = |branch: i64, index: i64, count: i64| {
            setup::preview(
                &conn,
                &json!({"wallet":"w","address_page":{"branch":branch,"index":index,"count":count}}),
            )
        };
        let deposit = page(0, 0, 50).unwrap();
        let change = page(1, 0, 50).unwrap();
        assert_eq!(deposit["rows"][0]["balance_sat"], 200000);
        assert_eq!(deposit["rows"][1]["coins"], 1);
        assert_eq!(deposit["rows"][2]["address"], current["address"]);
        assert_eq!(deposit["rows"][2]["outputs"], 0);
        assert_ne!(deposit["rows"][0]["address"], change["rows"][0]["address"]);
        assert_eq!(page(1, 49, 1).unwrap()["rows"][0], change["rows"][49]);
        assert_eq!(
            page(0, 2147483647, 100).unwrap()["rows"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        for request in [
            (0, -1, 50),
            (1, 2147483648, 1),
            (2, 0, 1),
            (0, 0, 101),
            (0, 0, 0),
        ] {
            assert!(page(request.0, request.1, request.2).is_err());
        }
        assert!(!deposit.to_string().contains("tpub"));
        let mut req = json!({"wallet":"w","inspect":{"branch":1,"index":0,"address":change["rows"][0]["address"],"network":"signet"}});
        let inspected = setup::preview(&conn, &req).unwrap();
        assert_eq!(inspected["branch"], 1);
        assert_eq!(inspected["account_id"], snapshot.account_id);
        assert_eq!(inspected["policy_id"], snapshot.policy_id);
        req["inspect"]["branch"] = json!(0);
        assert!(setup::preview(&conn, &req).is_err());
        req["inspect"]["address"] = deposit["rows"][0]["address"].clone();
        let coins = setup::preview(&conn, &req).unwrap();
        assert_eq!(coins["utxos"].as_array().unwrap().len(), 1);
        assert_eq!(coins["utxos"][0]["amount_sat"], 200000);
        if multi {
            req["message"] = json!("proof");
            req["signature"] = json!("ignored");
            assert!(setup::preview(&conn, &req).is_err());
        }
        assert_eq!(
            setup::preview(&conn, &json!({"wallet":"w"})).unwrap(),
            current
        );
        assert_eq!(before, conn.total_changes());
    }
}

#[test]
fn review_and_export_single_sig_and_multisig_without_writes() {
    for multi in [false, true] {
        let (conn, mut args) = book(multi);
        let before = conn.total_changes();
        let review = prepare(&conn, &args).unwrap();
        assert!(review.get("psbt").is_none());
        assert!(!review.to_string().contains("tpub"));
        args["review_id"] = review["review_id"].clone();
        let exported = prepare(&conn, &args).unwrap();
        let bytes: Vec<u8> = serde_json::from_value(exported["psbt"].clone()).unwrap();
        let psbt = Psbt::deserialize(&bytes).unwrap();
        let structure = crate::psbt::decode_structure(&bytes).unwrap();
        assert_eq!(structure["inputs"].as_array().unwrap().len(), 1);
        assert!(psbt.xpub.is_empty());
        assert_eq!(psbt.inputs.len(), 1);
        assert!(psbt.inputs[0].partial_sigs.is_empty());
        assert_eq!(review["input_values_sat"], json!([review["input_sat"]]));
        let origins = psbt.inputs[0]
            .bip32_derivation
            .values()
            .map(|(fp, _)| fp.to_string())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(review["fingerprints"], json!(origins));
        assert_eq!(
            psbt.inputs[0].bip32_derivation.len(),
            if multi { 3 } else { 1 }
        );
        assert_eq!(psbt.inputs[0].witness_script.is_some(), multi);
        assert_eq!(
            psbt.unsigned_tx.input[0].previous_output.to_string(),
            args["outpoint"]
        );
        assert_eq!(psbt.unsigned_tx.output.len(), 2);
        for (i, key, amount) in [(0, "recipient", "amount_sat"), (1, "change", "change_sat")] {
            let output = &psbt.unsigned_tx.output[i];
            assert_eq!(
                Address::from_script(&output.script_pubkey, Network::Signet)
                    .unwrap()
                    .to_string(),
                review[key]
            );
            assert_eq!(output.value.to_sat(), review[amount]);
        }
        assert_eq!(psbt.fee().unwrap().to_sat(), review["fee_sat"]);
        assert_eq!(conn.total_changes(), before);
        args["amount_sat"] = json!("99999");
        assert_eq!(prepare(&conn, &args).unwrap_err().code, "draft_stale");
        args["amount_sat"] = json!("100000");
        conn.execute("UPDATE chain_observer_instances SET state_epoch=2", [])
            .unwrap();
        assert_eq!(prepare(&conn, &args).unwrap_err().code, "draft_stale");
    }
}

#[test]
fn history_seeks_by_event_id_even_if_new_signatures_arrive() {
    let (conn, _) = book(true);
    let mut args = json!({"action":"list","wallet":"w"});
    let current = signers::dispatch(&conn, &args).unwrap();
    let policy = &current["policy"];
    let fp = current["names"].as_object().unwrap().keys().next().unwrap();
    let names = json!({fp:"Test"}).to_string();
    let tx = kassiber_store::write_transaction(&conn).unwrap();
    kassiber_store::optional::ensure(&tx, kassiber_store::optional::BITCOIN_SIGNERS).unwrap();
    tx.execute("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<10000)
        INSERT INTO bitcoin_signer_events(profile_id,wallet_id,policy,kind,evidence,txid,names_json,recorded_at)
        SELECT 'p','w',?,'psbt',json_array(printf('%064x',i),NULL,json_array(?)),printf('%064x',i),?,'2026' FROM n",params![policy.as_str().unwrap(),fp,names]).unwrap();
    tx.commit().unwrap();
    let first = signers::dispatch(&conn, &args).unwrap();
    assert_eq!(first["events"].as_array().unwrap().len(), 10);
    assert_eq!(first["events"][9]["txid"], format!("{:064x}", 9991));
    let mut grouped = json!({"wallet":"w","action":"transactions"});
    let page = signers::inspection(&conn, &grouped).unwrap();
    assert_eq!(page["next"], first["next"]);
    assert_eq!(page["events"][0]["checks"], 1);
    assert!(page["events"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e["row"].is_null()));
    grouped["through"] = page["next"].clone();
    args["through"] = first["next"].clone();
    conn.execute("INSERT INTO bitcoin_signer_events(profile_id,wallet_id,policy,kind,evidence,txid,names_json,recorded_at)
        VALUES('p','w',?,'psbt',json_array(printf('%064x',10001),NULL,json_array(?)),printf('%064x',10001),?,'2026')",params![policy.as_str().unwrap(),fp,names]).unwrap();
    let second = signers::dispatch(&conn, &args).unwrap();
    assert_eq!(second["events"][0]["txid"], format!("{:064x}", 9990));
    let next = signers::inspection(&conn, &grouped).unwrap();
    assert_eq!(next["events"][0]["txid"], second["events"][0]["txid"]);
    assert_eq!(next["next"], second["next"]);
    args["through"] = json!(3);
    let last = signers::dispatch(&conn, &args).unwrap();
    assert_eq!(last["events"].as_array().unwrap().len(), 3);
    assert!(last["next"].is_null());
}

#[test]
fn queue_is_explicit_bound_to_the_review_and_revalidated_before_resume() {
    let (conn, mut proposal) = book(true);
    let initial = proposal.clone();
    proposal["review_id"] = prepare(&conn, &proposal).unwrap()["review_id"].clone();
    let save = json!({"action":"queue","wallet":"w","proposal":proposal});
    let saved = signers::dispatch(&conn, &save).unwrap();
    assert!(saved["queued"].get("psbt").is_none());
    assert_eq!(saved["queued"]["signed_count"], 0);
    assert!(saved["queued"].get("signed_by").is_none());
    assert!(saved["queued"].get("names").is_none());
    assert_eq!(prepare(&conn, &initial).unwrap_err().code, "draft_queued");
    assert!(signers::dispatch(&conn, &save).is_err());
    let mut resume = json!({"action":"resume","wallet":"w","revision":saved["queued"]["revision"]});
    let restored = signers::dispatch(&conn, &resume).unwrap();
    assert_eq!(restored["review_id"], proposal["review_id"]);
    assert_eq!(restored["psbt"], prepare(&conn, &proposal).unwrap()["psbt"]);
    conn.execute(
        "UPDATE chain_observer_instances SET state_epoch=state_epoch+1",
        [],
    )
    .unwrap();
    assert!(signers::dispatch(&conn, &resume).is_err());
    resume["action"] = json!("discard");
    signers::dispatch(&conn, &resume).unwrap();
    assert!(signers::dispatch(&conn, &resume).is_err());
    assert!(prepare(&conn, &initial).is_ok());
}

#[test]
fn refuses_invalid_inputs_and_unsafe_fees() {
    let (conn, args) = book(false);
    for (field, val) in [
        ("amount_sat", "0"),
        ("amount_sat", "1.1"),
        ("amount_sat", "1e5"),
        ("amount_sat", "500"),
        ("amount_sat", "199700"),
        ("amount_sat", "200000"),
        ("sat_vb", "0"),
        ("sat_vb", "100"),
        ("sat_vb", "101"),
        ("recipient", "1BoatSLRHtKNngkdXEeobR76b53LETtpyT"),
        ("wallet", "elsewhere"),
        ("outpoint", "bad"),
        ("file", "anywhere"),
        ("review_id", "no"),
    ] {
        let mut bad = args.clone();
        bad[field] = json!(val);
        assert!(prepare(&conn, &bad).is_err(), "{field} {val}");
    }
}

#[test]
fn rejects_stale_inventory_unbound_books_and_wrong_change() {
    let (conn, args) = book(false);
    for sql in [
        "UPDATE wallet_utxos SET spent_at='now'",
        "UPDATE wallet_utxos SET amount=amount+1",
        "UPDATE wallet_utxos SET script_pubkey='00'",
        "UPDATE wallet_utxos SET outpoint='another'",
        "UPDATE wallet_utxo_refreshes SET last_seen_at='newer'",
        "UPDATE wallet_utxo_refreshes SET backend_name='another'",
        "UPDATE wallet_utxos SET confirmation_status='mempool'",
        "UPDATE freshness_source_states SET status='partially_stale'",
        "UPDATE freshness_source_states SET checkpoint_json='{}'",
        "UPDATE settings SET value='other' WHERE key='context_profile'",
    ] {
        let (db, _) = book(false);
        db.execute(
            &format!(
                "{sql}{}",
                if sql.starts_with("UPDATE wallet_utxos SET") {
                    " WHERE id='u'"
                } else {
                    ""
                }
            ),
            [],
        )
        .unwrap();
        assert!(prepare(&db, &args).is_err(), "{sql}");
    }
    for network_id in [Some("regtest"), None] {
        let (db, _) = fixture(false, network_id);
        assert_eq!(prepare(&db, &args).unwrap_err().code, "draft_unsupported");
    }
    let change = format!("wpkh({B}/1/*)");
    let config = json!({"descriptor":format!("wpkh({A}/0/*)"),"change_descriptor":change,"network":"signet"});
    conn.execute("UPDATE wallets SET config_json=?", [config.to_string()])
        .unwrap();
    assert_eq!(prepare(&conn, &args).unwrap_err().code, "draft_unsupported");
}

use bitcoin::{
    bip32::{DerivationPath, Xpriv, Xpub},
    secp256k1::Secp256k1,
};

#[test]
fn address_proof_is_bound_to_the_message_branch_and_key() {
    use bitcoin::{
        base64::{engine::general_purpose::STANDARD, Engine},
        hashes::Hash,
    };
    let (master, key) = simulated(42, false);
    let (tmp, _) = book(false);
    let v = setup::preview(
        &tmp,
        &json!({"network":"signet","signers":[key],"required":1}),
    )
    .unwrap();
    let (receive, change) = v["material"].as_str().unwrap().split_once('\n').unwrap();
    let db = empty();
    fixture::populate(&db, Some("signet"), receive.to_owned(), change.to_owned());
    let before = db.total_changes();
    for branch in [0, 1] {
        let loc = json!({"branch":branch,"index":42,"count":1});
        let page = setup::preview(&db, &json!({"wallet":"w","address_page":loc})).unwrap();
        let addr = &page["rows"][0]["address"];
        let secp = Secp256k1::new();
        let path: DerivationPath = format!("84'/1'/0'/{branch}/42").parse().unwrap();
        let child = master.derive_priv(&secp, &path).unwrap();
        let msg = "Kassiber test challenge 1234";
        let mut request = json!({"wallet":"w","inspect":{"branch":branch,"index":42,"address":addr,"network":"signet"},"message":msg,"bip322_request":true});
        let challenge = setup::preview(&db, &request).unwrap();
        let mut signed = bitcoin::Psbt::deserialize(
            &STANDARD
                .decode(challenge["challenge"].as_str().unwrap())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            signed.inputs[0].bip32_derivation.values().next().unwrap().1,
            path
        );
        assert_eq!(
            signed.unknown[&bitcoin::psbt::raw::Key {
                type_value: 0x09,
                key: vec![]
            }],
            msg.as_bytes()
        );
        assert!(signed.sign(&master, &secp).is_ok());
        request.as_object_mut().unwrap().remove("bip322_request");
        request["signature"] = json!(STANDARD.encode(signed.serialize()));
        let proof = setup::preview(&db, &request).unwrap();
        assert_eq!(proof["verified"], true);
        assert!(proof["simple"].as_str().unwrap().starts_with("smp"));
        request["message"] = json!("Changed");
        assert!(setup::preview(&db, &request).is_err());
        let sig = secp.sign_ecdsa_recoverable(
            &bitcoin::secp256k1::Message::from_digest(
                bitcoin::sign_message::signed_msg_hash(msg).to_byte_array(),
            ),
            &child.private_key,
        );
        let mut bytes = bitcoin::sign_message::MessageSignature::new(sig, true).serialize();
        let mut req = json!({"wallet":"w","inspect":{"branch":branch,"index":42,"address":addr,"network":"signet"},"message":msg,"signature":STANDARD.encode(bytes)});
        assert!(setup::preview(&db, &req).is_err());
        bytes[0] += 8;
        req["signature"] = json!(STANDARD.encode(bytes));
        let verified = setup::preview(&db, &req).unwrap();
        assert_eq!(verified["verified"], true);
        assert!(verified.get("accounts").is_none());
        req["message"] = json!("Another message");
        assert!(setup::preview(&db, &req).is_err());
        req["message"] = json!(msg);
        req["inspect"]["branch"] = json!(1 - branch);
        assert!(setup::preview(&db, &req).is_err());
    }
    assert_eq!(before, db.total_changes());
}

#[test]
fn setup_checks_origins_policy_and_duplicates() {
    let (conn, _) = book(false);
    let (_, a) = simulated(1, false);
    let mut args = json!({"network":"signet","required":1,"signers":[a]});
    let v = setup::preview(&conn, &args).unwrap();
    assert!(v["receive"].as_str().unwrap().starts_with("tb1q"));
    assert_ne!(v["receive"], v["change"]);
    let record = json!({"xfp":a["fingerprint"],"bip84":{"xpub":a["key"],"deriv":a["path"]}});
    args["signers"][0] = json!({"key":record.to_string()});
    assert_eq!(setup::preview(&conn, &args).unwrap(), v);
    for value in [
        json!({"key":"xprv"}),
        simulated(1, true).1,
        json!({"key":a["key"],"path":"m/84'/0'/0'","fingerprint":"f1a2b3c4"}),
    ] {
        args["signers"][0] = value;
        assert!(setup::preview(&conn, &args).is_err());
    }
    let b = simulated(1, true).1;
    args["signers"] = json!([b, b]);
    assert_eq!(
        setup::preview(&conn, &args).unwrap_err().code,
        "signer_duplicate"
    );
}
#[test]
fn hardware_roundtrip_rejects_tampering_and_only_submits_on_explicit_confirmation() {
    use kassiber_net::{test_support::FakeElectrum, Gate, Ledger, Offline};
    for multi in [false, true] {
        let keys = (1..=if multi { 3 } else { 1 })
            .map(|n| simulated(n, multi))
            .collect::<Vec<_>>();
        let (temp, _) = book(false);
        let preview=setup::preview(&temp,&json!({"network":"signet","required":if multi{2}else{1},"signers":keys.iter().map(|k|k.1.clone()).collect::<Vec<_>>()})).unwrap();
        let (receive, change) = preview["material"]
            .as_str()
            .unwrap()
            .split_once('\n')
            .unwrap();
        let conn = empty();
        let mut proposal =
            super::fixture::populate(&conn, Some("signet"), receive.into(), change.into());
        let view = setup::preview(&conn, &json!({"wallet":"w"})).unwrap();
        assert_eq!(view["index"], 2);
        assert!(view["address"].as_str().unwrap().starts_with("tb1q"));
        assert_eq!(view["device_display"], true);
        assert!(view.get("accounts").is_none() && view.get("policy").is_none());
        assert!(view["path"].as_str().unwrap().ends_with("/0/2"));
        let display = json!({"wallet":"w","display_address":view["address"],"index":view["index"],"network":"signet"});
        let checked = setup::preview(&conn, &display).unwrap();
        assert_eq!(checked["accounts"].as_object().unwrap().len(), keys.len());
        assert!(checked["policy"].as_str().unwrap().contains("/<0;1>/*"));
        for (field, wrong) in [
            ("index", json!(3)),
            ("network", json!("test")),
            ("display_address", json!("other")),
        ] {
            let mut changed = display.clone();
            changed[field] = wrong;
            assert!(setup::preview(&conn, &changed).is_err());
        }
        if multi {
            proposal["additional"] = json!([proposal["outpoint"]]);
            assert!(prepare(&conn, &proposal).is_err());
            proposal["additional"] =
                json!([proposal["outpoint"].as_str().unwrap().replace(":0", ":1")]);
            proposal["amount_sat"] = json!("220000");
        }
        proposal["review_id"] = prepare(&conn, &proposal).unwrap()["review_id"].clone();
        let original = prepare(&conn, &proposal).unwrap();
        let p = Psbt::deserialize(
            &serde_json::from_value::<Vec<u8>>(original["psbt"].clone()).unwrap(),
        )
        .unwrap();
        let txid = p.unsigned_tx.compute_txid().to_string();
        let header = bitcoin::consensus::encode::serialize_hex(
            &bitcoin::blockdata::constants::genesis_block(Network::Signet).header,
        );
        let list = json!([{"tx_hash":p.unsigned_tx.input[0].previous_output.txid.to_string(),"tx_pos":0,"height":100,"value":200000}]);
        let mut replies = vec![
            json!(["Fulcrum", "1.4"]),
            json!(header),
            json!(header),
            list,
            json!(txid),
        ];
        if multi {
            assert_eq!(original["input_sat"], 250000);
            assert_eq!(original["input_values_sat"], json!([200000, 50000]));
            assert_eq!(p.inputs.len(), 2);
            replies.insert(4,json!([{"tx_hash":p.unsigned_tx.input[1].previous_output.txid.to_string(),"tx_pos":1,"height":100,"value":50000}]));
        }
        let server = FakeElectrum::script(
            replies
                .iter()
                .enumerate()
                .map(|(i, r)| (1, format!("{}\n", json!({"id":i+1,"result":r}))))
                .collect(),
        )
        .unwrap();
        conn.execute("INSERT INTO backends(name,kind,url,created_at,updated_at) VALUES('testserver','electrum',?,'fixed','fixed')",[server.url()]).unwrap();
        let config = kassiber_setup::backends::Config::load_with_env(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/vectors/sync-service-missing.env")
                .as_path(),
            &Default::default(),
        )
        .unwrap();
        let online = Gate::new(|| Offline::Online, Ledger::default());
        if !multi {
            let mut future = proposal.clone();
            future.as_object_mut().unwrap().remove("review_id");
            future["lock_height"] = json!(234);
            let (_, unsigned) = super::payment_tests::export(&conn, &mut future);
            let approved = external(&unsigned, keys[0].0);
            let r = signatures::inspect(
                &conn,
                &config,
                &json!({"proposal":future,"previous":approved.serialize()}),
            )
            .unwrap();
            let send = json!({"proposal":future,"previous":r["psbt"],"confirmation":r["confirmation"],"txid":r["txid"],"confirm":"SEND"});
            assert_eq!(
                signatures::broadcast(&conn, &config, &send, &online)
                    .unwrap_err()
                    .code,
                "draft_stale"
            );
            assert!(server.requests().is_empty());
        }
        let signed = external(&p, keys[0].0);
        let mut args = json!({"proposal":proposal});
        if multi {
            let mut missing = signed.clone();
            missing.inputs[1].partial_sigs.clear();
            args["signed"] = json!(missing.serialize());
            assert!(signatures::inspect(&conn, &config, &args).is_err());
        }
        let mut tampered = signed.clone();
        tampered.unsigned_tx.output.swap(0, 1);
        args["signed"] = json!(tampered.serialize());
        assert!(signatures::inspect(&conn, &config, &args).is_err());
        let mut wrong = signed.clone();
        wrong.inputs[0]
            .partial_sigs
            .values_mut()
            .next()
            .unwrap()
            .sighash_type = bitcoin::EcdsaSighashType::None;
        args["signed"] = json!(wrong.serialize());
        assert!(signatures::inspect(&conn, &config, &args).is_err());
        let mut foreign = signed.clone();
        let sig = foreign.inputs[0].partial_sigs.pop_first().unwrap().1;
        let key = Xpub::from_priv(&Secp256k1::new(), &simulated(9, multi).0);
        foreign.inputs[0]
            .partial_sigs
            .insert(bitcoin::PublicKey::new(key.public_key), sig);
        args["signed"] = json!(foreign.serialize());
        assert!(signatures::inspect(&conn, &config, &args).is_err());
        let mut changed = p.clone();
        changed.unsigned_tx.output[0].value = Amount::from_sat(42);
        let mut invalid = external(&changed, keys[0].0);
        invalid.unsigned_tx = p.unsigned_tx.clone();
        args["signed"] = json!(invalid.serialize());
        assert!(signatures::inspect(&conn, &config, &args).is_err());
        let list = || signers::dispatch(&conn, &json!({"action":"list","wallet":"w"})).unwrap();
        assert_eq!(list()["events"], json!([]));
        args["signed"] = json!(signed.serialize());
        let mut review = signatures::inspect(&conn, &config, &args).unwrap();
        if multi {
            assert!(review.get("txid").is_none());
            let mut original = proposal.clone();
            original["recipient"] =
                json!(proposal["recipient"].as_str().unwrap().to_ascii_uppercase());
            let held = signers::dispatch(
                &conn,
                &json!({"action":"queue","wallet":"w","proposal":original}),
            )
            .unwrap();
            let update = json!({"action":"queue","wallet":"w","proposal":proposal,
                "previous":review["psbt"],"revision":held["queued"]["revision"]});
            let mut changed = update.clone();
            changed["proposal"]["amount_sat"] = json!("100001");
            assert!(signers::dispatch(&conn, &changed).is_err());
            let saved = signers::dispatch(&conn, &update).unwrap();
            assert!(signers::dispatch(&conn, &update).is_err());
            let revision = &saved["queued"]["revision"];
            let resumed = signers::dispatch(
                &conn,
                &json!({"action":"resume","wallet":"w","revision":revision}),
            )
            .unwrap();
            assert_eq!(resumed["signed_by"], review["signed_by"]);
            assert_eq!(resumed["psbt"], review["psbt"]);
            signers::dispatch(
                &conn,
                &json!({"action":"discard","wallet":"w","revision":revision}),
            )
            .unwrap();
            let partial =
                json!({"proposal":proposal,"previous":review["psbt"],"confirm":"SEND","txid":txid});
            assert!(signatures::broadcast(&conn, &config, &partial, &online).is_err());
            let mut raw = partial.clone();
            raw["export_tx"] = json!(true);
            assert!(signatures::inspect(&conn, &config, &raw).is_err());
            args["previous"] = review["psbt"].clone();
            assert!(signatures::inspect(&conn, &config, &args).is_err());
            args["signed"] = json!(external(&p, keys[1].0).serialize());
            review = signatures::inspect(&conn, &config, &args).unwrap();
        }
        assert_eq!(review["txid"], txid);
        let complete =
            json!({"action":"queue","wallet":"w","proposal":proposal,"previous":review["psbt"]});
        assert!(signers::dispatch(&conn, &complete).is_err());
        assert!(signers::summary(&conn, "w", false, true)
            .unwrap()
            .get("queued")
            .is_none());
        use miniscript::psbt::PsbtExt;
        let mut finalized =
            Psbt::deserialize(&serde_json::from_value::<Vec<u8>>(review["psbt"].clone()).unwrap())
                .unwrap();
        finalized
            .finalize_mut(&Secp256k1::verification_only())
            .unwrap();
        let finished = json!({"proposal":proposal,"signed":finalized.serialize()});
        assert_eq!(
            signatures::inspect(&conn, &config, &finished).unwrap()["txid"],
            txid
        );
        assert!(review.get("transaction_hex").is_none());
        let mut raw =
            json!({"proposal":proposal,"previous":review["psbt"],"export_tx":true,"txid":txid});
        let exported = signatures::inspect(&conn, &config, &raw).unwrap();
        assert_eq!(
            exported["transaction_hex"],
            bitcoin::consensus::encode::serialize_hex(
                &finalized.extract(&Secp256k1::verification_only()).unwrap()
            )
        );
        raw["txid"] = json!("other");
        assert!(signatures::inspect(&conn, &config, &raw).is_err());
        let mut send = json!({"proposal":proposal,"previous":review["psbt"],"confirmation":review["confirmation"],"txid":txid});
        assert!(signatures::broadcast(&conn, &config, &send, &online).is_err());
        send["confirm"] = json!("SEND");
        assert!(signatures::broadcast(
            &conn,
            &config,
            &send,
            &Gate::new(|| Offline::Offline, Ledger::default())
        )
        .is_err());
        let mut wrong = send.clone();
        wrong["txid"] = json!("other");
        assert!(signatures::broadcast(&conn, &config, &wrong, &online).is_err());
        let alternate = FakeElectrum::script(vec![]).unwrap();
        conn.execute(
            "UPDATE backends SET url=? WHERE name='testserver'",
            [alternate.url()],
        )
        .unwrap();
        assert_eq!(
            signatures::broadcast(&conn, &config, &send, &online)
                .unwrap_err()
                .code,
            "draft_stale"
        );
        assert!(alternate.requests().is_empty());
        conn.execute(
            "UPDATE backends SET url=? WHERE name='testserver'",
            [server.url()],
        )
        .unwrap();
        assert!(server.requests().is_empty());
        assert_eq!(
            signatures::broadcast(&conn, &config, &send, &online).unwrap()["txid"],
            txid
        );
        let requests = server.requests();
        assert_eq!(requests.len(), replies.len());
        let sent: Value = serde_json::from_str(requests.last().unwrap()).unwrap();
        assert_eq!(sent["method"], "blockchain.transaction.broadcast");
        let tx: bitcoin::Transaction =
            bitcoin::consensus::encode::deserialize_hex(sent["params"][0].as_str().unwrap())
                .unwrap();
        assert_eq!(tx.compute_txid().to_string(), txid);
        assert!(tx.input.iter().all(|i| !i.witness.is_empty()));

        // A server can drop the reply after accepting a payment. One attempt only.
        let lost = FakeElectrum::script(
            replies
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let reply = if i + 1 == replies.len() {
                        String::new()
                    } else {
                        format!("{}\n", json!({"id":i+1,"result":r}))
                    };
                    (1, reply)
                })
                .collect(),
        )
        .unwrap();
        conn.execute(
            "UPDATE backends SET url=? WHERE name='testserver'",
            [lost.url()],
        )
        .unwrap();
        let confirmed = signatures::inspect(&conn, &config, &finished).unwrap();
        send["confirmation"] = confirmed["confirmation"].clone();
        assert_eq!(
            signatures::broadcast(&conn, &config, &send, &online)
                .unwrap_err()
                .code,
            "broadcast_unknown"
        );
        assert_eq!(lost.requests().len(), replies.len());
        let mut roster = list();
        let events = roster["events"].clone();
        assert_eq!(events.as_array().unwrap().len(), if multi { 2 } else { 1 });
        assert_eq!(events[0]["source"], "psbt");
        assert_eq!(events[0]["txid"], txid);
        assert_eq!(
            events[0]["names"].as_object().unwrap().len(),
            if multi { 2 } else { 1 }
        );
        let fp = keys[0].1["fingerprint"].as_str().unwrap();
        roster["action"] = json!("rename");
        roster["names"][fp] = json!("Accounts Payable");
        let saved = signers::dispatch(&conn, &roster).unwrap();
        assert_eq!(saved["events"], events);
        assert!(signers::dispatch(&conn, &roster).is_err());
        assert!(signatures::inspect(&conn, &config, &finished).is_err());
        proposal.as_object_mut().unwrap().remove("review_id");
        proposal["review_id"] = prepare(&conn, &proposal).unwrap()["review_id"].clone();
        let fresh = prepare(&conn, &proposal).unwrap();
        assert_eq!(fresh["names"][fp], "Accounts Payable");
        assert_eq!(original["psbt"], fresh["psbt"]);
        let payment = finalized.extract(&Secp256k1::verification_only()).unwrap();
        // The entire signing process happened elsewhere for this second book.
        // Verification must work without any prior PSBT, receipt or stored name.
        let standalone = empty();
        super::fixture::populate(&standalone, Some("signet"), receive.into(), change.into());
        let k = if multi { 2 } else { 1 };
        verify_synced(&standalone, payment.clone(), k, fp, "");
        let external_list =
            signers::dispatch(&standalone, &json!({"action":"list","wallet":"w"})).unwrap();
        assert_eq!(external_list["events"].as_array().unwrap().len(), 1);
        verify_synced(&conn, payment, k, fp, "Accounts Payable");
    }
}

#[test]
fn mainnet_public_policy_converts_only_matching_slip132_keys() {
    let (conn, _) = fixture(false, Some("main"));
    let secp = Secp256k1::new();
    let master = Xpriv::new_master(Network::Bitcoin, &[10u8; 32]).unwrap();
    let path: DerivationPath = "m/84'/0'/4'".parse().unwrap();
    let key = Xpub::from_priv(&secp, &master.derive_priv(&secp, &path).unwrap());
    let mut args = json!({"network":"main","required":1,"signers":[{"key":key.to_string(),"fingerprint":master.fingerprint(&secp).to_string(),"path":path.to_string()}]});
    let policy = setup::preview(&conn, &args).unwrap();
    assert!(policy["receive"].as_str().unwrap().starts_with("bc1q"));
    let mut converted = key.encode();
    for (prefix, allowed) in [
        (0x04b24746u32, true),
        (0x02575483, false),
        (0x02aa7ed3, false),
        (0x0488ade4, false),
    ] {
        converted[..4].copy_from_slice(&prefix.to_be_bytes());
        args["signers"][0]["key"] = json!(bitcoin::base58::encode_check(&converted));
        let result = setup::preview(&conn, &args);
        if allowed {
            assert_eq!(result.unwrap(), policy);
        } else {
            assert!(result.is_err());
        }
    }
}

#[test]
fn signer_names_are_atomic_and_bound_to_the_full_policy() {
    let (conn, _) = book(false);
    let mut setup = json!({"network":"signet","required":2,"signers":[simulated(1,true).1,simulated(2,true).1,simulated(3,true).1]});
    setup["signers"][0]["name"] = json!("Finance");
    for invalid in ["finance".to_owned(), "x".repeat(41), "a\nb".to_owned()] {
        setup["signers"][1]["name"] = json!(invalid);
        assert_eq!(
            setup::preview(&conn, &setup).unwrap_err().code,
            "signer_name"
        );
    }
    setup["signers"][1]["name"] = json!("Board");
    let policy = setup::preview(&conn, &setup).unwrap();
    let create = json!({"action":"create","label":"Board wallet","setup":setup,"material":policy["material"]});
    // A failed label write must also roll back wallet creation.
    kassiber_store::optional::ensure(&conn, kassiber_store::optional::BITCOIN_SIGNERS).unwrap();
    conn.execute_batch("CREATE TEMP TRIGGER fail_signer BEFORE INSERT ON bitcoin_signer_events BEGIN SELECT RAISE(ABORT,'test'); END;").unwrap();
    assert!(signers::dispatch(&conn, &create).is_err());
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM wallets", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    conn.execute_batch("DROP TRIGGER fail_signer").unwrap();
    let id = signers::dispatch(&conn, &create).unwrap()["wallet"].clone();
    let list = json!({"action":"list","wallet":id});
    let mut saved = signers::dispatch(&conn, &list).unwrap();
    let fp = setup["signers"][0]["fingerprint"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(saved["names"][&fp], "Finance");
    let before = conn.total_changes();
    let snapshot = signers::policy_snapshot(&conn, id.as_str().unwrap()).unwrap();
    assert_eq!(conn.total_changes(), before);
    assert_eq!(snapshot.required, 2);
    assert_eq!(snapshot.script_type, "wsh");
    assert_eq!(snapshot.key_ids.len(), 3);
    assert_eq!(snapshot.policy_id, saved["policy"]);
    let private = signers::dispatch(&conn, &json!({"wallet":id,"action":"transactions"})).unwrap();
    assert_eq!(private["identity"]["account"], snapshot.account_id);
    assert!(snapshot.applies(
        &snapshot.account_id,
        &snapshot.policy_id,
        private["identity"]["keys"][&fp].as_str()
    ));
    assert!(!snapshot.applies(&snapshot.account_id, &snapshot.policy_id, Some("unknown")));
    let mut rename = json!({"action":"rename","wallet":id,"policy":snapshot.policy_id,"revision":saved["revision"],"names":saved["names"]});
    rename["names"][&fp] = json!("Custodian");
    signers::dispatch(&conn, &rename).unwrap();
    assert_eq!(
        signers::policy_snapshot(&conn, id.as_str().unwrap()).unwrap(),
        snapshot
    );
    // Same fingerprints and account keys, different quorum.
    setup["required"] = json!(1);
    let other = setup::preview(&conn, &setup).unwrap();
    let (receive, change) = other["material"]
        .as_str()
        .unwrap()
        .split_once('\n')
        .unwrap();
    let config = json!({"chain":"bitcoin","network":"signet","descriptor":receive,"change_descriptor":change});
    conn.execute(
        "UPDATE wallets SET config_json=? WHERE id=?",
        params![config.to_string(), id.as_str().unwrap()],
    )
    .unwrap();
    let current = signers::dispatch(&conn, &list).unwrap();
    assert_eq!(current["names"][&fp], "");
    assert_ne!(saved["policy"], current["policy"]);
    let changed = signers::policy_snapshot(&conn, id.as_str().unwrap()).unwrap();
    assert_eq!(changed.account_id, snapshot.account_id);
    assert_eq!(changed.key_ids, snapshot.key_ids);
    assert!(!changed.applies(&snapshot.account_id, &snapshot.policy_id, None));
    saved["action"] = json!("rename");
    saved["revision"] = current["revision"].clone();
    assert!(signers::dispatch(&conn, &saved).is_err());

    // A replacement account key can carry the same claimed fingerprint.
    setup["signers"][0]["key"] = simulated(4, true).1["key"].clone();
    let replacement = setup::preview(&conn, &setup).unwrap();
    let (receive, change) = replacement["material"]
        .as_str()
        .unwrap()
        .split_once('\n')
        .unwrap();
    let config = json!({"chain":"bitcoin","network":"signet","descriptor":receive,"change_descriptor":change});
    conn.execute(
        "UPDATE wallets SET config_json=? WHERE id=?",
        params![config.to_string(), id.as_str().unwrap()],
    )
    .unwrap();
    let rotated = signers::policy_snapshot(&conn, id.as_str().unwrap()).unwrap();
    assert_eq!(rotated.account_id, changed.account_id);
    assert_ne!(rotated.policy_id, changed.policy_id);
    let old_key = private["identity"]["keys"][&fp].as_str().unwrap();
    assert!(!rotated.applies(&changed.account_id, &rotated.policy_id, Some(old_key)));
    assert_eq!(
        rotated
            .key_ids
            .iter()
            .filter(|k| changed.key_ids.contains(k))
            .count(),
        2
    );
}

#[test]
fn signed_bsms_roundtrip_and_first_address_binding() {
    let (conn, _) = book(true);
    let (master, a) = simulated(2, true);
    let secp = Secp256k1::new();
    let account = master
        .derive_priv(
            &secp,
            &a["path"]
                .as_str()
                .unwrap()
                .parse::<DerivationPath>()
                .unwrap(),
        )
        .unwrap();
    let message = format!(
        "BSMS 1.0\n00\n[{}/48'/1'/0'/2']{}\nFinance",
        a["fingerprint"].as_str().unwrap(),
        a["key"].as_str().unwrap()
    );
    use bitcoin::hashes::Hash;
    let sig = secp.sign_ecdsa_recoverable(
        &bitcoin::secp256k1::Message::from_digest(
            bitcoin::sign_message::signed_msg_hash(&message).to_byte_array(),
        ),
        &account.private_key,
    );
    let signed = format!(
        "{message}\n{}",
        bitcoin::sign_message::MessageSignature::new(sig, true).to_base64()
    );
    let mut args = json!({"network":"signet","required":2,"signers":[{"key":signed},simulated(3,true).1,simulated(4,true).1]});
    let v = setup::preview(&conn, &args).unwrap();
    assert_eq!(v["signers"][0]["bsms_verified"], true);
    assert!(
        crate::material::bsms_for(v["bsms"].as_str().unwrap(), &json!({"network":"signet"}))
            .ok()
            .unwrap()
            .is_some()
    );
    for invalid in [message, signed.replace("Finance", "Attacker")] {
        args["signers"][0]["key"] = json!(invalid);
        assert!(setup::preview(&conn, &args).is_err());
    }
    let (r, c) = v["material"].as_str().unwrap().split_once('\n').unwrap();
    let db = empty();
    fixture::populate(&db, Some("signet"), r.to_owned(), c.to_owned());
    let call = |action: &str, policy: &Value| {
        signers::dispatch(&db, &json!({"action":action,"wallet":"w","policy":policy}))
    };
    let list = call("list", &Value::Null).unwrap();
    assert!(list.get("descriptor").is_none());
    assert!(call("export", &json!("wrong")).is_err());
    let exported = call("export", &list["policy"]).unwrap();
    let record = exported["bsms"].as_str().unwrap();
    assert!(exported["coldcard"]
        .as_str()
        .unwrap()
        .contains("Policy: 2 of 3"));
    assert_eq!(exported["first"], v["receive"]);
    let signet = json!({"network":"signet"});
    assert!(crate::material::bsms_for(record, &signet)
        .ok()
        .unwrap()
        .is_some());
    // Without its network, the record is not guessed from the address.
    assert!(crate::material::bsms(record).is_err());
    assert!(crate::material::bsms_for(record, &json!({"network":"regtest"})).is_err());
    assert!(
        crate::material::bsms_for(record, &json!({"network":"signet","change_descriptor":r}))
            .is_err()
    );
    assert!(
        crate::material::bsms_for(&record.replace("))\n/", "))#12345678\n/"), &signet).is_err()
    );
    assert!(crate::preview::preview(
        &json!({"wallet_material":record,"network":"signet","descriptor":c})
    )
    .is_err());
    let swapped = record.replace(
        v["receive"].as_str().unwrap(),
        v["change"].as_str().unwrap(),
    );
    assert!(crate::material::bsms_for(&swapped, &signet).is_err());
}

#[test]
fn signer_test_is_fresh_bound_to_one_key_and_read_only() {
    use bitcoin::{
        base64::{engine::general_purpose::STANDARD, Engine},
        hashes::Hash,
    };
    for multi in [true, false] {
        let (master, key) = simulated(42, multi);
        let (_, other) = simulated(43, multi);
        let signers = if multi {
            json!([key, other])
        } else {
            json!([key])
        };
        let (tmp, _) = book(false);
        let v=setup::preview(&tmp,&json!({"network":"signet","signers":signers,"required":signers.as_array().unwrap().len()})).unwrap();
        let (receive, change) = v["material"].as_str().unwrap().split_once('\n').unwrap();
        let db = empty();
        fixture::populate(&db, Some("signet"), receive.to_owned(), change.to_owned());
        let before = db.total_changes();
        let check = |req: &Value| signers::dispatch(&db, req);
        let list = check(&json!({"wallet":"w","action":"list"})).unwrap();
        let mut req = json!({"action":"health","wallet":"w","policy":list["policy"],"fingerprint":key["fingerprint"]});
        assert!(signers::inspection(&db, &req).is_err());
        let challenge = check(&req).unwrap();
        let again = check(&req).unwrap();
        assert_ne!(again["nonce"], challenge["nonce"]);
        assert!(challenge.get("psbt").is_none() && challenge.get("accounts").is_none());
        assert_eq!(challenge["usb"], !multi);
        req["nonce"] = challenge["nonce"].clone();
        req["device"] = json!(true);
        assert_eq!(check(&req).is_ok(), !multi);
        req.as_object_mut().unwrap().remove("device");
        let secp = Secp256k1::new();
        let path: DerivationPath = challenge["path"].as_str().unwrap().parse().unwrap();
        let child = master.derive_priv(&secp, &path).unwrap();
        let msg = bitcoin::sign_message::signed_msg_hash(challenge["message"].as_str().unwrap());
        let sig = secp.sign_ecdsa_recoverable(
            &bitcoin::secp256k1::Message::from_digest(msg.to_byte_array()),
            &child.private_key,
        );
        req["signature"] =
            json!(STANDARD
                .encode(bitcoin::sign_message::MessageSignature::new(sig, true).serialize()));
        assert_eq!(check(&req).unwrap()["verified"], true);
        for (field, val) in [
            ("nonce", &again["nonce"]),
            ("policy", &again["nonce"]),
            ("fingerprint", &other["fingerprint"]),
        ] {
            let mut bad = req.clone();
            bad[field] = val.clone();
            assert!(check(&bad).is_err());
        }
        assert_eq!(db.total_changes(), before);
        let snap = signers::policy_snapshot(&db, "w").unwrap();
        let mut save = json!({"action":"checks","wallet":"w","account":snap.account_id,"policy":snap.policy_id,"revision":null,
            "edit":{"Signer":{"fingerprint":key["fingerprint"],"nonce":again["nonce"],"signature":req["signature"],"usb":false,"utc":1}}});
        assert!(check(&save).is_err());
        save["edit"]["Signer"]["nonce"] = challenge["nonce"].clone();
        assert!(signers::inspection(&db, &save).is_err());
        let saved = check(&save).unwrap();
        let key_id = saved["checks_history"]["events"][0]["check"]["Bip137Signer"]["key"]
            .as_str()
            .unwrap();
        assert!(snap.key_ids.iter().any(|id| id == key_id));
        let raw: String = db
            .query_row("SELECT history FROM bitcoin_wallet_checks", [], |r| {
                r.get(0)
            })
            .unwrap();
        for field in [
            &req["nonce"],
            &req["signature"],
            &key["fingerprint"],
            &key["key"],
        ] {
            assert!(!raw.contains(field.as_str().unwrap()));
        }
    }
}

#[test]
fn checks_are_optional_bound_and_do_not_leak_into_other_views() {
    let (db, _) = book(false);
    let snap = signers::policy_snapshot(&db, "w").unwrap();
    let mut args = json!({"action":"checks","wallet":"w","account":snap.account_id,"policy":snap.policy_id,"revision":null,"edit":{"Export":{"format":"Bsms","channel":"File"}}});
    let edit = |v: &Value| signers::inspection(&db, v);
    let read =
        |action: &str| signers::inspection(&db, &json!({"wallet":"w","action":action})).unwrap();
    assert!(edit(&args).is_err());
    assert!(read("transactions").get("checks_history").is_none());
    assert!(
        !kassiber_store::optional::present(&db, kassiber_store::optional::BITCOIN_CHECKS).unwrap()
    );
    args["edit"] = json!({"Exports":true});
    let start = edit(&args).unwrap();
    args["edit"] = json!({"Export":{"format":"Bsms","channel":"File","path":"no"}});
    assert!(edit(&args).is_err());
    args["edit"]
        .get_mut("Export")
        .unwrap()
        .as_object_mut()
        .unwrap()
        .remove("path");
    let file = edit(&args).unwrap();
    assert_eq!(file["checks_history"]["events"][0]["check"], args["edit"]);
    args["revision"] = file["checks_revision"].clone();
    args["edit"] =
        json!({"Metadata":{"key":snap.key_ids[0],"value":{"device":1,"role":1,"label":2}}});
    let meta = edit(&args).unwrap();
    assert_eq!(
        meta["checks_history"]["metadata"][&snap.key_ids[0]]["device"],
        1
    );
    args["edit"] = json!({"Address":{"branch":0,"index":2,"device":true}});
    assert!(edit(&args).is_err());
    let saved = signers::dispatch(&db, &args).unwrap();
    assert_eq!(
        read("transactions")["checks_history"],
        saved["checks_history"]
    );
    let view = setup::preview(&db, &json!({"wallet":"w"})).unwrap();
    assert_eq!(
        view["checks_history"]["events"].as_array().unwrap().len(),
        1
    );
    assert_eq!(view["checks_history"]["metadata"], json!({}));
    for action in ["list", "summary"] {
        assert!(read(action).get("checks_history").is_none());
    }
    args["edit"] = json!("Clear");
    args["revision"] = start["checks_revision"].clone();
    assert!(edit(&args).is_err());
    args["revision"] = saved["checks_revision"].clone();
    for field in ["account", "policy", "wallet"] {
        let mut stale = args.clone();
        stale[field] = json!("changed");
        assert!(edit(&stale).is_err());
    }
    edit(&args).unwrap();
    assert!(read("transactions").get("checks_history").is_none());
    args["revision"] = Value::Null;
    args["edit"] = json!({"Import":saved["checks_history"]});
    let mut bad = args.clone();
    bad["edit"]["Import"]["secret"] = json!("refused");
    assert!(edit(&bad).is_err());
    assert_eq!(edit(&args).unwrap()["checks_history"]["imported"], 2);
    assert!(edit(&args).is_err());
}

#[test]
fn observing_a_different_policy_stales_checks_even_after_reverting() {
    let (db, _) = book(false);
    let (other, _) = book(true);
    let config = |conn: &Connection| {
        conn.query_row("SELECT config_json FROM wallets WHERE id='w'", [], |r| {
            r.get::<_, String>(0)
        })
        .unwrap()
    };
    let original = config(&db);
    let snapshot = signers::policy_snapshot(&db, "w").unwrap();
    let mut args = json!({"action":"checks","wallet":"w","account":snapshot.account_id,
        "policy":snapshot.policy_id,"revision":null,"edit":{"Address":{"branch":1,"index":42,"device":false}}});
    signers::dispatch(&db, &args).unwrap();
    args["edit"] = json!("Observe");
    for (source, version) in [(config(&other), 2), (original, 3)] {
        db.execute("UPDATE wallets SET config_json=? WHERE id='w'", [source])
            .unwrap();
        assert!(signers::inspection(&db, &args).is_err());
        let current = signers::policy_snapshot(&db, "w").unwrap();
        args["policy"] = json!(current.policy_id);
        let saved = signers::inspection(&db, &args).unwrap();
        let log = &saved["checks_history"];
        assert_eq!(log["version"], version);
        assert_eq!(log["events"][0]["version"], 1);
        assert_eq!(log["events"][0]["policy"], snapshot.policy_id);
        assert!(signers::inspection(&db, &args).is_err());
    }
    assert_eq!(args["policy"], snapshot.policy_id);
}

#[test]
fn labelled_receive_addresses_are_skipped_without_moving_the_scan_window() {
    let (conn, _) = book(false);
    let read = || setup::preview(&conn, &json!({"wallet":"w"})).unwrap();
    let a = read();
    let set = |revision, label: &str, address: &Value| {
        signers::dispatch(
            &conn,
            &json!({"wallet":"w","action":"organize","kind":"address","revision":revision,"subjects":[format!("0/{}",a["index"])],"detail":{"branch":0,"index":a["index"],"network":"signet","address":address,"label":label}}),
        )
    };
    assert!(set(0, "Invoice", &json!("bad")).is_err());
    let saved = set(0, "Invoice", &a["address"]).unwrap();
    let search = |query: &str| {
        signers::inspection(&conn, &json!({"action":"search","query":query})).unwrap()["matches"]
            .clone()
    };
    assert_eq!(search("invoice")[0]["address"], a["address"]);
    let hit = search("200000 sat");
    assert_eq!(hit[0]["amount_msat"], 200_000_000);
    assert_eq!(search("-200000"), hit);
    assert_eq!(search(hit[0]["outpoint"].as_str().unwrap()), hit);
    assert!(signers::inspection(
        &conn,
        &json!({"action":"search","query":"invoice","extra":true})
    )
    .is_err());
    assert_eq!(read()["index"], a["next_index"]);
    assert!(set(0, "stale", &a["address"]).is_err());
    let addr = setup::preview(&conn, &json!({"wallet":"w","inspect":a})).unwrap();
    assert_eq!(addr["label"], "Invoice");
    set(
        saved["workspace"]["revision"].as_i64().unwrap(),
        "",
        &a["address"],
    )
    .unwrap();
    assert_eq!(read()["address"], a["address"]);
    assert_eq!(search("invoice"), json!([]));
}
