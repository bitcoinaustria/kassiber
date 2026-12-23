//! Deterministic test keys sign outside the wallet, as a hardware device
//! or another coordinator would. Product code never holds a private key.
use super::*;
use crate::{bdk_state, observer_state};
use bdk_wallet::KeychainKind;
use bitcoin::{
    absolute,
    bip32::{DerivationPath, Xpriv, Xpub},
    hashes::Hash,
    transaction, Amount, Network, OutPoint, ScriptBuf, TxIn, WPubkeyHash,
};

#[derive(Clone, Copy, PartialEq)]
enum Rule {
    Single,
    TwoOfThree,
    Taproot,
}

struct Device(Xpriv);

impl Device {
    fn new(n: u8) -> Self {
        Device(Xpriv::new_master(Network::Signet, &[n; 32]).unwrap())
    }
    fn fingerprint(&self) -> String {
        self.0.fingerprint(&Secp256k1::new()).to_string()
    }
    fn account(&self, branch: u32) -> String {
        let secp = Secp256k1::new();
        let path: DerivationPath = "m/48'/1'/0'/2'".parse().unwrap();
        let key = Xpub::from_priv(&secp, &self.0.derive_priv(&secp, &path).unwrap());
        format!("[{}/48'/1'/0'/2']{key}/{branch}/*", self.fingerprint())
    }
    /// The signature this device returns for one input of `psbt`.
    fn sign(&self, psbt: &mut Psbt, index: usize) {
        let secp = Secp256k1::new();
        let fingerprint = self.0.fingerprint(&secp);
        if let Some(internal) = psbt.inputs[index].tap_internal_key {
            let path = psbt.inputs[index].tap_key_origins[&internal].1 .1.clone();
            let pair = self.0.derive_priv(&secp, &path).unwrap().to_keypair(&secp);
            let pair = bitcoin::key::TapTweak::tap_tweak(pair, &secp, None).to_keypair();
            let previous: Vec<_> = psbt
                .inputs
                .iter()
                .map(|i| i.witness_utxo.clone().unwrap())
                .collect();
            let hash = SighashCache::new(&psbt.unsigned_tx)
                .taproot_key_spend_signature_hash(
                    index,
                    &Prevouts::All(&previous),
                    TapSighashType::Default,
                )
                .unwrap();
            psbt.inputs[index].tap_key_sig = Some(taproot::Signature {
                signature: secp.sign_schnorr_no_aux_rand(&Message::from(hash), &pair),
                sighash_type: TapSighashType::Default,
            });
            return;
        }
        let (message, _) = psbt
            .sighash_ecdsa(index, &mut SighashCache::new(&psbt.unsigned_tx))
            .unwrap();
        let (key, path) = psbt.inputs[index]
            .bip32_derivation
            .iter()
            .find(|(_, (fp, _))| *fp == fingerprint)
            .map(|(key, (_, path))| (*key, path.clone()))
            .unwrap();
        let private = self.0.derive_priv(&secp, &path).unwrap().private_key;
        psbt.inputs[index].partial_sigs.insert(
            bitcoin::PublicKey::new(key),
            ecdsa::Signature::sighash_all(secp.sign_ecdsa(&message, &private)),
        );
    }
}

struct Bench {
    conn: Connection,
    devices: Vec<Device>,
    psbt: Psbt,
    state: Value,
}

impl Bench {
    fn wallet(&self) -> Wallet {
        let scope = json!({"profile_id": "p", "workspace_id": "ws"});
        addresses::snapshot(&self.conn, "w", &scope).unwrap().0
    }

    /// `approvals[input]` lists the devices that sign it.
    fn finish(&self, approvals: [&[usize]; 2]) -> Transaction {
        let mut psbt = self.psbt.clone();
        for (index, devices) in approvals.iter().enumerate() {
            for device in *devices {
                self.devices[*device].sign(&mut psbt, index);
            }
        }
        let secp = Secp256k1::verification_only();
        psbt.finalize_mut(&secp).unwrap();
        psbt.extract(&secp).unwrap()
    }

