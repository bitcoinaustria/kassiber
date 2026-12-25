//! Follows the coins of one sent payment forward: did they come back to a
//! wallet of the book, do they still sit where they went, or did they move on?
//!
//! Planning is local and names the server. Applying asks only that server,
//! for the outputs in question and their spends. The answer is a finding for
//! the owner: a way back proves no ownership of what lies in between, and
//! nothing is booked from it.
use super::super::routing::{backend_timeout, py_text};
use super::super::*;
use super::apply::{save, transaction};
use super::legs::*;
use super::reader::{Budget, Reader};
use kassiber_custody::components::review;
use kassiber_setup::networks;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

const HOPS: i64 = 3;
const MAX_HOPS: i64 = 6;
const MAX_TRANSACTIONS: usize = 30;
const MAX_REQUESTS: i64 = 100;
const DEADLINE: Duration = Duration::from_secs(20);
/// More outputs than this are somebody's payout to many people.
const MAX_BRANCHES: usize = 6;
/// An address used more often belongs to a service, not to a wallet.
const MAX_ADDRESS_HISTORY: usize = 40;

/// Transaction and output number.
type Point = (String, u32);

fn unavailable(reason: &str, message: &str) -> AppError {
    AppError::new("follow_unavailable", message).with_details(dict([("reason", s(reason))]))
}

struct Payment {
    id: String,
    txid: String,
    network: String,
    sats: i64,
}

fn payment(conn: &Connection, profile: &str, id: &str) -> Result<(Payment, Value)> {
    let row = first(
        conn,
        "SELECT t.id,t.direction,t.asset,t.amount,t.fee,t.amount_includes_fee,t.external_id,t.external_id_kind,
                t.raw_json,w.kind AS wallet_kind,w.config_json
         FROM transactions t JOIN wallets w ON w.id=t.wallet_id WHERE t.profile_id=? AND t.id=?",
        [profile, id],
    )?
    .ok_or_else(|| AppError::new("not_found", "Transaction not found"))?;
    if field(&row, "direction") != &s("outbound") {
        return Err(invalid("Only a sent payment can be followed"));
    }
    let scope = review::matching_scope(&to_serde(&row));
    let Some((chain, network, txid, asset)) = scope else {
        return Err(unavailable(
            "no_transaction_id",
            "This payment names no transaction on the blockchain",
        ));
    };
    if chain != "bitcoin" || asset != "BTC" || txid.bytes().all(|b| b == b'0') {
        return Err(unavailable(
            "no_transaction_id",
            "Only a Bitcoin payment on the blockchain can be followed",
        ));
    }
    let number = |key: &str| match field(&row, key) {
        Value::Int(n) => i64::try_from(n.clone()).unwrap_or(0),
        _ => 0,
    };
    let amount = kassiber_pydecimal::RowAmounts::from_row(
        "outbound",
        i128::from(number("amount")),
        i128::from(number("fee").max(0)),
        number("amount_includes_fee") == 1,
    )
    .principal as i64;
    if amount <= 0 || amount % 1000 != 0 {
        return Err(unavailable(
            "unclear_amount",
            "This payment has no amount in whole sats",
        ));
    }
    let found = Payment {
        id: py_text(field(&row, "id")),
        txid,
        network,
        sats: amount / 1000,
    };
    Ok((found, row))
}

/// The server this wallet syncs from, and no other. A payment from a wallet
/// without one, such as an exchange account, uses a server the book's other
/// wallets sync from, or else its default. The plan names it either way.
fn server(
    conn: &Connection,
    profile: &str,
    row: &Value,
    network: &str,
    instance: &Value,
) -> Result<(Value, bool)> {
    let selection = |row: &Value| {
        crate::freshness::sources::onchain_backend_selection(
            &py_text(field(row, "wallet_kind")),
            &string_or_none(field(row, "config_json")).unwrap_or_default(),
        )
    };
    let default = first(
        conn,
        "SELECT value FROM settings WHERE key='default_backend'",
        [],
    )?
    .and_then(|row| string_or_none(field(&row, "value")));
    let (names, own) = match selection(row) {
        Some(name) => (vec![name], true),
        None => {
            let mut names = Vec::new();
            for row in crate::publication::row::rows(
                conn,
                "SELECT kind AS wallet_kind,config_json FROM wallets WHERE profile_id=? ORDER BY label,id",
                [profile],
            )? {
                names.extend(selection(&row));
            }
            names.push(String::new());
            (names, false)
        }
    };
    for name in names {
        let Some(name) = Some(name).filter(|n| !n.is_empty()).or(default.clone()) else {
            continue;
        };
        let Ok(backend) = super::get_db_backend(conn, &name) else {
            continue;
        };
        // Two private chains look alike, so an assigned server has to match.
        let assigned = field(&backend, "chain_instance_id");
        if truthy(assigned) && !py_eq(assigned, instance) {
            continue;
        }
        let kind = py_text(field(&backend, "kind"));
        let place = string_or_none(field(&backend, "network")).unwrap_or_default();
        if ["esplora", "electrum", "bitcoinrpc"].contains(&kind.as_str())
            && py_eq(field(&backend, "chain"), &s("bitcoin"))
            && super::network_of("bitcoin", &place).is_ok_and(|n| n == network)
        {
            return Ok((backend, own));
        }
    }
    Err(unavailable(
        "no_server",
        "No configured Bitcoin server can look this up",
    ))
}

