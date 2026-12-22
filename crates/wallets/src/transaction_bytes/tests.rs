use super::*;
use bitcoin::{
    absolute, consensus::serialize, transaction, Amount, ScriptBuf, Sequence, TxIn, TxOut, Witness,
};

fn payment(witness: Witness) -> Transaction {
    Transaction {
        version: transaction::Version::TWO,
        lock_time: absolute::LockTime::ZERO,
        input: vec![TxIn {
            witness,
            ..Default::default()
        }],
        output: vec![TxOut {
            value: Amount::from_sat(1000),
            script_pubkey: ScriptBuf::new(),
        }],
    }
}

fn book(txid: &str) -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    let schema: Value =
        serde_json::from_str(include_str!("../../../store/fixtures/creation.json")).unwrap();
    for sql in schema["statements"].as_array().unwrap() {
        conn.execute_batch(sql.as_str().unwrap()).unwrap();
    }
    conn.execute_batch(
        "INSERT INTO workspaces(id,label,created_at) VALUES('ws','Workspace','2026');
         INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p','ws','Book','2026');
         INSERT INTO settings VALUES('context_workspace','ws'),('context_profile','p');
         INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,created_at)
           VALUES('a','ws','p','treasury','Treasury','asset','2026');
         INSERT INTO wallets VALUES('w','ws','p','a','Demo','descriptor',
           '{\"chain\":\"bitcoin\",\"network\":\"signet\"}','2026');",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,
             fingerprint,occurred_at,direction,asset,amount,fee,created_at)
         VALUES('row','ws','p','w',?1,'txid','f','2026','inbound','BTC',1000000,0,'2026')",
        [txid],
    )
    .unwrap();
    conn
}

fn read_with(conn: &Connection, raw: Value) -> Result<Value> {
    conn.execute(
        "UPDATE transactions SET raw_json=?1 WHERE id='row'",
        [raw.to_string()],
    )
    .unwrap();
    let before = conn.total_changes();
    let result = read(conn, &json!({"row": "row"}), None);
    assert_eq!(conn.total_changes(), before);
    result
}

#[test]
fn stored_bytes_must_be_this_transaction_with_one_witness() {
    let mut witness = Witness::new();
    witness.push([7u8; 32]);
    let mut tx = payment(witness);
    let txid = tx.compute_txid().to_string();
    let hex = encode::serialize_hex(&tx);
    let conn = book(&txid);
    let good = read_with(&conn, json!({"tx": {"raw_hex": hex}})).unwrap();
    assert_eq!(good["hex"], hex);
    assert_eq!(good["source"], "local");
    assert_eq!(good["wtxid"], tx.compute_wtxid().to_string());
    let missing = json!({"supported": false});
    assert_eq!(read_with(&conn, json!({"vin": []})).unwrap(), missing);
    // The txid ignores the witness, so a second copy or a stored wtxid can disagree.
    let mut stripped = tx.clone();
    stripped.input[0].witness.clear();
    let other = encode::serialize_hex(&stripped);
    tx.output[0].value = Amount::from_sat(999);
    for bad in [
        json!({"hex": "ff"}),
        json!({"raw_hex": hex, "wtxid": txid}),
        json!({"raw_hex": hex, "tx": {"hex": other}}),
        json!({"hex": encode::serialize_hex(&tx)}),
    ] {
        let error = read_with(&conn, bad).unwrap_err();
        assert_eq!(error.code, "transaction_bytes_inconsistent");
    }
    assert!(read_with(&conn, json!({"raw_hex": hex, "network": "main"})).is_err());
    for request in [
        json!({}),
        json!({"row": ""}),
        json!({"row": "row", "txid": txid}),
        json!({"row": "row", "lookup": "public"}),
    ] {
        assert_eq!(
            read(&conn, &request, None).unwrap_err().code,
            "validation",
            "{request}"
        );
    }
    conn.execute("UPDATE transactions SET external_id_kind=NULL", [])
        .unwrap();
    assert_eq!(read_with(&conn, json!({"raw_hex": hex})).unwrap(), missing);
}

#[test]
fn wallet_history_answers_without_a_current_sync_but_only_on_its_network() {
    let tx = payment(Witness::from_slice(&[[1u8; 64]]));
    let conn = book(&tx.compute_txid().to_string());
    let mut changes = bdk_wallet::ChangeSet::default();
    changes.tx_graph.txs.insert(std::sync::Arc::new(tx.clone()));
    let state = json!({"schema_version": 1, "bdk_changeset": bdk_state::encode(&changes)});
    conn.execute(
        "INSERT INTO chain_observer_instances VALUES('o','ws','p','w','w','descriptor:default',
             'bdk','bitcoin','signet',1,7,?1,'2026','2026')",
        [state.to_string()],
    )
    .unwrap();
    let found = read_with(&conn, json!({})).unwrap();
    assert_eq!(found["hex"], encode::serialize_hex(&tx));
    // A copy on the row must match the wallet's own, witness included.
    assert_eq!(
        read_with(&conn, json!({"hex": found["hex"]})).unwrap(),
        found
    );
    let mut stripped = tx.clone();
    stripped.input[0].witness.clear();
    let stripped = json!({"hex": encode::serialize_hex(&stripped)});
    assert_eq!(
        read_with(&conn, stripped).unwrap_err().code,
        "transaction_bytes_inconsistent"
    );
    conn.execute("UPDATE chain_observer_instances SET network='main'", [])
        .unwrap();
    assert_eq!(
        read_with(&conn, json!({})).unwrap(),
        json!({"supported": false})
    );
}

