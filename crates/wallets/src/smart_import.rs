//! Native user selections only. Never register the path-based interface as an agent tool.
use kassiber_envelope::{get, AppError};
use kassiber_pyjson::Value;
use std::path::PathBuf;

pub use crate::inbox::ReviewedSource;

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

/// One bank statement or public wallet export out of a preview, named by the
/// preview's `paths`, `index` and `digest`. The selection is read again: a file
/// that changed since is refused. The caller opens it in its own review.
pub fn reviewed_source(selection: &Value) -> Result<ReviewedSource, AppError> {
    let invalid = || {
        AppError::new(
            "validation",
            "Select a bank statement or wallet export from the current preview.",
        )
    };
    let paths = selected_paths(get(selection, "paths"))?;
    let (Some(Value::Int(index)), Some(Value::Str(digest))) =
        (get(selection, "index"), get(selection, "digest"))
    else {
        return Err(invalid());
    };
    let index = usize::try_from(index.clone()).map_err(|_| invalid())?;
    crate::inbox::reviewed_source(&paths, index, digest.as_str().ok_or_else(invalid)?)
}
