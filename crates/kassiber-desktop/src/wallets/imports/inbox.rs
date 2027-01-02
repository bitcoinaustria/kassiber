//! Smart Import: one screen that imports by itself. Dropped or chosen files are read locally
//! (`ui.wallets.inbox_preview`), planned and imported at once (`batch`), and every file is one row
//! (`list`) that says what it brought and where, or the one thing it still needs.
//!
//! The book is written only on the user's go (`State::go`): dropping or choosing files, answering
//! a file's question, or pressing Import. One go is one import, for the book it was given in, and
//! it ends with the page, a dialog over it or privacy mode.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rune::{FileDialogOptions, Tx};
use serde::Deserialize;
use serde_json::{Value, json};

use super::sources::available;
use crate::app::{App, Reply, Ticket};
use crate::i18n::t;
use crate::wallets::add::{self, meta::meta};
use crate::wallets::columns;

mod batch;
mod list;
mod scenes;
mod statement;
mod summary;
#[cfg(test)]
mod tests;

pub(super) use list::{dropping, view};
pub(crate) use list::{dropping_on_list, review_card, review_overflow};
pub(super) use scenes::*;

const KIND: &str = "ui.wallets.inbox_preview";
const TAG: &str = "wallets.inbox.preview";

struct Earlier {
    row: batch::Held,
    wallet_id: Option<String>,
    label: String,
    // The receipt can disappear while its import can still be undone.
    undo: Option<String>,
}

#[derive(Default)]
pub(super) struct State {
    picker: Option<Arc<()>>,
    /// The suggestion shown for this import, never applied on its own.
    local_zone: std::sync::OnceLock<String>,
    ticket: Option<Reading>,
    paths: Vec<String>,
    // Direct picker selections only. A scan index may instead name a nested
    // file in a directory, so never use it to index the picker paths.
    documents: Arc<Vec<PathBuf>>,
    preview: Option<Preview>,
    plan: Option<batch::Plan>,
    planning: Option<batch::Asked>,
    /// The user's go for the next plan: the book it was given in. Importing takes it.
    go: Option<Value>,
    /// What the user decided, by file ([`Item::key`]). It outlives the import, for after an Undo.
    choices: BTreeMap<String, Choice>,
    /// The choices before the last change, taken back when the daemon refuses it.
    before: Option<BTreeMap<String, Choice>>,
    /// What each imported file brought. None: it went through a setup of its own.
    results: BTreeMap<String, Option<batch::Entry>>,
    /// Outstanding decisions from replaced receipts, independent of file keys.
    earlier: Vec<Earlier>,
    /// Consult the live queue for overflow, lost import or Undo replies, or reopened questions.
    earlier_overflow: bool,
    /// Files of an import that was refused or undone: they wait for the user.
    stopped: BTreeSet<String>,
    /// Those of them an Undo took out of the book.
    undone: BTreeSet<String>,
    /// The rows held for review are unfolded under the headline.
    reviewing: bool,
    /// Every file left out is named, however many.
    all_named: bool,
    /// Include receipts for files that need no decision.
    receipts: bool,
    /// The table imported from its column page, by digest: that page waits for how it went.
    matching: Option<String>,
    /// Tables whose columns were matched, by digest, and their names.
    tables: BTreeMap<String, String>,
    /// Answers about held rows on their way.
    answering: Vec<batch::Answering>,
    /// The imports of this list that can be taken back, oldest first.
    runs: Vec<batch::Run>,
    /// Expired quick Undo receipts still identify files and questions for history Undo.
    history_only: Vec<batch::Run>,
    /// An import or its undo on its way: the answer still counts after leaving.
    applying: Option<Ticket>,
    /// Book that dispatched the import. Its receipt cannot authorize another book.
    applying_book: Option<String>,
    /// The user pressed Undo: every run goes, newest first.
    undoing: bool,
    renaming: Option<batch::Renaming>,
    notice: Option<batch::Notice>,
    /// The journals did not follow the last import.
    behind: bool,
    statement: Option<statement::Form>,
    menu: Option<list::Menu>,
    edit: Option<list::Edit>,
    /// The file whose row is opened.
    opened: Option<String>,
    shown: usize,
    /// Empty paths mean the picker failed before making a selection.
    failed: Option<Selection>,
    hover: bool,
    /// A request the daemon's exit cut off was sent again.
    repeated: bool,
    /// The Add wallet dialog is over the page: what it does can change the plan.
    away: bool,
}

/// A preview on its way.
struct Reading {
    ticket: Ticket,
    selection: Selection,
    table: Option<Table>,
}

