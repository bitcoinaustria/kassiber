//! The page header (back, asset badge, name, kind · network, status, Refresh, More actions) and
//! the hero card: the balance with its fact list beside the balance history.

use rune::{Cx, El, col, row, text};
use serde_json::Value;

use super::ui;
use super::{Read, btc, count, f, s};
use crate::app::{App, Currency};
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button_busy, icon_button};
use crate::ui::oneline::{Cut, revealed};
use crate::ui::popup::TriggerExt;
use crate::ui::sensitive;
use crate::wallets::conn::Conn;

fn network_name(chain: Option<&str>, network: Option<&str>) -> String {
    let chain = match chain {
        Some("bitcoin") => "Bitcoin",
        Some("liquid") => "Liquid",
        other => other.unwrap_or_default(),
    };
    let network = match network {
        Some("bitcoin" | "mainnet") if chain == "Bitcoin" => "Mainnet",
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

pub fn header(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>, c: &Conn) -> El {
    let detail = super::wallet_detail(app, c);
    let network = network_name(
        detail.and_then(|w| s(w, "chain")).or(c.chain.as_deref()),
        detail
            .and_then(|w| s(w, "network"))
            .or(c.network.as_deref()),
    );
    let kind = if super::signers::available(app, c)
        && let super::signers::Policy::Ready { total, .. } = app.wallets.detail.policy
    {
        if total == 1 { "P2WPKH" } else { "P2WSH" }.to_owned()
    } else {
        super::overview::kind(&c.kind)
    };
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
    let warning = (super::overview::active(c)
        && app.wallets.detail.tab == super::Tab::Overview
        && !super::signers::inline(app))
    .then(|| crate::wallets::sources::coverage_warning(app, c))
    .flatten();
    // An archived wallet is not expected to keep up: no Behind beside its name.
    if !archived
        && let Some(p) = crate::wallets::common::status_pill(tk, &c.status, warning.is_some())
    {
        meta = meta.child(p);
    }
    if let Some(label) = warning {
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
                .child(crate::ui::ic(&I::TRIANGLE_ALERT, tk.r(0.9), tk.warn.text))
                .child(
                    revealed(label, Cut::End)
                        .font(tk.txs(500.))
                        .color(tk.warn.text)
                        .shrink(),
                )
                .on_press(|a: &mut App| super::overview::select(a, super::Tab::Details)),
        );
    }
    if super::overview::active(c) {
        // "last" can be the creation time or last payment, even on a never-synced wallet.
        let when = c
            .last_sync_at
            .as_deref()
            .and_then(|ts| crate::overview::l10n::relative(ts, crate::format::now_secs()))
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
    if archived {
        meta = meta.child(
            row()
                .h(tk.r(1.25))
                .px(tk.r(0.375))
                .radius(tk.r(0.375))
                .fill(tk.muted)
                .center_y()
                .child(
                    text(t("connections:detail.deprecatedBadge"))
                        .font(tk.t2xs(500.0))
                        .color(tk.fg),
                ),
        );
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
    let left = row()
        .min_w(0.0)
        .grow(1.0)
        .gap(tk.r(0.75))
        .center_y()
        .children((!super::overview::active(c)).then_some(back))
        .child(crate::wallets::common::asset_badge(
            app, cx, tk, c, None, true,
        ))
        .child(
            col()
                .shrink()
                .child({
                    let title = crate::wallets::accounts::parent(app, &c.id).map_or_else(
                        || c.label.clone(),
                        |(g, _)| format!("{}  /  {}", g.label, c.label),
                    );
                    let name = revealed(title, Cut::Middle)
                        .font(tk.tlg(600.0).lh(tk.r(1.4)))
                        .color(tk.fg)
                        .role("heading")
                        .shrink();
                    if super::overview::active(c) {
                        row()
                            .key("wd-switch")
                            .role("button")
                            .focusable(true)
                            .label(format!(
                                "{} · {}",
                                t("connections:workspace.switch"),
                                c.label
                            ))
                            .expanded(app.wallets.detail.switching.is_some())
                            .center_y()
                            .gap(tk.r(0.55))
                            .hover(tk.accent)
                            .radius(tk.r(0.3))
                            .child(name)
                            .child(crate::ui::ic(&I::CHEVRON_DOWN, tk.r(1.), tk.muted_fg))
                            .on_press(|a: &mut App, tx: &mut rune::Tx| {
                                a.wallets.detail.switching = Some(rune::TextEdit::default());
                                tx.focus("wd-filter-field".to_owned(), false);
                            })
                    } else {
                        name
                    }
                })
                .child(meta.mt(tk.r(0.25))),
        );
    let running = super::sync_running(app);
    let refresh_label = tr(
        "connections:detail.refreshAction",
        &[
            (
                "action",
                &t(if running {
                    "connections:detail.refreshing"
                } else {
                    "connections:detail.refresh"
                }),
            ),
            ("label", &c.label),
        ],
    );
    let mut refresh = button_busy(
        tk,
        "wd-refresh",
        Variant::Outline,
        Size::Sm,
        running,
        Some(&I::REFRESH_CW),
        &t("connections:detail.refresh"),
        !running,
    )
    .label(refresh_label);
    if !running {
        refresh = refresh.on_press(|a: &mut App| super::actions::sync(a, false));
    }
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
    let actions = row().gap(tk.r(0.5)).flex_wrap().center_y();
    let actions = if super::overview::active(c)
        && (app.wallets.detail.tab != super::Tab::Overview || super::signers::inline(app))
    {
        actions.child(balance(app, tk, c, true).0.mr(tk.r(0.6)))
    } else {
        actions
    };
    row()
        .w_full()
        .gap(tk.r(0.75))
        .center_y()
        .justify_between()
        .flex_wrap()
        .child(left)
        .child(actions.child(refresh).child(more))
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

pub(super) fn balance(app: &App, tk: &Tk, c: &Conn, compact: bool) -> (El, f32) {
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
    let balance = if compact {
        col().items_end()
    } else {
        col().child(
            text(t("connections:detail.metric.balance"))
                .font(tk.txs(500.0))
                .color(tk.muted_fg),
        )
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

    (balance, amount_w)
}
pub fn hero(app: &App, tk: &Tk, c: &Conn, width: f32) -> El {
    let (balance, amount_w) = balance(app, tk, c, false);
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
    // The overview's syncMode is backend_descriptor, file_import, btcpay, …; coverage names the
    // mode itself.
    let mode = c
        .coverage
        .as_ref()
        .and_then(|v| v["source_mode"].as_str())
        .map(str::to_owned)
        .or_else(|| match c.sync_mode.as_deref() {
            Some("file_import") => Some("file".into()),
            Some(m) if m.starts_with("backend_") || m == "btcpay" => Some("live".into()),
            _ => None,
        });
    let source = match mode.as_deref() {
        Some("live" | "hybrid") => t("connections:detail.source.live"),
        Some("file") => t("connections:detail.source.file"),
        _ => t("connections:detail.source.wallet"),
    };
    // A backend name is cut in the middle (two backends often share a prefix); the fallback
    // says where the data comes from in words, so it cuts at the end.
    let backend = super::wallet_detail(app, c)
        .and_then(|w| w.get("backend"))
        .and_then(|b| s(b, "name"))
        .map(|n| (n.to_owned(), Cut::Middle))
        .unwrap_or((source, Cut::End));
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
    let three = !has_history && width >= tk.r(42.0);
    let facts_items = [
        (
            t("connections:detail.metric.utxos"),
            uv.map(crate::format::count).unwrap_or_else(|| "—".into()),
            ud.map(|d| (d, Some(Cut::End))),
        ),
        (
            t("connections:detail.metric.transactions"),
            count(tx_count),
            // A date range: never cut, it wraps below the count.
            Some((span, None)),
        ),
        (
            t("connections:detail.metric.lastSync"),
            c.last_sync_at
                .as_deref()
                .and_then(|ts| crate::overview::l10n::relative(ts, crate::format::now_secs()))
                .unwrap_or_else(|| t("connections:table.never")),
            Some((backend.0, Some(backend.1))),
        ),
    ];
    let facts: El = if three {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A fact pane too narrow for the activity range: both dates stay whole, the range wraps
    /// inside the pane below the count, and the label beside them gives way.
    #[test]
    fn a_narrow_fact_wraps_the_activity_range_instead_of_cutting_it() {
        const SPAN: &str = "Sep. 2017 – Nov. 2026";
        // The window is the pane: the label and the count leave the range less than its width.
        const W: f32 = 160.0;
        fn view(app: &App, _cx: &mut rune::Cx<App>) -> El {
            let tk = app.tk();
            rune_kit::root(
                fact(
                    &tk,
                    "Transaktionen",
                    "341",
                    Some((SPAN.to_owned(), None)),
                    true,
                ),
                vec![],
            )
        }
        let mut rt = rune::App::new(rune::AppSpec::new(
            "fact",
            (W, 200.0),
            crate::app::tests::quiet_app,
            view,
        ))
        .headless_runtime((W, 200.0), rune::Env::new(true, 1.0));
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
        let els = rt.elements();
        let span = els
            .iter()
            .find(|e| e.text.as_deref() == Some(SPAN))
            .expect("the whole range is drawn");
        let one_line = rune::text::measure(SPAN, &[], rt.state.tk().t2xs(400.0), None);
        assert!(
            span.rect[0] >= 0.0 && span.rect[0] + span.rect[2] <= W && span.rect[2] < one_line.0,
            "inside the pane, narrower than one line: {:?}",
            span.rect
        );
        assert!(
            span.rect[3] > one_line.1 * 1.5,
            "wrapped onto more lines, not cut: {:?}",
            span.rect
        );
        assert_eq!(span.help, None, "nothing hidden to hover");
    }
}
