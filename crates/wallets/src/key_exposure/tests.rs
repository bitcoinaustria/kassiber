use super::*;
use bitcoin::secp256k1::{PublicKey, Secp256k1, SecretKey};

fn book() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    let creation: Value =
        serde_json::from_str(include_str!("../../../store/fixtures/creation.json")).unwrap();
    for sql in creation["statements"].as_array().unwrap() {
        conn.execute_batch(sql.as_str().unwrap()).unwrap();
    }
    conn.execute_batch(
        "INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','2025');
         INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,created_at) VALUES('p','w','Book','EUR','at','2025');
         INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('hot','w','p','Hot','descriptor','{\"network\":\"main\"}','2025');
         INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('cold','w','p','Cold','descriptor','{\"network\":\"main\"}','2025');",
    )
    .unwrap();
    conn
}

fn key(seed: u8) -> Vec<u8> {
    let secret = SecretKey::from_slice(&[seed; 32]).unwrap();
    PublicKey::from_secret_key(&Secp256k1::new(), &secret)
        .serialize()
        .to_vec()
}

fn p2wpkh(key: &[u8]) -> String {
    format!("0014{}", hex(hash160::Hash::hash(key).as_byte_array()))
}

fn p2tr(seed: u8) -> String {
    format!("5120{}", hex(&key(seed)[1..]))
}

fn id(n: u8) -> String {
    format!("{n:02x}").repeat(32)
}

/// Stores one synced transaction of `wallet`: inputs spend `(txid, vout,
/// witness)`, outputs pay `(script, sats)`, and `owned` lists the wallet's
/// own scripts the sync found in it.
fn tx(
    conn: &Connection,
    wallet: &str,
    n: u8,
    vin: &[(String, u32, Vec<String>)],
    vout: &[(&str, u64)],
    owned: &[&str],
) {
    let raw = json!({
        "txid": id(n),
        "vin": vin.iter().map(|(t, v, w)| json!({"txid": t, "vout": v, "witness": w})).collect::<Vec<_>>(),
        "vout": vout.iter().map(|(s, v)| json!({"scriptpubkey": s, "value": v})).collect::<Vec<_>>(),
        "observer_owned_scripts": owned,
    });
    insert(conn, wallet, n, &raw.to_string());
}

fn insert(conn: &Connection, wallet: &str, n: u8, raw: &str) {
    conn.execute(
        "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,raw_json,created_at)
         VALUES(?,'w','p',?,?,?,'inbound','BTC',0,?,'2025')",
        [
            format!("tx{n}-{wallet}"),
            wallet.to_owned(),
            format!("fp{n}-{wallet}"),
            format!("2025-01-{:02}T00:00:00Z", n.max(1)),
            raw.to_owned(),
        ],
    )
    .unwrap();
}

fn run(conn: &Connection, wallet: Option<&str>) -> Value {
    run_with(conn, wallet, Options::default())
}

fn run_with(conn: &Connection, wallet: Option<&str>, options: Options) -> Value {
    let labels = BTreeMap::from([
        ("hot".to_owned(), "Hot".to_owned()),
        ("cold".to_owned(), "Cold".to_owned()),
    ]);
    report(conn, "p", wallet, &labels, options).unwrap()
}

fn find<'a>(report: &'a Value, script: &str) -> &'a Value {
    report["addresses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["script_pubkey"] == script)
        .unwrap_or_else(|| panic!("no address for {script}"))
}

const FOREIGN: &str = "0014ffffffffffffffffffffffffffffffffffffffff";

