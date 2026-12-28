//! The check the Add connection dialog runs before a new source's one import
//! (docs/reference/imports.md#choosing-the-assets-before-the-first-import): an import or exchange
//! preview says which crypto assets the source holds, and the source is created keeping every one
//! Kassiber can read. The daemon reads the source and hands out a token bound to what it read;
//! the create and import refuse a source that changed since. This module only draws the reason
//! when the other assets cannot be kept.

use rune::{El, col};
use serde_json::Value;

use crate::i18n::{t, tc, tr};
use crate::theme::Tk;
use crate::wallets::add::btcpay::form::xs;
use crate::wallets::assets::model::{TickerSummary, ticker_summary};

/// Crypto assets other than Bitcoin in a preview, by ticker.
fn other_assets(preview: &Value) -> TickerSummary {
    let map = preview["other_assets"]
        .as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(k, n)| n.as_u64().filter(|n| *n > 0).map(|n| (k.clone(), n)))
                .collect()
        })
        .unwrap_or_default();
    ticker_summary(&map)
}

/// Other crypto assets the `crypto` scope cannot read from the source, and the daemon's reason:
/// there is nothing to choose, but the user is told why they stay out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CannotKeep {
    pub other: TickerSummary,
    pub reason: String,
}

impl CannotKeep {
    pub fn of(preview: &Value) -> Option<CannotKeep> {
        let reason = preview["crypto_error"].as_str()?.to_owned();
        let other = other_assets(preview);
        (other.rows > 0).then_some(CannotKeep { other, reason })
    }
}

/// File formats whose provider wallet may hold other crypto assets (Bitfinex and Bitcoin.de
/// read only Bitcoin; the exchange-evidence formats import into the book's provider wallet).
pub const FILE_FORMATS: [&str; 9] = [
    "traderepublic_csv",
    "binance_history_csv",
    "ledgerlive_csv",
    "bitpanda_csv",
    "kraken_csv",
    "bitvavo_csv",
    "bitstamp_csv",
    "cointracking_csv",
    "blockpit_csv",
];

/// Whether a new exchange API connection is asked (every exchange but those read only Bitcoin).
pub fn exchange_asks(exchange: &str) -> bool {
    matches!(
        exchange,
        "kraken" | "coinbase" | "bitpanda" | "bitvavo" | "bitstamp"
    )
}

/// What a preview was run for: the file the dialog chose, or the pasted key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    File { format: String, path: String },
    Exchange(crate::wallets::add::exchange::model::Credentials),
}

impl Source {
    /// An exchange account's history rather than an export file.
    pub fn is_history(&self) -> bool {
        matches!(self, Source::Exchange(_))
    }
}

/// A preview's answer for the dialog's current source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub source: Source,
    /// The source holds other crypto assets that can be kept.
    pub keeps_other: bool,
    /// The preview's `preview_token`: the create and import refuse a changed source with it.
    pub token: Option<String>,
    /// Other assets the source holds that cannot be kept, and why.
    pub cannot_keep: Option<CannotKeep>,
}

impl Ask {
    /// The answer for `source` from a preview's data.
    pub fn of(source: Source, preview: &Value) -> Ask {
        Ask {
            source,
            keeps_other: preview["choice"].as_bool() == Some(true)
                && other_assets(preview).rows > 0,
            token: preview["preview_token"].as_str().map(str::to_owned),
            cannot_keep: CannotKeep::of(preview),
        }
    }

    /// The `asset_scope` the new source is created with: everything it holds, or the default.
    pub fn scope(&self) -> Option<&'static str> {
        self.keeps_other.then_some("crypto")
    }
}

/// Other assets a source holds that only Bitcoin is imported without, and the daemon's reason.
pub fn cannot_keep_view(tk: &Tk, c: &CannotKeep) -> El {
    let tickers = crate::wallets::assets::ticker_text(&c.other.tickers);
    col()
        .key("asset-choice-cannot-keep")
        .w_full()
        .padding(tk.r(0.75))
        .gap(tk.r(0.25))
        .radius(tk.r(0.375))
        .border(1.0, tk.border.alpha(tk.border.a * 0.6))
        .border_layout()
        .role("status")
        .child(xs(
            tk,
            tc(
                "connections:reimport.choice.found",
                c.other.rows as usize,
                &[
                    ("tickers", &tickers),
                    ("rows", &crate::format::count(c.other.rows as usize)),
                ],
            ),
            tk.fg,
        ))
        .child(xs(
            tk,
            tr(
                "connections:reimport.choice.cryptoRefused",
                &[("reason", &c.reason)],
            ),
            tk.muted_fg,
        ))
}

/// "Checking which assets …" while the preview runs.
pub fn checking_view(tk: &Tk, history: bool) -> El {
    xs(
        tk,
        t(if history {
            "connections:reimport.choice.checkingHistory"
        } else {
            "connections:reimport.choice.checking"
        }),
        tk.muted_fg,
    )
    .role("status")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bitcoin_only_apis_go_directly_to_setup() {
        for name in ["binance", "bitfinex", "bitcoinde", "coinos"] {
            assert!(!exchange_asks(name), "{name}");
        }
        for name in ["kraken", "coinbase", "bitpanda", "bitvavo", "bitstamp"] {
            assert!(exchange_asks(name), "{name}");
        }
    }

    #[test]
    fn other_crypto_is_kept_whenever_it_can_be_read() {
        let scope = |p: Value| {
            let source = Source::Exchange(Default::default());
            Ask::of(source, &p).scope()
        };
        for bitcoin_only in [true, false] {
            let p =
                json!({"choice": true, "bitcoin_only": bitcoin_only, "other_assets": {"ETH": 30}});
            assert_eq!(scope(p), Some("crypto"));
        }
        // A Bitcoin-only history, or a source that reads only Bitcoin.
        assert_eq!(scope(json!({"choice": true, "other_assets": {}})), None);
        assert_eq!(
            scope(json!({"choice": false, "other_assets": {"ETH": 1}})),
            None
        );
    }

    #[test]
    fn an_unkeepable_asset_is_explained_and_the_token_is_kept() {
        let source = Source::File {
            format: "cointracking_csv".into(),
            path: "/h.csv".into(),
        };
        let p = json!({"choice": false, "other_assets": {"SOL": 2}, "crypto_error": "csv row 1 has a fiat fee", "preview_token": "abc"});
        let ask = Ask::of(source, &p);
        assert_eq!(ask.scope(), None);
        assert_eq!(ask.token.as_deref(), Some("abc"));
        let c = ask.cannot_keep.unwrap();
        assert_eq!(
            (c.other.rows, c.reason.as_str()),
            (2, "csv row 1 has a fiat fee")
        );
        assert_eq!(
            tr(
                "connections:reimport.choice.cryptoRefused",
                &[("reason", &c.reason)]
            ),
            "These assets cannot be tracked from this export, so only Bitcoin is imported: csv row 1 has a fiat fee"
        );
        assert!(
            !Source::File {
                format: String::new(),
                path: String::new()
            }
            .is_history()
        );
        assert!(
            Source::Exchange(crate::wallets::add::exchange::model::Credentials::default())
                .is_history()
        );
    }
}
