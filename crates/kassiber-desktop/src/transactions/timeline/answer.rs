//! Answers an unexplained payment where it sits on the time axis. The core
//! decides which payments ask and what an answer does; this card only offers
//! the common ones and moves on to the next.
//!
//! Buying, paying and selling book like an unexplained payment already does,
//! so they save at once with an undo. Income changes the tax result: the core
//! plans it first and any change is shown before it is applied.
use rune::{El, TextEdit, Tx, col, row, text};
use rune_kit::{Placement, TextInput};
use serde_json::{Value, json};

use super::board::Board;
use super::index::{Goal, Slot};
use super::{ListState, selected_row};
use crate::app::{App, Reply, Ticket, ToastTone};
use crate::i18n::{has, t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::transactions::model::{Flow, Row};
use crate::ui::{
    self,
    button::{Size, Variant, button},
};

pub(in crate::transactions) const TAG: &str = "txs.timeline.answer";
const READ: &str = "txs.timeline.answer.read";
const SAVE: &str = "txs.timeline.answer.save";
const UNDO: &str = "txs.timeline.answer.undo";
const CARD: &str = "history-answer";
/// Re-read the book once the owner pauses, not after every answer.
const SETTLE: f64 = 2.5;

#[derive(Default)]
pub(in crate::transactions) struct Answers {
    open: Option<Question>,
    /// A jump is on its way to a payment that has not been read yet.
    arriving: bool,
    /// Outlives the card, so an answer under way still lands after closing it.
    saving: Option<Save>,
    undoing: Option<(Ticket, Vec<Value>)>,
    /// Names given on this visit, newest first. A payee is rarely a source.
    names: Vec<(Flow, String)>,
    /// Not part of the question: the field can still report an edit, such as
    /// losing focus, in the frame its card closes.
    name: TextEdit,
    refresh_at: Option<f64>,
}

struct Question {
    slot: Slot,
    wallet: String,
    row: Row,
    step: Step,
    error: Option<String>,
}

enum Step {
    Ask,
    /// The other side is one of the owner's wallets: linked or not yet added.
    Own,
    /// Planning what income changes, against the book `scope` names.
    Planning(Ticket, Option<Value>),
    Confirm {
        scope: Value,
        artifact: Value,
    },
}

struct Save {
    ticket: Ticket,
    id: String,
    flow: Flow,
    slot: Slot,
    wallet: String,
    pos: usize,
    kind: &'static str,
    name: String,
    stage: Stage,
    /// Edits this answer made, for its undo.
    events: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Edit,
    Apply,
    Event,
    Name,
}

impl Answers {
    pub fn showing(&self) -> bool {
        self.open.is_some()
    }

    pub(super) fn asking(&self, slot: Slot, wallet: &str) -> Option<&Row> {
        self.open
            .as_ref()
            .filter(|q| q.slot == slot && q.wallet == wallet)
            .map(|q| &q.row)
    }

    pub fn close(&mut self) -> bool {
        self.arriving = false;
        self.open.take().is_some()
    }
}

/// What an answered payment without a name is called beside its arrow.
pub(super) fn recorded(r: &Row) -> Option<String> {
    let kind = r.tx_type.to_lowercase();
    // These only repeat the direction.
    if matches!(
        kind.as_str(),
        "" | "acquired" | "expense" | "deposit" | "withdrawal"
    ) {
        return None;
    }
    let key = format!("transactions:type.{kind}");
    has(&key).then(|| t(&key))
}

fn blocked(a: &App) -> bool {
    a.locked
        || a.switching()
        || a.prefs.hide_sensitive()
        || a.route.path() != "/transactions"
        || !a.txs.timeline.open
        || a.txs.expanded
        || a.txs.list != ListState::Ready
}

/// Asks about one event of the period without moving the visible dates.
pub(super) fn open(a: &mut App, slot: Slot, wallet: &str, pos: usize) {
    if blocked(a) || a.txs.answers.asking(slot, wallet).is_some() {
        return;
    }
    let h = &mut a.txs.timeline;
    h.fold.clear();
    h.pending_jump = None;
    h.focus_version = super::super::next_version();
    h.selected = Some((slot, wallet.to_owned()));
    h.event_pos = pos;
    if let Some(c) = &mut h.calendar {
        c.wanted = None;
    }
    a.txs.answers.close();
    a.txs.answers.arriving = true;
    arrive(a);
}

/// Moves to the next unexplained payment, from the last one back to the first.
pub(super) fn next(a: &mut App) {
    if blocked(a) {
        return;
    }
    let ui = &a.txs;
    let here = ui.answers.open.as_ref().map(|q| q.row.id.clone());
    let target = ui
        .timeline
        .next_review(ui.timeline.index(ui), Goal::Question);
    a.txs.answers.close();
    let Some((slot, wallet, pos)) = target else {
        return;
    };
    if wallet.is_empty() {
        a.txs.timeline.target(slot, wallet, pos, Goal::Question);
        a.txs.answers.arriving = true;
        return;
    }
    open(a, slot, &wallet, pos);
    // The only question left: skipping it closes the card.
    if here.is_some() && a.txs.answers.open.as_ref().map(|q| &q.row.id) == here.as_ref() {
        a.txs.answers.close();
    }
}

fn arrive(a: &mut App) -> bool {
    let ui = &a.txs;
    if !ui.answers.arriving || ui.timeline.pending_jump.is_some() {
        return false;
    }
    let Some((slot, wallet)) = ui.timeline.selected.clone() else {
        a.txs.answers.arriving = false;
        return false;
    };
    ui.timeline.index(ui);
    let Some(row) = selected_row(ui, ui.timeline.event_pos).cloned() else {
        return false;
    };
    a.txs.answers.arriving = false;
    if row.question {
        a.txs.answers.name = TextEdit::new("");
        a.txs.answers.open = Some(Question {
            slot,
            wallet,
            row,
            step: Step::Ask,
            error: None,
        });
    }
    true
}

/// Follows the selection and the rows a re-read brings in.
pub(in crate::transactions) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    let mut changed = false;
    if let Some(at) = a.txs.answers.refresh_at {
        if a.clock >= at && a.txs.answers.saving.is_none() {
            a.txs.answers.refresh_at = None;
            a.refresh_reads();
            changed = true;
        } else {
            tx.wake_at(at);
        }
    }
    if blocked(a) {
        return a.txs.answers.close() || changed;
    }
    let known = a.txs.answers.showing();
    changed |= arrive(a);
    let ui = &a.txs;
    if let Some(q) = &ui.answers.open {
        let h = &ui.timeline;
        let mut keep = h.selected.as_ref() == Some(&(q.slot, q.wallet.clone()));
        if keep && ui.answers.saving.is_none() {
            h.index(ui);
            if let Some(r) = selected_row(ui, h.event_pos)
                && (r.id != q.row.id || !r.question)
            {
                // Rows read since can shift the position inside the period.
                let found = h.activity().and_then(|activity| {
                    (0..activity.rows.len())
                        .find(|&pos| selected_row(ui, pos).is_some_and(|r| r.id == q.row.id))
                });
                keep = found.is_some_and(|pos| selected_row(ui, pos).is_some_and(|r| r.question));
                if let Some(pos) = found.filter(|_| keep) {
                    a.txs.timeline.event_pos = pos;
                    changed = true;
                }
            }
        }
        if !keep {
            changed |= a.txs.answers.close();
        }
    }
    if a.txs.answers.showing() && !known {
        tx.focus_when_shown(CARD, tx.focus_visible());
    }
    changed
}

