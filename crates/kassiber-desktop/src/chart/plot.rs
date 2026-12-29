//! The plot: grid, the four lines, last-value tags, the basis-incomplete region, activity
//! dots (single, merged and mixed-flow pies), the hover crosshair and active dots.
//!
//! Lines and fills are one `canvas(Shape)`; dots, tags and labels are elements so they hit
//! test and lay out text. Hover moves only a `Live` offset while it stays in one column (and,
//! with the crosshair on, at one height). The gestures are in `interact`.

use std::rc::Rc;

use rune::{Color, El, LineCap, Shape, Tx, canvas, col, el, row, text};

use super::axes::{XAxis, pct_label};
use super::data::{BasisCoverage, Beyond, Pt};
use super::interact::GestureKind;
use super::{Geo, Lens, SeriesKey, View, Visible, flow_color, strings};
use crate::app::App;
use crate::format::{self, Day};
use crate::i18n::{tc, tr};
use crate::theme::Tk;
use crate::ui::motion;

/// Plot box inside the plot element, in points.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub w: f32,
    pub h: f32,
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

impl Frame {
    pub fn new(w: f32, h: f32, expanded: bool, region: bool, brush: bool) -> Frame {
        let side = if expanded { 8.0 } else { 4.0 };
        let top = if region { 44.0 } else { 12.0 };
        let bottom_margin = if brush {
            if expanded { 14.0 } else { 8.0 }
        } else {
            0.0
        };
        Frame {
            w,
            h,
            left: side + 64.0,
            right: w - side - 64.0,
            top,
            bottom: h - bottom_margin - 30.0,
        }
    }

    /// A single axis is on the right: the plot takes the left one's gutter. In the full window
    /// it starts at the page's own margin, under the head's text.
    pub fn through(mut self, one_axis: bool, view: View) -> Frame {
        if one_axis {
            self.left = if view == View::Expanded { 2.0 } else { 8.0 };
        }
        self
    }
}

/// The ground between a line and `foot` in horizontal bands, each with its middle
/// height: Rune's shapes have no gradient fill. Bands meet on whole points, so hard-edged fills
/// leave neither seams nor overlaps.
fn area_bands(line: &[[f32; 2]], foot: f32) -> Vec<(Vec<[f32; 2]>, f32)> {
    // The tint is faint: more bands than its colour has 8-bit steps would only cost frame time.
    const BANDS: f32 = 45.0;
    let peak = line.iter().map(|p| p[1]).fold(foot, f32::min).floor();
    let foot = foot.round();
    let step = ((foot - peak) / BANDS).ceil().max(2.0);
    let mut out = Vec::new();
    let mut top = peak;
    while top < foot {
        let low = (top + step).min(foot);
        let mid = (top + low) / 2.0;
        // The stretches where the line is above the band's low edge, its top cut at the band's.
        let mut run: Vec<[f32; 2]> = Vec::new();
        let mut close = |run: &mut Vec<[f32; 2]>| {
            if let (Some(a), Some(b)) = (run.first().copied(), run.last().copied())
                && b[0] > a[0]
            {
                run.push([b[0], low]);
                run.push([a[0], low]);
                out.push((std::mem::take(run), mid));
            }
            run.clear();
        };
        let push = |run: &mut Vec<[f32; 2]>, p: [f32; 2]| {
            // Only the ends of a flat stretch matter.
            if let [.., a, b] = run[..]
                && a[1] == p[1]
                && b[1] == p[1]
            {
                run.pop();
            }
            run.push(p);
        };
        for w in line.windows(2) {
            let (a, b) = (w[0], w[1]);
            let at = |y: f32| [a[0] + (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]), y];
            if a[1] < low && run.is_empty() {
                push(&mut run, [a[0], a[1].max(top)]);
            }
            // Where the segment crosses the band's edges, in its own direction.
            let mut cuts: Vec<f32> = [top, low]
                .into_iter()
                .filter(|y| (a[1] < *y) != (b[1] < *y))
                .collect();
            if a[1] > b[1] {
                cuts.reverse();
            }
            for y in cuts {
                push(&mut run, at(y));
                if y == low && b[1] >= low {
                    close(&mut run);
                }
            }
            if b[1] < low {
                push(&mut run, [b[0], b[1].max(top)]);
            }
        }
        close(&mut run);
        top = low;
    }
    out
}

/// The step of the received and sent columns a hovered plot column falls in.
fn hovered_flow(c: &Ctx, hover: Option<usize>) -> Option<usize> {
    let p = c.geo.plot.get(hover?)?;
    let day = (p.sort_ms / super::data::DAY_MS).floor() as i64;
    c.geo
        .flows
        .iter()
        .position(|f| (f.first..f.end).contains(&day))
}

/// The room between the caption's line and the tallest column.
const FLOW_CAPTION: f32 = 24.0;

/// What came in and went out per day, week or month: a pair of columns each at the foot of the
/// full window's plot, on one scale of their own.
fn flow_columns(c: &Ctx, mut shape: Shape, hover: Option<usize>) -> Shape {
    let (tk, f) = (c.tk, c.frame);
    let room = c.lane_h() - FLOW_CAPTION;
    let most = c
        .geo
        .flows
        .iter()
        .map(|b| b.received.max(b.sent))
        .fold(0.0, f64::max);
    let on = hovered_flow(c, hover);
    let dim = c.dim(SeriesKey::Events, 1.0, 0.3);
    for (i, b) in c.geo.flows.iter().enumerate() {
        let x = |day: i64| {
            c.x_ms(day as f64 * super::data::DAY_MS)
                .clamp(f.left, f.right)
        };
        let (x0, x1) = (x(b.first), x(b.end));
        let w = ((x1 - x0) * 0.36).clamp(1.0, 14.0);
        let mid = (x0 + x1) / 2.0;
        let alpha = dim
            * match on {
                None => 0.7,
                Some(o) if o == i => 1.0,
                Some(_) => 0.35,
            };
        for (v, left, ink) in [
            (b.received, mid - w - 0.5, tk.flow_in),
            (b.sent, mid + 0.5, tk.flow_out),
        ] {
            if v > 0.0 {
                // The smallest amount still shows that something moved.
                let h = ((v / most) as f32 * room).max(1.5);
                let r = (w / 4.0).min(h / 2.0).min(2.0);
                shape = shape.rounded_rect_corners(
                    [left, f.bottom - h, w, h],
                    [r, r, 0.0, 0.0],
                    ink.alpha(alpha),
                );
            }
        }
    }
    shape.line(
        [f.left, f.bottom],
        [f.right, f.bottom],
        1.0,
        LineCap::Butt,
        tk.border,
    )
}

/// What the columns are, or the hovered step's two amounts.
fn flow_caption(c: &Ctx, hover: Option<usize>) -> El {
    use super::data::FlowStep;
    let tk = c.tk;
    let st = tk.t2xs(500.0).features("'tnum' 1");
    let out = row()
        .key(format!("flow-caption-{}", c.view as usize))
        .absolute(c.frame.left, c.frame.bottom - c.lane_h())
        .gap(tk.r(0.75))
        .inert();
    let Some(b) = hovered_flow(c, hover).map(|i| c.geo.flows[i]) else {
        let key = match c.geo.flow_step {
            FlowStep::Day => "overview:treasury.flowsPer.day",
            FlowStep::Week => "overview:treasury.flowsPer.week",
            FlowStep::Month => "overview:treasury.flowsPer.month",
        };
        return out.child(text(crate::i18n::t(key)).font(st).color(tk.muted_fg));
    };
    let first = Day::from_epoch_days(b.first);
    let when = match c.geo.flow_step {
        FlowStep::Day => first.long_ui(),
        FlowStep::Week => format!(
            "{} \u{2013} {}",
            first.month_day_ui(),
            Day::from_epoch_days(b.end - 1).month_day_ui()
        ),
        FlowStep::Month => first.month_year_ui(),
    };
    let figure = |key: &str, v: f64, ink: Color| {
        row()
            .gap(tk.r(0.25))
            .child(text(crate::i18n::t(key)).font(st).color(tk.muted_fg))
            .child(crate::ui::sensitive(
                format::btc(v, 8, false),
                st,
                ink,
                c.hide,
            ))
    };
    out.child(text(when).font(st).color(tk.fg))
        .child(figure(
            "overview:widgets.flows.received",
            b.received,
            tk.flow_in,
        ))
        .child(figure("overview:widgets.flows.spent", b.sent, tk.flow_out))
}

