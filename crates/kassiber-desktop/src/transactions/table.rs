//! The table card (TransactionsTable.tsx): toolbar with the active-filter chips, Filters menu
//! and Expand; the sortable header with its column filters; virtual rows; the "⋯" row menu;
//! the footer; the exclude confirmation.

use std::borrow::Cow;

use super::menu::Entry;
use rune::{Color, Cx, El, GrowthSpec, ScrollSpec, Tx, col, el, row, text};
use rune_kit::Placement;
use serde_json::json;

use super::model::*;
use super::style::{Chip, amount_color, coarse_chip, flow_chip, pricing_chip, status_chip, tw};
use super::{Popup, changed, fiat_mode, load_more, open_detail};
use crate::app::{App, Currency};
use crate::format;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::popup::TriggerExt;
use crate::ui::{ic, sensitive, surface};

// Column widths in points at 100 % UI scale; [`sc`] scales them with the app's text.
const W_AMOUNT: f32 = 150.0;
const W_ACCOUNTING: f32 = 190.0;
const W_PRICING: f32 = 180.0;
const W_NETWORK: f32 = 150.0;
/// Room for the longest taxable label ("Nicht steuerpflichtig") in the macOS system font.
const W_STATUS: f32 = 150.0;
const W_ACTIONS: f32 = 48.0;
/// Leave space for the icon, date and transaction identity before adding columns.
const W_LEAD: f32 = 236.;
/// A row with a pricing summary: p-2, a 1.5 rem chip, 0.25 rem, two 1 rem lines, p-2, the border.
const ROW_EST: f32 = 69.3;
/// Two lines of transaction details with padding and border, before wrapping.
const ROW_EST_COMPACT: f32 = 59.0;
/// `MISSING_FIAT_LABEL` (lib/currency.ts), translated.
fn unpriced() -> String {
    t("common:state.unpriced")
}

/// Optional columns that fit beside the always visible amount, status and actions.
#[derive(Clone, Copy)]
struct Cols {
    stacked: bool,
    accounting: bool,
    pricing: bool,
    network: bool,
    /// The Transaction column's inner text width, for a route row's "From → To" line.
    route_w: f32,
    /// The UI scale (`Tk::rem / 16`): the fixed columns grow with the text they hold.
    scale: f32,
}

impl Cols {
    /// The fixed columns' widths together.
    fn fixed(self) -> f32 {
        if self.stacked {
            return W_ACTIONS * self.scale;
        }
        (W_AMOUNT
            + W_STATUS
            + W_ACTIONS
            + [
                (self.accounting, W_ACCOUNTING),
                (self.pricing, W_PRICING),
                (self.network, W_NETWORK),
            ]
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, w)| w)
            .sum::<f32>())
            * self.scale
    }
}

fn cols(width: f32, scale: f32) -> Cols {
    let extra = width / scale - (W_LEAD + W_AMOUNT + W_STATUS + W_ACTIONS);
    Cols {
        stacked: extra < 0.,
        accounting: extra >= W_ACCOUNTING,
        pricing: extra >= W_ACCOUNTING + W_PRICING,
        network: extra >= W_ACCOUNTING + W_PRICING + W_NETWORK,
        route_w: 0.,
        scale,
    }
}

/// A status or pricing label in its style's ink (`crate::ui::tag`).
fn ring_chip(tk: &Tk, c: Chip, glyph: Option<&'static rune::Icon>, label: String) -> El {
    crate::ui::tag(tk, c.fg, glyph, label)
}

/// A neutral label; `hidden` masks it (privacy mode).
fn badge(tk: &Tk, label: String, _outline: bool, hidden: bool) -> El {
    // A tag wider than its cell is cut in the middle: tags often differ only at the end.
    row()
        .shrink()
        .center_y()
        .child(sensitive(label, tk.txs(500.0), tk.muted_fg, hidden).truncate_middle())
}

/// The loan label in `loanRoleBadgeClassName`'s ink.
fn loan_badge(tk: &Tk, role: &str) -> El {
    let (key, fam) = match role {
        "collateral_release" => ("returnedBadge", "emerald"),
        "loan_principal_received" => ("principalReceivedBadge", "sky"),
        "loan_principal_repaid" => ("principalRepaidBadge", "sky"),
        _ => ("collateralBadge", "amber"),
    };
    let fg = tw(fam, if tk.dark { 400 } else { 700 });
    row()
        .gap(tk.r(0.25))
        .center_y()
        .child(ic(&I::COINS, tk.r(0.75), fg))
        .child(
            text(t(&format!("transactions:table.row.collateral.{key}")))
                .font(tk.txs(500.0))
                .color(fg),
        )
}

fn loan_accounting(role: &str) -> String {
    t(&format!(
        "transactions:table.row.collateral.{}",
        match role {
            "collateral_release" => "returnedAccounting",
            "loan_principal_received" => "principalReceivedAccounting",
            "loan_principal_repaid" => "principalRepaidAccounting",
            _ => "collateralAccounting",
        }
    ))
}

// ---- Row ----------------------------------------------------------------------------------

fn row_el(app: &App, tk: &Tk, i: usize, c: Cols) -> El {
    let ui = &app.txs;
    let Some(&ri) = ui.filtered.get(i) else {
        // The loader row.
        let label = if ui.loading_more {
            t("transactions:table.virtual.loadingMore")
        } else {
            String::new()
        };
        return row()
            .key("txs-loader")
            .w_full()
            .h(64.0)
            .center()
            .child(text(label).font(tk.txs(400.0)).color(tk.muted_fg));
    };
    let r = &ui.rows[ri];
    // A built row keeps its subtree until something it shows changes.
    let version = (
        ui.generation,
        r.display_flow(&ui.candidates),
        crate::i18n::lang().code(),
        app.prefs.currency == Currency::Fiat,
        app.prefs.hide_sensitive(),
        tk.dark,
        tk.rem.to_bits(),
        ui.highlighted.contains(&r.id),
        matches!(&ui.popup, Some(Popup::RowMenu(id)) if *id == r.id),
        ui.loans.get(&r.id),
        (
            c.accounting,
            c.pricing,
            c.network,
            c.stacked,
            c.route_w.to_bits(),
        ),
    );
    rune::memo(format!("txs-row-{}", r.id), version, || {
        build_row(app, tk, r, c)
    })
}

/// A fixed column width at the current UI scale.
fn sc(tk: &Tk, w: f32) -> f32 {
    w * tk.rem / 16.0
}

/// Cell widths include the half-rem inset on either side.
fn cell(tk: &Tk, w: Option<f32>, child: El) -> El {
    let c = child.padding(tk.r(0.5)).min_w(0.0);
    match w {
        Some(w) => c.w(sc(tk, w)),
        None => c.grow(1.0).w(0.),
    }
}

/// A paired move or swap row's title and its two wallets.
struct RouteRow {
    title: String,
    from: String,
    to: String,
}

use crate::txdetail::graph::route::arrows;

/// The route of a row that moves between two wallets: a daemon pair (a reviewed or automatic
/// move, a linked swap) names both wallets; a transfer or swap without one still may, as
/// "From -> To" in its wallet text. None for every other row.
fn route_of(r: &Row, flow: Flow) -> Option<RouteRow> {
    let str_of = |p: &serde_json::Value, k: &str| {
        p.get(k)
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned()
    };
    if let Some(p) = &r.pair {
        let (from, to) = (str_of(p, "outWallet"), str_of(p, "inWallet"));
        if !from.is_empty() && !to.is_empty() {
            let (oa, ia) = (str_of(p, "outAsset"), str_of(p, "inAsset"));
            let swap =
                str_of(p, "type") == "swap" || (!oa.is_empty() && !ia.is_empty() && oa != ia);
            let title = if swap && !oa.is_empty() && !ia.is_empty() {
                format!("{} {oa} → {ia}", t("transactions:classification.swap"))
            } else if swap {
                t("transactions:classification.swap")
            } else {
                t("transactions:classification.transfer")
            };
            return Some(RouteRow { title, from, to });
        }
    }
    if !matches!(flow, Flow::Transfer | Flow::Swap | Flow::Layer) {
        return None;
    }
    match r.wallet_legs() {
        [Some(from), Some(to)] => {
            let fallback = if flow == Flow::Transfer {
                t("transactions:classification.transfer")
            } else {
                t("transactions:classification.swap")
            };
            let own = arrows(r.counterparty.trim());
            Some(RouteRow {
                title: if own.is_empty() { fallback } else { own },
                from: from.to_owned(),
                to: to.to_owned(),
            })
        }
        _ => None,
    }
}

