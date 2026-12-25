//! The range navigator under a chart: the whole history as a quiet mini line and the visible
//! range as a window on it, clear inside and dimmed outside, with a slim limiter on each edge.
//! The Overview chart and the transaction timeline share its drawing, hit areas and controls.
//! Each caller maps the track to its own axis and decides what a changed window means.
use crate::theme::Tk;
use rune::{Color, Cursor, El, Shape, canvas, el, row, text};

pub const H: f32 = 36.;
pub const TRACK_TINT: f32 = 0.28;
/// Half the limiter's grab width.
pub const GRAB: f32 = 8.0;
/// The drawn limiter grip.
const GRIP_W: f32 = 6.0;
const GRIP_H: f32 = 18.0;
const RADIUS: f32 = 6.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Start,
    End,
    Window,
    /// A press on the history outside the window, which brings the window there.
    Track,
}

/// Where the track and its window are drawn, in the navigator's coordinates.
#[derive(Clone, Copy)]
pub struct Frame {
    pub x0: f32,
    pub width: f32,
    pub start: f32,
    pub end: f32,
    pub held: Option<Part>,
    /// The track was just pressed: it stays on top of the window it brought until the pointer
    /// moves away, so the second click of a double-click lands on it too (a double-click pairs
    /// presses on one element).
    pub pressed: bool,
}

/// The mini line as steps over a faint area, `points` in track coordinates from left to right.
pub fn line(tk: &Tk, mut shape: Shape, points: &[[f32; 2]], width: f32, backing: Color) -> Shape {
    let area = tk.chart_btc.alpha(0.12);
    let mut line: Vec<[f32; 2]> = Vec::with_capacity(points.len() * 2 + 1);
    for (i, &[x, y]) in points.iter().enumerate() {
        if let Some(prev) = line.last().copied() {
            line.push([x, prev[1]]);
            if x > prev[0] {
                shape = shape.fill(
                    vec![[prev[0], prev[1]], [x, prev[1]], [x, H], [prev[0], H]],
                    area,
                );
            }
        }
        line.push([x, y]);
        if i + 1 == points.len() && x < width {
            shape = shape.fill(vec![[x, y], [width, y], [width, H], [x, H]], area);
            line.push([width, y]);
        }
    }
    // Opaque, or Rune triangulates the whole line on the CPU each frame (`over_card`):
    // composited over the track's tint on the surface behind it.
    let over = crate::chart::over_card;
    let track = over(tk.muted.alpha(TRACK_TINT), backing);
    shape.stroke_with(
        line,
        false,
        1.0,
        rune::LineCap::Butt,
        over(tk.chart_btc.alpha(0.55), over(area, track)),
    )
}

/// The year (or month) scale. Its labels sit in the top 12 pt; the line keeps below them.
pub fn scale(
    tk: &Tk,
    mut shape: Shape,
    marks: impl IntoIterator<Item = (f32, String)>,
) -> (Shape, Vec<El>) {
    let mut labels = vec![];
    for (x, label) in marks {
        shape = shape.line(
            [x, 0.0],
            [x, H],
            1.0,
            rune::LineCap::Butt,
            tk.border.alpha(tk.border.a * 0.6),
        );
        labels.push(
            text(label)
                .font(tk.px(9.0, 500.0).lh(10.0))
                .color(tk.muted_fg.alpha(0.75))
                .absolute(x + 3.0, 2.0)
                .inert(),
        );
    }
    (shape, labels)
}

/// Draw the dimmed context and the visible interval. `shape` is in track coordinates.
pub fn track(tk: &Tk, mut shape: Shape, f: &Frame) -> El {
    let (tw, ls, le) = (f.width, f.start - f.x0, f.end - f.x0);
    let dim = tk.card.alpha(0.62);
    if ls > 0.0 {
        shape = shape.fill(vec![[0.0, 0.0], [ls, 0.0], [ls, H], [0.0, H]], dim);
    }
    if le < tw {
        shape = shape.fill(vec![[le, 0.0], [tw, 0.0], [tw, H], [le, H]], dim);
    }
    let edge = tk.chart_btc;
    let cap = rune::LineCap::Butt;
    shape = shape
        .line([ls, 0.], [ls, H], 1.5, cap, edge)
        .line([le, 0.], [le, H], 1.5, cap, edge);
    // A hairline along the window's top and bottom closes it into a frame without weight.
    for y in [0.5, H - 0.5] {
        shape = shape.line([ls, y], [le, y], 1.0, cap, edge.alpha(0.35));
    }
    el().size(tw, H)
        .radius(RADIUS)
        .fill(tk.muted.alpha(TRACK_TINT))
        .border(1.0, tk.border)
        .clip_rounded(RADIUS)
        .inert()
        .absolute(f.x0, 0.0)
        .child(canvas(shape).absolute(0.0, 0.0).size(tw, H))
}

