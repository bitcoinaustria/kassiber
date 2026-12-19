//! Signer names, transaction receipts and optional checks live in the book.
//! Never attribute signatures from cached replies.
#[cfg(not(feature = "pro"))]
use super::INSPECTION as POLICY;
#[cfg(not(feature = "pro"))]
use super::INSPECTION as SIGNERS;
use super::{Conn, local, ui};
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

pub(super) const TAG: &str = "wallets.detail.signers";

#[cfg(feature = "pro")]
pub(super) mod health;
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
    let pending = a.wallets.detail.after_policy.take();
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
        if let Some(view) = pending
            && d.tab == super::Tab::Overview
            && super::current(a).is_some_and(|c| available(a, &c))
        {
            match view {
                super::PolicyView::Addresses => super::addresses::open(a),
                super::PolicyView::Signers => manage(a),
            }
        }
    }
}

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
    txid: TextEdit,
    verified: bool,
    pub(super) managing: bool,
    pub(super) inline: bool,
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
    checking: bool,
    transaction: Option<String>,
    cursors: Vec<i64>,
    list_cursors: Vec<i64>,
    error: Option<String>,
}

pub(super) fn visible(a: &App) -> bool {
    let d = &a.wallets.detail;
    !a.locked
        && !a.prefs.hide_sensitive()
        && d.generation == a.book_generation
        && crate::wallets::route_id(a).as_deref() == Some(&d.wallet)
}
pub(super) fn available(a: &App, c: &Conn) -> bool {
    visible(a)
        && matches!(a.wallets.detail.policy, Policy::Ready { .. })
        && c.kind == "descriptor"
        && c.chain.as_deref().is_none_or(|v| v == "bitcoin")
}
fn close(a: &mut App) {
    a.wallets.detail.signers = None;
}
// Details keeps just the local labels and fingerprints for this visit. In
// particular, no receipt history, key export or hardware operation is needed.
pub(super) const ROSTER: &str = "wallets.detail.roster";
#[derive(Default)]
pub(super) enum Roster {
    #[default]
    Idle,
    Loading(Ticket),
    Ready(Names),
    Failed,
}

fn showing_keys(a: &App) -> bool {
    let d = &a.wallets.detail;
    d.tab == super::Tab::Details
        && d.signers.is_none()
        && !super::super::focused(a)
        && visible(a)
        && matches!(d.policy, Policy::Ready { .. })
}

pub(super) fn request_roster(a: &mut App) -> bool {
    if !showing_keys(a) {
        a.wallets.detail.roster = Roster::Idle;
        return false;
    }
    if !matches!(a.wallets.detail.roster, Roster::Idle) {
        return false;
    }
    let ticket = a.send_ticket(
        super::INSPECTION,
        json!({"action":"list","wallet":a.wallets.detail.wallet}),
        ROSTER,
    );
    a.wallets.detail.roster = Roster::Loading(ticket);
    true
}

pub(super) fn roster_reply(a: &mut App, r: &Reply) {
    if !matches!(&a.wallets.detail.roster,Roster::Loading(ticket) if ticket.answers(a)) {
        return;
    }
    if !showing_keys(a) {
        a.wallets.detail.roster = Roster::Idle;
        return;
    }
    let d = &mut a.wallets.detail;
    d.roster = Roster::Failed;
    let Policy::Ready { required, total } = d.policy else {
        return;
    };
    #[cfg(feature = "pro")]
    if let Some(policy) = d.reminder_policy.as_ref()
        && r.data["policy"] != *policy
    {
        return;
    }
    if r.error.is_none()
        && r.data["wallet"] == d.wallet
        && r.data["required"] == required
        && let Ok(names) = serde_json::from_value::<Names>(r.data["names"].clone())
        && names.len() == total
        && names
            .keys()
            .all(|fp| fp.len() == 8 && fp.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        d.roster = Roster::Ready(names);
    }
}

fn inspect_key(a: &mut App, tx: &mut rune::Tx, id: &str) {
    if !showing_keys(a)
        || !matches!(&a.wallets.detail.roster, Roster::Ready(current) if current.contains_key(id))
    {
        return;
    }
    manage(a);
    if let Some(h) = &mut a.wallets.detail.signers {
        h.expanded_key = Some(id.to_owned());
    }
    tx.scroll_to_instant("app-main", 0., 0.);
}

pub(super) fn keys_card(a: &App, tk: &Tk, c: &Conn) -> Option<El> {
    if !available(a, c) || !showing_keys(a) {
        return None;
    }
    let d = &a.wallets.detail;
    let Policy::Ready { required, total } = d.policy else {
        return None;
    };
    let script = super::hero::script(a, c)?;
    let rule = view::signing_rule(required, total);
    let mut body = col().w_full().px(tk.r(1.)).py(tk.r(0.875));
    let header = ui::strip(tk)
        .min_h(tk.r(3.) + 1.)
        .flex_wrap()
        .justify_between()
        .child(
            text(t("connections:workspace.policy"))
                .role("heading")
                .level(2)
                .font(tk.tsm(500.))
                .color(tk.fg),
        )
        .child(
            text(format!("{rule} · {script}"))
                .font(tk.tsm(500.))
                .color(tk.fg)
                .wrap()
                .shrink(),
        );
    match &d.roster {
        Roster::Ready(names) => {
            for (i, (fp, name)) in names.iter().enumerate() {
                let name = if name.is_empty() {
                    crate::i18n::tr("connections:pro.signer", &[("n", &(i + 1).to_string())])
                } else {
                    name.clone()
                };
                let caption = format!("{name} · {} {fp}", t("connections:pro.fingerprint"));
                let id = fp.clone();
                let entry = row()
                    .key(format!("wd-key-{i}"))
                    .w_full()
                    .gap(tk.r(0.65))
                    .center_y()
                    .py(tk.r(0.5))
                    .px(tk.r(0.25))
                    .radius(tk.r(0.4))
                    .hover(tk.accent)
                    .role("button")
                    .focusable(true)
                    .label(caption)
                    .help(t("connections:workspace.namesHelp"))
                    .child(ic(&I::KEY_ROUND, tk.r(1.), tk.muted_fg))
                    .child(
                        text(name)
                            .font(tk.tsm(500.))
                            .color(tk.fg)
                            .grow(1.)
                            .min_w(0.)
                            .truncate(),
                    )
                    .child(
                        text(fp.to_owned())
                            .font(tk.txs(500.).mono())
                            .color(tk.muted_fg),
                    )
                    .child(ic(&I::CHEVRON_RIGHT, tk.r(0.95), tk.muted_fg))
                    .on_press(move |a: &mut App, tx: &mut rune::Tx| inspect_key(a, tx, &id));
                body = body.child(entry);
            }
        }
        Roster::Failed => body = body.child(ui::helper(tk, &t("connections:pro.unavailable"))),
        _ => body = body.child(crate::ui::loading(tk.r(1.), tk.muted_fg)),
    }
    Some(ui::card(tk).key("wd-keys-card").child(header).child(body))
}

