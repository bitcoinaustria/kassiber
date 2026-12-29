//! Both views talk to the same daemon-owned process. Finding existing nodes
//! and starting a new one are separate actions. Polls only read cached progress.
use super::{
    fields as f,
    model::{BackendKind, BackendMode, set_text},
};
use crate::app::{App, Reply, Ticket};
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};
use rune::{El, Tx, col, row, text};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};

pub(crate) mod managed;

const URL: &str = "http://127.0.0.1:38329";
const REF: &str = "kassiber-core-v1";
const NAME: &str = "kassiber-core";
const TAG: &str = "node.control";

#[derive(Default)]
pub struct State {
    // The local name returned by this setup. Never persist it in preferences.
    pub(super) setup_backend: Option<String>,
    pub setup: bool,
    pub settings: bool,
    pub pruned: bool,
    pub(super) keep_running: bool,
    pub(super) sign_in: bool,
    // "More options" was opened (setup only; nothing is saved).
    pub(crate) more: bool,
    // The user picked space-saving or archive; until then the drive's free space picks.
    chose_mode: bool,
    login_error: bool,
    // Direct networking is a one-start exception, never a saved preference.
    pub(super) direct: bool,
    pub(super) existing_tor: bool,
    pub status: Value,
    pub(super) unknown: bool,
    /// Since when no status came back. The last one stands for a moment.
    silent: Option<f64>,
    pub(super) warned: bool,
    folder_error: bool,
    index_error: bool,
    // The answer in flight is the one to enabling the transaction index.
    enabling: bool,
    request: Option<Ticket>,
    pub(crate) next: f64,
    error: Option<String>,
    detect: Option<Ticket>,
    picker: Option<Arc<()>>,
    // The data folder the running or last search read; none searches Core's default folders.
    core_folder: Option<String>,
    candidates: Vec<Value>,
}

impl State {
    fn start_args(&mut self) -> Value {
        let mut args = json!({"confirm":true,"pruned":self.pruned,"download":self.status["installed"]!=true,
            "tor_only":!std::mem::take(&mut self.direct)});
        if std::mem::take(&mut self.keep_running) {
            args["background"] = json!(true);
        }
        if std::mem::take(&mut self.sign_in)
            && args["tor_only"] == true
            && !self.existing_tor
            && self.status["login_available"] == true
        {
            args["autostart"] = json!(true);
        }
        if let Some(id) = self.status["location_id"].as_str() {
            args["location_id"] = json!(id);
        }
        if args["tor_only"] == true && !self.existing_tor {
            args["tor_setup"] = json!(if self.status["tor_installed"] == true {
                "start"
            } else {
                "install"
            });
        }
        args
    }

    pub(super) fn peers(&self) -> String {
        t(
            if matches!(
                self.status["stage"].as_str(),
                Some("tor_download" | "tor_verifying" | "tor_connecting" | "tor_bridge")
            ) {
                "onboarding:node.torFirst"
            } else if self.status["tor_only"] == false {
                "onboarding:node.peers"
            } else {
                "onboarding:node.torPeers"
            },
        )
    }

    pub(super) fn clear_detection(&mut self) {
        self.core_folder = None;
        self.cancel_search();
    }

    pub(super) fn cancel_search(&mut self) {
        self.detect = None;
        self.picker = None;
        self.candidates.clear();
        self.error = None;
    }
}

pub(super) fn selected(form: &super::Form) -> bool {
    form.detected_ref() == Some(REF)
}

pub(super) fn in_progress(ui: &super::Ui) -> bool {
    ui.node.setup
        && (ui.node.request.is_some()
            || (ui.node.status["background"] != true
                && active(ui.node.status["stage"].as_str().unwrap_or(""))))
}

pub(crate) fn is_managed(id: &str, url: &str) -> bool {
    id == NAME && url == URL
}

pub(crate) fn attached(app: &App) -> bool {
    app.read("ui.backends.settings.list")
        .and_then(|v| v["backends"].as_array())
        .is_some_and(|rows| {
            rows.iter().any(|b| {
                b["kind"] == "bitcoinrpc"
                    && is_managed(
                        b["name"].as_str().unwrap_or_default(),
                        b["url"].as_str().unwrap_or_default(),
                    )
            })
        })
}

pub(super) fn active(stage: &str) -> bool {
    matches!(
        stage,
        "checking_tor"
            | "tor_download"
            | "tor_verifying"
            | "tor_connecting"
            | "tor_bridge"
            | "starting"
            | "downloading"
            | "verifying"
            | "syncing"
            | "synced"
            | "stopping"
    )
}

fn ask(app: &mut App, kind: &str, args: Value) {
    let ticket = app.send_ticket(kind, args, TAG);
    app.onboarding.node.request = Some(ticket);
}

pub fn open(app: &mut App) {
    super::reset_test(app);
    app.onboarding.node.direct = false;
    app.onboarding.node.keep_running = false;
    app.onboarding.node.sign_in = false;
    app.onboarding.node.warned = false;
    app.onboarding.node.setup = true;
    app.onboarding.node.error = None;
    app.onboarding.node.detect = None;
    app.onboarding.form.backend_mode = None;
    app.onboarding.form.core_ref = None;
    refresh(app);
}

fn refresh(app: &mut App) {
    if app.onboarding.node.request.is_none() {
        ask(app, "ui.node.status", json!({}));
    }
}

pub(super) fn prime(app: &mut App) {
    refresh(app);
    super::pump_until(
        app,
        |a| a.onboarding.node.request.is_none(),
        Duration::from_secs(3),
    );
}

fn start(app: &mut App) {
    let node = &mut app.onboarding.node;
    if !can_start(node) {
        return;
    }
    if low_space(node) && !node.warned {
        node.warned = true;
        return;
    }
    node.warned = false;
    node.login_error = false;
    let args = node.start_args();
    app.onboarding.node.error = None;
    ask(app, "ui.node.start", args);
}

fn can_start(n: &State) -> bool {
    let stage = n.status["stage"].as_str().unwrap_or("");
    !n.unknown
        && !n.folder_error
        && n.request.is_none()
        && !stage.is_empty()
        && !active(stage)
        && !matches!(stage, "drive" | "unsupported")
}

/// Free space (GB) a full archive and a space-saving node need, as the setup copy says.
const ARCHIVE_GB: u64 = 1000;
const PRUNED_GB: u64 = 50;

fn low_space(node: &State) -> bool {
    node.status["pruned"].is_null()
        && node.status["available_gb"]
            .as_u64()
            .is_some_and(|gb| gb < if node.pruned { PRUNED_GB } else { ARCHIVE_GB })
}

fn stop(app: &mut App) {
    ask(app, "ui.node.stop", json!({}));
}

fn attach(app: &mut App) {
    let args = json!({"name":NAME,"kind":"bitcoinrpc","url":URL,"credential_ref":REF,"chain":"bitcoin","network":"main"});
    ask(app, "ui.backends.create", args);
}

