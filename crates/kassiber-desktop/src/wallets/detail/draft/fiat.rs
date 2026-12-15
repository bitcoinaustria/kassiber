//! A price is an aid to amount entry only. Accepting a conversion fixes
//! integer sats. No later quote, sync or price change can modify the payment.
use super::compose::{segment, segmented};
use super::*;
use crate::{format::decimal_input as decimal, txdetail::graph::sources::offline, ui::date_picker};
use std::time::{Duration, Instant};

const LATEST: &str = "ui.rates.latest";
const CALENDAR: &str = "wd-fiat-date";
const PICKER: date_picker::Access = date_picker::Access {
    get: |a| a.wallets.detail.date_picker.as_ref(),
    get_mut: |a| &mut a.wallets.detail.date_picker,
};

pub(super) struct Editor {
    pub id: u64,
    pub(super) currency: &'static str,
    historical: bool,
    customize: bool,
    adjusting: bool,
    pub(super) hours_open: bool,
    day: String,
    clock: TextEdit,
    amount: TextEdit,
    adjustment: TextEdit,
    discount: bool,
    requested: Option<Value>,
    due: Option<Instant>,
    ticket: Option<Ticket>,
    live: bool,
    result: Option<Value>,
    error: Option<&'static str>,
}

fn hundredths(input: &str) -> Option<u64> {
    let v = input.trim();
    if v.is_empty() || v.len() > 20 {
        return None;
    }
    let (a, b) = match v.split_once(['.', ',']) {
        Some((a, b)) if (1..=2).contains(&b.len()) => (a, b),
        Some(_) => return None,
        None => (v, ""),
    };
    if !a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit()) {
        return None;
    }
    let base = a.parse::<u64>().ok()?.checked_mul(100)?;
    let frac = match b.len() {
        0 => 0,
        1 => b.parse::<u64>().ok()? * 10,
        _ => b.parse().ok()?,
    };
    base.checked_add(frac)
}

fn minor(c: u64) -> String {
    decimal(&format!("{}.{:02}", c / 100, c % 100))
}

fn instant(day: &str, clock: &str) -> Option<String> {
    let d = date_picker::normalize_date(day)?;
    let hms = clock.trim().split(':').collect::<Vec<_>>();
    if !(2..=3).contains(&hms.len()) {
        return None;
    }
    for (i, s) in hms.iter().enumerate() {
        if s.len() != 2
            || !s.bytes().all(|c| c.is_ascii_digit())
            || s.parse::<u8>().ok()? > if i == 0 { 23 } else { 59 }
        {
            return None;
        }
    }
    Some(format!(
        "{d}T{}:{}:{}Z",
        hms[0],
        hms[1],
        hms.get(2).unwrap_or(&"00")
    ))
}
impl Editor {
    fn new(id: u64, currency: &'static str) -> Self {
        let (y, m, d) = date_picker::today_utc();
        Self {
            id,
            currency,
            historical: false,
            customize: false,
            adjusting: false,
            hours_open: false,
            day: date_picker::format_iso(y, m, d),
            clock: TextEdit::new("00:00"),
            amount: TextEdit::default(),
            adjustment: TextEdit::default(),
            discount: false,
            requested: None,
            due: None,
            ticket: None,
            live: false,
            result: None,
            error: None,
        }
    }
    fn args(&self, wallet: &str) -> Option<Value> {
        let cents = hundredths(&self.amount.text).filter(|n| *n > 0)?;
        let bps = if self.adjustment.text.trim().is_empty() {
            0
        } else {
            hundredths(&self.adjustment.text)?
        };
        if bps > 10000 || (self.discount && bps == 10000) {
            return None;
        }
        let mut p = json!({"currency":self.currency,"minor":cents,"basis_points":if self.discount {-(bps as i64)}else{bps as i64}});
        if self.historical {
            p["as_of"] = json!(instant(&self.day, &self.clock.text)?);
        }
        Some(json!({"wallet":wallet,"price":p}))
    }
    pub(super) fn current(&self, wallet: &str) -> Option<&Value> {
        if self.requested.is_none() || self.args(wallet) != self.requested {
            return None;
        }
        self.result.as_ref()
    }
}

