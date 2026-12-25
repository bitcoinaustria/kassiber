//! `SourceFundsFlowGraph` over `EvidenceGraph`: the report's canonical `simplified_flow` on a
//! pannable, zoomable canvas (dotted grid, curved reviewed edges with arrowheads, node cards, the
//! subject ring, the control strip, the overview minimap and the help line), plus the selection
//! strip under it. Presentation only: the adapter (`model::provenance_graph`) draws exactly the
//! report's explicit edges.

use rune::{
    Color, Cx, El, Key, KeyEvent, LineCap, Shape, Tx, WheelEvent, canvas, col, el, row, text,
};

use super::model::{self, GNode, Graph, Layout};
use super::{GraphView, kit};
use crate::app::App;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};
use crate::ui::oneline::{Cut, line};

const HEIGHT: f32 = 360.0;
const PHYSICAL: &str = "#168ca6";
const CUSTODY: &str = "#9674da";
const HYPOTHESIS: &str = "#c08325";
const OWNED: &str = "#259e79";
const MUTED: &str = "#9297a0";

fn edge_role(edge: &model::GEdge) -> &'static str {
    if edge.warning {
        return "privacy_boundary";
    }
    match edge.grade.as_str() {
        "proven" => "proven",
        "declared_source" => "declared_source",
        "owner_confirmed" => "owner_confirmed",
        "owner_declared_gap" => "owner_declared_gap",
        _ => "flow",
    }
}

fn grade_color(grade: &str) -> &'static str {
    match grade {
        "proven" => OWNED,
        "owner_confirmed" => CUSTODY,
        "owner_declared_gap" | "privacy_boundary" => HYPOTHESIS,
        "declared_source" => "#4485e6",
        _ => MUTED,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cam {
    pub x: f32,
    pub y: f32,
    pub s: f32,
}

fn fit(l: &Layout, w: f32, h: f32) -> Cam {
    // The full layout reserves tall panning margins. At overview scale use
    // the actual stations so two parallel branches do not shrink the type.
    if l.pos.len() <= 5 && !l.pos.is_empty() {
        let (mut left, mut top, mut right, mut bottom) = (l.width, l.height, 0.0_f32, 0.0_f32);
        for &(x, y) in l.pos.values() {
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y);
        }
        let s = ((w - 36.0) / (right - left + 210.0))
            .min((h - 120.0) / (bottom - top + 70.0))
            .clamp(0.001, 1.18);
        return Cam {
            s,
            x: (w - (left + right) * s) / 2.0,
            y: (h - (top + bottom) * s) / 2.0,
        };
    }
    let s = (w / l.width * 0.9)
        .min(h / l.height * 0.9)
        .clamp(0.001, 1.0);
    Cam {
        s,
        x: (w - l.width * s) / 2.0,
        y: (h - l.height * s) / 2.0,
    }
}

fn focus(p: (f32, f32), w: f32, h: f32) -> Cam {
    let s = ((w - 40.0) / 198.0)
        .min((h - 100.0) / 58.0)
        .clamp(0.025, 1.0);
    Cam {
        s,
        x: w / 2.0 - p.0 * s,
        y: h / 2.0 - p.1 * s,
    }
}

/// Fit short routes. On long routes keep the selected transfer and its neighbours legible.
fn initial(
    g: &Graph,
    l: &Layout,
    w: f32,
    h: f32,
    selected: Option<(f32, f32)>,
    fit_view: bool,
) -> Cam {
    if fit_view {
        return fit(l, w, h);
    }
    if let Some(p) = selected {
        return focus(p, w, h);
    }
    let fitted = fit(l, w, h);
    if fitted.s >= 0.9 || g.nodes.is_empty() {
        return fitted;
    }
    let Some(a) = g
        .subject
        .as_ref()
        .and_then(|id| l.pos.get(id))
        .copied()
        .or_else(|| first_station(l))
    else {
        return fitted;
    };
    station_window(l, w, h, a)
}

fn first_station(l: &Layout) -> Option<(f32, f32)> {
    l.pos
        .values()
        .copied()
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)))
}

fn station_window(l: &Layout, w: f32, h: f32, a: (f32, f32)) -> Cam {
    // Start long routes on complete columns. Leave a short connecting line
    // at the open edge to show that earlier transfers continue off screen.
    let available = (w - 40.0).max(1.0);
    let steps = ((available / 0.9 - 198.0) / model::LEVEL_STEP)
        .floor()
        .max(0.0);
    let span = steps * model::LEVEL_STEP;
    if l.width <= w {
        return Cam {
            x: (w - l.width) / 2.0,
            ..focus(a, w, h)
        };
    }
    // Centre the group. In the gap between two possible column counts, zoom
    // just enough for the next column to sit fully beyond the canvas edge.
    let max_span = span + 2.0 * (model::LEVEL_STEP - 105.0);
    let scale = (available / (span + 198.0)).min(focus(a, w, h).s.max(w / max_span));
    let margin = (w - span * scale) / 2.0;
    let anchor_x = if a.0 > l.width / 2.0 {
        w - margin
    } else {
        margin
    };
    // Keep parallel origins centred as a group when both rows fit.
    let middle = l.height / 2.0;
    let y = if (a.1 - middle).abs() <= 45.0 {
        middle
    } else {
        a.1
    };
    Cam {
        x: anchor_x - a.0 * scale,
        y: h / 2.0 - y * scale,
        s: scale,
    }
}

fn zoom(c: Cam, factor: f32, px: f32, py: f32) -> Cam {
    let s = (c.s * factor).clamp(0.001, 4.0);
    let r = s / c.s;
    Cam {
        s,
        x: px - (px - c.x) * r,
        y: py - (py - c.y) * r,
    }
}

fn in_view(p: (f32, f32), c: Cam, w: f32, h: f32) -> bool {
    let (x, y) = (p.0 * c.s + c.x, p.1 * c.s + c.y);
    x + 99.0 * c.s > 0.0 && x - 99.0 * c.s < w && y + 29.0 * c.s > 0.0 && y - 29.0 * c.s < h
}

fn selection_in_view(p: (f32, f32), c: Cam, w: f32, h: f32) -> bool {
    let (x, y) = (p.0 * c.s + c.x, p.1 * c.s + c.y);
    c.s >= 0.75
        && x - 99.0 * c.s >= 12.0
        && x + 99.0 * c.s <= w - 12.0
        && y - 29.0 * c.s >= 60.0
        && y + 29.0 * c.s <= h - 80.0
}

fn view_mut<'a>(a: &'a mut App, key: &'static str) -> Option<&'a mut GraphView> {
    a.provenance
        .sof
        .case
        .as_mut()
        .map(|c| c.graph.entry(key).or_default())
}

fn set_cam(a: &mut App, key: &'static str, c: Cam) {
    if let Some(v) = view_mut(a, key) {
        v.touched = true;
        v.x = c.x;
        v.y = c.y;
        v.scale = c.s;
    }
}

/// The adapter with the route's labels (`journey.roles.*`, `flow.*`, `linkType.*`).
pub fn build(flow: &serde_json::Value) -> Graph {
    let role = |r: &str| {
        let k = format!("sourceFunds:journey.roles.{r}");
        if crate::i18n::has(&k) {
            t(&k)
        } else {
            model::pretty(r)
        }
    };
    let dir = |d: &str| {
        t(if d == "inbound" {
            "sourceFunds:flow.incoming"
        } else {
            "sourceFunds:flow.outgoing"
        })
    };
    let link = |ty: &str| {
        if ty.is_empty() {
            return String::new();
        }
        super::link_type_label(ty)
    };
    model::provenance_graph(flow, &role, &dir, &link)
}

