//! One short pulse for a swap selection or a newly displayed local receipt.
use super::{App, Ctx, Entry, receipt};
use crate::logos::Logo;
use crate::ui::pixels;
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
    let frame = pixels::frame_at(app.clock - p.start).filter(|_| !app.shell.marks.reduced_motion());
    let Some(frame) = frame else {
        app.graph.pulse = None;
        return true;
    };
    let next = p.start + f64::from(frame + 1) * pixels::STEP;
    tx.wake_after(std::time::Duration::from_secs_f64(
        (next - app.clock).max(0.),
    ));
    std::mem::replace(&mut p.frame, frame) != frame
}

pub(super) enum Strip {
    Swap {
        stacked: bool,
        reverse: bool,
    },
    /// A record without a chain graph, with its network's or exchange's logo in the middle.
    Receipt(Option<Logo>),
}

/// A receipt has more room for the outer pixels to fade, with a clear centre for its logo.
pub(super) fn pixels(
    c: &Ctx,
    colors: [Color; 2],
    strip: Strip,
    width: f32,
    frame: Option<u8>,
) -> El {
    let tk = c.tk;
    let base = pixels::Strip {
        colors,
        pitch: tk.r(0.25),
        columns: pixels::Strip::columns(width, tk.r(0.25), 17, 61),
        dense: false,
        vertical: false,
        reverse: false,
        clear: None,
        dashed: false,
        frame,
    };
    let logo = match strip {
        Strip::Swap { stacked, reverse } => {
            return pixels::Strip {
                pitch: tk.r(if stacked { 0.1875 } else { 0.25 }),
                columns: 17,
                dense: true,
                vertical: stacked,
                reverse,
                ..base
            }
            .view(tk);
        }
        Strip::Receipt(None) => return base.view(tk),
        Strip::Receipt(Some(logo)) => logo,
    };
    let strip = pixels::Strip {
        clear: Some(4),
        ..base
    };
    let mark = crate::logos::fitted_at(c.app, 2., logo, tk.r(1.75), tk.r(2.));
    rune::row()
        .center()
        .size(strip.size().0, tk.r(2.))
        .child(strip.view(tk).absolute(0., tk.r(0.125)))
        .child(mark)
}
