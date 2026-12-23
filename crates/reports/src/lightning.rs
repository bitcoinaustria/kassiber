//! What a Lightning node earned and cost, from the book alone: the rows its
//! syncs stored (`kassiber_chain::lightning`'s earnings) and its ledger rows.
//! Running the report contacts nothing.
//!
//! The result is routing fees earned, less fees paid to move the node's own
//! funds between its channels, less the mining fees of its channels. Fees on
//! the owner's own payments are stated beside it: they would be paid without a
//! routing node too. A mining fee the node has no record of is counted as
//! missing, never as zero or an estimate.
use super::*;
use kassiber_pyjson::PyStr;
use kassiber_store::rusqlite::params;
use std::collections::BTreeMap;
use std::path::Path;

const DAY: i64 = 86_400;
/// 365.25 days, the year a yield is stated over.
const YEAR: i128 = 31_557_600;
/// A yearly rate from less than a month of history says nothing.
const SHORTEST_RATE: i64 = 30 * DAY;

/// Internal adapter lookup, distinct from a user-facing connection block.
/// Wallet configuration is parsed only to extract its backend reference.
#[derive(Clone, Debug, PartialEq)]
pub struct ConnectionRef {
    pub id: Value,
    pub label: Value,
    pub kind: String,
    pub profile_id: Value,
    pub backend_name: Option<PyStr>,
}

/// Match the reference's combined id/label query, including its ambiguity
/// refusal when one wallet's id equals another wallet's label. Do not trim ref.
pub fn resolve_connection(conn: &Connection, args: &Value) -> Result<ConnectionRef> {
    let reference = ["connection", "wallet", "label"]
        .into_iter()
        .map(|k| value(args, k))
        .find(|v| truthy(v))
        .unwrap_or(&Value::Null);
    let Value::Str(reference) = reference else {
        return Err(
            AppError::new("validation", "Specify which Lightning connection to read.")
                .with_hint("Pass `connection` (wallet id or label)."),
        );
    };
    let (_, profile) = kassiber_setup::references::scope(conn, args)?;
    let reference = reference.as_str().ok_or_else(|| utf8_error(reference))?;
    let found = rows(
        conn,
        "SELECT id,label,kind,profile_id,config_json FROM wallets WHERE profile_id=?1 AND (id=?2 OR lower(label)=lower(?2))",
        [&text(&profile, "id"), reference],
    )?;
    if found.is_empty() {
        return Err(AppError::new(
            "not_found",
            format!("Lightning connection '{reference}' not found."),
        )
        .with_hint("Run `kassiber wallets list` to see configured connections."));
    }
    if found.len() > 1 {
        return Err(AppError::new(
            "ambiguous",
            format!("Lightning connection '{reference}' is ambiguous in the active profile."),
        )
        .with_hint("Pass the wallet id instead of the label to disambiguate."));
    }
    let row = &found[0];
    let kind = get(row, "kind")
        .filter(|v| truthy(v))
        .map(py_str)
        .unwrap_or_default();
    if !["coreln", "lnd", "nwc"].contains(&kind.as_str()) {
        let label = get(row, "label")
            .filter(|v| truthy(v))
            .map(py_str)
            .unwrap_or_else(|| reference.to_owned());
        return Err(AppError::new(
            "validation",
            format!(
                "Connection '{label}' is not a Lightning node (kind={}).",
                kassiber_pytext::repr_str(&kind)
            ),
        )
        .with_hint("Lightning kinds are coreln, lnd, nwc."));
    }
    let config = get(row, "config_json")
        .and_then(|v| match v {
            Value::Str(s) => s.as_str(),
            _ => None,
        })
        .map(kassiber_pytext::loads);
    // Malformed, including over-nested, configuration is recoverable for
    // read-only lookups: the adapter keeps its defaults.
    let config = match config {
        Some(Ok(config)) => config,
        _ => Value::Null,
    };
    let backend_name = match get(&config, "backend") {
        Some(Value::Str(s)) if !s.is("") => Some(s.clone()),
        _ => None,
    };
    Ok(ConnectionRef {
        id: value(row, "id").clone(),
        label: value(row, "label").clone(),
        kind,
        profile_id: value(row, "profile_id").clone(),
        backend_name,
    })
}

