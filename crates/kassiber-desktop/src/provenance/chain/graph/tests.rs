use super::*;
use rune::{MagnifyEvent, Runtime, WheelEvent};
use serde_json::json;

fn setup() -> App {
    let mut a = crate::app::tests::quiet_app();
    st(&mut a).mounted_for = Some("test".into());
    st(&mut a).result = Some(
        AResult::parse(json!({
            "query": {},
            "nodes": [
                {"id":"a","kind":"transaction"},
                {"id":"b","kind":"output","amount_msat":"12500000000"},
                {"id":"c","kind":"transaction"}
            ],
            "edges": [
                {"id":"ab","source":"a","target":"b","kind":"creates"},
                {"id":"bc","source":"b","target":"c","kind":"spends"}
            ]
        }))
        .into(),
    );
    a
}

fn runtime(width: f32) -> Runtime<App> {
    let size = (width, 1600.);
    let spec = rune::AppSpec::new("chain", size, setup, |a: &App, cx| {
        super::super::page::view(a, cx, &a.tk(), &mut vec![])
    });
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    rt.state.shell.window_w = width;
    frames(&mut rt);
    rt
}

fn frames(rt: &mut Runtime<App>) {
    for _ in 0..3 {
        rt.frame(1. / 60.);
    }
}

fn rect(rt: &Runtime<App>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"))
        .rect
}

fn close(a: f32, b: f32) {
    assert!((a - b).abs() < 0.01, "{a} ≠ {b}");
}

#[test]
fn trackpad_pans_both_axes_and_pinch_and_wheel_zoom_at_the_pointer() {
    let mut rt = runtime(1000.);
    let [x, y, _, _] = rect(&rt, KEY);
    let (px, py) = (x + 350., y + 215.);
    let start = camera(&rt.state).unwrap();
    rt.wheel_event(WheelEvent::new(32., -21.).at(px, py).precise(true));
    frames(&mut rt);
    let pan = camera(&rt.state).unwrap();
    close(pan.scale, start.scale);
    close(pan.x, start.x + 32.);
    close(pan.y, start.y - 21.);
    for pinch in [true, false] {
        let c = camera(&rt.state).unwrap();
        let world = [(px - x - c.x) / c.scale, (py - y - c.y) / c.scale];
        if pinch {
            rt.magnify_event(MagnifyEvent::new(0.25).at(px, py));
        } else {
            rt.wheel_event(WheelEvent::new(0., 30.).ticks(Some(1.)).at(px, py));
        }
        frames(&mut rt);
        let after = camera(&rt.state).unwrap();
        close(after.scale, c.scale * if pinch { 1.25 } else { 1.2 });
        let point = to_screen(world, after);
        close(point[0], px - x);
        close(point[1], py - y);
    }
}

#[test]
fn minimap_and_drag_preserve_zoom_and_fit_restores_every_node() {
    let mut rt = runtime(1000.);
    rt.click("ca-zoom-in");
    frames(&mut rt);
    let c = camera(&rt.state).unwrap();
    let [x, y, w, h] = rect(&rt, "ca-overview");
    let [_, top, _, _] = rect(&rt, KEY);
    assert!(top >= y + h);
    rt.pointer_down(x + w * 0.75, y + h / 2.);
    rt.pointer_up(x + w * 0.75, y + h / 2.);
    frames(&mut rt);
    let moved = camera(&rt.state).unwrap();
    close(c.scale, moved.scale);
    assert!(moved.x < c.x);
    rt.pointer_down(300., top + 80.);
    rt.pointer_move(360., top + 120.);
    rt.pointer_up(360., top + 120.);
    frames(&mut rt);
    let dragged = camera(&rt.state).unwrap();
    close(dragged.x, moved.x + 60.);
    close(dragged.y, moved.y + 40.);
    rt.click("ca-fit");
    frames(&mut rt);
    let r = rt.state.provenance.chain.result.as_ref().unwrap();
    for &p in r.layout.positions.values() {
        assert!(model::selection_in_view(
            p,
            camera(&rt.state).unwrap(),
            viewport(&rt.state)
        ));
    }
}

