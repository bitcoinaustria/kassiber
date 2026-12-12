//! The work timeline (runnativ.ai's chat): a reply's reasoning rounds, the text it writes
//! before going on working and its routine tool calls as vertical lists of steps while it works,
//! folding into one "Worked for 12s ›" line once the answer starts. Calls that need the user
//! (`message::needs_attention`: consent, errors, denials, applied changes, requests) are never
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
//! finished step opens on a click: the full reasoning, or the call's card (`tool::card_open`).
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

use super::message::{Item, denied_by_user, needs_attention, work_log};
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
            Step::Think { id, .. } => format!("asst-step-think-{id}"),
            Step::Text { at, .. } => format!("asst-step-text-{msg}-{at}"),
            Step::Call(c) => format!("asst-step-{}", c.call_id),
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
        let streams = streaming(m);
        if !streams && !timing.replies.contains_key(&m.id) {
            continue;
        }
        let w = work(m);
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

/// Something in a timeline moves at `now`: a step sliding in, a fold easing open or shut.
pub fn moving(app: &App, now: f64) -> bool {
    let leaving = |d: &Decided| (0.0..CARD_OUT).contains(&(now - d.at));
    app.assistant.thread.decided.values().any(leaving)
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

/// What a call step says: "Reading transactions" while it runs, "Read transactions" after.
pub(crate) fn call_label(c: &ToolCall, live: bool) -> String {
    if c.name == super::visual::TOOL {
        return t(if live {
            "assistant:work.drawing"
        } else {
            "assistant:work.drew"
        });
    }
    if c.name == "load_tools" {
        return t(if live {
            "assistant:work.loadingTools"
        } else {
            "assistant:work.loadedTools"
        });
    }
    let area = c
        .name
        .strip_prefix("ui.")
        .and_then(|r| r.split('.').next())
        .map(|a| format!("assistant:work.area.{a}"))
        .filter(|k| crate::i18n::has(k));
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
                &[("area", &t(&k))],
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

/// A call the user answered a consent for: "Allowed: …" or "Denied: …", naming what was asked
/// when this window saw the request.
fn decision_label(app: &App, c: &ToolCall, live: bool) -> Option<String> {
    // Not answered yet, or never (a reopened chat whose approval was still open): no decision.
    if matches!(c.status, ToolStatus::AwaitingConsent) {
        return None;
    }
    let decided = app.assistant.thread.decided.get(&c.call_id);
    let allowed = if denied_by_user(c) {
        false
    } else if c.needs_consent || decided.is_some_and(|d| d.allowed) {
        true
    } else {
        return None;
    };
    let action = decided.map_or_else(|| call_label(c, live), |d| d.consent.summary.clone());
    Some(tr(
        if allowed {
            "assistant:work.allowed"
        } else {
            "assistant:work.denied"
        },
        &[("action", &action)],
    ))
}

fn step_label(app: &App, s: &Step, live: bool) -> String {
    match s {
        Step::Call(c) => decision_label(app, c, live).unwrap_or_else(|| call_label(c, live)),
        Step::Text { .. } => t("assistant:work.note"),
        _ if live => t("assistant:work.thinking"),
        _ => t("assistant:work.thought"),
    }
}

/// A step label's type: between the answer's `text-sm` and the reasoning's `text-xs`.
fn label_font(tk: &Tk) -> TextStyle {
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
    let pending = (call.status == ToolStatus::AwaitingConsent)
        .then(|| {
            app.assistant
                .pending_consents
                .iter()
                .find(|r| r.call_id == call.call_id)
        })
        .flatten();
    if let Some(d) = pending
        .is_none()
        .then(|| app.assistant.thread.decided.get(&call.call_id))
        .flatten()
    {
        return leaving(app, tk, d);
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
    let label = match fold.watched.and_then(|r| Some(r.end? - r.start?)) {
        Some(d) => tr("assistant:work.workedFor", &[("duration", &duration(d))]),
        None => tc("assistant:work.worked", w.steps.len(), &[]),
    };
    let id = m.id.clone();
    row()
        .key(format!("{}-summary", fold_key(&m.id)))
        .self_start()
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
    let label = step_label(app, s, live);
    let meta = step_secs(app, s, i, live, watched).map(duration);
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
            Step::Call(c) if denied_by_user(c) => ic(&I::X, tk.r(0.875), tk.muted_fg).a11y_hidden(),
            _ => ic(&I::CHECK, tk.r(0.875), tk.muted_fg).a11y_hidden(),
        }));
    if !last {
        icons = icons.child(
            el().w(1.0)
                .grow(1.0)
                .mt(4.0)
                .mb(4.0)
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
        Step::Think { id, .. } => Some((format!("asst-think-{id}"), !w.live)),
        Step::Call(c) => Some((format!("asst-step-{}-open", c.call_id), false)),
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
        Step::Think { id, content } if live => {
            body = body.child(peek(app, tk, &format!("asst-think-{id}"), content));
        }
        Step::Think { id, content } if open => {
            body = body.child(md::view(
                app,
                tk,
                &format!("asst-think-{id}"),
                content,
                md::Look::Reasoning,
            ));
        }
        Step::Call(c) if open => {
            body = body.child(
                col()
                    .w_full()
                    .min_w(0.0)
                    .pt(tk.r(0.25))
                    .child(tool::card_open(app, tk, &m.id, c, true)),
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

    fn reply() -> Msg {
        let mut m = Msg::new("a", Role::Assistant, "");
        m.status = MsgStatus::Streaming;
        m.thinking_segments = vec![ThinkingSegment {
            id: "s1".into(),
            content: "Let me look.".into(),
        }];
        m
    }

    /// A hand-built reply (no recorded flow) reads as rounds, then its content as the answer.
    #[test]
    fn reasoning_is_live_until_the_next_step() {
        let mut m = reply();
        let w = work(&m);
        assert_eq!(w.finished, vec![false], "thinking");
        let mut c = call("c1", "ui.transactions.list", ToolStatus::Running);
        c.segment_id = Some("s1".into());
        m.tool_calls = vec![c];
        let w = work(&m);
        assert_eq!(w.finished, vec![true, false], "thought, then reading");
        m.tool_calls[0].status = ToolStatus::Done;
        let w = work(&m);
        assert_eq!(w.finished, vec![true, true, false], "a wait follows");
        assert!(matches!(w.steps[2], Step::Wait));
        m.content = "Two.".into();
        let w = work(&m);
        assert!(!w.live);
        assert_eq!(w.finished, vec![true, true], "the answer ends the work");
        assert_eq!(w.answer, Some("Two."));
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

    #[test]
    fn a_users_denial_is_a_note_and_a_policy_refusal_a_card() {
        let mut m = reply();
        let mut c = call("c1", "ui.freshness.run", ToolStatus::Denied);
        c.segment_id = Some("s1".into());
        c.reason = Some("user_denied".into());
        m.tool_calls = vec![c];
        let calls = |w: &Work| {
            w.steps
                .iter()
                .filter(|s| matches!(s, Step::Call(_)))
                .count()
        };
        let w = work(&m);
        assert_eq!((calls(&w), w.cards.len()), (1, 0), "a note in the timeline");
        m.tool_calls[0].reason = Some("consent_timeout".into());
        let w = work(&m);
        assert_eq!((calls(&w), w.cards.len()), (0, 1), "a card");
    }

    #[test]
    fn labels_follow_the_tense() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let c = call("c", "ui.transactions.list", ToolStatus::Running);
        assert_eq!(call_label(&c, true), "Reading transactions");
        assert_eq!(call_label(&c, false), "Read transactions");
        let v = call("v", "ui.visuals.render", ToolStatus::Done);
        assert_eq!(call_label(&v, false), "Drew a figure");
        let x = call("x", "something_else", ToolStatus::Done);
        assert_eq!(call_label(&x, false), "Used something_else");
    }

    #[test]
    fn durations_read_like_nativ() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        assert_eq!(duration(3.24), "3.2s");
        assert_eq!(duration(12.7), "12s");
        assert_eq!(duration(65.0), "1m 05s");
        crate::i18n::set_lang(crate::i18n::Lang::De);
        assert_eq!(duration(3.24), "3,2 s");
        crate::i18n::set_lang(crate::i18n::Lang::En);
    }

    #[test]
    fn the_ease_runs_from_rest_to_rest() {
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
        assert!(ease(0.5) > 0.8, "ease-out: most of the way by half time");
    }
}
