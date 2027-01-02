//! The setup fields of `ConnectionSource` that overview/catalog.rs (generated for the picker)
//! does not carry: `status`, `setupKind`, `forwardTo`, `walletKind`, `exchange`, `sourceFormat`,
//! `chain`, `network` — per source id, from ui-tauri/src/lib/connectionCatalog.tsx. The tests
//! below keep the wallet kinds and source formats to the ones the daemon accepts.

use crate::overview::add_connection::Source;
use crate::overview::catalog::SOURCES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupKind {
    Descriptor,
    AddressList,
    SilentPayment,
    FileWallet,
    FileEnrichment,
    PriorReport,
    Samourai,
    Btcpay,
    /// The one Coinos setup (token, v3 export, Savings key).
    Coinos,
    BullbitcoinWallet,
    Bip329,
    BackendSettings,
    ExchangeApi,
    Planned,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Meta {
    pub setup: Option<SetupKind>,
    pub forward_to: Option<&'static str>,
    pub wallet_kind: Option<&'static str>,
    pub exchange: Option<&'static str>,
    pub source_format: Option<&'static str>,
    pub chain: Option<&'static str>,
    pub network: Option<&'static str>,
}

/// `meta(id)`; unknown ids have no setup.
pub fn meta(id: &str) -> Meta {
    use SetupKind::*;
    let m = |setup: Option<SetupKind>,
             wallet_kind: Option<&'static str>,
             exchange: Option<&'static str>,
             source_format: Option<&'static str>,
             chain: Option<&'static str>,
             network: Option<&'static str>| Meta {
        setup,
        forward_to: None,
        wallet_kind,
        exchange,
        source_format,
        chain,
        network,
    };
    let fwd = |to: &'static str| Meta {
        forward_to: Some(to),
        ..Meta::default()
    };
    match id {
        "descriptor" => m(
            Some(Descriptor),
            Some("descriptor"),
            None,
            None,
            Some("bitcoin"),
            None,
        ),
        "address-list" => m(
            Some(AddressList),
            Some("address"),
            None,
            None,
            Some("bitcoin"),
            Some("main"),
        ),
        "silent-payment" => m(
            Some(SilentPayment),
            Some("silent-payment"),
            None,
            None,
            Some("bitcoin"),
            Some("main"),
        ),
        "liquid-descriptor" => m(
            Some(Descriptor),
            Some("descriptor"),
            None,
            None,
            Some("liquid"),
            Some("liquidv1"),
        ),
        "samourai" => m(
            Some(Samourai),
            Some("samourai"),
            None,
            None,
            Some("bitcoin"),
            Some("main"),
        ),
        "wasabi" => m(
            Some(FileWallet),
            Some("wasabi"),
            None,
            Some("wasabi_bundle"),
            Some("bitcoin"),
            None,
        ),
        "bitcoin-core" | "electrum" | "esplora" => {
            m(Some(BackendSettings), None, None, None, None, None)
        }
        "sparrow"
        | "specter"
        | "bluewallet"
        | "blockstream-green"
        | "liana"
        | "nunchuk"
        | "bitbox"
        | "trezor"
        | "coldcard"
        | "foundation-passport" => fwd("descriptor"),
        "ledger" => m(
            Some(FileWallet),
            Some("ledgerlive"),
            None,
            Some("ledgerlive_csv"),
            None,
            None,
        ),
        "core-ln" => m(
            Some(BackendSettings),
            Some("coreln"),
            None,
            None,
            None,
            None,
        ),
        "lnd" => m(Some(BackendSettings), Some("lnd"), None, None, None, None),
        "phoenix" => m(
            Some(FileWallet),
            Some("phoenix"),
            None,
            Some("phoenix_csv"),
            None,
            None,
        ),
        "bullbitcoin-wallet" => m(
            Some(BullbitcoinWallet),
            Some("bullbitcoin"),
            None,
            Some("bullbitcoin_wallet_csv"),
            None,
            None,
        ),
        "btcpay" => m(Some(Btcpay), None, None, None, None, None),
        "btcpay-csv" => m(
            Some(FileWallet),
            Some("custom"),
            None,
            Some("btcpay_csv"),
            None,
            None,
        ),
        "river" => m(
            Some(FileWallet),
            Some("river"),
            None,
            Some("river_csv"),
            None,
            None,
        ),
        "bullbitcoin" => m(
            Some(FileEnrichment),
            Some("bullbitcoin"),
            None,
            Some("bullbitcoin_csv"),
            None,
            None,
        ),
        "pocket-bitcoin" => m(
            Some(FileEnrichment),
            Some("pocketbitcoin"),
            None,
            Some("pocketbitcoin_csv"),
            None,
            None,
        ),
        "relai" => m(
            Some(FileEnrichment),
            Some("relai"),
            None,
            Some("relai_csv"),
            None,
            None,
        ),
        "traderepublic" => m(
            Some(FileWallet),
            Some("traderepublic"),
            None,
            Some("traderepublic_csv"),
            None,
            None,
        ),
        "strike" => m(
            Some(FileWallet),
            Some("strike"),
            None,
            Some("strike_csv"),
            None,
            None,
        ),
        "bisq" => m(
            Some(FileWallet),
            Some("bisq"),
            None,
            Some("bisq_csv"),
            None,
            None,
        ),
        "21bitcoin" => m(
            Some(FileWallet),
            Some("21bitcoin"),
            None,
            Some("21bitcoin_csv"),
            None,
            None,
        ),
        "coinfinity" => m(
            Some(FileEnrichment),
            Some("coinfinity"),
            None,
            Some("coinfinity_csv"),
            None,
            None,
        ),
        "bitpanda" => m(Some(ExchangeApi), None, Some("bitpanda"), None, None, None),
        "bitvavo-api" => m(Some(ExchangeApi), None, Some("bitvavo"), None, None, None),
        "bitstamp-api" => m(Some(ExchangeApi), None, Some("bitstamp"), None, None, None),
        "bitfinex" => m(Some(ExchangeApi), None, Some("bitfinex"), None, None, None),
        "bitcoinde-api" => m(Some(ExchangeApi), None, Some("bitcoinde"), None, None, None),
        // One setup for both Coinos sources: the account API (wallet kind `coinos`), the v3
        // export and the Savings key.
        "coinos" => m(Some(Coinos), None, Some("coinos"), None, None, None),
        // A newer export for an existing coinos v3 wallet (history mode only).
        "coinosv3" => m(
            Some(FileWallet),
            Some("coinosv3"),
            None,
            Some("coinosv3_csv"),
            None,
            None,
        ),
        "bitpanda-csv" => m(
            Some(FileWallet),
            Some("bitpanda"),
            None,
            Some("bitpanda_csv"),
            None,
            None,
        ),
        "bitvavo" => m(
            Some(FileWallet),
            Some("bitvavo"),
            None,
            Some("bitvavo_csv"),
            None,
            None,
        ),
        "bitstamp" => m(
            Some(FileWallet),
            Some("bitstamp"),
            None,
            Some("bitstamp_csv"),
            None,
            None,
        ),
        "bitfinex-csv" => m(
            Some(FileWallet),
            Some("bitfinex"),
            None,
            Some("bitfinex_csv"),
            None,
            None,
        ),
        "bitcoinde" => m(
            Some(FileWallet),
            Some("bitcoinde"),
            None,
            Some("bitcoinde_csv"),
            None,
            None,
        ),
        "kraken" => m(Some(ExchangeApi), None, Some("kraken"), None, None, None),
        "coinbase" => m(Some(ExchangeApi), None, Some("coinbase"), None, None, None),
        "binance-api" => m(Some(ExchangeApi), None, Some("binance"), None, None, None),
        "binance-history" => m(
            Some(FileWallet),
            Some("binance"),
            None,
            Some("binance_history_csv"),
            None,
            None,
        ),
        "binance" => m(
            Some(FileEnrichment),
            Some("binance"),
            None,
            Some("binance_supplemental_csv"),
            None,
            None,
        ),
        "prior-tax-report" => m(Some(PriorReport), None, None, None, None, None),
        "cointracking" => m(
            Some(FileWallet),
            Some("cointracking"),
            None,
            Some("cointracking_csv"),
            None,
            None,
        ),
        "blockpit" => m(
            Some(FileWallet),
            Some("blockpit"),
            None,
            Some("blockpit_csv"),
            None,
            None,
        ),
        "generic-ledger" | "custom-import" => m(
            Some(FileWallet),
            Some("custom"),
            None,
            Some("generic_ledger"),
            None,
            None,
        ),
        "csv" => m(
            Some(FileWallet),
            Some("custom"),
            None,
            Some("csv"),
            None,
            None,
        ),
        "bip329" => m(Some(Bip329), None, None, None, None, None),
        _ => Meta::default(),
    }
}

