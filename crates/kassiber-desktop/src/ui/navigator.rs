//! Shared miniature chart and viewport frame for history navigation.
use crate::theme::Tk;
use rune::{El, Shape, canvas, el};

pub const H: f32 = 36.;
pub const TRACK_TINT: f32 = 0.28;
const RADIUS: f32 = 6.;

/// Draw the dimmed context and the visible interval in local track coordinates.
/// The caller supplies the series and overlays its own labels and hit areas.
pub fn track(tk: &Tk, mut shape: Shape, tw: f32, ls: f32, le: f32, top: f32) -> El {
    let dim = tk.card.alpha(0.62);
    if ls > 0.0 {
        shape = shape.fill(vec![[0.0, 0.0], [ls, 0.0], [ls, H], [0.0, H]], dim);
    }
    if le < tw {
        shape = shape.fill(vec![[le, 0.0], [tw, 0.0], [tw, H], [le, H]], dim);
    }
    // The timeline reserves the top of the track for labels. Keep the
    // window frame below them even when its edge crosses the year.
    let edge = tk.chart_btc;
    shape = shape
        .line([ls, top], [ls, H], 1.5, rune::LineCap::Butt, edge)
        .line([le, top], [le, H], 1.5, rune::LineCap::Butt, edge);
    // A hairline along the window's top and bottom closes it into a frame without weight.
    shape = shape
        .line(
            [ls, top + 0.5],
            [le, top + 0.5],
            1.0,
            rune::LineCap::Butt,
            edge.alpha(0.35),
        )
        .line(
            [ls, H - 0.5],
            [le, H - 0.5],
            1.0,
            rune::LineCap::Butt,
            edge.alpha(0.35),
        );
    el().size(tw, H)
        .radius(RADIUS)
        .fill(tk.muted.alpha(TRACK_TINT))
        .border(1.0, tk.border)
        .clip_rounded(RADIUS)
        .inert()
        .child(canvas(shape).absolute(0.0, 0.0).size(tw, H))
}
