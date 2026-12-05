//! Provider checks the user starts from the assistant, gated exactly as the web gates them:
//!
//! - **Check models** (ProviderModelPicker `checkModels`): `ai.list_models` with `refresh` for
//!   that one provider, only from the button.
//! - Picking a model of an off-device provider never acknowledged (`selectModel`), or checking
//!   one, first asks (`window.confirm`, here an in-app alert dialog with Cancel and OK) and then
//!   sends `ai.providers.acknowledge`.
//! - **Use** / **Try again** on the model setup card (`ModelSetupCard` + `useAiProviderChecks`):
//!   switches a disabled agent on, refuses off-device checks while offline, asks before an
//!   unacknowledged one, runs `ai.provider_runtime.status` with `refresh`, and makes a ready
//!   agent the default and the chat's model.
//!
//! Mounting, opening the picker and rendering never contact a provider; nothing here runs while
//! AI features are off.

use std::collections::{HashMap, HashSet};

use rune::El;
use serde_json::{Value, json};

use super::model::{Provider, RowId};
use super::picker::data::{ModelRow, Snapshot};
use crate::app::{App, Reply, Ticket};
use crate::i18n::t;
use crate::settings::controls::Ask;
use crate::theme::Tk;

/// What an accepted confirmation goes on to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum After {
    /// A model pick, with the model and the endpoint it was chosen at.
    Pick(String, String, String),
    /// A model check, with the endpoint (base URL or locator) it was chosen at.
    Discover(String, String),
    /// **Use** on the setup card, with the endpoint it was chosen at.
    SetUp(String, String),
}

#[derive(Default)]
pub struct State {
    /// The open confirmation: its message and what OK does.
    pub confirm: Option<(Ask, After)>,
    /// Acknowledgements in flight: request id → what follows.
    pub acks: Vec<(String, After)>,
    /// Model checks in flight (provider names) and their errors, each with the endpoint it
    /// belongs to (a row edited to another one shows none).
    pub checking: HashSet<String>,
    pub check_errors: HashMap<String, (String, String)>,
    /// Request id → (provider, the endpoint it was checked at).
    pub check_ids: Vec<(String, (String, String))>,
    /// The picker footer's acknowledgement error (`ackError`).
    pub ack_error: Option<String>,
    /// The setup card: the agent being started, the one whose check decides, its failure.
    pub starting: Option<String>,
    pub checked: Option<String>,
    pub failure: Option<(String, String)>,
    /// Runtime checks in flight and their refusals (`offline` / `declined`).
    pub runtime_pending: HashSet<String>,
    /// Request id → the row it checks, as it was when the check was started.
    pub runtime_ids: Vec<(String, RowId)>,
    pub refusals: HashMap<String, &'static str>,
    /// Request id → the switched-off row **Use** switches on, as it was when pressed: its check
    /// goes there or nowhere.
    pub enable_ids: Vec<(String, RowId)>,
    /// Removed subscription apps being written again by **Use** (`restore_agent`).
    pub create_ids: Vec<(Ticket, String)>,
    /// A provider checked from Settings while the provider list was loading (the row as it was
    /// checked), with its model: it becomes the chat's once the list shows the saved choice is
    /// not this book's and the row is still that one (`picker::poll`).
    pub candidate: Option<(RowId, String)>,
}

/// The error of the last model check of `p` run here, if it was for the endpoint `p` names.
pub fn check_error<'a>(app: &'a App, p: &Provider) -> Option<&'a String> {
    app.assistant
        .checks
        .check_errors
        .get(&p.name)
        .filter(|(url, _)| super::picker::data::same_endpoint(url, &p.base_url))
        .map(|(_, e)| e)
}

fn find(app: &App, name: &str) -> Option<Provider> {
    app.assistant
        .providers
        .ready()?
        .iter()
        .find(|p| p.name == name)
        .cloned()
}

pub fn offline(app: &App) -> bool {
    app.read("ui.network.offline")
        .is_some_and(|v| v["offline"].as_bool() == Some(true))
}

fn take<T>(app: &App, list: &mut Vec<(String, T)>) -> Option<T> {
    let i = list
        .iter()
        .position(|(id, _)| !app.pending.contains_key(id))?;
    Some(list.remove(i).1)
}

/// `selectModel`: an off-device provider needs Kassiber's acknowledgement first.
pub fn pick(app: &mut App, provider: &str, model: &str) {
    let Some(p) = find(app, provider) else { return };
    if p.kind == "local" || p.acknowledged_at.is_some() {
        super::picker::commit_pick(app, &p, model);
        return;
    }
    let msg = Ask::tr(
        "assistant:modelPicker.remoteConfirm",
        &[("provider", &p.label())],
    );
    app.assistant.checks.confirm = Some((
        msg,
        After::Pick(provider.to_owned(), model.to_owned(), p.base_url.clone()),
    ));
}

