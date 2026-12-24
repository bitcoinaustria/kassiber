//! Coinbase App signs each read with a short-lived ES256 token. The key
//! material stays local. A retry gets a new nonce, even in the same second.
//! https://docs.cdp.coinbase.com/coinbase-app/authentication-authorization/api-key-authentication
use super::*;
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use p256::{
    ecdsa::{signature::Signer, Signature, SigningKey},
    pkcs8::DecodePrivateKey,
    SecretKey,
};
use zeroize::Zeroizing;

pub(super) enum Auth {
    Cdp(SigningKey),
    /// Only for an explicitly configured compatible service. Coinbase
    /// retired these keys in 2025.
    Legacy,
}

fn invalid() -> AppError {
    AppError::new("config_error", "Coinbase requires a CDP ECDSA API key")
        .with_hint("Create a View-only ECDSA key in Coinbase Developer Platform. Paste its full name (organizations/…/apiKeys/…) and the complete PEM private key.")
        .with_details(dict([("reason", s("coinbase_cdp_key"))]))
}

impl Auth {
    pub(super) fn new(base: &str, name: &str, secret: &str) -> Result<Self, AppError> {
        let url = HttpUrl::parse(base)
            .map_err(|_| AppError::new("config_error", "Invalid Coinbase API URL"))?;
        let host = url.host_str().unwrap_or("").trim_end_matches('.');
        if host != "coinbase.com"
            && !host.ends_with(".coinbase.com")
            && !name.contains('/')
            && !secret.contains("-----")
            && !secret.starts_with('{')
        {
            return Ok(Self::Legacy);
        }
        let mut parts = name.split('/');
        let valid_id = |s: &str| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        };
        if parts.next() != Some("organizations")
            || !parts.next().is_some_and(valid_id)
            || parts.next() != Some("apiKeys")
            || !parts.next().is_some_and(valid_id)
            || parts.next().is_some()
        {
            return Err(invalid());
        }
        Ok(Self::Cdp(private_key(secret)?.into()))
    }

    pub(super) fn headers(
        &self,
        client: &Client<'_>,
        url: &str,
        path: &str,
    ) -> Result<Vec<(&'static str, String)>, AppError> {
        let now = now()?.as_secs();
        let mut headers = vec![("Accept", "application/json".to_owned())];
        match self {
            Self::Cdp(key) => {
                let uri = HttpUrl::parse(url).map_err(|_| invalid())?;
                let host = uri.host().ok_or_else(invalid)?;
                let port = uri.port().map(|n| format!(":{n}")).unwrap_or_default();
                // Coinbase binds the JWT to the method, authority and path.
                // Query parameters are sent on the request only.
                let uri = format!("GET {host}{port}{}", uri.path());
                let token = jwt(key, client.key, now, &uri)?;
                headers.push(("Authorization", format!("Bearer {token}")));
            }
            Self::Legacy => {
                let signature = hmac_sha256_hex(
                    client.secret.as_bytes(),
                    format!("{now}GET{path}").as_bytes(),
                );
                headers.extend([
                    ("CB-VERSION", "2017-11-27".to_owned()),
                    ("CB-ACCESS-KEY", client.key.to_owned()),
                    ("CB-ACCESS-SIGN", signature),
                    ("CB-ACCESS-TIMESTAMP", now.to_string()),
                ]);
            }
        }
        Ok(headers)
    }
}

/// A PEM copied from the portal, the escaped newlines of its JSON export
/// or a paste flattened by a single-line password field. The library checks
/// the decoded SEC1 or PKCS#8 key. Never quote a parse error or the input.
fn private_key(secret: &str) -> Result<SecretKey, AppError> {
    let escaped = Zeroizing::new(secret.replace("\\n", "\n"));
    let pem = escaped.trim();
    let (body, sec1) = if let Some(body) = pem
        .strip_prefix("-----BEGIN EC PRIVATE KEY-----")
        .and_then(|v| v.strip_suffix("-----END EC PRIVATE KEY-----"))
    {
        (body, true)
    } else if let Some(body) = pem
        .strip_prefix("-----BEGIN PRIVATE KEY-----")
        .and_then(|v| v.strip_suffix("-----END PRIVATE KEY-----"))
    {
        (body, false)
    } else {
        return Err(invalid());
    };
    let encoded = Zeroizing::new(
        body.chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect::<String>(),
    );
    let der = Zeroizing::new(STANDARD.decode(encoded.as_bytes()).map_err(|_| invalid())?);
    if sec1 {
        SecretKey::from_sec1_der(&der).map_err(|_| invalid())
    } else {
        SecretKey::from_pkcs8_der(&der).map_err(|_| invalid())
    }
}

fn jwt(key: &SigningKey, name: &str, now: u64, uri: &str) -> Result<String, AppError> {
    let mut random = [0u8; 32];
    getrandom::fill(&mut random).map_err(|_| {
        AppError::new(
            "internal_error",
            "Could not generate the Coinbase request nonce",
        )
    })?;
    let nonce: String = random.iter().map(|b| format!("{b:02x}")).collect();
    let header = json!({"alg":"ES256", "typ":"JWT", "kid":name, "nonce":nonce});
    let claims = json!({"sub":name, "iss":"cdp", "nbf":now, "exp":now + 120, "uri":uri});
    let encode = |v: Json| URL_SAFE_NO_PAD.encode(v.to_string());
    let unsigned = format!("{}.{}", encode(header), encode(claims));
    let signature: Signature = key.try_sign(unsigned.as_bytes()).map_err(|_| invalid())?;
    Ok(format!(
        "{unsigned}.{}",
        URL_SAFE_NO_PAD.encode(signature.to_bytes())
    ))
}
