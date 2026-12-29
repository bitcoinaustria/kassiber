//! `validateSetupForm` and `onSetupSubmit`: the submit pipeline as a step machine over daemon
//! replies, plus the setup step's other actions (address preview, Bitcoin Core detect / test /
//! coverage check, ledger template, BIP329 export).
//!
//! Every request here runs only from a press. Those that leave the machine (sync after create,
//! Bitcoin Core probes, script-type detection, exchange sync) are the web's own, on the same
//! presses.

use std::collections::VecDeque;

use serde_json::{Value, json};

use super::libs::{address_list, samourai, wallet_material, wasabi};
use super::meta::{SetupKind, is_exchange_evidence, meta};
use super::{
    CoreTest, Coverage, PendingSave, SyncProgress, history_import, history_target,
    history_uses_existing, is_history_source, scoped, selected, st, stm,
};
use crate::app::{App, Reply, ToastTone};
use crate::i18n::{t, tc, tr};
use crate::wallets::assets::model::Replay;

pub const MAX_GAP: i64 = 5000;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum SyncTarget {
    Label(String),
    Saved { id: String, label: String },
}

impl SyncTarget {
    fn label(&self) -> &str {
        match self {
            Self::Label(label) | Self::Saved { label, .. } => label,
        }
    }
}

/// The submit in flight.
pub struct Job {
    pub stage: Stage,
    /// The catalog source id submitted (`selected(app).id` at submit time).
    pub source_id: &'static str,
    pub label: String,
    /// Daemon request id of the step currently in flight (its cancel and progress name it).
    pub request_id: Option<String>,
    /// The claim on that step's answer: dropped with the job, the answer reaches nobody.
    pub ticket: Option<crate::app::Ticket>,
    /// The submitted target is independent of the live progress text.
    pub(super) sync_wallet: Option<SyncTarget>,
    pub(super) syncs: VecDeque<SyncTarget>,
    /// The toast once everything is done.
    pub done: Option<(String, String, ToastTone)>,
    /// Keep the dialog open when done (an import into an existing wallet shows its summary).
    pub stay_open: bool,
    /// The user closed the dialog while this submit was still in flight.
    pub dismissed: bool,
    /// Cancellation has been requested for the active `Stage::Sync`; waiting for worker exit.
    pub cancelling: bool,
    /// The form as submitted: later steps (detection, coverage, the create after them) use
    /// it, not the form's current values, which stay editable while the steps run.
    pub form: super::Form,
    /// The import this job runs, kept for the result (`withReplay`).
    pub replay: Option<crate::wallets::assets::model::Replay>,
    /// The last request's kind and arguments, sent again with the user's answer to a
    /// changed-rows refusal.
    pub sent: Option<(String, Value)>,
    /// The import of a new file wallet that the asset question answered, run right after the
    /// create instead of a sync (`ui.wallets.import_file` with the preview's token).
    pub import_after: Option<Value>,
}

/// An import the daemon refused for rows that look like rows the book has, waiting for the
/// user's answer (docs/reference/imports.md#re-importing-a-newer-export).
#[derive(Clone, Debug)]
pub struct Refused {
    pub stage: Stage,
    pub label: String,
    pub kind: String,
    pub args: Value,
    pub refusal: crate::wallets::reimport::Refusal,
    /// The dialog's inputs when it was refused: an answer applies only while they still hold.
    pub inputs: String,
    /// The refused job's own ending: keep the dialog open, and its toast.
    pub stay_open: bool,
    pub done: Option<(String, String, ToastTone)>,
}

impl Job {
    fn exchange_wallet(&self) -> Option<&str> {
        if self.stage != Stage::ExchangeSync {
            return None;
        }
        self.sent.as_ref()?.1["wallet"].as_str()
    }
}

/// The daemon can already show a syncing wallet while creation is still awaiting its ID.
pub(super) fn creating_exchange(app: &App) -> bool {
    let state = st(app);
    state
        .job
        .iter()
        .chain(&state.background_jobs)
        .any(|job| matches!(job.stage, Stage::ExchangeCreate | Stage::CoinosCreate))
}

/// A first sync keeps its wallet busy even after the setup dialog closes.
pub(super) fn syncing_exchanges(app: &App) -> impl Iterator<Item = &str> {
    let state = st(app);
    state
        .job
        .iter()
        .chain(&state.background_jobs)
        .filter_map(Job::exchange_wallet)
}

/// The dialog's inputs an import reads (source, file, format, target wallet, history target):
/// a refusal's answer is sent only while they are the ones it was refused for.
pub fn current_inputs(app: &App) -> String {
    let f = &st(app).form;
    let history = history_target(app)
        .and_then(|w| w.get("id").and_then(Value::as_str).map(str::to_owned))
        .or_else(|| super::wasabi_connect::target(f).map(|(id, _)| id))
        .unwrap_or_default();
    format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        selected(app).id,
        txt(&f.source_file),
        f.source_format,
        f.target_wallet.trim(),
        history,
        f.label.text.trim()
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stage {
    CoreTest,
    CoreCreate,
    /// `requireSelectedCoreCoverage` before the create.
    Coverage,
    DetectScripts,
    Create,
    ImportSamourai,
    ImportFile,
    WasabiImport,
    /// The accounts' public keys, after the history, or without it when the wallet needs them
    /// first (`wallet_key_missing`).
    WasabiKeys {
        imported: bool,
    },
    PriorReport,
    BullCreate,
    BtcpayCreate,
    CoinosCreate,
    ExchangeCreate,
    ExchangeSync,
    Bip329Preview,
    Bip329Import,
    Sync,
    /// The asset preview before a new provider wallet (`ui.wallets.import_preview`,
    /// `ui.connections.exchange.preview`).
    AssetPreview,
}

/// The asset check of `source`: `Some(scope)` once read (`None` inside: the default scope), or
/// `None` while it still has to be (the preview is sent).
fn asset_scope_for(
    app: &mut App,
    label: &str,
    source: crate::wallets::asset_choice::Source,
) -> Option<Option<&'static str>> {
    if let Some(ask) = st(app).asset_ask.as_ref().filter(|a| a.source == source) {
        return Some(ask.scope());
    }
    stm(app).asset_ask = None;
    start(app, label);
    let (kind, args) = match &source {
        crate::wallets::asset_choice::Source::File { format, path } => (
            "ui.wallets.import_preview",
            json!({"source_file": path, "source_format": format, "label": label}),
        ),
        crate::wallets::asset_choice::Source::Exchange(c) => (
            "ui.connections.exchange.preview",
            Value::Object(super::exchange::model::credential_args(c)),
        ),
    };
    if let Some(j) = stm(app).job.as_mut() {
        j.replay = None;
    }
    pending_ask(app, source);
    send_job(app, Stage::AssetPreview, kind, args);
    None
}

/// The import of a file the preview recognised as another export than the one it was chosen as
/// (a Binance Auto-Invest or dividend export): it adds to entries the book has, without a wallet.
fn adds_to_book(source: &crate::wallets::asset_choice::Source, preview: &Value) -> Option<Value> {
    let crate::wallets::asset_choice::Source::File { format, path } = source else {
        return None;
    };
    let shown = preview["source_format"].as_str().filter(|f| f != format)?;
    Some(
        json!({"source_file": path, "source_format": shown, "mode": "relevant", "preview_token": preview["preview_token"]}),
    )
}

/// The source the dialog's current inputs would preview, when it is one that may ask.
pub fn current_ask_source(app: &App) -> Option<crate::wallets::asset_choice::Source> {
    let src = selected(app);
    let m = meta(src.id);
    let f = &st(app).form;
    match m.kind() {
        SetupKind::FileWallet => {
            let format = if src.id == "csv" {
                f.source_format
            } else {
                m.source_format.unwrap_or("")
            };
            crate::wallets::asset_choice::FILE_FORMATS
                .contains(&format)
                .then(|| crate::wallets::asset_choice::Source::File {
                    format: format.to_owned(),
                    path: txt(&f.source_file),
                })
        }
        SetupKind::ExchangeApi => Some(crate::wallets::asset_choice::Source::Exchange(
            super::exchange::current_credentials(app),
        )),
        _ => None,
    }
}

/// The source the preview in flight belongs to.
fn pending_ask(app: &mut App, source: crate::wallets::asset_choice::Source) {
    stm(app).asset_ask_pending = Some(source);
}

fn kind(app: &App) -> SetupKind {
    meta(selected(app).id).kind()
}

fn txt(e: &rune::TextEdit) -> String {
    e.text.trim().to_owned()
}

/// Bisq's Funds > Transactions export and the zone its local times were written in, beside the
/// trade history (`ui.wallets.create` and `ui.wallets.import_file` take both).
fn bisq_args(f: &super::Form, fmt: &str, args: &mut Value) {
    if fmt == "bisq_csv" {
        args["companion_file"] = json!(txt(&f.companion_file));
        if !txt(&f.source_timezone).is_empty() {
            args["timezone"] = json!(txt(&f.source_timezone));
        }
    }
    // A generic file's answer to whether its send amounts include their fee: the wallet keeps
    // it for every sync of the file.
    if let Some(stated) = f
        .amount_includes_fee
        .filter(|_| super::setup::GENERIC_FORMATS.contains(&fmt))
    {
        args["amount_includes_fee"] = json!(stated);
    }
}

// ---- Backends ------------------------------------------------------------------------------

