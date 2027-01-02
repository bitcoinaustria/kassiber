//! Inline edits are proposals. The core validates every one against the
//! original file, and a pending edit can never be submitted as an import.
use super::{change, model, st, stm};
use crate::{
    app::App,
    i18n::{t, tr},
    theme::Tk,
    ui::button::{Size, Variant, button},
};
use rune::{El, TextEdit, Tx, row, text, text_input};
use serde_json::{Value, json};
pub(super) struct Edit {
    column: usize,
    row: Option<usize>,
}
pub(super) fn clear(s: &mut super::State) {
    s.edit = None;
    s.focus_edit = false;
    s.edit_text = TextEdit::new("");
}
pub(super) fn value(plan: &Value, row: usize, column: usize) -> Option<&str> {
    plan["corrections"]["cells"]
        .as_array()?
        .iter()
        .find(|e| e["row"] == row && e["column"] == column)?["value"]
        .as_str()
}
pub(super) fn begin(app: &mut App, column: usize, row: Option<usize>) {
    if super::busy(app) || st(app).asked.is_some() || app.prefs.hide_sensitive() {
        return;
    }
    let s = stm(app);
    s.menu = None;
    let input = row
        .and_then(|r| value(&s.plan, r, column))
        .or_else(|| {
            let number = row?;
            let raw = s.answer.as_ref()?.rows.iter().find(|r| r.row == number)?;
            raw.cells.get(column).map(String::as_str)
        })
        .unwrap_or_default();
    s.edit_text = TextEdit::new(input);
    s.focus_edit = true;
    s.edit = Some(Edit { column, row });
}

pub(super) fn save(app: &mut App) {
    if super::busy(app) || st(app).asked.is_some() || app.prefs.hide_sensitive() {
        return;
    }
    let s = st(app);
    let (Some(edit), Some(answer)) = (&s.edit, &s.answer) else {
        return;
    };
    let text = s.edit_text.text.trim();
    if text.is_empty() {
        return;
    }
    let index = edit.column;
    if let Some(row) = edit.row {
        let mut plan = s.plan.clone();
        let mut cells = plan["corrections"]["cells"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        cells.retain(|v| v["row"] != row || v["column"] != index);
        cells.push(json!({"row":row,"column":index,"value":text}));
        plan["corrections"] = json!({"digest":answer.digest,"cells":cells});
        change(app, plan);
    } else if let Some(column) = answer.columns.iter().find(|c| c.index == index) {
        let choice = model::Choice {
            field: column.field.clone(),
            unit: Some(text.to_owned()),
        };
        super::set_column(app, index, &choice);
    }
}

pub(super) fn view(app: &App, tk: &Tk) -> Option<El> {
    let s = st(app);
    if app.prefs.hide_sensitive() {
        return None;
    }
    let e = s.edit.as_ref()?;
    let header = &s
        .answer
        .as_ref()?
        .columns
        .iter()
        .find(|c| c.index == e.column)?
        .header;
    let title = if let Some(row) = e.row {
        tr(
            "connections:columns.replaceNumber",
            &[("row", &row.to_string()), ("column", header)],
        )
    } else {
        tr("connections:columns.fixedTicker", &[("column", header)])
    };
    Some(
        row()
            .key("columns-edit")
            .w_full()
            .flex_wrap()
            .center_y()
            .gap(tk.r(0.5))
            .child(text(title.clone()).font(tk.tsm(500.)).color(tk.fg).wrap())
            .child(
                row()
                    .w(tk.r(10.))
                    .h(tk.r(2.))
                    .center_y()
                    .radius(tk.r(0.375))
                    .border(1., tk.input)
                    .child(
                        text_input(&s.edit_text, tk.tsm(400.))
                            .key("columns-edit-value")
                            .color(tk.fg)
                            .label(title)
                            .single_line()
                            .px(tk.r(0.5))
                            .grow(1.)
                            .min_w(0.)
                            .caret(tk.fg, tk.primary.alpha(0.3))
                            .on_edit(|a: &mut App| &mut stm(a).edit_text)
                            .on_submit(|a: &mut App, _: &mut Tx| save(a)),
                    ),
            )
            .child(
                button(
                    tk,
                    "columns-edit-apply",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("connections:columns.applyEdit"),
                    !s.edit_text.text.trim().is_empty(),
                )
                .on_press(save),
            )
            .child(
                button(
                    tk,
                    "columns-edit-cancel",
                    Variant::Ghost,
                    Size::Sm,
                    None,
                    &t("common:actions.cancel"),
                    true,
                )
                .on_press(|a: &mut App| clear(stm(a))),
            ),
    )
}
