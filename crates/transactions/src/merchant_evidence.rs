//! Source-neutral merchant evidence: the invoices a sync read from a merchant
//! service (Coinos today), kept in the opt-in `merchant_evidence` tables with
//! the wallet rows each one names. Evidence only: nothing here changes a
//! transaction, a price, a balance or a journal input, and no journal, custody
//! decision or tax report reads these tables
//! (docs/reference/coinos.md#merchant-invoices).
//!
//! A record names the rows it belongs to by their `external_id` in the same
//! wallet, not by transaction id, so a book reset that re-imports the rows
//! finds them again.
use crate::sql::{error, rows, Result};
use kassiber_envelope::{dict, s, AppError};
use kassiber_pyjson::Value;
use kassiber_store::optional::{self, MERCHANT_EVIDENCE};
use kassiber_store::rusqlite::OptionalExtension;
use kassiber_store::rusqlite::{params, params_from_iter, types::Value as Sql, Connection};
use std::collections::BTreeSet;

/// Whether a fiat amount is the merchant's own figure or one Kassiber
/// computed from what the source stores (amount × rate).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Basis {
    Exact,
    Derived,
}

impl Basis {
    pub fn as_str(self) -> &'static str {
        match self {
            Basis::Exact => "exact",
            Basis::Derived => "derived",
        }
    }
}

/// Where an invoice stands: nothing received, received but unconfirmed,
/// part of its amount received, or paid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Open,
    Pending,
    Partial,
    Paid,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Open => "open",
            Status::Pending => "pending",
            Status::Partial => "partial",
            Status::Paid => "paid",
        }
    }
}

/// One line of an invoice: what was sold, its unit price (decimal text, in
/// the invoice's fiat currency) and how many.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub price: String,
    pub quantity: i64,
}

/// One merchant record as a source states it, already reduced to what may
/// be stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// The service (`coinos`).
    pub source: &'static str,
    /// What the record is (`invoice`).
    pub record_type: &'static str,
    /// The service's own id.
    pub external_id: String,
    /// The service's account the record belongs to, where it has several.
    pub account_ref: Option<String>,
    /// How it is paid (`lightning`, `bitcoin`, `liquid`, ...).
    pub rail: Option<&'static str>,
    pub status: Status,
    /// When it was created (`YYYY-MM-DDTHH:MM:SSZ`).
    pub occurred_at: String,
    /// The price; `None` for an invoice that takes any amount.
    pub amount_msat: Option<i64>,
    pub tip_msat: i64,
    pub received_msat: i64,
    pub pending_msat: i64,
    pub fiat_currency: Option<String>,
    /// The price in `fiat_currency`, and whether the source stated it.
    pub fiat_amount: Option<(String, Basis)>,
    /// Fiat per BTC, as the source stated it.
    pub fiat_rate: Option<String>,
    pub memo: Option<String>,
    pub items: Vec<Item>,
    /// The `external_id`s of the wallet's rows this record names.
    pub transactions: BTreeSet<String>,
}

/// What one sync read: the records it could read, and the source records
/// it skipped because they were malformed or unknown, each with a warning
/// naming it. A skipped record never stops the sync's rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Batch {
    pub records: Vec<Record>,
    pub skipped: i64,
    /// The source's evidence could not be read at all this sync (an error
    /// answer, or one that is not a list); its rows were still stored.
    pub unavailable: bool,
    pub warnings: Vec<String>,
}

/// What a store did, by record, plus the links it left out because more
/// than one included row of the wallet has the named external id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stored {
    pub inserted: i64,
    pub updated: i64,
    pub unchanged: i64,
    pub skipped: i64,
    pub ambiguous_links: i64,
    pub unavailable: bool,
    pub warnings: Vec<String>,
}

impl Stored {
    pub fn envelope(&self) -> Value {
        dict([
            ("inserted", Value::Int(self.inserted.into())),
            ("updated", Value::Int(self.updated.into())),
            ("unchanged", Value::Int(self.unchanged.into())),
            ("skipped", Value::Int(self.skipped.into())),
            ("ambiguous_links", Value::Int(self.ambiguous_links.into())),
            ("unavailable", Value::Bool(self.unavailable)),
            (
                "warnings",
                Value::List(self.warnings.iter().map(|w| s(w.as_str())).collect()),
            ),
        ])
    }
}

