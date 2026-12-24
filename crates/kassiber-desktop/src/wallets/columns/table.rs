//! The file as it is: a pill above every column says what Kassiber reads it as. The date column
//! stays put while the rest scrolls sideways, the pills stay while the rows scroll down.

use std::rc::Rc;

use rune::{El, ScrollFade, ScrollSpec, col, el, row};
use rune_kit::{Placement, ScrollBar, ScrollBarStyle};

use super::model::{self, Answer, Choice, Column, Raw};
use super::{Menu, State, st, stm};
use crate::app::App;
use crate::i18n::{has, t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{self, Variant};
use crate::ui::kit_menu::{self, Entry, Item};
use crate::ui::oneline::{Cut, revealed};
use crate::ui::popup::{Kind, trigger};
use crate::ui::table as tb;
use crate::ui::{ic, sensitive};

const VIEWPORT: &str = "columns-table";
const HEAD: f32 = 3.875;
const ROW: f32 = 2.25;
/// Where a column's text starts: under the pill's own text.
const INSET: f32 = 1.;

pub(super) fn field_label(field: &str) -> String {
    let key = format!("connections:columns.field.{field}");
    if has(&key) { t(&key) } else { field.to_owned() }
}

pub(super) fn unit_label(unit: &str) -> String {
    match unit {
        "SATS" => "sats".into(),
        "LBTC" => "L-BTC".into(),
        other => other.to_owned(),
    }
}

fn choice_label(choice: &Choice) -> String {
    let field = field_label(&choice.field);
    match &choice.unit {
        Some(unit) => format!("{field} · {}", unit_label(unit)),
        None => field,
    }
}

/// A soft pill as wide as its text, cut inside the room it has.
pub(super) fn pill(
    tk: &Tk,
    key: String,
    glyph: Option<&'static rune::Icon>,
    label: &str,
    menu: bool,
) -> El {
    let h = tk.r(1.75);
    let mut b = button::sized_surface(tk, row().key(key), Variant::Outline, h)
        .h(h)
        .px(tk.r(0.625))
        .gap(tk.r(0.375))
        .center_y()
        .min_w(0.)
        .shrink()
        .role("button")
        .label(label.to_owned())
        .focusable(true);
    if let Some(glyph) = glyph {
        b = b.child(ic(glyph, tk.r(0.75), tk.muted_fg));
    }
    b = b.child(
        revealed(label.to_owned(), Cut::End)
            .font(tk.txs(500.))
            .color(tk.fg)
            .shrink(),
    );
    if menu {
        b = b.child(ic(&I::CHEVRON_DOWN, tk.r(0.75), tk.muted_fg));
    }
    b
}

pub(super) fn toggle(app: &mut App, menu: Menu) {
    let s = stm(app);
    s.menu = (s.menu.as_ref() != Some(&menu)).then_some(menu);
    s.menu_rest = false;
}

pub(super) fn mount(tk: &Tk, layer: &mut Vec<El>, anchor: &str, entries: Vec<Entry>) {
    kit_menu::mount(
        tk,
        layer,
        &format!("{anchor}-list"),
        anchor,
        Placement::BottomStart,
        tk.r(0.25),
        tk.r(12.),
        entries,
        Rc::new(|a: &mut App| stm(a).menu = None),
    );
}

/// One column as it is drawn. The rows are built as they scroll into view, so they own it.
struct Col {
    index: usize,
    label: String,
    /// Left out of the import.
    quiet: bool,
    /// The date: it stays while the others scroll sideways.
    pinned: bool,
    w: f32,
}

fn cell_style(tk: &Tk) -> rune::TextStyle {
    tk.tsm(400.).features("'tnum' 1")
}

/// The columns with their widths: what they show decides, up to a cap, and a file with few
/// columns spreads over the page.
fn columns(app: &App, tk: &Tk, s: &State, a: &Answer, room: f32) -> Vec<Col> {
    let hidden = app.prefs.hide_sensitive();
    let mut cols: Vec<Col> = a
        .columns
        .iter()
        .map(|column| {
            let choice = model::shown(&s.plan, column);
            let label = choice_label(&choice);
            let pill = tb::text_width(&label, tk.txs(500.)) + tk.r(0.625 * 2. + 0.375 + 0.75);
            // Measuring every cell of a wide file costs more than drawing it: the longest few do.
            let mut cells: Vec<&str> = a
                .rows
                .iter()
                .filter_map(|r| r.cells.get(column.index).map(String::as_str))
                .collect();
            cells.sort_unstable_by_key(|c| (std::cmp::Reverse(c.chars().count()), *c));
            cells.dedup();
            if hidden && choice.field != "date" && !cells.is_empty() {
                cells = vec![crate::theme::MASK];
            }
            let cells = cells.iter().take(6);
            let text = cells.map(|c| tb::text_width(c, cell_style(tk)));
            let text = text.fold(0., f32::max);
            let text = text.max(tb::text_width(&column.header, tk.txs(400.)));
            let cap = tk.r(if choice.field == "ignore" { 7. } else { 16. });
            let w = (pill + tk.r(INSET - 0.625 + 0.5)).max((text + tk.r(INSET + 0.5)).min(cap));
            Col {
                index: column.index,
                quiet: choice.field == "ignore",
                pinned: choice.field == "date",
                label,
                w,
            }
        })
        .collect();
    let used: f32 = cols.iter().map(|c| c.w).sum();
    if used < room {
        let wide: f32 = cols.iter().filter(|c| !c.quiet).map(|c| c.w).sum();
        let grow = (room - used) / wide.max(1.);
        for c in cols.iter_mut().filter(|c| !c.quiet) {
            c.w += c.w * grow;
        }
    }
    cols
}

/// The pointer over a column lights it up here and what it became in the rows below.
fn hovered(cell: El, index: usize) -> El {
    cell.on_hover_change(move |a: &mut App, inside: bool, _| {
        let s = stm(a);
        if inside {
            s.hover = Some(index);
        } else if s.hover == Some(index) {
            s.hover = None;
        }
    })
}

/// A cell's box; the pinned column's is opaque and brings its own rule, so the others pass under
/// it.
fn boxed(tk: &Tk, s: &State, c: &Col, cell: El, rule: Option<rune::Color>) -> El {
    let lit = s.hover == Some(c.index);
    let mut cell = hovered(cell.w(c.w).min_w(0.), c.index);
    if c.pinned {
        cell = cell
            .fill(tk.card.mix(tk.fg, if lit { 0.04 } else { 0. }))
            .sticky_left(0.)
            .stuck_shadow(rune::Shadow {
                x: 1.,
                color: tk.border,
                ..Default::default()
            });
        if let Some(rule) = rule {
            cell = cell.border_sides([0., 0., 1., 0.], rule).border_layout();
        }
    } else if lit {
        cell = cell.fill(tk.fg.alpha(0.04));
    }
    cell
}

fn head(tk: &Tk, layer: &mut Vec<El>, s: &State, a: &Answer, cols: &[Col]) -> El {
    let mut line = row()
        .w_full()
        .fill(tk.card)
        .border_sides([0., 0., 1., 0.], tk.border)
        .border_layout()
        .sticky_top(0.)
        .role("row");
    for (c, column) in cols.iter().zip(&a.columns) {
        let index = c.index;
        let anchor = format!("columns-pill-{index}");
        let name = if column.header.trim().is_empty() {
            tr(
                "connections:columns.unnamed",
                &[("index", &(index + 1).to_string())],
            )
        } else {
            column.header.clone()
        };
        let open = s.menu == Some(Menu::Column(index));
        let mut b = pill(tk, anchor.clone(), None, &c.label, true).label(tr(
            "connections:columns.pill",
            &[("column", &name), ("field", &c.label)],
        ));
        if c.quiet && !open {
            // Most columns of a wide file: only the ones in use look like buttons.
            b = b.fill(rune::Color::TRANSPARENT);
            if s.hover != Some(index) {
                b = b.opacity(0.55);
            }
        }
        let b = trigger(b, Kind::Menu, open, move |a: &mut App| {
            toggle(a, Menu::Column(index))
        });
        if open {
            menu(tk, layer, s, column, &anchor);
        }
        let content = col()
            .h(tk.r(HEAD))
            .justify_center()
            .gap(tk.r(0.125))
            .child(
                row()
                    .w_full()
                    .min_w(0.)
                    .pl(tk.r(INSET - 0.625))
                    .pr(tk.r(0.25))
                    .child(b),
            )
            .child(
                row()
                    .w_full()
                    .min_w(0.)
                    .pl(tk.r(INSET))
                    .pr(tk.r(0.5))
                    .child(
                        revealed(name, Cut::End)
                            .font(tk.txs(400.))
                            .color(tk.muted_fg)
                            .opacity(if c.quiet { 0.7 } else { 1. }),
                    ),
            );
        line = line.child(boxed(tk, s, c, content, None).role("columnheader"));
    }
    line
}

fn menu(tk: &Tk, layer: &mut Vec<El>, s: &State, column: &Column, anchor: &str) {
    let index = column.index;
    let now = model::shown(&s.plan, column);
    let entry =
        |to: Choice| {
            let checked = to == now;
            Entry::Item(Item::new(choice_label(&to)).checked(checked).on_select(
                move |a: &mut App| {
                    if checked {
                        stm(a).menu = None;
                    } else {
                        super::set_column(a, index, &to);
                    }
                },
            ))
        };
    let (near, far) = model::choices(&s.plan, column);
    let mut entries: Vec<Entry> = near.into_iter().map(entry).collect();
    entries.push(Entry::Sep);
    entries.push(Entry::Item(
        Item::new(t("connections:columns.rest")).submenu(
            far.into_iter().map(entry).collect(),
            s.menu_rest,
            |a: &mut App| stm(a).menu_rest = true,
            |a: &mut App| stm(a).menu_rest = false,
        ),
    ));
    mount(tk, layer, anchor, entries);
}

/// One row of the file.
fn raw(app: &App, tk: &Tk, cols: &[Col], i: usize) -> El {
    let s = st(app);
    let hidden = app.prefs.hide_sensitive();
    let rows = s.answer.as_ref().map_or(&[][..], |a| &a.rows);
    let Some(raw) = rows.get(i) else {
        return el();
    };
    let rule = (i + 1 < rows.len()).then(|| tk.border.alpha(tk.border.a * 0.6));
    let mut line = row()
        .key(key(raw))
        .h(tk.r(ROW))
        .w_full()
        .items_start()
        .role("row");
    if let Some(rule) = rule {
        line = line.border_sides([0., 0., 1., 0.], rule).border_layout();
    }
    for c in cols {
        let value = raw.cells.get(c.index).map_or("", String::as_str);
        let ink = if c.quiet {
            tk.muted_fg.alpha(tk.muted_fg.a * 0.6)
        } else {
            tk.fg
        };
        let mut cell = row()
            .h(tk.r(ROW))
            .center_y()
            .pl(tk.r(INSET))
            .pr(tk.r(0.5))
            .role("cell");
        if hidden && !c.pinned && !value.is_empty() {
            cell = cell.child(sensitive(value, cell_style(tk), ink, true));
        } else if !value.is_empty() {
            let shown = revealed(value, Cut::of(value));
            cell = cell.child(shown.font(cell_style(tk)).color(ink));
        }
        line = line.child(boxed(tk, s, c, cell, rule));
    }
    line
}

fn key(raw: &Raw) -> String {
    format!("columns-raw-{}", raw.row)
}

pub(super) fn view(app: &App, tk: &Tk, layer: &mut Vec<El>, a: &Answer) -> El {
    let s = st(app);
    let room = tb::viewport_w(VIEWPORT).unwrap_or(tk.r(60.));
    let cols = columns(app, tk, s, a, room);
    let (width, wide) = tb::fit(room, cols.iter().map(|c| c.w).sum());
    let head = head(tk, layer, s, a, &cols);
    let h = tk.r(ROW);
    let build = {
        let tk = tk.clone();
        move |app: &App, i: usize| raw(app, &tk, &cols, i)
    };
    let rows = col()
        .key("columns-raw")
        .w_full()
        .growth(rune::GrowthSpec::default())
        .virtual_rows(
            a.rows.len(),
            h,
            |app: &App, i| {
                let raw = st(app).answer.as_ref().and_then(|a| a.rows.get(i));
                raw.map_or_else(|| "columns-raw".into(), |raw| key(raw).into())
            },
            build,
        );
    let grid = col()
        .w(width)
        .role("table")
        .label(t("connections:columns.title"))
        .child(head)
        .child(rows);
    // About as many rows as leave the questions and the first booked rows in view.
    let strip = if wide { tk.r(0.75) } else { 0. };
    let full = tk.r(HEAD) + 1. + h * a.rows.len() as f32 + strip;
    let most = tk.r(HEAD) + h * 3.5 + strip;
    let height = full.min(most.max(crate::shell::window_h(app) * 0.38));
    let viewport = col().w_full().min_w(0.).h(height);
    let viewport = if wide {
        viewport.scroll_xy()
    } else {
        viewport.scroll(ScrollSpec::default())
    };
    let bar = ScrollBarStyle::neutral(tk.dark).inside();
    let label = tr("connections:columns.table", &[("file", &s.name)]);
    let viewport = tb::region(viewport, VIEWPORT, label, wide, true)
        .scroll_fade(ScrollFade::strength(tk.r(2.)).below_sticky())
        .child(grid.pb(strip))
        .scroll_bars_xy_styled(bar, bar.always_visible());
    col()
        .key("columns-file")
        .w_full()
        .min_w(0.)
        .radius(tk.r(0.75))
        .fill(tk.card)
        .border(1., tk.border.alpha(tk.border.a * 0.7))
        .border_layout()
        .clip_rounded(tk.r(0.75))
        .child(viewport)
}
