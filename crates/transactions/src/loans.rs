//! Python `core/loans.py` and the loan handlers; marks do not rewrite observations.
mod repayment;
use std::collections::BTreeMap;

use kassiber_envelope::{dict, get, s, AppError};
use kassiber_pyjson::Value;
use kassiber_pytext::strip;
use kassiber_store::rusqlite::{params, Connection};

use crate::sql::{atomic, error, invalidate, now, rows, string, uuid, Result, Scope};

pub const ROLES: &[&str] = &[
    "collateral_lock",
    "collateral_release",
    "loan_principal_received",
    "loan_principal_repaid",
    "loan_interest_paid",
];
pub const ROLE_LABELS: &[(&str, &str)] = &[
    (
        "collateral_lock",
        "BTC collateral posted for fiat loan (out)",
    ),
    ("collateral_release", "BTC collateral returned (in)"),
    (
        "loan_principal_received",
        "BTC loan principal received (in)",
    ),
    ("loan_principal_repaid", "BTC loan principal repaid (out)"),
    ("loan_interest_paid", "BTC loan interest paid (out)"),
    ("channel_open", "BTC funded into a Lightning channel (out)"),
    (
        "channel_close",
        "BTC returned from a Lightning channel close (in)",
    ),
];

pub enum Command {
    Mark {
        txid: String,
        mark_as: String,
        interest_msat: Option<String>,
        expected_payment_msat: Option<String>,
        note: Value,
        loan_id: Option<String>,
    },
    Unmark {
        txid: String,
    },
    Link {
        txids: Vec<String>,
        loan_id: Option<String>,
    },
    List {
        include_roles: bool,
    },
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    get(value, key).and_then(string).unwrap_or_default()
}

fn resolve(conn: &Connection, profile_id: &str, txid: &str) -> Result<String> {
    crate::lookup::find_transaction(conn, profile_id, &s(txid), None)?
        .map(|row| crate::lookup::row_id(&row))
        .ok_or_else(|| {
            AppError::new(
                "not_found",
                format!("Transaction '{txid}' not found in this book"),
            )
            .with_details(dict([("txid", s(txid))]))
        })
}

fn validate_direction(role: &str, direction: &str) -> Result<()> {
    if !ROLES.contains(&role) {
        return Err(AppError::new(
            "validation",
            format!("Invalid loan role '{role}'. Allowed: {}", ROLES.join(", ")),
        )
        .with_details(dict([("field", s("role")), ("value", s(role))])));
    }
    let expected = match role {
        "collateral_lock" | "loan_principal_repaid" | "loan_interest_paid" => "outbound",
        _ => "inbound",
    };
    if direction != expected {
        return Err(AppError::new(
            "validation",
            format!("Loan role '{role}' requires an {expected} transaction"),
        )
        .with_details(dict([
            ("field", s("role")),
            ("role", s(role)),
            ("expected_direction", s(expected)),
            ("actual_direction", s(direction)),
        ])));
    }
    Ok(())
}

pub fn execute(conn: &Connection, scope: &Scope<'_>, command: &Command) -> Result<Value> {
    if matches!(command, Command::List { .. }) {
        return dispatch(conn, scope, command);
    }
    // Reads deciding whether a leg can be linked belong under the same writer lock.
    atomic(conn, || dispatch(conn, scope, command))
}

fn protect_assignment(mark: &Value, chosen: &str) -> Result<()> {
    let old = text(mark, "loan_id");
    if !old.is_empty() && old != chosen && text(mark, "role").starts_with("collateral_") {
        return Err(AppError::new(
            "loan_review_required",
            "Review the collateral assignment before moving it to another loan.",
        ));
    }
    Ok(())
}

