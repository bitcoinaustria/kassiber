//! The assistant setup's form (AiProviderForm.tsx, aiProviderFormModel.ts, aiProviderTest.ts):
//! the presets of each way to reach a model, the name / address / key, the off-device
//! acknowledgement, the default model with Test connection, and the save. The view is the
//! shared setup in `crate::assistant::setup`; each host keeps its own copy of this form
//! ([`Slot`]).
//!
//! Nothing contacts the provider until Test connection (`ai.test_connection`), and saving a CLI
//! proxy reads its model list once (`ai.list_models refresh`): both only from those presses.
//! The API key field is masked and its value is sent only to the daemon, which keeps it in the
//! system keychain; it is never logged.

use rune::{El, TextEdit, col, text};
use serde_json::{Value, json};

use super::controls::PressIf;
use super::model::{auto_remote_reason, http_origin, is_native_locator};
use super::send;
use crate::app::{App, Reply};
use crate::i18n::{t, tr};
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};

pub struct Preset {
    pub id: &'static str,
    pub label: &'static str,
    pub display_name: &'static str,
    pub base_url: &'static str,
    pub kind: &'static str,
    pub default_model: &'static str,
    pub hint: &'static str,
    pub command: Option<&'static str>,
    pub key_required: bool,
    pub custom: bool,
    pub url_placeholder: Option<&'static str>,
    /// The wire format a server is known to speak only (else `auto`, which detects it).
    pub api_format: Option<&'static str>,
    /// The key stays required at another address too (Maple's Local API on another port);
    /// otherwise only the preset's own address requires it.
    pub key_at_any_address: bool,
}

#[allow(clippy::too_many_arguments)]
const fn pr(
    id: &'static str,
    label: &'static str,
    display_name: &'static str,
    base_url: &'static str,
    kind: &'static str,
    default_model: &'static str,
    hint: &'static str,
    command: Option<&'static str>,
) -> Preset {
    Preset {
        id,
        label,
        display_name,
        base_url,
        kind,
        default_model,
        hint,
        command,
        key_required: false,
        custom: false,
        url_placeholder: None,
        api_format: None,
        key_at_any_address: false,
    }
}

pub static PRESETS: [Preset; 15] = [
    pr(
        "ollama",
        "Ollama",
        "Ollama",
        "http://localhost:11434/v1",
        "local",
        "qwen3.6:35b",
        "ollama",
        Some("ollama serve"),
    ),
    pr(
        "lmstudio",
        "LM Studio",
        "LM Studio",
        "http://localhost:1234/v1",
        "local",
        "",
        "lmstudio",
        Some("lms server start"),
    ),
    pr(
        "vllm",
        "vLLM",
        "vLLM",
        "http://127.0.0.1:8000/v1",
        "local",
        "",
        "vllm",
        Some("vllm serve <model> --enable-auto-tool-choice --tool-call-parser hermes"),
    ),
    pr(
        "llamacpp",
        "llama.cpp",
        "llama.cpp",
        "http://127.0.0.1:8080/v1",
        "local",
        "",
        "llamacpp",
        Some("llama-server -m <model.gguf> --jinja"),
    ),
    pr(
        "omlx",
        "oMLX",
        "oMLX",
        "http://127.0.0.1:8000/v1",
        "local",
        "",
        "omlx",
        Some("omlx start"),
    ),
    // Maple's Local API (Maple Work's Settings → API, or the Maple app's Local Proxy) speaks
    // Chat Completions only, needs a key made there on every request, and forwards prompts to
    // Maple's attested enclave: an off-device `tee` provider on a loopback address.
    Preset {
        key_required: true,
        key_at_any_address: true,
        api_format: Some("chat_completions"),
        ..pr(
            "maple",
            "Maple",
            "Maple",
            "http://127.0.0.1:8080/v1",
            "tee",
            "",
            "maple",
            None,
        )
    },
    Preset {
        key_required: true,
        ..pr(
            "openai",
            "OpenAI",
            "OpenAI",
            "https://api.openai.com/v1",
            "remote",
            "",
            "openai",
            None,
        )
    },
    Preset {
        key_required: true,
        ..pr(
            "openrouter",
            "OpenRouter",
            "OpenRouter",
            "https://openrouter.ai/api/v1",
            "remote",
            "",
            "openrouter",
            None,
        )
    },
    Preset {
        custom: true,
        ..pr(
            "openai-compatible",
            "OpenAI-compatible",
            "",
            "",
            "local",
            "",
            "custom",
            None,
        )
    },
    Preset {
        custom: true,
        ..pr(
            "openai-compatible-api",
            "OpenAI-compatible API",
            "",
            "",
            "remote",
            "",
            "customApi",
            None,
        )
    },
    pr(
        "claude-cli",
        "Claude CLI",
        "Claude CLI",
        "claude-cli://default",
        "remote",
        "default",
        "cli",
        None,
    ),
    pr(
        "codex-cli",
        "Codex CLI",
        "Codex CLI",
        "codex-cli://default",
        "remote",
        "default",
        "cli",
        None,
    ),
    pr(
        "opencode-cli",
        "OpenCode CLI",
        "OpenCode CLI",
        "opencode-cli://default",
        "remote",
        "",
        "cli",
        None,
    ),
    pr(
        "copilot-cli",
        "GitHub Copilot CLI",
        "GitHub Copilot CLI",
        "copilot-cli://default",
        "remote",
        "default",
        "cli",
        None,
    ),
    Preset {
        url_placeholder: Some("http://127.0.0.1:8317/v1"),
        ..pr(
            "cli-proxy",
            "CLI proxy",
            "CLI proxy",
            "",
            "cli_proxy",
            "",
            "cliProxy",
            None,
        )
    },
];