/// **Check models** for one provider (`checkModels`).
pub fn check_models(app: &mut App, provider: &str) {
    if !app.prefs.ai_features || app.assistant.checks.checking.contains(provider) {
        return;
    }
    let Some(p) = find(app, provider) else { return };
    if p.kind != "local" && p.acknowledged_at.is_none() {
        let msg = Ask::tr(
            "assistant:modelPicker.remoteDiscoveryConfirm",
            &[("provider", &p.label())],
        );
        app.assistant.checks.confirm = Some((
            msg,
            After::Discover(provider.to_owned(), p.base_url.clone()),
        ));
        return;
    }
    run_discovery(app, &p);
}

fn run_discovery(app: &mut App, p: &Provider) {
    if !app.prefs.ai_features {
        return;
    }
    let s = &mut app.assistant.checks;
    s.checking.insert(p.name.clone());
    s.check_errors.remove(&p.name);
    // The request names the endpoint being checked, so an edited row is refused, not probed.
    if let Some(id) = app.send(
        "ai.list_models",
        json!({"provider": p.name, "base_url": p.base_url, "refresh": true}),
        "assistant.check_models",
    ) {
        let at = (p.name.clone(), p.base_url.clone());
        app.assistant.checks.check_ids.push((id, at));
    }
}

/// **Use** / **Try again** on the setup card (`use`).
pub fn set_up(app: &mut App, name: &str) {
    if !app.prefs.ai_features || app.assistant.checks.starting.is_some() {
        return;
    }
    let Some(p) = find(app, name) else {
        restore_agent(app, name);
        return;
    };
    let s = &mut app.assistant.checks;
    s.starting = Some(name.to_owned());
    s.failure = None;
    if !p.enabled {
        // A switched-off provider is never contacted, so it is switched on first; its check
        // then goes to the row as it was pressed, or nowhere.
        if let Some(id) = app.send(
            "ai.providers.update",
            json!({"name": name, "enabled": true}),
            "assistant.setup_enable",
        ) {
            app.assistant.checks.enable_ids.push((id, RowId::of(&p)));
        }
        return;
    }
    check_runtime(app, &p);
}

/// **Use** on a subscription app whose row this book no longer has (removed in Settings): the
/// row is written again as Kassiber seeds it (not acknowledged, so the check still asks first),
/// then set up as usual. Writing it contacts nothing.
fn restore_agent(app: &mut App, name: &str) {
    let Some(all) = app.assistant.providers.ready() else {
        return;
    };
    let rows: Vec<(String, String)> = all
        .iter()
        .map(|p| (p.name.clone(), p.base_url.clone()))
        .collect();
    let Some((_, label, url)) = super::setup::missing_agents(&rows)
        .into_iter()
        .find(|(n, _, _)| n == name)
    else {
        return;
    };
    let args = super::setup::restore_args(name, label, url);
    app.assistant.checks.starting = Some(name.to_owned());
    app.assistant.checks.failure = None;
    // The answer is applied to `checks`, which a book reset replaces: it holds the ticket.
    let ticket = app.send_ticket("ai.providers.create", args, "assistant.setup_create");
    app.assistant
        .checks
        .create_ids
        .push((ticket, name.to_owned()));
}

/// `check(row)` of `useAiProviderChecks`: offline refusal, acknowledgement, then the check.
fn check_runtime(app: &mut App, p: &Provider) {
    app.assistant.checks.refusals.remove(&p.name);
    if offline(app) && p.kind != "local" {
        app.assistant
            .checks
            .refusals
            .insert(p.name.clone(), "offline");
        app.assistant.checks.starting = None;
        return;
    }
    if p.kind != "local" && p.acknowledged_at.is_none() {
        let msg = Ask::tc("settings:ai.checkConfirm", 1, &[("names", &p.label())]);
        app.assistant.checks.confirm =
            Some((msg, After::SetUp(p.name.clone(), p.base_url.clone())));
        return;
    }
    run_runtime(app, p);
}

