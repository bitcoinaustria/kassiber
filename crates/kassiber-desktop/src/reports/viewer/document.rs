//! Full-page snapshot for a selected import or a saved report. The route
//! stays mounted in state, so closing the file returns to the same review.
use super::{Controls, grid::Selection, saved::Saved, workbook::SheetControls};
use crate::{
    app::App,
    i18n::{t, tr},
    icons as I,
    theme::Tk,
    ui::button::{Size, Variant, button},
};
use rune::{Cx, El, KeyEvent, Tx, col, row, text};
use std::path::PathBuf;

pub(crate) struct Document {
    name: String,
    route: String,
    generation: u64,
    doc: Saved,
    external: Option<crate::toastopen::Saved>,
}
fn visible(a: &App) -> bool {
    !a.locked && !a.switching() && !a.prefs.hide_sensitive() && !a.shell.settings_open
}
pub(crate) fn active(a: &App) -> bool {
    visible(a)
        && a.reports
            .document
            .as_ref()
            .is_some_and(|d| d.route == a.route.path() && d.generation == a.book_generation)
}
pub(crate) fn open(a: &mut App, path: PathBuf, external: Option<crate::toastopen::Saved>) -> bool {
    let Some(name) = path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| crate::assistant::previewable(n))
    else {
        return false;
    };
    if !visible(a) {
        return true;
    }
    let name = name.to_owned();
    let Some(doc) = Saved::open(path) else {
        return true;
    };
    if crate::assistant::expanded(a) {
        crate::assistant::hide_panel(a)
    }
    a.reports.document = Some(Document {
        name,
        route: a.route.path().to_owned(),
        generation: a.book_generation,
        doc,
        external,
    });
    true
}
fn close(a: &mut App) {
    a.reports.document = None
}
pub(crate) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    if !active(a) {
        return a.reports.document.take().is_some();
    }
    a.reports.document.as_mut().unwrap().doc.poll(tx)
}
fn current(a: &mut App) -> Option<&mut Saved> {
    if !active(a) {
        return None;
    }
    Some(&mut a.reports.document.as_mut()?.doc)
}
fn controls() -> Controls {
    Controls {
        close,
        viewer: |a| current(a)?.viewer.as_mut(),
        request: |a, p| {
            if let Some(d) = current(a) {
                d.request(p)
            }
        },
        zoom: |a, z| {
            if let Some(v) = current(a).and_then(|d| d.viewer.as_mut()) {
                v.set_zoom(z)
            }
        },
    }
}
pub(crate) fn range(
    doc: &Saved,
    id: u64,
    index: usize,
    selection: Selection,
    name: &str,
) -> Option<(String, std::sync::Arc<Vec<u8>>, String)> {
    let g = doc.grid.as_ref()?;
    if g.id != id || g.selected != index || g.selection != Some(selection) {
        return None;
    }
    let sheet = if doc.member_name().is_some() {
        1
    } else {
        index + 1
    };
    let reference = tr(
        "assistant:pdf.range",
        &[
            ("sheet", &sheet.to_string()),
            ("range", &selection.address()),
        ],
    );
    Some((
        doc.member_name().unwrap_or(name).to_owned(),
        doc.attachment()?.clone(),
        reference,
    ))
}
fn sheets(a: &App) -> SheetControls {
    let mut c = SheetControls {
        current: |a| current(a)?.grid.as_mut(),
        ask: None,
    };
    if crate::assistant::chat_available(a) {
        c.ask = Some(|a, tx, id, index, s| {
            if !active(a) {
                return;
            }
            let d = a.reports.document.as_ref().unwrap();
            if let Some((name, bytes, reference)) = range(&d.doc, id, index, s, &d.name) {
                crate::assistant::draft_document(a, tx, name, bytes, Some(reference));
            }
        });
    }
    c
}
pub(crate) fn key(a: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if !active(a) || crate::assistant::expanded(a) {
        return false;
    }
    if ev.key == rune::Key::Escape {
        close(a);
        return true;
    }
    if crate::assistant::assistant_in_view(a) && a.assistant.draft.focused {
        return false;
    }
    if sheets(a).key(a, ev, tx) {
        return true;
    }
    if let Some(action) = current(a).and_then(|d| d.viewer.as_ref()?.shortcut(ev)) {
        action.apply(a, controls());
        return true;
    }
    false
}
pub(crate) fn view(a: &App, cx: &Cx<App>, tk: &Tk) -> El {
    let d = a.reports.document.as_ref().unwrap();
    let [w, h] = cx.layout_size("app-main").unwrap_or([
        crate::shell::content_width(a, cx, tk),
        crate::shell::window_h(a) - tk.r(3.),
    ]);
    let height = (h - tk.r(2.5)).max(1.);
    let mut bar = row()
        .w_full()
        .h(tk.r(2.5))
        .px(tk.r(0.5))
        .gap(tk.r(0.5))
        .center_y()
        .child(
            button(
                tk,
                "document-close",
                Variant::Ghost,
                Size::Sm,
                Some(&I::X),
                &t("common:actions.close"),
                true,
            )
            .on_press(close),
        )
        .child(
            text(d.name.clone())
                .font(tk.tsm(500.))
                .color(tk.fg)
                .grow(1.)
                .min_w(0.)
                .single_line()
                .truncate(),
        );
    if let Some(saved) = d.external.clone() {
        bar = bar.child(
            crate::assistant::panel::icon_xs(
                tk,
                "document-external",
                &I::EXTERNAL_LINK,
                t("assistant:pdf.external"),
            )
            .on_press(move |a: &mut App| crate::toastopen::external(a, &saved)),
        );
    }
    if crate::assistant::chat_available(a)
        && let Some(bytes) = d.doc.attachment()
    {
        let snapshot = std::sync::Arc::downgrade(bytes);
        bar = bar.child(
            crate::assistant::panel::icon_xs(
                tk,
                "document-ask",
                &I::MESSAGE_SQUARE_PLUS,
                t("assistant:pdf.add"),
            )
            .on_press(move |a: &mut App, tx: &mut Tx| {
                if !active(a) {
                    return;
                }
                let d = a.reports.document.as_ref().unwrap();
                if let Some(b) = d
                    .doc
                    .attachment()
                    .filter(|b| snapshot.ptr_eq(&std::sync::Arc::downgrade(b)))
                {
                    crate::assistant::draft_document(
                        a,
                        tx,
                        d.doc.member_name().unwrap_or(&d.name).to_owned(),
                        b.clone(),
                        None,
                    );
                }
            }),
        );
    }
    let page = if let Some(table) = &d.doc.grid {
        sheets(a).view(tk, table, &d.name, w, height)
    } else if let Some(v) = d.doc.viewer.as_ref().filter(|v| !v.failed()) {
        v.embedded(tk, controls(), w, height)
    } else {
        col().size(w, height).center().child(
            text(t(if d.doc.loading() {
                "reports:print.loading"
            } else {
                "reports:print.failed"
            }))
            .color(tk.muted_fg),
        )
    };
    col().size(w, h).child(bar).child(page)
}