pub const ROUTES: [(&str, &[&str]); 3] = [
    (
        "local",
        &[
            "ollama",
            "lmstudio",
            "vllm",
            "llamacpp",
            "omlx",
            "openai-compatible",
        ],
    ),
    (
        "app",
        &[
            "claude-cli",
            "codex-cli",
            "opencode-cli",
            "copilot-cli",
            "cli-proxy",
        ],
    ),
    (
        "api",
        &["maple", "openai", "openrouter", "openai-compatible-api"],
    ),
];

pub fn preset(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}

/// Whether a way offers this preset: its own way, or (Maple, a plan reached with a key) the
/// subscription way too.
pub fn offered_in(id: &str, route: Option<&str>) -> bool {
    let Some(route) = route else {
        return false;
    };
    route_for(id) == Some(route) || (id == "maple" && route == "app")
}

pub fn route_for(id: &str) -> Option<&'static str> {
    ROUTES
        .iter()
        .find(|(_, ids)| ids.contains(&id))
        .map(|(r, _)| *r)
}

/// A test run and the values it tested (`target`) and listed (`listing`).
#[derive(Clone, Default)]
pub struct TestRun {
    /// "idle" | "running" | "ok" | "no_model" | "fail".
    pub state: &'static str,
    pub target: String,
    pub listing: String,
    pub data: Value,
    pub message: String,
}

/// Which copy of the form: each host of the shared setup (`crate::assistant::setup`) keeps its
/// own, so the assistant's choice and an open Settings page never overwrite each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    /// Settings › Assistant › Add / edit provider.
    Settings,
    /// The assistant page and side panel while no model is chosen.
    Assistant,
    /// The onboarding AI step: a draft saved when setup finishes. Never tests or saves on its
    /// own; there is no book to ask yet.
    Onboarding,
}

impl Slot {
    /// The element key prefix of this copy's controls.
    pub fn key(self) -> &'static str {
        match self {
            Slot::Settings => "set-aif",
            Slot::Assistant => "asst-setup",
            Slot::Onboarding => "onb-ai",
        }
    }
}

#[derive(Clone, Default)]
pub struct AiForm {
    pub open: bool,
    pub initial: Option<Value>,
    /// Opened from a saved provider's Edit (not the choice of a way and a preset).
    pub edit: bool,
    pub name: TextEdit,
    pub base_url: TextEdit,
    pub api_key: TextEdit,
    pub key_origin: Option<String>,
    pub key_cleared: bool,
    pub model: TextEdit,
    pub kind: String,
    pub notes: TextEdit,
    pub remote_ack: bool,
    pub auto_remote: Option<&'static str>,
    pub preset: Option<&'static str>,
    pub route: Option<&'static str>,
    pub api_format: &'static str,
    pub omit_store: bool,
    pub restrict: bool,
    pub settings_url: String,
    pub endpoint_reset: Option<&'static str>,
    pub advanced_open: bool,
    pub error: Option<String>,
    pub test: TestRun,
    /// The provider being saved, while its follow-up writes (key, proxy models) run.
    pub saving: Option<String>,
    /// A save reached the provider row but its follow-up model check failed.
    pub retry_proxy_check: bool,
    /// Which opening of the form this is (`Settings::aiform_opens`).
    pub opening: u64,
    /// Onboarding only: the subscription agent chosen (a seeded provider's name).
    pub agent: Option<&'static str>,
}

pub fn form(app: &App, slot: Slot) -> &AiForm {
    match slot {
        Slot::Settings => &app.settings.aiform,
        Slot::Assistant => &app.assistant.setup,
        Slot::Onboarding => &app.onboarding.form.ai,
    }
}

pub fn form_mut(app: &mut App, slot: Slot) -> &mut AiForm {
    match slot {
        Slot::Settings => &mut app.settings.aiform,
        Slot::Assistant => &mut app.assistant.setup,
        Slot::Onboarding => &mut app.onboarding.form.ai,
    }
}

fn te(s: &str) -> TextEdit {
    TextEdit::new(s)
}

fn idle() -> TestRun {
    TestRun {
        state: "idle",
        ..Default::default()
    }
}

/// A fresh form for `slot` (nothing chosen).
pub fn blank(app: &mut App) -> AiForm {
    app.settings.aiform_opens += 1;
    AiForm {
        opening: app.settings.aiform_opens,
        open: true,
        kind: "local".into(),
        api_format: "auto",
        test: idle(),
        ..AiForm::default()
    }
}

/// Starts the assistant's or onboarding's copy over.
pub fn reset(app: &mut App, slot: Slot) {
    let f = blank(app);
    *form_mut(app, slot) = f;
}

pub fn open_add(app: &mut App) {
    app.settings.aiform = blank(app);
    // The subscription rows are the saved agents: a display read of the provider list.
    if app.prefs.ai_features && !matches!(app.assistant.providers, crate::app::Load::Ready(_)) {
        crate::assistant::load_providers(app);
    }
    super::subpage::opened(
        app,
        super::subpage::Kind::AiProvider,
        Some("set-ai-add".into()),
    );
}