fn run_runtime(app: &mut App, p: &Provider) {
    if !app.prefs.ai_features {
        app.assistant.checks.starting = None;
        return;
    }
    app.assistant.checks.runtime_pending.insert(p.name.clone());
    let args = if super::model::is_cli_locator(&p.base_url) {
        json!({"provider": p.name, "base_url": p.base_url, "refresh": true})
    } else {
        // An HTTP provider's check is its model list.
        json!({"provider": p.name, "base_url": p.base_url, "refresh": true})
    };
    let kind = if super::model::is_cli_locator(&p.base_url) {
        "ai.provider_runtime.status"
    } else {
        "ai.list_models"
    };
    if let Some(id) = app.send(kind, args, "assistant.setup_check") {
        app.assistant.checks.runtime_ids.push((id, RowId::of(p)));
    }
    app.assistant.checks.starting = None;
    app.assistant.checks.checked = Some(p.name.clone());
}

/// The confirmation's OK.
pub fn accept(app: &mut App) {
    let Some((_, after)) = app.assistant.checks.confirm.take() else {
        return;
    };
    // The acknowledgement names the endpoint the question was about: a row edited while it
    // was open is refused by the daemon (`ai_provider_changed`) and stays unacknowledged.
    let (name, url) = match &after {
        After::Pick(p, _, url) | After::Discover(p, url) | After::SetUp(p, url) => {
            (p.clone(), url.clone())
        }
    };
    if !app.prefs.ai_features {
        return;
    }
    app.assistant.checks.ack_error = None;
    if let Some(id) = app.send(
        "ai.providers.acknowledge",
        json!({"name": name, "base_url": url}),
        "assistant.ack",
    ) {
        app.assistant.checks.acks.push((id, after));
    }
}

/// The confirmation's Cancel (Escape, the scrim): nothing is acknowledged or contacted.
pub fn cancel(app: &mut App) {
    if let Some((_, After::SetUp(name, _))) = app.assistant.checks.confirm.take() {
        app.assistant.checks.refusals.insert(name, "declined");
        app.assistant.checks.starting = None;
    }
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    match tag {
        "assistant.ack" => {
            let mut list = std::mem::take(&mut app.assistant.checks.acks);
            let after = take(app, &mut list);
            app.assistant.checks.acks = list;
            let Some(after) = after else { return };
            if let Some(e) = &r.error {
                app.assistant.checks.ack_error = Some(e.clone());
                if let After::SetUp(n, _) = &after {
                    app.assistant.checks.failure = Some((n.clone(), e.clone()));
                    app.assistant.checks.starting = None;
                }
                return;
            }
            // The rows now carry the acknowledgement (`providersQuery.refetch()`).
            super::load_providers(app);
            match after {
                // The pick holds on the row the question was about, or is not made.
                After::Pick(p, m, url) => match find(app, &p) {
                    Some(row) if row.base_url == url => super::picker::commit_pick(app, &row, &m),
                    _ => app.assistant.checks.ack_error = Some(t("settings:ai.status.changed")),
                },
                // The check goes to the endpoint it was asked for, or nowhere: a row edited
                // while the question was open is not contacted.
                After::Discover(p, url) => match find(app, &p) {
                    Some(row) if row.base_url == url => run_discovery(app, &row),
                    _ => {
                        let e = t("settings:ai.status.changed");
                        app.assistant.checks.check_errors.insert(p, (url, e));
                    }
                },
                After::SetUp(p, url) => match find(app, &p) {
                    Some(row) if row.base_url == url => run_runtime(app, &row),
                    _ => {
                        let e = t("settings:ai.status.changed");
                        app.assistant.checks.failure = Some((p, e));
                        app.assistant.checks.starting = None;
                    }
                },
            }
        }
        "assistant.check_models" => {
            let mut list = std::mem::take(&mut app.assistant.checks.check_ids);
            let at = take(app, &mut list);
            app.assistant.checks.check_ids = list;
            let Some((name, url)) = at else { return };
            app.assistant.checks.checking.remove(&name);
            match &r.error {
                Some(e) => {
                    let err = (url, e.clone());
                    app.assistant.checks.check_errors.insert(name, err);
                }
                None => store_listing(app, &name, &url, &r.data),
            }
        }
        "assistant.setup_enable" => {
            let mut list = std::mem::take(&mut app.assistant.checks.enable_ids);
            let pressed = take(app, &mut list);
            app.assistant.checks.enable_ids = list;
            let Some(pressed) = pressed else { return };
            let name = pressed.name.clone();
            match &r.error {
                Some(e) => {
                    app.assistant.checks.failure = Some((name, e.clone()));
                    app.assistant.checks.starting = None;
                }
                None => {
                    super::load_providers(app);
                    // A row replaced while it was switched on (another endpoint or kind under
                    // the name) is not contacted: the user presses Use again for it.
                    match find(app, &name) {
                        Some(mut p) if pressed.matches(&p) => {
                            p.enabled = true;
                            check_runtime(app, &p);
                        }
                        _ => {
                            let e = t("settings:ai.status.changed");
                            app.assistant.checks.failure = Some((name, e));
                            app.assistant.checks.starting = None;
                        }
                    }
                }
            }
        }
        "assistant.setup_create" => {
            let creates = &app.assistant.checks.create_ids;
            let Some(i) = creates.iter().position(|(t, _)| t.answers(app)) else {
                return;
            };
            let (_, name) = app.assistant.checks.create_ids.remove(i);
            super::load_providers(app);
            if let Some(e) = &r.error {
                app.assistant.checks.failure = Some((name, e.clone()));
                app.assistant.checks.starting = None;
                return;
            }
            // The reply is the new row: its check goes on from it (the list is still reloading).
            match Provider::parse_list(&json!({"providers": [r.data.clone()]})).pop() {
                Some(p) => check_runtime(app, &p),
                None => app.assistant.checks.starting = None,
            }
        }
        "assistant.setup_check" => {
            let mut list = std::mem::take(&mut app.assistant.checks.runtime_ids);
            let at = take(app, &mut list);
            app.assistant.checks.runtime_ids = list;
            let Some(checked) = at else { return };
            let (name, url) = (checked.name.clone(), checked.base_url.clone());
            app.assistant.checks.runtime_pending.remove(&name);
            super::load_providers(app);
            if let Some(e) = &r.error {
                app.assistant.checks.failure = Some((name.clone(), e.clone()));
                app.assistant.checks.checked = None;
                return;
            }
            if r.kind == "ai.provider_runtime.status" {
                keep_runtime(app, &name, &url, &r.data);
            } else {
                store_listing(app, &name, &url, &r.data);
            }
            // Only this check counts: a ready, fresh result makes the agent the chat's model.
            if app.assistant.checks.checked.as_deref() == Some(name.as_str()) {
                app.assistant.checks.checked = None;
                let stale = r.data["stale"].as_bool() == Some(true);
                let ready = r.kind != "ai.provider_runtime.status"
                    || r.data["providers"][0]["state"] == "ready";
                if ready && !stale {
                    let _ = app.send(
                        "ai.providers.set_default",
                        json!({"name": name}),
                        "assistant.set_default",
                    );
                    let model = find(app, &name)
                        .filter(|p| checked.matches(p))
                        .and_then(|p| p.default_model)
                        .filter(|m| !m.is_empty())
                        .unwrap_or_else(|| "default".into());
                    // Bound to the row that was checked: one changed since falls back.
                    super::choose(app, checked, model);
                    // Set up from Settings › Add provider: the page is done, as after a save.
                    let f = &mut app.settings.aiform;
                    if f.open && !f.edit && f.route == Some("app") && f.preset.is_none() {
                        f.open = false;
                        let _ = app.send("ai.providers.list", Value::Null, "settings.ai_providers");
                    }
                }
            }
        }
        "assistant.set_default" => super::load_providers(app),
        _ => {}
    }
}