const GROUP: &str = "sof-intermediate-stations";

#[derive(Clone, Copy, PartialEq, Eq)]
enum PathView {
    Plain,
    Overview(usize),
    Expanded,
}

/// Fold the interior of a single-target path, preserving its real boundary
/// edges. Never compress a warning, an unresolved endpoint or a privacy stop.
fn fold_path(g: &mut Graph, expanded: bool) -> PathView {
    use std::collections::HashSet;
    let Some(target) = g.subject.as_deref() else {
        return PathView::Plain;
    };
    if g.nodes.len() < 6
        || g.edges
            .iter()
            .any(|e| e.warning || e.grade == "owner_declared_gap" || e.source == target)
    {
        return PathView::Plain;
    }
    let incoming: HashSet<_> = g.edges.iter().map(|e| e.target.as_str()).collect();
    let starts: HashSet<_> = g
        .nodes
        .iter()
        .filter(|n| !incoming.contains(n.id.as_str()))
        .map(|n| n.id.clone())
        .collect();
    if starts.is_empty()
        || starts.len() > 3
        || g.nodes.iter().any(|n| {
            n.id == GROUP
                || matches!(n.tone, "muted" | "gap")
                || (n.node_type == "source") != starts.contains(&n.id)
        })
    {
        return PathView::Plain;
    }
    let interior = g.nodes.len() - starts.len() - 1;
    if interior < 3
        || g.edges
            .iter()
            .any(|e| starts.contains(&e.source) && e.target == target)
    {
        return PathView::Plain;
    }
    if expanded {
        return PathView::Expanded;
    }
    let count = g.nodes.len();
    g.nodes.retain(|n| starts.contains(&n.id) || n.id == target);
    let label = tr(
        "sourceFunds:journey.group",
        &[("count", &interior.to_string())],
    );
    g.nodes.push(GNode {
        id: GROUP.into(),
        title: label.clone(),
        label,
        detail: String::new(),
        tone: "group",
        role: "group".into(),
        node_type: "group".into(),
        transaction_id: String::new(),
    });
    g.edges.retain_mut(|e| {
        if starts.contains(&e.source) {
            e.target = GROUP.into();
        } else if e.target == target {
            e.source = GROUP.into();
        } else {
            return false;
        }
        true
    });
    PathView::Overview(count)
}

fn presentation(app: &App, key: &str, flow: &serde_json::Value) -> (Graph, PathView) {
    let mut g = build(flow);
    if app.prefs.hide_sensitive() {
        mask_graph(&mut g);
    }
    let mut view = PathView::Plain;
    if key == "trace"
        && let Some(r) = super::report(app)
    {
        let gates = &r["explain_gates"];
        mark_gaps(&mut g, model::arr(gates, "blockers"));
        if gates["exportable"] == true
            && model::arr(gates, "warnings").is_empty()
            && model::arr(gates, "blockers").is_empty()
            && model::arr(flow, "deferred_privacy_hops").is_empty()
            && !super::scope_truncated(app)
        {
            let expanded = app
                .provenance
                .sof
                .case
                .as_ref()
                .is_some_and(|c| c.is_open("trace-all"));
            view = fold_path(&mut g, expanded);
        }
    }
    (g, view)
}

fn toggle_stations(app: &mut App) {
    if let Some(c) = app.provenance.sof.case.as_mut() {
        c.graph.remove("trace");
        c.open.remove("trace-pan");
    }
    super::target::toggle_open(app, "trace-all");
}

/// The marker belongs only to the local path. Never match by wallet name or amount.
fn mark_gaps(g: &mut Graph, blockers: &[serde_json::Value]) {
    let refs: std::collections::HashSet<_> = blockers
        .iter()
        .filter(|f| f["code"] == "missing_history")
        .map(|f| model::s(f, "ref"))
        .filter(|id| !id.is_empty())
        .collect();
    for n in &mut g.nodes {
        if refs.contains(n.transaction_id.as_str()) {
            let gap = t("sourceFunds:journey.gap");
            n.tone = "gap";
            n.label = format!("{gap} · {}", n.label);
            n.title = format!("{gap} · {}", n.title);
        }
    }
}

/// Mask the same strings for the canvas, selection strip, tooltips and accessibility.
fn mask_graph(g: &mut Graph) {
    for node in &mut g.nodes {
        node.detail = "••••".into();
        node.title = node.label.clone();
    }
    for edge in &mut g.edges {
        edge.title = edge.label.clone();
    }
}

#[test]
fn folded_paths_keep_the_real_endpoints_and_never_hide_privacy_stops() {
    let nodes: Vec<_> = (0..7)
        .map(|i| {
            serde_json::json!({
                "id":i.to_string(), "transaction_id":i.to_string(), "wallet":"cold",
                "node_type": if i<2 { "source" } else {"transaction"}
            })
        })
        .collect();
    let edges: Vec<_> = (0..6)
        .map(|i| {
            serde_json::json!({
                "id":format!("edge-{i}"), "from":i.to_string(),"to":(i+1).max(2).to_string()
            })
        })
        .collect();
    let mut g = build(&serde_json::json!({"levels":[{"nodes":nodes}],"edges":edges}));
    g.subject = Some("6".into());
    g.edges[3].warning = true;
    assert!(fold_path(&mut g, true) == PathView::Plain);
    g.edges[3].warning = false;
    g.edges[3].grade = "owner_declared_gap".into();
    assert!(fold_path(&mut g, true) == PathView::Plain);
    g.edges[3].grade.clear();
    let mut marked = g.clone();
    mark_gaps(
        &mut marked,
        &[serde_json::json!({"code":"missing_history","ref":"2"})],
    );
    assert_eq!(marked.nodes.iter().filter(|n| n.tone == "gap").count(), 1);
    assert!(fold_path(&mut g, true) == PathView::Expanded);
    assert_eq!(g.nodes.len(), 7);
    let horizontal = model::layout(&g);
    let (reading, cam) = down_layout(&horizontal, 680.0).unwrap();
    assert_eq!(reading.pos.len(), g.nodes.len());
    for (x, y) in reading.pos.values() {
        assert!((0.0..=680.0).contains(&(x * cam.s + cam.x)));
        assert!(*y > 29.0 && *y < reading.height - 29.0);
    }
    assert!(
        g.edges
            .iter()
            .all(|e| reading.pos[&e.source].1 < reading.pos[&e.target].1)
    );
    assert!(fold_path(&mut g, false) == PathView::Overview(7));
    assert_eq!(g.nodes.len(), 4);
    assert_eq!(g.edges.len(), 3);
    assert_eq!(
        (&g.edges[0].source[..], &g.edges[0].target[..]),
        ("0", GROUP)
    );
    assert_eq!(
        (&g.edges[2].source[..], &g.edges[2].target[..]),
        (GROUP, "6")
    );
}

#[test]
fn long_paths_open_on_whole_stations() {
    let nodes: Vec<_> = (0..12)
        .map(|i| serde_json::json!({"id":i.to_string()}))
        .collect();
    let edges: Vec<_> = (1..12).map(|i| serde_json::json!({"id":format!("link{i}"),"from":(i-1).to_string(),"to":i.to_string()})).collect();
    let mut graph = build(&serde_json::json!({"levels":[{"nodes":nodes}], "edges":edges}));
    let layout = model::layout(&graph);
    for id in ["0", "11"] {
        graph.subject = Some(id.to_owned());
        for width in (360..=1600).map(|w| w as f32) {
            let camera = initial(&graph, &layout, width, 360.0, None, false);
            assert!(camera.s >= 0.9);
            assert!(in_view(layout.pos[id], camera, width, 360.0));
            for &p in layout
                .pos
                .values()
                .filter(|p| in_view(**p, camera, width, 360.0))
            {
                let x = camera.x + p.0 * camera.s;
                assert!(x - 99.0 * camera.s >= 0.0 && x + 99.0 * camera.s <= width);
            }
        }
    }
}

