//! Local USB access for one public account key at a time. Nothing runs without
//! a user action: no polling, no simulator, no host PIN or passphrase entry,
//! no signing. The library's discovery service stays unused.
use super::{Problem, hid, serial, trezor};
use async_hwi::{HWI, bitbox, coldcard, ledger};
use bitcoin::{
    Network, NetworkKind,
    bip32::{ChildNumber, DerivationPath, Fingerprint, Xpub},
};
use rune::Tx;
use std::{
    sync::{
        Arc, Condvar, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    BitBox,
    Coldcard,
    Jade,
    Ledger,
    Specter,
    Trezor,
}

pub const DEVICES: &[Device] = &[
    Device::BitBox,
    Device::Coldcard,
    Device::Jade,
    Device::Ledger,
    Device::Specter,
    Device::Trezor,
];

impl Device {
    /// Its id in the source catalog.
    pub fn source(self) -> &'static str {
        match self {
            Self::BitBox => "bitbox",
            Self::Coldcard => "coldcard",
            Self::Jade => "jade",
            Self::Ledger => "ledger",
            Self::Specter => "specter-diy",
            Self::Trezor => "trezor",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::BitBox => "BitBox02",
            Self::Coldcard => "COLDCARD",
            Self::Jade => "Jade",
            Self::Ledger => "Ledger",
            Self::Specter => "Specter DIY",
            Self::Trezor => "Trezor",
        }
    }
    pub fn of(source: &str) -> Option<Self> {
        DEVICES.iter().copied().find(|d| d.source() == source)
    }
}

/// The single-key script types a bare account key can be read for.
fn purpose(script: &str) -> Option<u32> {
    Some(match script {
        "p2wpkh" => 84,
        "p2sh-p2wpkh" => 49,
        "p2pkh" => 44,
        "p2tr" => 86,
        _ => return None,
    })
}

/// One standard account. A device's custom paths stay with its own export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    script: String,
    network: Network,
    index: u32,
    purpose: u32,
}

impl Account {
    pub fn new(script: &str, environment: &str, index: &str) -> Option<Self> {
        let network = match environment {
            "main" => Network::Bitcoin,
            "test" => Network::Testnet,
            "testnet4" => Network::Testnet4,
            "signet" => Network::Signet,
            "regtest" => Network::Regtest,
            _ => return None,
        };
        let index = index.trim();
        if index.is_empty() || !index.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(Self {
            script: script.into(),
            network,
            index: index.parse().ok().filter(|n| *n < 1 << 31)?,
            purpose: purpose(script)?,
        })
    }

    pub fn path(&self) -> String {
        let coin = u32::from(self.network != Network::Bitcoin);
        format!("{}'/{coin}'/{}'", self.purpose, self.index)
    }

    pub(super) fn mainnet(&self) -> bool {
        self.network == Network::Bitcoin
    }

    /// The path as the numbers devices take.
    pub(super) fn steps(&self) -> [u32; 3] {
        let hardened = 1 << 31;
        [
            self.purpose + hardened,
            u32::from(!self.mainnet()) + hardened,
            self.index + hardened,
        ]
    }

    /// The key as the descriptor the import review checks. A key of another
    /// account is refused, whatever the device called it.
    pub(super) fn descriptor(
        &self,
        fingerprint: Fingerprint,
        mut key: Xpub,
    ) -> Result<String, Problem> {
        if key.depth != 3 || key.child_number != (ChildNumber::Hardened { index: self.index }) {
            return Err(Problem::Other);
        }
        // Some devices encode a test account as an xpub instead of a tpub.
        key.network = NetworkKind::from(self.network);
        let key = format!("[{fingerprint}/{}]{key}/<0;1>/*", self.path());
        Ok(match self.script.as_str() {
            "p2wpkh" => format!("wpkh({key})"),
            "p2sh-p2wpkh" => format!("sh(wpkh({key}))"),
            "p2pkh" => format!("pkh({key})"),
            "p2tr" => format!("tr({key})"),
            _ => return Err(Problem::Other),
        })
    }
}

/// How long a blocking read may go on: until its deadline, or until its job is
/// dropped.
pub(super) struct Wait<'a> {
    live: &'a AtomicBool,
    end: Instant,
}

impl<'a> Wait<'a> {
    pub fn new(live: &'a AtomicBool, limit: Duration) -> Self {
        let end = Instant::now() + limit;
        Self { live, end }
    }

    /// The same job with less time, for an answer that needs no confirmation.
    pub fn shorter(&self, limit: Duration) -> Self {
        Self {
            live: self.live,
            end: self.end.min(Instant::now() + limit),
        }
    }