/// The host as the owner knows it, never credentials or a path.
fn host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let place = rest.split(['/', '?', '#']).next().unwrap_or_default();
    place.rsplit('@').next().unwrap_or_default().to_owned()
}

fn prepare(conn: &Connection, profile: &str, args: &Value) -> Result<(Value, Value, Payment)> {
    let id = py_text(&Value::Str(text_value(
        field(args, "transaction"),
        "transaction",
        128,
    )?));
    let hops = get(args, "max_hops")
        .cloned()
        .unwrap_or(Value::Int(HOPS.into()));
    if !super::bounded(&hops, MAX_HOPS) {
        return Err(invalid(&format!(
            "max_hops must be between 1 and {MAX_HOPS}"
        )));
    }
    let (payment, row) = payment(conn, profile, &id)?;
    if super::genesis("bitcoin", &payment.network).is_none() {
        return Err(unavailable(
            "network",
            "This network has no built-in identity to check a server against",
        ));
    }
    let network = s(payment.network.as_str());
    // The payment names its network, and the server has to prove the same one.
    // That is enough for a public network, also in a book that never confirmed
    // its own. Private ones all look alike.
    let bound = field(&networks::resolve(conn, profile)?, "state") == &s("bound");
    let instance = if bound || payment.network == "regtest" {
        let domain =
            networks::require_chain_domain(conn, profile, "bitcoin", &network, None, "follow")?;
        field(&domain, "chain_instance_id").clone()
    } else {
        Value::Null
    };
    let (backend, own) = server(conn, profile, &row, &payment.network, &instance)?;
    let mut plan = dict([
        ("transaction_id", s(payment.id.as_str())),
        ("txid", s(payment.txid.as_str())),
        ("network", network),
        ("amount_sat", int(payment.sats)),
        ("max_hops", hops),
        (
            "server",
            dict([
                ("name", field(&backend, "name").clone()),
                ("kind", field(&backend, "kind").clone()),
                ("host", s(host(&py_text(field(&backend, "url"))).as_str())),
                ("wallet_syncs_here", Value::Bool(own)),
            ]),
        ),
        (
            "effects",
            dict([
                ("egresses", Value::Bool(true)),
                ("max_transactions", int(MAX_TRANSACTIONS as i64)),
                ("max_requests", int(MAX_REQUESTS)),
            ]),
        ),
    ]);
    // A configuration change invalidates consent without exposing secrets.
    let plan_id = digest(&Value::List(vec![
        s(profile),
        plan.clone(),
        field(&backend, "updated_at").clone(),
        super::routing_identity(&backend)?,
    ]))?;
    set(&mut plan, "plan_id", s(plan_id.as_str()));
    Ok((plan, backend, payment))
}

/// What a lookup would ask, and what the last one that looked as far found.
pub(in super::super) fn plan(conn: &Connection, profile: &str, args: &Value) -> Result<Value> {
    arguments(args, &["transaction", "max_hops"], &["transaction"])?;
    let (mut plan, _, payment) = prepare(conn, profile, args)?;
    let last = remembered(conn, profile, &payment, field(&plan, "max_hops"))?;
    set(&mut plan, "last", last.unwrap_or(Value::Null));
    Ok(plan)
}

/// The plan if it is still the reviewed one. Local.
pub(in super::super) fn check(conn: &Connection, profile: &str, args: &Value) -> Result<()> {
    let allowed = ["transaction", "max_hops", "plan_id"];
    arguments(args, &allowed, &["transaction", "plan_id"])?;
    reviewed(conn, profile, args).map(|_| ())
}

fn reviewed(conn: &Connection, profile: &str, args: &Value) -> Result<(Value, Value, Payment)> {
    let found = prepare(conn, profile, args)?;
    if field(&found.0, "plan_id") != field(args, "plan_id") {
        return Err(stale(
            "The payment or the server changed. Review it again before looking it up",
        ));
    }
    Ok(found)
}

