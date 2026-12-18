//! The coin map, inside the summary card: the funded coins split by how their keys got out (one
//! bar and its legend, whose entries filter the list), the Taproot counting rule, then one square per
//! funded address grouped by wallet. A square's press opens its row in the list. Colours follow
//! the address's [`Risk`]; the bar's totals are the report's own summary fields. Nothing is red:
//! this is optional Q-day preparation, not an alarm.

use std::collections::BTreeMap;

use rune::{Color, El, col, el, row, text};
use serde_json::Value;

use super::{
    Risk, btc, is_open, middle, risk, row_id, select, set_taproot_hidden, toggle, toggle_filter,
};
use crate::app::App;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::sensitive;
use crate::ui::table::{self as tb, Tone};

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

fn msat(v: &Value, k: &str) -> Option<i128> {
    s(v, k)?.parse().ok()
}

fn hex(tk: &Tk, dark: &str, light: &str) -> Color {
    rune::color::hex(if tk.dark { dark } else { light }).unwrap_or(tk.fg)
}

/// The ink of a risk: amber for a key a spend revealed, violet for one the script type shows,
/// sky for reuse still hiding its key, emerald for funded and unexposed, muted when empty.
pub fn ink(tk: &Tk, r: Risk) -> Color {
    match r {
        Risk::Revealed => tb::tone(tk, Tone::Warning).1,
        Risk::ByType => hex(tk, "#a78bfa", "#6d28d9"),
        Risk::ReusedHidden => hex(tk, "#38bdf8", "#0369a1"),
        Risk::Safe => hex(tk, "#34d399", "#047857"),
        Risk::EmptyReused => tk.muted_fg.alpha(0.45),
        Risk::EmptyClean => tk.muted_fg.alpha(0.6),
    }
}

pub fn risk_label(r: Risk) -> String {
    t(&format!("keyExposure:map.risk.{}", r.code()))
}

/// A legend swatch: filled, or an outline for an empty address used once (as its square).
pub fn swatch(tk: &Tk, r: Risk, size: f32) -> El {
    let c = el().size(size, size).min_w(size).radius(tk.r(0.1875));
    match r {
        Risk::EmptyClean => c.border(1.0, ink(tk, r)).border_layout(),
        _ => c.fill(ink(tk, r)),
    }
    .a11y_hidden()
}

/// The funded coins as one bar, a segment per funded kind (at least a sliver when non-zero).
fn bar(tk: &Tk, parts: &[(Risk, i128, u64)]) -> El {
    let total: i128 = parts.iter().map(|p| p.1).sum();
    let h = tk.r(0.75);
    row()
        .key("ke-map-bar")
        .w_full()
        .h(h)
        .gap(2.0)
        .clip_rounded(h / 2.0)
        .a11y_hidden()
        .children(parts.iter().filter(|p| p.1 > 0).map(|&(r, m, _)| {
            el().w(0.0)
                .grow((m as f64 / total as f64) as f32)
                .min_w(tk.r(0.25))
                .h(h)
                .fill(ink(tk, r))
        }))
}

