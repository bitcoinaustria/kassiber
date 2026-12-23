//! The whole filtered history below the board, on the Overview chart's navigator: drag the
//! window to move through time and its limiters to choose how much of it the board shows.
//! It counts transactions of matching active periods, including off-screen wallets, and
//! makes no claim about the calendar time between them.
use std::rc::Rc;

use rune::{Drag, El, Key, KeyEvent, Phase, Shape, Tx, el};

use super::{
    Index, MAX_COLUMNS, MAX_ZOOM, MIN_ZOOM, Scale, Slot, Timeline, columns, min_column, names,
};
use crate::{
    app::App,
    i18n::{t, tr},
    theme::Tk,
    ui::{
        self,
        navigator::{self, Frame, H, Part},
    },
};

/// A navigator gesture, in columns of the board.
pub(super) struct Held {
    part: Part,
    /// The window and zoom at the press.
    at: [f32; 2],
    zoom: f32,
    /// Where the hand holds the window now. The board can only follow in whole columns.
    now: [f32; 2],
}

#[derive(Default)]
pub(super) struct Brush {
    held: Option<Held>,
    hover: bool,
    /// Window x of a press on the track, until the pointer moves away.
    press: Option<f32>,
}

impl Brush {
    pub fn active(&self) -> bool {
        self.held.is_some()
    }
}

// Years have equal width, but may contain different numbers of active periods.
// Map both drawing and dragging through the same bounded list of boundaries.
#[derive(Clone)]
struct Axis {
    bounds: Rc<[usize]>,
    pitch: f32,
}

impl Axis {
    fn x(&self, column: f32) -> f32 {
        let i = self
            .bounds
            .partition_point(|&b| b as f32 <= column)
            .saturating_sub(1)
            .min(self.bounds.len() - 2);
        let fraction =
            (column - self.bounds[i] as f32) / (self.bounds[i + 1] - self.bounds[i]) as f32;
        (i as f32 + fraction) * self.pitch
    }

    fn column(&self, x: f32) -> f32 {
        let at = (x / self.pitch).clamp(0., (self.bounds.len() - 1) as f32);
        let i = (at as usize).min(self.bounds.len() - 2);
        self.bounds[i] as f32 + (at - i as f32) * (self.bounds[i + 1] - self.bounds[i]) as f32
    }

    // Bars, unlike the Overview's line: these are counts, not a balance that
    // carries over. The square-root scale keeps quiet periods visible.
    fn activity(&self, tk: &Tk, index: &Index) -> Shape {
        let mut bars = Vec::new();
        let mut peak = 1;
        for (i, pair) in self.bounds.windows(2).enumerate() {
            let len = pair[1] - pair[0];
            let samples = len.min((self.pitch / 4.).clamp(1., 12.) as usize);
            let step = self.pitch / samples as f32;
            for j in 0..samples {
                let start = pair[0] + j * len / samples;
                let end = pair[0] + (j + 1) * len / samples;
                let n = index.counts(start..end).0;
                peak = peak.max(n);
                bars.push((i as f32 * self.pitch + (j as f32 + 0.5) * step, step, n));
            }
        }
        let (top, bottom) = (13., H - 3.);
        bars.into_iter().fold(Shape::new(), |shape, (x, step, n)| {
            let height = (bottom - top) * (n as f32 / peak as f32).sqrt();
            shape.line(
                [x, bottom],
                [x, bottom - height],
                (step * 0.72).min(8.),
                rune::LineCap::Butt,
                tk.chart_btc.alpha(0.55),
            )
        })
    }
}

/// How much of the history the board shows, and what fits at another zoom.
#[derive(Clone, Copy)]
pub(super) struct Span {
    pub count: usize,
    pub visible: usize,
    pub width: f32,
    pub rem: f32,
    /// First column on the board, with its hidden fraction.
    pub position: f32,
}

impl Span {
    fn window(&self) -> [f32; 2] {
        [self.position, self.position + self.visible as f32]
    }