/// Asks the server of the reviewed plan. `progress` hears how many
/// transactions were read. The runtime can stop it between two requests.
pub(in super::super) fn apply(
    conn: &Connection,
    profile: &str,
    args: &Value,
    sources: &mut dyn Sources,
    runtime: &dyn Runtime,
    progress: &dyn Fn(usize),
) -> Result<Value> {
    check(conn, profile, args)?;
    let (plan, mut backend, payment) = reviewed(conn, profile, args)?;

    let Value::Int(hops) = field(&plan, "max_hops") else {
        unreachable!("validated hops")
    };
    let hops = usize::try_from(hops.clone()).unwrap_or(1);
    let book = Book::read(conn, profile)?;
    let timeout = backend_timeout(&backend)?.min(8);
    set(&mut backend, "timeout", int(timeout));
    let mut reader = Reader::new(backend.clone(), runtime)?;
    reader.budget = Budget::new(MAX_REQUESTS);
    reader.budget.deadline = Instant::now() + DEADLINE;
    let mut trail = Trail {
        reader: &mut reader,
        book: &book,
        payment: &payment,
        hops,
        progress,
        seen: BTreeMap::new(),
        spent: BTreeMap::new(),
    };
    let walked = trail.walk();
    let requests = trail.reader.budget.count;
    let (seen, spent) = (trail.seen, trail.spent);
    // Revoke the request-local grant before any local write.
    reader.revoke();
    let start = walked?;
    let mut found = evaluate(&payment, &book, &start, &seen, &spent);
    // An answer the server owed is no answer to keep.
    let settled = field(&found, "status") != &s("unknown");
    atomic(conn, || {
        reviewed(conn, profile, args)?;
        going(runtime)?;
        let observed = sources.now();
        let source = py_text(field(&backend, "name"));
        for (txid, seen) in &seen {
            let mut status = seen.status.clone();
            if settled && *txid == payment.txid {
                set(&mut status, TRAIL, trail_note(hops, &spent));
            }
            save(
                conn,
                (profile, "bitcoin", &payment.network, txid),
                (&seen.raw, &status),
                (&source, &observed),
            )?;
        }
        Ok(())
    })?;
    set(&mut found, "transaction_id", s(payment.id.as_str()));
    set(&mut found, "sent_sat", int(payment.sats));
    set(&mut found, "max_hops", field(&plan, "max_hops").clone());
    set(&mut found, "furthest_hops", int(MAX_HOPS));
    set(&mut found, "server", field(&plan, "server").clone());
    set(&mut found, "request_count", int(requests));
    Ok(found)
}

/// Kept with the observation of the payment: how far a lookup went and where
/// each output it followed ended. The rest is read from the observations.
const TRAIL: &str = "follow";

fn trail_note(hops: usize, spent: &BTreeMap<Point, Spend>) -> Value {
    let list = spent.iter().map(|((txid, n), spend)| {
        let (key, value) = match spend {
            Spend::Unspent => ("unspent", Value::Bool(true)),
            Spend::By(by) => ("by", s(by.as_str())),
            Spend::Stopped(reason) => ("stopped", s(*reason)),
        };
        dict([
            ("txid", s(txid.as_str())),
            ("vout", int((*n).into())),
            (key, value),
        ])
    });
    dict([
        ("max_hops", int(hops as i64)),
        ("ends", Value::List(list.collect())),
    ])
}

/// The last lookup of this payment that went at least as far, judged by what
/// the book knows today. None if any of its observations is gone.
fn remembered(
    conn: &Connection,
    profile: &str,
    payment: &Payment,
    hops: &Value,
) -> Result<Option<Value>> {
    let read = |txid: &str| -> Result<Option<(Value, Value, Value)>> {
        let row = first(
            conn,
            "SELECT payload_json,status_json,observed_at FROM chain_analysis_observations
             WHERE profile_id=? AND chain='bitcoin' AND network=? AND txid=?",
            [profile, &payment.network, txid],
        )?;
        let Some(row) = row else { return Ok(None) };
        let load =
            |key: &str| kassiber_pytext::loads(&py_text(field(&row, key))).unwrap_or(Value::Null);
        let (raw, status) = (load("payload_json"), load("status_json"));
        Ok(Some((raw, status, field(&row, "observed_at").clone())))
    };
    let Some((_, status, at)) = read(&payment.txid)? else {
        return Ok(None);
    };
    let trail = field(&status, TRAIL);
    let (Value::Int(went), Value::Int(wanted), Value::List(ends)) =
        (field(trail, "max_hops"), hops, field(trail, "ends"))
    else {
        return Ok(None);
    };
    if went < wanted {
        return Ok(None);
    }
    let mut spent = BTreeMap::new();
    for end in ends {
        let n = int_or_none(field(end, "vout")).and_then(|n| u32::try_from(n).ok());
        let (Some(txid), Some(n)) = (string_or_none(field(end, "txid")), n) else {
            return Ok(None);
        };
        let reason = string_or_none(field(end, "stopped"));
        let spend = if field(end, "unspent") == &Value::Bool(true) {
            Spend::Unspent
        } else if let Some(by) = string_or_none(field(end, "by")) {
            Spend::By(by)
        } else if let Some(reason) = REASONS.iter().find(|r| reason.as_deref() == Some(**r)) {
            Spend::Stopped(reason)
        } else {
            return Ok(None);
        };
        spent.insert((txid, n), spend);
    }
    let book = Book::read(conn, profile)?;
    let mut seen = BTreeMap::new();
    let mut wanted = vec![payment.txid.clone()];
    wanted.extend(spent.values().filter_map(|spend| match spend {
        Spend::By(txid) => Some(txid.clone()),
        _ => None,
    }));
    for txid in wanted {
        let Some((raw, status, _)) = read(&txid)? else {
            return Ok(None);
        };
        seen.insert(txid.clone(), Seen::new(&book, &txid, raw, status));
    }
    let known = |(txid, n): &Point| {
        let tx: Option<&Seen> = seen.get(txid);
        tx.is_some_and(|tx| (*n as usize) < tx.outputs.len())
    };
    if !spent.keys().all(known) {
        return Ok(None);
    }
    let Ok(start) = start(payment, &book, &seen) else {
        return Ok(None);
    };
    // Another payment of the same transaction can have left this answer.
    let covered = |n: &u32| spent.contains_key(&(payment.txid.clone(), *n));
    if !start.iter().all(covered) {
        return Ok(None);
    }
    let mut found = evaluate(payment, &book, &start, &seen, &spent);
    set(&mut found, "transaction_id", s(payment.id.as_str()));
    set(&mut found, "sent_sat", int(payment.sats));
    set(&mut found, "max_hops", Value::Int(went.clone()));
    set(&mut found, "furthest_hops", int(MAX_HOPS));
    set(&mut found, "looked_up_at", at);
    Ok(Some(found))
}