/// Splits a polyline into dashes of `on`/`off` points.
pub fn dashed(points: &[[f32; 2]], on: f32, off: f32) -> Vec<Vec<[f32; 2]>> {
    let mut out = Vec::new();
    let mut cur: Vec<[f32; 2]> = Vec::new();
    let (mut drawing, mut left) = (true, on);
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        if len <= 0.0 {
            continue;
        }
        let mut t = 0.0;
        if drawing && cur.is_empty() {
            cur.push(a);
        }
        while len - t > left {
            t += left;
            let p = [
                a[0] + (b[0] - a[0]) * t / len,
                a[1] + (b[1] - a[1]) * t / len,
            ];
            if drawing {
                cur.push(p);
                out.push(std::mem::take(&mut cur));
            } else {
                cur.push(p);
            }
            drawing = !drawing;
            left = if drawing { on } else { off };
            if !drawing {
                cur.clear();
            }
        }
        left -= len - t;
        if drawing {
            cur.push(b);
        }
    }
    if cur.len() >= 2 && drawing {
        out.push(cur);
    }
    out
}

/// `color` composited over the opaque `bg` it is drawn on, as one opaque colour.
///
/// Rune draws an opaque polyline as GPU segment instances but expands a translucent one on the
/// CPU into a single non-overlapping triangulation (`expand_stroke` → `triangulate_compound`).
/// For a series of a few thousand points (the dotted price line, or any series the legend
/// dims) that took up to a second a frame and made the Overview lag on every hover. Blending
/// here, in the sRGB-encoded space Rune's windows composite in, keeps the series' look; where
/// two series cross, the later one now covers the earlier instead of letting it show through.
pub fn over_card(color: Color, bg: Color) -> Color {
    fn encode(c: f32) -> f32 {
        let c = c.clamp(0.0, 1.0);
        if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        }
    }
    fn decode(c: f32) -> f32 {
        if c <= 0.040_45 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    let a = color.a.clamp(0.0, 1.0);
    let ch = |top: f32, under: f32| decode(encode(top) * a + encode(under) * (1.0 - a));
    Color {
        r: ch(color.r, bg.r),
        g: ch(color.g, bg.g),
        b: ch(color.b, bg.b),
        a: 1.0,
    }
}

fn stroke_dashed(
    mut s: Shape,
    pts: &[[f32; 2]],
    dash: Option<(f32, f32)>,
    width: f32,
    color: Color,
) -> Shape {
    match dash {
        None => s.stroke_with(pts.to_vec(), false, width, LineCap::Round, color),
        Some((on, off)) => {
            for d in dashed(pts, on, off) {
                s = s.stroke_with(d, false, width, LineCap::Butt, color);
            }
            s
        }
    }
}

/// A circle as a polygon (fills) — the renderer has rounded rects but no arcs in shapes.
fn circle(cx: f32, cy: f32, r: f32, n: usize) -> Vec<[f32; 2]> {
    (0..n)
        .map(|i| {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            [cx + r * a.sin(), cy - r * a.cos()]
        })
        .collect()
}

/// A pie slice from 12 o'clock clockwise (`activityFlowSlicePath`), as a fan polygon.
fn slice(cx: f32, cy: f32, r: f32, from: f32, to: f32) -> Vec<[f32; 2]> {
    let steps = (((to - from) * 48.0).ceil() as usize).max(2);
    let mut v = vec![[cx, cy]];
    for i in 0..=steps {
        let t = (from + (to - from) * i as f32 / steps as f32) * std::f32::consts::TAU;
        v.push([cx + r * t.sin(), cy - r * t.cos()]);
    }
    v
}

/// Step-after path through the present values (`connectNulls`).
fn step_after(xy: &[(f32, f32)]) -> Vec<[f32; 2]> {
    let mut v = Vec::with_capacity(xy.len() * 2);
    for (i, &(x, y)) in xy.iter().enumerate() {
        if i > 0 {
            v.push([x, xy[i - 1].1]);
        }
        v.push([x, y]);
    }
    v
}

fn luminance_ink(c: Color) -> Color {
    let e = |v: f32| rune::color::srgb_encode(v) * 255.0;
    if (299.0 * e(c.r) + 587.0 * e(c.g) + 114.0 * e(c.b)) / 1000.0 >= 140.0 {
        rune::color::hex("#09090b").unwrap()
    } else {
        Color::WHITE
    }
}

pub struct Ctx<'a> {
    pub app: &'a App,
    pub tk: &'a Tk,
    pub geo: &'a Geo,
    pub view: View,
    pub frame: Frame,
    pub hide: bool,
    pub vis: Visible,
    pub active: Option<SeriesKey>,
    pub cur: &'a str,
    /// The opaque colour behind the plot, which its lines are composited over.
    pub backing: Color,
}

/// The series the plot draws: the fiat ones only when the history has a fiat figure (no rate
/// means every price, value and basis point is 0).
pub fn drawn_series(vis: Visible, has_fiat: bool) -> Visible {
    if has_fiat {
        return vis;
    }
    Visible {
        portfolio_value: false,
        price: false,
        basis: false,
        ..vis
    }
}

