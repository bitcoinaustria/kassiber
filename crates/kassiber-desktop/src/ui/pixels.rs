//! The dithered strip that joins two sides of a movement: the detail panel's route card and
//! receipts, and the steps on Matches. The colours name the networks at either end. The pixels
//! stand for neither coins nor a route.
use crate::icons as I;
use crate::logos::RailLogo;
use crate::theme::Tk;
use rune::{Color, El};

/// Frames of one light pulse along a strip, and the seconds between them.
pub const FRAMES: u8 = 24;
pub const STEP: f64 = 0.020;

fn hue(tk: &Tk, dark: &str, light: &str) -> Color {
    rune::color::hex(if tk.dark { dark } else { light }).expect("colour")
}

/// The colour a network has on a strip.
pub fn rail(tk: &Tk, rail: RailLogo) -> Color {
    match rail {
        RailLogo::Onchain => tk.chart_btc,
        RailLogo::Liquid => hue(tk, "#32ded6", "#008783"),
        RailLogo::Lightning => hue(tk, "#bf95ff", "#7944bf"),
        // The protocol and plugin marks are monochrome, so Ark gets a colour of its own.
        RailLogo::Ark | RailLogo::Arkade | RailLogo::Bark => hue(tk, "#ff8fb4", "#b52f63"),
    }
}

pub fn tether(tk: &Tk) -> Color {
    hue(tk, "#53c9a4", "#187c5e")
}

/// The pulse's frame `elapsed` seconds after it started, or None once it is over.
pub fn frame_at(elapsed: f64) -> Option<u8> {
    let frame = (elapsed.max(0.) / STEP) as u8;
    (frame < FRAMES).then_some(frame)
}

#[derive(Clone, Copy)]
pub struct Strip {
    /// From the sending side to the receiving side.
    pub colors: [Color; 2],
    pub pitch: f32,
    /// How many pixels long. The strip is always seven wide.
    pub columns: i32,
    /// Short and evenly lit. Otherwise the pixels fade out towards both ends.
    pub dense: bool,
    pub vertical: bool,
    /// The light travels back towards the sending side.
    pub reverse: bool,
    /// Pixels left out on each side of the centre, for a logo or a charge.
    pub clear: Option<i32>,
    /// A possible connection or an estimate: broken into dashes.
    pub dashed: bool,
    pub frame: Option<u8>,
}

impl Strip {
    /// An odd number of columns that fit in `length`.
    pub fn columns(length: f32, pitch: f32, min: i32, max: i32) -> i32 {
        let n = ((length / pitch) as i32).clamp(min, max);
        if n % 2 == 0 { n - 1 } else { n }
    }

    /// The strip's (width, height).
    pub fn size(&self) -> (f32, f32) {
        let (length, breadth) = (self.columns as f32 * self.pitch, 7. * self.pitch);
        if self.vertical {
            (breadth, length)
        } else {
            (length, breadth)
        }
    }

    fn skips(&self, x: i32) -> bool {
        self.clear
            .is_some_and(|half| (x - self.columns / 2).abs() <= half)
            || (self.dashed
                && if self.columns < 7 {
                    // Too short for dashes that still show both colours.
                    x % 2 == 1
                } else {
                    x % 5 >= 3
                })
    }

