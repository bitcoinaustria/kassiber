//! Which customer payment a refund pays back. BTCPay names it through its invoice; for any
//! other refund the owner picks it here. The core decides what counts
//! (docs/reference/tax.md#customer-payments-and-refunds).
use super::{
    Open, Target,
    draft::{self, Direction, opt_s, s},
    panel_mut, send_for,
    widgets::{Size, Variant, button, callout, inset, sens},
};
use crate::app::{App, Reply};
use crate::format;
use crate::i18n::t;
use crate::icons as I;
use crate::theme::Tk;
use rune::{El, TextEdit, col, row, text};
use rune_kit::TextInput;
use serde_json::{Value, json};

pub(super) const SAVED: &str = "txd.refund_save";
pub(super) const OPTIONS: &str = "txd.refund_options";
pub const REFUND: &str = "refund";
pub const CUSTOMER_PAYMENT: &str = "customer_payment";

/// The payment list of one panel.
#[derive(Clone, Default)]
pub struct State {
    /// The list is open; `None` while its first answer is on the way.
    options: Option<Option<Vec<Value>>>,
    /// What the list was last asked for: only that answer is shown.
    query: String,
    pub(super) busy: bool,
    error: Option<String>,
}

fn list<'a>(o: &'a Open, side: &str) -> &'a [Value] {
    let refund = o.commercial.as_ref().map(|data| &data["refund"][side]);
    refund.and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn kind(o: &Open) -> &str {
    o.draft.kind.as_deref().unwrap_or_default()
}

/// Opens the list of payments this one may pay back.
pub fn ask(app: &mut App) {
    app.detail.refund_search = TextEdit::new("");
    search(app);
}

fn search(app: &mut App) {
    let query = app.detail.refund_search.text.trim().to_owned();
    let Some(o) = app.detail.open.as_mut() else {
        return;
    };
    let Some(id) = o.id().map(str::to_owned) else {
        return;
    };
    // A narrower search keeps the last list until its answer is there.
    o.refund.options.get_or_insert(None);
    o.refund.query = query.clone();
    o.refund.error = None;
    let args = json!({"transaction": id, "refund_query": query});
    let kind = "ui.transactions.commercial_context";
    send_for(app, kind, args, OPTIONS, json!(query));
}

/// Books this payment as the refund of `sale`; `None` forgets the payment.
fn choose(app: &mut App, sale: Option<&str>) {
    let Some(id) = app.detail.open.as_ref().and_then(|o| o.id()) else {
        return;
    };
    let mut args = json!({"transaction": id, "refund_of": sale});
    if sale.is_some() {
        args["kind"] = json!(REFUND);
    }
    save(app, args);
}

/// Books `payment` as a customer payment, so its refunds take revenue back.
fn book(app: &mut App, payment: &str) {
    save(
        app,
        json!({"transaction": payment, "kind": CUSTOMER_PAYMENT}),
    );
}

fn save(app: &mut App, mut args: Value) {
    let Some(o) = app.detail.open.as_mut().filter(|o| !o.refund.busy) else {
        return;
    };
    o.refund.busy = true;
    o.refund.error = None;
    args["expected_scope"] = app.expected_scope();
    send_for(
        app,
        "ui.transactions.metadata.update",
        args,
        SAVED,
        Value::Null,
    );
}

pub(super) fn reply(app: &mut App, tag: &str, to: Option<Target>, r: &Reply) {
    let Some(to) = to else { return };
    let Some(o) = panel_mut(app, &to) else { return };
    if tag == OPTIONS {
        if to.key != json!(o.refund.query) || o.refund.options.is_none() {
            return;
        }
        match &r.error {
            Some(e) => {
                o.refund.error = Some(e.clone());
                o.refund.options = None;
            }
            None => {
                let found = r.data["refund"]["options"].as_array().cloned();
                o.refund.options = Some(Some(found.unwrap_or_default()));
            }
        }
        return;
    }
    o.refund.busy = false;
    o.refund.error = r.error.clone();
    if r.error.is_none() {
        o.refund.options = None;
        super::reload_to(app, to);
        app.refresh_reads();
    }
}

fn value(p: &Value) -> Option<f64> {
    p["fiat_value"].as_f64()
}

fn money(v: f64, p: &Value) -> String {
    format::fiat(v, s(p, "fiat_currency"))
}

