//! Private, book-backed wallet checks. The desktop holds only the current
//! view and tickets for the active account. The daemon owns every write.
use super::{signers, ui};
use crate::{
    app::{App, Reply, Ticket, ToastTone},
    i18n::t,
    theme::Tk,
    ui::button::{Size, Variant, button},
};
use rune::{El, col, row, text};
use serde_json::{Value, json};

#[path = "../../../../wallets/src/draft/checks.rs"]
#[rustfmt::skip]
mod checks;
pub(super) use checks::{Channel, Format, Metadata};
use checks::{Check, DEVICES, Edit, Event, LABELS, Log, ROLES, id};
mod legacy;

#[path = "../../../../wallets/src/draft/policy_snapshot.rs"]
#[rustfmt::skip]
mod policy_snapshot;
use policy_snapshot::WalletPolicySnapshot;

enum Purpose {
    Update,
    Clear,
    Import(Box<Log>),
    #[cfg(feature = "pro")]
    Signer {
        nonce: String,
        key: String,
        usb: bool,
        utc: u64,
    },
    #[cfg(feature = "pro")]
    Address {
        serial: u64,
        branch: u8,
        index: u32,
        device: bool,
    },
}

#[derive(Default)]
pub(super) struct State {
    account: String,
    policy: String,
    revision: Option<String>,
    log: Option<Log>,
    pending: Vec<(Ticket, Purpose)>,
    failed: bool,
    policy_changed: bool,
    partial: bool,
    expanded: bool,
    confirm: bool,
    page: usize,
    legacy: Option<Log>,
    #[cfg(test)]
    fixture: Option<std::path::PathBuf>,
}

impl State {
    pub(super) fn load(&mut self, account: &str, policy: &str, v: &Value) {
        if !id(account) || !id(policy) {
            *self = Self::default();
            return;
        }
        let same = self.account == account && self.policy == policy;
        let revision = v["checks_revision"].as_str().map(String::from);
        let partial = v["address"].is_string();
        // Keep a complete roster when the same revision is previewed in Receive.
        if partial
            && same
            && !self.partial
            && revision.is_some()
            && self.revision == revision
            && self.log.is_some()
        {
            return;
        }
        let log = v
            .get("checks_history")
            .and_then(|v| serde_json::from_value::<Log>(v.clone()).ok())
            .filter(|l| l.valid(account));
        let failed = log.is_some() != revision.is_some()
            || (v.get("checks_history").is_some() && log.is_none());
        let roster = v["identity"].is_object();
        let legacy = if roster && log.is_none() && !failed {
            legacy::read(self, account)
        } else {
            None
        };
        *self = Self {
            account: account.into(),
            policy: policy.into(),
            revision,
            log,
            failed,
            partial,
            policy_changed: v["checks_policy_changed"] == true,
            expanded: legacy.is_some() || same && self.expanded,
            legacy,
            pending: if same {
                std::mem::take(&mut self.pending)
            } else {
                vec![]
            },
            #[cfg(test)]
            fixture: self.fixture.clone(),
            ..Default::default()
        };
    }

    pub(super) fn bind_descriptor(&mut self, v: &Value) {
        if v["account_id"] != self.account || v["policy_id"] != self.policy {
            self.bind(v);
        }
    }

