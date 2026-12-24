//! The raw bytes of one observed Bitcoin transaction, with the meaning of
//! each byte range in wire order.
//!
//! The bytes come from the row's own stored observation or from the wallet's
//! stored BDK history. They are never rebuilt from the graph. When both are
//! missing, the desktop can ask the wallet's own Electrum server by
//! transaction ID; the caller supplies that permission.
use crate::{bdk_state, database_error, descriptors, network};
use bitcoin::{consensus::encode, Address, Network, Transaction, Txid, VarInt};
use kassiber_chain::{genesis, Backend, ElectrumClient};
use kassiber_envelope::{get, py_str, AppError};
use kassiber_net::{Consent, Gate};
use kassiber_setup::backends::Config;
use kassiber_store::rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, AppError>;

pub const KIND: &str = "ui.transactions.raw";
/// The only accepted `lookup`: the wallet's own Electrum server.
pub const LOOKUP: &str = "wallet_electrum";
/// A block-sized transaction can hold millions of tiny witness items. Past
/// this many, an input's stack stays one range. The bytes remain complete.
const WITNESS_ITEMS: usize = 20_000;

fn invalid() -> AppError {
    AppError::new("validation", "Invalid raw transaction request")
}

fn inconsistent() -> AppError {
    AppError::new(
        "transaction_bytes_inconsistent",
        "The stored transaction bytes do not match this transaction",
    )
}

struct Observed {
    txid: Txid,
    network: String,
    raw: Value,
    source: Source,
}

enum Source {
    Local(Box<Transaction>),
    Electrum(Value),
    Missing,
}

/// One row of the active book. `grant` holds the backends and gate of an
/// explicitly requested lookup that the user's settings allow; without it
/// the read stays local.
pub fn read(conn: &Connection, args: &Value, grant: Option<(&Config, &Gate)>) -> Result<Value> {
    let fields = args.as_object().ok_or_else(invalid)?;
    let lookup = fields.get("lookup");
    if fields.keys().any(|k| k != "row" && k != "lookup") || lookup.is_some_and(|v| v != LOOKUP) {
        return Err(invalid());
    }
    let row = args["row"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(invalid)?;
    let backends = grant.filter(|_| lookup.is_some());
    let Some(observed) = kassiber_setup::networks::read_snapshot(conn, || {
        observe(conn, row, backends.map(|(config, _)| config))
    })?
    else {
        return Ok(json!({"supported": false}));
    };
    // The database snapshot is closed before any connection.
    let (tx, remote) = match observed.source {
        Source::Local(tx) => (*tx, false),
        Source::Missing => return Ok(json!({"supported": false})),
        Source::Electrum(backend) => {
            let Some((_, gate)) = backends else {
                return Ok(json!({"supported": false}));
            };
            match fetch(&backend, gate, &observed.network, observed.txid) {
                Ok(hex) => (decode(&hex)?, true),
                Err(_) => return Ok(json!({"supported": false, "reason": "electrum_failed"})),
            }
        }
    };
    if tx.input.is_empty()
        || tx.output.is_empty()
        || tx.compute_txid() != observed.txid
        || tx.weight() > bitcoin::Weight::MAX_BLOCK
    {
        return Err(inconsistent());
    }
    let wtxid = tx.compute_wtxid().to_string();
    for known in [&observed.raw["wtxid"], &observed.raw["tx"]["wtxid"]] {
        if !known.is_null()
            && !known
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(&wtxid))
        {
            return Err(inconsistent());
        }
    }
    Ok(json!({
        "supported": true,
        "row": row,
        "txid": observed.txid.to_string(),
        "wtxid": wtxid,
        "hex": encode::serialize_hex(&tx),
        "fields": annotate(&tx, Network::from_core_arg(&observed.network).ok()),
        "source": if remote { LOOKUP } else { "local" },
    }))
}

