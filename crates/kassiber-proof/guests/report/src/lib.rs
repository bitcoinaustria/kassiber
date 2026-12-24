//! Kassiber's own tax engine over a private ledger. Only the totals leave it.

extern crate alloc;

use jolt::UntrustedAdvice;
use kassiber_tax_core::{ledger::request::LedgerRequest, ledger_typed, sequential};
use serde_json::{json, to_string};

#[path = "../../bytes.rs"]
mod bytes;
use bytes::Bytes;

/// `binding` ties the proof to one document and has no part in the
/// calculation. `year` keeps every other year private.
#[jolt::provable(
    max_input_size = 4096,
    max_output_size = 32768,
    max_untrusted_advice_size = 1048576,
    heap_size = 33554432,
    stack_size = 1048576,
    max_trace_length = 134217728
)]
fn report(ledger: UntrustedAdvice<Bytes>, binding: [u8; 32], year: Option<i32>) -> String {
    let _ = binding;
    let input: LedgerRequest = serde_json::from_slice(&ledger.0).expect("ledger");
    let result = sequential(|| ledger_typed(&input))
        .ok()
        .expect("calculation refused");
    assert!(result.ok && result.quarantines.is_empty() && !result.tax_summary.is_empty());
    let mut summary = result.tax_summary;
    if let Some(year) = year {
        summary.retain(|row| i64::from(row.year) == i64::from(year));
    }
    to_string(&json!({
        "engine": result.engine_version,
        "policy": input.policy.country,
        "method": input.policy.method,
        "pool_scope": input.policy.pool_scope,
        "year": year,
        "summary": summary,
    }))
    .expect("totals")
}
