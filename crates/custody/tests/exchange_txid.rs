//! Real-writer Strike and River books (tests/test_exchange_txid_transfer.py):
//! an exact exchange withdrawal books an exchange_txid_exact move, and every
//! less exact variant keeps its hold. Whole finalized stage, frozen from
//! Python (crates/custody/scripts/gen_exchange_txid_vectors.py); the split
//! payouts (`*_two_outputs`, `*_two_wallets`) were rewritten when they began
//! to book (docs/reference/custody-resolution.md#exchange-withdrawals-that-name-their-txid).
//!
//! `KASSIBER_GOLDEN_WRITE=1` rewrites each mismatching case's `expected`
//! from the current output instead of failing and prints the changed fields
//! (docs/plan/22-python-removal.md#generators-become-frozen-goldens).
//! Refused under `CI`.
use kassiber_custody::codec;
use kassiber_pyjson::{Key, Value as Py};
use std::sync::Mutex;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/fixtures/custody_exchange_txid_stage.json"
);
/// Cases whose expected stage books the automatic move.
const BOOKED: [&str; 3] = ["_exact", "_two_outputs", "_two_wallets"];

fn golden_write() -> bool {
    let write = std::env::var_os("KASSIBER_GOLDEN_WRITE").is_some_and(|v| v == "1");
    assert!(
        !(write && std::env::var_os("CI").is_some()),
        "KASSIBER_GOLDEN_WRITE is refused in CI"
    );
    write
}

/// Every field that differs between two documents, as `path: old -> new`.
fn structural_diff(
    path: &str,
    old: &serde_json::Value,
    new: &serde_json::Value,
    out: &mut Vec<String>,
) {
    use serde_json::Value as J;
    match (old, new) {
        (J::Object(a), J::Object(b)) => {
            let keys: std::collections::BTreeSet<&String> = a.keys().chain(b.keys()).collect();
            for key in keys {
                let at = format!("{path}.{key}");
                match (a.get(key), b.get(key)) {
                    (Some(x), Some(y)) => structural_diff(&at, x, y, out),
                    (x, y) => out.push(format!("{at}: {x:?} -> {y:?}")),
                }
            }
        }
        (J::Array(a), J::Array(b)) if a.len() == b.len() => {
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                structural_diff(&format!("{path}[{i}]"), x, y, out);
            }
        }
        _ if old != new => out.push(format!("{path}: {old} -> {new}")),
        _ => {}
    }
}

fn get<'a>(v: &'a Py, name: &str) -> &'a Py {
    match v {
        Py::Dict(entries) => {
            &entries
                .iter()
                .find(|(k, _)| *k == Key::Str(name.into()))
                .expect(name)
                .1
        }
        _ => panic!("expected record"),
    }
}

/// Serializes golden rewrites across the parallel test threads.
static WRITE: Mutex<()> = Mutex::new(());

fn rewrite(name: &str, actual: Py) {
    let _guard = WRITE.lock().unwrap();
    let text = std::fs::read_to_string(FIXTURE).unwrap();
    let Py::List(mut cases) = codec::loads(&text).unwrap() else {
        panic!("cases")
    };
    let case = cases
        .iter_mut()
        .find(|case| get(case, "case") == &Py::Str(name.into()))
        .expect(name);
    let Py::Dict(entries) = case else {
        panic!("case")
    };
    let slot = entries
        .iter_mut()
        .find(|(k, _)| *k == Key::Str("expected".into()))
        .expect("expected");
    let json = |v: &Py| -> serde_json::Value {
        serde_json::from_str(&codec::dumps(v, true).unwrap()).unwrap()
    };
    let mut changed = Vec::new();
    structural_diff("", &json(&slot.1), &json(&actual), &mut changed);
    eprintln!("{name}: {} changed field(s)", changed.len());
    for line in &changed {
        eprintln!("  {line}");
    }
    slot.1 = actual;
    let options = kassiber_pyjson::Options::new().sort_keys(true);
    let mut out = kassiber_pyjson::dumps(&Py::List(cases), &options).unwrap();
    out.push('\n');
    // Atomically: another case's `check` reads the fixture without the
    // lock, so it must see the old file or the new one, never a partial
    // write. The temporary file sits beside the fixture (one filesystem).
    let temporary = format!("{FIXTURE}.{}.tmp", std::process::id());
    std::fs::write(&temporary, out).unwrap();
    std::fs::rename(&temporary, FIXTURE).unwrap();
}

fn check(name: &str) {
    let Py::List(cases) = codec::loads(&std::fs::read_to_string(FIXTURE).unwrap()).unwrap() else {
        panic!("cases")
    };
    let case = cases
        .iter()
        .find(|case| get(case, "case") == &Py::Str(name.into()))
        .expect(name);
    let raw = codec::dumps(get(case, "input"), true).unwrap();
    let snapshot = kassiber_custody::parse(&raw).unwrap();
    let (rows, stages) = kassiber_custody::run_with_rows(&snapshot, true).unwrap();
    let projection = stages
        .finalized_projection
        .unwrap()
        .py(&rows.transactions)
        .unwrap();
    let text = codec::dumps(&projection, true).unwrap();
    if text != codec::dumps(get(case, "expected"), true).unwrap() && golden_write() {
        rewrite(name, projection);
    } else {
        assert_eq!(
            text,
            codec::dumps(get(case, "expected"), true).unwrap(),
            "{name}"
        );
    }
    // Only the exact single and split payouts book the move.
    assert_eq!(
        text.contains("exchange_txid_exact"),
        BOOKED.iter().any(|suffix| name.ends_with(suffix)),
        "{name}"
    );
}

macro_rules! cases {
    ($($test:ident => $case:literal),* $(,)?) => { $(#[test] fn $test() { check($case); })* };
}
cases! {
    exchange_txid_strike_exact => "strike_exact",
    exchange_txid_strike_gross => "strike_gross",
    exchange_txid_strike_missing_txid => "strike_missing_txid",
    exchange_txid_strike_not_owned => "strike_not_owned",
    exchange_txid_strike_owned_input => "strike_owned_input",
    exchange_txid_strike_two_outputs => "strike_two_outputs",
    exchange_txid_strike_two_wallets => "strike_two_wallets",
    exchange_txid_strike_two_platforms => "strike_two_platforms",
    exchange_txid_strike_dismissed => "strike_dismissed",
    exchange_txid_strike_other_kind => "strike_other_kind",
    exchange_txid_strike_foreign_owner => "strike_foreign_owner",
    exchange_txid_strike_short_receipt => "strike_short_receipt",
    exchange_txid_strike_reviewed_component => "strike_reviewed_component",
    exchange_txid_river_exact => "river_exact",
    exchange_txid_river_gross => "river_gross",
    exchange_txid_river_missing_txid => "river_missing_txid",
    exchange_txid_river_not_owned => "river_not_owned",
    exchange_txid_river_owned_input => "river_owned_input",
    exchange_txid_river_two_outputs => "river_two_outputs",
    exchange_txid_river_two_wallets => "river_two_wallets",
    exchange_txid_river_two_platforms => "river_two_platforms",
    exchange_txid_river_dismissed => "river_dismissed",
    exchange_txid_river_other_kind => "river_other_kind",
    exchange_txid_river_foreign_owner => "river_foreign_owner",
    exchange_txid_river_short_receipt => "river_short_receipt",
    exchange_txid_river_reviewed_component => "river_reviewed_component",
}