impl Ctx<'_> {
    pub(super) fn x(&self, _col: usize, p: &Pt) -> f32 {
        self.geo
            .xaxis
            .x_pt(p, self.frame.left as f64, self.frame.right as f64) as f32
    }
    /// The x of a moment.
    fn x_ms(&self, ms: f64) -> f32 {
        self.geo
            .xaxis
            .x_ms(ms, self.frame.left as f64, self.frame.right as f64) as f32
    }
    fn y_btc(&self, v: f64) -> f32 {
        self.geo.btc_axis.y(v, self.band().0, self.band().1) as f32
    }
    fn y_price(&self, v: f64) -> f32 {
        self.geo.price_axis.y(v, self.band().0, self.band().1) as f32
    }
    /// The heights the value axes span. The Price lens leaves room over and under the line for
    /// the labels of its high and low, the balance some under its zero for the columns' caption.
    fn band(&self) -> (f64, f64) {
        let (over, under) = match self.geo.lens {
            Lens::Balance if self.geo.flows.is_empty() => (0.0, 0.0),
            Lens::Balance => (0.0, 14.0 + self.lane_h()),
            Lens::Price => (14.0, 22.0 + self.lane_h()),
        };
        (
            (self.frame.top + over) as f64,
            (self.frame.bottom - under) as f64,
        )
    }
    /// The height the received and sent columns take at the foot of the plot, caption included.
    fn lane_h(&self) -> f32 {
        if self.geo.flows.is_empty() {
            0.0
        } else {
            ((self.frame.bottom - self.frame.top) * 0.2).clamp(52.0, 132.0)
        }
    }
    /// Where the lines' own part of the plot ends: over the columns' lane, or at the plot's foot.
    fn lines_bottom(&self) -> f32 {
        self.frame.bottom - self.lane_h()
    }
    /// The foot of the leading line's ground: the balance's axis, or where the columns begin.
    fn ground_foot(&self) -> f32 {
        match self.geo.lens {
            Lens::Balance => self.band().1 as f32,
            Lens::Price => self.lines_bottom(),
        }
    }
    /// The tint at height `y` under the leading line: strongest at its `peak`, gone at the foot.
    fn tint(&self, y: f32, peak: f32) -> Color {
        let foot = self.ground_foot();
        let t = ((y - peak) / (foot - peak).max(1.0)).clamp(0.0, 1.0);
        let key = match self.geo.lens {
            Lens::Balance => SeriesKey::Primary,
            Lens::Price => SeriesKey::Price,
        };
        self.tk
            .chart_btc
            .alpha(self.dim(key, 0.2, 0.06) * (1.0 - t))
    }
    /// The ground under the leading line, its own canvas: hovering redraws the marks over it,
    /// never the tint.
    fn ground(&self, line: &[[f32; 2]]) -> El {
        let peak = line.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
        let mut tint = Shape::new();
        for (band, y) in area_bands(line, self.ground_foot()) {
            tint = tint.fill_crisp(band, self.tint(y, peak));
        }
        canvas(tint)
            .key(format!("plot-ground-{}", self.view as usize))
            .absolute(0.0, 0.0)
            .size(self.frame.w, self.frame.h)
            .transition(motion::uncover())
            .enter_delay(motion::TINT_AFTER)
            .inert()
    }
    /// The height of an activity dot, on the line its lens is about.
    fn y_marker(&self, e: &super::data::Ev) -> f32 {
        match self.geo.lens {
            Lens::Balance => self.y_btc(e.marker_bal),
            Lens::Price => self.y_price(e.marker_bal),
        }
    }
    /// The price is a quiet companion of the balance, and the leading line in its own lens.
    fn price_ink(&self) -> Color {
        match self.geo.lens {
            Lens::Balance => self.tk.chart_price,
            Lens::Price => self.tk.chart_btc,
        }
    }
    fn dim(&self, key: SeriesKey, rest: f32, dimmed: f32) -> f32 {
        if self.active.is_none() || self.active == Some(key) {
            rest
        } else {
            dimmed
        }
    }
    fn width(&self, key: SeriesKey, rest: f32, hover: f32) -> f32 {
        if self.active == Some(key) {
            hover
        } else {
            rest
        }
    }
    /// A dot's x: on its anchor day's balance point (the end of that day), or at its own
    /// moment in the 30-day view, where it is a stop on the line.
    pub fn marker_x(&self, m: &Pt) -> f32 {
        match &self.geo.xaxis {
            XAxis::Time { .. } => self.x_ms(super::data::marker_ms(m)),
            XAxis::PowerLaw { .. } => self.geo.xaxis.x_days(
                m.power_days,
                self.frame.left as f64,
                self.frame.right as f64,
            ) as f32,
        }
    }
}

