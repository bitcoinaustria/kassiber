//! Settles an unexplained payment where it sits on the time axis. The core
//! decides which payments are unexplained, which two of them fit only each
//! other, and what an answer does to the books.
//!
//! A likely move between own wallets comes first, with the reasons for it and
//! its effect, because without the link it books as a sale. For the rest the
//! card says how the payment is booked now and what each answer would change.
use rune::{Color, El, Tx, col, el, row, text};
use rune_kit::Placement;
use serde_json::{Value, json};

use super::board::Board;
use super::index::{Goal, Index, Slot};
use super::paths::{self, Detour};
use super::{ListState, TxUi, selected_row};
use crate::app::{App, Reply, Ticket, ToastTone, moved::Moved};
use crate::custody::model::AUTOMATIC_UNDO_DAYS;
use crate::custody::unlink::common;
use crate::i18n::{has, t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::transactions::model::{Flow, Match, Row, Side};
use crate::ui::{
    self,
    button::{Size, Variant, button},
    pixels,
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
    open: Option<Box<Question>>,
    /// A jump is on its way to a payment that has not been read yet.
    arriving: bool,
    /// Started from the toolbar: an answer leads to the next of these.
    walk: Option<Goal>,
    /// Where the walk through all gaps stands.
    stage: Option<Goal>,
    /// Outlives the card, so an answer under way still lands after closing it.
    saving: Option<Save>,
    undoing: Option<(Ticket, Vec<Edit>)>,
    refresh_at: Option<f64>,
}

/// A request that takes back one stored change.
type Edit = (&'static str, Value);

struct Question {
    slot: Slot,
    wallet: String,
    row: Row,
    /// The proven way back, when the coins returned from an unknown wallet.
    detour: Option<Detour>,
    /// What following the coins found.
    trail: follow::Trail,
    step: Step,
    error: Option<String>,
    /// App clock when it opened, for the short pulse along the strip.
    since: f64,
    /// How the shown plan is made, to make it again for a changed book.
    again: Option<fn(Plan) -> Step>,
    moved: Moved,
}

/// A change the core calculates on a copy of the book `book` names.
struct Plan {
    ticket: Option<Ticket>,
    book: Option<Value>,
    artifact: Option<Value>,
}

enum Step {
    /// Is it the move the core found?
    Match(Plan),
    Ask,
    /// The coins may have gone to a wallet the book does not know.
    Missing,
    /// Joining both ends without that wallet.
    Bridge(Plan),
    /// The other side is one of the owner's wallets: linked or not yet added.
    Own,
    Income(Plan),
    /// Where the coins went, asked from a server.
    Follow,
    /// All of them came back. Joining both ends.
    Found(Plan),
}

struct Save {
    ticket: Ticket,
    id: String,
    slot: Slot,
    wallet: String,
    pos: usize,
    kind: &'static str,
    goal: Goal,
    stage: Stage,
    /// Declining a move in parts declines each part. This is still to be sent.
    rest: Vec<Value>,
    /// What takes back the parts already saved. A joined detour knows it
    /// beforehand, because the card can be closed by the time it is saved.
    undo: Vec<Edit>,
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Edit,
    Income,
    Link,
    Decline,
    Bridge,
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
        self.walk = None;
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
    let walk = a.txs.answers.walk;
    a.txs.answers.close();
    a.txs.answers.walk = walk;
    a.txs.answers.arriving = true;
    arrive(a);
}

/// Goes through the payments one kind at a time, from the last back to the first.
pub(super) fn walk(a: &mut App, goal: Goal) {
    if blocked(a) {
        return;
    }
    let ui = &a.txs;
    let here = ui.answers.open.as_ref().map(|q| q.row.id.clone());
    let target = ui.timeline.next_review(ui.timeline.index(ui), goal);
    a.txs.answers.close();
    let Some(target) = target else {
        return;
    };
    go(a, goal, target);
    // The only question left: skipping it closes the card.
    if here.is_some() && a.txs.answers.open.as_ref().map(|q| &q.row.id) == here.as_ref() {
        a.txs.answers.close();
    }
}

fn go(a: &mut App, goal: Goal, (slot, wallet, pos): (Slot, String, usize)) {
    a.txs.answers.close();
    if goal == Goal::Gap {
        // Missing history is explained beside the event below the board.
        return a.txs.timeline.target(slot, wallet, pos, goal);
    }
    a.txs.answers.walk = Some(goal);
    if !wallet.is_empty() {
        return open(a, slot, &wallet, pos);
    }
    if a.txs.timeline.remote().is_some() {
        a.txs.timeline.target(slot, wallet, pos, goal);
        a.txs.answers.arriving = true;
    } else {
        a.txs.timeline.jump(slot);
    }
}

/// A missing link is settled with one press, a missing wallet needs an import,
/// and missing history needs a file. Offer them in that order.
const GAPS: [Goal; 3] = [Goal::Match, Goal::Missing, Goal::Gap];

/// Missing wallets include the detours, which arrive in a read of their own.
fn targets(ui: &TxUi, index: &Index, goal: Goal) -> Vec<(Slot, usize, usize)> {
    let mut found = index.targets(goal).to_vec();
    // In a selection too large to load, the daemon counts them.
    if goal == Goal::Missing && ui.timeline.remote().is_none() {
        let rows = ui.timeline.rows(ui);
        for d in paths::detours(ui).iter().filter(|d| !d.counted) {
            let slot = Slot::new(&d.left.replace('T', " "), ui.timeline.scale);
            let cell = index
                .columns
                .binary_search_by_key(&slot, |c| c.slot)
                .ok()
                .and_then(|col| {
                    index.columns[col].lanes.iter().find_map(|(&lane, cell)| {
                        let at = cell.rows.iter().position(|&i| rows[i].id == d.out)?;
                        rows[cell.rows[at]].question.then_some((lane, at))
                    })
                });
            found.extend(cell.map(|(lane, pos)| (slot, lane, pos)));
        }
        found.sort_unstable();
        found.dedup();
    }
    found
}

/// Matches to confirm, and everything else that is missing.
pub(super) fn open_gaps(ui: &TxUi, index: &Index) -> (usize, usize) {
    let counted = index.targets(Goal::Missing).len();
    let detours = targets(ui, index, Goal::Missing)
        .len()
        .saturating_sub(counted);
    (index.matches, index.missing + detours + index.gaps)
}

/// The next gap of any kind, from the last one back to the first.
pub(super) fn next_gap(a: &mut App) {
    if blocked(a) {
        return;
    }
    let ui = &a.txs;
    let index = ui.timeline.index(ui);
    let name = |lane: usize| index.wallets.get(lane).cloned().unwrap_or_default();
    let here = ui
        .timeline
        .selected
        .as_ref()
        .map(|(slot, wallet)| (*slot, wallet.clone(), ui.timeline.event_pos));
    let start = ui
        .answers
        .stage
        .and_then(|stage| GAPS.iter().position(|g| *g == stage));
    let mut target = None;
    if let (Some(i), Some(here)) = (start, &here) {
        let goal = GAPS[i];
        let inside = ui
            .timeline
            .remote()
            .and_then(|c| c.next_event(&(here.0, here.1.clone()), here.2, goal));
        target = match inside {
            Some(pos) => Some((goal, (here.0, here.1.clone(), pos))),
            None => targets(ui, index, goal)
                .into_iter()
                .map(|(slot, lane, pos)| (slot, name(lane), pos))
                .find(|t| t > here)
                .map(|t| (goal, t)),
        };
    }
    if target.is_none() {
        let first = start.map_or(0, |i| i + 1);
        target = (0..GAPS.len()).find_map(|n| {
            let goal = GAPS[(first + n) % GAPS.len()];
            let &(slot, lane, pos) = targets(ui, index, goal).first()?;
            Some((goal, (slot, name(lane), pos)))
        });
    }
    let open = ui.answers.showing();
    let Some((goal, target)) = target else {
        a.txs.answers.close();
        return;
    };
    let same = here.as_ref() == Some(&target);
    a.txs.answers.stage = Some(goal);
    if open && same {
        // Nothing else is left to look at.
        a.txs.answers.close();
    } else {
        go(a, goal, target);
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
        let clock = a.clock;
        let matched = row.matched.is_some();
        let detour = paths::detours(&a.txs)
            .into_iter()
            .find(|d| d.out == row.id && !matched);
        let missing = !matched && (row.missing || detour.is_some());
        a.txs.answers.open = Some(Box::new(Question {
            slot,
            wallet,
            row,
            detour,
            trail: follow::Trail::default(),
            step: if missing { Step::Missing } else { Step::Ask },
            error: None,
            since: clock,
            again: None,
            moved: Moved::default(),
        }));
        if matched {
            calculate(a, Step::Match);
        }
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
                    (0..activity.total.max(activity.rows.len()))
                        .find(|&pos| selected_row(ui, pos).is_some_and(|r| r.id == q.row.id))
                });
                keep = found.is_some_and(|pos| selected_row(ui, pos).is_some_and(|r| r.question));
                if let Some(pos) = found.filter(|_| keep) {
                    a.txs.timeline.event_pos = pos;
                    changed = true;
                }
            }
        }
        // The card shows what the list shows now, and so does the plan for it.
        if keep
            && a.txs.answers.saving.is_none()
            && let Some(r) = selected_row(&a.txs, a.txs.timeline.event_pos)
            && let Some(q) = &a.txs.answers.open
            && !q.row.same_facts(r)
        {
            let row = r.clone();
            let again: Option<fn(Plan) -> Step> = match q.step {
                Step::Match(_) if row.matched.is_some() => Some(Step::Match),
                Step::Income(_) => Some(Step::Income),
                _ => None,
            };
            if let Some(q) = &mut a.txs.answers.open {
                q.row = row;
                // Whatever was chosen was chosen for the old facts: only a press confirms.
                q.moved.replaced |= again.is_some();
            }
            if let Some(step) = again {
                calculate(a, step);
            }
            changed = true;
        }
        // The match can be gone after a re-read. The payment still asks.
        if keep
            && matches!(&a.txs.answers.open, Some(q) if matches!(q.step, Step::Match(_)))
            && let Some(r) = selected_row(&a.txs, a.txs.timeline.event_pos)
            && r.matched.is_none()
            && let Some(q) = &mut a.txs.answers.open
        {
            q.row.matched = None;
            q.step = unmatched(q);
            changed = true;
        }
        if !keep {
            changed |= a.txs.answers.close();
        }
    }
    if a.txs.answers.showing() && !known {
        tx.focus_when_shown(CARD, tx.focus_visible());
    }
    if frame(a).is_some() {
        tx.wake_after(std::time::Duration::from_millis(20));
        changed = true;
    }
    follow::poll(a, tx);
    changed
}

