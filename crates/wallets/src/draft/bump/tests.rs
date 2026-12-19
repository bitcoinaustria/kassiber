//! Synthetic mempool parents. No keys outside the test build.
use super::*;
use crate::draft::observed_tests::{empty, external, simulated, store_witness};
use crate::draft::payment_tests::export;
use bitcoin::{bip32::Xpriv, hashes::Hash, Psbt, TxIn};

struct Book {
    conn: Connection,
    keys: Vec<Xpriv>,
    original: Transaction,
    extra: String,
}

fn account(multi: bool) -> (Connection, Vec<Xpriv>, Value) {
    let keys = (1..=if multi { 2 } else { 1 })
        .map(|n| simulated(n, multi))
        .collect::<Vec<_>>();
    let tmp = empty();
    fixture::seed(&tmp, false, Some("signet"));
    let setup = setup::preview(
        &tmp,
        &json!({"network":"signet","required":keys.len(),
        "signers":keys.iter().map(|k|k.1.clone()).collect::<Vec<_>>()}),
    )
    .unwrap();
    let (a, b) = setup["material"]
        .as_str()
        .unwrap()
        .split_once('\n')
        .unwrap();
    let conn = empty();
    let mut args = fixture::populate(&conn, Some("signet"), a.into(), b.into());
    args["recipient"] = json!("tb1qru0378clru0378clru0378clru0378clnfp0rf");
    (conn, keys.into_iter().map(|(key, _)| key).collect(), args)
}

fn store(conn: &Connection, wallet: Wallet, tx: &Transaction, incoming: bool) {
    let id = tx.compute_txid().to_string();
    let raw: String = conn
        .query_row("SELECT state_json FROM chain_observer_instances", [], |r| {
            r.get(0)
        })
        .unwrap();
    let mut state: Value = serde_json::from_str(&raw).unwrap();
    for (n, out) in tx.output.iter().enumerate() {
        if wallet.is_mine(out.script_pubkey.clone()) {
            conn.execute("INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,backend_name,backend_kind,chain,network,
                asset,amount,txid,vout,outpoint,confirmation_status,confirmations,script_pubkey,first_seen_at,last_seen_at)
                VALUES(?1,'ws','p','w','testserver','electrum','bitcoin','signet','BTC',?2,?3,?4,?1,'mempool',0,?5,'2026','2026')",
                params![format!("{id}:{n}"),(out.value.to_sat()*1000) as i64,id,n as i64,out.script_pubkey.to_hex_string()]).unwrap();
        }
    }
    store_witness(conn, &mut state, wallet, tx.clone());
    if !incoming {
        for input in &tx.input {
            conn.execute(
                "UPDATE wallet_utxos SET spent_at='2026',spent_by=? WHERE outpoint=?",
                params![id, input.previous_output.to_string()],
            )
            .unwrap();
        }
    }
    conn.execute("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,occurred_at,
        direction,asset,amount,fee,created_at) VALUES('row','ws','p','w',?1,'txid','receipt','2026',?2,'BTC',100000000,4000,'2026')",
        params![id, if incoming {"inbound"}else{"outbound"}]).unwrap();
}

fn wallet(c: &Connection) -> Wallet {
    setup::synced(c, "p", "w", "signet", None).unwrap()
}

fn sent(multi: bool, change: bool, replaceable: bool) -> Book {
    let (conn, keys, mut args) = account(multi);
    if !change {
        args.as_object_mut().unwrap().remove("amount_sat");
        args["send_max"] = json!(true);
    }
    let extra = format!(
        "{}:1",
        args["outpoint"]
            .as_str()
            .unwrap()
            .split_once(':')
            .unwrap()
            .0
    );
    args["rbf"] = json!(replaceable);
    let (_, psbt) = export(&conn, &mut args);
    let signed = keys.iter().fold(psbt, |p, k| external(&p, *k));
    let original = signatures::checked(
        &conn,
        &json!({"proposal":args,"signed":signed.serialize()}),
        false,
    )
    .unwrap()
    .1
    .unwrap();
    store(&conn, wallet(&conn), &original, false);
    Book {
        conn,
        keys,
        original,
        extra,
    }
}

