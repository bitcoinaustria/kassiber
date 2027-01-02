//! Report tabs live only for this conversation. Expansion is derived from
//! their presence so closing the last one leaves the previous dock untouched.
#[cfg(test)]
use crate::reports::viewer::grid;
use crate::reports::viewer::pane;
mod tabs;
use super::thread::report;
use crate::app::App;
use crate::i18n::t;
use crate::icons as I;
use crate::reports::viewer::{Controls, Zoom, saved::Saved};
use crate::theme::Tk;
use crate::toastopen::Act;
use crate::ui::button::{Size, Variant, button};
use rune::{Cx, El, KeyEvent, Tx, col, text};
use std::path::PathBuf;
use std::sync::{Arc, Weak};
pub(super) use tabs::menu;

const INITIAL: f32 = 0.4;
const MAX_TABS: usize = 4;

struct Tab {
    stored: Option<(super::chat::Book, String)>,
    upload: Option<Weak<Vec<u8>>>,
    name: String,
    doc: Saved,
    attachments: std::collections::HashMap<String, String>,
}

#[derive(Default)]
pub(super) struct Tabs {
    items: Vec<Tab>,
    current: usize,
    pub chat: bool,
    split: pane::Split,
    hover: Option<usize>,
    pub menu: Option<(usize, [f32; 2])>,
}

pub(super) fn active(app: &App) -> bool {
    let tabs = &app.assistant.thread.pdf;
    !tabs.items.is_empty() && tabs.items.iter().all(|tab| available(app, tab))
}

fn available(app: &App, tab: &Tab) -> bool {
    if let Some((book, _)) = &tab.stored {
        return super::workspace::permitted(app, book);
    }
    match &tab.upload {
        Some(snapshot) => attached(app, snapshot).is_some(),
        None => report::allowed(app, &tab.name),
    }
}

pub(super) fn attached<'a>(
    app: &'a App,
    snapshot: &Weak<Vec<u8>>,
) -> Option<&'a super::model::ChatFile> {
    let a = &app.assistant;
    if app.locked
        || !app.prefs.ai_features
        || app.prefs.hide_sensitive()
        || a.book.is_none()
        || a.book != super::chat::book_now(app)
    {
        return None;
    }
    a.files.iter().chain(&a.chat_files).find(|f| {
        f.book == a.book
            && f.workbook
                .as_ref()
                .is_some_and(|w| snapshot.ptr_eq(&Arc::downgrade(&w.0)))
    })
}

pub(super) fn open_workbook(app: &mut App, snapshot: &Weak<Vec<u8>>) {
    let Some(file) = attached(app, snapshot) else {
        return;
    };
    let name = file.view.filename.clone();
    let Some(bytes) = snapshot.upgrade() else {
        return;
    };
    super::open_panel(app);
    let tabs = &mut app.assistant.thread.pdf;
    tabs.chat = false;
    tabs.menu = None;
    tabs.split.maximized = false;
    if let Some(i) = tabs
        .items
        .iter()
        .position(|tab| tab.upload.as_ref().is_some_and(|s| s.ptr_eq(snapshot)))
    {
        tabs.current = i;
        return;
    }
    if tabs.items.len() == MAX_TABS {
        tabs.items.remove(0);
    }
    tabs.current = tabs.items.len();
    tabs.items.push(Tab {
        name: name.clone(),
        stored: None,
        upload: Some(snapshot.clone()),
        doc: Saved::attached(bytes, &name),
        attachments: Default::default(),
    });
}

pub(crate) fn previewable(name: &str) -> bool {
    (name.starts_with("kassiber-austrian-e1kv-") && name.contains("-csv-"))
        || ((name.starts_with("kassiber-report-") || name.starts_with("kassiber-wealth-"))
            && name.ends_with(".zip"))
        || name.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(ext.to_ascii_lowercase().as_str(), "pdf" | "xlsx" | "csv")
        })
}
pub(super) fn icon(name: &str) -> &'static rune::Icon {
    if name.to_ascii_lowercase().ends_with(".pdf") {
        &I::FILE_TEXT
    } else {
        &I::FILE_SPREADSHEET
    }
}
pub(super) fn page(app: &App, name: &str) -> Option<String> {
    let tab = app
        .assistant
        .thread
        .pdf
        .items
        .iter()
        .find(|t| t.stored.is_none() && t.upload.is_none() && t.name == name)?;
    let v = tab.doc.viewer.as_ref()?;
    Some(format!("{} / {}", v.page(), v.pages()?))
}