/// Leaving the page keeps an answer under way and catches up on the reads.
pub(in crate::transactions) fn leave(a: &mut App) {
    a.txs.answers.close();
    if a.txs.answers.refresh_at.take().is_some() {
        a.refresh_reads();
    }
}

/// The pulse along the strip runs once when the card opens.
fn frame(a: &App) -> Option<u8> {
    let q = a.txs.answers.open.as_ref()?;
    let still = a.shell.marks.reduced_motion();
    pixels::frame_at(a.clock - q.since).filter(|_| !still)
}

fn choose(a: &mut App, kind: &'static str) {
    if blocked(a) || a.txs.answers.saving.is_some() {
        return;
    }
    if kind == "income" {
        return calculate(a, Step::Income);
    }
    let Some(q) = &a.txs.answers.open else { return };
    let mut args = json!({"transaction":q.row.id, "expected_scope":a.expected_scope()});
    if kind == UNKNOWN {
        // Not an answer to the books, only a remark so it does not ask again.
        args["note"] = json!(remark(&q.row));
    } else {
        args["kind"] = json!(kind);
    }
    save(
        a,
        "ui.transactions.metadata.update",
        args,
        kind,
        Stage::Edit,
    );
}

const UNKNOWN: &str = "unknown";
const DISMISS: &str = "ui.transfers.dismiss";
const REOPEN: &str = "ui.custody.review.plan";

fn remark(r: &Row) -> String {
    t(if r.flow == Flow::Incoming {
        "transactions:timeline.answer.unknownFrom"
    } else {
        "transactions:timeline.answer.unknownTo"
    })
}

/// Starts a plan for the open payment. Its first request names the book.
fn calculate(a: &mut App, step: fn(Plan) -> Step) {
    let ticket = a.send_ticket("ui.review.cases", json!({"limit":1}), READ);
    if let Some(q) = &mut a.txs.answers.open {
        q.error = None;
        q.again = Some(step);
        q.step = step(Plan {
            ticket: Some(ticket),
            book: None,
            artifact: None,
        });
    }
}

/// What the suggested move lost beside its recorded fee, in sats.
fn short(q: &Question) -> f64 {
    q.row.matched.as_ref().map_or(0., |m| m.missing_sat)
}

/// Out and in of the suggested move, once for each part that arrived.
fn legs(q: &Question) -> Vec<[&str; 2]> {
    q.row.matched.as_ref().map_or(vec![], |m| {
        let legs = m.received.iter().map(|p| [&*m.sent.id, &*p.id]);
        legs.collect()
    })
}

const REASON: &str = "Answered on the timeline";

