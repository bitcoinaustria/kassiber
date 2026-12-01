//! The custodial platforms whose movement rows the automatic exchange rules
//! link to the owner's own wallets: by the txid a row names
//! (`exchange_txid_exact`) or, without one, by exact amount and time
//! (`exchange_amount_time_unique`). One registry for both rules, so a
//! platform row naming a valid txid never falls between them.
//!
//! The store's `exchange-amount-time-v1` invalidation selects the same kinds
//! in SQL (`kassiber_store::semantics`); a journals test fails when the two
//! lists drift apart.
use crate::{codec::text, python_text::PythonText};
use serde_json::Value;

/// Custodial platform and broker wallet kinds. A row whose amount turns out
/// gross (the platform's fee included without saying so) still fails the
/// exact-amount checks of either rule and keeps its previous treatment.
pub const KINDS: [&str; 14] = [
    "21bitcoin",
    "binance",
    "bitcoinde",
    "bitfinex",
    "bitpanda",
    "bitstamp",
    "bitvavo",
    "bullbitcoin",
    "coinbase",
    "coinfinity",
    "kraken",
    "pocketbitcoin",
    "river",
    "strike",
];

/// Row kinds of a movement in or out of the platform that amount and time
/// may link; a trade (`buy`, `sell`), fee, reward or any other kind never
/// does.
pub const MOVEMENT_KINDS: [&str; 11] = [
    "",
    "deposit",
    "receive",
    "received",
    "send",
    "sent",
    "transfer",
    "transfer_in",
    "transfer_out",
    "withdraw",
    "withdrawal",
];

/// Whether a stored `wallet_kind` names a custodial platform.
pub(super) fn platform(wallet_kind: &Value) -> bool {
    KINDS.contains(&text(wallet_kind).py_strip().py_lower().as_str())
}

/// Whether a stored row `kind` is a movement.
pub(super) fn movement(kind: &Value) -> bool {
    MOVEMENT_KINDS.contains(&text(kind).py_strip().py_lower().as_str())
}
