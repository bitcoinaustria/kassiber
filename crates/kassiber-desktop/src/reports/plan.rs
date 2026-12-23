//! Plan a sale (`/plan-sale`), laid out like a wallet's page: a card with the figure and the
//! whole stack as one bar, tax-free part first, then the sales behind it as rows. Dragging
//! across the bar changes how much is sold, and the figure says what stays. The page opens on
//! the largest tax-free sale. The core finds the cheapest way to raise the amount from all
//! wallets (docs/reference/tax-variants.md#planning-a-sale) and never books; the reads are
//! local. The optional Overview widget (`crate::overview::sale`) opens it.
use rune::{Color, Cx, Drag, El, Phase, TextEdit, TextStyle, Tx, col, el, row, text};
use rune_kit::TextInput;
use serde_json::{Value, json};

use super::ledger::{common as lc, exit_tax::inks};
use crate::app::{App, Reply};
use crate::i18n::{t, tr};
use crate::theme::Tk;
use crate::txdetail::widgets::form_kit;
use crate::ui::table::{self as tb, text_width};

pub(crate) const ROUTE: &str = "/plan-sale";
const TAG: &str = "reports.plan";
/// How long typing rests before the page asks. A drag asks as fast as answers come.
const SETTLE: f64 = 0.4;
/// An answer that takes longer than this fades the old one.
const SLOW: f64 = 0.35;
/// Sales listed before "+n smaller".
const LISTED: usize = 6;
/// The strength of what is not sold.
const LEFT: f32 = 0.26;

/// `app.reports.plan`: the amount and price stay while the book is open; an answer only as
/// long as the book's inputs do.
#[derive(Default)]
pub struct Ui {
    amount: TextEdit,
    price: TextEdit,
    /// The first question, how much sells tax-free, has been asked.
    started: bool,
    /// When (`App::clock`) the page asks for the edited draft.
    due: Option<f64>,
    asked: f64,
    pending: Option<crate::app::Ticket>,
    submitted: Value,
    result: Value,
    error: Option<String>,
    /// The core refused the amount or the price itself, so both stay on the page to correct.
    correct: bool,
    book: Option<String>,
    generation: u64,
    busy: bool,
}

pub fn owns(path: &str) -> bool {
    path == ROUTE
}

fn label(key: &str) -> String {
    t(&format!("reports:plan.{key}"))
}

impl Ui {
    /// Drops what an earlier state of the book answered and keeps the draft.
    fn invalidate(&mut self) {
        self.pending = None;
        self.submitted = Value::Null;
        self.result = Value::Null;
        self.error = None;
    }

    /// Whether a request tagged `tag` only refreshes a number the page already shows.
    pub(crate) fn follows_up(&self, tag: &str) -> bool {
        tag == TAG && self.result.is_object()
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
}

/// A book switch starts the page over. A sync, a journal run or an edit drops the answer.
/// The open page asks whenever its draft has no answer yet, one question at a time.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let book = app
        .read("ui.profiles.snapshot")
        .and_then(|p| p["activeProfileId"].as_str())
        .map(str::to_owned);
    let busy = app.busy.processing || app.busy.syncing;
    let generation = app.book_generation;
    let (clock, open) = (app.clock, owns(app.route.path()));
    let ui = &mut app.reports.plan;
    let mut changed = false;
    if book.is_some() && ui.book.is_some() && ui.book != book {
        changed = true;
        *ui = Ui::default();
    } else if ui.generation != generation || ui.busy && !busy {
        changed = !ui.result.is_null() || ui.pending.is_some();
        ui.invalidate();
        ui.due = ui.started.then_some(clock);
    }
    if book.is_some() {
        ui.book = book;
    }
    ui.generation = generation;
    ui.busy = busy;
    if !open {
        return changed;
    }
    if !ui.started && ui.book.is_some() && app.snapshot().is_some() {
        start(app);
        return true;
    }
    let ui = &app.reports.plan;
    let wake = |tx: &mut Tx, at: f64| {
        tx.wake_after(std::time::Duration::from_secs_f64((at - clock).max(0.0)));
    };
    if ui.pending.is_some() {
        if clock < ui.asked + SLOW {
            wake(tx, ui.asked + SLOW);
        }
    } else if let Some(due) = ui.due {
        if clock >= due {
            ask(app);
            changed = true;
        } else {
            wake(tx, due);
        }
    }
    changed
}

