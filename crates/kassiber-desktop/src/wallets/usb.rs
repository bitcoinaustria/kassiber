//! The one USB implementation, for the import form, the wallet setup and
//! payments. One explicit action at a time: never use service discovery,
//! polling, simulator fallbacks, host PIN/passphrase collection, or a Jade
//! network unlock.
mod hid;
mod problem;
pub(super) mod search;
#[cfg(feature = "pro")]
mod trezor_witness;
use super::detail::ui;
use crate::i18n::t;
use crate::{app::App, icons as I, theme::Tk, ui::ic};
use async_hwi::{HWI, bitbox, coldcard, jade, ledger, specter};
#[cfg(feature = "pro")]
use bitcoin::Psbt;
use bitcoin::{
    Network,
    bip32::{DerivationPath, Fingerprint, Xpub},
};
pub use problem::{Problem, prepare};
use rune::{El, Tx, col, row, text};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Device {
    Ledger,
    Trezor,
    Coldcard,
    BitBox,
    Jade,
    Specter,
}
impl Device {
    #[cfg(feature = "pro")]
    pub fn can_display(self) -> bool {
        matches!(self, Self::Ledger | Self::BitBox | Self::Trezor)
    }

    /// Its id in the source catalog.
    pub fn source(self) -> &'static str {
        match self {
            Self::Ledger => "ledger",
            Self::Trezor => "trezor",
            Self::Coldcard => "coldcard",
            Self::BitBox => "bitbox",
            Self::Jade => "jade",
            Self::Specter => "specter-diy",
        }
    }
    pub fn of(source: &str) -> Option<Self> {
        DEVICES.iter().copied().find(|d| d.source() == source)
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Ledger => "Ledger",
            Self::Trezor => "Trezor",
            Self::Coldcard => "COLDCARD",
            Self::BitBox => "BitBox02",
            Self::Jade => "Jade",
            Self::Specter => "Specter DIY",
        }
    }
}
pub fn logo(a: &App, tk: &Tk, id: &str) -> El {
    mark(a, tk, id, 1.25)
}
fn mark(a: &App, tk: &Tk, id: &str, size: f32) -> El {
    crate::overview::catalog::SOURCES
        .iter()
        .chain(crate::overview::catalog::DEVICES)
        .find(|src| src.id == id)
        .and_then(|src| super::add::picker::logo_file(tk, src))
        .map(|art| crate::logos::fitted_at(a, 2.0, art, tk.r(size), tk.r(size * 1.14)))
        .unwrap_or_else(|| ic(&I::HARD_DRIVE, tk.r(1.25), tk.muted_fg))
}
pub const DEVICES: &[Device] = &[
    Device::Ledger,
    Device::Trezor,
    Device::Coldcard,
    Device::BitBox,
    Device::Jade,
    Device::Specter,
];

pub fn choices<const COLUMNS: usize>(a: &App, tk: &Tk, select: fn(&mut App, Device)) -> El {
    grid(a, tk, DEVICES, COLUMNS, select)
}

pub(super) fn grid(
    a: &App,
    tk: &Tk,
    models: &[Device],
    columns: usize,
    select: fn(&mut App, Device),
) -> El {
    let grid = col().w_full().gap(tk.r(0.5));
    if models.len() <= 24 {
        return grid.children(
            models
                .chunks(columns)
                .map(|devices| grid_row(a, tk, devices, columns, select)),
        );
    }
    let version = (columns, models.to_vec());
    let models = models.to_vec();
    let theme = tk.clone();
    grid.key("usb-device-grid")
        .growth(rune::GrowthSpec::default())
        .virtual_rows(
            models.len().div_ceil(columns),
            tk.r(6.),
            move |_: &App, i| format!("usb-row-{i}").into(),
            move |a: &App, i| {
                let start = i * columns;
                grid_row(
                    a,
                    &theme,
                    &models[start..(start + columns).min(models.len())],
                    columns,
                    select,
                )
            },
        )
        .virtual_rows_version(version)
        .virtual_overscan(0.5, 0.25)
}

