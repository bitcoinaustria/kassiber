//! Filtered local history with a calendar overview and bounded detail reads.
pub(super) mod answer;
mod board;
mod calendar;
pub(super) use calendar::{poll, reply};
mod index;
mod navigation;
mod overview;
pub(super) mod paths;
pub(super) mod tail;
#[cfg(test)]
use navigation::prefetch;

use std::cell::OnceCell;
use std::collections::BTreeSet;

use rune::{El, Tx, col, row, text};

use super::model::Row;
use super::{ListState, TxUi, table};
use crate::app::App;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::{
    self,
    button::{Size, Variant, button},
    reveal::Reveal,
};

use index::{Activity, Goal, Index, Scale, Slot};

const GRID: &str = "history-grid";

#[derive(Default)]
pub(super) struct Timeline {
    pub open: bool,
    pub(in crate::transactions) fold: board::Fold,
    scale: Scale,
    zoom: f32,
    /// Zoomed past the last step, until the period changes.
    over: f32,
    /// Row height as a power of two of the usual one.
    rows: f32,
    index: OnceCell<Index>,
    // Calendar and label anchors survive late imports, page overlaps and reordering.
    start: Option<Slot>,
    fraction: f32,
    /// What the board shows while a hand resizes it, in parts of columns.
    live: Option<[f32; 2]>,
    pinching: bool,
    /// The board was wider than its place. Kept during a drag, which would
    /// not survive the scroll view around it coming or going.
    wide: std::cell::Cell<bool>,
    /// The rows on the board, which only grow in number while a hand moves it.
    lanes: std::cell::RefCell<BTreeSet<usize>>,
    gap_rows: std::cell::Cell<usize>,
    /// Row pitch and height of the board as last drawn. A hand keeps both, or
    /// the navigator below would slide away from it.
    frame: std::cell::Cell<[f32; 2]>,
    /// What a pinch scales: the board as last drawn, and where its dates start.
    layout: std::cell::Cell<Option<(overview::Span, f32)>>,
    drag: Option<(Slot, f32, f32)>,
    /// Row height and position of a press on the wallet names.
    held_rows: Option<(f32, f32)>,
    /// Dates and rows were dragged once, so their hint is no longer needed.
    known: [bool; 2],
    brush: overview::Brush,
    visible: std::cell::Cell<usize>,
    index_version: u64,
    focus_version: u64,
    selected: Option<(Slot, String)>,
    event_pos: usize,
    calendar: Option<calendar::Calendar>,
    /// Shown while a re-read of the same query is on its way.
    retained: Option<calendar::Calendar>,
    paths: Option<paths::Paths>,
    pending_jump: Option<(Slot, Goal)>,
    table_filter: Option<(String, Vec<String>)>,
}

pub(super) fn showing_single_row(ui: &TxUi) -> bool {
    ui.timeline
        .table_filter
        .as_ref()
        .is_some_and(|(id, _)| ui.filters.txids == [id.as_str()])
}

pub(super) fn restore_filter(a: &mut App) {
    if let Some((id, previous)) = a.txs.timeline.table_filter.take()
        && a.txs.filters.txids == [id]
    {
        a.txs.filters.txids = previous;
        super::changed(a);
    }
}

impl Timeline {
    fn remote(&self) -> Option<&calendar::Calendar> {
        self.retained
            .as_ref()
            .or_else(|| self.calendar.as_ref().filter(|c| c.ready))
    }

    fn detours(&self) -> &[String] {
        self.paths.as_ref().map_or(&[], |p| p.open.as_slice())
    }

    fn rows<'a>(&'a self, ui: &'a TxUi) -> &'a [Row] {
        self.remote()
            .map_or(ui.rows.as_slice(), |c| c.previews.as_slice())
    }

    fn target(&mut self, slot: Slot, wallet: String, pos: usize, goal: Goal) {
        if wallet.is_empty() && self.remote().is_some() {
            self.jump(slot);
            self.pending_jump = Some((slot, goal));
        } else {
            self.select(slot, wallet, pos);
        }
    }

    fn next_review(&self, index: &Index, goal: Goal) -> Option<(Slot, String, usize)> {
        if let Some(selection) = &self.selected
            && let Some(next) = self
                .remote()
                .and_then(|c| c.next_event(selection, self.event_pos, goal))
        {
            return Some((selection.0, selection.1.clone(), next));
        }
        index.next_review(self.selected.as_ref(), self.event_pos, goal)
    }

