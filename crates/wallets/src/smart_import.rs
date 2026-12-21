//! Native user selections only. Never register the path-based interface as an agent tool.
use kassiber_envelope::AppError;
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