/// The plot element. `hover` is the hovered column, if any.
pub fn plot(
    c: &Ctx,
    key: &str,
    hover: Option<usize>,
    tip: Option<(El, super::tooltip::TipPlan)>,
) -> El {
    let (tk, f, geo) = (c.tk, c.frame, c.geo);
    // Keys of the plot's children carry the view: the compact card and the full-window chart
    // are both mounted while the dialog is open.
    let vk = c.view as usize;
    let mut shape = Shape::new();
    let grid = tk.border.alpha(tk.border.a * 0.5 * 0.45);
    let price_lens = geo.lens == Lens::Price;
    // Grid: horizontal at the leading axis' ticks, vertical at the x ticks.
    let rows: Vec<f32> = if price_lens {
        geo.price_axis.ticks.iter().map(|t| c.y_price(*t)).collect()
    } else {
        geo.btc_axis.ticks.iter().map(|t| c.y_btc(*t)).collect()
    };
    for y in rows {
        if y.is_finite() {
            shape = shape.line([f.left, y], [f.right, y], 1.0, LineCap::Butt, grid);
        }
    }
    let xticks = x_ticks(c);
    // The full window stays calm: rows to read a value by, no cage.
    for (x, _) in xticks.iter().filter(|_| c.view == View::Compact) {
        shape = shape.line([*x, f.top], [*x, f.bottom], 1.0, LineCap::Butt, grid);
    }

    // Basis-incomplete region.
    let mut overlays: Vec<El> = Vec::new();
    if let Some(start_x) = geo.region.map(|r| region_x(c, r)) {
        let hatch = tk.muted_fg.alpha(0.14);
        let end_x = geo
            .plot
            .iter()
            .enumerate()
            .find(|(_, p)| p.coverage == BasisCoverage::BookedOnly)
            .map_or(f.right, |(i, p)| c.x(i, p).min(f.right));
        let (x0, x1, y0, y1) = (start_x, end_x, f.top, f.bottom);
        let step = 6.0 * std::f32::consts::SQRT_2;
        // Lines x - y = k at 45°, clipped to the box.
        let mut k = x0 - y1;
        while k < x1 - y0 {
            let lo = x0.max(y0 + k);
            let hi = x1.min(y1 + k);
            if hi > lo {
                shape = shape.line([lo, lo - k], [hi, hi - k], 1.0, LineCap::Butt, hatch);
            }
            k += step;
        }
        if start_x > f.left + 0.5 {
            for d in dashed(&[[start_x, f.top - 8.0], [start_x, f.bottom]], 3.0, 4.0) {
                shape = shape.stroke_with(
                    d,
                    false,
                    1.0,
                    LineCap::Butt,
                    rune::color::hex("#f59e0b").unwrap().alpha(0.6),
                );
            }
        }
        if !c.app.journals_in_hand() {
            overlays.push(super::tooltip::region_label(c, start_x));
        }
    }

    // Last-value reference lines and tags. The dashed lines go under the series: in the web
    // they sit exactly on the line in its own colour at 45 % and never show through it.
    let mut tags: Vec<El> = Vec::new();
    // The heights of the tags in the left and right gutters: they cover the tick label there.
    let mut tag_ys: [Vec<f32>; 2] = Default::default();
    let pct_span = geo.btc_axis.hi - geo.btc_axis.lo;
    let btc_label = |v: f64| {
        if geo.pct {
            pct_label(v, pct_span)
        } else {
            format::btc_axis(v, geo.btc_tag_domain)
        }
    };
    let fiat_label = |v: f64| {
        if geo.pct {
            pct_label(v, pct_span)
        } else {
            format::plain_number(v, c.cur)
        }
    };
    // Percent change is not an amount: it stays readable with amounts hidden.
    let values_shown = !c.hide || geo.pct;
    // A single axis is on the right, percent included. It is the balance's or the price's own.
    let bal_right = geo.one_axis && !price_lens;
    let right_axis = values_shown && (geo.fiat_axis || price_lens);
    if values_shown && c.app.chart.show_last {
        let mut tag =
            |series: &str, v: Option<f64>, y: f32, color: Color, label: String, left: bool| {
                if v.is_none() || !y.is_finite() {
                    return;
                }
                let beyond = series == "basis" && geo.basis_off.is_some();
                for d in dashed(&[[f.left, y], [f.right, y]], 2.0, 4.0)
                    .into_iter()
                    .filter(|_| !beyond)
                {
                    shape = std::mem::take(&mut shape).stroke_with(
                        d,
                        false,
                        1.0,
                        LineCap::Butt,
                        color.alpha(0.45),
                    );
                }
                let w = 30f32.max((label.chars().count() as f32 * 5.8).round() + 10.0);
                let x = if left {
                    f.left - 2.0 - w
                } else {
                    f.right + 2.0
                };
                tag_ys[usize::from(!left)].push(y);
                tags.push(last_tag(
                    series,
                    vk,
                    x,
                    y,
                    w,
                    color,
                    text(label)
                        .font(tk.px(9.5, 600.0))
                        .color(luminance_ink(color)),
                ));
            };
        if c.vis.primary
            && let Some(v) = geo.last_bal
        {
            tag(
                "btc",
                Some(v),
                c.y_btc(v),
                tk.chart_btc,
                btc_label(v),
                !bal_right,
            );
        }
        if c.vis.price
            && let Some(v) = geo.last_price
        {
            tag(
                "price",
                Some(v),
                c.y_price(v),
                c.price_ink(),
                fiat_label(v),
                false,
            );
        }
        if c.vis.portfolio_value
            && let Some(v) = geo.last_value
        {
            tag(
                "value",
                Some(v),
                c.y_price(v),
                tk.chart_value,
                fiat_label(v),
                false,
            );
        }
        if c.vis.basis
            && geo.basis_trusted
            && let Some(v) = geo.last_avg
        {
            tag(
                "basis",
                Some(v),
                match geo.basis_off {
                    None => c.y_price(v),
                    Some(Beyond::Below) => c.lines_bottom() - 7.5,
                    Some(Beyond::Above) => f.top + 7.5,
                },
                tk.chart_basis,
                match geo.basis_off {
                    None => fiat_label(v),
                    Some(Beyond::Below) => format!("\u{2193} {}", fiat_label(v)),
                    Some(Beyond::Above) => format!("\u{2191} {}", fiat_label(v)),
                },
                false,
            );
        }
    }

    let mut lane: Vec<El> = Vec::new();
    if !geo.flows.is_empty() {
        shape = flow_columns(c, shape, hover);
        lane.push(flow_caption(c, hover));
    }

    // Lines, each its own canvas: one traces itself when it first shows.
    let under = std::mem::take(&mut shape);
    let mut lines: Vec<El> = Vec::new();
    let mut lead: Vec<[f32; 2]> = Vec::new();
    let mut line = |name: &str, shape: Shape| {
        lines.push(
            canvas(shape)
                .key(format!("plot-line-{name}-{vk}"))
                .absolute(0.0, 0.0)
                .size(f.w, f.h)
                .transition(motion::trace())
                .inert(),
        );
    };
    let pts = &geo.plot;
    let collect = |pick: &dyn Fn(&Pt) -> Option<f64>, y: &dyn Fn(f64) -> f32| -> Vec<(f32, f32)> {
        pts.iter()
            .enumerate()
            .filter_map(|(i, p)| pick(p).map(|v| (c.x(i, p), y(v))))
            .filter(|(_, y)| y.is_finite())
            .collect()
    };
    if c.vis.portfolio_value {
        let xy = collect(&|p| p.l_val, &|v| c.y_price(v));
        let col = tk
            .chart_value
            .alpha(c.dim(SeriesKey::PortfolioValue, 0.95, 0.24));
        line(
            "value",
            stroke_dashed(
                Shape::new(),
                &step_after(&xy),
                None,
                c.width(SeriesKey::PortfolioValue, 2.15, 3.0),
                over_card(col, c.backing),
            ),
        );
    }
    let mut ground: Option<El> = None;
    if c.vis.price {
        let xy: Vec<[f32; 2]> = collect(&|p| p.l_price, &|v| c.y_price(v))
            .into_iter()
            .map(|(x, y)| [x, y])
            .collect();
        let (rest, dash, width) = if price_lens {
            (1.0, None, 2.0)
        } else {
            (0.72, Some((3.0, 5.0)), 1.6)
        };
        if price_lens {
            ground = Some(c.ground(&xy));
        }
        let col = c.price_ink().alpha(c.dim(SeriesKey::Price, rest, 0.2));
        line(
            "price",
            stroke_dashed(
                Shape::new(),
                &xy,
                dash,
                c.width(SeriesKey::Price, width, 2.4),
                over_card(col, c.backing),
            ),
        );
        if price_lens {
            lead = xy;
        }
    }
    if c.vis.basis && geo.basis_off.is_none() {
        let col = tk.chart_basis.alpha(c.dim(SeriesKey::Basis, 1.0, 0.32));
        let mut basis = Shape::new();
        // Never bridge an unknown interval, even if sampling skipped its points.
        for run in pts.chunk_by(|a, b| a.coverage == b.coverage) {
            if run[0].coverage == BasisCoverage::Incomplete {
                continue;
            }
            let xy: Vec<_> = run
                .iter()
                .filter_map(|p| Some((c.x(0, p), c.y_price(p.l_avg?))))
                .filter(|(_, y)| y.is_finite())
                .collect();
            basis = stroke_dashed(
                basis,
                &step_after(&xy),
                Some((5.0, 5.0)),
                c.width(SeriesKey::Basis, 2.0, 3.0),
                over_card(col, c.backing),
            );
        }
        line("basis", basis);
    }
    if c.vis.primary {
        let xy = step_after(&collect(&|p| p.l_bal, &|v| c.y_btc(v)));
        ground = Some(c.ground(&xy));
        let col = tk.chart_btc.alpha(c.dim(SeriesKey::Primary, 1.0, 0.3));
        line(
            "balance",
            stroke_dashed(
                Shape::new(),
                &xy,
                None,
                c.width(SeriesKey::Primary, 2.5, 3.0),
                over_card(col, c.backing),
            ),
        );
        lead = xy;
    }

    let v = c.view as usize;
    let ui = &c.app.chart;
    let cols: Rc<Vec<f32>> = Rc::new(pts.iter().enumerate().map(|(i, p)| c.x(i, p)).collect());
    let gesture = ui.gesture[v].filter(|g| g.moved);
    // Everything that follows the pointer. Its container lands layout changes at once: the
    // markers sit on the pointer's column, they don't spring after it.
    let mut cursor_els: Vec<El> = Vec::new();

    // Selection and measurement bands (indices into the display points).
    let band_x = |a: usize, b: usize| -> Option<(f32, f32)> {
        let (lo, hi) = (a.min(b), a.max(b));
        if cols.is_empty() || hi < geo.range.start || lo > geo.range.end {
            return None;
        }
        let x = |i: usize| {
            geo.display
                .get(i.clamp(geo.range.start, geo.range.end))
                .map(|p| c.x(0, p).clamp(f.left, f.right))
        };
        Some((x(lo)?, x(hi)?))
    };
    let band = |shape: Shape, x0: f32, x1: f32, color: Color| -> Shape {
        let mut s = shape.fill(
            vec![[x0, f.top], [x1, f.top], [x1, f.bottom], [x0, f.bottom]],
            color.alpha(0.12),
        );
        for x in [x0, x1] {
            s = s.line(
                [x, f.top],
                [x, f.bottom],
                1.0,
                LineCap::Butt,
                color.alpha(0.7),
            );
        }
        s
    };
    let day = |i: usize| {
        geo.display
            .get(i)
            .map(|p| {
                Day::parse(&p.date)
                    .map(|d| d.long_ui())
                    .unwrap_or_else(|| p.detail.clone())
            })
            .unwrap_or_default()
    };
    let pill = |label: String, cx: f32, y: f32| {
        let w = label.chars().count() as f32 * tk.t2xs(500.0).size * 0.58 + 16.0;
        row()
            .absolute((cx - w / 2.0).clamp(f.left, (f.right - w).max(f.left)), y)
            .size(w, 20.0)
            .center()
            .radius(10.0)
            .fill(tk.popover)
            .border(1.0, tk.border)
            .inert()
            .child(
                text(label)
                    .font(tk.t2xs(500.0).features("'tnum' 1"))
                    .color(tk.fg),
            )
    };
    let measuring = gesture
        .filter(|g| g.kind == GestureKind::Measure)
        .map(|g| (g.from, g.to))
        .or(ui.measure[v]);
    if let Some(g) = gesture.filter(|g| g.kind == GestureKind::Zoom && g.from != g.to)
        && let Some((x0, x1)) = band_x(g.from, g.to)
    {
        shape = band(shape, x0, x1, tk.fg);
        cursor_els.push(pill(
            format!(
                "{} \u{2013} {}",
                day(g.from.min(g.to)),
                day(g.from.max(g.to))
            ),
            (x0 + x1) / 2.0,
            f.top + 6.0,
        ));
    }
    if let Some((a, b)) = measuring.filter(|(a, b)| a != b) {
        let (lo, hi) = (a.min(b), a.max(b));
        if let (Some((x0, x1)), Some(p0), Some(p1)) =
            (band_x(lo, hi), geo.display.get(lo), geo.display.get(hi))
        {
            let close = |i| super::data::close_at(&geo.display, i).unwrap_or(0.0);
            let prices = [close(lo), close(hi)];
            let up = if price_lens {
                prices[1] >= prices[0]
            } else {
                p1.balance >= p0.balance
            };
            shape = band(shape, x0, x1, if up { tk.good.solid } else { tk.kb_accent });
            cursor_els.push(measure_card(
                c,
                [p0, p1],
                prices,
                [&day(lo), &day(hi)],
                (x0 + x1) / 2.0,
            ));
        }
    }

    // Hover: crosshair and active dots on each visible line.
    if let Some(i) = hover.filter(|i| *i < pts.len() && gesture.is_none()) {
        let p = &pts[i];
        let x = c.x(i, p);
        let hair = tk.border.alpha(tk.border.a.max(0.25) * 0.8);
        shape = shape.line([x, f.top], [x, f.bottom], 1.0, LineCap::Butt, hair);
        let r = if c.view == View::Expanded { 4.0 } else { 3.0 };
        let mut dot = |v: Option<f64>, y: &dyn Fn(f64) -> f32, color: Color, r: f32| {
            if let Some(v) = v {
                let yy = y(v);
                if yy.is_finite() {
                    cursor_els.push(
                        el().absolute(x - r - 1.0, yy - r - 1.0)
                            .size(2.0 * r + 2.0, 2.0 * r + 2.0)
                            .radius(r + 1.0)
                            .fill(color)
                            .border(2.0, Color::WHITE)
                            .inert(),
                    );
                }
            }
        };
        if c.vis.primary {
            dot(p.l_bal, &|v| c.y_btc(v), tk.chart_btc, r);
        }
        if c.vis.portfolio_value {
            dot(p.l_val, &|v| c.y_price(v), tk.chart_value, r);
        }
        if c.vis.price {
            let r = if price_lens { r } else { r - 1.0 };
            dot(p.l_price, &|v| c.y_price(v), c.price_ink(), r);
        }
        if c.vis.basis && geo.basis_off.is_none() {
            dot(p.l_avg, &|v| c.y_price(v), tk.chart_basis, r);
        }
        // Crosshair: the horizontal line at the pointer and its value on each axis. The day is
        // in the hover card.
        if let Some(y) = ui.cross_y[v].filter(|y| ui.crosshair && *y >= f.top && *y <= f.bottom) {
            // The columns have a scale of their own: no price is read off over them.
            let on_lines = y <= c.ground_foot();
            for d in dashed(&[[f.left, y], [f.right, y]], 3.0, 3.0)
                .into_iter()
                .filter(|_| on_lines)
            {
                shape = shape.stroke_with(d, false, 1.0, LineCap::Butt, hair);
            }
            let tag = |label: String, left: bool| {
                let w = 30f32.max((label.chars().count() as f32 * 5.8).round() + 10.0);
                let x = if left {
                    f.left - 4.0 - w
                } else {
                    f.right + 2.0
                };
                row()
                    .absolute(x, y - TAG_H / 2.0)
                    .size(w, TAG_H)
                    .radius(3.0)
                    .fill(tk.fg)
                    .center()
                    .inert()
                    .child(
                        text(label)
                            .font(tk.px(9.5, 600.0).features("'tnum' 1"))
                            .color(tk.background),
                    )
            };
            let (top, bottom) = c.band();
            if values_shown && on_lines && !price_lens && (c.vis.primary || c.vis.events) {
                let val = geo.btc_axis.value_at(y as f64, top, bottom);
                let label = if geo.pct {
                    pct_label(val, pct_span)
                } else {
                    format::btc_axis(val, geo.btc_axis.fit.or(geo.btc_tag_domain))
                };
                cursor_els.push(tag(label, !bal_right));
            }
            if right_axis && on_lines && (c.vis.price || c.vis.portfolio_value || c.vis.basis) {
                let val = geo.price_axis.value_at(y as f64, top, bottom);
                cursor_els.push(tag(fiat_label(val), false));
            }
        }
    }

    // Axis labels.
    // Recharts' tick text: 10 px, its default `#666` fill in both themes, drawn `tickSize` (6)
    // + `tickMargin` (4) off the plot. Each label is a 10 px line box centred on its value.
    const TICK_LINE: f32 = 10.0;
    let tick_style = tk.px(10.0, 400.0).lh(TICK_LINE);
    let tick_ink = rune::color::hex("#666666").expect("colour");
    let mut labels: Vec<El> = Vec::new();
    for (x, label) in xticks {
        // XAxis: `dy={8}` plus the default `0.71em` baseline shift: the line centres 20.2 pt
        // under the plot.
        labels.push(
            row()
                .key(format!("xtick-{vk}-{}", labels.len()))
                .absolute(x - 50.0, f.bottom + 20.2 - TICK_LINE / 2.0)
                .w(100.0)
                .justify_center()
                .inert()
                .child(text(label).font(tick_style).color(tick_ink)),
        );
    }
    // A label under a tag showed only its cut-off rest ("25 000" over half of "EUR").
    let covered = |side: usize, y: f32| {
        let reach = (TAG_H + TICK_LINE) / 2.0;
        tag_ys[side].iter().any(|t| (t - y).abs() < reach)
    };
    if values_shown {
        let btc_tick_decimals = super::axes::tick_decimals(&geo.btc_axis.ticks);
        for t in geo.btc_axis.ticks.iter().filter(|_| !price_lens) {
            let y = c.y_btc(*t);
            if y.is_finite() && !covered(usize::from(bal_right), y) {
                let n = labels.len();
                labels.push(
                    if bal_right {
                        row().absolute(f.right + 10.0, y - TICK_LINE / 2.0)
                    } else {
                        row()
                            .absolute(f.left - 10.0 - 80.0, y - TICK_LINE / 2.0)
                            .w(80.0)
                            .justify_end()
                    }
                    .key(format!("btctick-{vk}-{n}"))
                    .inert()
                    .child(
                        text(if geo.pct {
                            pct_label(*t, pct_span)
                        } else {
                            geo.btc_axis.btc_label(*t, btc_tick_decimals)
                        })
                        .font(tick_style)
                        .color(tick_ink),
                    ),
                );
            }
        }
        if right_axis {
            for t in &geo.price_axis.ticks {
                let y = c.y_price(*t);
                if y.is_finite() && !covered(1, y) {
                    let label = if geo.pct {
                        pct_label(*t, pct_span)
                    } else if c.view == View::Expanded {
                        format::plain_number(*t, c.cur)
                    } else {
                        format::fiat_whole(*t, c.cur)
                    };
                    labels.push(
                        text(label)
                            .key(format!("fiattick-{vk}-{}", labels.len()))
                            .font(tick_style)
                            .color(tick_ink)
                            .single_line()
                            .absolute(f.right + 10.0, y - TICK_LINE / 2.0)
                            .inert(),
                    );
                }
            }
        }
    }

    if right_axis && !geo.pct && c.view == View::Expanded {
        // One unit over the axis instead of one under every number.
        labels.push(
            text(c.cur.to_owned())
                .key(format!("fiat-unit-{vk}"))
                .font(tick_style)
                .color(tick_ink)
                .absolute(f.right + 10.0, f.top - if price_lens { 14.0 } else { 22.0 })
                .inert(),
        );
    }

    // The range's high and low, which the dots' counts keep clear of.
    let extremes = if values_shown {
        extreme_labels(c)
    } else {
        vec![]
    };

    // Activity dots.
    let dots: Vec<El> = if c.vis.events {
        let taken: Vec<CountLabel> = extremes.iter().map(|(l, _)| *l).collect();
        let counts = shown_counts(c, &geo.markers, &taken);
        geo.markers
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let at = motion::share_before(&lead, c.marker_x(m));
                // The plot lands its changes at once; a dot opts back in for its arrival alone.
                dot_el(c, i, m, counts[i])
                    .transition(motion::arrive())
                    .enter_delay(motion::reached(at, c.app.shell.marks.reduced_motion()))
                    .motion(rune::Spring::NONE)
                    .animated_changes()
            })
            .collect()
    } else {
        vec![]
    };

    // The hover marks (crosshair tags, active dots) and the selection and measure cards paint
    // above the rest of the card (the Reset zoom pill, the brush), as the hover card does, but
    // not over an open chart menu or over the full-window chart from the card behind it.
    let mut cursor_layer = el()
        .key(format!("plot-cursor-{vk}"))
        .absolute(0.0, 0.0)
        .size(f.w, f.h)
        .inert()
        .instant_changes()
        .children(cursor_els);
    if ui.popup.is_none() && !(ui.expanded && c.view == View::Compact) {
        cursor_layer = cursor_layer.raise();
    }
    let scene = format!("{vk}-{}-{}", geo.resolved.id(), geo.lens.id());
    let marks = |name: &str, shape: El| {
        shape
            .key(format!("plot-{name}-{vk}"))
            .absolute(0.0, 0.0)
            .size(f.w, f.h)
            .inert()
    };
    let view = c.view;
    let (left, right, top, bottom) = (f.left, f.right, f.top, f.bottom);
    let live = ui.tip_pos.clone();
    let cross = ui.crosshair;
    let move_cols = cols.clone();
    let (tip_anchor, tip_plan) = tip.map_or((None, None), |(a, p)| (Some(a), Some(p)));
    let mut root = surface(key)
        .w_full()
        .h(f.h)
        .cursor(rune::Cursor::Crosshair)
        // Focusable so the zoom and pan keys work on the compact card; a click focuses it.
        .role("group")
        .label(strings::plot_label())
        .description(strings::plot_keys())
        .focusable(true)
        .on_pointer_move_local(move |s: &mut App, e, tx: &mut Tx| {
            let cols = &move_cols;
            let v = view as usize;
            if e.x < left - 4.0 || e.x > right + 4.0 || cols.is_empty() {
                let had = s.chart.hover[v].take().is_some() | s.chart.cross_y[v].take().is_some();
                if !had {
                    tx.live_only();
                }
                return;
            }
            // A drag owns the plot: no hover card under the selection.
            if s.chart.gesture[v].is_some_and(|g| g.moved) {
                tx.live_only();
                return;
            }
            // Nearest column (band centers or power-law positions).
            let i = super::interact::nearest(cols, e.x);
            live.set([e.x, e.y]);
            if let Some(plan) = &tip_plan {
                plan.follow([e.window_x, e.window_y]);
            }
            // Half-point steps: the value labels change no faster than they can be read.
            let cy = (cross && e.y >= top && e.y <= bottom).then(|| (e.y * 2.0).round() / 2.0);
            if s.chart.hover[v] == Some(i) && s.chart.cross_y[v] == cy {
                tx.live_only();
            } else {
                s.chart.hover[v] = Some(i);
                s.chart.cross_y[v] = cy;
            }
        })
        .on_hover_change(move |s: &mut App, on, _tx: &mut Tx| {
            if !on {
                s.chart.hover[view as usize] = None;
                s.chart.hover_dot[view as usize] = None;
                s.chart.cross_y[view as usize] = None;
            }
        })
        .on_double_press(move |s: &mut App, tx: &mut Tx| {
            s.chart.reset_zoom(view);
            tx.instant();
        })
        .child(marks("under", canvas(under)))
        .child(
            // Another range or lens is another picture: its lines trace themselves. A zoom, a pan
            // or new data moves the ones there are.
            el().key(format!("plot-lines-{scene}"))
                .absolute(0.0, 0.0)
                .size(f.w, f.h)
                .inert()
                .transition(rune::Transition::none())
                .motion(rune::Spring::NONE)
                .animated_changes()
                .children(ground)
                .children(lines),
        )
        .child(marks("shape", canvas(shape)))
        .children(labels)
        .children(lane)
        .children(extremes.into_iter().map(|(_, el)| el))
        .child(
            el().key(format!("plot-dots-{scene}"))
                .absolute(0.0, 0.0)
                .size(f.w, f.h)
                .transition(rune::Transition::none())
                .motion(rune::Spring::NONE)
                .animated_changes()
                .children(dots),
        )
        // The last-value tags sit in the gutters, off the lines and dots.
        .children(tags)
        .children(overlays)
        .child(cursor_layer);
    root = super::interact::attach(root, c, cols);
    if geo.zoomed {
        // Shown only while zoomed: the way back, next to the range it undoes.
        let label = strings::reset_zoom();
        let reset = crate::ui::button::button(
            tk,
            format!("zoom-reset-{}", view as usize),
            crate::ui::button::Variant::Outline,
            crate::ui::button::Size::Xs,
            None,
            &label,
            true,
        )
        .help(format!("{label} (0)"))
        .on_press(move |s: &mut App, tx: &mut Tx| {
            s.chart.reset_zoom(view);
            tx.instant();
        });
        // Bottom right: the lines and dots gather at the top, the zero line is quiet. The soft
        // button sits on a popover-coloured plate so the lines do not show through it.
        let h = tk.r(1.75);
        root = root.child(
            row()
                .pin(
                    None,
                    None,
                    Some(f.w - f.right + 6.0),
                    Some(f.h - c.ground_foot() + 6.0),
                )
                .radius(h / 2.0)
                .fill(tk.popover)
                .child(reset),
        );
    }
    if ui.measure_armed && gesture.is_none() {
        let label = strings::measure_hint();
        let w = label.chars().count() as f32 * tk.t2xs(500.0).size * 0.58 + 18.0;
        root = root.child(
            row()
                .key(format!("measure-hint-{vk}"))
                .absolute((f.left + f.right - w) / 2.0, f.top + 6.0)
                .size(w, 20.0)
                .center()
                .radius(10.0)
                .fill(tk.fg)
                .inert()
                .child(text(label).font(tk.t2xs(500.0)).color(tk.background)),
        );
    }
    if let Some(anchor) = tip_anchor {
        root = root.child(anchor);
    }
    root
}

