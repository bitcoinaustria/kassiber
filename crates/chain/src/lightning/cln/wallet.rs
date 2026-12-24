//! `sync_core_lightning_wallet`'s read side: `fetch_core_lightning_snapshot`
//! (every allowed method through the curated allowlists) and
//! `snapshot_records`, the narrow rows Kassiber persists. Raw RPC payloads
//! never leave this module; preimages, bolt11 strings, routes and onion
//! failures are dropped by the per-resource allowlists at the boundary.
use super::*;

const PEER_CHANNEL: &[&str] = &[
    "peer_id",
    "peer_alias",
    "alias",
    "peer_connected",
    "private",
    "is_private",
    "channel_id",
    "short_channel_id",
    "state",
    "status",
    "total_msat",
    "amount_msat",
    "funding_msat",
    "to_us_msat",
    "spendable_msat",
    "receivable_msat",
    "our_amount_msat",
    "their_amount_msat",
    "opener",
    "funder",
    "fee_base_msat",
    "fee_proportional_millionths",
    "opened_at",
    "closed_at",
    "funding",
    "funding_txid",
    "funding_outnum",
    "funding_outpoint",
];
const FORWARD: &[&str] = &[
    "in_channel",
    "out_channel",
    "fee_msat",
    "in_msat",
    "out_msat",
    "status",
    "received_time",
    "resolved_time",
];
const PAY: &[&str] = &[
    "payment_hash",
    "amount_msat",
    "amount_sent_msat",
    "status",
    "created_at",
    "completed_at",
    "destination",
    "rebalance",
];
const INVOICE: &[&str] = &[
    "label",
    "payment_hash",
    "amount_msat",
    "amount_received_msat",
    "status",
    "paid_at",
    "created_at",
    "description",
];
const INCOME: &[&str] = &[
    "account",
    "tag",
    "credit_msat",
    "debit_msat",
    "currency",
    "timestamp",
    "payment_id",
    "description",
    "txid",
];
const BALANCE_ACCOUNT: &[&str] = &["account", "peer_id", "balances", "account_closed"];
/// The reads the Lightning result rests on. Without one of them its rows are
/// left as the last complete sync wrote them: a missing answer is not a zero.
const RESULT_READS: [ClnMethod; 5] = [
    ClnMethod::ListPeerChannels,
    ClnMethod::ListForwards,
    ClnMethod::ListPays,
    ClnMethod::ListIncome,
    ClnMethod::ListAccountEvents,
];
/// `listclosedchannels`, which a node keeps after `listpeerchannels` forgot
/// the channel. Its peer id is not read.
const CLOSED_CHANNEL: &[&str] = &[
    "channel_id",
    "short_channel_id",
    "alias",
    "opener",
    "private",
    "total_msat",
    "funding_txid",
];
const ACCOUNT_EVENT: &[&str] = &[
    "account",
    "type",
    "tag",
    "txid",
    "outpoint",
    "timestamp",
    "credit_msat",
    "debit_msat",
];

/// `CoreLightningSnapshot` as the wallet sync reads it.
pub struct WalletSnapshot {
    pub node_id: PyStr,
    pub node_alias: PyStr,
    pub network: PyStr,
    channels: Vec<Value>,
    forwards: Vec<Value>,
    pays: Vec<Value>,
    invoices: Vec<Value>,
    income: Vec<Value>,
    balances: Vec<Value>,
    account_events: Vec<Value>,
    closed_channels: Vec<Value>,
    /// `errors`: each optional method that failed, with its message.
    pub errors: Vec<(String, String)>,
}

/// `_pick`: the allowlisted keys present in the row, in allowlist order.
fn pick(row: &Value, keys: &[&str]) -> Value {
    dict(
        keys.iter()
            .filter_map(|key| get(row, key).map(|value| (*key, value.clone()))),
    )
}

/// `_sanitize_peer_channel`.
fn peer_channel(row: &Value) -> Value {
    let mut curated = pick(row, PEER_CHANNEL);
    if let Some(funding @ Value::Dict(_)) = get(&curated, "funding").cloned() {
        kassiber_envelope::set(
            &mut curated,
            "funding",
            pick(&funding, &["txid", "funding_txid", "output", "outnum"]),
        );
    }
    curated
}

/// `_sanitize_balance_account`.
fn balance_account(row: &Value) -> Value {
    let mut curated = pick(row, BALANCE_ACCOUNT);
    if let Some(Value::List(entries)) = get(&curated, "balances").cloned() {
        let entries = entries
            .iter()
            .filter(|entry| matches!(entry, Value::Dict(_)))
            .map(|entry| pick(entry, &["balance_msat", "coin_type"]))
            .collect();
        kassiber_envelope::set(&mut curated, "balances", Value::List(entries));
    }
    curated
}

