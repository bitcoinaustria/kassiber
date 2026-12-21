//! One marked output at each step. The short, muted strokes show other
//! inputs and outputs, without suggesting a value allocation between them.
use super::*;
use rune::{LineCap, Shape, canvas};

struct Layout {
    vertical: bool,
    width: f32,
    height: f32,
    slot: f32,
    stride: f32,
}

impl Layout {
    fn new(tk: &Tk, p: &Path, width: f32) -> Self {
        let wide_counts = (0..=p.last())
            .filter_map(|i| p.size(i))
            .any(|c| c.inputs >= 100 || c.outputs >= 100);
        let slot = tk.r(if wide_counts { 12.5 } else { 9.5 });
        let vertical = width < (slot + tk.r(0.35)) * (p.end() + 1) as f32;
        let stride = tk.r(if width < tk.r(17.) { 4.1 } else { 3.4 });
        let height = if vertical {
            stride * (p.last() + 1) as f32
        } else if p.second.is_some() {
            tk.r(12.5)
        } else {
            tk.r(7.)
        };
        Self {
            vertical,
            width,
            height,
            slot,
            stride,
        }
    }

    fn point(&self, tk: &Tk, p: &Path, i: usize) -> [f32; 2] {
        let end = p.end();
        if self.vertical {
            // Put B in a separate lane before the meeting point. Both arrows
            // still enter the same transaction when the panel is narrow.
            let row = if i == end { p.last() } else { i.min(end) };
            return [
                tk.r(if i > end { 2.85 } else { 1. }),
                self.stride * (row as f32 + 0.5),
            ];
        }
        let col = if i > end { end - 1 } else { i };
        let x = self.slot / 2. + (self.width - self.slot) * col as f32 / end as f32;
        let y = if p.second.is_none() || i == end {
            0.5
        } else if i > end {
            0.75
        } else {
            0.25
        };
        [x, self.height * y]
    }
}

fn arrow(shape: Shape, tk: &Tk, from: [f32; 2], to: [f32; 2], vertical: bool, ink: Color) -> Shape {
    let [x, y] = from;
    let [u, v] = to;
    let points: Vec<_> = (0..=32)
        .map(|j| {
            let t = j as f32 / 32.;
            let f = t * t * (3. - 2. * t);
            [
                x + (u - x) * if vertical { f } else { t },
                y + (v - y) * if vertical { t } else { f },
            ]
        })
        .collect();
    // On the stacked main path keep the arrowhead above the B row.
    let k = if vertical && v - y > tk.r(5.) { 8 } else { 16 };
    let [cx, cy] = points[k];
    let (sin, cos) = (points[k + 1][1] - points[k - 1][1])
        .atan2(points[k + 1][0] - points[k - 1][0])
        .sin_cos();
    let tri = |a: f32, b: f32| [cx + tk.r(a * cos - b * sin), cy + tk.r(a * sin + b * cos)];
    shape
        .stroke_with(points, false, tk.r(0.125), LineCap::Butt, ink)
        .fill(vec![tri(0.33, 0.), tri(-0.2, 0.22), tri(-0.2, -0.22)], ink)
}

fn branches(mut shape: Shape, tk: &Tk, p: &Path, i: usize, [x, y]: [f32; 2]) -> Shape {
    let Some(c) = p.size(i) else { return shape };
    let arriving = if i == p.end() {
        p.drawn()
    } else {
        usize::from(i > 0 && i < p.end())
    };
    let leaving = usize::from(i != p.end());
    for (direction, extra) in [
        (-1., c.inputs.saturating_sub(arriving)),
        (1., c.outputs.saturating_sub(leaving)),
    ] {
        // A bounded fan even for a large consolidation. The caption always
        // gives the observed counts, independently of the drawing budget.
        let arms = extra.min(6);
        for k in 0..arms {
            let dx = direction * tk.r(1.95);
            let sign = if k % 2 == 0 { -1. } else { 1. };
            let dy = sign * tk.r(0.58 + (k / 2) as f32 * 0.28);
            let curve = (0..=12)
                .map(|j| {
                    let t = j as f32 / 12.;
                    [x + t * dx, y + dy * (1. - (1. - t).powi(3))]
                })
                .collect::<Vec<_>>();
            shape = shape.stroke_with(
                curve,
                false,
                tk.r(0.085),
                LineCap::Round,
                tk.muted_fg.alpha(0.55),
            );
        }
    }
    shape
}