fn incoming(prevout: bool) -> Book {
    let (conn, keys, _) = account(false);
    let mut w = wallet(&conn);
    let coin = OutPoint::new(Txid::from_byte_array([53; 32]), 2);
    if prevout {
        w.insert_txout(
            coin,
            TxOut {
                value: Amount::from_sat(140_250),
                script_pubkey: bitcoin::ScriptBuf::new(),
            },
        );
    }
    let original = Transaction {
        version: bitcoin::transaction::Version::TWO,
        lock_time: bitcoin::absolute::LockTime::ZERO,
        input: vec![TxIn {
            previous_output: coin,
            ..Default::default()
        }],
        output: [100_000, 40_000]
            .into_iter()
            .map(|v| TxOut {
                value: Amount::from_sat(v),
                script_pubkey: w
                    .reveal_next_address(KeychainKind::External)
                    .address
                    .script_pubkey(),
            })
            .collect(),
    };
    store(&conn, w, &original, true);
    Book {
        conn,
        keys,
        original,
        extra: String::new(),
    }
}

impl Book {
    fn query(&self) -> Value {
        json!({"fee_bump":{"row":"row","txid":self.original.compute_txid().to_string()}})
    }
    fn options(&self) -> Value {
        let before = self.conn.total_changes();
        let data = prepare(&self.conn, &self.query()).unwrap();
        assert_eq!(before, self.conn.total_changes());
        assert!(data.get("psbt").is_none() && data.get("review_id").is_none());
        assert_eq!(data["fee_bump"], self.query()["fee_bump"]);
        assert_eq!(data["wallet"], "w");
        assert_eq!(data["parent_vbytes"], self.original.vsize());
        data
    }
    fn args(&self, method: &str) -> Value {
        let mut a = self.query();
        a["fee_bump"]["method"] = json!(method);
        if method == "spend" {
            a["recipient"] = json!("tb1qru0378clru0378clru0378clru0378clnfp0rf");
            a["send_max"] = json!(true);
        }
        if matches!(method, "cpfp" | "spend") {
            a["fee_bump"]["vout"] = json!(1);
        }
        a["wallet"] = json!("w");
        a["sat_vb"] = json!("6.5");
        a
    }
}

#[test]
fn observed_queue_entry_is_advisory_scoped_and_compatible_with_older_partials() {
    let (conn, keys, mut args) = account(true);
    let (_, psbt) = export(&conn, &mut args);
    let partial = external(&psbt, keys[0]);
    let queued = signers::dispatch(
        &conn,
        &json!({"action":"queue","wallet":"w","proposal":args,
                "previous":partial.serialize()}),
    )
    .unwrap();
    let expected = queued["queued"].clone();
    let view = || queue::for_wallet(&conn, "p", "w").unwrap().unwrap();
    assert_eq!(view(), expected);
    assert!(queue::for_wallet(&conn, "other", "w").unwrap().is_none());
    assert!(queue::for_wallet(&conn, "p", "other").unwrap().is_none());

    let tx = signatures::checked(
        &conn,
        &json!({"proposal":args,"signed":external(&partial,keys[1]).serialize()}),
        false,
    )
    .unwrap()
    .1
    .unwrap();
    store(&conn, wallet(&conn), &tx, false);
    let seen = view();
    assert_eq!(seen["observed"], true);
    assert_eq!(seen["signed_count"], 1);
    assert!(seen.get("names").is_none());
    assert!(seen.get("signed_by").is_none());
    assert_eq!(seen["revision"], expected["revision"]);
    assert_eq!(queue::summary(&conn, "p", "w").unwrap().unwrap(), expected);
    conn.execute(
        "UPDATE transactions SET external_id=? WHERE id='row'",
        ["ff".repeat(32)],
    )
    .unwrap();
    assert_eq!(view(), expected);
    conn.execute(
        "UPDATE transactions SET external_id=? WHERE id='row'",
        [tx.compute_txid().to_string()],
    )
    .unwrap();
    conn.execute(
        "UPDATE bitcoin_proposals SET progress=json_remove(progress,'$.proposal_txid')",
        [],
    )
    .unwrap();
    conn.execute(
        "UPDATE bitcoin_proposals SET progress=json_set(json_remove(progress,'$.signed_count'),
          '$.signed_by',json_array('aabbccdd'),'$.names',json_object('aabbccdd','Board Chair'))",
        [],
    )
    .unwrap();
    let legacy = view();
    assert_eq!(legacy["observed"], true);
    assert_eq!(legacy["signed_count"], 1);
    assert!(!legacy.to_string().contains("Board Chair"));
    assert!(!legacy.to_string().contains("aabbccdd"));
    assert!(view().get("psbt").is_none());
    for sql in [
        "UPDATE bitcoin_proposals SET partial=zeroblob(131073)",
        "UPDATE bitcoin_proposals SET partial=X'01'",
        "UPDATE bitcoin_proposals SET partial=NULL",
    ] {
        conn.execute(sql, []).unwrap();
        let item = view();
        assert!(item.get("observed").is_none());
        assert_eq!(item["revision"], expected["revision"]);
    }
}