pub(super) fn dismiss_calendar(a: &mut App) {
    if a.wallets
        .detail
        .date_picker
        .as_ref()
        .is_some_and(|p| p.key == CALENDAR)
    {
        a.wallets.detail.date_picker = None;
    }
}
pub(super) fn back(a: &mut App) -> bool {
    if a.wallets
        .detail
        .date_picker
        .as_ref()
        .is_some_and(|p| p.key == CALENDAR)
    {
        dismiss_calendar(a);
        return true;
    }
    a.wallets
        .detail
        .draft
        .as_mut()
        .is_some_and(|f| f.fiat.take().is_some())
}

/// The local price calculator only accepts these two book currencies.
pub(super) fn book_unit(a: &App) -> Option<&'static str> {
    match a.snapshot()?.book_currency().as_str() {
        "USD" => Some("USD"),
        "EUR" => Some("EUR"),
        _ => None,
    }
}

fn active(a: &mut App) -> Option<&mut Editor> {
    if !quote::composing(a) {
        return None;
    }
    a.wallets.detail.draft.as_mut()?.fiat.as_mut()
}

pub(super) fn open(a: &mut App, id: u64, currency: &'static str, tx: &mut Tx) {
    if book_unit(a) != Some(currency) || !quote::composing(a) {
        return;
    }
    let Some(f) = &mut a.wallets.detail.draft else {
        return;
    };
    if f.fiat.is_some() || f.payment.max {
        return;
    }
    let Some(row) = f.payment.row(id) else {
        return;
    };
    let mut ed = Editor::new(id, currency);
    if let Some(price) = row
        .conversion
        .as_ref()
        .filter(|v| v["currency"] == currency)
    {
        ed.amount = TextEdit::new(minor(price["minor"].as_u64().unwrap_or_default()));
        let bps = price["basis_points"].as_i64().unwrap_or_default();
        if bps != 0 {
            ed.adjustment = TextEdit::new(minor(bps.unsigned_abs()));
            ed.discount = bps < 0;
        }
        if let Some((date, time)) = price["as_of"].as_str().and_then(|v| v.split_once('T')) {
            ed.historical = true;
            ed.day = date.to_owned();
            // Keep older, minute-precise quotes intact until the user picks a new hour.
            let value = time.trim_end_matches('Z');
            ed.clock = TextEdit::new(
                value
                    .strip_suffix(":00")
                    .filter(|v| v.len() == 5)
                    .unwrap_or(value),
            );
        }
    }
    f.quote = quote::Quote::default();
    f.fiat = Some(ed);
    f.error = None;
    tx.focus("wd-fiat-value-field", false);
}

fn accept(a: &mut App, id: u64) {
    let unit = book_unit(a);
    if !quote::composing(a) {
        return;
    }
    let d = &mut a.wallets.detail;
    let Some(f) = &mut d.draft else {
        return;
    };
    let Some(price) = f
        .fiat
        .as_ref()
        .filter(|ed| ed.id == id && Some(ed.currency) == unit)
        .and_then(|ed| ed.current(&d.wallet))
        .cloned()
    else {
        return;
    };
    let Some(n) = price["amount_sat"]
        .as_u64()
        .filter(|v| *v > 0 && *v <= bitcoin::Amount::MAX_MONEY.to_sat())
    else {
        return;
    };
    let btc = f.payment.btc;
    if let Some(row) = f.payment.row(id) {
        row.amount = TextEdit::new(if btc { intent::btc(n) } else { n.to_string() });
        row.conversion = Some(price);
        f.fiat = None;
        dismiss_calendar(a);
    }
}

fn lookup(a: &mut App, args: Value) {
    let ticket = a.send_ticket(KIND, args, TAG);
    if let Some(ed) = active(a) {
        ed.ticket = Some(ticket);
        ed.live = false;
        ed.due = None;
    }
}

pub(super) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    let wallet = &a.wallets.detail.wallet;
    if !quote::composing(a) {
        return false;
    }
    let Some(ed) = a
        .wallets
        .detail
        .draft
        .as_mut()
        .and_then(|f| f.fiat.as_mut())
    else {
        return false;
    };
    let next = ed.args(wallet);
    if next != ed.requested {
        ed.due = next
            .as_ref()
            .map(|_| Instant::now() + Duration::from_millis(250));
        ed.requested = next;
        ed.result = None;
        ed.ticket = None;
        ed.live = false;
        ed.error = None;
        tx.wake_after(Duration::from_millis(260));
        return true;
    }
    let Some(due) = ed.due else {
        return false;
    };
    if let Some(wait) = due.checked_duration_since(Instant::now()) {
        tx.wake_after(wait);
        return false;
    }
    if let Some(args) = ed.requested.clone() {
        lookup(a, args);
        return true;
    }
    false
}

