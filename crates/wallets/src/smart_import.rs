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
    if !(1..=512).contains(&items.len()) {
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

/// Private handoff to the native picker. A fresh scan binds the reviewed
/// ordinal to its exact bytes or canonical public policy. No file path appears in ordinary preview data.
pub fn select(
    conn: &kassiber_store::rusqlite::Connection,
    profile: &str,
    args: &Value,
) -> Result<Value, AppError> {
    use crate::file_import::Format;
    let paths = selected_paths(get(args, "paths"))?;
    let invalid = || {
        AppError::new(
            "validation",
            "Select a validated export from the current preview.",
        )
    };
    let (Some(Value::Int(index)), Some(Value::Str(digest))) =
        (get(args, "index"), get(args, "digest"))
    else {
        return Err(invalid());
    };
    let index = usize::try_from(index.clone())
        .ok()
        .filter(|n| (1..=512).contains(n))
        .ok_or_else(invalid)?;
    let digest = digest
        .as_str()
        .filter(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(invalid)?;
    let file = match crate::inbox::selection(&paths, index, digest)? {
        crate::inbox::Selection::Public(public) => {
            return Ok(dict([
                ("source_format", s("wallet_material")),
                ("wallet_material", s(public)),
            ]));
        }
        crate::inbox::Selection::File(file) => file,
    };
    let name = &file.format;
    if matches!(name.as_str(), "bank_csv" | "camt053") {
        // A recognized header alone cannot validate a statement. A parse
        // refusal opens manual recovery without echoing any banking text.
        let rows = kassiber_transactions::bank_statements::p2p::payment_rows(&file.bytes)
            .unwrap_or(Value::Null);
        return Ok(dict([
            ("source_format", s(name.as_str())),
            ("payment_rows", rows),
        ]));
    }
    let format = Format::from_source_format(name)
        .filter(|&f| crate::inbox::supports_handoff(f))
        .ok_or_else(invalid)?;
    let mut result = dict([
        ("source_file", s(file.path.to_str().ok_or_else(invalid)?)),
        ("source_format", s(name.as_str())),
        (
            "preview_token",
            s(crate::inbox::token(profile, format, &file.bytes)),
        ),
    ]);
    use crate::inbox::Destination;
    let mut destination = file.destination(conn, profile, format, digest)?;
    if let Some(candidates) = file.scope_candidates(conn, profile, format)? {
        let review = match &destination {
            Destination::Matched(id, _) => candidates.get(id) != Some(&false),
            Destination::Narrow(id) => candidates.get(id) != Some(&true),
            Destination::New => !candidates.is_empty(),
            Destination::Review => true,
        };
        if review {
            destination = Destination::Review;
        }
        if !matches!(destination, Destination::New) {
            let flags = candidates
                .into_iter()
                .map(|(id, narrow)| dict([("id", s(id)), ("needs_scope", Value::Bool(narrow))]))
                .collect();
            kassiber_envelope::set(&mut result, "scope_candidates", Value::List(flags));
        }
    }
    match destination {
        Destination::Matched(wallet, reason) => {
            kassiber_envelope::set(&mut result, "suggested_wallet", s(wallet));
            kassiber_envelope::set(&mut result, "match_reason", s(reason));
        }
        Destination::Narrow(wallet) => {
            kassiber_envelope::set(&mut result, "scope_wallet", s(wallet))
        }
        Destination::Review => {
            kassiber_envelope::set(&mut result, "review_target", Value::Bool(true))
        }
        Destination::New => {}
    }
    Ok(result)
}