/// `_sanitize_list`.
fn sanitized(payload: Option<&Value>, key: &str, sanitize: impl Fn(&Value) -> Value) -> Vec<Value> {
    payload
        .map(|payload| rows(payload, key).into_iter().map(sanitize).collect())
        .unwrap_or_default()
}

impl ClnReportClient {
    /// `fetch_core_lightning_snapshot`: `getinfo` must answer; every other
    /// method that fails is recorded in `errors` and read as empty. A refused
    /// network action (egress, consent, the overall deadline) stops the read.
    pub fn wallet_snapshot(
        &self,
        consent: Option<&Consent>,
        deadline: Instant,
        mut check: impl FnMut() -> Result<()>,
    ) -> Result<WalletSnapshot> {
        let mut read = |method| {
            check()?;
            self.read(method, consent, deadline)
        };
        let info = read(ClnMethod::GetInfo)?;
        let text_of = |key: &str| stripped(field(&info, key)).unwrap_or_default();
        let (node_id, node_alias, network) = (text_of("id"), text_of("alias"), text_of("network"));
        let mut errors = Vec::new();
        let mut payloads = Vec::new();
        for method in [
            ClnMethod::ListFunds,
            ClnMethod::ListPeerChannels,
            ClnMethod::ListForwards,
            ClnMethod::ListPays,
            ClnMethod::ListInvoices,
            ClnMethod::ListIncome,
            ClnMethod::ListBalances,
            ClnMethod::ListAccountEvents,
        ] {
            payloads.push(match read(method) {
                Ok(payload) => Some(payload),
                Err(error)
                    if ![
                        "interaction_required",
                        "network_egress_disabled",
                        "backend_timeout",
                    ]
                    .contains(&error.code.as_str()) =>
                {
                    errors.push((method.name().to_owned(), error.message));
                    None
                }
                Err(error) => return Err(error),
            });
        }
        // Added in CLN 23.05; an older node only leaves its forgotten
        // channels out of the per-channel list.
        let closed = match read(ClnMethod::ListClosedChannels) {
            Err(error)
                if [
                    "interaction_required",
                    "network_egress_disabled",
                    "backend_timeout",
                ]
                .contains(&error.code.as_str()) =>
            {
                return Err(error)
            }
            closed => closed.ok(),
        };
        // Core Lightning lists a channel's peer by key only. Its name is in
        // the gossip the node already holds; a private channel's peer stays
        // unnamed, and an unanswered lookup leaves the short id.
        let mut channels = sanitized(payloads[1].as_ref(), "channels", peer_channel);
        let mut names: BTreeMap<PyStr, Option<PyStr>> = BTreeMap::new();
        for row in &mut channels {
            if ["private", "is_private"]
                .iter()
                .any(|key| truthy(field(row, key)))
            {
                continue;
            }
            let Some(id) = stripped(field(row, "peer_id")) else {
                continue;
            };
            let name = match names.get(&id) {
                Some(name) => name.clone(),
                None => {
                    let name = match id.as_str().and_then(ClnMethod::list_node).map(&mut read) {
                        Some(Err(error))
                            if [
                                "interaction_required",
                                "network_egress_disabled",
                                "backend_timeout",
                            ]
                            .contains(&error.code.as_str()) =>
                        {
                            return Err(error)
                        }
                        Some(Ok(found)) => rows(&found, "nodes")
                            .first()
                            .and_then(|node| stripped(field(node, "alias"))),
                        _ => None,
                    };
                    names.insert(id, name.clone());
                    name
                }
            };
            if let Some(name) = name {
                kassiber_envelope::set(row, "peer_alias", Value::Str(name));
            }
        }
        check()?;
        self.gate
            .authorize(self.request.clone(), consent.cloned())
            .map_err(|e| e.app_error())?;
        crate::remaining(deadline)?;
        // `listfunds` is read for the node dashboard; the wallet sync keeps
        // none of its rows.
        let [_funds, _channels, forwards, pays, invoices, income, balances, events] =
            <[Option<Value>; 8]>::try_from(payloads).expect("eight methods");
        Ok(WalletSnapshot {
            node_id,
            node_alias,
            network,
            channels,
            forwards: sanitized(forwards.as_ref(), "forwards", |r| pick(r, FORWARD)),
            pays: sanitized(pays.as_ref(), "pays", |r| pick(r, PAY)),
            invoices: sanitized(invoices.as_ref(), "invoices", |r| pick(r, INVOICE)),
            income: sanitized(income.as_ref(), "income_events", |r| pick(r, INCOME)),
            balances: sanitized(balances.as_ref(), "accounts", balance_account),
            account_events: sanitized(events.as_ref(), "events", |r| pick(r, ACCOUNT_EVENT)),
            closed_channels: sanitized(closed.as_ref(), "closedchannels", |r| {
                pick(r, CLOSED_CHANNEL)
            }),
            errors,
        })
    }
}