/// The included rows (not excluded) of `wallet` with `external_id`. A link
/// names a row only while exactly one matches: `--changed-rows import` can
/// store two rows under one id, and the evidence then names neither.
const MATCHES: &str =
    "SELECT COUNT(*) FROM transactions WHERE wallet_id=? AND external_id=? AND excluded=0";

/// The columns a later read may change, in table order.
const COLUMNS: [&str; 14] = [
    "account_ref",
    "rail",
    "status",
    "occurred_at",
    "amount_msat",
    "tip_msat",
    "received_msat",
    "pending_msat",
    "fiat_currency",
    "fiat_amount",
    "fiat_amount_basis",
    "fiat_rate",
    "memo",
    "items_json",
];

fn text(value: Option<&str>) -> Sql {
    value.map_or(Sql::Null, |v| Sql::Text(v.to_owned()))
}

fn columns(record: &Record) -> Result<Vec<Sql>> {
    let items = Value::List(
        record
            .items
            .iter()
            .map(|item| {
                dict([
                    ("name", s(item.name.as_str())),
                    ("price", s(item.price.as_str())),
                    ("quantity", Value::Int(item.quantity.into())),
                ])
            })
            .collect(),
    );
    let items = kassiber_pyjson::dumps(&items, &Default::default())
        .map_err(|_| AppError::new("internal_error", "Merchant items could not be encoded"))?;
    let (fiat_amount, basis) = match &record.fiat_amount {
        Some((amount, basis)) => (Some(amount.as_str()), Some(basis.as_str())),
        None => (None, None),
    };
    Ok(vec![
        text(record.account_ref.as_deref()),
        text(record.rail),
        text(Some(record.status.as_str())),
        text(Some(&record.occurred_at)),
        record.amount_msat.map_or(Sql::Null, Sql::Integer),
        Sql::Integer(record.tip_msat),
        Sql::Integer(record.received_msat),
        Sql::Integer(record.pending_msat),
        text(record.fiat_currency.as_deref()),
        text(fiat_amount),
        text(basis),
        text(record.fiat_rate.as_deref()),
        text(record.memo.as_deref()),
        Sql::Text(items),
    ])
}