/// Opens on the current price and the largest tax-free sale.
fn start(a: &mut App) {
    let currency = crate::format::book_currency(a);
    let rate = a
        .snapshot()
        .filter(|s| s.fiat_currency() == currency)
        .map_or(0.0, |s| s.rate());
    let ui = &mut a.reports.plan;
    ui.started = true;
    if ui.price.text.is_empty() && rate > 0.0 {
        ui.price = TextEdit::new(plain_fiat(rate, &currency));
    }
    ask(a);
}

/// A whole price without its currency sign, as the line writes and reads it.
fn plain_fiat(value: f64, currency: &str) -> String {
    crate::format::fiat_whole(value, currency)
        .chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '\'' | '’'))
        .collect::<String>()
        .trim_matches(|c: char| !c.is_ascii_digit())
        .to_owned()
}

fn edited(a: &mut App) {
    let due = a.clock + SETTLE;
    let ui = &mut a.reports.plan;
    ui.error = None;
    ui.due = Some(due);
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

/// Asks for the draft; one that is still being typed ("0,") keeps the last answer.
fn ask(a: &mut App) {
    let clock = a.clock;
    let ui = &mut a.reports.plan;
    if ui.pending.is_some() {
        return;
    }
    ui.due = None;
    let Some(sell) = ui.sell() else { return };
    if ui.submitted == sell && ui.result.is_object() {
        return;
    }
    let scope = a.expected_scope();
    let args = json!({
        "profile_id": scope["profile_id"], "expected_scope": scope, "compare": { "sell": sell },
    });
    let ticket = a.send_ticket("ui.profiles.settings", args, TAG);
    let generation = a.book_generation;
    let ui = &mut a.reports.plan;
    // The answer belongs to the book as it is now, also before the page's first poll.
    ui.generation = generation;
    ui.pending = Some(ticket);
    ui.asked = clock;
    ui.submitted = sell;
    ui.error = None;
}

pub fn on_reply(a: &mut App, tag: &str, r: &Reply) {
    let mine = a.reports.plan.pending.as_ref();
    if tag != TAG || !mine.is_some_and(|ticket| ticket.answers(a)) {
        return;
    }
    answered(a, r);
}

fn answered(a: &mut App, r: &Reply) {
    let book = a.expected_scope()["profile_id"].clone();
    let clock = a.clock;
    let ui = &mut a.reports.plan;
    ui.pending = None;
    if r.error.is_some() {
        let code = r.error_detail["code"].as_str();
        ui.result = Value::Null;
        ui.correct = code == Some("validation");
        ui.error = Some(match code {
            Some("nothing_to_sell") => label("nothing"),
            Some("validation") if ui.submitted.get("price").is_none() => label("noPrice"),
            _ => super::books::settings::refused(r),
        });
        return;
    }
    if r.data["profile_id"] != book || !r.data["planned_sale"].is_object() {
        ui.error = Some(t("reports:sale.stale"));
        return;
    }
    let plan = &r.data["planned_sale"];
    let asked = number(&ui.submitted["amount"]);
    let total = Stack::of(plan).total();
    if asked > total && total > 0.0 {
        if ui
            .sell()
            .is_none_or(|draft| draft["amount"] != ui.submitted["amount"])
        {
            // The amount was changed meanwhile: that one is asked next.
            ui.due.get_or_insert(clock);
            return;
        }
        // More than there is: settle on all of it, as dragging to the end does.
        if !ui.result.is_object() {
            ui.result = plan.clone();
        }
        slide(a, total, total);
        return;
    }
    if !plan["best"].is_object() {
        ui.error = Some(t("reports:sale.stale"));
        return;
    }
    let first = ui.submitted.get("amount").is_none();
    ui.result = plan.clone();
    ui.correct = false;
    if first && ui.amount.text.is_empty() {
        // The marker starts where tax does, on an amount the line can show in full.
        ui.amount = TextEdit::new(all_of(btc(&ui.result["amount_msat"]), total));
        ui.due = Some(clock);
    }
}

fn btc(msat: &Value) -> f64 {
    msat.as_u64().unwrap_or(0) as f64 / 1e11
}
fn number(v: &Value) -> f64 {
    v.as_str().and_then(|n| n.parse().ok()).unwrap_or(0.0)
}

/// Bitcoin as a headline: two decimals, and three digits that count where the stack is small.
pub(crate) fn short_btc(btc: f64) -> String {
    if btc.abs() >= 1.0 || btc == 0.0 {
        return crate::format::btc(btc, 2, false);
    }
    let digits = 2 - btc.abs().log10().floor() as i32;
    let shown = crate::format::btc(btc, digits.clamp(2, 8) as usize, false);
    shown.trim_end_matches('0').to_owned()
}

/// The book's Altbestand and Neubestand in BTC, where its rules know a tax-free part and the
/// journals are current.
pub(crate) fn split(app: &App) -> Option<(f64, f64)> {
    let split = app.snapshot()?.extras.tax_free.as_ref()?;
    let sats = |n: f64| n.max(0.0) / 100_000_000.0;
    let (free, taxed) = (sats(split.tax_free_sats), sats(split.taxable_sats));
    (split.status() == "current" && free > 0.0).then_some((free, taxed))
}

/// One whole, its tax-free part first.
pub(crate) fn split_bar(tk: &Tk, free: f64, taxed: f64, h: f32) -> El {
    let total = (free + taxed).max(f64::MIN_POSITIVE);
    row().w_full().h(h).gap(2.0).a11y_hidden().children(
        [(free, inks(tk).free), (taxed, inks(tk).gain.alpha(LEFT))]
            .into_iter()
            .filter(|(part, _)| *part > 0.0)
            .map(|(part, ink)| {
                el().grow((part / total * 100.0) as f32)
                    .w(0.0)
                    .min_w(3.0)
                    .h(h)
                    .radius((h / 2.0).min(tk.r(0.25)))
                    .fill(ink)
            }),
    )
}

/// What the book could sell, tax-free first.
#[derive(Clone, Copy)]
struct Stack {
    free: f64,
    taxed: f64,
    /// The book's rules know a tax-free part.
    split: bool,
}

impl Stack {
    fn of(plan: &Value) -> Stack {
        Stack {
            free: btc(&plan["stack"]["tax_free_msat"]),
            taxed: btc(&plan["stack"]["rest_msat"]),
            split: plan["tax_country"].is_string(),
        }
    }
    fn total(self) -> f64 {
        self.free + self.taxed
    }
}

/// The amount one move changes: a thousandth of the stack, as a power of ten.
fn step(total: f64) -> f64 {
    10f64.powi((total.max(1e-8).log10().floor() as i32 - 3).clamp(-8, 0))
}

/// `amount` with the decimals of `step`, as the line writes it.
fn written(amount: f64, step: f64) -> String {
    let decimals = (-step.log10()).round().max(0.0) as usize;
    let shown = format!("{amount:.decimals$}");
    crate::format::decimal_input(if shown.contains('.') {
        shown.trim_end_matches('0').trim_end_matches('.')
    } else {
        &shown
    })
}

/// `part` of a stack of `total`, rounded down to an amount the line shows in full.
fn all_of(part: f64, total: f64) -> String {
    let mut step = step(total);
    if part > 0.0 && part < step {
        // A sliver of a large stack keeps digits of its own instead of becoming nothing.
        step = 10f64.powi((part.log10().floor() as i32 - 2).clamp(-11, 0));
    }
    written((part / step + 1e-9).floor() * step, step)
}

fn slide(a: &mut App, amount: f64, total: f64) {
    let step = step(total);
    // Never past the stack: its last step rounds down.
    let most = (total / step + 1e-9).floor() * step;
    let amount = ((amount / step).round() * step).clamp(step.min(total), most.max(step));
    let clock = a.clock;
    let ui = &mut a.reports.plan;
    ui.amount = TextEdit::new(written(amount, step));
    ui.error = None;
    ui.due = Some(clock);
}

/// The stack with what is sold at full strength: drag, click, or arrow keys.
fn stack_bar(tk: &Tk, ui: &Ui, stack: Stack, w: f32, h: f32) -> El {
    let total = stack.total();
    let amount = parse_amount(&ui.amount.text)
        .and_then(|n| n.parse::<f64>().ok())
        .unwrap_or(stack.free);
    let over = tk.r(0.375);
    let ink = inks(tk);
    let x = (amount / total).clamp(0.0, 1.0) as f32 * w;
    let gap = if stack.split && stack.free > 0.0 && stack.taxed > 0.0 {
        2.0
    } else {
        0.0
    };
    let edge = (stack.free / total) as f32 * (w - gap);
    let parts = if stack.split {
        vec![
            (0.0, edge, ink.free),
            (edge + gap, w - gap - edge, ink.gain),
        ]
    } else {
        vec![(0.0, w, tk.chart_btc)]
    };
    let mut bar = el().absolute(0.0, over).size(w, h).a11y_hidden();
    for (left, width, ink) in parts.into_iter().filter(|part| part.1 > 0.0) {
        let sold = (x - left).clamp(0.0, width);
        let radius = (h / 2.0).min(width / 2.0);
        bar = bar.child(
            el().absolute(left, 0.0)
                .size(width, h)
                .radius(radius)
                .clip_rounded(radius)
                .fill(ink.alpha(LEFT))
                .child(el().absolute(0.0, 0.0).size(sold, h).fill(ink)),
        );
    }
    let (grip, ring) = (tk.r(0.25), tk.r(0.125));
    let handle_w = grip + 2.0 * ring;
    let handle = el()
        .absolute(
            (x - handle_w / 2.0).clamp(0.0, (w - handle_w).max(0.0)),
            0.0,
        )
        .size(handle_w, h + 2.0 * over)
        .radius(handle_w / 2.0)
        .fill(tk.card)
        .child(
            el().absolute(ring, 0.0)
                .size(grip, h + 2.0 * over)
                .radius(grip / 2.0)
                .fill(tk.fg),
        )
        .inert();
    let grab = el()
        .key("plan-bar")
        .absolute(0.0, 0.0)
        .size(w, h + 2.0 * over)
        .radius(h / 2.0 + over)
        .focus_ring(2.0, 3.0, tk.ring)
        .cursor(rune::Cursor::ResizeColumn)
        .role("slider")
        .label(label("amount"))
        .a11y_value(short_btc(amount))
        .range_value(amount, 0.0, total)
        .range_step(step(total))
        .focusable(true)
        .on_step(move |a: &mut App, delta: i32, _: &mut Tx| {
            slide(a, amount + f64::from(delta) * total / 100.0, total);
        })
        .on_step_limit(move |a: &mut App, max: bool, _: &mut Tx| {
            slide(a, if max { total } else { 0.0 }, total);
        })
        .on_drag(move |a: &mut App, d: &mut Drag, tx: &mut Tx| {
            slide(a, f64::from(d.x / d.w.max(1.0)) * total, total);
            if d.phase != Phase::Up {
                tx.instant();
            }
        });
    el().w(w)
        .h(h + 2.0 * over)
        .child(bar)
        .child(handle)
        .child(grab)
}

/// A number in the line that can be typed over.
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
        .on_submit(|a: &mut App, _: &mut Tx| ask(a))
        .build(&kit)
        .key(key)
        .w(text_width(shown, style) + 2.0 * pad + 2.0)
        .ml(-pad)
        .mr(-pad - 2.0);
    row()
        .center_y()
        .child(text(format!("{sign}\u{a0}")).font(style).color(tk.fg))
        .child(input)
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.fg.alpha(0.25))
}

