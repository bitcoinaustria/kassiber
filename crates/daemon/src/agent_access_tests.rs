//! `tests/test_daemon_agent_session.py` against a fake broker with the
//! broker's lease semantics, a scripted clock and a disposable preference
//! file.

use super::*;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq)]
enum Call {
    Unlock {
        data_root: String,
        passphrase: Option<Vec<u8>>,
        preserve_unlock_mode: bool,
        workspace: Option<String>,
        profile: Option<String>,
        preference_env: Vec<(String, String)>,
    },
    Status(String),
    Decide(String, String, bool),
    Lock(String, String, bool),
    Ping,
}

#[derive(Default)]
struct BrokerState {
    calls: Vec<Call>,
    /// A live lease someone already holds.
    lease_id: Option<String>,
    stopped: bool,
    lock_fails: bool,
    /// What the broker's grant replaces.
    previous_mode: &'static str,
    sessions: Vec<Value>,
    decisions: Vec<(String, bool, Vec<u8>)>,
    /// Lock looks "stopped" but the broker lives.
    connection_lost: bool,
    /// Ping fails with a transient I/O error (`TimedOut` or `Eof`) rather than absent broker.
    ping_transient_error: Option<&'static str>,
    /// Status reads fail as an unreachable broker's do.
    status_fails: bool,
    /// The capability each grant request asked for.
    capabilities: Vec<String>,
}

#[derive(Clone)]
struct FakeBroker(Arc<Mutex<BrokerState>>);

impl FakeBroker {
    fn new() -> Self {
        FakeBroker(Arc::new(Mutex::new(BrokerState {
            previous_mode: "manual",
            ..BrokerState::default()
        })))
    }
    fn state(&self) -> std::sync::MutexGuard<'_, BrokerState> {
        self.0.lock().unwrap()
    }
    fn calls(&self) -> Vec<Call> {
        self.state().calls.clone()
    }
    fn names(&self) -> Vec<&'static str> {
        self.calls()
            .iter()
            .map(|call| match call {
                Call::Unlock { .. } => "unlock",
                Call::Status(_) => "status",
                Call::Decide(..) => "decide",
                Call::Lock(..) => "lock",
                Call::Ping => "ping",
            })
            .collect()
    }
}

fn refused() -> kassiber_operator::Error {
    kassiber_operator::Error::Io(std::io::Error::from(std::io::ErrorKind::ConnectionRefused))
}

fn app(code: &str) -> kassiber_operator::Error {
    kassiber_operator::Error::App(AppError::new(code, code))
}

impl AgentBroker for FakeBroker {
    fn unlock(
        &self,
        spec: &UnlockSpec<'_>,
    ) -> kassiber_operator::Result<(Value, Option<kassiber_operator::client::DesktopLeaseWatch>)>
    {
        let mut state = self.state();
        state.calls.push(Call::Unlock {
            data_root: spec.data_root.to_owned(),
            passphrase: spec.passphrase.map(<[u8]>::to_vec),
            preserve_unlock_mode: spec.preserve_unlock_mode,
            workspace: spec.workspace.map(str::to_owned),
            profile: spec.profile.map(str::to_owned),
            preference_env: spec.preference_env.to_vec(),
        });
        state.capabilities.push(spec.capability.to_owned());
        if state.lease_id.is_some() {
            return Err(app("operator_lease_exists"));
        }
        state.lease_id = Some("desktop-lease".into());
        let previous_mode = if spec.preserve_unlock_mode {
            Value::Null
        } else {
            s(state.previous_mode)
        };
        Ok((
            dict([
                ("lease", s("unlocked")),
                ("lease_id", s("desktop-lease")),
                ("expires_at", s("2026-09-28T18:00:00Z")),
                ("previous_mode", previous_mode),
            ]),
            None,
        ))
    }
    fn status(&self, data_root: &str) -> kassiber_operator::Result<Value> {
        let mut state = self.state();
        state.calls.push(Call::Status(data_root.to_owned()));
        if state.status_fails {
            return Err(refused());
        }
        let Some(lease_id) = state.lease_id.clone().filter(|_| !state.stopped) else {
            return Ok(dict([("broker", s("running")), ("lease", s("locked"))]));
        };
        let calls: i64 = state
            .sessions
            .iter()
            .map(|session| match get(session, "calls") {
                Some(Value::Int(calls)) => i64::try_from(calls.clone()).unwrap(),
                _ => 0,
            })
            .sum();
        Ok(dict([
            ("broker", s("running")),
            ("lease", s("unlocked")),
            ("lease_id", s(lease_id.as_str())),
            ("agent_scope", Value::Bool(true)),
            (
                "agent",
                dict([
                    ("calls", Value::from(calls)),
                    ("last_call_at", Value::Null),
                    ("idle_remaining_seconds", Value::from(800)),
                    ("sessions", Value::List(state.sessions.clone())),
                ]),
            ),
        ]))
    }
    fn decide(
        &self,
        data_root: &str,
        session_id: &str,
        allow: bool,
        control: &[u8],
    ) -> kassiber_operator::Result<Value> {
        let mut state = self.state();
        state.calls.push(Call::Decide(
            data_root.to_owned(),
            session_id.to_owned(),
            allow,
        ));
        state
            .decisions
            .push((session_id.to_owned(), allow, control.to_vec()));
        for session in &mut state.sessions {
            if get(session, "id") == Some(&s(session_id)) {
                kassiber_envelope::set(
                    session,
                    "state",
                    s(if allow { "allowed" } else { "denied" }),
                );
            }
        }
        Ok(dict([("id", s(session_id))]))
    }
    fn lock(
        &self,
        data_root: &str,
        expected_lease_id: &str,
        restore_manual: bool,
    ) -> kassiber_operator::Result<Value> {
        let mut state = self.state();
        state.calls.push(Call::Lock(
            data_root.to_owned(),
            expected_lease_id.to_owned(),
            restore_manual,
        ));
        if state.lock_fails {
            return Err(app("operator_protocol_error"));
        }
        if state.stopped || state.connection_lost {
            return Ok(dict([
                ("broker", s("stopped")),
                ("locked", Value::Bool(true)),
                ("lease_existed", Value::Bool(false)),
            ]));
        }
        if state
            .lease_id
            .as_deref()
            .is_some_and(|lease| lease != expected_lease_id)
        {
            return Ok(dict([
                ("locked", Value::Bool(false)),
                ("lease_existed", Value::Bool(true)),
                ("kept", Value::Bool(true)),
            ]));
        }
        state.lease_id = None;
        Ok(dict([
            ("locked", Value::Bool(true)),
            ("mode_restored", Value::Bool(restore_manual)),
        ]))
    }
    fn ping(&self) -> kassiber_operator::Result<Value> {
        let mut state = self.state();
        state.calls.push(Call::Ping);
        if let Some(kind) = state.ping_transient_error {
            return Err(match kind {
                "timeout" => {
                    kassiber_operator::Error::Io(std::io::Error::from(std::io::ErrorKind::TimedOut))
                }
                _ => kassiber_operator::Error::Eof("broker busy"),
            });
        }
        if state.stopped {
            return Err(refused());
        }
        Ok(dict([("generation", s("g"))]))
    }
}