/// Keep a failed drop separate from the preview still on screen.
#[derive(Default)]
struct Selection {
    paths: Vec<String>,
    /// It takes the place of a finished list.
    fresh: bool,
    /// Files of the list that were dropped once more: they are looked at once more.
    again: Vec<String>,
    /// Only a direct drop can open a column preview automatically.
    direct: bool,
}

impl State {
    fn current_selection(&self) -> Selection {
        Selection {
            paths: self.paths.clone(),
            ..Selection::default()
        }
    }
}

/// A table with its columns matched on their own page, to be imported as a file of the drop.
pub(crate) struct Table {
    pub digest: String,
    pub name: String,
    pub rows: usize,
    /// Where it is, unless Smart Import found it in a folder.
    pub path: Option<String>,
    pub plan: Value,
    /// A wallet's id, `new` with a name, or the provider's automatic routing.
    pub wallet: Option<String>,
    pub label: Option<String>,
    /// The rows the book has with other values stay as they are; the others are added.
    pub overlap: bool,
}

/// One file's own settings, as the plan takes them. Absent: Kassiber proposes.
#[derive(Clone, Default, PartialEq)]
struct Choice {
    /// A wallet id, or `new`.
    wallet: Option<String>,
    label: Option<String>,
    timezone: Option<String>,
    /// The user wants this file too, although another one covers it.
    overlap: bool,
    /// Rows that cannot be read stay out.
    skip_rows: bool,
    /// How the columns of a table read.
    columns: Option<Value>,
}

#[derive(Deserialize)]
struct Preview {
    files: Vec<Item>,
    truncated: bool,
}

#[derive(Deserialize)]
struct Item {
    index: usize,
    #[serde(default)]
    name: Option<String>,
    format: String,
    status: String,
    reason: String,
    #[serde(default)]
    detail: batch::Detail,
    duplicate_of: Option<usize>,
    suggested_source: Option<usize>,
    #[serde(default)]
    suggested_sources: Vec<usize>,
    rows: Option<usize>,
    coverage: Option<Coverage>,
    digest: Option<String>,
    /// Rows that cannot be read may stay out: no other row depends on them.
    #[serde(default)]
    can_skip: bool,
    #[serde(default)]
    can_repair: bool,
    #[serde(default)]
    overlaps: Vec<Overlap>,
}

#[derive(Deserialize)]
struct Coverage {
    first_date: String,
    last_date: String,
}

#[derive(Deserialize)]
struct Overlap {
    index: usize,
    conflicts: usize,
}

/// The one thing a file still needs from the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Need {
    Wallet,
    Timezone,
    Overlap,
    Columns,
    Rows,
    /// An export that needs another file from the same provider.
    Companion,
    Review,
    /// A wallet or label file with its own setup.
    Setup,
}

fn active(app: &App) -> bool {
    let path = app.route.path();
    // A table's own page imports it with the same code.
    let matching = app.wallets.imports.inbox.matching.is_some() && path == columns::ROUTE;
    (path == "/imports" || matching) && free(app)
}

/// Nothing is over the page and nothing is hidden.
fn free(app: &App) -> bool {
    !app.locked
        && !app.switching()
        && app.wallets.detail.rollback.is_none()
        && !app.ov.add_open
        && !add::submitting(app)
        && !app.shell.settings_open
        && !app.prefs.hide_sensitive()
}

impl State {
    fn busy(&self) -> bool {
        self.picker.is_some() || self.ticket.is_some() || self.applying.is_some()
    }

    /// From the user's go to its result: more files and answers wait for it.
    pub(super) fn working(&self) -> bool {
        self.busy() || self.go.is_some()
    }

    fn item(&self, index: usize) -> Option<&Item> {
        let files = &self.preview.as_ref()?.files;
        files.iter().find(|i| i.index == index)
    }

    /// The files in the list: those with a question first.
    fn rows(&self) -> Vec<&Item> {
        let files = self.preview.iter().flat_map(|p| &p.files);
        let mut rows: Vec<_> = files.filter(|i| i.candidate()).collect();
        rows.sort_by_key(|i| !self.asks(i));
        rows
    }

    /// The file that asks this shared question.
    fn question_from(&self, item: &Item) -> Option<&Item> {
        let same = self.same_question(item.index);
        let first = self.item(*same.first()?)?;
        (first.index != item.index).then_some(first)
    }

    /// Questions the user has to answer.
    fn questions(&self) -> usize {
        let rows = self.rows().into_iter();
        rows.filter(|i| {
            matches!(self.status(i), batch::Status::Needs(need, _) if !i.blocked(need))
                && self.question_from(i).is_none()
        })
        .count()
    }

