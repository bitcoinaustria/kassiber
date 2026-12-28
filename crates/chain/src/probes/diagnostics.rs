//! Project only the known, typed fields. Neither wallet names nor arbitrary
//! index names and server error text belong in connection diagnostics.
use super::*;

fn failure(error: &AppError) -> &'static str {
    let code = |key| match kassiber_envelope::get(error.details.as_ref()?, key)? {
        kassiber_pyjson::Value::Int(code) => i64::try_from(code.clone()).ok(),
        _ => None,
    };
    if code("http_status") == Some(403) {
        "permission_denied"
    } else if code("rpc_error_code") == Some(-32601) {
        "unavailable"
    } else {
        "unknown"
    }
}

pub(super) fn wallet_rpc(reply: Result<Value>) -> Value {
    match reply {
        Ok(Value::Array(wallets)) if wallets.iter().all(Value::is_string) => {
            json!({"available":true, "state":"available", "loaded_wallet_count":wallets.len()})
        }
        Ok(_) => json!({"available":false, "state":"unknown"}),
        Err(e) => json!({"available":false, "state":failure(&e),
            "error":{"code":e.code, "message":"Could not check Bitcoin Core wallet support.",
                     "hint":"Kassiber needs Bitcoin Core wallet RPC support to create a watch-only descriptor wallet."}}),
    }
}

pub(super) fn block_filters(reply: Result<Value>) -> Value {
    match reply {
        Ok(v) if v["filter"].as_str().is_some_and(|s| !s.is_empty()) => {
            json!({"available":true, "state":"available"})
        }
        Ok(_) => json!({"available":false, "state":"unknown"}),
        Err(e) => json!({"available":false, "state":failure(&e),
            "error":{"code":e.code, "message":"Could not read the latest block filter.", "hint":null}}),
    }
}

pub(super) fn indexes(reply: Result<Value>, version: Option<u64>, filter_read: bool) -> Value {
    // getindexinfo lists enabled indexes. Only a successful listing on a
    // supporting version can establish that a specific index is off.
    let index = |name: &str, since: u64, proven_enabled: bool| {
        let mut height = None;
        let state = match &reply {
            Err(error) => failure(error),
            Ok(Value::Object(map)) => match map.get(name) {
                Some(info) => {
                    height = info["best_block_height"].as_u64();
                    match info["synced"].as_bool() {
                        Some(true) => "synced",
                        Some(false) => "building",
                        None => "unknown",
                    }
                }
                None if proven_enabled
                    || map.values().any(|entry| !entry["synced"].is_boolean()) =>
                {
                    "unknown"
                }
                None => match version {
                    Some(v) if v >= since => "disabled",
                    Some(v) if v > 0 => "unavailable",
                    _ => "unknown",
                },
            },
            Ok(_) => "unknown",
        };
        json!({"state":state, "best_block_height":height})
    };
    json!({
        "blockfilterindex":index("basic block filter index", 210000, filter_read),
        "txindex":index("txindex", 210000, false),
        "txospenderindex":index("txospenderindex", 310000, false),
    })
}