fn observe(conn: &Connection, row: &str, backends: Option<&Config>) -> Result<Option<Observed>> {
    let context = kassiber_setup::context::snapshot(conn)?;
    let profile = py_str(get(&context, "profile_id").ok_or_else(invalid)?);
    let workspace = py_str(get(&context, "workspace_id").ok_or_else(invalid)?);
    let record = conn
        .query_row(
            "SELECT t.wallet_id,w.kind,w.config_json,t.raw_json,t.external_id FROM transactions t
             JOIN wallets w ON w.id=t.wallet_id AND w.profile_id=t.profile_id
                 AND w.workspace_id=t.workspace_id
             WHERE t.id=?1 AND t.profile_id=?2 AND t.workspace_id=?3 AND t.asset='BTC'
               AND t.external_id_kind='txid'",
            params![row, profile, workspace],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                ))
            },
        )
        .optional()
        .map_err(database_error)?;
    let Some((wallet, kind, config_json, raw, external_id)) = record else {
        return Ok(None);
    };
    let Ok(txid) = external_id.parse::<Txid>() else {
        return Ok(None);
    };
    let config: Value = serde_json::from_str(&config_json).map_err(|_| inconsistent())?;
    let raw: Value =
        serde_json::from_str(raw.as_deref().unwrap_or("{}")).map_err(|_| inconsistent())?;
    network::guard_import(conn, &profile, &kind, &config, &raw, "BTC")?;
    let (chain, network) = kassiber_custody::evidence::scope(&json!({
        "wallet_kind": kind, "asset": "BTC", "config_json": config,
        "raw_json": {"chain": raw["chain"], "network": raw["network"]}
    }))
    .map_err(|_| inconsistent())?;
    if chain != "bitcoin" {
        return Ok(None);
    }
    let mut found = stored(&raw, txid)?;
    if let Some(tx) = historical(conn, [&workspace, &profile, &wallet, &network], txid)? {
        agree(&mut found, tx, txid)?;
    }
    let source = match (found, backends) {
        (Some(tx), _) => Source::Local(Box::new(tx)),
        (None, Some(backends)) => own_server(
            conn,
            backends,
            &wallet,
            &kind,
            &config_json,
            &config,
            &network,
        )
        .map_or(Source::Missing, Source::Electrum),
        (None, None) => Source::Missing,
    };
    Ok(Some(Observed {
        txid,
        network,
        raw,
        source,
    }))
}

fn decode(value: &Value) -> Result<Transaction> {
    let hex = value
        .as_str()
        .filter(|s| s.len() <= 2 * bitcoin::Weight::MAX_BLOCK.to_wu() as usize)
        .ok_or_else(inconsistent)?;
    encode::deserialize_hex(hex).map_err(|_| inconsistent())
}

/// Equal transaction IDs do not rule out different witnesses, so two stored
/// copies must agree in full.
fn agree(found: &mut Option<Transaction>, tx: Transaction, txid: Txid) -> Result<()> {
    if tx.compute_txid() != txid || found.as_ref().is_some_and(|prior| *prior != tx) {
        return Err(inconsistent());
    }
    *found = Some(tx);
    Ok(())
}

fn stored(raw: &Value, txid: Txid) -> Result<Option<Transaction>> {
    let mut found = None;
    for value in [
        &raw["raw_hex"],
        &raw["hex"],
        &raw["tx"]["raw_hex"],
        &raw["tx"]["hex"],
    ] {
        if !value.is_null() {
            agree(&mut found, decode(value)?, txid)?;
        }
    }
    Ok(found)
}

/// The bytes identify a past transaction, so a paused or stale wallet can
/// still show it. This never supplies a wallet or a spendable output.
pub(crate) fn historical(
    conn: &Connection,
    [workspace, profile, wallet, network]: [&String; 4],
    txid: Txid,
) -> Result<Option<Transaction>> {
    let mut states = conn
        .prepare_cached(
            "SELECT state_json FROM chain_observer_instances
             WHERE workspace_id=?1 AND profile_id=?2 AND logical_wallet_id=?3
               AND observer_kind='bdk' AND state_version=1 AND chain='bitcoin' AND network=?4",
        )
        .map_err(database_error)?;
    let states = states
        .query_map(params![workspace, profile, wallet, network], |r| {
            r.get::<_, String>(0)
        })
        .and_then(Iterator::collect::<std::result::Result<Vec<_>, _>>)
        .map_err(database_error)?;
    let mut found = None;
    for state in states {
        let state: Value = serde_json::from_str(&state).map_err(|_| inconsistent())?;
        if state["schema_version"] != 1 {
            continue;
        }
        let changes = bdk_state::decode(&state["bdk_changeset"]).map_err(|_| inconsistent())?;
        if let Some(tx) = changes
            .tx_graph
            .txs
            .iter()
            .find(|tx| tx.compute_txid() == txid)
        {
            agree(&mut found, (**tx).clone(), txid)?;
        }
    }
    Ok(found)
}

/// The Electrum server this wallet last synced from, if it is still the
/// wallet's configured one and the user marked it as their own. A default
/// changed since that sync has never seen this wallet and is not asked.
fn own_server(
    conn: &Connection,
    backends: &Config,
    wallet: &str,
    kind: &str,
    config_json: &str,
    config: &Value,
    network: &str,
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
        || kassiber_custody::evidence::network("bitcoin", &backend["network"]).ok()? != network
    {
        return None;
    }
    let synced: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM wallet_utxo_refreshes WHERE wallet_id=?1
               AND backend_name=?2 AND backend_kind='electrum' AND chain='bitcoin')",
            params![wallet, backend["name"].as_str()?],
            |r| r.get(0),
        )
        .ok()?;
    synced.then_some(backend)
}

/// The server learns the transaction ID only after its genesis block shows
/// it serves the right network.
fn fetch(backend: &Value, gate: &Gate, network: &str, txid: Txid) -> Result<Value> {
    let expected = genesis::hash("bitcoin", network).ok_or_else(inconsistent)?;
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
        return Err(inconsistent());
    }
    client.call(
        "blockchain.transaction.get",
        Some(&json!([txid.to_string()])),
        deadline,
    )
}