#[test]
fn hiding_graph_amounts_also_clears_the_accessible_and_hover_text() {
    let mut g = build(&serde_json::json!({
        "levels": [{"nodes":[{"id":"a","label":"A","amount":1.23456},{"id":"b","label":"B","amount":1.23456}]}],
        "edges":[{"id":"e","from":"a","to":"b","amount":1.23456}]
    }));
    assert!(g.edges[0].title.contains("23456"));
    mask_graph(&mut g);
    assert!(
        g.nodes
            .iter()
            .all(|n| !n.detail.contains("23456") && !n.title.contains("23456"))
    );
    assert!(!g.edges[0].title.contains("23456"));
}

/// Samples a cubic Bézier into a polyline.
fn cubic(p0: [f32; 2], p1: [f32; 2], p2: [f32; 2], p3: [f32; 2], n: usize) -> Vec<[f32; 2]> {
    (0..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            [
                a * p0[0] + b * p1[0] + c * p2[0] + d * p3[0],
                a * p0[1] + b * p1[1] + c * p2[1] + d * p3[1],
            ]
        })
        .collect()
}

/// Take shortcuts around the outside of the intervening columns. Keep
/// both ends horizontal so the arrow still points at the receiving station.
fn edge_path(a: (f32, f32), b: (f32, f32), height: f32) -> Vec<[f32; 2]> {
    let start = [a.0 + 96.0, a.1];
    let end = [b.0 - 100.0, b.1];
    if b.0 - a.0 <= model::LEVEL_STEP {
        return cubic(start, [a.0 + 165.0, a.1], [b.0 - 165.0, b.1], end, 32);
    }
    let lane = if a.1 + b.1 < height {
        50.0
    } else {
        height - 50.0
    };
    let mut pts = cubic(
        start,
        [a.0 + 153.0, a.1],
        [a.0 + 112.0, lane],
        [a.0 + 165.0, lane],
        16,
    );
    pts.push([(a.0 + b.0) / 2.0, lane]);
    pts.extend(cubic(
        [b.0 - 165.0, lane],
        [b.0 - 112.0, lane],
        [b.0 - 153.0, b.1],
        end,
        16,
    ));
    pts
}

