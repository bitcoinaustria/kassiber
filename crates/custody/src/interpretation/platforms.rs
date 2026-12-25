//! The custodial platforms whose movement rows the automatic exchange rules
//! link to the owner's own wallets: by the txid a row names
//! (`exchange_txid_exact`) or, without one, by exact amount and time
//! (`exchange_amount_time_unique`). One registry for both rules, so a
//! platform row naming a valid txid never falls between them. A generic
//! import wallet counts as a platform only when the owner binds it to one
//! (`BINDABLE`, the wallet config's `exchange_platform_binding`).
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
pub const KINDS: [&str; 16] = [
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
    "coinos",
    "kraken",
    "pocketbitcoin",
    "river",
    "strike",
    "traderepublic",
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
/// `BINDING` (one of `KINDS`): a generic import (`custom`) holding one
/// platform account's rows. Its rows then count as that platform's for every
/// exchange rule, held to that platform's rail and address checks. A
/// tax-tool migration wallet (`cointracking`, `blockpit`) mixes every
/// account of one export, so it is never bindable; a counterparty label on
/// a row never binds.
pub const BINDABLE: [&str; 1] = [GENERIC];

/// The generic import wallet kind.
const GENERIC: &str = "custom";

/// The wallet config key of the binding. Only `wallets update` writes it,
/// validated and in the canonical form (one of `KINDS` exactly); any other
/// value, and the free-form `platform` key earlier builds stored, binds
/// nothing.
pub const BINDING: &str = "exchange_platform_binding";

/// Whether `value` is a binding's canonical value: one of `KINDS`, exactly.
pub fn canonical_binding(value: &Value) -> Option<&'static str> {
    let value = value.as_str()?;
    KINDS.iter().copied().find(|kind| *kind == value)
}

/// Bitstamp's `type` values of a move inside Bitstamp (sub-account and
/// inter-account transfers), compared after [`fold`]: such a row is off
/// chain (`amount_time::off_chain`).
pub const BITSTAMP_INTERNAL_TYPES: [&str; 2] = ["14", "35"];

/// How the exchange rules read a raw platform value they compare against a
/// constant (a rail, a type, a marker): stripped and lowercased. The replay
/// projection keeps a value as written when this reads it as such a
/// constant (`crates/replay/src/projection.rs`).
pub fn fold(text: &str) -> String {
    text.py_strip().py_lower()
}

/// The column a raw key names for River's importer: it strips keys and
/// compares them casefolded (`file_import::river::column`), so `Method`,
/// `method` and ` METHOD ` are one column.
pub fn river_column(key: &str) -> String {
    fold(key)
        .replace('ſ', "s")
        .replace('ß', "ss")
        .replace('ﬀ', "ff")
        .replace('ﬁ', "fi")
        .replace('ﬂ', "fl")
        .replace('ﬃ', "ffi")
        .replace('ﬄ', "ffl")
        .replace(['ﬅ', 'ﬆ'], "st")
}

/// River's columns the exchange rules read under any spelling
/// ([`river_columns`]): its rail and its address columns.
pub const RIVER_COLUMNS: [&str; 3] = ["method", "destination", "source"];

/// The values of every key of `raw` that River's importer would read as the
/// column `name` (lowercase, one of [`RIVER_COLUMNS`]; [`river_column`]).
/// All spellings are returned; a row rarely carries two.
pub(super) fn river_columns<'a>(raw: &'a Value, name: &str) -> Vec<&'a Value> {
    raw.as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| river_column(key) == name)
        .map(|(_, value)| value)
        .collect()
}

/// Whether a stored `wallet_kind` names a custodial platform.
fn platform(wallet_kind: &Value) -> bool {
    KINDS.contains(&text(wallet_kind).py_strip().py_lower().as_str())
}

/// The platform the owner bound the row's wallet to: the wallet config's
/// `BINDING`, read only for a `BINDABLE` wallet kind and only in its
/// canonical form.
fn bound<R: Fields + ?Sized>(row: &R) -> Option<&'static str> {
    let kind = text(row.at("wallet_kind")).py_strip().py_lower();
    if !BINDABLE.contains(&kind.as_str()) {
        return None;
    }
    let config = graph::transfer_object_ref(if truth(row.at("config_json")) {
        row.at("config_json")
    } else {
        row.at("wallet_config_json")
    });
    canonical_binding(&config.field(BINDING))
}

/// The wallet kind whose provider safeguards (rail, off-chain and address
/// fields) apply to the row: the platform a bound wallet is bound to, else
/// the row's own wallet kind, stripped and lowercased.
pub(crate) fn effective_kind<R: Fields + ?Sized>(row: &R) -> String {
    bound(row).map_or_else(
        || text(row.at("wallet_kind")).py_strip().py_lower(),
        str::to_owned,
    )
}

/// Whether the row is a custodial platform's: its wallet is of a platform
/// kind, or the owner bound the wallet to one.
pub(crate) fn is_platform_row<R: Fields + ?Sized>(row: &R) -> bool {
    platform(row.at("wallet_kind")) || bound(row).is_some()
}

/// Whether a stored row `kind` is a movement.
pub(super) fn movement(kind: &Value) -> bool {
    MOVEMENT_KINDS.contains(&text(kind).py_strip().py_lower().as_str())
}
