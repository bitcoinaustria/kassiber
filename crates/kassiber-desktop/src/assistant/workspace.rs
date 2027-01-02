//! Local book files. Browsing and previewing never add anything to a prompt.
use super::{
    chat::{self, Book},
    composer,
    panel::icon_xs,
    pdf,
    thread::report,
};
use crate::{
    app::{App, Reply, Ticket},
    i18n::t,
    icons as I,
    theme::Tk,
    ui::{Cut, ic, oneline},
};
use bitcoin::{
    hashes::{Hash, sha256},
    hex::FromHex,
};
use rune::{El, Tx, col, row, text, text_input};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};

#[derive(Default)]
pub(super) struct State {
    pub(super) book: Option<Book>,
    rows: Vec<Value>,
    encrypted: Option<bool>,
    query: rune::TextEdit,
    receipt: Option<String>,
    pending: Option<Ticket>,
    transfer: Option<Transfer>,
    editing: Option<String>,
    name: rune::TextEdit,
    deleting: Option<String>,
    error: bool,
}
enum Use {
    View,
    Attach,
    Export(PathBuf),
}
struct Transfer {
    session: Option<String>,
    id: String,
    name: String,
    len: usize,
    bytes: Vec<u8>,
    purpose: Use,
}
pub(super) fn permitted(app: &App, book: &Book) -> bool {
    !app.locked
        && !app.switching()
        && app.prefs.ai_features
        && !app.prefs.hide_sensitive()
        && chat::book_now(app).as_ref() == Some(book)
}
pub(super) fn guard(app: &mut App) {
    if app
        .assistant
        .workspace
        .book
        .as_ref()
        .is_some_and(|b| !permitted(app, b))
    {
        app.assistant.workspace = State::default();
        pdf::reconcile_stored(app, Default::default());
    } else if !super::panel_shown(app)
        || super::front(app) != Some(super::Front::Files)
        || app
            .assistant
            .workspace
            .transfer
            .as_ref()
            .is_some_and(|t| t.session != app.assistant.session_id)
    {
        let w = &mut app.assistant.workspace;
        w.receipt = None;
        if w.transfer.take().is_some() {
            w.pending = None;
        }
    }
}
fn request(app: &mut App, mut args: Value) {
    let state = &app.assistant.workspace;
    let Some(book) = state.book.as_ref().filter(|b| permitted(app, b)) else {
        return;
    };
    if state.pending.is_some() {
        return;
    }
    args["book"] = chat::scope_json(book);
    args["expected_scope"] = chat::scope_json(book);
    app.assistant.workspace.error = false;
    app.assistant.workspace.pending =
        Some(app.send_ticket("ui.chat.workspace", args, "assistant.workspace"));
}
pub(super) fn refresh(app: &mut App) {
    guard(app);
    let Some(book) = chat::book_now(app).filter(|b| permitted(app, b)) else {
        return;
    };
    app.assistant.workspace.book = Some(book);
    request(app, json!({"action":"list"}))
}
pub(super) fn open_receipt(app: &mut App, name: &str) {
    if !report::allowed(app, name) {
        return;
    }
    let Some(id) = name
        .strip_prefix("kassiber-workspace-")
        .and_then(|n| n.split_once('.'))
        .map(|(id, _)| id)
        .filter(|id| id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit()))
    else {
        return;
    };
    if app.assistant.workspace.pending.is_some() {
        return;
    }
    super::open_panel(app);
    super::set_front(app, super::Front::Files);
    app.assistant.workspace.receipt = Some(id.to_owned());
}
fn next(app: &mut App) {
    if let Some(tr) = &app.assistant.workspace.transfer {
        request(
            app,
            json!({"action":"read","id":tr.id,"offset":tr.bytes.len()}),
        );
    }
}
fn read(app: &mut App, id: &str, purpose: Use) {
    let state = &mut app.assistant.workspace;
    if state.pending.is_some() {
        return;
    }
    let Some(row) = state.rows.iter().find(|r| r["id"] == id) else {
        return;
    };
    let (Some(name), Some(len)) = (row["name"].as_str(), row["size"].as_u64()) else {
        return;
    };
    if !(1..=25 * 1024 * 1024).contains(&len) {
        return;
    }
    state.transfer = Some(Transfer {
        session: app.assistant.session_id.clone(),
        id: id.to_owned(),
        name: name.into(),
        len: len as usize,
        bytes: Vec::new(),
        purpose,
    });
    next(app);
}
impl Transfer {
    fn append(&mut self, v: &Value) -> Option<bool> {
        if v["id"] != self.id
            || v["name"] != self.name
            || v["offset"] != self.bytes.len()
            || v["size"] != self.len
        {
            return None;
        }
        let hex = v["hex"].as_str()?;
        if hex.len() != 2 * (self.len - self.bytes.len()).min(262144) {
            return None;
        }
        self.bytes.extend(Vec::<u8>::from_hex(hex).ok()?);
        if self.bytes.len() != self.len {
            return Some(false);
        }
        (v["sha256"] == sha256::Hash::hash(&self.bytes).to_string()).then_some(true)
    }
}
pub(super) fn reply(app: &mut App, r: &Reply) {
    guard(app);
    if !app
        .assistant
        .workspace
        .pending
        .as_ref()
        .is_some_and(|t| t.answers(app))
    {
        return;
    }
    let w = &mut app.assistant.workspace;
    w.pending = None;
    let Some(book) = w.book.clone() else { return };
    if r.error.is_some() {
        w.receipt = None;
        w.error = true;
        w.transfer = None;
        return;
    }
    if let Some(tr) = &mut w.transfer {
        match tr.append(&r.data) {
            None => {
                w.error = true;
                w.transfer = None;
                return;
            }
            Some(false) => {
                next(app);
                return;
            }
            Some(true) => {}
        }
        let Some(tr) = w.transfer.take() else { return };
        if super::front(app) != Some(super::Front::Files) || !super::panel_shown(app) {
            return;
        }
        match tr.purpose {
            Use::View => pdf::open_stored(app, book, tr.id, tr.name, Arc::new(tr.bytes)),
            Use::Attach => {
                if composer::attach_document(app, tr.name, Arc::new(tr.bytes)).is_some() {
                    super::open_panel(app)
                }
            }
            Use::Export(path) => {
                if export(&path, &tr.bytes).is_ok() {
                    crate::toastopen::file_saved(app, &path, "workspace-export")
                } else {
                    app.assistant.workspace.error = true
                }
            }
        }
    } else if let Some(files) = r.data["files"].as_array() {
        w.rows = files.clone();
        w.encrypted = r.data["encrypted"].as_bool();
        let rows = &w.rows;
        let kept = rows
            .iter()
            .filter_map(|v| Some((v["id"].as_str()?.to_owned(), v["name"].as_str()?.to_owned())))
            .collect();
        let receipt = w.receipt.take();
        super::pdf::reconcile_stored(app, kept);
        if let Some(id) = receipt
            && super::front(app) == Some(super::Front::Files)
        {
            if app.assistant.workspace.rows.iter().any(|r| r["id"] == id) {
                read(app, &id, Use::View)
            } else {
                app.assistant.workspace.error = true
            }
        }
    } else {
        w.deleting = None;
        w.editing = None;
        refresh(app)
    }
}