/// Stores a sync's `batch` for `wallet`, inside the caller's write
/// transaction, after the sync's rows: new records are inserted, changed
/// ones updated (with the rows they name replaced), the rest left as they
/// are. A record names a row only when exactly one included row of the
/// wallet has its external id; an ambiguous link is left out, counted and
/// warned about. Records the source no longer lists stay. Creates the
/// opt-in tables on first use only.
pub fn store(
    conn: &Connection,
    profile: &str,
    wallet: &str,
    batch: &Batch,
    next_id: &mut dyn FnMut() -> Result<String>,
    now: &str,
) -> Result<Stored> {
    let mut stored = Stored {
        skipped: batch.skipped,
        unavailable: batch.unavailable,
        warnings: batch.warnings.clone(),
        ..Stored::default()
    };
    if batch.records.is_empty() {
        return Ok(stored);
    }
    optional::ensure(conn, MERCHANT_EVIDENCE).map_err(|e| AppError::new(e.code, e.message))?;
    let names = COLUMNS.join(",");
    for record in &batch.records {
        let values = columns(record)?;
        let mut links = BTreeSet::new();
        for external_id in &record.transactions {
            let matches: i64 = conn
                .query_row(MATCHES, params![wallet, external_id], |r| r.get(0))
                .map_err(error)?;
            if matches > 1 {
                stored.ambiguous_links += 1;
                stored.warnings.push(format!(
                    "{} {} '{}' names '{}', which {matches} rows of the wallet share; it is not linked",
                    record.source, record.record_type, record.external_id, external_id
                ));
            } else {
                links.insert(external_id.clone());
            }
        }
        let existing = conn
            .query_row(
                &format!("SELECT id,{names} FROM merchant_evidence_records WHERE wallet_id=? AND source=? AND record_type=? AND external_id=?"),
                params![wallet, record.source, record.record_type, record.external_id],
                |row| {
                    let id: String = row.get(0)?;
                    let current = (1..=COLUMNS.len())
                        .map(|i| row.get::<_, Sql>(i))
                        .collect::<std::result::Result<Vec<_>, _>>()?;
                    Ok((id, current))
                },
            )
            .optional()
            .map_err(error)?;
        let id = match existing {
            None => {
                let id = next_id()?;
                let placeholders = vec!["?"; COLUMNS.len()].join(",");
                let mut bound = vec![
                    Sql::Text(id.clone()),
                    Sql::Text(profile.to_owned()),
                    Sql::Text(wallet.to_owned()),
                    Sql::Text(record.source.to_owned()),
                    Sql::Text(record.record_type.to_owned()),
                    Sql::Text(record.external_id.clone()),
                ];
                bound.extend(values);
                bound.extend([Sql::Text(now.to_owned()), Sql::Text(now.to_owned())]);
                bound.push(Sql::Text(wallet.to_owned()));
                let inserted = conn
                    .execute(
                        &format!(
                            "INSERT INTO merchant_evidence_records(id,workspace_id,profile_id,wallet_id,source,record_type,external_id,{names},created_at,updated_at) \
                             SELECT ?1,workspace_id,?2,?3,?4,?5,?6,{placeholders},?,? FROM wallets WHERE id=? AND profile_id=?2"
                        ),
                        params_from_iter(bound),
                    )
                    .map_err(error)?;
                if inserted != 1 {
                    return Err(AppError::new(
                        "internal_error",
                        "Merchant evidence names a wallet outside this book",
                    ));
                }
                stored.inserted += 1;
                id
            }
            Some((id, current)) => {
                if current == values && linked(conn, &id)? == links {
                    stored.unchanged += 1;
                    continue;
                }
                let assignments = COLUMNS.map(|c| format!("{c}=?")).join(",");
                let mut bound = values;
                bound.extend([Sql::Text(now.to_owned()), Sql::Text(id.clone())]);
                conn.execute(
                    &format!("UPDATE merchant_evidence_records SET {assignments},updated_at=? WHERE id=?"),
                    params_from_iter(bound),
                )
                .map_err(error)?;
                conn.execute(
                    "DELETE FROM merchant_evidence_links WHERE record_id=?",
                    [&id],
                )
                .map_err(error)?;
                stored.updated += 1;
                id
            }
        };
        for external_id in &links {
            conn.execute(
                "INSERT INTO merchant_evidence_links(record_id,transaction_external_id) VALUES(?,?)",
                [&id, external_id],
            )
            .map_err(error)?;
        }
    }
    Ok(stored)
}

fn linked(conn: &Connection, record: &str) -> Result<BTreeSet<String>> {
    let mut statement = conn
        .prepare("SELECT transaction_external_id FROM merchant_evidence_links WHERE record_id=?")
        .map_err(error)?;
    let ids = statement
        .query_map([record], |row| row.get(0))
        .map_err(error)?
        .collect::<std::result::Result<_, _>>()
        .map_err(error);
    ids
}

/// Which records a read lists.
#[derive(Clone, Copy, Debug, Default)]
pub struct Filter<'a> {
    /// Only this wallet's records.
    pub wallet_id: Option<&'a str>,
    /// Only the records that name this transaction (its id).
    pub transaction_id: Option<&'a str>,
    /// At most this many, newest first.
    pub limit: i64,
}

