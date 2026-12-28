//! The Connections screen's local catalog (`_connections_sources_payload`,
//! `list_wallet_kinds`). Reads only: no book, configuration or network access.
use kassiber_envelope::{dict, s};
use kassiber_pyjson::Value as Py;

/// `_UI_WALLET_SOURCE_FORMATS`, the import formats the daemon accepts.
pub const SOURCE_FORMATS: &[&str] = &[
    "json",
    "csv",
    "btcpay_json",
    "btcpay_csv",
    "phoenix_csv",
    "coinosv3_csv",
    "river_csv",
    "bullbitcoin_csv",
    "bullbitcoin_wallet_csv",
    "coinfinity_csv",
    "21bitcoin_csv",
    "pocketbitcoin_csv",
    "relai_csv",
    "traderepublic_csv",
    "strike_csv",
    "bisq_csv",
    "bitfinex_csv",
    "ledgerlive_csv",
    "binance_supplemental_csv",
    "binance_history_csv",
    "bitpanda_csv",
    "kraken_csv",
    "bitvavo_csv",
    "bitstamp_csv",
    "bitcoinde_csv",
    "cointracking_csv",
    "blockpit_csv",
    "wasabi_bundle",
    "generic_ledger",
];

/// `list_wallet_kinds()`: `WALLET_KINDS` with their catalog rows, checked
/// against Python by `tests/test_connection_catalog_drift.py`.
pub fn wallet_kinds() -> Py {
    kassiber_pytext::loads(include_str!("connections_catalog.json")).expect("wallet kind catalog")
}

/// `ui.connections.sources`: wallet kinds plus the sorted source formats.
pub fn sources() -> Py {
    let mut formats = SOURCE_FORMATS.to_vec();
    formats.sort_unstable();
    dict([
        ("wallet_kinds", wallet_kinds()),
        (
            "source_formats",
            Py::List(formats.into_iter().map(s).collect()),
        ),
    ])
}
