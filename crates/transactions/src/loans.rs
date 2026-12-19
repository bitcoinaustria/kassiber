//! Python `core/loans.py` and the loan handlers; marks do not rewrite observations.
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
        "collateral_lock" | "loan_principal_repaid" => "outbound",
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
    match command {
        Command::List { include_roles } => {
            let marks = rows(conn, "SELECT ll.transaction_id, ll.loan_id, ll.role, ll.note, ll.created_at, t.direction, t.asset, t.amount, t.occurred_at, t.description FROM loan_legs ll JOIN transactions t ON t.id=ll.transaction_id WHERE ll.profile_id=? AND ll.deleted_at IS NULL ORDER BY t.occurred_at DESC, ll.created_at DESC", [scope.profile_id])?;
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
            note,
            loan_id,
        } => {
            let role = match mark_as.as_str() {
                "collateral" => "collateral_lock",
                "returned" => "collateral_release",
                "principal-received" => "loan_principal_received",
                "principal-repaid" => "loan_principal_repaid",
                _ => return Err(AppError::new("validation", format!("Invalid --as '{mark_as}'. Use one of: collateral, returned, principal-received, principal-repaid"))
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
            let existing = rows(conn, "SELECT loan_id FROM loan_legs WHERE profile_id=? AND transaction_id=? AND deleted_at IS NULL", [scope.profile_id, &id])?;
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
            atomic(conn, || {
                conn.execute("UPDATE loan_legs SET deleted_at=? WHERE profile_id=? AND transaction_id=? AND deleted_at IS NULL", [&timestamp, scope.profile_id, &id]).map_err(error)?;
                conn.execute("INSERT INTO loan_legs(id,workspace_id,profile_id,transaction_id,loan_id,role,note,deleted_at,created_at) VALUES(?,?,?,?,?,?,?,NULL,?)", params![leg_id, scope.workspace_id, scope.profile_id, id, chosen, role, note, timestamp]).map_err(error)?;
                invalidate(conn, scope.profile_id)?;
                Ok(())
            })?;
            Ok(rows(conn, "SELECT * FROM loan_legs WHERE id=?", [&leg_id])?.remove(0))
        }
        Command::Unmark { txid } => {
            let id = resolve(conn, scope.profile_id, txid)?;
            let existing = rows(conn, "SELECT id FROM loan_legs WHERE profile_id=? AND transaction_id=? AND deleted_at IS NULL", [scope.profile_id, &id])?;
            let Some(row) = existing.first() else {
                return Err(AppError::new(
                    "not_found",
                    format!("No loan mark on transaction '{id}'"),
                )
                .with_details(dict([("transaction_id", s(id))])));
            };
            atomic(conn, || {
                conn.execute(
                    "UPDATE loan_legs SET deleted_at=? WHERE id=?",
                    [now(conn)?.as_str(), text(row, "id")],
                )
                .map_err(error)?;
                invalidate(conn, scope.profile_id)
            })?;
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
            let marks = rows(conn, "SELECT transaction_id,loan_id FROM loan_legs WHERE profile_id=? AND deleted_at IS NULL", [scope.profile_id])?;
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
            atomic(conn, || {
                for id in &unique {
                    conn.execute("UPDATE loan_legs SET loan_id=? WHERE profile_id=? AND transaction_id=? AND deleted_at IS NULL", [&chosen, scope.profile_id, id]).map_err(error)?;
                }
                invalidate(conn, scope.profile_id)
            })?;
            Ok(dict([("loan_id", s(chosen)), ("transaction_ids", ids)]))
        }
    }
}

/// A balance is a reconciliation check over marks. It never grants ownership,
/// allocates a tax lot, or infers what happened to a missing amount.
#[derive(Default)]
pub struct Collateral {
    pub asset: String,
    pub loan: Option<String>,
    pub locks: Vec<String>,
    pub returns: Vec<String>,
    pub remaining: i128,
    // Balance immediately after each movement in chronological order.
    balances: Vec<(i64, i128)>,
    pub invalid: bool,
    invalid_transaction: Option<String>,
}

impl Collateral {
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
    use kassiber_custody::{codec, components::review};
    let row = codec::to_json(row);
    let at = review::instant_micros(&row["occurred_at"]).ok()??;
    let amounts = review::boundary_amounts(&row).ok()?;
    let amount = codec::checked_wide(&amounts["principal_msat"])?;
    (amount > 0 && amounts["fee_msat"].as_i64()? >= 0).then_some((amount, at))
}

/// Unlinked marks stand alone. A receipt must not silently close a different
/// loan, even for an identical amount and currency.
pub fn collateral(conn: &Connection, profile: &str) -> Result<Vec<Collateral>> {
    let rows = rows(
        conn,
        "SELECT l.transaction_id,l.loan_id,l.role,t.amount,t.fee,t.amount_includes_fee,
        t.direction,t.asset,t.occurred_at,t.excluded FROM loan_legs l JOIN transactions t
        ON t.profile_id=l.profile_id AND t.id=l.transaction_id
        WHERE l.profile_id=? AND l.deleted_at IS NULL AND l.role IN ('collateral_lock','collateral_release')
        ORDER BY l.role DESC,t.id",
        [profile],
    )?;
    let mut groups = BTreeMap::<_, Collateral>::new();
    let mut ordered: Vec<_> = rows.iter().map(|r| (movement(r), r)).collect();
    // At a tied instant a release can only draw on earlier locks.
    ordered.sort_by_key(|(leg, _)| leg.map(|(_, at)| at));
    for (leg, row) in ordered {
        let id = text(row, "transaction_id");
        let loan = text(row, "loan_id");
        let linked = !loan.is_empty();
        let key = (text(row, "asset"), linked, if linked { loan } else { id });
        let group = groups.entry(key).or_default();
        group.asset = text(row, "asset").to_owned();
        group.loan = linked.then(|| loan.to_owned());
        let lock = text(row, "role") == "collateral_lock";
        if lock {
            group.locks.push(id.to_owned())
        } else {
            group.returns.push(id.to_owned())
        }
        let Some((amount, at)) = leg else {
            group.invalid = true;
            group
                .invalid_transaction
                .get_or_insert_with(|| id.to_owned());
            continue;
        };
        group.invalid |= get(row, "excluded") != Some(&Value::from(0))
            || text(row, "direction") != if lock { "outbound" } else { "inbound" };
        group.remaining += if lock { amount } else { -amount };
        group.invalid |= group.remaining < 0;
        if group.invalid {
            group
                .invalid_transaction
                .get_or_insert_with(|| id.to_owned());
        }
        group.balances.push((at, group.remaining));
    }
    Ok(groups.into_values().collect())
}

pub fn needs_review(conn: &Connection, profile: &str) -> Result<bool> {
    Ok(first_unresolved(conn, profile)?.is_some())
}

pub fn first_unresolved(conn: &Connection, profile: &str) -> Result<Option<Collateral>> {
    Ok(collateral(conn, profile)?
        .into_iter()
        .find(Collateral::needs_review))
}

fn open_locks(conn: &Connection, profile: &str, marks: &[Value]) -> Result<Vec<Value>> {
    let mut open = BTreeMap::new();
    for group in collateral(conn, profile)? {
        if group.remaining != 0 || group.invalid {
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
