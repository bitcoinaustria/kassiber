//! Pieces every Wallets screen draws: `ConnectionStatusPill`, `ConnectionAssetBadge`, and the
//! headless pump helper.

use rune::{Color, Cx, El, el, row};

use super::conn::{Conn, status_dot, status_style};
use crate::app::App;
use crate::i18n::t;
use crate::logos::{self, RailLogo};
use crate::theme::Tk;

pub(super) fn network_name(chain: Option<&str>, network: Option<&str>) -> String {
    let chain = match chain {
        Some("bitcoin") => "Bitcoin",
        Some("liquid") => "Liquid",
        other => other.unwrap_or_default(),
    };
    let network = match network {
        Some("bitcoin" | "main" | "mainnet") if chain == "Bitcoin" => "Mainnet",
        Some("mainnet" | "liquid" | "liquidv1") if chain == "Liquid" => "Mainnet",
        Some("testnet") => "Testnet",
        Some("testnet4") => "Testnet4",
        Some("regtest") => "Regtest",
        Some("signet") => "Signet",
        other => other.unwrap_or_default(),
    };
    [chain, network]
        .into_iter()
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// A connection's status as a label in its ink (`ConnectionStatusPill`); `synced` renders
/// nothing when `hide_when_synced`.
pub fn status_pill(tk: &Tk, status: &str, hide_when_synced: bool) -> Option<El> {
    if hide_when_synced && status == "synced" {
        return None;
    }
    let (_, ink, _) = status_style(tk, status);
    let ink = if status == "synced" { tk.muted_fg } else { ink };
    let label = t(&format!("chrome:connectionStatus.{status}"));
    Some(crate::ui::tag(tk, ink, None, label))
}

/// Use the daemon's settlement classification. Wallet snapshots and older plans
/// may carry only a payment method ID. A plugin name is never a rail hint.
pub fn btcpay_rail(method_id: &str, settlement: &str) -> Option<RailLogo> {
    match settlement {
        "btc_onchain" => Some(RailLogo::Onchain),
        "liquid_onchain" => Some(RailLogo::Liquid),
        "lightning" | "lnurl" => Some(RailLogo::Lightning),
        "bark" => Some(RailLogo::Bark),
        // Ark Labs registers ARKADE. This identifies the logo only. Invoice
        // records from this plugin do not imply a wallet or Bark history.
        "" | "plugin" if method_id.trim().eq_ignore_ascii_case("ARKADE") => Some(RailLogo::Arkade),
        "" => match method_id
            .trim()
            .to_ascii_uppercase()
            .replace('_', "-")
            .as_str()
        {
            "BTC" | "BTC-CHAIN" | "BTC-ONCHAIN" | "BTC-BTCLIKE" => Some(RailLogo::Onchain),
            "LBTC" | "LBTC-CHAIN" | "LBTC-ONCHAIN" | "LBTC-BTCLIKE" => Some(RailLogo::Liquid),
            "BTC-LN"
            | "BTC-LNURL"
            | "BTC-LNURLPAY"
            | "BTC-LIGHTNINGNETWORK"
            | "BTC-LIGHTNINGLIKE" => Some(RailLogo::Lightning),
            "BTC-ARK" | "BARK" | "BARK-CHAIN" => Some(RailLogo::Bark),
            _ => None,
        },
        _ => None,
    }
}

/// A converted wallet can retain a user label mentioning its former rail.
/// A wallet merely linked to a store keeps its own provider artwork.
pub fn btcpay_wallet_method<'a>(
    kind: &str,
    source: Option<&str>,
    mode: Option<&str>,
    method: Option<&'a str>,
) -> Option<&'a str> {
    if kind == "btcpay" || source == Some("btcpay") || mode == Some("btcpay") {
        method.filter(|id| !id.is_empty())
    } else {
        None
    }
}

fn store_rail(c: &Conn, member: Option<&super::groups::Member>) -> Option<RailLogo> {
    if let Some(id) = btcpay_wallet_method(
        &c.kind,
        c.sync_source.as_deref(),
        c.sync_mode.as_deref(),
        c.payment_method_id.as_deref(),
    ) {
        return btcpay_rail(id, "");
    }
    member
        .filter(|m| matches!(m.role.as_str(), "payment_ledger" | "wallet_source"))
        .and_then(|m| super::groups::shared_rail(&m.methods))
}