    /// The rest pattern is deterministic.
    pub fn view(self, tk: &Tk) -> El {
        let Strip {
            columns,
            pitch,
            dense,
            ..
        } = self;
        let progress = self
            .frame
            .map_or(0., |f| f32::from(f) / f32::from(FRAMES - 1));
        let energy = (std::f32::consts::PI * progress).sin().max(0.);
        let head = progress * 1.4 - 0.2;
        let mut shape = rune::Shape::new();
        for x in (0..columns).filter(|x| !self.skips(*x)) {
            let u = x as f32 / (columns - 1).max(1) as f32;
            let travel = if self.reverse { 1. - u } else { u };
            let spread = if dense { 0.17 } else { 0.14 };
            let light = (-((travel - head) / spread).powi(2)).exp() * energy;
            for y in 0i32..7 {
                let row = (y - 3).abs();
                let seed = if dense {
                    ((x * 13 + y * 7 + x * y * 3) % 17) as f32 / 17.
                } else {
                    ((x * 37 + y * 19 + x * y * 5 + x * x * 7) % 101) as f32 / 101.
                };
                let base = match row {
                    0 => 0.72,
                    1 if seed < 0.65 && !self.dashed => 0.34,
                    2 if !dense && !self.dashed && seed < 0.35 => 0.2,
                    _ => 0.,
                };
                let falloff = if dense { 0.17 } else { 0.27 };
                let flare = light * (1. - row as f32 * falloff) * (1. + seed);
                let fade = if dense {
                    1.
                } else {
                    (u.min(1. - u) * 4. + 0.1).min(1.)
                };
                let alpha = (base * fade + flare).min(1.);
                if alpha < 0.09 {
                    continue;
                }
                let color = self.colors[usize::from(u + (seed - 0.5) * 0.3 > 0.5)];
                let shine = if dense { 0.76 } else { 0.48 };
                let ink = color.mix(if tk.dark { Color::WHITE } else { tk.fg }, shine * light);
                let (a, b) = ((x as f32 + 0.5) * pitch, (y as f32 + 0.5) * pitch);
                let (a, b) = if self.vertical { (b, a) } else { (a, b) };
                let r = pitch * (0.34 + 0.1 * light);
                shape = shape.fill(
                    vec![
                        [a - r, b - r],
                        [a + r, b - r],
                        [a + r, b + r],
                        [a - r, b + r],
                    ],
                    ink.alpha(alpha),
                );
            }
        }
        let (w, h) = self.size();
        rune::canvas(shape).size(w, h)
    }
}

/// The link between two sides of a movement in a list or a dialog, with an arrowhead at the
/// receiving side. `possible` breaks it into dashes: a suggestion, or a link not made yet.
pub fn link(tk: &Tk, colors: [Color; 2], possible: bool, vertical: bool) -> El {
    linked(
        tk,
        Strip {
            colors,
            pitch: tk.r(0.1875),
            columns: 7,
            dense: true,
            vertical,
            reverse: false,
            clear: None,
            dashed: possible,
            frame: None,
        },
    )
}

/// `strip` with its arrowhead.
pub fn linked(tk: &Tk, strip: Strip) -> El {
    let (glyph, out) = if strip.vertical {
        (&I::CHEVRON_DOWN, rune::col())
    } else {
        (&I::CHEVRON_RIGHT, rune::row())
    };
    out.center()
        .a11y_hidden()
        .child(strip.view(tk))
        .child(crate::ui::ic(glyph, tk.r(0.625), tk.muted_fg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_strip_fits_its_length_and_the_pulse_ends() {
        assert_eq!(Strip::columns(100., 4., 5, 61), 25);
        assert_eq!(Strip::columns(104., 4., 5, 61), 25);
        assert_eq!(Strip::columns(4., 4., 5, 61), 5);
        assert_eq!(Strip::columns(900., 4., 5, 61), 61);
        assert_eq!(frame_at(0.), Some(0));
        assert_eq!(frame_at(f64::from(FRAMES) * STEP + 0.001), None);
    }

    #[test]
    fn a_possible_connection_is_broken_and_a_recorded_one_is_not() {
        let mut strip = Strip {
            colors: [Color::BLACK; 2],
            pitch: 3.,
            columns: 21,
            dense: true,
            vertical: false,
            reverse: false,
            clear: None,
            dashed: false,
            frame: None,
        };
        assert!((0..21).all(|x| !strip.skips(x)));
        strip.dashed = true;
        assert!((0..21).any(|x| strip.skips(x)));
        strip.columns = 5;
        assert!(strip.skips(1) && !strip.skips(0) && !strip.skips(4));
        strip.columns = 21;
        strip.dashed = false;
        strip.clear = Some(2);
        assert_eq!((0..21).filter(|x| strip.skips(*x)).count(), 5);
    }
}
