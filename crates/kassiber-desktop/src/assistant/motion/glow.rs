//! The composer's glow while the assistant works: an orange light orbiting the composer's rim
//! (fast while working, easing down after), a soft halo following it behind the glass, and a
//! faint dot field around the composer lit near the light, fading with distance. At rest it is
//! off; under Reduce Motion a working composer shows the light still.
//!
//! The light's angle and strength are closed forms of the time since the work last started or
//! stopped: the speed and the level ease exponentially toward their targets, so their integrals
//! are exact and no frame steps any state.

use std::f32::consts::PI;

use rune::{Color, El, Shape, canvas, col, el};

use crate::app::App;
use crate::theme::Tk;

/// Orbit speed while working, degrees a second.
const FAST: f64 = 140.0;
/// How quickly the speed and the light's level ease toward their targets (per second).
const SPEED_EASE: f64 = 3.0;
const LEVEL_EASE: f64 = 4.0;
/// Below this level the light is out.
const OUT: f64 = 0.01;
/// Where a still light sits (Reduce Motion): its main beam toward the upper left.
const STILL_SWEEP: f64 = 250.0;
/// The dot field's pitch and how far it reaches past the composer.
const PITCH: f32 = 16.0;
const MARGIN: f32 = 64.0;
/// The halo's radius.
const HALO: f32 = 56.0;

/// The light's state at the last change between working and resting.
#[derive(Clone, Copy, Debug)]
pub struct Glow {
    working: bool,
    /// Clock of that change, and the light's angle (degrees), speed (degrees a second) and
    /// level (0–1) then.
    at: f64,
    angle: f64,
    speed: f64,
    level: f64,
}