#[test]
fn rbf_and_cpfp_new_quorums_exact_fees_and_resumable_queue() {
    for multi in [false, true] {
        for child in [false, true] {
            let b = sent(multi, true, true);
            let options = b.options();
            assert_eq!(options["rbf"]["amount_sat"], 100_000);
            assert_eq!(options["outputs"][0]["change"], true);
            let method = if child { "cpfp" } else { "rbf" };
            let mut args = b.args(method);
            let (view, unsigned) = export(&b.conn, &mut args);
            assert_eq!(view["rate_tenths"], 65);
            assert_eq!(view["fee_bump"]["method"], method);
            let acc = &view["acceleration"];
            assert_eq!(acc["parent_fee_sat"], options["parent_fee_sat"]);
            assert_eq!(acc["parent_wtxid"], b.original.compute_wtxid().to_string());
            let fee = view["fee_sat"].as_u64().unwrap();
            let previous = acc["parent_fee_sat"].as_u64().unwrap();
            let size = view["max_vbytes"].as_u64().unwrap();
            let tx = &unsigned.unsigned_tx;
            assert_eq!(tx.input.len(), 1);
            assert!(unsigned.inputs.iter().all(|i| i.partial_sigs.is_empty()));
            if child {
                assert_eq!(
                    tx.input[0].previous_output,
                    OutPoint::new(b.original.compute_txid(), 1)
                );
                assert_eq!(tx.output.len(), 1);
                assert!(wallet(&b.conn).is_mine(tx.output[0].script_pubkey.clone()));
                assert_ne!(
                    tx.output[0].script_pubkey,
                    b.original.output[1].script_pubkey
                );
                assert_eq!(
                    fee + previous,
                    (65 * (size + b.original.vsize() as u64)).div_ceil(10)
                );
                assert_eq!(acc["extra_fee_sat"], fee);
                assert_eq!(acc["total_fee_sat"], fee + previous);
            } else {
                assert_eq!(
                    tx.input[0].previous_output,
                    b.original.input[0].previous_output
                );
                assert_eq!(tx.output[0], b.original.output[0]);
                assert_eq!(
                    tx.output[1].script_pubkey,
                    b.original.output[1].script_pubkey
                );
                assert_eq!(
                    tx.output[1].value.to_sat() + fee - previous,
                    b.original.output[1].value.to_sat()
                );
                assert_eq!(fee, (65 * size).div_ceil(10));
                assert_eq!(acc["extra_fee_sat"], fee - previous);
                assert_eq!(acc["total_fee_sat"], fee);
            }
            let mut signed = external(&unsigned, b.keys[0]);
            if multi {
                let item = signers::dispatch(
                    &b.conn,
                    &json!({"action":"queue","wallet":"w",
                    "proposal":args,"previous":signed.serialize()}),
                )
                .unwrap();
                assert_eq!(item["queued"]["fee_bump"], args["fee_bump"]);
                assert_eq!(item["queued"]["extra_fee_sat"], acc["extra_fee_sat"]);
                assert_eq!(
                    item["queued"]["proposal_txid"],
                    tx.compute_txid().to_string()
                );
                assert!(item["queued"].get("psbt").is_none());
                assert!(item["queued"].get("partial").is_none());
                let options = b.options();
                let (held, free) = if child {
                    (&options["outputs"][0], &options["rbf"])
                } else {
                    (&options["rbf"], &options["outputs"][0])
                };
                assert_eq!(
                    held["reserved_by"],
                    json!([item["queued"]["proposal_txid"]])
                );
                assert!(free.get("reserved_by").is_none());
                let resumed = signers::dispatch(
                    &b.conn,
                    &json!({"action":"resume","wallet":"w",
                    "revision":item["queued"]["revision"]}),
                )
                .unwrap();
                assert_eq!(resumed["review_id"], args["review_id"]);
                assert_eq!(resumed["signed_by"].as_array().unwrap().len(), 1);
                signed = external(&signed, b.keys[1]);
            }
            let (ready, payment) = signatures::checked(
                &b.conn,
                &json!({"proposal":args,"signed":signed.serialize()}),
                false,
            )
            .unwrap();
            let payment = payment.unwrap();
            assert_ne!(payment.compute_txid(), b.original.compute_txid());
            assert_eq!(ready["signed_by"].as_array().unwrap().len(), b.keys.len());
            assert!(payment.vsize() as u64 <= size);
            assert_eq!(ready["fee_sat"], fee);
        }
    }
}

