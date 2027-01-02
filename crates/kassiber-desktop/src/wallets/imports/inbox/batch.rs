//! The plan is private screen state. The daemon proposes destinations, says what it cannot
//! decide and computes effects; the user answers only what it asks ([`Choice`]). With the user's
//! go ([`State::go`]) every planned file is imported as soon as its plan is there, bound by the
//! plan's token. A refusal, a lost answer or an Undo stops the files until the user acts again.
use super::*;
use crate::app::ToastTone;
use crate::settings::prices;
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
    /// The clock resolved by the core and bound to this plan.
    pub timezone: Option<String>,
    /// Files imported only together with this one.
    #[serde(default)]
    pub export_group: Vec<usize>,
    #[serde(default)]
    pub left_out: Vec<LeftOut>,
    /// Imported rows that wait for review and count nothing yet.
    #[serde(default)]
    pub held: usize,
    /// Choices saved from this receipt. Those rows remain stored but excluded.
    #[serde(skip)]
    pub excluded: usize,
    /// A bounded list of the rows still waiting for review.
    #[serde(default)]
    pub held_rows: Vec<Held>,
    /// Rows of accounts the book has already, and the wallets they are in. They stay out.
    #[serde(default)]
    pub in_book: usize,
    #[serde(default)]
    pub in_book_wallets: Vec<String>,
    #[serde(flatten)]
    pub counts: Counts,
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
    /// The same file came in before, and this import added what was still open.
    fn follow(&mut self, before: Entry) {
        self.counts.skipped = self.counts.skipped.saturating_sub(before.counts.imported);
        self.counts.imported += before.counts.imported;
        self.counts.updated += before.counts.updated;
        self.held += before.held;
        self.excluded += before.excluded;
        self.held_rows.splice(0..0, before.held_rows);
        self.new_wallet |= before.new_wallet && self.wallet_id == before.wallet_id;
    }

    /// It only adds prices to transactions the book has.
    pub(super) fn prices(&self) -> bool {
        self.wallet_id.is_none() && !self.new_wallet
    }

    /// Nothing in it is new.
    pub(super) fn idle(&self) -> bool {
        self.counts.imported + self.counts.updated + self.held == 0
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
    files: BTreeSet<usize>,
    #[serde(default)]
    pub detail: Detail,
}

#[derive(Clone, Default, Deserialize)]
pub(super) struct Detail {
    #[serde(default)]
    pub maximum: Option<usize>,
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
    /// Only a fresh single-file drop may navigate when the plan comes back.
    pub(super) open_columns: Option<usize>,
    ticket: Ticket,
    args: Value,
}

/// One import and what takes it back.
pub(super) struct Run {
    pub undo: String,
    pub files: Vec<String>,
    /// A later drop can replace the receipt before this run is undone.
    pub created: BTreeMap<String, String>,
}

/// Whether a held row counts, on its way.
pub(super) struct Answering {
    ticket: Ticket,
    excluded: bool,
    price_book: Option<String>,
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
    FileChanged,
    BookChanged,
    LinkedFiles,
    PlanChanged,
    Conflict,
    /// No answer came: the files are read again and show what the book has.
    Lost,
    /// The book changed since: nothing more was undone. The wallets with the import runs.
    Changed(BTreeSet<String>),
    Edited {
        transaction: String,
        price: bool,
    },
    NewerImport,
    /// The import can no longer be undone here.
    Gone(BTreeSet<String>),
    UndoRetry,
}

impl Notice {
    fn for_apply(r: &Reply) -> Self {
        if lost(r, APPLY) {
            return Self::Lost;
        }
        match r.error_detail["code"].as_str() {
            Some("import_preview_stale") => match r.error_detail["details"]["cause"].as_str() {
                Some("files_changed") => Self::FileChanged,
                Some("book_changed") => Self::BookChanged,
                Some("linked_files") => Self::LinkedFiles,
                _ => Self::PlanChanged,
            },
            Some("import_changed_rows") => Self::Conflict,
            _ => Self::Refused,
        }
    }