    pub fn invalidate(&mut self) {
        self.fold.clear();
        self.index.take();
        self.lanes.take();
        // A pinch waits for the board to be drawn with the new periods.
        self.layout.set(None);
        self.index_version = super::next_version();
    }

    fn index<'a>(&'a self, ui: &TxUi) -> &'a Index {
        self.index.get_or_init(|| match self.remote() {
            Some(c) => c.index(self.scale),
            None => Index::build(&ui.rows, &ui.filtered, self.scale),
        })
    }

    // Prepending older rows inside the selected day must not change the
    // transaction a review jump points at. Row indices survive an append.
    pub(super) fn selected_event(&self) -> Option<usize> {
        if self.remote().is_some() {
            return None;
        }
        self.activity()?.rows.get(self.event_pos).copied()
    }

    fn activity(&self) -> Option<&Activity> {
        let (slot, wallet) = self.selected.as_ref()?;
        let index = self.index.get()?;
        let column = index.columns.binary_search_by_key(slot, |c| c.slot).ok()?;
        let lane = index.wallets.binary_search(wallet).ok()?;
        index.columns[column].lanes.get(&lane)
    }

    pub(super) fn restore_event(ui: &mut TxUi, row: usize) {
        let h = &ui.timeline;
        h.index(ui);
        if let Some(activity) = h.activity()
            && let Ok(pos) = activity
                .rows
                .binary_search_by_key(&(&ui.rows[row].timeline_at, &ui.rows[row].id), |&i| {
                    (&ui.rows[i].timeline_at, &ui.rows[i].id)
                })
        {
            ui.timeline.event_pos = pos;
        }
    }

    fn select(&mut self, slot: Slot, wallet: String, pos: usize) {
        self.jump(slot);
        if let Some(c) = &mut self.calendar {
            c.wanted = None;
        }
        self.focus_version = super::next_version();
        self.selected = Some((slot, wallet));
        self.event_pos = pos;
    }

    fn rescale(&mut self, scale: Scale, start: Option<Slot>, zoom: f32) {
        *self = Timeline {
            open: true,
            scale,
            zoom,
            rows: self.rows,
            known: self.known,
            pinching: self.pinching,
            frame: self.frame.clone(),
            paths: self.paths.take(),
            start: start.map(|s| s.at_scale(scale)),
            ..Default::default()
        };
    }

    /// A drag or a pinch is under way.
    fn moving(&self) -> bool {
        self.drag.is_some()
            || self.live.is_some()
            || self.brush.active()
            || self.held_rows.is_some()
            || self.pinching
    }

    fn set_zoom(&mut self, zoom: f32, first: Option<usize>) {
        self.fold.clear();
        self.over = 0.;
        self.live = None;
        self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.fraction = 0.;
        if let Some(col) = first.and_then(|n| self.index.get()?.columns.get(n)) {
            self.start = Some(col.slot);
        }
    }

    // Board clicks toggle the drilldown. Explicit review jumps always open it.
    fn toggle_cell(&mut self, slot: Slot, wallet: &str, pos: usize) {
        self.pending_jump = None;
        if let Some(c) = &mut self.calendar {
            c.wanted = None;
        }
        if self
            .selected
            .as_ref()
            .is_some_and(|(s, w)| *s == slot && w == wallet)
        {
            self.selected = None;
            self.event_pos = 0;
        } else {
            self.focus_version = super::next_version();
            self.selected = Some((slot, wallet.to_owned()));
            self.event_pos = pos;
        }
    }
}

pub(super) fn toggle(app: &App, tk: &Tk) -> El {
    let open = app.txs.timeline.open;
    let (glyph, name) = if open {
        (&I::LIST, t("transactions:timeline.table"))
    } else {
        (&I::HISTORY, t("transactions:timeline.title"))
    };
    ui::icon_button(tk, "history-toggle", glyph, &name).on_press(|a: &mut App, tx: &mut Tx| {
        let ui = &mut a.txs;
        ui.timeline.open = !ui.timeline.open;
        if !ui.timeline.open {
            ui.timeline.calendar = None;
            ui.timeline.retained = None;
            ui.timeline.invalidate();
        }
        ui.popup = None;
        ui.visible_end = None;
        tx.scroll_to_instant("app-main", 0.0, 0.0);
    })
}

fn caption(tk: &Tk, label: String) -> El {
    text(label).font(tk.txs(400.0)).color(tk.muted_fg)
}