/// Splits a polyline into dashes of `on` / `off` length.
fn dashes(pts: &[[f32; 2]], on: f32, off: f32) -> Vec<Vec<[f32; 2]>> {
    let mut out = vec![];
    let mut cur: Vec<[f32; 2]> = vec![];
    let mut drawing = true;
    let mut left = on;
    for w in pts.windows(2) {
        let (mut a, b) = (w[0], w[1]);
        let mut seg = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        while seg > 0.0 {
            let step = seg.min(left);
            let f = step / seg;
            let m = [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f];
            if drawing {
                if cur.is_empty() {
                    cur.push(a);
                }
                cur.push(m);
            }
            seg -= step;
            left -= step;
            a = m;
            if left <= 0.0 {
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

fn highlight_group(element: El, key: String) -> El {
    let fade = rune::Curve::tween(0.14, rune::Easing::EASE_IN_OUT);
    element
        .hover_group_shared(key)
        .hover_motion(fade, fade)
        .hover_motion_within(fade, fade)
}

/// A stroke can brighten from either station or its midpoint. Keep the
/// animated layers inside the visible stroke bounds, even while zoomed.
fn edge_highlights(
    layers: &mut Vec<El>,
    keys: [String; 3],
    pts: &[[f32; 2]],
    scale: f32,
    pattern: Option<(f32, f32)>,
    ink: Color,
    [w, h]: [f32; 2],
) {
    let pad = 2. * scale;
    let (mut x, mut y, mut right, mut bottom) = (w, h, 0_f32, 0_f32);
    for &[u, v] in pts {
        x = x.min(u - pad);
        y = y.min(v - pad);
        right = right.max(u + pad);
        bottom = bottom.max(v + pad);
    }
    let (x, y) = (x.max(0.), y.max(0.));
    let (width, height) = (right.min(w) - x, bottom.min(h) - y);
    if width <= 0. || height <= 0. {
        return;
    }
    let local: Vec<_> = pts.iter().map(|[u, v]| [u - x, v - y]).collect();
    let stroke = edge_stroke(Shape::new(), &local, scale, pattern, 2.5 * scale, ink);
    for key in keys {
        // The group has no hit area. Only its drawing is inert so that
        // Rune still follows keyboard focus and hover on the named control.
        let group = highlight_group(el().absolute(x, y).size(0., 0.).a11y_hidden(), key);
        layers.push(
            group.child(
                canvas(stroke.clone())
                    .absolute(0., 0.)
                    .size(width, height)
                    .inert()
                    .group_opacity(0., 1.),
            ),
        );
    }
}

fn edge_stroke(
    mut shape: Shape,
    pts: &[[f32; 2]],
    scale: f32,
    pattern: Option<(f32, f32)>,
    width: f32,
    color: Color,
) -> Shape {
    if let Some((on, off)) = pattern {
        for d in dashes(pts, on * scale, off * scale) {
            shape = shape.stroke_with(d, false, width, LineCap::Butt, color);
        }
    } else {
        // Tight curves can double back. Avoid miter joins across a neighbouring branch.
        for segment in pts.windows(2) {
            shape = shape.stroke_with(segment.to_vec(), false, width, LineCap::Round, color);
        }
    }
    shape
}

#[test]
fn station_focus_traces_only_direct_edges_without_selecting_or_reading() {
    let size = (1120., 640.);
    let spec = rune::AppSpec::new(
        "trace",
        size,
        || {
            let mut app = crate::app::tests::quiet_app();
            app.provenance.sof.case = Some(super::Case::new(&super::Draft::default(), "c"));
            app
        },
        |app: &App, cx| {
            let flow = serde_json::json!({
                "levels":[{"nodes":[{"id":"a"},{"id":"b"},{"id":"c"}]}],
                "edges":[{"id":"ab","from":"a","to":"b"},{"id":"bc","from":"b","to":"c"}]
            });
            view(app, cx, &app.tk(), "trace", &flow, false)
        },
    );
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    for _ in 0..3 {
        rt.frame(1. / 60.);
    }
    let hidden =
        |rt: &rune::Runtime<App>| rt.elements().iter().filter(|e| e.opacity < 0.01).count();
    let rest = hidden(&rt);
    let before = super::preview_args(rt.state.provenance.sof.case.as_ref().unwrap());
    let origin = rt.find("sof-g-trace-n-b").unwrap();
    for (key, edges) in [
        ("sof-g-trace-n-a", 1),
        ("sof-g-trace-n-b", 2),
        ("sof-g-trace-e-bc", 1),
    ] {
        rt.update(|_, tx| tx.focus(key, true));
        rt.frame(0.2);
        rt.frame(0.2);
        assert_eq!(hidden(&rt) + edges, rest, "{key}");
        assert_eq!(rt.find("sof-g-trace-n-b"), Some(origin));
        assert!(rt.state.pending.is_empty());
        let case = rt.state.provenance.sof.case.as_ref().unwrap();
        assert!(case.graph.is_empty());
        assert_eq!(super::preview_args(case), before);
    }
}

/// A rounded rectangle outline as a closed polyline.
fn round_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<[f32; 2]> {
    let mut p = vec![];
    let corners = [
        (x + w - r, y + r, -90.0_f32),
        (x + w - r, y + h - r, 0.0),
        (x + r, y + h - r, 90.0),
        (x + r, y + r, 180.0),
    ];
    for (cx, cy, start) in corners {
        for i in 0..=6 {
            let a = (start + 15.0 * i as f32).to_radians();
            p.push([cx + r * a.cos(), cy + r * a.sin()]);
        }
    }
    p.push(p[0]);
    p
}

/// One line per shared transaction, including free remixes without a journal row.
/// Never derive an amount or a peer's participation from the graph.
pub(super) fn shared_history(
    app: &App,
    cx: &Cx<App>,
    tk: &Tk,
    key: &str,
    items: &[serde_json::Value],
    tools: Option<El>,
) -> El {
    use crate::custody::model::exact;
    let panel = format!("sof-history-{key}");
    let open = app
        .provenance
        .sof
        .case
        .as_ref()
        .is_some_and(|c| c.is_open(&panel));
    let toggle = panel.clone();
    let mut bar = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.75))
        .flex_wrap()
        .justify_between();
    if items.is_empty() {
        return if let Some(tools) = tools {
            bar.justify_end().child(tools)
        } else {
            el()
        };
    }
    bar = bar.child(kit::summary(
        tk,
        &panel,
        open,
        &tc("sourceFunds:origin.history", items.len(), &[]),
        tk.tsm(500.0),
        tk.fg,
        move |a| super::target::toggle_open(a, &toggle),
    ));
    if let Some(tools) = tools {
        bar = bar.child(tools);
    }
    let mut out = col().w_full().gap(tk.r(0.75)).child(bar);
    if !open {
        return out;
    }
    if app.prefs.hide_sensitive() {
        return out.child(
            text(t("sourceFunds:origin.hidden"))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .wrap(),
        );
    }
    let compact = cx.layout_size(&format!("sof-graph-{key}")).map_or_else(
        || crate::reports::ledger::common::page_w(app, cx, tk),
        |[w, _]| w,
    ) < tk.r(45.0);
    let fields = ["date", "ownIn", "ownOut", "recordedAs"];
    let labels = fields.map(|k| t(&format!("sourceFunds:origin.{k}")));
    let line = |values: &[String; 4], header: bool| {
        if compact {
            let mut list = col().w_full().gap(tk.r(0.25));
            for (label, value) in labels.iter().zip(values) {
                list = list.child(
                    row()
                        .w_full()
                        .gap(tk.r(1.0))
                        .justify_between()
                        .child(text(label.clone()).font(tk.tsm(400.0)).color(tk.muted_fg))
                        .child(
                            text(value.clone())
                                .font(kit::tnum(tk.tsm(400.0)))
                                .color(tk.fg)
                                .align(rune::Align::End)
                                .wrap_anywhere()
                                .shrink(),
                        ),
                );
            }
            return list;
        }
        let mut line = row().w_full().gap(tk.r(1.0)).items_start();
        for (i, value) in values.iter().enumerate() {
            let font = if header { tk.txs(500.0) } else { tk.tsm(400.0) };
            let mut cell = text(value.clone())
                .font(kit::tnum(font))
                .color(if header { tk.muted_fg } else { tk.fg })
                .wrap_anywhere();
            cell = match i {
                0 => cell.w(tk.r(6.5)),
                1 | 2 => cell.w(tk.r(10.0)).align(rune::Align::End),
                _ => cell.grow(1.0).w(0.0).min_w(0.0),
            };
            line = line.child(cell);
        }
        line
    };
    if !compact {
        out = out.child(line(&labels, true));
    }
    for item in items {
        let qty = |k: &str| super::disclose::quantity(&item[k], "BTC", false);
        let kind = format!(
            "sourceFunds:origin.choices.{}",
            model::s(item, "classification")
        );
        let mut parts = vec![if item["classification"] == "network_fee"
            && exact(&item["network_fee_msat"]).is_some_and(|v| v > 0)
        {
            t("sourceFunds:origin.feeShare")
        } else if crate::i18n::has(&kind) {
            t(&kind)
        } else {
            t("sourceFunds:journey.roles.shared_transaction")
        }];
        for (field, label) in [
            ("network_fee_msat", "mining"),
            ("disposal_msat", "disposal"),
            ("acquisition_msat", "receipt"),
        ] {
            if exact(&item[field]).is_some_and(|v| v > 0) {
                if field == "network_fee_msat" && item["classification"] == "network_fee" {
                    parts[0] = format!("{} · {}", parts[0], qty(field));
                    continue;
                }
                parts.push(tr(
                    &format!("sourceFunds:origin.{label}"),
                    &[("amount", &qty(field))],
                ));
            }
        }
        if item["classification_grade"] == "owner_confirmed" {
            parts.push(t("sourceFunds:journey.roles.owner_confirmed"));
        }
        if let Some(id) = item["txid"].as_str().filter(|s| !s.is_empty()) {
            parts.push(model::short_id(id));
        }
        out = out.child(
            line(
                &[
                    model::tx_date(item),
                    qty("own_in_msat"),
                    qty("own_out_msat"),
                    parts.join(" · "),
                ],
                false,
            )
            .pt(tk.r(0.625))
            .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
            .border_layout(),
        );
    }
    out
}

/// Translate known projection notes without losing new qualifications from the daemon.
fn flow_note(note: &str, shared: bool) -> String {
    match note {
        "Shared transactions follow only the inputs and outputs of your wallets. The amounts are allocated proportionally. Unresolved privacy boundaries are listed separately." => {
            t("sourceFunds:origin.allocationNote")
        }
        "Simplified flow follows reviewed local links. Wallet transfers and consolidations are shown as reviewed hops; CoinJoin/PayJoin traversal is deferred and shown only as a privacy boundary." => {
            t("sourceFunds:origin.linkNote")
        }
        "" if shared => t("sourceFunds:origin.sharedNote"),
        other => other.to_owned(),
    }
}

/// Only include the line styles used on this canvas.
fn edge_legend(tk: &Tk, g: &Graph) -> El {
    let mut legend = row().w_full().gap(tk.r(1.0)).flex_wrap().center_y();
    for grade in [
        "proven",
        "declared_source",
        "owner_confirmed",
        "owner_declared_gap",
        "privacy_boundary",
        "flow",
    ] {
        if !g.edges.iter().any(|e| edge_role(e) == grade) {
            continue;
        }
        let mut sample = row().gap(3.0).center_y().a11y_hidden();
        let (pieces, length) = match grade {
            "declared_source" => (5, 2.0),
            "owner_declared_gap" | "privacy_boundary" => (3, 6.0),
            _ => (1, 24.0),
        };
        for _ in 0..pieces {
            sample = sample.child(el().size(length, 2.0).fill(kit::h(grade_color(grade))));
        }
        legend = legend.child(
            row().gap(tk.r(0.375)).center_y().child(sample).child(
                text(t(&format!("sourceFunds:journey.roles.{grade}")))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg),
            ),
        );
    }
    legend
}

// Use the page's vertical scroll for long, narrow paths. Keep each book
// entry selectable, even when two entries refer to the same transfer.
const ROW_STEP: f32 = 94.0;
fn down_layout(horizontal: &Layout, w: f32) -> Option<(Layout, Cam)> {
    if horizontal.pos.is_empty() || horizontal.pos.len() > 40 {
        return None;
    }
    let across = horizontal
        .pos
        .values()
        .map(|p| (p.1 - horizontal.height / 2.0).abs())
        .fold(0.0, f32::max);
    let half = across / 90.0 * 240.0 + 146.0;
    let scale = (w / (2.0 * half)).min(1.0);
    if scale < 0.80 {
        return None;
    }
    let mut bottom = 0.0_f32;
    let pos = horizontal
        .pos
        .iter()
        .map(|(id, &(x, y))| {
            let column = half + (y - horizontal.height / 2.0) / 90.0 * 240.0;
            let row = 50.0 + (x - 145.0) / model::LEVEL_STEP * ROW_STEP;
            bottom = bottom.max(row);
            (id.clone(), (column, row))
        })
        .collect();
    Some((
        Layout {
            pos,
            width: 2.0 * half,
            height: bottom + 50.0,
        },
        Cam {
            x: w / 2.0 - half * scale,
            y: 0.0,
            s: scale,
        },
    ))
}

fn down_path(a: (f32, f32), b: (f32, f32), width: f32) -> Vec<[f32; 2]> {
    let start = [a.0, a.1 + 29.0];
    let end = [b.0, b.1 - 30.0];
    let middle = (a.1 + b.1) / 2.0;
    if b.1 - a.1 <= ROW_STEP {
        return cubic(start, [a.0, middle], [b.0, middle], end, 32);
    }
    // A branch that skips rows travels outside the station columns.
    let lane = if a.0 + b.0 < width {
        18.0
    } else {
        width - 18.0
    };
    let mut path = cubic(
        start,
        [a.0, a.1 + 48.0],
        [lane, a.1 + 36.0],
        [lane, a.1 + 60.0],
        16,
    );
    path.push([lane, middle]);
    path.extend(cubic(
        [lane, b.1 - 60.0],
        [lane, b.1 - 36.0],
        [b.0, b.1 - 48.0],
        end,
        16,
    ));
    path
}

/// Canvas and selection strip for one payment path.
pub fn view(
    app: &App,
    cx: &mut Cx<App>,
    tk: &Tk,
    key: &'static str,
    flow: &serde_json::Value,
    open_tx: bool,
) -> El {
    let (g, view) = presentation(app, key, flow);
    let folded = matches!(view, PathView::Overview(_));
    let l = model::layout(&g);
    let gv = app
        .provenance
        .sof
        .case
        .as_ref()
        .and_then(|c| c.graph.get(key))
        .cloned()
        .unwrap_or_default();
    let box_key = format!("sof-graph-{key}");
    let w = cx
        .layout_size(&box_key)
        .map(|[w, _]| w)
        .filter(|w| *w > 0.0)
        .unwrap_or(1000.0);
    let down = if view == PathView::Expanded {
        down_layout(&l, w)
    } else {
        None
    };
    let can_switch = down.is_some();
    let free = app
        .provenance
        .sof
        .case
        .as_ref()
        .is_some_and(|c| c.is_open("trace-pan"));
    let (l, reading) = match down.filter(|_| !free) {
        Some((layout, cam)) => (layout, Some(cam)),
        None => (l, None),
    };
    let vertical = reading.is_some();
    let h = reading.map_or(HEIGHT, |c| l.height * c.s);
    let sel_pos = gv.selected.as_ref().and_then(|(node, id)| {
        if *node {
            l.pos.get(id).copied()
        } else {
            g.edges.iter().find(|e| &e.id == id).and_then(|e| {
                Some((
                    (l.pos.get(&e.source)?.0 + l.pos.get(&e.target)?.0) / 2.0,
                    (l.pos.get(&e.source)?.1 + l.pos.get(&e.target)?.1) / 2.0,
                ))
            })
        }
    });
    let fit_view = fit(&l, w, h).s >= 0.8 || (folded && fit(&l, w, h).s >= 0.68);
    let cam = if let Some(cam) = reading {
        cam
    } else if gv.touched {
        Cam {
            x: gv.x,
            y: gv.y,
            s: gv.scale,
        }
    } else if view == PathView::Expanded
        && !fit_view
        && let Some(start) = first_station(&l)
    {
        // Read a path opened from the overview from its sources forward.
        station_window(&l, w, h, start)
    } else {
        initial(&g, &l, w, h, None, fit_view)
    };

    let physical = kit::h(PHYSICAL);
    let mut shape = Shape::new().view_box(w, h);
    // The dotted grid (`pattern` 24 × 24, r 0.7, foreground at 13 %).
    let grid = tk.fg.alpha(0.13);
    let mut gy = 1.0;
    while gy < h {
        let mut gx = 1.0;
        while gx < w {
            shape = shape.fill(
                vec![
                    [gx - 0.7, gy],
                    [gx, gy - 0.7],
                    [gx + 0.7, gy],
                    [gx, gy + 0.7],
                ],
                grid,
            );
            gx += 24.0;
        }
        gy += 24.0;
    }
    let to_s = |p: [f32; 2]| [p[0] * cam.s + cam.x, p[1] * cam.s + cam.y];
    let mut hotspots: Vec<El> = vec![];
    let mut highlights = Vec::new();
    for e in &g.edges {
        let (Some(a), Some(b)) = (l.pos.get(&e.source), l.pos.get(&e.target)) else {
            continue;
        };
        let path = if vertical {
            down_path(*a, *b, l.width)
        } else {
            edge_path(*a, *b, l.height)
        };
        let pts: Vec<_> = path.into_iter().map(to_s).collect();
        let active = gv
            .selected
            .as_ref()
            .is_some_and(|(n, id)| !*n && *id == e.id);
        let head = kit::h(if folded {
            MUTED
        } else {
            grade_color(edge_role(e))
        });
        let color = head.alpha(if active { 1.0 } else { 0.5 });
        let width = if active { 3.0 } else { 1.5 } * cam.s;
        let pattern = match edge_role(e) {
            "privacy_boundary" | "owner_declared_gap" => Some((5.0, 5.0)),
            "declared_source" if !folded => Some((2.0, 3.0)),
            _ => None,
        };
        shape = edge_stroke(shape, &pts, cam.s, pattern, width, color);
        // Arrowhead (`marker` 5 × stroke, tip one unit past the end).
        let end = *pts.last().expect("edge endpoint");
        let k = 0.75 * cam.s * if active { 2.0 } else { 1.0 };
        let marker = |along: f32, across: f32| {
            if vertical {
                [end[0] + across * k, end[1] + along * k]
            } else {
                [end[0] + along * k, end[1] + across * k]
            }
        };
        shape = shape.fill(
            vec![marker(1.0, 0.0), marker(-8.0, -4.0), marker(-8.0, 4.0)],
            head,
        );
        if folded {
            continue;
        }
        // An edge is a button (`role="button"`, its label); a hotspot at its midpoint.
        let mid = pts[pts.len() / 2];
        let id = e.id.clone();
        let (gw, gh) = (w, h);
        let edge_key = format!("sof-g-{key}-e-{}", e.id);
        if !active {
            // Only follow this explicit edge. Adjacent stations can have several
            // branches, so never merge the endpoints into one transitive group.
            let keys = [
                format!("sof-g-{key}-n-{}", e.source),
                format!("sof-g-{key}-n-{}", e.target),
                edge_key.clone(),
            ];
            edge_highlights(&mut highlights, keys, &pts, cam.s, pattern, head, [w, h]);
        }
        hotspots.push(
            highlight_group(el(), edge_key.clone())
                .key(edge_key)
                .absolute(mid[0] - 10.0, mid[1] - 10.0)
                .size(20.0, 20.0)
                .radius(tk.r(0.625))
                .focus_ring(1.5, 1., tk.ring)
                .role("button")
                .label(e.label.clone())
                .help(e.title.clone())
                .focusable(true)
                .cursor(rune::Cursor::Pointer)
                .on_press(move |a: &mut App| select(a, key, false, &id, cam, gw, gh)),
        );
    }
    // The dashed outline identifies the selected payment, regardless of evidence.
    if let Some(p) = g.subject.as_ref().and_then(|id| l.pos.get(id)) {
        let c = to_s([p.0, p.1]);
        let ring = round_rect(
            c[0] - 105.0 * cam.s,
            c[1] - 35.0 * cam.s,
            210.0 * cam.s,
            70.0 * cam.s,
            12.0 * cam.s,
        );
        for d in dashes(&ring, 3.0 * cam.s, 3.0 * cam.s) {
            shape = shape.stroke_with(d, false, 1.5 * cam.s, LineCap::Butt, tk.muted_fg);
        }
    }
    let mut layer = el()
        .key(box_key.clone())
        .w_full()
        .h(h)
        .clip_rounded(0.0)
        .fill(mix(tk.background, tk.muted, 0.85));
    let back = el()
        .key(format!("sof-g-{key}-bg"))
        .absolute(0.0, 0.0)
        .size(w, h)
        .child(canvas(shape).size(w, h).a11y_hidden());
    layer = layer.child(back).children(highlights);
    for n in &g.nodes {
        let Some(p) = l.pos.get(&n.id) else { continue };
        let selected = gv
            .selected
            .as_ref()
            .is_some_and(|(node, id)| *node && *id == n.id);
        layer = layer.child(node_card(
            tk,
            key,
            n,
            *p,
            cam,
            w,
            h,
            selected,
            g.subject.as_deref() == Some(n.id.as_str()),
        ));
    }
    for hs in hotspots {
        layer = layer.child(hs);
    }
    if vertical {
        layer = layer.role("group").label(t("sourceFunds:flowPath.title"));
    } else {
        // Panning and zooming the camera.
        let (gw, gh) = (w, h);
        layer = layer
            .on_drag(move |a: &mut App, d: &mut rune::Drag, _tx: &mut Tx| {
                let Some(v) = view_mut(a, key) else { return };
                match d.phase {
                    rune::Phase::Down => {
                        v.drag = Some((cam.x, cam.y));
                        v.touched = true;
                        v.x = cam.x;
                        v.y = cam.y;
                        v.scale = cam.s;
                    }
                    rune::Phase::Move => {
                        if let Some((ox, oy)) = v.drag {
                            v.x = ox + d.dx;
                            v.y = oy + d.dy;
                        }
                    }
                    rune::Phase::Up => v.drag = None,
                }
            })
            .on_wheel(move |a: &mut App, e: WheelEvent, _tx: &mut Tx| {
                let f = (e.dy.clamp(-200.0, 200.0) * 0.003).exp();
                set_cam(a, key, zoom(cam, f, e.x, e.y));
                true
            })
            .role("group")
            .label(t("sourceFunds:flowPath.title"))
            .focusable(true)
            .on_key(move |a: &mut App, ev: &KeyEvent, _tx: &mut Tx| {
                graph_key(a, key, ev, cam, &l_box(gw, gh))
            });
        // The control strip (top-left): the canvas's own floating card around the shared `Xs` ghost
        // buttons.
        let ctrl_btn =
            |k: &str, glyph: &'static rune::Icon, label: String, on: Box<dyn Fn(&mut App)>| {
                crate::ui::button::icon_button(
                    tk,
                    format!("sof-g-{key}-{k}"),
                    Variant::Ghost,
                    tk.r(1.75),
                    glyph,
                    tk.r(0.875),
                    label,
                )
                .on_press(move |a: &mut App| on(a))
            };
        let lw = l.width;
        let lh = l.height;
        let fit_cam = fit(&l, w, h);
        let focus_cam = initial(&g, &l, w, h, sel_pos, false);
        let fit_label = t("chainAnalysis:graph.fit");
        let mut controls = row()
            .absolute(12.0, 12.0)
            .padding(tk.r(0.25))
            .gap(tk.r(0.25))
            .center_y()
            .radius((tk.r(1.75) + 8.0) / 2.0)
            .border(1.0, tk.border)
            .border_layout()
            .fill(tk.card.alpha(0.95))
            .child(ctrl_btn(
                "zin",
                &I::PLUS,
                t("chainAnalysis:graph.zoomIn"),
                Box::new(move |a| set_cam(a, key, zoom(cam, 1.3, gw / 2.0, gh / 2.0))),
            ))
            .child(ctrl_btn(
                "zout",
                &I::MINUS,
                t("chainAnalysis:graph.zoomOut"),
                Box::new(move |a| set_cam(a, key, zoom(cam, 1.0 / 1.3, gw / 2.0, gh / 2.0))),
            ))
            .child(
                button(
                    tk,
                    format!("sof-g-{key}-fit"),
                    Variant::Ghost,
                    Size::Xs,
                    Some(&I::FOCUS),
                    &fit_label,
                    true,
                )
                .help(fit_label.clone())
                .on_press(move |a: &mut App| set_cam(a, key, fit_cam)),
            )
            .child(ctrl_btn(
                "focus",
                &I::CROSSHAIR,
                t(if gv.selected.is_some() {
                    "chainAnalysis:graph.focusSelection"
                } else {
                    "chainAnalysis:graph.readableView"
                }),
                Box::new(move |a| set_cam(a, key, focus_cam)),
            ))
            .child(
                text(format!("{}%", (cam.s * 100.0).round() as i64))
                    .font(kit::tnum(tk.txs(400.0).mono()))
                    .color(tk.fg)
                    .min_w(40.0)
                    .align(rune::Align::Center),
            );
        if fit_cam.s < 0.8
            && let Some(first) = first_station(&l)
            && let Some(last) = g.subject.as_ref().and_then(|id| l.pos.get(id)).copied()
            && first.0 < last.0
        {
            let start = !selection_in_view(first, cam, w, h);
            let jump = station_window(&l, w, h, if start { first } else { last });
            let label = t(if start {
                "sourceFunds:journey.start"
            } else {
                "sourceFunds:journey.end"
            });
            let icon = if start {
                &I::ARROW_LEFT
            } else {
                &I::ARROW_RIGHT
            };
            let jump_button = if w > tk.r(30.0) {
                button(
                    tk,
                    format!("sof-g-{key}-jump"),
                    Variant::Ghost,
                    Size::Xs,
                    Some(icon),
                    &label,
                    true,
                )
                .on_press(move |a: &mut App| set_cam(a, key, jump))
            } else {
                ctrl_btn(
                    "jump",
                    icon,
                    label,
                    Box::new(move |a| set_cam(a, key, jump)),
                )
            };
            controls = controls.child(jump_button);
        }
        // Leave room for the second row of parallel inputs and the graph controls.
        let os = ((164.0 - 12.0) / lw).min((60.0 - 12.0) / lh);
        let (ox, oy) = ((164.0 - lw * os) / 2.0, (60.0 - lh * os) / 2.0);
        let mut mini = Shape::new().view_box(164.0, 60.0);
        for (id, p) in &l.pos {
            let on = gv.selected.as_ref().is_some_and(|(_, s)| s == id);
            let r = if on { 2.5 } else { 1.5 };
            let (cxp, cyp) = (ox + p.0 * os, oy + p.1 * os);
            mini = mini.fill(
                (0..10)
                    .map(|i| {
                        let a = i as f32 * std::f32::consts::TAU / 10.0;
                        [cxp + r * a.cos(), cyp + r * a.sin()]
                    })
                    .collect::<Vec<_>>(),
                if on { kit::h(OWNED) } else { physical },
            );
        }
        let left = (-cam.x / cam.s).clamp(0.0, lw);
        let top = (-cam.y / cam.s).clamp(0.0, lh);
        let right = ((w - cam.x) / cam.s).clamp(0.0, lw);
        let bottom = ((h - cam.y) / cam.s).clamp(0.0, lh);
        let (vx, vy, vw, vh) = (
            ox + left * os,
            oy + top * os,
            ((right - left) * os).max(2.0),
            ((bottom - top) * os).max(4.0),
        );
        mini = mini
            .fill(
                vec![[vx, vy], [vx + vw, vy], [vx + vw, vy + vh], [vx, vy + vh]],
                physical.alpha(0.12),
            )
            .stroke_with(
                vec![[vx, vy], [vx + vw, vy], [vx + vw, vy + vh], [vx, vy + vh]],
                true,
                1.0,
                LineCap::Butt,
                physical,
            );
        let visible = l.pos.values().filter(|p| in_view(**p, cam, w, h)).count();
        let overview = col()
            .absolute(
                w - 12.0 - 164.0,
                if w >= tk.r(39.0) { 12.0 } else { h - 92.0 },
            )
            .w(164.0)
            .radius(tk.r(0.5))
            .border(1.0, tk.border)
            .border_layout()
            .clip_rounded(tk.r(0.5))
            .fill(tk.card.alpha(0.95))
            .child(
                el().key(format!("sof-g-{key}-mini"))
                    .size(162.0, 59.0)
                    .role("button")
                    .label(t("chainAnalysis:graph.overview"))
                    .focusable(true)
                    .cursor(rune::Cursor::Crosshair)
                    .on_drag(move |a: &mut App, d: &mut rune::Drag, _tx: &mut Tx| {
                        if d.phase == rune::Phase::Down {
                            let px = ((d.x * 164.0 / d.w.max(1.0) - ox) / os).clamp(0.0, lw);
                            let py = ((d.y * 60.0 / d.h.max(1.0) - oy) / os).clamp(0.0, lh);
                            set_cam(a, key, focus((px, py), gw, gh));
                        }
                    })
                    .on_key(move |a: &mut App, ev: &KeyEvent, _tx: &mut Tx| {
                        if matches!(ev.key, Key::Enter) || ev.key == Key::Text(" ".into()) {
                            set_cam(a, key, fit_cam);
                            return true;
                        }
                        false
                    })
                    .child(canvas(mini).size(162.0, 59.0).a11y_hidden()),
            )
            .child(
                text(tr(
                    "sourceFunds:journey.stations",
                    &[
                        ("visible", &visible.to_string()),
                        ("total", &g.nodes.len().to_string()),
                    ],
                ))
                .font(kit::tnum(tk.px(10.0, 400.0)))
                .color(tk.muted_fg)
                .align(rune::Align::Center)
                .w_full()
                .px(tk.r(0.375))
                .pb(tk.r(0.375)),
            );
        let help = text(t("sourceFunds:journey.graphKeys"))
            .font(tk.txs(400.0))
            .color(tk.muted_fg)
            .absolute(12.0, h - 28.0)
            .w(w - 24.0)
            .a11y_hidden();
        let show_controls = !fit_view || gv.touched || view == PathView::Expanded;
        if show_controls {
            layer = layer.child(controls);
        }
        if visible < g.nodes.len() || !fit_view && cam.s > fit_cam.s {
            layer = layer.child(overview);
        }
        if w >= tk.r(39.0) && show_controls {
            layer = layer.child(help);
        }
    }
    let mut out = col().w_full().min_w(0.0).gap(tk.r(0.75));
    let shared = model::arr(flow, "shared_transactions");
    let note = flow_note(
        model::s(flow, "note"),
        !shared.is_empty() || g.edges.iter().any(|e| e.shared),
    );
    let mut bar = row()
        .w_full()
        .center_y()
        .gap(tk.r(1.0))
        .justify_between()
        .flex_wrap();
    bar = bar.child(if key == "trace" {
        text(t(if folded {
            "sourceFunds:journey.overviewHelp"
        } else if vertical {
            "sourceFunds:journey.verticalHelp"
        } else {
            "sourceFunds:journey.flowHelp"
        }))
        .font(tk.tsm(400.0))
        .color(tk.muted_fg)
        .wrap()
        .shrink()
    } else {
        text(t("sourceFunds:flowPath.title"))
            .font(tk.tsm(600.0))
            .color(tk.fg)
            .role("heading")
            .level(3)
    });
    let limits = format!("flow-limits-{key}");
    let expanded = app
        .provenance
        .sof
        .case
        .as_ref()
        .is_some_and(|c| c.is_open(&limits));
    let mut actions = row().gap(tk.r(1.0)).center_y().justify_end().flex_wrap();
    if !folded && !note.is_empty() {
        actions = actions.child(kit::summary(
            tk,
            &format!("sof-{limits}"),
            expanded,
            &t("sourceFunds:journey.flowLimits"),
            tk.tsm(500.0),
            tk.fg,
            move |a| super::target::toggle_open(a, &limits),
        ));
    }
    if can_switch {
        actions = actions.child(
            button(
                tk,
                "sof-graph-pan",
                Variant::Ghost,
                Size::Sm,
                None,
                &t(if vertical {
                    "sourceFunds:journey.panMode"
                } else {
                    "sourceFunds:journey.verticalMode"
                }),
                true,
            )
            .on_press(|a: &mut App| {
                if let Some(c) = a.provenance.sof.case.as_mut() {
                    c.graph.remove("trace");
                }
                super::target::toggle_open(a, "trace-pan");
            }),
        );
    }
    if view != PathView::Plain {
        let switch = if let PathView::Overview(count) = view {
            tc("sourceFunds:journey.allStations", count, &[])
        } else {
            t("sourceFunds:journey.overview")
        };
        actions = actions.child(
            button(
                tk,
                "sof-graph-switch",
                Variant::Outline,
                Size::Sm,
                None,
                &switch,
                true,
            )
            .min_w(tk.r(12.0))
            .on_press(toggle_stations),
        );
    }
    out = out.child(bar.child(actions));
    if expanded && !folded && !note.is_empty() {
        out = out.child(text(note).font(tk.tsm(400.0)).color(tk.muted_fg).wrap());
    }
    if vertical {
        out = out.child(edge_legend(tk, &g));
    }
    let mut layer = Some(layer);
    if !vertical {
        out = out.child(layer.take().unwrap());
        if !folded && !g.edges.is_empty() {
            out = out.child(edge_legend(tk, &g));
        }
    }
    // The selection strip.
    if let Some((node, id)) = &gv.selected {
        let (title, tx_id) = if *node {
            match g.nodes.iter().find(|n| &n.id == id) {
                Some(n) => (
                    Some(n.title.clone()),
                    (n.node_type == "transaction" && !n.transaction_id.is_empty())
                        .then(|| n.transaction_id.clone()),
                ),
                None => (None, None),
            }
        } else {
            (
                g.edges
                    .iter()
                    .find(|e| &e.id == id)
                    .map(|e| e.title.clone()),
                None,
            )
        };
        if let Some(mut title) = title {
            // The local review can show the receipt even for a summary
            // report. Never add withheld references to the recipient view.
            if key == "trace"
                && *node
                && !app.prefs.hide_sensitive()
                && let Some(record) = super::context(app).and_then(|context| {
                    model::arr(context, "btcpay_receipts").iter().find(|r| {
                        let tx = model::s(r, "transaction_id");
                        tx_id.as_deref() == Some(tx)
                            || id.strip_prefix("source:journal:") == Some(tx)
                    })
                })
            {
                title.push_str(" · ");
                title.push_str(&super::disclose::receipt_reference(record));
            }
            let mut strip = row()
                .w_full()
                .min_w(0.0)
                .gap(tk.r(0.75))
                .px(tk.r(0.75))
                .py(tk.r(0.5))
                .center_y()
                .justify_between()
                .flex_wrap()
                .radius(tk.r(0.5))
                .border(1.0, tk.border)
                .border_layout()
                .fill(tk.muted.alpha(0.2))
                .child(
                    text(title)
                        .font(tk.tsm(400.0))
                        .color(tk.fg)
                        .wrap_anywhere()
                        .grow(1.0)
                        .min_w(0.0),
                );
            if let (Some(txid), true) = (tx_id, open_tx) {
                strip = strip.child(
                    button(
                        tk,
                        format!("sof-g-{key}-open"),
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t("sourceFunds:workstation.viewTransactionDetails"),
                        true,
                    )
                    .on_press(move |a: &mut App| super::open_tx(a, &txid)),
                );
            }
            out = out.child(strip);
        }
    }
    if let Some(layer) = layer {
        out = out.child(layer);
    }
    if key != "trace" && !shared.is_empty() {
        out = out.child(shared_history(app, cx, tk, key, shared, None));
    }
    out
}