/// The height of the value tags in the gutters.
const TAG_H: f32 = 15.0;

/// The plot's own element. Everything in it is placed by the data's domain, so on a range
/// change, zoom or pan it lands at once, as the web's Recharts layers do
/// (`isAnimationActive={false}`). Eased, a tag or dot glides from a stale place (or a stale
/// element's rect) across the plot.
fn surface(key: &str) -> El {
    el().key(key.to_owned()).instant_changes()
}

/// One last-value tag: the pill beside the plot's edge at `y`, `w` wide, in its series' colour.
/// Keyed per series and view: an unkeyed tag was matched by its index among the plot's children,
/// so a range change that shifted the label and dot counts handed it the full-plot cursor layer's
/// rect, and the balance tag swept the whole chart orange while it shrank back to its place.
fn last_tag(series: &str, view: usize, x: f32, y: f32, w: f32, color: Color, label: El) -> El {
    row()
        .key(format!("last-{series}-{view}"))
        .absolute(x, y - 7.5)
        .size(w, 15.0)
        .radius(3.0)
        .fill(color)
        .center()
        .inert()
        .child(label)
}

/// The measurement between two display points: change in balance and in value, each with its
/// percentage, and the time between them.
fn measure_card(
    c: &Ctx,
    [p0, p1]: [&Pt; 2],
    prices: [f64; 2],
    [from, to]: [&str; 2],
    cx: f32,
) -> El {
    let (tk, f) = (c.tk, c.frame);
    let pct = |d: f64, base: f64| {
        if base.abs() > 1e-12 {
            format!(" ({})", pct_label(d / base.abs() * 100.0, 10.0))
        } else {
            String::new()
        }
    };
    let tone = |d: f64| {
        if d > 0.0 {
            tk.good.solid
        } else if d < 0.0 {
            tk.kb_accent
        } else {
            tk.fg
        }
    };
    let (db, dv) = (p1.balance - p0.balance, p1.value_eur - p0.value_eur);
    let days = ((p1.sort_ms - p0.sort_ms) / super::data::DAY_MS).round() as i64;
    let line = |label: String, value: String, color: Color| {
        row()
            .w_full()
            .gap(12.0)
            .justify_between()
            .child(text(label).font(tk.t2xs(400.0)).color(tk.muted_fg))
            .child(crate::ui::sensitive(
                value,
                tk.t2xs(600.0).features("'tnum' 1"),
                color,
                c.hide,
            ))
    };
    const W: f32 = 236.0;
    col()
        .absolute(
            (cx - W / 2.0).clamp(f.left, (f.right - W).max(f.left)),
            f.top + 6.0,
        )
        .w(W)
        .px(8.0)
        .py(6.0)
        .gap(2.0)
        .radius(tk.r(0.375))
        .fill(tk.popover)
        .border(1.0, tk.border)
        .inert()
        .child(if c.geo.lens == Lens::Price {
            let dp = prices[1] - prices[0];
            line(
                crate::i18n::t("overview:treasury.series.btcPrice"),
                format!("{}{}", format::signed_fiat(dp, c.cur), pct(dp, prices[0])),
                tone(dp),
            )
        } else {
            line(
                strings::measure_balance(),
                format!("{}{}", format::btc(db, 8, true), pct(db, p0.balance)),
                tone(db),
            )
        })
        .child(line(
            strings::measure_value(),
            format!(
                "{}{}",
                format::signed_fiat(dv, c.cur),
                pct(dv, p0.value_eur)
            ),
            tone(dv),
        ))
        .child(
            text(format!(
                "{from} \u{2013} {to} \u{00b7} {}",
                strings::days(days)
            ))
            .font(tk.t3xs(500.0))
            .color(tk.muted_fg),
        )
}

