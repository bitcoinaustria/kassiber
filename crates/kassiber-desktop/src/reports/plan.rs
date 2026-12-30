//! A planned sale: one row of the current tax year on Reports, and an answer in the search
//! ("sell 0.5"). Both ask the core what a sale would cost that has not happened
//! (docs/reference/tax-variants.md#planning-a-sale). The row's figures join the year's tiles
//! while it is open. Nothing is booked, stored or exported, and the reads are local.
use rune::{El, TextEdit, TextStyle, Tx, col, row, text};
use rune_kit::TextInput;
use serde_json::{Value, json};

use super::ledger::exit_tax::inks;
use super::report::{country, model::Report};
use crate::app::{App, Reply};
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::txdetail::widgets::form_kit;
use crate::ui::table::{EDGE, text_width};

const TAG: &str = "reports.plan.";
/// How long typing rests before it is asked about.
const SETTLE: f64 = 0.4;
/// An answer that takes longer than this fades the old one.
const SLOW: f64 = 0.35;
/// Sales listed before "+n smaller".
const LISTED: usize = 5;

/// Which of the two plans: the row on Reports, or the search's.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Which {
    Row,
    Search,
}

/// One question about a sale and its answer.
#[derive(Default)]
struct Plan {
    amount: TextEdit,
    price: TextEdit,
    /// When (`App::clock`) the draft is asked about.
    due: Option<f64>,
    asked: f64,
    pending: Option<crate::app::Ticket>,
    submitted: Value,
    /// The question `result` answers; a later one may be on its way.
    answered: Value,
    result: Value,
    error: Option<String>,
}

#[derive(Default)]
pub struct Ui {
    /// The row is open and counts in the year's figures.
    open: bool,
    /// Its sales are listed.
    listed: bool,
    /// Opened from the search: Reports turns to the sale's year once the answer names it.
    seek: bool,
    row: Plan,
    search: Plan,
    /// The search text the search plan is about.
    query: String,
    book: Option<String>,
    generation: u64,
    busy: bool,
}

fn label(key: &str) -> String {
    t(&format!("reports:plan.{key}"))
}

fn say(key: &str, values: &[(&str, &str)]) -> String {
    tr(&format!("reports:plan.{key}"), values)
}

impl Plan {
    /// Drops what an earlier state of the book answered and keeps the draft.
    fn invalidate(&mut self) {
        self.pending = None;
        self.submitted = Value::Null;
        self.answered = Value::Null;
        self.result = Value::Null;
        self.error = None;
    }

    /// The question the draft asks; without an amount, how much sells tax-free.
    fn sell(&self) -> Option<Value> {
        let mut sell = json!({});
        if !self.amount.text.trim().is_empty() {
            sell["amount"] = json!(parse_amount(&self.amount.text)?);
        } else if self.result.is_object() {
            // Cleared to type another one.
            return None;
        }
        if !self.price.text.trim().is_empty() {
            sell["price"] = json!(super::ledger::exit_tax::parse_price(&self.price.text)?);
        }
        Some(sell)
    }

    /// The cheapest way to sell, once it is known.
    fn best(&self) -> Option<&Value> {
        Some(&self.result["best"]).filter(|best| best.is_object())
    }
}

impl Ui {
    fn plan(&mut self, which: Which) -> &mut Plan {
        match which {
            Which::Row => &mut self.row,
            Which::Search => &mut self.search,
        }
    }

    /// Whether a request tagged `tag` only refreshes a number that already shows.
    pub(crate) fn follows_up(&self, tag: &str) -> bool {
        match tag.strip_prefix(TAG) {
            Some("row") => self.row.result.is_object(),
            Some(_) => true,
            None => false,
        }
    }
}