    /// The periods this span was measured on. A handler may outlive them.
    fn index<'a>(&self, h: &'a Timeline) -> Option<&'a Index> {
        h.index.get().filter(|i| i.columns.len() == self.count)
    }

    pub fn fits(&self, zoom: f32) -> usize {
        columns(self.width, self.rem, min_column(self.rem, zoom), self.count).0
    }

    /// The zoom at which the board shows `n` columns, as far as they stay readable.
    fn zoom(&self, n: f32) -> f32 {
        let names = names(self.width, self.rem);
        ((self.width - names).max(1.) / (n + 0.5) / min_column(self.rem, 0.))
            .log(1.4)
            .clamp(MIN_ZOOM, MAX_ZOOM)
    }

    /// The reverse, in parts of columns: what a hand between two steps sees.
    fn wide(&self, zoom: f32) -> f32 {
        let room = (self.width - names(self.width, self.rem)) / min_column(self.rem, zoom);
        (room - (zoom - MIN_ZOOM).min(0.5))
            .clamp(1., MAX_COLUMNS)
            .min(self.count as f32)
    }

    /// Follows a hand that is still moving. Only letting go needs whole columns.
    fn follow(&self, h: &mut Timeline, part: Part, [lo, hi]: [f32; 2]) {
        let n = (hi - lo).clamp(self.wide(MAX_ZOOM), self.wide(MIN_ZOOM));
        let lo = if part == Part::Start { hi - n } else { lo };
        h.zoom = self.zoom(n);
        self.live(h, lo, n);
    }

    fn live(&self, h: &mut Timeline, lo: f32, n: f32) {
        let lo = lo.clamp(0., self.count as f32 - n);
        h.fold.clear();
        h.pending_jump = None;
        h.live = Some([lo, lo + n]);
    }

    /// Scales about `share` of the way across the board. False at the last step.
    pub fn pinch(&self, h: &mut Timeline, delta: f32, share: f32) -> bool {
        let [lo, hi] = h.live.unwrap_or_else(|| {
            if self.visible < self.count {
                h.zoom = self.zoom(self.visible as f32);
            }
            self.window()
        });
        let next = (h.zoom + delta).clamp(MIN_ZOOM, MAX_ZOOM);
        if next == h.zoom {
            return false;
        }
        h.zoom = next;
        h.over = 0.;
        let n = self.wide(next);
        self.live(h, lo + share * (hi - lo - n), n);
        true
    }

    pub fn settle(&self, h: &mut Timeline) {
        let Some([lo, hi]) = h.live else { return };
        let n = (hi - lo).round();
        if n as usize == self.count {
            h.set_zoom(h.zoom, Some(0));
        } else {
            self.resize(h, Part::End, [lo.round(), lo.round() + n]);
        }
    }

    /// Shows about `lo..hi`, keeping the limiter that is not held in place.
    fn resize(&self, h: &mut Timeline, part: Part, [lo, hi]: [f32; 2]) {
        h.live = None;
        h.zoom = self.zoom((hi - lo).round().clamp(1., self.count as f32));
        let visible = self.fits(h.zoom);
        let first = if part == Part::Start {
            (hi.round() as usize).saturating_sub(visible)
        } else {
            lo.round() as usize
        }
        .min(self.count - visible);
        let Some(index) = self.index(h) else { return };
        let slot = index.columns[first].slot;
        let last = index.columns[first + visible - 1].slot;
        h.fold.clear();
        h.start = Some(slot);
        h.fraction = 0.;
        h.pending_jump = None;
        if h.selected
            .as_ref()
            .is_some_and(|(at, _)| *at < slot || *at > last)
        {
            h.selected = None;
            h.event_pos = 0;
        }
    }

    /// Settles a resized window. A range the board cannot show in these
    /// periods changes to longer ones, and a very short one to shorter ones.
    fn commit(&self, h: &mut Timeline, part: Part, [lo, hi]: [f32; 2]) {
        self.resize(h, part, [lo, hi]);
        let Some(index) = self.index(h) else { return };
        let wanted = hi - lo;
        let range = lo.round() as usize..(hi.round() as usize).clamp(1, self.count);
        let from = index.columns[range.start.min(range.end - 1)].slot;
        if from == Slot::Unknown {
            return;
        }
        let most = self.fits(MIN_ZOOM);
        if wanted > most as f32 + 0.5 && h.scale != Scale::Year {
            let periods = |scale: Scale| {
                let mut slots: Vec<_> = index.columns[range.clone()]
                    .iter()
                    .map(|c| c.slot.at_scale(scale))
                    .collect();
                slots.dedup();
                slots.len()
            };
            let scale = if h.scale == Scale::Day && periods(Scale::Month) <= most {
                Scale::Month
            } else {
                Scale::Year
            };
            let zoom = self.zoom(periods(scale) as f32);
            h.rescale(scale, Some(from), zoom);
        } else if wanted < self.fits(MAX_ZOOM) as f32 - 0.5 && h.scale != Scale::Day {
            let scale = if h.scale == Scale::Year {
                Scale::Month
            } else {
                Scale::Day
            };
            h.rescale(scale, Some(from), MIN_ZOOM);
        }
    }

    fn restore(&self, h: &mut Timeline, held: &Held) {
        h.live = None;
        h.zoom = held.zoom;
        h.pan(held.at[0], self.fits(held.zoom));
    }

    /// Dragging the date axis: the date under the hand follows it while the
    /// last one stays, so the time between them is squeezed or stretched.
    pub fn squeeze(self) -> impl Fn(&mut App, &mut Drag, &mut Tx) + 'static {
        move |a: &mut App, d: &mut Drag, tx: &mut Tx| {
            let h = &mut a.txs.timeline;
            // Follow the hand at once. Letting go eases into whole columns.
            if d.phase != Phase::Up {
                tx.instant();
            }
            if d.phase == Phase::Down {
                let at = self.window();
                d.data = (d.w - d.x).max(6. * self.rem);
                h.brush.held = Some(Held {
                    part: Part::Start,
                    at,
                    zoom: h.zoom,
                    now: at,
                });
                return;
            }
            let Some(mut held) = h.brush.held.take() else {
                return;
            };
            if d.phase == Phase::Up && d.cancelled() {
                return self.restore(h, &held);
            }
            let [lo, hi] = held.at;
            let count = self.count as f32;
            let distance = (d.data - d.dx).max(2. * self.rem);
            let wanted = ((hi - lo) * d.data / distance).clamp(1., count);
            let lo = (hi - wanted).max(0.);
            held.now = [lo, (lo + wanted).min(count)];
            if d.phase == Phase::Move {
                h.known[0] = true;
                self.follow(h, held.part, held.now);
                h.brush.held = Some(held);
            } else if d.dx != 0. {
                self.commit(h, held.part, held.now);
            } else if h.live.is_some() {
                // Back where it started.
                self.restore(h, &held);
            }
        }
    }

    /// The usual size, still ending at the same date.
    pub fn unsqueeze(self) -> impl Fn(&mut App, &mut Tx) + 'static {
        move |a: &mut App, tx: &mut Tx| {
            let end = self.window()[1].round() as usize;
            let h = &mut a.txs.timeline;
            h.brush = Brush::default();
            h.set_zoom(0., Some(end.saturating_sub(self.fits(0.))));
            tx.instant();
        }
    }

    /// Zooming on past the last step changes to longer or shorter periods.
    /// `at` is the period under the pointer, `share` where on the board that is.
    pub fn cross(&self, h: &mut Timeline, delta: f32, at: usize, share: f32) -> bool {
        let Some(index) = self.index(h) else {
            return false;
        };
        let slot = index.columns[at.min(self.count - 1)].slot;
        let (scale, zoom) = match h.scale {
            Scale::Day if delta < 0. => (Scale::Month, 0.),
            Scale::Month if delta < 0. => (Scale::Year, 0.),
            Scale::Year if delta > 0. => (Scale::Month, MIN_ZOOM),
            Scale::Month if delta > 0. => (Scale::Day, MIN_ZOOM),
            _ => return false,
        };
        // Longer periods have nothing to add once all of them are on the board.
        if slot == Slot::Unknown || delta < 0. && self.visible >= self.count {
            return false;
        }
        if h.over * delta < 0. {
            h.over = 0.;
        }
        h.over += delta;
        if h.over.abs() < OVERSHOOT {
            return true;
        }
        // Those periods may still have to be read. Name the one under the
        // pointer and how many belong on its left.
        let room = columns(self.width, self.rem, min_column(self.rem, zoom), usize::MAX).0;
        h.rescale(scale, Some(slot), zoom);
        h.fraction = -(share * room as f32).floor();
        true
    }
}

