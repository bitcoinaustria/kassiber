//! importAssets.ts: what an exchange sync or provider import left out by asset, and the wallet
//! setting that decides it (docs/plan/24-crypto-assets.md). A wallet's `asset_scope` is
//! `bitcoin` (the default) or `crypto`; importers report the crypto tickers the `bitcoin` scope
//! skipped, the non-crypto holdings (stocks, ETFs, metals) no scope imports, and the other coins
//! of an exchange Kassiber reads only Bitcoin from (Bitfinex, Bitcoin.de).

use std::collections::BTreeMap;

use serde_json::Value;

/// `AssetScope`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    Bitcoin,
    Crypto,
}

impl Scope {
    /// `isAssetScope`.
    pub fn parse(v: &Value) -> Option<Scope> {
        match v.as_str()? {
            "bitcoin" => Some(Scope::Bitcoin),
            "crypto" => Some(Scope::Crypto),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Bitcoin => "bitcoin",
            Scope::Crypto => "crypto",
        }
    }
}

/// `ImportAssets`: the `assets` block of an import or sync result.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportAssets {
    pub scope: Scope,
    /// Crypto rows the `bitcoin` scope skipped, by ticker.
    pub skipped: BTreeMap<String, u64>,
    /// Non-crypto rows no scope imports, by ticker.
    pub excluded: BTreeMap<String, u64>,
    /// Crypto rows of an exchange Kassiber reads only Bitcoin from, by ticker: no scope imports
    /// them, so no scope is offered.
    pub unread: BTreeMap<String, u64>,
    /// BTC deposits and withdrawals an exchange left out because they moved on another network,
    /// where BTC is a token (Binance's token rails): no scope imports them.
    pub other_network: u64,
}

/// Positive whole row counts by ticker; anything else is dropped.
fn counts(v: Option<&Value>) -> BTreeMap<String, u64> {
    v.and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, n)| n.as_u64().filter(|n| *n > 0).map(|n| (k.clone(), n)))
                .collect()
        })
        .unwrap_or_default()
}

/// `readImportAssets`: the `assets` block, or `None` when absent or without a known scope.
pub fn read(v: Option<&Value>) -> Option<ImportAssets> {
    let v = v.filter(|v| v.is_object())?;
    Some(ImportAssets {
        scope: Scope::parse(&v["scope"])?,
        skipped: counts(v.get("skipped")),
        excluded: counts(v.get("excluded")),
        unread: counts(v.get("unread")),
        other_network: v.get("other_network").and_then(Value::as_u64).unwrap_or(0),
    })
}

/// `TickerSummary`: tickers by row count, most rows first, then by name; and the row total.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TickerSummary {
    pub tickers: Vec<String>,
    pub rows: u64,
}

/// `tickerSummary`.
pub fn ticker_summary(map: &BTreeMap<String, u64>) -> TickerSummary {
    let mut entries: Vec<(&String, &u64)> = map.iter().filter(|(_, n)| **n > 0).collect();
    entries.sort_by(|(a, l), (b, r)| r.cmp(l).then_with(|| a.cmp(b)));
    TickerSummary {
        tickers: entries.iter().map(|(t, _)| (*t).clone()).collect(),
        rows: entries.iter().map(|(_, n)| **n).sum(),
    }
}

/// `shownTickers`: the tickers to name (at most five) and how many stay unnamed.
pub fn shown_tickers(tickers: &[String]) -> (&[String], usize) {
    let limit = 5.min(tickers.len());
    (&tickers[..limit], tickers.len() - limit)
}

/// `AssetScopeRerun`: what follows turning other crypto assets on. `Sync` syncs the exchange
/// again; `Import` imports the same file again (its path was kept for this import); `PickFile`
/// asks the user to choose the file again. Kassiber never re-reads a file on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rerun {
    Sync,
    Import,
    PickFile,
}

impl Rerun {
    /// The `assets.confirm.trackBody.*` / `trackButton.*` key suffix.
    pub fn key(self) -> &'static str {
        match self {
            Rerun::Sync => "sync",
            Rerun::Import => "import",
            Rerun::PickFile => "pick_file",
        }
    }
}

/// What the notice shows for a wallet's scope and its last import (`AssetScopeNotice`'s early
/// return and its sections).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub skipped: TickerSummary,
    pub excluded: TickerSummary,
    pub unread: TickerSummary,
    /// BTC rows left out for moving on another network.
    pub other_network: u64,
    /// The `bitcoin` scope skipped crypto rows: offer to track them.
    pub offer_tracking: bool,
    pub pairs: u64,
}

impl Shown {
    pub fn of(scope: Scope, assets: Option<&ImportAssets>, swap_pairs: Option<u64>) -> Shown {
        let sum = |f: fn(&ImportAssets) -> &BTreeMap<String, u64>| {
            assets.map(|a| ticker_summary(f(a))).unwrap_or_default()
        };
        let skipped = sum(|a| &a.skipped);
        Shown {
            offer_tracking: scope == Scope::Bitcoin && skipped.rows > 0,
            skipped,
            excluded: sum(|a| &a.excluded),
            unread: sum(|a| &a.unread),
            other_network: assets.map_or(0, |a| a.other_network),
            pairs: swap_pairs.unwrap_or(0),
        }
    }

    /// Nothing to say: no offer, a `bitcoin` scope, nothing excluded or unread, no swaps.
    pub fn is_empty(&self, scope: Scope) -> bool {
        !self.offer_tracking
            && scope != Scope::Crypto
            && self.excluded.rows == 0
            && self.unread.rows == 0
            && self.other_network == 0
            && self.pairs == 0
    }
}

/// `ImportReplay`: the arguments of the file import the user just ran, kept so that turning
/// other crypto assets on can import the same file again. Only a path the user chose for this
/// import is kept; without one the user picks the file again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replay {
    pub wallet: String,
    pub source_format: String,
    pub source_file: String,
}

impl Replay {
    /// The `ui.wallets.import_file` arguments.
    pub fn args(&self) -> Value {
        serde_json::json!({
            "wallet": self.wallet,
            "source_format": self.source_format,
            "source_file": self.source_file,
        })
    }

    /// A replay with a path to read, if any.
    pub fn usable(r: Option<&Replay>) -> Option<&Replay> {
        r.filter(|r| !r.source_file.trim().is_empty())
    }
}

/// App::send binds the identified source to the open book.
pub fn update_args(wallet: &str, scope: Scope) -> Value {
    serde_json::json!({"wallet":wallet,"expected_wallet_id":wallet,"asset_scope":scope.as_str()})
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_scope_change_identifies_the_selected_wallet() {
        assert_eq!(
            update_args("w1", Scope::Crypto),
            json!({"wallet":"w1","expected_wallet_id":"w1","asset_scope":"crypto"})
        );
    }
}