/// Whole UTC days, both included; an open end reaches the last sync.
#[derive(Clone, Copy, Default)]
struct Period {
    first: Option<i64>,
    last: Option<i64>,
}

impl Period {
    fn new(args: &Value) -> Result<Self> {
        let day = |key: &str| -> Result<Option<i64>> {
            let raw = value(args, key);
            if !truthy(raw) {
                return Ok(None);
            }
            let text = py_str(raw);
            let day = (text.len() == 10)
                .then(|| seconds(&text))
                .flatten()
                .ok_or_else(|| {
                    AppError::new(
                        "validation",
                        format!("{key} must be a date like 2026-01-31"),
                    )
                })?;
            Ok(Some(day / DAY))
        };
        let (first, last) = (day("start")?, day("end")?);
        if matches!((first, last), (Some(first), Some(last)) if last < first) {
            return Err(AppError::new("validation", "end is before start"));
        }
        Ok(Self { first, last })
    }
    fn contains(&self, at: i64) -> bool {
        let day = at.div_euclid(DAY);
        self.first.is_none_or(|first| day >= first) && self.last.is_none_or(|last| day <= last)
    }
    /// Whether something paid or earned at `at` counts. A sync that could not
    /// read everything still adds its routing days and payments, but no costs:
    /// nothing past the last complete one does.
    fn counts(&self, at: i64, synced_at: i64) -> bool {
        self.contains(at) && at.div_euclid(DAY) <= synced_at.div_euclid(DAY)
    }
}

/// A cell's text, empty where the row says nothing.
fn word(row: &Value, key: &str) -> String {
    match value(row, key) {
        Value::Null => String::new(),
        value => py_str(value),
    }
}
fn seconds(raw: &str) -> Option<i64> {
    if raw == kassiber_envelope::occurred_at::UNKNOWN {
        return None;
    }
    kassiber_rates::time::parse(raw).map(|us| (us - kassiber_rates::time::UNIX) / 1_000_000)
}
fn iso(at: i64) -> Value {
    kassiber_rates::time::epoch(at).map_or(Value::Null, |text| s(text.as_str()))
}
fn msat(n: i64) -> Value {
    Value::Int(n.into())
}

/// The calendar step of the series: about 10 to 45 steps over any range.
#[derive(Clone, Copy)]
enum Step {
    Day,
    Week,
    Month,
    Quarter,
}

impl Step {
    /// The step for a range of `days` days.
    fn over(days: i64) -> Self {
        match days {
            ..=45 => Self::Day,
            46..=190 => Self::Week,
            191..=1100 => Self::Month,
            _ => Self::Quarter,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Quarter => "quarter",
        }
    }
    /// The first day of the step that `day` (days since 1970) falls into;
    /// weeks start on Monday, all in UTC.
    fn first(self, day: i64) -> i64 {
        let months = match self {
            Self::Day => return day,
            // 1970-01-01 was a Thursday.
            Self::Week => return day - (day + 3).rem_euclid(7),
            Self::Month => 1,
            Self::Quarter => 3,
        };
        let text = kassiber_rates::time::epoch(day * DAY).unwrap_or_default();
        let month: i64 = text.get(5..7).and_then(|m| m.parse().ok()).unwrap_or(1);
        let first = format!(
            "{}-{:02}-01",
            text.get(..4).unwrap_or_default(),
            (month - 1) / months * months + 1
        );
        seconds(&first).map_or(day, |at| at / DAY)
    }
}

/// Fees of one channel, or of what no single channel explains.
#[derive(Clone, Copy, Default)]
struct Fees {
    routing: i64,
    rebalance: i64,
    onchain: i64,
    /// Mining fees the node paid but has no record of.
    unknown: usize,
}

