//! Trades from bank payments. The core reads the statement, finds what fits and
//! books. This page lists the answer and sends back what the owner picked.
//! File, payments and names stay in this state: no URL, no read cache.
use super::*;
use crate::{provenance::sof::kit, review, ui::date_picker as dates};
use rune::TextEdit;

const STATEMENT: &str = "ui.source_funds.bank_lines.p2p_statement";
const PAYMENT: &str = "ui.source_funds.bank_lines.p2p";
const DATE: &str = "payments-date";
const PICKER: dates::Access = dates::Access {
    get: |a| a.custody.payments.picker.as_ref(),
    get_mut: |a| &mut a.custody.payments.picker,
};

#[derive(Clone, Copy, Default, PartialEq)]
enum Source {
    #[default]
    File,
    Saved,
    Typed,
}

#[derive(Default)]
pub struct State {
    source: Source,
    file: Option<String>,
    sold: bool,
    amount: TextEdit,
    date: String,
    picker: Option<dates::PickerState>,
    /// Days a trade may be away from its payment, three unless chosen.
    days: Option<u8>,
    /// Where each page after the first one starts, up to the shown page.
    starts: Vec<u64>,
    /// The question `data` or `error` answers.
    asked: Option<(&'static str, Value)>,
    reading: Option<Ticket>,
    data: Option<Value>,
    error: Option<String>,
    /// The book changed since. Ask again, and keep what was entered and picked.
    stale: bool,
    /// The operations the owner ticked, as the core sent them.
    picked: Vec<Value>,
    plan: Option<Plan>,
    booked: usize,
}

/// Trades waiting for the owner's approval, as they were listed.
struct Plan {
    trades: Vec<Trade>,
    artifact: Option<Value>,
    /// A lost answer is asked again under the same key and books only once.
    key: String,
    pending: Option<Ticket>,
    applying: bool,
}

#[derive(Clone)]
struct Trade {
    row: Value,
    movement: Value,
}

impl Trade {
    fn operation(&self) -> &Value {
        &self.movement["operation"]
    }
    fn alone(&self) -> bool {
        self.operation()["trade"]["alone"] != false
    }
}

fn trades(data: &Value) -> Vec<Trade> {
    arr(data, "rows")
        .iter()
        .flat_map(|row| arr(row, "movements").iter().map(move |m| (row, m)))
        .filter(|(_, m)| m["operation"].is_object())
        .map(|(row, m)| Trade {
            row: row.clone(),
            movement: m.clone(),
        })
        .collect()
}

fn visible(a: &App) -> bool {
    a.route.0 == crate::custody::route::PAYMENTS
        && !a.locked
        && !a.switching()
        && !a.prefs.hide_sensitive()
}

/// Forgets everything private. Only a booking under way keeps its answer.
pub fn forget(a: &mut App) {
    let plan = std::mem::take(&mut a.custody.payments).plan;
    a.custody.payments.plan = plan.filter(|plan| plan.applying);
}

pub fn invalidate(a: &mut App) {
    a.custody.payments.stale = true;
}

fn question(a: &App) -> Option<(&'static str, Value)> {
    let p = &a.custody.payments;
    let days = p.days.unwrap_or(3);
    let start = p.starts.last().unwrap_or(&0);
    let page = |file: Option<&String>| json!({"file_path":file,"offset":start,"days":days});
    match p.source {
        Source::File => p.file.as_ref().map(|file| (STATEMENT, page(Some(file)))),
        Source::Saved => Some((STATEMENT, page(None))),
        Source::Typed => {
            let dec = review::model::decimal_separator();
            let amount = review::model::exact_decimal(&p.amount.text, dec)
                .filter(|n| review::model::is_positive_decimal(n) && !p.date.is_empty())?;
            let sign = if p.sold { "" } else { "-" };
            let payment = json!({"amount":format!("{sign}{amount}"),
                "currency":format::book_currency(a),"booking_date":p.date});
            Some((PAYMENT, json!({"payments":[payment],"days":days})))
        }
    }
}

pub fn poll(a: &mut App) -> bool {
    if !visible(a) {
        forget(a);
        return false;
    }
    let question = question(a);
    let p = &mut a.custody.payments;
    let new = question != p.asked;
    if p.plan.as_ref().is_some_and(|plan| plan.applying) || !(new || p.stale) {
        return false;
    }
    p.stale = false;
    p.reading = None;
    if new {
        p.data = None;
        p.error = None;
        p.picked.clear();
        p.plan = None;
        p.asked = question.clone();
    }
    if let Some((kind, args)) = question {
        let ticket = a.send_ticket(kind, args, "custody.payments.read");
        a.custody.payments.reading = Some(ticket);
    }
    true
}

pub fn on_reply(a: &mut App, tag: &str, r: &Reply) {
    if tag == "custody.payments.read" {
        let p = &a.custody.payments;
        if visible(a) && p.reading.as_ref().is_some_and(|t| t.answers(a)) {
            read(&mut a.custody.payments, r);
        }
        return;
    }
    let plan = a.custody.payments.plan.as_ref();
    if !plan.is_some_and(|p| p.pending.as_ref().is_some_and(|t| t.answers(a))) {
        return;
    }
    let p = &mut a.custody.payments;
    let plan = p.plan.as_mut().expect("the plan that was answered");
    plan.pending = None;
    if let Some(error) = &r.error {
        p.error = Some(error.clone());
        // The same approval can be sent again, unless the book moved on.
        if !plan.applying || review::stale(r) {
            p.plan = None;
            p.stale = true;
        } else {
            plan.applying = false;
        }
        return;
    }
    if !plan.applying {
        let ops = plan.trades.iter().map(Trade::operation);
        if review::model::artifact_ok(&r.data) && arr(&r.data, "operations").iter().eq(ops) {
            plan.artifact = Some(r.data.clone());
        } else {
            p.plan = None;
            p.error = Some(txt("changed"));
        }
        return;
    }
    p.booked = plan.trades.len();
    p.plan = None;
    p.picked.clear();
    p.stale = true;
    crate::custody::request_refresh(a);
    if !visible(a) {
        forget(a);
    }
}

fn read(p: &mut State, r: &Reply) {
    p.reading = None;
    // A refresh that works says nothing about a review that failed before it.
    if r.error.is_some() || p.data.is_none() {
        p.error = r.error.clone();
    }
    p.data = r.error.is_none().then(|| r.data.clone());
    let listed = p.data.as_ref().map(trades).unwrap_or_default();
    let still = |op: &Value| listed.iter().any(|t| !t.alone() && t.operation() == op);
    p.picked.retain(still);
    let version = &r.data["input_version"];
    if let Some(plan) = &p.plan
        && plan
            .artifact
            .as_ref()
            .is_none_or(|a| a["base_input_version"] != *version)
    {
        p.plan = None;
        p.error = p.error.take().or_else(|| Some(txt("changed")));
    }
}

/// Lets the core rebuild the trades and show what they change.
fn prepare(a: &mut App, trades: Vec<Trade>) {
    let p = &a.custody.payments;
    let Some(version) = p.data.as_ref().map(|d| d["input_version"].clone()) else {
        return;
    };
    let operations: Vec<_> = trades.iter().map(Trade::operation).collect();
    let args = json!({"operations":operations,"expected_input_version":version,"preview":true});
    let ticket = a.send_ticket("ui.review.plan", args, "custody.payments.plan");
    let p = &mut a.custody.payments;
    (p.error, p.booked) = (None, 0);
    p.plan = Some(Plan {
        trades,
        artifact: None,
        key: review::model::uuid(),
        pending: Some(ticket),
        applying: false,
    });
}

fn book(a: &mut App) {
    let plan = a.custody.payments.plan.as_ref();
    let Some(plan) = plan.filter(|p| p.pending.is_none() && p.artifact.is_some()) else {
        return;
    };
    let args = json!({"artifact":plan.artifact,"idempotency_key":plan.key});
    let ticket = a.send_ticket("ui.review.apply", args, "custody.payments.apply");
    a.custody.payments.error = None;
    if let Some(plan) = &mut a.custody.payments.plan {
        plan.pending = Some(ticket);
        plan.applying = true;
    }
}

/// Back from the approval to the list, unless the booking is under way.
pub fn back(a: &mut App) -> bool {
    let p = &mut a.custody.payments;
    if p.picker.take().is_some() {
        return true;
    }
    p.plan.take_if(|plan| !plan.applying).is_some()
}

fn choose(_: &mut App, tx: &mut Tx) {
    let opts = rune::FileDialogOptions {
        title: t("sourceFunds:bank.pickTitle"),
        ..Default::default()
    }
    .filter(t("sourceFunds:bank.fileFilter"), &["xml", "csv"]);
    tx.open_file(opts, |a: &mut App, result, _: &mut Tx| match result {
        Ok(Some(file)) if visible(a) => {
            change(a, |p| p.file = Some(file.to_string_lossy().into_owned()));
        }
        Err(e) if visible(a) => a.custody.payments.error = Some(e.0),
        _ => {}
    });
}

/// A new question starts on its first page.
fn change(a: &mut App, edit: impl FnOnce(&mut State)) {
    let p = &mut a.custody.payments;
    edit(p);
    p.starts.clear();
    p.booked = 0;
}

fn txt(key: &str) -> String {
    t(&format!("review:payments.{key}"))
}
fn count(key: &str, n: u64) -> String {
    crate::i18n::tc(&format!("review:payments.{key}"), n as usize, &[])
}

/// The trade as one of the events that Matches draws.
fn event(trade: &Trade) -> Value {
    let (payment, m) = (&trade.row["payment"], &trade.movement);
    let paid = s(payment, "amount");
    let units: u128 = s(m, "principal_msat").parse().unwrap_or(0);
    let unit = 100_000_000_000;
    let coins = json!({"asset":m["asset"],"amount":format!("{}.{:011}",units/unit,units%unit)
        .trim_end_matches('0').trim_end_matches('.')});
    let money = json!({"asset":payment["currency"],"amount":paid.trim_start_matches('-'),"basis":"payment"});
    let mut event = if paid.starts_with('-') {
        json!({"kind":"buy","out":money,"in":coins})
    } else {
        json!({"kind":"sell","out":coins,"in":money})
    };
    event["effective_premium_pct"] = m["premium_percent"].clone();
    if event["kind"] == "sell" && s(m, "fee_msat") != "0" {
        event["fees"] = json!([{"kind":"observed","asset":m["asset"],"msat":m["fee_msat"]}]);
    }
    event
}

/// What speaks against the trade. The owner decides it alone.
fn doubts(trade: &Trade) -> Vec<String> {
    let n = |key: &str| trade.row[key].as_u64().unwrap_or(0);
    let mut doubts = Vec::new();
    if n("candidates") > 1 {
        doubts.push(count("candidates", n("candidates")));
    }
    if n("rivals") > 0 {
        doubts.push(count("rivals", n("rivals")));
    }
    let old = &trade.operation()["trade"]["replaces"];
    if old.is_object() {
        let currency = s(old, "currency");
        let price = match s(old, "value") {
            "" => amount(s(old, "rate"), &format!("{currency}/BTC")),
            value => amount(value, currency),
        };
        doubts.push(tr("review:payments.replaces", &[("price", &price)]));
    }
    doubts
}

fn entry(tk: &Tk, marks: AssetMarks<'_>, trade: &Trade, width: f32, tail: Option<El>) -> El {
    let wide = width >= tk.r(43.);
    let (payment, m) = (&trade.row["payment"], &trade.movement);
    let name = match s(&trade.row, "counterparty_name") {
        "" => l(s(&event(trade), "kind")),
        name => name.to_owned(),
    };
    let paid = tr(
        "review:payments.paid",
        &[("date", &date(s(payment, "booking_date")))],
    );
    let moved = format!("{} · {}", s(m, "wallet"), date(s(m, "occurred_at")));
    let meta = col()
        .min_w(0.)
        .gap(tk.r(0.125))
        .child(strong(tk, name).font(tk.tsm(500.)))
        .child(hint(tk, paid))
        .child(hint(tk, moved));
    let event = event(trade);
    let end = row()
        .center_y()
        .justify_end()
        .gap(tk.r(0.75))
        .child(badge(tk, &event))
        .children(tail);
    let sides = if wide { tk.r(28.) } else { 0. };
    let line = pairing::line(
        tk,
        if wide { meta.w(tk.r(13.)) } else { meta },
        flow(tk, marks, &event, None, width - tk.r(1.3) - sides),
        if wide { end.w(tk.r(13.)) } else { end },
        wide,
    );
    col()
        .w_full()
        .px(tk.r(0.65))
        .py(tk.r(0.625))
        .gap(tk.r(0.25))
        .border_sides([0., 0., 1., 0.], tk.fg.alpha(0.055))
        .child(line.w_full())
        .children(doubts(trade).into_iter().map(|d| hint(tk, d)))
}

fn listed(tk: &Tk, marks: AssetMarks<'_>, p: &State, trades: Vec<Trade>, width: f32) -> El {
    let rows = trades.into_iter().enumerate().map(|(i, trade)| {
        let shown = trade.clone();
        let tail = if trade.alone() {
            action(
                tk,
                format!("payments-check-{i}"),
                Variant::Outline,
                None,
                &txt("check"),
                true,
            )
            .on_press(move |a: &mut App| prepare(a, vec![trade.clone()]))
        } else {
            let op = trade.operation().clone();
            let on = p.picked.contains(&op);
            let name = format!("{} {}", txt("pick"), s(&trade.row, "counterparty_name"));
            review::kit::checkbox(tk, format!("payments-pick-{i}"), on, true, name).on_press(
                move |a: &mut App| {
                    let picked = &mut a.custody.payments.picked;
                    match picked.iter().position(|o| *o == op) {
                        Some(at) => drop(picked.remove(at)),
                        None => picked.push(op.clone()),
                    }
                },
            )
        };
        entry(tk, marks, &shown, width, Some(tail)).key(format!("payments-row-{i}"))
    });
    col().key("payments-rows").w_full().children(rows)
}

fn action(
    tk: &Tk,
    key: impl Into<String>,
    variant: Variant,
    glyph: Option<&'static rune::Icon>,
    label: &str,
    on: bool,
) -> El {
    button(tk, key, variant, Size::Sm, glyph, label, on)
}

fn choice(tk: &Tk, key: &str, label: String, items: Vec<c::Seg>) -> El {
    c::seg_tabs(tk, key, label, false, items)
}

/// Where the payments come from, and how far a trade may be away.
fn toolbar(app: &App, tk: &Tk, p: &State, layer: &mut Vec<El>) -> El {
    let sources = [
        (Source::File, "file"),
        (Source::Saved, "saved"),
        (Source::Typed, "typed"),
    ]
    .map(|(source, key)| {
        c::Seg::new(
            format!("payments-{key}"),
            txt(key),
            p.source == source,
            move |a| change(a, |p| p.source = source),
        )
    });
    let mut left = row()
        .center_y()
        .flex_wrap()
        .gap(tk.r(0.5))
        .child(
            ui::icon_button(tk, "payments-back", &I::ARROW_LEFT, &t("nav:book.swaps"))
                .on_press(|a: &mut App| a.navigate(crate::custody::route::HOME)),
        )
        .child(choice(tk, "payments-source", txt("source"), sources.into()));
    if p.source == Source::File && p.file.is_some() {
        left = left.child(file_button(tk, Variant::Outline));
    }
    if p.source == Source::Typed {
        let sides = [(false, "buy"), (true, "sell")].map(|(sold, key)| {
            c::Seg::new(
                format!("payments-{key}"),
                l(key),
                p.sold == sold,
                move |a| change(a, |p| p.sold = sold),
            )
        });
        let label = tr(
            "review:payments.amount",
            &[("currency", &format::book_currency(app))],
        );
        let input = kit::input(
            tk,
            "payments-amount",
            &p.amount,
            &label,
            &label,
            |a| &mut a.custody.payments.amount,
            tk.r(2.),
        );
        let shown = if p.date.is_empty() {
            txt("date")
        } else {
            date(&p.date)
        };
        let day = p.date.clone();
        left = left
            .child(choice(tk, "payments-side", txt("typed"), sides.into()))
            .child(input.w(tk.r(9.)))
            .child(
                ui::button::trigger(tk, DATE, Some(&I::CALENDAR_DAYS), &shown, true)
                    .expanded(p.picker.is_some())
                    .on_press(move |a: &mut App| dates::toggle_open(a, PICKER, DATE, &day)),
            );
        dates::mount(
            app,
            tk,
            layer,
            PICKER,
            DATE,
            &txt("date"),
            &p.date,
            false,
            |a, day| change(a, |p| p.date = day),
        );
    }
    let days = [1, 3, 7].map(|n| {
        c::Seg::new(
            format!("payments-days-{n}"),
            format!("± {n}"),
            p.days.unwrap_or(3) == n,
            move |a| change(a, |p| p.days = Some(n)),
        )
    });
    let days = row()
        .center_y()
        .gap(tk.r(0.5))
        .child(hint(tk, txt("days")).a11y_hidden())
        .child(choice(tk, "payments-days", txt("days"), days.into()));
    line(tk).child(left).child(days)
}

fn file_button(tk: &Tk, variant: Variant) -> El {
    action(
        tk,
        "payments-choose",
        variant,
        Some(&I::FILE_UP),
        &txt("choose"),
        true,
    )
    .on_press(choose)
}

/// Moves through a long statement. Ticks belong to the page they were made on.
fn pager(tk: &Tk, p: &State, data: &Value) -> El {
    let next = data["next_offset"].as_u64();
    let start = p.starts.last().copied().unwrap_or(0);
    let total = data["total"].as_u64().unwrap_or(0);
    let range = tr(
        "review:payments.range",
        &[
            ("from", &format::count((start + 1).min(total) as usize)),
            ("to", &format::count(next.unwrap_or(total) as usize)),
            ("total", &format::count(total as usize)),
        ],
    );
    let step = |key: &str, glyph, label, on: bool| {
        ui::icon_button(tk, key, glyph, &pay(label))
            .disabled(!on)
            .focusable(on)
            .opacity(if on { 1. } else { 0.4 })
    };
    let more = start > 0 || next.is_some();
    row()
        .center_y()
        .gap(tk.r(0.25))
        .child(hint(tk, range))
        .children(
            more.then(|| {
                [
                    step("payments-prev", &I::CHEVRON_LEFT, "prevPage", start > 0).on_press(
                        |a: &mut App| {
                            a.custody.payments.starts.pop();
                        },
                    ),
                    step(
                        "payments-next",
                        &I::CHEVRON_RIGHT,
                        "nextPage",
                        next.is_some(),
                    )
                    .on_press(move |a: &mut App| a.custody.payments.starts.extend(next)),
                ]
            })
            .into_iter()
            .flatten(),
        )
}

/// What the trades change, before anything is saved.
fn approval(tk: &Tk, marks: AssetMarks<'_>, p: &State, plan: &Plan, width: f32) -> El {
    let n = plan.trades.len() as u64;
    let ready = plan.artifact.is_some() && plan.pending.is_none();
    let buttons = row()
        .gap(tk.r(0.5))
        .child(
            action(
                tk,
                "payments-cancel",
                Variant::Ghost,
                None,
                &txt("back"),
                !plan.applying,
            )
            .on_press(|a: &mut App| {
                back(a);
            }),
        )
        .child(
            ui::button::button_busy(
                tk,
                "payments-book",
                Variant::Default,
                Size::Sm,
                plan.pending.is_some(),
                Some(&I::CHECK),
                &count("book", n),
                ready,
            )
            .on_press(book),
        );
    let tax = plan.artifact.as_ref();
    col()
        .key("payments-approval")
        .w_full()
        .gap(tk.r(0.75))
        .child(strong(tk, count("confirm", n)).role("heading").level(2))
        .child(
            col()
                .w_full()
                .children(plan.trades.iter().map(|t| entry(tk, marks, t, width, None))),
        )
        .children(tax.and_then(|artifact| review::tax_delta(tk, artifact, false)))
        .children(failure(tk, p))
        .child(line(tk).child(hint(tk, txt("effect"))).child(buttons))
}

fn failure(tk: &Tk, p: &State) -> Option<El> {
    let error = p.error.clone()?;
    Some(ui::feedback::field_error(tk, error, true))
}

pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    let page = c::shell(tk).key("payments");
    let h = c::free_h(app, tk);
    let note = |key: &'static str, glyph, title: String, body: String, button| {
        c::centered(tk, key, glyph, tk.muted_fg, title, body, button, h)
    };
    if !visible(app) {
        let (title, body) = (l("hidden"), pay("hidden"));
        return page.child(note("payments-hidden", &I::EYE_OFF, title, body, None));
    }
    let p = &app.custody.payments;
    let width = cx
        .layout_size("app-main")
        .map_or(app.shell.window_w, |[w, _]| w);
    let width = (width - 2. * tk.page_pad()).max(0.);
    let marks = AssetMarks {
        app,
        scale: cx.env().scale,
    };
    if let Some(plan) = &p.plan {
        return page.child(approval(tk, marks, p, plan, width));
    }
    let done = (p.booked > 0).then(|| {
        let done = count("booked", p.booked as u64);
        ui::tag(tk, tk.good.text, Some(&I::CIRCLE_CHECK), done).role("status")
    });
    let page = page
        .child(toolbar(app, tk, p, layer))
        .children(done)
        .children(failure(tk, p));
    let Some(data) = &p.data else {
        if p.reading.is_some() {
            return page.child(
                col()
                    .w_full()
                    .min_h(h)
                    .center()
                    .child(ui::loading(tk.r(1.5), tk.muted_fg)),
            );
        }
        let start = (p.source == Source::File).then(|| file_button(tk, Variant::Default));
        let body = txt(if start.is_some() {
            "fileHint"
        } else {
            "typedHint"
        });
        return page.child(note(
            "payments-start",
            &I::LANDMARK,
            txt("title"),
            body,
            start,
        ));
    };
    let trades = trades(data);
    let skipped = [
        ("other_currency", "otherCurrency"),
        ("too_many_movements", "tooMany"),
    ]
    .into_iter()
    .filter_map(|(why, key)| {
        let own = arr(data, "rows")
            .iter()
            .filter(|r| r["reason"] == why)
            .count() as u64;
        let n = data["skipped"][why].as_u64().unwrap_or(own);
        (n > 0).then(|| hint(tk, count(key, n)))
    });
    let picked: Vec<_> = trades
        .iter()
        .filter(|t| p.picked.contains(t.operation()))
        .cloned()
        .collect();
    let n = picked.len() as u64;
    let review = action(
        tk,
        "payments-review",
        Variant::Default,
        None,
        &count("review", n),
        n > 0,
    )
    .on_press(move |a: &mut App| prepare(a, picked.clone()));
    let notes = col()
        .gap(tk.r(0.25))
        .children(data["total"].is_u64().then(|| pager(tk, p, data)))
        .children(skipped);
    let head = line(tk)
        .child(notes)
        .children(trades.iter().any(|t| !t.alone()).then_some(review));
    let body = if trades.is_empty() {
        note(
            "payments-empty",
            &I::ARROW_RIGHT_LEFT,
            txt("empty"),
            txt("emptyHint"),
            None,
        )
    } else {
        listed(tk, marks, p, trades, width)
    };
    page.child(head).child(body)
}

/// Scenes: the page as if the statement had just been read.
pub(super) fn sample(a: &mut App, step: &str) {
    match step {
        "typed" => change(a, |p| p.source = Source::Typed),
        "list" | "approval" => change(a, |p| p.file = Some("statement.csv".into())),
        _ => return,
    }
    let asked = question(a);
    let p = &mut a.custody.payments;
    p.asked = asked;
    if step != "typed" {
        let data = scenes::statement();
        let trades = trades(&data);
        p.picked = vec![trades[0].operation().clone()];
        p.plan = (step == "approval").then(|| Plan {
            trades,
            artifact: Some(Value::Null),
            key: String::new(),
            pending: None,
            applying: false,
        });
        p.data = Some(data);
    }
}

#[cfg(test)]
mod tests;