/// Sources the picker and the import page offer only in history mode: they import a newer file
/// into an existing wallet, while new wallets of that kind come from another setup.
pub fn history_only(id: &str) -> bool {
    id == "coinosv3"
}

impl Meta {
    /// `setupKind ?? "planned"`.
    pub fn kind(&self) -> SetupKind {
        self.setup.unwrap_or(SetupKind::Planned)
    }
}

/// The three catalog IDs share a single entry. Stored imports still name their parser.
pub fn table_source(id: &str) -> bool {
    matches!(id, "generic-ledger" | "custom-import" | "csv")
}

pub fn source(id: &str) -> Option<&'static Source> {
    SOURCES.iter().find(|s| s.id == id)
}

/// `isExchangeEvidenceFormat`.
pub fn is_exchange_evidence(fmt: Option<&str>) -> bool {
    matches!(
        fmt,
        Some(
            "bullbitcoin_csv"
                | "coinfinity_csv"
                | "pocketbitcoin_csv"
                | "relai_csv"
                | "binance_supplemental_csv"
        )
    )
}

/// `refreshHintKey`: the key under `connections:coverage.refreshHints` of a file source's short
/// "how to download a newer export" hint (docs/reference/desktop.md#sources-live-sync-and-file-snapshots).
pub fn refresh_hint_key(id: &str) -> Option<&'static str> {
    Some(match id {
        "phoenix" => "phoenix",
        "coinosv3" => "coinosv3",
        "river" => "river",
        "bullbitcoin" => "bullbitcoin",
        "pocket-bitcoin" => "pocketbitcoin",
        "relai" => "relai",
        "traderepublic" => "traderepublic",
        "strike" => "strike",
        "21bitcoin" => "21bitcoin",
        "coinfinity" => "coinfinity",
        "bitpanda-csv" => "bitpanda",
        "binance" => "binance",
        "cointracking" => "cointracking",
        "blockpit" => "blockpit",
        _ => return None,
    })
}

