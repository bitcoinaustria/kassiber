//! The plan is private screen state. The daemon proposes destinations, says what it cannot
//! decide and computes effects; the user answers only what it asks ([`Choice`]). With the user's
//! go ([`State::go`]) every planned file is imported as soon as its plan is there, bound by the
//! plan's token. A refusal, a lost answer or an Undo stops the files until the user acts again.
use super::*;
use crate::app::ToastTone;
use crate::shell::maint;

const PLAN: &str = "ui.wallets.inbox_plan";
const APPLY: &str = "ui.wallets.inbox_apply";
const UNDO: &str = "ui.wallets.inbox_undo";
const RENAME: &str = "ui.wallets.update";
const SETTLE: &str = "ui.transactions.metadata.update";
const SETTLE_TAG: &str = "wallets.inbox.settle";
const PLAN_TAG: &str = "wallets.inbox.plan";
const APPLY_TAG: &str = "wallets.inbox.apply";
const UNDO_TAG: &str = "wallets.inbox.undo";
const RENAME_TAG: &str = "wallets.inbox.rename";

#[derive(Clone, Deserialize)]
pub(super) struct Entry {
    pub index: usize,
    format: String,
    pub label: String,
    #[serde(default)]
    pub wallet_id: Option<String>,
    pub new_wallet: bool,
    pub save_sync_path: bool,
    /// Its wallet stopped reading its saved file: a refresh would book rows twice.
    #[serde(default)]
    pub sync_stopped: bool,
    /// Files imported only together with this one.
    #[serde(default)]
    pub export_group: Vec<usize>,
    #[serde(default)]
    pub left_out: Vec<LeftOut>,
    /// Imported rows that wait for review and count nothing yet.
    #[serde(default)]
    pub held: usize,
    /// Those rows, up to a limit, once they are in the book.
    #[serde(default)]
    pub held_rows: Vec<Held>,
    /// Rows of accounts the book has already, and the wallets they are in. They stay out.
    #[serde(default)]
    pub in_book: usize,
    #[serde(default)]
    pub in_book_wallets: Vec<String>,
    #[serde(flatten)]
    pub counts: Counts,
    /// The same contents were imported before from this page.
    #[serde(skip)]
    again: bool,
}

/// A row that is in the book but does not count until the user says so.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub(super) struct Held {
    pub transaction_id: String,
    pub date: String,
    pub direction: String,
    pub amount: Value,
    pub asset: String,
    pub reason: String,
    /// What it may be a repeat of.
    pub other: Option<Other>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub(super) struct Other {
    pub label: String,
    pub date: String,
    pub amount: Value,
    pub asset: String,
}

impl Entry {
    /// It only adds prices to transactions the book has.
    pub(super) fn prices(&self) -> bool {
        self.wallet_id.is_none() && !self.new_wallet
    }

    /// Nothing in it is new.
    pub(super) fn idle(&self) -> bool {
        let updated = if self.again { 0 } else { self.counts.updated };
        self.counts.imported + updated + self.held == 0
    }

    fn same_wallet(&self, other: &Self) -> bool {
        self.wallet_id == other.wallet_id
            && self.new_wallet == other.new_wallet
            && self.label == other.label
            && !self.prices()
    }
}

/// Rows the reader knowingly does not book.
#[derive(Clone, Deserialize)]
pub(super) struct LeftOut {
    pub reason: String,
    pub count: usize,
}

#[derive(Clone, Default, Deserialize)]
pub(super) struct Counts {
    pub imported: usize,
    pub updated: usize,
    pub skipped: usize,
}

#[derive(Clone, Deserialize)]
pub(super) struct Wallet {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub format_match: bool,
}

#[derive(Clone, Deserialize)]
pub(super) struct Decision {
    pub index: usize,
    need: String,
    /// The likely wallets, best first.
    #[serde(default)]
    pub wallets: Vec<String>,
    #[serde(default)]
    pub detail: Detail,
}

#[derive(Clone, Default, Deserialize)]
pub(super) struct Detail {
    #[serde(default)]
    pub row: Option<usize>,
    #[serde(default)]
    pub reason: String,
}