/// The profile's merchant records, newest first, each with the rows it
/// names: `transaction_id` is the one included row with that external id,
/// null while none is stored or, `ambiguous`, while several share it (as
/// after a reset re-imported a row twice). A book that never stored any
/// has none.
pub fn list(conn: &Connection, profile: &str, filter: Filter<'_>) -> Result<Value> {
    if !optional::present(conn, MERCHANT_EVIDENCE).map_err(|e| AppError::new(e.code, e.message))? {
        return Ok(Value::List(vec![]));
    }
    let limit = if filter.limit <= 0 {
        100
    } else {
        filter.limit.min(1000)
    };
    let selected = rows(
        conn,
        "SELECT r.*, w.label AS wallet_label FROM merchant_evidence_records r JOIN wallets w ON w.id=r.wallet_id \
         WHERE r.profile_id=?1 AND (?2 IS NULL OR r.wallet_id=?2) \
           AND (?3 IS NULL OR EXISTS (SELECT 1 FROM merchant_evidence_links l JOIN transactions t \
                ON t.wallet_id=r.wallet_id AND t.external_id=l.transaction_external_id AND t.excluded=0 \
                WHERE l.record_id=r.id AND t.id=?3 AND (SELECT COUNT(*) FROM transactions o \
                  WHERE o.wallet_id=r.wallet_id AND o.external_id=l.transaction_external_id AND o.excluded=0)=1)) \
         ORDER BY r.occurred_at DESC, r.id DESC LIMIT ?4",
        params![profile, filter.wallet_id, filter.transaction_id, limit],
    )?;
    let mut out = Vec::with_capacity(selected.len());
    for row in selected {
        let field = |key: &str| {
            kassiber_envelope::get(&row, key)
                .cloned()
                .unwrap_or(Value::Null)
        };
        let id = kassiber_envelope::py_str(&field("id"));
        let names = rows(
            conn,
            "SELECT external_id, CASE WHEN matches=1 THEN only_id END AS transaction_id, matches>1 AS ambiguous FROM ( \
               SELECT l.transaction_external_id AS external_id, \
                 (SELECT COUNT(*) FROM transactions t WHERE t.wallet_id=r.wallet_id AND t.external_id=l.transaction_external_id AND t.excluded=0) AS matches, \
                 (SELECT MIN(t.id) FROM transactions t WHERE t.wallet_id=r.wallet_id AND t.external_id=l.transaction_external_id AND t.excluded=0) AS only_id \
               FROM merchant_evidence_links l JOIN merchant_evidence_records r ON r.id=l.record_id \
               WHERE l.record_id=?) ORDER BY external_id",
            [&id],
        )?;
        let items = match field("items_json") {
            Value::Str(raw) => kassiber_pytext::loads(raw.as_str().unwrap_or("[]"))
                .map_err(|_| AppError::new("validation", "Stored merchant items are not JSON"))?,
            _ => Value::List(vec![]),
        };
        out.push(dict([
            ("id", field("id")),
            ("source", field("source")),
            ("record_type", field("record_type")),
            ("external_id", field("external_id")),
            ("wallet_id", field("wallet_id")),
            ("wallet", field("wallet_label")),
            ("account_ref", field("account_ref")),
            ("rail", field("rail")),
            ("status", field("status")),
            ("occurred_at", field("occurred_at")),
            ("amount_msat", field("amount_msat")),
            ("tip_msat", field("tip_msat")),
            ("received_msat", field("received_msat")),
            ("pending_msat", field("pending_msat")),
            (
                "fiat",
                dict([
                    ("currency", field("fiat_currency")),
                    ("amount", field("fiat_amount")),
                    ("basis", field("fiat_amount_basis")),
                    ("rate", field("fiat_rate")),
                ]),
            ),
            ("memo", field("memo")),
            ("items", items),
            (
                "transactions",
                Value::List(
                    names
                        .into_iter()
                        .map(|link| {
                            let get = |key: &str| {
                                kassiber_envelope::get(&link, key)
                                    .cloned()
                                    .unwrap_or(Value::Null)
                            };
                            dict([
                                ("external_id", get("external_id")),
                                ("transaction_id", get("transaction_id")),
                                (
                                    "ambiguous",
                                    Value::Bool(get("ambiguous") == Value::Int(1.into())),
                                ),
                            ])
                        })
                        .collect(),
                ),
            ),
            ("updated_at", field("updated_at")),
        ]));
    }
    Ok(Value::List(out))
}
