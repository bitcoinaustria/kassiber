//! Watch-only protocol clients. Construction is inert; every operation requires
//! current consent and a caller-supplied monotonic overall deadline. Wallet
//! scanning, persistence and ownership decisions belong to the next slice.
pub mod btcpay;
pub mod certificates;
mod config;
mod core;
mod detection;
mod electrum;
pub mod genesis;
mod http;
pub mod lightning;
pub mod probes;
pub mod shipped_certificates;
pub mod split;
mod time;
mod wasabi;

pub use config::{backend_certificate_trust, Backend};
pub use core::{bitcoin_core_cookie_auth, core_tip_ready, CoreClient};
pub use electrum::{header_fingerprint as electrum_header_fingerprint, ElectrumClient};
pub use http::{
    credential_forms, encode_base64, utf8_error, withhold_credentials, ExchangeProgress, HttpClient,
};
use kassiber_envelope::AppError;
pub use kassiber_net::Consent;
use serde_json::Value;
use std::time::{Duration, Instant};

// Pure timestamp helpers shared with compatibility-history cache policy.
pub use time::{epoch as format_unix_time, parse as parse_iso_time};

pub type Result<T> = std::result::Result<T, AppError>;
pub const RESPONSE_LIMIT: usize = 16 * 1024 * 1024;
pub const CORE_HISTORY_LIMIT: usize = 64 * 1024 * 1024;

fn app(message: impl Into<String>) -> AppError {
    AppError::new("app_error", message)
}
fn details(value: Value) -> kassiber_pyjson::Value {
    kassiber_pytext::loads(&value.to_string()).expect("serialized JSON")
}
fn remaining(deadline: Instant) -> Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or_else(|| kassiber_net::Error::InvalidTimeout.app_error())
}
fn io_error(error: std::io::Error) -> AppError {
    kassiber_net::Error::from(error).app_error()
}
fn redacted(text: &str) -> String {
    use kassiber_envelope::redaction::{redact_operational_text, redact_secret_text};
    redact_operational_text(&redact_secret_text(text))
}
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i != 0
            } else if let Some(u) = n.as_u64() {
                u != 0
            } else if let Some(f) = n.as_f64() {
                f != 0.0
            } else {
                true
            }
        }
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}

#[cfg(test)]
mod tests;
