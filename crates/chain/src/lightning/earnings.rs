//! The rows a node sync stores for the Lightning result report
//! (`reports lightning-profitability`), so the report reads the book and never
//! the node. Both adapters write the same kinds:
//!
//! - `forward_day` / `rebalance_day`: routing fees earned, and fees paid to
//!   move the node's own funds between its own channels, per UTC day and
//!   outgoing channel;
//! - `channel_cost`: the mining fee this node paid to open, close or sweep one
//!   channel, `unknown` where the node has no record of it, never estimated;
//! - `channel_funds`: what an open brought into the node's channels and a
//!   close took out of them, signed;
//! - `channel_state`: one row per channel, an open one with what it can send
//!   and receive; `node_funds`: the node's own balance over all channels,
//!   which the report's own arithmetic must reproduce before it states average
//!   funds, and its on-chain balance. Both hold the latest sync only: a sync
//!   overwrites them, so no history of balances builds up.
//!
//! No route, peer key, invoice or payment reaches these rows. A payment's
//! first hop is kept only as the node's own channel id.
use super::*;

pub(super) const UNKNOWN: &str = "unknown";

fn s(text: impl Into<PyStr>) -> Value {
    Value::Str(text.into())
}

/// One stored row; the columns its kind has no use for stay null.
#[derive(Default)]
pub(super) struct Row {
    pub kind: &'static str,
    pub external_id: String,
    pub occurred_at: Option<String>,
    /// The channel's short id, as forwards name it.
    pub account: Option<PyStr>,
    /// The channel's own id: the funding outpoint (LND) or channel id (CLN).
    pub channel_id: Option<PyStr>,
    pub amount: BigInt,
    pub fee: BigInt,
    pub tag: &'static str,
    pub status: &'static str,
    pub txid: Option<String>,
    pub raw: Option<Value>,
}

impl Row {
    pub fn value(self) -> Result<Value> {
        let text = |v: Option<PyStr>| v.map_or(Value::Null, Value::Str);
        let raw = kassiber_pyjson::dumps(
            &self.raw.unwrap_or_else(|| dict([] as [(&str, Value); 0])),
            &kassiber_pyjson::Options::new().sort_keys(true),
        )
        .map_err(|_| AppError::new("internal_error", "Invalid Lightning record"))?;
        Ok(dict([
            ("record_type", s(self.kind)),
            ("external_id", s(self.external_id.as_str())),
            (
                "occurred_at",
                s(self.occurred_at.as_deref().unwrap_or(UNKNOWN_OCCURRED_AT)),
            ),
            ("account", text(self.account)),
            ("peer_id", Value::Null),
            ("channel_id", text(self.channel_id)),
            ("direction", s("")),
            ("amount_msat", Value::Int(self.amount)),
            ("fee_msat", Value::Int(self.fee)),
            ("tag", s(self.tag)),
            ("status", s(self.status)),
            ("currency", s("bc")),
            ("payment_hash", Value::Null),
            (
                "txid",
                self.txid.map_or(Value::Null, |txid| s(txid.as_str())),
            ),
            ("outpoint", Value::Null),
            ("raw_json", s(raw.as_str())),
        ]))
    }
}

/// Fees and principal per (UTC day, channel). `channel` is the short id for a
/// forward and whatever id the node reports for a rebalance.
#[derive(Default)]
pub(super) struct Days(BTreeMap<(String, PyStr), (BigInt, BigInt)>);

impl Days {
    pub fn add(&mut self, at: &str, channel: Option<PyStr>, amount: BigInt, fee: BigInt) {
        let key = (
            at[..10].to_owned(),
            channel.unwrap_or_else(|| UNKNOWN.into()),
        );
        let slot = self.0.entry(key).or_default();
        slot.0 += amount;
        slot.1 += fee;
    }
    pub fn rows(self, kind: &'static str) -> Result<Vec<Value>> {
        self.0
            .into_iter()
            .map(|((day, channel), (amount, fee))| {
                Row {
                    kind,
                    external_id: format!("{day}:{}", py_str(&Value::Str(channel.clone()))),
                    occurred_at: Some(format!("{day}T00:00:00Z")),
                    account: Some(channel),
                    amount,
                    fee,
                    status: "settled",
                    ..Row::default()
                }
                .value()
            })
            .collect()
    }
}

