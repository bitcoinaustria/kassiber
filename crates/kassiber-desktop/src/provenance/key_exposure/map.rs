//! The coin map, inside the summary card: the funded coins split by how their keys got out (one
//! bar and its legend, whose entries filter the list), the Taproot switch, then one square per
//! funded address grouped by wallet. A square's press opens its row in the list. Colours follow
//! the address's [`Risk`]; the bar's totals are the report's own summary fields. Nothing is red:
//! this is optional Q-day preparation, not an alarm.

use std::collections::BTreeMap;

use rune::{Color, El, col, el, row, text};
use serde_json::Value;

use super::{
    Risk, btc, is_open, middle, risk, row_id, select, toggle, toggle_filter, toggle_taproot,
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
fn legend(app: &App, tk: &Tk, parts: &[(Risk, Option<i128>, u64)], hide: bool) -> El {
    let filter = app.provenance.key_exposure.filter;
    row()
        .key("ke-map-legend")
        .w_full()
        .flex_wrap()
        .gap(tk.r(0.25))
        .role("group")
        .label(t("keyExposure:map.barLabel"))
        .children(parts.iter().map(|&(r, m, count)| {
            // A kind holding an output of unknown amount has no total (`null`), never ₿0.
            let amount = m.map(crate::custody::model::msat_btc);
            let label = risk_label(r);
            let muted = count == 0;
            let on = filter == Some(r);
            let mut entry = col()
                .key(format!("ke-legend-{}", r.code()))
                .w(0.0)
                .grow(1.0)
                .min_w(tk.r(10.0))
                .px(tk.r(0.625))
                .py(tk.r(0.5))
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
                entry = entry
                    .role("button")
                    .label(aria.clone())
                    .help(aria)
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
                                .single_line()
                                .truncate()
                                .min_w(0.0),
                        ),
                )
                .child(match amount {
                    Some(amount) => sensitive(
                        amount,
                        crate::overview::grid::frame::figure(tk, 1.375),
                        if muted { tk.muted_fg } else { tk.fg },
                        hide,
                    )
                    .single_line(),
                    None => {
                        let unknown = t("keyExposure:amountUnknown");
                        text(unknown.clone())
                            .font(crate::overview::grid::frame::figure(tk, 1.375))
                            .color(tk.muted_fg)
                            .single_line()
                            .truncate()
                            .min_w(0.0)
                            .help_when_truncated(unknown)
                    }
                })
                .child(
                    text(tr(
                        "keyExposure:map.entryNote",
                        &[
                            (
                                "addresses",
                                &tc("keyExposure:map.addresses", count as usize, &[]),
                            ),
                            ("hint", &t(&format!("keyExposure:map.hint.{}", r.code()))),
                        ],
                    ))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg)
                    .wrap()
                    .min_w(0.0),
                )
        }))
}

/// "Count Taproot keys as exposed" (on by default, as in Keyhole); pressing it reads again.
fn taproot_switch(app: &App, tk: &Tk) -> El {
    let s = &app.provenance.key_exposure;
    let on = !s.taproot_hidden;
    let label = t("keyExposure:map.taproot.label");
    let busy = s.loading;
    let sw = crate::ui::switch(tk, "ke-taproot-switch", on, &label)
        .description(t("keyExposure:map.taproot.hint"))
        .disabled(busy)
        .opacity(if busy { 0.5 } else { 1.0 });
    let sw = if busy {
        sw
    } else {
        sw.on_press(toggle_taproot)
    };
    row()
        .key("ke-taproot")
        .w_full()
        .pt(tk.r(1.0))
        .gap(tk.r(0.75))
        .items_start()
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
        .border_layout()
        .child(sw.mt(tk.r(0.125)))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(tk.r(0.125))
                .child(text(label).font(tk.tsm(500.0)).color(tk.fg).wrap())
                .child(
                    text(t("keyExposure:map.taproot.hint"))
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg)
                        .wrap()
                        .max_w(tk.r(52.0)),
                ),
        )
}

/// One address as a square: its colour by risk, outlined when picked; the press opens its row.
/// `key` is positional: an address or script never becomes an element id.
fn cell(app: &App, tk: &Tk, a: &Value, hide: bool, el_key: String) -> El {
    let r = risk(a);
    let id = row_id(a);
    let picked = app.provenance.key_exposure.selected.as_deref() == Some(id.as_str());
    let shown = middle(
        s(a, "address")
            .or_else(|| s(a, "script_pubkey"))
            .unwrap_or(""),
        14,
        8,
    );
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
        .mt(tk.r(0.1875))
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
    row()
        .key(format!("ke-map-wallet-{i}"))
        .w_full()
        .gap(tk.r(1.0))
        .items_start()
        .role("group")
        .label(label.clone())
        .child(
            col()
                .w(tk.r(10.0))
                .min_w(tk.r(10.0))
                .gap(tk.r(0.0625))
                .child(
                    text(label.clone())
                        .font(tk.tsm(500.0))
                        .color(tk.fg)
                        .single_line()
                        .truncate()
                        .min_w(0.0)
                        .help_when_truncated(label),
                )
                .child(
                    text(tc("keyExposure:map.addresses", addresses.len(), &[]))
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg)
                        .single_line(),
                ),
        )
        .child(cells)
}

