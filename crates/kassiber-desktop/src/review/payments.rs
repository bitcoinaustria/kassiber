//! Local payment comparisons. Statements are previewed with the core's dry run;
//! the payment form only keeps dates and signed amounts, never bank text or file paths.
use crate::{
    app::{App, Reply, Ticket},
    i18n::{t, tc, tr},
    icons as I,
    provenance::sof::{
        bank, kit,
        model::{arr, s},
    },
    reports::ledger::common as c,
    theme::Tk,
    ui::{
        button::{Size, Variant, button},
        ic, surface, tag,
    },
};
use rune::{Cx, El, TextEdit, Tx, col, row, text};
use serde_json::{Value, json};
use std::sync::Arc;

pub(super) const ROUTE: &str = "/review/payments";
const FILE_ROUTE: &str = "/review/payments?source=file";
const COMPARE: &str = "ui.source_funds.bank_lines.p2p";
const SEARCH: &str = "review.payments.compare";
const LINES: &str = "review.payments.lines";
const FILE: &str = "review.payments.file";

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Source {
    #[default]
    Manual,
    Estimate,
    File,
    Saved,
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
    selected: Option<usize>,
    result: Option<Value>,
    scanning: bool,
    checked: usize,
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
        self.scanning = false;
        self.checked = 0;
        self.expanded = None;
        self.show_excluded = false;
        self.lines = None;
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

pub(super) fn active(app: &App) -> bool {
    matches!(app.route.0.as_str(), ROUTE | FILE_ROUTE)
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
        p.lines = Some(
            lines
                .iter()
                .take(20)
                .map(|v| Line::read(v, false))
                .collect(),
        );
        compare_line(app, 0, true);
    } else {
        p.error = Some("fileError");
    }
}

