//! Test the actual HTTP request against a separate verifier. Only the
//! synthetic test key below can authenticate with this loopback service.
use super::*;
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use kassiber_net::test_support::{FakeService, Reply};
use p256::{
    ecdsa::{signature::Verifier, Signature, VerifyingKey},
    pkcs8::EncodePrivateKey,
    SecretKey,
};
use std::sync::atomic::AtomicUsize;

const NAME: &str = "organizations/test-org/apiKeys/test-key";

fn synthetic() -> SecretKey {
    SecretKey::from_slice(&[7; 32]).unwrap()
}

fn pem() -> String {
    let encoded = STANDARD.encode(synthetic().to_sec1_der().unwrap().as_slice());
    format!(
        "-----BEGIN EC PRIVATE KEY-----\n{}\n{}\n-----END EC PRIVATE KEY-----\n",
        &encoded[..64],
        &encoded[64..]
    )
}

fn configured(url: &str) -> Json {
    json!({"name":"fixture","kind":"coinbase","url":url,"token":NAME,"auth_header":pem(),"timeout":5})
}

#[test]
fn coinbase_cdp_signs_each_page_and_retry_without_sending_the_pem() {
    let start = now().unwrap().as_secs();
    let ordinal = AtomicUsize::new(0);
    let server = FakeService::start(move |request| {
        let n = ordinal.fetch_add(1, Ordering::SeqCst);
        match n {
            0 => Reply::json(503, "{}"),
            1 => {
                let next = format!("http://{}/v2/accounts?starting_after=abc", request.header("Host").unwrap());
                Reply::json(200, &json!({"data":[{"id":"abc","currency":{"code":"BTC","type":"crypto"}}],"pagination":{"next_uri":next}}).to_string())
            }
            2 => Reply::json(200, r#"{"data":[],"pagination":{"next_uri":null}}"#),
            3 => Reply::json(200, r#"{"errors":[{"id":"rate_limit_exceeded"}]}"#),
            4 => Reply::json(200, r#"{"data":[{"id":"deposit","type":"receive","created_at":"2024-01-03T03:04:05Z","status":"completed","amount":{"amount":"0.001","currency":"BTC"}}],"pagination":{"next_uri":null}}"#),
            _ => Reply::json(400, "{}"),
        }
    }).unwrap();
    let outcome = run(
        &configured(&server.origin()),
        "coinbase",
        "",
        true,
        online(),
    );
    let result = outcome.result.unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(1));
    assert_eq!(
        server.paths(),
        [
            "GET /v2/accounts",
            "GET /v2/accounts",
            "GET /v2/accounts?starting_after=abc",
            "GET /v2/accounts/abc/transactions",
            "GET /v2/accounts/abc/transactions",
        ]
    );
    let public = VerifyingKey::from(synthetic().public_key());
    let mut nonces = BTreeSet::new();
    for request in server.requests() {
        assert!(request.body.is_empty());
        assert!(request.header("CB-ACCESS-KEY").is_none());
        assert!(request.header("CB-ACCESS-SIGN").is_none());
        assert!(!format!("{:?}", request.headers).contains("PRIVATE KEY"));
        let token = request
            .header("Authorization")
            .unwrap()
            .strip_prefix("Bearer ")
            .unwrap();
        let (signed, sig) = token.rsplit_once('.').unwrap();
        let (header, claims) = signed.split_once('.').unwrap();
        let decode = |part| URL_SAFE_NO_PAD.decode(part).unwrap();
        let header: Json = serde_json::from_slice(&decode(header)).unwrap();
        let claims: Json = serde_json::from_slice(&decode(claims)).unwrap();
        let signature = Signature::from_slice(&decode(sig)).unwrap();
        public.verify(signed.as_bytes(), &signature).unwrap();
        assert_eq!(header["kid"], NAME);
        assert_eq!(header["alg"], "ES256");
        let nonce = header["nonce"].as_str().unwrap();
        assert!(nonce.len() == 64 && nonce.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(nonces.insert(nonce.to_owned()));
        assert_eq!(claims["sub"], NAME);
        assert_eq!(claims["iss"], "cdp");
        let nbf = claims["nbf"].as_u64().unwrap();
        assert!((start..=now().unwrap().as_secs()).contains(&nbf));
        assert_eq!(claims["exp"].as_u64(), Some(nbf + 120));
        let path = request.target.split('?').next().unwrap();
        assert_eq!(
            claims["uri"],
            format!("GET 127.0.0.1:{}{path}", server.port())
        );
        assert!(!format!("{result:?}").contains(token));
    }
}

#[test]
fn coinbase_cdp_validates_the_pasted_name_and_key_locally() {
    let base = "https://api.coinbase.com";
    let pkcs8 = STANDARD.encode(synthetic().to_pkcs8_der().unwrap().as_bytes());
    for key in [
        pem(),
        pem().replace('\n', "\\n"),
        pem().replace('\n', ""),
        pem().replace('\n', "\r\n"),
        format!("-----BEGIN PRIVATE KEY-----\n{pkcs8}\n-----END PRIVATE KEY-----"),
    ] {
        desktop::validate_key("coinbase", base, NAME, &key).unwrap();
    }
    for (name, secret) in [
        ("legacy-name", "legacy-secret"),
        ("wrong-name", &pem()),
        (NAME, "not-a-pem"),
        ("organizations//apiKeys/abc", &pem()),
        ("organizations/org/apiKeys/key/other", &pem()),
        (
            NAME,
            "-----BEGIN EC PRIVATE KEY-----\nZmFrZQ==\n-----END EC PRIVATE KEY-----",
        ),
    ] {
        let error = desktop::validate_key("coinbase", base, name, secret).unwrap_err();
        assert_eq!(error.code, "config_error");
        assert_eq!(
            at(error.details.as_ref().unwrap(), "reason"),
            &s("coinbase_cdp_key")
        );
        assert!(!format!("{error:?}").contains(secret));
    }
    let server = FakeService::start(|_| Reply::json(200, "{}")).unwrap();
    let mut config = configured(&server.origin());
    config["auth_header"] = json!("invalid-cdp-secret");
    let outcome = run(&config, "coinbase", "", true, online());
    assert_eq!(outcome.result.unwrap_err().code, "config_error");
    assert_eq!(
        run(
            &configured(&server.origin()),
            "coinbase",
            "",
            false,
            online()
        )
        .result
        .unwrap_err()
        .code,
        "interaction_required"
    );
    assert!(server.paths().is_empty());
}

#[test]
fn coinbase_cdp_refuses_a_payment_echoing_a_token_from_an_earlier_attempt() {
    let first = std::sync::Mutex::new(String::new());
    let index = AtomicUsize::new(0);
    let server = FakeService::start(move |request| {
        let mut token = first.lock().unwrap();
        match index.fetch_add(1, Ordering::SeqCst) {
            0 => {
                *token = request.header("Authorization").unwrap().strip_prefix("Bearer ").unwrap().to_owned();
                Reply::json(503, "{}")
            }
            1 => Reply::json(200, r#"{"data":[{"id":"abc","currency":{"code":"BTC","type":"crypto"}}],"pagination":{"next_uri":null}}"#),
            2 => Reply::json(200, &json!({
                "data":[{"id":"deposit","type":"receive","created_at":"2024-01-03T03:04:05Z",
                         "status":"completed","amount":{"amount":"0.001","currency":"BTC"},
                         "description":format!("old request {}", token.as_str())}],
                "pagination":{"next_uri":null}
            }).to_string()),
            _ => Reply::json(400, "{}"),
        }
    }).unwrap();
    let outcome = run(
        &configured(&server.origin()),
        "coinbase",
        "",
        true,
        online(),
    );
    assert_eq!(server.paths().len(), 3);
    assert_eq!(
        outcome.result.as_ref().err().map(|e| e.code.as_str()),
        Some("credential_echo")
    );
    assert_eq!(count(&outcome.conn, "SELECT count(*) FROM transactions"), 0);
}

#[test]
fn coinbase_cdp_keeps_bearer_tokens_out_of_history_and_refuses_foreign_pages() {
    for echo in [false, true] {
        let server = FakeService::start(move |request| {
            let bearer = request.header("Authorization").unwrap().strip_prefix("Bearer ").unwrap();
            let next = if echo { Json::Null } else { json!("https://example.invalid/v2/accounts?starting_after=x") };
            let body = json!({"data":[],"pagination":{"next_uri":next},"note":if echo { bearer } else { "" }});
            Reply::json(200, &body.to_string())
        }).unwrap();
        let outcome = run(
            &configured(&server.origin()),
            "coinbase",
            "",
            true,
            online(),
        );
        let error = outcome.result.unwrap_err();
        assert_eq!(
            error.code,
            if echo {
                "credential_echo"
            } else {
                "protocol_error"
            }
        );
        assert!(!format!("{error:?}").contains("eyJ"));
        assert_eq!(server.paths(), ["GET /v2/accounts"]);
        assert_eq!(count(&outcome.conn, "SELECT count(*) FROM transactions"), 0);
    }
}
