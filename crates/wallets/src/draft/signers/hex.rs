//! An explicit read of a single observed transaction. Never synthesize
//! unlocking data from the graph, a draft, or a signer receipt.
use super::*;
use bitcoin::{consensus::encode, Transaction, Txid};
use kassiber_chain::{genesis, Backend, ElectrumClient};
use kassiber_net::{Consent, Gate};
use kassiber_setup::backends::Config;
use std::time::{Duration, Instant};

enum Source<'a> {
    Local(Transaction),
    Electrum(Value, &'a Gate),
}

/// Only the paired desktop's explicit expansion can carry a lookup grant.
/// A plain inspection remains local even when a backend is configured.
pub fn inspect(conn: &Connection, args: &Value, grant: Option<(&Config, &Gate)>) -> Result<Value> {
    let lookup = args.get("lookup");
    if args["action"] != "transaction_hex"
        || lookup.is_some_and(|v| v != "wallet_electrum")
        || args.as_object().ok_or_else(invalid)?.len() != 3 + usize::from(lookup.is_some())
    {
        return Err(invalid());
    }
    let row = args["row"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(invalid)?;
    let id = args["txid"]
        .as_str()
        .and_then(|s| s.parse::<Txid>().ok())
        .ok_or_else(invalid)?;
    let observation = kassiber_setup::networks::read_snapshot(conn, || {
        let context = kassiber_setup::context::snapshot(conn)?;
        let profile = py_str(get(&context, "profile_id").ok_or_else(stale)?);
        let workspace = py_str(get(&context, "workspace_id").ok_or_else(stale)?);
        let record = conn.query_row(
            "SELECT t.wallet_id,w.kind,w.config_json,t.raw_json FROM transactions t
             JOIN wallets w ON w.id=t.wallet_id AND w.profile_id=t.profile_id AND w.workspace_id=t.workspace_id
             WHERE t.id=?1 AND t.profile_id=?2 AND t.workspace_id=?3 AND t.asset='BTC'
               AND t.external_id_kind='txid' AND lower(t.external_id)=?4",
            params![row,profile,workspace,id.to_string()],
            |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?, r.get::<_,String>(2)?, r.get::<_,Option<String>>(3)?)),
        ).optional().map_err(database_error)?;
        let Some((wallet, kind, config_json, raw)) = record else {
            return Ok(None);
        };
        let config: Value = serde_json::from_str(&config_json).map_err(|_| stale())?;
        let raw: Value =
            serde_json::from_str(raw.as_deref().unwrap_or("{}")).map_err(|_| stale())?;
        network::guard_import(conn, &profile, &kind, &config, &raw, "BTC")?;
        let (chain, chain_network) = kassiber_custody::evidence::scope(&json!({
            "wallet_kind":kind, "asset":"BTC", "config_json":config,
            "raw_json":{"chain":raw["chain"],"network":raw["network"]}
        }))
        .map_err(|_| stale())?;
        if chain != "bitcoin" || bitcoin::Network::from_core_arg(&chain_network).is_err() {
            return Ok(None);
        }
        let mut tx = stored(&raw, id)?;
        if tx.is_none() && kind == "descriptor" {
            tx = historical_tx(
                conn,
                &workspace,
                &profile,
                &wallet,
                &config_json,
                &chain_network,
                id,
            )?;
        }
        let source = if let Some(tx) = tx {
            Source::Local(tx)
        } else if let Some((backends, gate)) = grant.filter(|_| lookup.is_some()) {
            let Some(backend) =
                own_server(conn, backends, &kind, &config_json, &config, &chain_network)
            else {
                return Ok(None);
            };
            Source::Electrum(backend, gate)
        } else {
            return Ok(None);
        };
        Ok(Some((source, chain_network, raw)))
    })?;
    let Some((source, chain_network, raw)) = observation else {
        return Ok(json!({"supported":false}));
    };
    // Drop the database snapshot before connecting. The server sees only
    // this transaction ID, and only after identifying the correct chain.
    let (tx, remote) = match source {
        Source::Local(tx) => (tx, false),
        Source::Electrum(backend, gate) => {
            let Ok(hex) = fetch(&backend, gate, &chain_network, id) else {
                return Ok(json!({"supported":false, "reason":"electrum_failed"}));
            };
            (decode(&hex)?, true)
        }
    };
    if tx.input.is_empty()
        || tx.output.is_empty()
        || tx.compute_txid() != id
        || tx.weight() > bitcoin::Weight::MAX_BLOCK
    {
        return Err(stale());
    }
    let witness = tx.compute_wtxid().to_string();
    for wtxid in [&raw["wtxid"], &raw["tx"]["wtxid"]] {
        if !wtxid.is_null()
            && !wtxid
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(&witness))
        {
            return Err(stale());
        }
    }
    let mut data = json!({"supported":true,"row":row,"network":chain_network,"txid":id.to_string(),
            "wtxid":witness,"transaction_hex":encode::serialize_hex(&tx)});
    if remote {
        data["source"] = json!("wallet_electrum");
    }
    Ok(data)
}

