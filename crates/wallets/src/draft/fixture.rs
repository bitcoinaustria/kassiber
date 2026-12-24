use super::*;
use bdk_chain::{BlockId, ConfirmationBlockTime};
use bdk_wallet::Update;
use bitcoin::{absolute, hashes::Hash, transaction, Network, Transaction, TxIn, TxOut, Txid};

pub(super) const A: &str = "tpubD6NzVbkrYhZ4YNMyR58196b7FMyx5eXHTt7rzpoicpbcr3t1iwGbvm2HNfVHDbmGx9XNVHv7NxJoqago4HyeuuQAeen37uT6K3juYEJzjF6";
pub(super) const B: &str = "tpubDCdXCCt6F9BvmsPk8R6rmZLiFz6jYKcgSNEGvmV7U44XTBe46A6kHMCrRg45ZoiQ3aPCFWczELYvhq66vp2GXRLZEXaTTJ4XcZiT21Uvy92";
const C: &str = "tpubDCeNbbPT93BKAKCc1Zq4DrPxx8HQBT6LELe6byhsDELifQjgmwsgtm1SYBRjiw8QD5SDLu4D9rgU2Jzqxp3FQSiSxESGTx8U4Et4US15AbV";

/// Populate an empty test book with a synthetic Signet observation.
pub fn seed(conn: &Connection, multi: bool, binding: Option<&str>) -> Value {
    let descriptor = |i| {
        if multi {
            format!("wsh(sortedmulti(2,{A}/{i}/*,{B}/{i}/*,{C}/{i}/*))")
        } else {
            format!("wpkh({A}/{i}/*)")
        }
    };
    populate(conn, binding, descriptor(0), descriptor(1))
}
/// Exercise large PSBT request and reply frames in the paired daemon test.
#[cfg(feature = "pro")]
pub fn seed_batch(conn: &Connection) -> Value {
    use bitcoin::{ScriptBuf, WPubkeyHash};
    let descriptor = |i| format!("wsh(sortedmulti(2,{A}/{i}/*,{B}/{i}/*))");
    let seed = populate_with_amount(
        conn,
        Some("signet"),
        descriptor(0),
        descriptor(1),
        20_000_000,
    );
    let rows=(0..3000u32).map(|i|{
        let mut a=[3u8;20];
        a[..4].copy_from_slice(&i.to_le_bytes());
        let script=ScriptBuf::new_p2wpkh(&WPubkeyHash::from_byte_array(a));
        json!({"recipient":Address::from_script(&script,Network::Signet).unwrap().to_string(),"amount_sat":(2000+i).to_string()})
    }).collect::<Vec<_>>();
    json!({"wallet":"w","outpoint":seed["outpoint"],"sat_vb":"2","batch_fee_limit_sat":"200000","recipients":rows})
}
pub(super) fn populate(
    conn: &Connection,
    binding: Option<&str>,
    receive: String,
    change: String,
) -> Value {
    populate_with_amount(conn, binding, receive, change, 200_000)
}

