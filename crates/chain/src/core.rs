use super::*;
use kassiber_net::{Gate, HttpRequest};
use serde_json::json;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

#[derive(Clone, Copy, PartialEq, Eq)]
struct CookieStamp {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

fn cookie_stamp(path: &std::path::Path) -> Option<CookieStamp> {
    let meta = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(CookieStamp {
            len: meta.len(),
            modified: meta.modified().ok(),
            dev: meta.dev(),
            ino: meta.ino(),
        })
    }
    #[cfg(not(unix))]
    {
        Some(CookieStamp {
            len: meta.len(),
            modified: meta.modified().ok(),
        })
    }
}

type CachedAuth = Option<(Option<(PathBuf, CookieStamp)>, String)>;

pub struct CoreClient {
    http: HttpClient,
    auth_cache: Mutex<CachedAuth>,
}
/// Core must explicitly report the end of IBD and matching, valid heights.
/// The caller checks the expected network and Bitcoin chain identity separately.
pub fn core_tip_ready(info: &Value) -> bool {
    info["initialblockdownload"] == false
        && info["blocks"].as_u64().is_some_and(|height| {
            (height > 0 || info["chain"] == "regtest") && info["headers"].as_u64() == Some(height)
        })
}

fn is_replay_safe(method: &str) -> bool {
    [
        "getblockchaininfo",
        "getnetworkinfo",
        "getindexinfo",
        "listwallets",
        "getbestblockhash",
        "getblockfilter",
        "getblockhash",
        "getblockheader",
        "getblock",
        "getrawtransaction",
        "decoderawtransaction",
        "gettransaction",
        "getaddressinfo",
        "getdescriptorinfo",
        "listtransactions",
        "listsinceblock",
        "listunspent",
        "getwalletinfo",
        "gettxout",
        // Network state for the user's explicit backend questions
        // (`ui.backends.query`); none of them reads or changes a wallet.
        "getmempoolinfo",
        "getmempoolentry",
        "estimatesmartfee",
        "getmininginfo",
    ]
    .contains(&method)
}

fn is_response_too_large(error: &AppError) -> bool {
    error.code == "protocol_error"
        && error.message == kassiber_net::Error::ResponseTooLarge.to_string()
}

fn is_rpc_item_error(error: &AppError) -> bool {
    error
        .details
        .as_ref()
        .and_then(|d| kassiber_envelope::get(d, "rpc_error_code"))
        .is_some()
}

fn parse_rpc_envelope(method: &str, http_status: u16, envelope: &Value) -> Result<Value> {
    if !envelope.is_object() {
        return Err(app(format!(
            "Bitcoin Core RPC {method} returned an unexpected payload"
        )));
    }
    if let Some(error) = envelope.get("error").filter(|e| truthy(e)) {
        let code = error.get("code").and_then(Value::as_i64).ok_or_else(|| {
            app(format!(
                "Bitcoin Core RPC {method} returned an invalid error"
            ))
        })?;
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase();
        let rescan = (!matches!(http_status, 400 | 404 | 500)
            && error.get("category").and_then(Value::as_str) == Some("rescan failed"))
            || (message.contains("rescan")
                && (message.contains("fail") || message.contains("prun")));
        return Err(app(format!(
            "Bitcoin Core RPC {method} failed ({code}){}",
            if rescan { ": rescan failed" } else { "" }
        ))
        .with_details(details(json!({"rpc_method":method,"rpc_error_code":code}))));
    }
    Ok(envelope.get("result").cloned().unwrap_or(Value::Null))
}

impl CoreClient {
    pub fn new(backend: Backend, gate: Gate, version: &str) -> Self {
        Self {
            http: HttpClient::new(backend, gate, version),
            auth_cache: Mutex::new(None),
        }
    }
    pub fn backend(&self) -> &Backend {
        &self.http.backend
    }
    /// Observation-only RPC. Spending, signing, broadcast and unrestricted node
    /// administration are deliberately absent from this port's public API.
    /// The watch-only wallet a sync observes through is the one exception:
    /// `loadwallet`, a `createwallet` with private keys disabled, and imports
    /// of public descriptors or watch-only addresses (`watch_only_admin`).
    pub fn call(
        &self,
        method: &str,
        params: Option<&Value>,
        wallet: Option<&str>,
        consent: Option<&Consent>,
        deadline: Instant,
    ) -> Result<Value> {
        self.call_checked(method, params, wallet, consent, deadline, &|| Ok(()))
    }