struct Receipt {
    id: String,
    wallet: String,
    at: String,
    sats: i64,
}

/// What the book knows without asking: its receipts by transaction, and the
/// scripts that are certainly its own.
struct Book {
    receipts: BTreeMap<String, Vec<Receipt>>,
    scripts: BTreeSet<String>,
}

impl Book {
    fn read(conn: &Connection, profile: &str) -> Result<Self> {
        let mut receipts = BTreeMap::<String, Vec<Receipt>>::new();
        let mut query = conn
            .prepare(
                "SELECT lower(t.external_id),t.id,w.label,t.occurred_at,t.amount FROM transactions t
                 JOIN wallets w ON w.id=t.wallet_id WHERE t.profile_id=? AND t.direction='inbound'
                 AND upper(t.asset)='BTC' AND t.excluded=0 AND length(t.external_id)=64 ORDER BY t.id",
            )
            .map_err(database_error)?;
        let mut rows = query.query([profile]).map_err(database_error)?;
        while let Some(row) = rows.next().map_err(database_error)? {
            let read = || -> kassiber_store::rusqlite::Result<_> {
                let receipt = Receipt {
                    id: row.get(1)?,
                    wallet: row.get(2)?,
                    at: row.get(3)?,
                    sats: row.get::<_, i64>(4)? / 1000,
                };
                Ok((row.get::<_, String>(0)?, receipt))
            };
            let (txid, receipt) = read().map_err(database_error)?;
            receipts.entry(txid).or_default().push(receipt);
        }
        let mut scripts = BTreeSet::new();
        let mut query = conn
            .prepare(
                "SELECT lower(script_pubkey) FROM wallet_utxos WHERE profile_id=?1 AND chain='bitcoin' AND script_pubkey IS NOT NULL
                 UNION SELECT lower(own.value) FROM transactions t,
                    (SELECT '$' AS layer UNION ALL SELECT '$.tx' UNION ALL SELECT '$.ownership_graph') l,
                    json_each(CASE WHEN json_valid(t.raw_json) THEN t.raw_json END,l.layer||'.observer_owned_scripts') own
                 WHERE t.profile_id=?1 AND instr(t.raw_json,'observer_owned_scripts')>0 AND own.type='text'",
            )
            .map_err(database_error)?;
        for script in query
            .query_map([profile], |row| row.get::<_, String>(0))
            .map_err(database_error)?
        {
            scripts.insert(script.map_err(database_error)?);
        }
        Ok(Self { receipts, scripts })
    }
}

#[derive(Clone)]
struct Output {
    script: String,
    sats: i64,
}

struct Seen {
    raw: Value,
    status: Value,
    inputs: Vec<Point>,
    outputs: Vec<Output>,
    /// Outputs worth following, or why nobody can tell which those are.
    onward: std::result::Result<Vec<u32>, &'static str>,
}

/// Why a way was not followed any further.
const REASONS: [&str; 6] = [
    "hops",
    "many_people",
    "busy_address",
    "unclear",
    "budget",
    "unavailable",
];

