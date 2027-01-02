//! The page's actions, as `ConnectionDetailView` runs them: `onSync` (Refresh / Full rescan /
//! the empty states' Refresh; network egress, only ever from a press), the edit / remove /
//! reveal submits, the import rollback, and opening a UTXO's transaction.

use rune::TextEdit;
use serde_json::{Map, Value, json};

use super::{CLEAR_BACKEND, EditForm, MAX_GAP_LIMIT, REVEAL_ACK, Rollback, s};
use crate::app::{App, Reply, ToastTone};
use crate::i18n::{t, tr};
use crate::settings::certtrust::{problem_from_code, problem_from_text};
use crate::wallets::conn::Conn;

pub(super) fn conn(app: &App) -> Option<Conn> {
    crate::wallets::conn::find(app, &app.wallets.detail.wallet)
}

/// `BARE_XPUB_SCRIPT_TYPES`, modern first.
pub const SCRIPT_TYPES: [&str; 4] = ["p2wpkh", "p2sh-p2wpkh", "p2pkh", "p2tr"];

pub fn script_type_label(v: &str) -> String {
    t(match v {
        "p2wpkh" => "connections:add.descriptor.scriptType.p2wpkh",
        "p2sh-p2wpkh" => "connections:add.descriptor.scriptType.p2shp2wpkh",
        "p2pkh" => "connections:add.descriptor.scriptType.p2pkh",
        _ => "connections:add.descriptor.scriptType.p2tr",
    })
}