/// Graph-box size for the key handler.
fn l_box(w: f32, h: f32) -> (f32, f32) {
    (w, h)
}

/// `+`/`=` zoom in, `-` out, `0`/Home fit, `f` readable view, arrows pan by 60.
fn graph_key(a: &mut App, key: &'static str, ev: &KeyEvent, cam: Cam, (w, h): &(f32, f32)) -> bool {
    let (w, h) = (*w, *h);
    let Some(c) = a.provenance.sof.case.as_ref() else {
        return false;
    };
    let flow = match key {
        "disclose" | "trace" | "brief" => super::report(a).map(|r| r["simplified_flow"].clone()),
        _ => None,
    };
    let _ = c;
    let Some(flow) = flow else { return false };
    let (g, _) = presentation(a, key, &flow);
    let l = model::layout(&g);
    let next = match &ev.key {
        Key::Text(s) if s == "+" || s == "=" => zoom(cam, 1.3, w / 2.0, h / 2.0),
        Key::Text(s) if s == "-" => zoom(cam, 1.0 / 1.3, w / 2.0, h / 2.0),
        Key::Text(s) if s == "0" => fit(&l, w, h),
        Key::Home => fit(&l, w, h),
        Key::Text(s) if s.eq_ignore_ascii_case("f") => initial(&g, &l, w, h, None, false),
        Key::Left => Cam {
            x: cam.x + 60.0,
            ..cam
        },
        Key::Right => Cam {
            x: cam.x - 60.0,
            ..cam
        },
        Key::Up => Cam {
            y: cam.y + 60.0,
            ..cam
        },
        Key::Down => Cam {
            y: cam.y - 60.0,
            ..cam
        },
        _ => return false,
    };
    set_cam(a, key, next);
    true
}

