//! `InvestigationGraph` over `EvidenceGraph` (components/evidence-graph): the layered graph of
//! transactions and outputs under a pan/zoom camera, its zoom/fit/focus controls, the minimap
//! and the help line.
//!
//! Edges and rings share the node camera. Controls live outside its viewport.

use rune::{Color, Cx, El, Key, LineCap, Shape, Tx, canvas, col, el, row, text};

use super::kit::ca;
use super::model::{self, AResult, Camera, Edge, Node, Pos, Sel};
use super::st;
use crate::app::App;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{self, Size, Variant};

#[derive(Default, Clone, Copy, Debug)]
enum View {
    #[default]
    Initial,
    Fit,
    Manual(Camera),
}

#[derive(Default, Clone, Debug)]
pub struct GraphState {
    view: View,
    vp: Option<[f32; 2]>,
    drag_from: Option<(View, Option<Sel>)>,
}

pub const HEIGHT: f32 = 520.0;
const TOOLBAR: f32 = 60.;
const READABLE: f32 = 0.68;
const KEY: &str = "ca-graph";

fn viewport(app: &App) -> [f32; 2] {
    app.provenance
        .chain
        .graph
        .vp
        .unwrap_or([800., HEIGHT - TOOLBAR])
}

impl GraphState {
    // Rune cancels a held drag if its owner disappears. Keep just that
    // button mounted after it crosses the clip, until release or cancel.
    fn held(&self, id: &str, edge: bool) -> bool {
        matches!(&self.drag_from, Some((_, Some(owner))) if owner.edge == edge && owner.id == id)
    }

    // Use the same transform for layout, drawing and input. Fit is a mode:
    // opening an inspector or resizing the window must fit the new viewport.
    fn camera(&self, r: &AResult, sel: Option<&Sel>, vp: [f32; 2]) -> Camera {
        match self.view {
            View::Manual(cam) => {
                if let Some(prev) = self.vp
                    && prev != vp
                {
                    let p = model::selection_position(&r.layout, &r.edges, sel);
                    return model::resize_camera(cam, prev, vp, p).bounded(&r.layout, vp);
                }
                cam
            }
            View::Fit => model::fit_camera(&r.layout, vp),
            View::Initial => {
                let fit = model::fit_camera(&r.layout, vp);
                if fit.scale < READABLE
                    && let Some(target) =
                        sel.cloned().or_else(|| r.subject_node_id().map(Sel::node))
                    && let Some(p) = model::selection_position(&r.layout, &r.edges, Some(&target))
                {
                    return context_camera(r, &target, p, vp);
                }
                fit
            }
        }
    }
}

/// When the whole graph would be unreadable, try the directly connected
/// cards together before falling back to the selected card alone.
fn context_camera(r: &AResult, target: &Sel, p: Pos, vp: [f32; 2]) -> Camera {
    let (mut lo, mut hi) = (p, p);
    for edge in r.edges.iter().filter(|e| connected(e, target)) {
        for id in [&edge.source, &edge.target] {
            if let Some(q) = r.layout.positions.get(id) {
                lo.x = lo.x.min(q.x);
                lo.y = lo.y.min(q.y);
                hi.x = hi.x.max(q.x);
                hi.y = hi.y.max(q.y);
            }
        }
    }
    let scale = ((vp[0] - 24.) / (hi.x - lo.x + 210.))
        .min((vp[1] - 24.) / (hi.y - lo.y + 70.))
        .min(1.);
    if scale < READABLE {
        return model::focus_camera(p, vp);
    }
    Camera::centered(
        Pos {
            x: (lo.x + hi.x) / 2.,
            y: (lo.y + hi.y) / 2.,
        },
        scale,
        vp,
    )
}

fn connected(e: &Edge, sel: &Sel) -> bool {
    if sel.edge {
        sel.id == e.id
    } else {
        sel.id == e.source || sel.id == e.target
    }
}

fn camera(app: &App) -> Option<Camera> {
    let s = &app.provenance.chain;
    Some(
        s.graph
            .camera(s.result.as_ref()?, s.sel.as_ref(), viewport(app)),
    )
}