fn controls(tk: &Tk) -> El {
    row()
        .w_full()
        .min_w(0.)
        .flex_wrap()
        .gap(tk.r(0.5))
        .center_y()
        .justify_between()
}

fn scales(tk: &Tk, selected: Scale) -> El {
    let items = [
        (Scale::Day, "history-day", t("transactions:timeline.day")),
        (
            Scale::Month,
            "history-month",
            t("transactions:timeline.month"),
        ),
        (Scale::Year, "history-year", t("transactions:timeline.year")),
    ]
    .into_iter()
    .map(|(scale, key, label)| {
        ui::chip_of(tk, "history-scale", key, &label, scale == selected).on_press(
            move |a: &mut App| {
                let h = &mut a.txs.timeline;
                if h.scale != scale {
                    let start = h.selected.as_ref().map(|(slot, _)| *slot).or(h.start);
                    h.rescale(scale, start, h.zoom);
                }
            },
        )
    });
    row()
        .key("history-scales")
        .role("group")
        .label(t("transactions:timeline.periods"))
        .gap(tk.r(0.125))
        .center_y()
        .children(items)
}

// Spend spare horizontal space on names without losing a period or moving
// the date axis when different wallets enter the viewport.
const MAX_COLUMNS: f32 = 12.;

/// The least width of the wallet names.
fn names(width: f32, rem: f32) -> f32 {
    rem * if width >= 36. * rem { 6.75 } else { 6. }
}

/// The width of the wallet names beside `shown` columns.
fn names_beside(width: f32, rem: f32, minimum: f32, shown: f32) -> f32 {
    let base = names(width, rem);
    let limit = (width * 0.2).min(13. * rem).max(base);
    (width - minimum * shown).clamp(base, limit)
}

fn columns(width: f32, rem: f32, minimum: f32, count: usize) -> (usize, f32) {
    let room = (width - names(width, rem)) / minimum;
    let visible = (room.clamp(1., MAX_COLUMNS) as usize).min(count);
    (visible, names_beside(width, rem, minimum, visible as f32))
}

const MIN_ZOOM: f32 = -1.;
const MAX_ZOOM: f32 = 2.;
const ZOOM_STEP: f32 = 0.5;

fn min_column(rem: f32, zoom: f32) -> f32 {
    rem * 6.75 * 1.4_f32.powf(zoom)
}

