use super::*;
use crate::analysis_index::fixture::tables;
use kassiber_pyjson::{dumps, Options};
use kassiber_store::rusqlite::Connection;
use std::collections::BTreeMap;
use std::sync::OnceLock;

const FOCUSED_CASES: &[&str] = &[
    "diamond-False",
    "diamond-owned-False",
    "large-False",
    "dense-False",
    "entropy-time-budget-False",
    "public-claims-False",
    "stored-True",
];

fn corpus() -> &'static Value {
    static CORPUS: OnceLock<Value> = OnceLock::new();
    CORPUS.get_or_init(|| {
        kassiber_pytext::loads(include_str!("../../../tests/data/analysis_mirror.json")).unwrap()
    })
}

fn canonical(v: &Value) -> String {
    dumps(v, &Options::new().sort_keys(true).compact()).unwrap()
}

fn database(corpus: &Value, book: &str) -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(include_str!(
        "../../../../reports/tests/data/privacy_hygiene_seed.sql"
    ))
    .unwrap();
    conn.execute_batch(include_str!("../../../../reports/tests/data/book.sql"))
        .unwrap();
    conn.execute_batch(field(field(corpus, "books"), book).as_str().unwrap())
        .unwrap();
    conn
}

/// Group cases by their starting book so schema + seed SQL and the full
/// 112-table read-only dump run once per book instead of once per case, while
/// every case still checks `total_changes()` and savepoint rollback.
fn compare_group(corpus: &Value, cases: &[&Value]) {
    let mut by_book: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    for &case in cases {
        by_book.entry(text(case, "book")).or_default().push(case);
    }
    for (book, book_cases) in by_book {
        let conn = database(corpus, book);
        let before = tables(&conn);
        let before_changes = conn.total_changes();
        for case in book_cases {
            conn.execute_batch("SAVEPOINT caller").unwrap();
            let actual = evaluate_fixture(case, &conn).unwrap();
            assert_eq!(
                canonical(&actual),
                canonical(field(case, "expected")),
                "{}",
                text(case, "name")
            );
            assert_eq!(
                conn.total_changes(),
                before_changes,
                "{}",
                text(case, "name")
            );
            conn.execute_batch("ROLLBACK TO caller; RELEASE caller")
                .unwrap();
            assert!(conn.is_autocommit());
        }
        assert_eq!(tables(&conn), before, "book {book}");
    }
}

#[test]
fn mirror_relevance_attribution_budgets_and_redaction_match_python() {
    let corpus = corpus();
    let focused: Vec<&Value> = list(field(corpus, "cases"))
        .iter()
        .filter(|case| FOCUSED_CASES.contains(&text(case, "name")))
        .collect();
    assert_eq!(focused.len(), FOCUSED_CASES.len());
    compare_group(corpus, &focused);
}

#[test]
fn mirror_unsafe_findings_remain_coverage_only() {
    let corpus = corpus();
    let case = list(field(corpus, "cases"))
        .iter()
        .find(|c| text(c, "name") == "stale-False")
        .unwrap();
    let conn = database(corpus, text(case, "book"));
    let before = tables(&conn);
    super::super::views::with_read(&conn, "p", "owner", |owner| {
        let public = owner.for_observer("public")?;
        let analysis = analyze_snapshot(owner, &query())?;
        let stale = list(field(&analysis, "nodes"))
            .iter()
            .find(|n| text(n, "status") == "stale")
            .unwrap();
        let row = dict([
            ("id", s("stale")),
            ("code", s("script_reuse")),
            ("node_ids", Value::List(vec![field(stale, "id").clone()])),
        ]);
        assert!(findings(
            owner,
            &public,
            &BTreeSet::new(),
            &dict([("findings", Value::List(vec![row]))])
        )?
        .is_empty());
        Ok(())
    })
    .unwrap();
    assert_eq!(tables(&conn), before);
}

#[test]
fn desktop_paths_never_reach_the_export_or_assistant_projection() {
    let corpus = corpus();
    let case = list(field(corpus, "cases"))
        .iter()
        .find(|c| text(c, "name") == "diamond-owned-False")
        .unwrap();
    let conn = database(corpus, text(case, "book"));
    let desktop = build_local(&conn, "p").unwrap();
    assert!(!list(field(&desktop, "local_trails")).is_empty());
    let safe = project_report(
        &desktop,
        &mut super::super::handles::References::from_key([7; 32]),
        &super::super::handles::BookScope::fixture("book-p"),
    )
    .unwrap();
    assert!(get(&safe, "local_trails").is_none());
    assert!(get(&build_redacted(&conn, "p").unwrap(), "local_trails").is_none());
}

#[test]
fn public_script_matches_stay_in_the_returned_graph() {
    let corpus = corpus();
    let case = list(field(corpus, "cases"))
        .iter()
        .find(|c| text(c, "name") == "diamond-owned-False")
        .unwrap();
    let conn = database(corpus, text(case, "book"));
    super::super::views::with_read(&conn, "p", "public", |view| {
        let overview = analyze_snapshot(view, &query())?;
        assert!(get(&overview, "script_match_ids").is_none());
        let mut matched = false;
        for node in list(field(&overview, "nodes")) {
            let fact = view.get("output_facts", text(node, "id"))?;
            let script = text(&fact, "script");
            if script.is_empty() {
                continue;
            }
            let mut trace = query();
            set(&mut trace, "mode", s("trace"));
            set(&mut trace, "subject", s(format!("script:{script}")));
            set(&mut trace, "node_limit", count(25));
            let result = analyze_snapshot(view, &trace)?;
            let found = list(field(&result, "script_match_ids"));
            assert!(!found.is_empty());
            for id in found {
                assert!(list(field(&result, "nodes"))
                    .iter()
                    .any(|n| field(n, "id") == id));
                let output = view.get("output_facts", id.as_str().unwrap())?;
                assert_eq!(text(&output, "script"), script);
            }
            matched = true;
            break;
        }
        assert!(matched);
        Ok(())
    })
    .unwrap();
}