/// A check run from Settings › Assistant (`settings::ai`), successful: the assistant shows what
/// it found (the models, the agent's state, the row now set up), and when the open book has no
/// usable model the chat takes this provider's, as **Use** on the assistant's setup does.
/// `checked` is the row as it was checked (its endpoint is the one the result belongs to);
/// `runtime` is a coding agent's `ai.provider_runtime.status`, else an `ai.list_models` reply;
/// `default_model` is the provider row's.
pub fn settings_checked(
    app: &mut App,
    checked: &RowId,
    runtime: bool,
    data: &Value,
    default_model: Option<&str>,
) {
    let (name, url) = (checked.name.as_str(), checked.base_url.as_str());
    super::load_providers(app);
    let listing = if runtime {
        let Some(listing) = keep_runtime(app, name, url, data) else {
            return;
        };
        listing
    } else {
        store_listing(app, name, url, data);
        data.clone()
    };
    if listing["stale"].as_bool() == Some(true) || listing["error"].is_object() {
        return;
    }
    let models = ModelRow::parse_list(&listing["models"]);
    let model = default_model
        .filter(|m| !m.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            models
                .iter()
                .find(|m| runtime || super::picker::data::runs_assistant(m))
                .map(|m| m.id.clone())
        });
    let Some(m) = model else { return };
    // A list still loading is no evidence against the saved choice: it stays until the list
    // can say whether its row is gone, changed or switched off, and this one waits as the
    // candidate, bound to the row that was checked.
    let Some(all) = app.assistant.providers.ready() else {
        if app.assistant.selection.is_some() {
            app.assistant.checks.candidate = Some((checked.clone(), m));
        } else {
            super::choose(app, checked.clone(), m);
        }
        return;
    };
    let usable = |r: &RowId| all.iter().any(|p| p.enabled && r.matches(p));
    let chosen = app.assistant.selection.is_some()
        && app.assistant.selection_row.as_ref().is_some_and(usable);
    // A row replaced since it was checked (another endpoint or kind) does not take the chat.
    if !chosen && usable(checked) {
        super::choose(app, checked.clone(), m);
    }
}