/// `f"{prefix}{value}"`, keeping any lone surrogate of `value`.
fn concat(prefix: &str, value: &PyStr) -> PyStr {
    let points = prefix.chars().map(u32::from).chain(value.code_points());
    PyStr::from_code_points(points.collect::<Vec<u32>>()).expect("valid points")
}

fn s(text: impl Into<PyStr>) -> Value {
    Value::Str(text.into())
}

fn int(value: BigInt) -> Value {
    Value::Int(value)
}

/// One persistence row, in `snapshot_records`' key order.
#[allow(clippy::too_many_arguments)]
fn record(
    record_type: &str,
    external_id: Value,
    occurred_at: Value,
    account: Value,
    peer_id: Value,
    channel_id: Value,
    direction: &str,
    amount_msat: BigInt,
    fee_msat: BigInt,
    tag: &str,
    status: Value,
    currency: Value,
    payment_hash: Value,
) -> Value {
    dict([
        ("record_type", s(record_type)),
        ("external_id", external_id),
        ("occurred_at", occurred_at),
        ("account", account),
        ("peer_id", peer_id),
        ("channel_id", channel_id),
        ("direction", s(direction)),
        ("amount_msat", int(amount_msat)),
        ("fee_msat", int(fee_msat)),
        ("tag", s(tag)),
        ("status", status),
        ("currency", currency),
        ("payment_hash", payment_hash),
        ("txid", Value::Null),
        ("outpoint", Value::Null),
    ])
}

/// `_normalize_payment_hash`: 32-byte lowercase hex, else `None`.
fn payment_hash(value: &Value) -> Value {
    let Some(text) = stripped(value) else {
        return Value::Null;
    };
    let lowered = lower(&text);
    if lowered.len() == 64 && lowered.bytes().all(|b| b.is_ascii_hexdigit()) {
        s(lowered.as_str())
    } else {
        Value::Null
    }
}

/// `_aggregate_forwards`: settled forwards as one row per (day, out channel).
fn forward_days(snapshot: &WalletSnapshot) -> Result<Vec<Value>> {
    // ((day, out channel), (occurred_at, fee, amount, count)).
    type Bucket = ((PyStr, PyStr), (String, BigInt, BigInt, BigInt));
    let mut buckets: Vec<Bucket> = Vec::new();
    for row in &snapshot.forwards {
        if forward_status(field(row, "status")) != "settled" {
            continue;
        }
        let occurred = timestamp(first(row, &["resolved_time", "received_time"]))?;
        let day: PyStr = if occurred != UNKNOWN_OCCURRED_AT {
            occurred[..10].into()
        } else {
            occurred.as_str().into()
        };
        let channel = stripped(field(row, "out_channel")).unwrap_or_else(|| "unknown".into());
        let key = (day.clone(), channel);
        let index = match buckets.iter().position(|(k, _)| *k == key) {
            Some(index) => index,
            None => {
                let occurred_at = if occurred != UNKNOWN_OCCURRED_AT {
                    format!("{}T00:00:00Z", &occurred[..10])
                } else {
                    occurred
                };
                buckets.push((key, (occurred_at, 0.into(), 0.into(), 0.into())));
                buckets.len() - 1
            }
        };
        let bucket = &mut buckets[index].1;
        bucket.1 += msat(field(row, "fee_msat"))?;
        bucket.2 += msat(field(row, "out_msat"))?;
        bucket.3 += 1;
    }
    buckets.sort_by(|a, b| a.0.cmp(&b.0));
    buckets
        .into_iter()
        .map(|((day, channel), (occurred_at, fee, amount, _count))| {
            Ok(record(
                "forward_day",
                Value::Str(stable_hash(vec![
                    s("fw_day"),
                    Value::Str(day),
                    Value::Str(channel.clone()),
                ])?),
                s(occurred_at.as_str()),
                Value::Str(channel.clone()),
                Value::Null,
                Value::Str(channel),
                "inbound",
                amount,
                fee,
                "routing_fee",
                s("settled"),
                s("bc"),
                Value::Null,
            ))
        })
        .collect()
}