fn grid_row(
    a: &App,
    tk: &Tk,
    devices: &[Device],
    columns: usize,
    select: fn(&mut App, Device),
) -> El {
    let mut line = row().w_full().gap(tk.r(0.5));
    for &d in devices {
        let id = d.source();
        let item = col()
            .key(format!("usb-{d:?}"))
            .grow(1.0)
            .w(0.)
            .min_w(0.0)
            .center()
            .gap(tk.r(0.6))
            .py(tk.r(0.95))
            .radius(tk.r(0.5))
            .border(1.0, tk.border)
            .fill(tk.background)
            .hover(tk.accent)
            .role("button")
            .label(d.label())
            .focusable(true)
            .child(mark(a, tk, id, 1.9))
            .child(text(d.label()).font(tk.tsm(500.0)).color(tk.fg))
            .on_press(move |a: &mut App| select(a, d));
        line = line.child(item);
    }
    for _ in devices.len()..columns {
        line = line.child(rune::el().grow(1.).w(0.));
    }
    line
}

#[cfg(feature = "pro")]
pub struct Receive {
    required: usize,
    address: String,
    policy: String,
    index: u32,
    branch: u32,
    accounts: std::collections::BTreeMap<Fingerprint, (DerivationPath, Xpub)>,
}

#[cfg(feature = "pro")]
impl Receive {
    pub fn from_review(r: &serde_json::Value, model: Device) -> Option<Self> {
        let index = u32::try_from(r["index"].as_u64()?).ok()?;
        let branch = u32::try_from(r["branch"].as_u64()?)
            .ok()
            .filter(|n| *n <= 1)?;
        let policy = r["policy"].as_str()?;
        let accounts = r["accounts"].as_object()?;
        let multi = accounts.len() > 1;
        if !(1..=16).contains(&accounts.len())
            || r["total"].as_u64()? != accounts.len() as u64
            || !model.can_display()
            || index >= 1 << 31
            || r["device_display"] != true
            || !policy.starts_with(if multi { "wsh(sortedmulti(" } else { "wpkh(" })
        {
            return None;
        }
        let mut keys = std::collections::BTreeMap::new();
        for (finger, account) in accounts {
            let path: DerivationPath = account["path"].as_str()?.parse().ok()?;
            let key: Xpub = account["key"].as_str()?.parse().ok()?;
            let fp: Fingerprint = finger.parse().ok()?;
            if !policy.contains(&format!("[{fp}/{path}]{key}/<0;1>/*"))
                || keys.insert(fp, (path, key)).is_some()
            {
                return None;
            }
        }
        Some(Self {
            required: if multi {
                usize::try_from(r["required"].as_u64()?)
                    .ok()
                    .filter(|n| (1..=accounts.len()).contains(n))?
            } else {
                1
            },
            address: r["address"].as_str()?.into(),
            policy: policy.into(),
            index,
            branch,
            accounts: keys,
        })
    }
    fn account(&self, fp: Fingerprint, key: Xpub) -> Option<DerivationPath> {
        let (prefix, expected) = self.accounts.get(&fp)?;
        // Some devices encode a test account as an xpub instead of tpub.
        if key.public_key != expected.public_key || key.chain_code != expected.chain_code {
            return None;
        }
        let child = bitcoin::bip32::ChildNumber::from_normal_idx;
        Some(prefix.extend([child(self.branch).ok()?, child(self.index).ok()?]))
    }
    async fn check(&self, device: &dyn HWI, live: &AtomicBool) -> Option<DerivationPath> {
        let fp = device.get_master_fingerprint().await.ok()?;
        let (path, _) = self.accounts.get(&fp)?;
        if !live.load(Ordering::Acquire) {
            return None;
        }
        let key = device.get_extended_pubkey(path).await.ok()?;
        if !live.load(Ordering::Acquire) {
            return None;
        }
        self.account(fp, key)
    }
}

pub enum Action {
    Read(Vec<DerivationPath>),
    #[cfg(feature = "pro")]
    Display(Receive),
    #[cfg(feature = "pro")]
    Message(Receive, String),
    #[cfg(feature = "pro")]
    Sign(Psbt, String, Fingerprint, usize),
}
pub enum Output {
    Accounts(Fingerprint, Vec<Xpub>),
    #[cfg(feature = "pro")]
    Displayed,
    #[cfg(feature = "pro")]
    Proof(String),
    #[cfg(feature = "pro")]
    Signed(Vec<u8>),
    Failed(Problem),
}
enum Update {
    Pair(String),
    Done(Output),
}
/// Answers a [`Job::waiting`]; false once nobody waits any more.
#[cfg(all(test, feature = "tooling"))]
pub struct Answer(mpsc::Sender<Update>);
#[cfg(all(test, feature = "tooling"))]
impl Answer {
    pub fn send(&self, output: Output) -> bool {
        self.0.send(Update::Done(output)).is_ok()
    }
}