/// `time.monotonic`, scripted: queued readings first, then a base.
#[derive(Clone)]
struct Clock(Arc<Mutex<(Instant, Vec<Instant>)>>);

impl Clock {
    fn new() -> Self {
        Clock(Arc::new(Mutex::new((Instant::now(), Vec::new()))))
    }
    fn now(&self) -> Instant {
        let mut clock = self.0.lock().unwrap();
        if clock.1.is_empty() {
            clock.0
        } else {
            clock.1.remove(0)
        }
    }
    fn set(&self, at: Instant) {
        self.0.lock().unwrap().0 = at;
    }
    fn queue(&self, readings: &[Instant]) {
        self.0.lock().unwrap().1.extend_from_slice(readings);
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    preference: PathBuf,
    broker: FakeBroker,
    refuse: Arc<Mutex<Option<&'static str>>>,
    clock: Clock,
    access: AgentAccess,
    data_root: String,
    book_open: bool,
    passphrase: Option<String>,
    mode: &'static str,
    scope: Option<(String, String)>,
    preference_env: Vec<(String, String)>,
}

const CONTROL: [u8; 32] = [7; 32];

impl Fixture {
    fn new() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let preference = dir.path().join("agent-access.json");
        kassiber_setup::agent_access::set_switches(&preference, Some(true), None).unwrap();
        let broker = FakeBroker::new();
        let refuse: Arc<Mutex<Option<&'static str>>> = Arc::new(Mutex::new(None));
        let clock = Clock::new();
        let access = {
            let (broker, refuse, clock, preference) = (
                broker.clone(),
                Arc::clone(&refuse),
                clock.clone(),
                preference.clone(),
            );
            AgentAccess::with(
                Box::new(move || {
                    if let Some(reason) = *refuse.lock().unwrap() {
                        panic!("{reason}");
                    }
                    Box::new(broker.clone()) as Box<dyn AgentBroker>
                }),
                Box::new(move || clock.now()),
                Box::new(move || Ok(preference.clone())),
                Box::new(|| Ok(Zeroizing::new(CONTROL.to_vec()))),
            )
        };
        Fixture {
            data_root: dir.path().join("data").to_string_lossy().into_owned(),
            _dir: dir,
            preference,
            broker,
            refuse,
            clock,
            access,
            book_open: true,
            passphrase: Some("correct horse".into()),
            mode: "manual",
            scope: Some(("ws-1".into(), "prof-1".into())),
            preference_env: Vec::new(),
        }
    }

    fn refuse_broker(&self, reason: &'static str) {
        *self.refuse.lock().unwrap() = Some(reason);
    }

    fn with<T>(&mut self, body: impl FnOnce(&mut AgentAccess, &Desktop<'_>) -> T) -> T {
        let mode = self.mode;
        let unlock_mode = move || mode.to_owned();
        let desktop = Desktop {
            data_root: &self.data_root,
            book_open: self.book_open,
            passphrase: self.passphrase.as_deref(),
            unlock_mode: &unlock_mode,
            scope: self.scope.clone(),
            preference_env: self.preference_env.clone(),
        };
        body(&mut self.access, &desktop)
    }

    fn state(&mut self, refresh: bool) -> Value {
        self.with(|access, desktop| access.session_state(desktop, refresh))
            .unwrap()
    }
    fn unlock(&mut self) -> Result<Value, AppError> {
        self.with(|access, desktop| access.unlock(desktop))
    }
    fn lock(&mut self) -> Result<Value, AppError> {
        self.with(|access, desktop| access.lock(desktop))
    }
    fn payload(&mut self, kind: &str, args: Value) -> Result<Value, AppError> {
        self.with(|access, desktop| access.payload(desktop, kind, Some(&args)))
    }
    fn lease(&self) -> &DesktopAgentLease {
        self.access.lease.as_ref().expect("a desktop lease")
    }
}

fn json(text: &str) -> Value {
    kassiber_pytext::loads(text).unwrap()
}

fn field<'a>(value: &'a Value, key: &str) -> &'a Value {
    get(value, key).unwrap_or_else(|| panic!("{key} missing in {value:?}"))
}