/// Wallet pickers and overview cards have a wallet ID but no store group.
pub fn wallet_plugin(app: &App, id: &str) -> Option<RailLogo> {
    app.snapshot()
        .and_then(|s| s.extras.conns.get(id))
        .and_then(|c| c.method_rail)
        .filter(|logo| matches!(logo, RailLogo::Bark | RailLogo::Arkade))
}

/// The same for a list that knows a wallet by its name, which is unique in a book.
pub fn wallet_plugin_named(app: &App, label: &str) -> Option<RailLogo> {
    app.snapshot()?
        .extras
        .conns
        .values()
        .find(|c| c.label == label)?
        .method_rail
        .filter(|logo| matches!(logo, RailLogo::Bark | RailLogo::Arkade))
}

/// The logo of the exchange or platform a wallet kind names. None for a kind of wallet.
pub fn exchange_logo(tk: &Tk, kind: &str) -> Option<crate::logos::Logo> {
    use crate::wallets::add::meta::meta;
    if !crate::txdetail::graph::is_exchange(Some(kind)) {
        return None;
    }
    let source = crate::overview::catalog::SOURCES.iter().find(|s| {
        let m = meta(s.id);
        !s.planned && (m.wallet_kind == Some(kind) || m.exchange == Some(kind))
    })?;
    crate::wallets::add::picker::logo_file(tk, source)
}

pub fn plugin_label(logo: RailLogo) -> Option<String> {
    match logo {
        RailLogo::Bark => Some(t("connections:groups.method.bark")),
        RailLogo::Arkade => Some(t("connections:groups.method.arkade")),
        _ => None,
    }
}

/// The provider a wallet comes from, for its logo: BTCPay for a store's wallets, else the
/// exchange, app or platform its kind or file format names. None for a plain wallet (a
/// descriptor, addresses, a generic file or ledger, a node), which shows its asset instead.
pub fn provider(c: &Conn) -> Option<&'static crate::overview::add_connection::Source> {
    use crate::overview::catalog::SOURCES;
    use crate::wallets::add::meta::{meta, source};
    // A store's wallets, older wallets stored as kind `btcpay-csv`/`btcpay-json` (projected as
    // `btcpay`), and file wallets of JSON exports, which have no catalog source of their own. A
    // descriptor or address wallet whose last import was a BTCPay export keeps its coin.
    let file_wallet = matches!(c.kind.as_str(), "custom" | "csv");
    if c.sync_source.as_deref() == Some("btcpay")
        || c.sync_mode.as_deref() == Some("btcpay")
        || c.kind == "btcpay"
        || (file_wallet && c.source_format.as_deref() == Some("btcpay_json"))
    {
        return source("btcpay");
    }
    // Kinds many sources share, or a node's (drawn on its brand tile below).
    const PLAIN: &[&str] = &[
        "",
        "custom",
        "csv",
        "descriptor",
        "address",
        "xpub",
        "silent-payment",
        "core-ln",
        "coreln",
        "lnd",
        "nwc",
    ];
    let kind = c.kind.as_str();
    if !PLAIN.contains(&kind) {
        let named = SOURCES.iter().find(|s| {
            let m = meta(s.id);
            !s.planned && (m.wallet_kind == Some(kind) || m.exchange == Some(kind))
        });
        if named.is_some() {
            return named;
        }
    }
    super::sources::file_source(c).filter(|s| {
        !matches!(
            s.id,
            "csv" | "generic-ledger" | "custom-import" | "descriptor"
        )
    })
}

/// `ConnectionAssetBadge`: the rail logo on its own in a `size-8` slot (`md` = `size-9`), with
/// no frame (the owner removed the web's bordered muted tile), Core Lightning on its dark brand
/// tile, with an optional status dot. A wallet from a known
/// provider shows that provider's logo instead, with its rail as a small mark in the corner
/// when it is Lightning or Liquid. Hidden from AT.
pub fn asset_badge(
    app: &App,
    cx: &Cx<App>,
    tk: &Tk,
    c: &Conn,
    status: Option<&str>,
    md: bool,
) -> El {
    asset_badge_at(app, cx.env().scale, tk, c, status, md, None)
}

