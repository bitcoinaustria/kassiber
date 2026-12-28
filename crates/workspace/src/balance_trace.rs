//! The computed balance walk of one wallet (`wallets checkpoints trace`, the
//! assistant's `ui.wallets.balance_trace`; docs/reference/balance-checkpoints.md#balance-trace).
//!
//! The book balance a checkpoint is compared with is the sum of the wallet's
//! journal quantity postings, each dated by its own posting time. This read
//! walks those postings and the wallet's rows in time order. A row shows the
//! msat it would move (`boundary_amounts`' wallet movement), the msat the book
//! actually posted for it to this wallet, and what its balance therefore
//! leaves out. A quarantined row may or may not have a posting (a custody
//! hold posts nothing, a price hold keeps the quantity); the trace shows
//! which. The wallet's checkpoints in the window are compared and given the
//! left-out effect up to their time. The whole read is one snapshot. Local
//! read only.
use std::collections::{BTreeMap, HashMap};

use kassiber_envelope::{dict, get, s, AppError};
use kassiber_pyjson::Value;
use kassiber_rates::time;
use kassiber_store::rusqlite::{params, Connection};
use kassiber_wallets::checkpoints;

use crate::Result;

const DEFAULT_LIMIT: usize = 100;
const MAX_LIMIT: usize = 500;
/// Checkpoints the trace compares and lists, newest first.
const MAX_CHECKPOINTS: usize = 50;

fn db(error: kassiber_store::rusqlite::Error) -> AppError {
    kassiber_wallets::database_error(error)
}

fn int(value: i128) -> Value {
    Value::Int(value.into())
}

fn btc(value: i128) -> Value {
    s(checkpoints::format_btc(value))
}

/// The window bounds in UTC microseconds: a date starts at its midnight and
/// ends at its last microsecond; a date-time with an offset is exact.
fn bound(raw: Option<&str>, start: bool) -> Result<Option<i64>> {
    let Some(raw) = raw else { return Ok(None) };
    let end = checkpoints::parse_as_of(raw)?;
    if start && kassiber_pytext::strip(raw).len() == 10 {
        return Ok(Some(end - 86_400_000_000 + 1));
    }
    Ok(Some(end))
}

/// A stored time, or `None` when it is unparseable or the unknown-time
/// placeholder sync stores for a source that reports none.
fn instant(raw: Option<&str>) -> Option<i64> {
    let raw = raw?;
    if kassiber_envelope::occurred_at::is_unknown(raw) {
        return None;
    }
    time::parse(raw)
}

/// The row's signed wallet movement, from the shared boundary arithmetic.
fn movement(direction: &str, amount: i64, fee: i64, includes_fee: bool) -> Result<i128> {
    let amounts = kassiber_custody::components::review::boundary_amounts(&serde_json::json!({
        "amount": amount,
        "fee": fee,
        "direction": direction,
        "amount_includes_fee": includes_fee,
    }))
    .map_err(|error| AppError::new("internal_error", error.to_string()))?;
    let moved: i128 = amounts["wallet_movement_msat"]
        .to_string()
        .parse()
        .map_err(|_| AppError::new("internal_error", "invalid msat amount"))?;
    let outbound = kassiber_pytext::lower(kassiber_pytext::strip(direction)) == "outbound";
    Ok(if outbound { -moved } else { moved })
}

/// Why a row counts or not; every status is matched where totals are kept.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Booked,
    Quarantined,
    Excluded,
    NotBooked,
    /// A posting in this wallet anchored on another wallet's row: a channel
    /// close's channel-wallet leg anchored on the receipt, or a row that
    /// moved wallets before the journals were processed again. Its effect
    /// here is the posting itself.
    PostedViaOtherRow,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Status::Booked => "booked",
            Status::Quarantined => "quarantined",
            Status::Excluded => "excluded",
            Status::NotBooked => "not_booked",
            Status::PostedViaOtherRow => "posted_via_other_wallet_row",
        }
    }
}

struct Row {
    id: String,
    external_id: String,
    occurred_at: String,
    posted_at: Option<i64>,
    /// The walk time: the first posting's time, else the row's own time.
    at: Option<i64>,
    direction: String,
    status: Status,
    /// What the row should move in this wallet: its movement, or 0 when it
    /// is excluded or no longer this wallet's.
    should: i128,
    raw: i128,
    counted: i128,
    quarantine: Option<String>,
    pairs: Vec<(String, String)>,
}

impl Row {
    fn left_out(&self) -> i128 {
        self.should - self.counted
    }
}

/// One step of the walk.
enum Event {
    Row(usize),
    /// A posting no row carries.
    Posting(i128),
}

#[derive(Default, Clone, Copy)]
struct Total {
    count: usize,
    effect: i128,
    counted: i128,
    left_out: i128,
}

impl Total {
    fn add(&mut self, row: &Row) {
        self.count += 1;
        self.effect += row.raw;
        self.counted += row.counted;
        self.left_out += row.left_out();
    }
    fn value(&self) -> Value {
        dict([
            ("count", Value::Int(self.count.into())),
            ("effect_msat", int(self.effect)),
            ("counted_msat", int(self.counted)),
            ("left_out_msat", int(self.left_out)),
        ])
    }
}

