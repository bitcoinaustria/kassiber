//! A virtualized grid for the local snapshot. CSV uses the report header,
//! Excel keeps worksheet coordinates (including blank cells).
use crate::app::App;
use crate::i18n::t;
use crate::reports::viewer::table::Table;
use crate::theme::Tk;
use rune::{Color, El, GrowthSpec, Key, KeyEvent, Tx, col, row, text};
use rune_kit::{ScrollBar, ScrollBarStyle};
use std::borrow::Cow;

// Excel's hard-coded paper colors have no dark variant. Keep the hue of
// banding and highlights, but put bright fills into the dark surface range.
fn sheet_fill(bg: Color, dark: bool) -> Color {
    if !dark || bg.luminance() <= 0.10 {
        return bg;
    }
    let [l, a, b, _] = bg.to_oklab();
    Color::from_oklab([(0.19 + (1. - l) * 0.65).min(0.42), a, b, 1.])
}

fn contrast(a: Color, b: Color) -> f32 {
    let a = a.luminance() + 0.05;
    let b = b.luminance() + 0.05;
    a.max(b) / a.min(b)
}

fn sheet_text(bg: Color, ink: Color, fallback: Color) -> Color {
    if contrast(bg, ink) >= 4.5 {
        return ink;
    }
    let pole = if bg.luminance() > 0.179 {
        Color::BLACK
    } else {
        Color::WHITE
    };
    // Preserve colored annotations such as red negatives on either surface.
    for candidate in [ink.mix(pole, 0.55), fallback] {
        if contrast(bg, candidate) >= 4.5 {
            return candidate;
        }
    }
    pole
}

#[test]
fn worksheet_bands_and_highlights_stay_dark_and_readable() {
    for fill in [
        0xffffff, 0xf3f6fa, 0xfce7e7, 0x22394b, 0xffff00, 0x0033ee, 0,
    ] {
        let paper = Color::srgb(fill);
        assert_eq!(sheet_fill(paper, false), paper);
        for dark in [true, false] {
            let bg = sheet_fill(paper, dark);
            if dark {
                assert!(bg.luminance() < 0.15);
            }
            for ink in [0xffffff, 0, 0xad1212, fill] {
                assert!(contrast(bg, sheet_text(bg, Color::srgb(ink), Color::WHITE)) >= 4.5);
            }
        }
    }
}

