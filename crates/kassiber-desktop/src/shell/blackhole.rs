//! The running proof's artwork: a black hole printed in the dawn light's inks (`art::field`).
//! Figures fall in, nothing readable comes out, and once the proof exists the light breaks out
//! and leaves the K. Every digit is hashed from a counter. Nothing here reads a book, the
//! report or the prover, so the picture says nothing about any of them.
//!
//! How far light bends depends only on how close it passes, so one table (inverse radius by
//! impact parameter and angle travelled) serves every camera angle, and the camera can move.

use std::f32::consts::{PI, TAU};

use rune::Pixels;

use super::wordmark::grid;
use crate::art::field::{Ink, threshold};

pub const COLS: usize = 160;
pub const ROWS: usize = 100;
/// Texels per cell side, as the dawn field uses, so bilinear sampling keeps cells crisp.
const TEXELS: usize = 2;
/// How long the ending plays, in seconds: the light, then the K at rest.
pub const FINALE: f32 = 2.6;
/// From here on the ending no longer changes.
pub const SETTLED: f32 = 1.7;
/// The moment Reduce Motion holds.
pub const STILL: f32 = 1.75;

/// The ending's light has replaced the hole.
const GONE: f32 = 0.8;

/// Camera distance; lengths are in Schwarzschild radii.
const D: f32 = 26.0;
const IMPACTS: usize = 640;
const ANGLES: usize = 360;
const MAX_IMPACT: f32 = 15.0;
/// The disc's inner and outer edge as inverse radii.
const NEAR: f32 = 0.4;
const FAR: f32 = 0.093;
/// Streaks: each ring of the disc has its own pattern and turns at its own speed.
const RINGS: usize = 97;
const RING: usize = 256;
/// The disc from above, where the finite field's lines are laid.
const PLANE: usize = 300;
const LINES: usize = 900;
/// Seconds a figure takes to fall, and how many pairs fall at once.
const FALL: f32 = 9.0;
const PAIRS: usize = 12;
/// A value from here up is a figure or the K: solid, never dithered.
const SOLID: f32 = 2.0;

/// 3 × 5 digits, row by row.
const DIGITS: [&[u8; 15]; 10] = [
    b"####.##.##.####",
    b".#.##..#..#.###",
    b"###..#####..###",
    b"###..####..####",
    b"#.##.####..#..#",
    b"####..###..####",
    b"####..####.####",
    b"###..#..#.#..#.",
    b"####.#####.####",
    b"####.####..####",
];

