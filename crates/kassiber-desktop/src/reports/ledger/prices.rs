//! Journal price inputs. Reads are paged in the daemon, including the filter.
use rune::{Cx, El, col, row, text};
use serde_json::{Value, json};

use super::common as c;
use crate::app::{App, Load, Reply, Ticket};
use crate::format::{decimal_input, short_date, tx_date};
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::{
    self, button,
    oneline::{Cut, revealed_sensitive},
    table as tb,
};

pub const TAG: &str = "reports.ledger.prices";
const PAGE: usize = 10;

#[derive(Default)]
pub struct Prices {
    ticket: Option<Ticket>,
    data: Load<Value>,
    offset: usize,
    flagged: bool,
}

impl Prices {
    pub fn reset(&mut self) {
        *self = Self {
            flagged: self.flagged,
            ..Default::default()
        };
    }

    pub fn pending(&self) -> bool {
        self.ticket.is_some()
    }
}

pub fn step(app: &mut App) -> bool {
    let prices = &app.reports.ledger.journals.prices;
    if !matches!(prices.data, Load::Idle) {
        return false;
    }
    let args =
        json!({"limit": PAGE, "price_check": {"offset": prices.offset, "flagged": prices.flagged}});
    let ticket = app.send_ticket("ui.journals.events.list", args, TAG);
    let prices = &mut app.reports.ledger.journals.prices;
    prices.ticket = Some(ticket);
    prices.data = Load::Loading;
    true
}

pub fn on_reply(app: &mut App, reply: &Reply) {
    if !app
        .reports
        .ledger
        .journals
        .prices
        .ticket
        .as_ref()
        .is_some_and(|t| t.answers(app))
    {
        return;
    }
    let prices = &mut app.reports.ledger.journals.prices;
    prices.ticket = None;
    prices.data = if reply.error.is_none() && reply.data["prices"].is_array() {
        Load::Ready(reply.data.clone())
    } else {
        Load::Failed(t("journals:prices.failed"))
    };
}

fn source(r: &Value) -> String {
    let provider = r["provider"].as_str().unwrap_or_default();
    let mut parts = Vec::new();
    if r["manual"] == true {
        parts.push(t("journals:prices.manual"));
    }
    if r["coarse"] == true {
        parts.push(t("journals:prices.coarse"));
    }
    if r["method"] == "swap_counter_leg" {
        parts.push(tr(
            "journals:prices.swap",
            &[("pair", r["pair"].as_str().unwrap_or("—"))],
        ));
    }
    match provider {
        "manual" | "" if !parts.is_empty() => (),
        "import" | "" if r["kind"].as_str().is_some_and(|k| !k.is_empty()) => {
            parts.push(crate::txdetail::draft::source_kind_label(
                r["kind"].as_str().unwrap_or_default(),
            ));
        }
        "import" => parts.push(t("journals:reportable.pricing.source")),
        "rates_cache" => parts.push(t("journals:reportable.pricing.cached")),
        "" => parts.push(t("journals:prices.unknown")),
        p => parts.push(p.to_owned()),
    }
    parts.join(" · ")
}

fn rate(value: &Value) -> String {
    value
        .as_str()
        .map(decimal_input)
        .unwrap_or_else(|| "—".into())
}

