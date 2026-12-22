//! The range navigator under the plot (an owner-requested redesign of Recharts' Brush, in the
//! TradingView / Apple Stocks manner): the whole book history as a quiet mini balance line,
//! and the visible range as a window on it, clear inside and dimmed outside, with a slim
//! limiter on each edge.
//!
//! The window is the plot's zoom (`ChartUi::brush`, indices into `Geo::display`, which spans
//! the whole history): dragging a limiter shrinks or widens it and dragging inside slides it,
//! the plot following every frame; a plot zoom or pan moves the window; the range chips put it
//! at their period, and Reset zoom or a double-click returns it there.

use rune::{Color, Cx, El, KeyEvent, Phase, Shape, Tx, el};

use super::data::{BRUSH_MIN_WINDOW_MS, DAY_MS, Win};
use super::interact::pan_win;
use super::{BrushDrag, BrushPart, Geo, View, strings};
use crate::app::App;
use crate::format::Day;
use crate::theme::Tk;

use crate::ui::navigator;
pub use crate::ui::navigator::H;
/// Time slices of the mini line (about one per two points of track at full width).
pub const MINI_BUCKETS: usize = 480;

/// The track's horizontal geometry: the history's first to last moment over `[x0, x1]`,
/// aligned with the plot's frame.
#[derive(Clone, Copy, Debug)]
struct Track {
    x0: f32,
    x1: f32,
    t0: f64,
    t1: f64,
}

impl Track {
    fn x(&self, t: f64) -> f32 {
        if self.t1 <= self.t0 {
            return self.x0;
        }
        self.x0 + ((t - self.t0) / (self.t1 - self.t0)) as f32 * (self.x1 - self.x0)
    }
    fn t(&self, x: f32) -> f64 {
        self.t0 + ((x - self.x0) / (self.x1 - self.x0).max(1.0)) as f64 * (self.t1 - self.t0)
    }
    fn ms_per_pt(&self) -> f64 {
        (self.t1 - self.t0) / (self.x1 - self.x0).max(1.0) as f64
    }
}

/// The window with its start limiter at `t`: inside the history, never closer to the end
/// than the minimum window.
pub fn with_start(first: f64, w: Win, t: f64) -> Win {
    let min = BRUSH_MIN_WINDOW_MS.min(w.hi - first);
    Win {
        lo: t.clamp(first, w.hi - min),
        hi: w.hi,
    }
}

/// The window with its end limiter at `t`.
pub fn with_end(last: f64, w: Win, t: f64) -> Win {
    let min = BRUSH_MIN_WINDOW_MS.min(last - w.lo);
    Win {
        lo: w.lo,
        hi: t.clamp(w.lo + min, last),
    }
}

/// The window moved so its middle sits at `t`, its length kept.
pub fn center_on(first: f64, last: f64, w: Win, t: f64) -> Win {
    pan_win(first, last, w, t - (w.lo + w.hi) / 2.0)
}

/// What one navigator handler needs from the built geometry.
#[derive(Clone, Copy)]
struct Nav {
    view: View,
    track: Track,
    win: Win,
    chip: Win,
}