/// A book switch drops the plans. A sync, a journal run or an edit drops their answers. The
/// open row and the open search ask whenever a draft has no answer yet, one question at a time.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let book = app
        .read("ui.profiles.snapshot")
        .and_then(|p| p["activeProfileId"].as_str())
        .map(str::to_owned);
    let busy = app.busy.processing || app.busy.syncing;
    let (generation, clock) = (app.book_generation, app.clock);
    let visible = !app.locked && !app.prefs.hide_sensitive();
    let searching = visible && app.shell.popup == Some(crate::shell::Popup::Search);
    let text = if searching {
        app.shell.search.text.trim().to_owned()
    } else {
        String::new()
    };
    let ui = &mut app.reports.plan;
    let mut changed = false;
    if app.locked || book.is_some() && ui.book.is_some() && ui.book != book {
        changed = ui.open;
        *ui = Ui::default();
    } else if ui.generation != generation || ui.busy && !busy {
        for plan in [&mut ui.row, &mut ui.search] {
            changed |= !plan.result.is_null() || plan.pending.is_some();
            plan.invalidate();
            plan.due = Some(clock);
        }
    }
    if book.is_some() {
        ui.book = book;
    }
    ui.generation = generation;
    ui.busy = busy;
    if ui.query != text {
        ui.query = text;
        let plan = &mut ui.search;
        match asked_for(&ui.query) {
            Some((Some(amount), price)) => {
                plan.amount = TextEdit::new(amount);
                plan.price = TextEdit::new(price.unwrap_or_default());
                plan.error = None;
                plan.due = Some(clock + SETTLE);
            }
            _ => ui.search = Plan::default(),
        }
        changed = true;
    }
    let row = ui.open && visible && app.route.path() == "/reports";
    if row
        && ui.seek
        && let Some(year) = ui.row.result["year"].as_i64()
    {
        ui.seek = false;
        // A book without entries this year would open on an earlier one.
        app.reports.report.year = i32::try_from(year).ok();
        changed = true;
    }
    // A refresh drops the search's answer as well; only a query about a sale asks again.
    let asking = matches!(asked_for(&ui.query), Some((Some(_), _)));
    for (which, wanted) in [(Which::Row, row), (Which::Search, searching && asking)] {
        let plan = app.reports.plan.plan(which);
        if !wanted {
            continue;
        }
        let wake = |tx: &mut Tx, at: f64| {
            tx.wake_after(std::time::Duration::from_secs_f64((at - clock).max(0.0)));
        };
        if plan.pending.is_some() {
            if clock < plan.asked + SLOW {
                wake(tx, plan.asked + SLOW);
            }
        } else if let Some(due) = plan.due {
            if clock >= due {
                ask(app, which);
                changed = true;
            } else {
                wake(tx, due);
            }
        }
    }
    changed
}

/// What a search asks to sell: "sell 0.5", "verkaufe 0,5 BTC zu 90.000". `None` when it is
/// about something else, and no amount when only the word is there.
fn asked_for(query: &str) -> Option<(Option<String>, Option<String>)> {
    let mut sells = false;
    let mut numbers = Vec::new();
    for word in query.split_whitespace() {
        let lower = word.to_lowercase();
        // Only a currency goes: a sign or anything else must not change the amount asked about.
        let number = lower
            .trim_start_matches(['₿', '€', '$', '£'])
            .trim_end_matches("btc")
            .trim_end_matches("eur")
            .trim_end_matches(['₿', '€', '$', '£']);
        if ["sell", "verkauf"]
            .iter()
            .any(|verb| lower.starts_with(verb))
        {
            sells = true;
        } else if number.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '.' | ',')) {
            numbers.push(number.to_owned());
        } else if ![
            "btc", "bitcoin", "at", "for", "zu", "um", "bei", "€", "₿", "eur", "euro",
        ]
        .contains(&lower.as_str())
        {
            // A wallet or a counterparty by that name, perhaps.
            return None;
        }
    }
    let mut numbers = numbers.into_iter();
    let (amount, price) = (numbers.next(), numbers.next());
    let unreadable = amount.as_deref().is_some_and(|n| parse_amount(n).is_none())
        || price
            .as_deref()
            .is_some_and(|n| super::ledger::exit_tax::parse_price(n).is_none());
    if !sells || unreadable || numbers.next().is_some() {
        return None;
    }
    Some((amount, price))
}

/// A typed amount as plain decimal text: one `,` or `.` is the decimal mark,
/// and nothing finer than the core's smallest unit passes.
fn parse_amount(raw: &str) -> Option<String> {
    let text = raw.trim().replace(',', ".");
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    let positive = text.bytes().any(|b| matches!(b, b'1'..=b'9'));
    (positive && whole.len() <= 8 && fraction.len() <= 11 && digits(whole) && digits(fraction))
        .then(|| {
            let whole = if whole.is_empty() { "0" } else { whole };
            if fraction.is_empty() {
                whole.to_owned()
            } else {
                format!("{whole}.{fraction}")
            }
        })
}

fn edited(a: &mut App) {
    let due = a.clock + SETTLE;
    let plan = &mut a.reports.plan.row;
    plan.error = None;
    plan.due = Some(due);
}

