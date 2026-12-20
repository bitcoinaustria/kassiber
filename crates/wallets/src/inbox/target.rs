//! A destination hint for one rechecked local export. Never select by
//! wallet name, transaction time, amount, or a tax tool's exchange column.
use super::super::{
    assets, database_error, exchange_api, fingerprint, integer_or_zero, lookup, normalize, string,
    Connection, Format,
};
use super::SelectedFile;
use kassiber_envelope::AppError;
use kassiber_store::rusqlite::params;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

impl SelectedFile {
    pub(crate) fn suggested_wallet(
        &self,
        conn: &Connection,
        profile: &str,
        format: Format,
        digest: &str,
    ) -> Result<Option<(String, &'static str)>, AppError> {
        // A run that was rolled back or only skipped rows is insufficient.
        // Match file contents even when the original path has disappeared.
        let mut statement = conn
            .prepare(
                "SELECT DISTINCT b.wallet_id FROM import_batches b
             JOIN wallets w ON w.id=b.wallet_id AND w.profile_id=b.profile_id
             WHERE b.profile_id=?1 AND b.source_format=?2 AND b.file_sha256=?3
             AND EXISTS (SELECT 1 FROM import_batch_transactions bt
                 JOIN transactions t ON t.id=bt.transaction_id
                 WHERE bt.batch_id=b.id AND t.wallet_id=b.wallet_id AND t.profile_id=b.profile_id
                 AND COALESCE(t.excluded,0)=0) LIMIT 2",
            )
            .map_err(database_error)?;
        let mut wallets = statement
            .query_map(params![profile, format.name(), digest], |r| {
                r.get::<_, String>(0)
            })
            .map_err(database_error)?
            .collect::<Result<BTreeSet<_>, _>>()
            .map_err(database_error)?;
        let reason = if wallets.is_empty() {
            "provider_id"
        } else {
            "same_file"
        };
        // Use the importer's own eligibility rules (in particular, no
        // synthetic ids or batch payment hashes). A tie or an incomplete
        // search must never preselect an account.
        if let Some(exchange) = exchange_api::account(format, None) {
            let deadline = Instant::now() + Duration::from_secs(2);
            for row in &self.parsed {
                let record = normalize(row)?;
                for id in exchange_api::holding(conn, profile, exchange, "", &record)? {
                    let Some(previous) = lookup(conn, &id, &record, &fingerprint(&id, &record))?
                    else {
                        return Ok(None);
                    };
                    if integer_or_zero(previous.get("excluded")) != 0
                        || [
                            "occurred_at",
                            "amount",
                            "fee",
                            "direction",
                            "asset",
                            "external_id",
                        ]
                        .iter()
                        .any(|key| previous.get(*key) != record.fields.get(*key))
                        || ["fiat_currency", "fiat_value_exact"].iter().any(|key| {
                            let supplied = string(&record.fields, key);
                            !supplied.is_empty() && supplied != string(&previous, key)
                        })
                    {
                        return Ok(None);
                    }
                    wallets.insert(id);
                }
                if wallets.len() > 1 || Instant::now() >= deadline {
                    return Ok(None);
                }
            }
        }
        if wallets.len() != 1 {
            return Ok(None);
        }
        let id = wallets.pop_first().expect("single candidate");
        if id.is_empty()
            || id == "__new__"
            || (self.crypto && assets::Scope::of_wallet(conn, &id)? != assets::Scope::Crypto)
        {
            return Ok(None);
        }
        Ok(Some((id, reason)))
    }
}
