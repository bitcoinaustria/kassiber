use super::*;
use bitcoin::{
    absolute, hashes::Hash, transaction, Amount, Network, OutPoint, Transaction, TxIn, TxOut, Txid,
};

const KEY: &str = "tpubD6NzVbkrYhZ4YNMyR58196b7FMyx5eXHTt7rzpoicpbcr3t1iwGbvm2HNfVHDbmGx9XNVHv7NxJoqago4HyeuuQAeen37uT6K3juYEJzjF6";

pub(crate) fn book(binding: Option<&str>) -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    let schema: Value =
        serde_json::from_str(include_str!("../../../store/fixtures/creation.json")).unwrap();
    for sql in schema["statements"].as_array().unwrap() {
        conn.execute_batch(sql.as_str().unwrap()).unwrap();
    }
    let descriptor = |i| format!("wpkh({KEY}/{i}/*)");
    let mut wallet = Wallet::create(descriptor(0), descriptor(1))
        .network(Network::Signet)
        .create_wallet_no_persist()
        .unwrap();
    let tx = |previous_output, script_pubkey, value| Transaction {
        version: transaction::Version::TWO,
        lock_time: absolute::LockTime::ZERO,
        input: vec![TxIn {
            previous_output,
            ..Default::default()
        }],
        output: vec![TxOut {
            value: Amount::from_sat(value),
            script_pubkey,
        }],
    };
    let receive = wallet.reveal_next_address(KeychainKind::External);
    let change = wallet.reveal_next_address(KeychainKind::Internal);
    let funding = tx(
        OutPoint::new(Txid::from_byte_array([3; 32]), 1),
        receive.address.script_pubkey(),
        200_000,
    );
    let spend = tx(
        OutPoint::new(funding.compute_txid(), 0),
        change.address.script_pubkey(),
        50_123,
    );
    let tip = wallet.latest_checkpoint().block_id();
    let mut update = bdk_wallet::Update::default();
    for tx in [funding, spend] {
        update.tx_update.anchors.insert((
            bdk_chain::ConfirmationBlockTime {
                block_id: tip,
                confirmation_time: 1,
            },
            tx.compute_txid(),
        ));
        update.tx_update.txs.push(tx.into());
    }
    wallet.apply_update(update).unwrap();
    let state = json!({"schema_version":1,"bdk_changeset":bdk_state::encode(&wallet.take_staged().unwrap())});
    let config = json!({"descriptor":descriptor(0),"change_descriptor":descriptor(1),"network":"signet","chain":"bitcoin"});
    conn.execute_batch("INSERT INTO workspaces(id,label,created_at) VALUES('ws','Workspace','2026');
        INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p','ws','Book','2026');
        INSERT INTO settings VALUES('context_workspace','ws'),('context_profile','p');
        INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,created_at) VALUES('a','ws','p','treasury','Treasury','asset','2026');").unwrap();
    if let Some(network) = binding {
        conn.execute("INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,acknowledgements_json,inventory_digest,created_at)
        VALUES('p','network',?,'{}','{}','test','2026')",[network]).unwrap();
    }
    let observer = observer_state::instance_id("w", "w", "descriptor:default");
    let checkpoint = json!({"observer_instances":{(observer.as_str()):{
        "observer":"bdk","tip_height":tip.height,"tip_hash":tip.hash.to_string()
    }}});
    conn.execute("INSERT INTO freshness_source_states(profile_id,source_key,source_type,source_label,last_success_at,updated_at,checkpoint_json)
        VALUES('p','onchain_wallet:w','onchain_wallet','Test','2026','2026',?)",[checkpoint.to_string()]).unwrap();
    conn.execute(
        "INSERT INTO wallets VALUES('w','ws','p','a','Demo','descriptor',?,'2026')",
        [config.to_string()],
    )
    .unwrap();
    conn.execute("INSERT INTO chain_observer_instances VALUES(?,'ws','p','w','w','descriptor:default','bdk','bitcoin','signet',1,7,?,'2026','2026')",
        params![observer,state.to_string()]).unwrap();
    conn
}

#[test]
fn local_pages_keep_spent_history_distinct_from_unseen_and_never_advance_the_wallet() {
    let conn = book(Some("signet"));
    let before = conn.total_changes();
    let read = |branch: i64, index: i64, count: i64, export: bool| {
        page(
            &conn,
            &json!({"wallet":"w","branch":branch,"index":index,"count":count,"export":export,
                "expected_scope":{"workspace_id":"ws","profile_id":"p"}}),
        )
    };
    let deposit = read(0, 0, 2, false).unwrap();
    let change = read(1, 0, 2, false).unwrap();
    assert_eq!(deposit["rows"][0]["outputs"], 1);
    assert_eq!(deposit["rows"][0]["coins"], 0);
    assert_eq!(deposit["rows"][0]["balance_sat"], 0);
    assert_eq!(deposit["rows"][1]["outputs"], 0);
    assert_eq!(change["rows"][0]["balance_sat"], 50123);
    assert_eq!(change["rows"][0]["coins"], 1);
    assert_ne!(deposit["rows"][0]["address"], change["rows"][0]["address"]);
    assert!(!deposit.to_string().contains("tpub"));
    assert_eq!(deposit["epoch"], 7);
    let export = read(1, 1, 250, true).unwrap();
    assert_eq!(export["rows"][0], change["rows"][1]);
    assert_eq!(export["rows"][249]["index"], 250);
    assert_eq!(
        read(1, 2147483647, 50, false).unwrap()["rows"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    for (branch, index, count, export) in [
        (2, 0, 1, false),
        (0, -1, 1, false),
        (1, 2147483648, 1, false),
        (1, 0, 101, false),
        (1, 0, 0, true),
        (0, 0, 1001, true),
        (0, 2147483647, 2, true),
    ] {
        assert!(read(branch, index, count, export).is_err());
    }
    assert_eq!(before, conn.total_changes());
}

#[test]
fn single_script_xpub_pages_use_the_synced_family_for_both_branches() {
    let conn = book(Some("signet"));
    let read = |branch| {
        page(
            &conn,
            &json!({"wallet":"w","branch":branch,"index":0,"count":2,"export":false,
        "expected_scope":{"workspace_id":"ws","profile_id":"p"}}),
        )
    };
    let expected = [read(0).unwrap(), read(1).unwrap()];
    let config = json!({"xpub":KEY,"script_types":["p2wpkh"],"network":"signet","chain":"bitcoin"});
    conn.execute("UPDATE wallets SET config_json=?", [config.to_string()])
        .unwrap();
    // Even matching descriptors under a superseded identity are not current.
    let rejected_old = read(1).is_err();
    let id = observer_state::instance_id("w", "w", "xpub:p2wpkh");
    let old = observer_state::instance_id("w", "w", "descriptor:default");
    conn.execute(
        "UPDATE chain_observer_instances SET id=?,source_key='xpub:p2wpkh'",
        [&id],
    )
    .unwrap();
    assert!(read(1).is_err());
    conn.execute(
        "UPDATE freshness_source_states SET checkpoint_json=replace(checkpoint_json,?,?)",
        [&old, &id],
    )
    .unwrap();
    assert_eq!([read(0).unwrap(), read(1).unwrap()], expected);
    assert!(rejected_old);
    conn.execute_batch(
        "UPDATE wallets SET config_json=json_insert(config_json,'$.script_types[1]','p2tr')",
    )
    .unwrap();
    assert!(read(0).is_err());
}

#[test]
fn unrelated_or_stale_observers_cannot_supply_a_page() {
    let conn = book(Some("signet"));
    let request = json!({"wallet":"w","branch":0,"index":0,"count":1,"export":false,
        "expected_scope":{"workspace_id":"ws","profile_id":"p"}});
    for field in ["profile_id", "workspace_id"] {
        let mut stale = request.clone();
        stale["expected_scope"][field] = json!("other");
        assert_eq!(page(&conn, &stale).unwrap_err().code, "stale_context");
    }
    for binding in [None, Some("test")] {
        assert!(page(&book(binding), &request).is_err());
    }
    for sql in [
        "UPDATE freshness_source_states SET paused=1",
        "UPDATE freshness_source_states SET checkpoint_json='{}'",
        "UPDATE chain_observer_instances SET network='test'",
        "UPDATE wallets SET config_json=json_set(config_json,'$.change_descriptor',replace(json_extract(config_json,'$.change_descriptor'),'/1/*','/2/*'))",
    ] {
        conn.execute_batch("SAVEPOINT change").unwrap();
        conn.execute_batch(sql).unwrap();
        assert!(page(&conn, &request).is_err(), "{sql}");
        conn.execute_batch("ROLLBACK TO change; RELEASE change").unwrap();
    }
    assert!(page(&conn, &request).is_ok());
}