fn choose(app: &mut App, url: &str, reference: &str) {
    let name = crate::core_rpc::available_name(app, "Bitcoin Core");
    let folder = app.onboarding.node.core_folder.clone();
    app.onboarding.node.clear_detection();
    app.onboarding.reveal.remove("corePassword");
    let form = &mut app.onboarding.form;
    form.rpc = Default::default();
    form.backend_mode = Some(BackendMode::Custom);
    form.backend_kind = BackendKind::BitcoinRpc;
    if reference == REF {
        set_text(&mut form.backend_name, NAME);
    } else if form.backend_name.text.trim().is_empty()
        || (!app.onboarding.named_server
            && form.backend_name.text == t("connections:add.core.localName"))
    {
        set_text(&mut form.backend_name, &name);
    }
    set_text(&mut form.backend_url, url);
    form.use_proxy = false;
    form.core_ref = Some((url.into(), reference.into()));
    form.core_folder = (reference != REF).then_some(folder).flatten();
    super::reset_test(app);
}

impl State {
    /// The lock or another book dropped the answer: the next look asks again.
    pub(crate) fn forget_request(&mut self, clock: f64) {
        self.detect = None;
        if self.request.take().is_some() {
            self.enabling = false;
            self.silent.get_or_insert(clock);
            self.next = 0.0;
        }
    }
}

/// Seconds without a status before the screen says so. It keeps asking either way.
const SILENCE: f64 = 20.0;

pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let n = &app.onboarding.node;
    let monitoring = crate::core_status::visible(app) && attached(app);
    let visible = monitoring
        || (n.setup && super::shows(app))
        || (n.settings
            && app.shell.settings_open
            && crate::settings::current(app) == crate::settings::BITCOIN);
    if !visible
        || app.locked
        || n.request.is_some()
        || !(n.silent.is_some()
            || active(n.status["stage"].as_str().unwrap_or(""))
            || (monitoring && n.status.is_null() && n.error.is_none()))
    {
        return false;
    }
    if app.clock >= n.next {
        refresh(app);
    } else {
        tx.wake_after(Duration::from_secs_f64(n.next - app.clock));
    }
    false
}

pub fn reply(app: &mut App, tag: &str, r: &Reply) {
    if tag != TAG {
        return;
    }
    if app
        .onboarding
        .node
        .detect
        .as_ref()
        .is_some_and(|ticket| ticket.answers(app))
    {
        let node = &mut app.onboarding.node;
        node.detect = None;
        if app.onboarding.step != 1
            || !app.onboarding.form.manual_core()
            || app.onboarding.submitting
        {
            return;
        }
        let candidates = crate::core_rpc::file_candidates(r, "main");
        if let [only] = candidates.as_slice() {
            apply_files(app, only);
        } else {
            node.candidates = candidates;
        }
        return;
    }
    if !app
        .onboarding
        .node
        .request
        .as_ref()
        .is_some_and(|ticket| ticket.answers(app))
    {
        return;
    }
    let n = &mut app.onboarding.node;
    n.request = None;
    n.enabling = false;
    if r.error.is_some() {
        if r.kind == "ui.node.enable_txindex" {
            n.index_error = true;
            n.status["txindex_offer"] = Value::Null;
            n.next = app.clock;
            return;
        }
        if r.kind == "ui.node.login" || r.error_detail["code"] == "node_login" {
            n.login_error = true;
            return;
        }
        if r.kind == "ui.node.location" {
            n.folder_error = true;
            return;
        }
        n.error = Some(t(if r.error_detail["code"] == "network_egress_disabled" {
            "onboarding:node.offline"
        } else {
            "onboarding:node.failed"
        }));
        if r.kind == "ui.node.status" {
            // A failed local read cannot prove that the process has stopped.
            let since = *n.silent.get_or_insert(app.clock);
            n.unknown |= app.clock - since >= SILENCE;
            n.next = app.clock + 3.0;
            n.error = None;
        }
        return;
    }
    if r.kind == "ui.backends.create" {
        n.error = None;
        crate::settings::refresh_backends(app);
        return;
    }
    if matches!(
        r.kind.as_str(),
        "ui.node.stop" | "ui.node.status" | "ui.node.location"
    ) {
        n.error = None;
        n.folder_error = false;
    }
    if r.kind == "ui.node.login" {
        n.login_error = false;
        n.sign_in = false;
    }
    n.unknown = false;
    n.silent = None;
    n.status = r.data.clone();
    if r.kind == "ui.node.status" || n.status["txindex"] != "absent" {
        n.index_error = false;
    }
    if let Some(p) = r.data["pruned"].as_bool() {
        n.pruned = p;
    } else if !n.chose_mode
        && !active(r.data["stage"].as_str().unwrap_or(""))
        && let Some(gb) = r.data["available_gb"].as_u64()
    {
        // Too small a drive for a full archive: space-saving is the starting choice. Only on
        // the stopped configuration screen: a running start keeps the mode it was sent with.
        n.pruned = gb < ARCHIVE_GB;
    }
    let stage = r.data["stage"].as_str().unwrap_or("");
    n.next = app.clock
        + if matches!(
            stage,
            "checking_tor"
                | "tor_download"
                | "tor_verifying"
                | "tor_connecting"
                | "tor_bridge"
                | "starting"
                | "downloading"
                | "verifying"
                | "stopping"
        ) {
            0.6
        } else {
            4.0
        };
    if n.setup && super::shows(app) {
        if active(stage) && !matches!(stage, "checking_tor" | "stopping") {
            if app.onboarding.form.core_ref.is_none() {
                choose(app, URL, REF);
            }
        } else if matches!(stage, "stopping" | "stopped") && !app.onboarding.submitting {
            if selected(&app.onboarding.form) {
                set_text(&mut app.onboarding.form.backend_name, "");
                set_text(&mut app.onboarding.form.backend_url, "");
            }
            app.onboarding.form.backend_mode = None;
            app.onboarding.form.core_ref = None;
        }
    }
}

fn action(tk: &Tk, key: &str, label: &str, enabled: bool, press: fn(&mut App)) -> El {
    let b = button(
        tk,
        key,
        if matches!(
            key,
            "node-start" | "node-enable-index" | "node-check-drive" | "node-credentials"
        ) {
            Variant::Default
        } else {
            Variant::Outline
        },
        Size::Sm,
        None,
        &t(label),
        enabled,
    );
    if enabled { b.on_press(press) } else { b }
}
fn note(tk: &Tk, label: &str) -> El {
    text(label.to_owned())
        .font(tk.tsm(400.0).lh(tk.r(1.3)))
        .color(f::ink(tk).ink2)
        .wrap()
}

/// A quiet text action: a choice's secondary option, or a disclosure.
fn link(tk: &Tk, key: &str, label: &str, enabled: bool, press: fn(&mut App)) -> El {
    let b = button(
        tk,
        key,
        Variant::Link,
        Size::Sm,
        Some(&I::CHEVRON_RIGHT),
        &t(label),
        enabled,
    );
    if enabled { b.on_press(press) } else { b }
}

pub(super) fn search(a: &mut App, folder: Option<String>) {
    if a.onboarding.previous_locked
        || !a.onboarding.form.manual_core()
        || a.onboarding.test == super::Test::Testing
    {
        return;
    }
    if a.onboarding.form.custom_endpoint() != crate::core_rpc::default_url("main") {
        // A selected folder may supply a path, but must not redirect a custom endpoint.
        return;
    }
    let args = match &folder {
        Some(folder) => json!({"core_folder": folder}),
        None => json!({}),
    };
    let ticket = a.send_ticket(crate::core_rpc::FILES, args, TAG);
    let node = &mut a.onboarding.node;
    node.clear_detection();
    node.core_folder = folder;
    node.detect = Some(ticket);
}

