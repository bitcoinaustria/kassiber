//! Assistant (AiProvidersSettingsPanel.tsx, AiProviderCard.tsx, useAiProviderChecks.ts,
//! AssistantPermissionSettings.tsx, ChatHistorySettings.tsx, ExternalAgentsSettings.tsx).
//!
//! Privacy contract: opening the section contacts no provider. Each provider's last check is
//! read with `cached_only` (never a probe); a check runs only from Check / Check all / Set up,
//! after the off-device acknowledgement, and offline mode refuses non-local providers first.

use std::collections::HashMap;

use rune::{Color, El, col, el, row, text};
use serde_json::{Value, json};

use super::controls::{
    PressIf, amber, amber_soft, code_block, desc, emerald, group, opt, para, select, srow, srow_a,
    switch,
};
use super::model::{self, is_native_locator};
use super::send;
use crate::app::{App, Reply, Ticket};
use crate::assistant::model::RowId;
use crate::assistant::picker::data::same_endpoint;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};
use crate::ui::ic;

#[derive(Clone, Debug, Default)]
pub struct Check {
    pub runtime: Option<Value>,
    pub models: Vec<Value>,
    pub reachable: bool,
    pub models_listed: bool,
    pub checked_at: Option<String>,
    pub stale: bool,
    pub pending: bool,
    pub error: Option<String>,
    /// The endpoint this result belongs to: the row's card shows it only while the row still
    /// names that one ([`check_of`]).
    pub endpoint: Option<String>,
}

/// A **Set up** that writes its row first (switching a switched-off row on, or writing a
/// removed subscription app again), then waits for the list that shows the row, then checks it
/// at the endpoint it was pressed for ([`check_at`]), which refuses a row changed meanwhile.
/// Each holds the ticket of its request in flight: a book reset drops it with its answers.
pub struct SetUpRun {
    pub name: String,
    pub url: String,
    pub ticket: Ticket,
}

#[derive(Default)]
pub struct AiUi {
    /// Each provider's last check, with the endpoint it belongs to (read with [`check_of`]).
    pub checks: HashMap<String, Check>,
    /// The row of each check in flight (as it was sent, with its endpoint), by reply tag,
    /// oldest first.
    pub checking: HashMap<&'static str, std::collections::VecDeque<RowId>>,
    /// Cached reads of the last checks in flight: each one's ticket, provider and the endpoint
    /// it was sent for.
    pub cached: Vec<(Ticket, String, String)>,
    pub refusals: HashMap<String, &'static str>,
    pub updating: Option<String>,
    pub update_error: Option<String>,
    pub confirming_clear: bool,
    /// Providers to check once their acknowledgements land.
    pub after_ack: Vec<String>,
    pub ack_error: Option<String>,
    /// Providers awaiting the off-device confirmation.
    pub pending_confirm: Vec<String>,
    /// The endpoint each check waiting for its acknowledgement was chosen at: the check goes
    /// there or nowhere ([`run_check`]).
    pub bound: HashMap<String, String>,
    /// **Set up** presses waiting for their row to be written and listed, one per row.
    pub setups: Vec<SetUpRun>,
}

#[derive(Default)]
pub struct Agents {
    pub draft_grant: Option<String>,
    pub draft_access: Option<String>,
    pub next_live: f64,
    pub error: bool,
    pub session_error: Option<String>,
    pub existing_lease: bool,
}

pub fn providers(app: &App) -> Vec<Value> {
    app.read("ai.providers.list")
        .and_then(|d| d["providers"].as_array())
        .cloned()
        .unwrap_or_default()
}

fn find(app: &App, name: &str) -> Option<Value> {
    providers(app)
        .into_iter()
        .find(|p| p["name"].as_str() == Some(name))
}

/// The last check of `name`, if it was taken at `url`: a result for another endpoint (the row
/// was edited since) counts as none.
pub fn check_of(app: &App, name: &str, url: &str) -> Check {
    app.settings
        .ai
        .checks
        .get(name)
        .filter(|c| c.endpoint.as_deref().is_some_and(|e| same_endpoint(e, url)))
        .cloned()
        .unwrap_or_default()
}

/// The check entry of `name` at `url`, starting over when it held another endpoint's result.
fn check_mut<'a>(app: &'a mut App, name: &str, url: &str) -> &'a mut Check {
    let c = app.settings.ai.checks.entry(name.to_owned()).or_default();
    if !c.endpoint.as_deref().is_some_and(|e| same_endpoint(e, url)) {
        *c = Check {
            endpoint: Some(url.to_owned()),
            ..Check::default()
        };
    }
    c
}