    pub fn call_checked(
        &self,
        method: &str,
        params: Option<&Value>,
        wallet: Option<&str>,
        consent: Option<&Consent>,
        deadline: Instant,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<Value> {
        let replay_safe = is_replay_safe(method);
        if !replay_safe && method != "scantxoutset" && !watch_only_admin(method, params)? {
            return Err(AppError::new(
                "validation",
                "Unsupported watch-only Bitcoin Core RPC method",
            ));
        }
        let backend = &self.http.backend;
        check()?;
        // Gate first: missing/offline consent cannot even cause credential reads.
        self.http
            .gate
            .authorize(backend.request.clone(), consent.cloned())
            .map_err(|e| e.app_error())?;
        let url = wallet
            .filter(|w| !w.is_empty())
            .map(|w| config::append_path(&backend.url, &format!("wallet/{}", segment(w))))
            .transpose()?
            .unwrap_or_else(|| backend.url.clone());
        let id = format!("kassiber-{method}");
        let payload = json!({"jsonrpc":"1.0", "id":id, "method":method, "params":params.unwrap_or(&json!([]))});
        let payload_bytes = payload.to_string().into_bytes();
        let auth = self.cached_auth()?;
        let response = self.http.retry_checked(
            &url,
            consent,
            deadline,
            http::StatusPolicy::Core,
            || {
                HttpRequest::new("POST", &url)
                    .and_then(|r| r.header("Accept", "application/json"))
                    .and_then(|r| r.header("Content-Type", "application/json"))
                    .and_then(|r| {
                        r.header("User-Agent", &format!("kassiber/{}", self.http.version))
                    })
                    .and_then(|r| r.header("Authorization", &auth))
                    .map(|r| {
                        let request = r.body(payload_bytes.clone());
                        if replay_safe {
                            request.retry_read_only_rpc()
                        } else {
                            request
                        }
                    })
                    .map_err(|e| e.app_error())
            },
            if method == "listsinceblock" {
                CORE_HISTORY_LIMIT
            } else {
                RESPONSE_LIMIT
            },
            check,
        )?;
        let envelope = if matches!(response.status, 400 | 404 | 500) {
            let value = serde_json::from_slice::<Value>(&response.body).ok();
            let valid = response.body.len() <= 65_536
                && value.as_ref().is_some_and(|v| {
                    v.is_object()
                        && v.get("id") == Some(&json!(id))
                        && v.get("result").is_none_or(Value::is_null)
                        && v.get("error").is_some_and(|e| {
                            e.is_object() && e.get("code").is_some_and(|c| c.as_i64().is_some())
                        })
                });
            if !valid {
                return Err(app("Bitcoin Core returned an invalid RPC error response")
                    .with_details(details(json!({"http_status":response.status}))));
            }
            value.unwrap()
        } else {
            http::decode_json(&response.body)?
        };
        parse_rpc_envelope(method, response.status, &envelope)
    }

    /// Batched read-only JSON-RPC 2.0 requests for Bitcoin Core.
    ///
    /// Only replay-safe read methods are allowed; transport/gate/cancellation
    /// failures abort the whole batch, while per-item JSON-RPC errors (such as
    /// `-5` for a missing transaction) are returned per slot so callers can
    /// handle them identically to sequential `call_checked`.
    pub fn batch_call_checked(
        &self,
        requests: &[(&str, Value)],
        wallet: Option<&str>,
        consent: Option<&Consent>,
        deadline: Instant,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<Vec<Result<Value>>> {
        if requests.is_empty() {
            return Ok(vec![]);
        }
        for (method, _) in requests {
            if !is_replay_safe(method) {
                return Err(AppError::new(
                    "validation",
                    "Unsupported watch-only Bitcoin Core RPC method",
                ));
            }
        }
        let backend = &self.http.backend;
        check()?;
        self.http
            .gate
            .authorize(backend.request.clone(), consent.cloned())
            .map_err(|e| e.app_error())?;
        if requests.len() == 1 || kassiber_net::is_taped() {
            let mut out = Vec::with_capacity(requests.len());
            for (method, params) in requests {
                match self.call_checked(method, Some(params), wallet, consent, deadline, check) {
                    Ok(value) => out.push(Ok(value)),
                    Err(err) if is_rpc_item_error(&err) => out.push(Err(err)),
                    Err(err) => return Err(err),
                }
            }
            return Ok(out);
        }
        let url = wallet
            .filter(|w| !w.is_empty())
            .map(|w| config::append_path(&backend.url, &format!("wallet/{}", segment(w))))
            .transpose()?
            .unwrap_or_else(|| backend.url.clone());
        let auth = self.cached_auth()?;
        let chunk_size = backend.batch_size().clamp(1, 100);
        let mut results = Vec::with_capacity(requests.len());
        for chunk in requests.chunks(chunk_size) {
            self.batch_chunk_with_cap(
                chunk,
                wallet,
                &url,
                &auth,
                consent,
                deadline,
                CORE_HISTORY_LIMIT,
                check,
                &mut results,
            )?;
        }
        Ok(results)
    }

    #[cfg(test)]
    pub(crate) fn batch_call_checked_with_cap(
        &self,
        requests: &[(&str, Value)],
        wallet: Option<&str>,
        consent: Option<&Consent>,
        deadline: Instant,
        cap: usize,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<Vec<Result<Value>>> {
        let backend = &self.http.backend;
        let url = wallet
            .filter(|w| !w.is_empty())
            .map(|w| config::append_path(&backend.url, &format!("wallet/{}", segment(w))))
            .transpose()?
            .unwrap_or_else(|| backend.url.clone());
        let auth = self.cached_auth()?;
        let mut results = Vec::with_capacity(requests.len());
        self.batch_chunk_with_cap(
            requests,
            wallet,
            &url,
            &auth,
            consent,
            deadline,
            cap,
            check,
            &mut results,
        )?;
        Ok(results)
    }

    #[allow(clippy::too_many_arguments)]
    fn batch_chunk_with_cap(
        &self,
        chunk: &[(&str, Value)],
        wallet: Option<&str>,
        url: &str,
        auth: &str,
        consent: Option<&Consent>,
        deadline: Instant,
        cap: usize,
        check: &dyn Fn() -> Result<()>,
        results: &mut Vec<Result<Value>>,
    ) -> Result<()> {
        if chunk.len() == 1 {
            let (method, params) = &chunk[0];
            match self.call_checked(method, Some(params), wallet, consent, deadline, check) {
                Ok(value) => {
                    results.push(Ok(value));
                    return Ok(());
                }
                Err(err) if is_rpc_item_error(&err) => {
                    results.push(Err(err));
                    return Ok(());
                }
                Err(err) => return Err(err),
            }
        }
        check()?;
        let payload: Vec<Value> = chunk
            .iter()
            .enumerate()
            .map(|(idx, (method, params))| {
                json!({
                    "jsonrpc": "2.0",
                    "id": idx,
                    "method": method,
                    "params": params,
                })
            })
            .collect();
        let payload_bytes = serde_json::to_vec(&payload)
            .map_err(|_| app("Bitcoin Core batch request could not be encoded"))?;
        let response = match self.http.retry_checked(
            url,
            consent,
            deadline,
            http::StatusPolicy::Core,
            || {
                HttpRequest::new("POST", url)
                    .and_then(|r| r.header("Accept", "application/json"))
                    .and_then(|r| r.header("Content-Type", "application/json"))
                    .and_then(|r| {
                        r.header("User-Agent", &format!("kassiber/{}", self.http.version))
                    })
                    .and_then(|r| r.header("Authorization", auth))
                    .map(|r| r.body(payload_bytes.clone()).retry_read_only_rpc())
                    .map_err(|e| e.app_error())
            },
            cap,
            check,
        ) {
            Ok(response) => response,
            Err(error) if is_response_too_large(&error) && chunk.len() > 1 => {
                let mid = chunk.len() / 2;
                let (left, right) = chunk.split_at(mid);
                self.batch_chunk_with_cap(
                    left, wallet, url, auth, consent, deadline, cap, check, results,
                )?;
                self.batch_chunk_with_cap(
                    right, wallet, url, auth, consent, deadline, cap, check, results,
                )?;
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        let decoded = http::decode_json(&response.body)?;
        let Some(items) = decoded.as_array() else {
            return Err(app("Bitcoin Core batch RPC returned an unexpected payload"));
        };
        if items.len() != chunk.len() {
            return Err(app(
                "Bitcoin Core batch RPC returned an unexpected response count",
            ));
        }
        let mut ordered: Vec<Option<Result<Value>>> = (0..chunk.len()).map(|_| None).collect();
        for item in items {
            let Some(idx) = item
                .get("id")
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
                .filter(|&i| i < chunk.len())
            else {
                return Err(app(
                    "Bitcoin Core batch RPC returned an invalid response id",
                ));
            };
            if ordered[idx].is_some() {
                return Err(app(
                    "Bitcoin Core batch RPC returned a duplicate response id",
                ));
            }
            let (method, _) = chunk[idx];
            ordered[idx] = Some(parse_rpc_envelope(method, response.status, item));
        }
        for slot in ordered {
            results.push(slot.ok_or_else(|| app("Bitcoin Core batch RPC omitted a response"))?);
        }
        Ok(())
    }

    fn cached_auth(&self) -> Result<String> {
        let backend = &self.http.backend;
        if let Some(raw_path) = config::value(&backend.config, &["cookiefile", "cookie_file"]) {
            let path = if let Some(tail) = raw_path.strip_prefix("~/") {
                std::path::PathBuf::from(
                    std::env::var_os("HOME").ok_or_else(|| app("Home directory unavailable"))?,
                )
                .join(tail)
            } else {
                raw_path.into()
            };
            if detection::managed_cookie(&backend.config, &path)? {
                // Check before even a cached credential can be used. A book
                // stays readable when its node's removable drive is absent.
                let root = path
                    .ancestors()
                    .nth(2)
                    .ok_or_else(|| app("Missing managed node root"))?;
                let storage = kassiber_paths::core_storage::Storage::read(root)
                    .map_err(|_| app("Cannot read the managed Bitcoin Core storage settings"))?;
                if storage
                    .and_then(|s| s.volume)
                    .is_some_and(|v| !v.connected())
                {
                    return Err(AppError::new("bitcoinrpc_drive_missing", "Bitcoin Core data drive is unavailable")
                        .with_hint("Reconnect the original drive, then start Core in Settings → Bitcoin and retry sync.").retryable(true));
                }
            }
            let stamp = cookie_stamp(&path);
            if let Some(stamp) = stamp {
                let guard = self.auth_cache.lock().unwrap_or_else(|e| e.into_inner());
                if let Some((Some((cached_path, cached_stamp)), header)) = guard.as_ref() {
                    if *cached_path == path && *cached_stamp == stamp {
                        return Ok(header.clone());
                    }
                }
            }
            let header = bitcoin_core_cookie_auth(&path)?;
            if let Some(stamp) = stamp {
                *self.auth_cache.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some((Some((path, stamp)), header.clone()));
            }
            Ok(header)
        } else {
            {
                let guard = self.auth_cache.lock().unwrap_or_else(|e| e.into_inner());
                if let Some((None, header)) = guard.as_ref() {
                    return Ok(header.clone());
                }
            }
            let header = basic_auth(backend)?;
            *self.auth_cache.lock().unwrap_or_else(|e| e.into_inner()) =
                Some((None, header.clone()));
            Ok(header)
        }
    }
}
/// Whether `method` is one of the watch-only wallet administration calls a
/// sync makes; anything else of that kind (a wallet with private keys, an
/// import carrying key material) is refused.
fn watch_only_admin(method: &str, params: Option<&Value>) -> Result<bool> {
    let refuse = || {
        AppError::new(
            "validation",
            "Bitcoin Core wallet administration is limited to watch-only wallets",
        )
    };
    let params = params.and_then(Value::as_array);
    let private = |text: &str| private_key_text(text);
    match method {
        "loadwallet" => Ok(true),
        "createwallet" => {
            // `[name, disable_private_keys, ...]`.
            if params.and_then(|p| p.get(1)) != Some(&Value::Bool(true)) {
                return Err(refuse());
            }
            Ok(true)
        }
        "importdescriptors" => {
            let requests = params
                .and_then(|p| p.first())
                .and_then(Value::as_array)
                .ok_or_else(refuse)?;
            for request in requests {
                let desc = request["desc"].as_str().ok_or_else(refuse)?;
                if private(desc) {
                    return Err(refuse());
                }
            }
            Ok(true)
        }
        "importmulti" => {
            let requests = params
                .and_then(|p| p.first())
                .and_then(Value::as_array)
                .ok_or_else(refuse)?;
            for request in requests {
                if request["watchonly"] != Value::Bool(true)
                    || request.get("keys").is_some()
                    || request.get("redeemscript").is_some()
                {
                    return Err(refuse());
                }
            }
            Ok(true)
        }
        _ => Ok(false),
    }
}
/// A base58 word shaped like an extended private key (`xprv`, `tprv` and
/// their SLIP-132 forms) or a WIF key (51 or 52 characters starting 5, K,
/// L, 9 or c).
fn private_key_text(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| {
            let base58 = word
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() && !b"0OIl".contains(&b));
            let extended = word.len() == 111 && word.get(1..4) == Some("prv");
            let wif = matches!(word.len(), 51 | 52)
                && matches!(word.as_bytes()[0], b'5' | b'K' | b'L' | b'9' | b'c');
            base58 && (extended || wif)
        })
}

/// Read only Core's first line. Basic auth encodes the whole user:password
/// pair, including any further colons in the password.
pub fn bitcoin_core_cookie_auth(path: &std::path::Path) -> Result<String> {
    let mut line = String::new();
    std::fs::File::open(path)
        .and_then(|f| BufReader::new(f.take(65537)).read_line(&mut line))
        .map_err(|_| {
            AppError::new(
                "bitcoinrpc_cookie",
                "Could not read Bitcoin Core cookie file",
            )
        })?;
    if line.len() > 65536 {
        return Err(AppError::new(
            "bitcoinrpc_cookie",
            "Bitcoin Core cookie file is too large",
        ));
    }
    let token = line.trim();
    if !matches!(token.split_once(':'), Some((user, password)) if !user.is_empty() && !password.is_empty())
    {
        return Err(AppError::new(
            "bitcoinrpc_cookie",
            "Invalid Bitcoin Core cookie file",
        ));
    }
    Ok(format!("Basic {}", encode_base64(token.as_bytes())))
}

fn basic_auth(backend: &Backend) -> Result<String> {
    let user = config::value(&backend.config, &["username", "rpcuser", "rpc_user"])
        .filter(|s| !s.is_empty());
    let password = config::value(
        &backend.config,
        &["password", "rpcpassword", "rpc_password"],
    );
    let (Some(user), Some(password)) = (user, password) else {
        return Err(app(format!(
            "Bitcoin Core backend '{}' needs an RPC login. For a local node, select the .cookie file in the Bitcoin Core data folder. Otherwise enter the RPC username and password.",
            backend.name
        )));
    };
    Ok(format!(
        "Basic {}",
        encode_base64(format!("{user}:{password}").as_bytes())
    ))
}
fn segment(raw: &str) -> String {
    let mut result = String::new();
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            result.push(byte as char);
        } else {
            result.push_str(&format!("%{byte:02X}"));
        }
    }
    result
}