fn apply_files(a: &mut App, candidate: &Value) {
    let Some(url) = candidate["url"].as_str() else {
        return;
    };
    if let Some(path) = candidate["cookiefile"].as_str() {
        set_text(&mut a.onboarding.form.backend_url, url);
        super::rpc::use_cookie(a, path.to_owned());
    } else if let Some(reference) = candidate["credential_ref"].as_str() {
        choose(a, url, reference);
    }
}

pub(super) fn picker(a: &mut App) -> Arc<()> {
    a.onboarding.node.cancel_search();
    let token = Arc::new(());
    a.onboarding.node.picker = Some(token.clone());
    token
}

pub(super) fn current_picker(a: &App, token: &Arc<()>) -> bool {
    let ui = &a.onboarding;
    super::shows(a)
        && ui.step == 1
        && !ui.submitting
        && ui.form.manual_core()
        && ui
            .node
            .picker
            .as_ref()
            .is_some_and(|p| Arc::ptr_eq(p, token))
}

pub(super) fn pick_core_folder(a: &mut App, tx: &mut Tx) {
    let token = picker(a);
    tx.open_folder(
        rune::FileDialogOptions {
            title: t("connections:add.core.pickDataTitle"),
            add_to_recent: false,
            ..Default::default()
        },
        move |a: &mut App, result: rune::FileDialogResult, _: &mut Tx| {
            if current_picker(a, &token)
                && let Ok(Some(path)) = result
                && let Some(file) = crate::core_rpc::cookie_in(&path, "main").to_str()
            {
                super::rpc::use_cookie(a, file.to_owned());
                search(a, path.to_str().map(str::to_owned));
            }
        },
    );
}

pub fn detect(app: &App, tk: &Tk) -> Option<El> {
    if app.onboarding.form.detected_ref().is_some() {
        return Some(f::note(tk, &I::KEY_ROUND, &t("onboarding:node.detected")));
    }
    let candidates = &app.onboarding.node.candidates;
    if candidates.is_empty() {
        return None;
    }
    let mut list = col().w_full().gap(tk.r(0.5));
    for (i, candidate) in candidates.iter().enumerate() {
        let c = candidate.clone();
        let url = c["url"].as_str().unwrap_or_default();
        list = list
            .child(
                row().child(
                    button(
                        tk,
                        format!("onb-core-{i}"),
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &tr("onboarding:node.use", &[("url", url)]),
                        true,
                    )
                    .on_press(move |a: &mut App| apply_files(a, &c)),
                ),
            )
            .child(note(tk, &crate::core_rpc::file_label(candidate)));
    }
    Some(list)
}

fn status_text(stage: &str, pct: u64) -> String {
    match stage {
        "tor_download" => tr(
            "onboarding:node.torDownload",
            &[("percent", &pct.to_string())],
        ),
        "tor_verifying" => t("onboarding:node.torVerify"),
        "tor_bridge" => tr(
            "onboarding:node.torBridge",
            &[("percent", &pct.to_string())],
        ),
        "tor_connecting" if pct == 5 => t("onboarding:node.torRelay"),
        "tor_connecting" => tr(
            "onboarding:node.torConnect",
            &[("percent", &pct.to_string())],
        ),
        "tor_missing" | "tor_download_failed" => t("onboarding:node.torDownloadFailed"),
        "tor_failed" => t("onboarding:node.torFailed"),
        "tor_timeout" => t("onboarding:node.torTimeout"),
        "tor_verification" => t("onboarding:node.torInvalid"),
        "downloading" => tr(
            "onboarding:node.downloading",
            &[("percent", &pct.to_string())],
        ),
        "syncing" if pct == 0 => t("onboarding:node.initialSync"),
        "syncing" => tr("onboarding:node.syncing", &[("percent", &pct.to_string())]),
        "synced" => t("onboarding:node.synced"),
        "verifying" => t("onboarding:node.verifying"),
        "checking_tor" => t("onboarding:node.checkTor"),
        "starting" => t("onboarding:node.starting"),
        "stopping" => t("onboarding:node.stopping"),
        "stopped" => t("onboarding:node.stopped"),
        "storage" => t("onboarding:node.storageError"),
        "drive" => t("onboarding:node.driveMissing"),
        "missing" => t("onboarding:node.missing"),
        "in_use" => t("onboarding:node.inUse"),
        "wrong_chain" => t("onboarding:node.wrongChain"),
        "verification" => t("onboarding:node.invalid"),
        "unsupported" => t("onboarding:node.unsupported"),
        "download" => t("onboarding:node.downloadFailed"),
        "tor" => t("onboarding:node.torUnavailable"),
        "offline" => t("onboarding:node.offline"),
        "exited" | "busy" => t("onboarding:node.exited"),
        _ => t("onboarding:node.idle"),
    }
}

pub(super) fn running(n: &State) -> bool {
    !n.unknown
        && n.error.is_none()
        && active(n.status["stage"].as_str().unwrap_or(""))
        && n.status["stage"] != "stopping"
}

pub(crate) fn status(n: &State) -> String {
    if n.unknown {
        return t("onboarding:node.unknown");
    }
    if n.status.is_null() && n.error.is_none() {
        return t("connections:add.core.checking");
    }
    if n.status["txindex"] == "restarting" {
        return t("connections:add.core.restartTitle");
    }
    n.error.clone().unwrap_or_else(|| {
        let message = status_text(
            n.status["stage"].as_str().unwrap_or("idle"),
            n.status["percent"].as_u64().unwrap_or_default(),
        );
        if n.status["background"] == true && running(n) {
            format!("{message} · {}", t("onboarding:node.inBackground"))
        } else {
            message
        }
    })
}

// Additional books keep the folder's default, which may be a different server.
fn pending_rpc(app: &App) -> Option<&Value> {
    if app.locked
        || app
            .onboarding
            .identity
            .as_ref()?
            .backend_setup_mode
            .as_deref()
            != Some("custom")
    {
        return None;
    }
    app.read("ui.backends.settings.list")?["backends"]
        .as_array()?
        .iter()
        .find(|row| {
            app.onboarding
                .node
                .setup_backend
                .as_deref()
                .map_or_else(|| row["is_default"] == true, |name| row["name"] == name)
                && row["kind"] == "bitcoinrpc"
                && row["chain"] == "bitcoin"
                && row["network"] == "main"
                && row["url"] != URL
                && row["has_cookiefile"] == false
                && crate::settings::model::auth_label(row) == "none"
        })
}

pub(crate) fn has_next_action(app: &App) -> bool {
    pending_rpc(app).is_some()
}

pub(super) fn add_credentials(app: &mut App) {
    let Some(row) = pending_rpc(app) else { return };
    let backend = crate::settings::model::backend_from_row(row);
    if crate::settings::open_index(app, crate::settings::BITCOIN) {
        crate::settings::backend::open_rpc_credentials(app, &backend);
    }
}

pub fn overview(app: &App, tk: &Tk) -> Option<El> {
    if app.locked {
        return None;
    }
    pending_rpc(app)?;
    Some(
        banner(
            tk,
            t("onboarding:node.rpcNext"),
            t("onboarding:node.rpcDetail"),
            false,
        )
        .child(action(
            tk,
            "node-credentials",
            "onboarding:node.rpcAction",
            !crate::wallets::add::submitting(app),
            add_credentials,
        )),
    )
}

