//! A Bitcoin wallet's keys: their names and attributes, device checks, saved checks and the
//! setup files for other apps and signers. It opens from the Signers card (`signers`), which
//! owns the names shown on the page and the payments whose signatures were checked.
#[cfg(not(feature = "pro"))]
use super::INSPECTION as POLICY;
#[cfg(not(feature = "pro"))]
use super::INSPECTION as SIGNERS;
use super::{Conn, Tab, local, ui};
#[cfg(feature = "pro")]
use crate::wallets::pro::{POLICY, SIGNERS};
use crate::{
    app::{App, Reply, Ticket},
    i18n::t,
    icons as I,
    theme::Tk,
    ui::{
        button::{Size, Variant, button},
        ic,
    },
    wallets::signer_view as view,
};
use rune::{El, TextEdit, col, row, text};
use serde_json::{Value, json};

pub(super) const TAG: &str = "wallets.detail.roster";

#[cfg(feature = "pro")]
pub(super) mod health;
mod provision;
use provision::{export, export_dialog};

type Names = std::collections::BTreeMap<String, String>;

#[derive(Default)]
pub(super) enum Policy {
    #[default]
    Idle,
    Pending(Ticket),
    Unsupported,
    Ready {
        required: usize,
        total: usize,
    },
}

// A private page read. Never retry a rejected policy on every render.
pub(super) fn request_policy(a: &mut App) -> bool {
    if !matches!(a.wallets.detail.policy, Policy::Idle)
        || !visible(a)
        || !super::current(a)
            .is_some_and(|c| c.kind == "descriptor" && super::wallet_chain(a, &c) == "bitcoin")
    {
        return false;
    }
    let (kind, args) = if a.prefs.experimental_pro {
        (
            POLICY,
            json!({"wallet":a.wallets.detail.wallet,"summary":true,"include_queue":true}),
        )
    } else {
        (
            super::INSPECTION,
            json!({"wallet":a.wallets.detail.wallet,"action":"summary"}),
        )
    };
    a.wallets.detail.policy = Policy::Pending(a.send_ticket(kind, args, "wallets.detail.policy"));
    true
}

pub(super) fn policy_reply(a: &mut App, r: &Reply) {
    if !matches!(&a.wallets.detail.policy, Policy::Pending(ticket) if ticket.answers(a)) {
        return;
    }
    if !visible(a) {
        a.wallets.detail.local = Default::default();
        a.wallets.detail.policy = Policy::Idle;
        a.wallets.detail.proofs = Default::default();
        super::addresses::clear(a);
        return;
    }
    let d = &mut a.wallets.detail;
    d.policy = Policy::Unsupported;
    if r.error.is_none()
        && r.data["wallet"] == d.wallet
        && let Some(total @ 1..=16) = r.data["total"].as_u64()
        && let Some(required) = r.data["required"].as_u64()
        && (1..=total).contains(&required)
    {
        #[cfg(feature = "pro")]
        {
            d.reminder_policy = r.data["policy_id"].as_str().and_then(txid);
            d.queue.set_saved(&r.data["queued"]);
            d.queue.can_send.take();
            d.queue.workspace = r.data["workspace"].clone();
            d.queue.held = r.data["held"].clone();
        }
        d.watch_script = r.data["watch_script"].as_str().map(str::to_owned);
        d.taproot = r.data["taproot"] == true;
        d.policy = Policy::Ready {
            required: required as usize,
            total: total as usize,
        };
    }
}

/// The open key workspace. Leaving it, the wallet or the book drops everything here.
#[derive(Default)]
pub(super) struct History {
    #[cfg(feature = "pro")]
    health: Option<health::State>,
    pub(super) data: Value,
    pub(super) pending: Option<Ticket>,
    expanded_key: Option<String>,
    editing: Option<String>,
    pub(super) metadata: local::Metadata,
    pub(super) field: Option<&'static str>,
    saving_name: bool,
    name: TextEdit,
    export: bool,
    config: Value,
    serial: u64,
    save: Option<(std::path::PathBuf, provision::Payload)>,
    destination: provision::Target,
    menu: Option<provision::Field>,
    method: usize,
    addresses: bool,
    option: usize,
    qr: Option<crate::wallets::frames::Frames>,
    error: Option<String>,
}

pub(super) fn visible(a: &App) -> bool {
    let d = &a.wallets.detail;
    !a.locked
        && !a.prefs.hide_sensitive()
        && !super::switching_book(a)
        && d.generation == a.book_generation
        && crate::wallets::route_id(a).as_deref() == Some(&d.wallet)
}
pub(super) fn available(a: &App, c: &Conn) -> bool {
    visible(a)
        && matches!(a.wallets.detail.policy, Policy::Ready { .. })
        && c.id == a.wallets.detail.wallet
        && c.kind == "descriptor"
        && c.chain.as_deref().is_none_or(|v| v == "bitcoin")
}