fn protect_removal(
    conn: &Connection,
    profile: &str,
    id: &str,
    mark: &Value,
    replacing: bool,
) -> Result<()> {
    if !text(mark, "role").starts_with("collateral_") || text(mark, "loan_id").is_empty() {
        return Ok(());
    }
    let groups = collateral(conn, profile)?;
    let group = groups
        .iter()
        .find(|g| g.history.iter().any(|leg| leg.id == id));
    if group.is_none_or(|g| {
        if replacing {
            g.history.len() > 1 || g.name.is_some()
        } else {
            g.without(id).is_none()
        }
    }) {
        return Err(AppError::new(
            "loan_review_required",
            "Review the existing collateral and its returns before changing this mark.",
        ));
    }
    Ok(())
}

fn dispatch(conn: &Connection, scope: &Scope<'_>, command: &Command) -> Result<Value> {
    match command {
        Command::List { include_roles } => {
            let marks = repayment::marks(conn, scope.profile_id, false)?;
            let open = open_locks(conn, scope.profile_id, &marks)?;
            let mut payload = vec![
                ("marks", Value::List(marks)),
                ("open_locks", Value::List(open)),
            ];
            if *include_roles {
                payload.push((
                    "roles",
                    Value::List(ROLES.iter().map(|role| s(*role)).collect()),
                ));
                payload.push((
                    "role_labels",
                    dict(ROLE_LABELS.iter().map(|(role, label)| (*role, s(*label)))),
                ));
            }
            Ok(dict(payload))
        }
        Command::Mark {
            txid,
            mark_as,
            interest_msat,
            expected_payment_msat,
            note,
            loan_id,
        } => {
            let role = match mark_as.as_str() {
                "collateral" => "collateral_lock",
                "returned" => "collateral_release",
                "principal-received" => "loan_principal_received",
                "principal-repaid" => "loan_principal_repaid",
                "interest-paid" => "loan_interest_paid",
                _ => return Err(AppError::new("validation", format!("Invalid --as '{mark_as}'. Use one of: collateral, returned, principal-received, principal-repaid, interest-paid"))
                    .with_details(dict([("field", s("as")), ("value", s(mark_as.as_str()))]))),
            };
            let id = resolve(conn, scope.profile_id, txid)?;
            let direction: String = conn
                .query_row(
                    "SELECT direction FROM transactions WHERE id=? AND profile_id=?",
                    [id.as_str(), scope.profile_id],
                    |row| row.get(0),
                )
                .map_err(error)?;
            validate_direction(role, &direction)?;
            let split = repayment::split(
                conn,
                scope.profile_id,
                &id,
                role,
                interest_msat.as_deref(),
                expected_payment_msat.as_deref(),
            )?;
            let role = if split.as_ref().is_some_and(repayment::Split::interest_only) {
                "loan_interest_paid"
            } else {
                role
            };
            let existing = rows(conn, "SELECT loan_id,role FROM loan_legs WHERE profile_id=? AND transaction_id=? AND deleted_at IS NULL", [scope.profile_id, &id])?;
            let chosen = loan_id
                .as_deref()
                .map(strip)
                .filter(|x| !x.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    existing
                        .first()
                        .map(|r| text(r, "loan_id"))
                        .filter(|x| !x.is_empty())
                        .map(str::to_owned)
                });
            if let Some(mark) = existing.first() {
                protect_assignment(mark, chosen.as_deref().unwrap_or_default())?;
                if text(mark, "role") != role {
                    protect_removal(conn, scope.profile_id, &id, mark, true)?;
                }
            }
            let leg_id = uuid(conn)?;
            let timestamp = now(conn)?;
            let note = match note {
                Value::Null => None,
                Value::Str(t) => Some(
                    t.as_str()
                        .ok_or_else(|| AppError::new("validation", "note is not valid UTF-8"))?,
                ),
                _ => return Err(AppError::new("validation", "note must be a string or null")),
            };
            conn.execute("UPDATE loan_legs SET deleted_at=? WHERE profile_id=? AND transaction_id=? AND deleted_at IS NULL", [&timestamp, scope.profile_id, &id]).map_err(error)?;
            conn.execute("INSERT INTO loan_legs(id,workspace_id,profile_id,transaction_id,loan_id,role,note,deleted_at,created_at) VALUES(?,?,?,?,?,?,?,NULL,?)", params![leg_id, scope.workspace_id, scope.profile_id, id, chosen, role, note, timestamp]).map_err(error)?;
            let mut mark = rows(conn, "SELECT * FROM loan_legs WHERE id=?", [&leg_id])?.remove(0);
            if let Some(split) = split {
                split.save(conn, scope.profile_id, &id, &leg_id)?;
                split.describe(&mut mark);
            }
            invalidate(conn, scope.profile_id)?;
            Ok(mark)
        }
        Command::Unmark { txid } => {
            let id = resolve(conn, scope.profile_id, txid)?;
            let existing = rows(conn, "SELECT id,loan_id,role FROM loan_legs WHERE profile_id=? AND transaction_id=? AND deleted_at IS NULL", [scope.profile_id, &id])?;
            let Some(row) = existing.first() else {
                return Err(AppError::new(
                    "not_found",
                    format!("No loan mark on transaction '{id}'"),
                )
                .with_details(dict([("transaction_id", s(id))])));
            };
            protect_removal(conn, scope.profile_id, &id, row, false)?;
            conn.execute(
                "UPDATE loan_legs SET deleted_at=? WHERE id=?",
                [now(conn)?.as_str(), text(row, "id")],
            )
            .map_err(error)?;
            invalidate(conn, scope.profile_id)?;
            let loan = text(row, "loan_id");
            if !loan.is_empty() {
                conn.execute("DELETE FROM settings WHERE key='loan.name.'||hex(?1)||'.'||hex(?2)
                  AND NOT EXISTS(SELECT 1 FROM loan_legs WHERE profile_id=?1 AND loan_id=?2 AND deleted_at IS NULL)",
                  [scope.profile_id, loan]).map_err(error)?;
            }
            Ok(dict([("unmarked", s(id))]))
        }
        Command::Link { txids, loan_id } => {
            let mut unique = Vec::new();
            for txid in txids {
                let id = resolve(conn, scope.profile_id, txid)?;
                if !unique.contains(&id) {
                    unique.push(id);
                }
            }
            let ids = Value::List(unique.iter().map(|id| s(id.as_str())).collect());
            if unique.len() < 2 {
                return Err(AppError::new(
                    "validation",
                    "At least two marked loan transactions are required to link a loan",
                )
                .with_details(dict([("transaction_ids", ids)])));
            }
            let marks = rows(conn, "SELECT transaction_id,loan_id,role FROM loan_legs WHERE profile_id=? AND deleted_at IS NULL", [scope.profile_id])?;
            let missing: Vec<_> = unique
                .iter()
                .filter(|id| !marks.iter().any(|r| text(r, "transaction_id") == *id))
                .map(|id| s(id.as_str()))
                .collect();
            if !missing.is_empty() {
                return Err(AppError::new(
                    "not_found",
                    "All linked loan transactions must already have a loan mark",
                )
                .with_details(dict([
                    ("transaction_ids", ids),
                    ("missing", Value::List(missing)),
                ])));
            }
            let chosen = loan_id
                .as_deref()
                .map(strip)
                .filter(|x| !x.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    unique.iter().find_map(|id| {
                        marks
                            .iter()
                            .find(|r| text(r, "transaction_id") == id)
                            .map(|r| text(r, "loan_id"))
                            .filter(|x| !x.is_empty())
                            .map(str::to_owned)
                    })
                })
                .map_or_else(|| uuid(conn), Ok)?;
            for mark in &marks {
                if unique.iter().any(|id| id == text(mark, "transaction_id")) {
                    protect_assignment(mark, &chosen)?;
                }
            }
            for id in &unique {
                conn.execute("UPDATE loan_legs SET loan_id=? WHERE profile_id=? AND transaction_id=? AND deleted_at IS NULL", [&chosen, scope.profile_id, id]).map_err(error)?;
            }
            invalidate(conn, scope.profile_id)?;
            Ok(dict([("loan_id", s(chosen)), ("transaction_ids", ids)]))
        }
    }
}