fn refresh(a: &mut App) {
    let unit = book_unit(a);
    if offline(a) || a.busy.rate_refresh || a.busy.syncing || a.busy.processing {
        return;
    }
    let wallet = a.wallets.detail.wallet.clone();
    let Some(ed) = active(a) else {
        return;
    };
    let Some(args) = ed
        .args(&wallet)
        .filter(|_| !ed.historical && !ed.live && unit == Some(ed.currency))
    else {
        return;
    };
    let pair = format!("BTC-{}", ed.currency);
    ed.requested = Some(args);
    ed.result = None;
    ed.error = None;
    ed.live = true;
    ed.due = None;
    // Do not share the amount, address, time or adjustment with a provider.
    let ticket = a.send_ticket(LATEST, json!({"pair":pair}), TAG);
    if let Some(ed) = active(a) {
        ed.ticket = Some(ticket);
    }
}

pub(super) fn on_reply(a: &mut App, r: &Reply) -> bool {
    let wallet = a.wallets.detail.wallet.clone();
    let blocked = offline(a);
    let Some(ed) = a
        .wallets
        .detail
        .draft
        .as_ref()
        .and_then(|f| f.fiat.as_ref())
    else {
        return false;
    };
    if !ed.ticket.as_ref().is_some_and(|t| t.answers(a)) {
        return false;
    }
    let Some(ed) = active(a) else {
        return true;
    };
    ed.ticket = None;
    let live = std::mem::take(&mut ed.live);
    let Some(mut args) = ed
        .args(&wallet)
        .filter(|s| Some(s) == ed.requested.as_ref())
    else {
        return true;
    };
    if live {
        let q = &r.data["latest"][0];
        let pair = format!("BTC-{}", ed.currency);
        if r.kind == LATEST
            && r.error.is_none()
            && !blocked
            && !ed.historical
            && q["samples"] == 1
            && q["timestamp"].is_string()
            && q["source"].is_string()
            && q["source"] == r.data["source"]
            && q["pair"] == pair
            && r.data["pair"] == pair
        {
            args["price"]["sample"] = q["timestamp"].clone();
            args["price"]["provider"] = q["source"].clone();
            lookup(a, args);
        } else {
            ed.error = Some("connections:draft.spotFailed");
        }
        return true;
    }
    let v = &r.data["price"];
    if r.kind == KIND
        && r.error.is_none()
        && r.data["wallet"] == wallet
        && ["currency", "basis_points", "minor", "as_of"]
            .iter()
            .all(|k| v[*k] == args["price"][*k])
        && ["rate", "adjusted", "timestamp", "source"]
            .iter()
            .all(|k| v[*k].is_string())
        && v["amount_sat"]
            .as_u64()
            .is_some_and(|n| (1..=bitcoin::Amount::MAX_MONEY.to_sat()).contains(&n))
        && r.data.get("psbt").is_none()
        && r.data.get("review_id").is_none()
    {
        ed.result = Some(v.clone());
    } else {
        ed.error = Some(if r.error_detail["code"] == "draft_price_missing" {
            "connections:draft.priceMissing"
        } else {
            "connections:draft.priceInvalid"
        });
    }
    true
}

