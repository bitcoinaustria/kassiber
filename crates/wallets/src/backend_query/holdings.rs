//! Holdings check (docs/reference/balance-checkpoints.md#checking-against-a-backend):
//! ask one Bitcoin backend which of a wallet's coins are unspent at its tip.
//!
//! The caller supplies what the book knows: the wallet's unspent outputs and
//! the scripts it has ever received to. Bitcoin Core answers per known output
//! (`gettxout`, mempool included); Esplora and Electrum answer per known
//! script, so they also show coins the book has not seen on those scripts.
//! Neither can see coins on scripts the book never learned; a sync does that.
//!
//! The answer is network data. The caller may store its total as a balance
//! checkpoint, which is only compared with the book.
use super::{btc_to_sat, connect, int, protocol, Client, Core, Electrum, Esplora, Result};
use kassiber_chain::split;
use kassiber_envelope::AppError;
use kassiber_net::Gate;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

/// Overall budget for one check.
pub const BUDGET: Duration = Duration::from_secs(120);
/// The most known outputs (Core) or scripts (Esplora, Electrum) one check asks about.
pub const MAX_ITEMS: usize = 2_000;
/// Outpoints listed per difference; the counts always cover all of them.
const LISTED: usize = 20;
/// Tip moves tolerated before the check gives up.
const TIP_TRIES: usize = 2;

/// One unspent output the book holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub txid: String,
    pub vout: u32,
    pub amount_msat: i64,
}

/// What the book knows about one wallet: its unspent outputs and every
/// script (hex) it has received to.
#[derive(Debug, Clone, Default)]
pub struct Known {
    pub unspent: Vec<Output>,
    pub scripts: Vec<String>,
    /// Unspent outputs whose script could not be reconstructed (no stored
    /// `script_pubkey` or valid `address`, e.g. Wasabi imports without
    /// addresses). Script-based checks (Esplora, Electrum) refuse when
    /// non-zero so omitted coins are never reported as spent; Core checks by
    /// outpoint (`gettxout`) and still works.
    pub unspent_without_script: usize,
}

/// What a backend reported at one tip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observed {
    pub tip_height: i64,
    pub tip_hash: String,
    /// `known_outputs` (Core) or `known_scripts` (Esplora, Electrum).
    pub coverage: &'static str,
    pub unspent: Vec<Output>,
}

impl Observed {
    pub fn balance_msat(&self) -> i64 {
        self.unspent.iter().map(|o| o.amount_msat).sum()
    }
}

fn protocol_error(message: &str) -> AppError {
    AppError::new("protocol_error", message.to_owned())
}

fn sat_msat(sat: i64) -> Result<i64> {
    sat.checked_mul(1000)
        .filter(|m| *m >= 0)
        .ok_or_else(|| protocol_error("The backend returned an invalid amount"))
}

/// Ask `backend` which known coins are unspent at its tip. Refuses before
/// contacting anything when the wallet is too large for one check.
pub fn observe(
    backend: &Value,
    known: &Known,
    gate: &Gate,
    version: &str,
    deadline: Instant,
) -> Result<Observed> {
    let protocol = protocol(backend)?;
    if !matches!(protocol, super::Protocol::Core) && known.unspent_without_script > 0 {
        let missing = known.unspent_without_script;
        return Err(AppError::new(
            "validation",
            format!(
                "Cannot check this wallet against a script-indexed backend: {missing} stored unspent coin(s) lack an address or script"
            ),
        )
        .with_hint(
            "Use a Bitcoin Core backend (which checks coins by outpoint) or re-import with addresses or scripts.",
        ));
    }
    let items = match protocol {
        super::Protocol::Core => known.unspent.len(),
        _ => known.scripts.len(),
    };
    if items > MAX_ITEMS {
        return Err(AppError::new(
            "validation",
            format!("This wallet has {items} coins or scripts to check; one check asks about at most {MAX_ITEMS}"),
        )
        .with_hint("Sync the wallet instead; a sync reads its whole history."));
    }
    let network = backend["network"].as_str().unwrap_or("").trim();
    let mut client = connect(backend, protocol, gate, version, deadline)?;
    for _ in 0..TIP_TRIES {
        let observed = match &mut client {
            Client::Core(core) => core_observe(core, known, network)?,
            Client::Esplora(esplora) => esplora_observe(esplora, known, network)?,
            Client::Electrum(electrum) => electrum_observe(electrum, known, network)?,
        };
        if let Some(observed) = observed {
            return Ok(observed);
        }
    }
    Err(AppError::new(
        "chain_moved",
        "New blocks arrived while the backend was being asked; nothing was recorded",
    )
    .with_hint("Run the check again."))
}