/// The form's fields from a saved provider row.
fn fill_from(f: &mut AiForm, p: &Value) {
    let s = |k: &str| p[k].as_str().unwrap_or("").to_owned();
    let fmt = match p["api_format"].as_str() {
        Some("responses") => "responses",
        Some("chat_completions") => "chat_completions",
        _ => "auto",
    };
    let omit = p["omit_store_field"].as_bool() == Some(true);
    f.name = te(p["display_name"].as_str().unwrap_or(&s("name")));
    f.base_url = te(&s("base_url"));
    f.kind = p["kind"].as_str().unwrap_or("local").to_owned();
    f.notes = te(&s("notes"));
    f.api_format = fmt;
    f.omit_store = omit;
    f.restrict = p["agent_access"].as_str() == Some("restricted");
    f.settings_url = s("base_url").trim().to_owned();
    f.advanced_open = fmt != "auto" || omit;
    f.api_key = te("");
    f.key_origin = None;
    f.key_cleared = false;
    f.auto_remote = None;
    f.endpoint_reset = None;
    f.remote_ack = false;
    f.test = idle();
    f.retry_proxy_check = false;
    f.initial = Some(p.clone());
}

/// The preset a saved provider row stands for: same address and kind (Maple and llama.cpp share
/// `127.0.0.1:8080`, one off-device, one local), or, for a preset whose rules hold at any
/// address (Maple on another port), its own name and kind.
fn saved_preset(row: &Value, url: &str, kind: &str) -> Option<&'static str> {
    let name = row["name"].as_str().unwrap_or("");
    PRESETS
        .iter()
        .filter(|pr| !pr.custom && !pr.base_url.is_empty() && pr.kind == kind)
        .find(|pr| pr.base_url == url || (pr.key_at_any_address && pr.id == name))
        .map(|pr| pr.id)
}

pub fn open_edit(app: &mut App, name: &str) {
    let Some(p) = super::ai::providers(app)
        .into_iter()
        .find(|p| p["name"].as_str() == Some(name))
    else {
        return;
    };
    let mut f = blank(app);
    fill_from(&mut f, &p);
    f.model = te(p["default_model"].as_str().unwrap_or(""));
    f.edit = true;
    let url = f.base_url.text.trim().to_owned();
    f.preset = saved_preset(&p, &url, &f.kind);
    f.route = Some(match f.kind.as_str() {
        "local" => "local",
        "cli_proxy" => "app",
        _ if is_native_locator(&url) => "app",
        _ => "api",
    });
    app.settings.aiform = f;
    super::subpage::opened(
        app,
        super::subpage::Kind::AiProvider,
        Some(format!("set-ai-card-{name}-edit")),
    );
}

/// Scene helper: pick a route and preset as the user would.
pub fn scene_pick(app: &mut App, slot: Slot, route: &'static str, id: &str) {
    if !form(app, slot).open {
        reset(app, slot);
    }
    form_mut(app, slot).route = Some(route);
    if let Some(p) = preset(id) {
        apply_preset(app, slot, p);
    }
}

/// Choosing a way: it opens in place; choosing it again closes it.
pub fn choose_route(app: &mut App, slot: Slot, route: &'static str) {
    if !form(app, slot).open {
        reset(app, slot);
    }
    if slot == Slot::Onboarding {
        app.onboarding.form.ai_off = false;
    }
    let f = form_mut(app, slot);
    f.error = None;
    if f.route == Some(route) {
        f.route = None;
        return;
    }
    f.route = Some(route);
    if f.preset.is_some_and(|p| !offered_in(p, Some(route))) {
        f.preset = None;
    }
    if route != "app" {
        f.agent = None;
    }
}

/// The saved providers this copy can see (Settings' list, else the assistant's).
fn saved(app: &App, slot: Slot) -> Vec<Value> {
    if slot == Slot::Onboarding {
        return vec![];
    }
    let list = super::ai::providers(app);
    if !list.is_empty() {
        return list;
    }
    app.assistant
        .providers
        .ready()
        .map(|l| l.iter().map(|p| p.raw.clone()).collect())
        .unwrap_or_default()
}

/// The saved provider a preset stands for (Ollama and oMLX are seeded): saving updates it
/// rather than failing on a second row with the same name.
fn saved_match(app: &App, slot: Slot, p: &Preset) -> Option<Value> {
    if p.custom || p.display_name.is_empty() {
        return None;
    }
    let name = p.display_name.trim().to_lowercase();
    saved(app, slot).into_iter().find(|s| {
        s["name"].as_str() == Some(name.as_str())
            || (is_native_locator(p.base_url) && s["base_url"].as_str() == Some(p.base_url))
    })
}

/// The saved provider a new one from the assistant's setup takes the place of: one with the
/// same name. Onboarding saves its choice without a test, so a provider it saved with no model
/// leaves the assistant asking for setup; adding it there again updates that provider rather
/// than failing on a second row with the same name. Settings' Add keeps refusing the duplicate.
fn adopted(app: &App, slot: Slot) -> Option<String> {
    let f = form(app, slot);
    if slot != Slot::Assistant || editing(f) {
        return None;
    }
    let name = f.name.text.trim().to_lowercase();
    if name.is_empty() {
        return None;
    }
    saved(app, slot).into_iter().find_map(|s| {
        let stored = s["name"].as_str()?;
        let label = s["display_name"].as_str().unwrap_or(stored);
        (stored.to_lowercase() == name || label.trim().to_lowercase() == name)
            .then(|| stored.to_owned())
    })
}