/// The bar's legend: per funded kind its total, address count and what to do about it. Each
/// entry with addresses narrows the list to its kind (a second press clears the filter).
fn legend(app: &App, tk: &Tk, parts: &[(Risk, Option<i128>, u64)], width: f32) -> El {
    let hide = app.prefs.hide_sensitive();
    // Wrap into even rows. Never shorten an amount to make the legend fit.
    let figure = crate::overview::grid::frame::figure(tk, 1.25);
    let mut min = parts
        .iter()
        .map(|p| rune::text::measure(&risk_label(p.0), &[], tk.txs(500.), None).0 + tk.r(2.25))
        .fold(tk.r(10.25), f32::max);
    if !hide {
        for amount in parts.iter().filter_map(|p| p.1) {
            let value = crate::custody::model::msat_btc(amount);
            min = min.max(rune::text::measure(&value, &[], figure, None).0 + tk.r(1.25));
        }
    }
    let gap = tk.r(0.25);
    let per = crate::overview::grid::stat::per_row(parts.len(), width, min, gap);
    let filter = app.provenance.key_exposure.filter;
    let entry = |&(r, m, count): &(Risk, Option<i128>, u64)| {
        // A kind holding an output of unknown amount has no total (`null`), never ₿0.
        let amount = m.map(crate::custody::model::msat_btc);
        let label = risk_label(r);
        let muted = count == 0;
        let on = filter == Some(r);
        let mut entry = col()
            .key(format!("ke-legend-{}", r.code()))
            .w(0.)
            .grow(1.)
            .min_w(0.)
            .px(tk.r(0.375))
            .py(tk.r(0.25))
            .gap(tk.r(0.25))
            .radius(tk.r(0.5))
            .border(1.0, if on { tk.ring } else { Color::TRANSPARENT })
            .border_layout()
            .opacity(if muted { 0.55 } else { 1.0 });
        if on {
            entry = entry.fill(tk.muted.alpha(0.6));
        }
        if !muted {
            let aria = if on {
                tr("keyExposure:filter.clear", &[("kind", &label)])
            } else {
                tr("keyExposure:filter.show", &[("kind", &label)])
            };
            let hint = t(&format!("keyExposure:map.hint.{}", r.code()));
            entry = entry
                .role("button")
                .label(aria)
                .description(hint.clone())
                .help(hint)
                .checked(on)
                .cursor(rune::Cursor::Pointer)
                .focusable(true)
                .hover(tk.muted.alpha(0.35))
                .focus_highlight(tk.muted.alpha(0.35))
                .on_press(move |a: &mut App| toggle_filter(a, r));
        }
        entry
            .child(
                row()
                    .gap(tk.r(0.5))
                    .center_y()
                    .child(swatch(tk, r, tk.r(0.625)))
                    .child(
                        text(label)
                            .font(tk.txs(500.0))
                            .color(tk.muted_fg)
                            .wrap()
                            .min_w(0.0),
                    ),
            )
            .child(match amount {
                Some(amount) => sensitive(
                    amount,
                    figure,
                    if muted { tk.muted_fg } else { tk.fg },
                    hide,
                )
                .single_line(),
                None => {
                    let unknown = t("keyExposure:amountUnknown");
                    text(unknown.clone())
                        .font(figure)
                        .color(tk.muted_fg)
                        .single_line()
                        .truncate()
                        .min_w(0.0)
                        .help_when_truncated(unknown)
                }
            })
            .child(
                text(tc("keyExposure:map.addresses", count as usize, &[]))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg)
                    .wrap()
                    .min_w(0.0),
            )
    };
    col()
        .key("ke-map-legend")
        .w_full()
        .gap(gap)
        .role("group")
        .label(t("keyExposure:map.barLabel"))
        .children(parts.chunks(per).map(|items| {
            row()
                .w_full()
                .gap(gap)
                .items_stretch()
                .children(items.iter().map(entry))
        }))
}

/// Both counting rules are visible so the alternative to the default is unambiguous.
fn taproot_choice(app: &App, tk: &Tk) -> El {
    let state = &app.provenance.key_exposure;
    let label = t("keyExposure:map.taproot.label");
    let hint = t("keyExposure:map.taproot.hint");
    let choice = |key: &str, name: &str, hidden: bool| {
        let selected = state.taproot_hidden == hidden;
        let item = crate::ui::segment(tk, key, t(name), selected)
            .description(hint.clone())
            .help(hint.clone())
            .disabled(state.loading);
        let item = if selected && tk.dark {
            item.fill(tk.fg.alpha(0.14))
        } else {
            item
        };
        if state.loading {
            item.opacity(0.6)
        } else {
            item.on_press(move |a: &mut App| set_taproot_hidden(a, hidden))
        }
    };
    let choices = crate::ui::segmented(
        tk,
        vec![
            choice(
                "ke-taproot-receive",
                "keyExposure:map.taproot.receive",
                false,
            ),
            choice("ke-taproot-spend", "keyExposure:map.taproot.spend", true),
        ],
    )
    .label(label.clone());
    row()
        .key("ke-taproot")
        .gap(tk.r(0.5))
        .center_y()
        .flex_wrap()
        .child(text(label).font(tk.txs(500.)).color(tk.muted_fg).help(hint))
        .child(choices)
}