/// One payment: what it was, when and where, and what it was worth.
fn payment(app: &App, tk: &Tk, key: String, p: &Value, note: Option<String>) -> El {
    let hide = app.prefs.hide_sensitive();
    let name = ["description", "counterparty", "wallet"]
        .iter()
        .find_map(|key| opt_s(p, key).filter(|v| !v.trim().is_empty()))
        .unwrap_or_default();
    let mut detail = format!(
        "{} · {}",
        format::short_date(p["occurred_at"].as_str()),
        s(p, "wallet")
    );
    if let Some(note) = note {
        detail = format!("{detail} · {note}");
    }
    let worth = value(p).map_or_else(|| t("common:state.unpriced"), |v| money(v, p));
    let label = if hide {
        format::short_date(p["occurred_at"].as_str())
    } else {
        format!("{name}, {detail}, {worth}")
    };
    row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .w_full()
        .min_w(0.)
        .center_y()
        .gap(tk.r(0.75))
        .py(tk.r(0.375))
        .radius(tk.r(0.375))
        .hover(tk.fg.alpha(0.06))
        .focus_highlight(tk.fg.alpha(0.06))
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .child(sens(tk, name, tk.tsm(500.), tk.fg, hide).truncate())
                .child(sens(tk, detail, tk.txs(400.), tk.muted_fg, hide).truncate()),
        )
        .child(sens(
            tk,
            worth,
            tk.tsm(500.).features("'tnum' 1"),
            tk.fg,
            hide,
        ))
        .child(crate::ui::ic(&I::CHEVRON_RIGHT, tk.r(0.875), tk.muted_fg))
}

fn line(tk: &Tk, v: String) -> El {
    text(v).font(tk.txs(400.)).color(tk.muted_fg).wrap()
}

fn action(tk: &Tk, key: &str, variant: Variant, label: &str, on: bool) -> El {
    button(tk, key.to_owned(), variant, Size::Sm, None, &t(label), on)
}

/// The linked payments and refunds of this transaction, or `None` when a refund says nothing
/// about it. `asking` also offers to pick the payment of a refund without one.
pub fn card(app: &App, tk: &Tk, o: &Open, r: &Value, asking: bool) -> Option<El> {
    match draft::direction(r) {
        Direction::Receive => received(app, tk, o, r),
        Direction::Send => sent(app, tk, o, asking),
        Direction::Transfer => None,
    }
}

fn head(tk: &Tk, title: &str) -> El {
    inset(tk)
        .key("txd-refund")
        .child(text(t(title)).font(tk.txs(600.)).color(tk.fg))
}

/// The refund has no revenue to take back until its payment is booked.
fn unbooked(tk: &Tk, id: &str, body: &str, busy: bool) -> El {
    let id = id.to_owned();
    let label = "transactions:refund.book";
    let press = action(tk, "txd-refund-book", Variant::Outline, label, !busy);
    col()
        .w_full()
        .gap(tk.r(0.5))
        .child(callout(
            tk,
            &tk.warn,
            &I::TRIANGLE_ALERT,
            &t("transactions:refund.unbooked"),
            Some(t(body)),
        ))
        .child(row().child(if busy {
            press
        } else {
            press.on_press(move |a: &mut App| book(a, &id))
        }))
}

fn failed(tk: &Tk, o: &Open) -> Option<El> {
    o.refund.error.as_ref().map(|e| {
        text(e.clone())
            .font(tk.txs(400.))
            .color(tk.destructive)
            .role("alert")
            .wrap_anywhere()
    })
}