/// Display metadata belongs to the group, independent of the first payment
/// and its note. Give a standalone pledge a stable identity on first naming.
pub fn name_group(conn: &Connection, profile: &str, id: &str, name: &str) -> Result<()> {
    if name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err(AppError::new(
            "validation",
            "Use a single line of up to 80 characters.",
        ));
    }
    atomic(conn, || {
        let loan: Option<String> = conn.query_row(
            "SELECT NULLIF(loan_id,'') FROM loan_legs WHERE profile_id=? AND transaction_id=? AND deleted_at IS NULL AND role='collateral_lock'",
            [profile,id], |r| r.get(0)).map_err(error)?;
        let loan = match loan {
            Some(loan) => loan,
            None if name.trim().is_empty() => return Ok(()),
            None => {
                let loan = uuid(conn)?;
                conn.execute("UPDATE loan_legs SET loan_id=? WHERE profile_id=? AND transaction_id=? AND deleted_at IS NULL",
                    [&loan,profile,id]).map_err(error)?;
                loan
            }
        };
        if name.trim().is_empty() {
            conn.execute(
                "DELETE FROM settings WHERE key='loan.name.'||hex(?)||'.'||hex(?)",
                [profile, &loan],
            )
            .map_err(error)?;
        } else {
            conn.execute(
                "INSERT INTO settings(key,value) VALUES('loan.name.'||hex(?)||'.'||hex(?),?)
              ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [profile, &loan, name.trim()],
            )
            .map_err(error)?;
        }
        invalidate(conn, profile)
    })
}

