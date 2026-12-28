//! The tax engine over a private ledger. Full PDFs also commit to the
//! recalculated financial rows at their printed precision.

extern crate alloc;

use jolt::UntrustedAdvice;
use kassiber_tax_core::{
    ledger::{
        advice,
        figures::calculate,
        realized::{answer, realized},
    },
    ledger_typed, sequential,
};
use serde_json::{json, to_string};

#[path = "../../bytes.rs"]
mod bytes;
use bytes::Bytes;

/// `binding` ties the proof to one document and has no part in the
/// calculation. The answer covers every year, or only the tax form of `year`
/// if it is not 0. The calculation always covers the whole ledger.
#[jolt::provable(
    max_input_size = 4096,
    max_output_size = 32768,
    max_untrusted_advice_size = 1048576,
    heap_size = 33554432,
    stack_size = 1048576,
    max_trace_length = 134217728
)]
fn report(ledger: UntrustedAdvice<Bytes>, binding: [u8; 32], year: u16) -> String {
    let _ = binding;
    let (input, display) = advice::decode(&ledger.0).expect("invalid private ledger");
    assert!(year == 0 || display.is_none());
    let result = sequential(|| ledger_typed(&input))
        .ok()
        .expect("calculation refused");
    assert!(result.ok && result.quarantines.is_empty());
    let years = realized(&input, &result).ok().expect("totals");
    let year = (year != 0).then_some(i32::from(year));
    let years = answer(&input, years, year).expect("totals");
    assert!(years.as_array().is_some_and(|years| !years.is_empty()));
    let mut output = json!({
        "engine": result.engine_version,
        "policy": input.policy.country,
        "method": input.policy.method,
        "pool_scope": input.policy.pool_scope,
        "years": years,
    });
    if let Some(display) = display {
        let rows = calculate(&input, &result, &display)
            .expect("financial rows")
            .encode()
            .expect("rows");
        let digest = jolt_inlines_sha2::Sha256::digest(&rows);
        output["figures"] = json!(digest);
    }
    to_string(&output).expect("totals")
}
