//! One planned import and what running it does. The plan runs it on a private
//! copy of the book, the confirmation on the book itself.
use super::super::{self as import, database_error, Connection, Py};
use super::batch::stale;
use super::same::Twin;
use super::{assets::Scope, Format, Record, SelectedFile, REVIEW_TAG};
use kassiber_custody::codec::to_json;
use kassiber_envelope::{dict, get, s, AppError};
use kassiber_store::rusqlite::OptionalExtension;
use kassiber_store::WriteLock;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The wallet label and kind an export of this format gets by itself.
pub(super) fn provider(format: Format) -> (&'static str, &'static str) {
    match format {
        Format::LedgerLive => ("Ledger Live", "ledgerlive"),
        Format::CoinTracking => ("CoinTracking", "cointracking"),
        Format::Blockpit => ("Blockpit", "blockpit"),
        Format::Phoenix => ("Phoenix", "phoenix"),
        Format::CoinosV3 => ("coinos", "coinosv3"),
        Format::BullWallet => ("Bull Bitcoin wallet", "bullbitcoin"),
        Format::Wasabi => ("Wasabi", "wasabi"),
        Format::BtcpayCsv => ("BTCPay", "custom"),
        Format::Ledger => ("Imported table", "custom"),
        _ => {
            let (label, kind, _) = format.provider();
            (label, kind)
        }
    }
}

/// Where a file goes.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Destination {
    Existing(String),
    /// A wallet of this plan, by its label.
    New(String),
    /// Exchange evidence that only completes transactions the book has.
    Book,
}

/// A payment of the book and the purchase that prices it.
pub(super) struct Price {
    payment: Twin,
    record: Record,
}

impl Price {
    pub(super) fn new(conn: &Connection, payment: &str, record: Record) -> Result<Self, AppError> {
        let payment = Twin::of(conn, payment)?;
        Ok(Self { payment, record })
    }

    fn give(
        &self,
        conn: &Connection,
        profile: &str,
    ) -> Result<import::evidence::MatchedPayment, AppError> {
        let id = (self.payment.find(conn, profile, &mut BTreeSet::new())?)
            .ok_or_else(|| stale("plan_changed"))?;
        let changed = import::exchange::price_stored(conn, profile, &self.record, &id)?;
        Ok(import::evidence::MatchedPayment::new(
            id,
            &self.record,
            changed,
        ))
    }
}

/// Why a swap is left out: the book may have it, and half of it cannot wait
/// for review.
pub(super) const UNCLEAR_SWAP: &str = "unclear_swap";

/// One planned import, repeated as it is at confirmation.
pub(super) struct Step {
    pub(super) index: usize,
    pub(super) file: SelectedFile,
    /// Bisq's transactions export, imported with its trade history.
    pub(super) companion: Option<usize>,
    pub(super) destination: Destination,
    pub(super) how: &'static str,
    pub(super) timezone: Option<String>,
    /// The user took the file although parts of it conflict with the book.
    pub(super) decided: bool,
    /// Matching book rows take the exchange's prices first.
    pub(super) enrich: bool,
    /// Every row stays out, so no wallet and no import run is made for it.
    pub(super) nothing: bool,
    /// How many rows other wallets have, and the labels of those.
    pub(super) in_book: (usize, Vec<String>),
    pub(super) prices: Vec<Price>,
    /// Tax tool wallets whose saved file must not be read whole again.
    pub(super) stop_sync: Vec<String>,
    pub(super) left_out: BTreeMap<&'static str, i64>,
    pub(super) save_sync_path: bool,
    /// Steps whose rows this one relies on, by file.
    pub(super) links: BTreeSet<usize>,
}

pub(super) struct Effect {
    pub(super) item: Value,
    pub(super) wallet: Option<String>,
    pub(super) batch: Option<String>,
    /// The first rows stored for review, for the answer to a confirmation.
    pub(super) held: Vec<Value>,
}

impl Effect {
    /// The item of a confirmed import.
    pub(super) fn receipt(self) -> Value {
        let mut item = self.item;
        item["batch_id"] = json!(self.batch);
        item["wallet_id"] = json!(self.wallet);
        if !self.held.is_empty() {
            item["held_rows"] = json!(self.held);
        }
        item
    }
}

/// How many held rows an answer lists.
const LISTED: usize = 50;