    pub fn check(&self) -> Result<(), Problem> {
        if !self.live.load(Ordering::Acquire) {
            Err(Problem::Other)
        } else if Instant::now() >= self.end {
            Err(Problem::Timeout)
        } else {
            Ok(())
        }
    }
}

pub enum Event {
    /// Not there, not open or held by another app: the read tries again.
    Look(Problem),
    /// Compare this code with the device's screen.
    Pair(String),
    Done(Result<String, Problem>),
}

/// One running read. Dropping it discards a late answer; the device itself may
/// still show its request.
pub struct Job {
    pub model: Device,
    pub code: Option<String>,
    look: Option<Problem>,
    rx: mpsc::Receiver<Event>,
    live: Arc<AtomicBool>,
    start: Instant,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
    }
}

const LIMIT: Duration = Duration::from_secs(120);

/// The pause before a read looks for its device again.
const LOOK: Duration = Duration::from_secs(1);

/// How long a new read waits for an earlier session of the same model.
const HANDOVER: Duration = Duration::from_secs(5);

static OPEN: Mutex<Vec<Device>> = Mutex::new(Vec::new());
static CLOSED: Condvar = Condvar::new();

/// Kassiber's one open session with a model. The HID drivers block their thread
/// until the device answers or is unplugged, and no time limit or **Stop
/// reading** can interrupt that. A second session would fail as if another app
/// held the device, so the next one waits here or names the open request.
pub(super) struct Session(Device);

impl Session {
    pub(super) fn begin(model: Device, wait: Duration) -> Option<Self> {
        let open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut open, _) = CLOSED
            .wait_timeout_while(open, wait, |open| open.contains(&model))
            .unwrap_or_else(PoisonError::into_inner);
        if open.contains(&model) {
            return None;
        }
        open.push(model);
        Some(Self(model))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        OPEN.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|m| *m != self.0);
        CLOSED.notify_all();
    }
}

impl Job {
    pub fn read(model: Device, account: Account) -> Self {
        let (send, rx) = mpsc::channel();
        let live = Arc::new(AtomicBool::new(true));
        let active = live.clone();
        std::thread::spawn(move || {
            let result = session(model, &account, &send, &active);
            let _ = send.send(Event::Done(result));
        });
        Self {
            model,
            code: None,
            look: None,
            rx,
            live,
            start: Instant::now(),
        }
    }

    /// A read whose device never answers, for previews and tests.
    #[cfg(feature = "tooling")]
    pub fn waiting(model: Device, code: Option<String>) -> (Self, mpsc::Sender<Event>) {
        let (send, rx) = mpsc::channel();
        let job = Self {
            model,
            code,
            look: None,
            rx,
            live: Arc::new(AtomicBool::new(true)),
            start: Instant::now(),
        };
        (job, send)
    }

    /// Whether something changed, and the result once there is one.
    pub fn poll(&mut self, tx: &mut Tx) -> (bool, Option<Result<String, Problem>>) {
        if self.start.elapsed() > LIMIT {
            return (true, Some(Err(Problem::Timeout)));
        }
        match self.rx.try_recv() {
            Ok(Event::Done(result)) => (true, Some(result)),
            Ok(Event::Look(problem)) => {
                // The device gets its full time from the attempt that reaches it.
                self.start = Instant::now();
                tx.wake_after(Duration::from_millis(100));
                (self.look.replace(problem) != Some(problem), None)
            }
            Ok(Event::Pair(code)) => {
                self.code = Some(code);
                tx.wake_after(Duration::from_millis(100));
                (true, None)
            }
            Err(mpsc::TryRecvError::Disconnected) => (true, Some(Err(Problem::Other))),
            Err(mpsc::TryRecvError::Empty) => {
                tx.wake_after(Duration::from_millis(100));
                // An attempt this long has reached the device, which asks its user now.
                let reached = self.look.is_some() && self.start.elapsed() > LOOK * 3;
                if reached {
                    self.look = None;
                }
                (reached, None)
            }
        }
    }

    /// What keeps the read from starting, while it looks again by itself.
    pub fn looking(&self) -> Option<String> {
        self.look.map(|problem| problem.waiting(self.model))
    }
}

fn session(
    model: Device,
    account: &Account,
    send: &mpsc::Sender<Event>,
    live: &AtomicBool,
) -> Result<String, Problem> {
    let _open = Session::begin(model, HANDOVER).ok_or(Problem::Pending)?;
    look(
        &Wait::new(live, LIMIT),
        LOOK,
        || attempt(model, account, send, live),
        |problem| passes(model, problem) && send.send(Event::Look(problem)).is_ok(),
    )
}

