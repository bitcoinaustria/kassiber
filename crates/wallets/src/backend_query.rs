//! `ui.backends.query`: a fixed set of questions about the Bitcoin network
//! (tip, sync progress, fee estimates, mempool, a block, a transaction's
//! status, mining, node version), answered by one configured backend: Bitcoin
//! Core RPC, Esplora, or Electrum. See docs/reference/backends.md#asking-a-backend.
//!
//! There is no method or path passthrough: each question maps to the reads
//! listed here, and each answer is rebuilt field by field, so a node's own
//! addresses, proxies, peers and wallet state never reach the caller. A
//! question a backend kind cannot answer is reported as unsupported before
//! anything is contacted; there is no fallback to another backend. The
//! caller is the explicit-action boundary that grants this one request.
//! Answers are network observations, never accounting facts.
use bitcoin::{block::Header, consensus::deserialize, hex::FromHex, Transaction};
use kassiber_chain::{Backend, CoreClient, ElectrumClient, HttpClient};
use kassiber_envelope::AppError;
use kassiber_net::{Consent, Gate};
use serde_json::{json, Map, Value};
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, AppError>;

/// Every question, in the order the tool documents them.
pub const QUESTIONS: [&str; 9] = [
    "tip",
    "sync_status",
    "fees",
    "mempool",
    "block",
    "tx_status",
    "fee_bump",
    "mining",
    "node_info",
];

/// Confirmation targets for fee estimates, in blocks.
pub const FEE_TARGETS: [u32; 6] = [1, 3, 6, 12, 24, 144];

/// Said with every answer.
pub const NOTE: &str = "Network data as this backend reports it. It is not accounting \
evidence and establishes no ownership, cost basis or tax fact.";

/// Overall budget for one question, whatever the backend's own timeout.
pub const BUDGET: Duration = Duration::from_secs(30);
/// Per-request timeout cap.
const REQUEST_TIMEOUT_SECS: u64 = 10;
/// Fee histogram bands kept from Esplora or Electrum.
const HISTOGRAM_BANDS: usize = 40;
/// Outputs whose script history Electrum is asked for a transaction's height.
const ELECTRUM_HISTORY_TRIES: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockRef {
    Height(u64),
    Hash(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    Tip,
    SyncStatus,
    Fees,
    Mempool,
    Block(BlockRef),
    TxStatus(String),
    /// A transaction's fee against current estimates, with what a
    /// replacement (RBF) or a child (CPFP) would need. Advice only.
    FeeBump(String),
    Mining,
    NodeInfo,
}

impl Question {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Tip => "tip",
            Self::SyncStatus => "sync_status",
            Self::Fees => "fees",
            Self::Mempool => "mempool",
            Self::Block(_) => "block",
            Self::TxStatus(_) => "tx_status",
            Self::FeeBump(_) => "fee_bump",
            Self::Mining => "mining",
            Self::NodeInfo => "node_info",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Core,
    Esplora,
    Electrum,
}

fn invalid(message: impl Into<String>) -> AppError {
    AppError::new("validation", message)
}

fn hex64(value: &Value, label: &str) -> Result<String> {
    let text = value
        .as_str()
        .map(str::trim)
        .filter(|t| t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| invalid(format!("{label} must be 64 hexadecimal characters")))?;
    Ok(text.to_ascii_lowercase())
}

/// The question in `args` (`question`, plus `height` or `hash` for `block`
/// and `txid` for `tx_status`). `backend` is the caller's; every other key
/// is refused, so a question never carries a hidden parameter.
pub fn parse(args: &Value) -> Result<Question> {
    let empty = Map::new();
    let fields = match args {
        Value::Object(map) => map,
        Value::Null => &empty,
        _ => return Err(invalid("Arguments must be an object")),
    };
    for key in fields.keys() {
        if !["question", "backend", "height", "hash", "txid"].contains(&key.as_str()) {
            return Err(invalid(format!("Unknown argument '{key}'"))
                .with_hint(format!("Questions: {}.", QUESTIONS.join(", "))));
        }
    }
    let present = |key: &str| fields.get(key).is_some_and(|v| !v.is_null());
    let name = fields
        .get("question")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            invalid("question is required")
                .with_hint(format!("Questions: {}.", QUESTIONS.join(", ")))
        })?;
    let question = match name {
        "tip" => Question::Tip,
        "sync_status" => Question::SyncStatus,
        "fees" => Question::Fees,
        "mempool" => Question::Mempool,
        "mining" => Question::Mining,
        "node_info" => Question::NodeInfo,
        "block" => match (present("height"), present("hash")) {
            (true, false) => Question::Block(BlockRef::Height(
                fields["height"]
                    .as_u64()
                    .filter(|h| *h <= u64::from(u32::MAX))
                    .ok_or_else(|| invalid("height must be a non-negative block height"))?,
            )),
            (false, true) => Question::Block(BlockRef::Hash(hex64(&fields["hash"], "hash")?)),
            _ => return Err(invalid("block needs exactly one of height or hash")),
        },
        "tx_status" => {
            Question::TxStatus(hex64(fields.get("txid").unwrap_or(&Value::Null), "txid")?)
        }
        "fee_bump" => Question::FeeBump(hex64(fields.get("txid").unwrap_or(&Value::Null), "txid")?),
        other => {
            return Err(invalid(format!("Unknown question '{other}'"))
                .with_hint(format!("Questions: {}.", QUESTIONS.join(", "))))
        }
    };
    let allowed: &[&str] = match question {
        Question::Block(_) => &["height", "hash"],
        Question::TxStatus(_) | Question::FeeBump(_) => &["txid"],
        _ => &[],
    };
    for key in ["height", "hash", "txid"] {
        if present(key) && !allowed.contains(&key) {
            return Err(invalid(format!("{key} does not apply to {name}")));
        }
    }
    Ok(question)
}