fn build_row(app: &App, tk: &Tk, r: &Row, c: Cols) -> El {
    let ui = &app.txs;
    let hide = app.prefs.hide_sensitive();
    let flow = r.display_flow(&ui.candidates);
    let fiat = app.prefs.currency == Currency::Fiat;
    let loan = ui.loans.get(&r.id);
    let cur = r.fiat_currency.clone();
    let xs = tk.txs(400.0);
    // Cell 1: the 2 rem flow tile (`mt-0.5 rounded-md border`), `gap-3`, then the title line and
    // the wrapping `text-xs` wallet · date (· txid) line.
    let tile = flow_tile(tk, flow);
    // A paired move or swap: its kind as the title ("Transfer", "Swap LBTC → BTC") and its two
    // wallets on their own line, "From → To", each name cut on its own.
    let route = route_of(r, flow);
    let row_title = match &route {
        Some(rt) => rt.title.clone(),
        None => arrows(&r.title()),
    };
    let title = if row_title.is_empty() {
        sensitive(short_txid(&r.txn_id), tk.tsm(500.0).mono(), tk.fg, hide)
    } else {
        crate::ui::oneline::revealed_sensitive(
            row_title.clone(),
            crate::ui::Cut::End,
            tk.tsm(500.0),
            tk.fg,
            hide,
        )
    };
    // The kind chip only when it says something the title doesn't.
    let cls = r
        .classification(flow)
        .filter(|c| route.is_none() || !row_title.to_lowercase().starts_with(&c.to_lowercase()));
    let line1 = if cls.is_none() && loan.is_none() {
        title.truncate().min_w(0.0)
    } else {
        let mut l = row()
            .w_full()
            .gap(tk.r(0.375))
            .center_y()
            .flex_wrap()
            .min_w(0.0)
            .child(title.truncate().min_w(0.0).shrink());
        if let Some(cls) = cls {
            l = l.child(badge(tk, cls, false, false));
        }
        if let Some(role) = loan {
            l = l.child(loan_badge(tk, role));
        }
        l
    };
    // `flex flex-wrap gap-x-1.5 gap-y-1 text-xs`: wallet · date (· txid) wrap only between
    // items; a wallet name wider than the cell takes its own line, cut in the middle.
    let wallet = if r.wallet.is_empty() {
        r.payment_method.clone()
    } else {
        r.wallet.clone()
    };
    let date = format::tx_date(&r.date, r.confirmed);
    let line2_style = xs.lh(tk.r(1.0) + tk.r(0.125));
    // A route row's last line stays one line: the date, then the short txid cut if it must be.
    let route_meta = route.as_ref().map(|_| {
        let mut l = row()
            .w_full()
            .min_w(0.0)
            .gap(tk.r(0.375))
            .center_y()
            .mt(tk.r(0.25) - tk.r(0.0625))
            .child(
                text(date.clone())
                    .font(line2_style.features("'tnum' 1"))
                    .color(tk.muted_fg)
                    .single_line(),
            );
        if !row_title.is_empty() {
            let id = short_txid(&r.txn_id);
            l = l
                .child(text("·").font(line2_style).color(tk.muted_fg).a11y_hidden())
                .child(if hide {
                    sensitive(id, line2_style.mono(), tk.muted_fg, true).single_line()
                } else {
                    crate::ui::table::cell_text(id, line2_style.mono(), tk.muted_fg).shrink()
                });
        }
        l
    });
    // The date (· txid) as one text that wraps only between its items: no-break spaces inside
    // them, an en space (0.5 em = `gap-x-1.5`) between them.
    let nb = |s: &str| s.replace(' ', "\u{a0}").replace('-', "\u{2060}-\u{2060}");
    let mut when = nb(&date);
    let mut spans = Vec::new();
    if !row_title.is_empty() {
        when.push_str("\u{a0}·\u{2002}");
        let at = when.len();
        when.push_str(&short_txid(&r.txn_id));
        spans.push(rune::Span::new(at, when.len()).mono());
    }
    let when = if hide {
        sensitive(when, line2_style, tk.muted_fg, true)
    } else {
        rune::rich(when, spans).font(line2_style).color(tk.muted_fg)
    }
    .wrap()
    .shrink();
    let line2 = row()
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        // `gap-x-1.5`; the line height already carries `gap-y-1`'s extra space.
        .gaps(0.0, tk.r(0.375))
        .items_start()
        .mt(tk.r(0.25) - tk.r(0.0625))
        .child(
            row()
                .min_w(0.0)
                .shrink()
                .gap(tk.r(0.1875))
                .child(
                    sensitive(wallet, line2_style, tk.muted_fg, hide)
                        .single_line()
                        .truncate_middle(),
                )
                .child(text("·").font(line2_style).color(tk.muted_fg).a11y_hidden()),
        )
        .child(when);
    let mut text_col = col().grow(1.0).min_w(0.0).child(line1);
    if let Some(rt) = &route {
        let style = tk.txs(400.0).lh(tk.r(1.0) + tk.r(0.125));
        text_col = text_col.child(
            crate::txdetail::graph::route::pair_names(
                &rt.from,
                &rt.to,
                style,
                tk.muted_fg,
                tk.r(0.75),
                tk.r(0.25),
                hide,
                c.route_w,
            )
            .mt(tk.r(0.25) - tk.r(0.0625)),
        );
    }
    let cell1 = row()
        .w_full()
        .gap(tk.r(crate::ui::table::LEAD_GAP))
        .items_start()
        .min_w(0.0)
        .child(tile)
        .child(text_col.child(route_meta.unwrap_or(line2)));
    // Cell 2: the amount (`text-sm font-semibold tabular-nums`, a currency toggle) over the
    // other currency (`mt-1 text-xs`).
    let signed = matches!(flow, Flow::Incoming | Flow::Outgoing);
    let primary = if signed {
        let sbtc = r.signed_btc(flow);
        if fiat {
            match r.signed_fiat(flow) {
                Some(v) => format::signed_fiat(v, &cur),
                None => unpriced(),
            }
        } else {
            format::coin(sbtc, &r.asset, 8, true)
        }
    } else if fiat {
        r.shown_fiat()
            .map(|v| format::fiat(v, &cur))
            .unwrap_or_else(unpriced)
    } else {
        format::coin(r.shown_btc(), &r.asset, 8, false).replace("₿ ", "₿")
    };
    let secondary = if fiat {
        format::coin(r.shown_btc(), &r.asset, 8, false)
    } else {
        r.shown_fiat()
            .map(|v| format::fiat(v, &cur))
            .unwrap_or_else(unpriced)
    };
    // A recorded pair fee on its own line, in the display currency.
    let fee_line = r.paired.as_ref().filter(|p| p.fee_btc > 0.0).map(|p| {
        let amount = if fiat {
            p.fee_fiat
                .map(|v| format::fiat(v, &cur))
                .unwrap_or_else(unpriced)
        } else {
            format::coin(p.fee_btc, &r.asset, 8, false).replace("₿ ", "₿")
        };
        tr(
            "transactions:table.pairedTransfer.fee",
            &[("amount", &amount)],
        )
    });
    let toggle_label = if fiat {
        t("chrome:currencyToggleText.showBitcoin")
    } else {
        t("chrome:currencyToggleText.showFiat")
    };
    let len = primary.len();
    let mut amount = crate::ui::amount_button(
        primary,
        tk.tsm(600.0).features("'tnum' 1"),
        if r.excluded {
            tk.muted_fg
        } else {
            amount_color(tk, flow)
        },
        hide,
        toggle_label,
    );
    if r.excluded && !hide {
        amount = amount.strike(0, len, Some(tk.muted_fg));
    }
    let cell2 = col()
        .w_full()
        .items_end()
        .child(
            amount
                .key(format!("txs-amt-{}", r.id))
                .cursor(rune::Cursor::Pointer)
                .on_press(|a: &mut App| {
                    a.prefs.currency = if a.prefs.currency == Currency::Fiat {
                        Currency::Btc
                    } else {
                        Currency::Fiat
                    };
                    let f = fiat_mode(a);
                    a.txs.refilter(f);
                }),
        )
        .child(
            sensitive(secondary, xs.features("'tnum' 1"), tk.muted_fg, hide)
                .opacity(if r.excluded { 0.75 } else { 1. })
                .mt(tk.r(0.25)),
        )
        .children(
            fee_line
                .map(|f| sensitive(f, xs.features("'tnum' 1"), tk.muted_fg, hide).mt(tk.r(0.125))),
        );
    // Cell 6: status chip, then taxable/excluded.
    let sg = match r.status {
        Status::Completed => &I::CIRCLE_CHECK,
        Status::Pending => &I::CLOCK,
        Status::Failed => &I::CIRCLE_X,
        Status::Review => &I::ROTATE_CCW,
    };
    let sub = if loan.is_some() {
        t("transactions:table.row.loanNonEvent")
    } else if r.excluded {
        t("transactions:table.row.excluded")
    } else if r.taxable_or_default(flow) {
        t("transactions:table.row.taxable")
    } else {
        t("transactions:table.row.notTaxable")
    };
    // Completed transactions need no status chip.
    let mut status = col()
        .key(format!("txs-status-{}", r.id))
        .w_full()
        .items_start();
    if r.status != Status::Completed {
        status = status
            .child(ring_chip(
                tk,
                status_chip(tk, r.status),
                Some(sg),
                r.status.label(),
            ))
            .gap(tk.r(0.25));
    }
    let status = status.child(text(sub).font(xs).color(tk.muted_fg).wrap());
    // Cell 7: the "⋯" ghost icon button (`size-8`).
    let id = r.id.clone();
    let menu_open = matches!(&ui.popup, Some(Popup::RowMenu(id)) if *id == r.id);
    let trigger = crate::ui::button::icon_button(
        tk,
        format!("txs-rowmenu-{}", r.id),
        crate::ui::button::Variant::Ghost,
        tk.r(2.0),
        &I::ELLIPSIS,
        tk.r(1.0),
        row_actions_label(app, r),
    )
    .menu_trigger(menu_open, move |a: &mut App| {
        let p = Popup::RowMenu(id.clone());
        a.txs.popup = if a.txs.popup.as_ref() == Some(&p) {
            None
        } else {
            Some(p)
        };
    });

    let actions = cell(tk, Some(W_ACTIONS), col().items_start().child(trigger));
    let cells = if c.stacked {
        // At high text scales the amount may need its own line below the status.
        let details = row()
            .w_full()
            .center_y()
            .justify_end()
            .flex_wrap()
            .gap(tk.r(0.5))
            .child(status.w(sc(tk, W_STATUS)).grow(1.))
            .child(cell2.w(sc(tk, W_AMOUNT)));
        col()
            .w_full()
            .child(
                row()
                    .w_full()
                    .center_y()
                    .child(cell(tk, None, cell1))
                    .child(actions),
            )
            .child(details.px(tk.r(0.5)).pb(tk.r(0.5)))
    } else {
        let mut cells = row()
            .w_full()
            .center_y()
            .child(cell(tk, None, cell1))
            .child(cell(tk, Some(W_AMOUNT), cell2));
        // Cell 3: accounting: up to two outline tag badges (+N), then the tax label.
        if c.accounting {
            let mut tags = row().gap(tk.r(0.25)).flex_wrap().min_w(0.0);
            let extra: Vec<&String> = r.tags.iter().filter(|x| **x != r.label).collect();
            for tg in extra.iter().take(2) {
                tags = tags.child(badge(tk, (*tg).clone(), true, hide));
            }
            if extra.len() > 2 {
                tags = tags.child(badge(tk, format!("+{}", extra.len() - 2), true, false));
            }
            let acc = loan
                .map(|l| loan_accounting(l))
                .unwrap_or_else(|| r.tax_short(flow));
            let mut ac = col().w_full().min_w(0.0);
            if !extra.is_empty() {
                ac = ac.child(tags);
            }
            cells = cells.child(
                cell(
                    tk,
                    Some(W_ACCOUNTING),
                    ac.child(
                        text(acc)
                            .font(xs)
                            .color(tk.muted_fg)
                            .truncate()
                            .mt(tk.r(0.25)),
                    ),
                )
                .key(format!("txs-accounting-{}", r.id)),
            );
        }
        // Cell 4: pricing: the source chip and the coarse badge (`gap-1.5`), the per-BTC line, the
        // muted provider summary.
        if c.pricing {
            let (style, label) = r.pricing_pill();
            let mut top = row()
                .gap(tk.r(0.375))
                .center_y()
                .min_w(0.0)
                .child(ring_chip(tk, pricing_chip(tk, style), None, label));
            if r.pricing_quality.as_deref() == Some("coarse_fallback") {
                let cc = coarse_chip(tk);
                top = top.child(
                    row()
                        .gap(tk.r(0.25))
                        .center_y()
                        .help(t("transactions:table.coarse.title"))
                        .child(ic(&I::TRIANGLE_ALERT, tk.r(0.75), cc.fg))
                        .child(
                            text(t("transactions:table.coarse.badge"))
                                .font(tk.t2xs(500.0))
                                .color(cc.fg),
                        ),
                );
            }
            let rate_line = match r.rate {
                Some(rate) => tr(
                    "transactions:table.value.perBtc",
                    &[("value", &format::fiat(rate, &cur))],
                ),
                None => t("transactions:table.value.awaitingPrice"),
            };
            let mut pc = col().w_full().min_w(0.0).items_start().child(top).child(
                sensitive(rate_line, xs, tk.muted_fg, hide)
                    .truncate()
                    .mt(tk.r(0.25)),
            );
            let detail = r.pricing_detail();
            if !detail.is_empty() {
                pc = pc.child(
                    text(detail.clone())
                        .font(tk.t2xs(400.0))
                        .color(tk.muted_fg.alpha(0.8))
                        .truncate()
                        .help(detail),
                );
            }
            cells = cells.child(cell(tk, Some(W_PRICING), pc).key(format!("txs-pricing-{}", r.id)));
        }
        // Cell 5: network: `rounded-md border px-2 py-0.5 text-xs font-normal text-muted-foreground`.
        if c.network {
            let label = if matches!(flow, Flow::Swap | Flow::Layer) {
                arrows(&r.rail_label())
            } else {
                r.payment_method.clone()
            };
            // The rail's logo in the leading slot, then its name (a lucide glyph for a non-rail).
            use crate::ui::table as tb;
            let lead = match tb::rail_of(&label) {
                Some(rail) => tb::lead(tk, tb::rail_logo(app, tk, rail, &label)),
                None => tb::lead_glyph(tk, &I::LANDMARK, tk.muted_fg),
            };
            cells = cells.child(
                cell(
                    tk,
                    Some(W_NETWORK),
                    row()
                        .w_full()
                        .min_w(0.0)
                        .gap(tk.r(tb::LEAD_GAP))
                        .center_y()
                        .child(lead)
                        .child(tb::cell_text(label, xs, tk.muted_fg)),
                )
                .key(format!("txs-network-{}", r.id)),
            );
        }

        cells.child(cell(tk, Some(W_STATUS), status)).child(actions)
    };
    let open_id = r.id.clone();
    let highlighted = ui.highlighted.contains(&r.id);
    // `<tr onClick>`: a plain row (no accessible control), hover `bg-muted/35`.
    // `border-b`: the collapsed table border adds 0.9 pt under each row (measured 69.3 pt pitch).
    row()
        .w_full()
        .pb(0.9)
        .fill(if highlighted {
            tk.primary.alpha(0.10)
        } else {
            Color::TRANSPARENT
        })
        .hover(tk.muted.alpha(0.35))
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        .role("row")
        .cursor(rune::Cursor::Pointer)
        .on_press(move |a: &mut App| open_detail(a, &open_id, "details"))
        .child(cells.key(if c.stacked { "stacked" } else { "columns" }))
}

