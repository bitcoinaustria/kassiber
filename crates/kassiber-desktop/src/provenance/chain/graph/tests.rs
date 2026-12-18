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
    rt.click("ca-node-c");
    frames(&mut rt);
    let r = rt.state.provenance.chain.result.as_ref().unwrap();
    let c = camera(&rt.state).unwrap();
    close(c.scale, 1.15);
    assert!(model::selection_in_view(
        r.layout.positions["c"],
        c,
        viewport(&rt.state)
    ));
    rt.click("ca-link-bc");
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