impl Fees {
    fn add(&mut self, other: &Fees) {
        self.routing += other.routing;
        self.rebalance += other.rebalance;
        self.onchain += other.onchain;
        self.unknown += other.unknown;
    }
    fn result(&self) -> i64 {
        self.routing - self.rebalance - self.onchain
    }
    fn fields(&self) -> Vec<(&'static str, Value)> {
        vec![
            ("routingIncomeMsat", msat(self.routing)),
            ("rebalanceFeesMsat", msat(self.rebalance)),
            ("onchainFeesMsat", msat(self.onchain)),
            ("resultMsat", msat(self.result())),
            ("unknownOnchainFees", Value::from(self.unknown)),
        ]
    }
}

struct Record {
    kind: String,
    channel: String,
    account: String,
    at: Option<i64>,
    amount: i64,
    fee: i64,
    tag: String,
    known: bool,
    status: String,
    txid: String,
    /// The syncs that first and last wrote the row.
    seen: Option<i64>,
    synced: String,
    peer: Value,
    /// What the sync saw: an open channel's `send`, `receive` and `active`,
    /// the node's `onchain` balance.
    now: Value,
}

/// The rows of the wallet's latest sync. A wallet moved to another backend
/// keeps the old backend's rows, which would count everything twice.
fn records(conn: &Connection, connection: &ConnectionRef) -> Result<Vec<Record>> {
    let (profile, wallet) = (py_str(&connection.profile_id), py_str(&connection.id));
    let found = rows(
        conn,
        "SELECT record_type,channel_id,account,occurred_at,amount_msat,fee_msat,tag,status,txid,raw_json,first_seen_at,updated_at
         FROM lightning_node_records
         WHERE profile_id=?1 AND wallet_id=?2 AND record_type IN
             ('forward_day','rebalance_day','channel_cost','channel_funds','channel_state','node_funds')
           AND backend_name=(SELECT backend_name FROM lightning_node_records
             WHERE profile_id=?1 AND wallet_id=?2 AND record_type='node_funds'
             ORDER BY occurred_at DESC, updated_at DESC LIMIT 1)
         ORDER BY record_type, external_id",
        params![profile, wallet],
    )?;
    Ok(found
        .iter()
        .map(|row| {
            let raw = kassiber_pytext::loads(&word(row, "raw_json")).unwrap_or(Value::Null);
            Record {
                kind: word(row, "record_type"),
                channel: word(row, "channel_id"),
                account: word(row, "account"),
                at: seconds(&word(row, "occurred_at")),
                amount: int(row, "amount_msat"),
                fee: int(row, "fee_msat"),
                tag: word(row, "tag"),
                known: word(row, "status") != "unknown",
                status: word(row, "status"),
                txid: word(row, "txid"),
                seen: seconds(&word(row, "first_seen_at")),
                synced: word(row, "updated_at"),
                peer: get(&raw, "peer").cloned().unwrap_or(Value::Null),
                now: raw,
            }
        })
        .collect())
}

/// A channel another wallet of the book funded: that wallet recorded the
/// transaction's fee, which the node cannot see. Every channel the transaction
/// opened bears an equal share, whichever of the book's nodes it belongs to.
fn funded_elsewhere(
    conn: &Connection,
    connection: &ConnectionRef,
    txid: &str,
) -> Result<Option<(i64, Option<i64>)>> {
    let found = rows(
        conn,
        "SELECT MAX(fee) AS fee, MIN(fee) AS least, MIN(occurred_at) AS at,
             (SELECT COUNT(DISTINCT wallet_id||' '||channel_id) FROM lightning_node_records
              WHERE profile_id=?1 AND record_type='channel_cost' AND tag='open' AND txid=?2) AS channels
         FROM transactions
         WHERE profile_id=?1 AND external_id=?2 AND direction='outbound' AND fee>0
           AND COALESCE(excluded,0)=0",
        params![py_str(&connection.profile_id), txid],
    )?;
    // Several wallets of the book may have recorded the one transaction, each
    // with its whole fee. Where they disagree the fee is not known.
    let agreed = |row: &&Value| int(row, "fee") > 0 && int(row, "fee") == int(row, "least");
    Ok(found.first().filter(agreed).map(|row| {
        let share = int(row, "fee") / int(row, "channels").max(1);
        (share, seconds(&word(row, "at")))
    }))
}