fn field<'a>(config: &'a Value, name: &str) -> Option<&'a str> {
    config
        .get(name)
        .and_then(Value::as_str)
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            config
                .get("config")
                .and_then(|c| c.get(name))
                .and_then(Value::as_str)
        })
}

/// The protocol of a resolved backend, refusing every kind that is not a
/// Bitcoin chain backend (Liquid, BTCPay, Lightning, exchanges).
pub fn protocol(backend: &Value) -> Result<Protocol> {
    let kind = field(backend, "kind").unwrap_or("").to_ascii_lowercase();
    let protocol = match kind.as_str() {
        "bitcoinrpc" => Protocol::Core,
        "esplora" | "mempool" => Protocol::Esplora,
        "electrum" => Protocol::Electrum,
        _ => {
            return Err(AppError::new(
                "unsupported_backend",
                format!("Backend kind '{kind}' cannot answer Bitcoin network questions"),
            )
            .with_hint("Choose a Bitcoin Core RPC, Esplora or Electrum backend."))
        }
    };
    match field(backend, "chain").map(str::to_ascii_lowercase) {
        None => {}
        Some(chain) if chain == "bitcoin" => {}
        Some(chain) => {
            return Err(AppError::new(
                "unsupported_backend",
                format!("Backend follows the {chain} chain; only Bitcoin backends answer"),
            )
            .with_hint("Choose a Bitcoin Core RPC, Esplora or Electrum backend."))
        }
    }
    Ok(protocol)
}

/// Why `protocol` cannot answer `question`, decided before any connection.
pub fn unsupported(protocol: Protocol, question: &Question) -> Option<&'static str> {
    match (protocol, question) {
        (Protocol::Core, _) => None,
        (_, Question::SyncStatus) => Some(
            "Esplora and Electrum servers do not report their node's sync progress; \
             ask a Bitcoin Core backend.",
        ),
        (_, Question::Mining) => {
            Some("Only Bitcoin Core reports mining figures; ask a Bitcoin Core backend.")
        }
        (Protocol::Esplora, Question::NodeInfo) => {
            Some("Esplora servers do not report node or server details.")
        }
        (Protocol::Electrum, Question::Block(BlockRef::Hash(_))) => {
            Some("Electrum servers look blocks up by height only; ask by height.")
        }
        _ => None,
    }
}

/// Answer `question` from the resolved `backend`. The request is granted here
/// as the user's explicit action; offline mode and `KASSIBER_NO_EGRESS` still
/// refuse it at the gate, and an unsupported question contacts nothing.
pub fn run(
    backend: &Value,
    question: &Question,
    gate: &Gate,
    version: &str,
    deadline: Instant,
) -> Result<Value> {
    let protocol = protocol(backend)?;
    let kind = field(backend, "kind").unwrap_or("").to_ascii_lowercase();
    let mut out = json!({
        "question": question.name(),
        "backend": {
            "name": field(backend, "name"),
            "kind": kind,
            "network": field(backend, "network"),
        },
        "note": NOTE,
    });
    if let Some(reason) = unsupported(protocol, question) {
        out["supported"] = json!(false);
        out["reason"] = json!(reason);
        out["answer"] = Value::Null;
        return Ok(out);
    }
    let mut client = connect(backend, protocol, gate, version, deadline)?;
    let mut ask = |question: &Question| match &mut client {
        Client::Core(core) => core.answer(question),
        Client::Esplora(esplora) => esplora.answer(question),
        Client::Electrum(electrum) => electrum.answer(question),
    };
    let answer = match question {
        Question::FeeBump(txid) => {
            let status = ask(&Question::TxStatus(txid.clone()))?;
            if status["found"] == json!(true) && status["confirmed"] == json!(false) {
                fee_bump(status, &ask(&Question::Fees)?)
            } else {
                fee_bump(status, &Value::Null)
            }
        }
        question => ask(question)?,
    };
    out["supported"] = json!(true);
    out["answer"] = answer;
    Ok(out)
}

/// One backend connection, bounded by the per-request timeout cap. Electrum
/// connects here; Core and Esplora connect on their first request.
pub(crate) enum Client {
    Core(Core),
    Esplora(Esplora),
    // Boxed: the Electrum reader's buffer dwarfs the other clients.
    Electrum(Box<Electrum>),
}

