//! Optional historical transaction lookup for our own foreground archive.
//! The existing command line is the rollback plan. Try one fixed extra flag
//! under the same supervisor lock and commit it only after Core reports it.
use super::*;
use serde_json::{json, Value as Json};
use std::io::Write;

// Admission floor, not a prediction of the index's final size.
pub(super) const MIN_GB: u64 = 100;
const MARKER: &str = "txindex.json";

fn setting(location: &Location) -> Json {
    json!({"txindex":true,"location_id":location.id()})
}

pub(super) fn enabled(root: &Path, location: &Location) -> Result<bool> {
    match kassiber_paths::read_private_json(&root.join(MARKER)).map_err(|_| "storage")? {
        None => Ok(false),
        Some(fields) if Some(&fields) == setting(location).as_object() => Ok(true),
        _ => Err("storage"),
    }
}

fn save(root: &Path, location: &Location) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(root).map_err(|_| "storage")?;
    tmp.write_all(setting(location).to_string().as_bytes())
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|_| "storage")?;
    tmp.persist_noclobber(root.join(MARKER))
        .map_err(|_| "storage")?;
    Ok(())
}

#[derive(Default, Debug)]
pub(super) enum State {
    #[default]
    Inactive,
    Unknown,
    Absent,
    Offer(String, Instant),
    Requested,
    Busy,
    Building,
    Ready,
    Failed,
}

impl State {
    fn offer(&self) -> Option<&str> {
        match self {
            Self::Offer(token, at) if at.elapsed() < Duration::from_secs(15) => Some(token),
            _ => None,
        }
    }

    pub(super) fn status(&self) -> (Value, Value) {
        let state = match self {
            Self::Inactive | Self::Unknown => Value::Null,
            Self::Absent | Self::Offer(..) => s("absent"),
            Self::Requested => s("restarting"),
            Self::Busy => s("busy"),
            Self::Building => s("building"),
            Self::Ready => s("ready"),
            Self::Failed => s("failed"),
        };
        (state, self.offer().map_or(Value::Null, s))
    }

    pub(super) fn confirm(&mut self, args: Option<&Value>) -> bool {
        let (Some(args @ Value::Dict(fields)), Some(token)) = (args, self.offer()) else {
            return false;
        };
        if fields.len() != 2
            || get(args, "confirm") != Some(&Value::Bool(true))
            || get(args, "token") != Some(&s(token))
        {
            return false;
        }
        *self = Self::Requested;
        true
    }

    pub(super) fn unavailable(&mut self) {
        *self = match self {
            Self::Inactive => Self::Inactive,
            Self::Requested | Self::Failed => Self::Failed,
            _ => Self::Unknown,
        };
    }

    fn observe(&mut self, index: Self, eligible: bool) -> bool {
        if matches!(self, Self::Requested) {
            if eligible && matches!(index, Self::Absent) {
                return true;
            }
            *self = Self::Failed;
        } else if eligible && matches!(index, Self::Absent) {
            if self.offer().is_some() {
                return false;
            }
            let mut nonce = [0; 24];
            *self = match getrandom::fill(&mut nonce) {
                Ok(()) => Self::Offer(STANDARD.encode(nonce), Instant::now()),
                Err(_) => Self::Absent,
            };
        } else {
            *self = index;
        }
        false
    }

    fn parse(indexes: &Json) -> Self {
        match indexes.get("txindex") {
            Some(info) => match info["synced"].as_bool() {
                Some(true) => Self::Ready,
                Some(false) => Self::Building,
                None => Self::Unknown,
            },
            // This child always has the filter index. Require a recognizable
            // full response before inferring the absence of another index.
            None if indexes["basic block filter index"]["synced"] == true => Self::Absent,
            None => Self::Unknown,
        }
    }
}

pub(super) fn space_available(value: &Value) -> bool {
    matches!(value, Value::Int(free) if free >= &MIN_GB.into())
}

fn check_archive(root: &Path, location: &Location) -> Result<()> {
    check_private(root)?;
    let saved = storage(root)?.ok_or("storage")?;
    if saved.pruned
        || saved.existing
        || Location::from(saved) != *location
        || !location.connected(root)
    {
        return Err("drive");
    }
    let data = location.data(root);
    check_private(&data)?;
    check_settings(&data)
}

