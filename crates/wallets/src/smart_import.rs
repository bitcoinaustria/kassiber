//! Native user selections only. Never register the path-based interface as an agent tool.
use kassiber_envelope::{dict, get, s, AppError};
use kassiber_pyjson::Value;
use std::path::PathBuf;

pub(crate) fn selected_paths(paths: Option<&Value>) -> Result<Vec<PathBuf>, AppError> {
    let invalid = || {
        AppError::new(
            "validation",
            "Select between 1 and 512 local files or folders.",
        )
    };
    let Some(Value::List(items)) = paths else {
        return Err(invalid());
    };
    if !(1..=crate::inbox::MAX_ENTRIES).contains(&items.len()) {
        return Err(invalid());
    }
    items
        .iter()
        .map(|item| {
            let Value::Str(path) = item else {
                return Err(invalid());
            };
            path.as_str()
                .filter(|s| !s.trim().is_empty() && !s.contains('\0'))
                .map(PathBuf::from)
                .ok_or_else(invalid)
        })
        .collect()
}

pub fn preview(paths: Option<&Value>) -> Result<Value, AppError> {
    let paths = selected_paths(paths)?;
    kassiber_custody::codec::from_json(&crate::inbox::preview(&paths))
        .map_err(|_| AppError::new("internal_error", "Could not prepare the import preview."))
}

/// Hand a recognized statement or public wallet policy to its own review. A
/// fresh scan binds the reviewed ordinal to its exact content. The answer has
/// no file path. A ready export goes through the import plan.
pub fn select(args: &Value) -> Result<Value, AppError> {
    use crate::inbox::Handoff;
    let paths = selected_paths(get(args, "paths"))?;
    let invalid = || {
        AppError::new(
            "validation",
            "Select a statement or wallet file from the current preview.",
        )
    };
    let (Some(Value::Int(index)), Some(Value::Str(digest))) =
        (get(args, "index"), get(args, "digest"))
    else {
        return Err(invalid());
    };
    let index = usize::try_from(index.clone())
        .ok()
        .filter(|n| (1..=crate::inbox::MAX_ENTRIES).contains(n))
        .ok_or_else(invalid)?;
    let digest = digest
        .as_str()
        .filter(|v| kassiber_store::valid_hex(v, 64))
        .ok_or_else(invalid)?;
    Ok(match crate::inbox::handoff(&paths, index, digest)? {
        Handoff::Public(public) => dict([
            ("source_format", s("wallet_material")),
            ("wallet_material", s(public)),
        ]),
        Handoff::Statement { format, bytes } => {
            // A recognized header alone cannot validate a statement. A parse
            // refusal opens manual recovery without echoing any banking text.
            let rows = kassiber_transactions::bank_statements::p2p::payment_rows(&bytes)
                .unwrap_or(Value::Null);
            dict([("source_format", s(format)), ("payment_rows", rows)])
        }
    })
}