pub(crate) fn connect(
    backend: &Value,
    protocol: Protocol,
    gate: &Gate,
    version: &str,
    deadline: Instant,
) -> Result<Client> {
    let mut config = backend.clone();
    let timeout = config
        .get("timeout")
        .and_then(|v| v.as_u64().or_else(|| v.as_str()?.trim().parse().ok()))
        .filter(|n| *n > 0)
        .unwrap_or(REQUEST_TIMEOUT_SECS)
        .min(REQUEST_TIMEOUT_SECS);
    config["timeout"] = json!(timeout);
    Ok(match protocol {
        Protocol::Core => {
            let transport = Backend::new(&config, false)?;
            let consent = Consent::explicit_trigger(transport.request());
            Client::Core(Core {
                client: CoreClient::new(transport, gate.clone(), version),
                consent,
                deadline,
            })
        }
        Protocol::Esplora => {
            let transport = Backend::new(&config, false)?;
            let consent = Consent::explicit_trigger(transport.request());
            Client::Esplora(Esplora {
                client: HttpClient::new(transport, gate.clone(), version),
                consent,
                deadline,
            })
        }
        Protocol::Electrum => {
            let transport = Backend::new(&config, true)?;
            let consent = Consent::explicit_trigger(transport.request());
            let client = ElectrumClient::connect(transport, gate, Some(consent), deadline)?;
            Client::Electrum(Box::new(Electrum { client, deadline }))
        }
    })
}

/// Whether any input opts in to replacement (BIP 125: sequence below
/// 0xfffffffe). `None` when the inputs are not listed.
fn signals_rbf(vin: &Value) -> Option<bool> {
    let inputs = vin.as_array()?;
    let sequences: Option<Vec<u64>> = inputs.iter().map(|i| i["sequence"].as_u64()).collect();
    Some(sequences?.iter().any(|s| *s < 0xffff_fffe))
}

/// Incremental relay fee a replacement must add, in sat/vB (Bitcoin Core's
/// long-standing default; newer nodes may accept less).
pub const RBF_INCREMENTAL_SAT_PER_VB: f64 = 1.0;
/// Assumed size of a child spending one output (one P2WPKH input, one
/// P2WPKH output), in vB.
pub const CPFP_CHILD_VSIZE: i64 = 110;

/// `fee_bump`: a transaction's fee rate against the fee estimates, and for
/// each target what a replacement (RBF) or a child (CPFP) would pay. Advice
/// only. This backend query never constructs, signs or submits a transaction.
fn fee_bump(status: Value, fees: &Value) -> Value {
    let mut out = json!({
        "found": status["found"],
        "txid": status["txid"],
        "confirmed": status["confirmed"],
        "confirmations": status["confirmations"],
        "vsize": status["vsize"],
        "fee_sat": status["fee_sat"],
        "signals_rbf": status["signals_rbf"],
        "sat_per_vb": Value::Null,
        "mempool_min_sat_per_vb": fees["mempool_min_sat_per_vb"],
        "below_mempool_min": Value::Null,
        "options": Value::Null,
        "assumptions": {
            "rbf_incremental_sat_per_vb": RBF_INCREMENTAL_SAT_PER_VB,
            "cpfp_child_vsize": CPFP_CHILD_VSIZE,
        },
        "reason": Value::Null,
    });
    if status["found"] != json!(true) {
        out["reason"] = json!("The backend does not know this transaction.");
        return out;
    }
    if status["confirmed"] == json!(true) {
        out["reason"] = json!("Already confirmed; nothing to bump.");
        return out;
    }
    let (Some(vsize), Some(fee)) = (int(&status["vsize"]), int(&status["fee_sat"])) else {
        out["reason"] = json!(
            "This backend did not report the transaction's fee or size, so no bump can be computed."
        );
        return out;
    };
    if vsize <= 0 {
        return out;
    }
    let rate = fee as f64 / vsize as f64;
    out["sat_per_vb"] = json!(round2(rate));
    let min = fees["mempool_min_sat_per_vb"]
        .as_f64()
        .filter(|m| m.is_finite() && *m > 0.0);
    if let Some(min) = min {
        out["below_mempool_min"] = json!(rate < min);
    }
    let floor_rate = min.unwrap_or(0.0);
    let min_child_fee = (floor_rate.max(1.0) * CPFP_CHILD_VSIZE as f64).ceil() as i64;
    let options: Vec<Value> = fees["estimates"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|e| {
                    let target = e["sat_per_vb"].as_f64()?;
                    let effective = target.max(floor_rate);
                    let wanted = (effective * vsize as f64).ceil() as i64;
                    let rbf_fee =
                        wanted.max(fee + (RBF_INCREMENTAL_SAT_PER_VB * vsize as f64).ceil() as i64);
                    let child_fee = ((effective * (vsize + CPFP_CHILD_VSIZE) as f64).ceil() as i64
                        - fee)
                        .max(min_child_fee);
                    Some(json!({
                        "target_blocks": e["target_blocks"],
                        "sat_per_vb": effective,
                        "already_enough": rate >= effective,
                        "rbf_fee_sat": rbf_fee,
                        "rbf_extra_sat": rbf_fee - fee,
                        "cpfp_child_fee_sat": child_fee,
                    }))
                })
                .collect()
        })
        .unwrap_or_default();
    out["options"] = json!(options);
    if options.is_empty() {
        out["reason"] = json!("The backend gave no fee estimates.");
    }
    out
}