pub(super) fn show(app: &mut App, name: &str) {
    if !report::allowed(app, name) {
        return;
    }
    let tabs = &mut app.assistant.thread.pdf;
    if let Some(i) = tabs
        .items
        .iter()
        .position(|t| t.stored.is_none() && t.upload.is_none() && t.name == name)
    {
        tabs.current = i;
        tabs.chat = false;
    } else {
        report::open(app, name);
    }
}

pub(super) fn open(app: &mut App, name: &str, path: PathBuf) {
    let tabs = &mut app.assistant.thread.pdf;
    tabs.chat = false;
    tabs.menu = None;
    if let Some(i) = tabs
        .items
        .iter()
        .position(|tab| tab.stored.is_none() && tab.upload.is_none() && tab.name == name)
    {
        tabs.current = i;
        return;
    }
    let Some(doc) = Saved::open(path) else {
        return;
    };
    // Bound the snapshot and decoded page memory even for very long chats.
    if tabs.items.len() == MAX_TABS {
        tabs.items.remove(0);
    }
    tabs.current = tabs.items.len();
    tabs.items.push(Tab {
        stored: None,
        upload: None,
        name: name.to_owned(),
        doc,
        attachments: Default::default(),
    });
}

pub(super) fn reconcile_stored(app: &mut App, kept: std::collections::HashMap<String, String>) {
    for i in (0..app.assistant.thread.pdf.items.len()).rev() {
        let tab = &app.assistant.thread.pdf.items[i];
        if tab
            .stored
            .as_ref()
            .is_some_and(|(_, id)| kept.get(id) != Some(&tab.name))
        {
            close(app, i)
        }
    }
}
pub(super) fn open_stored(
    app: &mut App,
    book: super::chat::Book,
    id: String,
    name: String,
    bytes: Arc<Vec<u8>>,
) {
    if !super::workspace::permitted(app, &book) {
        return;
    }
    super::open_panel(app);
    let tabs = &mut app.assistant.thread.pdf;
    tabs.chat = false;
    tabs.menu = None;
    tabs.split.maximized = false;
    if let Some(i) = tabs.items.iter().position(|t| {
        t.stored
            .as_ref()
            .is_some_and(|(b, k)| b == &book && k == &id)
    }) {
        tabs.current = i;
        return;
    }
    if tabs.items.len() == MAX_TABS {
        tabs.items.remove(0);
    }
    tabs.current = tabs.items.len();
    tabs.items.push(Tab {
        stored: Some((book, id)),
        upload: None,
        doc: Saved::attached(bytes, &name),
        name,
        attachments: Default::default(),
    });
}

/// Bind the action to the snapshot, including for a background tab's menu.
/// Reopening an export under the same name must invalidate old callbacks.
struct Ask {
    index: usize,
    bytes: Weak<Vec<u8>>,
}

impl Ask {
    fn new(tabs: &Tabs, index: usize) -> Option<Self> {
        let tab = tabs.items.get(index)?;
        // A live upload is already attached to this conversation.
        if tab.upload.is_some() {
            return None;
        }
        let bytes = tab.doc.attachment()?;
        Some(Self {
            index,
            bytes: Arc::downgrade(bytes),
        })
    }

    fn apply(&self, app: &mut App, tx: &mut Tx) {
        let i = self.index;
        let tabs = &app.assistant.thread.pdf;
        if !app.prefs.ai_features
            || !super::assistant_in_view(app)
            || !active(app)
            || (tabs.current != i && tabs.menu.is_none_or(|(j, _)| j != i))
        {
            return;
        }
        let Some(tab) = tabs.items.get(i) else { return };
        let Some(bytes) = tab
            .doc
            .attachment()
            .filter(|b| self.bytes.ptr_eq(&Arc::downgrade(b)))
        else {
            return;
        };
        let name = tab.doc.member_name().unwrap_or(&tab.name).to_owned();
        let attached = tab.attachments.get(&name).is_some_and(|key| {
            // A queued question may be reordered or removed before this one.
            app.assistant
                .files
                .iter()
                .chain(&app.assistant.chat_files)
                .any(|f| f.key == *key)
        });
        if !attached {
            let Some(key) = super::composer::attach_document(app, name.clone(), bytes.clone())
            else {
                return;
            };
            app.assistant.thread.pdf.items[i]
                .attachments
                .insert(name, key);
        }
        let a = &mut app.assistant;
        a.pending_send = None;
        let tabs = &mut a.thread.pdf;
        tabs.menu = None;
        tabs.current = i;
        tabs.split.maximized = false;
        tabs.chat = true;
        a.draft.focused = true;
        tx.focus("asst-input-panel", true);
    }
}

