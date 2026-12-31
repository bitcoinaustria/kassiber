//! The primary graph view: the web's three.js glass ribbons (graph3d/ribbonLayout.ts,
//! glassScene.ts, kb/glass3d/*) as a 2.5D projection.
//!
//! The layout is the web's exactly (1500 × span virtual canvas, 1 scene unit = 100 px,
//! mempool's band of 100 px). The scene is orthographic and nearly planar (ribbons are
//! 0.07 deep, coins at most 0.5), so it is drawn by rotating every vertex with the same
//! pitch/yaw pivot and projecting orthographically. Smoked glass ribbons have static
//! silver edges. Coins are shaded boxes (visible faces only, painter-sorted). The collar
//! is a tube loop split into a back half (behind the ribbons) and a front half. The CPU
//! drawing omits transmission, refraction, clearcoat reflections and tone mapping.

use std::collections::HashMap;

use rune::color::hex;
use rune::{Color, LineCap, Shape};

use super::data::Payload;
use super::geometry::{self, Line, Opts};
use super::model::{self, Row, Side};

const CANVAS_W: f64 = 1500.0;
const CANVAS_H: f64 = 600.0;
const COMBINED: f64 = 100.0;
const OUTER_EDGE: f64 = 70.0;
const UNIT: f64 = 0.01;
const ZERO_STUB: f64 = 60.0;
const ZERO_TH: f64 = 4.0;
const SAMPLES: usize = 40;
pub const RIBBON_DEPTH: f64 = 0.07;
pub(super) const OWN: &str = "#f7931a";
pub(super) const OTHER: &str = "#848587";
const BLOCK_W: f64 = 0.42;
const BLOCK_D: f64 = 0.5;
const MIN_BLOCK_H: f64 = 0.03;
const EDGED: f64 = 0.08;

/// A shallow angle shows the coin faces without forcing the ends of the graph
/// into opposite corners of the viewport.
pub const REST: (f32, f32) = (0.44, 0.22);

/// `GLASS_LINE_LIMIT`: the glass piece keeps mempool's shape only while its legs fit the canvas
/// height at minimum spacing, so a side shows this many legs and folds the rest into one
/// "+N more" strand, sooner than mempool's 250. The list below the drawing keeps every leg.
pub const GLASS_LINE_LIMIT: usize = 60;

/// `glassFoldPart`: the part a folded side's "+N more" strand answers to. Not the row's own id,
/// which the server's overflow row (a list row of its own) shares.
pub fn fold_part(side: Side) -> String {
    format!(
        "{}:glass-fold",
        if side == Side::Input {
            "input"
        } else {
            "output"
        }
    )
}

#[derive(Clone, Debug)]
pub struct Ribbon {
    pub part: String,
    pub estimated: bool,
    pub fee: bool,
    /// A "+N more" leg (the fold, or an overflow row the server sent): no row to bring.
    pub overflow: bool,
    pub thickness: f64,
    pub points: Vec<[f64; 2]>,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub part: String,
    pub owned: bool,
    pub x: f64,
    pub y: f64,
    pub h: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub ribbons: Vec<Ribbon>,
    pub blocks: Vec<Block>,
    pub collar_half: f64,
    pub rows: HashMap<String, Row>,
}

