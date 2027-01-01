//! The work timeline (runnativ.ai's chat): a reply's reasoning rounds, the text it writes
//! before going on working and its routine tool calls as vertical lists of steps while it works,
//! folding into one "Worked for 12s ›" line once the answer starts. Calls that need the user
//! (`message::needs_attention`: live consent, errors, policy blocks, applied changes) are never
//! folded away: each is a card where it happened, between the steps before and after it.
//!
//! Everything is drawn in the order it arrived (`Msg::flow`), so what the reply is doing now is
//! the last thing in its work. The reply works (`Work::live`) while it streams and the last
//! thing that arrived is not answer text: text followed by a tool call becomes a step of quiet
//! prose, later rounds' reasoning is live again, and a wait step shows whenever every step is
//! finished and the model is still at it. A reply that narrates between calls would fold and
//! reopen with every sentence: once its timeline has reopened it stays open, under its summary
//! line, until the reply ends.
//!
//! A step is a 20 pt icon column (the dot loader while it is live, a tick once done) joined to
//! the next by a 1 pt rule, a label (present tense in the foreground while live, past tense and
//! muted once done) and its duration in tabular figures. The live thinking step peeks at its
//! reasoning: four lines at most, newest at the bottom, older lines fading out at the top. A
//! finished step opens on a click to show its reasoning or tool details.
//!
//! Timings are what this window watched (`Timing`): a step's start and end on the app clock when
//! the poll first saw it running and finished, and the reply's work from its first step to its
//! answer. A step seen only finished (a saved chat, a turn that streamed before this window saw
//! it) shows no duration rather than an invented one, and the summary then counts steps.
//!
//! Motion is a pure function of `app.clock` and those recorded moments: a step slides in over
//! `STEP_IN` from when its slot first showed, and the fold eases over `FOLD` from when it last
//! changed. `moving` tells `motion::poll` while a frame is due; Reduce Motion draws the end state.

use std::collections::HashMap;

use rune::{El, TextStyle, Tx, col, el, row, text};

use super::message::{Item, denied_by_user, interruption, needs_attention, work_log};
use super::{approval, is_open, md, tool};
use crate::app::App;
use crate::assistant::model::{Consent, Msg, MsgStatus, Role, ToolCall, ToolStatus};
use crate::assistant::motion::{self, Kind, kind_of_call, loader};
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::ic;

/// A new step's slide-in (`nad-step-in`): opacity 0 → 1 and 4 pt down into place.
pub const STEP_IN: f64 = 0.24;
/// The fold opening or closing (`grid-template-rows` 0fr ↔ 1fr).
pub const FOLD: f64 = 0.28;
/// An answered consent card leaving (`tcard.is-gone`): opacity 1 → 0 and 4 pt up.
pub const CARD_OUT: f64 = 0.18;

/// A consent the user answered here: what it asked, the answer and when.
#[derive(Clone, Debug)]
pub struct Decided {
    pub decision: String,
    pub consent: Consent,
    pub allowed: bool,
    pub at: f64,
}
/// `--ease-out`.
const EASE_OUT: rune::CubicBezier = rune::CubicBezier::new(0.23, 1.0, 0.32, 1.0);
/// The reasoning a live thinking step peeks at, in lines.
const PEEK_LINES: f32 = 4.0;

fn ease(p: f64) -> f32 {
    EASE_OUT.eval_with_slope(p.clamp(0.0, 1.0) as f32).0
}

/// What this window watched of each reply it saw working (in `thread::State`).
#[derive(Default)]
pub struct Timing {
    replies: HashMap<String, Watched>,
    /// Reuse the timeline's classification so waiting for more text costs no frames.
    loader: bool,
}

/// One reply as watched.
#[derive(Clone, Debug)]
struct Watched {
    /// Each step's (start, end), by its timing key.
    spans: HashMap<String, (f64, Option<f64>)>,
    /// When each step slot first showed, by position (its slide-in).
    shown: Vec<f64>,
    /// The work: from its first step to the answer (or the end without one). The end reopens
    /// when the reply goes back to work after text, so it covers the whole turn.
    start: Option<f64>,
    end: Option<f64>,
    /// The reply went back to work after its timeline had folded: it stays open while the
    /// reply streams.
    reopened: bool,
    /// Whether the timeline is open, and since when.
    open: bool,
    since: f64,
}

impl Watched {
    fn new(open: bool) -> Watched {
        Watched {
            spans: HashMap::new(),
            shown: vec![],
            start: None,
            end: None,
            reopened: false,
            open,
            since: f64::NEG_INFINITY,
        }
    }
}

/// One step of the timeline.
#[derive(Clone, Copy)]
pub(crate) enum Step<'a> {
    /// A reasoning round.
    Think { id: &'a str, content: &'a str },
    /// Text the reply wrote before it went on working (where it starts in `Msg::content`).
    Text { at: usize, content: &'a str },
    /// A routine tool call.
    Call(&'a ToolCall),
    /// Waiting on the model between steps, before any reasoning text arrives.
    Wait,
}

impl Step<'_> {
    /// The step's element key.
    fn key(&self, msg: &str) -> String {
        match self {
            Step::Think { id, .. } => format!("asst-step-think-{msg}-{id}"),
            Step::Text { at, .. } => format!("asst-step-text-{msg}-{at}"),
            Step::Call(c) => format!("asst-step-call-{msg}-{}", c.call_id),
            Step::Wait => format!("asst-step-wait-{msg}"),
        }
    }

    /// The key its timing is kept under; a wait's is its slot, so the reasoning that replaces
    /// it keeps counting from when the wait began.
    fn timing_key(&self, slot: usize) -> String {
        match self {
            Step::Think { id, .. } => format!("think:{id}"),
            Step::Text { at, .. } => format!("text:{at}"),
            Step::Call(c) => format!("call:{}", c.call_id),
            Step::Wait => format!("wait:{slot}"),
        }
    }

    fn kind(&self) -> Kind {
        match self {
            Step::Call(c) => kind_of_call(&c.name),
            _ => Kind::Thinking,
        }
    }
}

/// One thing in a reply's work, in the order it arrived.
#[derive(Clone, Copy)]
pub(crate) enum Entry<'a> {
    /// A timeline step (its index in `Work::steps`).
    Step(usize),
    /// A call that needs the user, as its card.
    Card(&'a ToolCall),
}

/// A reply's work: its timeline steps (and which are finished), the cards, and both in the
/// order they arrived; then the answer under it.
pub(crate) struct Work<'a> {
    pub steps: Vec<Step<'a>>,
    pub finished: Vec<bool>,
    pub cards: Vec<&'a ToolCall>,
    /// Steps and cards in order. Consecutive steps draw as one list; a card breaks it.
    pub order: Vec<Entry<'a>>,
    /// The reply works: it streams and the last thing that arrived is not answer text. The
    /// timeline is open and steps may be live.
    pub live: bool,
    /// With no subsequent answer, the fold itself must explain why work stopped.
    stopped_on: Option<&'a ToolCall>,
    /// The answer drawn under the work (`message::Log::answer`).
    pub answer: Option<&'a str>,
}

fn streaming(m: &Msg) -> bool {
    matches!(m.status, MsgStatus::Streaming | MsgStatus::Pending)
}