/// What the navigator's handlers need from the board that was built.
#[derive(Clone)]
struct Nav {
    axis: Axis,
    span: Span,
}

impl std::ops::Deref for Nav {
    type Target = Span;

    fn deref(&self) -> &Span {
        &self.span
    }
}

impl Nav {
    fn drag(self, part: Part) -> impl Fn(&mut App, &mut Drag, &mut Tx) + 'static {
        move |a: &mut App, d: &mut Drag, tx: &mut Tx| {
            let h = &mut a.txs.timeline;
            // The board and the limiters follow the hand at once, never springing
            // after it. Letting go eases into whole columns.
            if d.phase != Phase::Up {
                tx.instant();
            }
            let axis = &self.axis;
            let span = self.visible as f32;
            match d.phase {
                Phase::Down => {
                    let mut at = self.window();
                    if part == Part::Track {
                        let last = self.count as f32 - span;
                        let lo = (axis.column(d.x) - span / 2.).clamp(0., last);
                        h.pan(lo, self.visible);
                        at = [lo, lo + span];
                        h.brush.press = Some(d.window_point()[0]);
                    }
                    h.brush.held = Some(Held {
                        part: if part == Part::Track {
                            Part::Window
                        } else {
                            part
                        },
                        at,
                        zoom: h.zoom,
                        now: at,
                    });
                }
                Phase::Move | Phase::Up => {
                    let Some(mut held) = h.brush.held.take() else {
                        return;
                    };
                    let [lo, hi] = held.at;
                    if d.phase == Phase::Up && d.cancelled() {
                        return self.restore(h, &held);
                    }
                    let shifted = |edge: f32| axis.column(axis.x(edge) + d.dx);
                    held.now = match held.part {
                        Part::Start => [shifted(lo).clamp(0., hi - 1.), hi],
                        Part::End => [lo, shifted(hi).clamp(lo + 1., self.count as f32)],
                        _ => {
                            let lo = shifted(lo).clamp(0., self.count as f32 - span);
                            [lo, lo + span]
                        }
                    };
                    let up = d.phase == Phase::Up;
                    match held.part {
                        // Keep the movement continuous but leave the outer cards readable.
                        Part::Window | Part::Track => {
                            let lo = held.now[0];
                            h.pan(if up { lo.round() } else { lo }, self.visible);
                        }
                        // A press without a movement must not switch the period.
                        part if up && d.dx != 0. => self.commit(h, part, held.now),
                        part if !up => self.follow(h, part, held.now),
                        _ if h.live.is_some() => self.restore(h, &held),
                        _ => {}
                    }
                    if !up {
                        h.brush.held = Some(held);
                    }
                }
            }
        }
    }

    /// Moves a limiter or the window by whole columns.
    fn step(&self, h: &mut Timeline, part: Part, by: f32) {
        let [lo, hi] = self.window();
        let count = self.count as f32;
        match part {
            Part::Start => self.commit(h, part, [(lo + by).clamp(0., hi - 1.), hi]),
            Part::End => self.commit(h, part, [lo, (hi + by).clamp(lo + 1., count)]),
            _ => h.pan((lo + by).clamp(0., count), self.visible),
        }
    }

    /// Shift + an arrow, which the slider keys pass over: half a window.
    fn shift_key(self, part: Part) -> impl Fn(&mut App, &KeyEvent, &mut Tx) -> bool + 'static {
        move |a: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            let dir = match ev.key {
                Key::Left | Key::Down => -1.,
                Key::Right | Key::Up => 1.,
                _ => return false,
            };
            if !ev.mods.shift || ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
                return false;
            }
            let half = (self.visible / 2).max(1) as f32;
            self.step(&mut a.txs.timeline, part, dir * half);
            tx.instant();
            true
        }
    }
}

