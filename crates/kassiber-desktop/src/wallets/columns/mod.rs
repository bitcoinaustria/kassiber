//! Any table becomes rows of the book (`/imports/columns`): the file as it is with a pill above
//! every column, the questions only the user can settle, and the rows as they will be booked.
//!
//! [`open`] is the one way in. Every change sends the whole plan to `ui.wallets.table_match`
//! again; the page keeps what it shows until the answer is in, and only the newest question's
//! answer counts. The import is `ui.wallets.import_file` with the plan on screen.
//!
//! - `model`: the answer and the edits to its plan.
//! - `view`: the page. `table`: the file with its pills. `questions`, `booked`: what follows it.
//! - `scenes`: synthetic answers.

use rune::{TextEdit, Tx};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::{App, Reply, Ticket, ToastTone};
use crate::i18n::t;
use crate::shell::maint;
use crate::wallets::reimport::{Answer as Changed, Counts, Refusal};

mod booked;
mod model;
mod questions;
mod scenes;
mod table;
#[cfg(test)]
mod tests;
mod view;

pub use scenes::SCENES;
pub(crate) use table::unit_label;
pub use view::view;

pub const ROUTE: &str = "/imports/columns";
const KIND: &str = "ui.wallets.table_match";
const TAG: &str = "wallets.columns.match";
const RUNS_TAG: &str = "wallets.columns.runs";
const APPLY_TAG: &str = "wallets.columns.import";
/// Answers are local and quick: only one that takes longer than this shows it is working.
const PATIENCE: f64 = 0.35;

/// The table to match.
#[derive(Clone, Debug)]
pub enum Source {
    /// A file the user picked.
    File(String),
    /// A file Smart Import found: its name, and the selection the daemon reads it by.
    Inbox { name: String, selection: Value },
}