fn awaiting(m: &Msg) -> bool {
    m.tool_calls
        .iter()
        .any(|c| c.status == ToolStatus::AwaitingConsent)
}

/// The work of `m`, in the order it arrived.
pub(crate) fn work(m: &Msg) -> Work<'_> {
    let streams = streaming(m);
    let log = work_log(m);
    let live = streams && !log.trailing;
    let awaiting = awaiting(m);
    let n = log.items.len();
    let mut w = Work {
        steps: vec![],
        finished: vec![],
        cards: vec![],
        order: vec![],
        live,
        stopped_on: match log.items.last() {
            Some(Item::Call(c)) if !streams && !log.trailing && interruption(c).is_some() => {
                Some(c)
            }
            _ => None,
        },
        answer: log.answer,
    };
    for (i, item) in log.items.into_iter().enumerate() {
        let (step, finished) = match item {
            // Reasoning ends where the next step (or the answer, or a question) begins.
            Item::Thinking(id, content) => {
                (Step::Think { id, content }, !live || awaiting || i + 1 < n)
            }
            // Text is a step only once something followed it.
            Item::Text(at, content) => (Step::Text { at, content }, true),
            Item::Call(c) if needs_attention(c) => {
                w.cards.push(c);
                w.order.push(Entry::Card(c));
                continue;
            }
            Item::Call(c) => (Step::Call(c), !streams || !tool::is_active(c)),
        };
        w.order.push(Entry::Step(w.steps.len()));
        w.steps.push(step);
        w.finished.push(finished);
    }
    // Working with nothing live at the bottom: every step finished, or a card came last.
    let idle = w.finished.iter().all(|f| *f) || matches!(w.order.last(), Some(Entry::Card(_)));
    if live && !awaiting && !w.steps.is_empty() && idle {
        w.order.push(Entry::Step(w.steps.len()));
        w.steps.push(Step::Wait);
        w.finished.push(false);
    }
    w
}

/// What shows that a streaming reply is still at it. There is always one: a reply that streams
/// is waiting on the user, writing its answer, or working, and working shows as a live step at
/// the bottom of its work or, with no step to show it on, the loader under the reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sign {
    /// A consent card waits on the user.
    Consent,
    /// Answer text is arriving.
    Answer,
    /// The last thing in the work is a live step.
    Step,
    /// The loader under the reply (`message::assistant`).
    Loader,
}

/// `None` once the reply has ended.
pub(crate) fn sign(m: &Msg, w: &Work) -> Option<Sign> {
    if !streaming(m) {
        return None;
    }
    Some(if awaiting(m) {
        Sign::Consent
    } else if !w.live {
        Sign::Answer
    } else if matches!(w.order.last(), Some(Entry::Step(i)) if !w.finished[*i]) {
        Sign::Step
    } else {
        Sign::Loader
    })
}

fn fold_key(msg: &str) -> String {
    format!("asst-work-{msg}")
}

/// The timeline of `msg` should be open: while it works, while it is `held` open (it went back
/// to work after folding and still streams), or as the user left it.
fn target_open(toggles: &HashMap<String, bool>, w: &Work, msg: &str, held: bool) -> bool {
    w.live || held || toggles.get(&fold_key(msg)).copied().unwrap_or(false)
}

/// Every frame: notes when steps show, start and end, when a reply's work starts and ends and
/// when its timeline opens or closes. While a step is live and the window shows, it wakes once a
/// second so the count moves under Reduce Motion too (the motion poll draws it otherwise).
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let now = app.clock;
    let a = &mut app.assistant;
    let (messages, th) = (&a.messages, &mut a.thread);
    let timing = &mut th.timing;
    timing.loader = false;
    if messages.is_empty() {
        let had = !timing.replies.is_empty();
        timing.replies.clear();
        return had;
    }
    timing
        .replies
        .retain(|id, _| messages.iter().any(|m| &m.id == id));
    let mut changed = false;
    let mut ticking = false;
    for m in messages.iter().filter(|m| m.role == Role::Assistant) {
        timing.loader |= m.tool_calls.iter().any(tool::is_active);
        let streams = streaming(m);
        if !streams && !timing.replies.contains_key(&m.id) {
            continue;
        }
        let w = work(m);
        timing.loader |= matches!(sign(m, &w), Some(Sign::Loader | Sign::Step));
        let r = timing
            .replies
            .entry(m.id.clone())
            .or_insert_with(|| Watched::new(target_open(&th.toggles, &w, &m.id, false)));
        if streams {
            while r.shown.len() < w.steps.len() {
                r.shown.push(now);
                r.start.get_or_insert(now);
                changed = true;
            }
            // Back to work after its answer seemed to start: the work goes on, and the
            // timeline stays open from here.
            if w.live && r.end.is_some() {
                r.end = None;
                r.reopened = true;
                changed = true;
            }
        } else if r.reopened {
            r.reopened = false;
            changed = true;
        }
        for (slot, (s, done)) in w.steps.iter().zip(&w.finished).enumerate() {
            let key = s.timing_key(slot);
            match r.spans.get_mut(&key) {
                Some((_, end @ None)) if *done => {
                    *end = Some(now);
                    changed = true;
                }
                None if !*done && streams => {
                    let wait = format!("wait:{slot}");
                    let from = match s {
                        Step::Think { .. } => r.spans.remove(&wait).map(|(s, _)| s),
                        _ => None,
                    };
                    r.spans.insert(key, (from.unwrap_or(now), None));
                    changed = true;
                }
                _ => {}
            }
            ticking |= !*done;
        }
        // A wait that ended without reasoning taking its place: a later wait in that slot
        // counts from its own start.
        let waits = w.steps.len().checked_sub(1).filter(|_| w.live);
        let wait = waits
            .filter(|i| matches!(w.steps[*i], Step::Wait))
            .map(|i| format!("wait:{i}"));
        r.spans
            .retain(|k, _| !k.starts_with("wait:") || Some(k) == wait.as_ref());
        if !w.live && r.start.is_some() && r.end.is_none() {
            r.end = Some(now);
            changed = true;
        }
        let target = target_open(&th.toggles, &w, &m.id, r.reopened);
        if r.open != target {
            r.open = target;
            r.since = now;
            changed = true;
        }
    }
    if ticking && !crate::shell::wordmark::window_hidden() {
        tx.wake_after(std::time::Duration::from_secs_f64(
            (1.0 - now.fract()).max(0.05),
        ));
    }
    changed
}

/// A loader, a sliding step, a folding timeline or a departing decision needs another frame.
pub fn moving(app: &App, now: f64) -> bool {
    let leaving = |d: &Decided| (0.0..CARD_OUT).contains(&(now - d.at));
    app.assistant.thread.timing.loader
        || app
            .assistant
            .thread
            .decided
            .values()
            .any(|calls| calls.values().any(leaving))
        || app.assistant.thread.timing.replies.values().any(|r| {
            (0.0..FOLD).contains(&(now - r.since))
                || r.shown.iter().any(|s| (0.0..STEP_IN).contains(&(now - s)))
        })
}