/// Follow the temporary upload key when the daemon issues its staging token.
/// A same-named file from the picker might be an entirely different PDF.
pub(super) fn staged(app: &mut App, upload: &str, token: &str) {
    for tab in &mut app.assistant.thread.pdf.items {
        for key in tab
            .attachments
            .values_mut()
            .filter(|k| k.as_str() == upload)
        {
            *key = token.to_owned();
        }
    }
}

fn close(app: &mut App, i: usize) {
    let tabs = &mut app.assistant.thread.pdf;
    if i < tabs.items.len() {
        tabs.hover = None;
        tabs.menu = None;
        tabs.items.remove(i);
        if tabs.items.is_empty() {
            *tabs = Tabs::default();
            return;
        }
        if i < tabs.current || tabs.current == tabs.items.len() {
            tabs.current = tabs.current.saturating_sub(1);
        }
    }
}

pub(super) fn close_current(app: &mut App) {
    close(app, app.assistant.thread.pdf.current);
}

pub(super) fn poll(app: &mut App, tx: &mut Tx) -> bool {
    if app.assistant.thread.pdf.items.is_empty() {
        return false;
    }
    let mut changed = false;
    // Removing one workbook should leave the other open documents in place.
    for i in (0..app.assistant.thread.pdf.items.len()).rev() {
        if !available(app, &app.assistant.thread.pdf.items[i]) {
            close(app, i);
            changed = true;
        }
    }
    for tab in &mut app.assistant.thread.pdf.items {
        changed |= tab.doc.poll(tx);
    }
    changed
}

fn current(app: &mut App) -> Option<&mut Saved> {
    let tabs = &mut app.assistant.thread.pdf;
    Some(&mut tabs.items.get_mut(tabs.current)?.doc)
}

fn request(app: &mut App, page: u64) {
    if let Some(doc) = current(app) {
        doc.request(page);
    }
}

fn zoom(app: &mut App, value: Zoom) {
    if let Some(v) = current(app).and_then(|d| d.viewer.as_mut()) {
        v.set_zoom(value);
    }
}

mod workbook;
fn sheets() -> crate::reports::viewer::workbook::SheetControls {
    crate::reports::viewer::workbook::SheetControls {
        current: |a| current(a)?.grid.as_mut(),
        ask: Some(workbook::ask),
    }
}

fn key(app: &mut App, event: &KeyEvent, tx: &mut Tx) -> bool {
    if active(app) && sheets().key(app, event, tx) {
        return true;
    }
    let Some(action) = current(app).and_then(|d| d.viewer.as_ref()?.shortcut(event)) else {
        return false;
    };
    action.apply(app, controls());
    true
}

fn controls() -> Controls {
    Controls {
        close: close_current,
        request,
        zoom,
        viewer: |a| current(a)?.viewer.as_mut(),
    }
}

pub(super) struct Split {
    width: f32,
    height: f32,
    left: f32,
    min: f32,
    max: f32,
    pub compact: bool,
}

impl Split {
    pub fn new(app: &App, cx: &Cx<App>, tk: &Tk) -> Self {
        let [width, height] = cx
            .layout_size("page-dock-row")
            .or_else(|| cx.layout_size("sh-root"))
            .unwrap_or([app.shell.window_w.max(1.), 800.]);
        let min = tk.r(22.);
        let max = width - tk.r(26.);
        let compact = max < min;
        let ratio = app.assistant.thread.pdf.split.ratio.unwrap_or(INITIAL);
        let left = if compact || app.assistant.thread.pdf.split.maximized {
            0.
        } else {
            (ratio * width).round().clamp(min, max)
        };
        Self {
            width,
            height,
            left,
            min,
            max,
            compact,
        }
    }

    pub fn only_pdf(&self, app: &App) -> bool {
        if self.compact {
            !app.assistant.thread.pdf.chat
        } else {
            app.assistant.thread.pdf.split.maximized
        }
    }

    pub fn with_chat(&self, app: &App, tk: &Tk, outer: El, panel: El) -> El {
        if self.compact {
            return outer.child(panel.grow(1.).min_w(0.));
        }
        let (left, min, max, width) = (self.left, self.min, self.max, self.width);
        let handle = pane::Divider {
            left,
            min,
            max,
            width,
            initial: width * INITIAL,
        }
        .handle(tk, "asst-pdf-resize", "assistant:pdf.resize", |a| {
            &mut a.assistant.thread.pdf.split
        });
        outer
            .child(panel.w(left).min_w(0.).shrink_by(0.))
            .child(self.view(app, tk))
            .child(handle)
    }

