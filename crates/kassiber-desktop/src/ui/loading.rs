//! The app's loading glyph: the assistant's reading loader (`assistant::motion`) at icon size,
//! a 5×5 grid of dots with a Bitcoin-orange cursor running row by row and a fading trail, like
//! eyes down a ledger.
//!
//! The assistant draws its loader from the app clock; this one hands each dot to the renderer as
//! a wall-clock opacity loop (the way rune-kit's radar spinner does), so any view can draw it
//! without the app, every loader on screen runs in phase, the renderer wakes for it at `FPS`
//! only while one is on screen, and under Reduce Motion it holds a still pose.

use std::sync::OnceLock;

use rune::{Color, Cycle, El, el};

const GRID: usize = 5;
/// One pass over the grid, as the assistant's cursor (0.7 passes a second).
const LOOP: f32 = 1.0 / 0.7;
/// The assistant's loader cadence.
const FPS: f32 = 30.0;
/// One dot's slot, as a fraction of the loop.
const SLOT: f32 = 1.0 / (GRID * GRID) as f32;
/// Where the still pose (Reduce Motion) stops the cursor: mid-ledger, as the assistant's does.
const STILL_AT: f32 = 0.57;

/// A dot's lit level through the loop, 0 being the moment the cursor sits on it: lit, then the
/// trail fading over about four slots (the assistant's 2.4/s decay over its 8-sample trail),
/// dark, and rising again as the cursor comes back round 1.6 slots ahead.
fn stops() -> &'static [(f32, f32)] {
    static STOPS: OnceLock<Vec<(f32, f32)>> = OnceLock::new();
    STOPS.get_or_init(|| {
        let trail = 7.0 / 30.0 / LOOP;
        vec![
            (0.0, 1.0),
            (trail, 1.0 - 2.4 * 7.0 / 30.0),
            (trail + 0.2 * SLOT, 0.0),
            (1.0 - 1.6 * SLOT, 0.0),
            (1.0, 1.0),
        ]
    })
}

fn cycle(i: usize) -> Cycle {
    let phase = i as f32 * SLOT;
    let probe = Cycle {
        period: 1.0,
        phase: 0.0,
        stops: stops(),
        still: 0.0,
        fps: FPS,
    };
    Cycle {
        period: LOOP,
        phase,
        stops: stops(),
        still: probe.sample(f64::from((STILL_AT - phase).rem_euclid(1.0))),
        fps: FPS,
    }
}

/// The loading glyph, `size` points square: dots in `ink` at rest, lit orange where the cursor
/// passes. Decorative: whatever it sits in says what is loading.
pub fn loading(size: f32, ink: Color) -> El {
    let pitch = size / GRID as f32;
    let side = pitch * 0.62;
    let inset = (pitch - side) / 2.0;
    let rest = ink.alpha(ink.a * 0.35);
    let lit = crate::art::orange();
    let mut e = el().size(size, size).pixel_snap(false).a11y_hidden();
    for i in 0..GRID * GRID {
        let (x, y) = (
            (i % GRID) as f32 * pitch + inset,
            (i / GRID) as f32 * pitch + inset,
        );
        let dot = |key: String, color: Color| {
            el().key(key)
                .absolute(x, y)
                .size(side, side)
                .radius(side / 2.0)
                .fill(color)
        };
        e = e
            .child(dot(format!("r{i}"), rest))
            .child(dot(format!("l{i}"), lit).cycle(cycle(i)));
    }
    e
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cursor_runs_dot_by_dot() {
        // Each dot is brightest one slot after the one before it.
        let at = |i: usize, t: f64| cycle(i).sample(t);
        let slot = f64::from(LOOP * SLOT);
        for i in 0..GRID * GRID - 1 {
            let t = i as f64 * slot;
            assert!((at(i, t) - 1.0).abs() < 1e-3, "dot {i} lit at its slot");
            assert!(at(i + 1, t) < at(i, t), "the next dot is still coming");
        }
        // Long after the cursor passed, a dot is dark.
        assert!(at(0, 0.5 * f64::from(LOOP)) < 1e-3);
    }

    #[test]
    fn the_still_pose_shows_the_cursor_mid_ledger() {
        let still: Vec<f32> = (0..GRID * GRID).map(|i| cycle(i).still).collect();
        let head = (STILL_AT / SLOT).floor() as usize;
        let brightest = (0..still.len())
            .max_by(|&a, &b| still[a].total_cmp(&still[b]))
            .unwrap();
        assert_eq!(brightest, head);
        assert!(still[head - 2] > 0.0, "with its trail behind it");
        assert_eq!(still[0], 0.0, "and the first rows dark");
    }
}