fn received(app: &App, tk: &Tk, o: &Open, r: &Value) -> Option<El> {
    let refunds = list(o, "refunds");
    if refunds.is_empty() {
        return None;
    }
    let mut c = head(tk, "transactions:refund.refunded");
    let mut back = Some(0.);
    for (i, p) in refunds.iter().enumerate() {
        let id = s(p, "id").to_owned();
        let counted = p["counted"].as_bool() == Some(true);
        if counted {
            back = back.zip(value(p)).map(|(sum, v)| sum + v);
        }
        let note = (!counted).then(|| t("transactions:refund.proposed"));
        let key = format!("txd-refund-{i}");
        c = c.child(
            payment(app, tk, key, p, note).on_press(move |a: &mut App| super::follow(a, &id)),
        );
    }
    if s(r, "kindOverride") != CUSTOMER_PAYMENT && s(r, "type") != "Customer payment" {
        let id = o.id().unwrap_or_default();
        let body = "transactions:refund.unbookedHere";
        c = c.child(unbooked(tk, id, body, o.refund.busy));
    } else if let (Some(back), Some(paid)) = (back, draft::f(r, "eur").map(f64::abs)) {
        let left = money(paid - back, &refunds[0]);
        c = c.child(
            row()
                .w_full()
                .child(line(tk, t("transactions:refund.left")).grow(1.))
                .child(sens(
                    tk,
                    left,
                    tk.tsm(600.).features("'tnum' 1"),
                    tk.fg,
                    app.prefs.hide_sensitive(),
                )),
        );
    }
    Some(c.children(failed(tk, o)))
}

fn sent(app: &App, tk: &Tk, o: &Open, asking: bool) -> Option<El> {
    let sales = list(o, "sales");
    let refund = kind(o) == REFUND;
    if sales.is_empty() && !(asking && refund) {
        return None;
    }
    let busy = o.refund.busy;
    let mut c = head(tk, "transactions:refund.title");
    for (i, p) in sales.iter().enumerate() {
        let id = s(p, "id").to_owned();
        let key = format!("txd-refund-sale-{i}");
        c = c.child(
            payment(app, tk, key, p, None).on_press(move |a: &mut App| super::follow(a, &id)),
        );
    }
    let owner = o
        .commercial
        .as_ref()
        .is_some_and(|data| s(&data["refund"], "source") == "owner");
    let counted = sales.iter().any(|p| p["counted"].as_bool() == Some(true));
    if let Some(sale) = sales.first() {
        if !counted {
            let body = "transactions:refund.unbookedBody";
            c = c.child(unbooked(tk, s(sale, "id"), body, busy));
        } else if !owner {
            c = c.child(line(tk, t("transactions:refund.btcpay")));
        }
    }
    if !asking || !refund {
        return Some(c.children(failed(tk, o)));
    }
    if let Some(options) = &o.refund.options {
        return Some(c.child(picker(app, tk, o, options.as_deref(), owner)));
    }
    if sales.is_empty() {
        c = c.child(line(tk, t("transactions:refund.which")));
    }
    let (variant, label) = if sales.is_empty() {
        (Variant::Outline, "transactions:refund.pick")
    } else {
        (Variant::Ghost, "transactions:refund.change")
    };
    let pick = action(tk, "txd-refund-pick", variant, label, !busy);
    c = c.child(row().child(if busy { pick } else { pick.on_press(ask) }));
    Some(c.children(failed(tk, o)))
}

fn picker(app: &App, tk: &Tk, o: &Open, options: Option<&[Value]>, owner: bool) -> El {
    let busy = o.refund.busy;
    let hint = t("transactions:refund.search");
    let input = TextInput::new(&app.detail.refund_search)
        .label(hint.clone())
        .placeholder(hint)
        .on_edit(|a: &mut App| &mut a.detail.refund_search)
        .on_change(|a: &mut App, _: &mut rune::Tx| search(a))
        .on_key(|a: &mut App, ev: &rune::KeyEvent, _: &mut rune::Tx| {
            let escape = matches!(ev.key, rune::Key::Escape);
            if escape {
                close(a);
            }
            escape
        });
    let mut found = col()
        .key("txd-refund-options")
        .role("group")
        .label(t("transactions:refund.which"))
        .w_full()
        .min_w(0.);
    match options {
        None => found = found.child(line(tk, t("transactions:refund.loading"))),
        Some([]) => {
            found = found.child(line(
                tk,
                t(if o.refund.query.is_empty() {
                    "transactions:refund.none"
                } else {
                    "transactions:refund.noMatch"
                }),
            ))
        }
        Some(options) => {
            for p in options {
                let id = s(p, "id").to_owned();
                let el = payment(app, tk, format!("txd-refund-option-{id}"), p, None);
                found = found.child(if busy {
                    el.opacity(0.6)
                } else {
                    el.on_press(move |a: &mut App| choose(a, Some(&id)))
                });
            }
        }
    }
    let cancel = action(
        tk,
        "txd-refund-cancel",
        Variant::Ghost,
        "transactions:refund.cancel",
        !busy,
    );
    let mut foot =
        row()
            .w_full()
            .gap(tk.r(0.375))
            .child(if busy { cancel } else { cancel.on_press(close) });
    // BTCPay's invoice stays the answer once the owner's own is gone.
    if owner {
        let forget = action(
            tk,
            "txd-refund-forget",
            Variant::Ghost,
            "transactions:refund.forget",
            !busy,
        );
        foot = foot.child(if busy {
            forget
        } else {
            forget.on_press(|a: &mut App| choose(a, None))
        });
    }
    col()
        .w_full()
        .min_w(0.)
        .gap(tk.r(0.5))
        .child(crate::ui::search_input(tk, input).key("txd-refund-search"))
        .child(found)
        .children(failed(tk, o))
        .child(foot)
        .child(line(tk, t("transactions:refund.without")))
}