/// X ticks with labels: evenly spaced calendar ticks over the visible window (the web's
/// category ticks fall on whichever points exist, so a gap in the history bunched them), or
/// the power-law axis's years.
fn x_ticks(c: &Ctx) -> Vec<(f32, String)> {
    let f = c.frame;
    match &c.geo.xaxis {
        XAxis::PowerLaw { lo, hi } => super::axes::power_law_ticks((*lo, *hi), 6)
            .into_iter()
            .map(|(d, l)| {
                (
                    c.geo.xaxis.x_days(d, f.left as f64, f.right as f64) as f32,
                    l,
                )
            })
            .collect(),
        XAxis::Time { lo, hi } => {
            let max = if c.view == View::Expanded { 10 } else { 8 };
            super::axes::time_ticks(*lo, *hi, f.right - f.left, max)
                .1
                .into_iter()
                .map(|(t, l)| (c.x_ms(t), l))
                .collect()
        }
    }
}

/// The x where the basis-incomplete region starts (`from` ms).
fn region_x(c: &Ctx, from: f64) -> f32 {
    let f = c.frame;
    if from == f64::NEG_INFINITY {
        return f.left;
    }
    match c
        .geo
        .plot
        .iter()
        .position(|p| super::data::day_ms(&p.date) + super::data::DAY_MS > from)
    {
        Some(0) | None => f.left,
        Some(i) => c.x(i, &c.geo.plot[i]),
    }
}