/// One address as a square: its colour by risk, outlined when picked; the press opens its row.
/// `key` is positional: an address or script never becomes an element id.
fn cell(app: &App, tk: &Tk, a: &Value, hide: bool, el_key: String) -> El {
    let r = risk(a);
    let id = row_id(a);
    let picked = app.provenance.key_exposure.selected.as_deref() == Some(id.as_str());
    let shown = s(a, "address")
        .map(crate::ui::address::short)
        .unwrap_or_else(|| middle(s(a, "script_pubkey").unwrap_or(""), 14, 8));
    let label = match btc(a.get("funded_msat")).filter(|_| !hide) {
        Some(amount) if !matches!(r, Risk::EmptyReused | Risk::EmptyClean) => tr(
            "keyExposure:map.cell",
            &[
                ("address", &shown),
                ("risk", &risk_label(r)),
                ("amount", &amount),
            ],
        ),
        _ if hide => risk_label(r),
        _ => tr(
            "keyExposure:map.cellNoAmount",
            &[("address", &shown), ("risk", &risk_label(r))],
        ),
    };
    let size = tk.r(0.875);
    let key = id.clone();
    let mut c = el()
        .key(el_key)
        .size(size, size)
        .radius(tk.r(0.1875))
        .role("button")
        .label(label.clone())
        .help(label)
        .focusable(true)
        .on_press(move |a: &mut App| select(a, &key));
    c = match r {
        Risk::EmptyClean => c
            .border(1.0, ink(tk, r))
            .border_layout()
            .hover(tk.muted.alpha(0.8)),
        _ => c.fill(ink(tk, r)).hover(ink(tk, r).alpha(0.7)),
    };
    if picked {
        c = c.border(2.0, tk.fg).border_layout();
    }
    c.focus_highlight(tk.fg.alpha(0.35))
}

/// The squares a wallet shows before "+N more": about three lines at a common width, so a wallet
/// with thousands of funded addresses stays a short row (the list has them all).
const CELLS: usize = 120;

/// The funded addresses grouped by their first wallet (its id, label and addresses), most
/// funded wallet first; inside a wallet the most exposed kind first, then the larger amount,
/// so a capped row shows what matters.
fn by_wallet(p: &Value) -> Vec<(String, String, Vec<&Value>)> {
    let mut groups: BTreeMap<String, (String, i128, Vec<&Value>)> = BTreeMap::new();
    for a in p
        .get("addresses")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|a| risk(a).funded())
    {
        let w = a
            .get("wallets")
            .and_then(Value::as_array)
            .and_then(|v| v.first());
        let id = w.and_then(|w| s(w, "id")).unwrap_or("").to_owned();
        let label = w
            .and_then(|w| s(w, "label").map(str::to_owned))
            .or_else(|| w.and_then(|w| s(w, "id")).map(crate::format::compact_id))
            .unwrap_or_else(|| t("keyExposure:map.noWallet"));
        let g = groups.entry(id).or_insert_with(|| (label, 0, Vec::new()));
        g.1 += msat(a, "funded_msat").unwrap_or(0);
        g.2.push(a);
    }
    let mut out: Vec<_> = groups.into_iter().collect();
    out.sort_by(|a, b| b.1.1.cmp(&a.1.1).then_with(|| a.1.0.cmp(&b.1.0)));
    out.into_iter()
        .map(|(id, (l, _, mut v))| {
            v.sort_by_key(|a| {
                (
                    risk(a),
                    std::cmp::Reverse(msat(a, "funded_msat").unwrap_or(0)),
                )
            });
            (id, l, v)
        })
        .collect()
}