    pub(super) fn key(&self) -> &'static str {
        match self {
            Self::Refused => "connections:inbox.refused",
            Self::FileChanged => "connections:inbox.fileChanged",
            Self::BookChanged => "connections:inbox.bookChanged",
            Self::LinkedFiles => "connections:inbox.linkedFiles",
            Self::PlanChanged => "connections:inbox.planChanged",
            Self::Conflict => "connections:inbox.checkEarlier",
            Self::Lost => "connections:inbox.lost",
            Self::Edited { price: true, .. } => "connections:detail.imports.priceEdit",
            Self::Edited { .. } => "connections:detail.imports.transactionEdit",
            Self::NewerImport => "connections:detail.imports.newerImport",
            Self::Changed(_) => "connections:inbox.undoChanged",
            Self::Gone(_) => "connections:inbox.undoGone",
            Self::UndoRetry => "connections:inbox.undoRetry",
        }
    }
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
            item.digest.clone()
        };
        let same = |i: usize| {
            let old = old.and_then(|old| digest(old, i));
            old.is_some() && old == digest(new, i)
        };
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
                let need = match d.need() {
                    Need::Review | Need::Setup => item.apart().unwrap_or_else(|| item.fallback()),
                    other => other,
                };
                return Status::Needs(need, Some(d));
            }
        }
        if let Some(need) = item.apart().filter(|_| !self.matched(item)) {
            return Status::Needs(need, None);
        }
        let asked = self.plan.as_ref();
        if self.binding(item).is_some() && !asked.is_some_and(|p| p.about.contains(&item.index)) {
            Status::Waiting
        } else {
            Status::Needs(item.fallback(), None)
        }
    }

    pub(super) fn chosen(&self, item: &Item) -> Choice {
        self.choices.get(&item.key()).cloned().unwrap_or_default()
    }

    /// The files the plan can import.
    pub(super) fn planned(&self) -> Vec<&Entry> {
        let items = self.plan.iter().flat_map(|p| &p.items);
        items
            .filter(|e| self.item(e.index).is_some_and(|i| !self.closed(i)))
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
        for entry in self.results.values().flatten() {
            total.imported += entry.counts.imported;
            total.updated += entry.counts.updated;
            total.skipped += entry.counts.skipped;
        }
        total
    }

    /// The rows that wait for the user, and where they went.
    pub(super) fn held(&self) -> Vec<(&Held, &str)> {
        let entries = self.rows().into_iter();
        let entries = entries.filter_map(|i| self.results.get(&i.key())?.as_ref());
        entries
            .flat_map(|e| e.held_rows.iter().map(|row| (row, e.label.as_str())))
            .chain(self.earlier.iter().map(|e| (&e.row, e.label.as_str())))
            .collect()
    }

    /// What the table on its way in still needs from the user.
    fn matching_asks(&self) -> Option<Need> {
        let key = self.matching.as_ref()?;
        let mut files = self.preview.iter().flat_map(|p| &p.files);
        let index = files.find(|i| i.key() == *key)?.index;
        let mut asks = self.plan.iter().flat_map(|p| &p.decisions);
        asks.find(|d| d.index == index).map(Decision::need)
    }

    /// Whether every file left was taken out by an Undo.
    pub(super) fn all_undone(&self) -> bool {
        let mut left = self.planned().into_iter().filter(|e| !e.idle());
        left.all(|e| {
            self.item(e.index)
                .is_some_and(|i| self.undone.contains(&i.key()))
        })
    }

    /// The plan on screen no longer holds; the rows keep showing it until the next one.
    pub(super) fn expire(&mut self) {
        self.planning = None;
        self.failed = None;
        if let Some(plan) = &mut self.plan {
            plan.args = Value::Null;
        }
    }

    /// Files shown as not imported wait for Import: the go for another file is not theirs.
    pub(super) fn hold(&mut self) {
        let planned = self.planned().iter().map(|e| e.index).collect();
        self.stopped.extend(self.keys(planned));
    }

    /// A whole import undone from connection details has the same effects
    /// on the live receipt as Undo here. Never start the next Undo from it.
    pub(in crate::wallets) fn reversed(&mut self, id: &str) {
        self.expire();
        self.earlier
            .retain(|entry| entry.undo.as_deref() != Some(id));
        let run = [&mut self.runs, &mut self.history_only]
            .into_iter()
            .find_map(|runs| {
                let at = runs.iter().position(|run| run.undo == id)?;
                Some(runs.remove(at))
            });
        if let Some(run) = run {
            self.undone.extend(run.files.iter().cloned());
            self.forget_wallets(&run.created);
            self.stop(run.files);
        }
    }

    /// These files need a new plan and an explicit choice before importing again.
    fn stop(&mut self, files: Vec<String>) {
        for key in files {
            self.results.remove(&key);
            self.stopped.insert(key);
        }
    }

    fn forget_wallets(&mut self, created: &BTreeMap<String, String>) {
        self.choices.retain(|_, choice| {
            let Some(label) = choice.wallet.as_ref().and_then(|id| created.get(id)) else {
                return true;
            };
            if choice.columns.is_none() && choice.label.is_none() {
                return false;
            }
            choice.wallet = Some("new".into());
            choice.label = Some(label.clone());
            true
        });
    }

    /// The wallets `files` went to, whose pages list the import runs.
    fn wallets_of<'a>(&self, files: impl Iterator<Item = &'a String>) -> BTreeSet<String> {
        let entries = files.filter_map(|k| self.results.get(k)?.as_ref());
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

    /// One time zone per exporter. A Bisq trade history and its companion
    /// also share one wallet, but only when the plan explicitly links them.
    pub(super) fn same_question(&self, index: usize) -> BTreeSet<usize> {
        let Some(item) = self.item(index) else {
            return BTreeSet::new();
        };
        match self.status(item) {
            Status::Needs(Need::Timezone, _) => self
                .rows()
                .into_iter()
                .filter(|i| {
                    i.format == item.format
                        && matches!(self.status(i), Status::Needs(Need::Timezone, _))
                })
                .map(|i| i.index)
                .collect(),
            Status::Needs(Need::Wallet, Some(d)) if item.format == "bisq_csv" => {
                let shares = |n: &usize| {
                    let Some(other) = self.item(*n).filter(|i| i.format == item.format) else {
                        return false;
                    };
                    matches!(self.status(other), Status::Needs(Need::Wallet, Some(other))
                        if other.files == d.files && other.wallets == d.wallets)
                };
                if d.files.len() == 2 && d.files.contains(&index) && d.files.iter().all(shares) {
                    d.files.clone()
                } else {
                    BTreeSet::new()
                }
            }
            _ => BTreeSet::new(),
        }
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
    let mut rows = inbox.rows();
    rows.retain(|i| !inbox.closed(i));
    if let Some(table) = &inbox.matching {
        // The user's go is for this one, and nothing else waits for it.
        rows.retain(|i| i.key() == *table);
    }
    for item in rows {
        let Some(digest) = inbox.binding(item) else {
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
        if let Some(columns) = &chosen.columns {
            choice["columns"] = columns.clone();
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
    if st.planning.is_some() || st.failed.is_some() || st.plan.as_ref().is_some_and(Plan::current) {
        return false;
    }
    let Some(args) = args(app) else { return false };
    let ticket = app.send_ticket(PLAN, args.clone(), PLAN_TAG);
    app.wallets.imports.inbox.planning = Some(Asked {
        ticket,
        args,
        open_columns: None,
    });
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
    linked.extend(st.same_question(index));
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
    app.wallets.imports.inbox.applying_book = prices::online_book(app);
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
    if active(app) && !st.working() && !st.runs.is_empty() {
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
    let uncertain = lost(r, UNDO);
    if uncertain || r.error.is_none() {
        // A replaced receipt can still have questions from this run. After
        // a lost reply only the live queue can say which rows still exist.
        let before = st.earlier.len();
        st.earlier.retain(|e| e.undo.as_ref() != Some(&run.undo));
        st.earlier_overflow |= uncertain && st.earlier.len() != before;
    }
    if uncertain {
        // The session lost all undo tokens. Only this run may have been
        // removed. Earlier imports never received an undo request.
        st.undoing = false;
        st.notice = Some(Notice::Lost);
        st.history_only.append(&mut st.runs);
        // Keep destination IDs for the core to check. A previous explicit
        // "new" request must not bypass that check on retry.
        for key in &run.files {
            let entry = st.results.get(key).and_then(Option::as_ref);
            st.earlier_overflow |= entry.is_some_and(|e| e.held > 0);
            if let Some(choice) = st.choices.get_mut(key)
                && choice.wallet.as_deref() == Some("new")
            {
                choice.wallet = entry.and_then(|e| e.wallet_id.clone());
            }
        }
        st.stop(run.files);
        return look_again(app);
    }
    if r.error.is_some() {
        // Refused as a whole: these files are in the book as before.
        st.undoing = false;
        if r.error_detail["details"]["cause"] == "changed_since" {
            let details = &r.error_detail["details"];
            st.notice = Some(if let Some(id) = details["transaction_id"].as_str() {
                Notice::Edited {
                    transaction: id.to_owned(),
                    price: details["blocker"] == "price_edit",
                }
            } else if details["blocker"] == "newer_import" {
                Notice::NewerImport
            } else {
                Notice::Changed(st.wallets_of(run.files.iter()))
            });
            st.runs.push(run);
        } else if r.error_detail["code"] == "inbox_undo_unavailable"
            && r.error_detail["details"]["cause"] == "expired"
        {
            st.runs.push(run);
            let files = st.runs.iter().flat_map(|run| &run.files);
            st.notice = Some(Notice::Gone(st.wallets_of(files)));
            st.history_only.append(&mut st.runs);
        } else {
            st.runs.push(run);
            st.notice = Some(Notice::UndoRetry);
        }
        renew(app);
        request(app);
        return;
    }
    for key in &run.files {
        st.undone.insert(key.clone());
    }
    st.forget_wallets(&run.created);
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

/// The user's answer about a held row: it stays out for good, or it counts. Beside the row it may
/// repeat, counting means both are real.
pub(super) fn settle(app: &mut App, row: &str, counts: bool) {
    let st = &app.wallets.imports.inbox;
    let on_review = app.route.path() == "/review" && free(app);
    if !(active(app) || on_review)
        || moved(app)
        || st.working()
        || st.answering.iter().any(|a| a.row == row)
    {
        return;
    }
    let mut args =
        json!({"transaction":row,"excluded":!counts,"expected_scope":app.expected_scope()});
    let Some((held, _)) = st.held().into_iter().find(|(h, _)| h.transaction_id == row) else {
        return;
    };
    if counts && held.other.is_some() {
        args["keep_other"] = json!(true);
    }
    // Several rows are answered in a row, and each answer finds its own.
    let price_book = if counts {
        prices::online_book(app)
    } else {
        None
    };
    let (_, ticket) = app.send_independent(SETTLE, args, SETTLE_TAG);
    let st = &mut app.wallets.imports.inbox;
    st.notice = None;
    st.answering.push(Answering {
        ticket,
        excluded: !counts,
        price_book,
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
    record_answer(st, &done.row, done.excluded);
    if r.data["set_aside"].is_string() {
        // Two rows of one movement never count twice, and the user learns which way it went.
        app.toast(
            ToastTone::Info,
            &t("connections:inbox.setAside"),
            None,
            Some("inbox-settle"),
        );
    }
    prices::after_import(app, done.price_book);
    app.refresh_reads();
}

fn record_answer(st: &mut State, row: &str, excluded: bool) {
    st.earlier.retain(|e| e.row.transaction_id != row);
    for entry in st.results.values_mut().flatten() {
        let before = entry.held_rows.len();
        entry.held_rows.retain(|h| h.transaction_id != row);
        let answered = before - entry.held_rows.len();
        entry.held = entry.held.saturating_sub(answered);
        if excluded {
            entry.excluded += answered;
        }
    }
}

fn reviewed_elsewhere(app: &mut App, r: &Reply) {
    if r.error.is_some() || moved(app) {
        return;
    }
    let record = match r.kind.as_str() {
        "ui.wallets.delete" => {
            let wallet = &r.data["wallet"];
            if wallet["deleted"] == true
                && let Some(id) = wallet["id"].as_str().filter(|id| !id.is_empty())
            {
                // Deletion also removes unlisted rows. Retire the questions
                // without recording a decision or changing the import totals.
                let st = &mut app.wallets.imports.inbox;
                st.earlier.retain(|e| e.wallet_id.as_deref() != Some(id));
                for entry in st.results.values_mut().flatten() {
                    if entry.wallet_id.as_deref() == Some(id) {
                        entry.held_rows.clear();
                        entry.held = 0;
                    }
                }
            }
            return;
        }
        SETTLE => &r.data,
        "ui.transactions.history.revert" => {
            let tx = &r.data["transaction"];
            // An answer retires its receipt action. If history reopens the
            // question, use the book's queue instead of replaying old choices.
            if tx["review_status"] == "review"
                && r.data["reverted_fields"]
                    .as_array()
                    .is_some_and(|fields| fields.iter().any(|f| f == "review_status"))
                && tx["tags"]
                    .as_array()
                    .is_some_and(|tags| tags.iter().any(|tag| tag["code"] == "import-review"))
            {
                app.wallets.imports.inbox.earlier_overflow = true;
            }
            tx
        }
        _ => return,
    };
    // Clearing the review note on an unconfirmed transaction returns null.
    // Missing fields and ordinary edits to a row still in review leave it alone.
    if record
        .get("review_status")
        .is_some_and(|s| s == "completed" || s.is_null())
        && let Some(id) = record["transaction_id"].as_str()
        && let Some(excluded) = record["excluded"].as_bool()
    {
        record_answer(&mut app.wallets.imports.inbox, id, excluded);
    }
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
    for run in st.runs.iter_mut().chain(&mut st.history_only) {
        if let Some(label) = run.created.get_mut(&done.wallet) {
            label.clone_from(&done.label);
        }
    }
    for (key, entry) in &mut st.results {
        let Some(entry) = entry else { continue };
        if entry.wallet_id.as_ref() == Some(&done.wallet) {
            entry.label.clone_from(&done.label);
            // Only Undo removes the wallet and turns this into a new destination.
            let choice = st.choices.entry(key.clone()).or_default();
            choice.wallet = Some(done.wallet.clone());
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
        _ => {
            reviewed_elsewhere(app, r);
            return false;
        }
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
        st.matching = None;
        return;
    }
    if st.cut_off(r) {
        request(app);
        return;
    }
    let open_columns = asked.open_columns.filter(|_| may_go(app));
    let plan = checked_plan(app, r, asked.args);
    let st = &mut app.wallets.imports.inbox;
    match (plan, st.before.take()) {
        (Some(plan), _) => {
            // A local time may have stopped the first scan before the first bad number.
            // Only the new plan for the same file can enable its correction action.
            if let Some(preview) = &mut st.preview
                && let Some(files) = r.data["files"].as_array()
            {
                for item in &mut preview.files {
                    if item.reason == "choose_timezone" && plan.about.contains(&item.index) {
                        item.can_repair =
                            files.get(item.index.saturating_sub(1)).is_some_and(|file| {
                                file["index"] == item.index
                                    && file["format"] == item.format
                                    && file["digest"].as_str() == item.digest.as_deref()
                                    && file["can_repair"] == true
                            });
                    }
                }
            }
            st.plan = Some(plan);
            if let Some(index) = open_columns
                && let Some(item) = st.item(index)
                && matches!(st.status(item), Status::Needs(Need::Columns, Some(_)))
            {
                st.go = None;
                return open_file(app, index);
            }
            if let Some(asks) = st.matching_asks() {
                // Its page asks. Nothing was stored.
                st.go = None;
                st.matching = None;
                st.expire();
                if asks == Need::Wallet {
                    return columns::choose_wallet(app);
                }
                return columns::asked(app, asks == Need::Overlap);
            }
            if st.go.is_some() {
                proceed(app);
            }
            let st = &app.wallets.imports.inbox;
            if st.matching.is_some() && st.applying.is_none() {
                unmatched(app, None);
            }
        }
        (None, Some(before)) => {
            st.go = None;
            st.choices = before;
            if st.matching.is_some() {
                return unmatched(app, r.error.clone());
            }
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
            st.failed = Some(st.current_selection());
        }
    }
}

/// A matched table could not be imported: its page says so.
pub(super) fn unmatched(app: &mut App, error: Option<String>) {
    let st = &mut app.wallets.imports.inbox;
    st.go = None;
    st.matching = None;
    st.expire();
    columns::refused(app, error);
}

fn applied(app: &mut App, r: &Reply) {
    let visible = active(app);
    let matching = app.wallets.imports.inbox.matching.clone();
    if matching.is_some() && app.route.path() == columns::ROUTE {
        // Whatever became of it, the list shows it.
        app.navigate("/imports");
    }
    let st = &mut app.wallets.imports.inbox;
    st.applying = None;
    let book = st.applying_book.take();
    if r.error.is_some() || r.kind != APPLY {
        let notice = Notice::for_apply(r);
        // The write may have committed. A rescan cannot recreate its held rows.
        st.earlier_overflow |= notice == Notice::Lost;
        let words = notice.key();
        st.notice = Some(notice);
        // What the book holds now decides. Nothing goes again by itself.
        let mut files = st.keys(st.selected().into_iter().collect());
        // What an earlier import of a table brought is in the book as before.
        files.retain(|key| !st.results.contains_key(key));
        st.stop(files);
        st.matching = None;
        if !visible {
            app.toast(ToastTone::Error, &t(words), None, Some("inbox-batch"));
        }
        return look_again(app);
    }
    let answers = r.data["items"].as_array().map_or(&[][..], Vec::as_slice);
    let mut files = Vec::new();
    let mut created = BTreeMap::new();
    // All of an import or nothing: every file it was sent for is done.
    for index in st.selected() {
        let Some(key) = st.item(index).map(Item::key) else {
            continue;
        };
        let mut plans = st.plan.iter().flat_map(|p| &p.items);
        let known = plans.find(|e| e.index == index).cloned();
        // A planned new wallet can join an existing one during confirmation.
        // Only the confirmed destination can grant the rename action.
        let answer = answers.iter().find(|i| i["index"] == index);
        let mut entry = answer.and_then(|i| Entry::deserialize(i).ok()).or(known);
        if let Some(entry) = &mut entry {
            if entry.new_wallet
                && let Some(id) = &entry.wallet_id
            {
                created.insert(id.clone(), entry.label.clone());
            }
            if matching.as_ref() == Some(&key)
                && let Some(Some(before)) = st.results.get(&key)
            {
                entry.follow(before.clone());
            }
        }
        st.undone.remove(&key);
        st.results.insert(key.clone(), entry);
        files.push(key);
    }
    if let Some(undo) = r.data["undo"].as_str() {
        st.runs.push(Run {
            undo: undo.to_owned(),
            files,
            created,
        });
    } else if let Some(run) = st.runs.last_mut() {
        // It brought nothing, so it goes with the one before it.
        run.files.extend(files);
    }
    if matching.is_some() {
        st.matching = None;
        st.opened = matching;
    }
    st.behind = maint::journal_step_needs_attention(&r.data["journals"]);
    st.reviewing = matches!(st.held().len(), 1..=3);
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
    if answers.iter().any(|entry| {
        ["imported", "updated"]
            .iter()
            .any(|k| entry[*k].as_u64().unwrap_or(0) > 0)
    }) {
        prices::after_import(app, book);
    }
    app.refresh_reads_only();
    request(app);
}