/// A whole price without its currency sign, as the field writes and reads it.
fn price_text(price: f64, currency: &str) -> String {
    crate::format::fiat_whole(price, currency)
        .trim_matches(|c: char| !c.is_ascii_digit())
        .to_owned()
}

/// The current price as a field shows it.
fn market(a: &App) -> String {
    let currency = crate::format::book_currency(a);
    a.snapshot()
        .filter(|s| s.fiat_currency() == currency)
        .map(|s| s.rate())
        .filter(|rate| *rate > 0.0)
        .map(|rate| price_text(rate, &currency))
        .unwrap_or_default()
}

/// Asks for the draft; one that is still being typed ("0,") keeps the last answer.
fn ask(a: &mut App, which: Which) {
    let clock = a.clock;
    if a.reports.plan.plan(which).pending.is_some() {
        return;
    }
    if a.reports.plan.plan(which).price.text.trim().is_empty() {
        a.reports.plan.plan(which).price = TextEdit::new(market(a));
    }
    let plan = a.reports.plan.plan(which);
    plan.due = None;
    let Some(sell) = plan.sell() else { return };
    if plan.answered == sell && plan.result.is_object() {
        // Known already: the search shows it instead of "Calculating…".
        a.shell.search_answered();
        return;
    }
    let scope = a.expected_scope();
    let args = json!({
        "profile_id": scope["profile_id"], "expected_scope": scope, "compare": { "sell": sell },
    });
    let tag = match which {
        Which::Row => "reports.plan.row",
        Which::Search => "reports.plan.search",
    };
    let ticket = a.send_ticket("ui.profiles.settings", args, tag);
    let plan = a.reports.plan.plan(which);
    plan.pending = Some(ticket);
    plan.asked = clock;
    plan.submitted = sell;
    plan.error = None;
}

pub fn on_reply(a: &mut App, tag: &str, r: &Reply) {
    let which = match tag.strip_prefix(TAG) {
        Some("row") => Which::Row,
        Some("search") => Which::Search,
        _ => return,
    };
    let ticket = a.reports.plan.plan(which).pending.take();
    if ticket.as_ref().is_some_and(|ticket| ticket.answers(a)) {
        answered(a, which, r);
        a.shell.search_answered();
    } else {
        a.reports.plan.plan(which).pending = ticket;
    }
}

fn answered(a: &mut App, which: Which, r: &Reply) {
    let book = a.expected_scope()["profile_id"].clone();
    let currency = crate::format::book_currency(a);
    let clock = a.clock;
    let plan = a.reports.plan.plan(which);
    plan.pending = None;
    if r.error.is_some() {
        plan.result = Value::Null;
        plan.error = Some(match r.error_detail["code"].as_str() {
            Some("nothing_to_sell") => label("nothing"),
            Some("booked_result_changes") => label("changesBooked"),
            Some("validation") if plan.submitted.get("price").is_none() => label("noPrice"),
            Some("validation") => label("invalid"),
            _ => super::books::settings::refused(r),
        });
        return;
    }
    let answer = &r.data["planned_sale"];
    if r.data["profile_id"] != book || !answer.is_object() {
        plan.error = Some(t("reports:sale.stale"));
        return;
    }
    let stack = &answer["stack"];
    let total = msat(&stack["tax_free_msat"]) + msat(&stack["rest_msat"]);
    if !answer["best"].is_object() && total > 0 {
        // More than there is: all of it, unless another amount was typed meanwhile.
        if plan
            .sell()
            .is_some_and(|draft| draft["amount"] == plan.submitted["amount"])
        {
            plan.amount = TextEdit::new(written(total));
        }
        plan.due.get_or_insert(clock);
        return;
    }
    let first = plan.submitted.get("amount").is_none();
    plan.result = answer.clone();
    plan.answered = plan.submitted.clone();
    if first && plan.amount.text.is_empty() {
        plan.amount = TextEdit::new(written(msat(&answer["amount_msat"])));
        plan.due = Some(clock);
    }
    let price = number(&answer["price"]);
    if price > 0.0 && plan.submitted.get("price").is_none() && plan.price.text.trim().is_empty() {
        // The core fell back to the last booked price: show it, and count with what shows.
        plan.price = TextEdit::new(price_text(price, &currency));
        plan.due = Some(clock);
    }
}

fn msat(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}
fn number(v: &Value) -> f64 {
    v.as_str().and_then(|n| n.parse().ok()).unwrap_or(0.0)
}