fn banner(tk: &Tk, status: String, detail: String, running: bool) -> El {
    let info = col()
        .min_w(0.)
        .grow(1.)
        .gap(tk.r(0.25))
        .child(text(status).font(tk.tsm(500.)).color(tk.fg).wrap())
        .child(
            text(detail)
                .font(tk.txs(400.))
                .color(f::ink(tk).ink2)
                .wrap(),
        );
    row()
        .key("node-summary")
        .w_full()
        .gap(tk.r(0.75))
        .center_y()
        .padding(tk.r(0.875))
        .radius(tk.r(0.75))
        .fill(tk.card)
        .border(1., tk.border)
        .child(crate::ui::ic(
            if running {
                &I::DATABASE
            } else {
                &I::CIRCLE_HELP
            },
            tk.r(1.1),
            if running { tk.good.text } else { tk.warn.text },
        ))
        .child(info)
}

fn has_bitcoin_wallet(snapshot: &crate::model::Snapshot) -> bool {
    snapshot.connections.iter().any(|c| {
        !c.deprecated
            && matches!(c.chain.as_str(), "" | "bitcoin")
            && c.network
                .as_deref()
                .is_none_or(|n| matches!(n, "" | "main" | "mainnet"))
            && matches!(
                c.kind.as_str(),
                "descriptor" | "address" | "xpub" | "samourai" | "silent-payment"
            )
    })
}

pub(super) fn summary(app: &App, tk: &Tk) -> El {
    let n = &app.onboarding.node;
    let stage = n.status["stage"].as_str().unwrap_or("idle");
    let status = status(n);
    let needs_wallet = app.snapshot().is_some_and(|s| !has_bitcoin_wallet(s));

    let restarting = n.status["txindex"] == "restarting";
    let ready = running(n) && stage == "synced" && !restarting;
    let detail = t(if n.unknown {
        "onboarding:node.checkStatus"
    } else if stage == "drive" {
        "onboarding:node.driveResume"
    } else if !running(n) {
        "onboarding:node.resume"
    } else if ready && needs_wallet {
        "onboarding:node.addHint"
    } else if ready {
        "onboarding:node.scan"
    } else {
        "onboarding:node.finishImport"
    });
    let detail = match n.status["txindex"].as_str() {
        Some("restarting") => t("connections:add.core.restarting"),
        Some("building") => t("connections:add.core.indexing"),
        _ => detail,
    };
    banner(tk, status, detail, running(n) && !restarting).child(action(
        tk,
        "node-open",
        "onboarding:node.controls",
        !app.onboarding.submitting,
        |a| {
            if a.onboarding.step > 1 {
                super::jump(a, 1);
            } else {
                a.onboarding.step = 1;
            }
            refresh(a);
        },
    ))
}

pub(super) fn preview(app: &mut App, stage: &str) {
    let n = &mut app.onboarding.node;
    n.setup = true;
    n.status = json!({"stage":stage,"percent":37,"installed":stage!="downloading","pruned":false});
    n.next = app.clock + 3600.;
    choose(app, URL, REF);
}

pub(super) fn back_to_choices(a: &mut App) {
    if in_progress(&a.onboarding) {
        return;
    }
    let ui = &mut a.onboarding;
    if ui.node.setup {
        if selected(&ui.form) {
            set_text(&mut ui.form.backend_url, "");
            set_text(&mut ui.form.backend_name, "");
        }
        ui.form.core_ref = None;
    }
    ui.node.setup = false;
    ui.node.more = false;
    ui.node.chose_mode = false;
    ui.node.clear_detection();
    ui.form.backend_mode = None;
    super::rpc::reset_login(a);
}

pub(super) fn other_connections(tk: &Tk, enabled: bool) -> El {
    let b = button(
        tk,
        "onb-other",
        Variant::Ghost,
        Size::Sm,
        Some(&I::ARROW_LEFT),
        &t("onboarding:node.back"),
        enabled,
    );
    row().child(if enabled {
        b.on_press(back_to_choices)
    } else {
        b
    })
}

fn select_folder(a: &mut App, folder: Option<&str>) {
    let node = &mut a.onboarding.node;
    if node.request.is_some() || saved(node) || active(node.status["stage"].as_str().unwrap_or(""))
    {
        return;
    }
    node.warned = false;
    node.error = None;
    ask(a, "ui.node.location", json!({"folder":folder}));
}

fn pick_folder(a: &mut App, tx: &mut Tx) {
    let settings = !super::shows(a);
    tx.open_folder(
        rune::FileDialogOptions {
            title: t("onboarding:node.pickTitle"),
            ..Default::default()
        },
        move |a: &mut App, result: rune::FileDialogResult, _: &mut Tx| {
            let visible = if settings {
                !a.locked
                    && a.shell.settings_open
                    && a.onboarding.node.settings
                    && crate::settings::current(a) == crate::settings::BITCOIN
            } else {
                super::shows(a) && a.onboarding.node.setup && a.onboarding.step == 1
            };
            if !visible || a.onboarding.submitting {
                return;
            }
            match result {
                Ok(None) => (),
                Ok(Some(p)) if p.to_str().is_some() => select_folder(a, p.to_str()),
                _ => a.onboarding.node.folder_error = true,
            }
        },
    );
}

fn storage_row(n: &State, tk: &Tk, editable: bool) -> El {
    let enabled = n.request.is_none() && n.status.is_object();
    let custom = n.status["location_id"].is_string();
    // The folder, how much room its drive has, and quiet links to change it.
    let i = f::ink(tk);
    let mut info = col().min_w(0.).grow(1.).gap(tk.r(0.125));
    info = match n.status["data_dir"].as_str() {
        Some(path) => info.child(
            text(path.to_owned())
                .font(tk.tsm(400.0))
                .color(i.ink)
                .wrap_anywhere(),
        ),
        None => info.child(f::row_title(tk, &t("onboarding:node.data"))),
    };
    if let Some(gb) = n.status["available_gb"].as_u64() {
        info = info.child(
            text(tr("onboarding:node.free", &[("gb", &gb.to_string())]))
                .font(tk.txs(400.0).lh(tk.r(1.125)))
                .color(i.ink3),
        );
    }
    let mut line = row()
        .key("node-data-line")
        .w_full()
        .gap(tk.r(1.0))
        .center_y()
        .child(info);
    if editable {
        let pick = button(
            tk,
            "node-folder",
            Variant::Link,
            Size::Sm,
            Some(&I::FOLDER),
            &t("onboarding:node.pick"),
            enabled,
        );
        line = line.child(if enabled {
            pick.on_press(pick_folder)
        } else {
            pick
        });
        if custom || n.folder_error {
            line = line.child(link(
                tk,
                "node-default",
                "onboarding:node.defaultFolder",
                enabled,
                |a| select_folder(a, None),
            ));
        }
    }
    let mut area = col().w_full().gap(tk.r(0.375)).child(line);
    if n.folder_error {
        area = area.child(note(tk, &t("onboarding:node.folderError")).color(tk.warn.text));
    } else if custom && n.status["stage"] != "drive" {
        area = area.child(f::check_desc(tk, &t("onboarding:node.external")));
    }
    area.key("node-storage")
}

/// Whether a first start fixed the folder and how many blocks it keeps. A picked
/// folder that already holds a node reports its mode before that.
fn saved(n: &State) -> bool {
    !n.status["pruned"].is_null() && n.status["configured"] != false
}

fn login_ready(n: &State) -> bool {
    n.status["installed"] == true
        && n.status["tor_installed"] == true
        && saved(n)
        && !matches!(
            n.status["stage"].as_str(),
            Some(
                "checking_tor"
                    | "downloading"
                    | "verifying"
                    | "tor_download"
                    | "tor_connecting"
                    | "tor_bridge"
                    | "tor_verifying"
                    | "starting"
            )
        )
}

