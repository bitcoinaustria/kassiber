//! Sends stored with an outdated reading of their fee (`fee-inclusive-sends-v1`).
//!
//! Ledger Live's Bitcoin `OUT` amount and Phoenix's payment-out amount are
//! the wallet debit with the fee already in it; builds before 2026-12-01
//! stored them with `amount_includes_fee = 0`, so every such send counted its
//! fee twice. Those builds also read any non-empty generic `amount_includes_fee`
//! text (`"false"`, `"0"`) as true. Opening a book repairs, once, every row
//! whose stored raw record proves the old reading: the record is the
//! importer's own and reproduces the stored amount and fee exactly. A row a
//! reviewed custody component anchors keeps its committed evidence, and a row
//! the record cannot prove is left as stored; both are held for review
//! ([`held`], `fee_reading_needs_reimport`) until a re-import or the user
//! corrects them. See docs/reference/database-compatibility.md.
use crate::{layout::python_value, map_sqlite_error, Error, ErrorKind, Result};
use kassiber_pydecimal::{Context, Decimal, Rounding};
use kassiber_pyjson::{dumps, Options};
use rusqlite::{Connection, TransactionBehavior};
use serde_json::{Map, Value};

pub const MIGRATION: &str = "fee-inclusive-sends-v1";
/// The report-blocking hold of a row whose fee reading cannot be repaired.
pub const HOLD_REASON: &str = "fee_reading_needs_reimport";

/// Which importer's reading a row carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    LedgerLive,
    Phoenix,
    Generic,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::LedgerLive => "Ledger Live",
            Source::Phoenix => "Phoenix",
            Source::Generic => "generic CSV/JSON",
        }
    }
}

/// What the stored row needs under the current reading.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reading {
    /// Stored as the importer reads it today.
    Current,
    /// The raw record proves the old reading; the flag becomes this value.
    Repair(Source, bool),
    /// The row may carry the old reading and nothing proves the right one.
    Unprovable(Source, &'static str),
}

/// The stored facts [`classify`] reads.
pub struct Row<'a> {
    pub direction: &'a str,
    pub asset: &'a str,
    pub amount: i64,
    pub fee: i64,
    pub includes_fee: bool,
    pub raw_json: &'a str,
    /// The `source_format` of an import run that stored the row, if any.
    pub batch_format: Option<&'a str>,
}

const CTX: Context = Context::new(32, Rounding::HalfEven);

/// A file column's name as the Ledger Live importer compares it.
fn column(key: &str) -> String {
    kassiber_pytext::lower(key)
        .replace('ſ', "s")
        .replace('ß', "ss")
        .split(|c: char| kassiber_pytext::is_space(u32::from(c)))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn text_of<'a>(raw: &'a Map<String, Value>, name: &str) -> Option<&'a str> {
    raw.iter()
        .find(|(key, _)| column(key) == name)
        .and_then(|(_, value)| value.as_str())
}

/// `msat(abs(value))` as the importers store a BTC decimal.
fn btc_msat(text: &str) -> Option<i64> {
    let value: Decimal = kassiber_pytext::strip(text).parse().ok()?;
    let value = value.abs(&CTX).ok()?;
    let msat = value
        .mul(&Decimal::from(100_000_000_000_i64), &CTX)
        .ok()?
        .quantize(0, &Context::new(1000, Rounding::HalfUp))
        .ok()?;
    msat.to_fixed_string().ok()?.parse().ok()
}

fn integer(raw: &Map<String, Value>, key: &str) -> Option<i64> {
    match raw.get(key) {
        None | Some(Value::Null) => Some(0),
        Some(Value::String(text)) if kassiber_pytext::strip(text).is_empty() => Some(0),
        Some(Value::String(text)) => kassiber_pytext::strip(text).parse().ok(),
        Some(Value::Number(n)) => n.as_i64(),
        _ => None,
    }
}