/// Leaving the page keeps an answer under way and catches up on the reads.
pub(in crate::transactions) fn leave(a: &mut App) {
    a.txs.answers.close();
    if a.txs.answers.refresh_at.take().is_some() {
        a.refresh_reads();
    }
}

fn choose(a: &mut App, kind: &'static str) {
    if blocked(a) || a.txs.answers.saving.is_some() {
        return;
    }
    if kind == "income" {
        let ticket = a.send_ticket("ui.review.cases", json!({"limit":1}), READ);
        if let Some(q) = &mut a.txs.answers.open {
            q.error = None;
            q.step = Step::Planning(ticket, None);
        }
        return;
    }
    let Some(q) = &a.txs.answers.open else { return };
    let mut args = json!({
        "transaction":q.row.id, "kind":kind, "expected_scope":a.expected_scope(),
    });
    let name = a.txs.answers.name.text.trim();
    if !name.is_empty() {
        args["note"] = json!(name);
    }
    save(
        a,
        "ui.transactions.metadata.update",
        args,
        kind,
        Stage::Edit,
    );
}

fn save(a: &mut App, request: &str, args: Value, kind: &'static str, stage: Stage) {
    let ticket = a.send_ticket(request, args, SAVE);
    let pos = a.txs.timeline.event_pos;
    let name = a.txs.answers.name.text.trim().to_owned();
    let Some(q) = &mut a.txs.answers.open else {
        return;
    };
    q.error = None;
    a.txs.answers.saving = Some(Save {
        ticket,
        id: q.row.id.clone(),
        flow: q.row.flow,
        slot: q.slot,
        wallet: q.wallet.clone(),
        pos,
        kind,
        name,
        stage,
        events: vec![],
    });
}