fn hash(a: f32, b: f32) -> f32 {
    let x = (a * 127.1 + b * 311.7).sin() * 43758.547;
    x - x.floor()
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let x = ((x - a) / (b - a)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Where the camera stands at `t`. It keeps swinging, so the disc's far side rises and sinks
/// over the shadow.
struct Camera {
    sin_tilt: f32,
    cos_tilt: f32,
    sin_roll: f32,
    cos_roll: f32,
    span: f32,
    pan: f32,
}

impl Camera {
    fn at(t: f32, finale: Option<f32>) -> Camera {
        let tilt = 0.215 + 0.135 * (t * 0.42 - 0.6).sin() + 0.03 * (t * 1.1).sin();
        let roll = -0.13 + 0.17 * (t * 0.29 + 0.5).sin();
        let closing = finale.map_or(1.0, |f| 1.0 - 0.35 * smooth(0.0, 0.8, f));
        Camera {
            sin_tilt: tilt.sin(),
            cos_tilt: tilt.cos(),
            sin_roll: roll.sin(),
            cos_roll: roll.cos(),
            span: 0.235 * (1.0 + 0.12 * (t * 0.34 + 2.2).sin()) * closing,
            pan: 0.05 * (t * 0.37).sin(),
        }
    }

    /// A world point's cell, pushed outwards when it lies behind the hole.
    fn project(&self, [x, y, z]: [f32; 3]) -> (f32, f32) {
        let behind = z * self.cos_tilt - y * self.sin_tilt;
        let depth = D + behind;
        let (mut a, mut b) = (x / depth, (y * self.cos_tilt + z * self.sin_tilt) / depth);
        if behind > 0.0 {
            let p = a.hypot(b) + 1e-6;
            let q = (p + (p * p + 8.0 * behind / (D * depth)).sqrt()) / 2.0;
            (a, b) = (a * q / p, b * q / p);
        }
        let u = (a * self.cos_roll + b * self.sin_roll) / self.span + self.pan;
        let v = (b * self.cos_roll - a * self.sin_roll) / self.span;
        let h = ROWS as f32;
        ((u * h + COLS as f32) / 2.0, (h - v * h) / 2.0)
    }
}

/// What never changes: the light's paths and the disc's patterns.
struct Base {
    paths: Vec<f32>,
    glow: Vec<f32>,
    captured: Vec<bool>,
    rings: Vec<f32>,
    jitter: Vec<f32>,
}

impl Base {
    fn new() -> Base {
        let mut paths = vec![0.0; IMPACTS * ANGLES];
        let mut glow = vec![0.0; IMPACTS];
        let mut captured = vec![false; IMPACTS];
        for (i, path) in paths.as_chunks_mut::<ANGLES>().0.iter_mut().enumerate() {
            let b = (i as f32 + 0.5) / IMPACTS as f32 * MAX_IMPACT;
            // u'' = -u + 1.5 u², the light path around a Schwarzschild hole of radius one.
            const STEPS: usize = 6;
            let h = 3.0 * PI / (ANGLES * STEPS) as f32;
            let mut u = 1.0 / D;
            let mut slope = (1.0 / (b * b) - u * u + u * u * u).max(0.0).sqrt();
            let mut closest = u;
            let mut end = None;
            for cell in path {
                *cell = end.unwrap_or(u);
                for _ in 0..STEPS {
                    if end.is_some() {
                        break;
                    }
                    slope += (1.5 * u * u - u) * h;
                    u += slope * h;
                    closest = closest.max(u);
                    if u > 0.98 {
                        end = Some(1.0);
                    } else if u < 0.012 && slope < 0.0 {
                        end = Some(0.0);
                    }
                }
            }
            captured[i] = end == Some(1.0);
            if !captured[i] {
                glow[i] = 0.62 * (-(1.0 / closest - 1.5) * 2.6).exp();
            }
        }
        let mut rings = vec![0.0; RINGS * RING];
        for (r, ring) in rings.as_chunks_mut::<RING>().0.iter_mut().enumerate() {
            for wave in 1..9 {
                let n = wave as f32;
                let phase = hash(r as f32 * 0.37, n) * TAU;
                let height = (hash(r as f32, n + 20.0) - 0.3) / n.sqrt();
                for (i, cell) in ring.iter_mut().enumerate() {
                    *cell += height * (i as f32 / RING as f32 * TAU * n + phase).cos();
                }
            }
        }
        Base {
            paths,
            glow,
            captured,
            rings,
            jitter: (0..4096).map(|i| hash(i as f32, 7.0) * 0.9).collect(),
        }
    }

    /// The inverse radius of the path with (fractional) impact row `b` after `angle`.
    fn inverse_radius(&self, b: f32, angle: f32) -> f32 {
        let at = angle / (3.0 * PI) * ANGLES as f32;
        let (row, col) = (b as usize, at as usize);
        if col + 1 >= ANGLES {
            return 0.0;
        }
        let (fb, fa) = (b - row as f32, at - col as f32);
        let o = row * ANGLES + col;
        let p = &self.paths;
        (p[o] * (1.0 - fa) + p[o + 1] * fa) * (1.0 - fb)
            + (p[o + ANGLES] * (1.0 - fa) + p[o + ANGLES + 1] * fa) * fb
    }

    fn streak(&self, r: f32, angle: f32) -> f32 {
        let at = ((r - 2.4) * 11.0).clamp(0.0, (RINGS - 2) as f32);
        let ring = at as usize;
        let turn = ((angle / TAU).rem_euclid(1.0) * RING as f32) as usize % RING;
        let (a, b) = (
            self.rings[ring * RING + turn],
            self.rings[(ring + 1) * RING + turn],
        );
        a + (b - a) * (at - ring as f32)
    }
}

/// Multiplication in a finite field, seen from above: every x joined to k·x, the lines pushed
/// clear of the hole. `k` drifts between 2 and 7, where the pattern stays legible.
fn lay_lines(plane: &mut [f32], jitter: &[f32], t: f32) {
    const HOLE: f32 = 0.26;
    let k = 4.5 - 2.5 * (t * 0.044).cos();
    let scale = PLANE as f32 * 0.47;
    let mid = PLANE as f32 / 2.0;
    plane.fill(0.0);
    for i in 0..LINES {
        let x = i as f32 / LINES as f32;
        let (ay, ax) = (x * TAU).sin_cos();
        let (by, bx) = ((x * k).fract() * TAU).sin_cos();
        let steps = (((ax - bx).hypot(ay - by) * scale * 0.62) as usize).max(6);
        for j in 0..steps {
            let f = (j as f32 + jitter[(i * 61 + j) & 4095]) / steps as f32;
            let (x, y) = (ax + (bx - ax) * f, ay + (by - ay) * f);
            let push = (1.0 - HOLE * HOLE + HOLE * HOLE / (x * x + y * y + 1e-9)).sqrt() * scale;
            splat(plane, x * push + mid, y * push + mid);
        }
    }
}

fn splat(plane: &mut [f32], x: f32, y: f32) {
    let edge = (PLANE - 1) as f32;
    if !(0.0..edge).contains(&x) || !(0.0..edge).contains(&y) {
        return;
    }
    let (ix, iy) = (x as usize, y as usize);
    let (fx, fy) = (x - ix as f32, y - iy as f32);
    let o = iy * PLANE + ix;
    plane[o] += (1.0 - fx) * (1.0 - fy);
    plane[o + 1] += fx * (1.0 - fy);
    plane[o + PLANE] += (1.0 - fx) * fy;
    plane[o + PLANE + 1] += fx * fy;
}

fn sample(plane: &[f32], x: f32, y: f32) -> f32 {
    let edge = (PLANE - 1) as f32;
    if !(0.0..edge).contains(&x) || !(0.0..edge).contains(&y) {
        return 0.0;
    }
    let (ix, iy) = (x as usize, y as usize);
    let (fx, fy) = (x - ix as f32, y - iy as f32);
    let o = iy * PLANE + ix;
    (plane[o] * (1.0 - fx) + plane[o + 1] * fx) * (1.0 - fy)
        + (plane[o + PLANE] * (1.0 - fx) + plane[o + PLANE + 1] * fx) * fy
}

/// The picture and the buffers its frames reuse.
#[derive(Default)]
pub struct BlackHole {
    pub pixels: Pixels,
    base: Option<Box<Base>>,
    plane: Vec<f32>,
    light: Vec<f32>,
    shadow: Vec<bool>,
}

impl BlackHole {
    /// Draws the moment `t` (seconds since the proof began), `finale` seconds into the ending
    /// once the proof exists.
    pub fn draw(&mut self, t: f32, finale: Option<f32>, ink: Ink) {
        let base = self.base.get_or_insert_with(|| Box::new(Base::new()));
        self.plane.resize(PLANE * PLANE, 0.0);
        self.light.clear();
        self.light.resize(COLS * ROWS, 0.0);
        self.shadow.clear();
        self.shadow.resize(COLS * ROWS, false);
        let cam = Camera::at(t, finale);
        // Behind the ending's light the hole is gone, so nothing of it needs drawing.
        if finale.is_none_or(|f| f < GONE) {
            lay_lines(&mut self.plane, &base.jitter, t);
            disc(
                base,
                &self.plane,
                &cam,
                t,
                &mut self.light,
                &mut self.shadow,
            );
            stars(&cam, t, &mut self.light, &self.shadow);
        }
        match finale {
            None => figures(&cam, t, &mut self.light, &self.shadow),
            Some(f) => ending(f, &mut self.light, &mut self.shadow),
        }
        let rgba = print(&self.light, &self.shadow, ink);
        self.pixels
            .set((COLS * TEXELS) as u32, (ROWS * TEXELS) as u32, rgba);
    }
}

fn disc(base: &Base, plane: &[f32], cam: &Camera, t: f32, light: &mut [f32], shadow: &mut [bool]) {
    // The ring flashes as a pair of figures crosses it, and a wave runs out through the disc.
    let mut flash = 0.0;
    let mut waves = [(0.0, 0.0); PAIRS];
    for (i, wave) in waves.iter_mut().enumerate() {
        let since = (t / FALL + i as f32 / PAIRS as f32 - 0.955).rem_euclid(1.0) * FALL;
        flash += (-since * 4.5).exp();
        if since < 2.6 {
            *wave = (2.7 + since * 3.3, 0.55 * (-since * 1.25).exp());
        }
    }
    let spots = [(3.35_f32, 0.4, 1.15), (4.7, 2.9, 1.0), (6.6, 5.0, 0.8)]
        .map(|(r, at, bright)| (r, at + t * 7.2 / r.powf(1.5), bright));
    let (orbit, spin) = (-t * 0.16, t * 0.30);
    let (w, h) = (COLS as f32, ROWS as f32);
    for y in 0..ROWS {
        for x in 0..COLS {
            let k = y * COLS + x;
            let a = ((x as f32 + 0.5) * 2.0 - w) / h - cam.pan;
            let b = (h - (y as f32 + 0.5) * 2.0) / h;
            let sx = (a * cam.cos_roll - b * cam.sin_roll) * cam.span;
            let sy = (a * cam.sin_roll + b * cam.cos_roll) * cam.span;
            let q = sx.hypot(sy) + 1e-9;
            let impact = D * q / (1.0 + q * q).sqrt();
            let row = (impact / MAX_IMPACT * IMPACTS as f32).min(IMPACTS as f32 - 1.001);
            let (dx, dy) = (sx / q, sy / q);
            let mut v = base.glow[row as usize] * (1.0 + 0.55 * flash);
            let mut through = 0.92;
            let mut hit = false;
            // The ray's plane crosses the disc once, then again after every half turn.
            let first = cam.sin_tilt.atan2(-dy * cam.cos_tilt);
            for turn in 0..3 {
                let angle = first + turn as f32 * PI;
                let u = base.inverse_radius(row, angle);
                if !(FAR..NEAR).contains(&u) || u == FAR {
                    continue;
                }
                let r = 1.0 / u;
                let (s, c) = angle.sin_cos();
                let along = (s * dy * cam.sin_tilt - c * cam.cos_tilt).atan2(s * dx) + orbit;
                let streak = base.streak(r, along + t * 7.2 / (r * r.sqrt()));
                let mut e = smooth(2.55, 3.05, r)
                    * smooth(10.6, 6.5, r)
                    * (2.9 / r).powf(0.85)
                    * 0.66
                    * (0.58 + 0.5 * streak).max(0.05);
                let (gs, gc) = (along - spin).sin_cos();
                let g = r / 10.6 * PLANE as f32 * 0.47;
                let mid = PLANE as f32 / 2.0;
                let lines = sample(plane, mid + g * gc, mid + g * gs);
                if lines > 0.7 {
                    e += smooth(2.5, 2.9, r)
                        * (4.2 / r).sqrt()
                        * 1.2
                        * (1.0 - ((0.7 - lines) * 0.46).exp());
                }
                for (sr, at, bright) in spots {
                    let d = (r - sr) / 0.42;
                    if d * d < 6.0 {
                        let behind = (along + at).rem_euclid(TAU);
                        e += bright * (-d * d - behind * 1.25).exp();
                    }
                }
                for (wr, bright) in waves {
                    let d = (r - wr) / 0.34;
                    if d * d < 6.0 {
                        e += bright * (-d * d).exp();
                    }
                }
                // The side turning towards the camera is brighter.
                let shift = 1.0 + (0.5 * u * u * u).sqrt() * impact * dx * cam.cos_tilt * 0.62;
                v += e / (shift * shift) * through;
                through *= 0.35;
                hit = true;
            }
            shadow[k] = base.captured[row as usize] && !hit;
            light[k] = 1.12 * (1.0 - (-v).exp());
        }
    }
}

/// The cell under a projected point, unless it is off the picture or in the shadow.
fn cell(x: f32, y: f32, shadow: &[bool]) -> Option<usize> {
    let inside = (0.0..COLS as f32).contains(&x) && (0.0..ROWS as f32).contains(&y);
    let k = inside.then(|| y as usize * COLS + x as usize)?;
    (!shadow[k]).then_some(k)
}

fn stars(cam: &Camera, t: f32, light: &mut [f32], shadow: &[bool]) {
    for i in 0..150 {
        let i = i as f32;
        let (z, x) = (hash(i, 1.0) * TAU - t * 0.096).sin_cos();
        let (up, flat) = ((hash(i, 2.0) - 0.5) * 1.5).sin_cos();
        if z * flat < 0.2 {
            continue;
        }
        let (x, y) = cam.project([x * flat, up, z * flat].map(|v| v * 300.0));
        if let Some(k) = cell(x, y, shadow) {
            light[k] = light[k].max(0.3 + 0.5 * hash(i, 3.0));
        }
    }
}

fn figures(cam: &Camera, t: f32, light: &mut [f32], shadow: &[bool]) {
    for i in 0..PAIRS * 2 {
        let turn = t / FALL + (i / 2) as f32 / PAIRS as f32;
        let r = 12.8 * (1.0 - turn.fract()).powf(0.62) + 1.0;
        if r < 2.7 {
            continue;
        }
        let i = i as f32;
        let arm = if i % 2.0 == 1.0 { PI } else { 0.0 };
        let angle = arm + 0.55 + 3.4 * (14.1 / r).ln() + t * 0.10;
        let digit = DIGITS[(hash(i + 3.0, turn.floor()) * 10.0) as usize % 10];
        // Close to the hole a figure comes apart into the dots it was made of.
        let melt = smooth(5.4, 2.9, r);
        for (j, _) in digit.iter().enumerate().filter(|(_, c)| **c == b'#') {
            let n = j as f32;
            let at = angle + melt * hash(n, i) * 1.1;
            let r = r + melt * (hash(i, n) - 0.5) * 0.7;
            let (x, y) = cam.project([r * at.cos(), 0.0, -r * at.sin()]);
            let dx = ((j % 3) as f32 - 1.0) * (1.0 - melt);
            let dy = ((j / 3) as f32 - 2.0) * (1.0 - melt);
            if let Some(k) = cell(x.floor() + dx.round(), y.floor() + dy.round(), shadow) {
                light[k] = if melt > 0.9 { 1.0 } else { SOLID };
            }
        }
    }
}

/// The proof exists: the light breaks out from behind the hole, and the K is what stays.
fn ending(f: f32, light: &mut [f32], shadow: &mut [bool]) {
    let open = smooth(0.0, 0.75, f);
    let fade = 1.0 - smooth(0.85, SETTLED, f);
    let keep = 1.0 - smooth(0.45, GONE, f);
    let rest = 0.5 * smooth(0.8, SETTLED, f);
    let (w, h) = (COLS as f32, ROWS as f32);
    for y in 0..ROWS {
        for x in 0..COLS {
            let k = y * COLS + x;
            let a = ((x as f32 + 0.5) * 2.0 - w) / h;
            let b = (h - (y as f32 + 0.5) * 2.0) / h;
            let (p, turn) = (a.hypot(b), b.atan2(a));
            let core = 1.5 * (-(p / (0.12 + 1.9 * open)).powi(2) * 1.3).exp();
            let rays = (turn * 9.0 + (turn * 3.0).sin() * 1.7 + f * 0.8)
                .sin()
                .max(0.0);
            let burst = open * fade * (core + rays.powi(6) * 0.8 * (-p * 0.9).exp());
            let v = burst + rest * (-p * p * 3.2).exp();
            light[k] = (light[k] * keep + v).min(1.4);
            shadow[k] &= v <= 0.03 && keep >= 0.5;
        }
    }
    const CELL: usize = 3;
    let (left, top) = (
        (COLS - grid::K_COLUMNS * CELL) / 2,
        (ROWS - grid::K_ROWS * CELL) / 2,
    );
    let shown = (f - 0.75) / 0.5;
    for run in grid::k().solid {
        for x in run.x..run.x + run.w {
            if hash(x as f32, run.y as f32 + 5.0) >= shown {
                continue;
            }
            for row in 0..CELL {
                let at = (top + run.y as usize * CELL + row) * COLS + left + x as usize * CELL;
                light[at..at + CELL].fill(SOLID);
            }
        }
    }
}

/// Quantises the light to the inks, top row first. Figures and the shadow are solid.
fn print(light: &[f32], shadow: &[bool], ink: Ink) -> Vec<u8> {
    let inks = ink.rgba();
    let (figure, dark) = match ink {
        Ink::Night => ([0xfa, 0xfa, 0xfa, 255], [0, 0, 0, 255]),
        Ink::Print => ([0x18, 0x18, 0x1b, 255], [0x18, 0x18, 0x1b, 255]),
    };
    let width = COLS * TEXELS * 4;
    let mut rgba = vec![0; width * ROWS * TEXELS];
    for (y, rows) in rgba.chunks_exact_mut(width * TEXELS).enumerate() {
        for (x, texels) in rows[..width]
            .as_chunks_mut::<{ TEXELS * 4 }>()
            .0
            .iter_mut()
            .enumerate()
        {
            let k = y * COLS + x;
            let color = if light[k] >= SOLID {
                figure
            } else if shadow[k] && light[k] < 0.02 {
                dark
            } else {
                let l = light[k].clamp(0.0, 1.0) * 3.0;
                let step = usize::from(threshold(x, y) <= l.fract());
                inks[(l as usize + step).min(3)]
            };
            for texel in texels.as_chunks_mut::<4>().0 {
                *texel = color;
            }
        }
        rows.copy_within(..width, width);
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(t: f32, finale: Option<f32>) -> BlackHole {
        let mut hole = BlackHole::default();
        hole.draw(t, finale, Ink::Night);
        hole
    }

    /// Light passing closer than 3√3/2 radii never comes back, whatever the table's step.
    #[test]
    fn the_shadow_has_the_photon_rings_size() {
        let base = Base::new();
        let row = base.captured.iter().position(|c| !c).unwrap();
        let edge = row as f32 / IMPACTS as f32 * MAX_IMPACT;
        assert!((edge - 2.598).abs() < 0.05, "{edge}");
        assert!(base.captured[row..].iter().all(|c| !c));
    }

    /// A long proof stays in range, the picture keeps moving, and the ending leaves only the K.
    #[test]
    fn frames_stay_drawable_and_end_on_the_mark() {
        let first = frame(0.0, None);
        assert!(first.shadow.iter().any(|s| *s));
        assert_ne!(first.light, frame(0.5, None).light);
        for t in [59.0, 600.0, 7200.0] {
            let hole = frame(t, None);
            assert!(hole.light.iter().all(|v| v.is_finite()));
            assert!(hole.light.iter().any(|v| *v >= SOLID));
        }
        let end = frame(60.0, Some(FINALE));
        let cells: i32 = grid::k().solid.iter().map(|run| run.w).sum();
        let solid = end.light.iter().filter(|v| **v >= SOLID).count();
        assert_eq!(solid, cells as usize * 9);
        assert!(!end.shadow.iter().any(|s| *s));
    }

    /// `cargo test --release -- --ignored --nocapture blackhole`
    #[test]
    #[ignore = "measures"]
    fn frame_cost() {
        let mut hole = frame(0.0, None);
        let started = std::time::Instant::now();
        for i in 0..200 {
            hole.draw(i as f32 / 20.0, None, Ink::Night);
        }
        eprintln!("{:.2} ms a frame", started.elapsed().as_secs_f64() * 5.0);
    }
}