/// The `ui.backends.options` backends.
pub fn backends(app: &App) -> Vec<Value> {
    app.read("ui.backends.options")
        .and_then(|d| d.get("backends"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn kind_of(b: &Value) -> &str {
    b.get("kind").and_then(Value::as_str).unwrap_or("")
}
fn chain_of(b: &Value) -> Option<&str> {
    b.get("chain")
        .and_then(Value::as_str)
        .filter(|c| !c.is_empty())
}
pub fn name_of(b: &Value) -> &str {
    b.get("name").and_then(Value::as_str).unwrap_or("")
}

/// `backendOptionLabel` plus the select's suffixes.
pub fn backend_option_label(b: &Value) -> String {
    let name = name_of(b);
    let display = b
        .get("display_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(name);
    let mut s = if let Some(label) = crate::core_rpc::option_label(b) {
        label
    } else if display == name {
        display.to_owned()
    } else {
        format!("{display} ({name})")
    };
    if b.get("is_default").and_then(Value::as_bool) == Some(true) {
        s.push_str(&t("connections:add.field.backendOptionDefault"));
    }
    let k = kind_of(b);
    if !k.is_empty() && k != "bitcoinrpc" {
        s.push_str(&format!(" · {k}"));
    }
    s
}

fn descriptor_capable(b: &Value) -> bool {
    matches!(kind_of(b), "esplora" | "electrum" | "bitcoinrpc")
}

/// `descriptorBackendOptions` (liquid or bitcoin by the source's chain).
pub fn descriptor_options(app: &App) -> Vec<Value> {
    let liquid = meta(selected(app).id).chain == Some("liquid");
    backends(app)
        .into_iter()
        .filter(|b| {
            descriptor_capable(b)
                && if liquid {
                    chain_of(b) == Some("liquid")
                } else {
                    chain_of(b).is_none_or(|c| c == "bitcoin")
                }
        })
        .collect()
}

/// `addressBackendOptions`.
pub fn address_options(app: &App) -> Vec<Value> {
    if meta(selected(app).id).chain == Some("bitcoin") {
        backends(app)
            .into_iter()
            .filter(|b| descriptor_capable(b) && chain_of(b).is_none_or(|c| c == "bitcoin"))
            .collect()
    } else {
        descriptor_options(app)
    }
}

/// `silentPaymentBackendOptions`.
pub fn silent_payment_options(app: &App) -> Vec<Value> {
    let server = st(app).form.sp_scan_mode == "server_assisted";
    backends(app)
        .into_iter()
        .filter(|b| {
            b.get("silent_payments").and_then(Value::as_bool) == Some(true)
                && chain_of(b).is_none_or(|c| c == "bitcoin")
                && (!server || kind_of(b) != "electrum")
        })
        .collect()
}

/// `selectedBackendOptions`.
pub fn selected_options(app: &App) -> Vec<Value> {
    match kind(app) {
        SetupKind::AddressList => address_options(app),
        SetupKind::SilentPayment => silent_payment_options(app),
        _ => descriptor_options(app),
    }
}

pub fn selected_backend(app: &App) -> Option<Value> {
    let name = &st(app).form.backend;
    selected_options(app)
        .into_iter()
        .find(|b| name_of(b) == name)
}

fn selected_is_core(app: &App) -> bool {
    selected_backend(app).is_some_and(|b| kind_of(&b) == "bitcoinrpc")
}

/// `missingBackend`.
pub fn missing_backend(app: &App) -> bool {
    if selected(app).id == "descriptor" {
        return st(app).form.sync_after && selected_backend(app).is_none();
    }
    matches!(
        kind(app),
        SetupKind::Descriptor
            | SetupKind::Samourai
            | SetupKind::SilentPayment
            | SetupKind::AddressList
    ) && selected_options(app).is_empty()
}

pub(super) fn choose_backend(app: &mut App, name: &str) {
    let importing = selected(app).id == "descriptor";
    let s = stm(app);
    s.form.backend = name.to_owned();
    s.form.suggested_backend.clear();
    if importing {
        s.form.no_backend_selected = name.is_empty();
        s.form.sync_after = false;
    }
    s.errors.remove("backend");
    coverage_inputs_changed(app);
}

/// How many of the book's active wallets sync with this server.
fn wallets_on(app: &App, name: &str) -> usize {
    app.read("ui.wallets.list")
        .and_then(|d| d["wallets"].as_array())
        .into_iter()
        .flatten()
        .filter(|w| w["backend"]["name"] == name && w["deprecated"] != true)
        .count()
}

/// Suggests a server once the options and the wallets arrive: the one most of
/// the book's wallets use, else the default. Selecting a server contacts none.
pub fn apply_default_backend(app: &mut App) {
    let f = &st(app).form;
    // The server in a form that is being saved stays.
    if f.no_backend_selected || (super::submitting(app) && !f.backend.is_empty()) {
        return;
    }
    let k = kind(app);
    if !matches!(
        k,
        SetupKind::Descriptor
            | SetupKind::Samourai
            | SetupKind::AddressList
            | SetupKind::SilentPayment
    ) {
        return;
    }
    let opts = selected_options(app);
    // `max_by_key` keeps the last of equals; the list order decides instead.
    let default = opts
        .iter()
        .rev()
        .max_by_key(|b| (wallets_on(app, name_of(b)), b["is_default"] == true));
    let Some(default) = default.map(|b| name_of(b).to_owned()) else {
        return;
    };
    let f = &st(app).form;
    let picked = f.backend != f.suggested_backend;
    let keep = if k == SetupKind::SilentPayment {
        picked && opts.iter().any(|b| name_of(b) == f.backend)
    } else {
        picked && !f.backend.is_empty()
    };
    if !keep && f.backend != default {
        let importing = selected(app).id == "descriptor";
        let f = &mut stm(app).form;
        f.backend.clone_from(&default);
        f.suggested_backend = default;
        // As for a server the user picks: the first sync is agreed per server.
        f.sync_after &= !importing;
        coverage_inputs_changed(app);
    }
}

/// `ui.wallets.list` wallets.
pub fn wallets(app: &App) -> Vec<Value> {
    app.read("ui.wallets.list")
        .and_then(|d| d.get("wallets"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// `existingWalletOptions`: wallets not fed by BTCPay.
pub fn existing_wallets(app: &App) -> Vec<Value> {
    wallets(app)
        .into_iter()
        .filter(|w| w.get("sync_source").and_then(Value::as_str) != Some("btcpay"))
        .collect()
}

/// `walletForBullNetwork`.
pub fn wallet_for_bull_network(app: &App, network: &str) -> String {
    let ws = existing_wallets(app);
    let label = |w: &Value| {
        w.get("label")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let k = |w: &Value| {
        w.get("kind")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let c = |w: &Value| {
        w.get("chain")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    if network == "lightning" {
        return ws
            .iter()
            .find(|w| ["phoenix", "lnd", "coreln", "nwc"].contains(&k(w).as_str()))
            .map(label)
            .unwrap_or_default();
    }
    ws.iter()
        .find(|w| c(w) == network && k(w) != "bullbitcoin")
        .or_else(|| ws.iter().find(|w| c(w) == network))
        .map(label)
        .unwrap_or_default()
}

/// `selectedBullWalletRoutes`.
pub fn bull_routes(app: &App) -> Vec<(&'static str, String)> {
    bull_routes_for(app, form(app))
}

fn bull_routes_for(app: &App, f: &super::Form) -> Vec<(&'static str, String)> {
    f.bull_networks
        .iter()
        .map(|n| {
            (
                *n,
                f.bull_routes
                    .get(n)
                    .filter(|w| !w.is_empty())
                    .cloned()
                    .unwrap_or_else(|| wallet_for_bull_network(app, n)),
            )
        })
        .collect()
}

// ---- Labels ----------------------------------------------------------------------------------

/// `submitLabel`.
pub fn submit_label(app: &App) -> String {
    let src = selected(app);
    let k = kind(app);
    let s = st(app);
    let f = &s.form;
    let stage = s.job.as_ref().map(|j| j.stage.clone());
    if k == SetupKind::ExchangeApi && super::exchange::adding(app) {
        return t("connections:exchange.test.pending");
    }
    let key = if k == SetupKind::BackendSettings && src.id != "bitcoin-core" {
        "add.submit.openBackendSettings"
    } else if matches!(stage, Some(Stage::Sync | Stage::ExchangeSync))
        || (stage == Some(Stage::ExchangeCreate)
            && s.job
                .as_ref()
                .and_then(|job| job.sent.as_ref())
                .is_some_and(|(_, args)| args["preview_token"].is_string()))
    {
        "add.submit.refreshing"
    } else if stage == Some(Stage::ImportSamourai) {
        "add.submit.importingSamourai"
    } else if matches!(
        stage,
        Some(Stage::ImportFile | Stage::WasabiImport | Stage::WasabiKeys { .. })
    ) {
        "add.submit.importing"
    } else if stage == Some(Stage::AssetPreview) {
        "add.submit.checkingAssets"
    } else if stage == Some(Stage::Bip329Preview) {
        "add.submit.previewingLabels"
    } else if stage == Some(Stage::Bip329Import) {
        "add.submit.importingLabels"
    } else if k == SetupKind::Bip329 && s.bip329_preview.is_none() {
        "add.submit.previewLabels"
    } else if stage.is_some()
        || s.core_test_pending
        || s.bip329_export_pending
        || matches!(s.coverage, Coverage::Checking)
    {
        "add.submit.saving"
    } else if src.id == "bitcoin-core" {
        return t("settings:backendModal.connectAndSave");
    } else if k == SetupKind::Btcpay {
        if super::btcpay::converting(app) {
            return crate::i18n::t("connections:add.btcpay.confirmBark");
        }
        if super::btcpay::reviewing(app) {
            return crate::i18n::tc(
                if f.sync_after {
                    "connections:add.btcpay.importStores"
                } else {
                    "connections:add.btcpay.saveStores"
                },
                super::btcpay::selected_count(app),
                &[],
            );
        }
        "add.submit.setupBtcpayAccount"
    } else if k == SetupKind::Coinos {
        "coinos.submit"
    } else if k == SetupKind::Descriptor && f.sync_after {
        "add.submit.createAndScan"
    } else if src.id == "descriptor" {
        "walletImport.save"
    } else if k == SetupKind::BullbitcoinWallet && f.bull_mode == "existing_wallets" {
        "add.submit.saveWalletMapping"
    } else if k == SetupKind::BullbitcoinWallet && f.bull_networks.len() > 1 {
        "add.submit.createConnections"
    } else if k == SetupKind::FileWallet
        && (history_uses_existing(app)
            || (meta(src.id).source_format == Some("wasabi_bundle") && f.wasabi_mode == "connect")
            || (meta(src.id).source_format == Some("btcpay_csv")
                && f.btcpay_csv_mode == "existing_wallet"))
    {
        "add.submit.importTransactions"
    } else if k == SetupKind::FileEnrichment {
        "add.submit.importPricing"
    } else if k == SetupKind::PriorReport {
        "add.submit.archiveReport"
    } else {
        "add.submit.createConnection"
    };
    t(&format!("connections:{key}"))
}

// ---- Validation ------------------------------------------------------------------------------

fn parse_date(s: &str) -> bool {
    crate::ui::date_picker::is_valid_date(s)
}

/// `validateSetupForm`: field key → message.
pub fn validate(app: &mut App) -> Vec<(&'static str, String)> {
    let src = selected(app);
    let m = meta(src.id);
    let k = m.kind();
    let mut e: Vec<(&'static str, String)> = Vec::new();
    let f = form(app);
    let btcpay_existing =
        m.source_format == Some("btcpay_csv") && f.btcpay_csv_mode == "existing_wallet";
    let needs_label = matches!(
        k,
        SetupKind::Descriptor
            | SetupKind::SilentPayment
            | SetupKind::AddressList
            | SetupKind::Samourai
            | SetupKind::Btcpay
            | SetupKind::ExchangeApi
            | SetupKind::BullbitcoinWallet
            | SetupKind::PriorReport
    ) || (k == SetupKind::FileWallet
        && !btcpay_existing
        && !history_uses_existing(app)
        && super::wasabi_connect::target(f).is_none())
        || (k == SetupKind::BackendSettings && src.id == "bitcoin-core");
    if needs_label && txt(&f.label).is_empty() {
        e.push(("label", t("connections:add.validation.labelRequired")));
    }
    let coverage_errors = |e: &mut Vec<(&'static str, String)>| {
        if selected_is_core(app) && form(app).sync_after {
            match &st(app).coverage {
                Coverage::Checking => {
                    e.push(("birthday", t("connections:add.core.coverageChecking")))
                }
                Coverage::BirthdayRequired(_) => e.push((
                    "birthday",
                    t("connections:add.core.birthdayRequiredForPruned"),
                )),
                Coverage::Blocked { message, .. } => e.push(("birthday", message.clone())),
                Coverage::Error { message, .. } => e.push(("backend", message.clone())),
                _ => {}
            }
        }
    };
    let gap_errors =
        |e: &mut Vec<(&'static str, String)>, gap: &str| match gap.trim().parse::<i64>() {
            Ok(g) if g > MAX_GAP => e.push((
                "gapLimit",
                tr(
                    "connections:add.validation.gapMax",
                    &[("max", &crate::format::count(MAX_GAP as usize))],
                ),
            )),
            Ok(g) if g > 0 => {}
            _ => e.push(("gapLimit", t("connections:add.validation.gapPositive"))),
        };
    match k {
        SetupKind::AddressList => {
            if address_list::parse(&f.address_list.text).valid.is_empty() {
                e.push((
                    "addressList",
                    t("connections:add.addressList.errorNeedAddress"),
                ));
            }
            if !address_options(app).is_empty() && f.backend.trim().is_empty() {
                e.push(("backend", t("connections:add.validation.chooseBackend")));
            }
            if !txt(&f.birthday).is_empty() && !parse_date(&f.birthday.text) {
                e.push(("birthday", t("connections:add.validation.birthdayInvalid")));
            }
            coverage_errors(&mut e);
        }
        SetupKind::Descriptor => {
            if txt(&f.wallet_material).is_empty() {
                e.push((
                    "walletMaterial",
                    t("connections:add.validation.pasteWalletMaterial"),
                ));
            } else {
                let d = wallet_material::detect(&f.wallet_material.text);
                if d.kind == wallet_material::Kind::Unknown {
                    e.push(("walletMaterial", d.hint.unwrap_or(d.label)));
                }
            }
            gap_errors(&mut e, &f.gap_limit.text);
            if (src.id != "descriptor" || f.sync_after)
                && !descriptor_options(app).is_empty()
                && f.backend.trim().is_empty()
            {
                e.push(("backend", t("connections:add.validation.chooseBackend")));
            }
            if !txt(&f.birthday).is_empty() && !parse_date(&f.birthday.text) {
                e.push(("birthday", t("connections:add.validation.birthdayInvalid")));
            }
            coverage_errors(&mut e);
        }
        SetupKind::BackendSettings if src.id == "bitcoin-core" => e.extend(core_errors(f)),
        SetupKind::SilentPayment => {
            if txt(&f.sp_descriptor).is_empty() {
                e.push((
                    "spDescriptor",
                    t("connections:add.silentPayments.errorMaterial"),
                ));
            }
            if f.backend.trim().is_empty() {
                e.push(("backend", t("connections:add.validation.chooseBackend")));
            }
            let h = txt(&f.sp_start_height);
            let has_h = !h.is_empty();
            let has_d = !txt(&f.sp_start_date).is_empty();
            if has_h && h.parse::<u64>().map(|v| v.to_string() != h).unwrap_or(true) {
                e.push((
                    "spScanStartHeight",
                    t("connections:add.silentPayments.errorStartHeight"),
                ));
            }
            if !f.sp_full_history && has_d && !parse_date(&f.sp_start_date.text) {
                e.push((
                    "spScanStartDate",
                    t("connections:add.silentPayments.errorStartDate"),
                ));
            }
            if !has_h && !has_d && !f.sp_full_history {
                e.push((
                    "spScanStartHeight",
                    t("connections:add.silentPayments.errorStartPoint"),
                ));
            }
            if f.sp_full_history && !f.sp_ack_full {
                e.push((
                    "spAcknowledgeFullHistoryWarning",
                    t("connections:add.silentPayments.errorFullHistoryAck"),
                ));
            }
            if f.sp_scan_mode == "server_assisted" && !f.sp_ack_server {
                e.push((
                    "spAcknowledgeServerWarning",
                    t("connections:add.silentPayments.errorServerAck"),
                ));
            }
        }
        SetupKind::Samourai => {
            gap_errors(&mut e, &f.gap_limit.text);
            if !descriptor_options(app).is_empty() && f.backend.trim().is_empty() {
                e.push(("backend", t("connections:add.validation.chooseBackend")));
            }
            let s = &f.samourai;
            let built = samourai::build_source_set(
                samourai::Fields {
                    deposit: &s[0].text,
                    badbank: &s[1].text,
                    premix: &s[2].text,
                    postmix: &s[3].text,
                },
                m.network,
            );
            for (section, msg) in &built.errors {
                let key = match *section {
                    "deposit" => "samouraiDeposit",
                    "badbank" => "samouraiBadbank",
                    "premix" => "samouraiPremix",
                    _ => "samouraiPostmix",
                };
                e.push((key, msg.clone()));
            }
            if built.children == 0 && built.xpubs == 0 && built.errors.is_empty() {
                e.push((
                    "samouraiDeposit",
                    t("connections:add.samourai.errorNeedMaterial"),
                ));
            }
        }
        SetupKind::FileWallet => {
            if history_uses_existing(app) && history_target(app).is_none() {
                e.push((
                    "targetWallet",
                    t("connections:add.enrichment.errorChooseWallet"),
                ));
            }
            if m.source_format == Some("wasabi_bundle") && f.wasabi_mode == "connect" {
                if f.wasabi_read.is_none() {
                    e.push((
                        "wasabiConnect",
                        t("connections:add.wasabi.connect.errorFirst"),
                    ));
                }
            } else if m.source_format == Some("wasabi_bundle") && f.wasabi_mode == "rpc" {
                let w = &f.wasabi;
                let b = wasabi::build_bundle(&w[0].text, &w[1].text, &w[2].text, &w[3].text);
                for (key, v) in [
                    ("wasabiHistory", b.errors.history),
                    ("wasabiCoins", b.errors.coins),
                    ("wasabiWalletInfo", b.errors.wallet_info),
                    ("wasabiAdditional", b.errors.additional),
                ] {
                    if let Some(msg) = v {
                        e.push((key, msg));
                    }
                }
            } else if txt(&f.source_file).is_empty() {
                e.push((
                    "sourceFile",
                    t("connections:add.enrichment.errorPickExportFile"),
                ));
            } else if m.source_format == Some("generic_ledger")
                && super::ledger_preview::blocks_submit(app)
            {
                e.push((
                    "sourceFile",
                    t("connections:add.genericLedger.preview.submitBlocked"),
                ));
            }
            if m.source_format == Some("bisq_csv") && txt(&f.companion_file).is_empty() {
                e.push((
                    "companionFile",
                    t("connections:add.exportFile.bisqTransactionsError"),
                ));
            }
            if btcpay_existing {
                if existing_wallets(app).is_empty() {
                    e.push((
                        "targetWallet",
                        t("connections:add.btcpayCsv.errorCreateWalletFirst"),
                    ));
                } else if f.target_wallet.trim().is_empty() {
                    e.push((
                        "targetWallet",
                        t("connections:add.btcpayCsv.errorChooseWallet"),
                    ));
                }
            }
        }
        SetupKind::FileEnrichment => {
            if !is_exchange_evidence(m.source_format) && f.target_wallet.trim().is_empty() {
                e.push((
                    "targetWallet",
                    t("connections:add.enrichment.errorChooseWallet"),
                ));
            }
            if txt(&f.source_file).is_empty() {
                e.push((
                    "sourceFile",
                    t("connections:add.enrichment.errorPickExportFile"),
                ));
            }
        }
        SetupKind::PriorReport => {
            if txt(&f.report_provider).is_empty() {
                e.push((
                    "reportProvider",
                    t("connections:add.priorReport.errorProvider"),
                ));
            }
            if txt(&f.source_file).is_empty() {
                e.push(("sourceFile", t("connections:add.priorReport.errorFile")));
            }
            let y = txt(&f.tax_year);
            if !y.is_empty() && !(y.len() == 4 && y.chars().all(|c| c.is_ascii_digit())) {
                e.push(("taxYear", t("connections:add.priorReport.errorYear")));
            }
        }
        SetupKind::BullbitcoinWallet => {
            if txt(&f.source_file).is_empty() {
                e.push((
                    "sourceFile",
                    t("connections:add.bullWallet.errorPickExport"),
                ));
            }
            if f.bull_networks.is_empty() {
                e.push((
                    "sourceFile",
                    t("connections:add.bullWallet.errorSelectNetwork"),
                ));
            }
            if f.bull_mode == "existing_wallets" {
                if existing_wallets(app).is_empty() {
                    e.push((
                        "sourceFile",
                        t("connections:add.bullWallet.errorCreateWalletsFirst"),
                    ));
                } else if bull_routes(app).iter().any(|(_, w)| w.is_empty()) {
                    e.push((
                        "sourceFile",
                        t("connections:add.bullWallet.errorChooseWalletEach"),
                    ));
                }
            }
        }
        SetupKind::Btcpay => {
            let label = form(app).label.text.trim().to_owned();
            if let Err(msg) = super::btcpay::submit(app, &label) {
                e.push(("backend", msg));
            }
        }
        SetupKind::ExchangeApi => {
            let label = form(app).label.text.trim().to_owned();
            if let Err(msg) = super::exchange::submit(app, &label) {
                e.push(("backend", msg));
            }
        }
        SetupKind::Coinos => {
            let sync = form(app).sync_after;
            if let Err(msg) = super::coinos::submit(app, sync) {
                e.push(("backend", msg));
            }
        }
        SetupKind::Bip329 if txt(&f.bip329_file).is_empty() => {
            e.push(("bip329File", t("connections:add.bip329.errorPickFile")));
        }
        _ => {}
    }
    e
}

// ---- Submit ----------------------------------------------------------------------------------

fn dispatch_job(app: &mut App, mut job: Job, stage: Stage, kind: &str, args: Value) {
    job.stage = stage;
    job.sent = Some((kind.to_owned(), args.clone()));
    if let Some(wallet) = job.exchange_wallet() {
        super::exchange::manual_started(app, wallet);
    }
    let mut args = scoped(app, args);
    job.form.inbox_args(&mut args);
    // A dismissed provider request can be in backoff for minutes. Jobs
    // already find their own reply by ticket, including background jobs.
    let (id, ticket) = match kind {
        "ui.connections.exchange.preview"
        | "ui.connections.exchange.create"
        | "ui.connections.exchange.sync"
        | "ui.connections.coinos.create" => app.send_independent(kind, args, "wallets.add.job"),
        _ => app.send_ticket_id(kind, args, "wallets.add.job"),
    };
    job.request_id = Some(id);
    job.ticket = Some(ticket);
    if job.dismissed {
        stm(app).background_jobs.push(job);
    } else {
        stm(app).job = Some(job);
    }
}

fn send_job(app: &mut App, stage: Stage, kind: &str, args: Value) {
    if let Some(job) = stm(app).job.take() {
        dispatch_job(app, job, stage, kind, args);
    }
}

fn start(app: &mut App, label: &str) {
    let source_id = selected(app).id;
    let form = st(app).form.clone();
    stm(app).job = Some(Job {
        stage: Stage::Create,
        source_id,
        label: label.to_owned(),
        request_id: None,
        ticket: None,
        sync_wallet: None,
        syncs: VecDeque::new(),
        done: None,
        stay_open: false,
        dismissed: false,
        cancelling: false,
        form,
        replay: None,
        sent: None,
        import_after: None,
    });
}

/// The form a step reads: the submitted copy while a submit runs, else the live form.
fn form(app: &App) -> &super::Form {
    match &st(app).job {
        Some(j) => &j.form,
        None => &st(app).form,
    }
}

/// The refused import again, with the user's answer.
pub fn answer_refusal(app: &mut App, answer: crate::wallets::reimport::Answer) {
    if super::submitting(app) {
        return;
    }
    let Some(r) = stm(app).refused.take() else {
        return;
    };
    // The inputs changed since the refusal: its file, format or wallet is not the one on screen.
    if r.inputs != current_inputs(app) {
        return;
    }
    start(app, &r.label);
    if let Some(j) = stm(app).job.as_mut() {
        // The refused job's own ending, whichever import it was.
        j.stay_open = r.stay_open;
        j.done = r.done.clone();
    }
    // The answer buttons go away; the dialog's submit keeps the focus.
    stm(app).focus_required = Some("add-submit");
    let args = r.refusal.answered(&r.args, answer);
    send_job(app, r.stage, &r.kind, args);
}

/// The asset question's answer for `source` when the user gave one (whether or not the import
/// runs right away), and its preview token.
fn answered(
    app: &App,
    source: &crate::wallets::asset_choice::Source,
) -> (Option<&'static str>, Option<String>) {
    st(app)
        .asset_ask
        .as_ref()
        .filter(|a| &a.source == source)
        .map_or((None, None), |a| (a.scope(), a.token.clone()))
}

/// `onSetupSubmit`.
pub fn submit(app: &mut App) {
    if super::submitting(app) {
        return;
    }
    let src = selected(app);
    let m = meta(src.id);
    let k = m.kind();
    if src.id == "bitcoin-core" && (crate::shell::offline(app) || core_waiting(app)) {
        return;
    }
    if src.id == "descriptor" {
        if super::public::review(app).is_none() {
            super::public::preview(app);
            return;
        }
        if missing_backend(app) {
            return;
        }
    }
    if history_import(app) && !is_history_source(src) {
        stm(app).setup_error = Some(t("connections:add.enrichment.errorNoFormat"));
        return;
    }
    if k == SetupKind::Planned {
        stm(app).setup_error = Some(tr(
            "connections:add.planned.body",
            &[("title", &src.title())],
        ));
        return;
    }
    // The browser's own constraint validation runs first: an empty `required` field stops the
    // submit before `onSetupSubmit` sees it.
    if let Some((key, is_select)) = first_required_missing(app) {
        report_validity(app, key, is_select);
        return;
    }
    stm(app).required_hint = None;
    {
        let s = stm(app);
        s.setup_error = None;
        s.last_import = None;
        s.refused = None;
        s.asset_error = None;
    }
    let errors = validate(app);
    stm(app).errors = errors.iter().cloned().collect();
    if !errors.is_empty() {
        if src.id == "descriptor"
            && errors
                .iter()
                .any(|(key, _)| matches!(*key, "birthday" | "gapLimit"))
        {
            stm(app).import.advanced = true;
        }
        return;
    }
    if k == SetupKind::ExchangeApi && super::exchange::test_first(app) {
        return;
    }
    let f = form(app);
    let label = txt(&f.label);
    match k {
        SetupKind::BackendSettings if src.id == "bitcoin-core" => {
            stm(app).core_binding = None;
            stm(app).core_detect_req = None;
            start(app, &label);
            let args = core_probe_args(app);
            send_job(app, Stage::CoreTest, "ui.backends.bitcoinrpc.test", args);
        }
        SetupKind::BackendSettings => open_backend_settings(app),
        SetupKind::Descriptor | SetupKind::AddressList => {
            start(app, &label);
            if form(app).sync_after && selected_is_core(app) {
                let mut args = json!({"backend": form(app).backend});
                if !txt(&form(app).birthday).is_empty() {
                    args["birthday"] = json!(iso_date(&form(app).birthday.text));
                }
                send_job(app, Stage::Coverage, "ui.backends.bitcoinrpc.test", args);
            } else if let Some(job) = stm(app).job.take() {
                after_coverage(app, job);
            }
        }
        SetupKind::SilentPayment => {
            start(app, &label);
            let f = form(app);
            let full = f.sp_full_history;
            let h = txt(&f.sp_start_height).parse::<u64>().ok();
            let args = json!({
                "label": label,
                "kind": "silent-payment",
                "backend": opt(&f.backend),
                "chain": "bitcoin",
                "network": m.network,
                "sp_descriptor": txt(&f.sp_descriptor),
                "sp_scan_mode": f.sp_scan_mode,
                "sp_scan_start_height": if full { None } else { h },
                "sp_scan_start_date": if full { None } else { opt(&iso_date(&f.sp_start_date.text)) },
                "sp_full_history": full,
                "sp_acknowledge_full_history_warning": f.sp_ack_full,
                "sp_acknowledge_server_warning": f.sp_ack_server,
            });
            if let Some(j) = stm(app).job.as_mut() {
                // The scan always runs right after a Silent Payments wallet is saved.
                j.syncs.push_back(SyncTarget::Label(label.clone()));
                j.done = Some((
                    t("connections:add.added.title"),
                    tr(
                        "connections:add.silentPayments.addedBodyScanning",
                        &[("label", &label)],
                    ),
                    ToastTone::Success,
                ));
            }
            send_job(app, Stage::Create, "ui.wallets.create", strip_nulls(args));
        }
        SetupKind::Samourai => {
            start(app, &label);
            let f = form(app);
            let s = &f.samourai;
            let built = samourai::build_source_set(
                samourai::Fields {
                    deposit: &s[0].text,
                    badbank: &s[1].text,
                    premix: &s[2].text,
                    postmix: &s[3].text,
                },
                m.network,
            );
            let args = json!({
                "label": label,
                "backend": opt(&f.backend),
                "network": m.network,
                "gap_limit": txt(&f.gap_limit).parse::<i64>().ok(),
                "source_set": built.source_set,
            });
            send_job(
                app,
                Stage::ImportSamourai,
                "ui.wallets.import_samourai",
                strip_nulls(args),
            );
        }
        SetupKind::FileWallet => submit_file_wallet(app, &label),
        SetupKind::FileEnrichment => {
            start(app, &label);
            let f = form(app);
            let fmt = m.source_format.unwrap_or("");
            let book = is_exchange_evidence(m.source_format);
            let mut args = json!({"source_file": txt(&f.source_file), "source_format": fmt});
            if book {
                args["mode"] = json!(f.bull_import_mode);
            } else {
                args["wallet"] = json!(f.target_wallet);
            }
            if let Some(j) = stm(app).job.as_mut() {
                j.stay_open = false;
            }
            send_job(app, Stage::ImportFile, "ui.wallets.import_file", args);
        }
        SetupKind::PriorReport => {
            start(app, &label);
            let f = form(app);
            let args = json!({
                "provider": txt(&f.report_provider),
                "file_path": txt(&f.source_file),
                "tax_year": opt(&txt(&f.tax_year)),
                "label": if label == src.title() { None } else { Some(label.clone()) },
            });
            send_job(
                app,
                Stage::PriorReport,
                "ui.documents.import_report",
                strip_nulls(args),
            );
        }
        SetupKind::BullbitcoinWallet => {
            start(app, &label);
            let f = form(app);
            let args = if f.bull_mode == "existing_wallets" {
                let routes: Vec<Value> = bull_routes(app)
                    .into_iter()
                    .map(|(n, w)| json!({"wallet": w, "network": n}))
                    .collect();
                json!({"mode": "existing_wallets", "label": label, "source_file": txt(&f.source_file), "routes": routes})
            } else {
                json!({"mode": "wallet_sources", "label": label, "source_file": txt(&f.source_file), "networks": f.bull_networks})
            };
            send_job(
                app,
                Stage::BullCreate,
                "ui.connections.bullbitcoin_wallet.create",
                args,
            );
        }
        SetupKind::Coinos => {
            let sync = form(app).sync_after;
            if let Ok(args) = super::coinos::submit(app, sync) {
                start(app, &label);
                send_job(
                    app,
                    Stage::CoinosCreate,
                    "ui.connections.coinos.create",
                    args,
                );
            }
        }
        SetupKind::Btcpay => {
            if let Ok(args) = super::btcpay::submit(app, &label) {
                start(app, &label);
                send_job(
                    app,
                    Stage::BtcpayCreate,
                    "ui.connections.btcpay.create",
                    args,
                );
            }
        }
        SetupKind::ExchangeApi => {
            if let Ok(mut args) = super::exchange::submit(app, &label) {
                // Importing right away: check the assets first, unless the exchange reads only
                // Bitcoin (docs/reference/exchange-desktop.md#other-crypto-assets). A key added
                // to an existing wallet keeps that wallet's scope and syncs it afterwards, so
                // it sends no preview.
                let attaching = args.get("wallet").is_some();
                let exchange = m.exchange.unwrap_or("");
                let source = crate::wallets::asset_choice::Source::Exchange(
                    super::exchange::current_credentials(app),
                );
                if !attaching
                    && st(app).form.sync_after
                    && crate::wallets::asset_choice::exchange_asks(exchange)
                {
                    if asset_scope_for(app, &label, source.clone()).is_none() {
                        return;
                    }
                    // The create syncs exactly the previewed history.
                    if let (_, Some(token)) = answered(app, &source) {
                        args["preview_token"] = json!(token);
                    }
                }
                // The scope holds even when the history is imported later.
                if let (false, (Some(scope), _)) = (attaching, answered(app, &source)) {
                    args["asset_scope"] = json!(scope);
                }
                start(app, &label);
                send_job(
                    app,
                    Stage::ExchangeCreate,
                    "ui.connections.exchange.create",
                    args,
                );
            }
        }
        SetupKind::Bip329 => {
            start(app, &label);
            let file = txt(&form(app).bip329_file);
            if st(app).bip329_preview.is_none() {
                send_job(
                    app,
                    Stage::Bip329Preview,
                    "ui.metadata.bip329.preview",
                    json!({"file": file}),
                );
            } else {
                send_job(
                    app,
                    Stage::Bip329Import,
                    "ui.metadata.bip329.import",
                    json!({"file": file}),
                );
            }
        }
        SetupKind::Planned => {}
    }
}

/// The first empty field the web marks `required` (and not read-only or disabled), in the
/// form's order, as the browser's constraint validation finds it: (control key, is a select).
pub fn first_required_missing(app: &App) -> Option<(&'static str, bool)> {
    let src = selected(app);
    let m = meta(src.id);
    let f = &st(app).form;
    let empty = |e: &rune::TextEdit| e.text.is_empty();
    let backend_required = |opts: Vec<Value>| !opts.is_empty() && f.backend.is_empty();
    let label_shown = matches!(
        m.kind(),
        SetupKind::Descriptor
            | SetupKind::AddressList
            | SetupKind::SilentPayment
            | SetupKind::Samourai
            | SetupKind::PriorReport
            | SetupKind::BullbitcoinWallet
            | SetupKind::Btcpay
            | SetupKind::ExchangeApi
    ) || (m.kind() == SetupKind::FileWallet
        && !(m.source_format == Some("btcpay_csv") && f.btcpay_csv_mode == "existing_wallet")
        && !history_uses_existing(app)
        && super::wasabi_connect::target(f).is_none())
        || (m.kind() == SetupKind::BackendSettings && src.id == "bitcoin-core");
    if label_shown && empty(&f.label) {
        return Some(("connection-label", false));
    }
    let text = |missing: bool, key: &'static str| missing.then_some((key, false));
    let select = |missing: bool, key: &'static str| missing.then_some((key, true));
    // The source-file input is `required` except for the generic ledger (read-only there).
    let file_required = m.source_format != Some("generic_ledger");
    match m.kind() {
        SetupKind::Descriptor => select(
            (src.id != "descriptor" || f.sync_after) && backend_required(descriptor_options(app)),
            "connection-backend",
        )
        .or_else(|| text(empty(&f.wallet_material), "connection-wallet-material")),
        SetupKind::AddressList => {
            select(backend_required(address_options(app)), "connection-backend")
        }
        SetupKind::Samourai => select(
            backend_required(descriptor_options(app)),
            "connection-backend",
        ),
        SetupKind::SilentPayment => select(
            backend_required(silent_payment_options(app)),
            "connection-backend",
        )
        .or_else(|| text(empty(&f.sp_descriptor), "connection-sp-descriptor")),
        SetupKind::FileWallet => {
            if m.source_format == Some("wasabi_bundle") && f.wasabi_mode == "connect" {
                None
            } else if m.source_format == Some("wasabi_bundle") && f.wasabi_mode == "rpc" {
                text(empty(&f.wasabi[0]), "connection-wasabi-history")
            } else if m.source_format == Some("btcpay_csv")
                && f.btcpay_csv_mode == "existing_wallet"
            {
                select(
                    !existing_wallets(app).is_empty() && f.target_wallet.is_empty(),
                    "connection-btcpay-csv-target-wallet",
                )
                .or_else(|| text(empty(&f.source_file), "connection-source-file"))
            } else {
                let bisq = m.source_format == Some("bisq_csv");
                text(
                    file_required && empty(&f.source_file),
                    "connection-source-file",
                )
                .or_else(|| {
                    text(
                        bisq && empty(&f.companion_file),
                        "connection-companion-file",
                    )
                })
            }
        }
        SetupKind::FileEnrichment => select(
            !is_exchange_evidence(m.source_format) && f.target_wallet.is_empty(),
            "connection-target-wallet",
        )
        .or_else(|| text(empty(&f.source_file), "connection-source-file")),
        SetupKind::PriorReport => text(empty(&f.report_provider), "connection-report-provider")
            .or_else(|| text(empty(&f.source_file), "connection-source-file")),
        SetupKind::BullbitcoinWallet => text(empty(&f.source_file), "connection-source-file"),
        SetupKind::Bip329 => text(empty(&f.bip329_file), "connection-bip329-file"),
        _ => None,
    }
}

/// The browser's validation bubble for an empty `required` control (WebKit's wording, as the
/// desktop webview shows it): the control takes focus and the bubble names what is missing.
fn report_validity(app: &mut App, key: &'static str, is_select: bool) {
    let message = crate::i18n::t_in(
        if is_select {
            "common:validation.selectListItem"
        } else {
            "common:validation.fillOutField"
        },
        app.prefs.lang,
    );
    let until = app.clock + super::REQUIRED_HINT_SECS;
    let s = stm(app);
    s.required_hint = Some(super::RequiredHint {
        key,
        message,
        until,
    });
    s.focus_required = Some(key);
}

fn opt(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

/// Removes `null` members (the web's `undefined` args are not sent).
fn strip_nulls(mut v: Value) -> Value {
    if let Some(o) = v.as_object_mut() {
        o.retain(|_, x| !x.is_null());
    }
    v
}

/// A date field's value as `YYYY-MM-DD` (`YYYY-MM-DD`, `mm/dd/yyyy`, or `dd.mm.yyyy` is
/// converted with strict calendar validation).
pub fn iso_date(s: &str) -> String {
    crate::ui::date_picker::normalize_date(s).unwrap_or_else(|| s.trim().to_owned())
}

fn after_coverage(app: &mut App, mut job: Job) {
    let m = meta(job.source_id);
    if m.kind() == SetupKind::Descriptor {
        let bare = wallet_material::detect(&job.form.wallet_material.text).kind
            == wallet_material::Kind::BareXpub;
        if bare && job.form.script_type.is_empty() {
            if job.source_id == "descriptor" {
                return fail_job(app, job, t("connections:walletImport.invalid"));
            }
            let args = json!({
                "wallet_material": txt(&job.form.wallet_material),
                "backend": opt(&job.form.backend),
                "chain": m.chain,
                "network": m.network,
            });
            dispatch_job(
                app,
                job,
                Stage::DetectScripts,
                "ui.wallets.detect_script_types",
                strip_nulls(args),
            );
            return;
        }
        let types = if bare {
            Some(vec![job.form.script_type.clone()])
        } else {
            None
        };
        create_descriptor(app, job, types);
    } else {
        let parsed = address_list::parse(&job.form.address_list.text);
        let label = job.label.clone();
        let args = json!({
            "label": label,
            "kind": m.wallet_kind.unwrap_or("address"),
            "backend": opt(&job.form.backend),
            "chain": m.chain,
            "network": m.network,
            "addresses": parsed.valid,
            "birthday": opt(&iso_date(&job.form.birthday.text)),
        });
        if job.form.sync_after {
            job.syncs.push_back(SyncTarget::Label(label.clone()));
        }
        job.done = Some((
            t("connections:add.added.title"),
            tc(
                "connections:add.addressList.addedBody",
                parsed.valid.len(),
                &[("label", &label)],
            ),
            ToastTone::Success,
        ));
        dispatch_job(
            app,
            job,
            Stage::Create,
            "ui.wallets.create",
            strip_nulls(args),
        );
    }
}

fn create_descriptor(app: &mut App, mut job: Job, script_types: Option<Vec<String>>) {
    let m = meta(job.source_id);
    let label = job.label.clone();
    let args = json!({
        "label": label,
        "kind": m.wallet_kind.unwrap_or("descriptor"),
        "backend": opt(&job.form.backend),
        "chain": m.chain,
        "network": job.form.import_network.as_deref().or(m.network),
        "wallet_material": txt(&job.form.wallet_material),
        "script_types": script_types,
        "gap_limit": txt(&job.form.gap_limit).parse::<i64>().ok(),
        "birthday": opt(&iso_date(&job.form.birthday.text)),
    });
    if job.form.sync_after {
        job.syncs.push_back(SyncTarget::Label(label.clone()));
    }
    job.done = Some((
        t("connections:add.added.title"),
        tr("connections:add.added.body", &[("label", &label)]),
        ToastTone::Success,
    ));
    dispatch_job(
        app,
        job,
        Stage::Create,
        "ui.wallets.create",
        strip_nulls(args),
    );
}

/// Import arguments for `wallet` with the Wasabi history a form has: the one the daemon read
/// and holds, or pasted responses. `None` for a file or another source.
fn wasabi_import(source_format: Option<&str>, f: &super::Form, wallet: &Value) -> Option<Value> {
    if source_format != Some("wasabi_bundle") {
        return None;
    }
    let w = &f.wasabi;
    let mut args = json!({"wallet": wallet, "source_format": "wasabi_bundle"});
    match f.wasabi_mode {
        "connect" => args["wasabi_read"] = f.wasabi_read.as_ref()?["read"].clone(),
        "rpc" => {
            args["source_bundle"] =
                wasabi::build_bundle(&w[0].text, &w[1].text, &w[2].text, &w[3].text).bundle?;
            args["record_run"] = json!(true);
        }
        _ => return None,
    }
    Some(args)
}

fn submit_file_wallet(app: &mut App, label: &str) {
    let src = selected(app);
    let m = meta(src.id);
    let f = form(app);
    let fmt = if src.id == "csv" {
        f.source_format
    } else {
        m.source_format.unwrap_or("")
    };
    if fmt.is_empty() {
        stm(app).setup_error = Some(t("connections:add.enrichment.errorNoFormat"));
        return;
    }
    start(app, label);
    let f = form(app);
    if history_uses_existing(app) {
        // Review's history import into the wallet it named: rows only, no new wallet.
        let Some(target) = history_target(app) else {
            return fail(app, t("connections:add.enrichment.errorChooseWallet"));
        };
        let id = target.get("id").cloned().unwrap_or(Value::Null);
        let wasabi = wasabi_import(m.source_format, f, &id);
        // A path the user chose here is kept for importing it again (`withReplay`); a bundle
        // is not.
        let replay = wasabi.is_none().then(|| Replay {
            wallet: id.as_str().unwrap_or_default().to_owned(),
            source_format: fmt.to_owned(),
            source_file: txt(&f.source_file),
        });
        let mut args = wasabi.unwrap_or_else(
            || json!({"wallet": id, "source_format": fmt, "source_file": txt(&f.source_file)}),
        );
        bisq_args(f, fmt, &mut args);
        if let Some(j) = stm(app).job.as_mut() {
            j.replay = replay;
        }
        send_job(app, Stage::ImportFile, "ui.wallets.import_file", args);
        return;
    }
    if m.source_format == Some("btcpay_csv")
        && f.btcpay_csv_mode == "existing_wallet"
        && !history_import(app)
    {
        let target = f.target_wallet.trim().to_owned();
        let args =
            json!({"wallet": target, "source_file": txt(&f.source_file), "source_format": fmt});
        if let Some(j) = stm(app).job.as_mut() {
            j.done = Some((
                t("connections:add.btcpayCsv.importedTitle"),
                tr(
                    "connections:add.btcpayCsv.importedBody",
                    &[("wallet", &target)],
                ),
                ToastTone::Success,
            ));
        }
        send_job(app, Stage::ImportFile, "ui.wallets.import_file", args);
        return;
    }
    let update = super::wasabi_connect::target(f).and_then(|(id, wallet)| {
        wasabi_import(m.source_format, f, &json!(id)).map(|args| (wallet, args))
    });
    if let Some((wallet, args)) = update {
        // The history of a wallet the book already has: rows only, no new wallet.
        if let Some(j) = stm(app).job.as_mut() {
            j.label = wallet.clone();
            j.done = Some((
                t("connections:add.wasabi.connect.updatedTitle"),
                tr(
                    "connections:add.wasabi.connect.updatedBody",
                    &[("wallet", &wallet)],
                ),
                ToastTone::Success,
            ));
        }
        send_job(app, Stage::ImportFile, "ui.wallets.import_file", args);
        return;
    }
    let rpc = m.source_format == Some("wasabi_bundle") && f.wasabi_mode != "bundle-file";
    // A provider file that may hold other crypto assets is read first, so its source keeps them
    // (docs/reference/imports.md#choosing-the-assets-before-the-first-import).
    let asks = !rpc && crate::wallets::asset_choice::FILE_FORMATS.contains(&fmt);
    let source = crate::wallets::asset_choice::Source::File {
        format: fmt.to_owned(),
        path: txt(&f.source_file),
    };
    if asks && asset_scope_for(app, label, source.clone()).is_none() {
        return;
    }
    // The scope holds even when the file is imported later; the token binds an import now.
    let (scope, token) = answered(app, &source);
    let token = token.filter(|_| st(app).form.sync_after);
    let f = &st(app).form;
    let mut args =
        json!({"label": label, "kind": m.wallet_kind.unwrap_or("custom"), "source_format": fmt});
    if let Some(scope) = scope {
        args["asset_scope"] = json!(scope);
    }
    if let Some(token) = &token {
        args["preview_token"] = json!(token);
    }
    // A file Smart Import found in a folder has no path to keep: the wallet starts without one
    // and the file is imported once.
    let once = f.inbox_file().is_some_and(|i| i.selection.is_some());
    if !rpc && !once {
        args["source_file"] = json!(txt(&f.source_file));
    }
    if !once {
        bisq_args(f, fmt, &mut args);
    }
    let sync = (f.sync_after || once) && !rpc;
    // The sync imports the file the user chose here; its result keeps the path for importing
    // it again (`withReplay`).
    let replay = (sync && !once).then(|| Replay {
        wallet: label.to_owned(),
        source_format: fmt.to_owned(),
        source_file: txt(&f.source_file),
    });
    let import_after = token.as_ref().filter(|_| sync).map(|token| {
        json!({"wallet": label, "source_file": txt(&f.source_file), "source_format": fmt, "preview_token": token})
    });
    let import_after = import_after.or_else(|| {
        once.then(|| {
            let mut args =
                json!({"wallet": label, "source_file": txt(&f.source_file), "source_format": fmt});
            bisq_args(f, fmt, &mut args);
            args
        })
    });
    if let Some(j) = stm(app).job.as_mut() {
        // The answered import imports exactly the previewed file; any other runs as a sync.
        match import_after {
            Some(args) => j.import_after = Some(args),
            None if sync => j.syncs.push_back(SyncTarget::Label(label.to_owned())),
            None => {}
        }
        j.replay = replay;
        let body = if f_sync(sync) {
            tr("connections:add.added.bodyImported", &[("label", label)])
        } else {
            tr("connections:add.added.body", &[("label", label)])
        };
        j.done = Some((t("connections:add.added.title"), body, ToastTone::Success));
    }
    send_job(app, Stage::Create, "ui.wallets.create", args);
}

fn f_sync(b: bool) -> bool {
    b
}

/// `coreRpcConfig` / `coreRpcProbeArgs`.
fn core_config_for(f: &super::Form) -> Value {
    let mut c = json!({"display_name": txt(&f.label)});
    if !f.core_credential_ref.is_empty() {
        return c;
    }
    if f.core_auth == "cookiefile" {
        c["cookiefile"] = json!(crate::core_rpc::cookie_path(
            &f.core_cookiefile.text,
            &f.core_network
        ));
    } else {
        c["username"] = json!(txt(&f.core_user));
        c["password"] = json!(f.core_pass.text);
    }
    c
}

pub fn core_probe_args(app: &App) -> Value {
    let f = &st(app).form;
    if !f.core_credential_ref.is_empty() {
        with_core_folder(
            f,
            json!({"credential_ref": f.core_credential_ref, "timeout": 10}),
        )
    } else {
        json!({"url": crate::core_rpc::endpoint(&f.core_url.text), "network": if f.core_network.is_empty() { "main" } else { f.core_network.as_str() }, "config": core_config_for(f), "timeout": 10})
    }
}

/// `backendNameFromLabel`.
pub(super) fn backend_name_from_label(label: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in label.trim().to_lowercase().chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            out.push(c);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    let s = out.trim_matches('-').to_owned();
    if s.is_empty() {
        "bitcoin-core".into()
    } else {
        s
    }
}

fn core_backend_args_for(f: &super::Form) -> Value {
    let mut a = json!({
        "name": backend_name_from_label(&f.label.text),
        "kind": "bitcoinrpc",
        "url": crate::core_rpc::endpoint(&f.core_url.text),
        "chain": "bitcoin",
        "network": if f.core_network.is_empty() { "main" } else { f.core_network.as_str() },
        "config": core_config_for(f),
    });
    if !f.core_credential_ref.is_empty() {
        a["credential_ref"] = json!(f.core_credential_ref);
        a = with_core_folder(f, a);
    }
    a
}

/// A login found in a picked data folder resolves only with that folder.
fn with_core_folder(f: &super::Form, mut args: Value) -> Value {
    if !f.core_folder.is_empty() {
        args["core_folder"] = json!(f.core_folder);
    }
    args
}

/// `openBackendSettings`: remember the setup, close, open Settings → Backends.
pub fn open_backend_settings(app: &mut App) {
    let id = selected(app).id;
    stm(app).deferred = Some(id);
    app.ov.add_open = false;
    app.navigate("/settings/backends");
}

/// `openConfiguredBackendSettings`.
pub fn open_configured_backend(app: &mut App, settings_hash: Option<String>) {
    app.ov.add_open = false;
    let hash = settings_hash.unwrap_or_else(|| "bitcoin".into());
    app.navigate(&format!("/settings/{hash}"));
}

/// The `wallet_kind_mismatch` refusal of a file import, in the desktop's
/// words: the platform the wallet belongs to (its kind, or the platform a
/// generic wallet is bound to), else its kind.
fn wallet_kind_refusal(error: &Value) -> String {
    let detail = |key: &str| error["details"][key].as_str().unwrap_or("").to_owned();
    let actual = Some(detail("wallet_platform"))
        .filter(|platform| !platform.is_empty())
        .unwrap_or_else(|| detail("wallet_kind"));
    tr(
        "connections:exchange.error.walletKindImport",
        &[
            ("wallet", &detail("wallet")),
            ("actual", &actual),
            ("kind", &detail("required_kind")),
        ],
    )
}

fn fail(app: &mut App, message: String) {
    let job = stm(app).job.take();
    match job {
        Some(j) => fail_job(app, j, message),
        None => {
            let s = stm(app);
            s.progress = None;
            s.setup_error = Some(message);
            app.refresh_reads();
            app.send("ui.wallets.list", Value::Null, "wallets.add.wallets");
        }
    }
}

fn fail_job(app: &mut App, job: Job, message: String) {
    if job.dismissed {
        let body = if job.label.trim().is_empty() {
            message
        } else {
            tr(
                "connections:add.dismissed.failedBody",
                &[("label", &job.label), ("error", &message)],
            )
        };
        app.toast(
            ToastTone::Error,
            &t("connections:add.dismissed.failedTitle"),
            Some(body),
            Some("connection-setup"),
        );
    } else {
        let s = stm(app);
        s.progress = None;
        s.setup_error = Some(message);
    }
    app.refresh_reads();
    app.send("ui.wallets.list", Value::Null, "wallets.add.wallets");
}

/// Both creation with a preview and the separate first sync can stop after
/// the wallet and its key have been saved. A changed-rows decision belongs
/// to that wallet's card, never to an editable form for another source.
fn first_sync_interrupted(
    app: &mut App,
    mut job: Job,
    wallet: Option<&str>,
    error: &Value,
    message: Option<&str>,
) {
    let exchange = meta(job.source_id).exchange.unwrap_or("");
    let label = job.label.clone();
    let dismissed = job.dismissed;
    job.stay_open = false;
    let info = if crate::wallets::reimport::Refusal::of(error).is_some() {
        job.done = None;
        super::exchange::sync_paused(app, &label);
        None
    } else {
        let info = super::exchange::model::ErrorInfo::from_reply(error, message);
        let detail = super::exchange::error_text(super::exchange::provider_name(exchange), &info);
        job.done = Some((
            t("connections:exchange.added.syncFailed"),
            tr(
                "connections:exchange.added.retry",
                &[("label", &label), ("error", &detail)],
            ),
            ToastTone::Error,
        ));
        Some(info)
    };
    finish_job(app, job);
    if dismissed {
        super::exchange::card_result(app, wallet, info);
    } else if let Some(id) = wallet.filter(|id| !id.is_empty()) {
        super::exchange::show_saved_wallet(app, id, label, exchange, info);
    }
}

fn finish_job(app: &mut App, job: Job) {
    if !job.dismissed {
        stm(app).progress = None;
    }
    let went_well = !matches!(&job.done, Some((.., ToastTone::Error | ToastTone::Info)));
    if let Some((title, body, tone)) = job.done {
        app.toast(tone, &title, Some(body), Some("connection-setup"));
    }
    app.refresh_reads();
    app.send("ui.wallets.list", Value::Null, "wallets.add.wallets");
    if let Some(file) = job.form.inbox_file().filter(|_| went_well) {
        crate::wallets::imports::finished(app, &file.key);
    }
    if !job.dismissed {
        // A Bisq import that held trades keeps its summary open: those trades booked nothing, and
        // the toast alone would read as success.
        // So does one whose skipped crypto rows the user can still choose to track.
        let held = st(app).last_import.as_ref().is_some_and(|r| {
            !super::bisq::held_lines(r).is_empty() || crate::wallets::assets::actionable(r)
        });
        if !job.stay_open && !held {
            super::close(app);
        }
    }
}

fn send_freshness_cancel(
    app: &mut App,
    target_request_id: Option<&str>,
    job_id: Option<&str>,
) -> bool {
    let mut args = serde_json::Map::new();
    if let Some(req_id) = target_request_id.map(str::trim).filter(|s| !s.is_empty()) {
        args.insert("target_request_id".into(), json!(req_id));
    }
    if let Some(jid) = job_id.map(str::trim).filter(|s| !s.is_empty()) {
        args.insert("job_id".into(), json!(jid));
    }
    if args.is_empty() {
        return false;
    }
    let args = scoped(app, Value::Object(args));
    app.send("ui.freshness.cancel", args, "wallets.add.cancel");
    true
}

/// Requests cancellation of an active scan during `Stage::Sync` and keeps tracking the job until
/// the daemon's freshness worker exits and replies (so reads refresh only once the slot is free).
pub fn stop_scan(app: &mut App) {
    let Some((stage, req_id, cancelling)) = st(app)
        .job
        .as_ref()
        .map(|j| (j.stage.clone(), j.request_id.clone(), j.cancelling))
    else {
        stm(app).progress = None;
        return;
    };
    if stage != Stage::Sync || cancelling {
        return;
    }
    let job_id = st(app).progress.as_ref().and_then(|p| p.job_id.clone());
    send_freshness_cancel(app, req_id.as_deref(), job_id.as_deref());
    if let Some(j) = stm(app).job.as_mut() {
        j.cancelling = true;
        j.syncs.clear();
    }
}

/// A read-only preview can be abandoned. A submitted save must keep its
/// source and inputs until the result has been handled.
pub(super) fn can_change_source_mode(app: &App) -> bool {
    st(app)
        .job
        .as_ref()
        .is_none_or(|j| j.stage == Stage::AssetPreview)
}

pub(super) fn dismiss_asset_preview(app: &mut App) {
    if st(app)
        .job
        .as_ref()
        .is_some_and(|job| job.stage == Stage::AssetPreview)
    {
        dismiss_job(app);
    }
}

/// Dismisses the dialog mid-submit without leaving half-configured connections behind:
/// required multi-step writes continue in `background_jobs`, optional post-create scans are
/// skipped with a summary toast, and an active `Stage::Sync` is cancelled and tracked through
/// worker exit before reads refresh.
pub fn dismiss_job(app: &mut App) {
    let Some(mut job) = stm(app).job.take() else {
        stm(app).progress = None;
        return;
    };
    let prog_job_id = stm(app).progress.take().and_then(|p| p.job_id);
    // Previews write nothing: closing drops them (the asset question is asked again).
    if job.stage == Stage::Bip329Preview {
        return;
    }
    if job.stage == Stage::AssetPreview {
        if let Some(id) = &job.request_id
            && job
                .sent
                .as_ref()
                .is_some_and(|(kind, _)| kind == "ui.connections.exchange.preview")
        {
            super::exchange::cancel_setup(app, id);
        }
        stm(app).asset_ask_pending = None;
        return;
    }
    job.dismissed = true;
    if job.stage == Stage::Sync {
        job.syncs.clear();
        if !job.cancelling {
            send_freshness_cancel(app, job.request_id.as_deref(), prog_job_id.as_deref());
            job.cancelling = true;
        }
    }
    stm(app).background_jobs.push(job);
}

/// Live `ui.wallets.sync.progress` updates while Add connection is running `Stage::Sync`.
pub fn on_progress(app: &mut App, tag: &str, request_id: &str, env: &Value) {
    if tag != "wallets.add.job" {
        return;
    }
    let Some((expected_id, expected_wallet)) = st(app).job.as_ref().and_then(|j| {
        (j.stage == Stage::Sync).then(|| {
            (
                j.request_id.clone(),
                j.sync_wallet
                    .as_ref()
                    .map_or(j.label.as_str(), SyncTarget::label)
                    .to_owned(),
            )
        })
    }) else {
        return;
    };
    if let Some(exp) = expected_id.as_deref()
        && !request_id.is_empty()
        && exp != request_id
    {
        return;
    }
    let data = &env["data"];
    let p = if data.get("phase").and_then(Value::as_str).is_none()
        && data.get("progress").is_some_and(Value::is_object)
    {
        &data["progress"]
    } else {
        data
    };
    let prev = st(app)
        .progress
        .as_ref()
        .map(|pr| pr.percent)
        .unwrap_or(crate::shell::maint::STARTING_VALUE);
    let percent = crate::shell::maint::progress_value(p, prev);
    let slot = stm(app).progress.get_or_insert_with(|| SyncProgress {
        wallet: expected_wallet.clone(),
        ..SyncProgress::default()
    });
    if slot.wallet.is_empty() {
        slot.wallet = expected_wallet;
    }
    if let Some(id) = p
        .get("job_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        slot.job_id = Some(id.to_owned());
    }
    if let Some(ph) = p
        .get("phase")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        slot.phase = Some(ph.to_owned());
        slot.core_step = crate::shell::maint::core_step(p);
    }
    if let Some(done) = p.get("processed").and_then(Value::as_u64) {
        slot.processed = done;
    }
    if let Some(total) = p.get("total").and_then(Value::as_u64) {
        slot.total = total;
    }
    slot.percent = percent;
}

fn next_sync_job(app: &mut App, mut job: Job) {
    if job.dismissed && !job.syncs.is_empty() {
        job.syncs.clear();
        job.done = Some((
            t("connections:add.dismissed.savedScanSkippedTitle"),
            tr(
                "connections:add.dismissed.savedScanSkippedBody",
                &[("label", &job.label)],
            ),
            ToastTone::Info,
        ));
        return finish_job(app, job);
    }
    match job.syncs.pop_front() {
        Some(target) => {
            if !job.dismissed {
                stm(app).progress = Some(SyncProgress {
                    wallet: target.label().to_owned(),
                    percent: crate::shell::maint::STARTING_VALUE,
                    ..SyncProgress::default()
                });
            }
            let (kind, args) = match &target {
                SyncTarget::Label(label) => ("ui.wallets.sync", json!({"wallet":label})),
                SyncTarget::Saved { id, .. } => (
                    "ui.wallets.sync_checked",
                    json!({"wallet":id, "expected_wallet_id":id, "process_journals":true}),
                ),
            };
            job.sync_wallet = Some(target);
            dispatch_job(app, job, Stage::Sync, kind, args);
        }
        None => finish_job(app, job),
    }
}

/// `importResultFromSyncResult`: an import-shaped sync result becomes the summary.
fn import_result_from_sync(result: &Value) -> Option<Value> {
    let has = ["imported", "skipped", "updated"]
        .iter()
        .any(|k| result.get(k).is_some_and(Value::is_number))
        || result.get("inserted_records").is_some_and(Value::is_array)
        || result.get("updated_records").is_some_and(Value::is_array);
    has.then(|| result.clone())
}

/// An import result for the summary, with the replay of the job that produced it; the asset
/// scope notice under it starts over.
fn set_last_import(app: &mut App, job: &mut Job, result: Value) {
    let mut replay = job.replay.take();
    // The rows went to the wallet holding the exchange account: a replay goes there too, so
    // tracking more assets re-scopes and re-imports the same wallet.
    if let (Some(r), Some(home)) = (
        replay.as_mut(),
        result["merged_into"]["wallet_id"]
            .as_str()
            .or_else(|| result["merged_into"]["wallet"].as_str()),
    ) {
        r.wallet = home.to_owned();
    }
    let s = stm(app);
    s.last_import = Some(result);
    s.last_import_replay = replay;
    crate::wallets::assets::reset(app, crate::wallets::assets::Surface::Import);
}

fn sync_failure_detail(results: &[Value]) -> Option<String> {
    let bad = results
        .iter()
        .find(|x| x.get("status").and_then(Value::as_str) != Some("synced"))?;
    let pick = |v: Option<&Value>| {
        v.and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    pick(bad.get("message"))
        .or_else(|| pick(bad.pointer("/error/message")))
        .or_else(|| pick(bad.get("reason")))
        .or_else(|| pick(bad.get("error")))
        .or_else(|| pick(bad.get("status")))
}

/// Whether `job`'s step is the one answering now: by its ticket, or for an answer or a job
/// without one, any.
fn answers_job(app: &App, job: &Job) -> bool {
    match &job.ticket {
        Some(ticket) if app.delivering_ticketed() => ticket.answers(app),
        _ => true,
    }
}

fn take_matching_job(app: &mut App) -> Option<Job> {
    if st(app).job.as_ref().is_some_and(|j| answers_job(app, j)) {
        return stm(app).job.take();
    }
    let bg = &st(app).background_jobs;
    let idx = if app.delivering_ticketed() {
        bg.iter()
            .position(|j| j.ticket.as_ref().is_some_and(|ticket| ticket.answers(app)))
    } else if bg.len() == 1 {
        Some(0)
    } else {
        None
    };
    idx.map(|i| stm(app).background_jobs.remove(i))
}

const WASABI_KEYS: &str = "ui.backends.wasabi.keys";

/// The keys of the wallet this job's last request imported into, when the user wanted them.
fn wasabi_keys(job: &Job) -> Option<Value> {
    if meta(job.source_id).source_format != Some("wasabi_bundle") {
        return None;
    }
    super::wasabi_connect::keys_request(&job.form, &job.sent.as_ref()?.1["wallet"])
}

/// The history is in, or waits for these keys; either way the dialog is done.
fn wasabi_keys_done(app: &mut App, mut job: Job, imported: bool, r: &Reply) {
    let say = |k: &str| t(&format!("connections:add.wasabi.connect.{k}"));
    let ready = r.error.is_none() && r.data["state"] == "ready";
    if !imported && !ready {
        return fail_job(app, job, say("keyMissing"));
    }
    if !ready {
        job.done = Some((
            say("keysFailedTitle"),
            say("keysFailedBody"),
            ToastTone::Warning,
        ));
    } else if !imported {
        job.done = Some((say("keysFirstTitle"), say("keysFirstBody"), ToastTone::Info));
    } else if r.data["added"].as_u64().unwrap_or(0) > 0 {
        job.done = Some((
            say("keysAddedTitle"),
            say("keysAddedBody"),
            ToastTone::Success,
        ));
    }
    finish_job(app, job);
}

/// The network a reachable node runs on, when it is not the chosen one and the book has none
/// yet. The address stays: the node answered there.
fn node_network(r: &Reply, form: &super::Form) -> Option<&'static str> {
    let node = (r.data["chain"].as_str()).or_else(|| r.data["network"].as_str())?;
    (form.core_unbound
        && r.data["reachable"] == true
        && !crate::core_rpc::matches_network(node, &form.core_network))
    .then(|| {
        super::setup::CORE_NETWORKS
            .into_iter()
            .find(|name| crate::core_rpc::matches_network(node, name))
    })?
}

fn on_job(app: &mut App, r: &Reply) {
    let Some(mut job) = take_matching_job(app) else {
        return;
    };
    if job.stage == Stage::Sync && job.cancelling {
        job.done = Some((
            t("connections:add.dismissed.scanStoppedTitle"),
            tr(
                "connections:add.dismissed.savedScanStopped",
                &[("label", &job.label)],
            ),
            ToastTone::Info,
        ));
        job.stay_open = false;
        finish_job(app, job);
        return;
    }
    if let Stage::WasabiKeys { imported } = job.stage {
        return wasabi_keys_done(app, job, imported, r);
    }
    if r.error_detail["code"] == "wallet_key_missing" {
        return match wasabi_keys(&job) {
            Some(args) => {
                let stage = Stage::WasabiKeys { imported: false };
                dispatch_job(app, job, stage, WASABI_KEYS, args)
            }
            None => fail_job(app, job, t("connections:add.wasabi.connect.keyMissing")),
        };
    }
    // Saving gives the book this network, so the user sees it before that.
    if job.stage == Stage::CoreTest
        && let Some(network) = node_network(r, &job.form)
    {
        // A dismissed test says nothing about the form that is open now.
        if !job.dismissed {
            stm(app).form.core_network = network.into();
        }
        let shown = super::setup::core_network_label(network);
        let note = tr("connections:add.core.nodeNetwork", &[("network", &shown)]);
        return fail_job(app, job, note);
    }
    if job.stage == Stage::CoreTest
        && let Some(key) = crate::core_rpc::test_error(r, &job.form.core_network)
    {
        return fail_job(app, job, t(key));
    }
    if let Some(e) = &r.error {
        if job.stage == Stage::ExchangeSync && r.error_detail["code"] != "stale_context" {
            let wallet = job.exchange_wallet().map(str::to_owned);
            return first_sync_interrupted(app, job, wallet.as_deref(), &r.error_detail, Some(e));
        }
        if job.stage == Stage::CoreCreate {
            let key = if r.error_detail["code"] == "conflict" {
                "connections:add.core.nameTaken"
            } else {
                "connections:add.core.saveFailed"
            };
            return fail_job(app, job, t(key));
        }
        if job.stage == Stage::Coverage {
            return fail_job(app, job, coverage_error(r));
        }
        // A submit the user closed has no dialog to answer in: it fails with its toast.
        if job.dismissed {
            fail_job(app, job, e.clone());
            return;
        }
        let pending = stm(app).asset_ask_pending.take();
        let code = r.error_detail["code"].as_str().unwrap_or("");
        let stage = job.stage.clone();
        // The preview failed: the exchange's own wording for its errors, the file's message and
        // hint otherwise.
        if stage == Stage::AssetPreview {
            let info = super::exchange::model::ErrorInfo::from_reply(&r.error_detail, Some(e));
            if pending.as_ref().is_some_and(|s| s.is_history()) {
                stm(app).asset_error = Some(info);
                return fail_job(app, job, String::new());
            }
            let text = [info.message, info.hint]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>();
            return fail_job(app, job, text.join(" "));
        }
        // The source changed after the asset question: a new wallet asks again; an existing
        // one (the file's import after its create) says what happened.
        if code == "import_preview_stale" {
            if stage == Stage::ImportFile {
                return fail_job(app, job, t("connections:reimport.choice.staleImport"));
            }
            // The coinos v3 export changed after Check: its plan is void, so the user checks
            // again; resubmitting would send the same refused token.
            if stage == Stage::CoinosCreate {
                app.wallets.add.coinos.plan = None;
                return fail_job(app, job, t("connections:coinos.issue.stale"));
            }
            stm(app).asset_ask = None;
            // Checked again once: a source that keeps changing must not loop.
            if stm(app).asset_notice.take().is_some() {
                return fail_job(app, job, t("connections:reimport.choice.keepsChanging"));
            }
            fail_job(app, job, String::new());
            let s = stm(app);
            s.setup_error = None;
            s.asset_notice = Some(t("connections:reimport.choice.stale"));
            return submit(app);
        }
        // A wallet of another provider's kind: the daemon names it, the copy is ours.
        if code == "wallet_kind_mismatch" {
            return fail_job(app, job, wallet_kind_refusal(&r.error_detail));
        }
        // Rows that look like rows the book has wait for the user's answer.
        if let (Some(refusal), Some((kind, args))) = (
            crate::wallets::reimport::Refusal::of(&r.error_detail),
            job.sent.clone(),
        ) {
            let label = job.label.clone();
            let (stay_open, done) = (job.stay_open, job.done.clone());
            let inputs = current_inputs(app);
            fail_job(app, job, String::new());
            let s = stm(app);
            s.setup_error = None;
            s.refused = Some(Refused {
                stage,
                label,
                kind,
                args,
                refusal,
                inputs,
                stay_open,
                done,
            });
            return;
        }
        if stage == Stage::ExchangeCreate {
            super::exchange::on_create_error(app, &r.error_detail);
            if r.error_detail["details"]["reason"] == "exchange_export_conflict" {
                return fail_job(app, job, t("connections:exchange.error.fullHistory"));
            }
        }
        fail_job(app, job, e.clone());
        return;
    }
    let d = &r.data;
    let stage = job.stage.clone();
    // The operation has committed. A failed follow-up needs a journal
    // retry even when the import dialog has already been dismissed.
    if let Some(journals) = d.get("journals") {
        crate::shell::maint::record_journal_step(app, journals);
    }
    match stage {
        Stage::CoreTest => {
            if !job.dismissed && job.label != st(app).form.label.text.trim() {
                return;
            }
            job.done = Some((
                t("connections:add.added.title"),
                tr("connections:add.core.addedBody", &[("label", &job.label)]),
                ToastTone::Success,
            ));
            let args = core_backend_args_for(&job.form);
            dispatch_job(app, job, Stage::CoreCreate, "ui.backends.create", args);
        }
        Stage::CoreCreate => {
            let picked = crate::core_status::selection(app, &core_backend_args_for(&job.form));
            crate::core_status::connected(app, picked);
            crate::settings::refresh_backends(app);
            finish_job(app, job)
        }
        Stage::Coverage => {
            if d.get("reachable").and_then(Value::as_bool) != Some(true) {
                return fail_job(app, job, coverage_error(r));
            }
            if d["wallet_rpc"]["available"] == false {
                return fail_job(app, job, coverage_error(r));
            }
            if d["tip_ready"] == false {
                return fail_job(app, job, crate::core_status::scan_wait(d));
            }
            if d.get("pruned").and_then(Value::as_bool) == Some(true)
                && txt(&job.form.birthday).is_empty()
            {
                return fail_job(
                    app,
                    job,
                    t("connections:add.core.birthdayRequiredForPruned"),
                );
            }
            after_coverage(app, job);
        }
        Stage::DetectScripts => match wallet_material::script_types_from_detection_payload(Some(d))
        {
            Ok(types) => create_descriptor(app, job, Some(types)),
            Err(reason) => {
                let reason = reason.unwrap_or_else(|| {
                    t("connections:add.descriptor.autoDetectUnavailableReasonUnknown")
                });
                fail_job(
                    app,
                    job,
                    tr(
                        "connections:add.descriptor.autoDetectUnavailable",
                        &[("reason", &reason)],
                    ),
                );
            }
        },
        Stage::Create => {
            // File creation starts with a label. Bind subsequent scope edits and replays to the returned ID.
            if let (Some(replay), Some(id)) = (job.replay.as_mut(), d["wallet"]["id"].as_str()) {
                replay.wallet = id.to_owned();
            }
            let wasabi = wasabi_import(
                meta(job.source_id).source_format,
                &job.form,
                &json!(job.label),
            );
            if let Some(args) = wasabi {
                dispatch_job(
                    app,
                    job,
                    Stage::WasabiImport,
                    "ui.wallets.import_file",
                    args,
                );
            } else if let Some(args) = job.import_after.take() {
                if job.dismissed {
                    // Closed before its import: skipped like the sync it stands in for.
                    job.syncs.push_back(SyncTarget::Label(job.label.clone()));
                    next_sync_job(app, job);
                } else {
                    dispatch_job(app, job, Stage::ImportFile, "ui.wallets.import_file", args);
                }
            } else {
                next_sync_job(app, job);
            }
        }
        Stage::WasabiImport | Stage::ImportFile => {
            // A Binance export that only adds to the book's entries and found none.
            let adds = d["source"] == "file:binance_supplemental_csv" && d["scope"] == "book";
            if adds && d["matched"] == 0 {
                return fail_job(app, job, t("connections:add.enrichment.nothingToAdd"));
            }
            if !job.dismissed {
                set_last_import(app, &mut job, d.clone());
            }
            app.wallets.imports_done += 1;
            let m = meta(job.source_id);
            if adds || m.kind() == SetupKind::FileEnrichment {
                let book = adds || is_exchange_evidence(m.source_format);
                let scope = if book {
                    t("connections:add.enrichment.bookScope")
                } else {
                    job.form.target_wallet.clone()
                };
                let n = |k: &str| {
                    crate::format::count(d.get(k).and_then(Value::as_u64).unwrap_or(0) as usize)
                };
                let body = tr(
                    "connections:add.enrichment.finishedBody",
                    &[
                        ("scope", &scope),
                        ("updated", &n("updated")),
                        ("skipped", &n("skipped")),
                    ],
                );
                job.done = Some((
                    t("connections:add.enrichment.finishedTitle"),
                    body,
                    ToastTone::Success,
                ));
            } else if job.dismissed && !super::bisq::held_lines(d).is_empty() {
                job.done = Some((
                    t("connections:add.dismissed.bisqHeldTitle"),
                    tr(
                        "connections:add.dismissed.bisqHeldBody",
                        &[("label", &job.label)],
                    ),
                    ToastTone::Warning,
                ));
            }
            if let Some(args) = wasabi_keys(&job) {
                let stage = Stage::WasabiKeys { imported: true };
                return dispatch_job(app, job, stage, WASABI_KEYS, args);
            }
            finish_job(app, job);
        }
        // Answered above.
        Stage::WasabiKeys { .. } => finish_job(app, job),
        Stage::ImportSamourai => {
            let children: Vec<String> = d
                .get("children")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|c| c.get("label").and_then(Value::as_str).map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            let sync = job.form.sync_after;
            let value = crate::format::count(children.len());
            let body = if sync {
                tr(
                    "connections:add.samourai.importedBodyScanning",
                    &[("label", &job.label), ("value", &value)],
                )
            } else {
                tr(
                    "connections:add.samourai.importedBody",
                    &[("label", &job.label), ("value", &value)],
                )
            };
            if sync {
                job.syncs
                    .extend(children.into_iter().map(SyncTarget::Label));
            }
            job.done = Some((
                t("connections:add.samourai.importedTitle"),
                body,
                ToastTone::Success,
            ));
            if !job.dismissed {
                for e in stm(app).form.samourai.iter_mut() {
                    *e = rune::TextEdit::new("");
                }
            }
            next_sync_job(app, job);
        }
        Stage::PriorReport => {
            let label = d
                .pointer("/document/label")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| job.label.clone());
            job.done = Some((
                t("connections:add.priorReport.archivedTitle"),
                tr(
                    "connections:add.priorReport.archivedBody",
                    &[("label", &label)],
                ),
                ToastTone::Success,
            ));
            finish_job(app, job);
        }
        Stage::BullCreate => {
            let existing = job.form.bull_mode == "existing_wallets";
            let labels: Vec<String> = if existing {
                let mut v: Vec<String> = Vec::new();
                for (_, w) in bull_routes_for(app, &job.form) {
                    if !v.contains(&w) {
                        v.push(w);
                    }
                }
                v
            } else {
                d.get("wallets")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|w| {
                                w.get("label").and_then(Value::as_str).map(str::to_owned)
                            })
                            .collect()
                    })
                    .filter(|v: &Vec<String>| !v.is_empty())
                    .unwrap_or_else(|| {
                        d.pointer("/wallet/label")
                            .and_then(Value::as_str)
                            .map(|l| vec![l.to_owned()])
                            .unwrap_or_default()
                    })
            };
            let sync = job.form.sync_after;
            let n = labels.len();
            let title = if existing {
                t("connections:add.bullWallet.mappingSavedTitle")
            } else if n > 1 {
                t("connections:add.added.titlePlural")
            } else {
                t("connections:add.added.title")
            };
            let key = match (existing, sync) {
                (true, true) => "connections:add.bullWallet.mappedBodyRefreshed",
                (true, false) => "connections:add.bullWallet.mappedBody",
                (false, true) => "connections:add.bullWallet.sourcesBodyImported",
                (false, false) => "connections:add.bullWallet.sourcesBody",
            };
            if sync {
                job.syncs.extend(labels.into_iter().map(SyncTarget::Label));
            }
            job.done = Some((title, tc(key, n, &[]), ToastTone::Success));
            next_sync_job(app, job);
        }
        Stage::CoinosCreate => {
            let (refresh, title, body, tone) = super::coinos::created(d, job.form.sync_after);
            let failure = d.get("sync_error").filter(|e| e.is_object());
            if failure.is_some() {
                // Skipping or failing a subsequent file/Savings scan replaces the final toast.
                app.shell.note(&title, Some(body.clone()), tone, app.clock);
            }
            if failure.is_some() || d["sync"].is_object() {
                let wallet = super::coinos::account(d).and_then(|w| w["id"].as_str());
                let error = failure.map(|e| super::exchange::model::ErrorInfo::from_reply(e, None));
                super::exchange::card_result(app, wallet, error);
            }
            job.syncs.extend(refresh);
            job.done = Some((title, body, tone));
            next_sync_job(app, job);
        }
        Stage::BtcpayCreate => {
            let created = super::btcpay::created(app, d);
            if job.form.sync_after {
                job.syncs
                    .extend(created.sync.into_iter().map(SyncTarget::Label));
            }
            job.done = Some((created.title, created.body, created.tone));
            next_sync_job(app, job);
        }
        Stage::ExchangeCreate => {
            if !job.dismissed {
                super::exchange::clear_attach(app);
            }
            let wallet = d.get("wallet").cloned().unwrap_or(Value::Null);
            let label = wallet
                .get("label")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| job.label.clone());
            let provider =
                super::exchange::provider_name(meta(job.source_id).exchange.unwrap_or(""));
            // A create after the asset question synced the previewed history itself.
            if let Some(sync) = d.get("sync").filter(|s| s.is_object()) {
                super::exchange::card_result(app, wallet["id"].as_str(), None);
                let body = crate::wallets::reimport::toast_body(&label, sync);
                job.done = Some((
                    tr(
                        "connections:exchange.added.title",
                        &[("provider", provider)],
                    ),
                    body,
                    ToastTone::Success,
                ));
                return finish_job(app, job);
            }
            if let Some(e) = d.get("sync_error").filter(|e| e.is_object()) {
                job.label = label;
                return first_sync_interrupted(app, job, wallet["id"].as_str(), e, None);
            }
            if job.form.sync_after && wallet.is_object() {
                job.label = label;
                if job.dismissed {
                    job.done = Some((
                        t("connections:add.dismissed.savedScanSkippedTitle"),
                        tr(
                            "connections:add.dismissed.savedScanSkippedBody",
                            &[("label", &job.label)],
                        ),
                        ToastTone::Info,
                    ));
                    finish_job(app, job);
                } else {
                    let id = wallet.get("id").cloned().unwrap_or(Value::Null);
                    dispatch_job(
                        app,
                        job,
                        Stage::ExchangeSync,
                        "ui.connections.exchange.sync",
                        json!({"wallet": id}),
                    );
                }
            } else {
                job.done = Some((
                    tr(
                        "connections:exchange.added.title",
                        &[("provider", provider)],
                    ),
                    tr("connections:exchange.added.body", &[("label", &label)]),
                    ToastTone::Success,
                ));
                finish_job(app, job);
            }
        }
        Stage::ExchangeSync => {
            super::exchange::card_result(app, job.exchange_wallet(), None);
            let provider =
                super::exchange::provider_name(meta(job.source_id).exchange.unwrap_or(""));
            // New rows, rows already in the book, updated rows, and the values it kept.
            let body = crate::wallets::reimport::toast_body(&job.label, d);
            job.done = Some((
                tr(
                    "connections:exchange.added.title",
                    &[("provider", provider)],
                ),
                body,
                ToastTone::Success,
            ));
            finish_job(app, job);
        }
        Stage::Bip329Preview => {
            if !job.dismissed {
                stm(app).bip329_preview = Some(d.clone());
            }
        }
        Stage::AssetPreview => {
            let s = stm(app);
            s.progress = None;
            if let Some(source) = s.asset_ask_pending.take() {
                if let Some(args) = adds_to_book(&source, d) {
                    start(app, &job.label);
                    return send_job(app, Stage::ImportFile, "ui.wallets.import_file", args);
                }
                let ask = crate::wallets::asset_choice::Ask::of(source, d);
                let explains = ask.cannot_keep.is_some();
                s.asset_ask = Some(ask);
                if !explains {
                    submit(app);
                }
            }
        }
        Stage::Bip329Import => {
            let n = |p: &str| {
                d.pointer(p)
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                    .to_string()
            };
            let body = tr(
                "connections:add.bip329.labelsImportedBody",
                &[
                    ("count", &n("/records")),
                    ("added", &n("/transaction_tags_added")),
                    ("skipped", &n("/preview/counts/tag_skipped_ambiguous")),
                ],
            );
            job.done = Some((
                t("connections:add.bip329.labelsImportedTitle"),
                body,
                ToastTone::Success,
            ));
            finish_job(app, job);
        }
        Stage::Sync => {
            // `recordConnectionSetupMutation`: a sync that is not fully "synced" leaves the
            // connection saved but partial. Match against the submitted wallet identity rather
            // than the live progress slot (whose label can change during journal follow-up).
            let results = d
                .get("results")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let result = match &job.sync_wallet {
                // Checked sync selects exactly one saved ID. Its label may have changed.
                Some(SyncTarget::Saved { .. }) => match results.as_slice() {
                    [only] => Some(only),
                    _ => None,
                },
                target => {
                    let label = target
                        .as_ref()
                        .map_or(job.label.as_str(), SyncTarget::label);
                    results.iter().find(|x| x["wallet"].as_str() == Some(label))
                }
            };
            if !job.dismissed
                && let Some(res) = result
                && let Some(summary) = import_result_from_sync(res)
            {
                set_last_import(app, &mut job, summary);
            }
            if results.is_empty()
                || results
                    .iter()
                    .any(|x| x.get("status").and_then(Value::as_str) != Some("synced"))
            {
                let msg = match sync_failure_detail(&results) {
                    Some(detail) => tr(
                        "connections:add.setupFailed.notFullySyncedDetail",
                        &[("detail", &detail)],
                    ),
                    None => t("connections:add.setupFailed.notFullySynced"),
                };
                return fail_job(app, job, msg);
            }
            next_sync_job(app, job);
        }
    }
}

// ---- Setup actions ---------------------------------------------------------------------------

pub(super) fn req_matches(
    slot: &Option<(u64, Option<Sent>)>,
    expected_gen: u64,
    app: &App,
) -> bool {
    let Some((g, sent)) = slot else {
        return false;
    };
    if *g != expected_gen {
        return false;
    }
    match sent {
        Some((_, ticket)) if app.delivering_ticketed() => ticket.answers(app),
        _ => true,
    }
}

/// A setup check's request id and the claim on its answer.
pub type Sent = (String, crate::app::Ticket);

/// "Preview addresses": detect script types first for a bare xpub on auto, then derive five.
/// Script-type detection asks the backend (egress), as the web's does.
pub fn preview_addresses(app: &mut App) {
    if selected(app).id == "descriptor" {
        return super::public::preview(app);
    }
    let m = meta(selected(app).id);
    let f = &st(app).form;
    if txt(&f.wallet_material).is_empty() || st(app).preview_pending {
        return;
    }
    let epoch = {
        let s = stm(app);
        s.preview_gen += 1;
        s.preview_error = None;
        s.preview_pending = true;
        s.preview_gen
    };
    let f = &st(app).form;
    let bare =
        wallet_material::detect(&f.wallet_material.text).kind == wallet_material::Kind::BareXpub;
    if bare && f.script_type.is_empty() {
        let args = json!({"wallet_material": txt(&f.wallet_material), "backend": opt(&f.backend), "chain": m.chain, "network": m.network});
        let req_id = app.send_ticket_id(
            "ui.wallets.detect_script_types",
            strip_nulls(args),
            "wallets.add.preview_detect",
        );
        stm(app).preview_req = Some((epoch, Some(req_id)));
    } else {
        let types = if bare {
            Some(vec![f.script_type.clone()])
        } else {
            None
        };
        derive(app, types, epoch);
    }
}

fn derive(app: &mut App, script_types: Option<Vec<String>>, epoch: u64) {
    let m = meta(selected(app).id);
    let args = json!({"wallet_material": txt(&st(app).form.wallet_material), "script_types": script_types, "chain": m.chain, "network": m.network, "count": 5});
    let req_id = app.send_ticket_id(
        "ui.wallets.preview_descriptor",
        strip_nulls(args),
        "wallets.add.preview",
    );
    stm(app).preview_req = Some((epoch, Some(req_id)));
}

fn core_matches(result: &Value, f: &super::Form) -> bool {
    result["chain"]
        .as_str()
        .or_else(|| result["network"].as_str())
        .is_some_and(|network| crate::core_rpc::matches_network(network, &f.core_network))
}

fn core_errors(f: &super::Form) -> Vec<(&'static str, String)> {
    let mut errors = Vec::new();
    let url = f.core_url.text.trim();
    if url.is_empty() {
        errors.push(("coreRpcUrl", t("connections:add.core.errorUrl")));
    } else if (f.core_auth == "cookiefile" || !f.core_credential_ref.is_empty())
        && !crate::core_rpc::direct(url, false)
    {
        errors.push(("coreRpcUrl", t("connections:add.core.cookieLocal")));
    }
    if !f.core_credential_ref.is_empty() {
        return errors;
    }
    if f.core_auth == "cookiefile" {
        if !crate::core_rpc::valid_cookie_path(&crate::core_rpc::cookie_path(
            &f.core_cookiefile.text,
            &f.core_network,
        )) {
            errors.push((
                "coreRpcCookiefile",
                t("connections:add.core.errorCookiefile"),
            ));
        }
    } else {
        if txt(&f.core_user).is_empty() {
            errors.push(("coreRpcUsername", t("connections:add.core.errorUsername")));
        }
        if txt(&f.core_pass).is_empty() {
            errors.push(("coreRpcPassword", t("connections:add.core.errorPassword")));
        }
    }
    errors
}

pub(super) fn core_waiting(app: &App) -> bool {
    let s = st(app);
    s.core_test_pending || s.core_detection.as_ref().is_some_and(|c| !c.is_empty())
}

pub(super) fn can_test_core(app: &App) -> bool {
    !crate::shell::offline(app)
        && !super::submitting(app)
        && !core_waiting(app)
        && core_errors(&st(app).form).is_empty()
}

/// A changed endpoint or login invalidates every pending answer about the old inputs,
/// including a pre-save test. A create already sent still owns its completion.
pub(super) fn core_changed(app: &mut App) {
    let s = stm(app);
    if s.job.as_ref().is_some_and(|j| j.stage == Stage::CoreTest) {
        s.job = None;
    }
    s.form_gen += 1;
    s.core_binding = None;
    s.form.core_credential_ref.clear();
    s.form.core_suggested = false;
    s.core_detection = None;
    s.core_detect_req = None;
    s.core_test = None;
    s.core_test_pending = false;
    s.core_test_req = None;
    s.setup_error = None;
    s.errors.retain(|key, _| !key.starts_with("coreRpc"));
}

/// Look only at local files. A late reply cannot replace edits or a running test.
pub(super) fn detect_core(app: &mut App) {
    let f = form(app);
    if super::submitting(app)
        || f.core_auth != "cookiefile"
        || !f.core_credential_ref.is_empty()
        || f.core_url.text != crate::core_rpc::default_url(&f.core_network)
        || f.core_cookiefile.text != f.core_cookie_default(&f.core_network)
    {
        return;
    }
    let epoch = st(app).form_gen;
    let args = with_core_folder(f, json!({}));
    let req_id = app.send_ticket_id(crate::core_rpc::FILES, args, "wallets.add.core_detect");
    stm(app).core_detect_req = Some((epoch, Some(req_id)));
}

/// "Test connection" (`ui.backends.bitcoinrpc.test`) — only on its press.
pub fn test_core(app: &mut App) {
    if !can_test_core(app) {
        return;
    }
    let epoch = {
        let s = stm(app);
        s.core_test = None;
        s.core_test_pending = true;
        s.core_detect_req = None;
        s.core_binding = None;
        s.form_gen += 1;
        s.form_gen
    };
    let args = core_probe_args(app);
    let req_id = app.send_ticket_id("ui.backends.bitcoinrpc.test", args, "wallets.add.core_test");
    stm(app).core_test_req = Some((epoch, Some(req_id)));
}

/// "Check coverage" (`checkWalletCoreCoverage`) — only on its press.
pub fn check_coverage(app: &mut App) {
    let Some(b) = selected_backend(app) else {
        return;
    };
    let mut args = json!({"backend": name_of(&b)});
    if !txt(&form(app).birthday).is_empty() {
        args["birthday"] = json!(iso_date(&form(app).birthday.text));
    }
    let epoch = {
        let s = stm(app);
        s.coverage_gen += 1;
        s.coverage = Coverage::Checking;
        s.coverage_gen
    };
    let req_id = app.send_ticket_id("ui.backends.bitcoinrpc.test", args, "wallets.add.coverage");
    stm(app).coverage_req = Some((epoch, Some(req_id)));
}

/// The coverage inputs changed: drop a verdict about the old ones.
pub fn coverage_inputs_changed(app: &mut App) {
    let s = stm(app);
    s.coverage_gen += 1;
    s.coverage_req = None;
    s.coverage = Coverage::Idle;
}

/// `applyCoreCandidateToForm`.
pub fn apply_core_candidate(app: &mut App, c: &Value) {
    if !core_matches(c, &st(app).form) {
        stm(app).core_test = Some(CoreTest::Failed {
            message: t("connections:add.core.wrongNetwork"),
            hint: None,
        });
        return;
    }
    let url = c["url"].as_str().unwrap_or_default();
    let reference = c["credential_ref"].as_str().unwrap_or_default().trim();
    let path = c["cookiefile"]
        .as_str()
        .filter(|p| crate::core_rpc::valid_cookie_path(p));
    if !crate::core_rpc::direct(url, false) || (reference.is_empty() && path.is_none()) {
        stm(app).core_test = Some(CoreTest::Failed {
            message: t("connections:add.core.detectFailed"),
            hint: None,
        });
        return;
    }
    core_changed(app);
    let f = &mut stm(app).form;
    f.core_url = rune::TextEdit::new(url);
    f.core_suggested = true;
    f.core_auth = if c["auth_source"] == "basic" {
        "basic"
    } else {
        "cookiefile"
    };
    f.core_user = rune::TextEdit::new("");
    f.core_pass = rune::TextEdit::new("");
    if let Some(path) = path {
        f.core_cookiefile = rune::TextEdit::new(path);
    } else {
        f.core_credential_ref = reference.to_owned();
    }
}

/// "Download XLSX/CSV template" (`ui.transactions.ledger_template`, local), then a Save dialog.
pub fn download_template(app: &mut App, format: &'static str) {
    stm(app).template_pending = true;
    let tag = if format == "csv" {
        "wallets.add.template_csv"
    } else {
        "wallets.add.template_xlsx"
    };
    app.send(
        "ui.transactions.ledger_template",
        json!({"format": format}),
        tag,
    );
}

/// "Export labels" (`ui.metadata.bip329.export`, local), then a Save dialog.
pub fn export_bip329(app: &mut App) {
    let f = &st(app).form;
    let args = strip_nulls(json!({"mode": f.bip329_export_mode, "wallet": opt(&f.bip329_wallet)}));
    stm(app).bip329_export_pending = true;
    app.send(
        "ui.metadata.bip329.export",
        args,
        "wallets.add.bip329_export",
    );
}

fn coverage_error(r: &Reply) -> String {
    let code = if r.error.is_some() {
        &r.error_detail["code"]
    } else {
        &r.data["error"]["code"]
    };
    t(match code.as_str() {
        Some("bitcoinrpc_syncing") => "connections:add.core.waitForCore",
        Some("bitcoinrpc_pruned_below_birthday") => "connections:add.core.historyMissing",
        Some("bitcoinrpc_birthday_required") => "connections:add.core.birthdayRequiredForPruned",
        _ => {
            crate::core_rpc::test_error(r, "").unwrap_or("connections:add.core.coverageProbeFailed")
        }
    })
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    match tag {
        "wallets.add.job" => on_job(app, r),
        "wallets.add.public" => super::public::answer(app, r),
        super::usb::TAG => super::usb::answer(app, r),
        "wallets.add.backends" | "wallets.add.settings" | "wallets.add.wallets" => {
            if tag == "wallets.add.wallets" && r.error.is_none() {
                super::seed_history_source(app);
            }
            if tag != "wallets.add.settings" {
                apply_default_backend(app);
            }
        }
        "wallets.add.preview_detect" => {
            if !req_matches(&st(app).preview_req, st(app).preview_gen, app) {
                return;
            }
            let epoch = st(app).preview_gen;
            match (
                &r.error,
                wallet_material::script_types_from_detection_payload(Some(&r.data)),
            ) {
                (Some(e), _) => {
                    let s = stm(app);
                    s.preview_pending = false;
                    s.preview_req = None;
                    s.preview_addresses = None;
                    s.preview_error = Some(e.clone());
                }
                (None, Ok(types)) => derive(app, Some(types), epoch),
                (None, Err(reason)) => {
                    let reason = reason.unwrap_or_else(|| {
                        t("connections:add.descriptor.autoDetectUnavailableReasonUnknown")
                    });
                    let s = stm(app);
                    s.preview_pending = false;
                    s.preview_req = None;
                    s.preview_addresses = None;
                    s.preview_error = Some(tr(
                        "connections:add.descriptor.autoDetectUnavailable",
                        &[("reason", &reason)],
                    ));
                }
            }
        }
        "wallets.add.preview" => {
            if !req_matches(&st(app).preview_req, st(app).preview_gen, app) {
                return;
            }
            let s = stm(app);
            s.preview_pending = false;
            s.preview_req = None;
            match &r.error {
                Some(e) => {
                    s.preview_addresses = None;
                    s.preview_error = Some(e.clone());
                }
                None => {
                    s.preview_addresses = Some(
                        r.data
                            .get("addresses")
                            .and_then(Value::as_array)
                            .map(|a| {
                                a.iter()
                                    .map(|x| {
                                        (
                                            x["branch"].as_str().unwrap_or("").to_owned(),
                                            x["index"].as_u64().unwrap_or(0),
                                            x["address"].as_str().unwrap_or("").to_owned(),
                                        )
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                    );
                }
            }
        }
        super::wasabi_connect::FIND | super::wasabi_connect::READ => {
            super::wasabi_connect::on_reply(app, tag, r)
        }
        "wallets.add.core_binding" => {
            if st(app)
                .core_binding
                .as_ref()
                .is_some_and(|ticket| ticket.answers(app))
            {
                let s = stm(app);
                s.core_binding = None;
                if r.error.is_none() {
                    s.form.apply_core_binding(&r.data);
                }
                detect_core(app);
            }
        }
        "wallets.add.core_detect" => {
            if !req_matches(&st(app).core_detect_req, st(app).form_gen, app) {
                return;
            }
            stm(app).core_detect_req = None;
            let candidates = crate::core_rpc::file_candidates(r, &form(app).core_network);
            if let [only] = candidates.as_slice() {
                apply_core_candidate(app, only);
            } else if !candidates.is_empty() {
                stm(app).core_detection = Some(candidates);
            }
        }
        "wallets.add.core_test" => {
            if !req_matches(&st(app).core_test_req, st(app).form_gen, app) {
                return;
            }
            if let Some(network) = node_network(r, form(app)) {
                stm(app).form.core_network = network.into();
            }
            let s = stm(app);
            s.core_test_pending = false;
            s.core_test_req = None;
            s.core_test = Some(match crate::core_rpc::test_error(r, &s.form.core_network) {
                Some(key) => CoreTest::Failed {
                    message: t(key),
                    hint: None,
                },
                None => CoreTest::Ok(r.data.clone()),
            });
        }
        "wallets.add.coverage" => {
            if !matches!(st(app).coverage, Coverage::Checking)
                || !req_matches(&st(app).coverage_req, st(app).coverage_gen, app)
            {
                return; // inputs changed or a newer check replaced this one
            }
            stm(app).coverage_req = None;
            let birthday = !txt(&form(app).birthday).is_empty();
            stm(app).coverage = match &r.error {
                Some(_) => {
                    let code = r
                        .error_detail
                        .get("code")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let details = r
                        .error_detail
                        .get("details")
                        .cloned()
                        .unwrap_or(Value::Null);
                    if code == "bitcoinrpc_pruned_below_birthday"
                        || code == "bitcoinrpc_birthday_required"
                    {
                        Coverage::Blocked {
                            message: coverage_error(r),
                            details,
                        }
                    } else {
                        Coverage::Error {
                            message: coverage_error(r),
                            details,
                        }
                    }
                }
                None => {
                    let d = r.data.clone();
                    let pruned = d.get("pruned").and_then(Value::as_bool) == Some(true);
                    if d.get("reachable").and_then(Value::as_bool) != Some(true)
                        || d["wallet_rpc"]["available"] == false
                    {
                        Coverage::Error {
                            message: coverage_error(r),
                            details: Value::Null,
                        }
                    } else if pruned && !birthday {
                        Coverage::BirthdayRequired(d)
                    } else if pruned
                        && d.get("rescan_possible").and_then(Value::as_bool) != Some(true)
                    {
                        Coverage::VerificationRequired(d)
                    } else {
                        Coverage::Available(d)
                    }
                }
            };
        }
        "wallets.add.template_csv" | "wallets.add.template_xlsx" => {
            stm(app).template_pending = false;
            match &r.error {
                Some(e) => {
                    stm(app).setup_error = Some(tr(
                        "connections:add.genericLedger.templateFailedBody",
                        &[("message", e)],
                    ))
                }
                None => {
                    let Some(file) = r
                        .data
                        .get("file")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                    else {
                        return;
                    };
                    let ext: &'static str = if tag.ends_with("csv") { "csv" } else { "xlsx" };
                    let daemon_path = file.clone();
                    stm(app).pending_save = Some(PendingSave {
                        file,
                        title: t("connections:add.genericLedger.saveTemplateTitle"),
                        default_name: format!("kassiber-ledger-template.{ext}"),
                        filter: (t("connections:add.fileFilter.genericLedger"), vec![ext]),
                        done: Box::new(move |a: &mut App, saved: Option<String>| {
                            // `toastopen`: Open / Show in Finder for the template just written.
                            let path = saved.unwrap_or_else(|| daemon_path.clone());
                            crate::toastopen::saved_toast(
                                a,
                                ToastTone::Success,
                                &t("connections:add.genericLedger.templateReadyTitle"),
                                Some(t("connections:add.genericLedger.templateReadyBody")),
                                Some("ledger-template"),
                                &path,
                                false,
                            );
                        }),
                    });
                }
            }
        }
        "wallets.add.bip329_export" => {
            stm(app).bip329_export_pending = false;
            match &r.error {
                Some(e) => stm(app).setup_error = Some(e.clone()),
                None => {
                    let Some(file) = r
                        .data
                        .get("file")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                    else {
                        return;
                    };
                    let name = r
                        .data
                        .get("filename")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("kassiber-bip329-labels.jsonl")
                        .to_owned();
                    let count =
                        r.data.get("exported").and_then(Value::as_u64).unwrap_or(0) as usize;
                    let daemon_path = file.clone();
                    stm(app).pending_save = Some(PendingSave {
                        file,
                        title: t("connections:add.bip329.exportSaveTitle"),
                        default_name: name,
                        filter: (
                            t("connections:add.bip329.labelFileFilter"),
                            vec!["jsonl", "json"],
                        ),
                        done: Box::new(move |a: &mut App, saved: Option<String>| {
                            let path = saved.unwrap_or_else(|| daemon_path.clone());
                            let body = tc(
                                "connections:add.bip329.exportReadyBody",
                                count,
                                &[("path", &path)],
                            );
                            crate::toastopen::saved_toast(
                                a,
                                ToastTone::Success,
                                &t("connections:add.bip329.exportReadyTitle"),
                                Some(body),
                                Some("bip329-export"),
                                &path,
                                false,
                            );
                        }),
                    });
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Editing the form while a multi-step submit runs (script detection, coverage) does not
    /// change what the later steps create: they read the form as submitted.
    #[test]
    fn later_steps_read_the_form_as_submitted() {
        let mut app = crate::app::tests::quiet_app();
        stm(&mut app).form.wallet_material = rune::TextEdit::new("xpubA");
        start(&mut app, "Cold");
        stm(&mut app).form.wallet_material = rune::TextEdit::new("xpubB");
        assert_eq!(form(&app).wallet_material.text, "xpubA");
        stm(&mut app).job = None;
        assert_eq!(form(&app).wallet_material.text, "xpubB");
    }

    /// An import that held Bisq trades leaves the dialog open on its summary; one that held
    /// none closes it as before.
    #[test]
    fn a_bisq_import_with_held_trades_keeps_its_summary_open() {
        for (held, open) in [
            (
                json!([{"trade_id": "AbC12", "status": "Mediated", "reason": "not_completed"}]),
                true,
            ),
            (json!([]), false),
        ] {
            let mut app = crate::app::tests::quiet_app();
            app.ov.add_open = true;
            stm(&mut app).job = Some(Job {
                stage: Stage::ImportFile,
                source_id: "bisq",
                label: "Bisq".into(),
                request_id: None,
                ticket: None,
                sync_wallet: None,
                syncs: VecDeque::new(),
                done: None,
                stay_open: false,
                dismissed: false,
                cancelling: false,
                form: super::super::Form::defaults(&crate::overview::catalog::SOURCES[0]),
                replay: None,
                sent: None,
                import_after: None,
            });
            let reply = Reply {
                kind: "ui.wallets.import_file".into(),
                data: json!({"imported": 0, "bisq_review_required": held}),
                error: None,
                error_detail: Value::Null,
                elapsed: std::time::Duration::ZERO,
            };
            on_job(&mut app, &reply);
            assert!(st(&app).job.is_none());
            assert_eq!(app.ov.add_open, open);
            assert!(st(&app).last_import.is_some());
        }
    }

    /// A provider-file import whose bitcoin scope skipped crypto rows keeps its summary open, so
    /// "Also track these assets" can be chosen; a plain one closes.
    #[test]
    fn an_import_with_skipped_crypto_rows_keeps_its_summary_open() {
        for (assets, open) in [
            (
                json!({"scope": "bitcoin", "skipped": {"ETH": 2}, "excluded": {}}),
                true,
            ),
            (
                json!({"scope": "bitcoin", "skipped": {}, "excluded": {}}),
                false,
            ),
        ] {
            let mut app = crate::app::tests::quiet_app();
            app.ov.add_open = true;
            stm(&mut app).job = Some(Job {
                stage: Stage::ImportFile,
                source_id: "descriptor",
                label: "CoinTracking".into(),
                request_id: None,
                ticket: None,
                sync_wallet: None,
                syncs: VecDeque::new(),
                done: None,
                stay_open: false,
                dismissed: false,
                cancelling: false,
                form: super::super::Form::defaults(&crate::overview::catalog::SOURCES[0]),
                replay: None,
                sent: None,
                import_after: None,
            });
            let reply = Reply {
                kind: "ui.wallets.import_file".into(),
                data: json!({"imported": 3, "assets": assets}),
                error: None,
                error_detail: Value::Null,
                elapsed: std::time::Duration::ZERO,
            };
            on_job(&mut app, &reply);
            assert_eq!(app.ov.add_open, open);
        }
    }

    #[test]
    fn bisq_sends_its_transactions_export_and_time_zone() {
        let src = crate::overview::catalog::SOURCES
            .iter()
            .find(|s| s.id == "bisq")
            .expect("bisq in the catalog");
        assert_eq!(meta(src.id).kind(), SetupKind::FileWallet);
        assert_eq!(meta(src.id).wallet_kind, Some("bisq"));
        let mut f = super::super::Form::defaults(src);
        f.companion_file = rune::TextEdit::new(" /exports/transactions.csv ");
        let mut args = json!({"source_file": "/exports/history.csv"});
        bisq_args(&f, "bisq_csv", &mut args);
        assert!(args.get("timezone").is_none());
        f.source_timezone = rune::TextEdit::new("Europe/Vienna");
        bisq_args(&f, "bisq_csv", &mut args);
        assert_eq!(args["companion_file"], "/exports/transactions.csv");
        assert_eq!(args["timezone"], "Europe/Vienna");
        // Every other format sends neither.
        let mut other = json!({"source_file": "/exports/strike.csv"});
        bisq_args(&f, "strike_csv", &mut other);
        assert_eq!(other, json!({"source_file": "/exports/strike.csv"}));
    }

    #[test]
    fn dates_normalise_to_iso() {
        assert_eq!(iso_date("2024-03-05"), "2024-03-05");
        assert_eq!(iso_date("03/05/2024"), "2024-03-05");
        assert_eq!(iso_date("05.03.2024"), "2024-03-05");
        assert!(parse_date("2024-03-05"));
        assert!(parse_date("03/05/2024"));
        assert!(parse_date("05.03.2024"));
        assert!(!parse_date("2024-02-30"));
        assert!(!parse_date("not-a-date"));
    }

    #[test]
    fn descriptor_and_silent_payment_validate_birthdays_strictly() {
        let mut app = crate::app::tests::quiet_app();
        super::super::open(&mut app, Some("descriptor"));
        stm(&mut app).form.label = rune::TextEdit::new("Cold");
        stm(&mut app).form.wallet_material = rune::TextEdit::new(
            "wpkh([d34db33f/84h/0h/0h]xpub6CUGRUonZSQ4TWtTMmzXdrXDtypWKiKrhko4egpiMZbpiaQL2jkwSB1icqYh2cfDfVxdx4df189oLKnC5fSwqPfgyP3hooxujYzAu3fDVmz/0/*)",
        );
        for ok in ["2024-03-05", "03/05/2024", "05.03.2024"] {
            stm(&mut app).form.birthday = rune::TextEdit::new(ok);
            let errs = validate(&mut app);
            assert!(
                !errs.iter().any(|(k, _)| *k == "birthday"),
                "{ok} should validate: {errs:?}"
            );
        }
        for bad in ["2024-02-30", "2023-02-29", "invalid"] {
            stm(&mut app).form.birthday = rune::TextEdit::new(bad);
            let errs = validate(&mut app);
            assert!(
                errs.iter().any(|(k, _)| *k == "birthday"),
                "{bad} should be rejected: {errs:?}"
            );
        }

        // Silent payment start date validation.
        super::super::open(&mut app, Some("silent-payment"));
        stm(&mut app).form.label = rune::TextEdit::new("SP");
        stm(&mut app).form.backend = "sp-local".into();
        stm(&mut app).form.sp_descriptor = rune::TextEdit::new("sp(spscan1qexample)");
        stm(&mut app).form.sp_start_date = rune::TextEdit::new("2024-02-30");
        let errs = validate(&mut app);
        assert!(
            errs.iter().any(|(k, _)| *k == "spScanStartDate"),
            "invalid SP start date must fail validation: {errs:?}"
        );
        stm(&mut app).form.sp_start_date = rune::TextEdit::new("2024-03-05");
        let errs = validate(&mut app);
        assert!(
            !errs.iter().any(|(k, _)| *k == "spScanStartDate"),
            "valid SP start date must pass: {errs:?}"
        );
    }

    #[test]
    fn stop_scan_without_job_id_cancels_by_target_request_id_and_waits_for_worker_exit() {
        let mut app = crate::app::tests::quiet_app();
        app.ov.add_open = true;
        stm(&mut app).job = Some(Job {
            stage: Stage::Sync,
            source_id: "descriptor",
            label: "Cold".into(),
            request_id: Some("req-sync-prefetch".into()),
            ticket: None,
            sync_wallet: Some(SyncTarget::Label("Cold".into())),
            syncs: VecDeque::from([SyncTarget::Label("NextWallet".to_owned())]),
            done: None,
            stay_open: false,
            dismissed: false,
            cancelling: false,
            form: super::super::Form::defaults(&crate::overview::catalog::SOURCES[0]),
            replay: None,
            sent: None,
            import_after: None,
        });
        stm(&mut app).progress = Some(SyncProgress {
            wallet: "Cold".into(),
            job_id: None,
            phase: Some("backend_fetch".into()),
            percent: 15.0,
            ..SyncProgress::default()
        });

        // Clicking Stop scan during prefetch (before any queue job_id exists) MUST still send
        // ui.freshness.cancel with target_request_id, keep tracking until worker exit, and NOT
        // trigger premature reads while the daemon slot is occupied.
        stop_scan(&mut app);
        let cancel_ids: Vec<String> = app
            .pending
            .iter()
            .filter(|(_, (tag, kind, _))| {
                *tag == "wallets.add.cancel" && kind == "ui.freshness.cancel"
            })
            .map(|(id, _)| id.clone())
            .collect();
        assert_eq!(cancel_ids.len(), 1, "must dispatch ui.freshness.cancel");
        let sent = app.sent_args.get(&cancel_ids[0]).expect("cancel args");
        assert_eq!(sent["target_request_id"], "req-sync-prefetch");
        assert!(sent.get("job_id").is_none());

        let job = st(&app)
            .job
            .as_ref()
            .expect("job stays tracked until terminal reply");
        assert!(job.cancelling);
        assert!(job.syncs.is_empty(), "queued follow-up syncs cleared");
        assert!(st(&app).progress.is_some());
        assert!(
            !app.pending
                .values()
                .any(|(tag, _, _)| *tag == "wallets.add.wallets"),
            "must not refresh reads before the freshness worker exits"
        );

        // Once the worker exits and replies, job + progress clear, dialog closes, reads refresh,
        // and no spurious setup_error is set.
        let reply = Reply {
            kind: "ui.wallets.sync".into(),
            data: Value::Null,
            error: Some("cancelled".into()),
            error_detail: Value::Null,
            elapsed: std::time::Duration::ZERO,
        };
        app.deliver_as("wallets.add.job", "req-sync-prefetch", reply);
        assert!(st(&app).job.is_none());
        assert!(st(&app).progress.is_none());
        assert!(!app.ov.add_open);
        assert!(st(&app).setup_error.is_none());
        assert!(
            app.pending
                .values()
                .any(|(tag, _, _)| *tag == "wallets.add.wallets"),
            "reads refresh once the worker has exited"
        );
        assert!(
            app.toasts
                .iter()
                .any(|t| t.title == crate::i18n::t("connections:add.dismissed.scanStoppedTitle")),
            "expected scan stopped toast, got {:?}",
            app.toasts
        );
    }

    #[test]
    fn closing_mid_sync_cancels_and_unsticks_dialog_immediately() {
        let mut app = crate::app::tests::quiet_app();
        app.ov.add_open = true;
        stm(&mut app).job = Some(Job {
            stage: Stage::Sync,
            source_id: "descriptor",
            label: "Cold".into(),
            request_id: Some("req-sync-1".into()),
            ticket: None,
            sync_wallet: Some(SyncTarget::Label("Cold".into())),
            syncs: VecDeque::new(),
            done: None,
            stay_open: false,
            dismissed: false,
            cancelling: false,
            form: super::super::Form::defaults(&crate::overview::catalog::SOURCES[0]),
            replay: None,
            sent: None,
            import_after: None,
        });
        stm(&mut app).progress = Some(SyncProgress {
            wallet: "Cold".into(),
            percent: crate::shell::maint::STARTING_VALUE,
            ..SyncProgress::default()
        });
        let env = json!({
            "kind": "ui.wallets.sync.progress",
            "data": {
                "job_id": "job-42",
                "wallet": "Cold",
                "phase": "backend_fetch",
                "processed": 12,
                "total": 40
            }
        });
        on_progress(&mut app, "wallets.add.job", "req-sync-1", &env);
        let p = st(&app).progress.as_ref().expect("progress present");
        assert_eq!(p.job_id.as_deref(), Some("job-42"));
        assert_eq!(p.phase.as_deref(), Some("backend_fetch"));
        assert_eq!((p.processed, p.total), (12, 40));
        assert!((p.percent - 30.0).abs() < 0.01);

        // Closing the dialog immediately closes the panel, sends both target_request_id and
        // job_id to ui.freshness.cancel, and tracks exit in background_jobs.
        super::super::close(&mut app);
        assert!(!app.ov.add_open);
        assert!(!super::super::submitting(&app));
        assert!(st(&app).progress.is_none());
        assert_eq!(st(&app).background_jobs.len(), 1);
        let cancel_id = app
            .pending
            .iter()
            .find(|(_, (tag, kind, _))| {
                *tag == "wallets.add.cancel" && kind == "ui.freshness.cancel"
            })
            .map(|(id, _)| id.clone())
            .expect("closing during an active sync must request ui.freshness.cancel");
        let sent = &app.sent_args[&cancel_id];
        assert_eq!(sent["target_request_id"], "req-sync-1");
        assert_eq!(sent["job_id"], "job-42");

        // Terminal reply clears background_jobs, refreshes reads, and never pollutes setup_error.
        let late = Reply {
            kind: "ui.wallets.sync".into(),
            data: Value::Null,
            error: Some("cancelled".into()),
            error_detail: Value::Null,
            elapsed: std::time::Duration::ZERO,
        };
        app.deliver_as("wallets.add.job", "req-sync-1", late);
        assert!(st(&app).background_jobs.is_empty());
        assert!(st(&app).setup_error.is_none());
        assert!(
            app.pending
                .values()
                .any(|(tag, _, _)| *tag == "wallets.add.wallets")
        );
    }

    #[test]
    fn closing_mid_wasabi_rpc_create_completes_bundle_import_in_background() {
        let mut app = crate::app::tests::quiet_app();
        super::super::open(&mut app, Some("wasabi"));
        stm(&mut app).form.label = rune::TextEdit::new("WasabiMain");
        stm(&mut app).form.wasabi_mode = "rpc";
        stm(&mut app).form.wasabi[0] = rune::TextEdit::new(r#"[{"tx":"abc"}]"#);
        let wasabi_form = st(&app).form.clone();
        stm(&mut app).job = Some(Job {
            stage: Stage::Create,
            source_id: "wasabi",
            label: "WasabiMain".into(),
            request_id: Some("req-wasabi-create".into()),
            ticket: None,
            sync_wallet: None,
            syncs: VecDeque::new(),
            done: Some((
                "Added".into(),
                "WasabiMain added".into(),
                ToastTone::Success,
            )),
            stay_open: false,
            dismissed: false,
            cancelling: false,
            form: wasabi_form,
            replay: None,
            sent: None,
            import_after: None,
        });

        // Close dialog mid-create and even reopen on a totally different source.
        super::super::close(&mut app);
        assert!(!app.ov.add_open);
        assert_eq!(st(&app).background_jobs.len(), 1);
        super::super::open(&mut app, Some("descriptor"));
        assert_eq!(st(&app).background_jobs.len(), 1);

        // Stage::Create reply arrives -> must dispatch Stage::WasabiImport, not leave empty wallet.
        let create_reply = Reply {
            kind: "ui.wallets.create".into(),
            data: json!({"wallet": {"label": "WasabiMain"}}),
            error: None,
            error_detail: Value::Null,
            elapsed: std::time::Duration::ZERO,
        };
        app.deliver_as("wallets.add.job", "req-wasabi-create", create_reply);
        assert_eq!(st(&app).background_jobs.len(), 1);
        assert_eq!(st(&app).background_jobs[0].stage, Stage::WasabiImport);
        let import_req_id = st(&app).background_jobs[0]
            .request_id
            .clone()
            .expect("WasabiImport dispatched");
        let sent = &app.sent_args[&import_req_id];
        assert_eq!(sent["wallet"], "WasabiMain");
        assert_eq!(sent["source_format"], "wasabi_bundle");
        assert!(sent["source_bundle"].is_object());

        // Stage::WasabiImport finishes cleanly in background without closing the new dialog.
        let import_reply = Reply {
            kind: "ui.wallets.import_file".into(),
            data: json!({"imported": 3}),
            error: None,
            error_detail: Value::Null,
            elapsed: std::time::Duration::ZERO,
        };
        app.deliver_as("wallets.add.job", &import_req_id, import_reply);
        assert!(st(&app).background_jobs.is_empty());
        assert!(
            app.ov.add_open,
            "background completion must not close an unrelated reopened dialog"
        );
    }

    #[test]
    fn core_book_binding_fills_an_untouched_form_only() {
        for edit in [false, true] {
            let mut app = crate::app::tests::quiet_app();
            super::super::open(&mut app, Some("bitcoin-core"));
            let tag = "wallets.add.core_binding";
            let id = app
                .pending
                .iter()
                .find(|(_, (t, _, _))| *t == tag)
                .unwrap()
                .0
                .clone();
            if edit {
                stm(&mut app).form.set_core_network("testnet4");
                core_changed(&mut app);
            }
            app.deliver_as(
                tag,
                &id,
                Reply {
                    kind: "ui.networks.binding".into(),
                    ..reply(
                        json!({"domains":[{"chain":"bitcoin","network":"signet"}]}),
                        None,
                    )
                },
            );
            let expected = if edit { "testnet4" } else { "signet" };
            assert_eq!(st(&app).form.core_network, expected);
            assert_eq!(
                st(&app).form.core_url.text,
                crate::core_rpc::default_url(expected)
            );
        }
    }

    #[test]
    fn core_folder_and_network_are_local_edits_and_preserve_custom_values() {
        let mut app = crate::app::tests::quiet_app();
        app.reads.insert(
            "ui.networks.binding".into(),
            reply(
                json!({"domains":[{"chain":"bitcoin","network":"signet"}]}),
                None,
            ),
        );
        super::super::open(&mut app, Some("bitcoin-core"));
        let f = &st(&app).form;
        assert_eq!(f.core_network, "signet");
        assert_eq!(f.core_url.text, crate::core_rpc::default_url("signet"));
        assert_eq!(
            f.core_cookiefile.text,
            crate::core_rpc::default_cookie("signet")
        );
        let root = std::path::Path::new("/drive/Bitcoin");
        super::super::setup::set_core_folder(&mut app, root.display().to_string());
        let f = &mut stm(&mut app).form;
        f.set_core_network("regtest");
        assert_eq!(f.core_url.text, crate::core_rpc::default_url("regtest"));
        assert_eq!(
            std::path::Path::new(&f.core_cookiefile.text),
            root.join("regtest").join(".cookie")
        );
        f.core_url = rune::TextEdit::new("http://localhost:9000");
        f.core_cookiefile = rune::TextEdit::new("/custom/.cookie");
        f.set_core_network("main");
        assert_eq!(f.core_url.text, "http://localhost:9000");
        assert_eq!(f.core_cookiefile.text, "/custom/.cookie");
        assert!(!app.sent.iter().any(|(kind, _)| matches!(
            kind.as_str(),
            "ui.backends.detect_core" | "ui.backends.bitcoinrpc.test"
        )));
    }

    #[test]
    fn a_cookie_found_for_the_book_is_editable_and_follows_network_switches() {
        let mut app = crate::app::tests::quiet_app();
        app.reads.insert(
            "ui.networks.binding".into(),
            reply(
                json!({"domains":[{"chain":"bitcoin","network":"signet"}]}),
                None,
            ),
        );
        super::super::open(&mut app, Some("bitcoin-core"));
        let path = std::env::temp_dir()
            .join("example")
            .join("signet")
            .join(".cookie");
        let url = "http://127.0.0.1:19872";
        assert!(app.sent.iter().any(|(k, _)| k == crate::core_rpc::FILES));
        on_reply(
            &mut app,
            "wallets.add.core_detect",
            &reply(
                json!({"candidates":[{"url":url,"network":"signet","auth_source":"cookiefile","cookiefile":path}]}),
                None,
            ),
        );
        assert_eq!(core_probe_args(&app)["url"], url);
        assert_eq!(core_probe_args(&app)["config"]["cookiefile"], json!(path));
        assert!(st(&app).core_test.is_none());
        stm(&mut app).form.set_core_network("main");
        assert_eq!(
            st(&app).form.core_url.text,
            crate::core_rpc::default_url("main")
        );
        assert_eq!(
            st(&app).form.core_cookiefile.text,
            crate::core_rpc::default_cookie("main")
        );
    }

    #[test]
    fn core_detection_waits_for_a_choice_and_only_uses_the_chosen_reference() {
        let mut app = crate::app::tests::quiet_app();
        super::super::open(&mut app, Some("bitcoin-core"));
        let candidate = json!({"url":"http://127.0.0.1:8332","network":"main","auth_source":"basic","credential_ref":"local-core:1"});
        let second = json!({"url":"http://127.0.0.1:9332","network":"main","auth_source":"basic","credential_ref":"local-core:3"});
        let other = json!({"url":"http://127.0.0.1:38332","network":"signet","auth_source":"basic","credential_ref":"local-core:2"});
        detect_core(&mut app);
        on_reply(
            &mut app,
            "wallets.add.core_detect",
            &reply(json!({"candidates":[other,candidate,second]}), None),
        );
        assert_eq!(st(&app).core_detection.as_ref().unwrap().len(), 2);
        assert!(st(&app).form.core_credential_ref.is_empty());
        assert!(!can_test_core(&app));
        submit(&mut app);
        assert!(st(&app).job.is_none());
        apply_core_candidate(&mut app, &other);
        assert_eq!(st(&app).form.core_network, "main");
        assert!(st(&app).form.core_credential_ref.is_empty());
        apply_core_candidate(&mut app, &candidate);
        assert!(can_test_core(&app));
        assert_eq!(
            core_probe_args(&app),
            json!({"credential_ref":"local-core:1","timeout":10})
        );
        submit(&mut app);
        assert_eq!(sent(&app).0, Stage::CoreTest);
        on_job(
            &mut app,
            &reply(
                json!({"reachable":true,"network":"main","wallet_rpc":{"available":true}}),
                None,
            ),
        );
        let (stage, _, saved) = sent(&app);
        assert_eq!(stage, Stage::CoreCreate);
        assert_eq!(saved["credential_ref"], "local-core:1");
        assert_eq!(
            saved["config"],
            json!({"display_name":txt(&st(&app).form.label)})
        );
        assert!(app.prefs.core_connections.is_empty());
        on_job(&mut app, &reply(json!({}), None));
        assert_eq!(app.prefs.core_connections.len(), 1);
    }

    #[test]
    fn core_edits_drop_stale_replies_and_wrong_network_cannot_create() {
        let mut app = crate::app::tests::quiet_app();
        super::super::open(&mut app, Some("bitcoin-core"));
        detect_core(&mut app);
        core_changed(&mut app);
        on_reply(
            &mut app,
            "wallets.add.core_detect",
            &reply(
                json!({"candidates":[{"url":"http://127.0.0.1:8332","network":"main","credential_ref":"stale"}]}),
                None,
            ),
        );
        assert!(st(&app).form.core_credential_ref.is_empty());
        let success = reply(json!({"reachable":true,"network":"main"}), None);
        test_core(&mut app);
        assert!(st(&app).core_test_pending);
        core_changed(&mut app);
        on_reply(&mut app, "wallets.add.core_test", &success);
        assert!(st(&app).core_test.is_none());
        submit(&mut app);
        assert_eq!(sent(&app).0, Stage::CoreTest);
        core_changed(&mut app);
        on_job(&mut app, &success);
        assert!(st(&app).job.is_none());
        let wrong = reply(json!({"reachable":true,"network":"signet"}), None);
        test_core(&mut app);
        on_reply(&mut app, "wallets.add.core_test", &wrong);
        assert!(matches!(st(&app).core_test, Some(CoreTest::Failed { .. })));
        submit(&mut app);
        on_job(&mut app, &wrong);
        assert!(st(&app).job.is_none());
        assert!(
            !app.sent
                .iter()
                .any(|(kind, _)| kind == "ui.backends.create")
        );
    }

    #[test]
    fn offline_core_setup_only_reads_local_files() {
        let mut app = crate::app::tests::quiet_app();
        super::super::open(&mut app, Some("bitcoin-core"));
        app.reads.insert(
            "ui.network.offline".into(),
            crate::scene_reply(json!({"offline":true}), None),
        );
        app.sent.clear();
        detect_core(&mut app);
        test_core(&mut app);
        submit(&mut app);
        assert_eq!(app.sent, [(crate::core_rpc::FILES.into(), json!({}))]);
    }
    #[test]
    fn local_shortcuts_match_between_probe_and_save() {
        let mut app = crate::app::tests::quiet_app();
        super::super::open(&mut app, Some("bitcoin-core"));
        let f = &mut stm(&mut app).form;
        f.core_url = rune::TextEdit::new("127.0.0.1:38332");
        f.core_network = "signet".into();
        f.core_cookiefile = rune::TextEdit::new("~/Bitcoin");
        let save = core_backend_args_for(f);
        let probe = core_probe_args(&app);
        assert_eq!(save["url"], "http://127.0.0.1:38332");
        assert_eq!(probe["url"], save["url"]);
        assert_eq!(probe["config"], save["config"]);
        assert!(
            std::path::Path::new(save["config"]["cookiefile"].as_str().unwrap())
                .ends_with("signet/.cookie")
        );
    }

    #[test]
    fn core_cookie_is_local_only_and_basic_does_not_send_a_cookie() {
        let mut app = crate::app::tests::quiet_app();
        super::super::open(&mut app, Some("bitcoin-core"));
        stm(&mut app).form.core_url = rune::TextEdit::new("https://node.example");
        assert!(!can_test_core(&app));
        assert!(!validate(&mut app).is_empty());
        let f = &mut stm(&mut app).form;
        f.core_auth = "basic";
        f.core_user = rune::TextEdit::new("user");
        f.core_pass = rune::TextEdit::new("synthetic");
        assert!(can_test_core(&app));
        assert!(core_probe_args(&app)["config"].get("cookiefile").is_none());
        assert_eq!(core_probe_args(&app)["config"]["username"], "user");
    }

    #[test]
    fn a_login_found_in_a_picked_folder_is_tested_and_saved_with_that_folder() {
        let mut app = crate::app::tests::quiet_app();
        let src = super::super::meta::source("bitcoin-core").unwrap();
        super::super::reset_form(&mut app, src);
        super::super::setup::set_core_folder(&mut app, "/drive/Bitcoin".into());
        assert!(
            app.sent
                .iter()
                .any(|(kind, args)| kind == crate::core_rpc::FILES
                    && args["core_folder"] == "/drive/Bitcoin")
        );
        apply_core_candidate(
            &mut app,
            &json!({"url": "http://127.0.0.1:8332", "network": "main",
                "auth_source": "cookiefile", "credential_ref": "local-core:x"}),
        );
        assert_eq!(core_probe_args(&app)["core_folder"], "/drive/Bitcoin");
        assert_eq!(
            core_backend_args_for(&st(&app).form)["core_folder"],
            "/drive/Bitcoin"
        );
        // A search of the default folders forgets both the folder and its login.
        super::super::setup::set_core_folder(&mut app, String::new());
        detect_core(&mut app);
        assert!(st(&app).form.core_credential_ref.is_empty());
        assert!(core_probe_args(&app).get("core_folder").is_none());
        assert!(
            core_backend_args_for(&st(&app).form)
                .get("core_folder")
                .is_none()
        );
    }

    #[test]
    fn stale_coverage_preview_and_core_detect_replies_are_dropped() {
        let mut app = crate::app::tests::quiet_app();
        app.locked = false;
        app.reads.insert(
            "ui.backends.options".into(),
            Reply {
                kind: "ui.backends.options".into(),
                data: json!({
                    "backends": [
                        {"name": "core-1", "kind": "bitcoinrpc", "chain": "bitcoin", "is_default": true}
                    ]
                }),
                error: None,
                error_detail: Value::Null,
                elapsed: std::time::Duration::ZERO,
            },
        );
        super::super::open(&mut app, Some("descriptor"));
        stm(&mut app).form.backend = "core-1".into();
        stm(&mut app).form.birthday = rune::TextEdit::new("2020-01-01");

        // Start coverage check A.
        check_coverage(&mut app);
        let req_a = st(&app)
            .coverage_req
            .as_ref()
            .and_then(|(_, sent)| sent.as_ref().map(|(id, _)| id.clone()))
            .expect("coverage A id");

        // Change birthday and start coverage check B.
        stm(&mut app).form.birthday = rune::TextEdit::new("2024-01-01");
        coverage_inputs_changed(&mut app);
        check_coverage(&mut app);
        let req_b = st(&app)
            .coverage_req
            .as_ref()
            .and_then(|(_, sent)| sent.as_ref().map(|(id, _)| id.clone()))
            .expect("coverage B id");
        assert_ne!(req_a, req_b);

        // Stale reply A arrives first: must NOT overwrite Checking with A's verdict.
        let reply_a = Reply {
            kind: "ui.backends.bitcoinrpc.test".into(),
            data: json!({"reachable": true, "pruned": true, "rescan_possible": false}),
            error: None,
            error_detail: Value::Null,
            elapsed: std::time::Duration::ZERO,
        };
        app.deliver_as("wallets.add.coverage", &req_a, reply_a);
        assert!(
            matches!(st(&app).coverage, Coverage::Checking),
            "stale coverage reply A must be dropped"
        );

        // Fresh reply B arrives: wins cleanly.
        let reply_b = Reply {
            kind: "ui.backends.bitcoinrpc.test".into(),
            data: json!({"reachable": true, "pruned": true, "rescan_possible": true}),
            error: None,
            error_detail: Value::Null,
            elapsed: std::time::Duration::ZERO,
        };
        app.deliver_as("wallets.add.coverage", &req_b, reply_b);
        assert!(
            matches!(st(&app).coverage, Coverage::Available(_)),
            "fresh coverage reply B must apply"
        );

        // Preview + Core detect replies arriving after reset_form must be dropped.
        stm(&mut app).form.wallet_material = rune::TextEdit::new("wpkh(xpub123/0/*)");
        preview_addresses(&mut app);
        let prev_req = st(&app)
            .preview_req
            .as_ref()
            .and_then(|(_, sent)| sent.as_ref().map(|(id, _)| id.clone()))
            .expect("preview id");
        super::super::select_source_for_setup(&mut app, "bitcoin-core");
        detect_core(&mut app);
        let detect_req = st(&app)
            .core_detect_req
            .as_ref()
            .and_then(|(_, sent)| sent.as_ref().map(|(id, _)| id.clone()))
            .expect("detect id");

        let src = super::super::meta::source("descriptor").unwrap();
        super::super::reset_form(&mut app, src);

        app.deliver_as(
            "wallets.add.preview",
            &prev_req,
            Reply {
                kind: "ui.wallets.preview_descriptor".into(),
                data: json!({"addresses": [{"branch": "external", "index": 0, "address": "bc1qstale"}]}),
                error: None,
                error_detail: Value::Null,
                elapsed: std::time::Duration::ZERO,
            },
        );
        app.deliver_as(
            "wallets.add.core_detect",
            &detect_req,
            Reply {
                kind: crate::core_rpc::FILES.into(),
                data: json!({"candidates": [{"url": "http://127.0.0.1:8332"}]}),
                error: None,
                error_detail: Value::Null,
                elapsed: std::time::Duration::ZERO,
            },
        );
        assert!(
            st(&app).preview_addresses.is_none(),
            "stale preview reply after reset_form must be dropped"
        );
        assert!(
            st(&app).core_detection.is_none(),
            "stale core_detect reply after reset_form must be dropped"
        );
    }

    fn reply(data: Value, error: Option<Value>) -> Reply {
        Reply {
            kind: String::new(),
            data,
            error: error
                .as_ref()
                .map(|e| e["message"].as_str().unwrap_or("").to_owned()),
            error_detail: error.unwrap_or(Value::Null),
            elapsed: std::time::Duration::ZERO,
        }
    }

    fn sent(app: &App) -> (Stage, String, Value) {
        let j = st(app).job.as_ref().expect("a job");
        let (kind, args) = j.sent.clone().expect("a request");
        (j.stage.clone(), kind, args)
    }

    /// Nothing is asked of Wasabi before a press; the picked wallet's history imports into a new
    /// wallet under its own name, or into the wallet the daemon recognised, without a question.
    #[test]
    fn wasabi_is_read_only_on_a_press_and_updates_the_wallet_that_has_the_history() {
        use super::super::wasabi_connect as connect;
        for update in [None, Some(true), Some(false)] {
            let mut app = crate::app::tests::quiet_app();
            app.onboarding.identity = Some(Default::default());
            super::super::open(&mut app, Some("wasabi"));
            assert!(
                !app.sent
                    .iter()
                    .any(|(kind, _)| kind.starts_with("ui.backends.wasabi")),
                "opening the dialog asks nothing"
            );
            assert!(connect::waiting(&app) && !connect::names_wallet(&app));
            let same = update.map_or(Value::Null, |update| {
                json!({"wallet_id": "w1", "wallet": "Existing", "known": 140, "update": update})
            });
            connect::scene(&mut app, &connect::sample(same));
            assert_eq!(connect::names_wallet(&app), update.is_none());
            // A wallet that syncs itself needs no import.
            assert_eq!(connect::waiting(&app), update == Some(false));
            if connect::waiting(&app) {
                continue;
            }
            assert_eq!(txt(&st(&app).form.label), "Alltag");
            // Switching to pasted responses leaves the recognised wallet alone.
            stm(&mut app).form.wasabi_mode = "rpc";
            assert!(connect::target(&st(&app).form).is_none());
            stm(&mut app).form.wasabi_mode = "connect";
            if update.is_some() {
                // The hidden name of a new wallet does not hold up an update.
                stm(&mut app).form.label = rune::TextEdit::new("");
            }
            assert!(validate(&mut app).is_empty());
            submit(&mut app);
            let (stage, kind, args) = sent(&app);
            if update.is_some() {
                assert_eq!(
                    (stage, kind.as_str()),
                    (Stage::ImportFile, "ui.wallets.import_file")
                );
                assert_eq!(args["wallet"], "w1");
            } else {
                assert_eq!((stage, kind.as_str()), (Stage::Create, "ui.wallets.create"));
                assert_eq!(args["label"], "Alltag");
                assert!(args.get("source_file").is_none());
                on_job(
                    &mut app,
                    &reply(json!({"wallet": {"id": "n", "label": "Alltag"}}), None),
                );
            }
            let (_, _, args) = sent(&app);
            assert_eq!(args["wasabi_read"], "fixture-read");
            assert!(args.get("source_bundle").is_none());
        }
    }

    /// A book without a network takes the node's, after the user saw it. One that has a network
    /// refuses another, and the address the node answered at stays.
    #[test]
    fn a_new_book_takes_the_network_of_its_node() {
        let node = |chain: &str| reply(json!({"reachable": true, "chain": chain}), None);
        let mut form =
            crate::wallets::add::Form::defaults(super::super::source("bitcoin-core").unwrap());
        assert_eq!(node_network(&node("signet"), &form), None, "not asked yet");
        form.apply_core_binding(&json!({"state": "unbound", "domains": []}));
        for (chain, network) in [("signet", Some("signet")), ("main", None), ("other", None)] {
            assert_eq!(node_network(&node(chain), &form), network, "{chain}");
        }
        let silent = reply(json!({"reachable": false, "chain": "signet"}), None);
        assert_eq!(node_network(&silent, &form), None);
        let bound = json!({"state": "bound", "domains": [{"chain": "bitcoin", "network": "main"}]});
        form.apply_core_binding(&bound);
        assert_eq!(node_network(&node("signet"), &form), None);

        let mut app = crate::app::tests::quiet_app();
        super::super::open(&mut app, Some("bitcoin-core"));
        stm(&mut app).form.core_unbound = true;
        let url = st(&app).form.core_url.text.clone();
        start(&mut app, "Core");
        stm(&mut app).job.as_mut().unwrap().stage = Stage::CoreTest;
        on_job(&mut app, &node("signet"));
        let s = st(&app);
        assert_eq!(
            (s.form.core_network.as_str(), &s.form.core_url.text),
            ("signet", &url)
        );
        assert!(s.job.is_none() && s.setup_error.as_ref().unwrap().contains("Signet"));
    }

    /// A device's name is counted on; an exchange keeps its own, which may be the wallet the key
    /// belongs to.
    #[test]
    fn a_taken_name_is_counted_on() {
        let mut app = crate::app::tests::quiet_app();
        app.locked = false;
        app.prefs.privacy = crate::app::Privacy::Normal;
        let labels = json!({"wallets": [{"label": "coldcard"}, {"label": "COLDCARD 2"}, {"label": "Binance"}]});
        (app.reads).insert("ui.wallets.list".into(), crate::scene_reply(labels, None));
        super::super::open(&mut app, None);
        super::super::picker::open_device(&mut app, "coldcard");
        assert_eq!(st(&app).form.label.text, "Coldcard 3");
        super::super::open(&mut app, None);
        super::super::picker::open_device(&mut app, "ledger");
        assert_eq!(st(&app).form.label.text, "Ledger");
        super::super::open(&mut app, Some("binance-api"));
        assert_eq!(st(&app).form.label.text, "Binance");
    }

    /// After the press Kassiber looks again by itself, only while the panel is open and for a
    /// limited time; then the user can press again.
    #[test]
    fn a_wasabi_that_is_not_ready_is_looked_for_again_after_the_press() {
        use super::super::wasabi_connect as connect;
        use crate::app::tests::{answer, drop_answers, quiet_app};
        const HISTORY: &str = "ui.backends.wasabi.history";
        let mut app = quiet_app();
        app.locked = false;
        app.prefs.privacy = crate::app::Privacy::Normal;
        app.onboarding.identity = Some(Default::default());
        super::super::open(&mut app, Some("wasabi"));
        let mut tx = rune::Tx::default();
        assert!(!connect::poll(&mut app, &mut tx));
        connect::pick(&mut app, "Alltag");
        let asked = |app: &App| app.sent.iter().filter(|(kind, _)| kind == HISTORY).count();
        let state = |app: &mut App, state: &str| {
            let id = (app.pending.iter())
                .find(|(_, (tag, _, _))| *tag == connect::READ)
                .expect("a read")
                .0
                .clone();
            drop_answers(app);
            answer(app, &id, HISTORY, json!({"state": state}));
            app.pump();
        };
        state(&mut app, "not_loaded");
        assert!(!connect::poll(&mut app, &mut tx), "not at once");
        app.clock += 5.0;
        let mut elsewhere = |app: &mut App, on: fn(&mut App), off: fn(&mut App)| {
            on(app);
            assert!(!connect::poll(app, &mut tx));
            off(app);
        };
        elsewhere(&mut app, |a| a.locked = true, |a| a.locked = false);
        elsewhere(
            &mut app,
            |a| a.ov.add_open = false,
            |a| a.ov.add_open = true,
        );
        elsewhere(
            &mut app,
            |a| stm(a).form.wasabi_mode = "rpc",
            |a| stm(a).form.wasabi_mode = "connect",
        );
        assert_eq!(asked(&app), 1);
        assert!(connect::poll(&mut app, &mut tx));
        assert_eq!(asked(&app), 2);
        assert_eq!(app.sent.last().unwrap().1["wallet"], "Alltag");
        assert!(!connect::poll(&mut app, &mut tx), "one look at a time");
        // Too long: the button is back, and nothing is asked without it.
        app.clock += 300.0;
        state(&mut app, "busy");
        app.clock += 5.0;
        assert!(!connect::poll(&mut app, &mut tx));
        // What only the user's choice can end is not repeated.
        connect::pick(&mut app, "Alltag");
        state(&mut app, "other_network");
        app.clock += 5.0;
        assert!(!connect::poll(&mut app, &mut tx));
        assert_eq!(asked(&app), 3);
    }

    /// The keys are asked for only after a yes, only after the history or when the wallet needs
    /// them first, and a failure never takes back the import.
    #[test]
    fn wasabi_keys_follow_the_history_after_their_own_yes() {
        use super::super::wasabi_connect as connect;
        let known = json!({"wallet_id": "w1", "wallet": "Existing", "known": 140, "update": true});
        let missing = json!({"code": "wallet_key_missing", "message": "synthetic"});
        for (yes, refused, answer, tone) in [
            (false, false, None, Some(ToastTone::Success)),
            (false, true, None, None),
            (
                true,
                false,
                Some(json!({"state": "ready", "added": 2})),
                Some(ToastTone::Success),
            ),
            (
                true,
                false,
                Some(json!({"state": "not_running"})),
                Some(ToastTone::Warning),
            ),
            (
                true,
                true,
                Some(json!({"state": "ready", "added": 1})),
                Some(ToastTone::Info),
            ),
            (true, true, Some(json!({"state": "not_running"})), None),
        ] {
            let case = format!("{yes} {refused} {answer:?}");
            let mut app = crate::app::tests::quiet_app();
            app.onboarding.identity = Some(Default::default());
            super::super::open(&mut app, Some("wasabi"));
            connect::scene(&mut app, &connect::sample(known.clone()));
            stm(&mut app).form.wasabi_keys = yes;
            submit(&mut app);
            let imported = json!({"imported": 2, "updated": 0, "skipped": 0});
            let refusal = refused.then(|| missing.clone());
            on_job(
                &mut app,
                &reply(if refused { Value::Null } else { imported }, refusal),
            );
            if let Some(answer) = answer {
                let (_, kind, args) = sent(&app);
                assert_eq!(kind, WASABI_KEYS, "{case}");
                assert_eq!(args, json!({"wallet": "Alltag", "into": "w1"}), "{case}");
                on_job(&mut app, &reply(answer, None));
            }
            assert!(st(&app).job.is_none(), "{case}");
            match tone {
                Some(tone) => assert_eq!(app.toasts.last().unwrap().tone, tone, "{case}"),
                None => assert!(st(&app).setup_error.is_some(), "{case}"),
            }
        }
        // Another wallet needs its own yes.
        let mut app = crate::app::tests::quiet_app();
        app.onboarding.identity = Some(Default::default());
        super::super::open(&mut app, Some("wasabi"));
        connect::scene(&mut app, &connect::sample(Value::Null));
        stm(&mut app).form.wasabi_keys = true;
        connect::pick(&mut app, "Sparen");
        assert!(!st(&app).form.wasabi_keys);
    }

    #[test]
    fn changed_rows_on_first_sync_are_answered_only_on_the_saved_wallet() {
        for previewed in [true, false] {
            let mut app = crate::app::tests::quiet_app();
            app.onboarding.identity = Some(Default::default());
            super::super::open(&mut app, Some("bitstamp-api"));
            stm(&mut app).exchange.api_secret = rune::TextEdit::new("temporary");
            stm(&mut app).form.sync_after = true;
            start(&mut app, "Broker");
            stm(&mut app).job.as_mut().unwrap().stage = Stage::ExchangeCreate;
            let mut created = json!({"wallet":{"id":"saved","label":"Broker"}});
            let error = json!({"code":"import_changed_rows","details":{"changed_rows_digest":"a".repeat(43),"corrected":1}});
            if previewed {
                created["sync_error"] = error.clone();
            }
            on_job(&mut app, &reply(created, None));
            if !previewed {
                assert_eq!(sent(&app).0, Stage::ExchangeSync);
                on_job(&mut app, &reply(Value::Null, Some(error.clone())));
            }
            assert!(!app.ov.add_open);
            assert!(st(&app).refused.is_none());
            assert!(txt(&st(&app).exchange.api_secret).is_empty());
            assert_eq!(app.route.0, "/connections/saved");
            assert_eq!(app.toasts.last().unwrap().tone, ToastTone::Info);
            assert!(st(&app).exchange.sync.last_error.is_none());
            assert_eq!(st(&app).exchange.statuses.back().unwrap(), "saved");
            // The refreshed status is the source of the question.
            stm(&mut app).exchange.sync.row = Some(json!({
                "wallet_id":"saved", "last_sync":{"status":"error","error":error}
            }));
            let refusal = crate::wallets::reimport::Refusal::of(&error).unwrap();
            super::super::exchange::run_sync_answered(
                &mut app,
                &refusal,
                crate::wallets::reimport::Answer::Skip,
            );
            let (kind, args) = app.sent.last().unwrap();
            assert_eq!(kind, "ui.connections.exchange.sync");
            assert_eq!(args["wallet"], "saved");
            assert_eq!(args["changed_rows"], "skip");
            assert_eq!(args["changed_rows_digest"], "a".repeat(43));
        }
    }

    #[test]
    fn a_failed_first_exchange_sync_retries_the_saved_wallet_without_another_create() {
        for previewed in [true, false] {
            let mut app = crate::app::tests::quiet_app();
            app.onboarding.identity = Some(Default::default());
            super::super::open(&mut app, Some("kraken"));
            stm(&mut app).exchange.api_secret = rune::TextEdit::new("temporary");
            stm(&mut app).form.sync_after = true;
            start(&mut app, "Kraken");
            stm(&mut app).job.as_mut().unwrap().stage = Stage::ExchangeCreate;
            let mut created = json!({"wallet":{"id":"saved","label":"Kraken"}});
            let error = json!({"code":"rate_limited","message":"test","retryable":true});
            if previewed {
                created["sync_error"] = error.clone();
            }
            on_job(&mut app, &reply(created, None));
            if !previewed {
                let (stage, _, args) = sent(&app);
                assert_eq!(stage, Stage::ExchangeSync);
                assert_eq!(args["wallet"], "saved");
                on_job(&mut app, &reply(Value::Null, Some(error)));
            }
            assert!(!app.ov.add_open);
            assert!(st(&app).job.is_none());
            assert!(txt(&st(&app).exchange.api_secret).is_empty());
            assert_eq!(app.route.0, "/connections/saved");
            let exchange = &st(&app).exchange;
            assert_eq!(exchange.sync.wallet.as_deref(), Some("saved"));
            assert_eq!(
                exchange.sync.last_error.as_ref().unwrap().code.as_deref(),
                Some("rate_limited")
            );
            assert!(exchange.syncs.is_empty());
            super::super::exchange::run_sync(&mut app);
            assert_eq!(st(&app).exchange.syncs.first().unwrap().wallet, "saved");
            assert!(st(&app).job.is_none());
        }
    }

    #[test]
    fn switching_between_api_and_file_drops_a_preview_but_cannot_replace_a_save() {
        use crate::app::tests::{answer, drop_answers, quiet_app};
        let mut app = quiet_app();
        super::super::open(&mut app, Some("bitvavo-api"));
        let credentials = super::super::exchange::current_credentials(&app);
        let source = crate::wallets::asset_choice::Source::Exchange(credentials);
        assert!(asset_scope_for(&mut app, "Bitvavo", source).is_none());
        let old = st(&app).job.as_ref().unwrap().request_id.clone().unwrap();
        super::super::choose_source_mode(&mut app, "bitvavo");
        assert_eq!(selected(&app).id, "bitvavo");
        assert!(st(&app).job.is_none() && st(&app).asset_ask_pending.is_none());
        assert!(
            app.sent
                .iter()
                .any(|(kind, args)| kind == "ui.connections.exchange.cancel"
                    && args["target_request_id"] == old)
        );
        drop_answers(&mut app);
        answer(
            &mut app,
            &old,
            "ui.connections.exchange.preview",
            json!({"preview_token":"old"}),
        );
        app.pump();
        assert!(st(&app).job.is_none() && st(&app).asset_ask.is_none());
        assert!(st(&app).setup_error.is_none());
        start(&mut app, "File");
        super::super::choose_source_mode(&mut app, "bitvavo-api");
        assert_eq!(selected(&app).id, "bitvavo");
        assert_eq!(st(&app).job.as_ref().unwrap().label, "File");
    }

    #[test]
    fn a_reopened_exchange_preview_can_finish_ahead_of_the_dismissed_one() {
        use crate::app::tests::{answer, answer_error, drop_answers, quiet_app};
        let mut app = quiet_app();
        let preview = |app: &mut App, exchange: &'static str| {
            super::super::open(app, Some(exchange));
            let credentials = super::super::exchange::current_credentials(app);
            let source = crate::wallets::asset_choice::Source::Exchange(credentials);
            assert!(asset_scope_for(app, exchange, source).is_none());
            st(app).job.as_ref().unwrap().request_id.clone().unwrap()
        };
        let old = preview(&mut app, "kraken");
        super::super::close(&mut app);
        assert!(
            app.sent
                .iter()
                .any(|(kind, args)| kind == "ui.connections.exchange.cancel"
                    && args["target_request_id"] == old)
        );
        let new = preview(&mut app, "coinbase");
        drop_answers(&mut app);
        answer(
            &mut app,
            &new,
            "ui.connections.exchange.preview",
            json!({
                "choice":true, "other_assets":{"ETH":1}, "preview_token":"current"
            }),
        );
        app.pump();
        assert!(st(&app).job.is_none());
        assert_eq!(
            st(&app).asset_ask.as_ref().unwrap().token.as_deref(),
            Some("current")
        );
        answer_error(
            &mut app,
            &old,
            json!({"code":"rate_limited","message":"old request"}),
        );
        app.pump();
        assert!(st(&app).asset_error.is_none());
        assert_eq!(
            st(&app).asset_ask.as_ref().unwrap().token.as_deref(),
            Some("current")
        );
    }

    #[test]
    fn a_saved_wallet_opened_during_first_sync_follows_its_final_status() {
        use super::super::exchange;
        for integrated in [true, false] {
            for paused in [true, false] {
                let mut app = crate::app::tests::quiet_app();
                super::super::open(&mut app, Some("kraken"));
                stm(&mut app).form.sync_after = true;
                start(&mut app, "Kraken");
                stm(&mut app).job.as_mut().unwrap().stage = Stage::ExchangeCreate;
                let mut saved = json!({"wallet":{"id":"saved","label":"Kraken"}});
                if !integrated {
                    on_job(&mut app, &reply(saved.clone(), None));
                }
                super::super::close(&mut app);
                let route = app.route.0.clone();
                let card = &mut stm(&mut app).exchange.sync;
                card.wallet = Some("saved".into());
                card.row = Some(json!({"wallet_id":"saved","syncing":true}));
                assert!(exchange::sync_pending(&app));
                let error = json!({"code":"import_changed_rows","details":{"changed_rows_digest":"a".repeat(43),"corrected":2}});
                let sync = json!({"imported":3});
                let result = if integrated {
                    if paused {
                        saved["sync_error"] = error;
                    } else {
                        saved["sync"] = sync;
                    }
                    reply(saved, None)
                } else {
                    reply(sync, paused.then_some(error))
                };
                on_job(&mut app, &result);
                assert_eq!(app.route.0, route);
                assert!(st(&app).background_jobs.is_empty());
                assert_eq!(st(&app).exchange.statuses.back().unwrap(), "saved");
                assert!(!exchange::sync_pending(&app));
                if paused {
                    assert_eq!(app.toasts.last().unwrap().tone, ToastTone::Info);
                }
            }
        }
    }

    #[test]
    fn coinos_follow_ups_use_each_saved_id_even_if_the_label_changes() {
        let mut app = crate::app::tests::quiet_app();
        super::super::open(&mut app, Some("coinos"));
        app.reads.insert(
            "ui.profiles.snapshot".into(),
            reply(
                json!({"activeWorkspaceId":"w", "activeProfileId":"p"}),
                None,
            ),
        );
        stm(&mut app).form.sync_after = true;
        start(&mut app, "Coinos");
        stm(&mut app).job.as_mut().unwrap().stage = Stage::CoinosCreate;
        let data = json!({
            "wallets":[
                {"role":"coinos","id":"account","label":"Shop"},
                {"role":"savings","id":"cold","label":"Savings"},
                {"role":"coinosv3","id":"file","label":"Spending"}
            ],
            "refresh":["Spending","Savings"], "sync":{"imported":1}
        });
        on_job(&mut app, &reply(data, None));
        for (label, id) in [("Spending", "file"), ("Savings", "cold")] {
            let (kind, args) = app.sent.last().unwrap();
            assert_eq!(kind, "ui.wallets.sync_checked");
            assert_eq!(
                args,
                &json!({
                    "wallet":id, "expected_wallet_id":id, "process_journals":true,
                    "expected_scope":{"workspace_id":"w","profile_id":"p"}
                })
            );
            assert_eq!(st(&app).progress.as_ref().unwrap().wallet, label);
            let result = json!({"wallet":"Renamed","status":"synced","imported":2});
            on_job(&mut app, &reply(json!({"results":[result]}), None));
            if id == "file" {
                assert_eq!(st(&app).last_import.as_ref(), Some(&result));
            }
        }
        assert!(st(&app).job.is_none());
        assert_eq!(
            app.sent
                .iter()
                .filter(|(k, _)| k.starts_with("ui.wallets.sync"))
                .count(),
            2
        );
    }

    #[test]
    fn dismissed_coinos_bundle_keeps_its_account_failure_when_follow_up_scans_are_skipped() {
        let mut app = crate::app::tests::quiet_app();
        app.shell.book = Some("book".into());
        super::super::open(&mut app, Some("coinos"));
        stm(&mut app).form.sync_after = true;
        start(&mut app, "Coinos");
        stm(&mut app).job.as_mut().unwrap().stage = Stage::CoinosCreate;
        super::super::close(&mut app);
        let data = json!({
            "wallets":[{"role":"coinosv3", "id":"file", "label":"Spending"}, {"role":"coinos", "id":"saved","label":"My account"}],
            "refresh":["Spending"],"sync_error":{"code":"rate_limited","message":"hidden message"}
        });
        on_job(&mut app, &reply(data, None));
        let notice = app
            .shell
            .recent
            .iter()
            .find(|notice| notice.tone == ToastTone::Warning)
            .unwrap();
        let body = notice.body.as_deref().unwrap();
        assert!(body.contains("My account") && !body.contains("hidden message"));
        assert!(
            !app.sent
                .iter()
                .any(|(kind, _)| kind.starts_with("ui.wallets.sync"))
        );
    }

    #[test]
    fn a_dismissed_exchange_setup_cannot_replace_the_new_dialog_on_sync_failure() {
        let mut app = crate::app::tests::quiet_app();
        super::super::open(&mut app, Some("kraken"));
        start(&mut app, "Kraken");
        stm(&mut app).job.as_mut().unwrap().stage = Stage::ExchangeCreate;
        super::super::close(&mut app);
        super::super::open(&mut app, Some("bitpanda"));
        stm(&mut app).exchange.attach_wallet = Some("new".to_owned());
        let route = app.route.0.clone();
        on_job(
            &mut app,
            &reply(
                json!({
                    "wallet":{"id":"previous","label":"Kraken"},
                    "sync_error":{"code":"rate_limited"}
                }),
                None,
            ),
        );
        assert!(app.ov.add_open);
        assert_eq!(app.route.0, route);
        assert_eq!(st(&app).exchange.attach_wallet.as_deref(), Some("new"));
        assert!(st(&app).background_jobs.is_empty());
    }

    /// A CoinTracking history imported right away, in a dialog of an app without a daemon.
    fn cointracking(file: &str) -> App {
        let mut app = crate::app::tests::quiet_app();
        super::super::select_source_for_setup(&mut app, "cointracking");
        let f = &mut stm(&mut app).form;
        f.label = rune::TextEdit::new("CoinTracking history");
        f.source_file = rune::TextEdit::new(file);
        f.sync_after = true;
        app
    }

    #[test]
    fn a_provider_file_with_other_crypto_is_checked_once_and_created_keeping_it() {
        let file = std::env::temp_dir().join(format!("kassiber-ask-{}.csv", std::process::id()));
        std::fs::write(&file, "Type\n").unwrap();
        let path = file.to_string_lossy().into_owned();
        let mut app = cointracking(&path);
        submit(&mut app);
        let (stage, kind, args) = sent(&app);
        assert_eq!(
            (stage, kind.as_str()),
            (Stage::AssetPreview, "ui.wallets.import_preview")
        );
        assert_eq!(args["source_format"], "cointracking_csv");
        assert_eq!(args["source_file"], path.as_str());
        // The preview names other crypto assets: they are kept without a question.
        let preview = json!({"choice": true, "bitcoin_only": true, "other_assets": {"ETH": 3}});
        on_job(&mut app, &reply(preview, None));
        let (stage, kind, args) = sent(&app);
        assert_eq!((stage, kind.as_str()), (Stage::Create, "ui.wallets.create"));
        assert_eq!(args["asset_scope"], "crypto");
        assert_eq!(args["source_format"], "cointracking_csv");
        // Another file is checked again.
        stm(&mut app).job = None;
        stm(&mut app).form.source_file = rune::TextEdit::new("/elsewhere.csv");
        submit(&mut app);
        assert_eq!(sent(&app).0, Stage::AssetPreview);
        std::fs::remove_file(file).unwrap();
    }

    /// Binance's one file option takes its supplemental exports too: recognised by the preview,
    /// they add to the book's entries without a wallet, and say so when nothing matches.
    #[test]
    fn a_binance_supplemental_export_adds_to_the_book_without_a_wallet() {
        let file = std::env::temp_dir().join(format!("kassiber-bn-{}.csv", std::process::id()));
        std::fs::write(&file, "id\n").unwrap();
        for (sync_after, matched) in [(true, 1), (false, 0)] {
            let mut app = crate::app::tests::quiet_app();
            super::super::open(&mut app, Some("binance"));
            assert_eq!(selected(&app).id, "binance-history");
            let f = &mut stm(&mut app).form;
            f.label = rune::TextEdit::new("Binance");
            f.source_file = rune::TextEdit::new(file.to_string_lossy());
            f.sync_after = sync_after;
            submit(&mut app);
            let (stage, _, args) = sent(&app);
            assert_eq!(stage, Stage::AssetPreview);
            assert_eq!(args["source_format"], "binance_history_csv");
            let preview = json!({"source_format": "binance_supplemental_csv", "choice": false, "preview_token": "t"});
            on_job(&mut app, &reply(preview, None));
            let (stage, kind, args) = sent(&app);
            assert_eq!(
                (stage, kind.as_str()),
                (Stage::ImportFile, "ui.wallets.import_file")
            );
            assert_eq!(args["source_format"], "binance_supplemental_csv");
            assert_eq!(args["mode"], "relevant");
            assert_eq!(args["preview_token"], "t");
            let result = json!({"scope": "book", "source": "file:binance_supplemental_csv", "matched": matched, "updated": matched, "skipped": 1});
            on_job(&mut app, &reply(result, None));
            assert!(st(&app).job.is_none());
            let told = st(&app).setup_error.clone();
            assert_eq!(
                told,
                (matched == 0).then(|| t("connections:add.enrichment.nothingToAdd"))
            );
            assert_eq!(
                app.ov.add_open,
                matched == 0,
                "nothing added: the form stays open"
            );
            assert!(!app.sent.iter().any(|(k, _)| k == "ui.wallets.create"));
        }
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn a_bitcoin_only_history_is_not_asked() {
        let file = std::env::temp_dir().join(format!("kassiber-noask-{}.csv", std::process::id()));
        std::fs::write(&file, "Type\n").unwrap();
        let mut app = cointracking(&file.to_string_lossy());
        submit(&mut app);
        on_job(
            &mut app,
            &reply(json!({"choice": false, "other_assets": {}}), None),
        );
        // Straight on to the create, without a scope.
        let (stage, kind, args) = sent(&app);
        assert_eq!((stage, kind.as_str()), (Stage::Create, "ui.wallets.create"));
        assert!(args.get("asset_scope").is_none());
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn a_committed_import_with_failed_journals_offers_only_journal_retry() {
        for stage in [Stage::ImportFile, Stage::WasabiImport] {
            let mut app = crate::app::tests::quiet_app();
            start(&mut app, "Wallet");
            send_job(&mut app, stage.clone(), "ui.wallets.import_file", json!({}));
            on_job(
                &mut app,
                &reply(
                    json!({
                        "imported": 3,
                        "journals": {"status":"failed","error":{"message":"Journal unavailable"}}
                    }),
                    None,
                ),
            );
            assert_eq!(app.wallets.imports_done, 1);
            assert!(st(&app).job.is_none());
            assert!(st(&app).setup_error.is_none());
            assert!(matches!(
                app.shell.journals_failed,
                Some((_, crate::shell::maint::JournalRetry::Manual { .. }))
            ));
            for status in ["skipped", "disabled", "deferred"] {
                crate::shell::maint::record_journal_step(&mut app, &json!({"status":status}));
                assert!(app.shell.journals_failed.is_some());
            }
            let status = if stage == Stage::ImportFile {
                "processed"
            } else {
                "current"
            };
            start(&mut app, "Wallet");
            send_job(&mut app, stage, "ui.wallets.import_file", json!({}));
            on_job(
                &mut app,
                &reply(json!({"imported": 1, "journals": {"status":status}}), None),
            );
            assert_eq!(app.wallets.imports_done, 2);
            assert!(app.shell.journals_failed.is_none());
        }
    }

    #[test]
    fn a_refused_import_waits_for_the_answer_and_sends_it() {
        let mut app = crate::app::tests::quiet_app();
        start(&mut app, "River");
        send_job(
            &mut app,
            Stage::ImportFile,
            "ui.wallets.import_file",
            json!({"wallet": "w1", "source_format": "river_csv", "source_file": "/r.csv"}),
        );
        let error = json!({"code": "import_changed_rows", "message": "This export identifies 2 rows differently", "details":{"changed_rows_digest":"a".repeat(43),"reidentified": 2, "corrected": 0}});
        on_job(&mut app, &reply(Value::Null, Some(error)));
        assert!(st(&app).job.is_none());
        assert_eq!(st(&app).setup_error, None);
        let refused = st(&app).refused.clone().unwrap();
        assert_eq!(refused.refusal.reidentified, 2);
        answer_refusal(&mut app, crate::wallets::reimport::Answer::Skip);
        let (stage, kind, args) = sent(&app);
        assert_eq!(
            (stage, kind.as_str()),
            (Stage::ImportFile, "ui.wallets.import_file")
        );
        assert_eq!(args["changed_rows"], "skip");
        assert_eq!(args["changed_rows_digest"], "a".repeat(43));
        assert_eq!(args["wallet"], "w1");
        assert!(st(&app).refused.is_none());
        // Any other failure is shown as before.
        let mut app = crate::app::tests::quiet_app();
        start(&mut app, "River");
        send_job(
            &mut app,
            Stage::ImportFile,
            "ui.wallets.import_file",
            json!({}),
        );
        on_job(
            &mut app,
            &reply(
                Value::Null,
                Some(json!({"code": "validation", "message": "bad row"})),
            ),
        );
        assert_eq!(st(&app).setup_error.as_deref(), Some("bad row"));
        assert!(st(&app).refused.is_none());
    }

    fn previewed(app: &mut App, preview: Value) {
        on_job(app, &reply(preview, None));
    }

    #[test]
    fn a_check_with_a_token_imports_exactly_the_previewed_file_after_the_create() {
        let file = std::env::temp_dir().join(format!("kassiber-token-{}.csv", std::process::id()));
        std::fs::write(&file, "Type\n").unwrap();
        let path = file.to_string_lossy().into_owned();
        let mut app = cointracking(&path);
        submit(&mut app);
        previewed(
            &mut app,
            json!({"choice": true, "bitcoin_only": true, "other_assets": {"ETH": 3}, "preview_token": "tok"}),
        );
        let (stage, _, args) = sent(&app);
        assert_eq!(stage, Stage::Create);
        assert_eq!(
            (args["asset_scope"].as_str(), args["preview_token"].as_str()),
            (Some("crypto"), Some("tok"))
        );
        on_job(&mut app, &reply(json!({"id": "w"}), None));
        let (stage, kind, args) = sent(&app);
        assert_eq!(
            (stage, kind.as_str()),
            (Stage::ImportFile, "ui.wallets.import_file")
        );
        assert_eq!(args["preview_token"], "tok");
        assert_eq!(args["wallet"], "CoinTracking history");
        assert_eq!(args["source_file"], path.as_str());
        // The file changed after the check: that import says so, it is not retried.
        on_job(
            &mut app,
            &reply(
                Value::Null,
                Some(json!({"code": "import_preview_stale", "message": "changed"})),
            ),
        );
        assert_eq!(
            st(&app).setup_error.as_deref(),
            Some(
                "The file changed after the check and was not imported. Choose it again on the connection's page to import it."
            )
        );
        std::fs::remove_file(file).unwrap();
    }

    /// A coinos v3 export changed after Check: the create is refused once and the user checks
    /// again; the same refused request is not sent again.
    #[test]
    fn a_changed_coinos_export_asks_for_another_check() {
        let mut app = crate::app::tests::quiet_app();
        super::super::select_source_for_setup(&mut app, "coinos");
        let path = "/tmp/coinos-history.csv";
        app.wallets.add.coinos.file = rune::TextEdit::new(path);
        let plan = json!({"file": {"rows": 1, "preview_token": "tok"}, "wallets": [
            {"role": "coinosv3", "kind": "coinosv3", "label": "coinos v3 Spending"},
        ]});
        app.wallets.add.coinos.plan = Some((plan, (String::new(), path.to_owned())));
        submit(&mut app);
        let (stage, kind, args) = sent(&app);
        assert_eq!(
            (stage, kind.as_str()),
            (Stage::CoinosCreate, "ui.connections.coinos.create")
        );
        assert_eq!(args["preview_token"], "tok");
        let before = app.sent.len();
        on_job(
            &mut app,
            &reply(
                Value::Null,
                Some(json!({"code": "import_preview_stale", "message": "changed"})),
            ),
        );
        let kinds: Vec<&str> = app.sent[before..].iter().map(|(k, _)| k.as_str()).collect();
        // Only the dialog's own refreshes follow; the refused create is not sent again.
        assert_eq!(kinds, ["status", "ui.wallets.list"]);
        assert!(st(&app).job.is_none());
        assert!(app.wallets.add.coinos.plan.is_none());
        assert_eq!(
            st(&app).setup_error.as_deref(),
            Some(
                "The export changed after Check and nothing was added. Check again to see what it holds now."
            )
        );
    }

    #[test]
    fn a_changed_source_before_the_create_is_checked_again_once() {
        let file = std::env::temp_dir().join(format!("kassiber-stale-{}.csv", std::process::id()));
        std::fs::write(&file, "Type\n").unwrap();
        let mut app = cointracking(&file.to_string_lossy());
        submit(&mut app);
        previewed(
            &mut app,
            json!({"choice": true, "other_assets": {"ETH": 3}, "preview_token": "tok"}),
        );
        assert_eq!(sent(&app).0, Stage::Create);
        let stale = || {
            reply(
                Value::Null,
                Some(json!({"code": "import_preview_stale", "message": "changed"})),
            )
        };
        on_job(&mut app, &stale());
        assert_eq!(sent(&app).0, Stage::AssetPreview);
        assert!(st(&app).asset_notice.is_some());
        // It changed again: stop instead of checking forever.
        previewed(&mut app, json!({"choice": false, "preview_token": "tok2"}));
        assert_eq!(sent(&app).0, Stage::Create);
        on_job(&mut app, &stale());
        assert!(st(&app).job.is_none());
        assert_eq!(
            st(&app).setup_error,
            Some(t("connections:reimport.choice.keepsChanging"))
        );
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn the_scope_stands_when_the_file_is_imported_later() {
        let file = std::env::temp_dir().join(format!("kassiber-later-{}.csv", std::process::id()));
        std::fs::write(&file, "Type\n").unwrap();
        let mut app = cointracking(&file.to_string_lossy());
        stm(&mut app).form.sync_after = false;
        submit(&mut app);
        previewed(
            &mut app,
            json!({"choice": true, "other_assets": {"ETH": 3}, "preview_token": "tok"}),
        );
        let (stage, _, args) = sent(&app);
        assert_eq!(stage, Stage::Create);
        assert_eq!(args["asset_scope"], "crypto");
        assert!(args.get("preview_token").is_none());
        assert!(st(&app).job.as_ref().unwrap().import_after.is_none());
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn a_refusal_answers_only_for_the_inputs_it_was_refused_for() {
        let mut app = cointracking("/a.csv");
        start(&mut app, "History");
        send_job(
            &mut app,
            Stage::ImportFile,
            "ui.wallets.import_file",
            json!({"wallet": "w", "source_file": "/a.csv"}),
        );
        let error = json!({"code": "import_changed_rows", "message": "x", "details":{"changed_rows_digest":"a".repeat(43),"reidentified": 1, "corrected": 0}});
        on_job(&mut app, &reply(Value::Null, Some(error.clone())));
        // Another file on screen: the old answer is not sent.
        stm(&mut app).form.source_file = rune::TextEdit::new("/b.csv");
        answer_refusal(&mut app, crate::wallets::reimport::Answer::Skip);
        assert!(st(&app).job.is_none());
        // A change through the form's handlers drops the refusal.
        start(&mut app, "History");
        send_job(
            &mut app,
            Stage::ImportFile,
            "ui.wallets.import_file",
            json!({"wallet": "w", "source_file": "/b.csv"}),
        );
        on_job(&mut app, &reply(Value::Null, Some(error)));
        assert!(st(&app).refused.is_some());
        super::super::inputs_changed(&mut app);
        assert!(st(&app).refused.is_none());
    }
}