/// Keeps a coding agent's runtime check taken at `url` (its status line) and, when the agent is
/// ready, its models as the picker's listing, which is returned; otherwise the agent's listing
/// goes, so models from an earlier check are no longer offered.
fn keep_runtime(app: &mut App, name: &str, url: &str, data: &Value) -> Option<Value> {
    app.assistant.runtime.retain(|(n, _)| n != name);
    let kept = super::picker::data::stamp(data, url);
    app.assistant.runtime.push((name.to_owned(), kept));
    let st = &data["providers"][0];
    if st["state"] != "ready" {
        app.assistant.picker.listings.remove(name);
        return None;
    }
    let listing = json!({"provider": name, "models": st["models"],
        "checked_at": data["checked_at"], "stale": data["stale"], "error": data["error"]});
    store_listing(app, name, url, &listing);
    Some(listing)
}

/// Keeps a model list for the picker, as taken at `url` (the endpoint that was checked).
pub fn store_listing(app: &mut App, name: &str, url: &str, d: &Value) {
    let snap = Snapshot {
        models: ModelRow::parse_list(&d["models"]),
        stale: d["stale"].as_bool().unwrap_or(false),
        error: d["error"]["message"].as_str().map(str::to_owned),
        checked_at: d["checked_at"].as_str().map(str::to_owned),
        endpoint: Some(url.to_owned()),
    };
    app.assistant.picker.listings.insert(name.to_owned(), snap);
}

/// The setup card's status line for an agent: (text, is error), or nothing.
pub fn setup_status(app: &App, name: &str) -> Option<(String, bool)> {
    let s = &app.assistant.checks;
    if s.runtime_pending.contains(name) || s.starting.as_deref() == Some(name) {
        return Some((t("settings:ai.status.checking"), false));
    }
    if let Some((n, e)) = &s.failure
        && n == name
    {
        return Some((e.clone(), true));
    }
    if s.refusals.get(name) == Some(&"offline") {
        return Some((t("settings:ai.status.offline"), false));
    }
    None
}

pub fn busy(app: &App, name: &str) -> bool {
    let s = &app.assistant.checks;
    s.runtime_pending.contains(name)
        || s.starting.is_some()
        || s.acks
            .iter()
            .any(|(_, a)| matches!(a, After::SetUp(n, _) if n == name))
}

/// The confirmation as an alert dialog (`window.confirm`): the question, Cancel and OK.
pub fn dialog(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    let Some((msg, _)) = &app.assistant.checks.confirm else {
        return;
    };
    use crate::ui::button::{Size, Variant, button};
    crate::settings::controls::confirm_dialog(
        app,
        tk,
        layer,
        "asst-confirm-dialog",
        msg,
        button(
            tk,
            "asst-confirm-cancel",
            Variant::Outline,
            Size::Sm,
            None,
            &t("common:actions.cancel"),
            true,
        )
        .on_press(cancel),
        button(
            tk,
            "asst-confirm-ok",
            Variant::Default,
            Size::Sm,
            None,
            &t("common:actions.ok"),
            true,
        )
        .autofocus()
        .on_press(accept),
        cancel,
    );
}

/// Escape closes the confirmation (Cancel).
pub fn on_escape(app: &mut App) -> bool {
    if app.assistant.checks.confirm.is_some() {
        cancel(app);
        return true;
    }
    false
}

#[cfg(test)]
mod settings_check_tests {
    use super::*;
    use crate::app::Load;

    pub(super) fn rid(name: &str, url: &str) -> RowId {
        let kind = if url.starts_with("http://localhost") {
            "local"
        } else {
            "remote"
        };
        RowId {
            name: name.into(),
            kind: kind.into(),
            base_url: url.into(),
        }
    }

    /// A check run from Settings before the assistant has loaded its provider list keeps the
    /// saved model: a list still loading says nothing about whether its provider is gone.
    #[test]
    fn a_check_keeps_the_saved_model_while_the_list_loads() {
        let mut app = crate::app::tests::quiet_app();
        app.prefs.ai_features = true;
        app.assistant.selection = Some(("ollama".into(), "qwen3.6:35b".into()));
        app.assistant.providers = Load::Idle;
        let listing = json!({"provider": "codex", "models": [{"id": "gpt-6.2-sol"}],
            "checked_at": "2026-12-04T10:00:00Z"});
        settings_checked(
            &mut app,
            &rid("codex", "codex-cli://default"),
            false,
            &listing,
            Some("gpt-6.2-sol"),
        );
        assert!(matches!(app.assistant.providers, Load::Loading));
        assert_eq!(
            app.assistant.selection,
            Some(("ollama".into(), "qwen3.6:35b".into()))
        );
    }
}