    /// What a sync stores after another application broadcast `tx`.
    fn sync(&self, tx: &Transaction) {
        let mut wallet: Wallet = {
            let state = self.state.to_string();
            self.store(&state);
            self.wallet()
        };
        wallet.apply_unconfirmed_txs([(tx.clone(), 123)]);
        let mut state = self.state.clone();
        let mut changes = bdk_state::decode(&state["bdk_changeset"]).unwrap();
        bdk_chain::Merge::merge(&mut changes, wallet.take_staged().unwrap());
        state["bdk_changeset"] = json!(bdk_state::encode(&changes));
        self.store(&state.to_string());
    }

    fn store(&self, state: &str) {
        self.conn
            .execute("UPDATE chain_observer_instances SET state_json=?1", [state])
            .unwrap();
    }

    fn ask(&self, kind: &str, mut args: Value) -> Result<Value> {
        if args.get("expected_scope").is_none() {
            args["expected_scope"] = json!({"profile_id": "p", "workspace_id": "ws"});
        }
        execute(&self.conn, kind, &args)
    }

    fn payment(&self) -> Value {
        self.ask(PAYMENT, json!({"row": "row"})).unwrap()
    }

    fn verify(&self) -> Result<Value> {
        let policy = self.payment()["policy"].clone();
        self.ask(VERIFY, json!({"row": "row", "policy": policy}))
    }
}

fn bench(rule: Rule) -> Bench {
    let conn = Connection::open_in_memory().unwrap();
    let schema: Value =
        serde_json::from_str(include_str!("../../../store/fixtures/creation.json")).unwrap();
    for sql in schema["statements"].as_array().unwrap() {
        conn.execute_batch(sql.as_str().unwrap()).unwrap();
    }
    let devices: Vec<_> = (1..=if rule == Rule::TwoOfThree { 3 } else { 1 })
        .map(Device::new)
        .collect();
    let descriptor = |branch| {
        let keys = devices
            .iter()
            .map(|d| d.account(branch))
            .collect::<Vec<_>>()
            .join(",");
        match rule {
            Rule::Single => format!("wpkh({keys})"),
            Rule::Taproot => format!("tr({keys})"),
            Rule::TwoOfThree => format!("wsh(sortedmulti(2,{keys}))"),
        }
    };
    let mut wallet = Wallet::create(descriptor(0), descriptor(1))
        .network(Network::Signet)
        .create_wallet_no_persist()
        .unwrap();
    let script = |w: &mut Wallet| {
        w.reveal_next_address(KeychainKind::External)
            .address
            .script_pubkey()
    };
    let output = |script_pubkey, value| TxOut {
        value: Amount::from_sat(value),
        script_pubkey,
    };
    let funding = Transaction {
        version: transaction::Version::TWO,
        lock_time: absolute::LockTime::ZERO,
        input: vec![TxIn {
            previous_output: OutPoint::new(Txid::from_byte_array([3; 32]), 1),
            ..Default::default()
        }],
        output: vec![
            output(script(&mut wallet), 60_000),
            output(script(&mut wallet), 50_000),
        ],
    };
    let id = funding.compute_txid();
    wallet.apply_unconfirmed_txs([(funding, 100)]);
    let coins: Vec<_> = wallet.list_output().collect();
    assert_eq!(coins.len(), 2);
    let mut psbt = Psbt::from_unsigned_tx(Transaction {
        version: transaction::Version::TWO,
        lock_time: absolute::LockTime::ZERO,
        input: [0, 1]
            .map(|vout| TxIn {
                previous_output: OutPoint::new(id, vout),
                ..Default::default()
            })
            .to_vec(),
        output: vec![output(
            ScriptBuf::new_p2wpkh(&WPubkeyHash::from_byte_array([31; 20])),
            100_000,
        )],
    })
    .unwrap();
    for coin in coins {
        let index = coin.outpoint.vout as usize;
        psbt.inputs[index] = wallet.get_psbt_input(coin, None, true).unwrap();
    }
    let tip = wallet.latest_checkpoint().block_id();
    let state = json!({"schema_version": 1,
        "bdk_changeset": bdk_state::encode(&wallet.take_staged().unwrap())});
    let config = json!({"descriptor": descriptor(0), "change_descriptor": descriptor(1),
        "network": "signet", "chain": "bitcoin"});
    let observer = observer_state::instance_id("w", "w", "descriptor:default");
    let checkpoint = json!({"observer_instances": {(observer.as_str()): {
        "observer": "bdk", "tip_height": tip.height, "tip_hash": tip.hash.to_string()}}});
    conn.execute_batch(
        "INSERT INTO workspaces(id,label,created_at) VALUES('ws','Workspace','2026');
         INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p','ws','Book','2026');
         INSERT INTO settings VALUES('context_workspace','ws'),('context_profile','p');
         INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,created_at)
           VALUES('a','ws','p','treasury','Treasury','asset','2026');
         INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,
           acknowledgements_json,inventory_digest,created_at)
           VALUES('p','network','signet','{}','{}','test','2026');",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO freshness_source_states(profile_id,source_key,source_type,source_label,
           last_success_at,updated_at,checkpoint_json)
         VALUES('p','onchain_wallet:w','onchain_wallet','Test','2026','2026',?1)",
        [checkpoint.to_string()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO wallets VALUES('w','ws','p','a','Vault','descriptor',?1,'2026')",
        [config.to_string()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO chain_observer_instances VALUES(?1,'ws','p','w','w','descriptor:default',
           'bdk','bitcoin','signet',1,1,?2,'2026','2026')",
        params![observer, state.to_string()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,
           fingerprint,occurred_at,direction,asset,amount,fee,created_at)
         VALUES('row','ws','p','w',?1,'txid','f','2026','outbound','BTC',100000000,10000000,'2026')",
        [psbt.unsigned_tx.compute_txid().to_string()],
    )
    .unwrap();
    Bench {
        conn,
        devices,
        psbt,
        state,
    }
}

