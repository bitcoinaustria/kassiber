//! Native hardware and public-key setup. A slot contains public account data
//! only. The daemon builds both branches and derives the verification addresses.
pub(super) use super::signer_view as view;
mod verification;
use super::{add::hardware::Method, detail::ui, usb, workspace};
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

#[cfg(feature = "pro")]
pub(super) const SIGNERS: &str = "ui.wallets.signers";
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
    name: TextEdit,
    source: Source,
    model: Option<usb::Device>,
    key: TextEdit,
    fp: TextEdit,
    path: TextEdit,
    account: TextEdit,
}
/// A reviewed parent references account identities only. No signing material
/// or signer labels are copied from another account.
pub(super) struct Parent {
    pub wallet: String,
    pub label: String,
    pub revision: String,
    pub total: usize,
    pub required: usize,
    pub index: Option<u32>,
}
#[derive(Default)]
pub(super) struct Setup {
    parent: Option<Parent>,
    shared_index: TextEdit,
    pub open: bool,
    catalog: Option<(&'static str, Method)>,
    scan: Option<super::airgap::Scan>,
    serial: u64,
    generation: u64,
    name: TextEdit,
    network: String,
    slots: Vec<Slot>,
    k: usize,
    index: usize,
    adding: bool,
    busy: Option<Ticket>,
    usb: Option<usb::Job>,
    review: Option<Value>,
    comparison: verification::Check,
    setup: Value,
    error: Option<String>,
    backend: String,
}
impl Setup {
    fn select(&mut self, index: usize) {
        self.serial += 1;
        self.index = index;
        self.error = None;
        self.review = None;
        self.comparison = Default::default();
        self.setup = Value::Null;
        self.adding = true;
    }