fn name_of(p: &Value) -> String {
    p["display_name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(p["name"].as_str().unwrap_or(""))
        .to_owned()
}

fn enabled(p: &Value) -> bool {
    p["enabled"].as_bool() != Some(false)
}

fn offline(app: &App) -> bool {
    app.read("ui.network.offline")
        .is_some_and(|v| v["offline"].as_bool() == Some(true))
}

pub fn load(app: &mut App) {
    send(
        app,
        "ai.providers.list",
        Value::Null,
        "settings.ai_providers",
    );
    send(
        app,
        "ui.chat.history.configure",
        json!({}),
        "settings.chat_config",
    );
    send(
        app,
        "ui.chat.sessions.list",
        json!({"limit": 200}),
        "settings.chat_sessions",
    );
    send(
        app,
        "ui.agent_access.status",
        Value::Null,
        "settings.agent_access",
    );
    send(app, "status", Value::Null, "settings.status");
    send(app, "ui.network.offline", Value::Null, "settings.offline");
}

/// The daemon's last check of each provider (`cached_only`: never a probe).
fn read_cached(app: &mut App) {
    if !app.prefs.ai_features {
        return;
    }
    for p in providers(app) {
        let name = p["name"].as_str().unwrap_or("").to_owned();
        let url = p["base_url"].as_str().unwrap_or("").to_owned();
        let args = json!({"provider": name, "base_url": url, "cached_only": true});
        let ticket = if is_native_locator(&url) {
            send_held(
                app,
                "ai.provider_runtime.status",
                args,
                "settings.ai_runtime_cached",
            )
        } else {
            send_held(app, "ai.list_models", args, "settings.ai_models_cached")
        };
        app.settings.ai.cached.push((ticket, name, url));
    }
}

pub fn agent_session_active(app: &App) -> bool {
    app.read("ui.agent_access.status")
        .is_some_and(|s| s["session"]["active"].as_bool() == Some(true))
}

fn apply_runtime(c: &mut Check, data: &Value) {
    let rt = data["providers"].get(0).cloned().filter(|v| !v.is_null());
    c.models = if rt
        .as_ref()
        .is_some_and(|r| r["state"].as_str() == Some("ready"))
    {
        rt.as_ref()
            .and_then(|r| r["models"].as_array().cloned())
            .unwrap_or_default()
    } else {
        vec![]
    };
    c.runtime = rt;
    c.models_listed = false;
    c.checked_at = data["checked_at"].as_str().map(str::to_owned);
    c.stale = data["stale"].as_bool() == Some(true);
    if c.stale {
        c.error = data["error"]["message"].as_str().map(str::to_owned);
    }
}

fn apply_models(c: &mut Check, data: &Value, cli: bool) {
    let has = data["checked_at"].as_str().is_some();
    c.models = data["models"].as_array().cloned().unwrap_or_default();
    c.checked_at = data["checked_at"].as_str().map(str::to_owned);
    c.stale = data["stale"].as_bool() == Some(true);
    if cli {
        // A model list newer than the runtime check: readiness unknown.
        c.models_listed = c
            .runtime
            .as_ref()
            .is_none_or(|r| r["state"].as_str() != Some("ready"));
    } else {
        c.reachable = has && !c.stale;
    }
    if c.stale {
        c.error = data["error"]["message"].as_str().map(str::to_owned);
    }
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    let provider = r.data["provider"].as_str().unwrap_or("").to_owned();
    // The assistant's setup acts on its own copy of the rows (**Use** writes a missing app
    // again, or checks the row it has): what Settings changed reaches that copy too.
    // A list the assistant failed to read is read here again (its composer says so).
    if matches!(
        tag,
        "settings.ai_providers" | "settings.ai_providers_after" | "settings.ai_setup_listed"
    ) && r.error.is_none()
        && matches!(
            app.assistant.providers,
            crate::app::Load::Ready(_) | crate::app::Load::Failed(_)
        )
    {
        app.assistant.providers =
            crate::app::Load::Ready(crate::assistant::model::Provider::parse_list(&r.data));
    }
    match tag {
        "settings.ai_providers" => read_cached(app),
        "settings.ai_runtime_cached" | "settings.ai_models_cached" => {
            // Kept for the provider and endpoint this read was sent for.
            let cached = &app.settings.ai.cached;
            let Some(i) = cached.iter().position(|(t, _, _)| t.answers(app)) else {
                return;
            };
            let (_, name, url) = app.settings.ai.cached.remove(i);
            if r.error.is_some() {
                return;
            }
            if tag == "settings.ai_runtime_cached" {
                apply_runtime(check_mut(app, &name, &url), &r.data);
            } else if r.data["checked_at"].as_str().is_some() {
                apply_models(check_mut(app, &name, &url), &r.data, false);
            }
        }
        "settings.ai_check_runtime" | "settings.ai_check_models" => {
            // The provider this check was sent for (a failed reply names none).
            let asked = app
                .settings
                .ai
                .checking
                .get_mut(tag)
                .and_then(|q| q.pop_front());
            let Some(checked) = asked.or_else(|| Some(RowId::of_value(&find(app, &provider)?)))
            else {
                return;
            };
            let (name, url) = (checked.name.clone(), checked.base_url.clone());
            let cli = tag == "settings.ai_check_runtime";
            let default_model = find(app, &name)
                .filter(|p| {
                    p["base_url"]
                        .as_str()
                        .is_some_and(|u| same_endpoint(u, &url))
                })
                .and_then(|p| p["default_model"].as_str().map(str::to_owned));
            let c = check_mut(app, &name, &url);
            c.pending = false;
            match &r.error {
                Some(e) => c.error = Some(e.clone()),
                None => {
                    c.error = None;
                    if cli {
                        apply_runtime(c, &r.data)
                    } else {
                        apply_models(c, &r.data, false)
                    }
                    // The assistant's picker and setup see the result too.
                    crate::assistant::checks::settings_checked(
                        app,
                        &checked,
                        cli,
                        &r.data,
                        default_model.as_deref(),
                    );
                }
            }
            send(
                app,
                "ai.providers.list",
                Value::Null,
                "settings.ai_providers_after",
            );
        }
        "settings.ai_ack" => {
            if let Some(e) = &r.error {
                app.settings.ai.ack_error = Some(e.clone());
            }
            if !app.settings.is_busy("settings.ai_ack") {
                let names = std::mem::take(&mut app.settings.ai.after_ack);
                let failed = app.settings.ai.ack_error.take();
                send(
                    app,
                    "ai.providers.list",
                    Value::Null,
                    "settings.ai_providers_after",
                );
                for n in names {
                    let url = app.settings.ai.bound.remove(&n);
                    match (&failed, url) {
                        (Some(e), Some(url)) => check_mut(app, &n, &url).error = Some(e.clone()),
                        (None, Some(url)) => run_check(app, &n, &url),
                        (_, None) => {}
                    }
                }
            }
        }
        "settings.ai_update"
        | "settings.ai_set_default"
        | "settings.ai_delete"
        | "settings.ai_move_key" => {
            app.settings.ai.updating = None;
            if let Some(e) = &r.error {
                app.settings.ai.update_error = Some(e.clone());
            }
            send(
                app,
                "ai.providers.list",
                Value::Null,
                "settings.ai_providers_after",
            );
        }
        // **Set up**'s write (switching the row on, or writing a removed app again), then the
        // list read that shows it: one continuation for both, per row.
        "settings.ai_setup_write" => setup_written(app, r),
        "settings.ai_setup_listed" => setup_listed(app),
        "settings.chat_set" => {
            send(
                app,
                "ui.chat.history.configure",
                json!({}),
                "settings.chat_config",
            );
            send(
                app,
                "ui.chat.sessions.list",
                json!({"limit": 200}),
                "settings.chat_sessions",
            );
        }
        "settings.chat_clear" => {
            send(
                app,
                "ui.chat.sessions.list",
                json!({"limit": 200}),
                "settings.chat_sessions",
            );
        }
        "settings.agent_configure" => {
            app.settings.agents.error = r.error.is_some();
            send(
                app,
                "ui.agent_access.status",
                Value::Null,
                "settings.agent_access",
            );
        }
        "settings.agent_unlock" | "settings.agent_lock" | "settings.agent_pairing" => {
            app.settings.agents.session_error = r.error.clone().map(|e| {
                r.error_detail["hint"]
                    .as_str()
                    .map(|h| format!("{e} {h}"))
                    .unwrap_or(e)
            });
            if tag == "settings.agent_unlock" {
                app.settings.agents.existing_lease =
                    r.data["session"]["existing_lease"].as_bool() == Some(true);
            }
            send(
                app,
                "ui.agent_access.status",
                Value::Null,
                "settings.agent_access",
            );
        }
        "settings.agent_access" if r.data["mcp_enabled"].as_bool() == Some(true) => {
            app.settings.agents.draft_grant = None;
            app.settings.agents.draft_access = None;
        }
        _ => {}
    }
}

/// Starts one provider's check (egress: CLI runtime probe or HTTP model discovery) at the
/// endpoint it was chosen at. A row that names another one now is not contacted: its card says
/// it changed, and the user checks it again.
fn run_check(app: &mut App, name: &str, url: &str) {
    let Some(p) = find(app, name) else { return };
    let now = p["base_url"].as_str().unwrap_or_default().to_owned();
    if now != url {
        // Said on the card of the row as it is now.
        check_mut(app, name, &now).error = Some(t("settings:ai.status.changed"));
        return;
    }
    let c = check_mut(app, name, url);
    c.pending = true;
    c.error = None;
    let args = json!({"provider": name, "base_url": url, "refresh": true});
    let (kind, tag) = if is_native_locator(url) {
        ("ai.provider_runtime.status", "settings.ai_check_runtime")
    } else {
        ("ai.list_models", "settings.ai_check_models")
    };
    if send(app, kind, args, tag) {
        // Replies of one tag answer in order: the provider each was for, by tag.
        app.settings
            .ai
            .checking
            .entry(tag)
            .or_default()
            .push_back(RowId::of_value(&p));
    }
}

/// `checkMany`: each provider at the endpoint its row shows now ([`check_at`]).
pub fn check_many(app: &mut App, names: Vec<String>) {
    let at = names
        .into_iter()
        .filter_map(|n| {
            let url = find(app, &n)?["base_url"].as_str()?.to_owned();
            Some((n, url))
        })
        .collect();
    check_at(app, at);
}

/// Checks providers, each at the endpoint it was chosen at: enabled providers only; offline
/// refuses non-local ones; off-device providers never acknowledged ask first.
fn check_at(app: &mut App, at: Vec<(String, String)>) {
    if !app.prefs.ai_features {
        return;
    }
    let off = offline(app);
    let rows: Vec<Value> = at
        .iter()
        .filter_map(|(n, _)| find(app, n))
        .filter(enabled)
        .collect();
    let url_of = |n: &str| {
        at.iter()
            .find(|(m, _)| m == n)
            .map(|(_, u)| u.clone())
            .unwrap_or_default()
    };
    for (n, _) in &at {
        app.settings.ai.refusals.remove(n);
    }
    let mut reachable = vec![];
    for p in rows {
        let n = p["name"].as_str().unwrap_or("").to_owned();
        if off && p["kind"].as_str() != Some("local") {
            app.settings.ai.refusals.insert(n, "offline");
        } else {
            reachable.push(p);
        }
    }
    let unack: Vec<&Value> = reachable
        .iter()
        .filter(|p| p["kind"].as_str() != Some("local") && p["acknowledged_at"].is_null())
        .collect();
    if !unack.is_empty() {
        let all: Vec<String> = reachable
            .iter()
            .map(|p| p["name"].as_str().unwrap_or("").to_owned())
            .collect();
        // Acknowledged-or-local ones run at once; the rest after the confirmation.
        let mut unack_names: Vec<String> = unack
            .iter()
            .map(|p| p["name"].as_str().unwrap_or("").to_owned())
            .collect();
        for n in all.iter().filter(|n| !unack_names.contains(n)) {
            run_check(app, n, &url_of(n));
        }
        for n in &unack_names {
            app.settings.ai.bound.insert(n.clone(), url_of(n));
        }
        // A confirmation still open (another **Set up** pressed just before) folds into this
        // one: the dialog shows one question at a time, so neither provider is lost. Their
        // endpoints stay bound as they were asked.
        let earlier: Vec<String> = std::mem::take(&mut app.settings.ai.pending_confirm)
            .into_iter()
            .filter(|n| !unack_names.contains(n))
            .collect();
        unack_names.splice(0..0, earlier);
        let names_str = unack_names
            .iter()
            .map(|n| {
                find(app, n)
                    .map(|p| name_of(&p))
                    .unwrap_or_else(|| n.clone())
            })
            .collect::<Vec<_>>()
            .join(", ");
        let msg = super::controls::Ask::tc(
            "settings:ai.checkConfirm",
            unack_names.len(),
            &[("names", &names_str)],
        );
        app.settings.ai.pending_confirm = unack_names.clone();
        super::dialogs::confirm(
            app,
            msg,
            super::dialogs::Confirmed::CheckProviders(unack_names),
        );
        return;
    }
    for p in reachable {
        let n = p["name"].as_str().unwrap_or("").to_owned();
        run_check(app, &n, &url_of(&n));
    }
}

/// The confirmation was accepted: acknowledge each, then check them.
pub fn acknowledge_and_check(app: &mut App, names: Vec<String>) {
    app.settings.ai.pending_confirm.clear();
    app.settings.ai.after_ack = names.clone();
    app.settings.ai.ack_error = None;
    for n in names {
        // Bound to the endpoint the question was about: a row edited while it was open is
        // refused by the daemon (`ai_provider_changed`) and stays unacknowledged.
        let url = app.settings.ai.bound.get(&n).cloned();
        send(
            app,
            "ai.providers.acknowledge",
            json!({"name": n, "base_url": url}),
            "settings.ai_ack",
        );
    }
}

/// `setUp`: a switched-off built-in is switched on first, then checked.
fn set_up(app: &mut App, name: &str) {
    let Some(p) = find(app, name) else {
        restore(app, name);
        return;
    };
    if !enabled(&p) {
        let url = p["base_url"].as_str().unwrap_or_default();
        let args = json!({"name": name, "enabled": true});
        start_setup(app, name, url, "ai.providers.update", args);
        return;
    }
    check_many(app, vec![name.to_owned()]);
}

fn update(app: &mut App, name: &str, args: Value) {
    app.settings.ai.updating = Some(name.to_owned());
    app.settings.ai.update_error = None;
    let mut a = args;
    a["name"] = json!(name);
    send(app, "ai.providers.update", a, "settings.ai_update");
}

#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Ready,
    Attention,
    Error,
    Muted,
}

fn tone_color(tk: &Tk, t_: Tone) -> Color {
    match t_ {
        Tone::Ready => emerald(tk),
        Tone::Attention => amber(tk),
        Tone::Error => tk.destructive,
        Tone::Muted => tk.muted_fg,
    }
}