pub struct Job {
    pub(super) model: Device,
    /// The BitBox02 code to compare with the device.
    pub(super) code: Option<String>,
    rx: mpsc::Receiver<Update>,
    live: Arc<AtomicBool>,
    start: Instant,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
    }
}
impl Job {
    pub fn start(model: Device, network_id: &str, action: Action) -> Self {
        let (send, rx) = mpsc::channel();
        let live = Arc::new(AtomicBool::new(true));
        let active = live.clone();
        let network = match network_id {
            "main" => Some(Network::Bitcoin),
            "signet" => Some(Network::Signet),
            "test" => Some(Network::Testnet),
            "testnet4" => Some(Network::Testnet4),
            "regtest" => Some(Network::Regtest),
            _ => None,
        };
        std::thread::spawn(move || {
            let result = network.ok_or(Problem::Other).and_then(|network_id| {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|_| Problem::Other)?;
                rt.block_on(async {
                    tokio::time::timeout(
                        Duration::from_secs(119),
                        run(model, network_id, action, &send, &active),
                    )
                    .await
                    .unwrap_or(Err(Problem::Timeout))
                })
            });
            let _ = send.send(Update::Done(result.unwrap_or_else(Output::Failed)));
        });
        Self {
            model,
            rx,
            live,
            start: Instant::now(),
            code: None,
        }
    }
    /// A request that never answers, for previews and tests.
    #[cfg(feature = "tooling")]
    pub fn scene(model: Device, code: Option<String>) -> Self {
        let (job, send) = Self::open(model, code);
        std::mem::forget(send);
        job
    }
    /// A request the test answers. Dropping the job drops a late answer.
    #[cfg(all(test, feature = "tooling"))]
    pub fn waiting(model: Device, code: Option<String>) -> (Self, Answer) {
        let (job, send) = Self::open(model, code);
        (job, Answer(send))
    }
    #[cfg(feature = "tooling")]
    fn open(model: Device, code: Option<String>) -> (Self, mpsc::Sender<Update>) {
        let (send, rx) = mpsc::channel();
        let job = Self {
            model,
            rx,
            live: Arc::new(AtomicBool::new(true)),
            start: Instant::now(),
            code,
        };
        (job, send)
    }
    pub fn poll(&mut self, tx: &mut Tx) -> (bool, Option<Output>) {
        if self.start.elapsed() > Duration::from_secs(120) {
            return (true, Some(Output::Failed(Problem::Timeout)));
        }
        tx.wake_after(Duration::from_millis(100));
        match self.rx.try_recv() {
            Ok(Update::Done(out)) => (true, Some(out)),
            Ok(Update::Pair(code)) => {
                self.code = Some(code);
                (true, None)
            }
            Err(mpsc::TryRecvError::Disconnected) => (true, Some(Output::Failed(Problem::Other))),
            Err(_) => (false, None),
        }
    }
    pub fn status(&self, a: &App, tk: &Tk) -> El {
        let message = t(if self.code.is_some() {
            "connections:pro.pair"
        } else {
            "connections:pro.wait"
        });
        let mut about = col()
            .grow(1.)
            .w(0.)
            .min_w(0.)
            .gap(tk.r(0.4))
            .child(text(self.model.label()).font(tk.tsm(600.)).color(tk.fg))
            .child(ui::helper(tk, &message).role("status"));
        if let Some(code) = &self.code {
            about = about.child(
                text(code.clone())
                    .font(tk.tlg(600.).mono())
                    .color(tk.fg)
                    .wrap_anywhere(),
            );
        }
        row()
            .key("usb-status")
            .w_full()
            .center_y()
            .gap(tk.r(0.9))
            .child(logo(a, tk, self.model.source()))
            .child(about)
            .child(crate::ui::loading(tk.r(1.2), tk.muted_fg))
    }
}

