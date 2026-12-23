use crate::{
    remaining, Endpoint, Error, Gate, Observer, Operation, Request, Route, Subsystem,
    TestEgressBlocked, TlsTrust,
};
use std::fmt;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[derive(Clone, PartialEq, Eq)]
pub struct ClnConfig {
    pub program: PathBuf,
    pub lightning_dir: Option<String>,
    pub rpc_file: Option<String>,
    pub network: Option<String>,
}

impl fmt::Debug for ClnConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ClnConfig(<redacted>)")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClnMethod {
    GetInfo,
    ListFunds,
    ListPeerChannels,
    ListForwards,
    ListPays,
    ListInvoices,
    ListIncome,
    ListBalances,
    ListAccountEvents,
    ListClosedChannels,
    /// One node of the gossip the user's node already holds, by its public
    /// key; the only method with a parameter.
    ListNode([u8; 33]),
}

impl ClnMethod {
    pub fn name(self) -> &'static str {
        match self {
            Self::GetInfo => "getinfo",
            Self::ListFunds => "listfunds",
            Self::ListPeerChannels => "listpeerchannels",
            Self::ListForwards => "listforwards",
            Self::ListPays => "listpays",
            Self::ListInvoices => "listinvoices",
            Self::ListIncome => "bkpr-listincome",
            Self::ListBalances => "bkpr-listbalances",
            Self::ListAccountEvents => "bkpr-listaccountevents",
            Self::ListClosedChannels => "listclosedchannels",
            Self::ListNode(_) => "listnodes",
        }
    }

    /// `listnodes` for a node's compressed public key in hex, and for
    /// nothing else: no other text reaches a command line.
    pub fn list_node(id: &str) -> Option<Self> {
        let mut key = [0; 33];
        if id.len() != 66 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        for (byte, at) in key.iter_mut().zip((0..66).step_by(2)) {
            *byte = u8::from_str_radix(&id[at..at + 2], 16).ok()?;
        }
        matches!(key[0], 2 | 3).then_some(Self::ListNode(key))
    }

    /// The method's one parameter.
    pub fn parameter(self) -> Option<String> {
        match self {
            Self::ListNode(key) => Some(key.iter().map(|b| format!("{b:02x}")).collect()),
            _ => None,
        }
    }
}

impl Request {
    pub fn cln(config: ClnConfig, binding: [u8; 32]) -> Self {
        let mut request = Self::new(
            Subsystem::Sync,
            Endpoint::new("lightning-cli", 1).expect("fixed process label"),
            TlsTrust::Plaintext,
        )
        .with_action_binding(binding);
        request.cln = Some(config);
        request
    }
}

impl Gate {
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_cln_fixture(mut self, program: PathBuf) -> Self {
        self.cln_fixture = Some(program);
        self
    }
}

#[derive(Debug)]
pub enum ClnProcessError {
    Gate(Error),
    Missing,
    Failed,
    Timeout,
    OutputLimit,
    Io,
}