/// `msat` in BTC as the field writes it: whole satoshis, rounded down, and finer only for less
/// than one. With a point in every language, as the amounts beside it.
fn written(msat: u64) -> String {
    const BTC: u64 = 100_000_000_000;
    let msat = if msat < 1000 {
        msat
    } else {
        msat / 1000 * 1000
    };
    let text = format!("{}.{:011}", msat / BTC, msat % BTC);
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// What a planned sale adds to the current year's figures.
pub(super) struct Added {
    pub proceeds: f64,
    pub basis: f64,
    pub gain: f64,
    /// None where Kassiber has no estimate.
    pub tax: Option<f64>,
}

/// The planned sale in the figures of `year`, while its row is open and answered.
pub(super) fn added(app: &App, year: i32) -> Option<Added> {
    let ui = &app.reports.plan;
    if !ui.open || app.prefs.hide_sensitive() || ui.row.result["year"] != year {
        return None;
    }
    let best = ui.row.best()?;
    Some(Added {
        proceeds: number(&best["proceeds"]),
        basis: number(&best["basis"]),
        gain: number(&best["gain"]),
        tax: best["tax_eur_cents"].as_i64().map(|c| c as f64 / 100.0),
    })
}

/// "+ € 15.294 tax", or the gain where Kassiber has no estimate.
fn cost(best: &Value, currency: &str) -> String {
    let whole = |value: f64| crate::format::fiat_whole(value, currency);
    match best["tax_eur_cents"].as_i64() {
        Some(cents) => match (cents as f64 / 100.0).round() {
            tax if tax > 0.0 => say("tax", &[("amount", &whole(tax))]),
            tax if tax < 0.0 => say("saves", &[("amount", &whole(-tax))]),
            _ => label("free"),
        },
        None => say("gain", &[("amount", &whole(number(&best["gain"])))]),
    }
}

fn keeps(best: &Value, currency: &str) -> String {
    let (key, value) = if best["net"].is_string() {
        ("keeps", &best["net"])
    } else {
        ("proceeds", &best["proceeds"])
    };
    let amount = crate::format::fiat_whole(number(value), currency);
    say(key, &[("amount", &amount)])
}

/// A search result about a sale: its title, its detail, and whether it can be opened.
pub(crate) fn found(app: &App) -> Option<(String, String)> {
    let query = app.shell.search.text.trim();
    let (amount, _) = asked_for(query)?;
    if app.locked || app.prefs.hide_sensitive() || app.snapshot().is_none() {
        return None;
    }
    let ui = &app.reports.plan;
    let currency = crate::format::book_currency(app);
    let Some(amount) = amount else {
        return Some((label("title"), label("hint")));
    };
    let plan = &ui.search;
    let sale = |amount: &str, price: &str| {
        let price = format!("{}\u{a0}{price}", crate::format::symbol(&currency));
        say(
            "terms",
            &[("amount", &format!("₿\u{a0}{amount}")), ("price", &price)],
        )
    };
    if ui.query != query {
        return Some((say("sell", &[("amount", &amount)]), label("working")));
    }
    if let Some(error) = &plan.error {
        return Some((say("sell", &[("amount", &amount)]), error.clone()));
    }
    let current = plan.pending.is_none() && plan.due.is_none();
    Some(match plan.best().filter(|_| current) {
        Some(best) => (
            keeps(best, &currency),
            format!(
                "{} · {}",
                cost(best, &currency),
                sale(&plan.amount.text, &plan.price.text)
            ),
        ),
        None => (say("sell", &[("amount", &amount)]), label("working")),
    })
}

/// Opens the search's sale as the planned row on Reports.
pub(crate) fn open_found(a: &mut App) {
    let ui = &mut a.reports.plan;
    let mut plan = std::mem::take(&mut ui.search);
    if plan.sell().is_none_or(|sell| sell != plan.answered) {
        // The figures are still those of an earlier text.
        plan.invalidate();
    }
    ui.query.clear();
    ui.open = true;
    ui.listed = false;
    ui.seek = true;
    // An answer under way belongs to the search; the row asks for itself.
    ui.row = Plan {
        due: Some(a.clock),
        pending: None,
        ..plan
    };
    crate::shell::go(a, "/reports");
}

fn toggle(a: &mut App) {
    let clock = a.clock;
    let ui = &mut a.reports.plan;
    ui.open = !ui.open;
    if ui.open && !ui.row.result.is_object() {
        ui.row.due = Some(clock);
    }
}

/// A number in the sentence that is typed over.
fn word(
    tk: &Tk,
    style: TextStyle,
    key: &'static str,
    name: String,
    sign: &str,
    value: &TextEdit,
    edit: fn(&mut App) -> &mut TextEdit,
) -> El {
    let shown = if value.text.is_empty() {
        "0"
    } else {
        &value.text
    };
    let kit = form_kit(tk);
    // The kit pads the text on both sides; the sentence spaces it itself.
    let pad = kit
        .metrics
        .field
        .as_ref()
        .map_or(0.0, |field| field.padding_x);
    let input = TextInput::new(value)
        .plain()
        .label(name)
        .height(style.size * 1.5)
        .text_style(style)
        .on_edit(edit)
        .on_change(|a: &mut App, _: &mut Tx| edited(a))
        .on_submit(|a: &mut App, _: &mut Tx| ask(a, Which::Row))
        .build(&kit)
        .key(key)
        .w(text_width(shown, style) + 2.0 * pad + 2.0)
        .ml(-pad)
        .mr(-pad - 2.0);
    row()
        .center_y()
        .child(text(format!("{sign}\u{a0}")).font(style).color(tk.fg))
        .child(input)
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.fg.alpha(0.35))
}

