//! The computed balance walk of one wallet (`wallets checkpoints trace`, the
//! assistant's `ui.wallets.balance_trace`; docs/reference/balance-checkpoints.md#balance-trace).
//!
//! The book balance a checkpoint is compared with is the sum of the wallet's
//! journal quantity postings. This read lists, for a window, each of the
//! wallet's rows with the msat it would move (inbound `+amount`; outbound
//! `-(amount + fee)`, or `-amount` when the amount includes the fee) and the
//! msat the book actually posted for it, so a row that does not count
//! (quarantined, excluded, not yet processed) shows its effect next to a
//! zero. The checkpoints of the wallet are listed with their comparison and
//! with the effect of the rows left out up to their time. Local read only.
use kassiber_envelope::{dict, get, s, AppError};
use kassiber_pyjson::Value;
use kassiber_rates::time;
use kassiber_store::rusqlite::{params, Connection};
use kassiber_wallets::checkpoints;

use crate::Result;

const DEFAULT_LIMIT: usize = 100;
const MAX_LIMIT: usize = 500;
/// Checkpoint fields the trace leaves out: an imported file or backend name
/// and an attachment, as the assistant's checkpoint projection does.
const PRIVATE_FIELDS: [&str; 2] = ["origin_ref", "attachment_id"];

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

struct Row {
    id: String,
    external_id: String,
    occurred_at: String,
    at: Option<i64>,
    direction: String,
    raw: i128,
    excluded: bool,
    quarantine: Option<String>,
    pair: Option<(String, String)>,
    booked: Option<i128>,
}

impl Row {
    fn status(&self) -> &'static str {
        if self.excluded {
            "excluded"
        } else if self.quarantine.is_some() {
            "quarantined"
        } else if self.booked.is_some() {
            "booked"
        } else {
            "not_booked"
        }
    }
    fn counted(&self) -> i128 {
        self.booked.unwrap_or(0)
    }
    /// The msat the row would move that the book balance leaves out.
    fn left_out(&self) -> i128 {
        if self.excluded {
            0
        } else {
            self.raw - self.counted()
        }
    }
}

