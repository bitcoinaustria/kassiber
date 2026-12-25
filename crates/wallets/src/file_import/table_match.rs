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

pub(super) use book::{remember, same_source_rows, source_key, SOURCE_ROW};
pub use book::{settings_key, Memory};
pub use plan::Plan;
pub(super) use read::heading;

use columns::Columns;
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
    table: read::Table,
    columns: Columns,
    rows: Vec<rows::Row>,
    questions: Vec<rows::Question>,
    remembered: bool,
}

fn matched(path: &str, plan: &Plan, memory: &Memory) -> Result<Matched, AppError> {
    phrase::screen(path)?;
    let table = read::table(path, plan, memory)?;
    let stored = memory.plan(&table.key);
    let columns = Columns::of(&table, plan, stored.as_ref(), memory)?;
    let (rows, questions) = rows::book(&table, &columns, memory)?;
    let remembered = stored.is_some_and(|stored| columns.follows(&stored));
    Ok(Matched {
        table,
        columns,
        rows,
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
    let (digest, found) = attachment::with_matched_table(path, |path| {
        Ok((
            sha256_hex(&csv::read_bytes(path)?),
            matched(path, plan, memory)?,
        ))
    })?;
    let Matched {
        table,
        columns,
        rows,
        questions,
        remembered,
    } = &found;
    let shown = rows::sample(rows, limit.unwrap_or(SAMPLE).min(MAX_SAMPLE));
    let count = |status| rows.iter().filter(|r| r.status == status).count();
    let mut file = json!({"name": attachment::basename(path)});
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
        "columns": columns.to_json(table, rows, memory),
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
            "rows": rows.len(),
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

/// [`answer`] for uploaded bytes, from a private temporary copy removed
/// afterwards. The answer names the file, never a path.
pub fn answer_upload(
    bytes: &[u8],
    name: &str,
    plan: &Plan,
    limit: Option<usize>,
    memory: &Memory,
) -> Result<Py, AppError> {
    let temp = document::files::Temp::new("table-match")?;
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
    let path = temp.path().join(name);
    std::fs::write(&path, bytes).map_err(document::files::io)?;
    answer(&path.to_string_lossy(), plan, limit, memory)
}

/// Refuses a file that is no longer the one an answer's `digest` names.
pub fn check_digest(path: &str, digest: &str) -> Result<(), AppError> {
    if sha256_hex(&csv::read_bytes(path)?) == digest {
        Ok(())
    } else {
        Err(preview_stale("file"))
    }
}

/// What an import takes from a matched file.
pub(super) struct Import {
    pub rows: Vec<csv::Row>,
    left_out: BTreeMap<&'static str, i64>,
    key: Option<String>,
    settled: Json,
}
impl Import {
    /// `left_out` of an import's answer: the rows that stayed out, by reason.
    pub fn left_out(&self) -> Py {
        Py::List(
            self.left_out
                .iter()
                .map(|(reason, count)| dict([("reason", s(*reason)), ("count", Py::from(*count))]))
                .collect(),
        )
    }
    /// The matching as the run records it (`import_batches.column_map_json`).
    pub fn stored_plan(&self) -> String {
        config::stored_json(&json!({"table_match": self.settled}))
    }
}

/// The ready rows of `path` under `plan`, normalized. Rows that are open or
/// fail stay out and are counted.
pub(super) fn load(path: &str, plan: &Plan, memory: &Memory) -> Result<Import, AppError> {
    let found = attachment::with_matched_table(path, |path| matched(path, plan, memory))?;
    if let Some(blocked) = found.columns.blocked() {
        return Err(refuse(
            format!("No column is matched as the {blocked}"),
            "Match a date column and an amount column first.",
        ));
    }
    let settled = found.columns.settled(&found.table).to_json();
    let mut left_out = BTreeMap::new();
    let mut ready = vec![];
    for row in found.rows {
        match row.record {
            Some(record) => ready.push(record),
            None => *left_out.entry(row.reason.unwrap_or("other")).or_insert(0) += 1,
        }
    }
    if ready.is_empty() {
        return Err(refuse(
            "No row of this file is ready to import",
            "Answer the open questions, or match the columns again.",
        )
        .with_details(dict([(
            "left_out",
            Py::from(left_out.values().sum::<i64>()),
        )])));
    }
    Ok(Import {
        rows: ready,
        left_out,
        key: found.table.key,
        settled,
    })
}

#[cfg(test)]
mod tests;
