//! Local payment comparisons. Statements are previewed with the core's dry run;
//! the payment form only keeps dates and signed amounts, never bank text or file paths.
use crate::{
    app::{App, Reply, Ticket},
    i18n::{t, tc, tr},
    icons as I,
    logos::{AssetMark, AssetMarks, role},
    provenance::sof::{
        bank, kit,
        model::{arr, s},
    },
    reports::ledger::common as c,
    theme::Tk,
    ui::{
        button::{Size, Variant, button},
        ic,
        reveal::Reveal,
        surface, tag,
    },
};
use rune::{Cx, El, TextEdit, Tx, col, row, text};
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::Arc};

use crate::ui::pairing::{self, Size as PairSize};
mod booking;
mod list;

pub(super) const LIMIT: usize = 250;

pub(super) use crate::custody::route::{PAYMENT as ROUTE, STATEMENT as FILE_ROUTE};
const COMPARE: &str = "ui.source_funds.bank_lines.p2p";
const SEARCH: &str = "review.payments.compare";
const LINES: &str = "review.payments.lines";
const FILE: &str = "review.payments.file";
const BATCH: &str = "review.payments.batch";
const HISTORY: &str = "review.payments.history";
const PLAN: &str = "review.payments.plan";
const APPLY: &str = "review.payments.apply";

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Source {
    #[default]
    Manual,
    Estimate,
    File,
    Saved,
}

struct EstimateLookup {
    id: String,
    retract: bool,
    version: u64,
}

#[derive(Default)]
pub(super) struct State {
    inputs: Option<[String; 4]>,
    generation: u64,
    scope: Value,
    source: Source,
    picker: Option<Arc<()>>,
    pending: Option<Ticket>,
    error: Option<&'static str>,
    booking: TextEdit,
    amount: TextEdit,
    currency: TextEdit,
    account: TextEdit,
    lines: Option<Vec<Line>>,
    // Keep an incomplete preview marked even as approved rows leave the list.
    incomplete: bool,
    selected: Option<usize>,
    result: Option<Value>,
    batch: Option<Value>,
    checked: BTreeSet<usize>,
    page: usize,
    open_page: usize,
    history: Option<Value>,
    market_group: Option<usize>,
    show_all_groups: bool,
    lookup: Option<EstimateLookup>,
    withdrawal: Option<(u64, Value)>,
    plan: Option<booking::Plan>,
    saved: Option<String>,
    platform: Option<&'static str>,
    show_platforms: bool,
    revisit: Option<(String, u64)>,
    expanded: Option<usize>,
    show_excluded: bool,
    radius: Option<u8>,
}

impl State {
    fn fields(&self) -> [&str; 4] {
        [
            &self.booking.text,
            &self.amount.text,
            &self.currency.text,
            &self.account.text,
        ]
    }

    fn bind(&mut self) {
        self.inputs = Some(self.fields().map(str::to_owned));
    }

    fn changed(&self) -> bool {
        self.inputs
            .as_ref()
            .is_some_and(|inputs| self.fields() != inputs.each_ref().map(String::as_str))
    }

    // Accessing a Rune editor on focus changes does not always change its text.
    fn discard_changed(&mut self) -> bool {
        if !self.changed() {
            return false;
        }
        self.inputs = None;
        self.result = None;
        self.batch = None;
        self.checked.clear();
        self.page = 0;
        self.open_page = 0;
        self.history = None;
        self.market_group = None;
        self.show_all_groups = false;
        self.lookup = None;
        self.withdrawal = None;
        self.plan = None;
        self.saved = None;
        self.show_platforms = false;
        self.expanded = None;
        self.show_excluded = false;
        self.lines = None;
        self.incomplete = false;
        self.pending = None;
        self.error = None;
        self.picker = None;
        self.selected = None;
        true
    }
}

struct Line {
    index: String,
    booking: String,
    amount: String,
    currency: String,
    id: Option<String>,
}

impl Line {
    fn read(v: &Value, stored: bool) -> Self {
        Self {
            index: v[if stored { "line_index" } else { "position" }].to_string(),
            booking: s(v, "booking_date").into(),
            amount: s(v, "amount").into(),
            currency: s(v, "currency").into(),
            id: stored.then(|| s(v, "id").to_owned()),
        }
    }

    fn args(&self) -> Value {
        match &self.id {
            Some(id) => json!({"line_id":id}),
            None => {
                json!({"booking_date":self.booking,"amount":self.amount,"currency":self.currency})
            }
        }
    }
}

pub(crate) fn active(app: &App) -> bool {
    matches!(app.route.0.as_str(), ROUTE | FILE_ROUTE)
}

pub(crate) fn close(app: &mut App) {
    app.review.payments = None;
}

fn available(app: &App) -> bool {
    active(app) && !app.locked && !app.switching() && !app.prefs.hide_sensitive()
}

fn current(app: &App) -> Option<&State> {
    app.review.payments.as_ref().filter(|p| {
        available(app) && p.generation == app.book_generation && p.scope == app.expected_scope()
    })
}

fn reset(app: &mut App, source: Source) {
    app.review.payments = Some(State {
        generation: app.book_generation,
        scope: app.expected_scope(),
        source,
        ..Default::default()
    });
}

/// A row in the overview is never a review operation. Look up the current
/// estimate again, keeping transaction and receipt IDs out of navigation.
pub(crate) fn open_estimate(app: &mut App, tx_id: &str, retract: bool, version: u64) {
    if tx_id.is_empty()
        || (app.route.0 != crate::custody::route::HOME && !active(app))
        || app.locked
        || app.switching()
        || app.prefs.hide_sensitive()
    {
        return;
    }
    crate::custody::open_payment(app);
    if !available(app) {
        return;
    }
    reset(app, Source::Manual);
    if current(app).is_some_and(ready) {
        edit(app).lookup = Some(EstimateLookup {
            id: tx_id.into(),
            retract,
            version,
        });
        request(app, COMPARE, json!({"history":true}), HISTORY);
    } else {
        edit(app).error = Some("changed");
    }
}