pub fn view(app: &App, cx: &Cx<App>, tk: &Tk) -> El {
    let prices = &app.reports.ledger.journals.prices;
    let data = match &prices.data {
        Load::Idle | Load::Loading => return c::screen_skeleton(tk, tk.r(12.0), false),
        Load::Failed(e) => {
            return text(e.clone())
                .font(tk.tsm(400.0))
                .color(tk.alert.solid)
                .role("alert");
        }
        Load::Ready(d) => d,
    };
    if data["summary"]["needsJournals"] == true {
        return text(t("journals:prices.stale"))
            .font(tk.tsm(400.0))
            .color(tk.warn.solid)
            .wrap();
    }
    let rows = data["prices"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let hidden = app.prefs.hide_sensitive();
    let title = t("journals:prices.title");
    let filter = t("journals:prices.filter");
    let nav = |key, icon, label, enabled: bool, offset| {
        button::icon_button(
            tk,
            key,
            button::Variant::Outline,
            tk.r(1.75),
            icon,
            tk.r(0.875),
            label,
        )
        .disabled(!enabled)
        .focusable(enabled)
        .opacity(if enabled { 1.0 } else { 0.5 })
        .on_press(move |a: &mut App| {
            let p = &mut a.reports.ledger.journals.prices;
            p.reset();
            p.offset = offset;
        })
    };
    let toolbar = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .px(tk.r(tb::EDGE))
        .py(tk.r(0.75))
        .child(
            ui::switch(tk, "lg-price-filter", prices.flagged, &filter).on_press(|a: &mut App| {
                let p = &mut a.reports.ledger.journals.prices;
                p.reset();
                p.flagged = !p.flagged;
            }),
        )
        .child(
            text(filter)
                .font(tk.tsm(500.0))
                .color(tk.fg)
                .grow(1.0)
                .wrap(),
        )
        .child(
            text(tr(
                "journals:prices.page",
                &[("page", &(prices.offset / PAGE + 1).to_string())],
            ))
            .font(tk.txs(400.0))
            .color(tk.muted_fg),
        )
        .child(nav(
            "lg-price-prev",
            &I::CHEVRON_LEFT,
            t("journals:review.pagination.previous"),
            prices.offset > 0,
            prices.offset.saturating_sub(PAGE),
        ))
        .child(nav(
            "lg-price-next",
            &I::CHEVRON_RIGHT,
            t("journals:review.pagination.next"),
            data["hasMore"] == true,
            prices.offset + PAGE,
        ));

    let labels = [
        t("journals:prices.transaction"),
        t("journals:prices.source"),
        t("journals:prices.recorded"),
        t("journals:prices.comparison"),
        t("journals:prices.difference"),
    ];
    let mins = [11., 11., 8., 14., 7.].map(|v| tk.r(v));
    let avail = c::avail(cx, "lg-price-table", c::page_w(app, cx, tk) - 2.0);
    let (width, overflow) = tb::fit(avail, mins.iter().sum());
    let sizes = c::column_widths(
        &[c::c(0.), c::c(0.), c::cr(0.), c::cr(0.), c::cr(0.)],
        &mins,
        width,
    );
    let pad = |i, cell: El| match i {
        0 => cell.pl(tk.r(tb::EDGE)),
        4 => cell.pr(tk.r(tb::EDGE)),
        _ => cell,
    };
    let header = tb::head(tk).children(
        labels
            .into_iter()
            .enumerate()
            .map(|(i, l)| pad(i, tb::th(tk, Some(sizes[i]), i >= 2, tb::th_text(tk, l)))),
    );
    let mut table = super::journals::fill_table(width, overflow).child(header);
    if rows.is_empty() {
        let msg = if prices.flagged {
            t("journals:prices.noneFlagged")
        } else {
            t("journals:prices.empty")
        };
        table = table.child(tb::empty_text(tk, msg));
    }
    let small = |s: String| tb::cell_text(s, tb::sub_style(tk), tk.muted_fg);
    let number = |s: String| revealed_sensitive(s, Cut::End, tb::num_style(tk), tk.fg, hidden);
    for (i, r) in rows.iter().enumerate() {
        let id = r["transactionId"].as_str().unwrap_or_default().to_owned();
        let date = tx_date(&short_date(r["at"].as_str()), true);
        let pair = format!(
            "{}/{}",
            r["asset"].as_str().unwrap_or("—"),
            r["currency"].as_str().unwrap_or("—")
        );
        let tx = col()
            .w_full()
            .min_w(0.0)
            .child(tb::cell_text(date.clone(), tb::num_style(tk), tk.fg))
            .child(revealed_sensitive(
                r["wallet"].as_str().unwrap_or_default(),
                Cut::Middle,
                tb::sub_style(tk),
                tk.muted_fg,
                hidden,
            ));
        let origin = col()
            .w_full()
            .min_w(0.0)
            .child(tb::cell_text(
                source(r),
                tk.tsm(400.0),
                if r["coarse"] == true {
                    tk.warn.solid
                } else {
                    tk.fg
                },
            ))
            .child(small(short_date(r["timestamp"].as_str())));
        let recorded = col()
            .items_end()
            .min_w(0.0)
            .child(number(rate(&r["rate"])))
            .child(small(pair));
        let q = &r["comparison"];
        let other = if q.is_object() {
            let detail = format!(
                "{} · {}",
                q["source"].as_str().unwrap_or("—"),
                short_date(q["timestamp"].as_str())
            );
            col()
                .items_end()
                .min_w(0.0)
                .child(number(rate(&q["rate"])))
                .child(small(detail))
        } else {
            small(t("journals:prices.noQuote"))
        };
        let delta = q["differencePercent"].as_str().map_or_else(
            || tb::dash(tk),
            |d| number(format!("{} %", decimal_input(d))),
        );
        let cells = [tx, origin, recorded, other, delta]
            .into_iter()
            .enumerate()
            .map(|(k, cell)| pad(k, tb::td(tk, Some(sizes[k]), k >= 2, tb::PY, cell)));
        table = table.child(
            tb::interactive(tb::tr(tk, i + 1 == rows.len()), tk, false)
                .items_stretch()
                .children(cells)
                .key(format!("lg-price-{i}"))
                .role("button")
                .focusable(true)
                .label(tr("journals:prices.open", &[("date", &date)]))
                .on_press(move |a: &mut App| crate::txdetail::open(a, &id, "pricing")),
        );
    }
    col()
        .w_full()
        .gap(tk.r(0.75))
        .child(
            text(t("journals:prices.description"))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .wrap(),
        )
        .child(
            ui::surface(tk)
                .w_full()
                .min_w(0.0)
                .clip_rounded(tk.card_radius())
                .child(toolbar)
                .child(tb::hscroll_if("lg-price-table", title, overflow, table)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn price_labels_keep_exact_decimals_and_distinguish_derived_prices() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        assert_eq!(rate(&json!("0.0000000001234")), "0.0000000001234");
        assert_eq!(rate(&Value::Null), "—");
        assert_eq!(
            source(&json!({"manual":true,"provider":"manual"})),
            "Manual"
        );
        let swap =
            json!({"method":"swap_counter_leg","pair":"BTC-EUR","provider":"Kraken","coarse":true});
        assert_eq!(source(&swap), "Approximate · From BTC-EUR · Kraken");
    }
}