pub fn apply_preset(app: &mut App, slot: Slot, p: &'static Preset) {
    let found = saved_match(app, slot, p);
    let f = form_mut(app, slot);
    f.route = route_for(p.id);
    f.error = None;
    f.api_key = te("");
    f.key_origin = None;
    f.key_cleared = false;
    f.api_format = p.api_format.unwrap_or("auto");
    f.omit_store = false;
    f.advanced_open = false;
    f.test = idle();
    f.endpoint_reset = None;
    f.settings_url = p.base_url.trim().to_owned();
    f.preset = Some(p.id);
    f.name = te(p.display_name);
    f.base_url = te(p.base_url);
    f.kind = p.kind.to_owned();
    f.auto_remote = None;
    f.model = te(p.default_model);
    f.retry_proxy_check = false;
    f.initial = None;
    f.notes = te(&if p.custom {
        String::new()
    } else if p.kind == "local" {
        tr("settings:aiProvider.presetNoteLocal", &[("label", p.label)])
    } else {
        tr(
            "settings:aiProvider.presetNoteRemote",
            &[("label", p.label)],
        )
    });
    f.remote_ack = false;
    if let Some(s) = found {
        fill_from(f, &s);
        if let Some(m) = s["default_model"].as_str().filter(|m| !m.is_empty()) {
            f.model = te(m);
        }
    }
}

pub fn editing(f: &AiForm) -> bool {
    f.initial.is_some()
}

/// `syncEndpointSettings`.
fn sync_endpoint(f: &mut AiForm) -> bool {
    let current = f.base_url.text.trim().to_owned();
    if f.settings_url.is_empty() {
        if !current.is_empty() {
            f.settings_url = current;
        }
        return false;
    }
    if current == f.settings_url {
        return false;
    }
    f.settings_url = current.clone();
    f.test = idle();
    // A preset's fixed format describes the server, not its address (Maple on another port
    // still speaks Chat Completions only), so it survives the change; a chosen one does not.
    let fixed = f.preset.and_then(preset).and_then(|p| p.api_format);
    let lost = if f.omit_store {
        Some("exemption")
    } else if f.api_format != "auto" && Some(f.api_format) != fixed {
        Some("format")
    } else {
        None
    };
    f.api_format = fixed.unwrap_or("auto");
    f.omit_store = false;
    let shown = lost.filter(|_| !is_native_locator(&current));
    f.endpoint_reset = shown;
    shown.is_some()
}

/// Picking an API format or the store exemption first takes in an edited address.
pub fn touch_endpoint(f: &mut AiForm) {
    sync_endpoint(f);
    f.endpoint_reset = None;
}

/// `guardKeyOrigin`.
fn guard_key(f: &mut AiForm) -> bool {
    if f.api_key.text.trim().is_empty() {
        return false;
    }
    let origin = http_origin(&f.base_url.text);
    match &f.key_origin {
        None => {
            if origin.is_some() {
                f.key_origin = origin;
            }
            false
        }
        Some(k) if Some(k) == origin.as_ref() => false,
        Some(_) => {
            f.api_key = te("");
            f.key_origin = None;
            f.key_cleared = true;
            true
        }
    }
}

/// `applyUrlPosture`.
fn url_posture(f: &mut AiForm) -> String {
    match auto_remote_reason(&f.kind, &f.base_url.text) {
        Some(r) => {
            f.kind = "remote".into();
            f.auto_remote = Some(r);
            f.remote_ack = false;
            "remote".into()
        }
        None => f.kind.clone(),
    }
}

/// Where prompts would go with the address as typed (`applyUrlPosture` without applying it).
pub fn effective_kind(f: &AiForm) -> &str {
    if auto_remote_reason(&f.kind, &f.base_url.text).is_some() {
        "remote"
    } else {
        &f.kind
    }
}

pub fn ack_needed(f: &AiForm, posture: &str) -> bool {
    posture != "local"
        && f.initial
            .as_ref()
            .is_none_or(|i| i["kind"].as_str() == Some("local") || i["acknowledged_at"].is_null())
}

pub fn is_cli_url(f: &AiForm) -> bool {
    is_native_locator(&f.base_url.text)
}

fn format_to_save(f: &AiForm) -> Option<&'static str> {
    if is_cli_url(f) || f.kind == "cli_proxy" {
        None
    } else {
        Some(f.api_format)
    }
}

pub fn omit_to_save(f: &AiForm) -> Option<bool> {
    if is_cli_url(f) || f.kind == "cli_proxy" {
        None
    } else {
        Some(f.omit_store)
    }
}

pub fn test_fingerprint(f: &AiForm) -> String {
    json!({"provider": f.initial.as_ref().map(|i| i["name"].clone()), "baseUrl": f.base_url.text.trim(), "apiKey": f.api_key.text.trim(), "model": f.model.text.trim(), "apiFormat": f.api_format, "omit": f.omit_store}).to_string()
}

pub fn listing_fingerprint(f: &AiForm) -> String {
    json!({"provider": f.initial.as_ref().map(|i| i["name"].clone()), "baseUrl": f.base_url.text.trim(), "apiKey": f.api_key.text.trim()}).to_string()
}

pub fn key_required(f: &AiForm) -> bool {
    f.preset.and_then(preset).is_some_and(|p| {
        p.key_required && (p.key_at_any_address || f.base_url.text.trim() == p.base_url)
    })
}

/// The models the last test listed for the address and key as they are now, usable ones only.
pub fn listed_models(f: &AiForm) -> Vec<String> {
    if is_cli_url(f)
        || !(f.test.state == "ok" || f.test.state == "no_model")
        || f.test.listing != listing_fingerprint(f)
    {
        return vec![];
    }
    f.test.data["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| {
            m["unsupported_reason"].is_null() && m["supports_tools"].as_bool() != Some(false)
        })
        .filter_map(|m| m["id"].as_str().map(str::to_owned))
        .collect()
}