/// The key of exactly the requested account. A key of another depth or index is
/// refused, whatever the device called it.
fn requested(path: &DerivationPath, key: Xpub) -> Result<Xpub, Problem> {
    let steps = path.as_ref();
    match steps.last() {
        Some(last) if usize::from(key.depth) == steps.len() && key.child_number == *last => Ok(key),
        _ => Err(Problem::Other),
    }
}

fn single<T>(mut values: impl Iterator<Item = T>) -> Result<T, Problem> {
    let value = values.next().ok_or(Problem::NotFound)?;
    match values.next() {
        None => Ok(value),
        Some(_) => Err(Problem::Multiple),
    }
}
#[cfg(feature = "pro")]
fn one<T>(values: impl Iterator<Item = T>) -> Option<T> {
    single(values).ok()
}
fn open_jade() -> Result<jade::Jade<jade::SerialTransport>, Problem> {
    let ports = jade::SerialTransport::enumerate_potential_ports().map_err(|_| Problem::Other)?;
    let port = single(ports.into_iter())?;
    Ok(jade::Jade::new(
        jade::SerialTransport::new(port).map_err(|_| Problem::Busy)?,
    ))
}
// Unlocking a Jade needs a PIN server on the network. Say so instead of
// letting the read fail.
async fn jade_state(device: &jade::Jade<jade::SerialTransport>) -> Result<(), Problem> {
    use jade::api::JadeState;
    match device.get_info().await?.jade_state {
        JadeState::Ready | JadeState::Temp => Ok(()),
        JadeState::Locked => Err(Problem::Locked),
        JadeState::Uninit | JadeState::Unsaved => Err(Problem::NotSetUp),
    }
}
// The top-level find_devices also probes the UDP emulator.
fn open_trezor() -> Result<trezor_client::Trezor, Problem> {
    use trezor_client::transport::webusb::WebUsbTransport;
    let devices = WebUsbTransport::find_devices(false).map_err(|_| Problem::Other)?;
    Ok(single(devices.into_iter())?.connect()?)
}
// A 32-bit fingerprint is only a hint. Before sharing other cosigners'
// public keys or a payment, derive every input key from the USB account.
#[cfg(feature = "pro")]
fn account(p: &Psbt, fp: Fingerprint) -> Option<DerivationPath> {
    let (_, (_, path)) = one(p
        .inputs
        .first()?
        .bip32_derivation
        .iter()
        .filter(|(_, (f, _))| *f == fp))?;
    let parts = path.as_ref();
    let prefix = parts.get(..parts.len().checked_sub(2)?)?;
    let indices = DerivationPath::from(prefix.to_vec()).to_u32_vec();
    let h = 1 << 31;
    if !matches!(indices.as_slice(),[a,b,c] if *a==h+84 && (*b==h || *b==h+1) && *c>=h)
        && !matches!(indices.as_slice(),[a,b,c,d] if *a==h+48 && (*b==h || *b==h+1) && *c>=h && *d==h+2)
    {
        return None;
    }
    Some(prefix.to_vec().into())
}

#[cfg(feature = "pro")]
fn matches_account(p: &Psbt, fp: Fingerprint, prefix: &DerivationPath, xpub: Xpub) -> bool {
    let secp = bitcoin::secp256k1::Secp256k1::verification_only();
    p.inputs.iter().all(|i| {
        let Some((pk, (_, path))) = one(i.bip32_derivation.iter().filter(|(_, (f, _))| *f == fp))
        else {
            return false;
        };
        let Some(rest) = path.as_ref().strip_prefix(prefix.as_ref()) else {
            return false;
        };
        rest.len() == 2
            && !i.partial_sigs.contains_key(&bitcoin::PublicKey::new(*pk))
            && xpub
                .derive_pub(&secp, &rest)
                .is_ok_and(|derived| derived.public_key == *pk)
    })
}
#[cfg(feature = "pro")]
async fn verify_device(
    device: &dyn HWI,
    p: &Psbt,
    expected: Fingerprint,
    live: &AtomicBool,
) -> Option<()> {
    let fp = device.get_master_fingerprint().await.ok()?;
    if fp != expected {
        return None;
    }
    let path = account(p, fp)?;
    if !live.load(Ordering::Acquire) {
        return None;
    }
    let xpub = device.get_extended_pubkey(&path).await.ok()?;
    (live.load(Ordering::Acquire) && matches_account(p, fp, &path, xpub)).then_some(())
}