/// The card's one-line status and the detail line under it.
fn status(app: &App, p: &Value, c: &Check) -> (Tone, String, Option<String>) {
    let name = p["name"].as_str().unwrap_or("");
    let cli = is_native_locator(p["base_url"].as_str().unwrap_or(""));
    if c.pending {
        return (Tone::Muted, t("settings:ai.status.checking"), None);
    }
    if app.settings.ai.refusals.get(name) == Some(&"offline") {
        return (Tone::Attention, t("settings:ai.status.offline"), None);
    }
    let err = |tone: Tone| {
        if c.error.is_some() && !c.stale {
            Tone::Error
        } else {
            tone
        }
    };
    if cli && c.models_listed && c.error.is_none() {
        return (
            if c.models.is_empty() {
                Tone::Muted
            } else {
                Tone::Ready
            },
            tc("settings:ai.status.modelsListed", c.models.len(), &[]),
            None,
        );
    }
    if cli {
        let Some(rt) = &c.runtime else {
            return (
                err(Tone::Muted),
                if c.error.is_some() {
                    t("settings:ai.status.error")
                } else {
                    t("settings:ai.status.notChecked")
                },
                None,
            );
        };
        let version = model::version_label(rt["version"].as_str());
        let message = rt["message"]
            .as_str()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_owned);
        let (tone, text_, detail) = match rt["state"].as_str() {
            Some("ready") => (
                Tone::Ready,
                version
                    .map(|v| tr("settings:ai.status.readyWithVersion", &[("version", &v)]))
                    .unwrap_or_else(|| t("settings:ai.status.ready")),
                None,
            ),
            Some("missing_executable") => {
                (Tone::Error, t("settings:ai.status.notInstalled"), message)
            }
            Some("authentication_required") => (
                Tone::Attention,
                version
                    .map(|v| {
                        tr(
                            "settings:ai.status.signInNeededWithVersion",
                            &[("version", &v)],
                        )
                    })
                    .unwrap_or_else(|| t("settings:ai.status.signInNeeded")),
                message,
            ),
            _ => (Tone::Error, t("settings:ai.status.error"), message),
        };
        return (err(tone), text_, detail);
    }
    if c.reachable {
        return (
            err(Tone::Ready),
            tc("settings:ai.status.reachable", c.models.len(), &[]),
            None,
        );
    }
    if c.error.is_some() {
        return (err(Tone::Muted), t("settings:ai.status.unreachable"), None);
    }
    (Tone::Muted, t("settings:ai.status.notChecked"), None)
}

/// The provider's vendor mark (as the chat picker draws it), else a lucide glyph per route.
fn glyph(tk: &Tk, p: &Value, dim: bool) -> El {
    let url = p["base_url"].as_str().unwrap_or("");
    let size = tk.r(1.25);
    let key = crate::assistant::picker::data::icon_key_of(
        p["name"].as_str().unwrap_or(""),
        p["display_name"].as_str(),
        url,
    );
    if let Some(mark) = crate::assistant::picker::view::brand_mark(tk, key, size) {
        return row()
            .size(size, size)
            .center()
            .opacity(if dim { 0.5 } else { 1.0 })
            .child(mark)
            .a11y_hidden();
    }
    let g = if is_native_locator(url) {
        &I::SQUARE_TERMINAL
    } else if p["kind"].as_str() == Some("local") {
        &I::LAPTOP
    } else {
        &I::KEY_ROUND
    };
    ic(g, size, if dim { tk.fg.alpha(0.5) } else { tk.fg }).a11y_hidden()
}