/// The signing rule and script of the wallet on the page.
pub(super) fn rule(a: &App, c: &Conn) -> Option<String> {
    let Policy::Ready { required, total } = a.wallets.detail.policy else {
        return None;
    };
    Some(format!(
        "{} · {}",
        view::signing_rule(required, total),
        super::hero::script(a, c)?
    ))
}

/// Opens the workspace from the Signers card.
pub(super) fn entry(a: &App, tk: &Tk) -> Option<El> {
    super::current(a).filter(|c| available(a, c))?;
    #[cfg(feature = "pro")]
    let due = health::due(a);
    #[cfg(not(feature = "pro"))]
    let due = false;
    let label = t(if due {
        "connections:safety.due"
    } else {
        "connections:workspace.manage"
    });
    let icon = if due { &I::CLOCK } else { &I::SETTINGS_2 };
    Some(
        button(
            tk,
            "wd-manage-keys",
            Variant::Ghost,
            Size::Xs,
            Some(icon),
            &label,
            true,
        )
        .label(format!("{} · {label}", t("connections:pro.keys")))
        .on_press(|a: &mut App, tx: &mut rune::Tx| {
            manage(a);
            tx.scroll_to_instant("app-main", 0., 0.);
        }),
    )
}

pub(super) fn close(a: &mut App) {
    a.wallets.detail.roster = None;
}

pub(super) fn poll(a: &mut App, _tx: &mut rune::Tx) -> bool {
    if !visible(a)
        && (a.wallets.detail.roster.is_some()
            || a.wallets.detail.tab == Tab::Addresses
            || !matches!(a.wallets.detail.policy, Policy::Idle))
    {
        a.wallets.detail.local = Default::default();
        a.wallets.detail.policy = Policy::Idle;
        a.wallets.detail.proofs = Default::default();
        super::addresses::clear(a);
        #[cfg(feature = "pro")]
        super::draft::close(a);
        a.wallets.detail.selected.clear();
        #[cfg(feature = "pro")]
        {
            a.wallets.detail.queue = Default::default();
        }
        close(a);
        return true;
    }
    #[cfg(feature = "pro")]
    if a.wallets
        .detail
        .roster
        .as_ref()
        .is_some_and(|h| h.health.is_some())
    {
        return health::poll(a, _tx);
    }
    if let Some(qr) = a.wallets.detail.roster.as_mut().and_then(|h| h.qr.as_mut()) {
        return qr.poll(_tx);
    }
    false
}
pub(super) fn inline(a: &App) -> bool {
    visible(a) && a.wallets.detail.roster.is_some()
}
pub(super) fn editing(a: &App) -> bool {
    let Some(h) = &a.wallets.detail.roster else {
        return false;
    };
    #[cfg(feature = "pro")]
    if h.health.is_some() {
        return true;
    }
    h.pending.is_some() || h.editing.is_some() || h.export || h.save.is_some()
}

