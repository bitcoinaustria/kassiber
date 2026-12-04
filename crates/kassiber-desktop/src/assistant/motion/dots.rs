//! The dot loader (a 5×5 grid in the wordmark's pixel grammar) and the figure placeholder (dots
//! rising into bars). Each dot's brightness is a pure function of the clock, seeded per dot, so
//! a frame needs nothing but `app.clock`; a trail is the brightest of a few recent samples, each
//! dimmed by its age. Bright dots shift toward Bitcoin orange and gain a faint halo.

use std::f32::consts::TAU;

use rune::{Color, El, Shape, canvas, el};

use super::Kind;
use crate::app::App;
use crate::theme::Tk;

const GRID: usize = 5;
/// Trail samples, `STEP` seconds apart.
const TRAIL: usize = 8;
const STEP: f64 = 1.0 / 30.0;

/// The clock a still loader (Reduce Motion) is drawn at, per kind: a moment where each pattern
/// reads at a glance (a few lit dots; the cursor mid-ledger; bars of different heights).
fn rest(kind: Kind) -> f64 {
    match kind {
        Kind::Thinking => 1.3,
        Kind::Reading => 0.83,
        Kind::Drawing => 0.6,
    }
}

/// Per-dot twinkle phase and rate, seeded so each dot keeps its own rhythm.
fn seeds() -> [(f64, f64); GRID * GRID] {
    let mut next = crate::art::rng(0x5eed_d075);
    let mut s = [(0.0, 0.0); GRID * GRID];
    for d in &mut s {
        *d = (next() * std::f64::consts::TAU, 1.05 + 1.9 * next());
    }
    s
}

/// A dot's brightness at clock `t`, before its trail.
fn raw(kind: Kind, i: usize, t: f64, seed: (f64, f64)) -> f64 {
    let (r, c) = ((i / GRID) as f64, (i % GRID) as f64);
    match kind {
        Kind::Thinking => {
            let e = 0.5 + 0.5 * (seed.0 + t * seed.1 * 1.1).sin();
            0.07 + 0.93 * e.powi(5)
        }
        Kind::Reading => {
            let at = (0.7 * t).rem_euclid(1.0) * (GRID * GRID) as f64;
            let n = (i as f64 - at).abs();
            let mut e = if n < 1.6 { 1.0 - n / 1.6 } else { 0.0 };
            // The row being read stays half lit behind the cursor.
            if (i as f64) < at && r == (at / GRID as f64).floor() {
                e = e.max(0.3);
            }
            0.06 + 0.94 * e
        }
        Kind::Drawing => {
            let h = 2.5 + 2.5 * (t * 2.4 + c * 0.9).sin();
            let on = if (GRID as f64 - 1.0 - r) < h {
                1.0
            } else {
                0.0
            };
            0.06 + 0.94 * on * (0.55 + 0.45 * (t * 3.0 + c).sin())
        }
    }
}

/// A dot's brightness at `t` (0–1), with its trail.
fn value(kind: Kind, i: usize, t: f64, seed: (f64, f64)) -> f32 {
    let decay = match kind {
        Kind::Thinking => return raw(kind, i, t, seed) as f32,
        Kind::Reading => 2.4,
        Kind::Drawing => 3.0,
    };
    (0..TRAIL)
        .map(|j| {
            let age = j as f64 * STEP;
            raw(kind, i, t - age, seed) - decay * age
        })
        .fold(0.0, f64::max)
        .clamp(0.0, 1.0) as f32
}

fn disc(shape: Shape, cx: f32, cy: f32, r: f32, color: Color) -> Shape {
    let pts: Vec<[f32; 2]> = (0..12)
        .map(|k| {
            let a = k as f32 / 12.0 * TAU;
            [cx + r * a.cos(), cy + r * a.sin()]
        })
        .collect();
    shape.fill(pts, color)
}

/// The dots' resting colour: near-white on dark, the foreground on light.
fn base(tk: &Tk) -> Color {
    if tk.dark {
        rune::color::hex("#ebebeb").unwrap_or(tk.fg)
    } else {
        tk.fg
    }
}

/// The loader's frame at clock `t`, `size` points square.
fn loader_shape(tk: &Tk, kind: Kind, t: f64, size: f32) -> Shape {
    let pitch = size / GRID as f32;
    // Small loaders (a 12 pt header icon) keep their dots legible.
    let k = (size / 20.0).max(0.75);
    let (base, orange) = (base(tk), crate::art::orange());
    let mut s = Shape::new();
    for (i, seed) in seeds().into_iter().enumerate() {
        let v = value(kind, i, t, seed);
        let (x, y) = (
            pitch * ((i % GRID) as f32 + 0.5),
            pitch * ((i / GRID) as f32 + 0.5),
        );
        let col = base.mix(orange, (v * 1.15).min(1.0));
        let r = (0.55 + v * 0.8) * k;
        if v > 0.45 {
            s = disc(s, x, y, 2.8 * r, col.alpha(0.10 * v));
        }
        s = disc(s, x, y, r, col.alpha((0.08 + 0.9 * v).min(1.0)));
    }
    s
}

/// The dot loader, `size` points square, showing `kind`. Decorative: the label beside it says
/// what is happening.
pub fn loader(app: &App, tk: &Tk, kind: Kind, size: f32) -> El {
    let t = if super::reduced(app) {
        rest(kind)
    } else {
        app.clock
    };
    canvas(loader_shape(tk, kind, t, size))
        .size(size, size)
        .a11y_hidden()
}