impl From<Error> for ClnProcessError {
    fn from(value: Error) -> Self {
        Self::Gate(value)
    }
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Route {
    /// Only the managed, pinned Core supervisor can start peer networking or Tor.
    /// Use a fixed process label, never a path, node argument or wallet name.
    pub fn record_node_launch(&self) -> Result<(), Error> {
        self.check()?;
        if self.request.subsystem != Subsystem::Sync
            || !matches!(self.request.endpoint.host(), "bitcoind" | "tor")
        {
            return Err(Error::ConsentScope);
        }
        let endpoint = &self.request.endpoint;
        if self.gate.observer != Observer::Disabled {
            self.gate
                .attempts
                .record(&self.request, endpoint, Operation::Process, 0);
            std::panic::panic_any(TestEgressBlocked);
        }
        self.gate
            .ledger
            .record(&self.request, endpoint, Operation::Process, 0);
        Ok(())
    }
}

impl Route {
    pub fn cln(
        self,
        method: ClnMethod,
        deadline: Instant,
        limit: usize,
    ) -> Result<Vec<u8>, ClnProcessError> {
        self.check()?;
        remaining(deadline).map_err(|_| ClnProcessError::Timeout)?;
        let config = self.request.cln.as_ref().ok_or(Error::InvalidEndpoint)?;
        if self.gate.observer != Observer::Disabled {
            self.gate
                .attempts
                .record(&self.request, &self.request.endpoint, Operation::Process, 0);
            if self.gate.observer == Observer::Strict
                || self.gate.cln_fixture.as_ref() != Some(&config.program)
            {
                std::panic::panic_any(TestEgressBlocked);
            }
        }
        let mut command = Command::new(&config.program);
        // No secret ever reaches argv: commando configurations are refused
        // before a request is built, because lightning-cli takes a rune only
        // on its command line.
        command.args(["--json", "--raw"]);
        for (flag, value) in [
            ("lightning-dir", &config.lightning_dir),
            ("rpc-file", &config.rpc_file),
            ("network", &config.network),
        ] {
            if let Some(value) = value {
                command.arg(format!("--{flag}={value}"));
            }
        }
        command
            .arg(method.name())
            .args(method.parameter())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        self.check()?;
        self.gate
            .ledger
            .record(&self.request, &self.request.endpoint, Operation::Process, 0);
        let mut child = Running(command.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                ClnProcessError::Missing
            } else {
                ClnProcessError::Io
            }
        })?);
        let stdout = child.0.stdout.take().ok_or(ClnProcessError::Io)?;
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::scope(|scope| {
            scope.spawn(move || {
                let mut bytes = Vec::new();
                let result = stdout
                    .take(limit.saturating_add(1) as u64)
                    .read_to_end(&mut bytes)
                    .map(|_| bytes)
                    .map_err(|_| ClnProcessError::Io);
                let _ = tx.send(result);
            });
            let result = (|| {
                let mut output = None;
                loop {
                    self.check()?;
                    let wait = remaining(deadline)
                        .map_err(|_| ClnProcessError::Timeout)?
                        .min(Duration::from_millis(5));
                    if output.is_none() {
                        match rx.recv_timeout(wait) {
                            Ok(result) => {
                                let bytes = result?;
                                if bytes.len() > limit {
                                    return Err(ClnProcessError::OutputLimit);
                                }
                                output = Some(bytes);
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                            Err(mpsc::RecvTimeoutError::Disconnected) => {
                                return Err(ClnProcessError::Io)
                            }
                        }
                    } else {
                        std::thread::sleep(wait);
                    }
                    if let Some(status) = child.0.try_wait().map_err(|_| ClnProcessError::Io)? {
                        if !status.success() {
                            return Err(ClnProcessError::Failed);
                        }
                        if let Some(bytes) = output.take() {
                            self.check()?;
                            return Ok(bytes);
                        }
                    }
                }
            })();
            let _ = child.0.kill();
            let _ = child.0.wait();
            result
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::{Consent, Ledger, Offline};
    use std::sync::{
        atomic::{AtomicU8, Ordering},
        Arc,
    };

    fn fake(body: &str) -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("fake-lightning-cli");
        kassiber_test_support::write_executable(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        (root, path)
    }
    fn config(program: PathBuf) -> ClnConfig {
        ClnConfig {
            program,
            lightning_dir: Some("private-dir".into()),
            rpc_file: Some("private-rpc".into()),
            network: Some("regtest".into()),
        }
    }
    fn gate(program: PathBuf) -> Gate {
        let mut gate = Gate::new(|| Offline::Online, Ledger::default()).with_cln_fixture(program);
        gate.observer = Observer::LoopbackAllowed;
        gate
    }
    fn deadline() -> Instant {
        Instant::now() + Duration::from_secs(2)
    }
    fn run(
        gate: &Gate,
        request: Request,
        deadline: Instant,
        limit: usize,
    ) -> Result<Vec<u8>, ClnProcessError> {
        let consent = Consent::explicit_trigger(&request);
        gate.authorize(request, Some(consent))
            .unwrap()
            .cln(ClnMethod::GetInfo, deadline, limit)
    }

    #[test]
    fn cln_process_pins_read_only_argv_and_redacted_ram_metadata() {
        let (_root, program) = fake(
            r#"printf '['; sep=; for a in "$@"; do printf '%s"%s"' "$sep" "$a"; sep=', '; done; echo ']'"#,
        );
        let gate = gate(program.clone());
        let request = Request::cln(config(program), [7; 32]);
        let bytes = run(&gate, request.clone(), deadline(), 4096).unwrap();
        let args: Vec<String> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            args,
            [
                "--json",
                "--raw",
                "--lightning-dir=private-dir",
                "--rpc-file=private-rpc",
                "--network=regtest",
                "getinfo"
            ]
        );
        let records = gate.ledger().snapshot(0, 2000).records;
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].operation, Operation::Process);
        assert_eq!(records[0].scheme, "cln");
        assert_eq!(records[0].host, "lightning-cli");
        let rendered = format!("{records:?} {request:?}");
        for secret in ["private-dir", "private-rpc"] {
            assert!(!rendered.contains(secret));
        }
        assert!(matches!(
            gate.authorize(request.clone(), Some(Consent::explicit_trigger(&request)))
                .unwrap()
                .connect(Duration::from_secs(1)),
            Err(Error::InvalidEndpoint)
        ));
        assert_eq!(
            [
                ClnMethod::GetInfo,
                ClnMethod::ListFunds,
                ClnMethod::ListPeerChannels,
                ClnMethod::ListForwards,
                ClnMethod::ListPays,
                ClnMethod::ListInvoices,
                ClnMethod::ListIncome,
                ClnMethod::ListBalances,
                ClnMethod::ListAccountEvents
            ]
            .map(ClnMethod::name),
            [
                "getinfo",
                "listfunds",
                "listpeerchannels",
                "listforwards",
                "listpays",
                "listinvoices",
                "bkpr-listincome",
                "bkpr-listbalances",
                "bkpr-listaccountevents"
            ]
        );
    }

    #[test]
    fn only_a_public_key_becomes_the_parameter_of_a_node_lookup() {
        let key = format!("02{}", "Ab".repeat(32));
        let method = ClnMethod::list_node(&key).unwrap();
        assert_eq!(method.name(), "listnodes");
        assert_eq!(method.parameter(), Some(key.to_lowercase()));
        assert_eq!(ClnMethod::ListPays.parameter(), None);
        for other in [
            "",
            "--commando=x",
            &key[2..],
            &format!("05{}", "ab".repeat(32)),
            &format!("02{}", "é".repeat(32)),
        ] {
            assert_eq!(ClnMethod::list_node(other), None, "{other}");
        }
    }

    #[test]
    fn cln_process_timeout_revocation_offline_exit_and_output_limit_reap_child() {
        for (body, expected) in [
            ("exec sleep 10", "timeout"),
            ("exit 9", "failed"),
            ("head -c 100000 /dev/zero | tr '\\0' x", "limit"),
        ] {
            let (_root, program) = fake(body);
            let gate = gate(program.clone());
            let request = Request::cln(config(program), [7; 32]);
            // A freshly written script's first exec can take ~100 ms on macOS
            // and far longer on a loaded host; only the timeout case may be
            // that short. The others pass on their error kind alone.
            let budget = if expected == "timeout" {
                Duration::from_millis(100)
            } else {
                Duration::from_secs(30)
            };
            let start = Instant::now();
            let result = run(&gate, request, start + budget, 32);
            assert!(
                match expected {
                    "timeout" => matches!(result, Err(ClnProcessError::Timeout)),
                    "failed" => matches!(result, Err(ClnProcessError::Failed)),
                    _ => matches!(result, Err(ClnProcessError::OutputLimit)),
                },
                "{result:?}"
            );
            // The sleeping child is killed, not waited for.
            if expected == "timeout" {
                assert!(start.elapsed() < Duration::from_secs(5));
            }
        }
        for revoke in [true, false] {
            let (_root, program) = fake("exec sleep 10");
            let state = Arc::new(AtomicU8::new(0));
            let observed = state.clone();
            let mut gate = Gate::new(
                move || {
                    if observed.load(Ordering::SeqCst) == 0 {
                        Offline::Online
                    } else {
                        Offline::Offline
                    }
                },
                Ledger::default(),
            )
            .with_cln_fixture(program.clone());
            gate.observer = Observer::LoopbackAllowed;
            let request = Request::cln(config(program), [7; 32]);
            let proof = Consent::explicit_trigger(&request);
            let route = gate.authorize(request, Some(proof.clone())).unwrap();
            std::thread::scope(|scope| {
                scope.spawn(move || {
                    std::thread::sleep(Duration::from_millis(30));
                    if revoke {
                        proof.revoke();
                    } else {
                        state.store(1, Ordering::SeqCst);
                    }
                });
                let start = Instant::now();
                let result = route.cln(ClnMethod::GetInfo, deadline(), 32);
                assert!(if revoke {
                    matches!(result, Err(ClnProcessError::Gate(Error::ConsentRevoked)))
                } else {
                    matches!(result, Err(ClnProcessError::Gate(Error::Offline)))
                });
                assert!(start.elapsed() < Duration::from_secs(5));
            });
        }
    }

    #[test]
    fn cln_process_test_observer_blocks_unapproved_children_before_spawn() {
        let (_root, program) = fake("echo 'guard did not stop child' >&2; exit 1");
        for strict in [false, true] {
            let mut gate = gate(program.clone());
            if strict {
                gate.observer = Observer::Strict;
            } else {
                gate.cln_fixture = None;
            }
            let request = Request::cln(config(program.clone()), [7; 32]);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run(&gate, request, deadline(), 32)
            }));
            assert!(result.unwrap_err().is::<TestEgressBlocked>());
            assert!(gate.ledger().snapshot(0, 2000).records.is_empty());
            assert_eq!(gate.attempts().records.len(), 1);
        }
    }
}