impl Scene {
    pub fn legend(&self) -> Vec<&'static str> {
        let mut keys = Vec::new();
        let mut add = |k: &'static str| {
            if !keys.contains(&k) {
                keys.push(k);
            }
        };
        for r in &self.ribbons {
            add(if r.fee {
                "fee"
            } else if r.estimated {
                "unknown"
            } else {
                "known"
            });
        }
        for b in &self.blocks {
            add(if b.owned { "own" } else { "other" });
        }
        ["known", "unknown", "own", "other", "fee"]
            .into_iter()
            .filter(|k| keys.contains(k))
            .collect()
    }
    /// The camera frame (`createGlassStage`): the content seen at `REST`, with the web's minimums
    /// and margins, fitted once so the drawing keeps one scale.
    pub fn frame(&self) -> Frame {
        self.frame_at(REST.0, REST.1)
    }
    /// The frame at a pose. Width is symmetric about the collar; height is centred on the
    /// content's own span, so a scene whose legs fall away below it is not framed with an empty
    /// band above.
    pub fn frame_at(&self, yaw: f32, pitch: f32) -> Frame {
        let rot = Rot::new(yaw, pitch);
        let mut hw = 4.4f64;
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        let mut probe = |x: f64, y: f64, z: f64| {
            let p = rot.apply([x, y, z]);
            hw = hw.max(p[0].abs() * 1.06);
            lo = lo.min(p[1]);
            hi = hi.max(p[1]);
        };
        for r in &self.ribbons {
            for p in r.points.iter().step_by(4).chain(r.points.last()) {
                for dz in [-RIBBON_DEPTH / 2.0, RIBBON_DEPTH / 2.0] {
                    probe(p[0], p[1] + r.thickness / 2.0, dz);
                    probe(p[0], p[1] - r.thickness / 2.0, dz);
                }
            }
        }
        for b in &self.blocks {
            let d = block_depth(b.h) / 2.0;
            for dx in [-1.0, 1.0] {
                for dy in [-1.0, 1.0] {
                    for dz in [-1.0, 1.0] {
                        probe(b.x + dx * BLOCK_W / 2.0, b.y + dy * b.h / 2.0, dz * d);
                    }
                }
            }
        }
        if lo > hi {
            (lo, hi) = (0.0, 0.0);
        }
        let span = (hi - lo) / 2.0 * 1.1;
        Frame {
            hw,
            hh: span.max(2.5),
            cy: (lo + hi) / 2.0,
            span,
        }
    }
    /// A click selects an input or output; the fee and a "+N more" leg have no row of their own.
    pub fn selectable(&self, part: &str) -> bool {
        self.ribbons
            .iter()
            .any(|r| r.part == part && !r.fee && !r.overflow)
    }
    /// The part to light for one lit elsewhere (a list row): itself when drawn, else its side's
    /// "+N more" strand when that side folded (`drawnPart` in TransactionGraph3D.tsx).
    pub fn drawn_part(&self, part: &str) -> String {
        if self.ribbons.iter().any(|r| r.part == part) {
            return part.to_owned();
        }
        let side = if part.starts_with("input:") {
            Some(Side::Input)
        } else if part.starts_with("output:") {
            Some(Side::Output)
        } else {
            None
        };
        match side.map(fold_part) {
            Some(fold) if self.ribbons.iter().any(|r| r.part == fold) => fold,
            _ => part.to_owned(),
        }
    }
}

fn strand_points(l: &Line) -> Vec<[f64; 2]> {
    let start = OUTER_EDGE;
    let end = CANVAS_W / 2.0;
    let cs = (start + 5.0).max(OUTER_EDGE + l.curve_base - l.offset);
    let ce = (cs + 18.0).max(end - l.offset - 10.0);
    let mid = (cs + ce) / 2.0;
    let mut pts = vec![[start, l.outer_y]];
    for s in 0..=SAMPLES {
        let t = s as f64 / SAMPLES as f64;
        pts.push([
            geometry::bezier(cs, mid, mid, ce, t),
            geometry::bezier(l.outer_y, l.outer_y, l.inner_y, l.inner_y, t),
        ]);
    }
    pts.push([end, l.inner_y]);
    pts
}

type CachedLayout = (std::rc::Weak<Payload>, bool, std::rc::Rc<Scene>);
thread_local! {
    static CACHE: std::cell::RefCell<Option<CachedLayout>> = const { std::cell::RefCell::new(None) };
}

pub(super) fn reclaim() {
    CACHE.with(|c| {
        c.borrow_mut().take();
    });
}

/// The layout for a payload, kept while the same payload is drawn (views re-run on every
/// hover and drag step). A weak identity prevents a later allocation reusing a freed address.
pub fn layout_cached(g: &std::rc::Rc<Payload>, hide: bool) -> std::rc::Rc<Scene> {
    let id = std::rc::Rc::downgrade(g);
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if let Some((i, h, s)) = c.as_ref()
            && i.ptr_eq(&id)
            && *h == hide
        {
            return s.clone();
        }
        let mut scene = layout(g, hide);
        // Give the bowtie room across the detail pane without stretching the
        // actual coin blocks, ribbon widths or the central collar.
        const EXTRA_WIDTH: f64 = 0.28;
        for r in &mut scene.ribbons {
            for p in &mut r.points {
                p[0] *= 1. + EXTRA_WIDTH;
            }
        }
        for b in &mut scene.blocks {
            b.x += b.x.signum() * (CANVAS_W / 2. - OUTER_EDGE) * UNIT * EXTRA_WIDTH;
        }
        let s = std::rc::Rc::new(scene);
        *c = Some((id, hide, s.clone()));
        s
    })
}

