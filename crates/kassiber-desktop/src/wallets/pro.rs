//! Native hardware and public-key setup. A slot contains public account data
//! only. The daemon builds both branches and derives the verification addresses.
pub(super) use super::signer_view as view;
mod discovery;
mod keystore;
mod network;
mod quorum;
mod roster;
use keystore::{Summary, Via};
use network::{NetworkIssue, Proposal};
#[cfg(feature = "tooling")]
mod simulation;
mod verification;
use super::script::Script;
use super::{
    add::hardware::{self, Entry, Method},
    detail::ui,
    usb, workspace,
};
use crate::{
    app::{App, Reply, Ticket, ToastTone},
    i18n::{t, tr},
    theme::Tk,
    ui::button::{Size, Variant, button},
};
use crate::{icons as I, ui::ic};
use rune::{El, TextEdit, Tx, col, row, text};
use serde_json::{Value, json};
use std::io::Read;
pub(super) use verification::suggest_server;

#[cfg(feature = "pro")]
pub(super) const SIGNERS: &str = "ui.wallets.signing";
pub(super) const CONFIG: &str = "ui.wallets.configuration";
#[cfg(feature = "pro")]
pub(super) const POLICY: &str = "ui.wallets.policy";
#[derive(Default, Copy, Clone, PartialEq, Eq)]
enum Source {
    #[default]
    Choose,
    Connected,
    Airgap,
    Public,
}
#[derive(Default)]
struct Slot {
    summary: Option<Summary>,
    image: std::cell::RefCell<Option<(bitcoin::bip32::Fingerprint, rune::Pixels)>>,
    name: TextEdit,
    source: Source,
    model: Option<usb::Device>,
    key: TextEdit,
    fp: TextEdit,
    path: TextEdit,
    custom: bool,
    account: TextEdit,
}
/// A reviewed parent references account identities only. No signing material
/// or signer labels are copied from another account.
pub(super) struct Parent {
    pub wallet: String,
    pub label: String,
    pub revision: String,
    pub total: usize,
    pub script: Script,
    pub required: usize,
    pub index: Option<u32>,
}
#[derive(Clone, Copy)]
enum PolicyChange {
    Count(usize),
    Script(Script),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PolicyMenu {
    Type,
    Script,
}

#[derive(Default)]
pub(super) struct Setup {
    simulation: bool,
    script: Script,
    menu: Option<PolicyMenu>,
    advanced: bool,
    pending_change: Option<PolicyChange>,
    quorum_preview: Option<(usize, usize)>,
    quorum_extent: usize,
    parent: Option<Parent>,
    shared_index: TextEdit,
    pub open: bool,
    catalog: Option<(&'static str, Method)>,
    dialog_route: Option<String>,
    entry: Entry,
    scan: Option<super::airgap::Scan>,
    serial: u64,
    generation: u64,
    name: TextEdit,
    network: String,
    network_issue: Option<NetworkIssue>,
    proposal: Option<Proposal>,
    path_open: bool,
    slots: Vec<Slot>,
    search: TextEdit,
    k: usize,
    index: usize,
    adding: bool,
    busy: Option<Ticket>,
    usb: Option<usb::Job>,
    discovery: Option<discovery::Scan>,
    review: Option<Value>,
    comparison: verification::Check,
    setup: Value,
    error: Option<String>,
    /// A result that is not an error, such as a cancelled device read.
    note: Option<String>,
    backend: String,
    server_chosen: bool,
}
impl Setup {
    fn select(&mut self, index: usize) {
        if let Some(slot) = self.slots.get(self.index)
            && slot.source == Source::Public
            && slot.summary.is_none()
            && !slot.key.text.trim().is_empty()
        {
            self.slots[self.index].summary = Summary::read(self, Via::Paste);
        }
        if let Some(summary) = self
            .slots
            .get_mut(self.index)
            .and_then(|slot| slot.summary.as_mut())
        {
            summary.collapse();
        }
        self.serial += 1;
        self.index = index;
        self.search = TextEdit::default();
        self.error = None;
        self.note = None;
        self.review = None;
        self.comparison = Default::default();
        self.setup = Value::Null;
        self.adding = true;
    }

    fn can_set_index(&self) -> bool {
        self.script != Script::Sh
            && self.parent.is_some()
            && self
                .slots
                .iter()
                .all(|slot| slot.key.text.trim().is_empty())
    }
    // A blank index leaves the origin to each device/export. Never change
    // the path for a public key already read from any source.
    fn apply_index(&mut self) -> bool {
        if !self.can_set_index() {
            return true;
        }
        let value = self.shared_index.text.trim();
        let path = match self.path_for(value) {
            Some(path) => path,
            None if value.is_empty() => String::new(),
            None => return false,
        };
        for slot in &mut self.slots {
            slot.account = TextEdit::new(value);
            slot.path = TextEdit::new(&path);
            slot.custom = false;
        }
        true
    }
    fn path_for(&self, value: &str) -> Option<String> {
        if self.script == Script::Sh {
            return Some("m/45'".into());
        }
        if value.is_empty() || value.len() > 10 || !value.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let index = value.parse::<u32>().ok().filter(|n| *n < 1 << 31)?;
        Some(path_text(self.script, self.network == "main", index))
    }
    // Changing the threshold keeps all signers. A smaller roster only
    // discards trailing slots, while a different script invalidates every key.
    fn request_change(&mut self, change: PolicyChange) {
        self.menu = None;
        let start = match change {
            PolicyChange::Script(script) if self.script == script => return,
            PolicyChange::Count(n) if (n == 1) == (self.slots.len() == 1) => {
                n.min(self.slots.len())
            }
            _ => 0,
        };
        if self.slots[start..].iter().any(|slot| {
            !slot.key.text.trim().is_empty()
                || !slot.fp.text.trim().is_empty()
                || !slot.name.text.trim().is_empty()
                || slot.custom
        }) {
            self.pending_change = Some(change);
        } else {
            self.apply_change(change);
        }
    }

    fn apply_change(&mut self, change: PolicyChange) {
        match change {
            PolicyChange::Count(n) => {
                let single = self.slots.len() == 1;
                self.resize(n);
                if single && n > 1 {
                    self.k = 2;
                }
            }
            PolicyChange::Script(script) => self.switch_script(script),
        }
    }