fn operations(q: &Question) -> Vec<Value> {
    match q.step {
        Step::Income(_) => vec![json!({"type":"kind_override", "transaction_id":q.row.id,
            "kind":"income", "reason":REASON})],
        Step::Match(_) => legs(q)
            .into_iter()
            .map(|[out, input]| {
                let mut pair = json!({"type":"pair", "out_transaction_id":out,
                    "in_transaction_id":input, "pair_kind":"manual", "policy":"carrying-value",
                    "reason":"Confirmed on the timeline"});
                // Left open, the difference would hold the reports. The card
                // names it before it can be confirmed.
                if short(q) > 0. {
                    pair["residual"] = json!("network_fee");
                }
                pair
            })
            .collect(),
        Step::Found(_) => q.trail.operation(&q.row.id).into_iter().collect(),
        Step::Bridge(_) => q.detour.as_ref().map_or(vec![], |d| {
            let mut ops = vec![
                json!({"type":"custody_gap", "action":"create", "gap_id":d.gap,
                "reason":"Own wallet that is no longer available"}),
            ];
            // The card names this cost before it can be confirmed.
            if d.cost > 0. {
                ops.push(json!({"type":"custody_gap", "action":"classify_residual",
                    "classification":"network_fee", "gap_id":d.gap,
                    "reason":"Fees on the way through that wallet"}));
            }
            ops
        }),
        _ => vec![],
    }
}

/// What a payment without a suggested counterpart asks.
fn unmatched(q: &Question) -> Step {
    if q.row.missing || q.detour.is_some() {
        Step::Missing
    } else {
        Step::Ask
    }
}

fn save(a: &mut App, request: &str, args: Value, kind: &'static str, stage: Stage) {
    let ticket = a.send_ticket(request, args, SAVE);
    let pos = a.txs.timeline.event_pos;
    let Some(q) = &mut a.txs.answers.open else {
        return;
    };
    q.error = None;
    let goal = if q.row.matched.is_some() {
        Goal::Match
    } else if q.row.missing || q.detour.is_some() {
        Goal::Missing
    } else {
        Goal::Question
    };
    a.txs.answers.saving = Some(Save {
        ticket,
        id: q.row.id.clone(),
        slot: q.slot,
        wallet: q.wallet.clone(),
        pos,
        kind,
        goal,
        stage,
        rest: vec![],
        undo: vec![],
    });
}

fn apply(a: &mut App) {
    let Some(q) = &a.txs.answers.open else { return };
    let (plan, kind, stage) = match &q.step {
        Step::Match(plan) | Step::Found(plan) => (plan, "transfer", Stage::Link),
        Step::Income(plan) => (plan, "income", Stage::Income),
        Step::Bridge(plan) => (plan, "transfer", Stage::Bridge),
        _ => return,
    };
    let (Some(book), Some(artifact)) = (&plan.book, &plan.artifact) else {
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
        "expected_scope":{"workspace_id":book["workspace_id"], "profile_id":book["profile_id"]},
        "artifact":artifact, "idempotency_key":key,
    });
    let undo = q
        .detour
        .as_ref()
        .filter(|_| stage == Stage::Bridge)
        .map(|d| {
            // Reopening is planned again, against the book as it is by then.
            (
                REOPEN,
                json!({"action":"reopen", "gap_id":d.gap, "reason":"Undone on the timeline"}),
            )
        });
    save(a, "ui.review.apply", args, kind, stage);
    if let Some(s) = &mut a.txs.answers.saving {
        s.undo.extend(undo);
    }
}

fn decline(a: &mut App) {
    if a.txs.answers.saving.is_some() {
        return;
    }
    let Some(q) = &a.txs.answers.open else { return };
    // A clear "no" gets the longest expiry. The daemon reads 0 as its default.
    let mut rest: Vec<_> = legs(q)
        .into_iter()
        .map(|[out, input]| {
            json!({"tx_out":out, "tx_in":input, "expires_in_days":AUTOMATIC_UNDO_DAYS,
                "reason":"Declined on the timeline", "expected_scope":a.expected_scope()})
        })
        .collect();
    if rest.is_empty() {
        return;
    }
    let first = rest.remove(0);
    save(a, DISMISS, first, "transfer", Stage::Decline);
    if let Some(s) = &mut a.txs.answers.saving {
        s.rest = rest;
    }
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
        follow::TAG => follow::reply(a, r),
        SAVE => saved(a, r),
        UNDO => undone(a, r),
        _ => {}
    }
}

fn planned(a: &mut App, r: &Reply) {
    let Some(q) = &a.txs.answers.open else { return };
    let (Step::Match(plan) | Step::Income(plan) | Step::Bridge(plan) | Step::Found(plan)) = &q.step
    else {
        return;
    };
    if !plan.ticket.as_ref().is_some_and(|ticket| ticket.answers(a)) {
        return;
    }
    let income = matches!(q.step, Step::Income(_));
    let (book, operations) = (plan.book.clone(), operations(q));
    let fail = |a: &mut App, message: String| {
        if let Some(q) = &mut a.txs.answers.open {
            q.error = Some(message);
            match &mut q.step {
                // The suggestion stands. The full dialog can still explain it.
                Step::Match(plan) | Step::Found(plan) => plan.ticket = None,
                Step::Bridge(_) => q.step = Step::Missing,
                step => *step = Step::Ask,
            }
        }
    };
    if is_stale(r) && recalculate(a, false) {
        return;
    }
    if r.error.is_some() {
        return fail(a, message(r));
    }
    let Some(book) = book else {
        let book = json!({
            "workspace_id":r.data["workspace_id"], "profile_id":r.data["profile_id"],
            "input_version":r.data["input_version"], "fiat_currency":r.data["fiat_currency"],
        });
        let args = json!({
            "expected_scope":{"workspace_id":book["workspace_id"], "profile_id":book["profile_id"]},
            "expected_input_version":book["input_version"], "operations":operations,
        });
        let ticket = a.send_ticket("ui.review.plan", args, READ);
        if let Some(Question {
            step: Step::Match(plan) | Step::Income(plan) | Step::Bridge(plan) | Step::Found(plan),
            ..
        }) = a.txs.answers.open.as_deref_mut()
        {
            plan.ticket = Some(ticket);
            plan.book = Some(book);
        }
        return;
    };
    let artifact = r.data.get("artifact").unwrap_or(&r.data).clone();
    if ["workspace_id", "profile_id"]
        .iter()
        .any(|k| artifact[*k] != book[*k])
        || artifact["base_input_version"] != book["input_version"]
    {
        return fail(a, t("transactions:tax.acquisition.invalidPreview"));
    }
    // Income that changes nothing leaves nothing to decide: the choice itself
    // was the confirmation. A plan made again for a changed book needs a new one.
    let again = (a.txs.answers.open.as_ref()).is_some_and(|q| q.moved.checks > 0);
    let now = income && !again && neutral(&artifact);
    if let Some(Question {
        step: Step::Match(plan) | Step::Income(plan) | Step::Bridge(plan) | Step::Found(plan),
        ..
    }) = a.txs.answers.open.as_deref_mut()
    {
        plan.ticket = None;
        plan.artifact = Some(artifact);
    }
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
    let scope = a.expected_scope();
    if r.error.is_some() {
        // The parts declined so far belong to an answer that was not given.
        if s.stage == Stage::Decline {
            let undo = std::mem::take(&mut s.undo);
            match &mut a.txs.answers.undoing {
                // One undo at a time. This one follows.
                Some((_, rest)) => rest.extend(undo),
                None => revert(a, undo),
            }
        }
        // Keep the question open. A stale plan is calculated again.
        let here = a
            .txs
            .answers
            .open
            .as_ref()
            .is_some_and(|q| q.row.id == s.id);
        if here && is_stale(r) && recalculate(a, true) {
            return;
        }
        match &mut a.txs.answers.open {
            Some(q) if q.row.id == s.id => {
                let matched = matches!(q.step, Step::Match(_));
                if !matched {
                    q.step = unmatched(q);
                }
                if let Some(q) = &mut a.txs.answers.open {
                    q.error = Some(message(r));
                }
            }
            _ => failed(a, "transactions:timeline.answer.failed", &message(r)),
        }
        return;
    }
    let restore = |event: Option<&str>| {
        event.map(|event| {
            (
                "ui.transactions.history.revert",
                json!({"transaction":s.id, "event":event, "require_current":true,
                    "expected_scope":scope}),
            )
        })
    };
    let undo: Vec<Edit> = match s.stage {
        Stage::Income => restore(common::applied_id(&r.data, "history_event_id").as_deref())
            .into_iter()
            .collect(),
        Stage::Edit => restore(r.data["history_event_id"].as_str())
            .into_iter()
            .collect(),
        Stage::Link => r.data["operations"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|done| done["result"]["pair_id"].as_str())
            .map(|id| {
                (
                    "ui.transfers.unpair",
                    json!({"pair_id":id, "expected_scope":scope}),
                )
            })
            .collect(),
        Stage::Bridge => std::mem::take(&mut s.undo),
        Stage::Decline => {
            s.undo.extend(r.data["id"].as_str().map(|id| {
                (
                    "ui.transfers.dismissals.delete",
                    json!({"dismissal_id":id, "expected_scope":scope}),
                )
            }));
            if !s.rest.is_empty() {
                let next = s.rest.remove(0);
                s.ticket = a.send_ticket(DISMISS, next, SAVE);
                a.txs.answers.saving = Some(s);
                return;
            }
            std::mem::take(&mut s.undo)
        }
    };
    finish(a, s, undo, scope);
}

