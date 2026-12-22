//! Wasabi Wallet on this computer (docs/reference/imports.md#wasabi-wallet).
//! Runs only under the explicit `ui.backends.wasabi.*` actions. It reads
//! Wasabi's own settings file for the local RPC address and login, asks the
//! running Wasabi for its wallet names, then for the history of the one wallet
//! the user picked, and for its public keys after a yes of their own. It opens no wallet file, writes nothing, connects to
//! loopback only, and never returns the login. A situation the user can
//! resolve is a `state`, not an error.
use super::*;
use kassiber_net::{Gate, HttpRequest};
use serde_json::json;
use std::io::Read;
use std::path::{Path, PathBuf};

const SETTINGS_LIMIT: u64 = 1024 * 1024;
const DEFAULT_ADDRESS: &str = "http://127.0.0.1:37128/";
/// The only methods this module sends; none of them opens, spends or changes
/// a wallet. `INFO` returns the accounts' public keys, so only [`keys`] sends it.
const STATUS: &str = "getstatus";
const WALLETS: &str = "listwallets";
const HISTORY: &str = "gethistory";
const COINS: &str = "listcoins";
const INFO: &str = "getwalletinfo";

/// Wasabi's data directory (`EnvironmentHelpers.GetDataDir`).
pub(crate) fn data_dir() -> Result<PathBuf> {
    #[cfg(windows)]
    let root = std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("WalletWasabi/Client"));
    #[cfg(not(windows))]
    let root = std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".walletwasabi/client"));
    root.ok_or_else(|| AppError::new("config_error", "Home directory unavailable"))
}

struct Login {
    url: String,
    basic: String,
}
enum Settings {
    Missing,
    /// Wasabi runs on another Bitcoin network than Kassiber imports from it.
    Network(String),
    Off,
    /// The RPC address is not on this computer.
    Address,
    On(Login),
}

/// A settings file, without a UTF-8 BOM; `None` when it does not exist.
fn read(path: &Path) -> Result<Option<String>> {
    let unreadable = || {
        AppError::new("validation", "Wasabi's settings could not be read")
            .with_hint("Check that Wasabi opens normally, then try again.")
    };
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(unreadable()),
    };
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return Err(unreadable());
    }
    let mut text = String::new();
    let read = file
        .take(SETTINGS_LIMIT + 1)
        .read_to_string(&mut text)
        .map_err(|_| unreadable())?;
    if read as u64 > SETTINGS_LIMIT {
        return Err(unreadable());
    }
    Ok(Some(text.trim_start_matches('\u{feff}').to_owned()))
}

/// Wasabi's settings under `root`. The `network` file (2.7 and later) names
/// the network whose settings apply; without it Wasabi runs on mainnet.
fn settings(root: &Path) -> Result<Settings> {
    if let Some(network) = read(&root.join("network"))? {
        let network = network.trim();
        if !network.is_empty() && !main_network(network) {
            return Ok(Settings::Network(shown(network)));
        }
    }
    let Some(text) = read(&root.join("Config.json"))? else {
        return Ok(Settings::Missing);
    };
    let config: Value = serde_json::from_str(&text).map_err(|_| {
        AppError::new("validation", "Wasabi's settings are not valid JSON")
            .with_hint("Check that Wasabi opens normally, then try again.")
    })?;
    if config["JsonRpcServerEnabled"] != json!(true) {
        return Ok(Settings::Off);
    }
    let Some(url) = address(&config["JsonRpcServerPrefixes"]) else {
        return Ok(Settings::Address);
    };
    let text = |key: &str| config[key].as_str().unwrap_or("").to_owned();
    let pair = format!("{}:{}", text("JsonRpcUser"), text("JsonRpcPassword"));
    Ok(Settings::On(Login {
        url,
        basic: format!("Basic {}", encode_base64(pair.as_bytes())),
    }))
}

/// The first plain-HTTP address on this computer, an IP literal before
/// `localhost`. Wasabi writes `+` or `*` for every interface, this one too.
fn address(prefixes: &Value) -> Option<String> {
    let Some(prefixes) = prefixes.as_array().filter(|list| !list.is_empty()) else {
        return Some(DEFAULT_ADDRESS.to_owned());
    };
    let mut local: Vec<String> = prefixes
        .iter()
        .filter_map(Value::as_str)
        .map(|prefix| {
            prefix
                .replacen("://+", "://127.0.0.1", 1)
                .replacen("://*", "://127.0.0.1", 1)
        })
        .filter(|url| url.starts_with("http://") && detection::loopback(url))
        .collect();
    local.sort_by_key(|url| url.contains("localhost"));
    local.into_iter().next()
}

fn main_network(name: &str) -> bool {
    ["main", "mainnet"].contains(&name.to_ascii_lowercase().as_str())
}

/// A short name from Wasabi, safe to show.
fn shown(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control())
        .take(40)
        .collect::<String>()
}