pub fn on_select(app: &mut App, sel: &Sel) {
    let Some(cam) = camera(app) else { return };
    let s = &app.provenance.chain;
    let Some(r) = &s.result else { return };
    let vp = viewport(app);
    if let Some(p) = model::selection_position(&r.layout, &r.edges, Some(sel)) {
        if !matches!(s.graph.view, View::Manual(_)) || cam.scale < READABLE {
            // Recompute for the actual width after the inspector opens.
            st(app).graph.view = View::Initial;
        } else if !model::selection_in_view(p, cam, vp) {
            set_cam(
                app,
                Camera::centered(p, cam.scale.min(((vp[0] - 24.) / 210.).max(0.025)), vp),
            );
        }
    }
}

fn set_cam(app: &mut App, c: Camera) {
    let vp = viewport(app);
    let s = st(app);
    if let Some(r) = &s.result {
        s.graph.view = View::Manual(c.bounded(&r.layout, vp));
    }
}

fn zoom(app: &mut App, factor: f32, point: Option<Pos>) {
    if factor == 1. || !factor.is_finite() {
        return;
    }
    let Some(c) = camera(app) else { return };
    let Some(r) = &app.provenance.chain.result else {
        return;
    };
    let vp = viewport(app);
    let next = c.zoom(factor, point, &r.layout, vp);
    // A zoom stopped by the limits must leave automatic fitting active.
    if next != c {
        set_cam(app, next);
    }
}

fn fit(app: &mut App) {
    st(app).graph.view = View::Fit;
}

fn focus(app: &mut App) {
    let s = &app.provenance.chain;
    let Some(p) = s
        .result
        .as_ref()
        .and_then(|r| r.focus_position(s.sel.as_ref()))
    else {
        return;
    };
    set_cam(app, model::focus_camera(p, viewport(app)));
}

fn pan(app: &mut App, dx: f32, dy: f32) {
    if (dx != 0. || dy != 0.)
        && let Some(c) = camera(app)
    {
        set_cam(
            app,
            Camera {
                x: c.x + dx,
                y: c.y + dy,
                ..c
            },
        );
    }
}

/// A press can start anywhere, including over a node or edge button. Rune
/// suppresses the button's activation once the pointer has dragged.
fn drag_graph(a: &mut App, d: &mut rune::Drag, owner: Option<&Sel>) {
    let s = st(a);
    if d.phase == rune::Phase::Down {
        s.graph.drag_from = Some((s.graph.view, owner.cloned()));
        return;
    }
    let Some((from, _)) = s.graph.drag_from else {
        return;
    };
    if d.phase == rune::Phase::Up {
        s.graph.drag_from = None;
    }
    if d.cancelled() {
        s.graph.view = from;
        return;
    }
    // Match Rune's within_drag_slop_of for mouse/pen and touch.
    let moved = if d.touch() {
        d.dx.hypot(d.dy) > 8.
    } else {
        d.dx.abs().max(d.dy.abs()) > 4.
    };
    if moved {
        d.data = 1.;
    }
    if d.data != 0. {
        s.graph.view = from;
        pan(a, d.dx, d.dy);
    }
}

fn graph_button(el: El, target: Sel, visible: bool) -> El {
    let owner = target.clone();
    let el = if visible { el } else { el.a11y_hidden() };
    el.role("button")
        .focusable(visible)
        .cursor(rune::Cursor::Pointer)
        .on_drag(move |a: &mut App, d: &mut rune::Drag, _: &mut Tx| drag_graph(a, d, Some(&owner)))
        .on_press(move |a: &mut App| super::select(a, target.clone()))
}

/// `edgeColor` of an appearance.
fn edge_color(tk: &Tk, appearance: &str) -> Color {
    match appearance {
        "danger" => tk.destructive,
        "muted" => ca::muted(),
        "warning" => ca::hypothesis(),
        "secondary" => ca::custody(),
        _ => ca::physical(),
    }
}