impl Decision {
    fn need(&self) -> Need {
        match self.need.as_str() {
            "wallet" => Need::Wallet,
            "timezone" => Need::Timezone,
            "overlap" => Need::Overlap,
            "columns" => Need::Columns,
            "rows" => Need::Rows,
            "review" if self.detail.reason == "companion" => Need::Companion,
            "review" => Need::Review,
            _ => Need::Setup,
        }
    }
}

#[derive(Deserialize)]
pub(super) struct Plan {
    token: String,
    pub items: Vec<Entry>,
    /// Where a file may go. Absent: this core takes no choices.
    #[serde(default)]
    pub wallets: Option<Vec<Wallet>>,
    #[serde(default)]
    pub decisions: Vec<Decision>,
    #[serde(skip)]
    args: Value,
    /// The files it was asked about.
    #[serde(skip)]
    about: BTreeSet<usize>,
}

/// A plan on its way, and the exact request it answers.
pub(super) struct Asked {
    ticket: Ticket,
    args: Value,
}

/// One import and what takes it back.
pub(super) struct Run {
    pub undo: String,
    pub files: Vec<String>,
    /// It brought something the user can see.
    pub brought: bool,
}

/// Whether a held row counts, on its way.
pub(super) struct Answering {
    ticket: Ticket,
    pub row: String,
}

/// A new wallet's name on its way.
pub(super) struct Renaming {
    ticket: Ticket,
    wallet: String,
    label: String,
}

/// Why the last import or Undo did not go through.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum Notice {
    /// The import was refused as a whole.
    Refused,
    /// No answer came: the files are read again and show what the book has.
    Lost,
    /// The book changed since: nothing more was undone. The wallets with the import runs.
    Changed(BTreeSet<String>),
    /// The import can no longer be undone here.
    Gone(BTreeSet<String>),
}

