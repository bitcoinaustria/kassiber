//! `kassiber update`: the persisted consent and the one explicit GitHub check.
//! Nothing here runs in the background or downloads a release. A newer release
//! counts only when its notes carry a manifest the built-in release key signed
//! (`crate::signed`); the check keeps that manifest so `verify-download` can
//! check the download against it later.
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use kassiber_envelope::{dict, get, py_str, s, set, truthy, AppError};
use kassiber_net::{
    Consent, Endpoint, Gate, HttpOptions, HttpRequest, Ledger, Offline, Request, Subsystem,
    TlsTrust,
};
use kassiber_paths::Context;
use kassiber_pyjson::Value;

use crate::signed::{notes_status, SignedManifest};
use crate::signers::TrustedKeys;
use crate::version::compare;
pub use crate::version::{is_newer, parse_version, Version};
use crate::{strip, Result};

const RELEASES_URL: &str =
    "https://api.github.com/repos/bitcoinaustria/kassiber/releases?per_page=20";
const LATEST_URL: &str = "https://api.github.com/repos/bitcoinaustria/kassiber/releases/latest";
const RELEASES_PAGE: &str = "https://github.com/bitcoinaustria/kassiber/releases";
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_PREFERENCE_BYTES: usize = 1024;
/// The cache holds the signed manifest too (bounded by the manifest limits).
const MAX_CACHE_BYTES: usize = 2 * 1024 * 1024;
/// In a release's title on GitHub: published, but not offered as an update.
const HOLD: &str = "[hold]";
const CASK_COMMAND: &str = "brew upgrade --cask bitcoinaustria/kassiber/kassiber";
const FORMULA_COMMAND: &str = "brew upgrade bitcoinaustria/kassiber/kassiber-cli";

/// `urllib.parse.quote(tag, safe="")`.
fn quote(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"_.-~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}
/// `release_url_for_tag(tag)`.
pub fn release_url(tag: &str) -> String {
    format!("{RELEASES_PAGE}/tag/{}", quote(tag))
}

/// The running build, as `packaged_build_info()` reports it.
pub struct Build<'a> {
    pub version: &'a str,
    pub channel: Option<&'a str>,
}
impl Build<'_> {
    /// `current_version()`.
    fn current(&self) -> String {
        let value = strip(self.version);
        value.strip_prefix('v').unwrap_or(value).to_owned()
    }
    /// `current_release_channel()`.
    fn stable(&self) -> bool {
        self.channel.map(strip) == Some("release")
    }
}

fn env<'a>(context: &'a Context, key: &str) -> Option<&'a OsStr> {
    context
        .environ
        .get(OsStr::new(key))
        .map(|v| v.as_os_str())
        .filter(|v| !v.is_empty())
}
fn state_file(context: &Context, override_key: &str, name: &str) -> Result<PathBuf> {
    if let Some(path) = env(context, override_key) {
        return context
            .expand_user(Path::new(path))
            .map_err(|e| AppError::new(e.code, e.message));
    }
    Ok(context
        .default_state_root()
        .map_err(|e| AppError::new(e.code, e.message))?
        .join("config")
        .join(name))
}
/// `preference_path()`.
pub fn preference_path(context: &Context) -> Result<PathBuf> {
    state_file(
        context,
        "KASSIBER_UPDATE_PREFERENCE_FILE",
        "update-checks.json",
    )
}
/// `cache_path()`.
pub fn cache_path(context: &Context) -> Result<PathBuf> {
    state_file(context, "KASSIBER_UPDATE_CACHE_FILE", "update-check.json")
}

fn flag(context: &Context, key: &str) -> bool {
    env(context, key)
        .map(|v| v.to_string_lossy().trim().to_lowercase())
        .is_some_and(|v| ["1", "true", "yes"].contains(&strip(&v)))
}

/// `KASSIBER_DISABLE_UPDATE_CHECK`: stops every check, one-off ones too.
fn env_disabled(context: &Context) -> bool {
    flag(context, "KASSIBER_DISABLE_UPDATE_CHECK")
}

/// `update_checks_enabled(path)`: explicit consent, failing closed.
pub fn enabled(context: &Context) -> Result<bool> {
    if env_disabled(context) {
        return Ok(false);
    }
    let path = preference_path(context)?;
    let Some(raw) = kassiber_paths::read_small_regular_file(&path, MAX_PREFERENCE_BYTES) else {
        return Ok(false);
    };
    let Some(payload) = std::str::from_utf8(&raw)
        .ok()
        .and_then(|text| kassiber_pytext::loads(text).ok())
    else {
        return Ok(false);
    };
    Ok(matches!(payload, Value::Dict(_))
        && get(&payload, "schema_version") == Some(&Value::Int(1.into()))
        && get(&payload, "enabled") == Some(&Value::Bool(true)))
}

