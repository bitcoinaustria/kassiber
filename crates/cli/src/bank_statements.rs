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
        ("line_id", "line_id"),
        ("amount", "amount"),
        ("estimate", "estimate"),
        ("booking_date", "booking_date"),
        ("days", "days"),
        ("row", "row"),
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

pub fn execute(book: &mut dyn Book, kind: &str, ns: &Namespace) -> Result<Value, AppError> {
    let args = args(ns);
    let command = if kind == "ui.source_funds.bank_lines.p2p" {
        // Only the CLI reads a statement file for this comparison.
        Command::P2p(kassiber_transactions::bank_statements::p2p::Request::from_cli(&args)?)
    } else {
        Command::from_args(kind, &args)?
    };
    book.bank_statements(ns.get("workspace"), ns.get("profile"), &command)
}