/// "for ₿ 9 at € 90.000, after about € 3.884 tax", its two numbers in place. The words about
/// tax wear their part of the bar's colour, so the bar needs no legend.
fn line(app: &App, tk: &Tk, key: &str, tax: (&str, Color)) -> El {
    let ui = &app.reports.plan;
    let currency = crate::format::book_currency(app);
    let style = tk.tsm(400.0).features("'tnum' 1");
    let strong = TextStyle {
        weight: 500.0,
        ..style
    };
    const SLOTS: [char; 3] = ['\u{1}', '\u{2}', '\u{3}'];
    let sentence = tr(
        &format!("reports:plan.{key}"),
        &[("amount", "\u{1}"), ("price", "\u{2}"), ("tax", "\u{3}")],
    );
    let mut line = row().center_y().flex_wrap().min_w(0.0);
    for piece in sentence.split_inclusive(SLOTS) {
        let words = piece.trim_end_matches(SLOTS);
        if !words.is_empty() {
            // The gaps around a number are part of the sentence.
            let words = words.replace(' ', "\u{a0}");
            line = line.child(text(words).font(style).color(tk.muted_fg));
        }
        line = line.children(match piece.chars().last() {
            Some('\u{1}') => Some(word(
                tk,
                strong,
                "plan-amount",
                label("amount"),
                "₿",
                &ui.amount,
                |a| &mut a.reports.plan.amount,
            )),
            Some('\u{2}') => Some(word(
                tk,
                strong,
                "plan-price",
                label("price"),
                &crate::format::symbol(&currency),
                &ui.price,
                |a| &mut a.reports.plan.price,
            )),
            Some('\u{3}') => Some(text(tax.0.replace(' ', "\u{a0}")).font(strong).color(tax.1)),
            _ => None,
        });
    }
    line
}