// ---- Row menu -----------------------------------------------------------------------------

fn row_actions_label(app: &App, r: &Row) -> String {
    let txid = if app.prefs.hide_sensitive() {
        crate::theme::MASK
    } else {
        &r.txn_id
    };
    tr("transactions:table.row.actionsAria", &[("txid", txid)])
}

fn item(tk: &Tk, key: String, glyph: &'static rune::Icon, label: String, danger: bool) -> El {
    let color = if danger { tk.destructive } else { tk.fg };
    row()
        .key(key)
        .w_full()
        .min_h(tk.r(2.0))
        .px(tk.r(0.5))
        .gap(tk.r(0.5))
        .center_y()
        .radius(tk.r(0.25))
        .hover(tk.accent)
        .focus_highlight(tk.accent)
        .role("menuitem")
        .label(label.clone())
        .focusable(true)
        .child(ic(
            glyph,
            tk.r(1.0),
            if danger { tk.destructive } else { tk.muted_fg },
        ))
        .child(text(label).font(tk.tsm(400.0)).color(color))
}

fn sep(tk: &Tk) -> El {
    el().h(1.0).w_full().my(tk.r(0.25)).fill(tk.border)
}

fn row_menu(app: &App, tk: &Tk, id: &str, layer: &mut Vec<El>) {
    let Some(r) = app.txs.rows.iter().find(|r| r.id == id) else {
        return;
    };
    let flow = r.display_flow(&app.txs.candidates);
    let loan = app.txs.loans.get(&r.id).cloned();
    let copy_id = r.explorer_id.clone().unwrap_or_else(|| r.txn_id.clone());
    let (a, b, c) = (r.id.clone(), r.id.clone(), r.id.clone());
    let mut p = crate::ui::popup::Popup::menu(format!("txs-rowmenu-{id}"), |s: &mut App| {
        s.txs.popup = None
    })
    .list_key("txs-rowmenu-list");
    let add = |p: &mut crate::ui::popup::Popup,
               key: &str,
               glyph: &'static rune::Icon,
               label: String,
               destructive: bool,
               on: Box<dyn Fn(El) -> El>| {
        p.item(
            on(item(tk, key.into(), glyph, label.clone(), destructive)),
            key.to_owned(),
            label,
            true,
            false,
        );
    };
    add(
        &mut p,
        "txs-menu-view",
        &I::EYE,
        t("transactions:table.row.viewDetails"),
        false,
        Box::new(move |e| {
            let a = a.clone();
            e.on_press(move |s: &mut App| open_detail(s, &a, "details"))
        }),
    );
    add(
        &mut p,
        "txs-menu-sof",
        &I::BADGE_CHECK,
        t("sourceFunds:origin.open"),
        false,
        Box::new({
            let id = id.to_owned();
            move |e| {
                let id = id.clone();
                e.on_press(move |s: &mut App| {
                    s.txs.popup = None;
                    crate::provenance::sof::trace_target(s, &id);
                })
            }
        }),
    );
    add(
        &mut p,
        "txs-menu-classify",
        &I::PENCIL,
        t("transactions:table.row.classify"),
        false,
        Box::new(move |e| {
            let b = b.clone();
            e.on_press(move |s: &mut App| open_detail(s, &b, "classify"))
        }),
    );
    add(
        &mut p,
        "txs-menu-copy",
        &I::COPY,
        t("transactions:table.row.copyId"),
        false,
        Box::new(move |e| {
            let copy_id = copy_id.clone();
            e.on_press(move |s: &mut App, tx: &mut Tx| {
                crate::settings::effects::copy(s, tx, copy_id.clone());
                s.txs.popup = None;
            })
        }),
    );
    if app.prefs.ai_features {
        let (id, date, held) = (r.id.clone(), r.date.clone(), r.quarantine_reason.is_some());
        add(
            &mut p,
            "txs-menu-ask",
            &I::SPARKLES,
            t("assistant:panel.askAbout"),
            false,
            Box::new(move |e| {
                let (id, date) = (id.clone(), date.clone());
                e.on_press(move |s: &mut App| {
                    s.txs.popup = None;
                    crate::assistant::ask_about(s, &id, Some(&date), held);
                })
            }),
        );
    }
    // (key, label key, target)
    let mut loans: Vec<(&str, &str, &'static str)> = Vec::new();
    let collateral = r.asset != "BTC"
        || crate::txdetail::collateral::eligible(
            app,
            &r.tx_type,
            r.internal,
            r.excluded,
            r.pair.is_some(),
            Some(r.status),
        );
    match (&loan, flow) {
        (Some(role), Flow::Outgoing) if role != "loan_principal_repaid" => loans.push((
            "txs-menu-loan-1",
            "changePrincipalRepaid",
            "principal-repaid",
        )),
        (Some(role), Flow::Incoming) if role != "loan_principal_received" => loans.push((
            "txs-menu-loan-1",
            "changePrincipalReceived",
            "principal-received",
        )),
        (None, Flow::Outgoing) => {
            loans.push(("txs-menu-loan-1", "markPrincipalRepaid", "principal-repaid"));
            if collateral {
                loans.push(("txs-menu-loan-2", "markCollateral", "collateral"));
            }
        }
        (None, Flow::Incoming) => {
            loans.push((
                "txs-menu-loan-1",
                "markPrincipalReceived",
                "principal-received",
            ));
            if collateral {
                loans.push(("txs-menu-loan-2", "markReturned", "returned"));
            }
        }
        _ => {}
    }
    if !loans.is_empty() || loan.is_some() {
        p.add(sep(tk));
    }
    for (key, label, target) in loans {
        let id = c.clone();
        let review = r.asset == "BTC" && matches!(target, "collateral" | "returned");
        add(
            &mut p,
            key,
            &I::COINS,
            t(&format!("transactions:table.row.collateral.{label}")),
            false,
            Box::new(move |e| {
                let id = id.clone();
                e.on_press(move |s: &mut App| {
                    if review {
                        open_detail(s, &id, "classify");
                        crate::txdetail::collateral::start(s);
                        return;
                    }
                    s.txs.popup = None;
                    s.send(
                        "ui.loans.mark",
                        json!({"txid": id, "as": target}),
                        "txs.loan_mark",
                    );
                })
            }),
        );
    }
    if loan.is_some() {
        let id = c.clone();
        add(
            &mut p,
            "txs-menu-unmark",
            &I::LINK_2_OFF,
            t("transactions:table.row.collateral.unmark"),
            false,
            Box::new(move |e| {
                let id = id.clone();
                e.on_press(move |s: &mut App| {
                    s.txs.popup = None;
                    s.send("ui.loans.unmark", json!({"txid": id}), "txs.loan_unmark");
                })
            }),
        );
    }
    if !r.excluded {
        let ex = c.clone();
        p.add(sep(tk));
        add(
            &mut p,
            "txs-menu-exclude",
            &I::X,
            t("transactions:table.row.exclude"),
            true,
            Box::new(move |e| {
                let ex = ex.clone();
                e.on_press(move |s: &mut App| {
                    s.txs.popup = None;
                    s.txs.confirm_exclude =
                        Some((ex.clone(), rune::TextEdit::new(""), s.expected_scope()));
                })
            }),
        );
    }
    let list = col()
        .min_w(240.0)
        .padding(4.0)
        .label(row_actions_label(app, r));
    p.mount(
        tk,
        layer,
        list,
        |l| {
            l.radius(tk.r(0.375))
                .fill(tk.popover)
                .border(1.0, tk.fg.alpha(0.10))
                .box_shadow(rune::Shadow {
                    y: 16.0,
                    blur: 40.0,
                    spread: -18.0,
                    color: Color::BLACK.alpha(if tk.dark { 0.8 } else { 0.55 }),
                    ..rune::Shadow::default()
                })
                .key("txs-rowmenu")
        },
        Placement::BottomEnd,
        4.0,
    );
}

// ---- Toolbar: chips, Filters, Expand ------------------------------------------------------

/// An applied filter: a `ui::filter_chip` whose X clears it.
fn chip(tk: &Tk, key: String, label: String, aria: String, clear: fn(&mut App)) -> El {
    crate::ui::filter_chip(tk, key, &label, aria).on_press(clear)
}

/// The active-filter chips ("Filters:" … "Clear all"), or None.
pub(super) fn chips(app: &App, tk: &Tk) -> Option<El> {
    let f = &app.txs.filters;
    if !f.any_chip() {
        return None;
    }
    let mut r = row()
        .gap(tk.r(0.5))
        .center_y()
        .flex_wrap()
        .min_w(0.0)
        .child(
            text(t("transactions:table.filters"))
                .font(tk.txs(400.0))
                .color(tk.muted_fg),
        );
    if let Some(c) = &f.chart {
        let label = c.label();
        r = r.child(chip(
            tk,
            "txs-chip-chart".into(),
            tr("transactions:table.chip.chartPrefix", &[("label", &label)]),
            tr("transactions:table.chip.clearChart", &[("label", &label)]),
            |a| {
                a.txs.filters.chart = None;
                changed(a);
            },
        ));
    }
    if let Some(q) = f.quick {
        r = r.child(chip(
            tk,
            "txs-chip-quick".into(),
            q.label(),
            tr(
                "transactions:table.chip.clearQuick",
                &[("label", &q.label())],
            ),
            |a| {
                a.txs.filters.quick = None;
                changed(a);
            },
        ));
    }
    if let Some(b) = &f.breakdown {
        r = r.child(chip(
            tk,
            "txs-chip-breakdown".into(),
            b.label(),
            tr(
                "transactions:table.chip.clearBreakdown",
                &[("label", &b.label())],
            ),
            |a| {
                a.txs.filters.breakdown = None;
                changed(a);
            },
        ));
    }
    if !f.txids.is_empty() {
        r = r.child(chip(
            tk,
            "txs-chip-txids".into(),
            tc("transactions:table.chip.transactionSet", f.txids.len(), &[]),
            t("transactions:table.chip.clearTransactionSet"),
            |a| {
                a.txs.filters.txids.clear();
                changed(a);
            },
        ));
    }
    if let Some(range) = &f.range {
        r = r.child(chip(
            tk,
            "txs-chip-range".into(),
            range.label(),
            t("transactions:table.chip.clearDateRange"),
            |a| {
                a.txs.filters.range = None;
                changed(a);
            },
        ));
    }
    if let Some(s) = f.status {
        r = r.child(chip(
            tk,
            "txs-chip-status".into(),
            s.label(),
            tr(
                "transactions:table.chip.clearStatus",
                &[("label", &s.label())],
            ),
            |a| {
                a.txs.filters.status = None;
                changed(a);
            },
        ));
    }
    if let Some(fl) = f.flow {
        r = r.child(chip(
            tk,
            "txs-chip-flow".into(),
            fl.label(),
            tr(
                "transactions:table.chip.clearFlow",
                &[("label", &fl.label())],
            ),
            |a| {
                a.txs.filters.flow = None;
                changed(a);
            },
        ));
    }
    if let Some(p) = &f.payment {
        r = r.child(chip(
            tk,
            "txs-chip-payment".into(),
            p.clone(),
            tr("transactions:table.chip.clearPayment", &[("label", p)]),
            |a| {
                a.txs.filters.payment = None;
                changed(a);
            },
        ));
    }
    if f.with_fees {
        r = r.child(chip(
            tk,
            "txs-chip-fees".into(),
            t("transactions:table.withFees"),
            t("transactions:table.chip.clearWithFees"),
            |a| {
                a.txs.filters.with_fees = false;
                changed(a);
            },
        ));
    }
    r = r.child(
        crate::ui::button::button(
            tk,
            "txs-clear-all",
            crate::ui::button::Variant::Link,
            crate::ui::button::Size::Xs,
            None,
            &t("transactions:table.clearAll"),
            true,
        )
        .on_press(|a: &mut App| {
            a.txs.filters.clear_all();
            changed(a);
        }),
    );
    Some(r)
}

fn check(key: &str, label: String, checked: bool, on: impl Fn(&mut App) + 'static) -> Entry {
    Entry::Check {
        key: key.to_owned(),
        label,
        checked,
        on: std::rc::Rc::new(on),
    }
}

fn status_entries(f: &Filters) -> Vec<Entry> {
    let mut e = vec![check(
        "txs-f-status-all",
        t("transactions:table.filter.allStatuses"),
        f.status.is_none(),
        |a| {
            a.txs.filters.status = None;
            changed(a);
        },
    )];
    for s in Status::ALL {
        e.push(check(
            &format!("txs-f-status-{}", s.label()),
            s.label(),
            f.status == Some(s),
            move |a| {
                a.txs.filters.status = Some(s);
                changed(a);
            },
        ));
    }
    e
}

fn flow_entries(f: &Filters) -> Vec<Entry> {
    let mut e = vec![check(
        "txs-f-flow-all",
        t("transactions:table.filter.allFlows"),
        f.flow.is_none(),
        |a| {
            a.txs.filters.flow = None;
            changed(a);
        },
    )];
    for fl in Flow::ALL {
        e.push(check(
            &format!("txs-f-flow-{}", fl.label()),
            fl.label(),
            f.flow == Some(fl),
            move |a| {
                a.txs.filters.flow = Some(fl);
                changed(a);
            },
        ));
    }
    e
}

fn network_entries(f: &Filters) -> Vec<Entry> {
    let mut e = vec![check(
        "txs-f-net-all",
        t("transactions:table.filter.allNetworks"),
        f.payment.is_none(),
        |a| {
            a.txs.filters.payment = None;
            changed(a);
        },
    )];
    for p in PAYMENTS.iter() {
        e.push(check(
            &format!("txs-f-net-{p}"),
            p.to_string(),
            f.payment.as_deref() == Some(*p),
            move |a| {
                a.txs.filters.payment = Some(p.to_string());
                changed(a);
            },
        ));
    }
    e
}

fn wallet_entries(app: &App, wallets: Vec<String>) -> Vec<Entry> {
    let f = &app.txs.filters;
    let mut e = vec![check(
        "txs-f-wallet-all",
        t("transactions:table.filter.allWallets"),
        f.leg_wallet().is_none(),
        |a| {
            if a.txs.filters.leg_wallet().is_some() {
                a.txs.filters.breakdown = None;
            }
            changed(a);
        },
    )];
    for w in wallets {
        let checked = f.leg_wallet() == Some(w.as_str());
        let key = w.clone();
        e.push(check(&format!("txs-f-wallet-{w}"), w, checked, move |a| {
            a.txs.filters.breakdown = Some(Breakdown {
                network: false,
                key: key.clone(),
                leg: true,
            });
            changed(a);
        }));
    }
    e
}

fn fee_entries(f: &Filters) -> Vec<Entry> {
    vec![
        check(
            "txs-f-fees-all",
            t("transactions:table.filter.allFees"),
            !f.with_fees,
            |a| {
                a.txs.filters.with_fees = false;
                changed(a);
            },
        ),
        check(
            "txs-f-fees-with",
            t("transactions:table.withFees"),
            f.with_fees,
            |a| {
                a.txs.filters.with_fees = true;
                changed(a);
            },
        ),
    ]
}

pub(super) fn filters_menu(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let f = &app.txs.filters;
    let timeline = app.txs.timeline.open && !app.txs.expanded;
    let period = if timeline {
        match app.txs.resolved() {
            Period::Year(y) => Some(y.to_string()),
            Period::Range(Range::All) | Period::Auto => None,
            Period::Range(r) => Some(r.label()),
        }
    } else {
        None
    };
    let mut label = t("transactions:table.filter.menuTrigger");
    let mut aria = t("transactions:table.filter.menuAria");
    if let Some(range) = &period {
        label.push_str(&format!(" · {range}"));
        aria.push_str(&format!(" · {range}"));
    }
    let n = f.active_count();
    let open = matches!(app.txs.popup, Some(Popup::Filters | Popup::FiltersSub(_)));
    // A secondary button with an icon; while filtered, the number of filters follows its label.
    let mut trigger = crate::ui::button::button(
        tk,
        "txs-filters",
        crate::ui::button::Variant::Outline,
        crate::ui::button::Size::Sm,
        Some(&I::SLIDERS_HORIZONTAL),
        &label,
        true,
    )
    .label(aria)
    .menu_trigger(open, |a: &mut App| {
        a.txs.popup = if matches!(a.txs.popup, Some(Popup::Filters | Popup::FiltersSub(_))) {
            None
        } else {
            Some(Popup::Filters)
        }
    });
    if n > 0 {
        trigger = trigger.child(crate::ui::count(tk, n, tk.txs(500.0)));
    }

    if open {
        let wallets = app.txs.wallet_options();
        let sub = match app.txs.popup {
            Some(Popup::FiltersSub(s)) => Some(s),
            _ => None,
        };
        let mut entries = vec![
            Entry::Sub {
                name: "status",
                label: t("transactions:table.filter.statusTrigger"),
                dot: f.status.is_some(),
                disabled: false,
                width: 180.0,
                max_h: None,
                entries: status_entries(f),
            },
            Entry::Sub {
                name: "flow",
                label: t("transactions:table.filter.flowTrigger"),
                dot: f.flow.is_some(),
                disabled: false,
                width: 190.0,
                max_h: None,
                entries: flow_entries(f),
            },
            Entry::Sub {
                name: "network",
                label: t("transactions:table.filter.networkTrigger"),
                dot: f.payment.is_some(),
                disabled: false,
                width: 200.0,
                max_h: None,
                entries: network_entries(f),
            },
            Entry::Sub {
                name: "wallet",
                label: t("transactions:table.filter.walletTrigger"),
                dot: f.leg_wallet().is_some(),
                disabled: wallets.is_empty(),
                width: 220.0,
                max_h: Some(320.0),
                entries: wallet_entries(app, wallets),
            },
            Entry::Sub {
                name: "fees",
                label: t("transactions:table.filter.feesTrigger"),
                dot: f.with_fees,
                disabled: false,
                width: 180.0,
                max_h: None,
                entries: fee_entries(f),
            },
        ];
        if timeline {
            entries.insert(
                0,
                Entry::Sub {
                    name: "period",
                    label: t("transactions:timeline.periods"),
                    dot: period.is_some(),
                    disabled: false,
                    width: tk.r(13.),
                    max_h: Some(tk.r(18.)),
                    entries: super::workbench::period_entries(&app.txs),
                },
            );
        }
        // `w-[220px]` content less its padding and border.
        super::menu::mount(
            tk,
            layer,
            "txs-filters-menu",
            "txs-filters",
            Placement::BottomEnd,
            220.0,
            None,
            sub,
            entries,
        );
    }
    trigger
}

/// Expand / Restore: a 2 rem ghost icon button in both modes (its text is `sr-only`).
fn expand_button(app: &App, tk: &Tk) -> El {
    let ex = app.txs.expanded;
    crate::ui::button::icon_button(
        tk,
        "txs-expand",
        crate::ui::button::Variant::Ghost,
        tk.r(2.0),
        if ex { &I::MINIMIZE_2 } else { &I::MAXIMIZE_2 },
        tk.r(1.0),
        if ex {
            t("transactions:table.expand.collapseAria")
        } else {
            t("transactions:table.expand.expandAria")
        },
    )
    .on_press(|a: &mut App, tx: &mut Tx| {
        // The dock and the table must change width together, just as on a panel toggle.
        tx.instant();
        a.txs.expanded = !a.txs.expanded;
        if !a.txs.expanded {
            super::timeline::restore_filter(a);
        }
        a.txs.popup = None;
        tx.scroll_to_instant("app-main", 0.0, 0.0);
        tx.scroll_to_instant("txs-scroll", 0.0, 0.0);
    })
}

/// The table's actions as the expanded period nav shows them: chips, Filters, Restore.
pub fn actions(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let mut r = row().gap(tk.r(0.5)).center_y().justify_end().min_w(0.0);
    if let Some(c) = chips(app, tk) {
        // Expanded: `mr-3 justify-end sm:mr-4`.
        r = r.child(c.justify_end().mr(tk.r(1.0)));
    }
    r.child(filters_menu(app, tk, layer))
        .child(expand_button(app, tk))
}

// ---- Header -------------------------------------------------------------------------------

/// A sortable column head. Stays its own control (a table header, `docs/buttons.md`): the
/// column's name at the header's text size with the sort arrow after it; pill corners and the
/// soft hover of the shared buttons.
fn sort_button(app: &App, tk: &Tk, key: SortKey) -> El {
    let cur = app
        .txs
        .filters
        .sort
        .filter(|(k, _)| *k == key)
        .map(|(_, d)| d);
    let (label, aria) = match (key, cur) {
        (SortKey::Date, None) => (
            t("transactions:table.column.transaction"),
            t("transactions:table.sort.dateInactive"),
        ),
        (SortKey::Date, Some(Dir::Asc)) => (
            t("transactions:table.column.transaction"),
            t("transactions:table.sort.dateAscending"),
        ),
        (SortKey::Date, Some(Dir::Desc)) => (
            t("transactions:table.column.transaction"),
            t("transactions:table.sort.dateDescending"),
        ),
        (SortKey::Amount, None) => (
            t("transactions:table.column.amount"),
            t("transactions:table.sort.amountInactive"),
        ),
        (SortKey::Amount, Some(Dir::Desc)) => (
            t("transactions:table.column.amount"),
            t("transactions:table.sort.amountDescending"),
        ),
        (SortKey::Amount, Some(Dir::Asc)) => (
            t("transactions:table.column.amount"),
            t("transactions:table.sort.amountAscending"),
        ),
    };
    let glyph = match cur {
        None => &I::ARROW_UP_DOWN,
        Some(Dir::Asc) => &I::ARROW_UP,
        Some(Dir::Desc) => &I::ARROW_DOWN,
    };
    let color = if cur.is_some() { tk.fg } else { tk.muted_fg };
    // `inline-flex h-7 items-center gap-1 rounded-md px-1.5 hover:bg-muted`.
    row()
        .key(format!(
            "txs-sort-{}",
            if key == SortKey::Date {
                "date"
            } else {
                "amount"
            }
        ))
        .h(tk.r(1.75))
        .px(tk.r(0.375))
        .gap(tk.r(0.25))
        .center_y()
        .radius(tk.r(1.75) / 2.0)
        .hover(crate::ui::button::soft_fill(tk))
        .role("button")
        .label(aria.clone())
        .help(aria)
        .focusable(true)
        .on_press(move |a: &mut App| {
            let cur = a
                .txs
                .filters
                .sort
                .filter(|(k, _)| *k == key)
                .map(|(_, d)| d);
            a.txs.filters.sort = match (key, cur) {
                // Date: none → asc → desc → asc …, never clears.
                (SortKey::Date, Some(Dir::Asc)) => Some((key, Dir::Desc)),
                (SortKey::Date, _) => Some((key, Dir::Asc)),
                // Amount: none → desc → asc → none.
                (SortKey::Amount, None) => Some((key, Dir::Desc)),
                (SortKey::Amount, Some(Dir::Desc)) => Some((key, Dir::Asc)),
                (SortKey::Amount, Some(Dir::Asc)) => None,
            };
            a.txs.scroll_top = true;
            changed(a);
        })
        .min_w(0.)
        .shrink()
        .child(
            text(label)
                .font(tk.tsm(500.0))
                .color(color)
                .truncate()
                .min_w(0.),
        )
        .child(ic(glyph, tk.r(0.875), color))
}

fn header_filter(app: &App, tk: &Tk, layer: &mut Vec<El>, status: bool) -> El {
    let f = &app.txs.filters;
    let (popup, label, aria, active, entries) = if status {
        (
            Popup::StatusHeader,
            t("transactions:table.column.status"),
            t("transactions:table.filter.statusAria"),
            f.status.is_some(),
            status_entries(f),
        )
    } else {
        (
            Popup::NetworkHeader,
            t("transactions:table.column.network"),
            t("transactions:table.filter.paymentAria"),
            f.payment.is_some(),
            network_entries(f),
        )
    };
    let open = app.txs.popup.as_ref() == Some(&popup);
    let color = if active { tk.fg } else { tk.muted_fg };
    let p2 = popup.clone();
    let mut trigger = row()
        .key(if status {
            "txs-head-status"
        } else {
            "txs-head-network"
        })
        .h(tk.r(1.75))
        .px(tk.r(0.375))
        .gap(tk.r(0.25))
        .center_y()
        .radius(tk.r(1.75) / 2.0)
        .hover(crate::ui::button::soft_fill(tk))
        .role("button")
        .label(aria.clone())
        .help(aria)
        .focusable(true)
        .menu_trigger(open, move |a: &mut App| {
            a.txs.popup = if a.txs.popup.as_ref() == Some(&p2) {
                None
            } else {
                Some(p2.clone())
            }
        })
        // Even a sub-point resize can remove the anchor without firing on_layout.
        .on_unmount(move |a: &mut App, _| {
            if a.txs.popup.as_ref() == Some(&popup) {
                a.txs.popup = None;
            }
        })
        .child(text(label).font(tk.tsm(500.0)).color(color))
        .child(ic(&I::SLIDERS_HORIZONTAL, tk.r(0.875), color));
    if active {
        trigger = trigger.child(crate::ui::dot(tk.r(0.375), tk.primary));
    }
    if open {
        let w = if status { 180.0 } else { 200.0 };
        super::menu::mount(
            tk,
            layer,
            if status {
                "txs-head-status-menu"
            } else {
                "txs-head-network-menu"
            },
            if status {
                "txs-head-status"
            } else {
                "txs-head-network"
            },
            Placement::BottomEnd,
            w,
            None,
            None,
            entries,
        );
    }
    trigger
}

/// The sticky header row: `h-10 bg-muted/50 border-b`, `TableHead` = `px-2 align-middle
/// text-sm font-medium text-muted-foreground`.
fn header(app: &App, tk: &Tk, layer: &mut Vec<El>, c: Cols) -> El {
    // Keep each filter's parent stable as earlier columns appear or disappear.
    let th = |key: &'static str, w: Option<f32>, child: El| {
        let r = row()
            .key(key)
            .h(tk.r(2.5))
            .px(tk.r(0.5))
            .center_y()
            .min_w(0.0)
            .child(child);
        match w {
            Some(w) => r.w(sc(tk, w)),
            None => r.grow(1.0).w(0.),
        }
    };
    let plain = |k: &str| text(t(k)).font(tk.tsm(500.0)).color(tk.muted_fg);
    let mut r = row()
        .w_full()
        .fill(tk.muted.alpha(0.5))
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        .role("row")
        .child(th("txs-th-lead", None, sort_button(app, tk, SortKey::Date)))
        .child(th(
            "txs-th-amount",
            Some(W_AMOUNT),
            row()
                .w_full()
                .justify_end()
                .child(sort_button(app, tk, SortKey::Amount)),
        ));
    if c.accounting {
        r = r.child(th(
            "txs-th-accounting",
            Some(W_ACCOUNTING),
            plain("transactions:table.column.accounting"),
        ));
    }
    if c.pricing {
        r = r.child(th(
            "txs-th-pricing",
            Some(W_PRICING),
            plain("transactions:table.column.pricing"),
        ));
    }
    if c.network {
        r = r.child(th(
            "txs-th-network",
            Some(W_NETWORK),
            header_filter(app, tk, layer, false),
        ));
    }
    if c.stacked {
        r
    } else {
        r.child(th(
            "txs-th-status",
            Some(W_STATUS),
            header_filter(app, tk, layer, true),
        ))
        .child(th("txs-th-actions", Some(W_ACTIONS), el()))
    }
}