pub(super) fn view(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let ui = &app.txs;
    let h = &ui.timeline;
    let hide = app.prefs.hide_sensitive();
    let mut card = col()
        .key("txs-history")
        // A column removed during keyboard navigation would otherwise keep
        // painting its unmasked labels if privacy changes mid-fade.
        .instant_changes()
        .transition(rune::Transition::none())
        .w_full()
        .min_w(0.)
        .gap(tk.r(0.625));
    if app.prefs.hide_shares() {
        return card
            .children(super::view_actions(app, tk).map(|actions| actions.w_full().justify_end()))
            .child(
                caption(tk, t("transactions:timeline.hidden"))
                    .wrap()
                    .w_full(),
            );
    }
    card = navigation::pinchable(card);
    let width = ui::table::viewport_w(GRID).unwrap_or(tk.r(60.));
    let total = h.remote().map_or(ui.filtered.len(), |c| c.total);
    // A re-read of the same query keeps its rows on screen until they are replaced.
    let refreshing = ui.refreshing && ui.shown_key != ui.list_key;
    let ready = !refreshing && ui.list == ListState::Ready && total > 0;
    let time = row()
        .key("history-time")
        .center_y()
        .gap(tk.r(0.5))
        .reveal_group()
        .child(scales(tk, h.scale))
        .children(ready.then(|| board::zoom_controls(tk, h)));
    let header = controls(tk)
        .key("history-toolbar")
        .role("toolbar")
        .label(t("transactions:timeline.title"))
        .child(time);
    let mut actions = row().gap(tk.r(0.5)).center_y().justify_end().flex_wrap();
    if ready {
        actions = actions.child(board::tools(tk, ui, h.index(ui), hide));
    }
    if !hide {
        actions = actions.child(table::filters_menu(app, tk, layer));
    }
    card = card.child(header.child(actions.children(super::view_actions(app, tk))));
    if !hide && let Some(chips) = table::chips(app, tk) {
        card = card.child(chips.w_full());
    }
    if matches!(ui.list, ListState::Failed(_)) && !refreshing {
        return card.child(
            controls(tk)
                .child(caption(tk, t("transactions:route.unavailable.title")).role("alert"))
                .child(
                    button(
                        tk,
                        "history-retry",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t("common:actions.retry"),
                        true,
                    )
                    .on_press(|a: &mut App| a.txs.list_key.clear()),
                ),
        );
    }
    if refreshing || ui.list != ListState::Ready {
        return card.child(caption(tk, t("transactions:table.virtual.refreshing")));
    }
    if h.calendar.as_ref().is_some_and(|c| c.failed) {
        return card.child(
            controls(tk)
                .child(caption(tk, t("transactions:route.unavailable.title")).role("alert"))
                .child(
                    button(
                        tk,
                        "history-retry-summary",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t("common:actions.retry"),
                        true,
                    )
                    .on_press(|a: &mut App| {
                        a.txs.timeline.calendar = None;
                        a.txs.timeline.invalidate();
                    }),
                ),
        );
    }
    if h.remote().is_none() && h.calendar.as_ref().is_some_and(|c| !c.ready && !c.fallback) {
        // As tall as the board it stands in for, so the page does not jump.
        return card.child(
            col()
                .w_full()
                .min_h(h.frame.get()[1])
                .child(caption(tk, t("transactions:table.virtual.refreshing")).role("status")),
        );
    }
    let count = if h.remote().is_some() {
        tc("transactions:timeline.events", total, &[])
    } else if ui.has_more && ui.loading_more {
        tc(
            "transactions:table.virtual.loadingMoreInline",
            ui.filtered.len(),
            &[],
        )
    } else if ui.has_more {
        tc("transactions:timeline.partial", ui.filtered.len(), &[])
    } else {
        tc("transactions:timeline.events", ui.filtered.len(), &[])
    };
    let mut scope = row()
        .key("history-scope")
        .min_w(0.)
        .flex_wrap()
        .center_y()
        .gap(tk.r(0.5))
        .child(
            caption(tk, format!("{count} · UTC"))
                .role("status")
                .wrap()
                .shrink(),
        );
    if ui.has_more && ui.more_failed && !ui.loading_more {
        scope = scope.child(
            button(
                tk,
                "history-retry-more",
                Variant::Outline,
                Size::Xs,
                None,
                &t("common:actions.retry"),
                true,
            )
            .on_press(super::load_more),
        );
    }
    if total == 0 {
        return if ui.has_more && h.remote().is_none() {
            card.child(scope)
        } else {
            card.child(caption(tk, t("transactions:table.empty")).wrap().w_full())
        };
    }
    let index = h.index(ui);
    let min_w = min_column(tk.r(1.), h.zoom);
    let (visible, label_w) = columns(width, tk.r(1.), min_w, index.columns.len());
    let live = h.live_in(index);
    let (position, shown, label_w) = match live {
        Some([lo, hi]) => {
            let label_w = names_beside(width, tk.r(1.), min_w, hi - lo);
            (lo, hi - lo, label_w)
        }
        None => (h.position(index, visible), visible as f32, label_w),
    };
    let visible = shown.ceil() as usize;
    h.visible.set(visible);
    let first = position.floor() as usize;
    let end = ((position + shown).ceil() as usize).min(index.columns.len());
    let cols = &index.columns[first..end];
    let mut lanes: BTreeSet<_> = cols.iter().flat_map(|c| c.lanes.keys().copied()).collect();
    if h.moving() {
        // Rows leaving in between would move the others from under the hand.
        lanes.extend(h.lanes.borrow().iter().copied());
    }
    // A wallet keeps its row through the whole history if there is room for all.
    if board::steady(ui, tk, index, hide) {
        lanes.extend(0..index.wallets.len());
    }
    h.lanes.replace(lanes.clone());
    let lanes: Vec<_> = lanes.into_iter().collect();
    // A zoomed board keeps the navigator that can zoom it back.
    let count = index.columns.len();
    let span = overview::Span {
        count,
        visible,
        width,
        rem: tk.r(1.),
        position,
    };
    h.layout.set(Some((span, label_w)));
    let strip = (count > visible
        || count > 1 && (live.is_some() || h.zoom != 0. || h.brush.active()))
    .then(|| overview::strip(tk, h, index, span, label_w, hide));
    if lanes.is_empty() {
        return card
            .child(
                col()
                    .key(GRID)
                    .w_full()
                    .min_h(tk.r(15.).max(h.frame.get()[1]))
                    .center()
                    .child(caption(tk, t("transactions:table.virtual.refreshing")).role("status")),
            )
            .children(strip)
            .child(scope);
    }
    let grid_w = width.max(label_w + min_w);
    let cell_w = (grid_w - label_w) / shown;
    let labels: Vec<_> = cols
        .iter()
        .enumerate()
        .map(|(i, c)| {
            if hide {
                tr(
                    "transactions:timeline.period",
                    &[("n", &(first + i + 1).to_string())],
                )
            } else {
                let label = c.slot.label(h.scale);
                if first + i > 0
                    && c.slot
                        .follows_gap(index.columns[first + i - 1].slot, h.scale)
                {
                    format!("… {label}")
                } else {
                    label
                }
            }
        })
        .collect();
    let mut board = board::Board {
        show_loans: super::loans::available(app),
        ui,
        tk,
        hide,
        index,
        span,
        first,
        offset: position.fract() * cell_w,
        columns: cols,
        lanes: &lanes,
        labels: &labels,
        width: grid_w,
        label_w,
        cell_w,
        node_limit: min_w * 1.12,
        voids: vec![],
    };
    board.voids = board.find_voids();
    board.fit_amounts();
    board.offset = position.fract() * board.cell_w;
    board.width = board.width.max(label_w + board.cell_w * shown);
    if !h.moving() {
        h.wide.set(board.width > width + 0.5);
    }
    let (graph, details, vertical) = board.render();
    answer::card(app, tk, &board, layer);
    tail::card(app, tk, &board, layer);
    card = card
        .child(
            col()
                .key(GRID)
                .role("group")
                .label(t("transactions:timeline.title"))
                .description(t("transactions:timeline.legend"))
                .w_full()
                .min_w(0.)
                .child({
                    let plot = navigation::interactive_plot(graph, &board, vertical);
                    if h.wide.get() {
                        ui::table::hscroll(
                            "history-wide-amount",
                            t("transactions:timeline.title"),
                            board.width,
                            plot,
                        )
                    } else {
                        plot
                    }
                }),
        )
        .children(strip)
        .child(scope);
    if let Some(list) = details {
        card = card.child(list.key("history-selection"));
    }
    card
}