fn wallet_row(app: &App, tk: &Tk, i: usize, id: &str, label: String, addresses: &[&Value]) -> El {
    let hide = app.prefs.hide_sensitive();
    let more_key = format!("ke-wallet-{id}");
    let all = is_open(app, &more_key);
    let shown = if all {
        addresses.len()
    } else {
        addresses.len().min(CELLS)
    };
    let mut cells = row()
        .grow(1.0)
        .min_w(0.0)
        .flex_wrap()
        .gap(tk.r(0.1875))
        .center_y()
        .children(
            addresses[..shown]
                .iter()
                .enumerate()
                .map(|(j, a)| cell(app, tk, a, hide, format!("ke-cell-{i}-{j}"))),
        );
    if addresses.len() > CELLS {
        let label = if all {
            t("keyExposure:map.fewer")
        } else {
            tc("keyExposure:map.more", addresses.len() - CELLS, &[])
        };
        cells = cells.child(
            crate::txdetail::widgets::button(
                tk,
                format!("ke-map-more-{i}"),
                crate::txdetail::widgets::Variant::Ghost,
                crate::txdetail::widgets::Size::Xs,
                None,
                &label,
                true,
            )
            .on_press(move |a: &mut App| toggle(a, &more_key)),
        );
    }
    let mut name = row()
        .gap(tk.r(0.5))
        .center_y()
        .child(crate::ui::ic(&I::WALLET, tk.r(0.875), tk.muted_fg).a11y_hidden())
        .child(
            text(label.clone())
                .max_w(tk.r(10.))
                .font(tk.tsm(500.))
                .color(tk.fg)
                .single_line()
                .truncate()
                .min_w(0.)
                .help_when_truncated(label.clone()),
        );
    if crate::wallets::detail::exposure_target(app, id) {
        let wallet = id.to_owned();
        let action = tr("keyExposure:explorer.open", &[("wallet", &label)]);
        name = name
            .key(format!("ke-wallet-open-{i}"))
            .role("button")
            .label(action.clone())
            .help(action)
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .hover(tk.accent)
            .focus_highlight(tk.accent)
            .radius(tk.r(0.25))
            .child(crate::ui::ic(&I::CHEVRON_RIGHT, tk.r(0.85), tk.muted_fg).a11y_hidden())
            .on_press(move |a: &mut App| crate::wallets::detail::open_exposure(a, &wallet));
    }
    row()
        .key(format!("ke-map-wallet-{i}"))
        .w_full()
        .gap(tk.r(0.75))
        .center_y()
        .role("group")
        .label(label.clone())
        .child(name)
        .child(cells)
        .child(
            text(tc("keyExposure:map.addresses", addresses.len(), &[]))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .single_line(),
        )
}

/// The funded coins by kind: amount and count per kind, the bar and its legend (whose entries
/// filter the list), and the wallet map.
pub fn coins_card(app: &App, tk: &Tk, p: &Value, width: f32) -> El {
    let summary = p.get("summary").cloned().unwrap_or(Value::Null);
    let n = |k: &str| summary.get(k).and_then(Value::as_u64).unwrap_or(0);
    let parts: Vec<(Risk, Option<i128>, u64)> = Risk::FUNDED
        .iter()
        .map(|&(r, field)| {
            (
                r,
                msat(&summary, &format!("{field}_msat")),
                n(&format!("{field}_count")),
            )
        })
        .collect();
    // Funded by count: an address holding an output of unknown amount is funded too.
    let funded = parts.iter().any(|p| p.2 > 0);
    let title = t("keyExposure:map.barLabel");
    let inner = (width - 2. * tk.card_pad() - 2.).max(0.);
    let caption = crate::overview::grid::frame::caption(tk, &I::KEY_ROUND, &title);
    let controls = taproot_choice(app, tk);
    let head = if inner >= tk.r(35.) {
        row()
            .w_full()
            .center_y()
            .gap(tk.r(0.75))
            .child(caption.w(0.).grow(1.))
            .child(controls)
    } else {
        col().w_full().gap(tk.r(0.5)).child(caption).child(controls)
    };
    let mut card = crate::ui::surface(tk)
        .key("ke-summary")
        .w_full()
        .padding(tk.card_pad())
        .gap(tk.r(0.75))
        .role("region")
        .label(title)
        .child(head);
    card = if funded {
        let card = card.child(legend(app, tk, &parts, inner));
        // The bar shows shares: none while shares are hidden, and only over known totals.
        if app.prefs.hide_shares() || parts.iter().any(|p| p.2 > 0 && p.1.is_none()) {
            card
        } else {
            let known: Vec<(Risk, i128, u64)> = parts
                .iter()
                .map(|&(r, m, c)| (r, m.unwrap_or(0), c))
                .collect();
            card.child(bar(tk, &known))
        }
    } else {
        card.child(
            text(t("keyExposure:map.noFunds"))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .wrap(),
        )
    };
    card.children(wallet_map(app, tk, p))
}

/// One square per funded address, grouped by wallet; `None` when nothing is funded.
fn wallet_map(app: &App, tk: &Tk, p: &Value) -> Option<El> {
    let groups = by_wallet(p);
    if groups.is_empty() {
        return None;
    }
    let title = t("keyExposure:map.grid");
    let rows = col().key("ke-map-grid").w_full().gap(tk.r(0.75)).children(
        groups
            .into_iter()
            .enumerate()
            .map(|(i, (id, label, addresses))| wallet_row(app, tk, i, &id, label, &addresses)),
    );
    Some(
        col()
            .key("ke-map")
            .w_full()
            .pt(tk.r(0.75))
            .border_sides([1., 0., 0., 0.], tk.border)
            .role("region")
            .label(title)
            .child(rows),
    )
}
