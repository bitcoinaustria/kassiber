//! A virtualized grid for the local snapshot. CSV uses the report header,
//! Excel keeps worksheet coordinates (including blank cells).
use crate::app::App;
use crate::i18n::t;
use crate::reports::viewer::table::Table;
use crate::theme::Tk;
use rune::{El, GrowthSpec, Key, KeyEvent, Tx, col, row, text};
use rune_kit::{ScrollBar, ScrollBarStyle};
use std::borrow::Cow;

fn letters(mut n: usize) -> String {
    let mut name = String::new();
    while n > 0 {
        n -= 1;
        name.insert(0, (b'A' + (n % 26) as u8) as char);
        n /= 26;
    }
    name
}

type Current = fn(&mut App) -> Option<&mut Table>;

fn switch(current: Current, id: u64, a: &mut App, index: usize, tx: &mut Tx) {
    if let Some(grid) = current(a).filter(|g| g.id == id)
        && index < grid.sheets.len()
    {
        grid.selected = index;
        let key = format!("asst-sheet-{index}");
        tx.focus(key.clone(), true);
        tx.scroll_into_view_in("asst-sheets", key);
    }
}

fn tabs(tk: &Tk, grid: &Table, current: Current) -> El {
    let id = grid.id;
    let active = grid.selected;
    let mut tabs = row()
        .key("asst-sheets")
        .min_w(0.)
        .grow(1.)
        .h_full()
        .center_y()
        .role("tablist")
        .label(t("assistant:pdf.sheets"))
        .scroll_x()
        .child(
            rune::el()
                .absolute(0., 0.)
                .key(format!("sheet-active-{}-{active}", grid.id))
                .on_mount(move |_: &mut App, tx| {
                    tx.scroll_into_view_in("asst-sheets", format!("asst-sheet-{active}"));
                }),
        );
    let count = grid.sheets.len();
    for (i, sheet) in grid.sheets.iter().enumerate() {
        let selected = i == grid.selected;
        tabs = tabs.child(
            row()
                .key(format!("asst-sheet-{i}"))
                .h_full()
                .shrink_by(0.)
                .px(tk.r(0.875))
                .center_y()
                .role("tab")
                .checked(selected)
                .focusable(selected)
                .label(sheet.name.clone())
                .hover(tk.accent)
                .border_sides(
                    [2., 0., 0., 0.],
                    if selected {
                        tk.primary
                    } else {
                        rune::Color::TRANSPARENT
                    },
                )
                .on_press(move |a: &mut App, tx: &mut Tx| switch(current, id, a, i, tx))
                .on_key(move |a: &mut App, e: &KeyEvent, tx: &mut Tx| {
                    if e.mods.alt || e.mods.ctrl || e.mods.cmd || e.mods.shift {
                        return false;
                    }
                    let j = match e.key {
                        Key::Left => (i + count - 1) % count,
                        Key::Right => (i + 1) % count,
                        Key::Home => 0,
                        Key::End => count - 1,
                        _ => return false,
                    };
                    switch(current, id, a, j, tx);
                    true
                })
                .child(
                    text(sheet.name.clone())
                        .font(tk.txs(500.))
                        .color(if selected { tk.fg } else { tk.muted_fg })
                        .single_line(),
                ),
        );
    }
    let mut bar = row()
        .w_full()
        .h(tk.r(2.25))
        .center_y()
        .shrink_by(0.)
        .border_sides([1., 0., 0., 0.], tk.border);
    if count > 3 {
        for (dir, glyph, dx, label) in [
            (
                "left",
                &crate::icons::CHEVRON_LEFT,
                -1.,
                t("assistant:pdf.left"),
            ),
            (
                "right",
                &crate::icons::CHEVRON_RIGHT,
                1.,
                t("assistant:pdf.right"),
            ),
        ] {
            let step = dx * tk.r(12.);
            bar = bar.child(
                crate::ui::button::icon_button(
                    tk,
                    format!("asst-sheet-{dir}"),
                    crate::ui::button::Variant::Ghost,
                    tk.r(1.75),
                    glyph,
                    tk.r(0.875),
                    label,
                )
                .on_press(move |_: &mut App, tx: &mut Tx| {
                    tx.scroll_by_f64("asst-sheets", Some(step.into()), None)
                }),
            );
        }
    }
    bar.child(tabs)
}