/// The node's own funds in channels over time, when its rows reproduce the
/// balance the node itself reported at the last sync.
struct Funds {
    /// (time, signed change), in time order.
    changes: Vec<(i64, i64)>,
}

impl Funds {
    fn new(
        conn: &Connection,
        connection: &ConnectionRef,
        records: &[Record],
    ) -> Result<Option<Self>> {
        let mut changes = Vec::new();
        for record in records.iter().filter(|r| r.kind == "channel_funds") {
            let Some(at) = record.at else {
                return Ok(None);
            };
            changes.push((at, record.amount));
        }
        for row in rows(
            conn,
            "SELECT occurred_at,direction,amount,fee FROM transactions
             WHERE profile_id=? AND wallet_id=?
               AND kind IN ('lnd_invoice','lnd_pay','cln_invoice','cln_pay','routing_income')",
            params![py_str(&connection.profile_id), py_str(&connection.id)],
        )? {
            let Some(at) = seconds(&word(&row, "occurred_at")) else {
                return Ok(None);
            };
            let amount = int(&row, "amount");
            changes.push((
                at,
                if word(&row, "direction") == "inbound" {
                    amount
                } else {
                    -amount - int(&row, "fee")
                },
            ));
        }
        changes.sort_unstable();
        let reported = records.iter().find(|r| r.kind == "node_funds");
        let channels = records.iter().filter(|r| r.kind == "channel_state").count();
        // LND rounds each channel's balance down to a whole satoshi.
        let rounding = 1_000 * (channels as i64 + 1);
        let total: i64 = changes.iter().map(|(_, change)| change).sum();
        Ok(reported
            .filter(|reported| (reported.amount - total).abs() <= rounding)
            .map(|_| Self { changes }))
    }

    /// Balance times seconds, and the seconds, over the part of `[from, to)`
    /// since the node first held anything.
    fn exposure(&self, from: i64, to: i64) -> Option<(i128, i64)> {
        let from = from.max(self.changes.first()?.0);
        let (mut balance, mut since, mut total) = (0i128, from, 0i128);
        for &(at, change) in &self.changes {
            if at > since && since < to {
                total += balance * i128::from(at.min(to) - since);
                since = at.min(to);
            }
            balance += i128::from(change);
        }
        total += balance * i128::from((to - since).max(0));
        (to > from && total > 0).then_some((total, to - from))
    }
}

/// Routing fees on the owner's own payments: every payment's fee less what
/// the node paid to rebalance itself.
fn payment_fees(
    conn: &Connection,
    connection: &ConnectionRef,
    period: &Period,
    total: &Fees,
    synced_at: i64,
) -> Result<i64> {
    let paid: i64 = rows(
        conn,
        "SELECT occurred_at,fee FROM transactions
         WHERE profile_id=? AND wallet_id=? AND kind IN ('lnd_pay','cln_pay') AND fee>0",
        params![py_str(&connection.profile_id), py_str(&connection.id)],
    )?
    .iter()
    .filter(|row| match seconds(&word(row, "occurred_at")) {
        Some(at) => period.counts(at, synced_at),
        None => period.first.is_none() && period.last.is_none(),
    })
    .map(|row| int(row, "fee"))
    .sum();
    Ok((paid - total.rebalance).max(0))
}

/// `value / scale` as a decimal with two places, rounded half away from zero.
fn percent(value: i128, scale: i128) -> String {
    let hundredths = (value.abs() * 200 + scale) / (scale * 2);
    let sign = if value < 0 && hundredths != 0 {
        "-"
    } else {
        ""
    };
    format!("{sign}{}.{:02}", hundredths / 100, hundredths % 100)
}