#[derive(Clone)]
pub struct Leg {
    pub id: String,
    pub date: String,
    pub amount: Option<i128>,
    at: Option<i64>,
    valid: bool,
    pub lock: bool,
}

/// A balance is a reconciliation check over marks. It never grants ownership,
/// allocates a tax lot, or infers what happened to a missing amount.
#[derive(Default)]
pub struct Collateral {
    pub asset: String,
    pub loan: Option<String>,
    pub name: Option<String>,
    pub history: Vec<Leg>,
    pub locks: Vec<String>,
    pub returns: Vec<String>,
    pub remaining: i128,
    // Balance immediately after each movement in chronological order.
    balances: Vec<(i64, i128)>,
    pub invalid: bool,
    invalid_transaction: Option<String>,
}

impl Collateral {
    /// Reconcile a proposed set of existing payments with the same ordering
    /// and balance checks as the saved book. Returns precede simultaneous locks.
    pub fn regroup(mut legs: Vec<Leg>) -> Self {
        legs.sort_by(|a, b| {
            (a.at.is_none(), a.at, a.lock, &a.id).cmp(&(b.at.is_none(), b.at, b.lock, &b.id))
        });
        let mut group = Self::default();
        for leg in legs {
            group.push(leg);
        }
        group
    }

    pub fn valid_movements(&self) -> bool {
        self.history
            .iter()
            .all(|l| l.valid && l.at.is_some() && l.amount.is_some())
    }

    pub fn shortfall(&self) -> Option<(&Leg, i128)> {
        let i = self.balances.iter().position(|(_, balance)| *balance < 0)?;
        self.valid_movements()
            .then(|| (&self.history[i], -self.balances[i].1))
    }