// A historical transaction is identified by its bytes. Reading it does not
// require a current sync checkpoint and must never supply a wallet for spending.
fn historical_tx(
    conn: &Connection,
    workspace: &str,
    profile: &str,
    wallet: &str,
    config_json: &str,
    chain_network: &str,
    id: Txid,
) -> Result<Option<Transaction>> {
    let observer = observer_state::instance_id(wallet, wallet, "descriptor:default");
    let state: Option<String> = conn
        .query_row(
            "SELECT state_json FROM chain_observer_instances
         WHERE id=?1 AND workspace_id=?2 AND profile_id=?3
           AND source_wallet_id=?4 AND logical_wallet_id=?4 AND source_key='descriptor:default'
           AND observer_kind='bdk' AND state_version=1 AND chain='bitcoin' AND network=?5",
            params![observer, workspace, profile, wallet, chain_network],
            |r| r.get(0),
        )
        .optional()
        .map_err(database_error)?;
    let Some(state) = state else { return Ok(None) };
    let instance = network::binding(conn, profile)?.and_then(|(_, instance)| instance);
    let loaded = checked_config(
        conn,
        profile,
        config_json,
        chain_network,
        instance.as_deref(),
    )
    .and_then(|config| restore(&state, chain_network, &config));
    match loaded {
        Ok(w) => Ok(w.tx_graph().get_tx(id).map(|tx| (*tx).clone())),
        Err(e) if e.code == "draft_unsupported" => Ok(None),
        Err(e) => Err(e),
    }
}

fn own_server(
    conn: &Connection,
    backends: &Config,
    kind: &str,
    config_json: &str,
    config: &Value,
    chain_network: &str,
) -> Option<Value> {
    if !matches!(kind, "address" | "descriptor" | "xpub")
        || [
            "sync_source",
            "deprecated",
            "source_file",
            "btcpay_provenance",
        ]
        .iter()
        .any(|key| config.get(*key).is_some_and(descriptors::truthy))
    {
        return None;
    }
    let name = crate::freshness::sources::onchain_backend_selection(kind, config_json)?;
    let backend = crate::sync::resolve_backend(conn, backends, &name).ok()?;
    if backend["kind"] != "electrum"
        || backend["infrastructure_owner"] != "self"
        || backend["chain"].as_str().unwrap_or("bitcoin") != "bitcoin"
        || kassiber_custody::evidence::network("bitcoin", &backend["network"]).ok()?
            != chain_network
    {
        return None;
    }
    Some(backend)
}

fn fetch(backend: &Value, gate: &Gate, chain_network: &str, id: Txid) -> Result<Value> {
    let expected = genesis::hash("bitcoin", chain_network).ok_or_else(stale)?;
    let deadline = Instant::now() + Duration::from_secs(6);
    let backend = Backend::new(backend, true)?;
    let consent = Consent::narrowly_scoped(backend.request());
    let mut client = ElectrumClient::connect(backend, gate, Some(consent), deadline)?;
    let header = client.call("blockchain.block.header", Some(&json!([0])), deadline)?;
    if header
        .as_str()
        .and_then(genesis::bitcoin_header_hash)
        .as_deref()
        != Some(expected)
    {
        return Err(stale());
    }
    client.call(
        "blockchain.transaction.get",
        Some(&json!([id.to_string()])),
        deadline,
    )
}

fn decode(value: &Value) -> Result<Transaction> {
    let hex = value
        .as_str()
        .filter(|s| s.len() <= 2 * bitcoin::Weight::MAX_BLOCK.to_wu() as usize)
        .ok_or_else(stale)?;
    encode::deserialize_hex(hex).map_err(|_| stale())
}