/// The generic `amount_includes_fee` text a file wrote, read as today's
/// importer reads it (`None`: refused today).
pub fn flag_text(value: &Value) -> Option<bool> {
    match value {
        Value::Null => Some(false),
        Value::Bool(b) => Some(*b),
        Value::Number(n) => match n.as_i64() {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        },
        Value::String(text) => {
            match kassiber_pytext::lower(kassiber_pytext::strip(text)).as_str() {
                "" | "false" | "0" | "no" => Some(false),
                "true" | "1" | "yes" => Some(true),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Whether `raw` is a Ledger Live operation record (its required columns).
fn ledger_record(raw: &Map<String, Value>) -> bool {
    ["operation type", "operation amount", "currency ticker"]
        .iter()
        .all(|name| text_of(raw, name).is_some())
}

/// Whether `raw` is a Phoenix CSV payment record.
fn phoenix_record(raw: &Map<String, Value>) -> bool {
    ["id", "type", "amount_msat", "date"]
        .iter()
        .all(|key| raw.contains_key(*key))
}

/// Whether `raw` is a Strike CSV record: only that importer adds
/// `_strike_lightning` to the export's row.
fn strike_record(raw: &Map<String, Value>) -> bool {
    raw.get("_strike_lightning").is_some_and(Value::is_boolean)
        && ["reference", "amount btc"]
            .iter()
            .all(|name| text_of(raw, name).is_some())
}

/// Whether the stored record of a row is the `format` importer's own
/// (`ledgerlive_csv`, `phoenix_csv`, `strike_csv`): proof an import of that
/// format stored it, also for rows from before import runs were recorded.
pub fn record_of(raw_json: &str, format: &str) -> bool {
    let Ok(Value::Object(raw)) = serde_json::from_str::<Value>(raw_json) else {
        return false;
    };
    match format {
        "ledgerlive_csv" => ledger_record(&raw),
        "phoenix_csv" => phoenix_record(&raw),
        "strike_csv" => strike_record(&raw),
        _ => false,
    }
}

/// How the current importers read the stored `row`.
pub fn classify(row: &Row<'_>) -> Reading {
    let raw = match serde_json::from_str::<Value>(row.raw_json) {
        Ok(Value::Object(raw)) => Some(raw),
        _ => None,
    };
    let outbound = row.direction.eq_ignore_ascii_case("outbound");
    let old_send = outbound && row.fee > 0 && !row.includes_fee;
    if let Some(raw) = &raw {
        if ledger_record(raw) {
            if !old_send
                || !row.asset.eq_ignore_ascii_case("BTC") && !row.asset.eq_ignore_ascii_case("LBTC")
            {
                return Reading::Current;
            }
            let operation = kassiber_pytext::lower(kassiber_pytext::strip(
                text_of(raw, "operation type").unwrap_or_default(),
            ));
            let amount = text_of(raw, "operation amount").and_then(btc_msat);
            let fee = text_of(raw, "operation fees").and_then(btc_msat);
            return if ["out", "send", "sent"].contains(&operation.as_str())
                && amount == Some(row.amount)
                && fee == Some(row.fee)
                && row.fee <= row.amount
            {
                Reading::Repair(Source::LedgerLive, true)
            } else {
                Reading::Unprovable(
                    Source::LedgerLive,
                    "its stored record does not reproduce the send's amount and fee",
                )
            };
        }
        if phoenix_record(raw) {
            if !old_send {
                return Reading::Current;
            }
            let amount = integer(raw, "amount_msat");
            let mining = integer(raw, "mining_fee_sat");
            let service = integer(raw, "service_fee_msat");
            return match (amount, mining, service) {
                (Some(amount), Some(mining), Some(service))
                    if amount < 0
                        && mining >= 0
                        && service >= 0
                        && amount.checked_neg() == Some(row.amount)
                        && mining
                            .checked_mul(1000)
                            .and_then(|m| m.checked_add(service))
                            == Some(row.fee)
                        && row.fee <= row.amount =>
                {
                    Reading::Repair(Source::Phoenix, true)
                }
                _ => Reading::Unprovable(
                    Source::Phoenix,
                    "its stored record does not reproduce the payment's amount and fees",
                ),
            };
        }
        // The statement a generic import took from the file for a blank
        // cell (`_kassiber_amount_includes_fee`): the row's reading as the
        // user stated it, whatever the cell says.
        if let Some(Value::Bool(stated)) = raw.get("_kassiber_amount_includes_fee") {
            return if *stated == row.includes_fee {
                Reading::Current
            } else {
                Reading::Unprovable(
                    Source::Generic,
                    "its stored flag differs from the file's statement",
                )
            };
        }
        if let Some(value) = raw.get("amount_includes_fee") {
            return match flag_text(value) {
                Some(flag) if flag == row.includes_fee => Reading::Current,
                // The only state the old generic reading (`!text.is_empty()`)
                // explains: a non-empty text that reads false today, stored
                // as true, by a generic import (or one recorded before import
                // runs named their format). Any other mismatch holds.
                Some(false)
                    if row.includes_fee
                        && matches!(value, Value::String(text) if !text.is_empty())
                        && matches!(row.batch_format, None | Some("csv" | "json")) =>
                {
                    Reading::Repair(Source::Generic, false)
                }
                Some(_) => Reading::Unprovable(
                    Source::Generic,
                    "its stored flag differs from the file's value",
                ),
                None => Reading::Unprovable(
                    Source::Generic,
                    "the file's amount_includes_fee is neither true nor false",
                ),
            };
        }
    }
    match row.batch_format {
        Some("ledgerlive_csv") if old_send => Reading::Unprovable(
            Source::LedgerLive,
            "its stored record is not the Ledger Live operation",
        ),
        Some("phoenix_csv") if old_send => Reading::Unprovable(
            Source::Phoenix,
            "its stored record is not the Phoenix payment",
        ),
        _ => Reading::Current,
    }
}

/// Rows that may carry an outdated reading: outgoing fee-bearing rows not
/// marked fee-inclusive whose record or import run is Ledger Live's or
/// Phoenix's, and rows whose record names a generic `amount_includes_fee`.
const CANDIDATES: &str = "SELECT t.id, t.profile_id, t.workspace_id, t.direction, t.asset, \
    t.amount, t.fee, coalesce(t.amount_includes_fee, 0), t.raw_json, t.excluded, \
    (SELECT b.source_format FROM import_batch_transactions m JOIN import_batches b ON b.id = m.batch_id \
       WHERE m.transaction_id = t.id AND b.source_format IN ('ledgerlive_csv', 'phoenix_csv') LIMIT 1) \
    FROM transactions t \
    WHERE (?1 IS NULL OR t.profile_id = ?1) AND ( \
      (lower(coalesce(t.direction, '')) = 'outbound' AND coalesce(t.fee, 0) > 0 \
        AND coalesce(t.amount_includes_fee, 0) = 0 \
        AND (instr(lower(coalesce(t.raw_json, '')), 'operation') > 0 \
          OR instr(coalesce(t.raw_json, ''), 'amount_msat') > 0 \
          OR EXISTS (SELECT 1 FROM import_batch_transactions m JOIN import_batches b ON b.id = m.batch_id \
            WHERE m.transaction_id = t.id AND b.source_format IN ('ledgerlive_csv', 'phoenix_csv')))) \
      OR instr(coalesce(t.raw_json, ''), 'amount_includes_fee') > 0) \
    ORDER BY t.profile_id, t.id";

/// A candidate row and its reading.
pub struct Classified {
    pub id: String,
    pub profile_id: String,
    pub workspace_id: String,
    pub excluded: bool,
    pub reading: Reading,
}

fn table(conn: &Connection, name: &str) -> Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?)",
        [name],
        |r| r.get(0),
    )
    .map_err(map_sqlite_error)
}

/// Every candidate row of `profile` (all profiles for `None`) whose reading
/// is not current.
pub fn scan(conn: &Connection, profile: Option<&str>) -> Result<Vec<Classified>> {
    if !table(conn, "import_batch_transactions")? || !table(conn, "import_batches")? {
        return Ok(Vec::new());
    }
    let mut statement = conn.prepare(CANDIDATES).map_err(map_sqlite_error)?;
    let rows = statement
        .query_map([profile], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                r.get::<_, Option<i64>>(5)?.unwrap_or(0),
                r.get::<_, Option<i64>>(6)?.unwrap_or(0),
                r.get::<_, i64>(7)? != 0,
                r.get::<_, Option<String>>(8)?.unwrap_or_default(),
                r.get::<_, Option<i64>>(9)?.unwrap_or(0) != 0,
                r.get::<_, Option<String>>(10)?,
            ))
        })
        .map_err(map_sqlite_error)?;
    let mut out = Vec::new();
    for row in rows {
        let (
            id,
            profile_id,
            workspace_id,
            direction,
            asset,
            amount,
            fee,
            includes_fee,
            raw_json,
            excluded,
            batch,
        ) = row.map_err(map_sqlite_error)?;
        let reading = classify(&Row {
            direction: &direction,
            asset: &asset,
            amount,
            fee,
            includes_fee,
            raw_json: &raw_json,
            batch_format: batch.as_deref(),
        });
        if reading != Reading::Current {
            out.push(Classified {
                id,
                profile_id,
                workspace_id,
                excluded,
                reading,
            });
        }
    }
    Ok(out)
}