#[test]
fn opened_csv_keeps_rows_and_snapshot_until_privacy_changes() {
    use std::{
        fs,
        time::{Duration, Instant},
    };
    let mut a = crate::app::tests::quiet_app();
    a.prefs.ai_features = false;
    a.route = crate::app::Route("/imports".into());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap().join("viewer.csv");
    let data = b"date,amount\n2026-04-04,1250\n";
    fs::write(&path, data).unwrap();
    assert!(open(&mut a, path.clone(), None));
    let end = Instant::now() + Duration::from_secs(3);
    while a.reports.document.as_ref().unwrap().doc.loading() {
        assert!(Instant::now() < end);
        poll(&mut a, &mut Tx::default());
        std::thread::sleep(Duration::from_millis(5));
    }
    fs::write(&path, b"replaced").unwrap();
    fs::remove_file(path).unwrap();
    assert!(sheets(&a).ask.is_none());
    let doc = current(&mut a).unwrap();
    let g = doc.grid.as_mut().unwrap();
    let s = Selection {
        start: [1, 1],
        end: [1, 1],
    };
    g.selection = Some(s);
    assert_eq!(s.copy(g).as_deref(), Some("1250"));
    let id = g.id;
    assert!(range(doc, id + 1, 0, s, "record.csv").is_none());
    let (_, bytes, reference) = range(doc, id, 0, s, "record.csv").unwrap();
    assert_eq!(bytes.as_slice(), data);
    assert!(reference.contains("B2"));
    a.locked = true;
    assert!(!active(&a));
    poll(&mut a, &mut Tx::default());
    assert!(a.reports.document.is_none());
}
