//! Bank-statement kinds (docs/reference/bank-statements.md). Evidence only:
//! no kind here writes transactions, journals or balances. Arguments are
//! read by the shared `Command::from_args`, as for the CLI.
use kassiber_envelope::{dict, get, s, type_name, AppError};
use kassiber_pyjson::{Key, Value};
use kassiber_runtime::store::Book;
use kassiber_transactions::bank_statements::{Command, KINDS};

pub fn handles(kind: &str) -> bool {
    KINDS.iter().any(|(k, _)| *k == kind)
}

pub fn kinds() -> impl Iterator<Item = &'static str> {
    KINDS.iter().map(|(kind, _)| *kind)
}

/// A statement picked in Smart Import: `inbox` names it by the preview's
/// paths, index and digest instead of `file_path`. The importer gets the path
/// found and refuses other bytes than the ones reviewed. Desktop only; the
/// path never leaves the daemon.
pub fn resolve_inbox(args: Option<Value>) -> Result<Option<Value>, AppError> {
    let Some(Value::Dict(pairs)) = &args else {
        return Ok(args);
    };
    let Some(selection) = args.as_ref().and_then(|a| get(a, "inbox")) else {
        return Ok(args);
    };
    let invalid = || AppError::new("validation", "Select one bank statement to import");
    let source = kassiber_wallets::smart_import::reviewed_source(selection)?;
    if !matches!(source.format, "bank_csv" | "camt053")
        || pairs.iter().any(|(key, _)| *key == Key::from("file_path"))
    {
        return Err(invalid());
    }
    let mut args: Vec<_> = pairs
        .iter()
        .filter(|(key, _)| *key != Key::from("inbox"))
        .cloned()
        .collect();
    let path = source.path.to_str().ok_or_else(invalid)?;
    args.push((Key::from("file_path"), s(path)));
    let digest = get(selection, "digest").cloned().ok_or_else(invalid)?;
    args.push((Key::from("expected_sha256"), digest));
    Ok(Some(Value::Dict(args)))
}

pub fn execute(book: &mut dyn Book, kind: &str, args: Option<&Value>) -> Result<Value, AppError> {
    let empty = dict::<&str>([]);
    let args = args.filter(|v| !matches!(v, Value::Null)).unwrap_or(&empty);
    if !matches!(args, Value::Dict(_)) {
        return Err(AppError::new("validation", "daemon args must be an object")
            .with_details(dict([("type", s(type_name(args)))])));
    }
    book.bank_statements(None, None, &Command::from_args(kind, args)?)
}