pub(super) fn mount(a: &App, tk: &Tk, layer: &mut Vec<El>, f: &Form) {
    if let Some(ed) = f.fiat.as_ref().filter(|ed| ed.historical) {
        if ed.hours_open {
            let close = |a: &mut App| {
                if let Some(ed) = active(a) {
                    ed.hours_open = false;
                }
            };
            let mut menu = crate::ui::popup::Popup::listbox("wd-fiat-time", close).max_h(tk.r(15.));
            for h in 0..24 {
                let value = format!("{h:02}:00");
                let selected = ed.clock.text == value;
                let label = format!("{value} UTC");
                menu.item(
                    row()
                        .w_full()
                        .center_y()
                        .justify_between()
                        .px(tk.r(0.65))
                        .h(tk.r(2.))
                        .hover(tk.accent)
                        .focus_highlight(tk.accent)
                        .role("option")
                        .checked(selected)
                        .label(label.clone())
                        .focusable(true)
                        .focus_selected(selected)
                        .child(text(label.clone()).font(tk.tsm(500.).mono()).color(tk.fg))
                        .children(selected.then(|| crate::ui::ic(&I::CHECK, tk.r(0.9), tk.fg)))
                        .on_press(move |a: &mut App| {
                            if let Some(ed) = active(a)
                                && ed.historical
                                && ed.hours_open
                            {
                                ed.clock = TextEdit::new(value.clone());
                                ed.hours_open = false;
                            }
                        }),
                    format!("wd-hour-{h}"),
                    label,
                    true,
                    selected,
                );
            }
            menu.mount(
                tk,
                layer,
                col()
                    .w(tk.r(10.))
                    .padding(tk.r(0.25))
                    .label(t("connections:draft.rateTime")),
                |l| crate::shell::glass(tk, col().min_h(0.).child(l)),
                rune_kit::Placement::BottomStart,
                4.,
            );
        }
        date_picker::mount(
            a,
            tk,
            layer,
            PICKER,
            CALENDAR,
            &t("connections:draft.rateDate"),
            &ed.day,
            false,
            |a, date| {
                if let Some(ed) = active(a) {
                    ed.day = date;
                }
            },
        );
    }
}
fn input(
    tk: &Tk,
    key: &str,
    label: &str,
    value: &TextEdit,
    placeholder: &str,
    unit: &'static str,
    field: fn(&mut Editor) -> &mut TextEdit,
) -> El {
    ui::field_frame(tk, key)
        .h(tk.r(2.25))
        .center_y()
        .pr(tk.r(0.65))
        .child(
            rune::text_input(value, tk.tsm(500.).mono())
                .key(format!("{key}-field"))
                .single_line()
                .pl(tk.r(0.65))
                .pr(tk.r(0.25))
                .min_w(0.)
                .grow(1.)
                .label(t(label))
                .placeholder(placeholder.to_owned(), tk.muted_fg)
                .color(tk.fg)
                .caret(tk.fg, tk.primary.alpha(0.3))
                .on_edit_opt(move |a: &mut App| Some(field(active(a)?))),
        )
        .child(text(unit).font(tk.txs(500.)).color(tk.muted_fg))
}

pub(super) fn scene(f: &mut Form, wallet: &str, lang: crate::i18n::Lang) {
    let mut ed = Editor::new(f.payment.payees[0].id, "EUR");
    ed.historical = true;
    ed.day = "2026-12-10".into();
    ed.clock = TextEdit::new("14:00");
    ed.amount = TextEdit::new("90");
    ed.adjustment = TextEdit::new(crate::format::decimal_input_in("1.25", lang));
    ed.requested = ed.args(wallet);
    ed.result = Some(json!({"minor":9000,"basis_points":125,"currency":"EUR",
        "as_of":"2026-12-10T14:00:00Z","timestamp":"2026-12-10T14:00:00Z",
        "rate":"80000.00","adjusted":"81000.00","source":"manual","amount_sat":111111}));
    f.fiat = Some(ed);
}

pub(super) fn moment(v: &str) -> String {
    match v.strip_suffix('Z') {
        Some(utc) => utc.replace('T', " ") + " UTC",
        None => v.to_owned(),
    }
}
pub(super) fn annotation(tk: &Tk, price: &Value) -> El {
    let code = price["currency"].as_str().unwrap_or_default();
    let value = minor(price["minor"].as_u64().unwrap_or_default());
    let rate = display_rate(price["adjusted"].as_str().unwrap_or_default());
    let when = moment(price["timestamp"].as_str().unwrap_or_default());
    let bps = price["basis_points"].as_i64().unwrap_or_default();
    let pct = if bps == 0 {
        String::new()
    } else {
        format!(
            " ({}{} %)",
            if bps < 0 { "−" } else { "+" },
            minor(bps.unsigned_abs())
        )
    };
    ui::helper(
        tk,
        &format!("{value} {code}  ·  {rate} {code}/BTC{pct}  ·  {when}"),
    )
}