fn description(r: &Row, hide: bool) -> String {
    let mut parts = vec![r.flow.label(), r.status.label()];
    if !hide {
        if matches!(Slot::new(&r.date, Scale::Day), Slot::Dated(_)) {
            parts.insert(0, r.date.clone());
        }
        parts.push(r.payment_method.clone());
        parts.push(board::amount(r, None));
        let title = r.title();
        parts.push(if title.trim().is_empty() {
            t("transactions:timeline.unknown")
        } else {
            title
        });
        parts.push(crate::format::compact_id(&r.txn_id));
    }
    parts.retain(|p| !p.is_empty());
    parts.join(" · ")
}

fn events(
    ui: &TxUi,
    tk: &Tk,
    activity: &Activity,
    name: &str,
    date: &str,
    hide: bool,
    show_loans: bool,
) -> El {
    let header = controls(tk)
        .child(
            row()
                .center_y()
                .gap(tk.r(0.375))
                .shrink()
                .child(
                    text(name.to_owned())
                        .key("history-selected-wallet")
                        .font(tk.tsm(600.))
                        .color(tk.fg)
                        .max_lines(2)
                        .elide_middle()
                        .shrink()
                        .help_when_truncated(name.to_owned()),
                )
                .child(caption(tk, format!("· {date}")).key("history-selected-date")),
        )
        .child(caption(
            tk,
            tc("transactions:timeline.events", activity.total, &[]),
        ));
    let mut list = col().w_full().gap(tk.r(0.375)).child(header);
    if activity.total <= 4 {
        for pos in 0..activity.total {
            list = list.child(event_row(ui, tk, pos, hide, show_loans));
        }
        return list;
    }
    let pos = ui.timeline.event_pos.min(activity.total - 1);
    // Keep dense intervals usable in a tall window. Measure from the page
    // origin so scrolling the page itself cannot resize the nested list.
    let row_h = tk.r(2.25);
    let list_h = match (
        rune::memo::layout_size("app-main"),
        rune::memo::layout("txs-page"),
        rune::memo::layout("history-event-scroll"),
    ) {
        (Some([_, height]), Some([_, page_y, ..]), Some([_, list_y, ..])) => {
            (height - (list_y - page_y) - tk.page_pad())
                .clamp(4. * row_h, activity.total as f32 * row_h)
        }
        _ => 5. * row_h,
    };
    let tk_row = tk.clone();
    let remote = ui.timeline.remote().is_some();
    let rows = col()
        .key("history-event-rows")
        .w_full()
        .growth(rune::GrowthSpec::default())
        .virtual_rows(
            activity.total,
            row_h,
            move |a: &App, pos| {
                let key = if remote {
                    pos
                } else {
                    a.txs
                        .timeline
                        .activity()
                        .and_then(|a| a.rows.get(pos))
                        .copied()
                        .unwrap_or(pos)
                };
                format!("history-event-{key}").into()
            },
            move |a: &App, pos| {
                event_row(
                    &a.txs,
                    &tk_row,
                    pos,
                    a.prefs.hide_sensitive(),
                    super::loans::available(a),
                )
            },
        )
        .virtual_rows_version((
            ui.generation,
            ui.timeline.index_version,
            ui.loans.version,
            &ui.timeline.selected,
        ))
        .virtual_overscan(0.5, 0.25)
        .on_visible_rows(|a: &mut App, r: std::ops::Range<usize>| {
            let h = &mut a.txs.timeline;
            let Some(c) = &mut h.calendar else {
                return false;
            };
            if h.selected.is_none() || r.is_empty() {
                return false;
            }
            let center = r.start + r.len() / 2;
            if c.wanted == Some(center) {
                return false;
            }
            c.wanted = Some(center);
            true
        });
    let target = if remote { pos } else { activity.rows[pos] };
    let focus = ui.timeline.focus_version;
    list.child(
        col()
            .key("history-event-scroll")
            .w_full()
            .h(list_h)
            .role("region")
            .label(format!("{name} · {date}"))
            .focusable(true)
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            })
            .child(rows),
    )
    .child(
        rune::el()
            .absolute(0., 0.)
            .size(0., 0.)
            .key(format!("history-focus-{focus}-{target}"))
            .on_mount(move |_: &mut App, tx| {
                tx.scroll_center_in_instant(
                    "history-event-scroll",
                    format!("history-event-{target}"),
                );
            }),
    )
}