fn idle(info: &Json) -> bool {
    info["active_commands"].as_array().is_some_and(
        |commands| matches!(commands.as_slice(), [cmd] if cmd["method"] == "getrpcinfo"),
    )
}

impl Job {
    fn index_info(&self, local: &Path) -> State {
        rpc(&self.gate, local, "getindexinfo", &self.cancel)
            .as_ref()
            .map_or(State::Unknown, State::parse)
    }

    pub(super) fn observe_index(
        &self,
        root: &Path,
        location: &Location,
        local: &Path,
        info: &Json,
    ) -> bool {
        if matches!(
            *self.txindex.lock().unwrap(),
            State::Inactive | State::Failed
        ) {
            return false;
        }
        let ready =
            kassiber_setup::core_credentials::managed_tip_ready(info) && info["pruned"] == false;
        let index = if ready {
            self.index_info(local)
        } else {
            State::Unknown
        };
        let eligible = matches!(index, State::Absent)
            && enabled(root, location) == Ok(false)
            && check_archive(root, location).is_ok()
            && space_available(&location.free_space(root));
        // A busy child keeps running. A fresh offer still needs a new confirmation.
        if eligible
            && matches!(*self.txindex.lock().unwrap(), State::Busy)
            && !rpc(&self.gate, local, "getrpcinfo", &self.cancel)
                .as_ref()
                .is_some_and(idle)
        {
            return false;
        }
        self.txindex.lock().unwrap().observe(index, eligible)
    }

    // Only the owning worker uses this. No stop-by-URL, process lookup or
    // service-manager command is accepted from a client.
    pub(super) fn restart_index(
        &self,
        root: &Path,
        location: &Location,
        local: &Path,
        core: &mut Core,
        extra: &[String],
        tor: &mut Option<tor::Tor>,
    ) -> Result<()> {
        let data = location.data(root);
        let preflight = || {
            self.check()?;
            check_archive(root, location)?;
            install::prepare(root, self, false)
        };
        if let Some(info) = rpc(&self.gate, local, "getrpcinfo", &self.cancel) {
            if !idle(&info) {
                *self.txindex.lock().unwrap() = State::Busy;
                return Ok(());
            }
        } else {
            *self.txindex.lock().unwrap() = State::Failed;
            return Ok(());
        }
        if preflight().is_err() || !matches!(core.0.try_wait(), Ok(None)) {
            *self.txindex.lock().unwrap() = State::Failed;
            return Ok(());
        }
        self.trial(root, location, local, core, tor, |indexed| {
            let binary = preflight()?;
            self.set("starting", 0);
            let mut args = extra.to_vec();
            if indexed {
                args.push("-txindex=1".into());
            }
            spawn(self, &binary, &data, local, 0, &args)
        })
    }

    fn trial(
        &self,
        root: &Path,
        location: &Location,
        local: &Path,
        core: &mut Core,
        tor: &mut Option<tor::Tor>,
        launch: impl Fn(bool) -> Result<Core>,
    ) -> Result<()> {
        self.set("starting", 0);
        let stop = |core: &mut Core| -> Result<()> {
            core.request_stop()?;
            while core.0.try_wait().map_err(|_| "exited")?.is_none() {
                self.check()?;
                thread::sleep(Duration::from_millis(150));
            }
            Ok(())
        };
        stop(core)?;
        let mut trial = || {
            if !space_available(&location.free_space(root)) || enabled(root, location)? {
                return Err("storage");
            }
            *core = launch(true)?;
            let index = self.verify_index(core, local, tor, root, location)?;
            check_archive(root, location)?;
            self.check()?;
            save(root, location)?;
            Ok(index)
        };
        match trial() {
            Ok(index) => *self.txindex.lock().unwrap() = index,
            Err(_) => {
                *self.txindex.lock().unwrap() = State::Failed;
                self.check()?;
                stop(core)?;
                *core = launch(false)?;
            }
        }
        Ok(())
    }