// ---- Card ---------------------------------------------------------------------------------

pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    let ui = &app.txs;
    let win_h = cx
        .layout_size("sh-root")
        .map(|[_, h]| h)
        .filter(|h| *h > 0.0)
        .unwrap_or(if app.shell.window_h > 0.0 {
            app.shell.window_h
        } else {
            900.0
        });
    // The web sizes the card to max(80 % of the window, what fits under it); expanded, to the
    // dashboard's bottom less 8 pt.
    let card_h = if ui.expanded {
        // Title bar 40 + panel 1, the nav, the page gap; the card stops the page padding plus
        // 5.8 pt above the window's bottom edge (the shell's bottom gutter).
        let top = 41.0
            + cx.layout_size("transactions-period-nav")
                .map(|[_, h]| h)
                .unwrap_or(tk.page_pad() + tk.r(2.25))
            + tk.section_gap();
        (win_h - top - 5.8 - tk.page_pad()).max((win_h * 0.8).floor() - 160.0)
    } else {
        (win_h * 0.8).floor()
    };
    let inset = if ui.expanded { 0.0 } else { tk.card_pad() };
    let mut card = if ui.expanded {
        col()
    } else {
        surface(tk).padding(1.0).clip_rounded(tk.r(0.75))
    }
    .key("transactions-table")
    .w_full()
    .h(card_h)
    .busy(ui.refreshing);
    if !ui.expanded {
        // `flex gap-2`: the `text-base font-medium` title and the chips; then the actions.
        let mut left = row()
            .gap(tk.r(0.5))
            .center_y()
            .min_w(0.0)
            .grow(1.0)
            .flex_wrap()
            .child(
                text(t("transactions:table.title"))
                    .font(tk.tbase(500.0))
                    .color(tk.fg),
            );
        if let Some(c) = chips(app, tk) {
            left = left.child(c);
        }
        // `sm:flex-row sm:items-center sm:gap-4 sm:px-6 sm:py-3.5`.
        let toolbar = row()
            .key("txs-toolbar")
            .w_full()
            .px(tk.card_pad())
            .py(tk.r(0.875))
            .gap(tk.r(1.0))
            .center_y()
            .on_double_press(|a: &mut App, tx: &mut Tx| {
                tx.instant();
                a.txs.expanded = true;
                tx.scroll_to_instant("app-main", 0.0, 0.0);
            })
            .child(left)
            .child(
                row()
                    .gap(tk.r(0.5))
                    .center_y()
                    .child(filters_menu(app, tk, layer))
                    .child(expand_button(app, tk)),
            );
        card = card.child(toolbar);
    }

    let tk2 = tk.clone();
    // Only the scroll viewport reflects the space left by the sidebar, dock and card.
    let width = crate::ui::table::viewport_w("txs-scroll").unwrap_or_else(|| {
        cx.layout_size("app-main")
            .map_or(app.shell.window_w, |[w, _]| w)
            - 2. * tk.page_pad()
    }) - 2. * inset;
    let mut c = cols(width, tk.rem / 16.);
    // The title shares its line only with the actions when stacked. The status and amount
    // wrap below it, so even a wide chat dock leaves both in view.
    let fixed = c.fixed();
    let min = if c.stacked {
        sc(tk, W_LEAD)
    } else {
        fixed + sc(tk, W_LEAD)
    };
    let (table_w, overflow) = crate::ui::table::fit(width, min);
    c.route_w = (table_w
        - fixed
        - 2.0 * tk.r(0.5)
        - tk.r(crate::ui::table::LEAD)
        - tk.r(crate::ui::table::LEAD_GAP))
    .floor()
    .max(0.0);
    // Keep the loading indicator outside the virtual list so a page only appends
    // keys. For an empty filtered page it is the one visible row, triggering load_more.
    let empty_loader = ui.filtered.is_empty() && ui.has_more;
    // Rune keeps measured heights by transaction ID, including offscreen rows.
    // A changed per-row baseline invalidates those measurements without losing
    // the scroll anchor. The uniform estimate alone only affects unvisited rows.
    // The wallet and date can wrap even when the same columns fit. Budget
    // up to one more metadata line as the leading cell approaches its minimum.
    // A version change alone only rescans the supplied heights in Rune.
    let wrap = (min - fixed) / (table_w - fixed);
    let baseline = if c.pricing { ROW_EST } else { ROW_EST_COMPACT };
    let mut row_height = sc(tk, baseline) + tk.r(1.125) * wrap;
    if c.stacked {
        row_height += tk.r(3.0); // Amount and status below the title, plus bottom inset.
        if table_w < sc(tk, W_STATUS + W_AMOUNT) + tk.r(1.5) {
            row_height += tk.r(3.0); // Two insets and the gap no longer fit on one line.
        }
    }
    let rows = col()
        .key("txs-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            ui.filtered.len() + usize::from(empty_loader),
            row_height,
            |s: &App, i| match s.txs.filtered.get(i) {
                Some(&ri) => Cow::Borrowed(s.txs.rows[ri].id.as_str()),
                None => Cow::Borrowed("txs-loader"),
            },
            move |s: &App, i| row_el(s, &tk2, i, c),
        )
        .virtual_rows_version((ui.order_version, empty_loader))
        .virtual_row_heights(move |_: &App, _| row_height)
        .virtual_row_heights_version(row_height.to_bits())
        .virtual_rows_append_only()
        // Rows have many text runs. Keep half a viewport prebuilt on each side.
        .virtual_overscan(0.5, 0.25)
        .role("grid")
        .label(t("transactions:table.title"))
        .focus_group()
        .on_visible_rows(|s: &mut App, r: std::ops::Range<usize>| {
            s.txs.visible_end = Some(r.end);
            if r.end + 8 >= s.txs.filtered.len() && s.txs.has_more && !s.txs.loading_more {
                load_more(s);
                return true;
            }
            false
        });
    let body: El = if ui.filtered.is_empty() && !ui.has_more {
        let msg = if ui.refreshing {
            t("transactions:table.virtual.refreshing")
        } else {
            t("transactions:table.empty")
        };
        crate::ui::table::empty_text(tk, msg)
    } else {
        rows
    };
    // The sticky header scrolls horizontally with the rows on either surface.
    let head = row()
        .w_full()
        .fill(if ui.expanded { tk.background } else { tk.card })
        .sticky_top(0.0)
        .child(header(app, tk, layer, c));
    let mut scroll = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(inset)
        .pb(if ui.expanded { 0.0 } else { tk.r(1.0) })
        // `tabIndex={0}`: the region is a Tab stop on the web.
        .focusable(true)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .opacity(if ui.refreshing { 0.6 } else { 1.0 });
    // The horizontal axis only while the table is wider than the card: a two-axis viewport
    // costs the scroll about 0.5 ms (p95) per frame even when it has nothing to move.
    let mut table = col().child(head).child(body);
    if ui.has_more && !empty_loader {
        table = table.child(row_el(app, tk, ui.filtered.len(), c));
    }
    scroll = if overflow {
        scroll.scroll_xy().child(table.w(table_w))
    } else {
        scroll.child(table.w_full())
    };
    let scroll = crate::ui::table::region(
        scroll,
        "txs-scroll",
        t("transactions:table.virtual.scrollRegion"),
        overflow,
        true,
    );
    card = card.child(scroll);
    // Footer.
    let n = ui.filtered.len();
    // One line (an owner request; the web stacks a count and a `text-xs` hint): the count, and while
    // more pages exist, that they load on scroll.
    let line = if ui.refreshing {
        t("transactions:table.virtual.refreshing")
    } else if ui.has_more && ui.loading_more {
        tc("transactions:table.virtual.loadingMoreInline", n, &[])
    } else if ui.has_more {
        tc("transactions:table.virtual.loadedInline", n, &[])
    } else {
        tc("transactions:table.virtual.complete", n, &[])
    };
    let footer = row()
        .w_full()
        .px(inset)
        .py(tk.r(0.5))
        .center_y()
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
        .border_layout()
        .role("status")
        .child(text(line).font(tk.txs(400.0)).color(tk.muted_fg).truncate());
    card = card.child(footer);
    if let Some(Popup::RowMenu(id)) = &ui.popup {
        row_menu(app, tk, id, layer);
    }
    card
}