/// An edge's appearance and dash (`InvestigationGraph`).
fn edge_style(e: &Edge) -> (&'static str, Option<(f32, f32)>) {
    let status = e.status.as_deref().unwrap_or("");
    let appearance = match (status, e.kind.as_str()) {
        ("conflicting", _) => "danger",
        ("stale", _) => "muted",
        (_, "hypothesis") => "warning",
        (_, "custody") => "secondary",
        _ => "default",
    };
    let dash = if status == "stale" || status == "conflicting" {
        Some((2.0, 5.0))
    } else {
        match e.kind.as_str() {
            "custody" => Some((9.0, 3.0)),
            "hypothesis" => Some((5.0, 5.0)),
            _ => None,
        }
    };
    (appearance, dash)
}

/// The edge's cubic in layout units (`M a+96 C a+165, b-165, b-100`), flattened.
fn edge_points(a: Pos, b: Pos) -> Vec<[f32; 2]> {
    let p0 = [a.x + 96.0, a.y];
    let c1 = [a.x + 165.0, a.y];
    let c2 = [b.x - 165.0, b.y];
    let p1 = [b.x - 100.0, b.y];
    (0..=20)
        .map(|i| {
            let t = i as f32 / 20.0;
            let u = 1.0 - t;
            let f = |k: usize| {
                u * u * u * p0[k]
                    + 3.0 * u * u * t * c1[k]
                    + 3.0 * u * t * t * c2[k]
                    + t * t * t * p1[k]
            };
            [f(0), f(1)]
        })
        .collect()
}

fn to_screen(p: [f32; 2], c: Camera) -> [f32; 2] {
    [p[0] * c.scale + c.x, p[1] * c.scale + c.y]
}

/// Splits a polyline into dashes of `on`/`off` points.
fn dashed(points: &[[f32; 2]], on: f32, off: f32) -> Vec<Vec<[f32; 2]>> {
    let mut out = vec![];
    let mut cur: Vec<[f32; 2]> = vec![];
    let mut drawing = true;
    let mut left = on;
    for w in points.windows(2) {
        let (mut a, b) = (w[0], w[1]);
        let mut seg = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        while seg > 0.0 {
            let step = seg.min(left);
            let t = step / seg;
            let p = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
            if drawing {
                if cur.is_empty() {
                    cur.push(a);
                }
                cur.push(p);
            }
            seg -= step;
            left -= step;
            a = p;
            if left <= 1e-4 {
                if drawing && cur.len() > 1 {
                    out.push(std::mem::take(&mut cur));
                }
                cur.clear();
                drawing = !drawing;
                left = if drawing { on } else { off };
            }
        }
    }
    if drawing && cur.len() > 1 {
        out.push(cur);
    }
    out
}