fn resolve_estimate(app: &mut App, history: &Value) {
    let Some(EstimateLookup {
        id,
        retract,
        version,
    }) = edit(app).lookup.take()
    else {
        return;
    };
    let mut matches = arr(history, "trades")
        .iter()
        .filter(|v| v["transaction_id"] == id);
    let Some(trade) = matches.next().filter(|row| {
        history["input_version"].as_u64() == Some(version)
            && matches.next().is_none()
            && row["amount"].is_null()
            && row["retract_operation"]["type"] == "p2p_retract"
            && row["retract_operation"]["transaction_id"] == id
            && !s(&row["retract_operation"], "receipt_id").is_empty()
    }) else {
        edit(app).error = Some("changed");
        return;
    };
    if retract {
        edit(app).withdrawal = Some((version, trade.clone()));
        booking::prepare(app, booking::Choice::Retract);
    } else {
        list::recheck(app, trade, version);
    }
}

/// Consume the private Smart Import reply without retaining a path or bank text.
pub(crate) fn open_statement(app: &mut App, rows: &Value) {
    if app.prefs.hide_sensitive() {
        return;
    }
    app.navigate(FILE_ROUTE);
    if !available(app) {
        return;
    }
    reset(app, Source::File);
    let p = app.review.payments.as_mut().unwrap();
    p.bind();
    if let Some(lines) = rows.as_array() {
        p.incomplete = lines.len() >= LIMIT;
        p.lines = Some(
            lines
                .iter()
                .take(LIMIT)
                .map(|v| Line::read(v, false))
                .collect(),
        );
        compare_all(app);
    } else {
        p.error = Some("fileError");
    }
}

pub(crate) fn poll(app: &mut App) -> bool {
    if !available(app) {
        return app.review.payments.take().is_some();
    }
    if current(app).is_none() {
        // The post-apply refresh advances the generation. Retain the success
        // message and unprocessed inputs, never a preview or a comparison.
        let scope = app.expected_scope();
        if let Some(p) = app
            .review
            .payments
            .as_mut()
            .filter(|p| p.saved.is_some() && p.scope == scope)
        {
            p.generation = app.book_generation;
            return true;
        }
        reset(
            app,
            if app.route.0 == FILE_ROUTE {
                Source::File
            } else {
                Source::Manual
            },
        );
        return true;
    }
    app.review
        .payments
        .as_mut()
        .is_some_and(State::discard_changed)
}

fn ready(p: &State) -> bool {
    !s(&p.scope, "workspace_id").is_empty() && !s(&p.scope, "profile_id").is_empty()
}

fn request(app: &mut App, kind: &str, mut args: Value, key: &'static str) {
    let Some(p) = current(app).filter(|p| ready(p)) else {
        return;
    };
    args["expected_scope"] = p.scope.clone();
    let ticket = app.send_ticket(kind, args, key);
    let p = app.review.payments.as_mut().unwrap();
    p.error = None;
    if !matches!(key, PLAN | APPLY) {
        p.result = None;
    }
    p.show_platforms = false;
    p.show_excluded = false;
    p.bind();
    p.pending = Some(ticket);
}

// The core checks the complete selection for competing payments and
// overlapping movements. The renderer never promotes a possible match.
fn compare_all(app: &mut App) {
    let Some(lines) = current(app)
        .filter(|p| ready(p) && !p.changed() && p.pending.is_none())
        .and_then(|p| p.lines.as_ref())
    else {
        return;
    };
    match lines.len() {
        0 => (),
        1 => compare_line(app, 0),
        _ => {
            let payments = lines.iter().map(Line::args).collect::<Vec<_>>();
            let p = edit(app);
            p.selected = None;
            p.checked.clear();
            p.page = 0;
            p.open_page = 0;
            p.batch = None;
            request(app, COMPARE, json!({"payments":payments,"days":3}), BATCH);
        }
    }
}

fn compare_line(app: &mut App, index: usize) {
    let Some(p) = current(app).filter(|p| ready(p) && !p.changed()) else {
        return;
    };
    let Some(line) = p.lines.as_ref().and_then(|ls| ls.get(index)) else {
        return;
    };
    let args = line.args();
    let p = edit(app);
    p.selected = Some(index);
    p.expanded = None;
    request(app, COMPARE, args, SEARCH);
}

fn clear_result(app: &mut App) {
    if let Some(p) = app.review.payments.as_mut() {
        p.show_platforms = false;
        p.pending = None;
        p.result = None;
        p.expanded = None;
        p.show_excluded = false;
        p.error = None;
        p.selected = None;
        p.plan = None;
    }
}

fn choose(app: &mut App, source: Source) {
    if !available(app) {
        return;
    }
    reset(app, source);
    if source == Source::Estimate {
        let currency = crate::format::book_currency(app);
        edit(app).currency = TextEdit::new(currency);
    }
    if source == Source::Saved {
        request(
            app,
            bank::LIST,
            json!({"direction":"all","limit":LIMIT}),
            LINES,
        );
    }
}