#[test]
fn incoming_uses_selected_output_only_and_requires_complete_fee_evidence() {
    let missing = incoming(false);
    assert!(prepare(&missing.conn, &missing.query()).is_err());
    let b = incoming(true);
    let options = b.options();
    assert_eq!(options["outputs"].as_array().unwrap().len(), 2);
    assert_eq!(options["parent_fee_sat"], 250);
    assert!(options["rbf"].is_null());
    assert!(prepare(&b.conn, &b.args("rbf")).is_err());
    let mut args = b.args("cpfp");
    args.as_object_mut().unwrap().remove("sat_vb");
    args["fee_sat"] = json!("1500");
    let (review, psbt) = export(&b.conn, &mut args);
    assert_eq!(review["input_sat"], 40_000);
    assert_eq!(review["amount_sat"], 38_500);
    assert_eq!(review["absolute_fee"], true);
    let signed = external(&psbt, b.keys[0]);
    assert!(signatures::checked(
        &b.conn,
        &json!({"proposal":args,"signed":signed.serialize()}),
        false
    )
    .unwrap()
    .1
    .is_some());
    args["fee_bump"]["vout"] = json!(0);
    assert!(prepare(&b.conn, &args).is_err());
    let plain = json!({"wallet":"w","outpoint":review["outpoint"],"recipient":review["recipient"],"amount_sat":"20000","sat_vb":"3"});
    assert!(prepare(&b.conn, &plain).is_err());
}

