//! Setup writes wait for another connection's writer; setup reads never do.
//!
//! Waiting is observed through the setup connection's busy handler, not the
//! wall clock: the holder keeps the writer until that connection has asked
//! SQLite to wait for it, so the outcome does not depend on machine load. A
//! deferred opener would fail at once without consulting the handler (see
//! `kassiber_store::write_lock`), which fails the write test.
mod support;
use kassiber_envelope::{dict, s};
use kassiber_pyjson::Value;
use kassiber_store::{Book, OpenOptions};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use support::*;

/// Busy-handler calls on the setup connection; one counter per test because
/// the tests run in parallel.
static WRITE_WAITS: AtomicUsize = AtomicUsize::new(0);
static READ_WAITS: AtomicUsize = AtomicUsize::new(0);

/// Retry after a short pause, like a busy timeout; give up after about ten
/// seconds so a writer that is never released fails instead of hanging.
fn count_write_wait(retries: i32) -> bool {
    WRITE_WAITS.fetch_add(1, SeqCst);
    thread::sleep(Duration::from_millis(1));
    retries < 10_000
}

/// A read must never wait: count the call and give up at once.
fn count_read_wait(_: i32) -> bool {
    READ_WAITS.fetch_add(1, SeqCst);
    false
}

/// Hold another connection's writer lock until `release` returns.
fn hold_writer(f: &Fixture, release: impl FnOnce() + Send + 'static) -> thread::JoinHandle<()> {
    let root = f._root.path().join("data");
    let (held, wait) = mpsc::channel();
    let holder = thread::spawn(move || {
        let other = Book::open(&root, OpenOptions::default()).unwrap();
        other.connection().execute_batch("BEGIN IMMEDIATE").unwrap();
        held.send(()).unwrap();
        release();
        other.connection().execute_batch("COMMIT").unwrap();
    });
    wait.recv().unwrap();
    holder
}

#[test]
fn setup_writes_wait_for_a_held_writer() {
    let mut f = Fixture::seed();
    f.book
        .connection_mut()
        .busy_handler(Some(count_write_wait))
        .unwrap();
    let profile = || {
        dict([
            ("label", s("Held book")),
            ("workspace", s("Main")),
            ("fiat_currency", s("USD")),
            ("tax_country", s("generic")),
            ("tax_long_term_days", Value::Int(365.into())),
        ])
    };
    for (op, args) in [
        ("workspaces.create", dict([("label", s("Held"))])),
        ("ui.workspace.create", dict([("label", s("Held desktop"))])),
        // These read (resolve their scope) before they write.
        ("profiles.create", profile()),
        (
            "accounts.create",
            dict([
                ("code", s("held")),
                ("label", s("Held")),
                ("type", s("asset")),
            ]),
        ),
    ] {
        WRITE_WAITS.store(0, SeqCst);
        // Released only once the setup connection waits for the writer.
        let holder = hold_writer(&f, || {
            while WRITE_WAITS.load(SeqCst) == 0 {
                thread::sleep(Duration::from_millis(1));
            }
        });
        f.run(op, args);
        assert!(
            WRITE_WAITS.load(SeqCst) > 0,
            "{op} did not wait for the writer"
        );
        holder.join().unwrap();
    }
}

#[test]
fn setup_reads_do_not_wait_behind_a_writer() {
    let mut f = Fixture::seed();
    f.book
        .connection_mut()
        .busy_handler(Some(count_read_wait))
        .unwrap();
    let (release, released) = mpsc::channel::<()>();
    let holder = hold_writer(&f, move || released.recv().unwrap());
    for op in ["workspaces.list", "profiles.list", "context.show"] {
        f.run(op, dict::<&str>([]));
    }
    assert_eq!(
        READ_WAITS.load(SeqCst),
        0,
        "a setup read waited for the writer"
    );
    release.send(()).unwrap();
    holder.join().unwrap();
}