    fn switch_script(&mut self, script: Script) {
        self.menu = None;
        if script == self.script
            || !Script::choices(self.slots.len() > 1).contains(&script)
            || self.busy.is_some()
            || self.usb.is_some()
        {
            return;
        }
        self.script = script;
        if self.slots.len() > script.max_signers() {
            self.resize(script.max_signers());
        }
        self.serial += 1;
        self.review = None;
        self.setup = Value::Null;
        self.comparison = Default::default();
        self.scan = None;
        self.error = None;
        for slot in &mut self.slots {
            slot.summary = None;
            slot.key = TextEdit::default();
            slot.fp = TextEdit::default();
            slot.custom = false;
            let index = slot
                .account
                .text
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|v| *v < 1 << 31);
            slot.path = TextEdit::new(if script == Script::Sh {
                "m/45'".into()
            } else {
                index
                    .map(|i| path_text(script, self.network == "main", i))
                    .unwrap_or_default()
            });
        }
    }
    /// Starts the form on a known network.
    fn adopt(&mut self, network: &str) {
        self.network = network.into();
        if let Some(parent) = &self.parent {
            let (total, required) = (parent.total, parent.required);
            self.resize(total);
            self.k = required.clamp(1, total);
        } else {
            self.resize(1);
            self.select(0);
        }
    }
    /// No usable network. Keys entered for another one cannot be kept.
    fn network_lost(&mut self, issue: NetworkIssue) {
        self.slots.clear();
        self.review = None;
        self.proposal = None;
        self.network_issue = Some(issue);
    }
    fn next_empty(&self) -> Option<usize> {
        (1..=self.slots.len())
            .map(|offset| (self.index + offset) % self.slots.len())
            .find(|&idx| self.slots[idx].key.text.trim().is_empty())
    }
    fn signer(&mut self) -> &mut Slot {
        &mut self.slots[self.index]
    }
    fn resize(&mut self, n: usize) {
        self.serial += 1;
        self.review = None;
        self.setup = Value::Null;
        self.menu = None;
        if (n == 1) != (self.slots.len() == 1) {
            self.slots.clear();
        }
        let initialize = self.slots.is_empty();
        if initialize {
            self.script = self
                .parent
                .as_ref()
                .map(|p| p.script)
                .filter(|v| Script::choices(n > 1).contains(v))
                .unwrap_or(Script::choices(n > 1)[0]);
        }
        let n = n.clamp(1, self.script.max_signers());
        // Keep the scale fixed during drags and when stepping back from its end.
        self.quorum_preview = None;
        self.quorum_extent = if n == 1 {
            0
        } else {
            self.quorum_extent.max(n + 1)
        };
        let suggested = self.parent.as_ref().map_or(Some(0), |p| {
            if (n == 1) == (p.total == 1) {
                p.index
            } else {
                None
            }
        });
        if initialize {
            self.shared_index = TextEdit::new(suggested.map(|n| n.to_string()).unwrap_or_default());
        }
        self.search = TextEdit::default();
        self.slots.resize_with(n, || Slot {
            account: TextEdit::new(suggested.map(|n| n.to_string()).unwrap_or_default()),
            path: TextEdit::new(if self.script == Script::Sh {
                "m/45'".into()
            } else {
                suggested
                    .map(|index| path_text(self.script, self.network == "main", index))
                    .unwrap_or_default()
            }),
            ..Default::default()
        });
        if initialize && let Some((_, method)) = self.catalog {
            match method {
                Method::Usb(model) => {
                    self.slots[0].model = Some(model);
                    self.slots[0].source = Source::Connected;
                }
                Method::Airgap => self.slots[0].source = Source::Airgap,
                _ => {}
            }
        }
        self.k = self.k.clamp(1, n);
        self.index = self.index.min(n - 1);
        self.error = None;
    }
}
pub(super) fn close(a: &mut App) {
    a.wallets.pro = Setup {
        serial: a.wallets.pro.serial + 1,
        ..Default::default()
    };
}
pub(super) fn from_catalog(a: &mut App, id: &'static str, method: Method) {
    if !hardware::offers(a, id, method) {
        return;
    }
    let entry = hardware::entry(a);
    super::add::close(a);
    open(a);
    a.wallets.pro.dialog_route = Some(a.route.path().to_owned());
    a.wallets.pro.entry = entry;
    a.wallets.pro.catalog = Some((id, method));
}
pub(super) fn from_parent(a: &mut App, parent: Parent) {
    if a.locked || a.prefs.hide_sensitive() {
        return;
    }
    open(a);
    a.wallets.pro.parent = Some(parent);
}
fn back_to_catalog(a: &mut App) {
    if let Some(parent) = a.wallets.pro.parent.take() {
        close(a);
        super::account_groups::manage_wallet(a, &parent.wallet);
        return;
    }
    let Some((id, _)) = a.wallets.pro.catalog else {
        close(a);
        return;
    };
    let entry = a.wallets.pro.entry;
    let category = a.ov.add_category;
    let query = std::mem::take(&mut a.ov.add_search);
    close(a);
    super::add::open(a, None);
    a.ov.add_search = query;
    a.ov.add_category = category;
    match entry {
        Entry::Catalog => a.ov.add_selected = Some(id),
        Entry::Devices => hardware::show(a, None),
        Entry::Form => hardware::show(a, Some(id)),
    }
}
fn open(a: &mut App) {
    if a.prefs.hide_sensitive() || a.locked {
        return;
    }
    close(a);
    let s = &mut a.wallets.pro;
    s.open = true;
    s.generation = a.book_generation;
    network::request(a);
    a.send("ui.backends.options", Value::Null, "wallets.add.backends");
    a.send("ui.wallets.list", Value::Null, "wallets.add.wallets");
}

fn leave_demo(a: &mut App) {
    if visible(a)
        && a.wallets.pro.network_issue == Some(NetworkIssue::Unbound)
        && a.demo.active.is_some()
        && !a.demo.busy()
        && !a.switching()
    {
        close(a);
        crate::demo::leave(a);
    }
}

pub(super) fn scene_connect(a: &mut App) {
    super::scene_route(a, "/connections");
    hardware::show(a, None);
    super::add::settle(a);
}
pub(super) fn scene_device(a: &mut App) {
    scene_connect(a);
    hardware::show(a, Some("coldcard"));
    from_catalog(a, "coldcard", Method::Usb(usb::Device::Coldcard));
    super::common::settle(a);
    let s = &mut a.wallets.pro;
    if !s.slots.is_empty() {
        s.name = TextEdit::new("Treasury");
        s.select(0);
    }
}
pub(super) fn scene_air(a: &mut App) {
    scene_keys(a);
    if a.wallets.pro.adding {
        change_source(&mut a.wallets.pro, Source::Airgap);
    }
}
pub(super) fn scene(a: &mut App) {
    super::scene_route(a, "/connections");
    open(a);
    super::common::settle(a);
    let s = &mut a.wallets.pro;
    if s.network.is_empty() {
        return;
    }
    s.name = TextEdit::new("Treasury");
    s.resize(3);
    s.k = 2;
}
pub(super) fn scene_keys(a: &mut App) {
    scene(a);
    let s = &mut a.wallets.pro;
    if s.slots.len() == 3 {
        s.select(1);
        s.slots[0].name = TextEdit::new("Alice");
        s.slots[1].name = TextEdit::new("Finance");
        s.slots[0].fp = TextEdit::new("c7d82f40");
        s.slots[0].key = TextEdit::new("demo-public-account");
        s.slots[0].source = Source::Connected;
    }
}
pub(super) fn scene_review(a: &mut App) {
    scene(a);
    let s = &mut a.wallets.pro;
    if s.network.is_empty() {
        return;
    }
    // Display fixture only. No account keys or creation material.
    s.network = "signet".into();
    s.resize(2);
    s.select(1);
    let address = |tag| {
        bitcoin::Address::p2wsh(
            &bitcoin::ScriptBuf::from_bytes(vec![0x6a, tag]),
            bitcoin::Network::Signet,
        )
        .to_string()
    };
    s.review = Some(json!({
        "required":2, "receive":address(1), "change":address(2),
        "signers":[
            {"name":"Alice", "fingerprint":"c7d82f40", "path":"m/48'/1'/0'/2'"},
            {"name":"Bruno", "fingerprint":"ad9b6af1", "path":"m/48'/1'/0'/2'"}
        ]
    }));
}
fn accept_account(s: &mut Setup, fp: bitcoin::bip32::Fingerprint, key: bitcoin::bip32::Xpub) {
    let signer = s.signer();
    signer.key = TextEdit::new(key.to_string());
    signer.fp = TextEdit::new(fp.to_string());
    s.slots[s.index].summary = Summary::read(s, Via::Device);
}

fn reveal_summary(s: &Setup, tx: &mut Tx) {
    if s.slots
        .get(s.index)
        .is_some_and(|slot| slot.summary.is_some())
    {
        tx.scroll_into_view("pro-key-summary");
    }
}

#[cfg(feature = "tooling")]
pub(super) fn scene_hardware(a: &mut App, model: usb::Device, checked: bool) {
    super::scene_route(a, "/connections");
    hardware::show(a, Some(model.source()));
    from_catalog(a, model.source(), Method::Usb(model));
    super::common::settle(a);
    let s = &mut a.wallets.pro;
    s.simulation = true;
    if s.network != "signet" || s.slots.is_empty() {
        return;
    }
    if checked {
        simulate_read(a);
        review(a);
        super::common::settle(a);
    }
}

#[cfg(feature = "tooling")]
pub(super) fn scene_wait(a: &mut App) {
    scene_device(a);
    if !a.wallets.pro.slots.is_empty() {
        a.wallets.pro.usb = Some(usb::Job::scene(usb::Device::Coldcard, None));
    }
}

#[cfg(feature = "tooling")]
pub(super) fn scene_menu(a: &mut App) {
    scene_device(a);
    a.wallets.pro.menu = Some(PolicyMenu::Type);
}

#[cfg(feature = "tooling")]
pub(super) fn scene_binds(a: &mut App) {
    scene_review(a);
    if a.wallets.pro.review.is_some() {
        a.wallets.pro.proposal = Some(Proposal::scene("signet"));
    }
}

#[cfg(feature = "tooling")]
pub(super) fn scene_found(a: &mut App) {
    scene_connect(a);
    hardware::scene_found(a);
}

#[cfg(feature = "tooling")]
fn simulate_read(a: &mut App) {
    if !visible(a) {
        return;
    }
    let s = &mut a.wallets.pro;
    let Some(model) = simulation::model(s) else {
        return;
    };
    let Some((fp, key)) = simulation::account(model, s.script) else {
        return;
    };
    if s.name.text.is_empty() {
        s.name = TextEdit::new(format!("{} · Signet", model.label()));
    }
    let path = path_text(s.script, false, 0);
    let slot = s.signer();
    if slot.name.text.trim().is_empty() {
        slot.name = TextEdit::new(model.label());
    }
    slot.model = Some(model);
    slot.path = TextEdit::new(path);
    accept_account(s, fp, key);
}

fn path_text(script: Script, main: bool, index: u32) -> String {
    script
        .standard(u32::from(!main), index)
        .into_iter()
        .fold("m".to_owned(), |p, i| format!("{p}/{i}'"))
}
fn account_path(s: &Setup) -> Option<String> {
    let slot = s.slots.get(s.index)?;
    if slot.custom {
        let v = slot.path.text.trim();
        let path = v.parse().ok()?;
        return (v.len() <= 64 && s.script.accepts(&path, s.network == "main", true))
            .then(|| v.to_owned());
    }
    s.path_for(slot.account.text.trim())
}
fn device(a: &mut App, model: usb::Device) {
    let s = &mut a.wallets.pro;
    if s.simulation
        || a.locked
        || a.prefs.hide_sensitive()
        || !s.open
        || s.generation != a.book_generation
        || s.busy.is_some()
        || s.usb.is_some()
        || s.review.is_some()
        || s.slots.is_empty()
        || !s.adding
        || s.signer().model.is_some_and(|expected| model != expected)
        || s.signer().source != Source::Connected
    {
        return;
    }
    let Some(raw) = account_path(s) else {
        s.error = Some(t("connections:pro.invalid"));
        return;
    };
    let Ok(path) = raw.parse::<bitcoin::bip32::DerivationPath>() else {
        s.error = Some(t("connections:pro.invalid"));
        return;
    };
    s.signer().path = TextEdit::new(&raw);
    s.error = None;
    s.note = None;
    s.usb = Some(usb::Job::start(
        model,
        &s.network,
        usb::Action::Read(vec![path]),
    ));
}
// Dropping the job discards a late answer. The device itself may still ask.
fn cancel_usb(a: &mut App) {
    let s = &mut a.wallets.pro;
    if let Some(job) = s.usb.take() {
        s.note = Some(tr(
            "connections:usb.cancelled",
            &[("device", job.model.label())],
        ));
    }
}
pub(super) fn in_dialog(a: &App) -> bool {
    a.wallets.pro.dialog_route.is_some() && visible(a)
}
pub(super) fn visible(a: &App) -> bool {
    let s = &a.wallets.pro;
    s.open
        && !a.locked
        && !a.prefs.hide_sensitive()
        && s.generation == a.book_generation
        && if let Some(route) = &s.dialog_route {
            !a.ov.add_open && route == a.route.path()
        } else {
            a.route.path() == "/connections"
                || s.parent.as_ref().is_some_and(|p| {
                    a.route.path().strip_prefix("/connections/") == Some(&p.wallet)
                })
        }
}
pub(super) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    if !a.wallets.pro.open {
        return false;
    }
    if !visible(a) {
        close(a);
        return true;
    }
    let s = &mut a.wallets.pro;
    if let Some(scan) = &mut s.scan {
        let (changed, bytes) = scan.poll(super::airgap::Purpose::Signer(s.script));
        if let Some(raw) = bytes {
            s.scan = None;
            accept(s, String::from_utf8(raw).ok(), Via::Scan);
            reveal_summary(s, tx);
        }
        return changed;
    }
    let Some(job) = s.usb.as_mut() else {
        return false;
    };
    let (changed, out) = job.poll(tx);
    if let Some(result) = out {
        let model = job.model;
        s.usb = None;
        match result {
            usb::Output::Accounts(fp, keys) if s.discovery.is_some() => {
                discovery::accept(s, fp, keys)
            }
            usb::Output::Failed(problem) => s.error = Some(problem.text(model)),
            usb::Output::Accounts(fp, keys) if keys.len() == 1 => {
                s.signer().model = Some(model);
                accept_account(s, fp, keys[0]);
                reveal_summary(s, tx);
            }
            _ => s.error = Some(t("connections:pro.usbError")),
        }
    }
    changed
}

