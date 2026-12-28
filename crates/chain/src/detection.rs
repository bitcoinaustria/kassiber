//! Local Core discovery runs only under the explicit detect action. Reading a
//! bitcoin.conf is configuration, never authority for a non-loopback probe.
use super::*;
use kassiber_net::HttpUrl;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn context() -> Result<kassiber_paths::Context> {
    kassiber_paths::Context::from_env()
        .map_err(|_| AppError::new("config_error", "Home directory unavailable"))
}
fn expand(path: &str) -> Result<PathBuf> {
    context()?
        .expand_user(Path::new(path))
        .map_err(|e| AppError::new("validation", e.to_string()))
}

/// Resolve the current user's home exactly as cookie validation does.
/// A native Windows path can use either separator after the tilde.
pub(crate) fn cookie_path(raw: &str) -> Result<PathBuf> {
    if Path::new(raw).starts_with("~") {
        expand(raw)
    } else {
        Ok(raw.into())
    }
}
/// Every candidate in the folder the user picked (`core_folder`), or in Core's
/// default folders. The same login found through two folders is listed once.
/// Two folders can disagree on the password of one login, and only a probe can
/// tell which is current, so the later one keeps its folder in its reference.
pub(crate) fn search(args: &Value) -> Result<Vec<Value>> {
    let picked = args["core_folder"].as_str().map(Path::new);
    let dirs = context()?.bitcoin_core_search(picked).ok_or_else(|| {
        AppError::new("validation", "The Bitcoin Core data folder is unavailable").with_hint(
            "Choose the local folder that holds this node's blocks and chainstate folders.",
        )
    })?;
    search_in(&dirs)
}
pub(crate) fn search_in(dirs: &[PathBuf]) -> Result<Vec<Value>> {
    let mut found: Vec<Value> = Vec::new();
    let mut seen = BTreeSet::new();
    for dir in dirs {
        for mut candidate in candidates(dir)? {
            if !seen.insert(credential_ref(&candidate)) {
                if found.contains(&candidate) {
                    continue;
                }
                candidate["credential_folder"] = json!(dir.to_string_lossy());
            }
            found.push(candidate);
        }
    }
    Ok(found)
}
pub(crate) fn loopback(raw: &str) -> bool {
    let Ok(url) = HttpUrl::parse(raw) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    let host = url.host_str().unwrap_or("").trim_matches(['[', ']']);
    // HttpUrl already parses and canonicalizes IPv4/IPv6 literals. No resolver.
    // A name such as 127.example.com is not an address.
    host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}