/// The "Exclude this transaction" confirmation (the web uses the native `confirm`).
pub fn confirm_dialog(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    let Some((_, edit, _)) = &app.txs.confirm_exclude else {
        return;
    };
    let close = |s: &mut App| s.txs.confirm_exclude = None;
    let confirm = |s: &mut App| {
        if let Some((id, edit, scope)) = s.txs.confirm_exclude.take()
            && !s.locked
            && s.expected_scope() == scope
        {
            let mut args = json!({"transaction": id, "excluded": true, "expected_scope": scope});
            crate::txdetail::exclusion::add_reason(&mut args, &edit);
            s.send("ui.transactions.metadata.update", args, "txs.exclude");
        }
    };
    let dialog = col()
        .key("txs-confirm")
        .w(420.0)
        .padding(tk.r(1.25))
        .gap(tk.r(1.0))
        .radius(tk.r(0.75))
        .fill(tk.popover)
        .border(1.0, tk.border)
        .role("alertdialog")
        .label(t("transactions:table.row.exclude"))
        .modal(true, close)
        .on_press(|_s: &mut App| {})
        .child(
            text(t("transactions:table.row.exclude"))
                .font(tk.tbase(600.0))
                .color(tk.fg),
        )
        .child(
            text(t("transactions:table.row.excludeConfirm"))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .wrap()
                .w_full(),
        )
        .child(crate::txdetail::exclusion::reason_input(
            tk,
            edit,
            app.prefs.hide_sensitive(),
            false,
            "txs-reason",
            |s| &mut s.txs.confirm_exclude.as_mut().unwrap().1,
            confirm,
        ))
        .child(
            row()
                .w_full()
                .justify_end()
                .gap(tk.r(0.5))
                .child(
                    crate::ui::outline_button(
                        tk,
                        "txs-confirm-cancel",
                        None,
                        &t("common:actions.cancel"),
                    )
                    .autofocus()
                    .on_press(close),
                )
                .child(
                    crate::ui::button::button(
                        tk,
                        "txs-confirm-ok",
                        crate::ui::button::Variant::Destructive,
                        crate::ui::button::Size::Sm,
                        None,
                        &t("common:actions.confirm"),
                        true,
                    )
                    .on_press(confirm),
                ),
        );
    layer.push(
        row()
            .key("txs-confirm-wrap")
            .label(t("common:actions.cancel"))
            .pin(
                Some(0.0),
                Some(crate::shell::window_top_inset()),
                Some(0.0),
                Some(0.0),
            )
            .center()
            .fill(crate::shell::dialog_wash(tk))
            .on_press(close)
            .child(dialog),
    );
}

