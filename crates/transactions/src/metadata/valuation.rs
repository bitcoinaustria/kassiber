//! Bind price edits and their reversals to the complete reviewed valuation.
use super::*;
use kassiber_store::WriteLock;
use sha2::{Digest, Sha256};

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Use the same evidence as a transaction confirmation. Only the resulting
/// restriction belongs in a revision, never the source payload.
pub(super) fn unsplit_debit(tx: &Value) -> bool {
    let fields = dict(
        [
            "direction",
            "fee",
            "amount_includes_fee",
            "raw_json",
            "observation_fee_attribution",
        ]
        .map(|key| (key, value(tx, key))),
    );
    kassiber_custody::interpretation::confirmation_has_unsplit_debit(
        &kassiber_custody::codec::to_json(&fields),
    )
}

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
    let mut snapshot = dict(columns.map(|key| {
        // Legacy amounts and fees can be SQLite blobs. Bind their raw
        // bytes separately from text or numbers without rewriting the row
        // or changing the existing encoding for ordinary observations.
        let stored = match value(tx, key) {
            Value::Bytes(bytes) => dict([("$sqlite_blob_sha256", s(digest(&bytes)))]),
            other => other,
        };
        (key, stored)
    }));
    if unsplit_debit(tx) {
        kassiber_envelope::set(&mut snapshot, "unsplit_debit", Value::Bool(true));
    }
    Ok(digest(json(&snapshot)?.as_bytes()))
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

pub(super) fn pricing_field(field: &str) -> bool {
    history::FIELDS
        .iter()
        .any(|&(key, _, family)| key == field && family == "pricing")
}

/// Check the full event even for a single-field reversal. Never detach a
/// number from its counterpart or provenance. A reference-only correction
/// can be undone separately from a label correction on the same price.
pub(super) fn check_reversal(
    conn: &WriteLock<'_>,
    tx: &Value,
    fields: &[Value],
    selected: Option<&str>,
) -> Result<()> {
    let selected = selected.filter(|f| !f.is_empty());
    if selected.is_some_and(|field| !pricing_field(field)) {
        return Ok(());
    }
    let mut prices = fields
        .iter()
        .map(|row| text(row, "field"))
        .filter(|f| pricing_field(f))
        .peekable();
    if prices.peek().is_none() {
        return Ok(());
    }
    if let Some(key) = selected {
        if prices.any(|field| {
            field != key
                && !(key == "pricing_external_ref"
                    && matches!(field, "fiat_currency" | "pricing_pair"))
        }) {
            return Err(AppError::new(
                "conflict",
                "Revert the complete pricing edit together.",
            ));
        }
    }
    let current = revision(tx)?;
    for row in fields {
        let field = text(row, "field");
        if pricing_field(field) {
            let diff = history::load(&value(row, "diff_json"));
            if !matches!(&diff, Value::Dict(pairs) if pairs.len() == 1)
                || text(&diff, "pricing_revision_after") != current
            {
                return Err(conflict());
            }
        } else if selected.is_some() {
            continue;
        }
        if json(&history::state(conn, tx, field)?)?
            != json(&history::load(&value(row, "after_value")))?
        {
            return Err(AppError::new(
                "conflict",
                "This transaction has changed since the pricing edit.",
            ));
        }
    }
    Ok(())
}