fn stored(raw: &Value, id: Txid) -> Result<Option<Transaction>> {
    let mut found = None;
    for value in [
        &raw["raw_hex"],
        &raw["hex"],
        &raw["tx"]["raw_hex"],
        &raw["tx"]["hex"],
    ] {
        if value.is_null() {
            continue;
        }
        let tx = decode(value)?;
        // Equal txids alone do not rule out conflicting witnesses.
        if tx.compute_txid() != id || found.as_ref().is_some_and(|prior| prior != &tx) {
            return Err(stale());
        }
        found = Some(tx);
    }
    Ok(found)
}

#[test]
fn historical_hex_does_not_require_spendable_wallet_state() {
    use crate::draft::{fixture, observed_tests::empty};
    let conn = empty();
    let seed = fixture::seed(&conn, false, Some("signet"));
    let txid = seed["outpoint"]
        .as_str()
        .unwrap()
        .split_once(':')
        .unwrap()
        .0;
    conn.execute("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,occurred_at,
        direction,asset,amount,fee,created_at) VALUES('deposit','ws','p','w',?1,'txid','incoming','2026','inbound','BTC',1000000,0,'2026')",
        [txid]).unwrap();
    let request = json!({"action":"transaction_hex","row":"deposit","txid":txid});
    let read = || inspection(&conn, &request).unwrap();
    let original = read();
    assert!(original["transaction_hex"].is_string());
    #[cfg(feature = "pro")]
    assert!(crate::draft::prepare(&conn, &seed).is_ok());
    for sql in [
        "UPDATE freshness_source_states SET paused=1",
        "UPDATE freshness_source_states SET paused=0,status='stale',blocking_reports=1",
        "DELETE FROM freshness_source_states",
    ] {
        conn.execute(sql, []).unwrap();
        let before = conn.total_changes();
        assert_eq!(read(), original, "{sql}");
        assert_eq!(conn.total_changes(), before);
        assert!(setup::synced(&conn, "p", "w", "signet", None).is_err());
        #[cfg(feature = "pro")]
        assert!(crate::draft::prepare(&conn, &seed).is_err());
    }
    conn.execute("UPDATE chain_observer_instances SET network='main'", [])
        .unwrap();
    assert_eq!(read(), json!({"supported":false}));
}

#[test]
fn stored_hex_is_bound_to_the_row_and_rejects_conflicting_witnesses() {
    use crate::draft::{fixture, observed_tests::empty};
    let conn = empty();
    fixture::seed(&conn, false, Some("signet"));
    let mut tx = Transaction {
        version: bitcoin::transaction::Version::TWO,
        lock_time: bitcoin::absolute::LockTime::ZERO,
        input: vec![bitcoin::TxIn::default()],
        output: vec![bitcoin::TxOut {
            value: bitcoin::Amount::from_sat(1000),
            script_pubkey: bitcoin::ScriptBuf::new(),
        }],
    };
    tx.input[0].witness.push([7u8; 32]);
    let txid = tx.compute_txid().to_string();
    let hex = encode::serialize_hex(&tx);
    let request = json!({"row":"row","action":"transaction_hex","txid":txid});
    conn.execute("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,occurred_at,
        direction,asset,amount,fee,created_at) VALUES('row','ws','p','w',?1,'txid','receipt','2026','inbound','BTC',1000000,0,'2026')",
        [&txid]).unwrap();
    let read = |raw: Value| {
        conn.execute(
            "UPDATE transactions SET raw_json=?1 WHERE id='row'",
            [raw.to_string()],
        )
        .unwrap();
        let before = conn.total_changes();
        let result = inspection(&conn, &request);
        assert_eq!(conn.total_changes(), before);
        result
    };
    assert_eq!(
        read(json!({"tx":{"raw_hex":hex}})).unwrap()["transaction_hex"],
        hex
    );
    assert_eq!(
        read(json!({"vin":[],"vout":[]})).unwrap(),
        json!({"supported":false})
    );
    assert!(read(json!({"hex":"ff"})).is_err());
    assert!(read(json!({"raw_hex":hex,"network":"main"})).is_err());
    assert!(read(json!({"raw_hex":hex,"wtxid":txid})).is_err());
    tx.input[0].witness.clear();
    assert!(read(json!({"raw_hex":hex,"tx":{"hex":encode::serialize_hex(&tx)}})).is_err());
    tx.output[0].value = bitcoin::Amount::from_sat(999);
    assert!(read(json!({"hex":encode::serialize_hex(&tx)})).is_err());
}