fn node(id: &str, kind: &str) -> Value {
    dict([
        ("id", s(id)),
        ("kind", s(kind)),
        ("chain", s("bitcoin")),
        ("network", s("regtest")),
        ("status", s("observed")),
    ])
}

fn edge(a: &str, b: &str, kind: &str) -> Value {
    dict([
        ("source", s(a)),
        ("target", s(b)),
        ("kind", s(kind)),
        ("status", s("observed")),
        ("evidence_level", s("observed")),
    ])
}

#[test]
fn desktop_trails_keep_received_context_and_spends_separate() {
    let mut nodes: Vec<_> = ["a", "b", "c", "d", "e"]
        .iter()
        .map(|id| node(id, "transaction"))
        .collect();
    nodes.extend(
        ["1", "2", "3", "4", "5", "6", "7"]
            .iter()
            .map(|id| node(id, "output")),
    );
    let mut edges = vec![];
    for (a, o, b) in [
        ("a", "1", "b"),
        ("b", "2", "c"),
        ("c", "3", "e"),
        ("d", "4", "e"),
    ] {
        edges.push(edge(a, o, "creates"));
        edges.push(edge(o, b, "spends"));
    }
    edges.push(edge("e", "5", "creates"));
    // The local frontier lacks the creators of these two additional inputs.
    edges.push(edge("6", "c", "spends"));
    edges.push(edge("7", "e", "spends"));
    let project = |edges: Vec<Value>, mine: &str| {
        trails::examples(
            &dict([
                ("nodes", Value::List(nodes.clone())),
                ("edges", Value::List(edges)),
            ]),
            &BTreeSet::from([mine.to_owned()]),
        )
    };
    let received = project(edges.clone(), "5");
    let best = &list(&received)[0];
    assert_eq!(list(field(best, "steps")).len(), 3);
    assert_eq!(text(field(best, "second"), "out"), "4");
    assert_eq!(field(best, "spends_own"), &Value::Bool(false));
    assert_eq!(field(best, "known_inputs"), &count(3));
    assert_eq!(field(best, "other_inputs"), &strings(["7"]));
    let intermediate = &list(field(best, "steps"))[2];
    assert_eq!(field(intermediate, "other_inputs"), &strings(["6"]));
    let spend = project(edges.clone(), "3");
    assert_eq!(field(&list(&spend)[0], "spends_own"), &Value::Bool(true));
    assert!(list(&project(edges.clone(), "unrelated")).is_empty());
    edges.push(edge("3", "d", "spends"));
    assert!(list(&project(edges, "5")).is_empty());
}

#[test]
fn desktop_trails_distinguish_transaction_totals_from_linked_and_drawn_inputs() {
    let mut nodes = vec![node("end", "transaction")];
    let mut edges = vec![];
    // At an intermediate hop only one of eight creators is in view.
    // Retain the local count even when the feature itself is missing.
    nodes.push(node("start", "transaction"));
    for i in 0..8 {
        let out = format!("prior{i}");
        nodes.push(node(&out, "output"));
        edges.push(edge(&out, "tx0", "spends"));
    }
    edges.push(edge("start", "prior0", "creates"));
    for i in 0..10 {
        let (tx, out) = (format!("tx{i}"), format!("out{i}"));
        nodes.extend([node(&tx, "transaction"), node(&out, "output")]);
        edges.extend([edge(&tx, &out, "creates"), edge(&out, "end", "spends")]);
    }
    let mut graph = dict([("nodes", Value::List(nodes)), ("edges", Value::List(edges))]);
    let mine = BTreeSet::from(["out0".to_owned()]);
    for (state, n, valid) in [
        ("observed", 12, true),
        ("partial", 12, false),
        ("observed", 9, false),
    ] {
        let feature = dict([
            ("code", s("cardinality")),
            ("availability", s(state)),
            ("value", dict([("inputs", count(n)), ("outputs", count(2))])),
        ]);
        let row = dict([
            ("subject", s("end")),
            ("features", dict([("features", Value::List(vec![feature]))])),
        ]);
        set(&mut graph, "transaction_features", Value::List(vec![row]));
        let examples = trails::examples(&graph, &mine);
        let path = &list(&examples)[0];
        assert_eq!(field(path, "known_inputs"), &count(10));
        assert_eq!(
            field(field(path, "end_cardinality"), "inputs"),
            &if valid { count(n) } else { Value::Null }
        );
        let hop = &list(field(path, "steps"))[1];
        assert_eq!(field(hop, "cardinality"), &Value::Null);
        assert_eq!(field(hop, "other_input_count"), &count(7));
        let side = ids(field(hop, "other_inputs"));
        assert_eq!(side.len(), 6);
        assert!(!side.contains("prior0"));
        let others = ids(field(path, "other_inputs"));
        assert_eq!(others.len(), 6);
        assert!(!others.contains(text(hop, "out")));
        assert!(!others.contains(text(field(path, "second"), "out")));
    }
}
