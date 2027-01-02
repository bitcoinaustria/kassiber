//! Any table as ledger rows: which column is what, suggested from its header
//! and its cells, confirmed by the user, booked by the ledger normalizer
//! (docs/reference/imports.md#matching-the-columns-of-any-table).
//!
//! A reading that could change an amount by a factor, turn a direction round
//! or make a trade of a transfer is asked, never assumed: its rows stay open
//! and out of the import until the plan answers it. The plan that goes out
//! holds only what is settled, so sending it back never answers a question
//! by accident.
use super::ledger::{self, py};
use super::river::{arithmetic, positive, truth};
use super::*;
use std::collections::{BTreeSet, HashMap};

mod book;
mod columns;
mod phrase;
mod plan;
mod read;
mod rows;
mod values;
mod words;

pub(super) use book::{
    key as header_key, remember, same_source_rows, source_key, source_row, SOURCE_ROW,
};
pub use book::{settings_key, Memory};
pub use plan::Plan;
pub(super) use read::{heading, original_rows};

use columns::Columns;
use std::sync::Arc;
use values::Order;

/// What a column holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Field {
    Date,
    Time,
    Type,
    Amount,
    Received,
    Sent,
    Asset,
    ReceivedAsset,
    SentAsset,
    Pair,
    Price,
    Total,
    Currency,
    Fee,
    FeeAsset,
    Txid,
    Note,
    Counterparty,
    Ignore,
}
const FIELDS: [(Field, &str); 19] = [
    (Field::Date, "date"),
    (Field::Time, "time"),
    (Field::Type, "type"),
    (Field::Amount, "amount"),
    (Field::Received, "received"),
    (Field::Sent, "sent"),
    (Field::Asset, "asset"),
    (Field::ReceivedAsset, "received_asset"),
    (Field::SentAsset, "sent_asset"),
    (Field::Pair, "pair"),
    (Field::Price, "price"),
    (Field::Total, "total"),
    (Field::Currency, "currency"),
    (Field::Fee, "fee"),
    (Field::FeeAsset, "fee_asset"),
    (Field::Txid, "txid"),
    (Field::Note, "note"),
    (Field::Counterparty, "counterparty"),
    (Field::Ignore, "ignore"),
];
impl Field {
    fn parse(text: &str) -> Option<Self> {
        FIELDS
            .iter()
            .find(|(_, name)| *name == text)
            .map(|(field, _)| *field)
    }
    fn as_str(self) -> &'static str {
        FIELDS[self as usize].1
    }
    /// A quantity of coins.
    fn coins(self) -> bool {
        matches!(self, Self::Amount | Self::Received | Self::Sent)
    }
    /// A figure in money.
    fn money(self) -> bool {
        matches!(self, Self::Price | Self::Total)
    }
}

/// Sample rows shown when the caller names no limit, and the most it gets.
const SAMPLE: usize = 50;
const MAX_SAMPLE: usize = 200;
/// Questions shown at once.
const MAX_QUESTIONS: usize = 40;

fn refuse(message: impl Into<String>, hint: &str) -> AppError {
    AppError::new("validation", message).with_hint(hint)
}

/// The file as matched by a plan: its table, columns and rows.
struct Matched {
    table: Arc<read::Table>,
    columns: Columns,
    rows: Vec<rows::Row>,
    summary: rows::Summary,
    questions: Vec<rows::Question>,
    remembered: bool,
}

fn matched(path: &str, plan: &Plan, memory: &Memory) -> Result<Matched, AppError> {
    phrase::screen(path)?;
    let table = Arc::new(read::table(path, plan, memory)?);
    interpret(table, plan, memory, true)
}

fn interpret(
    table: Arc<read::Table>,
    plan: &Plan,
    memory: &Memory,
    keep_records: bool,
) -> Result<Matched, AppError> {
    plan.validate_edits(&table)?;

    let stored = memory.plan(&table.key);
    let columns = Columns::of(&table, plan, stored.as_ref(), memory)?;
    let (rows, questions, summary) = rows::book(&table, &columns, memory, keep_records)?;
    let remembered = stored.is_some_and(|stored| columns.follows(&stored));
    Ok(Matched {
        table,
        columns,
        rows,
        summary,
        questions,
        remembered,
    })
}

/// `ui.wallets.table_match`, and `wallets analyze-file --plan`: how `path`
/// reads under `plan`, what is open, and its rows as they would be booked.
/// Reads only the file.
pub fn answer(
    path: &str,
    plan: &Plan,
    limit: Option<usize>,
    memory: &Memory,
) -> Result<Py, AppError> {
    Cache::default().answer(path, plan, limit, memory)
}

/// One screened table per desktop daemon. Never used to apply an import.
/// Even a cache hit requires a fresh snapshot and its full content digest.
#[derive(Default)]
pub struct Cache(Option<Cached>);
struct Cached {
    digest: String,
    name: String,
    memory: Memory,
    table: Arc<read::Table>,
}

