//! Transactions that belong to a trade held in escrow.
use crate::{documents::text, sql::rows};
use kassiber_envelope::AppError;
use kassiber_store::rusqlite::Connection;
use std::collections::BTreeSet;

/// Deposits and payouts of Bisq trades, from the imported trades and from
/// trades still on hold.
pub fn bisq_transactions(conn: &Connection, profile: &str) -> Result<BTreeSet<String>, AppError> {
    let mut ids = BTreeSet::new();
    for row in rows(
        conn,
        "SELECT json_extract(raw_json,'$.bisq_deposit_txid') AS deposit,
        json_extract(raw_json,'$.bisq_payout_txid') AS payout FROM transactions
        WHERE profile_id=? AND excluded=0 AND external_id LIKE 'bisq:%' AND json_valid(raw_json)",
        [profile],
    )? {
        for k in ["deposit", "payout"] {
            let txid = text(&row, k);
            if !txid.is_empty() {
                ids.insert(txid.to_ascii_lowercase());
            }
        }
    }
    use kassiber_store::optional;
    if optional::present(conn, optional::PROVIDER_TRADE_HOLDS)
        .map_err(|e| AppError::new(e.code, e.message).retryable(e.retryable))?
    {
        for row in rows(
            conn,
            "SELECT j.value AS txid FROM provider_trade_holds h JOIN json_each(h.txids_json) j
            WHERE h.profile_id=? AND h.provider='bisq'",
            [profile],
        )? {
            ids.insert(text(&row, "txid").to_ascii_lowercase());
        }
    }
    Ok(ids)
}