fn export(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn label(tk: &Tk, name: &str, glyph: &'static rune::Icon) -> El {
    row()
        .w_full()
        .min_w(0.)
        .center_y()
        .gap(tk.r(0.625))
        .child(ic(glyph, tk.r(1.), tk.muted_fg))
        .child(
            oneline::revealed(name.to_string(), Cut::Middle)
                .font(tk.tsm(500.))
                .color(tk.fg)
                .shrink()
                .min_w(0.),
        )
}
fn section(tk: &Tk, title: &str) -> El {
    text(t(title))
        .font(tk.txs(600.))
        .color(tk.muted_fg)
        .mt(tk.r(1.))
        .mb(tk.r(0.375))
        .role("heading")
}
fn hint(tk: &Tk, key: &str) -> El {
    text(t(key)).font(tk.txs(400.)).color(tk.muted_fg).w_full()
}
fn line(tk: &Tk) -> El {
    row()
        .w_full()
        .min_w(0.)
        .min_h(tk.r(2.5))
        .center_y()
        .gap(tk.r(0.25))
        .hover(tk.accent.alpha(0.5))
        .radius(tk.r(0.5))
}
fn stored(app: &App, tk: &Tk, i: usize, file: &Value) -> Option<El> {
    let id = file["id"].as_str()?.to_owned();
    let name = file["name"].as_str()?.to_owned();
    let size = composer::format_size(file["size"].as_u64()?);
    let w = &app.assistant.workspace;
    let key = format!("asst-kept-{i}");
    if w.editing.as_ref() == Some(&id) {
        let input = text_input(&w.name, tk.tsm(400.))
            .key("asst-file-name")
            .grow(1.)
            .min_w(0.)
            .single_line()
            .label(t("assistant:workspace.rename"))
            .color(tk.fg)
            .caret(tk.fg, tk.primary.alpha(0.3))
            .on_edit(|a: &mut App| &mut a.assistant.workspace.name);
        let confirm = icon_xs(tk,"asst-file-confirm",&I::CHECK,t("assistant:workspace.rename"))
            .on_press(move|a:&mut App|{
                request(a,json!({"action":"rename","id":id,"previous":name,"name":a.assistant.workspace.name.text.trim()}))
            });
        let cancel = icon_xs(
            tk,
            "asst-file-cancel",
            &I::X,
            t("assistant:workspace.cancel"),
        )
        .on_press(|a: &mut App| a.assistant.workspace.editing = None);
        return Some(line(tk).child(input).child(confirm).child(cancel));
    }
    if w.deleting.as_ref() == Some(&id) {
        return Some(
            line(tk)
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .child(label(tk, &name, &I::TRASH_2))
                        .child(hint(tk, "assistant:workspace.confirm")),
                )
                .child(
                    icon_xs(
                        tk,
                        "asst-remove-yes",
                        &I::CHECK,
                        t("assistant:workspace.remove"),
                    )
                    .on_press(move |a: &mut App| {
                        request(a, json!({"action":"delete","id":id,"previous":name}))
                    }),
                )
                .child(
                    icon_xs(tk, "asst-remove-no", &I::X, t("assistant:workspace.cancel"))
                        .on_press(|a: &mut App| a.assistant.workspace.deleting = None),
                ),
        );
    }
    let attach = id.clone();
    let rename = id.clone();
    let original = name.clone();
    let download = id.clone();
    let preview = pdf::previewable(&name);
    let mut title = col()
        .min_w(0.)
        .grow(1.)
        .gap(tk.r(0.125))
        .child(label(
            tk,
            &name,
            if preview { pdf::icon(&name) } else { &I::FILE },
        ))
        .child(
            text(size)
                .pl(tk.r(1.5))
                .font(tk.txs(400.))
                .color(tk.muted_fg),
        );
    if preview {
        let open = id.clone();
        title = title
            .key(format!("{key}-open"))
            .role("button")
            .label(name.clone())
            .on_press(move |a: &mut App| read(a, &open, Use::View));
    }
    Some(
        line(tk)
            .child(title)
            .child(
                icon_xs(
                    tk,
                    &format!("{key}-attach"),
                    &I::PAPERCLIP,
                    t("assistant:workspace.attach"),
                )
                .on_press(move |a: &mut App| read(a, &attach, Use::Attach)),
            )
            .child(
                icon_xs(
                    tk,
                    &format!("{key}-rename"),
                    &I::PENCIL,
                    t("assistant:workspace.rename"),
                )
                .on_press(move |a: &mut App| {
                    let w = &mut a.assistant.workspace;
                    w.editing = Some(rename.clone());
                    w.name = rune::TextEdit::new(&original);
                    w.deleting = None;
                }),
            )
            .child(
                icon_xs(
                    tk,
                    &format!("{key}-download"),
                    &I::DOWNLOAD,
                    t("assistant:workspace.export"),
                )
                .on_press(move |a: &mut App, tx: &mut Tx| {
                    let expected = chat::book_now(a);
                    let id = download.clone();
                    tx.save_file(
                        rune::FileDialogOptions {
                            title: t("assistant:workspace.export"),
                            file_name: Some(name.clone()),
                            ..Default::default()
                        },
                        move |a: &mut App, res, _| {
                            if let Ok(Some(path)) = res
                                && expected.as_ref().is_some_and(|b| permitted(a, b))
                            {
                                read(a, &id, Use::Export(path))
                            }
                        },
                    )
                }),
            )
            .child(
                icon_xs(
                    tk,
                    &format!("{key}-remove"),
                    &I::TRASH_2,
                    t("assistant:workspace.remove"),
                )
                .on_press(move |a: &mut App| {
                    a.assistant.workspace.deleting = Some(id.clone());
                    a.assistant.workspace.editing = None;
                }),
            ),
    )
}

