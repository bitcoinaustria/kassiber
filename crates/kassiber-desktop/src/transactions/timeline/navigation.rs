//! A continuous calendar viewport. The anchor is a date plus a fractional
//! column, so inserting older history does not shift the visible movements.
use rune::{El, Key, KeyEvent, Phase, Tx, WheelEvent};

use super::{Index, ListState, Timeline, TxUi, board, columns, min_column};
use crate::{
    app::App,
    i18n::t,
    transactions::model::{Dir, SortKey},
};

pub(super) const SCROLL: &str = "history-wallet-scroll";

/// Two rows in the space of one, up to one in the space of two.
const ROWS: f32 = 1.;

/// Dragging the wallet names squeezes or stretches the rows below the top one.
pub(super) fn rail(names: El, vertical: bool, least: f32) -> El {
    names
        .cursor(rune::Cursor::ResizeRow)
        .on_drag(move |a: &mut App, d: &mut rune::Drag, tx: &mut Tx| {
            let h = &mut a.txs.timeline;
            if d.phase == Phase::Down {
                h.held_rows = Some((h.rows, d.y.max(least)));
                return;
            }
            let Some((rows, y)) = h.held_rows else { return };
            tx.instant();
            if d.cancelled() {
                h.set_rows(rows);
            } else if d.phase == Phase::Move {
                h.known[1] = true;
                h.set_rows(rows + ((y + d.dy) / y).max(0.1).log2());
            }
            if d.phase == Phase::Up {
                h.held_rows = None;
            }
        })
        .on_double_press(|a: &mut App, tx: &mut Tx| {
            a.txs.timeline.set_rows(0.);
            tx.instant();
        })
        .on_wheel(move |a: &mut App, e: WheelEvent, tx: &mut Tx| {
            // As on the dates: a mouse wheel scales, unless there are rows to scroll to.
            let scales = e.mods.ctrl || e.mods.cmd || !(e.precise || vertical);
            if e.cancelled || e.touch || e.momentum || e.mods.shift || e.dy == 0. || !scales {
                return false;
            }
            let delta = if e.precise {
                e.dy / 200.
            } else {
                e.ticks.unwrap_or(e.dy.signum()) * 0.25
            };
            a.txs.timeline.stretch(delta, tx)
        })
        .on_magnify(|a: &mut App, e: rune::MagnifyEvent, tx: &mut Tx| {
            // The whole pinch belongs to the rows, its first touch and their
            // limits included. Otherwise the dates behind them would scale.
            let stretched =
                !e.cancelled && a.txs.timeline.stretch((1. + e.delta).max(0.1).log2(), tx);
            stretched || !e.cancelled && !e.wheel
        })
}

impl Timeline {
    fn set_rows(&mut self, rows: f32) {
        self.fold.clear();
        self.rows = rows.clamp(-ROWS, ROWS);
    }

    fn stretch(&mut self, by: f32, tx: &mut Tx) -> bool {
        let before = self.rows;
        self.set_rows(before + by);
        tx.instant();
        self.rows != before
    }

    pub(super) fn jump(&mut self, slot: super::Slot) {
        self.fold.clear();
        self.start = Some(slot);
        self.fraction = 0.;
        self.live = None;
        self.pending_jump = None;
        self.selected = None;
        self.event_pos = 0;
    }

    pub(super) fn pan(&mut self, to: f32, capacity: usize) {
        let Some(index) = self.index.get() else {
            return;
        };
        self.live = None;
        let last = index.columns.len().saturating_sub(capacity);
        let x = to.clamp(0., last as f32);
        if x == self.position(index, capacity) {
            return;
        }
        if let Some(col) = index.columns.get(x as usize) {
            self.fold.clear();
            self.start = Some(col.slot);
            self.pending_jump = None;
            if let Some((date, _)) = &self.selected {
                let n = index.columns.partition_point(|c| c.slot < *date) as f32;
                if n < x || n + 1. > x + capacity as f32 {
                    self.selected = None;
                    self.event_pos = 0;
                }
            }
            self.fraction = x.fract();
        }
    }