/// The fees over calendar steps, every step of the range included.
fn series(from: i64, end: i64, days: &BTreeMap<i64, Fees>) -> Value {
    // `end` is the range's last moment.
    let first = from.div_euclid(DAY);
    let last = end.div_euclid(DAY).max(first);
    let step = Step::over(last - first + 1);
    let mut steps: BTreeMap<i64, Fees> = BTreeMap::new();
    for day in first..=last {
        let fees = steps.entry(step.first(day)).or_default();
        if let Some(on) = days.get(&day) {
            fees.add(on);
        }
    }
    let rows = steps
        .iter()
        .map(|(day, fees)| {
            let mut fields = vec![("start", iso(day * DAY))];
            fields.extend(fees.fields());
            dict(fields)
        })
        .collect();
    dict([("step", s(step.name())), ("rows", Value::List(rows))])
}

/// A channel at the node's last sync. A node stops listing a channel as open
/// when its close begins, and as closed only once that is settled on chain:
/// a state the last sync did not write again belongs to a closing channel. Core
/// Lightning lists it and says so itself.
#[derive(Clone, Copy, PartialEq)]
enum State {
    Open,
    Closing,
    Closed,
}

impl State {
    fn of(row: &Record, last: &Record) -> Self {
        match row.status.as_str() {
            "closed" => Self::Closed,
            "closing" => Self::Closing,
            _ if row.synced != last.synced => Self::Closing,
            _ => Self::Open,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Closing => "closing",
            Self::Closed => "closed",
        }
    }
}

/// The node at its last sync, whatever range the report covers. What can be
/// sent and received counts the channels whose peer was connected, and is
/// null where the node does not say it for every open channel.
fn now(last: &Record, states: &[&Record]) -> Value {
    let open: Vec<&Record> = (states.iter().copied())
        .filter(|state| State::of(state, last) == State::Open)
        .collect();
    let connected = |state: &Record| truthy(value(&state.now, "active"));
    let total = |key: &str| {
        let known = |state: &&Record| matches!(value(&state.now, key), Value::Int(_));
        if !open.iter().all(known) {
            return Value::Null;
        }
        msat(
            open.iter()
                .filter(|state| connected(state))
                .map(|state| int(&state.now, key))
                .sum(),
        )
    };
    dict([
        ("inChannelsMsat", msat(last.amount)),
        ("onchainMsat", value(&last.now, "onchain").clone()),
        ("sendMsat", total("send")),
        ("receiveMsat", total("receive")),
        ("openChannels", Value::from(open.len())),
        (
            "connectedChannels",
            Value::from(open.iter().filter(|state| connected(state)).count()),
        ),
    ])
}