pub(super) fn amount(ed: &Editor, tk: &Tk, style: rune::TextStyle) -> El {
    let id = ed.id;
    rune::text_input(&ed.amount, style)
        .key("wd-fiat-value-field")
        .single_line()
        .min_w(0.)
        .grow(1.)
        .label(t("connections:draft.fiatValue"))
        .placeholder(minor(0), tk.muted_fg)
        .color(tk.fg)
        .caret(tk.fg, tk.primary.alpha(0.3))
        .on_edit_opt(move |a: &mut App| Some(&mut active(a).filter(|e| e.id == id)?.amount))
}

pub(super) fn equivalent(ed: &Editor, tk: &Tk, wallet: &str, btc: bool) -> El {
    let mut line = col().items_end().gap(tk.r(0.12)).min_w(0.).shrink();
    if let Some(price) = ed.current(wallet)
        && let Some(n) = price["amount_sat"].as_u64()
        && let Some(rate) = price["adjusted"].as_str()
    {
        let value = if btc {
            format!("{} BTC", intent::btc(n))
        } else {
            sats(n)
        };
        line = line
            .child(text(value).font(tk.tbase(600.).mono()).color(tk.fg))
            .child(
                text(format!("{} {}/BTC", display_rate(rate), ed.currency))
                    .font(tk.txs(450.))
                    .color(tk.muted_fg)
                    .truncate(),
            );
    }
    line
}

// Never round a displayed rate through a floating point conversion.
fn display_rate(raw: &str) -> String {
    let (whole, fraction) = raw.split_once('.').unwrap_or((raw, ""));
    let Ok(value) = whole.parse::<usize>() else {
        return decimal(raw);
    };
    let grouped = crate::format::count(value);
    if fraction.is_empty() || fraction.bytes().all(|n| n == b'0') {
        grouped
    } else {
        format!("{grouped}{}", decimal(&format!(".{fraction}")))
    }
}