#[test]
fn opening_details_keeps_the_selected_node_visible_at_both_widths() {
    for width in [1000., 620.] {
        let mut rt = runtime(width);
        let [x, y, w, h] = rect(&rt, "ca-node-c");
        rt.pointer_down(x + w / 2., y + h / 2.);
        rt.pointer_up(x + w / 2., y + h / 2.);
        frames(&mut rt);
        assert_eq!(rt.state.provenance.chain.sel, Some(Sel::node("c")));
        let [gx, gy, gw, gh] = rect(&rt, KEY);
        let [ix, iy, iw, _] = rect(&rt, "ca-inspector");
        assert!(
            if width > 800. {
                ix >= gx + gw - 1.
            } else {
                iy >= gy + gh - 1.
            },
            "width={width}, graph={:?}, inspector={:?}, body={:?}",
            rect(&rt, KEY),
            rect(&rt, "ca-inspector"),
            rect(&rt, "ca-graph-body")
        );
        assert!(ix + iw <= width);
        for key in ["ca-node-a", "ca-node-b", "ca-node-c"] {
            let [x, y, w, h] = rect(&rt, key);
            assert!(x >= gx && x + w <= gx + gw && y >= gy && y + h <= gy + gh);
        }
        rt.click("ca-link-bc");
        frames(&mut rt);
        assert_eq!(rt.state.provenance.chain.sel, Some(Sel::node("b")));
        assert!(rt.state.sent.is_empty());
    }
}

fn scrolling_runtime(size: (f32, f32)) -> Runtime<App> {
    let spec = rune::AppSpec::new("stacked", size, setup, |a: &App, cx| {
        col()
            .key("app-main")
            .w_full()
            .h_full()
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            })
            .child(super::super::page::view(a, cx, &a.tk(), &mut vec![]))
    });
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    rt.state.shell.window_w = size.0;
    frames(&mut rt);
    rt
}

#[test]
fn narrow_details_are_revealed_then_return_to_the_same_place() {
    let size = (620., 650.);
    let mut rt = scrolling_runtime(size);
    rt.update(|_, tx| tx.scroll_into_view_in("app-main", "ca-graph-body"));
    frames(&mut rt);
    let before = rt.scroll_offset_f64("app-main").unwrap().1;
    assert!(before > 0.);
    rt.click("ca-node-c");
    frames(&mut rt);
    let [_, y, _, h] = rect(&rt, "ca-insp-close");
    assert!(y >= 0. && y + h <= size.1, "close button at {y}");
    assert!(rt.scroll_offset_f64("app-main").unwrap().1 > before);
    rt.click("ca-insp-close");
    frames(&mut rt);
    assert!(rt.find("ca-inspector").is_none());
    close(
        rt.scroll_offset_f64("app-main").unwrap().1 as f32,
        before as f32,
    );
    assert!(rt.state.sent.is_empty());
}

fn graph_to_flow_with_details(height: f32) -> (Runtime<App>, f32) {
    let size = (932., height);
    let mut rt = scrolling_runtime(size);
    rt.update(|a, tx| {
        let s = st(a);
        s.flow = super::super::flow::Flow::new(s.result.as_ref().unwrap(), None);
        // Leave enough content above the view switch to test a nonzero return offset.
        s.open.insert("filters".into());
        tx.scroll_center_in_instant("app-main", "ca-node-c");
    });
    frames(&mut rt);
    rt.click("ca-node-c");
    frames(&mut rt);
    let [gx, _, gw, _] = rect(&rt, KEY);
    assert!(rect(&rt, "ca-inspector")[0] >= gx + gw - 1.);
    rt.update(|_, tx| tx.scroll_center_in_instant("app-main", "ca-view-flow"));
    frames(&mut rt);
    let before = rt.scroll_offset_f64("app-main").unwrap().1 as f32;
    assert!(before > 0.);
    rt.click("ca-view-flow");
    frames(&mut rt);
    let [_, fy, _, fh] = rect(&rt, "ca-flow-view");
    let [_, y, _, h] = rect(&rt, "ca-insp-close");
    assert!(y >= fy + fh);
    assert!(y >= 0. && y + h <= height, "close button at {y}");
    assert!(rt.scroll_offset_f64("app-main").unwrap().1 as f32 > before);
    (rt, before)
}

#[test]
fn closing_stacked_flow_details_restores_the_graph_scroll_position() {
    let (mut rt, before) = graph_to_flow_with_details(600.);
    rt.click("ca-insp-close");
    frames(&mut rt);
    assert!(rt.find("ca-inspector").is_none());
    close(rt.scroll_offset_f64("app-main").unwrap().1 as f32, before);
    assert!(rt.state.sent.is_empty());
}

#[test]
fn switching_back_to_side_details_discards_the_stacked_return_position() {
    let (mut rt, before) = graph_to_flow_with_details(460.);
    rt.update(|_, tx| tx.scroll_key_to("ca-view-graph", 72.));
    frames(&mut rt);
    let current = rt.scroll_offset_f64("app-main").unwrap().1 as f32;
    assert_ne!(current, before);
    rt.click("ca-view-graph");
    frames(&mut rt);
    let [gx, _, gw, _] = rect(&rt, KEY);
    assert!(rect(&rt, "ca-inspector")[0] >= gx + gw - 1.);
    assert!(rt.state.provenance.chain.inspector_return.is_none());
    rt.click("ca-insp-close");
    frames(&mut rt);
    assert!(rt.find("ca-inspector").is_none());
    close(rt.scroll_offset_f64("app-main").unwrap().1 as f32, current);
    assert!(rt.state.sent.is_empty());
}