/// Every byte belongs to exactly one field, in order.
fn covered(tx: &Transaction, network: Option<Network>) -> (Vec<u8>, Vec<Value>) {
    let raw = serialize(tx);
    let fields = annotate(tx, network);
    let mut at = 0;
    for field in &fields {
        assert_eq!(field["at"], at);
        let len = field["len"].as_u64().unwrap();
        assert!(len > 0);
        at += len;
    }
    assert_eq!(at, raw.len() as u64);
    (raw, fields)
}

#[test]
fn fields_name_every_byte_of_scripts_amounts_and_witnesses() {
    let txid = "0123456789abcdef".repeat(4);
    let signature = [0x30, 6, 2, 1, 1, 2, 1, 1, 1];
    let mut multisig = Witness::new();
    multisig.push([]);
    multisig.push(signature);
    multisig.push([0x51; 253]);
    let address = Address::from_script(
        &ScriptBuf::from_bytes([vec![0, 20], vec![7; 20]].concat()),
        Network::Signet,
    )
    .unwrap();
    let mut tx = payment(multisig);
    tx.lock_time = absolute::LockTime::from_height(876_543).unwrap();
    tx.input[0].previous_output = format!("{txid}:42").parse().unwrap();
    tx.input[0].sequence = Sequence::ENABLE_RBF_NO_LOCKTIME;
    tx.input.push(TxIn {
        witness: Witness::from_slice(&[[1u8; 64]]),
        ..Default::default()
    });
    tx.output = vec![
        TxOut {
            value: Amount::from_sat(123_456),
            script_pubkey: address.script_pubkey(),
        };
        253
    ];
    let (raw, fields) = covered(&tx, Some(Network::Signet));
    let find = |kind: &str| fields.iter().find(|f| f["kind"] == kind).unwrap();
    let bytes = |f: &Value| {
        let at = f["at"].as_u64().unwrap() as usize;
        &raw[at..at + f["len"].as_u64().unwrap() as usize]
    };
    // Shown reversed, as every explorer does; stored in internal byte order.
    assert_eq!(find("previous_txid")["value"], txid);
    assert_eq!(bytes(find("previous_txid"))[0], 0xef);
    assert_eq!(find("previous_index")["value"], 42);
    assert_eq!(find("sequence_rbf")["value"], 4_294_967_293u32);
    assert_eq!(bytes(find("output_count")), [0xfd, 0xfd, 0]);
    assert_eq!(bytes(find("amount_sat")), 123_456u64.to_le_bytes());
    assert_eq!(find("script")["value"], format!("P2WPKH · {address}"));
    assert_eq!(find("sighash")["value"], "SIGHASH_ALL");
    assert_eq!(find("sighash")["item"], 1);
    assert_eq!(bytes(find("sighash")), [1]);
    assert_eq!(bytes(find("ecdsa_signature")), &signature[..8]);
    assert_eq!(find("schnorr_signature")["index"], 1);
    assert_eq!(bytes(find("witness_data")), [0x51; 253]);
    assert_eq!(find("locktime_height")["value"], 876_543);
}

#[test]
fn legacy_inputs_keep_an_empty_count_and_huge_stacks_stay_one_range() {
    let mut tx = payment(Witness::new());
    tx.input[0].script_sig = ScriptBuf::from_bytes(vec![1, 42]);
    let (_, fields) = covered(&tx, None);
    assert!(fields.iter().all(|f| f["part"] != "witness"));
    assert_eq!(fields.last().unwrap()["kind"], "locktime_off");
    tx.input.push(TxIn {
        witness: Witness::from_slice(&[[0u8; 0]; WITNESS_ITEMS + 1]),
        ..Default::default()
    });
    let (raw, fields) = covered(&tx, None);
    let tail = &fields[fields.len() - 4..];
    assert_eq!(tail[0]["kind"], "witness_count");
    assert_eq!(raw[tail[0]["at"].as_u64().unwrap() as usize], 0);
    assert_eq!(tail[1]["value"], WITNESS_ITEMS + 1);
    assert_eq!(tail[2]["kind"], "witness_data");
    assert_eq!(tail[2]["len"], WITNESS_ITEMS + 1);
    assert!(fields.len() < 30);
}

/// The signed native P2WPKH example of BIP143, which also spends a legacy
/// input. The desktop's scene and tests draw this same reply.
#[test]
fn the_desktop_example_is_this_modules_reply() {
    let hex = "01000000000102fff7f7881a8099afa6940d42d1e7f6362bec38171ea3edf433541db4e4ad969f\
               00000000494830450221008b9d1dc26ba6a9cb62127b02742fa9d754cd3bebf337f7a55d114c8e5c\
               dd30be022040529b194ba3f9281a99f2b1c0a19c0489bc22ede944ccf4ecbab4cc618ef3ed01eeff\
               ffffef51e1b804cc89d182d279655c3aa89e815b1b309fe287d9b2b55d57b90ec68a0100000000ff\
               ffffff02202cb206000000001976a9148280b37df378db99f66f85c95a783a76ac7a6d5988ac9093\
               510d000000001976a9143bde42dbee7e4dbe6a21b2d50ce2f0167faa815988ac000247304402203609\
               e17b84f6a7d30c80bfa610b5b4542f32a8a0d5447a12fb1366d7f01cc44a0220573a954c4518331561\
               406f90300e8f3358f51928d43c212a8caed02de67eebee0121025476c2e83188368da1ff3e292e7aca\
               fcdb3566bb0ad253f62fc70f07aeee635711000000";
    let tx: Transaction = encode::deserialize_hex(hex).unwrap();
    let conn = book(&tx.compute_txid().to_string());
    let reply = read_with(&conn, json!({"hex": hex})).unwrap();
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../kassiber-desktop/src/txdetail/raw/example.json"
    );
    let example: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(reply, example, "{reply}");
}