fn pick(a: &mut App, tx: &mut Tx) {
    if !current(a).is_some_and(|p| p.source == Source::File && ready(p)) {
        return;
    }
    let token = Arc::new(());
    let p = a.review.payments.as_mut().unwrap();
    p.bind();
    p.picker = Some(token.clone());
    p.pending = None;
    p.lines = None;
    p.batch = None;
    p.checked.clear();
    p.page = 0;
    p.result = None;
    p.selected = None;
    p.error = None;
    let opts = rune::FileDialogOptions {
        title: t("sourceFunds:bank.pickTitle"),
        ..Default::default()
    }
    .filter(t("sourceFunds:bank.fileFilter"), &["xml", "csv"]);
    tx.open_file(opts, move |a: &mut App, selection, _tx| {
        if !current(a)
            .filter(|p| !p.changed())
            .and_then(|p| p.picker.as_ref())
            .is_some_and(|old| Arc::ptr_eq(old, &token))
        {
            return;
        }
        let p = a.review.payments.as_mut().unwrap();
        p.picker = None;
        let path = match selection {
            Ok(None) => return,
            Ok(Some(path)) => path,
            Err(_) => {
                p.error = Some("fileError");
                return;
            }
        };
        let Some(file) = path
            .to_str()
            .filter(|v| v.trim() == *v && path.is_absolute())
        else {
            p.error = Some("fileError");
            return;
        };
        let mut args = bank::import_args(file, &p.account.text);
        args["dry_run"] = json!(true);
        request(a, bank::IMPORT, args, FILE);
    })
}

pub(super) fn reply(app: &mut App, key: &str, r: &Reply) {
    if key == APPLY
        && app
            .review
            .payment_apply
            .as_ref()
            .is_some_and(|(ticket, _)| ticket.answers(app))
    {
        let (_, generation) = app.review.payment_apply.take().unwrap();
        if generation == app.book_generation && r.error.is_none() {
            app.refresh_reads();
        }
    }
    if !current(app)
        .and_then(|p| p.pending.as_ref())
        .is_some_and(|t| t.answers(app))
    {
        return;
    }
    let p = app.review.payments.as_mut().unwrap();
    if p.discard_changed() {
        return;
    }
    p.pending = None;
    if matches!(key, PLAN | APPLY) {
        booking::reply(p, key, r);
    } else if r.error.is_some() {
        p.lookup = None;
        p.error = Some(match key {
            FILE if r.error_detail["details"]["reason"] == "bank_statement_account_required" => {
                "accountRequired"
            }
            FILE => "fileError",
            LINES => "savedError",
            HISTORY => "historyError",
            BATCH => "batchError",
            _ if p.source == Source::Estimate => "estimateError",
            _ => "error",
        });
    } else if key == HISTORY {
        if p.lookup.is_some() {
            resolve_estimate(app, &r.data);
        } else if r.data["trades"].is_array() && r.data["input_version"].is_u64() {
            p.history = Some(r.data.clone());
        } else {
            p.error = Some("historyError");
        }
    } else if key == BATCH {
        list::receive(p, &r.data);
    } else if key == SEARCH {
        if r.data["advisory_only"] == true {
            let mut result = r.data.clone();
            if let Some((id, version)) = &p.revisit {
                if result["input_version"].as_u64() != Some(*version) {
                    p.error = Some("changed");
                    return;
                }
                // A payment added from History belongs to this exact estimate.
                // Keep other movements visible without offering an unrelated write.
                if let Some(rows) = result["movements"].as_array_mut() {
                    for row in rows.iter_mut().filter(|row| row["transaction_id"] != *id) {
                        if let Some(fields) = row.as_object_mut() {
                            fields.remove("operation");
                        }
                    }
                }
            }
            p.result = Some(result);
        } else {
            p.error = Some("error");
        }
    } else {
        let stored = key == LINES;
        if !stored && r.data["dry_run"] != true {
            p.error = Some("fileError");
            return;
        }
        if !stored && let Some(rows) = r.data.get("payment_rows") {
            crate::review::open_statement(app, rows);
            return;
        }
        let rows = if stored { "lines" } else { "preview" };
        p.incomplete = !stored || arr(&r.data, rows).len() >= LIMIT;
        p.lines = Some(
            arr(&r.data, rows)
                .iter()
                .take(LIMIT)
                .map(|v| Line::read(v, stored))
                .collect(),
        );
        compare_all(app);
    }
}

pub(crate) fn escape(a: &mut App) -> bool {
    let Some(p) = current(a) else { return false };
    if p.show_platforms {
        edit(a).show_platforms = false;
    } else if p.plan.is_some() && p.pending.is_none() {
        booking::cancel(a);
    } else if p.result.is_some() && p.plan.is_none() {
        clear_result(a);
    } else {
        return false;
    }
    true
}

fn edit(a: &mut App) -> &mut State {
    a.review.payments.get_or_insert_with(State::default)
}

fn number(raw: &str) -> String {
    if crate::i18n::lang().is_german() {
        raw.replace('.', ",")
    } else {
        raw.to_owned()
    }
}
fn label(key: &str) -> String {
    t(&format!("review:payments.{key}"))
}

fn hint(tk: &Tk, msg: impl Into<String>) -> El {
    text(msg.into())
        .wrap()
        .font(tk.tsm(400.))
        .color(tk.muted_fg)
}

fn field(tk: &Tk, key: &str, placeholder: &str, v: &TextEdit, access: kit::EditFn) -> El {
    let name = label(key);
    kit::field(
        tk,
        &name,
        kit::input(
            tk,
            &format!("rc-payment-{key}"),
            v,
            &name,
            placeholder,
            access,
            tk.r(2.4),
        ),
    )
}

fn manual_args(p: &State, german: bool) -> Value {
    let mut amount = p.amount.text.trim().replace('−', "-");
    // Disallow grouping. A German period could mean thousands.
    if german {
        if amount.contains('.') {
            amount.clear()
        } else {
            amount = amount.replace(',', ".")
        }
    }
    json!({"amount":amount,"currency":p.currency.text.trim(),"booking_date":p.booking.text.trim()})
}

fn estimate_args(p: &State, side: &str) -> Value {
    json!({"estimate":side, "currency":p.currency.text.trim(),
        "booking_date":p.booking.text.trim(), "days":p.radius.unwrap_or(7)})
}