// Accept the BitBox Electrum header and native SegWit BIP137. The
// paired daemon recovers the key and checks the address before release.
#[cfg(feature = "pro")]
fn proof(mut bytes: Vec<u8>) -> Option<Output> {
    use bitcoin::base64::{Engine, engine::general_purpose::STANDARD};
    if bytes.len() != 65 {
        return None;
    }
    match bytes[0] {
        31..=34 => bytes[0] += 8,
        39..=42 => {}
        _ => return None,
    }
    Some(Output::Proof(STANDARD.encode(bytes)))
}

async fn run(
    model: Device,
    network_id: Network,
    action: Action,
    tx: &mpsc::Sender<Update>,
    live: &AtomicBool,
) -> Result<Output, Problem> {
    if !live.load(Ordering::Acquire) {
        return Err(Problem::Other);
    }
    #[cfg(feature = "pro")]
    if let Action::Message(r, message) = &action
        && (network_id == Network::Regtest
            || r.accounts.len() != 1
            || !matches!(model, Device::BitBox | Device::Trezor)
            || !(1..=240).contains(&message.len())
            || message.trim() != message
            || !message.bytes().all(|c| (32..=126).contains(&c)))
    {
        return Err(Problem::Other);
    }
    #[cfg(feature = "pro")]
    if let Action::Display(_) = &action
        && (network_id == Network::Regtest || !model.can_display())
    {
        return Err(Problem::Other);
    }
    #[cfg(feature = "pro")]
    let mut verified = false;
    let device: Box<dyn HWI> = match model {
        Device::Trezor => return trezor(network_id, action, live),
        Device::Ledger => {
            let api = hid::devices().ok_or(Problem::Other)?;
            #[cfg_attr(not(feature = "pro"), allow(unused_mut))]
            let mut dev = ledger::Ledger::connect(&api, single(ledger::Ledger::enumerate(&api))?)
                .map_err(|_| Problem::Busy)?;
            #[cfg(feature = "pro")]
            let policy = match &action {
                Action::Sign(p, policy, expected, _) => {
                    verify_device(&dev, p, *expected, live)
                        .await
                        .ok_or(Problem::Other)?;
                    Some(policy)
                }
                Action::Display(r) => {
                    r.check(&dev, live).await.ok_or(Problem::Other)?;
                    Some(&r.policy)
                }
                Action::Read(_) => None,
                Action::Message(..) => return Err(Problem::Other),
            };
            #[cfg(feature = "pro")]
            if let Some(policy) = policy {
                verified = true;
                let policy = policy.replace("/<0;1>/*", "/**");
                let (name, hmac) = if policy.starts_with("wsh(") {
                    let name = policy_name(&policy);
                    let hmac = dev
                        .register_wallet(&name, &policy)
                        .await?
                        .ok_or(Problem::Other)?;
                    (name, Some(hmac))
                } else {
                    (String::new(), None)
                };
                dev = dev.with_wallet(name, &policy, hmac)?;
            }
            Box::new(dev)
        }
        Device::Coldcard => {
            let (api, serials) = hid::coldcards().ok_or(Problem::Other)?;
            let serial = single(serials.into_iter())?;
            Box::new(coldcard::Coldcard::from(
                api.open(serial, None).map_err(|_| Problem::Busy)?.0,
            ))
        }
        Device::Jade => {
            let dev = open_jade()?;
            jade_state(&dev).await?;
            Box::new(dev.with_network(network_id))
        }
        Device::Specter => {
            let ports = specter::SerialTransport::enumerate_potential_ports()
                .map_err(|_| Problem::Other)?;
            let port = single(ports.into_iter())?;
            Box::new(specter::Specter::new(port).map_err(|_| Problem::Busy)?)
        }
        Device::BitBox => {
            let api = hid::devices().ok_or(Problem::Other)?;
            let info = single(api.device_list().filter(|d| bitbox::is_bitbox02(d)))?;
            let bb = bitbox::PairingBitbox02::<bitbox::api::runtime::TokioRuntime>::connect(
                info.open_device(&api).map_err(|_| Problem::Busy)?,
                None,
            )
            .await?;
            if let Some(code) = bb.pairing_code() {
                tx.send(Update::Pair(code)).map_err(|_| Problem::Other)?;
            }
            #[cfg_attr(not(feature = "pro"), allow(unused_mut))]
            let mut dev = bitbox::BitBox02::from(bb.wait_confirm().await?).with_network(network_id);
            #[cfg(feature = "pro")]
            if let Action::Message(r, message) = &action {
                use bitbox::api::{btc::make_script_config_simple, pb};
                let path = r.check(&dev, live).await.ok_or(Problem::Other)?;
                let coin = if network_id == Network::Bitcoin {
                    pb::BtcCoin::Btc
                } else {
                    pb::BtcCoin::Tbtc
                };
                let script = pb::BtcScriptConfigWithKeypath {
                    keypath: path.to_u32_vec(),
                    script_config: Some(make_script_config_simple(
                        pb::btc_script_config::SimpleType::P2wpkh,
                    )),
                };
                let sig = dev
                    .client
                    .btc_sign_message(coin, script, message.as_bytes())
                    .await?;
                return proof(sig.electrum_sig65).ok_or(Problem::Other);
            }
            #[cfg(feature = "pro")]
            let policy = match &action {
                Action::Sign(p, policy, expected, _) if policy.starts_with("wsh(") => {
                    verify_device(&dev, p, *expected, live)
                        .await
                        .ok_or(Problem::Other)?;
                    Some(policy)
                }
                Action::Display(r) => {
                    let path = r.check(&dev, live).await.ok_or(Problem::Other)?;
                    if r.accounts.len() == 1 {
                        use bitbox::api::{Keypath, btc::make_script_config_simple, pb};
                        let coin = if network_id == Network::Bitcoin {
                            pb::BtcCoin::Btc
                        } else {
                            pb::BtcCoin::Tbtc
                        };
                        let config =
                            make_script_config_simple(pb::btc_script_config::SimpleType::P2wpkh);
                        let address = dev
                            .client
                            .btc_address(coin, &Keypath::from(&path), &config, true)
                            .await?;
                        return (address == r.address)
                            .then_some(Output::Displayed)
                            .ok_or(Problem::Other);
                    }
                    Some(&r.policy)
                }
                _ => None,
            };
            #[cfg(feature = "pro")]
            if let Some(policy) = policy {
                verified = true;
                if !dev.is_policy_registered(policy).await? {
                    if !live.load(Ordering::Acquire) {
                        return Err(Problem::Other);
                    }
                    dev.register_wallet(&policy_name(policy), policy).await?;
                }
                dev = dev.with_policy(policy)?;
            }
            Box::new(dev)
        }
    };
    if !live.load(Ordering::Acquire) {
        return Err(Problem::Other);
    }
    match action {
        #[cfg(feature = "pro")]
        Action::Display(r) if verified => {
            device
                .display_address(&async_hwi::AddressScript::Miniscript {
                    index: r.index,
                    change: r.branch == 1,
                })
                .await?;
            Ok(Output::Displayed)
        }
        #[cfg(feature = "pro")]
        Action::Display(_) | Action::Message(..) => Err(Problem::Other),
        Action::Read(paths) => {
            let fp = device.get_master_fingerprint().await?;
            device.display(true);
            let mut keys = Vec::new();
            for path in paths {
                if !live.load(Ordering::Acquire) {
                    return Err(Problem::Other);
                }
                keys.push(requested(&path, device.get_extended_pubkey(&path).await?)?);
            }
            Ok(Output::Accounts(fp, keys))
        }
        #[cfg(feature = "pro")]
        Action::Sign(mut psbt, _, expected, _) => {
            if !verified {
                verify_device(&*device, &psbt, expected, live)
                    .await
                    .ok_or(Problem::Other)?;
            }
            device.sign_tx(&mut psbt).await?;
            Ok(Output::Signed(psbt.serialize()))
        }
    }
}