/// `handleTest` (egress: only from Test connection).
pub fn handle_test(app: &mut App, slot: Slot) {
    // Onboarding has no book to ask yet: its choice is tested from the assistant later.
    if slot == Slot::Onboarding {
        return;
    }
    let f = form_mut(app, slot);
    f.error = None;
    if guard_key(f) || sync_endpoint(f) {
        return;
    }
    let test_kind = url_posture(f);
    let needs = ack_needed(f, &test_kind);
    if needs && (!f.remote_ack || test_kind != f.kind) {
        f.error = Some(t("settings:aiProvider.errorAckRequiredTest"));
        return;
    }
    let url = f.base_url.text.trim().to_owned();
    let (target, listing) = (test_fingerprint(f), listing_fingerprint(f));
    if url.is_empty() {
        f.test = TestRun {
            state: "fail",
            target,
            listing,
            message: t("settings:aiProvider.errorBaseUrlRequired"),
            ..Default::default()
        };
        return;
    }
    if !url.starts_with("http://") && !url.starts_with("https://") && !is_native_locator(&url) {
        f.test = TestRun {
            state: "fail",
            target,
            listing,
            message: t("settings:aiProvider.errorUrlScheme"),
            ..Default::default()
        };
        return;
    }
    let mut args = json!({"base_url": url, "kind": test_kind});
    if !f.api_key.text.trim().is_empty() {
        args["api_key"] = json!(f.api_key.text.trim());
    }
    if !f.model.text.trim().is_empty() {
        args["model"] = json!(f.model.text.trim());
    }
    if let Some(i) = &f.initial {
        args["provider"] = i["name"].clone();
    }
    if let Some(fmt) = format_to_save(f) {
        args["api_format"] = json!(fmt);
    }
    if let Some(o) = omit_to_save(f) {
        args["omit_store_field"] = json!(o);
    }
    if needs {
        args["acknowledged"] = json!(true);
    }
    f.test = TestRun {
        state: "running",
        target: target.clone(),
        listing,
        ..Default::default()
    };
    if send(app, "ai.test_connection", args, "settings.aiform_test") {
        app.settings.aiform_tests.push_back((slot, target));
    }
}

/// `handleSubmit`.
pub fn submit(app: &mut App, slot: Slot) {
    // Onboarding saves its draft when setup finishes (`onboarding::finish`).
    if slot == Slot::Onboarding {
        return;
    }
    // One provider save at a time: its later steps answer by tag.
    if app.settings.aiform_save.is_some() {
        return;
    }
    let adopt = adopted(app, slot);
    let f = form_mut(app, slot);
    f.error = None;
    if guard_key(f) {
        f.error = Some(t("settings:aiProvider.errorKeyForAnotherAddress"));
        return;
    }
    if sync_endpoint(f) {
        f.error = Some(t("settings:aiProvider.errorSettingsResetForAddress"));
        return;
    }
    let url = f.base_url.text.trim().to_owned();
    if url.is_empty() {
        f.error = Some(t("settings:aiProvider.errorBaseUrlRequired"));
        return;
    }
    if !url.starts_with("http://") && !url.starts_with("https://") && !is_native_locator(&url) {
        f.error = Some(t("settings:aiProvider.errorUrlScheme"));
        return;
    }
    if url_posture(f) != f.kind
        || (f.auto_remote.is_some() && !f.remote_ack && ack_needed(f, &f.kind.clone()))
    {
        f.error = Some(t("settings:aiProvider.errorAckRequired"));
        return;
    }
    if !editing(f) && key_required(f) && f.api_key.text.trim().is_empty() {
        let label = f.preset.and_then(preset).map(|p| p.label).unwrap_or("");
        f.error = Some(tr(
            "settings:aiProvider.errorApiKeyRequired",
            &[("label", label)],
        ));
        return;
    }
    if f.name.text.trim().is_empty() {
        f.error = Some(t("settings:aiProvider.errorNameRequired"));
        return;
    }
    let kind = f.kind.clone();
    let needs = ack_needed(f, &kind);
    if kind == "local" && is_cli_url(f) {
        f.error = Some(t("settings:aiProvider.errorCliLocalPosture"));
        return;
    }
    if needs && !f.remote_ack {
        f.error = Some(t("settings:aiProvider.errorAckRequired"));
        return;
    }
    let tested_ok = f.test.state == "ok" && f.test.target == test_fingerprint(f);
    let detected = tested_ok
        .then(|| {
            f.test.data["detected_api_format"]
                .as_str()
                .filter(|v| *v == "responses" || *v == "chat_completions")
                .map(str::to_owned)
        })
        .flatten();
    let listing = (!listed_models(f).is_empty()).then(|| f.test.data.clone());
    let key = f.api_key.text.trim().to_owned();
    let proxy = kind == "cli_proxy";
    let access = if f.restrict { "restricted" } else { "full" };
    let mut args = json!({
        "display_name": f.name.text.trim(),
        "base_url": url,
        "kind": kind,
        "agent_access": access,
    });
    let proxy_models;
    let name = match &f.initial {
        Some(i) => {
            let n = i["name"].as_str().unwrap_or("").to_owned();
            args["name"] = json!(n);
            args["default_model"] = if f.model.text.trim().is_empty() {
                Value::Null
            } else {
                json!(f.model.text.trim())
            };
            args["notes"] = if f.notes.text.trim().is_empty() {
                Value::Null
            } else {
                json!(f.notes.text.trim())
            };
            if let Some(o) = omit_to_save(f) {
                args["omit_store_field"] = json!(o);
            }
            match format_to_save(f) {
                Some(fmt) => args["api_format"] = json!(fmt),
                None => {
                    args["api_format"] = json!("auto");
                    if !i["detected_api_format"].is_null() {
                        args["clear"] = json!(["detected_api_format"]);
                    }
                }
            }
            proxy_models = proxy
                && (f.retry_proxy_check
                    || !key.is_empty()
                    || i["kind"] != "cli_proxy"
                    || url != i["base_url"].as_str().unwrap_or("").trim());
            n
        }
        None => {
            let n = match &adopt {
                Some(existing) => existing.clone(),
                None => f.name.text.trim().to_lowercase(),
            };
            args["name"] = json!(adopt.as_deref().unwrap_or(f.name.text.trim()));
            if !f.model.text.trim().is_empty() {
                args["default_model"] = json!(f.model.text.trim());
            }
            if !f.notes.text.trim().is_empty() {
                args["notes"] = json!(f.notes.text.trim());
            }
            if let Some(fmt) = format_to_save(f) {
                args["api_format"] = json!(fmt);
            }
            if let Some(o) = omit_to_save(f) {
                args["omit_store_field"] = json!(o);
            }
            proxy_models = proxy;
            n
        }
    };
    if needs {
        args["acknowledged"] = json!(true);
    }
    if let Some(d) = detected {
        args["detected_api_format"] = json!(d);
    }
    f.saving = Some(name.clone());
    // The whole sequence (create/update, the key, the proxy's models) runs from this snapshot:
    // the form can be left and another opened before it finishes.
    let run = SaveRun {
        slot,
        form: f.opening,
        name,
        key: (!key.is_empty()).then_some(key),
        proxy_models,
        kind: kind.clone(),
        base_url: url,
        model: f.model.text.trim().to_owned(),
        listing,
    };
    let kind_ = if editing(f) || adopt.is_some() {
        "ai.providers.update"
    } else {
        "ai.providers.create"
    };
    if send(app, kind_, args, "settings.aiform_save") {
        app.settings.aiform_save = Some(run);
    } else {
        form_mut(app, slot).saving = None;
    }
}