    pub fn kind(&self, leg: &Leg) -> &'static str {
        if !leg.lock {
            "return"
        } else if self.locks.first() == Some(&leg.id) {
            "initial"
        } else {
            "topup"
        }
    }

    fn push(&mut self, leg: Leg) {
        if leg.lock {
            self.locks.push(leg.id.clone());
        } else {
            self.returns.push(leg.id.clone());
        }
        if let (Some(amount), Some(at)) = (leg.amount, leg.at) {
            self.remaining += if leg.lock { amount } else { -amount };
            self.balances.push((at, self.remaining));
        } else {
            self.invalid = true;
        }
        self.invalid |= !leg.valid || self.remaining < 0;
        if self.invalid {
            self.invalid_transaction
                .get_or_insert_with(|| leg.id.clone());
        }
        self.history.push(leg);
    }

    /// Removing a return only increases later balances. This also lets a
    /// reviewer fix several excessive returns one at a time. Removing a
    /// pledge must leave every remaining return funded at its timestamp.
    pub fn without(&self, id: &str) -> Option<Self> {
        let removed = self.history.iter().find(|leg| leg.id == id)?;
        let mut rest = Self {
            asset: self.asset.clone(),
            loan: self.loan.clone(),
            name: self.name.clone(),
            ..Self::default()
        };
        for leg in self.history.iter().filter(|l| l.id != id) {
            rest.push(leg.clone());
        }
        (!removed.lock || !rest.invalid).then_some(rest)
    }

    pub fn outstanding(&self) -> bool {
        self.invalid || self.remaining != 0
    }

    /// An earlier return reduces every subsequent balance. At a tied instant
    /// returns precede locks, so a simultaneous top-up cannot fund a return.
    pub fn can_book(&self, at: i64, amount: i128, send: bool) -> bool {
        if self.invalid || self.remaining <= 0 {
            return false;
        }
        let split = self.balances.partition_point(|(time, _)| *time < at);
        if send {
            return split == self.balances.len();
        }
        split > 0
            && self.balances[split - 1..]
                .iter()
                .all(|(_, balance)| *balance >= amount)
    }

    /// Prefer the first invalid leg. For a shortfall open the latest return.
    pub fn review_transaction(&self) -> Option<&str> {
        self.invalid_transaction
            .as_ref()
            .or_else(|| self.returns.last())
            .or_else(|| self.locks.first())
            .map(String::as_str)
    }

    pub fn needs_review(&self) -> bool {
        self.invalid || (!self.returns.is_empty() && self.remaining != 0)
    }
}

/// Movement at the wallet boundary, excluding a separately identified miner fee.
pub fn movement(row: &Value) -> Option<(i128, i64)> {
    let (amount, at) = movement_parts(row);
    amount.zip(at)
}

// Keep a known date even when the amount needs review. A broken top-up
// must not move ahead of the first pledge or supply a usable balance.
fn movement_parts(row: &Value) -> (Option<i128>, Option<i64>) {
    use kassiber_custody::{codec, components::review};
    let row = codec::to_json(row);
    let at = review::instant_micros(&row["occurred_at"]).ok().flatten();
    let amount = review::boundary_amounts(&row).ok().and_then(|amounts| {
        let principal = codec::checked_wide(&amounts["principal_msat"])?;
        (principal > 0 && amounts["fee_msat"].as_i64()? >= 0).then_some(principal)
    });
    (amount, at)
}

/// Unlinked marks stand alone. A receipt must not silently close a different
/// loan, even for an identical amount and currency.
pub fn collateral(conn: &Connection, profile: &str) -> Result<Vec<Collateral>> {
    let rows = rows(
        conn,
        "SELECT l.transaction_id,l.loan_id,l.role,t.amount,t.fee,t.amount_includes_fee,
        t.direction,t.asset,t.occurred_at,t.excluded,
        (SELECT value FROM settings WHERE key='loan.name.'||hex(l.profile_id)||'.'||hex(l.loan_id)) AS loan_name
        FROM loan_legs l JOIN transactions t
        ON t.profile_id=l.profile_id AND t.id=l.transaction_id
        WHERE l.profile_id=? AND l.deleted_at IS NULL AND l.role IN ('collateral_lock','collateral_release')
        ORDER BY t.id",
        [profile],
    )?;
    let mut groups = BTreeMap::<_, Collateral>::new();
    for row in &rows {
        let (amount, at) = movement_parts(row);
        let id = text(row, "transaction_id");
        let loan = text(row, "loan_id");
        let linked = !loan.is_empty();
        let key = (text(row, "asset"), linked, if linked { loan } else { id });
        let group = groups.entry(key).or_default();
        group.asset = text(row, "asset").to_owned();
        group.loan = linked.then(|| loan.to_owned());
        let lock = text(row, "role") == "collateral_lock";
        group.name = get(row, "loan_name").and_then(string).map(str::to_owned);
        group.history.push(Leg {
            id: id.into(),
            date: text(row, "occurred_at").into(),
            amount,
            at,
            valid: get(row, "excluded") == Some(&Value::from(0))
                && text(row, "direction") == if lock { "outbound" } else { "inbound" },
            lock,
        });
    }
    Ok(groups
        .into_values()
        .map(|g| Collateral {
            asset: g.asset,
            loan: g.loan,
            name: g.name,
            ..Collateral::regroup(g.history)
        })
        .collect())
}