#[cfg(feature = "pro")]
fn policy_name(policy: &str) -> String {
    use bitcoin::hashes::{Hash, sha256};
    format!(
        "Kassiber {}",
        &sha256::Hash::hash(policy.as_bytes()).to_string()[..8]
    )
}

fn trezor(network_id: Network, action: Action, live: &AtomicBool) -> Result<Output, Problem> {
    use trezor_client::client::handle_interaction;
    let mut dev = open_trezor()?;
    dev.init_device(None)?;
    let parent = "m/84'".parse().map_err(|_| Problem::Other)?;
    let fp =
        handle_interaction(dev.get_public_key(&parent, network_id, false)?)?.parent_fingerprint;
    if !live.load(Ordering::Acquire) {
        return Err(Problem::Other);
    }
    match action {
        #[cfg(feature = "pro")]
        Action::Message(r, message) => {
            use trezor_client::{protos, utils};
            let (prefix, _) = r.accounts.get(&fp).ok_or(Problem::Other)?;
            let key = handle_interaction(dev.get_public_key(prefix, network_id, false)?)?;
            let path = r.account(fp, key).ok_or(Problem::Other)?;
            if !live.load(Ordering::Acquire) || r.accounts.len() != 1 {
                return Err(Problem::Other);
            }
            // trezor-client 0.1.6's sign_message parser only handles legacy
            // recovery headers. Ask for the native BIP137 bytes via the same
            // typed SignMessage request and retain the returned address.
            let mut req = protos::SignMessage::new();
            req.address_n = utils::convert_path(&path);
            req.set_message(message.into_bytes());
            req.set_coin_name(utils::coin_name(network_id)?);
            req.set_script_type(trezor_client::InputScriptType::SPENDWITNESS);
            req.set_no_script_type(false);
            let reply = dev.call(req, Box::new(|_, m: protos::MessageSignature| Ok(m)))?;
            let response = handle_interaction(reply)?;
            if response.address() != r.address {
                return Err(Problem::Other);
            }
            proof(response.signature().to_vec()).ok_or(Problem::Other)
        }
        #[cfg(feature = "pro")]
        Action::Display(r) => {
            let (prefix, _) = r.accounts.get(&fp).ok_or(Problem::Other)?;
            let key = handle_interaction(dev.get_public_key(prefix, network_id, false)?)?;
            let path = r.account(fp, key).ok_or(Problem::Other)?;
            if !live.load(Ordering::Acquire) {
                return Err(Problem::Other);
            }
            trezor_witness::display(&mut dev, network_id, &r, &path).ok_or(Problem::Other)
        }
        Action::Read(paths) => {
            let mut keys = Vec::new();
            for path in paths {
                if !live.load(Ordering::Acquire) {
                    return Err(Problem::Other);
                }
                let key = handle_interaction(dev.get_public_key(&path, network_id, true)?)?;
                keys.push(requested(&path, key)?);
            }
            Ok(Output::Accounts(fp, keys))
        }
        #[cfg(feature = "pro")]
        Action::Sign(p, _, expected, required) => {
            if fp != expected {
                return Err(Problem::Other);
            }
            trezor_witness::sign(&mut dev, network_id, p, fp, required, live).ok_or(Problem::Other)
        }
    }
}

