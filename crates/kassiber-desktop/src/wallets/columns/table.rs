//! The file as it is: a pill above every column says what Kassiber reads it as. The date column
//! stays put while the rest scrolls sideways, the pills stay while the rows scroll down.

use std::rc::Rc;

use rune::{El, ScrollFade, ScrollSpec, col, el, row};
use rune_kit::{Placement, ScrollBar, ScrollBarStyle};

use super::model::{self, Answer, Choice, Column, Raw};
use super::{Menu, State, st, stm};
use crate::app::App;
use crate::i18n::{has, t, tc, tr};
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
/// Room for the horizontal scroll bar.
const STRIP: f32 = 0.75;
/// Where a column's text starts: under the pill's own text.
const INSET: f32 = 1.;

pub(super) fn field_label(field: &str) -> String {
    let key = format!("connections:columns.field.{field}");
    if has(&key) { t(&key) } else { field.to_owned() }
}

pub(crate) fn unit_label(unit: &str) -> String {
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

/// The one column that stands for those nobody needs.
const FOLD: usize = usize::MAX;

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
    let spare = model::folded(a, &s.plan, &s.touched);
    let mut cols: Vec<Col> = a
        .columns
        .iter()
        .filter(|c| s.all_columns || !spare.contains(&c.index))
        .map(|column| {
            let choice = model::shown(&s.plan, column);
            let pending = column.candidate && choice.field == "ignore";
            let label = if pending {
                t("connections:columns.choose")
            } else {
                choice_label(&choice)
            };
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
                quiet: choice.field == "ignore" && !pending,
                pinned: choice.field == "date",
                label,
                w,
            }
        })
        .collect();
    // Keep competing columns side by side even at opposite ends of the file.
    // Expanding the original table always restores its source order.
    if !s.all_columns && a.columns.iter().any(|c| c.candidate) {
        cols.sort_by_key(|c| {
            if c.pinned {
                0
            } else if a
                .columns
                .get(c.index)
                .is_some_and(|column| column.candidate)
            {
                1
            } else {
                2
            }
        });
    }
    if !spare.is_empty() {
        let label = if s.all_columns {
            t("connections:columns.fewer")
        } else {
            tc("connections:columns.more", spare.len(), &[])
        };
        let w = tb::text_width(&label, tk.txs(500.)) + tk.r(INSET + 1.75);
        cols.push(Col {
            index: FOLD,
            label,
            quiet: true,
            pinned: false,
            w,
        });
    }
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

/// A cell's box. The pinned column's lies on an opaque one with its own rule, so the others pass
/// under it.
fn boxed(tk: &Tk, s: &State, c: &Col, cell: El, rule: Option<rune::Color>) -> El {
    let mut cell = hovered(cell.w(c.w).min_w(0.), c.index);
    if s.hover == Some(c.index) {
        cell = cell.fill(tk.fg.alpha(0.04));
    }
    if !c.pinned {
        return cell;
    }
    let mut under = row()
        .w(c.w)
        .fill(tk.card)
        .sticky_left(0.)
        .stuck_shadow(rune::Shadow {
            x: 1.,
            color: tk.border,
            ..Default::default()
        })
        .child(cell);
    if let Some(rule) = rule {
        under = under.border_sides([0., 0., 1., 0.], rule);
    }
    under
}