/// `ribbonLayout` with `maxRows = GLASS_LINE_LIMIT`: mempool keeps `lineLimit` legs and folds
/// the rest into one more-leg.
pub fn layout(g: &Payload, hide: bool) -> Scene {
    let lr = model::layout_rows(g, hide, GLASS_LINE_LIMIT + 1);
    // Once a side folds, its only overflow row is the fold: any overflow row the server sent
    // lies past the limit, inside it.
    let folded = [
        lr.layout_inputs.len() < lr.total_inputs.len(),
        lr.layout_destinations.len() < lr.total_destinations.len(),
    ];
    let leg_part = |r: &Row, side: Side| {
        let f = folded[if side == Side::Input { 0 } else { 1 }];
        if f && r.node.overflow {
            fold_part(side)
        } else {
            r.part()
        }
    };
    let total = geometry::total(&lr.total_inputs, &lr.total_destinations, g.is_liquid());
    let span = CANVAS_H
        .max(geometry::minimum_span(
            &lr.layout_inputs,
            total,
            COMBINED,
            ZERO_TH,
        ))
        .max(geometry::minimum_span(
            &lr.layout_destinations,
            total,
            COMBINED,
            ZERO_TH,
        ));
    let o = Opts {
        height: span,
        combined_weight: COMBINED,
        curve_width: CANVAS_W / 2.0 - OUTER_EDGE - 12.0,
        outer_top: 0.0,
        outer_span: span,
        zero_thickness: ZERO_TH,
    };
    let to_scene = |x: f64, y: f64| [(x - CANVAS_W / 2.0) * UNIT, (span / 2.0 - y) * UNIT];
    let mut sc = Scene {
        collar_half: (COMBINED + 0.5) / 2.0 * UNIT,
        ..Default::default()
    };
    // Display rows (with real values) keyed like the drawing, for the hover card.
    for (rows, side) in [(&lr.inputs, Side::Input), (&lr.destinations, Side::Output)] {
        for r in rows {
            sc.rows.insert(leg_part(r, side), r.clone());
        }
    }
    for (rows, side) in [
        (&lr.layout_inputs, Side::Input),
        (&lr.layout_destinations, Side::Output),
    ] {
        for (l, r) in geometry::lines(rows, total, o).iter().zip(rows.iter()) {
            let part = leg_part(r, side);
            let fee = r.side == Side::Fee;
            let outer = if l.zero {
                vec![[OUTER_EDGE, l.outer_y], [OUTER_EDGE + ZERO_STUB, l.outer_y]]
            } else {
                strand_points(l)
            };
            let pts = outer
                .iter()
                .map(|&[x, y]| {
                    if side == Side::Input {
                        to_scene(x, y)
                    } else {
                        to_scene(CANVAS_W - x, y)
                    }
                })
                .collect();
            sc.ribbons.push(Ribbon {
                part: part.clone(),
                estimated: l.estimated,
                fee,
                overflow: r.node.overflow,
                thickness: l.thickness * UNIT,
                points: pts,
            });
            if fee {
                continue;
            }
            let centre = OUTER_EDGE - BLOCK_W / UNIT / 2.0;
            let [x, y] = to_scene(
                if side == Side::Input {
                    centre
                } else {
                    CANVAS_W - centre
                },
                l.outer_y,
            );
            sc.blocks.push(Block {
                part,
                owned: r.node.ownership.as_deref() == Some("owned"),
                x,
                y,
                h: (l.thickness * UNIT).max(MIN_BLOCK_H),
            });
        }
    }
    sc
}

fn block_depth(h: f64) -> f64 {
    BLOCK_D.min(EDGED.max(3.0 * h))
}

/// The pivot rotation: three.js Euler XYZ (pitch about X, then yaw about Y).
#[derive(Clone, Copy, Debug)]
pub struct Rot {
    cy: f64,
    sy: f64,
    cp: f64,
    sp: f64,
}

impl Rot {
    pub fn new(yaw: f32, pitch: f32) -> Rot {
        let (yaw, pitch) = (yaw as f64, pitch as f64);
        Rot {
            cy: yaw.cos(),
            sy: yaw.sin(),
            cp: pitch.cos(),
            sp: pitch.sin(),
        }
    }
    /// Rx(pitch) · Ry(yaw) · p.
    pub fn apply(&self, [x, y, z]: [f64; 3]) -> [f64; 3] {
        let x1 = x * self.cy + z * self.sy;
        let z1 = -x * self.sy + z * self.cy;
        [x1, y * self.cp - z1 * self.sp, y * self.sp + z1 * self.cp]
    }
}

/// What the camera frames, in scene units at the pose: the half width, the half height (at
/// least the web's minimum), the height's centre, and the content's own half height.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub hw: f64,
    pub hh: f64,
    pub cy: f64,
    pub span: f64,
}

impl Frame {
    /// The canvas height that shows the framed height (`hh`, what the camera scales by) at full
    /// width, with `pad` px above and below.
    pub fn fit_height(&self, w: f32, pad: f32) -> f32 {
        (w as f64 * self.hh / self.hw) as f32 + 2.0 * pad
    }
}

