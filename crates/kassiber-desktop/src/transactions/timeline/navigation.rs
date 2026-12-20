//! A continuous calendar viewport. The anchor is a date plus a fractional
//! column, so inserting older history does not shift the visible movements.
use rune::{El, Key, KeyEvent, Phase, Tx, WheelEvent};

use super::{Index, ListState, Timeline, TxUi, board, capacity, min_column};
use crate::{
    app::App,
    i18n::t,
    transactions::model::{Dir, SortKey},
};

impl Timeline {
    pub(super) fn jump(&mut self, slot: super::Slot) {
        self.start = Some(slot);
        self.fraction = 0.;
        self.pending_jump = None;
        self.selected = None;
        self.event_pos = 0;
    }

    fn pan(&mut self, to: f32, capacity: usize) {
        let Some(index) = self.index.get() else {
            return;
        };
        let last = index.columns.len().saturating_sub(capacity);
        let x = to.clamp(0., last as f32);
        if x == self.position(index, capacity) {
            return;
        }
        if let Some(col) = index.columns.get(x as usize) {
            self.jump(col.slot);
            self.fraction = x.fract();
        }
    }

    pub(super) fn position(&self, index: &Index, capacity: usize) -> f32 {
        let last = index.columns.len().saturating_sub(capacity) as f32;
        let at = |s| index.columns.partition_point(|c| c.slot < s);
        let mut x = self
            .start
            .map_or(last, |s| at(s) as f32 + self.fraction)
            .min(last);
        if let Some((date, _)) = &self.selected {
            let n = at(*date);
            if index.columns.get(n).is_some_and(|c| c.slot == *date) {
                x = x.clamp((n + 1).saturating_sub(capacity) as f32, n as f32);
            }
        }
        x
    }
}

// Most lists load newest first. An ascending date sort grows on the
// opposite edge. For amount sorting there is no chronological cursor,
// so load on the left as with the default sort and merge by calendar date.
fn near_edge(ui: &TxUi, capacity: usize) -> bool {
    if ui.filtered.is_empty() {
        return true;
    }
    let h = &ui.timeline;
    let index = h.index(ui);
    let first = h.position(index, capacity);
    let left = first <= 1.;
    let right = first + capacity as f32 + 1. >= index.columns.len() as f32;
    if matches!(ui.filters.sort, Some((SortKey::Date, Dir::Asc))) {
        right
    } else {
        left
    }
}

/// Called after the transaction query has been reconciled, never during
/// view construction. Only one local list read can be in flight.
pub(super) fn prefetch(app: &mut App) -> bool {
    let ui = &app.txs;
    let h = &ui.timeline;
    if !h.open
        || ui.expanded
        || !ui.has_more
        || ui.loading_more
        || ui.refreshing
        || ui.list != ListState::Ready
        || ui.next_cursor.is_none()
        || ui.list_key.is_empty()
        || !ui.queue.is_empty()
        || ui.more_failed
        || app.locked
        || app.switching()
        || app.busy.syncing
        || app.prefs.hide_shares()
        || crate::txdetail::view::page_hidden(app)
        || app.route.path() != "/transactions"
    {
        return false;
    }
    let visible = h.visible.get().max(1);
    if !near_edge(ui, visible) {
        return false;
    }
    // With ascending dates the new rows extend the right edge. Leave
    // the reader on the same dates instead of chasing the newest one.
    if h.start.is_none()
        && !ui.filtered.is_empty()
        && matches!(ui.filters.sort, Some((SortKey::Date, Dir::Asc)))
    {
        let index = h.index(ui);
        app.txs.timeline.start =
            Some(index.columns[index.columns.len().saturating_sub(visible)].slot);
    }
    super::super::load_more(app);
    app.txs.loading_more
}

pub(super) fn interactive_plot(
    graph: El,
    board: &board::Board<'_>,
    width: f32,
    visible: usize,
) -> El {
    let count = board.index.columns.len();
    let last = count.saturating_sub(visible);
    let cell = board.cell_w;
    let label = board.label_w;
    let origin = (board.columns[0].slot, board.offset / cell, cell);
    let zoom = board.ui.timeline.zoom;
    let limits = [-1, 0, 1].map(|z| capacity(width, label, min_column(board.tk, z)));
    let overflow = board.width > width + 0.5;
    let vertical = board.lanes.len() > board::VISIBLE_LANES;
    let graph =
        graph
            .key("history-plot")
            .on_wheel(move |a: &mut App, e: WheelEvent, tx: &mut Tx| {
                if e.cancelled {
                    return false;
                }
                let h = &mut a.txs.timeline;
                let Some(index) = h.index.get() else {
                    return false;
                };
                let first = h.position(index, visible);
                // Horizontal trackpad momentum belongs to the timeline, even
                // at its edges, where a swipe must not navigate away.
                if e.dx.abs() > e.dy.abs() || e.mods.shift {
                    let delta = if e.dx != 0. { e.dx } else { e.dy };
                    // Let the enclosing scroll view expose the full precision of
                    // unusually long swap amounts before consuming a boundary swipe.
                    if overflow
                        && (last == 0
                            || (delta < 0. && first >= last as f32)
                            || (delta > 0. && first <= 0.))
                    {
                        return false;
                    }
                    if delta != 0. && last > 0 {
                        tx.instant();
                        h.pan(first - delta / cell, visible);
                    }
                    return true;
                }
                if e.dy == 0. || e.touch || e.momentum || (vertical && !e.mods.ctrl && !e.mods.cmd)
                {
                    return false;
                }
                let next = (zoom + e.dy.signum() as i8).clamp(-1, 1);
                let target = limits[(next + 1) as usize];
                if next == zoom || target.min(count) == visible.min(count) {
                    return false;
                }
                if e.precise {
                    if h.wheel_delta.signum() != e.dy.signum()
                        || e.phase == rune::GesturePhase::Began
                    {
                        h.wheel_delta = 0.;
                    }
                    h.wheel_delta += e.dy;
                    if h.wheel_delta.abs() < 48. {
                        return true;
                    }
                }
                let x = ((e.x - label) / cell).clamp(0., visible as f32 - 0.001);
                let offset = (x / visible as f32 * target as f32) as usize;
                h.set_zoom(next, Some(((first + x) as usize).saturating_sub(offset)));
                true
            });
    if last == 0 {
        return graph;
    }
    graph
        .focusable(true)
        .role("region")
        .label(t("transactions:timeline.title"))
        .on_key(move |a: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
                return false;
            }
            let h = &mut a.txs.timeline;
            let Some(index) = h.index.get() else {
                return false;
            };
            let first = h.position(index, visible);
            let target = match ev.key {
                Key::Left => first.ceil() - 1.,
                Key::Right => first.floor() + 1.,
                Key::Home => 0.,
                Key::End => last as f32,
                _ => return false,
            };
            h.pan(target, visible);
            tx.focus("history-plot", true);
            true
        })
        .claims_drag_axis(true)
        .on_drag(move |a: &mut App, d: &mut rune::Drag, tx: &mut Tx| {
            let h = &mut a.txs.timeline;
            match d.phase {
                Phase::Down => {
                    h.drag = Some(origin);
                }
                Phase::Move => {
                    if let Some((date, fraction, pitch)) = h.drag
                        && let Some(index) = h.index.get()
                    {
                        let start = index.columns.partition_point(|c| c.slot < date);
                        tx.instant();
                        h.pan(start as f32 + fraction - d.dx / pitch, visible);
                    }
                }
                Phase::Up => h.drag = None,
            }
        })
}