impl Cache {
    pub fn upload(
        &mut self,
        bytes: &[u8],
        name: &str,
        plan: &Plan,
        limit: Option<usize>,
        memory: &Memory,
    ) -> Result<Py, AppError> {
        with_upload(bytes, name, |path| self.answer(path, plan, limit, memory))
    }
    pub fn answer(
        &mut self,
        path: &str,
        plan: &Plan,
        limit: Option<usize>,
        memory: &Memory,
    ) -> Result<Py, AppError> {
        let file = attachment::snapshot(path)?;
        let name = attachment::basename(path);
        if plan.repair.is_some() {
            self.0 = None;
            return attachment::checked_snapshot(&file, |path| {
                phrase::screen(path)?;
                let bytes = csv::read_bytes(path)?;
                inbox::detect::repair_preview(&bytes, std::path::Path::new(name), plan)
                    .map(|answer| py(&answer))
            });
        }
        let hit = self.0.as_ref().filter(|c| {
            c.digest == file.sha256
                && c.name == name
                && c.memory == *memory
                && plan.header_row == Some(c.table.header_row)
                && plan.sheet == c.table.sheet
        });
        let table = if let Some(c) = hit {
            Arc::clone(&c.table)
        } else {
            self.0 = None;
            let table = attachment::checked_snapshot(&file, |path| {
                phrase::screen(path)?;
                read::table(path, plan, memory).map(Arc::new)
            })?;
            self.0 = Some(Cached {
                digest: file.sha256.clone(),
                name: name.into(),
                memory: memory.clone(),
                table: Arc::clone(&table),
            });
            table
        };
        plan.check_digest(&file.sha256)?;
        let found = interpret(table, plan, memory, false)?;
        preview(name, file.sha256, found, limit, memory)
    }
}

fn preview(
    name: &str,
    digest: String,
    found: Matched,
    limit: Option<usize>,
    memory: &Memory,
) -> Result<Py, AppError> {
    let Matched {
        table,
        columns,
        rows,
        summary,
        questions,
        remembered,
    } = &found;
    let shown = rows::sample(rows, limit.unwrap_or(SAMPLE).min(MAX_SAMPLE));
    let count = |status| summary.count(status);
    let mut file = json!({"name": name});
    if let Some(sheet) = table.sheet {
        file["sheet"] = json!(sheet);
        file["sheets"] = json!(table.sheets);
    }
    let mut answer = json!({
        "file": file,
        "header_row": table.header_row,
        "digest": digest,
        "plan": columns.plan(table).to_json(),
        "remembered": remembered,
        "kind_options": rows::kind_options(),
        "columns": columns.to_json(table, summary, memory),
        "rows": shown
            .iter()
            .map(|r| json!({"row": r.at, "cells": table.shown(r.at)}))
            .collect::<Vec<_>>(),
        "booked": shown.iter().map(|r| r.to_json()).collect::<Vec<_>>(),
        "questions": questions
            .iter()
            .take(MAX_QUESTIONS)
            .map(rows::Question::to_json)
            .collect::<Vec<_>>(),
        "counts": {
            "rows": table.rows.len(),
            "ready": count(rows::Status::Ready),
            "open": count(rows::Status::Open),
            "skipped": count(rows::Status::Skipped),
            "error": count(rows::Status::Error),
        },
    });
    if let Some(blocked) = columns.blocked() {
        answer["blocked"] = json!(blocked);
    }
    Ok(py(&answer))
}

/// [`answer`] for uploaded bytes, from an in-memory snapshot. The answer names the file, never a path.
pub fn answer_upload(
    bytes: &[u8],
    name: &str,
    plan: &Plan,
    limit: Option<usize>,
    memory: &Memory,
) -> Result<Py, AppError> {
    with_upload(bytes, name, |path| answer(path, plan, limit, memory))
}

/// Keep the memory grant alive until the reader has finished.
fn with_upload<T>(
    bytes: &[u8],
    name: &str,
    action: impl FnOnce(&str) -> Result<T, AppError>,
) -> Result<T, AppError> {
    let mut name = match attachment::basename(name) {
        "" | "." | ".." => "table".to_owned(),
        name => name.to_owned(),
    };
    // A picked file may have any name; its bytes say what it is.
    if analysis::file_kind(&name) == "unsupported" {
        name.push_str(if bytes.starts_with(b"PK") {
            ".xlsx"
        } else {
            ".csv"
        });
    }
    let upload = document::files::memory_snapshot(&name, bytes.to_vec())?;
    action(upload.key())
}

/// What an import takes from a matched file: its ready rows, normalized.
/// Rows that are open or fail stay out and are counted.
pub(super) struct Import {
    pub rows: Vec<csv::Row>,
    pub records: Vec<Record>,
    /// Every row of the table, ready or not.
    pub total: usize,
    pub left_out: BTreeMap<&'static str, i64>,
    pub settled: Settled,
}