/// Opens or closes a reply's timeline (its summary's press). One held open while the reply
/// streams closes, and is no longer held.
pub(crate) fn fold(app: &mut App, msg: &str) {
    let held = app
        .assistant
        .thread
        .timing
        .replies
        .get_mut(msg)
        .is_some_and(|r| std::mem::take(&mut r.reopened));
    if held {
        let key = fold_key(msg);
        app.assistant.thread.toggles.insert(key, false);
    } else {
        super::toggle(app, &fold_key(msg), false);
    }
    let open = is_open(app, &fold_key(msg), false);
    let now = app.clock;
    let r = app
        .assistant
        .thread
        .timing
        .replies
        .entry(msg.to_owned())
        .or_insert_with(|| Watched::new(!open));
    r.open = open;
    r.since = now;
}

/// SYNTHETIC scenes: what a watched reply's clock would have read. `steps` are (timing key,
/// start, end) in seconds before now; `span` the reply's work (start, end), likewise.
pub(crate) fn seed(
    app: &mut App,
    msg: &str,
    steps: &[(&str, f64, Option<f64>)],
    span: (f64, Option<f64>),
) {
    let now = app.clock;
    let a = &mut app.assistant;
    let (open, n) = a
        .messages
        .iter()
        .find(|m| m.id == msg)
        .map_or((false, 0), |m| {
            let w = work(m);
            (
                target_open(&a.thread.toggles, &w, msg, false),
                w.steps.len(),
            )
        });
    let r = a
        .thread
        .timing
        .replies
        .entry(msg.to_owned())
        .or_insert_with(|| Watched::new(open));
    r.open = open;
    for (k, s, e) in steps {
        r.spans
            .insert((*k).to_owned(), (now - s, e.map(|e| now - e)));
    }
    r.start = Some(now - span.0);
    r.end = span.1.map(|e| now - e);
    // Already on screen: no slide-in, no fold easing.
    r.shown = vec![f64::NEG_INFINITY; n];
}

/// `3.2s` under ten seconds, `12s` above, `1m 05s` past a minute (`3,2 s` in German).
pub fn duration(secs: f64) -> String {
    let s = secs.max(0.0);
    if s >= 60.0 {
        let m = (s / 60.0).floor();
        return tr(
            "assistant:work.minutes",
            &[
                ("minutes", &format!("{m}")),
                ("seconds", &format!("{:02}", (s - m * 60.0).floor() as u64)),
            ],
        );
    }
    let v = if s < 10.0 {
        let v = format!("{:.1}", (s * 10.0).floor() / 10.0);
        if matches!(
            crate::i18n::lang(),
            crate::i18n::Lang::De | crate::i18n::Lang::DeDe
        ) {
            v.replace('.', ",")
        } else {
            v
        }
    } else {
        format!("{}", s.floor())
    };
    tr("assistant:work.seconds", &[("value", &v)])
}

fn cap_first(s: String) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) if f.is_lowercase() => f.to_uppercase().chain(c).collect(),
        _ => s,
    }
}

fn is_refresh(name: &str) -> bool {
    matches!(
        name,
        "ui.freshness.run" | "ui.maintenance.run" | "ui.wallets.sync"
    )
}

/// What a call step says: "Reading transactions" while it runs, "Read transactions" after.
pub(crate) fn call_label(c: &ToolCall, live: bool) -> String {
    if is_refresh(&c.name) {
        return status_label(c);
    }
    if c.name == "ui.workspace.health" {
        return t(if live {
            "assistant:bookScope.checking"
        } else {
            "assistant:bookScope.checked"
        });
    }
    if crate::assistant::stream::book_set_read(&c.name) && !live && c.status == ToolStatus::Done {
        return t("assistant:bookScope.included");
    }
    if c.name == super::visual::TOOL {
        return t(if live {
            "assistant:work.drawing"
        } else {
            "assistant:work.drew"
        });
    }
    if c.name == "execute_javascript" {
        return status_label(c);
    }
    if c.name == "load_tools" {
        return t(if live {
            "assistant:work.loadingTools"
        } else {
            "assistant:work.loadedTools"
        });
    }
    let area = crate::assistant::model::tool_area(&c.name);
    cap_first(match area {
        Some(k) => {
            let changes = c.kind_class == "mutating";
            tr(
                match (changes, live) {
                    (false, true) => "assistant:work.reading",
                    (false, false) => "assistant:work.read",
                    (true, true) => "assistant:work.updating",
                    (true, false) => "assistant:work.updated",
                },
                &[("area", &k)],
            )
        }
        None => tr(
            if live {
                "assistant:work.using"
            } else {
                "assistant:work.used"
            },
            &[("tool", &c.name)],
        ),
    })
}

/// Name the request without claiming that the action ran. A saved chat
/// can have the call and outcome without the original consent prompt.
fn outcome_label(c: &ToolCall, outcome: &str, consent: Option<&Consent>) -> String {
    let outcome = t(outcome);
    let subject = match (c.name.as_str(), consent) {
        (name, _) if is_refresh(name) => t("assistant:work.refresh"),
        (_, Some(request)) => request.display_summary(),
        ("ui.reports.export" | "ui.source_funds.export", _) => t("assistant:work.export"),
        ("ai.save_analysis", _) => t("assistant:work.save"),
        ("execute_javascript", _) => t("assistant:work.calculation"),
        ("ai.share_result", _) => t("assistant:work.share"),
        _ => match crate::assistant::model::tool_area(&c.name) {
            Some(area) => cap_first(area),
            None => return outcome,
        },
    };
    tr(
        "assistant:work.outcome",
        &[
            ("subject", subject.trim_end_matches('?')),
            ("outcome", &outcome),
        ],
    )
}

fn interruption_label(c: &ToolCall) -> Option<String> {
    Some(outcome_label(c, interruption(c)?, None))
}

/// Calls outside the fold keep a visible status, even without a consent request.
pub(super) fn status_label(c: &ToolCall) -> String {
    let status = match c.status {
        ToolStatus::Pending => "assistant:work.pending",
        ToolStatus::AwaitingConsent => "assistant:consent.waiting",
        ToolStatus::Running => "assistant:work.running",
        ToolStatus::Done => "assistant:work.done",
        ToolStatus::Denied if denied_by_user(c) => "assistant:work.denied",
        ToolStatus::Denied => interruption(c).unwrap_or("assistant:work.notApproved"),
        ToolStatus::Error => "assistant:work.failed",
    };
    outcome_label(c, status, None)
}

/// A consent decision, naming what was asked when this window saw the request.
fn decision_label(app: &App, m: &Msg, c: &ToolCall) -> Option<String> {
    // Not answered yet, or never (a reopened chat whose approval was still open): no decision.
    if matches!(c.status, ToolStatus::AwaitingConsent | ToolStatus::Pending) {
        return None;
    }
    if let Some(label) = interruption_label(c) {
        return Some(label);
    }
    if crate::assistant::stream::book_set_read(&c.name) {
        return denied_by_user(c).then(|| t("assistant:bookScope.stayed"));
    }
    let decided = app
        .assistant
        .thread
        .decided
        .get(&m.id)
        .and_then(|calls| calls.get(&c.call_id));
    let allowed = if denied_by_user(c) {
        false
    } else if c.status == ToolStatus::Done && c.needs_consent
        || matches!(c.status, ToolStatus::Done | ToolStatus::Running)
            && decided.is_some_and(|d| d.allowed)
    {
        true
    } else {
        return None;
    };
    Some(outcome_label(
        c,
        if allowed {
            "assistant:work.allowed"
        } else {
            "assistant:work.denied"
        },
        decided
            .filter(|_| !app.prefs.hide_sensitive())
            .map(|d| &d.consent),
    ))
}