/// Screen projection for one canvas.
#[derive(Clone, Copy, Debug)]
pub struct Cam {
    pub rot: Rot,
    pub w: f64,
    pub h: f64,
    pub ppu: f64,
    /// The frame's vertical centre (scene units), drawn at the canvas middle.
    pub cy: f64,
}

impl Cam {
    pub fn new(frame: Frame, yaw: f32, pitch: f32, w: f32, h: f32) -> Cam {
        let (w, h) = (w as f64, h as f64);
        let (mut hw, hh) = (frame.hw, frame.hh);
        if hw / hh < w / h {
            hw = hh * w / h;
        }
        Cam {
            rot: Rot::new(yaw, pitch),
            w,
            h,
            ppu: w / (2.0 * hw),
            cy: frame.cy,
        }
    }
    /// Screen point and depth (larger = nearer).
    pub fn project(&self, p: [f64; 3]) -> ([f32; 2], f64) {
        let q = self.rot.apply(p);
        (
            [
                (self.w / 2.0 + q[0] * self.ppu) as f32,
                (self.h / 2.0 - (q[1] - self.cy) * self.ppu) as f32,
            ],
            q[2],
        )
    }
    pub fn normal_z(&self, n: [f64; 3]) -> f64 {
        self.rot.apply(n)[2]
    }
    /// Lambert term for the scene's key light at (-4, 7, 8).
    pub fn light(&self, n: [f64; 3]) -> f64 {
        let q = self.rot.apply(n);
        let l = [-4.0, 7.0, 8.0];
        let len = (16.0f64 + 49.0 + 64.0).sqrt();
        ((q[0] * l[0] + q[1] * l[1] + q[2] * l[2]) / len).max(0.0)
    }
}

fn h(s: &str) -> Color {
    hex(s).expect("colour")
}

/// The legend uses the same face colours as the CPU drawing.
pub(super) fn ribbon_face(dark: bool, estimated: bool) -> Color {
    h(match (dark, estimated) {
        (true, false) => "#25282c",
        (false, false) => "#535558",
        (true, true) => "#9b9da1",
        (false, true) => "#b9bbbe",
    })
}

/// Inset a stroke by half its width, measured as a fraction of the ribbon width.
fn inner_edge(edge: &[[f32; 2]], opposite: &[[f32; 2]], inset: f32) -> Vec<[f32; 2]> {
    edge.iter()
        .zip(opposite)
        .map(|(a, b)| [a[0] + (b[0] - a[0]) * inset, a[1] + (b[1] - a[1]) * inset])
        .collect()
}

fn shade(c: Color, light: f64) -> Color {
    // 0.65 ambient (hemisphere + environment) plus the key light, as a mix toward white/black.
    let k = (0.65 + 0.55 * light as f32).clamp(0.0, 1.25);
    if k >= 1.0 {
        c.mix(Color::WHITE.alpha(c.a), (k - 1.0) * 1.2)
    } else {
        c.mix(Color::BLACK.alpha(c.a), (1.0 - k) * 0.9)
    }
}

/// Screen-space pick geometry for one frame.
#[derive(Clone, Debug, Default)]
pub struct Picks {
    /// (part, projected centre polyline, half width in px, selectable).
    pub ribbons: Vec<(String, Vec<[f32; 2]>, f32)>,
    /// (part, visible face polygons).
    pub blocks: Vec<(String, Vec<Vec<[f32; 2]>>)>,
    /// Each ribbon's screen bounding box (min x, min y, max x, max y), same order as `ribbons`.
    pub boxes: Vec<[f32; 4]>,
}

impl Picks {
    /// Fills `boxes` from the ribbons' projected centre lines.
    pub fn with_boxes(mut self) -> Picks {
        self.boxes = self
            .ribbons
            .iter()
            .map(|(_, pts, _)| {
                pts.iter()
                    .fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, p| {
                        [
                            b[0].min(p[0]),
                            b[1].min(p[1]),
                            b[2].max(p[0]),
                            b[3].max(p[1]),
                        ]
                    })
            })
            .collect();
        self
    }
}

fn dist_seg(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (x, y) = (a[0] + t * dx - p[0], a[1] + t * dy - p[1]);
    (x * x + y * y).sqrt()
}

pub fn dist_polyline(p: [f32; 2], pts: &[[f32; 2]]) -> f32 {
    pts.windows(2)
        .map(|w| dist_seg(p, w[0], w[1]))
        .fold(f32::INFINITY, f32::min)
}

fn inside(p: [f32; 2], poly: &[[f32; 2]]) -> bool {
    let mut c = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + n - 1) % n]);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            c = !c;
        }
    }
    c
}

