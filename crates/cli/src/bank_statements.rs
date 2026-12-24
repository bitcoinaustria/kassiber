//! Bank statements as source-of-funds evidence: `documents import-statement`,
//! `documents statement-imports`, `documents rollback-statement` and
//! `source-funds bank-lines ...`. Each command is the daemon kind of the same
//! name; its options are passed under the daemon's argument names.
use crate::argparse::Namespace;
use kassiber_envelope::{dict, s, AppError};
use kassiber_pyjson::Value;
use kassiber_runtime::store::Book;
use kassiber_transactions::bank_statements::{Command, KINDS};

/// The daemon kind a CLI command runs, if it is a bank-statement command.
pub fn kind(path: &str) -> Option<&'static str> {
    KINDS
        .iter()
        .find(|(_, cli)| *cli == path)
        .map(|(kind, _)| *kind)
}

/// The command's options under the daemon's argument names.
fn args(ns: &Namespace) -> Value {
    const NAMES: &[(&str, &str)] = &[
        ("file", "file_path"),
        ("statement_format", "format"),
        ("column_map", "column_map"),
        ("currency", "currency"),
        ("account", "account"),
        ("label", "label"),
        ("dry_run", "dry_run"),
        ("import", "import_id"),
        ("direction", "direction"),
        ("document", "document"),
        ("limit", "limit"),
        ("line", "line_ids"),
    ];
    let mut pairs: Vec<(&str, Value)> = NAMES
        .iter()
        .filter_map(|(option, name)| ns.get(option).map(|v| (*name, v.clone())))
        .collect();
    if ns.flag("confirm") {
        pairs.push(("confirm", s("DELETE")));
    }
    match ns.get("transaction") {
        Some(list @ Value::List(_)) => pairs.push(("transaction_ids", list.clone())),
        Some(one) => pairs.push(("transaction", one.clone())),
        None => {}
    }
    dict(pairs)
}

/// The payments `bank-lines p2p` names: stored lines, or one by its facts.
fn payments(ns: &Namespace) -> Value {
    let mut named = match ns.get("line") {
        Some(Value::List(ids)) => ids
            .iter()
            .map(|id| dict([("line_id", id.clone())]))
            .collect(),
        _ => Vec::new(),
    };
    let given = |name| ns.get(name).filter(|value| **value != Value::Null);
    let facts: Vec<_> = ["amount", "currency", "booking_date"]
        .into_iter()
        .filter_map(|name| given(name).map(|value| (name, value.clone())))
        .collect();
    if !facts.is_empty() {
        named.push(dict(facts));
    }
    let mut args = dict([("payments", Value::List(named))]);
    if let Some(days) = given("days") {
        kassiber_envelope::set(&mut args, "days", days.clone());
    }
    args
}

pub fn execute(book: &mut dyn Book, kind: &str, ns: &Namespace) -> Result<Value, AppError> {
    let args = match kind {
        "ui.source_funds.bank_lines.p2p" => payments(ns),
        _ => args(ns),
    };
    let command = Command::from_args(kind, &args)?;
    book.bank_statements(ns.get("workspace"), ns.get("profile"), &command)
}