/// `trace`: arguments `wallet` (required), `asset` (BTC or LBTC), `start`,
/// `end`, `limit`.
pub fn trace(conn: &Connection, profile: &str, args: &Value) -> Result<Value> {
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
    let limit = match get(args, "limit") {
        None | Some(Value::Null) => DEFAULT_LIMIT,
        Some(Value::Int(n)) => usize::try_from(n.clone())
            .ok()
            .filter(|n| (1..=MAX_LIMIT).contains(n))
            .ok_or_else(|| AppError::new("validation", "limit must be between 1 and 500"))?,
        Some(_) => return Err(AppError::new("validation", "limit must be an integer")),
    };

    // The wallet's journal postings: per row, and the ones no row carries.
    let mut booked: std::collections::HashMap<String, i128> = Default::default();
    let mut unanchored: Vec<(Option<i64>, i128)> = Vec::new();
    {
        let mut statement = conn
            .prepare(
                "SELECT transaction_id, occurred_at, amount_msat FROM journal_quantity_postings
                 WHERE profile_id=? AND location_kind='wallet' AND location_id=? AND asset=?",
            )
            .map_err(db)?;
        let mut rows = statement
            .query(params![profile, wallet.id, asset])
            .map_err(db)?;
        while let Some(row) = rows.next().map_err(db)? {
            let transaction: Option<String> = row.get(0).map_err(db)?;
            let at: Option<String> = row.get(1).map_err(db)?;
            let amount: i64 = row.get(2).map_err(db)?;
            match transaction {
                Some(id) => *booked.entry(id).or_default() += i128::from(amount),
                None => unanchored.push((at.as_deref().and_then(time::parse), amount.into())),
            }
        }
    }
    let mut rows: Vec<Row> = Vec::new();
    {
        let mut statement = conn
            .prepare(
                "SELECT t.id, COALESCE(t.external_id,''), t.occurred_at, t.direction, t.amount,
                        t.fee, t.amount_includes_fee, t.excluded, q.reason,
                        (SELECT p.id || ' ' || CASE WHEN p.out_transaction_id = t.id
                                 THEN p.in_transaction_id ELSE p.out_transaction_id END
                         FROM transaction_pairs p
                         WHERE p.profile_id = t.profile_id AND p.deleted_at IS NULL
                           AND (p.out_transaction_id = t.id OR p.in_transaction_id = t.id)
                         ORDER BY p.created_at, p.id LIMIT 1)
                 FROM transactions t
                 LEFT JOIN journal_quarantines q
                   ON q.transaction_id = t.id AND q.profile_id = t.profile_id
                 WHERE t.profile_id=? AND t.wallet_id=? AND t.asset=?",
            )
            .map_err(db)?;
        let mut found = statement
            .query(params![profile, wallet.id, asset])
            .map_err(db)?;
        while let Some(row) = found.next().map_err(db)? {
            let id: String = row.get(0).map_err(db)?;
            let occurred_at: Option<String> = row.get(2).map_err(db)?;
            let direction: String = row.get(3).map_err(db)?;
            let amount: i64 = row.get(4).map_err(db)?;
            let fee: i64 = row.get(5).map_err(db)?;
            let includes_fee: i64 = row.get(6).map_err(db)?;
            let excluded: i64 = row.get(7).map_err(db)?;
            let pair: Option<String> = row.get(9).map_err(db)?;
            let raw = match direction.as_str() {
                "inbound" => i128::from(amount),
                _ if includes_fee != 0 => -i128::from(amount),
                _ => -(i128::from(amount) + i128::from(fee)),
            };
            rows.push(Row {
                booked: booked.get(&id).copied(),
                external_id: row.get(1).map_err(db)?,
                at: occurred_at.as_deref().and_then(time::parse),
                occurred_at: occurred_at.unwrap_or_default(),
                direction,
                raw,
                excluded: excluded != 0,
                quarantine: row.get(8).map_err(db)?,
                pair: pair.and_then(|text| {
                    text.split_once(' ')
                        .map(|(pair, other)| (pair.to_owned(), other.to_owned()))
                }),
                id,
            });
        }
    }
    rows.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
    let before = |at: Option<i64>| matches!((start, at), (Some(start), Some(at)) if at < start);
    let after = |at: Option<i64>| matches!((end, at), (Some(end), Some(at)) if at > end);

    // The opening balances: everything before the window.
    let mut book_balance: i128 = unanchored
        .iter()
        .filter(|(at, _)| before(*at))
        .map(|(_, amount)| amount)
        .sum();
    let mut full_balance = book_balance;
    for row in rows.iter().filter(|row| before(row.at)) {
        book_balance += row.counted();
        if !row.excluded {
            full_balance += row.raw;
        }
    }
    let opening = (book_balance, full_balance);
    let mut listed = Vec::new();
    let mut in_window = 0usize;
    let mut totals = [(0usize, 0i128); 4]; // booked, quarantined, excluded, not_booked
    for row in rows.iter().filter(|row| !before(row.at) && !after(row.at)) {
        in_window += 1;
        book_balance += row.counted();
        if !row.excluded {
            full_balance += row.raw;
        }
        let slot = match row.status() {
            "booked" => 0,
            "quarantined" => 1,
            "excluded" => 2,
            _ => 3,
        };
        totals[slot].0 += 1;
        totals[slot].1 += if slot == 0 { row.counted() } else { row.raw };
        if listed.len() < limit {
            listed.push(dict([
                ("transaction_id", s(row.id.as_str())),
                ("external_id", s(row.external_id.as_str())),
                ("occurred_at", s(row.occurred_at.as_str())),
                ("direction", s(row.direction.as_str())),
                ("status", s(row.status())),
                (
                    "quarantine_reason",
                    row.quarantine.as_deref().map_or(Value::Null, s),
                ),
                (
                    "pair",
                    match &row.pair {
                        Some((pair, other)) => dict([
                            ("pair_id", s(pair.as_str())),
                            ("counterpart_transaction_id", s(other.as_str())),
                        ]),
                        None => Value::Null,
                    },
                ),
                ("effect_msat", int(row.raw)),
                ("counted_msat", int(row.counted())),
                ("left_out_msat", int(row.left_out())),
                ("book_balance_msat", int(book_balance)),
            ]));
        }
    }
    // Postings without a row inside the window still move the balance.
    let unanchored_in_window: i128 = unanchored
        .iter()
        .filter(|(at, _)| !before(*at) && !after(*at))
        .map(|(_, amount)| amount)
        .sum();
    book_balance += unanchored_in_window;
    full_balance += unanchored_in_window;

    // Checkpoints of the wallet and asset inside the window, with the effect
    // of the rows the book leaves out up to each one's time.
    let report = crate::balance_checks::report(conn, profile, Some(&wallet.id), true)?;
    let mut compared = Vec::new();
    if let Some(Value::List(entries)) = get(&report, "checkpoints") {
        for entry in entries {
            if get(entry, "asset") != Some(&s(asset.as_str())) {
                continue;
            }
            let at = get(entry, "as_of").and_then(|v| match v {
                Value::Str(text) => text.as_str().and_then(time::parse),
                _ => None,
            });
            if before(at) || after(at) {
                continue;
            }
            let left_out: i128 = rows
                .iter()
                .filter(|row| matches!((row.at, at), (Some(row_at), Some(at)) if row_at <= at))
                .map(Row::left_out)
                .sum();
            let mut entry = match entry {
                Value::Dict(pairs) => Value::Dict(
                    pairs
                        .iter()
                        .filter(|(key, _)| {
                            !PRIVATE_FIELDS
                                .iter()
                                .any(|field| *key == kassiber_pyjson::Key::from(*field))
                        })
                        .cloned()
                        .collect(),
                ),
                other => other.clone(),
            };
            kassiber_envelope::set(&mut entry, "left_out_through_as_of_msat", int(left_out));
            if let Some(Value::Int(difference)) = get(&entry, "difference_msat").cloned() {
                let difference = i128::try_from(difference).unwrap_or_default();
                kassiber_envelope::set(
                    &mut entry,
                    "difference_after_left_out_msat",
                    int(difference - left_out),
                );
            }
            compared.push(entry);
        }
    }
    let counted = |slot: usize| {
        dict([
            ("count", Value::Int(totals[slot].0.into())),
            ("msat", int(totals[slot].1)),
        ])
    };
    let journals = get(&report, "journals").cloned().unwrap_or(Value::Null);
    let iso = |bound: Option<i64>| match bound {
        Some(us) => checkpoints::iso(us).map(s),
        None => Ok(Value::Null),
    };
    Ok(dict([
        (
            "wallet",
            dict([("id", s(wallet.id.as_str())), ("label", s(wallet.label.as_str()))]),
        ),
        ("asset", s(asset.as_str())),
        (
            "window",
            dict([("start", iso(start)?), ("end", iso(end)?)]),
        ),
        (
            "opening",
            dict([
                ("book_balance_msat", int(opening.0)),
                ("if_every_row_counted_msat", int(opening.1)),
            ]),
        ),
        (
            "closing",
            dict([
                ("book_balance_msat", int(book_balance)),
                ("book_balance_btc", btc(book_balance)),
                ("if_every_row_counted_msat", int(full_balance)),
                ("left_out_msat", int(full_balance - book_balance)),
            ]),
        ),
        (
            "totals",
            dict([
                ("booked", counted(0)),
                ("quarantined", counted(1)),
                ("excluded", counted(2)),
                ("not_booked", counted(3)),
                ("postings_without_row_msat", int(unanchored_in_window)),
            ]),
        ),
        ("rows", Value::List(listed)),
        ("rows_in_window", Value::Int(in_window.into())),
        (
            "rows_omitted",
            Value::Int(in_window.saturating_sub(limit).into()),
        ),
        ("checkpoints", Value::List(compared)),
        ("journals", journals),
        (
            "note",
            s("book_balance is the sum of the wallet's journal postings, the figure checkpoints are compared with; quarantined and not-yet-processed rows post nothing, and excluded rows never count. The desktop may show a chain-synced wallet's UTXO balance instead."),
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
            at(&payload, &["totals", "quarantined", "msat"]),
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
