//! Optional, account-scoped observations kept beside desktop preferences.
//! Only typed observations cross the persistence boundary. No raw replies,
//! file paths, signatures, addresses, fingerprints or free-form notes.
use super::{signers, ui};
use crate::{
    app::{App, ToastTone},
    i18n::t,
    persist::file,
    theme::Tk,
    ui::button::{Size, Variant, button},
};
use rune::{El, col, row, text};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[path = "../../../../wallets/src/draft/policy_snapshot.rs"]
#[rustfmt::skip]
mod policy_snapshot;
use policy_snapshot::WalletPolicySnapshot;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) enum Format {
    Descriptor,
    Combined,
    Branches,
    Core,
    Specter,
    Electrum,
    Caravan,
    Multisig,
    Diy,
    Bsms,
    Account,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) enum Channel {
    File,
    ClipboardRequested,
    Qr,
    Bbqr,
    Ur,
    CryptoOutput,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
enum Check {
    #[serde(rename = "Bip137Signer")]
    Signer {
        key: String,
        usb: bool,
    },
    Address {
        branch: u8,
        index: u32,
        device: bool,
    },
    Export {
        format: Format,
        channel: Channel,
    },
    Changed {
        previous: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Event {
    utc: u64,
    policy: String,
    version: u32,
    check: Check,
}

#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Metadata {
    device: u8,
    role: u8,
    label: u8,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Log {
    schema: u8,
    account: String,
    policy: String,
    version: u32,
    exports: bool,
    metadata: BTreeMap<String, Metadata>,
    events: Vec<Event>,
}

fn id(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

pub(super) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Log {
    fn new(account: &str, policy: &str) -> Self {
        Self {
            schema: 1,
            account: account.into(),
            policy: policy.into(),
            version: 1,
            exports: false,
            metadata: BTreeMap::new(),
            events: vec![],
        }
    }
    fn valid(&self, account: &str) -> bool {
        self.schema == 1
            && self.account == account
            && id(account)
            && id(&self.policy)
            && self.metadata.iter().all(|(key, m)| id(key) && m.valid())
            && self.version > 0
            && self.events.iter().all(|e| {
                id(&e.policy)
                    && e.utc < 253402300800
                    && (1..=self.version).contains(&e.version)
                    && match &e.check {
                        Check::Signer { key, .. } => id(key),
                        Check::Address { branch, index, .. } => *branch <= 1 && *index < 1 << 31,
                        Check::Changed { previous } => id(previous),
                        Check::Export { .. } => true,
                    }
            })
    }
    fn observe(&mut self, policy: &str, utc: u64) -> Result<(), ()> {
        if self.policy != policy {
            self.version = self.version.checked_add(1).ok_or(())?;
            let previous = std::mem::replace(&mut self.policy, policy.to_owned());
            self.push(Check::Changed { previous }, utc);
        }
        Ok(())
    }
    fn push(&mut self, check: Check, utc: u64) {
        self.events.push(Event {
            utc,
            policy: self.policy.clone(),
            version: self.version,
            check,
        });
    }
    fn read(path: &Path, account: &str) -> Result<Option<Self>, ()> {
        match std::fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Ok(m) if m.is_file() => {
                let v: Self =
                    serde_json::from_value(file::read(path).ok_or(())?).map_err(|_| ())?;
                if !v.valid(account) {
                    return Err(());
                }
                Ok(Some(v))
            }
            _ => Err(()),
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    account: String,
    policy: String,
    log: Option<Log>,
    failed: bool,
    expanded: bool,
    confirm: bool,
    page: usize,
    #[cfg(test)]
    fixture: Option<PathBuf>,
}

impl State {
    fn path(&self, account: &str) -> Option<PathBuf> {
        #[cfg(test)]
        if let Some(dir) = &self.fixture {
            return Some(dir.join(account));
        }
        if !id(account) {
            return None;
        }
        crate::persist::wallet_history_path(account)
    }

    pub(super) fn load(&mut self, account: &str, policy: &str) {
        if !id(policy) || !id(account) {
            *self = Self::default();
            return;
        }
        let same = self.account == account && self.policy == policy;
        let result = self
            .path(account)
            .ok_or(())
            .and_then(|p| Log::read(&p, account));
        *self = Self {
            account: account.into(),
            policy: policy.into(),
            failed: result.is_err(),
            log: result.ok().flatten(),
            expanded: same && self.expanded,
            #[cfg(test)]
            fixture: self.fixture.clone(),
            ..Self::default()
        };
        // Once the user has saved a check, retain observed policy transitions
        // even across A → B → A. Merely viewing an untracked account never writes.
        if self.log.as_ref().is_some_and(|l| {
            l.policy != policy
                && (l.exports
                    || l.events
                        .iter()
                        .any(|e| matches!(e.check, Check::Signer { .. } | Check::Address { .. })))
        }) && self.change(|_| {}).is_err()
        {
            self.failed = true;
        }
    }

    pub(super) fn bind(&mut self, v: &Value) {
        if let (Some(a), Some(p)) = (v["account_id"].as_str(), v["policy_id"].as_str()) {
            self.load(a, p);
        } else {
            *self = Self::default();
        }
    }

    fn change(&mut self, edit: impl FnOnce(&mut Log)) -> Result<(), ()> {
        let p = self.path(&self.account).ok_or(())?;
        self.commit(&p, edit)
    }

    // Serialize compare-and-replace across desktop windows. The lock has
    // no account identifier or contents and is only opened for opted-in history.
    fn lock(p: &Path) -> Result<std::fs::File, ()> {
        let dir = p.parent().ok_or(())?;
        std::fs::create_dir_all(dir).map_err(|_| ())?;
        let mut opts = std::fs::OpenOptions::new();
        opts.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let lock = opts.open(dir.join(".wallet-checks.lock")).map_err(|_| ())?;
        lock.try_lock().map_err(|_| ())?;
        Ok(lock)
    }

    fn commit(&mut self, p: &Path, edit: impl FnOnce(&mut Log)) -> Result<(), ()> {
        if self.failed || !id(&self.policy) || !id(&self.account) {
            return Err(());
        }
        let _lock = Self::lock(p)?;
        // Never replace an unreadable history or a different window's update.
        if Log::read(p, &self.account)? != self.log {
            return Err(());
        }
        let mut next = self
            .log
            .clone()
            .unwrap_or_else(|| Log::new(&self.account, &self.policy));
        next.observe(&self.policy, now())?;
        edit(&mut next);
        if !next.valid(&self.account) {
            return Err(());
        }
        let doc = serde_json::to_value(&next).map_err(|_| ())?;
        if serde_json::to_vec_pretty(&doc).map_err(|_| ())?.len() >= file::MAX_BYTES as usize {
            return Err(());
        }
        file::write(p, &doc).map_err(|_| ())?;
        self.log = Some(next);
        self.page = 0;
        self.confirm = false;
        Ok(())
    }

    fn current(&self, e: &Event, snapshot: &WalletPolicySnapshot) -> bool {
        let key = match &e.check {
            Check::Signer { key, .. } => Some(key.as_str()),
            _ => None,
        };
        self.log
            .as_ref()
            .is_some_and(|l| l.version == e.version && snapshot.applies(&l.account, &e.policy, key))
    }

    #[cfg(feature = "pro")]
    fn matches_address(&self, v: &Value) -> bool {
        !self.failed
            && !self.account.is_empty()
            && v["account_id"] == self.account
            && v["policy_id"] == self.policy
    }
}

fn failed(a: &mut App) {
    a.toast(
        ToastTone::Warning,
        &t("connections:localChecks.failed"),
        None,
        None,
    );
}

pub(super) fn export(a: &mut App, format: Format, channel: Channel) {
    if !signers::visible(a) {
        return;
    }
    let d = &a.wallets.detail;
    if format == Format::Descriptor {
        if !d.output.as_ref().is_some_and(|o| {
            o.binding.as_ref().is_some_and(|(account, policy)| {
                account == &d.local.account && policy == &d.local.policy
            })
        }) {
            return;
        }
    } else if bound(a).is_none() {
        return;
    }
    let s = &mut a.wallets.detail.local;
    if s.log.as_ref().is_some_and(|l| l.exports)
        && s.change(|l| l.push(Check::Export { format, channel }, now()))
            .is_err()
    {
        failed(a);
    }
}

fn snapshot(data: &Value) -> Option<WalletPolicySnapshot> {
    let v = &data["identity"];
    let keys = v["keys"].as_object()?;
    let names = data["names"].as_object()?;
    let policy = v["policy"].as_str()?;
    let account = v["account"].as_str()?;
    if !id(account)
        || !id(policy)
        || data["policy"] != policy
        || keys.is_empty()
        || keys.len() != names.len()
        || keys
            .iter()
            .any(|(fp, k)| !names.contains_key(fp) || !k.as_str().is_some_and(id))
    {
        return None;
    }
    Some(WalletPolicySnapshot {
        account_id: account.into(),
        policy_id: policy.into(),
        required: v["required"].as_u64()? as usize,
        network: v["network"].as_str()?.into(),
        script_type: v["script"].as_str()?.into(),
        key_ids: keys
            .values()
            .filter_map(|k| k.as_str().map(String::from))
            .collect(),
    })
}

fn bound(a: &App) -> Option<&Value> {
    let d = &a.wallets.detail;
    let h = d.signers.as_ref()?;
    if !signers::visible(a)
        || h.pending.is_some()
        || !h.inline
        || !h.managing
        || h.data["wallet"] != d.wallet
        || h.data["identity"]["account"] != d.local.account
        || h.data["policy"] != d.local.policy
        || h.data["identity"]["policy"] != d.local.policy
        || d.local.account.is_empty()
    {
        return None;
    }
    Some(&h.data)
}

fn key(data: &Value, fp: &str) -> Option<String> {
    data["identity"]["keys"][fp]
        .as_str()
        .filter(|v| id(v))
        .map(String::from)
}

#[cfg(feature = "pro")]
pub(super) fn signer(a: &mut App, fp: &str, usb: bool, utc: u64) -> bool {
    let Some(key) = bound(a).and_then(|v| key(v, fp)) else {
        return false;
    };
    if a.wallets
        .detail
        .local
        .change(|log| log.push(Check::Signer { key, usb }, utc))
        .is_err()
    {
        failed(a);
        return false;
    }
    true
}

#[cfg(feature = "pro")]
pub(super) fn address(a: &mut App, v: &Value, device: bool) -> bool {
    if !signers::visible(a)
        || !a.wallets.detail.local.matches_address(v)
        || v["wallet"] != a.wallets.detail.wallet
    {
        return false;
    }
    let (Some(branch @ 0..=1), Some(index @ 0..=2147483647)) =
        (v["branch"].as_u64(), v["index"].as_u64())
    else {
        return false;
    };
    if a.wallets
        .detail
        .local
        .change(|log| {
            log.push(
                Check::Address {
                    branch: branch as u8,
                    index: index as u32,
                    device,
                },
                now(),
            )
        })
        .is_err()
    {
        failed(a);
        return false;
    }
    true
}

fn label(key: &str) -> String {
    t(&format!("connections:localChecks.{key}"))
}

mod metadata;
pub(super) use metadata::{editor, metadata, save_metadata};

fn local_button(tk: &Tk, k: &str) -> El {
    button(
        tk,
        format!("local-{k}"),
        Variant::Outline,
        Size::Sm,
        None,
        &label(k),
        true,
    )
}

fn stamp(utc: u64) -> String {
    format!(
        "{} {:02}:{:02} UTC",
        crate::format::Day::from_epoch_days((utc / 86400) as i64).iso(),
        utc / 3600 % 24,
        utc / 60 % 60
    )
}

fn export_text(format: Format, channel: Channel) -> String {
    let fmt = match format {
        Format::Descriptor => "Descriptor",
        Format::Combined => "Multipath",
        Format::Branches => "Descriptor × 2",
        Format::Core => "Bitcoin Core JSON",
        Format::Specter => "Specter JSON",
        Format::Electrum => "Electrum JSON",
        Format::Caravan => "Caravan JSON",
        Format::Multisig => "COLDCARD Multisig",
        Format::Diy => "Specter DIY",
        Format::Bsms => "BSMS",
        Format::Account => &label("accountKey"),
    };
    let via = match channel {
        Channel::File => label("file"),
        Channel::ClipboardRequested => label("clipboard"),
        Channel::Qr => "QR".into(),
        Channel::Bbqr => "BBQr".into(),
        Channel::Ur => "BC-UR".into(),
        Channel::CryptoOutput => "BC-UR · crypto-output".into(),
    };
    format!("{fmt} · {via}")
}

fn stale_line(tk: &Tk, title: &str) -> El {
    text(title.to_owned())
        .font(tk.txs(550.))
        .color(tk.warn.text)
        .w_full()
        .wrap_anywhere()
}

pub(super) fn status(a: &App, tk: &Tk, fp: &str) -> Option<El> {
    let data = bound(a)?;
    let id = key(data, fp)?;
    let snap = snapshot(data)?;
    let state = &a.wallets.detail.local;
    let log = state.log.as_ref()?;
    let mut parts = log
        .metadata
        .get(&id)
        .map(Metadata::summary)
        .unwrap_or_default();
    let mut stale = false;
    if let Some(e) = log
        .events
        .iter()
        .rev()
        .find(|e| matches!(&e.check,Check::Signer{key,..} if key==&id))
    {
        stale = !state.current(e, &snap);
        parts.push(format!(
            "{} · {}",
            label(if stale { "outdated" } else { "verified" }),
            stamp(e.utc)
        ));
    }
    let title = parts.join(" · ");
    (!title.is_empty()).then(|| {
        if stale {
            stale_line(tk, &title)
        } else {
            ui::helper(tk, &title)
        }
    })
}

#[cfg(feature = "pro")]
pub(super) fn address_status(a: &App, tk: &Tk, v: &Value) -> Option<El> {
    let state = &a.wallets.detail.local;
    if !state.matches_address(v) {
        return None;
    }
    let log = state.log.as_ref()?;
    let event = log.events.iter().rev().find(|e| {
        matches!(e.check, Check::Address { branch, index, .. }
            if v["branch"] == branch && v["index"] == index)
    })?;
    let Check::Address { device, .. } = event.check else {
        return None;
    };
    if event.policy != state.policy || event.version != log.version {
        return Some(stale_line(tk, &label("outdated")));
    }
    Some(ui::helper(
        tk,
        &format!(
            "{} · {}",
            label(if device { "deviceMatch" } else { "manualMatch" }),
            stamp(event.utc)
        ),
    ))
}

fn clear(a: &mut App) {
    if bound(a).is_none() {
        return;
    }
    let s = &mut a.wallets.detail.local;
    if !s.confirm {
        s.confirm = true;
        return;
    }
    let Some(p) = s.path(&s.account) else { return };
    if let Ok(_lock) = State::lock(&p)
        && Log::read(&p, &s.account).is_ok_and(|log| log == s.log)
        && std::fs::remove_file(p).is_ok()
    {
        s.log = None;
        s.confirm = false;
        s.page = 0;
    } else {
        failed(a)
    }
}

pub(super) fn section(a: &App, tk: &Tk) -> Option<El> {
    let data = bound(a)?;
    let snap = snapshot(data)?;
    let s = &a.wallets.detail.local;
    let log = s.log.as_ref();
    let count = log.map_or(0, |l| l.events.len());
    let outdated = log.is_some_and(|l| {
        l.events.iter().any(|e| {
            matches!(e.check, Check::Signer { .. } | Check::Address { .. }) && !s.current(e, &snap)
        })
    });
    let title = format!("{} · {count}", label("title"));
    let mut body = col().w_full().gap(tk.r(0.55)).child(
        row()
            .key("local-checks")
            .w_full()
            .center_y()
            .gap(tk.r(0.5))
            .py(tk.r(0.3))
            .role("button")
            .label(title.clone())
            .expanded(s.expanded)
            .focusable(true)
            .hover(tk.accent)
            .child(crate::ui::ic(
                if s.expanded {
                    &crate::icons::CHEVRON_DOWN
                } else {
                    &crate::icons::CHEVRON_RIGHT
                },
                tk.r(1.),
                tk.muted_fg,
            ))
            .child(ui::label(tk, &title).grow(1.).w(0.).wrap())
            .on_press(|a: &mut App| {
                let s = &mut a.wallets.detail.local;
                s.expanded = !s.expanded;
                s.confirm = false;
                s.page = 0;
            }),
    );
    if outdated {
        body = body.child(stale_line(tk, &label("hasOutdated")))
    }
    if s.failed {
        return Some(body.child(ui::helper(tk, &label("failed"))));
    }
    if !s.expanded {
        return Some(body);
    }
    body = body
        .child(ui::helper(tk, &label("storage")))
        .child(ui::helper(tk, &label("privacy")))
        .child(ui::checkbox_row(
            tk,
            "local-exports",
            log.is_some_and(|l| l.exports),
            true,
            &label("exports"),
            ui::helper(tk, &label("exports")).grow(1.).w(0.),
            |a| {
                if bound(a).is_some()
                    && a.wallets
                        .detail
                        .local
                        .change(|l| l.exports = !l.exports)
                        .is_err()
                {
                    failed(a)
                }
            },
        ));
    let Some(log) = log else { return Some(body) };
    const PAGE: usize = 6;
    for e in log.events.iter().rev().skip(s.page * PAGE).take(PAGE) {
        let current = s.current(e, &snap);
        let desc = match &e.check {
            Check::Signer { key, usb } => {
                let fp = data["identity"]["keys"]
                    .as_object()?
                    .iter()
                    .find(|(_, id)| *id == key)
                    .map(|(fp, _)| fp.as_str())
                    .unwrap_or(&key[..10]);
                format!(
                    "{} · {fp} · BIP137 · {}",
                    label("verified"),
                    if *usb {
                        "USB".into()
                    } else {
                        label("external")
                    }
                )
            }
            Check::Address {
                branch,
                index,
                device,
            } => format!(
                "{} · {branch}/{index}",
                label(if *device {
                    "deviceMatch"
                } else {
                    "manualMatch"
                })
            ),
            Check::Export { format, channel } => export_text(*format, *channel),
            Check::Changed { previous } => format!(
                "{} · {} → {}",
                label("changed"),
                &previous[..8],
                &e.policy[..8]
            ),
        };
        let details = format!("{} · v{} · {}", stamp(e.utc), e.version, &e.policy[..8]);
        body = body.child(
            col()
                .w_full()
                .child(ui::label(tk, &desc).w_full().wrap_anywhere())
                .child(
                    if !current && matches!(e.check, Check::Signer { .. } | Check::Address { .. }) {
                        stale_line(tk, &format!("{} · {details}", label("outdated")))
                    } else {
                        ui::helper(tk, &details)
                    },
                ),
        );
    }
    let mut actions = row().w_full().gap(tk.r(0.35)).flex_wrap();
    if s.page > 0 {
        actions = actions.child(local_button(tk, "newer").on_press(|a: &mut App| {
            a.wallets.detail.local.page = a.wallets.detail.local.page.saturating_sub(1)
        }))
    }
    if (s.page + 1) * PAGE < count {
        actions = actions.child(
            local_button(tk, "older").on_press(|a: &mut App| a.wallets.detail.local.page += 1),
        )
    }
    if s.confirm {
        actions = actions.child(
            local_button(tk, "cancel")
                .on_press(|a: &mut App| a.wallets.detail.local.confirm = false),
        );
    }
    Some(body.child(
        actions.child(
            local_button(tk, if s.confirm { "confirmClear" } else { "clear" }).on_press(clear),
        ),
    ))
}

pub(super) fn scene(a: &mut App, editing: bool) {
    use serde_json::json;
    signers::scene_manage(a, false);
    let account = "c".repeat(64);
    let policy = "a".repeat(64);
    let key = "d".repeat(64);
    let mut log = Log::new(&account, &"b".repeat(64));
    log.exports = true;
    log.push(
        Check::Signer {
            key: "e".repeat(64),
            usb: false,
        },
        1796200000,
    );
    log.observe(&policy, 1796400000).unwrap();
    log.push(
        Check::Signer {
            key: key.clone(),
            usb: true,
        },
        1796500000,
    );
    log.push(
        Check::Address {
            branch: 0,
            index: 12,
            device: true,
        },
        1796600000,
    );
    log.push(
        Check::Export {
            format: Format::Bsms,
            channel: Channel::File,
        },
        1796700000,
    );
    log.metadata.insert(
        key.clone(),
        Metadata {
            device: 1,
            role: 3,
            label: 1,
        },
    );
    let d = &mut a.wallets.detail;
    if let Some(h) = &mut d.signers {
        h.data["policy"] = json!(policy);
        h.data["identity"] = json!({"account":account,"policy":policy,"network":"regtest","script":"wsh","required":2,
            "keys":{"c7d82f40":key,"ad9b6af1":"e".repeat(64),"f129ca60":"f".repeat(64)}});
    }
    d.local = State {
        account,
        policy,
        log: Some(log),
        expanded: true,
        ..Default::default()
    };
    if editing {
        signers::edit(a, "c7d82f40");
    }
}

#[cfg(test)]
pub(super) fn fixture(a: &mut App) -> PathBuf {
    let dir = file::temp_dir("local-checks");
    let d = &mut a.wallets.detail;
    d.local.fixture = Some(dir.clone());
    d.local.load(&"c".repeat(64), &"a".repeat(64));
    if let Some(h) = &mut d.signers {
        h.data["names"] = serde_json::json!({"aa0000bb":"Finance"});
        h.data["policy"] = serde_json::json!(d.local.policy);
        h.data["identity"] = serde_json::json!({"account":d.local.account,"policy":d.local.policy,
            "network":"signet","script":"wpkh","required":1,"keys":{"aa0000bb":"d".repeat(64)}});
    }
    dir
}

#[cfg(test)]
pub(super) fn enable_exports(a: &mut App) {
    a.wallets
        .detail
        .local
        .change(|log| log.exports = true)
        .unwrap();
}

#[cfg(test)]
mod tests;
