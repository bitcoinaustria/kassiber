//! Bind corrections to the price and observation the editor actually read.
use super::*;
use kassiber_store::WriteLock;
use sha2::{Digest, Sha256};

/// Use the stored columns, never the rounded, signed or pair-derived display
/// figures. Unrelated edits such as notes and tags do not invalidate a price.
pub(crate) fn revision(tx: &Value) -> Result<String> {
    let columns = [
        "workspace_id",
        "profile_id",
        "id",
        "wallet_id",
        "asset",
        "occurred_at",
        "confirmed_at",
        "direction",
        "amount",
        "fee",
        "amount_includes_fee",
        "fiat_currency",
        "fiat_rate",
        "fiat_rate_exact",
        "fiat_value",
        "fiat_value_exact",
        "fiat_price_source",
        "pricing_source_kind",
        "pricing_provider",
        "pricing_pair",
        "pricing_timestamp",
        "pricing_fetched_at",
        "pricing_granularity",
        "pricing_method",
        "pricing_external_ref",
        "pricing_quality",
        "pricing_review_accepted_price",
    ];
    if columns.iter().any(|key| get(tx, key).is_none()) {
        return Err(AppError::new(
            "internal_error",
            "Incomplete pricing snapshot.",
        ));
    }
    let snapshot = dict(columns.map(|key| (key, value(tx, key))));
    Ok(Sha256::digest(json(&snapshot)?.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn conflict() -> AppError {
    AppError::new(
        "conflict",
        "Review the current transaction price before changing it.",
    )
}

pub(super) fn check(tx: &Value, expected: Option<&str>) -> Result<()> {
    if expected != Some(revision(tx)?.as_str()) {
        return Err(conflict());
    }
    Ok(())
}

pub(super) fn correction_field(field: &str) -> bool {
    matches!(
        field,
        "fiat_currency" | "pricing_pair" | "pricing_external_ref"
    )
}

// The same classification applies to a correction and its forward undo.
pub(super) fn correction<'a>(fields: impl Iterator<Item = &'a str>) -> bool {
    let mut found = false;
    for field in fields {
        if correction_field(field) {
            found = true;
        } else if history::FIELDS
            .iter()
            .any(|&(key, _, family)| key == field && family == "pricing")
        {
            return false;
        }
    }
    found
}

/// Check the complete event before narrowing a field undo. A currency and
/// its pricing pair must move together. Other fields can still be undone
/// independently, even when the price has since changed.
pub(super) fn check_reversal(
    conn: &WriteLock<'_>,
    tx: &Value,
    fields: &[Value],
    selected: Option<&str>,
) -> Result<()> {
    let selected = selected.filter(|f| !f.is_empty());
    if selected.is_some_and(|field| !correction_field(field)) {
        return Ok(());
    }
    let names = || fields.iter().map(|row| text(row, "field"));
    if matches!(selected, Some("fiat_currency" | "pricing_pair"))
        && names().any(|field| field == "fiat_currency")
        && names().any(|field| field == "pricing_pair")
    {
        return Err(AppError::new(
            "conflict",
            "Revert the currency and pricing pair together.",
        ));
    }
    // A standalone reference or currency reversal needs its own binding
    // even if the original event was a full reprice. A complete historical
    // reprice still restores its own price through the usual validation.
    if selected.is_none() && !correction(names()) {
        return Ok(());
    }
    let current = revision(tx)?;
    for row in fields {
        let field = text(row, "field");
        if selected.is_some_and(|key| key != field) {
            continue;
        }
        if correction_field(field) {
            let diff = history::load(&value(row, "diff_json"));
            if text(&diff, "pricing_revision_after") != current {
                return Err(conflict());
            }
        }
        if json(&history::state(conn, tx, field)?)?
            != json(&history::load(&value(row, "after_value")))?
        {
            return Err(AppError::new(
                "conflict",
                "This edit has changed since the price correction.",
            ));
        }
    }
    Ok(())
}