    pub fn view(&self, app: &App, tk: &Tk) -> El {
        let tabs = &app.assistant.thread.pdf;
        let selected = &tabs.items[tabs.current];
        let width = self.width - self.left;
        let height = (self.height - tk.r(2.5)).max(1.);
        let bar = tabs::bar(app, tk, width, self.compact);
        let doc = &selected.doc;
        let paper = if let Some(table) = &doc.grid {
            sheets().view(tk, table, &selected.name, width, height)
        } else if let Some(v) = doc.viewer.as_ref().filter(|v| !v.failed()) {
            v.embedded(tk, controls(), width, height)
        } else if doc.loading() {
            col()
                .size(width, height)
                .center()
                .role("status")
                .label(t("reports:print.loading"))
                .child(crate::ui::loading(tk.r(1.25), tk.muted_fg))
        } else {
            let name = selected.name.clone();
            let failed = col().size(width, height).center().gap(tk.r(0.75)).child(
                text(t("assistant:pdf.failed"))
                    .font(tk.tsm(500.))
                    .color(tk.muted_fg),
            );
            if selected.upload.is_some() || selected.stored.is_some() {
                failed
            } else {
                failed.child(
                    button(
                        tk,
                        "asst-pdf-fallback",
                        Variant::Outline,
                        Size::Sm,
                        Some(&I::EXTERNAL_LINK),
                        &t("assistant:pdf.external"),
                        true,
                    )
                    .on_press(move |a: &mut App| report::action(a, &name, Act::Open)),
                )
            }
        };
        col()
            .key("asst-pdf")
            .instant_changes()
            .transition_motion(rune::Anim::INSTANT, rune::Anim::INSTANT)
            .w(width)
            .h_full()
            .min_w(0.)
            .fill(tk.background)
            .role("tabpanel")
            .label(selected.name.clone())
            .focusable(true)
            .on_key(key)
            .on_mount(|_: &mut App, tx| tx.focus("asst-pdf", false))
            .child(bar)
            .child(paper)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::{chat, expanded, open_panel, synthetic};

    fn sample() -> App {
        let mut a = chat::tests::ready_app();
        open_panel(&mut a);
        synthetic::load_report(&mut a);
        let name = a
            .assistant
            .messages
            .iter()
            .flat_map(report::names)
            .next()
            .unwrap()
            .to_owned();
        a.assistant.thread.pdf.items.push(Tab {
            stored: None,
            upload: None,
            name,
            doc: Saved::default(),
            attachments: Default::default(),
        });
        a
    }

    #[test]
    fn workbook_card_drag_and_ask_only_add_a_range_until_send() {
        use crate::assistant::{composer, quote};
        use serde_json::json;
        use std::time::{Duration, Instant};
        let size = (960., 520.);
        let spec = rune::AppSpec::new("Workbook", size, chat::tests::ready_app, |app, _| {
            let tk = app.tk();
            if active(app) {
                Split {
                    width: 960.,
                    height: 520.,
                    left: 0.,
                    min: 0.,
                    max: 0.,
                    compact: true,
                }
                .view(app, &tk)
            } else if let Some(file) = app.assistant.files.first() {
                col()
                    .size(960., 520.)
                    .child(rune::row().child(composer::attachment_card(
                        app,
                        &tk,
                        &file.view,
                        false,
                        Some(file.key.clone()),
                        file.workbook.as_ref().map(|w| Arc::downgrade(&w.0)),
                    )))
            } else {
                col()
            }
        });
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        let a = &mut rt.state;
        open_panel(a);
        let bytes = Arc::new(kassiber_test_support::xlsx::journal_workbook());
        composer::attach_document(a, "sample.xlsx".into(), bytes.clone()).unwrap();
        composer::on_upload_reply(
            a,
            &crate::app::Reply {
                kind: "ui.chat.attachments.upload".into(),
                data: json!({"complete":true,"document_token":"sheet-copy"}),
                error: None,
                error_detail: serde_json::Value::Null,
                elapsed: Default::default(),
            },
        );
        chat::replace_draft(a, "Check these ", false);
        let sent = a.sent.len();
        let tap = |rt: &mut rune::Runtime<App>, k: &str| {
            for _ in 0..4 {
                rt.frame(0.1);
            }
            let (x, y) = rt.find(k).expect(k);
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        };
        assert!(attached(&rt.state, &Arc::downgrade(&bytes)).is_some());
        rt.try_click("asst-file-sheet-copy").unwrap();
        assert!(active(&rt.state));
        let mut tx = Tx::default();
        let start = Instant::now();
        while current(&mut rt.state).unwrap().loading() {
            assert!(start.elapsed() < Duration::from_secs(5));
            poll(&mut rt.state, &mut tx);
            std::thread::yield_now();
        }
        tap(&mut rt, "asst-sheet-1");
        for _ in 0..4 {
            rt.frame(0.1);
        }
        assert!(rt.find("asst-pdf-external").is_none());
        let tk = rt.state.tk();
        let x = tk.r(4.);
        let y = tk.r(2.5 + 2.25 + 1.55 * 1.5);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_move(x, y + tk.r(1.55 * 2.));
        rt.pointer_up(x, y + tk.r(1.55 * 2.));
        rt.frame(0.1);
        let grid = current(&mut rt.state).unwrap().grid.as_ref().unwrap();
        assert_eq!(grid.selected, 1);
        assert_eq!(grid.selection.unwrap().address(), "A1:A3");
        rt.try_click("asst-ask-range").unwrap();
        let a = &mut rt.state;
        assert_eq!(sent, a.sent.len());
        assert_eq!(chat::file_count(a), 1);
        assert!(a.assistant.draft.text.starts_with("Check these "));
        assert_eq!(quote::snapshot(a).len(), 1);
        assert!(a.assistant.draft.text.contains("A1:A3"));
        assert!(a.assistant.draft.focused);
        assert!(a.assistant.thread.pdf.chat);
        let mut marks = quote::snapshot(a);
        let mut other = a.assistant.files[0].clone();
        other.workbook = Some(crate::assistant::model::Workbook(Arc::new(
            bytes.as_ref().clone(),
        )));
        assert!(!quote::resolve_ranges(&mut marks, [&other].into_iter()));
        assert!(quote::resolve_ranges(
            &mut marks,
            [&other, &a.assistant.files[0]].into_iter()
        ));
        assert!(quote::message(&marks, a.assistant.draft.text.trim(), true).contains("file-2"));
        chat::submit(a);
        let (_, args) = a.sent.iter().find(|(k, _)| k == "ai.chat").unwrap();
        let message = args["messages"][0]["content"].as_str().unwrap();
        assert!(message.contains("file-1") && message.contains("A1:A3"));
        assert!(
            !message.contains("sample.xlsx")
                && !message.contains("sheet-copy")
                && !message.contains("Buchungen")
        );
        assert_eq!(
            args["attachments"],
            json!([{"token":"sheet-copy","new":true}])
        );
        let snapshot = a.assistant.messages[0].previews[0].clone();
        close_current(a);
        open_workbook(a, &snapshot);
        assert!(active(a));
        chat::remove_chat_file(a, "sheet-copy");
        assert!(!active(a));
        poll(a, &mut tx);
        open_workbook(a, &snapshot);
        assert!(a.assistant.thread.pdf.items.is_empty());
    }

    #[test]
    fn csv_sheets_keep_their_position_and_stage_only_the_selected_snapshot() {
        use bitcoin::hashes::{Hash, sha256};
        use serde_json::json;
        use std::{
            fs,
            time::{Duration, Instant},
        };

        let tmp = tempfile::tempdir().unwrap();
        let name = "kassiber-austrian-e1kv-2025-csv-20261231";
        let dir = tmp.path().canonicalize().unwrap().join(name);
        fs::create_dir(&dir).unwrap();
        let first = format!("amount\n{}", "12.5\n".repeat(300));
        let second = "wallet\nCold storage\n";
        let mut files = vec![];
        for (file, data) in [("summary.csv", first.as_str()), ("holdings.csv", second)] {
            fs::write(dir.join(file), data).unwrap();
            files.push(
                json!({"name":file,"sha256":sha256::Hash::hash(data.as_bytes()).to_string()}),
            );
        }
        fs::write(
            dir.join("manifest.json"),
            json!({"schema":"kassiber.report/1","files":files}).to_string(),
        )
        .unwrap();

        let size = (920., 480.);
        let spec = rune::AppSpec::new("Preview", size, sample, |app, _| {
            let doc = &app.assistant.thread.pdf.items[0].doc;
            grid::view(
                |a| current(a)?.grid.as_mut(),
                &app.tk(),
                doc.grid.as_ref().unwrap(),
                "Report",
                920.,
                480.,
            )
        });
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        let a = &mut rt.state;
        a.assistant.messages[1].provenance =
            Some(json!({"local_results":[{"report_filename":name}]}));
        let sent = a.sent.len();
        let tab = &mut a.assistant.thread.pdf.items[0];
        tab.name = name.into();
        tab.doc = Saved::open(dir.clone()).unwrap();
        let mut tx = Tx::default();
        let start = Instant::now();
        while tab.doc.loading() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
            tab.doc.poll(&mut tx);
        }
        fs::write(dir.join("holdings.csv"), "replaced").unwrap();
        let old = Ask::new(&a.assistant.thread.pdf, 0).unwrap();
        for _ in 0..4 {
            rt.frame(1. / 60.);
        }
        rt.wheel(250., 180., -360.);
        for _ in 0..6 {
            rt.frame(0.1);
        }
        let position = |rt: &rune::Runtime<App>| rt.scroll_offset_f64("asst-grid").unwrap().1;
        let top = position(&rt);
        assert!(top > 0.);
        let (x, y) = rt.find("asst-sheet-1").unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..4 {
            rt.frame(0.1);
        }
        assert_eq!(position(&rt), 0.);
        assert_eq!(rt.state.sent.len(), sent);
        old.apply(&mut rt.state, &mut tx);
        assert!(rt.state.assistant.uploads.is_empty());
        let ask = Ask::new(&rt.state.assistant.thread.pdf, 0).unwrap();
        ask.apply(&mut rt.state, &mut tx);
        ask.apply(&mut rt.state, &mut tx);
        assert_eq!(rt.state.assistant.uploads.len(), 1);
        assert_eq!(
            rt.state.assistant.uploads[0].bytes.as_slice(),
            second.as_bytes()
        );
        assert_eq!(rt.state.assistant.files[0].view.filename, "holdings.csv");
        rt.key(KeyEvent {
            key: rune::Key::Left,
            mods: Default::default(),
        });
        for _ in 0..4 {
            rt.frame(0.1);
        }
        assert_eq!(position(&rt), top);
        close_current(&mut rt.state);
        assert!(crate::assistant::tray::build(&rt.state).screen.is_null());
    }