pub(super) fn view(tk: &Tk, p: &Path, s: &State, width: f32, workbench: bool) -> El {
    let l = Layout::new(tk, p, width);
    let [a, b] = p.focus(s);
    let lit = |i: usize| (a.min(b)..=a.max(b)).contains(&i);
    let mut shape = Shape::new();
    let mut cards = Vec::new();
    // Visual, accessibility and keyboard order agree on both layouts.
    for i in (0..p.end())
        .chain(p.second.as_ref().map(|_| p.last()))
        .chain([p.end()])
    {
        let [x, y] = l.point(tk, p, i);
        let color = ink(tk, i, p.end());
        if i != p.end() {
            let next = p.next(i);
            let c = if lit(i) && lit(next) {
                color
            } else {
                tk.border
            };
            shape = arrow(shape, tk, [x, y], l.point(tk, p, next), l.vertical, c);
        }
        if !l.vertical && lit(i) {
            shape = branches(shape, tk, p, i, [x, y]);
        }
        let selected = match s.range {
            Range::PickStart => false,
            Range::PickEnd(first) => first == i,
            Range::Selected(ends) => ends.contains(&i),
            Range::Whole => s.chosen.unwrap_or(p.end()) == i,
        };
        let anchor =
            (s.lens == Lens::Exchange && i == 0) || (s.lens == Lens::Receiver && i == p.end());
        let name = p.name(i);
        let counts = p
            .size(i)
            .map_or_else(|| label("missingCounts"), Cardinality::caption);
        let caption = format!("{name} · {counts}");
        let name = text(name)
            .font(tk.tsm(if selected { 620. } else { 520. }))
            .color(if selected { color } else { tk.fg });
        let quantities = text(counts)
            .font(tk.txs(440.).features("'tnum' 1"))
            .color(tk.muted_fg);
        let mark = el()
            .size(tk.r(0.72), tk.r(1.35))
            .radius(tk.r(0.3))
            .border(2., color)
            .fill(if selected || anchor { color } else { tk.card });
        let item = if l.vertical {
            let pad = tk.r(if p.second.is_some() { 4. } else { 2.35 });
            let full = width > tk.r(19.);
            let labels = if full {
                row().center_y().justify_between()
            } else {
                col().justify_center()
            };
            el().absolute(0., y - l.stride / 2.)
                .size(width, l.stride)
                .child(mark.absolute(x - tk.r(0.36), l.stride / 2. - tk.r(0.675)))
                .child(
                    labels
                        .absolute(pad, 0.)
                        .size((width - pad).max(0.), l.stride)
                        .gap(tk.r(0.2))
                        .child(name)
                        .child(quantities.wrap().min_w(0.)),
                )
        } else {
            col()
                .absolute(x - l.slot / 2., y - tk.r(2.6))
                .size(l.slot, tk.r(5.2))
                .items_center()
                .justify_center()
                .child(row().h(tk.r(1.5)).center().child(name))
                .child(row().h(tk.r(2.2)).center().child(mark))
                .child(row().h(tk.r(1.5)).center().child(quantities))
        };
        cards.push(
            item.key(format!("trail-node-{i}"))
                .role("button")
                .label(caption)
                .focusable(true)
                .checked(selected)
                .radius(tk.r(0.55))
                .opacity(if lit(i) { 1. } else { 0.5 })
                .hover(tk.muted.alpha(0.3))
                .focus_highlight(tk.muted.alpha(0.45))
                .cursor(rune::Cursor::Pointer)
                .on_press(move |a: &mut App| {
                    if workbench {
                        choose_step(a, i)
                    } else {
                        a.provenance.mirror.trail.chosen = Some(i)
                    }
                }),
        );
    }
    el().w_full()
        .h(l.height)
        .instant_changes()
        .child(canvas(shape).absolute(0., 0.).size(width, l.height).inert())
        .children(cards)
}