fn apply(a: &mut App) {
    let Some(Question {
        step: Step::Confirm { scope, artifact },
        ..
    }) = &a.txs.answers.open
    else {
        return;
    };
    if a.txs.answers.saving.is_some() {
        return;
    }
    let key = format!(
        "timeline-{}-{}",
        artifact["base_input_version"],
        crate::format::now_secs()
    );
    let args = json!({
        "expected_scope":{"workspace_id":scope["workspace_id"], "profile_id":scope["profile_id"]},
        "artifact":artifact, "idempotency_key":key,
    });
    save(a, "ui.review.apply", args, "income", Stage::Apply);
}

/// Whether applying the plan would leave every reported figure as it is.
fn neutral(artifact: &Value) -> bool {
    let (before, after) = (&artifact["before"], &artifact["after"]);
    artifact["delta"]["years"]
        .as_array()
        .is_some_and(Vec::is_empty)
        && before["accounting_totals"] == after["accounting_totals"]
        && before["quarantines"] == after["quarantines"]
}

pub(in crate::transactions) fn reply(a: &mut App, tag: &str, r: &Reply) {
    match tag {
        READ => planned(a, r),
        SAVE => saved(a, r),
        UNDO => undone(a, r),
        _ => {}
    }
}

fn planned(a: &mut App, r: &Reply) {
    let Some(Question {
        step: Step::Planning(ticket, scope),
        row,
        ..
    }) = &a.txs.answers.open
    else {
        return;
    };
    if !ticket.answers(a) {
        return;
    }
    let (scope, id) = (scope.clone(), row.id.clone());
    let fail = |a: &mut App, message: String| {
        if let Some(q) = &mut a.txs.answers.open {
            q.step = Step::Ask;
            q.error = Some(message);
        }
    };
    if r.error.is_some() {
        return fail(a, message(r));
    }
    let Some(scope) = scope else {
        let book = json!({
            "workspace_id":r.data["workspace_id"], "profile_id":r.data["profile_id"],
            "input_version":r.data["input_version"], "fiat_currency":r.data["fiat_currency"],
        });
        let args = json!({
            "expected_scope":{"workspace_id":book["workspace_id"], "profile_id":book["profile_id"]},
            "expected_input_version":book["input_version"],
            "operations":[{"type":"kind_override", "transaction_id":id, "kind":"income",
                "reason":"Answered on the timeline"}],
        });
        let ticket = a.send_ticket("ui.review.plan", args, READ);
        if let Some(q) = &mut a.txs.answers.open {
            q.step = Step::Planning(ticket, Some(book));
        }
        return;
    };
    let artifact = match r.data.get("artifact") {
        Some(v) => v.clone(),
        None => r.data.clone(),
    };
    if ["workspace_id", "profile_id"]
        .iter()
        .any(|k| artifact[*k] != scope[*k])
        || artifact["base_input_version"] != scope["input_version"]
    {
        return fail(a, t("transactions:tax.acquisition.invalidPreview"));
    }
    let now = neutral(&artifact);
    if let Some(q) = &mut a.txs.answers.open {
        q.step = Step::Confirm { scope, artifact };
    }
    // Nothing to decide: the choice itself was the confirmation.
    if now {
        apply(a);
    }
}