#[derive(Clone, Debug, PartialEq)]
enum Spend {
    Unspent,
    By(String),
    /// Not looked at any further, and why.
    Stopped(&'static str),
}

fn legs(raw: &Value) -> (Vec<Point>, Vec<Output>) {
    let list = |key: &str| match field(raw, key) {
        Value::List(items) => items.clone(),
        _ => vec![],
    };
    let inputs = list("vin")
        .iter()
        .filter_map(|input| {
            let n = int_or_none(field(input, "vout"))?;
            Some((py_text(field(input, "txid")), u32::try_from(n).ok()?))
        })
        .collect();
    let mut outputs: Vec<_> = list("vout")
        .iter()
        .map(|output| {
            let n = int_or_none(field(output, "n")).and_then(|n| u32::try_from(n).ok());
            let sats = output_value_sats(output).and_then(|v| i64::try_from(v).ok());
            let output = Output {
                script: string_or_none(&output_script(output))
                    .unwrap_or_default()
                    .to_ascii_lowercase(),
                sats: sats.unwrap_or(0),
            };
            (n, output)
        })
        .collect();
    outputs.sort_by_key(|(n, _)| *n);
    (inputs, outputs.into_iter().map(|(_, o)| o).collect())
}

/// Several parties mixing equal amounts on purpose.
fn mixes(inputs: usize, outputs: &[Output]) -> bool {
    let mut equal = BTreeMap::<i64, usize>::new();
    for output in outputs {
        *equal.entry(output.sats).or_default() += 1;
    }
    inputs >= 3 && equal.values().any(|&n| n >= 3)
}

impl Book {
    /// The outputs of a transaction that belong to the book. A wallet from a
    /// file has no scripts, so its receipt names the output by its amount.
    /// None when a receipt fits no output, or one of several alike.
    fn owned(&self, txid: &str, outputs: &[Output]) -> Option<BTreeSet<u32>> {
        let numbered = || (0u32..).zip(outputs);
        let mut owned: BTreeSet<u32> = numbered()
            .filter(|(_, o)| self.scripts.contains(&o.script))
            .map(|(n, _)| n)
            .collect();
        let receipts = self.receipts.get(txid).map_or(&[][..], Vec::as_slice);
        let sum = |set: &BTreeSet<u32>| set.iter().map(|&n| outputs[n as usize].sats).sum::<i64>();
        let received: i64 = receipts.iter().map(|r| r.sats).sum();
        if sum(&owned) == received {
            return Some(owned);
        }
        // Receipts whose output is not known by its script, by amount.
        let mut open = BTreeMap::<i64, usize>::new();
        for receipt in receipts {
            *open.entry(receipt.sats).or_default() += 1;
        }
        for &n in &owned {
            if let Some(count) = open.get_mut(&outputs[n as usize].sats) {
                *count = count.saturating_sub(1);
            }
        }
        for (sats, count) in open.into_iter().filter(|(_, count)| *count > 0) {
            let fits: Vec<u32> = numbered()
                .filter(|(n, o)| !owned.contains(n) && o.sats == sats)
                .map(|(n, _)| n)
                .collect();
            if fits.len() != count {
                return None;
            }
            owned.extend(fits);
        }
        (sum(&owned) == received).then_some(owned)
    }
}

struct Trail<'a, 'r> {
    reader: &'a mut Reader<'r>,
    book: &'a Book,
    payment: &'a Payment,
    hops: usize,
    progress: &'a dyn Fn(usize),
    seen: BTreeMap<String, Seen>,
    spent: BTreeMap<Point, Spend>,
}

/// Whether nobody asked to stop.
fn going(runtime: &dyn Runtime) -> Result<()> {
    if runtime.cancelled() {
        return Err(AppError::new("follow_cancelled", "The lookup was stopped"));
    }
    Ok(())
}

/// These end the lookup instead of one way.
fn fatal(error: &AppError) -> bool {
    ["network_egress_disabled", "follow_cancelled"].contains(&error.code.as_str())
}

impl Seen {
    fn new(book: &Book, txid: &str, raw: Value, status: Value) -> Self {
        let (inputs, outputs) = legs(&raw);
        let onward = match book.owned(txid, &outputs) {
            None => Err("unclear"),
            Some(_) if mixes(inputs.len(), &outputs) => Err("many_people"),
            Some(owned) => {
                let list: Vec<u32> = (0u32..)
                    .zip(&outputs)
                    .filter(|(n, o)| o.sats > 0 && !owned.contains(n))
                    .map(|(n, _)| n)
                    .collect();
                if list.len() <= MAX_BRANCHES {
                    Ok(list)
                } else {
                    Err("many_people")
                }
            }
        };
        Self {
            raw,
            status,
            inputs,
            outputs,
            onward,
        }
    }
}

impl Trail<'_, '_> {
    /// Reads the payment and what became of its outputs. Returns the outputs
    /// that make up the payment.
    fn walk(&mut self) -> Result<Vec<u32>> {
        going(self.reader.runtime())?;
        self.connect()?;
        let source = self.payment.txid.clone();
        self.read(&source).map_err(|error| {
            if fatal(&error) {
                return error;
            }
            unreachable_server()
        })?;
        let start = start(self.payment, self.book, &self.seen)?;
        let mut open: Vec<Point> = start.iter().map(|&n| (source.clone(), n)).collect();
        for hop in 1..=self.hops + 1 {
            let mut next = BTreeSet::new();
            for point in open {
                let spend = self.spend(&point, hop > self.hops)?;
                if let Spend::By(txid) = &spend {
                    next.insert(txid.clone());
                }
                self.spent.insert(point, spend);
            }
            open = vec![];
            for txid in next {
                for &n in self.seen[&txid].onward.iter().flatten() {
                    let point = (txid.clone(), n);
                    if !self.spent.contains_key(&point) {
                        open.push(point);
                    }
                }
            }
            if open.is_empty() {
                break;
            }
        }
        Ok(start)
    }