/// An exchange both an API key and its files can read: one entry in the lists (the API source),
/// whose setup asks "connect with a key or import a file" and offers these files in this order.
const EXCHANGE_FILES: &[(&str, &[&str])] = &[
    ("bitpanda", &["bitpanda-csv"]),
    ("bitvavo-api", &["bitvavo"]),
    ("bitstamp-api", &["bitstamp"]),
    ("bitfinex", &["bitfinex-csv"]),
    ("bitcoinde-api", &["bitcoinde"]),
    ("binance-api", &["binance-history"]),
];

/// The file source whose import recognises this one's export by its columns, so no list or
/// choice offers it apart (`file_import::recognised` in the core).
pub fn recognised_by(id: &str) -> Option<&'static str> {
    (id == "binance").then_some("binance-history")
}

/// The API source and the file sources of the exchange `id` belongs to.
pub fn paired_sources(id: &str) -> Option<(&'static str, &'static [&'static str])> {
    EXCHANGE_FILES
        .iter()
        .find(|(api, files)| *api == id || files.contains(&id))
        .copied()
}

/// The entry that offers this file source, where a list shows only that one.
pub fn listed_under(id: &str) -> Option<&'static str> {
    paired_sources(recognised_by(id).unwrap_or(id))
        .map(|(api, _)| api)
        .filter(|api| *api != id)
}