impl Default for Glow {
    fn default() -> Self {
        Glow {
            working: false,
            at: 0.0,
            angle: 34.0,
            speed: 0.0,
            level: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub angle: f64,
    pub speed: f64,
    pub level: f64,
}

impl Glow {
    /// The light at clock `now`.
    pub fn sample(&self, now: f64) -> Sample {
        let d = (now - self.at).max(0.0);
        let es = (-SPEED_EASE * d).exp();
        let el = (-LEVEL_EASE * d).exp();
        if self.working {
            Sample {
                angle: self.angle + FAST * d - (FAST - self.speed) * (1.0 - es) / SPEED_EASE,
                speed: FAST - (FAST - self.speed) * es,
                level: 1.0 - (1.0 - self.level) * el,
            }
        } else {
            Sample {
                angle: self.angle + self.speed * (1.0 - es) / SPEED_EASE,
                speed: self.speed * es,
                level: self.level * el,
            }
        }
    }

    /// Notes whether the assistant works at `now`; true when that changed.
    pub fn set(&mut self, working: bool, now: f64) -> bool {
        if working == self.working {
            return false;
        }
        let s = self.sample(now);
        *self = Glow {
            working,
            at: now,
            angle: s.angle.rem_euclid(360.0),
            speed: s.speed,
            level: s.level,
        };
        true
    }

    /// The light shows at `now` (working, or still easing out).
    pub fn lit(&self, now: f64) -> bool {
        self.working || self.sample(now).level > OUT
    }
}

/// Piecewise-linear ramp through `pts` (sorted by x), zero outside.
fn ramp(x: f32, pts: &[(f32, f32)]) -> f32 {
    for w in pts.windows(2) {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        if x >= x0 && x <= x1 {
            return y0 + (y1 - y0) * (x - x0) / (x1 - x0);
        }
    }
    0.0
}

/// The rim's brightness at conic angle `deg` (0 up, clockwise) for the light at `sweep`: a main
/// beam at `sweep + 45` and a dimmer one opposite it.
fn rim_light(deg: f32, sweep: f32) -> f32 {
    let rel = (deg - (sweep - 45.0)).rem_euclid(360.0);
    ramp(
        rel,
        &[
            (60.0, 0.0),
            (76.0, 0.35),
            (90.0, 1.0),
            (104.0, 0.35),
            (120.0, 0.0),
        ],
    ) + ramp(
        rel,
        &[
            (240.0, 0.0),
            (256.0, 0.25),
            (270.0, 0.6),
            (284.0, 0.25),
            (300.0, 0.0),
        ],
    )
}

/// The conic angle of `p` about `c`, degrees (0 up, clockwise).
fn conic(p: [f32; 2], c: [f32; 2]) -> f32 {
    (p[0] - c[0]).atan2(-(p[1] - c[1])).to_degrees()
}

/// Points along a rounded rectangle's outline, clockwise from the top edge, about `step` apart.
fn outline(w: f32, h: f32, r: f32, step: f32) -> Vec<[f32; 2]> {
    let r = r.min(w / 2.0).min(h / 2.0);
    let mut pts = vec![];
    let line = |pts: &mut Vec<[f32; 2]>, a: [f32; 2], b: [f32; 2]| {
        let n = ((b[0] - a[0]).hypot(b[1] - a[1]) / step).ceil().max(1.0) as usize;
        for k in 0..n {
            let t = k as f32 / n as f32;
            pts.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        }
    };
    let arc = |pts: &mut Vec<[f32; 2]>, c: [f32; 2], from: f32| {
        let n = ((PI / 2.0 * r) / step).ceil().max(1.0) as usize;
        for k in 0..n {
            let a = from + PI / 2.0 * k as f32 / n as f32;
            pts.push([c[0] + r * a.cos(), c[1] + r * a.sin()]);
        }
    };
    line(&mut pts, [r, 0.0], [w - r, 0.0]);
    arc(&mut pts, [w - r, r], -PI / 2.0);
    line(&mut pts, [w, r], [w, h - r]);
    arc(&mut pts, [w - r, h - r], 0.0);
    line(&mut pts, [w - r, h], [r, h]);
    arc(&mut pts, [r, h - r], PI / 2.0);
    line(&mut pts, [0.0, h - r], [0.0, r]);
    arc(&mut pts, [r, r], PI);
    pts
}

/// Where a beam at conic angle `deg` from the centre leaves a `w × h` box.
fn exit(w: f32, h: f32, deg: f32) -> [f32; 2] {
    let a = deg.to_radians();
    let (dx, dy) = (a.sin(), -a.cos());
    let t = (w / 2.0 / dx.abs().max(1e-4)).min(h / 2.0 / dy.abs().max(1e-4));
    [w / 2.0 + t * dx, h / 2.0 + t * dy]
}

/// The lit stretch of the rim, as short segments shaded along the beams.
fn rim(w: f32, h: f32, radius: f32, sweep: f32, level: f32) -> Shape {
    let orange = crate::art::orange();
    let peak = rune::color::hex("#ffbe6e").unwrap_or(orange);
    let c = [w / 2.0, h / 2.0];
    let pts = outline(w, h, radius, 3.0);
    let mut s = Shape::new();
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
        let v = rim_light(conic(mid, c), sweep).min(1.0);
        if v < 0.02 {
            continue;
        }
        let color = orange.mix(peak, v).alpha(v * level);
        s = s.line(a, b, 1.5, rune::LineCap::Butt, color);
    }
    s
}

/// The dot field around a `w × h` composer drawn at (`MARGIN`, `MARGIN`) in a canvas `MARGIN`
/// larger on every side: faint dots, lit near the beams and fading with distance.
fn field(tk: &Tk, w: f32, h: f32, sweep: f32, level: f32) -> Shape {
    let (fw, fh) = (w + 2.0 * MARGIN, h + 2.0 * MARGIN);
    let (l, t, r, b) = (MARGIN, MARGIN, MARGIN + w, MARGIN + h);
    let c = [fw / 2.0, fh / 2.0];
    // The beams widen as they turn toward the long edges, which are nearer.
    let beam = (sweep + 45.0).to_radians();
    let width = 16.0 * (1.0 + 2.4 * beam.cos().powi(2));
    // The angle between two directions, 0–180 degrees.
    let ang = |a: f32, b: f32| ((a - b + 180.0).rem_euclid(360.0) - 180.0).abs();
    let base = if tk.dark { Color::WHITE } else { tk.fg };
    let mut s = Shape::new();
    let mut y = PITCH / 2.0;
    while y < fh {
        let mut x = PITCH / 2.0;
        while x < fw {
            let inside = x > l - 4.0 && x < r + 4.0 && y > t - 4.0 && y < b + 4.0;
            if !inside {
                let dist = (l - x)
                    .max(0.0)
                    .max(x - r)
                    .hypot((t - y).max(0.0).max(y - b));
                let a = conic([x, y], c);
                let off = ang(a, sweep + 45.0).min(ang(a, sweep + 225.0));
                let lit =
                    ((-(off / width).powi(2)).exp() * (-dist / 150.0).exp() * level).powf(1.6);
                // The field's edge fades out so it never shows a border.
                let edge = (1.0 - dist / MARGIN).clamp(0.0, 1.0);
                let color = if lit > 0.04 {
                    let warm = Color::WHITE
                        .mix(crate::art::orange(), (0.35 + lit).min(1.0))
                        .alpha((0.06 + 0.7 * lit) * edge.max(0.3));
                    if tk.dark {
                        warm
                    } else {
                        crate::art::orange().alpha((0.1 + 0.7 * lit) * edge.max(0.3))
                    }
                } else {
                    base.alpha(0.05 * level * edge)
                };
                if color.a > 0.004 {
                    let d = 0.8 + lit;
                    s = s.fill(
                        vec![
                            [x - d, y - d],
                            [x + d, y - d],
                            [x + d, y + d],
                            [x - d, y + d],
                        ],
                        color,
                    );
                }
            }
            x += PITCH;
        }
        y += PITCH;
    }
    s
}

/// A soft orange glow behind the glass where a beam meets the rim.
fn halo(key: String, at: [f32; 2], opacity: f32) -> El {
    let orange = crate::art::orange();
    el().key(key)
        .absolute(at[0] - HALO, at[1] - HALO)
        .size(2.0 * HALO, 2.0 * HALO)
        .radial_gradient(
            [0.5, 0.5],
            HALO,
            [
                (0.0, orange.alpha(0.55)),
                (0.45, orange.alpha(0.2)),
                (1.0, orange.alpha(0.0)),
            ],
        )
        .opacity(opacity)
        .instant_changes()
        .paint_order(-1)
        .inert()
        .a11y_hidden()
}

/// The composer `surface` with its glow: the halo and the dot field behind it, the lit rim on
/// it. The wrapper is always there, so the composer keeps its place in the tree.
pub fn wrap(app: &App, tk: &Tk, host: &str, surface: El, radius: f32) -> El {
    let key = format!("asst-glow-{host}");
    let c = col().key(key.clone()).w_full().child(surface);
    let g = &app.assistant.motion.glow;
    let (sweep, level) = if super::reduced(app) {
        (STILL_SWEEP, if g.working { 1.0 } else { 0.0 })
    } else {
        let s = g.sample(app.clock);
        (s.angle, s.level)
    };
    if level <= OUT {
        return c;
    }
    let Some([w, h]) = rune::memo::layout_size(&key) else {
        return c;
    };
    let (sweep, level) = (sweep.rem_euclid(360.0) as f32, level as f32);
    let main = exit(w, h, sweep + 45.0);
    let second = exit(w, h, sweep + 225.0);
    c.child(
        canvas(field(tk, w, h, sweep, level))
            .key(format!("{key}-field"))
            .size(w + 2.0 * MARGIN, h + 2.0 * MARGIN)
            .absolute(-MARGIN, -MARGIN)
            .instant_changes()
            .paint_order(-2)
            .inert()
            .a11y_hidden(),
    )
    .child(halo(format!("{key}-halo"), main, 0.55 * level))
    .child(halo(format!("{key}-halo2"), second, 0.35 * level))
    .child(
        canvas(rim(w, h, radius, sweep, level))
            .key(format!("{key}-rim"))
            .size(w, h)
            .absolute(0.0, 0.0)
            .instant_changes()
            .paint_order(1)
            .inert()
            .a11y_hidden(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_light_speeds_up_then_eases_out() {
        let mut g = Glow::default();
        assert!(!g.lit(5.0), "at rest it is out");
        assert!(g.set(true, 1.0));
        assert!(!g.set(true, 1.5), "no change");
        let s = g.sample(3.0);
        assert!(s.level > 0.99 && (s.speed - FAST).abs() < 1.0, "{s:?}");
        // The angle is continuous across the change and keeps moving forward.
        let before = g.sample(4.0);
        g.set(false, 4.0);
        let after = g.sample(4.0);
        assert!((before.angle.rem_euclid(360.0) - after.angle).abs() < 1e-6);
        assert!(g.sample(4.2).angle > after.angle);
        assert!(g.lit(4.5), "still easing out");
        assert!(!g.lit(6.0), "out a second or so after");
        let a = g.sample(6.0).angle;
        assert!((g.sample(60.0).angle - a).abs() < 0.5, "and it stops");
    }

    #[test]
    fn the_rim_lights_only_near_the_beams() {
        // Main beam at sweep + 45, the dim one opposite.
        assert!((rim_light(90.0, 45.0) - 1.0).abs() < 1e-6);
        assert!((rim_light(270.0, 45.0) - 0.6).abs() < 1e-6);
        assert_eq!(rim_light(180.0, 45.0), 0.0);
        assert_eq!(rim_light(0.0, 45.0), 0.0);
    }

    #[test]
    fn the_outline_closes_round_the_box() {
        let pts = outline(400.0, 80.0, 16.0, 3.0);
        assert!(
            pts.iter()
                .all(|p| (-0.01..=400.01).contains(&p[0]) && (-0.01..=80.01).contains(&p[1]))
        );
        let len: f32 = (0..pts.len())
            .map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                (b[0] - a[0]).hypot(b[1] - a[1])
            })
            .sum();
        let expect = 2.0 * (400.0 + 80.0) - 8.0 * 16.0 + 2.0 * PI * 16.0;
        assert!((len - expect).abs() < 2.0, "{len} vs {expect}");
    }
}