impl Picks {
    /// Coins first, then the ribbon the point is most deeply inside.
    pub fn pick(&self, p: [f32; 2]) -> Option<String> {
        for (part, faces) in self.blocks.iter().rev() {
            if faces.iter().any(|f| inside(p, f)) {
                return Some(part.clone());
            }
        }
        let mut best: Option<(f32, &String)> = None;
        for (i, (part, pts, half)) in self.ribbons.iter().enumerate() {
            let limit = half.max(6.0);
            // Skip ribbons whose box (grown by the reach) misses the point.
            if let Some(b) = self.boxes.get(i)
                && (p[0] < b[0] - limit
                    || p[0] > b[2] + limit
                    || p[1] < b[1] - limit
                    || p[1] > b[3] + limit)
            {
                continue;
            }
            let d = dist_polyline(p, pts);
            if d <= limit {
                let depth = d / limit;
                if best.is_none_or(|(b, _)| depth < b) {
                    best = Some((depth, part));
                }
            }
        }
        best.map(|(_, p)| p.clone())
    }
}

/// The edge points of a ribbon: left and right offsets of the centre line in the xy plane.
fn edges(pts: &[[f64; 2]], half: f64) -> (Vec<[f64; 2]>, Vec<[f64; 2]>) {
    let n = pts.len();
    let mut l = Vec::with_capacity(n);
    let mut r = Vec::with_capacity(n);
    for i in 0..n {
        let a = pts[i.saturating_sub(1)];
        let b = pts[(i + 1).min(n - 1)];
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = (dx * dx + dy * dy).sqrt().max(1e-9);
        let (nx, ny) = (-dy / len, dx / len);
        l.push([pts[i][0] + nx * half, pts[i][1] + ny * half]);
        r.push([pts[i][0] - nx * half, pts[i][1] - ny * half]);
    }
    (l, r)
}

/// The rounded-rectangle loop of the collar in the yz plane (x = 0).
fn collar_loop(half_h: f64, half_d: f64, corner: f64) -> Vec<[f64; 3]> {
    let (cy, cz) = (half_h - corner, half_d - corner);
    let mut pts = Vec::new();
    for (k, (oy, oz)) in [(cy, cz), (-cy, cz), (-cy, -cz), (cy, -cz)]
        .into_iter()
        .enumerate()
    {
        for s in 0..=8 {
            let a = ((k * 90) as f64 + s as f64 * 90.0 / 8.0).to_radians();
            pts.push([0.0, oy + corner * a.cos(), oz + corner * a.sin()]);
        }
    }
    pts
}

/// The collar's front or back half as tube strokes with a lighter core.
fn collar_half(
    mut shape: Shape,
    projected: &[([f32; 2], f64)],
    front: bool,
    tube: f32,
    c: Color,
    core: Color,
) -> Shape {
    let mut run: Vec<[f32; 2]> = Vec::new();
    let flush = |shape: Shape, run: &mut Vec<[f32; 2]>| -> Shape {
        if run.len() < 2 {
            run.clear();
            return shape;
        }
        let pts = std::mem::take(run);
        shape
            .stroke_with(pts.clone(), false, tube, LineCap::Round, c)
            .stroke_with(pts, false, (tube * 0.35).max(1.0), LineCap::Round, core)
    };
    for i in 0..=projected.len() {
        let (p, z) = projected[i % projected.len()];
        if (z >= 0.0) == front {
            run.push(p);
        } else {
            shape = flush(shape, &mut run);
        }
    }
    flush(shape, &mut run)
}

/// Every other point, keeping both ends.
fn decimate(pts: &[[f32; 2]]) -> impl DoubleEndedIterator<Item = [f32; 2]> + '_ {
    let n = pts.len();
    pts.iter()
        .enumerate()
        .filter(move |(i, _)| i % 2 == 0 || *i + 1 == n)
        .map(|(_, p)| *p)
}

pub struct Draw<'a> {
    pub scene: &'a Scene,
    pub cam: Cam,
    pub dark: bool,
    pub highlight: Option<&'a str>,
}