#[test]
fn explicit_mempool_spend_pays_the_named_recipient_and_prices_the_package() {
    for mode in ["normal", "max", "deduct", "fixed"] {
        let b = incoming(true);
        let mut args = b.args("cpfp");
        args["recipient"] = json!("tb1qru0378clru0378clru0378clru0378clnfp0rf");
        args["amount_sat"] = json!("20000");
        assert!(prepare(&b.conn, &args).is_err());
        args["fee_bump"]["method"] = json!("spend");
        match mode {
            "max" => {
                args.as_object_mut().unwrap().remove("amount_sat");
                args["send_max"] = json!(true);
            }
            "deduct" => args["subtract_fee_from"] = json!(0),
            "fixed" => {
                args.as_object_mut().unwrap().remove("sat_vb");
                args["fee_sat"] = json!("1400");
            }
            _ => {}
        }
        let (r, psbt) = export(&b.conn, &mut args);
        assert_eq!(r["recipient"], args["recipient"]);
        assert_eq!(r["wallet_outputs"][0], false);
        assert_eq!(r["input_sat"], 40000);
        let fee = r["fee_sat"].as_u64().unwrap();
        assert_eq!(r["acceleration"]["total_fee_sat"], fee + 250);
        if mode == "fixed" {
            assert_eq!(fee, 1400);
        } else {
            assert_eq!(
                fee + 250,
                (65 * r["acceleration"]["total_max_vbytes"].as_u64().unwrap()).div_ceil(10)
            );
        }
        assert_eq!(
            r["amount_sat"],
            match mode {
                "max" => 40000 - fee,
                "deduct" => 20000 - fee,
                _ => 20000,
            }
        );
        let signed = external(&psbt, b.keys[0]);
        assert!(signatures::checked(
            &b.conn,
            &json!({"proposal":args,"signed":signed.serialize()}),
            false
        )
        .unwrap()
        .1
        .is_some());
        for (field, val) in [
            ("outpoint", r["outpoint"].clone()),
            ("selection", json!("largest")),
            ("batch_fee_limit_sat", json!("20000")),
            ("recipient", r["change"].clone()),
            ("recipients", json!([])),
        ] {
            let mut bad = args.clone();
            bad[field] = val;
            assert!(prepare(&b.conn, &bad).is_err(), "{field}");
        }
        args["fee_bump"]["vout"] = json!(0);
        assert!(prepare(&b.conn, &args).is_err());
    }
}

#[test]
fn partial_multisig_spend_resumes_with_the_same_recipient_change_and_package() {
    let b = sent(true, true, true);
    let mut args = b.args("spend");
    args.as_object_mut().unwrap().remove("send_max");
    args["amount_sat"] = json!("20000");
    let (review, psbt) = export(&b.conn, &mut args);
    assert_eq!(psbt.unsigned_tx.output.len(), 2);
    let partial = external(&psbt, b.keys[0]);
    let saved = signers::dispatch(
        &b.conn,
        &json!({"action":"queue","wallet":"w","proposal":args,"previous":partial.serialize()}),
    )
    .unwrap();
    let item = &saved["queued"];
    assert_eq!(item["recipient"], args["recipient"]);
    assert_eq!(item["amount_sat"], 20000);
    assert_eq!(item["signed_count"], 1);
    assert_eq!(
        b.options()["outputs"][0]["reserved_by"],
        json!([item["proposal_txid"]])
    );
    let resumed = signers::dispatch(
        &b.conn,
        &json!({"action":"resume","wallet":"w","revision":item["revision"]}),
    )
    .unwrap();
    for key in [
        "review_id",
        "recipient",
        "amount_sat",
        "change",
        "fee_bump",
        "acceleration",
    ] {
        assert_eq!(resumed[key], review[key], "{key}");
    }
    assert_eq!(resumed["signed_by"].as_array().unwrap().len(), 1);
}

#[test]
fn send_max_requires_explicit_confirmed_extra_input_and_keeps_recipient() {
    let b = sent(false, false, true);
    let options = b.options();
    assert!(options["rbf"]["change_sat"].is_null());
    let mut args = b.args("rbf");
    assert!(prepare(&b.conn, &args).is_err());
    args["fee_bump"]["additional"] = json!(b.extra);
    let (view, p) = export(&b.conn, &mut args);
    assert_eq!(p.unsigned_tx.input.len(), 2);
    assert_eq!(p.unsigned_tx.output[0], b.original.output[0]);
    assert_eq!(view["outpoints"][1], b.extra);
    assert_eq!(view["input_values_sat"][1], 50_000);
    let signed = external(&p, b.keys[0]);
    assert!(signatures::checked(
        &b.conn,
        &json!({"proposal":args,"signed":signed.serialize()}),
        false
    )
    .unwrap()
    .1
    .is_some());
    b.conn
        .execute(
            "UPDATE wallet_utxos SET confirmation_status='mempool' WHERE id='u2'",
            [],
        )
        .unwrap();
    assert!(prepare(&b.conn, &args).is_err());
}

