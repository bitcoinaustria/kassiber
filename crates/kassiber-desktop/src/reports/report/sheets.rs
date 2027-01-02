//! The export pane owns one read-only table preview. A late reply or a
//! background decode cannot restore an earlier book, format or privacy choice.
use super::{App, El, Fmt, Reply, Tk, Tx, json, print, t};
use crate::app::Ticket;
use crate::reports::viewer::{document, saved::Saved, workbook::SheetControls};
use rune::{col, text};

pub(super) struct Preview {
    selection: print::Selection,
    ticket: Option<Ticket>,
    doc: Saved,
    draft: bool,
}

pub(super) fn supported(fmt: Fmt) -> bool {
    matches!(
        fmt,
        Fmt::Xlsx | Fmt::Csv | Fmt::WealthCsv | Fmt::WealthXlsx | Fmt::YearHandoff
    )
}

fn desired(app: &App) -> Option<print::Selection> {
    let ui = &app.reports.report;
    let fmt = ui.dialog.filter(|f| supported(*f))?;
    let data = ui.current()?.ready()?;
    if ui.active.is_some()
        || super::waiting_for_journals(app)
        || ui.year.is_some_and(|year| data["year"] != year)
        || (matches!(fmt, Fmt::Xlsx | Fmt::Csv)
            && !ui.full_report
            && super::model::region(data["jurisdictionCode"].as_str().unwrap_or(""))
                == super::model::Region::At
            && data["e1kvApplies"] == false)
    {
        return None;
    }
    print::table_selection(app, fmt)
}

pub(super) fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let selection = desired(app);
    if app.reports.report.tables.as_ref().map(|p| &p.selection) == selection.as_ref() {
        return app
            .reports
            .report
            .tables
            .as_mut()
            .is_some_and(|p| p.doc.poll(tx));
    }
    app.reports.report.tables = selection.map(|selection| {
        let args = json!({"report":selection.report,"options":selection.original,"page":1,"expected_scope":selection.scope});
        let ticket = app.send_ticket("ui.reports.preview_layout", args, "reports.print.tables");
        Preview { selection, ticket: Some(ticket), doc: Saved::default(), draft: false }
    });
    true
}

pub(super) fn reply(app: &mut App, r: &Reply) {
    let Some(p) = app.reports.report.tables.as_ref() else {
        return;
    };
    if !p.ticket.as_ref().is_some_and(|t| t.answers(app))
        || desired(app).as_ref() != Some(&p.selection)
    {
        return;
    }
    let p = app.reports.report.tables.as_mut().unwrap();
    p.ticket = None;
    if r.error.is_none()
        && r.kind == "ui.reports.preview_layout"
        && r.data["report"] == p.selection.report
        && let Some(hex) = r.data["table_hex"]
            .as_str()
            .filter(|s| s.len() <= 8 * 1024 * 1024)
    {
        p.draft = r.data["draft"] == true;
        p.doc = Saved::preview(hex.to_owned(), p.selection.report.ends_with("_csv"));
    }
}

fn active(app: &App) -> Option<&Preview> {
    let p = app.reports.report.tables.as_ref()?;
    (desired(app).as_ref() == Some(&p.selection)).then_some(p)
}

pub(super) fn draft(app: &App) -> bool {
    active(app).is_some_and(|p| p.draft)
}

fn controls(a: &App) -> SheetControls {
    let mut c = SheetControls {
        current: |a| {
            active(a)?;
            a.reports.report.tables.as_mut()?.doc.grid.as_mut()
        },
        ask: None,
    };
    if crate::assistant::chat_available(a) && !a.prefs.hide_sensitive() {
        c.ask = Some(|a, tx, id, index, s| {
            let Some(p) = active(a) else { return };
            let title = if p.draft {
                "draft-report.xlsx"
            } else {
                "report.xlsx"
            };
            if let Some((name, bytes, reference)) = document::range(&p.doc, id, index, s, title) {
                a.reports.report.split.maximized = false;
                crate::assistant::draft_document(a, tx, name, bytes, Some(reference));
            }
        });
    }
    c
}
pub(crate) fn key(a: &mut App, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    !a.prefs.hide_sensitive()
        && a.reports.report.popup.is_none()
        && !(crate::assistant::assistant_in_view(a) && a.assistant.draft.focused)
        && controls(a).key(a, ev, tx)
}
pub(super) fn view(app: &App, tk: &Tk, title: &str, width: f32, height: f32) -> El {
    let p = active(app);
    if let Some(table) = p.and_then(|p| p.doc.grid.as_ref()) {
        return controls(app).view(tk, table, title, width, height);
    }
    let loading = p.is_none_or(|p| p.ticket.is_some() || p.doc.loading());
    let invalid = app
        .reports
        .report
        .dialog
        .is_some_and(|fmt| !app.reports.report.valid_selection(fmt));
    col()
        .size(width, height)
        .center()
        .fill(tk.chrome)
        .padding(tk.r(1.))
        .child(
            text(t(if invalid {
                "reports:files.walletPicker.choose"
            } else if loading {
                "reports:print.loading"
            } else {
                "reports:print.failed"
            }))
            .font(tk.tsm(500.))
            .color(tk.muted_fg)
            .wrap(),
        )
}