#[test]
fn confirming_exclusion_keeps_the_reason_private_and_requires_the_original_book() {
    let size = (960., 640.);
    let spec = rune::AppSpec::new("exclude", size, crate::app::tests::quiet_app, |app, _| {
        let mut layer = vec![];
        confirm_dialog(app, &app.tk(), &mut layer);
        rune_kit::root(col().w_full().h_full(), layer)
    });
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    rt.state.prefs.privacy = crate::app::Privacy::HideAll;
    let current = rt.state.expected_scope();
    for book in [json!({"profile_id":"other"}), current.clone()] {
        rt.state.txs.confirm_exclude =
            Some(("row".into(), rune::TextEdit::new(" private reason "), book));
        rt.frame(1. / 60.);
        assert!(
            !rt.accessibility_json()
                .to_string()
                .contains("private reason")
        );
        assert!(rt.state.sent.is_empty());
        rt.click("txs-confirm-ok");
        rt.frame(1. / 60.);
        assert!(rt.state.txs.confirm_exclude.is_none());
    }
    assert_eq!(rt.state.sent.len(), 1);
    let (kind, args) = &rt.state.sent[0];
    assert_eq!(kind, "ui.transactions.metadata.update");
    assert_eq!(args["transaction"], "row");
    assert_eq!(args["excluded"], true);
    assert_eq!(args["reason"], "private reason");
    assert_eq!(args["expected_scope"], current);
}

