//! The `ai.providers.*`, `ai.provider_runtime.status`, `ai.list_models` and
//! `ai.test_connection` daemon kinds, and the `ai providers` and `ai models`
//! CLI leaves (`kassiber/daemon.py`, `kassiber/cli/main.py`).
//!
//! Listing, reading and editing providers contacts nothing; the desktop's
//! keychain is reached only through [`Host::secret_store`], the daemon's
//! control channel. Only `ai.list_models`, `ai.test_connection`,
//! `ai providers test` and `ai models` contact a provider, after the
//! provider gates, through the [`Gate`] the host supplies. CLI agent
//! runtimes go through the provider broker ([`crate::broker`]), launched
//! on a process route of the same gate: `ai.provider_runtime.status`
//! without `cached_only`, and model listing and connection tests on a
//! `*-cli://default` row.

use std::time::Duration;

use kassiber_envelope::{dict, set, truthy, AppError};
pub use kassiber_net::Gate;
use kassiber_pyjson::Value;
use kassiber_store::rusqlite::Connection;

use crate::broker::{BrokerClient, Locate, Scope};
use crate::discovery::{unchecked_metadata, Cache};
use crate::providers::cli_proxy;
use crate::providers::{self as store, cli_provider_for_locator, is_cli_locator};
use crate::pyval::{field, opt, s, str_or_none, string};
use crate::transport::{run_cli_proxy_test, run_connection_test, ClientConfig, HttpClient};

/// The daemon kinds, in Python's `supported_kinds` order.
pub const KINDS: &[&str] = &[
    "ai.providers.list",
    "ai.providers.get",
    "ai.providers.create",
    "ai.providers.update",
    "ai.providers.set_api_key",
    "ai.providers.move_api_key",
    "ai.providers.delete",
    "ai.providers.set_default",
    "ai.providers.clear_default",
    "ai.providers.acknowledge",
    "ai.provider_runtime.status",
    "ai.list_models",
    "ai.test_connection",
];

/// The CLI leaves, as dotted command paths.
pub const COMMANDS: &[&str] = &[
    "ai.providers.list",
    "ai.providers.get",
    "ai.providers.create",
    "ai.providers.update",
    "ai.providers.delete",
    "ai.providers.set-default",
    "ai.providers.clear-default",
    "ai.providers.test",
    "ai.models",
];

const SECRET_STORE_IDS: &[&str] = &[
    "sqlcipher_inline",
    "macos_keychain",
    "windows_dpapi",
    "linux_secret_service",
];

/// What the daemon or the CLI lends a provider operation.
pub trait Host {
    /// One `supervisor.ai_secret_store.request` round trip; its `data`.
    fn secret_store(
        &mut self,
        op: &str,
        provider_name: &str,
        store_id: &str,
        service: &str,
        account: &str,
        secret: Option<&str>,
    ) -> Result<Value, AppError>;
    /// The RAM-only discovery cache of this process.
    fn discovery(&self) -> &Cache;
    /// The gate every provider request and broker launch is authorized by.
    fn gate(&self) -> Gate;
    /// How the provider broker is found: the `KASSIBER_AI_PROVIDER_BROKER`
    /// override, else this executable with `--provider-broker`.
    fn broker(&self) -> Locate {
        crate::broker::default_locate()
    }
}

fn validation(message: impl Into<String>) -> AppError {
    AppError::new("validation", message)
}

/// `_coerce_args_dict(request_id, args)`.
pub fn coerce_args(args: Option<&Value>) -> Result<Value, AppError> {
    match args {
        None | Some(Value::Null) => Ok(dict::<&str>([])),
        Some(args @ Value::Dict(_)) => Ok(args.clone()),
        Some(other) => Err(validation("daemon args must be an object")
            .with_details(dict([("type", s(kassiber_envelope::type_name(other)))]))),
    }
}

fn present(args: &Value, key: &str) -> bool {
    kassiber_envelope::get(args, key).is_some()
}

fn name_arg(args: &Value, kind: &str) -> Result<String, AppError> {
    string(field(args, "name")).ok_or_else(|| validation(format!("{kind} requires a name string")))
}

/// `_optional_bool_arg(args, key, default)`.
fn optional_bool(args: &Value, key: &str) -> Result<bool, AppError> {
    match kassiber_envelope::get(args, key) {
        None => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(other) => Err(validation(format!("{key} must be a boolean"))
            .with_details(dict([("type", s(kassiber_envelope::type_name(other)))]))),
    }
}

/// `_ai_provider_enabled_arg` / `_ai_provider_omit_store_arg`.
fn bool_or_none(args: &Value, key: &str, kind: &str) -> Result<Value, AppError> {
    match field(args, key) {
        Value::Null => Ok(Value::Null),
        value @ Value::Bool(_) => Ok(value.clone()),
        _ => Err(validation(format!("{kind} {key} must be a boolean"))),
    }
}

/// `_ai_provider_effort_arg`.
fn effort_arg(args: &Value, kind: &str) -> Result<Value, AppError> {
    match field(args, "default_reasoning_effort") {
        Value::Null => Ok(Value::Null),
        value @ Value::Str(_) => Ok(value.clone()),
        _ => Err(validation(format!(
            "{kind} default_reasoning_effort must be a string"
        ))),
    }
}

/// `_ai_provider_format_args`.
/// `_ai_provider_agent_access_arg(args, kind)`: full or restricted, or
/// absent.
fn agent_access_arg(args: &Value, kind: &str) -> Result<Option<&'static str>, AppError> {
    match field(args, "agent_access") {
        Value::Null => Ok(None),
        value @ Value::Str(_) => store::normalize_agent_access(value).map(Some),
        _ => Err(validation(format!("{kind} agent_access must be a string"))),
    }
}

/// `clear_provider_checks(conn, provider_name)`.
fn clear_checks(conn: &Connection, provider: &Value) -> Result<(), AppError> {
    store::checks::clear(conn, &kassiber_envelope::py_str(field(provider, "name")))?;
    store::commit(conn)
}

/// `_discover_and_save(...)`: a user-started discovery whose result is kept
/// for the next launch. A result an earlier launch saved backs the probe
/// like any earlier result: a failure reports it marked stale.
fn discover_and_save(
    conn: &Connection,
    host: &dyn Host,
    key: &str,
    provider: &Value,
    check_kind: &str,
    refresh: bool,
    fetch: impl FnOnce() -> Result<Value, AppError>,
) -> Result<crate::discovery::Snapshot, AppError> {
    let name = kassiber_envelope::py_str(field(provider, "name"));
    let base_url = kassiber_envelope::py_str(field(provider, "base_url"));
    if host.discovery().peek(key).is_none() {
        if let Some(saved) = store::checks::load(conn, &name, check_kind, &base_url)? {
            host.discovery().seed(key, saved);
        }
    }
    let snapshot = host.discovery().get(key, refresh, fetch)?;
    store::checks::save(conn, &name, check_kind, &base_url, &snapshot)?;
    Ok(snapshot)
}

fn format_args(args: &Value, kind: &str) -> Result<(Value, Value), AppError> {
    let mut values = Vec::new();
    for key in ["api_format", "detected_api_format"] {
        match field(args, key) {
            value @ (Value::Null | Value::Str(_)) => values.push(value.clone()),
            _ => return Err(validation(format!("{kind} {key} must be a string or null"))),
        }
    }
    Ok((values[0].clone(), values[1].clone()))
}

fn redacted(conn: &Connection, provider: &Value) -> Result<Value, AppError> {
    let default = store::default_name(conn)?;
    Ok(store::redact_for_output(provider, default.as_deref()))
}

fn bridge_enabled(args: &Value) -> bool {
    truthy(field(args, "_desktop_secret_store_bridge"))
}

/// `_provider_secret_ref_for_bridge(ctx, provider)`.
fn bridge_ref(
    conn: &Connection,
    provider: &Value,
) -> Result<(String, String, String, String), AppError> {
    let name = kassiber_envelope::py_str(field(provider, "name"));
    let name = if truthy(field(provider, "name")) {
        name
    } else {
        String::new()
    };
    let (service, account) = store::secret_ref_namespace(conn, &name)?;
    let reference = field(provider, "secret_ref");
    let text = |key: &str, fallback: &str| {
        let value = field(reference, key);
        if truthy(value) {
            kassiber_envelope::py_str(value)
        } else {
            fallback.to_owned()
        }
    };
    let store_id = text("store_id", "sqlcipher_inline");
    let state = text("state", "missing");
    if store_id == "sqlcipher_inline"
        || !matches!(state.as_str(), "ok" | "missing")
        || !store::matches_native_ref(conn, &name, &store_id, &state)?
        || text("service", "") != service
        || text("account", &name) != account
    {
        return Err(AppError::new(
            "secret_ref_unavailable",
            "AI provider secret ref is outside this project's native secret namespace",
        )
        .with_details(dict([(
            "refs",
            Value::List(vec![dict([
                ("provider_name", s(&name)),
                ("store_id", s(&store_id)),
                ("state", s("unavailable")),
            ])]),
        )]))
        .retryable(true));
    }
    Ok((name, store_id, service, account))
}

/// `_resolve_ai_provider_api_key(ctx, provider, args)`.
fn resolve_key(
    conn: &Connection,
    host: &mut dyn Host,
    provider: &Value,
    args: &Value,
) -> Result<Option<String>, AppError> {
    if !bridge_enabled(args) {
        return store::api_key_for_use(provider, Some(conn), None);
    }
    let mut resolver = |reference: &Value| -> Result<Option<String>, AppError> {
        let text = |first: &str, second: &str| {
            let value = if truthy(field(reference, first)) {
                field(reference, first)
            } else {
                field(reference, second)
            };
            if truthy(value) {
                kassiber_envelope::py_str(value)
            } else {
                String::new()
            }
        };
        let data = host.secret_store(
            "get",
            &text("provider_name", "account"),
            &text("store_id", "store_id"),
            &text("service", "service"),
            &text("account", "provider_name"),
            None,
        )?;
        let state = if truthy(field(&data, "state")) {
            kassiber_envelope::py_str(field(&data, "state"))
        } else {
            String::new()
        };
        if state != "ok" {
            return Ok(None);
        }
        Ok(string(field(&data, "secret")))
    };
    store::api_key_for_use(provider, Some(conn), Some(&mut resolver))
}