    fn asks(&self, item: &Item) -> bool {
        matches!(self.status(item), batch::Status::Needs(..))
    }

    fn done(&self, item: &Item) -> bool {
        self.results.contains_key(&item.key())
    }

    /// Done, and not on its way in once more.
    fn closed(&self, item: &Item) -> bool {
        self.done(item) && self.matching != Some(item.key())
    }

    /// Whether the list has the file with this digest.
    fn has(&self, digest: &str) -> bool {
        let mut files = self.preview.iter().flat_map(|p| &p.files);
        files.any(|i| i.digest.as_deref() == Some(digest))
    }

    /// Whether the file is read as a table with matched columns.
    fn matched(&self, item: &Item) -> bool {
        let choice = self.choices.get(&item.key());
        choice.is_some_and(|c| c.columns.is_some())
    }

    /// The digest that binds a file the plan can take.
    fn binding<'a>(&self, item: &'a Item) -> Option<&'a str> {
        if self.matched(item) {
            item.digest.as_deref()
        } else {
            item.binding()
        }
    }

    /// A matched table is one, whatever the preview took the file for.
    fn adopt(&mut self) {
        for item in self.preview.iter_mut().flat_map(|p| &mut p.files) {
            if item.status == "duplicate" {
                continue;
            }
            // A file the preview could not read has a name only.
            let mut tables = self.tables.iter();
            let table = tables.find(|(digest, name)| match &item.digest {
                Some(own) => own == *digest,
                None => item.name.as_ref() == Some(*name),
            });
            if let Some((digest, _)) = table {
                item.digest = Some(digest.clone());
                item.format = "generic_ledger".into();
                item.status = "needs_input".into();
                item.reason = "map_columns".into();
            }
        }
    }

    /// Files that can still be imported or set up.
    fn open(&self) -> bool {
        self.rows().iter().any(|i| !self.done(i))
    }

    fn keep_questions(&mut self, key: &str, entry: batch::Entry) {
        let undo = self
            .history_only
            .iter()
            .chain(&self.runs)
            .rev()
            .find(|run| run.files.iter().any(|file| file == key))
            .map(|run| run.undo.clone());
        // Keep one receipt's worth of individual actions across drops. Further
        // transactions remain available in the book's live review queue.
        let take = entry
            .held_rows
            .len()
            .min(50_usize.saturating_sub(self.earlier.len()));
        self.earlier_overflow |= entry.held > take;
        self.earlier
            .extend(entry.held_rows.into_iter().take(take).map(|row| Earlier {
                row,
                wallet_id: entry.wallet_id.clone(),
                label: entry.label.clone(),
                undo: undo.clone(),
            }));
    }

    /// Replace the file list without losing pending reviews or their replies.
    fn clear_files(&mut self) {
        for (key, entry) in std::mem::take(&mut self.results) {
            if let Some(entry) = entry {
                self.keep_questions(&key, entry);
            }
        }
        *self = Self {
            earlier: std::mem::take(&mut self.earlier),
            earlier_overflow: self.earlier_overflow,
            answering: std::mem::take(&mut self.answering),
            ..Self::default()
        };
    }

    /// Whether the daemon went away before it answered this request, for the first time in a row.
    /// An import ends its session, so what is asked right behind it is asked once more.
    fn cut_off(&mut self, r: &Reply) -> bool {
        let exited = r.error_detail["code"] == "daemon_exited";
        let again = exited && !self.repeated;
        self.repeated = exited;
        again
    }

    pub(super) fn pause(&mut self) {
        self.go = None;
        self.ticket = None;
        if self.applying.is_none() {
            self.matching = None;
        }
        self.expire();
    }

    /// Another page came up: the go and everything still being read or asked end. An import on
    /// its way, what was imported and what waits for the user stay for coming back.
    pub(super) fn leave(&mut self) {
        let writes = self.applying.is_some() && self.statement.is_none();
        let old = std::mem::take(self);
        if !writes && old.results.is_empty() && old.stopped.is_empty() && old.runs.is_empty() {
            self.applying = old.applying;
            self.earlier = old.earlier;
            self.earlier_overflow = old.earlier_overflow;
            self.answering = old.answering;
            return;
        }
        *self = State {
            paths: old.paths,
            documents: old.documents,
            preview: old.preview,
            plan: old.plan,
            choices: old.choices,
            results: old.results,
            earlier: old.earlier,
            earlier_overflow: old.earlier_overflow,
            stopped: old.stopped,
            undone: old.undone,
            reviewing: old.reviewing,
            answering: old.answering,
            matching: old.matching.filter(|_| old.applying.is_some()),
            tables: old.tables,
            runs: old.runs,
            history_only: old.history_only,
            statement: old.statement.filter(|_| old.applying.is_some()),
            applying: old.applying,
            applying_book: old.applying_book,
            undoing: old.undoing,
            renaming: old.renaming,
            notice: old.notice,
            behind: old.behind,
            shown: old.shown,
            ..State::default()
        };
        self.expire();
    }
}