fn estimate(tk: &Tk, p: &State) -> El {
    let radii = [0, 3, 7, 14, 31]
        .into_iter()
        .map(|days| {
            let name = if days == 0 {
                label("sameDay")
            } else {
                tr("review:payments.radius", &[("days", &days.to_string())])
            };
            crate::ui::segment(
                tk,
                &format!("rc-window-{days}"),
                name,
                p.radius.unwrap_or(7) == days,
            )
            .on_press(move |a: &mut App| {
                clear_result(a);
                edit(a).radius = Some(days);
            })
        })
        .collect();
    let search = |side: &'static str| {
        button(
            tk,
            format!("rc-estimate-{side}"),
            Variant::Outline,
            Size::Sm,
            Some(&I::SEARCH),
            &label(side),
            ready(p)
                && p.pending.is_none()
                && !p.booking.text.trim().is_empty()
                && !p.currency.text.trim().is_empty(),
        )
        .on_press(move |a: &mut App| {
            if let Some(p) = current(a).filter(|p| p.source == Source::Estimate) {
                request(a, COMPARE, estimate_args(p, side), SEARCH);
            }
        })
    };
    col()
        .w_full()
        .gap(tk.r(0.9))
        .child(
            row()
                .w_full()
                .gap(tk.r(0.75))
                .child(
                    field(tk, "around", "2025-03-05", &p.booking, |a| {
                        &mut edit(a).booking
                    })
                    .w(0.)
                    .grow(2.),
                )
                .child(
                    field(tk, "currency", "EUR", &p.currency, |a| {
                        &mut edit(a).currency
                    })
                    .w(0.)
                    .grow(1.),
                ),
        )
        .child(row().child(crate::ui::segmented(tk, radii)))
        .child(hint(tk, label("estimateHint")))
        .child(
            row()
                .gap(tk.r(0.5))
                .flex_wrap()
                .child(search("sell"))
                .child(search("buy")),
        )
}

fn manual(tk: &Tk, p: &State) -> El {
    col()
        .w_full()
        .gap(tk.r(0.9))
        .children(p.revisit.as_ref().map(|(id, _)| {
            hint(
                tk,
                tr(
                    "review:payments.revisit",
                    &[("id", &crate::custody::link_model::short_id(Some(id), 7, 6))],
                ),
            )
        }))
        .child(field(tk, "booking", "2025-03-05", &p.booking, |a| {
            &mut edit(a).booking
        }))
        .child(
            row()
                .w_full()
                .gap(tk.r(0.75))
                .child(
                    field(tk, "amount", "−395", &p.amount, |a| &mut edit(a).amount)
                        .w(0.)
                        .grow(1.5),
                )
                .child(
                    field(tk, "currency", "EUR", &p.currency, |a| {
                        &mut edit(a).currency
                    })
                    .w(0.)
                    .grow(1.),
                ),
        )
        .child(hint(tk, label("sign")))
        .child(
            button(
                tk,
                "rc-payment-compare",
                Variant::Default,
                Size::Sm,
                Some(&I::SEARCH),
                &label("compare"),
                ready(p) && p.pending.is_none(),
            )
            .on_press(|a: &mut App| {
                if let Some(p) = current(a) {
                    let input = manual_args(p, crate::i18n::lang().is_german());
                    request(a, COMPARE, input, SEARCH);
                }
            }),
        )
}

fn line_list(tk: &Tk, p: &State) -> El {
    let mut out = col().w_full().gap(tk.r(0.6));
    if p.source == Source::File {
        if p.lines.is_none() {
            out = out.child(hint(tk, label("preview")));
            out = out.child(field(tk, "account", "", &p.account, |a| {
                &mut edit(a).account
            }));
        }
        let loaded = p.lines.is_some();
        let mut picker = row()
            .w_full()
            .center_y()
            .justify_between()
            .flex_wrap()
            .gap(tk.r(0.5));
        if loaded {
            picker = picker.child(hint(
                tk,
                t(if p.incomplete {
                    "review:checks.reviewLimit"
                } else {
                    "review:checks.lineLimit"
                }),
            ));
        }
        out = out.child(
            picker.child(
                button(
                    tk,
                    "rc-payment-pick",
                    if loaded {
                        Variant::Ghost
                    } else {
                        Variant::Outline
                    },
                    Size::Sm,
                    Some(&I::FILE_UP),
                    &if loaded {
                        t("review:checks.replaceFile")
                    } else {
                        label("pick")
                    },
                    ready(p) && p.picker.is_none(),
                )
                .on_press(pick),
            ),
        );
    } else {
        out = out.child(hint(tk, label("recent")));
    }
    if let Some(lines) = &p.lines {
        if lines.is_empty() {
            out = out.child(hint(tk, label("empty")))
        }
        if lines.len() > 1 {
            out = out.child(
                button(
                    tk,
                    "rc-rescan",
                    Variant::Outline,
                    Size::Sm,
                    Some(&I::SEARCH),
                    &label("compareAll"),
                    p.pending.is_none(),
                )
                .on_press(compare_all),
            );
        }
        out = out.children(list::pager(tk, p.page, lines.len()));
        for (i, l) in lines
            .iter()
            .enumerate()
            .skip(p.page * list::PAGE)
            .take(list::PAGE)
        {
            let date = super::display_date(&l.booking);
            let name = tr(
                "review:payments.line",
                &[
                    ("index", &l.index),
                    ("date", &date),
                    ("amount", &number(&l.amount)),
                    ("currency", &l.currency),
                ],
            );
            let active = p.selected == Some(i);
            out = out.child(
                row()
                    .w_full()
                    .min_w(0.)
                    .padding(tk.r(0.625))
                    .radius(tk.r(0.5))
                    .key(format!("rc-payment-line-{i}"))
                    .focusable(true)
                    .role("button")
                    .label(name)
                    .center_y()
                    .gap(tk.r(0.8))
                    .fill(if active { tk.sky.bg } else { tk.card })
                    .hover(tk.row_hover)
                    .child(
                        text(format!("#{}", l.index))
                            .min_w(tk.r(2.4))
                            .font(c::tnum(tk.txs(400.)))
                            .color(tk.muted_fg),
                    )
                    .child(
                        text(date)
                            .font(tk.tsm(400.))
                            .color(tk.fg)
                            .wrap()
                            .min_w(0.)
                            .grow(1.),
                    )
                    .child(
                        text(format!("{} {}", number(&l.amount), l.currency))
                            .font(c::tnum(tk.tsm(600.)))
                            .color(if active { tk.sky.text } else { tk.fg })
                            .wrap()
                            .min_w(0.)
                            .shrink(),
                    )
                    .child(ic(&I::ARROW_RIGHT, tk.r(1.), tk.muted_fg))
                    .on_press(move |a: &mut App| compare_line(a, i)),
            );
        }
    }
    out
}

