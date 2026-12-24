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
#[cfg(test)]
mod tests;

pub(crate) use list::dropping_on_list;
pub(super) use list::{actions, dropping, listing, view};
pub(super) use scenes::*;

const KIND: &str = "ui.wallets.inbox_preview";
const TAG: &str = "wallets.inbox.preview";

#[derive(Default)]
pub(super) struct State {
    picker: Option<Arc<()>>,
    ticket: Option<Reading>,
    paths: Vec<String>,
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
    /// Files of an import that was refused or undone: they wait for the user.
    stopped: BTreeSet<String>,
    /// Those of them an Undo took out of the book.
    undone: BTreeSet<String>,
    /// Contents imported since the page was opened: they bring nothing new a second time.
    known: BTreeSet<String>,
    /// The rows held for review are unfolded under the headline.
    reviewing: bool,
    /// Every file left out is named, however many.
    all_named: bool,
    /// Answers about held rows on their way.
    answering: Vec<batch::Answering>,
    /// The imports of this list that can be taken back, oldest first.
    runs: Vec<batch::Run>,
    /// An import or its undo on its way: the answer still counts after leaving.
    applying: Option<Ticket>,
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
    failed: bool,
    hover: bool,
    /// A request the daemon's exit cut off was sent again.
    repeated: bool,
    /// The Add wallet dialog is over the page: what it does can change the plan.
    away: bool,
}

/// A preview on its way.
struct Reading {
    ticket: Ticket,
    paths: Vec<String>,
    /// It takes the place of a finished list.
    fresh: bool,
    /// Files of the list that were dropped once more: they are looked at once more.
    again: Vec<String>,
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
    duplicate_of: Option<usize>,
    suggested_source: Option<usize>,
    #[serde(default)]
    suggested_sources: Vec<usize>,
    rows: Option<usize>,
    coverage: Option<Coverage>,
    digest: Option<String>,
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
    /// Bisq's other export.
    Companion,
    Review,
    /// Anything else: the source's own setup, with this file loaded.
    Setup,
}

fn active(app: &App) -> bool {
    app.route.path() == "/imports" && free(app)
}