/// Whether the answer needs the 2026 chain split check: coins of the other
/// chain must never become this book's evidence.
fn checked(network: &str, tip_height: i64) -> bool {
    split::applies("bitcoin", network) && u64::try_from(tip_height).is_ok_and(split::reached)
}

/// `Some` when the tip stayed the same for the whole check.
fn core_observe(core: &Core, known: &Known, network: &str) -> Result<Option<Observed>> {
    let tip_hash = core
        .call("getbestblockhash", json!([]))?
        .as_str()
        .ok_or_else(|| protocol_error("Bitcoin Core returned an invalid tip"))?
        .to_owned();
    let header = core.call("getblockheader", json!([tip_hash, true]))?;
    let tip_height = int(&header["height"])
        .ok_or_else(|| protocol_error("Bitcoin Core returned an invalid tip"))?;
    if checked(network, tip_height) {
        split::verify_core(core.call("getblockhash", json!([split::HEIGHT])))?;
    }
    let mut unspent = Vec::new();
    for output in &known.unspent {
        let found = core.call("gettxout", json!([output.txid, output.vout, true]))?;
        if found.is_null() {
            continue;
        }
        if found["bestblock"].as_str() != Some(tip_hash.as_str()) {
            return Ok(None);
        }
        let sat = btc_to_sat(&found["value"])
            .ok_or_else(|| protocol_error("Bitcoin Core returned an invalid amount"))?;
        unspent.push(Output {
            txid: output.txid.clone(),
            vout: output.vout,
            amount_msat: sat_msat(sat)?,
        });
    }
    let after = core.call("getbestblockhash", json!([]))?;
    if after.as_str() != Some(tip_hash.as_str()) {
        return Ok(None);
    }
    Ok(Some(Observed {
        tip_height,
        tip_hash,
        coverage: "known_outputs",
        unspent,
    }))
}

fn esplora_tip(esplora: &Esplora) -> Result<(i64, String)> {
    let hash = esplora.text_required("blocks/tip/hash")?;
    if !(hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())) {
        return Err(protocol_error("Esplora returned an invalid tip"));
    }
    let height = esplora
        .text_required("blocks/tip/height")?
        .parse::<i64>()
        .map_err(|_| protocol_error("Esplora returned an invalid tip"))?;
    Ok((height, hash.to_ascii_lowercase()))
}

fn esplora_observe(esplora: &Esplora, known: &Known, network: &str) -> Result<Option<Observed>> {
    let (tip_height, tip_hash) = esplora_tip(esplora)?;
    if checked(network, tip_height) {
        let hash = esplora.text_required(&format!("block-height/{}", split::HEIGHT))?;
        split::verify(Some(&hash))?;
    }
    let mut unspent = Vec::new();
    for script in &known.scripts {
        let hash = crate::scan::esplora_query_hash(script)?;
        let Value::Array(rows) = esplora.json_required(&format!("scripthash/{hash}/utxo"))? else {
            return Err(protocol_error("Esplora returned an invalid coin list"));
        };
        for row in rows {
            unspent.push(Output {
                txid: txid(&row["txid"])?,
                vout: vout(&row["vout"])?,
                amount_msat: sat_msat(
                    int(&row["value"])
                        .ok_or_else(|| protocol_error("Esplora returned an invalid amount"))?,
                )?,
            });
        }
    }
    if esplora_tip(esplora)?.1 != tip_hash {
        return Ok(None);
    }
    Ok(Some(Observed {
        tip_height,
        tip_hash,
        coverage: "known_scripts",
        unspent: dedup(unspent),
    }))
}