pub fn asset_badge_at(
    app: &App,
    scale: f32,
    tk: &Tk,
    c: &Conn,
    status: Option<&str>,
    md: bool,
    member: Option<&super::groups::Member>,
) -> El {
    let h = |s: &str| rune::color::hex(s).expect("hex");
    let rail = store_rail(c, member);
    let asset = c.asset_label();
    let core_ln = c.kind == "core-ln";
    let lnd = c.kind == "lnd";
    let lightning = core_ln || lnd || c.kind == "nwc" || c.kind == "phoenix";
    let liquid = asset == "LBTC";
    let (art, slot) = if md {
        logos::role::ASSET_BADGE_MD
    } else {
        logos::role::ASSET_BADGE_SM
    };
    let (art, side) = (tk.r(art), tk.r(slot));
    if rail.is_none()
        && let Some(mark) = super::marks::badge(app, tk, c, side)
    {
        return mark;
    }
    // Only Core Lightning's light artwork needs its brand's dark tile behind it.
    let fill: Option<Color> = core_ln.then(|| h("#09090b"));
    // Keep every asset's artwork the same size as the bitcoin coin.
    let logo = if let Some(rail) = rail {
        rail.logo(tk.dark)
    } else if core_ln {
        logos::Logo::svg(logos::CORE_LIGHTNING)
    } else if lnd {
        logos::Logo::svg(logos::LIGHTNING_LABS_SVG)
    } else if lightning {
        RailLogo::Lightning.logo(tk.dark)
    } else if liquid {
        RailLogo::Liquid.logo(tk.dark)
    } else {
        RailLogo::Onchain.logo(tk.dark)
    };
    let brand = if core_ln || lnd || rail.is_some() {
        None
    } else {
        provider(c)
    };
    let (img, fill) = match brand {
        Some(src) => (
            crate::wallets::add::picker::art_at(app, scale, tk, src, art, side - 2.0, tk.r(1.0)),
            match src.frame {
                crate::overview::add_connection::Frame::Fill(c) => Some(h(c)),
                crate::overview::add_connection::Frame::Default => fill,
            },
        ),
        None => (logos::fitted_at(app, scale, logo, art, side - 2.0), fill),
    };
    // A provider tile marks its rail in the corner where the rail is not plain bitcoin.
    let rail_mark = brand.and(match asset {
        "LN-BTC" => Some(logos::LIGHTNING),
        "LBTC" => Some(logos::LIQUID),
        _ => None,
    });
    // No frame of its own: the logo stands alone; a brand tile (Lightning kinds, a provider's
    // own colour) keeps its fill so a light logo stays legible.
    let mut b = row()
        .size(side, side)
        .center()
        .radius(tk.r(0.375))
        .a11y_hidden()
        .child(img);
    if let Some(fill) = fill {
        b = b.fill(fill);
    }
    if let Some(mark) = rail_mark {
        // Bottom right, or top right when the status dot takes the bottom.
        let d = tk.r(if md { 1.0 } else { 0.875 });
        let ring = d + 3.0;
        let x = side - ring + tk.r(0.25);
        let y = if status.is_some() {
            -tk.r(0.25)
        } else {
            side - ring + tk.r(0.25)
        };
        b = b.child(
            row()
                .absolute(x, y)
                .size(ring, ring)
                .center()
                .radius(ring / 2.0)
                .fill(tk.card)
                .child(logos::fitted_at(app, scale, logos::Logo::svg(mark), d, d)),
        );
    }
    if let Some(st) = status {
        // `absolute -right-0.5 -bottom-0.5 size-2.5 rounded-full ring-2 ring-card`.
        let d = tk.r(0.625);
        b = b.child(
            el().absolute(side - d + tk.r(0.125), side - d + tk.r(0.125))
                .size(d + 4.0, d + 4.0)
                .radius((d + 4.0) / 2.0)
                .fill(tk.card)
                .child(
                    el().absolute(2.0, 2.0)
                        .size(d, d)
                        .radius(d / 2.0)
                        .fill(status_dot(tk, st)),
                ),
        );
    }
    b
}

