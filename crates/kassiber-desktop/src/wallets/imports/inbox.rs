//! Smart Import: one screen, one list. Dropped or chosen files are read locally
//! (`ui.wallets.inbox_preview`), then the plan is asked for at once (`batch`), and every file is
//! one row (`list`) that says where it goes and what it adds, or the one thing it still needs.
//! Native selections stay in this screen until navigation or Clear.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rune::{FileDialogOptions, Tx};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{items, meta};
use crate::app::{App, Reply, Ticket};
use crate::i18n::t;
use crate::wallets::{add, columns};

mod batch;
mod list;
mod scenes;
mod statement;
#[cfg(test)]
mod tests;

pub(super) use list::{actions, dropping, view};
pub(super) use scenes::*;

const KIND: &str = "ui.wallets.inbox_preview";
const TAG: &str = "wallets.inbox.preview";

#[derive(Default)]
pub(super) struct State {
    picker: Option<Arc<()>>,
    /// The preview being read, and the paths it is for.
    ticket: Option<(Ticket, Vec<String>)>,
    paths: Vec<String>,
    preview: Option<Preview>,
    plan: Option<batch::Plan>,
    planning: Option<batch::Asked>,
    /// What the user decided, by file ([`Item::key`]), so adding files keeps it.
    choices: BTreeMap<String, Choice>,
    /// The choices before the last change, taken back when the daemon refuses it.
    undo: Option<BTreeMap<String, Choice>>,
    /// The file whose choice changed last: only its row shows the new plan loading.
    changed: Option<String>,
    /// Files the user unticked.
    off: BTreeSet<String>,
    completed: BTreeSet<String>,
    receipt: Option<batch::Receipt>,
    /// An import the owner confirmed: its answer still counts after leaving.
    pub(super) applying: Option<Ticket>,
    statement: Option<statement::Form>,
    menu: Option<list::Menu>,
    edit: Option<list::Edit>,
    shown: usize,
    /// Only the files that wait for the user.
    undecided: bool,
    failed: bool,
    hover: bool,
    /// A read the daemon's exit cut off was sent again.
    repeated: bool,
    /// The Add wallet dialog is over the page: what it does can change the plan.
    away: bool,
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
    asset_count: usize,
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
    Review,
    /// Anything else: the source's own setup, with this file loaded.
    Setup,
}

fn active(app: &App) -> bool {
    app.route.path() == "/imports"
        && !app.locked
        && !app.switching()
        && !app.ov.add_open
        && !add::submitting(app)
        && !app.shell.settings_open
        && !app.prefs.hide_shares()
}

impl State {
    fn busy(&self) -> bool {
        self.picker.is_some() || self.ticket.is_some() || self.applying.is_some()
    }

    fn item(&self, index: usize) -> Option<&Item> {
        let files = &self.preview.as_ref()?.files;
        files.iter().find(|i| i.index == index)
    }

    /// The files still in the list, in the order it shows them: what needs the user, what can be
    /// imported, then what cannot. The order comes from the preview alone, so a new plan never
    /// moves a row.
    fn rows(&self) -> Vec<&Item> {
        let files = self.preview.iter().flat_map(|p| &p.files);
        let mut rows: Vec<_> = files.filter(|i| !self.done(i)).collect();
        rows.sort_by_key(|i| match i.status.as_str() {
            _ if !i.candidate() => 2,
            "needs_input" => 0,
            _ => 1,
        });
        rows
    }

    /// Imported, or a copy of a file that is.
    fn done(&self, item: &Item) -> bool {
        let same = item.duplicate_of.and_then(|i| self.item(i));
        self.completed.contains(&item.key())
            || same.is_some_and(|i| self.completed.contains(&i.key()))
    }

    /// Files that can still be imported or set up.
    fn open(&self) -> bool {
        self.rows().iter().any(|i| i.candidate())
    }

    /// Everything but an import on its way, whose answer still counts.
    fn clear(&mut self) {
        let applying = self.applying.take();
        *self = State {
            applying,
            ..State::default()
        };
    }

