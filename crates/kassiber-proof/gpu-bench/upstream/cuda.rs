//! One proof per process. Retain only aggregate dispatch counts in memory.
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use jolt_kernels_cuda::{CudaBackend, CudaConfig, Policy};
use tracing::{field::Visit, span::Record, Id};
use tracing_subscriber::{layer::Context, prelude::*, Layer, Registry};

static DISPATCHED: AtomicUsize = AtomicUsize::new(0);
static DECLINED: AtomicUsize = AtomicUsize::new(0);

#[cfg(all(feature = "strict", feature = "control"))]
compile_error!("choose either CPU control or strict CUDA");

struct Dispatch;

impl Visit for Dispatch {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        match field.name() {
            "kernel" if format!("{value:?}").contains("jolt_kernels_cuda::") => {
                DISPATCHED.fetch_add(1, Relaxed);
            }
            "declined" => {
                DECLINED.fetch_add(1, Relaxed);
            }
            _ => {}
        }
    }
}

impl Layer<Registry> for Dispatch {
    fn on_record(&self, _: &Id, record: &Record<'_>, _: Context<'_, Registry>) {
        record.record(&mut Dispatch);
    }
}

pub fn start() -> crate::Result<Option<CudaBackend>> {
    tracing::subscriber::set_global_default(Registry::default().with(Dispatch))
        .map_err(|_| "expected a single proof per process")?;
    if cfg!(feature = "control") {
        return Ok(None);
    }
    CudaBackend::new(CudaConfig {
        policy: if cfg!(feature = "strict") {
            Policy::Strict
        } else {
            Policy::Fallback
        },
        reserve_bytes: 192 << 20,
        ..Default::default()
    })
    .map(Some)
    .map_err(|error| format!("cannot initialize Jolt CUDA ({:?})", error.class()))
}

pub fn check_dispatch() -> crate::Result<()> {
    let count = DISPATCHED.load(Relaxed);
    let declined = DECLINED.load(Relaxed);
    eprintln!("CUDA kernels {count}, declines {declined}");
    if cfg!(feature = "control") {
        if count != 0 || declined != 0 {
            return Err("unexpected CUDA dispatch in control".into());
        }
    } else if count == 0 || (cfg!(feature = "strict") && declined != 0) {
        return Err("required CUDA dispatch missing".into());
    }
    Ok(())
}

#[test]
fn count_only_selected_implementations_and_declines() {
    use tracing::field::{display, Empty};

    tracing::subscriber::with_default(Registry::default().with(Dispatch), || {
        let span = tracing::info_span!("test", kernel = Empty, declined = Empty, other = Empty);
        span.record("other", display("jolt_kernels_cuda::ignored"));
        span.record("kernel", display("jolt_kernels::optimized::Cpu"));
        assert_eq!(check_dispatch().is_ok(), cfg!(feature = "control"));
        span.record("kernel", display("Wrapper<jolt_kernels_cuda::Scanner>"));
        assert_eq!(check_dispatch().is_ok(), !cfg!(feature = "control"));
        span.record("declined", display("Capacity"));
        assert_eq!(DISPATCHED.load(Relaxed), 1);
        assert_eq!(DECLINED.load(Relaxed), 1);
        assert_eq!(
            check_dispatch().is_ok(),
            !cfg!(any(feature = "control", feature = "strict"))
        );
    });
}
