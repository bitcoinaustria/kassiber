//! Reuse the pre-signed regtest cases. A separate CPU recipient can check
//! the resulting answers with only the original questions and block window.
#![forbid(unsafe_code)]

#[allow(
    dead_code,
    reason = "the standalone benchmark runs the shader parity checks"
)]
mod gpu;
#[path = "../../tests/payment.rs"]
mod payment;

#[test]
#[ignore = "requires a hardware adapter and a disposable payment demo directory"]
fn gpu_payments() {
    let _session = gpu::start(false);
    payment::benchmark_proofs(gpu::report);
}
