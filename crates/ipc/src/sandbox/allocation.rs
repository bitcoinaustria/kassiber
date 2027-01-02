//! A one-way heap budget for a disposable interpreter process. Seatbelt
//! restricts access to resources but does not impose an address-space cap.
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

/// Install only in a worker executable. Until armed, delegate to System
/// without accounting. The budget counts cumulative allocations, including
/// replacements, so freeing memory cannot buy more work or hide churn.
pub struct WorkerAllocator {
    remaining: AtomicUsize,
    denied: AtomicBool,
}

impl WorkerAllocator {
    pub const fn new() -> Self {
        Self {
            remaining: AtomicUsize::new(usize::MAX),
            denied: AtomicBool::new(false),
        }
    }

    /// Call before reading the calculation. Never increase a prior limit.
    pub fn limit(&self, bytes: usize) {
        self.remaining.fetch_min(bytes, Relaxed);
    }

    /// A guest catching an allocation error cannot publish a partial result.
    pub fn denied(&self) -> bool {
        self.denied.load(Relaxed)
    }

    // The OS or job may run out of memory before the Rust budget does.
    // Boa can turn either failure into a catchable JavaScript exception.
    fn record(&self, ptr: *mut u8) -> *mut u8 {
        if ptr.is_null() {
            self.denied.store(true, Relaxed);
        }
        ptr
    }

    fn charge(&self, size: usize, align: usize) -> bool {
        if self.remaining.load(Relaxed) == usize::MAX {
            return true;
        }
        // Include padding and a per-allocation charge for tiny objects.
        let cost = size.saturating_add(align.max(64));
        if self
            .remaining
            .try_update(Relaxed, Relaxed, |left| left.checked_sub(cost))
            .is_ok()
        {
            return true;
        }
        self.denied.store(true, Relaxed);
        false
    }
}

impl Default for WorkerAllocator {
    fn default() -> Self {
        Self::new()
    }
}

// SAFETY: bookkeeping uses only non-allocating atomic operations and
// non-panicking arithmetic. All successful allocations use System with
// the original layout. A refused realloc leaves the old allocation live.
unsafe impl GlobalAlloc for WorkerAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !self.charge(layout.size(), layout.align()) {
            return std::ptr::null_mut();
        }
        // SAFETY: the caller provided a valid non-zero layout.
        self.record(unsafe { System.alloc(layout) })
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: every successful allocation came from System.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if !self.charge(size, layout.align()) {
            return std::ptr::null_mut();
        }
        // SAFETY: forward the same live allocation, layout and valid size.
        self.record(unsafe { System.realloc(ptr, layout, size) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    fn system_refusal_also_invalidates_the_result() {
        // A valid Layout larger than the user address space. Both requests
        // fit the accounting budget, so the failure must come from System.
        let impossible = Layout::from_size_align(isize::MAX as usize, 1).unwrap();
        let small = Layout::from_size_align(1, 1).unwrap();
        for grow in [false, true] {
            let heap = WorkerAllocator::new();
            heap.limit(usize::MAX - 1);
            // SAFETY: layouts are valid and nonempty. On a failed realloc
            // the original allocation is still live and must be released.
            unsafe {
                if grow {
                    let ptr = heap.alloc(small);
                    assert!(!ptr.is_null());
                    assert!(heap.realloc(ptr, small, impossible.size()).is_null());
                    heap.dealloc(ptr, small);
                } else {
                    assert!(heap.alloc(impossible).is_null());
                }
            }
            assert!(heap.denied());
        }
    }

    #[test]
    fn failed_growth_preserves_the_original_and_never_resets_the_budget() {
        let heap = WorkerAllocator::new();
        let layout = Layout::from_size_align(32, 8).unwrap();
        heap.limit(128);
        // SAFETY: use one valid layout, check for successful allocation,
        // and release the original pointer after the refused realloc.
        unsafe {
            let ptr = heap.alloc_zeroed(layout);
            assert!(!ptr.is_null());
            assert!(!heap.denied());
            assert!(heap.realloc(ptr, layout, 256).is_null());
            assert_eq!(ptr.read(), 0);
            heap.dealloc(ptr, layout);
            heap.limit(1024);
            assert!(heap.alloc(layout).is_null());
        }
        assert!(heap.denied());
    }
}