/// Whether starting at sign-in can be chosen, or was.
fn login_offered(n: &State, running: bool) -> bool {
    n.status["autostart"] == true
        || (n.status["login_available"] == true
            && (login_ready(n)
                || (!running && !n.direct && !n.existing_tor && n.status["stage"] != "drive")))
}

fn toggle_keep(a: &mut App) {
    let n = &mut a.onboarding.node;
    if n.request.is_none() {
        n.keep_running ^= true;
    }
}

fn toggle_login(a: &mut App) {
    let n = &mut a.onboarding.node;
    if n.request.is_some() {
        return;
    }
    n.login_error = false;
    let saved = n.status["autostart"] == true;
    if saved || login_ready(n) {
        ask(a, "ui.node.login", json!({"enabled":!saved}));
    } else {
        n.sign_in ^= true;
    }
}

fn options(n: &State, tk: &Tk, running: bool) -> El {
    let mut group = row()
        .key("node-lifetime")
        .w_full()
        .gap(tk.r(1.))
        .items_start();
    if !running && n.status["stage"] != "drive" {
        group = group.child(col().min_w(0.).grow(1.).w(0.).child(f::check_row(
            tk,
            "node-keep",
            n.keep_running,
            &t("onboarding:node.keep"),
            f::check_desc(tk, &t("onboarding:node.keepHint")),
            toggle_keep,
        )));
    }
    if login_offered(n, running) {
        group = group.child(
            col()
                .key("node-login-choice")
                .min_w(0.)
                .grow(1.)
                .w(0.)
                .child(f::check_row(
                    tk,
                    "node-login",
                    n.status["autostart"] == true || n.sign_in,
                    &t("onboarding:node.login"),
                    f::check_desc(tk, &t("onboarding:node.loginHint")),
                    toggle_login,
                )),
        );
    }
    let mut area = col()
        .key("node-options")
        .w_full()
        .gap(tk.r(0.375))
        .child(group);
    if n.login_error {
        area = area.child(note(tk, &t("onboarding:node.loginError")).color(tk.warn.text));
    }
    area
}

/// What the chosen route to the Bitcoin network means before a start.
fn route_hint(n: &State) -> &'static str {
    if n.direct {
        "onboarding:node.directHint"
    } else if n.existing_tor {
        "onboarding:node.torHint"
    } else if n.status["tor_installed"] == true {
        "onboarding:node.torReady"
    } else {
        "onboarding:node.torSetup"
    }
}

fn tor_source(n: &State, tk: &Tk, enabled: bool) -> El {
    link(
        tk,
        "node-tor-source",
        if n.existing_tor {
            "onboarding:node.torAutomatic"
        } else {
            "onboarding:node.torExisting"
        },
        enabled,
        |a| {
            let node = &mut a.onboarding.node;
            node.existing_tor ^= true;
            node.sign_in = false;
            node.warned = false;
        },
    )
}

fn tor_switch(n: &State, tk: &Tk, enabled: bool) -> El {
    crate::settings::controls::switch(
        tk,
        "node-tor-only",
        !n.direct,
        &t("onboarding:node.torOnly"),
        enabled,
        |a: &mut App, on: bool| {
            let n = &mut a.onboarding.node;
            if n.request.is_none() {
                n.direct = !on;
                n.sign_in = false;
                n.warned = false;
            }
        },
    )
}

fn has_meter(stage: &str) -> bool {
    matches!(
        stage,
        "syncing" | "downloading" | "tor_connecting" | "tor_bridge" | "tor_download"
    )
}

fn meter(tk: &Tk, pct: u64) -> El {
    row()
        .w_full()
        .key("node-meter")
        .h(5.)
        .radius(tk.r(0.25))
        .fill(tk.border)
        .child(
            rune::el()
                .h(5.)
                .grow(pct as f32)
                .radius(tk.r(0.25))
                .fill(tk.good.text),
        )
        .child(rune::el().grow(100. - pct as f32))
}

fn offer(a: &App) -> Option<&str> {
    let n = &a.onboarding.node;
    if a.locked
        || a.demo.active.is_some()
        || a.demo.preview
        || crate::shell::offline(a)
        || a.read("ui.network.offline")?["offline"] != false
        || n.unknown
        || n.status["stage"] != "synced"
        || n.status["txindex"] != "absent"
        || n.status["background"] != false
        || n.status["pruned"] != false
        || !n.status["txindex_min_gb"].is_u64()
    {
        return None;
    }
    n.status["txindex_offer"].as_str().filter(|s| !s.is_empty())
}

fn enable_index(a: &mut App) {
    if a.onboarding.node.request.is_some() {
        return;
    }
    let Some(token) = offer(a) else {
        return;
    };
    let args = json!({"confirm":true,"token":token});
    a.onboarding.node.index_error = false;
    a.onboarding.node.status["txindex_offer"] = Value::Null;
    a.onboarding.node.enabling = true;
    ask(a, "ui.node.enable_txindex", args);
}