/// Whether an active reviewed custody component anchors transaction `id`.
pub fn reviewed(conn: &Connection, id: &str) -> Result<bool> {
    if !table(conn, "custody_component_legs")? || !table(conn, "custody_components")? {
        return Ok(false);
    }
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM custody_component_legs l
             JOIN custody_components c ON c.id = l.component_id
             WHERE c.state = 'active' AND ?1 IN (l.transaction_id, l.anchor_transaction_id))",
        [id],
        |r| r.get(0),
    )
    .map_err(map_sqlite_error)
}

/// A held row: (transaction id, workspace id, source, why).
pub type Held = (String, String, Source, String);

/// The active rows of `profile` still carrying an outdated fee reading: a
/// provable one a reviewed component keeps, or one nothing proves. Each
/// blocks reports (`fee_reading_needs_reimport`) until a re-import of its
/// export, or the user, corrects it.
pub fn held(conn: &Connection, profile: &str) -> Result<Vec<Held>> {
    let mut out = Vec::new();
    for row in scan(conn, Some(profile))? {
        if row.excluded {
            continue;
        }
        match row.reading {
            Reading::Repair(source, _) => {
                let why = if reviewed(conn, &row.id)? {
                    "a reviewed custody component keeps its earlier reading"
                } else {
                    "it was stored with the earlier reading"
                };
                out.push((row.id, row.workspace_id, source, why.to_owned()))
            }
            Reading::Unprovable(source, why) => {
                out.push((row.id, row.workspace_id, source, why.to_owned()))
            }
            Reading::Current => {}
        }
    }
    Ok(out)
}