/// The sales behind the figure, largest first, as rows that open their wallet.
fn sales(app: &App, tk: &Tk, best: &Value, currency: &str) -> El {
    let mut legs: Vec<&Value> = best["legs"].as_array().into_iter().flatten().collect();
    legs.sort_by_key(|leg| std::cmp::Reverse(leg["msat"].as_u64()));
    let price = number(&app.reports.plan.result["price"]);
    let more = legs.len().saturating_sub(LISTED);
    let shown = legs.len() - more;
    let mut list = col().w_full();
    for (i, leg) in legs.into_iter().take(LISTED).enumerate() {
        let amount = btc(&leg["msat"]);
        let name = leg["wallet"].as_str().unwrap_or("—").to_owned();
        let bitcoin = crate::format::btc(amount, 8, false);
        let rail = if leg["asset"] == "BTC" {
            crate::logos::RailLogo::Onchain
        } else {
            crate::logos::RailLogo::Liquid
        };
        let kind = leg["regime"]
            .as_str()
            .map(|regime| label(if regime == "alt" { "alt" } else { "neu" }));
        let href = format!(
            "/connections/{}",
            leg["wallet_id"].as_str().unwrap_or_default()
        );
        let tnum = |style: TextStyle| style.features("'tnum' 1");
        list = list.child(
            tb::interactive(tb::tr(tk, i + 1 == shown && more == 0), tk, false)
                .key(format!("plan-leg-{i}"))
                .role("button")
                .label(format!(
                    "{name}, {}{bitcoin}",
                    kind.as_ref()
                        .map_or(String::new(), |kind| format!("{kind}, "))
                ))
                .focusable(true)
                .on_press(move |a: &mut App| a.navigate(&href))
                .gap(tk.r(0.85))
                .py(tk.r(0.7))
                .px(tk.r(0.65))
                .child(tb::rail_logo(app, tk, rail, "").a11y_hidden())
                .child(
                    col()
                        .w(0.0)
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(tk.r(0.19))
                        .child(tb::cell_text(name, tk.tsm(540.0), tk.fg))
                        .children(kind.map(|kind| tb::cell_text(kind, tk.txs(400.0), tk.muted_fg))),
                )
                .child(
                    col()
                        .items_end()
                        .gap(tk.r(0.18))
                        .child(text(bitcoin).font(tnum(tk.tsm(560.0))).color(tk.fg))
                        .child(
                            text(crate::format::fiat(amount * price, currency))
                                .font(tnum(tk.txs(400.0)))
                                .color(tk.muted_fg),
                        ),
                ),
        );
    }
    if more > 0 {
        let count = more.to_string();
        list = list.child(
            text(tr("reports:plan.smaller", &[("count", &count)]))
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .px(tk.r(0.65))
                .py(tk.r(0.7)),
        );
    }
    col()
        .key("plan-sales")
        .w_full()
        .gap(tk.r(0.45))
        .child(
            text(label("how"))
                .font(tk.tsm(600.0))
                .color(tk.fg)
                .role("heading"),
        )
        .child(list)
}

