//! Both editions must be able to check a transaction signed entirely away
//! from Kassiber. Deterministic simulated keys exist in unit tests only.
use super::*;
use bitcoin::{
    bip32::{DerivationPath, Xpriv, Xpub},
    secp256k1::Secp256k1,
    sighash::SighashCache,
    Network, Psbt,
};
use miniscript::psbt::PsbtExt;

pub(super) fn empty() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    let schema: Value =
        serde_json::from_str(include_str!("../../../store/fixtures/creation.json")).unwrap();
    for sql in schema["statements"].as_array().unwrap() {
        conn.execute_batch(sql.as_str().unwrap()).unwrap();
    }
    conn
}

pub(super) fn simulated(n: u8, multi: bool) -> (Xpriv, Value) {
    let secp = Secp256k1::new();
    let master = Xpriv::new_master(Network::Signet, &[n; 32]).unwrap();
    let path = if multi {
        "m/48'/1'/0'/2'"
    } else {
        "m/84'/1'/0'"
    };
    let account = master
        .derive_priv(&secp, &path.parse::<DerivationPath>().unwrap())
        .unwrap();
    let key = Xpub::from_priv(&secp, &account);
    (
        master,
        json!({"fingerprint":master.fingerprint(&secp).to_string(),"path":path,"key":key.to_string()}),
    )
}

pub(super) fn external(psbt: &Psbt, master: Xpriv) -> Psbt {
    let mut p = psbt.clone();
    let secp = Secp256k1::new();
    for index in 0..p.inputs.len() {
        let (msg, _) = p
            .sighash_ecdsa(index, &mut SighashCache::new(&p.unsigned_tx))
            .unwrap();
        let (pk, (_, path)) = p.inputs[index]
            .bip32_derivation
            .iter()
            .find(|(_, (fp, _))| *fp == master.fingerprint(&secp))
            .unwrap();
        let key = master.derive_priv(&secp, path).unwrap();
        let sig = bitcoin::ecdsa::Signature::sighash_all(secp.sign_ecdsa(&msg, &key.private_key));
        let pk = bitcoin::PublicKey::new(*pk);
        p.inputs[index].partial_sigs.insert(pk, sig);
    }
    p
}

pub(super) fn verify_synced(
    conn: &Connection,
    payment: bitcoin::Transaction,
    k: usize,
    fp: &str,
    label: &str,
) {
    let txid = payment.compute_txid();
    let policy = signers::inspection(conn, &json!({"action":"transactions","wallet":"w"})).unwrap()
        ["policy"]
        .clone();
    let check = json!({"action":"verify","wallet":"w","txid":txid.to_string(),"policy":policy});
    assert!(signers::inspection(conn, &check).is_err());
    let state: String = conn
        .query_row(
            "SELECT state_json FROM chain_observer_instances",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let mut state: Value = serde_json::from_str(&state).unwrap();
    let wallet = || setup::synced(conn, "p", "w", "signet", None).unwrap();

    for missing in [true, false] {
        let mut invalid = payment.clone();
        invalid.input[0].witness.clear();
        if !missing {
            invalid.input[0].witness.push([0x42]);
        }
        let mut bad = wallet();
        bad.apply_unconfirmed_txs([(invalid, 123)]);
        assert!(signatures::observed(&bad, txid, k).is_err());
    }
    let expected_hex = bitcoin::consensus::encode::serialize_hex(&payment);
    store_witness(conn, &mut state, wallet(), payment);
    conn.execute("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,occurred_at,
        direction,asset,amount,fee,created_at) VALUES('row','ws','p','w',?1,'txid','receipt','2026','outbound','BTC',100000000,4000,'2026')",
        [txid.to_string()]).unwrap();
    let mut inspect = json!({"action":"transaction","row":"row","txid":txid.to_string()});
    let before_open = conn.total_changes();
    let hex = signers::inspection(
        conn,
        &json!({"action":"transaction_hex","row":"row","txid":txid.to_string()}),
    )
    .unwrap();
    assert_eq!(hex["transaction_hex"], expected_hex);
    let prior = signers::inspection(conn, &inspect).unwrap();
    assert!(prior.get("transaction_hex").is_none());
    assert_eq!(conn.total_changes(), before_open);
    // This account may have seen a proposal, never the final witness.
    assert!(prior["events"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e["source"] == "psbt"));
    assert_eq!(prior["supported"], true);
    assert_eq!(prior["required"], k);
    assert!(prior["total"].as_u64().unwrap() >= k as u64);
    assert!(prior.get("names").is_none());
    inspect["action"] = json!("verify_transaction");
    inspect["wallet"] = json!("w");
    inspect["policy"] = prior["policy"].clone();
    for wrong in [Value::Null, json!("other policy")] {
        let mut stale = check.clone();
        stale["policy"] = wrong;
        assert_eq!(
            signers::inspection(conn, &stale).unwrap_err().code,
            "draft_stale"
        );
    }
    assert_eq!(
        signers::inspection(
            conn,
            &json!({"action":"transaction","row":"row","txid":txid.to_string()})
        )
        .unwrap(),
        prior
    );
    let synced = signers::inspection(conn, &inspect).unwrap();
    assert_eq!(synced["events"][0]["source"], "witness");
    assert_eq!(synced["total"], prior["total"]);
    assert_eq!(synced["events"][0]["names"][fp], label);
    assert_eq!(signers::inspection(conn, &inspect).unwrap(), synced);
    let verified = signers::inspection(conn, &check).unwrap();
    assert_eq!(verified["events"].as_array().unwrap().len(), 1);
    let observed = &verified["events"][0];
    assert_eq!(observed["source"], "witness");
    assert_eq!(observed["names"][fp], label);
    assert_eq!(observed["names"].as_object().unwrap().len(), k);
    assert_eq!(signers::inspection(conn, &check).unwrap(), verified);
    let mut list = json!({"action":"list","wallet":"w","txid":txid.to_string()});
    let matches = signers::inspection(conn, &list).unwrap();
    assert_eq!(matches["events"][0], *observed);
    list["txid"] = json!("00".repeat(32));
    assert_eq!(
        signers::inspection(conn, &list).unwrap()["events"],
        json!([])
    );
    list["txid"] = json!("invalid");
    assert!(signers::inspection(conn, &list).is_err());
}