fn amount(v: &Value, key: &str) -> String {
    s(v, key)
        .parse::<i128>()
        .ok()
        .filter(|n| *n >= 0)
        .map(|n| number(&crate::custody::model::msat_asset(n, s(v, "asset"), false)))
        .unwrap_or_else(|| "—".into())
}

fn figure(tk: &Tk, icon: El, title: String, value: String, date: &str) -> El {
    PairSize::Detail.leg(
        tk,
        icon,
        Some(hint(tk, title)),
        value,
        false,
        (!date.is_empty()).then(|| {
            text(super::display_date(date))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap()
        }),
    )
}

fn payment_flow(
    tk: &Tk,
    size: PairSize,
    buying: bool,
    fiat: El,
    bitcoin: El,
    horizontal: bool,
) -> El {
    let (from, to) = if buying {
        (fiat, bitcoin)
    } else {
        (bitcoin, fiat)
    };
    size.flow(tk, from, to, horizontal)
}

fn movement(
    tk: &Tk,
    marks: AssetMarks<'_>,
    data: &Value,
    m: &Value,
    index: usize,
    wide: bool,
    expanded: bool,
) -> El {
    let pay = &data["payment"];
    let buying = s(data, "side") == "buy";
    let candidate = m["candidate"] == true;
    let estimate = &data["estimate"];
    let currency = s(
        if estimate.is_object() { estimate } else { pay },
        "currency",
    );
    let fiat = if estimate.is_object() {
        figure(
            tk,
            marks.icon(tk, AssetMark::Fiat, role::ASSET_BADGE_MD),
            label("marketValue"),
            m["estimated_market_value"]
                .as_str()
                .map(|v| format!("≈ {} {currency}", number(v)))
                .unwrap_or_else(|| "—".into()),
            m["estimated_market_value"]
                .as_str()
                .map_or("", |_| s(&m["benchmark"], "timestamp")),
        )
    } else {
        figure(
            tk,
            marks.icon(tk, AssetMark::Fiat, role::ASSET_BADGE_MD),
            label(if buying { "paid" } else { "credited" }),
            format!(
                "{} {}",
                number(if buying {
                    s(pay, "amount").trim_start_matches('-')
                } else {
                    s(pay, "amount")
                }),
                currency
            ),
            s(pay, "booking_date"),
        )
    };
    let btc = figure(
        tk,
        marks.icon(
            tk,
            AssetMark::crypto(s(m, "asset"), s(m, "rail")),
            role::ASSET_BADGE_MD,
        ),
        label(if buying { "received" } else { "sent" }),
        amount(m, "principal_msat"),
        s(m, "occurred_at"),
    );
    let flow = payment_flow(tk, PairSize::Detail, buying, fiat, btc, wide);
    let id = s(m, "transaction_id").to_owned();
    let open = button(
        tk,
        format!("rc-payment-open-{index}"),
        Variant::Ghost,
        Size::Sm,
        Some(&I::ARROW_UP_RIGHT),
        &label("open"),
        !id.is_empty(),
    )
    .on_press(move |a: &mut App| crate::txdetail::open(a, &id, "details"));
    let mut card = surface(tk)
        .reveal_group()
        .w_full()
        .gap(tk.r(1.))
        .padding(tk.card_pad());
    card = card.child(flow.py(tk.r(0.8)));
    if candidate {
        if m["manual_price"] == true && !estimate.is_object() {
            card = card.child(hint(tk, label("replaceManual")));
        }
        let review = (m["operation"]["type"] == "p2p_trade").then(|| {
            button(
                tk,
                format!("rc-preview-{index}"),
                if data["candidate_count"] == 1 {
                    Variant::Default
                } else {
                    Variant::Outline
                },
                Size::Sm,
                Some(&I::ARROW_RIGHT),
                &label(if estimate.is_object() {
                    "previewEstimate"
                } else if buying {
                    "previewBuy"
                } else {
                    "previewSell"
                }),
                true,
            )
            .on_press(move |a: &mut App| booking::prepare(a, booking::Choice::One(index)))
        });
        let detail = button(
            tk,
            format!("rc-evidence-{index}"),
            Variant::Ghost,
            Size::Sm,
            Some(if expanded {
                &I::CHEVRON_UP
            } else {
                &I::CHEVRON_DOWN
            }),
            &t(if expanded {
                "review:checks.collapse"
            } else {
                "review:checks.evidence"
            }),
            true,
        )
        .expanded(expanded)
        .on_press(move |a: &mut App| {
            let p = edit(a);
            p.expanded = if p.expanded == Some(index) {
                None
            } else {
                Some(index)
            };
        });
        card = card.child(crate::custody::kit::rule(tk)).child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .flex_wrap()
                .gap(tk.r(0.5))
                .child(detail)
                .child(
                    row()
                        .center_y()
                        .flex_wrap()
                        .gap(tk.r(0.5))
                        .child(if expanded { open } else { open.reveal_hint() })
                        .children(review),
                ),
        );
    } else {
        card = card.child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .flex_wrap()
                .child(tag(tk, tk.muted_fg, None, label("excluded")))
                .child(open),
        );
    }
    for reason in arr(m, "reasons").iter().filter_map(Value::as_str) {
        if (reason == "payment_used" && data["payment_used"] == true)
            || (reason == "no_benchmark" && (!candidate || !expanded || estimate.is_object()))
        {
            continue;
        }
        card = card.child(hint(tk, t(&format!("review:payments.reason.{reason}"))));
    }
    if candidate && !expanded {
        return card;
    }
    let mut facts = row()
        .w_full()
        .flex_wrap()
        .center_y()
        .gap(tk.r(0.85))
        .pt(tk.r(0.8))
        .border_sides([1., 0., 0., 0.], tk.border)
        .child(hint(
            tk,
            format!(
                "{} · {}",
                s(m, "rail"),
                crate::custody::link_model::short_id(m["transaction_id"].as_str(), 7, 6)
            ),
        ));
    if let Some(rate) = m["implied_rate"].as_str() {
        facts = facts.child(
            text(format!("{} {currency}/BTC", number(rate)))
                .font(tk.tsm(600.))
                .color(tk.fg),
        );
    }
    if let Some(premium) = m["premium_percent"].as_str() {
        facts = facts.child(tag(
            tk,
            tk.warn.text,
            None,
            tr("review:payments.premium", &[("percent", &number(premium))]),
        ));
    }
    if s(m, "fee_msat") != "0" {
        facts = facts.child(hint(
            tk,
            tr("review:payments.fee", &[("fee", &amount(m, "fee_msat"))]),
        ));
    }
    card = card.child(facts);
    if let Some(confirmed) = m["confirmed_at"].as_str() {
        card = card.child(hint(
            tk,
            tr(
                "review:payments.confirmed",
                &[("time", &super::display_date(confirmed))],
            ),
        ));
    }
    let q = &m["benchmark"];
    if q.is_object() {
        let quality = t(&format!("review:payments.quality.{}", s(q, "granularity")));
        card = card.child(hint(
            tk,
            tr(
                "review:payments.benchmark",
                &[
                    ("source", s(q, "source")),
                    ("rate", &number(s(q, "rate"))),
                    ("time", &super::display_date(s(q, "timestamp"))),
                    ("quality", &quality),
                ],
            ),
        ));
    }
    card
}