fn head(tk: &Tk, layer: &mut Vec<El>, s: &State, a: &Answer, cols: &[Col]) -> El {
    let mut line = row()
        .w_full()
        .fill(tk.card)
        .border_sides([0., 0., 1., 0.], tk.border)
        .border_layout()
        .sticky_top(0.)
        .role("row");
    for c in cols {
        let index = c.index;
        let Some(column) = a.columns.iter().find(|column| column.index == index) else {
            line = line.child(fold(tk, s, c));
            continue;
        };
        let anchor = format!("columns-pill-{index}");
        let name = if column.header.trim().is_empty() {
            tr(
                "connections:columns.unnamed",
                &[("index", &(index + 1).to_string())],
            )
        } else {
            column.header.clone()
        };
        if s.plan["repair"].is_string() {
            let content = row().h(tk.r(2.5)).pl(tk.r(INSET)).center_y().child(
                revealed(name, Cut::End)
                    .font(tk.txs(500.))
                    .color(tk.muted_fg),
            );
            line = line.child(boxed(tk, s, c, content, None).role("columnheader"));
            continue;
        }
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

/// The head of the folded columns: a press shows them, or folds them again.
fn fold(tk: &Tk, s: &State, c: &Col) -> El {
    let open = s.all_columns;
    let glyph = if open {
        &I::CHEVRON_LEFT
    } else {
        &I::CHEVRON_RIGHT
    };
    row()
        .key("columns-fold")
        .w(c.w)
        .h(tk.r(HEAD))
        .center_y()
        .pl(tk.r(INSET - 0.625))
        .role("columnheader")
        .child(
            button::button_trailing(
                tk,
                "columns-all",
                Variant::Link,
                button::Size::Xs,
                None,
                &c.label,
                glyph,
                true,
            )
            .expanded(open)
            .on_press(|a: &mut App| {
                let s = stm(a);
                s.menu = None;
                s.all_columns = !s.all_columns;
            }),
        )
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
    if matches!(now.field.as_str(), "amount" | "sent" | "received" | "fee") {
        entries.insert(
            entries.len().min(1),
            Entry::Item(
                Item::new(t("connections:columns.enterTicker"))
                    .on_select(move |a: &mut App| super::edit::begin(a, index, None)),
            ),
        );
    }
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
    if s.answer
        .as_ref()
        .and_then(|a| a.booked.get(i))
        .is_some_and(|b| b.status == "error")
    {
        line = line.fill(tk.destructive.alpha(0.09));
    }
    if let Some(rule) = rule {
        line = line.border_sides([0., 0., 1., 0.], rule);
    }
    for c in cols {
        if c.index == FOLD {
            line = line.child(row().w(c.w).h(tk.r(ROW)).role("cell"));
            continue;
        }
        let column = c.index;
        let number = raw.row;
        let replacement = super::edit::value(&s.plan, number, column);
        let value = replacement.unwrap_or_else(|| raw.cells.get(column).map_or("", String::as_str));
        let problem = s
            .answer
            .as_ref()
            .and_then(|a| a.booked.get(i))
            .is_some_and(|b| b.row == number && b.status == "error");
        let editable = !hidden
            && (problem || replacement.is_some())
            && s.answer.as_ref().is_some_and(|a| {
                a.columns.iter().any(|c| {
                    c.index == column
                        && matches!(
                            c.field.as_str(),
                            "amount" | "sent" | "received" | "fee" | "price" | "total"
                        )
                })
            });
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
        if editable {
            let caption = if value.is_empty() {
                t("connections:columns.correct")
            } else {
                value.to_owned()
            };
            cell = cell.child(
                button::button(
                    tk,
                    format!("columns-correct-{number}-{column}"),
                    Variant::Outline,
                    button::Size::Xs,
                    Some(&I::PENCIL),
                    &caption,
                    true,
                )
                .label(format!("{} · {caption}", t("connections:columns.correct")))
                .on_press(move |a: &mut App| super::edit::begin(a, column, Some(number))),
            );
        } else if hidden && !c.pinned && !value.is_empty() {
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
        .child(rows)
        // The scroll bar runs on a strip of its own, never over a row.
        .children(wide.then(|| {
            let strip = row().w_full().h(tk.r(STRIP)).fill(tk.card);
            strip.sticky_bottom(0.).a11y_hidden()
        }));
    // About as many rows as leave the questions and the first booked rows in view.
    let strip = if wide { tk.r(STRIP) } else { 0. };
    let full = tk.r(HEAD) + 1. + h * a.rows.len() as f32 + strip;
    let most = tk.r(HEAD) + h * 3.5 + strip;
    let mut height = full.min(most.max(crate::shell::window_h(app) * 0.38));
    if wide {
        // Whole rows above the bar's strip.
        let rows = ((height - strip - tk.r(HEAD) - 1.) / h).floor();
        height = tk.r(HEAD) + 1. + h * rows + strip;
    }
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
        .child(grid)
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