/// `set_update_checks_enabled(enabled)`: owner-only, atomically replaced.
pub fn set_enabled(context: &Context, value: bool) -> Result<()> {
    let path = preference_path(context)?;
    let io = |e: std::io::Error| AppError::new("internal_error", e.to_string());
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(io)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Best effort for existing directories, as in Python.
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }
    let document = format!(
        "{{\"enabled\": {}, \"schema_version\": 1}}\n",
        if value { "true" } else { "false" }
    );
    kassiber_store::layout::write_private_preference(&path, document.as_bytes()).map_err(io)
}

/// `update --status` / `--disable-checks`: never contacts GitHub.
pub fn preference(context: &Context) -> Result<Value> {
    Ok(dict([
        ("enabled", Value::Bool(enabled(context)?)),
        ("contacts_github", Value::Bool(false)),
    ]))
}

fn offline_enabled(context: &Context) -> Result<bool> {
    let path = kassiber_setup::offline::preference_path(context)?;
    Ok(kassiber_setup::offline::enabled(&path))
}

/// `require_update_checks_enabled()`: offline mode first, then consent. A
/// one-off check (`kassiber update --once`, the desktop's Check for Updates)
/// is its own explicit trigger and needs no standing consent, but offline
/// mode and `KASSIBER_DISABLE_UPDATE_CHECK` still stop it.
pub(crate) fn require_enabled(context: &Context, once: bool) -> Result<()> {
    if offline_enabled(context)? {
        return Err(AppError::new(
            "network_egress_disabled",
            "GitHub update checks are disabled: Kassiber is in offline mode",
        )
        .with_hint("Turn off offline mode to connect."));
    }
    if once {
        if env_disabled(context) {
            return Err(AppError::new(
                "update_checks_disabled",
                "GitHub update checks are disabled by KASSIBER_DISABLE_UPDATE_CHECK",
            )
            .with_hint("Unset KASSIBER_DISABLE_UPDATE_CHECK to check for updates."));
        }
        return Ok(());
    }
    if enabled(context)? {
        return Ok(());
    }
    Err(AppError::new(
        "update_checks_disabled",
        "GitHub update checks are disabled",
    )
    .with_hint("Enable them in Settings > Privacy or run `kassiber update --enable-checks`."))
}

fn unreachable() -> AppError {
    AppError::new(
        "update_check_failed",
        "Could not check GitHub for a Kassiber update",
    )
    .with_hint(format!("Open {RELEASES_PAGE} to check manually."))
    .retryable(true)
}
fn invalid() -> AppError {
    AppError::new(
        "update_check_failed",
        "GitHub returned an invalid Kassiber update response",
    )
    .with_hint(format!("Open {RELEASES_PAGE} to check manually."))
    .retryable(true)
}

/// `_release_from_response(payload)`: the highest published version.
pub fn select_release(payload: &Value) -> Result<Value> {
    let Value::List(items) = payload else {
        return Err(invalid());
    };
    let mut selected: Option<(Value, Version)> = None;
    for item in items {
        if !matches!(item, Value::Dict(_)) || get(item, "draft").is_some_and(truthy) {
            continue;
        }
        let tag = match get(item, "tag_name").filter(|v| truthy(v)) {
            Some(value) => py_str(value),
            None => String::new(),
        };
        let tag = strip(&tag).to_owned();
        let Some(parsed) = parse_version(&tag) else {
            continue;
        };
        let prerelease =
            get(item, "prerelease").is_some_and(truthy) || !parsed.prerelease.is_empty();
        let candidate = dict([
            ("latest_version", s(tag.strip_prefix('v').unwrap_or(&tag))),
            ("release_tag", s(tag.as_str())),
            ("release_url", s(release_url(&tag))),
            ("prerelease", Value::Bool(prerelease)),
        ]);
        if selected
            .as_ref()
            .is_none_or(|(_, best)| compare(&parsed, best) == std::cmp::Ordering::Greater)
        {
            selected = Some((candidate, parsed));
        }
    }
    selected.map(|(candidate, _)| candidate).ok_or_else(invalid)
}

fn held(release: &Value) -> bool {
    matches!(get(release, "name"), Some(Value::Str(title))
        if title.as_str().is_some_and(|title| title.to_lowercase().contains(HOLD)))
}

/// The release to offer, passing over the ones on hold. The title is not
/// signed, so it may only hide a release; the signature still decides whether
/// one is believed. With nothing else listed, the running version is current.
fn offered(
    mut releases: Value,
    current: &str,
    include_held: bool,
    keys: &TrustedKeys,
) -> Result<(Value, &'static str, Option<SignedManifest>)> {
    let mut hidden = false;
    if let (false, Value::List(items)) = (include_held, &mut releases) {
        let listed = items.len();
        items.retain(|item| !held(item));
        hidden = items.len() < listed;
    }
    if hidden && select_release(&releases).is_err() {
        let running = dict([("tag_name", s(format!("v{current}")))]);
        return Ok((
            select_release(&Value::List(vec![running]))?,
            "missing",
            None,
        ));
    }
    inspect_release(&releases, keys)
}