/// `_invoice_record`: a paid invoice with a positive amount.
fn invoice(row: &Value) -> Result<Option<Value>> {
    if stripped(field(row, "status"))
        .as_ref()
        .map(|s| s.is("paid"))
        != Some(true)
    {
        return Ok(None);
    }
    let hash = payment_hash(field(row, "payment_hash"));
    let amount = msat(first(row, &["amount_received_msat", "amount_msat"]))?;
    if amount <= BigInt::from(0) {
        return Ok(None);
    }
    let label = stripped(field(row, "label"));
    let description = stripped(field(row, "description"));
    let external_id = match (&hash, &label) {
        (Value::Str(_), _) => hash.clone(),
        (_, Some(label)) => Value::Str(label.clone()),
        _ => Value::Str(stable_hash(vec![
            s("invoice"),
            field(row, "paid_at").clone(),
        ])?),
    };
    let status = description
        .or(label)
        .map(Value::Str)
        .unwrap_or_else(|| s("paid"));
    Ok(Some(record(
        "invoice",
        external_id,
        s(timestamp(first(row, &["paid_at", "created_at"]))?.as_str()),
        Value::Null,
        Value::Null,
        Value::Null,
        "inbound",
        amount,
        0.into(),
        "invoice",
        status,
        s("bc"),
        hash,
    )))
}

/// `_pay_record`: a completed payment, its routing fee split out.
fn pay(row: &Value) -> Result<Option<Value>> {
    let hash = payment_hash(field(row, "payment_hash"));
    let sent = msat(field(row, "amount_sent_msat"))?;
    let amount = msat(field(row, "amount_msat"))?;
    let fee = (&sent - &amount).max(0.into());
    let status = stripped(field(row, "status"))
        .map(|status| lower(&status))
        .unwrap_or_default();
    if !["complete", "completed", "paid"].contains(&status.as_str()) {
        return Ok(None);
    }
    let external_id = match &hash {
        Value::Str(_) => hash.clone(),
        _ => Value::Str(stable_hash(vec![
            s("pay"),
            field(row, "created_at").clone(),
            int(sent.clone()),
        ])?),
    };
    let tag = if truthy(field(row, "rebalance")) {
        "rebalance"
    } else {
        "payment"
    };
    let principal = if amount != BigInt::from(0) {
        amount
    } else {
        sent
    };
    Ok(Some(record(
        "pay",
        external_id,
        s(timestamp(first(row, &["completed_at", "created_at"]))?.as_str()),
        Value::Null,
        optional_value(stripped(field(row, "destination"))),
        Value::Null,
        "outbound",
        principal,
        fee,
        tag,
        s(status.as_str()),
        s("bc"),
        hash,
    )))
}

/// `_income_invoice_record`: bookkeeper invoice income without an L1 txid.
fn income(row: &Value) -> Result<Option<Value>> {
    let tag = stripped(field(row, "tag"))
        .map(|tag| lower(&tag))
        .unwrap_or_default();
    if tag != "invoice" || stripped(field(row, "txid")).is_some() {
        return Ok(None);
    }
    let credit = msat(field(row, "credit_msat"))?;
    let debit = msat(field(row, "debit_msat"))?;
    let received = &credit - debit;
    if received <= BigInt::from(0) {
        return Ok(None);
    }
    let hash = payment_hash(field(row, "payment_id"));
    let external_id = stable_hash(vec![
        s("income_invoice"),
        field(row, "account").clone(),
        field(row, "timestamp").clone(),
        hash.clone(),
        int(credit),
    ])?;
    let account = optional_value(stripped(field(row, "account")));
    Ok(Some(record(
        "income",
        Value::Str(external_id),
        s(timestamp(field(row, "timestamp"))?.as_str()),
        account.clone(),
        Value::Null,
        account,
        "inbound",
        received,
        0.into(),
        "invoice",
        stripped(field(row, "description"))
            .map(Value::Str)
            .unwrap_or_else(|| s("invoice")),
        stripped(field(row, "currency"))
            .map(Value::Str)
            .unwrap_or_else(|| s("bc")),
        hash,
    )))
}

/// One bookkeeper account's balance, over its currencies.
fn account_total(account: &Value) -> Result<BigInt> {
    let mut total = BigInt::from(0);
    if let Value::List(entries) = field(account, "balances") {
        for entry in entries.iter().filter(|e| matches!(e, Value::Dict(_))) {
            total += msat(field(entry, "balance_msat"))?;
        }
    }
    Ok(total)
}