pub fn needs_review(conn: &Connection, profile: &str) -> Result<bool> {
    Ok(first_unresolved(conn, profile)?.is_some())
}

pub fn first_unresolved(conn: &Connection, profile: &str) -> Result<Option<Collateral>> {
    Ok(collateral(conn, profile)?
        .into_iter()
        .find(Collateral::needs_review))
}

/// Read inside the same snapshot that verified the active book. The desktop
/// only needs badge roles and the grouped pledges, never the mark notes.
pub fn overview(conn: &Connection, profile: &str) -> Result<Value> {
    let marks = repayment::marks(conn, profile, true)?;
    let groups = overview_groups(collateral(conn, profile)?);
    Ok(dict([
        ("marks", Value::List(marks)),
        ("groups", Value::List(groups)),
    ]))
}

/// One row per BTC pledge, including unlinked returns. A broken history
/// cannot prove a balance, even if its arithmetic happens to sum to zero.
fn overview_groups(mut groups: Vec<Collateral>) -> Vec<Value> {
    groups.retain(|g| g.asset == "BTC");
    groups.sort_by_key(|g| {
        (
            !g.needs_review(),
            !g.outstanding(),
            g.history.first().and_then(|leg| leg.at),
        )
    });
    groups
        .into_iter()
        .filter_map(|g| {
            let first = g.history.first()?;
            let (status, target) = if g.needs_review() {
                ("review", g.review_transaction()?)
            } else if g.outstanding() {
                ("open", first.id.as_str())
            } else {
                ("returned", first.id.as_str())
            };
            Some(dict([
                ("transaction", s(target)),
                ("name", g.name.as_deref().map(s).unwrap_or(Value::Null)),
                ("date", s(first.date.as_str())),
                ("payments", Value::from(g.history.len())),
                (
                    "history",
                    Value::List(
                        g.history
                            .iter()
                            .map(|leg| {
                                dict([
                                    ("transaction", s(leg.id.as_str())),
                                    ("kind", s(g.kind(leg))),
                                ])
                            })
                            .collect(),
                    ),
                ),
                (
                    "remaining_msat",
                    if g.invalid {
                        Value::Null
                    } else {
                        s(g.remaining.to_string())
                    },
                ),
                ("status", s(status)),
            ]))
        })
        .collect()
}

fn open_locks(conn: &Connection, profile: &str, marks: &[Value]) -> Result<Vec<Value>> {
    let mut open = BTreeMap::new();
    for group in collateral(conn, profile)? {
        if group.outstanding() {
            for id in group.locks {
                open.insert(id, group.remaining);
            }
        }
    }
    let mut result = Vec::new();
    for mark in marks {
        if let Some(balance) = open.get(text(mark, "transaction_id")) {
            let mut item = mark.clone();
            if !text(mark, "loan_id").is_empty() {
                kassiber_envelope::set(&mut item, "group_remaining_msat", s(balance.to_string()));
            }
            result.push(item);
        }
    }
    Ok(result)
}