/// The hit areas in paint order: the track, the window and its two limiters. `attach` adds
/// the caller's names, values and handlers to each.
pub fn controls(tk: &Tk, id: &str, f: &Frame, attach: impl Fn(Part, El) -> El) -> [El; 4] {
    let (sx, ex) = (f.start, f.end);
    // Wide, the grips sit on the window's edges and the body lies between their grab areas.
    // Narrower than that, the body covers the window (at least 10 pt, so it can still be slid)
    // and the grips move just outside it; the edges stay drawn where the window is.
    let (body_l, body_r, gs, ge, grip_s, grip_e) = if ex - sx < 2.0 * GRAB + 12.0 {
        let (mid, half) = ((sx + ex) / 2.0, ((ex - sx) / 2.0).max(5.0));
        (
            mid - half,
            mid + half,
            mid - half - GRAB,
            mid + half + GRAB,
            2.0 * GRAB - GRIP_W - 1.0,
            1.0,
        )
    } else {
        let grip = GRAB - GRIP_W / 2.0;
        (sx + GRAB, ex - GRAB, sx, ex, grip, grip)
    };
    // A limiter: a slim grip on the window's edge in a generous grab area.
    let limiter = |x: f32, part: Part, name: &str, grip: f32| {
        attach(
            part,
            el().key(format!("brush-traveller-{id}-{name}"))
                .absolute(x - GRAB, 0.0)
                .size(2.0 * GRAB, H)
                .cursor(Cursor::ResizeColumn)
                .role("slider")
                .focusable(true),
        )
        .child(
            el().absolute(grip, (H - GRIP_H) / 2.0)
                .size(GRIP_W, GRIP_H)
                .radius(GRIP_W / 2.0)
                .fill(if f.held == Some(part) {
                    tk.chart_btc
                } else {
                    tk.background
                })
                .border(1.0, tk.chart_btc)
                .inert(),
        )
    };
    let window = attach(
        Part::Window,
        el().key(format!("brush-window-{id}"))
            .absolute(body_l, 0.0)
            .size((body_r - body_l).max(0.0), H)
            .cursor(if f.held == Some(Part::Window) {
                Cursor::Grabbing
            } else {
                Cursor::Grab
            })
            .role("slider")
            .focusable(true),
    );
    let rest = attach(
        Part::Track,
        el().key(format!("brush-track-{id}"))
            .absolute(f.x0, 0.0)
            .size(f.width, H)
            .cursor(if f.pressed {
                Cursor::Grab
            } else {
                Cursor::Pointer
            })
            .a11y_hidden(),
    );
    let start = limiter(gs, Part::Start, "start", grip_s);
    let end = limiter(ge, Part::End, "end", grip_e);
    if f.pressed {
        [window, start, end, rest]
    } else {
        [rest, window, start, end]
    }
}

/// The window's dates while it is hovered or held: small pills beside each edge, outside the
/// window where there is room, else just inside it.
pub fn pills(tk: &Tk, f: &Frame, from: String, to: String) -> Vec<El> {
    let (x0, x1, sx, ex) = (f.x0, f.x0 + f.width, f.start, f.end);
    let st = tk.t2xs(500.0).features("'tnum' 1");
    let pill = |label: String, x: f32| {
        row()
            .absolute(x, (H - 16.0) / 2.0)
            .h(16.0)
            .px(tk.r(0.375))
            .center_y()
            .radius(tk.r(0.5))
            .fill(tk.popover)
            .border(1.0, tk.border)
            .inert()
            .child(text(label).font(st).color(tk.fg))
    };
    let pw = |l: &str| l.chars().count() as f32 * st.size * 0.58 + 14.0;
    let (wa, wb) = (pw(&from), pw(&to));
    let ax = if sx - x0 >= wa + GRAB + 2.0 {
        sx - GRAB - wa
    } else {
        sx + GRAB + 2.0
    };
    let bx = if x1 - ex >= wb + GRAB + 2.0 {
        ex + GRAB
    } else {
        ex - GRAB - 2.0 - wb
    };
    if bx > ax + wa + 4.0 || bx + wb < ax - 4.0 {
        return vec![pill(from, ax), pill(to, bx)];
    }
    // No room for two: one pill with the span, over the window's middle.
    let both = format!("{from} \u{2013} {to}");
    let w = pw(&both);
    let x = ((sx + ex) / 2.0 - w / 2.0).clamp(x0, (x1 - w).max(x0));
    vec![pill(both, x)]
}