fn step_label(app: &App, m: &Msg, s: &Step, live: bool) -> String {
    match s {
        Step::Call(c) => decision_label(app, m, c).unwrap_or_else(|| call_label(c, live)),
        Step::Text { .. } => t("assistant:work.note"),
        _ if live => t("assistant:work.thinking"),
        _ => t("assistant:work.thought"),
    }
}

/// A step label's type: between the answer's `text-sm` and the reasoning's `text-xs`.
pub(super) fn label_font(tk: &Tk) -> TextStyle {
    TextStyle::new(tk.r(0.8125), 400.0).lh(tk.r(1.25))
}

/// The work area of `m`, in the order it arrived: runs of steps as lists (open while it works,
/// else folded under the summary) and, between them, the cards of the calls that need the user.
/// `None` when there is neither.
pub fn view(app: &App, tk: &Tk, m: &Msg, w: &Work, layer: &mut Vec<El>) -> Option<El> {
    if w.order.is_empty() {
        return None;
    }
    // Every move here is a function of the clock: nothing springs on top of it.
    let mut c = col().w_full().min_w(0.0).instant_changes();
    let fold = Fold::of(app, m, w);
    if !w.steps.is_empty() && !w.live {
        c = c.child(summary(tk, m, w, &fold));
    } else if w.live {
        let finished = m
            .tool_calls
            .iter()
            .filter(|call| call.name != "ai.share_result" && call.status == ToolStatus::Done)
            .count();
        if finished >= 2 {
            c = c.child(
                text(tr(
                    "assistant:work.progress",
                    &[("steps", &finished.to_string())],
                ))
                .font(label_font(tk))
                .color(tk.muted_fg)
                .mb(tk.r(0.5)),
            );
        }
    }
    let mut at = 0;
    let mut group = 0;
    while let Some(entry) = w.order.get(at) {
        at += 1;
        match *entry {
            Entry::Card(call) => c = c.child(card(app, tk, m, call, layer)),
            Entry::Step(first) => {
                let mut end = first + 1;
                while matches!(w.order.get(at), Some(Entry::Step(_))) {
                    at += 1;
                    end += 1;
                }
                if fold.amount > 0.0 {
                    c = c.child(steps(app, tk, m, w, first..end, group, &fold));
                }
                group += 1;
            }
        }
    }
    Some(c)
}

/// A call that needs the user, as its card: the approval waiting on it, or the call's own card.
fn card(app: &App, tk: &Tk, m: &Msg, call: &ToolCall, layer: &mut Vec<El>) -> El {
    let current = app
        .assistant
        .turn
        .as_ref()
        .map_or(app.assistant.synthetic, |t| t.assistant_id == m.id);
    let pending = (current && call.status == ToolStatus::AwaitingConsent)
        .then(|| {
            app.assistant
                .pending_consents
                .iter()
                .find(|r| r.call_id == call.call_id)
        })
        .flatten();
    if let Some(d) = (pending.is_none()
        && !matches!(call.status, ToolStatus::Denied | ToolStatus::Error))
    .then(|| {
        app.assistant
            .thread
            .decided
            .get(&m.id)
            .and_then(|calls| calls.get(&call.call_id))
    })
    .flatten()
    {
        return leaving(app, tk, d);
    }
    if pending.is_none()
        && crate::assistant::stream::book_set_read(&call.name)
        && call.status == ToolStatus::AwaitingConsent
    {
        return col();
    }
    match pending {
        Some(r) => approval::pending_row(app, tk, r, layer),
        None => col()
            .w_full()
            .min_w(0.0)
            .mb(tk.r(0.5))
            .child(tool::card(app, tk, &m.id, call)),
    }
}

/// An answered consent card on its way out (nothing once gone, or at once under Reduce
/// Motion): its decision is the timeline's note now.
fn leaving(app: &App, tk: &Tk, d: &Decided) -> El {
    let p = (app.clock - d.at) / CARD_OUT;
    if motion::reduced(app) || !(0.0..1.0).contains(&p) {
        return el();
    }
    let e = ease(p);
    let mut scratch = vec![];
    approval::pending_row(app, tk, &d.consent, &mut scratch)
        .inert()
        .a11y_hidden()
        .opacity(1.0 - e)
        .offset(0.0, -4.0 * e)
        .offset_motion(rune::Anim::INSTANT)
}

/// How far a reply's timeline is open, on the clock.
struct Fold<'a> {
    watched: Option<&'a Watched>,
    /// Open, or on its way there.
    open: bool,
    /// 0 folded … 1 open: the share of each list's height that shows.
    amount: f32,
    /// Reduce Motion: no slide-in, no easing.
    still: bool,
}