pub(super) fn poll(a: &mut App, _tx: &mut rune::Tx) -> bool {
    if request_roster(a) {
        return true;
    }
    if !visible(a)
        && (a.wallets.detail.signers.is_some()
            || a.wallets.detail.tab == super::Tab::Addresses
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
        .signers
        .as_ref()
        .is_some_and(|h| h.health.is_some())
    {
        return health::poll(a, _tx);
    }
    if let Some(qr) = a
        .wallets
        .detail
        .signers
        .as_mut()
        .and_then(|h| h.qr.as_mut())
    {
        return qr.poll(_tx);
    }
    false
}
pub(super) fn inline(a: &App) -> bool {
    visible(a) && a.wallets.detail.signers.as_ref().is_some_and(|h| h.inline)
}
pub(super) fn editing(a: &App) -> bool {
    let Some(h) = &a.wallets.detail.signers else {
        return false;
    };
    #[cfg(feature = "pro")]
    if h.health.is_some() {
        return true;
    }
    !h.inline
        || h.pending.is_some()
        || h.editing.is_some()
        || h.export
        || h.save.is_some()
        || h.checking
}

pub(super) fn manage(a: &mut App) {
    super::addresses::clear(a);
    a.wallets.detail.selected.clear();
    open(a, "");
    if let Some(h) = &mut a.wallets.detail.signers {
        h.managing = true;
        h.inline = true;
    }
}
fn request(a: &mut App, mut args: Value) {
    if !visible(a)
        || a.wallets
            .detail
            .signers
            .as_ref()
            .is_none_or(|h| h.pending.is_some())
    {
        return;
    }
    args["wallet"] = json!(a.wallets.detail.wallet);
    let h = a.wallets.detail.signers.as_mut().unwrap();

    h.error = None;
    h.verified = args["action"] == "verify";
    if !matches!(
        args["action"].as_str(),
        Some("list" | "transactions" | "export" | "verify" | "health")
    ) {
        h.cursors.clear();
    }
    let kind = if args["action"] == "export" {
        crate::wallets::pro::CONFIG
    } else if a.prefs.experimental_pro {
        SIGNERS
    } else {
        super::INSPECTION
    };
    let ticket = a.send_ticket(kind, args, TAG);
    a.wallets.detail.signers.as_mut().unwrap().pending = Some(ticket);
}
fn page(a: &mut App, cursor: Option<i64>) {
    let Some(h) = a
        .wallets
        .detail
        .signers
        .as_mut()
        .filter(|h| h.pending.is_none())
    else {
        return;
    };
    match cursor {
        Some(0) => h.cursors.clear(),
        Some(n) => h.cursors.push(n),
        None => {
            h.cursors.pop();
        }
    }
    let mut args = match &h.transaction {
        Some(id) => json!({"action":"list","txid":id}),
        None => json!({"action":"transactions"}),
    };
    if let Some(cursor) = h.cursors.last() {
        args["through"] = json!(cursor);
    }
    request(a, args);
}
pub(super) fn open(a: &mut App, txid: &str) {
    if !visible(a) {
        return;
    }
    a.wallets.detail.dialogs += 1;
    a.wallets.detail.signers = Some(History {
        serial: a.wallets.detail.dialogs,
        txid: TextEdit::new(txid),
        checking: !txid.is_empty(),
        transaction: (!txid.is_empty()).then(|| txid.to_owned()),
        ..Default::default()
    });
    page(a, Some(0));
}
pub(super) fn edit(a: &mut App, fp: &str) {
    let metadata = local::metadata(a, fp).unwrap_or_default();
    if let Some(h) = &mut a.wallets.detail.signers {
        h.metadata = metadata;
        h.field = None;
        h.name = TextEdit::new(h.data["names"][fp].as_str().unwrap_or_default());
        h.editing = Some(fp.into());
        h.error = None;
    }
}
fn save(a: &mut App) {
    let Some(h) = &a.wallets.detail.signers else {
        return;
    };
    let Some(fp) = &h.editing else { return };
    if h.pending.is_some() || !visible(a) {
        return;
    }
    if h.data["names"][fp] == h.name.text.trim() {
        let fp = fp.clone();
        if local::save_metadata(a, &fp, h.metadata)
            && let Some(h) = &mut a.wallets.detail.signers
        {
            h.editing = None;
            h.error = None;
        }
        return;
    }
    let mut names = h.data["names"].clone();
    names[fp] = json!(h.name.text.trim());
    let args = json!({"action":"rename","names":names,"revision":h.data["revision"],"policy":h.data["policy"]});
    a.wallets.detail.signers.as_mut().unwrap().saving_name = true;
    request(a, args);
}
pub(super) fn txid(raw: &str) -> Option<String> {
    (raw.len() == 64 && raw.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| raw.to_ascii_lowercase())
}
fn verify(a: &mut App) {
    let Some(h) = &a.wallets.detail.signers else {
        return;
    };
    let Some(txid) = txid(h.txid.text.trim()) else {
        return;
    };
    if h.transaction.as_ref().is_some_and(|id| id != &txid) {
        return;
    }
    request(
        a,
        json!({"action":"verify","txid":txid,"policy":h.data["policy"]}),
    );
}

pub(super) fn on_reply(a: &mut App, r: &Reply) {
    if local::reply(a, r) {
        return;
    }
    if !a
        .wallets
        .detail
        .signers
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
    let Some(h) = &mut d.signers else { return };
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
    // The verify response contains precisely the witness just checked. A
    // paged read here could replace it with a different version of this txid.
    let saving_name = std::mem::take(&mut h.saving_name);
    let expected = txid(h.txid.text.trim());
    let valid_check = !h.verified
        || expected.as_ref().is_some_and(|id| {
            h.transaction.as_ref().is_none_or(|selected| selected == id)
                && r.data["events"].as_array().is_some_and(|events| {
                    matches!(events.as_slice(), [event]
                        if event["txid"] == *id && event["source"] == "witness")
                })
        });
    if r.error.is_some()
        || !valid_check
        || r.data["wallet"] != d.wallet
        || !r.data["names"].is_object()
        || (h.data["policy"].is_string() && h.data["policy"] != r.data["policy"])
    {
        let key = match r.error_detail["code"].as_str() {
            Some("signer_name") if h.editing.is_some() => "connections:pro.nameError",
            Some("signature_sync_required") if h.verified => "connections:proofs.sync",
            Some("signature_mixed_keys") if h.verified => "connections:proofs.mixedKeys",
            Some("signature_invalid") if h.verified => "connections:pro.unverified",
            _ => "connections:pro.unavailable",
        };
        h.error = Some(t(key));
        h.verified = false;
        // A missing witness leaves the previous checks and editable txid
        // intact. A change of wallet or policy invalidates the display.
        if key == "connections:pro.unavailable" {
            h.data = Value::Null;
            h.editing = None;
        }
        return;
    }
    let verified = h.verified;
    if verified {
        d.proofs = Default::default();
        h.transaction = expected;
        h.cursors.clear();
    }
    if saving_name && let Some(fp) = h.editing.clone() {
        let meta = h.metadata;
        if !local::save_metadata(a, &fp, meta) {
            page(a, Some(0));
            return;
        }
    }
    let d = &mut a.wallets.detail;
    let Some(h) = &mut d.signers else { return };
    if h.inline
        && let (Some(account), Some(policy)) = (
            r.data["identity"]["account"].as_str(),
            r.data["policy"].as_str(),
        )
    {
        d.local.load(account, policy, &r.data);
    }
    let reload = h.editing.is_some();
    h.data = r.data.clone();
    h.editing = None;
    h.name = TextEdit::default();
    if reload {
        page(a, Some(0));
    } else if h.inline && h.data["identity"].is_object() {
        local::observe(a);
    }
    if verified {
        crate::txdetail::refresh_signatures(a, &r.data);
        a.toast(
            crate::app::ToastTone::Success,
            &t("connections:proofs.success"),
            None,
            None,
        );
    }
}

// The docked transaction may have acquired a new receipt while the signer
// workspace stays open. Never interrupt a rename, export or manual check.
pub(super) fn refresh(a: &mut App) {
    #[cfg(feature = "pro")]
    if a.wallets
        .detail
        .signers
        .as_ref()
        .is_some_and(|h| h.health.is_some())
    {
        return;
    }
    if visible(a)
        && a.wallets.detail.signers.as_ref().is_some_and(|h| {
            h.inline
                && h.pending.is_none()
                && !h.export
                && h.editing.is_none()
                && (!h.checking || h.transaction.is_some())
        })
    {
        page(a, Some(0));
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
// A neutral policy heading. Only a verified receipt can show signature progress.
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

// Never pass a bare txid to the resolver. A sibling account can observe
// the same transaction. The exact active row is supplied by the daemon.
fn open_payment(a: &mut App, serial: u64, id: &str, observation: &str) {
    let Some(h) = a.wallets.detail.signers.as_ref() else {
        return;
    };
    if !visible(a)
        || h.serial != serial
        || h.pending.is_some()
        || h.export
        || h.checking
        || h.editing.is_some()
        || h.data["wallet"] != a.wallets.detail.wallet
        || !h.data["events"].as_array().is_some_and(|events| {
            events
                .iter()
                .any(|e| e["txid"] == id && e["row"] == observation)
        })
    {
        return;
    }
    if !h.inline {
        close(a);
    }
    crate::txdetail::open(a, observation, "details");
}

fn open_checks(a: &mut App, id: &str) {
    let Some(h) = &mut a.wallets.detail.signers else {
        return;
    };
    let inline = h.inline;
    let cursors = std::mem::take(&mut h.cursors);
    open(a, id);
    if let Some(h) = &mut a.wallets.detail.signers {
        h.inline = inline;
        h.list_cursors = cursors;
    }
}

// Use the receipt's snapshot, never the wallet's current labels. Even a PSBT
// meeting the threshold is only evidence about that proposal.
fn event(a: &App, tk: &Tk, index: usize, h: &History, e: &Value) -> El {
    let required = h.data["required"].as_u64().unwrap_or_default() as usize;
    let Some(receipt) = view::receipt(a, tk, e, required, true) else {
        return ui::helper(tk, &t("connections:pro.unavailable"));
    };
    let mut card = col()
        .key(format!("signer-receipt-{index}"))
        .w_full()
        .gap(tk.r(0.55))
        .py(tk.r(0.75))
        .border_sides([1., 0., 0., 0.], tk.border);
    // A group with multiple signing sets has no single set to credit.
    // The individual receipts remain available through the count below.
    if e["other_signers"] != "witness" {
        card = card.child(receipt);
    }
    card = card.children(view::signer_difference(tk, e));
    let id = e["txid"].as_str().unwrap_or_default();
    if h.transaction.as_deref() != Some(id) {
        if let Some(checks) = e["checks"].as_u64()
            && let Some(id) = txid(id)
        {
            let caption = crate::i18n::tc("connections:proofs.count", checks as usize, &[]);
            let short = format!("{}…{}", &id[..8], &id[56..]);
            let link = if let Some(observation) = e["row"].as_str().filter(|s| !s.is_empty()) {
                let serial = h.serial;
                let observation = observation.to_owned();
                let native = id.clone();
                let label = t("connections:proofs.open");
                row()
                    .key(format!("proofs-open-{index}"))
                    .role("button")
                    .focusable(true)
                    .label(format!("{label} · {id}"))
                    .help(label)
                    .hover(tk.accent)
                    .focus_highlight(tk.accent)
                    .gap(tk.r(0.35))
                    .py(tk.r(0.25))
                    .center_y()
                    .radius(tk.r(0.35))
                    .child(ic(&I::PANEL_RIGHT_OPEN, tk.r(0.95), tk.fg))
                    .child(text(short).font(tk.txs(500.).mono()).color(tk.fg))
                    .on_press(move |a: &mut App| open_payment(a, serial, &native, &observation))
            } else {
                text(short).font(tk.txs(400.).mono()).color(tk.muted_fg)
            };
            card = card.child(
                row()
                    .w_full()
                    .center_y()
                    .flex_wrap()
                    .gap(tk.r(0.4))
                    .child(link)
                    .child(rune::el().grow(1.))
                    .child(
                        row()
                            .key(format!("proofs-{index}"))
                            .role("button")
                            .focusable(true)
                            .label(format!("{caption} · {id}"))
                            .hover(tk.accent)
                            .focus_highlight(tk.accent)
                            .gap(tk.r(0.5))
                            .center_y()
                            .py(tk.r(0.2))
                            .radius(tk.r(0.35))
                            .child(text(caption).font(tk.txs(500.)).color(tk.fg))
                            .child(ic(&I::CHEVRON_RIGHT, tk.r(0.95), tk.muted_fg))
                            .on_press(move |a: &mut App, tx: &mut rune::Tx| {
                                open_checks(a, &id);
                                if inline(a) {
                                    tx.scroll_to_instant("app-main", 0., 0.);
                                }
                            }),
                    ),
            );
        } else {
            card = card.child(transaction_id(a, tk, index, id));
        }
    }
    card
}

fn records(a: &App, tk: &Tk, h: &History) -> Vec<El> {
    let Some(events) = h.data["events"].as_array().filter(|v| !v.is_empty()) else {
        return vec![ui::helper(tk, &t("connections:pro.noRecords"))];
    };
    events
        .iter()
        .enumerate()
        .map(|(i, e)| event(a, tk, i, h, e))
        .collect()
}

fn pagination(tk: &Tk, h: &History) -> Vec<El> {
    let mut actions = vec![];
    if !h.cursors.is_empty() {
        actions.push(
            action(tk, "signers-newer", "connections:pro.newer")
                .on_press(move |a: &mut App| page(a, None)),
        );
    }
    if let Some(cursor) = h.data["next"].as_i64() {
        actions.push(
            action(tk, "signers-older", "connections:pro.older")
                .on_press(move |a: &mut App| page(a, Some(cursor))),
        );
    }
    actions
}

fn check_payment(tk: &Tk) -> El {
    button(
        tk,
        "signer-check-payment",
        Variant::Outline,
        Size::Sm,
        Some(&I::SCAN_LINE),
        &t("connections:pro.checkPayment"),
        true,
    )
    .on_press(|a: &mut App| {
        if let Some(h) = &mut a.wallets.detail.signers {
            h.managing = false;
            h.checking = true;
            h.list_cursors = std::mem::take(&mut h.cursors);
        }
    })
}

fn workspace(a: &App, tk: &Tk, h: &History, width: f32, roster: El) -> El {
    if a.wallets.detail.watch_script.is_some() {
        return roster;
    }
    let actions = pagination(tk, h);
    let history = col()
        .w_full()
        .key("wd-signer-history")
        .gap(tk.r(0.75))
        .child(
            row()
                .w_full()
                .center_y()
                .flex_wrap()
                .gap(tk.r(0.5))
                .child(ic(&I::HISTORY, tk.r(1.1), tk.muted_fg))
                .child(ui::card_title(tk, &t("connections:pro.records")))
                .child(rune::el().grow(1.))
                .child(check_payment(tk)),
        )
        .child(ui::helper(tk, &t("connections:pro.historyHelp")))
        .children(records(a, tk, h))
        .children((!actions.is_empty()).then(|| ui::dialog_footer(tk, actions)));
    if width >= tk.r(49.) {
        row()
            .w_full()
            .items_start()
            .gap(tk.section_gap())
            .child(roster.w((width * 0.44).clamp(tk.r(21.), tk.r(33.))))
            .child(history.w(0.).grow(1.))
    } else {
        col()
            .w_full()
            .gap(tk.card_gap())
            .child(roster)
            .child(history)
    }
}

fn return_to_list(a: &mut App) {
    if !visible(a) {
        return;
    }
    let Some(h) = &mut a.wallets.detail.signers else {
        return;
    };
    let mut cursors = std::mem::take(&mut h.list_cursors);
    let through = cursors.pop().unwrap_or(0);
    *h = History {
        serial: h.serial,
        inline: h.inline,
        managing: h.inline,
        cursors,
        ..Default::default()
    };
    page(a, Some(through));
}

pub(super) fn mount(a: &App, tk: &Tk, layer: &mut Vec<El>, width: f32) -> Option<El> {
    let h = a.wallets.detail.signers.as_ref()?;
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
        if !h.inline {
            return None;
        }
    }
    let show_result = h.verified && h.pending.is_none();
    let title = t(if show_result {
        "connections:proofs.result"
    } else if h.transaction.is_some() {
        "connections:workspace.transactionProof"
    } else {
        "connections:pro.history"
    });
    let mut items = vec![ui::dialog_header(
        tk,
        &title,
        &t(if show_result {
            "connections:proofs.resultHint"
        } else if h.transaction.is_some() {
            "connections:proofs.hint"
        } else {
            "connections:pro.historyHelp"
        }),
    )];
    let mut actions = vec![];
    if h.pending.is_some() && !h.export {
        items.push(ui::helper(tk, &t("connections:pro.checking")));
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
                    .signers
                    .get_or_insert_with(Default::default)
                    .name
            },
            false,
        ));
        items.push(ui::helper(tk, &t("connections:pro.renameHelp")));
        items.extend(local::editor(a, tk, fp, h.metadata));
        actions.push(
            action(tk, "signer-cancel", "common:actions.cancel")
                .on_press(|a: &mut App| page(a, Some(0))),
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
    } else if let Some(names) = h.data["names"].as_object() {
        if !h.verified && !h.checking && !h.inline {
            let tabs = [(false, "records"), (true, "keys")]
                .into_iter()
                .map(|(manage, key)| {
                    crate::ui::segment(
                        tk,
                        &format!("signer-tab-{key}"),
                        t(&format!("connections:pro.{key}")),
                        manage == h.managing,
                    )
                    .on_press(move |a: &mut App| {
                        if let Some(h) = &mut a.wallets.detail.signers {
                            h.managing = manage;
                        }
                    })
                })
                .collect();
            items.push(row().w_full().child(crate::ui::segmented(tk, tabs)));
        }
        if h.managing && !h.verified && !h.checking {
            if h.inline {
                items.clear();
            }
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
                        if let Some(h) = &mut a.wallets.detail.signers {
                            h.expanded_key = (!expanded).then(|| id.clone());
                        }
                    });

                #[cfg(feature = "pro")]
                let entry = if a.prefs.experimental_pro
                    && h.inline
                    && a.wallets.detail.watch_script.is_none()
                {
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
        } else if show_result {
            if let Some(id) = &h.transaction {
                items.push(transaction_id(a, tk, 0, id));
                actions.push(
                    action(tk, "signers-checks", "connections:proofs.showAll")
                        .on_press(|a: &mut App| page(a, Some(0))),
                );
            }
        } else if h.checking && !h.verified {
            actions.push(
                action(tk, "signer-back", "connections:pro.records").on_press(return_to_list),
            );
            let ready = txid(h.txid.text.trim()).is_some();
            let mut check = button(
                tk,
                "signer-verify",
                Variant::Outline,
                Size::Sm,
                None,
                &t("connections:pro.verifyAction"),
                ready,
            );
            if ready {
                check = check.on_press(verify);
            }
            if let Some(id) = &h.transaction {
                items.push(transaction_id(a, tk, 0, id));
                items.push(
                    row()
                        .w_full()
                        .center_y()
                        .gap(tk.r(0.7))
                        .child(
                            ui::helper(tk, &t("connections:pro.verifyPayment"))
                                .grow(1.)
                                .w(0.),
                        )
                        .child(check),
                );
            } else {
                items.push(ui::label(tk, &t("connections:pro.verifyPayment")));
                items.push(
                    row()
                        .w_full()
                        .center_y()
                        .gap(tk.r(0.5))
                        .child(
                            ui::input(
                                tk,
                                "signer-txid",
                                &h.txid,
                                &t("connections:draft.txid"),
                                &t("connections:draft.txid"),
                                |a| {
                                    &mut a
                                        .wallets
                                        .detail
                                        .signers
                                        .get_or_insert_with(Default::default)
                                        .txid
                                },
                                false,
                            )
                            .grow(1.0)
                            .w(0.0),
                        )
                        .child(check),
                );
            }
        }
        if !h.managing && (!h.checking || h.verified || h.transaction.is_some()) {
            if !h.verified && !h.checking && a.wallets.detail.watch_script.is_none() {
                actions.push(check_payment(tk));
            }
            items.extend(records(a, tk, h));
            actions.extend(pagination(tk, h));
        }
    }
    if let Some(error) = &h.error
        && !h.export
    {
        items.push(crate::ui::error_line(tk, error));
    }
    if h.pending.is_none() && (h.verified || h.data.is_null()) {
        actions.push(action(tk, "signers-all", "connections:pro.history").on_press(return_to_list));
    }
    if !actions.is_empty() {
        items.push(
            ui::dialog_footer(tk, actions)
                .key("signer-actions")
                .flex_wrap(),
        );
    }
    if h.inline {
        let roster = col().w_full().gap(tk.r(0.65)).children(items);
        if h.managing
            && (h.pending.is_none() || h.export)
            && h.editing.is_none()
            && h.data["names"].is_object()
        {
            return Some(
                workspace(a, tk, h, width, roster.key("wd-roster")).key("wd-signers-workspace"),
            );
        }
        let key = if h.pending.is_some() {
            "wd-signers-loading"
        } else if h.editing.is_some() {
            "wd-signers-edit"
        } else if show_result {
            "wd-signers-result"
        } else {
            "wd-signers-check"
        };
        return Some(roster.key(key));
    }
    ui::dialog(
        a,
        tk,
        layer,
        "wd-signers-dialog",
        tk.r(37.0),
        &title,
        col().w_full().gap(tk.r(0.75)).children(items),
        close,
    );
    None
}