/// The workspace takes the place of the Details tab it is opened from.
pub(super) fn manage(a: &mut App) {
    if !super::current(a).is_some_and(|c| available(a, &c)) {
        return;
    }
    super::select_tab(a, Tab::Details);
    a.wallets.detail.dialogs += 1;
    a.wallets.detail.roster = Some(History {
        serial: a.wallets.detail.dialogs,
        ..Default::default()
    });
    read(a);
}
fn read(a: &mut App) {
    request(a, json!({"action":"transactions"}));
}
fn request(a: &mut App, mut args: Value) {
    if !visible(a)
        || a.wallets
            .detail
            .roster
            .as_ref()
            .is_none_or(|h| h.pending.is_some())
    {
        return;
    }
    args["wallet"] = json!(a.wallets.detail.wallet);
    let h = a.wallets.detail.roster.as_mut().unwrap();
    h.error = None;
    let kind = if args["action"] == "export" {
        crate::wallets::pro::CONFIG
    } else if a.prefs.experimental_pro {
        SIGNERS
    } else {
        super::INSPECTION
    };
    let ticket = a.send_ticket(kind, args, TAG);
    a.wallets.detail.roster.as_mut().unwrap().pending = Some(ticket);
}
pub(super) fn edit(a: &mut App, fp: &str) {
    let metadata = local::metadata(a, fp).unwrap_or_default();
    if let Some(h) = &mut a.wallets.detail.roster {
        h.metadata = metadata;
        h.field = None;
        h.name = TextEdit::new(h.data["names"][fp].as_str().unwrap_or_default());
        h.editing = Some(fp.into());
        h.error = None;
    }
}
fn save(a: &mut App) {
    let Some(h) = &a.wallets.detail.roster else {
        return;
    };
    let Some(fp) = &h.editing else { return };
    if h.pending.is_some() || !visible(a) {
        return;
    }
    if h.data["names"][fp] == h.name.text.trim() {
        let fp = fp.clone();
        if local::save_metadata(a, &fp, h.metadata)
            && let Some(h) = &mut a.wallets.detail.roster
        {
            h.editing = None;
            h.error = None;
        }
        return;
    }
    let mut names = h.data["names"].clone();
    names[fp] = json!(h.name.text.trim());
    let args = json!({"action":"rename","names":names,"revision":h.data["revision"],"policy":h.data["policy"]});
    a.wallets.detail.roster.as_mut().unwrap().saving_name = true;
    request(a, args);
}
#[cfg(any(feature = "pro", test))]
pub(super) fn txid(raw: &str) -> Option<String> {
    (raw.len() == 64 && raw.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| raw.to_ascii_lowercase())
}
pub(super) fn on_reply(a: &mut App, r: &Reply) {
    if local::reply(a, r) {
        return;
    }
    if !a
        .wallets
        .detail
        .roster
        .as_ref()
        .and_then(|h| h.pending.as_ref())
        .is_some_and(|ticket| ticket.answers(a))
    {
        return;
    }
    if !visible(a) {
        close(a);
        return;
    }
    let d = &mut a.wallets.detail;
    let Some(h) = &mut d.roster else { return };
    h.pending = None;
    #[cfg(feature = "pro")]
    if h.health.is_some() {
        health::reply(a, r);
        return;
    }
    {
        let saving = h.save.take();
        if h.export
            && (r.data["policy"] != h.data["policy"]
                || !r.data["descriptor"].is_string()
                || r.data["wallet"] != d.wallet
                || r.error.is_some())
        {
            h.export = false;
            h.config = Value::Null;
            h.error = Some(t("connections:pro.unavailable"));
            return;
        }
        if h.export && saving.is_none() {
            h.config = r.data.clone();
            return;
        }
        if let Some((path, key)) = saving {
            if h.export
                && key
                    .get(&r.data)
                    .is_some_and(|s| !s.is_empty() && super::write_new(&path, s.as_bytes()).is_ok())
            {
                super::files::saved(a, &path, super::files::Kind::Configuration);
                if let Some(format) = key.format() {
                    local::export(a, format, local::Channel::File);
                }
            } else {
                h.error = Some(t("connections:pro.exportError"))
            }
            return;
        }
    }
    let saving_name = std::mem::take(&mut h.saving_name);
    if r.error.is_some()
        || r.data["wallet"] != d.wallet
        || !r.data["names"].is_object()
        || (h.data["policy"].is_string() && h.data["policy"] != r.data["policy"])
    {
        if r.error_detail["code"] == "signer_name" && h.editing.is_some() {
            h.error = Some(t("connections:pro.nameError"));
        } else {
            // A change of wallet or policy invalidates the display.
            h.error = Some(t("connections:pro.unavailable"));
            h.data = Value::Null;
            h.editing = None;
        }
        return;
    }
    let reload = h.editing.is_some();
    if saving_name {
        // The card behind this workspace and open payments show these names too.
        let wallet = d.wallet.clone();
        super::signers::reload(a, &wallet);
        crate::txdetail::signatures::reload(a, &wallet);
        let edited = a
            .wallets
            .detail
            .roster
            .as_ref()
            .and_then(|h| h.editing.clone().map(|fp| (fp, h.metadata)));
        if let Some((fp, metadata)) = edited
            && !local::save_metadata(a, &fp, metadata)
        {
            read(a);
            return;
        }
    }
    let d = &mut a.wallets.detail;
    let Some(h) = &mut d.roster else { return };
    if let (Some(account), Some(policy)) = (
        r.data["identity"]["account"].as_str(),
        r.data["policy"].as_str(),
    ) {
        d.local.load(account, policy, &r.data);
    }
    h.data = r.data.clone();
    h.editing = None;
    h.name = TextEdit::default();
    if reload {
        read(a);
    } else if h.data["identity"].is_object() {
        local::observe(a);
    }
}