/// The frame's pick geometry alone (the GPU view draws the scene itself): ribbon centre lines
/// and the visible faces of each coin, projected through the same camera.
pub fn picks(sc: &Scene, cam: Cam) -> Picks {
    let mut picks = Picks::default();
    for r in &sc.ribbons {
        let centre: Vec<[f32; 2]> = r
            .points
            .iter()
            .map(|p| cam.project([p[0], p[1], 0.0]).0)
            .collect();
        picks
            .ribbons
            .push((r.part.clone(), centre, (r.thickness * cam.ppu) as f32 / 2.0));
    }
    for b in &sc.blocks {
        let (hx, hy, hz) = (BLOCK_W / 2.0, b.h / 2.0, block_depth(b.h) / 2.0);
        let v = |sx: f64, sy: f64, sz: f64| [b.x + sx * hx, b.y + sy * hy, sz * hz];
        let quads: [([f64; 3], [[f64; 3]; 4]); 6] = [
            (
                [0.0, 0.0, 1.0],
                [
                    v(-1.0, -1.0, 1.0),
                    v(1.0, -1.0, 1.0),
                    v(1.0, 1.0, 1.0),
                    v(-1.0, 1.0, 1.0),
                ],
            ),
            (
                [0.0, 0.0, -1.0],
                [
                    v(-1.0, -1.0, -1.0),
                    v(-1.0, 1.0, -1.0),
                    v(1.0, 1.0, -1.0),
                    v(1.0, -1.0, -1.0),
                ],
            ),
            (
                [0.0, 1.0, 0.0],
                [
                    v(-1.0, 1.0, -1.0),
                    v(-1.0, 1.0, 1.0),
                    v(1.0, 1.0, 1.0),
                    v(1.0, 1.0, -1.0),
                ],
            ),
            (
                [0.0, -1.0, 0.0],
                [
                    v(-1.0, -1.0, -1.0),
                    v(1.0, -1.0, -1.0),
                    v(1.0, -1.0, 1.0),
                    v(-1.0, -1.0, 1.0),
                ],
            ),
            (
                [1.0, 0.0, 0.0],
                [
                    v(1.0, -1.0, -1.0),
                    v(1.0, 1.0, -1.0),
                    v(1.0, 1.0, 1.0),
                    v(1.0, -1.0, 1.0),
                ],
            ),
            (
                [-1.0, 0.0, 0.0],
                [
                    v(-1.0, -1.0, -1.0),
                    v(-1.0, -1.0, 1.0),
                    v(-1.0, 1.0, 1.0),
                    v(-1.0, 1.0, -1.0),
                ],
            ),
        ];
        let visible = quads
            .iter()
            .filter(|(n, _)| cam.normal_z(*n) > 0.0)
            .map(|(_, q)| q.iter().map(|p| cam.project(*p).0).collect())
            .collect();
        picks.blocks.push((b.part.clone(), visible));
    }
    picks.with_boxes()
}