/// Makes the shown plan again for a book that changed. The user confirms the new one.
fn recalculate(a: &mut App, pressed: bool) -> bool {
    let Some(q) = &mut a.txs.answers.open else {
        return false;
    };
    let planned = matches!(
        q.step,
        Step::Match(_) | Step::Income(_) | Step::Bridge(_) | Step::Found(_)
    );
    let Some(step) = q.again.filter(|_| planned && q.moved.again(pressed)) else {
        return false;
    };
    calculate(a, step);
    true
}

fn is_stale(r: &Reply) -> bool {
    common::is_stale(r.error_detail["code"].as_str())
}

fn message(r: &Reply) -> String {
    if is_stale(r) {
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

fn finish(a: &mut App, s: Save, undo: Vec<Edit>, scope: Value) {
    notify(a, &s, undo, scope);
    super::super::reload_if_open(a, &json!({"transaction_id":s.id}));
    if a.route.path() != "/transactions" {
        return a.refresh_reads();
    }
    let linked = matches!(s.stage, Stage::Link | Stage::Bridge);
    // An answered payment shows its answer until then. These change others too.
    let now = linked || s.stage == Stage::Decline;
    a.txs.answers.refresh_at = Some(a.clock + if now { 0. } else { SETTLE });
    let current = a
        .txs
        .answers
        .open
        .as_ref()
        .is_some_and(|q| q.row.id == s.id);
    let ui = &mut a.txs;
    let whole = ui
        .rows
        .iter()
        .find(|r| r.id == s.id)
        .and_then(|r| r.matched.clone());
    let involved = |r: &Row| whole.as_ref().is_some_and(|m| m.has(&r.id));
    if s.stage == Stage::Decline {
        // Each payment asks on its own again.
        for r in ui.rows.iter_mut().filter(|r| involved(r)) {
            r.matched = None;
        }
        ui.timeline.invalidate();
        if let Some(q) = ui.answers.open.as_mut().filter(|_| current) {
            q.row.matched = None;
            q.step = unmatched(q);
            q.error = None;
        }
        return;
    }
    // Reflect the answer now. The next read replaces these rows, and draws a
    // confirmed move as one.
    for r in ui.rows.iter_mut().filter(|r| r.id == s.id) {
        r.question = false;
        if !linked && s.kind != UNKNOWN {
            r.tx_type = capital(s.kind);
        } else if s.kind == UNKNOWN {
            r.counterparty = remark(r);
        }
    }
    if linked {
        for r in ui.rows.iter_mut().filter(|r| involved(r)) {
            r.question = false;
        }
    }
    let goal = s.goal;
    let scale = ui.timeline.scale;
    let selection = (s.slot, s.wallet);
    let next = ui
        .timeline
        .remote()
        .and_then(|c| c.next_event(&selection, s.pos, goal));
    let h = &mut ui.timeline;
    for c in [&mut h.calendar, &mut h.retained].into_iter().flatten() {
        c.answered(&s.id, &selection, s.pos, scale, goal);
    }
    ui.timeline.invalidate();
    if !current {
        return;
    }
    // Only a walk leads on. A single answer given on the board is done.
    if ui.answers.walk != Some(goal) {
        ui.answers.close();
        return;
    }
    if goal != Goal::Question {
        return next_gap(a);
    }
    if let Some(pos) = next {
        ui.answers.open = None;
        return open(a, selection.0, &selection.1, pos);
    }
    let index = a.txs.timeline.index(&a.txs);
    if index.targets(goal).is_empty() {
        a.txs.answers.close();
    } else {
        walk(a, goal);
    }
}

fn capital(kind: &str) -> String {
    let mut c = kind.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

fn notify(a: &mut App, s: &Save, edits: Vec<Edit>, scope: Value) {
    let actions = if edits.is_empty() {
        vec![]
    } else {
        vec![crate::toastopen::ToastAction {
            id: "undo-answer",
            label: t("transactions:timeline.answer.undo"),
            name: t("transactions:timeline.answer.undoLong"),
            look: Default::default(),
            run: std::rc::Rc::new(move |a| {
                // One Undo at a time. This one can be pressed again.
                if a.txs.answers.undoing.is_some() {
                    return;
                }
                a.toasts.retain(|toast| toast.key != Some("tx-answer"));
                if !a.locked && a.expected_scope() == scope {
                    revert(a, edits.clone());
                }
            }),
        }]
    };
    let title = match s.stage {
        Stage::Link | Stage::Bridge => t("transactions:timeline.answer.linked"),
        Stage::Decline => t("transactions:timeline.answer.declined"),
        _ if s.kind == UNKNOWN => t("transactions:timeline.answer.unknownSaved"),
        _ => tr(
            "transactions:timeline.answer.saved",
            &[("answer", &t(&format!("transactions:type.{}", s.kind)))],
        ),
    };
    a.toast_with(ToastTone::Success, &title, None, Some("tx-answer"), actions);
}

fn revert(a: &mut App, mut edits: Vec<Edit>) {
    if edits.is_empty() {
        return;
    }
    let (kind, args) = edits.remove(0);
    let ticket = a.send_ticket(kind, args, UNDO);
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
    let (_, mut rest) = a.txs.answers.undoing.take().unwrap();
    if r.kind == REOPEN && r.error.is_none() {
        rest.insert(
            0,
            (
                "ui.custody.review.apply",
                json!({"action":"reopen", "gap_id":r.data["gap_id"],
                    "expected_input_version":r.data["input_version"],
                    "reason":"Undone on the timeline"}),
            ),
        );
    }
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

type Named = (String, String);

/// The two sides of a movement around the pixel strip, as the transaction
/// panel draws a purchase.
fn strip(a: &App, tk: &Tk, [from, to]: [Named; 2], colors: [Color; 2]) -> El {
    arrivals(a, tk, from, vec![to], colors)
}

/// The same with everything that arrived. Parts in one wallet share its name.
fn arrivals(a: &App, tk: &Tk, from: Named, to: Vec<Named>, colors: [Color; 2]) -> El {
    let side = |found: Vec<Named>, right: bool| {
        let mut side = col().min_w(0.).shrink().gap(tk.r(0.125));
        if right {
            side = side.items_end();
        }
        let mut above = None;
        for (label, value) in found {
            if above.as_ref() != Some(&label) {
                if above.is_some() {
                    side = side.child(el().size(1., tk.r(0.25)));
                }
                side = side.child(
                    text(label.clone())
                        .font(tk.txs(400.))
                        .color(tk.muted_fg)
                        .truncate(),
                );
            }
            above = Some(label);
            side = side.child(
                text(value)
                    .font(tk.tsm(600.).features("'tnum' 1"))
                    .color(tk.fg)
                    .truncate(),
            );
        }
        side
    };
    row()
        .key("history-answer-strip")
        .w_full()
        .center_y()
        .justify_between()
        .gap(tk.r(0.5))
        .px(tk.r(0.75))
        .py(tk.r(0.625))
        .radius(tk.r(0.75))
        .fill(tk.muted.alpha(0.5))
        .child(side(vec![from], false))
        .child(
            pixels::Strip {
                colors,
                pitch: tk.r(0.25),
                columns: pixels::Strip::columns(tk.r(6.), tk.r(0.25), 17, 61),
                dense: false,
                vertical: false,
                reverse: false,
                clear: None,
                dashed: false,
                frame: frame(a),
            }
            .view(tk)
            .a11y_hidden(),
        )
        .child(side(to, true))
}

fn title(q: &Question) -> String {
    if matches!(q.step, Step::Follow | Step::Found(_)) {
        return follow::title(q);
    }
    let incoming = q.row.flow == Flow::Incoming;
    let late = q.row.matched.as_ref().is_some_and(|m| m.late);
    t(match (&q.step, incoming) {
        (Step::Match(_), true) if late => "transactions:timeline.answer.lateFrom",
        (Step::Match(_), false) if late => "transactions:timeline.answer.lateTo",
        (Step::Match(_), _) => "transactions:timeline.answer.matchTitle",
        (Step::Missing | Step::Bridge(_), _) => "transactions:timeline.answer.missingTitle",
        (_, true) => "transactions:timeline.answer.fromTitle",
        _ => "transactions:timeline.answer.toTitle",
    })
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
    let when = match q.slot {
        Slot::Unknown => t("transactions:timeline.undated"),
        Slot::Dated(_) => Slot::new(&q.row.date, super::Scale::Day).label(super::Scale::Day),
    };
    let incoming = q.row.flow == Flow::Incoming;
    let title = title(q);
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
    let head = row()
        .w_full()
        .gap(tk.r(0.5))
        .justify_between()
        .child(
            col()
                .min_w(0.)
                .shrink()
                .gap(tk.r(0.125))
                .child(text(when).font(tk.txs(400.)).color(tk.muted_fg))
                .child(
                    text(title.clone())
                        .font(tk.tbase(600.))
                        .color(tk.fg)
                        .wrap()
                        .role("heading"),
                ),
        )
        .child(close);
    let body = col()
        .key(CARD)
        .role("dialog")
        .label(title)
        .focusable(true)
        .w(tk.r(21.))
        .padding(tk.r(1.))
        .gap(tk.r(0.75))
        .child(head);
    let mut body = match (&q.step, &q.row.matched) {
        (Step::Match(plan), Some(m)) => matched(a, tk, body, q, plan, m),
        (Step::Missing, _) => missing(a, tk, body, q),
        (Step::Bridge(plan), _) => bridge(a, tk, body, q, plan),
        (Step::Follow, _) => follow::card(a, tk, body, q),
        (Step::Found(plan), _) => follow::link(a, tk, body, q, plan),
        (Step::Own, _) => own(tk, body.child(booked(a, tk, q))),
        (Step::Income(plan), _) if plan.artifact.is_some() && a.txs.answers.saving.is_none() => {
            income(tk, body.child(booked(a, tk, q)), plan)
        }
        _ => ask(a, tk, body.child(booked(a, tk, q)), q, incoming),
    };
    let ready = match &q.step {
        Step::Match(p) | Step::Income(p) | Step::Bridge(p) | Step::Found(p) => p.artifact.is_some(),
        _ => false,
    };
    body = body.children(ready.then(|| q.moved.note(tk)).flatten());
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
        // Beside the payment, so the wallets above and below stay in view.
        Placement::Right,
        tk.r(0.5),
    ));
}

/// How the payment stands in the books without an answer.
fn booked(a: &App, tk: &Tk, q: &Question) -> El {
    let r = &q.row;
    let coin = (
        q.wallet.clone(),
        super::board::amount(r, Some(&q.wallet))
            .trim_start_matches(['-', '−', '+'])
            .to_owned(),
    );
    let worth = (
        t("transactions:timeline.answer.worth"),
        r.amount_fiat
            .map(|v| crate::format::fiat(v, &r.fiat_currency))
            .unwrap_or_else(|| t("common:state.unpriced")),
    );
    if r.flow == Flow::Incoming {
        strip(a, tk, [worth, coin], [tk.sky.solid, tk.chart_btc])
    } else {
        strip(a, tk, [coin, worth], [tk.chart_btc, tk.sky.solid])
    }
}

pub(super) fn note(tk: &Tk, content: String) -> El {
    text(content).font(tk.tsm(400.)).color(tk.muted_fg).wrap()
}

fn time(at: &str) -> Option<f64> {
    crate::format::parse_ts(at)
}

/// Why the payments look like one move, in the owner's terms.
fn reasons(m: &Match) -> Vec<String> {
    let arrived: f64 = m.received.iter().map(|p| p.amount_sat).sum();
    let parts = m.received.len();
    let mut found = vec![if (m.sent.amount_sat - arrived).abs() >= 1. {
        t("transactions:timeline.answer.nearAmount")
    } else if parts > 1 {
        crate::i18n::tc("transactions:timeline.answer.sumAmount", parts, &[])
    } else {
        t("transactions:timeline.answer.sameAmount")
    }];
    // The parts come in the order they arrived. The last one completes it.
    let last = m.received.last().and_then(|p| time(&p.at));
    if let (Some(x), Some(y)) = (time(&m.sent.at), last) {
        let minutes = ((x - y).abs() / 60.).round() as usize;
        found.push(if minutes < 60 {
            crate::i18n::tc("transactions:timeline.answer.minutes", minutes.max(1), &[])
        } else if minutes < 48 * 60 {
            let hours = (minutes as f64 / 60.).round() as usize;
            crate::i18n::tc("transactions:timeline.answer.hours", hours, &[])
        } else {
            let days = (minutes as f64 / 1440.).round() as usize;
            crate::i18n::tc("transactions:timeline.answer.days", days, &[])
        });
    }
    found.push(t("transactions:timeline.answer.only"));
    found
}

/// The change in tax over all years, or else in gain, as a phrase.
fn effect(plan: &Plan, artifact: &Value) -> Option<(String, bool)> {
    let years = artifact["delta"]["years"].as_array()?;
    let currency = plan
        .book
        .as_ref()
        .and_then(|b| b["fiat_currency"].as_str())
        .unwrap_or("EUR");
    let cents: Vec<f64> = years
        .iter()
        .filter_map(|y| y["estimated_tax_eur_cents"].as_f64())
        .collect();
    let (value, currency, what) = if cents.is_empty() || cents.len() != years.len() {
        let gain = years
            .iter()
            .filter_map(|y| y["realized_gain_loss"].as_str()?.parse::<f64>().ok())
            .sum::<f64>();
        (gain, currency, "Gain")
    } else {
        (cents.iter().sum::<f64>() / 100., "EUR", "Tax")
    };
    if value.abs() < 0.005 {
        return None;
    }
    let direction = if value < 0. { "less" } else { "more" };
    Some((
        tr(
            &format!("transactions:timeline.answer.{direction}{what}"),
            // An estimate. Cents would suggest a precision it does not have.
            &[("amount", &crate::format::fiat_whole(value.abs(), currency))],
        ),
        value < 0.,
    ))
}

/// How it counts now, and what the plan would change.
fn outcome(tk: &Tk, plan: &Plan) -> El {
    match &plan.artifact {
        Some(artifact) => {
            let mut line = col()
                .w_full()
                .gap(tk.r(0.125))
                .child(note(tk, t("transactions:timeline.answer.asSale")));
            line = line.child(match effect(plan, artifact) {
                Some((phrase, better)) => text(phrase)
                    .font(tk.tsm(600.))
                    .color(if better { tk.good.text } else { tk.fg })
                    .wrap(),
                None => text(t("transactions:timeline.answer.keeps"))
                    .font(tk.tsm(600.))
                    .color(tk.fg)
                    .wrap(),
            });
            if artifact["after"]["quarantines"] != artifact["before"]["quarantines"]
                && artifact["after"]["quarantines"]
                    .as_array()
                    .is_some_and(|v| !v.is_empty())
            {
                line = line.child(held(tk));
            }
            line
        }
        None if plan.ticket.is_some() => {
            note(tk, t("transactions:timeline.answer.checking")).role("status")
        }
        None => note(tk, t("transactions:timeline.answer.asSale")),
    }
}

fn matched(a: &App, tk: &Tk, body: El, q: &Question, plan: &Plan, m: &Match) -> El {
    let named = |side: &Side| {
        (
            side.wallet.clone(),
            super::board::units(side.amount_sat, &q.row.asset),
        )
    };
    let arrived = m.received.iter().map(named).collect();
    let saving = a.txs.answers.saving.is_some();
    let ready = plan.artifact.is_some() && !saving;
    let yes = ui::button::button_busy(
        tk,
        format!("history-answer-yes-{}", q.row.id),
        Variant::Default,
        Size::Sm,
        saving || (plan.ticket.is_some() && plan.artifact.is_none()),
        None,
        &t("transactions:timeline.answer.yes"),
        ready,
    );
    let no = button(
        tk,
        format!("history-answer-no-{}", q.row.id),
        Variant::Outline,
        Size::Sm,
        None,
        &t("transactions:timeline.answer.no"),
        !saving,
    );
    let details = button(
        tk,
        "history-answer-details",
        Variant::Link,
        Size::Sm,
        None,
        &t("transactions:timeline.answer.details"),
        !saving,
    );
    let mut last = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .child(if ready { yes.on_press(apply) } else { yes })
        .child(if saving { no } else { no.on_press(decline) });
    // The dialog behind it opens on one sent and one received payment.
    if m.received.len() == 1 {
        last = last.child(col().grow(1.)).child(if saving {
            details
        } else {
            details.on_press(look_closer)
        });
    }
    let mut body = body
        .child(arrivals(a, tk, named(&m.sent), arrived, [tk.chart_btc; 2]))
        .child(facts(tk, reasons(m)));
    if short(q) > 0. {
        body = body.child(note(
            tk,
            tr(
                "transactions:timeline.answer.bridgeFee",
                &[("amount", &super::board::units(short(q), &q.row.asset))],
            ),
        ));
    }
    body.child(ui::hairline(tk.border))
        .child(outcome(tk, plan))
        .child(last)
}

/// Date and wallet of the way out, and back if there is one.
fn way(a: &App, tk: &Tk, q: &Question) -> El {
    let out = (
        q.wallet.clone(),
        super::board::units(q.row.amount_sat, &q.row.asset),
    );
    let other = q.detour.as_ref().map_or_else(
        || {
            (
                t("transactions:timeline.answer.lane"),
                t("transactions:timeline.answer.gone"),
            )
        },
        |d| {
            let wallet = a
                .txs
                .timeline
                .rows(&a.txs)
                .iter()
                .find(|r| r.id == d.input)
                .map(|r| r.wallet.clone())
                .unwrap_or_else(|| t("transactions:timeline.answer.yours"));
            (
                wallet,
                super::board::units(q.row.amount_sat.abs() - d.cost, &q.row.asset),
            )
        },
    );
    strip(a, tk, [out, other], [tk.chart_btc, tk.warn.text])
}

fn facts(tk: &Tk, found: Vec<String>) -> El {
    let mut list = col().w_full().gap(tk.r(0.25));
    for fact in found {
        list = list.child(
            row()
                .gap(tk.r(0.5))
                .center_y()
                .child(ui::ic(&I::CHECK, tk.r(0.875), tk.good.text))
                .child(text(fact).font(tk.tsm(400.)).color(tk.fg).wrap().shrink()),
        );
    }
    list
}

fn missing(a: &App, tk: &Tk, body: El, q: &Question) -> El {
    let working = a.txs.answers.saving.as_ref().map(|s| s.kind);
    let enabled = working.is_none();
    let id = &q.row.id;
    let day =
        |at: &str| Slot::new(&at.replace('T', " "), super::Scale::Day).label(super::Scale::Day);
    let found = match &q.detour {
        Some(d) => vec![
            tr(
                "transactions:timeline.answer.cameBack",
                &[("date", &day(&d.back))],
            ),
            crate::i18n::tc("transactions:timeline.answer.proven", d.hops, &[]),
        ],
        None => vec![
            tr(
                "transactions:timeline.answer.paidOut",
                &[("wallet", &q.wallet)],
            ),
            t("transactions:timeline.answer.nowhere"),
        ],
    };
    let mut list = col()
        .key("history-answer-choices")
        .role("group")
        .w_full()
        .gap(tk.r(0.375));
    let mut choice = |key: &str, label: &str, hint: &str, run: fn(&mut App), busy: bool| {
        let el = option(
            tk,
            format!("history-answer-{key}-{id}"),
            label,
            t(hint),
            busy,
            enabled,
        );
        let el = if enabled { el.on_press(run) } else { el };
        list = std::mem::replace(&mut list, col()).child(el);
    };
    choice(
        "add",
        "transactions:timeline.answer.addWallet",
        "transactions:timeline.answer.addWalletHint",
        connect,
        false,
    );
    if q.detour.is_none() && follow::can(q) {
        choice(
            "follow",
            "transactions:timeline.follow.start",
            "transactions:timeline.follow.startHint",
            follow::open,
            false,
        );
    }
    if q.detour.is_some() {
        choice(
            "bridge",
            "transactions:timeline.answer.lost",
            "transactions:timeline.answer.lostHint",
            |a| calculate(a, Step::Bridge),
            false,
        );
    } else {
        choice(
            "search",
            "transactions:timeline.answer.here",
            "transactions:timeline.answer.hereHint",
            search,
            false,
        );
    }
    choice(
        "spend",
        "transactions:timeline.answer.wasPaid",
        "transactions:timeline.answer.stays",
        |a| choose(a, "spend"),
        working == Some("spend"),
    );
    body.child(way(a, tk, q))
        .child(facts(tk, found))
        .child(note(tk, t("transactions:timeline.answer.asSale")))
        .child(list)
        .child(foot(a, tk, q, working))
}

fn bridge(a: &App, tk: &Tk, body: El, q: &Question, plan: &Plan) -> El {
    let saving = a.txs.answers.saving.is_some();
    let ready = plan.artifact.is_some() && !saving;
    let mut body = body
        .child(way(a, tk, q))
        .child(note(tk, t("transactions:timeline.answer.bridgeText")));
    if let Some(d) = q.detour.as_ref().filter(|d| d.cost > 0.) {
        body = body.child(note(
            tk,
            tr(
                "transactions:timeline.answer.bridgeFee",
                &[("amount", &super::board::units(d.cost, &q.row.asset))],
            ),
        ));
    }
    let yes = ui::button::button_busy(
        tk,
        format!("history-answer-join-{}", q.row.id),
        Variant::Default,
        Size::Sm,
        !ready,
        None,
        &t("transactions:timeline.answer.join"),
        ready,
    );
    let undecided = button(
        tk,
        "history-answer-back",
        Variant::Link,
        Size::Sm,
        None,
        &t("transactions:timeline.answer.back"),
        !saving,
    );
    body.child(ui::hairline(tk.border))
        .child(outcome(tk, plan))
        .child(
            row()
                .center_y()
                .gap(tk.r(0.5))
                .child(if ready { yes.on_press(apply) } else { yes })
                .child(if saving {
                    undecided
                } else {
                    undecided.on_press(|a: &mut App| step(a, Step::Missing))
                }),
        )
}

fn connect(a: &mut App) {
    if !blocked(a) && !a.ov.add_open && !crate::wallets::add::submitting(a) {
        a.txs.answers.close();
        crate::wallets::add::open(a, Some("descriptor"));
    }
}

fn search(a: &mut App) {
    let id = a.txs.answers.open.as_ref().map(|q| q.row.id.clone());
    if !blocked(a) && id.is_some() {
        a.txs.answers.close();
        crate::custody::page::open_link(a, id);
    }
}

/// Every figure of the change, in the dialog that also handles odd cases.
fn look_closer(a: &mut App) {
    let Some(q) = &a.txs.answers.open else { return };
    let &[[out, input]] = legs(q).as_slice() else {
        return;
    };
    let start = crate::custody::link::LinkStart {
        send_id: Some(out.to_owned()),
        receipt_id: Some(input.to_owned()),
        ..Default::default()
    };
    a.txs.answers.close();
    crate::custody::link::open(a, start);
}

/// One answer with what it changes. The whole row is the button.
pub(super) fn option(
    tk: &Tk,
    key: String,
    label: &str,
    hint: String,
    busy: bool,
    enabled: bool,
) -> El {
    let name = t(label);
    let mut el = row()
        .key(key)
        .role("button")
        .label(format!("{name} · {hint}"))
        .focusable(enabled)
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .px(tk.r(0.75))
        .py(tk.r(0.5))
        .radius(tk.r(0.75))
        .fill(ui::button::soft_fill(tk))
        .hover(tk.fg.alpha(0.06))
        .focus_highlight(tk.fg.alpha(0.06))
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .child(text(name).font(tk.tsm(600.)).color(tk.fg))
                .child(text(hint).font(tk.txs(400.)).color(tk.muted_fg).wrap()),
        );
    if busy {
        el = el.child(crate::custody::kit::spinner(tk, tk.r(0.875), tk.muted_fg));
    } else if enabled {
        el = el.cursor(rune::Cursor::Pointer).child(ui::ic(
            &I::CHEVRON_RIGHT,
            tk.r(0.875),
            tk.muted_fg,
        ));
    }
    if enabled { el } else { el.opacity(0.6) }
}

fn foot(a: &App, tk: &Tk, q: &Question, working: Option<&str>) -> El {
    let (id, enabled) = (&q.row.id, working.is_none());
    let unknown = ui::button::button_busy(
        tk,
        format!("history-answer-unknown-{id}"),
        Variant::Link,
        Size::Sm,
        working == Some(UNKNOWN),
        None,
        &t("transactions:timeline.answer.unknown"),
        enabled,
    );
    let mut foot = row()
        .w_full()
        .center_y()
        .justify_between()
        .child(if enabled {
            unknown.on_press(|a: &mut App| choose(a, UNKNOWN))
        } else {
            unknown
        });
    if a.txs.answers.walk.is_some() && enabled {
        foot = foot.child(
            button(
                tk,
                format!("history-answer-skip-{id}"),
                Variant::Link,
                Size::Sm,
                None,
                &t("transactions:timeline.answer.skip"),
                true,
            )
            .on_press(|a: &mut App| {
                if a.txs.answers.walk == Some(Goal::Question) {
                    walk(a, Goal::Question);
                } else {
                    next_gap(a);
                }
            }),
        );
    }
    col().w_full().child(foot).child(
        text(t("transactions:timeline.answer.unknownHint"))
            .font(tk.txs(400.))
            .color(tk.muted_fg)
            .wrap(),
    )
}

/// Whether one of the book's wallets belongs to a BTCPay store.
fn store(a: &App) -> bool {
    crate::wallets::conn::cached_all(a).iter().any(|c| {
        [&c.sync_source, &c.sync_mode]
            .iter()
            .any(|source| source.as_deref() == Some("btcpay"))
    })
}

fn ask(a: &App, tk: &Tk, body: El, q: &Question, incoming: bool) -> El {
    let working = match (&a.txs.answers.saving, &q.step) {
        (Some(s), _) => Some(s.kind),
        (None, Step::Income(_)) => Some("income"),
        _ => None,
    };
    let enabled = working.is_none();
    let income = match (q.row.amount_fiat, q.slot) {
        (Some(v), Slot::Dated(_)) => tr(
            "transactions:timeline.answer.incomeHint",
            &[
                ("amount", &crate::format::fiat(v, &q.row.fiat_currency)),
                ("year", &q.row.date.chars().take(4).collect::<String>()),
            ],
        ),
        _ => t("transactions:timeline.answer.incomePlain"),
    };
    let stays = || t("transactions:timeline.answer.stays");
    let mut answers = if incoming {
        vec![
            ("buy", "transactions:timeline.answer.buy", stays()),
            ("income", "transactions:timeline.answer.income", income),
        ]
    } else {
        vec![
            ("spend", "transactions:timeline.answer.spend", stays()),
            ("sell", "transactions:timeline.answer.sell", stays()),
        ]
    };
    // Only a book with a store has customers to ask about. A refund is rare:
    // the transaction's Tax tab records it.
    if incoming && store(a) {
        answers.push((
            crate::txdetail::refund::CUSTOMER_PAYMENT,
            "transactions:timeline.answer.customer",
            t("transactions:timeline.answer.customerHint"),
        ));
    }
    // A second press on a card that just moved on must not answer the next one.
    let id = &q.row.id;
    let mut list = col()
        .key("history-answer-choices")
        .role("group")
        .w_full()
        .gap(tk.r(0.375));
    for (kind, label, hint) in answers {
        let key = format!("history-answer-{kind}-{id}");
        let el = option(tk, key, label, hint, working == Some(kind), enabled);
        list = list.child(if enabled {
            el.on_press(move |a: &mut App| choose(a, kind))
        } else {
            el
        });
    }
    let el = option(
        tk,
        format!("history-answer-own-{id}"),
        if incoming {
            "transactions:timeline.answer.ownFrom"
        } else {
            "transactions:timeline.answer.ownTo"
        },
        t("transactions:timeline.answer.ownKeeps"),
        false,
        enabled,
    );
    list = list.child(if enabled {
        el.on_press(|a: &mut App| step(a, Step::Own))
    } else {
        el
    });
    if follow::can(q) {
        let el = option(
            tk,
            format!("history-answer-follow-{id}"),
            "transactions:timeline.follow.start",
            t("transactions:timeline.follow.startHint"),
            false,
            enabled,
        );
        list = list.child(if enabled {
            el.on_press(follow::open)
        } else {
            el
        });
    }
    body.child(note(
        tk,
        t(if incoming {
            "transactions:timeline.answer.asBuy"
        } else {
            "transactions:timeline.answer.asSale"
        }),
    ))
    .child(list)
    .child(foot(a, tk, q, working))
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
        Variant::Link,
        Size::Sm,
        None,
        &t("transactions:timeline.answer.back"),
        true,
    )
    .on_press(|a: &mut App| step(a, Step::Ask))
}

