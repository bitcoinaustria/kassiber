//! `kassiber_cli::run` in process, against the stub and fake stores.

use std::io::Write;
use std::sync::{Arc, Mutex};

use kassiber_cli::{run, Environment, Streams};
use kassiber_runtime::fake::{FakeConfig, FakeStore};
use kassiber_runtime::store::{BookStore, StubStore};
use kassiber_runtime::BuildInfo;

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Captured {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

const BUILD: BuildInfo = BuildInfo {
    version: "0.22.78",
    channel: None,
    commit: None,
};

fn invoke(store: Arc<dyn BookStore>, env: &Environment, argv: &[&str]) -> (i32, String, String) {
    let out = Captured::default();
    let err = Captured::default();
    let argv: Vec<String> = argv.iter().map(|a| (*a).to_owned()).collect();
    let code = run(
        &argv,
        env,
        store,
        BUILD,
        Streams {
            stdin: Box::new(std::io::empty()),
            stdin_is_tty: false,
            stdout: Box::new(out.clone()),
            stdout_is_tty: false,
            stderr: Box::new(err.clone()),
            stderr_is_tty: false,
        },
    );
    (code, out.text(), err.text())
}

#[test]
fn journal_plain_registration_forwards_selectors_and_finishes_checkpoint() {
    let store = FakeStore::new(FakeConfig::default());
    let (code, out, err) = invoke(
        Arc::new(store.clone()),
        &Environment::default(),
        &[
            "--machine",
            "--data-root",
            "/disposable",
            "journals",
            "process",
            "--workspace",
            "chosen-workspace",
            "--profile",
            "chosen-profile",
        ],
    );
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
    assert!(out.contains("\"kind\": \"journals.process\""), "{out}");
    assert!(out.contains("\"workspace\": \"chosen-workspace\""), "{out}");
    assert!(out.contains("\"profile\": \"chosen-profile\""), "{out}");
    let events = store.events();
    let index = |event| events.iter().position(|e| e == event).unwrap();
    assert!(index("journals process") < index("journals checkpoint"));
    assert!(index("journals checkpoint") < index("close"));
}

#[test]
fn journal_auto_pair_registration_forwards_flag_and_finishes_checkpoint() {
    let store = FakeStore::new(FakeConfig::default());
    let (code, out, err) = invoke(
        Arc::new(store.clone()),
        &Environment::default(),
        &[
            "--machine",
            "--data-root",
            "/disposable",
            "journals",
            "process",
            "--auto-pair",
        ],
    );
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
    assert!(out.contains("\"auto_pair\": true"), "{out}");
    let events = store.events();
    let index = |event| events.iter().position(|e| e == event).unwrap();
    assert!(index("journals process") < index("journals checkpoint"));
    assert!(index("journals checkpoint") < index("close"));
}

#[test]
fn operator_bindings_are_checked_before_any_store_access() {
    let stray = Environment {
        operator_expected_project_identity: Some("x".into()),
        ..Environment::default()
    };
    let (code, out, _) = invoke(Arc::new(StubStore), &stray, &["--machine", "status"]);
    assert_eq!(code, 1);
    assert!(
        out.contains("\"code\": \"operator_project_binding_invalid\""),
        "{out}"
    );
    assert!(out.contains("only valid in a broker child"), "{out}");
    let child = Environment {
        operator_child: Some("1".into()),
        ..Environment::default()
    };
    let (_, out, _) = invoke(Arc::new(StubStore), &child, &["--machine", "status"]);
    assert!(
        out.contains("operator child project binding is missing"),
        "{out}"
    );
}