    pub(super) fn bind(&mut self, v: &Value) {
        if let (Some(a), Some(p)) = (v["account_id"].as_str(), v["policy_id"].as_str()) {
            self.load(a, p, v);
        } else {
            *self = Self::default();
        }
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

fn send(a: &mut App, edit: Edit, purpose: Purpose) -> bool {
    let s = &a.wallets.detail.local;
    if !signers::visible(a) || s.failed || s.account.is_empty() {
        return false;
    }
    if !s.pending.is_empty() && !matches!(edit, Edit::Export { .. }) {
        return false;
    }
    let kind = match &edit {
        #[cfg(feature = "pro")]
        Edit::Signer { .. } | Edit::Address { .. } => crate::wallets::pro::SIGNERS,
        _ => super::INSPECTION,
    };
    let args = json!({"action":"checks","wallet":a.wallets.detail.wallet,"account":s.account,
        "policy":s.policy,"revision":s.revision,"edit":edit});
    let ticket = a.send_ticket(kind, args, signers::TAG);
    a.wallets.detail.local.pending.push((ticket, purpose));
    true
}

pub(super) fn observe(a: &mut App) {
    let s = &a.wallets.detail.local;
    if s.log
        .as_ref()
        .is_some_and(|l| l.policy != s.policy && (l.tracking() || s.policy_changed))
    {
        send(a, Edit::Observe, Purpose::Update);
    }
}

pub(super) fn reply(a: &mut App, r: &Reply) -> bool {
    let Some(i) = a
        .wallets
        .detail
        .local
        .pending
        .iter()
        .position(|(t, _)| t.answers(a))
    else {
        return false;
    };
    let (_, purpose) = a.wallets.detail.local.pending.remove(i);
    if !signers::visible(a) {
        return true;
    }
    let d = &mut a.wallets.detail;
    let s = &mut d.local;
    let kind = match &purpose {
        #[cfg(feature = "pro")]
        Purpose::Signer { .. } | Purpose::Address { .. } => crate::wallets::pro::SIGNERS,
        _ => super::INSPECTION,
    };
    if r.kind != kind
        || r.error.is_some()
        || r.data["wallet"] != d.wallet
        || r.data["account_id"] != s.account
        || r.data["policy_id"] != s.policy
        || matches!(purpose, Purpose::Clear) != r.data.get("checks_history").is_none()
    {
        failed(a);
        return true;
    }
    s.bind(&r.data);
    if s.failed || s.log.as_ref().is_some_and(|l| l.policy != s.policy) {
        failed(a);
        return true;
    }
    match purpose {
        Purpose::Import(source) => legacy::finish(a, *source),
        #[cfg(feature = "pro")]
        Purpose::Signer {
            nonce,
            key,
            usb,
            utc,
        } => {
            if s.log
                .as_ref()
                .and_then(|l| l.events.last())
                .is_some_and(|e| e.utc == utc && e.check == Check::Signer { key, usb })
            {
                signers::health::recorded(a, &nonce);
            } else {
                failed(a);
            }
        }
        #[cfg(feature = "pro")]
        Purpose::Address {
            serial,
            branch,
            index,
            device,
        } => {
            if s.log
                .as_ref()
                .and_then(|l| l.events.last())
                .is_some_and(|e| {
                    e.check
                        == Check::Address {
                            branch,
                            index,
                            device,
                        }
                })
            {
                super::draft::recorded(a, serial, branch, index);
            } else {
                failed(a);
            }
        }
        _ => {}
    }
    true
}

pub(super) fn export(a: &mut App, format: Format, channel: Channel) {
    let d = &a.wallets.detail;
    let enabled = if format == Format::Descriptor {
        d.output.as_ref().is_some_and(|o| {
            o.binding.as_ref().is_some_and(|(account, policy)| {
                account == &d.local.account && policy == &d.local.policy && o.record_exports
            })
        })
    } else {
        bound(a).is_some() && d.local.log.as_ref().is_some_and(|l| l.exports)
    };
    if enabled {
        send(a, Edit::Export { format, channel }, Purpose::Update);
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
pub(super) fn signer(a: &mut App, fp: &str, usb: bool, utc: u64, nonce: String, signature: String) {
    if let Some(key) = bound(a).and_then(|v| key(v, fp)) {
        send(
            a,
            Edit::Signer {
                fingerprint: fp.to_owned(),
                usb,
                utc,
                nonce: nonce.clone(),
                signature,
            },
            Purpose::Signer {
                nonce,
                key,
                usb,
                utc,
            },
        );
    }
}

#[cfg(feature = "pro")]
pub(super) fn address(a: &mut App, v: &Value, device: bool, serial: u64) {
    if !a.wallets.detail.local.matches_address(v) || v["wallet"] != a.wallets.detail.wallet {
        return;
    }
    let (Some(branch @ 0..=1), Some(index @ 0..=2147483647)) =
        (v["branch"].as_u64(), v["index"].as_u64())
    else {
        return;
    };
    let (branch, index) = (branch as u8, index as u32);
    send(
        a,
        Edit::Address {
            branch,
            index,
            device,
        },
        Purpose::Address {
            serial,
            branch,
            index,
            device,
        },
    );
}

pub(super) fn storage(a: &App) -> String {
    label(if super::encrypted(a) {
        "encrypted"
    } else {
        "unencrypted"
    })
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

/// A shortened book identifier, never the public key or an origin path.
pub(super) fn key_label(a: &App, fp: &str) -> Option<String> {
    let id = key(bound(a)?, fp)?;
    Some(format!("{} · {}…{}", label("keyId"), &id[..8], &id[56..]))
}

fn checked_line(tk: &Tk, title: &str) -> El {
    row()
        .w_full()
        .center_y()
        .gap(tk.r(0.4))
        .child(crate::ui::ic(
            &crate::icons::CIRCLE_CHECK,
            tk.r(0.9),
            tk.good.text,
        ))
        .child(ui::helper(tk, title).w(0.).grow(1.))
}

pub(super) fn status(a: &App, tk: &Tk, fp: &str, expanded: bool) -> Option<El> {
    let data = bound(a)?;
    let id = key(data, fp)?;
    let snap = snapshot(data)?;
    let state = &a.wallets.detail.local;
    let log = state.log.as_ref()?;
    let mut parts = log
        .metadata
        .get(&id)
        .filter(|_| expanded)
        .map(Metadata::summary)
        .unwrap_or_default();
    let mut stale = false;
    let mut checked = false;
    if let Some((i, e)) = log
        .events
        .iter()
        .enumerate()
        .rev()
        .find(|(_, e)| matches!(&e.check,Check::Signer{key,..} if key==&id))
    {
        stale = !state.current(e, &snap);
        checked = !stale;
        if expanded && let Check::Signer { usb, .. } = e.check {
            parts.push(format!(
                "BIP137 · {} · v{}",
                if usb { "USB".into() } else { label("external") },
                e.version
            ));
        }
        if i < log.imported {
            parts.push(label("imported"));
        }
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
        } else if checked {
            checked_line(tk, &title)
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
    let (i, event) = log.events.iter().enumerate().rev().find(|(_, e)| {
        matches!(e.check, Check::Address { branch, index, .. }
            if v["branch"] == branch && v["index"] == index)
    })?;
    let Check::Address { device, .. } = event.check else {
        return None;
    };
    if event.policy != state.policy || event.version != log.version {
        return Some(stale_line(tk, &label("outdated")));
    }
    Some(checked_line(
        tk,
        &format!(
            "{} · {}",
            label(if device { "deviceMatch" } else { "manualMatch" }),
            if i < log.imported {
                format!("{} · {}", label("imported"), stamp(event.utc))
            } else {
                stamp(event.utc)
            }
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

    send(a, Edit::Clear, Purpose::Clear);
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
    let mut body = col()
        .w_full()
        .border_sides([1., 0., 0., 0.], tk.border)
        .pt(tk.r(0.5))
        .gap(tk.r(0.55))
        .child(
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
        .child(ui::helper(tk, &storage(a)))
        .child(ui::helper(tk, &label("privacy")))
        .child(ui::checkbox_row(
            tk,
            "local-exports",
            log.is_some_and(|l| l.exports),
            s.pending.is_empty(),
            &label("exports"),
            ui::helper(tk, &label("exports")).grow(1.).w(0.),
            |a| {
                if bound(a).is_some() {
                    let enabled = a
                        .wallets
                        .detail
                        .local
                        .log
                        .as_ref()
                        .is_some_and(|l| l.exports);
                    send(a, Edit::Exports(!enabled), Purpose::Update);
                }
            },
        ));
    if s.legacy.is_some() {
        body = body
            .child(ui::helper(tk, &label("legacy")))
            .child(local_button(tk, "migrate").on_press(legacy::migrate));
    }
    let Some(log) = log else { return Some(body) };
    const PAGE: usize = 6;
    for (i, e) in log
        .events
        .iter()
        .enumerate()
        .rev()
        .skip(s.page * PAGE)
        .take(PAGE)
    {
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
        let mut details = format!("{} · v{} · {}", stamp(e.utc), e.version, &e.policy[..8]);
        if i < log.imported {
            details = format!("{} · {details}", label("imported"));
        }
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
pub(super) fn fixture(a: &mut App) {
    let d = &mut a.wallets.detail;
    d.local.load(&"c".repeat(64), &"a".repeat(64), &Value::Null);
    if let Some(h) = &mut d.signers {
        h.data["names"] = json!({"aa0000bb":"Finance"});
        h.data["policy"] = json!(d.local.policy);
        h.data["identity"] = json!({"account":d.local.account,"policy":d.local.policy,"network":"signet","script":"wpkh","required":1,"keys":{"aa0000bb":"d".repeat(64)}});
    }
}
#[cfg(test)]
pub(super) fn enable_exports(a: &mut App) {
    let s = &mut a.wallets.detail.local;
    let mut l = Log::new(&s.account, &s.policy);
    l.exports = true;
    s.log = Some(l);
    s.revision = Some("test".into());
}
#[cfg(test)]
pub(super) fn sent(a: &App) -> Vec<&Value> {
    a.sent_args
        .values()
        .filter(|v| v["action"] == "checks")
        .collect()
}

#[cfg(all(test, feature = "pro"))]
pub(super) fn answer_check(a: &mut App, check: Value, utc: u64) {
    let s = &a.wallets.detail.local;
    let mut l = Log::new(&s.account, &s.policy);
    l.push(serde_json::from_value(check).unwrap(), utc);
    let response = json!({"wallet":a.wallets.detail.wallet,"account_id":s.account,"policy_id":s.policy,"checks_history":l,"checks_revision":"rev"});
    let id = a
        .pending
        .iter()
        .find(|(_, (tag, _, _))| *tag == signers::TAG)
        .unwrap()
        .0
        .clone();
    crate::app::tests::drop_answers(a);
    crate::app::tests::answer(a, &id, crate::wallets::pro::SIGNERS, response);
    a.pump();
}

#[cfg(test)]
mod tests;
