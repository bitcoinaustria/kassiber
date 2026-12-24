//! Offline desktop playground. This development-only example builds a fresh
//! Signet book from public test keys and fictitious outpoints. No signing keys,
//! network, external database or pre-authorised proposals are involved.
use bdk_chain::{BlockId, ConfirmationBlockTime};
use bdk_wallet::{KeychainKind, Update, Wallet};
use bitcoin::{
    absolute, consensus, hashes::Hash, transaction, Amount, Network, OutPoint, Transaction, TxIn,
    TxOut, Txid,
};
use kassiber_setup::networks;
use kassiber_store::{
    rusqlite::{params, Connection},
    Book,
};
use kassiber_wallets::{
    bdk::{Branch, Prepared},
    draft::signers,
    observer_state,
    publication::{
        insert, inventory,
        wallet::{Sources, SystemSources},
    },
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

// The same two BIP48 public accounts as the synthetic observer tests.
const ALICE: &str = "[4ba43603/48'/1'/0'/2']tpubDDwf2gdFxFahr9RUtDQCuZmsx34CfdZ7RALAirwC2FGeLBzW1TDiEpqFeRdxLdZD7rfsbZHYwSaT6CLM3TAcYRw6xfRv4U6KCQt4Zuhvjkz";
const BRUNO: &str = "[8dfc9b34/48'/1'/0'/2']tpubDEXiq2SVhhqALktxfVFgj3C9M3T2G7xL11iezYg2LJAf245YkNyqp2K9TrvHABDCp2232k34UegU4aKEtUZNigit8EEqoLNe2JKMzMiLwYq";
const SOLO: &str = "[aa00bb11/84'/1'/0']tpubDCdXCCt6F9BvmsPk8R6rmZLiFz6jYKcgSNEGvmV7U44XTBe46A6kHMCrRg45ZoiQ3aPCFWczELYvhq66vp2GXRLZEXaTTJ4XcZiT21Uvy92";

fn py(v: &Value) -> kassiber_pyjson::Value {
    kassiber_pytext::loads(&v.to_string()).unwrap()
}

fn main() {
    assert_eq!(std::env::var("KASSIBER_NO_EGRESS").as_deref(), Ok("1"));
    let root = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .expect("missing new data directory"),
    );
    std::fs::create_dir(&root).expect("the Signet preview needs a new directory");
    let book = Book::create(&root, None).unwrap();
    seed(book.connection());
}