fn electrum_observe(
    electrum: &mut Electrum,
    known: &Known,
    network: &str,
) -> Result<Option<Observed>> {
    let (tip_height, header) = electrum.tip()?;
    if checked(network, tip_height) {
        let header = electrum.call("blockchain.block.header", json!([split::HEIGHT]))?;
        let hash = header
            .as_str()
            .and_then(kassiber_chain::genesis::bitcoin_header_hash);
        split::verify(hash.as_deref())?;
    }
    // The client splits the batch by the backend's batch size.
    let requests = known
        .scripts
        .iter()
        .map(|script| {
            Ok((
                "blockchain.scripthash.listunspent".to_owned(),
                json!([crate::scan::script_hash(script)?]),
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut unspent = Vec::new();
    for result in electrum.client.batch_call(&requests, electrum.deadline)? {
        let Value::Array(rows) = result else {
            return Err(protocol_error("Electrum returned an invalid coin list"));
        };
        for row in rows {
            unspent.push(Output {
                txid: txid(&row["tx_hash"])?,
                vout: vout(&row["tx_pos"])?,
                amount_msat: sat_msat(
                    int(&row["value"])
                        .ok_or_else(|| protocol_error("Electrum returned an invalid amount"))?,
                )?,
            });
        }
    }
    if electrum.tip()?.1.hash != header.hash {
        return Ok(None);
    }
    Ok(Some(Observed {
        tip_height,
        tip_hash: header.hash,
        coverage: "known_scripts",
        unspent: dedup(unspent),
    }))
}

fn txid(value: &Value) -> Result<String> {
    value
        .as_str()
        .filter(|t| t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| protocol_error("The backend returned an invalid transaction id"))
}

fn vout(value: &Value) -> Result<u32> {
    int(value)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| protocol_error("The backend returned an invalid output index"))
}

/// One script may be listed twice (the same script known under two rows).
fn dedup(outputs: Vec<Output>) -> Vec<Output> {
    let mut seen = BTreeSet::new();
    outputs
        .into_iter()
        .filter(|o| seen.insert((o.txid.clone(), o.vout)))
        .collect()
}

fn outpoint(o: &Output) -> String {
    format!("{}:{}", o.txid, o.vout)
}

/// How the backend's coins differ from the book's: `spent` (the book holds it,
/// the backend does not), `unknown` (the backend holds it, the book does not)
/// and `amount_differs`. Outpoints only; no scripts or addresses.
pub fn differences(known: &Known, observed: &Observed) -> Value {
    let book: BTreeMap<(String, u32), i64> = known
        .unspent
        .iter()
        .map(|o| ((o.txid.to_ascii_lowercase(), o.vout), o.amount_msat))
        .collect();
    let node: BTreeMap<(String, u32), &Output> = observed
        .unspent
        .iter()
        .map(|o| ((o.txid.clone(), o.vout), o))
        .collect();
    let mut spent = Vec::new();
    let mut unknown = Vec::new();
    let mut amount_differs = Vec::new();
    let mut matched = 0usize;
    for ((txid, vout), amount) in &book {
        match node.get(&(txid.clone(), *vout)) {
            None => spent.push(json!({"outpoint": format!("{txid}:{vout}"), "book_msat": amount})),
            Some(o) if o.amount_msat != *amount => amount_differs.push(json!({
                "outpoint": outpoint(o),
                "book_msat": amount,
                "backend_msat": o.amount_msat,
            })),
            Some(_) => matched += 1,
        }
    }
    for (key, o) in &node {
        if !book.contains_key(key) {
            unknown.push(json!({"outpoint": outpoint(o), "backend_msat": o.amount_msat}));
        }
    }
    let list = |items: Vec<Value>| -> Value {
        json!({
            "count": items.len(),
            "items": items.into_iter().take(LISTED).collect::<Vec<_>>(),
        })
    };
    json!({
        "matched": matched,
        "spent_on_backend": list(spent),
        "not_in_book": list(unknown),
        "amount_differs": list(amount_differs),
    })
}

/// A stored coin's script as lowercase hex: its `script_pubkey`, else the
/// script its address encodes. `None` when neither is usable.
pub fn script_hex(script_pubkey: &str, address: &str) -> Option<String> {
    use bitcoin::hex::{DisplayHex, FromHex};
    let script = script_pubkey.trim();
    if !script.is_empty() {
        return Vec::<u8>::from_hex(script)
            .ok()
            .filter(|bytes| !bytes.is_empty())
            .map(|bytes| bytes.to_lower_hex_string());
    }
    let address = address.trim();
    if address.is_empty() {
        return None;
    }
    address
        .parse::<bitcoin::Address<bitcoin::address::NetworkUnchecked>>()
        .ok()
        .map(|a| a.assume_checked().script_pubkey().to_hex_string())
}

#[cfg(test)]
mod tests;