pub(crate) fn view(
    current: Current,
    tk: &Tk,
    grid: &Table,
    name: &str,
    width: f32,
    height: f32,
) -> El {
    let sheet = grid.sheets[grid.selected].clone();
    let frozen = sheet.frozen_header && !sheet.rows.is_empty();
    let first = usize::from(grid.csv || frozen);
    let n = sheet.rows.len().saturating_sub(first);
    let row_h = tk.r(1.75);
    let index_w = tk.r(3.25);
    let mut widths: Vec<_> = sheet
        .widths
        .iter()
        .map(|&len| tk.r((len as f32 * 0.49 + 1.5).clamp(5., 21.)))
        .collect();
    // Keep summary values visible when only the long text columns would
    // force a horizontal scroll. Wide ledgers retain their natural widths.
    let available = (width - index_w).max(0.);
    let natural = widths.iter().sum::<f32>();
    let floor = tk.r(if widths.len() <= 4 { 8. } else { 13. });
    let slack = widths.iter().map(|w| (w - floor).max(0.)).sum::<f32>();
    if natural > available && natural - available <= slack {
        for w in &mut widths {
            *w -= (*w - floor).max(0.) * ((natural - available) / slack);
        }
    }
    let total = (widths.iter().sum::<f32>() + index_w).max(width);
    let mut header = row()
        .w(total)
        .h(row_h)
        .shrink_by(0.)
        .fill(tk.chrome)
        .role("row")
        .border_sides([0., 0., 1., 0.], tk.border)
        .child(
            row()
                .w(index_w)
                .h_full()
                .sticky_left(0.)
                .fill(tk.chrome)
                .border_sides([0., 1., 0., 0.], tk.border),
        );
    for (c, &w) in widths.iter().enumerate() {
        let title = if grid.csv {
            sheet.rows[0].get(c).filter(|s| !s.is_empty()).cloned()
        } else {
            None
        }
        .unwrap_or_else(|| letters(c + 1));
        let mut cell = row()
            .w(w)
            .h_full()
            .px(tk.r(0.625))
            .center_y()
            .role("columnheader")
            .label(title.clone())
            .border_sides([0., 1., 0., 0.], tk.border);
        if !grid.csv {
            cell = cell.justify_center();
        }
        header = header.child(
            cell.child(
                text(title.clone())
                    .font(tk.txs(500.))
                    .color(tk.muted_fg)
                    .single_line()
                    .min_w(0.)
                    .truncate()
                    .help_when_truncated(title),
            ),
        );
    }
    let id = grid.id;
    let selected = grid.selected;
    let tk2 = tk.clone();
    let grid_csv = grid.csv;
    let render_row = move |i: usize, heading: bool| {
        let tk = &tk2;
        let cells = &sheet.rows[i + usize::from(grid_csv)];
        let mut line = row()
            .w(total)
            .h(row_h)
            .role("row")
            .fill(if heading {
                tk.chrome
            } else if i % 2 == 1 {
                tk.muted.alpha(0.28)
            } else {
                tk.background
            })
            .border_sides([0., 0., 1., 0.], tk.border)
            .child(
                row()
                    .w(index_w)
                    .h_full()
                    .sticky_left(0.)
                    .px(tk.r(0.5))
                    .center_y()
                    .justify_end()
                    .role("rowheader")
                    .fill(tk.chrome)
                    .border_sides([0., 1., 0., 0.], tk.border)
                    .child(
                        text((i + 1).to_string())
                            .font(tk.txs(400.).features("'tnum' 1"))
                            .color(tk.muted_fg),
                    ),
            );
        for (c, &w) in widths.iter().enumerate() {
            let mut cell = row()
                .w(w)
                .h_full()
                .px(tk.r(0.625))
                .center_y()
                .role(if heading { "columnheader" } else { "cell" })
                .border_sides([0., 1., 0., 0.], tk.border);
            if let Some(v) = cells.get(c).filter(|s| !s.is_empty()) {
                if v.chars()
                    .all(|c| c.is_ascii_digit() || ".,-+ %".contains(c))
                {
                    cell = cell.justify_end();
                }
                cell = cell.child(
                    text(v.clone())
                        .font(
                            tk.txs(if heading { 500. } else { 400. })
                                .features("'tnum' 1"),
                        )
                        .color(tk.fg)
                        .single_line()
                        .selectable(true)
                        .truncate()
                        .min_w(0.)
                        .help_when_truncated(v.clone()),
                );
            }
            line = line.child(cell);
        }
        line
    };
    let mut headings = col().w(total).shrink_by(0.).sticky_top(0.).child(header);
    if frozen {
        headings = headings.child(render_row(0, true));
    }
    let body = col()
        .key(format!("asst-cells-{id}-{selected}"))
        .w(total)
        .growth(GrowthSpec::default())
        .virtual_rows(
            n,
            row_h,
            |_: &App, i| Cow::Owned(format!("sheet-row-{i}")),
            move |_: &App, i| render_row(i + usize::from(frozen), false),
        );
    let [x, y] = grid.scroll[selected];
    let scroll = col()
        .w_full()
        .grow(1.)
        .min_h(0.)
        .scroll_xy()
        .child(
            col()
                .w(total)
                .shrink_by(0.)
                .role("table")
                .label(name.to_owned())
                .child(headings)
                .child(body),
        )
        .child(
            rune::el()
                .absolute(0., 0.)
                .key(format!("grid-start-{id}-{selected}"))
                .on_mount(move |_: &mut App, tx| tx.scroll_to_instant("asst-grid", x, y)),
        );
    let bars = ScrollBarStyle::neutral(tk.dark).inside();
    let scroll =
        crate::ui::table::region(scroll, "asst-grid", name.into(), total > width + 0.5, true)
            .focusable(true)
            .on_scroll_offset_state(move |a: &mut App, p, tx| {
                if let Some(g) = current(a).filter(|g| g.id == id && g.selected == selected) {
                    g.scroll[selected] = p.offset;
                }
                tx.live_only();
            })
            .scroll_bars_xy_styled(bars, bars);
    let mut out = col()
        .size(width, height)
        .fill(tk.background)
        .instant_changes()
        .child(scroll);
    if !grid.csv || grid.sheets.len() > 1 {
        out = out.child(tabs(tk, grid, current));
    }
    out
}