    #[test]
    fn ask_preserves_the_draft_and_only_stages_the_displayed_copy_until_send() {
        use crate::assistant::{composer, quote};
        use serde_json::json;
        let mut a = sample();
        let mut tx = Tx::default();
        assert!(Ask::new(&a.assistant.thread.pdf, 0).is_none());
        chat::replace_draft(&mut a, "Check these totals", false);
        quote::sample(&mut a, "Executive summary", "Why?");
        let draft = a.assistant.draft.text.clone();
        let tabs = &mut a.assistant.thread.pdf;
        tabs.items[0].doc = Saved::fixture(b"%PDF-1.7");
        let ask = Ask::new(tabs, 0).unwrap();
        ask.apply(&mut a, &mut tx);
        ask.apply(&mut a, &mut tx);
        assert!(a.assistant.draft.focused);
        assert_eq!(a.assistant.draft.text, draft);
        assert_eq!(quote::snapshot(&a).len(), 1);
        assert_eq!(a.assistant.uploads.len(), 1);
        assert!(!chat::can_submit(&a));
        let (_, args) = a
            .sent
            .iter()
            .find(|(k, _)| k == "ui.chat.attachments.upload")
            .unwrap();
        assert_eq!(args["chunk_base64"], "JVBERi0xLjc=");
        assert_eq!(
            args["expected_scope"],
            chat::scope_json(&chat::book_now(&a).unwrap())
        );
        assert_eq!(args["filename"], a.assistant.thread.pdf.items[0].name);
        assert!(args.get("path").is_none());
        composer::on_upload_reply(
            &mut a,
            &crate::app::Reply {
                kind: "ui.chat.attachments.upload".into(),
                data: json!({"complete": true, "document_token": "saved-copy"}),
                error: None,
                error_detail: serde_json::Value::Null,
                elapsed: Default::default(),
            },
        );
        ask.apply(&mut a, &mut tx);
        assert_eq!(chat::file_count(&a), 1);
        assert!(a.assistant.uploads.is_empty());
        assert!(!a.sent.iter().any(|(k, _)| k == "ai.chat"));
        chat::submit(&mut a);
        assert!(a.assistant.pending_send.is_none());
        let (_, args) = a.sent.iter().find(|(k, _)| k == "ai.chat").unwrap();
        assert!(args["screen_context"].is_null());
        assert_eq!(
            args["attachments"],
            json!([{"token":"saved-copy","new":true}])
        );
        ask.apply(&mut a, &mut tx);
        assert_eq!(chat::file_count(&a), 1);
        chat::remove_chat_file(&mut a, "saved-copy");
        ask.apply(&mut a, &mut tx);
        assert_eq!(a.assistant.uploads.len(), 1);
    }