pub(super) fn read_file(path: &std::path::Path, limit: u64) -> Option<Vec<u8>> {
    if !path.is_file() {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (!bytes.is_empty() && bytes.len() as u64 <= limit).then_some(bytes)
}
fn pick(a: &mut App, tx: &mut Tx) {
    pick_record(a, tx, false)
}
fn pick_bsms(a: &mut App, tx: &mut Tx) {
    pick_record(a, tx, true)
}
fn pick_record(a: &mut App, tx: &mut Tx, bsms: bool) {
    if !visible(a) || (bsms && a.wallets.pro.slots.len() < 2) {
        return;
    }
    let s = &mut a.wallets.pro;
    if a.locked || a.prefs.hide_sensitive() || !s.adding || s.generation != a.book_generation {
        return;
    }
    s.serial += 1;
    let token = (s.serial, s.index, s.generation);
    tx.open_file(
        rune::FileDialogOptions::default(),
        move |a: &mut App, result, tx: &mut Tx| {
            if !visible(a) {
                return;
            }
            let s = &mut a.wallets.pro;
            if !s.open
                || a.locked
                || !s.adding
                || token != (s.serial, s.index, a.book_generation)
                || s.busy.is_some()
                || s.review.is_some()
                || s.usb.is_some()
                || a.prefs.hide_sensitive()
            {
                return;
            }
            if matches!(result, Ok(None)) {
                return;
            }
            let data = result
                .ok()
                .flatten()
                .and_then(|path| {
                    super::airgap::read(&path, super::airgap::Purpose::Signer(s.script))
                })
                .and_then(|v| String::from_utf8(v).ok());
            if bsms
                && !data
                    .as_deref()
                    .is_some_and(|d| d.trim().starts_with("BSMS 1.0") && public_input(d).is_some())
            {
                s.error = Some(t("connections:draft.bsmsKeyError"));
                return;
            }
            accept(s, data, Via::File);
            reveal_summary(s, tx);
        },
    );
}
fn accept(s: &mut Setup, data: Option<String>, via: Via) {
    if let Some(key) = data.and_then(|d| public_input(&d)) {
        if key.starts_with("BSMS ") {
            if s.slots.len() < 2 {
                s.error = Some(t("connections:draft.bsmsKeyError"));
                return;
            }
            if s.signer().name.text.trim().is_empty()
                && let Some(label) = key.lines().nth(3)
            {
                s.signer().name = TextEdit::new(label.trim());
            }
        }
        s.signer().source = Source::Public;
        s.signer().model = None;
        s.signer().key = TextEdit::new(key);
        s.signer().fp = TextEdit::default();
        s.slots[s.index].summary = Summary::read(s, via);
        s.error = None;
    } else {
        s.error = Some(t("connections:pro.invalid"));
    }
}
// Local guard before sending pasted text. Cryptographic checks live in Rust core.
fn public_input(value: &str) -> Option<String> {
    fn public(value: &str) -> bool {
        (100..=120).contains(&value.len())
            && value.bytes().all(|b| b.is_ascii_alphanumeric())
            && [
                "xpub", "tpub", "zpub", "vpub", "Zpub", "Vpub", "ypub", "upub", "Ypub", "Upub",
            ]
            .iter()
            .any(|prefix| value.starts_with(prefix))
    }
    fn origin(value: &str) -> bool {
        value.parse::<bitcoin::bip32::Fingerprint>().is_ok()
    }
    fn path(value: &str) -> bool {
        value.len() <= 64 && value.parse::<bitcoin::bip32::DerivationPath>().is_ok()
    }
    let s = value.trim();
    if s.len() > 32768 {
        return None;
    }
    if s.starts_with("BSMS ") {
        let lines: Vec<_> = s.lines().collect();
        let ["BSMS 1.0", "00", account, label, proof] = lines.as_slice() else {
            return None;
        };
        if !account.starts_with('[')
            || label.chars().count() > 80
            || label.chars().any(|c| {
                c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
            || proof.len() != 88
            || !proof
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"+/=".contains(&c))
        {
            return None;
        }
        public_input(account)?;
        return Some(lines.join("\n"));
    }
    if let Some(record) = s.strip_prefix('[') {
        let (prefix, key) = record.split_once(']')?;
        let (fp, derivation) = prefix.split_once('/')?;
        return (origin(fp) && path(derivation) && public(key)).then(|| s.to_owned());
    }
    if !s.starts_with('{') {
        return public(s).then(|| s.to_owned());
    }
    // Forward only public fields. A generic export can include unrelated
    // account information, notes, or private material in other fields.
    fn project(v: &Value) -> Option<Value> {
        let mut result = json!({});
        for (k, v) in v.as_object()? {
            let valid = match k.as_str() {
                "xpub" | "extendedPublicKey" | "p2wsh" | "p2sh" | "p2sh-p2wsh" => {
                    public(v.as_str()?)
                }
                "deriv" | "derivation" | "path" | "p2wsh_deriv" | "p2sh_deriv"
                | "p2sh-p2wsh_deriv" => path(v.as_str()?),
                "masterFingerprint" | "master_fingerprint" | "xfp" => origin(v.as_str()?),
                _ => continue,
            };
            if !valid {
                return None;
            }
            result[k] = v.clone();
        }
        Some(result)
    }
    let data: Value = serde_json::from_str(s).ok()?;
    let mut result = project(&data)?;
    for section in [
        "bip48_2", "bip84", "bip44", "bip45", "bip49", "bip48_1", "bip86",
    ] {
        if let Some(v) = data.get(section) {
            result[section] = project(v)?;
        }
    }
    (result != json!({})).then(|| result.to_string())
}
fn review(a: &mut App) {
    let s = &mut a.wallets.pro;
    if a.locked
        || a.prefs.hide_sensitive()
        || s.generation != a.book_generation
        || !s.open
        || s.usb.is_some()
        || s.busy.is_some()
    {
        return;
    }
    let mut rows = Vec::new();
    for (i, slot) in s.slots.iter().enumerate() {
        let fp = slot.fp.text.trim();
        let embedded = slot.key.text.trim().starts_with(['[', '{'])
            || slot.key.text.trim().starts_with("BSMS ");
        let auto;
        let path = if embedded && !slot.custom {
            ""
        } else if slot.custom || slot.source == Source::Connected {
            slot.path.text.trim()
        } else {
            auto = s.path_for(slot.account.text.trim()).unwrap_or_default();
            &auto
        };
        let Some(key) = public_input(&slot.key.text).filter(|_| {
            ((fp.is_empty()
                && (slot.key.text.trim().starts_with(['[', '{'])
                    || slot.key.text.trim().starts_with("BSMS ")))
                || fp.parse::<bitcoin::bip32::Fingerprint>().is_ok())
                && path.len() <= 64
                && (embedded || path.parse::<bitcoin::bip32::DerivationPath>().is_ok())
        }) else {
            s.select(i);
            s.error = Some(t("connections:pro.invalid"));
            return;
        };
        rows.push(json!({"key":key,"fingerprint":fp,"path":path,"custom_path":slot.custom,"name":slot.name.text.trim()}));
    }
    let args = json!({"action":"preview","network":s.network,"script_type":s.script.id(),"required":s.k,"signers":rows});
    s.error = None;
    s.setup = args.clone();
    let ticket = a.send_ticket(CONFIG, args, "wallets.pro.review");
    a.wallets.pro.busy = Some(ticket);
}
fn create(a: &mut App) {
    let s = &a.wallets.pro;
    let Some(review) = s.review.as_ref() else {
        return;
    };
    if s.simulation
        || a.locked
        || a.prefs.hide_sensitive()
        || !visible(a)
        || !s.comparison.ready(review)
        || s.generation != a.book_generation
        || s.busy.is_some()
        || s.name.text.trim().is_empty()
    {
        return;
    }
    if let Some(p) = s.proposal.clone() {
        network::bind(a, &p);
        return;
    }
    let mut args = json!({"action":"create","label":s.name.text.trim(),"material":review["material"],"setup":s.setup,"backend":s.backend});
    if let Some(p) = &s.parent {
        args["account_group"] = json!({"wallet":p.wallet,"label":p.label,"revision":p.revision});
    }
    let ticket = a.send_ticket(CONFIG, args, "wallets.pro.create");
    a.wallets.pro.busy = Some(ticket);
}
pub(super) fn on_reply(a: &mut App, tag: &str, r: &Reply) {
    let s = &a.wallets.pro;
    if !s.busy.as_ref().is_some_and(|ticket| ticket.answers(a)) {
        return;
    }
    if a.locked || s.generation != a.book_generation || a.prefs.hide_sensitive() {
        close(a);
        return;
    }
    let s = &mut a.wallets.pro;
    s.busy = None;
    if tag == discovery::TAG {
        discovery::reply(a, r);
        return;
    }
    if network::reply(a, tag, r) {
        suggest_server(a);
        return;
    }
    let s = &mut a.wallets.pro;
    if r.error.is_some() {
        if tag == "wallets.pro.review"
            && let Some(n) = r.error_detail["details"]["slot"].as_u64()
            && (1..=s.slots.len() as u64).contains(&n)
        {
            s.select(n as usize - 1);
        }
        s.error = Some(t(match (tag, r.error_detail["code"].as_str()) {
            (_, Some("signer_name")) => "connections:pro.nameError",
            (_, Some("wallet_accounts_duplicate")) => "connections:accounts.duplicate",
            (_, Some("wallet_accounts_changed")) => "connections:accounts.changed",
            (_, Some("wallet_accounts")) => "connections:accounts.invalid",
            ("wallets.pro.create", _) => "connections:pro.createError",
            (_, Some("signer_duplicate")) => "connections:pro.duplicate",
            _ => "connections:pro.invalid",
        }));
        return;
    }
    match tag {
        "wallets.pro.review"
            if r.data["network"] == s.network
                && r.data["script_type"] == s.script.id()
                && r.data["material"].is_string() =>
        {
            s.review = Some(r.data.clone())
        }
        "wallets.pro.create" => {
            let nested = s.parent.is_some();
            close(a);
            a.refresh_reads();
            if nested && let Some(id) = r.data["wallet"].as_str() {
                a.wallets.account_groups = Default::default();
                a.wallets.list.invalidate_accounts();
                a.navigate(&format!("/connections/{id}"));
            }
            a.toast(
                ToastTone::Success,
                &t(if nested {
                    "connections:accounts.created"
                } else {
                    "connections:pro.created"
                }),
                None,
                None,
            );
        }
        _ => s.error = Some(t("connections:pro.invalid")),
    }
}
fn caption(tk: &Tk, label: &str) -> El {
    text(label.to_owned())
        .font(tk.tsm(450.))
        .color(tk.muted_fg)
        .wrap()
}

fn field(tk: &Tk, id: &str, value: &TextEdit, edit: ui::EditFn) -> El {
    let label = t(&format!("connections:pro.{id}"));
    ui::group(
        tk,
        vec![
            caption(tk, &label),
            ui::input(tk, &format!("pro-{id}"), value, &label, "", edit, false),
        ],
    )
}
fn choice(tk: &Tk, key: &str, label: &str, selected: bool) -> El {
    button(
        tk,
        format!("pro-{key}"),
        if selected {
            Variant::Default
        } else {
            Variant::Outline
        },
        Size::Sm,
        None,
        label,
        true,
    )
}

pub(super) fn scene_usb(a: &mut App) {
    scene_keys(a);
    if a.wallets.pro.adding {
        a.wallets.pro.signer().source = Source::Connected;
    }
}

fn parent_panel(tk: &Tk, s: &Setup, items: &mut Vec<El>, actions: &mut Vec<El>) {
    if s.parent.is_some() {
        let label = t("connections:accounts.accountName");
        let name = ui::group(
            tk,
            vec![
                ui::label(tk, &label),
                ui::input(
                    tk,
                    "pro-name",
                    &s.name,
                    &label,
                    "",
                    |a| &mut a.wallets.pro.name,
                    false,
                ),
            ],
        );
        if s.can_set_index() {
            items.push(
                row()
                    .w_full()
                    .gap(tk.r(0.85))
                    .child(name.grow(1.).w(0.))
                    .child(
                        field(tk, "accountIndex", &s.shared_index, |a| {
                            &mut a.wallets.pro.shared_index
                        })
                        .w(tk.r(8.)),
                    ),
            );
            if s.shared_index.text.trim().is_empty() {
                items.push(ui::helper(tk, &t("connections:accounts.perKey")));
            } else if s.path_for(s.shared_index.text.trim()).is_none() {
                items.push(crate::ui::error_line(
                    tk,
                    t("connections:accounts.invalidIndex"),
                ));
            }
        } else {
            items.push(name);
        }
    }
    let ready = !s.name.text.trim().is_empty()
        && (!s.can_set_index()
            || s.shared_index.text.trim().is_empty()
            || s.path_for(s.shared_index.text.trim()).is_some());
    let mut next = button(
        tk,
        "pro-keys",
        Variant::Default,
        Size::Sm,
        Some(&I::ARROW_RIGHT),
        &t("connections:pro.addKeys"),
        ready,
    );
    if ready {
        next = next.on_press(|a: &mut App| {
            let s = &mut a.wallets.pro;
            if !s.apply_index() {
                return;
            }
            let first = &s.slots[0];
            let direct = first.key.text.is_empty() && first.source != Source::Choose;
            s.select(if direct { 0 } else { s.index });
        });
    }
    actions.push(next);
}

fn policy_row(tk: &Tk, label: El, field: El) -> El {
    row()
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .child(label.w(tk.r(5.5)))
        .child(field.w(0.).min_w(0.).grow(1.))
}

fn policy_field(tk: &Tk, s: &Setup, layer: &mut Vec<El>, menu: PolicyMenu) -> El {
    use super::add::btcpay::form::{select_menu, select_trigger};
    use crate::ui::popup::{Kind, trigger};
    let multi = s.slots.len() > 1;
    let script_name = |script: Script| t(&format!("connections:pro.scripts.{}", script.id()));
    let (key, label, current, full) = match menu {
        PolicyMenu::Type => (
            "pro-type",
            t("connections:pro.title"),
            if multi { "multi" } else { "single" },
            t(if multi {
                "connections:pro.multi"
            } else {
                "connections:pro.single"
            }),
        ),
        PolicyMenu::Script => (
            "pro-script",
            t("connections:add.descriptor.scriptTypeLabel"),
            s.script.id(),
            script_name(s.script),
        ),
    };
    let shown = full
        .rsplit_once(" · BIP")
        .map_or(full.as_str(), |(name, _)| name);
    let select = select_trigger(tk, key, &label, shown, true, false).help(full);
    let open = s.menu == Some(menu);
    let select = trigger(select, Kind::Listbox, open, move |a: &mut App| {
        a.wallets.pro.menu = (!open).then_some(menu);
    });
    if open {
        let options = match menu {
            PolicyMenu::Type => vec![
                ("single".into(), t("connections:pro.single"), true, None),
                ("multi".into(), t("connections:pro.multi"), true, None),
            ],
            PolicyMenu::Script => Script::choices(multi)
                .iter()
                .map(|&script| (script.id().to_owned(), script_name(script), true, None))
                .collect(),
        };
        select_menu(
            tk,
            layer,
            key,
            tk.r(if menu == PolicyMenu::Type { 14. } else { 22. }),
            options,
            current,
            |a| a.wallets.pro.menu = None,
            move |a, value| {
                let s = &mut a.wallets.pro;
                if value == current {
                    return;
                }
                match menu {
                    PolicyMenu::Type => {
                        s.request_change(PolicyChange::Count(if value == "multi" { 3 } else { 1 }))
                    }
                    PolicyMenu::Script => {
                        if let Some(script) = Script::choices(s.slots.len() > 1)
                            .iter()
                            .find(|v| v.id() == value)
                        {
                            s.request_change(PolicyChange::Script(*script));
                        }
                    }
                }
            },
        );
    }
    let mut name = caption(tk, &label);
    if menu == PolicyMenu::Script && s.adding {
        let details = format!("{} · {}", label, t("common:field.details"));
        name = row()
            .key("pro-advanced")
            .role("button")
            .focusable(true)
            .label(details.clone())
            .help(details)
            .expanded(s.advanced)
            .center_y()
            .gap(tk.r(0.25))
            .min_h(tk.r(2.))
            .hover(tk.accent)
            .radius(tk.r(0.3))
            .child(name)
            .child(ic(
                if s.advanced {
                    &I::CHEVRON_DOWN
                } else {
                    &I::CHEVRON_RIGHT
                },
                tk.r(0.8),
                tk.muted_fg,
            ))
            .on_press(|a: &mut App| a.wallets.pro.advanced = !a.wallets.pro.advanced);
    }
    policy_row(tk, name, select)
}

fn path_editor(tk: &Tk, s: &Setup, layout: workspace::Layout) -> El {
    let slot = &s.slots[s.index];
    let mut panel = col().w_full().gap(tk.r(1.));
    let toggle = crate::ui::icon_button(
        tk,
        "pro-custom-path",
        if slot.custom {
            &I::ROTATE_CCW
        } else {
            &I::PENCIL
        },
        &t(if slot.custom {
            "connections:pro.autoPath"
        } else {
            "connections:pro.editPath"
        }),
    )
    .on_press(|a: &mut App| {
        let s = &mut a.wallets.pro;
        let path = s
            .path_for(s.slots[s.index].account.text.trim())
            .unwrap_or_default();
        let slot = s.signer();
        slot.custom = !slot.custom;
        slot.path = TextEdit::new(path);
    });
    let label = t("connections:pro.path");
    if slot.custom {
        panel = panel.child(ui::group(
            tk,
            vec![
                caption(tk, &label),
                row()
                    .w_full()
                    .center_y()
                    .gap(tk.r(0.35))
                    .child(
                        ui::input(
                            tk,
                            "pro-path",
                            &slot.path,
                            &label,
                            "",
                            |a| &mut a.wallets.pro.signer().path,
                            false,
                        )
                        .w(0.)
                        .grow(1.),
                    )
                    .child(toggle),
            ],
        ));
        if account_path(s).is_none() {
            panel = panel.child(crate::ui::error_line(tk, t("connections:pro.pathInvalid")));
        }
    } else {
        let path = account_path(s).unwrap_or_else(|| "—".into());
        let path_field = ui::group(
            tk,
            vec![
                caption(tk, &label),
                crate::ui::fields::field(
                    tk,
                    row()
                        .w_full()
                        .center_y()
                        .min_h(tk.r(2.25))
                        .pl(tk.r(0.75))
                        .pr(tk.r(0.15)),
                )
                .child(
                    text(path)
                        .font(tk.tsm(500.).mono())
                        .color(tk.fg)
                        .wrap_anywhere()
                        .w(0.)
                        .grow(1.),
                )
                .child(toggle),
            ],
        );
        if s.script == Script::Sh {
            return path_field;
        }
        let index = field(tk, "accountIndex", &slot.account, |a| {
            &mut a.wallets.pro.signer().account
        });
        return setup_columns(tk, layout, index, path_field);
    }
    panel
}

/// The standard account needs no input. Its path stays one press away.
fn path_line(tk: &Tk, s: &Setup) -> El {
    let path = account_path(s).unwrap_or_default();
    let account = if s.script == Script::Sh {
        String::new()
    } else {
        format!(
            "{}  ·  ",
            tr(
                "connections:usb.account",
                &[("n", s.slots[s.index].account.text.trim())]
            )
        )
    };
    row()
        .key("pro-account-line")
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .child(
            text(format!("{account}{path}"))
                .font(tk.tsm(450.))
                .color(tk.muted_fg)
                .wrap_anywhere(),
        )
        .child(
            button(
                tk,
                "pro-path-open",
                Variant::Link,
                Size::Sm,
                None,
                &t("common:actions.edit"),
                true,
            )
            .label(format!(
                "{} · {}",
                t("connections:pro.path"),
                t("common:actions.edit")
            ))
            .on_press(|a: &mut App| a.wallets.pro.path_open = true),
        )
}

fn policy_panel(
    tk: &Tk,
    s: &Setup,
    cx: &rune::Cx<App>,
    layout: workspace::Layout,
    layer: &mut Vec<El>,
) -> El {
    let fields = col()
        .w_full()
        .gap(tk.r(0.75))
        .child(policy_field(tk, s, layer, PolicyMenu::Type))
        .child(policy_field(tk, s, layer, PolicyMenu::Script));
    let wide = layout.width >= tk.r(40.);
    let controls = if wide {
        row()
            .gap(tk.r(if layout.roomy_setup(tk) { 3. } else { 1.25 }))
            .child(fields.w(0.).min_w(0.).grow(1.))
            .child(
                if s.slots.len() > 1 {
                    quorum::control(tk, s, cx)
                } else {
                    rune::el()
                }
                .w(0.)
                .min_w(0.)
                .grow(1.),
            )
    } else {
        col()
            .gap(tk.r(0.75))
            .child(fields)
            .children((s.slots.len() > 1).then(|| quorum::control(tk, s, cx)))
    };
    let mut policy = col()
        .w_full()
        .gap(tk.r(1.))
        .child(controls.w_full().key("pro-types"));
    if matches!(
        s.script,
        Script::Pkh | Script::ShWpkh | Script::ShWsh | Script::Sh
    ) {
        policy =
            policy.child(ui::helper(tk, &t("connections:pro.watchScript")).key("pro-watch-script"));
    }
    if s.adding && s.advanced {
        policy = policy.child(keystore::policy(tk, s));
        if let Some(path) = account_path(s)
            && s.slots[s.index].summary.is_none()
        {
            policy = policy.child(
                ui::helper(tk, &format!("{}  ·  {path}", t("connections:pro.path")))
                    .key("pro-path-hint"),
            );
        }
    }
    policy
}

// A pair of short setup fields fits below the general workspace breakpoint.
fn setup_columns(tk: &Tk, layout: workspace::Layout, left: El, right: El) -> El {
    if layout.width >= tk.r(35.) {
        row()
            .w_full()
            .gap(tk.r(if layout.roomy_setup(tk) { 2. } else { 1. }))
            .child(left.w(0.).min_w(0.).grow(1.))
            .child(right.w(0.).min_w(0.).grow(1.))
    } else {
        col().w_full().gap(tk.r(0.8)).child(left).child(right)
    }
}

fn change_source(s: &mut Setup, source: Source) {
    s.serial += 1;
    s.error = None;
    s.scan = None;
    s.signer().model = None;
    s.signer().source = source;
    s.signer().summary = None;
}

fn back_to_keys(a: &mut App) {
    let s = &mut a.wallets.pro;
    s.select(s.index);
    if let Some(i) = s.next_empty() {
        s.select(i);
    }
}

fn direct_method(s: &Setup) -> bool {
    let slot = &s.slots[s.index];
    s.index == 0
        && (slot.model.is_some()
            || (slot.source == Source::Airgap && matches!(s.catalog, Some((_, Method::Airgap)))))
}

fn signer_back(a: &mut App) {
    let s = &mut a.wallets.pro;
    let slot = &s.slots[s.index];
    if s.scan.take().is_some() {
        s.error = None;
    } else if !direct_method(s) && slot.source != Source::Choose && slot.key.text.trim().is_empty()
    {
        change_source(s, Source::Choose);
    } else if s.parent.is_some() {
        s.select(s.index);
        s.adding = false;
    } else {
        back_to_catalog(a);
    }
}

fn signer_panel(
    a: &App,
    tk: &Tk,
    s: &Setup,
    layout: workspace::Layout,
    items: &mut Vec<El>,
    actions: &mut Vec<El>,
) {
    let n = s.slots.len();
    let slot = &s.slots[s.index];

    let model = slot.model;
    #[cfg(feature = "tooling")]
    let model = model.or_else(|| simulation::model(s));
    if let Some(model) = model.filter(|_| slot.summary.is_none()) {
        let mut about = col()
            .grow(1.)
            .w(0.)
            .min_w(0.)
            .gap(tk.r(0.3))
            .child(workspace::heading(tk, model.label()));
        if slot.source == Source::Connected && slot.key.text.is_empty() {
            about = about.child(
                text(usb::prepare(model, s.network != "main"))
                    .key("pro-prepare")
                    .font(tk.tsm(400.))
                    .color(tk.muted_fg)
                    .wrap(),
            );
        }
        let head = row()
            .w_full()
            .min_h(tk.r(1.45))
            .center_y()
            .gap(tk.r(0.85))
            .child(usb::logo(a, tk, model.source()))
            .child(about);
        items.push(head);
    } else if n == 1 && slot.source == Source::Choose {
        items.push(workspace::heading(tk, &t("connections:pro.addKeys")));
    }
    if slot.source != Source::Choose
        && slot.summary.is_none()
        && s.scan.is_none()
        && (n > 1 || slot.source == Source::Public || !slot.key.text.is_empty())
    {
        items.push(field(tk, "signerName", &slot.name, |a| {
            &mut a.wallets.pro.signer().name
        }));
    }
    actions.push(choice(tk, "back", &t("connections:pro.back"), false).on_press(signer_back));
    if let Some(scan) = &s.scan {
        items.push(scan.panel(tk));
        actions.push(
            choice(tk, "scan-file", &t("connections:pro.openFile"), true).on_press(
                |a: &mut App, tx: &mut Tx| {
                    a.wallets.pro.scan = None;
                    pick(a, tx)
                },
            ),
        );
        return;
    }
    let bsms = || {
        view::tile(
            tk,
            "pro-bsms-key",
            &I::FILE_CHECK,
            &t("connections:draft.bsmsKey"),
            &t("connections:draft.bsmsKeyHint"),
            false,
        )
        .on_press(pick_bsms)
    };
    match (&slot.summary, slot.source) {
        (Some(summary), _) => items.push(summary.panel(a, tk, layout, slot)),
        (_, Source::Choose) => {
            use super::add::picker::method_row;
            let mut sources = col().w_full().gap(tk.r(0.25));
            for (key, icon, title, hint, source) in [
                (
                    "pro-connected",
                    &I::CABLE,
                    "connections:pro.usbDevice",
                    "connections:pro.usbHint",
                    Source::Connected,
                ),
                (
                    "pro-file",
                    &I::SCAN_LINE,
                    "connections:pro.offlineSource",
                    "connections:pro.offlineHint",
                    Source::Airgap,
                ),
                (
                    "pro-manual",
                    &I::KEY_ROUND,
                    "connections:pro.publicSource",
                    if n > 1 {
                        "connections:pro.publicMulti"
                    } else {
                        "connections:pro.publicSingle"
                    },
                    Source::Public,
                ),
            ] {
                sources =
                    sources
                        .child(method_row(tk, key, icon, t(title), t(hint)).on_press(
                            move |a: &mut App| change_source(&mut a.wallets.pro, source),
                        ));
            }
            items.push(sources);
        }
        (_, Source::Airgap) => {
            let scan = view::tile(
                tk,
                "air-scan",
                &I::SCAN_LINE,
                &t("connections:pro.scan"),
                &t("connections:pro.scanHelp"),
                false,
            )
            .on_press(|a: &mut App| {
                let s = &mut a.wallets.pro;
                if s.open
                    && s.adding
                    && s.generation == a.book_generation
                    && !a.locked
                    && !a.prefs.hide_sensitive()
                {
                    s.serial += 1;
                    s.scan = Some(super::airgap::Scan::start())
                }
            });
            let file = view::tile(
                tk,
                "air-file",
                &I::FILE_INPUT,
                &t("connections:pro.openFile"),
                &t(if n > 1 {
                    "connections:pro.fileMulti"
                } else {
                    "connections:pro.fileSingle"
                }),
                false,
            )
            .on_press(pick);
            items.push(layout.columns(tk, scan, file));
            if n > 1 && slot.key.text.trim().is_empty() {
                items.push(bsms());
            }
            items.push(ui::helper(tk, &t("connections:pro.airHelp")));
        }
        (_, Source::Connected) if slot.key.text.is_empty() => {
            if s.path_open || slot.custom || account_path(s).is_none() {
                items.push(path_editor(tk, s, layout));
            } else {
                items.push(path_line(tk, s));
            }
            #[cfg(feature = "tooling")]
            if s.simulation {
                let ready = simulation::model(s).is_some();
                let b = button(
                    tk,
                    "simulate-account",
                    Variant::Default,
                    Size::Sm,
                    Some(&I::CABLE),
                    &t("connections:pro.simulateRead"),
                    ready,
                );
                actions.push(if ready {
                    b.on_press(|a: &mut App, tx: &mut Tx| {
                        simulate_read(a);
                        reveal_summary(&a.wallets.pro, tx);
                    })
                } else {
                    b
                });
                if !ready {
                    items.push(ui::helper(tk, &t("connections:pro.simulationPath")));
                }
                return;
            }
            if discovery::available(s) {
                actions.push(
                    choice(
                        tk,
                        "find-accounts",
                        &t("connections:explorer.findAccounts"),
                        false,
                    )
                    .on_press(discovery::open),
                );
            }
            if let Some(model) = slot.model {
                actions.push(
                    button(
                        tk,
                        "pro-read-selected",
                        Variant::Default,
                        Size::Sm,
                        Some(&I::CABLE),
                        &t("connections:pro.usb"),
                        !s.simulation && account_path(s).is_some(),
                    )
                    .on_press(move |a: &mut App| device(a, model)),
                );
            } else {
                items.push(ui::group(
                    tk,
                    vec![
                        ui::label(tk, &t("connections:pro.usb")),
                        usb::choices::<3>(a, tk, device),
                    ],
                ));
            }
        }
        (_, Source::Connected) => {
            items.push(crate::ui::error_line(tk, t("connections:pro.usbError")));
        }
        (_, Source::Public) => {
            let label = t("connections:pro.xpub");
            let empty = slot.key.text.trim().is_empty();
            let mut heading = row()
                .w_full()
                .center_y()
                .justify_between()
                .flex_wrap()
                .child(caption(tk, &label));
            if n > 1 && empty {
                heading = heading.child(
                    button(
                        tk,
                        "pro-bsms-key",
                        Variant::Link,
                        Size::Xs,
                        Some(&I::FILE_CHECK),
                        &t("connections:draft.bsmsKey"),
                        true,
                    )
                    .help(t("connections:draft.bsmsKeyHint"))
                    .on_press(pick_bsms),
                );
            } else if !empty {
                heading = heading.child(
                    button(
                        tk,
                        "pro-summarize",
                        Variant::Link,
                        Size::Xs,
                        Some(&I::KEY_ROUND),
                        &t("connections:pro.summarize"),
                        true,
                    )
                    .on_press(|a: &mut App, tx: &mut Tx| {
                        let s = &mut a.wallets.pro;
                        if let Some(summary) = Summary::read(s, Via::Paste) {
                            s.slots[s.index].summary = Some(summary);
                            s.error = None;
                            reveal_summary(s, tx);
                        } else {
                            s.error = Some(t("connections:pro.invalid"));
                        }
                    }),
                );
            }
            items.push(
                ui::group(
                    tk,
                    vec![
                        heading,
                        ui::textarea(
                            tk,
                            "pro-key",
                            &slot.key,
                            &label,
                            &t("connections:pro.hint"),
                            tk.txs(400.0).mono(),
                            tk.r(5.5),
                            |a| &mut a.wallets.pro.signer().key,
                        ),
                    ],
                )
                .key("pro-public-input"),
            );
            let embedded = slot.key.text.trim().starts_with(['[', '{'])
                || slot.key.text.trim().starts_with("BSMS ");
            // A pasted origin already supplies both values. Preserve access
            // to any explicit overrides, even while replacing the key.
            let bare = !empty && !embedded;
            let fingerprint = (bare || !slot.fp.text.trim().is_empty()).then(|| {
                field(tk, "fingerprint", &slot.fp, |a| {
                    &mut a.wallets.pro.signer().fp
                })
            });
            let path = (bare || slot.custom).then(|| path_editor(tk, s, layout));
            match (fingerprint, path) {
                (Some(fp), Some(path)) if layout.roomy_setup(tk) => items.push(
                    row()
                        .w_full()
                        .gap(tk.r(2.))
                        .child(fp.w(0.).grow(1.))
                        .child(path.w(0.).grow(2.)),
                ),
                (fp, path) => items.extend(fp.into_iter().chain(path)),
            }
            if !empty {
                items.push(
                    ui::helper(
                        tk,
                        &t(if embedded {
                            "connections:pro.embedded"
                        } else {
                            "connections:pro.origin"
                        }),
                    )
                    .key("pro-origin-hint"),
                );
            }
        }
    }
    // Back already returns to the method picker unless setup came from a device.
    if direct_method(s) && slot.key.text.trim().is_empty() && slot.source != Source::Choose {
        items.push(
            row().w_full().child(
                button(
                    tk,
                    "pro-other-method",
                    Variant::Link,
                    Size::Sm,
                    Some(&I::ARROW_LEFT),
                    &t("connections:draft.otherMethod"),
                    true,
                )
                .on_press(|a: &mut App| change_source(&mut a.wallets.pro, Source::Choose)),
            ),
        );
    }
    if !slot.key.text.trim().is_empty() {
        actions.push(
            button(
                tk,
                "pro-reset",
                Variant::Ghost,
                Size::Sm,
                None,
                &t("connections:pro.clear"),
                true,
            )
            .on_press(|a: &mut App| {
                let s = &mut a.wallets.pro;
                change_source(s, Source::Choose);
                s.signer().name = TextEdit::default();
                s.signer().key = TextEdit::default();
                s.signer().fp = TextEdit::default();
            }),
        );
        if let Some(index) = s.next_empty() {
            actions.push(
                choice(tk, "next-key", &t("connections:walletTask.nextKey"), true).on_press(
                    move |a: &mut App, tx: &mut Tx| {
                        a.wallets.pro.select(index);
                        tx.scroll_into_view(format!("pro-slot-{index}"));
                    },
                ),
            );
        } else {
            actions.push(choice(tk, "review", &t("connections:pro.review"), true).on_press(review));
        }
    }
}
pub(super) fn escape(a: &mut App) {
    let s = &a.wallets.pro;
    if s.pending_change.is_some() {
        a.wallets.pro.pending_change = None;
    } else if s.menu.is_some() {
        a.wallets.pro.menu = None;
    } else if s.discovery.is_some() {
        discovery::back(a);
    } else if s.slots.is_empty() && s.catalog.is_some() {
        // Back while the initial local network read is pending drops its ticket.
        back_to_catalog(a);
    } else if s.usb.is_some() {
        cancel_usb(a);
    } else if s.busy.is_some() {
        close(a);
    } else if s.slots.is_empty() || !s.adding {
        back_to_catalog(a);
    } else if s.review.is_some() {
        back_to_keys(a);
    } else {
        signer_back(a);
    }
}

pub(super) fn page(a: &App, cx: &rune::Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    let s = &a.wallets.pro;
    let layout = workspace::Layout::setup(a, cx, tk, s.simulation);
    let (step, key, title) = if s.review.is_some() {
        (1, "pro-wallet-review", t("connections:pro.check"))
    } else {
        (
            0,
            "pro-wallet",
            t(if s.parent.is_some() {
                "connections:accounts.add"
            } else {
                "connections:pro.setup"
            }),
        )
    };
    let roomy = layout.roomy_setup(tk) && step == 0;
    let mut content = col().w_full().gap(tk.r(if roomy { 1.5 } else { 1. }));
    if let Some(parent) = &s.parent {
        let mut line = row()
            .w_full()
            .center_y()
            .gap(tk.r(0.55))
            .child(ic(&I::WALLET_CARDS, tk.r(1.05), tk.chart_btc))
            .child(
                text(parent.label.clone())
                    .font(tk.tsm(550.))
                    .color(tk.fg)
                    .wrap_anywhere()
                    .grow(1.)
                    .w(0.),
            );
        if step == 0
            && s.can_set_index()
            && let Some(path) = s.path_for(s.shared_index.text.trim())
        {
            line = line.child(text(path).font(tk.txs(500.).mono()).color(tk.muted_fg));
        }
        content = content.child(line);
    }
    let mut actions = Vec::new();
    if let Some(error) = &s.error
        && s.pending_change.is_none()
    {
        content = content.child(crate::ui::error_line(tk, error));
    } else if let Some(note) = s.note.as_ref().filter(|_| s.usb.is_none()) {
        content = content.child(
            text(note.clone())
                .key("pro-note")
                .font(tk.tsm(400.))
                .color(tk.muted_fg)
                .role("status")
                .wrap()
                .w_full(),
        );
    }
    if let Some(issue) = s.network_issue {
        actions
            .push(choice(tk, "back", &t("common:actions.back"), false).on_press(back_to_catalog));
        match issue {
            NetworkIssue::Unbound => {
                let demo = a.demo.active.is_some();
                content = content.child(
                    text(t(if demo {
                        "connections:pro.demoUnbound"
                    } else {
                        "connections:pro.unbound"
                    }))
                    .font(tk.tsm(400.))
                    .color(tk.fg)
                    .role("status")
                    .wrap()
                    .w_full(),
                );
                actions.push(if demo {
                    choice(tk, "leave-demo", &t("chrome:demo.leave"), true)
                        .disabled(a.demo.busy() || a.switching())
                        .on_press(leave_demo)
                } else {
                    choice(
                        tk,
                        "network-settings",
                        &t("connections:pro.reviewNetwork"),
                        true,
                    )
                    .on_press(network::open_settings)
                });
            }
            NetworkIssue::Unavailable => {
                content = content.child(crate::ui::error_line(
                    tk,
                    t("settings:bookNetwork.loadError"),
                ));
                actions.push(
                    choice(tk, "network-retry", &t("common:actions.retry"), true)
                        .on_press(network::request),
                );
            }
        }
    } else if let Some(change) = s.pending_change {
        let prompt = match change {
            PolicyChange::Count(n) if n > 1 && s.slots.len() > n => crate::i18n::tc(
                "connections:pro.resize",
                s.slots.len() - n,
                &[("total", &n.to_string())],
            ),
            _ => t("connections:pro.resetKey"),
        };
        content = content.child(
            text(prompt)
                .role("alert")
                .font(tk.tsm(500.))
                .color(tk.fg)
                .wrap()
                .w_full(),
        );
        actions.push(
            choice(tk, "cancel-change", &t("common:actions.cancel"), false)
                .on_press(|a: &mut App| a.wallets.pro.pending_change = None),
        );
        actions.push(
            choice(tk, "confirm-change", &t("common:actions.confirm"), true).on_press(
                |a: &mut App| {
                    let s = &mut a.wallets.pro;
                    if let Some(change) = s.pending_change.take() {
                        s.apply_change(change);
                    }
                },
            ),
        );
    } else if let Some(scan) = &s.discovery {
        content = content.child(discovery::panel(a, tk, scan, &mut actions));
    } else if s.busy.is_some() {
        content = content.child(
            row()
                .gap(tk.r(0.6))
                .center_y()
                .key("pro-loading")
                .child(crate::ui::loading(tk.r(1.2), tk.muted_fg))
                .child(ui::label(tk, &t("connections:pro.checking"))),
        );
    } else if let Some(job) = &s.usb {
        content = content.child(job.status(a, tk));
        actions.push(
            choice(tk, "cancel-usb", &t("common:actions.cancel"), false).on_press(cancel_usb),
        );
    } else if let Some(v) = &s.review {
        if s.parent.is_none() {
            content = content.child(field(tk, "name", &s.name, |a| &mut a.wallets.pro.name));
        }
        // Permanent for the book, so it comes before the addresses.
        if let Some(p) = &s.proposal {
            content = content.child(network::notice(tk, p));
        }
        content = content.child(verification::panel(a, tk, layout, v));
        actions
            .push(choice(tk, "back", &t("connections:draft.edit"), false).on_press(back_to_keys));
        let enabled = !s.simulation && !s.name.text.trim().is_empty() && s.comparison.ready(v);
        let create_button = button(
            tk,
            "pro-create",
            Variant::Default,
            Size::Sm,
            Some(&I::PLUS),
            &t(if s.parent.is_some() {
                "connections:accounts.add"
            } else {
                "connections:pro.create"
            }),
            enabled,
        );
        actions.push(if enabled {
            create_button.on_press(create)
        } else {
            create_button
        });
    } else {
        if !s.slots.is_empty() {
            let mut fields = Vec::new();
            if s.adding {
                signer_panel(a, tk, s, layout, &mut fields, &mut actions);
            } else {
                actions.push(
                    choice(tk, "back", &t("connections:add.back"), false).on_press(back_to_catalog),
                );
                parent_panel(tk, s, &mut fields, &mut actions);
            }
            // Keep the signer tabs mounted but give each signer's controls independent focus and edit state.
            let slot = &s.slots[s.index];
            let stage = match slot.source {
                _ if !s.adding => "parent",
                _ if s.scan.is_some() => "scan",
                _ if slot.summary.is_some() => "summary",
                Source::Choose => "choose",
                Source::Airgap => "file",
                Source::Public => "paste",
                Source::Connected if slot.key.text.is_empty() => "read",
                Source::Connected => "account",
            };
            let editor = col()
                .key(format!("pro-editor-{}-{}-{stage}", s.script.id(), s.index))
                .w_full()
                .min_w(0.)
                .gap(tk.r(if roomy { 1.35 } else { 1. }))
                .children(fields.into_iter().map(|field| {
                    let mut wrapper = row().w_full();
                    if let Some(key) = field.key_ref() {
                        wrapper = wrapper.key(format!("row-{key}"));
                    }
                    wrapper.child(field.w_full())
                }));
            if s.scan.is_some() {
                content = content.child(editor);
            } else {
                content = content.child(policy_panel(tk, s, cx, layout, layer).key("pro-policy"));
                if !s.adding || s.slots.len() == 1 {
                    content = content.child(workspace::divider(tk).key("pro-divider"));
                }
                content = content.child(roster::with_editor(tk, s, editor, roomy));
                if slot.summary.is_none() && matches!(slot.source, Source::Public | Source::Airgap)
                {
                    content = content.child(ui::helper(tk, &t("connections:pro.help")));
                }
            }
        }
    }
    let steps = [
        ("connections:pro.keys", &I::KEY_ROUND),
        ("connections:walletTask.review", &I::SHIELD_CHECK),
    ];
    let page = workspace::Page {
        key,
        title,
        nav: None,
        wallet: None,
        network: &s.network,
        script: None,
        steps: if s.slots.is_empty() { &[] } else { &steps },
        step,
        content,
        actions,
        close,
    }
    .render_with_preview(tk, layout, None);
    // Keep the footer in place as the user switches between signer tabs.
    // The dialog host caps the height and the body scrolls in short windows.
    if in_dialog(a) && s.adding && s.slots.len() > 1 && step == 0 && s.pending_change.is_none() {
        page.h(tk.r(41.))
    } else {
        page
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn bitbox_setup() -> App {
        let mut a = crate::app::tests::quiet_app();
        a.onboarding.identity = Some(Default::default());
        a.locked = false;
        a.navigate("/connections");
        hardware::show(&mut a, Some("bitbox"));
        from_catalog(&mut a, "bitbox", Method::Usb(usb::Device::BitBox));
        assert!(in_dialog(&a));
        a
    }

    fn reply(a: &mut App, wanted: &str, result: Result<Value, &str>) {
        use crate::app::tests::{answer, answer_error, drop_answers};
        let (id, kind) = a
            .pending
            .iter()
            .find(|(_, (tag, _, _))| *tag == wanted)
            .map(|(id, (_, kind, _))| (id.clone(), kind.clone()))
            .unwrap_or_else(|| panic!("no pending {wanted}"));
        drop_answers(a);
        match result {
            Ok(data) => answer(a, &id, &kind, data),
            Err(code) => answer_error(a, &id, json!({"code":code,"message":"Failed"})),
        }
        a.pump();
    }
    fn network_answer(a: &mut App, result: Result<Value, &str>) {
        reply(a, network::LOOKUP, result);
    }
    fn plan(network: &str, id: &str, undeclared: &[&str]) -> Value {
        json!({"can_apply":true,"environment":network,"declared_wallet_ids":undeclared,"plan_id":id})
    }
    fn sent(a: &App, kind: &str) -> Vec<Value> {
        a.sent
            .iter()
            .filter(|(k, _)| k == kind)
            .map(|(_, v)| v.clone())
            .collect()
    }

    #[test]
    fn public_keys_in_the_unbound_demo_offer_a_way_out_before_key_entry() {
        let size = (1280., 800.);
        let spec = rune::AppSpec::new(
            "demo-setup",
            size,
            crate::app::tests::quiet_app,
            crate::view,
        );
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.update(|a, _| {
            a.locked = false;
            a.onboarding.identity = Some(crate::onboarding::model::Identity {
                name: "Demo".into(),
                ..Default::default()
            });
            a.demo.active = Some(crate::demo::Session {
                example: crate::demo::Example::Business,
                data_root: Default::default(),
                state_root: Default::default(),
                env: vec![],
                providers_lost: false,
            });
            a.navigate("/connections");
            super::super::add::open(a, None);
        });
        rt.frame(1. / 60.);
        rt.click("add-method-keys");
        rt.update(|a, _| network_answer(a, Err("book_network_unbound")));
        rt.frame(1. / 60.);
        assert!(rt.find("pro-leave-demo").is_some());
        assert!(rt.find("pro-network-settings").is_none());
        assert!(rt.state.wallets.pro.slots.is_empty());
        rt.click("pro-back");
        assert!(rt.state.ov.add_open && rt.state.demo.active.is_some());
        assert!(rt.state.sent.iter().all(|(k, _)| k != "ui.networks.bind"));
    }

    #[test]
    fn an_unbound_book_uses_its_recorded_network_and_binds_only_on_create() {
        let mut a = bitbox_setup();
        network_answer(&mut a, Err("book_network_unbound"));
        reply(
            &mut a,
            network::INVENTORY,
            Ok(json!({"environments":["main"],"wallets":[
                {"wallet_id":"known","requires_declaration":false},
                {"wallet_id":"cash","requires_declaration":true}]})),
        );
        let recipe = sent(&a, "ui.networks.plan").pop().unwrap();
        assert_eq!(recipe["environment"], "main");
        assert_eq!(recipe["declared_wallet_ids"], json!(["cash"]));
        reply(&mut a, network::PLAN, Ok(plan("main", "p1", &["cash"])));
        let s = &mut a.wallets.pro;
        assert_eq!((s.network.as_str(), s.network_issue), ("main", None));
        assert_eq!(s.slots[0].model, Some(usb::Device::BitBox));
        assert!(sent(&a, "ui.networks.bind").is_empty());

        let s = &mut a.wallets.pro;
        s.name = TextEdit::new("Savings");
        s.setup = json!({"action":"preview"});
        s.review = Some(json!({"material":"m","receive":"a","change":"b"}));
        create(&mut a);
        // The book changed after the plan: nothing is bound or created, the
        // entered wallet stays and the renewed plan waits for another press.
        reply(&mut a, network::BIND, Err("stale_context"));
        assert!(a.wallets.pro.error.is_some());
        reply(
            &mut a,
            network::INVENTORY,
            Ok(json!({"environments":["main"],"wallets":[]})),
        );
        reply(&mut a, network::PLAN, Ok(plan("main", "p2", &[])));
        assert!(a.wallets.pro.review.is_some() && a.wallets.pro.busy.is_none());
        assert!(sent(&a, CONFIG).iter().all(|v| v["action"] != "create"));

        create(&mut a);
        let bind = sent(&a, "ui.networks.bind").pop().unwrap();
        assert_eq!(bind["plan_id"], "p2");
        reply(&mut a, network::BIND, Ok(json!({"state":"bound"})));
        assert!(a.wallets.pro.proposal.is_none());
        let create = sent(&a, CONFIG).pop().unwrap();
        assert_eq!(
            (&create["action"], &create["label"]),
            (&json!("create"), &json!("Savings"))
        );
    }

    #[test]
    fn records_that_disagree_still_go_to_settings() {
        let mut a = bitbox_setup();
        network_answer(&mut a, Err("book_network_unbound"));
        reply(
            &mut a,
            network::INVENTORY,
            Ok(json!({"environments":["main","signet"],"wallets":[]})),
        );
        assert_eq!(a.wallets.pro.network_issue, Some(NetworkIssue::Unbound));
        assert!(a.wallets.pro.slots.is_empty() && a.wallets.pro.usb.is_none());
        network::open_settings(&mut a);
        assert!(!a.wallets.pro.open);
        assert_eq!(a.settings.pending_anchor.map(|p| p.0), Some("bookNetwork"));
        assert!(sent(&a, "ui.networks.plan").is_empty());
        assert!(sent(&a, "ui.networks.bind").is_empty());
    }

    #[test]
    fn setup_starts_on_the_server_the_other_wallets_use() {
        let options = json!({"backends":[
            {"name":"public","kind":"electrum","chain":"bitcoin","network":"main","is_default":true},
            {"name":"home","kind":"electrum","chain":"bitcoin","network":"main","is_default":false},
            {"name":"test","kind":"electrum","chain":"bitcoin","network":"signet","is_default":false},
            {"name":"liquid","kind":"electrum","chain":"liquid","network":"liquidv1","is_default":false}]});
        let wallet = |server: &str, chain: &str, network: &str| {
            json!({"chain":chain,"network":network,
            "deprecated":false,"backend":{"name":server}})
        };
        let start = |wallets: Value| {
            let mut a = bitbox_setup();
            // The lists may arrive after the network.
            network_answer(&mut a, Ok(json!({"network":"main"})));
            assert!(a.wallets.pro.backend.is_empty());
            // The catalog asked for the same lists. The app holds a newer
            // answer until the older one is in, so answer both.
            for (tag, data) in [
                ("wallets.add.backends", options.clone()),
                ("wallets.add.wallets", json!({"wallets":wallets})),
            ] {
                let open = |a: &App| a.pending.values().filter(|(t, _, _)| *t == tag).count();
                assert_eq!(open(&a), 2);
                for id in a
                    .pending
                    .iter()
                    .filter(|(_, (t, _, _))| *t == tag)
                    .map(|(id, _)| id.clone())
                    .collect::<Vec<_>>()
                {
                    let kind = a.pending[&id].1.clone();
                    crate::app::tests::answer(&mut a, &id, &kind, data.clone());
                }
                a.pump();
                assert_eq!(open(&a), 0);
            }
            a
        };
        assert_eq!(start(json!([])).wallets.pro.backend, "public");
        let own = json!([
            wallet("home", "bitcoin", "main"),
            wallet("liquid", "liquid", "liquidv1"),
            wallet("test", "bitcoin", "signet"),
            wallet("test", "bitcoin", "signet")
        ]);
        let mut a = start(own);
        assert_eq!(a.wallets.pro.backend, "home");
        // An explicit choice survives a later refresh of the lists.
        a.wallets.pro.backend.clear();
        a.wallets.pro.server_chosen = true;
        suggest_server(&mut a);
        assert!(a.wallets.pro.backend.is_empty());
    }

    #[cfg(feature = "tooling")]
    #[test]
    fn cancelling_a_device_read_keeps_the_form() {
        let mut a = bitbox_setup();
        network_answer(&mut a, Ok(json!({"network":"main"})));
        a.wallets.pro.signer().account = TextEdit::new("3");
        for by_key in [false, true] {
            a.wallets.pro.usb = Some(usb::Job::scene(usb::Device::BitBox, None));
            if by_key {
                escape(&mut a);
            } else {
                cancel_usb(&mut a);
            }
            let s = &a.wallets.pro;
            assert!(s.open && s.usb.is_none());
            assert!(s.error.is_none());
            assert!(s.note.as_ref().unwrap().contains("BitBox02"));
            assert_eq!(s.slots[0].account.text, "3");
        }
    }

    #[test]
    fn bitbox_failed_network_read_can_retry_without_opening_usb() {
        let mut a = bitbox_setup();
        network_answer(&mut a, Err("stale_context"));
        assert_eq!(a.wallets.pro.network_issue, Some(NetworkIssue::Unavailable));
        network::request(&mut a);
        network_answer(&mut a, Ok(json!({})));
        assert_eq!(a.wallets.pro.network_issue, Some(NetworkIssue::Unavailable));
        assert!(a.wallets.pro.slots.is_empty());
        network::request(&mut a);
        network_answer(&mut a, Ok(json!({"network":"main"})));
        let s = &a.wallets.pro;
        assert_eq!(s.network_issue, None);
        assert_eq!(s.slots[0].model, Some(usb::Device::BitBox));
        assert_eq!(s.slots[0].path.text, "m/84'/0'/0'");
        assert!(s.usb.is_none());
    }

    #[cfg(feature = "tooling")]
    #[test]
    fn simulated_devices_only_supply_the_selected_public_account_and_never_save() {
        for model in [usb::Device::BitBox, usb::Device::Trezor] {
            let mut a = crate::app::tests::quiet_app();
            a.locked = false;
            a.route = crate::app::Route("/connections".into());
            let s = &mut a.wallets.pro;
            s.open = true;
            s.generation = a.book_generation;
            s.simulation = true;
            s.network = "signet".into();
            s.catalog = Some((model.source(), Method::Usb(model)));
            s.resize(1);
            s.select(0);
            device(&mut a, model);
            assert!(a.wallets.pro.usb.is_none());
            simulate_read(&mut a);
            let s = &mut a.wallets.pro;
            assert_eq!(s.signer().name.text, model.label());
            assert!(s.signer().key.text.starts_with("tpub"));
            s.review = Some(json!({"material":"demo","receive":"a","change":"b"}));
            create(&mut a);
            assert!(a.pending.is_empty());
        }
    }

    #[test]
    fn signer_dialog_keeps_actions_in_place_and_only_requests_missing_origins() {
        for size in [(1360., 900.), (720., 620.)] {
            let mut rt = rune::App::new(rune::AppSpec::new(
                "wallet-setup-dialog",
                size,
                bitbox_setup,
                crate::view_app,
            ))
            .headless_runtime(size, rune::Env::new(true, 1.));
            rt.update(|a, _| {
                a.shell.window_w = size.0;
                a.shell.window_h = size.1;
                a.onboarding.identity = Some(crate::onboarding::model::Identity {
                    name: "Test".into(),
                    ..Default::default()
                });
                network_answer(a, Ok(json!({"network":"signet"})));
            });
            let settle = |rt: &mut rune::Runtime<App>| {
                rt.frame(1. / 60.);
                rt.settle_all();
                rt.frame(1. / 60.);
            };
            let rect = |rt: &rune::Runtime<App>, key: &str| {
                rt.elements()
                    .into_iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("missing {key}"))
                    .rect
            };
            settle(&mut rt);
            rt.click("pro-type");
            settle(&mut rt);
            // The highlighted row spans the menu, which is as wide as its field.
            let (field, row) = (rect(&rt, "pro-type"), rect(&rt, "pro-type-opt-single"));
            assert!(field[2] - row[2] < rt.state.tk().r(1.), "{field:?} {row:?}");
            rt.click("pro-type-opt-multi");
            settle(&mut rt);
            let quorum = rect(&rt, "pro-quorum");
            let kind = rect(&rt, "pro-type");
            let script = rect(&rt, "pro-script");
            assert!(script[1] >= kind[1] + kind[3]);
            assert!(quorum[0] > kind[0] + kind[2]);
            assert!((quorum[1] - kind[1]).abs() < 1.);
            assert!((rect(&rt, "pro-quorum-value")[1] - script[1]).abs() < 10.);
            assert!(
                rt.find("pro-tick-label-9").is_some() && rt.find("pro-tick-label-10").is_none()
            );
            let footer = rect(&rt, "wallet-task-actions");
            assert!(footer[1] + footer[3] <= size.1);
            rt.click("pro-advanced");
            settle(&mut rt);
            let details = rect(&rt, "pro-policy-summary");
            assert!(details[1] > rect(&rt, "pro-script")[1]);
            assert!(details[1] + details[3] <= rect(&rt, "pro-slots")[1]);
            rt.click("pro-advanced");
            settle(&mut rt);
            assert!(rt.find("pro-policy-summary").is_none());
            for key in ["pro-slot-1", "pro-manual"] {
                rt.click(key);
                settle(&mut rt);
                assert!((rect(&rt, "wallet-task-actions")[1] - footer[1]).abs() < 1.);
                if key == "pro-slot-1" {
                    let usb = rect(&rt, "pro-connected");
                    let file = rect(&rt, "pro-file");
                    let paste = rect(&rt, "pro-manual");
                    assert!(usb[1] + usb[3] <= file[1] && file[1] + file[3] <= paste[1]);
                    assert!(paste[1] + paste[3] <= footer[1]);
                    let last = rect(&rt, "pro-slot-2");
                    assert!(last[0] + last[2] < paste[0] + paste[2]);
                }
            }
            assert!(rt.find("pro-key-field").is_some());
            assert!(rt.find("pro-fingerprint-field").is_none());
            rt.update(|a, _| a.wallets.pro.signer().key = TextEdit::new("tpub"));
            settle(&mut rt);
            assert!(rt.find("pro-fingerprint-field").is_some());
            assert!(rt.find("pro-accountIndex-field").is_some());
            rt.update(|a, _| {
                let slot = a.wallets.pro.signer();
                slot.fp = TextEdit::new("12345678");
                slot.key = TextEdit::new("[abcdef01/48'/1'/0'/2']tpub");
            });
            settle(&mut rt);
            assert!(rt.find("pro-fingerprint-field").is_some());
            assert!(rt.find("pro-accountIndex-field").is_none());
        }
    }

    #[test]
    fn large_setup_keeps_signers_reachable_without_replacing_the_editor() {
        for size in [(1200., 820.), (720., 820.)] {
            let mut rt = rune::App::new(rune::AppSpec::new(
                "wallet-setup-list",
                size,
                crate::app::tests::quiet_app,
                crate::view_app,
            ))
            .headless_runtime(size, rune::Env::new(true, 1.));
            rt.update(|a, _| {
                a.shell.window_w = size.0;
                a.locked = false;
                a.route = crate::app::Route("/connections".into());
                let s = &mut a.wallets.pro;
                s.open = true;
                s.generation = a.book_generation;
                s.network = "signet".into();
                s.resize(15);
                s.k = 12;
                s.select(0);
                s.slots[14].name = TextEdit::new("Vienna");
                s.slots[14].fp = TextEdit::new("c7d82f40");
                s.slots[14].source = Source::Public;
                s.slots[14].key = TextEdit::new("demo-public-account");
            });
            for _ in 0..3 {
                rt.frame(1. / 60.);
            }
            assert!(rt.find("pro-find-field").is_some());
            let rect = |k: &str| {
                rt.elements()
                    .into_iter()
                    .find(|e| e.key.as_deref() == Some(k))
                    .unwrap()
                    .rect
            };
            let list = rect("pro-slots");
            let editor = rect("pro-connected");
            assert!(list[1] + list[3] <= editor[1]);
            assert!(rect("pro-slot-1")[0] > rect("pro-slot-0")[0]);
            for query in ["15", "VIEN", "C7D8"] {
                rt.update(|a, _| a.wallets.pro.search = TextEdit::new(query));
                rt.frame(1. / 60.);
                rt.settle_all();
                assert!(rt.find("pro-slot-14").is_some() && rt.find("pro-slot-0").is_none());
            }
            rt.click("pro-slot-14");
            rt.settle_all();
            rt.frame(1. / 60.);
            assert_eq!(rt.state.wallets.pro.index, 14);
            assert!(rt.state.wallets.pro.search.text.is_empty());
            assert!(rt.find("pro-key-field").is_some());
            let selected = rt
                .elements()
                .into_iter()
                .find(|el| el.key.as_deref() == Some("pro-slot-14"))
                .unwrap();
            assert!(selected.visible[2] >= selected.rect[2] - 1.);
            rt.click("pro-total-dot");
            rt.key(rune::KeyEvent {
                key: rune::Key::Left,
                mods: Default::default(),
            });
            rt.settle_all();
            assert_eq!(rt.state.wallets.pro.slots.len(), 15);
            rt.click("pro-cancel-change");
            rt.settle_all();
            rt.click("pro-next-key");
            rt.settle_all();
            let s = &rt.state.wallets.pro;
            assert_eq!(s.index, 0);
            assert_eq!(s.slots[14].key.text, "demo-public-account");
            assert_eq!(s.k, 12);
            assert!(s.usb.is_none() && s.review.is_none());
            rt.click("pro-total-dot");
            rt.key(rune::KeyEvent {
                key: rune::Key::Left,
                mods: Default::default(),
            });
            rt.settle_all();
            rt.click("pro-confirm-change");
            rt.settle_all();
            assert_eq!(rt.state.wallets.pro.slots.len(), 14);
        }
    }

    #[test]
    fn setup_keeps_usb_actions_together_when_fields_stack() {
        for size in [(1260., 820.), (680., 520.), (520., 620.)] {
            let mut rt = rune::App::new(rune::AppSpec::new(
                "wallet-setup",
                size,
                crate::app::tests::quiet_app,
                crate::view_app,
            ))
            .headless_runtime(size, rune::Env::new(true, 1.));
            rt.update(|a, _| {
                a.shell.window_w = size.0;
                a.locked = false;
                a.route = crate::app::Route("/connections".into());
                let s = &mut a.wallets.pro;
                s.open = true;
                s.generation = a.book_generation;
                s.network = "signet".into();
                s.catalog = Some(("trezor", Method::Usb(usb::Device::Trezor)));
                s.resize(1);
                s.select(0);
            });
            for _ in 0..3 {
                rt.frame(1. / 60.);
            }
            let els = rt.elements();
            let rect = |k: &str| {
                els.iter()
                    .find(|e| e.key.as_deref() == Some(k))
                    .unwrap_or_else(|| panic!("missing {k}"))
                    .rect
            };
            let back = rect("pro-back");
            let read = rect("pro-read-selected");
            assert_eq!(back[1], read[1]);
            assert!(back[0] + back[2] < read[0] && read[1] + read[3] <= size.1);
            let script = rect("pro-script");
            let edit = rect("pro-path-open");
            assert!(rt.find("pro-custom-path").is_none());
            assert!(rt.find("pro-slots").is_none());
            let rule = rect("pro-type");
            assert!(script[1] >= rule[1] + rule[3]);
            assert!((rule[0] - script[0]).abs() < 1.);
            assert!(edit[1] > script[1] + script[3]);
            assert!(rt.find("pro-quorum").is_none());
            if size.0 > 1000. {
                let last = rect("pro-other-method");
                let gap = read[1] - (last[1] + last[3]);
                assert!((0.0..rt.state.tk().r(3.)).contains(&gap), "gap {gap}");
                for key in [
                    "pro-type",
                    "pro-type-opt-multi",
                    "pro-slot-1",
                    "pro-manual",
                    "pro-slot-0",
                ] {
                    assert!(rt.find(key).is_some(), "missing {key}");
                    rt.click(key);
                    rt.settle_all();
                    rt.frame(1. / 60.);
                    if key == "pro-manual" {
                        assert!(rt.find("pro-other-method").is_none());
                        assert!(rt.find("pro-back").is_some());
                    }
                }
                let setup = &rt.state.wallets.pro;
                assert_eq!(setup.index, 0);
                assert!(setup.slots[1].source == Source::Public);
                assert!(rt.find("pro-read-selected").is_some());
            }
            assert!(rt.state.wallets.pro.usb.is_none());
        }
    }

    #[test]
    fn script_selection_updates_each_origin_and_invalidates_review() {
        let mut s = Setup {
            network: "signet".into(),
            ..Default::default()
        };
        for (n, script, expected) in [
            (1, Script::Pkh, "m/44'/1'/7'"),
            (1, Script::ShWpkh, "m/49'/1'/7'"),
            (1, Script::Tr, "m/86'/1'/7'"),
            (1, Script::Wpkh, "m/84'/1'/7'"),
            (3, Script::ShWsh, "m/48'/1'/7'/1'"),
            (3, Script::Sh, "m/45'"),
            (3, Script::Wsh, "m/48'/1'/7'/2'"),
        ] {
            s.resize(n);
            for slot in &mut s.slots {
                slot.key = TextEdit::new("old");
                slot.account = TextEdit::new("7");
                slot.custom = true;
            }
            s.review = Some(json!({}));
            s.switch_script(script);
            assert!(s.review.is_none());
            assert!(s.slots.iter().all(|slot| slot.key.text.is_empty()
                && !slot.custom
                && slot.path.text == expected));
            assert_eq!(account_path(&s).as_deref(), Some(expected));
        }
        s.signer().custom = true;
        s.signer().path = TextEdit::new("m/48'/1'/7'/1'");
        assert!(account_path(&s).is_none());
        s.signer().path = TextEdit::new("m/101'/1'/7'");
        assert_eq!(account_path(&s).as_deref(), Some("m/101'/1'/7'"));
    }

    #[test]
    fn adding_an_account_only_suggests_the_policy_and_an_explicit_index() {
        for (total, required, network, expected) in [
            (3, 2, "signet", "m/48'/1'/7'/2'"),
            (1, 1, "main", "m/84'/0'/7'"),
            (3, 2, "main", "m/48'/0'/7'/2'"),
            (1, 1, "regtest", "m/84'/1'/7'"),
        ] {
            let parent = Parent {
                wallet: "w".into(),
                label: "Org".into(),
                revision: "r".into(),
                total,
                required,
                index: Some(7),
                script: Script::choices(total > 1)[0],
            };
            let mut s = Setup {
                network: network.into(),
                parent: Some(parent),
                ..Default::default()
            };
            s.resize(total);
            for i in 0..total {
                s.select(i);
                assert_eq!(account_path(&s).as_deref(), Some(expected));
                let slot = s.signer();
                assert_eq!(slot.path.text, expected);
                assert!(
                    slot.name.text.is_empty()
                        && slot.key.text.is_empty()
                        && slot.fp.text.is_empty()
                );
                assert!(slot.model.is_none() && slot.source == Source::Choose);
            }
            s.shared_index = TextEdit::new("2147483648");
            assert!(!s.apply_index());
            s.shared_index = TextEdit::new("9");
            assert!(s.apply_index());
            assert!(
                s.slots.iter().all(|slot| slot.account.text == "9"
                    && slot.path.text == expected.replace("7'", "9'"))
            );
            s.signer().key = TextEdit::new("example");
            s.shared_index = TextEdit::new("0");
            assert!(!s.can_set_index());
            assert!(s.apply_index());
            assert_eq!(s.signer().account.text, "9");
            s.resize(if total == 1 { 3 } else { 1 });
            assert!(s.slots.iter().all(|slot| slot.key.text.is_empty()
                && slot.account.text.is_empty()
                && slot.path.text.is_empty()));
            assert!(account_path(&s).is_none());
            assert!(s.usb.is_none() && s.scan.is_none());
            s.parent.as_mut().unwrap().index = None;
            s.resize(total);
            assert!(account_path(&s).is_none());
        }
    }

    #[test]
    fn back_restores_the_search_without_keeping_signer_material() {
        let mut a = crate::app::tests::quiet_app();
        a.locked = false;
        super::super::add::open(&mut a, None);
        a.ov.add_search = TextEdit::new("multisig");
        from_catalog(&mut a, "descriptor", Method::Keys);
        assert!(a.wallets.pro.open);
        a.wallets.pro.busy = None;
        a.wallets.pro.resize(3);
        a.forward.push(crate::app::Route("/transactions".into()));
        a.go_forward();
        assert_eq!(a.forward.len(), 1);
        assert!(in_dialog(&a));
        a.go_back();
        assert!(a.ov.add_open);
        assert_eq!(a.ov.add_search.text, "multisig");
        assert!(!a.wallets.pro.open);
        assert!(a.wallets.pro.slots.is_empty());
    }
    #[test]
    fn selected_device_prepares_only_the_first_slot_without_starting_usb() {
        let mut s = Setup {
            catalog: Some(("trezor", Method::Usb(usb::Device::Trezor))),
            ..Default::default()
        };
        s.resize(1);
        assert_eq!(s.slots[0].model, Some(usb::Device::Trezor));
        s.resize(3);
        assert_eq!(s.slots[0].model, Some(usb::Device::Trezor));
        assert!(
            s.slots[1..]
                .iter()
                .all(|slot| slot.model.is_none() && slot.source == Source::Choose)
        );
        assert!(s.usb.is_none());
        s.catalog = Some(("foundation-passport", Method::Airgap));
        s.resize(1);
        assert!(s.slots[0].source == Source::Airgap);
        assert!(s.scan.is_none());
    }

    #[test]
    fn moving_between_signers_preserves_keys_and_clears_review() {
        let mut s = Setup {
            network: "regtest".into(),
            ..Default::default()
        };
        s.resize(3);
        s.k = 2;
        s.select(1);
        assert_eq!(s.signer().path.text, "m/48'/1'/0'/2'");
        s.signer().key = TextEdit::new("first");
        assert_eq!(s.next_empty(), Some(2));
        s.select(2);
        s.signer().key = TextEdit::new("second");
        assert_eq!(s.next_empty(), Some(0));
        s.select(0);
        s.signer().key = TextEdit::new("third");
        assert_eq!(s.next_empty(), None);
        let serial = s.serial;
        s.review = Some(json!({}));
        s.select(1);
        assert!(s.review.is_none() && s.serial != serial);
        assert_eq!(s.signer().key.text, "first");
        s.resize(1);
        assert_eq!(s.index, 0);
        assert_eq!(s.k, 1);
        assert!(s.signer().key.text.is_empty());
        assert_eq!(s.signer().path.text, "m/84'/1'/0'");
    }
    #[test]
    fn account_selection_is_hardened_and_network_bound() {
        let mut s = Setup {
            network: "main".into(),
            ..Default::default()
        };
        s.resize(1);
        s.signer().account = TextEdit::new("7");
        assert_eq!(account_path(&s).unwrap(), "m/84'/0'/7'");
        s.network = "test".into();
        s.resize(3);
        s.signer().account = TextEdit::new("2");
        assert_eq!(account_path(&s).unwrap(), "m/48'/1'/2'/2'");
        for invalid in ["2147483648", "-1", "1/2", ""] {
            s.signer().account = TextEdit::new(invalid);
            assert!(account_path(&s).is_none());
        }
    }
    #[test]
    fn only_public_fields_cross_the_boundary() {
        let key = "tpubDCdXCCt6F9BvmsPk8R6rmZLiFz6jYKcgSNEGvmV7U44XTBe46A6kHMCrRg45ZoiQ3aPCFWczELYvhq66vp2GXRLZEXaTTJ4XcZiT21Uvy92";
        let export = json!({"xfp":"12345678","bip84":{"xpub":key,"deriv":"m/84'/1'/0'","private":"hidden"},"notes":"hidden"});
        let projected = public_input(&export.to_string()).unwrap();
        assert!(!projected.contains("hidden"));
        assert!(projected.contains(key));
        assert!(public_input("xprv").is_none());
        assert!(public_input(&format!("[12345678/84'/1'/0']{key}")).is_some());
        assert!(public_input(&format!("xprv{}", &key[4..])).is_none());
    }
}

#[test]
fn legacy_script_reduces_the_quorum_and_keeps_the_selected_slot_valid() {
    let mut setup = Setup::default();
    setup.resize(16);
    setup.k = 16;
    setup.select(15);
    setup.switch_script(Script::Sh);
    assert_eq!((setup.slots.len(), setup.k, setup.index), (15, 15, 14));
    setup.resize(16);
    assert_eq!(setup.slots.len(), 15);
    setup.switch_script(Script::ShWsh);
    setup.resize(16);
    assert_eq!(setup.slots.len(), 16);
}
