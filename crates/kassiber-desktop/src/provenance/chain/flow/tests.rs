use super::super::{install_result, page};
use super::*;
use serde_json::json;

#[test]
fn script_focus_requires_exact_snapshot_query_and_finding_membership() {
    let query = json!({"observer":"public","mode":"trace","subject":"script:00"});
    let r = AResult::parse(json!({
        "snapshot_id":"one","query":query,
        "nodes":[{"id":"other"},{"id":"a"},{"id":"b"}],
        "findings":[{"id":"match","node_ids":["a","outside","b","b"]}]
    }));
    let hint = json!({"id":"match","code":"script_reuse","investigation":{"snapshot_id":"one","query":query}});
    let f = Flow::new(&r, Some(&hint));
    assert!(f.active);
    assert_eq!(f.start, 1);
    assert_eq!(f.members, [1, 2]);
    for path in [
        "/investigation/snapshot_id",
        "/investigation/query/subject",
        "/id",
    ] {
        let mut stale = hint.clone();
        *stale.pointer_mut(path).unwrap() = json!("different");
        let f = Flow::new(&r, Some(&stale));
        assert!(!f.active);
        assert!(f.finding.is_none() && f.members.is_empty());
    }
}

fn setup() -> App {
    let mut a = crate::app::tests::quiet_app();
    st(&mut a).mounted_for = Some("test".into());
    st(&mut a).tab = "findings";
    let mut nodes = vec![json!({"id":"center","kind":"transaction"})];
    let mut edges = vec![];
    for i in 0..7 {
        let id = format!("private-{i}");
        nodes.push(json!({"id":id,"kind":"output","amount_msat":"12500000000"}));
        edges.push(json!({"id":format!("e{i}"),"source":id,"target":"center","kind":"spends"}));
    }
    edges.push(json!({"id":"missing","source":"absent","target":"center"}));
    edges.push(json!({"id":"link","source":"center","target":"private-0","kind":"hypothesis"}));
    let findings = vec![json!({"title":"item"}); 11];
    install_result(
        st(&mut a),
        json!({"query":{"mode":"trace","subject":"center"},"nodes":nodes,"edges":edges,"findings":findings}),
    );
    a
}

fn runtime(width: f32) -> rune::Runtime<App> {
    let size = (width, 1800.);
    let spec = rune::AppSpec::new("flow", size, setup, |a: &App, cx| {
        page::view(a, cx, &a.tk(), &mut vec![])
    });
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    rt.state.shell.window_w = width;
    frames(&mut rt);
    rt
}

fn frames(rt: &mut rune::Runtime<App>) {
    for _ in 0..3 {
        rt.frame(1. / 60.);
    }
}

#[test]
fn page_follow_back_inspect_and_switch_views_without_a_read() {
    for width in [590., 1000., 1440.] {
        let mut rt = runtime(width);
        let click = |rt: &mut rune::Runtime<App>, k: &str| {
            assert!(rt.find(k).is_some(), "missing {k} at {width}");
            rt.click(k);
            frames(rt);
        };
        assert_eq!(rt.state.provenance.chain.flow.links[0][0].len(), 7);
        click(&mut rt, "ca-side-0-next");
        click(&mut rt, "ca-flow-0-0");
        assert_eq!(rt.state.provenance.chain.flow.current.node, 4);
        click(&mut rt, "ca-flow-back");
        assert_eq!(rt.state.provenance.chain.flow.current.pages, [1, 0]);
        click(&mut rt, "ca-link-1-0");
        assert_eq!(rt.state.provenance.chain.sel.as_ref().unwrap().id, "link");
        click(&mut rt, "ca-flow-focus");
        assert_eq!(rt.state.provenance.chain.sel, Some(Sel::node("center")));
        click(&mut rt, "ca-view-graph");
        assert!(rt.find("ca-zoom-in").is_some());
        click(&mut rt, "ca-view-table");
        click(&mut rt, "ca-view-flow");
        assert!(rt.find("ca-flow-focus").is_some());
        assert!(rt.state.sent.is_empty());
    }
}

#[test]
fn results_are_bounded_and_private_cards_do_not_render_raw_labels() {
    let mut rt = runtime(1300.);
    rt.update(|a, _| a.prefs.privacy = crate::app::Privacy::HideAmounts);
    frames(&mut rt);
    assert!(rt.find("ca-f-7").is_some());
    assert!(rt.find("ca-f-8").is_none());
    for e in rt.elements() {
        for s in [e.text, e.label].into_iter().flatten() {
            assert!(!s.contains("0.125") && !s.contains("private-"));
        }
    }
    rt.click("ca-results-next");
    frames(&mut rt);
    assert!(rt.find("ca-f-10").is_some());
    assert!(rt.find("ca-f-0").is_none());
}

#[test]
fn bounded_trace_uses_only_returned_script_matches_even_when_group_id_changes() {
    let r = AResult::parse(json!({
        "query":{"mode":"trace","subject":"script:00","observer":"public"},
        "nodes":[{"id":"other","kind":"transaction"},{"id":"one","kind":"output"},{"id":"two","kind":"output"}],
        "script_match_ids":["one","two","outside","two"]
    }));
    let flow = Flow::new(&r, None);
    assert!(flow.active);
    assert_eq!(flow.members, [1, 2]);
    assert_eq!(flow.current.node, 1);
    assert!(flow.finding.is_none());
}

#[test]
fn crossed_siblings_line_up_with_their_own_parent() {
    let layout = super::super::model::layout(
        &["root", "a", "b", "d", "c"],
        &[("root", "a"), ("root", "b"), ("a", "c"), ("b", "d")],
    );
    let p = &layout.positions;
    assert_eq!(p["a"].y, p["c"].y);
    assert_eq!(p["b"].y, p["d"].y);
}