/// Nothing is over the page and nothing is hidden.
fn free(app: &App) -> bool {
    !app.locked
        && !app.switching()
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
    fn working(&self) -> bool {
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

    /// The file whose time zone answers for this one too.
    fn zone_from(&self, item: &Item) -> Option<&Item> {
        let same = self.same_zone(item.index);
        let first = self.item(*same.first()?)?;
        (first.index != item.index).then_some(first)
    }

    /// Questions the user has to answer.
    fn questions(&self) -> usize {
        let rows = self.rows().into_iter();
        rows.filter(|i| self.asks(i) && self.zone_from(i).is_none())
            .count()
    }

    fn asks(&self, item: &Item) -> bool {
        matches!(self.status(item), batch::Status::Needs(..))
    }

    fn done(&self, item: &Item) -> bool {
        self.results.contains_key(&item.key())
    }

    /// Files that can still be imported or set up.
    fn open(&self) -> bool {
        self.rows().iter().any(|i| !self.done(i))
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
        self.expire();
    }

    /// Another page came up: the go and everything still being read or asked end. An import on
    /// its way, what was imported and what waits for the user stay for coming back.
    pub(super) fn leave(&mut self) {
        let writes = self.applying.is_some() && self.statement.is_none();
        let old = std::mem::take(self);
        if !writes && old.results.is_empty() && old.stopped.is_empty() {
            self.applying = old.applying;
            return;
        }
        *self = State {
            paths: old.paths,
            preview: old.preview,
            plan: old.plan,
            choices: old.choices,
            results: old.results,
            stopped: old.stopped,
            undone: old.undone,
            known: old.known,
            reviewing: old.reviewing,
            answering: old.answering,
            runs: old.runs,
            statement: old.statement.filter(|_| old.applying.is_some()),
            applying: old.applying,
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
        st.failed = true;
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
    for key in &again {
        st.stopped.remove(key);
    }
    for path in paths {
        if !all.contains(&path) {
            all.push(path);
        }
    }
    st.go = Some(scope);
    read(app, all, fresh, again);
}

fn read(app: &mut App, paths: Vec<String>, fresh: bool, again: Vec<String>) {
    let ticket = app.send_ticket(KIND, json!({"paths": paths}), TAG);
    let st = &mut app.wallets.imports.inbox;
    st.ticket = Some(Reading {
        ticket,
        paths,
        fresh,
        again,
    });
    st.planning = None;
    st.failed = false;
    st.menu = None;
    st.edit = None;
}

/// Reads the same selection again, without a go.
fn again(app: &mut App) {
    let st = &app.wallets.imports.inbox;
    if active(app) && !st.working() && !st.paths.is_empty() {
        let paths = st.paths.clone();
        read(app, paths, false, Vec::new());
    }
}

/// Try again: a file was fixed or the read failed. That is the go for what was not planned yet.
fn retry(app: &mut App) {
    let scope = app.expected_scope();
    if !app.wallets.imports.inbox.working() {
        app.wallets.imports.inbox.hold();
    }
    again(app);
    let st = &mut app.wallets.imports.inbox;
    if st.ticket.is_some() && st.go.is_none() {
        st.go = Some(scope);
    }
}

fn picked(app: &mut App, token: Arc<()>, selection: rune::FileDialogFilesResult) {
    let st = &mut app.wallets.imports.inbox;
    if !st.picker.as_ref().is_some_and(|p| Arc::ptr_eq(p, &token)) {
        return;
    }
    st.picker = None;
    if active(app) {
        match selection {
            Ok(Some(paths)) => inspect(app, &paths),
            Ok(None) => (),
            Err(_) => app.wallets.imports.inbox.failed = true,
        }
    }
}

pub(super) fn pick(app: &mut App, tx: &mut Tx, folder: bool) {
    if !active(app) || app.wallets.imports.inbox.working() {
        return;
    }
    let token = Arc::new(());
    app.wallets.imports.inbox.picker = Some(token.clone());
    let opts = FileDialogOptions {
        title: t(if folder {
            "connections:inbox.folder"
        } else {
            "connections:inbox.files"
        }),
        ..Default::default()
    };
    if folder {
        tx.open_folder(opts, move |a: &mut App, answer, _: &mut Tx| {
            picked(a, token, answer.map(|one| one.map(|p| vec![p])))
        });
    } else {
        tx.open_files(opts, move |a: &mut App, answer, _: &mut Tx| {
            picked(a, token, answer)
        });
    }
}

impl Item {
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
            "map_columns" => Some(Need::Columns),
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

/// Opens what a file outside the plan needs: a statement's own dialog, or the source's setup
/// with this file already in it.
fn open_file(app: &mut App, index: usize) {
    let st = &app.wallets.imports.inbox;
    let Some(item) = st.item(index).filter(|_| active(app) && !st.working()) else {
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
    if matches!(st.status(item), batch::Status::Needs(Need::Columns, _)) {
        let source = match (path, name, selection) {
            (Some(path), ..) => columns::Source::File(path.clone()),
            (None, Some(name), Some(selection)) => columns::Source::Inbox { name, selection },
            _ => return,
        };
        return columns::open_row(app, source, key);
    }
    let file = match (path, name, selection) {
        _ if format == "sparrow_wallet" => None,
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
    let id = source(app, &format).map_or("generic-ledger", |s| s.id);
    add::open_inbox_file(app, id, file);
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
    let st = &mut app.wallets.imports.inbox;
    let Some(Reading {
        paths,
        fresh,
        again,
        ..
    }) = st.ticket.take()
    else {
        return;
    };
    if !visible {
        st.go = None;
        return;
    }
    if st.cut_off(r) {
        return read(app, paths, fresh, again);
    }
    let preview = (r.error.is_none() && r.kind == KIND)
        .then(|| Preview::deserialize(&r.data).ok())
        .flatten();
    // What was there before stays when the new selection cannot be read.
    st.failed = preview.is_none();
    let Some(preview) = preview else {
        st.go = None;
        return;
    };
    if fresh {
        *st = State {
            go: st.go.take(),
            known: std::mem::take(&mut st.known),
            ..State::default()
        };
    } else if let Some(plan) = &mut st.plan {
        plan.keep(st.preview.as_ref(), &preview);
    }
    st.results.retain(|key, _| !again.contains(key));
    st.preview = Some(preview);
    st.paths = if st.rows().is_empty() {
        Vec::new()
    } else {
        paths
    };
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