impl<'a> Fold<'a> {
    fn of(app: &'a App, m: &Msg, w: &Work) -> Fold<'a> {
        let now = app.clock;
        let still = motion::reduced(app);
        let watched = app.assistant.thread.timing.replies.get(&m.id);
        let held = watched.is_some_and(|r| r.reopened) && streaming(m);
        let open = target_open(&app.assistant.thread.toggles, w, &m.id, held);
        // A change the poll has not seen yet starts now.
        let since = match watched {
            Some(r) if r.open == open => r.since,
            Some(_) => now,
            None => f64::NEG_INFINITY,
        };
        let p = if still {
            1.0
        } else {
            ease((now - since) / FOLD)
        };
        Fold {
            watched,
            open,
            amount: if open { p } else { 1.0 - p },
            still,
        }
    }
}

/// "Worked for 12s ›": the folded timeline's button, its chevron turning as it opens. It sums
/// up the whole reply's work, every list of steps.
fn summary(tk: &Tk, m: &Msg, w: &Work, fold: &Fold) -> El {
    let stopped = w
        .stopped_on
        .filter(|_| !fold.open)
        .and_then(interruption_label);
    let label =
        stopped.unwrap_or_else(
            || match fold.watched.and_then(|r| Some(r.end? - r.start?)) {
                Some(d) => tr("assistant:work.workedFor", &[("duration", &duration(d))]),
                None => tc("assistant:work.worked", w.steps.len(), &[]),
            },
        );
    let id = m.id.clone();
    row()
        .key(format!("{}-summary", fold_key(&m.id)))
        .self_start()
        .min_w(0.0)
        .gap(tk.r(0.25))
        .center_y()
        .radius(tk.r(0.375))
        .py(2.0)
        .mb(tk.r(0.75))
        .role("button")
        .label(label.clone())
        .expanded(fold.open)
        .focusable(true)
        .hover_group()
        .on_press(move |a: &mut App| self::fold(a, &id))
        .child(
            text(label)
                .font(label_font(tk))
                .color(tk.muted_fg)
                .wrap()
                .shrink()
                .group_color(tk.fg),
        )
        .child(
            ic(&I::CHEVRON_RIGHT, tk.r(1.0), tk.muted_fg)
                .a11y_hidden()
                .rotate(crate::gpu::turn(fold.amount * std::f32::consts::FRAC_PI_2))
                .rotate_motion(rune::Anim::INSTANT),
        )
}

/// One run of steps (`range` of `Work::steps`, the `group`th list of the reply), a rule joining
/// each icon to the next; its height eases with the fold.
fn steps(
    app: &App,
    tk: &Tk,
    m: &Msg,
    w: &Work,
    range: std::ops::Range<usize>,
    group: usize,
    fold: &Fold,
) -> El {
    let key = format!("{}-list-{group}", fold_key(&m.id));
    let mut list = col()
        .key(key.clone())
        .w_full()
        .min_w(0.0)
        .pb(tk.r(0.75))
        .role("list")
        .label(t("assistant:work.steps"));
    let end = range.end;
    for i in range {
        let mut el = step(app, tk, m, w, i, i + 1 == end, fold.watched);
        // The slide-in, from when the slot first showed.
        if let Some(at) = fold
            .watched
            .and_then(|r| r.shown.get(i))
            .filter(|_| !fold.still)
        {
            let e = ease((app.clock - at) / STEP_IN);
            if e < 1.0 {
                el = el.opacity(e).offset(0.0, -4.0 * (1.0 - e));
            }
        }
        list = list.child(el.offset_motion(rune::Anim::INSTANT));
    }
    if fold.amount >= 1.0 {
        return list;
    }
    let h = rune::memo::layout_size(&key).map_or(0.0, |s| s[1]);
    col()
        .w_full()
        .min_w(0.0)
        .h(h * fold.amount)
        .clip_rounded(0.0)
        .child(list)
}

/// How long a step took (or has taken so far): `None` when this window did not see it start.
fn step_secs(
    app: &App,
    s: &Step,
    slot: usize,
    live: bool,
    watched: Option<&Watched>,
) -> Option<f64> {
    let (start, end) = *watched?.spans.get(&s.timing_key(slot))?;
    match (end, live) {
        (Some(e), _) => Some(e - start),
        (None, true) => Some(app.clock - start),
        (None, false) => None,
    }
}

/// Step `i` of the reply; `last` in its list (no rule under its icon).
fn step(
    app: &App,
    tk: &Tk,
    m: &Msg,
    w: &Work,
    i: usize,
    last: bool,
    watched: Option<&Watched>,
) -> El {
    let s = &w.steps[i];
    let live = !w.finished[i];
    let key = s.key(&m.id);
    let line = tk.r(1.25);
    let label = step_label(app, m, s, live);
    // Waiting for permission is not execution time.
    let meta = match s {
        Step::Call(c) if c.status == ToolStatus::Denied => None,
        _ => step_secs(app, s, i, live, watched).map(duration),
    };
    let a11y = match &meta {
        Some(d) => tr(
            "assistant:work.stepWithDuration",
            &[("label", &label), ("duration", d)],
        ),
        None => label.clone(),
    };
    let mut icons = col()
        .w(tk.r(1.25))
        .items_center()
        .child(row().h(line).center().child(match s {
            _ if live => loader(app, tk, s.kind(), tk.r(1.0)),
            Step::Text { .. } => {
                ic(&I::MESSAGE_SQUARE_TEXT, tk.r(0.875), tk.muted_fg).a11y_hidden()
            }
            Step::Call(c) if c.reason.as_deref() == Some("consent_timeout") => {
                ic(&I::CLOCK, tk.r(0.875), tk.muted_fg).a11y_hidden()
            }
            Step::Call(c) if matches!(c.status, ToolStatus::Denied | ToolStatus::Error) => {
                ic(&I::X, tk.r(0.875), tk.muted_fg).a11y_hidden()
            }
            _ => ic(&I::CHECK, tk.r(0.875), tk.muted_fg).a11y_hidden(),
        }));
    if !last {
        icons = icons.child(
            el().w(1.0)
                .grow(1.0)
                .mt(tk.r(0.25))
                .mb(tk.r(0.25))
                .fill(tk.border)
                .a11y_hidden(),
        );
    }
    // Text the reply wrote on its way: the words themselves, quiet, with nothing to open.
    if let Step::Text { content, .. } = s {
        let mut body = col().grow(1.0).w(0.0).min_w(0.0).child(md::view(
            app,
            tk,
            &key,
            content,
            md::Look::Reasoning,
        ));
        if !last {
            body = body.pb(tk.r(0.75));
        }
        return row()
            .key(key)
            .w_full()
            .min_w(0.0)
            .gap(tk.r(0.75))
            .items_stretch()
            .role("listitem")
            .label(label)
            .child(icons)
            .child(body);
    }
    let ink = if live { tk.fg } else { tk.muted_fg };
    let mut head = row().min_w(0.0).gap(tk.r(0.5)).center_y().child(
        text(label.clone())
            .font(label_font(tk))
            .color(ink)
            .truncate()
            .help_when_truncated(label),
    );
    if let Some(d) = &meta {
        head = head.child(
            text(d.clone())
                .font(label_font(tk).features("'tnum' 1"))
                .color(tk.muted_fg)
                .a11y_hidden(),
        );
    }
    // A finished step opens: its reasoning (open by default once the reply is done) or its card.
    let toggle_key = match s {
        Step::Think { .. } => Some((format!("{key}-open"), !w.live)),
        Step::Call(_) => Some((format!("{key}-open"), false)),
        Step::Text { .. } | Step::Wait => None,
    }
    .filter(|_| !live);
    let open = toggle_key
        .as_ref()
        .is_some_and(|(k, d)| is_open(app, k, *d));
    if let Some((k, d)) = toggle_key {
        head = head
            .key(format!("{key}-trigger"))
            .radius(tk.r(0.25))
            .role("button")
            .label(a11y.clone())
            .expanded(open)
            .focusable(true)
            .hover_group()
            .on_press(move |a: &mut App| super::toggle(a, &k, d))
            .child(
                ic(&I::CHEVRON_RIGHT, tk.r(0.75), tk.muted_fg)
                    .a11y_hidden()
                    .rotate(if open {
                        std::f32::consts::FRAC_PI_2
                    } else {
                        0.0
                    })
                    .rotate_motion(rune::Anim::INSTANT)
                    .group_opacity(if open { 1.0 } else { 0.0 }, 1.0),
            );
    }
    let mut body = col()
        .grow(1.0)
        .w(0.0)
        .min_w(0.0)
        .gap(tk.r(0.25))
        .child(head);
    if !last {
        body = body.pb(tk.r(0.75));
    }
    match s {
        Step::Think { content, .. } if live => {
            body = body.child(peek(app, tk, &key, content));
        }
        Step::Think { content, .. } if open => {
            body = body.child(md::view(app, tk, &key, content, md::Look::Reasoning));
        }
        Step::Call(c) if open => {
            body = body.child(
                col()
                    .w_full()
                    .min_w(0.0)
                    .pt(tk.r(0.25))
                    .child(tool::step_details(app, tk, &m.id, c)),
            );
        }
        _ => {}
    }
    row()
        .key(key)
        .w_full()
        .min_w(0.0)
        .gap(tk.r(0.75))
        .items_stretch()
        .role("listitem")
        .label(a11y)
        .child(icons)
        .child(body)
}

/// The live reasoning, peeked at: at most `PEEK_LINES` lines with the newest at the bottom;
/// once it overflows, the older lines fade out under the top edge.
fn peek(app: &App, tk: &Tk, key: &str, content: &str) -> El {
    let max = md::reasoning_line(tk) * PEEK_LINES;
    let inner_key = format!("{key}-peek");
    let over = rune::memo::layout_size(&inner_key).is_some_and(|s| s[1] > max + 0.5);
    let inner = col().key(inner_key).w_full().min_w(0.0).child(md::view(
        app,
        tk,
        key,
        content,
        md::Look::Reasoning,
    ));
    let mut b = col()
        .w_full()
        .min_w(0.0)
        .max_h(max)
        .justify_end()
        .clip_rounded(0.0)
        .child(inner);
    if over {
        b = b.clip_fade_linear(0.0, tk.r(1.5), 0.0, 0.0);
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::model::ThinkingSegment;
    use serde_json::json;

    fn call(id: &str, name: &str, status: ToolStatus) -> ToolCall {
        ToolCall {
            call_id: id.into(),
            name: name.into(),
            arguments: json!({}),
            kind_class: "read_only".into(),
            needs_consent: false,
            status,
            approval: None,
            result: None,
            reason: None,
            review_preview: None,
            segment_id: None,
        }
    }

    #[test]
    fn local_calculation_follows_the_read_even_on_failure() {
        let mut m = Msg::new("calc", Role::Assistant, "");
        m.status = MsgStatus::Error;
        m.tool_calls = vec![
            call("read", "ui.transactions.list", ToolStatus::Done),
            call("run", "execute_javascript", ToolStatus::Error),
        ];
        let w = work(&m);
        assert!(w.cards.is_empty());
        assert!(
            matches!(w.steps.as_slice(), [Step::Call(read), Step::Call(run)] if read.call_id == "read" && run.call_id == "run")
        );
        let label = call_label(&m.tool_calls[1], false);
        assert!(label.contains(&t("assistant:work.calculation")));
        assert!(label.contains(&t("assistant:work.failed")));
    }

    fn reply() -> Msg {
        let mut m = Msg::new("a", Role::Assistant, "");
        m.status = MsgStatus::Streaming;
        m.thinking_segments = vec![ThinkingSegment {
            id: "s1".into(),
            content: "Let me look.".into(),
        }];
        m
    }

    #[test]
    fn an_interrupted_approval_is_never_an_allow_even_after_a_late_acknowledgement() {
        use crate::assistant::{chat, stream};
        let app = chat::tests::ready_app();
        for (reason, label) in [
            ("consent_timeout", "assistant:work.timedOut"),
            ("cancelled", "assistant:work.cancelled"),
        ] {
            let mut m = reply();
            stream::apply_record(
                &mut m,
                &rec(
                    "ai.chat.tool_consent_required",
                    json!({"call_id":"same","name":"ai.save_analysis"}),
                ),
                false,
            );
            if reason == "cancelled" {
                stream::cancel_pending_consents(&mut m);
            } else {
                stream::apply_record(
                    &mut m,
                    &rec(
                        "ai.chat.tool_result",
                        json!({"call_id":"same","ok":false,"reason":reason}),
                    ),
                    false,
                );
            }
            stream::apply_consent_response(&mut m, "same", "allow_once", true, None);
            stream::apply_consent_response(&mut m, "same", "allow_once", false, Some("not_found"));
            let c = &m.tool_calls[0];
            assert_eq!(c.status, ToolStatus::Denied);
            let outcome = decision_label(&app, &m, c).unwrap();
            assert!(outcome.contains(&t(label)) && outcome.contains(&t("assistant:work.save")));
            let w = work(&m);
            assert!(w.cards.is_empty());
            assert_eq!(shape(&w), ["think", "call", "wait*"]);
            assert_eq!(sign(&m, &w), Some(Sign::Step));
            assert!(w.stopped_on.is_none());
        }
    }

    #[test]
    fn a_timeout_is_a_single_history_step_and_only_replaces_an_absent_answer() {
        let mut m = Msg::new("a", Role::Assistant, "");
        let mut c = call("refresh", "ui.freshness.run", ToolStatus::Denied);
        c.reason = Some("consent_timeout".into());
        c.needs_consent = true;
        m.tool_calls.push(c);
        let w = work(&m);
        assert_eq!(shape(&w), ["call"]);
        let label = interruption_label(w.stopped_on.unwrap()).unwrap();
        assert!(label.contains(&t("assistant:work.refresh")));
        assert!(label.contains(&t("assistant:work.timedOut")));
        assert!(!label.contains("ui."));
        m.content = "I used the last recorded balances.".into();
        let w = work(&m);
        assert!(w.stopped_on.is_none());
        assert_eq!(w.answer, Some(m.content.as_str()));
        assert_eq!(shape(&w), ["call"]);

        m.tool_calls[0].reason = Some("tool_not_allowed".into());
        assert_eq!(shape(&work(&m)), ["card"], "policy block");
        m.tool_calls[0].status = ToolStatus::Error;
        assert_eq!(shape(&work(&m)), ["card"], "execution failure");
    }

    #[test]
    fn work_details_have_one_disclosure_and_respect_privacy() {
        fn setup() -> App {
            let mut app = crate::assistant::chat::tests::ready_app();
            let mut msg = Msg::new("a", Role::Assistant, "");
            let mut c = call("refresh", "ui.freshness.run", ToolStatus::Denied);
            c.arguments = json!({"wallet": "Summit"});
            c.reason = Some("consent_timeout".into());
            msg.tool_calls.push(c);
            app.assistant.messages = vec![msg];
            app
        }
        fn draw(app: &App, _: &mut rune::Cx<App>) -> El {
            crate::i18n::set_lang(app.prefs.lang);
            let m = &app.assistant.messages[0];
            let mut layer = vec![];
            let body = view(app, &app.tk(), m, &work(m), &mut layer).unwrap();
            rune_kit::root(body, layer)
        }
        let size = (300., 600.);
        let mut rt = rune::App::new(rune::AppSpec::new("work", size, setup, draw))
            .headless_runtime(size, rune::Env::new(true, 1.0));
        let press = |rt: &mut rune::Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1. / 60.);
            // Deliver the press before advancing past the fold animation.
            rt.update(|app, _| app.clock += FOLD + STEP_IN);
            rt.frame(1. / 60.);
        };
        let labels = |rt: &rune::Runtime<App>| {
            rt.elements()
                .iter()
                .filter(|e| !e.exiting)
                .filter_map(|e| e.text.as_deref())
                .collect::<Vec<_>>()
                .join("|")
        };
        rt.frame(0.);
        let outcome = t("assistant:work.timedOut");
        let shown = labels(&rt);
        assert!(
            shown.contains(&outcome) && !shown.contains("ui."),
            "{shown}"
        );
        press(&mut rt, "asst-work-a-summary");
        let shown = labels(&rt);
        assert_eq!(shown.matches(&outcome).count(), 1, "{shown}");
        assert!(
            !shown.contains("ui.") && !shown.contains("Summit"),
            "{shown}"
        );
        press(&mut rt, "asst-step-call-a-refresh-trigger");
        let shown = labels(&rt);
        assert!(
            shown.contains("ui.freshness.run") && shown.contains("Summit"),
            "{shown}"
        );
        assert!(rt.find("asst-tool-a-refresh-header").is_none());
        rt.update(|app, _| app.prefs.privacy = crate::app::Privacy::HideAmounts);
        rt.frame(1. / 60.);
        assert!(!labels(&rt).contains("Summit"));
        press(&mut rt, "asst-step-call-a-refresh-trigger");
        assert!(!labels(&rt).contains("ui.freshness.run"));

        // A successful call uses the step's disclosure as well. A failure stays
        // visible outside the fold, with its own single disclosure.
        rt.update(|app, _| {
            app.prefs.privacy = crate::app::Privacy::Normal;
            let m = &mut app.assistant.messages[0];
            let done = &mut m.tool_calls[0];
            done.status = ToolStatus::Done;
            done.reason = None;
            done.name = "execute_javascript".into();
            done.arguments = json!({"body":"return 6 * 7"});
            done.result = Some(json!("local-result"));
            let mut failed = call("failed", "ui.backends.list", ToolStatus::Error);
            failed.reason = Some("local-error".into());
            m.tool_calls.push(failed);
        });
        rt.frame(1. / 60.);
        let shown = labels(&rt);
        assert!(shown.contains(&t("assistant:work.failed")), "{shown}");
        assert!(
            !shown.contains("ui.") && !shown.contains("local-"),
            "{shown}"
        );
        press(&mut rt, "asst-step-call-a-refresh-trigger");
        assert!(rt.find("asst-tool-a-refresh-header").is_none());
        assert!(labels(&rt).contains("local-result"));
        assert!(labels(&rt).contains("return 6 * 7"));
        press(&mut rt, "asst-tool-a-failed-header");
        let shown = labels(&rt);
        assert!(
            shown.contains("ui.backends.list") && shown.contains("local-error"),
            "{shown}"
        );
        rt.update(|app, _| app.prefs.privacy = crate::app::Privacy::HideAll);
        rt.frame(1. / 60.);
        let shown = labels(&rt);
        assert!(shown.contains(&t("assistant:work.failed")));
        assert!(
            !shown.contains("local-")
                && !shown.contains("return 6 * 7")
                && !shown.contains("Summit"),
            "{shown}"
        );
    }

