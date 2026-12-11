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
fn interpretation_samourai_exact_msat() {
    check("samourai_exact_msat");
}

macro_rules! fanout_cases {
    ($($name:ident => $case:literal),* $(,)?) => { $(#[test] fn $name() { check(concat!("fanout_", $case)); })* };
}
fanout_cases! {
    interpretation_fanout_exact_msat => "exact_msat",
    interpretation_fanout_value_pricing => "value_pricing",
}
