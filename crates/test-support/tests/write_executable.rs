#![cfg(unix)]

use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use kassiber_test_support::write_executable;

#[test]
fn a_written_script_runs_while_other_threads_fork() {
    let dir = tempfile::tempdir().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let forkers: Vec<_> = (0..4)
        .map(|_| {
            let stop = stop.clone();
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    Command::new("/bin/sh").arg("-c").arg(":").status().unwrap();
                }
            })
        })
        .collect();
    let runs = (0..50).map(|n| {
        let script = dir.path().join(format!("script-{n}"));
        write_executable(&script, format!("#!/bin/sh\necho {n}\n")).unwrap();
        Command::new(&script).output()
    });
    let failures: Vec<_> = runs.filter_map(Result::err).collect();
    stop.store(true, Ordering::Relaxed);
    for forker in forkers {
        forker.join().unwrap();
    }
    assert!(failures.is_empty(), "{failures:?}");
}
