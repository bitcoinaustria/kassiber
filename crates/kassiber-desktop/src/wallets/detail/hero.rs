//! The page header (back, asset badge, name, kind · network, status, More actions) and
//! the hero card: the balance with its fact list beside the balance history.

use rune::{Cx, El, col, row, text};
use serde_json::Value;

use super::ui;
use super::{Read, btc, count, f, s};
use crate::app::{App, Currency};
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Variant, icon_button};
use crate::ui::oneline::{Cut, revealed};
use crate::ui::popup::TriggerExt;
use crate::ui::sensitive;
use crate::wallets::conn::Conn;

pub(super) fn script(app: &App, c: &Conn) -> Option<String> {
    if super::signers::available(app, c)
        && let super::signers::Policy::Ready { total, .. } = app.wallets.detail.policy
    {
        Some(
            app.wallets
                .detail
                .watch_script
                .as_deref()
                .unwrap_or(if app.wallets.detail.taproot {
                    "P2TR"
                } else if total == 1 {
                    "P2WPKH"
                } else {
                    "P2WSH"
                })
                .to_owned(),
        )
    } else {
        None
    }
}

pub(super) fn more(app: &App, tk: &Tk, layer: &mut Vec<El>, c: &Conn) -> El {
    let more = icon_button(
        tk,
        "wd-more",
        Variant::Ghost,
        tk.r(2.0),
        &I::ELLIPSIS,
        tk.r(1.0),
        t("connections:detail.moreActions"),
    )
    .menu_trigger(app.wallets.detail.menu, |a: &mut App| {
        a.wallets.detail.menu = !a.wallets.detail.menu
    });
    if app.wallets.detail.menu {
        super::dialogs::menu(app, tk, layer, c);
    }
    more
}