/// Repeats `attempt` while what stopped it can pass, until the time is over.
fn look<T>(
    wait: &Wait,
    pause: Duration,
    mut attempt: impl FnMut() -> Result<T, Problem>,
    mut passes: impl FnMut(Problem) -> bool,
) -> Result<T, Problem> {
    loop {
        // Stopped while waiting: leave the device alone.
        wait.check()?;
        let problem = match attempt() {
            Err(problem) if passes(problem) => problem,
            result => return result,
        };
        let next = Instant::now() + pause;
        while Instant::now() < next {
            if wait.check().is_err() {
                return Err(problem);
            }
            std::thread::sleep(pause.min(Duration::from_millis(50)));
        }
    }
}

/// Whether the user can end this problem at the device, so that asking again is harmless. A
/// serial port that is there belongs to another device: opening it again could disturb that.
fn passes(model: Device, problem: Problem) -> bool {
    match problem {
        Problem::NotFound => {
            !matches!(model, Device::Jade | Device::Specter) || serial::ports(model).is_empty()
        }
        Problem::Busy => true,
        Problem::App => model == Device::Ledger,
        _ => false,
    }
}

fn attempt(
    model: Device,
    account: &Account,
    send: &mpsc::Sender<Event>,
    live: &AtomicBool,
) -> Result<String, Problem> {
    let limit = LIMIT - Duration::from_secs(1);
    let wait = Wait::new(live, limit);
    match model {
        Device::Jade | Device::Specter => serial::read(model, account, &wait),
        Device::Trezor => trezor::read(account, &wait),
        Device::BitBox | Device::Coldcard | Device::Ledger => runtime()?.block_on(async {
            // Ends a read between two answers. A blocked driver ends only with
            // its device; `Job::poll` tells the user in time.
            tokio::time::timeout(limit, read(model, account, send, live))
                .await
                .unwrap_or(Err(Problem::Timeout))
        }),
    }
}

pub(super) fn runtime() -> Result<tokio::runtime::Runtime, Problem> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Problem::Other)
}

pub(super) fn single<T>(mut values: impl Iterator<Item = T>) -> Result<T, Problem> {
    let value = values.next().ok_or(Problem::NotFound)?;
    match values.next() {
        None => Ok(value),
        Some(_) => Err(Problem::Multiple),
    }
}

pub(super) fn open_ledger() -> Result<ledger::Ledger<ledger::TransportHID>, Problem> {
    let api = hid::devices().ok_or(Problem::Other)?;
    let info = single(ledger::Ledger::enumerate(&api))?;
    ledger::Ledger::connect(&api, info).map_err(|_| Problem::Busy)
}