    #[test]
    fn ask_rechecks_view_and_snapshot_at_click_time() {
        for change in 0..6 {
            let mut a = sample();
            let tabs = &mut a.assistant.thread.pdf;
            tabs.items[0].doc = Saved::fixture(b"%PDF-1.7");
            let ask = Ask::new(tabs, 0).unwrap();
            match change {
                0 => a.prefs.privacy = crate::app::Privacy::HideAmounts,
                1 => a.assistant.book = Some(("other".into(), "book".into())),
                2 => a.assistant.messages.clear(),
                3 => a.locked = true,
                4 => a.prefs.ai_features = false,
                _ => tabs.items[0].doc = Saved::fixture(b"%PDF-replaced"),
            }
            ask.apply(&mut a, &mut Tx::default());
            assert!(a.assistant.files.is_empty() && a.assistant.uploads.is_empty());
        }
    }

    #[test]
    fn pdf_drafts_omit_the_background_page_even_after_closing_the_tab() {
        use crate::assistant::tray;
        let mut a = sample();
        assert!(tray::page_option(&a).is_none());
        assert!(tray::build(&a).screen.is_null());
        let tabs = &mut a.assistant.thread.pdf;
        tabs.items[0].doc = Saved::fixture(b"%PDF-1.7");
        Ask::new(tabs, 0).unwrap().apply(&mut a, &mut Tx::default());
        close_current(&mut a);
        assert!(tray::page_option(&a).is_none());
        let book = chat::book_now(&a).unwrap();
        let parked = tray::capture(&a, book.clone());
        a.assistant.focus = crate::assistant::transaction_focus("tx-1", None, false, book);
        let pinned = tray::build(&a);
        assert_eq!(pinned.screen["entity_id"], "tx-1");
        assert!(pinned.screen.get("route").is_none());
        a.assistant.files.clear();
        assert!(tray::page_option(&a).is_some());
        a.assistant.parked = Some(parked);
        assert!(tray::page_option(&a).is_none());
        assert!(tray::build(&a).screen.is_null());
    }

