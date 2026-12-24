//! One planned import and what running it does. The plan runs it on a private
//! copy of the book, the confirmation on the book itself.
use super::super::{self as import, database_error, Connection, Py};
use super::batch::stale;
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
    transaction: String,
    /// Time, asset and amount find a payment that another file of the plan
    /// brings, under the id it gets then.
    key: (String, String, i64),
    record: Record,
}

impl Price {
    pub(super) fn new(
        conn: &Connection,
        transaction: String,
        record: Record,
    ) -> Result<Self, AppError> {
        let key = conn
            .query_row(
                "SELECT occurred_at,asset,amount FROM transactions WHERE id=?",
                [&transaction],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(database_error)?;
        Ok(Self {
            transaction,
            key,
            record,
        })
    }

    fn give(&self, conn: &Connection, profile: &str) -> Result<bool, AppError> {
        let (at, asset, amount) = &self.key;
        let ids: Vec<String> = conn
            .prepare(
                "SELECT id FROM transactions WHERE profile_id=?1 AND id=?2 UNION ALL
                 SELECT id FROM transactions WHERE profile_id=?1 AND occurred_at=?3 AND asset=?4
                   AND amount=?5 AND direction='inbound' AND COALESCE(excluded,0)=0
                   AND NOT EXISTS (SELECT 1 FROM transactions WHERE profile_id=?1 AND id=?2)
                 LIMIT 2",
            )
            .and_then(|mut found| {
                found
                    .query_map((profile, &self.transaction, at, asset, amount), |r| {
                        r.get(0)
                    })?
                    .collect()
            })
            .map_err(database_error)?;
        let [id] = &ids[..] else {
            return Err(stale("plan_changed"));
        };
        import::exchange::price_stored(conn, profile, &self.record, id)
    }
}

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

    fn import(&self, conn: &Connection, request: import::Request) -> Result<Py, AppError> {
        import::run(
            conn,
            request,
            None,
            &import::ledger::Table::default(),
            None,
            Some(&self.file),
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
        let mut priced = 0;
        for price in &self.prices {
            priced += u64::from(price.give(conn, profile)?);
        }
        if priced > 0 {
            crate::invalidate_journals(conn, profile)?;
        }
        for id in &self.stop_sync {
            conn.execute(
                "UPDATE wallets SET config_json=json_remove(config_json,'$.source_file','$.source_format')
                 WHERE id=?",
                [id],
            )
            .map_err(database_error)?;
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
            let outcome = self.import(conn, request)?;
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
            });
        };
        let outcome = self.import(conn, self.request(profile, &wallet)?)?;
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
        if !self.decided && corrects_quantities(&outcome) {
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
            _ => 0,
        };
        let escrow = match get(&outcome, "bisq_review_required") {
            Some(Py::List(trades)) => trades.len() as i64,
            _ => 0,
        };
        let held = stored + escrow;
        // The importer counts every row it did not insert as skipped,
        // including rows it refreshed. The plan shows disjoint totals.
        let updated = count(&outcome, "updated");
        let skipped =
            count(&outcome, "skipped").saturating_sub(updated) + self.file.repeats.len() as u64;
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
        })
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
        let rows = self.file.repeats.len() as u64;
        let mut item = self.item(&label, wallet.as_deref(), crypto, [0, priced, rows]);
        item["new_wallet"] = json!(false);
        Ok(Effect {
            item,
            wallet,
            batch: None,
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
fn queue_for_review(
    conn: &Connection,
    (workspace, profile): (&str, &str),
    batch: &str,
) -> Result<i64, AppError> {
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
    Ok(rows.len() as i64)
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