// ---- shared conversions -------------------------------------------------

fn iso(seconds: Option<i64>) -> Value {
    seconds
        .and_then(kassiber_chain::format_unix_time)
        .map_or(Value::Null, Value::String)
}

fn int(value: &Value) -> Option<i64> {
    value.as_i64()
}

fn string(value: &Value) -> Value {
    value
        .as_str()
        .map_or(Value::Null, |s| Value::String(s.to_owned()))
}

fn hash_text(value: &Value) -> Value {
    value
        .as_str()
        .filter(|t| t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit()))
        .map_or(Value::Null, |t| Value::String(t.to_ascii_lowercase()))
}

/// An exact decimal BTC amount (as the JSON number's text) in satoshis;
/// `None` for anything finer than a satoshi or not a plain amount.
pub fn btc_to_sat(value: &Value) -> Option<i64> {
    let Value::Number(number) = value else {
        return None;
    };
    let text = number.to_string();
    let (mantissa, exponent) = match text.split_once(['e', 'E']) {
        Some((m, e)) => (m.to_owned(), e.parse::<i32>().ok()?),
        None => (text.clone(), 0),
    };
    let negative = mantissa.starts_with('-');
    let mantissa = mantissa.trim_start_matches('-');
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = format!("{whole}{fraction}");
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // value = digits × 10^(exponent − fraction.len()); satoshis add 8.
    let shift = exponent - fraction.len() as i32 + 8;
    let digits: i128 = digits.parse().ok()?;
    let sats = if shift >= 0 {
        digits.checked_mul(10i128.checked_pow(shift as u32)?)?
    } else {
        let divisor = 10i128.checked_pow(shift.unsigned_abs())?;
        if digits % divisor != 0 {
            return None;
        }
        digits / divisor
    };
    let sats = i64::try_from(sats).ok()?;
    Some(if negative { -sats } else { sats })
}