impl Draw<'_> {
    /// The whole scene as one shape, plus the frame's pick geometry.
    pub fn render(&self) -> (Shape, Picks) {
        let sc = self.scene;
        let cam = self.cam;
        let mut shape = Shape::new();
        let mut picks = Picks::default();
        let ppu = cam.ppu;

        // Collar: back half first.
        let half_d = 0.035 + RIBBON_DEPTH;
        let corner = 0.9 * half_d.min(sc.collar_half);
        let collar = collar_loop(sc.collar_half, half_d, corner);
        let tube = (2.0 * 0.05 * ppu).max(2.0) as f32;
        let (collar_c, collar_core) = if self.dark {
            (
                h("#ededed").mix(h("#363738"), 0.4).alpha(0.55),
                h("#e7e7e7").alpha(0.55),
            )
        } else {
            (h("#f3f7fc").alpha(0.9), h("#7c7d7e").alpha(0.7))
        };
        // Split at the ribbon plane. Camera pitch can put the ends of the same
        // straight section on opposite sides of the scene centre in view space.
        let normal_z = cam.normal_z([0.0, 0.0, 1.0]);
        let projected: Vec<_> = collar
            .iter()
            .map(|p| (cam.project(*p).0, p[2] * normal_z))
            .collect();
        shape = collar_half(shape, &projected, false, tube, collar_c, collar_core);

        // Ribbons: painter-sort the visible faces.
        let d = RIBBON_DEPTH / 2.0;
        let face_z = if normal_z >= 0.0 { d } else { -d };
        let rim = h("#dce4ef");
        let depths: Vec<f64> = sc
            .ribbons
            .iter()
            .map(|r| {
                r.points
                    .iter()
                    .step_by(4)
                    .map(|p| cam.rot.apply([p[0], p[1], 0.0])[2])
                    .sum::<f64>()
            })
            .collect();
        let mut order: Vec<usize> = (0..sc.ribbons.len()).collect();
        order.sort_by(|&a, &b| depths[a].total_cmp(&depths[b]));
        for &i in &order {
            let r = &sc.ribbons[i];
            let (l, rr) = edges(&r.points, r.thickness / 2.0);
            let proj = |pts: &[[f64; 2]], z: f64| {
                pts.iter()
                    .map(|p| cam.project([p[0], p[1], z]).0)
                    .collect::<Vec<_>>()
            };
            let (lf, rf) = (proj(&l, face_z), proj(&rr, face_z));
            // Keep every sample for the strokes and decimate the fill for ear clipping.
            let outline = |a: &[[f32; 2]], b: &[[f32; 2]]| {
                decimate(a).chain(decimate(b).rev()).collect::<Vec<_>>()
            };
            let px = (r.thickness * ppu) as f32;
            let face = outline(&lf, &rf);
            if r.fee {
                let gold = if self.dark {
                    h("#ffd466")
                } else {
                    h("#f59e0b")
                };
                shape = shape.fill(face, gold.alpha(if r.estimated { 0.55 } else { 0.88 }));
            } else if px < 3.0 || r.thickness < EDGED || r.points.len() <= 2 {
                // Skip edge strokes on hairlines and large fans even when maximized.
                let ink = if r.estimated {
                    h("#acadb0")
                } else if self.dark {
                    h("#76777a")
                } else {
                    h("#555658")
                };
                shape = shape.fill(face, ink);
            } else {
                // A flat face avoids the visible steps of CPU gradient tessellation.
                shape = shape.fill(face, ribbon_face(self.dark, r.estimated));
                // Both paths start at the coin. The upper edge swaps sides at the collar.
                let (top, bottom) = if lf[0][1] <= rf[0][1] {
                    (lf, rf)
                } else {
                    (rf, lf)
                };
                let width = (px * 0.055).clamp(0.65, 2.2);
                let strength = if self.dark { 1.0 } else { 0.55 };
                if px >= 10.0 {
                    for (edge, opposite, inset, opacity) in [
                        (&top, &bottom, 0.11, 0.045),
                        (&top, &bottom, 0.05, 0.115),
                        (&bottom, &top, 0.05, 0.065),
                    ] {
                        shape = shape.stroke_with(
                            inner_edge(edge, opposite, inset),
                            false,
                            px * inset * 2.0,
                            LineCap::Butt,
                            rim.alpha(opacity * strength),
                        );
                    }
                }
                shape = shape
                    .stroke_with(top, false, width, LineCap::Butt, rim.alpha(0.70 * strength))
                    .stroke_with(
                        bottom,
                        false,
                        width,
                        LineCap::Butt,
                        rim.alpha(0.32 * strength),
                    );
            }
            if self.highlight == Some(r.part.as_str()) {
                let sleeve = if r.fee {
                    if self.dark {
                        h("#fcd34d")
                    } else {
                        h("#f59e0b")
                    }
                } else if self.dark {
                    h("#fdfbf8")
                } else {
                    h("#333436")
                };
                let (sl, sr) = edges(&r.points, r.thickness / 2.0 + 0.0175);
                let (slf, srf) = (proj(&sl, face_z + 0.0175), proj(&sr, face_z + 0.0175));
                shape = shape.fill(outline(&slf, &srf), sleeve.alpha(0.42));
            }
            let centre: Vec<[f32; 2]> = r
                .points
                .iter()
                .map(|p| cam.project([p[0], p[1], 0.0]).0)
                .collect();
            picks.ribbons.push((r.part.clone(), centre, px / 2.0));
        }

        // Coins: visible faces of each box, nearest faces last.
        let satin = |owned: bool, hover: bool| match (owned, hover) {
            (true, false) => h(OWN),
            (false, false) => h(OTHER),
            (true, true) => h("#ffb85d"),
            (false, true) => h("#bcbdbf"),
        };
        let mut faces: Vec<(f64, Vec<[f32; 2]>, Color, usize)> = Vec::new();
        for (bi, b) in sc.blocks.iter().enumerate() {
            let (hx, hy, hz) = (BLOCK_W / 2.0, b.h / 2.0, block_depth(b.h) / 2.0);
            let c = satin(b.owned, self.highlight == Some(b.part.as_str()));
            let v = |sx: f64, sy: f64, sz: f64| [b.x + sx * hx, b.y + sy * hy, sz * hz];
            let quads: [([f64; 3], [[f64; 3]; 4]); 6] = [
                (
                    [0.0, 0.0, 1.0],
                    [
                        v(-1.0, -1.0, 1.0),
                        v(1.0, -1.0, 1.0),
                        v(1.0, 1.0, 1.0),
                        v(-1.0, 1.0, 1.0),
                    ],
                ),
                (
                    [0.0, 0.0, -1.0],
                    [
                        v(-1.0, -1.0, -1.0),
                        v(-1.0, 1.0, -1.0),
                        v(1.0, 1.0, -1.0),
                        v(1.0, -1.0, -1.0),
                    ],
                ),
                (
                    [0.0, 1.0, 0.0],
                    [
                        v(-1.0, 1.0, -1.0),
                        v(-1.0, 1.0, 1.0),
                        v(1.0, 1.0, 1.0),
                        v(1.0, 1.0, -1.0),
                    ],
                ),
                (
                    [0.0, -1.0, 0.0],
                    [
                        v(-1.0, -1.0, -1.0),
                        v(1.0, -1.0, -1.0),
                        v(1.0, -1.0, 1.0),
                        v(-1.0, -1.0, 1.0),
                    ],
                ),
                (
                    [1.0, 0.0, 0.0],
                    [
                        v(1.0, -1.0, -1.0),
                        v(1.0, 1.0, -1.0),
                        v(1.0, 1.0, 1.0),
                        v(1.0, -1.0, 1.0),
                    ],
                ),
                (
                    [-1.0, 0.0, 0.0],
                    [
                        v(-1.0, -1.0, -1.0),
                        v(-1.0, -1.0, 1.0),
                        v(-1.0, 1.0, 1.0),
                        v(-1.0, 1.0, -1.0),
                    ],
                ),
            ];
            let mut visible = Vec::new();
            for (n, q) in quads {
                if cam.normal_z(n) <= 0.0 {
                    continue;
                }
                let pts: Vec<[f32; 2]> = q.iter().map(|p| cam.project(*p).0).collect();
                let depth = q.iter().map(|p| cam.rot.apply(*p)[2]).sum::<f64>() / 4.0;
                faces.push((depth, pts.clone(), shade(c, cam.light(n)), bi));
                visible.push(pts);
            }
            picks.blocks.push((b.part.clone(), visible));
        }
        faces.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, pts, c, _) in faces {
            let outline = pts.clone();
            shape = shape.fill(pts, c).stroke_with(
                outline,
                true,
                0.75,
                LineCap::Butt,
                c.mix(Color::BLACK, 0.25),
            );
        }

        shape = collar_half(shape, &projected, true, tube, collar_c, collar_core);
        (shape, picks.with_boxes())
    }
}