/// Selecting a node or edge: a selection off screen brings the camera to it.
fn select(a: &mut App, key: &'static str, node: bool, id: &str, cam: Cam, w: f32, h: f32) {
    let flow = super::report(a)
        .map(|r| r["simplified_flow"].clone())
        .unwrap_or_default();
    let (g, view) = presentation(a, key, &flow);
    let l = model::layout(&g);
    if view == PathView::Expanded
        && down_layout(&l, w).is_some()
        && a.provenance
            .sof
            .case
            .as_ref()
            .is_some_and(|c| !c.is_open("trace-pan"))
    {
        if let Some(v) = view_mut(a, key) {
            v.selected = Some((node, id.to_owned()));
        }
        return;
    }
    let pos = if node {
        l.pos.get(id).copied()
    } else {
        g.edges.iter().find(|e| e.id == id).and_then(|e| {
            Some((
                (l.pos.get(&e.source)?.0 + l.pos.get(&e.target)?.0) / 2.0,
                (l.pos.get(&e.source)?.1 + l.pos.get(&e.target)?.1) / 2.0,
            ))
        })
    };
    let next = match pos {
        Some(p) if !selection_in_view(p, cam, w, h) => focus(p, w, h),
        _ => cam,
    };
    if let Some(v) = view_mut(a, key) {
        v.selected = Some((node, id.to_owned()));
        v.touched = true;
        v.x = next.x;
        v.y = next.y;
        v.scale = next.s;
    }
}