#[test]
fn spends_follow_all_inputs_and_cycles_remain_inspectable() {
    let layout = model::layout(
        &["a", "b", "c", "d", "e", "f"],
        &[("a", "b"), ("b", "d"), ("c", "d"), ("e", "f"), ("f", "e")],
    );
    let p = layout.positions;
    assert!(p["a"].x < p["b"].x && p["b"].x < p["d"].x && p["c"].x < p["d"].x);
    assert_ne!(p["e"], p["f"]);
}

#[test]
fn zoomed_selection_stays_visible_when_details_open_and_masks_its_amount() {
    let mut rt = runtime(1000.);
    rt.update(|a, _| {
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
        zoom(a, 1.15, None);
    });
    frames(&mut rt);
    rt.click("ca-node-#3");
    frames(&mut rt);
    let r = rt.state.provenance.chain.result.as_ref().unwrap();
    let c = camera(&rt.state).unwrap();
    close(c.scale, 1.15);
    assert!(model::selection_in_view(
        r.layout.positions["c"],
        c,
        viewport(&rt.state)
    ));
    rt.click("ca-link-#1");
    frames(&mut rt);
    assert_eq!(rt.state.provenance.chain.sel, Some(Sel::node("b")));
    for e in rt.elements() {
        for s in [e.text, e.label].into_iter().flatten() {
            assert!(!s.contains("0.125"));
        }
    }
}

#[test]
fn dragging_from_a_card_moves_the_graph_without_selecting() {
    let mut rt = runtime(1000.);
    let [x, y, w, h] = rect(&rt, "ca-node-b");
    let start = camera(&rt.state).unwrap();
    rt.pointer_down(x + w / 2., y + h / 2.);
    rt.pointer_move(x + w / 2. + 50., y + h / 2. + 40.);
    rt.pointer_up(x + w / 2. + 50., y + h / 2. + 40.);
    frames(&mut rt);
    assert!(rt.state.provenance.chain.sel.is_none());
    let c = camera(&rt.state).unwrap();
    close(c.x, start.x + 50.);
    close(c.y, start.y + 40.);
}

#[test]
fn releasing_over_a_replacement_graph_does_not_select_its_edge() {
    let mut rt = runtime(1000.);
    let [x, y, _, _] = rect(&rt, KEY);
    rt.pointer_down(x + 40., y + 40.);
    frames(&mut rt);
    rt.update(|a, _| {
        let mut result = st(a).result.as_ref().unwrap().raw.clone();
        result["edges"][0]["id"] = json!("replacement");
        super::super::load_case(a, &json!({ "result": result }));
    });
    frames(&mut rt);
    // Click the line outside the edge's midpoint button.
    let [x, y, w, h] = rect(&rt, "ca-edge-replacement");
    let (x, y) = (x + w + 6., y + h / 2.);
    rt.pointer_up(x, y);
    frames(&mut rt);
    assert!(rt.state.provenance.chain.sel.is_none());
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(&mut rt);
    assert_eq!(
        rt.state.provenance.chain.sel,
        Some(Sel {
            edge: true,
            id: "replacement".into(),
        })
    );
}

#[test]
fn small_diagonal_click_does_not_pan_before_selecting() {
    let mut rt = runtime(1000.);
    let [x, y, w, h] = rect(&rt, "ca-node-b");
    let (x, y) = (x + w / 2., y + h / 2.);
    let start = camera(&rt.state).unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x + 3., y + 3.);
    frames(&mut rt);
    assert_eq!(camera(&rt.state).unwrap(), start);
    rt.pointer_up(x + 3., y + 3.);
    frames(&mut rt);
    assert_eq!(rt.state.provenance.chain.sel, Some(Sel::node("b")));
}

#[test]
fn panning_continues_after_the_drag_owner_leaves_the_plot() {
    for key in ["ca-node-a", "ca-edge-ab"] {
        let mut rt = runtime(1000.);
        let [x, y, w, h] = rect(&rt, key);
        let (x, y) = (x + w / 2., y + h / 2.);
        let start = camera(&rt.state).unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x - 420., y);
        frames(&mut rt);
        close(camera(&rt.state).unwrap().x, start.x - 420.);
        rt.pointer_move(x - 460., y);
        frames(&mut rt);
        rt.pointer_up(x - 460., y);
        frames(&mut rt);
        close(camera(&rt.state).unwrap().x, start.x - 460.);
        assert!(rt.state.provenance.chain.sel.is_none());
        assert!(rt.find(key).is_none());
    }
}