/// What the estimate assumes, in one muted paragraph.
fn notes(plan: &Value, currency: &str) -> String {
    let best = &plan["best"];
    let mut notes = Vec::new();
    let cents = |key: &str| best[key].as_i64();
    if let (Some(now), Some(later)) = (cents("tax_eur_cents"), cents("tax_next_year_eur_cents"))
        && later - now >= 100
    {
        let more = crate::format::fiat_whole((later - now) as f64 / 100.0, currency);
        let year = (plan["year"].as_i64().unwrap_or(0) + 1).to_string();
        notes.push(tr(
            "reports:plan.waiting",
            &[("year", &year), ("amount", &more)],
        ));
    }
    if plan["tax_country"].is_string() {
        notes.push(label("choose"));
    }
    notes.push(if best["tax_eur_cents"].is_i64() {
        let rate = super::report::model::tax_rate(plan["tax_before"]["rate"].as_str());
        tr("reports:plan.estimate", &[("rate", &rate)])
    } else {
        label("noEstimate")
    });
    notes.join(" ")
}

pub fn view(app: &App, cx: &Cx<App>, tk: &Tk) -> El {
    let ui = &app.reports.plan;
    let pad = tk.card_pad();
    let currency = crate::format::book_currency(app);
    let plan = &ui.result;
    let best = &plan["best"];
    let hidden = app.prefs.hide_sensitive();
    let known = plan
        .is_object()
        .then(|| Stack::of(plan))
        .filter(|stack| stack.total() > 0.0)
        .or_else(|| {
            split(app).map(|(free, taxed)| Stack {
                free,
                taxed,
                split: true,
            })
        });
    let plain = |s: String| (None, text(s).font(tk.tsm(400.0)).color(tk.muted_fg).wrap());
    let whole = |value: f64| crate::format::fiat_whole(value, &currency);
    let ink = inks(tk);
    let (figure, words) = if hidden {
        plain(label("hidden"))
    } else if ui.correct {
        (None, line(app, tk, "correct", ("", tk.fg)))
    } else if let Some(error) = &ui.error {
        plain(error.clone())
    } else if best.is_object() {
        match best["tax_eur_cents"].as_i64() {
            Some(cents) => (
                Some(whole(number(&best["net"]))),
                match (cents as f64 / 100.0).round() {
                    tax if tax > 0.0 => line(app, tk, "after", (&whole(tax), ink.gain_text)),
                    tax if tax < 0.0 => line(app, tk, "saves", (&whole(-tax), ink.free_text)),
                    _ => line(app, tk, "free", (&label("untaxed"), ink.free_text)),
                },
            ),
            None => (
                Some(whole(number(&best["gain"]))),
                line(app, tk, "gain", ("", ink.gain_text)),
            ),
        }
    } else {
        plain(t("common:state.loading"))
    };
    // A new question keeps the last answer. A slow one fades it, and so does text that asks
    // nothing yet: the figure is not its answer.
    let old = ui.pending.is_some() && app.clock >= ui.asked + SLOW || ui.sell().is_none();
    let mut card = crate::ui::surface(tk)
        .key("plan-card")
        .w_full()
        .min_w(0.0)
        .padding(pad)
        .gap(tk.r(0.75))
        .child(
            row()
                .w_full()
                .min_h(tk.r(2.25))
                .center_y()
                .flex_wrap()
                .gap(tk.r(0.75))
                .children(figure.map(|figure| {
                    text(figure)
                        .key("plan-number")
                        .font(
                            TextStyle::new(tk.r(1.875), 600.0)
                                .lh(tk.r(2.25))
                                .tracking(-0.025 * tk.r(1.875))
                                .features("'tnum' 1"),
                        )
                        .color(tk.fg)
                        .single_line()
                        .role("status")
                        .opacity(if old { 0.45 } else { 1.0 })
                }))
                .child(words),
        );
    if let Some(error) = ui.error.as_ref().filter(|_| ui.correct && !hidden) {
        card = card.child(
            text(error.clone())
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .wrap()
                .role("status"),
        );
    }
    if let Some(stack) = known.filter(|_| !hidden) {
        let w = lc::page_w(app, cx, tk) - 2.0 * pad - 2.0;
        card = card.child(stack_bar(tk, ui, stack, w, tk.r(0.75)));
    }
    let mut page = lc::shell(tk).key("plan-sale-page").child(card);
    if best.is_object() && !hidden && ui.error.is_none() {
        page = page.child(sales(app, tk, best, &currency)).child(
            text(notes(plan, &currency))
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap()
                .w_full(),
        );
    }
    page
}