/// `fee-inclusive-sends-v1`: repair every provable row not anchored by a
/// reviewed component, record the audit row and invalidate every processed
/// book with a repaired or held row, all in one transaction. A book without
/// such rows is untouched and gets no audit row.
pub(crate) fn migrate(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    let applied = "SELECT EXISTS(SELECT 1 FROM schema_migration_audits WHERE migration_name=?)";
    if conn
        .query_row(applied, [MIGRATION], |r| r.get::<_, bool>(0))
        .map_err(map_sqlite_error)?
        || scan(conn, None)?.is_empty()
    {
        return Ok(());
    }
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(map_sqlite_error)?;
    if tx
        .query_row(applied, [MIGRATION], |r| r.get::<_, bool>(0))
        .map_err(map_sqlite_error)?
    {
        return Ok(());
    }
    let rows = scan(&tx, None)?;
    let mut repaired = [0_i64; 3];
    let mut held = 0_i64;
    let mut profiles = std::collections::BTreeSet::new();
    for row in &rows {
        match row.reading {
            Reading::Repair(source, flag) if !reviewed(&tx, &row.id)? => {
                tx.execute(
                    "UPDATE transactions SET amount_includes_fee = ?1 WHERE id = ?2",
                    rusqlite::params![i64::from(flag), row.id],
                )
                .map_err(map_sqlite_error)?;
                repaired[source as usize] += 1;
            }
            _ if row.excluded => continue,
            _ => held += 1,
        }
        profiles.insert(row.profile_id.clone());
    }
    if profiles.is_empty() {
        return Ok(());
    }
    let impact = python_value(&serde_json::json!({
        "schema_version": 1,
        "migration": MIGRATION,
        "affected_profile_count": profiles.len(),
        "repaired_ledgerlive_rows": repaired[Source::LedgerLive as usize],
        "repaired_phoenix_rows": repaired[Source::Phoenix as usize],
        "repaired_generic_rows": repaired[Source::Generic as usize],
        "held_rows": held,
        "explanation": "Marks Ledger Live Bitcoin sends and Phoenix payments out fee-inclusive (their amount is the wallet debit with the fee in it) and corrects generic amount_includes_fee values earlier builds read as true, for every row whose stored raw record proves it; rows a reviewed custody component anchors, or that the record cannot prove, keep their values and are held (fee_reading_needs_reimport). Processed books with such rows are marked stale so journals rebuild.",
    }));
    let impact = dumps(&impact, &Options::default().sort_keys(true))
        .map_err(|_| Error::new(ErrorKind::Validation, "invalid migration audit JSON"))?;
    observer(&format!("{MIGRATION}.before_audit"))?;
    tx.execute(
        "INSERT INTO schema_migration_audits(id,migration_name,schema_version,impact_json,created_at) VALUES(?1,?1,1,?2,strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
        [MIGRATION, &impact],
    )
    .map_err(map_sqlite_error)?;
    for profile in &profiles {
        tx.execute(
            "UPDATE profiles SET last_processed_at = NULL,
                last_processed_tx_count = 0, journal_input_version = journal_input_version + 1,
                ownership_review_counts_json = NULL
             WHERE id = ?1 AND (last_processed_at IS NOT NULL
                OR EXISTS (SELECT 1 FROM journal_entries WHERE profile_id = profiles.id))",
            [profile],
        )
        .map_err(map_sqlite_error)?;
    }
    observer(&format!("{MIGRATION}.before_commit"))?;
    tx.commit().map_err(map_sqlite_error)?;
    observer(&format!("{MIGRATION}.after_commit"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book() -> (tempfile::TempDir, crate::Book) {
        let root = tempfile::tempdir().unwrap();
        let book = crate::Book::create(root.path(), None).unwrap();
        (root, book)
    }

    const LEDGER_OUT: &str = r#"{"Operation Date": "2025-01-02", "Currency Ticker": "BTC", "Operation Type": "OUT", "Operation Amount": "-0.00200000", "Operation Fees": "0.00001000", "Operation Hash": "h"}"#;
    const LEDGER_ODD: &str = r#"{"Operation Date": "2025-01-02", "Currency Ticker": "BTC", "Operation Type": "OUT", "Operation Amount": "($0.002)", "Operation Fees": "0.00001000", "Operation Hash": "h"}"#;
    const PHOENIX_OUT: &str = r#"{"date": "2025-01-01", "id": "p", "type": "lightning_sent", "amount_msat": "-101000", "mining_fee_sat": "0", "service_fee_msat": "1000"}"#;
    const PHOENIX_IN: &str = r#"{"date": "2025-01-01", "id": "p", "type": "lightning_received", "amount_msat": "97000", "mining_fee_sat": "1", "service_fee_msat": "2000"}"#;

    /// Profiles: `fixed` (processed, all repairable), `held` (processed,
    /// one reviewed and one unprovable row), `clean` (processed, nothing to
    /// do) and `fresh` (never processed, one repairable row).
    fn seed(conn: &Connection) {
        let tx = |id: &str,
                  profile: &str,
                  direction: &str,
                  amount: i64,
                  fee: i64,
                  flag: i64,
                  raw: &str| {
            format!("('{id}','ws','{profile}','w{profile}','f{id}','2025-01-02','{direction}','BTC',{amount},{fee},{flag},'{}',0,'fixed')", raw.replace('\'', "''"))
        };
        let rows = [
            tx(
                "ledger",
                "fixed",
                "outbound",
                200_000_000,
                1_000_000,
                0,
                LEDGER_OUT,
            ),
            tx(
                "phoenix",
                "fixed",
                "outbound",
                101_000,
                1_000,
                0,
                PHOENIX_OUT,
            ),
            tx("received", "fixed", "inbound", 97_000, 3_000, 0, PHOENIX_IN),
            tx(
                "generic-false",
                "fixed",
                "outbound",
                1_000,
                10,
                1,
                r#"{"amount_includes_fee": "false"}"#,
            ),
            tx(
                "generic-true",
                "fixed",
                "outbound",
                1_000,
                10,
                1,
                r#"{"amount_includes_fee": "yes"}"#,
            ),
            tx(
                "generic-bool",
                "fixed",
                "outbound",
                1_000,
                10,
                0,
                r#"{"amount_includes_fee": false}"#,
            ),
            tx(
                "reviewed",
                "held",
                "outbound",
                200_000_000,
                1_000_000,
                0,
                LEDGER_OUT,
            ),
            tx(
                "odd",
                "held",
                "outbound",
                200_000_000,
                1_000_000,
                0,
                LEDGER_ODD,
            ),
            tx(
                "ambiguous",
                "held",
                "outbound",
                1_000,
                10,
                1,
                r#"{"amount_includes_fee": "maybe"}"#,
            ),
            tx(
                "current",
                "clean",
                "outbound",
                200_000_000,
                1_000_000,
                1,
                LEDGER_OUT,
            ),
            tx(
                "chain",
                "clean",
                "outbound",
                1_000,
                10,
                0,
                r#"{"txid": "t"}"#,
            ),
            tx(
                "unprocessed",
                "fresh",
                "outbound",
                101_000,
                1_000,
                0,
                PHOENIX_OUT,
            ),
        ];
        conn.execute_batch(&format!(
            "INSERT INTO workspaces VALUES('ws','synthetic','fixed');
             INSERT INTO profiles(id,workspace_id,label,tax_country,gains_algorithm,last_processed_at,last_processed_tx_count,created_at) VALUES
               ('fixed','ws','F','generic','FIFO','fixed',3,'fixed'),('held','ws','H','generic','FIFO','fixed',3,'fixed'),
               ('clean','ws','C','generic','FIFO','fixed',2,'fixed'),('fresh','ws','N','generic','FIFO',NULL,0,'fixed');
             INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES
               ('wfixed','ws','fixed','W','custom','fixed'),('wheld','ws','held','W','custom','fixed'),
               ('wclean','ws','clean','W','custom','fixed'),('wfresh','ws','fresh','W','custom','fixed');
             INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,fee,amount_includes_fee,raw_json,excluded,created_at) VALUES {};
             INSERT INTO custody_components(id,lineage_id,workspace_id,profile_id,revision,component_type,state,created_at) VALUES('cc','cc','ws','held',1,'transfer','active','fixed');
             INSERT INTO custody_component_legs(id,component_id,workspace_id,profile_id,ordinal,role,rail,asset,exposure,conservation_unit,amount_msat,transaction_id,created_at) VALUES('leg','cc','ws','held',0,'source','bitcoin','BTC','btc','msat',1,'reviewed','fixed');",
            rows.join(",")
        ))
        .unwrap();
    }

    fn flags(conn: &Connection) -> Vec<(String, i64)> {
        conn.prepare("SELECT id, amount_includes_fee FROM transactions ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn upgrade_repairs_provable_rows_holds_the_rest_and_runs_once() {
        let (_root, mut book) = book();
        seed(&book.connection);
        migrate(&mut book.connection, &mut |_| Ok(())).unwrap();
        let after_first = book.connection.total_changes();
        migrate(&mut book.connection, &mut |_| Ok(())).unwrap();
        assert_eq!(book.connection.total_changes(), after_first);
        let flag = |id: &str| -> i64 {
            flags(&book.connection)
                .into_iter()
                .find(|(row, _)| row == id)
                .unwrap()
                .1
        };
        // Repaired: the record reproduces the stored amount and fee.
        assert_eq!(flag("ledger"), 1);
        assert_eq!(flag("phoenix"), 1);
        assert_eq!(flag("unprocessed"), 1);
        assert_eq!(flag("generic-false"), 0);
        // Untouched: already read as today, a receipt, a chain row.
        assert_eq!(flag("generic-true"), 1);
        assert_eq!(flag("generic-bool"), 0);
        assert_eq!(flag("received"), 0);
        assert_eq!(flag("current"), 1);
        assert_eq!(flag("chain"), 0);
        // Kept and held: a reviewed row, an unprovable one, an ambiguous flag.
        assert_eq!(flag("reviewed"), 0);
        assert_eq!(flag("odd"), 0);
        assert_eq!(flag("ambiguous"), 1);
        let profiles: Vec<(String, Option<String>, i64)> = book
            .connection
            .prepare("SELECT id,last_processed_at,journal_input_version FROM profiles ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        assert_eq!(
            profiles,
            [
                ("clean".to_owned(), Some("fixed".to_owned()), 0),
                ("fixed".to_owned(), None, 1),
                ("fresh".to_owned(), None, 0),
                ("held".to_owned(), None, 1),
            ]
        );
        let audit: String = book
            .connection
            .query_row(
                "SELECT impact_json FROM schema_migration_audits WHERE id=?",
                [MIGRATION],
                |r| r.get(0),
            )
            .unwrap();
        for part in [
            r#""affected_profile_count": 3"#,
            r#""repaired_ledgerlive_rows": 1"#,
            r#""repaired_phoenix_rows": 2"#,
            r#""repaired_generic_rows": 1"#,
            r#""held_rows": 3"#,
        ] {
            assert!(audit.contains(part), "{audit}");
        }
        // The holds stay until the rows are corrected.
        let held_ids = |profile: &str| -> Vec<String> {
            held(&book.connection, profile)
                .unwrap()
                .into_iter()
                .map(|(id, ..)| id)
                .collect()
        };
        assert_eq!(held_ids("held"), ["ambiguous", "odd", "reviewed"]);
        assert!(held_ids("fixed").is_empty());
        assert!(held_ids("clean").is_empty());
        book.connection
            .execute_batch("UPDATE transactions SET amount_includes_fee=1 WHERE id IN ('reviewed','odd'); UPDATE transactions SET excluded=1 WHERE id='ambiguous';")
            .unwrap();
        assert!(held_ids("held").is_empty());
    }

    #[test]
    fn the_audit_row_is_one_this_build_verifies() {
        let (_root, mut book) = book();
        book.connection
            .execute_batch(&format!(
                "INSERT INTO workspaces VALUES('ws','synthetic','fixed');
                 INSERT INTO profiles(id,workspace_id,label,tax_country,gains_algorithm,last_processed_at,created_at) VALUES('p','ws','P','generic','FIFO','fixed','fixed');
                 INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('w','ws','p','W','custom','fixed');
                 INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,fee,amount_includes_fee,raw_json,created_at) VALUES('t','ws','p','w','f','2025','outbound','BTC',200000000,1000000,0,'{}','fixed');",
                LEDGER_OUT.replace('\'', "''")
            ))
            .unwrap();
        migrate(&mut book.connection, &mut |_| Ok(())).unwrap();
        assert_eq!(flags(&book.connection), [("t".to_owned(), 1)]);
        crate::schema::verify(&book.connection).unwrap();
    }

    #[test]
    fn classify_reads_phoenix_fee_fields_exactly() {
        fn row(amount: i64, fee: i64, raw: &str) -> Row<'_> {
            Row {
                direction: "outbound",
                asset: "BTC",
                amount,
                fee,
                includes_fee: false,
                raw_json: raw,
                batch_format: None,
            }
        }
        let negative = r#"{"date":"d","id":"p","type":"lightning_sent","amount_msat":"-5000","mining_fee_sat":"3","service_fee_msat":"-1000"}"#;
        assert!(matches!(
            // What the old importer stored: |3000 - 1000| as the fee.
            classify(&row(5000, 2000, negative)),
            Reading::Unprovable(Source::Phoenix, _)
        ));
        assert_eq!(
            classify(&row(101_000, 1_000, PHOENIX_OUT)),
            Reading::Repair(Source::Phoenix, true)
        );
        assert!(matches!(
            classify(&row(101_000, 999, PHOENIX_OUT)),
            Reading::Unprovable(..)
        ));
        // Generic flags: only "non-empty text read as true" is the old
        // reading; any other mismatch, or another importer's row, holds.
        let generic = |includes_fee: bool, flag: &'static str, format: Option<&'static str>| {
            classify(&Row {
                includes_fee,
                batch_format: format,
                ..row(1_000, 10, flag)
            })
        };
        let text_false = r#"{"amount_includes_fee": "false"}"#;
        assert_eq!(
            generic(true, text_false, Some("csv")),
            Reading::Repair(Source::Generic, false)
        );
        assert_eq!(
            generic(true, text_false, None),
            Reading::Repair(Source::Generic, false)
        );
        for (includes_fee, flag, format) in [
            (false, r#"{"amount_includes_fee": "true"}"#, Some("json")),
            (true, r#"{"amount_includes_fee": ""}"#, Some("csv")),
            (true, text_false, Some("river_csv")),
        ] {
            assert!(
                matches!(
                    generic(includes_fee, flag, format),
                    Reading::Unprovable(Source::Generic, _)
                ),
                "{includes_fee} {flag} {format:?}"
            );
        }
        // An import run of the format without the record still holds.
        let mut unrecorded = row(1_000, 10, "{}");
        unrecorded.batch_format = Some("ledgerlive_csv");
        assert!(matches!(
            classify(&unrecorded),
            Reading::Unprovable(Source::LedgerLive, _)
        ));
    }

    #[test]
    fn classify_reads_a_stated_file_convention_over_the_blank_cell() {
        let row = |includes_fee: bool, raw: &'static str| Row {
            direction: "outbound",
            asset: "BTC",
            amount: 200_000,
            fee: 1_000,
            includes_fee,
            raw_json: raw,
            batch_format: Some("csv"),
        };
        // The file said "includes the fee"; the blank cell is not the old default.
        let stated = r#"{"amount_includes_fee":"","_kassiber_amount_includes_fee":true}"#;
        assert_eq!(classify(&row(true, stated)), Reading::Current);
        assert!(matches!(
            classify(&row(false, stated)),
            Reading::Unprovable(Source::Generic, _)
        ));
        let on_top = r#"{"_kassiber_amount_includes_fee":false}"#;
        assert_eq!(classify(&row(false, on_top)), Reading::Current);
    }

    #[test]
    fn shared_sql_expressions_match_row_amounts_in_sqlite() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE transactions(direction TEXT, amount INTEGER, fee INTEGER, amount_includes_fee INTEGER);",
        )
        .unwrap();
        let sql = format!(
            "SELECT {}, {}, {}, {} FROM transactions t",
            kassiber_pydecimal::principal_msat_sql("t"),
            kassiber_pydecimal::wallet_debit_msat_sql("t"),
            kassiber_pydecimal::wallet_delta_msat_sql("t"),
            kassiber_pydecimal::priced_msat_sql("t"),
        );
        for (direction, amount, fee, includes_fee) in [
            ("outbound", 50_000_000_000_i64, 1_000_000_000_i64, false),
            ("outbound", 51_000_000_000, 1_000_000_000, true),
            (" OUTBOUND ", 51_000_000_000, 1_000_000_000, true),
            ("outbound", 0, 1_000_000_000, false),
            ("outbound", 1_000_000_000, 1_000_000_000, true),
            ("inbound", 100_000_000_000, 500_000, false),
            ("inbound", 100_000_000_000, 500_000, true),
            ("", 100, 10, true),
        ] {
            conn.execute("DELETE FROM transactions", []).unwrap();
            conn.execute(
                "INSERT INTO transactions VALUES(?,?,?,?)",
                rusqlite::params![direction, amount, fee, i64::from(includes_fee)],
            )
            .unwrap();
            let got: (i64, i64, i64, i64) = conn
                .query_row(&sql, [], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })
                .unwrap();
            let expected = kassiber_pydecimal::RowAmounts::from_row(
                direction,
                i128::from(amount),
                i128::from(fee),
                includes_fee,
            );
            assert_eq!(
                (
                    i128::from(got.0),
                    i128::from(got.1),
                    i128::from(got.2),
                    i128::from(got.3)
                ),
                (
                    expected.principal,
                    expected.wallet_movement,
                    expected.wallet_delta,
                    expected.priced
                ),
                "direction={direction:?} amount={amount} fee={fee} includes_fee={includes_fee}"
            );
        }
    }
}