/// Headless scenes: pump daemon replies until `done` (or 20 s).
pub fn pump_until(app: &mut App, done: impl Fn(&App) -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !done(app) && std::time::Instant::now() < deadline {
        app.pump();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Headless scenes: pump until no request is in flight (or 20 s).
pub fn settle(app: &mut App) {
    pump_until(app, |a| a.pending.is_empty());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wallets::groups::{Member, Method};

    #[test]
    fn btcpay_logos_use_settlement_or_the_legacy_method_id() {
        use RailLogo::*;
        for (id, settlement, rail) in [
            ("BTC-CHAIN", "btc_onchain", Onchain),
            ("BTC", "btc_onchain", Onchain),
            ("LBTC-CHAIN", "liquid_onchain", Liquid),
            ("BTC-LN", "lightning", Lightning),
            ("btc_LightningNetwork", "lightning", Lightning),
            ("BTC-LNURL", "lnurl", Lightning),
            ("BTC-ARK", "bark", Bark),
            ("BARK", "bark", Bark),
            ("BARK-CHAIN", "bark", Bark),
        ] {
            assert_eq!(btcpay_rail("", settlement), Some(rail));
            assert_eq!(btcpay_rail(id, ""), Some(rail));
        }
        assert_eq!(btcpay_rail("BTC-LN", "plugin"), None);
        assert_eq!(btcpay_rail("ARKADE", "plugin"), Some(Arkade));
        assert_eq!(btcpay_rail(" arkade ", ""), Some(Arkade));
        assert_eq!(btcpay_rail("ARKADE-PLUGIN", "plugin"), None);
        assert_eq!(btcpay_rail("ARKADE", "non_bitcoin"), None);
        assert_eq!(btcpay_rail("BTC-LIGHTNING-PLUGIN", ""), None);
        assert_eq!(btcpay_rail("LTC-CHAIN", "non_bitcoin"), None);
    }

    #[test]
    fn wallet_logo_follows_the_plugin_across_overview_and_export() {
        let mut app = crate::app::tests::quiet_app();
        app.overview = crate::app::Load::Ready(crate::model::Snapshot::parse(&serde_json::json!({
            "connections": [
                {"id":"converted","kind":"custom","syncSource":"btcpay","paymentMethodId":"BTC-ARK","label":"Shop Lightning"},
                {"id":"older","kind":"custom","syncMode":"btcpay","paymentMethodId":"BARK"},
                {"id":"labs","kind":"btcpay","paymentMethodId":"ARKADE"},
                {"id":"named","kind":"descriptor","label":"Bark (Ark)"},
                {"id":"other","kind":"custom","syncSource":"btcpay","paymentMethodId":"BTC-ARKADE"}
            ]
        })).unwrap());
        assert_eq!(wallet_plugin(&app, "converted"), Some(RailLogo::Bark));
        assert_eq!(wallet_plugin(&app, "older"), Some(RailLogo::Bark));
        assert_eq!(wallet_plugin(&app, "labs"), Some(RailLogo::Arkade));
        assert_eq!(wallet_plugin(&app, "named"), None);
        assert_eq!(wallet_plugin(&app, "other"), None);
    }

    #[test]
    fn btcpay_store_brand_and_mapped_nodes_keep_their_own_logos() {
        let store = Conn {
            kind: "btcpay".into(),
            ..Default::default()
        };
        assert_eq!(store_rail(&store, None), None);
        assert_eq!(provider(&store).unwrap().id, "btcpay");
        let converted = Conn {
            kind: "custom".into(),
            sync_source: Some("btcpay".into()),
            payment_method_id: Some("BTC-ARK".into()),
            label: "Shop Lightning".into(),
            ..Default::default()
        };
        assert_eq!(store_rail(&converted, None), Some(RailLogo::Bark));
        let mut member = Member {
            wallet_id: "ln".into(),
            role: "mapped".into(),
            methods: vec![
                Method {
                    id: "BTC-LN".into(),
                    settlement: "lightning".into(),
                },
                Method {
                    id: "BTC-LNURL".into(),
                    settlement: "lnurl".into(),
                },
            ],
            store_count: 1,
        };
        let node = Conn {
            kind: "lnd".into(),
            ..Default::default()
        };
        assert_eq!(store_rail(&node, Some(&member)), None);
        member.role = "payment_ledger".into();
        assert_eq!(
            store_rail(&Conn::default(), Some(&member)),
            Some(RailLogo::Lightning)
        );
        member.methods.push(Method {
            id: "BTC-CHAIN".into(),
            settlement: "btc_onchain".into(),
        });
        assert_eq!(store_rail(&Conn::default(), Some(&member)), None);
    }
}