fn saved(a: &mut App, r: &Reply) {
    let Some(s) = &a.txs.answers.saving else {
        return;
    };
    if !s.ticket.answers(a) {
        return;
    }
    let mut s = a.txs.answers.saving.take().unwrap();
    let applied = matches!(s.stage, Stage::Event | Stage::Name);
    if r.error.is_some() {
        let e = message(r);
        if !applied {
            // Keep the question and what was typed.
            match &mut a.txs.answers.open {
                Some(q) if q.row.id == s.id => {
                    q.step = Step::Ask;
                    q.error = Some(e);
                }
                _ => failed(a, "transactions:timeline.answer.failed", &e),
            }
            return;
        }
        // The classification itself is stored. Say what is missing and go on.
        failed(a, "transactions:timeline.answer.failed", &e);
    }
    let scope = a.expected_scope();
    match s.stage {
        Stage::Apply => {
            s.stage = Stage::Event;
            s.ticket = a.send_ticket(
                "ui.transactions.history",
                json!({"transaction":s.id, "field":"kind", "limit":1, "expected_scope":scope}),
                SAVE,
            );
            a.txs.answers.saving = Some(s);
            return;
        }
        Stage::Event => {
            s.events
                .extend(r.data["events"][0]["id"].as_str().map(str::to_owned));
            if !s.name.is_empty() {
                s.stage = Stage::Name;
                s.ticket = a.send_ticket(
                    "ui.transactions.metadata.update",
                    json!({"transaction":s.id, "note":s.name, "expected_scope":scope}),
                    SAVE,
                );
                a.txs.answers.saving = Some(s);
                return;
            }
        }
        Stage::Edit | Stage::Name => s
            .events
            .extend(r.data["history_event_id"].as_str().map(str::to_owned)),
    }
    finish(a, s, scope);
}

fn message(r: &Reply) -> String {
    if crate::custody::unlink::common::is_stale(r.error_detail["code"].as_str()) {
        t("transactions:timeline.answer.stale")
    } else {
        r.error.clone().unwrap_or_default()
    }
}

fn failed(a: &mut App, title: &str, message: &str) {
    a.toast(
        ToastTone::Error,
        &t(title),
        Some(message.to_owned()),
        Some("tx-answer-error"),
    );
}

fn finish(a: &mut App, s: Save, scope: Value) {
    if !s.name.is_empty() {
        let given = (s.flow, s.name.clone());
        a.txs.answers.names.retain(|n| *n != given);
        a.txs.answers.names.insert(0, given);
        a.txs.answers.names.truncate(16);
    }
    notify(a, &s, scope);
    super::super::reload_if_open(a, &json!({"transaction_id":s.id}));
    if a.route.path() != "/transactions" {
        return a.refresh_reads();
    }
    a.txs.answers.refresh_at = Some(a.clock + SETTLE);
    let selection = (s.slot, s.wallet);
    let current = a
        .txs
        .answers
        .open
        .as_ref()
        .is_some_and(|q| q.row.id == s.id);
    // Reflect the answer now. The next read replaces these rows.
    let ui = &mut a.txs;
    for r in ui.rows.iter_mut().filter(|r| r.id == s.id) {
        r.question = false;
        r.tx_type = capital(s.kind);
        if !s.name.is_empty() {
            r.counterparty.clone_from(&s.name);
        }
    }
    let scale = ui.timeline.scale;
    let next = ui
        .timeline
        .remote()
        .and_then(|c| c.next_event(&selection, s.pos, Goal::Question));
    let h = &mut ui.timeline;
    for c in [&mut h.calendar, &mut h.retained].into_iter().flatten() {
        c.answered(&s.id, &selection, s.pos, scale);
    }
    ui.timeline.invalidate();
    if !current {
        return;
    }
    match next {
        Some(pos) => {
            ui.answers.close();
            open(a, selection.0, &selection.1, pos);
        }
        None => next_after(a),
    }
}

fn next_after(a: &mut App) {
    let left = a.txs.timeline.index(&a.txs).questions;
    if left > 0 {
        return next(a);
    }
    a.txs.answers.close();
}

