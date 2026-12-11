//! Each frozen Python slice has a selectable mutation witness.
use kassiber_custody::{interpretation, snapshot::Snapshot};
use serde_json::Value;

fn vectors() -> &'static [Value] {
    static VECTORS: std::sync::OnceLock<Vec<Value>> = std::sync::OnceLock::new();
    VECTORS.get_or_init(|| {
        serde_json::from_str(include_str!(
            "../../../tests/fixtures/custody_interpretation_cases.json"
        ))
        .unwrap()
    })
}

fn check(case: &str) {
    let vectors = vectors();
    let vector = vectors.iter().find(|v| v["case"] == case).unwrap();
    let snapshot: Snapshot = serde_json::from_value(vector["input"].clone()).unwrap();
    snapshot.validate().unwrap();
    assert_eq!(
        interpretation::partial(&snapshot).unwrap(),
        vector["partial"],
        "{case}"
    );
}

#[test]
fn interpretation_shared_reservations() {
    check("shared_reservations");
}

#[test]
fn interpretation_samourai_remix() {
    check("samourai_remix");
}

#[test]
fn interpretation_samourai_badbank() {
    check("samourai_badbank");
}

#[test]
fn interpretation_samourai_exact_msat() {
    check("samourai_exact_msat");
}

macro_rules! recorded_cases {
    ($($name:ident => $case:literal),* $(,)?) => { $(#[test] fn $name() { check(concat!("recorded_", $case)); })* };
}
recorded_cases! {
    interpretation_recorded_lightning_shortfall => "lightning_shortfall",
    interpretation_recorded_lightning_no_network => "lightning_no_network",
    interpretation_recorded_nonpositive_placeholder => "nonpositive_placeholder",
}

macro_rules! fanout_cases {
    ($($name:ident => $case:literal),* $(,)?) => { $(#[test] fn $name() { check(concat!("fanout_", $case)); })* };
}
fanout_cases! {
    interpretation_fanout_bitcoin => "bitcoin",
    interpretation_fanout_exact_msat => "exact_msat",
    interpretation_fanout_value_pricing => "value_pricing",
    interpretation_fanout_exact_value_pricing => "exact_value_pricing",
}

/// `KASSIBER_GOLDEN_WRITE=1` (refused under `CI`) rewrites the `partial` of
/// every case that differs after a reviewed custody change
/// (docs/plan/22-python-removal.md#generators-become-frozen-goldens).
fn golden_write() -> bool {
    let write = std::env::var_os("KASSIBER_GOLDEN_WRITE").is_some_and(|v| v == "1");
    assert!(
        !(write && std::env::var_os("CI").is_some()),
        "KASSIBER_GOLDEN_WRITE is refused in CI"
    );
    write
}

#[test]
fn interpretation_pipeline_projection() {
    let vectors = vectors();
    assert_eq!(vectors.len(), 343);
    if golden_write() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/custody_interpretation_cases.json"
        );
        use kassiber_custody::codec;
        use kassiber_pyjson::{Key, Value as Py};
        let original = std::fs::read_to_string(path).unwrap();
        let options = kassiber_pyjson::Options::new().indent(2);
        let text = |v: &Py| kassiber_pyjson::dumps(v, &options).unwrap() + "\n";
        let mut stored = codec::loads(&original).unwrap();
        assert_eq!(text(&stored), original, "the golden does not round-trip");
        let Py::List(cases) = &mut stored else {
            panic!("a list of cases")
        };
        for (case, vector) in cases.iter_mut().zip(vectors) {
            let snapshot: Snapshot = serde_json::from_value(vector["input"].clone()).unwrap();
            let actual = interpretation::partial(&snapshot).unwrap();
            if actual == vector["partial"] {
                continue;
            }
            let Py::Dict(items) = case else {
                panic!("a case")
            };
            for (key, value) in items.iter_mut() {
                if matches!(key, Key::Str(s) if s.as_str() == Some("partial")) {
                    *value = codec::from_json(&actual).unwrap();
                }
            }
        }
        std::fs::write(path, text(&stored)).unwrap();
        return;
    }
    for vector in vectors {
        let snapshot: Snapshot = serde_json::from_value(vector["input"].clone()).unwrap();
        assert_eq!(
            interpretation::partial(&snapshot).unwrap(),
            vector["partial"],
            "{}",
            vector["case"]
        );
    }
}

#[test]
fn interpretation_native_projection() {
    let vectors = vectors();
    let cases: Vec<_> = vectors
        .iter()
        .filter(|v| {
            v["case"].as_str().unwrap().starts_with("native_")
                || matches!(
                    v["case"].as_str().unwrap(),
                    "shared_reservations"
                        | "samourai_fanout"
                        | "recorded_lightning_lnd"
                        | "channel_role_reservation"
                )
        })
        .collect();
    assert_eq!(cases.len(), 59);
    for v in cases {
        check(v["case"].as_str().unwrap());
    }
}