/// A card's caption, as on the Overview tiles: a glyph and a small muted name, with an optional
/// note at the right.
pub fn caption(tk: &Tk, glyph: &'static rune::Icon, title: &str, right: Option<El>) -> El {
    let mut r = row().w_full().gap(tk.r(0.75)).center_y().child(
        crate::overview::grid::frame::caption(tk, glyph, title)
            .w(0.0)
            .grow(1.0),
    );
    if let Some(x) = right {
        r = r.child(x);
    }
    r
}

/// The funded coins by kind: amount and count per kind, the bar and its legend (whose entries
/// filter the list), and the Taproot switch.
pub fn coins_card(app: &App, tk: &Tk, p: &Value) -> El {
    let hide = app.prefs.hide_sensitive();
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
    let mut card = crate::ui::surface(tk)
        .key("ke-summary")
        .w_full()
        .padding(tk.card_pad())
        .gap(tk.r(1.0))
        .role("region")
        .label(title.clone())
        .child(caption(tk, &I::KEY_ROUND, &title, None));
    card = if funded {
        let card = card.child(legend(app, tk, &parts, hide));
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
    card.child(taproot_switch(app, tk))
}

/// One square per funded address, grouped by wallet; `None` when nothing is funded.
pub fn wallets_card(app: &App, tk: &Tk, p: &Value) -> Option<El> {
    let groups = by_wallet(p);
    if groups.is_empty() {
        return None;
    }
    let empty = p
        .get("addresses")
        .and_then(Value::as_array)
        .map_or(0, |v| v.iter().filter(|a| !risk(a).funded()).count());
    let note = (empty > 0).then(|| {
        text(tc("keyExposure:map.emptyLeftOut", empty, &[]))
            .font(tk.txs(400.0))
            .color(tk.muted_fg)
            .single_line()
    });
    let title = t("keyExposure:map.grid");
    let rows = col().key("ke-map-grid").w_full().gap(tk.r(0.75)).children(
        groups
            .into_iter()
            .enumerate()
            .map(|(i, (id, label, addresses))| wallet_row(app, tk, i, &id, label, &addresses)),
    );
    Some(
        crate::ui::surface(tk)
            .key("ke-map")
            .w_full()
            .padding(tk.card_pad())
            .gap(tk.r(1.0))
            .role("region")
            .label(title.clone())
            .child(caption(tk, &I::WALLET, &title, note))
            .child(rows),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn wallets_are_grouped_by_their_first_wallet_most_funded_first() {
        let a = |w: Option<&str>, funded: &str| {
            json!({"funded_msat": funded, "status": "clean", "funded_output_count": 1,
                   "wallets": w.map(|w| vec![json!({"id": w, "label": w.to_uppercase()})])
                       .unwrap_or_default()})
        };
        let mut empty = a(Some("c"), "0");
        empty["status"] = json!("reused");
        let p = json!({"addresses": [
            a(Some("a"), "5"), a(Some("b"), "100"), a(Some("a"), "10"), a(None, "0"), empty,
        ]});
        let groups: Vec<(String, usize)> = by_wallet(&p)
            .into_iter()
            .map(|(_, l, v)| (l, v.len()))
            .collect();
        assert_eq!(groups[0], ("B".into(), 1));
        assert_eq!(groups[1], ("A".into(), 2));
        assert_eq!(groups[2].1, 1);
        assert_ne!(groups[2].0, "keyExposure:map.noWallet");
        // The empty address's wallet has no funded square, so no row.
        assert_eq!(groups.len(), 3);
    }

    /// Inside a wallet the most exposed kind comes first, then the larger amount, so the
    /// squares shown before "+N more" are the ones worth acting on.
    #[test]
    fn a_wallet_lists_the_most_exposed_then_the_largest_first() {
        let a = |status: &str, exposure: &str, funded: &str| {
            json!({"funded_msat": funded, "status": status, "exposure": exposure,
                   "funded_output_count": 1, "address": format!("{status}{funded}"),
                   "wallets": [{"id": "w", "label": "W"}]})
        };
        let p = json!({"addresses": [
            a("clean", "hidden", "900"), a("in_danger", "spent", "5"),
            a("reused_funded", "hidden", "7"), a("in_danger", "spent", "50"),
        ]});
        let order: Vec<&str> = by_wallet(&p)[0]
            .2
            .iter()
            .map(|a| a["address"].as_str().unwrap())
            .collect();
        assert_eq!(
            order,
            ["in_danger50", "in_danger5", "reused_funded7", "clean900"]
        );
    }
}