/// The setup form: the wizard's step, and in Settings a folder without a node yet. A node that
/// runs or was set up before is the card in [`managed`].
pub fn panel(app: &App, tk: &Tk, settings: bool, has_backend: bool) -> El {
    let n = &app.onboarding.node;
    let stage = n.status["stage"].as_str().unwrap_or("idle");
    let running = active(stage);
    let restarting = n.status["txindex"] == "restarting";
    let enabled = n.request.is_none() && !restarting;
    let mut content = col().w_full().gap(tk.r(0.875));
    if settings && !has_backend {
        let head = row()
            .w_full()
            .center_y()
            .justify_between()
            .child(f::row_title(tk, &t("onboarding:node.manage")))
            .child(action(
                tk,
                "node-collapse",
                "onboarding:node.hide",
                true,
                |a| {
                    a.onboarding.node.settings = false;
                },
            ));
        content = content.child(head);
    }
    if n.unknown {
        let mut controls = row().gap(tk.r(0.5)).child(action(
            tk,
            "node-retry",
            "onboarding:node.refresh",
            enabled,
            refresh,
        ));
        if running {
            controls = controls.child(action(
                tk,
                "node-stop",
                if settings || n.status["background"] == true {
                    "onboarding:node.stop"
                } else {
                    "onboarding:node.stopChange"
                },
                enabled,
                stop,
            ));
        }
        let mut body = content.child(note(tk, &status(n)).color(tk.warn.text));
        if let Some(error) = &n.error {
            body = body.child(note(tk, error));
        }
        return body.child(controls);
    }
    let installed = n.status["installed"] == true;
    // In Settings the panel is a card under its own heading; in setup it is the step itself,
    // open like the others.
    let mut card = if settings && has_backend {
        col().w_full().gap(tk.r(0.5))
    } else if settings {
        let title = match n.status["version"].as_str() {
            Some(version) => tr("onboarding:node.coreVersion", &[("version", version)]),
            None => t("onboarding:node.core"),
        };
        col()
            .w_full()
            .gap(tk.r(0.625))
            .padding(tk.r(1.0))
            .radius(tk.r(0.75))
            .border(1., tk.border)
            .fill(tk.card)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(tk.r(0.5))
                    .child(crate::ui::ic(&I::DATABASE, tk.r(1.1), tk.good.text))
                    .child(f::row_title(tk, &title)),
            )
    } else {
        col().w_full().gap(tk.r(1.0))
    };
    if stage == "unsupported" {
        return content.child(card.child(note(tk, &status(n)).key("node-unavailable")));
    }
    let editable = !running && !saved(n);
    // The folder already holds a node, which keeps its own block history setting.
    let existing = n.status["existing"] == true;
    if stage == "drive" {
        card = card
            .child(
                note(tk, &status(n))
                    .color(tk.warn.text)
                    .key("node-drive-unavailable"),
            )
            .child(storage_row(n, tk, editable))
            .child(note(tk, &t("onboarding:node.driveResume")).key("node-drive-help"))
            .child(options(n, tk, true));
        if settings || selected(&app.onboarding.form) {
            card = card.child(row().key("node-drive-actions").child(check_drive(n, tk)));
        }
        return content.child(card);
    }
    if !running {
        card = card.child(
            note(
                tk,
                &t(if installed {
                    "onboarding:node.restartHelp"
                } else if existing {
                    "onboarding:node.existingHelp"
                } else {
                    "onboarding:node.installHelp"
                }),
            )
            .key("node-help"),
        );
    }
    // Live state first: what Core is doing, then how far.
    let obsolete_error = (stage == "tor" && (n.direct || !n.existing_tor))
        || (!running && stage.starts_with("tor_") && (n.direct || n.existing_tor));
    if restarting {
        card = card
            .child(
                note(tk, &t("connections:add.core.restartTitle"))
                    .key("node-status")
                    .color(tk.fg),
            )
            .child(note(tk, &t("connections:add.core.restarting")));
    } else if stage != "idle" && !obsolete_error {
        let pct = n.status["percent"].as_u64().unwrap_or_default();
        card = card.child(
            note(tk, &status_text(stage, pct))
                .key("node-status")
                .color(if running { tk.fg } else { tk.warn.text }),
        );
        if has_meter(stage) {
            card = card.child(meter(tk, pct));
        }
    }
    if running {
        let mode = t(if n.pruned {
            "onboarding:node.shortPruned"
        } else {
            "onboarding:node.shortArchive"
        });
        card = card.child(note(tk, &format!("{} · {mode}", n.peers())).key("node-peers"));
        if n.status["location_id"].is_string() {
            card = card.child(storage_row(n, tk, editable));
        }
    } else {
        // Disk space: how much Core keeps, then where.
        let mut disk = col().w_full().gap(tk.r(0.75));
        if editable && !existing {
            disk = disk.child(
                col()
                    .key("node-pruning")
                    .w_full()
                    .gap(tk.r(0.5))
                    .role("radiogroup")
                    .label(t("onboarding:node.modeHeading"))
                    .child(f::choice(
                        tk,
                        f::Choice {
                            key: "node-prune",
                            active: n.pruned,
                            glyph: None,
                            title: t("onboarding:node.modePruned"),
                            description: t("onboarding:node.prunedHint"),
                            detail: None,
                            network: None,
                            warning: false,
                            on_press: |a| {
                                let n = &mut a.onboarding.node;
                                if n.request.is_none() {
                                    n.pruned = true;
                                    n.chose_mode = true;
                                    n.warned = false;
                                }
                            },
                        },
                        vec![],
                    ))
                    .child(f::choice(
                        tk,
                        f::Choice {
                            key: "node-archive",
                            active: !n.pruned,
                            glyph: None,
                            title: t("onboarding:node.modeArchive"),
                            description: t("onboarding:node.archiveHint"),
                            detail: None,
                            network: None,
                            warning: false,
                            on_press: |a| {
                                let n = &mut a.onboarding.node;
                                if n.request.is_none() {
                                    n.pruned = false;
                                    n.chose_mode = true;
                                    n.warned = false;
                                }
                            },
                        },
                        vec![],
                    )),
            );
        } else {
            disk = disk.child(
                note(
                    tk,
                    &t(match (existing, n.pruned) {
                        (true, true) => "onboarding:node.existingPruned",
                        (true, false) => "onboarding:node.existingArchive",
                        (false, true) => "onboarding:node.prunedHint",
                        (false, false) => "onboarding:node.archiveHint",
                    }),
                )
                .key("node-saved-mode"),
            );
        }
        disk = disk.child(storage_row(n, tk, editable));
        if editable && low_space(n) {
            let message = t(if n.pruned {
                "onboarding:node.lowPruned"
            } else {
                "onboarding:node.lowArchive"
            });
            disk = disk.child(note(tk, &message).color(tk.warn.text).key("node-space"));
            if n.warned {
                disk = disk.child(
                    note(tk, &t("onboarding:node.diskRisk"))
                        .color(tk.warn.text)
                        .key("node-disk-risk"),
                );
            }
        }
        card = card.child(f::open_section(tk, &t("onboarding:node.modeHeading"), disk));
        // Privacy: Tor on by default; the source of Tor is a quiet link under it.
        let i = f::ink(tk);
        let mut desc = col().w_full().gap(tk.r(0.375)).child(
            text(t(route_hint(n)))
                .font(tk.txs(400.0).lh(tk.r(1.125)))
                .color(i.ink3)
                .wrap(),
        );
        if !n.direct {
            desc = desc.child(row().child(tor_source(n, tk, enabled)));
        }
        let tor = tor_switch(n, tk, enabled);
        let route = f::srow(
            tk,
            f::row_title(tk, &t("onboarding:node.torOnly")),
            Some(desc),
            None,
            Some(tor),
            false,
        )
        .px(0.)
        .py(0.)
        .key("node-route");
        card = card.child(f::open_section(
            tk,
            &t("onboarding:node.privacyHeading"),
            route,
        ));
    }
    if running
        && !restarting
        && n.status["txindex"] != "building"
        && !matches!(stage, "checking_tor" | "stopping")
    {
        card = card.child(
            note(
                tk,
                &t(if stage.starts_with("tor_") {
                    if installed {
                        "onboarding:node.torThenStart"
                    } else {
                        "onboarding:node.torThenCore"
                    }
                } else if stage == "synced" {
                    "onboarding:node.scan"
                } else {
                    "onboarding:node.finishImport"
                }),
            )
            .key("node-forward"),
        );
    }
    if running && stage != "stopping" {
        card = card.child(
            note(
                tk,
                &t(if n.status["background"] == true {
                    "onboarding:node.afterQuit"
                } else {
                    "onboarding:node.untilQuit"
                }),
            )
            .key("node-duration"),
        );
    }
    // Before a start, how long Core runs is a detail: behind "More options" until asked for.
    let open = running
        || n.more
        || n.keep_running
        || n.sign_in
        || n.login_error
        || n.status["autostart"] == true;
    if open {
        card = card.child(options(n, tk, running));
    } else {
        card = card.child(row().child(link(
            tk,
            "node-more",
            "onboarding:node.more",
            enabled,
            |a| a.onboarding.node.more = true,
        )));
    }
    if settings && !has_backend {
        card = card.child(f::note(tk, &I::SERVER, &t("onboarding:node.scope")).key("node-scope"));
    }
    if let Some(error) = &n.error {
        card = card.child(note(tk, error));
    }
    let mut actions = row().center_y().flex_wrap().gaps(tk.r(0.5), tk.r(0.5));
    if running {
        actions = actions.child(action(
            tk,
            "node-stop",
            if n.status["background"] == true {
                "onboarding:node.stop"
            } else {
                "onboarding:node.stopChange"
            },
            enabled && stage != "stopping",
            stop,
        ));
    } else if settings || selected(&app.onboarding.form) {
        actions = actions.child(start_button(n, tk));
    } else {
        return content.child(card);
    }
    content.child(card.child(actions.key("node-actions")))
}