/// The byte ranges in wire order, without gaps. `at` counts bytes of the
/// whole transaction from zero.
struct Fields {
    rows: Vec<Value>,
    at: usize,
}

impl Fields {
    fn add(&mut self, part: Option<(&str, usize)>, len: usize, kind: &str, value: Value) {
        if len == 0 {
            return;
        }
        let mut row = json!({"at": self.at, "len": len, "kind": kind, "value": value});
        if let Some((part, index)) = part {
            row["part"] = json!(part);
            row["index"] = json!(index);
        }
        self.rows.push(row);
        self.at += len;
    }

    /// The witness stack position of the range added last.
    fn item(&mut self, item: usize) {
        if let Some(row) = self.rows.last_mut() {
            row["item"] = json!(item);
        }
    }
}

/// Recognizes standard encodings only. A witness can hold arbitrary data,
/// including Taproot script paths.
fn witness_kind(data: &[u8], count: usize, item: usize) -> (&'static str, Option<String>) {
    if count == 1 {
        if let Ok(sig) = bitcoin::taproot::Signature::from_slice(data) {
            let flag = (data.len() == 65).then(|| sig.sighash_type.to_string());
            return ("schnorr_signature", flag);
        }
    }
    if count == 2 && item == 1 && bitcoin::PublicKey::from_slice(data).is_ok() {
        ("public_key", None)
    } else if count > 2 && item + 1 == count && bitcoin::Script::from_bytes(data).is_multisig() {
        ("witness_script", None)
    } else if let Ok(sig) = bitcoin::ecdsa::Signature::from_slice(data) {
        ("ecdsa_signature", Some(sig.sighash_type.to_string()))
    } else {
        ("witness_data", None)
    }
}

fn annotate(tx: &Transaction, network: Option<Network>) -> Vec<Value> {
    let compact = |n: usize| VarInt(n as u64).size();
    let mut out = Fields {
        rows: Vec::new(),
        at: 0,
    };
    out.add(None, 4, "version", json!(tx.version.0));
    let segwit = tx.input.iter().any(|input| !input.witness.is_empty());
    if segwit {
        out.add(None, 1, "marker", Value::Null);
        out.add(None, 1, "flag", Value::Null);
    }
    let count = tx.input.len();
    out.add(None, compact(count), "input_count", json!(count));
    for (i, input) in tx.input.iter().enumerate() {
        let part = Some(("input", i));
        let previous = input.previous_output;
        out.add(part, 32, "previous_txid", json!(previous.txid.to_string()));
        out.add(part, 4, "previous_index", json!(previous.vout));
        let n = input.script_sig.len();
        out.add(part, compact(n), "script_sig_length", json!(n));
        out.add(part, n, "script_sig", Value::Null);
        let kind = if input.sequence.is_rbf() {
            "sequence_rbf"
        } else {
            "sequence"
        };
        out.add(part, 4, kind, json!(input.sequence.to_consensus_u32()));
    }
    let count = tx.output.len();
    out.add(None, compact(count), "output_count", json!(count));
    for (i, output) in tx.output.iter().enumerate() {
        let part = Some(("output", i));
        out.add(part, 8, "amount_sat", json!(output.value.to_sat()));
        let script = &output.script_pubkey;
        let n = script.len();
        out.add(part, compact(n), "script_length", json!(n));
        let address = network.and_then(|network| Address::from_script(script, network).ok());
        out.add(
            part,
            n,
            "script",
            json!(address.map(|a| match a.address_type() {
                Some(kind) => format!("{} · {a}", kind.to_string().to_uppercase()),
                None => a.to_string(),
            })),
        );
    }
    // Once any input has a witness, every input carries a count, even zero.
    if segwit {
        let mut budget = WITNESS_ITEMS;
        for (i, input) in tx.input.iter().enumerate() {
            let part = Some(("witness", i));
            let count = input.witness.len();
            out.add(part, compact(count), "witness_count", json!(count));
            if count > budget {
                let rest = input.witness.size() - compact(count);
                out.add(part, rest, "witness_data", Value::Null);
                continue;
            }
            budget -= count;
            for (j, data) in input.witness.iter().enumerate() {
                let n = data.len();
                out.add(part, compact(n), "witness_length", json!(n));
                out.item(j);
                let (kind, sighash) = witness_kind(data, count, j);
                let body = n - usize::from(sighash.is_some());
                if body > 0 {
                    out.add(part, body, kind, Value::Null);
                    out.item(j);
                }
                if let Some(flag) = sighash {
                    out.add(part, 1, "sighash", json!(flag));
                    out.item(j);
                }
            }
        }
    }
    let lock = tx.lock_time;
    let kind = if lock == bitcoin::absolute::LockTime::ZERO {
        "locktime_off"
    } else if lock.is_block_height() {
        "locktime_height"
    } else {
        "locktime_time"
    };
    out.add(None, 4, kind, json!(lock.to_consensus_u32()));
    debug_assert_eq!(out.at, tx.total_size());
    out.rows
}

#[cfg(test)]
mod tests;