// Rune can remount a virtual row without running the surrounding view.
fn selected_row(ui: &TxUi, pos: usize) -> Option<&Row> {
    let h = &ui.timeline;
    let activity = h.activity()?;
    if let Some(c) = h.remote() {
        if let Some(row) = c.event(h.selected.as_ref()?, pos) {
            return Some(row);
        }
        // The representative the calendar picks for a period.
        if pos == activity.shown() {
            return c.previews.get(*activity.rows.first()?);
        }
        return None;
    }
    ui.rows.get(*activity.rows.get(pos)?)
}

fn event_row(ui: &TxUi, tk: &Tk, pos: usize, hide: bool, show_loans: bool) -> El {
    let mut list = col().w_full().py(tk.r(0.25)).gap(tk.r(0.375));
    let Some(r) = selected_row(ui, pos) else {
        return list.h(tk.r(2.25)).justify_center().child(
            row()
                .w(tk.r(12.))
                .h(tk.r(0.5))
                .radius(tk.r(0.25))
                .fill(tk.muted),
        );
    };
    if !hide && r.status == super::model::Status::Review && ui.timeline.event_pos == pos {
        list = list.fill(tk.row_active).radius(tk.r(0.375));
    }
    let id = r.id.clone();
    let generation = ui.generation;
    let index_version = ui.timeline.index_version;
    let valid = move |a: &App| {
        a.txs.generation == generation
            && a.txs.timeline.index_version == index_version
            && a.txs.timeline.open
            && !a.txs.expanded
            && !a.txs.refreshing
            && !a.locked
            && !a.switching()
            && a.route.path() == "/transactions"
            && !a.prefs.hide_shares()
    };
    let mut label = description(r, hide);
    if show_loans && let Some(payment) = ui.loans.caption(&r.id) {
        label = format!("{payment} · {label}");
    }
    let action = t("transactions:timeline.show");
    let reveal = button(
        tk,
        format!("history-show-{pos}"),
        Variant::Outline,
        Size::Xs,
        None,
        &action,
        true,
    )
    .label(format!("{action} · {} · {label}", pos + 1))
    .on_press(move |a: &mut App, tx: &mut Tx| {
        if !valid(a) || selected_row(&a.txs, pos).is_none_or(|r| r.id != id) {
            return;
        }
        if !a.txs.row_ids.contains(&id) {
            let previous = std::mem::replace(&mut a.txs.filters.txids, vec![id.clone()]);
            a.txs.timeline.table_filter = Some((id.clone(), previous));
            super::changed(a);
        }
        a.txs.expanded = true;
        a.txs.highlighted.insert(id.clone());
        a.txs.highlight_until = a.clock + 6.;
        tx.scroll_to_instant("app-main", 0., 0.);
        tx.scroll_center_in_instant("txs-scroll", id.clone());
    });
    let action = t("transactions:table.row.classify");
    let id = r.id.clone();
    let classify = ui::button::icon_button(
        tk,
        format!("history-classify-{pos}"),
        Variant::Outline,
        tk.r(1.75),
        &I::PENCIL,
        tk.r(0.875),
        format!("{action} · {} · {label}", pos + 1),
    )
    .on_press(move |a: &mut App| {
        if valid(a)
            && selected_row(&a.txs, pos).is_some_and(|r| r.id == id)
            && !a.prefs.hide_sensitive()
        {
            super::open_detail(a, &id, "classify");
        }
    });
    let mut actions = row().gap(tk.r(0.25));
    if !hide && r.question && !ui.answers.showing() {
        let id = r.id.clone();
        let name = t("transactions:timeline.answer.action");
        actions = actions.child(
            button(
                tk,
                format!("history-answer-{pos}"),
                Variant::Outline,
                Size::Xs,
                Some(&I::CIRCLE_HELP),
                &name,
                true,
            )
            .label(format!("{name} · {} · {label}", pos + 1))
            .on_press(move |a: &mut App| {
                if valid(a)
                    && selected_row(&a.txs, pos).is_some_and(|r| r.id == id)
                    && let Some((slot, wallet)) = a.txs.timeline.selected.clone()
                {
                    answer::open(a, slot, &wallet, pos);
                }
            }),
        );
    }
    actions = actions.child(reveal);
    if !hide {
        actions = actions.child(classify);
    }
    if !hide && let Some(category) = index::gap(r) {
        let reason = r.quarantine_reason.as_deref().unwrap_or_default();
        let cause = crate::review::model::cause_copy_with_root(
            reason,
            category,
            &serde_json::Value::Null,
            Some(&r.wallet),
            Some(&r.asset),
            None,
        );
        let connect = reason == "ownership_transfer_destination_missing_ref";
        let action = t(if connect {
            "journals:quarantine.cta.connectWallet"
        } else {
            "journals:quarantine.cta.importHistory"
        });
        let name = format!("{action} · {} · {label}", cause.title);
        let id = r.id.clone();
        list = list.child(
            controls(tk)
                .key(format!("history-gap-{pos}"))
                .px(tk.r(0.625))
                .py(tk.r(0.375))
                .radius(tk.r(0.5))
                .fill(tk.warn.bg)
                .child(
                    row()
                        .min_w(0.)
                        .center_y()
                        .gap(tk.r(0.375))
                        .shrink()
                        .child(ui::ic(&I::LINK_2_OFF, tk.r(1.), tk.warn.text))
                        .child(
                            text(cause.title)
                                .font(tk.tsm(600.))
                                .color(tk.warn.text)
                                .wrap()
                                .shrink()
                                .help(cause.provide),
                        ),
                )
                .child(
                    button(
                        tk,
                        format!("history-recover-{pos}"),
                        Variant::Outline,
                        Size::Xs,
                        Some(if connect { &I::WALLET } else { &I::FILE_INPUT }),
                        &action,
                        true,
                    )
                    .label(name)
                    .on_press(move |a: &mut App| {
                        if a.route.path() != "/transactions"
                            || a.locked
                            || a.switching()
                            || a.prefs.hide_sensitive()
                            || a.ov.add_open
                            || crate::wallets::add::submitting(a)
                            || !valid(a)
                            || selected_row(&a.txs, pos).is_none_or(|r| r.id != id)
                            || !a.txs.timeline.open
                            || a.txs.expanded
                            || a.txs.list != ListState::Ready
                            || a.txs.refreshing
                        {
                            return;
                        }
                        // The list carries display labels, never an authoritative wallet ID.
                        // Leave the target unselected, even when the name looks unique.
                        if connect {
                            crate::wallets::add::open(a, Some("descriptor"));
                            a.wallets.add.form.sync_after = false;
                        } else {
                            crate::wallets::add::open_history(a, None);
                        }
                    }),
                ),
        );
    }
    list.child(
        row()
            .w_full()
            .min_w(0.)
            .center_y()
            .gap(tk.r(0.5))
            .child(super::flow_tile(tk, r.flow))
            .child(
                text(label.clone())
                    .font(tk.txs(500.))
                    .color(tk.fg)
                    .grow(1.)
                    .min_w(0.)
                    .truncate()
                    .help_when_truncated(label),
            )
            .child(actions),
    )
}