fn reset(a: &mut App, tx: &mut Tx) {
    let h = &mut a.txs.timeline;
    h.brush = Brush::default();
    h.set_zoom(0., None);
    h.start = None;
    h.selected = None;
    h.event_pos = 0;
    tx.instant();
}

/// How far to zoom past the last step before the period changes. Large enough
/// that the end of an ordinary pinch or a single wheel step does not cross it.
const OVERSHOOT: f32 = 0.75;

/// `left` is where the board's dates start, so both share one axis edge.
pub(super) fn strip(tk: &Tk, h: &Timeline, index: &Index, span: Span, left: f32, hide: bool) -> El {
    let (count, width) = (span.count, span.width);
    let tw = (width - left).max(1.);
    let max = (tw / tk.r(3.9)).clamp(4., 32.) as usize;
    // Undated observations retain their own part of the track at every width.
    let tail = usize::from(
        index
            .columns
            .last()
            .is_some_and(|c| c.slot == Slot::Unknown),
    );
    // Prefer actual year boundaries. At narrow widths fall back to compact,
    // equally sized bins.
    let mut years = Vec::new();
    let mut start = 0;
    let available = tw - tail as f32 * tk.r(6.);
    let capacity = (available / tk.r(3.4)).clamp(0., 32.) as usize;
    while !hide && start < count - tail && years.len() < capacity {
        let year = index.columns[start].slot.at_scale(Scale::Year);
        years.push(start);
        start += index.columns[start..].partition_point(|c| c.slot.at_scale(Scale::Year) == year);
    }
    let annual = start == count - tail && years.len() >= 2;
    let bins = if annual {
        years.len() + tail
    } else {
        max.min(count)
    };
    let extent = |i| {
        if i == bins {
            count
        } else if annual {
            years.get(i).copied().unwrap_or(count - tail)
        } else {
            i * (count - tail) / (bins - tail)
        }
    };
    let date = |i: usize| {
        if hide {
            tr(
                "transactions:timeline.period",
                &[("n", &(i + 1).to_string())],
            )
        } else {
            index.columns[i].slot.label(h.scale)
        }
    };
    let axis = Axis {
        bounds: (0..=bins).map(extent).collect(),
        pitch: tw / bins as f32,
    };
    let window = h
        .brush
        .held
        .as_ref()
        .map(|held| held.now)
        .or(h.live_in(index))
        .unwrap_or(span.window());
    let frame = Frame {
        x0: left,
        width: tw,
        start: left + axis.x(window[0]),
        end: left + axis.x(window[1]),
        held: h.brush.held.as_ref().map(|held| held.part),
        pressed: h.brush.press.is_some(),
    };
    let marks = axis.bounds[..bins]
        .iter()
        .enumerate()
        .filter_map(|(i, &c)| {
            let label = if annual {
                index.columns[c].slot.label(Scale::Year)
            } else if !hide && axis.pitch >= tk.r(3.5) {
                match (index.columns[c].slot, h.scale) {
                    (Slot::Dated(day), Scale::Day) => day.month_day_ui(),
                    _ => date(c),
                }
            } else {
                return None;
            };
            Some((i as f32 * axis.pitch, label))
        });
    let (shape, labels) = navigator::scale(tk, axis.activity(tk, index), marks);
    // A dot marks a stretch with documented gaps. The toolbar jumps to them.
    let gaps = axis
        .bounds
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| !hide && index.counts(pair[0]..pair[1]).1 > 0)
        .map(|(i, _)| {
            ui::dot(5., tk.warn.text)
                .absolute((i + 1) as f32 * axis.pitch - 9., 4.)
                .inert()
                .a11y_hidden()
        });
    let track = navigator::track(tk, shape, &frame)
        .children(labels)
        .children(gaps);
    let nav = Nav { axis, span };
    let first = |x: f32| (x.round() as usize).min(count - 1);
    let last = |x: f32| (x.round() as usize).clamp(1, count) - 1;
    let (from, to) = (date(first(window[0])), date(last(window[1])));
    let attach = |part: Part, el: El| {
        let el = el.on_drag(nav.clone().drag(part)).on_double_press(reset);
        if part == Part::Track {
            return el;
        }
        let (label, value, at) = match part {
            Part::Start => ("brushStart", from.clone(), window[0]),
            Part::End => ("brushEnd", to.clone(), window[1]),
            _ => ("brushWindow", format!("{from} – {to}"), window[0]),
        };
        let (steps, limits) = (nav.clone(), nav.clone());
        el.label(t(&format!("overview:chartTools.{label}")))
            .a11y_value(value)
            .range_value(at as f64, 0., count as f64)
            .range_step(1.)
            .on_step(move |a: &mut App, delta: i32, tx: &mut Tx| {
                steps.step(&mut a.txs.timeline, part, delta as f32);
                tx.instant();
            })
            .on_step_limit(move |a: &mut App, max: bool, tx: &mut Tx| {
                let by = if max { count as f32 } else { -(count as f32) };
                limits.step(&mut a.txs.timeline, part, by);
                tx.instant();
            })
            .on_key(nav.clone().shift_key(part))
    };
    let mut strip = el()
        .key("history-overview")
        .w_full()
        .h(H)
        .instant_changes()
        .role("group")
        .label(t("transactions:timeline.periods"))
        .help(t("overview:treasury.dragHint"))
        .on_hover_change(|a: &mut App, on, _: &mut Tx| {
            let brush = &mut a.txs.timeline.brush;
            brush.hover = on;
            if !on {
                brush.press = None;
            }
        })
        .on_pointer_move_local(|a: &mut App, e, tx: &mut Tx| {
            // The double-click slop: further away, the window is the window again.
            let brush = &mut a.txs.timeline.brush;
            match brush.press {
                Some(x) if (e.window_x - x).abs() > 4. => brush.press = None,
                _ => tx.live_only(),
            }
        })
        .child(track)
        .children(navigator::controls(tk, "history", &frame, attach));
    if h.brush.hover || h.brush.active() {
        strip = strip.children(navigator::pills(tk, &frame, from, to));
    }
    strip
}