    #[test]
    fn a_reused_call_id_does_not_inherit_another_answers_decision() {
        use crate::assistant::{chat, stream};
        let mut app = chat::tests::ready_app();
        let request = stream::consent_request(&json!({
            "call_id":"same", "name":"ui.wallets.signers", "arguments_preview":{"wallet":"vault"}
        }))
        .unwrap();
        let mut next = reply();
        next.tool_calls = vec![call(
            "same",
            "ui.wallets.signers",
            ToolStatus::AwaitingConsent,
        )];
        app.assistant.synthetic = true;
        app.assistant.messages = vec![next.clone()];
        app.assistant.pending_consents.push(request.clone());
        next.id = "next".into();
        let id = request.call_id.clone();
        chat::send_consent(&mut app, &id, "allow_once");
        let original = app.assistant.messages.last().unwrap().clone();
        let label = decision_label(&app, &original, &original.tool_calls[0]).unwrap();
        let automatic = call(&id, "ui.wallets.signers", ToolStatus::Done);
        assert_ne!(
            Step::Call(&automatic).key(&original.id),
            Step::Call(&automatic).key(&next.id)
        );
        assert!(decision_label(&app, &next, &automatic).is_none());
        app.assistant.pending_consents.push(request);
        app.assistant.messages.push(next);
        chat::send_consent(&mut app, &id, "deny");
        let first = &app.assistant.messages[0];
        assert_eq!(
            decision_label(&app, first, &first.tool_calls[0]),
            Some(label)
        );
        assert_eq!(first.tool_calls[0].status, ToolStatus::Running);
        assert_eq!(
            app.assistant.messages.last().unwrap().tool_calls[0].status,
            ToolStatus::Denied
        );
    }