pub(crate) fn flow_tile(tk: &Tk, flow: Flow) -> El {
    let fc = flow_chip(tk, flow);
    let glyph = match flow {
        Flow::Incoming => &I::ARROW_DOWN_RIGHT,
        Flow::Outgoing => &I::ARROW_UP_RIGHT,
        _ => &I::ARROW_LEFT_RIGHT,
    };
    // The table kit's leading slot: the direction glyph on its tinted 1.5 rem tile.
    let lead = crate::ui::table::LEAD;
    row()
        .size(tk.r(lead), tk.r(lead))
        .center()
        .radius(tk.r(0.375))
        .fill(fc.bg)
        .border(1.0, fc.ring)
        .border_layout()
        .a11y_hidden()
        .child(ic(glyph, tk.r(0.875), fc.fg))
}

#[test]
fn subpoint_column_changes_dismiss_only_the_unmounted_header_filter() {
    let size = (1400., 700.);
    let mut rt = rune::App::new(rune::AppSpec::new(
        "transaction-headers",
        size,
        crate::app::tests::quiet_app,
        |app: &App, _| {
            let tk = Tk::new(true, 1.);
            let mut layer = vec![];
            let c = cols(app.shell.window_w, 1.);
            col()
                .w_full()
                .child(header(app, &tk, &mut layer, c))
                .children(layer)
        },
    ))
    .headless_runtime(size, rune::Env::new(true, 1.));
    let status = W_LEAD + W_AMOUNT + W_STATUS + W_ACTIONS;
    let network = status + W_ACCOUNTING + W_PRICING + W_NETWORK;
    for (width, popup, key) in [
        (network, Popup::NetworkHeader, "txs-head-network"),
        (status, Popup::StatusHeader, "txs-head-status"),
    ] {
        rt.update(|a, _| a.shell.window_w = width);
        rt.frame(1. / 60.);
        rt.click(key);
        rt.frame(1. / 60.);
        assert_eq!(rt.state.txs.popup, Some(popup));
        rt.update(|a, _| a.shell.window_w = width - 0.25);
        rt.frame(1. / 60.);
        assert!(rt.find(key).is_none());
        assert!(rt.state.txs.popup.is_none());
        rt.update(|a, _| a.shell.window_w = width);
        rt.frame(1. / 60.);
        assert!(rt.find(key).is_some());
        assert!(rt.state.txs.popup.is_none());
    }
    rt.update(|a, _| a.shell.window_w = network);
    rt.frame(1. / 60.);
    rt.click("txs-head-status");
    rt.frame(1. / 60.);
    assert_eq!(rt.state.txs.popup, Some(Popup::StatusHeader));
    rt.update(|a, _| a.shell.window_w = network - 0.25);
    rt.frame(1. / 60.);
    assert!(rt.find("txs-head-network").is_none());
    assert!(rt.find("txs-head-status").is_some());
    assert_eq!(rt.state.txs.popup, Some(Popup::StatusHeader));
}