/// The devices `async-hwi` speaks to over HID.
async fn read(
    model: Device,
    account: &Account,
    send: &mpsc::Sender<Event>,
    live: &AtomicBool,
) -> Result<String, Problem> {
    let device: Box<dyn HWI> = match model {
        Device::Ledger => Box::new(open_ledger()?),
        Device::Coldcard => {
            let (api, serials) = hid::coldcards().ok_or(Problem::Other)?;
            let serial = single(serials.into_iter())?;
            let (device, _) = api.open(serial, None).map_err(|_| Problem::Busy)?;
            Box::new(coldcard::Coldcard::from(device))
        }
        Device::BitBox => {
            let api = hid::devices().ok_or(Problem::Other)?;
            let info = single(api.device_list().filter(|d| bitbox::is_bitbox02(d)))?;
            let device = info.open_device(&api).map_err(|_| Problem::Busy)?;
            let pairing = bitbox::PairingBitbox02::<bitbox::api::runtime::TokioRuntime>::connect(
                device, None,
            )
            .await?;
            if let Some(code) = pairing.pairing_code() {
                send.send(Event::Pair(code)).map_err(|_| Problem::Other)?;
            }
            Box::new(
                bitbox::BitBox02::from(pairing.wait_confirm().await?).with_network(account.network),
            )
        }
        Device::Jade | Device::Specter | Device::Trezor => return Err(Problem::Other),
    };
    let fingerprint = device.get_master_fingerprint().await?;
    if !live.load(Ordering::Acquire) {
        return Err(Problem::Other);
    }
    device.display(true);
    let path: DerivationPath = account.path().parse().map_err(|_| Problem::Other)?;
    let key = device.get_extended_pubkey(&path).await?;
    account.descriptor(fingerprint, key)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "tpubDCdXCCt6F9BvmsPk8R6rmZLiFz6jYKcgSNEGvmV7U44XTBe46A6kHMCrRg45ZoiQ3aPCFWczELYvhq66vp2GXRLZEXaTTJ4XcZiT21Uvy92";

    #[test]
    fn a_standard_account_becomes_a_descriptor_with_its_origin() {
        let fp: Fingerprint = "12345678".parse().unwrap();
        let mut key: Xpub = KEY.parse().unwrap();
        key.depth = 3;
        key.child_number = ChildNumber::Hardened { index: 2 };
        for (script, environment, path, start) in [
            (
                "p2wpkh",
                "main",
                "84'/0'/2'",
                "wpkh([12345678/84'/0'/2']xpub",
            ),
            (
                "p2wpkh",
                "signet",
                "84'/1'/2'",
                "wpkh([12345678/84'/1'/2']tpub",
            ),
            (
                "p2sh-p2wpkh",
                "main",
                "49'/0'/2'",
                "sh(wpkh([12345678/49'/0'/2']xpub",
            ),
            ("p2pkh", "main", "44'/0'/2'", "pkh([12345678/44'/0'/2']xpub"),
            ("p2tr", "main", "86'/0'/2'", "tr([12345678/86'/0'/2']xpub"),
        ] {
            let account = Account::new(script, environment, " 2 ").unwrap();
            assert_eq!(account.path(), path);
            let steps: DerivationPath = account.path().parse().unwrap();
            assert_eq!(account.steps().to_vec(), steps.to_u32_vec());
            let text = account.descriptor(fp, key).unwrap();
            assert!(text.starts_with(start), "{text}");
            assert!(text.contains("/<0;1>/*)"));
        }
        // A key of another account or depth never reaches the review.
        let account = Account::new("p2wpkh", "main", "1").unwrap();
        assert_eq!(account.descriptor(fp, key), Err(Problem::Other));
        key.child_number = ChildNumber::Hardened { index: 1 };
        key.depth = 4;
        assert_eq!(account.descriptor(fp, key), Err(Problem::Other));
    }

    #[test]
    fn only_a_plain_account_number_on_a_known_network_is_read() {
        for index in ["", "-1", "1/2", "0x1", "2147483648"] {
            assert!(Account::new("p2wpkh", "main", index).is_none(), "{index}");
        }
        assert!(Account::new("p2wpkh", "liquidv1", "0").is_none());
        assert!(Account::new("p2wsh", "main", "0").is_none());
    }

    #[test]
    fn a_read_looks_again_only_while_the_problem_can_pass() {
        let tick = Duration::from_millis(1);
        let live = AtomicBool::new(true);
        let run = |answers: &[Result<u8, Problem>]| {
            let mut answers = answers.iter();
            look(
                &Wait::new(&live, Duration::from_secs(60)),
                tick,
                || *answers.next().expect("no further attempt"),
                |problem| passes(Device::Ledger, problem),
            )
        };
        // Connected, then unlocked, then answered.
        assert_eq!(
            run(&[Err(Problem::NotFound), Err(Problem::App), Ok(1)]),
            Ok(1)
        );
        // The user's no is an answer.
        assert_eq!(
            run(&[Err(Problem::Busy), Err(Problem::Refused)]),
            Err(Problem::Refused)
        );
        for problem in [Problem::Locked, Problem::Multiple, Problem::Other] {
            assert!(!passes(Device::Trezor, problem), "{problem:?}");
        }
        // At the end it names what is wrong, and a stopped read asks nothing more.
        let wait = Wait::new(&live, Duration::from_millis(30));
        let end = look(&wait, tick, || Err::<u8, _>(Problem::NotFound), |_| true);
        assert!(matches!(end, Err(Problem::NotFound | Problem::Timeout)));
        live.store(false, Ordering::Release);
        assert_eq!(run(&[]), Err(Problem::Other));
    }

    #[test]
    fn a_model_has_one_session_and_the_next_waits_for_its_end() {
        let first = Session::begin(Device::Ledger, Duration::ZERO).unwrap();
        // A read still waiting for its device answers with the open request.
        assert!(Session::begin(Device::Ledger, Duration::ZERO).is_none());
        assert!(Session::begin(Device::Coldcard, Duration::ZERO).is_some());
        let next = std::thread::spawn(|| {
            Session::begin(Device::Ledger, Duration::from_secs(60)).is_some()
        });
        drop(first);
        assert!(next.join().unwrap());
        // A driver that panics gives the device back too.
        let failed = std::thread::spawn(|| {
            let _open = Session::begin(Device::Ledger, Duration::ZERO).unwrap();
            panic!("a failed driver");
        });
        assert!(failed.join().is_err());
        assert!(Session::begin(Device::Ledger, Duration::ZERO).is_some());
    }

    #[test]
    fn one_device_of_a_type_has_to_be_connected() {
        assert_eq!(single([1].into_iter()), Ok(1));
        assert_eq!(single([0u8; 0].into_iter()), Err(Problem::NotFound));
        assert_eq!(single([1, 2].into_iter()), Err(Problem::Multiple));
    }
}