/// A provider save in flight, as submitted (one at a time).
pub struct SaveRun {
    /// The copy of the form it was saved from, and which opening of it.
    pub slot: Slot,
    pub form: u64,
    pub name: String,
    pub key: Option<String>,
    pub proxy_models: bool,
    /// The kind and endpoint saved: the assistant's choice is bound to that row.
    pub kind: String,
    pub base_url: String,
    /// The model chosen, which the assistant goes on to use.
    pub model: String,
    /// The test's model list, handed to the assistant's picker.
    pub listing: Option<Value>,
}

/// Whether the form on screen is the one the running save came from.
fn save_is_this_forms(app: &App) -> bool {
    app.settings.aiform_save.as_ref().is_some_and(|r| {
        let f = form(app, r.slot);
        r.form == f.opening && f.open
    })
}

fn finish_save(app: &mut App) {
    let Some(run) = app.settings.aiform_save.as_mut() else {
        return;
    };
    let name = run.name.clone();
    if let Some(k) = run.key.take() {
        send(
            app,
            "ai.providers.set_api_key",
            json!({"name": name, "api_key": k}),
            "settings.aiform_key",
        );
        return;
    }
    if std::mem::take(&mut run.proxy_models) {
        let url = run.base_url.clone();
        send(
            app,
            "ai.list_models",
            json!({"provider": name, "base_url": url, "refresh": true}),
            "settings.aiform_proxy_models",
        );
        return;
    }
    let this = save_is_this_forms(app);
    let Some(run) = app.settings.aiform_save.take() else {
        return;
    };
    match run.slot {
        Slot::Settings => {
            if this {
                app.settings.aiform.saving = None;
                app.settings.aiform.open = false;
            }
        }
        // The assistant's choice: the saved provider becomes the default and the chat's model.
        _ => {
            if let Some(l) = &run.listing {
                crate::assistant::checks::store_listing(app, &run.name, &run.base_url, l);
            }
            let _ = app.send(
                "ai.providers.set_default",
                json!({"name": run.name}),
                "assistant.set_default",
            );
            if !run.model.is_empty() {
                let row = crate::assistant::model::RowId {
                    name: run.name.clone(),
                    kind: run.kind.clone(),
                    base_url: run.base_url.clone(),
                };
                crate::assistant::choose(app, row, run.model.clone());
            }
            if this {
                reset(app, Slot::Assistant);
            }
            crate::assistant::load_providers(app);
        }
    }
    send(
        app,
        "ai.providers.list",
        Value::Null,
        "settings.ai_providers",
    );
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    match tag {
        "settings.aiform_test" => {
            let Some((slot, tested)) = app.settings.aiform_tests.pop_front() else {
                return;
            };
            let f = form_mut(app, slot);
            // Only the answer for the test now shown: an earlier test of other values (or of a
            // form since closed) must not stand in for it.
            if f.test.state != "running" || tested != f.test.target {
                return;
            }
            match &r.error {
                Some(e) => {
                    f.test.state = "fail";
                    f.test.message = e.clone();
                }
                None => {
                    let skipped = r.data["probe"]["status"].as_str() == Some("skipped");
                    let reason = r.data["probe"]["reason"].as_str().unwrap_or("");
                    f.test.state = if skipped
                        && (reason == "no_model"
                            || ["model_not_listed", "not_a_chat_model", "unknown_family"]
                                .contains(&reason))
                    {
                        "no_model"
                    } else {
                        "ok"
                    };
                    f.test.data = r.data.clone();
                    if f.test.state == "ok" && r.data["store_accepted"].as_bool() == Some(false) {
                        f.advanced_open = true;
                    }
                }
            }
        }
        "settings.aiform_save" | "settings.aiform_key" | "settings.aiform_proxy_models" => {
            match &r.error {
                Some(e) => {
                    if save_is_this_forms(app)
                        && let Some(slot) = app.settings.aiform_save.as_ref().map(|r| r.slot)
                    {
                        let f = form_mut(app, slot);
                        f.error = Some(e.clone());
                        f.saving = None;
                        f.retry_proxy_check |= tag == "settings.aiform_proxy_models";
                    }
                    if tag == "settings.aiform_proxy_models"
                        && let Some(run) = &app.settings.aiform_save
                    {
                        app.assistant.picker.listings.remove(&run.name);
                    }
                    app.settings.aiform_save = None;
                    // A created provider whose key failed is listed as it is now.
                    send(
                        app,
                        "ai.providers.list",
                        Value::Null,
                        "settings.ai_providers",
                    );
                }
                None => {
                    if tag == "settings.aiform_proxy_models" {
                        // Only the list fetched with the newly saved key belongs in the picker.
                        if let Some(run) = app.settings.aiform_save.as_mut() {
                            run.listing = None;
                            let (name, url) = (run.name.clone(), run.base_url.clone());
                            crate::assistant::checks::store_listing(app, &name, &url, &r.data);
                        }
                    } else if save_is_this_forms(app)
                        && let Some(slot) = app.settings.aiform_save.as_ref().map(|run| run.slot)
                        && r.data["name"].is_string()
                    {
                        // If the next step fails, Save must update the row we just created.
                        let f = form_mut(app, slot);
                        f.initial = Some(r.data.clone());
                        if tag == "settings.aiform_key" {
                            f.api_key = te("");
                            f.key_origin = None;
                            f.test = idle();
                        }
                    }
                    finish_save(app)
                }
            }
        }
        _ => {}
    }
}