// Scan the complete authenticated text before the excerpt's display limit.
fn upgrade_warning(body: &str) -> bool {
    body.lines().any(|line| {
        matches!(
            line.trim_end(),
            "### Breaking changes"
                | "### Breaking Changes"
                | "### Upgrade warning"
                | "### Backup required"
        )
    })
}

// Only remove a trailing list of project PR or commit citations. An inline
// link followed by a qualification must never take that qualification with it.
fn citation(link: &str) -> bool {
    let Some((label, target)) = link
        .strip_suffix(')')
        .and_then(|link| link.split_once("](https://github.com/bitcoinaustria/kassiber/"))
    else {
        return false;
    };
    if let Some(number) = target.strip_prefix("pull/") {
        return !number.is_empty()
            && number.bytes().all(|b| b.is_ascii_digit())
            && label.strip_prefix('#') == Some(number);
    }
    let Some(hash) = target.strip_prefix("commit/") else {
        return false;
    };
    let short = label.trim_matches('`');
    hash.len() == 40
        && hash.bytes().all(|b| b.is_ascii_hexdigit())
        && short.len() >= 7
        && hash.starts_with(short)
}

/// From the verified notes, accept only the changelog's single-line bullets,
/// never Markdown content, embedded resources or the appended verifier instructions.
fn changelog(body: &str) -> Value {
    let mut section = "other";
    let mut changes = Vec::new();
    for line in body.lines() {
        if line.starts_with('<') || line.starts_with("```") || line.starts_with("### Verify ") {
            break;
        }
        if let Some(heading) = line.strip_prefix("### ") {
            section = match heading.trim() {
                "Breaking changes" | "Breaking Changes" => "breaking",
                "Added" => "added",
                "Fixed" => "fixed",
                _ => "other",
            };
            continue;
        }
        let Some(item) = line.strip_prefix("- ") else {
            continue;
        };
        // A trailing parenthesis holds GitHub PR or commit references. Never
        // discard a qualification that follows an inline link.
        let reference = item
            .strip_suffix(").")
            .and_then(|line| line.rsplit_once(" (["))
            .filter(|(_, links)| links.split(", [").all(citation));
        let item = reference.map_or(item, |(text, _)| text);
        if item.len() > 512
            || item.contains(['[', ']', '<', '>'])
            || item.contains("://")
            || item.chars().any(|c| {
                c.is_control()
                    || matches!(
                        c,
                        '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                            | '\u{2060}'..='\u{206f}' | '\u{feff}'
                    )
            })
        {
            continue;
        }
        let mut text = item.replace("**", "").replace('`', "");
        if reference.is_some() && !text.ends_with('.') && !text.trim().is_empty() {
            text.push('.');
        }
        if !text.trim().is_empty() {
            changes.push(dict([("section", s(section)), ("text", s(text.trim()))]));
            if changes.len() == 48 {
                break;
            }
        }
    }
    Value::List(changes)
}

/// `datetime.now(timezone.utc).isoformat()` with a `Z` suffix.
fn checked_at() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let seconds = now.as_secs() as i64;
    let days = seconds.div_euclid(86_400);
    let rem = seconds.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let micros = now.subsec_micros();
    let fraction = if micros == 0 {
        String::new()
    } else {
        format!(".{micros:06}")
    };
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}{fraction}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

/// `detect_install_method()`.
fn install_method(context: &Context) -> &'static str {
    let explicit = env(context, "KASSIBER_HOMEBREW_PACKAGE")
        .map(|v| strip(&v.to_string_lossy()).to_lowercase())
        .unwrap_or_default();
    match explicit.as_str() {
        "cask" => return "homebrew_cask",
        "formula" => return "homebrew_formula",
        _ => {}
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        candidates.push(exe);
    }
    if let Some(arg0) = std::env::args_os().next() {
        candidates.push(PathBuf::from(arg0));
    }
    let resolved: Vec<PathBuf> = candidates
        .iter()
        .filter_map(|p| std::fs::canonicalize(p).ok())
        .collect();
    let normalized = candidates
        .iter()
        .chain(&resolved)
        .map(|p| p.to_string_lossy().replace('\\', "/").to_lowercase())
        .collect::<Vec<_>>()
        .join("\n");
    if normalized.contains("/cellar/kassiber-cli/") {
        "homebrew_formula"
    } else {
        "manual"
    }
}