#[test]
fn a_row_names_its_own_coin_and_never_calls_it_bitcoin() {
    let size = (1800.0, 900.0);
    let mut rt = rune::App::new(rune::AppSpec::new(
        "transaction-coins",
        size,
        crate::app::tests::quiet_app,
        |app: &App, cx| {
            let mut layer = vec![];
            let list = view(app, cx, &Tk::new(true, 1.0), &mut layer);
            col().w_full().child(list).children(layer)
        },
    ))
    .headless_runtime(size, rune::Env::new(true, 1.0));
    rt.state.txs.rows = vec![
        Row::parse(&json!({"id":"eth","asset":"ETH","amountSat":7100000,"eur":200})),
        Row::parse(
            &json!({"id":"swap","type":"Swap","asset":"USDT","amountSat":-210000000000_i64,
            "pair":{"type":"swap","outWallet":"A","outAsset":"USDT","inWallet":"B","inAsset":"ETH"}}),
        ),
    ];
    rt.state.txs.filtered = vec![0, 1];
    rt.state.txs.list = super::ListState::Ready;
    for currency in [Currency::Btc, Currency::Fiat] {
        rt.update(|a, _| a.prefs.currency = currency);
        rt.frame(1.0 / 60.0);
        let elements = rt.elements();
        let shown = |part: &str| {
            let mut texts = elements.iter().filter_map(|e| e.text.as_deref());
            texts.any(|text| text.contains(part))
        };
        assert!(shown("0.071 ETH") && shown("2100 USDT"), "{currency:?}");
        assert!(!shown("₿"), "{currency:?}");
    }
}

#[test]
fn hidden_transaction_amounts_never_reach_text_or_accessible_controls() {
    use crate::app::Privacy;
    let size = (1800.0, 1200.0);
    let mut rt = rune::App::new(rune::AppSpec::new(
        "transaction-privacy",
        size,
        crate::app::tests::quiet_app,
        |app: &App, cx| {
            let tk = Tk::new(true, 1.0);
            let mut layer = vec![];
            col()
                .w_full()
                .child(super::workbench::view(app, cx, &tk, &mut layer))
                .child(view(app, cx, &tk, &mut layer))
                .children(layer)
        },
    ))
    .headless_runtime(size, rune::Env::new(true, 1.0));
    rt.state.txs.dash = Some(super::Dash {
        summary: json!({"incoming":{"count":1,"btc":30.91130771,"eur":987.65}}),
        ..Default::default()
    });
    rt.state.txs.rows = vec![
        Row::parse(
            &json!({"id":"income","externalId":"private-external-id","amountSat":12000,
                "eur":432.15,"counter":"Sensitive merchant"}),
        ),
        Row::parse(&json!({
            "id":"swap","type":"Swap","amountSat":2400000,"eur":682.17,
            "pair":{"type":"swap","outWallet":"Sensitive source","inWallet":"Sensitive target"}
        })),
    ];
    rt.state.txs.filtered = vec![0, 1];
    rt.state.txs.list = super::ListState::Ready;
    for currency in [Currency::Btc, Currency::Fiat] {
        let values = if currency == Currency::Btc {
            ["30.91130771", "0.00012000", "0.02400000"]
        } else {
            ["987,65", "432,15", "682,17"]
        };
        for privacy in [
            Privacy::Normal,
            Privacy::HideAmounts,
            Privacy::HideAll,
            Privacy::Normal,
        ] {
            rt.update(|a, _| {
                a.prefs.currency = currency;
                a.prefs.privacy = privacy;
            });
            rt.frame(1.0 / 60.0);
            let tree = rt.accessibility_json().to_string();
            let els = rt.elements();
            let visible = privacy == Privacy::Normal;
            assert_eq!(tree.contains("private-external-id"), visible);
            for value in values {
                assert_eq!(
                    tree.contains(value),
                    visible,
                    "accessibility {privacy:?} {value}"
                );
                assert_eq!(
                    els.iter()
                        .any(|e| e.text.as_deref().is_some_and(|s| s.contains(value))),
                    visible,
                    "paint {privacy:?} {value}"
                );
            }
            if !visible {
                assert!(tree.contains(&crate::ui::hidden_amount()));
                assert!(!tree.contains("Sensitive "));
                for value in ["0.00012000", "0.02400000", "432,15", "682,17"] {
                    assert!(!tree.contains(value));
                    assert!(
                        !els.iter()
                            .any(|e| e.text.as_deref().is_some_and(|s| s.contains(value)))
                    );
                }
                assert!(
                    crate::ui::oneline::probe::hovers(&els)
                        .iter()
                        .all(|h| !h.contains("Sensitive merchant"))
                );
            }
        }
    }
    // The open menu takes over the accessibility tree from the table.
    rt.click("txs-rowmenu-income");
    for privacy in [Privacy::Normal, Privacy::HideAmounts, Privacy::HideAll] {
        rt.update(|a, _| a.prefs.privacy = privacy);
        rt.frame(1. / 60.);
        assert!(rt.find("txs-menu-view").is_some());
        assert_eq!(
            rt.accessibility_json()
                .to_string()
                .contains("private-external-id"),
            privacy == Privacy::Normal
        );
    }
}