impl Source {
    fn name(&self) -> String {
        match self {
            Source::File(path) => std::path::Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            Source::Inbox { name, .. } => name.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    /// A new wallet by this name; `None` takes the file's.
    New(Option<String>),
    Wallet(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Menu {
    Column(usize),
    Question(String),
    Wallet,
    Sheet,
}

/// An import on its way. It outlives the page: its answer still has to refresh the book.
struct Applying {
    ticket: Ticket,
    /// `ui.wallets.import_file`, waiting for the new wallet's id while that is created.
    args: Value,
    creating: bool,
    label: String,
}

/// What an import did.
struct Receipt {
    counts: Counts,
    left_out: Vec<model::LeftOut>,
    label: String,
}

#[derive(Default)]
pub struct State {
    source: Option<Source>,
    name: String,
    /// The row of Smart Import's list this file came from.
    row: Option<String>,
    /// The file as a request names it.
    file: Value,
    scope: Value,
    answer: Option<model::Answer>,
    /// The plan on screen: the last answer's, or the change on its way.
    plan: Value,
    /// The newest question to the daemon and when it went out. Older answers reach nobody.
    asked: Option<(Ticket, f64)>,
    repeated: bool,
    error: Option<String>,
    /// Where the user wants the rows; `None` while Kassiber proposes it.
    target: Option<Target>,
    /// The book's earlier imports, newest first, once read.
    runs: Option<Vec<model::Run>>,
    runs_ticket: Option<Ticket>,
    rename: Option<TextEdit>,
    menu: Option<Menu>,
    /// The column menu's "More" is open beside it.
    menu_rest: bool,
    /// Questions the user settled, so an answer can be changed.
    settled: Vec<model::Question>,
    show_settled: bool,
    all_questions: bool,
    /// The user opened or closed the file's table; otherwise it hides when nothing changed.
    show_table: Option<bool>,
    /// Columns nobody needs are shown too.
    all_columns: bool,
    /// Columns the user changed: they stay in view, also when ignored.
    touched: std::collections::BTreeSet<usize>,
    hover: Option<usize>,
    applying: Option<Applying>,
    refused: Option<(Refusal, Value, String)>,
    receipt: Option<Receipt>,
}

fn st(app: &App) -> &State {
    &app.wallets.columns
}

fn stm(app: &mut App) -> &mut State {
    &mut app.wallets.columns
}

/// Opens `source` on its own page, to be imported into `wallet`, or a new one.
pub fn open(app: &mut App, source: Source, wallet: Option<String>) {
    if app.locked || st(app).applying.is_some() {
        return;
    }
    let name = source.name();
    // By path: a request cannot carry the bytes of a large file.
    let file = match &source {
        Source::File(path) => json!({"source_file": path}),
        Source::Inbox { selection, .. } => json!({"inbox": selection}),
    };
    let scope = app.expected_scope();
    *stm(app) = State {
        source: Some(source),
        name,
        file,
        scope,
        target: wallet.map(Target::Wallet),
        ..State::default()
    };
    app.navigate(ROUTE);
    app.send("ui.wallets.list", Value::Null, "wallets.columns.wallets");
    let runs = app.send_ticket("ui.imports.list", json!({"limit": 200}), RUNS_TAG);
    stm(app).runs_ticket = Some(runs);
    ask(app, Value::Null);
}

/// Opens a file of Smart Import's list; its import settles that `row`.
pub(super) fn open_row(app: &mut App, source: Source, row: String) {
    open(app, source, None);
    if app.route.path() == ROUTE {
        stm(app).row = Some(row);
    }
}

/// Asks how the file reads under `plan` (null: as the daemon suggests).
fn ask(app: &mut App, plan: Value) {
    let mut args = st(app).file.clone();
    if !plan.is_null() {
        args["plan"] = plan.clone();
    }
    // The request before this one loses its ticket here, so its answer changes nothing.
    let ticket = app.send_ticket(KIND, args, TAG);
    let clock = app.clock;
    let s = stm(app);
    s.asked = Some((ticket, clock));
    s.plan = plan;
}

/// A change by the user: shown at once, booked rows follow with the answer.
fn change(app: &mut App, plan: Value) {
    if st(app).applying.is_some() || st(app).answer.is_none() {
        return;
    }
    let s = stm(app);
    s.menu = None;
    s.error = None;
    s.refused = None;
    s.repeated = false;
    ask(app, plan);
}

fn set_column(app: &mut App, index: usize, to: &model::Choice) {
    let s = stm(app);
    s.menu = None;
    let Some(a) = &s.answer else { return };
    let plan = model::set_column(&s.plan, &a.columns, index, to);
    s.touched.insert(index);
    // The user is at work in the table: it stays.
    s.show_table = Some(true);
    change(app, plan);
}

fn settle(app: &mut App, q: &model::Question, option: &Value) {
    let s = stm(app);
    s.menu = None;
    let Some(a) = &s.answer else { return };
    let plan = model::answer(&s.plan, &a.columns, q, option);
    s.settled.retain(|other| other.id != q.id);
    s.settled.push(q.clone());
    change(app, plan);
}

/// The questions still to answer. One just answered is gone at once, not when the rows are in.
fn questions(s: &State) -> Vec<&model::Question> {
    let all = s.answer.iter().flat_map(|a| &a.questions);
    all.filter(|q| {
        s.asked.is_none()
            || !s.settled.iter().any(|d| d.id == q.id)
            || model::answered(&s.plan, q).is_none()
    })
    .collect()
}

/// What the plan takes as settled, for changing it: what each word in the type column means, and
/// the user's own answers.
fn settled(s: &State) -> Vec<(model::Question, Value)> {
    let open = questions(s);
    let waits = |q: &model::Question| open.iter().any(|o| o.id == q.id);
    let words = s.plan["kinds"].as_object().into_iter().flatten();
    let words = words.map(|(word, to)| {
        let own = s.settled.iter().find(|q| q.is_about(word));
        let status = |a| model::is_status(a, &s.plan, word, to);
        let q = own.cloned().unwrap_or_else(|| {
            if s.answer.as_ref().is_some_and(status) {
                model::Question::status(word)
            } else {
                model::Question::word(word)
            }
        });
        (q, to.clone())
    });
    let others = s.settled.iter().filter(|q| q.kind != "label");
    let others = others.filter_map(|q| Some((q.clone(), model::answered(&s.plan, q)?)));
    words.chain(others).filter(|(q, _)| !waits(q)).collect()
}

fn slow(app: &App) -> bool {
    let since = st(app).asked.as_ref().map(|(_, at)| app.clock - at);
    since.is_some_and(|s| s >= PATIENCE)
}

/// The remembered matching fits and nothing is open: the file itself needs no look.
fn folded(s: &State) -> bool {
    let calm = s.answer.as_ref().is_some_and(|a| {
        a.remembered && a.questions.is_empty() && a.blocked.is_none() && a.counts.waiting() == 0
    });
    !s.show_table.unwrap_or(!calm)
}

/// The wallets a table can go into: `(id, label, kept from files)`.
fn wallets(app: &App) -> Vec<(String, String, bool)> {
    let s = |w: &Value, k: &str| w[k].as_str().unwrap_or("").to_owned();
    super::add::existing_wallets(app)
        .iter()
        .filter(|w| !w["id"].is_null())
        .map(|w| (s(w, "id"), s(w, "label"), s(w, "kind") == "custom"))
        .collect()
}

/// Where the rows go: the user's choice, else the wallet this table is known from, else a new one.
fn target(app: &App) -> Target {
    let s = st(app);
    if let Some(target) = &s.target {
        return target.clone();
    }
    let known = model::known_wallet(s.runs.as_deref().unwrap_or_default(), &s.name, &s.plan);
    let here = known.filter(|id| wallets(app).iter().any(|w| w.0 == *id));
    here.map_or(Target::New(None), Target::Wallet)
}

/// The new wallet's name as it stands.
fn new_name(app: &App) -> String {
    let taken: Vec<String> = wallets(app).into_iter().map(|w| w.1).collect();
    match target(app) {
        Target::New(Some(name)) => name,
        _ => model::wallet_name(&st(app).name, &taken),
    }
}

fn commit_rename(app: &mut App) {
    let Some(edit) = stm(app).rename.take() else {
        return;
    };
    let name = edit.text.trim().to_owned();
    stm(app).target = Some(Target::New((!name.is_empty()).then_some(name)));
}

/// Rows can be imported: what is on screen is the daemon's answer, not a change on its way.
fn can_import(s: &State) -> bool {
    s.asked.is_none()
        // Without the earlier imports the wallet on screen may still change.
        && s.runs.is_some()
        && s.applying.is_none()
        && s.receipt.is_none()
        && s.answer
            .as_ref()
            .is_some_and(|a| a.blocked.is_none() && a.counts.ready > 0)
}

fn import(app: &mut App) {
    commit_rename(app);
    if app.locked || !can_import(st(app)) {
        return;
    }
    let s = st(app);
    let mut args = json!({
        "source_format": "generic_ledger",
        "plan": s.plan,
        "expected_scope": s.scope,
    });
    match &s.source {
        Some(Source::File(path)) => args["source_file"] = json!(path),
        Some(Source::Inbox { selection, .. }) => args["inbox"] = selection.clone(),
        None => return,
    }
    let label = match target(app) {
        Target::New(_) => new_name(app),
        Target::Wallet(id) => {
            args["wallet"] = json!(id);
            let known = wallets(app).into_iter().find(|w| w.0 == id);
            known.map(|w| w.1).unwrap_or_default()
        }
    };
    apply(app, args, label);
}

/// Sends an import, creating its wallet first when it names none.
fn apply(app: &mut App, args: Value, label: String) {
    let creating = args["wallet"].is_null();
    let ticket = if creating {
        let wallet =
            json!({"label": label, "kind": "custom", "expected_scope": args["expected_scope"]});
        app.send_ticket("ui.wallets.create", wallet, APPLY_TAG)
    } else {
        app.send_ticket("ui.wallets.import_file", args.clone(), APPLY_TAG)
    };
    let s = stm(app);
    s.menu = None;
    s.error = None;
    s.refused = None;
    s.applying = Some(Applying {
        ticket,
        args,
        creating,
        label,
    });
}

/// The user's answer to rows that look like rows the book has.
fn resolve(app: &mut App, answer: Changed) {
    if st(app).applying.is_none()
        && let Some((refusal, args, label)) = stm(app).refused.take()
    {
        apply(app, refusal.answered(&args, answer), label);
    }
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    let s = st(app);
    match tag {
        TAG if s.asked.as_ref().is_some_and(|(t, _)| t.answers(app)) => matched(app, r),
        RUNS_TAG if s.runs_ticket.as_ref().is_some_and(|t| t.answers(app)) => {
            let runs = Vec::deserialize(&r.data["batches"]);
            stm(app).runs = Some(runs.unwrap_or_default());
        }
        APPLY_TAG if s.applying.as_ref().is_some_and(|a| a.ticket.answers(app)) => imported(app, r),
        _ => {}
    }
}

fn matched(app: &mut App, r: &Reply) {
    let s = stm(app);
    s.asked = None;
    // An import ends its daemon session: what was asked right behind it is asked once more.
    if r.error_detail["code"] == "daemon_exited" && !std::mem::replace(&mut s.repeated, true) {
        let plan = s.plan.clone();
        return ask(app, plan);
    }
    match (&r.error, model::Answer::deserialize(&r.data)) {
        (None, Ok(answer)) => {
            s.plan = answer.plan.clone();
            s.repeated = false;
            s.answer = Some(answer);
        }
        (error, _) => {
            // The page goes back to what the rows below were made with.
            s.plan = s.answer.as_ref().map_or(Value::Null, |a| a.plan.clone());
            s.error = Some(
                error
                    .clone()
                    .filter(|e| !e.trim().is_empty())
                    .unwrap_or_else(|| t("connections:columns.unreadable")),
            );
        }
    }
}

fn imported(app: &mut App, r: &Reply) {
    let Some(mut job) = stm(app).applying.take() else {
        return;
    };
    let on_page = app.route.path() == ROUTE;
    if let Some(error) = &r.error {
        if let Some(refusal) = Refusal::of(&r.error_detail).filter(|_| on_page) {
            stm(app).refused = Some((refusal, job.args, job.label));
        } else if on_page {
            stm(app).error = Some(error.clone());
        } else {
            let title = t("connections:columns.failed");
            app.toast(ToastTone::Error, &title, Some(error.clone()), Some(TAG));
        }
        return;
    }
    if job.creating {
        let Some(id) = r.data["wallet"]["id"].as_str() else {
            stm(app).error = Some(t("connections:columns.failed"));
            return;
        };
        job.args["wallet"] = json!(id);
        // A second try goes into the wallet that is there now.
        stm(app).target = Some(Target::Wallet(id.to_owned()));
        app.send("ui.wallets.list", Value::Null, "wallets.columns.wallets");
        job.ticket = app.send_ticket("ui.wallets.import_file", job.args.clone(), APPLY_TAG);
        job.creating = false;
        stm(app).applying = Some(job);
        return;
    }
    if let Some(journals) = r.data.get("journals") {
        maint::record_journal_step(app, journals);
    }
    let receipt = Receipt {
        counts: Counts::of(&r.data),
        left_out: Vec::deserialize(&r.data["left_out"]).unwrap_or_default(),
        label: job.label,
    };
    if on_page {
        stm(app).receipt = Some(receipt);
    } else {
        let body = crate::wallets::reimport::toast_body(&receipt.label, &r.data);
        let title = t("connections:columns.finished");
        app.toast(ToastTone::Success, &title, Some(body), Some(TAG));
    }
    if let Some(row) = stm(app).row.clone() {
        super::imports::finished(app, &row);
    }
    app.wallets.imports_done += 1;
    app.refresh_reads_only();
}

/// Back from the result to the columns. The same rows come in once, so what stayed out can be
/// settled and imported again.
fn again(app: &mut App) {
    let s = stm(app);
    s.receipt = None;
    s.show_table = Some(true);
    let plan = s.plan.clone();
    ask(app, plan);
}

/// The file and its rows stay on their page; a running import finishes without it.
pub fn leave(app: &mut App) {
    let applying = stm(app).applying.take();
    *stm(app) = State {
        applying,
        ..State::default()
    };
}

pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    if app.route.path() != ROUTE {
        return false;
    }
    if st(app).source.is_none() {
        // Forward, or a route from the last session: the file is gone.
        app.navigate("/imports");
        return true;
    }
    if let Some((_, at)) = &st(app).asked {
        let left = PATIENCE - (app.clock - at);
        if left > 0. {
            tx.wake_after(std::time::Duration::from_secs_f64(left + 0.01));
        }
    }
    false
}