/// `total` split evenly, the first parts carrying the remainder: the fee of
/// one transaction that opened or swept several channels.
pub(super) fn share(total: &BigInt, parts: usize, index: usize) -> BigInt {
    let parts = BigInt::from(parts.max(1));
    let rest = total % &parts;
    total / &parts + BigInt::from(u8::from(BigInt::from(index) < rest))
}

/// What `lnd_earning_records` reads besides the wallet history.
pub struct LndChannels<'a> {
    pub open: &'a [Value],
    pub closed: &'a [Value],
    /// `/v1/transactions`, or `None` when the macaroon may not read it: the
    /// mining fees are then unknown instead of zero.
    pub transactions: Option<&'a [Value]>,
    /// `/v1/balance/blockchain`, or `None` like the transactions.
    pub onchain: Option<&'a Value>,
}

/// LND's `chan_id` as the short channel id every other tool shows: the block,
/// transaction and output packed into 64 bits.
pub(super) fn short_channel(value: &Value) -> Option<PyStr> {
    let raw = optional_text(value)?;
    let Some(id) = raw.as_str().and_then(|id| id.parse::<u64>().ok()) else {
        return Some(raw);
    };
    let text = format!("{}x{}x{}", id >> 40, (id >> 16) & 0xff_ffff, id & 0xffff);
    Some(text.as_str().into())
}

fn point(row: &Value) -> Option<PyStr> {
    optional_text(field(row, "channel_point"))
}
fn point_txid(point: &PyStr) -> String {
    let text = point.as_str().unwrap_or_default();
    text.split(':').next().unwrap_or_default().to_lowercase()
}
fn sat(value: &Value) -> Result<BigInt> {
    Ok(integer(value)? * 1000u32)
}
fn list<'a>(row: &'a Value, key: &str) -> &'a [Value] {
    match field(row, key) {
        Value::List(rows) => rows,
        _ => &[],
    }
}
fn out_total(tx: &Value) -> Result<BigInt> {
    let mut total = BigInt::from(0);
    for output in list(tx, "output_details") {
        total += sat(field(output, "amount"))?;
    }
    Ok(total)
}

/// `local_balance` and `remote_balance` less the reserve of each side.
fn liquidity(row: &Value) -> Result<Liquidity> {
    let side = |balance: &str, constraints: &str, older: &str| -> Result<BigInt> {
        let reserve = match field(field(row, constraints), "chan_reserve_sat") {
            Value::Null => field(row, older),
            reserve => reserve,
        };
        let free = integer(field(row, balance))? - integer(reserve)?;
        Ok(free.max(BigInt::from(0)) * 1000u32)
    };
    Ok(Liquidity {
        send: side(
            "local_balance",
            "local_constraints",
            "local_chan_reserve_sat",
        )?,
        receive: side(
            "remote_balance",
            "remote_constraints",
            "remote_chan_reserve_sat",
        )?,
        active: lnd_truthy(field(row, "active")),
    })
}

/// Mining fees and channel balances from LND's own wallet transactions,
/// keyed by txid.
struct LndChain<'a> {
    transactions: BTreeMap<String, &'a Value>,
}