fn result(tk: &Tk, marks: AssetMarks<'_>, p: &State, data: &Value, wide: bool) -> El {
    let count = data["candidate_count"].as_u64().unwrap_or_default() as usize;
    let title = if count == 1 && data["stale_support"] != true && data["payment_used"] != true {
        t(if s(data, "side") == "buy" {
            "review:checks.buy"
        } else {
            "review:checks.sell"
        })
    } else {
        tc("review:payments.found", count, &[])
    };
    let mut list = col().w_full().gap(tk.card_gap()).child(
        text(title)
            .font(tk.txl(600.))
            .color(tk.fg)
            .role("status")
            .wrap(),
    );
    let movements = arr(data, "movements");
    if movements
        .iter()
        .any(|m| m["operation"]["type"] == "p2p_trade")
    {
        list = list.child(list::platforms(tk, p));
    } else if p.revisit.is_some() {
        list = list.child(hint(tk, label("revisitMissing")));
    }
    if data["estimate"].is_object() {
        list = list.child(hint(
            tk,
            tr(
                "review:payments.estimateResult",
                &[
                    (
                        "date",
                        &super::display_date(s(&data["estimate"], "around_date")),
                    ),
                    ("days", &data["days"].to_string()),
                ],
            ),
        ));
        if movements
            .iter()
            .any(|m| m["candidate"] == true && m["estimated_market_value"].is_null())
        {
            list = list.child(hint(tk, label("missingQuote")));
        }
    } else if movements.is_empty() {
        let pay = &data["payment"];
        list = list.child(hint(
            tk,
            format!(
                "{} · {} {}",
                super::display_date(s(pay, "booking_date")),
                number(s(pay, "amount")),
                s(pay, "currency")
            ),
        ));
    }
    if let Some(date) = data["payment"]["value_date"].as_str() {
        list = list.child(hint(
            tk,
            tr(
                "review:payments.valueDate",
                &[("date", &super::display_date(date))],
            ),
        ));
    }
    if data["stale_support"] == true {
        list = list.child(hint(tk, label("stale")));
    } else if data["payment_used"] == true {
        list = list.child(hint(tk, label("reason.payment_used")));
    }
    if let Some(n) = data["competing_payments"].as_u64().filter(|n| *n > 0) {
        list = list.child(hint(tk, tc("review:payments.competitors", n as usize, &[])));
    }
    for candidate in [true, false] {
        if !candidate {
            let excluded = movements.iter().filter(|m| m["candidate"] != true).count();
            if excluded == 0 {
                break;
            }
            list = list.child(
                row().child(
                    button(
                        tk,
                        "rc-exclusions",
                        Variant::Ghost,
                        Size::Sm,
                        Some(if p.show_excluded {
                            &I::CHEVRON_UP
                        } else {
                            &I::CHEVRON_DOWN
                        }),
                        &tc("review:payments.exclusions", excluded, &[]),
                        true,
                    )
                    .expanded(p.show_excluded)
                    .on_press(|a: &mut App| {
                        let p = edit(a);
                        p.show_excluded = !p.show_excluded;
                    }),
                ),
            );
            if !p.show_excluded {
                break;
            }
        }
        for (i, m) in movements
            .iter()
            .enumerate()
            .filter(|(_, m)| (m["candidate"] == true) == candidate)
        {
            list = list.child(
                movement(tk, marks, data, m, i, wide, p.expanded == Some(i))
                    .key(format!("rc-movement-{i}")),
            );
        }
    }
    list
}