/// What a row shows about its file.
pub(super) enum Status<'a> {
    /// Imported, with what it brought unless a setup of its own did it.
    Done(Option<&'a Entry>),
    Planned(&'a Entry),
    Needs(Need, Option<&'a Decision>),
    Waiting,
}

impl Plan {
    /// A plan that still says something about its files but can no longer be confirmed.
    pub(super) fn current(&self) -> bool {
        !self.args.is_null()
    }

    /// Stands for an answered plan in a snapshot.
    pub(super) fn scene(&mut self, scope: Value) {
        self.about = (1..=super::list::PAGE).collect();
        self.args = json!({"expected_scope": scope});
    }

    /// Files were added: rows keep what they show until the new plan is here.
    pub(super) fn keep(&mut self, old: Option<&Preview>, new: &Preview) {
        let digest = |p: &Preview, i: usize| {
            let item = p.files.iter().find(|f| f.index == i)?;
            item.binding().map(str::to_owned)
        };
        let same = |i: usize| old.is_some_and(|old| digest(old, i) == digest(new, i));
        self.items.retain(|e| same(e.index));
        self.decisions.retain(|d| same(d.index));
        self.about.retain(|i| same(*i));
        self.args = Value::Null;
    }
}

impl State {
    pub(super) fn status(&self, item: &Item) -> Status<'_> {
        if let Some(result) = self.results.get(&item.key()) {
            return Status::Done(result.as_ref());
        }
        if let Some(plan) = &self.plan {
            if let Some(entry) = plan.items.iter().find(|e| e.index == item.index) {
                return Status::Planned(entry);
            }
            if let Some(d) = plan.decisions.iter().find(|d| d.index == item.index) {
                return Status::Needs(d.need(), Some(d));
            }
        }
        if let Some(need) = item.apart() {
            return Status::Needs(need, None);
        }
        let asked = self.plan.as_ref();
        if item.binding().is_some() && !asked.is_some_and(|p| p.about.contains(&item.index)) {
            Status::Waiting
        } else {
            Status::Needs(Need::Setup, None)
        }
    }

    pub(super) fn chosen(&self, item: &Item) -> Choice {
        self.choices.get(&item.key()).cloned().unwrap_or_default()
    }

    /// The files the plan can import.
    pub(super) fn planned(&self) -> Vec<&Entry> {
        let items = self.plan.iter().flat_map(|p| &p.items);
        items
            .filter(|e| self.item(e.index).is_some_and(|i| !self.done(i)))
            .collect()
    }

    /// Those a go imports: all but the stopped files and what is linked to one.
    fn selected(&self) -> Vec<usize> {
        let stopped = |i: usize| {
            let item = self.item(i);
            item.is_some_and(|i| self.stopped.contains(&i.key()))
        };
        let planned = self.planned().into_iter();
        let mut selected: Vec<_> = planned
            .filter(|e| !self.linked(e.index).into_iter().any(stopped))
            .map(|e| e.index)
            .collect();
        selected.sort_unstable();
        selected
    }

    /// Planned files with something to add that nothing imports by itself any more.
    pub(super) fn left(&self) -> usize {
        self.planned().iter().filter(|e| !e.idle()).count()
    }

    /// What the files of this list brought.
    pub(super) fn total(&self) -> Counts {
        let mut total = Counts::default();
        for entry in self.results.values().flatten().filter(|e| !e.idle()) {
            total.imported += entry.counts.imported;
            total.updated += entry.counts.updated;
        }
        total
    }

    /// The rows that wait for the user, and where they went.
    pub(super) fn held(&self) -> Vec<(&Held, &str)> {
        let entries = self.rows().into_iter();
        let entries = entries.filter_map(|i| self.results.get(&i.key())?.as_ref());
        entries
            .flat_map(|e| e.held_rows.iter().map(|row| (row, e.label.as_str())))
            .collect()
    }

    /// Whether there is anything to take back.
    pub(super) fn undoable(&self) -> bool {
        self.runs.iter().any(|run| run.brought)
    }

    /// Whether every file left was taken out by an Undo.
    pub(super) fn all_undone(&self) -> bool {
        let mut left = self.planned().into_iter().filter(|e| !e.idle());
        left.all(|e| {
            self.item(e.index)
                .is_some_and(|i| self.undone.contains(&i.key()))
        })
    }

    /// The same contents bring nothing a second time, whatever the import touched up.
    fn mark(&self, entry: &mut Entry) {
        let known = |i: &Item| self.known.contains(&i.key());
        entry.again = entry.counts.imported == 0 && self.item(entry.index).is_some_and(known);
    }

    /// The plan on screen no longer holds; the rows keep showing it until the next one.
    pub(super) fn expire(&mut self) {
        self.planning = None;
        self.failed = false;
        if let Some(plan) = &mut self.plan {
            plan.args = Value::Null;
        }
    }

    /// Files shown as not imported wait for Import: the go for another file is not theirs.
    pub(super) fn hold(&mut self) {
        let planned = self.planned().iter().map(|e| e.index).collect();
        self.stopped.extend(self.keys(planned));
    }

    /// `files` are not in the book: they stay in the list and wait for the user.
    fn stop(&mut self, files: Vec<String>) {
        for key in files {
            if let Some(Some(entry)) = self.results.remove(&key)
                && entry.new_wallet
                && entry.wallet_id.is_some()
            {
                // The wallet this import made is gone, and with it any choice of it.
                self.choices.retain(|_, c| c.wallet != entry.wallet_id);
            }
            self.stopped.insert(key);
        }
    }

    /// The wallets `files` went to, whose pages list the import runs.
    fn wallets_of(&self, files: &[String]) -> BTreeSet<String> {
        let entries = files.iter().filter_map(|k| self.results.get(k)?.as_ref());
        entries.filter_map(|e| e.wallet_id.clone()).collect()
    }

    /// The files imported together with this one: they fill one wallet, or one leaves out what
    /// another brings.
    fn linked(&self, index: usize) -> BTreeSet<usize> {
        let items = self.plan.iter().flat_map(|p| &p.items);
        let group = items
            .filter(|e| e.index == index)
            .flat_map(|e| e.export_group.iter().copied());
        group.chain([index]).collect()
    }

    /// The files that ask for the same time zone: a program's exports are written on one computer.
    pub(super) fn same_zone(&self, index: usize) -> BTreeSet<usize> {
        let asks = |i: &&Item| matches!(self.status(i), Status::Needs(Need::Timezone, _));
        let Some(item) = self.item(index).filter(asks) else {
            return BTreeSet::new();
        };
        let rows = self.rows().into_iter().filter(asks);
        rows.filter(|i| i.format == item.format)
            .map(|i| i.index)
            .collect()
    }

    /// Those of them that share its wallet, so a choice is for all of them.
    fn together(&self, index: usize) -> BTreeSet<usize> {
        let entry = |i: usize| {
            let mut items = self.plan.iter().flat_map(|p| &p.items);
            items.find(|e| e.index == i)
        };
        let mut all = self.linked(index);
        all.retain(|i| {
            *i == index
                || matches!((entry(index), entry(*i)), (Some(a), Some(b)) if a.same_wallet(b))
        });
        all
    }

    fn keys(&self, files: BTreeSet<usize>) -> Vec<String> {
        let items = files.into_iter().filter_map(|i| self.item(i));
        items.map(Item::key).collect()
    }
}

fn args(app: &App) -> Option<Value> {
    let inbox = &app.wallets.imports.inbox;
    if !active(app) || inbox.busy() || inbox.paths.is_empty() {
        return None;
    }
    let (mut files, mut choices) = (Vec::new(), Vec::new());
    for item in inbox.rows().into_iter().filter(|i| !inbox.done(i)) {
        let Some(digest) = item.binding() else {
            continue;
        };
        files.push(json!({"index":item.index,"digest":digest}));
        let chosen = inbox.chosen(item);
        if chosen == Choice::default() {
            continue;
        }
        let mut choice = json!({"index":item.index});
        for (key, value) in [
            ("wallet", &chosen.wallet),
            ("label", &chosen.label),
            ("timezone", &chosen.timezone),
        ] {
            if let Some(value) = value {
                choice[key] = json!(value);
            }
        }
        if chosen.overlap {
            choice["overlap"] = json!("import");
        }
        if chosen.skip_rows {
            choice["rows"] = json!("skip");
        }
        choices.push(choice);
    }
    files.sort_by_key(|f| f["index"].as_u64());
    choices.sort_by_key(|c| c["index"].as_u64());
    if files.is_empty() {
        return None;
    }
    let mut args = json!({"paths":inbox.paths,"files":files,"expected_scope":app.expected_scope()});
    if !choices.is_empty() {
        args["choices"] = json!(choices);
    }
    Some(args)
}

/// Asks for the plan when there is none for the list as it is now.
pub(super) fn request(app: &mut App) -> bool {
    let st = &app.wallets.imports.inbox;
    if st.planning.is_some() || st.failed || st.plan.as_ref().is_some_and(Plan::current) {
        return false;
    }
    let Some(args) = args(app) else { return false };
    let ticket = app.send_ticket(PLAN, args.clone(), PLAN_TAG);
    app.wallets.imports.inbox.planning = Some(Asked { ticket, args });
    true
}

pub(super) fn renew(app: &mut App) {
    app.wallets.imports.inbox.expire();
}

/// The plan is for another book.
pub(super) fn moved(app: &App) -> bool {
    let plan = app.wallets.imports.inbox.plan.as_ref();
    plan.is_some_and(|p| p.current() && p.args["expected_scope"] != app.expected_scope())
}

/// Changes a file's choice (and that of the files in the same wallet) and asks again. An answer
/// to its question is the user's go; a stopped file waits for Import again.
pub(super) fn choose(app: &mut App, index: usize, change: impl Fn(&mut Choice)) {
    let scope = app.expected_scope();
    let st = &app.wallets.imports.inbox;
    if !active(app) || st.working() {
        return;
    }
    let Some(item) = st.item(index).filter(|i| !st.done(i)) else {
        return;
    };
    let answer = st.asks(item);
    let mut linked = st.together(index);
    linked.extend(st.same_zone(index));
    let linked = st.keys(linked);
    let st = &mut app.wallets.imports.inbox;
    let before = st.choices.clone();
    for key in &linked {
        change(st.choices.entry(key.clone()).or_default());
    }
    if answer {
        st.hold();
        st.stopped.retain(|key| !linked.contains(key));
        st.go = Some(scope);
    } else if st.choices == before {
        return;
    }
    st.before = Some(before);
    renew(app);
    request(app);
}

/// Whether the user's go still stands: for this book, with the page in view.
pub(super) fn may_go(app: &App) -> bool {
    let go = app.wallets.imports.inbox.go.as_ref();
    active(app) && go.is_some_and(|scope| *scope == app.expected_scope())
}

/// Imports what the plan holds if the user's go still stands. It takes the go either way.
fn proceed(app: &mut App) {
    let may = may_go(app);
    let st = &mut app.wallets.imports.inbox;
    st.go = None;
    if !may || st.busy() || st.planning.is_some() || moved(app) {
        return;
    }
    let st = &app.wallets.imports.inbox;
    let selected = st.selected();
    let Some(plan) = st.plan.as_ref().filter(|p| p.current()) else {
        return;
    };
    if selected.is_empty() {
        return;
    }
    let mut req = plan.args.clone();
    req["selected"] = json!(selected);
    req["token"] = json!(plan.token);
    req["confirm"] = json!(true);
    let ticket = app.send_ticket(APPLY, req, APPLY_TAG);
    // Consume on dispatch. A refusal or lost response always needs a new plan and a new go.
    renew(app);
    let st = &mut app.wallets.imports.inbox;
    st.notice = None;
    st.applying = Some(ticket);
}

/// Import (again): the user's go for every file in the list.
pub(super) fn go(app: &mut App) {
    if !active(app) || app.wallets.imports.inbox.working() {
        return;
    }
    let scope = app.expected_scope();
    let st = &mut app.wallets.imports.inbox;
    st.stopped.clear();
    st.go = Some(scope);
    if st.planning.is_none() && st.plan.as_ref().is_some_and(Plan::current) {
        proceed(app);
    } else if app.wallets.imports.inbox.planning.is_none() && !request(app) {
        app.wallets.imports.inbox.go = None;
    }
}

/// Takes back everything this list imported.
pub(super) fn undo(app: &mut App) {
    let st = &app.wallets.imports.inbox;
    if active(app) && !st.working() && st.undoable() {
        app.wallets.imports.inbox.undoing = true;
        take_back(app);
    }
}

/// Undoes the newest import.
fn take_back(app: &mut App) {
    let scope = app.expected_scope();
    let Some(run) = app.wallets.imports.inbox.runs.last() else {
        return;
    };
    let args = json!({"undo":run.undo,"expected_scope":scope,"confirm":true});
    let ticket = app.send_ticket(UNDO, args, UNDO_TAG);
    renew(app);
    let st = &mut app.wallets.imports.inbox;
    st.notice = None;
    st.applying = Some(ticket);
}

fn undone(app: &mut App, r: &Reply) {
    let visible = active(app);
    let st = &mut app.wallets.imports.inbox;
    st.applying = None;
    let Some(run) = st.runs.pop() else { return };
    if lost(r, UNDO) {
        // The daemon forgot every id with its session.
        st.undoing = false;
        st.notice = Some(Notice::Lost);
        let mut files = run.files;
        files.extend(st.runs.drain(..).flat_map(|run| run.files));
        st.stop(files);
        return look_again(app);
    }
    if r.error.is_some() {
        // Refused as a whole: these files are in the book as before.
        st.undoing = false;
        if r.error_detail["details"]["cause"] == "changed_since" {
            st.notice = Some(Notice::Changed(st.wallets_of(&run.files)));
            st.runs.push(run);
        } else {
            let mut files = run.files;
            files.extend(st.runs.drain(..).flat_map(|run| run.files));
            st.notice = Some(Notice::Gone(st.wallets_of(&files)));
        }
        renew(app);
        request(app);
        return;
    }
    for key in &run.files {
        st.known.remove(key);
        st.undone.insert(key.clone());
    }
    st.stop(run.files);
    st.behind = maint::journal_step_needs_attention(&r.data["journals"]);
    let more = !st.runs.is_empty();
    if let Some(journals) = r.data.get("journals") {
        maint::record_journal_step(app, journals);
    }
    app.refresh_reads_only();
    if more && visible {
        return take_back(app);
    }
    app.wallets.imports.inbox.undoing = false;
    renew(app);
    request(app);
}

/// Whether a write's answer never came: it may be in the book or not.
fn lost(r: &Reply, kind: &str) -> bool {
    let code = r.error_detail["code"].as_str();
    match &r.error {
        None => r.kind != kind,
        Some(_) => code.is_some_and(|code| code.starts_with("daemon_")),
    }
}

/// After an answer that leaves the book's state open: read the files again and show what the
/// book has. Nothing is written.
fn look_again(app: &mut App) {
    app.wallets.imports.inbox.plan = None;
    app.refresh_reads_only();
    super::again(app);
}

/// The user's answer about a held row: it counts, or stays out for good.
pub(super) fn settle(app: &mut App, row: &str, counts: bool) {
    let st = &app.wallets.imports.inbox;
    if !active(app) || st.working() || st.answering.iter().any(|a| a.row == row) {
        return;
    }
    let args = json!({"transaction":row,"excluded":!counts,"expected_scope":app.expected_scope()});
    // Several rows are answered in a row, and each answer finds its own.
    let (_, ticket) = app.send_independent(SETTLE, args, SETTLE_TAG);
    let st = &mut app.wallets.imports.inbox;
    st.notice = None;
    st.answering.push(Answering {
        ticket,
        row: row.to_owned(),
    });
}

fn settled(app: &mut App, r: &Reply) {
    let answering = &app.wallets.imports.inbox.answering;
    let Some(at) = answering.iter().position(|a| a.ticket.answers(app)) else {
        return;
    };
    let st = &mut app.wallets.imports.inbox;
    let done = st.answering.remove(at);
    if let Some(error) = &r.error {
        return app.toast(
            ToastTone::Error,
            &t("connections:inbox.settleFailed"),
            Some(error.clone()),
            Some("inbox-settle"),
        );
    }
    for entry in st.results.values_mut().flatten() {
        let before = entry.held_rows.len();
        entry.held_rows.retain(|h| h.transaction_id != done.row);
        entry.held = entry.held.saturating_sub(before - entry.held_rows.len());
    }
    app.refresh_reads();
}

/// Names a wallet this list created.
pub(super) fn rename(app: &mut App, index: usize, label: &str) {
    let st = &app.wallets.imports.inbox;
    let Some(entry) = st
        .item(index)
        .and_then(|i| st.results.get(&i.key())?.as_ref())
    else {
        return;
    };
    let Some(wallet) = entry.wallet_id.clone().filter(|_| entry.new_wallet) else {
        return;
    };
    if !active(app) || st.working() || st.renaming.is_some() || entry.label == label {
        return;
    }
    let args = json!({"wallet":wallet,"label":label,"expected_wallet_id":wallet,
        "expected_scope":app.expected_scope()});
    let ticket = app.send_ticket(RENAME, args, RENAME_TAG);
    app.wallets.imports.inbox.renaming = Some(Renaming {
        ticket,
        wallet,
        label: label.to_owned(),
    });
}

fn renamed(app: &mut App, r: &Reply) {
    let st = &mut app.wallets.imports.inbox;
    let Some(done) = st.renaming.take() else {
        return;
    };
    if let Some(error) = &r.error {
        return app.toast(
            ToastTone::Error,
            &t("connections:inbox.renameFailed"),
            Some(error.clone()),
            Some("inbox-rename"),
        );
    }
    for (key, entry) in &mut st.results {
        let Some(entry) = entry else { continue };
        if entry.wallet_id.as_ref() == Some(&done.wallet) {
            entry.label.clone_from(&done.label);
            // The name also holds when the files are imported again after an Undo.
            let choice = st.choices.entry(key.clone()).or_default();
            choice.wallet = Some("new".into());
            choice.label = Some(done.label.clone());
        }
    }
    app.refresh_reads_only();
    renew(app);
    request(app);
}

fn checked_plan(app: &App, r: &Reply, args: Value) -> Option<Plan> {
    if r.kind != PLAN || r.error.is_some() || args["expected_scope"] != app.expected_scope() {
        return None;
    }
    let mut plan = Plan::deserialize(&r.data).ok()?;
    if plan.token.is_empty() && !plan.items.is_empty() {
        return None;
    }
    let inbox = &app.wallets.imports.inbox;
    let sent: BTreeSet<_> = args["files"]
        .as_array()?
        .iter()
        .filter_map(|f| usize::try_from(f["index"].as_u64()?).ok())
        .collect();
    let mut seen = BTreeSet::new();
    for entry in &plan.items {
        let original = inbox.item(entry.index)?;
        if !sent.contains(&entry.index)
            || !seen.insert(entry.index)
            || entry.format != original.format
            || entry.label.trim().is_empty()
            || (!entry.export_group.is_empty() && !entry.export_group.contains(&entry.index))
        {
            return None;
        }
        // Linked files are confirmed as one, whichever wallets they fill.
        for index in &entry.export_group {
            let other = plan.items.iter().find(|e| e.index == *index)?;
            if other.export_group != entry.export_group || other.save_sync_path {
                return None;
            }
        }
    }
    for entry in &mut plan.items {
        inbox.mark(entry);
    }
    plan.args = args;
    plan.about = sent;
    Some(plan)
}

pub(super) fn reply(app: &mut App, tag: &str, r: &Reply) -> bool {
    let st = &app.wallets.imports.inbox;
    let writes = st.applying.as_ref().is_some_and(|t| t.answers(app));
    match tag {
        PLAN_TAG if st.planning.as_ref().is_some_and(|p| p.ticket.answers(app)) => {
            planned(app, r);
        }
        APPLY_TAG if writes => applied(app, r),
        UNDO_TAG if writes => undone(app, r),
        RENAME_TAG if st.renaming.as_ref().is_some_and(|n| n.ticket.answers(app)) => {
            renamed(app, r);
        }
        SETTLE_TAG => settled(app, r),
        _ => return false,
    }
    true
}

fn planned(app: &mut App, r: &Reply) {
    let visible = active(app);
    let st = &mut app.wallets.imports.inbox;
    let Some(asked) = st.planning.take() else {
        return;
    };
    // Hidden or covered meanwhile: `poll` asks again once the page is back, without the go.
    if !visible {
        st.go = None;
        return;
    }
    if st.cut_off(r) {
        request(app);
        return;
    }
    let plan = checked_plan(app, r, asked.args);
    let st = &mut app.wallets.imports.inbox;
    match (plan, st.before.take()) {
        (Some(plan), _) => {
            st.plan = Some(plan);
            if st.go.is_some() {
                proceed(app);
            }
        }
        (None, Some(before)) => {
            st.go = None;
            st.choices = before;
            app.toast(
                ToastTone::Error,
                &t("connections:inbox.choiceRefused"),
                None,
                Some("inbox-choice"),
            );
            request(app);
        }
        (None, None) => {
            st.go = None;
            st.failed = true;
        }
    }
}

fn applied(app: &mut App, r: &Reply) {
    let visible = active(app);
    let st = &mut app.wallets.imports.inbox;
    st.applying = None;
    if r.error.is_some() || r.kind != APPLY {
        let (notice, words) = if lost(r, APPLY) {
            (Notice::Lost, "connections:inbox.lost")
        } else {
            (Notice::Refused, "connections:inbox.refused")
        };
        st.notice = Some(notice);
        // What the book holds now decides. Nothing goes again by itself.
        let files = st.selected().into_iter().collect();
        st.stop(st.keys(files));
        if !visible {
            app.toast(ToastTone::Error, &t(words), None, Some("inbox-batch"));
        }
        return look_again(app);
    }
    let answers = r.data["items"].as_array().map_or(&[][..], Vec::as_slice);
    let mut files = Vec::new();
    // All of an import or nothing: every file it was sent for is done.
    for index in st.selected() {
        let Some(key) = st.item(index).map(Item::key) else {
            continue;
        };
        let mut plans = st.plan.iter().flat_map(|p| &p.items);
        let known = plans.find(|e| e.index == index).cloned();
        let new = known.as_ref().is_some_and(|e| e.new_wallet);
        let answer = answers.iter().find(|i| i["index"] == index);
        let mut entry = answer.and_then(|i| Entry::deserialize(i).ok()).or(known);
        if let Some(entry) = &mut entry {
            entry.new_wallet |= new;
            st.mark(entry);
        }
        st.undone.remove(&key);
        st.known.insert(key.clone());
        st.results.insert(key.clone(), entry);
        files.push(key);
    }
    if let Some(undo) = r.data["undo"].as_str() {
        let entries = files.iter().filter_map(|key| st.results.get(key)?.as_ref());
        let brought = entries.into_iter().any(|e| !e.idle());
        st.runs.push(Run {
            brought,
            undo: undo.to_owned(),
            files,
        });
    }
    st.behind = maint::journal_step_needs_attention(&r.data["journals"]);
    if let Some(journals) = r.data.get("journals") {
        maint::record_journal_step(app, journals);
    }
    if !visible {
        app.toast(
            ToastTone::Success,
            &t("connections:inbox.finished"),
            None,
            Some("inbox-batch"),
        );
    }
    app.wallets.imports_done += 1;
    app.refresh_reads_only();
    request(app);
}