#[test]
fn zoom_out_after_widening_never_increases_the_scale() {
    let layout = model::layout(&["a", "b", "c", "d"], &[("a", "b"), ("b", "c"), ("c", "d")]);
    let small = [500., 460.];
    let wide = [810., 460.];
    let c = model::resize_camera(model::fit_camera(&layout, small), small, wide, None);
    assert_eq!(c.zoom(0.8, None, &layout, wide), c);
    let larger = c.zoom(1.5, None, &layout, wide);
    close(larger.zoom(0.5, None, &layout, wide).scale, 0.5);
}

#[test]
fn zoom_out_at_the_fit_floor_keeps_fitting_on_resize() {
    let mut a = setup();
    let narrow = [300., 460.];
    st(&mut a).graph.vp = Some(narrow);
    fit(&mut a);
    let start = camera(&a).unwrap();
    zoom(&mut a, 0.8, None);
    assert_eq!(camera(&a).unwrap(), start);
    let s = &a.provenance.chain;
    let r = s.result.as_ref().unwrap();
    let wider = [800., 460.];
    assert_eq!(
        s.graph.camera(r, None, wider),
        model::fit_camera(&r.layout, wider)
    );
}

#[test]
fn pointer_zoom_stops_at_the_bound_without_losing_the_anchor() {
    let layout = model::layout(&["a"], &[]);
    let vp = [800., 460.];
    let point = Pos { x: 650., y: 230. };
    let mut c = model::fit_camera(&layout, vp);
    c.x += 295.;
    let world = [point.x - c.x, point.y - c.y];
    let after = c.zoom(1.2, Some(point), &layout, vp);
    assert!(after.scale > c.scale && after.scale < 1.2);
    close(to_screen(world, after)[0], point.x);
    assert_eq!(after.bounded(&layout, vp), after);
    let next = after.zoom(1.2, Some(point), &layout, vp);
    close(to_screen(world, next)[0], point.x);
    close(next.scale, after.scale);
}

#[test]
fn large_results_fit_or_open_at_the_executed_subject() {
    let mut r = AResult::parse(json!({
        "query":{},
        "nodes": (0..400).map(|i|json!({"id":i.to_string(),"kind":"transaction"})).collect::<Vec<_>>(),
    }));
    let vp = [480., 460.];
    let state = GraphState::default();
    let c = state.camera(&r, None, vp);
    assert!(
        r.layout
            .positions
            .values()
            .all(|&p| model::selection_in_view(p, c, vp))
    );
    r.query.subject = Some("399".into());
    let initial = state.camera(&r, None, vp);
    close(initial.scale, 1.);
    assert!(model::selection_in_view(
        r.layout.positions["399"],
        initial,
        vp
    ));
}

#[test]
fn clipping_long_dashed_edges_preserves_phase_and_bounds_work() {
    let pts = [[-10003., 4.], [-200., 4.], [11000., 4.]];
    let clipped = visible_dashes(&pts, 5., 5., Some([100., 80.]));
    assert!(clipped.len() <= 13);
    let shown = |dashes: Vec<Vec<[f32; 2]>>| {
        dashes
            .into_iter()
            .filter(|d| d[0][0] >= 0. && d[0][0] < 100.)
            .map(|d| d[0][0].round() as i32)
            .collect::<Vec<_>>()
    };
    assert_eq!(shown(clipped), shown(dashed(&pts, 5., 5.)));
    assert!(visible_dashes(&[[5., -10000.], [5., -200.]], 5., 5., Some([100., 80.])).is_empty());
}

#[test]
fn closeup_keeps_the_selected_link_but_hides_unrelated_crossing_lines() {
    let mut a = setup();
    let s = &mut a.provenance.chain;
    let e = &s.result.as_ref().unwrap().edges[0];
    let left = Pos { x: -500., y: 100. };
    let right = Pos { x: 1250., y: 100. };
    let vp = [800., 400.];
    let camera = Camera {
        x: 0.,
        y: 0.,
        scale: 1.,
    };
    s.sel = Some(Sel::node("c"));
    assert!(!show_edge(s, e, left, right, camera, vp));
    assert!(show_edge(s, e, left, Pos { x: 600., y: 100. }, camera, vp));
    s.sel = Some(Sel::node("a"));
    assert!(show_edge(s, e, left, right, camera, vp));
}