impl Nav {
    fn apply(&self, s: &mut App, next: Win) {
        s.chart.set_zoom(self.view, self.chip, next);
    }
    /// The drag handler for one part; `Track` is a press on the dimmed history, which centres
    /// the window there and then slides it.
    fn drag(self, part: BrushPart) -> impl Fn(&mut App, &mut rune::Drag, &mut Tx) + 'static {
        move |s: &mut App, d: &mut rune::Drag, tx: &mut Tx| {
            let nav = self;
            let v = nav.view as usize;
            let tr = nav.track;
            if tr.t1 <= tr.t0 || tr.t1.is_nan() || tr.t0.is_nan() {
                return;
            }
            // The plot and the limiters follow the hand at once, never springing after it.
            tx.instant();
            match d.phase {
                Phase::Down => {
                    let (at, part) = if part == BrushPart::Track {
                        // `d.x` is in the track element, which starts at the track's `x0`.
                        let next = center_on(tr.t0, tr.t1, nav.win, tr.t(tr.x0 + d.x));
                        nav.apply(s, next);
                        s.chart.track_press[v] = Some(d.window_point()[0]);
                        (next, BrushPart::Window)
                    } else {
                        (nav.win, part)
                    };
                    s.chart.drag[v] = Some(BrushDrag { part, at_press: at });
                    s.chart.hover[v] = None;
                }
                Phase::Move | Phase::Up => {
                    let Some(drag) = s.chart.drag[v] else { return };
                    let at = drag.at_press;
                    if d.phase == Phase::Up && d.cancelled() {
                        s.chart.drag[v] = None;
                        nav.apply(s, at);
                        return;
                    }
                    let dt = d.dx as f64 * tr.ms_per_pt();
                    let next = match drag.part {
                        BrushPart::Start => with_start(tr.t0, at, at.lo + dt),
                        BrushPart::End => with_end(tr.t1, at, at.hi + dt),
                        _ => pan_win(tr.t0, tr.t1, at, dt),
                    };
                    s.chart.drag[v] = if d.phase == Phase::Up {
                        None
                    } else {
                        Some(drag)
                    };
                    nav.apply(s, next);
                }
            }
        }
    }
    /// A limiter moved by `days` (Left / Right one, Page Up / Down ten, Shift a month), or to
    /// a moment (Home / End).
    fn step_edge(&self, s: &mut App, which: BrushPart, days: f64, to: Option<f64>) {
        let (w, tr) = (self.win, self.track);
        let next = match which {
            BrushPart::Start => with_start(tr.t0, w, to.unwrap_or(w.lo + days * DAY_MS)),
            _ => with_end(tr.t1, w, to.unwrap_or(w.hi + days * DAY_MS)),
        };
        self.apply(s, next);
    }
    /// The window slid by a fraction of its length.
    fn step_window(&self, s: &mut App, frac: f64) {
        self.apply(
            s,
            pan_win(
                self.track.t0,
                self.track.t1,
                self.win,
                self.win.span() * frac,
            ),
        );
    }
    /// Shift + an arrow, which the slider keys pass over (Shift navigates): a month for a
    /// limiter, half the length for the window.
    fn shift_key(
        self,
        which: BrushPart,
    ) -> impl Fn(&mut App, &KeyEvent, &mut Tx) -> bool + 'static {
        move |s: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            let dir = match ev.key {
                rune::Key::Left | rune::Key::Down => -1.0,
                rune::Key::Right | rune::Key::Up => 1.0,
                _ => return false,
            };
            if !ev.mods.shift || ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
                return false;
            }
            match which {
                BrushPart::Start | BrushPart::End => self.step_edge(s, which, dir * 30.0, None),
                _ => self.step_window(s, dir * 0.5),
            }
            tx.instant();
            true
        }
    }
}