/// `_ai_provider_has_stored_api_key(provider)`.
fn has_stored_key(provider: &Value) -> bool {
    let reference = field(provider, "secret_ref");
    let store_id = field(reference, "store_id");
    if !truthy(store_id) || *store_id == s("sqlcipher_inline") {
        return str_or_none(field(provider, "api_key")).is_some();
    }
    *field(reference, "state") == s("ok")
}

/// `_validate_ai_provider_secret_store_id(store_id)`.
fn store_id_arg(store_id: &str) -> Result<String, AppError> {
    let store_id = kassiber_pytext::strip(store_id);
    if !SECRET_STORE_IDS.contains(&store_id) {
        return Err(validation("unsupported AI provider secret store")
            .with_details(dict([("store_id", s(store_id))])));
    }
    Ok(store_id.to_owned())
}

fn native_unavailable(hint: bool) -> AppError {
    let error = AppError::new(
        "secret_store_unavailable",
        "native AI provider secret storage is available only in the desktop app",
    )
    .retryable(true);
    if hint {
        error.with_hint("Use SQLCipher inline storage or reopen this project in the desktop app.")
    } else {
        error
    }
}

/// `_set_ai_provider_key_with_selected_store(ctx, args, name, api_key)`.
fn set_key(
    conn: &Connection,
    host: &mut dyn Host,
    args: &Value,
    name: &str,
    key: Option<&str>,
) -> Result<Value, AppError> {
    // An explicit store wins. Otherwise a key that is already stored stays where it is (a
    // replacement or removal must not move it, nor leave the old copy behind when the default
    // differs); only a provider without a key takes the desktop's default for new keys.
    let target = match field(args, "store_id") {
        Value::Str(text) if text.code_points().next().is_some() => crate::pyval::lossy(text),
        _ => match current_store(conn, name)? {
            Some(current) => current,
            None => match field(args, "_desktop_secret_store_default") {
                Value::Str(text) if text.code_points().next().is_some() => {
                    crate::pyval::lossy(text)
                }
                _ => "sqlcipher_inline".into(),
            },
        },
    };
    let target = store_id_arg(&target)?;
    if target == "sqlcipher_inline" {
        return store::set_api_key(conn, name, key);
    }
    if !bridge_enabled(args) {
        return Err(native_unavailable(true));
    }
    let provider = store::get(conn, name)?;
    let provider_name = kassiber_envelope::py_str(field(&provider, "name"));
    let (service, account) = store::secret_ref_namespace(conn, &provider_name)?;
    match key {
        None => {
            host.secret_store("delete", &provider_name, &target, &service, &account, None)?;
            store::set_api_key(conn, &provider_name, None)
        }
        Some(key) => {
            host.secret_store(
                "set",
                &provider_name,
                &target,
                &service,
                &account,
                Some(key),
            )?;
            store::set_native_secret_ref(conn, &provider_name, &target, &service, &account, "ok")
        }
    }
}

/// The native store this machine has; the desktop's secret-store bridge refuses any other.
fn this_platform_store() -> Option<&'static str> {
    if cfg!(target_os = "macos") {
        Some("macos_keychain")
    } else if cfg!(target_os = "windows") {
        Some("windows_dpapi")
    } else if cfg!(target_os = "linux") {
        Some("linux_secret_service")
    } else {
        None
    }
}

/// Where the provider's key is stored now: its native reference, else inline when it has one,
/// else nowhere (None).
fn current_store(conn: &Connection, name: &str) -> Result<Option<String>, AppError> {
    let provider = store::get(conn, name)?;
    let reference = field(&provider, "secret_ref");
    // A provider without a key still names `sqlcipher_inline` in its reference: only a native
    // reference, or an inline key that is actually there, is a store the key is in. A native
    // reference to another platform's store (a book restored from another machine's backup)
    // holds nothing here, so a re-entered key goes where a new one would.
    let named = kassiber_envelope::py_str(field(reference, "store_id"));
    if truthy(field(reference, "store_id"))
        && named != "sqlcipher_inline"
        && this_platform_store() == Some(named.as_str())
    {
        return Ok(Some(named));
    }
    if truthy(field(&provider, "api_key")) {
        return Ok(Some("sqlcipher_inline".into()));
    }
    Ok(None)
}

/// `_move_ai_provider_key(ctx, args, name, target_store_id, api_key)`.
fn move_key(
    conn: &Connection,
    host: &mut dyn Host,
    args: &Value,
    name: &str,
    target: &str,
    key: Option<&str>,
) -> Result<Value, AppError> {
    let provider = store::get(conn, name)?;
    let provider_name = kassiber_envelope::py_str(field(&provider, "name"));
    let reference = field(&provider, "secret_ref");
    let current = if truthy(field(reference, "store_id")) {
        kassiber_envelope::py_str(field(reference, "store_id"))
    } else {
        "sqlcipher_inline".into()
    };
    let target = store_id_arg(target)?;
    if (target != "sqlcipher_inline" || current != "sqlcipher_inline") && !bridge_enabled(args) {
        return Err(native_unavailable(false));
    }
    let replacement = key.and_then(|key| str_or_none(&s(key)));
    // Keep the original value for recovery even if this move also replaces it.
    let original = if current == "sqlcipher_inline" {
        str_or_none(field(&provider, "api_key"))
    } else if target == "sqlcipher_inline" || replacement.is_none() {
        resolve_key(conn, host, &provider, args)?
    } else {
        None
    };
    let Some(moving) = replacement.as_deref().or(original.as_deref()) else {
        let reference = bridge_ref(conn, &provider).map(|(name, store_id, service, account)| {
            dict([
                ("provider_name", s(name)),
                ("store_id", s(store_id)),
                ("service", s(service)),
                ("account", s(account)),
                ("state", s("ok")),
            ])
        })?;
        return Err(AppError::new(
            "secret_ref_unavailable",
            "AI provider key must be re-entered before it can be moved",
        )
        .with_hint("Re-enter the provider API key in Settings, then retry the storage move.")
        .with_details(dict([("refs", Value::List(vec![reference]))]))
        .retryable(true));
    };
    let (service, account) = store::secret_ref_namespace(conn, &provider_name)?;
    if target == "sqlcipher_inline" {
        if current == "sqlcipher_inline" {
            return store::set_api_key(conn, &provider_name, Some(moving));
        }
        let tx = kassiber_store::write_transaction(conn).map_err(store::database_error)?;
        // Resolving a missing or unavailable key restores its state to ok.
        if !store::matches_native_ref(&tx, &provider_name, &current, "ok")? {
            return Err(native_unavailable(false));
        }
        store::stage_inline_key(&tx, &provider_name, Some(moving))?;
        let deleted = host
            .secret_store("delete", &provider_name, &current, &service, &account, None)
            .and_then(|reply| {
                if *field(&reply, "state") == s("missing") {
                    return Ok(());
                }
                Err(AppError::new(
                    "secret_store_bridge_error",
                    "The credential store did not confirm key removal",
                )
                .retryable(true))
            });
        // The OS can delete the key before verification or the bridge reply
        // fails. Roll back the book and recover the original, even on a move
        // that supplied a replacement. Leave a surviving key untouched.
        if let Err(error) = deleted.and_then(|()| tx.commit().map_err(store::database_error)) {
            let present = host
                .secret_store("exists", &provider_name, &current, &service, &account, None)
                .is_ok_and(|reply| *field(&reply, "state") == s("ok"));
            if !present {
                host.secret_store(
                    "set",
                    &provider_name,
                    &current,
                    &service,
                    &account,
                    original.as_deref(),
                )?;
            }
            return Err(error);
        }
        return store::get(conn, &provider_name);
    }
    host.secret_store(
        "set",
        &provider_name,
        &target,
        &service,
        &account,
        Some(moving),
    )?;
    store::set_native_secret_ref(conn, &provider_name, &target, &service, &account, "ok")
}

/// `_delete_native_ai_provider_secret(ctx, args, provider)`: best effort.
fn delete_native_secret(
    conn: &Connection,
    host: &mut dyn Host,
    args: &Value,
    provider: &Value,
) -> Result<(), AppError> {
    let reference = field(provider, "secret_ref");
    let store_id = if truthy(field(reference, "store_id")) {
        kassiber_envelope::py_str(field(reference, "store_id"))
    } else {
        "sqlcipher_inline".into()
    };
    if store_id == "sqlcipher_inline" || !bridge_enabled(args) {
        return Ok(());
    }
    let name = kassiber_envelope::py_str(field(provider, "name"));
    let (service, account) = store::secret_ref_namespace(conn, &name)?;
    let label = if truthy(field(provider, "name")) {
        name
    } else {
        account.clone()
    };
    let _ = host.secret_store("delete", &label, &store_id, &service, &account, None);
    Ok(())
}

/// `_refresh_ai_provider_native_secret_states(ctx, args)`: ask the
/// desktop for existence only, including keys restored since the last check.
fn refresh_native_states(
    conn: &Connection,
    host: &mut dyn Host,
    args: &Value,
) -> Result<(), AppError> {
    if !bridge_enabled(args) {
        return Ok(());
    }
    for provider in store::list(conn)? {
        let reference = field(&provider, "secret_ref");
        let Ok((name, store_id, service, account)) = bridge_ref(conn, &provider) else {
            continue;
        };
        let Ok(data) = host.secret_store("exists", &name, &store_id, &service, &account, None)
        else {
            continue;
        };
        let state = field(&data, "state");
        if state != field(reference, "state") && (*state == s("missing") || *state == s("ok")) {
            store::mark_secret_ref_state(conn, &name, &kassiber_envelope::py_str(state))?;
        }
    }
    Ok(())
}

/// The HTTP client for a provider row or a tested form.
fn http_client(
    host: &dyn Host,
    base_url: &str,
    key: Option<String>,
    kind: Option<&str>,
    timeout: Duration,
) -> HttpClient {
    let mut config = ClientConfig::new(base_url);
    config.api_key = key;
    config.timeout = timeout;
    config.on_device = kind == Some("local");
    HttpClient::new(config, host.gate())
}

/// The cache key of a discovery probe, unambiguous for any provider name.
fn cache_key(parts: &[&str]) -> String {
    kassiber_pyjson::dumps(
        &Value::List(parts.iter().map(s).collect()),
        &Default::default(),
    )
    .unwrap_or_default()
}

