//! The step chart every wallet page draws: a wallet's balance, a Lightning node's result.
use crate::app::App;
use crate::theme::Tk;
use crate::ui::motion;
use rune::{Color, El, LineCap, Shape, Spring, TextStyle, Transition, canvas, col, el, row, text};

/// One line of the hover card.
pub(in crate::wallets) type Line = (String, TextStyle, Color);

pub(in crate::wallets) struct Plot<'a> {
    /// Starts the key of each of its elements.
    pub key: &'static str,
    /// What it is a picture of (the range, the unit): another one's line traces itself, new
    /// values of the same one land where they belong.
    pub picture: String,
    pub values: &'a [f64],
    /// The axis' values, the lowest first.
    pub ticks: &'a [f64],
    pub color: Color,
    /// Reduce Motion is on.
    pub still: bool,
    /// The point under the pointer, and where the app keeps it.
    pub hover: Option<usize>,
    pub hovered: fn(&mut App) -> &mut Option<usize>,
    /// What stands beside a value on the axis, below a point, and in a point's hover card.
    pub axis: &'a dyn Fn(f64) -> String,
    pub tick: &'a dyn Fn(usize) -> String,
    pub tip: &'a dyn Fn(usize) -> Vec<Line>,
}

/// The chart (`margin: top 8, right 12, bottom 4, left 4`; Y axis 64 wide; X axis 30 tall,
/// ticks 10 px muted, `minTickGap 28`, `preserveEnd`).
pub(in crate::wallets) fn plot(tk: &Tk, w: f32, hgt: f32, p: &Plot) -> El {
    // The chart is `w-full` inside `-mx-1`: its width is the card column's, known after layout.
    let w = w.max(100.0);
    let (left, right, top, bottom) = (4.0 + 64.0, w - 12.0, 8.0, hgt - 4.0 - 30.0);
    let (vals, ticks, color, name) = (p.values, p.ticks, p.color, p.key);
    if vals.is_empty() || ticks.is_empty() {
        return el();
    }
    let flat = vals.windows(2).all(|p| p[0] == p[1]);
    let (floor, top_v) = (ticks[0], ticks[ticks.len() - 1]);
    let n = vals.len();
    let x_of = |i: usize| {
        if n <= 1 {
            (left + right) / 2.
        } else {
            left + (right - left) * i as f32 / (n - 1) as f32
        }
    };
    let y_of = |v: f64| {
        if flat {
            top + (bottom - top) * 0.45
        } else {
            bottom - (((v - floor) / (top_v - floor)) as f32) * (bottom - top)
        }
    };
    let mut shape = Shape::new();
    let grid = tk.border.alpha(tk.border.a * 0.5 * 0.45);
    let mut labels: Vec<El> = vec![];
    let markings: &[f64] = if flat { &vals[..1] } else { ticks };
    for (i, &v) in markings.iter().enumerate() {
        let y = y_of(v);
        shape = shape.line([left, y], [right, y], 1.0, LineCap::Butt, grid);
        labels.push(
            row()
                .key(format!("{name}-y-{i}"))
                .absolute(0.0, y - 6.0)
                .w(left - 4.0)
                .h(12.0)
                .justify_end()
                .center_y()
                .inert()
                .child(
                    text((p.axis)(v))
                        .font(tk.px(10.0, 400.0))
                        .color(tk.muted_fg),
                ),
        );
    }
    let mut drawn: Vec<El> = vec![];
    let layer = |part: &str, shape: Shape| {
        canvas(shape)
            .key(format!("{name}-{part}"))
            .absolute(0.0, 0.0)
            .size(w, hgt)
            .inert()
    };
    // Area: per step, a rectangle from its value down to zero, banded to the gradient (24 % at
    // the top of the series' box, 2 % at the baseline).
    if n >= 2 {
        let y_top = vals.iter().map(|v| y_of(*v)).fold(bottom, f32::min);
        let bands = 24;
        let mut tint = Shape::new();
        for b in 0..bands {
            let ya = y_top + (bottom - y_top) * b as f32 / bands as f32;
            let yb = y_top + (bottom - y_top) * (b + 1) as f32 / bands as f32;
            let tmid = (b as f32 + 0.5) / bands as f32;
            let alpha = if flat { 0.1 } else { 0.23 } * (1. - tmid);
            let mut i = 0;
            while i + 1 < n {
                let yv = y_of(vals[i]);
                if yv >= yb {
                    i += 1;
                    continue;
                }
                let y0 = yv.max(ya);
                let start = i;
                i += 1;
                if yv <= ya {
                    while i + 1 < n && y_of(vals[i]) <= ya {
                        i += 1;
                    }
                }
                let (x0, x1) = (x_of(start), x_of(i));
                tint = tint.fill(
                    vec![[x0, y0], [x1, y0], [x1, yb], [x0, yb]],
                    color.alpha(alpha),
                );
            }
        }
        // The step line.
        let mut line = Vec::with_capacity(n * 2);
        for (i, v) in vals.iter().enumerate() {
            let (x, y) = (x_of(i), y_of(*v));
            if i > 0 {
                line.push([x, y_of(vals[i - 1])]);
            }
            line.push([x, y]);
        }
        let line = Shape::new().stroke_with(line, false, 1.75, LineCap::Round, color);
        drawn.push(
            layer("tint", tint)
                .transition(motion::uncover())
                .enter_delay(motion::TINT_AFTER),
        );
        drawn.push(layer("line", line).transition(motion::trace()));
    }
    // X ticks: recharts' `getTicksEnd` (`interval="preserveEnd"`) over the chart's box: from
    // the last point back, a tick shows when its label fits before the previous one less
    // `minTickGap`; the last one is pulled inside the box.
    let mut shown: Vec<usize> = vec![];
    let mut end = w;
    let font = tk.px(10.0, 400.0);
    let label_width = |s: &str| rune::text::measure(s, &[], font, None).0;
    for i in (0..n).rev() {
        if flat && i != 0 && i != n - 1 && i != n / 2 {
            continue;
        }
        let label_w = label_width(&(p.tick)(i));
        let mut x = x_of(i);
        if i == n - 1 && x + label_w / 2.0 > end {
            x = end - label_w / 2.0;
        }
        if x - label_w / 2.0 >= 0.0 && x + label_w / 2.0 <= end {
            shown.push(i);
            end = x - label_w / 2.0 - 28.0;
        }
    }
    for i in shown {
        let label = (p.tick)(i);
        let lw = label_width(&label) + 8.0;
        let mut x = x_of(i) - lw / 2.0;
        if i == n - 1 {
            x = x.min(w + 4.0 - lw);
        }
        labels.push(
            row()
                .key(format!("{name}-x-{i}"))
                .absolute(x, bottom + 6.0 + 4.0)
                .w(lw)
                .justify_center()
                .inert()
                .child(text(label).font(font).color(tk.muted_fg)),
        );
    }
    let mut stack = el()
        .key(format!("{name}-plot"))
        .w(w)
        .ml(-tk.r(0.25))
        .h(hgt)
        // The axis and what follows the pointer land at once; only the picture draws itself.
        .instant_changes()
        .child(layer("shape", shape))
        .children(labels);
    // A single, real balance is already useful. Do not invent a preceding
    // zero point or a second timestamp just to draw a line.
    if flat && n > 1 {
        drawn.push(
            el().key(format!("{name}-origin"))
                .absolute(left - 2.4, y_of(vals[0]) - 2.4)
                .size(4.8, 4.8)
                .radius(2.4)
                .fill(color)
                .inert(),
        );
    }
    if let Some(value) = vals.last() {
        let x = x_of(n - 1);
        let y = y_of(*value);
        for (key, r, fill) in [("glow", 7., color.alpha(0.19)), ("current", 3.2, color)] {
            drawn.push(
                el().key(format!("{name}-{key}"))
                    .absolute(x - r, y - r)
                    .size(r * 2., r * 2.)
                    .radius(r)
                    .fill(fill)
                    .transition(motion::arrive())
                    .enter_delay(if n > 1 {
                        motion::reached(1.0, p.still)
                    } else {
                        0.0
                    })
                    .inert(),
            );
        }
    }
    stack = stack.child(
        el().key(format!("{name}-{}", p.picture))
            .absolute(0.0, 0.0)
            .size(w, hgt)
            .inert()
            .transition(Transition::none())
            .motion(Spring::NONE)
            .animated_changes()
            .children(drawn),
    );
    let hover = p.hover.filter(|i| *i < n);
    if n >= 1 {
        let hovered = p.hovered;
        let col_w = (right - left) / (n - 1).max(1) as f32;
        for i in 0..n {
            let x = (x_of(i) - col_w / 2.0).max(left);
            stack = stack.child(
                el().key(format!("{name}-hit-{i}"))
                    .absolute(x, top)
                    .size((x_of(i) + col_w / 2.).min(right) - x, bottom - top)
                    .on_hover_change(move |a: &mut App, h, _tx: &mut rune::Tx| {
                        let at = hovered(a);
                        if h {
                            *at = Some(i);
                        } else if *at == Some(i) {
                            *at = None;
                        }
                    }),
            );
        }
    }
    if let Some(i) = hover {
        let x = x_of(i);
        let y = y_of(vals[i]);
        stack = stack.child(
            el().key(format!("{name}-guide"))
                .absolute(x, top)
                .size(1.0, bottom - top)
                .fill(tk.border)
                .inert(),
        );
        stack = stack.child(
            el().key(format!("{name}-dot"))
                .absolute(x - 3.0, y - 3.0)
                .size(6.0, 6.0)
                .radius(3.0)
                .fill(color)
                .inert(),
        );
        let lines = (p.tip)(i);
        let pad = tk.r(0.625);
        let widest = lines
            .iter()
            .map(|(label, style, _)| rune::text::measure(label, &[], *style, None).0)
            .fold(0., f32::max);
        let tip_w = (widest.ceil() + 2. * (pad + 1.)).min(w);
        let tip_h = lines
            .iter()
            .map(|(_, style, _)| style.line_px())
            .sum::<f32>()
            + 2. * (tk.r(0.375) + 1.);
        let tx = if x + 10. + tip_w > w {
            x - 10. - tip_w
        } else {
            x + 10.
        };
        let tip = col()
            .key(format!("{name}-tip"))
            .w(tip_w)
            .px(pad)
            .py(tk.r(0.375))
            .radius(tk.r(0.375))
            .fill(tk.popover)
            .border(1.0, tk.border)
            .border_layout()
            .box_shadow(rune::Shadow {
                y: 1.0,
                blur: 2.0,
                color: Color::BLACK.alpha(0.05),
                ..Default::default()
            })
            .inert()
            .children(lines.into_iter().map(|(label, style, ink)| {
                text(label).font(style).color(ink).min_w(0.).truncate()
            }));
        let ty = (y - tip_h / 2.).clamp(0., (hgt - tip_h).max(0.));
        stack = stack.child(tip.absolute(tx.clamp(0., w - tip_w), ty));
    }
    stack
}
