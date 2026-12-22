//! hidapi's first use and every search run on one thread that never ends.
//!
//! On macOS hidapi keeps one global device manager on the run loop of the
//! thread that first used it, but does not keep that run loop alive. If the
//! thread has ended and a device was plugged in since, the next search on any
//! thread adds the device to freed memory and the app crashes.
use async_hwi::{coldcard, ledger::HidApi};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{OnceLock, mpsc},
};

type Task = Box<dyn FnOnce() + Send>;

/// Runs `task` on the enumeration thread and waits for its answer. `None` when
/// the thread could not start or the task panicked. Keep device sessions out
/// of here: a device waiting for its owner would hold up every other search.
fn on_hid_thread<T: Send + 'static>(task: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    static TASKS: OnceLock<mpsc::Sender<Task>> = OnceLock::new();
    let tasks = TASKS.get_or_init(|| {
        let (send, receive) = mpsc::channel::<Task>();
        // A failed spawn drops the receiver, so every later send reports it.
        let _ = std::thread::Builder::new()
            .name("usb-hid".into())
            .spawn(move || {
                for task in receive {
                    let _ = catch_unwind(AssertUnwindSafe(task));
                }
            });
        send
    });
    let (send, receive) = mpsc::channel();
    tasks
        .send(Box::new(move || {
            let _ = send.send(task());
        }))
        .ok()?;
    receive.recv().ok()
}

/// The HID devices connected right now.
pub(super) fn devices() -> Option<HidApi> {
    on_hid_thread(|| HidApi::new().ok())?
}

/// The connected COLDCARDs. Opening one searches again on the caller's thread,
/// which is safe once this call has bound hidapi to the lasting thread.
pub(super) fn coldcards() -> Option<(
    coldcard::api::Api<'static>,
    Vec<coldcard::api::SerialNumber>,
)> {
    on_hid_thread(|| {
        let mut api = coldcard::api::Api::new().ok()?;
        let serials = api.detect().ok()?;
        Some((api, serials))
    })?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_task_runs_on_one_lasting_thread_even_after_a_panic() {
        let id = || std::thread::current().id();
        let from_new_thread = move || {
            std::thread::spawn(move || on_hid_thread(id))
                .join()
                .unwrap()
        };
        let first = from_new_thread().unwrap();
        assert_ne!(first, std::thread::current().id());
        assert!(on_hid_thread(|| -> () { panic!("a failed enumeration") }).is_none());
        assert_eq!(from_new_thread(), Some(first));
    }
}