/// One wallet name as a single path segment.
fn segment(name: &str) -> String {
    let mut out = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// What Wasabi answered to one call.
enum Answer {
    Result(Value),
    /// A JSON-RPC error, by its message.
    Refused(String),
    /// Connected, but no answer in time.
    Busy,
    /// Nothing listens on the address.
    Closed,
    Login,
    /// Something answered, but not as Wasabi does.
    Unexpected,
}

struct Wasabi<'a> {
    gate: &'a Gate,
    version: &'a str,
    login: Login,
}
impl Wasabi<'_> {
    fn call(&self, method: &str, wallet: Option<&str>, seconds: u64) -> Result<Answer> {
        let backend = Backend::new(
            &json!({"name": "wasabi", "url": self.login.url, "timeout": seconds}),
            false,
        )?;
        let consent = Consent::explicit_trigger(backend.request());
        let deadline = Instant::now() + Duration::from_secs(seconds);
        let url = format!(
            "{}/{}",
            self.login.url.trim_end_matches('/'),
            wallet.map(segment).unwrap_or_default()
        );
        let body = json!({"jsonrpc": "2.0", "id": "kassiber", "method": method, "params": []});
        let request = HttpRequest::new("POST", &url)
            .and_then(|r| r.header("Authorization", &self.login.basic))
            .and_then(|r| r.header("Accept", "application/json"))
            .and_then(|r| r.header("Content-Type", "application/json"))
            .and_then(|r| r.header("User-Agent", &format!("Kassiber/{}", self.version)))
            .map_err(|e| e.app_error())?
            .body(body.to_string().into_bytes());
        let client = HttpClient::new(backend, self.gate.clone(), self.version);
        let response = match client.send(request, Some(&consent), deadline, RESPONSE_LIMIT) {
            Ok(response) => response,
            Err(error) if error.code == "network_error" => return Ok(Answer::Closed),
            Err(error) if error.code == "backend_timeout" => return Ok(Answer::Busy),
            Err(error) if error.code == "protocol_error" => return Ok(Answer::Unexpected),
            Err(error) => return Err(error),
        };
        if response.status == 401 {
            return Ok(Answer::Login);
        }
        let Some(mut reply) = (response.status == 200)
            .then(|| http::decode_json(&response.body).ok())
            .flatten()
            .filter(Value::is_object)
        else {
            return Ok(Answer::Unexpected);
        };
        Ok(match reply.get("error").filter(|error| !error.is_null()) {
            // The method, not the wallet, is unknown.
            Some(error) if error["code"] == json!(-32601) => Answer::Unexpected,
            Some(error) => Answer::Refused(error["message"].as_str().unwrap_or("").to_owned()),
            None => Answer::Result(reply["result"].take()),
        })
    }
}

fn state(name: &str) -> Value {
    json!({ "state": name })
}
/// The answers every call can give besides its result.
fn unavailable(answer: &Answer) -> Value {
    state(match answer {
        Answer::Closed => "not_running",
        Answer::Busy => "busy",
        Answer::Login => "login_refused",
        _ => "unexpected_answer",
    })
}

/// The same for a call that names a wallet.
fn refused(answer: &Answer) -> Value {
    match answer {
        Answer::Refused(message) if message.contains("no wallet loaded") => state("not_loaded"),
        Answer::Refused(message) if message.contains("not found") => state("not_found"),
        other => unavailable(other),
    }
}

enum Ready<'a> {
    Yes(Wasabi<'a>),
    No(Value),
}
fn ready<'a>(gate: &'a Gate, version: &'a str, root: &Path) -> Result<Ready<'a>> {
    Ok(match settings(root)? {
        Settings::Missing => Ready::No(state("not_installed")),
        Settings::Off => Ready::No(state("rpc_off")),
        Settings::Address => Ready::No(state("remote_address")),
        Settings::Network(name) => Ready::No(json!({"state": "other_network", "network": name})),
        Settings::On(login) => Ready::Yes(Wasabi {
            gate,
            version,
            login,
        }),
    })
}

/// `ui.backends.wasabi.find`: whether a Wasabi on this computer can be read,
/// and its wallet names.
pub(crate) fn find(gate: &Gate, version: &str, root: &Path) -> Result<Value> {
    let wasabi = match ready(gate, version, root)? {
        Ready::Yes(wasabi) => wasabi,
        Ready::No(state) => return Ok(state),
    };
    // The running Wasabi decides: a start option can override the file.
    match wasabi.call(STATUS, None, 5)? {
        Answer::Result(status) => {
            let network = status["network"].as_str().unwrap_or("");
            if !main_network(network) {
                return Ok(json!({"state": "other_network", "network": shown(network)}));
            }
        }
        other => return Ok(unavailable(&other)),
    }
    let wallets = match wasabi.call(WALLETS, None, 5)? {
        Answer::Result(Value::Array(wallets)) => wallets,
        Answer::Result(_) => return Ok(state("unexpected_answer")),
        other => return Ok(unavailable(&other)),
    };
    let names: Vec<&str> = wallets
        .iter()
        .filter_map(|wallet| wallet["walletName"].as_str())
        .filter(|name| !name.trim().is_empty())
        .collect();
    Ok(json!({"state": "ready", "wallets": names}))
}