    fn verify_index(
        &self,
        core: &mut Core,
        local: &Path,
        tor: &mut Option<tor::Tor>,
        root: &Path,
        location: &Location,
    ) -> Result<State> {
        let deadline = Instant::now() + Duration::from_secs(90);
        while Instant::now() < deadline {
            self.check()?;
            if !location.connected(root) {
                return Err("drive");
            }
            if let Some(tor) = tor.as_mut() {
                tor.check()?;
            }
            if !matches!(core.0.try_wait(), Ok(None)) {
                break;
            }
            match self.index_info(local) {
                index @ (State::Building | State::Ready) => return Ok(index),
                State::Absent => break,
                _ => thread::sleep(Duration::from_millis(500)),
            }
        }
        Err("verification")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_known_absence_with_enough_space_can_be_offered() {
        for indexes in [
            Json::Null,
            json!({}),
            json!({"txindex":null}),
            json!({"basic block filter index":{"synced":false}}),
            json!({"basic block filter index":{"synced":true},"txindex":{"synced":1}}),
        ] {
            assert!(matches!(State::parse(&indexes), State::Unknown));
        }
        let filter = json!({"basic block filter index":{"synced":true}});
        assert!(matches!(State::parse(&filter), State::Absent));
        assert!(matches!(
            State::parse(&json!({"txindex":{"synced":true}})),
            State::Ready
        ));
        assert!(matches!(
            State::parse(&json!({"txindex":{"synced":false}})),
            State::Building
        ));
        for free in [Value::Null, Value::Int((MIN_GB - 1).into())] {
            assert!(!space_available(&free));
        }
        assert!(space_available(&Value::Int(MIN_GB.into())));
        assert!(idle(&json!({"active_commands":[{"method":"getrpcinfo"}]})));
        for info in [
            json!({}),
            json!({"active_commands":[]}),
            json!({"active_commands":[{"method":"getrpcinfo"},{"method":"importdescriptors"}]}),
        ] {
            assert!(!idle(&info));
        }
    }

    #[test]
    fn polling_does_not_extend_a_restart_offer() {
        let issued = Instant::now() - Duration::from_secs(5);
        let mut state = State::Offer("initial".into(), issued);
        let confirm = |token| dict([("token", token), ("confirm", Value::Bool(true))]);
        let old = confirm(state.status().1);
        assert!(!state.observe(State::Absent, true));
        assert!(matches!(&state, State::Offer(token, at) if token == "initial" && *at == issued));

        state = State::Offer("initial".into(), issued - Duration::from_secs(10));
        assert_eq!(state.status().1, Value::Null);
        assert!(!state.confirm(Some(&old)));
        assert!(!state.observe(State::Absent, true));
        assert!(!state.confirm(Some(&old)));
        let fresh = confirm(state.status().1);
        assert!(state.confirm(Some(&fresh)));
        assert!(!state.confirm(Some(&fresh)));
    }

    #[test]
    fn consent_is_typed_fresh_single_use_and_rechecked() {
        let mut state = State::Unknown;
        assert!(!state.observe(State::Absent, false));
        assert_eq!(state.status(), (s("absent"), Value::Null));
        assert!(!state.observe(State::Absent, true));
        let token = state.status().1;
        assert!(!matches!(token, Value::Null));
        let confirmed = dict([("token", token.clone()), ("confirm", Value::Bool(true))]);
        for invalid in [
            dict([("token", token.clone())]),
            dict([("token", s("stale")), ("confirm", Value::Bool(true))]),
            dict([("token", token.clone()), ("confirm", s("true"))]),
            dict([
                ("token", token.clone()),
                ("confirm", Value::Bool(true)),
                ("args", s("-anything")),
            ]),
        ] {
            assert!(!state.confirm(Some(&invalid)));
        }
        assert!(!State::Unknown.confirm(Some(&confirmed)));
        let mut expired = State::Offer(
            state.offer().unwrap().into(),
            Instant::now() - Duration::from_secs(30),
        );
        assert!(!expired.confirm(Some(&confirmed)));
        assert!(!state.observe(State::Absent, true));
        assert!(state.confirm(Some(&confirmed)));
        assert_eq!(state.status(), (s("restarting"), Value::Null));
        assert!(!state.confirm(Some(&confirmed)));
        assert!(state.observe(State::Absent, true));
        assert!(!state.observe(State::Absent, false));
        assert_eq!(state.status(), (s("failed"), Value::Null));
        assert!(!state.confirm(Some(&confirmed)));
    }

    #[test]
    fn no_rebinding_or_overwriting_a_previous_setting() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().canonicalize().unwrap();
        let root = parent.join("node");
        let archive = Location::Local;
        private_dir(&root).unwrap();
        private_dir(&archive.data(&root)).unwrap();
        assert!(check_archive(&root, &archive).is_err());
        assert!(!root.join("storage").exists());
        archive.bind(&root, false).unwrap();
        check_archive(&root, &archive).unwrap();
        assert_eq!(enabled(&root, &archive), Ok(false));
        save(&root, &archive).unwrap();
        assert_eq!(enabled(&root, &archive), Ok(true));
        let drive = parent.join("drive");
        fs::create_dir(&drive).unwrap();
        let other = Location::pick(&root, &drive).unwrap();
        assert!(enabled(&root, &other).is_err());
        assert!(save(&root, &other).is_err());
        assert_eq!(enabled(&root, &archive), Ok(true));
        fs::write(
            root.join(MARKER),
            br#"{"txindex":true,"location_id":null,"cmd":"unexpected"}"#,
        )
        .unwrap();
        assert!(enabled(&root, &archive).is_err());
        fs::write(root.join("storage"), "pruned").unwrap();
        assert!(check_archive(&root, &archive).is_err());
    }