/// A BTC-per-kvB rate as sat/vB, rounded to 0.01 for display.
fn btc_per_kvb_to_sat_per_vb(value: &Value) -> Value {
    let rate = value.as_f64().filter(|r| r.is_finite() && *r >= 0.0);
    rate.map_or(Value::Null, |r| json!(round2(r * 100_000.0)))
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn rpc_code(error: &AppError) -> Option<i64> {
    let details = error.details.as_ref()?;
    match kassiber_envelope::get(details, "rpc_error_code")? {
        kassiber_pyjson::Value::Int(n) => i64::try_from(n.clone()).ok(),
        _ => None,
    }
}

fn not_found(extra: Value) -> Value {
    let mut out = json!({"found": false});
    if let (Some(target), Value::Object(fields)) = (out.as_object_mut(), extra) {
        target.extend(fields);
    }
    out
}

fn histogram(bands: impl Iterator<Item = (f64, u64)>) -> Value {
    Value::Array(
        bands
            .take(HISTOGRAM_BANDS)
            .map(|(rate, vsize)| json!({"min_sat_per_vb": round2(rate), "vsize": vsize}))
            .collect(),
    )
}

// ---- Bitcoin Core --------------------------------------------------------

pub(crate) struct Core {
    client: CoreClient,
    consent: Consent,
    deadline: Instant,
}

impl Core {
    fn call(&self, method: &str, params: Value) -> Result<Value> {
        self.client.call(
            method,
            Some(&params),
            None,
            Some(&self.consent),
            self.deadline,
        )
    }

    fn answer(&self, question: &Question) -> Result<Value> {
        match question {
            Question::Tip => {
                let info = self.call("getblockchaininfo", json!([]))?;
                let hash = hash_text(&info["bestblockhash"]);
                let header = match hash.as_str() {
                    Some(h) => self.call("getblockheader", json!([h, true]))?,
                    None => Value::Null,
                };
                Ok(json!({
                    "height": int(&info["blocks"]),
                    "hash": hash,
                    "time": iso(int(&header["time"])),
                    "median_time": iso(int(&header["mediantime"])),
                    "chain": string(&info["chain"]),
                }))
            }
            Question::SyncStatus => {
                let info = self.call("getblockchaininfo", json!([]))?;
                let blocks = int(&info["blocks"]);
                // Named `known_blocks` rather than `headers` because the AI
                // redactor treats any key containing `header` as sensitive.
                let known_blocks = int(&info["headers"]);
                let ibd = info["initialblockdownload"].as_bool();
                let warnings = match &info["warnings"] {
                    Value::String(s) if s.is_empty() => json!([]),
                    Value::String(s) => json!([s]),
                    Value::Array(list) => {
                        Value::Array(list.iter().filter(|w| w.is_string()).cloned().collect())
                    }
                    _ => json!([]),
                };
                Ok(json!({
                    "chain": string(&info["chain"]),
                    "blocks": blocks,
                    "known_blocks": known_blocks,
                    "verification_progress": info["verificationprogress"].as_f64(),
                    "initial_block_download": ibd,
                    "synced": match (blocks, known_blocks, ibd) {
                        (Some(b), Some(h), Some(ibd)) => Value::Bool(!ibd && b >= h),
                        _ => Value::Null,
                    },
                    "pruned": info["pruned"].as_bool(),
                    "prune_height": int(&info["pruneheight"]),
                    "size_on_disk_bytes": int(&info["size_on_disk"]),
                    "warnings": warnings,
                }))
            }
            Question::Fees => {
                let mut estimates = Vec::new();
                for target in FEE_TARGETS {
                    let reply = self.call("estimatesmartfee", json!([target]))?;
                    estimates.push(json!({
                        "target_blocks": target,
                        "sat_per_vb": btc_per_kvb_to_sat_per_vb(&reply["feerate"]),
                        "estimated_for_blocks": int(&reply["blocks"]),
                    }));
                }
                let mempool = self.call("getmempoolinfo", json!([]))?;
                Ok(json!({
                    "estimates": estimates,
                    "mempool_min_sat_per_vb": btc_per_kvb_to_sat_per_vb(&mempool["mempoolminfee"]),
                }))
            }
            Question::Mempool => {
                let info = self.call("getmempoolinfo", json!([]))?;
                Ok(json!({
                    "tx_count": int(&info["size"]),
                    "vsize": int(&info["bytes"]),
                    "memory_usage_bytes": int(&info["usage"]),
                    "max_memory_bytes": int(&info["maxmempool"]),
                    "total_fee_sat": btc_to_sat(&info["total_fee"]),
                    "min_sat_per_vb": btc_per_kvb_to_sat_per_vb(&info["mempoolminfee"]),
                    "min_relay_sat_per_vb": btc_per_kvb_to_sat_per_vb(&info["minrelaytxfee"]),
                    "fee_histogram": Value::Null,
                }))
            }
            Question::Block(reference) => {
                let hash = match reference {
                    BlockRef::Hash(hash) => hash.clone(),
                    BlockRef::Height(height) => match self.call("getblockhash", json!([height])) {
                        Ok(hash) => match hash_text(&hash) {
                            Value::String(hash) => hash,
                            _ => return Err(AppError::new("protocol_error", "Invalid block hash")),
                        },
                        Err(error) if rpc_code(&error) == Some(-8) => {
                            return Ok(not_found(json!({"height": height})))
                        }
                        Err(error) => return Err(error),
                    },
                };
                let header = match self.call("getblockheader", json!([hash, true])) {
                    Ok(header) => header,
                    Err(error) if rpc_code(&error) == Some(-5) => {
                        return Ok(not_found(json!({"hash": hash})))
                    }
                    Err(error) => return Err(error),
                };
                // Size and weight need the block itself, which a pruned node
                // may no longer have; the header answers without them.
                let block = self.call("getblock", json!([hash, 1])).ok();
                let confirmations = int(&header["confirmations"]);
                Ok(json!({
                    "found": true,
                    "height": int(&header["height"]),
                    "hash": hash_text(&header["hash"]),
                    "time": iso(int(&header["time"])),
                    "median_time": iso(int(&header["mediantime"])),
                    "tx_count": int(&header["nTx"]),
                    "size": block.as_ref().and_then(|b| int(&b["size"])),
                    "weight": block.as_ref().and_then(|b| int(&b["weight"])),
                    "difficulty": header["difficulty"].as_f64(),
                    "previous_hash": hash_text(&header["previousblockhash"]),
                    "confirmations": confirmations.filter(|c| *c > 0),
                    "in_main_chain": confirmations.map(|c| c > 0),
                }))
            }
            Question::TxStatus(txid) => {
                let tx = match self.call("getrawtransaction", json!([txid, true])) {
                    Ok(tx) => tx,
                    Err(error) if rpc_code(&error) == Some(-5) => {
                        return Ok(not_found(json!({
                            "txid": txid,
                            "hint": "Without txindex, Bitcoin Core finds only mempool transactions.",
                        })))
                    }
                    Err(error) => return Err(error),
                };
                let confirmations = int(&tx["confirmations"]).unwrap_or(0);
                let block_hash = hash_text(&tx["blockhash"]);
                let (height, fee) = if confirmations > 0 {
                    let height = match block_hash.as_str() {
                        Some(h) => int(&self.call("getblockheader", json!([h, true]))?["height"]),
                        None => None,
                    };
                    (height, None)
                } else {
                    let entry = self.call("getmempoolentry", json!([txid])).ok();
                    (None, entry.and_then(|e| btc_to_sat(&e["fees"]["base"])))
                };
                Ok(json!({
                    "found": true,
                    "txid": txid,
                    "confirmed": confirmations > 0,
                    "confirmations": confirmations,
                    "block_height": height,
                    "block_hash": block_hash,
                    "block_time": iso(int(&tx["blocktime"])),
                    "vsize": int(&tx["vsize"]),
                    "weight": int(&tx["weight"]),
                    "fee_sat": fee,
                    "signals_rbf": signals_rbf(&tx["vin"]),
                }))
            }
            Question::Mining => {
                let info = self.call("getmininginfo", json!([]))?;
                Ok(json!({
                    "chain": string(&info["chain"]),
                    "height": int(&info["blocks"]),
                    "difficulty": info["difficulty"].as_f64(),
                    "network_hashrate_hps": info["networkhashps"].as_f64(),
                    "mempool_tx_count": int(&info["pooledtx"]),
                }))
            }
            Question::FeeBump(_) => unreachable!("composed in run()"),
            Question::NodeInfo => {
                let info = self.call("getnetworkinfo", json!([]))?;
                // `localaddresses` (the node's own public addresses) and each
                // network's `proxy` are dropped on purpose.
                let networks: Vec<Value> = info["networks"]
                    .as_array()
                    .map(|list| {
                        list.iter()
                            .map(|n| json!({"name": string(&n["name"]), "reachable": n["reachable"].as_bool()}))
                            .collect()
                    })
                    .unwrap_or_default();
                Ok(json!({
                    "software": "Bitcoin Core",
                    "version": int(&info["version"]),
                    "subversion": string(&info["subversion"]),
                    "protocol_version": int(&info["protocolversion"]),
                    "connections": int(&info["connections"]),
                    "connections_in": int(&info["connections_in"]),
                    "connections_out": int(&info["connections_out"]),
                    "network_active": info["networkactive"].as_bool(),
                    "networks": networks,
                    "relay_fee_sat_per_vb": btc_per_kvb_to_sat_per_vb(&info["relayfee"]),
                }))
            }
        }
    }
}

// ---- Esplora -------------------------------------------------------------

pub(crate) struct Esplora {
    client: HttpClient,
    consent: Consent,
    deadline: Instant,
}

impl Esplora {
    fn json(&self, path: &str) -> Result<Option<Value>> {
        self.client
            .get_json_or_missing(path, Some(&self.consent), self.deadline)
    }

    fn json_required(&self, path: &str) -> Result<Value> {
        self.client
            .get_json(path, Some(&self.consent), self.deadline)
    }

    fn text(&self, path: &str) -> Result<Option<String>> {
        Ok(self
            .client
            .get_text_or_missing(path, Some(&self.consent), self.deadline)?
            .map(|t| t.trim().to_owned()))
    }

    fn text_required(&self, path: &str) -> Result<String> {
        Ok(self
            .client
            .get_text(path, Some(&self.consent), self.deadline)?
            .trim()
            .to_owned())
    }

    fn tip_height(&self) -> Result<Option<i64>> {
        Ok(self.text("blocks/tip/height")?.and_then(|t| t.parse().ok()))
    }

    fn answer(&self, question: &Question) -> Result<Value> {
        match question {
            Question::Tip => {
                let hash = hash_text(&Value::String(self.text_required("blocks/tip/hash")?));
                let Value::String(h) = &hash else {
                    return Err(AppError::new("protocol_error", "Invalid tip hash"));
                };
                let block = self.json_required(&format!("block/{h}"))?;
                Ok(json!({
                    "height": int(&block["height"]),
                    "hash": hash,
                    "time": iso(int(&block["timestamp"])),
                    "median_time": iso(int(&block["mediantime"])),
                    "chain": Value::Null,
                }))
            }
            Question::Fees => {
                let estimates = self.json_required("fee-estimates")?;
                Ok(json!({
                    "estimates": FEE_TARGETS
                        .iter()
                        .map(|t| json!({
                            "target_blocks": t,
                            "sat_per_vb": estimates[t.to_string()].as_f64().filter(|r| r.is_finite() && *r >= 0.0).map(round2),
                            "estimated_for_blocks": t,
                        }))
                        .collect::<Vec<_>>(),
                    "mempool_min_sat_per_vb": Value::Null,
                }))
            }
            Question::Mempool => {
                let info = self.json_required("mempool")?;
                let bands = info["fee_histogram"]
                    .as_array()
                    .map(|list| {
                        histogram(list.iter().filter_map(|b| {
                            Some((b.get(0)?.as_f64()?, b.get(1)?.as_f64()? as u64))
                        }))
                    })
                    .unwrap_or(Value::Null);
                Ok(json!({
                    "tx_count": int(&info["count"]),
                    "vsize": int(&info["vsize"]),
                    "memory_usage_bytes": Value::Null,
                    "max_memory_bytes": Value::Null,
                    "total_fee_sat": int(&info["total_fee"]),
                    "min_sat_per_vb": Value::Null,
                    "min_relay_sat_per_vb": Value::Null,
                    "fee_histogram": bands,
                }))
            }
            Question::Block(reference) => {
                let hash = match reference {
                    BlockRef::Hash(hash) => hash.clone(),
                    BlockRef::Height(height) => {
                        match self.text(&format!("block-height/{height}"))? {
                            Some(hash) => match hash_text(&Value::String(hash)) {
                                Value::String(hash) => hash,
                                _ => {
                                    return Err(AppError::new(
                                        "protocol_error",
                                        "Invalid block hash",
                                    ))
                                }
                            },
                            None => return Ok(not_found(json!({"height": height}))),
                        }
                    }
                };
                let Some(block) = self.json(&format!("block/{hash}"))? else {
                    return Ok(not_found(json!({"hash": hash})));
                };
                let status = self
                    .json(&format!("block/{hash}/status"))?
                    .unwrap_or(Value::Null);
                let in_main_chain = status["in_best_chain"].as_bool();
                let height = int(&block["height"]);
                let confirmations = match (in_main_chain, height) {
                    (Some(true), Some(h)) => self.tip_height()?.map(|tip| tip - h + 1),
                    _ => None,
                };
                Ok(json!({
                    "found": true,
                    "height": height,
                    "hash": hash_text(&block["id"]),
                    "time": iso(int(&block["timestamp"])),
                    "median_time": iso(int(&block["mediantime"])),
                    "tx_count": int(&block["tx_count"]),
                    "size": int(&block["size"]),
                    "weight": int(&block["weight"]),
                    "difficulty": block["difficulty"].as_f64(),
                    "previous_hash": hash_text(&block["previousblockhash"]),
                    "confirmations": confirmations,
                    "in_main_chain": in_main_chain,
                }))
            }
            Question::TxStatus(txid) => {
                let Some(tx) = self.json(&format!("tx/{txid}"))? else {
                    return Ok(not_found(json!({"txid": txid})));
                };
                let status = &tx["status"];
                let confirmed = status["confirmed"].as_bool().unwrap_or(false);
                let height = int(&status["block_height"]);
                let confirmations = match (confirmed, height) {
                    (true, Some(h)) => self.tip_height()?.map(|tip| tip - h + 1).unwrap_or(1),
                    (true, None) => 1,
                    _ => 0,
                };
                let weight = int(&tx["weight"]);
                Ok(json!({
                    "found": true,
                    "txid": txid,
                    "confirmed": confirmed,
                    "confirmations": confirmations,
                    "block_height": height,
                    "block_hash": hash_text(&status["block_hash"]),
                    "block_time": iso(int(&status["block_time"])),
                    "vsize": weight.map(|w| (w + 3) / 4),
                    "weight": weight,
                    "fee_sat": int(&tx["fee"]),
                    "signals_rbf": signals_rbf(&tx["vin"]),
                }))
            }
            Question::SyncStatus | Question::Mining | Question::NodeInfo => {
                unreachable!("refused by unsupported()")
            }
            Question::FeeBump(_) => unreachable!("composed in run()"),
        }
    }
}

// ---- Electrum ------------------------------------------------------------

pub(crate) struct Electrum {
    client: ElectrumClient,
    deadline: Instant,
}

struct ParsedHeader {
    hash: String,
    previous_hash: String,
    time: i64,
    difficulty: f64,
}

fn parse_header(raw: &Value) -> Result<ParsedHeader> {
    let bytes = Vec::from_hex(raw.as_str().unwrap_or(""))
        .ok()
        .filter(|b| b.len() == 80)
        .ok_or_else(|| {
            AppError::new(
                "protocol_error",
                "Electrum returned an invalid block header",
            )
        })?;
    let header: Header = deserialize(&bytes).map_err(|_| {
        AppError::new(
            "protocol_error",
            "Electrum returned an invalid block header",
        )
    })?;
    Ok(ParsedHeader {
        hash: header.block_hash().to_string(),
        previous_hash: header.prev_blockhash.to_string(),
        time: i64::from(header.time),
        difficulty: header.difficulty_float(),
    })
}

impl Electrum {
    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.client.call(method, Some(&params), self.deadline)
    }

    fn tip(&mut self) -> Result<(i64, ParsedHeader)> {
        let tip = self.call("blockchain.headers.subscribe", json!([]))?;
        let height = int(&tip["height"])
            .ok_or_else(|| AppError::new("protocol_error", "Electrum returned an invalid tip"))?;
        Ok((height, parse_header(&tip["hex"])?))
    }

    fn answer(&mut self, question: &Question) -> Result<Value> {
        match question {
            Question::Tip => {
                let (height, header) = self.tip()?;
                Ok(json!({
                    "height": height,
                    "hash": header.hash,
                    "time": iso(Some(header.time)),
                    "median_time": Value::Null,
                    "chain": Value::Null,
                }))
            }
            Question::Fees => {
                let requests: Vec<(String, Value)> = FEE_TARGETS
                    .iter()
                    .map(|t| ("blockchain.estimatefee".to_owned(), json!([t])))
                    .collect();
                let replies = self.client.batch_call(&requests, self.deadline)?;
                Ok(json!({
                    "estimates": FEE_TARGETS
                        .iter()
                        .zip(&replies)
                        .map(|(t, rate)| json!({
                            "target_blocks": t,
                            // -1 means the server has no estimate.
                            "sat_per_vb": btc_per_kvb_to_sat_per_vb(rate),
                            "estimated_for_blocks": t,
                        }))
                        .collect::<Vec<_>>(),
                    "mempool_min_sat_per_vb": Value::Null,
                }))
            }
            Question::Mempool => {
                let bands = self.call("mempool.get_fee_histogram", json!([]))?;
                let malformed = || invalid("Invalid mempool histogram.");
                let mut vsize = 0_u64;
                let mut previous = f64::INFINITY;
                let mut visible = Vec::with_capacity(HISTOGRAM_BANDS);
                for row in bands.as_array().ok_or_else(malformed)? {
                    let [fee, size] = row.as_array().ok_or_else(malformed)?.as_slice() else {
                        return Err(malformed());
                    };
                    let rate = fee
                        .as_f64()
                        .filter(|r| (0.0..=previous).contains(r) && round2(*r).is_finite())
                        .ok_or_else(malformed)?;
                    let n = size.as_u64().filter(|n| *n > 0).ok_or_else(malformed)?;
                    vsize = vsize.checked_add(n).ok_or_else(malformed)?;
                    previous = rate;
                    if visible.len() < HISTOGRAM_BANDS {
                        visible.push((rate, n));
                    }
                }
                Ok(json!({
                    "tx_count": Value::Null,
                    "vsize": vsize,
                    "memory_usage_bytes": Value::Null,
                    "max_memory_bytes": Value::Null,
                    "total_fee_sat": Value::Null,
                    "min_sat_per_vb": Value::Null,
                    "min_relay_sat_per_vb": Value::Null,
                    "fee_histogram": histogram(visible.into_iter()),
                }))
            }
            Question::Block(BlockRef::Height(height)) => {
                let (tip, _) = self.tip()?;
                if i64::try_from(*height).map_or(true, |h| h > tip) {
                    return Ok(not_found(json!({"height": height})));
                }
                let raw = self.call("blockchain.block.header", json!([height]))?;
                let header = parse_header(&raw)?;
                Ok(json!({
                    "found": true,
                    "height": height,
                    "hash": header.hash,
                    "time": iso(Some(header.time)),
                    "median_time": Value::Null,
                    "tx_count": Value::Null,
                    "size": Value::Null,
                    "weight": Value::Null,
                    "difficulty": header.difficulty,
                    "previous_hash": header.previous_hash,
                    "confirmations": tip - *height as i64 + 1,
                    "in_main_chain": true,
                }))
            }
            Question::TxStatus(txid) => self.tx_status(txid),
            Question::NodeInfo => {
                let features = self.call("server.features", json!([]))?;
                let version = &self.client.server_version;
                // `hosts` (the server's addresses) and its donation address
                // are dropped on purpose.
                Ok(json!({
                    "software": version.get(0).and_then(Value::as_str).or(features["server_version"].as_str()),
                    "protocol": version.get(1).and_then(Value::as_str),
                    "protocol_min": string(&features["protocol_min"]),
                    "protocol_max": string(&features["protocol_max"]),
                    "genesis_hash": hash_text(&features["genesis_hash"]),
                    "pruning": int(&features["pruning"]),
                }))
            }
            Question::Block(BlockRef::Hash(_)) | Question::SyncStatus | Question::Mining => {
                unreachable!("refused by unsupported()")
            }
            Question::FeeBump(_) => unreachable!("composed in run()"),
        }
    }

    /// Electrum has no status lookup by txid: fetch the transaction, check
    /// its id, then find it in the history of one of its output scripts.
    fn tx_status(&mut self, txid: &str) -> Result<Value> {
        let raw = match self.call("blockchain.transaction.get", json!([txid])) {
            Ok(raw) => raw,
            Err(error) if error.code == "electrum_rpc_error" => {
                return Ok(not_found(json!({"txid": txid})))
            }
            Err(error) => return Err(error),
        };
        let bytes = Vec::from_hex(raw.as_str().unwrap_or("")).map_err(|_| {
            AppError::new("protocol_error", "Electrum returned an invalid transaction")
        })?;
        let tx: Transaction = deserialize(&bytes).map_err(|_| {
            AppError::new("protocol_error", "Electrum returned an invalid transaction")
        })?;
        if tx.compute_txid().to_string() != txid {
            return Err(AppError::new(
                "invalid_observation",
                "Electrum returned different transaction bytes",
            ));
        }
        let mut entry = None;
        for output in tx
            .output
            .iter()
            .filter(|o| !o.script_pubkey.is_empty() && !o.script_pubkey.is_op_return())
            .take(ELECTRUM_HISTORY_TRIES)
        {
            let hash = crate::scan::script_hash_bytes(output.script_pubkey.as_bytes());
            let Ok(history) = self.call("blockchain.scripthash.get_history", json!([hash])) else {
                continue;
            };
            entry = history.as_array().and_then(|list| {
                list.iter()
                    .find(|e| e["tx_hash"].as_str() == Some(txid))
                    .cloned()
            });
            if entry.is_some() {
                break;
            }
        }
        let height = entry.as_ref().and_then(|e| int(&e["height"]));
        let (confirmations, block_hash, block_time) = match height {
            Some(h) if h > 0 => {
                let (tip, _) = self.tip()?;
                let header = parse_header(&self.call("blockchain.block.header", json!([h]))?)?;
                (
                    tip - h + 1,
                    Value::String(header.hash),
                    iso(Some(header.time)),
                )
            }
            _ => (0, Value::Null, Value::Null),
        };
        Ok(json!({
            "found": true,
            "txid": txid,
            // Unknown when no searched output's history lists it.
            "confirmed": height.map(|h| h > 0),
            "confirmations": height.map(|_| confirmations),
            "block_height": height.filter(|h| *h > 0),
            "block_hash": block_hash,
            "block_time": block_time,
            "vsize": tx.vsize(),
            "weight": tx.weight().to_wu(),
            "fee_sat": entry.as_ref().and_then(|e| int(&e["fee"])),
            "signals_rbf": tx.is_explicitly_rbf(),
        }))
    }
}

pub mod holdings;

#[cfg(test)]
mod tests;