#[test]
fn compact_and_expanded_coin_hits_match_the_cpu_and_gpu_ribbons() {
    let payload = std::rc::Rc::new(
        Payload::parse(&serde_json::json!({
            "inputs": [{"id":"a", "valueSats":100}, {"id":"b", "valueSats":200}],
            "outputs": [{"id":"c", "valueSats":200}, {"id":"d", "valueSats":100}]
        }))
        .unwrap(),
    );
    for hide in [false, true] {
        let scene = layout_cached(&payload, hide);
        assert_eq!(scene.blocks.len(), 4);
        for (w, h) in [(400., 190.), (1350., 560.)] {
            let cam = Cam::new(scene.frame(), REST.0, REST.1, w, h);
            let gpu = picks(&scene, cam);
            let (_, cpu) = Draw {
                scene: &scene,
                cam,
                dark: true,
                highlight: None,
            }
            .render();
            for block in &scene.blocks {
                let ribbon = scene.ribbons.iter().find(|r| r.part == block.part).unwrap();
                let [x, y] = ribbon.points[ribbon.points.len() / 4];
                for point in [[block.x, block.y, 0.], [x, y, 0.]] {
                    let hit = cam.project(point).0;
                    assert!((0.0..w).contains(&hit[0]) && (0.0..h).contains(&hit[1]));
                    assert_eq!(gpu.pick(hit).as_ref(), Some(&block.part));
                    assert_eq!(cpu.pick(hit).as_ref(), Some(&block.part));
                }
            }
        }
    }
}

#[test]
fn both_sides_catch_more_light_on_the_upper_edge() {
    use rune::shape::Op;

    // One straight ribbon each way, with opposite winding at the collar.
    let payload = Payload::parse(&serde_json::json!({
        "inputs": [{"id":"a", "valueSats":100}],
        "outputs": [{"id":"b", "valueSats":100}]
    }))
    .unwrap();
    let scene = layout(&payload, false);
    let cam = Cam::new(scene.frame(), REST.0, REST.1, 900.0, 360.0);
    let [cx, cy] = cam.project([0.0, 0.0, RIBBON_DEPTH / 2.0]).0;
    for dark in [false, true] {
        let (shape, _) = Draw {
            scene: &scene,
            cam,
            dark,
            highlight: None,
        }
        .render();
        let mut edges = [[0.0_f32; 2]; 2];
        for op in shape.ops {
            if let Op::Stroke {
                points,
                color,
                closed: false,
                cap: LineCap::Butt,
                ..
            } = op
            {
                // The camera tilts the two coins to different heights. Compare
                // edge heights at the shared collar, where the centres meet.
                let output = points[0][0] > cx;
                let lower = points.last().unwrap()[1] > cy;
                let peak = &mut edges[usize::from(output)][usize::from(lower)];
                *peak = peak.max(color.a);
            }
        }
        for [upper, lower] in edges {
            assert!(upper > lower && lower > 0.0);
        }
    }
}