fn card(app: &App, tk: &Tk, layer: &mut Vec<El>, p: &Value) -> El {
    let pname = p["name"].as_str().unwrap_or("").to_owned();
    let name = name_of(p);
    let url = p["base_url"].as_str().unwrap_or("").to_owned();
    let cli = is_native_locator(&url);
    let on = enabled(p);
    let is_default = p["is_default"].as_bool() == Some(true);
    let check = check_of(app, &pname, &url);
    let (tone, status_text, detail) = status(app, p, &check);
    let key = format!("set-ai-card-{pname}");
    let open = super::is_open(app, &key, false);
    let updating = app.settings.ai.updating.as_deref() == Some(pname.as_str());
    let where_ = t(if cli {
        "settings:ai.where.cli".into()
    } else {
        format!(
            "settings:ai.where.{}",
            p["kind"].as_str().unwrap_or("local")
        )
    }
    .as_str());
    let model_label = p["default_model"]
        .as_str()
        .filter(|m| !m.is_empty())
        .map(|m| {
            if cli && m == "default" {
                t("assistant:modelPicker.cliDefault")
            } else {
                m.to_owned()
            }
        });
    let lead = [is_default.then(|| t("settings:ai.default")), Some(where_)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    // The model id is cut in the middle (its quantisation suffix tells models apart), the
    // place before it at its end.
    let mut sub = row()
        .min_w(0.0)
        .child(text(lead).font(tk.tsm(400.0)).color(tk.muted_fg).truncate());
    if let Some(m) = &model_label {
        sub = sub.child(
            text(format!(" · {m}"))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .truncate_middle(),
        );
    }
    let k = key.clone();
    let head_btn = row()
        .key(format!("{key}-toggle"))
        .grow(1.0)
        .min_w(0.0)
        .gap(tk.r(0.75))
        .center_y()
        .px(tk.r(0.5))
        .py(tk.r(0.25))
        .ml(-tk.r(0.5))
        .radius(tk.r(0.375))
        .hover(tk.muted.alpha(0.4))
        .role("button")
        .expanded(open)
        .label(tr("settings:ai.showDetails", &[("name", &name)]))
        .focusable(true)
        .on_press(move |a: &mut App| super::toggle_open(a, &k, false))
        .child(
            ic(
                if open {
                    &I::CHEVRON_DOWN
                } else {
                    &I::CHEVRON_RIGHT
                },
                tk.r(1.0),
                tk.muted_fg,
            )
            .a11y_hidden(),
        )
        .child(glyph(tk, p, !on))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .opacity(if on { 1.0 } else { 0.7 })
                .child(
                    text(name.clone())
                        .font(tk.tsm(500.0))
                        .color(tk.fg)
                        .truncate(),
                )
                .child(sub),
        )
        .child(
            text(status_text)
                .font(tk.tsm(400.0))
                .color(tone_color(tk, tone))
                .truncate()
                .max_w(tk.r(18.0)),
        );
    let pn = pname.clone();
    let sw_enabled = !updating && !(is_default && on);
    let mut sw = switch(
        tk,
        format!("{key}-enabled"),
        on,
        &tr("settings:ai.enableProvider", &[("name", &name)]),
        sw_enabled,
        move |a, v| update(a, &pn, json!({"enabled": v})),
    );
    if is_default && on {
        sw = sw.help(t("settings:ai.defaultCannotDisable"));
    }
    let pn = pname.clone();
    let edit = crate::ui::icon_button(
        tk,
        &format!("{key}-edit"),
        &I::PENCIL,
        &tr("settings:ai.editProvider", &[("name", &name)]),
    )
    .on_press(move |a: &mut App| super::aiform::open_edit(a, &pn));
    let mut c = col()
        .w_full()
        .key(key.clone())
        .role("group")
        .label(name.clone())
        .child(
            row()
                .w_full()
                .px(tk.r(1.0))
                .py(tk.r(0.75))
                .gap(tk.r(0.75))
                .center_y()
                .child(head_btn)
                .child(edit)
                .child(sw),
        );
    if !open {
        return c;
    }
    // Details.
    let mut d = col()
        .w_full()
        .gap(tk.r(0.75))
        .pl(tk.r(4.75))
        .pr(tk.r(1.0))
        .py(tk.r(0.75))
        .fill(tk.muted.alpha(0.2))
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
        .border_layout();
    let ago = model::checked_ago(check.checked_at.as_deref(), crate::format::now_secs());
    if (detail.is_some() || ago.is_some()) && !check.pending {
        let line = [
            detail.clone(),
            ago.map(|a| tr("settings:ai.status.checkedAgo", &[("ago", &a)])),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        d = d.child(
            text(line.replace('`', ""))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .wrap_anywhere(),
        );
    }
    let refused = app.settings.ai.refusals.contains_key(&pname);
    if let Some(e) = check.error.as_ref().filter(|_| !check.pending && !refused) {
        let s = if check.stale {
            format!("{} {}", t("settings:ai.status.stale"), e)
        } else {
            e.clone()
        };
        d = d.child(
            text(s.replace('`', ""))
                .font(tk.tsm(400.0))
                .color(tk.destructive)
                .wrap_anywhere(),
        );
    }
    if p["agent_access"].as_str() == Some("restricted") {
        d = d.child(
            text(t("settings:ai.restrictedAccessNote"))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .wrap(),
        );
    }
    if !cli && p["omit_store_field"].as_bool() == Some(true) {
        d = d.child(
            text(t("settings:ai.omitStoreNote"))
                .font(tk.tsm(400.0))
                .color(amber_soft(tk))
                .wrap(),
        );
    }
    if cli
        && check
            .models
            .iter()
            .any(|m| m["supports_fast_mode"].as_bool() == Some(true))
    {
        d = d.child(
            text(t("settings:ai.fastModeNote"))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .wrap(),
        );
    }
    let dl = |label: String, value: El| {
        row()
            .w_full()
            .gap(tk.r(1.5))
            .center_y()
            .child(
                text(label)
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg)
                    .w(tk.r(9.0)),
            )
            .child(value.grow(1.0).min_w(0.0))
    };
    let mut grid = col().w_full().gap(tk.r(0.5));
    if !cli {
        let fmt = match (p["api_format"].as_str(), p["detected_api_format"].as_str()) {
            (Some(f @ ("responses" | "chat_completions")), _) => Some(tr(
                "settings:ai.apiFormat.set",
                &[(
                    "format",
                    &t(&format!("settings:aiProvider.apiFormatName.{f}")),
                )],
            )),
            (_, Some(f @ ("responses" | "chat_completions"))) => Some(tr(
                "settings:ai.apiFormat.detected",
                &[(
                    "format",
                    &t(&format!("settings:aiProvider.apiFormatName.{f}")),
                )],
            )),
            (Some("auto"), _) => Some(t("settings:ai.apiFormat.auto")),
            _ => None,
        };
        let mut v = row().gap(tk.r(0.25)).child(
            text(url.clone())
                .font(tk.tsm(400.0))
                .color(tk.fg)
                .wrap_anywhere(),
        );
        if let Some(f) = fmt {
            v = v.child(
                text(format!("· {f}"))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg)
                    .help(t("settings:ai.apiFormatTitle")),
            );
        }
        grid = grid.child(dl(t("settings:ai.address"), v));
    }
    grid = grid.child(dl(
        t("settings:ai.defaultModel"),
        text(model_label.unwrap_or_else(|| "-".into()))
            .font(tk.tsm(400.0))
            .color(tk.fg),
    ));
    let efforts = model::effort_options(p, &check.models);
    let pn = pname.clone();
    let effort = select(
        app,
        tk,
        layer,
        &format!("{key}-effort"),
        &t("settings:ai.defaultEffort"),
        p["default_reasoning_effort"].as_str().unwrap_or("auto"),
        std::iter::once(opt("auto", t("assistant:composer.effort.auto")))
            .chain(
                efforts
                    .iter()
                    .map(|e| opt(*e, t(&format!("assistant:composer.effort.{e}")))),
            )
            .collect(),
        !updating,
        None,
        move |a, v| {
            update(
                a,
                &pn,
                if v == "auto" {
                    json!({"clear": ["default_reasoning_effort"]})
                } else {
                    json!({"default_reasoning_effort": v})
                },
            )
        },
    );
    grid = grid.child(dl(t("settings:ai.defaultEffort"), row().child(effort)));
    let profile = app
        .settings
        .prefs
        .tool_profiles
        .get(&pname)
        .cloned()
        .unwrap_or_else(|| "full".into());
    let pn = pname.clone();
    let tools = select(
        app,
        tk,
        layer,
        &format!("{key}-tools"),
        &t("settings:ai.toolProfile"),
        &profile,
        ["full", "scoped", "core"]
            .iter()
            .map(|v| super::controls::Opt {
                value: (*v).into(),
                label: t(&format!("assistant:composer.toolProfile.{v}.label")),
                title: Some(t(&format!(
                    "assistant:composer.toolProfile.{v}.description"
                ))),
                disabled: false,
            })
            .collect(),
        true,
        None,
        move |a, v| {
            if v == "full" {
                a.settings.prefs.tool_profiles.remove(&pn);
            } else {
                a.settings
                    .prefs
                    .tool_profiles
                    .insert(pn.clone(), v.to_owned());
            }
        },
    );
    grid = grid.child(dl(t("settings:ai.toolProfile"), row().child(tools)));
    let key_text = if cli {
        t("settings:ai.signInCli")
    } else if p["has_api_key"].as_bool() == Some(true) {
        format!(
            "{} · {}",
            model::secret_store_label(p["secret_ref"]["store_id"].as_str().unwrap_or("")),
            model::secret_state_label(p["secret_ref"]["state"].as_str().unwrap_or(""))
        )
    } else {
        t("settings:ai.noKey")
    };
    grid = grid.child(dl(
        t(if cli {
            "settings:ai.signIn"
        } else {
            "settings:ai.keyStorage"
        }),
        text(key_text)
            .font(tk.tsm(400.0))
            .color(tk.fg)
            .wrap_anywhere(),
    ));
    d = d.child(grid);
    // Actions.
    let blocked = if !app.prefs.ai_features {
        Some(t("settings:ai.status.aiOff"))
    } else if !on {
        Some(t("settings:ai.status.switchedOff"))
    } else {
        None
    };
    let can_check = !check.pending && blocked.is_none();
    let pn = pname.clone();
    let mut actions = row()
        .w_full()
        .gap(tk.r(0.5))
        .center_y()
        .pt(tk.r(0.25))
        .child(
            button(
                tk,
                format!("{key}-check"),
                Variant::Outline,
                Size::Sm,
                None,
                &t(if p["kind"].as_str() == Some("cli_proxy") {
                    "settings:ai.refreshModels"
                } else {
                    "settings:ai.check"
                }),
                can_check,
            )
            .label(tr("settings:ai.checkProvider", &[("name", &name)]))
            .help(blocked.unwrap_or_else(|| tr("settings:ai.checkHint", &[("name", &name)])))
            .press_if(can_check, move |a| check_many(a, vec![pn.clone()])),
        );
    if !is_default && on {
        let pn = pname.clone();
        let busy = app.settings.is_busy("settings.ai_set_default");
        actions = actions.child(
            button(
                tk,
                format!("{key}-default"),
                Variant::Outline,
                Size::Sm,
                None,
                &t("settings:ai.setAsDefault"),
                !busy,
            )
            .press_if(!busy, move |a| {
                send(
                    a,
                    "ai.providers.set_default",
                    json!({"name": pn}),
                    "settings.ai_set_default",
                );
            }),
        );
    }
    let policy = app
        .read("ai.providers.list")
        .map(|d| d["secret_store_policy"]["default"].clone())
        .unwrap_or(Value::Null);
    let native = policy["native_store_id"].as_str().map(str::to_owned);
    let moving = app.settings.is_busy("settings.ai_move_key");
    let store = p["secret_ref"]["store_id"].as_str().unwrap_or("");
    if let Some(native) = native.filter(|_| {
        policy["native_available"].as_bool() == Some(true)
            && store == "sqlcipher_inline"
            && p["has_api_key"].as_bool() == Some(true)
    }) {
        // Moves the key into the OS keychain: outside the disposable book (wired, not pressed).
        let pn = pname.clone();
        let label = tr(
            "settings:ai.moveKeyToNative",
            &[("store", model::secret_store_label(&native))],
        );
        actions = actions.child(
            button(
                tk,
                format!("{key}-move-native"),
                Variant::Outline,
                Size::Sm,
                None,
                &label,
                !moving,
            )
            .press_if(!moving, move |a| {
                send(
                    a,
                    "ai.providers.move_api_key",
                    json!({"name": pn, "store_id": native}),
                    "settings.ai_move_key",
                );
            }),
        );
    }
    if !store.is_empty() && store != "sqlcipher_inline" {
        let pn = pname.clone();
        let ok = !moving && p["has_api_key"].as_bool() == Some(true);
        actions = actions.child(
            button(
                tk,
                format!("{key}-move-db"),
                Variant::Outline,
                Size::Sm,
                None,
                &t("settings:ai.moveKeyToDatabase"),
                ok,
            )
            .press_if(ok, move |a| {
                send(
                    a,
                    "ai.providers.move_api_key",
                    json!({"name": pn, "store_id": "sqlcipher_inline"}),
                    "settings.ai_move_key",
                );
            }),
        );
    }
    let pn = pname.clone();
    let del_ok = !is_default && !app.settings.is_busy("settings.ai_delete");
    actions = actions.child(el().grow(1.0)).child(
        button(
            tk,
            format!("{key}-remove"),
            Variant::Outline,
            Size::Sm,
            None,
            &t("settings:ai.remove"),
            del_ok,
        )
        .label(tr("settings:ai.deleteProvider", &[("name", &name)]))
        .press_if(del_ok, move |a| {
            let n = find(a, &pn).map(|p| name_of(&p)).unwrap_or_default();
            super::dialogs::confirm(
                a,
                super::controls::Ask::tr("settings:ai.deleteConfirm", &[("name", &n)]),
                super::dialogs::Confirmed::DeleteProvider(pn.clone()),
            );
        }),
    );
    d = d.child(actions);
    c = c.child(d);
    c
}

/// `NotSetUpProviders`.
/// The subscription apps this book has no row for (one was removed): still offered under
/// "more providers", marked `missing`; **Set up** writes the row again ([`restore`]).
fn missing_agents(app: &App) -> Vec<Value> {
    let rows: Vec<(String, String)> = providers(app)
        .iter()
        .map(|p| {
            let s = |k: &str| p[k].as_str().unwrap_or("").to_owned();
            (s("name"), s("base_url"))
        })
        .collect();
    crate::assistant::setup::missing_agents(&rows)
        .into_iter()
        .map(|(name, label, url)| {
            json!({"name": name, "display_name": label, "base_url": url, "kind": "remote",
                "enabled": true, "set_up": false, "missing": true})
        })
        .collect()
}

/// **Set up** on a subscription app this book has no row for: the row is written as Kassiber
/// seeds it (not acknowledged), then set up once the list has it. Writing contacts nothing.
fn restore(app: &mut App, name: &str) {
    let Some(row) = missing_agents(app)
        .into_iter()
        .find(|p| p["name"].as_str() == Some(name))
    else {
        return;
    };
    let url = row["base_url"].as_str().unwrap_or("");
    let label = row["display_name"].as_str().unwrap_or(name);
    let args = crate::assistant::setup::restore_args(name, label, url);
    let url = url.to_owned();
    start_setup(app, name, &url, "ai.providers.create", args);
}

/// [`send`] whose answer reaches Settings only while the caller holds the ticket
/// (`App::send_ticket`).
fn send_held(app: &mut App, kind: &str, args: Value, tag: &'static str) -> Ticket {
    let ticket = app.send_ticket(kind, args, tag);
    *app.settings.busy.entry(tag).or_insert(0) += 1;
    ticket
}

/// Starts a **Set up** that writes the row `name` first (`kind` with `args`), to be checked
/// at `url` once the list shows it ([`SetUpRun`]). A row already waiting is not pressed twice.
fn start_setup(app: &mut App, name: &str, url: &str, kind: &str, args: Value) {
    if setting_up(app, name) {
        return;
    }
    app.settings.ai.updating = Some(name.to_owned());
    app.settings.ai.update_error = None;
    let ticket = send_held(app, kind, args, "settings.ai_setup_write");
    app.settings.ai.setups.push(SetUpRun {
        name: name.to_owned(),
        url: url.to_owned(),
        ticket,
    });
}

/// Whether a **Set up** of `name` is waiting for its row.
pub fn setting_up(app: &App, name: &str) -> bool {
    app.settings.ai.setups.iter().any(|r| r.name == name)
}