fn check_drive(n: &State, tk: &Tk) -> El {
    action(
        tk,
        "node-check-drive",
        "onboarding:node.checkDrive",
        n.request.is_none(),
        refresh,
    )
}

fn start_button(n: &State, tk: &Tk) -> El {
    let installed = n.status["installed"] == true;
    action(
        tk,
        if low_space(n) {
            "node-risk"
        } else {
            "node-start"
        },
        if n.warned && low_space(n) {
            "onboarding:node.startAnyway"
        } else if low_space(n) && !n.pruned {
            "onboarding:node.archiveRequirements"
        } else if low_space(n) {
            "onboarding:node.override"
        } else if !n.direct && !n.existing_tor && n.status["tor_installed"] != true {
            if installed {
                "onboarding:node.installTor"
            } else {
                "onboarding:node.installBoth"
            }
        } else if installed {
            "onboarding:node.start"
        } else {
            "onboarding:node.download"
        },
        can_start(n),
        start,
    )
}

// Keep the explicit install action in reach even on a short window. It is
// deliberately not the wizard's Enter/default action.
pub(super) fn footer(ui: &super::Ui, tk: &Tk) -> Option<(El, String)> {
    let n = &ui.node;
    if ui.step != 1
        || !n.setup
        || n.unknown
        || selected(&ui.form)
        || !n.status.is_object()
        || active(n.status["stage"].as_str().unwrap_or(""))
        || n.status["stage"] == "unsupported"
    {
        return None;
    }
    if n.status["stage"] == "drive" {
        return Some((check_drive(n, tk), t("onboarding:node.reconnect")));
    }
    Some((
        start_button(n, tk),
        t(if low_space(n) && n.warned {
            "onboarding:node.risk"
        } else if n.keep_running {
            "onboarding:node.afterQuit"
        } else {
            "onboarding:node.untilQuit"
        }),
    ))
}