/// The held rows as the review shows them, each with the row it is like.
fn held_rows(conn: &Connection, outcome: &Py, held: &[String]) -> Result<Vec<Value>, AppError> {
    let Some(Py::List(inserted)) = get(outcome, "inserted_records") else {
        return Ok(vec![]);
    };
    let words = |row: &Py, key: &str| get(row, key).map(to_json).unwrap_or_default();
    let known: BTreeMap<String, &Py> = (inserted.iter())
        .filter_map(|row| Some((words(row, "transaction_id").as_str()?.to_owned(), row)))
        .collect();
    let show = |id: &str| -> Result<Option<(String, Value)>, AppError> {
        conn.query_row(
            "SELECT w.label,t.occurred_at,t.direction,t.amount,t.asset FROM transactions t
             JOIN wallets w ON w.id=t.wallet_id WHERE t.id=?",
            [id],
            |r| {
                let row = json!({"date": r.get::<_, String>(1)?, "direction": r.get::<_, String>(2)?,
                    "amount": coins(r.get(3)?), "asset": r.get::<_, String>(4)?});
                Ok((r.get(0)?, row))
            },
        )
        .optional()
        .map_err(database_error)
    };
    let mut rows = Vec::new();
    for id in held.iter().take(LISTED) {
        let Some((_, mut row)) = show(id)? else {
            continue;
        };
        let told = known.get(id);
        let like = told.map(|told| words(told, "may_repeat"));
        let like = like.as_ref().and_then(Value::as_array);
        row["transaction_id"] = json!(id);
        row["reason"] = match told.map(|told| words(told, "review")) {
            Some(Value::String(reason)) => json!(reason),
            _ => json!("order"),
        };
        row["other"] = Value::Null;
        if let Some(first) = like.and_then(|like| like.first()?.as_str()) {
            if let Some((label, mut other)) = show(first)? {
                other["label"] = json!(label);
                row["other"] = other;
            }
        }
        rows.push(row);
    }
    Ok(rows)
}