#[test]
fn statuses_follow_reuse_funding_and_key_exposure() {
    let conn = book();
    let (clean, reused, danger, empty) = (key(1), key(2), key(3), key(4));
    let (clean_s, reused_s, danger_s, empty_s) = (
        p2wpkh(&clean),
        p2wpkh(&reused),
        p2wpkh(&danger),
        p2wpkh(&empty),
    );
    // Funding: every address gets coins, the reused ones twice. Foreign
    // outputs never count, whoever stored them.
    tx(
        &conn,
        "hot",
        1,
        &[(id(0x90), 0, vec![])],
        &[
            (&clean_s, 1_000),
            (&reused_s, 2_000),
            (&danger_s, 3_000),
            (&empty_s, 4_000),
            (FOREIGN, 9_999),
        ],
        &[&clean_s, &reused_s, &danger_s, &empty_s],
    );
    tx(
        &conn,
        "hot",
        2,
        &[(id(0x91), 0, vec![])],
        &[(&reused_s, 5_000), (&danger_s, 6_000), (&empty_s, 7_000)],
        &[&reused_s, &danger_s, &empty_s],
    );
    // One spend from `danger` reveals its key; `empty` is spent out.
    let sig = "30".repeat(36);
    tx(
        &conn,
        "hot",
        3,
        &[
            (id(1), 2, vec![sig.clone(), hex(&danger)]),
            (id(1), 3, vec![sig.clone(), hex(&empty)]),
            (id(2), 2, vec![sig, hex(&empty)]),
        ],
        &[(FOREIGN, 10_000)],
        &[&danger_s, &empty_s],
    );
    let report = run(&conn, None);
    let a = find(&report, &clean_s);
    assert_eq!(a["status"], "clean");
    assert_eq!(a["exposure"], "hidden");
    assert_eq!(a["public_key"], Value::Null);
    assert_eq!(a["funded_msat"], "1000000");
    assert!(a["address"].as_str().unwrap().starts_with("bc1q"));
    let a = find(&report, &reused_s);
    assert_eq!(a["status"], "reused_funded");
    assert_eq!(a["receive_count"], 2);
    assert_eq!(a["funded_msat"], "7000000");
    let a = find(&report, &danger_s);
    assert_eq!(a["status"], "in_danger");
    assert_eq!(a["exposure"], "spent");
    assert_eq!(a["public_key"], hex(&danger));
    assert_eq!(a["public_key_encoding"], "compressed");
    assert_eq!(a["spend_count"], 1);
    assert_eq!(a["funded_msat"], "6000000");
    let spent = a["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["spent"] == true)
        .unwrap();
    assert_eq!(spent["spent_by"], id(3));
    let a = find(&report, &empty_s);
    assert_eq!(a["status"], "reused");
    assert_eq!(a["funded_msat"], "0");
    assert_eq!(a["public_key"], hex(&empty));
    assert!(report["addresses"]
        .as_array()
        .unwrap()
        .iter()
        .all(|a| a["script_pubkey"] != FOREIGN));
    let summary = &report["summary"];
    assert_eq!(summary["state"], "in_danger");
    assert_eq!(summary["address_count"], 4);
    assert_eq!(summary["in_danger_count"], 1);
    assert_eq!(summary["reused_funded_count"], 1);
    assert_eq!(summary["reused_count"], 1);
    assert_eq!(summary["clean_count"], 1);
    assert_eq!(summary["in_danger_msat"], "6000000");
    assert_eq!(summary["in_danger_spent_count"], 1);
    assert_eq!(summary["in_danger_spent_msat"], "6000000");
    assert_eq!(summary["in_danger_on_receive_count"], 0);
    assert_eq!(summary["in_danger_on_receive_msat"], "0");
    assert_eq!(summary["clean_funded_count"], 1);
    assert_eq!(summary["clean_funded_msat"], "1000000");
    assert_eq!(summary["funded_msat"], "14000000");
    // Most urgent first.
    let order: Vec<_> = report["addresses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["status"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(order, ["in_danger", "reused_funded", "reused", "clean"]);
    assert_eq!(report["coverage"]["complete"], true);
    assert_eq!(report["coverage"]["egress"], "none");
}

#[test]
fn taproot_and_bare_keys_are_exposed_from_the_first_receive() {
    let conn = book();
    let (held, spent) = (p2tr(5), p2tr(6));
    let bare = format!("21{}ac", hex(&key(7)));
    tx(
        &conn,
        "hot",
        1,
        &[(id(0x90), 0, vec![])],
        &[(&held, 1_000), (&spent, 2_000), (&bare, 3_000)],
        &[&held, &spent, &bare],
    );
    tx(
        &conn,
        "hot",
        2,
        &[(id(1), 1, vec!["40".repeat(64)])],
        &[(FOREIGN, 1_500)],
        &[&spent],
    );
    let report = run(&conn, None);
    let a = find(&report, &held);
    assert_eq!(a["status"], "in_danger");
    assert_eq!(a["exposure"], "on_receive");
    assert_eq!(a["public_key"], hex(&key(5)[1..]));
    assert_eq!(a["public_key_encoding"], "x_only");
    assert!(a["address"].as_str().unwrap().starts_with("bc1p"));
    // Spent once and empty: the key is public but nothing is left behind it.
    assert_eq!(find(&report, &spent)["status"], "clean");
    let a = find(&report, &bare);
    assert_eq!(a["status"], "in_danger");
    assert_eq!(a["script_type"], "p2pk");
    assert_eq!(a["address"], Value::Null);
    assert_eq!(a["public_key"], hex(&key(7)));
    // Both funded ones are exposed by their script type, not by a spend; the
    // spent-out Taproot address is clean and empty.
    let summary = &report["summary"];
    assert_eq!(summary["in_danger_on_receive_count"], 2);
    assert_eq!(summary["in_danger_on_receive_msat"], "4000000");
    assert_eq!(summary["in_danger_spent_count"], 0);
    assert_eq!(summary["clean_funded_count"], 0);
    assert_eq!(report["options"]["taproot_exposed"], true);

    // Keyhole's "Count Taproot keys as exposed" off: Taproot counts like a
    // hashed type (exposed once spent from), bare P2PK still from the receive.
    let report = run_with(
        &conn,
        None,
        Options {
            taproot_exposed: false,
        },
    );
    assert_eq!(report["options"]["taproot_exposed"], false);
    let a = find(&report, &held);
    assert_eq!(a["status"], "clean");
    assert_eq!(a["exposure"], "hidden");
    assert_eq!(a["public_key"], Value::Null);
    let a = find(&report, &spent);
    assert_eq!(a["exposure"], "spent");
    assert_eq!(a["public_key"], hex(&key(6)[1..]));
    assert_eq!(find(&report, &bare)["status"], "in_danger");
    let summary = &report["summary"];
    assert_eq!(summary["in_danger_on_receive_count"], 1);
    assert_eq!(summary["in_danger_on_receive_msat"], "3000000");
    assert_eq!(summary["clean_funded_count"], 1);
    assert_eq!(summary["clean_funded_msat"], "1000000");
}

#[test]
fn nested_and_legacy_spends_reveal_their_single_key() {
    let conn = book();
    let (nested, legacy) = (key(8), key(9));
    let redeem = hex_bytes(&p2wpkh(&nested)).unwrap();
    let nested_s = format!(
        "a914{}87",
        hex(hash160::Hash::hash(&redeem).as_byte_array())
    );
    let legacy_s = format!(
        "76a914{}88ac",
        hex(hash160::Hash::hash(&legacy).as_byte_array())
    );
    tx(
        &conn,
        "hot",
        1,
        &[(id(0x90), 0, vec![])],
        &[
            (&nested_s, 1_000),
            (&nested_s, 1_000),
            (&legacy_s, 2_000),
            (&legacy_s, 2_000),
        ],
        &[&nested_s, &legacy_s],
    );
    let sig = "30".repeat(71);
    let raw = json!({
        "txid": id(2),
        "vin": [
            {"txid": id(1), "vout": 0, "scriptsig": format!("16{}", hex(&redeem)), "witness": [sig, hex(&nested)]},
            {"txid": id(1), "vout": 2, "scriptsig": format!("47{sig}21{}", hex(&legacy))},
        ],
        "vout": [{"scriptpubkey": FOREIGN, "value": 2_500}],
        "observer_owned_scripts": [nested_s, legacy_s],
    });
    insert(&conn, "hot", 2, &raw.to_string());
    let report = run(&conn, None);
    let a = find(&report, &nested_s);
    assert_eq!(a["status"], "in_danger");
    assert_eq!(a["public_key"], hex(&nested));
    assert!(a["address"].as_str().unwrap().starts_with('3'));
    let a = find(&report, &legacy_s);
    assert_eq!(a["status"], "in_danger");
    assert_eq!(a["public_key"], hex(&legacy));
    assert!(a["address"].as_str().unwrap().starts_with('1'));
}

#[test]
fn inventory_adds_unseen_outputs_and_its_spent_state() {
    let conn = book();
    let s = p2wpkh(&key(10));
    // The graph shows one receive; the inventory knows a second one and that
    // the first is gone, without the spending transaction.
    tx(
        &conn,
        "hot",
        1,
        &[(id(0x90), 0, vec![])],
        &[(&s, 1_000)],
        &[&s],
    );
    conn.execute_batch(&format!(
        "INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,chain,network,asset,amount,txid,vout,outpoint,confirmation_status,script_pubkey,anon_history_json,first_seen_at,last_seen_at,spent_at,raw_json)
         VALUES('u1','w','p','hot','bitcoin','main','BTC',1000000,'{a}',0,'{a}:0','confirmed','{s}','[]','2025','2025','2025-02','{{}}');
         INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,chain,network,asset,amount,txid,vout,outpoint,confirmation_status,script_pubkey,anon_history_json,first_seen_at,last_seen_at,raw_json)
         VALUES('u2','w','p','hot','bitcoin','main','BTC',5000000,'{b}',1,'{b}:1','confirmed','{s}','[]','2025','2025','{{}}');",
        a = id(1),
        b = id(7),
    ))
    .unwrap();
    let report = run(&conn, None);
    let a = find(&report, &s);
    assert_eq!(a["receive_count"], 2);
    assert_eq!(a["spend_count"], 1);
    assert_eq!(a["status"], "in_danger");
    // Spent without a stored spending input: exposed, but no key to show.
    assert_eq!(a["public_key"], Value::Null);
    assert_eq!(a["funded_msat"], "5000000");
    assert_eq!(report["coverage"]["inventory_outputs"], 2);
}

#[test]
fn coverage_names_what_could_not_be_assessed() {
    let conn = book();
    let s = p2wpkh(&key(11));
    tx(
        &conn,
        "hot",
        1,
        &[(id(0x90), 0, vec![])],
        &[(&s, 1_000)],
        &[&s],
    );
    // A CSV-style row without a graph, a graph without ownership, a removed
    // transaction and a Liquid row.
    insert(&conn, "hot", 2, r#"{"txid":"","note":"csv"}"#);
    insert(
        &conn,
        "hot",
        3,
        &json!({"txid": id(3), "vin": [], "vout": [{"scriptpubkey": s, "value": 5}]}).to_string(),
    );
    insert(
        &conn,
        "hot",
        4,
        &json!({"txid": id(4), "removed": true, "vin": [], "vout": [{"scriptpubkey": s, "value": 5}], "observer_owned_scripts": [s]}).to_string(),
    );
    insert(
        &conn,
        "hot",
        5,
        &json!({"txid": id(5), "chain": "liquid", "network": "liquidv1"}).to_string(),
    );
    // An exchange record without a graph is custodial, not a coverage gap;
    // its outputs to a script of ours are not our receives.
    conn.execute_batch(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('x','w','p','Exchange','strike','{}','2025');",
    )
    .unwrap();
    insert(&conn, "x", 6, r#"{"id":"strike-1"}"#);
    insert(
        &conn,
        "x",
        7,
        &json!({"txid": id(7), "vin": [], "vout": [{"scriptpubkey": s, "value": 5}], "observer_owned_scripts": [s]}).to_string(),
    );
    let report = run(&conn, None);
    let c = &report["coverage"];
    assert_eq!(c["transactions"], 7);
    assert_eq!(c["transactions_custodial"], 2);
    assert_eq!(c["transactions_with_graph"], 1);
    assert_eq!(c["transactions_without_graph"], 1);
    assert_eq!(c["transactions_without_ownership"], 1);
    assert_eq!(c["transactions_retracted"], 1);
    assert_eq!(c["transactions_other_chain"], 1);
    assert_eq!(c["complete"], false);
    // The removed transaction's output is not a receive.
    assert_eq!(find(&report, &s)["receive_count"], 1);
}

#[test]
fn wallet_scope_keeps_book_wide_spends_and_merges_shared_scripts() {
    let conn = book();
    let shared = p2wpkh(&key(12));
    let cold_only = p2wpkh(&key(13));
    // The same funding transaction stored by both wallets (one script both
    // watch) counts once and names both wallets.
    for wallet in ["hot", "cold"] {
        tx(
            &conn,
            wallet,
            1,
            &[(id(0x90), 0, vec![])],
            &[(&shared, 1_000), (&cold_only, 2_000)],
            &[&shared, &cold_only],
        );
    }
    let report = run(&conn, None);
    let a = find(&report, &shared);
    assert_eq!(a["receive_count"], 1);
    let labels: Vec<_> = a["wallets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["label"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(labels, ["Cold", "Hot"]);
    // A spend stored only by the cold wallet still counts in hot's scope.
    tx(
        &conn,
        "cold",
        2,
        &[(id(1), 0, vec!["30".repeat(70), hex(&key(12))])],
        &[(FOREIGN, 900)],
        &[&shared],
    );
    let hot = run(&conn, Some("hot"));
    assert_eq!(find(&hot, &shared)["spend_count"], 1);
    assert_eq!(hot["coverage"]["transactions"], 1);
    assert_eq!(hot["summary"]["address_count"], 2);
}

#[test]
fn an_empty_book_has_no_addresses() {
    let report = run(&book(), None);
    assert_eq!(report["summary"]["state"], "no_addresses");
    assert_eq!(report["addresses"], json!([]));
    assert_eq!(report["coverage"]["complete"], true);
}

#[test]
fn reading_writes_nothing() {
    let conn = book();
    let s = p2wpkh(&key(14));
    tx(
        &conn,
        "hot",
        1,
        &[(id(0x90), 0, vec![])],
        &[(&s, 1_000)],
        &[&s],
    );
    let before = conn.total_changes();
    run(&conn, None);
    assert_eq!(conn.total_changes(), before);
}

#[test]
fn electrum_graphs_take_their_txid_from_the_external_id() {
    let conn = book();
    let s = p2wpkh(&key(15));
    // Electrum-synced rows store the graph without a `txid`; the row's
    // `external_id` names the transaction.
    for (n, raw) in [
        (
            1,
            json!({"vin": [{"txid": id(0x90), "vout": 0}], "vout": [{"scriptpubkey": s, "value": 1_000}, {"scriptpubkey": s, "value": 2_000}], "observer_owned_scripts": [s]}),
        ),
        (
            2,
            json!({"vin": [{"txid": id(1), "vout": 0, "witness": ["30".repeat(70), hex(&key(15))]}], "vout": [{"scriptpubkey": FOREIGN, "value": 900}], "observer_owned_scripts": [s]}),
        ),
    ] {
        insert(&conn, "hot", n, &raw.to_string());
        conn.execute(
            "UPDATE transactions SET external_id = ?, external_id_kind = 'txid' WHERE id = ?",
            [id(n), format!("tx{n}-hot")],
        )
        .unwrap();
    }
    let report = run(&conn, None);
    assert_eq!(report["coverage"]["transactions_without_graph"], 0);
    let a = find(&report, &s);
    assert_eq!(a["receive_count"], 2);
    assert_eq!(a["spend_count"], 1);
    assert_eq!(a["status"], "in_danger");
    assert_eq!(a["public_key"], hex(&key(15)));
}

#[test]
fn raw_transactions_supply_unlocking_data_the_graph_left_out() {
    use bitcoin::{
        absolute::LockTime, consensus, script::PushBytesBuf, transaction::Version, Amount,
        OutPoint, ScriptBuf, Sequence, Transaction, TxIn, TxOut, Txid, Witness,
    };
    let conn = book();
    let pk = key(16);
    let s = format!(
        "76a914{}88ac",
        hex(hash160::Hash::hash(&pk).as_byte_array())
    );
    tx(
        &conn,
        "hot",
        1,
        &[(id(0x90), 0, vec![])],
        &[(&s, 1_000), (&s, 2_000)],
        &[&s],
    );
    let push = |bytes: &[u8]| PushBytesBuf::try_from(bytes.to_vec()).unwrap();
    let spend = Transaction {
        version: Version::TWO,
        lock_time: LockTime::ZERO,
        input: vec![TxIn {
            previous_output: OutPoint::new(id(1).parse::<Txid>().unwrap(), 0),
            script_sig: bitcoin::script::Builder::new()
                .push_slice(push(&[0x30; 71]))
                .push_slice(push(&pk))
                .into_script(),
            sequence: Sequence::MAX,
            witness: Witness::new(),
        }],
        output: vec![TxOut {
            value: Amount::from_sat(900),
            script_pubkey: ScriptBuf::from_bytes(hex_bytes(FOREIGN).unwrap()),
        }],
    };
    let spend_id = spend.compute_txid().to_string();
    // The graph's input names only the outpoint, as Electrum graphs do.
    let graph = json!({
        "raw_hex": hex(&consensus::serialize(&spend)),
        "vin": [{"txid": id(1), "vout": 0}],
        "vout": [{"scriptpubkey": FOREIGN, "value": 900}],
        "observer_owned_scripts": [s],
    });
    insert(&conn, "hot", 2, &graph.to_string());
    conn.execute(
        "UPDATE transactions SET external_id = ? WHERE id = 'tx2-hot'",
        [&spend_id],
    )
    .unwrap();
    // A raw transaction that is not the row's transaction is ignored.
    assert!(decoded(&graph["raw_hex"], &spend_id).is_some());
    assert!(decoded(&graph["raw_hex"], &id(3)).is_none());
    let report = run(&conn, None);
    let a = find(&report, &s);
    assert_eq!(a["status"], "in_danger");
    assert_eq!(a["public_key"], hex(&pk));
    assert_eq!(a["outputs"][0]["spent_by"], spend_id);
}

fn utxo(
    conn: &Connection,
    n: u8,
    network: &str,
    txid: &str,
    sats: i64,
    script: &str,
    address: &str,
) {
    conn.execute(
        "INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,chain,network,asset,amount,txid,vout,outpoint,confirmation_status,script_pubkey,address,anon_history_json,first_seen_at,last_seen_at,raw_json)
         VALUES(?,'w','p','hot','bitcoin',?,'BTC',?,?,0,?,'confirmed',NULLIF(?,''),NULLIF(?,''),'[]','2025','2025','{}')",
        kassiber_store::rusqlite::params![
            format!("u{n}"),
            network,
            sats * 1000,
            txid,
            format!("{txid}:0"),
            script,
            address
        ],
    )
    .unwrap();
}

fn reveal(seed: u8) -> Vec<String> {
    vec!["00".into(), hex(&key(seed))]
}

#[test]
fn a_confirmed_spender_replaces_an_unconfirmed_one() {
    let conn = book();
    let s = p2wpkh(&key(20));
    tx(&conn, "hot", 1, &[], &[(&s, 1_000)], &[&s]);
    // An unconfirmed spend the compatibility observer kept, then the
    // confirmed replacement of the same input.
    let spend = |n: u8, confirmations: i64| {
        json!({"txid": id(n), "confirmations": confirmations,
               "vin": [{"txid": id(1), "vout": 0, "witness": reveal(20)}],
               "vout": [{"scriptpubkey": FOREIGN, "value": 900}],
               "observer_owned_scripts": []})
        .to_string()
    };
    insert(&conn, "hot", 2, &spend(2, 0));
    insert(&conn, "hot", 3, &spend(3, 2));
    let report = run(&conn, None);
    let a = find(&report, &s);
    assert_eq!(a["outputs"][0]["spent_by"], id(3));
    assert_eq!(a["spend_count"], 1);
}

#[test]
fn outpoints_stay_apart_per_network() {
    let conn = book();
    conn.execute_batch(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('reg','w','p','Reg','descriptor','{\"network\":\"regtest\"}','2025');",
    )
    .unwrap();
    let s = p2wpkh(&key(21));
    // The same txid on two networks; only the regtest output is spent.
    tx(&conn, "hot", 1, &[], &[(&s, 1_000)], &[&s]);
    let raw = |n: u8, vin: Value, owned: &[&str]| {
        json!({"txid": id(n), "vin": vin, "vout": [{"scriptpubkey": &s, "value": 1_000}],
               "observer_owned_scripts": owned})
        .to_string()
    };
    conn.execute(
        "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,raw_json,created_at)
         VALUES('r1','w','p','reg','fr1','2025-01-01T00:00:00Z','inbound','BTC',0,?,'2025')",
        [raw(1, json!([]), &[&s])],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,raw_json,created_at)
         VALUES('r2','w','p','reg','fr2','2025-01-02T00:00:00Z','outbound','BTC',0,?,'2025')",
        [raw(2, json!([{"txid": id(1), "vout": 0, "witness": reveal(21)}]), &[])],
    )
    .unwrap();
    let report = run(&conn, None);
    let on = |network: &str| {
        report["addresses"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| {
                a["network"] == network && a["outputs"][0]["outpoint"] == format!("{}:0", id(1))
            })
            .unwrap()
            .clone()
    };
    assert_eq!(on("main")["outputs"][0]["spent"], false);
    assert_eq!(on("main")["status"], "clean");
    assert_eq!(on("regtest")["outputs"][0]["spent"], true);
}

#[test]
fn an_address_only_inventory_coin_is_assessed_from_its_address() {
    let conn = book();
    let s = p2wpkh(&key(22));
    let address = address_of(&hex_bytes(&s).unwrap(), "main").unwrap();
    // A file import names the address only; a second row has neither.
    utxo(&conn, 1, "main", &id(1), 2_000, "", &address);
    utxo(&conn, 2, "main", &id(2), 3_000, "", "not-an-address");
    let report = run(&conn, None);
    let a = find(&report, &s);
    assert_eq!(a["address"], address);
    assert_eq!(a["funded_msat"], "2000000");
    assert_eq!(report["coverage"]["inventory_unreadable"], 1);
    assert_eq!(report["coverage"]["complete"], false);
}

#[test]
fn the_script_decides_the_address_and_mainnet_spellings_agree() {
    let conn = book();
    let s = p2wpkh(&key(23));
    let other = address_of(&hex_bytes(&p2wpkh(&key(24))).unwrap(), "main").unwrap();
    // Stored address text that does not match the script, on `mainnet`.
    utxo(&conn, 1, "mainnet", &id(1), 2_000, &s, &other);
    let report = run(&conn, None);
    let a = find(&report, &s);
    assert_eq!(a["network"], "main");
    assert_eq!(
        a["address"],
        address_of(&hex_bytes(&s).unwrap(), "main").unwrap()
    );
}

#[test]
fn a_spend_found_by_its_prevout_script_reveals_the_key() {
    let conn = book();
    let s = p2wpkh(&key(25));
    // The funding of the spent output was never stored; the input carries
    // its prevout script. A later receive to the same address is funded.
    let spend = json!({"txid": id(2),
        "vin": [{"txid": id(0x80), "vout": 0, "witness": reveal(25),
                 "prevout": {"scriptpubkey": &s, "value": 500}}],
        "vout": [{"scriptpubkey": FOREIGN, "value": 400}],
        "observer_owned_scripts": []});
    insert(&conn, "hot", 2, &spend.to_string());
    tx(&conn, "hot", 3, &[], &[(&s, 1_000)], &[&s]);
    let report = run(&conn, None);
    let a = find(&report, &s);
    assert_eq!(a["status"], "in_danger");
    assert_eq!(a["exposure"], "spent");
    assert_eq!(a["public_key"], hex(&key(25)));
    assert_eq!(a["spend_count"], 1);
}

#[test]
fn a_revealed_key_leads_a_larger_taproot_balance_and_zero_is_not_funded() {
    let conn = book();
    let s = p2wpkh(&key(26));
    let t = p2tr(27);
    let empty = p2tr(28);
    tx(&conn, "hot", 1, &[], &[(&s, 1_000), (&s, 500)], &[&s]);
    tx(
        &conn,
        "hot",
        2,
        &[(id(1), 0, reveal(26))],
        &[(&t, 9_000_000), (&empty, 0)],
        &[&t, &empty],
    );
    let report = run(&conn, None);
    assert_eq!(report["addresses"][0]["script_pubkey"], s);
    assert_eq!(report["addresses"][1]["script_pubkey"], t);
    let zero = find(&report, &empty);
    assert_eq!(zero["funded_output_count"], 0);
    assert_ne!(zero["status"], "in_danger");
}

#[test]
fn a_bare_key_script_shows_no_stored_address_text() {
    let conn = book();
    let bare = format!("21{}ac", hex(&key(29)));
    utxo(
        &conn,
        1,
        "main",
        &id(1),
        2_000,
        &bare,
        "not-from-this-script",
    );
    let report = run(&conn, None);
    assert_eq!(find(&report, &bare)["address"], Value::Null);
}

#[test]
fn a_key_revealed_under_one_script_exposes_its_other_scripts() {
    let conn = book();
    let k = key(31);
    let wpkh = p2wpkh(&k);
    let pkh = format!("76a914{}88ac", hex(hash160::Hash::hash(&k).as_byte_array()));
    // A multi-script watch: the P2WPKH address was spent from (key on
    // chain), the P2PKH address of the same key is still funded.
    tx(
        &conn,
        "hot",
        1,
        &[],
        &[(&wpkh, 1_000), (&pkh, 2_000)],
        &[&wpkh, &pkh],
    );
    tx(
        &conn,
        "hot",
        2,
        &[(id(1), 0, reveal(31))],
        &[(FOREIGN, 900)],
        &[],
    );
    let report = run(&conn, None);
    let a = find(&report, &pkh);
    assert_eq!(a["status"], "in_danger");
    assert_eq!(a["exposure"], "spent");
    assert_eq!(a["public_key"], hex(&k));
}

#[test]
fn an_own_input_whose_funding_was_never_stored_counts_as_a_receive() {
    let conn = book();
    let s = p2wpkh(&key(32));
    // Only the spend was synced; its input names our script and the amount.
    let spend = json!({"txid": id(2),
        "vin": [{"txid": id(0x81), "vout": 3, "witness": reveal(32),
                 "prevout": {"scriptpubkey": &s, "value": 700}}],
        "vout": [{"scriptpubkey": FOREIGN, "value": 600}],
        "observer_owned_scripts": [&s]});
    insert(&conn, "hot", 2, &spend.to_string());
    let report = run(&conn, None);
    let a = find(&report, &s);
    assert_eq!(a["receive_count"], 1);
    assert_eq!(a["spend_count"], 1);
    assert_eq!(a["received_msat"], "700000");
    assert_eq!(a["outputs"][0]["outpoint"], format!("{}:3", id(0x81)));
    assert_eq!(a["outputs"][0]["spent_by"], id(2));
    assert_eq!(a["public_key"], hex(&key(32)));
    // Another wallet's input with our script is no receive of ours.
    let foreign = p2wpkh(&key(33));
    let other = json!({"txid": id(3),
        "vin": [{"txid": id(0x82), "vout": 0, "witness": reveal(33),
                 "prevout": {"scriptpubkey": &foreign, "value": 700}}],
        "vout": [{"scriptpubkey": FOREIGN, "value": 600}],
        "observer_owned_scripts": []});
    insert(&conn, "hot", 3, &other.to_string());
    let report = run(&conn, None);
    assert!(report["addresses"]
        .as_array()
        .unwrap()
        .iter()
        .all(|a| a["script_pubkey"] != foreign));
}

#[test]
fn a_replaced_transaction_moves_nothing_but_its_broadcast_reveals_the_key() {
    let conn = book();
    let (a_key, b_key) = (key(34), key(35));
    let (a, b, change) = (p2wpkh(&a_key), p2wpkh(&b_key), p2wpkh(&key(36)));
    tx(&conn, "hot", 1, &[], &[(&a, 1_000), (&b, 2_000)], &[&a, &b]);
    // An unconfirmed spend of both coins with change back to us, then a
    // confirmed replacement that spends only the first coin.
    let replaced = json!({"txid": id(2), "confirmations": 0,
        "vin": [{"txid": id(1), "vout": 0, "witness": reveal(34)},
                {"txid": id(1), "vout": 1, "witness": reveal(35)}],
        "vout": [{"scriptpubkey": FOREIGN, "value": 2_000}, {"scriptpubkey": &change, "value": 900}],
        "observer_owned_scripts": [&a, &b, &change]});
    insert(&conn, "hot", 2, &replaced.to_string());
    let replacement = json!({"txid": id(3), "confirmations": 3,
        "vin": [{"txid": id(1), "vout": 0, "witness": reveal(34)}],
        "vout": [{"scriptpubkey": FOREIGN, "value": 800}],
        "observer_owned_scripts": [&a]});
    insert(&conn, "hot", 3, &replacement.to_string());
    let report = run(&conn, None);
    // The change of the replaced transaction never existed.
    assert!(report["addresses"]
        .as_array()
        .unwrap()
        .iter()
        .all(|x| x["script_pubkey"] != change));
    assert_eq!(report["coverage"]["transactions_replaced"], 1);
    assert_eq!(find(&report, &a)["outputs"][0]["spent_by"], id(3));
    // The second coin is still there, its key out since the broadcast.
    let second = find(&report, &b);
    assert_eq!(second["spend_count"], 0);
    assert_eq!(second["funded_msat"], "2000000");
    assert_eq!(second["status"], "in_danger");
    assert_eq!(second["public_key"], hex(&b_key));
}

#[test]
fn wallets_that_disagree_on_an_amount_leave_it_unknown() {
    let conn = book();
    let s = p2wpkh(&key(37));
    tx(&conn, "hot", 1, &[], &[(&s, 1_000)], &[&s]);
    tx(&conn, "cold", 1, &[], &[(&s, 1_001)], &[&s]);
    let report = run(&conn, None);
    let a = find(&report, &s);
    assert_eq!(a["received_msat"], Value::Null);
    assert_eq!(a["outputs"][0]["amount_msat"], Value::Null);
    assert_eq!(report["coverage"]["amount_conflicts"], 1);
    assert_eq!(report["coverage"]["complete"], false);
}

#[test]
fn a_wallet_report_takes_the_rest_of_the_books_spends_and_keys() {
    let conn = book();
    let k = key(38);
    let (wpkh, pkh) = (
        p2wpkh(&k),
        format!("76a914{}88ac", hex(hash160::Hash::hash(&k).as_byte_array())),
    );
    let shared = p2wpkh(&key(39));
    // Hot watches the P2PKH form of a key cold spent from as P2WPKH.
    tx(
        &conn,
        "hot",
        1,
        &[],
        &[(&pkh, 2_000), (&shared, 3_000)],
        &[&pkh, &shared],
    );
    tx(&conn, "cold", 2, &[], &[(&wpkh, 1_000)], &[&wpkh]);
    tx(
        &conn,
        "cold",
        3,
        &[(id(2), 0, reveal(38))],
        &[(FOREIGN, 900)],
        &[&wpkh],
    );
    // Only cold's inventory knows the shared coin was spent.
    conn.execute(
        "INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,chain,network,asset,amount,txid,vout,outpoint,confirmation_status,script_pubkey,anon_history_json,first_seen_at,last_seen_at,spent_by,raw_json)
         VALUES('c1','w','p','cold','bitcoin','main','BTC',3000000,?,1,?,'confirmed',?,'[]','2025','2025',?,'{}')",
        kassiber_store::rusqlite::params![id(1), format!("{}:1", id(1)), shared, id(9)],
    )
    .unwrap();
    let hot = run(&conn, Some("hot"));
    let a = find(&hot, &pkh);
    assert_eq!(a["status"], "in_danger");
    assert_eq!(a["public_key"], hex(&k));
    let b = find(&hot, &shared);
    assert_eq!(b["outputs"][0]["spent_by"], id(9));
    assert_eq!(b["funded_output_count"], 0);
    // Cold's inventory row adds no receive or coverage to hot's report.
    assert_eq!(hot["coverage"]["inventory_outputs"], 0);
    assert_eq!(hot["summary"]["address_count"], 2);
}

#[test]
fn a_key_only_the_raw_transaction_carries_counts_for_a_missing_parent() {
    use bitcoin::{
        absolute::LockTime, consensus, script::PushBytesBuf, transaction::Version, Amount,
        OutPoint, ScriptBuf, Sequence, Transaction, TxIn, TxOut, Txid, Witness,
    };
    let conn = book();
    let pk = key(40);
    let s = format!(
        "76a914{}88ac",
        hex(hash160::Hash::hash(&pk).as_byte_array())
    );
    let push = |bytes: &[u8]| PushBytesBuf::try_from(bytes.to_vec()).unwrap();
    let spend = Transaction {
        version: Version::TWO,
        lock_time: LockTime::ZERO,
        input: vec![TxIn {
            previous_output: OutPoint::new(id(0x83).parse::<Txid>().unwrap(), 0),
            script_sig: bitcoin::script::Builder::new()
                .push_slice(push(&[0x30; 71]))
                .push_slice(push(&pk))
                .into_script(),
            sequence: Sequence::MAX,
            witness: Witness::new(),
        }],
        output: vec![TxOut {
            value: Amount::from_sat(900),
            script_pubkey: ScriptBuf::from_bytes(hex_bytes(FOREIGN).unwrap()),
        }],
    };
    let spend_id = spend.compute_txid().to_string();
    // The graph names the prevout script but no unlocking data; the
    // funding transaction was never stored. A later receive is funded.
    let graph = json!({
        "txid": spend_id,
        "raw_hex": hex(&consensus::serialize(&spend)),
        "vin": [{"txid": id(0x83), "vout": 0, "prevout": {"scriptpubkey": &s, "value": 1_000}}],
        "vout": [{"scriptpubkey": FOREIGN, "value": 900}],
        "observer_owned_scripts": [],
    });
    insert(&conn, "hot", 2, &graph.to_string());
    tx(&conn, "hot", 3, &[], &[(&s, 5_000)], &[&s]);
    let report = run(&conn, None);
    let a = find(&report, &s);
    assert_eq!(a["status"], "in_danger");
    assert_eq!(a["public_key"], hex(&pk));
}

#[test]
fn an_unconfirmed_child_of_a_replaced_transaction_never_existed_either() {
    let conn = book();
    let (a, change, grandchild) = (p2wpkh(&key(41)), p2wpkh(&key(42)), p2wpkh(&key(43)));
    tx(&conn, "hot", 1, &[], &[(&a, 1_000)], &[&a]);
    let unconfirmed = |n: u8, parent: String, out: &str| {
        json!({"txid": id(n), "confirmations": 0,
               "vin": [{"txid": parent, "vout": 0, "witness": reveal(41)}],
               "vout": [{"scriptpubkey": out, "value": 800}],
               "observer_owned_scripts": [out]})
        .to_string()
    };
    // Parent spends `a` with change; the child spends that change on.
    insert(&conn, "hot", 2, &unconfirmed(2, id(1), &change));
    insert(&conn, "hot", 3, &unconfirmed(3, id(2), &grandchild));
    // A confirmed replacement of the parent spends `a` elsewhere.
    let replacement = json!({"txid": id(4), "confirmations": 2,
        "vin": [{"txid": id(1), "vout": 0, "witness": reveal(41)}],
        "vout": [{"scriptpubkey": FOREIGN, "value": 900}],
        "observer_owned_scripts": [&a]});
    insert(&conn, "hot", 4, &replacement.to_string());
    let report = run(&conn, None);
    for gone in [&change, &grandchild] {
        assert!(report["addresses"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| &x["script_pubkey"] != gone));
    }
    assert_eq!(report["coverage"]["transactions_replaced"], 2);
    assert_eq!(report["summary"]["funded_msat"], "0");
}

#[test]
fn an_uncompressed_key_on_chain_exposes_the_compressed_keys_scripts() {
    use bitcoin::secp256k1::{PublicKey, Secp256k1, SecretKey};
    let conn = book();
    let point = PublicKey::from_secret_key(
        &Secp256k1::new(),
        &SecretKey::from_slice(&[44; 32]).unwrap(),
    );
    let long = point.serialize_uncompressed().to_vec();
    let pkh_long = format!(
        "76a914{}88ac",
        hex(hash160::Hash::hash(&long).as_byte_array())
    );
    let wpkh = p2wpkh(&point.serialize());
    tx(
        &conn,
        "hot",
        1,
        &[],
        &[(&pkh_long, 1_000), (&wpkh, 2_000)],
        &[&pkh_long, &wpkh],
    );
    // A legacy spend reveals the uncompressed key in its scriptSig.
    let sig = format!("47{}41{}", "30".repeat(71), hex(&long));
    let spend = json!({"txid": id(2),
        "vin": [{"txid": id(1), "vout": 0, "scriptsig": sig}],
        "vout": [{"scriptpubkey": FOREIGN, "value": 900}],
        "observer_owned_scripts": [&pkh_long]});
    insert(&conn, "hot", 2, &spend.to_string());
    let report = run(&conn, None);
    assert_eq!(find(&report, &pkh_long)["public_key"], hex(&long));
    let a = find(&report, &wpkh);
    assert_eq!(a["status"], "in_danger");
    assert_eq!(a["public_key"], hex(&point.serialize()));
}

#[test]
fn a_key_revealed_by_spending_a_replaced_output_still_counts() {
    let conn = book();
    let k = key(45);
    let pkh = format!("76a914{}88ac", hex(hash160::Hash::hash(&k).as_byte_array()));
    let (a, wpkh) = (p2wpkh(&key(46)), p2wpkh(&k));
    tx(
        &conn,
        "hot",
        1,
        &[],
        &[(&a, 1_000), (&wpkh, 2_000)],
        &[&a, &wpkh],
    );
    // An unconfirmed parent pays the key's P2PKH form; an unconfirmed child
    // spends it, putting the key in its scriptSig.
    let parent = json!({"txid": id(2), "confirmations": 0,
        "vin": [{"txid": id(1), "vout": 0, "witness": reveal(46)}],
        "vout": [{"scriptpubkey": &pkh, "value": 900}],
        "observer_owned_scripts": [&a, &pkh]});
    insert(&conn, "hot", 2, &parent.to_string());
    let sig = format!("47{}21{}", "30".repeat(71), hex(&k));
    let child = json!({"txid": id(3), "confirmations": 0,
        "vin": [{"txid": id(2), "vout": 0, "scriptsig": sig}],
        "vout": [{"scriptpubkey": FOREIGN, "value": 800}],
        "observer_owned_scripts": [&pkh]});
    insert(&conn, "hot", 3, &child.to_string());
    // A confirmed replacement of the parent pays elsewhere.
    let replacement = json!({"txid": id(4), "confirmations": 2,
        "vin": [{"txid": id(1), "vout": 0, "witness": reveal(46)}],
        "vout": [{"scriptpubkey": FOREIGN, "value": 950}],
        "observer_owned_scripts": [&a]});
    insert(&conn, "hot", 4, &replacement.to_string());
    let report = run(&conn, None);
    // The P2PKH output never existed, but its spend's broadcast showed the key.
    assert!(report["addresses"]
        .as_array()
        .unwrap()
        .iter()
        .all(|x| x["script_pubkey"] != pkh));
    let other = find(&report, &wpkh);
    assert_eq!(other["status"], "in_danger");
    assert_eq!(other["public_key"], hex(&k));
}

#[test]
fn an_unconfirmed_receive_that_vanished_with_its_retracted_transaction_is_no_spend() {
    let conn = book();
    let (s, kept) = (p2wpkh(&key(47)), p2wpkh(&key(48)));
    // Hot keeps transaction history; the replaced payment's row was retracted.
    tx(&conn, "hot", 1, &[], &[(&kept, 1_000)], &[&kept]);
    let row = |wallet: &str, n: u8, block_height: Option<i64>| {
        conn.execute(
            "INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,chain,network,asset,amount,txid,vout,outpoint,confirmation_status,confirmations,block_height,script_pubkey,anon_history_json,first_seen_at,last_seen_at,spent_at,raw_json)
             VALUES(?,'w','p',?,'bitcoin','main','BTC',1000000,?,0,?,'unconfirmed',0,?,?,'[]','2025','2025','2025-02','{}')",
            kassiber_store::rusqlite::params![
                format!("v{n}-{wallet}"),
                wallet,
                id(n),
                format!("{}:0", id(n)),
                block_height,
                s
            ],
        )
        .unwrap();
    };
    row("hot", 5, None);
    let report = run(&conn, None);
    assert!(report["addresses"]
        .as_array()
        .unwrap()
        .iter()
        .all(|x| x["script_pubkey"] != s));
    assert_eq!(report["coverage"]["transactions_replaced"], 1);
    // A confirmed coin, or one of an inventory-only wallet, stays a spend.
    row("hot", 6, Some(100));
    row("cold", 7, None);
    let report = run(&conn, None);
    let a = find(&report, &s);
    assert_eq!(a["receive_count"], 2);
    assert_eq!(a["exposure"], "spent");
}

#[test]
fn a_bare_key_a_replaced_transaction_paid_to_stays_out() {
    let conn = book();
    let k = key(49);
    let (a, wpkh, bare) = (p2wpkh(&key(50)), p2wpkh(&k), format!("21{}ac", hex(&k)));
    tx(
        &conn,
        "hot",
        1,
        &[],
        &[(&a, 1_000), (&wpkh, 2_000)],
        &[&a, &wpkh],
    );
    // The replaced transaction paid the key bare; nothing spent that output.
    let replaced = json!({"txid": id(2), "confirmations": 0,
        "vin": [{"txid": id(1), "vout": 0, "witness": reveal(50)}],
        "vout": [{"scriptpubkey": &bare, "value": 900}],
        "observer_owned_scripts": [&a, &bare]});
    insert(&conn, "hot", 2, &replaced.to_string());
    let replacement = json!({"txid": id(3), "confirmations": 2,
        "vin": [{"txid": id(1), "vout": 0, "witness": reveal(50)}],
        "vout": [{"scriptpubkey": FOREIGN, "value": 950}],
        "observer_owned_scripts": [&a]});
    insert(&conn, "hot", 3, &replacement.to_string());
    let report = run(&conn, None);
    assert!(report["addresses"]
        .as_array()
        .unwrap()
        .iter()
        .all(|x| x["script_pubkey"] != bare));
    let other = find(&report, &wpkh);
    assert_eq!(other["status"], "in_danger");
    assert_eq!(other["public_key"], hex(&k));
}

#[test]
fn a_stored_confirmation_time_settles_a_graph_without_one() {
    let conn = book();
    let (s, change) = (p2wpkh(&key(51)), p2wpkh(&key(52)));
    tx(&conn, "hot", 1, &[], &[(&s, 1_000)], &[&s]);
    // Bitcoin Core graphs carry no confirmation; `confirmed_at` does. The
    // earlier spend kept its change; the confirmed one replaced it.
    tx(
        &conn,
        "hot",
        2,
        &[(id(1), 0, reveal(51))],
        &[(&change, 900)],
        &[&s, &change],
    );
    tx(
        &conn,
        "cold",
        3,
        &[(id(1), 0, reveal(51))],
        &[(FOREIGN, 950)],
        &[],
    );
    conn.execute(
        "UPDATE transactions SET confirmed_at = '2025-01-03T00:00:00Z' WHERE id = 'tx3-cold'",
        [],
    )
    .unwrap();
    let report = run(&conn, None);
    assert_eq!(find(&report, &s)["outputs"][0]["spent_by"], id(3));
    assert!(report["addresses"]
        .as_array()
        .unwrap()
        .iter()
        .all(|x| x["script_pubkey"] != change));
    assert_eq!(report["coverage"]["transactions_replaced"], 1);
}

#[test]
fn a_key_an_unwatched_script_revealed_exposes_the_watched_ones() {
    let conn = book();
    let k = key(53);
    let pkh = format!("76a914{}88ac", hex(hash160::Hash::hash(&k).as_byte_array()));
    let wpkh = p2wpkh(&k);
    // The wallet watches only the P2WPKH form; a legacy coin of the same key,
    // which it does not watch, pays into it.
    let sig = format!("47{}21{}", "30".repeat(71), hex(&k));
    let raw = json!({"txid": id(2),
        "vin": [{"txid": id(1), "vout": 0, "scriptsig": sig,
                 "prevout": {"scriptpubkey": &pkh, "value": 3_000}}],
        "vout": [{"scriptpubkey": &wpkh, "value": 2_900}],
        "observer_owned_scripts": [&wpkh]});
    insert(&conn, "hot", 2, &raw.to_string());
    let report = run(&conn, None);
    let a = find(&report, &wpkh);
    assert_eq!(a["status"], "in_danger");
    assert_eq!(a["public_key"], hex(&k));
}
