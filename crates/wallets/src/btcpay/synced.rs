//! Whether a hashed row is the BTCPay sync's own, for custody's payment-hash
//! provenance (docs/reference/custody-resolution.md#exchange-lightning-payments).
//!
//! A wallet's `sync_source` is configuration, not proof that a row came from
//! the sync: a file import into a BTCPay-synced wallet, or a row an earlier
//! build imported before import batches were recorded, may carry any label
//! and raw payload. The proof is bound to the row itself: a payment-ledger
//! row names the stable key of the stored BTCPay provenance record (which
//! only the sync writes) that names the same payment hash; a Bark Lightning
//! row carries the Bark sync's provenance stamp (`bark::sync_stamped`, which
//! file imports strip), its raw shape for the wallet's own store, its payment
//! hash, and the sync's identity for that Bark row. A Bark row stored before
//! the sync stamped Lightning rows takes the stamp on the next sync
//! (`sync::btcpay::bark_wallet` reads the whole history once); until then it
//! proves nothing.
use super::{bark, ledger, Result};
use kassiber_chain::btcpay::payment_methods::{self as methods, BARK_PAYMENT_METHOD_ID};
use kassiber_store::rusqlite::{Connection, OptionalExtension};
use serde_json::Value as J;

/// The stored row's facts the check reads.
pub struct HashedRow<'a> {
    pub external_id: &'a str,
    pub direction: &'a str,
    pub payment_hash: &'a str,
    pub payment_hash_source: &'a str,
    pub raw_json: &'a str,
}

fn lower(value: Option<&J>) -> String {
    value
        .and_then(J::as_str)
        .map(|text| text.trim().to_ascii_lowercase())
        .unwrap_or_default()
}

fn trimmed(value: Option<&J>) -> &str {
    value.and_then(J::as_str).map(str::trim).unwrap_or("")
}

/// Whether `profile_id` holds a BTCPay provenance record of `store` with
/// `stable_key`, of `record_type` and naming `hash` when given.
fn record(
    conn: &Connection,
    profile_id: &str,
    store: &str,
    stable_key: &str,
    expect: Option<(&str, &str)>,
) -> Result<bool> {
    let exists = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'btcpay_provenance_records')",
            [],
            |row| row.get::<_, bool>(0),
        )
        .map_err(crate::database_error)?;
    if !exists {
        return Ok(false);
    }
    let found = conn
        .query_row(
            "SELECT record_type, payment_hash FROM btcpay_provenance_records \
             WHERE profile_id = ?1 AND store_id = ?2 AND stable_key = ?3",
            [profile_id, store, stable_key],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                ))
            },
        )
        .optional()
        .map_err(crate::database_error)?;
    let Some((kind, stored_hash)) = found else {
        return Ok(false);
    };
    Ok(match expect {
        None => true,
        Some((record_type, hash)) => {
            kind.as_deref().map(str::trim) == Some(record_type)
                && stored_hash.is_some_and(|stored| stored.trim().eq_ignore_ascii_case(hash))
        }
    })
}

/// Whether the hashed `row` of a wallet configured as `config`, which no file
/// import created, is the BTCPay sync's own row.
pub fn owns_payment_hash(
    conn: &Connection,
    profile_id: &str,
    config: &J,
    row: &HashedRow<'_>,
) -> Result<bool> {
    if lower(config.get("sync_source")) != "btcpay" {
        return Ok(false);
    }
    let store = trimmed(config.get("store_id"));
    let Ok(J::Object(raw)) = serde_json::from_str::<J>(row.raw_json) else {
        return Ok(false);
    };
    let hash = row.payment_hash.trim();
    let external_id = row.external_id;
    if store.is_empty() || hash.is_empty() || trimmed(raw.get("store_id")) != store {
        return Ok(false);
    }
    let direction = row.direction.trim().to_ascii_lowercase();
    let source = row.payment_hash_source.trim().to_ascii_lowercase();
    let ledger_wallet = ledger::is_ledger(config);
    match (source.as_str(), lower(raw.get("source")).as_str()) {
        ("btcpay", ledger::RAW_SOURCE) if ledger_wallet => {
            let record_type = match direction.as_str() {
                "inbound" => "payment",
                "outbound" => "payout",
                _ => return Ok(false),
            };
            if lower(raw.get("record_type")) != record_type
                || trimmed(raw.get("stable_key")) != external_id
            {
                return Ok(false);
            }
            record(
                conn,
                profile_id,
                store,
                external_id,
                Some((record_type, hash)),
            )
        }
        (bark::PAYMENT_HASH_SOURCE, bark::RAW_SOURCE) => {
            let method = config
                .get("payment_method_id")
                .and_then(J::as_str)
                .unwrap_or_default();
            let kind = match direction.as_str() {
                "inbound" => "lightning-receive",
                "outbound" => "lightning-send",
                _ => return Ok(false),
            };
            let bark_row = trimmed(raw.get("bark_row_id"));
            if ledger_wallet
                || !bark::sync_stamped(&raw)
                || methods::canonical(method) != BARK_PAYMENT_METHOD_ID
                || lower(raw.get("part")) != bark::PART_PRINCIPAL
                || lower(raw.get("kind")) != kind
                || bark_row.is_empty()
                || !trimmed(raw.get("bark_payment_hash")).eq_ignore_ascii_case(hash)
            {
                return Ok(false);
            }
            // The sync's identity for the Bark row, or the BTCPay record a
            // migrated row kept as its identity.
            Ok(
                external_id == bark::fallback_identity(store, bark_row, bark::PART_PRINCIPAL)
                    || record(conn, profile_id, store, external_id, None)?,
            )
        }
        _ => Ok(false),
    }
}
