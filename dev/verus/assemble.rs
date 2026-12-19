//! Build a disposable Verus crate from the working tree. Never keep a second
//! implementation of an accounting rule in the proof. Match exact, unique
//! source boundaries so a refactor requires review instead of a stale proof.
use std::{env, fs};

fn source(path: &str) -> String {
    fs::read_to_string(path).unwrap_or_else(|err| panic!("cannot read {path}: {err}"))
}

fn unique<'a>(text: &'a str, marker: &str) -> (&'a str, &'a str) {
    let (before, after) = text
        .split_once(marker)
        .unwrap_or_else(|| panic!("missing verification anchor {marker:?}"));
    assert!(
        !after.contains(marker),
        "ambiguous verification anchor {marker:?}"
    );
    (before, after)
}

fn section<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
    let (_, rest) = unique(text, start);
    let (body, _) = rest
        .split_once(end)
        .unwrap_or_else(|| panic!("missing {end:?} after {start:?}"));
    assert!(!body.trim().is_empty(), "empty section after {start:?}");
    body
}

fn body<'a>(text: &'a str, signature: &str) -> &'a str {
    section(text, &format!("\n{signature} {{\n"), "\n}\n")
}

fn insert(template: &mut String, name: &str, code: &str) {
    let (before, after) = unique(template, &format!("// @{name}\n"));
    *template = format!("{before}{code}\n{after}");
}

fn tax() -> String {
    let mut proof = include_str!("tax.rs").to_owned();
    let engine = |file: &str| source(&format!("tax-engine/core/src/{file}.rs"));
    let walk = engine("ledger/walk");
    let split = section(
        &walk,
        "    fn split_disposal(&self, row: &Row) -> EngineResult<Option<[Event; 2]>> {\n",
        "\n    }\n",
    );
    let fee = section(
        split,
        "        let Some((first, remainder_regime)) = self.disposal_split else {\n            return Ok(None);\n        };\n",
        "\n        let mut first_event = self.clone();",
    );
    insert(&mut proof, "fee", fee);
    let austria = engine("austria");
    let cutoff = section(&austria, "\npub(crate) const NEU_CUTOFF_US: i64 = ", ";\n");
    insert(
        &mut proof,
        "cutoff",
        &format!("const NEU_CUTOFF_US: i64 = {cutoff};"),
    );
    insert(
        &mut proof,
        "regime",
        body(
            &engine("ledger/regimes"),
            "pub(crate) fn timestamp_regime(row: &Row) -> EngineResult<Regime>",
        ),
    );
    let time = engine("time");
    for name in ["US_PER_SECOND", "US_PER_DAY"] {
        let prefix = format!("const {name}: i64 = ");
        let expr = section(&time, &prefix, ";\n");
        insert(&mut proof, name, &format!("{prefix}{expr};"));
    }
    insert(
        &mut proof,
        "elapsed",
        body(
            &time,
            "pub fn elapsed_days(later: &Timestamp, earlier: &Timestamp) -> i128",
        ),
    );
    let calendar = source("crates/tax-countries/src/calendar.rs");
    insert(
        &mut proof,
        "leap",
        body(&calendar, "fn is_leap(year: i32) -> bool"),
    );
    insert(
        &mut proof,
        "month",
        body(&calendar, "fn month_length(year: i32, month: u32) -> u32"),
    );
    proof
}

fn custody() -> String {
    let mut proof = include_str!("custody.rs").to_owned();
    let matching = source("crates/custody/src/interpretation/amount_time.rs");
    insert(
        &mut proof,
        "ceiling",
        body(&matching, "fn fee_ceiling(gross: i128) -> i128"),
    );
    let shared = source("crates/custody/src/interpretation/shared_transaction.rs");
    let answered = body(
        &shared,
        "fn answered(answer: &Answer, residual: &[(Value, i128, i128)]) -> Vec<Value>",
    );
    let step = section(
        answered,
        "    for (hash, start, end) in residual {\n",
        "\n    }\n    claims",
    );
    // Verus cannot capture mutable state in the claim closure. Pass its
    // output explicitly, preserving the original arguments to each push.
    insert(
        &mut proof,
        "payment",
        &step.replace("push(hash,", "push(&mut emitted, hash,"),
    );
    proof
}

mod basis_assembly;
mod eligibility_assembly;
mod fifo_assembly;
mod lot_assembly;
mod report_assembly;

fn main() {
    let suite = env::args().nth(1).unwrap();
    assert!(matches!(
        suite.as_str(),
        "all" | "tax" | "custody" | "reports"
    ));
    for (group, name, build) in [
        ("tax", "tax", tax as fn() -> String),
        ("tax", "lots", lot_assembly::build),
        ("tax", "basis", basis_assembly::build),
        ("custody", "custody", custody),
        ("custody", "fifo", fifo_assembly::build),
        ("custody", "eligibility", eligibility_assembly::build),
        ("reports", "reports", report_assembly::build),
    ] {
        if suite == group || suite == "all" {
            let code = build();
            assert!(!code.contains("// @"), "unfilled proof template in {name}");
            println!("mod {name} {{\n{code}\n}}");
        }
    }
}