#[test]
fn rejects_stale_mismatched_mixed_and_unsafe_bumps() {
    let no_signal = sent(false, true, false);
    assert!(no_signal.options()["rbf"].is_null());
    assert!(prepare(&no_signal.conn, &no_signal.args("rbf")).is_err());
    assert!(prepare(&no_signal.conn, &no_signal.args("cpfp")).is_ok());
    let b = sent(false, true, true);
    let mut args = b.args("rbf");
    let (review, psbt) = export(&b.conn, &mut args);
    let mut old = psbt.clone();
    old.inputs[0].final_script_witness = Some(b.original.input[0].witness.clone());
    assert!(signatures::checked(
        &b.conn,
        &json!({"proposal":args,"signed":old.serialize()}),
        false
    )
    .is_err());
    for (field, val) in [
        ("wallet", json!("other")),
        ("sat_vb", json!("9")),
        ("fee_sat", json!("1200")),
        ("recipient", review["recipient"].clone()),
        ("rbf", json!(true)),
        ("send_max", json!(true)),
        ("outpoint", review["outpoint"].clone()),
        ("candidates", json!(["x"])),
        ("amount_sat", json!("100")),
        ("batch_fee_limit_sat", json!("20000")),
    ] {
        let mut bad = args.clone();
        bad[field] = val;
        assert!(prepare(&b.conn, &bad).is_err(), "{field}");
    }
    for method in ["rbf", "cpfp"] {
        let mut low = b.args(method);
        low["sat_vb"] = json!("1");
        assert_eq!(prepare(&b.conn, &low).unwrap_err().code, "bump_low");
        for (field, val) in [
            ("row", json!("missing")),
            ("txid", json!("b".repeat(64))),
            ("vout", json!(99)),
            ("method", json!("other")),
            ("parent_fee_sat", json!(1)),
            ("address", json!("other")),
        ] {
            let mut bad = b.args(method);
            bad["fee_bump"][field] = val;
            assert!(prepare(&b.conn, &bad).is_err(), "{field}");
        }
    }
    for sql in [
        "UPDATE transactions SET confirmed_at='now'",
        "UPDATE transactions SET asset='L-BTC'",
        "UPDATE wallets SET kind='address'",
        "UPDATE wallet_utxos SET amount=amount+1 WHERE confirmation_status='mempool'",
        "UPDATE wallet_utxos SET spent_by='other' WHERE confirmation_status='mempool'",
        "UPDATE wallet_utxos SET block_height=100 WHERE confirmation_status='mempool'",
        "UPDATE wallet_utxos SET last_seen_at='old' WHERE confirmation_status='mempool'",
        "UPDATE wallet_utxos SET script_pubkey='00' WHERE confirmation_status='mempool'",
        "UPDATE wallet_utxos SET confirmations=1 WHERE confirmation_status='mempool'",
        "UPDATE wallet_utxos SET backend_name='different' WHERE confirmation_status='mempool'",
        "UPDATE freshness_source_states SET status='stale'",
    ] {
        b.conn.execute_batch("SAVEPOINT danger").unwrap();
        b.conn.execute(sql, []).unwrap();
        assert!(prepare(&b.conn, &args).is_err(), "{sql}");
        assert!(prepare(&b.conn, &b.args("cpfp")).is_err(), "{sql}");
        b.conn
            .execute_batch("ROLLBACK TO danger; RELEASE danger")
            .unwrap();
    }
}

fn relay_values(b: &Book, review: &Value) -> (Value, Value, Value) {
    let txid = b.original.compute_txid().to_string();
    let raw = json!(bitcoin::consensus::encode::serialize_hex(&b.original));
    let history =
        json!([{"tx_hash":txid,"height":0,"fee":review["acceleration"]["parent_fee_sat"]}]);
    let coins =
        json!([{"tx_hash":txid,"tx_pos":1,"value":b.original.output[1].value.to_sat(),"height":0}]);
    (raw, history, coins)
}