    #[test]
    fn navigating_from_a_document_restores_the_page_and_keeps_the_draft() {
        for action in 0..3 {
            let mut a = sample();
            a.onboarding.identity = Some(Default::default());
            a.route = crate::app::Route("/overview".into());
            chat::replace_draft(&mut a, "Follow up", false);
            assert!(expanded(&a));
            match action {
                0 => a.go_back(),
                1 => a.navigate("/overview"),
                _ => a.navigate("/reports"),
            }
            assert!(!expanded(&a) && !active(&a));
            assert_eq!(
                a.route.path(),
                if action == 2 { "/reports" } else { "/overview" }
            );
            assert_eq!(a.assistant.draft.text, "Follow up");
        }
    }

    #[test]
    fn queued_questions_do_not_own_the_next_drafts_attachment() {
        let mut a = sample();
        let mut tx = Tx::default();
        let tabs = &mut a.assistant.thread.pdf;
        tabs.items[0].doc = Saved::fixture(b"%PDF-1.7");
        let ask = Ask::new(tabs, 0).unwrap();
        chat::accept_recipient(&mut a);
        a.assistant.streaming = true;
        for (question, token) in [("First", "one"), ("Second", "two")] {
            ask.apply(&mut a, &mut tx);
            assert_eq!(a.assistant.uploads.len(), 1);
            crate::assistant::composer::on_upload_reply(
                &mut a,
                &crate::app::Reply {
                    kind: "ui.chat.attachments.upload".into(),
                    data: serde_json::json!({"complete":true,"document_token":token}),
                    error: None,
                    error_detail: serde_json::Value::Null,
                    elapsed: Default::default(),
                },
            );
            assert!(chat::send_prompt(&mut a, question, None));
        }
        let second = a.assistant.queued[1].id.clone();
        chat::send_now(&mut a, &second);
        assert_eq!(a.assistant.queued[0].files[0].key, "two");
        assert_eq!(a.assistant.queued[1].files[0].key, "one");
    }

    #[test]
    fn closing_last_tab_restores_dock_and_retains_the_draft() {
        for maximized in [false, true] {
            let mut app = sample();
            app.detail.maximized = maximized;
            chat::replace_draft(&mut app, "Follow up", false);
            let name = app.assistant.thread.pdf.items[0].name.clone();
            open(&mut app, &name, PathBuf::new());
            assert_eq!(app.assistant.thread.pdf.items.len(), 1);
            assert!(expanded(&app));
            assert!(app.assistant.files.is_empty() && app.assistant.chat_files.is_empty());
            close_current(&mut app);
            assert_eq!(expanded(&app), maximized);
            assert_eq!(app.assistant.draft.text, "Follow up");
        }
    }

    #[test]
    fn expired_workbook_leaves_the_report_open() {
        let mut a = sample();
        let tabs = &mut a.assistant.thread.pdf;
        tabs.items.push(Tab {
            stored: None,
            upload: Some(Weak::new()),
            name: "expired.xlsx".into(),
            doc: Saved::default(),
            attachments: Default::default(),
        });
        tabs.current = 1;
        assert!(poll(&mut a, &mut Tx::default()));
        assert!(active(&a));
        assert_eq!(a.assistant.thread.pdf.items.len(), 1);
        assert_eq!(a.assistant.thread.pdf.current, 0);
    }