pub(super) fn panel(a: &App, tk: &Tk, ed: &Editor) -> El {
    let custom = ed.customize || ed.historical || !ed.adjustment.text.trim().is_empty();
    let mut group = col()
        .key("wd-fiat")
        .w_full()
        .gap(tk.r(0.8))
        .child(crate::wallets::workspace::divider(tk));
    if custom {
        let mode = segmented(
            tk,
            [false, true]
                .into_iter()
                .map(|past| {
                    segment(
                        tk,
                        if past { "wd-fiat-then" } else { "wd-fiat-spot" },
                        t(if past {
                            "connections:draft.historical"
                        } else {
                            "connections:draft.spot"
                        }),
                        ed.historical == past,
                    )
                    .on_press(move |a: &mut App| {
                        dismiss_calendar(a);
                        if let Some(ed) = active(a) {
                            ed.hours_open = false;
                            ed.historical = past;
                        }
                    })
                })
                .collect(),
        );
        group = group.child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.5))
                .child(
                    crate::wallets::workspace::heading(tk, &t("connections:draft.exchangeRate"))
                        .w(0.)
                        .grow(1.),
                )
                .child(mode),
        );
        if ed.historical {
            use crate::ui::popup::TriggerExt;
            let date = ed.day.clone();
            let label = date_picker::format_display(&date, crate::i18n::lang())
                .unwrap_or_else(|| date.clone());
            group = group.child(
                row()
                    .key("wd-fiat-datetime")
                    .w_full()
                    .center_y()
                    .flex_wrap()
                    .gap(tk.r(0.6))
                    .child(
                        crate::ui::fields::select(tk)
                            .key(CALENDAR)
                            .h(tk.r(2.25))
                            .grow(1.)
                            .min_w(tk.r(9.))
                            .role("button")
                            .focusable(true)
                            .cursor(rune::Cursor::Pointer)
                            .label(format!("{} · {label}", t("connections:draft.rateDate")))
                            .expanded(
                                a.wallets
                                    .detail
                                    .date_picker
                                    .as_ref()
                                    .is_some_and(|p| p.key == CALENDAR),
                            )
                            .child(crate::ui::ic(&I::CALENDAR_DAYS, tk.r(1.), tk.muted_fg))
                            .child(text(label).font(tk.tsm(500.)).color(tk.fg).grow(1.))
                            .child(crate::ui::ic(&I::CHEVRON_DOWN, tk.r(0.9), tk.muted_fg))
                            .on_press(move |a: &mut App| {
                                date_picker::toggle_open(a, PICKER, CALENDAR, &date)
                            }),
                    )
                    .child(
                        crate::ui::fields::select(tk)
                            .key("wd-fiat-time")
                            .h(tk.r(2.25))
                            .w(tk.r(10.))
                            .role("combobox")
                            .label(t("connections:draft.rateTime"))
                            .a11y_value(format!("{} UTC", ed.clock.text))
                            .child(
                                text(format!("{} UTC", ed.clock.text))
                                    .key("wd-fiat-time-field")
                                    .font(tk.tsm(500.).mono())
                                    .color(tk.fg)
                                    .grow(1.),
                            )
                            .child(crate::ui::ic(&I::CHEVRON_DOWN, tk.r(0.9), tk.muted_fg))
                            .select_trigger(ed.hours_open, |a| {
                                dismiss_calendar(a);
                                if let Some(ed) = active(a) {
                                    ed.hours_open = !ed.hours_open;
                                }
                            }),
                    ),
            );
        }
        let adjustment_label = if ed.adjustment.text.trim().is_empty() {
            String::new()
        } else {
            format!(
                "{}{} %",
                if ed.discount { "−" } else { "+" },
                ed.adjustment.text.trim()
            )
        };
        group = group.child(
            compose::disclosure(
                tk,
                "wd-adjust-rate",
                &t("connections:draft.adjustment"),
                &adjustment_label,
                ed.adjusting,
            )
            .on_press(|a: &mut App| {
                if let Some(ed) = active(a) {
                    ed.adjusting = !ed.adjusting;
                }
            }),
        );
        if ed.adjusting {
            let sign = segmented(
                tk,
                [false, true]
                    .into_iter()
                    .map(|discount| {
                        segment(
                            tk,
                            if discount {
                                "wd-discount"
                            } else {
                                "wd-premium"
                            },
                            t(if discount {
                                "connections:draft.discount"
                            } else {
                                "connections:draft.premium"
                            }),
                            ed.discount == discount,
                        )
                        .on_press(move |a: &mut App| {
                            if let Some(ed) = active(a) {
                                ed.discount = discount;
                            }
                        })
                    })
                    .collect(),
            );
            let adjustment = input(
                tk,
                "wd-fiat-bps",
                "connections:draft.priceAdjustment",
                &ed.adjustment,
                "0",
                "%",
                |e| &mut e.adjustment,
            );
            group = group.child(
                row()
                    .w_full()
                    .center_y()
                    .key("wd-price-adjustment")
                    .gap(tk.r(0.55))
                    .flex_wrap()
                    .child(sign)
                    .child(rune::el().grow(1.))
                    .child(adjustment.w(tk.r(9.))),
            );
        }
    } else {
        group = group.child(
            compose::disclosure(
                tk,
                "wd-customize-price",
                &t("connections:draft.adjust"),
                &t("connections:draft.spot"),
                false,
            )
            .on_press(|a: &mut App| {
                if let Some(ed) = active(a) {
                    ed.customize = true;
                }
            }),
        );
    }
    let wallet = &a.wallets.detail.wallet;
    let valid = ed.args(wallet).is_some();
    let result = ed.current(wallet);

    if let Some(p) = result {
        let base = display_rate(p["rate"].as_str().unwrap_or_default());
        let source = p["source"].as_str().unwrap_or_default();
        let ts = moment(p["timestamp"].as_str().unwrap_or_default());
        let kind = if source == "manual" {
            t("connections:draft.manualPrice")
        } else if source == "custom" {
            t("connections:draft.cache")
        } else {
            source.to_owned()
        };
        let exact_time = ed.historical && p["as_of"] == p["timestamp"];
        let source_label = if exact_time {
            kind
        } else {
            format!("{kind} · {ts}")
        };
        let mut source = row()
            .key("wd-price-source")
            .w_full()
            .center_y()
            .gap(tk.r(0.5))
            .flex_wrap()
            .justify_between()
            .child(
                text(source_label)
                    .font(tk.txs(450.))
                    .color(tk.muted_fg)
                    .wrap()
                    .shrink(),
            );
        if p["basis_points"] != 0 {
            source = source.child(
                text(format!(
                    "{} · {base} {}/BTC",
                    t("connections:draft.baseRate"),
                    ed.currency
                ))
                .font(tk.txs(500.).mono())
                .color(tk.muted_fg)
                .wrap_anywhere()
                .shrink(),
            );
        }
        group = group.child(source);
        let older = p["age_seconds"].as_u64().unwrap_or_default();
        if (ed.historical && p["as_of"] != p["timestamp"]) || (!ed.historical && older > 900) {
            group = group.child(
                text(t(if ed.historical {
                    "connections:draft.priorSample"
                } else {
                    "connections:draft.stalePrice"
                }))
                .color(tk.warn.text)
                .font(tk.txs(500.))
                .wrap()
                .w_full(),
            );
        }
    } else {
        let status = if !valid && ed.amount.text.trim().is_empty() {
            "connections:draft.priceHint"
        } else if !valid {
            "connections:draft.priceInvalid"
        } else {
            ed.error.unwrap_or("connections:draft.pricing")
        };
        group = group.child(ui::helper(tk, &t(status)));
    }
    if !ed.historical && !offline(a) {
        let enabled =
            valid && !ed.live && !a.busy.rate_refresh && !a.busy.syncing && !a.busy.processing;
        let mut b = button(
            tk,
            "wd-price-live",
            Variant::Outline,
            Size::Xs,
            Some(&I::REFRESH_CW),
            &t("connections:draft.refreshSpot"),
            enabled,
        );
        if enabled {
            b = b.on_press(refresh);
        }
        group = group.child(row().w_full().child(b));
    }
    group.child(actions(a, tk, ed))
}

