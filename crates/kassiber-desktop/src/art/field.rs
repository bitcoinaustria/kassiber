//! The dawn light as an ordered-dither field: the website's `DitherField` (`horizon()` and its
//! `sunrise` branch) shaded on the CPU, one value per 3 pt cell, quantised to four inks with a
//! 4×4 Bayer matrix and shown as one image (`El::pixels`).
//!
//! Rune has no hook for a custom fragment shader, so the cells are computed here. Everything
//! that does not move (the haze and city noise, the stars, the rays' angular noise) is computed
//! once per size and kept; a frame only evaluates the limb, the light and the dither, and the
//! image is replaced only when its parameters change.

use std::cell::RefCell;

use rune::{El, Pixels, el};

/// Points per dither cell (the website's `cell = 3`).
pub const CELL: f32 = 3.0;
/// Image texels per cell side. Rune samples images bilinearly; two texels a cell keep the
/// blend to the cell's outermost device pixel, so the dither stays crisp at any scale.
const TEXELS: usize = 2;
/// The website's `uTime` for the frozen noise: the haze and rays are a still frame of it.
const T: f32 = 40.0;
/// The rays' angular noise, sampled around the circle.
const RAY_STEPS: usize = 1024;

/// Which inks the light is printed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ink {
    /// Dark mode: light on the night side (#3b1302, #d9700b, #ffc77a over the page).
    Night,
    /// Light mode: a muted print, orange ink on paper, lightest where the light is faintest.
    Print,
}

impl Ink {
    /// The three inks above the background (which stays transparent), straight RGBA.
    pub(crate) fn rgba(self) -> [[u8; 4]; 4] {
        match self {
            Ink::Night => [
                [0, 0, 0, 0],
                [0x3b, 0x13, 0x02, 255],
                [0xd9, 0x70, 0x0b, 255],
                [0xff, 0xc7, 0x7a, 255],
            ],
            Ink::Print => [
                [0, 0, 0, 0],
                [0xf7, 0x93, 0x1a, 22],
                [0xf7, 0x93, 0x1a, 82],
                [0xe0, 0x7a, 0x0e, 150],
            ],
        }
    }
}

/// A keep-out area (points, from the field's top-left). An ellipse dims the light to 12 %
/// inside it so the dither is sparse behind text. A `column` clears it entirely: `x ± rx` wide,
/// from the top down to `y`, feathered over `ry` at its sides and foot (setup's step column).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hole {
    pub x: f32,
    pub y: f32,
    pub rx: f32,
    pub ry: f32,
    pub column: bool,
}

/// What the field shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    /// Where the limb's crest sits, as a share of the height from the bottom.
    pub lift: f32,
    /// The sun's position across, 0–1.
    pub sun_x: f32,
    /// The sunrise: 0 the night side, 1 the sun fully broken over the limb.
    pub bloom: f32,
    /// Progress of the brief reflection on entry, before the horizon settles.
    pub sweep: Option<f32>,
    /// Overall brightness (a refused passphrase dims it for a moment).
    pub gain: f32,
    /// A few faint stars in the upper part.
    pub stars: bool,
    pub hole: Option<Hole>,
    pub ink: Ink,
}

impl Light {
    /// The night side at `lift`, the sun centred.
    pub fn night(lift: f32, ink: Ink) -> Light {
        Light {
            lift,
            sun_x: 0.5,
            bloom: 0.0,
            sweep: None,
            gain: 1.0,
            stars: true,
            hole: None,
            ink,
        }
    }

    /// The parameters as integers, so a frame that changes nothing visible renders nothing.
    fn key(&self) -> [i32; 11] {
        let q = |v: f32| (v * 2000.0).round() as i32;
        let h = self.hole.unwrap_or(Hole {
            x: 0.0,
            y: 0.0,
            rx: 0.0,
            ry: 0.0,
            column: false,
        });
        [
            q(self.lift),
            q(self.sun_x),
            q(self.bloom),
            self.sweep.map_or(-1, q),
            q(self.gain),
            i32::from(self.stars) + 2 * (self.ink as i32),
            h.x.round() as i32,
            h.y.round() as i32,
            h.rx.round() as i32,
            h.ry.round() as i32,
            i32::from(h.column),
        ]
    }
}