/// `_balance_snapshot_records`: one row per bookkeeper account and day.
fn balances(snapshot: &WalletSnapshot, synced_at: &str) -> Result<Vec<Value>> {
    let day = synced_at.get(..10).unwrap_or(synced_at);
    let mut records = Vec::new();
    for account in &snapshot.balances {
        let total = account_total(account)?;
        let name = optional_value(stripped(field(account, "account")));
        records.push(record(
            "balance_snapshot",
            Value::Str(stable_hash(vec![s("balance_day"), s(day), name.clone()])?),
            if day.is_empty() {
                s(synced_at)
            } else {
                s(format!("{day}T00:00:00Z").as_str())
            },
            name.clone(),
            Value::Null,
            if truthy(field(account, "peer_id")) {
                name
            } else {
                Value::Null
            },
            "",
            total,
            0.into(),
            "balance",
            s(if truthy(field(account, "account_closed")) {
                "closed"
            } else {
                "open"
            }),
            s(""),
            Value::Null,
        ));
    }
    Ok(records)
}

/// `_channel_record`: one channel-lifecycle txid, never a wallet transaction.
fn channel_record(
    tag: &str,
    txid: &PyStr,
    account: &PyStr,
    amount: BigInt,
    network: &PyStr,
) -> Result<Value> {
    let scope = if network.is("") {
        "{}".to_owned()
    } else {
        // `json.dumps({"chain": ..., "network": ...}, sort_keys=True)`.
        kassiber_pyjson::dumps(
            &dict([
                ("chain", s("bitcoin")),
                ("network", Value::Str(network.clone())),
            ]),
            &kassiber_pyjson::Options::new().sort_keys(true),
        )
        .map_err(|_| AppError::new("internal_error", "Invalid Core Lightning network"))?
    };
    let mut row = record(
        "channel",
        Value::Str(stable_hash(vec![
            s("channel"),
            s(tag),
            Value::Str(txid.clone()),
            Value::Str(account.clone()),
        ])?),
        s(UNKNOWN_OCCURRED_AT),
        Value::Str(account.clone()),
        Value::Null,
        Value::Str(concat("coreln:", account)),
        "",
        amount,
        0.into(),
        tag,
        s(""),
        s("bc"),
        Value::Null,
    );
    kassiber_envelope::set(&mut row, "txid", Value::Str(txid.clone()));
    kassiber_envelope::set(&mut row, "raw_json", s(scope.as_str()));
    Ok(row)
}

/// `_channel_lifecycle_records`: funding and closing txids keyed by
/// (transaction, channel account), from bookkeeper events and open channels.
fn channels(snapshot: &WalletSnapshot) -> Result<Vec<Value>> {
    let network = &snapshot.network;
    let mut opens: BTreeMap<(PyStr, PyStr), BigInt> = BTreeMap::new();
    let mut closes: BTreeMap<(PyStr, PyStr), BigInt> = BTreeMap::new();
    for event in &snapshot.account_events {
        let tag = stripped(field(event, "tag"))
            .map(|tag| lower(&tag))
            .unwrap_or_default();
        let outpoint = stripped(field(event, "outpoint"));
        let txid = stripped(field(event, "txid")).or_else(|| {
            outpoint.as_ref().map(|outpoint| {
                let points: Vec<u32> = outpoint.code_points().collect();
                let end = points
                    .iter()
                    .position(|p| *p == u32::from(':'))
                    .unwrap_or(points.len());
                PyStr::from_code_points(points[..end].to_vec()).expect("valid points")
            })
        });
        let Some(txid) = txid.filter(|t| !t.is("")) else {
            continue;
        };
        let account = stripped(field(event, "account")).unwrap_or_else(|| txid.clone());
        let key = (txid, account);
        if tag == "channel_open" {
            let funded = msat(field(event, "credit_msat"))?.max(0.into());
            *opens.entry(key).or_insert_with(|| 0.into()) += funded;
        } else if tag == "channel_close" {
            let settled = msat(field(event, "debit_msat"))?.max(0.into());
            *closes.entry(key).or_insert_with(|| 0.into()) += settled;
        }
    }
    let mut by_txid: BTreeMap<PyStr, Vec<&Value>> = BTreeMap::new();
    for channel in &snapshot.channels {
        if let Some(outpoint) = funding_point(channel) {
            let points: Vec<u32> = outpoint.code_points().collect();
            let end = points
                .iter()
                .position(|p| *p == u32::from(':'))
                .unwrap_or(points.len());
            let txid = PyStr::from_code_points(points[..end].to_vec()).expect("valid points");
            if !txid.is("") {
                by_txid.entry(txid).or_default().push(channel);
            }
        }
    }
    for (txid, rows) in &by_txid {
        let accounts: Vec<PyStr> = opens
            .keys()
            .filter(|(t, _)| t == txid)
            .map(|(_, account)| account.clone())
            .collect();
        for channel in rows {
            let aliases: Vec<PyStr> = [stripped(field(channel, "channel_id")), short_id(channel)]
                .into_iter()
                .flatten()
                .collect();
            if accounts.iter().any(|account| aliases.contains(account)) {
                continue;
            }
            if rows.len() == 1 && accounts.len() == 1 {
                continue;
            }
            let account = aliases.first().cloned().unwrap_or_else(|| txid.clone());
            opens
                .entry((txid.clone(), account))
                .or_insert_with(|| 0.into());
        }
    }
    let mut records = Vec::new();
    for ((txid, account), amount) in opens {
        records.push(channel_record(
            "channel_open",
            &txid,
            &account,
            amount,
            network,
        )?);
    }
    for ((txid, account), amount) in closes {
        records.push(channel_record(
            "channel_close",
            &txid,
            &account,
            amount,
            network,
        )?);
    }
    Ok(records)
}