/// Escape: stops an edit, the file dialog's answer, a read or an import not sent yet.
pub(super) fn dismiss(app: &mut App) -> bool {
    let st = &mut app.wallets.imports.inbox;
    if app.route.path() != "/imports" {
        return false;
    }
    let go = st.go.take().is_some();
    st.edit.take().is_some() | st.picker.take().is_some() | st.ticket.take().is_some() | go
}

/// Dropped or chosen files, the user's go for them. They join a list that still waits for the
/// user and take the place of a finished one.
fn inspect(app: &mut App, paths: &[PathBuf]) {
    if !active(app) || app.wallets.imports.inbox.working() || paths.is_empty() {
        return;
    }
    // Never use lossy conversion for a path. It could name another file.
    let paths = paths
        .iter()
        .map(|p| p.to_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>();
    let scope = app.expected_scope();
    let st = &mut app.wallets.imports.inbox;
    let Some(paths) = paths else {
        st.failed = Some(Selection::default());
        return;
    };
    let fresh = !st.open();
    let mut all = if fresh { Vec::new() } else { st.paths.clone() };
    // A stopped file goes only when it was dropped again itself, or the whole list was.
    let whole = all.iter().all(|p| paths.contains(p));
    let again: Vec<_> = st
        .rows()
        .into_iter()
        .filter(|i| whole || own_path(st, i).is_some_and(|p| paths.contains(p)))
        .map(Item::key)
        .collect();
    st.hold();
    for path in paths {
        if !all.contains(&path) {
            all.push(path);
        }
    }
    st.go = Some(scope);
    read(
        app,
        Selection {
            paths: all,
            fresh,
            again,
            direct: true,
        },
        None,
    );
}

/// Imports a table whose columns were matched: a file of the list, or a drop of its own. It goes
/// the way of every other file. False when nothing can be imported now.
pub(crate) fn import_table(app: &mut App, table: Table) -> bool {
    let on_page = matches!(app.route.path(), "/imports" | columns::ROUTE);
    if !on_page || !free(app) || app.wallets.imports.inbox.working() {
        return false;
    }
    let st = &mut app.wallets.imports.inbox;
    let mut paths = st.paths.clone();
    paths.extend(table.path.clone().filter(|p| !st.paths.contains(p)));
    if paths.is_empty() {
        return false;
    }
    if !st.has(&table.digest)
        && !st.open()
        && let Some(path) = &table.path
    {
        // The daemon read it as a table, also where the preview would not.
        st.clear_files();
        st.paths.push(path.clone());
        st.preview = Some(Preview {
            files: vec![Item::table(&table)],
            truncated: false,
        });
    }
    st.matching = Some(table.digest.clone());
    if st.has(&table.digest) {
        take(app, table);
    } else {
        read(
            app,
            Selection {
                paths,
                ..Selection::default()
            },
            Some(table),
        );
    }
    true
}

/// The user's go for a matched table that is in the list.
fn take(app: &mut App, table: Table) {
    let scope = app.expected_scope();
    let st = &mut app.wallets.imports.inbox;
    st.hold();
    let repair = table.plan["repair"].is_string();
    if !repair {
        st.tables.insert(table.digest.clone(), table.name);
        st.adopt();
    }
    st.stopped.remove(&table.digest);
    st.before = Some(st.choices.clone());
    let choice = Choice {
        wallet: table.wallet,
        label: table.label,
        overlap: table.overlap,
        columns: Some(table.plan),
        ..Choice::default()
    };
    st.choices.insert(table.digest, choice);
    st.go = Some(scope);
    batch::renew(app);
    if !batch::request(app) {
        batch::unmatched(app, None);
    }
}

/// Whether a table is on its way in from its column page.
pub(crate) fn importing_table(app: &App) -> bool {
    let st = &app.wallets.imports.inbox;
    st.matching.is_some() && st.working()
}

fn read(app: &mut App, selection: Selection, table: Option<Table>) {
    let ticket = app.send_ticket(KIND, json!({"paths": selection.paths}), TAG);
    let st = &mut app.wallets.imports.inbox;
    st.failed = None;
    st.ticket = Some(Reading {
        ticket,
        selection,
        table,
    });
    st.planning = None;
    st.menu = None;
    st.edit = None;
}

/// Reads the same selection again, without a go.
fn again(app: &mut App) {
    let st = &app.wallets.imports.inbox;
    if active(app) && !st.working() && !st.paths.is_empty() {
        read(app, st.current_selection(), None);
    }
}

/// Try again applies to the failed selection. A row's own reread action
/// always applies to the files shown on screen.
fn retry(app: &mut App) {
    if active(app)
        && !app.wallets.imports.inbox.working()
        && let Some(selection) = app.wallets.imports.inbox.failed.take()
    {
        reread(app, selection);
    }
}

fn reread(app: &mut App, selection: Selection) {
    if !active(app) || app.wallets.imports.inbox.working() || selection.paths.is_empty() {
        return;
    }
    let scope = app.expected_scope();
    let st = &mut app.wallets.imports.inbox;
    st.hold();
    st.go = Some(scope);
    read(app, selection, None);
}

enum Pick {
    Files,
    Folder,
    /// Explicit column matching is preview-only, even for a recognizable export.
    Table(Option<String>),
}

fn picked(
    app: &mut App,
    token: Arc<()>,
    scope: Value,
    mode: Pick,
    selection: rune::FileDialogFilesResult,
) {
    let st = &mut app.wallets.imports.inbox;
    if !st.picker.as_ref().is_some_and(|p| Arc::ptr_eq(p, &token)) {
        return;
    }
    st.picker = None;
    if !active(app) || scope != app.expected_scope() {
        return;
    }
    match (mode, selection) {
        (Pick::Table(wallet), Ok(Some(paths))) => {
            let [path] = paths.as_slice() else { return };
            let Some(path) = path.to_str() else {
                app.wallets.imports.inbox.failed = Some(Selection::default());
                return;
            };
            columns::open(app, columns::Source::File(path.to_owned()), wallet);
        }
        (_, Ok(Some(paths))) => inspect(app, &paths),
        (_, Ok(None)) => (),
        (_, Err(_)) => app.wallets.imports.inbox.failed = Some(Selection::default()),
    }
}

pub(crate) fn picking(app: &App) -> bool {
    app.wallets.imports.inbox.picker.is_some()
}

/// Explicit file actions open the system picker on Smart Import. Cancelling leaves
/// the page ready for a folder or a drop.
pub(crate) fn pick_files(app: &mut App, tx: &mut Tx) {
    if free(app) {
        app.navigate("/imports");
        pick(app, tx, false);
    }
}

pub(super) fn pick(app: &mut App, tx: &mut Tx, folder: bool) {
    choose(app, tx, if folder { Pick::Folder } else { Pick::Files });
}

/// Come here only after closing the source picker, so the system chooser
/// and the column page never share the screen with a connection dialog.
pub(crate) fn pick_table(app: &mut App, tx: &mut Tx, wallet: Option<String>) {
    choose(app, tx, Pick::Table(wallet));
}

fn choose(app: &mut App, tx: &mut Tx, mode: Pick) {
    if !free(app)
        || app.wallets.imports.inbox.working()
        || app.wallets.imports.inbox.statement.is_some()
    {
        return;
    }
    if matches!(mode, Pick::Table(_)) {
        app.navigate("/imports");
    }
    if !active(app) {
        return;
    }
    let scope = app.expected_scope();
    let token = Arc::new(());
    app.wallets.imports.inbox.picker = Some(token.clone());
    let opts = FileDialogOptions {
        title: t(match mode {
            Pick::Folder => "connections:inbox.folder",
            Pick::Files => "connections:inbox.files",
            Pick::Table(_) => "connections:catalog.sources.generic-ledger.title",
        }),
        ..Default::default()
    };
    let folder = matches!(mode, Pick::Folder);
    let multiple = matches!(mode, Pick::Files);
    let accept = move |a: &mut App, answer, _: &mut Tx| picked(a, token, scope, mode, answer);
    if multiple {
        return tx.open_files(opts, accept);
    }
    let one = move |a: &mut App, answer: rune::FileDialogResult, tx: &mut Tx| {
        accept(a, answer.map(|one| one.map(|p| vec![p])), tx)
    };
    if folder {
        tx.open_folder(opts, one);
    } else {
        let opts = opts.filter(
            t("connections:catalog.formats.csvTsvExcel"),
            &["csv", "tsv", "xlsx"],
        );
        tx.open_file(opts, one);
    }
}

impl Item {
    /// What the preview says of a table that has none.
    fn table(table: &Table) -> Self {
        Self {
            detail: batch::Detail::default(),
            index: 1,
            name: Some(table.name.clone()),
            format: "generic_ledger".into(),
            status: "needs_input".into(),
            reason: "map_columns".into(),
            duplicate_of: None,
            suggested_source: None,
            suggested_sources: Vec::new(),
            rows: Some(table.rows),
            coverage: None,
            digest: Some(table.digest.clone()),
            can_skip: false,
            can_repair: false,
            overlaps: Vec::new(),
        }
    }

    /// What the user's choices about this file are kept under: its contents, else its place.
    fn key(&self) -> String {
        match self.digest.as_deref().filter(|d| !d.is_empty()) {
            Some(digest) if self.status != "duplicate" => digest.to_owned(),
            _ => format!("#{}", self.index),
        }
    }

    fn candidate(&self) -> bool {
        matches!(self.status.as_str(), "ready" | "needs_input") && self.format != "document"
    }

    fn statement(&self) -> bool {
        matches!(self.format.as_str(), "bank_csv" | "camt053")
    }

    /// A table without a provider belongs to Smart Import's column page,
    /// even if the plan only says "review" or offers no action.
    fn generic_table(&self) -> bool {
        matches!(self.format.as_str(), "generic_ledger" | "csv" | "unknown")
    }

    fn correctable(&self) -> bool {
        self.can_repair && self.digest.is_some()
    }
    /// Only these files have a separate wallet or label workflow.
    fn own_setup(&self) -> bool {
        matches!(
            self.format.as_str(),
            "sparrow_wallet" | "bip329" | "wasabi_bundle"
        )
    }

    fn fallback(&self) -> Need {
        if self.generic_table() {
            Need::Columns
        } else if self.own_setup() {
            Need::Setup
        } else if self.statement() || self.format == "wallet_export" {
            Need::Review
        } else {
            Need::Rows
        }
    }

    /// The digest that binds a file the plan can take.
    fn binding(&self) -> Option<&str> {
        self.digest
            .as_deref()
            .filter(|d| !d.is_empty() && self.candidate() && self.apart().is_none())
    }

    /// What a file needs that never joins the plan.
    fn apart(&self) -> Option<Need> {
        if self.status != "needs_input" {
            return None;
        }
        match self.reason.as_str() {
            _ if self.statement() => Some(Need::Review),
            "wallet_export" | "match_labels" => Some(Need::Review),
            "own_wallet_file" => Some(Need::Setup),
            "map_columns" if self.format != "generic_ledger" => Some(Need::Columns),
            _ => None,
        }
    }
}

/// The previewed file for the daemon to read again. No path is shown or kept
/// anywhere else.
fn selection(app: &App, index: usize) -> Option<Value> {
    let inbox = &app.wallets.imports.inbox;
    if !active(app) || inbox.working() {
        return None;
    }
    let digest = inbox.item(index)?.digest.as_deref()?;
    (!digest.is_empty()).then(|| json!({"paths":inbox.paths,"index":index,"digest":digest}))
}

/// The path of a file chosen by itself: its name is in the selection once. A file found in a
/// folder has none here; the daemon finds it again from the selection.
fn own_path<'a>(st: &'a State, item: &Item) -> Option<&'a String> {
    let name = item.name.as_deref()?;
    let files = &st.preview.as_ref()?.files;
    let mut named = st
        .paths
        .iter()
        .filter(|p| Path::new(p).file_name().and_then(|n| n.to_str()) == Some(name));
    let only = files
        .iter()
        .filter(|f| f.name.as_deref() == Some(name))
        .count()
        == 1;
    let path = named.next().filter(|_| only)?;
    named.next().is_none().then_some(path)
}