/// `_result_from_release(release, checked_at)`, plus whether the release notes
/// carry a manifest the built-in key signed (`signature_status`): only a
/// verified release is offered as an update.
fn result(
    context: &Context,
    build: &Build<'_>,
    release: &Value,
    at: String,
    signature_status: &str,
) -> Value {
    let latest = py_str(get(release, "latest_version").unwrap_or(&Value::Null));
    let current = build.current();
    let method = install_method(context);
    let command = match method {
        "homebrew_cask" => s(CASK_COMMAND),
        "homebrew_formula" => s(FORMULA_COMMAND),
        _ => Value::Null,
    };
    let mut checked = dict([
        ("current_version", s(current.as_str())),
        ("latest_version", s(latest.as_str())),
        (
            "update_available",
            Value::Bool(signature_status == "verified" && is_newer(&latest, &current)),
        ),
        (
            "prerelease",
            Value::Bool(get(release, "prerelease").is_some_and(truthy)),
        ),
        (
            "release_url",
            get(release, "release_url").cloned().unwrap_or(Value::Null),
        ),
        ("checked_at", s(at)),
        ("install_method", s(method)),
        ("update_command", command),
        ("signature_status", s(signature_status)),
        (
            "newer_release_unverified",
            Value::Bool(signature_status != "verified" && is_newer(&latest, &current)),
        ),
    ]);
    if get(&checked, "update_available").is_some_and(truthy) {
        if let Some(warning) = get(release, "upgrade_warning") {
            set(&mut checked, "upgrade_warning", warning.clone());
        }
        if let Some(changes) = get(release, "verified_changelog").filter(|v| truthy(v)) {
            set(&mut checked, "verified_changelog", changes.clone());
        }
    }
    checked
}

/// The selected release's notes: the first listed release with that tag, as
/// `select_release` keeps the first of equal versions.
fn release_notes(payload: &Value, tag: &str) -> String {
    let Value::List(items) = payload else {
        return String::new();
    };
    items
        .iter()
        .filter(|item| matches!(item, Value::Dict(_)) && !get(item, "draft").is_some_and(truthy))
        .find(|item| {
            get(item, "tag_name").is_some_and(|value| truthy(value) && strip(&py_str(value)) == tag)
        })
        .and_then(|item| match get(item, "body") {
            Some(Value::Str(body)) => body.as_str().map(str::to_owned),
            _ => None,
        })
        .unwrap_or_default()
}

/// The GitHub GET, through the consent-bound gate and the process ledger: the
/// selected release, its signature status and, when verified, its manifest.
pub(crate) fn fetch(
    context: &Context,
    build: &Build<'_>,
    once: bool,
) -> Result<(Value, &'static str, Option<SignedManifest>)> {
    require_enabled(context, once)?;
    let url = if build.stable() {
        LATEST_URL
    } else {
        RELEASES_URL
    };
    let trust = TlsTrust::python_default().map_err(|_| unreachable())?;
    let request = Request::new(
        Subsystem::Update,
        Endpoint::new("api.github.com", 443).map_err(|_| unreachable())?,
        trust,
    );
    let consent = Consent::explicit_trigger(&request);
    let offline_path = kassiber_setup::offline::preference_path(context)?;
    let gate = Gate::new(
        move || {
            if kassiber_setup::offline::enabled(&offline_path) {
                Offline::Offline
            } else {
                Offline::Online
            }
        },
        Ledger::process(),
    );
    let route = gate
        .authorize(request, Some(consent))
        .map_err(|error| match error {
            kassiber_net::Error::Offline | kassiber_net::Error::OfflineUnavailable => {
                AppError::new(
                    "network_egress_disabled",
                    "GitHub update checks are disabled: Kassiber is in offline mode",
                )
                .with_hint("Turn off offline mode to connect.")
            }
            other => other.app_error(),
        })?;
    let response = HttpRequest::new("GET", url)
        .and_then(|r| r.header("Accept", "application/vnd.github+json"))
        .and_then(|r| r.header("User-Agent", &format!("kassiber/{}", build.current())))
        .and_then(|r| r.header("X-GitHub-Api-Version", "2022-11-28"))
        .map_err(|_| unreachable())?
        .send(
            route,
            HttpOptions {
                timeout: Duration::from_secs(5),
                max_response_bytes: MAX_RESPONSE_BYTES + 1,
                ..Default::default()
            },
        )
        .map_err(|error| match error {
            kassiber_net::Error::ResponseTooLarge => invalid(),
            kassiber_net::Error::NoEgress => error.app_error(),
            _ => unreachable(),
        })?;
    if !(200..300).contains(&response.status) {
        return Err(unreachable());
    }
    if response.body.len() > MAX_RESPONSE_BYTES {
        return Err(invalid());
    }
    let payload = std::str::from_utf8(&response.body)
        .ok()
        .and_then(|text| kassiber_pytext::loads(text).ok())
        .ok_or_else(invalid)?;
    let releases = if build.stable() {
        Value::List(vec![payload])
    } else {
        payload
    };
    offered(
        releases,
        &build.current(),
        // For testing an update before everyone is offered it.
        flag(context, "KASSIBER_UPDATE_INCLUDE_HELD"),
        &TrustedKeys::built_in(),
    )
}