    #[test]
    fn inactive_and_incomplete_chains_do_not_probe_for_a_fix() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("node");
        let job = Job::new(
            Gate::new(|| Offline::Online, Ledger::default()),
            Network::Direct,
        );
        let mut info = json!({"blocks":10,"headers":10,"initialblockdownload":false,"chain":"main","pruned":false});
        assert!(!job.observe_index(&root, &Location::Local, &root, &info));
        *job.txindex.lock().unwrap() = State::Unknown;
        info["pruned"] = json!(true);
        assert!(!job.observe_index(&root, &Location::Local, &root, &info));
        info["pruned"] = json!(false);
        info["headers"] = json!(11);
        assert!(!job.observe_index(&root, &Location::Local, &root, &info));
        assert_eq!(
            job.txindex.lock().unwrap().status(),
            (Value::Null, Value::Null)
        );
        assert!(job.gate.ledger().retained().records.is_empty());
        assert!(!root.exists());
    }

    #[test]
    #[ignore = "requires KASSIBER_TEST_CORE and 100 GB free; loopback regtest, P2P disabled"]
    fn real_core_rolls_back_an_unverified_flag_then_enables_the_index() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap().join("core");
        let location = Location::Local;
        let local = location.data(&root);
        let _lock = lock_session(&root).unwrap();
        private_dir(&local).unwrap();
        location.bind(&root, false).unwrap();
        assert!(space_available(&location.free_space(&root)));
        let binary = PathBuf::from(std::env::var_os("KASSIBER_TEST_CORE").unwrap());
        let job = Job::new(
            Gate::new(|| Offline::Online, Ledger::default()),
            Network::Direct,
        );
        let launch = |indexed: bool| {
            let args = [
                "-blockfilterindex=1".to_owned(),
                format!("-txindex={}", u8::from(indexed)),
            ];
            spawn(&job, &binary, &local, &local, 0, &args)
        };
        let mut core = launch(false).unwrap();
        let await_original = |child: &mut Core| {
            let until = Instant::now() + Duration::from_secs(20);
            while Instant::now() < until {
                assert!(matches!(child.0.try_wait(), Ok(None)));
                if matches!(job.index_info(&local), State::Absent) {
                    assert!(rpc(&job.gate, &local, "getrpcinfo", &job.cancel)
                        .as_ref()
                        .is_some_and(idle));
                    return;
                }
                thread::sleep(Duration::from_millis(150));
            }
            panic!("Core did not report the expected original index state");
        };
        await_original(&mut core);
        let original = core.0.id();
        // Simulate Core silently ignoring the requested flag.
        job.trial(&root, &location, &local, &mut core, &mut None, |_| {
            launch(false)
        })
        .unwrap();
        assert_ne!(original, core.0.id());
        assert!(!root.join(MARKER).exists());
        assert_eq!(job.txindex.lock().unwrap().status().0, s("failed"));
        await_original(&mut core);
        job.trial(&root, &location, &local, &mut core, &mut None, launch)
            .unwrap();
        assert_eq!(enabled(&root, &location), Ok(true));
        assert!(matches!(
            job.index_info(&local),
            State::Building | State::Ready
        ));
        assert!(!local.join("bitcoin.conf").exists());
    }
}