/// The node controls below the backends, for a book that has no managed node among them.
pub fn settings(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    if app.onboarding.node.settings {
        return if managed::ready(&app.onboarding.node) {
            managed::detached_card(app, tk, layer)
        } else {
            panel(app, tk, true, false)
        };
    }
    row().child(action(
        tk,
        "node-manage",
        "onboarding:node.manage",
        true,
        |a| {
            a.onboarding.node.settings = true;
            a.onboarding.node.direct = false;
            a.onboarding.node.keep_running = false;
            a.onboarding.node.sign_in = false;
            a.onboarding.node.more = false;
            a.onboarding.node.chose_mode = false;
            a.onboarding.node.error = None;
            a.onboarding.node.warned = false;
            refresh(a);
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, answer_error, inject_ticket, quiet_app};
    use crate::onboarding::{self, Flow};

    #[test]
    fn only_the_current_owned_archive_offer_can_request_a_restart() {
        for field in [
            "txindex_offer",
            "background",
            "pruned",
            "stage",
            "txindex",
            "offline",
            "valid",
        ] {
            let mut a = quiet_app();
            crate::core_status::preview_index(&mut a, "absent");
            match field {
                "offline" => {
                    a.reads.get_mut("ui.network.offline").unwrap().data["offline"] = json!(true)
                }
                "valid" => {}
                _ => a.onboarding.node.status[field] = Value::Null,
            }
            enable_index(&mut a);
            enable_index(&mut a);
            assert_eq!(
                a.pending
                    .values()
                    .filter(|(_, kind, _)| kind == "ui.node.enable_txindex")
                    .count(),
                usize::from(field == "valid")
            );
        }
    }

    #[test]
    fn local_search_is_bound_to_the_folder_and_ignores_stale_results() {
        let mut a = quiet_app();
        onboarding::enter_welcome_with(&mut a, false);
        a.onboarding.step = 1;
        onboarding::choose_existing(&mut a);
        onboarding::choose_protocol(&mut a, BackendKind::BitcoinRpc);
        set_text(&mut a.onboarding.form.backend_name, "my-core");
        let folder = std::env::temp_dir()
            .join("Core data")
            .to_string_lossy()
            .to_string();
        // Consume the automatic default-folder result before simulating folder picks.
        crate::app::tests::drop_answers(&mut a);
        let id = a
            .pending
            .iter()
            .find(|(_, (_, kind, _))| kind == crate::core_rpc::FILES)
            .unwrap()
            .0
            .clone();
        answer(
            &mut a,
            &id,
            crate::core_rpc::FILES,
            json!({"candidates":[]}),
        );
        a.pump();
        assert_eq!(
            a.onboarding.form.backend_url.text,
            crate::core_rpc::default_url("main")
        );
        let data = json!({"candidates":[{"network":"main","auth_source":"basic","url":"http://127.0.0.1:9888","credential_ref":"local-core:1"}]});
        for stale in [true, false] {
            search(&mut a, Some(folder.clone()));
            assert_eq!(a.sent.last().unwrap().1, json!({"core_folder":folder}));
            crate::app::tests::drop_answers(&mut a);
            let id = a
                .pending
                .iter()
                .find(|(_, (_, kind, _))| kind == crate::core_rpc::FILES)
                .unwrap()
                .0
                .clone();
            if stale {
                onboarding::rpc::endpoint_changed(&mut a);
            }
            answer(&mut a, &id, crate::core_rpc::FILES, data.clone());
            a.pump();
            assert_eq!(a.onboarding.form.detected_ref().is_some(), !stale);
        }
        let args = a
            .onboarding
            .form
            .complete_args(BackendMode::Custom, 0, "FIFO");
        assert_eq!(args["backend"]["name"], "my-core");
        assert_eq!(args["backend"]["core_folder"], folder);
        assert_eq!(args["backend"]["credential_ref"], "local-core:1");
        assert!(onboarding::rpc::needs_test(&a));
        onboarding::submit(&mut a);
        assert_eq!(
            a.sent.last().unwrap(),
            &(
                "ui.backends.bitcoinrpc.test".into(),
                json!({"credential_ref":"local-core:1","core_folder":folder})
            )
        );

        assert!(args["backend"].get("cookiefile").is_none());
    }

    #[test]
    fn background_and_sign_in_are_separate_explicit_choices() {
        let mut n = State {
            status: json!({"stage":"idle","login_available":true}),
            ..Default::default()
        };
        let default = n.start_args();
        assert!(default.get("background").is_none() && default.get("autostart").is_none());
        n.keep_running = true;
        n.sign_in = true;
        let both = n.start_args();
        assert_eq!(both["background"], true);
        assert_eq!(both["autostart"], true);
        assert_eq!(n.start_args(), default);
        n.sign_in = true;
        n.direct = true;
        assert!(n.start_args().get("autostart").is_none());
    }

    #[test]
    fn direct_is_only_for_one_start_and_does_not_change_storage() {
        let mut n = State::default();
        let args = n.start_args();
        assert_eq!(args["tor_only"], true);
        assert_eq!(args["tor_setup"], "install");
        assert_eq!(args["pruned"], false);
        n.direct = true;
        n.pruned = true;
        let direct = n.start_args();
        assert_eq!(direct["tor_only"], false);
        assert!(direct.get("tor_setup").is_none());
        assert_eq!(direct["pruned"], true);
        n.status =
            json!({"installed":true, "tor_only":false,"tor_installed":true,"location_id":"drive"});
        let next = n.start_args();
        assert_eq!(next["tor_only"], true);
        assert_eq!(next["pruned"], true);
        assert_eq!(next["download"], false);
        assert_eq!(next["tor_setup"], "start");
        assert_eq!(next["location_id"], "drive");
        n.existing_tor = true;
        assert!(n.start_args().get("tor_setup").is_none());
    }

    fn progress(app: &mut App, kind: &str, stage: &str) {
        let (id, ticket) = inject_ticket(app, kind, TAG);
        app.onboarding.node.request = Some(ticket);
        answer(app, &id, kind, json!({"stage":stage,"percent":18}));
        app.pump();
    }

    #[test]
    fn file_imports_do_not_hide_the_add_wallet_action() {
        let mut s = crate::model::Snapshot::default();
        for kind in ["csv", "kraken", "lnd"] {
            s.connections.push(crate::model::Connection {
                kind: kind.into(),
                ..Default::default()
            });
        }
        assert!(!has_bitcoin_wallet(&s));
        s.connections.push(crate::model::Connection {
            kind: "descriptor".into(),
            chain: "liquid".into(),
            ..Default::default()
        });
        assert!(!has_bitcoin_wallet(&s));
        s.connections.push(crate::model::Connection {
            kind: "descriptor".into(),
            chain: "bitcoin".into(),
            ..Default::default()
        });
        assert!(has_bitcoin_wallet(&s));
    }

    #[test]
    fn a_small_drive_starts_space_saving_until_the_user_picks() {
        let mut a = quiet_app();
        onboarding::enter_welcome_with(&mut a, false);
        a.onboarding.step = 1;
        a.onboarding.node.setup = true;
        let status = |a: &mut App, gb: u64| {
            let (id, ticket) = inject_ticket(a, "ui.node.status", TAG);
            a.onboarding.node.request = Some(ticket);
            answer(
                a,
                &id,
                "ui.node.status",
                json!({"stage":"idle","available_gb":gb}),
            );
            a.pump();
        };
        status(&mut a, 300);
        assert!(a.onboarding.node.pruned);
        // Another folder with room for an archive: the drive still picks.
        status(&mut a, 2000);
        assert!(!a.onboarding.node.pruned);
        status(&mut a, 300);
        assert!(a.onboarding.node.pruned);
        // A start in progress keeps the mode it was sent with, whatever the drive says now.
        let (id, ticket) = inject_ticket(&mut a, "ui.node.status", TAG);
        a.onboarding.node.request = Some(ticket);
        answer(
            &mut a,
            &id,
            "ui.node.status",
            json!({"stage":"downloading","available_gb":2000}),
        );
        a.pump();
        assert!(a.onboarding.node.pruned);
        // Once the user picks, free space no longer overrides it.
        a.onboarding.node.pruned = false;
        a.onboarding.node.chose_mode = true;
        status(&mut a, 300);
        assert!(!a.onboarding.node.pruned);
        // A saved node keeps its own mode whatever the drive.
        status(&mut a, 2000);
        let (id, ticket) = inject_ticket(&mut a, "ui.node.status", TAG);
        a.onboarding.node.request = Some(ticket);
        answer(
            &mut a,
            &id,
            "ui.node.status",
            json!({"stage":"idle","available_gb":2000,"pruned":true}),
        );
        a.pump();
        assert!(a.onboarding.node.pruned);
    }

    #[test]
    fn lost_status_preserves_control_until_a_confirmed_stop() {
        let mut a = quiet_app();
        onboarding::enter_welcome_with(&mut a, false);
        a.onboarding.step = 1;
        a.onboarding.node.setup = true;
        progress(&mut a, "ui.node.start", "starting");
        let (id, ticket) = inject_ticket(&mut a, "ui.node.status", TAG);
        a.onboarding.node.request = Some(ticket);
        answer_error(
            &mut a,
            &id,
            json!({"code":"internal_error","message":"unavailable"}),
        );
        a.pump();
        // The last status stands while Kassiber asks again.
        assert!(!a.onboarding.node.unknown && running(&a.onboarding.node));
        assert!(a.onboarding.node.next > a.clock);
        a.clock += SILENCE;
        let (id, ticket) = inject_ticket(&mut a, "ui.node.status", TAG);
        a.onboarding.node.request = Some(ticket);
        answer_error(
            &mut a,
            &id,
            json!({"code":"internal_error","message":"unavailable"}),
        );
        a.pump();
        assert!(a.onboarding.node.unknown);
        assert!(in_progress(&a.onboarding));
        assert!(!running(&a.onboarding.node));
        progress(&mut a, "ui.node.stop", "stopped");
        assert!(!a.onboarding.node.unknown);
        assert!(!in_progress(&a.onboarding));
    }

    #[test]
    fn import_opens_smart_import_without_selecting_a_wallet() {
        let mut a = quiet_app();
        a.onboarding.identity = Some(Default::default());
        crate::wallets::imports::pick_files(&mut a, &mut Tx::default());
        assert!(!a.ov.add_open);
        assert_eq!(a.route.path(), "/imports");
        assert!(!crate::wallets::add::history_import(&a));
    }

    #[test]
    fn setup_continues_before_rpc_and_keeps_progress_without_a_public_fallback() {
        let mut a = quiet_app();
        onboarding::enter_welcome_with(&mut a, false);
        a.onboarding.flow = Flow::Setup;
        a.onboarding.step = 1;
        a.onboarding.node.setup = true;
        progress(&mut a, "ui.node.status", "idle");
        assert!(!a.onboarding.form.connections_complete());
        progress(&mut a, "ui.node.start", "checking_tor");
        assert!(in_progress(&a.onboarding));
        assert!(!a.onboarding.form.connections_complete());
        progress(&mut a, "ui.node.status", "tor");
        assert!(!in_progress(&a.onboarding));
        assert!(!a.onboarding.form.connections_complete());
        progress(&mut a, "ui.node.start", "tor_download");
        assert!(selected(&a.onboarding.form));
        onboarding::submit(&mut a);
        assert_eq!(a.onboarding.step, 2);
        for stage in [
            "tor_verifying",
            "tor_connecting",
            "tor_bridge",
            "downloading",
            "verifying",
            "syncing",
            "download",
        ] {
            progress(&mut a, "ui.node.status", stage);
            assert_eq!(a.onboarding.node.status["stage"], stage);
            assert_eq!(a.onboarding.form.detected_ref(), Some(REF));
            if stage == "tor_bridge" {
                assert!(running(&a.onboarding.node));
                assert!(active(stage));
                assert_ne!(status_text(stage, 5), status_text("tor_connecting", 5));
            }
        }
        onboarding::go_back(&mut a);
        progress(&mut a, "ui.node.status", "download");
        assert!(selected(&a.onboarding.form));
        assert!(!running(&a.onboarding.node));
        progress(&mut a, "ui.node.status", "starting");
        onboarding::go_back(&mut a);
        onboarding::go_back(&mut a);
        assert_eq!(a.onboarding.step, 1);
        progress(&mut a, "ui.node.stop", "stopping");
        assert!(!a.onboarding.form.connections_complete());
        progress(&mut a, "ui.node.status", "stopped");
        assert!(a.onboarding.form.core_ref.is_none());
    }
}
