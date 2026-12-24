//! `kassiber update`: the persisted consent and the one explicit GitHub check.
//! Nothing here runs in the background or downloads a release. A newer release
//! counts only when its notes carry a manifest the built-in release key signed
//! (`crate::signed`); the check keeps that manifest so `verify-download` can
//! check the download against it later.
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use kassiber_envelope::{dict, get, py_str, s, truthy, AppError};
use kassiber_net::{
    Consent, Endpoint, Gate, HttpOptions, HttpRequest, Ledger, Offline, Request, Subsystem,
    TlsTrust,
};
use kassiber_paths::Context;
use kassiber_pyjson::Value;

use crate::signed::{notes_status, SignedManifest};
use crate::version::compare;
pub use crate::version::{is_newer, parse_version, Version};
use crate::{strip, Result};

const RELEASES_URL: &str =
    "https://api.github.com/repos/bitcoinaustria/kassiber/releases?per_page=20";
const LATEST_URL: &str = "https://api.github.com/repos/bitcoinaustria/kassiber/releases/latest";
const RELEASES_PAGE: &str = "https://github.com/bitcoinaustria/kassiber/releases";
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_PREFERENCE_BYTES: usize = 1024;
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
    kassiber_paths::release_cache::path(context).map_err(|e| AppError::new(e.code, e.message))
}

/// `KASSIBER_DISABLE_UPDATE_CHECK`: stops every check, one-off ones too.
fn env_disabled(context: &Context) -> bool {
    env(context, "KASSIBER_DISABLE_UPDATE_CHECK")
        .map(|v| v.to_string_lossy().trim().to_lowercase())
        .is_some_and(|v| ["1", "true", "yes"].contains(&strip(&v)))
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
fn require_enabled(context: &Context, once: bool) -> Result<()> {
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
    dict([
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
    ])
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
/// selected release, its signature status and the verified manifests of that
/// release and of the running version, as far as the answer carries them.
fn fetch(context: &Context, build: &Build<'_>, once: bool) -> Result<Fetched> {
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
    let release = select_release(&releases)?;
    let tag = py_str(get(&release, "release_tag").unwrap_or(&Value::Null));
    let version = tag.strip_prefix('v').unwrap_or(&tag).to_owned();
    let (status, signed) = notes_status(&release_notes(&releases, &tag), &version);
    let current = build.current();
    let (_, installed) = notes_status(&release_notes(&releases, &format!("v{current}")), &current);
    Ok(Fetched {
        release,
        status,
        signed,
        installed,
    })
}

struct Fetched {
    release: Value,
    status: &'static str,
    signed: Option<SignedManifest>,
    installed: Option<SignedManifest>,
}

fn manifest_fields(signed: &SignedManifest) -> [(&'static str, Value); 3] {
    let text = |bytes: &[u8]| s(String::from_utf8_lossy(bytes).as_ref());
    [
        ("manifest", text(&signed.manifest)),
        ("manifest_name", s(signed.name.as_str())),
        ("manifest_signature", text(&signed.signature)),
    ]
}

/// The manifests the cache keeps after a check. An unsigned newer release keeps the manifest an
/// earlier check verified, so a download of that release can still be checked against it. The
/// running version's own manifest stays when a newer one takes its place: a proof this version
/// makes names it as the official program.
fn keep_manifests(
    context: &Context,
    build: &Build<'_>,
    signed: Option<SignedManifest>,
    installed: Option<SignedManifest>,
    cache: &mut Value,
) {
    let name = format!("kassiber-{}-manifest.txt", build.current());
    let installed = installed
        .or_else(|| kassiber_paths::release_cache::find(context, &name).map(signed_manifest));
    let signed = signed.or_else(|| cached_manifest(context));
    let Value::Dict(items) = cache else { return };
    let mut push = |key: &str, value| items.push((kassiber_pyjson::Key::Str(key.into()), value));
    if let Some(installed) =
        installed.filter(|own| signed.as_ref().is_none_or(|signed| signed.name != own.name))
    {
        push(
            kassiber_paths::release_cache::INSTALLED,
            dict(manifest_fields(&installed)),
        );
    }
    for (key, value) in signed.iter().flat_map(manifest_fields) {
        push(key, value);
    }
}

/// `check_for_update()`: consent (or `once`), one fetch, then the local cache.
pub fn check(context: &Context, build: &Build<'_>, once: bool) -> Result<Value> {
    require_enabled(context, once)?;
    let Fetched {
        release,
        status,
        signed,
        installed,
    } = fetch(context, build, once)?;
    let checked = result(context, build, &release, checked_at(), status);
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
    keep_manifests(context, build, signed, installed, &mut cache);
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
    kassiber_paths::release_cache::read(context).map(signed_manifest)
}

fn signed_manifest(cached: kassiber_paths::release_cache::CachedManifest) -> SignedManifest {
    SignedManifest {
        name: cached.manifest_name,
        manifest: cached.manifest.into_bytes(),
        signature: cached.manifest_signature.into_bytes(),
    }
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
                 signed by the Kassiber release key.\n  Do not install it unless you can verify \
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

    /// A proof made by the installed version needs that version's manifest long after a newer
    /// release came out.
    #[test]
    fn a_newer_release_leaves_the_installed_versions_manifest_in_the_cache() {
        use kassiber_paths::release_cache::find;
        let (dir, context) = scratch("installed");
        let of = |version: &str| SignedManifest {
            name: format!("kassiber-{version}-manifest.txt"),
            manifest: format!("manifest {version}").into_bytes(),
            signature: format!("signature {version}").into_bytes(),
        };
        let name = |version: &str| of(version).name;
        let build = Build {
            version: "v1.0.0",
            channel: Some("release"),
        };
        let store = |build: &Build<'_>, signed, installed| {
            let mut cache = dict::<&str>([]);
            keep_manifests(&context, build, signed, installed, &mut cache);
            let text = kassiber_pyjson::dumps(&cache, &Default::default()).unwrap();
            std::fs::write(dir.join("update-check.json"), text).unwrap();
        };
        let kept = |version: &str| find(&context, &name(version)).map(signed_manifest);

        store(&build, Some(of("1.0.0")), Some(of("1.0.0")));
        assert_eq!(kept("1.0.0"), Some(of("1.0.0")));
        // Newer releases, also one whose signature is missing, keep both.
        for signed in [Some(of("1.1.0")), Some(of("1.2.0")), None] {
            store(&build, signed, None);
            assert_eq!(kept("1.0.0"), Some(of("1.0.0")));
        }
        assert_eq!(cached_manifest(&context), Some(of("1.2.0")));
        // After the update the newest manifest is the installed version's own.
        let updated = Build {
            version: "1.2.0",
            channel: Some("release"),
        };
        store(&updated, Some(of("1.2.0")), None);
        assert_eq!(kept("1.2.0"), Some(of("1.2.0")));
        assert_eq!(kept("1.0.0"), None);
        // An answer that lists the running version supplies it on the first check.
        std::fs::remove_file(dir.join("update-check.json")).unwrap();
        store(&build, Some(of("1.2.0")), Some(of("1.0.0")));
        assert_eq!(kept("1.0.0"), Some(of("1.0.0")));
        assert_eq!(cached_manifest(&context), Some(of("1.2.0")));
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