fn actions(a: &App, tk: &Tk, ed: &Editor) -> El {
    let mut buttons = vec![];
    let id = ed.id;
    let valid = book_unit(a) == Some(ed.currency) && ed.current(&a.wallets.detail.wallet).is_some();
    buttons.push(
        button(
            tk,
            "wd-price-cancel",
            Variant::Outline,
            Size::Sm,
            Some(&I::ARROW_LEFT),
            &t("common:actions.back"),
            true,
        )
        .on_press(|a: &mut App| {
            dismiss_calendar(a);
            back(a);
        }),
    );
    buttons.push(rune::el().grow(1.));
    let mut apply = button(
        tk,
        "wd-price-apply",
        Variant::Default,
        Size::Sm,
        Some(&I::CHECK),
        &t("connections:draft.applyPrice"),
        valid,
    )
    .help(t("connections:draft.priceRounding"));
    if valid {
        apply = apply.on_press(move |a: &mut App| accept(a, id));
    }
    buttons.push(apply);
    row().w_full().flex_wrap().gap(tk.r(0.5)).children(buttons)
}

#[cfg(test)]
mod tests {
    use super::super::page::tests::{offline, payment};
    use super::*;
    use crate::app::tests::{answer, inject_ticket};

    #[test]
    fn display_rates_group_whole_digits_and_preserve_fractional_precision() {
        assert_eq!(display_rate("81000.00"), crate::format::count(81000));
        assert_eq!(
            display_rate("82001.00000019"),
            format!("{}{}", crate::format::count(82001), decimal(".00000019"))
        );
        assert_eq!(
            display_rate("9007199254740993.01"),
            format!(
                "{}{}",
                crate::format::count(9007199254740993),
                decimal(".01")
            )
        );
    }