/// The waiting **Set up** the answer being handled belongs to.
fn setup_answered(app: &App) -> Option<usize> {
    app.settings
        .ai
        .setups
        .iter()
        .position(|r| r.ticket.answers(app))
}

/// A **Set up**'s write answered: refused, it ends; otherwise it waits for the list that
/// shows the row.
fn setup_written(app: &mut App, r: &Reply) {
    let Some(i) = setup_answered(app) else {
        return;
    };
    let name = app.settings.ai.setups[i].name.clone();
    if app.settings.ai.updating.as_deref() == Some(name.as_str()) {
        app.settings.ai.updating = None;
    }
    match &r.error {
        Some(e) => {
            app.settings.ai.setups.remove(i);
            app.settings.ai.update_error = Some(e.clone());
        }
        None => {
            let ticket = send_held(
                app,
                "ai.providers.list",
                Value::Null,
                "settings.ai_setup_listed",
            );
            app.settings.ai.setups[i].ticket = ticket;
        }
    }
}

/// The list after a **Set up**'s write is in: the row is checked at the endpoint it was
/// pressed for, and a row changed meanwhile is not contacted.
fn setup_listed(app: &mut App) {
    let Some(i) = setup_answered(app) else {
        return;
    };
    let run = app.settings.ai.setups.remove(i);
    check_at(app, vec![(run.name, run.url)]);
}

fn not_set_up(app: &App, tk: &Tk, rows: &[Value]) -> El {
    let key = "set-ai-notsetup";
    let open = super::is_open(app, key, false);
    let mut c = col().w_full().child(
        row()
            .key(key)
            .w_full()
            .px(tk.r(1.0))
            .py(tk.r(0.75))
            .gap(tk.r(0.75))
            .center_y()
            .hover(tk.muted.alpha(0.4))
            .role("button")
            .expanded(open)
            .focusable(true)
            .on_press(move |a: &mut App| super::toggle_open(a, key, false))
            .child(
                ic(
                    if open {
                        &I::CHEVRON_DOWN
                    } else {
                        &I::CHEVRON_RIGHT
                    },
                    tk.r(1.0),
                    tk.muted_fg,
                )
                .a11y_hidden(),
            )
            .child(
                text(tc("settings:ai.notSetUp.title", rows.len(), &[]))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg),
            ),
    );
    if !open {
        return c;
    }
    let blocked = (!app.prefs.ai_features).then(|| t("settings:ai.status.aiOff"));
    for p in rows {
        let pname = p["name"].as_str().unwrap_or("").to_owned();
        let name = name_of(p);
        let url = p["base_url"].as_str().unwrap_or("");
        let check = check_of(app, &pname, url);
        let pending = check.pending || setting_up(app, &pname);
        let where_ = t(if is_native_locator(url) {
            "settings:ai.where.cli".into()
        } else {
            format!(
                "settings:ai.where.{}",
                p["kind"].as_str().unwrap_or("local")
            )
        }
        .as_str());
        let mut info = col()
            .grow(1.0)
            .min_w(0.0)
            .child(
                text(name.clone())
                    .font(tk.tsm(500.0))
                    .color(tk.fg)
                    .truncate(),
            )
            .child(
                text(where_)
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg)
                    .truncate(),
            );
        if let Some(e) = &check.error {
            info = info.child(
                text(e.clone())
                    .font(tk.tsm(400.0))
                    .color(tk.destructive)
                    .wrap_anywhere()
                    .role("alert"),
            );
        }
        let pn = pname.clone();
        let missing = p["missing"].as_bool() == Some(true);
        let del_ok =
            !app.settings.is_busy("settings.ai_delete") && p["is_default"].as_bool() != Some(true);
        // A missing app has no row to remove: its place stays empty, so Set up stays aligned.
        let trash = if missing {
            row().size(tk.r(2.0), tk.r(2.0)).a11y_hidden()
        } else {
            crate::ui::icon_button(
                tk,
                &format!("set-ai-ns-del-{pname}"),
                &I::TRASH_2,
                &tr("settings:ai.notSetUp.remove", &[("name", &name)]),
            )
            .focusable(del_ok)
            .disabled(!del_ok)
            .group_opacity(0.0, 1.0)
            .press_if(del_ok, move |a| {
                let n = find(a, &pn).map(|p| name_of(&p)).unwrap_or_default();
                super::dialogs::confirm(
                    a,
                    super::controls::Ask::tr("settings:ai.deleteConfirm", &[("name", &n)]),
                    super::dialogs::Confirmed::DeleteProvider(pn.clone()),
                );
            })
        };
        let pn = pname.clone();
        // A row waiting for its Set up is not pressed again (each press waits for its own row).
        let waiting = setting_up(app, &pname);
        let ok = blocked.is_none() && !pending && !waiting;
        let mut setup = button(
            tk,
            format!("set-ai-ns-setup-{pname}"),
            Variant::Outline,
            Size::Sm,
            None,
            &t(if pending {
                "settings:ai.status.checking"
            } else {
                "settings:ai.notSetUp.setUp"
            }),
            ok,
        )
        .label(tr("settings:ai.notSetUp.setUpAria", &[("name", &name)]))
        .press_if(ok, move |a| set_up(a, &pn));
        if let Some(b) = &blocked {
            setup = setup.help(b.clone());
        }
        c = c.child(
            row()
                .hover_group()
                .w_full()
                .pl(tk.r(2.75))
                .pr(tk.r(1.0))
                .py(tk.r(0.75))
                .gap(tk.r(0.75))
                .center_y()
                .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
                .border_layout()
                .child(glyph(tk, p, false))
                .child(info)
                .child(trash)
                .child(setup),
        );
    }
    c
}

pub fn view(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let ai_on = app.prefs.ai_features;
    let features = srow_a(
        app,
        tk,
        t("settings:ai.featuresLabel"),
        desc(tk, t("settings:ai.featuresDescription")),
        vec![switch(
            tk,
            "set-ai-features",
            ai_on,
            &t("settings:ai.featuresAria"),
            true,
            |a, v| {
                a.prefs.ai_features = v;
                if v {
                    read_cached(a);
                }
            },
        )],
        Some("assistantFeatures"),
    );
    let mode = app.settings.prefs.permission_mode;
    let perm = srow_a(
        app,
        tk,
        t("settings:ai.permissionMode.label"),
        desc(
            tk,
            t(&format!("assistant:composer.permission.{mode}.description")),
        ),
        vec![select(
            app,
            tk,
            layer,
            "set-ai-permission",
            &t("settings:ai.permissionMode.label"),
            mode,
            ["approval", "auto", "full_access"]
                .iter()
                .map(|m| opt(*m, t(&format!("assistant:composer.permission.{m}.label"))))
                .collect(),
            true,
            None,
            |a, v| {
                a.settings.prefs.permission_mode = match v {
                    "approval" => "approval",
                    "full_access" => "full_access",
                    _ => "auto",
                }
            },
        )],
        Some("permissionMode"),
    );
    let mut first = group().row(features).row(perm);
    for r in chat_history(app, tk, layer) {
        first = first.row(r);
    }

    // Models.
    let list = providers(app);
    let enabled_names: Vec<String> = list
        .iter()
        .filter(|p| enabled(p))
        .filter_map(|p| p["name"].as_str().map(str::to_owned))
        .collect();
    let any_pending = app.settings.ai.checks.values().any(|c| c.pending)
        || app.settings.is_busy("settings.ai_ack");
    let can_all = ai_on && !any_pending && !enabled_names.is_empty();
    let check_all = crate::ui::icon_button(
        tk,
        "set-ai-check-all",
        &I::REFRESH_CW,
        &t("settings:ai.checkAll"),
    )
    .help(if ai_on {
        t("settings:ai.checkAllHint")
    } else {
        t("settings:ai.status.aiOff")
    });
    let check_all = if can_all {
        check_all.on_press(move |a: &mut App| check_many(a, enabled_names.clone()))
    } else {
        check_all.disabled(true).focusable(false).opacity(0.5)
    };
    let add = button(
        tk,
        "set-ai-add",
        Variant::Outline,
        Size::Sm,
        None,
        &t("settings:ai.addProvider"),
        true,
    )
    .on_press(|a: &mut App| super::aiform::open_add(a));
    let mut models = group()
        .anchor("aiModels")
        .title(t("settings:ai.modelsHeading"))
        .footer(t("settings:ai.checkPrivacy"))
        .action(check_all)
        .action(add);
    if let Some(w) = app
        .read("ai.providers.list")
        .and_then(|d| d["secret_store_policy"]["default"]["warning"].as_str())
    {
        models = models.row(para(tk, w.to_owned(), amber_soft(tk)));
    }
    if let Some(e) = &app.settings.ai.update_error {
        models = models.row(para(tk, e.clone(), tk.destructive).role("alert"));
    }
    let loaded = app.read("ai.providers.list").is_some();
    if !loaded && app.settings.is_busy("settings.ai_providers") {
        models = models.row(para(tk, t("settings:ai.loadingProviders"), tk.muted_fg));
    } else if !loaded {
        models = models.row(para(tk, t("settings:ai.loadError"), tk.destructive));
    } else {
        if list.is_empty() {
            models = models.row(para(tk, t("settings:ai.noProviders"), tk.muted_fg));
        }
        // The removed subscription apps stay offered with no rows left.
        let (in_use, mut not_set): (Vec<Value>, Vec<Value>) = list
            .into_iter()
            .partition(|p| p["set_up"].as_bool() != Some(false));
        not_set.extend(missing_agents(app));
        for p in &in_use {
            models = models.row(card(app, tk, layer, p));
        }
        if !not_set.is_empty() {
            models = models.row(not_set_up(app, tk, &not_set));
        }
    }
    col()
        .w_full()
        .gap(tk.r(1.5))
        .child(first.build(app, tk))
        .child(models.build(app, tk))
        .child(agents(app, tk, layer))
}