fn fingerprints(check: &Value) -> Vec<&str> {
    let mut keys: Vec<_> = check["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k["fingerprint"].as_str().unwrap())
        .collect();
    keys.sort_unstable();
    keys
}

fn devices(bench: &Bench, which: &[usize]) -> Vec<String> {
    let mut keys: Vec<_> = which
        .iter()
        .map(|i| bench.devices[*i].fingerprint())
        .collect();
    keys.sort();
    keys
}

#[test]
fn single_multisig_and_taproot_payments_name_exactly_the_keys_that_signed() {
    for (rule, signers) in [
        (Rule::Single, &[0][..]),
        (Rule::TwoOfThree, &[0, 2]),
        (Rule::Taproot, &[0]),
    ] {
        let b = bench(rule);
        let before = b.conn.total_changes();
        let empty = b.payment();
        assert_eq!(empty["supported"], true);
        assert_eq!(
            (&empty["count"], &empty["versions"]),
            (&json!(0), &json!(false))
        );
        assert_eq!(b.conn.total_changes(), before, "reading creates nothing");
        assert!(!present(&b.conn).unwrap());
        assert_eq!(empty["first_save"], true);
        assert_eq!(empty["unchecked"], true);
        // Not observed yet: nothing to check, and no history is started.
        assert_eq!(b.verify().unwrap_err().code, "signature_invalid");
        assert!(!present(&b.conn).unwrap());

        let tx = b.finish([signers, signers]);
        b.sync(&tx);
        let checked = b.verify().unwrap();
        assert_eq!(checked["count"], 1);
        assert_eq!(checked["first_save"], false);
        assert_eq!(checked["unchecked"], false, "a valid signature stays valid");
        assert_eq!(checked["stored"], tx.compute_wtxid().to_string());
        let check = &checked["checks"][0];
        assert_eq!(check["source"], "witness");
        assert_eq!(check["wtxid"], checked["stored"]);
        assert_eq!(fingerprints(check), devices(&b, signers));
        assert_eq!(b.payment()["checks"], checked["checks"]);
        assert_eq!(
            b.verify().unwrap()["checks"],
            checked["checks"],
            "no duplicate"
        );
    }
}

#[test]
fn missing_foreign_damaged_or_mixed_signatures_are_not_attributed() {
    let b = bench(Rule::TwoOfThree);
    let good = b.finish([&[0, 1], &[0, 1]]);
    let refuse = |tx: &Transaction, code: &str| {
        let mut wallet = b.wallet();
        wallet.apply_unconfirmed_txs([(tx.clone(), 123)]);
        let error = observed(&wallet, tx.compute_txid(), 2).unwrap_err();
        assert_eq!(error.code, code);
    };
    // Valid on Bitcoin, yet no two keys approved the whole payment.
    refuse(&b.finish([&[0, 1], &[0, 2]]), "signature_mixed_keys");
    let mut none = good.clone();
    none.input[1].witness.clear();
    refuse(&none, "signature_invalid");
    let mut damaged = good.clone();
    let mut items = damaged.input[0].witness.to_vec();
    items[1][20] ^= 1;
    damaged.input[0].witness = Witness::from_slice(&items);
    refuse(&damaged, "signature_invalid");
    let mut swapped = good.clone();
    let mut items = swapped.input[0].witness.to_vec();
    items.swap(1, 2);
    swapped.input[0].witness = Witness::from_slice(&items);
    refuse(&swapped, "signature_invalid");
    let mut foreign = good.clone();
    foreign.input.push(TxIn {
        previous_output: OutPoint::new(Txid::from_byte_array([9; 32]), 0),
        witness: good.input[0].witness.clone(),
        ..Default::default()
    });
    refuse(&foreign, "signature_invalid");
    // Taproot: a flipped bit, and a second witness item.
    let t = bench(Rule::Taproot);
    let good = t.finish([&[0], &[0]]);
    for change in 0..2 {
        let mut tx = good.clone();
        let mut items = tx.input[0].witness.to_vec();
        if change == 0 {
            items[0][5] ^= 1;
        } else {
            items.push(vec![0x50]);
        }
        tx.input[0].witness = Witness::from_slice(&items);
        let mut wallet = t.wallet();
        wallet.apply_unconfirmed_txs([(tx.clone(), 123)]);
        assert!(observed(&wallet, tx.compute_txid(), 1).is_err());
    }
}

#[test]
fn one_payment_can_have_been_signed_by_different_keys_and_keeps_both_checks() {
    let b = bench(Rule::TwoOfThree);
    let first = b.finish([&[0, 1], &[0, 1]]);
    let second = b.finish([&[0, 2], &[0, 2]]);
    assert_eq!(first.compute_txid(), second.compute_txid());
    b.sync(&first);
    let one = b.verify().unwrap();
    assert_eq!(one["versions"], false);

    // Naming a key later never rewrites the saved check, only its display.
    let wallet = b.ask(SIGNERS, json!({"wallet": "w"})).unwrap();
    let fp = b.devices[0].fingerprint();
    let mut names: Value = wallet["signers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["fingerprint"].as_str().unwrap().to_owned(), json!("")))
        .collect::<serde_json::Map<_, _>>()
        .into();
    names[&fp] = json!(" Finance ");
    let rename = |names: &Value, revision: &Value| {
        b.ask(
            RENAME,
            json!({"wallet": "w", "policy": wallet["policy"], "revision": revision, "names": names}),
        )
    };
    let renamed = rename(&names, &wallet["revision"]).unwrap();
    assert_ne!(renamed["revision"], wallet["revision"]);
    let named = |check: &Value| -> Value {
        check["keys"]
            .as_array()
            .unwrap()
            .iter()
            .find(|k| k["fingerprint"] == fp)
            .unwrap()
            .clone()
    };
    let shown = named(&b.payment()["checks"][0]);
    assert_eq!(
        (&shown["name"], &shown["named_later"]),
        (&json!("Finance"), &json!(true))
    );
    let stored: String = b
        .conn
        .query_row(
            "SELECT names_json FROM bitcoin_signer_events WHERE kind='witness'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(!stored.contains("Finance"));

    b.sync(&second);
    let replaced = b.payment();
    assert_eq!(replaced["stored"], second.compute_wtxid().to_string());
    assert_eq!(replaced["unchecked"], true, "another version arrived");
    let both = b.verify().unwrap();
    assert_eq!(
        (&both["count"], &both["versions"]),
        (&json!(2), &json!(true))
    );
    assert_eq!(both["stored"], second.compute_wtxid().to_string());
    assert_eq!(fingerprints(&both["checks"][0]), devices(&b, &[0, 2]));
    assert!(named(&both["checks"][0]).get("named_later").is_none());
    assert_eq!(both["checks"][1]["wtxid"], one["checks"][0]["wtxid"]);
    // The older version again: no new entry, and it is named as the stored one.
    b.sync(&first);
    assert_eq!(b.payment()["unchecked"], false);
    let again = b.verify().unwrap();
    assert_eq!(again["checks"], both["checks"]);
    assert_eq!(again["stored"], first.compute_wtxid().to_string());

    // Stale edits, duplicates, control characters and long names are refused.
    assert_eq!(
        rename(&names, &wallet["revision"]).unwrap_err().code,
        "signature_stale"
    );
    let other = b.devices[1].fingerprint();
    for bad in ["finance", "a\nb", &"x".repeat(41)] {
        let mut names = names.clone();
        names[&other] = json!(bad);
        let error = rename(&names, &renamed["revision"]).unwrap_err();
        assert_eq!(error.code, "signer_name", "{bad}");
    }
    let mut unknown = names.clone();
    unknown["00000000"] = json!("");
    assert!(rename(&unknown, &renamed["revision"]).is_err());

    let list = b.ask(SIGNERS, json!({"wallet": "w"})).unwrap();
    assert_eq!(list["payments"].as_array().unwrap().len(), 1);
    assert_eq!(list["payments"][0]["count"], 2);
    assert_eq!(list["payments"][0]["row"], "row");
    b.conn
        .execute("UPDATE transactions SET excluded=1", [])
        .unwrap();
    let list = b.ask(SIGNERS, json!({"wallet": "w"})).unwrap();
    assert!(list["payments"][0]["row"].is_null());
}

#[test]
fn checks_need_a_current_sync_and_the_reviewed_rule_but_history_does_not() {
    let b = bench(Rule::TwoOfThree);
    b.sync(&b.finish([&[1, 2], &[1, 2]]));
    let saved = b.verify().unwrap();
    b.conn
        .execute("UPDATE freshness_source_states SET status='stale'", [])
        .unwrap();
    assert_eq!(b.verify().unwrap_err().code, "signature_sync_required");
    assert_eq!(b.payment()["checks"], saved["checks"]);
    let stale = json!({"row": "row", "policy": "another"});
    assert_eq!(b.ask(VERIFY, stale).unwrap_err().code, "signature_stale");
    for (kind, args) in [
        (PAYMENT, json!({})),
        (PAYMENT, json!({"row": "row", "wallet": "w"})),
        (PAYMENT, json!({"row": "row", "through": 0})),
        (SIGNERS, json!({"wallet": ""})),
        ("ui.wallets.signers.delete", json!({"wallet": "w"})),
    ] {
        assert_eq!(b.ask(kind, args).unwrap_err().code, "validation", "{kind}");
    }
    // A damaged record is reported, never shown as evidence.
    b.conn
        .execute(
            "UPDATE bitcoin_signer_events SET names_json='{\"00000000\":\"\",\"11111111\":\"\"}'",
            [],
        )
        .unwrap();
    assert_eq!(
        b.ask(PAYMENT, json!({"row": "row"})).unwrap_err().code,
        "signature_stale"
    );
    // Incoming rows and wallets without a supported rule offer no check.
    b.conn
        .execute("UPDATE transactions SET direction='inbound'", [])
        .unwrap();
    assert_eq!(b.payment()["supported"], false);
    b.conn
        .execute("UPDATE wallets SET config_json='{}'", [])
        .unwrap();
    let list = b.ask(SIGNERS, json!({"wallet": "w"})).unwrap();
    assert_eq!(list["supported"], false);
}

#[test]
fn long_histories_page_by_entry() {
    let b = bench(Rule::Single);
    b.sync(&b.finish([&[0], &[0]]));
    b.verify().unwrap();
    let fp = b.devices[0].fingerprint();
    let policy = b.payment()["policy"].as_str().unwrap().to_owned();
    let id = b.psbt.unsigned_tx.compute_txid().to_string();
    for n in 0..11u8 {
        let wtxid = Wtxid::from_byte_array([n; 32]).to_string();
        let other = Txid::from_byte_array([n; 32]).to_string();
        for txid in [&id, &other] {
            b.conn
                .execute(
                    "INSERT INTO bitcoin_signer_events(profile_id,wallet_id,policy,kind,evidence,txid,
                       names_json,recorded_at) VALUES('p','w',?1,'witness',?2,?3,?4,'2026')",
                    params![
                        policy,
                        json!([txid, wtxid, [&fp]]).to_string(),
                        txid,
                        json!({(fp.as_str()): ""}).to_string()
                    ],
                )
                .unwrap();
        }
    }
    let first = b.payment();
    assert_eq!(
        (first["checks"].as_array().unwrap().len(), &first["count"]),
        (10, &json!(12))
    );
    let rest = b
        .ask(PAYMENT, json!({"row": "row", "through": first["next"]}))
        .unwrap();
    assert_eq!(rest["checks"].as_array().unwrap().len(), 2);
    assert!(rest["next"].is_null());
    let first = b.ask(SIGNERS, json!({"wallet": "w"})).unwrap();
    assert_eq!(first["payments"].as_array().unwrap().len(), 10);
    let rest = b
        .ask(SIGNERS, json!({"wallet": "w", "through": first["next"]}))
        .unwrap();
    assert_eq!(rest["payments"].as_array().unwrap().len(), 2);
}

#[test]
fn a_book_switch_before_the_snapshot_refuses_every_kind() {
    let b = bench(Rule::Single);
    b.sync(&b.finish([&[0], &[0]]));
    b.verify().unwrap();
    let policy = b.payment()["policy"].clone();
    let saved = b.payment()["count"].clone();
    for (kind, args) in [
        (PAYMENT, json!({"row": "row"})),
        (SIGNERS, json!({"wallet": "w"})),
        (VERIFY, json!({"row": "row", "policy": policy})),
        (
            RENAME,
            json!({"wallet": "w", "policy": policy, "revision": 0,
                "names": {b.devices[0].fingerprint(): "Alice"}}),
        ),
    ] {
        for (scope, code) in [
            (
                json!({"profile_id": "q", "workspace_id": "ws"}),
                "stale_context",
            ),
            (json!({"profile_id": "p"}), "stale_context"),
        ] {
            let mut args = args.clone();
            args["expected_scope"] = scope;
            assert_eq!(b.ask(kind, args).unwrap_err().code, code, "{kind}");
        }
        assert_eq!(
            execute(&b.conn, kind, &args).unwrap_err().code,
            "validation"
        );
    }
    let after = b.ask(SIGNERS, json!({"wallet": "w"})).unwrap();
    assert_eq!(after["revision"], 0, "no name was saved");
    assert_eq!(b.payment()["count"], saved);
}