pub(super) fn store_witness(
    conn: &Connection,
    state: &mut Value,
    mut w: Wallet,
    payment: bitcoin::Transaction,
) {
    use bdk_chain::Merge;
    w.apply_unconfirmed_txs([(payment, 123)]);
    let mut changes = bdk_state::decode(&state["bdk_changeset"]).unwrap();
    changes.merge(w.take_staged().unwrap());
    state["bdk_changeset"] = bdk_state::encode(&changes);
    conn.execute(
        "UPDATE chain_observer_instances SET state_json=?",
        [state.to_string()],
    )
    .unwrap();
}

#[test]
fn external_witness_needs_one_quorum_across_every_input_in_both_editions() {
    use bitcoin::{
        absolute, hashes::Hash, transaction, ScriptBuf, Transaction, TxIn, TxOut, WPubkeyHash,
    };
    let setup_db = empty();
    fixture::seed(&setup_db, false, Some("signet"));
    let keys = [simulated(1, true), simulated(2, true), simulated(3, true)];
    let setup = setup::preview(
        &setup_db,
        &json!({
            "network":"signet","required":2,"signers":[keys[0].1,keys[1].1,keys[2].1]
        }),
    )
    .unwrap();
    let (receive, change) = setup["material"]
        .as_str()
        .unwrap()
        .split_once('\n')
        .unwrap();
    let conn = empty();
    fixture::populate(&conn, Some("signet"), receive.into(), change.into());
    let wallet = || setup::synced(&conn, "p", "w", "signet", None).unwrap();
    let observer = wallet();
    let mut coins = observer.list_unspent().collect::<Vec<_>>();
    // Payment input order need not match BDK's account output order.
    coins.reverse();
    assert_eq!(coins.len(), 2);
    // Standalone test coordinator. Only a final witness will reach the
    // observer. No draft or PSBT is ever recorded in this book.
    let mut p = Psbt::from_unsigned_tx(Transaction {
        version: transaction::Version::TWO,
        lock_time: absolute::LockTime::ZERO,
        input: coins
            .iter()
            .map(|coin| TxIn {
                previous_output: coin.outpoint,
                ..Default::default()
            })
            .collect(),
        output: vec![TxOut {
            value: Amount::from_sat(249_000),
            script_pubkey: ScriptBuf::new_p2wpkh(&WPubkeyHash::from_byte_array([31; 20])),
        }],
    })
    .unwrap();
    for (input, coin) in p.inputs.iter_mut().zip(coins) {
        *input = observer.get_psbt_input(coin, None, true).unwrap();
    }
    let signed = external(&p, keys[0].0);
    let ab = external(&signed, keys[1].0);
    let ac = external(&signed, keys[2].0);
    let finish = |mut psbt: Psbt| {
        let secp = Secp256k1::verification_only();
        psbt.finalize_mut(&secp).unwrap();
        psbt.extract(&secp).unwrap()
    };
    let valid = finish(ab.clone());
    let alternative = finish(ac.clone());
    assert_eq!(valid.compute_txid(), alternative.compute_txid());
    let first_wtxid = valid.compute_wtxid().to_string();
    let second_wtxid = alternative.compute_wtxid().to_string();
    assert_ne!(first_wtxid, second_wtxid);
    let mut mixed = ab;
    mixed.inputs[1] = ac.inputs[1].clone();
    // Valid on Bitcoin, yet no two keys signed the entire transaction.
    let split = finish(mixed);
    let txid = valid.compute_txid();
    assert_eq!(split.compute_txid(), txid);
    assert_ne!(split.compute_wtxid(), valid.compute_wtxid());
    let mut foreign = wallet();
    foreign.apply_unconfirmed_txs([(split, 123)]);
    assert_eq!(
        signatures::observed(&foreign, txid, 2).unwrap_err().code,
        "signature_mixed_keys"
    );
    let original = wallet();
    let raw: String = conn
        .query_row(
            "SELECT state_json FROM chain_observer_instances",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let mut before: Value = serde_json::from_str(&raw).unwrap();
    verify_synced(
        &conn,
        valid,
        2,
        keys[0].1["fingerprint"].as_str().unwrap(),
        "",
    );
    let history =
        signers::inspection(&conn, &json!({"wallet":"w","action":"transactions"})).unwrap();
    let receipt = &history["events"][0];
    assert_eq!(receipt["checks"], 1);
    assert_eq!(receipt["row"], "row");
    assert_eq!(receipt["source"], "witness");
    assert_eq!(receipt["wtxid"], first_wtxid);
    for (i, key) in keys.iter().enumerate() {
        assert_eq!(
            receipt["names"]
                .get(key.1["fingerprint"].as_str().unwrap())
                .is_some(),
            i < 2
        );
    }
    assert!(history.get("psbt").is_none());

    // A book that first checked an external payment before naming its keys
    // keeps that exact record. Only a genuinely new check gets the new name.
    let fp = keys[0].1["fingerprint"].as_str().unwrap();
    let inspect = json!({"action":"transaction","row":"row","txid":txid.to_string()});
    let saved = signers::inspection(&conn, &inspect).unwrap();
    assert_eq!(saved["representative"]["names"][fp], "");
    let mut names = history["names"].clone();
    names[fp] = json!("Finance");
    let rename = json!({"action":"rename","wallet":"w","policy":history["policy"],
        "revision":history["revision"],"names":names});
    let renamed = signers::inspection(&conn, &rename).unwrap();
    assert_eq!(renamed["names"][fp], "Finance");
    assert_eq!(signers::inspection(&conn, &inspect).unwrap(), saved);
    let check = json!({"action":"verify_transaction","row":"row","wallet":"w",
        "policy":history["policy"],"txid":txid.to_string()});
    assert_eq!(signers::inspection(&conn, &check).unwrap(), saved);

    // Both versions are valid. Rechecking the first after seeing the
    // second must show the exact quorum just checked, without creating
    // another receipt or changing the first local timestamp.
    let first_state: String = conn
        .query_row(
            "SELECT state_json FROM chain_observer_instances",
            [],
            |row| row.get(0),
        )
        .unwrap();
    store_witness(&conn, &mut before, original, alternative);
    let second = signers::inspection(&conn, &check).unwrap();
    assert_eq!(second["checks"], 2);
    assert_eq!(second["representative"]["wtxid"], second_wtxid);
    assert_eq!(second["events"][0]["wtxid"], second_wtxid);
    assert_eq!(second["events"][1]["wtxid"], first_wtxid);
    assert_eq!(second["events"][0]["names"][fp], "Finance");
    assert_eq!(second["events"][1], saved["events"][0]);
    assert_eq!(second["representative"]["other_signers"], "witness");
    assert_ne!(second["representative"]["names"], receipt["names"]);
    conn.execute(
        "UPDATE chain_observer_instances SET state_json=?",
        [first_state],
    )
    .unwrap();
    let again = signers::inspection(&conn, &check).unwrap();
    assert_eq!(again["events"], second["events"]);
    assert_eq!(again["checks"], 2);
    assert_eq!(again["representative"]["other_signers"], "witness");
    assert_eq!(again["representative"]["names"], receipt["names"]);
    assert_eq!(again["representative"]["time"], receipt["time"]);
    assert_eq!(again["representative"]["wtxid"], first_wtxid);
}
