//! The rows as Kassiber will write them, in the look of the Transactions tables.

use rune::{El, col, row, text};

use super::model::{self, Booked};
use super::view::{heading, reason};
use super::{st, stm};
use crate::app::App;
use crate::i18n::{has, t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{self, Size, Variant};
use crate::ui::table as tb;
use crate::ui::{ic, sensitive};
use crate::wallets::detail::txs::{amount_ink, amount_text, flow_tile};

/// A booked row as the Transactions tables write it.
struct Line {
    date: String,
    kind: String,
    flow: &'static str,
    amount: String,
    total: String,
    fee: String,
    why: Option<String>,
}

fn money(value: Option<&str>, currency: Option<&str>) -> String {
    let (Some(value), Some(currency)) = (value, currency) else {
        return String::new();
    };
    match value.parse::<f64>() {
        Ok(v) if v != 0. => crate::format::fiat(v.abs(), currency),
        Ok(_) => String::new(),
        Err(_) => format!("{value} {currency}"),
    }
}

impl Line {
    /// `written` is the row's date cell.
    fn of(b: &Booked, written: &str) -> Line {
        let asset = b.asset.as_deref().unwrap_or("BTC");
        let coins = |raw: &str| {
            let units = crate::custody::components::model::decimal_btc_to_msat(
                raw.trim_start_matches(['-', '+']),
            );
            // The daemon sends whole coins, whatever unit the file counts in.
            (units, model::coin(asset).unwrap_or(asset))
        };
        let flow = match b.direction.as_deref() {
            Some("inbound" | "in" | "incoming") => "incoming",
            Some("outbound" | "out" | "outgoing") => "outgoing",
            _ => "transfer",
        };
        let amount = match b.amount.as_deref().map(coins) {
            Some((Some(units), asset)) if units != 0 => {
                let signed = if flow == "outgoing" { -units } else { units };
                let shown = amount_text(Some(signed), asset);
                if flow == "transfer" {
                    shown.trim_start_matches(['+', ' ']).to_owned()
                } else {
                    shown
                }
            }
            _ => String::new(),
        };
        let fee = match (b.fee.as_deref(), b.fee_asset.as_deref()) {
            (Some(raw), Some(unit)) if unit == asset || model::coin(unit).is_some() => {
                match coins(raw) {
                    (Some(units), _) if units != 0 => {
                        let a = model::coin(unit).unwrap_or(unit);
                        let shown = amount_text(Some(units), a);
                        shown.trim_start_matches(['+', ' ']).to_owned()
                    }
                    _ => String::new(),
                }
            }
            (raw, currency) => money(raw, currency.or(b.currency.as_deref())),
        };
        let why = match (b.status.as_str(), b.reason.as_deref().unwrap_or("other")) {
            ("ready", _) => None,
            ("skipped", "label") => Some("skip"),
            ("skipped", "other") => Some("void"),
            (_, code) => Some(code),
        };
        let kind = match b.status.as_str() {
            "ready" => super::questions::kind_label(b.kind.as_deref().unwrap_or("")),
            "skipped" => t("connections:columns.status.skipped"),
            "error" => t("connections:columns.status.error"),
            _ => t("connections:columns.status.open"),
        };
        Line {
            // A row without a date shows what stands in its place, to be found in the file.
            date: b.date.as_deref().map_or_else(
                || written.to_owned(),
                |d| {
                    crate::format::Day::parse(d)
                        .map_or_else(|| d.to_owned(), crate::format::Day::numeric_ui)
                },
            ),
            kind,
            flow,
            amount,
            total: money(b.total.as_deref(), b.currency.as_deref()),
            fee: if fee.is_empty() {
                fee
            } else {
                tr("connections:columns.fee", &[("fee", &fee)])
            },
            why: why.map(reason),
        }
    }
}

/// The sample's rows, open ones quiet with their reason on hover.
pub(super) fn view(app: &App, tk: &Tk, a: &model::Answer) -> El {
    let s = st(app);
    let mut head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(tk.r(0.75))
        .child(heading(tk, "connections:columns.booked"));
    let answers = super::settled(s).len();
    if answers > 0 {
        let open = s.show_settled;
        head = head.child(
            button::button_trailing(
                tk,
                "columns-settled",
                Variant::Link,
                Size::Xs,
                None,
                &tc("connections:columns.settled", answers, &[]),
                if open {
                    &I::CHEVRON_UP
                } else {
                    &I::CHEVRON_DOWN
                },
                true,
            )
            .expanded(open)
            .on_press(|a: &mut App| {
                let s = stm(a);
                s.show_settled = !s.show_settled;
            }),
        );
    }
    let section = col()
        .key("columns-booked")
        .w_full()
        .gap(tk.r(0.25))
        .child(head);
    if let Some(missing) = &a.blocked {
        let key = format!("connections:columns.missing.{missing}");
        let words = if has(&key) {
            t(&key)
        } else {
            t("connections:columns.missing.amount")
        };
        return section.child(
            text(words)
                .font(tk.tsm(400.))
                .color(tk.fg)
                .wrap()
                .py(tk.r(0.5))
                .role("status"),
        );
    }
    let hidden = app.prefs.hide_sensitive();
    let date = a
        .columns
        .iter()
        .find(|c| c.field == "date")
        .map(|c| c.index);
    let cells = a
        .rows
        .iter()
        .map(|r| r.cells.get(date?).map(String::as_str));
    let cells = cells.map(Option::unwrap_or_default);
    let lines = a
        .booked
        .iter()
        .zip(cells)
        .map(|(b, date)| Line::of(b, date));
    let lines: Vec<Line> = lines.collect();
    let room = tb::viewport_w("columns-rows").unwrap_or(tk.r(60.));
    let narrow = room < tk.r(42.);
    let lit = s.hover.and_then(|i| {
        let c = a.columns.iter().find(|c| c.index == i)?;
        Some(model::part(&model::shown(&s.plan, c).field))
    });
    let figures = |w: f32| tk.tsm(w).features("'tnum' 1");
    let widest = |of: fn(&Line) -> &String, style: rune::TextStyle| {
        let widths = lines.iter().map(of).map(|v| {
            let v = if hidden && !v.is_empty() {
                crate::theme::MASK
            } else {
                v
            };
            tb::text_width(v, style)
        });
        // Nothing to show takes no room.
        let w = widths.fold(0., f32::max);
        if w > 1. { w + tk.r(1.) } else { 0. }
    };
    let (w_date, w_kind) = (
        lines
            .iter()
            .map(|l| tb::text_width(&l.date, figures(400.)))
            .fold(0., f32::max)
            + tk.r(1.),
        widest(|l| &l.kind, tk.tsm(400.)) + tk.r(tb::LEAD + tb::LEAD_GAP + 1.),
    );
    let (w_amount, w_total, w_fee) = (
        widest(|l| &l.amount, figures(500.)),
        widest(|l| &l.total, figures(400.)),
        widest(|l| &l.fee, tk.txs(400.).features("'tnum' 1")),
    );
    // The second line of a narrow row is the smaller one.
    let small = if narrow {
        tk.txs(400.).features("'tnum' 1")
    } else {
        figures(400.)
    };
    let mut list = col()
        .key("columns-rows")
        .w_full()
        .role("table")
        .label(t("connections:columns.booked"));
    let count = lines.len();
    for (i, (b, line)) in a.booked.iter().zip(lines).enumerate() {
        let part = |name: &str, content: El| {
            let mut c = row()
                .px(tk.r(0.375))
                .py(tk.r(0.125))
                .radius(tk.r(0.375))
                .min_w(0.)
                .child(content);
            if lit == Some(name) {
                c = c.fill(tk.fg.alpha(0.07));
            }
            c
        };
        let ink = if b.ready() { tk.fg } else { tk.muted_fg };
        let date = part(
            "date",
            text(line.date.clone()).font(small).color(tk.muted_fg),
        );
        let kind = part(
            "type",
            if hidden && b.ready() {
                sensitive(line.kind.clone(), tk.tsm(400.), ink, true)
            } else {
                text(line.kind.clone())
                    .font(tk.tsm(400.))
                    .color(ink)
                    .single_line()
            },
        );
        let tile = if b.ready() {
            flow_tile(tk, line.flow)
        } else {
            row()
                .size(tk.r(tb::LEAD), tk.r(tb::LEAD))
                .center()
                .a11y_hidden()
                .child(ic(&I::CIRCLE_DASHED, tk.r(0.875), tk.muted_fg))
        };
        let value = |name: &str, v: &str, style: rune::TextStyle, ink: rune::Color| {
            if v.is_empty() {
                row()
            } else {
                part(name, sensitive(v, style, ink, hidden))
            }
        };
        let amount_color = if b.ready() {
            amount_ink(tk, line.flow)
        } else {
            tk.muted_fg
        };
        let amount = value("amount", &line.amount, figures(500.), amount_color);
        let total = value("total", &line.total, small, ink);
        let fee = value(
            "fee",
            &line.fee,
            tk.txs(400.).features("'tnum' 1"),
            tk.muted_fg,
        );
        let mask = |v: &str| {
            if hidden && !v.is_empty() {
                crate::theme::MASK.to_owned()
            } else {
                v.to_owned()
            }
        };
        let said = [
            line.date.clone(),
            if b.ready() {
                mask(&line.kind)
            } else {
                line.kind.clone()
            },
            mask(&line.amount),
            mask(&line.total),
            mask(&line.fee),
        ];
        let said: Vec<String> = said.into_iter().filter(|v| !v.is_empty()).collect();
        let mut r = tb::tr(tk, i + 1 == count)
            .key(format!("columns-row-{}", b.row))
            .min_h(tk.r(2.5))
            .label(said.join(" "));
        if let Some(why) = &line.why {
            let at = tr(
                "connections:columns.at",
                &[("row", &b.row.to_string()), ("reason", why)],
            );
            r = r.help(at.clone()).description(at).layer_opacity(0.6);
        }
        let end = |w: f32, c: El| row().w(w).justify_end().child(c);
        list = list.child(if narrow {
            r.py(tk.r(0.375))
                .gap(tk.r(0.375))
                .child(tile)
                .child(
                    col()
                        .grow(1.)
                        .w(0.)
                        .min_w(0.)
                        .items_start()
                        .child(kind)
                        .child(date),
                )
                .child(
                    col()
                        .items_end()
                        .child(amount)
                        .child(if line.total.is_empty() { fee } else { total }),
                )
        } else {
            r.child(row().w(w_date).child(date))
                .child(
                    row()
                        .w(w_kind)
                        .center_y()
                        .gap(tk.r(tb::LEAD_GAP - 0.375))
                        .child(tile)
                        .child(kind),
                )
                .child(row().grow(1.))
                .child(end(w_fee, fee))
                .child(end(w_amount, amount))
                .child(end(w_total, total))
        });
    }
    let section = section.child(list);
    if a.counts.rows > count {
        let shown = crate::format::count(count);
        let all = crate::format::count(a.counts.rows);
        return section.child(
            text(tr(
                "connections:columns.sample",
                &[("shown", &shown), ("all", &all)],
            ))
            .font(tk.txs(400.))
            .color(tk.muted_fg)
            .pt(tk.r(0.5)),
        );
    }
    section
}