#[cfg(test)]
mod tests {
    use super::settings_check_tests::rid;
    use super::*;
    use crate::app::Load;
    use crate::app::tests::{answer, inject, quiet_app};

    fn rows(rows: Value) -> Load<Vec<Provider>> {
        Load::Ready(Provider::parse_list(&json!({ "providers": rows })))
    }

    fn codex(url: &str, kind: &str) -> Value {
        json!({"name": "codex", "display_name": "Codex", "base_url": url, "kind": kind,
            "enabled": true})
    }

    /// A request that reaches a provider (a cached read is a display read).
    fn probes(app: &App) -> Vec<&Value> {
        app.sent
            .iter()
            .filter(|(k, a)| {
                (k == "ai.list_models" || k == "ai.provider_runtime.status")
                    && a["cached_only"].as_bool() != Some(true)
            })
            .map(|(_, a)| a)
            .collect()
    }

    fn ready_runtime(model: &str) -> Value {
        json!({"providers": [{"state": "ready", "models": [{"id": model}]}],
            "checked_at": "2026-12-01T10:00:00Z", "stale": false})
    }

    /// Codex deleted in Settings after the assistant read its rows: **Use** writes the row
    /// again instead of checking the deleted one.
    #[test]
    fn use_after_a_settings_delete_writes_the_app_again() {
        let mut app = quiet_app();
        app.assistant.providers = rows(json!([codex("codex-cli://default", "remote")]));
        let id = inject(&mut app, "ai.providers.list", "settings.ai_providers_after");
        answer(&mut app, &id, "ai.providers.list", json!({"providers": []}));
        app.pump();
        set_up(&mut app, "codex");
        assert!(
            app.sent
                .iter()
                .any(|(k, a)| k == "ai.providers.create" && a["base_url"] == "codex-cli://default"),
            "{:?}",
            app.sent
        );
        assert!(app.assistant.checks.confirm.is_none());
    }

    /// Checked in Settings while the assistant's rows were loading, Codex waits as the
    /// candidate: once the rows show the saved choice is not this book's, Codex takes it, not
    /// the book's default.
    #[test]
    fn a_settings_check_during_loading_wins_over_the_default() {
        let mut app = quiet_app();
        app.assistant.providers = Load::Loading;
        app.assistant.selection = Some(("gone".into(), "m".into()));
        settings_checked(
            &mut app,
            &rid("codex", "codex-cli://default"),
            true,
            &ready_runtime("gpt-x"),
            None,
        );
        assert_eq!(
            app.assistant.selection,
            Some(("gone".into(), "m".into())),
            "a loading list is no evidence against the saved choice"
        );
        let mut ollama = json!({"name": "ollama", "base_url": "http://localhost:11434/v1",
            "kind": "local", "enabled": true, "is_default": true, "default_model": "llama"});
        ollama["acknowledged_at"] = Value::Null;
        app.assistant.providers = rows(json!([ollama, codex("codex-cli://default", "remote")]));
        super::super::picker::poll(&mut app, &mut rune::Tx::default());
        assert_eq!(
            app.assistant.selection,
            Some(("codex".into(), "gpt-x".into()))
        );
    }

    /// A Settings check before the assistant read its rows fills only that agent's entry: the
    /// other agents' saved checks are still read (`cached_only`), the checked one is not
    /// replaced by an older read.
    #[test]
    fn a_settings_check_first_does_not_hide_the_other_agents_saved_checks() {
        let mut app = quiet_app();
        settings_checked(
            &mut app,
            &rid("codex", "codex-cli://default"),
            true,
            &ready_runtime("gpt-x"),
            None,
        );
        let id = inject(&mut app, "ai.providers.list", "assistant.providers");
        let claude = json!({"name": "claude", "base_url": "claude-cli://default",
            "kind": "remote", "enabled": true});
        answer(
            &mut app,
            &id,
            "ai.providers.list",
            json!({"providers": [claude, codex("codex-cli://default", "remote")]}),
        );
        app.pump();
        let cached: Vec<&str> = app
            .sent
            .iter()
            .filter(|(k, a)| k == "ai.provider_runtime.status" && a["cached_only"] == true)
            .filter_map(|(_, a)| a["provider"].as_str())
            .collect();
        assert_eq!(cached, ["claude"]);
        assert!(probes(&app).is_empty());
    }