/// "Sale of ₿ 0.5 at € 78.122" with both numbers typed in place.
fn sentence(app: &App, tk: &Tk, currency: &str) -> El {
    const SLOTS: [char; 2] = ['\u{1}', '\u{2}'];
    let plan = &app.reports.plan.row;
    let style = tk.tsm(400.0).features("'tnum' 1");
    let strong = TextStyle {
        weight: 500.0,
        ..style
    };
    let whole = say("line", &[("amount", "\u{1}"), ("price", "\u{2}")]);
    let mut line = row().center_y().flex_wrap().min_w(0.0);
    for piece in whole.split_inclusive(SLOTS) {
        let words = piece.trim_end_matches(SLOTS);
        if !words.is_empty() {
            line = line.child(
                text(words.replace(' ', "\u{a0}"))
                    .font(style)
                    .color(tk.muted_fg),
            );
        }
        line = line.children(match piece.chars().last() {
            Some('\u{1}') => Some(word(
                tk,
                strong,
                "plan-amount",
                label("amount"),
                "₿",
                &plan.amount,
                |a| &mut a.reports.plan.row.amount,
            )),
            Some('\u{2}') => Some(word(
                tk,
                strong,
                "plan-price",
                label("price"),
                &crate::format::symbol(currency),
                &plan.price,
                |a| &mut a.reports.plan.row.price,
            )),
            _ => None,
        });
    }
    line
}

/// The row under the current year's figures: closed it is one quiet line.
pub(super) fn section(app: &App, tk: &Tk, r: &Report, year: i32) -> Option<El> {
    if app.prefs.hide_sensitive() || r.needs_journals || r.current_year() != year {
        return None;
    }
    let ui = &app.reports.plan;
    let plan = &ui.row;
    let currency = &r.fiat;
    // A slow question fades the last answer, and so does text that asks nothing yet.
    let old = plan.pending.is_some() && app.clock >= plan.asked + SLOW || plan.sell().is_none();
    let fade = if old { 0.45 } else { 1.0 };
    let best = plan.best().filter(|_| ui.open);
    let title = label("title");
    let mut head = country::disclosure(tk, "rep-plan", ui.open, title.clone()).on_press(toggle);
    if let Some(best) = best {
        let cost = cost(best, currency);
        head = head.label(format!("{title} · {cost}")).child(
            row().grow(1.0).min_w(0.0).w(0.0).justify_end().child(
                text(cost)
                    .font(tk.tsm(500.0).features("'tnum' 1"))
                    .color(
                        if best["tax_eur_cents"]
                            .as_i64()
                            .is_some_and(|cents| cents <= 0)
                        {
                            inks(tk).free_text
                        } else {
                            inks(tk).gain_text
                        },
                    )
                    .opacity(fade)
                    .role("status"),
            ),
        );
    }
    let out = col().key("rep-plan-section").w_full().child(head);
    if !ui.open {
        return Some(out);
    }
    let muted = |s: String| text(s).font(tk.txs(400.0)).color(tk.muted_fg);
    let mut body = col()
        .w_full()
        .px(tk.r(EDGE))
        .pt(tk.r(0.125))
        .pb(tk.r(0.75))
        .gap(tk.r(0.5));
    let mut line = row()
        .w_full()
        .center_y()
        .justify_between()
        .flex_wrap()
        .gap(tk.r(0.75))
        .child(sentence(app, tk, currency));
    if let Some(best) = best {
        line = line.child(
            text(keeps(best, currency))
                .font(tk.tsm(400.0).features("'tnum' 1"))
                .color(tk.fg)
                .opacity(fade),
        );
    } else if plan.error.is_none() {
        line = line.child(muted(label("working")));
    }
    body = body.child(line);
    if let Some(error) = &plan.error {
        body = body.child(muted(error.clone()).wrap().w_full().role("status"));
    }
    if let Some(best) = best {
        body = body.children(sales(app, tk, best, currency, plan));
    }
    Some(out.child(body))
}