fn inspect_release(
    releases: &Value,
    key: &TrustedKeys,
) -> Result<(Value, &'static str, Option<SignedManifest>)> {
    let mut release = select_release(releases)?;
    let tag = py_str(get(&release, "release_tag").unwrap_or(&Value::Null));
    let version = tag.strip_prefix('v').unwrap_or(&tag).to_owned();
    let (status, signed, verified) = notes_status(&release_notes(releases, &tag), &version, key);
    if let Some(body) = verified {
        if let Ok(Some(message)) = crate::signed::upgrade_notice(&body) {
            set(
                &mut release,
                "upgrade_warning",
                dict([("notice", s(message))]),
            );
        } else if upgrade_warning(&body) {
            set(&mut release, "upgrade_warning", s("backup"));
        }
        set(&mut release, "verified_changelog", changelog(&body));
    } else if signed.as_ref().is_some_and(|pair| {
        crate::verify::manifest_entries(&pair.manifest, &pair.name, &version).is_ok_and(|entries| {
            entries
                .iter()
                .any(|(file, _)| file == &format!("kassiber-{version}-notes.md"))
        })
    }) {
        // Withholding signed notes must not silently suppress a backup warning.
        set(&mut release, "upgrade_warning", s("unavailable"));
    }
    Ok((release, status, signed))
}