/// `color-mix(in srgb, a p, b)`.
pub fn mix(a: Color, b: Color, p: f32) -> Color {
    Color {
        r: a.r * p + b.r * (1.0 - p),
        g: a.g * p + b.g * (1.0 - p),
        b: a.b * p + b.b * (1.0 - p),
        a: a.a * p + b.a * (1.0 - p),
    }
}

/// A node card (198 × 58, `rx 8`), drawn at the camera's scale about its centre.
#[allow(clippy::too_many_arguments)]
fn node_card(
    tk: &Tk,
    key: &'static str,
    n: &GNode,
    p: (f32, f32),
    cam: Cam,
    w: f32,
    h: f32,
    selected: bool,
    subject: bool,
) -> El {
    let (sx, sy) = (p.0 * cam.s + cam.x, p.1 * cam.s + cam.y);
    if n.tone == "group" {
        return el()
            .key(format!("sof-g-{key}-n-{GROUP}"))
            .absolute(sx - 99.0, sy - 29.0)
            .size(198.0, 58.0)
            .scale(cam.s)
            .center_y()
            .child(
                text(n.label.clone())
                    .font(tk.px(14.0, 500.0))
                    .color(tk.muted_fg)
                    .w_full()
                    .align(rune::Align::Center),
            );
    }
    let physical = kit::h(PHYSICAL);
    let fill = if selected {
        mix(physical, tk.card, 0.12)
    } else {
        tk.card
    };
    let stroke = if selected {
        physical
    } else if n.tone == "gap" {
        kit::ink(tk, &kit::amber())
    } else {
        tk.fg.alpha(0.18)
    };
    let gap = n.tone == "gap";
    let x = if gap { 28.0 } else { 15.0 };
    let id = n.id.clone();
    let mut label = n.title.clone();
    if subject {
        label = format!("{label} · {}", t("sourceFunds:journey.roles.target"));
    }
    let station_key = format!("sof-g-{key}-n-{}", n.id);
    let mut station = highlight_group(el(), station_key.clone())
        .key(station_key)
        .absolute(sx - 99.0, sy - 29.0)
        .size(198.0, 58.0)
        .scale(cam.s)
        .radius(tk.r(0.5))
        .fill(fill)
        .border(if selected { 2.5 } else { 1.0 }, stroke)
        .hover(tk.fg.alpha(0.04))
        .focus_ring(1.5, 2., tk.ring)
        .role("button")
        .label(n.title.clone())
        .help(label)
        .checked(selected)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .on_press(move |a: &mut App| select(a, key, true, &id, cam, w, h));
    if gap {
        station = station.child(
            el().absolute(15.0, 19.0)
                .size(6.0, 6.0)
                .radius(3.0)
                .fill(kit::ink(tk, &kit::amber()))
                .a11y_hidden(),
        );
    }
    station
        .child(
            line(&n.label, Cut::of(&n.label))
                .w(198. - x - 12.)
                .font(tk.px(14.0, 500.0))
                .color(tk.fg)
                .absolute(x, 15.0 - 4.0)
                .a11y_hidden(),
        )
        .child(
            line(&n.detail, Cut::End)
                .w(198. - x - 12.)
                .font(kit::tnum(tk.px(13.0, 400.0)))
                .color(tk.muted_fg)
                .group_color(tk.fg)
                .absolute(x, 34.0 - 3.0)
                .a11y_hidden(),
        )
}