/// The script types the wallet watches, canonical order (non-empty only for xpub wallets).
pub fn wallet_script_types(app: &App, c: &Conn) -> Vec<String> {
    let have: Vec<String> = super::wallet_detail(app, c)
        .and_then(|w| w.get("script_types"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    SCRIPT_TYPES
        .iter()
        .filter(|v| have.iter().any(|h| h == *v))
        .map(|v| v.to_string())
        .collect()
}

/// `detectWalletMaterial`: (kind, label, hint), the label and hint translated (the setup
/// form's detector).
pub fn detect_material(value: &str) -> (&'static str, String, Option<String>) {
    use crate::wallets::add::libs::wallet_material::{Kind, detect};
    let d = detect(value);
    let kind = match d.kind {
        Kind::Empty => "empty",
        Kind::DescriptorJson => "descriptor-json",
        Kind::Bsms => "bsms",
        Kind::Descriptor => "descriptor",
        Kind::Slip132 => "slip132",
        Kind::BareXpub => "bare-xpub",
        Kind::Unknown => "unknown",
    };
    (kind, d.label, d.hint)
}

/// `editConfigKindForConnection`.
pub fn edit_kind(c: &Conn) -> Option<&'static str> {
    let source = c.sync_source.as_deref().unwrap_or("");
    let mode = c.sync_mode.as_deref().unwrap_or("");
    let fmt = c.source_format.as_deref().unwrap_or("");
    if c.kind == "btcpay" || source == "btcpay" || mode == "btcpay" {
        return Some("btcpay");
    }
    if c.kind == "descriptor" || c.kind == "xpub" {
        return Some("descriptor");
    }
    if mode == "file_import"
        || !fmt.is_empty()
        || matches!(c.kind.as_str(), "river" | "phoenix" | "csv")
    {
        return Some("file-wallet");
    }
    None
}

/// `isWalletLiveBackendSource`.
pub fn live_backend_source(app: &App, c: &Conn) -> bool {
    let mode = super::sync_mode(app, c);
    matches!(
        mode.as_str(),
        "backend_descriptor" | "backend_addresses" | "backend_silent_payment"
    ) || matches!(
        c.kind.as_str(),
        "descriptor" | "xpub" | "address" | "samourai"
    )
}

/// `backendOptionChain`.
fn backend_chain(b: &Value) -> String {
    if let Some(c) = s(b, "chain") {
        return c.trim().to_lowercase();
    }
    let name = s(b, "name").unwrap_or("").trim().to_lowercase();
    if name == "liquid" || name == "liquid-blockstream" {
        "liquid".into()
    } else {
        "bitcoin".into()
    }
}

/// `liveBackendOptions`: the wallet chain's backends, no BTCPay / Lightning.
pub fn live_backends(app: &App, c: &Conn) -> Vec<Value> {
    let chain = super::wallet_chain(app, c);
    app.wallets
        .detail
        .backends
        .iter()
        .filter(|b| {
            let kind = s(b, "kind").unwrap_or("").trim().to_lowercase();
            !matches!(kind.as_str(), "btcpay" | "coreln" | "lnd") && backend_chain(b) == chain
        })
        .cloned()
        .collect()
}

pub fn btcpay_backends(app: &App) -> Vec<Value> {
    app.wallets
        .detail
        .backends
        .iter()
        .filter(|b| s(b, "kind") == Some("btcpay"))
        .cloned()
        .collect()
}

/// `backendOptionLabel`.
pub fn backend_label(b: &Value) -> String {
    if let Some(label) = crate::core_rpc::option_label(b) {
        return label;
    }
    let name = s(b, "name").unwrap_or("");
    let label = s(b, "display_name")
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .unwrap_or(name);
    if label == name {
        label.to_owned()
    } else {
        format!("{label} ({name})")
    }
}

/// `canClearLiveBackend`.
pub fn can_clear_backend(app: &App, c: &Conn) -> bool {
    live_backend_source(app, c)
        && super::wallet_chain(app, c) != "liquid"
        && super::wallet_detail(app, c)
            .and_then(|w| w.get("backend"))
            .and_then(|b| s(b, "source"))
            == Some("explicit")
}

/// `effectiveEditBackendKind`.
pub fn effective_backend_kind(app: &App, c: &Conn, e: &EditForm) -> Option<String> {
    let opts = live_backends(app, c);
    let selected = if e.backend == CLEAR_BACKEND {
        opts.iter()
            .find(|b| b.get("is_default").and_then(Value::as_bool) == Some(true))
    } else {
        opts.iter()
            .find(|b| s(b, "name") == Some(e.backend.as_str()))
    };
    match selected {
        Some(b) => s(b, "kind").map(str::to_owned),
        None if e.backend.is_empty() => super::wallet_detail(app, c)
            .and_then(|w| w.get("backend"))
            .and_then(|b| s(b, "kind"))
            .map(str::to_owned),
        None => None,
    }
}

/// `btcpayProvenanceRouteKey`.
pub fn route_key(r: &Value) -> String {
    format!(
        "{}\u{0}{}\u{0}{}",
        s(r, "backend").unwrap_or(""),
        s(r, "store_id").unwrap_or(""),
        s(r, "payment_method_id").unwrap_or("")
    )
}

pub fn provenance_routes(app: &App, c: &Conn) -> Vec<Value> {
    super::wallet_detail(app, c)
        .and_then(|w| w.get("btcpay_provenance"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

pub fn is_deprecated(app: &App, c: &Conn) -> bool {
    super::wallet_detail(app, c)
        .and_then(|w| w.get("deprecated"))
        .and_then(Value::as_bool)
        .unwrap_or(c.deprecated)
}

fn birthday_of(app: &App, c: &Conn) -> String {
    super::wallet_detail(app, c)
        .and_then(|w| s(w, "birthday"))
        .map(|b| b.chars().take(10).collect())
        .unwrap_or_default()
}

// ---- Sync -----------------------------------------------------------------------------------

const CHECKED_SYNC: &str = "ui.wallets.sync_checked";

pub(super) fn supports_checked_sync(app: &App) -> bool {
    app.daemon_error.is_none()
        && app
            .daemon_ready
            .as_ref()
            .and_then(|ready| ready["supported_kinds"].as_array())
            .is_some_and(|kinds| kinds.iter().any(|kind| kind == CHECKED_SYNC))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sync {
    WalletOnly,
    Refresh,
    Rescan,
}

pub(super) struct Reconnect {
    ticket: crate::app::Ticket,
    mode: Sync,
    scope: Value,
    target: SyncTarget,
}

pub(super) struct SyncTarget {
    wallet: String,
    label: String,
    backend: Value,
    birthday: Value,
}

impl SyncTarget {
    fn new(c: &Conn, row: &Value) -> Self {
        Self {
            wallet: c.id.clone(),
            label: c.label.clone(),
            backend: row["backend"].clone(),
            birthday: row["birthday"].clone(),
        }
    }

    fn matches(&self, row: &Value) -> bool {
        row["id"] == self.wallet
            && row["label"] == self.label
            && row["backend"] == self.backend
            && row["birthday"] == self.birthday
    }

    fn current(&self, app: &App) -> bool {
        super::current(app).is_some_and(|c| {
            c.id == self.wallet
                && c.label == self.label
                && super::wallet_detail(app, &c).is_some_and(|row| self.matches(row))
        })
    }
}

fn after_reconnect(app: &mut App, r: &Reply) {
    let Some(mut pending) = app.wallets.detail.reconnect.take() else {
        return;
    };
    if !pending.ticket.answers(app)
        || pending.scope != app.expected_scope()
        || app.locked
        || super::switching_book(app)
        || app.wallets.detail.wallet != pending.target.wallet
        || crate::wallets::route_id(app).as_deref() != Some(pending.target.wallet.as_str())
    {
        return;
    }
    if let Some(error) = &r.error {
        app.wallets.detail.sync_error = Some(error.clone());
    } else if !supports_checked_sync(app) {
        app.wallets.detail.sync_error = Some(t("connections:detail.sync.checkedSyncRequired"));
    } else if r.kind == "ui.network.offline" && r.data["environment_blocked"] != false {
        app.wallets.detail.sync_error = Some(t("chrome:network.offlineMode.environment"));
    } else if r.kind == "ui.network.offline" && r.data["offline"] != false {
        app.wallets.detail.sync_error = Some(t("chrome:network.offlineMode.on"));
    } else if !pending.target.current(app) {
        app.wallets.detail.sync_error = Some(t("connections:detail.sync.reconnectInterrupted"));
    } else if pending.mode == Sync::Rescan && r.kind == "ui.network.offline" {
        // A rescan can probe Core by name before checked sync. Confirm the
        // assignment with the replacement daemon before contacting that node.
        pending.ticket = app.send_ticket(
            "ui.wallets.list",
            json!({"expected_scope": pending.scope}),
            "wallets.detail.reconnect",
        );
        app.wallets.detail.reconnect = Some(pending);
    } else {
        // A revision can arrive before the offline reply in the same pump.
        // Start the page's normal local re-reads before checking enablement.
        super::follow_generation(app);
        let confirmed = pending.mode != Sync::Rescan
            || r.data["wallets"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(|row| pending.target.matches(row)));
        if confirmed && super::menu::Availability::of(app).enabled(super::menu::Action::Sync) {
            request_sync(app, pending.mode);
        } else {
            app.wallets.detail.sync_error = Some(t("connections:detail.sync.reconnectInterrupted"));
        }
    }
}

pub(super) fn sync_current(app: &mut App) {
    request_sync(app, Sync::WalletOnly);
}

/// `onSync`: the Refresh button, Full rescan, and the empty states' Refresh. Network egress.
pub fn sync(app: &mut App, force_full: bool) {
    request_sync(
        app,
        if force_full {
            Sync::Rescan
        } else {
            Sync::Refresh
        },
    );
}

fn request_sync(app: &mut App, mode: Sync) {
    let Some(c) = conn(app) else { return };
    if super::exchange_kind(app, &c).is_some() {
        // Exchange wallets sync from their exchange through the sync card's own request.
        return;
    }
    if super::backend_required(app, &c) {
        app.wallets.detail.sync_error = Some(t("connections:detail.sync.backendRequiredBody"));
        app.wallets.detail.cert_problem = None;
        return;
    }
    if app.wallets.detail.syncing
        || app.wallets.detail.core_testing
        || app.busy.syncing
        || app.wallets.detail.reconnect.is_some()
    {
        return;
    }
    if app
        .wallets
        .detail
        .asked
        .iter()
        .any(|a| a.wallet == c.id && changes_wallet(a.tag))
    {
        app.wallets.detail.sync_error = Some(t("connections:detail.sync.reconnectInterrupted"));
        return;
    }
    if app.daemon_error.is_some() && mode != Sync::WalletOnly {
        // A local read restarts the supervisor. Its reply follows the new
        // daemon.ready and confirms the book and offline policy before sync.
        if app.locked || super::switching_book(app) {
            return;
        }
        let scope = app.expected_scope();
        let ticket = app.send_ticket(
            "ui.network.offline",
            json!({"expected_scope": scope}),
            "wallets.detail.reconnect",
        );
        app.wallets.detail.cert_problem = None;
        app.wallets.detail.sync_error = None;
        app.wallets.detail.reconnect = Some(Box::new(Reconnect {
            ticket,
            scope,
            mode,
            target: SyncTarget::new(&c, super::wallet_detail(app, &c).unwrap_or(&Value::Null)),
        }));
        return;
    }
    if !supports_checked_sync(app) {
        app.wallets.detail.sync_error = Some(t("connections:detail.sync.checkedSyncRequired"));
        app.wallets.detail.cert_problem = None;
        return;
    }
    if mode == Sync::Rescan
        && let Some(row) = super::wallet_detail(app, &c)
        && s(&row["backend"], "kind") == Some("bitcoinrpc")
        && let Some(backend) = s(&row["backend"], "name")
    {
        // A rescan through Bitcoin Core first checks the node can cover the wallet's history.
        let target = SyncTarget::new(&c, row);
        if !target.matches(row) {
            app.wallets.detail.sync_error = Some(t("connections:detail.sync.reconnectInterrupted"));
            return;
        }
        let mut args = json!({"backend": backend, "expected_scope": app.expected_scope()});
        if let Some(b) = s(row, "birthday") {
            args["birthday"] = json!(b);
        }
        if app
            .send(
                "ui.backends.bitcoinrpc.test",
                args,
                "wallets.detail.core_test",
            )
            .is_some()
        {
            app.wallets.detail.core_testing = true;
            app.wallets.detail.core_test_wallet = Some(Box::new(target));
        }
        return;
    }
    start_sync(app, &c, mode);
}

fn start_sync(app: &mut App, c: &Conn, mode: Sync) {
    app.wallets.detail.sync_error = None;
    app.wallets.detail.cert_problem = None;
    let mut args = json!({
        "wallet": c.label,
        "expected_wallet_id": c.id,
        "force_full": mode == Sync::Rescan,
        "process_journals": mode != Sync::WalletOnly
    });
    args["expected_scope"] = app.expected_scope();
    let tag = match mode {
        Sync::Rescan => "wallets.detail.sync_full",
        Sync::Refresh => "wallets.detail.sync",
        Sync::WalletOnly => super::WALLET_ONLY_SYNC,
    };
    if app.send(CHECKED_SYNC, args, tag).is_some() {
        app.wallets.detail.syncing = true;
        app.wallets.detail.sync_wallet = Some(c.id.clone());
    }
}

/// The wallet's own result (`describeWalletSyncResult`): its sentence, then the journal step's
/// ("Journals updated; 2 transactions in quarantine."), and whether it did not fail.
pub fn sync_result_message(r: &Value, label: &str) -> (bool, String) {
    let results = r
        .get("results")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let res = results.iter().find(|x| s(x, "wallet") == Some(label));
    let status = res.and_then(|x| s(x, "status")).unwrap_or("error");
    (
        status != "error",
        crate::shell::maint::describe_wallet_sync(res, label, &r["journals"]),
    )
}

// ---- Edit / delete / reveal -----------------------------------------------------------------

fn edit_text(s: &str) -> TextEdit {
    TextEdit::new(s)
}

/// `openEditDialog`.
pub fn open_edit(app: &mut App) {
    let Some(c) = conn(app) else { return };
    let mut label = edit_text(&c.label);
    label.focused = true;
    let form = EditForm {
        label,
        script_types: super::wallet_detail(app, &c)
            .and_then(|w| w.get("script_types"))
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default(),
        gap: edit_text(&c.gap.map(|g| format!("{}", g as i64)).unwrap_or_default()),
        birthday: edit_text(&birthday_of(app, &c)),
        ..EditForm::default()
    };
    let d = &mut app.wallets.detail;
    d.menu = false;
    d.dialogs += 1;
    d.edit = Some(EditForm {
        serial: d.dialogs,
        ..form
    });
}

pub fn open_delete(app: &mut App) {
    let Some(c) = conn(app) else { return };
    let scope = app.expected_scope();
    let d = &mut app.wallets.detail;
    d.menu = false;
    d.dialogs += 1;
    d.delete = Some(super::DeleteForm {
        wallet: c.id,
        label: c.label,
        scope,
        serial: d.dialogs,
        ..Default::default()
    });
}

pub fn open_reveal(app: &mut App) {
    let d = &mut app.wallets.detail;
    d.menu = false;
    d.dialogs += 1;
    d.reveal = Some(super::RevealForm {
        serial: d.dialogs,
        ..Default::default()
    });
}

fn changes_wallet(tag: &str) -> bool {
    matches!(tag, "wallets.detail.update" | "wallets.detail.delete")
}

/// Records a wallet write just sent from dialog opening `serial`.
fn asked(app: &mut App, tag: &'static str, c: &Conn, next_label: String, serial: u64) {
    let d = &mut app.wallets.detail;
    // The write may run before a rescan even if its reply arrives later.
    // Retire the continuation now, while the page still shows the old row.
    if changes_wallet(tag)
        && d.wallet == c.id
        && (d.reconnect.is_some() || d.core_test_wallet.is_some())
    {
        d.reconnect = None;
        d.core_test_wallet = None;
        d.sync_error = Some(t("connections:detail.sync.reconnectInterrupted"));
    }
    d.asked.push_back(super::Asked {
        tag,
        wallet: c.id.clone(),
        label: c.label.clone(),
        next_label,
        serial,
    });
}

/// The oldest write in flight with reply tag `tag`.
fn take_asked(app: &mut App, tag: &str) -> Option<super::Asked> {
    let q = &mut app.wallets.detail.asked;
    let i = q.iter().position(|a| a.tag == tag)?;
    q.remove(i)
}

fn edit_error(app: &mut App, msg: String) {
    if let Some(e) = app.wallets.detail.edit.as_mut() {
        e.error = Some(msg);
    }
}

fn auth(app: &App, passphrase: &str, ack_key: &str, ack: &str) -> Value {
    if super::encrypted(app) {
        json!({"passphrase_secret": passphrase})
    } else {
        json!({ ack_key: ack })
    }
}

/// `onEditSubmit`.
pub fn submit_edit(app: &mut App) {
    let Some(c) = conn(app) else { return };
    let Some(e) = app.wallets.detail.edit.as_ref() else {
        return;
    };
    if e.pending {
        return;
    }
    if e.label.text.trim().is_empty() {
        return edit_error(app, t("connections:detail.edit.errorEnterLabel"));
    }
    let mut args = match edit_request(app, &c, e) {
        Ok(request) => request,
        Err(message) => return edit_error(app, message),
    };
    args.insert("expected_wallet_id".into(), json!(c.id));
    args.insert("expected_scope".into(), app.expected_scope());
    let (next, serial) = app
        .wallets
        .detail
        .edit
        .as_ref()
        .map(|e| (e.label.text.trim().to_owned(), e.serial))
        .unwrap_or_default();
    if app
        .send(
            "ui.wallets.update",
            Value::Object(args),
            "wallets.detail.update",
        )
        .is_some()
    {
        asked(app, "wallets.detail.update", &c, next, serial);
        app.wallets.detail.date_picker = None;
        app.wallets.detail.select = None;
        if let Some(e) = app.wallets.detail.edit.as_mut() {
            e.error = None;
            e.pending = true;
        }
    }
}

fn edit_request(app: &App, c: &Conn, e: &EditForm) -> Result<Map<String, Value>, String> {
    let next_label = e.label.text.trim().to_owned();
    let kind = edit_kind(c);
    let label_changed = next_label != c.label;
    let material = e.material.text.trim().to_owned();
    let gap_text = e.gap.text.trim().to_owned();
    let birthday = e.birthday.text.trim().to_owned();
    let store_id = e.store_id.text.trim().to_owned();
    let payment = e.payment_method.text.trim().to_owned();
    let backend = e.backend.trim().to_owned();
    let source_file = e.source_file.text.trim().to_owned();
    let mut changes = Map::new();
    let mut clear: Vec<&str> = vec![];
    let current_birthday = birthday_of(app, c);
    let wallet_types = wallet_script_types(app, c);
    let xpub_wallet = !wallet_types.is_empty();
    if kind == Some("descriptor") && !material.is_empty() {
        let (dk, dlabel, dhint) = detect_material(&material);
        if dk == "unknown" {
            return Err(dhint.unwrap_or(dlabel));
        }
        if dk == "bare-xpub" && e.script_types.is_empty() {
            return Err(t("connections:detail.edit.errorSelectScriptType"));
        }
        changes.insert("wallet_material".into(), json!(material));
        if dk == "bare-xpub" {
            changes.insert("script_types".into(), json!(e.script_types));
        }
    } else if kind == Some("descriptor") && xpub_wallet && !same_set(&e.script_types, &wallet_types)
    {
        if e.script_types.is_empty() {
            return Err(t("connections:detail.edit.errorSelectScriptType"));
        }
        changes.insert("script_types".into(), json!(e.script_types));
    }
    if kind == Some("descriptor") && !gap_text.is_empty() {
        match gap_text.parse::<i64>() {
            Ok(g) if g > 0 => {
                if g > MAX_GAP_LIMIT {
                    return Err(tr(
                        "connections:detail.edit.errorGapMax",
                        &[("max", &super::count(MAX_GAP_LIMIT as f64))],
                    ));
                }
                if c.gap.map(|x| x as i64) != Some(g) {
                    changes.insert("gap_limit".into(), json!(g));
                }
            }
            _ => return Err(t("connections:detail.edit.errorGapPositive")),
        }
    }
    let backend_kind = effective_backend_kind(app, c, e);
    if kind == Some("descriptor") || backend_kind.as_deref() == Some("bitcoinrpc") {
        if birthday.is_empty() {
            if !current_birthday.is_empty() {
                clear.push("birthday");
            }
        } else {
            let Some(iso) = crate::ui::date_picker::normalize_date(&birthday) else {
                return Err(t("connections:add.validation.birthdayInvalid"));
            };
            if iso != current_birthday {
                changes.insert("birthday".into(), json!(iso));
            }
        }
    }
    if kind == Some("btcpay") {
        if !store_id.is_empty() {
            changes.insert("store_id".into(), json!(store_id));
        }
        if !payment.is_empty() {
            changes.insert("payment_method_id".into(), json!(payment));
        }
        if !backend.is_empty() {
            changes.insert("backend".into(), json!(backend));
        }
    }
    if live_backend_source(app, c) && kind != Some("btcpay") {
        let wb = super::wallet_detail(app, c)
            .and_then(|w| w.get("backend"))
            .cloned()
            .unwrap_or(Value::Null);
        if backend == CLEAR_BACKEND {
            clear.push("backend");
        } else if !backend.is_empty()
            && (Some(backend.as_str()) != s(&wb, "name") || s(&wb, "source") != Some("explicit"))
        {
            changes.insert("backend".into(), json!(backend));
        }
    }
    if kind == Some("file-wallet") && !source_file.is_empty() {
        changes.insert("source_file".into(), json!(source_file));
    }
    let routes = provenance_routes(app, c);
    if e.clear_provenance && !routes.is_empty() {
        clear.push("btcpay_provenance");
    } else if !e.removed_routes.is_empty() {
        let next: Vec<Value> = routes
            .iter()
            .filter(|r| !e.removed_routes.contains(&route_key(r)))
            .cloned()
            .collect();
        if next.is_empty() {
            clear.push("btcpay_provenance");
        } else if next.len() != routes.len() {
            changes.insert("btcpay_provenance".into(), json!(next));
        }
    }
    if !label_changed && changes.is_empty() && clear.is_empty() {
        return Err(t("connections:detail.edit.errorChangeNothing"));
    }
    let mut args = Map::new();
    args.insert("wallet".into(), json!(c.id));
    if label_changed {
        args.insert("label".into(), json!(next_label));
    }
    args.extend(changes);
    if !clear.is_empty() {
        args.insert("clear".into(), json!(clear));
    }
    Ok(args)
}

fn same_set(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && b.iter().all(|x| a.contains(x))
}

/// `onDeleteSubmit`.
pub fn submit_delete(app: &mut App) {
    let Some(c) = conn(app) else { return };
    let Some(d) = app.wallets.detail.delete.as_ref() else {
        return;
    };
    if d.pending {
        return;
    }
    if d.wallet != c.id || d.label != c.label || d.scope != app.expected_scope() {
        app.wallets.detail.delete = None;
        app.toast(
            ToastTone::Error,
            &t("connections:detail.delete.changed"),
            None,
            None,
        );
        return;
    }
    let args = json!({
        "wallet": c.id,
        "confirm": "DELETE",
        "confirm_wallet": c.label,
        "cascade": true,
        "expected_wallet_id": d.wallet,
        "expected_scope": app.expected_scope(),
    });
    let serial = app.wallets.detail.delete.as_ref().map_or(0, |d| d.serial);
    let sent = app
        .send("ui.wallets.delete", args, "wallets.detail.delete")
        .is_some();
    if sent {
        asked(app, "wallets.detail.delete", &c, String::new(), serial);
    }
    if sent && let Some(d) = app.wallets.detail.delete.as_mut() {
        d.error = None;
        d.pending = true;
    }
}

/// `onRevealSubmit`: the daemon returns the stored material, which goes straight to the
/// clipboard (never into state, logs or the screen).
pub fn submit_reveal(app: &mut App) {
    let Some(c) = conn(app) else { return };
    let enc = super::encrypted(app);
    let Some(r) = app.wallets.detail.reveal.as_ref() else {
        return;
    };
    if r.pending || r.copied {
        return;
    }
    let err = if enc && r.passphrase.text.is_empty() {
        Some(t("connections:detail.auth.enterPassphrase"))
    } else if !enc && r.ack.text.trim() != REVEAL_ACK {
        Some(tr(
            "connections:detail.reveal.errorPlaintextAck",
            &[("ack", REVEAL_ACK)],
        ))
    } else {
        None
    };
    if let Some(m) = err {
        if let Some(r) = app.wallets.detail.reveal.as_mut() {
            r.error = Some(m);
        }
        return;
    }
    let args = json!({
        "wallet": c.id,
        "auth_response": auth(app, &r.passphrase.text, "plaintext_reveal_ack", REVEAL_ACK),
        "expected_scope": app.expected_scope(),
    });
    let serial = app.wallets.detail.reveal.as_ref().map_or(0, |r| r.serial);
    let sent = app
        .send("wallets.reveal_descriptor", args, "wallets.detail.reveal")
        .is_some();
    if sent {
        asked(app, "wallets.detail.reveal", &c, String::new(), serial);
    }
    if sent && let Some(r) = app.wallets.detail.reveal.as_mut() {
        r.error = None;
        r.pending = true;
    }
}

// ---- Imports rollback -----------------------------------------------------------------------

fn unavailable(rb: &mut Rollback, r: &Reply) {
    rb.plan = None;
    let details = &r.error_detail["details"];
    rb.blocking_transaction = s(details, "transaction_id").map(str::to_owned);
    rb.error = Some(t(match s(details, "blocker") {
        Some("price_edit") => "connections:detail.imports.priceEdit",
        Some("transaction_edit") => "connections:detail.imports.transactionEdit",
        Some("newer_import") => "connections:detail.imports.newerImport",
        _ => "connections:detail.imports.unavailable",
    }));
}

/// `openRollback`: the dry-run plan says what the rollback deletes.
pub fn open_rollback(app: &mut App, batch: Value) {
    let id = s(&batch, "id").unwrap_or("").to_owned();
    app.wallets.detail.rollback = Some(Rollback {
        blocking_transaction: None,
        batch,
        plan: None,
        plan_pending: true,
        pending: false,
        error: None,
    });
    app.send(
        "ui.imports.rollback",
        json!({"batch": id, "dry_run": true}),
        "wallets.detail.rollback_plan",
    );
}

pub fn confirm_rollback(app: &mut App) {
    let Some(r) = app.wallets.detail.rollback.as_ref() else {
        return;
    };
    let Some(digest) = r.plan.as_ref().and_then(|p| s(p, "plan_digest")) else {
        return;
    };
    if r.pending || r.plan_pending {
        return;
    }
    let id = s(&r.batch, "id").unwrap_or("").to_owned();
    let args = json!({"batch": id, "confirm": "DELETE", "plan_digest":digest, "expected_scope": app.expected_scope()});
    if app
        .send("ui.imports.rollback", args, "wallets.detail.rollback")
        .is_some()
        && let Some(r) = app.wallets.detail.rollback.as_mut()
    {
        r.pending = true;
        r.error = None;
    }
}

// ---- UTXO → transaction ----------------------------------------------------------------------

/// `openUtxoTransaction`: resolve the reference, then open it in the docked detail.
pub fn open_utxo_transaction(app: &mut App, reference: &str) {
    app.wallets.detail.pending_utxo = Some(reference.to_owned());
    app.send(
        "ui.transactions.resolve",
        json!({"query": reference}),
        "wallets.detail.resolve",
    );
}

// ---- Replies ---------------------------------------------------------------------------------

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    if crate::settings::certtrust::on_reply(app, &super::CERT_HOST, tag, r) {
        return;
    }
    match tag {
        "wallets.detail.reconnect" => after_reconnect(app, r),
        "wallets.detail.sync" | "wallets.detail.sync_full" | super::WALLET_ONLY_SYNC => {
            app.wallets.detail.syncing = false;
            // Its notice names the wallet it was for; its error shows only on that wallet's page.
            let sent_for = app.wallets.detail.sync_wallet.take();
            let here = sent_for
                .as_ref()
                .is_none_or(|w| *w == app.wallets.detail.wallet);
            let label = match &sent_for {
                Some(w) => crate::wallets::conn::find(app, w),
                None => conn(app),
            }
            .map(|c| c.label)
            .unwrap_or_default();
            let force = tag == "wallets.detail.sync_full";
            match &r.error {
                Some(e) => {
                    if here {
                        app.wallets.detail.sync_error = Some(
                            crate::shell::maint::sync_problem(&r.error_detail)
                                .unwrap_or_else(|| e.clone()),
                        );
                        app.wallets.detail.cert_problem =
                            problem_from_code(r.error_detail.get("code").and_then(Value::as_str))
                                .or_else(|| problem_from_text(Some(e)));
                    }
                    app.toast(
                        ToastTone::Error,
                        &tr(
                            "chrome:notifications.condition.connectionSyncFailed.title_one",
                            &[("count", "1")],
                        ),
                        Some(label),
                        Some("connection-sync"),
                    );
                }
                None => {
                    let (ok, msg) = sync_result_message(&r.data, &label);
                    if ok {
                        let title = t(if force {
                            "chrome:notifications.result.connectionSynced.rescanTitle"
                        } else {
                            "chrome:notifications.result.connectionSynced.title"
                        });
                        app.toast(
                            ToastTone::Success,
                            &title,
                            Some(label),
                            Some("connection-sync"),
                        );
                        // A journal step that did not finish gets its own notice (`recordJournalStep`).
                        crate::shell::maint::record_journal_step(app, &r.data["journals"]);
                    } else {
                        if here {
                            app.wallets.detail.sync_error = Some(msg);
                            // The wallet's own result: its code, else the daemon's fixed text.
                            let res =
                                r.data
                                    .get("results")
                                    .and_then(Value::as_array)
                                    .and_then(|a| {
                                        a.iter().find(|x| s(x, "wallet") == Some(label.as_str()))
                                    });
                            app.wallets.detail.cert_problem = res.and_then(|x| {
                                problem_from_code(s(x, "code"))
                                    .or_else(|| problem_from_text(s(x, "message")))
                            });
                        }
                        app.toast(
                            ToastTone::Error,
                            &tr(
                                "chrome:notifications.condition.connectionSyncFailed.title_one",
                                &[("count", "1")],
                            ),
                            Some(label),
                            Some("connection-sync"),
                        );
                    }
                }
            }
            if tag == super::WALLET_ONLY_SYNC {
                super::reread_page(app);
                app.refresh_reads_only();
            } else {
                super::reload(app);
            }
        }
        "wallets.detail.core_test" => {
            // The rescan was asked for one wallet: after navigating to another, the probe's
            // result starts nothing (an exact action, never carried to another wallet).
            let sent_for = app.wallets.detail.core_test_wallet.take();
            app.wallets.detail.core_testing = false;
            let Some(target) = sent_for.filter(|t| t.wallet == app.wallets.detail.wallet) else {
                return;
            };
            if app.locked || super::switching_book(app) {
                return;
            }
            if !target.current(app) || !supports_checked_sync(app) || crate::shell::offline(app) {
                app.wallets.detail.sync_error =
                    Some(t("connections:detail.sync.reconnectInterrupted"));
                return;
            }
            let Some(c) = conn(app) else { return };
            let birthday = super::wallet_detail(app, &c)
                .and_then(|w| s(w, "birthday"))
                .map(str::to_owned);
            let blocked = match &r.error {
                Some(_) => {
                    if r.error_detail.get("code").and_then(Value::as_str)
                        == Some("bitcoinrpc_pruned_below_birthday")
                    {
                        let retained = r
                            .error_detail
                            .get("details")
                            .and_then(|d| d.get("earliest_retained_at"))
                            .and_then(Value::as_str)
                            .map(|x| x.chars().take(10).collect::<String>())
                            .unwrap_or_else(|| t("connections:detail.sync.retainedDateUnknown"));
                        let b = birthday
                            .as_deref()
                            .map(|x| x.chars().take(10).collect::<String>())
                            .unwrap_or_else(|| t("connections:detail.sync.retainedDateUnknown"));
                        Some(tr(
                            "connections:detail.sync.rescanPrunedBlocked",
                            &[("birthday", &b), ("retained", &retained)],
                        ))
                    } else {
                        Some(t(crate::core_rpc::test_error(r, "")
                            .unwrap_or("connections:detail.sync.rescanCoverageFailed")))
                    }
                }
                None if r.data["reachable"] != true
                    || r.data["wallet_rpc"]["available"] == false =>
                {
                    Some(t(crate::core_rpc::test_error(r, "")
                        .unwrap_or("connections:detail.sync.rescanCoverageFailed")))
                }
                None if r.data["tip_ready"] == false => {
                    Some(crate::core_status::scan_wait(&r.data))
                }
                None if r.data.get("pruned").and_then(Value::as_bool) == Some(true)
                    && birthday.is_none() =>
                {
                    Some(t("connections:detail.sync.rescanBirthdayRequired"))
                }
                None if app.shell.settings_open || super::menu::wallet_dialog_open(app) => {
                    Some(t("connections:detail.sync.rescanDialogOpen"))
                }
                None => None,
            };
            match blocked {
                Some(m) => {
                    app.wallets.detail.sync_error = Some(m);
                    app.wallets.detail.cert_problem = None;
                }
                None => start_sync(app, &c, Sync::Rescan),
            }
        }
        "wallets.detail.update" => {
            let Some(asked) = take_asked(app, "wallets.detail.update") else {
                return;
            };
            // The dialog this edit was sent from, if it is still the one open.
            let mine = |app: &App| {
                app.wallets.detail.wallet == asked.wallet
                    && app
                        .wallets
                        .detail
                        .edit
                        .as_ref()
                        .is_some_and(|e| e.serial == asked.serial)
            };
            match &r.error {
                Some(e) => {
                    if mine(app)
                        && let Some(f) = app.wallets.detail.edit.as_mut()
                    {
                        f.pending = false;
                        f.error = Some(if e.is_empty() {
                            t("connections:detail.edit.couldNotChange")
                        } else {
                            e.clone()
                        });
                    }
                }
                None => {
                    let (from, next) = (&asked.label, &asked.next_label);
                    let body = if !next.is_empty() && next != from {
                        tr(
                            "connections:detail.edit.renamed",
                            &[("from", from), ("to", next)],
                        )
                    } else {
                        tr("connections:detail.edit.updated", &[("label", from)])
                    };
                    app.toast(
                        ToastTone::Success,
                        &t("connections:detail.edit.changedTitle"),
                        Some(body),
                        Some("connection-edit"),
                    );
                    if mine(app) {
                        super::dialogs::close_edit(app);
                    }
                    // The wallet changed whichever page is open now.
                    if app.wallets.detail.wallet == asked.wallet {
                        super::reload(app);
                    } else {
                        app.refresh_reads();
                    }
                }
            }
        }
        "wallets.detail.delete" => {
            let Some(asked) = take_asked(app, "wallets.detail.delete") else {
                return;
            };
            let on_page = app.wallets.detail.wallet == asked.wallet;
            match &r.error {
                Some(e) => {
                    if on_page
                        && let Some(d) = app.wallets.detail.delete.as_mut()
                        && d.serial == asked.serial
                    {
                        d.pending = false;
                        d.error = Some(if e.is_empty() {
                            t("connections:detail.delete.couldNotRemove")
                        } else {
                            e.clone()
                        });
                    }
                }
                None => {
                    app.toast(
                        ToastTone::Success,
                        &t("connections:detail.delete.removedTitle"),
                        Some(tr(
                            "connections:detail.delete.removedBody",
                            &[("label", &asked.label)],
                        )),
                        Some("connection-delete"),
                    );
                    // Back to Connections only from the deleted wallet's own page.
                    if on_page {
                        let d = &mut app.wallets.detail;
                        let (dialogs, queue) = (d.dialogs, std::mem::take(&mut d.asked));
                        *d = super::State {
                            dialogs,
                            asked: queue,
                            ..super::State::default()
                        };
                        if crate::wallets::route_id(app).as_deref() == Some(&asked.wallet) {
                            app.route = crate::app::Route("/connections".into());
                        }
                    }
                    app.refresh_reads();
                }
            }
        }
        "wallets.detail.reveal" => {
            let Some(asked) = take_asked(app, "wallets.detail.reveal") else {
                return;
            };
            let label = asked.label.clone();
            // Only into the dialog opening it was asked from, for the wallet it was asked for:
            // a dismissed dialog's material is never copied (least of all under another
            // wallet's name).
            if app.wallets.detail.wallet != asked.wallet {
                return;
            }
            let Some(rv) = app
                .wallets
                .detail
                .reveal
                .as_mut()
                .filter(|rv| rv.serial == asked.serial)
            else {
                return;
            };
            rv.pending = false;
            match &r.error {
                Some(e) => {
                    rv.error = Some(if e.is_empty() {
                        t("connections:detail.reveal.couldNotCopy")
                    } else {
                        e.clone()
                    })
                }
                None => {
                    // `walletDescriptorMaterialFromReveal`.
                    let material = s(&r.data, "wallet_material")
                        .map(|m| m.trim().to_owned())
                        .filter(|m| !m.is_empty())
                        .unwrap_or_else(|| {
                            [s(&r.data, "descriptor"), s(&r.data, "change_descriptor")]
                                .into_iter()
                                .flatten()
                                .map(str::trim)
                                .filter(|x| !x.is_empty())
                                .collect::<Vec<_>>()
                                .join("\n")
                        });
                    if material.is_empty() {
                        rv.error = Some(t("connections:detail.reveal.errorMissingDescriptor"));
                    } else {
                        rv.copied = true;
                        rv.close_at = Some(app.clock + 0.9);
                        PENDING_COPY.with(|p| *p.borrow_mut() = Some(material));
                        app.toast(
                            ToastTone::Success,
                            &t("connections:detail.reveal.copiedTitle"),
                            Some(tr(
                                "connections:detail.reveal.copiedBody",
                                &[("label", &label)],
                            )),
                            Some("descriptor-reveal"),
                        );
                    }
                }
            }
        }
        "wallets.detail.rollback_plan" => {
            // A plan installs only into the dialog of the batch it describes: a cancelled
            // dialog's late plan must not stand in for another batch's deletions. Errors carry
            // no batch; they land only while this dialog still waits for its plan.
            let planned = r.data["batch"]["id"].as_str();
            if let Some(rb) = app.wallets.detail.rollback.as_mut()
                && rb.plan_pending
                && (r.error.is_some() || planned.is_some_and(|p| Some(p) == s(&rb.batch, "id")))
            {
                rb.plan_pending = false;
                match &r.error {
                    Some(_) if r.error_detail["code"] == "inbox_undo_unavailable" => {
                        unavailable(rb, r);
                    }
                    Some(e) => rb.error = Some(e.clone()),
                    None => rb.plan = Some(r.data.clone()),
                }
            }
        }
        "wallets.detail.rollback" => match &r.error {
            Some(e) => {
                if let Some(rb) = app.wallets.detail.rollback.as_mut()
                    && rb.pending
                {
                    rb.pending = false;
                    rb.error = Some(e.clone());
                    if r.error_detail["code"] == "inbox_undo_unavailable" {
                        unavailable(rb, r);
                    } else if r.error_detail["code"] == "rollback_plan_stale" {
                        // Only refresh the preview. Never resend a deletion.
                        rb.plan = None;
                        let batch = rb.batch.clone();
                        open_rollback(app, batch);
                        if let Some(rb) = app.wallets.detail.rollback.as_mut() {
                            rb.error = Some(e.clone());
                        }
                    }
                }
            }
            None => {
                if r.data["whole_import"] == true {
                    app.wallets.detail.rollback = None;
                    if let Some(id) =
                        s(&r.data["batch"], "id").and_then(|id| id.strip_prefix("whole:"))
                    {
                        crate::wallets::imports::reversed(app, id);
                    }
                    app.toast(
                        ToastTone::Success,
                        &t("connections:detail.imports.wholeDone"),
                        None,
                        Some("import-rollback"),
                    );
                    if r.data["wallets_removed"].as_u64().unwrap_or(0) > 0
                        && crate::wallets::route_id(app).is_some()
                    {
                        app.route = crate::app::Route("/connections".into());
                    }
                    if crate::wallets::route_id(app).is_some() {
                        super::reload(app);
                    } else {
                        app.refresh_reads();
                    }
                    return;
                }
                if let Some(rb) = app.wallets.detail.rollback.take() {
                    let n = r
                        .data
                        .get("transactions_deleted")
                        .and_then(Value::as_f64)
                        .or_else(|| super::f(&rb.batch, "rows_present"))
                        .unwrap_or(0.0) as usize;
                    let file = s(&rb.batch, "source_filename")
                        .or_else(|| s(&rb.batch, "source_format"))
                        .unwrap_or("")
                        .to_owned();
                    app.toast(
                        ToastTone::Success,
                        &t("connections:detail.imports.rolledBackTitle"),
                        Some(crate::i18n::tc(
                            "connections:detail.imports.rolledBackBody",
                            n,
                            &[("file", &file)],
                        )),
                        Some("import-rollback"),
                    );
                }
                super::reload(app);
            }
        },
        "wallets.detail.resolve" => {
            let pending = app.wallets.detail.pending_utxo.take();
            if pending.is_none() {
                return;
            }
            match &r.error {
                Some(e) => app.toast(
                    ToastTone::Warning,
                    &t("connections:detail.utxoTransaction.notOpenedTitle"),
                    Some(if e.is_empty() {
                        t("connections:detail.utxoTransaction.couldNotResolve")
                    } else {
                        e.clone()
                    }),
                    Some("utxo-transaction-open"),
                ),
                None => match r
                    .data
                    .get("transaction")
                    .and_then(|t| s(t, "id"))
                    .map(str::to_owned)
                {
                    Some(id) => crate::txdetail::open(app, &id, "details"),
                    None => app.toast(
                        ToastTone::Warning,
                        &t("connections:detail.utxoTransaction.notFoundTitle"),
                        Some(t("connections:detail.utxoTransaction.notFoundBody")),
                        Some("utxo-transaction-open"),
                    ),
                },
            }
        }
        _ => {}
    }
}

thread_local! {
    /// Revealed wallet material on its way to the clipboard: the reply handler has no `Tx`,
    /// so the next press-free frame (`take_pending_copy` in the view's poll) hands it over.
    static PENDING_COPY: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Drops revealed material still waiting for the clipboard (the book state starts over: lock,
/// book switch).
pub fn forget_pending_copy() {
    PENDING_COPY.with(|p| p.borrow_mut().take());
}

/// Hands revealed material to the clipboard once (called from `poll`, which has a `Tx`).
pub fn take_pending_copy(app: &App, tx: &mut rune::Tx) {
    if let Some(m) = PENDING_COPY.with(|p| p.borrow_mut().take()) {
        crate::osleaks::clipboard::copy(app, tx, m);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_probe_rechecks_dialogs_without_cancelling_on_a_book_refresh() {
        use crate::app::tests::{answer, drop_answers};
        for case in [
            "edit", "remove", "reveal", "export", "rollback", "archive", "settings", "refetch",
        ] {
            let mut app = super::super::menu::test_wallet();
            app.wallets.detail.wallets = super::super::Read::Ready(vec![json!({
                "id":"w", "label":"Test", "backend":{"kind":"bitcoinrpc","name":"local"}
            })]);
            sync(&mut app, true);
            assert!(app.wallets.detail.core_testing);
            let id = app.pending.keys().next().unwrap().clone();
            match case {
                "edit" => open_edit(&mut app),
                "remove" => open_delete(&mut app),
                "reveal" => open_reveal(&mut app),
                "export" => app.wallets.detail.addresses.export = Some(Box::default()),
                "rollback" => open_rollback(&mut app, json!({"id":"batch"})),
                "archive" => super::super::archive::open(&mut app),
                "settings" => app.shell.settings_open = true,
                "refetch" => {
                    app.book_generation += 1;
                    app.wallets.invalidate_page_reads();
                }
                _ => unreachable!(),
            }
            drop_answers(&mut app);
            app.daemon_error = None;
            answer(
                &mut app,
                &id,
                "ui.backends.bitcoinrpc.test",
                json!({"reachable":true,"pruned":false}),
            );
            app.pump();
            assert!(!app.wallets.detail.core_testing);
            let rescan = app.sent.iter().any(|(kind, args)| {
                kind == "ui.wallets.sync_checked" && args["force_full"] == true
            });
            assert_eq!(rescan, case == "refetch", "{case}");
            assert_eq!(
                app.wallets.detail.sync_error.is_some(),
                case != "refetch",
                "{case}"
            );
        }
    }

    /// A Full rescan's Bitcoin Core probe that answers after navigating to another wallet starts
    /// nothing there, even when it reports full coverage.
    #[test]
    fn a_rescan_probe_for_another_wallet_starts_nothing() {
        let mut app = crate::app::tests::quiet_app();
        app.wallets.detail.wallet = "b".into();
        app.wallets.detail.core_test_wallet = Some(Box::new(SyncTarget {
            wallet: "a".into(),
            label: "A".into(),
            backend: Value::Null,
            birthday: Value::Null,
        }));
        let reply = Reply {
            kind: "ui.backends.bitcoinrpc.test".into(),
            data: serde_json::json!({"reachable": true, "pruned": false}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        on_reply(&mut app, "wallets.detail.core_test", &reply);
        assert!(!app.wallets.detail.syncing && app.wallets.detail.sync_error.is_none());
        assert!(app.wallets.detail.core_test_wallet.is_none());
    }

    #[test]
    fn deleting_from_the_list_preserves_the_period_but_detail_redirects() {
        let list = "/connections?coverage=needs_action&period=2025-12-31";
        for (start, end) in [(list, list), ("/connections/a", "/connections")] {
            let mut app = crate::app::tests::quiet_app();
            app.route = crate::app::Route(start.into());
            app.wallets.detail.wallet = "a".into();
            app.wallets
                .detail
                .asked
                .push_back(crate::wallets::detail::Asked {
                    tag: "wallets.detail.delete",
                    wallet: "a".into(),
                    label: "A".into(),
                    next_label: String::new(),
                    serial: 1,
                });
            on_reply(
                &mut app,
                "wallets.detail.delete",
                &crate::scene_reply(serde_json::json!({}), None),
            );
            assert_eq!(app.route.0, end);
            assert!(app.wallets.detail.wallet.is_empty());
        }
    }
    #[test]
    fn protected_edits_replace_undo_with_a_transaction_link() {
        let mut app = crate::app::tests::quiet_app();
        for tag in ["wallets.detail.rollback_plan", "wallets.detail.rollback"] {
            open_rollback(&mut app, json!({"id":"whole:a"}));
            if tag == "wallets.detail.rollback" {
                let rb = app.wallets.detail.rollback.as_mut().unwrap();
                rb.plan_pending = false;
                rb.plan = Some(json!({"plan_digest":"initial"}));
                rb.pending = true;
            }
            let mut denied = crate::scene_reply(Value::Null, Some("protected"));
            denied.error_detail = json!({"code":"inbox_undo_unavailable",
                "details":{"blocker":"price_edit","transaction_id":"affected"}});
            on_reply(&mut app, tag, &denied);
            let rb = app.wallets.detail.rollback.as_ref().unwrap();
            assert!(rb.plan.is_none() && !rb.plan_pending && !rb.pending);
            assert_eq!(rb.blocking_transaction.as_deref(), Some("affected"));
            assert_eq!(rb.error, Some(t("connections:detail.imports.priceEdit")));
        }
    }

    /// A rollback plan for import A that arrives after the dialog moved to import B is not shown
    /// as B's plan (confirm would delete B on A's numbers); B's own plan is.
    #[test]
    fn a_rollback_plan_installs_only_for_its_batch() {
        let mut app = crate::app::tests::quiet_app();
        app.wallets.detail.rollback = Some(super::super::Rollback {
            blocking_transaction: None,
            batch: serde_json::json!({"id": "b", "source_name": "b.csv"}),
            plan: None,
            plan_pending: true,
            pending: false,
            error: None,
        });
        let plan = |id: &str| Reply {
            kind: "ui.imports.rollback".into(),
            data: serde_json::json!({"batch": {"id": id}, "transactions_to_delete": 3}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        on_reply(&mut app, "wallets.detail.rollback_plan", &plan("a"));
        let rb = app.wallets.detail.rollback.as_ref().unwrap();
        assert!(rb.plan.is_none() && rb.plan_pending);
        on_reply(&mut app, "wallets.detail.rollback_plan", &plan("b"));
        let rb = app.wallets.detail.rollback.as_ref().unwrap();
        assert!(rb.plan.is_some() && !rb.plan_pending);
        app.wallets.detail.rollback.as_mut().unwrap().pending = true;
        let mut stale = plan("b");
        stale.error = Some("Review the updated plan".into());
        stale.error_detail = json!({"code":"rollback_plan_stale"});
        on_reply(&mut app, "wallets.detail.rollback", &stale);
        let rb = app.wallets.detail.rollback.as_ref().unwrap();
        assert!(rb.plan.is_none() && rb.plan_pending && !rb.pending);
        assert!(rb.error.is_some());
    }
}

#[cfg(test)]
mod reveal_tests {
    use super::*;

    #[test]
    fn session_interruption_dismisses_reveal_and_discards_unpublished_material() {
        let mut a = crate::app::tests::quiet_app();
        a.wallets.detail.reveal = Some(Default::default());
        PENDING_COPY.with(|p| p.replace(Some("synthetic".into())));
        crate::native::lifecycle::power(
            &mut a,
            rune::PowerEvent::SessionInactive,
            &mut rune::Tx::default(),
        );
        assert!(a.wallets.detail.reveal.is_none());
        assert!(PENDING_COPY.with(|p| p.borrow().is_none()));
    }

    /// Reveal asked for wallet A, the dialog dismissed and wallet B's Reveal opened before the
    /// answer: A's descriptor is not copied, and B's dialog stays waiting for its own answer.
    #[test]
    fn a_dismissed_reveal_copies_nothing() {
        let mut app = crate::app::tests::quiet_app();
        app.wallets
            .detail
            .asked
            .push_back(crate::wallets::detail::Asked {
                tag: "wallets.detail.reveal",
                wallet: "a".into(),
                label: "A".into(),
                next_label: String::new(),
                serial: 1,
            });
        app.wallets.detail.wallet = "b".into();
        app.wallets.detail.reveal = Some(crate::wallets::detail::RevealForm {
            serial: 2,
            pending: true,
            ..Default::default()
        });
        let r = Reply {
            kind: "wallets.reveal_descriptor".into(),
            data: json!({"wallet_material": "wpkh(xpubA/0/*)"}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        on_reply(&mut app, "wallets.detail.reveal", &r);
        assert!(PENDING_COPY.with(|p| p.borrow().is_none()));
        let rv = app.wallets.detail.reveal.as_ref().unwrap();
        assert!(!rv.copied && rv.pending);
    }
}