// ---- The shader's functions, as the website writes them --------------------------------------

fn fract(x: f32) -> f32 {
    x - x.floor()
}

fn hash(x: f32, y: f32) -> f32 {
    let (mut px, mut py) = (fract(x * 123.34 + 0.137), fract(y * 456.21 + 0.137));
    let d = px * (px + 45.32) + py * (py + 45.32);
    px += d;
    py += d;
    fract(px * py)
}

fn noise(x: f32, y: f32) -> f32 {
    let (ix, iy) = (x.floor(), y.floor());
    let (fx, fy) = (x - ix, y - iy);
    let (ux, uy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let a = hash(ix, iy);
    let b = hash(ix + 1.0, iy);
    let c = hash(ix, iy + 1.0);
    let d = hash(ix + 1.0, iy + 1.0);
    let top = a + (b - a) * ux;
    let bottom = c + (d - c) * ux;
    top + (bottom - top) * uy
}

fn fbm(mut x: f32, mut y: f32) -> f32 {
    let (mut v, mut a) = (0.0, 0.5);
    for _ in 0..5 {
        v += a * noise(x, y);
        x = x * 2.03 + 1.7;
        y = y * 2.03 + 9.2;
        a *= 0.5;
    }
    v
}

fn bayer2(x: f32, y: f32) -> f32 {
    let (x, y) = (x.floor(), y.floor());
    fract(x * 0.5 + y * y * 0.75)
}

/// The 4×4 Bayer threshold at a cell centre.
fn bayer4(x: f32, y: f32) -> f32 {
    bayer2(0.5 * x, 0.5 * y) * 0.25 + bayer2(x, y)
}

/// The threshold of a cell counted from the top left, for art printed in the same inks. It
/// samples the middle of its bin, as `dither` does.
pub(crate) fn threshold(x: usize, y: usize) -> f32 {
    bayer4(x as f32 + 0.5, y as f32 + 0.5) + 0.5 / 16.0
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// ---- The field ----------------------------------------------------------------------------------

/// What a size keeps between frames: the still noise per cell (y up, as the shader counts).
struct Base {
    cols: usize,
    rows: usize,
    haze: Vec<f32>,
    city: Vec<f32>,
    star: Vec<f32>,
    rays: Vec<f32>,
}

impl Base {
    fn new(cols: usize, rows: usize) -> Base {
        let n = cols * rows;
        let (mut haze, mut city, mut star) = (vec![0.0; n], vec![0.0; n], vec![0.0; n]);
        let asp = cols as f32 / rows as f32;
        for j in 0..rows {
            let cy = j as f32 + 0.5;
            let uy = cy / rows as f32;
            for i in 0..cols {
                let cx = i as f32 + 0.5;
                let px = (cx / cols as f32 - 0.5) * asp;
                let k = j * cols + i;
                haze[k] = fbm(px * 3.2 + T * 0.03, uy * 3.2 - T * 0.02);
                city[k] = smoothstep(0.82, 0.97, fbm(px * 18.0, uy * 18.0));
                if hash(cx.floor(), cy.floor()) >= 0.997 {
                    star[k] = smoothstep(0.55, 0.95, uy) * 0.45;
                }
            }
        }
        let rays = (0..RAY_STEPS)
            .map(|s| {
                let ang =
                    -std::f32::consts::PI + std::f32::consts::TAU * s as f32 / RAY_STEPS as f32;
                (ang * 9.0 + fbm(ang * 3.0, T * 0.05) * 3.0)
                    .sin()
                    .max(0.0)
                    .powi(6)
            })
            .collect();
        Base {
            cols,
            rows,
            haze,
            city,
            star,
            rays,
        }
    }

    /// The light per cell, 0–1, top row first.
    fn shade(&self, l: &Light, out: &mut Vec<f32>) {
        let (cols, rows) = (self.cols, self.rows);
        out.clear();
        out.resize(cols * rows, 0.0);
        let asp = cols as f32 / rows as f32;
        let r = 1.9 * asp.max(1.0);
        let cy = l.lift - r;
        // A low wash crosses the sunlit edge once. Keep the reflection in
        // the same inks, dither and text masks as the rest of the planet.
        let reflection = l.sweep.map(|t| {
            let centre = t + (t - 0.5) * 0.9 / asp;
            (0..cols)
                .map(|x| {
                    let dx = ((x as f32 + 0.5) / cols as f32 - centre) * asp;
                    0.32 * (-dx * dx * 18.0).exp() + 0.21 * (-dx * dx * 155.0).exp()
                })
                .collect::<Vec<_>>()
        });
        for j in 0..rows {
            let uy = (j as f32 + 0.5) / rows as f32;
            let row = (rows - 1 - j) * cols;
            for i in 0..cols {
                let ux = (i as f32 + 0.5) / cols as f32;
                let px = (ux - 0.5) * asp;
                let k = j * cols + i;
                let d = (px * px + (uy - cy) * (uy - cy)).sqrt() - r;
                let dx = (ux - l.sun_x) * asp;
                let sun = (-dx * dx * 1.6).exp();
                let mut v = if d > 0.0 {
                    let spread = (-dx * dx * 0.22).exp();
                    let rim = (-d * 38.0).exp() * (0.55 + 0.75 * sun);
                    let haze = (-d * 8.0).exp()
                        * (0.035 + 0.55 * sun)
                        * spread
                        * (0.65 + 0.7 * self.haze[k]);
                    rim + haze
                } else {
                    let below = -d;
                    (-below * 22.0).exp() * 0.45 * (0.35 + sun)
                        + self.city[k] * 0.12 * (-below * 3.0).exp()
                };
                if let Some(band) = &reflection {
                    v += band[i] * (-d.abs() * 27.0).exp() * (0.55 + self.haze[k]);
                }
                if l.stars {
                    v += self.star[k] * (1.0 - l.bloom);
                }
                if l.bloom > 0.0 {
                    let (sx, sy) = (dx, uy - l.lift);
                    let len2 = sx * sx + sy * sy;
                    let mut bloom = (-len2 * 16.0).exp() * 0.7;
                    if sy + 0.02 >= 0.0 {
                        let ang = sy.atan2(sx);
                        let s = ((ang + std::f32::consts::PI) / std::f32::consts::TAU
                            * RAY_STEPS as f32) as usize;
                        bloom +=
                            self.rays[s.min(RAY_STEPS - 1)] * (-len2.sqrt() * 2.6).exp() * 0.35;
                    }
                    v += bloom * l.bloom;
                }
                out[row + i] = v * l.gain;
            }
        }
        if let Some(h) = l.hole.filter(|h| h.column) {
            let feather = h.ry.max(1.0);
            for r in 0..rows {
                let y = (r as f32 + 0.5) * CELL;
                let qy = (y - h.y).max(0.0) / feather;
                if qy >= 1.0 {
                    continue;
                }
                for i in 0..cols {
                    let x = (i as f32 + 0.5) * CELL;
                    let qx = ((x - h.x).abs() - h.rx).max(0.0) / feather;
                    let len = (qx * qx + qy * qy).sqrt();
                    if len < 1.0 {
                        out[r * cols + i] *= smoothstep(0.0, 1.0, len);
                    }
                }
            }
        } else if let Some(h) = l.hole {
            let (rx, ry) = (h.rx.max(1.0), h.ry.max(1.0));
            for r in 0..rows {
                let y = (r as f32 + 0.5) * CELL;
                let qy = (y - h.y) / ry;
                if qy.abs() >= 1.25 {
                    continue;
                }
                for i in 0..cols {
                    let x = (i as f32 + 0.5) * CELL;
                    let qx = (x - h.x) / rx;
                    let len = (qx * qx + qy * qy).sqrt();
                    if len < 1.25 {
                        out[r * cols + i] *= 0.12 + 0.88 * smoothstep(0.75, 1.25, len);
                    }
                }
            }
        }
    }
}

/// Quantises `v` (top row first) to the inks and writes the image, `TEXELS` texels a cell.
fn dither(v: &[f32], cols: usize, rows: usize, ink: Ink, rgba: &mut Vec<u8>) {
    let inks = ink.rgba();
    let w = cols * TEXELS;
    rgba.clear();
    rgba.resize(w * rows * TEXELS * 4, 0);
    for r in 0..rows {
        let gy = (rows - 1 - r) as f32 + 0.5;
        let line = r * TEXELS * w * 4;
        for i in 0..cols {
            let l = v[r * cols + i].clamp(0.0, 1.0) * 3.0;
            let base = l.floor();
            // Sample the middle of each threshold bin. A zero first
            // threshold would turn even the darkest sky into a dot grid.
            let q = base
                + if bayer4(i as f32 + 0.5, gy) + 0.5 / 16.0 <= l - base {
                    1.0
                } else {
                    0.0
                };
            let c = inks[(q as usize).min(3)];
            if c[3] == 0 {
                continue;
            }
            for t in 0..TEXELS {
                let at = line + (i * TEXELS + t) * 4;
                rgba[at..at + 4].copy_from_slice(&c);
            }
        }
        // Every texel row of a cell is the same.
        let (first, rest) = rgba[line..line + TEXELS * w * 4].split_at_mut(w * 4);
        for t in 0..TEXELS - 1 {
            rest[t * w * 4..(t + 1) * w * 4].copy_from_slice(first);
        }
    }
}

/// The field's image and what it was last drawn from.
#[derive(Default)]
pub struct Field {
    pixels: Pixels,
    cache: RefCell<Cache>,
}

#[derive(Default)]
struct Cache {
    base: Option<Base>,
    key: Option<(usize, usize, [i32; 11])>,
    values: Vec<f32>,
    /// Frames rendered, and the time they took (for the frame-cost note).
    renders: u64,
    render_time: std::time::Duration,
}

impl Field {
    /// The field over `w × h` points showing `light`, rendering only when it changed.
    pub fn el(&self, w: f32, h: f32, light: &Light) -> El {
        self.render(w, h, light);
        el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .key("dawn-field")
            .pixels(&self.pixels)
            .a11y_hidden()
    }

    /// Renders `light` at `w × h` points into the image unless it shows that already.
    pub fn render(&self, w: f32, h: f32, light: &Light) {
        let cols = ((w / CELL).round() as usize).max(8);
        let rows = ((h / CELL).round() as usize).max(8);
        let key = (cols, rows, light.key());
        let mut c = self.cache.borrow_mut();
        if c.key == Some(key) {
            return;
        }
        let started = std::time::Instant::now();
        if c.base
            .as_ref()
            .is_none_or(|b| b.cols != cols || b.rows != rows)
        {
            c.base = Some(Base::new(cols, rows));
        }
        let Cache { base, values, .. } = &mut *c;
        let base = base.as_ref().expect("base");
        base.shade(light, values);
        let mut rgba = Vec::new();
        dither(values, cols, rows, light.ink, &mut rgba);
        self.pixels
            .set((cols * TEXELS) as u32, (rows * TEXELS) as u32, rgba);
        c.key = Some(key);
        c.renders += 1;
        c.render_time += started.elapsed();
    }

    /// Frames rendered so far and their total time.
    #[cfg(test)]
    pub fn stats(&self) -> (u64, std::time::Duration) {
        let c = self.cache.borrow();
        (c.renders, c.render_time)
    }
}