pub(super) fn view(app: &App, tk: &Tk) -> El {
    let a = &app.assistant;
    let w = &a.workspace;
    let panel = col()
        .key("asst-workspace")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .role("tabpanel")
        .label(t("assistant:workspace.title"))
        .center()
        .px(tk.r(1.))
        .py(tk.r(1.));
    if app.prefs.hide_sensitive() || app.locked || !app.prefs.ai_features {
        return panel.child(hint(tk, "assistant:workspace.hidden"));
    }
    let Some(book) = chat::book_now(app).filter(|b| permitted(app, b)) else {
        return panel;
    };
    let current = w.book.as_ref() == Some(&book);
    let encrypted = current && w.encrypted == Some(true);
    let search = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .child(
            row()
                .grow(1.)
                .min_w(0.)
                .fill(tk.muted)
                .radius(tk.r(0.5))
                .px(tk.r(0.625))
                .h(tk.r(2.))
                .center_y()
                .gap(tk.r(0.5))
                .child(ic(&I::SEARCH, tk.r(0.875), tk.muted_fg))
                .child(
                    text_input(&w.query, tk.tsm(400.))
                        .key("asst-files-search")
                        .single_line()
                        .grow(1.)
                        .min_w(0.)
                        .color(tk.fg)
                        .caret(tk.fg, tk.primary.alpha(0.3))
                        .label(t("assistant:workspace.search"))
                        .placeholder(t("assistant:workspace.search"), tk.muted_fg)
                        .on_edit(|a: &mut App| &mut a.assistant.workspace.query),
                ),
        )
        .child(
            icon_xs(
                tk,
                "asst-files-add",
                &I::PLUS,
                t("assistant:composer.attach"),
            )
            .on_press(composer::attach_file),
        )
        .child(
            icon_xs(
                tk,
                "asst-files-reload",
                &I::REFRESH_CW,
                t("assistant:workspace.refresh"),
            )
            .on_press(refresh),
        );
    let query = w.query.text.trim().to_lowercase();
    let matches = |s: &str| s.to_lowercase().contains(&query);
    let mut list = col()
        .w_full()
        .grow(1.)
        .min_h(0.)
        .key("asst-files-scroll")
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
    if w.error {
        list = list.child(hint(tk, "assistant:workspace.error"));
    }
    list = list.child(section(tk, "assistant:workspace.current"));
    let mut count = 0;
    for (i, f) in a
        .files
        .iter()
        .chain(&a.chat_files)
        .filter(|f| f.book.as_ref() == Some(&book) && matches(&f.view.filename))
        .enumerate()
    {
        count += 1;
        let name = &f.view.filename;
        let mut title = col().grow(1.).min_w(0.).child(label(
            tk,
            name,
            if pdf::previewable(name) {
                pdf::icon(name)
            } else {
                &I::FILE
            },
        ));
        if let Some(snapshot) = &f.workbook {
            let weak = Arc::downgrade(&snapshot.0);
            title = title
                .key(format!("asst-local-{i}"))
                .role("button")
                .label(name.clone())
                .on_press(move |a: &mut App| pdf::open_workbook(a, &weak));
        }
        let mut item = line(tk).child(title);
        if encrypted && f.state != super::model::FileState::Uploading {
            let key = f.key.clone();
            item = item.child(
                icon_xs(
                    tk,
                    &format!("asst-file-keep-{i}"),
                    &I::SAVE,
                    t("assistant:workspace.keep"),
                )
                .on_press(move |a: &mut App| request(a, json!({"action":"keep","token":key}))),
            );
        }
        list = list.child(item);
    }
    if count == 0 {
        list = list.child(hint(
            tk,
            if query.is_empty() {
                "assistant:workspace.drop"
            } else {
                "assistant:workspace.noMatch"
            },
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for (i, name) in a
        .messages
        .iter()
        .flat_map(report::names)
        .filter(|n| {
            !n.starts_with("kassiber-workspace-")
                && matches(n)
                && report::allowed(app, n)
                && seen.insert(*n)
        })
        .enumerate()
    {
        if i == 0 {
            list = list.child(section(tk, "assistant:workspace.generated"))
        }
        let open = name.to_owned();
        let reveal = open.clone();
        list = list.child(
            line(tk)
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .child(label(tk, name, pdf::icon(name)))
                        .role("button")
                        .label(name.to_string())
                        .key(format!("asst-generated-{i}"))
                        .on_press(move |a: &mut App| {
                            super::open_panel(a);
                            report::open(a, &open)
                        }),
                )
                .child(
                    icon_xs(
                        tk,
                        &format!("asst-reveal-{i}"),
                        &I::FOLDER_OPEN,
                        crate::toastopen::reveal_label(crate::persist::file::Os::current()),
                    )
                    .on_press(move |a: &mut App| {
                        report::action(a, &reveal, crate::toastopen::Act::Reveal)
                    }),
                ),
        );
    }
    list = list.child(section(tk, "assistant:workspace.book"));
    if encrypted {
        let mut found = false;
        for (i, file) in w.rows.iter().enumerate() {
            if file["name"].as_str().is_some_and(matches)
                && let Some(item) = stored(app, tk, i, file)
            {
                found = true;
                list = list.child(item)
            }
        }
        if !found {
            list = list.child(hint(
                tk,
                if query.is_empty() {
                    "assistant:workspace.empty"
                } else {
                    "assistant:workspace.noMatch"
                },
            ));
        }
    } else if current && w.encrypted == Some(false) {
        list = list.child(hint(tk, "assistant:workspace.plain"));
    }
    if w.pending.is_some() {
        list = list.child(crate::ui::loading(tk.r(1.25), tk.muted_fg));
    }
    let mut content = col()
        .w_full()
        .max_w(tk.r(44.))
        .grow(1.)
        .min_h(0.)
        .child(search)
        .child(list);
    if encrypted {
        content = content.child(
            row()
                .gap(tk.r(0.5))
                .center_y()
                .pt(tk.r(0.75))
                .child(ic(&I::LOCK, tk.r(0.875), tk.muted_fg))
                .child(hint(tk, "assistant:workspace.private").shrink()),
        );
    }
    panel
        .on_drop_files(|a: &mut App, paths: &[std::path::PathBuf], _: &mut Tx| {
            composer::attach_paths(a, paths)
        })
        .child(content)
}

pub(super) fn scene(app: &mut App) {
    let book = chat::book_now(app);
    app.assistant.files = super::synthetic::files();
    for f in &mut app.assistant.files {
        f.book = book.clone();
    }
    app.assistant.workspace = State {
        book,
        encrypted: Some(true),
        rows: vec![
            json!({"name":"Reconciliation.xlsx","id":"one","size":41232}),
            json!({"name":"Payments.csv","id":"two","size":3501}),
            json!({"name":"Annual statement.pdf","id":"three","size":208544}),
        ],
        ..Default::default()
    };
    app.assistant.front = super::Front::Files;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn verify_identity_offset_and_digest_before_using_bytes() {
        let mut transfer = Transfer {
            session: None,
            id: "a".into(),
            name: "a.csv".into(),
            len: 1,
            bytes: vec![],
            purpose: Use::View,
        };
        let mut v = json!({"name":"a.csv","id":"b","offset":0,"size":1,"hex":"41","sha256":sha256::Hash::hash(b"A").to_string()});
        assert_eq!(transfer.append(&v), None);
        v["id"] = json!("a");
        v["offset"] = json!(1);
        assert_eq!(transfer.append(&v), None);
        v["offset"] = json!(0);
        assert_eq!(transfer.append(&v), Some(true));
        transfer.bytes.clear();
        v["hex"] = json!("42");
        assert_eq!(transfer.append(&v), None);
    }
    #[test]
    fn preview_is_local_and_invalidated_on_lock() {
        let mut app = chat::tests::ready_app();
        let book = chat::book_now(&app).unwrap();
        app.assistant.workspace.book = Some(book.clone());
        pdf::open_stored(
            &mut app,
            book,
            "id".into(),
            "data.csv".into(),
            Arc::new(b"a,b\n1,2".to_vec()),
        );
        assert!(pdf::active(&app));
        assert!(app.assistant.files.is_empty());
        app.locked = true;
        guard(&mut app);
        app.locked = false;
        assert!(!pdf::active(&app));
        assert!(app.assistant.workspace.book.is_none());
    }

    fn respond(app: &mut App, data: Value) {
        let id = app
            .pending
            .iter()
            .find(|(_, (_, kind, _))| kind == "ui.chat.workspace")
            .unwrap()
            .0
            .clone();
        crate::app::tests::drop_answers(app);
        crate::app::tests::answer(app, &id, "ui.chat.workspace", data);
        app.pump();
        assert!(app.read("ui.chat.workspace").is_none());
    }
    #[test]
    fn only_explicit_attachment_stages_a_copy_and_never_sends() {
        let mut app = chat::tests::ready_app();
        super::super::open_panel(&mut app);
        super::super::set_front(&mut app, super::super::Front::Files);
        let row = json!({"name":"a.csv","id":"a","size":1});
        respond(&mut app, json!({"encrypted":true,"files":[row]}));
        assert_eq!(app.assistant.workspace.rows.len(), 1);
        assert!(app.assistant.files.is_empty());
        read(&mut app, "a", Use::Attach);
        respond(
            &mut app,
            json!({"name":"a.csv","id":"a","size":1,"offset":0,"hex":"41","sha256":sha256::Hash::hash(b"A").to_string()}),
        );
        assert_eq!(app.assistant.files.len(), 1);
        assert!(app.sent.iter().all(|(k, _)| k != "ai.chat"));
        assert!(super::super::assistant_in_view(&app));
    }
    #[test]
    fn export_never_replaces_an_existing_file() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("copy.csv");
        export(&path, b"first").unwrap();
        assert!(export(&path, b"second").is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"first");
    }
}