/// The navigator: track, mini line, window and limiters.
pub fn brush(app: &App, cx: &mut Cx<App>, tk: &Tk, g: &Geo, view: View, backing: Color) -> El {
    let v = view as usize;
    let key = if view == View::Expanded {
        "chart-brush-x"
    } else {
        "chart-brush"
    };
    let w = cx.layout_size(key).map(|s| s[0]).unwrap_or(900.0);
    // Edge to edge with the plot's frame (`Frame::left` / `right`).
    let margin = if view == View::Expanded { 72.0 } else { 68.0 };
    let times = &g.display_times;
    let (x0, x1) = (margin, (w - margin).max(margin + 2.0));
    let track = Track {
        x0,
        x1,
        t0: times[0],
        t1: times[times.len() - 1],
    };
    let tw = x1 - x0;
    let win = g.win;
    let drag = app.chart.drag[v];
    let (sx, ex) = (track.x(win.lo), track.x(win.hi));
    let nav = Nav {
        view,
        track,
        win,
        chip: g.chip,
    };
    let days_from_start = |t: f64| ((t - track.t0) / DAY_MS).round();
    let total_days = days_from_start(track.t1);

    // The track's drawing, in track coordinates: the mini balance area and line over the whole
    // history, the year (or month) scale, then the dimming outside the window and its edges.
    // The scale's labels sit in the top 12 pt; the line keeps below them.
    let (pad_top, pad_bottom) = (13.0, 4.0);
    let (lo, hi) = g
        .mini
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| {
            (a.min(p.1), b.max(p.1))
        });
    let span = if hi > lo { hi - lo } else { 1.0 };
    let yv = |v: f64| {
        if hi > lo {
            pad_top + (H - pad_top - pad_bottom) * (1.0 - ((v - lo) / span) as f32)
        } else {
            (H + pad_top) / 2.0
        }
    };
    let lx = |t: f64| track.x(t) - x0;
    let points: Vec<_> = g.mini.iter().map(|&(t, b)| [lx(t), yv(b)]).collect();
    let shape = navigator::line(tk, Shape::new(), &points, tw, backing);
    let (_, marks) = super::axes::time_ticks(track.t0, track.t1, tw, 12);
    let (shape, labels) = navigator::scale(
        tk,
        shape,
        marks.into_iter().map(|(t, label)| (lx(t), label)),
    );
    let frame = navigator::Frame {
        x0,
        width: tw,
        start: sx,
        end: ex,
        held: drag.map(|d| d.part),
        pressed: app.chart.track_press[v].is_some(),
    };
    let track_el = navigator::track(tk, shape, &frame).children(labels);

    // A window edge's day (the balance points sit at the end of their day).
    let date = |t: f64| Day::from_epoch_days((t / DAY_MS).floor() as i64).long_ui();
    let reset = move |s: &mut App, tx: &mut Tx| {
        s.chart.reset_zoom(view);
        s.chart.track_press[v] = None;
        tx.instant();
    };
    let attach = |part: BrushPart, el: El| {
        let el = el.on_drag(nav.drag(part)).on_double_press(reset);
        match part {
            BrushPart::Track => el,
            BrushPart::Window => el
                .label(strings::brush_window())
                .a11y_value(format!("{} \u{2013} {}", date(win.lo), date(win.hi)))
                .range_value(
                    days_from_start(win.lo),
                    0.0,
                    (total_days - days_from_start(win.hi) + days_from_start(win.lo)).max(0.0),
                )
                .range_step(1.0)
                // Left / Right slide a tenth of the window (Page Up / Down a whole one), Shift
                // half; Home / End to either end of the history.
                .on_step(move |s: &mut App, delta: i32, tx: &mut Tx| {
                    nav.step_window(s, delta as f64 * 0.1);
                    tx.instant();
                })
                .on_step_limit(move |s: &mut App, max: bool, tx: &mut Tx| {
                    let (w, tr) = (nav.win, nav.track);
                    let by = if max { tr.t1 - w.hi } else { tr.t0 - w.lo };
                    nav.apply(s, pan_win(tr.t0, tr.t1, w, by));
                    tx.instant();
                })
                .on_key(nav.shift_key(part)),
            _ => {
                let start = part == BrushPart::Start;
                let at = if start { win.lo } else { win.hi };
                el.label(if start {
                    strings::brush_start()
                } else {
                    strings::brush_end()
                })
                .a11y_value(date(at))
                .range_value(days_from_start(at), 0.0, total_days)
                .range_step(1.0)
                .on_step(move |s: &mut App, delta: i32, tx: &mut Tx| {
                    nav.step_edge(s, part, delta as f64, None);
                    tx.instant();
                })
                .on_step_limit(move |s: &mut App, max: bool, tx: &mut Tx| {
                    let to = if max { nav.track.t1 } else { nav.track.t0 };
                    nav.step_edge(s, part, 0.0, Some(to));
                    tx.instant();
                })
                .on_key(nav.shift_key(part))
            }
        }
    };
    let mut root = el()
        .key(key)
        .w_full()
        .h(H)
        // Range changes land at once inside the navigator, whatever commit carries them.
        .instant_changes()
        .help(crate::i18n::t("overview:treasury.dragHint"))
        .on_hover_change(move |s: &mut App, on, _tx: &mut Tx| {
            s.chart.brush_hover[v] = on;
            if !on {
                s.chart.track_press[v] = None;
            }
        })
        .on_pointer_move_local(move |s: &mut App, e, tx: &mut Tx| {
            // The double-click slop (4 pt): further away, the window is the window again.
            match s.chart.track_press[v] {
                Some(x) if (e.window_x - x).abs() > 4.0 => s.chart.track_press[v] = None,
                _ => tx.live_only(),
            }
        })
        .child(track_el);
    root = root.children(navigator::controls(tk, &v.to_string(), &frame, attach));
    if app.chart.brush_hover[v] || drag.is_some() {
        root = root.children(navigator::pills(tk, &frame, date(win.lo), date(win.hi)));
    }
    root
}
