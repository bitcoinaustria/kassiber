//! The custodial platforms whose movement rows the automatic exchange rules
//! link to the owner's own wallets: by the txid a row names
//! (`exchange_txid_exact`) or, without one, by exact amount and time
//! (`exchange_amount_time_unique`). One registry for both rules, so a
//! platform row naming a valid txid never falls between them. A generic or
//! migration wallet counts as a platform only when the owner binds it to
//! one (`BINDABLE`, the wallet config's `platform`).
//!
//! The store's `exchange-amount-time-v1` invalidation selects the same kinds
//! in SQL (`kassiber_store::semantics`); a journals test fails when the two
//! lists drift apart.
use crate::{
    codec::{text, truth},
    fields::Fields,
    graph,
    python_text::PythonText,
};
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

/// Wallet kinds the owner may bind to a platform with the wallet config's
/// `platform` (one of `KINDS`): a generic import (`custom`) or a tax-tool
/// migration (`cointracking`, `blockpit`) holding one platform account's
/// rows. Their rows then count as that platform's for both exchange rules;
/// a counterparty label on a row never binds.
pub const BINDABLE: [&str; 3] = ["blockpit", "cointracking", "custom"];

/// The values of every key of `raw` that River's importer would read as the
/// column `name` (lowercase): it strips keys and compares them casefolded
/// (`file_import::river::column`), so `Method`, `method` and `METHOD` are one
/// column. All spellings are returned; a row rarely carries two.
pub(super) fn river_columns<'a>(raw: &'a Value, name: &str) -> Vec<&'a Value> {
    let fold = |key: &str| {
        key.py_strip()
            .py_lower()
            .replace('ſ', "s")
            .replace('ß', "ss")
            .replace('ﬀ', "ff")
            .replace('ﬁ', "fi")
            .replace('ﬂ', "fl")
            .replace('ﬃ', "ffi")
            .replace('ﬄ', "ffl")
            .replace(['ﬅ', 'ﬆ'], "st")
    };
    raw.as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| fold(key) == name)
        .map(|(_, value)| value)
        .collect()
}

/// Whether a stored `wallet_kind` names a custodial platform.
fn platform(wallet_kind: &Value) -> bool {
    KINDS.contains(&text(wallet_kind).py_strip().py_lower().as_str())
}

/// The platform the owner bound the row's wallet to: the wallet config's
/// `platform`, read only for a `BINDABLE` wallet kind and only when it
/// names one of `KINDS`.
fn bound<R: Fields + ?Sized>(row: &R) -> bool {
    let kind = text(row.at("wallet_kind")).py_strip().py_lower();
    if !BINDABLE.contains(&kind.as_str()) {
        return false;
    }
    let config = graph::transfer_object_ref(if truth(row.at("config_json")) {
        row.at("config_json")
    } else {
        row.at("wallet_config_json")
    });
    platform(&config.field("platform"))
}

/// Whether the row is a custodial platform's: its wallet is of a platform
/// kind, or the owner bound the wallet to one.
pub(super) fn row<R: Fields + ?Sized>(row: &R) -> bool {
    platform(row.at("wallet_kind")) || bound(row)
}

/// Whether a stored row `kind` is a movement.
pub(super) fn movement(kind: &Value) -> bool {
    MOVEMENT_KINDS.contains(&text(kind).py_strip().py_lower().as_str())
}