fn chat_history(app: &App, tk: &Tk, layer: &mut Vec<El>) -> Vec<El> {
    let cfg = app
        .read("ui.chat.history.configure")
        .cloned()
        .unwrap_or(Value::Null);
    let mode = cfg["history"].as_str().unwrap_or("auto").to_owned();
    let enabled = cfg["history_enabled"].as_bool() == Some(true);
    let enc = cfg["database_encrypted"].as_bool() == Some(true);
    let line = if enabled {
        if enc {
            "settings:chatHistory.effectiveEncrypted"
        } else {
            "settings:chatHistory.effectiveOnUnencrypted"
        }
    } else if enc {
        "settings:chatHistory.effectiveNotStoredEncrypted"
    } else if mode == "auto" {
        "settings:chatHistory.effectiveNotStoredAuto"
    } else {
        "settings:chatHistory.effectiveNotStored"
    };
    let count = app
        .read("ui.chat.sessions.list")
        .and_then(|s| s["sessions"].as_array())
        .map(Vec::len)
        .unwrap_or(0);
    let sel = select(
        app,
        tk,
        layer,
        "set-chat-history",
        &t("settings:chatHistory.storeLabel"),
        &mode,
        ["auto", "on", "off"]
            .iter()
            .map(|v| super::controls::Opt {
                value: (*v).into(),
                label: t(&format!("settings:chatHistory.modeLabel.{v}")),
                title: Some(t(&format!("settings:chatHistory.mode.{v}"))),
                disabled: false,
            })
            .collect(),
        true,
        None,
        |a, v| {
            send(
                a,
                "ui.chat.history.configure",
                json!({"history": v}),
                "settings.chat_set",
            );
        },
    );
    let controls = if app.settings.ai.confirming_clear {
        vec![
            button(
                tk,
                "set-chat-delete-all",
                Variant::Destructive,
                Size::Sm,
                None,
                &t("settings:chatHistory.deleteAll"),
                true,
            )
            .on_press(|a: &mut App| {
                send(
                    a,
                    "ui.chat.sessions.clear",
                    json!({}),
                    "settings.chat_clear",
                );
                crate::assistant::forget_all_sessions(a);
                a.settings.ai.confirming_clear = false;
            }),
            button(
                tk,
                "set-chat-cancel",
                Variant::Ghost,
                Size::Sm,
                None,
                &t("common:actions.cancel"),
                true,
            )
            .on_press(|a: &mut App| a.settings.ai.confirming_clear = false),
        ]
    } else {
        vec![
            button(
                tk,
                "set-chat-clear",
                Variant::Outline,
                Size::Sm,
                None,
                &t("settings:chatHistory.clearStored"),
                count > 0,
            )
            .press_if(count > 0, |a| a.settings.ai.confirming_clear = true),
        ]
    };
    // With no saved chats the count row has nothing to act on: its storage note joins the
    // setting's own line instead (signal, not a "0 saved chats" row).
    if count == 0 && !app.settings.ai.confirming_clear {
        let note = if enabled {
            format!("{} {}", t(line), t("settings:chatHistory.description"))
        } else {
            t(line)
        };
        return vec![srow_a(
            app,
            tk,
            t("settings:chatHistory.storeLabel"),
            desc(tk, note),
            vec![sel],
            Some("chatHistory"),
        )];
    }
    vec![
        srow_a(
            app,
            tk,
            t("settings:chatHistory.storeLabel"),
            desc(tk, t(line)),
            vec![sel],
            Some("chatHistory"),
        ),
        srow(
            app,
            tk,
            tc("settings:chatHistory.storedCount", count, &[]),
            desc(tk, t("settings:chatHistory.description")),
            controls,
        ),
    ]
}