/// The labels of the range's highest and lowest close, above and below the price line, with the
/// room each takes.
fn extreme_labels(c: &Ctx) -> Vec<(CountLabel, El)> {
    let (tk, f, geo) = (c.tk, c.frame, c.geo);
    let Some(extremes) = geo.extremes else {
        return vec![];
    };
    let st = tk.t2xs(500.0).features("'tnum' 1");
    let peak = c.y_price(
        geo.plot
            .iter()
            .filter_map(|p| p.l_price)
            .fold(f64::NEG_INFINITY, f64::max),
    );
    ["overview:treasury.priceHigh", "overview:treasury.priceLow"]
        .into_iter()
        .zip(extremes)
        .enumerate()
        .filter_map(|(i, (key, e))| {
            // The line's own point: rebased to percent with it.
            let p = geo
                .plot
                .iter()
                .zip(&geo.plot_idx)
                .find(|(_, d)| **d == e.at)?
                .0;
            let (x, y) = (c.x(0, p), c.y_price(p.l_price?));
            if !y.is_finite() {
                return None;
            }
            let label = tr(key, &[("price", &format::fiat_whole(e.price, c.cur))]);
            let (w, h) = (count_w(&label, st), st.line_px());
            // Clear of a dot on the same day.
            let top = if i == 0 { y - h - 12.0 } else { y + 12.0 };
            let left = (x - w / 2.0).clamp(f.left, (f.right - w).max(f.left));
            Some((
                CountLabel {
                    x: left + w / 2.0,
                    half: w / 2.0,
                    top,
                    bottom: top + h,
                },
                // On its own ground, or a line running through it (the average cost) strikes it out.
                row()
                    .key(format!("price-extreme-{i}-{}", c.view as usize))
                    .absolute(left - 3.0, top)
                    .px(3.0)
                    .fill(if i == 0 {
                        c.backing
                    } else {
                        // Under the line: the ground it stands on is tinted.
                        over_card(c.tint(top + h / 2.0, peak), c.backing)
                    })
                    .inert()
                    .child(text(label).font(st).color(tk.muted_fg)),
            ))
        })
        .collect()
}

/// Which merged dots draw their count above them. Dense ranges put dots closer than their
/// counts are wide ("1311" for 13 and 11), so the counts thin out left to right: a count closer
/// than a digit to any drawn one at about the same height is skipped, and every drawn count
/// stays whole. A skipped dot keeps its count in its name and hover card. Widths are measured
/// in the count's style with the app's fonts, not estimated: the system UI font's tabular
/// digits are wider than a fixed share of an em.
fn shown_counts(c: &Ctx, markers: &[Pt], taken: &[CountLabel]) -> Vec<bool> {
    let st = count_style(c.tk);
    let labels: Vec<Option<CountLabel>> = markers
        .iter()
        .map(|m| {
            let e = m.ev.as_ref().filter(|e| e.count > 1)?;
            let y = c.y_marker(e);
            if !y.is_finite() {
                return None;
            }
            let r = dot_radius(c, e);
            Some(CountLabel {
                x: c.marker_x(m),
                half: count_w(&e.count.to_string(), st) / 2.0,
                // The hover lifts the count with the grown dot: the label claims both places,
                // so what is thinned does not depend on which dot is hovered.
                top: count_top(y, r, HOVER_SCALE, st),
                bottom: count_top(y, r, 1.0, st) + st.line_px(),
            })
        })
        .collect();
    // A digit apart: closer, two counts read as one number.
    thin_counts(&labels, count_w("0", st), taken)
}

/// The drawn width of `s` (a count, or a digit) in the count's style `st`.
fn count_w(s: &str, st: rune::TextStyle) -> f32 {
    rune::text::measure(s, &[], st, None).0
}

/// The style of a merged dot's count.
fn count_style(tk: &Tk) -> rune::TextStyle {
    tk.t2xs(600.0).features("'tnum' 1")
}

/// How much a hovered dot grows (the web's `scale-110`).
const HOVER_SCALE: f32 = 1.1;

/// The top of a dot's count line box, in plot coordinates, for a dot centred at height `y` of
/// radius `r` drawn at `scale`: its baseline sits 4 pt above the dot, as the web's SVG text at
/// `cy - r - 4`. Both the thinning and the painting place counts with it.
fn count_top(y: f32, r: f32, scale: f32, st: rune::TextStyle) -> f32 {
    // Baseline offset inside a DM Sans line box: half-leading + ascent (0.992 em).
    let baseline = (st.line_px() - 1.302 * st.size) / 2.0 + 0.992 * st.size;
    y - r * scale - 4.0 - baseline
}