fn action(tk: &Tk, key: &str, label: &str) -> El {
    button(
        tk,
        key.to_owned(),
        Variant::Outline,
        Size::Sm,
        None,
        &t(label),
        true,
    )
}
// A neutral policy heading. Only a checked payment can show signature progress.
fn policy_heading(tk: &Tk, required: usize, total: usize) -> El {
    row()
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .flex_wrap()
        .child(ic(&I::SHIELD, tk.r(1.05), tk.muted_fg))
        .child(
            text(t("connections:workspace.policy"))
                .font(tk.tsm(500.))
                .color(tk.muted_fg),
        )
        .child(
            text(view::signing_rule(required, total))
                .role("heading")
                .wrap()
                .font(tk.tsm(600.))
                .color(tk.fg),
        )
}

#[cfg(feature = "pro")]
pub(super) fn transaction_id(a: &App, tk: &Tk, index: usize, txid: &str) -> El {
    let key = format!("signer-copy-{index}-{txid}");
    let copied = a
        .wallets
        .detail
        .copied
        .as_ref()
        .is_some_and(|(id, _)| id == &key);
    row()
        .w_full()
        .center_y()
        .gap(tk.r(0.45))
        .child(
            text(txid.to_owned())
                .font(tk.txs(400.).mono())
                .color(tk.muted_fg)
                .wrap_anywhere()
                .grow(1.)
                .w(0.),
        )
        .child(ui::copy_button(tk, &key, txid, None, true, copied))
}

/// The workspace in place of the tab's content. Its export dialog goes into `layer`.
pub(super) fn panel(a: &App, tk: &Tk, layer: &mut Vec<El>) -> Option<El> {
    let h = a.wallets.detail.roster.as_ref()?;
    if !visible(a) {
        return None;
    }
    #[cfg(feature = "pro")]
    if let Some(test) = &h.health {
        return a
            .prefs
            .experimental_pro
            .then(|| health::panel(a, tk, h, test));
    }
    if h.export {
        export_dialog(a, tk, layer, h);
    }
    let mut items = vec![
        row()
            .w_full()
            .center_y()
            .gap(tk.r(0.55))
            .child(
                crate::ui::icon_button(
                    tk,
                    "roster-back",
                    &I::ARROW_LEFT,
                    &t("common:actions.back"),
                )
                .on_press(close),
            )
            .child(ui::card_title(tk, &t("connections:pro.keys"))),
    ];
    let mut actions = vec![];
    let key = if h.pending.is_some() && !h.export {
        items.push(ui::helper(tk, &t("connections:pro.checking")));
        "wd-signers-loading"
    } else if let Some(fp) = &h.editing {
        items.push(ui::label(
            tk,
            &format!("{}  ·  {fp}", t("connections:pro.signerName")),
        ));
        items.push(ui::input(
            tk,
            "signer-edit",
            &h.name,
            &t("connections:pro.signerName"),
            "",
            |a| {
                &mut a
                    .wallets
                    .detail
                    .roster
                    .get_or_insert_with(Default::default)
                    .name
            },
            false,
        ));
        items.push(ui::helper(tk, &t("connections:pro.renameHelp")));
        items.extend(local::editor(a, tk, fp, h.metadata));
        actions.push(
            action(tk, "signer-cancel", "common:actions.cancel").on_press(|a: &mut App| read(a)),
        );
        actions.push(
            button(
                tk,
                "signer-save",
                Variant::Default,
                Size::Sm,
                None,
                &t("common:actions.save"),
                true,
            )
            .on_press(save),
        );
        "wd-signers-edit"
    } else if let Some(names) = h.data["names"].as_object() {
        if let Some(required) = h.data["required"].as_u64() {
            items.push(policy_heading(tk, required as usize, names.len()));
        }
        items.push(ui::helper(tk, &t("connections:workspace.namesHelp")));
        for (fp, name) in names {
            let id = fp.clone();
            let label = name
                .as_str()
                .filter(|n| !n.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| t("connections:pro.unnamed"));
            let expanded = h.expanded_key.as_ref() == Some(fp);
            let entry = row()
                .key(format!("signer-{fp}"))
                .role("button")
                .focusable(true)
                .label(format!("{label} · {fp}"))
                .expanded(expanded)
                .w_full()
                .center_y()
                .gap(tk.r(0.7))
                .radius(tk.r(0.45))
                .py(tk.r(0.18))
                .pr(tk.r(0.5))
                .hover(tk.accent)
                .focus_highlight(tk.accent)
                .child(view::signer(tk, fp, &label, false))
                .child(ic(
                    if expanded {
                        &I::CHEVRON_DOWN
                    } else {
                        &I::CHEVRON_RIGHT
                    },
                    tk.r(0.95),
                    tk.muted_fg,
                ))
                .on_press(move |a: &mut App| {
                    if let Some(h) = &mut a.wallets.detail.roster {
                        h.expanded_key = (!expanded).then(|| id.clone());
                    }
                });

            #[cfg(feature = "pro")]
            let entry = if a.prefs.experimental_pro && a.wallets.detail.watch_script.is_none() {
                row()
                    .w_full()
                    .center_y()
                    .gap(tk.r(0.35))
                    .child(entry.w(0.).grow(1.))
                    .child(health::entry(a, tk, h, fp))
            } else {
                entry
            };
            let mut signer = col()
                .key(format!("signer-row-{fp}"))
                .w_full()
                .gap(tk.r(0.35))
                .border_sides([1., 0., 0., 0.], tk.border)
                .pt(tk.r(0.5))
                .child(entry)
                .children(local::status(a, tk, fp, expanded));
            if expanded {
                let id = fp.clone();
                signer = signer.child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(tk.r(0.5))
                        .flex_wrap()
                        .child(
                            text(
                                local::key_label(a, fp)
                                    .unwrap_or_else(|| t("connections:pro.signerName")),
                            )
                            .wrap_anywhere()
                            .shrink()
                            .font(tk.txs(450.))
                            .color(tk.muted_fg),
                        )
                        .child(rune::el().grow(1.))
                        .child(
                            button(
                                tk,
                                format!("signer-edit-{fp}"),
                                Variant::Outline,
                                Size::Sm,
                                Some(&I::PENCIL),
                                &t("connections:draft.edit"),
                                true,
                            )
                            .on_press(move |a: &mut App| edit(a, &id)),
                        ),
                );
            }
            items.push(signer);
        }
        items.extend(local::section(a, tk).map(|view| view.key("signer-local-records")));
        actions.push(
            button(
                tk,
                "policy-export",
                Variant::Outline,
                Size::Sm,
                Some(&I::FILE_DOWN),
                &t("connections:pro.config"),
                true,
            )
            .on_press(export),
        );
        "wd-roster"
    } else {
        "wd-signers-unavailable"
    };
    if let Some(error) = &h.error
        && !h.export
    {
        items.push(crate::ui::error_line(tk, error));
    }
    if h.pending.is_none() && h.data.is_null() {
        actions.push(action(tk, "signers-retry", "common:actions.retry").on_press(read));
    }
    if !actions.is_empty() {
        items.push(
            ui::dialog_footer(tk, actions)
                .key("signer-actions")
                .flex_wrap(),
        );
    }
    Some(
        ui::card(tk)
            .key(key)
            .padding(tk.card_pad())
            .gap(tk.r(0.65))
            .w_full()
            .max_w(tk.r(46.))
            .children(items),
    )
}