#[cfg(test)]
mod read_tests {
    use super::*;

    #[test]
    fn a_key_of_another_account_or_depth_is_refused() {
        let mut key: Xpub = "tpubDCdXCCt6F9BvmsPk8R6rmZLiFz6jYKcgSNEGvmV7U44XTBe46A6kHMCrRg45ZoiQ3aPCFWczELYvhq66vp2GXRLZEXaTTJ4XcZiT21Uvy92".parse().unwrap();
        let path: DerivationPath = "m/84'/1'/2'".parse().unwrap();
        key.depth = 3;
        key.child_number = path.as_ref()[2];
        assert_eq!(requested(&path, key), Ok(key));
        key.depth = 4;
        assert_eq!(requested(&path, key), Err(Problem::Other));
        key.depth = 3;
        key.child_number = path.as_ref()[1];
        assert_eq!(requested(&path, key), Err(Problem::Other));
    }

    #[test]
    fn one_device_of_a_type_has_to_be_connected() {
        assert_eq!(single([1].into_iter()), Ok(1));
        assert_eq!(single([0u8; 0].into_iter()), Err(Problem::NotFound));
        assert_eq!(single([1, 2].into_iter()), Err(Problem::Multiple));
    }
}

#[cfg(all(test, feature = "pro"))]
mod tests {
    use super::*;
    #[test]
    fn native_message_headers_are_canonical_and_other_scripts_are_rejected() {
        use bitcoin::base64::{Engine, engine::general_purpose::STANDARD};
        for header in 27..=43 {
            let mut bytes = vec![0; 65];
            bytes[0] = header;
            match proof(bytes) {
                Some(Output::Proof(encoded)) => {
                    assert!(matches!(header,31..=34|39..=42));
                    assert_eq!(
                        STANDARD.decode(encoded).unwrap()[0],
                        if header < 39 { header + 8 } else { header }
                    );
                }
                _ => assert!(!matches!(header,31..=34|39..=42)),
            }
        }
        assert!(proof(vec![31; 64]).is_none());
    }
    #[test]
    fn receive_display_requires_the_wallet_account_and_external_path() {
        let key:Xpub="tpubDCdXCCt6F9BvmsPk8R6rmZLiFz6jYKcgSNEGvmV7U44XTBe46A6kHMCrRg45ZoiQ3aPCFWczELYvhq66vp2GXRLZEXaTTJ4XcZiT21Uvy92".parse().unwrap();
        let fp: Fingerprint = "12345678".parse().unwrap();
        let mut r = serde_json::json!({"index":8,"device_display":true,"total":1,
            "address":"test","branch":0,"policy":format!("wpkh([12345678/84'/1'/0']{key}/<0;1>/*)"),
            "accounts":{"12345678":{"key":key.to_string(),"path":"84'/1'/0'"}}});
        for model in [Device::Ledger, Device::BitBox, Device::Trezor] {
            let check = Receive::from_review(&r, model).unwrap();
            assert_eq!(check.account(fp, key).unwrap().to_string(), "84'/1'/0'/0/8");
            let mut other = key;
            other.chain_code = [42; 32].into();
            assert!(check.account(fp, other).is_none());
            assert!(check.account("deadbeef".parse().unwrap(), key).is_none());
        }
        assert!(Device::Trezor.can_display());
        r["branch"] = serde_json::json!(1);
        assert_eq!(
            Receive::from_review(&r, Device::BitBox)
                .unwrap()
                .account(fp, key)
                .unwrap()
                .to_string(),
            "84'/1'/0'/1/8"
        );
        r["branch"] = serde_json::json!(2);
        assert!(Receive::from_review(&r, Device::BitBox).is_none());
        r["branch"] = serde_json::json!(0);
        for model in [Device::Jade, Device::Specter, Device::Coldcard] {
            assert!(Receive::from_review(&r, model).is_none());
        }
        r["index"] = serde_json::json!(2147483648u32);
        assert!(Receive::from_review(&r, Device::Ledger).is_none());
        r["index"] = serde_json::json!(8);
        r["accounts"]["12345678"]["path"] = serde_json::json!("84'/1'/1'");
        assert!(Receive::from_review(&r, Device::Ledger).is_none());
    }
    #[test]
    fn fingerprint_alone_cannot_select_a_signer() {
        let key:Xpub="tpubDCdXCCt6F9BvmsPk8R6rmZLiFz6jYKcgSNEGvmV7U44XTBe46A6kHMCrRg45ZoiQ3aPCFWczELYvhq66vp2GXRLZEXaTTJ4XcZiT21Uvy92".parse().unwrap();
        let fp: Fingerprint = "12345678".parse().unwrap();
        let mut p = Psbt::from_unsigned_tx(bitcoin::Transaction {
            version: bitcoin::transaction::Version::TWO,
            lock_time: bitcoin::absolute::LockTime::ZERO,
            input: vec![bitcoin::TxIn::default(); 2],
            output: vec![],
        })
        .unwrap();
        let secp = bitcoin::secp256k1::Secp256k1::verification_only();
        let path: DerivationPath = "m/84'/1'/0'".parse().unwrap();
        for (i, input) in p.inputs.iter_mut().enumerate() {
            let branch: DerivationPath = format!("0/{i}").parse().unwrap();
            let deriv = key.derive_pub(&secp, &branch).unwrap();
            input
                .bip32_derivation
                .insert(deriv.public_key, (fp, path.extend(branch)));
        }
        assert_eq!(account(&p, fp).unwrap(), path);
        assert!(matches_account(&p, fp, &path, key));
        let mut different = key;
        different.chain_code = [42u8; 32].into();
        assert!(!matches_account(&p, fp, &path, different));
        p.inputs[1].bip32_derivation.clear();
        assert!(!matches_account(&p, fp, &path, key));
    }
}