/// Only known, specialized sources can open a connection setup. Tables stay
/// in Smart Import, including when a file came from a folder.
fn open_file(app: &mut App, index: usize) {
    let st = &app.wallets.imports.inbox;
    let Some(item) = st
        .item(index)
        .filter(|i| i.candidate() && active(app) && !st.working())
    else {
        return;
    };
    let (key, format) = (item.key(), item.format.clone());
    let selection = selection(app, index);
    if item.statement() {
        if selection.is_some() {
            app.wallets.imports.inbox.statement = Some(statement::Form::new(index));
        }
        return;
    }
    if format == "wallet_export" {
        if let Some(selection) = selection {
            add::open_inbox_export(app, selection, key);
        }
        return;
    }
    // Sparrow's own file is never opened: its descriptor is pasted.
    let path = own_path(st, item).filter(|_| format != "sparrow_wallet");
    let name = item.name.clone();
    let chosen = st.chosen(item);
    let mut matched = chosen
        .columns
        .clone()
        .or_else(|| item.correctable().then(|| json!({"repair":item.digest})));
    if let (Some(plan), Some(zone)) = (&mut matched, chosen.timezone)
        && plan["repair"].is_string()
    {
        plan["timezone"] = json!(zone);
    }
    if item.generic_table()
        || item.correctable()
        || matched.is_some()
        || matches!(st.status(item), batch::Status::Needs(Need::Columns, _))
    {
        let source = match (path, name, selection) {
            (Some(path), ..) => columns::Source::File(path.clone()),
            (None, Some(name), Some(selection)) => columns::Source::Inbox { name, selection },
            _ => return,
        };
        // More of an imported table goes where the rest of it went.
        let result = st.results.get(&key).and_then(Option::as_ref);
        let went = result.and_then(|e| e.wallet_id.clone());
        let to = went.map_or((chosen.wallet, chosen.label), |id| (Some(id), None));
        return columns::open_row(app, source, matched, to);
    }
    if !item.own_setup() {
        return;
    }
    let file = match (path, name, selection) {
        _ if format == "sparrow_wallet" => None,
        // A label file shown by its full path must still match the bytes
        // reviewed in the inbox, including when submitting after preview.
        (Some(path), _, Some(selection)) if format == "bip329" => Some(add::InboxFile {
            key,
            shown: path.clone(),
            selection: Some(selection),
        }),
        (Some(_), _, None) if format == "bip329" => return,
        (Some(path), ..) => Some(add::InboxFile {
            key,
            shown: path.clone(),
            selection: None,
        }),
        (None, Some(name), Some(selection)) => Some(add::InboxFile {
            key,
            shown: name,
            selection: Some(selection),
        }),
        _ => None,
    };
    if let Some(src) = source(app, &format) {
        add::open_inbox_file(app, src.id, file);
    }
}

