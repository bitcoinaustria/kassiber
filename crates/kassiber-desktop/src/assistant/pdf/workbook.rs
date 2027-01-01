//! A selection references the live attachment. Only coordinates enter the draft.
use super::{active, current, grid::Selection};
use crate::app::App;
use crate::i18n::{t, tr};
use crate::reports::viewer::table::Table;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};
use rune::{El, KeyEvent, Tx, row, text};

const SELECT: rune::Icon = rune::Icon {
    name: "ask-about-cells",
    view: 24.,
    body: r#"<path d="M3 8V5a2 2 0 0 1 2-2h3m5 0h3a2 2 0 0 1 2 2v3M3 13v3a2 2 0 0 0 2 2h3m3-7 10 4-4 2-2 4z" stroke="currentColor" fill="none" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

fn ask(app: &mut App, tx: &mut Tx, id: u64, index: usize, selection: Selection) {
    if !active(app) || !super::super::assistant_in_view(app) {
        return;
    }
    let tabs = &app.assistant.thread.pdf;
    let Some(tab) = tabs.items.get(tabs.current) else {
        return;
    };
    let Some(snapshot) = tab.upload.clone() else {
        return;
    };
    if !tab
        .doc
        .grid
        .as_ref()
        .is_some_and(|g| g.id == id && g.selected == index && g.selection == Some(selection))
    {
        return;
    }
    let reference = tr(
        "assistant:pdf.range",
        &[
            ("sheet", &(index + 1).to_string()),
            ("range", &selection.address()),
        ],
    );
    super::super::quote::mark_range(app, snapshot, reference);
    let tabs = &mut app.assistant.thread.pdf;
    tabs.split.maximized = false;
    tabs.chat = true;
    tabs.menu = None;
    tx.focus("asst-input-panel", true);
}

pub(super) fn key(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if !active(app) {
        return false;
    }
    let Some(g) = current(app)
        .and_then(|d| d.grid.as_mut())
        .filter(|g| g.interactive)
    else {
        return false;
    };
    if ev.is_command('+') || ev.is_command('=') || ev.is_command('-') || ev.is_command('0') {
        g.zoom = if ev.is_command('0') {
            100
        } else {
            (g.zoom + if ev.is_command('-') { -10 } else { 10 }).clamp(70, 160)
        };
        return true;
    }
    let Some(s) = g.selection else { return false };
    if ev.mods.shift && ev.is_command('x') {
        let (id, index) = (g.id, g.selected);
        ask(app, tx, id, index, s);
        return true;
    }
    if ev.is_command('c') {
        if let Some(value) = s.copy(g) {
            tx.copy(value);
        }
        return true;
    }
    false
}

pub(super) fn bar(tk: &Tk, g: &Table, h: f32, width: f32) -> El {
    use crate::assistant::panel::icon_xs;
    let sheet = &g.sheets[g.selected];
    let id = g.id;
    let index = g.selected;
    let mut bar = row()
        .h(h)
        .w_full()
        .center_y()
        .gap(tk.r(0.375))
        .px(tk.r(0.5))
        .shrink_by(0.)
        .border_sides([0., 0., 1., 0.], tk.border);
    let address = g.selection.map(Selection::address).unwrap_or_default();
    let value = g
        .selection
        .and_then(|s| {
            let [r, c] = s.start;
            sheet
                .formulas
                .get(&(r, c))
                .or_else(|| sheet.rows.get(r)?.get(c))
        })
        .cloned()
        .unwrap_or_default();
    bar = bar
        .child(
            text(address)
                .font(tk.txs(500.).features("'tnum' 1"))
                .color(tk.fg)
                .single_line(),
        )
        .child(text("ƒx").font(tk.txs(500.)).color(tk.muted_fg))
        .child(
            text(value.clone())
                .min_w(0.)
                .w(0.)
                .grow(1.)
                .font(tk.txs(400.))
                .color(tk.fg)
                .truncate()
                .single_line()
                .help_when_truncated(value),
        );
    if let Some(s) = g.selection {
        let label = t("assistant:pdf.askRange");
        let control = if width < tk.r(30.) {
            icon_xs(tk, "asst-ask-range", &SELECT, label)
        } else {
            button(
                tk,
                "asst-ask-range",
                Variant::Default,
                Size::Xs,
                Some(&SELECT),
                &label,
                true,
            )
            .radius(tk.r(1.))
        };
        bar = bar.child(control.on_press(move |a: &mut App, tx: &mut Tx| ask(a, tx, id, index, s)));
    }
    for (delta, key, icon) in [
        (-10, "out", &crate::icons::MINUS),
        (10, "in", &crate::icons::PLUS),
    ] {
        if delta > 0 {
            bar = bar.child(
                button(
                    tk,
                    "asst-grid-reset",
                    Variant::Ghost,
                    Size::Xs,
                    None,
                    &format!("{}%", g.zoom),
                    true,
                )
                .on_press(move |a: &mut App| {
                    if let Some(g) = current(a)
                        .and_then(|d| d.grid.as_mut())
                        .filter(|g| g.id == id)
                    {
                        g.zoom = 100;
                    }
                }),
            );
        }
        bar = bar.child(
            icon_xs(
                tk,
                &format!("asst-grid-{key}"),
                icon,
                t(if delta > 0 {
                    "assistant:pdf.zoomIn"
                } else {
                    "assistant:pdf.zoomOut"
                }),
            )
            .disabled(!(70..=160).contains(&(g.zoom + delta)))
            .on_press(move |a: &mut App| {
                if let Some(g) = current(a)
                    .and_then(|d| d.grid.as_mut())
                    .filter(|g| g.id == id)
                {
                    g.zoom = (g.zoom + delta).clamp(70, 160);
                }
            }),
        );
    }
    bar
}