#[test]
fn relay_requires_same_witness_unconfirmed_without_ancestors_and_unspent_output() {
    let b = sent(false, true, true);
    for method in ["cpfp", "rbf", "spend"] {
        let (review, psbt) = export(&b.conn, &mut b.args(method));
        for condition in [
            "match",
            "witness",
            "missing",
            "duplicate",
            "ancestor",
            "confirmed",
            "fee",
            "spent",
            "value",
            "height",
            "output",
        ] {
            let (mut raw, mut history, mut coins) = relay_values(&b, &review);
            match condition {
                "witness" => {
                    let mut changed = b.original.clone();
                    changed.input[0].witness.clear();
                    raw = json!(bitcoin::consensus::encode::serialize_hex(&changed));
                }
                "missing" => history = json!([]),
                "duplicate" => history = json!([history[0], history[0]]),
                "ancestor" => history[0]["height"] = json!(-1),
                "confirmed" => history[0]["height"] = json!(101),
                "fee" => history[0]["fee"] = json!(3),
                "spent" => coins = json!([]),
                "value" => coins[0]["value"] = json!(1),
                "height" => coins[0]["height"] = json!(99),
                "output" => coins[0]["tx_pos"] = json!(0),
                _ => {}
            }
            let check = preflight(&review, &psbt, &mut |m, p| match m {
                "blockchain.transaction.get" => {
                    assert_eq!(p[0], review["fee_bump"]["txid"]);
                    Ok(raw.clone())
                }
                "blockchain.scripthash.get_history" => {
                    assert_eq!(p[0], script_hash(&b.original.output[1]));
                    Ok(history.clone())
                }
                "blockchain.scripthash.listunspent" => {
                    assert_eq!(p[0], script_hash(&b.original.output[1]));
                    Ok(coins.clone())
                }
                _ => panic!("unrequested call"),
            });
            assert_eq!(
                check.ok(),
                (condition == "match").then_some(1),
                "{method} {condition}"
            );
        }
    }
    let blank = Psbt::from_unsigned_tx(Transaction {
        version: bitcoin::transaction::Version::TWO,
        lock_time: bitcoin::absolute::LockTime::ZERO,
        input: vec![],
        output: vec![],
    })
    .unwrap();
    assert_eq!(
        preflight(&json!({}), &blank, &mut |_, _| panic!("normal transaction")).unwrap(),
        0
    );
}