/// A setup opened from this list imported its file.
pub(crate) fn finished(app: &mut App, key: &str) {
    let st = &mut app.wallets.imports.inbox;
    if st.preview.is_some() {
        st.results.insert(key.to_owned(), None);
        batch::renew(app);
    }
}

/// The plan follows what it depends on: files just read, a choice, privacy mode turned off, a
/// setup that changed the book. True when it asked for a new one. A go that lost its page, its
/// book or its privacy ends here, so nothing is imported once they are back.
pub(super) fn poll(app: &mut App) -> bool {
    if app.wallets.imports.inbox.go.is_some() && !batch::may_go(app) {
        app.wallets.imports.inbox.go = None;
        app.wallets.imports.inbox.matching = None;
    }
    if app.route.path() != "/imports" || app.wallets.imports.inbox.preview.is_none() {
        return false;
    }
    let over = app.ov.add_open || add::submitting(app);
    let away = std::mem::replace(&mut app.wallets.imports.inbox.away, over);
    if (away && !over) || batch::moved(app) {
        batch::renew(app);
    }
    batch::request(app)
}

pub(super) fn reply(app: &mut App, tag: &str, r: &Reply) {
    if batch::reply(app, tag, r) || statement::reply(app, tag, r) || tag != TAG {
        return;
    }
    let st = &app.wallets.imports.inbox;
    if !st.ticket.as_ref().is_some_and(|t| t.ticket.answers(app)) {
        return;
    }
    let visible = active(app);
    let may_go = batch::may_go(app);
    let st = &mut app.wallets.imports.inbox;
    let Some(Reading {
        selection, table, ..
    }) = st.ticket.take()
    else {
        return;
    };
    if !visible {
        st.go = None;
        st.matching = None;
        return;
    }
    if st.cut_off(r) {
        return read(app, selection, table);
    }
    let preview = (r.error.is_none() && r.kind == KIND)
        .then(|| Preview::deserialize(&r.data).ok())
        .flatten();
    // What was there before stays when the new selection cannot be read.
    let Some(preview) = preview else {
        st.go = None;
        if table.is_some() {
            batch::unmatched(app, r.error.clone());
        } else {
            st.failed = Some(Selection {
                direct: false,
                ..selection
            });
        }
        return;
    };
    let Selection {
        paths,
        fresh,
        again,
        direct,
    } = selection;
    if fresh {
        let go = st.go.take();
        st.clear_files();
        st.go = go;
    } else if let Some(plan) = &mut st.plan {
        plan.keep(st.preview.as_ref(), &preview);
    }
    // Release only explicit redrops, and only after the new preview succeeded.
    for key in &again {
        st.stopped.remove(key);
    }
    let previous = st.preview.replace(preview);
    if let Some(table) = &table {
        st.tables.insert(table.digest.clone(), table.name.clone());
    }
    st.adopt();
    // Inherited files may have changed contents or moved within a folder
    // listing. The preview exposes only basenames, so keep ambiguous matches
    // stopped together. Never transfer a destination or mapping by name.
    let stopped_names: BTreeSet<_> = previous
        .iter()
        .flat_map(|p| &p.files)
        .filter(|item| st.stopped.contains(&item.key()))
        .map(|item| &item.name)
        .collect();
    for item in st.preview.iter().flat_map(|p| &p.files) {
        if stopped_names.contains(&item.name) {
            st.stopped.insert(item.key());
        }
    }
    // A rescan reads inherited paths too. After adopting mapped tables,
    // move questions off any receipt the new list can no longer display.
    let present: BTreeSet<_> = st
        .preview
        .iter()
        .flat_map(|p| &p.files)
        .filter(|i| i.candidate())
        .map(Item::key)
        .collect();
    let mut replaced: BTreeSet<_> = again.into_iter().collect();
    for (key, entry) in &st.results {
        if entry.as_ref().is_some_and(|e| e.held > 0) && !present.contains(key) {
            replaced.insert(key.clone());
        }
    }
    for key in replaced {
        let Some(Some(entry)) = st.results.remove(&key) else {
            continue;
        };
        if entry.held == 0 {
            continue;
        }
        if present.contains(&key) {
            st.results.insert(key, Some(entry));
        } else {
            st.keep_questions(&key, entry);
        }
    }
    // Resolve only direct, unambiguous picks. Never offer wallet material
    // or an inferred path inside a scanned folder to the document viewer.
    st.paths = paths;
    st.documents = Arc::new(
        st.preview
            .iter()
            .flat_map(|p| &p.files)
            .filter(|item| {
                matches!(item.status.as_str(), "ready" | "needs_input")
                    && !matches!(item.format.as_str(), "wallet_export" | "sparrow_wallet")
                    && item
                        .name
                        .as_deref()
                        .is_some_and(crate::assistant::previewable)
            })
            .filter_map(|item| own_path(st, item))
            .map(PathBuf::from)
            .collect(),
    );
    if st.rows().is_empty() {
        st.paths.clear();
    }
    if let Some(table) = table {
        return if st.has(&table.digest) {
            take(app, table);
        } else {
            batch::unmatched(app, None);
        };
    }
    // A single, directly chosen table can go straight to its read-only
    // preview. Never navigate on a retry, a folder scan or a mixed drop.
    if direct
        && fresh
        && may_go
        && let Some(preview) = &st.preview
        && !preview.truncated
        && let [item] = preview.files.as_slice()
        && item.candidate()
        && item.reason == "map_columns"
        && item.digest.as_deref().is_some_and(|d| !d.is_empty())
        && st.paths.len() == 1
        && own_path(st, item).is_some()
    {
        let index = item.index;
        if item.binding().is_some() && batch::request(app) {
            // Let the book recognize a previously confirmed table first.
            if let Some(asked) = &mut app.wallets.imports.inbox.planning {
                asked.open_columns = Some(index);
            }
            return;
        }
        app.wallets.imports.inbox.go = None;
        return open_file(app, index);
    }
    if !batch::request(app) {
        app.wallets.imports.inbox.go = None;
    }
}

/// Resolve only through the user's available catalog. A status or format sent by the daemon
/// can never select an arbitrary action or a network source.
fn source(app: &App, format: &str) -> Option<&'static crate::overview::add_connection::Source> {
    available(app).find(|src| {
        !src.planned
            && match format {
                "bip329" => src.id == "bip329",
                "wallet_export" | "sparrow_wallet" => src.id == "descriptor",
                "coinosv3_csv" => src.id == "coinos",
                "kraken_csv" => false,
                _ => meta(src.id).source_format == Some(format),
            }
    })
}

impl Coverage {
    fn dates(&self) -> String {
        use crate::format::Day;
        let display = |s: &str| {
            Day::parse(s)
                .map(Day::numeric_ui)
                .unwrap_or_else(|| s.to_owned())
        };
        let first = display(&self.first_date);
        if self.first_date == self.last_date {
            first
        } else {
            format!("{first} – {}", display(&self.last_date))
        }
    }
}
