use super::{insert, section, source, unique};

// Compare both implementations before reducing their BigInt vector state to
// two current offsets. Refuse changes to initialization or cell coordinates.
// The proof concerns the arguments to the builders, not JSON serialization.
fn step(code: &str, cell: &str) -> String {
    let code = code.replace(
        "let mut remaining = requested.clone();",
        "let mut remaining = requested;",
    );
    let start = "    let mut source_used = vec![BigInt::from(0); sources.len()];
    let mut sink_used = vec![BigInt::from(0); sinks.len()];
    let (mut source, mut sink) = (0, 0);
    let mut remaining = requested;
    let mut cells = Vec::new();
";
    let step = section(&code, start, "\n    }");
    let (before, after) = unique(step, cell);
    format!("{before}{after}")
}

pub(super) fn build() -> String {
    let public = source("crates/custody/src/quantity/allocation.rs");
    let native = source("crates/custody/src/interpretation/fifo.rs");
    let mut proof = include_str!("fifo.rs").to_owned();
    let allocator = unique(&public, "pub fn allocate_msat_fifo(").1;
    insert(
        &mut proof,
        "insufficient",
        section(allocator, "\n    if ", " {\n        return Err(error("),
    );
    unique(&native, "if requested > capacity {\n        return Err(\"custody_allocation_insufficient_capacity\".into());");
    let public_step = step(
        &public,
        r#"        cells.push(json!({"$type":"DeterministicAllocationCell","source_id":sources[source].0,"sink_id":sinks[sink].0,"amount_msat":number(&amount),"source_start_msat":number(&source_used[source]),"sink_start_msat":number(&sink_used[sink])}));
"#,
    );
    let native_step = step(
        &native,
        "        cells.push(Cell {
            source: sources[source].0.clone(),
            sink: sinks[sink].0.clone(),
            amount: amount.clone(),
        });
",
    );
    assert_eq!(
        native_step, public_step,
        "review divergence of the two FIFO loops"
    );

    let step = public_step
        .replace("BigInt::from(0)", "0")
        .replace("sources[source].1", "sources[source]")
        .replace("sinks[sink].1", "sinks[sink]")
        .replace("source_used[source]", "source_used")
        .replace("sink_used[sink]", "sink_used")
        .replace(".clone()", "")
        .replace('&', "");
    let (outer, mut rest) = unique(&step, " {\n        while ");
    insert(
        &mut proof,
        "condition",
        outer.trim().strip_prefix("while ").unwrap(),
    );
    for side in ["source", "sink"] {
        let (guard, next) = rest.split_once(" {\n").unwrap();
        let (advance, after) = next.split_once(";\n        }\n").unwrap();
        insert(&mut proof, &format!("skip_{side}"), guard);
        let increment = advance.trim().strip_prefix(&format!("{side} += ")).unwrap();
        insert(
            &mut proof,
            &format!("next_{side}"),
            &format!("{side} + {increment}"),
        );
        rest = if side == "source" {
            after.trim_start().strip_prefix("while ").unwrap()
        } else {
            after
        };
    }
    let (amount, updates) = rest.split_once(";\n").unwrap();
    let mut terms = amount
        .trim()
        .strip_prefix("let amount = ")
        .unwrap()
        .split(".min(");
    let mut expr = terms.next().unwrap().trim().to_owned();
    for term in terms {
        let arg = term.trim().strip_suffix(')').unwrap();
        expr = format!("vstd::math::min({expr}, {arg})");
    }
    insert(&mut proof, "amount", &format!("let amount = {expr};"));
    let mut translated = String::new();
    for line in updates.lines() {
        let (name, op) = line.trim().split_once(' ').unwrap();
        let op = op.replace("+=", "+").replace("-=", "-");
        translated.push_str(&format!("    let {name} = {name} {op}\n"));
    }
    insert(&mut proof, "advance", &translated);
    proof
}