    /// **Use** waiting for its acknowledgement goes to the endpoint it was pressed for: a row
    /// changed to a local server meanwhile is not contacted.
    #[test]
    fn use_after_the_acknowledgement_keeps_its_endpoint() {
        let mut app = quiet_app();
        app.assistant.providers = rows(json!([codex("codex-cli://default", "remote")]));
        set_up(&mut app, "codex");
        let Some((_, after)) = app.assistant.checks.confirm.take() else {
            panic!("an off-device check asks first");
        };
        assert_eq!(
            after,
            After::SetUp("codex".into(), "codex-cli://default".into())
        );
        app.assistant.providers = rows(json!([codex("http://localhost:8080/v1", "local")]));
        let id = inject(&mut app, "ai.providers.acknowledge", "assistant.ack");
        app.assistant.checks.acks.push((id.clone(), after));
        answer(&mut app, &id, "ai.providers.acknowledge", json!({}));
        app.pump();
        assert!(probes(&app).is_empty(), "{:?}", app.sent);
        assert_eq!(
            app.assistant.checks.failure,
            Some(("codex".into(), t("settings:ai.status.changed")))
        );
    }
    /// Checked in Settings while the rows loaded, Codex waits as the candidate bound to the row
    /// it checked: replaced meanwhile (a server now called `codex`), the replacement does not
    /// take the chat; the book's default does.
    #[test]
    fn a_settings_check_s_replaced_row_does_not_take_the_chat() {
        let mut app = quiet_app();
        app.assistant.providers = Load::Loading;
        app.assistant.selection = Some(("gone".into(), "m".into()));
        settings_checked(
            &mut app,
            &rid("codex", "codex-cli://default"),
            true,
            &ready_runtime("gpt-x"),
            None,
        );
        let ollama = json!({"name": "ollama", "base_url": "http://localhost:11434/v1",
            "kind": "local", "enabled": true, "is_default": true, "default_model": "llama"});
        let replaced = json!({"name": "codex", "base_url": "https://llm.example.net/v1",
            "kind": "remote", "enabled": true, "acknowledged_at": "2026-12-01T00:00:00Z"});
        app.assistant.providers = rows(json!([ollama, replaced]));
        super::super::picker::poll(&mut app, &mut rune::Tx::default());
        assert_eq!(
            app.assistant.selection,
            Some(("ollama".into(), "llama".into()))
        );
    }

    /// **Use** on a switched-off row checks the row it was pressed for: a replacement the list
    /// brought before the switch-on answered (here a local server, which needs no
    /// acknowledgement) is not contacted; the unchanged row is checked at its locator.
    #[test]
    fn use_of_a_switched_off_row_checks_only_the_row_it_was_pressed_for() {
        let pressed = || {
            let mut off = codex("codex-cli://default", "remote");
            off["enabled"] = json!(false);
            off["acknowledged_at"] = json!("2026-12-01T00:00:00Z");
            off
        };
        let run = |listed: Value| {
            let mut app = quiet_app();
            app.prefs.ai_features = true;
            app.assistant.providers = rows(json!([pressed()]));
            set_up(&mut app, "codex");
            assert_eq!(
                app.sent.last().map(|(k, _)| k.as_str()),
                Some("ai.providers.update")
            );
            // Answer the switch-on through a stand-in with the same continuation.
            let id = inject(&mut app, "ai.providers.update", "assistant.setup_enable");
            app.assistant.checks.enable_ids[0].0 = id.clone();
            app.assistant.providers = rows(json!([listed]));
            answer(&mut app, &id, "ai.providers.update", json!({}));
            app.pump();
            app
        };
        let app = run(codex("http://localhost:8080/v1", "local"));
        assert!(probes(&app).is_empty(), "{:?}", app.sent);
        assert_eq!(
            app.assistant.checks.failure,
            Some(("codex".into(), t("settings:ai.status.changed")))
        );
        let app = run(pressed());
        let sent = probes(&app);
        assert_eq!(sent.len(), 1, "{:?}", app.sent);
        assert_eq!(sent[0]["base_url"], "codex-cli://default");
    }

