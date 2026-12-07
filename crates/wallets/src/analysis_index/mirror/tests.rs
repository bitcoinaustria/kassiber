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
fn mirror_matches_python_report_bytes_and_all_112_tables() {
    let corpus = corpus();
    let cases = list(field(corpus, "cases"));
    assert!(cases.len() >= 140);
    // Partition out the 7 focused mutation-catalog cases covered by
    // `mirror_relevance_attribution_budgets_and_redaction_match_python`.
    let remaining: Vec<&Value> = cases
        .iter()
        .filter(|case| !FOCUSED_CASES.contains(&text(case, "name")))
        .collect();
    compare_group(corpus, &remaining);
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