    fn rec(kind: &str, data: serde_json::Value) -> serde_json::Value {
        json!({"kind": kind, "data": data, "request_id": "r"})
    }

    fn text(t: &str) -> serde_json::Value {
        rec("ai.chat.delta", json!({"delta": {"content": t}}))
    }

    fn reasoning(t: &str) -> serde_json::Value {
        rec("ai.chat.delta", json!({"delta": {"reasoning": t}}))
    }

    fn calling(id: &str) -> serde_json::Value {
        let name = "ui.transactions.list";
        rec(
            "ai.chat.tool_call",
            json!({"call_id": id, "name": name, "kind_class": "read_only"}),
        )
    }

    fn result(id: &str, ok: bool) -> serde_json::Value {
        rec(
            "ai.chat.tool_result",
            json!({"call_id": id, "ok": ok, "reason": if ok { json!(null) } else { json!("boom") }, "message": "x"}),
        )
    }

    /// What the reply shows, for the assertions below: its entries in order as `text`,
    /// `think`, `call`, `wait` (a `*` marks a live step) and `card`.
    fn shape(w: &Work) -> Vec<String> {
        w.order
            .iter()
            .map(|e| match e {
                Entry::Card(_) => "card".to_owned(),
                Entry::Step(i) => {
                    let name = match w.steps[*i] {
                        Step::Think { .. } => "think",
                        Step::Text { .. } => "text",
                        Step::Call(_) => "call",
                        Step::Wait => "wait",
                    };
                    format!("{name}{}", if w.finished[*i] { "" } else { "*" })
                }
            })
            .collect()
    }

    #[test]
    fn one_code_fence_can_span_multiple_work_events() {
        let mut m = Msg::new("a", Role::Assistant, "");
        for r in [
            text("Checking."),
            calling("before"),
            text("~~~rust\nlet n = "),
            serde_json::json!({"kind":"ai.chat.delta","data":{"delta":{"reasoning":"why"}}}),
            calling("during"),
            text("1;\n~~~"),
        ] {
            crate::assistant::stream::apply_record(&mut m, &r, false);
        }
        let w = work(&m);
        assert_eq!(w.answer, Some("~~~rust\nlet n = 1;\n~~~"));
        assert!(matches!(w.steps.first(), Some(Step::Text { .. })));
    }