    /// A model check's error belongs to the endpoint that was checked, like its results: the
    /// row edited to another endpoint shows none.
    #[test]
    fn a_check_error_stays_with_its_endpoint() {
        let mut app = quiet_app();
        let work = |url: &str| {
            json!([{"name": "work", "base_url": url, "kind": "remote", "enabled": true,
                "acknowledged_at": "2026-12-04T00:00:00Z"}])
        };
        app.assistant.providers = rows(work("https://a.example/v1"));
        app.assistant.checks.check_errors.insert(
            "work".into(),
            ("https://a.example/v1".into(), "unreachable".into()),
        );
        let p = find(&app, "work").unwrap();
        assert_eq!(
            super::super::picker::provider_warning(&app, &p).as_deref(),
            Some("unreachable")
        );
        app.assistant.providers = rows(work("https://b.example/v1"));
        let p = find(&app, "work").unwrap();
        assert_eq!(super::super::picker::provider_warning(&app, &p), None);
    }

    /// The agents' saved checks restored for the picker answer the provider and endpoint each
    /// read was sent for, by ticket; one answering after a book reset reaches nobody.
    #[test]
    fn restored_runtime_checks_belong_to_the_read_that_asked() {
        use crate::app::tests::inject_ticket;
        let mut app = quiet_app();
        let (first, t1) =
            inject_ticket(&mut app, "ai.provider_runtime.status", "assistant.runtime");
        let (second, t2) =
            inject_ticket(&mut app, "ai.provider_runtime.status", "assistant.runtime");
        app.assistant.runtime_reads = vec![
            (t1, "codex".into(), "codex-cli://default".into()),
            (t2, "codex".into(), "claude-cli://default".into()),
        ];
        let mut data = ready_runtime("gpt-x");
        data["provider"] = json!("codex");
        answer(&mut app, &first, "ai.provider_runtime.status", data.clone());
        app.pump();
        assert_eq!(app.assistant.runtime.len(), 1);
        assert!(super::super::picker::data::stamped_for(
            &app.assistant.runtime[0].1,
            "codex-cli://default"
        ));
        app.reset_book_state();
        answer(&mut app, &second, "ai.provider_runtime.status", data);
        app.pump();
        assert!(app.assistant.runtime.is_empty());
    }

    /// The acknowledgement names the endpoint the confirmation asked about, so the daemon can
    /// refuse it for a row pointed elsewhere while the question was open.
    #[test]
    fn the_acknowledgement_names_the_endpoint_that_was_confirmed() {
        let mut app = quiet_app();
        let remote = json!({"name": "work", "base_url": "https://a.example/v1",
            "kind": "remote", "enabled": true});
        app.assistant.providers = rows(json!([remote]));
        pick(&mut app, "work", "m1");
        assert!(app.assistant.checks.confirm.is_some());
        let edited = json!({"name": "work", "base_url": "https://b.example/v1",
            "kind": "remote", "enabled": true});
        app.assistant.providers = rows(json!([edited]));
        accept(&mut app);
        let acks: Vec<&Value> = app
            .sent
            .iter()
            .filter(|(k, _)| k == "ai.providers.acknowledge")
            .map(|(_, a)| a)
            .collect();
        assert_eq!(
            acks,
            [&json!({"name": "work", "base_url": "https://a.example/v1"})]
        );
    }
    /// A check's results belong to the endpoint that was checked: a row edited to another one
    /// keeps its name but shows none of the old endpoint's models or agent state.
    #[test]
    fn results_stay_with_the_endpoint_that_was_checked() {
        let mut app = quiet_app();
        let work = |url: &str| {
            json!([{"name": "work", "base_url": url, "kind": "remote", "enabled": true,
                "acknowledged_at": "2026-12-04T00:00:00Z"}])
        };
        app.assistant.providers = rows(work("https://a.example/v1"));
        let listing = json!({"provider": "work", "models": [{"id": "a-model"}],
            "checked_at": "2026-12-04T10:00:00Z"});
        settings_checked(
            &mut app,
            &rid("work", "https://a.example/v1"),
            false,
            &listing,
            None,
        );
        let row = |app: &App| find(app, "work").unwrap();
        assert!(super::super::picker::snapshot(&app, &row(&app)).is_some());
        app.assistant.providers = rows(work("https://b.example/v1"));
        assert!(super::super::picker::snapshot(&app, &row(&app)).is_none());
        // The same for a coding agent's runtime check after its locator changed.
        app.assistant.providers = rows(json!([codex("codex-cli://default", "remote")]));
        settings_checked(
            &mut app,
            &rid("codex", "codex-cli://default"),
            true,
            &ready_runtime("gpt-x"),
            None,
        );
        assert!(super::super::picker::snapshot(&app, &find(&app, "codex").unwrap()).is_some());
        app.assistant.providers = rows(json!([codex("claude-cli://default", "remote")]));
        app.assistant.picker.listings.clear();
        assert!(super::super::picker::snapshot(&app, &find(&app, "codex").unwrap()).is_none());
    }
}