pub fn report(conn: &Connection, args: &Value) -> Result<Value> {
    let connection = resolve_connection(conn, args)?;
    let period = Period::new(args)?;
    let records = records(conn, &connection)?;
    let last = records.iter().find(|r| r.kind == "node_funds");
    let mut payload = dict([
        (
            "connection",
            dict([
                ("id", connection.id.clone()),
                ("label", connection.label.clone()),
                ("kind", s(connection.kind.as_str())),
            ]),
        ),
        ("syncedAt", last.and_then(|r| r.at).map_or(Value::Null, iso)),
    ]);
    let Some((last, synced_at)) = last.and_then(|r| Some((r, r.at?))) else {
        // Never synced, or last synced by a build that stored none of this.
        for key in ["period", "summary", "now", "series"] {
            kassiber_envelope::set(&mut payload, key, Value::Null);
        }
        kassiber_envelope::set(&mut payload, "channels", Value::List(Vec::new()));
        return Ok(payload);
    };
    let states: Vec<&Record> = records
        .iter()
        .filter(|r| r.kind == "channel_state")
        .collect();
    let mut known: BTreeMap<&str, &str> = BTreeMap::new();
    for state in &states {
        known.insert(&state.channel, &state.channel);
        if !state.account.is_empty() {
            known.insert(&state.account, &state.channel);
        }
    }
    let mut fees: BTreeMap<&str, Fees> = BTreeMap::new();
    let mut days: BTreeMap<i64, Fees> = BTreeMap::new();
    let mut first = synced_at;
    for record in &records {
        let id = if record.channel.is_empty() {
            &record.account
        } else {
            &record.channel
        };
        // The empty key collects what no listed channel explains.
        let slot = known.get(id.as_str()).copied().unwrap_or_default();
        let (mut at, mut cost, mut is_known) = (record.at, record.fee, record.known);
        if record.kind == "channel_cost" && record.tag == "open" && !is_known {
            if let Some((fee, seen)) = funded_elsewhere(conn, &connection, &record.txid)? {
                (at, cost, is_known) = (seen, fee, true);
            }
        }
        if let Some(at) = at.filter(|_| record.kind != "node_funds") {
            first = first.min(at);
        }
        let inside = match at {
            Some(at) => period.counts(at, synced_at),
            // An undated fee was paid before a sync first saw it.
            None => (period.first).is_none_or(|day| record.seen.is_none_or(|at| at >= day * DAY)),
        };
        if !inside {
            continue;
        }
        let mut own = Fees::default();
        match record.kind.as_str() {
            "forward_day" => own.routing = cost,
            "rebalance_day" => own.rebalance = cost,
            "channel_cost" if is_known => own.onchain = cost,
            "channel_cost" => own.unknown = 1,
            _ => continue,
        }
        fees.entry(slot).or_default().add(&own);
        if let Some(at) = at {
            days.entry(at.div_euclid(DAY)).or_default().add(&own);
        }
    }
    let mut total = Fees::default();
    for fees in fees.values() {
        total.add(fees);
    }
    // The first day is the day of the node's first record, not its start.
    let to = period
        .last
        .map_or(synced_at, |day| ((day + 1) * DAY).min(synced_at));
    // A range before the node's first record is all zeros, and still a range.
    let from = match period.first {
        Some(day) if first < to => (day * DAY).max(first),
        Some(day) => day * DAY,
        None => first.min(to - 1),
    };
    let mut summary = total.fields();
    summary.push((
        "paymentFeesMsat",
        msat(payment_fees(conn, &connection, &period, &total, synced_at)?),
    ));
    let exposure =
        Funds::new(conn, &connection, &records)?.and_then(|funds| funds.exposure(from, to));
    summary.push((
        "averageFundsMsat",
        exposure.map_or(Value::Null, |(e, time)| {
            Value::Int((e / i128::from(time)).into())
        }),
    ));
    let rate = exposure
        .filter(|(_, time)| total.unknown == 0 && *time >= SHORTEST_RATE)
        .map(|(e, _)| percent(i128::from(total.result()) * YEAR * 100, e));
    summary.push(("yearlyRatePercent", rate.map_or(Value::Null, s)));
    let moves = |state: &Record, key: &str| match State::of(state, last) {
        State::Open => value(&state.now, key).clone(),
        _ => Value::Null,
    };
    let channel = |state: &Record, fees: Fees| {
        let mut fields = vec![
            ("id", s(state.channel.as_str())),
            ("shortChannelId", s(state.account.as_str())),
            ("peer", state.peer.clone()),
            ("capacitySat", msat(state.amount / 1000)),
            (
                "openedBy",
                match state.tag.as_str() {
                    "local" => s("you"),
                    "remote" => s("peer"),
                    _ => Value::Null,
                },
            ),
            ("openedAt", state.at.map_or(Value::Null, iso)),
            ("state", s(State::of(state, last).name())),
            // What it could move at the last sync; null unless it is open.
            ("sendMsat", moves(state, "send")),
            ("receiveMsat", moves(state, "receive")),
            ("connected", moves(state, "active")),
        ];
        fields.extend(fees.fields());
        dict(fields)
    };
    // Nothing is known of days after the last sync: that is no zero.
    let known = period.first.is_none_or(|day| day * DAY <= synced_at);
    let (covered, summary, series) = if known {
        // `to` is the first moment after the range.
        let end = if to == synced_at { to } else { to - 1 };
        (
            dict([("start", iso(from)), ("end", iso(end))]),
            dict(summary),
            series(from, end, &days),
        )
    } else {
        (Value::Null, Value::Null, Value::Null)
    };
    let channels: Vec<Value> = states
        .iter()
        .map(|state| {
            let fees = fees
                .get(state.channel.as_str())
                .copied()
                .unwrap_or_default();
            channel(state, fees)
        })
        .collect();
    let other = fees.get("").copied().unwrap_or_default();
    for (key, value) in [
        ("period", covered),
        ("summary", summary),
        ("now", now(last, &states)),
        ("series", series),
        ("channels", Value::List(channels)),
        ("unattributed", dict(other.fields())),
    ] {
        kassiber_envelope::set(&mut payload, key, value);
    }
    Ok(payload)
}