    /// Whether the daemon went away before it answered this read, for the first time in a row. An
    /// import ends its session, so what is asked right behind it is asked once more.
    fn cut_off(&mut self, r: &Reply) -> bool {
        let exited = r.error_detail["code"] == "daemon_exited";
        let again = exited && !self.repeated;
        self.repeated = exited;
        again
    }

    fn complete(&mut self, key: String) {
        self.choices.remove(&key);
        self.completed.insert(key);
    }
}

/// Escape: stops an edit, the file dialog's answer or a read. The list itself goes with Clear.
pub(super) fn dismiss(app: &mut App) -> bool {
    let st = &mut app.wallets.imports.inbox;
    if app.route.path() != "/imports" {
        return false;
    }
    st.edit.take().is_some() | st.picker.take().is_some() | st.ticket.take().is_some()
}

/// Reads `paths` along with the files already in the list; once those are done, instead of them.
fn inspect(app: &mut App, paths: &[PathBuf]) {
    if !active(app) || app.wallets.imports.inbox.busy() || paths.is_empty() {
        return;
    }
    // Never use lossy conversion for a path. It could name another file.
    let paths = paths
        .iter()
        .map(|p| p.to_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>();
    let st = &mut app.wallets.imports.inbox;
    let Some(paths) = paths else {
        st.failed = true;
        return;
    };
    if !st.open() {
        st.clear();
    }
    let mut all = st.paths.clone();
    for path in paths {
        if !all.contains(&path) {
            all.push(path);
        }
    }
    read(app, all);
}

fn read(app: &mut App, paths: Vec<String>) {
    let ticket = app.send_ticket(KIND, json!({"paths": paths}), TAG);
    let st = &mut app.wallets.imports.inbox;
    st.ticket = Some((ticket, paths));
    st.planning = None;
    st.failed = false;
    st.menu = None;
    st.edit = None;
}

/// Reads the same selection again: a file was fixed, or changed since.
fn again(app: &mut App) {
    let st = &app.wallets.imports.inbox;
    if active(app) && !st.busy() && !st.paths.is_empty() {
        let paths = st.paths.clone();
        read(app, paths);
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

fn pick(app: &mut App, tx: &mut Tx, folder: bool) {
    if !active(app) || app.wallets.imports.inbox.busy() {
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
    if !active(app) || app.prefs.hide_sensitive() || inbox.busy() {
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
    let Some(item) = st.item(index).filter(|_| active(app) && !st.busy()) else {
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
        st.complete(key.to_owned());
        batch::renew(app);
    }
}

/// The plan follows what it depends on: files just read, a choice, privacy mode turned off, a
/// setup that changed the book. True when it asked for a new one.
pub(super) fn poll(app: &mut App) -> bool {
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
    if !st.ticket.as_ref().is_some_and(|(t, _)| t.answers(app)) {
        return;
    }
    if !active(app) {
        app.wallets.imports.inbox.clear();
        return;
    }
    let st = &mut app.wallets.imports.inbox;
    let Some((_, paths)) = st.ticket.take() else {
        return;
    };
    if st.cut_off(r) {
        return read(app, paths);
    }
    let preview = (r.error.is_none() && r.kind == KIND)
        .then(|| Preview::deserialize(&r.data).ok())
        .flatten();
    // What was there before stays when the new selection cannot be read.
    st.failed = preview.is_none();
    let Some(preview) = preview else { return };
    st.receipt = None;
    if let Some(plan) = &mut st.plan {
        plan.keep(st.preview.as_ref(), &preview);
    }
    st.preview = Some(preview);
    st.paths = if st.open() { paths } else { Vec::new() };
    batch::request(app);
}

/// Resolve only through the user's available catalog. A status or format sent by the daemon
/// can never select an arbitrary action or a network source.
fn source(app: &App, format: &str) -> Option<&'static crate::overview::add_connection::Source> {
    items(app).into_iter().find(|src| {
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
