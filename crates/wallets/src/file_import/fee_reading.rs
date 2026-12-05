//! `fee_reading_needs_reimport`: rows still carrying an outdated reading of
//! their fee (`kassiber_store::fee_reading`), shaped as report-blocking
//! quarantines like the Bisq holds.
use super::*;

pub use kassiber_store::fee_reading::HOLD_REASON;

/// One quarantine per active held row of `profile`.
pub fn quarantines(conn: &Connection, profile: &str) -> Result<Vec<Py>, AppError> {
    let held = kassiber_store::fee_reading::held(conn, profile)
        .map_err(|e| AppError::new("database_error", e.to_string()))?;
    let text = |v: &str| Py::Str(v.into());
    Ok(held
        .into_iter()
        .map(|(id, workspace, source, why)| {
            let detail = dict(vec![
                ("source", text(source.label())),
                ("hold_reason", text(&why)),
                ("resolution", text("Import this export again: Kassiber marks the send fee-inclusive (or corrects the file's amount_includes_fee) when the file reproduces it. If a custody review anchors the transaction, revert that review first; if the export no longer imports, exclude the transaction and record it yourself.")),
            ]);
            let detail =
                kassiber_pyjson::dumps(&detail, &kassiber_pyjson::Options::new().sort_keys(true))
                    .expect("plain JSON");
            dict(vec![
                ("transaction_id", text(&id)),
                ("workspace_id", text(&workspace)),
                ("profile_id", text(profile)),
                ("reason", text(HOLD_REASON)),
                ("detail_json", text(&detail)),
            ])
        })
        .collect())
}