/// From which wallets: the largest one and how many more, and all of them on a press.
fn sales(app: &App, tk: &Tk, best: &Value, currency: &str, plan: &Plan) -> Option<El> {
    let mut legs: Vec<&Value> = best["legs"].as_array()?.iter().collect();
    legs.sort_by_key(|leg| std::cmp::Reverse(leg["msat"].as_u64()));
    let name = |leg: &Value| leg["wallet"].as_str().unwrap_or("—").to_owned();
    let first = name(legs.first()?);
    let more = (legs.len() - 1).to_string();
    let from = if legs.len() == 1 {
        say("from", &[("wallet", &first)])
    } else {
        say("fromMore", &[("wallet", &first), ("count", &more)])
    };
    let open = app.reports.plan.listed;
    let style = tk.txs(400.0);
    let mut out = col().w_full().gap(tk.r(0.375)).child(
        row()
            .key("plan-from")
            .center_y()
            .gap(tk.r(0.25))
            .role("button")
            .expanded(open)
            .focusable(true)
            .label(from.clone())
            .hover_group()
            .on_press(|a: &mut App| a.reports.plan.listed = !a.reports.plan.listed)
            .child(text(from).font(style).color(tk.muted_fg).group_color(tk.fg))
            .child(
                crate::ui::ic(
                    if open {
                        &I::CHEVRON_DOWN
                    } else {
                        &I::CHEVRON_RIGHT
                    },
                    tk.r(0.75),
                    tk.muted_fg,
                )
                .a11y_hidden(),
            ),
    );
    if !open {
        return Some(out);
    }
    let ink = inks(tk);
    let smaller = legs.len().saturating_sub(LISTED);
    let split = legs.iter().any(|leg| leg["regime"].is_string());
    for (i, leg) in legs.into_iter().take(LISTED).enumerate() {
        let amount = crate::format::btc(msat(&leg["msat"]) as f64 / 1e11, 8, false);
        let mut line = row()
            .key(format!("plan-leg-{i}"))
            .w_full()
            .center_y()
            .gap(tk.r(0.75))
            .child(
                text(name(leg))
                    .font(style)
                    .color(tk.fg)
                    .truncate_middle()
                    .min_w(0.0)
                    .grow(1.0)
                    .w(0.0),
            );
        if let Some(regime) = leg["regime"].as_str() {
            let (key, ink) = if regime == "neu" {
                ("overview:exitTax.lots.neuTaxable", ink.gain_text)
            } else {
                ("overview:exitTax.lots.altTaxFree", ink.free_text)
            };
            line = line.child(crate::ui::tag(tk, ink, None, t(key)));
        }
        out = out.child(
            line.child(
                row()
                    .min_w(tk.r(7.0))
                    .justify_end()
                    .child(text(amount).font(style.features("'tnum' 1")).color(tk.fg)),
            ),
        );
    }
    let mut notes = Vec::new();
    if smaller > 0 {
        notes.push(say("smaller", &[("count", &smaller.to_string())]));
    }
    let cents = |key: &str| best[key].as_i64();
    if let (Some(now), Some(later)) = (cents("tax_eur_cents"), cents("tax_next_year_eur_cents"))
        && later - now >= 100
    {
        let amount = crate::format::fiat_whole((later - now) as f64 / 100.0, currency);
        let year = (plan.result["year"].as_i64().unwrap_or(0) + 1).to_string();
        notes.push(say("waiting", &[("year", &year), ("amount", &amount)]));
    }
    if split {
        notes.push(label("choose"));
    }
    notes.push(label("estimate"));
    Some(
        out.child(
            text(notes.join(" "))
                .font(style)
                .color(tk.muted_fg)
                .wrap()
                .w_full(),
        ),
    )
}

fn scene(a: &mut App, amount: &str) {
    a.navigate("/reports");
    super::report::prime(a);
    crate::i18n::set_lang(a.prefs.lang);
    a.reports.plan.open = true;
    a.reports.plan.row.amount = TextEdit::new(amount);
    for _ in 0..2 {
        ask(a, Which::Row);
        super::pump_until(a, |a| a.pending.is_empty());
    }
}