    #[test]
    fn exact_minor_units_and_past_utc_time() {
        for (raw, expected) in [
            ("0,01", 1),
            ("01.10", 110),
            ("12,5", 1250),
            ("1", 100),
            ("0", 0),
        ] {
            assert_eq!(hundredths(raw), Some(expected));
        }
        for raw in [
            "",
            ".2",
            "1.000",
            "1,002",
            "1,000.00",
            "0.",
            "+1",
            "-1",
            "1e1",
            "18446744073709551615",
        ] {
            assert!(hundredths(raw).is_none());
        }
        assert_eq!(
            instant("29.02.2024", "18:02").as_deref(),
            Some("2024-02-29T18:02:00Z")
        );
        assert_eq!(
            instant("2024-02-29", "18:02:50").as_deref(),
            Some("2024-02-29T18:02:50Z")
        );
        assert!(instant("2025-02-29", "18:02").is_none());
        for v in ["1:2", "24:00", "12:60", "00:00:60", "20:55Z", "10:10+02:00"] {
            assert!(instant("2024-12-24", v).is_none());
        }
        let mut ed = Editor::new(0, "EUR");
        ed.amount = TextEdit::new("12,50");
        ed.adjustment = TextEdit::new("100");
        assert_eq!(ed.args("w").unwrap()["price"]["basis_points"], 10000);
        ed.discount = true;
        assert!(ed.args("w").is_none());
        ed.adjustment = TextEdit::new("1,25");
        assert_eq!(
            ed.args("w").unwrap(),
            json!({"wallet":"w","price":{"currency":"EUR","minor":1250,"basis_points":-125}})
        );
    }

    fn invoice() -> Editor {
        let mut ed = Editor::new(0, "EUR");
        ed.historical = true;
        ed.day = "2024-06-22".into();
        ed.clock = TextEdit::new("13:00");
        ed.amount = TextEdit::new("176");
        ed.requested = ed.args("w");
        ed
    }

    #[test]
    fn conversion_only_applies_after_acceptance_to_the_same_recipient() {
        for case in [
            "matching",
            "currency",
            "changed",
            "different_time",
            "other_slot",
            "psbt",
            "canceled",
            "wrong_wallet",
            "zero",
            "edited_after",
            "book_currency_changed",
        ] {
            let mut a = payment();
            super::super::scene(&mut a, 0);
            let mut ed = invoice();
            let (id, ticket) = inject_ticket(&mut a, KIND, TAG);
            ed.ticket = Some(ticket);
            let mut data = json!({"wallet":"w","price":{"minor":17600,"basis_points":0,"currency":"EUR","as_of":"2024-06-22T13:00:00Z",
                 "timestamp":"2024-06-22T12:59:00Z","rate":"80000","adjusted":"80000","source":"manual","amount_sat":220000}});
            match case {
                "currency" => ed.currency = "USD",
                "changed" => ed.adjustment = TextEdit::new("1"),
                "different_time" => ed.clock = TextEdit::new("11:45"),
                "psbt" => data["psbt"] = json!([1]),
                "wrong_wallet" => data["wallet"] = json!("z"),
                "zero" => data["price"]["amount_sat"] = json!(0),
                _ => {}
            }
            a.wallets.detail.draft.as_mut().unwrap().fiat = Some(ed);
            if case == "canceled" {
                assert!(back(&mut a));
            }
            answer(&mut a, &id, KIND, data);
            a.pump();
            let f = a.wallets.detail.draft.as_mut().unwrap();
            assert_eq!(f.payment.payees[0].amount.text, "125000");
            if case == "edited_after" {
                f.fiat.as_mut().unwrap().clock = TextEdit::new("11:50");
            }
            if case == "book_currency_changed" {
                a.overview = crate::app::Load::Ready(
                    crate::model::Snapshot::parse(&json!({"fiat":{"fiatCurrency":"USD"}})).unwrap(),
                );
            }
            accept(&mut a, u64::from(case == "other_slot"));
            let f = a.wallets.detail.draft.as_mut().unwrap();
            assert!(f.review.is_none() && f.pending.is_none());
            let expected = if case == "matching" {
                "220000"
            } else {
                "125000"
            };
            assert_eq!(f.payment.payees[0].amount.text, expected, "{case}");
            assert!(f.payment.switch(true));
            let args = f.payment.fields("w").unwrap();
            assert_eq!(args["amount_sat"], expected);
            assert!(args.get("price").is_none() && !args.to_string().contains("EUR"));
        }
    }

    #[test]
    fn offline_and_historical_invoices_cannot_start_a_provider_fetch() {
        let mut a = payment();
        super::super::scene(&mut a, 0);
        a.wallets.detail.draft.as_mut().unwrap().fiat = Some(invoice());
        refresh(&mut a);
        assert!(a.pending.is_empty());
        offline(&mut a);
        active(&mut a).unwrap().historical = false;
        refresh(&mut a);
        assert!(a.pending.is_empty());
    }
}