/// The rows behind the Lightning result report (`earnings`). The bookkeeper
/// states every mining fee and rebalance fee with the channel that caused it,
/// so nothing is derived here; `wallet` and `external` are the node's
/// on-chain wallet, whose fees are no channel's cost.
fn earning_records(snapshot: &WalletSnapshot, synced_at: &str) -> Result<Vec<Value>> {
    let failed =
        |method: &ClnMethod| (snapshot.errors.iter()).any(|(name, _)| name == method.name());
    if RESULT_READS.iter().any(failed) {
        return Ok(Vec::new());
    }
    let on_channel = |row: &Value| {
        stripped(field(row, "account")).filter(|a| !a.is("wallet") && !a.is("external"))
    };
    let at = |row: &Value| -> Result<Option<String>> {
        let at = timestamp(field(row, "timestamp"))?;
        Ok((at != UNKNOWN_OCCURRED_AT).then_some(at))
    };
    let mut opened: BTreeMap<PyStr, (Option<String>, Option<String>)> = BTreeMap::new();
    let mut records = Vec::new();
    // What each lifecycle event moved into or out of the channel, by kind.
    let mut moved: BTreeMap<(PyStr, &'static str), (Option<String>, BigInt)> = BTreeMap::new();
    for event in &snapshot.account_events {
        let (Some(account), Some(tag)) = (on_channel(event), stripped(field(event, "tag"))) else {
            continue;
        };
        let tag = match tag.as_str() {
            Some("channel_open") => {
                let txid = stripped(field(event, "outpoint")).and_then(|o| {
                    o.as_str()
                        .map(|o| o.split(':').next().unwrap_or(o).to_owned())
                });
                opened.insert(account.clone(), (at(event)?, txid));
                "open"
            }
            Some("pushed" | "leased" | "lease_fee") => "open",
            Some("channel_close") => "close",
            _ => continue,
        };
        let slot = moved
            .entry((account, tag))
            .or_insert_with(|| (None, 0.into()));
        slot.0 = slot.0.take().max(at(event)?);
        slot.1 += msat(field(event, "credit_msat"))? - msat(field(event, "debit_msat"))?;
    }
    for ((channel, tag), (at, amount)) in moved {
        if amount != BigInt::from(0) {
            records.push(earnings::funds(tag, &channel, at, amount)?);
        }
    }
    let mut rebalances = earnings::Days::default();
    let mut paid_open: BTreeSet<(PyStr, String)> = BTreeSet::new();
    for row in &snapshot.income {
        let (Some(account), Some(tag)) = (on_channel(row), stripped(field(row, "tag"))) else {
            continue;
        };
        let paid = msat(field(row, "debit_msat"))? - msat(field(row, "credit_msat"))?;
        if tag.is("rebalance_fee") {
            if let Some(at) = at(row)? {
                rebalances.add(&at, Some(account), 0.into(), paid);
            }
        } else if tag.is("onchain_fee") {
            let txid = stripped(field(row, "txid"))
                .and_then(|t| t.as_str().map(str::to_owned))
                .unwrap_or_default();
            let open = opened
                .get(&account)
                .is_some_and(|(_, funding)| funding.as_ref() == Some(&txid));
            let tag = if open { "open" } else { "close" };
            paid_open.insert((account.clone(), txid.clone()));
            records.push(earnings::cost(tag, &account, &txid, at(row)?, Some(paid))?);
        }
    }
    records.extend(rebalances.rows("rebalance_day")?);
    let mut own = BigInt::from(0);
    let mut listed = BTreeSet::new();
    for (row, forgotten) in (snapshot.channels.iter().map(|row| (row, false)))
        .chain(snapshot.closed_channels.iter().map(|row| (row, true)))
    {
        let Some(channel) = stripped(field(row, "channel_id")) else {
            continue;
        };
        if !listed.insert(channel.clone()) {
            continue;
        }
        let state = channel_state(first(row, &["state", "status"]), &Value::Null);
        let closed = forgotten || CLOSED_STATES.contains(&state);
        let status = match state {
            _ if closed => "closed",
            "pending_close" => "closing",
            _ => "open",
        };
        if !closed {
            own += msat(field(row, "to_us_msat"))?;
        }
        let opener = match stripped(first(row, &["opener", "funder"])) {
            Some(who) if who.is("local") || who.is("LOCAL") => Some(true),
            Some(_) => Some(false),
            None => None,
        };
        // The bookkeeper states the opening fee of every channel its own
        // wallet funded. Without one the node opened it with other coins, or
        // before it kept books: the fee was paid and is not known here.
        if opener == Some(true) && (forgotten || state != "pending_open") {
            let (at, txid) = opened.get(&channel).cloned().unwrap_or_default();
            let txid = txid
                .or_else(|| {
                    stripped(field(row, "funding_txid"))?
                        .as_str()
                        .map(str::to_owned)
                })
                .unwrap_or_default();
            if !paid_open.contains(&(channel.clone(), txid.clone())) {
                records.push(earnings::cost("open", &channel, &txid, at, None)?);
            }
        }
        let peer = stripped(field(row, "peer_alias"))
            .filter(|_| field(row, "private") != &Value::Bool(true));
        let liquidity = match (field(row, "spendable_msat"), field(row, "receivable_msat")) {
            (Value::Null, _) | (_, Value::Null) => None,
            _ if status != "open" => None,
            (send, receive) => Some(earnings::Liquidity {
                send: msat(send)?,
                receive: msat(receive)?,
                active: *field(row, "peer_connected") == Value::Bool(true) && state == "active",
            }),
        };
        records.push(earnings::state(
            &channel,
            short_id(row),
            msat(field(row, "total_msat"))?,
            opener,
            status,
            opened.get(&channel).and_then(|(at, _)| at.clone()),
            peer,
            liquidity,
        )?);
    }
    // The bookkeeper's own `wallet` account: every coin of the node that is
    // in no channel.
    let mut onchain = None;
    for account in &snapshot.balances {
        if stripped(field(account, "account")).is_some_and(|name| name.is("wallet")) {
            onchain = Some(account_total(account)?);
        }
    }
    records.push(earnings::node_funds(synced_at, own, onchain)?);
    Ok(records)
}

/// `snapshot_records`: aggregated forwards, paid invoices, completed pays,
/// invoice-only bookkeeper income, daily balances and channel txids.
pub fn wallet_records(snapshot: &WalletSnapshot, synced_at: &str) -> Result<Vec<Value>> {
    let mut records = forward_days(snapshot)?;
    for row in &snapshot.invoices {
        records.extend(invoice(row)?);
    }
    for row in &snapshot.pays {
        records.extend(pay(row)?);
    }
    for row in &snapshot.income {
        records.extend(income(row)?);
    }
    records.extend(balances(snapshot, synced_at)?);
    records.extend(channels(snapshot)?);
    records.extend(earning_records(snapshot, synced_at)?);
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a node could move at the sync is its own answer, and stays with
    /// the channel only while it is open; an older node that does not state it
    /// leaves it out.
    #[test]
    fn a_channel_keeps_what_the_node_says_it_can_move_now() {
        let rows = |text: &str| match kassiber_pytext::loads(text).unwrap() {
            Value::List(rows) => rows,
            _ => panic!("rows"),
        };
        let channel = |id: &str, state: &str, connected: bool, extra: &str| {
            format!(
                r#"{{"channel_id": "{id}", "state": "{state}", "peer_connected": {connected}, "private": true,
                    "total_msat": 5000, "to_us_msat": 3000{extra}}}"#
            )
        };
        let moves = r#", "spendable_msat": 2900, "receivable_msat": "1800msat""#;
        let mut snapshot = WalletSnapshot {
            node_id: "02".into(),
            node_alias: "node".into(),
            network: "regtest".into(),
            channels: rows(&format!(
                "[{},{},{},{},{}]",
                channel("a", "CHANNELD_NORMAL", true, moves),
                channel("b", "CHANNELD_NORMAL", false, moves),
                channel("c", "ONCHAIN", true, moves),
                channel("d", "CHANNELD_NORMAL", true, ""),
                channel("e", "CLOSINGD_SIGEXCHANGE", true, moves),
            )),
            forwards: Vec::new(),
            pays: Vec::new(),
            invoices: Vec::new(),
            income: Vec::new(),
            balances: rows(
                r#"[{"account": "wallet", "balances": [{"balance_msat": 700}]},
                    {"account": "a", "balances": [{"balance_msat": 3000}]}]"#,
            ),
            account_events: Vec::new(),
            closed_channels: Vec::new(),
            errors: Vec::new(),
        };
        let stored: Vec<_> = earning_records(&snapshot, "2027-02-01T00:00:00Z")
            .unwrap()
            .iter()
            .map(|row| {
                let id = optional_text(field(row, "channel_id"));
                let id = id.map(|id| py_str(&Value::Str(id))).unwrap_or_default();
                let status = optional_text(field(row, "status"));
                let status = status.map(|s| py_str(&Value::Str(s))).unwrap_or_default();
                format!("{id} {status} {}", py_str(field(row, "raw_json")))
            })
            .collect();
        assert_eq!(
            stored,
            [
                r#"a open {"active": true, "receive": 1800, "send": 2900}"#,
                r#"b open {"active": false, "receive": 1800, "send": 2900}"#,
                "c closed {}",
                "d open {}",
                "e closing {}",
                r#"  {"onchain": 700}"#,
            ]
        );

        // A read the result rests on failed: the last complete one stands.
        snapshot.errors = vec![("bkpr-listincome".into(), "timed out".into())];
        assert!(earning_records(&snapshot, "2027-02-01T00:00:00Z")
            .unwrap()
            .is_empty());
        snapshot.errors = vec![("bkpr-listbalances".into(), "timed out".into())];
        assert_eq!(
            earning_records(&snapshot, "2027-02-01T00:00:00Z")
                .unwrap()
                .len(),
            6
        );
    }

    /// The bookkeeper states the opening fee of the channels its own wallet
    /// funded. One this node opened without such a fee was paid for from
    /// elsewhere: unknown, not free. The row is the same whether or not the
    /// account events told which transaction opened the channel.
    #[test]
    fn an_opening_the_bookkeeper_does_not_state_is_unknown() {
        let rows = |text: &str| match kassiber_pytext::loads(text).unwrap() {
            Value::List(rows) => rows,
            _ => panic!("rows"),
        };
        let mut snapshot = WalletSnapshot {
            node_id: "02".into(),
            node_alias: "node".into(),
            network: "regtest".into(),
            channels: rows(
                r#"[{"channel_id": "own", "state": "CHANNELD_NORMAL", "opener": "local", "funding_txid": "t1"},
                    {"channel_id": "elsewhere", "state": "CHANNELD_NORMAL", "opener": "local", "funding_txid": "t2"},
                    {"channel_id": "waiting", "state": "CHANNELD_AWAITING_LOCKIN", "opener": "local", "funding_txid": "t3"},
                    {"channel_id": "theirs", "state": "CHANNELD_NORMAL", "opener": "remote", "funding_txid": "t4"}]"#,
            ),
            forwards: Vec::new(),
            pays: Vec::new(),
            invoices: Vec::new(),
            income: rows(
                r#"[{"account": "own", "tag": "onchain_fee", "txid": "t1", "debit_msat": 155000, "credit_msat": 0, "timestamp": 1800000000}]"#,
            ),
            balances: Vec::new(),
            account_events: rows(
                r#"[{"account": "own", "tag": "channel_open", "outpoint": "t1:0", "credit_msat": 9, "debit_msat": 0, "timestamp": 1800000000}]"#,
            ),
            closed_channels: Vec::new(),
            errors: Vec::new(),
        };
        let costs = |snapshot: &WalletSnapshot| -> Vec<String> {
            earning_records(snapshot, "2027-02-01T00:00:00Z")
                .unwrap()
                .iter()
                .filter(|row| *field(row, "record_type") == s("channel_cost"))
                .map(|row| {
                    let of = |key: &str| py_str(field(row, key));
                    format!("{} {} {}", of("external_id"), of("status"), of("fee_msat"))
                })
                .collect()
        };
        let expected = ["t1:own known 155000", "t2:elsewhere unknown 0"];
        assert_eq!(costs(&snapshot), expected);
        snapshot.account_events.clear();
        assert_eq!(costs(&snapshot), expected);
    }
}