pub(super) fn scene_manage(a: &mut App, config: bool) {
    scene(a);
    let Some(h) = &mut a.wallets.detail.roster else {
        return;
    };
    h.export = config;
    if config {
        h.config["bsms"] = json!("demo");
        h.config["combined"] = json!("demo");
        h.config["caravan"] = json!("demo");
        h.config["electrum"] = json!("demo");
        h.config["core"] = json!("demo");
        h.config["specter"] = json!("demo");
        h.config["diy"] = json!("demo");
        h.config["network"] = json!("regtest");
        h.config["accounts"] = json!([{"fingerprint":"c7d82f40","account":"demo"}]);
        h.config["change"] =
            json!("bcrt1qz2pdugqr8a9s97fyf0xq32mlptwem4gkmdncqlft2pk82x8vypwsj2tzp5");
        h.config["descriptor"] = json!("demo");
        h.config["coldcard"] = json!("demo");
        h.config["first"] =
            json!("bcrt1q4kt2cdtt0um2zk9t0whcpw3p3g2lj74lmvuf40ca9saxtvdtf0gsj0xkma");
    }
}
pub(super) fn scene_device(a: &mut App) {
    scene_manage(a, true);
    if let Some(h) = &mut a.wallets.detail.roster {
        h.destination = provision::Target::Hardware;
    }
}
pub(super) fn scene_names() -> Names {
    [
        ("c7d82f40", "Alice"),
        ("ad9b6af1", "Finance"),
        ("f129ca60", "Backup"),
    ]
    .into_iter()
    .map(|(fp, name)| (fp.to_owned(), name.to_owned()))
    .collect()
}
/// SYNTHETIC: the three keys of the 2-of-3 demo wallet.
pub(super) fn scene(a: &mut App) {
    a.wallets.detail.tab = Tab::Details;
    a.wallets.detail.roster = Some(History {
        data: json!({"required":2,"names":scene_names(),"wallet":a.wallets.detail.wallet}),
        ..Default::default()
    });
}

#[cfg(test)]
mod tests;