impl<'a> LndChain<'a> {
    fn new(transactions: Option<&'a [Value]>) -> Self {
        Self {
            transactions: transactions
                .unwrap_or_default()
                .iter()
                .filter_map(|tx| {
                    optional_text(field(tx, "tx_hash"))
                        .and_then(|t| t.as_str().map(str::to_lowercase))
                        .map(|txid| (txid, tx))
                })
                .collect(),
        }
    }
    fn at(&self, txid: &str) -> Result<Option<String>> {
        match self.transactions.get(txid) {
            Some(tx) => lnd_iso(field(tx, "time_stamp")),
            None => Ok(None),
        }
    }
    /// The commitment or closing fee: what the channel held less what the
    /// closing transaction pays out. The opener pays it, both anchors
    /// included; its own anchor comes back only when it was swept.
    fn close_fee(&self, row: &Value, txid: &str) -> Result<Option<BigInt>> {
        const ANCHOR: usize = 330;
        let Some(tx) = self.transactions.get(txid) else {
            return Ok(None);
        };
        let outputs = list(tx, "output_details");
        let fee = sat(field(row, "capacity"))? - out_total(tx)?;
        if outputs.is_empty() || fee < BigInt::from(0) {
            return Ok(None);
        }
        if upper_text(field(row, "close_type")).starts_with("COOPERATIVE") {
            return Ok(Some(fee));
        }
        let mut anchors = 0usize;
        for output in outputs {
            anchors += usize::from(integer(field(output, "amount"))? == ANCHOR.into());
        }
        let swept = list(row, "resolutions")
            .iter()
            .filter(|r| {
                text(field(r, "resolution_type")).is("ANCHOR")
                    && text(field(r, "outcome")).is("CLAIMED")
            })
            .count();
        Ok(Some(fee + anchors.saturating_sub(swept) * ANCHOR * 1000))
    }
    /// The fee of a transaction sweeping channel outputs: every input is
    /// either one of `resolved` or an output of the wallet's own
    /// transactions, or the fee is unknown.
    fn sweep_fee(&self, tx: &Value, resolved: &BTreeMap<String, BigInt>) -> Result<Option<BigInt>> {
        let mut total = -out_total(tx)?;
        for input in list(tx, "previous_outpoints") {
            let point = py_str(field(input, "outpoint")).to_lowercase();
            if let Some(value) = resolved.get(&point) {
                total += value;
                continue;
            }
            let Some((txid, index)) = point.rsplit_once(':') else {
                return Ok(None);
            };
            let Some(output) = self.transactions.get(txid).and_then(|tx| {
                list(tx, "output_details")
                    .iter()
                    .find(|o| py_str(field(o, "output_index")) == index)
            }) else {
                return Ok(None);
            };
            total += sat(field(output, "amount"))?;
        }
        Ok((total >= BigInt::from(0)).then_some(total))
    }
}

/// A transaction pays a channel's fee once, whatever the sync took it for:
/// the tag is no part of the row's identity.
pub(super) fn cost(
    tag: &'static str,
    channel: &PyStr,
    txid: &str,
    at: Option<String>,
    fee: Option<BigInt>,
) -> Result<Value> {
    Row {
        kind: "channel_cost",
        external_id: format!("{txid}:{}", py_str(&Value::Str(channel.clone()))),
        occurred_at: at,
        channel_id: Some(channel.clone()),
        status: if fee.is_some() { "known" } else { UNKNOWN },
        fee: fee.unwrap_or_default(),
        tag,
        txid: Some(txid.to_owned()),
        ..Row::default()
    }
    .value()
}

pub(super) fn funds(
    tag: &'static str,
    channel: &PyStr,
    at: Option<String>,
    amount: BigInt,
) -> Result<Value> {
    Row {
        kind: "channel_funds",
        external_id: format!("{tag}:{}", py_str(&Value::Str(channel.clone()))),
        occurred_at: at,
        channel_id: Some(channel.clone()),
        amount,
        tag,
        ..Row::default()
    }
    .value()
}

/// What an open channel can move at the sync, beyond the reserve each side
/// must keep in it; `active` while its peer is connected.
pub(super) struct Liquidity {
    pub send: BigInt,
    pub receive: BigInt,
    pub active: bool,
}

/// `opened_by_us`, whether it is `open`, `closing` or `closed`, and the peer's name, `None` for
/// a private channel.
#[allow(clippy::too_many_arguments)]
pub(super) fn state(
    channel: &PyStr,
    short: Option<PyStr>,
    capacity: BigInt,
    opened_by_us: Option<bool>,
    status: &'static str,
    at: Option<String>,
    peer: Option<PyStr>,
    liquidity: Option<Liquidity>,
) -> Result<Value> {
    let mut raw: Vec<(&str, Value)> = Vec::new();
    if let Some(peer) = peer {
        raw.push(("peer", Value::Str(peer)));
    }
    if let Some(now) = liquidity {
        raw.push(("send", Value::Int(now.send)));
        raw.push(("receive", Value::Int(now.receive)));
        raw.push(("active", Value::Bool(now.active)));
    }
    Row {
        kind: "channel_state",
        external_id: py_str(&Value::Str(channel.clone())),
        occurred_at: at,
        account: short,
        channel_id: Some(channel.clone()),
        amount: capacity,
        tag: match opened_by_us {
            Some(true) => "local",
            Some(false) => "remote",
            None => UNKNOWN,
        },
        status,
        raw: Some(dict(raw)),
        ..Row::default()
    }
    .value()
}