pub(super) fn poll(app: &mut App) -> bool {
    if !available(app) {
        return app.review.payments.take().is_some();
    }
    if current(app).is_none() {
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
    p.result = None;
    p.show_excluded = false;
    p.bind();
    p.pending = Some(ticket);
}

// Only Find payments starts a scan. Compare one row at a time, stopping
// at the first possible trade or error. Dropping the ticket stops the scan.
fn compare_line(app: &mut App, index: usize, scanning: bool) {
    let Some(p) = current(app).filter(|p| ready(p) && !p.changed()) else {
        return;
    };
    let Some(line) = p.lines.as_ref().and_then(|ls| ls.get(index)) else {
        return;
    };
    let args = line.args();
    let p = edit(app);
    p.selected = Some(index);
    p.scanning = scanning;
    if !scanning || index == 0 {
        p.checked = 0;
    }
    p.expanded = None;
    request(app, COMPARE, args, SEARCH);
}

fn clear_result(app: &mut App) {
    if let Some(p) = app.review.payments.as_mut() {
        p.scanning = false;
        p.checked = 0;
        p.pending = None;
        p.result = None;
        p.expanded = None;
        p.show_excluded = false;
        p.error = None;
        p.selected = None;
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
            json!({"direction":"all","limit":20}),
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
    // The app's general cache inserts non-private replies before routing them.
    // Drop the full statement payload, even on a changed or hidden screen.
    if matches!(key, FILE | LINES) && r.error.is_none() {
        app.reads.remove(&r.kind);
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
    let scanning = std::mem::take(&mut p.scanning);
    if r.error.is_some() {
        p.error = Some(match key {
            FILE if r.error_detail["details"]["reason"] == "bank_statement_account_required" => {
                "accountRequired"
            }
            FILE => "fileError",
            LINES => "savedError",
            _ if p.source == Source::Estimate => "estimateError",
            _ => "error",
        });
    } else if key == SEARCH {
        if r.data["advisory_only"] == true {
            if scanning {
                p.checked += 1;
                if r.data["candidate_count"] == 0
                    && p.lines.as_ref().is_some_and(|ls| p.checked == ls.len())
                {
                    p.selected = None;
                    return;
                }
            }
            if scanning
                && r.data["candidate_count"] == 0
                && let Some(next) = p.selected.map(|i| i + 1)
                && p.lines.as_ref().is_some_and(|ls| next < ls.len())
            {
                compare_line(app, next, true);
                return;
            }
            p.result = Some(r.data.clone());
        } else {
            p.error = Some("error");
        }
    } else {
        let stored = key == LINES;
        if !stored && r.data["dry_run"] != true {
            p.error = Some("fileError");
            return;
        }
        p.lines = Some(
            arr(&r.data, if stored { "lines" } else { "preview" })
                .iter()
                .take(20)
                .map(|v| Line::read(v, stored))
                .collect(),
        );
    }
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
            picker = picker.child(hint(tk, t("review:checks.lineLimit")));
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
        for (i, l) in lines.iter().enumerate() {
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
                    .on_press(move |a: &mut App| compare_line(a, i, false)),
            );
        }
    }
    out
}

fn icon(tk: &Tk, coin: bool) -> El {
    let (glyph, fill) = if coin {
        (&I::BITCOIN, tk.chart_btc)
    } else {
        (&I::LANDMARK, tk.sky.solid)
    };
    row()
        .size(tk.r(2.35), tk.r(2.35))
        .radius(tk.r(1.2))
        .center()
        .fill(fill)
        .child(ic(glyph, tk.r(1.25), rune::Color::WHITE))
        .a11y_hidden()
}

fn amount(v: &Value, key: &str) -> String {
    s(v, key)
        .parse::<i128>()
        .ok()
        .filter(|n| *n >= 0)
        .map(|n| number(&crate::custody::model::msat_asset(n, s(v, "asset"), false)))
        .unwrap_or_else(|| "—".into())
}

fn figure(tk: &Tk, coin: bool, title: String, value: String, date: &str) -> El {
    row()
        .gap(tk.r(0.7))
        .min_w(0.)
        .center_y()
        .child(icon(tk, coin))
        .child(
            col()
                .min_w(0.)
                .shrink()
                .gap(tk.r(0.16))
                .child(hint(tk, title))
                .child(text(value).font(c::tnum(tk.txl(600.))).color(tk.fg).wrap())
                .children((!date.is_empty()).then(|| {
                    text(super::display_date(date))
                        .font(tk.txs(400.))
                        .color(tk.muted_fg)
                        .wrap()
                })),
        )
}

fn movement(tk: &Tk, data: &Value, m: &Value, index: usize, wide: bool, expanded: bool) -> El {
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
            false,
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
            false,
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
        true,
        label(if buying { "received" } else { "sent" }),
        amount(m, "principal_msat"),
        s(m, "occurred_at"),
    );
    let flow = if wide {
        row()
            .w_full()
            .gap(tk.r(1.))
            .center_y()
            .child(fiat.w(0.).grow(1.))
            .child(ic(&I::ARROW_LEFT_RIGHT, tk.r(1.25), tk.muted_fg))
            .child(btc.w(0.).grow(1.))
    } else {
        col().w_full().gap(tk.r(1.)).child(fiat).child(btc)
    };
    let id = s(m, "transaction_id").to_owned();
    let classify = id.clone();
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
    let mut card = surface(tk).w_full().gap(tk.r(1.)).padding(tk.card_pad());
    card = card.child(flow.py(tk.r(0.8)));
    if candidate {
        let review = button(
            tk,
            format!("rc-classify-{index}"),
            Variant::Default,
            Size::Sm,
            Some(&I::PENCIL),
            &t("transactions:table.row.classify"),
            !classify.is_empty(),
        )
        .on_press(move |a: &mut App| {
            if current(a).is_some_and(|p| {
                p.result.as_ref().is_some_and(|data| {
                    arr(data, "movements").get(index).is_some_and(|m| {
                        m["candidate"] == true && s(m, "transaction_id") == classify
                    })
                })
            }) {
                crate::txdetail::open(a, &classify, "classify");
            }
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
                        .child(open)
                        .child(review),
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

fn result(tk: &Tk, data: &Value, wide: bool, expanded: Option<usize>, show_excluded: bool) -> El {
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
                        Some(if show_excluded {
                            &I::CHEVRON_UP
                        } else {
                            &I::CHEVRON_DOWN
                        }),
                        &tc("review:payments.exclusions", excluded, &[]),
                        true,
                    )
                    .expanded(show_excluded)
                    .on_press(|a: &mut App| {
                        let p = edit(a);
                        p.show_excluded = !p.show_excluded;
                    }),
                ),
            );
            if !show_excluded {
                break;
            }
        }
        for (i, m) in movements
            .iter()
            .enumerate()
            .filter(|(_, m)| (m["candidate"] == true) == candidate)
        {
            list = list.child(movement(tk, data, m, i, wide, expanded == Some(i)));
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

pub(super) fn view(app: &App, cx: &Cx<App>, tk: &Tk) -> El {
    let page = col()
        .key("rc-payments")
        .w_full()
        .min_w(0.)
        .gap(tk.card_gap());
    if app.prefs.hide_sensitive() {
        return page.child(hint(tk, label("hidden")));
    }
    let Some(p) = current(app) else {
        return page.child(c::inline_status(tk, t("sourceFunds:case.loading")));
    };
    let width = crate::shell::content_width(app, cx, tk);
    let mut body = col().w_full().max_w(tk.r(51.)).gap(tk.r(1.));
    if let Some(data) = &p.result {
        body = body.key("rc-payment-results").child(result(
            tk,
            data,
            width >= tk.r(43.),
            p.expanded,
            p.show_excluded,
        ));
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
                .on_press(move |a: &mut App| compare_line(a, next, false)),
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
    } else if p.scanning {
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
    } else {
        if p.checked > 0 && p.error.is_none() && p.pending.is_none() {
            body = body.child(
                text(tr(
                    "review:checks.scanned",
                    &[("count", &p.checked.to_string())],
                ))
                .font(tk.tsm(500.))
                .color(tk.fg)
                .role("status")
                .wrap(),
            );
        }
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
        if let Some(key) = p.error {
            entry = entry.child(
                text(label(key))
                    .font(tk.tsm(400.))
                    .color(tk.destructive)
                    .role("alert")
                    .wrap(),
            );
        }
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
            .filter(|s| *s != p.source || (*s == Source::Saved && p.error.is_some()))
            .map(|s| source_link(tk, s)),
        );
        body = body.child(entry).child(links);
    }
    page.child(
        row()
            .w_full()
            .justify_center()
            .child(body.child(hint(tk, label("local")))),
    )
}

/// Synthetic example with one priced send and one excluded own transfer.
pub(super) fn estimate_scene(a: &mut App, results: bool) {
    a.navigate(ROUTE);
    super::prime(a);
    choose(a, Source::Estimate);
    let p = edit(a);
    p.booking = TextEdit::new("2025-03-08");
    p.currency = TextEdit::new("EUR");
    if results {
        p.bind();
        p.result = Some(json!({
            "advisory_only":true, "estimate":{"around_date":"2025-03-08","currency":"EUR"},
            "side":"sell", "days":7, "candidate_count":1,
            "movements":[
                {"candidate":true,"transaction_id":"example-sale","asset":"BTC","rail":"bitcoin","principal_msat":"2000000000","fee_msat":"1000",
                 "occurred_at":"2025-03-03T11:04:00Z","estimated_market_value":"940.00",
                 "benchmark":{"timestamp":"2025-03-03T10:59:00Z","rate":"47000","source":"manual","granularity":"minute"}},
                {"candidate":false,"transaction_id":"example-own","asset":"BTC","rail":"bitcoin","principal_msat":"1000000000","fee_msat":"1000",
                 "occurred_at":"2025-03-03T11:08:00Z","reasons":["possible_own_transfer"]}
            ]
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Privacy, Route,
        tests::{answer, inject_ticket, quiet_app},
    };
    fn app() -> App {
        let mut a = quiet_app();
        a.route = Route(ROUTE.into());
        a.reads.insert(
            "ui.profiles.snapshot".into(),
            Reply {
                kind: "ui.profiles.snapshot".into(),
                data: json!({"activeWorkspaceId":"w","activeProfileId":"p"}),
                error: None,
                error_detail: Value::Null,
                elapsed: std::time::Duration::ZERO,
            },
        );
        assert!(poll(&mut a));
        a
    }
    fn pending(a: &mut App, kind: &str, key: &'static str) -> String {
        let (id, ticket) = inject_ticket(a, kind, key);
        let p = a.review.payments.as_mut().unwrap();
        p.bind();
        p.pending = Some(ticket);
        p.result = None;
        id
    }
    #[test]
    fn estimate_has_no_payment_and_changing_the_date_invalidates_it() {
        let mut a = app();
        choose(&mut a, Source::Estimate);
        let p = edit(&mut a);
        p.booking = TextEdit::new("2025-03-08");
        p.radius = Some(31);
        assert_eq!(
            estimate_args(p, "sell"),
            json!({"booking_date":"2025-03-08","currency":"EUR","estimate":"sell","days":31})
        );
        let stale = pending(&mut a, COMPARE, SEARCH);
        edit(&mut a).booking = TextEdit::new("2025-03-09");
        answer(
            &mut a,
            &stale,
            COMPARE,
            json!({"advisory_only":true,"candidate_count":1}),
        );
        a.pump();
        assert!(current(&a).unwrap().result.is_none());
    }

    #[test]
    fn smart_import_checks_rows_in_order_and_stops_at_the_first_candidate() {
        let mut a = app();
        a.onboarding.identity = Some(Default::default());
        let rows = json!([
            {"position":2,"booking_date":"2025-03-19","amount":"-28.00","currency":"EUR","remittance":"private"},
            {"position":3,"booking_date":"2025-04-03","amount":"-395.00","currency":"EUR"},
            {"position":4,"booking_date":"2025-05-01","amount":"-19.00","currency":"EUR"}
        ]);
        open_statement(&mut a, &rows);
        let payments = |a: &App| {
            a.sent
                .iter()
                .filter(|(k, _)| k == COMPARE)
                .map(|(_, args)| args.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(payments(&a)[0]["amount"], "-28.00");
        assert!(!payments(&a)[0].to_string().contains("private"));
        let respond = |a: &mut App, n: usize| {
            let id = a
                .pending
                .iter()
                .find(|(_, (_, kind, _))| kind == COMPARE)
                .unwrap()
                .0
                .clone();
            crate::app::tests::drop_answers(a);
            answer(
                a,
                &id,
                COMPARE,
                json!({"advisory_only":true,"candidate_count":n}),
            );
            a.pump();
        };
        respond(&mut a, 0);
        assert_eq!(payments(&a)[1]["amount"], "-395.00");
        respond(&mut a, 1);
        assert_eq!(payments(&a).len(), 2);
        let p = current(&a).unwrap();
        assert_eq!(p.selected, Some(1));
        assert!(!p.scanning && p.result.is_some());
        assert!(a.provenance.sof.case.is_none());
        clear_result(&mut a);
        assert_eq!(current(&a).unwrap().lines.as_ref().unwrap().len(), 3);
        compare_line(&mut a, 0, true);
        clear_result(&mut a);
        respond(&mut a, 0);
        assert_eq!(payments(&a).len(), 3);
        assert!(current(&a).unwrap().result.is_none());
        open_statement(&mut a, &rows);
        for _ in 0..3 {
            respond(&mut a, 0);
        }
        let p = current(&a).unwrap();
        assert_eq!(p.checked, 3);
        assert!(p.result.is_none() && p.selected.is_none() && !p.scanning);
        assert_eq!(payments(&a).len(), 6);
    }

    #[test]
    fn compares_without_a_source_of_funds_case_and_rejects_stale_answers() {
        let mut a = app();
        assert!(a.provenance.sof.case.is_none());
        let first = pending(&mut a, COMPARE, SEARCH);
        let latest = pending(&mut a, COMPARE, SEARCH);
        let _ = edit(&mut a); // focus alone leaves the request valid
        let data = json!({"advisory_only":true,"candidate_count":1});
        answer(&mut a, &first, COMPARE, data.clone());
        a.pump();
        assert!(current(&a).unwrap().result.is_none());
        answer(&mut a, &latest, COMPARE, data.clone());
        a.pump();
        assert_eq!(current(&a).unwrap().result.as_ref(), Some(&data));
        let stale = pending(&mut a, COMPARE, SEARCH);
        a.book_generation += 1;
        answer(&mut a, &stale, COMPARE, data);
        a.pump();
        assert!(poll(&mut a));
        assert!(current(&a).unwrap().result.is_none());
        assert!(a.read(COMPARE).is_none());
    }
    #[test]
    fn file_preview_keeps_only_the_manual_fields_and_never_uses_an_import_id() {
        let mut a = app();
        a.route = Route(FILE_ROUTE.into());
        a.review.payments = None;
        poll(&mut a);
        assert!(current(&a).unwrap().source == Source::File);
        let id = pending(&mut a, bank::IMPORT, FILE);
        let row = json!({"id":"secret","booking_date":"2025-03-05","currency":"EUR","amount":"-398.22","position":3,"remittance":"private"});
        answer(
            &mut a,
            &id,
            bank::IMPORT,
            json!({"dry_run":true,"preview":[row.clone()]}),
        );
        a.pump();
        assert!(a.read(bank::IMPORT).is_none());
        let lines = current(&a).unwrap().lines.as_ref().unwrap();
        assert_eq!(
            lines[0].args(),
            json!({"booking_date":"2025-03-05","currency":"EUR","amount":"-398.22"})
        );
        assert_eq!(Line::read(&row, true).args(), json!({"line_id":"secret"}));
    }
    #[test]
    fn privacy_navigation_and_edits_revoke_pending_comparisons() {
        let mut a = app();
        let id = pending(&mut a, COMPARE, SEARCH);
        edit(&mut a).amount = TextEdit::new("−1234,56");
        answer(&mut a, &id, COMPARE, json!({"advisory_only":true}));
        a.pump();
        assert!(current(&a).unwrap().result.is_none());
        assert_eq!(
            manual_args(current(&a).unwrap(), true)["amount"],
            "-1234.56"
        );
        edit(&mut a).amount = TextEdit::new("-1.234");
        assert_eq!(manual_args(current(&a).unwrap(), true)["amount"], "");
        for privacy in [Privacy::HideAmounts, Privacy::HideAll] {
            pending(&mut a, COMPARE, SEARCH);
            a.prefs.privacy = privacy;
            assert!(poll(&mut a));
            assert!(a.review.payments.is_none());
            a.prefs.privacy = Privacy::Normal;
            poll(&mut a);
        }
        crate::review::on_leave(&mut a, "/review/payments");
        assert!(a.review.payments.is_none());
    }
}