/// An amount in whole coins, exactly.
fn coins(units: i64) -> String {
    let text = format!(
        "{}.{:011}",
        units / 100_000_000_000,
        units % 100_000_000_000
    );
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn count(outcome: &Py, key: &str) -> u64 {
    get(outcome, key)
        .map(to_json)
        .and_then(|value| value.as_u64())
        .unwrap_or_default()
}

pub(super) fn wallet_label(conn: &Connection, id: &str) -> Result<String, AppError> {
    conn.query_row("SELECT label FROM wallets WHERE id=?", [id], |r| r.get(0))
        .map_err(database_error)
}

impl Step {
    fn request(&self, profile: &str, wallet: &str) -> Result<import::Request, AppError> {
        Ok(import::Request {
            profile_id: profile.to_owned(),
            wallet: wallet.to_owned(),
            file: (self.file.path.to_str())
                .ok_or_else(|| stale("files_changed"))?
                .to_owned(),
            format: self.file.format,
            mode: self.file.format.evidence().then(|| "full".to_owned()),
            companion: None,
            timezone: self.timezone.clone(),
            changed_rows: Some(import::ChangedRows::Skip),
            amount_includes_fee: None,
        })
    }

    fn run_import(&self, conn: &Connection, request: import::Request) -> Result<Py, AppError> {
        import::run(
            conn,
            request,
            None,
            &import::ledger::Table::default(),
            import::Input::Reviewed(&self.file),
            None,
        )
    }

    fn wallet(
        &self,
        conn: &WriteLock<'_>,
        scope: (&str, &str),
        created: &mut BTreeMap<String, String>,
    ) -> Result<Option<String>, AppError> {
        let (workspace, profile) = scope;
        let label = match &self.destination {
            Destination::Book => return Ok(None),
            Destination::Existing(id) => return Ok(Some(id.clone())),
            Destination::New(label) => label,
        };
        let id = match created.get(label) {
            Some(id) => id.clone(),
            None => {
                let mut config = json!({});
                if self.save_sync_path {
                    config["source_file"] = json!(self.file.path);
                    config["source_format"] = json!(self.file.format.name());
                }
                let wallet = crate::execute(
                    conn,
                    crate::Operation::Create {
                        workspace_id: workspace.to_owned(),
                        profile_id: profile.to_owned(),
                        label: label.clone(),
                        kind: provider(self.file.format).1.into(),
                        account: None,
                        config,
                    },
                )?;
                let Some(Py::Str(id)) = get(&wallet, "id") else {
                    return Err(stale("plan_changed"));
                };
                let id = id.as_str().unwrap_or_default().to_owned();
                created.insert(label.clone(), id.clone());
                id
            }
        };
        // Only a wallet of this very plan takes the scope of its files.
        if self.file.crypto {
            Scope::Crypto.store(conn, profile, &id)?;
        }
        Ok(Some(id))
    }

    pub(super) fn run(
        &self,
        conn: &WriteLock<'_>,
        scope: (&str, &str),
        created: &mut BTreeMap<String, String>,
    ) -> Result<Effect, AppError> {
        let (_, profile) = scope;
        let format = self.file.format;
        self.file.remember(conn, profile)?;
        let prices = self
            .prices
            .iter()
            .map(|price| price.give(conn, profile))
            .collect::<Result<Vec<_>, _>>()?;
        let priced = prices.iter().filter(|p| p.changed).count() as u64;
        if !prices.is_empty() {
            import::evidence::archive_enrichment(
                conn,
                &self.request(profile, "")?,
                import::ParsedFile::Screened(&self.file),
                &prices,
                &mut import::Ids {
                    identity: None,
                    at: 0,
                },
            )?;
        }
        if priced > 0 {
            crate::invalidate_journals(conn, profile)?;
        }
        for id in &self.stop_sync {
            super::gaps::stop_reading(conn, id)?;
        }
        if self.nothing {
            return self.stays_out(conn, created, priced);
        }
        let wallet = self.wallet(conn, scope, created)?;
        let mut enriched = 0;
        let mut matched = 0;
        if self.enrich {
            let mut request = self.request(profile, "")?;
            request.mode = Some("relevant".into());
            let outcome = self.run_import(conn, request)?;
            enriched = count(&outcome, "updated");
            matched = count(&outcome, "matched");
        }
        let mut left_out = self.left_out.clone();
        let Some(wallet) = wallet else {
            return Ok(Effect {
                item: self.item(
                    provider(format).0,
                    None,
                    false,
                    [0, enriched, matched - enriched],
                ),
                wallet: None,
                batch: None,
                held: vec![],
            });
        };
        let outcome = self.run_import(conn, self.request(profile, &wallet)?)?;
        if let Some(merged) = get(&outcome, "merged_into") {
            let holder = get(merged, "wallet_id").map(to_json);
            return Err(
                AppError::new(REDIRECTED, "The rows belong to another wallet").with_details(dict(
                    [(
                        "wallet_id",
                        s(holder.as_ref().and_then(Value::as_str).unwrap_or_default()),
                    )],
                )),
            );
        }
        // The book keeps its own date, label or price where the export has
        // another one. Other coins are for the user to decide.
        // A table read another way can also turn a row round or move its date.
        let reread = format == Format::Ledger
            && get(&outcome, "changed_rows").is_some_and(|rows| count(rows, "corrected") > 0);
        if !self.decided && (reread || corrects_quantities(&outcome)) {
            return Err(AppError::new(
                "import_changed_rows",
                "The export changes stored rows",
            ));
        }
        if let Some(Py::Dict(reasons)) = get(&outcome, "bullbitcoin_wallet_skipped") {
            for (reason, rows) in reasons {
                let name = reason.clone();
                // The reader already counted what it never returns as a row.
                if ["undated_pending", "self_without_fee"]
                    .iter()
                    .all(|known| name != kassiber_pyjson::Key::from(*known))
                {
                    *left_out.entry("other").or_default() +=
                        to_json(rows).as_i64().unwrap_or_default();
                }
            }
        }
        let cancelled = count(&outcome, "bisq_canceled_skipped");
        if cancelled > 0 {
            *left_out.entry("cancelled").or_default() += cancelled as i64;
        }
        let stored = match get(&outcome, "import_batch_id").map(to_json) {
            Some(Value::String(batch)) => queue_for_review(conn, scope, &batch)?,
            _ => vec![],
        };
        let rows = held_rows(conn, &outcome, &stored)?;
        let escrow = match get(&outcome, "bisq_review_required") {
            Some(Py::List(trades)) => trades.len() as i64,
            _ => 0,
        };
        let held = stored.len() as i64 + escrow;
        // The importer counts every row it did not insert as skipped,
        // including rows it refreshed. The plan shows disjoint totals.
        let updated = count(&outcome, "updated");
        let skipped = count(&outcome, "skipped").saturating_sub(updated) + self.repeated();
        let mut item = self.item(
            &wallet_label(conn, &wallet)?,
            Some(&wallet),
            Scope::of_wallet(conn, &wallet)? == Scope::Crypto,
            [
                count(&outcome, "imported"),
                updated + enriched + priced,
                skipped,
            ],
        );
        item["left_out"] = listed_reasons(&left_out);
        if held > 0 {
            item["held"] = json!(held);
        }
        // A run without new rows also records its coverage, and names no batch.
        let batch = conn
            .query_row(
                "SELECT id FROM import_batches WHERE profile_id=?1
            AND wallet_id=?2 ORDER BY import_sequence DESC LIMIT 1",
                (profile, &wallet),
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(database_error)?;
        Ok(Effect {
            item,
            wallet: Some(wallet),
            batch,
            held: rows,
        })
    }

    /// The rows that stay out because the book has them.
    fn repeated(&self) -> u64 {
        let unclear = self.left_out.get(UNCLEAR_SWAP).copied().unwrap_or(0);
        self.file.repeats.len() as u64 - unclear as u64
    }

    /// A file that brings no row of its own: the wallet that has them, and
    /// the prices it still gave.
    fn stays_out(
        &self,
        conn: &Connection,
        created: &BTreeMap<String, String>,
        priced: u64,
    ) -> Result<Effect, AppError> {
        let wallet = match &self.destination {
            Destination::Existing(id) => Some(id.clone()),
            Destination::New(label) => created.get(label).cloned(),
            Destination::Book => None,
        };
        let (label, crypto) = match &wallet {
            Some(id) => (
                wallet_label(conn, id)?,
                Scope::of_wallet(conn, id)? == Scope::Crypto,
            ),
            None => (provider(self.file.format).0.to_owned(), false),
        };
        let rows = self.repeated();
        let mut item = self.item(&label, wallet.as_deref(), crypto, [0, priced, rows]);
        item["new_wallet"] = json!(false);
        Ok(Effect {
            item,
            wallet,
            batch: None,
            held: vec![],
        })
    }

    fn item(&self, label: &str, wallet: Option<&str>, crypto: bool, rows: [u64; 3]) -> Value {
        let [imported, updated, skipped] = rows;
        let new = matches!(self.destination, Destination::New(_));
        let mut item = json!({
            "index": self.index,
            "format": self.file.format.name(),
            "label": label,
            "wallet_id": wallet.filter(|_| !new),
            "new_wallet": new,
            "destination": self.how,
            "save_sync_path": self.save_sync_path,
            "crypto": crypto,
            "imported": imported,
            "updated": updated,
            "skipped": skipped,
            "left_out": listed_reasons(&self.left_out),
        });
        // The confirmation token covers the resolved clock, even when it
        // came from the system. The receipt shows exactly what was applied.
        if let Some(zone) = &self.timezone {
            item["timezone"] = json!(zone);
        }
        let (in_book, wallets) = &self.in_book;
        if *in_book > 0 {
            item["in_book"] = json!(in_book);
            item["in_book_wallets"] = json!(wallets);
        }
        if !self.stop_sync.is_empty() {
            item["sync_stopped"] = json!(true);
        }
        item
    }
}

/// Puts the rows a run stored for review into the review queue: they are in
/// the book and count nothing until the user includes them. An order whose
/// transaction the book has is no question, and stays excluded as its proof.
pub(in crate::file_import) fn queue_for_review(
    conn: &Connection,
    (workspace, profile): (&str, &str),
    batch: &str,
) -> Result<Vec<String>, AppError> {
    let rows: Vec<String> = conn
        .prepare(
            "SELECT t.id FROM import_batch_transactions bt JOIN transactions t ON t.id=bt.transaction_id
             WHERE bt.batch_id=? AND COALESCE(t.excluded,0)!=0 AND NOT EXISTS (
               SELECT 1 FROM transaction_tags tt JOIN tags g ON g.id=tt.tag_id
               WHERE tt.transaction_id=t.id AND g.code LIKE '%-matched')
             ORDER BY bt.source_position,t.id",
        )
        .and_then(|mut found| found.query_map([batch], |r| r.get(0))?.collect())
        .map_err(database_error)?;
    let mut ids = import::Ids {
        identity: None,
        at: 0,
    };
    let tag = [(REVIEW_TAG.to_owned(), "Import review".to_owned())];
    let scope = (&profile.to_owned(), &workspace.to_owned());
    for id in &rows {
        import::tag_transaction(conn, scope, id, &tag, &mut ids)?;
        conn.execute(
            "UPDATE transactions SET review_status='review' WHERE id=? AND COALESCE(review_status,'')=''",
            [id],
        )
        .map_err(database_error)?;
    }
    Ok(rows)
}

/// Whether the export has other quantities for a stored row.
fn corrects_quantities(outcome: &Py) -> bool {
    let corrections = get(outcome, "corrections_ignored").map(to_json);
    let field = |entry: &Value| {
        ["amount", "fee", "amount_includes_fee"]
            .iter()
            .any(|name| entry["field"] == *name)
    };
    (corrections.as_ref().and_then(Value::as_array)).is_some_and(|all| all.iter().any(field))
}

pub(super) const REDIRECTED: &str = "inbox_redirected";

fn listed_reasons(left_out: &BTreeMap<&'static str, i64>) -> Value {
    left_out
        .iter()
        .filter(|(_, rows)| **rows > 0)
        .map(|(reason, rows)| json!({"reason": reason, "count": rows}))
        .collect()
}
