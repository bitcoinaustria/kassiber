//! `kassiber --operator-broker-server` end to end: the Rust client against
//! the Rust broker, whose children are this binary (the real-child cases of
//! `tests/test_operator_service.py` and `tests/test_operator_integration.py`).
//!
//! Every broker runs in a disposable 0700 runtime directory through the
//! gated test override, with the integration fixture's login-session guard
//! (`KASSIBER_RUST_TEST_OPERATOR_SESSION=fixture`) and an isolated owner
//! root. HOME is left alone; books are explicit `--data-root`s.
#![cfg(all(unix, feature = "test-harness"))]

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use kassiber_operator::client::{BrokerClient, Host, PreparedArguments, SubmitOptions, SystemHost};
use kassiber_operator::runtime::Runtime;
use kassiber_pyjson::{PyStr, Value};

const PASSPHRASE: &str = "correct horse battery staple";

/// The binary under test; every process these tests start.
fn binary() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kassiber"));
    command.env_remove("KASSIBER_RUST_TEST_FAKE_STORE");
    command
}

struct Broker {
    runtime_dir: tempfile::TempDir,
    owners: tempfile::TempDir,
    process: Option<Child>,
}

fn private_dir(prefix: &str) -> tempfile::TempDir {
    let dir = tempfile::Builder::new().prefix(prefix).tempdir().unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

impl Broker {
    fn environment(&self, command: &mut Command) {
        command
            .env("KASSIBER_OPERATOR_RUNTIME_DIR", self.runtime_dir.path())
            .env("KASSIBER_OPERATOR_ALLOW_TEST_RUNTIME_DIR", "1")
            .env("XDG_RUNTIME_DIR", self.runtime_dir.path())
            .env("KASSIBER_RUST_TEST_OPERATOR_SESSION", "fixture")
            .env("KASSIBER_RUST_TEST_OWNER_ROOT", self.owners.path())
            // A disposable app-data root: no child resolves the account's.
            .env("XDG_DATA_HOME", self.owners.path().join("xdg-data"))
            // Broker children read the agent preference the desktop writes.
            .env("KASSIBER_AGENT_ACCESS_FILE", self.agent_access_file())
            .env("KASSIBER_TEST_NO_EGRESS", "strict")
            .env_remove("KASSIBER_NO_EGRESS")
            .env_remove("KASSIBER_OPERATOR_DIRECT")
            .env_remove("KASSIBER_OPERATOR_CHILD");
    }

    fn command(&self) -> Command {
        let mut command = binary();
        command.arg("--operator-broker-server");
        self.environment(&mut command);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        command
    }

    fn start() -> Broker {
        let mut broker = Broker {
            runtime_dir: private_dir("kb-rt-"),
            owners: private_dir("kb-own-"),
            process: None,
        };
        broker.process = Some(broker.command().spawn().unwrap());
        broker.wait_for_ping();
        broker
    }

    /// The external-agent preference every process of this broker reads.
    fn agent_access_file(&self) -> PathBuf {
        self.owners.path().join("agent-access.json")
    }

    fn runtime(&self) -> Runtime {
        Runtime {
            account_home: None,
            override_dir: Some(self.runtime_dir.path().as_os_str().to_owned()),
            override_gate: Some("1".into()),
            frozen: false,
        }
    }

    /// A client of this broker's build (the Python integration switch does
    /// the same: the test process is not the broker's executable).
    fn client(&self) -> BrokerClient<SystemHost> {
        let probe = BrokerClient::new(SystemHost {
            runtime: self.runtime(),
            build: Value::Null,
            executable: PathBuf::from(env!("CARGO_BIN_EXE_kassiber")),
        });
        let build = get(&probe.ping().unwrap(), "build").clone();
        BrokerClient::new(SystemHost {
            runtime: self.runtime(),
            build,
            executable: PathBuf::from(env!("CARGO_BIN_EXE_kassiber")),
        })
    }

    fn wait_for_ping(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(20);
        let probe = BrokerClient::new(SystemHost {
            runtime: self.runtime(),
            build: Value::Null,
            executable: PathBuf::from(env!("CARGO_BIN_EXE_kassiber")),
        });
        while probe.ping().is_err() {
            if let Some(status) = self.process.as_mut().unwrap().try_wait().unwrap() {
                let mut stderr = String::new();
                use std::io::Read;
                self.process
                    .as_mut()
                    .unwrap()
                    .stderr
                    .take()
                    .unwrap()
                    .read_to_string(&mut stderr)
                    .unwrap();
                panic!("the broker exited before rendezvous ({status}): {stderr}");
            }
            assert!(Instant::now() < deadline, "the broker did not rendezvous");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// A direct run of this binary on the book, with the passphrase on
    /// stdin as descriptor 0.
    fn direct(&self, data_root: &Path, args: &[&str]) -> Output {
        self.direct_with(data_root, PASSPHRASE, args)
    }

    /// A direct run that bypasses brokered routing, as Python's tests open
    /// the database themselves.
    fn direct_with(&self, data_root: &Path, passphrase: &str, args: &[&str]) -> Output {
        let mut command = binary();
        command
            .arg("--data-root")
            .arg(data_root)
            .args(["--machine", "--db-passphrase-fd", "0"])
            .args(args);
        self.environment(&mut command);
        command
            .env("KASSIBER_OPERATOR_DIRECT", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(passphrase.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }
}

impl Drop for Broker {
    fn drop(&mut self) {
        if let Some(mut process) = self.process.take() {
            let _ = process.kill();
            let _ = process.wait();
        }
    }
}

fn get<'a>(value: &'a Value, key: &str) -> &'a Value {
    kassiber_envelope::get(value, key).unwrap_or_else(|| panic!("{key} missing in {value:?}"))
}

fn text(value: &Value, key: &str) -> String {
    kassiber_envelope::py_str(get(value, key))
}

fn json(text: &str) -> Value {
    kassiber_pytext::loads(text).unwrap_or_else(|_| panic!("not JSON: {text}"))
}

/// An encrypted book with one workspace and one profile; their ids.
fn book(broker: &Broker) -> (tempfile::TempDir, String, String) {
    let data_root = tempfile::tempdir().unwrap();
    kassiber_store::encryption::create_empty_database(
        &kassiber_paths::resolve_database_path(data_root.path()),
        PASSPHRASE,
    )
    .unwrap();
    let workspace = broker.direct(data_root.path(), &["workspaces", "create", "Workspace A"]);
    assert!(workspace.status.success(), "{workspace:?}");
    let workspace = text(
        get(&json(&String::from_utf8_lossy(&workspace.stdout)), "data"),
        "id",
    );
    let profile = broker.direct(
        data_root.path(),
        &[
            "profiles",
            "create",
            "--workspace",
            &workspace,
            "--fiat-currency",
            "EUR",
            "Book A",
        ],
    );
    assert!(profile.status.success(), "{profile:?}");
    let profile = text(
        get(&json(&String::from_utf8_lossy(&profile.stdout)), "data"),
        "id",
    );
    (data_root, workspace, profile)
}

fn root(dir: &tempfile::TempDir) -> String {
    dir.path().to_string_lossy().into_owned()
}

fn argv(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

fn unlock(client: &BrokerClient<SystemHost>, data_root: &str, passphrase: &str) -> Value {
    client
        .unlock(
            data_root,
            passphrase.as_bytes(),
            None,
            "accounting_decisions",
            "password",
            false,
            None,
            None,
        )
        .unwrap()
}

fn run<H: Host>(
    client: &BrokerClient<H>,
    data_root: &str,
    prepared: &PreparedArguments,
    admin: Option<&[u8]>,
) -> Value {
    let accepted = client
        .submit(data_root, prepared, admin, &SubmitOptions::new())
        .unwrap();
    let id = match get(&accepted, "operation_id") {
        Value::Str(id) => id.clone(),
        other => panic!("operation id {other:?}"),
    };
    client.wait(&id).unwrap()
}

#[test]
fn password_unlock_submit_status_and_lock() {
    let broker = Broker::start();
    let (data_root, workspace, profile) = book(&broker);
    let client = broker.client();
    let unlocked = unlock(&client, &root(&data_root), PASSPHRASE);
    assert_eq!(text(&unlocked, "lease"), "unlocked");
    assert_eq!(text(&unlocked, "authentication_method"), "password");
    assert!(!format!("{unlocked:?}").contains(&root(&data_root)));
    let status = run(
        &client,
        &root(&data_root),
        &PreparedArguments::new(argv(&[
            "--data-root",
            &root(&data_root),
            "--machine",
            "status",
        ])),
        None,
    );
    assert_eq!(text(&status, "state"), "completed", "{status:?}");
    let stdout = text(&status, "stdout");
    assert_eq!(text(&json(&stdout), "kind"), "status");
    assert!(!stdout.contains(PASSPHRASE));
    assert!(!text(&status, "stderr").contains(PASSPHRASE));
    let second = broker.client();
    let profiles = run(
        &second,
        &root(&data_root),
        &PreparedArguments::new(argv(&[
            "--data-root",
            &root(&data_root),
            "--machine",
            "profiles",
            "get",
            "--workspace",
            &workspace,
            "--profile",
            &profile,
        ])),
        None,
    );
    assert_eq!(text(&profiles, "state"), "completed", "{profiles:?}");
    assert_eq!(
        text(get(&json(&text(&profiles, "stdout")), "data"), "id"),
        profile
    );
    let locked = client.lock(&root(&data_root), None, false).unwrap();
    assert_eq!(get(&locked, "locked"), &Value::Bool(true));
    assert_eq!(
        text(&client.status(Some(&root(&data_root))).unwrap(), "lease"),
        "locked"
    );
}

#[test]
fn large_command_secrets_are_fed_concurrently() {
    let broker = Broker::start();
    let (data_root, _, _) = book(&broker);
    let client = broker.client();
    unlock(&client, &root(&data_root), PASSPHRASE);
    let mut prepared = PreparedArguments::new(argv(&[
        "--data-root",
        &root(&data_root),
        "--machine",
        "backends",
        "create",
        "multi-secret",
        "--kind",
        "esplora",
        "--url",
        "http://127.0.0.1:3002",
        "--token-fd",
        "broker-secret-token",
        "--auth-header-fd",
        "broker-secret-auth-header",
    ]));
    prepared.secrets = vec![
        (
            "broker-secret-token".into(),
            zeroize::Zeroizing::new(vec![b't'; 5000]),
        ),
        (
            "broker-secret-auth-header".into(),
            zeroize::Zeroizing::new(vec![b'a'; 5000]),
        ),
    ];
    let completed = run(&client, &root(&data_root), &prepared, None);
    assert_eq!(text(&completed, "state"), "completed", "{completed:?}");
    assert!(!text(&completed, "stdout").contains(&"t".repeat(100)));
}

#[test]
fn brokered_passphrase_rotation_revokes_the_stale_lease() {
    let broker = Broker::start();
    let (data_root, _, _) = book(&broker);
    let client = broker.client();
    unlock(&client, &root(&data_root), PASSPHRASE);
    let mut prepared = PreparedArguments::new(argv(&[
        "--machine",
        "secrets",
        "change-passphrase",
        "--new-passphrase-fd",
        "broker-secret-new-passphrase",
    ]));
    prepared.secrets = vec![(
        "broker-secret-new-passphrase".into(),
        zeroize::Zeroizing::new(b"new correct horse battery staple".to_vec()),
    )];
    let completed = run(
        &client,
        &root(&data_root),
        &prepared,
        Some(PASSPHRASE.as_bytes()),
    );
    assert_eq!(text(&completed, "state"), "completed", "{completed:?}");
    assert_eq!(
        text(&client.status(Some(&root(&data_root))).unwrap(), "lease"),
        "locked"
    );
    assert!(!broker
        .direct(data_root.path(), &["status"])
        .status
        .success());
}

#[test]
fn admin_work_needs_fresh_authentication_and_reports_typed_errors() {
    let broker = Broker::start();
    let (data_root, _, _) = book(&broker);
    let client = broker.client();
    unlock(&client, &root(&data_root), PASSPHRASE);
    let prepared = PreparedArguments::new(argv(&["--machine", "secrets", "verify"]));
    let error = client
        .submit(
            &root(&data_root),
            &prepared,
            Some(b"wrong passphrase"),
            &SubmitOptions::new(),
        )
        .unwrap_err();
    assert_eq!(error.code(), Some("unlock_failed"));
    let verified = run(
        &client,
        &root(&data_root),
        &prepared,
        Some(PASSPHRASE.as_bytes()),
    );
    assert_eq!(text(&verified, "state"), "completed", "{verified:?}");
    // Scope is required, the lease grants nothing admin, and a command for
    // another project is refused.
    let error = client
        .submit(
            &root(&data_root),
            &PreparedArguments::new(argv(&["--machine", "transactions", "list"])),
            None,
            &SubmitOptions::new(),
        )
        .unwrap_err();
    assert_eq!(error.code(), Some("operator_scope_required"));
    let other = tempfile::tempdir().unwrap();
    let error = client
        .submit(
            &root(&data_root),
            &PreparedArguments::new(argv(&["--data-root", &root(&other), "--machine", "status"])),
            None,
            &SubmitOptions::new(),
        )
        .unwrap_err();
    assert_eq!(error.code(), Some("operator_project_mismatch"));
    let details = format!("{:?}", error.app().unwrap().details);
    assert!(!details.contains(&root(&other)) && !details.contains(&root(&data_root)));
}

#[test]
fn two_projects_and_their_books_remain_independent() {
    let broker = Broker::start();
    let (first, first_workspace, first_profile) = book(&broker);
    let (second, second_workspace, second_profile) = book(&broker);
    let client = broker.client();
    let one = unlock(&client, &root(&first), PASSPHRASE);
    let two = unlock(&client, &root(&second), PASSPHRASE);
    assert_ne!(text(&one, "project"), text(&two, "project"));
    for (data_root, workspace, profile) in [
        (&first, &first_workspace, &first_profile),
        (&second, &second_workspace, &second_profile),
    ] {
        let completed = run(
            &client,
            &root(data_root),
            &PreparedArguments::new(argv(&[
                "--data-root",
                &root(data_root),
                "--machine",
                "profiles",
                "get",
                "--workspace",
                workspace,
                "--profile",
                profile,
            ])),
            None,
        );
        assert_eq!(text(&completed, "state"), "completed");
        assert_eq!(
            text(get(&json(&text(&completed, "stdout")), "data"), "id"),
            **profile
        );
    }
    client.lock(&root(&first), None, false).unwrap();
    assert_eq!(
        text(&client.status(Some(&root(&first))).unwrap(), "lease"),
        "locked"
    );
    assert_eq!(
        text(&client.status(Some(&root(&second))).unwrap(), "lease"),
        "unlocked"
    );
    let all = client.status(None).unwrap();
    match get(&all, "leases") {
        Value::List(leases) => assert_eq!(leases.len(), 1),
        other => panic!("{other:?}"),
    }
}

#[test]
fn simultaneous_startup_elects_one_broker() {
    let mut broker = Broker {
        runtime_dir: private_dir("kb-rt-"),
        owners: private_dir("kb-own-"),
        process: None,
    };
    let mut brokers: Vec<Child> = (0..2).map(|_| broker.command().spawn().unwrap()).collect();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut loser = None;
    while loser.is_none() && Instant::now() < deadline {
        for (index, child) in brokers.iter_mut().enumerate() {
            if let Some(status) = child.try_wait().unwrap() {
                loser = Some((index, status));
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let (index, status) = loser.expect("one broker should lose the election");
    assert_eq!(status.code(), Some(1));
    let survivor = brokers.remove(1 - index);
    broker.process = Some(survivor);
    broker.wait_for_ping();
    // A managed candidate reports a lost election separately from a
    // permanent startup failure, so the parent can retry if the winner exits.
    let contender = broker
        .command()
        .env("KASSIBER_DESKTOP_AGENT_BROKER", "1")
        .output()
        .unwrap();
    assert_eq!(contender.status.code(), Some(75));
}

#[test]
fn a_child_refuses_a_database_whose_identity_changed() {
    let broker = Broker::start();
    let (data_root, _, _) = book(&broker);
    let canonical = std::fs::canonicalize(data_root.path()).unwrap();
    let project = kassiber_ownership::OwnerNamespace::isolated(broker.owners.path().to_owned())
        .canonical_project(&canonical)
        .unwrap();
    for (expected_identity, code) in [
        (&"f".repeat(32), "operator_project_replaced"),
        (&"0".repeat(32), "operator_project_replaced"),
    ] {
        let mut command = binary();
        broker.environment(&mut command);
        command
            .env("KASSIBER_OPERATOR_DIRECT", "1")
            .env("KASSIBER_OPERATOR_CHILD", "1")
            .env(
                "KASSIBER_OPERATOR_EXPECTED_PROJECT_IDENTITY",
                &project.identity,
            )
            .env(
                "KASSIBER_OPERATOR_EXPECTED_DATABASE_IDENTITY",
                expected_identity,
            )
            .arg("--data-root")
            .arg(&canonical)
            .args([
                "--machine",
                "--db-passphrase-fd",
                "0",
                "secrets",
                "forget-unlock",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(PASSPHRASE.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        let envelope = json(&String::from_utf8_lossy(&output.stdout));
        assert_eq!(text(get(&envelope, "error"), "code"), code, "{envelope:?}");
    }
    // A project binding naming another file is refused before anything opens.
    let mut command = binary();
    broker.environment(&mut command);
    let output = command
        .env("KASSIBER_OPERATOR_DIRECT", "1")
        .env("KASSIBER_OPERATOR_CHILD", "1")
        .env(
            "KASSIBER_OPERATOR_EXPECTED_PROJECT_IDENTITY",
            "a".repeat(64),
        )
        .env(
            "KASSIBER_OPERATOR_EXPECTED_DATABASE_IDENTITY",
            "a".repeat(32),
        )
        .arg("--data-root")
        .arg(&canonical)
        .args(["--machine", "status"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let envelope = json(&String::from_utf8_lossy(&output.stdout));
    assert_eq!(
        text(get(&envelope, "error"), "code"),
        "operator_project_replaced"
    );
    assert_eq!(
        text(get(get(&envelope, "error"), "details"), "project"),
        project.public_id
    );
    // A vanished caller directory is reported on stdout, never written to
    // a relative --output.
    let output = binary()
        .env("KASSIBER_OPERATOR_CHILD", "1")
        .env("KASSIBER_OPERATOR_DIRECT", "1")
        .env(
            "KASSIBER_OPERATOR_WORKING_DIRECTORY",
            data_root.path().join("gone"),
        )
        .env(
            "KASSIBER_OPERATOR_EXPECTED_PROJECT_IDENTITY",
            &project.identity,
        )
        .env(
            "KASSIBER_OPERATOR_EXPECTED_DATABASE_IDENTITY",
            "a".repeat(32),
        )
        .arg("--data-root")
        .arg(&canonical)
        .args(["--machine", "--output", "out.json", "status"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let envelope = json(&String::from_utf8_lossy(&output.stdout));
    assert_eq!(
        text(get(&envelope, "error"), "code"),
        "operator_working_directory_unavailable"
    );
    let _ = PyStr::from("");
}

#[test]
fn brokered_rotation_cannot_break_a_live_desktop_owner() {
    let broker = Broker::start();
    let (data_root, _, _) = book(&broker);
    let namespace = kassiber_ownership::OwnerNamespace::isolated(broker.owners.path().to_owned());
    let project = namespace
        .canonical_project(&std::fs::canonicalize(data_root.path()).unwrap())
        .unwrap();
    let desktop = namespace
        .acquire(project, kassiber_ownership::OwnerKind::Desktop, "desktop")
        .unwrap();
    let client = broker.client();
    unlock(&client, &root(&data_root), PASSPHRASE);
    let mut prepared = PreparedArguments::new(argv(&[
        "--machine",
        "secrets",
        "change-passphrase",
        "--new-passphrase-fd",
        "broker-secret-new-passphrase",
    ]));
    prepared.secrets = vec![(
        "broker-secret-new-passphrase".into(),
        zeroize::Zeroizing::new(b"new correct horse battery staple".to_vec()),
    )];
    let completed = run(
        &client,
        &root(&data_root),
        &prepared,
        Some(PASSPHRASE.as_bytes()),
    );
    // A mutation's failure is unproven, so it is result_unknown; the old
    // passphrase still opens the book.
    assert_eq!(text(&completed, "state"), "result_unknown", "{completed:?}");
    assert_eq!(text(&json(&text(&completed, "stdout")), "kind"), "error");
    drop(desktop);
    assert!(broker
        .direct(data_root.path(), &["status"])
        .status
        .success());
}

// ----- R6-3: the operator leaves, brokered routing and agent access -----

/// The binary as a CLI against this broker, with `stdin` on descriptor 0.
fn cli(broker: &Broker, args: &[&str], stdin: &[u8]) -> Output {
    let mut command = binary();
    command.args(args);
    broker.environment(&mut command);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    child.stdin.take().unwrap().write_all(stdin).unwrap();
    child.wait_with_output().unwrap()
}

fn stdout_json(output: &Output) -> Value {
    json(&String::from_utf8_lossy(&output.stdout))
}

fn error_code(output: &Output) -> String {
    text(get(&stdout_json(output), "error"), "code")
}

#[test]
fn operator_leaves_unlock_route_and_lock_through_the_broker() {
    let broker = Broker::start();
    let (data_root, _, _) = book(&broker);
    let data_root = root(&data_root);
    let pw = PASSPHRASE.as_bytes();
    let machine = |args: &[&str]| {
        let mut full = vec!["--data-root", data_root.as_str(), "--machine"];
        full.extend_from_slice(args);
        full.into_iter().map(str::to_owned).collect::<Vec<_>>()
    };
    let run_cli = |args: &[&str], stdin: &[u8]| {
        let args = machine(args);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        cli(&broker, &args, stdin)
    };

    let status = run_cli(&["operator", "status"], b"");
    assert!(status.status.success(), "{status:?}");
    let data = get(&stdout_json(&status), "data").clone();
    assert_eq!(text(&data, "broker"), "running");
    assert_eq!(text(&data, "lease"), "locked");
    assert_eq!(text(get(&data, "mode"), "effective"), "manual");
    assert_eq!(get(&data, "same_build"), &Value::Bool(true));
    assert!(!String::from_utf8_lossy(&status.stdout).contains(&data_root));

    // Machines never get a prompt.
    let refused = run_cli(&["operator", "unlock"], b"");
    assert_eq!(error_code(&refused), "interaction_required");
    assert_eq!(
        text(
            get(get(&stdout_json(&refused), "error"), "details"),
            "reason"
        ),
        "fresh_local_authentication"
    );
    let refused = run_cli(&["operator", "unlock", "--auth", "touch-id"], b"");
    assert_eq!(error_code(&refused), "interaction_required");

    let mode = run_cli(
        &["operator", "mode", "brokered", "--passphrase-fd", "0"],
        pw,
    );
    assert!(mode.status.success(), "{mode:?}");
    assert_eq!(text(get(&stdout_json(&mode), "data"), "mode"), "brokered");

    // An ordinary command now needs a lease and never starts or reaches
    // another broker.
    let no_lease = run_cli(&["status"], b"");
    assert_eq!(no_lease.status.code(), Some(1));
    assert_eq!(error_code(&no_lease), "interaction_required");
    assert_eq!(
        text(
            get(get(&stdout_json(&no_lease), "error"), "details"),
            "reason"
        ),
        "operator_lease_required"
    );
    assert!(no_lease.stderr.is_empty());

    // Even a book-independent file preview goes through broker admission.
    let preview = run_cli(
        &["wallets", "inbox-preview", "--path", "missing-export"],
        b"",
    );
    assert_eq!(error_code(&preview), "interaction_required");
    assert_eq!(
        text(
            get(get(&stdout_json(&preview), "error"), "details"),
            "reason"
        ),
        "operator_lease_required"
    );

    let unlocked = run_cli(
        &[
            "operator",
            "unlock",
            "--passphrase-fd",
            "0",
            "--capability",
            "read",
            "--duration",
            "30m",
        ],
        pw,
    );
    assert!(unlocked.status.success(), "{unlocked:?}");
    let lease = get(&stdout_json(&unlocked), "data").clone();
    assert_eq!(text(&lease, "lease"), "unlocked");
    assert_eq!(get(&lease, "duration_seconds"), &Value::from(1800));
    // A duration beyond the timestamp range reaches the broker exactly.
    let too_long = run_cli(
        &[
            "operator",
            "unlock",
            "--passphrase-fd",
            "0",
            "--duration",
            "99999999999999999999d",
        ],
        pw,
    );
    assert_eq!(error_code(&too_long), "operator_invalid_duration");

    // Brokered: the child's envelope on stdout, one accepted event on stderr.
    let brokered = run_cli(&["status"], b"");
    assert!(brokered.status.success(), "{brokered:?}");
    assert_eq!(text(&stdout_json(&brokered), "kind"), "status");
    let event = json(String::from_utf8_lossy(&brokered.stderr).trim_end());
    assert_eq!(text(&event, "kind"), "operator.operation.accepted");
    let operation_id = text(get(&event, "data"), "operation_id");
    assert_eq!(text(get(&event, "data"), "state"), "queued");
    assert!(String::from_utf8_lossy(&brokered.stderr).ends_with("}\n"));
    let direct = broker.direct(Path::new(&data_root), &["status"]);
    assert_eq!(brokered.stdout, direct.stdout);
    let table = cli(&broker, &["--data-root", &data_root, "status"], b"");
    assert!(table.status.success(), "{table:?}");
    assert!(String::from_utf8_lossy(&table.stderr).starts_with("operator operation accepted: "));
    assert!(String::from_utf8_lossy(&table.stdout).starts_with("field "));

    let operation = run_cli(&["operator", "operation", "status", &operation_id], b"");
    assert_eq!(
        text(get(&stdout_json(&operation), "data"), "state"),
        "completed"
    );
    let cancel = run_cli(&["operator", "operation", "cancel", &operation_id], b"");
    assert_eq!(
        text(&stdout_json(&cancel), "kind"),
        "operator.operation.cancel"
    );

    // Admin work needs fresh authentication through its own descriptor.
    let admin = run_cli(&["secrets", "verify"], b"");
    assert_eq!(error_code(&admin), "interaction_required");
    assert!(text(get(&stdout_json(&admin), "error"), "hint").contains("--operator-auth-fd"));
    let admin = run_cli(&["--operator-auth-fd", "0", "secrets", "verify"], pw);
    assert!(admin.status.success(), "{admin:?}");
    assert_eq!(text(&stdout_json(&admin), "kind"), "secrets.verify");

    let locked = run_cli(&["operator", "lock"], b"");
    assert_eq!(
        get(get(&stdout_json(&locked), "data"), "locked"),
        &Value::Bool(true)
    );
    let manual = run_cli(&["operator", "mode", "manual", "--passphrase-fd", "0"], pw);
    assert!(manual.status.success(), "{manual:?}");
    let stop = cli(&broker, &["--machine", "operator", "stop"], b"");
    assert_eq!(text(get(&stdout_json(&stop), "data"), "broker"), "stopping");
    // Once it has exited, stopping again finds nothing to stop.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let stopped = cli(&broker, &["--machine", "operator", "stop"], b"");
        let reply = stdout_json(&stopped);
        if kassiber_envelope::get(&reply, "data")
            .is_some_and(|data| text(data, "broker") == "stopped")
        {
            break;
        }
        assert!(Instant::now() < deadline, "{stopped:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `kassiber daemon` on one book with this broker's environment.
struct DesktopDaemon {
    child: Child,
    stdin: std::process::ChildStdin,
    stdout: std::io::BufReader<std::process::ChildStdout>,
    next: u32,
}

impl DesktopDaemon {
    fn start(broker: &Broker, data_root: &str, access_file: &Path) -> Self {
        let mut command = binary();
        command.args(["--data-root", data_root, "daemon"]);
        broker.environment(&mut command);
        command
            .env("KASSIBER_AGENT_ACCESS_FILE", access_file)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command.spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut ready = String::new();
        std::io::BufRead::read_line(&mut stdout, &mut ready).unwrap();
        let ready = json(&ready);
        assert_eq!(text(&ready, "kind"), "daemon.ready");
        let kinds = format!("{:?}", get(get(&ready, "data"), "supported_kinds"));
        assert!(kinds.contains("ui.agent_access.pairing"), "{kinds}");
        DesktopDaemon {
            child,
            stdin,
            stdout,
            next: 0,
        }
    }

    fn request(&mut self, kind: &str, args: &str) -> Value {
        self.next += 1;
        let id = format!("r{}", self.next);
        writeln!(
            self.stdin,
            "{{\"request_id\": \"{id}\", \"kind\": \"{kind}\", \"args\": {args}}}"
        )
        .unwrap();
        loop {
            let mut line = String::new();
            assert!(std::io::BufRead::read_line(&mut self.stdout, &mut line).unwrap() > 0);
            let record = json(&line);
            if kassiber_envelope::get(&record, "request_id") == Some(&Value::from(id.as_str())) {
                return record;
            }
        }
    }

    fn data(&mut self, kind: &str, args: &str) -> Value {
        let record = self.request(kind, args);
        assert_eq!(text(&record, "kind"), kind, "{record:?}");
        get(&record, "data").clone()
    }
}

impl Drop for DesktopDaemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn desktop_agent_access_grants_pairs_and_ends_with_the_desktop_session() {
    let broker = Broker::start();
    let (data_root, workspace, profile) = book(&broker);
    let data_root = root(&data_root);
    let config = private_dir("kb-cfg-");
    let access_file = config.path().join("agent-access.json");
    let mut daemon = DesktopDaemon::start(&broker, &data_root, &access_file);

    // Nothing is open yet, and agents are off: status reads memory only.
    let status = daemon.data("ui.agent_access.status", "{\"refresh\": true}");
    assert_eq!(get(&status, "mcp_available"), &Value::Bool(false));
    assert_eq!(text(&status, "reason"), "mcp_disabled");
    assert_eq!(get(get(&status, "session"), "needed"), &Value::Bool(false));
    let refused = daemon.request("ui.agent_access.unlock", "{}");
    assert_eq!(text(get(&refused, "error"), "code"), "mcp_disabled");
    daemon.data(
        "daemon.unlock",
        &format!("{{\"auth_response\": {{\"passphrase_secret\": \"{PASSPHRASE}\"}}}}"),
    );
    let configured = daemon.data("ui.agent_access.configure", "{\"mcp_enabled\": true}");
    assert_eq!(get(&configured, "mcp_available"), &Value::Bool(true));
    assert_eq!(
        std::fs::read(&access_file).unwrap(),
        b"{\"ai_features_enabled\": null, \"mcp_enabled\": true, \"schema_version\": 1}\n"
    );
    assert_eq!(
        get(get(&configured, "session"), "needed"),
        &Value::Bool(true)
    );

    // A terminal's lease is someone else's session: never replaced.
    let client = broker.client();
    unlock(&client, &data_root, PASSPHRASE);
    let existing = daemon.data("ui.agent_access.unlock", "{}");
    assert_eq!(
        get(get(&existing, "session"), "existing_lease"),
        &Value::Bool(true)
    );
    assert_eq!(
        get(get(&existing, "session"), "active"),
        &Value::Bool(false)
    );
    let terminal = client.status(Some(&data_root)).unwrap();
    assert_eq!(text(&terminal, "capability"), "accounting_decisions");
    assert_eq!(get(&terminal, "agent_scope"), &Value::Bool(false));
    client.lock(&data_root, None, false).unwrap();
    // The terminal grant bound the book to brokered; go back to manual so
    // the desktop grant is the one that replaces it.
    client
        .set_mode(&data_root, "manual", PASSPHRASE.as_bytes())
        .unwrap();

    let granted = daemon.data("ui.agent_access.unlock", "{}");
    let session = get(&granted, "session");
    assert_eq!(get(session, "active"), &Value::Bool(true));
    assert_eq!(get(session, "idle_timeout_seconds"), &Value::from(900));
    let lease = client.status(Some(&data_root)).unwrap();
    assert_eq!(text(&lease, "capability"), "read");
    assert_eq!(get(&lease, "duration_seconds"), &Value::from(8 * 60 * 60));
    assert_eq!(get(&lease, "agent_scope"), &Value::Bool(true));
    assert_eq!(
        get(get(&lease, "agent"), "idle_timeout_seconds"),
        &Value::from(15 * 60)
    );
    let mode = cli(
        &broker,
        &["--data-root", &data_root, "--machine", "operator", "status"],
        b"",
    );
    assert_eq!(
        text(get(get(&stdout_json(&mode), "data"), "mode"), "effective"),
        "brokered"
    );

    // This process asks to read; the desktop shows it waiting, then allows it.
    let agent = client.open_agent_session(&data_root).unwrap();
    let waiting = daemon.data("ui.agent_access.status", "{\"refresh\": true}");
    let agents = get(get(&waiting, "session"), "agents");
    let Value::List(agents) = agents else {
        panic!("{agents:?}")
    };
    assert_eq!(agents.len(), 1);
    assert_eq!(get(&agents[0], "pid"), &Value::from(std::process::id()));
    assert_eq!(text(&agents[0], "state"), "pending");
    let allowed = daemon.data(
        "ui.agent_access.pairing",
        &format!(
            "{{\"session_id\": \"{}\", \"allow\": true}}",
            agent.session_id.as_str().unwrap()
        ),
    );
    let Value::List(agents) = get(get(&allowed, "session"), "agents") else {
        panic!()
    };
    assert_eq!(text(&agents[0], "state"), "allowed");

    // Its tool calls are admitted and counted; any other command is not.
    let call = PreparedArguments::new(argv(&[
        "--data-root",
        &data_root,
        "--machine",
        "mcp",
        "call",
        "--tool",
        "status",
        "--arguments",
        "{}",
        "--workspace",
        &workspace,
        "--profile",
        &profile,
    ]));
    let token = agent.token.as_str().unwrap().to_owned();
    let accepted = client
        .submit(
            &data_root,
            &call,
            None,
            &SubmitOptions {
                start_broker: false,
                agent_session_token: Some(&token),
                ..SubmitOptions::default()
            },
        )
        .unwrap();
    let Value::Str(id) = get(&accepted, "operation_id").clone() else {
        panic!()
    };
    client.wait(&id).unwrap();
    let counted = daemon.data("ui.agent_access.status", "{\"refresh\": true}");
    assert_eq!(get(get(&counted, "session"), "calls"), &Value::from(1));
    let other = client.submit(
        &data_root,
        &PreparedArguments::new(argv(&["--data-root", &data_root, "--machine", "status"])),
        None,
        &SubmitOptions {
            start_broker: false,
            agent_session_token: Some(&token),
            ..SubmitOptions::default()
        },
    );
    assert_eq!(other.unwrap_err().code(), Some("agent_session_scope"));

    // The desktop locking itself ends the agents' lease and restores manual.
    daemon.data("daemon.lock", "{}");
    assert_eq!(
        text(&client.status(Some(&data_root)).unwrap(), "lease"),
        "locked"
    );
    let mode = cli(
        &broker,
        &["--data-root", &data_root, "--machine", "operator", "status"],
        b"",
    );
    assert_eq!(
        text(get(get(&stdout_json(&mode), "data"), "mode"), "effective"),
        "manual"
    );
    drop(agent);
}

/// `kassiber mcp serve` on a brokered book, speaking the modern era.
struct McpServer {
    child: Child,
    stdin: Option<std::process::ChildStdin>,
    stdout: std::io::BufReader<std::process::ChildStdout>,
    next: u32,
}

impl McpServer {
    fn start(broker: &Broker, data_root: &str, access_file: &Path, pin: &[&str]) -> Self {
        let mut command = binary();
        command
            .args(["--data-root", data_root, "mcp", "serve"])
            .args(pin);
        broker.environment(&mut command);
        command
            .env("KASSIBER_AGENT_ACCESS_FILE", access_file)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        McpServer {
            stdin: child.stdin.take(),
            stdout: std::io::BufReader::new(child.stdout.take().unwrap()),
            child,
            next: 0,
        }
    }

    fn start_desktop(broker: &Broker, access_file: &Path) -> Self {
        let mut command = binary();
        command.args(["mcp", "serve", "--desktop"]);
        broker.environment(&mut command);
        command
            .env("KASSIBER_AGENT_ACCESS_FILE", access_file)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        McpServer {
            stdin: child.stdin.take(),
            stdout: std::io::BufReader::new(child.stdout.take().unwrap()),
            child,
            next: 0,
        }
    }

    /// One `tools/call`'s structured content.
    fn call(&mut self, tool: &str) -> Value {
        self.next += 1;
        Self::write_call(self.stdin.as_mut().unwrap(), self.next, tool).unwrap();
        Self::read_reply(&mut self.stdout, self.next).expect("MCP exited before replying")
    }

    fn write_call(
        stdin: &mut std::process::ChildStdin,
        id: u32,
        tool: &str,
    ) -> std::io::Result<()> {
        writeln!(
            stdin,
            "{{\"jsonrpc\": \"2.0\", \"id\": {}, \"method\": \"tools/call\", \"params\": {{\"_meta\": {{\"io.modelcontextprotocol/protocolVersion\": \"2026-07-28\", \"io.modelcontextprotocol/clientCapabilities\": {{}}}}, \"name\": \"{tool}\", \"arguments\": {{}}}}}}",
            id
        )
    }

    fn read_reply(stdout: &mut impl std::io::BufRead, id: u32) -> Option<Value> {
        let mut line = String::new();
        if stdout.read_line(&mut line).unwrap() == 0 {
            return None;
        }
        let reply = json(&line);
        assert_eq!(get(&reply, "id"), &Value::from(id));
        Some(get(get(&reply, "result"), "structuredContent").clone())
    }

    /// Once the desktop revokes registration the bridge may retire with stdin
    /// still open. Observe EOF during the change so slow encryption cannot hide
    /// an early exit. A write can race retirement even if it succeeds.
    fn status_after_lease_change(
        &mut self,
        earliest_idle: &mut Instant,
        change: impl FnOnce(),
    ) -> Option<Value> {
        self.next += 1;
        let id = self.next;
        let start = *earliest_idle;
        let (written, (reply, elapsed)) = std::thread::scope(|scope| {
            let mut stdin = self.stdin.take().unwrap();
            let reader = scope.spawn(|| (Self::read_reply(&mut self.stdout, id), start.elapsed()));
            change();
            // The bridge resets its idle timer before writing the reply. The
            // send time bounds the next idle period even if delivery stalls.
            *earliest_idle = Instant::now();
            let written = Self::write_call(&mut stdin, id, "status");
            let observed = reader.join().unwrap();
            self.stdin = Some(stdin);
            (written, observed)
        });
        if reply.is_some() {
            written.unwrap();
            return reply;
        }
        if let Err(error) = written {
            assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe, "{error}");
        }
        let finished = self.wait();
        assert!(finished.status.success(), "{finished:?}");
        assert!(finished.stderr.is_empty(), "{finished:?}");
        assert!(
            elapsed >= Duration::from_secs(10),
            "bridge exited after {elapsed:?}"
        );
        None
    }

    fn finish(mut self) -> Output {
        drop(self.stdin.take());
        self.wait()
    }

    fn wait(&mut self) -> Output {
        let status = self.child.wait().unwrap();
        let mut stderr = Vec::new();
        std::io::Read::read_to_end(self.child.stderr.as_mut().unwrap(), &mut stderr).unwrap();
        Output {
            status,
            stdout: Vec::new(),
            stderr,
        }
    }
}

fn reason(structured: &Value) -> String {
    text(get(get(structured, "error"), "details"), "reason")
}

#[test]
fn mcp_serve_reads_a_brokered_book_once_the_desktop_allows_it() {
    let broker = Broker::start();
    let (data_root, workspace, profile) = book(&broker);
    let data_root = root(&data_root);
    let access_file = broker.agent_access_file();
    let mut daemon = DesktopDaemon::start(&broker, &data_root, &access_file);
    daemon.data(
        "daemon.unlock",
        &format!("{{\"auth_response\": {{\"passphrase_secret\": \"{PASSPHRASE}\"}}}}"),
    );
    daemon.data("ui.agent_access.configure", "{\"mcp_enabled\": true}");
    let mut server = McpServer::start(
        &broker,
        &data_root,
        &access_file,
        &["--workspace", &workspace, "--profile", &profile],
    );

    // A manual encrypted book: the agent is told to ask for an unlock.
    assert_eq!(reason(&server.call("status")), "database_passphrase");

    // The desktop grants a read lease for agents; this server is a stranger
    // until the user allows it, and nothing starts another broker.
    let granted = daemon.data("ui.agent_access.unlock", "{}");
    assert_eq!(get(get(&granted, "session"), "active"), &Value::Bool(true));
    let waiting = server.call("status");
    assert_eq!(reason(&waiting), "agent_pairing_required");
    assert_eq!(get(get(&waiting, "error"), "retryable"), &Value::Bool(true));
    let shown = daemon.data("ui.agent_access.status", "{\"refresh\": true}");
    let Value::List(agents) = get(get(&shown, "session"), "agents") else {
        panic!("{shown:?}")
    };
    assert_eq!(agents.len(), 1);
    assert_eq!(get(&agents[0], "pid"), &Value::from(server.child.id()));
    assert_eq!(text(&agents[0], "state"), "pending");
    daemon.data(
        "ui.agent_access.pairing",
        &format!(
            "{{\"session_id\": \"{}\", \"allow\": true}}",
            text(&agents[0], "id")
        ),
    );

    // Allowed: its reads run in broker children with the lease, scoped to
    // the pinned book, and each is counted.
    let during = server.call("status");
    assert_eq!(text(&during, "kind"), "status", "{during:?}");
    assert_eq!(text(get(&during, "book"), "profile"), "Book A");
    let wallets = server.call("wallets_list");
    assert_eq!(text(&wallets, "kind"), "ui.wallets.list", "{wallets:?}");
    let counted = daemon.data("ui.agent_access.status", "{\"refresh\": true}");
    assert_eq!(get(get(&counted, "session"), "calls"), &Value::from(2));

    // The desktop locking itself ends the agents' lease: back to manual.
    let locked = daemon.data("daemon.lock", "{}");
    let lease = broker.client().status(Some(&data_root)).unwrap();
    let mode = cli(
        &broker,
        &["--data-root", &data_root, "--machine", "operator", "status"],
        b"",
    );
    let after = server.call("status");
    assert_eq!(
        reason(&after),
        "database_passphrase",
        "{locked:?} {lease:?} {} {after:?}",
        String::from_utf8_lossy(&mode.stdout)
    );
    let finished = server.finish();
    assert!(finished.status.success(), "{finished:?}");
    assert!(finished.stderr.is_empty(), "{finished:?}");
}

#[test]
fn an_agent_lease_carries_the_users_grant_and_writes_the_pinned_book() {
    let broker = Broker::start();
    let (data_root, workspace, profile) = book(&broker);
    let data_root = root(&data_root);
    let access_file = broker.agent_access_file();
    let mut daemon = DesktopDaemon::start(&broker, &data_root, &access_file);
    daemon.data(
        "daemon.unlock",
        &format!("{{\"auth_response\": {{\"passphrase_secret\": \"{PASSPHRASE}\"}}}}"),
    );
    // The user's External agents choice (#686), recorded with the switch.
    let configured = daemon.data(
        "ui.agent_access.configure",
        "{\"mcp_enabled\": true, \"grant\": \"operator\", \"agent_access\": \"full\"}",
    );
    assert_eq!(text(&configured, "grant"), "operator");
    assert_eq!(get(&configured, "access_recorded"), &Value::Bool(true));
    let granted = daemon.data("ui.agent_access.unlock", "{}");
    assert_eq!(get(get(&granted, "session"), "active"), &Value::Bool(true));
    let client = broker.client();
    assert_eq!(
        text(&client.status(Some(&data_root)).unwrap(), "capability"),
        "operator"
    );

    let mut server = McpServer::start(
        &broker,
        &data_root,
        &access_file,
        &["--workspace", &workspace, "--profile", &profile],
    );
    assert_eq!(reason(&server.call("status")), "agent_pairing_required");
    let shown = daemon.data("ui.agent_access.status", "{\"refresh\": true}");
    let Value::List(agents) = get(get(&shown, "session"), "agents") else {
        panic!("{shown:?}")
    };
    daemon.data(
        "ui.agent_access.pairing",
        &format!(
            "{{\"session_id\": \"{}\", \"allow\": true}}",
            text(&agents[0], "id")
        ),
    );
    // An operator write runs in a broker child on the pinned book; an
    // accounting decision is above the grant and never reaches the broker.
    let processed = server.call("journals_process");
    assert_eq!(
        text(&processed, "kind"),
        "ui.journals.process",
        "{processed:?}"
    );
    assert_eq!(text(get(&processed, "book"), "profile"), "Book A");
    let refused = server.call("transactions_metadata_update");
    assert_eq!(
        text(get(&refused, "error"), "code"),
        "mcp_grant_insufficient",
        "{refused:?}"
    );
    let counted = daemon.data("ui.agent_access.status", "{\"refresh\": true}");
    assert_eq!(get(get(&counted, "session"), "calls"), &Value::from(1));

    // A new grant ends the lease: the next unlock leases exactly that grant.
    daemon.data(
        "ui.agent_access.configure",
        "{\"grant\": \"accounting_decisions\"}",
    );
    assert_eq!(
        text(&client.status(Some(&data_root)).unwrap(), "lease"),
        "locked"
    );
    daemon.data("ui.agent_access.unlock", "{}");
    assert_eq!(
        text(&client.status(Some(&data_root)).unwrap(), "capability"),
        "accounting_decisions"
    );
    daemon.data("daemon.lock", "{}");
    let finished = server.finish();
    assert!(finished.status.success(), "{finished:?}");
    assert!(finished.stderr.is_empty(), "{finished:?}");
}

/// Create a plaintext book with two profiles (`Book A` and `Book B`) for
/// desktop-mode MCP integration tests.
fn plaintext_book(broker: &Broker) -> (tempfile::TempDir, String, String, String) {
    let dir = private_dir("kb-plain-");
    let data_root = root(&dir);
    let init = cli(
        broker,
        &["--data-root", &data_root, "--machine", "init"],
        b"",
    );
    assert!(init.status.success(), "{init:?}");
    let ws = cli(
        broker,
        &[
            "--data-root",
            &data_root,
            "--machine",
            "workspaces",
            "create",
            "Plain Workspace",
        ],
        b"",
    );
    assert!(ws.status.success(), "{ws:?}");
    let workspace = text(get(&stdout_json(&ws), "data"), "id");
    let prof_a = cli(
        broker,
        &[
            "--data-root",
            &data_root,
            "--machine",
            "profiles",
            "create",
            "--workspace",
            &workspace,
            "--fiat-currency",
            "EUR",
            "Book A",
        ],
        b"",
    );
    assert!(prof_a.status.success(), "{prof_a:?}");
    let profile_a = text(get(&stdout_json(&prof_a), "data"), "id");
    let prof_b = cli(
        broker,
        &[
            "--data-root",
            &data_root,
            "--machine",
            "profiles",
            "create",
            "--workspace",
            &workspace,
            "--fiat-currency",
            "EUR",
            "Book B",
        ],
        b"",
    );
    assert!(prof_b.status.success(), "{prof_b:?}");
    let profile_b = text(get(&stdout_json(&prof_b), "data"), "id");
    let select = cli(
        broker,
        &[
            "--data-root",
            &data_root,
            "--machine",
            "context",
            "set",
            "--workspace",
            &workspace,
            "--profile",
            &profile_a,
        ],
        b"",
    );
    assert!(select.status.success(), "{select:?}");
    (dir, workspace, profile_a, profile_b)
}

#[test]
fn desktop_quit_retires_its_broker_and_bridge_even_with_host_stdin_open() {
    let broker = Broker {
        runtime_dir: private_dir("kb-rt-"),
        owners: private_dir("kb-own-"),
        process: None,
    };
    let (book, ..) = plaintext_book(&broker);
    let access = broker.agent_access_file();
    let mut daemon = DesktopDaemon::start(&broker, &root(&book), &access);
    daemon.data("status", "{}");
    daemon.data("ui.agent_access.configure", r#"{"mcp_enabled": true}"#);
    assert!(broker.runtime().existing_endpoint().unwrap().is_none());
    daemon.data("ui.agent_access.unlock", "{}");
    let client = broker.client();
    let mut bridge = McpServer::start_desktop(&broker, &access);
    assert_eq!(reason(&bridge.call("status")), "agent_pairing_required");
    let shown = daemon.data("ui.agent_access.status", r#"{"refresh":true}"#);
    let Value::List(agents) = get(get(&shown, "session"), "agents") else {
        panic!("{shown:?}")
    };
    daemon.data(
        "ui.agent_access.pairing",
        &format!(
            r#"{{"session_id":"{}","allow":true}}"#,
            text(&agents[0], "id")
        ),
    );
    assert_eq!(text(&bridge.call("status"), "kind"), "status");
    daemon.data("daemon.shutdown", "{}");
    assert!(daemon.child.wait().unwrap().success());

    // Keep the host pipe open and ping the bridge without polling the broker.
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let broker_running = broker.runtime().existing_endpoint().unwrap().is_some();
        let exit = bridge.child.try_wait().unwrap();
        if let (false, Some(status)) = (broker_running, exit) {
            assert!(status.success());
            break;
        }
        if Instant::now() >= deadline {
            let _ = client.stop();
            let _ = bridge.finish();
            panic!("after quit: broker running={broker_running}, bridge exit={exit:?}");
        }
        if exit.is_none() {
            // A broken pipe is expected if the bridge just exited.
            let _ = bridge
                .stdin
                .as_mut()
                .unwrap()
                .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n");
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

#[test]
fn onboarding_another_book_ends_the_desktop_agent_session() {
    let broker = Broker::start();
    let (book, ..) = plaintext_book(&broker);
    let data_root = root(&book);
    let mut daemon = DesktopDaemon::start(&broker, &data_root, &broker.agent_access_file());
    daemon.data("status", "{}");
    daemon.data("ui.agent_access.configure", r#"{"mcp_enabled":true}"#);
    let granted = daemon.data("ui.agent_access.unlock", "{}");
    assert_eq!(get(get(&granted, "session"), "active"), &Value::Bool(true));

    daemon.data(
        "ui.onboarding.complete",
        r#"{"workspace_label":"Second","profile_label":"New book","backend_setup_mode":"skip"}"#,
    );
    let state = broker.client().status(Some(&data_root)).unwrap();
    assert_eq!(text(&state, "lease"), "locked", "{state:?}");
}

#[test]
fn mcp_serve_desktop_governs_plaintext_books_ends_on_book_switch_and_isolates_demo_preferences() {
    let broker = Broker::start();
    let (plain_dir, _workspace, _profile_a, profile_b) = plaintext_book(&broker);
    let data_root = root(&plain_dir);
    // Keep the broker's default agent-access file DISABLED while the daemon's
    // own (demo-style) preference file enables external agents.
    let default_access = broker.agent_access_file();
    kassiber_setup::agent_access::set_switches(&default_access, Some(false), None).unwrap();
    let demo_access = plain_dir.path().join("demo-agent-access.json");

    let mut daemon = DesktopDaemon::start(&broker, &data_root, &demo_access);
    // Opening a plaintext book lazily populates `self.book`.
    daemon.data("status", "{}");
    let configured = daemon.data("ui.agent_access.configure", "{\"mcp_enabled\": true}");
    assert_eq!(get(&configured, "mcp_available"), &Value::Bool(true));
    assert_eq!(
        get(get(&configured, "session"), "needed"),
        &Value::Bool(true)
    );
    assert_eq!(
        get(get(&configured, "session"), "encrypted"),
        &Value::Bool(false)
    );

    // One permanent `--desktop` server: even on a plaintext book it fails
    // closed until the desktop starts Access to this book.
    let mut server = McpServer::start_desktop(&broker, &default_access);
    let before = server.call("status");
    assert_eq!(reason(&before), "desktop_session_required", "{before:?}");

    // Start Access to this book on the plaintext book.
    let granted = daemon.data("ui.agent_access.unlock", "{}");
    assert_eq!(get(get(&granted, "session"), "active"), &Value::Bool(true));
    assert_eq!(
        get(get(&granted, "session"), "encrypted"),
        &Value::Bool(false)
    );

    // First call registers the `--desktop` process and waits for Allow.
    let waiting = server.call("status");
    assert_eq!(reason(&waiting), "agent_pairing_required", "{waiting:?}");
    let shown = daemon.data("ui.agent_access.status", "{\"refresh\": true}");
    let Value::List(agents) = get(get(&shown, "session"), "agents") else {
        panic!("{shown:?}")
    };
    assert_eq!(agents.len(), 1);
    assert_eq!(get(&agents[0], "pid"), &Value::from(server.child.id()));
    daemon.data(
        "ui.agent_access.pairing",
        &format!(
            "{{\"session_id\": \"{}\", \"allow\": true}}",
            text(&agents[0], "id")
        ),
    );

    // Allowed: runs through the broker child using the demo's preference file
    // (even though the default agent-access file is disabled!) on Book A.
    let during = server.call("status");
    assert_eq!(text(&during, "kind"), "status", "{during:?}");
    assert_eq!(text(get(&during, "book"), "profile"), "Book A");
    let counted = daemon.data("ui.agent_access.status", "{\"refresh\": true}");
    assert_eq!(get(get(&counted, "session"), "calls"), &Value::from(1));

    // A client from another build still succeeds over desktop_mcp_call (no build mismatch).
    let other_build_client = BrokerClient::new(SystemHost {
        runtime: broker.runtime(),
        build: json(r#"{"version": "0.0.0-other"}"#),
        executable: PathBuf::from(env!("CARGO_BIN_EXE_kassiber")),
    });
    let descriptor = other_build_client.desktop_agent_descriptor().unwrap();
    assert_eq!(get(&descriptor, "active"), &Value::Bool(true));
    let other_session = other_build_client.open_desktop_agent_session().unwrap();
    let shown2 = daemon.data("ui.agent_access.status", "{\"refresh\": true}");
    let Value::List(agents2) = get(get(&shown2, "session"), "agents") else {
        panic!("{shown2:?}")
    };
    let pending_id = agents2
        .iter()
        .find(|a| text(a, "state") == "pending")
        .map(|a| text(a, "id"))
        .unwrap();
    daemon.data(
        "ui.agent_access.pairing",
        &format!("{{\"session_id\": \"{pending_id}\", \"allow\": true}}"),
    );
    let accepted = other_build_client
        .submit_desktop_mcp_call(
            "status",
            &json("{}"),
            Some("older-bridge"),
            other_session.token.as_str().unwrap(),
        )
        .unwrap();
    let Value::Str(op_id) = get(&accepted, "operation_id").clone() else {
        panic!("{accepted:?}")
    };
    let done = other_build_client.wait(&op_id).unwrap();
    assert_eq!(text(&done, "state"), "completed", "{done:?}");
    // A broker submit targeting Book B under Book A's desktop grant is refused.
    let legacy_b_call = PreparedArguments::new(argv(&[
        "--data-root",
        &data_root,
        "--machine",
        "mcp",
        "call",
        "--tool",
        "status",
        "--arguments",
        "{}",
        "--grant",
        "read",
        "--workspace",
        &_workspace,
        "--profile",
        &profile_b,
    ]));
    let refused_book_b = broker.client().submit(
        &data_root,
        &legacy_b_call,
        None,
        &SubmitOptions {
            start_broker: false,
            agent_session_token: Some(other_session.token.as_str().unwrap()),
            ..SubmitOptions::default()
        },
    );
    assert_eq!(
        refused_book_b.unwrap_err().code(),
        Some("agent_session_scope")
    );
    drop(other_session);

    // Unwatched agent_scope grant on another book does NOT pollute `--desktop`
    // discovery or make Book A's watched desktop session ambiguous.
    let (enc_dir, _, _) = book(&broker);
    let enc_root = root(&enc_dir);
    let control = [9u8; 32];
    broker
        .client()
        .unlock_desktop_agent(
            &enc_root,
            Some(PASSPHRASE.as_bytes()),
            Some(3600.into()),
            "read",
            true,
            &control,
            Some(900),
            &kassiber_operator::client::DesktopAgentUnlockOptions {
                preserve_unlock_mode: true,
                ..Default::default()
            },
        )
        .unwrap();
    let still_unique = server.call("status");
    assert_eq!(text(&still_unique, "kind"), "status", "{still_unique:?}");
    assert_eq!(text(get(&still_unique, "book"), "profile"), "Book A");
    broker.client().lock(&enc_root, None, false).unwrap();

    // Ambiguity while ALREADY PAIRED: opening a second watched desktop agent
    // session (owned by a live desktop owner) immediately makes the paired
    // `--desktop` bridge fail closed.
    let ns = kassiber_ownership::OwnerNamespace::isolated(broker.owners.path().to_path_buf());
    let enc_project = ns.canonical_project(Path::new(&enc_root)).unwrap();
    let _desktop_owner = ns
        .acquire(
            enc_project,
            kassiber_ownership::OwnerKind::Desktop,
            "test-desktop",
        )
        .unwrap();
    let (_, mut second_watch) = broker
        .client()
        .unlock_desktop_agent_watched(
            &enc_root,
            Some(PASSPHRASE.as_bytes()),
            Some(3600.into()),
            "read",
            true,
            &control,
            Some(900),
            &kassiber_operator::client::DesktopAgentUnlockOptions {
                preserve_unlock_mode: true,
                ..Default::default()
            },
        )
        .unwrap();
    let ambiguous = server.call("status");
    assert_eq!(
        reason(&ambiguous),
        "desktop_session_ambiguous",
        "{ambiguous:?}"
    );
    // Dropping the second watch automatically revokes enc_root; Book A works again!
    second_watch.close();
    drop(second_watch);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let state = broker.client().status(Some(&enc_root)).unwrap();
        if text(&state, "lease") == "locked" {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "second watch did not revoke: {state:?}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    // Back to a unique desktop session: the paired bridge works again on Book A.
    let after_unambiguous = server.call("status");
    assert_eq!(
        text(&after_unambiguous, "kind"),
        "status",
        "{after_unambiguous:?}"
    );
    assert_eq!(text(get(&after_unambiguous, "book"), "profile"), "Book A");

    // Switching books inside the project ends the desktop agent session so the
    // agent never silently redirects to Book B.
    daemon.data(
        "ui.profiles.switch",
        &format!("{{\"profile_id\": \"{profile_b}\"}}"),
    );
    let after_switch = server.call("status");
    assert_eq!(
        reason(&after_switch),
        "desktop_session_required",
        "{after_switch:?}"
    );
    let status_after = daemon.data("ui.agent_access.status", "{}");
    assert_eq!(
        get(get(&status_after, "session"), "active"),
        &Value::Bool(false)
    );

    // Unauthenticated same-user IPC caller cannot mint a plaintext desktop
    // session for a book it does not own as Desktop.
    let refused_non_owner = broker.client().unlock_desktop_agent(
        &data_root,
        None,
        Some(3600.into()),
        "read",
        true,
        &control,
        Some(900),
        &kassiber_operator::client::DesktopAgentUnlockOptions {
            preserve_unlock_mode: true,
            ..Default::default()
        },
    );
    assert_eq!(
        refused_non_owner.unwrap_err().code(),
        Some("desktop_owner_required")
    );

    // Even when a genuine Desktop owner holds an encrypted book, plaintext
    // desktop unlock fails closed with passphrase_required.
    let refused_plain = broker.client().unlock_desktop_agent(
        &enc_root,
        None,
        Some(3600.into()),
        "read",
        true,
        &control,
        Some(900),
        &kassiber_operator::client::DesktopAgentUnlockOptions {
            preserve_unlock_mode: true,
            ..Default::default()
        },
    );
    assert_eq!(
        refused_plain.unwrap_err().code(),
        Some("passphrase_required")
    );
    drop(_desktop_owner);

    let finished = server.finish();
    assert!(finished.status.success(), "{finished:?}");
    assert!(finished.stderr.is_empty(), "{finished:?}");
}

#[test]
fn mcp_serve_desktop_allows_encrypting_plaintext_book_and_revokes_immediately_on_daemon_kill() {
    let broker = Broker::start();
    let (plain_dir, workspace, _, profile_b) = plaintext_book(&broker);
    let data_root = root(&plain_dir);
    let access_file = broker.agent_access_file();

    let mut daemon = DesktopDaemon::start(&broker, &data_root, &access_file);
    daemon.data("status", "{}");
    daemon.data("ui.agent_access.configure", "{\"mcp_enabled\": true}");
    let granted = daemon.data("ui.agent_access.unlock", "{}");
    assert_eq!(get(get(&granted, "session"), "active"), &Value::Bool(true));

    let mut server = McpServer::start_desktop(&broker, &access_file);
    let waiting = server.call("status");
    assert_eq!(reason(&waiting), "agent_pairing_required", "{waiting:?}");
    let shown = daemon.data("ui.agent_access.status", "{\"refresh\": true}");
    let Value::List(agents) = get(get(&shown, "session"), "agents") else {
        panic!("{shown:?}")
    };
    assert_eq!(agents.len(), 1);
    assert_eq!(get(&agents[0], "pid"), &Value::from(server.child.id()));
    let original_id = text(&agents[0], "id");
    daemon.data(
        "ui.agent_access.pairing",
        &format!(r#"{{"session_id":"{original_id}","allow":true}}"#),
    );
    assert_eq!(text(&server.call("status"), "kind"), "status");

    // Encrypting the plaintext book while a desktop agent lease is active must
    // revoke the lease first instead of deadlocking on restore_maintenance.
    let mut earliest_idle = Instant::now();
    let after = server.status_after_lease_change(&mut earliest_idle, || {
        let encrypted = daemon.data(
            "ui.secrets.init",
            &format!(
                "{{\"auth_response\": {{\"passphrase_secret\": \"{PASSPHRASE}\"}}, \"migrate_credentials\": false}}"
            ),
        );
        assert_eq!(get(&encrypted, "encrypted"), &Value::Bool(true));
        let access = daemon.data("ui.agent_access.status", "{}");
        assert_eq!(get(get(&access, "session"), "active"), &Value::Bool(false));
        // Encryption replaces the database. Check all leases, including the
        // old file identity, before the bridge can reconnect.
        let status = broker.client().status(None).unwrap();
        assert_eq!(get(&status, "leases"), &Value::List(vec![]));
    });
    let retired = after.is_none();
    let denied = after.unwrap_or_else(|| {
        server = McpServer::start_desktop(&broker, &access_file);
        server.call("status")
    });
    assert_eq!(reason(&denied), "desktop_session_required", "{denied:?}");

    // Re-start desktop agent access on the now-encrypted book (manual -> brokered).
    let mut regrant = || {
        let regranted = daemon.data("ui.agent_access.unlock", "{}");
        let session = get(&regranted, "session");
        assert_eq!(get(session, "active"), &Value::Bool(true));
        assert_eq!(get(session, "encrypted"), &Value::Bool(true));
    };
    // Only the original bridge can still be in its ten-second grace period.
    let waiting2 = if retired {
        regrant();
        server.call("status")
    } else {
        server
            .status_after_lease_change(&mut earliest_idle, regrant)
            .unwrap_or_else(|| {
                server = McpServer::start_desktop(&broker, &access_file);
                server.call("status")
            })
    };
    assert_eq!(reason(&waiting2), "agent_pairing_required", "{waiting2:?}");
    let shown2 = daemon.data("ui.agent_access.status", "{\"refresh\": true}");
    let Value::List(agents2) = get(get(&shown2, "session"), "agents") else {
        panic!("{shown2:?}")
    };
    assert_eq!(agents2.len(), 1);
    assert_eq!(get(&agents2[0], "pid"), &Value::from(server.child.id()));
    assert_eq!(text(&agents2[0], "state"), "pending");
    assert_ne!(text(&agents2[0], "id"), original_id);
    daemon.data(
        "ui.agent_access.pairing",
        &format!(
            "{{\"session_id\": \"{}\", \"allow\": true}}",
            text(&agents2[0], "id")
        ),
    );
    assert_eq!(text(&server.call("status"), "kind"), "status");

    // On an encrypted book where the desktop allowed Book A, a legacy pinned
    // MCP server targeting Book B in the same project must be refused with
    // agent_session_scope even after pairing.
    let mut legacy_b = McpServer::start(
        &broker,
        &data_root,
        &access_file,
        &["--workspace", &workspace, "--profile", &profile_b],
    );
    let legacy_wait = legacy_b.call("status");
    assert_eq!(
        reason(&legacy_wait),
        "agent_pairing_required",
        "{legacy_wait:?}"
    );
    let shown_legacy = daemon.data("ui.agent_access.status", "{\"refresh\": true}");
    let Value::List(agents_legacy) = get(get(&shown_legacy, "session"), "agents") else {
        panic!("{shown_legacy:?}")
    };
    let legacy_pending = agents_legacy
        .iter()
        .find(|a| text(a, "state") == "pending")
        .map(|a| text(a, "id"))
        .unwrap();
    daemon.data(
        "ui.agent_access.pairing",
        &format!("{{\"session_id\": \"{legacy_pending}\", \"allow\": true}}"),
    );
    let legacy_refused = legacy_b.call("status");
    assert_eq!(
        text(get(&legacy_refused, "error"), "code"),
        "agent_session_scope",
        "{legacy_refused:?}"
    );
    let _ = legacy_b.finish();

    // Abruptly SIGKILL the desktop daemon without sending daemon.shutdown or lock:
    // the broker's desktop-owner watch connection sees EOF and revokes the lease
    // (and restores manual mode) immediately.
    daemon.child.kill().unwrap();
    let _ = daemon.child.wait();

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let state = broker.client().status(Some(&data_root)).unwrap();
        if text(&state, "lease") == "locked" {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "lease stayed active after desktop daemon SIGKILL: {state:?}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(reason(&server.call("status")), "desktop_session_required");
    let mode = cli(
        &broker,
        &["--data-root", &data_root, "--machine", "operator", "status"],
        b"",
    );
    assert_eq!(
        text(get(get(&stdout_json(&mode), "data"), "mode"), "effective"),
        "manual"
    );

    let finished = server.finish();
    assert!(finished.status.success(), "{finished:?}");
    assert!(finished.stderr.is_empty(), "{finished:?}");
}

#[test]
fn mcp_serve_desktop_recovers_real_book_preferences_when_broker_started_from_demo() {
    // Simulate a broker initially started with a temporary Demo preference file
    // that is later deleted when Demo exits; a subsequent real desktop book's
    // lease must explicitly pass its own resolved preference paths so it works
    // independently of the broker's inherited environment.
    let runtime_dir = private_dir("kb-rt-");
    let owners = private_dir("kb-own-");
    let demo_access = owners.path().join("ephemeral-demo-agent-access.json");
    kassiber_setup::agent_access::set_switches(&demo_access, Some(false), None).unwrap();

    let mut broker = Broker {
        runtime_dir,
        owners,
        process: None,
    };
    let mut cmd = broker.command();
    cmd.env("KASSIBER_AGENT_ACCESS_FILE", &demo_access);
    broker.process = Some(cmd.spawn().unwrap());
    broker.wait_for_ping();

    // Demo exits and removes its temporary preference file.
    std::fs::remove_file(&demo_access).unwrap();

    let (real_dir, _, _, _) = plaintext_book(&broker);
    let real_root = root(&real_dir);
    let real_access = real_dir.path().join("real-agent-access.json");
    let mut daemon = DesktopDaemon::start(&broker, &real_root, &real_access);
    daemon.data("status", "{}");
    daemon.data("ui.agent_access.configure", "{\"mcp_enabled\": true}");
    daemon.data("ui.agent_access.unlock", "{}");

    let mut server = McpServer::start_desktop(&broker, &real_access);
    let waiting = server.call("status");
    assert_eq!(reason(&waiting), "agent_pairing_required", "{waiting:?}");
    let shown = daemon.data("ui.agent_access.status", "{\"refresh\": true}");
    let Value::List(agents) = get(get(&shown, "session"), "agents") else {
        panic!("{shown:?}")
    };
    daemon.data(
        "ui.agent_access.pairing",
        &format!(
            "{{\"session_id\": \"{}\", \"allow\": true}}",
            text(&agents[0], "id")
        ),
    );

    let during = server.call("status");
    assert_eq!(text(&during, "kind"), "status", "{during:?}");
    assert_eq!(text(get(&during, "book"), "profile"), "Book A");

    daemon.data("ui.agent_access.lock", "{}");
    let finished = server.finish();
    assert!(finished.status.success(), "{finished:?}");
    assert!(finished.stderr.is_empty(), "{finished:?}");
}