fn close(app: &mut App) {
    if let Some(o) = app.detail.open.as_mut() {
        o.refund.options = None;
    }
}

/// The open payment list of a scene.
pub(super) fn scene(options: Value) -> State {
    State {
        options: Some(options.as_array().cloned()),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Tab, take_target};
    use super::*;

    fn sent(reply: Value) -> App {
        let mut app = crate::app::tests::quiet_app();
        let mut o = Open::new("out", Tab::Tax, vec![]);
        o.record = Some(json!({"id": "out", "type": "Refund", "amountSat": -1000,
            "kindOverride": REFUND}));
        o.base.kind = Some(REFUND.into());
        o.draft.kind = o.base.kind.clone();
        o.commercial = Some(json!({"refund": reply}));
        app.detail.open = Some(Box::new(o));
        app
    }

    fn answer(app: &mut App, tag: &'static str, r: Reply) {
        let to = take_target(app, tag);
        reply(app, tag, to, &r);
    }

    fn got(data: Value, error: Option<&str>) -> Reply {
        Reply {
            kind: String::new(),
            data,
            error: error.map(str::to_owned),
            error_detail: Value::Null,
            elapsed: Default::default(),
        }
    }

    fn ok(data: Value) -> Reply {
        got(data, None)
    }

    fn open(app: &App) -> &Open {
        app.detail.open.as_ref().unwrap()
    }

    #[test]
    fn only_the_latest_search_fills_the_list() {
        let mut app = sent(json!({"sales": []}));
        ask(&mut app);
        app.detail.refund_search = TextEdit::new("1041");
        search(&mut app);
        let found = |id: &str| ok(json!({"refund": {"options": [{"id": id}]}}));
        answer(&mut app, OPTIONS, found("old"));
        assert!(matches!(open(&app).refund.options, Some(None)));
        answer(&mut app, OPTIONS, found("new"));
        let options = open(&app).refund.options.clone().flatten().unwrap();
        assert_eq!(options[0]["id"], "new");
        // An answer after the list was closed does not open it again.
        search(&mut app);
        close(&mut app);
        answer(&mut app, OPTIONS, found("late"));
        assert!(open(&app).refund.options.is_none());
    }

    #[test]
    fn a_failed_choice_says_why_and_can_be_repeated() {
        let mut app = sent(json!({"sales": []}));
        ask(&mut app);
        answer(&mut app, OPTIONS, ok(json!({"refund": {"options": []}})));
        choose(&mut app, Some("in"));
        // A second press waits for the first one's answer.
        choose(&mut app, Some("other"));
        assert_eq!(app.detail.targets[SAVED].len(), 1);
        answer(&mut app, SAVED, got(Value::Null, Some("no")));
        let state = &open(&app).refund;
        assert!(!state.busy && state.options.is_some());
        assert_eq!(state.error.as_deref(), Some("no"));
        choose(&mut app, Some("in"));
        answer(&mut app, SAVED, ok(json!({})));
        assert!(open(&app).refund.options.is_none());
    }

    #[test]
    fn a_refund_shows_only_where_there_is_one() {
        let tk = Tk::new(true, 1.);
        let shown = |app: &App, asking| {
            let o = open(app);
            card(app, &tk, o, o.record.as_ref().unwrap(), asking).is_some()
        };
        let mut app = sent(json!({"sales": []}));
        assert!(shown(&app, true) && !shown(&app, false));
        app.detail.open.as_mut().unwrap().draft.kind = None;
        assert!(!shown(&app, true));
    }
}