#[cfg(test)]
mod tests;

// SYNTHETIC. Sparse years, a dense Lightning month, paired wallet moves and
// two independently reported journal gaps. Only the local list is replaced.
pub(super) fn scene(app: &mut App, focused: bool) {
    scene_with_wallets(app, focused, &[]);
}

pub(super) fn scene_with_wallets(app: &mut App, focused: bool, extra: &[&str]) {
    use serde_json::json;
    app.navigate("/transactions?period=all");
    // The timeline asks for more than the table. Loading as the table would
    // replace the synthetic rows on the next poll.
    app.txs.timeline.open = true;
    super::prime(app, false);
    let mut rows = vec![];
    for year in 2016..=2024 {
        for month in 1..=year % 4 + 1 {
            rows.push(json!({"id":format!("old-{year}-{month}"),"account":"Vault","amountSat":900000,"asset":"BTC","date":format!("{year}-{month:02}-11 13:15"),"conf":1}));
        }
    }
    for day in 1..=300 {
        rows.push(json!({"id":format!("ln-{day}"), "account":"Phoenix", "amountSat":-11200,"counter":"Coffee", "asset":"BTC", "paymentMethod":"Lightning","date":format!("2025-03-{:02} 09:20",day%28+1),"conf":1}));
    }
    rows.extend([
        json!({"id":"missing-basis","account":"Vault","amountSat":-11000000,"asset":"BTC","date":"2021-02-02 12:00","queueStatus":"review","quarantineReason":"insufficient_lots"}),
        json!({"id":"buy","account":"Bitstamp","amountSat":5500000,"asset":"BTC","date":"2025-01-11 13:10","counter":"BTC / EUR","paymentMethod":"Exchange","conf":1}),
        json!({"id":"send","account":"Bitstamp -> Vault","type":"Transfer","asset":"BTC","date":"2025-02-12 08:15","pair":{"type":"transfer","outWallet":"Bitstamp","inWallet":"Vault","outAmountSat":5001000,"inAmountSat":5000000,"feeSat":1000,"outAsset":"BTC","inAsset":"BTC"},"conf":1}),
        json!({"id":"topup","account":"Vault -> Phoenix","type":"Transfer","asset":"BTC","date":"2025-04-04 15:10","pair":{"type":"transfer","outWallet":"Vault","inWallet":"Phoenix","outAmountSat":300100,"inAmountSat":300000,"outAsset":"BTC","inAsset":"BTC"},"conf":1}),
        json!({"id":"missing-source","account":"Vault","amountSat":1730000,"asset":"BTC","date":"2025-05-04 07:33","queueStatus":"review","quarantineReason":"ownership_transfer_source_missing","conf":1}),
        json!({"id":"sale","account":"Bitstamp","amountSat":-500000,"asset":"BTC","date":"2025-06-07 17:20","counter":"BTC / EUR","paymentMethod":"Exchange","conf":1}),
        json!({"id":"lunch","account":"Phoenix","amountSat":-15400,"asset":"BTC","date":"2025-06-12 14:15","counter":"Café","paymentMethod":"Lightning","conf":1}),
    ]);
    for (i, wallet) in extra.iter().enumerate() {
        let month = i % 6 + 1;
        rows.push(json!({
            "id":format!("savings-{i}"), "account":wallet,
            "amountSat":(i + 1) * 250000, "asset":"BTC", "counter":"BTC / EUR",
            "date":format!("2025-{month:02}-12 09:00"), "conf":1
        }));
    }
    let fiat = super::fiat_mode(app);
    let ui = &mut app.txs;
    ui.rows = rows.iter().map(Row::parse).collect();
    ui.row_ids = ui.rows.iter().map(|r| r.id.clone()).collect();
    ui.total = rows.len();
    ui.list = ListState::Ready;
    ui.next_cursor = None;
    ui.has_more = false;
    ui.invalidate_wallet_labels();
    ui.refilter(fiat);
    ui.timeline.open = true;
    if focused {
        ui.timeline
            .select(Slot::new("2025-05-04", Scale::Month), "Vault".to_owned(), 0);
    }
}