mod provision;
use provision::{export, export_dialog};

pub(super) fn scene_manage(a: &mut App, config: bool) {
    scene(a);
    let Some(h) = &mut a.wallets.detail.signers else {
        return;
    };
    h.inline = true;
    h.managing = true;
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
    if let Some(h) = &mut a.wallets.detail.signers {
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
pub(super) fn scene(a: &mut App) {
    scene_receipts(a);
    if let Some(h) = &mut a.wallets.detail.signers {
        h.data["wallet"] = json!(a.wallets.detail.wallet);
        if let Some((id, txid)) = a
            .wallets
            .detail
            .txs
            .ready()
            .and_then(|rows| rows.iter().find_map(crate::wallets::payment_identity))
        {
            h.data["events"][0]["row"] = json!(id);
            h.data["events"][0]["txid"] = json!(txid);
        }
        h.data["events"][0]["checks"] = json!(2);
        h.data["events"].as_array_mut().unwrap().truncate(1);
    }
}
fn scene_receipts(a: &mut App) {
    let txid = "c09baa0404e2694e60b2506f71eecdb6d2fb6aafde0347a562bb0c9d46ebfc58";
    a.wallets.detail.signers = Some(History {
        data: json!({"required":2,"names":scene_names(),
        "events":[{"source":"witness","time":"2026-12-11T18:04:00Z","txid":txid,"wtxid":"1c3fb8d96e4a9270".repeat(4),"names":{"c7d82f40":"Alice","ad9b6af1":"Finance"}},
        {"source":"psbt","time":"2026-12-11T17:56:29Z","txid":txid,"names":{"c7d82f40":"Alice"}}]}),
        ..Default::default()
    });
}

pub(super) fn scene_transaction(a: &mut App) {
    scene_receipts(a);
    if let Some(h) = &mut a.wallets.detail.signers {
        h.transaction = h.data["events"][0]["txid"].as_str().map(str::to_owned);
        h.txid = TextEdit::new(h.transaction.as_deref().unwrap_or_default());
        h.checking = true;
    }
}

pub(super) fn scene_result(a: &mut App) {
    scene_transaction(a);
    if let Some(h) = &mut a.wallets.detail.signers {
        h.verified = true;
        h.inline = true;
        h.data["events"].as_array_mut().unwrap().truncate(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Privacy, Route,
        tests::{answer, answer_error, drop_answers, inject_ticket, quiet_app},
    };

    pub(super) fn history() -> App {
        let mut a = quiet_app();
        a.prefs.experimental_pro = cfg!(feature = "pro");
        a.route = Route("/connections/w".into());
        a.prefs.privacy = Privacy::Normal;
        let d = &mut a.wallets.detail;
        d.wallet = "w".into();
        d.generation = a.book_generation;
        d.signers = Some(History {
            serial: 12,
            inline: true,
            managing: true,
            cursors: vec![93, 82],
            data: json!({"wallet":"w","policy":"original","names":{"aa0000bb":"Finance"},
                "events":[{"txid":"ab".repeat(32),"row":"exact","checks":2}]}),
            ..Default::default()
        });
        a
    }

    pub(super) fn pending(a: &mut App) -> String {
        let id = a
            .pending
            .iter()
            .find(|(_, (tag, _, _))| *tag == TAG)
            .unwrap()
            .0
            .clone();
        drop_answers(a);
        id
    }

    #[test]
    fn payment_link_opens_only_the_current_unique_observation_and_keeps_the_list() {
        for case in [
            "match", "privacy", "reopen", "wallet", "payment", "row", "missing", "edit", "refresh",
        ] {
            let mut a = history();
            let h = a.wallets.detail.signers.as_mut().unwrap();
            match case {
                "privacy" => a.prefs.privacy = Privacy::HideAmounts,
                "reopen" => h.serial = 18,
                "wallet" => h.data["wallet"] = json!("sibling"),
                "payment" => h.data["events"][0]["txid"] = json!("fe".repeat(32)),
                "row" => h.data["events"][0]["row"] = json!("other"),
                "missing" => h.data["events"][0]["row"] = Value::Null,
                "edit" => h.editing = Some("aa0000bb".into()),
                "refresh" => a.book_generation += 1,
                _ => {}
            }
            open_payment(&mut a, 12, &"ab".repeat(32), "exact");
            let opened = a.detail.open.as_ref().map(|o| o.query.as_str());
            assert_eq!(opened, (case == "match").then_some("exact"), "{case}");
            assert_eq!(a.wallets.detail.signers.as_ref().unwrap().cursors, [93, 82]);
            assert!(a.sent.iter().all(|(k, _)| k != SIGNERS));
        }
    }

    #[test]
    fn opening_checks_and_returning_preserves_the_payment_list_cursor() {
        let mut a = history();
        let txid = "ab".repeat(32);
        open_checks(&mut a, &txid);
        let (_, sent) = a.sent.iter().find(|(k, _)| k == SIGNERS).unwrap();
        assert_eq!(sent["action"], "list");
        assert_eq!(sent["txid"], txid);
        assert!(sent.get("through").is_none());
        let id = pending(&mut a);
        answer(
            &mut a,
            &id,
            SIGNERS,
            json!({"wallet":"w","policy":"original","names":{},"events":[]}),
        );
        a.pump();
        return_to_list(&mut a);
        let (_, sent) = a.sent.iter().rev().find(|(k, _)| k == SIGNERS).unwrap();
        assert_eq!(sent["action"], "transactions");
        assert_eq!(sent["through"], 82);
        assert!(sent.get("txid").is_none());
        let h = a.wallets.detail.signers.as_ref().unwrap();
        assert!(h.inline && h.managing);
        assert_eq!(h.cursors, [93, 82]);
    }

    #[test]
    fn local_recheck_is_bound_to_the_displayed_policy_and_only_keeps_compatible_evidence() {
        for code in [
            "signature_sync_required",
            "signature_mixed_keys",
            "signature_invalid",
            "draft_stale",
            "stale_context",
        ] {
            let mut a = history();
            let h = a.wallets.detail.signers.as_mut().unwrap();
            h.transaction = Some("ab".repeat(32));
            h.txid = TextEdit::new("ab".repeat(32));
            h.managing = false;
            h.checking = true;
            verify(&mut a);
            let (_, sent) = a.sent.iter().find(|(k, _)| k == SIGNERS).unwrap();
            assert_eq!(sent["action"], "verify");
            assert_eq!(sent["policy"], "original");
            let id = pending(&mut a);
            answer_error(
                &mut a,
                &id,
                json!({"code":code,"message":"could not verify"}),
            );
            a.pump();
            let h = a.wallets.detail.signers.as_ref().unwrap();
            assert!(!h.verified);
            assert_eq!(h.data.is_object(), code.starts_with("signature_"), "{code}");
            assert_eq!(
                h.error == Some(t("connections:proofs.sync")),
                code == "signature_sync_required"
            );
            assert_eq!(
                h.error == Some(t("connections:proofs.mixedKeys")),
                code == "signature_mixed_keys"
            );
            assert_eq!(h.cursors, [93, 82]);
        }
    }

    #[test]
    fn recheck_shows_only_the_exact_result_until_the_user_requests_the_history() {
        for case in ["matching", "another", "proposal", "many", "empty"] {
            let mut a = history();
            let payment = "ab".repeat(32);
            let h = a.wallets.detail.signers.as_mut().unwrap();
            h.transaction = Some(payment.clone());
            h.txid = TextEdit::new(payment.to_uppercase());
            h.managing = false;
            h.checking = true;
            verify(&mut a);
            let id = pending(&mut a);
            let receipt = json!({"source":"witness","txid":payment,"time":"2026-03-20T13:00:15Z",
                "names":{"aa0000bb":"Finance"}});
            let mut data = json!({"wallet":"w","policy":"original","required":1,
                "names":{"aa0000bb":"Finance"},"events":[receipt]});
            match case {
                "another" => data["events"][0]["txid"] = json!("01".repeat(32)),
                "proposal" => data["events"][0]["source"] = json!("psbt"),
                "many" => data["events"].as_array_mut().unwrap().push(receipt.clone()),
                "empty" => data["events"] = json!([]),
                _ => {}
            }
            answer(&mut a, &id, SIGNERS, data.clone());
            a.pump();
            let h = a.wallets.detail.signers.as_ref().unwrap();
            assert_eq!(h.verified, case == "matching");
            assert!(h.pending.is_none());
            if case == "matching" {
                assert_eq!(h.data, data);
                assert!(h.cursors.is_empty());
                page(&mut a, Some(0));
                let (_, sent) = a.sent.iter().rev().find(|(k, _)| k == SIGNERS).unwrap();
                assert_eq!(sent["action"], "list");
                assert_eq!(sent["txid"], payment);
                assert!(sent.get("through").is_none());
            } else {
                assert!(h.data.is_null());
                assert!(h.error.is_some());
            }
        }
    }

    #[test]
    fn only_a_complete_transaction_id_can_be_checked() {
        assert_eq!(txid(&"AB".repeat(32)), Some("ab".repeat(32)));
        assert!(txid(&"ab".repeat(31)).is_none());
        assert!(txid(&"gz".repeat(32)).is_none());
    }

    #[test]
    fn history_preserves_names_and_distinguishes_psbt_quorum_from_witness() {
        fn view(a: &App, _: &mut rune::Cx<App>) -> El {
            let h = a.wallets.detail.signers.as_ref().unwrap();
            rune_kit::root(col().w_full().children(records(a, &a.tk(), h)), vec![])
        }
        let mut rt = rune::App::new(rune::AppSpec::new(
            "signatures",
            (500., 800.),
            quiet_app,
            view,
        ))
        .headless_runtime((500., 800.), rune::Env::new(true, 1.));
        scene_receipts(&mut rt.state);
        let h = rt.state.wallets.detail.signers.as_mut().unwrap();
        h.data["names"]["c7d82f40"] = json!("Renamed");
        let mut full = h.data["events"][0].clone();
        full["source"] = json!("psbt");
        h.data["events"].as_array_mut().unwrap().push(full);
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        let elements = rt.elements();
        let count = |s: &str| {
            elements
                .iter()
                .filter(|el| el.text.as_deref() == Some(s))
                .count()
        };
        assert_eq!(count("Renamed"), 0);
        assert_eq!(count("Alice"), 3);
        assert_eq!(count(&t("connections:workspace.partial")), 1);
        assert_eq!(count(&t("connections:pro.psbt")), 1);
        assert_eq!(count(&t("connections:pro.synced")), 1);
        assert_eq!(count("wtxid 1c3fb8d9…6e4a9270"), 1);

        rt.update(|a, _| {
            let h = a.wallets.detail.signers.as_mut().unwrap();
            h.data["events"].as_array_mut().unwrap().truncate(1);
            h.data["events"][0]["checks"] = json!(2);
            h.data["events"][0]["other_signers"] = json!("witness");
        });
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        let elements = rt.elements();
        let has = |s: &str| elements.iter().any(|e| e.text.as_deref() == Some(s));
        assert!(has(&t("connections:proofs.differentWitnesses")));
        assert!(has(&crate::i18n::tc("connections:proofs.count", 2, &[])));
        assert!(!has("Alice"));
        assert!(!has(&t("connections:pro.synced")));
    }

    #[test]
    fn details_retains_only_the_current_wallet_keys() {
        for case in [
            "visible",
            "masked",
            "locked",
            "refreshed",
            "other",
            "wrong",
            "overview",
            "bad-key",
        ] {
            let mut a = history();
            let d = &mut a.wallets.detail;
            d.signers = None;
            d.tab = super::super::Tab::Details;
            d.policy = Policy::Ready {
                required: 1,
                total: 1,
            };
            assert!(request_roster(&mut a));
            assert!(!request_roster(&mut a));
            let id = a
                .pending
                .iter()
                .find(|(_, (tag, _, _))| *tag == ROSTER)
                .unwrap()
                .0
                .clone();
            drop_answers(&mut a);
            match case {
                "masked" => a.prefs.privacy = Privacy::HideAll,
                "locked" => a.locked = true,
                "refreshed" => a.book_generation += 1,
                "other" => a.route = Route("/connections/b".into()),
                "overview" => a.wallets.detail.tab = super::super::Tab::Overview,
                _ => {}
            }
            let mut data = json!({"wallet":"w","required":1,"names":{"aa0000bb":"Finance"}});
            if case == "wrong" {
                data["wallet"] = json!("other");
            }
            if case == "bad-key" {
                data["names"] = json!({"invalid":"Name"});
            }
            answer(&mut a, &id, super::super::INSPECTION, data);
            a.pump();
            assert!(a.read(super::super::INSPECTION).is_none());
            assert_eq!(
                matches!(&a.wallets.detail.roster,Roster::Ready(names) if names["aa0000bb"]=="Finance"),
                case == "visible",
                "{case}"
            );
            a.wallets.detail.tab = super::super::Tab::Overview;
            assert!(!request_roster(&mut a));
            assert!(matches!(a.wallets.detail.roster, Roster::Idle));
        }
    }

    #[test]
    fn wallet_summary_is_private_and_bound_to_the_visible_wallet() {
        let kind = POLICY;
        for condition in [
            "visible",
            "masked",
            "locked",
            "switched",
            "refreshed",
            "left",
            "wrong-wallet",
        ] {
            let mut a = quiet_app();
            a.route = Route("/connections/w".into());
            a.prefs.privacy = Privacy::Normal;
            let (id, ticket) = inject_ticket(&mut a, kind, "wallets.detail.policy");
            let d = &mut a.wallets.detail;
            d.generation = a.book_generation;
            d.wallet = "w".into();
            d.policy = Policy::Pending(ticket);
            match condition {
                "masked" => a.prefs.privacy = Privacy::HideAmounts,
                "locked" => a.locked = true,
                "switched" => a.route = Route("/connections/other".into()),
                "refreshed" => a.book_generation += 1,
                "left" => d.leave(),
                _ => {}
            }
            let wallet = if condition == "wrong-wallet" {
                "other"
            } else {
                "w"
            };
            answer(
                &mut a,
                &id,
                kind,
                json!({"wallet":wallet,"required":1,"total":1,"names":{"aa00bb11":"Finance"}}),
            );
            a.pump();
            assert!(a.read(kind).is_none());
            if condition == "visible" {
                assert!(matches!(
                    &a.wallets.detail.policy,
                    Policy::Ready {
                        required: 1,
                        total: 1
                    }
                ));
                a.wallets.detail.selected.insert("test:0".into(), 42);
                super::super::addresses::scene(&mut a);
                #[cfg(feature = "pro")]
                super::super::draft::scene_address(&mut a, 1);
                a.prefs.privacy = Privacy::HideAll;
                assert!(poll(&mut a, &mut rune::Tx::default()));
                assert!(a.wallets.detail.selected.is_empty());
                #[cfg(feature = "pro")]
                assert!(a.wallets.detail.draft.is_none());
                assert_eq!(a.wallets.detail.tab, super::super::Tab::Transactions);
            }
            assert!(
                !matches!(a.wallets.detail.policy, Policy::Ready { .. }),
                "{condition}"
            );
        }
    }

    #[test]
    fn only_a_successful_current_file_export_records_a_local_event() {
        for case in ["success", "exists", "stale", "masked"] {
            let mut a = history();
            local::fixture(&mut a);
            let dir = crate::persist::file::temp_dir("check-export");
            local::enable_exports(&mut a);
            let output = dir.join("private-filename.txt");
            if case == "exists" {
                std::fs::write(&output, "original").unwrap();
            }
            let kind = crate::wallets::pro::CONFIG;
            let (id, ticket) = inject_ticket(&mut a, kind, TAG);
            let h = a.wallets.detail.signers.as_mut().unwrap();
            h.pending = Some(ticket);
            h.export = true;
            h.save = Some((output.clone(), provision::Payload::Field("descriptor")));
            let policy = if case == "stale" { "b" } else { "a" }.repeat(64);
            if case == "masked" {
                a.prefs.privacy = Privacy::HideAll;
            }
            answer(
                &mut a,
                &id,
                kind,
                json!({"wallet":"w","policy":policy,"descriptor":"public material"}),
            );
            a.pump();
            let edits = local::sent(&a);
            let raw = json!(edits).to_string();
            assert!(!raw.contains("private-filename") && !raw.contains("public material"));
            assert_eq!(edits.len(), usize::from(case == "success"), "{case}");
            match case {
                "success" => {
                    assert_eq!(std::fs::read_to_string(output).unwrap(), "public material");
                    assert_eq!(edits[0]["edit"]["Export"]["format"], "Branches");
                }
                "exists" => assert_eq!(std::fs::read_to_string(output).unwrap(), "original"),
                _ => assert!(!output.exists()),
            }
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn public_exports_require_the_original_wallet_and_policy_and_stay_out_of_reads() {
        let kind = crate::wallets::pro::CONFIG;
        for scenario in ["normal", "masked", "stale", "switched"] {
            let mut a = quiet_app();
            a.route = Route("/connections/w".into());
            a.locked = false;
            a.prefs.privacy = Privacy::Normal;
            let (id, ticket) = inject_ticket(&mut a, kind, TAG);
            let d = &mut a.wallets.detail;
            d.generation = a.book_generation;
            d.wallet = "w".into();
            d.signers = Some(History {
                pending: Some(ticket),
                data: json!({"policy":"original"}),
                export: true,
                ..Default::default()
            });
            if scenario == "masked" {
                a.prefs.privacy = Privacy::HideAll;
            }
            if scenario == "switched" {
                a.route = Route("/connections/other".into());
            }
            let policy = if scenario == "stale" {
                "changed"
            } else {
                "original"
            };
            answer(
                &mut a,
                &id,
                kind,
                json!({"wallet":"w","policy":policy,"descriptor":"public material","names":{}}),
            );
            a.pump();
            assert!(a.read(kind).is_none());
            assert_eq!(
                a.wallets
                    .detail
                    .signers
                    .as_ref()
                    .is_some_and(|h| h.config["descriptor"].is_string()),
                scenario == "normal",
                "{scenario}"
            );
        }
    }

    #[test]
    fn names_stay_in_the_active_dialog_and_never_enter_shared_reads() {
        let mut a = quiet_app();
        for condition in [
            "visible",
            "masked",
            "locked",
            "switched",
            "refreshed",
            "closed",
        ] {
            a.route = Route("/connections/w".into());
            a.prefs.privacy = Privacy::Normal;
            a.locked = false;
            let (id, ticket) = inject_ticket(&mut a, SIGNERS, TAG);
            let d = &mut a.wallets.detail;
            d.generation = a.book_generation;
            d.wallet = "w".into();
            d.signers = Some(History {
                pending: Some(ticket),
                ..Default::default()
            });
            match condition {
                "masked" => a.prefs.privacy = Privacy::HideAll,
                "locked" => a.locked = true,
                "switched" => a.route = Route("/connections/other".into()),
                "refreshed" => a.book_generation += 1,
                "closed" => close(&mut a),
                _ => {}
            }
            answer(
                &mut a,
                &id,
                SIGNERS,
                json!({"wallet":"w","names":{"deadbeef":"Finance"}}),
            );
            a.pump();
            assert!(a.read(SIGNERS).is_none());
            if condition == "visible" {
                edit(&mut a, "deadbeef");
                assert_eq!(
                    a.wallets.detail.signers.as_ref().unwrap().name.text,
                    "Finance"
                );
                a.prefs.privacy = Privacy::HideAll;
                assert!(poll(&mut a, &mut rune::Tx::default()));
            }
            assert!(a.wallets.detail.signers.is_none(), "{condition}");
        }
    }
}