#[test]
fn test_status_never_contacts_the_broker() {
    let mut fixture = Fixture::new();
    fixture.refuse_broker("status must not construct a broker client");
    assert_eq!(
        fixture.state(false),
        json(r#"{"needed": true, "active": false, "encrypted": true, "expires_at": null}"#)
    );
    let payload = fixture
        .payload("ui.agent_access.status", json("{}"))
        .unwrap();
    assert_eq!(field(&payload, "mcp_available"), &Value::Bool(true));
    assert_eq!(
        field(field(&payload, "session"), "active"),
        &Value::Bool(false)
    );
}

#[test]
fn test_unlock_grants_a_read_lease_only_if_none_exists() {
    let mut fixture = Fixture::new();
    let state = fixture.unlock().unwrap();
    assert_eq!(
        state,
        json(
            r#"{"needed": true, "active": true, "encrypted": true, "expires_at": "2026-09-28T18:00:00Z", "idle_timeout_seconds": 900}"#
        )
    );
    assert_eq!(
        fixture.broker.calls(),
        [Call::Unlock {
            data_root: fixture.data_root.clone(),
            passphrase: Some(b"correct horse".to_vec()),
            preserve_unlock_mode: false,
            workspace: Some("ws-1".into()),
            profile: Some("prof-1".into()),
            preference_env: Vec::new(),
        }]
    );
    // A fresh random control secret, kept only in the daemon.
    assert_eq!(fixture.lease().control.as_slice(), CONTROL);
    assert!(!format!("{:?}", fixture.lease()).contains("7, 7"));
    // Asking again is idempotent and does not reach the broker.
    fixture.unlock().unwrap();
    assert_eq!(fixture.broker.calls().len(), 1);
}

#[test]
fn test_the_grant_requests_eight_hours_read_password_agent_scope() {
    // The product broker adapter sends exactly Python's unlock options.
    assert_eq!(DESKTOP_AGENT_LEASE_SECONDS, 8 * 60 * 60);
    assert_eq!(AGENT_IDLE_TIMEOUT_SECONDS, 900);
    assert_eq!(CHECK_INTERVAL, Duration::from_secs(30));
    assert_eq!(RETRY_INTERVAL, Duration::from_secs(5));
    assert_eq!(GIVE_UP_AFTER_EXPIRY, Duration::from_secs(60));
}

#[test]
fn test_unlock_leases_the_users_external_agents_grant() {
    let mut fixture = Fixture::new();
    kassiber_setup::agent_access::set(
        &fixture.preference,
        kassiber_setup::agent_access::Changes {
            grant: Some(s("accounting_decisions")),
            agent_access: Some(s("full")),
            ..Default::default()
        },
    )
    .unwrap();
    fixture.unlock().unwrap();
    assert_eq!(
        fixture.broker.state().capabilities,
        ["accounting_decisions"]
    );
}

#[test]
fn test_a_new_grant_ends_the_agent_lease() {
    let mut fixture = Fixture::new();
    fixture.unlock().unwrap();
    // The same grant again keeps the lease.
    fixture
        .payload("ui.agent_access.configure", json(r#"{"grant": "read"}"#))
        .unwrap();
    assert_eq!(fixture.broker.names().last(), Some(&"unlock"));
    // A new one ends it: the next unlock leases exactly that grant.
    let payload = fixture
        .payload(
            "ui.agent_access.configure",
            json(r#"{"grant": "operator"}"#),
        )
        .unwrap();
    assert_eq!(field(&payload, "grant"), &s("operator"));
    assert_eq!(fixture.broker.names().last(), Some(&"lock"));
    fixture.unlock().unwrap();
    assert_eq!(fixture.broker.state().capabilities, ["read", "operator"]);
}

#[test]
fn test_locking_names_the_lease_and_restores_manual_in_the_broker() {
    let mut fixture = Fixture::new();
    fixture.unlock().unwrap();
    fixture.lock().unwrap();
    assert_eq!(
        fixture.broker.calls().last(),
        Some(&Call::Lock(
            fixture.data_root.clone(),
            "desktop-lease".into(),
            true
        ))
    );
    assert!(fixture.access.lease.is_none());
}

#[test]
fn test_only_a_book_the_broker_saw_as_manual_is_restored() {
    // The desktop read "manual", but the mode changed before the grant.
    let mut fixture = Fixture::new();
    fixture.broker.state().previous_mode = "brokered";
    fixture.unlock().unwrap();
    fixture.lock().unwrap();
    assert!(matches!(
        fixture.broker.calls().last(),
        Some(Call::Lock(_, _, false))
    ));
}

#[test]
fn test_an_existing_lease_is_neither_replaced_nor_locked() {
    let mut fixture = Fixture::new();
    fixture.broker.state().lease_id = Some("terminal-lease".into());
    let state = fixture.unlock().unwrap();
    assert_eq!(field(&state, "existing_lease"), &Value::Bool(true));
    assert_eq!(field(&state, "active"), &Value::Bool(false));
    assert!(fixture.access.lease.is_none());
    fixture.access.end_lease(false).unwrap();
    assert_eq!(fixture.broker.names(), ["unlock"]);
    assert_eq!(
        fixture.broker.state().lease_id.as_deref(),
        Some("terminal-lease")
    );
}

#[test]
fn test_a_stopped_broker_ends_the_lease_without_touching_the_mode() {
    let mut fixture = Fixture::new();
    fixture.unlock().unwrap();
    fixture.broker.state().stopped = true;
    fixture.access.end_lease(false).unwrap();
    // Its leases ended with it; nothing writes the mode here.
    assert!(fixture.access.lease.is_none());
    assert_eq!(fixture.broker.names(), ["unlock", "lock", "ping"]);
}

#[test]
fn test_a_failed_lock_keeps_the_lease_visible_and_retries() {
    let mut fixture = Fixture::new();
    fixture.unlock().unwrap();
    fixture.broker.state().lock_fails = true;
    let error = fixture.lock().unwrap_err();
    assert_eq!(error.code, "agent_lease_lock_failed");
    assert!(error.retryable);
    assert_eq!(field(&fixture.state(false), "active"), &Value::Bool(true));
    // Session-end paths do not raise, and keep the lease for the loop.
    fixture.access.end_lease(false).unwrap();
    assert!(fixture.lease().ending);
    fixture.broker.state().lock_fails = false;
    fixture.access.expire().unwrap(); // before the retry time
    assert!(fixture.access.lease.is_some());
    let retry_at = fixture.lease().retry_at.unwrap();
    fixture.clock.set(retry_at + Duration::from_secs(1));
    fixture.access.expire().unwrap();
    assert!(fixture.access.lease.is_none());
    assert!(fixture.broker.state().lease_id.is_none());
}

#[test]
fn test_a_lost_connection_is_not_taken_for_a_stopped_broker() {
    let mut fixture = Fixture::new();
    fixture.unlock().unwrap();
    fixture.broker.state().connection_lost = true;
    fixture.access.end_lease(false).unwrap();
    assert!(fixture.lease().ending);
}

#[test]
fn test_the_local_deadline_starts_before_the_grant_request() {
    let mut fixture = Fixture::new();
    let base = Instant::now();
    let (started, granted) = (
        base + Duration::from_secs(100),
        base + Duration::from_secs(250),
    );
    fixture.clock.set(granted);
    fixture.clock.queue(&[started, granted, granted]);
    fixture.unlock().unwrap();
    let lease_seconds = Duration::from_secs(DESKTOP_AGENT_LEASE_SECONDS as u64);
    assert_eq!(fixture.lease().expires, started + lease_seconds);
    // Giving up waits from after the grant, when the broker's lease began.
    assert_eq!(
        fixture.lease().give_up,
        granted + lease_seconds + GIVE_UP_AFTER_EXPIRY
    );
    assert_eq!(fixture.lease().next_check, granted + CHECK_INTERVAL);
}

#[test]
fn test_an_expired_lease_is_not_shown_and_is_cleaned_up() {
    let mut fixture = Fixture::new();
    fixture.unlock().unwrap();
    // The broker expired it on its own.
    fixture.broker.state().lease_id = None;
    let after = fixture.lease().expires + Duration::from_secs(1);
    fixture.clock.set(after);
    assert_eq!(field(&fixture.state(false), "active"), &Value::Bool(false));
    fixture.access.expire().unwrap();
    assert!(fixture.access.lease.is_none());
    assert!(matches!(
        fixture.broker.calls().last(),
        Some(Call::Lock(_, _, true))
    ));
}

#[test]
fn test_expire_leaves_a_live_lease_alone() {
    let mut fixture = Fixture::new();
    fixture.unlock().unwrap();
    fixture.access.expire().unwrap();
    assert!(fixture.access.lease.is_some());
    assert_eq!(fixture.broker.calls().len(), 1);
}

#[test]
fn test_unlock_requires_agents_on() {
    let mut fixture = Fixture::new();
    fixture.refuse_broker("no broker contact while agents are off");
    kassiber_setup::agent_access::set_switches(&fixture.preference, Some(false), None).unwrap();
    assert_eq!(fixture.unlock().unwrap_err().code, "mcp_disabled");
    kassiber_setup::agent_access::set_switches(&fixture.preference, Some(true), Some(false))
        .unwrap();
    assert_eq!(fixture.unlock().unwrap_err().code, "ai_features_disabled");
}

#[test]
fn test_unlock_requires_an_open_book_and_supports_plaintext_and_unattended_books() {
    // Closed book refuses without touching the broker.
    let mut fixture = Fixture::new();
    fixture.refuse_broker("no broker contact without an open book");
    fixture.book_open = false;
    assert_eq!(field(&fixture.state(false), "needed"), &Value::Bool(false));
    let error = fixture.unlock().unwrap_err();
    assert_eq!(error.code, "agent_unlock_unavailable");

    // Plaintext / Demo book opens a desktop agent session with passphrase=None,
    // preserve_unlock_mode=true, and preference_env carried through.
    let mut plain = Fixture::new();
    plain.passphrase = None;
    plain.preference_env = vec![(
        "KASSIBER_AGENT_ACCESS_FILE".into(),
        "/tmp/demo/agent-access.json".into(),
    )];
    assert_eq!(
        plain.state(false),
        json(r#"{"needed": true, "active": false, "encrypted": false, "expires_at": null}"#)
    );
    let state = plain.unlock().unwrap();
    assert_eq!(field(&state, "active"), &Value::Bool(true));
    assert_eq!(field(&state, "encrypted"), &Value::Bool(false));
    assert_eq!(
        plain.broker.calls(),
        [Call::Unlock {
            data_root: plain.data_root.clone(),
            passphrase: None,
            preserve_unlock_mode: true,
            workspace: Some("ws-1".into()),
            profile: Some("prof-1".into()),
            preference_env: vec![(
                "KASSIBER_AGENT_ACCESS_FILE".into(),
                "/tmp/demo/agent-access.json".into(),
            )],
        }]
    );
    // Locking never writes `manual` mode back onto a plaintext book.
    plain.lock().unwrap();
    assert_eq!(
        plain.broker.calls().last(),
        Some(&Call::Lock(
            plain.data_root.clone(),
            "desktop-lease".into(),
            false,
        ))
    );
}

#[test]
fn test_a_remembered_unlock_book_opens_a_session_without_clobbering_unattended() {
    let mut fixture = Fixture::new();
    fixture.mode = "unattended";
    assert_eq!(field(&fixture.state(false), "needed"), &Value::Bool(true));
    let state = fixture.unlock().unwrap();
    assert_eq!(field(&state, "active"), &Value::Bool(true));
    assert_eq!(
        fixture.broker.calls(),
        [Call::Unlock {
            data_root: fixture.data_root.clone(),
            passphrase: Some(b"correct horse".to_vec()),
            preserve_unlock_mode: true,
            workspace: Some("ws-1".into()),
            profile: Some("prof-1".into()),
            preference_env: Vec::new(),
        }]
    );
    fixture.lock().unwrap();
    assert_eq!(
        fixture.broker.calls().last(),
        Some(&Call::Lock(
            fixture.data_root.clone(),
            "desktop-lease".into(),
            false,
        ))
    );
}

#[test]
fn test_turning_agents_off_ends_the_agent_lease() {
    let mut fixture = Fixture::new();
    fixture.unlock().unwrap();
    let payload = fixture
        .payload(
            "ui.agent_access.configure",
            json(r#"{"mcp_enabled": false}"#),
        )
        .unwrap();
    assert_eq!(field(&payload, "mcp_available"), &Value::Bool(false));
    assert_eq!(fixture.broker.names().last(), Some(&"lock"));
    assert_eq!(
        field(field(&payload, "session"), "active"),
        &Value::Bool(false)
    );
    assert_eq!(
        kassiber_envelope::daemon_line(&payload).unwrap(),
        "{\"mcp_enabled\":false,\"ai_features_enabled\":null,\"mcp_available\":false,\"reason\":\"mcp_disabled\",\"grant\":\"read\",\"agent_access\":\"restricted\",\"access_recorded\":false,\"session\":{\"needed\":true,\"active\":false,\"encrypted\":true,\"expires_at\":null}}\n"
    );
}

#[test]
fn test_a_refresh_without_a_desktop_session_stays_in_memory() {
    let mut fixture = Fixture::new();
    fixture.refuse_broker("no session: a refresh must not contact the broker");
    assert_eq!(field(&fixture.state(true), "active"), &Value::Bool(false));
    let payload = fixture
        .payload("ui.agent_access.status", json(r#"{"refresh": true}"#))
        .unwrap();
    assert_eq!(
        field(field(&payload, "session"), "active"),
        &Value::Bool(false)
    );
}

#[test]
fn test_a_refresh_notices_a_session_the_broker_ended() {
    let mut fixture = Fixture::new();
    fixture.unlock().unwrap();
    // Idle timeout in the broker.
    fixture.broker.state().lease_id = None;
    let state = fixture.state(true);
    assert_eq!(field(&state, "active"), &Value::Bool(false));
    assert!(fixture.access.lease.is_none());
    assert_eq!(fixture.broker.names().last(), Some(&"lock"));
}

#[test]
fn test_allowing_an_agent_proves_the_control_secret() {
    let mut fixture = Fixture::new();
    fixture.unlock().unwrap();
    fixture.broker.state().sessions = vec![json(
        r#"{"id": "s1", "label": "claude", "pid": 41, "state": "pending", "calls": 0}"#,
    )];
    let payload = fixture
        .payload(
            "ui.agent_access.pairing",
            json(r#"{"session_id": "s1", "allow": true}"#),
        )
        .unwrap();
    assert_eq!(
        fixture.broker.state().decisions,
        [("s1".to_owned(), true, CONTROL.to_vec())]
    );
    let agents = field(field(&payload, "session"), "agents");
    let Value::List(agents) = agents else {
        panic!("{agents:?}")
    };
    assert_eq!(field(&agents[0], "state"), &s("allowed"));
}

#[test]
fn test_pairing_needs_the_desktop_session_and_valid_arguments() {
    let mut fixture = Fixture::new();
    fixture.refuse_broker("no session: nothing to decide");
    let error = fixture
        .with(|access, desktop| access.decide(desktop, Some(&s("s1")), Some(&Value::Bool(true))))
        .unwrap_err();
    assert_eq!(error.code, "agent_unlock_unavailable");
    for args in [
        r#"{"session_id": "s1"}"#,
        r#"{"session_id": "", "allow": true}"#,
        r#"{"allow": "yes", "session_id": "s1"}"#,
        r#"{"session_id": 5, "allow": true}"#,
    ] {
        let error = fixture
            .payload("ui.agent_access.pairing", json(args))
            .unwrap_err();
        assert_eq!(error.code, "validation", "{args}");
        assert_eq!(
            error.message,
            "ui.agent_access.pairing takes a session_id and a boolean allow"
        );
    }
    let error = fixture
        .payload("ui.agent_access.status", json(r#"{"refresh": "yes"}"#))
        .unwrap_err();
    assert_eq!(
        error.message,
        "ui.agent_access.status got unexpected arguments"
    );
    assert_eq!(error.details, Some(json(r#"{"unknown": []}"#)));
    // A refresh flag is an unknown argument of pairing.
    let error = fixture
        .payload(
            "ui.agent_access.pairing",
            json(r#"{"session_id": "s1", "allow": true, "refresh": false}"#),
        )
        .unwrap_err();
    assert_eq!(error.details, Some(json(r#"{"unknown": ["refresh"]}"#)));
}

/// A daemon whose agent access is the fixture's.
fn desktop_daemon(fixture: &mut Fixture) -> crate::Daemon {
    let store = kassiber_runtime::fake::FakeStore::new(Default::default());
    let bootstrap =
        kassiber_runtime::store::BookStore::bootstrap(&store, &Default::default()).unwrap();
    let mut daemon = crate::Daemon::new(
        std::sync::Arc::new(store),
        crate::DaemonConfig {
            build: kassiber_runtime::BuildInfo {
                version: "synthetic",
                channel: None,
                commit: None,
            },
            bootstrap,
        },
        crate::output::Output::new(Box::new(std::io::sink())),
    );
    std::mem::swap(&mut daemon.agent_access, &mut fixture.access);
    daemon.unlocked_passphrase = Some(kassiber_runtime::store::Secret::new("correct horse".into()));
    daemon
}

#[test]
fn prompt_interrupt_revokes_lease_before_queued_requests_run() {
    use crate::input::{Chunk, Input};
    let mut fixture = Fixture::new();
    fixture.unlock().unwrap();
    let mut daemon = desktop_daemon(&mut fixture);
    let (tx, rx) = std::sync::mpsc::channel();
    let mut input = Input::new(rx);
    let first = Chunk::Text(r#"{"kind":"status","args":{"note":"daemon.lock"}}"#.into());
    let lock = Chunk::Text(r#"{"kind":"daemon.lock","request_id":4}"#.into());
    input.defer(first.clone());
    let result = daemon.with_prompt_interrupt(&mut input, |_, cancelled| {
        assert!(!cancelled());
        tx.send(lock.clone()).unwrap();
        assert!(cancelled());
        Ok((None, false))
    });
    assert!(matches!(result, Err(crate::Failure::App(e)) if e.code=="interaction_cancelled"));
    assert!(fixture.broker.state().lease_id.is_none());
    assert!(daemon.unlocked_passphrase.is_none());
    assert_eq!(input.next_chunk(), first);
    assert_eq!(input.next_chunk(), lock);
    daemon.lock().unwrap();
    assert_eq!(fixture.broker.names(), ["unlock", "lock"]);
}

#[test]
fn agent_only_lock_interrupts_a_prompt_without_closing_the_desktop() {
    use crate::input::{Chunk, Input};
    let mut fixture = Fixture::new();
    fixture.unlock().unwrap();
    let mut daemon = desktop_daemon(&mut fixture);
    let (tx, rx) = std::sync::mpsc::channel();
    let mut input = Input::new(rx);
    let lock = Chunk::Text(r#"{"kind":"ui.agent_access.lock"}"#.into());
    let result = daemon.with_prompt_interrupt(&mut input, |_, cancelled| {
        assert!(!cancelled());
        tx.send(lock.clone()).unwrap();
        assert!(cancelled());
        Ok((None, false))
    });
    assert!(matches!(result, Err(crate::Failure::App(e)) if e.code=="interaction_cancelled"));
    assert!(fixture.broker.state().lease_id.is_none());
    assert!(daemon.unlocked_passphrase.is_some());
    assert_eq!(input.next_chunk(), lock);
}

#[test]
fn test_ending_the_desktop_session_ends_the_agent_lease() {
    let mut fixture = Fixture::new();
    fixture.unlock().unwrap();
    let mut daemon = desktop_daemon(&mut fixture);
    daemon.lock().unwrap();
    assert_eq!(fixture.broker.names().last(), Some(&"lock"));
    assert!(fixture.broker.state().lease_id.is_none());
    assert!(daemon.agent_access.lease.is_none());
    assert!(daemon.unlocked_passphrase.is_none());

    // So does the daemon's exit.
    let mut fixture = Fixture::new();
    fixture.unlock().unwrap();
    let mut daemon = desktop_daemon(&mut fixture);
    daemon.shutdown_resources();
    assert_eq!(fixture.broker.names(), ["unlock", "lock"]);
    assert!(daemon.agent_access.lease.is_none());
}

/// A broker endpoint that answers one ping with this build, then records the
/// grant request and closes.
struct Grant {
    connections: Mutex<Vec<Vec<Value>>>,
    sent: Arc<Mutex<Vec<Value>>>,
}

struct Recorded {
    replies: Vec<Value>,
    sent: Arc<Mutex<Vec<Value>>>,
}

impl kassiber_operator::protocol::FrameChannel for Recorded {
    fn send_json(&mut self, payload: &Value) -> kassiber_operator::Result<()> {
        self.sent.lock().unwrap().push(payload.clone());
        Ok(())
    }
    fn receive_json(&mut self) -> kassiber_operator::Result<Value> {
        if self.replies.is_empty() {
            return Err(kassiber_operator::Error::Eof("closed"));
        }
        Ok(self.replies.remove(0))
    }
    fn send_secret(&mut self, _: &str, _: &[u8]) -> kassiber_operator::Result<()> {
        unreachable!("the grant stops before its secrets")
    }
    fn receive_secret(&mut self, _: &str) -> kassiber_operator::Result<Zeroizing<Vec<u8>>> {
        unreachable!()
    }
    fn close(&mut self) {}
}

impl kassiber_operator::client::Host for Grant {
    fn connect(
        &self,
        _: Duration,
        _: Option<Duration>,
    ) -> kassiber_operator::Result<Box<dyn kassiber_operator::protocol::FrameChannel>> {
        let mut connections = self.connections.lock().unwrap();
        let replies = if connections.is_empty() {
            Vec::new()
        } else {
            connections.remove(0)
        };
        Ok(Box::new(Recorded {
            replies,
            sent: Arc::clone(&self.sent),
        }))
    }
    fn launch_broker(
        &self,
        _: bool,
    ) -> kassiber_operator::Result<kassiber_operator::client::LostElection> {
        panic!("a broker answers")
    }
    fn startup_timeout(&self) -> Duration {
        Duration::ZERO
    }
    fn build_identity(&self) -> Value {
        json(r#"{"version": "1"}"#)
    }
    fn token_hex(&self, _: usize) -> kassiber_operator::Result<String> {
        Ok("00".repeat(16))
    }
    fn current_dir(&self) -> std::io::Result<PyStr> {
        Ok(PyStr::from("/"))
    }
    fn env_var(&self, _: &str) -> Option<String> {
        None
    }
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn sleep(&self, _: Duration) {}
    fn warn(&self, _: &str) {}
}

#[test]
fn test_the_desktop_grant_asks_for_an_agent_only_read_lease() {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let client = BrokerClient::new(Grant {
        connections: Mutex::new(vec![vec![json(
            r#"{"ok": true, "data": {"generation": "g", "build": {"version": "1"}}}"#,
        )]]),
        sent: Arc::clone(&sent),
    });
    let refused = AgentBroker::unlock(
        &client,
        &UnlockSpec {
            data_root: "/book",
            passphrase: Some(b"pw"),
            control: &CONTROL,
            capability: "read",
            preserve_unlock_mode: false,
            workspace: Some("ws-1"),
            profile: Some("prof-1"),
            preference_env: &[],
        },
    );
    assert!(refused.unwrap_err().is_connection());
    let sent = sent.lock().unwrap();
    assert_eq!(field(&sent[0], "action"), &s("ping"));
    assert_eq!(
        kassiber_envelope::daemon_line(&sent[1]).unwrap(),
        "{\"version\":3,\"action\":\"unlock\",\"data_root\":\"/book\",\"duration_seconds\":28800,\"capability\":\"read\",\"authentication_method\":\"password\",\"only_if_locked\":true,\"agent_scope\":true,\"idle_timeout_seconds\":900,\"desktop_owner_watch\":true,\"workspace\":\"ws-1\",\"profile\":\"prof-1\"}\n"
    );
}

#[test]
fn test_lock_retains_lease_when_ping_sees_transient_timeout_or_eof() {
    for kind in ["timeout", "eof"] {
        let mut fixture = Fixture::new();
        fixture.unlock().unwrap();
        {
            let mut state = fixture.broker.state();
            state.connection_lost = true;
            state.ping_transient_error = Some(kind);
        }
        let err = fixture.access.end_lease(true).unwrap_err();
        assert_eq!(err.code, "agent_lease_lock_failed", "{kind}: {err:?}");
        // Must NOT forget the lease on transient ping timeout/EOF: the broker
        // may still be alive and serving paired agents.
        assert!(
            fixture.access.lease.is_some(),
            "{kind}: lease must be retained until revocation is confirmed"
        );

        // Once the broker is genuinely absent (ConnectionRefused), end_lease clears it.
        {
            let mut state = fixture.broker.state();
            state.ping_transient_error = None;
            state.stopped = true;
        }
        fixture.access.end_lease(true).unwrap();
        assert!(fixture.access.lease.is_none());
    }
}

#[test]
fn test_unlock_requires_complete_workspace_and_profile_scope() {
    for bad_scope in [
        None,
        Some(("".to_owned(), "prof-1".to_owned())),
        Some(("ws-1".to_owned(), "".to_owned())),
    ] {
        let mut fixture = Fixture::new();
        fixture.refuse_broker("incomplete scope must fail before contacting the broker");
        fixture.scope = bad_scope;
        let err = fixture.unlock().unwrap_err();
        assert_eq!(err.code, "agent_unlock_unavailable");
    }
}

#[test]
fn test_effective_preference_env_fails_closed_when_offline_preference_cannot_resolve() {
    // An unresolvable/invalid offline preference override must fail closed
    // instead of silently omitting KASSIBER_OFFLINE_PREFERENCE_FILE.
    let mut environ = std::collections::BTreeMap::new();
    environ.insert(
        std::ffi::OsString::from("KASSIBER_OFFLINE_PREFERENCE_FILE"),
        std::ffi::OsString::from("~nonexistent_user_for_kassiber_test/offline.json"),
    );
    let ctx = kassiber_paths::Context {
        platform: kassiber_paths::Platform::Macos,
        home: PathBuf::from("/tmp"),
        environ,
    };
    let err = effective_preference_env_for(&ctx).unwrap_err();
    assert_eq!(err.code, "agent_unlock_unavailable");
}

#[test]
fn test_daemon_lock_fails_on_unconfirmed_broker_revocation_while_wiping_passphrase() {
    let mut fixture = Fixture::new();
    fixture.unlock().unwrap();
    fixture.broker.state().lock_fails = true;
    let mut daemon = desktop_daemon(&mut fixture);
    let err = daemon.lock().unwrap_err();
    assert_eq!(err.code, "agent_lease_lock_failed");
    assert!(daemon.unlocked_passphrase.is_none());
    assert!(daemon.agent_access.lease.is_some());
}

/// An assistant's price download runs beside the request loop: starting it
/// and asking for its answer both return at once, two chats each get their
/// own, and going offline reaches both.
#[test]
fn an_assistant_price_download_leaves_the_request_loop_free() {
    use kassiber_ai::executor::{JobReply, JobStep};
    use kassiber_envelope::{dict, AppError};
    use kassiber_pyjson::Value;
    use kassiber_runtime::store::{Book, BookContext, ConnectionReply, FinishRead, StatusFacts};
    #[derive(Default)]
    struct Prices {
        /// Every worker started, and how often its answer was asked for.
        asked: Vec<(std::thread::ThreadId, i64)>,
        interrupted: i64,
        /// Downloads ended with the book.
        ended: usize,
    }
    impl Book for Prices {
        fn connection_request(
            &mut self,
            kind: &str,
            _: &Value,
            _: Option<&BookContext>,
        ) -> Result<ConnectionReply, AppError> {
            assert_eq!(kind, "ui.rates.history.fetch");
            let id = std::thread::spawn(|| ()).thread().id();
            self.asked.push((id, 0));
            Ok(ConnectionReply::Reading(id, Default::default()))
        }
        fn interrupt_connection(&mut self, _: std::thread::ThreadId, _: AppError) {
            self.interrupted += 1;
        }
        fn finish_connection(
            &mut self,
            id: std::thread::ThreadId,
            mode: FinishRead,
        ) -> Option<Result<Value, AppError>> {
            if mode != FinishRead::Poll {
                self.ended += 1;
                return Some(Err(AppError::new("cancelled", "closed")));
            }
            let at = self.asked.iter().position(|(of, _)| *of == id).unwrap();
            self.asked[at].1 += 1;
            // The one started later is done first.
            let done = self.asked[at].1 > 2 || at == 1;
            done.then(|| {
                Ok(dict([
                    ("download", Value::from(at as i64)),
                    ("interrupted", Value::from(self.interrupted)),
                ]))
            })
        }
        fn resolve_scope(
            &self,
            _: Option<&Value>,
            _: Option<&Value>,
        ) -> Result<(String, String), AppError> {
            unreachable!()
        }
        fn is_initialized(&self) -> Result<bool, AppError> {
            unreachable!()
        }
        fn context(&self) -> Result<BookContext, AppError> {
            unreachable!()
        }
        fn status_facts(&self) -> Result<StatusFacts, AppError> {
            unreachable!()
        }
        fn rollback(&mut self) -> Result<(), AppError> {
            Ok(())
        }
        fn close(&mut self) -> Result<(), AppError> {
            Ok(())
        }
    }
    let mut fixture = Fixture::new();
    let mut daemon = desktop_daemon(&mut fixture);
    daemon.book = Some(Box::new(Prices::default()));
    let args = dict::<&str>([]);
    let mut step = |step| daemon.assistant_prices(step);
    let running = |reply| match reply {
        Ok(JobReply::Running(id)) => id,
        _ => panic!("the download still runs"),
    };
    let ready = |reply| match reply {
        Ok(JobReply::Ready(value)) => value,
        _ => panic!("the download is done"),
    };
    let answer = |at: i64, interrupted: i64| {
        dict([
            ("download", Value::from(at)),
            ("interrupted", Value::from(interrupted)),
        ])
    };
    let first = running(step(JobStep::Start(&args)));
    assert_eq!(running(step(JobStep::Ask(first))), first);
    let second = running(step(JobStep::Start(&args)));
    assert_ne!(first, second);
    assert_eq!(ready(step(JobStep::Ask(second))), answer(1, 0));
    assert_eq!(running(step(JobStep::Ask(first))), first);
    daemon.interrupt_offline_reads();
    let mut step = |step| daemon.assistant_prices(step);
    assert_eq!(ready(step(JobStep::Ask(first))), answer(0, 1));
    // An answer is given once.
    for id in [first, second] {
        assert!(step(JobStep::Ask(id)).is_err());
    }

    // Four calls that ended without asking again block nobody.
    for _ in 0..4 {
        running(daemon.assistant_prices(JobStep::Start(&args)));
    }
    let busy = daemon.assistant_prices(JobStep::Start(&args));
    assert_eq!(busy.err().unwrap().code, "project_operation_in_progress");
    let past = std::time::Instant::now() - std::time::Duration::from_secs(600);
    for read in &mut daemon.assistant_prices {
        read.asked = past;
    }
    running(daemon.assistant_prices(JobStep::Start(&args)));
    for _ in 0..3 {
        daemon.finish_connections(FinishRead::Poll).unwrap();
    }
    assert_eq!(daemon.assistant_prices.len(), 1);

    // Stopping the chat stops its download at once, and the slot is free when
    // the worker is done.
    let last = running(daemon.assistant_prices(JobStep::Start(&args)));
    let stopped = daemon.assistant_prices(JobStep::Stop(last));
    assert_eq!(stopped.err().unwrap().code, "cancelled");
    for _ in 0..3 {
        daemon.finish_connections(FinishRead::Poll).unwrap();
    }
    assert_eq!(daemon.assistant_prices.len(), 1);
    // Closing or changing the book ends the rest.
    daemon.finish_connections(FinishRead::Cancel).unwrap();
    assert!(daemon.assistant_prices.is_empty());
}

/// An assistant's export with a proof takes up to a minute. The request loop
/// stays free for it, one runs at a time, and a stopped chat, a lock and a
/// closed book each end it without a file.
#[test]
fn an_assistant_proof_leaves_the_request_loop_free_and_ends_with_the_book() {
    use crate::Daemon;
    use kassiber_ai::executor::{JobReply, JobStep};
    use kassiber_envelope::{dict, AppError};
    use kassiber_pyjson::Value;
    use kassiber_runtime::store::{Book, BookContext, ProofExportJob, StatusFacts};
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::sync::Arc;
    /// Runs until it is stopped or `finish` holds.
    struct Slow(Arc<AtomicUsize>, Arc<AtomicUsize>);
    impl ProofExportJob for Slow {
        fn run(self: Box<Self>, stop: &(dyn Fn() -> bool + Sync)) -> Result<Value, AppError> {
            loop {
                if stop() {
                    self.1.fetch_add(1, SeqCst);
                    return Err(AppError::new("proof_stopped", "stopped"));
                }
                if self.0.load(SeqCst) == 1 {
                    return Ok(dict([("proof", Value::Bool(true))]));
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
    }
    struct Proofs(Arc<AtomicUsize>, Arc<AtomicUsize>);
    impl Book for Proofs {
        fn proof_export_job(
            &mut self,
            kind: &str,
            _: &Value,
        ) -> Result<Option<Box<dyn ProofExportJob>>, AppError> {
            assert_eq!(kind, "ui.reports.export_pdf");
            Ok(Some(Box::new(Slow(self.0.clone(), self.1.clone()))))
        }
        fn resolve_scope(
            &self,
            _: Option<&Value>,
            _: Option<&Value>,
        ) -> Result<(String, String), AppError> {
            unreachable!()
        }
        fn is_initialized(&self) -> Result<bool, AppError> {
            unreachable!()
        }
        fn context(&self) -> Result<BookContext, AppError> {
            unreachable!()
        }
        fn status_facts(&self) -> Result<StatusFacts, AppError> {
            unreachable!()
        }
        fn rollback(&mut self) -> Result<(), AppError> {
            Ok(())
        }
        fn close(&mut self) -> Result<(), AppError> {
            Ok(())
        }
    }
    let (finish, stopped) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let mut fixture = Fixture::new();
    let mut daemon = desktop_daemon(&mut fixture);
    daemon.book = Some(Box::new(Proofs(finish.clone(), stopped.clone())));
    let args = dict::<&str>([]);
    let step = |daemon: &mut Daemon, step: JobStep<'_>| match daemon
        .assistant_proof("ui.reports.export_pdf", step)
    {
        Ok(JobReply::Running(id)) => Ok(Err(id)),
        Ok(JobReply::Ready(value)) => Ok(Ok(value)),
        Err(error) => Err(error.code),
    };
    let start = |daemon: &mut Daemon| match step(daemon, JobStep::Start(&args)) {
        Ok(Err(id)) => id,
        other => panic!("{other:?}"),
    };

    // Asking returns at once, and a second one has to wait its turn.
    let first = start(&mut daemon);
    assert_eq!(step(&mut daemon, JobStep::Ask(first)), Ok(Err(first)));
    let second = step(&mut daemon, JobStep::Start(&args));
    assert_eq!(second, Err("proof_busy".into()));
    finish.store(1, SeqCst);
    let answer = |daemon: &mut Daemon, id| loop {
        match step(daemon, JobStep::Ask(id)) {
            Ok(Err(_)) => std::thread::yield_now(),
            done => break done,
        }
    };
    let done = Ok(Ok(dict([("proof", Value::Bool(true))])));
    assert_eq!(answer(&mut daemon, first), done);
    // Whoever has the answer can start the next one at once.
    let mut last = first;
    for _ in 0..500 {
        last = start(&mut daemon);
        assert_eq!(answer(&mut daemon, last), done);
    }
    finish.store(0, SeqCst);
    // An answer is given once.
    let again = step(&mut daemon, JobStep::Ask(last));
    assert_eq!(again, Err("proof_stopped".into()));

    // The user stops the chat.
    let id = start(&mut daemon);
    let ended = step(&mut daemon, JobStep::Stop(id));
    assert_eq!(ended, Err("proof_stopped".into()));
    daemon.proofs.stop();
    assert_eq!(stopped.load(SeqCst), 1);

    // Locking and closing wait for it to end, and its call learns that.
    let id = start(&mut daemon);
    daemon.proofs.stop();
    assert_eq!(stopped.load(SeqCst), 2);
    let ended = step(&mut daemon, JobStep::Ask(id));
    assert_eq!(ended, Err("proof_stopped".into()));
}