/// The node's own balance over its open channels at the sync, and in its
/// on-chain wallet where the node says it.
pub(super) fn node_funds(at: &str, amount: BigInt, onchain: Option<BigInt>) -> Result<Value> {
    Row {
        kind: "node_funds",
        external_id: "latest".into(),
        occurred_at: Some(at.to_owned()),
        amount,
        raw: onchain.map(|onchain| dict([("onchain", Value::Int(onchain))])),
        ..Row::default()
    }
    .value()
}

/// The rows behind the Lightning result of one LND node.
pub fn lnd_earning_records(
    history: &LndWalletHistory,
    channels: &LndChannels<'_>,
    synced_at: &str,
) -> Result<Vec<Value>> {
    let mut forwards = Days::default();
    for row in &history.forwards {
        let mut seconds = integer(field(row, "timestamp"))?;
        if seconds <= BigInt::from(0) {
            seconds = floor_div(integer(field(row, "timestamp_ns"))?, 1_000_000_000);
        }
        let Some(at) = lnd_iso(&Value::Int(seconds))? else {
            continue;
        };
        let mut amount = integer(field(row, "amt_out_msat"))?;
        if amount == BigInt::from(0) {
            amount = sat(field(row, "amt_out"))?;
        }
        let channel = short_channel(field(row, "chan_id_out"));
        forwards.add(&at, channel, amount, fee(row, "fee")?);
    }
    let mut records = forwards.rows("forward_day")?;
    records.extend(lnd_wallet::rebalance_days(history)?.rows("rebalance_day")?);

    let chain = LndChain::new(channels.transactions);
    // A canceled funding never became a channel.
    let canceled = |row: &&Value| upper_text(field(row, "close_type")) == "FUNDING_CANCELED";
    // A channel that closed between the two reads is in both answers: it is closed.
    let gone: std::collections::BTreeSet<PyStr> =
        channels.closed.iter().filter_map(point).collect();
    let still_open = |row: &&Value| point(row).is_none_or(|point| !gone.contains(&point));
    let rows: Vec<(&Value, bool)> = (channels.open.iter().filter(still_open))
        .map(|row| (row, false))
        .chain((channels.closed.iter().filter(|row| !canceled(row))).map(|row| (row, true)))
        .collect();
    // One funding transaction may open several of the node's channels.
    let mut funded: BTreeMap<String, Vec<PyStr>> = BTreeMap::new();
    for (row, _) in &rows {
        if let (Some(true), Some(point)) = (lnd_wallet::local_initiator(row), point(row)) {
            funded.entry(point_txid(&point)).or_default().push(point);
        }
    }
    let mut resolved: BTreeMap<String, BigInt> = BTreeMap::new();
    let mut resolved_by: BTreeMap<String, PyStr> = BTreeMap::new();
    let mut own = BigInt::from(0);
    for (row, closed) in &rows {
        let Some(point) = point(row) else {
            continue;
        };
        let opener = lnd_wallet::local_initiator(row);
        let private = lnd_truthy(field(row, "private"));
        let capacity = sat(field(row, "capacity"))?;
        let txid = point_txid(&point);
        let opened_at = chain.at(&txid)?;
        records.push(state(
            &point,
            short_channel(field(row, "chan_id")),
            capacity.clone(),
            opener,
            if *closed { "closed" } else { "open" },
            opened_at.clone(),
            lnd_alias(field(row, "peer_alias")).filter(|_| !private),
            if *closed { None } else { Some(liquidity(row)?) },
        )?);
        if opener == Some(true) {
            let siblings = &funded[&txid];
            let index = siblings.iter().position(|p| *p == point).unwrap_or(0);
            let paid = match chain.transactions.get(&txid) {
                Some(tx) => Some(sat(field(tx, "total_fees"))?).filter(|f| *f > BigInt::from(0)),
                None => None,
            };
            records.push(cost(
                "open",
                &point,
                &txid,
                opened_at.clone(),
                paid.map(|fee| share(&fee, siblings.len(), index)),
            )?);
        }
        // A closed channel's summary names no push amount: a push then shows
        // as a difference against the node's own balance, never as funds.
        let push = sat(field(row, "push_amount_sat"))?;
        let brought = if opener == Some(true) {
            capacity - push
        } else {
            push
        };
        if brought != BigInt::from(0) {
            records.push(funds("open", &point, opened_at, brought)?);
        }
        if !closed {
            own += lnd_wallet::own_balance(row)?;
            continue;
        }
        let closing = py_str(field(row, "closing_tx_hash")).to_lowercase();
        let closed_at = chain.at(&closing)?;
        let mut left = lnd_wallet::closed_balance(row)? * 1000u32;
        if opener == Some(true) {
            let fee = chain.close_fee(row, &closing)?;
            left += fee.clone().unwrap_or_default();
            records.push(cost("close", &point, &closing, closed_at.clone(), fee)?);
        }
        if left != BigInt::from(0) {
            records.push(funds("close", &point, closed_at, -left)?);
        }
        for resolution in list(row, "resolutions") {
            let outpoint = field(resolution, "outpoint");
            let key = format!(
                "{}:{}",
                py_str(field(outpoint, "txid_str")).to_lowercase(),
                py_str(field(outpoint, "output_index"))
            );
            resolved.insert(key.clone(), sat(field(resolution, "amount_sat"))?);
            resolved_by.insert(key, point.clone());
        }
    }
    records.extend(sweeps(&chain, channels.closed, &resolved, &resolved_by)?);
    let onchain = match channels.onchain.map(|b| field(b, "total_balance")) {
        None | Some(Value::Null) => None,
        Some(total) => Some(sat(total)?),
    };
    records.push(node_funds(synced_at, own, onchain)?);
    Ok(records)
}