/// A dot's count label: its centre x, half its width, and the span from its highest top (on a
/// hovered dot) to its lowest bottom.
#[derive(Clone, Copy, Debug)]
struct CountLabel {
    x: f32,
    half: f32,
    top: f32,
    bottom: f32,
}

/// Draws each label in order unless it comes within `gap` horizontally of a label already
/// drawn whose vertical span it overlaps. Every drawn label counts, not only the last: labels
/// at alternating heights would otherwise let the third run into the first.
/// `taken` are other labels already on the plot.
fn thin_counts(labels: &[Option<CountLabel>], gap: f32, taken: &[CountLabel]) -> Vec<bool> {
    let mut drawn = taken.to_vec();
    labels
        .iter()
        .map(|l| {
            let Some(l) = *l else {
                return false;
            };
            let collides = drawn.iter().any(|d| {
                (l.x - d.x).abs() < l.half + d.half + gap && l.top < d.bottom && d.top < l.bottom
            });
            if !collides {
                drawn.push(l);
            }
            !collides
        })
        .collect()
}

/// A dot's radius: its area grows with its share of the largest amount that came in or went out.
fn dot_radius(c: &Ctx, e: &super::data::Ev) -> f32 {
    let (amin, amax) = if c.view == View::Expanded {
        (50.0, 320.0)
    } else {
        (80.0, 480.0)
    };
    let area = amin + (amax - amin) * (e.weight() / c.geo.max_size.max(1e-12)) as f32;
    (area / std::f32::consts::PI).sqrt().max(3.0)
}

fn dot_el(c: &Ctx, i: usize, m: &Pt, show_count: bool) -> El {
    let tk = c.tk;
    let e = m.ev.as_ref().unwrap();
    let x = c.marker_x(m);
    let y = c.y_marker(e);
    if !y.is_finite() {
        return el().size(0.0, 0.0);
    }
    let r = dot_radius(c, e);
    let merged = e.count > 1;
    let hit = if merged {
        (r + 2.0).max(8.0)
    } else {
        (r + 6.0).max(10.0)
    };
    let hovered = c.app.chart.hover_dot[c.view as usize] == Some(i);
    let opacity = if c.active.is_some() && c.active != Some(SeriesKey::Events) {
        0.28
    } else {
        0.92
    };
    let scale = if hovered { HOVER_SCALE } else { 1.0 };
    // The hover grows the dot by a transform, as the web's `scale-110` does, so its layout stays
    // put; only that scale eases (`duration-150 ease-out`). The label still sits on the grown dot.
    // The ring is `stroke=\"var(--background)\"`, the page colour, not the card's.
    let bg = tk.background;
    let body: El = if !e.shares.is_empty() {
        let mut s = Shape::new();
        let mut from = 0.0f32;
        for (flow, share) in &e.shares {
            let to = from + *share as f32;
            s = s.fill(
                slice(r, r, r, from, to),
                flow_color(tk, *flow).alpha(opacity),
            );
            from = to;
        }
        s = s.stroke_with(circle(r, r, r, 40), true, 2.5, LineCap::Butt, bg);
        canvas(s).size(2.0 * r, 2.0 * r)
    } else {
        el().size(2.0 * r + 2.5, 2.0 * r + 2.5)
            .radius(r + 1.25)
            .fill(flow_color(tk, e.flow).alpha(opacity))
            .border(2.5, bg)
    };
    // The plot lands its changes at once; this body opts back in for the hover scale alone. Its
    // layout and colours stay instant (`Spring::NONE`) and it mounts without a fade: it moves
    // with its dot on a range change and takes another dot's colour at once when dots re-bin.
    let body = body
        .motion(rune::Spring::NONE)
        .transition(rune::Transition::none())
        .scale(scale)
        .scale_motion(rune::Curve::tween(0.15, rune::Easing::EASE_OUT))
        .animated_changes();
    let label = if merged {
        tc("overview:treasury.marker.openGroup", e.count, &[])
    } else {
        tr(
            "overview:treasury.marker.openTransaction",
            &[("flow", &e.flow.label())],
        )
    };
    let view = c.view;
    // Keep the exact dot the user saw. Materialize its route only on activation.
    let event = e.clone();
    let mut d = col()
        .key(format!("dot-{}-{i}", view as usize))
        .absolute(x - hit, y - hit)
        .size(2.0 * hit, 2.0 * hit)
        .center()
        .role("button")
        .label(label)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .on_hover_change(move |s: &mut App, on, _tx: &mut Tx| {
            let h = &mut s.chart.hover_dot[view as usize];
            if on {
                *h = Some(i);
            } else if *h == Some(i) {
                *h = None;
            }
        })
        .on_press(move |s: &mut App| {
            let members: Vec<_> = event
                .members
                .iter()
                .filter_map(|m| m.tx_id.clone())
                .collect();
            if members.len() > 1 {
                let href = super::transaction_set_href(s, &members);
                s.navigate(&href);
            } else if let Some(id) = event.tx_id.as_ref().or(event.id.as_ref()) {
                crate::overview::open_transaction_detail(s, id);
            }
        })
        .child(body);
    // On the price line and over a whole window of dots the counts were the loudest thing on the
    // chart: there the hover card tells them.
    if merged && show_count && c.view == View::Compact && c.geo.lens == Lens::Balance {
        // The count's SVG baseline sits at `cy - r - 4`; the web paints a 3 px stroke in the page
        // background under the digits (`paint-order: stroke`). Rune text has no stroke, so one
        // heavier, slightly blurred copy in the background colour stands in for it.
        let label = e.count.to_string();
        let st = count_style(tk);
        // `count_top` is in plot coordinates; this hit area's top sits at `y - hit`.
        let top = count_top(y, r, scale, st) - (y - hit);
        let halo = text(label.clone())
            .font(rune::TextStyle {
                weight: 1000.0,
                ..st
            })
            .color(tk.background)
            // A layer blur, which only the GPU draws: the CPU renderer gets the plain heavier copy.
            .blur(if crate::gpu::cpu_safe() { 0.0 } else { 0.7 })
            .absolute(hit - 20.0, top)
            .w(40.0)
            .align(rune::Align::Center)
            .a11y_hidden();
        d = d.child(halo).child(
            text(label)
                .font(st)
                .color(tk.fg)
                .absolute(hit - 20.0, top)
                .w(40.0)
                .align(rune::Align::Center),
        );
    }
    d
}

#[test]
fn the_bands_under_a_line_cover_its_area_once() {
    let shoelace = |p: &[[f32; 2]]| {
        let n = p.len();
        (0..n)
            .map(|i| {
                let (a, b) = (p[i], p[(i + 1) % n]);
                (a[0] * b[1] - b[0] * a[1]) as f64
            })
            .sum::<f64>()
            .abs()
            / 2.0
    };
    let foot = 200.0;
    // Peaks, valleys, a flat stretch on a band's edge, a drop to the foot and back.
    let ys = [
        120.0, 40.0, 97.5, 12.0, 12.0, 12.0, 180.0, 200.0, 60.0, 61.0, 150.0,
    ];
    let line: Vec<[f32; 2]> = (0..ys.len()).map(|i| [i as f32 * 30.0, ys[i]]).collect();
    let bands = area_bands(&line, foot);
    let drawn: f64 = bands.iter().map(|(p, _)| shoelace(p)).sum();
    let under: f64 = line
        .windows(2)
        .map(|w| ((2.0 * foot - w[0][1] - w[1][1]) / 2.0 * (w[1][0] - w[0][0])) as f64)
        .sum();
    assert!((drawn - under).abs() < 1.0, "{drawn} {under}");
    // A flat line at or under the foot has no ground.
    assert!(area_bands(&[[0.0, 200.0], [50.0, 200.0]], foot).is_empty());
    assert!(area_bands(&[], foot).is_empty());
}