    fn connect(&mut self) -> Result<()> {
        let offline = |error: AppError| {
            if fatal(&error) {
                error
            } else {
                unreachable_server()
            }
        };
        if self.reader.kind == "electrum" {
            // The version handshake is a real protocol request.
            self.reader.budget.request(self.reader.runtime())?;
            self.reader.connect_electrum().map_err(offline)?;
        }
        let expected = super::genesis("bitcoin", &self.payment.network).unwrap_or_default();
        let answered = self.reader.genesis().map_err(offline)?;
        if !py_eq(&answered, &s(expected)) {
            return Err(AppError::new(
                "backend_network_mismatch",
                "Backend genesis does not match the selected network",
            ));
        }
        if self.reader.kind == "bitcoinrpc" {
            let index = Value::List(vec![s("txospenderindex")]);
            let ready = self.reader.rpc("getindexinfo", index).is_ok_and(|found| {
                field(field(&found, "txospenderindex"), "synced") == &Value::Bool(true)
            });
            if !ready {
                return Err(unavailable(
                    "spender_index",
                    "This Bitcoin Core node cannot say where coins were spent",
                )
                .with_hint("Bitcoin Core 31 and later can with txospenderindex=1."));
            }
        }
        Ok(())
    }

    fn read(&mut self, txid: &str) -> Result<()> {
        if self.seen.contains_key(txid) {
            return Ok(());
        }
        if self.seen.len() >= MAX_TRANSACTIONS {
            return Err(AppError::new("acquisition_budget", "Too many transactions"));
        }
        going(self.reader.runtime())?;
        let (raw, status) = transaction(self.reader, txid, "bitcoin")?;
        let seen = Seen::new(self.book, txid, raw, status);
        self.seen.insert(txid.to_owned(), seen);
        (self.progress)(self.seen.len());
        Ok(())
    }

    /// Where one output went. `last`: only whether it moved, unless it came back.
    fn spend(&mut self, point: &Point, last: bool) -> Result<Spend> {
        going(self.reader.runtime())?;
        let found = match self.spender(point, last) {
            Ok(found) => found,
            Err(error) if fatal(&error) => return Err(error),
            Err(_) => return Ok(Spend::Stopped("unavailable")),
        };
        let Spend::By(txid) = &found else {
            return Ok(found);
        };
        if last && !self.book.receipts.contains_key(txid) {
            return Ok(Spend::Stopped("hops"));
        }
        if let Err(error) = self.read(txid) {
            return match error.code.as_str() {
                _ if fatal(&error) => Err(error),
                "acquisition_budget" => Ok(Spend::Stopped("budget")),
                _ => Ok(Spend::Stopped("unavailable")),
            };
        }
        // The server's claim has to show in the transaction itself.
        if self.seen[txid].inputs.contains(point) {
            Ok(found)
        } else {
            Ok(Spend::Stopped("unavailable"))
        }
    }

    fn spender(&mut self, (txid, n): &Point, last: bool) -> Result<Spend> {
        let malformed = || AppError::new("invalid_observation", "Invalid spent-output response");
        let by = |value: &Value| {
            is_txid(value)
                .then(|| Spend::By(py_text(value)))
                .ok_or_else(malformed)
        };
        match self.reader.kind.as_str() {
            "bitcoinrpc" => {
                let point = dict([("txid", s(txid.as_str())), ("vout", int((*n).into()))]);
                let options = dict([("mempool_only", Value::Bool(false))]);
                let args = Value::List(vec![Value::List(vec![point]), options]);
                let rows = self.reader.rpc("gettxspendingprevout", args)?;
                let Value::List(rows) = rows else {
                    return Err(malformed());
                };
                let [row] = &rows[..] else {
                    return Err(malformed());
                };
                match field(row, "spendingtxid") {
                    Value::Null => Ok(Spend::Unspent),
                    found => by(found),
                }
            }
            "electrum" => self.history(txid, *n, last),
            _ => {
                let row = self
                    .reader
                    .get(&format!("/tx/{txid}/outspend/{n}"), false)?;
                match field(&row, "spent") {
                    Value::Bool(false) => Ok(Spend::Unspent),
                    Value::Bool(true) => by(field(&row, "txid")),
                    _ => Err(malformed()),
                }
            }
        }
    }