/// `ExternalAgentsSettings`.
fn agents(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let ai_on = app.prefs.ai_features;
    let access = app.read("ui.agent_access.status");
    let recorded_on = access.is_some_and(|a| a["mcp_enabled"].as_bool() == Some(true));
    let on = ai_on && recorded_on;
    let recorded = access.is_some_and(|a| a["access_recorded"].as_bool() == Some(true));
    let ag = &app.settings.agents;
    let grant = if recorded_on {
        access
            .and_then(|a| a["grant"].as_str())
            .unwrap_or("read")
            .to_owned()
    } else {
        ag.draft_grant.clone().unwrap_or_else(|| {
            if recorded {
                access
                    .and_then(|a| a["grant"].as_str())
                    .unwrap_or("read")
                    .to_owned()
            } else {
                "accounting_decisions".into()
            }
        })
    };
    let agent_access = if recorded_on {
        access
            .and_then(|a| a["agent_access"].as_str())
            .unwrap_or("restricted")
            .to_owned()
    } else {
        ag.draft_access.clone().unwrap_or_else(|| {
            if recorded {
                access
                    .and_then(|a| a["agent_access"].as_str())
                    .unwrap_or("restricted")
                    .to_owned()
            } else {
                "full".into()
            }
        })
    };
    let configuring = app.settings.is_busy("settings.agent_configure");
    let choice_ok = ai_on && access.is_some() && !configuring;
    let (g2, a2) = (grant.clone(), agent_access.clone());
    let sw = switch(
        tk,
        "set-agents",
        on,
        &t("settings:ai.agentsAria"),
        ai_on && access.is_some() && !configuring,
        move |a, v| {
            let ai = a.prefs.ai_features;
            let args = if v {
                json!({"mcp_enabled": true, "ai_features_enabled": ai, "grant": g2, "agent_access": a2})
            } else {
                json!({"mcp_enabled": false, "ai_features_enabled": ai})
            };
            send(
                a,
                "ui.agent_access.configure",
                args,
                "settings.agent_configure",
            );
        },
    );
    let mut g = group()
        .anchor("externalAgents")
        .title(t("settings:ai.agentsLabel"))
        .row(srow(
            app,
            tk,
            t("settings:ai.agentsAllowLabel"),
            desc(tk, t("settings:ai.agentsDescription")),
            vec![sw],
        ));
    if ai_on && access.is_some() {
        g = g.footer(t(if grant == "read" {
            "settings:ai.agentsAdminNever"
        } else {
            "settings:ai.agentsHostApproval"
        }));
    }
    if ag.error {
        g = g.row(para(tk, t("settings:ai.agentsError"), tk.destructive));
    }
    if ai_on && access.is_some() {
        let grant_key = |v: &str| match v {
            "operator" => "Operator",
            "accounting_decisions" => "Decisions",
            _ => "Read",
        };
        let sel = select(
            app,
            tk,
            layer,
            "set-agents-grant",
            &t("settings:ai.agentsGrantLabel"),
            &grant,
            ["read", "operator", "accounting_decisions"]
                .iter()
                .map(|v| opt(*v, t(&format!("settings:ai.agentsGrant{}", grant_key(v)))))
                .collect(),
            choice_ok,
            None,
            move |a, v| {
                if recorded_on {
                    send(
                        a,
                        "ui.agent_access.configure",
                        json!({"grant": v}),
                        "settings.agent_configure",
                    );
                } else {
                    a.settings.agents.draft_grant = Some(v.to_owned());
                }
            },
        );
        g = g.row(srow(
            app,
            tk,
            t("settings:ai.agentsGrantLabel"),
            desc(
                tk,
                t(&format!("settings:ai.agentsGrant{}Hint", grant_key(&grant))),
            ),
            vec![sel],
        ));
        g = g.row(srow(
            app,
            tk,
            t("settings:ai.agentsRestrictLabel"),
            desc(tk, t("settings:ai.agentsRestrictHint")),
            vec![switch(
                tk,
                "set-agents-restrict",
                agent_access == "restricted",
                &t("settings:ai.agentsRestrictLabel"),
                choice_ok,
                move |a, v| {
                    let next = if v { "restricted" } else { "full" };
                    if recorded_on {
                        send(
                            a,
                            "ui.agent_access.configure",
                            json!({"agent_access": next}),
                            "settings.agent_configure",
                        );
                    } else {
                        a.settings.agents.draft_access = Some(next.to_owned());
                    }
                },
            )],
        ));
    }
    if on {
        let launcher: Vec<String> = match super::desktop::inspect(app)
            .ok()
            .map(|s| s.target_path)
            .filter(|p| !p.is_empty())
        {
            Some(target) => {
                let file = std::path::Path::new(&target)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                if file == "kassiber" || file == "kassiber.exe" {
                    vec![target]
                } else {
                    vec![target, "--cli".into()]
                }
            }
            None => vec!["kassiber".into()],
        };
        let args: Vec<String> = ["mcp", "serve", "--desktop"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let env: &[(String, String)] = &[];
        let host = app.settings.prefs.agent_host;
        let host_key = |h: &str| match h {
            "codex" => "Codex",
            "cursor" => "Cursor",
            "claude_desktop" => "ClaudeDesktop",
            "vscode" => "VsCode",
            "gemini" => "Gemini",
            "maple" => "Maple",
            "other" => "Other",
            _ => "ClaudeCode",
        };
        let host_sel = select(
            app,
            tk,
            layer,
            "set-agents-host",
            &t("settings:ai.agentsHostLabel"),
            host,
            model::AGENT_HOSTS
                .iter()
                .map(|h| opt(*h, t(&format!("settings:ai.agentsHost{}", host_key(h)))))
                .collect(),
            true,
            None,
            |a, v| a.settings.prefs.agent_host = model::agent_host(v),
        );
        g = g.row(srow(
            app,
            tk,
            t("settings:ai.agentsHostLabel"),
            desc(
                tk,
                // Windows terminals open PowerShell, which the command is quoted for.
                t(
                    &if model::agent_host_runs_in_terminal(host) && cfg!(windows) {
                        "settings:ai.agentsHostPowerShellHint".to_owned()
                    } else {
                        format!("settings:ai.agentsHost{}Hint", host_key(host))
                    },
                ),
            ),
            vec![host_sel],
        ));
        let setup = model::agent_host_setup(host, &launcher, &args, env);
        let key = format!("set-agents-setup-{host}");
        // Wrapped, not truncated: the launcher path is absolute, and what is copied stays visible.
        let copy_label = t(if model::agent_host_is_command(host) {
            "settings:ai.agentsCopyCommand"
        } else {
            "settings:ai.agentsCopyConfig"
        });
        let maple_issue = model::agent_host_maple_issue(host, &launcher, &args, env);
        // A line Maple would split into other words is not offered for copying at all.
        if maple_issue != Some(model::MapleIssue::Word) {
            g = g.row(
                row()
                    .w_full()
                    .px(tk.r(1.0))
                    .py(tk.r(0.75))
                    .child(code_block(app, tk, &key, &setup, copy_label)),
            );
        }
        if model::agent_host_expands(host, &launcher, &args, env) {
            g = g.row(
                para(tk, t("settings:ai.agentsHostDollarWarning"), tk.destructive).role("alert"),
            );
        }
        if let Some(issue) = maple_issue {
            let key = match issue {
                model::MapleIssue::Word => "settings:ai.agentsHostMapleWarning",
                model::MapleIssue::Env => "settings:ai.agentsHostMapleEnvWarning",
            };
            g = g.row(para(tk, t(key), tk.destructive).role("alert"));
        }
        if let Some(note) = crate::demo::agents_note(app, tk) {
            g = g.row(note);
        }
    }
    let session = access.map(|a| a["session"].clone()).unwrap_or(Value::Null);
    let live = app
        .read("ui.agent_access.status")
        .filter(|_| agent_session_active(app))
        .map(|a| a["session"].clone())
        .unwrap_or(session.clone());
    let active = session["active"].as_bool() == Some(true);
    let busy = [
        "settings.agent_unlock",
        "settings.agent_lock",
        "settings.agent_pairing",
    ]
    .iter()
    .any(|t_| app.settings.is_busy(t_));
    if (on && session["needed"].as_bool() == Some(true)) || active {
        let encrypted = session["encrypted"].as_bool().unwrap_or(app.encrypted);
        let mins =
            (session["idle_timeout_seconds"].as_f64().unwrap_or(900.0) / 60.0).round() as u64;
        let d = if active {
            tr(
                if encrypted {
                    "settings:ai.agentsSessionActive"
                } else {
                    "settings:ai.agentsSessionPlaintextActive"
                },
                &[("minutes", &mins.to_string())],
            )
        } else if ag.existing_lease {
            t("settings:ai.agentsSessionExisting")
        } else if encrypted {
            t("settings:ai.agentsSessionLocked")
        } else {
            t("settings:ai.agentsSessionPlaintextOff")
        };
        let action_label = match (active, encrypted) {
            (true, true) => "settings:ai.agentsSessionLock",
            (true, false) => "settings:ai.agentsSessionStop",
            (false, true) => "settings:ai.agentsSessionUnlock",
            (false, false) => "settings:ai.agentsSessionAllow",
        };
        let b = button(
            tk,
            "set-agents-session",
            Variant::Outline,
            Size::Sm,
            None,
            &t(action_label),
            !busy,
        )
        .press_if(!busy, move |a| {
            if active {
                send(
                    a,
                    "ui.agent_access.lock",
                    Value::Null,
                    "settings.agent_lock",
                );
            } else {
                send(
                    a,
                    "ui.agent_access.unlock",
                    Value::Null,
                    "settings.agent_unlock",
                );
            }
        });
        g = g.row(srow(
            app,
            tk,
            t("settings:ai.agentsSessionLabel"),
            desc(tk, d),
            vec![b],
        ));
    }
    let peers: Vec<Value> = live["agents"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|a| a["state"].as_str() != Some("denied"))
        .collect();
    if active && peers.is_empty() {
        g = g.row(para(tk, t("settings:ai.agentsSessionWaiting"), tk.muted_fg));
    }
    if active {
        for peer in peers {
            let id = peer["id"].as_str().unwrap_or("").to_owned();
            let pid = peer["pid"].as_u64().unwrap_or(0);
            let nm = peer["label"]
                .as_str()
                .map(|l| format!("{l} ({pid})"))
                .unwrap_or_else(|| pid.to_string());
            let pending = peer["state"].as_str() == Some("pending");
            let label = if pending {
                tr("settings:ai.agentsPairingRequest", &[("name", &nm)])
            } else {
                tc(
                    "settings:ai.agentsPairingAllowed",
                    peer["calls"].as_u64().unwrap_or(0) as usize,
                    &[("name", &nm)],
                )
            };
            let mut controls = vec![];
            if pending {
                let i = id.clone();
                controls.push(
                    button(
                        tk,
                        format!("set-agents-allow-{id}"),
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t("settings:ai.agentsPairingAllow"),
                        !busy,
                    )
                    .press_if(!busy, move |a| {
                        send(
                            a,
                            "ui.agent_access.pairing",
                            json!({"session_id": i, "allow": true}),
                            "settings.agent_pairing",
                        );
                    }),
                );
            }
            let i = id.clone();
            controls.push(
                button(
                    tk,
                    format!("set-agents-deny-{id}"),
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t(if pending {
                        "settings:ai.agentsPairingDeny"
                    } else {
                        "settings:ai.agentsPairingRemove"
                    }),
                    !busy,
                )
                .press_if(!busy, move |a| {
                    send(
                        a,
                        "ui.agent_access.pairing",
                        json!({"session_id": i, "allow": false}),
                        "settings.agent_pairing",
                    );
                }),
            );
            g = g.row(srow(app, tk, label, None, controls));
        }
    }
    if let Some(e) = ag.session_error.as_ref().filter(|_| on || active) {
        g = g.row(para(
            tk,
            format!("{} {e}", t("settings:ai.agentsSessionError")),
            tk.destructive,
        ));
    }
    let built = g.build(app, tk);
    if ai_on { built } else { built.opacity(0.6) }
}

#[cfg(test)]
mod restore_tests {
    use super::*;
    use crate::app::Reply;
    use std::time::Duration;

    fn with_rows(rows: Value) -> App {
        let mut app = crate::app::tests::quiet_app();
        app.reads.insert(
            "ai.providers.list".into(),
            Reply {
                kind: "ai.providers.list".into(),
                data: json!({"providers": rows}),
                error: None,
                error_detail: Value::Null,
                elapsed: Duration::ZERO,
            },
        );
        app
    }

    /// A removed subscription app is still offered under "more providers"; one the book has
    /// under another name (Add provider's `codex-cli`) is not offered twice.
    #[test]
    fn removed_subscription_apps_are_offered_again() {
        let app = with_rows(json!([
            {"name": "ollama", "base_url": "http://localhost:11434/v1", "kind": "local"},
            {"name": "claude", "base_url": "claude-cli://default", "kind": "remote"},
            {"name": "codex-cli", "base_url": "codex-cli://default", "kind": "remote"},
        ]));
        let names: Vec<String> = missing_agents(&app)
            .iter()
            .map(|p| p["name"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(names, ["copilot", "opencode"]);
        assert!(
            missing_agents(&app)
                .iter()
                .all(|p| p["missing"] == true && p["set_up"] == false)
        );
    }

    /// A row that kept an app's name but points elsewhere is not that app: the app is offered
    /// under a free name, and **Set up** writes that new row instead of checking the other one.
    #[test]
    fn a_removed_app_whose_name_is_taken_is_restored_under_a_free_one() {
        let mut app = with_rows(json!([
            {"name": "codex", "base_url": "https://llm.example.net/v1", "kind": "remote"},
            {"name": "codex-2", "base_url": "http://localhost:8080/v1", "kind": "local"},
        ]));
        let codex = missing_agents(&app)
            .into_iter()
            .find(|p| p["base_url"] == "codex-cli://default")
            .expect("Codex is offered");
        assert_eq!(codex["name"], "codex-3");
        set_up(&mut app, "codex-3");
        let waiting: Vec<&str> = app
            .settings
            .ai
            .setups
            .iter()
            .map(|r| r.name.as_str())
            .collect();
        assert_eq!(waiting, ["codex-3"]);
        assert_eq!(app.settings.ai.updating.as_deref(), Some("codex-3"));
    }

    /// The restoration goes on only from its own requests' answers: another list read's
    /// answer neither consumes it nor starts its check, the chain's own one does.
    #[test]
    fn the_restoration_goes_on_only_from_its_own_answers() {
        let mut app = with_rows(json!([]));
        let (stray, _other) = crate::app::tests::inject_ticket(
            &mut app,
            "ai.providers.list",
            "settings.ai_setup_listed",
        );
        let (own, ticket) = crate::app::tests::inject_ticket(
            &mut app,
            "ai.providers.list",
            "settings.ai_setup_listed",
        );
        app.settings
            .ai
            .setups
            .push(waiting("codex", "codex-cli://default", ticket));
        crate::app::tests::answer(
            &mut app,
            &stray,
            "ai.providers.list",
            json!({"providers": []}),
        );
        app.pump();
        assert_eq!(app.settings.ai.setups.len(), 1);
        crate::app::tests::answer(
            &mut app,
            &own,
            "ai.providers.list",
            json!({"providers": []}),
        );
        app.pump();
        assert!(app.settings.ai.setups.is_empty());
    }

    fn waiting(name: &str, url: &str, ticket: Ticket) -> SetUpRun {
        SetUpRun {
            name: name.into(),
            url: url.into(),
            ticket,
        }
    }

    fn probes(app: &App) -> Vec<&Value> {
        app.sent
            .iter()
            .filter(|(k, _)| k == "ai.list_models" || k == "ai.provider_runtime.status")
            .map(|(_, a)| a)
            .collect()
    }

    /// **Set up** on a switched-off built-in switches it on and checks it in one press: the
    /// update's answer names the row as `name` (the daemon's redacted row), and the check waits
    /// for the list that shows it switched on.
    #[test]
    fn set_up_of_a_switched_off_row_checks_it_on_the_first_press() {
        let row = |enabled: bool| {
            json!({"name": "ollama", "base_url": "http://localhost:11434/v1", "kind": "local",
                "enabled": enabled, "acknowledged_at": "2026-12-01T00:00:00Z"})
        };
        let mut app = with_rows(json!([row(false)]));
        set_up(&mut app, "ollama");
        assert_eq!(
            app.sent.last(),
            Some(&(
                "ai.providers.update".to_owned(),
                json!({"name": "ollama", "enabled": true})
            ))
        );
        // Answer that request through a stand-in with the same ticket.
        let (up, ticket) = crate::app::tests::inject_ticket(
            &mut app,
            "ai.providers.update",
            "settings.ai_setup_write",
        );
        app.settings.ai.setups[0].ticket = ticket;
        crate::app::tests::answer(&mut app, &up, "ai.providers.update", row(true));
        app.pump();
        assert!(
            probes(&app).is_empty(),
            "the rows still show it switched off"
        );
        assert_eq!(
            app.sent.last().map(|(k, _)| k.as_str()),
            Some("ai.providers.list")
        );
        let (listed, ticket) = crate::app::tests::inject_ticket(
            &mut app,
            "ai.providers.list",
            "settings.ai_setup_listed",
        );
        app.settings.ai.setups[0].ticket = ticket;
        crate::app::tests::answer(
            &mut app,
            &listed,
            "ai.providers.list",
            json!({"providers": [row(true)]}),
        );
        app.pump();
        let sent = probes(&app);
        assert_eq!(sent.len(), 1, "{:?}", app.sent);
        assert_eq!(sent[0]["base_url"], "http://localhost:11434/v1");
        assert!(app.settings.ai.setups.is_empty());
    }

    /// Two **Set up** presses on switched-off rows before either answered: each waits for its
    /// own row and both are checked, each at the endpoint it was pressed for.
    #[test]
    fn two_set_up_presses_check_both_rows() {
        let row = |name: &str, port: u16, enabled: bool| {
            json!({"name": name, "base_url": format!("http://localhost:{port}/v1"),
                "kind": "local", "enabled": enabled})
        };
        let mut app = with_rows(json!([
            row("ollama", 11434, false),
            row("lmstudio", 1234, false)
        ]));
        set_up(&mut app, "ollama");
        set_up(&mut app, "lmstudio");
        let waiting: Vec<&str> = app
            .settings
            .ai
            .setups
            .iter()
            .map(|r| r.name.as_str())
            .collect();
        assert_eq!(waiting, ["ollama", "lmstudio"]);
        // Answer each request through a stand-in with the same continuation.
        let stand_in = |app: &mut App, kind: &str, tag: &'static str| {
            (0..2)
                .map(|i| {
                    let (id, ticket) = crate::app::tests::inject_ticket(app, kind, tag);
                    app.settings.ai.setups[i].ticket = ticket;
                    id
                })
                .collect::<Vec<_>>()
        };
        for id in stand_in(&mut app, "ai.providers.update", "settings.ai_setup_write") {
            crate::app::tests::answer(&mut app, &id, "ai.providers.update", json!({}));
        }
        app.pump();
        assert_eq!(app.settings.ai.setups.len(), 2, "both wait for the list");
        assert!(probes(&app).is_empty());
        let on = json!({"providers": [row("ollama", 11434, true), row("lmstudio", 1234, true)]});
        for id in stand_in(&mut app, "ai.providers.list", "settings.ai_setup_listed") {
            crate::app::tests::answer(&mut app, &id, "ai.providers.list", on.clone());
        }
        app.pump();
        let mut urls: Vec<&str> = probes(&app)
            .iter()
            .filter_map(|a| a["base_url"].as_str())
            .collect();
        urls.sort();
        assert_eq!(
            urls,
            ["http://localhost:11434/v1", "http://localhost:1234/v1"]
        );
        assert!(app.settings.ai.setups.is_empty());
    }

    /// A card shows the check of the endpoint its row names: after the URL is edited the
    /// old endpoint's result is not the new one's, and a check of the new one starts over.
    #[test]
    fn a_card_shows_only_its_endpoint_s_check() {
        let mut app = with_rows(json!([{"name": "work", "base_url": "https://a.example/v1",
            "kind": "local", "enabled": true}]));
        check_many(&mut app, vec!["work".into()]);
        let id = crate::app::tests::inject(&mut app, "ai.list_models", "settings.ai_check_models");
        crate::app::tests::answer(
            &mut app,
            &id,
            "ai.list_models",
            json!({"provider": "work", "models": [{"id": "a-model"}],
                "checked_at": "2026-12-01T00:00:00Z", "stale": false}),
        );
        app.pump();
        let a = check_of(&app, "work", "https://a.example/v1");
        assert!(a.reachable && a.models.len() == 1, "{a:?}");
        let b = check_of(&app, "work", "https://b.example/v1");
        assert!(!b.reachable && b.models.is_empty() && b.checked_at.is_none());
        check_mut(&mut app, "work", "https://b.example/v1").pending = true;
        assert!(
            check_of(&app, "work", "https://a.example/v1")
                .checked_at
                .is_none()
        );
    }

    /// The restoration checks the app at the locator it wrote: a row changed into a local
    /// server before the list answered is not contacted, and its card says why.
    #[test]
    fn a_restored_app_whose_row_changed_meanwhile_is_not_checked() {
        let restored = |url: &str, kind: &str| {
            let mut app = with_rows(json!([]));
            let (own, ticket) = crate::app::tests::inject_ticket(
                &mut app,
                "ai.providers.list",
                "settings.ai_setup_listed",
            );
            app.settings
                .ai
                .setups
                .push(waiting("codex", "codex-cli://default", ticket));
            crate::app::tests::answer(
                &mut app,
                &own,
                "ai.providers.list",
                json!({"providers": [{"name": "codex", "base_url": url, "kind": kind,
                    "enabled": true, "acknowledged_at": "2026-12-01T00:00:00Z"}]}),
            );
            app.pump();
            app
        };
        let app = restored("http://localhost:8080/v1", "local");
        assert!(probes(&app).is_empty(), "{:?}", app.sent);
        assert_eq!(
            check_of(&app, "codex", "http://localhost:8080/v1").error,
            Some(t("settings:ai.status.changed"))
        );
        // The row as written is checked, at its locator.
        let app = restored("codex-cli://default", "remote");
        let sent = probes(&app);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["base_url"], "codex-cli://default");
    }

    /// The acknowledgement names the endpoint the confirmation asked about: the daemon refuses
    /// it for a row pointed elsewhere meanwhile, so the replacement stays unacknowledged.
    #[test]
    fn the_acknowledgement_names_the_endpoint_that_was_confirmed() {
        let mut app = with_rows(
            json!([{"name": "remote", "base_url": "https://llm.example.net/v1",
            "kind": "remote", "enabled": true}]),
        );
        check_many(&mut app, vec!["remote".into()]);
        acknowledge_and_check(&mut app, vec!["remote".into()]);
        let acks: Vec<&Value> = app
            .sent
            .iter()
            .filter(|(k, _)| k == "ai.providers.acknowledge")
            .map(|(_, a)| a)
            .collect();
        assert_eq!(
            acks,
            [&json!({"name": "remote", "base_url": "https://llm.example.net/v1"})]
        );
    }

    /// Two checks that each need a confirmation (two quick **Set up** presses) share one
    /// question instead of the second replacing the first: both are asked about, each stays
    /// bound to its endpoint, and nothing is contacted before the answer.
    #[test]
    fn a_second_confirmation_keeps_the_first_provider() {
        let row = |name: &str| {
            json!({"name": name, "base_url": format!("https://{name}.example.net/v1"),
                "kind": "remote", "enabled": true})
        };
        let mut app = with_rows(json!([row("alpha"), row("beta")]));
        check_many(&mut app, vec!["alpha".into()]);
        check_many(&mut app, vec!["beta".into()]);
        assert_eq!(app.settings.ai.pending_confirm, ["alpha", "beta"]);
        assert_eq!(
            app.settings.ai.bound.get("alpha").map(String::as_str),
            Some("https://alpha.example.net/v1")
        );
        assert!(probes(&app).is_empty());
        let asked = app.settings.ai.pending_confirm.clone();
        acknowledge_and_check(&mut app, asked);
        let acked: Vec<&str> = app
            .sent
            .iter()
            .filter(|(k, _)| k == "ai.providers.acknowledge")
            .filter_map(|(_, a)| a["name"].as_str())
            .collect();
        assert_eq!(acked, ["alpha", "beta"]);
    }

    /// A check waiting for its acknowledgement goes to the endpoint the user chose: a row that
    /// names another one by the time the acknowledgement lands is not contacted.
    #[test]
    fn a_check_after_the_acknowledgement_keeps_its_endpoint() {
        let mut app = with_rows(
            json!([{"name": "remote", "base_url": "https://llm.example.net/v1",
            "kind": "remote", "enabled": true}]),
        );
        check_many(&mut app, vec!["remote".into()]);
        assert_eq!(app.settings.ai.pending_confirm, ["remote"]);
        assert!(probes(&app).is_empty());
        // Meanwhile the row is edited (from the CLI) to another server.
        let mut edited = with_rows(json!([{"name": "remote",
            "base_url": "https://other.example.net/v1", "kind": "remote", "enabled": true}]));
        app.reads.insert(
            "ai.providers.list".into(),
            edited.reads.remove("ai.providers.list").unwrap(),
        );
        let ack =
            crate::app::tests::inject(&mut app, "ai.providers.acknowledge", "settings.ai_ack");
        app.settings.ai.after_ack = vec!["remote".into()];
        crate::app::tests::answer(&mut app, &ack, "ai.providers.acknowledge", json!({}));
        app.pump();
        assert!(probes(&app).is_empty(), "{:?}", app.sent);
        assert_eq!(
            check_of(&app, "remote", "https://other.example.net/v1").error,
            Some(t("settings:ai.status.changed"))
        );
    }
}