#[test]
fn relay_only_after_confirmation_on_the_bound_fake_server() {
    use kassiber_net::{test_support::FakeElectrum, Gate, Ledger, Offline};
    for (method, extra) in [
        ("rbf", false),
        ("cpfp", false),
        ("spend", false),
        ("rbf", true),
    ] {
        let b = sent(false, !extra, true);
        let mut args = b.args(method);
        if extra {
            args["fee_bump"]["additional"] = json!(b.extra);
        }
        let (view, unsigned) = export(&b.conn, &mut args);
        let signed = external(&unsigned, b.keys[0]);
        let id = signed.unsigned_tx.compute_txid().to_string();
        let header = bitcoin::consensus::encode::serialize_hex(
            &bitcoin::blockdata::constants::genesis_block(bitcoin::Network::Signet).header,
        );
        let mut replies = vec![json!(["Fulcrum", "1.4"]), json!(header), json!(header)];
        if extra {
            replies.push(json!(bitcoin::consensus::encode::serialize_hex(
                &b.original
            )));
            replies.push(json!([{"tx_hash":b.original.compute_txid().to_string(),"height":0}]));
            replies.push(json!([{"tx_hash":unsigned.unsigned_tx.input[1].previous_output.txid.to_string(),"tx_pos":1,"height":100,"value":50000}]));
        } else {
            let (raw, history, coins) = relay_values(&b, &view);
            replies.extend([raw, history, coins]);
        }
        replies.push(json!(id));
        let server = FakeElectrum::script(
            replies
                .iter()
                .enumerate()
                .map(|(i, r)| (1, format!("{}\n", json!({"id":i+1,"result":r}))))
                .collect(),
        )
        .unwrap();
        b.conn.execute("INSERT INTO backends(name,kind,url,created_at,updated_at) VALUES('testserver','electrum',?,'fixed','fixed')",[server.url()]).unwrap();
        let config = kassiber_setup::backends::Config::load_with_env(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/vectors/sync-service-missing.env")
                .as_path(),
            &Default::default(),
        )
        .unwrap();
        let ready = signatures::inspect(
            &b.conn,
            &config,
            &json!({"proposal":args,"signed":signed.serialize()}),
        )
        .unwrap();
        let mut send = json!({"proposal":args,"previous":ready["psbt"],"confirmation":ready["confirmation"],"txid":id});
        let gate = Gate::new(|| Offline::Online, Ledger::default());
        assert!(signatures::broadcast(&b.conn, &config, &send, &gate).is_err());
        send["confirm"] = json!("SEND");
        assert!(signatures::broadcast(
            &b.conn,
            &config,
            &send,
            &Gate::new(|| Offline::Offline, Ledger::default())
        )
        .is_err());
        assert!(server.requests().is_empty());
        assert_eq!(
            signatures::broadcast(&b.conn, &config, &send, &gate).unwrap()["txid"],
            id
        );
        let requests: Vec<Value> = server
            .requests()
            .iter()
            .map(|r| serde_json::from_str(r).unwrap())
            .collect();
        assert_eq!(requests.len(), 7);
        assert_eq!(requests[3]["method"], "blockchain.transaction.get");
        assert_eq!(requests[4]["method"], "blockchain.scripthash.get_history");
        assert_eq!(requests[5]["method"], "blockchain.scripthash.listunspent");
        if extra {
            assert_eq!(
                requests[5]["params"][0],
                script_hash(unsigned.inputs[1].witness_utxo.as_ref().unwrap())
            );
        }
        assert_eq!(requests[6]["method"], "blockchain.transaction.broadcast");
        let tx: Transaction =
            bitcoin::consensus::encode::deserialize_hex(requests[6]["params"][0].as_str().unwrap())
                .unwrap();
        assert_eq!(tx.compute_txid().to_string(), id);
    }
}

#[test]
fn cancel_is_a_fresh_self_transfer_with_a_new_quorum() {
    for multi in [true, false] {
        for change in [true, false] {
            let b = sent(multi, change, true);
            let mut a = b.args("cancel");
            a["sat_vb"] = json!("12");
            let (r, p) = export(&b.conn, &mut a);
            assert_eq!(r["wallet_outputs"], json!([true]));
            assert_eq!(p.unsigned_tx.output.len(), 1);
            assert_eq!(
                p.unsigned_tx.input[0].previous_output,
                b.original.input[0].previous_output
            );
            assert!(!b
                .original
                .output
                .iter()
                .any(|o| o.script_pubkey == p.unsigned_tx.output[0].script_pubkey));
            assert!(p.inputs[0].partial_sigs.is_empty());
            let signed = b.keys.iter().fold(p, |p, k| external(&p, *k));
            assert!(signatures::checked(
                &b.conn,
                &json!({"proposal":a,"signed":signed.serialize()}),
                false
            )
            .unwrap()
            .1
            .is_some());
            let item = signers::dispatch(
                &b.conn,
                &json!({"wallet":"w","action":"queue","proposal":a}),
            )
            .unwrap();
            assert!(item["queued"]["conflict"].is_null());
            assert!(signers::dispatch(
                &b.conn,
                &json!({"wallet":"w","action":"resume","revision":item["queued"]["revision"]})
            )
            .is_ok());
            a["fee_bump"]["additional"] = json!(b.extra);
            assert!(prepare(&b.conn, &a).is_err());
        }
    }
    let b = sent(false, true, false);
    assert!(prepare(&b.conn, &b.args("cancel")).is_err());
}