/// Satoshis with their millisatoshi digits, as `1501` msat is `1.501`.
fn sat(value: &Value) -> String {
    let n = match value {
        Value::Int(n) => i64::try_from(n.clone()).unwrap_or_default(),
        _ => 0,
    };
    let sign = if n < 0 { "-" } else { "" };
    let n = n.unsigned_abs();
    format!("{sign}{}.{:03}", n / 1000, n % 1000)
}

/// One line per channel, then what no channel explains and the total. Peer
/// names stay out: the file is made to be passed on
/// (docs/reference/lightning-opsec.md).
pub fn export_csv(conn: &Connection, args: &Value, path: &Path) -> Result<Value> {
    let report = report(conn, args)?;
    let summary = value(&report, "summary");
    if matches!(summary, Value::Null) {
        return Err(
            AppError::new("lightning_result_unavailable", unavailable(&report))
                .with_hint("Sync the wallet, then export again."),
        );
    }
    const FEES: [&str; 4] = [
        "routingIncomeMsat",
        "rebalanceFeesMsat",
        "onchainFeesMsat",
        "resultMsat",
    ];
    let mut lines = vec![
        "channel,opened_by,opened_at,closed,capacity_sat,routing_income_sat,rebalance_fees_sat,onchain_fees_sat,result_sat,unknown_onchain_fees"
            .to_owned(),
    ];
    let line = |name: String, about: [String; 4], row: &Value| {
        let mut cells = vec![name];
        cells.extend(about);
        cells.extend(FEES.map(|key| sat(value(row, key))));
        cells.push(py_str(value(row, "unknownOnchainFees")));
        cells.join(",")
    };
    let Value::List(channels) = value(&report, "channels") else {
        unreachable!("the report lists its channels")
    };
    for row in channels {
        let short = word(row, "shortChannelId");
        let name = if short.is_empty() {
            word(row, "id")
        } else {
            short
        };
        let about = [
            word(row, "openedBy"),
            word(row, "openedAt"),
            if word(row, "state") == "closed" {
                "yes"
            } else {
                "no"
            }
            .to_owned(),
            py_str(value(row, "capacitySat")),
        ];
        lines.push(line(name, about, row));
    }
    lines.push(line(
        "unattributed".into(),
        Default::default(),
        value(&report, "unattributed"),
    ));
    lines.push(line("total".into(), Default::default(), summary));
    let content = lines.join("\r\n") + "\r\n";
    kassiber_store::layout::write_report_csv(path, content.as_bytes())
        .map_err(|error| crate::export::export_write_failed(error, &path.to_string_lossy()))?;
    Ok(dict([
        ("file", s(path.to_string_lossy().into_owned())),
        ("rows", Value::from(lines.len() - 1)),
        ("period", value(&report, "period").clone()),
    ]))
}

/// Why the report states no result.
fn unavailable(report: &Value) -> String {
    let synced = word(report, "syncedAt");
    match synced.get(..10) {
        Some(day) => format!("Last synced on {day}, before this range: nothing is known of it yet."),
        // Core Lightning keeps the fees in its bookkeeper; without it, or
        // while another read fails, no sync is complete.
        None if word(value(report, "connection"), "kind") == "coreln" => {
            "No complete sync of this node yet. Its result needs Core Lightning's bookkeeper plugin."
                .into()
        }
        None => "This node has not been synced yet.".into(),
    }
}