fn dist_to_polyline(p: [f32; 2], pts: &[[f32; 2]]) -> f32 {
    pts.windows(2)
        .map(|w| {
            let (a, b) = (w[0], w[1]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len = dx * dx + dy * dy;
            let t = if len > 0.0 {
                (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (x, y) = (a[0] + dx * t - p[0], a[1] + dy * t - p[1]);
            (x * x + y * y).sqrt()
        })
        .fold(f32::MAX, f32::min)
}

/// The edge under a click at `p` (viewport points), within the 15-unit hit stroke.
fn pick_edge(app: &App, p: [f32; 2]) -> Option<String> {
    let s = &app.provenance.chain;
    let r = s.result.as_ref()?;
    let c = camera(app)?;
    let mut best: Option<(f32, String)> = None;
    for e in &r.edges {
        let (Some(a), Some(b)) = (
            r.layout.positions.get(&e.source),
            r.layout.positions.get(&e.target),
        ) else {
            continue;
        };
        let pts: Vec<[f32; 2]> = edge_points(*a, *b)
            .into_iter()
            .map(|q| to_screen(q, c))
            .collect();
        let d = dist_to_polyline(p, &pts);
        if d <= (7.5 * c.scale).max(3.0) && best.as_ref().is_none_or(|(bd, _)| d < *bd) {
            best = Some((d, e.id.clone()));
        }
    }
    best.map(|(_, id)| id)
}

fn circle(cx: f32, cy: f32, r: f32, n: usize) -> Vec<[f32; 2]> {
    (0..n)
        .map(|i| {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            [cx + r * a.cos(), cy + r * a.sin()]
        })
        .collect()
}

/// The rounded rectangle's outline as points (for dashing).
fn rect_outline(x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<[f32; 2]> {
    let r = r.min(w / 2.0).min(h / 2.0);
    let mut pts = vec![];
    let corners = [
        (x + w - r, y + r, -90.0f32),
        (x + w - r, y + h - r, 0.0),
        (x + r, y + h - r, 90.0),
        (x + r, y + r, 180.0),
    ];
    for (cx, cy, start) in corners {
        for i in 0..=6 {
            let a = (start + i as f32 * 15.0).to_radians();
            pts.push([cx + r * a.cos(), cy + r * a.sin()]);
        }
    }
    pts.push(pts[0]);
    pts
}

/// The graph container: canvas, nodes, controls, minimap and help.
pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk) -> El {
    let s = &app.provenance.chain;
    let Some(r) = s.result.clone() else {
        return el();
    };
    let w = cx
        .layout_size(KEY)
        .map(|[w, _]| w)
        .filter(|w| *w > 0.0)
        .unwrap_or_else(|| viewport(app)[0]);
    let h = HEIGHT - TOOLBAR;
    let vp = [w, h];
    let c = s.graph.camera(&r, s.sel.as_ref(), vp);
    let hide = app.prefs.hide_sensitive();
    let highlighted: std::collections::HashSet<&str> =
        s.highlighted.iter().map(String::as_str).collect();
    let subject = r.subject_node_id();
    let fg = tk.fg;
    let bg = tk.background.mix(tk.muted, 0.15);

    // The dot grid (screen space, 24 apart).
    let mut shape = Shape::new();
    let grid = fg.alpha(0.13);
    let mut y = 1.0;
    while y < h {
        let mut x = 1.0;
        while x < w {
            shape = shape.fill(circle(x, y, 0.7, 6), grid);
            x += 24.0;
        }
        y += 24.0;
    }
    // Edges.
    let margin = 300.0 * c.scale.max(0.2);
    let mut neighbors = std::collections::HashSet::new();
    for e in &r.edges {
        let connected = s.sel.as_ref().is_some_and(|sel| connected(e, sel));
        if connected {
            neighbors.insert(e.source.as_str());
            neighbors.insert(e.target.as_str());
        }
        let (Some(a), Some(b)) = (
            r.layout.positions.get(&e.source),
            r.layout.positions.get(&e.target),
        ) else {
            continue;
        };
        let (sa, sb) = (to_screen([a.x, a.y], c), to_screen([b.x, b.y], c));
        if (sa[0].max(sb[0]) < -margin)
            || (sa[0].min(sb[0]) > w + margin)
            || (sa[1].max(sb[1]) < -margin)
            || (sa[1].min(sb[1]) > h + margin)
        {
            continue;
        }
        let (appearance, dash) = edge_style(e);
        let active = connected
            || (highlighted.contains(e.source.as_str()) && highlighted.contains(e.target.as_str()));
        let impaired = appearance == "muted" || appearance == "danger";
        let color = edge_color(tk, appearance).alpha(if active {
            1.0
        } else if s.sel.is_some() && !impaired {
            0.18
        } else if impaired {
            0.7
        } else {
            0.5
        });
        let width = if active {
            (3.0 * c.scale).max(1.75)
        } else {
            (1.5 * c.scale).max(0.7)
        };
        let pts: Vec<[f32; 2]> = edge_points(*a, *b)
            .into_iter()
            .map(|q| to_screen(q, c))
            .collect();
        match dash {
            None => {
                shape = shape.stroke_with(pts.clone(), false, width.max(0.3), LineCap::Butt, color)
            }
            Some((on, off)) => {
                for d in dashed(&pts, on * c.scale.max(0.5), off * c.scale.max(0.5)) {
                    shape = shape.stroke_with(d, false, width.max(0.3), LineCap::Butt, color);
                }
            }
        }
        // The arrow marker (5 × stroke width, oriented along the curve's end).
        let n = pts.len();
        let (end, prev) = (pts[n - 1], pts[n - 2]);
        let (dx, dy) = (end[0] - prev[0], end[1] - prev[1]);
        let len = (dx * dx + dy * dy).sqrt().max(1e-3);
        let (ux, uy) = (dx / len, dy / len);
        let size = 5.0 * width.max(0.3);
        let tip = [end[0] + ux * size * 0.1, end[1] + uy * size * 0.1];
        let base = [tip[0] - ux * size * 0.9, tip[1] - uy * size * 0.9];
        let half = size * 0.4;
        shape = shape.fill(
            vec![
                tip,
                [base[0] - uy * half, base[1] + ux * half],
                [base[0] + uy * half, base[1] - ux * half],
            ],
            color,
        );
    }
    // Node bodies are elements; dashed rings (the subject, missing/stale evidence) are drawn here.
    let in_view = |p: Pos| model::node_in_view(p, c, vp);
    for n in &r.nodes {
        let Some(p) = r
            .layout
            .positions
            .get(&n.id)
            .copied()
            .filter(|p| in_view(*p))
        else {
            continue;
        };
        let capsule = n.kind == "output";
        let [x, y] = to_screen([p.x, p.y], c);
        if subject.as_deref() == Some(n.id.as_str()) {
            let outline = rect_outline(
                x - 105.0 * c.scale,
                y - 35.0 * c.scale,
                210.0 * c.scale,
                70.0 * c.scale,
                (if capsule { 32.0 } else { 12.0 }) * c.scale,
            );
            for d in dashed(&outline, 3.0 * c.scale, 3.0 * c.scale) {
                shape = shape.stroke_with(d, false, 1.5 * c.scale, LineCap::Butt, ca::owned());
            }
        }
        let status = n.status.as_deref().unwrap_or("");
        if matches!(status, "missing" | "stale" | "conflicting") {
            let ink = if status == "missing" {
                fg.alpha(0.18)
            } else {
                ca::hypothesis()
            };
            let outline = rect_outline(
                x - 102.0 * c.scale,
                y - 32.0 * c.scale,
                204.0 * c.scale,
                64.0 * c.scale,
                (if capsule { 26.0 } else { 8.0 }) * c.scale,
            );
            for d in dashed(&outline, 4.0 * c.scale, 3.0 * c.scale) {
                shape = shape.stroke_with(d, false, c.scale.max(0.5), LineCap::Butt, ink);
            }
        }
    }
    let mut container = el()
        .key(KEY)
        .w_full()
        .h(h)
        .fill(bg)
        .clip_rounded(0.0)
        .role("group")
        .label(t("chainAnalysis:graph.label"))
        .help(t("chainAnalysis:graph.help"))
        .focusable(true)
        .on_layout(|a: &mut App, rect: [f32; 4]| {
            let next = [rect[2], rect[3]];
            let s = st(a);
            if next[0] <= 0. || next[1] <= 0. || s.graph.vp == Some(next) {
                return;
            }
            if matches!(s.graph.view, View::Manual(_))
                && let Some(r) = &s.result
            {
                s.graph.view = View::Manual(s.graph.camera(r, s.sel.as_ref(), next));
            }
            s.graph.drag_from = None;
            s.graph.vp = Some(next);
        })
        .on_drag(|a: &mut App, d: &mut rune::Drag, _: &mut Tx| {
            drag_graph(a, d, None);
            if d.phase == rune::Phase::Up
                && !d.cancelled()
                && d.data == 0.
                && let Some(id) = pick_edge(a, [d.x, d.y])
            {
                super::select(a, Sel { edge: true, id });
            }
        })
        .on_wheel(|a: &mut App, e: rune::WheelEvent, _tx: &mut Tx| {
            if e.precise || e.touch || e.dx != 0. {
                pan(a, e.dx, e.dy);
            } else {
                let factor = e.ticks.map_or_else(
                    || (e.dy.clamp(-120., 120.) * 0.003).exp(),
                    |n| 1.2f32.powf(n.clamp(-3., 3.)),
                );
                zoom(a, factor, Some(Pos { x: e.x, y: e.y }));
            }
            true
        })
        .on_magnify(|a: &mut App, e: rune::MagnifyEvent, _tx: &mut Tx| {
            zoom(a, (1.0 + e.delta).max(0.1), Some(Pos { x: e.x, y: e.y }));
            true
        })
        .on_key(|a: &mut App, ev: &rune::KeyEvent, tx: &mut Tx| {
            if tx.focused() != Some(KEY) || ev.mods.cmd || ev.mods.ctrl {
                return false;
            }
            match &ev.key {
                Key::Text(s) if s == "+" || s == "=" => zoom(a, 1.3, None),
                Key::Text(s) if s == "-" => zoom(a, 1.0 / 1.3, None),
                Key::Text(s) if s == "0" => fit(a),
                Key::Home => fit(a),
                Key::Text(s) if s.eq_ignore_ascii_case("f") => focus(a),
                Key::Left => pan(a, 60.0, 0.0),
                Key::Right => pan(a, -60.0, 0.0),
                Key::Up => pan(a, 0.0, 60.0),
                Key::Down => pan(a, 0.0, -60.0),
                _ => return false,
            }
            true
        })
        .child(canvas(shape).absolute(0.0, 0.0).size(w, h).inert());

    // Edges in view, as buttons at their midpoints (the web's focusable edge paths).
    for e in &r.edges {
        let (Some(a), Some(b)) = (
            r.layout.positions.get(&e.source),
            r.layout.positions.get(&e.target),
        ) else {
            continue;
        };
        let pts = edge_points(*a, *b);
        let [mx, my] = to_screen(pts[pts.len() / 2], c);
        let visible = (0.0..=w).contains(&mx) && (0.0..=h).contains(&my);
        if !visible && !s.graph.held(&e.id, true) {
            continue;
        }
        let status = e
            .status
            .as_deref()
            .map(super::inspector::translated_status)
            .unwrap_or_default();
        let label = [
            if e.label.is_empty() {
                e.kind.clone()
            } else {
                e.label.clone()
            },
            status,
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        container = container.child(graph_button(
            el().key(format!("ca-edge-{}", e.id))
                .absolute(mx - 5.0, my - 5.0)
                .size(10.0, 10.0)
                .radius(5.0)
                .label(label.clone())
                .help(format!("{label} · {}", e.evidence_level)),
            Sel {
                edge: true,
                id: e.id.clone(),
            },
            visible,
        ));
    }
    // Keep off-screen nodes out of the keyboard focus order.
    let mut visible = 0usize;
    for n in &r.nodes {
        let Some(p) = r.layout.positions.get(&n.id).copied() else {
            continue;
        };
        let shown = in_view(p);
        if !shown && !s.graph.held(&n.id, false) {
            continue;
        }
        visible += usize::from(shown);
        let card = node_el(
            tk,
            n,
            p,
            c,
            s.sel.as_ref(),
            highlighted.contains(n.id.as_str()) || neighbors.contains(n.id.as_str()),
            hide,
        );
        container = container.child(graph_button(card, Sel::node(n.id.clone()), shown));
    }
    let count = tr(
        "chainAnalysis:graph.inView",
        &[
            ("visible", &visible.to_string()),
            ("total", &r.nodes.len().to_string()),
        ],
    );
    let mut bar = row()
        .w_full()
        .h(TOOLBAR)
        .center_y()
        .px(10.)
        .gap(10.)
        .border_sides([0., 0., 1., 0.], tk.border)
        .child(controls(tk, c, s.sel.is_some(), w < tk.r(32.)))
        .child(el().grow(1.));
    if w >= tk.r(40.) {
        bar = bar.child(
            text(count)
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .single_line()
                .truncate()
                .min_w(0.),
        );
    }
    if w >= tk.r(24.) {
        bar = bar.child(minimap(tk, &r.layout, c, vp, s.sel.as_ref()));
    }
    col().w_full().min_w(0.).child(bar).child(container)
}

/// One node card or capsule at its camera position (`GraphMarks`).
fn node_el(
    tk: &Tk,
    n: &Node,
    p: Pos,
    c: Camera,
    sel: Option<&Sel>,
    highlighted: bool,
    hide: bool,
) -> El {
    let s = c.scale;
    let [x, y] = to_screen([p.x, p.y], c);
    let capsule = n.kind == "output";
    let selected = sel.is_some_and(|x| !x.edge && x.id == n.id);
    let status = n.status.as_deref().unwrap_or("");
    let shown_amount = n.display_amount(hide);
    let label = model::node_caption(n, 22);
    let detail = if n.amount_msat.is_some() {
        shown_amount.clone()
    } else {
        format!("{} · {}", n.chain, n.network)
    };
    let title = format!("{}\n{}\n{}", n.label, n.identity(), shown_amount);
    let (fill, stroke, sw) = if selected {
        (tk.card.mix(ca::physical(), 0.12), ca::physical(), 2.5)
    } else if highlighted {
        (tk.card.mix(tk.fg, 0.06), tk.fg.alpha(0.65), 2.0)
    } else if matches!(status, "stale" | "conflicting" | "missing") {
        (tk.card, Color::TRANSPARENT, 1.0)
    } else {
        (tk.card, tk.fg.alpha(0.18), 1.0)
    };
    let mut e = el()
        .key(format!("ca-node-{}", n.id))
        .absolute(x - 99.0 * s - sw * s / 2.0, y - 29.0 * s - sw * s / 2.0)
        .size((198.0 + sw) * s, (58.0 + sw) * s)
        .radius((if capsule { 26.0 } else { 8.0 }) * s + sw * s / 2.0)
        .fill(fill)
        .border(sw * s, stroke)
        .label(title.clone())
        .help(title)
        .checked(selected);
    let dot = if n.wallet_ids.is_empty() {
        ca::muted()
    } else {
        ca::owned()
    };
    if s >= READABLE {
        let pad = sw * s / 2.0;
        e = e
            .child(crate::ui::dot(6.0 * s, dot).absolute(pad + 15.0 * s, pad + 19.0 * s))
            .child(
                text(label)
                    .w(156. * s)
                    .single_line()
                    .truncate_middle()
                    .font(
                        tk.px((12.0 * s).max(10.), 500.0)
                            .mono()
                            .lh((15.0 * s).max(12.)),
                    )
                    .color(tk.fg)
                    .absolute(pad + 28.0 * s, pad + 15.0 * s)
                    .a11y_hidden(),
            )
            .child(
                text(detail)
                    .w(156. * s)
                    .single_line()
                    .truncate()
                    .font(
                        tk.px((11.0 * s).max(9.), 400.0)
                            .mono()
                            .lh((14.0 * s).max(11.)),
                    )
                    .color(tk.muted_fg)
                    .absolute(pad + 28.0 * s, pad + 34.0 * s)
                    .a11y_hidden(),
            );
    } else {
        e = e.center().child(crate::ui::dot(16. * s, dot));
    }
    e
}

/// Keep the graph's full viewport available for nodes at every scale.
fn controls(tk: &Tk, c: Camera, selected: bool, compact: bool) -> El {
    let btn = |k: &str, glyph: &'static rune::Icon, label: String| {
        button::icon_button(tk, k, Variant::Ghost, tk.r(1.75), glyph, tk.r(0.875), label)
    };
    let fit_label = t("chainAnalysis:graph.fit");
    let focus_label = t(if selected {
        "chainAnalysis:graph.focusSelection"
    } else {
        "chainAnalysis:graph.readableView"
    });
    let fit_button = if compact {
        btn("ca-fit", &I::FOCUS, fit_label)
    } else {
        button::button(
            tk,
            "ca-fit",
            Variant::Ghost,
            Size::Xs,
            Some(&I::FOCUS),
            &fit_label,
            true,
        )
    };
    row()
        .gap(4.)
        .center_y()
        .child(
            btn("ca-zoom-in", &I::PLUS, t("chainAnalysis:graph.zoomIn"))
                .on_press(|a: &mut App| zoom(a, 1.3, None)),
        )
        .child(
            btn("ca-zoom-out", &I::MINUS, t("chainAnalysis:graph.zoomOut"))
                .on_press(|a: &mut App| zoom(a, 1.0 / 1.3, None)),
        )
        .child(fit_button.on_press(fit))
        .child(btn("ca-focus", &I::CROSSHAIR, focus_label).on_press(focus))
        .child(
            row().min_w(40.0).justify_center().child(
                text(format!("{}%", (c.scale * 100.0).round() as i64))
                    .font(tk.txs(400.0).mono())
                    .color(tk.fg),
            ),
        )
}

/// Click to recenter or drag the viewport rectangle without changing zoom.
fn minimap(tk: &Tk, l: &model::Layout, c: Camera, vp: [f32; 2], sel: Option<&Sel>) -> El {
    const W: f32 = 134.;
    const H: f32 = 46.;
    let o = model::overview(l, c, vp, W, H);
    let mut shape = Shape::new();
    for id in &l.order {
        let Some(p) = l.positions.get(id) else {
            continue;
        };
        let chosen = sel.is_some_and(|s| s.id == *id);
        shape = shape.fill(
            circle(
                o.x + p.x * o.scale,
                o.y + p.y * o.scale,
                if chosen { 2.5 } else { 1.5 },
                8,
            ),
            if chosen { ca::owned() } else { ca::physical() },
        );
    }
    let [rx, ry, rw, rh] = o.rect;
    shape = shape.fill(
        vec![[rx, ry], [rx + rw, ry], [rx + rw, ry + rh], [rx, ry + rh]],
        ca::physical().alpha(0.12),
    );
    shape = shape.stroke_with(
        vec![
            [rx, ry],
            [rx + rw, ry],
            [rx + rw, ry + rh],
            [rx, ry + rh],
            [rx, ry],
        ],
        false,
        1.0,
        LineCap::Butt,
        ca::physical(),
    );
    let (lw, lh) = (l.width, l.height);
    el().key("ca-overview")
        .size(W, H)
        .radius(6.)
        .fill(tk.muted.alpha(0.35))
        .border(1., tk.border)
        .role("button")
        .label(t("chainAnalysis:graph.draggableOverview"))
        .help(t("chainAnalysis:graph.draggableOverview"))
        .focusable(true)
        .cursor(rune::Cursor::Crosshair)
        .on_drag(move |a: &mut App, d: &mut rune::Drag, _tx: &mut Tx| {
            if d.cancelled() {
                return;
            }
            if d.phase == rune::Phase::Down {
                if (rx..=rx + rw).contains(&d.x) && (ry..=ry + rh).contains(&d.y) {
                    d.set_data_xy([
                        o.x + (vp[0] / 2. - c.x) * o.scale / c.scale - d.x,
                        o.y + (vp[1] / 2. - c.y) * o.scale / c.scale - d.y,
                    ]);
                }
                return;
            }
            let [dx, dy] = if d.phase == rune::Phase::Up && d.dx.hypot(d.dy) < 2. {
                [0., 0.]
            } else {
                d.data_xy()
            };
            let pos = Pos {
                x: ((d.x + dx - o.x) / o.scale).clamp(0., lw),
                y: ((d.y + dy - o.y) / o.scale).clamp(0., lh),
            };
            set_cam(a, Camera::centered(pos, c.scale, vp));
        })
        .on_key(|a: &mut App, ev: &rune::KeyEvent, tx: &mut Tx| {
            if tx.focused() == Some("ca-overview")
                && (matches!(ev.key, Key::Enter) || matches!(&ev.key, Key::Text(s) if s == " "))
            {
                fit(a);
                return true;
            }
            false
        })
        .child(canvas(shape).absolute(0., 0.).size(W, H).inert())
}

#[cfg(test)]
mod tests;
