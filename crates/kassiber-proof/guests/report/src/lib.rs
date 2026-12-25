//! Kassiber's own tax engine over a private ledger. Only the totals leave it.

extern crate alloc;

use jolt::UntrustedAdvice;
use kassiber_tax_core::{
    ledger::{
        realized::{answer, realized},
        request::LedgerRequest,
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
    let input: LedgerRequest = serde_json::from_slice(&ledger.0).expect("ledger");
    let result = sequential(|| ledger_typed(&input))
        .ok()
        .expect("calculation refused");
    assert!(result.ok && result.quarantines.is_empty());
    let years = realized(&input, &result).ok().expect("totals");
    let year = (year != 0).then_some(i32::from(year));
    let years = answer(&input, years, year).expect("totals");
    assert!(years.as_array().is_some_and(|years| !years.is_empty()));
    to_string(&json!({
        "engine": result.engine_version,
        "policy": input.policy.country,
        "method": input.policy.method,
        "pool_scope": input.policy.pool_scope,
        "years": years,
    }))
    .expect("totals")
}