fn with_metadata(
    mut payload: Vec<(&'static str, Value)>,
    metadata: Vec<(&'static str, Value)>,
) -> Value {
    payload.extend(metadata);
    dict(payload)
}

/// One daemon kind; the payload of its success envelope.
pub fn daemon(
    conn: &Connection,
    host: &mut dyn Host,
    kind: &str,
    args: Option<&Value>,
) -> Result<Value, AppError> {
    let args = coerce_args(args)?;
    let cache = |host: &dyn Host| host.discovery().invalidate();
    match kind {
        "ai.providers.list" => {
            refresh_native_states(conn, host, &args)?;
            store::list_with_default(conn)
        }
        "ai.providers.create" => {
            let (Some(name), Some(base_url)) = (
                string(field(&args, "name")),
                string(field(&args, "base_url")),
            ) else {
                return Err(validation(
                    "ai.providers.create requires name and base_url strings",
                ));
            };
            if present(&args, "api_key") {
                return Err(validation("ai.providers.create does not accept api_key; use ai.providers.set_api_key")
                    .with_hint("Save provider metadata first, then send the key through ai.providers.set_api_key."));
            }
            let display = match field(&args, "display_name") {
                Value::Null => None,
                Value::Str(text) => Some(crate::pyval::lossy(text)),
                _ => {
                    return Err(validation(
                        "ai.providers.create display_name must be a string",
                    ))
                }
            };
            let enabled = bool_or_none(&args, "enabled", kind)?;
            let effort = effort_arg(&args, kind)?;
            let (api_format, detected) = format_args(&args, kind)?;
            let omit = bool_or_none(&args, "omit_store_field", kind)?;
            let access = agent_access_arg(&args, kind)?;
            let created = store::create(
                conn,
                store::Create {
                    name,
                    base_url,
                    display_name: display,
                    api_key: None,
                    default_model: field(&args, "default_model").clone(),
                    kind: field(&args, "kind").clone(),
                    notes: field(&args, "notes").clone(),
                    acknowledged: truthy(field(&args, "acknowledged")),
                    enabled: enabled != Value::Bool(false),
                    default_reasoning_effort: effort,
                    api_format,
                    detected_api_format: detected,
                    omit_store_field: omit == Value::Bool(true),
                    agent_access: s(access.unwrap_or(store::AGENT_ACCESS_FULL)),
                },
            )?;
            cache(host);
            redacted(conn, &created)
        }
        "ai.providers.update" => {
            let name = name_arg(&args, kind)?;
            let clear = match field(&args, "clear") {
                Value::Null => Vec::new(),
                Value::List(items) => items.iter().map(kassiber_envelope::py_str).collect(),
                _ => return Err(validation("ai.providers.update clear must be a list")),
            };
            if present(&args, "api_key") {
                return Err(validation("ai.providers.update does not accept api_key; use ai.providers.set_api_key")
                    .with_hint("Update provider metadata separately, then send the key through ai.providers.set_api_key."));
            }
            let display = match field(&args, "display_name") {
                value @ (Value::Null | Value::Str(_)) => value.clone(),
                _ => {
                    return Err(validation(
                        "ai.providers.update display_name must be a string",
                    ))
                }
            };
            let enabled = bool_or_none(&args, "enabled", kind)?;
            let effort = effort_arg(&args, kind)?;
            let (api_format, detected) = format_args(&args, kind)?;
            let omit = bool_or_none(&args, "omit_store_field", kind)?;
            let access = agent_access_arg(&args, kind)?;
            let previous = store::get(conn, &name)?;
            let updated = store::update(
                conn,
                &name,
                store::Update {
                    display_name: display,
                    base_url: field(&args, "base_url").clone(),
                    api_key: Value::Null,
                    default_model: field(&args, "default_model").clone(),
                    kind: field(&args, "kind").clone(),
                    notes: field(&args, "notes").clone(),
                    default_reasoning_effort: effort,
                    enabled,
                    api_format,
                    detected_api_format: detected,
                    omit_store_field: omit,
                    agent_access: opt(access),
                    clear: clear.clone(),
                    acknowledged: Some(truthy(field(&args, "acknowledged"))),
                    acknowledge_clear: Some(truthy(field(&args, "acknowledge_clear"))),
                },
            )?;
            // The desktop sends the whole form even for a rename. Match
            // the stored check invalidation in providers::update.
            if clear.iter().any(|key| key == "api_key")
                || ["base_url", "kind"]
                    .iter()
                    .any(|key| field(&previous, key) != field(&updated, key))
            {
                cache(host);
            }
            redacted(conn, &updated)
        }
        "ai.providers.set_api_key" => {
            let name = name_arg(&args, kind)?;
            let key = match field(&args, "api_key") {
                Value::Null => None,
                Value::Str(text) => Some(crate::pyval::lossy(text)),
                _ => {
                    return Err(validation(
                        "ai.providers.set_api_key api_key must be a string or null",
                    ))
                }
            };
            let updated = set_key(conn, host, &args, &name, key.as_deref())?;
            cache(host);
            // A check made with the old key says nothing about the new one.
            clear_checks(conn, &updated)?;
            redacted(conn, &updated)
        }
        "ai.providers.move_api_key" => {
            let name = name_arg(&args, kind)?;
            let target = match field(&args, "store_id") {
                Value::Str(text)
                    if !kassiber_pytext::strip(&crate::pyval::lossy(text)).is_empty() =>
                {
                    crate::pyval::lossy(text)
                }
                _ => return Err(validation("ai.providers.move_api_key requires store_id")),
            };
            let key = match field(&args, "api_key") {
                Value::Null => None,
                Value::Str(text) => Some(crate::pyval::lossy(text)),
                _ => {
                    return Err(validation(
                        "ai.providers.move_api_key api_key must be a string or null",
                    ))
                }
            };
            let updated = move_key(conn, host, &args, &name, &target, key.as_deref())?;
            cache(host);
            if key.is_some_and(|k| !k.trim().is_empty()) {
                clear_checks(conn, &updated)?;
            }
            redacted(conn, &updated)
        }
        "ai.providers.delete" => {
            let name = name_arg(&args, kind)?;
            let provider = store::get(conn, &name)?;
            delete_native_secret(conn, host, &args, &provider)?;
            let deleted = store::delete(conn, &name)?;
            cache(host);
            Ok(deleted)
        }
        "ai.providers.set_default" => store::set_default(conn, &name_arg(&args, kind)?),
        "ai.providers.clear_default" => store::clear_default(conn),
        "ai.providers.get" => {
            let name = name_arg(&args, kind)?;
            refresh_native_states(conn, host, &args)?;
            redacted(conn, &store::get(conn, &name)?)
        }
        "ai.providers.acknowledge" => {
            store::acknowledge(conn, &name_arg(&args, kind)?, field(&args, "base_url"))
        }
        "ai.provider_runtime.status" => runtime_status(conn, host, &args),
        "ai.list_models" => list_models(conn, host, &args),
        "ai.test_connection" => test_connection(conn, host, &args),
        CHAT_PROVIDER => chat_provider(conn, host, &args),
        other => Err(AppError::new(
            "unsupported_kind",
            format!("unsupported AI provider kind {other}"),
        )),
    }
}

/// The internal operation `ai.chat` resolves its provider with on the
/// request loop. Never a daemon kind: [`KINDS`] does not list it.
pub const CHAT_PROVIDER: &str = "internal.ai.chat.provider";

/// `ai.chat`'s `provider_snapshot`: `resolve_ai_provider`,
/// `require_ai_provider_contactable`, then the key
/// (`_resolve_ai_provider_api_key`, through the desktop keychain when the
/// request carries the bridge flag). Contacts nothing.
fn chat_provider(conn: &Connection, host: &mut dyn Host, args: &Value) -> Result<Value, AppError> {
    let name = match field(args, "provider") {
        Value::Str(text) => Some(crate::pyval::lossy(text)),
        _ => None,
    };
    let provider = store::resolve(conn, name.as_deref())?;
    // The row can be replaced or its access changed after the desktop
    // last listed providers. Fail before even asking for the stored key.
    if let Some(expected) = kassiber_envelope::get(args, "expected_provider") {
        if ["name", "kind", "base_url"].iter().any(|key| {
            !matches!(field(expected, key), Value::Str(_))
                || field(expected, key) != field(&provider, key)
        }) || kassiber_envelope::get(expected, "agent_access")
            .is_some_and(|access| access != field(&provider, "agent_access"))
        {
            return Err(AppError::new(
                "ai_provider_changed",
                "The selected AI provider changed. Select the model again.",
            ));
        }
    }
    store::require_contactable(&provider)?;
    // A CLI proxy speaks the chat's model in that model's own format, from
    // the saved model list; refused here, before the key is even read, when
    // the list does not say.
    let proxy_format = if cli_proxy::is_cli_proxy(&provider) {
        let model = match field(args, "model") {
            Value::Str(text) => crate::pyval::lossy(text),
            _ => String::new(),
        };
        Some(cli_proxy::chat_api_format(conn, &provider, &model)?)
    } else {
        None
    };
    let key = resolve_key(conn, host, &provider, args)?;
    let base_url = kassiber_envelope::py_str(field(&provider, "base_url"));
    let local = *field(&provider, "kind") == s("local");
    // Transport still goes to loopback. Auto disclosure follows the model
    // destination, including when a CLI caller bypasses the desktop picker.
    let on_device = local
        && store::is_loopback_http_url(&base_url)
        && !matches!(field(args, "model"), Value::Str(id) if store::cloud_tagged(&crate::pyval::lossy(id)));
    Ok(dict([
        ("name", field(&provider, "name").clone()),
        ("base_url", field(&provider, "base_url").clone()),
        ("api_key", key.map_or(Value::Null, s)),
        ("kind", field(&provider, "kind").clone()),
        (
            "api_format",
            proxy_format.map_or_else(|| field(&provider, "api_format").clone(), s),
        ),
        (
            "detected_api_format",
            if proxy_format.is_some() {
                Value::Null
            } else {
                field(&provider, "detected_api_format").clone()
            },
        ),
        ("cli_proxy", Value::Bool(proxy_format.is_some())),
        (
            "omit_store_field",
            Value::Bool(truthy(field(&provider, "omit_store_field"))),
        ),
        ("on_device", Value::Bool(on_device)),
        (
            "full_access",
            Value::Bool(*field(&provider, "agent_access") == s(store::AGENT_ACCESS_FULL)),
        ),
    ]))
}

/// `ai.provider_runtime.status`: CLI runtimes. A display read
/// (`cached_only`, or nothing a provider row allows) never probes.
fn runtime_status(conn: &Connection, host: &mut dyn Host, args: &Value) -> Result<Value, AppError> {
    let refresh = optional_bool(args, "refresh")?;
    let cached_only = optional_bool(args, "cached_only")?;
    if refresh && cached_only {
        return Err(validation(
            "ai.provider_runtime.status refresh and cached_only are exclusive",
        ));
    }
    let provider_name = match field(args, "provider") {
        Value::Null => None,
        Value::Str(text) => Some(crate::pyval::lossy(text)),
        _ => {
            return Err(validation(
                "ai.provider_runtime.status provider must be a string",
            ))
        }
    };
    let expected = field(args, "base_url");
    if *expected != Value::Null && provider_name.is_none() {
        return Err(validation(
            "ai.provider_runtime.status base_url requires provider",
        ));
    }
    let mut scoped = None;
    let mut scoped_provider = None;
    let mut probe: Vec<&'static str> = Vec::new();
    let mut single = None;
    let (key, nothing_to_probe) = match &provider_name {
        None => {
            // Only runtimes an enabled, acknowledged row allows; a seeded
            // or switched-off CLI is never started.
            let allowed = store::contactable_cli_runtimes(conn)?;
            let mut parts = vec!["runtime", "*"];
            parts.extend(allowed.iter().copied());
            probe = allowed;
            (cache_key(&parts), probe.is_empty())
        }
        Some(name) => {
            let provider = store::get(conn, name)?;
            store::require_endpoint(&provider, expected)?;
            let Some(runtime) = cli_provider_for_locator(field(&provider, "base_url")) else {
                return Err(validation(format!(
                    "AI provider '{}' is not a CLI provider",
                    kassiber_envelope::py_str(field(&provider, "name"))
                ))
                .with_hint("Use ai.list_models to check an HTTP provider."));
            };
            scoped = Some(field(&provider, "name").clone());
            if !cached_only {
                store::require_contactable(&provider)?;
            }
            scoped_provider = Some(provider);
            // Its probe starts only that runtime's CLI.
            single = Some(runtime);
            (cache_key(&["runtime", runtime]), false)
        }
    };
    let mut payload = if cached_only || nothing_to_probe {
        // A display read: what an earlier explicit check found, never a
        // probe; with nothing this session, the last check made at this
        // locator (kept across restarts).
        let mut cached = host.discovery().peek(&key);
        if let (None, Some(provider)) = (&cached, &scoped_provider) {
            cached = store::checks::load(
                conn,
                &kassiber_envelope::py_str(field(provider, "name")),
                store::checks::CHECK_KIND_RUNTIME,
                &kassiber_envelope::py_str(field(provider, "base_url")),
            )?;
        }
        match cached {
            Some(snapshot) => with_metadata(
                vec![("providers", snapshot.value.clone())],
                snapshot.metadata(),
            ),
            None => with_metadata(
                vec![("providers", Value::List(Vec::new()))],
                unchecked_metadata(),
            ),
        }
    } else {
        let gate = host.gate();
        let locate = host.broker();
        let fetch = || {
            let scope = match single {
                Some(runtime) => Scope::One(runtime),
                None => Scope::Many(&probe),
            };
            crate::broker::runtime_status(&gate, &locate, scope)
        };
        let snapshot = match &scoped_provider {
            Some(provider) => discover_and_save(
                conn,
                host,
                &key,
                provider,
                store::checks::CHECK_KIND_RUNTIME,
                refresh,
                fetch,
            )?,
            None => host.discovery().get(&key, refresh, fetch)?,
        };
        with_metadata(
            vec![("providers", snapshot.value.clone())],
            snapshot.metadata(),
        )
    };
    if let Some(name) = scoped {
        set(&mut payload, "provider", name);
    }
    Ok(payload)
}

/// `ai.list_models`: probes on a cold or expired cache, or on `refresh`.
fn list_models(conn: &Connection, host: &mut dyn Host, args: &Value) -> Result<Value, AppError> {
    let name = match field(args, "provider") {
        Value::Null => None,
        Value::Str(text) => Some(crate::pyval::lossy(text)),
        _ => return Err(validation("ai.list_models provider must be a string")),
    };
    let provider = store::resolve(conn, name.as_deref())?;
    store::require_endpoint(&provider, field(args, "base_url"))?;
    let base_url = kassiber_envelope::py_str(field(&provider, "base_url"));
    let provider_name = kassiber_envelope::py_str(field(&provider, "name"));
    // Keyed by the endpoint as well as the name, so a result found for an
    // earlier base_url is never reported for an edited one.
    let models_key = cache_key(&["models", &provider_name, &base_url]);
    if optional_bool(args, "cached_only")? {
        if optional_bool(args, "refresh")? {
            return Err(validation(
                "ai.list_models refresh and cached_only are exclusive",
            ));
        }
        // A display read: this session's result, else the last check's.
        // Never a probe, so no contact gate.
        let cached = match host.discovery().peek(&models_key) {
            Some(snapshot) => Some(snapshot),
            None => store::checks::load(
                conn,
                &provider_name,
                store::checks::CHECK_KIND_MODELS,
                &base_url,
            )?,
        };
        let (models, metadata) = match cached {
            Some(snapshot) => (snapshot.value.clone(), snapshot.metadata()),
            None => (Value::List(Vec::new()), unchecked_metadata()),
        };
        return Ok(with_metadata(
            vec![
                ("provider", field(&provider, "name").clone()),
                ("models", models),
            ],
            metadata,
        ));
    }
    store::require_contactable(&provider)?;
    let key = resolve_key(conn, host, &provider, args)?;
    let refresh = optional_bool(args, "refresh")?;
    let kind = string(field(&provider, "kind"));
    let cli = is_cli_locator(field(&provider, "base_url"));
    let proxy = cli_proxy::is_cli_proxy(&provider);
    let host: &dyn Host = host;
    let snapshot = discover_and_save(
        conn,
        host,
        &models_key,
        &provider,
        store::checks::CHECK_KIND_MODELS,
        refresh,
        || {
            if cli {
                return broker_client(host, &base_url, crate::transport::DEFAULT_TIMEOUT)?
                    .list_models()
                    .map(Value::List);
            }
            let mut client = http_client(
                host,
                &base_url,
                key,
                kind.as_deref(),
                crate::transport::DEFAULT_TIMEOUT,
            );
            if proxy {
                // The proxy's list is what chat speaks from: a refusal or
                // an unreadable list is an error, never an empty list.
                return client
                    .list_models(true)
                    .map(|models| Value::List(cli_proxy::annotate_models(models)));
            }
            client.list_models(false).map(Value::List)
        },
    )?;
    Ok(with_metadata(
        vec![
            ("provider", field(&provider, "name").clone()),
            ("models", snapshot.value.clone()),
        ],
        snapshot.metadata(),
    ))
}

/// `ai.test_connection`: caller-supplied form values; only a detected
/// format is ever persisted, onto the saved provider that was tested.
fn test_connection(
    conn: &Connection,
    host: &mut dyn Host,
    args: &Value,
) -> Result<Value, AppError> {
    let raw = field(args, "base_url");
    let canonical = match raw {
        Value::Str(text) if !kassiber_pytext::strip(&crate::pyval::lossy(text)).is_empty() => {
            store::normalize_base_url(raw)?
        }
        _ => {
            return Err(validation(
                "ai.test_connection requires a non-empty base_url string",
            ))
        }
    };
    let saved = |name: &Value| -> Option<Value> {
        match name {
            Value::Str(text) if !kassiber_pytext::strip(&crate::pyval::lossy(text)).is_empty() => {
                store::get(conn, &crate::pyval::lossy(text)).ok()
            }
            _ => None,
        }
    };
    let named = saved(field(args, "provider"));
    if let Some(row) = &named {
        // Testing a saved provider's form still contacts it.
        store::require_enabled(row)?;
    }
    let (format_arg, _) = format_args(args, "ai.test_connection")?;
    let mut model = match field(args, "model") {
        Value::Null => None,
        Value::Str(text) => Some(crate::pyval::lossy(text)),
        _ => return Err(validation("ai.test_connection model must be a string")),
    };
    let mut key = match field(args, "api_key") {
        Value::Null => String::new(),
        value @ Value::Str(_) => str_or_none(value).unwrap_or_default(),
        _ => return Err(validation("ai.test_connection api_key must be a string")),
    };
    let supplied_key = !key.is_empty();
    if !supplied_key {
        if let Some(stored) = saved(field(args, "provider")) {
            // Stored keys stay bound to their origin.
            let same_origin = store::base_url_origin(&s(&canonical))
                == store::base_url_origin(&s(store::normalize_base_url(field(
                    &stored, "base_url",
                ))?));
            if has_stored_key(&stored) && !same_origin {
                return Err(validation("ai.test_connection cannot reuse a stored API key for a different origin")
                    .with_hint("Save the provider URL first, then test it, so stored credentials are only sent to their configured origin."));
            }
            if same_origin {
                key = resolve_key(conn, host, &stored, args)?.unwrap_or_default();
            }
        }
    }
    let mut kind = match field(args, "kind") {
        Value::Null => None,
        value => match string(value).filter(|k| store::PROVIDER_KINDS.contains(&k.as_str())) {
            Some(kind) => Some(kind),
            None => {
                return Err(validation(format!(
                    "ai.test_connection kind must be one of: {}",
                    store::PROVIDER_KINDS.join(", ")
                )))
            }
        },
    };
    if kind.is_none() {
        if let Some(row) = saved(field(args, "provider")) {
            kind = string(field(&row, "kind"));
        }
    }
    let kind = kind.unwrap_or_else(|| store::infer_kind(&canonical).to_owned());
    let acknowledged = match field(args, "acknowledged") {
        Value::Null => false,
        Value::Bool(value) => *value,
        _ => {
            return Err(validation(
                "ai.test_connection acknowledged must be a boolean",
            ))
        }
    };
    store::require_test_target_acknowledged(&canonical, Some(&kind), acknowledged, named.as_ref())?;
    let cli = cli_provider_for_locator(&s(&canonical)).is_some();
    let api_format = store::normalize_api_format(if format_arg != Value::Null {
        &format_arg
    } else {
        named
            .as_ref()
            .map_or(&Value::Null, |row| field(row, "api_format"))
    })?;
    if cli && !matches!(&format_arg, Value::Null) && format_arg != s("auto") {
        return Err(validation("CLI agent providers do not take an API format")
            .with_hint("Leave the API format on auto for a *-cli://default locator."));
    }
    if model.is_none() {
        if let Some(row) = &named {
            model = match field(row, "default_model") {
                Value::Str(text) => Some(crate::pyval::lossy(text)),
                _ => None,
            };
        }
    }
    let omit = match bool_or_none(args, "omit_store_field", "ai.test_connection")? {
        Value::Bool(omit) => omit,
        _ => {
            let same_address = named
                .as_ref()
                .is_some_and(|row| kassiber_envelope::py_str(field(row, "base_url")) == canonical);
            !cli && same_address && truthy(field(named.as_ref().unwrap(), "omit_store_field"))
        }
    };
    if cli && omit {
        return Err(validation(
            "CLI agent providers do not take omit_store_field",
        ));
    }
    // A test of draft credentials or provider type cannot update saved discovery.
    let tested_row = named
        .as_ref()
        .filter(|row| !supplied_key && *field(row, "kind") == s(&kind));
    if kind == cli_proxy::KIND {
        if cli {
            return Err(
                validation("A CLI proxy provider needs the proxy's HTTP address")
                    .with_hint("Use the proxy's API root, e.g. http://127.0.0.1:8317/v1."),
            );
        }
        if !matches!(&format_arg, Value::Null) && format_arg != s("auto") {
            return Err(
                validation("CLI proxy providers do not take an API format").with_hint(
                    "Each model's format comes from the proxy's model list; leave it on auto.",
                ),
            );
        }
        if omit {
            return Err(validation(
                "CLI proxy providers do not take omit_store_field",
            ));
        }
        return cli_proxy_test(conn, host, &canonical, key, tested_row, model.as_deref());
    }
    if cli {
        let models = broker_client(host, &canonical, Duration::from_secs(10))?.list_models()?;
        let mut payload = vec![("base_url".to_owned(), s(&canonical))];
        payload.extend(cli_connection_test(models));
        payload.push(("detection_saved".into(), Value::Bool(false)));
        return Ok(dict(payload));
    }
    // Discovery fails fast; the one test request has its own, longer
    // timeout so a local model can load.
    let mut config = ClientConfig::new(&canonical);
    config.api_key = (!key.is_empty()).then_some(key);
    config.timeout = Duration::from_secs(10);
    config.on_device = kind == "local";
    config.api_format = api_format;
    config.omit_store_field = omit;
    let mut client = HttpClient::new(config, host.gate());
    let result = run_connection_test(&mut client, model.as_deref())?;
    let mut saved_detection = false;
    if let (Some(detected), Some(row)) = (string(field(&result, "detected_api_format")), tested_row)
    {
        if store::normalize_base_url(field(row, "base_url"))? == canonical {
            saved_detection = store::record_detected_api_format(
                conn,
                &kassiber_envelope::py_str(field(row, "name")),
                &kassiber_envelope::py_str(field(row, "base_url")),
                &detected,
            )?;
        }
    }
    let mut payload = vec![("base_url".to_owned(), s(&canonical))];
    payload.extend(crate::pyval::entries(&result).map(|(k, v)| (k, v.clone())));
    payload.push(("detection_saved".into(), Value::Bool(saved_detection)));
    Ok(dict(payload))
}

/// `ai.test_connection` for a CLI proxy: the model list with each model's
/// format and the fixed request to the chosen model. Testing a saved CLI
/// proxy at its own address keeps the list as its saved model check, which
/// is what its chats read their formats from.
fn cli_proxy_test(
    conn: &Connection,
    host: &mut dyn Host,
    canonical: &str,
    key: String,
    named: Option<&Value>,
    model: Option<&str>,
) -> Result<Value, AppError> {
    let mut config = ClientConfig::new(canonical);
    config.api_key = (!key.is_empty()).then_some(key);
    config.timeout = Duration::from_secs(10);
    config.cli_proxy = true;
    let mut client = HttpClient::new(config, host.gate());
    let result = run_cli_proxy_test(&mut client, model)?;
    let mut saved = false;
    if let Some(row) = named.filter(|row| cli_proxy::is_cli_proxy(row)) {
        if store::normalize_base_url(field(row, "base_url"))? == canonical {
            save_proxy_models(conn, host, row, field(&result, "models"))?;
            saved = true;
        }
    }
    let mut payload = vec![("base_url".to_owned(), s(canonical))];
    payload.extend(crate::pyval::entries(&result).map(|(k, v)| (k, v.clone())));
    payload.push(("detection_saved".into(), Value::Bool(false)));
    payload.push(("models_saved".into(), Value::Bool(saved)));
    Ok(dict(payload))
}

/// Keeps a CLI proxy's freshly read model list as its saved model check,
/// and forgets this session's listing so the next display read shows it.
fn save_proxy_models(
    conn: &Connection,
    host: &dyn Host,
    provider: &Value,
    models: &Value,
) -> Result<(), AppError> {
    host.discovery().invalidate();
    store::checks::save(
        conn,
        &kassiber_envelope::py_str(field(provider, "name")),
        store::checks::CHECK_KIND_MODELS,
        &kassiber_envelope::py_str(field(provider, "base_url")),
        &crate::discovery::Snapshot {
            value: models.clone(),
            checked_at: crate::clock::checked_at(),
            stale: false,
            error: None,
        },
    )
}

/// The arguments of one `ai` CLI leaf, already read from argparse: the
/// API key from its safe channel, never argv echoed anywhere.
pub fn cli(
    conn: &Connection,
    host: &mut dyn Host,
    command: &str,
    args: &Value,
) -> Result<Value, AppError> {
    let text = |key: &str| string(field(args, key));
    let name = || text("name").unwrap_or_default();
    match command {
        "ai.providers.list" => store::list_with_default(conn),
        "ai.providers.get" => redacted(conn, &store::get(conn, &name())?),
        "ai.providers.create" => {
            // As the desktop wizard does, a CLI proxy is saved only with the
            // off-device acknowledgement. Saving contacts nothing.
            let kind =
                text("kind").map(|kind| kassiber_pytext::lower(kassiber_pytext::strip(&kind)));
            if kind.as_deref() == Some(cli_proxy::KIND) && !truthy(field(args, "acknowledge")) {
                return Err(validation("A CLI proxy provider needs --acknowledge")
                    .with_hint("Its prompts go on to the services behind the proxy's subscriptions. Add --acknowledge; nothing is contacted until `kassiber ai providers test` or `kassiber ai models`."));
            }
            let created = store::create(
                conn,
                store::Create {
                    name: name(),
                    base_url: text("base_url").unwrap_or_default(),
                    display_name: text("display_name"),
                    api_key: text("api_key"),
                    default_model: field(args, "default_model").clone(),
                    kind: field(args, "kind").clone(),
                    notes: field(args, "notes").clone(),
                    acknowledged: truthy(field(args, "acknowledge")),
                    enabled: !truthy(field(args, "disabled")),
                    default_reasoning_effort: field(args, "default_reasoning_effort").clone(),
                    api_format: field(args, "api_format").clone(),
                    detected_api_format: Value::Null,
                    omit_store_field: truthy(field(args, "omit_store_field")),
                    // argparse defaults `--agent-access` to full.
                    agent_access: field(args, "agent_access").clone(),
                },
            )?;
            redacted(conn, &created)
        }
        "ai.providers.update" => {
            let clear = match field(args, "clear") {
                Value::List(items) => items.iter().map(kassiber_envelope::py_str).collect(),
                _ => Vec::new(),
            };
            let updated = store::update(
                conn,
                &name(),
                store::Update {
                    display_name: field(args, "display_name").clone(),
                    base_url: field(args, "base_url").clone(),
                    api_key: opt(text("api_key")),
                    default_model: field(args, "default_model").clone(),
                    kind: field(args, "kind").clone(),
                    notes: field(args, "notes").clone(),
                    default_reasoning_effort: field(args, "default_reasoning_effort").clone(),
                    enabled: field(args, "enabled").clone(),
                    api_format: field(args, "api_format").clone(),
                    detected_api_format: Value::Null,
                    omit_store_field: field(args, "omit_store_field").clone(),
                    agent_access: field(args, "agent_access").clone(),
                    clear,
                    acknowledged: Some(truthy(field(args, "acknowledge"))),
                    acknowledge_clear: Some(truthy(field(args, "revoke_acknowledge"))),
                },
            )?;
            redacted(conn, &updated)
        }
        "ai.providers.delete" => store::delete(conn, &name()),
        "ai.providers.set-default" => store::set_default(conn, &name()),
        "ai.providers.clear-default" => store::clear_default(conn),
        "ai.providers.test" => cli_test(conn, host, &name(), text("model")),
        "ai.models" => {
            let provider = store::resolve(conn, text("provider").as_deref())?;
            // Listing contacts the provider and sends its key: the same gate
            // as `ai.list_models`.
            store::require_contactable(&provider)?;
            let key = store::api_key_for_use(&provider, None, None)?;
            let base_url = kassiber_envelope::py_str(field(&provider, "base_url"));
            let models = if is_cli_locator(field(&provider, "base_url")) {
                broker_client(host, &base_url, crate::transport::DEFAULT_TIMEOUT)?.list_models()?
            } else if cli_proxy::is_cli_proxy(&provider) {
                let kind = string(field(&provider, "kind"));
                let models = cli_proxy::annotate_models(
                    http_client(
                        host,
                        &base_url,
                        key,
                        kind.as_deref(),
                        crate::transport::DEFAULT_TIMEOUT,
                    )
                    .list_models(true)?,
                );
                // An explicit listing: the list chats read formats from.
                save_proxy_models(conn, host, &provider, &Value::List(models.clone()))?;
                models
            } else {
                let kind = string(field(&provider, "kind"));
                http_client(
                    host,
                    &base_url,
                    key,
                    kind.as_deref(),
                    crate::transport::DEFAULT_TIMEOUT,
                )
                .list_models(false)?
            };
            Ok(dict([
                ("provider", field(&provider, "name").clone()),
                ("models", Value::List(models)),
            ]))
        }
        other => Err(AppError::new(
            "unknown_command",
            format!("unknown AI command {other}"),
        )),
    }
}

/// `_test_ai_provider(conn, name, model=...)`.
fn cli_test(
    conn: &Connection,
    host: &mut dyn Host,
    name: &str,
    model: Option<String>,
) -> Result<Value, AppError> {
    let provider = store::get(conn, name)?;
    store::require_contactable(&provider)?;
    let key = store::api_key_for_use(&provider, None, None)?;
    let base_url = kassiber_envelope::py_str(field(&provider, "base_url"));
    if is_cli_locator(field(&provider, "base_url")) {
        // A listing alone: the probe is skipped, so no model is required and
        // no format is detected.
        let models = broker_client(host, &base_url, Duration::from_secs(10))?.list_models()?;
        let mut payload = vec![
            ("provider".to_owned(), field(&provider, "name").clone()),
            ("base_url".to_owned(), field(&provider, "base_url").clone()),
        ];
        payload.extend(cli_connection_test(models));
        payload.push(("detection_saved".into(), Value::Bool(false)));
        return Ok(dict(payload));
    }
    let requested = model.clone().filter(|m| !m.is_empty()).or_else(|| {
        match field(&provider, "default_model") {
            Value::Str(text) if text.code_points().next().is_some() => {
                Some(crate::pyval::lossy(text))
            }
            _ => None,
        }
    });
    if cli_proxy::is_cli_proxy(&provider) {
        let mut payload = vec![
            ("provider".to_owned(), field(&provider, "name").clone()),
            ("base_url".to_owned(), field(&provider, "base_url").clone()),
        ];
        let tested = cli_proxy_test(
            conn,
            host,
            &base_url,
            key.unwrap_or_default(),
            Some(&provider),
            requested.as_deref(),
        )?;
        payload.extend(
            crate::pyval::entries(&tested)
                .filter(|(k, _)| k.as_str() != "base_url")
                .map(|(k, v)| (k, v.clone())),
        );
        return Ok(dict(payload));
    }
    let mut config = ClientConfig::new(&base_url);
    config.api_key = key;
    config.timeout = Duration::from_secs(10);
    config.on_device = *field(&provider, "kind") == s("local");
    config.api_format = string(field(&provider, "api_format")).unwrap_or_else(|| "auto".into());
    config.omit_store_field = truthy(field(&provider, "omit_store_field"));
    let mut client = HttpClient::new(config, host.gate());
    let model =
        model
            .filter(|m| !m.is_empty())
            .or_else(|| match field(&provider, "default_model") {
                Value::Str(text) if text.code_points().next().is_some() => {
                    Some(crate::pyval::lossy(text))
                }
                _ => None,
            });
    let result = run_connection_test(&mut client, model.as_deref())?;
    let provider_name = kassiber_envelope::py_str(field(&provider, "name"));
    if *field(field(&result, "probe"), "reason") == s("no_model") {
        return Err(AppError::new(
            "ai_model_required",
            format!(
                "AI provider '{provider_name}' lists {} models, but no model was given to test a reply with",
                kassiber_envelope::py_str(field(&result, "model_count"))
            ),
        )
        .with_details(dict([
            ("reason", s("no_model")),
            ("model_count", field(&result, "model_count").clone()),
        ]))
        .with_hint(format!(
            "Pass --model, or set one with `kassiber ai providers update {provider_name} --default-model <id>`."
        )));
    }
    let saved = match string(field(&result, "detected_api_format")) {
        Some(detected) if !detected.is_empty() => {
            store::record_detected_api_format(conn, &provider_name, &base_url, &detected)?
        }
        _ => false,
    };
    let mut payload = vec![
        ("provider".to_owned(), field(&provider, "name").clone()),
        ("base_url".to_owned(), field(&provider, "base_url").clone()),
    ];
    payload.extend(crate::pyval::entries(&result).map(|(k, v)| (k, v.clone())));
    payload.push(("detection_saved".into(), Value::Bool(saved)));
    Ok(dict(payload))
}

/// The gate the product uses: the persisted offline switch, read afresh
/// before every connection.
/// `ai_client_for_locator(...)` for a CLI locator.
fn broker_client(
    host: &dyn Host,
    locator: &str,
    timeout: Duration,
) -> Result<BrokerClient, AppError> {
    Ok(BrokerClient::new(locator, timeout, host.gate())?.with_locate(host.broker()))
}

/// `run_connection_test(client, http=False)`: the listing, with the probe
/// skipped because a CLI provider has no HTTP format to detect.
fn cli_connection_test(models: Vec<Value>) -> Vec<(String, Value)> {
    let binary_presence = models
        .iter()
        .any(|row| *field(row, "check_kind") == s("binary_presence"));
    vec![
        ("model_count".into(), Value::from(models.len())),
        ("models".into(), Value::List(models)),
        (
            "check_kind".into(),
            s(if binary_presence {
                "binary_presence"
            } else {
                "models"
            }),
        ),
        ("api_format".into(), Value::Null),
        ("detected_api_format".into(), Value::Null),
        ("tools_accepted".into(), Value::Null),
        ("store_accepted".into(), Value::Null),
        (
            "probe".into(),
            dict([
                ("status", s("skipped")),
                ("reason", s("cli_provider")),
                ("model", Value::Null),
                ("finish_reason", Value::Null),
            ]),
        ),
    ]
}

pub fn system_gate() -> Gate {
    use kassiber_net::{Ledger, Offline};
    let gate = Gate::new(
        || match kassiber_paths::Context::from_env()
            .ok()
            .and_then(|c| kassiber_setup::offline::preference_path(&c).ok())
        {
            Some(path) if kassiber_setup::offline::enabled(&path) => Offline::Offline,
            Some(_) => Offline::Online,
            None => Offline::Unavailable,
        },
        Ledger::default(),
    );
    // Test builds: the one fake broker an armed observer admits.
    #[cfg(feature = "test-harness")]
    let gate = match std::env::var_os("KASSIBER_RUST_TEST_AI_BROKER_FIXTURE") {
        Some(program) => gate.with_broker_fixture(kassiber_net::BrokerProgram::new(
            Some(program.into()),
            Vec::new(),
        )),
        None => gate,
    };
    gate
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::tests::{book, text};

    /// A desktop keychain in RAM, recording each round trip.
    #[derive(Default)]
    struct Desk {
        secrets: Vec<(String, String)>,
        calls: Vec<String>,
        fail: bool,
        fail_delete: bool,
        lose_delete_reply: bool,
        cache: Cache,
        broker: Option<(Gate, Locate)>,
    }

    /// A POSIX `sh` script run as the broker (`/bin/sh <script>`), logging
    /// each request it reads.
    struct FakeBroker {
        dir: std::path::PathBuf,
        program: kassiber_net::BrokerProgram,
        gate: Gate,
    }

    impl FakeBroker {
        fn new(body: &str) -> Self {
            static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "kassiber-service-broker-{}-{}",
                std::process::id(),
                COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let script = dir.join("broker.sh");
            let log = dir.join("requests.jsonl");
            let log = log.to_str().unwrap();
            assert!(!log.contains('\''), "{log}");
            std::fs::write(
                &script,
                format!("IFS= read -r request\nprintf '%s\\n' \"$request\" >> '{log}'\n{body}"),
            )
            .unwrap();
            let program = kassiber_net::BrokerProgram::new(
                kassiber_net::which("sh"),
                vec![script.into_os_string()],
            );
            let gate = Gate::new(|| kassiber_net::Offline::Online, Default::default())
                .with_test_observer(false)
                .with_broker_fixture(program.clone());
            Self { dir, program, gate }
        }

        fn host(&self) -> (Gate, Locate) {
            let program = self.program.clone();
            (
                self.gate.clone(),
                std::sync::Arc::new(move || program.clone()),
            )
        }

        fn launches(&self) -> usize {
            self.gate.attempts().records.len()
        }

        fn requests(&self) -> Vec<String> {
            std::fs::read_to_string(self.dir.join("requests.jsonl"))
                .unwrap_or_default()
                .lines()
                .map(str::to_owned)
                .collect()
        }
    }

    impl Drop for FakeBroker {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl Host for Desk {
        fn secret_store(
            &mut self,
            op: &str,
            name: &str,
            store_id: &str,
            _service: &str,
            account: &str,
            secret: Option<&str>,
        ) -> Result<Value, AppError> {
            self.calls.push(format!("{op}:{name}:{store_id}:{account}"));
            if self.fail || (self.fail_delete && op == "delete") {
                return Err(AppError::new(
                    "secret_ref_unavailable",
                    "desktop secret store did not answer",
                ));
            }
            let found = self.secrets.iter().position(|(a, _)| a == account);
            Ok(match op {
                "set" => {
                    self.secrets.retain(|(a, _)| a != account);
                    self.secrets.push((account.into(), secret.unwrap().into()));
                    dict([("state", s("ok"))])
                }
                "get" => match found {
                    Some(i) => dict([("state", s("ok")), ("secret", s(&self.secrets[i].1))]),
                    None => dict([("state", s("missing"))]),
                },
                "exists" => dict([("state", s(if found.is_some() { "ok" } else { "missing" }))]),
                _ => {
                    self.secrets.retain(|(a, _)| a != account);
                    if self.lose_delete_reply {
                        return Err(AppError::new("secret_store_bridge_error", "No reply"));
                    }
                    dict([("state", s("missing"))])
                }
            })
        }
        fn discovery(&self) -> &Cache {
            &self.cache
        }
        fn gate(&self) -> Gate {
            match &self.broker {
                Some((gate, _)) => gate.clone(),
                None => panic!("provider configuration must not reach the network"),
            }
        }
        fn broker(&self) -> Locate {
            match &self.broker {
                Some((_, locate)) => locate.clone(),
                None => panic!("provider configuration must not start the broker"),
            }
        }
    }

    fn call(conn: &Connection, host: &mut Desk, kind: &str, args: &str) -> Result<Value, AppError> {
        daemon(
            conn,
            host,
            kind,
            Some(&kassiber_pytext::loads(args).unwrap()),
        )
    }

    /// The desktop default for new keys (the Keychain in the signed release) applies only to a
    /// provider without a key: a replacement or removal stays in the store the key is in, so
    /// re-entering an inline key never moves it and a native key is removed where it lives.
    #[test]
    fn a_replaced_key_stays_in_its_store() {
        let book = book();
        let mut desk = Desk::default();
        let raw = |name: &str| -> Option<String> {
            book.conn
                .query_row(
                    "SELECT api_key FROM ai_providers WHERE name=?1",
                    [name],
                    |r| r.get(0),
                )
                .unwrap()
        };
        for name in ["inline", "native"] {
            call(
                &book.conn,
                &mut desk,
                "ai.providers.create",
                &format!(r#"{{"name": "{name}", "base_url": "https://c.test/v1"}}"#),
            )
            .unwrap();
        }
        call(
            &book.conn,
            &mut desk,
            "ai.providers.set_api_key",
            r#"{"name": "inline", "api_key": "sk-1"}"#,
        )
        .unwrap();
        // Re-entered under a Keychain default: stays inline, nothing reaches the Keychain.
        let here = this_platform_store().unwrap_or("macos_keychain");
        let with_default = |name: &str, key: &str, default: &str| {
            format!(
                r#"{{"name": "{name}", "api_key": "{key}", "_desktop_secret_store_default": "{default}", "_desktop_secret_store_bridge": true}}"#
            )
        };
        call(
            &book.conn,
            &mut desk,
            "ai.providers.set_api_key",
            &with_default("inline", "sk-2", here),
        )
        .unwrap();
        assert_eq!(raw("inline").as_deref(), Some("sk-2"));
        assert!(desk.calls.is_empty());
        // A first key takes the default.
        call(
            &book.conn,
            &mut desk,
            "ai.providers.set_api_key",
            &with_default("native", "sk-3", here),
        )
        .unwrap();
        assert!(desk
            .calls
            .last()
            .unwrap()
            .starts_with(&format!("set:native:{here}:")));
        // Replaced without a default: stays native.
        call(
            &book.conn,
            &mut desk,
            "ai.providers.set_api_key",
            r#"{"name": "native", "api_key": "sk-4", "_desktop_secret_store_bridge": true}"#,
        )
        .unwrap();
        assert!(desk
            .calls
            .last()
            .unwrap()
            .starts_with(&format!("set:native:{here}:")));
        assert_eq!(raw("native"), None);
        // A reference to another platform's store (a book restored from another machine)
        // holds nothing here: the re-entered key takes this desktop's default.
        if this_platform_store().is_some() {
            let foreign = if here == "macos_keychain" {
                "linux_secret_service"
            } else {
                "macos_keychain"
            };
            let moved = book
                .conn
                .execute(
                    "UPDATE ai_provider_secret_refs SET store_id = ?2 WHERE provider_name = 'native' AND store_id = ?1",
                    [here, foreign],
                )
                .unwrap();
            assert_eq!(moved, 1);
            call(
                &book.conn,
                &mut desk,
                "ai.providers.set_api_key",
                &with_default("native", "sk-5", here),
            )
            .unwrap();
            assert!(desk
                .calls
                .last()
                .unwrap()
                .starts_with(&format!("set:native:{here}:")));
        }
    }

    #[test]
    fn native_keys_move_through_the_desktop_keychain_only() {
        let book = book();
        let mut desk = Desk::default();
        call(
            &book.conn,
            &mut desk,
            "ai.providers.create",
            r#"{"name": "cloud", "base_url": "https://c.test/v1"}"#,
        )
        .unwrap();
        // Without the bridge a native store is refused before any round trip.
        let error = call(
            &book.conn,
            &mut desk,
            "ai.providers.set_api_key",
            r#"{"name": "cloud", "api_key": "sk-n", "store_id": "macos_keychain"}"#,
        )
        .unwrap_err();
        assert_eq!(error.code, "secret_store_unavailable");
        assert!(desk.calls.is_empty());
        let row = call(&book.conn, &mut desk, "ai.providers.set_api_key", r#"{"name": "cloud", "api_key": "sk-native", "store_id": "macos_keychain", "_desktop_secret_store_bridge": true}"#).unwrap();
        assert_eq!(
            *field(&row, "secret_ref"),
            dict([("store_id", s("macos_keychain")), ("state", s("ok"))])
        );
        let raw: Option<String> = book
            .conn
            .query_row(
                "SELECT api_key FROM ai_providers WHERE name='cloud'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(raw, None);
        // A display read asks whether it still exists, and nothing else.
        call(
            &book.conn,
            &mut desk,
            "ai.providers.list",
            r#"{"_desktop_secret_store_bridge": true}"#,
        )
        .unwrap();
        assert_eq!(
            desk.calls,
            [
                "set:cloud:macos_keychain:cloud",
                "exists:cloud:macos_keychain:cloud"
            ]
        );
        // A denied deletion leaves the original ref and no inline copy.
        desk.fail_delete = true;
        let denied = call(
            &book.conn,
            &mut desk,
            "ai.providers.move_api_key",
            r#"{"name":"cloud","store_id":"sqlcipher_inline","_desktop_secret_store_bridge":true}"#,
        )
        .unwrap_err();
        assert_eq!(denied.code, "secret_ref_unavailable");
        let unchanged = store::get(&book.conn, "cloud").unwrap();
        assert_eq!(*field(&unchanged, "api_key"), Value::Null);
        assert_eq!(
            *field(field(&unchanged, "secret_ref"), "store_id"),
            s("macos_keychain")
        );
        assert_eq!(desk.secrets.len(), 1);
        assert!(book.conn.is_autocommit());
        desk.fail_delete = false;
        // Deletion can succeed even when the OS verification or reply fails.
        desk.lose_delete_reply = true;
        let lost = call(
            &book.conn,
            &mut desk,
            "ai.providers.move_api_key",
            r#"{"name":"cloud","api_key":"replacement","store_id":"sqlcipher_inline","_desktop_secret_store_bridge":true}"#,
        )
        .unwrap_err();
        assert_eq!(lost.code, "secret_store_bridge_error");
        assert_eq!(desk.secrets, [("cloud".into(), "sk-native".into())]);
        let row = store::get(&book.conn, "cloud").unwrap();
        assert_eq!(*field(&row, "api_key"), Value::Null);
        assert_eq!(
            *field(field(&row, "secret_ref"), "store_id"),
            s("macos_keychain")
        );
        desk.lose_delete_reply = false;
        desk.calls.clear();
        // Retrying moves it inline once deletion succeeds.
        let row = call(&book.conn, &mut desk, "ai.providers.move_api_key", r#"{"name": "cloud", "store_id": "sqlcipher_inline", "_desktop_secret_store_bridge": true}"#).unwrap();
        assert_eq!(
            *field(&row, "secret_ref"),
            dict([("store_id", s("sqlcipher_inline")), ("state", s("ok"))])
        );
        assert_eq!(
            desk.calls,
            [
                "get:cloud:macos_keychain:cloud",
                "delete:cloud:macos_keychain:cloud"
            ]
        );
        assert!(desk.secrets.is_empty());
        // And back to the keychain; a vanished secret is marked missing.
        call(&book.conn, &mut desk, "ai.providers.move_api_key", r#"{"name": "cloud", "store_id": "linux_secret_service", "_desktop_secret_store_bridge": true}"#).unwrap();
        desk.secrets.clear();
        let row = call(
            &book.conn,
            &mut desk,
            "ai.providers.get",
            r#"{"name": "cloud", "_desktop_secret_store_bridge": true}"#,
        )
        .unwrap();
        assert_eq!(text(field(&row, "secret_ref"), "state").unwrap(), "missing");
        assert_eq!(*field(&row, "has_api_key"), Value::Bool(false));
        desk.secrets.push(("cloud".into(), "restored".into()));
        desk.calls.clear();
        let row = call(
            &book.conn,
            &mut desk,
            "ai.providers.get",
            r#"{"name":"cloud","_desktop_secret_store_bridge":true}"#,
        )
        .unwrap();
        assert_eq!(desk.calls, ["exists:cloud:linux_secret_service:cloud"]);
        assert_eq!(*field(&row, "has_api_key"), Value::Bool(true));
        assert_eq!(*field(field(&row, "secret_ref"), "state"), s("ok"));
        // Deleting a provider deletes its native secret, best effort.
        desk.fail = true;
        call(
            &book.conn,
            &mut desk,
            "ai.providers.delete",
            r#"{"name": "cloud", "_desktop_secret_store_bridge": true}"#,
        )
        .unwrap();
        assert!(desk
            .calls
            .last()
            .unwrap()
            .starts_with("delete:cloud:linux_secret_service"));
        assert!(!format!("{:?}", desk.calls).contains("sk-native"));
    }

    #[test]
    fn a_failed_commit_after_key_removal_restores_the_original_credential() {
        let book = book();
        let mut desk = Desk::default();
        call(
            &book.conn,
            &mut desk,
            "ai.providers.create",
            r#"{"name":"cloud","base_url":"https://c.test/v1"}"#,
        )
        .unwrap();
        call(&book.conn, &mut desk, "ai.providers.set_api_key", r#"{"name":"cloud","api_key":"original","store_id":"macos_keychain","_desktop_secret_store_bridge":true}"#).unwrap();
        // Fail at COMMIT, after the staged update and the successful OS deletion.
        book.conn.execute_batch("PRAGMA foreign_keys = ON;
            CREATE TABLE parents (id INTEGER PRIMARY KEY);
            CREATE TABLE children (parent INTEGER REFERENCES parents(id) DEFERRABLE INITIALLY DEFERRED);
            CREATE TRIGGER reject_inline AFTER UPDATE OF api_key ON ai_providers
            BEGIN INSERT INTO children VALUES (1); END;").unwrap();
        let result = call(
            &book.conn,
            &mut desk,
            "ai.providers.move_api_key",
            r#"{"name":"cloud","api_key":"replacement","store_id":"sqlcipher_inline","_desktop_secret_store_bridge":true}"#,
        );
        assert!(result.is_err());
        assert_eq!(desk.secrets, [("cloud".into(), "original".into())]);
        assert_eq!(
            &desk.calls[1..],
            [
                "get:cloud:macos_keychain:cloud",
                "delete:cloud:macos_keychain:cloud",
                "exists:cloud:macos_keychain:cloud",
                "set:cloud:macos_keychain:cloud"
            ]
        );
        let row = store::get(&book.conn, "cloud").unwrap();
        assert_eq!(*field(&row, "api_key"), Value::Null);
        assert_eq!(
            *field(field(&row, "secret_ref"), "store_id"),
            s("macos_keychain")
        );
    }

    #[test]
    fn a_keychain_failure_marks_the_ref_unavailable_but_a_new_turn_can_retry() {
        let book = book();
        let mut desk = Desk::default();
        call(
            &book.conn,
            &mut desk,
            "ai.providers.create",
            r#"{"name": "cloud", "base_url": "https://c.test/v1", "acknowledged": true}"#,
        )
        .unwrap();
        call(&book.conn, &mut desk, "ai.providers.set_api_key", r#"{"name": "cloud", "api_key": "sk-native", "store_id": "macos_keychain", "_desktop_secret_store_bridge": true}"#).unwrap();
        desk.fail = true;
        let provider = store::get(&book.conn, "cloud").unwrap();
        let args = kassiber_pytext::loads(r#"{"_desktop_secret_store_bridge": true}"#).unwrap();
        let error = resolve_key(&book.conn, &mut desk, &provider, &args).unwrap_err();
        assert_eq!(error.code, "secret_ref_unavailable");
        assert_eq!(
            *field(error.details.as_ref().unwrap(), "cause_code"),
            s("secret_ref_unavailable")
        );
        assert_eq!(
            text(
                field(&store::get(&book.conn, "cloud").unwrap(), "secret_ref"),
                "state"
            )
            .unwrap(),
            "unavailable"
        );
        desk.fail = false;
        desk.calls.clear();
        let retry = r#"{"provider":"cloud","_desktop_secret_store_bridge":true}"#;
        call(&book.conn, &mut desk, CHAT_PROVIDER, retry).unwrap();
        assert_eq!(desk.calls, ["get:cloud:macos_keychain:cloud"]);
        let row = store::get(&book.conn, "cloud").unwrap();
        assert_eq!(*field(field(&row, "secret_ref"), "state"), s("ok"));
        assert_eq!(*field(&row, "api_key"), Value::Null);

        // A chat can also recover directly, without opening Settings first.
        store::mark_secret_ref_state(&book.conn, "cloud", "missing").unwrap();
        desk.calls.clear();
        call(&book.conn, &mut desk, CHAT_PROVIDER, retry).unwrap();
        assert_eq!(desk.calls, ["get:cloud:macos_keychain:cloud"]);
        let restored = store::get(&book.conn, "cloud").unwrap();
        assert_eq!(*field(field(&restored, "secret_ref"), "state"), s("ok"));

        // A restored foreign reference also looks unavailable on display.
        // Retrying must never rewrite it to point at a local credential.
        desk.calls.clear();
        book.conn.execute(
            "UPDATE ai_provider_secret_refs SET service = 'foreign', state = 'unavailable' WHERE provider_name = 'cloud'",
            [],
        ).unwrap();
        for _ in 0..2 {
            let err = call(&book.conn, &mut desk, CHAT_PROVIDER, retry).unwrap_err();
            assert_eq!(err.code, "secret_ref_unavailable");
        }
        book.conn.execute("UPDATE ai_provider_secret_refs SET state = 'missing' WHERE provider_name = 'cloud'", []).unwrap();
        refresh_native_states(&book.conn, &mut desk, &args).unwrap();
        assert!(call(&book.conn, &mut desk, CHAT_PROVIDER, retry).is_err());
        assert!(desk.calls.is_empty());
    }

    #[test]
    fn loopback_cloud_models_do_not_get_auto_local_disclosure() {
        let book = book();
        let mut desk = Desk::default();
        for (model, on_device) in [
            ("qwen3:4b", true),
            ("qwen3:cloud", false),
            ("gpt-oss:120b-cloud", false),
            ("vision-cloud:latest", false),
        ] {
            let args = dict([("provider", s("ollama")), ("model", s(model))]);
            let snapshot = chat_provider(&book.conn, &mut desk, &args).unwrap();
            assert_eq!(field(&snapshot, "on_device"), &Value::Bool(on_device));
        }
    }

    #[test]
    fn display_reads_never_probe_and_cli_runtimes_go_through_the_broker() {
        let book = book();
        let mut desk = Desk::default();
        let empty = call(&book.conn, &mut desk, "ai.provider_runtime.status", "{}").unwrap();
        assert_eq!(
            empty,
            kassiber_pytext::loads(
                r#"{"providers": [], "checked_at": null, "stale": false, "error": null}"#
            )
            .unwrap()
        );
        call(
            &book.conn,
            &mut desk,
            "ai.providers.acknowledge",
            r#"{"name": "codex"}"#,
        )
        .unwrap();
        let cached = call(
            &book.conn,
            &mut desk,
            "ai.provider_runtime.status",
            r#"{"cached_only": true}"#,
        )
        .unwrap();
        assert_eq!(*field(&cached, "checked_at"), Value::Null);
        // Each probe and listing starts the broker once, through the gate.
        let fake = FakeBroker::new(
            r#"case "$request" in
  '{"command": "status"'*)
    # Echo a ready row per provider asked for ("provider" or "providers"),
    # plus one the client must drop.
    names=$(printf '%s\n' "$request" | sed -n 's/.*"providers\{0,1\}": \[\{0,1\}\([^]}]*\).*/\1/p' | tr -d '",')
    rows=
    for name in $names; do
      rows="$rows{\"provider\": \"$name\", \"state\": \"ready\"}, "
    done
    printf '{"type": "result", "data": [%s{"provider": "claude", "state": "ready"}]}\n' "$rows"
    ;;
  *)
    printf '%s\n' '{"type": "result", "data": [{"id": "gpt-5.4", "check_kind": "binary_presence"}]}'
    ;;
esac
"#,
        );
        desk.broker = Some(fake.host());
        let probed = call(
            &book.conn,
            &mut desk,
            "ai.provider_runtime.status",
            r#"{"provider": "codex"}"#,
        )
        .unwrap();
        assert_eq!(
            *field(&probed, "providers"),
            kassiber_pytext::loads(r#"[{"provider": "codex", "state": "ready"}]"#).unwrap()
        );
        assert_eq!(*field(&probed, "provider"), s("codex"));
        let all = call(&book.conn, &mut desk, "ai.provider_runtime.status", "{}").unwrap();
        assert_eq!(
            *field(&all, "providers"),
            kassiber_pytext::loads(r#"[{"provider": "codex", "state": "ready"}]"#).unwrap()
        );
        // The cache answers a display read now, and a repeat within the TTL.
        call(&book.conn, &mut desk, "ai.provider_runtime.status", "{}").unwrap();
        let cached = call(
            &book.conn,
            &mut desk,
            "ai.provider_runtime.status",
            r#"{"cached_only": true}"#,
        )
        .unwrap();
        assert_eq!(*field(&cached, "providers"), *field(&all, "providers"));
        assert_eq!(fake.launches(), 2);
        let models = call(
            &book.conn,
            &mut desk,
            "ai.list_models",
            r#"{"provider": "codex"}"#,
        )
        .unwrap();
        assert_eq!(
            *field(&models, "models"),
            kassiber_pytext::loads(r#"[{"id": "gpt-5.4", "check_kind": "binary_presence"}]"#)
                .unwrap()
        );
        let tested = call(
            &book.conn,
            &mut desk,
            "ai.test_connection",
            r#"{"base_url": "codex-cli://default", "provider": "codex"}"#,
        )
        .unwrap();
        assert_eq!(
            kassiber_pyjson::dumps(&tested, &Default::default()).unwrap(),
            r#"{"base_url": "codex-cli://default", "model_count": 1, "models": [{"id": "gpt-5.4", "check_kind": "binary_presence"}], "check_kind": "binary_presence", "api_format": null, "detected_api_format": null, "tools_accepted": null, "store_accepted": null, "probe": {"status": "skipped", "reason": "cli_provider", "model": null, "finish_reason": null}, "detection_saved": false}"#
        );
        assert_eq!(fake.launches(), 4);
        assert_eq!(
            fake.requests(),
            [
                r#"{"command": "status", "provider": "codex"}"#,
                r#"{"command": "status", "providers": ["codex"]}"#,
                r#"{"command": "models", "provider": "codex"}"#,
                r#"{"command": "models", "provider": "codex"}"#,
            ]
        );
    }
    /// The desktop's confirmation names the endpoint it asked about: an acknowledgement that
    /// arrives after the row was pointed elsewhere writes nothing.
    #[test]
    fn an_acknowledgement_for_a_replaced_endpoint_writes_nothing() {
        let book = book();
        let mut desk = Desk::default();
        call(
            &book.conn,
            &mut desk,
            "ai.providers.create",
            r#"{"name": "work", "base_url": "https://a.example/v1", "kind": "remote"}"#,
        )
        .unwrap();
        call(
            &book.conn,
            &mut desk,
            "ai.providers.update",
            r#"{"name": "work", "base_url": "https://b.example/v1"}"#,
        )
        .unwrap();
        let refused = call(
            &book.conn,
            &mut desk,
            "ai.providers.acknowledge",
            r#"{"name": "work", "base_url": "https://a.example/v1"}"#,
        )
        .unwrap_err();
        assert_eq!(refused.code, "ai_provider_changed");
        let row = call(
            &book.conn,
            &mut desk,
            "ai.providers.get",
            r#"{"name": "work"}"#,
        )
        .unwrap();
        assert_eq!(text(&row, "acknowledged_at"), None);
        // Without an endpoint (the CLI names the row itself) the row is acknowledged as is.
        call(
            &book.conn,
            &mut desk,
            "ai.providers.acknowledge",
            r#"{"name": "work"}"#,
        )
        .unwrap();
        let row = call(
            &book.conn,
            &mut desk,
            "ai.providers.get",
            r#"{"name": "work"}"#,
        )
        .unwrap();
        assert!(text(&row, "acknowledged_at").is_some());
    }
}