/// `trace`: arguments `wallet` (required), `asset` (BTC or LBTC), `start`,
/// `end`, `limit`.
pub fn trace(conn: &Connection, profile: &str, args: &Value) -> Result<Value> {
    walk(conn, profile, args, None)
}

struct Page {
    offset: usize,
    issues_only: bool,
}

/// The desktop needs a page of transactions, without transfer pairs, source
/// identifiers or checkpoint comparisons. Keep amounts exact across JSON.
pub(super) fn activity(conn: &Connection, profile: &str, args: &Value) -> Result<Value> {
    let offset = match get(args, "offset") {
        None => Some(0),
        Some(Value::Int(n)) => usize::try_from(n.clone()).ok(),
        _ => None,
    }
    .ok_or_else(|| AppError::new("validation", "offset must be a non-negative integer"))?;
    let issues_only = match get(args, "issues_only") {
        None => false,
        Some(Value::Bool(b)) => *b,
        _ => return Err(AppError::new("validation", "issues_only must be a boolean")),
    };
    walk(
        conn,
        profile,
        args,
        Some(Page {
            offset,
            issues_only,
        }),
    )
}

fn walk(conn: &Connection, profile: &str, args: &Value, page: Option<Page>) -> Result<Value> {
    // One read snapshot: postings, rows, checkpoints and the input version.
    let _read = if conn.is_autocommit() {
        Some(conn.unchecked_transaction().map_err(db)?)
    } else {
        None
    };
    let text = |key: &str| -> Result<Option<String>> {
        match get(args, key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Str(value)) => Ok(value
                .as_str()
                .map(|v| kassiber_pytext::strip(v).to_owned())
                .filter(|v| !v.is_empty())),
            Some(_) => Err(AppError::new(
                "validation",
                format!("{key} must be a string"),
            )),
        }
    };
    let reference = text("wallet")?
        .ok_or_else(|| AppError::new("validation", "A wallet id or label is required"))?;
    let wallet = kassiber_wallets::resolve(conn, profile, &reference)?;
    let asset = text("asset")?
        .unwrap_or_else(|| "BTC".into())
        .to_ascii_uppercase();
    if !checkpoints::ASSETS.contains(&asset.as_str()) {
        return Err(AppError::new("validation", "asset must be BTC or LBTC"));
    }
    let start = bound(text("start")?.as_deref(), true)?;
    let end = bound(text("end")?.as_deref(), false)?;
    if let (Some(start), Some(end)) = (start, end) {
        if start > end {
            return Err(AppError::new("validation", "start is after end"));
        }
    }
    let windowed = start.is_some() || end.is_some();
    let limit = match get(args, "limit") {
        None | Some(Value::Null) => DEFAULT_LIMIT,
        Some(Value::Int(n)) => usize::try_from(n.clone())
            .ok()
            .filter(|n| (1..=MAX_LIMIT).contains(n))
            .ok_or_else(|| AppError::new("validation", "limit must be between 1 and 500"))?,
        Some(_) => return Err(AppError::new("validation", "limit must be an integer")),
    };

    // The wallet's postings, dated by their own times: per row, and the ones
    // no row carries.
    let mut posted: HashMap<String, (i128, Option<i64>)> = HashMap::new();
    let mut unanchored: Vec<(Option<i64>, i128)> = Vec::new();
    {
        let mut statement = conn
            .prepare(
                "SELECT transaction_id, occurred_at, amount_msat FROM journal_quantity_postings
                 WHERE profile_id=? AND location_kind='wallet' AND location_id=? AND asset=?",
            )
            .map_err(db)?;
        let mut found = statement
            .query(params![profile, wallet.id, asset])
            .map_err(db)?;
        while let Some(row) = found.next().map_err(db)? {
            let transaction: Option<String> = row.get(0).map_err(db)?;
            let at: Option<String> = row.get(1).map_err(db)?;
            let at = instant(at.as_deref());
            let amount = i128::from(row.get::<_, i64>(2).map_err(db)?);
            match transaction {
                Some(id) => {
                    let slot = posted.entry(id).or_insert((0, at));
                    slot.0 += amount;
                    slot.1 = match (slot.1, at) {
                        (Some(a), Some(b)) => Some(a.min(b)),
                        (a, b) => a.or(b),
                    };
                }
                None => unanchored.push((at, amount)),
            }
        }
    }
    // Every current pair review, by leg (effective component membership).
    let mut pairs: HashMap<String, Vec<(String, String)>> = HashMap::new();
    if page.is_none() {
        let workspace: String = conn
            .query_row(
                "SELECT workspace_id FROM profiles WHERE id=?",
                [profile],
                |r| r.get(0),
            )
            .map_err(db)?;
        let text = |value: &Value, key: &str| get(value, key).map(kassiber_envelope::py_str);
        for record in kassiber_transfers::pair_review_records(conn, &workspace, profile)? {
            let (Some(id), Some(out), Some(into)) = (
                text(&record, "id"),
                text(&record, "out_transaction_id"),
                text(&record, "in_transaction_id"),
            ) else {
                continue;
            };
            pairs
                .entry(out.clone())
                .or_default()
                .push((id.clone(), into.clone()));
            pairs.entry(into).or_default().push((id, out));
        }
    }
    // The wallet's rows, and the rows whose postings are here although they
    // now belong to another wallet.
    let mut rows: Vec<Row> = Vec::new();
    {
        let mut statement = conn
            .prepare(&format!(
                "SELECT t.id, COALESCE(t.external_id,''), t.occurred_at, t.direction, t.amount,
                        t.fee, t.amount_includes_fee, t.excluded, q.reason, t.wallet_id
                 FROM transactions t
                 LEFT JOIN journal_quarantines q
                   ON q.transaction_id = t.id AND q.profile_id = t.profile_id
                 WHERE t.profile_id=? AND t.asset=? AND (t.wallet_id=? OR t.id IN
                   (SELECT transaction_id FROM journal_quantity_postings
                    WHERE profile_id=? AND location_kind='wallet' AND location_id=? AND asset=?
                      AND transaction_id IS NOT NULL))
                 ORDER BY {}",
                // Same-time rows keep the source order (docs/reference/tax.md).
                kassiber_store::transaction_order::transaction_order_sql("t", false)
            ))
            .map_err(db)?;
        let mut found = statement
            .query(params![
                profile, asset, wallet.id, profile, wallet.id, asset
            ])
            .map_err(db)?;
        while let Some(row) = found.next().map_err(db)? {
            let id: String = row.get(0).map_err(db)?;
            let occurred_at: Option<String> = row.get(2).map_err(db)?;
            let mut direction: String = row.get(3).map_err(db)?;
            let mut raw = movement(
                &direction,
                row.get(4).map_err(db)?,
                row.get(5).map_err(db)?,
                row.get::<_, i64>(6).map_err(db)? != 0,
            )?;
            let excluded = row.get::<_, i64>(7).map_err(db)? != 0;
            let quarantine: Option<String> = row.get(8).map_err(db)?;
            let here = row.get::<_, String>(9).map_err(db)? == wallet.id;
            let (counted, posted_at) = posted.get(&id).copied().unwrap_or((0, None));
            if !here {
                // The posting here is the book's own attribution to this
                // wallet; the other wallet's row says nothing about it.
                raw = counted;
                direction = if counted < 0 { "outbound" } else { "inbound" }.into();
            }
            let status = if !here {
                Status::PostedViaOtherRow
            } else if excluded {
                Status::Excluded
            } else if quarantine.is_some() {
                Status::Quarantined
            } else if posted.contains_key(&id) {
                Status::Booked
            } else {
                Status::NotBooked
            };
            rows.push(Row {
                at: if posted.contains_key(&id) {
                    posted_at
                } else {
                    instant(occurred_at.as_deref())
                },
                external_id: row.get(1).map_err(db)?,
                occurred_at: occurred_at.unwrap_or_default(),
                posted_at,
                direction,
                status,
                should: if excluded { 0 } else { raw },
                raw,
                counted,
                quarantine,
                pairs: pairs.remove(&id).unwrap_or_default(),
                id,
            });
        }
    }
    // The walk: dated events in time order; undated ones are outside every
    // bounded window and come last otherwise.
    // Equal times keep the rows' source order (the query's order), then the
    // postings no row carries.
    let mut events: Vec<(Option<i64>, (u8, usize), Event)> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| (row.at, (0, index), Event::Row(index)))
        .chain(
            unanchored
                .iter()
                .enumerate()
                .map(|(index, (at, amount))| (*at, (1, index), Event::Posting(*amount))),
        )
        .collect();
    events.sort_by_key(|event| (event.0.is_none(), event.0, event.1));
    let before = |at: Option<i64>| matches!((start, at), (Some(start), Some(at)) if at < start);
    let after = |at: Option<i64>| matches!((end, at), (Some(end), Some(at)) if at > end);
    let inside = |at: Option<i64>| {
        if at.is_none() {
            !windowed
        } else {
            !before(at) && !after(at)
        }
    };

    let (mut book, mut full) = (0i128, 0i128);
    let mut opening = None;
    let mut listed = Vec::new();
    let mut in_window = 0usize;
    let mut issues = 0usize;
    let mut totals: BTreeMap<&'static str, Total> = BTreeMap::new();
    let mut undated = Total::default();
    let mut postings_without_row = 0i128;
    // The left-out effect up to each dated time, for the checkpoints.
    let mut left_out_by_time: Vec<(i64, i128)> = Vec::new();
    let mut left_out_running = 0i128;
    for (at, _, event) in &events {
        if opening.is_none() && !before(*at) {
            opening = Some((book, full));
        }
        let (amount_book, amount_full, row) = match event {
            Event::Row(index) => {
                let row = &rows[*index];
                (row.counted, row.should, Some(row))
            }
            Event::Posting(amount) => (*amount, *amount, None),
        };
        if windowed && at.is_none() {
            // An undated event belongs to no window.
            if let Some(row) = row {
                undated.add(row);
            }
            continue;
        }
        if after(*at) {
            continue;
        }
        book += amount_book;
        full += amount_full;
        if let (None, Some(at), Some(row)) = (&page, at, row) {
            left_out_running += row.left_out();
            left_out_by_time.push((*at, left_out_running));
        }
        if !inside(*at) {
            continue;
        }
        let Some(row) = row else {
            postings_without_row += amount_book;
            continue;
        };
        if row.at.is_none() {
            undated.add(row);
        }
        in_window += 1;
        if let Some(page) = &page {
            // Count over the entire walk. Filtering or skipping a row must
            // never change the balance on a later page.
            let issue = book < 0 || row.left_out() != 0;
            issues += usize::from(issue);
            let position = if page.issues_only { issues } else { in_window };
            if (!page.issues_only || issue) && position > page.offset && listed.len() < limit {
                listed.push(dict([
                    ("transaction_id", s(row.id.as_str())),
                    (
                        "at",
                        match at {
                            Some(us) => s(checkpoints::iso(*us)?),
                            None => Value::Null,
                        },
                    ),
                    ("status", s(row.status.as_str())),
                    ("counted_btc", btc(row.counted)),
                    ("book_balance_btc", btc(book)),
                    (
                        "left_out_btc",
                        if row.left_out() != 0 {
                            btc(row.left_out())
                        } else {
                            Value::Null
                        },
                    ),
                ]));
            }
            continue;
        }
        let total = totals.entry(row.status.as_str()).or_default();
        total.add(row);
        if listed.len() < limit {
            listed.push(dict([
                ("transaction_id", s(row.id.as_str())),
                ("external_id", s(row.external_id.as_str())),
                ("occurred_at", s(row.occurred_at.as_str())),
                (
                    "posted_at",
                    match row.posted_at {
                        Some(us) => s(checkpoints::iso(us)?),
                        None => Value::Null,
                    },
                ),
                ("direction", s(row.direction.as_str())),
                ("status", s(row.status.as_str())),
                (
                    "quarantine_reason",
                    row.quarantine.as_deref().map_or(Value::Null, s),
                ),
                (
                    "pairs",
                    Value::List(
                        row.pairs
                            .iter()
                            .map(|(pair, other)| {
                                dict([
                                    ("pair_id", s(pair.as_str())),
                                    ("counterpart_transaction_id", s(other.as_str())),
                                ])
                            })
                            .collect(),
                    ),
                ),
                ("pair_count", Value::Int(row.pairs.len().into())),
                ("effect_msat", int(row.raw)),
                ("counted_msat", int(row.counted)),
                ("left_out_msat", int(row.left_out())),
                ("book_balance_msat", int(book)),
            ]));
        }
    }
    if page.is_some() {
        return Ok(dict([
            ("wallet_id", s(wallet.id.as_str())),
            ("asset", s(asset.as_str())),
            ("journals", s(checkpoints::journal_status(conn, profile)?)),
            ("rows", Value::List(listed)),
            ("row_count", Value::Int(in_window.into())),
            ("issue_count", Value::Int(issues.into())),
            ("book_balance_btc", btc(book)),
            ("postings_without_row_btc", btc(postings_without_row)),
        ]));
    }
    let opening = opening.unwrap_or((book, full));

    // Checkpoints of the wallet and asset inside the window, newest first and
    // bounded; each compared, with the left-out effect up to its time.
    let mut candidates = checkpoints::stored(conn, profile, Some(&wallet.id))?;
    if let Some(node) = checkpoints::node_checkpoint(conn, profile, &wallet.id)? {
        candidates.push(node);
    }
    candidates.extend(
        crate::overview::chain_checkpoints(conn, profile)?
            .into_iter()
            .filter(|c| c.wallet_id == wallet.id),
    );
    let mut candidates: Vec<(i64, checkpoints::Checkpoint)> = candidates
        .into_iter()
        .filter(|c| c.asset == asset)
        .filter_map(|c| time::parse(&c.as_of).map(|at| (at, c)))
        .filter(|(at, _)| !before(Some(*at)) && !after(Some(*at)))
        .collect();
    // Newest first; on equal times and creation, the later-inserted row
    // first (stored rows arrive oldest first, so reverse before the stable
    // sort), as the checkpoint history orders them.
    candidates.reverse();
    candidates.sort_by(|(a, x), (b, y)| b.cmp(a).then_with(|| y.created_at.cmp(&x.created_at)));
    let checkpoints_in_window = candidates.len();
    let journals = checkpoints::journal_status(conn, profile)?;
    let mut compared = Vec::new();
    for (at, checkpoint) in candidates.into_iter().take(MAX_CHECKPOINTS) {
        let comparison = checkpoints::compare(conn, profile, &checkpoint, journals)?;
        let mut entry = checkpoints::entry(&checkpoint, &wallet.label, &comparison);
        if let Value::Dict(pairs) = &mut entry {
            pairs.retain(|(key, _)| {
                !checkpoints::PRIVATE_FIELDS
                    .iter()
                    .any(|field| *key == kassiber_pyjson::Key::from(*field))
            });
        }
        let index = left_out_by_time.partition_point(|(time, _)| *time <= at);
        let left_out = if index == 0 {
            0
        } else {
            left_out_by_time[index - 1].1
        };
        kassiber_envelope::set(&mut entry, "left_out_through_as_of_msat", int(left_out));
        let after_left_out = match get(&entry, "difference_msat") {
            Some(Value::Int(difference)) => {
                int(i128::try_from(difference.clone()).unwrap_or_default() - left_out)
            }
            _ => Value::Null,
        };
        kassiber_envelope::set(&mut entry, "difference_after_left_out_msat", after_left_out);
        compared.push(entry);
    }
    let input_version: i64 = conn
        .query_row(
            "SELECT journal_input_version FROM profiles WHERE id=?",
            [profile],
            |r| r.get(0),
        )
        .map_err(db)?;
    let total = |status: Status| {
        totals
            .get(status.as_str())
            .copied()
            .unwrap_or_default()
            .value()
    };
    let iso = |bound: Option<i64>| match bound {
        Some(us) => checkpoints::iso(us).map(s),
        None => Ok(Value::Null),
    };
    Ok(dict([
        (
            "wallet",
            dict([
                ("id", s(wallet.id.as_str())),
                ("label", s(wallet.label.as_str())),
            ]),
        ),
        ("asset", s(asset.as_str())),
        ("window", dict([("start", iso(start)?), ("end", iso(end)?)])),
        (
            "opening",
            dict([
                ("book_balance_msat", int(opening.0)),
                ("if_every_row_counted_msat", int(opening.1)),
                ("left_out_msat", int(opening.1 - opening.0)),
            ]),
        ),
        (
            "closing",
            dict([
                ("book_balance_msat", int(book)),
                ("book_balance_btc", btc(book)),
                ("if_every_row_counted_msat", int(full)),
                ("left_out_msat", int(full - book)),
            ]),
        ),
        (
            "totals",
            dict([
                ("booked", total(Status::Booked)),
                ("quarantined", total(Status::Quarantined)),
                ("excluded", total(Status::Excluded)),
                ("not_booked", total(Status::NotBooked)),
                (
                    "posted_via_other_wallet_row",
                    total(Status::PostedViaOtherRow),
                ),
                ("postings_without_row_msat", int(postings_without_row)),
                ("undated", undated.value()),
            ]),
        ),
        ("rows", Value::List(listed)),
        ("rows_in_window", Value::Int(in_window.into())),
        (
            "rows_omitted",
            Value::Int(in_window.saturating_sub(limit).into()),
        ),
        ("checkpoints", Value::List(compared)),
        ("checkpoints_in_window", Value::Int(checkpoints_in_window.into())),
        (
            "checkpoints_omitted",
            Value::Int(checkpoints_in_window.saturating_sub(MAX_CHECKPOINTS).into()),
        ),
        (
            "journals",
            dict([
                ("status", s(journals)),
                ("input_version", Value::Int(input_version.into())),
            ]),
        ),
        (
            "note",
            s("book_balance is the sum of the wallet's journal postings by their own dates, the figure checkpoints are compared with. counted_msat is what the book actually posted for a row to this wallet, whatever its status: a quarantined row may or may not keep its quantity, and an excluded row that still has an old posting counts until journals are processed. A posting anchored on another wallet's row (a channel close's leg anchored on the receipt) is listed as posted_via_other_wallet_row, its effect being the posting. left_out_msat is what the row should move minus what was posted. Undated rows belong to no window. The desktop may show a chain-synced wallet's UTXO balance instead."),
        ),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kassiber_envelope::py_str;

    /// A Lightning wallet whose channel close to the user's own wallet is
    /// quarantined, a booked payment with a fee, an excluded deposit, and a
    /// statement balance that shows the close happened.
    fn book() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        let creation =
            kassiber_pytext::loads(include_str!("../../store/fixtures/creation.json")).unwrap();
        let Some(Value::List(statements)) = get(&creation, "statements") else {
            panic!("creation statements")
        };
        for sql in statements {
            conn.execute_batch(&py_str(sql)).unwrap();
        }
        conn.execute_batch(
            "INSERT INTO workspaces(id,label,created_at) VALUES('ws','Main','2025');
INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p','ws','Book','2025'),('q','ws','Other','2025');
INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
 ('ln','ws','p','Breez','custom','{}','2025'),
 ('cold','ws','p','Sparrow','custom','{}','2025'),
 ('qx','ws','q','Breez','custom','{}','2025');
INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,fee,excluded,created_at) VALUES
 ('in','ws','p','ln','in','2025-01-10T00:00:00Z','inbound','BTC',100000000,0,0,'2025'),
 ('close','ws','p','ln','close','2025-03-01T00:00:00Z','outbound','BTC',63968000,0,0,'2025'),
 ('recv','ws','p','cold','recv','2025-03-01T01:00:00Z','inbound','BTC',63000000,0,0,'2025'),
 ('pay','ws','p','ln','pay','2025-04-01T00:00:00Z','outbound','BTC',1000000,10000,0,'2025'),
 ('dust','ws','p','ln','dust','2025-04-02T00:00:00Z','inbound','BTC',5000000,0,1,'2025'),
 ('qrow','ws','q','qx','qrow','2025-03-01T00:00:00Z','outbound','BTC',7000,0,0,'2025');
INSERT INTO journal_quantity_postings(posting_id,workspace_id,profile_id,transaction_id,occurred_at,asset,location_kind,location_id,amount_msat,state,created_at) VALUES
 ('observed:in','ws','p','in','2025-01-10T00:00:00Z','BTC','wallet','ln',100000000,'booked','2025'),
 ('observed:recv','ws','p','recv','2025-03-01T01:00:00Z','BTC','wallet','cold',63000000,'booked','2025'),
 ('observed:pay','ws','p','pay','2025-04-01T00:00:00Z','BTC','wallet','ln',-1010000,'booked','2025');
INSERT INTO journal_quarantines(transaction_id,workspace_id,profile_id,reason,detail_json,created_at) VALUES
 ('close','ws','p','custody_quantity_unresolved','{}','2025'),
 ('qrow','ws','q','custody_quantity_unresolved','{}','2025');
INSERT INTO balance_checkpoints(id,workspace_id,profile_id,wallet_id,asset,as_of,amount_msat,origin,origin_ref,note,created_at) VALUES
 ('cp','ws','p','ln','BTC','2025-04-30T23:59:59.999999Z',35022000,'manual','statement.csv','April','2025');
UPDATE profiles SET last_processed_at='2025-06-01T00:00:00Z',
  last_processed_tx_count=(SELECT COUNT(*) FROM transactions t WHERE t.profile_id=profiles.id AND t.excluded=0),
  last_processed_input_version=journal_input_version;",
        )
        .unwrap();
        conn.execute(
            "UPDATE profiles SET journal_semantics_version=?",
            [kassiber_store::semantics::JOURNAL_CALCULATION_SEMANTICS_VERSION],
        )
        .unwrap();
        conn
    }

    fn at<'a>(value: &'a Value, path: &[&str]) -> &'a Value {
        path.iter().fold(value, |value, key| {
            get(value, key).unwrap_or_else(|| panic!("{key} missing in {value:?}"))
        })
    }

    fn trace_of(conn: &Connection, args: &[(&str, Value)]) -> Result<Value> {
        trace(conn, "p", &dict(args.iter().cloned()))
    }

    #[test]
    fn activity_pages_keep_the_whole_balance_and_filter_by_effect() {
        let conn = book();
        let page = |offset, issues| {
            crate::balance_checks::execute(
                &conn,
                "p",
                "activity",
                &dict([
                    ("wallet", s("ln")),
                    ("offset", int(offset)),
                    ("limit", int(1)),
                    ("issues_only", Value::Bool(issues)),
                ]),
                false,
            )
            .unwrap()
        };
        let first = page(0, true);
        assert_eq!(at(&first, &["issue_count"]), &int(1));
        assert_eq!(at(&first, &["row_count"]), &int(4));
        let first_row = |page: &Value| {
            let Value::List(rows) = at(page, &["rows"]) else {
                panic!()
            };
            assert_eq!(rows.len(), 1);
            rows[0].clone()
        };
        let close = first_row(&first);
        assert_eq!(at(&close, &["transaction_id"]), &s("close"));
        assert_eq!(at(&close, &["left_out_btc"]), &s("-0.00063968"));
        assert_eq!(at(&close, &["counted_btc"]), &s("0.00000000"));
        assert_eq!(at(&close, &["book_balance_btc"]), &s("0.00100000"));
        assert!(get(&close, "external_id").is_none());
        assert_eq!(at(&page(1, true), &["rows"]), &Value::List(vec![]));
        let pay = first_row(&page(2, false));
        assert_eq!(at(&pay, &["book_balance_btc"]), &s("0.00098990"));
        assert_eq!(at(&pay, &["counted_btc"]), &s("-0.00001010"));
        // A price hold keeps its posting. A posting without a row also
        // counts and makes the subsequent payment go negative by one msat.
        conn.execute_batch(
            "INSERT INTO journal_quantity_postings(posting_id,workspace_id,profile_id,transaction_id,occurred_at,asset,location_kind,location_id,amount_msat,state,created_at)
               VALUES('delta','ws','p',NULL,'2025-03-10T00:00:00Z','BTC','wallet','ln',-98990001,'booked','2025');
             INSERT INTO journal_quarantines(transaction_id,workspace_id,profile_id,reason,detail_json,created_at)
               VALUES('in','ws','p','missing_spot_price','{}','2025');",
        ).unwrap();
        let second = page(1, true);
        assert_eq!(at(&second, &["issue_count"]), &int(3));
        assert_eq!(at(&first_row(&second), &["transaction_id"]), &s("pay"));
        assert_eq!(
            at(&first_row(&second), &["book_balance_btc"]),
            &s("-0.00000000001")
        );
        assert_eq!(
            at(&second, &["postings_without_row_btc"]),
            &s("-0.00098990001")
        );
        for (key, value) in [
            ("offset", int(-1)),
            ("issues_only", int(1)),
            ("profile", s("q")),
        ] {
            let args = dict([("wallet", s("ln")), (key, value)]);
            assert_eq!(
                crate::balance_checks::execute(&conn, "p", "activity", &args, false)
                    .unwrap_err()
                    .code,
                "validation"
            );
        }
    }

    #[test]
    fn a_quarantined_close_is_left_out_and_explains_the_checkpoint_difference() {
        let conn = book();
        let payload = trace_of(&conn, &[("wallet", s("Breez"))]).unwrap();
        assert_eq!(
            at(&payload, &["closing", "book_balance_msat"]),
            &int(98_990_000)
        );
        assert_eq!(
            at(&payload, &["closing", "if_every_row_counted_msat"]),
            &int(35_022_000)
        );
        assert_eq!(
            at(&payload, &["closing", "left_out_msat"]),
            &int(-63_968_000)
        );
        assert_eq!(
            at(&payload, &["totals", "quarantined", "left_out_msat"]),
            &int(-63_968_000)
        );
        assert_eq!(
            at(&payload, &["totals", "excluded", "count"]),
            &Value::Int(1.into())
        );
        let Value::List(rows) = at(&payload, &["rows"]) else {
            panic!()
        };
        let ids: Vec<String> = rows
            .iter()
            .map(|r| py_str(at(r, &["transaction_id"])))
            .collect();
        // Only this wallet's rows of this book, in time order.
        assert_eq!(ids, ["in", "close", "pay", "dust"]);
        assert_eq!(at(&rows[1], &["status"]), &s("quarantined"));
        assert_eq!(at(&rows[1], &["counted_msat"]), &int(0));
        assert_eq!(at(&rows[2], &["effect_msat"]), &int(-1_010_000));
        assert_eq!(at(&rows[3], &["left_out_msat"]), &int(0));
        let Value::List(checks) = at(&payload, &["checkpoints"]) else {
            panic!()
        };
        assert_eq!(checks.len(), 1, "{checks:?}");
        assert_eq!(at(&checks[0], &["difference_msat"]), &int(-63_968_000));
        assert_eq!(at(&checks[0], &["difference_after_left_out_msat"]), &int(0));
        assert!(get(&checks[0], "origin_ref").is_none());
        assert!(get(&checks[0], "attachment_id").is_none());
    }

    #[test]
    fn the_walk_follows_the_stored_postings() {
        let conn = book();
        conn.execute_batch(
            "-- A price hold that kept its quantity.
             INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,fee,created_at)
               VALUES('unpriced','ws','p','ln','unpriced','2025-05-01T00:00:00Z','inbound','BTC',2000000,0,'2025');
             INSERT INTO journal_quarantines(transaction_id,workspace_id,profile_id,reason,detail_json,created_at)
               VALUES('unpriced','ws','p','missing_spot_price','{}','2025');
             -- A credit no row carries, before the payment.
             INSERT INTO journal_quantity_postings(posting_id,workspace_id,profile_id,transaction_id,occurred_at,asset,location_kind,location_id,amount_msat,state,created_at) VALUES
               ('observed:unpriced','ws','p','unpriced','2025-05-01T00:00:00Z','BTC','wallet','ln',2000000,'booked','2025'),
               ('origin:x','ws','p',NULL,'2025-03-15T00:00:00Z','BTC','wallet','ln',4000000,'booked','2025');
             -- An excluded deposit whose old posting is still stored.
             INSERT INTO journal_quantity_postings(posting_id,workspace_id,profile_id,transaction_id,occurred_at,asset,location_kind,location_id,amount_msat,state,created_at)
               VALUES('observed:dust','ws','p','dust','2025-04-02T00:00:00Z','BTC','wallet','ln',5000000,'booked','2025');
             -- A row without a known time.
             INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,fee,created_at)
               VALUES('timeless','ws','p','ln','timeless','1970-01-01T00:00:00Z','inbound','BTC',7000,0,'2025');",
        )
        .unwrap();
        let payload = trace_of(&conn, &[("wallet", s("ln"))]).unwrap();
        let Value::List(rows) = at(&payload, &["rows"]) else {
            panic!()
        };
        let row = |id: &str| {
            rows.iter()
                .find(|r| at(r, &["transaction_id"]) == &s(id))
                .unwrap_or_else(|| panic!("{id}"))
        };
        // The held row's posting counts.
        assert_eq!(at(row("unpriced"), &["status"]), &s("quarantined"));
        assert_eq!(at(row("unpriced"), &["counted_msat"]), &int(2_000_000));
        assert_eq!(at(row("unpriced"), &["left_out_msat"]), &int(0));
        // The payment's running balance includes the earlier unanchored credit.
        assert_eq!(
            at(row("pay"), &["book_balance_msat"]),
            &int(100_000_000 + 4_000_000 - 1_010_000)
        );
        // The excluded row's stale posting counts and is reported against it.
        assert_eq!(at(row("dust"), &["counted_msat"]), &int(5_000_000));
        assert_eq!(at(row("dust"), &["left_out_msat"]), &int(-5_000_000));
        // Closing and the row totals agree.
        let closing = at(&payload, &["closing"]);
        let book = 100_000_000 + 4_000_000 - 1_010_000 + 5_000_000 + 2_000_000;
        assert_eq!(at(closing, &["book_balance_msat"]), &int(book));
        assert_eq!(
            at(closing, &["left_out_msat"]),
            &int(-63_968_000 - 5_000_000 + 7000)
        );
        // An unknown time belongs to no window.
        assert_eq!(at(row("timeless"), &["status"]), &s("not_booked"));
        let windowed = trace_of(
            &conn,
            &[
                ("wallet", s("ln")),
                ("start", s("1970-01-01")),
                ("end", s("1970-01-02")),
            ],
        )
        .unwrap();
        assert_eq!(at(&windowed, &["rows_in_window"]), &Value::Int(0.into()));
        assert_eq!(
            at(&windowed, &["totals", "undated", "count"]),
            &Value::Int(1.into())
        );
    }

    #[test]
    fn a_channel_close_leg_and_same_time_rows_walk_as_the_book_posts_them() {
        let conn = book();
        conn.execute_batch(
            "-- The channel wallet's outbound leg, anchored on the receipt in
             -- another wallet (as a booked channel close posts it).
             INSERT INTO journal_quantity_postings(posting_id,workspace_id,profile_id,transaction_id,occurred_at,asset,location_kind,location_id,amount_msat,state,created_at)
               VALUES('observed:close-leg','ws','p','recv','2025-03-01T01:00:00Z','BTC','wallet','ln',-63000000,'booked','2025');
             -- Two rows at the same second: the deposit comes first in the
             -- source order although its id sorts last.
             INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
               VALUES('same','ws','p','Same','custom','{}','2025');
             INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id,occurred_at,direction,asset,amount,fee,created_at) VALUES
               ('z-deposit','ws','p','same','z-deposit','e1','2025-06-01T00:00:00Z','inbound','BTC',5000,0,'2025'),
               ('a-withdraw','ws','p','same','a-withdraw','e2','2025-06-01T00:00:00Z','outbound','BTC',4000,0,'2025');
             INSERT INTO journal_quantity_postings(posting_id,workspace_id,profile_id,transaction_id,occurred_at,asset,location_kind,location_id,amount_msat,state,created_at) VALUES
               ('observed:z','ws','p','z-deposit','2025-06-01T00:00:00Z','BTC','wallet','same',5000,'booked','2025'),
               ('observed:a','ws','p','a-withdraw','2025-06-01T00:00:00Z','BTC','wallet','same',-4000,'booked','2025');",
        )
        .unwrap();
        let payload = trace_of(&conn, &[("wallet", s("ln"))]).unwrap();
        let Value::List(rows) = at(&payload, &["rows"]) else {
            panic!()
        };
        let leg = rows
            .iter()
            .find(|r| at(r, &["transaction_id"]) == &s("recv"))
            .unwrap();
        assert_eq!(at(leg, &["status"]), &s("posted_via_other_wallet_row"));
        assert_eq!(at(leg, &["effect_msat"]), &int(-63_000_000));
        assert_eq!(at(leg, &["direction"]), &s("outbound"));
        assert_eq!(at(leg, &["left_out_msat"]), &int(0));
        let same = trace_of(
            &conn,
            &[("wallet", s("same")), ("limit", Value::Int(1.into()))],
        )
        .unwrap();
        let Value::List(first) = at(&same, &["rows"]) else {
            panic!()
        };
        assert_eq!(at(&first[0], &["transaction_id"]), &s("z-deposit"));
        assert_eq!(at(&first[0], &["book_balance_msat"]), &int(5000));
    }

    #[test]
    fn the_window_opens_with_the_earlier_balance_and_bounds_refuse() {
        let conn = book();
        let payload = trace_of(
            &conn,
            &[
                ("wallet", s("ln")),
                ("start", s("2025-03-15")),
                ("end", s("2025-04-01")),
            ],
        )
        .unwrap();
        assert_eq!(
            at(&payload, &["opening", "book_balance_msat"]),
            &int(100_000_000)
        );
        assert_eq!(
            at(&payload, &["opening", "if_every_row_counted_msat"]),
            &int(36_032_000)
        );
        assert_eq!(at(&payload, &["rows_in_window"]), &Value::Int(1.into()));
        assert_eq!(
            at(&payload, &["opening", "left_out_msat"]),
            &int(-63_968_000)
        );
        // The checkpoint falls after the window.
        assert_eq!(at(&payload, &["checkpoints"]), &Value::List(vec![]));
        let limited = trace_of(
            &conn,
            &[("wallet", s("ln")), ("limit", Value::Int(1.into()))],
        )
        .unwrap();
        assert_eq!(at(&limited, &["rows_omitted"]), &Value::Int(3.into()));
        for args in [
            vec![
                ("wallet", s("ln")),
                ("start", s("2025-05-01")),
                ("end", s("2025-04-01")),
            ],
            vec![("wallet", s("ln")), ("asset", s("XYZ"))],
            vec![("wallet", s("ln")), ("limit", Value::Int(0.into()))],
            vec![],
        ] {
            assert_eq!(
                trace_of(&conn, &args).unwrap_err().code,
                "validation",
                "{args:?}"
            );
        }
        // Another book's wallet is not this book's.
        assert_eq!(
            trace_of(&conn, &[("wallet", s("qx"))]).unwrap_err().code,
            "not_found"
        );
    }
}