    #[test]
    fn tab_lifetime_is_bounded_by_masking_book_and_chat() {
        for change in 0..4 {
            let mut app = sample();
            match change {
                0 => app.prefs.privacy = crate::app::Privacy::HideAmounts,
                1 => app.assistant.book = Some(("other".into(), "book".into())),
                2 => chat::load_messages(&mut app, vec![], None),
                _ => app.locked = true,
            }
            assert!(!active(&app));
            poll(&mut app, &mut Tx::default());
            assert!(app.assistant.thread.pdf.items.is_empty());
        }
    }

    #[test]
    fn document_tabs_can_switch_maximize_and_close_to_the_right() {
        let size = (1340., 800.);
        let spec = rune::AppSpec::new("Documents", size, sample, |app, cx| {
            let mut layer = vec![];
            let dock = crate::assistant::panel::view(app, cx, &app.tk(), &mut layer).unwrap();
            rune_kit::root(
                rune::row()
                    .key("page-dock-row")
                    .w_full()
                    .h_full()
                    .child(dock),
                layer,
            )
        });
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        let other = "kassiber-tax-2026.pdf";
        let a = &mut rt.state;
        a.assistant.thread.pdf.items[0].doc = Saved::fixture(b"%PDF-first");
        a.assistant.messages[1].provenance.as_mut().unwrap()["local_results"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"report_filename":other}));
        a.assistant.thread.pdf.items.push(Tab {
            stored: None,
            upload: None,
            name: other.into(),
            doc: Saved::fixture(b"%PDF-second"),
            attachments: Default::default(),
        });
        for _ in 0..4 {
            rt.frame(1. / 60.);
        }
        let tap = |rt: &mut rune::Runtime<App>, k: &str| {
            let (x, y) = rt.find(k).expect(k);
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1. / 60.);
            rt.frame(0.3);
        };
        let (x, _) = rt.find("asst-pdf-resize").unwrap();
        assert!((x - size.0 * INITIAL).abs() < 2.);
        let (x, y) = rt.find("asst-tab-label").unwrap();
        let tick = |rt: &mut rune::Runtime<App>, elapsed| {
            rt.update(|a, tx| {
                a.clock += elapsed;
                crate::assistant::context::poll(a, tx);
            });
            rt.frame(1. / 60.);
            rt.frame(0.25);
        };
        let sent = rt.state.sent.len();
        rt.pointer_move(x, y);
        rt.frame(1. / 60.);
        tick(&mut rt, 0.1);
        assert!(rt.find("asst-context-card").is_none());
        tick(&mut rt, 0.5);
        assert!(rt.find("asst-context-card").is_some());
        assert_eq!(rt.state.sent.len(), sent);
        let (px, py) = rt.find("asst-context-pdf-0").unwrap();
        rt.pointer_move(px, py);
        tick(&mut rt, 0.4);
        tap(&mut rt, "asst-context-pdf-0");
        assert_eq!(rt.state.assistant.thread.pdf.current, 1);
        assert!(rt.find("asst-context-card").is_none());
        assert_eq!(rt.state.sent.len(), sent);
        tap(&mut rt, "asst-pdf-tab-0");
        tap(&mut rt, "asst-pdf-tab-1");
        assert_eq!(rt.state.assistant.thread.pdf.current, 1);
        tap(&mut rt, "asst-pdf-max");
        assert!(rt.find("asst-pdf-resize").is_none());
        tap(&mut rt, "asst-pdf-ask");
        assert_eq!(
            rt.state.assistant.uploads[0].bytes.as_slice(),
            b"%PDF-second"
        );
        assert!(rt.state.assistant.draft.focused);
        assert!(rt.find("asst-pdf-resize").is_some());
        let (x, y) = rt.find("asst-pdf-tab-0").unwrap();
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(1. / 60.);
        rt.frame(0.25);
        tap(&mut rt, "pdf-menu-ask");
        assert_eq!(
            rt.state.assistant.uploads[1].bytes.as_slice(),
            b"%PDF-first"
        );
        assert_eq!(rt.state.assistant.thread.pdf.current, 0);
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(1. / 60.);
        rt.frame(0.25);
        tap(&mut rt, "pdf-menu-after");
        assert_eq!(rt.state.assistant.thread.pdf.items.len(), 1);
        assert_eq!(rt.state.assistant.thread.pdf.current, 0);
    }
}