/// A figure's columns: (in, out) heights as shares of the room above and below the zero line,
/// seeded by the call so each figure rises in its own shape.
fn columns(call_id: &str) -> [(f32, f32); 6] {
    let seed = call_id.bytes().fold(0x811c_9dc5u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    let mut next = crate::art::rng(seed);
    let mut c = [(0.0, 0.0); 6];
    for (m, col) in c.iter_mut().enumerate() {
        // A gentle rise across the period, as the mockup's months grow.
        let trend = m as f64 / 5.0;
        *col = (
            (0.35 + 0.35 * trend + 0.3 * next()) as f32,
            (0.25 + 0.45 * next()) as f32,
        );
    }
    c
}

/// Sources whose figure has money in and out around a zero line.
fn two_sided(source: Option<&str>) -> bool {
    matches!(
        source,
        Some("cash_flow" | "transactions" | "transaction_flow")
    )
}

/// The figure placeholder's frame: six columns of dots rising from a zero line, `drawn` seconds
/// after the figure started, twinkling while they wait.
fn figure_shape(
    tk: &Tk,
    call_id: &str,
    source: Option<&str>,
    drawn: f64,
    still: bool,
    w: f32,
    h: f32,
) -> Shape {
    let (up, down) = if two_sided(source) {
        (tk.flow_in, Some(tk.flow_out))
    } else {
        (tk.chart_btc, None)
    };
    let zero = if down.is_some() { h * 0.58 } else { h - 6.0 };
    let gap = 5.0;
    let grow = if still {
        1.0
    } else {
        (drawn / 2.2).min(1.0) as f32
    };
    let mut s = Shape::new().fill(
        vec![[0.0, zero], [w, zero], [w, zero + 1.0], [0.0, zero + 1.0]],
        tk.fg.alpha(0.12),
    );
    let col_w = w / 6.0;
    let dot = |s: Shape, x: f32, y: f32, color: Color| {
        let tw = if still {
            0.8
        } else {
            0.55 + 0.45 * (drawn as f32 * 6.0 + x * 0.1 + y * 0.14).sin()
        };
        let (x0, y0) = (x - 1.4, y - 1.4);
        s.fill(
            vec![
                [x0, y0],
                [x0 + 2.8, y0],
                [x0 + 2.8, y0 + 2.8],
                [x0, y0 + 2.8],
            ],
            color.alpha(tw),
        )
    };
    for (m, (inv, outv)) in columns(call_id).into_iter().enumerate() {
        let cx = col_w * m as f32 + col_w / 2.0;
        let local = (grow * 1.6 - m as f32 * 0.12).clamp(0.0, 1.0);
        let ih = inv * (zero - 8.0) * local;
        let mut y = zero - gap;
        while y > zero - ih {
            for k in -2..=2 {
                s = dot(s, cx + k as f32 * gap, y, up);
            }
            y -= gap;
        }
        if let Some(down) = down {
            let oh = outv * (h - zero - 8.0) * local;
            let mut y = zero + gap;
            while y < zero + oh {
                for k in -2..=2 {
                    s = dot(s, cx + k as f32 * gap, y, down);
                }
                y += gap;
            }
        }
    }
    s
}

/// Where a figure is still being drawn: dots rising into bars, `h` points tall across the tile.
/// Decorative: the tile's caption says what is being drawn.
pub fn figure(app: &App, tk: &Tk, call_id: &str, source: Option<&str>, h: f32) -> El {
    let key = format!("asst-visual-dots-{call_id}");
    let w = rune::memo::layout_size(&key)
        .map_or(480.0, |s| s[0])
        .max(1.0);
    let still = super::reduced(app);
    let start = app.assistant.motion.figure_start(call_id, app.clock);
    let shape = figure_shape(tk, call_id, source, app.clock - start, still, w, h);
    el().key(key).w_full().h(h).shape(shape).a11y_hidden()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dots_stay_in_range_and_the_trail_only_brightens() {
        let seeds = seeds();
        for kind in [Kind::Thinking, Kind::Reading, Kind::Drawing] {
            for step in 0..300 {
                let t = step as f64 * 0.037;
                for (i, seed) in seeds.iter().enumerate() {
                    let v = value(kind, i, t, *seed);
                    assert!((0.0..=1.0).contains(&v), "{kind:?} dot {i} at {t}: {v}");
                    assert!(v as f64 + 1e-6 >= raw(kind, i, t, *seed).min(1.0));
                }
            }
        }
    }

    /// The reading cursor sweeps the grid in order: the brightest dot moves forward.
    #[test]
    fn the_reading_cursor_runs_row_by_row() {
        let seeds = seeds();
        let brightest = |t: f64| {
            (0..GRID * GRID)
                .max_by(|&a, &b| {
                    raw(Kind::Reading, a, t, seeds[a]).total_cmp(&raw(
                        Kind::Reading,
                        b,
                        t,
                        seeds[b],
                    ))
                })
                .unwrap_or(0)
        };
        let path: Vec<usize> = (0..10).map(|k| brightest(k as f64 * 0.1)).collect();
        assert!(path.windows(2).all(|w| w[1] >= w[0]), "{path:?}");
    }

    /// A still frame shows something lit for every kind, so Reduce Motion still reads.
    #[test]
    fn still_frames_read() {
        let seeds = seeds();
        for kind in [Kind::Thinking, Kind::Reading, Kind::Drawing] {
            let lit = (0..GRID * GRID)
                .filter(|&i| value(kind, i, rest(kind), seeds[i]) > 0.5)
                .count();
            assert!((1..GRID * GRID).contains(&lit), "{kind:?}: {lit} lit");
        }
    }
}