pub const SCENES: &[super::Scene] = &[
    ("reports-plan", |a| scene(a, "")),
    ("reports-plan-taxed", |a| {
        scene(a, "11.5");
        a.reports.plan.listed = true;
    }),
    ("search-sale", |a| {
        scene(a, "11.5");
        a.reports.plan.search = std::mem::take(&mut a.reports.plan.row);
        a.reports.plan.open = false;
        a.navigate("/overview");
        a.shell.toggle(crate::shell::Popup::Search);
        a.shell.search = TextEdit::new("sell 11.5");
        a.reports.plan.query = "sell 11.5".into();
    }),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_about_selling_names_an_amount_and_maybe_a_price() {
        let some = |s: &str| Some(s.to_owned());
        for (query, expected) in [
            ("sell 0.5", Some((some("0.5"), None))),
            ("verkaufe 0,5 BTC", Some((some("0,5"), None))),
            (
                "Verkauf ₿11.5 zu €90.000",
                Some((some("11.5"), some("90.000"))),
            ),
            ("2 btc verkaufen", Some((some("2"), None))),
            ("verkaufen", Some((None, None))),
            // Somebody's name, or no sale at all.
            ("sell to Alice 0.5", None),
            ("0.5", None),
            ("verkauf 0", None),
            // Never another amount or price than the one typed.
            ("sell -0.5", None),
            ("sell 0.5 at -90000", None),
            ("sell 1 2 3", None),
            ("sell 0.5btc", Some((some("0.5"), None))),
        ] {
            assert_eq!(asked_for(query), expected, "{query}");
        }
    }

    #[test]
    fn typed_amounts_stay_exact_and_ambiguous_ones_are_refused() {
        for (raw, expected) in [
            ("0,1", Some("0.1")),
            (" .5 ", Some("0.5")),
            ("1.00000000001", Some("1.00000000001")),
            ("1.000000000001", None),
            ("1.000,5", None),
            ("0,0", None),
            ("-1", None),
        ] {
            assert_eq!(parse_amount(raw).as_deref(), expected, "{raw}");
        }
        for (msat, text) in [
            (1_322_965_378_999, "13.22965378"),
            (200_000_000_000, "2"),
            // Less than a satoshi is not rounded to nothing.
            (120, "0.0000000012"),
        ] {
            assert_eq!(written(msat), text);
        }
    }

    fn reply(a: &App, plan: Value) -> Reply {
        let scope = a.expected_scope();
        Reply {
            kind: "ui.profiles.settings".into(),
            data: json!({"profile_id": scope["profile_id"], "planned_sale": plan}),
            error: None,
            error_detail: Value::Null,
            elapsed: std::time::Duration::ZERO,
        }
    }

    fn plan(amount: u64) -> Value {
        json!({"year": 2026, "amount_msat": amount,
            "stack": {"tax_free_msat": 952_419_000_000_u64, "rest_msat": 370_541_000_000_u64},
            "best": {"legs": [], "net": "90.00", "proceeds": "100.00", "basis": "60.00",
                "gain": "40.00", "tax_eur_cents": 1000}})
    }

    #[test]
    fn only_an_open_row_of_the_same_year_joins_the_figures() {
        let mut a = crate::app::tests::quiet_app();
        ask(&mut a, Which::Row);
        let answer = reply(&a, plan(952_419_000_000));
        answered(&mut a, Which::Row, &answer);
        assert_eq!(a.reports.plan.row.amount.text, "9.52419");
        assert!(added(&a, 2026).is_none(), "a closed row changes nothing");
        toggle(&mut a);
        let sum = added(&a, 2026).unwrap();
        assert_eq!(
            (sum.proceeds, sum.basis, sum.gain, sum.tax),
            (100.0, 60.0, 40.0, Some(10.0))
        );
        // Without an estimate the tax tile must not read as "no tax".
        a.reports.plan.row.result["best"]["tax_eur_cents"] = Value::Null;
        assert_eq!(added(&a, 2026).unwrap().tax, None);
        assert!(added(&a, 2025).is_none());
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
        assert!(added(&a, 2026).is_none());
    }

    #[test]
    fn more_than_there_is_becomes_all_of_it_but_a_newer_amount_stays() {
        let mut a = crate::app::tests::quiet_app();
        let mut too_much = plan(5_000_000_000_000);
        too_much["best"] = Value::Null;
        a.reports.plan.row.amount = TextEdit::new("50");
        ask(&mut a, Which::Row);
        let answer = reply(&a, too_much);
        answered(&mut a, Which::Row, &answer);
        assert_eq!(a.reports.plan.row.amount.text, "13.2296");
        a.reports.plan.row.amount = TextEdit::new("50");
        ask(&mut a, Which::Row);
        a.reports.plan.row.amount = TextEdit::new("3");
        answered(&mut a, Which::Row, &answer);
        assert_eq!(a.reports.plan.row.amount.text, "3");
        assert!(a.reports.plan.row.due.is_some());
    }

    #[test]
    fn a_sale_opened_before_its_answer_is_asked_about_again() {
        let mut a = crate::app::tests::quiet_app();
        a.reports.plan.search.amount = TextEdit::new("0.5");
        ask(&mut a, Which::Search);
        let answer = reply(&a, plan(50_000_000_000));
        answered(&mut a, Which::Search, &answer);
        // Another amount, opened while its answer is on the way.
        a.reports.plan.search.amount = TextEdit::new("1");
        ask(&mut a, Which::Search);
        assert!(a.reports.plan.search.pending.is_some());
        open_found(&mut a);
        assert!(added(&a, 2026).is_none(), "the figures of the other amount");
        ask(&mut a, Which::Row);
        assert!(a.reports.plan.row.pending.is_some());
        assert_eq!(a.reports.plan.row.submitted["amount"], "1");
    }

    #[test]
    fn a_refresh_asks_nothing_for_a_search_about_something_else() {
        let mut a = crate::app::tests::quiet_app();
        a.locked = false;
        a.shell.popup = Some(crate::shell::Popup::Search);
        for (query, asks) in [
            ("", false),
            ("alice", false),
            ("sell", false),
            ("sell 0.5", true),
        ] {
            a.shell.search = TextEdit::new(query);
            poll(&mut a, &mut Tx::default());
            a.book_generation += 1;
            poll(&mut a, &mut Tx::default());
            a.clock += 1.0;
            poll(&mut a, &mut Tx::default());
            let pending = a.reports.plan.search.pending.take().is_some();
            assert_eq!(pending, asks, "{query:?}");
        }
    }

    #[test]
    fn a_price_the_core_chose_is_shown_and_counted_with() {
        let mut a = crate::app::tests::quiet_app();
        a.reports.plan.row.amount = TextEdit::new("2");
        ask(&mut a, Which::Row);
        assert!(a.reports.plan.row.submitted.get("price").is_none());
        let mut priced = plan(200_000_000_000);
        priced["price"] = json!("50000.4");
        let answer = reply(&a, priced);
        answered(&mut a, Which::Row, &answer);
        let row = &a.reports.plan.row;
        assert_eq!(row.sell().unwrap()["price"], "50000");
        assert!(row.due.is_some(), "asks again with the price it shows");
    }

    #[test]
    fn a_found_sale_turns_reports_to_its_year_once() {
        let mut a = crate::app::tests::quiet_app();
        a.route = crate::app::Route("/reports".into());
        a.reports.plan.open = true;
        a.reports.plan.seek = true;
        a.reports.plan.row.result = plan(200_000_000_000);
        a.reports.plan.generation = a.book_generation;
        poll(&mut a, &mut Tx::default());
        assert_eq!(a.reports.report.year, Some(2026));
        a.reports.report.year = Some(2024);
        poll(&mut a, &mut Tx::default());
        assert_eq!(
            a.reports.report.year,
            Some(2024),
            "the picker wins afterwards"
        );
    }

    #[test]
    fn a_refusal_keeps_the_draft_and_a_found_sale_opens_as_the_row() {
        let mut a = crate::app::tests::quiet_app();
        a.reports.plan.search.amount = TextEdit::new("2");
        ask(&mut a, Which::Search);
        let answer = reply(&a, plan(200_000_000_000));
        answered(&mut a, Which::Search, &answer);
        open_found(&mut a);
        assert!(added(&a, 2026).is_some());
        assert!(a.reports.plan.search.result.is_null());
        let refusal = Reply {
            data: Value::Null,
            error: Some("Give a price for one BTC.".into()),
            error_detail: json!({"code": "validation"}),
            ..answer
        };
        answered(&mut a, Which::Row, &refusal);
        assert_eq!(a.reports.plan.row.amount.text, "2");
        assert!(a.reports.plan.row.error.is_some() && added(&a, 2026).is_none());
    }
}