pub fn header(
    app: &App,
    cx: &mut Cx<App>,
    tk: &Tk,
    layer: &mut Vec<El>,
    c: &Conn,
    width: f32,
) -> El {
    let detail = super::wallet_detail(app, c);
    let network = crate::wallets::common::network_name(
        detail.and_then(|w| s(w, "chain")).or(c.chain.as_deref()),
        detail
            .and_then(|w| s(w, "network"))
            .or(c.network.as_deref()),
    );
    let kind = script(app, c).unwrap_or_else(|| super::overview::kind(&c.kind));
    let sub = [
        Some(kind.as_str()),
        Some(network.as_str()).filter(|x| !x.is_empty()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let mut meta = row()
        .min_w(0.0)
        .gap(tk.r(0.5))
        .center_y()
        .flex_wrap()
        .child(text(sub).font(tk.txs(400.0)).color(tk.muted_fg).truncate());
    let archived = super::actions::is_deprecated(app, c);
    let home = super::overview::active(c)
        && app.wallets.detail.tab == super::Tab::Overview
        && !super::signers::inline(app);
    let warning = home
        .then(|| crate::wallets::sources::coverage_warning(app, c))
        .flatten();
    // An archived wallet is not expected to keep up: no Behind beside its name.
    if let Some(live) = super::super::watch::status(app, tk) {
        meta = meta.child(live);
    } else if !archived
        && let Some(p) = crate::wallets::common::status_pill(tk, &c.status, warning.is_some())
    {
        meta = meta.child(p);
    }
    if archived && !crate::wallets::tree::allowed(app) {
        meta = meta.child(
            text(t("connections:detail.archive.rowTitle"))
                .font(tk.txs(450.))
                .color(tk.muted_fg),
        );
    }
    if let Some((label, limited)) = warning {
        let (icon, ink, short) = if limited {
            (&I::INFO, tk.muted_fg, t("connections:workspace.limited"))
        } else {
            (&I::TRIANGLE_ALERT, tk.warn.text, label.clone())
        };
        meta = meta.child(
            row()
                .key("wd-coverage-warning")
                .role("button")
                .focusable(true)
                .label(label.clone())
                .help(label.clone())
                .radius(tk.r(0.25))
                .hover(tk.accent)
                .center_y()
                .gap(tk.r(0.35))
                .max_w(tk.r(24.))
                .shrink()
                .child(crate::ui::ic(icon, tk.r(0.9), ink))
                .child(
                    revealed(short, Cut::End)
                        .font(tk.txs(500.))
                        .color(ink)
                        .shrink(),
                )
                .on_press(|a: &mut App| super::overview::select(a, super::Tab::Details)),
        );
    }
    {
        // "last" can be the creation time or last payment, even on a never-synced wallet.
        let when = c
            .last_sync_at
            .as_deref()
            .and_then(|ts| crate::overview::l10n::relative(ts, crate::format::now_secs()))
            .map(|when| tr("connections:workspace.asOf", &[("when", &when)]))
            .unwrap_or_default();
        let backend = detail
            .and_then(|w| s(&w["backend"], "name"))
            .unwrap_or_default();
        let info = [backend, &when]
            .into_iter()
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        if !info.is_empty() {
            meta = meta.child(
                revealed(info, Cut::Middle)
                    .font(tk.txs(400.))
                    .color(tk.muted_fg)
                    .shrink(),
            );
        }
    }
    let back = icon_button(
        tk,
        "wd-back",
        Variant::Ghost,
        tk.r(2.0),
        &I::ARROW_LEFT,
        tk.r(1.0),
        t("connections:detail.backToWallets"),
    )
    .role("link")
    .on_press(|a: &mut App| a.navigate("/connections"));
    let named_in_title = !c.is_backend() && crate::wallets::tree::allowed(app);
    let left = row()
        .key("wd-identity")
        .min_w(0.0)
        .grow(1.0)
        .gap(tk.r(0.75))
        .center_y()
        .children((c.is_backend() || !crate::wallets::tree::allowed(app)).then_some(back))
        .children(
            (!named_in_title)
                .then(|| crate::wallets::common::asset_badge(app, cx, tk, c, None, true)),
        )
        .child(
            col()
                .items_start()
                .shrink()
                .children((!named_in_title).then(|| {
                    let title = crate::wallets::accounts::parent(app, &c.id).map_or_else(
                        || c.label.clone(),
                        |(g, _)| format!("{}  /  {}", g.label, c.label),
                    );
                    let font = tk.tlg(600.).lh(tk.r(1.4));
                    if c.is_backend() {
                        revealed(title, Cut::Middle)
                            .font(font)
                            .color(tk.fg)
                            .role("heading")
                            .level(1)
                            .shrink()
                    } else {
                        super::overview::view_picker(app, tk, c, layer, &title, font)
                    }
                }))
                .children(home.then(|| balance(app, tk, c, BalanceLayout::Summary).0))
                .child(if named_in_title && !home {
                    meta
                } else {
                    meta.mt(tk.r(0.25))
                }),
        );
    let more = more(app, tk, layer, c);
    let show_balance = super::overview::active(c)
        && (app.wallets.detail.tab != super::Tab::Overview || super::signers::inline(app));
    // Keep room for the name and view selector when the assistant narrows the wallet pane.
    let narrow = width < tk.r(36.);
    let heading = row()
        .key("wd-heading")
        .w_full()
        .gap(tk.r(0.75))
        .center_y()
        .child(left)
        .children((show_balance && !narrow).then(|| {
            balance(app, tk, c, BalanceLayout::Right)
                .0
                .key("wd-header-balance")
        }))
        .child(more);
    col()
        .key("wd-header")
        .w_full()
        .child(heading)
        .children((show_balance && narrow).then(|| balance(app, tk, c, BalanceLayout::Inline).0))
}

/// The UTXO fact (`utxoMetric`): value and detail.
pub(super) fn utxo_metric(app: &App) -> (Option<usize>, Option<String>) {
    match &app.wallets.detail.utxos {
        Read::Loading | Read::Failed(_) => (None, None),
        Read::Ready(inv) => {
            if inv
                .get("support")
                .and_then(|s| s.get("supported"))
                .and_then(Value::as_bool)
                == Some(false)
            {
                return (None, Some(t("connections:detail.metric.utxosUnsupported")));
            }
            let Some(active) = active_count(inv) else {
                return (None, None);
            };
            let pending = pending_count(inv);
            let truncated = inv
                .get("summary")
                .and_then(|s| s.get("truncated"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let detail = if active == 0.0 {
                Some(t("connections:detail.metric.utxosNone"))
            } else if pending > 0 {
                Some(tc("connections:detail.metric.utxosPending", pending, &[]))
            } else if truncated {
                None
            } else {
                Some(t("connections:detail.metric.utxosConfirmed"))
            };
            (Some(active.max(0.0).round() as usize), detail)
        }
    }
}

/// `inventory.freshness.active_count ?? inventory.summary.count`.
pub fn active_count(inv: &Value) -> Option<f64> {
    inv.get("freshness")
        .and_then(|x| f(x, "active_count"))
        .or_else(|| inv.get("summary").and_then(|x| f(x, "count")))
}

pub fn pending_count(inv: &Value) -> usize {
    inv.get("utxos")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|r| s(r, "confirmation_status") != Some("confirmed"))
                .count()
        })
        .unwrap_or(0)
}

/// `Jan 2019` in the UI language (de-AT `Jän. 2019`), from an ISO timestamp.
pub fn month_year(iso: &str) -> String {
    let Some(d) = crate::format::Day::parse(iso) else {
        return iso.to_owned();
    };
    month_year_of(d.y, d.m)
}

pub fn month_year_of(y: i32, m: u32) -> String {
    format!("{} {}", crate::format::short_month_ui(m), y)
}

/// `WalletFact`: label left, value and its context right, a hairline below (not the last).
/// The value is a number or a time and keeps its width: only when the row cannot hold both
/// does the label wrap beside it. The context is cut as `detail`'s [`Cut`] says (a backend name
/// in the middle), whole on hover, or wraps when it has none (a date range: never cut).
fn fact(
    tk: &Tk,
    label: &str,
    value: &str,
    detail: Option<(String, Option<Cut>)>,
    last: bool,
) -> El {
    let value_style = tk.tsm(500.0).features("'tnum' 1");
    let value_w = rune::text::measure(value, &[], value_style, None).0;
    // The value side takes the room the label leaves (no width of its own, so a long backend
    // name cuts instead of squeezing the label), never less than the value.
    let mut dd = col()
        .w(0.0)
        .grow(1.0)
        .min_w(value_w.ceil())
        .items_end()
        .child(text(value.to_owned()).font(value_style).color(tk.fg));
    let detail_style = tk.t2xs(400.0);
    match detail {
        Some((d, Some(how))) => {
            dd = dd.child(revealed(d, how).font(detail_style).color(tk.muted_fg))
        }
        Some((d, None)) => {
            dd = dd.child(
                text(d)
                    .w_full()
                    .font(detail_style)
                    .color(tk.muted_fg)
                    .align(rune::Align::End)
                    .wrap(),
            )
        }
        None => {}
    }
    row()
        .w_full()
        .min_w(0.0)
        .py(tk.r(0.5))
        .gap(tk.r(0.75))
        .items_start()
        .justify_between()
        .border_sides(
            [0.0, 0.0, if last { 0.0 } else { 1.0 }, 0.0],
            tk.border.alpha(tk.border.a * 0.6),
        )
        .border_layout()
        .child(
            text(label.to_owned())
                .font(tk.txs(400.0).lh(tk.r(1.25)))
                .color(tk.muted_fg)
                .wrap()
                .shrink(),
        )
        .child(dd)
}

pub(super) fn asset_amount(c: &Conn) -> String {
    let amount = btc(c.balance, 8, false);
    if c.chain.as_deref() == Some("liquid") {
        amount.replace('₿', "L-BTC")
    } else {
        amount
    }
}

pub(super) enum BalanceLayout {
    Hero,
    Summary,
    Right,
    Inline,
}

pub(super) fn balance(app: &App, tk: &Tk, c: &Conn, layout: BalanceLayout) -> (El, f32) {
    let compact = !matches!(layout, BalanceLayout::Hero | BalanceLayout::Summary);
    let hide = app.prefs.hide_sensitive();
    let (cur, rate) = super::fiat(app);
    let missing = super::rate_missing(app);
    let show_fiat = app.prefs.currency == Currency::Fiat && !missing;
    let fiat_text = crate::format::fiat(c.balance * rate, &cur);
    let btc_text = asset_amount(c);
    let (big, small) = if show_fiat {
        (fiat_text.clone(), btc_text.clone())
    } else {
        (btc_text, fiat_text)
    };
    let small = if missing {
        t("connections:metrics.balanceNoMarketRate")
    } else {
        small
    };
    let toggle_label = t(if app.prefs.currency == Currency::Btc {
        "chrome:currencyToggleText.showFiat"
    } else {
        "chrome:currencyToggleText.showBitcoin"
    });
    let big_style = if compact {
        tk.tlg(600.).features("'tnum' 1")
    } else {
        rune::TextStyle::new(tk.r(1.875), 600.0)
            .lh(tk.r(2.25))
            .tracking(-0.025 * tk.r(1.875))
            .features("'tnum' 1")
    };
    let small_style = if compact { tk.txs(400.) } else { tk.tsm(400.0) }.features("'tnum' 1");
    // The amounts are never cut: the fact pane beside the chart widens to them (below).
    let amount_w = rune::text::measure(&big, &[], big_style, None)
        .0
        .max(rune::text::measure(&small, &[], small_style, None).0);
    let balance = match layout {
        BalanceLayout::Right => col().items_end(),
        BalanceLayout::Summary | BalanceLayout::Inline => {
            row().gap(tk.r(0.6)).center_y().flex_wrap()
        }
        BalanceLayout::Hero => col().child(
            text(t("connections:detail.metric.balance"))
                .font(tk.txs(500.0))
                .color(tk.muted_fg),
        ),
    }
    .min_w(0.)
    .shrink()
    .child(
        row()
            .key("wd-balance")
            .mt(tk.r(0.25))
            .min_w(0.0)
            .role("button")
            .label(if hide {
                crate::ui::hidden_amount()
            } else {
                big.clone()
            })
            .help(toggle_label)
            .focusable(true)
            .on_press(|a: &mut App| {
                a.prefs.currency = if a.prefs.currency == Currency::Btc {
                    Currency::Fiat
                } else {
                    Currency::Btc
                }
            })
            // Where even the full width is too narrow, the amount wraps: never cut.
            .child(
                sensitive(big, big_style, tk.fg, hide)
                    .wrap_anywhere()
                    .shrink(),
            ),
    )
    .child(
        sensitive(small, small_style, tk.muted_fg, hide)
            .wrap_anywhere()
            .mt(tk.r(0.25)),
    );

    let balance = if let Some(label) = super::notices::balance_hint(app, c) {
        row()
            .min_w(0.)
            .shrink()
            .gap(tk.r(0.25))
            .center_y()
            .child(balance)
            .child(
                crate::ui::button::surface(
                    tk,
                    row()
                        .key("wd-balance-warning")
                        .size(tk.r(1.75), tk.r(1.75))
                        .center(),
                    Variant::Ghost,
                )
                .role("button")
                .focusable(true)
                .label(label.clone())
                .help(label)
                .child(crate::ui::ic(&I::TRIANGLE_ALERT, tk.r(1.), tk.warn.text))
                .on_press(super::open_status),
            )
    } else {
        balance
    };
    (balance, amount_w)
}
pub fn hero(app: &App, tk: &Tk, c: &Conn, width: f32) -> El {
    let (balance, amount_w) = balance(app, tk, c, BalanceLayout::Hero);
    let (uv, ud) = utxo_metric(app);
    let tx_count = c.transaction_count.unwrap_or_else(|| {
        app.wallets
            .detail
            .txs
            .ready()
            .map(|v| v.len() as f64)
            .unwrap_or(0.0)
    });
    let dash_history = app
        .wallets
        .detail
        .dash
        .ready()
        .and_then(|d| d.get("history"));
    let span = match dash_history.and_then(|h| s(h, "earliest")) {
        Some(e) => {
            let l = dash_history.and_then(|h| s(h, "latest")).unwrap_or(e);
            tr(
                "connections:detail.metric.activitySpan",
                &[("from", &month_year(e)), ("to", &month_year(l))],
            )
        }
        None => t("connections:detail.metric.noActivity"),
    };
    let has_history = super::history::has_history(app);
    // `grid-cols-[minmax(16rem,19rem)_minmax(0,1fr)]`: the fact column takes 19 rem, or what
    // its amount needs (its padding and border around it). An amount that would take the
    // chart's half stacks the chart below instead.
    let lw = tk
        .r(19.0)
        .min(width * 0.5)
        .max(tk.r(16.0))
        .max((amount_w + 2.0 * tk.r(1.0) + 1.0).ceil());
    let wide = width >= tk.r(56.0) && lw <= width * 0.5;
    let tracks_coins = app
        .wallets
        .detail
        .utxos
        .ready()
        .is_none_or(|inv| inv["support"]["supported"] != false);
    if !has_history && !tracks_coins {
        let transactions = tc("overview:holdings.transactions", tx_count as usize, &[]);
        let summary = if tx_count > 0. && dash_history.and_then(|h| s(h, "earliest")).is_some() {
            format!("{transactions} · {span}")
        } else {
            transactions
        };
        return ui::card(tk).child(
            col()
                .w_full()
                .padding(tk.r(1.))
                .gap(tk.r(0.65))
                .child(balance)
                .child(
                    text(summary)
                        .font(tk.txs(400.).features("'tnum' 1"))
                        .color(tk.muted_fg)
                        .wrap(),
                ),
        );
    }
    let mut facts_items = Vec::new();
    if tracks_coins {
        facts_items.push((
            t("connections:detail.metric.utxos"),
            uv.map(crate::format::count).unwrap_or_else(|| "—".into()),
            ud.map(|d| (d, Some(Cut::End))),
        ));
    }
    facts_items.push((
        t("connections:detail.metric.transactions"),
        count(tx_count),
        Some((span, None)),
    ));
    let facts: El = if !has_history && width >= tk.r(42.) {
        let mut r = row()
            .w_full()
            .gap(tk.r(1.5))
            .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
            .border_layout();
        for (l, v, d) in facts_items {
            r = r.child(col().grow(1.0).min_w(0.0).child(fact(tk, &l, &v, d, true)));
        }
        r
    } else {
        let mut cl = col()
            .w_full()
            .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
            .border_layout();
        let n = facts_items.len();
        for (i, (l, v, d)) in facts_items.into_iter().enumerate() {
            cl = cl.child(fact(tk, &l, &v, d, i + 1 == n));
        }
        cl
    };
    let left = col()
        .min_w(0.0)
        .padding(tk.r(1.0))
        .gap(tk.r(1.0))
        .justify_between()
        .child(balance)
        .child(facts);
    let card = ui::card(tk);
    if !has_history {
        return card.child(left.w_full());
    }
    // The chart is `w-full` inside `-mx-1`, so 0.5 rem wider than its padded column.
    let chart_w = if wide {
        width - 2.0 - lw - tk.r(2.0) + tk.r(0.5)
    } else {
        width - 2.0 - tk.r(2.0) + tk.r(0.5)
    };
    let chart = super::history::view(app, tk, c, chart_w);
    if wide {
        card.child(
            row()
                .w_full()
                .items_stretch()
                .child(
                    left.w(lw)
                        .border_sides([0.0, 1.0, 0.0, 0.0], tk.border)
                        .border_layout(),
                )
                .child(col().grow(1.0).min_w(0.0).padding(tk.r(1.0)).child(chart)),
        )
    } else {
        card.child(left.w_full()).child(
            col()
                .w_full()
                .padding(tk.r(1.0))
                .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
                .border_layout()
                .child(chart),
        )
    }
}