/// The command line's reading of the report.
pub fn render(report: &Value) -> String {
    let title = format!(
        "Lightning result - {}",
        word(value(report, "connection"), "label")
    );
    let mut lines = vec![
        title.clone(),
        "=".repeat(title.chars().count()),
        String::new(),
    ];
    let summary = value(report, "summary");
    if matches!(summary, Value::Null) {
        lines.push(unavailable(report));
        return lines.join("\n");
    }
    let period = value(report, "period");
    let day = |key: &str| word(period, key).chars().take(10).collect::<String>();
    lines.push(format!("{} to {} (UTC), in sat", day("start"), day("end")));
    lines.push(String::new());
    let mut row = |label: &str, value: String| lines.push(format!("{label:<24}{value:>18}"));
    let less = |key: &str| match sat(value(summary, key)) {
        zero if zero == "0.000" => zero,
        paid => format!("-{paid}"),
    };
    row(
        "Routing fees earned",
        sat(value(summary, "routingIncomeMsat")),
    );
    row("Rebalancing", less("rebalanceFeesMsat"));
    row("Channel mining fees", less("onchainFeesMsat"));
    row("Result", sat(value(summary, "resultMsat")));
    if !matches!(value(summary, "averageFundsMsat"), Value::Null) {
        row(
            "Average in channels",
            sat(value(summary, "averageFundsMsat")),
        );
    }
    if let Value::Str(_) = value(summary, "yearlyRatePercent") {
        row(
            "Per year",
            format!("{} %", word(summary, "yearlyRatePercent")),
        );
    }
    row(
        "Own payments, not counted",
        sat(value(summary, "paymentFeesMsat")),
    );
    let now = value(report, "now");
    for (label, key) in [
        ("In channels now", "inChannelsMsat"),
        ("On chain now", "onchainMsat"),
        ("Can send now", "sendMsat"),
        ("Can receive now", "receiveMsat"),
    ] {
        if !matches!(value(now, key), Value::Null) {
            row(label, sat(value(now, key)));
        }
    }
    let unknown = int(summary, "unknownOnchainFees");
    if unknown > 0 {
        lines.push(String::new());
        lines.push(format!(
            "{unknown} mining fee(s) the node has no record of are not included."
        ));
    }
    lines.push(String::new());
    lines.push(format!(
        "{:<20}{:<8}{:<11}{:>14}{:>14}{:>14}{:>14}",
        "Channel", "State", "Opened by", "Earned", "Rebalancing", "Mining", "Result"
    ));
    let mut channel = |name: String, state: &str, by: String, row: &Value| {
        let cells = [
            "routingIncomeMsat",
            "rebalanceFeesMsat",
            "onchainFeesMsat",
            "resultMsat",
        ]
        .map(|key| format!("{:>14}", sat(value(row, key))));
        lines.push(format!("{name:<20}{state:<8}{by:<11}{}", cells.concat()));
    };
    if let Value::List(rows) = value(report, "channels") {
        for row in rows {
            channel(
                word(row, "shortChannelId"),
                &word(row, "state"),
                word(row, "openedBy"),
                row,
            );
        }
    }
    let other = value(report, "unattributed");
    if ["routingIncomeMsat", "rebalanceFeesMsat", "onchainFeesMsat"]
        .iter()
        .any(|key| int(other, key) != 0)
    {
        channel("no single channel".into(), "", String::new(), other);
    }
    lines.join("\n")
}

pub(crate) fn utf8_error(line: &PyStr) -> AppError {
    let points: Vec<_> = line.code_points().collect();
    let start = points
        .iter()
        .position(|c| (0xd800..=0xdfff).contains(c))
        .expect("surrogate");
    let end = start
        + points[start..]
            .iter()
            .take_while(|c| (0xd800..=0xdfff).contains(*c))
            .count();
    let message = if end == start + 1 {
        format!("'utf-8' codec can't encode character '\\u{:04x}' in position {start}: surrogates not allowed", points[start])
    } else {
        format!(
            "'utf-8' codec can't encode characters in position {start}-{}: surrogates not allowed",
            end - 1
        )
    };
    AppError::new("internal_error", message)
}
