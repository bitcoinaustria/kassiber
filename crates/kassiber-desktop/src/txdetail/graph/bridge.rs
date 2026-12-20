//! One short pulse for a swap selection or a newly displayed local receipt.
use super::{App, Ctx, Entry, SWAP_FRAMES, receipt};
use rune::{Color, El, Tx};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Swap,
    Receipt,
}

pub(super) struct Pulse {
    start: f64,
    frame: u8,
    id: String,
    kind: Kind,
}

impl Pulse {
    pub(super) fn new(start: f64, id: &str, kind: Kind) -> Self {
        Self {
            start,
            frame: 0,
            id: id.into(),
            kind,
        }
    }
}

pub(super) fn frame(app: &App, id: &str, kind: Kind) -> Option<u8> {
    let p = app.graph.pulse.as_ref()?;
    (p.kind == kind && p.id == id && !app.shell.marks.reduced_motion()).then_some(p.frame)
}

// A cache hit and an asynchronous reply should animate identically. Only
// consider the front panel, once it has its own local result. Edits, tab
// changes within the record and graph refreshes must not replay the pulse.
fn present(app: &mut App) {
    let Some(open) = app.detail.open.as_ref() else {
        app.graph.presented = None;
        return;
    };
    let Some(id) = open.id() else { return };
    if app
        .graph
        .presented
        .as_ref()
        .is_some_and(|(serial, key)| *serial == open.serial && key == id)
    {
        return;
    }
    let Some(Entry::Ready(p)) = app.graph.entry(id, false) else {
        return;
    };
    if app.locked || !crate::assistant::detail_in_view(app) {
        return;
    }
    if !app.shell.marks.reduced_motion()
        && open
            .record
            .as_ref()
            .and_then(|r| receipt::for_row(r, p))
            .is_some()
    {
        app.graph.pulse = Some(Pulse::new(app.clock, id, Kind::Receipt));
    }
    app.graph.presented = Some((open.serial, id.into()));
}

pub(super) fn poll(app: &mut App, tx: &mut Tx) -> bool {
    const STEP: f64 = 0.020;
    present(app);
    if app.graph.pulse.as_ref().is_some_and(|p| {
        p.kind == Kind::Receipt
            && (app.locked
                || super::open_id(app) != Some(p.id.as_str())
                || !crate::assistant::detail_in_view(app))
    }) {
        app.graph.pulse = None;
        return true;
    }
    let Some(p) = &mut app.graph.pulse else {
        return false;
    };
    let frame = ((app.clock - p.start) / STEP) as u8;
    if frame >= SWAP_FRAMES || app.shell.marks.reduced_motion() {
        app.graph.pulse = None;
        return true;
    }
    let next = p.start + f64::from(frame + 1) * STEP;
    tx.wake_after(std::time::Duration::from_secs_f64(
        (next - app.clock).max(0.),
    ));
    std::mem::replace(&mut p.frame, frame) != frame
}

pub(super) enum Strip {
    Swap { stacked: bool, reverse: bool },
    Trade,
    Lightning,
}

pub(super) fn lightning(tk: &super::Tk) -> Color {
    rune::color::hex(if tk.dark { "#bf95ff" } else { "#7944bf" }).unwrap()
}

/// The rest pattern is deterministic. A receipt has more room for the
/// outer pixels to fade, with a clear centre for the Lightning rail logo.
pub(super) fn pixels(
    c: &Ctx,
    colors: [Color; 2],
    strip: Strip,
    width: f32,
    frame: Option<u8>,
) -> El {
    let tk = c.tk;
    let stacked = matches!(strip, Strip::Swap { stacked: true, .. });
    let reverse = matches!(strip, Strip::Swap { reverse: true, .. });
    let swap = matches!(strip, Strip::Swap { .. });
    let bolt = matches!(strip, Strip::Lightning);
    let progress = frame.map_or(0., |f| f32::from(f) / f32::from(SWAP_FRAMES - 1));
    let energy = (std::f32::consts::PI * progress).sin().max(0.);
    let head = progress * 1.4 - 0.2;
    let pitch = tk.r(if stacked { 0.1875 } else { 0.25 });
    let columns = if swap {
        17
    } else {
        ((width / pitch) as i32).clamp(17, 61) | 1
    };
    let (length, breadth) = (columns as f32 * pitch, 7. * pitch);
    let mut shape = rune::Shape::new();
    for x in 0..columns {
        let u = x as f32 / (columns - 1) as f32;
        let travel = if reverse { 1. - u } else { u };
        let spread = if swap { 0.17 } else { 0.14 };
        let light = (-((travel - head) / spread).powi(2)).exp() * energy;
        for y in 0i32..7 {
            let row = (y - 3).abs();
            let seed = if swap {
                ((x * 13 + y * 7 + x * y * 3) % 17) as f32 / 17.
            } else {
                ((x * 37 + y * 19 + x * y * 5 + x * x * 7) % 101) as f32 / 101.
            };
            let base = match row {
                0 => 0.72,
                1 if seed < 0.65 => 0.34,
                2 if !swap && seed < 0.35 => 0.2,
                _ => 0.,
            };
            let falloff = if swap { 0.17 } else { 0.27 };
            let flare = light * (1. - row as f32 * falloff) * (1. + seed);
            let fade = if swap {
                1.
            } else {
                (u.min(1. - u) * 4. + 0.1).min(1.)
            };
            let alpha = (base * fade + flare).min(1.);
            if alpha < 0.09 || (bolt && (x - columns / 2).abs() <= 4) {
                continue;
            }
            let color = colors[usize::from(u + (seed - 0.5) * 0.3 > 0.5)];
            let shine = if swap { 0.76 } else { 0.48 };
            let ink = color.mix(if tk.dark { Color::WHITE } else { tk.fg }, shine * light);
            let (a, b) = ((x as f32 + 0.5) * pitch, (y as f32 + 0.5) * pitch);
            let (a, b) = if stacked { (b, a) } else { (a, b) };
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
    let (w, h) = if stacked {
        (breadth, length)
    } else {
        (length, breadth)
    };
    let canvas = rune::canvas(shape).size(w, h);
    if !bolt {
        return canvas;
    }
    let mark = crate::logos::fitted_at(
        c.app,
        2.,
        crate::logos::RailLogo::Lightning.logo(tk.dark),
        tk.r(1.75),
        tk.r(2.),
    );
    rune::row()
        .center()
        .size(w, tk.r(2.))
        .child(canvas.absolute(0., tk.r(0.125)))
        .child(mark)
}