pub(super) fn populate_with_amount(
    conn: &Connection,
    binding: Option<&str>,
    receive: String,
    change: String,
    sats: u64,
) -> Value {
    let descriptor = |i| {
        if i == 0 {
            receive.clone()
        } else {
            change.clone()
        }
    };
    let mut wallet = Wallet::create(descriptor(0), descriptor(1))
        .network(Network::Signet)
        .create_wallet_no_persist()
        .unwrap();
    let script = wallet
        .reveal_next_address(KeychainKind::External)
        .address
        .script_pubkey();
    let recipient = wallet.peek_address(KeychainKind::External, 3).address;
    let mut funding = Transaction {
        version: transaction::Version::TWO,
        lock_time: absolute::LockTime::ZERO,
        input: vec![TxIn {
            previous_output: OutPoint::new(Txid::from_byte_array([3; 32]), 1),
            ..Default::default()
        }],
        output: vec![TxOut {
            value: Amount::from_sat(sats),
            script_pubkey: script.clone(),
        }],
    };
    let second = wallet
        .reveal_next_address(KeychainKind::External)
        .address
        .script_pubkey();
    funding.output.push(TxOut {
        value: Amount::from_sat(50_000),
        script_pubkey: second.clone(),
    });
    let txid = funding.compute_txid();
    let block_id = BlockId {
        height: 100,
        hash: bitcoin::blockdata::constants::genesis_block(Network::Signet).block_hash(),
    };
    let mut update = Update {
        chain: Some(wallet.latest_checkpoint().push(block_id).unwrap()),
        ..Default::default()
    };
    update.tx_update.txs.push(funding.into());
    update.tx_update.anchors.insert((
        ConfirmationBlockTime {
            block_id,
            confirmation_time: 100,
        },
        txid,
    ));
    wallet.apply_update(update).unwrap();
    let state = json!({"schema_version":1,"bdk_changeset":bdk_state::encode(&wallet.take_staged().unwrap())});
    let config = json!({"descriptor":descriptor(0),"change_descriptor":descriptor(1),"network":"signet","chain":"bitcoin","backend":"testserver"});
    conn.execute_batch("INSERT INTO workspaces(id,label,created_at) VALUES('ws','Workspace','2026');
        INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p','ws','Book','2026');
        INSERT INTO settings VALUES('context_workspace','ws'),('context_profile','p');
        INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,created_at) VALUES('a','ws','p','treasury','Treasury','asset','2026');
        INSERT INTO freshness_source_states(profile_id,source_key,source_type,source_label,last_success_at,updated_at)
        VALUES('p','onchain_wallet:w','onchain_wallet','Test','2026','2026');").unwrap();
    let observer = observer_state::instance_id("w", "w", "descriptor:default");
    let checkpoint = json!({"observer_instances":{(observer):{
        "observer":"bdk","tip_height":100,"tip_hash":block_id.hash.to_string()
    }}});
    conn.execute(
        "UPDATE freshness_source_states SET checkpoint_json=?",
        [checkpoint.to_string()],
    )
    .unwrap();
    if let Some(network_id) = binding {
        conn.execute("INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,acknowledgements_json,inventory_digest,created_at) VALUES('p','network',?,'{}','{}','test','2026')",[network_id]).unwrap();
    }
    conn.execute(
        "INSERT INTO wallets VALUES('w','ws','p','a','Demo','descriptor',?,'2026')",
        [config.to_string()],
    )
    .unwrap();
    conn.execute("INSERT INTO chain_observer_instances VALUES(?,'ws','p','w','w','descriptor:default','bdk','bitcoin','signet',1,1,?,'2026','2026')",
        params![observer_state::instance_id("w","w","descriptor:default"),state.to_string()]).unwrap();
    conn.execute("INSERT INTO wallet_utxo_refreshes(wallet_id,workspace_id,profile_id,backend_name,backend_kind,chain,network,observed_count,active_count,last_seen_at)
        VALUES('w','ws','p','testserver','electrum','bitcoin','signet',2,2,'2026')", []).unwrap();
    conn.execute("INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,backend_name,backend_kind,chain,network,asset,amount,txid,vout,outpoint,confirmation_status,block_height,script_pubkey,first_seen_at,last_seen_at)
        VALUES('u','ws','p','w','testserver','electrum','bitcoin','signet','BTC',?,?,0,?,'confirmed',100,?,'2026','2026')",
        params![i64::try_from(sats*1000).unwrap(),txid.to_string(),format!("{txid}:0"),script.to_hex_string()]).unwrap();
    conn.execute("INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,backend_name,backend_kind,chain,network,asset,amount,txid,vout,outpoint,confirmation_status,block_height,script_pubkey,first_seen_at,last_seen_at)
        VALUES('u2','ws','p','w','testserver','electrum','bitcoin','signet','BTC',50000000,?,1,?,'confirmed',100,?,'2026','2026')",
        params![txid.to_string(),format!("{txid}:1"),second.to_hex_string()]).unwrap();
    json!({"wallet":"w","outpoint":format!("{txid}:0"),"recipient":recipient.to_string(),"amount_sat":"100000","sat_vb":"2"})
}