fn letters(mut n: usize) -> String {
    let mut name = String::new();
    while n > 0 {
        n -= 1;
        name.insert(0, (b'A' + (n % 26) as u8) as char);
        n /= 26;
    }
    name
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Selection {
    pub start: [usize; 2],
    pub end: [usize; 2],
}

impl Selection {
    fn bounds(self) -> [usize; 4] {
        let [r, c] = self.start;
        let [y, x] = self.end;
        [r.min(y), c.min(x), r.max(y), c.max(x)]
    }
    pub fn address(self) -> String {
        let [r, c, y, x] = self.bounds();
        let a = format!("{}{}", letters(c + 1), r + 1);
        if self.start == self.end {
            a
        } else {
            format!("{a}:{}{}", letters(x + 1), y + 1)
        }
    }
    pub fn copy(self, table: &Table) -> Option<String> {
        let [r, c, y, x] = self.bounds();
        let sheet = table.sheets.get(table.selected)?;
        let mut result = String::new();
        for row in r..=y {
            if row != r {
                result.push('\n');
            }
            for column in c..=x {
                if column != c {
                    result.push('\t');
                }
                if let Some(value) = sheet.rows.get(row)?.get(column) {
                    if value.contains(['\t', '\n', '\r', '"']) {
                        result.push('"');
                        result.push_str(&value.replace('"', "\"\""));
                        result.push('"');
                    } else {
                        result.push_str(value);
                    }
                }
                if result.len() > 1024 * 1024 {
                    return None;
                }
            }
        }
        Some(result)
    }
}

#[test]
fn copied_cells_keep_quotes_tabs_and_line_breaks_inside_their_fields() {
    let table = super::table::read(
        b"first,second,third\n\"A\tB\",\"line 1\r\nline 2\",\"say \"\"yes\"\"\"\n",
        true,
    )
    .unwrap();
    let selection = Selection {
        start: [1, 2],
        end: [0, 0],
    };
    assert_eq!(
        selection.copy(&table).as_deref(),
        Some("first\tsecond\tthird\n\"A\tB\"\t\"line 1\r\nline 2\"\t\"say \"\"yes\"\"\"")
    );
}

type Current = fn(&mut App) -> Option<&mut Table>;

fn switch(current: Current, id: u64, a: &mut App, index: usize, tx: &mut Tx) {
    if let Some(grid) = current(a).filter(|g| g.id == id)
        && index < grid.sheets.len()
    {
        grid.selected = index;
        grid.selection = None;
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
    let frozen = (sheet.frozen_header || grid.csv) && !sheet.rows.is_empty();
    let first = usize::from(frozen);
    let n = sheet.rows.len().saturating_sub(first);

    let blue = Color::srgb(if tk.dark { 0x65aaff } else { 0x1767de });
    let selected_header = tk.chrome.mix(blue, 0.20);
    let selection = grid.selection.map(Selection::bounds);
    let scale = grid.zoom as f32 / 100.;
    let row_h = tk.r(1.55) * scale;
    let index_w = tk.r(3.25);
    let mut widths: Vec<_> = sheet
        .widths
        .iter()
        .map(|&len| {
            let em = (len as f32 * 0.46 + 1.5).clamp(3., 17.);
            tk.r(em) * scale
        })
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
    let mut edges = vec![index_w];
    for w in &widths {
        edges.push(edges.last().unwrap() + w);
    }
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
        let title = letters(c + 1);
        let mut cell = row()
            .w(w)
            .h_full()
            .px(tk.r(0.625))
            .center_y()
            .role("columnheader")
            .label(title.clone())
            .justify_center()
            .border_sides([0., 1., 0., 0.], tk.border);
        let marked = selection.is_some_and(|[_, l, _, r]| (l..=r).contains(&c));
        if marked {
            cell = cell.fill(selected_header);
        }
        header = header.child(
            cell.child(
                text(title.clone())
                    .font(tk.txs(500.))
                    .color(if marked { tk.fg } else { tk.muted_fg })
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

    let render_row = move |i: usize, heading: bool| {
        let tk = &tk2;
        let cells = &sheet.rows[i];
        let marked = selection.is_some_and(|[top, _, bottom, _]| (top..=bottom).contains(&i));
        let base = if heading { tk.chrome } else { tk.background };
        let mut line = row()
            .w(total)
            .h(row_h)
            .role("row")
            .fill(base)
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
                    .fill(if marked { selected_header } else { tk.chrome })
                    .border_sides([0., 1., 0., 0.], tk.border)
                    .child(
                        text((i + 1).to_string())
                            .font(tk.txs(400.).features("'tnum' 1"))
                            .color(if marked { tk.fg } else { tk.muted_fg }),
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
            let style = sheet
                .appearance
                .get(i)
                .and_then(|row| row.get(c))
                .copied()
                .unwrap_or_default();
            let mut bg = base;
            if let Some(rgb) = style.fill {
                bg = sheet_fill(Color::srgb(rgb), tk.dark);
                cell = cell.fill(bg);
            }
            if let Some([top, left, bottom, right]) = selection
                && (top..=bottom).contains(&i)
                && (left..=right).contains(&c)
            {
                bg = bg.mix(blue, if tk.dark { 0.13 } else { 0.16 });
                let edge = |b| if b { 2. } else { 0. };
                cell = cell.fill(bg).border_sides(
                    [
                        edge(i == top),
                        edge(c == right),
                        edge(i == bottom),
                        edge(c == left),
                    ],
                    blue,
                );
            }
            if let Some(v) = cells.get(c).filter(|s| !s.is_empty()) {
                if v.chars()
                    .all(|c| c.is_ascii_digit() || ".,-+ %€".contains(c))
                {
                    cell = cell.justify_end();
                }
                let ink = sheet_text(bg, style.ink.map(Color::srgb).unwrap_or(tk.fg), tk.fg);
                let weight = if style.bold {
                    600.
                } else if heading {
                    500.
                } else {
                    400.
                };
                let font = rune::TextStyle::new(tk.r(0.75) * scale, weight);
                let value = if sheet.formulas.get(&(i, c)) == Some(v) {
                    text("ƒx").label(v.clone()).help(v.clone())
                } else {
                    text(v.clone()).help_when_truncated(v.clone())
                };
                cell = cell.child(
                    value
                        .font(font.features("'tnum' 1"))
                        .color(ink)
                        .single_line()
                        .selectable(false)
                        .truncate()
                        .min_w(0.),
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
    let mut content = col()
        .w(total)
        .shrink_by(0.)
        .role("table")
        .label(name.to_owned())
        .child(headings)
        .child(body);
    if n + usize::from(frozen) > 0 && edges.len() > 1 {
        let last = n + usize::from(frozen) - 1;
        content = content.key(format!("workbook-{id}-{selected}")).on_drag(
            move |a: &mut App, d: &mut rune::Drag, tx: &mut Tx| {
                let Some(g) = current(a).filter(|g| g.id == id && g.selected == selected) else {
                    return;
                };
                let [sx, sy] = g.scroll[selected];
                let point = |x: f32, y: f32| {
                    let c = edges
                        .partition_point(|edge| *edge <= x)
                        .saturating_sub(1)
                        .min(edges.len() - 2);
                    let r = if frozen && y < sy + 2. * row_h {
                        0
                    } else {
                        ((y / row_h) as usize).saturating_sub(1).min(last)
                    };
                    [r, c]
                };
                // Only hit-test the anchor at press time. The frozen header and
                // row numbers can scroll under the press during the gesture.
                if d.phase == rune::Phase::Down {
                    if d.start_x < index_w + sx
                        || d.start_y < row_h + sy
                        || d.start_x >= *edges.last().unwrap()
                    {
                        d.data = 0.;
                        return;
                    }
                    d.data = 1.;
                    let start = point(d.start_x, d.start_y);
                    g.selection = Some(Selection { start, end: start });
                    tx.focus("asst-grid", false);
                } else if d.data != 0.
                    && let Some(s) = &mut g.selection
                {
                    s.end = point(d.x, d.y);
                } else {
                    return;
                }
                tx.instant();
            },
        );
    }
    let scroll = col()
        .w_full()
        .grow(1.)
        .min_h(0.)
        .scroll_xy()
        .child(content)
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