fn own(tk: &Tk, body: El) -> El {
    let list = col().role("group").w_full().gap(tk.r(0.375));
    body.child(note(tk, t("transactions:timeline.answer.noMatch")))
        .child(
            list.child(
                option(
                    tk,
                    "history-answer-link".into(),
                    "transactions:timeline.answer.ownLink",
                    t("transactions:timeline.answer.ownLinkHint"),
                    false,
                    true,
                )
                .on_press(search),
            )
            .child(
                option(
                    tk,
                    "history-answer-connect".into(),
                    "transactions:timeline.answer.ownConnect",
                    t("transactions:timeline.answer.ownConnectHint"),
                    false,
                    true,
                )
                .on_press(connect),
            ),
        )
        .child(row().child(back(tk)))
}

fn held(tk: &Tk) -> El {
    text(t("transactions:timeline.answer.held"))
        .font(tk.txs(400.))
        .color(tk.warn.text)
        .wrap()
}

fn income(tk: &Tk, body: El, plan: &Plan) -> El {
    let (Some(book), Some(artifact)) = (&plan.book, &plan.artifact) else {
        return body;
    };
    let cur = book["fiat_currency"].as_str().unwrap_or("EUR");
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
                    .child(note(tk, tr(label, &[("year", &year)])))
                    .child(
                        text(crate::format::signed_fiat(value, cur))
                            .font(tk.tsm(600.))
                            .color(tk.fg),
                    ),
            );
        }
    }
    let mut body = body
        .child(note(tk, t("transactions:timeline.answer.effect")))
        .child(lines);
    if artifact["before"]["quarantines"] != artifact["after"]["quarantines"] {
        body = body.child(held(tk));
    }
    body.child(
        row()
            .center_y()
            .gap(tk.r(0.5))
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

// SYNTHETIC. The local timeline scene with one likely own transfer and one
// payment without a match, asking about the transfer.
pub(in crate::transactions) fn scene(a: &mut App) {
    super::scene(a, false);
    let fiat = super::super::fiat_mode(a);
    let mut sent = None;
    let side = |id: &str, wallet: &str, at: &str| Side {
        id: id.into(),
        wallet: wallet.into(),
        at: at.into(),
        amount_sat: 500_000.,
        fee_sat: 0.,
    };
    for r in &mut a.txs.rows {
        if ["old-2024-1", "sale"].contains(&r.id.as_str()) {
            r.question = true;
            r.counterparty.clear();
        }
        if r.id == "sale" {
            r.matched = Some(Match {
                sent: side(&r.id, &r.wallet, &r.timeline_at),
                received: vec![side("moved", "Vault", "2025-06-07 17:40")],
                missing_sat: 0.,
                late: false,
            });
            sent = Some(r.clone());
        }
    }
    if let Some(mut r) = sent {
        r.id = "moved".into();
        r.wallet = "Vault".into();
        r.amount_sat = 500_000.;
        r.flow = Flow::Incoming;
        r.timeline_at = "2025-06-07 17:40:00".into();
        a.txs.rows.push(r);
    }
    a.txs.invalidate_wallet_labels();
    a.txs.refilter(fiat);
    next_gap(a);
    // The book behind the scene does not have these payments.
    if let Some(q) = &mut a.txs.answers.open {
        q.step = Step::Match(Plan {
            ticket: None,
            book: Some(json!({"fiat_currency":"EUR"})),
            artifact: Some(json!({"delta":{"years":[
                {"year":2025, "realized_gain_loss":"-410.00", "estimated_tax_eur_cents":-11275}]}})),
        });
    }
}

pub(in crate::transactions) mod follow;
#[cfg(test)]
mod tests;