fn source_link(tk: &Tk, source: Source) -> El {
    let (key, icon, title) = match source {
        Source::Manual => ("rc-payment-manual", &I::PLUS, "review:checks.manual"),
        Source::Estimate => (
            "rc-payment-estimate",
            &I::HISTORY,
            "review:payments.estimate",
        ),
        Source::File => ("rc-payment-file", &I::FILE_UP, "review:checks.statement"),
        Source::Saved => ("rc-payment-saved", &I::LANDMARK, "review:checks.saved"),
    };
    button(
        tk,
        key,
        Variant::Ghost,
        Size::Sm,
        Some(icon),
        &t(title),
        true,
    )
    .on_press(move |a: &mut App| choose(a, source))
}

pub(crate) fn view(app: &App, cx: &Cx<App>, tk: &Tk) -> El {
    let page = c::shell(tk).key("rc-payments").min_w(0.);
    if app.prefs.hide_sensitive() {
        return page.child(hint(tk, label("hidden")));
    }
    let Some(p) = current(app) else {
        return page.child(c::inline_status(tk, t("sourceFunds:case.loading")));
    };
    let marks = AssetMarks {
        app,
        scale: cx.env().scale,
    };
    let width = crate::shell::content_width(app, cx, tk);
    let mut body = col().w_full().max_w(tk.r(51.)).gap(tk.r(1.));
    if p.plan.is_none() {
        body = body.child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .flex_wrap()
                .child(
                    button(
                        tk,
                        "rc-matches",
                        Variant::Ghost,
                        Size::Sm,
                        Some(&I::ARROW_LEFT),
                        &t("nav:book.swaps"),
                        true,
                    )
                    .on_press(|a: &mut App| a.navigate(crate::custody::route::HOME)),
                )
                .children(
                    (p.history.is_none() && p.pending.is_none()).then(|| list::history_button(tk)),
                ),
        );
    }
    if p.lookup.is_some() {
        body = body.child(c::inline_status(tk, t("sourceFunds:case.loading")));
    } else if let Some(plan) = &p.plan {
        body = body.child(booking::view(tk, marks, p, plan, width >= tk.r(45.)));
    } else if let Some(data) = &p.history {
        body = body.child(list::history(tk, marks, p, data, width >= tk.r(45.)));
    } else if let Some(message) = &p.saved {
        body = body.child(booking::success(tk, p, message));
    } else if p.pending.is_some() && p.lines.is_some() {
        body = body
            .key("rc-payment-scanning")
            .child(c::inline_status(tk, t("review:checks.scan")))
            .child(
                row().child(
                    button(
                        tk,
                        "rc-payment-stop",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t("review:checks.skip"),
                        true,
                    )
                    .on_press(clear_result),
                ),
            );
    } else if let Some(data) = &p.result {
        body = body
            .key("rc-payment-results")
            .child(result(tk, marks, p, data, width >= tk.r(43.)));
        let mut actions = row().center_y();
        if let (Some(i), Some(lines)) = (p.selected, &p.lines)
            && lines.len() > 1
        {
            let next = (i + 1) % lines.len();
            actions = actions.child(
                button(
                    tk,
                    "rc-payment-next",
                    Variant::Outline,
                    Size::Sm,
                    Some(&I::ARROW_RIGHT),
                    &t("review:checks.next"),
                    true,
                )
                .on_press(move |a: &mut App| compare_line(a, next)),
            );
        }
        let title = if p.source == Source::Estimate {
            "review:payments.editSearch"
        } else if p.lines.is_some() {
            "review:checks.more"
        } else {
            "review:checks.edit"
        };
        let back = button(
            tk,
            "rc-payment-back",
            Variant::Ghost,
            Size::Sm,
            Some(&I::CHEVRON_LEFT),
            &t(title),
            true,
        )
        .on_press(clear_result);
        body = body.child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .flex_wrap()
                .gap(tk.r(0.5))
                .child(back)
                .child(actions),
        );
    } else if let Some(batch) = &p.batch {
        body = body.child(list::batch(tk, marks, p, batch, width >= tk.r(45.)));
    } else {
        let mut entry = surface(tk)
            .key("rc-payment-entry")
            .w_full()
            .gap(tk.r(1.))
            .padding(tk.card_pad())
            .children(p.lines.is_some().then(|| {
                text(t("review:checks.choose"))
                    .font(tk.tlg(600.))
                    .color(tk.fg)
                    .role("heading")
                    .level(2)
                    .wrap()
            }))
            .child(match p.source {
                Source::Manual => manual(tk, p).key("rc-payment-manual-form"),
                Source::Estimate => estimate(tk, p).key("rc-payment-estimate-form"),
                Source::File | Source::Saved => line_list(tk, p).key("rc-payment-lines"),
            });
        if p.pending.is_some() {
            entry = entry.child(c::inline_status(tk, t("sourceFunds:case.loading")));
        }
        let links = row().w_full().flex_wrap().gap(tk.r(0.5)).children(
            [
                Source::File,
                Source::Manual,
                Source::Saved,
                Source::Estimate,
            ]
            .into_iter()
            .filter(|s| {
                *s != p.source
                    || (*s == Source::Saved && p.error.is_some())
                    || (*s == Source::Manual && p.revisit.is_some())
            })
            .map(|s| source_link(tk, s)),
        );
        body = body.child(entry).child(links);
    }
    if let Some(key) = p.error {
        body = body.child(
            text(label(key))
                .key("rc-payment-error")
                .font(tk.tsm(400.))
                .color(tk.destructive)
                .role("alert")
                .wrap(),
        );
    }
    if p.saved.is_none() && p.plan.is_none() && p.lookup.is_none() && p.batch.is_none() {
        body = body.child(hint(tk, label("local")));
    }
    page.child(row().w_full().justify_center().child(body))
}