fn capital(kind: &str) -> String {
    let mut c = kind.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

fn notify(a: &mut App, s: &Save, scope: Value) {
    let edits: Vec<Value> = s
        .events
        .iter()
        .rev()
        .map(|event| {
            json!({"transaction":s.id, "event":event, "require_current":true,
                "expected_scope":scope})
        })
        .collect();
    let undo = crate::toastopen::ToastAction {
        id: "undo-answer",
        label: t("transactions:timeline.answer.undo"),
        name: t("transactions:timeline.answer.undoLong"),
        look: Default::default(),
        run: std::rc::Rc::new(move |a| {
            a.toasts.retain(|toast| toast.key != Some("tx-answer"));
            if !a.locked && a.expected_scope() == scope && a.txs.answers.undoing.is_none() {
                revert(a, edits.clone());
            }
        }),
    };
    a.toast_with(
        ToastTone::Success,
        &tr(
            "transactions:timeline.answer.saved",
            &[("answer", &t(&format!("transactions:type.{}", s.kind)))],
        ),
        None,
        Some("tx-answer"),
        if s.events.is_empty() {
            vec![]
        } else {
            vec![undo]
        },
    );
}

fn revert(a: &mut App, mut edits: Vec<Value>) {
    if edits.is_empty() {
        return;
    }
    let args = edits.remove(0);
    let ticket = a.send_ticket("ui.transactions.history.revert", args, UNDO);
    a.txs.answers.undoing = Some((ticket, edits));
}

fn undone(a: &mut App, r: &Reply) {
    if !a
        .txs
        .answers
        .undoing
        .as_ref()
        .is_some_and(|(ticket, _)| ticket.answers(a))
    {
        return;
    }
    let (_, rest) = a.txs.answers.undoing.take().unwrap();
    if let Some(e) = &r.error {
        let message = if r.error_detail["code"] == "conflict" {
            t("transactions:timeline.answer.undoStale")
        } else {
            e.clone()
        };
        failed(
            a,
            "transactions:notification.editRevertFailed.title",
            &message,
        );
    } else {
        super::super::reload_if_open(a, &r.data["transaction"]);
        if !rest.is_empty() {
            return revert(a, rest);
        }
    }
    a.txs.answers.refresh_at = None;
    a.refresh_reads();
}

/// Names given on this visit first, then the ones this direction repeats.
fn names(a: &App, flow: Flow) -> Vec<String> {
    let given = a.txs.answers.names.iter();
    let mut found: Vec<_> = given
        .filter(|(f, _)| *f == flow)
        .map(|(_, name)| name.clone())
        .collect();
    let mut counts = std::collections::HashMap::<&str, usize>::new();
    for r in a
        .txs
        .rows
        .iter()
        .filter(|r| r.flow == flow && r.pair.is_none())
    {
        let name = r.counterparty.trim();
        if !name.is_empty() && name.chars().count() <= 22 {
            *counts.entry(name).or_default() += 1;
        }
    }
    let mut common: Vec<_> = counts.into_iter().filter(|(_, n)| *n > 1).collect();
    common.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    for (name, _) in common {
        if !found.iter().any(|n| n == name) {
            found.push(name.to_owned());
        }
    }
    found.truncate(3);
    found
}

pub(super) fn card(a: &App, tk: &Tk, board: &Board<'_>, layer: &mut Vec<El>) {
    let Some(q) = &a.txs.answers.open else {
        return;
    };
    let (Ok(column), Ok(lane)) = (
        board.columns.binary_search_by_key(&q.slot, |c| c.slot),
        board.index.wallets.binary_search(&q.wallet),
    ) else {
        return;
    };
    if board.hide || !board.lanes.contains(&lane) || blocked(a) {
        return;
    }
    let anchor = format!("history-cell-{lane}-{}", board.first + column);
    let incoming = q.row.flow == Flow::Incoming;
    let title = t(if incoming {
        "transactions:timeline.answer.fromTitle"
    } else {
        "transactions:timeline.answer.toTitle"
    });
    let busy = a.txs.answers.saving.is_some() || matches!(q.step, Step::Planning(..));
    let when = match q.slot {
        Slot::Unknown => t("transactions:timeline.undated"),
        Slot::Dated(_) => Slot::new(&q.row.date, super::Scale::Day).label(super::Scale::Day),
    };
    let close = ui::button::icon_button(
        tk,
        "history-answer-close",
        Variant::Ghost,
        tk.r(1.75),
        &I::X,
        tk.r(0.875),
        t("common:actions.close"),
    )
    .on_press(|a: &mut App| {
        a.txs.answers.close();
    });
    let mut body = col()
        .key(CARD)
        .role("dialog")
        .label(title.clone())
        .focusable(true)
        .w(tk.r(22.))
        .padding(tk.r(0.875))
        .gap(tk.r(0.625))
        .child(
            row()
                .w_full()
                .gap(tk.r(0.5))
                .justify_between()
                .child(
                    col()
                        .min_w(0.)
                        .shrink()
                        .gap(tk.r(0.125))
                        .child(text(title).font(tk.tsm(600.)).color(tk.fg).role("heading"))
                        .child(
                            text(format!(
                                "{} · {} · {when}",
                                super::board::amount(&q.row, Some(&q.wallet)),
                                q.wallet
                            ))
                            .font(tk.txs(400.))
                            .color(tk.muted_fg)
                            .wrap(),
                        ),
                )
                .child(close),
        );
    body = match &q.step {
        Step::Own => own(tk, body, &q.row.id),
        Step::Confirm { scope, artifact } if a.txs.answers.saving.is_none() => {
            confirm(tk, body, scope, artifact)
        }
        _ => ask(a, tk, body, q, incoming, busy),
    };
    if let Some(e) = &q.error {
        body = body.child(
            text(e.clone())
                .font(tk.txs(400.))
                .color(tk.destructive)
                .role("alert")
                .wrap_anywhere(),
        );
    }
    layer.push(crate::shell::anchored(
        tk,
        crate::shell::glass(tk, body),
        &anchor,
        Placement::BottomStart,
        tk.r(0.375),
    ));
}

fn choices(tk: &Tk) -> El {
    row()
        .key("history-answer-choices")
        .role("group")
        .w_full()
        .flex_wrap()
        .gap(tk.r(0.375))
}

fn choice(tk: &Tk, key: String, label: &str, enabled: bool) -> El {
    button(
        tk,
        key,
        Variant::Outline,
        Size::Sm,
        None,
        &t(label),
        enabled,
    )
}

fn ask(a: &App, tk: &Tk, body: El, q: &Question, incoming: bool, busy: bool) -> El {
    let label = t(if incoming {
        "transactions:timeline.answer.fromName"
    } else {
        "transactions:timeline.answer.toName"
    });
    let input = TextInput::new(&a.txs.answers.name)
        .label(label.clone())
        .placeholder(label)
        .width(None)
        .height(tk.r(2.))
        .text_style(tk.tsm(400.))
        .read_only(busy)
        .on_edit(edit)
        .build(&crate::txdetail::widgets::form_kit(tk))
        .key("history-answer-name");
    let mut body = body.child(ui::private_editor(tk, input, &a.txs.answers.name, false));
    let suggested: Vec<_> = names(a, q.row.flow)
        .into_iter()
        .enumerate()
        .map(|(i, name)| {
            let picked = a.txs.answers.name.text.trim() == name;
            ui::chip(tk, &format!("history-answer-name-{i}"), &name, picked).on_press(
                move |a: &mut App| {
                    a.txs.answers.name = TextEdit::new(if picked { "" } else { &name });
                },
            )
        })
        .collect();
    if !suggested.is_empty() && !busy {
        body = body.child(
            row()
                .w_full()
                .flex_wrap()
                .gap(tk.r(0.125))
                .children(suggested),
        );
    }
    let answers = if incoming {
        [
            ("buy", "transactions:timeline.answer.buy"),
            ("income", "transactions:timeline.answer.income"),
        ]
    } else {
        [
            ("spend", "transactions:timeline.answer.spend"),
            ("sell", "transactions:timeline.answer.sell"),
        ]
    };
    // A second press on a card that just moved on must not answer the next one.
    let id = &q.row.id;
    let mut list = choices(tk);
    for (kind, label) in answers {
        let active = match &a.txs.answers.saving {
            Some(s) => s.kind == kind,
            None => busy && kind == "income",
        };
        let el = ui::button::button_busy(
            tk,
            format!("history-answer-{kind}-{id}"),
            Variant::Outline,
            Size::Sm,
            active,
            None,
            &t(label),
            !busy,
        );
        list = list.child(if busy {
            el
        } else {
            el.on_press(move |a: &mut App| choose(a, kind))
        });
    }
    let el = choice(
        tk,
        format!("history-answer-own-{id}"),
        "transactions:timeline.answer.own",
        !busy,
    );
    list = list.child(if busy {
        el
    } else {
        el.on_press(|a: &mut App| step(a, Step::Own))
    });
    body = body.child(list);
    let left = a.txs.timeline.index(&a.txs).questions;
    let small = |key: &str, label: &str| {
        button(
            tk,
            format!("{key}-{id}"),
            Variant::Ghost,
            Size::Xs,
            None,
            &t(label),
            !busy,
        )
    };
    let (skip, more) = (
        small("history-answer-skip", "transactions:timeline.answer.skip"),
        small("history-answer-more", "transactions:timeline.answer.more"),
    );
    let (skip, more) = if busy {
        (skip, more)
    } else {
        let id = q.row.id.clone();
        (
            skip.on_press(next),
            more.on_press(move |a: &mut App| {
                a.txs.answers.close();
                super::super::open_detail(a, &id, "classify");
            }),
        )
    };
    body.child(
        row()
            .w_full()
            .center_y()
            .justify_between()
            .child(row().gap(tk.r(0.125)).child(skip).child(more))
            .child(
                text(crate::i18n::tc(
                    "transactions:timeline.answer.left",
                    left,
                    &[],
                ))
                .font(tk.txs(400.))
                .color(tk.muted_fg),
            ),
    )
}

fn edit(a: &mut App) -> &mut TextEdit {
    &mut a.txs.answers.name
}

fn step(a: &mut App, to: Step) {
    if a.txs.answers.saving.is_none()
        && let Some(q) = &mut a.txs.answers.open
    {
        q.step = to;
        q.error = None;
    }
}

fn back(tk: &Tk) -> El {
    button(
        tk,
        "history-answer-back",
        Variant::Ghost,
        Size::Sm,
        None,
        &t("transactions:timeline.answer.back"),
        true,
    )
    .on_press(|a: &mut App| step(a, Step::Ask))
}

fn own(tk: &Tk, body: El, id: &str) -> El {
    let id = id.to_owned();
    body.child(
        text(t("transactions:timeline.answer.ownHint"))
            .font(tk.tsm(400.))
            .color(tk.fg)
            .wrap(),
    )
    .child(
        choices(tk)
            .child(
                choice(
                    tk,
                    "history-answer-link".into(),
                    "transactions:timeline.answer.ownLink",
                    true,
                )
                .on_press(move |a: &mut App| {
                    if !blocked(a) {
                        a.txs.answers.close();
                        crate::custody::page::open_link(a, Some(id.clone()));
                    }
                }),
            )
            .child(
                choice(
                    tk,
                    "history-answer-connect".into(),
                    "transactions:timeline.answer.ownConnect",
                    true,
                )
                .on_press(|a: &mut App| {
                    if !blocked(a) && !a.ov.add_open && !crate::wallets::add::submitting(a) {
                        a.txs.answers.close();
                        crate::wallets::add::open(a, Some("descriptor"));
                    }
                }),
            )
            .child(back(tk)),
    )
}

fn confirm(tk: &Tk, body: El, scope: &Value, artifact: &Value) -> El {
    let cur = scope["fiat_currency"].as_str().unwrap_or("EUR");
    let mut lines = col().w_full().gap(tk.r(0.25));
    for y in artifact["delta"]["years"].as_array().into_iter().flatten() {
        let year = y["year"].to_string();
        for (key, label) in [
            ("income", "transactions:timeline.answer.incomeYear"),
            (
                "realized_gain_loss",
                "transactions:timeline.answer.gainYear",
            ),
        ] {
            let Some(value) = y[key]
                .as_str()
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|v| *v != 0.)
            else {
                continue;
            };
            lines = lines.child(
                row()
                    .w_full()
                    .justify_between()
                    .gap(tk.r(0.5))
                    .child(
                        text(tr(label, &[("year", &year)]))
                            .font(tk.tsm(400.))
                            .color(tk.fg),
                    )
                    .child(
                        text(crate::format::signed_fiat(value, cur))
                            .font(tk.tsm(600.))
                            .color(tk.fg),
                    ),
            );
        }
    }
    let mut body = body
        .child(
            text(t("transactions:timeline.answer.effect"))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap(),
        )
        .child(lines);
    if artifact["before"]["quarantines"] != artifact["after"]["quarantines"] {
        body = body.child(
            text(t("transactions:timeline.answer.held"))
                .font(tk.txs(400.))
                .color(tk.warn.text)
                .wrap(),
        );
    }
    body.child(
        choices(tk)
            .child(
                button(
                    tk,
                    "history-answer-apply",
                    Variant::Default,
                    Size::Sm,
                    None,
                    &t("transactions:timeline.answer.apply"),
                    true,
                )
                .on_press(apply),
            )
            .child(back(tk)),
    )
}

// SYNTHETIC. The local timeline scene with two unexplained payments, one asked.
pub(in crate::transactions) fn scene(a: &mut App) {
    super::scene(a, false);
    let fiat = super::super::fiat_mode(a);
    for r in &mut a.txs.rows {
        if ["old-2024-1", "sale"].contains(&r.id.as_str()) {
            r.question = true;
            r.counterparty.clear();
        }
    }
    a.txs.refilter(fiat);
    next(a);
}

#[cfg(test)]
mod tests;