/// The option the choice recommends. Binance's API lacks spot trades, its history has them.
pub fn recommended_source(api: &'static str) -> &'static str {
    match api {
        "binance-api" => "binance-history",
        _ => api,
    }
}

/// The choice's note (`connections:coverage.choice`). The daemon refuses the key in a wallet that
/// holds Bitpanda's or Binance's export, because their IDs do not match the API's.
pub fn source_mode_note(api: &str) -> &'static str {
    match api {
        "bitpanda" | "binance-api" => "noteOne",
        _ => "note",
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    fn backend_file(path: &str) -> String {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../").to_owned() + path;
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    /// Every exchange has one entry: a new API or file source of the same exchange must join it.
    #[test]
    fn an_exchange_with_a_key_and_files_is_listed_once() {
        for (api, files) in EXCHANGE_FILES {
            let kind = meta(api).exchange.expect("API source");
            for id in files.iter() {
                assert_eq!(meta(id).wallet_kind, Some(kind), "{id}");
                assert_eq!(listed_under(id), Some(*api));
            }
            assert_eq!(listed_under(api), None);
        }
        for file in SOURCES.iter().filter(|s| !s.planned && !history_only(s.id)) {
            let kind = meta(file.id).wallet_kind;
            let api = SOURCES
                .iter()
                .find(|s| kind.is_some() && meta(s.id).exchange == kind);
            if let Some(api) = api.filter(|api| meta(api.id).setup == Some(SetupKind::ExchangeApi))
            {
                assert_eq!(listed_under(file.id), Some(api.id), "{}", file.id);
            }
        }
        // The daemon takes a key into a wallet with this exchange's files, except for these two.
        let apart: Vec<_> = EXCHANGE_FILES
            .iter()
            .filter(|(api, _)| source_mode_note(api) == "noteOne")
            .map(|(api, _)| *api)
            .collect();
        assert_eq!(apart, ["bitpanda", "binance-api"]);
    }

    /// The wallet kinds the daemon accepts (`crates/wallets/src/connections_catalog.json`).
    fn wallet_kinds() -> BTreeSet<String> {
        let rows: serde_json::Value =
            serde_json::from_str(&backend_file("wallets/src/connections_catalog.json")).unwrap();
        rows.as_array()
            .unwrap()
            .iter()
            .map(|row| row["kind"].as_str().unwrap().to_owned())
            .collect()
    }

    /// The import formats the daemon accepts (`crates/wallets/src/connections.rs`
    /// `SOURCE_FORMATS`).
    fn source_formats() -> BTreeSet<String> {
        let text = backend_file("wallets/src/connections.rs");
        let body = text
            .split_once("pub const SOURCE_FORMATS: &[&str] = &[")
            .expect("SOURCE_FORMATS")
            .1
            .split_once("];")
            .unwrap()
            .0;
        body.split('"')
            .skip(1)
            .step_by(2)
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn ready_sources_reference_known_wallet_kinds_and_formats() {
        let (kinds, formats) = (wallet_kinds(), source_formats());
        assert!(
            kinds.len() > 10 && formats.len() > 10,
            "{kinds:?} {formats:?}"
        );
        let mut checked = 0;
        for s in SOURCES.iter().filter(|s| !s.planned) {
            let m = meta(s.id);
            if let Some(kind) = m.wallet_kind {
                assert!(
                    kinds.contains(kind),
                    "{} references unknown wallet kind {kind}",
                    s.id
                );
            }
            if let Some(format) = m.source_format {
                assert!(
                    formats.contains(format),
                    "{} references unknown source format {format}",
                    s.id
                );
            }
            // Backend-only, label-import, evidence-archive, BTCPay and exchange API sources
            // name no wallet kind; the daemon owns their target. Forwards take their target's.
            use SetupKind::*;
            if !matches!(
                m.setup,
                None | Some(BackendSettings | Bip329 | Btcpay | Coinos | PriorReport | ExchangeApi)
            ) {
                assert!(m.wallet_kind.is_some(), "{} has no wallet kind", s.id);
                checked += 1;
            }
            if let Some(to) = m.forward_to {
                assert!(
                    source(to).is_some_and(|t| !t.planned),
                    "{} forwards to {to}",
                    s.id
                );
            }
        }
        assert!(checked > 10, "only {checked} wallet sources checked");
    }

    #[test]
    fn exchange_api_sources_are_the_daemons_exchanges() {
        let exchanges: BTreeSet<&str> = SOURCES
            .iter()
            .map(|s| meta(s.id))
            .filter(|m| m.setup == Some(SetupKind::ExchangeApi))
            .filter_map(|m| m.exchange)
            .collect();
        // Coinos keeps its exchange kind for the wallet page's sync card but is set up through
        // its own flow (SetupKind::Coinos).
        let kinds: BTreeSet<&str> = crate::wallets::add::exchange::model::KINDS
            .into_iter()
            .filter(|kind| *kind != "coinos")
            .collect();
        assert_eq!(exchanges, kinds);
        assert_eq!(meta("coinos").setup, Some(SetupKind::Coinos));
    }

    #[test]
    fn every_ready_catalog_source_has_a_setup_or_forward() {
        for s in SOURCES {
            let m = meta(s.id);
            if !s.planned {
                assert!(
                    m.setup.is_some() || m.forward_to.is_some(),
                    "{} has no setup",
                    s.id
                );
            }
        }
    }
}