/// The matching an import used, without its rows.
#[derive(Clone)]
pub(super) struct Settled {
    /// A complete reading of the same layout, with no new answers inferred.
    pub reusable: bool,
    key: Option<String>,
    plan: Json,
    // Workbook coordinates belong to this batch, never the reusable layout.
    worksheet: Option<(usize, usize)>,
}
impl Settled {
    pub(super) fn repair(plan: &Plan) -> Self {
        Self {
            plan: plan.to_json(),
            worksheet: None,
            key: None,
            reusable: false,
        }
    }
    /// As the run records it (`import_batches.column_map_json`).
    pub fn stored(&self) -> String {
        let mut stored = json!({"table_match": self.plan});
        if let Some((sheet, header)) = self.worksheet {
            stored["table_match"]["sheet"] = json!(sheet);
            stored["table_match"]["header_row"] = json!(header);
        }
        config::stored_json(&stored)
    }
}

/// Reads a table's `bytes` under `plan`. Smart Import imports what it returns
/// like every other export (`inbox::Reading`).
pub(super) fn import_table(
    bytes: &[u8],
    name: &str,
    plan: &Plan,
    memory: &Memory,
) -> Result<Import, AppError> {
    if plan.repair.is_some() {
        return Err(super::preview_stale("corrections"));
    }
    plan.check_digest(&sha256_hex(bytes))?;
    let found = with_upload(bytes, name, |path| {
        attachment::with_matched_table(path, |path| matched(path, plan, memory))
    })?;
    if let Some(blocked) = found.columns.blocked() {
        if let Some(field) = blocked.strip_suffix("_choice") {
            return Err(refuse(
                format!("Several columns could be the {field}"),
                "Choose one of the matching columns.",
            ));
        }
        return Err(refuse(
            format!("No column is matched as the {blocked}"),
            "Match a date column and an amount column first.",
        ));
    }
    let plan = found.columns.settled(&found.table);
    // A ticker supplied by the user for an unlabeled column describes
    // this export only. The next "Date,Type,Amount" may be a different coin.
    let local = !plan.edits.is_empty()
        || plan.columns.iter().any(|(i, f, unit)| {
            (f.coins() || *f == Field::Fee)
                && unit.as_ref().is_some_and(|code| {
                    !values::bitcoin(code)
                        && !values::fiat(code)
                        && found.columns.header_unit(*i).as_ref() != Some(code)
                })
        });
    let settled = Settled {
        reusable: !local
            && found.remembered
            && found.questions.is_empty()
            && found.table.header_row == 1
            && found.table.sheets.len() <= 1
            && found.rows.len() == found.table.rows.len()
            && found.rows.iter().all(|row| row.record.is_some())
            && memory.plan(&found.table.key).as_ref() == Some(&plan),
        plan: plan.to_json(),
        // A single sheet with a first-row header shares the CSV mapping
        // used to route a later export of the same table.
        worksheet: found
            .table
            .sheet
            .filter(|_| found.table.sheets.len() > 1 || found.table.header_row != 1)
            .map(|sheet| (sheet, found.table.header_row)),
        key: if local { None } else { found.table.key.clone() },
    };
    let total = found.rows.len();
    let mut left_out = BTreeMap::new();
    let mut rows = vec![];
    let mut records = vec![];
    let mut matched = found.rows;
    order_fills(&mut matched);
    for row in matched {
        match row.record {
            Some(record) => {
                let (input, normalized) = *record;
                rows.push(input);
                records.push(normalized);
            }
            None => *left_out.entry(row.reason.unwrap_or("other")).or_insert(0) += 1,
        }
    }
    if rows.is_empty() {
        let mut reasons: Vec<_> = left_out.keys().copied().collect();
        reasons.sort_by_key(|reason| std::cmp::Reverse(left_out[reason]));
        return Err(refuse(
            format!(
                "No row of this file is ready to import ({})",
                reasons.join(", ")
            ),
            "Answer the open questions, or match the columns again.",
        ));
    }
    Ok(Import {
        rows,
        records,
        total,
        left_out,
        settled,
    })
}

/// The book clock stores seconds. Within each second, assign source positions
/// by the finer statement time. Keep ties and unrelated rows in file order.
fn order_fills(rows: &mut [rows::Row]) {
    let stamp = |row: &rows::Row| {
        let input = &row.record.as_ref()?.0;
        repeat::receipt_time(input.data["occurred_at"].as_str()?)
    };
    let mut groups = HashMap::<i64, Vec<(usize, i64)>>::new();
    for record in rows.iter().filter_map(|row| row.record.as_ref()) {
        let Some(date) = record.0.data["occurred_at"]
            .as_str()
            .filter(|s| s.contains('.'))
        else {
            continue;
        };
        if let Some(us) = repeat::receipt_time(date) {
            groups.entry(us / 1_000_000).or_default();
        }
    }
    if groups.is_empty() {
        return;
    }
    for (i, row) in rows.iter().enumerate() {
        if let Some(us) = stamp(row) {
            if let Some(group) = groups.get_mut(&(us / 1_000_000)) {
                group.push((i, us));
            }
        }
    }
    for group in groups
        .values()
        .filter(|g| !g.is_sorted_by_key(|(_, us)| *us))
    {
        let mut fills: Vec<_> = group
            .iter()
            .map(|&(i, us)| (us, rows[i].record.take()))
            .collect();
        fills.sort_by_key(|(us, _)| *us);
        for (&(i, _), (_, record)) in group.iter().zip(fills) {
            rows[i].record = record;
        }
    }
}

#[cfg(test)]
mod tests;