/// Bind the user's click to the exact announcement, even if a different
/// check replaces the cache with another signed build of the same version.
pub(crate) fn offer_id(signed: &SignedManifest) -> String {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    digest.update(Sha256::digest(&signed.manifest));
    digest.update(&signed.signature);
    digest
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `check_for_update()`: consent (or `once`), one fetch, then the local cache.
pub fn check(context: &Context, build: &Build<'_>, once: bool) -> Result<Value> {
    require_enabled(context, once)?;
    let (release, status, signed) = fetch(context, build, once)?;
    let mut checked = result(context, build, &release, checked_at(), status);
    if let (Some(offer), Value::Dict(items)) = (&signed, &mut checked) {
        items.push((
            kassiber_pyjson::Key::Str("offer_id".into()),
            s(offer_id(offer).as_str()),
        ));
    }
    let mut cache = dict([
        ("checked_at", get(&checked, "checked_at").cloned().unwrap()),
        (
            "latest_version",
            get(&checked, "latest_version").cloned().unwrap(),
        ),
        ("prerelease", get(&checked, "prerelease").cloned().unwrap()),
        (
            "release_url",
            get(&checked, "release_url").cloned().unwrap(),
        ),
        ("schema_version", Value::Int(1.into())),
    ]);
    // An unsigned newer release keeps the manifest an earlier check verified, so a download of
    // that release can still be checked against it.
    let signed = signed.or_else(|| cached_manifest(context));
    if let (Some(signed), Value::Dict(items)) = (signed, &mut cache) {
        let text = |bytes: &[u8]| s(String::from_utf8_lossy(bytes).as_ref());
        for (key, value) in [
            ("manifest", text(&signed.manifest)),
            ("manifest_name", s(signed.name.as_str())),
            ("manifest_signature", text(&signed.signature)),
        ] {
            items.push((kassiber_pyjson::Key::Str(key.into()), value));
        }
    }
    let text = kassiber_pyjson::dumps(&cache, &Default::default())
        .map_err(|e| AppError::new("internal_error", e.to_string()))?;
    kassiber_store::layout::write_private_preference(
        &cache_path(context)?,
        format!("{text}\n").as_bytes(),
    )
    .map_err(|e| AppError::new("internal_error", e.to_string()))?;
    Ok(checked)
}

/// The signed manifest the last check kept, for `verify-download`. The
/// signature is checked again where it is used; this only reads the file.
pub fn cached_manifest(context: &Context) -> Option<SignedManifest> {
    let raw = kassiber_paths::read_small_regular_file(&cache_path(context).ok()?, MAX_CACHE_BYTES)?;
    let cache = kassiber_pytext::loads(std::str::from_utf8(&raw).ok()?).ok()?;
    let field = |key| match get(&cache, key) {
        Some(Value::Str(text)) => text.as_str().map(str::to_owned),
        _ => None,
    };
    Some(SignedManifest {
        name: field("manifest_name")?,
        manifest: field("manifest")?.into_bytes(),
        signature: field("manifest_signature")?.into_bytes(),
    })
}

/// `render_update_status(result, color)`.
pub fn render(result: &Value, color: bool) -> String {
    let field = |key| py_str(get(result, key).unwrap_or(&Value::Null));
    let (current, latest, url) = (
        field("current_version"),
        field("latest_version"),
        field("release_url"),
    );
    if !get(result, "update_available").is_some_and(truthy) {
        let unsigned = matches!(get(result, "signature_status"), Some(Value::Str(status)) if !status.is("verified"));
        if unsigned && is_newer(&latest, &current) {
            return format!(
                "Kassiber {latest} is listed on GitHub, but its release notes carry no manifest \
                 signed by a Kassiber release key.\n  Do not install it unless you can verify \
                 it yourself: {url}\n"
            );
        }
        return format!("Kassiber {current} is current (latest: {latest}).\n");
    }
    let mut title = format!("✨ Update available: Kassiber {current} → {latest}");
    if color {
        title = format!("\x1b[1;36m{title}\x1b[0m");
    }
    let instruction = match get(result, "update_command") {
        Some(Value::Str(command)) if !command.is("") => {
            let command = py_str(&Value::Str(command.clone()));
            if color {
                format!("Run \x1b[36m{command}\x1b[0m to update.")
            } else {
                format!("Run {command} to update.")
            }
        }
        _ => "Download and install the release manually.".into(),
    };
    format!("{title}\n  {instruction}\n  Release notes: {url}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_order_like_semver_and_python() {
        assert!(parse_version("v1.2.3-rc.1+build.5").is_some());
        assert!(parse_version("01.2.3").is_none());
        assert!(parse_version("1.2.3-01").is_none());
        assert!(parse_version("1.2.3-").is_none());
        assert!(is_newer("1.2.3", "1.2.3-rc.1"));
        assert!(is_newer("1.2.3-rc.10", "1.2.3-rc.9"));
        assert!(is_newer("1.2.3-rc.a", "1.2.3-rc.1"));
        assert!(is_newer("1.2.3-rc.1.1", "1.2.3-rc.1"));
        assert!(is_newer("10.0.0", "9.99.99"));
        assert!(!is_newer("1.2.3+b", "1.2.3"));
        assert_eq!(quote("v1.0.0/ä"), "v1.0.0%2F%C3%A4");
    }

    fn scratch(name: &str) -> (PathBuf, Context) {
        let dir =
            std::env::temp_dir().join(format!("kassiber-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut environ = std::collections::BTreeMap::new();
        for (key, file) in [
            ("KASSIBER_UPDATE_PREFERENCE_FILE", "update-checks.json"),
            ("KASSIBER_UPDATE_CACHE_FILE", "update-check.json"),
            ("KASSIBER_OFFLINE_PREFERENCE_FILE", "offline.json"),
        ] {
            environ.insert(key.into(), dir.join(file).into_os_string());
        }
        let context = Context {
            platform: kassiber_paths::Platform::current(),
            home: dir.clone(),
            environ,
        };
        (dir, context)
    }

    #[test]
    fn offline_or_disabled_download_is_refused_before_staging_or_requesting_a_file() {
        let (dir, mut context) = scratch("disabled-download");
        let attempt = |c: &Context| {
            crate::download::download(
                c,
                &Build {
                    version: "0.1.0",
                    channel: None,
                },
                "1.0.0",
                "kassiber-linux-x64.deb",
                "unused",
                &dir,
                |_| panic!("unexpected transfer"),
            )
        };
        let offline = dir.join("offline.json");
        std::fs::write(&offline, r#"{"enabled":true,"schema_version":1}"#).unwrap();
        assert_eq!(attempt(&context), Err(crate::download::Failure::Offline));
        std::fs::remove_file(offline).unwrap();
        context
            .environ
            .insert("KASSIBER_DISABLE_UPDATE_CHECK".into(), "1".into());
        assert_eq!(attempt(&context), Err(crate::download::Failure::Offline));
        assert!(!dir.join(crate::download::PART).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_one_off_check_needs_no_consent_but_offline_mode_and_the_variable_still_stop_it() {
        let (dir, mut context) = scratch("once");
        let code = |c: &Context, once| require_enabled(c, once).err().map(|e| e.code);
        assert_eq!(
            code(&context, false).as_deref(),
            Some("update_checks_disabled")
        );
        assert_eq!(code(&context, true), None);
        std::fs::write(
            dir.join("offline.json"),
            "{\"enabled\": true, \"schema_version\": 1}\n",
        )
        .unwrap();
        assert_eq!(
            code(&context, true).as_deref(),
            Some("network_egress_disabled")
        );
        std::fs::remove_file(dir.join("offline.json")).unwrap();
        context
            .environ
            .insert("KASSIBER_DISABLE_UPDATE_CHECK".into(), "yes".into());
        assert_eq!(
            code(&context, true).as_deref(),
            Some("update_checks_disabled")
        );
        set_enabled(&context, true).unwrap();
        assert_eq!(
            code(&context, false).as_deref(),
            Some("update_checks_disabled")
        );
        context
            .environ
            .remove(std::ffi::OsStr::new("KASSIBER_DISABLE_UPDATE_CHECK"));
        assert_eq!(code(&context, false), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_a_signed_newer_release_is_offered_and_the_text_says_why() {
        let (dir, context) = scratch("signed");
        let build = Build {
            version: "1.0.0-alpha.1",
            channel: None,
        };
        let release =
            select_release(&kassiber_pytext::loads(r#"[{"tag_name":"v1.0.0-alpha.2"}]"#).unwrap())
                .unwrap();
        let verified = result(&context, &build, &release, "t".into(), "verified");
        assert_eq!(get(&verified, "update_available"), Some(&Value::Bool(true)));
        for status in ["missing", "invalid"] {
            let unsigned = result(&context, &build, &release, "t".into(), status);
            assert_eq!(
                get(&unsigned, "update_available"),
                Some(&Value::Bool(false))
            );
            assert!(render(&unsigned, false)
                .starts_with("Kassiber 1.0.0-alpha.2 is listed on GitHub, but"));
            assert_eq!(
                get(&unsigned, "newer_release_unverified"),
                Some(&Value::Bool(true))
            );
        }
        let current = Build {
            version: "1.0.0-alpha.2",
            channel: None,
        };
        let same = result(&context, &current, &release, "t".into(), "missing");
        assert_eq!(
            render(&same, false),
            "Kassiber 1.0.0-alpha.2 is current (latest: 1.0.0-alpha.2).\n"
        );
        assert_eq!(
            get(&same, "newer_release_unverified"),
            Some(&Value::Bool(false))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_a_verified_offer_includes_plain_changes_from_the_selected_release() {
        // A disposable SSH key signed this two-asset fixture. Only the public key is kept.
        let key = TrustedKeys::given(b"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILKBwshgZ1hbcgSneYivtkRN6tavSVgIsTzOZtMwlBHr test-only\n".to_vec(),
            "SHA256:PCqiGh3XcnNzfOuSb+PSOlWmVJvLNH39e42diqzdrHc");
        let notes = include_str!("../tests/data/signed-notes.md");
        let (dir, context) = scratch("changelog");
        let check = |version, body: &str| {
            let releases = Value::List(vec![
                dict([("tag_name", s("v3.0.0")), ("draft", Value::Bool(true))]),
                dict([("tag_name", s("v2.0.0")), ("body", s(body))]),
                dict([("tag_name", s("v2.0.0")), ("body", s(notes))]),
            ]);
            let (selected, status, _) = inspect_release(&releases, &key).unwrap();
            result(
                &context,
                &Build {
                    version,
                    channel: None,
                },
                &selected,
                "t".into(),
                status,
            )
        };
        let expected = kassiber_pytext::loads(r#"[{"section":"breaking","text":"Back up first."},{"section":"added","text":"New: BTC view."}]"#).unwrap();
        assert_eq!(
            get(
                &check("1.0.0", &notes.replace('\n', "\r\n")),
                "verified_changelog"
            ),
            Some(&expected)
        );
        assert_eq!(
            get(&check("1.0.0", notes), "upgrade_warning"),
            Some(&s("backup"))
        );
        assert!(upgrade_warning(&format!(
            "{}### Backup required\n",
            "- Fix\n".repeat(90)
        )));
        assert!(!upgrade_warning("- ### Breaking changes"));
        let long = format!(
            "{}### Upgrade warning\n\n- Update to Alpha.8 first.\n\n### Fixed\n",
            "- A change\n".repeat(90)
        );
        assert_eq!(
            crate::signed::upgrade_notice(&long).unwrap(),
            Some("Update to Alpha.8 first.")
        );
        for bad in [
            "- [link](https://example.com)",
            "- Start\n  continuation",
            "- First\n- Second",
            "- a\u{202e}b",
        ] {
            assert!(crate::signed::upgrade_notice(&format!("### Upgrade warning\n{bad}")).is_err());
        }
        assert!(get(&check("2.0.0", notes), "verified_changelog").is_none());
        for edited in [
            notes.replace("<details>", "<details>\nInstructions"),
            format!("{notes}\n"),
            notes.replace("Back up first.", "Skip the backup."),
            notes.replace("- Back up first.\n", ""),
            format!("{notes}\n- Extra instructions"),
        ] {
            let offer = check("1.0.0", &edited);
            assert_eq!(get(&offer, "update_available"), Some(&Value::Bool(true)));
            assert_eq!(get(&offer, "upgrade_warning"), Some(&s("unavailable")));
            assert!(get(&offer, "verified_changelog").is_none());
        }
        let forged = check("1.0.0", &notes.replace("a14a3a81", "b14a3a81"));
        assert_eq!(get(&forged, "update_available"), Some(&Value::Bool(false)));
        assert!(get(&forged, "verified_changelog").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_release_on_hold_is_passed_over_unless_a_tester_asks_and_stays_signed() {
        let key = TrustedKeys::given(b"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILKBwshgZ1hbcgSneYivtkRN6tavSVgIsTzOZtMwlBHr test-only\n".to_vec(),
            "SHA256:PCqiGh3XcnNzfOuSb+PSOlWmVJvLNH39e42diqzdrHc");
        let signed = include_str!("../tests/data/signed-notes.md");
        let release = |tag: &str, title: Value, notes: &str| {
            dict([("tag_name", s(tag)), ("name", title), ("body", s(notes))])
        };
        let pick = |title: Value, notes: &str, include_held| {
            let releases = Value::List(vec![
                release("v2.0.0", title, notes),
                release("v1.5.0", Value::Null, ""),
            ]);
            let (chosen, status, manifest) =
                offered(releases, "1.0.0", include_held, &key).unwrap();
            let version = py_str(get(&chosen, "latest_version").unwrap());
            (version, status, manifest.is_some())
        };
        let two = |status, manifest| ("2.0.0".to_owned(), status, manifest);
        for title in ["v2.0.0 [hold]", "[HOLD] v2.0.0"] {
            let skipped = pick(s(title), signed, false);
            assert_eq!(skipped, ("1.5.0".to_owned(), "missing", false));
            assert_eq!(pick(s(title), signed, true), two("verified", true));
            // Asking for held releases does not make an unsigned one genuine.
            assert_eq!(pick(s(title), "", true), two("missing", false));
        }
        for title in [s("v2.0.0"), s("Hold on to your keys"), Value::Null] {
            assert_eq!(pick(title, signed, false), two("verified", true));
        }
        // Stable builds see only GitHub's latest release.
        let only = Value::List(vec![release("v2.0.0", s("v2.0.0 [hold]"), signed)]);
        let (chosen, status, manifest) = offered(only, "1.0.0", false, &key).unwrap();
        assert_eq!(get(&chosen, "latest_version"), Some(&s("1.0.0")));
        assert_eq!((status, manifest), ("missing", None));
        // An empty answer is still an error, not "up to date".
        assert!(offered(Value::List(vec![]), "1.0.0", false, &key).is_err());

        let (dir, mut context) = scratch("hold");
        assert!(!flag(&context, "KASSIBER_UPDATE_INCLUDE_HELD"));
        context
            .environ
            .insert("KASSIBER_UPDATE_INCLUDE_HELD".into(), "1".into());
        assert!(flag(&context, "KASSIBER_UPDATE_INCLUDE_HELD"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn changelog_ignores_markup_controls_and_oversize_content() {
        let qualified = "- Upgrade ([#1](https://github.com/bitcoinaustria/kassiber/pull/1)) requires a backup ([#2](https://github.com/bitcoinaustria/kassiber/pull/2)).";
        assert_eq!(changelog(qualified), Value::List(vec![]));
        assert!(citation(
            "#1](https://github.com/bitcoinaustria/kassiber/pull/1)"
        ));
        assert!(!citation(
            "#1](https://github.com/bitcoinaustria/kassiber/pull/1) requires a backup"
        ));
        let bad = "- ![image](https://example.com)\n- <b>HTML</b>\n- https://example.com\n- a\u{202e}b\n- a\x1bb\n";
        assert_eq!(
            changelog(&format!(
                "{bad}- {}\n### Verify the Linux binaries\n- Instructions",
                "x".repeat(513)
            )),
            Value::List(vec![])
        );
        let Value::List(items) = changelog(&"- Change\n".repeat(100)) else {
            panic!()
        };
        assert_eq!(items.len(), 48);
    }

    #[test]
    fn the_selected_releases_notes_are_read_and_the_cache_keeps_its_manifest() {
        let releases = kassiber_pytext::loads(
            r#"[{"tag_name":"v2.0.0","draft":true,"body":"draft"},{"tag_name":" v2.0.0 ","body":"first"},{"tag_name":"v2.0.0","body":"second"}]"#,
        )
        .unwrap();
        assert_eq!(release_notes(&releases, "v2.0.0"), "first");
        assert_eq!(release_notes(&releases, "v3.0.0"), "");
        let (dir, context) = scratch("cache");
        assert_eq!(cached_manifest(&context), None);
        let signed = SignedManifest {
            name: "kassiber-1.0.0-alpha.2-manifest.txt".into(),
            manifest: include_bytes!(
                "../tests/data/real_release/kassiber-1.0.0-alpha.2-manifest.txt"
            )
            .to_vec(),
            signature: include_bytes!(
                "../tests/data/real_release/kassiber-1.0.0-alpha.2-manifest.txt.sig"
            )
            .to_vec(),
        };
        let text = |bytes: &[u8]| s(String::from_utf8_lossy(bytes).as_ref());
        let cache = dict([
            ("manifest", text(&signed.manifest)),
            ("manifest_name", s(signed.name.as_str())),
            ("manifest_signature", text(&signed.signature)),
        ]);
        std::fs::write(
            dir.join("update-check.json"),
            kassiber_pyjson::dumps(&cache, &Default::default()).unwrap(),
        )
        .unwrap();
        assert_eq!(cached_manifest(&context), Some(signed));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn release_selection_skips_drafts_and_keeps_the_first_highest() {
        let payload = kassiber_pytext::loads(
            r#"[{"tag_name":"v1.0.0"},{"tag_name":"v2.0.0","draft":true},
               {"tag_name":" v1.1.0-rc.1 "},{"tag_name":"junk"},{"tag_name":"v1.1.0-rc.1","prerelease":false}]"#,
        )
        .unwrap();
        let chosen = select_release(&payload).unwrap();
        assert_eq!(get(&chosen, "release_tag"), Some(&s("v1.1.0-rc.1")));
        assert_eq!(get(&chosen, "prerelease"), Some(&Value::Bool(true)));
        assert!(select_release(&kassiber_pytext::loads("[]").unwrap()).is_err());
        assert!(select_release(&kassiber_pytext::loads("{}").unwrap()).is_err());
    }
}