    /// A reply that writes a sentence before each call, over the stream's own records. At every
    /// point it streams it shows that it does: answer text arriving, or a live step as the last
    /// thing in its work, or (with no step to show it on) the loader. One sentence before a tool
    /// call does not end the work: later reasoning is live again, and the wait step returns
    /// whenever every step is finished and the model is still at it.
    #[test]
    fn a_reply_that_narrates_keeps_working_in_order() {
        let mut m = Msg::new("a", Role::Assistant, "");
        m.status = MsgStatus::Pending;
        let feed = |m: &mut Msg, r: serde_json::Value| {
            crate::assistant::stream::apply_record(m, &r, false)
        };
        // Nothing yet: the loader under the reply.
        let w = work(&m);
        assert!(w.live && w.steps.is_empty());
        assert_eq!(sign(&m, &w), Some(Sign::Loader));

        feed(&mut m, text("Let me check."));
        let w = work(&m);
        assert!(!w.live, "text arriving reads as the answer");
        assert_eq!((shape(&w), w.answer), (vec![], Some("Let me check.")));
        assert_eq!(sign(&m, &w), Some(Sign::Answer));

        // A call after it: the sentence was a note on the way, and the reply works.
        feed(&mut m, calling("c1"));
        let w = work(&m);
        assert!(w.live);
        assert_eq!(
            (shape(&w), w.answer),
            (vec!["text".into(), "call*".into()], None)
        );
        assert_eq!(sign(&m, &w), Some(Sign::Step));

        // The call fails: its card stays where it happened, and a wait step follows it.
        feed(&mut m, result("c1", false));
        let w = work(&m);
        assert!(w.live);
        assert_eq!(shape(&w), ["text", "card", "wait*"]);
        assert_eq!(sign(&m, &w), Some(Sign::Step));

        feed(
            &mut m,
            rec("ai.chat.status", json!({"phase": "waiting_for_model"})),
        );
        let w = work(&m);
        assert_eq!(
            shape(&w),
            ["text", "card", "wait*"],
            "an empty round shows nothing"
        );
        assert_eq!(sign(&m, &w), Some(Sign::Step));

        // Reasoning in a later round is live again.
        feed(&mut m, reasoning("The read failed; another way."));
        let w = work(&m);
        assert!(w.live);
        assert_eq!(shape(&w), ["text", "card", "think*"]);
        assert_eq!(sign(&m, &w), Some(Sign::Step));

        feed(&mut m, calling("c2"));
        let w = work(&m);
        assert_eq!(shape(&w), ["text", "card", "think", "call*"]);
        assert_eq!(sign(&m, &w), Some(Sign::Step));

        feed(&mut m, result("c2", true));
        let w = work(&m);
        assert!(w.live);
        assert_eq!(shape(&w), ["text", "card", "think", "call", "wait*"]);
        assert_eq!(sign(&m, &w), Some(Sign::Step));

        // The final text: the answer, set off from the first sentence, and the work is done.
        feed(&mut m, text("Two transfers."));
        let w = work(&m);
        assert!(!w.live);
        assert_eq!(shape(&w), ["text", "card", "think", "call"]);
        assert_eq!(w.answer, Some("Two transfers."));
        assert_eq!(sign(&m, &w), Some(Sign::Answer));
        assert_eq!(m.content, "Let me check.Two transfers.");
        let Step::Text { content, .. } = w.steps[0] else {
            panic!("the first sentence is a step");
        };
        assert_eq!(content, "Let me check.");

        m.status = MsgStatus::Done;
        let w = work(&m);
        assert_eq!(sign(&m, &w), None);
        assert_eq!(w.answer, Some("Two transfers."));
    }

    /// A consent waits on the user, not on the model: no wait step under its card. Only cards
    /// and nothing live: the loader under the reply. A reply that ended on a call shows its
    /// last text as the answer.
    #[test]
    fn what_shows_at_the_bottom_of_the_work() {
        let mut m = Msg::new("a", Role::Assistant, "");
        m.status = MsgStatus::Pending;
        let feed = |m: &mut Msg, r: serde_json::Value| {
            crate::assistant::stream::apply_record(m, &r, false)
        };
        feed(&mut m, calling("c1"));
        feed(&mut m, result("c1", false));
        let w = work(&m);
        assert_eq!(shape(&w), ["card"]);
        assert_eq!(sign(&m, &w), Some(Sign::Loader), "no step to show it on");

        feed(&mut m, text("Trying something else."));
        feed(
            &mut m,
            rec(
                "ai.chat.tool_consent_required",
                json!({"call_id": "c2", "name": "ui.freshness.run"}),
            ),
        );
        let w = work(&m);
        assert_eq!(shape(&w), ["card", "text", "card"]);
        assert_eq!(sign(&m, &w), Some(Sign::Consent));

        // Stopped there: the sentence is all the answer there is.
        m.status = MsgStatus::Cancelled;
        let w = work(&m);
        assert_eq!(w.answer, Some("Trying something else."));
        assert_eq!(shape(&w), ["card", "card"]);
    }

    /// The fold on the clock: the first answer text folds the timeline and ends the work; a
    /// call after it reopens both, and from then on the timeline stays open (under its
    /// summary) through later text, until the reply ends and it folds as before. The summary
    /// counts the whole turn.
    #[test]
    fn a_reopened_timeline_stays_open_until_the_reply_ends() {
        let mut app = crate::app::tests::quiet_app();
        let mut m = Msg::new("a", Role::Assistant, "");
        m.status = MsgStatus::Pending;
        app.assistant.messages = vec![m];
        let at = |app: &mut App, clock: f64, r: Option<serde_json::Value>| {
            if let Some(r) = r {
                let m = &mut app.assistant.messages[0];
                crate::assistant::stream::apply_record(m, &r, false);
            }
            app.clock = clock;
            poll(app, &mut Tx::default());
            let r = &app.assistant.thread.timing.replies["a"];
            (r.open, r.start, r.end, r.reopened)
        };
        assert_eq!(
            at(&mut app, 1.0, Some(calling("c1"))),
            (true, Some(1.0), None, false)
        );
        at(&mut app, 2.0, Some(result("c1", true)));
        // Text: the answer seems to start, so the timeline folds.
        assert_eq!(
            at(&mut app, 3.0, Some(text("First, the list."))),
            (false, Some(1.0), Some(3.0), false)
        );
        // Back to work: open again, the work's end reopened.
        assert_eq!(
            at(&mut app, 4.0, Some(calling("c2"))),
            (true, Some(1.0), None, true)
        );
        at(&mut app, 5.0, Some(result("c2", true)));
        // More text: it stays open, and the summary says how long so far.
        assert_eq!(
            at(&mut app, 6.0, Some(text("Then the prices."))),
            (true, Some(1.0), Some(6.0), true)
        );
        assert_eq!(
            at(&mut app, 7.0, Some(calling("c3"))),
            (true, Some(1.0), None, true)
        );
        at(&mut app, 8.0, Some(result("c3", true)));
        assert_eq!(
            at(&mut app, 9.0, Some(text("Done."))),
            (true, Some(1.0), Some(9.0), true)
        );
        // The reply ends: folded, counting the whole turn.
        app.assistant.messages[0].status = MsgStatus::Done;
        assert_eq!(
            at(&mut app, 9.5, None),
            (false, Some(1.0), Some(9.0), false)
        );
    }

    #[test]
    fn calls_that_need_the_user_stay_cards() {
        let mut m = reply();
        let mut c = call(
            "c1",
            "ui.transactions.metadata.update",
            ToolStatus::AwaitingConsent,
        );
        c.segment_id = Some("s1".into());
        m.tool_calls = vec![c];
        let w = work(&m);
        assert_eq!(w.steps.len(), 1);
        assert_eq!(w.cards.len(), 1);
        assert_eq!(w.finished, vec![true], "waiting on the user, not thinking");
    }
}