/// The settings page's frame around the shared setup: Cancel and Add / Save in the footer.
pub fn page(app: &App, tk: &Tk, layer: &mut Vec<El>) -> super::subpage::Parts {
    let f = &app.settings.aiform;
    let busy = f.saving.is_some();
    let needs_ack = ack_needed(f, effective_kind(f));
    // A subscription agent is set up by its own Use; the footer saves a form.
    let form_way = f.edit || f.preset.is_some_and(|p| offered_in(p, f.route));
    let can_submit = form_way && !busy && (!needs_ack || f.remote_ack);
    let actions = vec![
        super::subpage::cancel_button(tk, "set-aif-cancel", !busy),
        button(
            tk,
            "set-aif-add",
            Variant::Default,
            Size::Sm,
            None,
            &t(if editing(f) {
                "common:actions.save"
            } else {
                "settings:aiProvider.addProviderButton"
            }),
            can_submit,
        )
        .press_if(can_submit, |a| submit(a, Slot::Settings)),
    ];
    let error = f.error.clone().map(|e| {
        text(e)
            .font(tk.txs(400.0))
            .color(tk.destructive)
            .role("alert")
            .grow(1.0)
            .min_w(0.0)
            .wrap_anywhere()
    });
    super::subpage::Parts {
        aside: None,
        side: vec![],
        title: t(if f.edit {
            "settings:aiProvider.editTitle"
        } else {
            "settings:aiProvider.addTitle"
        }),
        description: Some(t(if f.edit {
            "settings:aiProvider.editDescription"
        } else {
            "assistant:setup.body"
        })),
        head_extra: None,
        body: col().w_full().child(crate::assistant::setup::view(
            app,
            tk,
            crate::assistant::setup::Host::Settings,
            layer,
        )),
        footer_left: error,
        actions,
        scroll_key: "set-aif-body".into(),
    }
}

#[cfg(test)]
mod save_run_tests {
    use super::*;

    /// Edit finds a saved row's preset by address and kind, not address alone: Maple and
    /// llama.cpp share 127.0.0.1:8080, and a Maple row on another port is still Maple, so its
    /// format survives Edit → change port → Save.
    #[test]
    fn edit_tells_maple_from_llama_cpp() {
        let row = |name: &str, url: &str, kind: &str| {
            json!({"name": name, "display_name": name, "base_url": url, "kind": kind,
                "enabled": true, "api_format": if kind == "tee" { "chat_completions" } else { "auto" }})
        };
        let mut app = crate::app::tests::quiet_app();
        app.reads.insert(
            "ai.providers.list".into(),
            Reply {
                kind: "ai.providers.list".into(),
                data: json!({"providers": [
                    row("llama", "http://127.0.0.1:8080/v1", "local"),
                    row("maple", "http://127.0.0.1:8081/v1", "tee"),
                ]}),
                error: None,
                error_detail: Value::Null,
                elapsed: Default::default(),
            },
        );
        open_edit(&mut app, "llama");
        assert_eq!(form(&app, Slot::Settings).preset, Some("llamacpp"));
        open_edit(&mut app, "maple");
        assert_eq!(form(&app, Slot::Settings).preset, Some("maple"));
        let f = form_mut(&mut app, Slot::Settings);
        f.base_url = te("http://127.0.0.1:8082/v1");
        assert!(!sync_endpoint(f), "nothing chosen was lost");
        assert_eq!(f.api_format, "chat_completions");
        assert!(key_required(f));
        // The default address with the TEE kind is Maple, not llama.cpp.
        assert_eq!(
            saved_preset(
                &row("mine", "http://127.0.0.1:8080/v1", "tee"),
                "http://127.0.0.1:8080/v1",
                "tee"
            ),
            Some("maple")
        );
    }