/// Transactions that claimed a closed channel's outputs, their fee split over
/// the channels they swept, and an unknown cost for each claim whose
/// transaction the node's wallet does not list.
fn sweeps(
    chain: &LndChain<'_>,
    closed: &[Value],
    resolved: &BTreeMap<String, BigInt>,
    resolved_by: &BTreeMap<String, PyStr>,
) -> Result<Vec<Value>> {
    let mut records = Vec::new();
    for (txid, tx) in &chain.transactions {
        let swept: BTreeSet<&PyStr> = list(tx, "previous_outpoints")
            .iter()
            .filter_map(|input| resolved_by.get(&py_str(field(input, "outpoint")).to_lowercase()))
            .collect();
        let fee = if swept.is_empty() {
            continue;
        } else {
            chain.sweep_fee(tx, resolved)?
        };
        for (index, channel) in swept.iter().enumerate() {
            let fee = fee.as_ref().map(|fee| share(fee, swept.len(), index));
            records.push(cost("sweep", channel, txid, chain.at(txid)?, fee)?);
        }
    }
    for row in closed {
        let Some(point) = point(row) else {
            continue;
        };
        for resolution in list(row, "resolutions") {
            let (kind, outcome) = (
                text(field(resolution, "resolution_type")),
                text(field(resolution, "outcome")),
            );
            // Who claimed an outgoing HTLC's output is told by its outcome:
            // the peer claims it, this node times it out.
            let ours = (outcome.is("CLAIMED") && !kind.is("OUTGOING_HTLC"))
                || outcome.is("TIMEOUT")
                || outcome.is("FIRST_STAGE");
            let txid = py_str_or_empty(field(resolution, "sweep_txid")).to_lowercase();
            if ours && !txid.is_empty() && !chain.transactions.contains_key(&txid) {
                records.push(cost("sweep", &point, &txid, None, None)?);
            }
        }
    }
    Ok(records)
}

fn py_str_or_empty(value: &Value) -> String {
    if truthy(value) {
        py_str(value)
    } else {
        String::new()
    }
}