    /// A held window means nothing once fewer periods are left than it spans.
    pub(super) fn live_in(&self, index: &Index) -> Option<[f32; 2]> {
        self.live.filter(|w| w[1] <= index.columns.len() as f32)
    }

    pub(super) fn position(&self, index: &Index, capacity: usize) -> f32 {
        if let Some([lo, _]) = self.live_in(index) {
            return lo;
        }
        let last = index.columns.len().saturating_sub(capacity) as f32;
        let at = |s| index.columns.partition_point(|c| c.slot < s);
        let mut x = self
            .start
            .map_or(last, |s| at(s) as f32 + self.fraction)
            .clamp(0., last);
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

/// Two fingers scale the board around the point between them. Changing the
/// period takes the board away until the new one is read, so its card listens.
pub(super) fn pinchable(card: El) -> El {
    card.on_magnify(|a: &mut App, e: rune::MagnifyEvent, tx: &mut Tx| {
        use rune::GesturePhase::{Began, Ended};
        let h = &mut a.txs.timeline;
        if e.wheel {
            return false;
        }
        let layout = h.layout.get();
        if e.phase == Began {
            h.over = 0.;
            h.pinching = layout.is_some();
            return h.pinching;
        }
        if !h.pinching {
            return false;
        }
        if e.phase == Ended || e.cancelled {
            // Ease into whole columns, as a drag does.
            h.pinching = false;
            match layout {
                Some((span, _)) => span.settle(h),
                None => h.live = None,
            }
            return true;
        }
        let delta = (1. + e.delta).max(0.1).log(1.4);
        if let Some((span, label)) = layout
            && delta != 0.
        {
            tx.instant();
            let share = ((e.x - label) / (span.width - label)).clamp(0., 1.);
            if !span.pinch(h, delta, share)
                && let Some(index) = h.index.get()
            {
                let anchor = h.position(index, span.visible) + share * span.visible as f32;
                span.cross(h, delta, anchor as usize, share);
            }
        }
        // Refusing a movement, even at the last step, would end the gesture.
        true
    })
}

pub(super) fn interactive_plot(graph: El, board: &board::Board<'_>, vertical: bool) -> El {
    let span = board.span;
    let super::overview::Span {
        count,
        visible,
        width,
        ..
    } = span;
    let last = count.saturating_sub(visible);
    let cell = board.cell_w;
    let label = board.label_w;
    let origin = (board.columns[0].slot, board.offset / cell, cell);
    let rem = board.tk.r(1.);
    let zoom_at = move |h: &mut Timeline, x: f32, delta: f32, tx: &mut Tx| {
        if !delta.is_finite() || !x.is_finite() {
            return false;
        }
        let next = (h.zoom + delta).clamp(super::MIN_ZOOM, super::MAX_ZOOM);
        let Some(index) = h.index.get() else {
            return false;
        };
        let at = ((x - label) / cell).clamp(0., visible as f32 - 0.001);
        if next == h.zoom {
            let anchor = (h.position(index, visible) + at) as usize;
            tx.instant();
            return span.cross(h, delta, anchor, at / visible as f32);
        }
        h.over = 0.;
        h.fold.clear();
        let (target, next_label) = columns(width, rem, min_column(rem, next), count);
        if target != visible {
            // Keep the period under the pointer and land on whole columns
            // so the amounts at either edge remain readable after a pinch.
            let next_cell = ((width - next_label) / target as f32).max(1.);
            let offset = ((x - next_label) / next_cell).clamp(0., target as f32 - 0.001) as usize;
            let anchor = (h.position(index, visible) + at) as usize;
            h.set_zoom(next, Some(anchor.saturating_sub(offset)));
        } else {
            // Small pinch deltas can change row height without crossing a column boundary.
            h.zoom = next;
        }
        tx.instant();
        true
    };
    let overflow = board.width > width + 0.5;
    let graph = graph
        .key("history-plot")
        .on_wheel(move |a: &mut App, e: WheelEvent, tx: &mut Tx| {
            if e.cancelled {
                return false;
            }
            let h = &mut a.txs.timeline;
            h.fold.clear();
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
            // Two-finger scrolling stays a scroll even when all wallets fit.
            if e.dy == 0.
                || e.touch
                || e.momentum
                || ((e.precise || vertical) && !e.mods.ctrl && !e.mods.cmd)
            {
                return false;
            }
            let delta = if e.precise {
                e.dy / 120.
            } else {
                e.ticks.unwrap_or(e.dy.signum()) * super::ZOOM_STEP
            };
            zoom_at(h, e.x, delta, tx)
        })
        .on_magnify(move |a: &mut App, e: rune::MagnifyEvent, tx: &mut Tx| {
            let h = &mut a.txs.timeline;
            // A pinch belongs to the card, which stays while its periods change.
            if h.pinching || e.phase == rune::GesturePhase::Began && !e.wheel {
                return false;
            }
            !e.cancelled && zoom_at(h, e.x, (1. + e.delta).max(0.1).log(1.4), tx)
        })
        .on_smart_magnify(move |a: &mut App, x, _, tx| {
            let h = &mut a.txs.timeline;
            let target = if h.zoom >= 0.75 { 0. } else { 1. };
            zoom_at(h, x, target - h.zoom, tx)
        })
        .focusable(true)
        .role("region")
        .label(t("transactions:timeline.title"))
        .on_key(move |a: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            if ev.mods.cmd || ev.mods.ctrl {
                return false;
            }
            let h = &mut a.txs.timeline;
            if ev.mods.alt {
                return match ev.key {
                    Key::Up => h.stretch(0.25, tx),
                    Key::Down => h.stretch(-0.25, tx),
                    _ => false,
                };
            }
            if let Key::Text(s) = &ev.key {
                let delta = match s.as_str() {
                    "+" | "=" => super::ZOOM_STEP,
                    "-" | "−" | "_" => -super::ZOOM_STEP,
                    "0" => {
                        let rows = h.stretch(-h.rows, tx);
                        return zoom_at(h, (width + label) / 2., -h.zoom, tx) || rows;
                    }
                    _ => return false,
                };
                return zoom_at(h, (width + label) / 2., delta, tx);
            }
            if last == 0 {
                return false;
            }
            let Some(index) = h.index.get() else {
                return false;
            };
            let first = h.position(index, visible);
            let step = if ev.mods.shift {
                (visible / 2).max(1) as f32
            } else {
                1.
            };
            let target = match ev.key {
                Key::Left => first.ceil() - step,
                Key::Right => first.floor() + step,
                Key::Home => 0.,
                Key::End => last as f32,
                _ => return false,
            };
            h.pan(target, visible);
            tx.focus("history-plot", true);
            true
        });
    if last == 0 && !vertical {
        return graph;
    }
    graph
        .claims_drag_axis(true)
        .on_drag(move |a: &mut App, d: &mut rune::Drag, tx: &mut Tx| {
            let h = &mut a.txs.timeline;
            match d.phase {
                Phase::Down => {
                    h.drag = Some(origin);
                }
                Phase::Move => {
                    // Like a map: the rows follow the hand as the dates do.
                    if vertical {
                        tx.instant();
                        tx.scroll_by_f64(SCROLL, None, Some((d.data - d.dy).into()));
                        d.data = d.dy;
                    }
                    if let Some((date, fraction, pitch)) = h.drag
                        && let Some(index) = h.index.get()
                    {
                        let start = index.columns.partition_point(|c| c.slot < date);
                        tx.instant();
                        h.pan(start as f32 + fraction - d.dx / pitch, visible);
                    }
                }
                Phase::Up => {
                    // A flick carries on a little, then the dates come to rest
                    // on whole columns instead of leaving half a card.
                    if let Some((_, _, pitch)) = h.drag.take()
                        && d.dx != 0.
                        && last > 0
                        && let Some(index) = h.index.get()
                    {
                        let half = (visible / 2) as f32;
                        let flick = (d.velocity()[0] * 0.12 / pitch).clamp(-half, half);
                        h.pan((h.position(index, visible) - flick).round(), visible);
                    }
                }
            }
        })
}