/// Synthetic example with one priced send and one excluded own transfer.
pub(super) fn estimate_scene(a: &mut App, results: bool) {
    a.navigate(ROUTE);
    crate::custody::prime(a);
    choose(a, Source::Estimate);
    let p = edit(a);
    p.booking = TextEdit::new("2025-03-08");
    p.currency = TextEdit::new("EUR");
    if results {
        p.bind();
        p.result = Some(json!({
            "advisory_only":true, "input_version":4, "estimate":{"around_date":"2025-03-08","currency":"EUR"},
            "side":"sell", "days":7, "candidate_count":1,
            "movements":[
                {"candidate":true,"transaction_id":"example-sale","asset":"BTC","rail":"bitcoin","principal_msat":"2000000000","fee_msat":"1000",
                 "occurred_at":"2025-03-03T11:04:00Z","estimated_market_value":"940.00",
                 "operation":{"type":"p2p_trade","platform":"unknown","transaction_id":"example-sale",
                   "trade":{"asset":"BTC","principal_msat":"2000000000","fee_msat":"1000","amount":null,
                     "side":"sell","booking_date":"2025-03-08","estimated_market_value":"940.00","currency":"EUR"}},
                 "benchmark":{"timestamp":"2025-03-03T10:59:00Z","rate":"47000","source":"manual","granularity":"minute"}},
                {"candidate":false,"transaction_id":"example-own","asset":"BTC","rail":"bitcoin","principal_msat":"1000000000","fee_msat":"1000",
                 "occurred_at":"2025-03-03T11:08:00Z","reasons":["possible_own_transfer"]}
            ]
        }));
    }
}

fn sample_batch() -> (Value, Value) {
    let mut lines = Vec::new();
    let mut results = Vec::new();
    for (i, (date, amount, msat, premium, status, rate, market)) in [
        (
            "2025-03-03",
            "940.00",
            "2000000000",
            "1.20",
            "unique",
            "47000",
            "46442.69",
        ),
        ("2025-03-08", "-100.00", "", "", "ambiguous", "", ""),
        (
            "2025-03-15",
            "-395.00",
            "800000000",
            "3.45",
            "unique",
            "49375",
            "47728.37",
        ),
        ("2025-03-26", "-19.00", "", "", "none", "", ""),
        (
            "2025-04-04",
            "492.80",
            "1000000000",
            "2.44",
            "unique",
            "49280",
            "48106.21",
        ),
        (
            "2025-04-12",
            "-730.00",
            "1500000000",
            "-0.60",
            "unique",
            "48666.67",
            "48960.43",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let line = json!({"position":i+1,"booking_date":date,"amount":amount,"currency":"EUR"});
        let id = format!("example-p2p-{i}");
        let mut trade = line.clone();
        trade["asset"] = json!("BTC");
        trade["side"] = json!(if amount.starts_with('-') {
            "buy"
        } else {
            "sell"
        });
        trade["principal_msat"] = json!(msat);
        trade["premium_percent"] = json!(premium);
        let movement = if status == "unique" {
            json!({
                "candidate":true,"transaction_id":id,"principal_msat":msat,"asset":"BTC","premium_percent":premium,
                "implied_rate":rate,"benchmark":{"rate":market},
                "operation":{"type":"p2p_trade","platform":"unknown","transaction_id":id,"trade":trade}
            })
        } else {
            Value::Null
        };
        lines.push(line);
        results.push(json!({"index":i,"status":status,"movement":movement}));
    }
    (
        Value::Array(lines),
        json!({"input_version":4,"advisory_only":true,"results":results}),
    )
}

pub(super) fn batch_scene(a: &mut App) {
    a.navigate(ROUTE);
    crate::custody::prime(a);
    reset(a, Source::File);
    let p = edit(a);
    let (rows, batch) = sample_batch();
    p.lines = Some(
        rows.as_array()
            .unwrap()
            .iter()
            .map(|r| Line::read(r, false))
            .collect(),
    );
    p.bind();
    list::receive(p, &batch);
}

pub(super) fn history_scene(a: &mut App, filtered: bool) {
    estimate_scene(a, true);
    let p = edit(a);
    let mut estimate = p.result.take().unwrap()["movements"][0]["operation"]["trade"].clone();
    estimate["platform"] = json!("cash");
    estimate["transaction_id"] = json!("example-sale");
    estimate["retract_operation"] =
        json!({"type":"p2p_retract","transaction_id":"example-sale","receipt_id":"example"});
    let (_, batch) = sample_batch();
    p.market_group = filtered.then_some(2);
    let booked = |i: usize, platform: &str| {
        let mut trade = batch["results"][i]["movement"]["operation"]["trade"].clone();
        trade["platform"] = json!(platform);
        trade["transaction_id"] = json!(format!("example-p2p-{i}"));
        trade
    };
    p.history = Some(
        json!({"input_version":4,"trades":[booked(5,"robosats"),booked(4,"bisq"),booked(2,"peach"),estimate,booked(0,"bisq")],"annual":[
            {"year":2025,"platform":"robosats","side":"buy","currency":"EUR","average_premium_percent":"-0.60","priced_count":1,"count":1,"estimate_count":0},
            {"year":2025,"platform":"peach","side":"buy","currency":"EUR","average_premium_percent":"3.45","priced_count":1,"count":1,"estimate_count":0},
            {"year":2025,"platform":"bisq","side":"sell","currency":"EUR","average_premium_percent":"1.82","priced_count":2,"count":2,"estimate_count":0},
            {"year":2025,"platform":"cash","side":"sell","currency":"EUR","average_premium_percent":null,"priced_count":0,"count":0,"estimate_count":1}
        ]}),
    );
}

#[cfg(test)]
mod tests;