fn scene(a: &mut App, amount: &str) {
    a.navigate(ROUTE);
    crate::i18n::set_lang(a.prefs.lang);
    super::pump_until(a, |a| {
        a.read("ui.profiles.snapshot").is_some() && a.snapshot().is_some()
    });
    start(a);
    super::pump_until(a, |a| a.pending.is_empty());
    if !amount.is_empty() {
        a.reports.plan.amount = TextEdit::new(amount);
    }
    a.reports.plan.due = None;
    ask(a);
    super::pump_until(a, |a| a.pending.is_empty());
    if a.reports.plan.due.is_some() {
        ask(a);
        super::pump_until(a, |a| a.pending.is_empty());
    }
}

pub const SCENES: &[super::Scene] = &[
    ("plan-sale", |a| scene(a, "")),
    ("plan-sale-taxed", |a| scene(a, "11.2")),
    ("plan-sale-all", |a| scene(a, "5000")),
    ("plan-sale-hidden", |a| {
        scene(a, "");
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
    }),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_amounts_stay_exact_and_ambiguous_ones_are_refused() {
        for (raw, expected) in [
            ("0,1", Some("0.1")),
            (" .5 ", Some("0.5")),
            ("2", Some("2")),
            ("1.00000000001", Some("1.00000000001")),
            ("1.000000000001", None),
            ("1.000,5", None),
            ("0,0", None),
            ("-1", None),
            ("1 BTC", None),
        ] {
            assert_eq!(parse_amount(raw).as_deref(), expected, "{raw}");
        }
    }

    #[test]
    fn headline_amounts_fit_stacks_of_any_size() {
        for (btc, shown) in [
            (12_345.678, "12345.68"),
            (9.5242, "9.52"),
            (0.5, "0.5"),
            (0.00889, "0.00889"),
            (0.000_012_34, "0.0000123"),
            (0.000_000_01, "0.00000001"),
            (0.0, "0.00"),
        ] {
            let digits: String = short_btc(btc)
                .replace(',', ".")
                .chars()
                .filter(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            assert_eq!(digits, shown);
        }
    }

    #[test]
    fn the_bar_writes_round_amounts_within_any_stack() {
        let mut a = crate::app::tests::quiet_app();
        for (amount, total, text) in [
            (2.00049, 13.2, "2"),
            (7.123, 13.2, "7.12"),
            (0.0123456, 0.05, "0.01235"),
            (-1.0, 13.2, "0.01"),
            // Rounding up would ask for more than there is.
            (99.0, 13.2296, "13.22"),
        ] {
            slide(&mut a, amount, total);
            assert_eq!(a.reports.plan.amount.text.replace(',', "."), text);
        }
        assert!(a.pending.is_empty() && a.reports.plan.due.is_some());
    }

    fn open(a: &mut App) {
        a.route = crate::app::Route(ROUTE.into());
        a.clock = 10.0;
        a.reports.plan.started = true;
    }

    #[test]
    fn the_first_answer_sets_the_marker_and_typing_asks_once_it_settles() {
        let mut a = crate::app::tests::quiet_app();
        open(&mut a);
        ask(&mut a);
        assert_eq!(a.reports.plan.submitted, json!({}));
        assert!(a.reports.plan.pending.take().is_some());
        a.reports.plan.amount = TextEdit::new("0,");
        edited(&mut a);
        a.clock += SETTLE;
        poll(&mut a, &mut Tx::default());
        assert!(a.reports.plan.pending.is_none(), "asked for half a number");
        a.reports.plan.amount = TextEdit::new("0,1");
        a.reports.plan.price = TextEdit::new("90.000");
        edited(&mut a);
        poll(&mut a, &mut Tx::default());
        assert!(a.reports.plan.pending.is_none(), "asked while typing");
        a.clock += SETTLE;
        poll(&mut a, &mut Tx::default());
        assert!(a.reports.plan.pending.is_some());
        assert_eq!(
            a.reports.plan.submitted,
            json!({"amount":"0.1","price":"90000"})
        );
        assert!(a.foreground_busy(), "the first figure is waited for");
        a.reports.plan.result = json!({"best":{}});
        assert!(!a.foreground_busy(), "a drag blinks the loading strip");
        // A drag meanwhile waits for the answer instead of piling up questions.
        slide(&mut a, 2.0, 13.2);
        poll(&mut a, &mut Tx::default());
        assert_eq!(a.reports.plan.submitted["amount"], "0.1");
        assert!(a.reports.plan.due.is_some());
    }

    fn answer(a: &mut App, plan: Value) {
        let scope = a.expected_scope();
        let reply = Reply {
            kind: "ui.profiles.settings".into(),
            data: json!({"profile_id": scope["profile_id"], "planned_sale": plan}),
            error: None,
            error_detail: Value::Null,
            elapsed: std::time::Duration::ZERO,
        };
        answered(a, &reply);
    }

    #[test]
    fn the_marker_starts_where_tax_does_and_more_than_there_is_becomes_all_of_it() {
        let mut a = crate::app::tests::quiet_app();
        open(&mut a);
        ask(&mut a);
        let stack = json!({"tax_free_msat": 952_419_000_000_u64, "rest_msat": 370_541_000_000_u64});
        let plan = json!({"amount_msat": 952_419_000_000_u64, "tax_country": "at",
            "stack": stack, "best": {"legs": [], "net": "1.00", "tax_eur_cents": 0}});
        answer(&mut a, plan);
        assert_eq!(a.reports.plan.amount.text.replace(',', "."), "9.52");
        a.reports.plan.amount = TextEdit::new("50");
        ask(&mut a);
        answer(
            &mut a,
            json!({"amount_msat": 5_000_000_000_000_u64, "tax_country": "at",
            "stack": stack, "best": null}),
        );
        let ui = &a.reports.plan;
        assert_eq!(ui.amount.text.replace(',', "."), "13.22");
        assert!(ui.result["best"].is_object() && ui.error.is_none() && ui.due.is_some());
        // A smaller amount typed while the too large one was asked about stays.
        a.reports.plan.amount = TextEdit::new("50");
        ask(&mut a);
        a.reports.plan.amount = TextEdit::new("3");
        answer(
            &mut a,
            json!({"amount_msat": 5_000_000_000_000_u64, "tax_country": "at",
            "stack": stack, "best": null}),
        );
        assert_eq!(a.reports.plan.amount.text, "3");
        assert!(a.reports.plan.due.is_some());
        // A cleared field waits for the next number instead of filling itself.
        a.reports.plan.amount = TextEdit::default();
        ask(&mut a);
        assert!(a.reports.plan.pending.is_none() && a.reports.plan.amount.text.is_empty());
    }

    #[test]
    fn a_missing_price_keeps_the_fields_to_type_it() {
        let mut a = crate::app::tests::quiet_app();
        open(&mut a);
        ask(&mut a);
        let refusal = Reply {
            kind: "ui.profiles.settings".into(),
            data: Value::Null,
            error: Some("Give a price for one BTC.".into()),
            error_detail: json!({"code": "validation"}),
            elapsed: std::time::Duration::ZERO,
        };
        answered(&mut a, &refusal);
        assert!(a.reports.plan.correct && a.reports.plan.error.is_some());
        a.reports.plan.price = TextEdit::new("90000");
        edited(&mut a);
        // The fields stay while the next answer is on its way.
        assert!(a.reports.plan.correct && a.reports.plan.error.is_none());
        a.clock += SETTLE;
        ask(&mut a);
        assert_eq!(a.reports.plan.submitted, json!({"price": "90000"}));
    }

    #[test]
    fn a_sliver_of_altbestand_is_not_rounded_away() {
        for (part, total, text) in [
            (0.0001, 1.0, "0.0001"),
            (0.000_123_45, 13.2, "0.000123"),
            (9.524_19, 13.2296, "9.52"),
        ] {
            assert_eq!(all_of(part, total).replace(',', "."), text);
        }
    }

    #[test]
    fn a_changed_book_drops_the_answer_keeps_the_draft_and_asks_again() {
        let mut a = crate::app::tests::quiet_app();
        open(&mut a);
        a.book_generation = 7;
        a.reports.plan.amount = TextEdit::new("0,1");
        ask(&mut a);
        // The first poll after asking keeps the question.
        assert!(!poll(&mut a, &mut Tx::default()));
        assert!(a.reports.plan.pending.take().is_some());
        a.reports.plan.result = json!({"best":{}});
        a.book_generation += 1;
        assert!(poll(&mut a, &mut Tx::default()));
        let ui = &a.reports.plan;
        assert!(ui.result.is_null() && ui.pending.is_some());
        assert_eq!(ui.amount.text, "0,1");
    }
}
