//! Pieces every Wallets screen draws: `ConnectionStatusPill`, `ConnectionAssetBadge`, and the
//! headless pump helper.

use rune::{Color, Cx, El, Shadow, el, row};

use super::conn::{Conn, status_dot, status_style};
use crate::app::App;
use crate::i18n::t;
use crate::logos;
use crate::theme::Tk;

/// A connection's status as a label in its ink (`ConnectionStatusPill`); `synced` renders
/// nothing when `hide_when_synced`.
pub fn status_pill(tk: &Tk, status: &str, hide_when_synced: bool) -> Option<El> {
    if hide_when_synced && status == "synced" {
        return None;
    }
    let (_, ink, _) = status_style(tk, status);
    let label = t(&format!("chrome:connectionStatus.{status}"));
    Some(crate::ui::tag(tk, ink, None, label))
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

/// `ConnectionAssetBadge`: the rail logo in a bordered muted tile (`size-8`, `md` = `size-9`),
/// Lightning kinds on their brand tint, with an optional status dot. A wallet from a known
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
    let h = |s: &str| rune::color::hex(s).expect("hex");
    let asset = c.asset_label();
    let core_ln = c.kind == "core-ln";
    let lnd = c.kind == "lnd";
    let lightning = core_ln || lnd || c.kind == "nwc" || c.kind == "phoenix";
    let liquid = asset == "LBTC";
    let side = tk.r(if md { 2.25 } else { 2.0 });
    let (fill, border) = if core_ln {
        (
            h("#09090b"),
            if tk.dark {
                h("#3f3f46")
            } else {
                h("#09090b").alpha(0.8)
            },
        )
    } else if lnd {
        if tk.dark {
            (h("#6f4cff").alpha(0.2), h("#8b72ff").alpha(0.4))
        } else {
            (h("#6f4cff").alpha(0.1), h("#6f4cff").alpha(0.3))
        }
    } else if lightning {
        if tk.dark {
            (h("#792EE5").alpha(0.2), h("#9f6af0").alpha(0.35))
        } else {
            (h("#792EE5").alpha(0.1), h("#792EE5").alpha(0.25))
        }
    } else if tk.dark {
        (tk.muted.alpha(0.55), tk.border.alpha(tk.border.a * 0.8))
    } else {
        (tk.muted.alpha(0.6), tk.border.alpha(tk.border.a * 0.7))
    };
    // The web pads and zooms each asset differently (`p-0.5 scale-115`, `p-0 scale-115`,
    // core-ln `scale-150`), so its Liquid disc and Lightning hexagon outgrow the bitcoin coin;
    // every asset's artwork is the bitcoin coin's size here.
    let bytes = if core_ln {
        logos::CORE_LIGHTNING
    } else if lnd {
        logos::LIGHTNING_LABS_SVG
    } else if lightning {
        logos::LIGHTNING
    } else if liquid {
        logos::LIQUID
    } else {
        logos::BITCOIN
    };
    let art = tk.r(if md {
        logos::role::ASSET_BADGE_MD
    } else {
        logos::role::ASSET_BADGE_SM
    });
    let brand = if core_ln || lnd { None } else { provider(c) };
    let (img, fill) = match brand {
        Some(src) => (
            crate::wallets::add::picker::art(app, cx, tk, src, art, side - 2.0, tk.r(1.0)),
            match src.frame {
                crate::overview::add_connection::Frame::Fill(c) => h(c),
                crate::overview::add_connection::Frame::Default => fill,
            },
        ),
        None => (
            logos::fitted(app, cx, logos::Logo::svg(bytes), art, side - 2.0),
            fill,
        ),
    };
    // A provider tile marks its rail in the corner where the rail is not plain bitcoin.
    let rail_mark = brand.and(match asset {
        "LN-BTC" => Some(logos::LIGHTNING),
        "LBTC" => Some(logos::LIQUID),
        _ => None,
    });
    let mut b = row()
        .size(side, side)
        .center()
        .radius(tk.r(0.375))
        .fill(fill)
        .border(1.0, border)
        .border_layout()
        .box_shadow(Shadow {
            y: 1.0,
            blur: 2.0,
            color: if tk.dark {
                Color::BLACK.alpha(0.2)
            } else {
                h("#09090b").alpha(0.05)
            },
            ..Shadow::default()
        })
        .a11y_hidden()
        .child(img);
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
                .child(logos::fitted(app, cx, logos::Logo::svg(mark), d, d)),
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

    fn conn(kind: &str, sync_source: Option<&str>, source_format: Option<&str>) -> Conn {
        Conn {
            kind: kind.into(),
            sync_source: sync_source.map(Into::into),
            source_format: source_format.map(Into::into),
            ..Conn::default()
        }
    }

    fn id(c: &Conn) -> Option<&'static str> {
        provider(c).map(|s| s.id)
    }

    #[test]
    fn a_wallet_shows_the_provider_it_comes_from() {
        // Exchange API wallets, file wallets of a platform, and a BTCPay store's wallets.
        for (c, want) in [
            (conn("kraken", None, None), "kraken"),
            (conn("bitpanda", None, None), "bitpanda"),
            (conn("bitvavo", None, None), "bitvavo"),
            (conn("strike", None, Some("strike_csv")), "strike"),
            (
                conn("bullbitcoin", None, Some("bullbitcoin_wallet_csv")),
                "bullbitcoin-wallet",
            ),
            (conn("custom", Some("btcpay"), None), "btcpay"),
            (conn("custom", None, Some("btcpay_csv")), "btcpay-csv"),
            (conn("custom", None, Some("btcpay_json")), "btcpay"),
            (conn("btcpay", None, Some("btcpay_csv")), "btcpay"),
            (conn("btcpay", None, None), "btcpay"),
            (conn("phoenix", None, Some("phoenix_csv")), "phoenix"),
        ] {
            assert_eq!(id(&c), Some(want), "{c:?}");
        }
    }

    #[test]
    fn a_plain_wallet_keeps_its_asset() {
        for c in [
            conn("descriptor", None, None),
            conn("address", None, None),
            conn("xpub", None, None),
            conn("descriptor", None, Some("btcpay_json")),
            conn("address", None, Some("btcpay_csv")),
            conn("silent-payment", None, None),
            conn("custom", None, Some("csv")),
            conn("custom", None, Some("generic_ledger")),
            conn("custom", None, None),
            conn("core-ln", None, None),
            conn("lnd", None, None),
            conn("nwc", None, None),
        ] {
            assert_eq!(id(&c), None, "{c:?}");
        }
    }
}