fn seed(conn: &Connection) {
    let tx = kassiber_store::write_transaction(conn).unwrap();
    let now: String = tx
        .query_row("SELECT strftime('%Y-%m-%dT%H:%M:%SZ','now')", [], |r| {
            r.get(0)
        })
        .unwrap();
    tx.execute(
        "INSERT INTO workspaces(id,label,created_at) VALUES('ws','Demo',?)",
        [&now],
    )
    .unwrap();
    tx.execute(
        "INSERT INTO profiles(id,workspace_id,label,fiat_currency,created_at)
        VALUES('p','ws','Signet · Offline Demo','EUR',?)",
        [&now],
    )
    .unwrap();
    tx.execute_batch(
        "INSERT INTO settings VALUES('context_workspace','ws'),('context_profile','p');",
    )
    .unwrap();
    let plan = networks::plan(&tx, "p", &py(&json!({"environment":"signet"}))).unwrap();
    networks::bind(&tx, "p", &plan, &kassiber_setup::SystemSources).unwrap();
    tx.execute(
        "INSERT INTO backends(name,kind,chain,network,url,created_at,updated_at)
        VALUES('demo','electrum','bitcoin','signet','ssl://electrum.invalid:50002',?1,?1)",
        [&now],
    )
    .unwrap();
    let spent = add_wallet(&tx, "treasury", "Firmenkasse", true, &now).unwrap();
    add_wallet(&tx, "expenses", "Betriebsausgaben", false, &now);
    for (pair, rate) in [("BTC-EUR", 82400), ("BTC-USD", 92500)] {
        tx.execute("INSERT INTO rates_cache(pair,timestamp,rate,rate_exact,source,fetched_at,granularity,method)
            SELECT ?1, occurred_at, price, CAST(price AS TEXT), 'manual', ?2, 'exact', 'manual'
            FROM (SELECT occurred_at, ?3 - (unixepoch(?2) - unixepoch(occurred_at)) / 86400 * 100 AS price
                  FROM transactions GROUP BY occurred_at)",params![pair,now,rate]).unwrap();
    }
    tx.commit().unwrap();

    // Bind the display names through the same revision check as the desktop.
    // The local signature history is earned by checking the real witness.
    let roster = signers::inspection(conn, &json!({"action":"list","wallet":"treasury"})).unwrap();
    signers::inspection(
        conn,
        &json!({"action":"rename","wallet":"treasury",
        "policy":roster["policy"],"revision":roster["revision"],
        "names":{"4ba43603":"Alice","8dfc9b34":"Bruno"}}),
    )
    .unwrap();
    let proof = signers::inspection(
        conn,
        &json!({"action":"verify","wallet":"treasury",
        "txid":spent.to_string(),"policy":roster["policy"]}),
    )
    .unwrap();
    assert_eq!(proof["events"][0]["names"].as_object().unwrap().len(), 2);
}

fn add_wallet(conn: &Connection, id: &str, label: &str, multi: bool, now: &str) -> Option<Txid> {
    let branch = |i| {
        if multi {
            format!("wsh(sortedmulti(2,{ALICE}/{i}/*,{BRUNO}/{i}/*))")
        } else {
            format!("wpkh({SOLO}/{i}/*)")
        }
    };
    let mut wallet = Wallet::create(branch(0), branch(1))
        .network(Network::Signet)
        .create_wallet_no_persist()
        .unwrap();
    let config = json!({"descriptor":branch(0),"change_descriptor":branch(1),
        "network":"signet","chain":"bitcoin","backend":"demo","last_synced_at":now,"gap_limit":40});
    conn.execute(
        "INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,created_at)
        VALUES(?1,'ws','p',?1,?2,'asset',?3)",
        params![id, label, now],
    )
    .unwrap();
    conn.execute("INSERT INTO wallets(id,workspace_id,profile_id,account_id,label,kind,config_json,created_at)
        VALUES(?1,'ws','p',?1,?2,'descriptor',?3,?4)",params![id,label,config.to_string(),now]).unwrap();
    let mut notes = BTreeMap::new();
    let mut update = Update::default();
    let mut tip = wallet.latest_checkpoint();
    let deposits = if multi {
        [
            (3, 200_000, 50_000),
            (4, 8_000_000, 4_000_000),
            (5, 540_000, 300_000),
        ]
    } else {
        [
            (6, 800_000, 200_000),
            (7, 45_000, 75_000),
            (8, 210_000, 320_000),
        ]
    };
    for (index, (byte, a, b)) in deposits.into_iter().enumerate() {
        let block_id = BlockId {
            height: 100 + index as u32,
            hash: bitcoin::BlockHash::from_byte_array([100 + index as u8; 32]),
        };
        tip = tip.push(block_id).unwrap();
        let funding = Transaction {
            version: transaction::Version::TWO,
            lock_time: absolute::LockTime::ZERO,
            input: vec![TxIn {
                previous_output: OutPoint::new(Txid::from_byte_array([byte; 32]), 1),
                ..Default::default()
            }],
            output: [a, b]
                .into_iter()
                .map(|value| TxOut {
                    value: Amount::from_sat(value),
                    script_pubkey: wallet
                        .reveal_next_address(KeychainKind::External)
                        .address
                        .script_pubkey(),
                })
                .collect(),
        };
        wallet.insert_txout(
            funding.input[0].previous_output,
            TxOut {
                value: Amount::from_sat(a + b + 450),
                script_pubkey: bitcoin::ScriptBuf::new_p2wpkh(
                    &bitcoin::WPubkeyHash::from_byte_array([byte; 20]),
                ),
            },
        );
        let txid = funding.compute_txid();
        let days = [71, 29, 3][index];
        let time: i64 = conn
            .query_row(
                "SELECT unixepoch(?1) - ?2 * 86400",
                params![now, days],
                |r| r.get(0),
            )
            .unwrap();
        update.tx_update.anchors.insert((
            ConfirmationBlockTime {
                block_id,
                confirmation_time: time.try_into().unwrap(),
            },
            txid,
        ));
        update.tx_update.txs.push(funding.into());
        notes.insert(
            txid.to_string(),
            ["Ersteinzahlung", "Monatsumsatz", "Rückzahlung"][index],
        );
    }
    update.chain = Some(tip);
    wallet.apply_update(update).unwrap();
    let spent = multi.then(|| {
        let txid = outgoing(conn, &mut wallet, now);
        notes.insert(txid.to_string(), "Atelier · Design");
        txid
    });
    let branches = [false, true].map(|internal| Branch {
        key: if internal { "change" } else { "receive" }.into(),
        index: u32::from(internal),
        label: if internal { "Change" } else { "Receive" }.into(),
        internal,
    });
    let projection = Prepared::from_fixture(wallet)
        .update(&branches, "signet", "demo", "1:demo", None, None)
        .unwrap();
    let oid = observer_state::instance_id(id, id, "descriptor:default");
    let facts = &projection["facts"];
    let checkpoint = json!({"observer_instances":{(&oid):facts["freshness_checkpoint"]}});
    conn.execute("INSERT INTO freshness_source_states(profile_id,source_key,source_type,source_label,last_success_at,updated_at,checkpoint_json)
        VALUES('p',?1,'onchain_wallet',?2,?3,?3,?4)",params![format!("onchain_wallet:{id}"), label,now,checkpoint.to_string()]).unwrap();
    conn.execute("INSERT INTO chain_observer_instances VALUES(?1,'ws','p',?2,?2,'descriptor:default','bdk','bitcoin','signet',1,1,?3,?4,?4)",
        params![oid,id,projection["state"].to_string(),now]).unwrap();
    let mut records = vec![];
    for mut row in facts["transaction_records"]
        .as_array()
        .unwrap()
        .iter()
        .cloned()
    {
        row["description"] = json!(notes.remove(row["txid"].as_str().unwrap()).unwrap());
        records.push(py(&row));
    }
    assert!(notes.is_empty());
    let mut ids = SystemSources::default();
    insert::insert_records(
        conn,
        &insert::Scope {
            workspace_id: "ws",
            profile_id: "p",
            profile_fiat_currency: "EUR",
            wallet_id: id,
            wallet_label: label,
        },
        &records,
        "demo",
        &mut || ids.id(),
        &mut || now.to_owned(),
    )
    .unwrap();
    let outputs = facts["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(py)
        .collect::<Vec<_>>();
    inventory::update(
        conn,
        &inventory::Source {
            workspace_id: "ws",
            profile_id: "p",
            wallet_id: id,
            wallet_config_json: &py(&config),
            backend_name: "demo",
            backend_kind: "electrum",
            chain: "bitcoin",
            network: "signet",
        },
        &outputs,
        now,
    )
    .unwrap();
    spent
}

// This public transaction spends only the two outputs of our fictitious
// first deposit. Its witness is used for both the history and fee-bump UI.
fn outgoing(conn: &Connection, wallet: &mut Wallet, now: &str) -> Txid {
    let tx: Transaction =
        consensus::encode::deserialize_hex(include_str!("pro_demo/expense.hex").trim()).unwrap();
    let id = tx.compute_txid();
    assert_eq!(
        tx.output[1].script_pubkey,
        wallet
            .reveal_next_address(KeychainKind::Internal)
            .address
            .script_pubkey()
    );
    assert_eq!(wallet.calculate_fee(&tx).unwrap().to_sat(), 553);
    let time: i64 = conn
        .query_row("SELECT unixepoch(?1)", [now], |r| r.get(0))
        .unwrap();
    wallet.apply_unconfirmed_txs([(tx, time.try_into().unwrap())]);
    id
}

#[test]
fn sample_supports_payments_and_both_fee_actions_without_a_sync() {
    use kassiber_wallets::draft::prepare;
    let conn = Connection::open_in_memory().unwrap();
    let schema: Value =
        serde_json::from_str(include_str!("../../store/fixtures/creation.json")).unwrap();
    for sql in schema["statements"].as_array().unwrap() {
        conn.execute_batch(sql.as_str().unwrap()).unwrap();
    }
    seed(&conn);
    let unchanged = conn.total_changes();
    for wallet in ["treasury", "expenses"] {
        let coin:String=conn.query_row("SELECT outpoint FROM wallet_utxos WHERE wallet_id=? AND confirmation_status='confirmed' ORDER BY amount DESC LIMIT 1",
            [wallet], |r|r.get(0)).unwrap();
        let mut args = json!({"wallet":wallet,"outpoint":coin,"sat_vb":"2","amount_sat":"100000",
            "recipient":"tb1qru0378clru0378clru0378clru0378clnfp0rf"});
        let review = prepare(&conn, &args).unwrap();
        assert_eq!(review["amount_sat"], 100000);
        args["review_id"] = review["review_id"].clone();
        let export = prepare(&conn, &args).unwrap();
        let bytes: Vec<u8> = serde_json::from_value(export["psbt"].clone()).unwrap();
        let psbt = bitcoin::Psbt::deserialize(&bytes).unwrap();
        assert!(psbt.inputs.iter().all(|i| i.partial_sigs.is_empty()));
        assert_eq!(psbt.fee().unwrap().to_sat(), review["fee_sat"]);
    }
    let (row, txid): (String, String) = conn
        .query_row(
            "SELECT id,external_id FROM transactions WHERE confirmed_at IS NULL",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    let options = prepare(&conn, &json!({"fee_bump":{"row":row,"txid":txid}})).unwrap();
    assert!(options["rbf"].is_object());
    assert_eq!(options["outputs"][0]["vout"], 1);
    for method in ["rbf", "cpfp"] {
        let mut args = json!({"fee_bump":{"row":row,"txid":txid,"method":method},"wallet":"treasury","sat_vb":"5"});
        if method == "cpfp" {
            args["fee_bump"]["vout"] = json!(1);
        }
        let review = prepare(&conn, &args).unwrap();
        assert_eq!(review["acceleration"]["parent_fee_sat"], 553);
    }
    assert_eq!(unchanged, conn.total_changes());
}