    /// Maple chosen under "Through your subscription" is the same preset: Settings' footer
    /// saves it as it would under "With an API key".
    #[test]
    fn maple_from_the_subscription_way_saves_from_settings() {
        assert!(offered_in("maple", Some("app")));
        assert!(offered_in("maple", Some("api")));
        assert!(!offered_in("openai", Some("app")));
        let mut app = crate::app::tests::quiet_app();
        open_add(&mut app);
        scene_pick(&mut app, Slot::Settings, "api", "maple");
        let f = form_mut(&mut app, Slot::Settings);
        f.route = Some("app");
        f.api_key = te("maple-key");
        f.remote_ack = true;
        choose_route(&mut app, Slot::Settings, "api");
        choose_route(&mut app, Slot::Settings, "app");
        assert_eq!(
            form(&app, Slot::Settings).preset,
            Some("maple"),
            "reopening the subscription way keeps Maple"
        );
        submit(&mut app, Slot::Settings);
        assert!(
            app.sent
                .iter()
                .any(|(k, a)| k == "ai.providers.create" && a["kind"] == "tee"),
            "the footer saves it"
        );
    }

    /// Maple's Local API: an off-device (`tee`) provider on a loopback address that speaks
    /// Chat Completions only and refuses a save without its key or the acknowledgement.
    #[test]
    fn the_maple_preset_saves_an_acknowledged_tee_provider_with_its_key() {
        let mut app = crate::app::tests::quiet_app();
        open_add(&mut app);
        scene_pick(&mut app, Slot::Settings, "api", "maple");
        let f = form(&app, Slot::Settings);
        assert_eq!(f.kind, "tee");
        assert_eq!(f.base_url.text, "http://127.0.0.1:8080/v1");
        assert_eq!(f.api_format, "chat_completions");
        assert!(key_required(f));
        assert_eq!(effective_kind(f), "tee", "a loopback TEE stays TEE");
        let mut moved = f.clone();
        moved.base_url = te("http://127.0.0.1:8081/v1");
        assert!(
            key_required(&moved),
            "Maple on another port still needs its key"
        );
        moved.settings_url = "http://127.0.0.1:8080/v1".into();
        assert!(!sync_endpoint(&mut moved), "nothing chosen was lost");
        assert_eq!(
            moved.api_format, "chat_completions",
            "Maple keeps its format on another port"
        );
        let saves = |app: &App| {
            app.sent
                .iter()
                .filter(|(k, _)| k == "ai.providers.create" || k == "ai.providers.update")
                .cloned()
                .collect::<Vec<_>>()
        };
        submit(&mut app, Slot::Settings);
        assert!(saves(&app).is_empty(), "no save without the key");
        form_mut(&mut app, Slot::Settings).api_key = te("maple-key");
        submit(&mut app, Slot::Settings);
        assert!(
            saves(&app).is_empty(),
            "no save without the acknowledgement"
        );
        form_mut(&mut app, Slot::Settings).remote_ack = true;
        submit(&mut app, Slot::Settings);
        let (kind, args) = saves(&app).pop().expect("a provider save");
        assert_eq!(kind, "ai.providers.create");
        assert_eq!(args["kind"], "tee");
        assert_eq!(args["api_format"], "chat_completions");
        assert!(
            !args.to_string().contains("maple-key"),
            "the key goes to the keychain write, never with the row"
        );
    }

    #[test]
    fn a_failed_proxy_check_retries_the_saved_row_without_rewriting_the_key() {
        let mut app = crate::app::tests::quiet_app();
        open_add(&mut app);
        let row = json!({"name":"proxy","kind":"cli_proxy","base_url":"https://example.test/v1","acknowledged_at":"today"});
        let f = &mut app.settings.aiform;
        fill_from(f, &row);
        f.initial = None;
        f.api_key = te("test-key");
        f.remote_ack = true;
        submit(&mut app, Slot::Settings);
        let mut reply = Reply {
            kind: "ai.providers.create".into(),
            data: row,
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        on_reply(&mut app, "settings.aiform_save", &reply);
        on_reply(&mut app, "settings.aiform_key", &reply);
        reply.error = Some("offline".into());
        on_reply(&mut app, "settings.aiform_proxy_models", &reply);
        let f = &app.settings.aiform;
        assert!(f.open && f.saving.is_none());
        assert_eq!(f.error.as_deref(), Some("offline"));
        assert!(f.api_key.text.is_empty());
        submit(&mut app, Slot::Settings);
        let run = app.settings.aiform_save.as_ref().unwrap();
        assert!(run.proxy_models && run.key.is_none());
        assert_eq!(app.sent.last().unwrap().0, "ai.providers.update");
    }

    /// A provider saved with a key, the form left and Add opened again before the create
    /// answered: the key still goes to the saved provider, and the new form stays open.
    #[test]
    fn a_save_finishes_from_what_was_submitted() {
        let mut app = crate::app::tests::quiet_app();
        open_add(&mut app);
        let first = app.settings.aiform.opening;
        app.settings.aiform_save = Some(SaveRun {
            slot: Slot::Settings,
            form: first,
            name: "first".into(),
            key: Some("sk-test".into()),
            proxy_models: false,
            kind: "local".into(),
            base_url: "http://127.0.0.1:1".into(),
            model: String::new(),
            listing: None,
        });
        open_add(&mut app);
        let ok = Reply {
            kind: "ai.providers.create".into(),
            data: Value::Null,
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        on_reply(&mut app, "settings.aiform_save", &ok);
        assert!(
            app.pending
                .values()
                .any(|(tag, _, _)| *tag == "settings.aiform_key"),
            "the submitted key is written"
        );
        on_reply(&mut app, "settings.aiform_key", &ok);
        assert!(app.settings.aiform.open, "the new form stays open");
        assert!(app.settings.aiform_save.is_none());
    }
}
