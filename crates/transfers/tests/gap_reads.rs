use kassiber_envelope::{dict, get, py_str, s};
use kassiber_pyjson::{dumps, Options, Value};
use kassiber_store::{
    rusqlite::{types::ValueRef, Connection},
    Book,
};
use kassiber_transfers::{execute, Scope};

fn list(v: &Value) -> &[Value] {
    if let Value::List(v) = v {
        v
    } else {
        &[]
    }
}
fn field<'a>(v: &'a Value, k: &str) -> &'a Value {
    get(v, k).unwrap()
}
fn bytes(v: &Value) -> String {
    dumps(
        v,
        &Options {
            sort_keys: true,
            ..Options::default()
        },
    )
    .unwrap()
}
fn dump(c: &Connection) -> Value {
    let tables:Vec<String>=c.prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name").unwrap().query_map([],|r|r.get(0)).unwrap().collect::<Result<_,_>>().unwrap();
    dict(tables.iter().map(|t| {
        let mut stmt = c.prepare(&format!("SELECT * FROM \"{t}\"")).unwrap();
        let names: Vec<_> = stmt.column_names().iter().map(|n| n.to_string()).collect();
        let mut cursor = stmt.query([]).unwrap();
        let mut result = Vec::new();
        while let Some(row) = cursor.next().unwrap() {
            result.push(dict(names.iter().enumerate().map(|(i, n)| {
                (
                    n.as_str(),
                    match row.get_ref(i).unwrap() {
                        ValueRef::Null => Value::Null,
                        ValueRef::Integer(n) => n.into(),
                        ValueRef::Real(n) => Value::Float(n),
                        ValueRef::Text(t) => s(std::str::from_utf8(t).unwrap()),
                        ValueRef::Blob(_) => panic!("binary fixture"),
                    },
                )
            })));
        }
        result.sort_by_key(bytes);
        (t.as_str(), Value::List(result))
    }))
}

#[test]
fn gap_snapshot_states_freshness_and_cursor_validation_match_python() {
    assert_reads();
}

fn restore(template: &Book, scenario: &Value) -> Connection {
    let name = py_str(field(scenario, "name"));
    let mut c = Connection::open_in_memory().unwrap();
    kassiber_store::rusqlite::backup::Backup::new(template.connection(), &mut c)
        .unwrap()
        .run_to_completion(1000, std::time::Duration::ZERO, None)
        .unwrap();
    c.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
    let tables: Vec<String> = c
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for t in tables {
        c.execute_batch(&format!("DELETE FROM \"{t}\"")).unwrap();
    }
    for q in list(field(scenario, "sql")) {
        c.execute_batch(&py_str(q))
            .unwrap_or_else(|e| panic!("{name}: {e}: {q:?}"));
    }
    c.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    // These frozen read scenarios use 10 for journals that are current.
    c.execute(
        "UPDATE profiles SET journal_semantics_version=? WHERE journal_semantics_version=10",
        [kassiber_store::semantics::JOURNAL_CALCULATION_SEMANTICS_VERSION],
    )
    .unwrap();
    assert!(
        c.prepare("PRAGMA foreign_key_check")
            .unwrap()
            .query([])
            .unwrap()
            .next()
            .unwrap()
            .is_none(),
        "{name}"
    );
    c
}

fn is_focused_scenario(name: &str) -> bool {
    name.starts_with("lifecycle-")
        || name.starts_with("conflicting-history-")
        || name.starts_with("evidence-changed-")
        || name.starts_with("current-inputs-")
        || name.starts_with("date-overflow-")
        || name.starts_with("dismiss-")
}

fn fixture() -> &'static Value {
    static FIXTURE: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    FIXTURE.get_or_init(|| kassiber_pytext::loads(include_str!("gap_reads.json")).unwrap())
}

fn assert_reads() {
    let fixture = fixture();
    let all = list(field(fixture, "scenarios"));
    assert!(all.len() >= 50);
    let scenarios: Vec<_> = all
        .iter()
        .filter(|s| is_focused_scenario(&py_str(field(s, "name"))))
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let template = Book::create(dir.path(), None).unwrap();
    let mut successes = 0;
    let mut refusals = 0;
    for scenario in scenarios {
        let name = py_str(field(scenario, "name"));
        let c = restore(&template, scenario);
        let before = bytes(&dump(&c));
        let before_changes = c.total_changes();
        for case in list(field(scenario, "cases")) {
            let operation = py_str(field(case, "operation"));
            let profile = py_str(field(case, "profile"));
            let result = execute(
                &c,
                &Scope {
                    workspace_id: "w",
                    profile_id: &profile,
                },
                &operation,
                field(case, "args"),
            );
            if let Some(expected) = get(case, "result") {
                let actual = result.unwrap_or_else(|e| panic!("{name} {operation}: {e:?}"));
                assert_eq!(
                    dumps(&actual, &Options::default()).unwrap(),
                    dumps(expected, &Options::default()).unwrap(),
                    "{name} {operation} {:?}",
                    field(case, "args")
                );
                successes += 1;
            } else {
                let e = result.unwrap_err();
                let actual = dict([
                    ("code", s(e.code)),
                    ("message", s(e.message)),
                    ("hint", e.hint.map(s).unwrap_or(Value::Null)),
                    ("details", e.details.unwrap_or(Value::Null)),
                ]);
                assert_eq!(
                    bytes(&actual),
                    bytes(field(case, "error")),
                    "{name} {operation} {:?}",
                    field(case, "args")
                );
                refusals += 1;
            }
            assert_eq!(
                c.total_changes(),
                before_changes,
                "{name} {operation}: read changed database"
            );
        }
        assert_eq!(
            bytes(&dump(&c)),
            before,
            "{name}: read sequence changed database"
        );
    }
    assert!(successes >= 60);
    assert!(refusals >= 30);
}