/// `ui.backends.wasabi.history`: one wallet's history and coins, as Wasabi's
/// own responses the importer reads, with a summary for the user to check.
pub(crate) fn history(gate: &Gate, version: &str, root: &Path, args: &Value) -> Result<Value> {
    let name = wallet_name(args)?;
    let wasabi = match ready(gate, version, root)? {
        Ready::Yes(wasabi) => wasabi,
        Ready::No(state) => return Ok(state),
    };
    let status = match wasabi.call(STATUS, None, 5)? {
        Answer::Result(status) => status,
        other => return Ok(unavailable(&other)),
    };
    let network = status["network"].as_str().unwrap_or("");
    if !main_network(network) {
        return Ok(json!({"state": "other_network", "network": shown(network)}));
    }
    // Building the history of a large wallet takes Wasabi a while.
    let history = match wasabi.call(HISTORY, Some(name), 60)? {
        Answer::Result(history @ Value::Array(_)) => history,
        other => return Ok(refused(&other)),
    };
    let mut bundle = json!({ "gethistory": history });
    // Wasabi is still reading blocks, so recent transactions may be missing.
    let syncing = status["filtersLeft"].as_i64().is_some_and(|left| left > 0);
    // The history stands on its own. A coin list that failed or is not
    // complete yet is left out: coins missing from a list count as spent.
    let answer = (!syncing).then(|| wasabi.call(COINS, Some(name), 30));
    let coins = match answer {
        Some(Ok(Answer::Result(Value::Array(mut coins)))) => {
            for coin in &mut coins {
                if let Some(coin) = coin.as_object_mut() {
                    // The importer needs receive or change and the index, not the account.
                    if let Some(path) = coin.remove("keyPath") {
                        let path = path.as_str().unwrap_or_default();
                        let mut steps = path.rsplit('/');
                        if let (Some(index), Some(branch)) = (steps.next(), steps.next()) {
                            coin.insert("keyPath".into(), json!(format!("{branch}/{index}")));
                        }
                    }
                }
            }
            bundle["listcoins"] = Value::Array(coins);
            true
        }
        _ => false,
    };
    let rows = bundle["gethistory"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let times: Vec<i64> = rows.iter().filter_map(|r| r["datetime"].as_i64()).collect();
    let time = |seconds: Option<&i64>| seconds.map(|s| format_unix_time(*s));
    Ok(json!({
        "state": "ready",
        "wallet": name,
        "transactions": rows.len(),
        "coinjoins": rows.iter().filter(|r| r["islikelycoinjoin"] == json!(true)).count(),
        "unconfirmed": rows.iter().filter(|r| !mined(&r["height"])).count(),
        "first": time(times.iter().min()),
        "last": time(times.iter().max()),
        "syncing": syncing,
        "coins_unavailable": !coins,
        "bundle": bundle,
    }))
}

/// `ui.backends.wasabi.keys`: the public keys of one wallet's accounts, as
/// `{key, script_type}`. The caller stores them; they never reach a reply.
pub(crate) fn keys(gate: &Gate, version: &str, root: &Path, args: &Value) -> Result<Value> {
    let name = wallet_name(args)?;
    let wasabi = match ready(gate, version, root)? {
        Ready::Yes(wasabi) => wasabi,
        Ready::No(state) => return Ok(state),
    };
    let info = match wasabi.call(INFO, Some(name), 10)? {
        Answer::Result(info @ Value::Object(_)) => info,
        other => return Ok(refused(&other)),
    };
    let mut keys = vec![];
    for account in info["accounts"].as_array().into_iter().flatten() {
        let path = account["keyPath"].as_str().unwrap_or_default();
        let path = path.trim_start_matches("m/").replace(['h', 'H'], "'");
        // Mainnet accounts only. Silent payments and later kinds stay out.
        let script_type = match path.split_once("/0'/") {
            Some(("84'", _)) => "p2wpkh",
            Some(("86'", _)) => "p2tr",
            _ => continue,
        };
        if let Some(key) = account["publicKey"].as_str().filter(|key| !key.is_empty()) {
            keys.push(json!({"key": key, "script_type": script_type}));
        }
    }
    if keys.is_empty() {
        return Ok(state("unexpected_answer"));
    }
    Ok(json!({"state": "ready", "keys": keys}))
}

fn wallet_name(args: &Value) -> Result<&str> {
    args["wallet"]
        .as_str()
        .filter(|name| !name.trim().is_empty())
        .ok_or_else(|| AppError::new("validation", "Wasabi wallet name is required"))
}

/// Whether the importer takes `height` as a block: Wasabi's two highest
/// 32-bit heights mean mempool and unknown.
fn mined(height: &Value) -> bool {
    height
        .as_i64()
        .or_else(|| height.as_str()?.parse().ok())
        .is_some_and(|h| h > 0 && h < i64::from(i32::MAX - 1))
}

#[cfg(test)]
mod tests;