pub(crate) fn validate_cookie(config: &Value) -> Result<()> {
    let Some(path) = config::value(config, &["cookiefile", "cookie_file"]) else {
        return Ok(());
    };
    let url = config::value(config, &["url"]).unwrap_or("");
    if !loopback(url) || url.contains(['\\', '@']) {
        return Err(AppError::new("validation","Bitcoin Core cookie-file credentials can only be used with a loopback RPC URL")
            .with_hint("Use username/password auth for remote Core RPC, or point the cookie-file backend at localhost."));
    }
    if config::value(config, &["tor_proxy", "proxy"]).is_some() {
        return Err(AppError::new(
            "validation",
            "Bitcoin Core cookie files require a direct connection",
        ));
    }
    let path = cookie_path(path)?;
    if managed_cookie(config, &path)? {
        return Ok(());
    }
    if !context()?.is_bitcoin_core_cookie(&path) {
        return Err(AppError::new("validation","Desktop Bitcoin Core cookie-file credentials must point at a node's .cookie file")
            .with_hint("Use the .cookie file in the node's data folder, beside its blocks and chainstate folders. If the data is on an external drive, connect it first."));
    }
    Ok(())
}
/// Recheck the binding when probing or using a saved book, including a book
/// edited outside the desktop or moved from another computer.
pub(crate) fn managed_cookie(config: &Value, path: &Path) -> Result<bool> {
    if !path.ends_with("bitcoin-core/main/.cookie") {
        return Ok(false);
    }
    let expected = kassiber_paths::Context::from_env()
        .map_err(|_| app("Managed Bitcoin Core is unavailable"))?
        .native_state_root()
        .join("bitcoin-core/main/.cookie");
    if path != expected
        || config::value(config, &["url"]) != Some(kassiber_paths::MANAGED_CORE_URL)
        || config::value(config, &["tor_proxy", "proxy"]).is_some()
        || !kassiber_paths::canonicalize_allow_missing(path).is_ok_and(|p| p == expected)
    {
        return Err(app(
            "The managed Bitcoin Core cookie requires its direct local endpoint",
        ));
    }
    Ok(true)
}
type Settings = BTreeMap<String, BTreeMap<String, String>>;
fn parse_conf(text: &str) -> Settings {
    let mut result = Settings::new();
    let mut section = "global".to_owned();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if let Some(next) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = next.trim().to_lowercase();
            if section.is_empty() {
                section = "global".into();
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_lowercase();
        if key.is_empty() {
            continue;
        }
        let (scope, key) = key
            .split_once('.')
            .filter(|(a, b)| !a.is_empty() && !b.is_empty())
            .unwrap_or((&section, &key));
        result
            .entry(scope.trim().into())
            .or_default()
            .insert(key.trim().into(), value.trim().into());
    }
    result
}
pub(crate) fn candidates(root: &Path) -> Result<Vec<Value>> {
    let settings = std::fs::read_to_string(root.join("bitcoin.conf"))
        .map(|s| parse_conf(&s))
        .unwrap_or_default();
    let mut found = Vec::new();
    let mut seen = BTreeSet::new();
    for (network, port, cookie, aliases) in [
        ("main", 8332, ".cookie", &["main", "mainnet"][..]),
        // `test` is testnet3; testnet4 has its own section, port and cookie
        // directory and is never offered as `test`.
        (
            "test",
            18332,
            "testnet3/.cookie",
            &["test", "testnet", "testnet3"][..],
        ),
        ("testnet4", 48332, "testnet4/.cookie", &["testnet4"][..]),
        ("regtest", 18443, "regtest/.cookie", &["regtest"][..]),
        ("signet", 38332, "signet/.cookie", &["signet"][..]),
    ] {
        let mut merged = settings.get("global").cloned().unwrap_or_default();
        for alias in aliases {
            if let Some(extra) = settings.get(*alias) {
                merged.extend(extra.clone());
            }
        }
        let url = rpc_url(port, &merged);
        if !loopback(&url) {
            continue;
        }
        let configured = merged.get("rpccookiefile").filter(|s| !s.is_empty());
        let path = if let Some(path) = configured {
            let p = expand(path)?;
            if p.is_absolute() {
                p
            } else {
                root.join(p)
            }
        } else {
            // `datadir=` moves everything but bitcoin.conf itself.
            merged
                .get("datadir")
                .filter(|s| !s.is_empty())
                .map(|s| expand(s))
                .transpose()?
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| root.to_owned())
                .join(cookie)
        };
        let mut common = json!({"name":format!("local-core-{network}"),"kind":"bitcoinrpc","chain":"bitcoin","network":network,"url":url,"timeout":2});
        if let (Some(user), Some(password)) = (
            merged.get("rpcuser").filter(|s| !s.is_empty()),
            merged.get("rpcpassword").filter(|s| !s.is_empty()),
        ) {
            let mut basic = common.clone();
            basic["auth_source"] = json!("basic");
            basic["credential_source"] = json!("bitcoin.conf");
            basic["username"] = json!(user);
            basic["password"] = json!(password);
            if seen.insert((network.to_owned(), url.clone(), "basic", user.clone())) {
                found.push(basic);
            }
        }
        if path.exists() {
            common["auth_source"] = json!("cookiefile");
            common["credential_source"] = json!(if configured.is_some() {
                "bitcoin.conf"
            } else {
                "default"
            });
            common["cookiefile"] = json!(path.to_string_lossy());
            if seen.insert((
                network.to_owned(),
                url,
                "cookiefile",
                path.to_string_lossy().into_owned(),
            )) {
                found.push(common);
            }
        }
    }
    Ok(found)
}
fn rpc_url(default_port: u16, settings: &BTreeMap<String, String>) -> String {
    if let Some(url) = settings
        .get("rpcurl")
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
    {
        return url.clone();
    }
    let mut host = settings
        .get("rpcconnect")
        .or_else(|| settings.get("rpcbind"))
        .map(String::as_str)
        .unwrap_or("127.0.0.1")
        .split(',')
        .next()
        .unwrap_or("")
        .trim();
    if matches!(host, "" | "0.0.0.0" | "::" | "[::]") {
        host = "127.0.0.1";
    }
    let mut port = None;
    if let Some((address, suffix)) = host.rsplit_once(':') {
        if (host.matches(':').count() == 1 || address.ends_with(']'))
            && suffix.parse::<u16>().is_ok()
        {
            host = address;
            port = suffix.parse().ok();
        }
    }
    let port = settings
        .get("rpcport")
        .map(|s| s.parse::<u16>().unwrap_or(default_port))
        .or(port)
        .unwrap_or(default_port);
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.into()
    };
    format!("http://{host}:{port}")
}
pub(crate) fn credential_ref(config: &Value) -> String {
    let source = [
        "network",
        "url",
        "auth_source",
        "credential_source",
        "cookiefile",
        "username",
    ]
    .map(|key| config[key].as_str().unwrap_or(""))
    .join("|");
    let source = match config["credential_folder"].as_str() {
        Some(folder) => format!("{source}|{folder}"),
        None => source,
    };
    let digest: String = Sha256::digest(source.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("local-core:{}", &digest[..24])
}