    fn can_set_index(&self) -> bool {
        self.parent.is_some()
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
        }
        true
    }
    fn path_for(&self, value: &str) -> Option<String> {
        if value.is_empty() || value.len() > 10 || !value.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let index = value.parse::<u32>().ok().filter(|n| *n < 1 << 31)?;
        let coin = u8::from(self.network != "main");
        Some(if self.slots.len() == 1 {
            format!("m/84'/{coin}'/{index}'")
        } else {
            format!("m/48'/{coin}'/{index}'/2'")
        })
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
        let coin = usize::from(self.network != "main");
        if (n == 1) != (self.slots.len() == 1) {
            self.slots.clear();
        }
        let initialize = self.slots.is_empty();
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
        self.slots.resize_with(n, || Slot {
            account: TextEdit::new(suggested.map(|n| n.to_string()).unwrap_or_default()),
            path: TextEdit::new(
                suggested
                    .map(|index| {
                        if n == 1 {
                            format!("m/84'/{coin}'/{index}'")
                        } else {
                            format!("m/48'/{coin}'/{index}'/2'")
                        }
                    })
                    .unwrap_or_default(),
            ),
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
    if method == Method::Import || super::add::hardware::selected(a, id) != Some(method) {
        return;
    }
    super::add::close(a);
    a.navigate("/connections");
    open(a);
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
        super::accounts::manage(a, &parent.wallet);
        return;
    }
    let catalog = a.wallets.pro.catalog;
    let query = std::mem::take(&mut a.ov.add_search);
    close(a);
    super::add::open(a, None);
    a.ov.add_search = query;
    if let Some((id, method)) = catalog {
        a.ov.add_selected = Some(id);
        a.wallets.add.method = Some((id, method));
    }
}
fn open(a: &mut App) {
    if a.prefs.hide_sensitive() || a.locked {
        return;
    }
    close(a);
    let ticket = a.send_ticket(CONFIG, json!({"action":"network"}), "wallets.pro.network");
    a.send("ui.backends.options", Value::Null, "wallets.add.backends");
    let s = &mut a.wallets.pro;
    s.open = true;
    s.generation = a.book_generation;
    s.busy = Some(ticket);
}
pub(super) fn scene_connect(a: &mut App) {
    super::scene_route(a, "/connections");
    super::add::open(a, None);
    a.ov.add_selected = Some("coldcard");
    super::add::settle(a);
}
pub(super) fn scene_device(a: &mut App) {
    scene_connect(a);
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
fn account_path(s: &Setup) -> Option<String> {
    s.path_for(s.slots.get(s.index)?.account.text.trim())
}
fn device(a: &mut App, model: usb::Device) {
    let s = &mut a.wallets.pro;
    if a.locked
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
    s.usb = Some(usb::Job::start(model, &s.network, usb::Action::Read(path)));
}
pub(super) fn visible(a: &App) -> bool {
    let s = &a.wallets.pro;
    s.open
        && !a.locked
        && !a.prefs.hide_sensitive()
        && s.generation == a.book_generation
        && (a.route.path() == "/connections"
            || s.parent
                .as_ref()
                .is_some_and(|p| a.route.path().strip_prefix("/connections/") == Some(&p.wallet)))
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
        let (changed, bytes) = scan.poll(super::airgap::Purpose::signer(s.slots.len()));
        if let Some(raw) = bytes {
            s.scan = None;
            accept(s, String::from_utf8(raw).ok());
        }
        return changed;
    }
    let Some(job) = s.usb.as_mut() else {
        return false;
    };
    let (changed, out) = job.poll(tx);
    if let Some(result) = out {
        s.usb = None;
        if let usb::Output::Account(fp, key) = result {
            s.signer().key = TextEdit::new(key.to_string());
            s.signer().fp = TextEdit::new(fp.to_string());
        } else {
            s.error = Some(t("connections:pro.usbError"));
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
        move |a: &mut App, result, _: &mut Tx| {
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
                    super::airgap::read(&path, super::airgap::Purpose::signer(s.slots.len()))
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
            accept(s, data);
        },
    );
}
fn accept(s: &mut Setup, data: Option<String>) {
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
            && ["xpub", "tpub", "zpub", "vpub", "Zpub", "Vpub"]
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
                "xpub" | "extendedPublicKey" | "p2wsh" => public(v.as_str()?),
                "deriv" | "derivation" | "path" | "p2wsh_deriv" => path(v.as_str()?),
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
    for section in ["bip48_2", "bip84"] {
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
        let path = if embedded { "" } else { slot.path.text.trim() };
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
        rows.push(json!({"key":key,"fingerprint":fp,"path":path,"name":slot.name.text.trim()}));
    }
    let args = json!({"action":"preview","network":s.network,"required":s.k,"signers":rows});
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
    if a.locked
        || a.prefs.hide_sensitive()
        || !visible(a)
        || !s.comparison.ready(review)
        || s.generation != a.book_generation
        || s.busy.is_some()
        || s.name.text.trim().is_empty()
    {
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
    if r.error.is_some() {
        if tag == "wallets.pro.review"
            && let Some(n) = r.error_detail["details"]["slot"].as_u64()
            && (1..=s.slots.len() as u64).contains(&n)
        {
            s.select(n as usize - 1);
        }
        s.error = Some(t(match (tag, r.error_detail["code"].as_str()) {
            ("wallets.pro.network", _) => "connections:pro.unbound",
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
        "wallets.pro.network" => {
            s.network = r.data["network"].as_str().unwrap_or_default().into();
            if let Some(parent) = &s.parent {
                let (total, required) = (parent.total, parent.required);
                s.resize(total);
                s.k = required.clamp(1, total);
            } else if matches!(s.catalog, Some((_, Method::Keys))) {
                s.resize(3);
                s.k = 2;
            } else {
                s.resize(1);
            }
        }
        "wallets.pro.review"
            if r.data["network"] == s.network && r.data["material"].is_string() =>
        {
            s.review = Some(r.data.clone())
        }
        "wallets.pro.create" => {
            let nested = s.parent.is_some();
            close(a);
            a.refresh_reads();
            if nested && let Some(id) = r.data["wallet"].as_str() {
                a.wallets.accounts = Default::default();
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
fn field(tk: &Tk, id: &str, value: &TextEdit, edit: ui::EditFn) -> El {
    let label = t(&format!("connections:pro.{id}"));
    ui::group(
        tk,
        vec![
            ui::label(tk, &label),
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
fn counter(tk: &Tk, threshold: bool, value: usize, max: usize) -> El {
    let k = if threshold { "required" } else { "total" };
    let min = if threshold { 1 } else { 2 };
    let mut line = row()
        .center_y()
        .gap(tk.r(0.5))
        .child(ui::label(tk, &t(&format!("connections:pro.{k}"))));
    for (delta, label) in [(-1, "−"), (1, "+")] {
        if delta > 0 {
            line = line.child(ui::label(tk, &value.to_string()));
        }
        let n = value.saturating_add_signed(delta);
        let mut b = button(
            tk,
            format!("pro-{k}-{label}"),
            Variant::Outline,
            Size::Xs,
            None,
            label,
            (min..=max).contains(&n),
        );
        if (min..=max).contains(&n) {
            b = b.on_press(move |a: &mut App| {
                let s = &mut a.wallets.pro;
                if threshold {
                    s.k = n
                } else {
                    s.resize(n);
                }
            });
        }
        line = line.child(b);
    }
    line
}

pub(super) fn scene_usb(a: &mut App) {
    scene_keys(a);
    if a.wallets.pro.adding {
        a.wallets.pro.signer().source = Source::Connected;
    }
}

fn policy_panel(tk: &Tk, s: &Setup, items: &mut Vec<El>, actions: &mut Vec<El>) -> El {
    let n = s.slots.len();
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
    } else {
        items.push(field(tk, "name", &s.name, |a| &mut a.wallets.pro.name));
    }
    let mut types = row().w_full().gap(tk.r(0.75));
    for (multi, key, icon, script) in [
        (false, "single", &I::KEY_ROUND, "BIP84 · P2WPKH"),
        (true, "multi", &I::SHIELD, "BIP48 · P2WSH"),
    ] {
        types = types.child(
            view::tile(
                tk,
                &format!("pro-{key}"),
                icon,
                &t(&format!("connections:pro.{key}")),
                script,
                multi == (n > 1),
            )
            .w(0.0)
            .on_press(move |a: &mut App| {
                let s = &mut a.wallets.pro;
                if multi != (s.slots.len() > 1) {
                    s.resize(if multi { 3 } else { 1 });
                    s.k = if multi { 2 } else { 1 };
                }
            }),
        );
    }
    items.push(types);
    let mut policy = col()
        .w_full()
        .gap(tk.r(0.9))
        .padding(tk.r(1.0))
        .fill(tk.muted.alpha(0.52))
        .radius(tk.r(0.7));
    if n > 1 {
        policy = policy.child(
            row()
                .w_full()
                .justify_between()
                .gap(tk.r(0.7))
                .flex_wrap()
                .child(counter(tk, true, s.k, n))
                .child(counter(tk, false, n, 15)),
        );
    }
    let mut keys = row().gap(tk.r(0.35)).center_y().flex_wrap().grow(1.).w(0.);
    for i in 0..n {
        let d = if n > 8 { 1.38 } else { 2.1 };
        keys = keys.child(
            row()
                .size(tk.r(d), tk.r(d))
                .center()
                .radius(tk.r(0.45))
                .fill(tk.card)
                .border(1.0, if i < s.k { tk.chart_btc } else { tk.border })
                .child(ic(
                    &I::KEY_ROUND,
                    tk.r(d * 0.52),
                    if i < s.k { tk.fg } else { tk.muted_fg },
                )),
        );
    }
    let summary = if n == 1 {
        t("connections:pro.oneKey")
    } else {
        tr(
            "connections:pro.threshold",
            &[("k", &s.k.to_string()), ("n", &n.to_string())],
        )
    };
    policy = policy
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(keys)
                .child(
                    text(format!("{} / {n}", s.k))
                        .font(tk.tsm(550.).mono())
                        .color(tk.muted_fg),
                ),
        )
        .child(
            text(summary)
                .font(tk.tsm(500.0))
                .color(tk.fg)
                .wrap()
                .w_full(),
        );
    if s.slots.iter().all(|slot| slot.key.text.trim().is_empty())
        && let Some(path) = s.path_for(s.shared_index.text.trim())
    {
        policy = policy.child(workspace::divider(tk)).child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .flex_wrap()
                .gap(tk.r(0.55))
                .child(
                    text(t("connections:pro.path"))
                        .font(tk.txs(450.))
                        .color(tk.muted_fg),
                )
                .child(text(path).font(tk.tsm(500.).mono()).color(tk.fg)),
        );
    }
    if s.slots.iter().any(|slot| !slot.key.text.trim().is_empty()) {
        items.push(ui::helper(tk, &t("connections:pro.resize")));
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
    policy
}

fn change_source(s: &mut Setup, source: Source) {
    s.serial += 1;
    s.error = None;
    s.scan = None;
    s.signer().model = None;
    s.signer().source = source;
}

fn key_list(tk: &Tk, s: &Setup) -> El {
    let n = s.slots.len();
    let count = s
        .slots
        .iter()
        .filter(|slot| !slot.key.text.trim().is_empty())
        .count();
    let mut list = col().w_full().gap(tk.r(0.35)).child(
        row()
            .w_full()
            .center_y()
            .justify_between()
            .pb(tk.r(0.55))
            .child(ui::label(tk, &t("connections:pro.keys")))
            .child(view::meter(tk, count, n)),
    );
    for (i, slot) in s.slots.iter().enumerate() {
        let name = match slot.name.text.trim() {
            "" => tr("connections:pro.signer", &[("n", &(i + 1).to_string())]),
            name => name.to_owned(),
        };
        let empty = slot.key.text.trim().is_empty();
        let fingerprint = if empty {
            t("connections:walletTask.noKey")
        } else if slot.fp.text.is_empty() {
            t("connections:pro.entered")
        } else {
            slot.fp.text.clone()
        };
        let active = s.index == i;
        let mut item = row()
            .key(format!("pro-slot-{i}"))
            .w_full()
            .gap(tk.r(0.55))
            .center_y()
            .padding(tk.r(0.72))
            .radius(tk.r(0.65))
            .fill(if active {
                tk.card
            } else {
                rune::Color::TRANSPARENT
            })
            .border(
                1.,
                if active {
                    tk.border
                } else {
                    rune::Color::TRANSPARENT
                },
            )
            .child(view::avatar(tk, "", &name, false))
            .child(
                col()
                    .grow(1.)
                    .w(0.)
                    .gap(tk.r(0.1))
                    .child(
                        text(name.clone())
                            .font(tk.tsm(550.))
                            .color(tk.fg)
                            .wrap_anywhere()
                            .w_full(),
                    )
                    .child(
                        text(fingerprint.clone())
                            .font(tk.txs(450.))
                            .color(tk.muted_fg)
                            .wrap_anywhere()
                            .w_full(),
                    ),
            );
        if active {
            item = item.child(ic(&I::PENCIL, tk.r(0.95), tk.warn.text));
        } else {
            item = item
                .role("button")
                .focusable(true)
                .hover(tk.accent)
                .label(format!("{name} · {fingerprint}"))
                .child(ic(&I::CHEVRON_RIGHT, tk.r(1.), tk.muted_fg))
                .on_press(move |a: &mut App| {
                    let s = &mut a.wallets.pro;
                    s.scan = None;
                    s.select(i);
                });
        }
        list = list.child(item);
    }
    list
}

fn back_to_keys(a: &mut App) {
    let s = &mut a.wallets.pro;
    s.select(s.index);
    if let Some(i) = s.next_empty() {
        s.select(i);
    }
}

fn signer_back(a: &mut App) {
    let s = &mut a.wallets.pro;
    let slot = &s.slots[s.index];
    let direct = s.index == 0
        && (slot.model.is_some()
            || (slot.source == Source::Airgap && matches!(s.catalog, Some((_, Method::Airgap)))));
    if s.scan.take().is_some() {
        s.error = None;
    } else if !direct && slot.source != Source::Choose && slot.key.text.trim().is_empty() {
        change_source(s, Source::Choose);
    } else {
        s.select(s.index);
        s.adding = false;
    }
}

fn signer_panel(a: &App, tk: &Tk, s: &Setup, items: &mut Vec<El>, actions: &mut Vec<El>) {
    let n = s.slots.len();
    let slot = &s.slots[s.index];
    items.push(field(tk, "signerName", &slot.name, |a| {
        &mut a.wallets.pro.signer().name
    }));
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
    if n > 1
        && slot.key.text.trim().is_empty()
        && matches!(slot.source, Source::Choose | Source::Airgap)
    {
        items.push(
            view::tile(
                tk,
                "pro-bsms-key",
                &I::FILE_CHECK,
                &t("connections:draft.bsmsKey"),
                &t("connections:draft.bsmsKeyHint"),
                false,
            )
            .on_press(pick_bsms),
        );
    }
    match slot.source {
        Source::Choose => {
            items.push(
                view::tile(
                    tk,
                    "pro-connected",
                    &I::CABLE,
                    &t("connections:pro.connected"),
                    &t("connections:pro.usb"),
                    false,
                )
                .on_press(|a: &mut App| change_source(&mut a.wallets.pro, Source::Connected)),
            );
            items.push(
                view::tile(
                    tk,
                    "pro-file",
                    &I::FILE_INPUT,
                    &t("connections:pro.airgap"),
                    &t("connections:pro.fileHelp"),
                    false,
                )
                .on_press(|a: &mut App| change_source(&mut a.wallets.pro, Source::Airgap)),
            );
            items.push(
                view::tile(
                    tk,
                    "pro-manual",
                    &I::CLIPBOARD_COPY,
                    &t("connections:pro.paste"),
                    &t("connections:pro.hint"),
                    false,
                )
                .on_press(|a: &mut App| change_source(&mut a.wallets.pro, Source::Public)),
            );
        }
        Source::Airgap => {
            items.push(
                view::tile(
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
                }),
            );
            items.push(
                view::tile(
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
                .on_press(pick),
            );
            items.push(ui::helper(tk, &t("connections:pro.airHelp")));
        }
        Source::Connected if slot.key.text.is_empty() => {
            let path = account_path(s).unwrap_or_else(|| "—".into());
            let index = field(tk, "accountIndex", &slot.account, |a| {
                &mut a.wallets.pro.signer().account
            })
            .w(tk.r(8.));
            let path_field = ui::group(
                tk,
                vec![
                    ui::label(tk, &t("connections:pro.path")),
                    row().min_h(tk.r(2.25)).center_y().child(
                        text(path)
                            .font(tk.tsm(500.).mono())
                            .color(tk.fg)
                            .wrap_anywhere(),
                    ),
                ],
            )
            .grow(1.)
            .min_w(0.);
            items.push(row().w_full().gap(tk.r(1.2)).child(index).child(path_field));
            items.push(ui::helper(tk, &t("connections:pro.instruction")));
            if let Some(model) = slot.model {
                actions.push(
                    button(
                        tk,
                        "pro-read-selected",
                        Variant::Default,
                        Size::Sm,
                        Some(&I::CABLE),
                        &t("connections:pro.usb"),
                        true,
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
        _ if slot.key.text.trim().starts_with("BSMS ")
            && public_input(&slot.key.text).is_some() =>
        {
            let origin = slot
                .key
                .text
                .lines()
                .nth(2)
                .and_then(|line| line.split_once(']'))
                .map(|(origin, _)| origin.trim_start_matches('['))
                .unwrap_or_default();
            items.push(
                ui::card(tk)
                    .padding(tk.r(1.))
                    .gap(tk.r(0.65))
                    .child(
                        row()
                            .w_full()
                            .center_y()
                            .gap(tk.r(0.5))
                            .child(ic(&I::FILE_CHECK, tk.r(1.15), tk.chart_btc))
                            .child(workspace::heading(tk, "BSMS 1.0").w(0.).grow(1.)),
                    )
                    .child(
                        text(origin.to_owned())
                            .font(tk.tsm(500.).mono())
                            .color(tk.fg)
                            .wrap_anywhere()
                            .w_full(),
                    )
                    .child(ui::helper(tk, &t("connections:draft.bsmsPending"))),
            );
        }
        _ => {
            let label = t("connections:pro.xpub");
            if slot.source == Source::Connected {
                items.push(ui::detail_row(
                    tk,
                    &t("connections:pro.fingerprint"),
                    &slot.fp.text,
                    ui::Val::Id,
                    None,
                ));
                items.push(ui::detail_row(
                    tk,
                    &t("connections:pro.path"),
                    &slot.path.text,
                    ui::Val::Id,
                    None,
                ));
                items.push(ui::group(
                    tk,
                    vec![
                        ui::label(tk, &label),
                        text(slot.key.text.clone())
                            .font(tk.txs(400.0).mono())
                            .color(tk.fg)
                            .wrap_anywhere()
                            .w_full(),
                    ],
                ));
            } else {
                items.push(ui::group(
                    tk,
                    vec![
                        ui::label(tk, &label),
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
                ));
                if slot.key.text.trim().starts_with(['[', '{'])
                    || slot.key.text.trim().starts_with("BSMS ")
                {
                    items.push(ui::helper(tk, &t("connections:pro.embedded")));
                } else {
                    items.push(
                        row()
                            .w_full()
                            .gap(tk.r(0.75))
                            .child(
                                field(tk, "path", &slot.path, |a| &mut a.wallets.pro.signer().path)
                                    .grow(1.0)
                                    .min_w(0.0),
                            )
                            .child(
                                field(tk, "fingerprint", &slot.fp, |a| {
                                    &mut a.wallets.pro.signer().fp
                                })
                                .grow(1.0)
                                .min_w(0.0),
                            ),
                    );
                    items.push(ui::helper(tk, &t("connections:pro.origin")));
                }
            }
        }
    }
    if slot.key.text.trim().is_empty() && slot.source != Source::Choose && s.scan.is_none() {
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
                choice(tk, "next-key", &t("connections:walletTask.nextKey"), true)
                    .on_press(move |a: &mut App| a.wallets.pro.select(index)),
            );
        } else {
            actions.push(choice(tk, "review", &t("connections:pro.review"), true).on_press(review));
        }
    }
}
pub(super) fn escape(a: &mut App) {
    let s = &a.wallets.pro;
    if s.busy.is_some() || s.usb.is_some() {
        close(a);
    } else if s.slots.is_empty() || !s.adding {
        back_to_catalog(a);
    } else if s.review.is_some() {
        back_to_keys(a);
    } else {
        signer_back(a);
    }
}

pub(super) fn page(a: &App, tk: &Tk, layout: workspace::Layout) -> El {
    let s = &a.wallets.pro;
    let (step, key, title) = if s.review.is_some() {
        (2, "pro-wallet-review", t("connections:pro.check"))
    } else if s.adding {
        let mut label = tr(
            "connections:pro.signer",
            &[("n", &(s.index + 1).to_string())],
        );
        if let Some(model) = s.slots[s.index].model {
            label = format!("{label} · {}", model.label());
        }
        (1, "pro-wallet-keys", label)
    } else {
        (
            0,
            "pro-wallet",
            t(if s.parent.is_some() {
                "connections:accounts.add"
            } else {
                "connections:pro.title"
            }),
        )
    };
    let mut content = col().w_full().gap(tk.r(1.));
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
    if let Some(error) = &s.error {
        content = content.child(crate::ui::error_line(tk, error));
    }
    if s.busy.is_some() {
        content = content.child(
            row()
                .gap(tk.r(0.6))
                .center_y()
                .child(crate::ui::loading(tk.r(1.2), tk.muted_fg))
                .child(ui::label(tk, &t("connections:pro.checking"))),
        );
    } else if let Some(job) = &s.usb {
        content = content.child(job.status(tk));
    } else if let Some(v) = &s.review {
        content = content.child(verification::panel(a, tk, layout, v));
        actions
            .push(choice(tk, "back", &t("connections:draft.edit"), false).on_press(back_to_keys));
        let enabled = s.comparison.ready(v);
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
        if step == 0 {
            actions.push(
                choice(tk, "back", &t("connections:add.back"), false).on_press(back_to_catalog),
            );
        }
        if !s.slots.is_empty() {
            let mut fields = Vec::new();
            let side = if s.adding {
                signer_panel(a, tk, s, &mut fields, &mut actions);
                let mut notes = col().w_full().gap(tk.r(0.85));
                if s.slots.len() > 1 {
                    notes = notes.child(key_list(tk, s));
                }
                notes.child(ui::helper(tk, &t("connections:pro.help")))
            } else {
                policy_panel(tk, s, &mut fields, &mut actions)
            };
            content = content.child(layout.columns(
                tk,
                col().w_full().gap(tk.r(1.05)).children(fields),
                side,
            ));
        }
    }
    let wallet = if s.name.text.trim().is_empty() {
        t("connections:dashboard.addWallet")
    } else {
        s.name.text.trim().to_owned()
    };
    workspace::Page {
        key,
        title,
        wallet: &wallet,
        network: &s.network,
        steps: &[
            ("connections:pro.title", &I::WALLET),
            ("connections:pro.keys", &I::KEY_ROUND),
            ("connections:walletTask.review", &I::SHIELD_CHECK),
        ],
        step,
        content,
        actions,
        close,
    }
    .render(tk, layout)
}
#[cfg(test)]
mod tests {
    use super::*;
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
        a.wallets.add.method = Some(("descriptor", Method::Keys));
        from_catalog(&mut a, "descriptor", Method::Keys);
        assert!(a.wallets.pro.open);
        a.wallets.pro.resize(3);
        back_to_catalog(&mut a);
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
