//! The start page's chain as a still diorama on a dotted ground, the newest block half filled
//! in its outline. The only motion is a glint that sweeps the orange fee cubes every few seconds.

use rune::El;

use super::{Faces, Iso, Next, Px, iso_box, iso_wire, orange_faces, rng};
use crate::theme::Tk;

const B: f32 = 10.0;
const SLOT: f32 = 15.0;
const SLOTS: i32 = 6;
const PERIOD: f64 = 3.6;
const SWEEP: f64 = 0.7;

/// When the picture next changes after `clock`: every frame while the glint sweeps, otherwise
/// at the next glint.
pub fn next(clock: f64) -> Next {
    let phase = clock.rem_euclid(PERIOD);
    if phase < SWEEP {
        Next::At(clock + 1.0 / 60.0)
    } else {
        Next::At(clock - phase + PERIOD + 1e-4)
    }
}

/// The glint's position across the scene, 0–1, while it sweeps.
fn glint(clock: f64) -> Option<f32> {
    let phase = clock.rem_euclid(PERIOD);
    (phase < SWEEP).then(|| (phase / SWEEP) as f32)
}

pub fn view(tk: &Tk, clock: f64, w: f32, h: f32) -> El {
    let fg = tk.fg;
    let bg = tk.background;
    let cell = (w / 205.0).min(h / 125.0).floor().max(1.0);
    let mut px = Px::new(cell, 0.0, 0.0);
    let span_w = 2.0 * B + 2.0 * (B + (SLOTS - 1) as f32 * SLOT);
    let gx = (w / cell - span_w) / 2.0;
    let gy = (h / cell - 118.0) / 2.0;
    let iso = Iso {
        ox: gx + 2.0 * B,
        oy: gy + 96.0,
    };
    // The ground: a sparse dot grid under the chain.
    let dot = fg.alpha(0.14);
    let mut z = -(SLOTS as f32) * SLOT - 10.0;
    while z <= B + 12.0 {
        let mut x = -12.0;
        while x <= B + 14.0 {
            let (sx, sy) = iso.p(x, 0.0, z);
            px.rect(sx.floor() as i32, sy.floor() as i32, 1, 1, dot);
            x += 5.0;
        }
        z += 5.0;
    }
    let band = glint(clock).map(|t| gx - 4.0 + t * (span_w + 8.0));
    let shine = Faces {
        top: rune::color::hex("#ffe2b8").expect("hex"),
        left: rune::color::hex("#fbab4a").expect("hex"),
        right: rune::color::hex("#f7931a").expect("hex"),
    };
    // Oldest (front, left) to newest (back, right) is drawn back to front.
    for k in (0..SLOTS).rev() {
        let z0 = -(k as f32) * SLOT;
        let newest = k == SLOTS - 1;
        let mut next = rng(0xca1d + k as u32);
        let count = if newest { 5 } else { 8 };
        for i in 0..count {
            let layer = (i / 4) as f32;
            let c = i % 4;
            let (lx, ly, lz) = (
                0.5 + (c % 2) as f32 * 5.0,
                0.5 + layer * 4.5,
                0.5 + (c / 2) as f32 * 5.0,
            );
            let fee = next() < 0.22;
            let faces = if fee {
                let (cx, _) = iso.p(lx + 2.0, ly, z0 + lz + 2.0);
                match band {
                    Some(b) if (cx - b).abs() < 7.0 => shine,
                    _ => orange_faces(),
                }
            } else {
                Faces::shaded(fg)
            };
            iso_box(
                &mut px,
                iso,
                (lx, ly, z0 + lz),
                (4.0, 3.8, 4.0),
                faces,
                Some(bg),
            );
        }
        if newest {
            iso_wire(&mut px, iso, (0.0, 0.0, z0), (B, B, B), fg.alpha(0.45));
        }
    }
    px.el(w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Between glints the scene sleeps until the next one; during one it asks for frames.
    #[test]
    fn the_chain_sleeps_between_glints() {
        match next(1.0) {
            Next::At(t) => assert!((t - PERIOD).abs() < 1e-3),
            _ => panic!(),
        }
        match next(PERIOD + 0.1) {
            Next::At(t) => assert!(t - (PERIOD + 0.1) < 0.02),
            _ => panic!(),
        }
        assert!(glint(1.0).is_none() && glint(PERIOD + 0.35).is_some());
    }
}