    /// Electrum has no index of spends, but it lists what touched an address.
    fn history(&mut self, txid: &str, n: u32, last: bool) -> Result<Spend> {
        let script = self.seen[txid].outputs[n as usize].script.clone();
        let hash = script_hash(&script)
            .ok_or_else(|| AppError::new("invalid_observation", "Invalid output script"))?;
        let args = Value::List(vec![s(hash.as_str())]);
        let list = self
            .reader
            .electrum("blockchain.scripthash.get_history", args)?;
        let Value::List(list) = list else {
            return Err(AppError::new(
                "invalid_observation",
                "Invalid address history",
            ));
        };
        if list.len() > MAX_ADDRESS_HISTORY {
            return Ok(Spend::Stopped("busy_address"));
        }
        let mut others: Vec<String> = list
            .iter()
            .map(|row| field(row, "tx_hash"))
            .filter(|id| is_txid(id))
            .map(py_text)
            .filter(|id| id != txid)
            .collect();
        // What the book knows, or this walk has read already, costs least.
        others
            .sort_by_key(|id| !(self.seen.contains_key(id) || self.book.receipts.contains_key(id)));
        let point = (txid.to_owned(), n);
        let mut unread = None;
        for other in others {
            // Looking only whether it moved is not worth reading strangers.
            if last && !self.seen.contains_key(&other) && !self.book.receipts.contains_key(&other) {
                unread = Some(Spend::Stopped("hops"));
                continue;
            }
            match self.read(&other) {
                Ok(()) if self.seen[&other].inputs.contains(&point) => return Ok(Spend::By(other)),
                Ok(()) => {}
                Err(error) if error.code == "acquisition_budget" => {
                    return Ok(Spend::Stopped("budget"))
                }
                Err(error) => return Err(error),
            }
        }
        Ok(unread.unwrap_or(Spend::Unspent))
    }
}

/// Which outputs of its transaction are the payment. An exchange pays many
/// people in one, so without a clear answer nobody else is followed.
fn start(payment: &Payment, book: &Book, seen: &BTreeMap<String, Seen>) -> Result<Vec<u32>> {
    let seen = &seen[&payment.txid];
    // An output of the same amount can be a receipt of a wallet from a file.
    let owned = book.owned(&payment.txid, &seen.outputs);
    let receipts = book.receipts.get(&payment.txid);
    let received = receipts.is_some_and(|r| r.iter().any(|r| r.sats == payment.sats));
    let exact: Vec<u32> = (0u32..)
        .zip(&seen.outputs)
        .filter(|(n, o)| {
            o.sats == payment.sats
                && !book.scripts.contains(&o.script)
                && owned.as_ref().map_or(!received, |own| !own.contains(n))
        })
        .map(|(n, _)| n)
        .collect();
    if let [only] = exact[..] {
        return Ok(vec![only]);
    }
    let others = seen.onward.clone().unwrap_or_default();
    let sum: i64 = others.iter().map(|&n| seen.outputs[n as usize].sats).sum();
    if sum == payment.sats {
        return Ok(others);
    }
    Err(unavailable(
        "unclear_output",
        "The transaction does not say which of its outputs this payment is",
    ))
}

fn unreachable_server() -> AppError {
    AppError::new("follow_unreachable", "The server did not answer")
}

fn script_hash(script: &str) -> Option<String> {
    use bitcoin::hashes::{sha256, Hash};
    let bytes: Vec<u8> = bitcoin::hex::FromHex::from_hex(script).ok()?;
    if bytes.is_empty() {
        return None;
    }
    let mut hash = sha256::Hash::hash(&bytes).to_byte_array();
    hash.reverse();
    Some(hash.iter().map(|b| format!("{b:02x}")).collect())
}

/// Adds up where the payment is now. While coins stay among themselves every
/// sat is known. Once others join them, an amount is only the most it can be.
fn evaluate(
    payment: &Payment,
    book: &Book,
    start: &[u32],
    seen: &BTreeMap<String, Seen>,
    spent: &BTreeMap<Point, Spend>,
) -> Value {
    struct Coin {
        sats: i64,
        hops: usize,
        /// Other people's or other wallets' coins were added on the way.
        mixed: bool,
    }
    let mut coins = BTreeMap::<Point, Coin>::new();
    for &n in start {
        let sats = seen[&payment.txid].outputs[n as usize].sats;
        coins.insert(
            (payment.txid.clone(), n),
            Coin {
                sats,
                hops: 0,
                mixed: false,
            },
        );
    }
    // Each transaction that spends them, once everything it spends is known.
    let mut waiting: BTreeSet<&String> = spent
        .values()
        .filter_map(|spend| match spend {
            Spend::By(txid) => Some(txid),
            _ => None,
        })
        .collect();
    let mut returned = vec![];
    let mut fees = Some(0i64);
    let mut stopped = BTreeMap::<&str, i64>::new();
    let mut exact = true;
    while let Some(&txid) = waiting.iter().find(|&&txid| {
        let ready = |point: &Point| coins.contains_key(point) || !spent.contains_key(point);
        seen[txid].inputs.iter().all(ready)
    }) {
        waiting.remove(txid);
        let tx = &seen[txid];
        let ours: Vec<&Coin> = tx.inputs.iter().filter_map(|p| coins.get(p)).collect();
        let brought: i64 = ours.iter().map(|c| c.sats).sum();
        let mixed = ours.len() != tx.inputs.len() || ours.iter().any(|c| c.mixed);
        let hops = ours.iter().map(|c| c.hops).max().unwrap_or(0) + 1;
        if mixed {
            fees = None;
        } else {
            let left: i64 = tx.outputs.iter().map(|o| o.sats).sum();
            fees = fees.map(|sum| sum + (brought - left).max(0));
        }
        let most = |sats: i64| if mixed { sats.min(brought) } else { sats };
        for receipt in book.receipts.get(txid).into_iter().flatten() {
            exact &= !mixed;
            returned.push((receipt, most(receipt.sats), hops, mixed));
        }
        match &tx.onward {
            Ok(list) => {
                for &n in list {
                    let sats = most(tx.outputs[n as usize].sats);
                    coins.insert((txid.clone(), n), Coin { sats, hops, mixed });
                }
            }
            Err(reason) => {
                let back: i64 = book
                    .receipts
                    .get(txid)
                    .into_iter()
                    .flatten()
                    .map(|r| r.sats)
                    .sum();
                *stopped.entry(reason).or_default() += (brought - back).max(0);
                fees = None;
            }
        }
    }
    let mut resting = vec![];
    for (point, coin) in &coins {
        match spent.get(point) {
            Some(Spend::By(_)) => {}
            Some(Spend::Unspent) => resting.push((point, coin)),
            Some(Spend::Stopped(reason)) => *stopped.entry(reason).or_default() += coin.sats,
            None => *stopped.entry("hops").or_default() += coin.sats,
        }
    }
    // The missing wallet, address by address: every stop on a way that ended
    // in the book or where the coins still are. One stop alone would leave
    // the way before it open.
    let mut stops = BTreeSet::<&Point>::new();
    loop {
        let found = stops.len();
        for (point, coin) in coins.iter().filter(|(_, coin)| !coin.mixed) {
            let leads = match spent.get(point) {
                Some(Spend::Unspent) => true,
                Some(Spend::By(txid)) => {
                    book.receipts.contains_key(txid) || stops.iter().any(|p| p.0 == *txid)
                }
                _ => false,
            };
            if leads && coin.sats > 0 {
                stops.insert(point);
            }
        }
        if stops.len() == found {
            break;
        }
    }
    let address = |(txid, n): &Point| {
        let script = &seen[txid].outputs[*n as usize].script;
        crate::key_exposure::address_for_script(script, &payment.network)
    };
    let addresses: BTreeSet<String> = stops.iter().filter_map(|point| address(point)).collect();
    let unclear = ["unavailable", "budget", "unclear"];
    let status = if !returned.is_empty() {
        "returned"
    } else if !resting.is_empty() {
        "resting"
    } else if stopped.keys().all(|reason| unclear.contains(reason)) {
        "unknown"
    } else {
        "moved_on"
    };
    // One receipt that is the whole payment less the fees on the way.
    let whole = exact && returned.len() == 1 && resting.is_empty() && stopped.is_empty();
    let sats = |list: &mut dyn Iterator<Item = i64>| int(list.sum::<i64>().min(payment.sats));
    dict([
        ("status", s(status)),
        ("returned_sat", sats(&mut returned.iter().map(|r| r.1))),
        (
            "resting_sat",
            sats(&mut resting.iter().map(|(_, c)| c.sats)),
        ),
        ("moved_on_sat", sats(&mut stopped.values().copied())),
        ("fee_sat", fees.map_or(Value::Null, int)),
        ("whole", Value::Bool(whole)),
        (
            "addresses",
            Value::List(addresses.iter().map(|a| s(a.as_str())).collect()),
        ),
        (
            "returned",
            Value::List(
                returned
                    .iter()
                    .map(|(receipt, amount, hops, mixed)| {
                        dict([
                            ("id", s(receipt.id.as_str())),
                            ("account", s(receipt.wallet.as_str())),
                            ("occurredAt", s(receipt.at.as_str())),
                            ("amountSat", int(*amount)),
                            ("hops", int(*hops as i64)),
                            ("mixed", Value::Bool(*mixed)),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "resting",
            Value::List(
                resting
                    .iter()
                    .map(|(point, coin)| {
                        dict([
                            (
                                "address",
                                address(point).map_or(Value::Null, |a| s(a.as_str())),
                            ),
                            ("amountSat", int(coin.sats)),
                            ("hops", int(coin.hops as i64)),
                            ("mixed", Value::Bool(coin.mixed)),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "stopped",
            Value::List(stopped.keys().map(|reason| s(*reason)).collect()),
        ),
    ])
}

#[cfg(test)]
mod tests;
