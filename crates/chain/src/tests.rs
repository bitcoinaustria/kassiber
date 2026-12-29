use super::*;
use kassiber_net::{
    test_support::{FakeElectrum, FakeProvider, FakeService, Reply},
    Gate, Ledger, Offline,
};
use serde_json::json;
fn gate(offline: Offline) -> Gate {
    Gate::new(move || offline, Ledger::default())
}
fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(3)
}
fn backend(url: &str, electrum: bool) -> Backend {
    Backend::new(
        &json!({"name":"fixture", "url":url, "username":"user", "password":"secret"}),
        electrum,
    )
    .unwrap()
}

#[test]
fn every_client_refuses_without_consent_and_offline_before_any_attempt() {
    // An unused loopback port and a non-loopback name exercise connect and DNS
    // paths; the independent attempt buffer must remain empty for both.
    for host in ["127.0.0.1:1", "never-resolve.invalid:50001"] {
        for secure in [false, true] {
            for offline in [Offline::Online, Offline::Offline, Offline::Unavailable] {
                let gate = gate(offline);
                let http_backend = backend(
                    &format!("{}://{host}", if secure { "https" } else { "http" }),
                    false,
                );
                let proof = Consent::explicit_trigger(http_backend.request());
                let http = HttpClient::new(http_backend.clone(), gate.clone(), "test");
                let core = CoreClient::new(http_backend, gate.clone(), "test");
                for consent in [None, Some(&proof)] {
                    if offline == Offline::Online && consent.is_some() {
                        continue;
                    }
                    let expected = if consent.is_none() {
                        "interaction_required"
                    } else {
                        "network_egress_disabled"
                    };
                    assert_eq!(
                        http.get_json("blocks", consent, deadline())
                            .unwrap_err()
                            .code,
                        expected
                    );
                    assert_eq!(
                        http.get_text("blocks/tip/height", consent, deadline())
                            .unwrap_err()
                            .code,
                        expected
                    );
                    assert_eq!(http.esplora_tip_hash(consent, deadline()), None);
                    assert_eq!(
                        http.probe(consent, deadline()).err().unwrap().code,
                        expected
                    );
                    assert_eq!(
                        core.call("getblockchaininfo", None, None, consent, deadline())
                            .unwrap_err()
                            .code,
                        expected
                    );
                    let socket = backend(
                        &format!("{}://{host}", if secure { "ssl" } else { "tcp" }),
                        true,
                    );
                    let grant = consent.map(|_| Consent::explicit_trigger(socket.request()));
                    assert_eq!(
                        ElectrumClient::connect(socket, &gate, grant, deadline())
                            .err()
                            .unwrap()
                            .code,
                        expected
                    );
                }
                assert!(gate.attempts().records.is_empty());
                assert!(gate.ledger().snapshot(0, 2000).records.is_empty());
            }
        }
    }
}
#[test]
fn electrum_batches_reorder_ignore_notifications_and_split_at_configured_size() {
    let server = FakeElectrum::script(vec![
        (1,"{\"id\":1,\"result\":[\"fixture\",\"1.6\"]}\n".into()),
        (2,"{\"method\":\"notification\"}\n{\"id\":3,\"result\":\"third\"}\n{\"id\":3,\"result\":\"duplicate\"}\n{\"id\":2,\"result\":\"second\"}\n".into()),
        (1,"{\"id\":4,\"result\":\"fourth\"}\n".into()),
    ]).unwrap();
    let config = Backend::new(
        &json!({"name":"fixture","url":server.url(),"batch_size":2}),
        true,
    )
    .unwrap();
    let proof = Consent::explicit_trigger(config.request());
    let mut client =
        ElectrumClient::connect(config, &gate(Offline::Online), Some(proof), deadline()).unwrap();
    let requests = vec![("blockchain.transaction.get".into(), json!(["tx", true])); 3];
    assert_eq!(
        client.batch_call(&requests, deadline()).unwrap(),
        vec![json!("second"), json!("third"), json!("fourth")]
    );
    let lines = server.requests();
    let first: Value = serde_json::from_str(&lines[0]).unwrap();
    assert_eq!(
        first,
        json!({"jsonrpc":"2.0","id":1,"method":"server.version","params":["Kassiber","1.6"]})
    );
    assert_eq!(serde_json::from_str::<Value>(&lines[3]).unwrap()["id"], 4);
}
#[test]
fn electrum_splits_oversized_responses_on_a_fresh_session() {
    let payload = "a".repeat(RESPONSE_LIMIT / 2);
    let hello = "{\"id\":1,\"result\":[\"fixture\",\"1.6\"]}\n";
    let large = format!("{{\"id\":2,\"result\":\"{payload}\"}}\n");
    let server = FakeElectrum::sessions(vec![
        vec![
            (1, hello.into()),
            (2, format!("{large}{{\"id\":3,\"result\":\"{payload}\"}}\n")),
        ],
        vec![
            (1, hello.into()),
            (1, large),
            (1, "{\"id\":3,\"result\":\"second\"}\n".into()),
        ],
    ])
    .unwrap();
    let config = backend(server.url(), true);
    let proof = Consent::explicit_trigger(config.request());
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut client =
        ElectrumClient::connect(config, &gate(Offline::Online), Some(proof), deadline).unwrap();
    let requests = [
        ("blockchain.transaction.get".into(), json!(["first"])),
        ("blockchain.transaction.get".into(), json!(["second"])),
    ];
    let responses = client.batch_call(&requests, deadline).unwrap();
    assert_eq!(responses, [json!(payload), json!("second")]);
    let sent: Vec<Value> = server
        .requests()
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(sent.len(), 6);
    assert_eq!(sent[3]["method"], "server.version");
    assert_eq!(sent[4]["params"], json!(["first"]));
    assert_eq!(sent[5]["params"], json!(["second"]));
}

/// A lost connection asks only the lost request again; what the scan has
/// already read stays read. A server that stays away is reported.
#[test]
fn electrum_asks_again_on_a_new_connection() {
    let hello = r#"{"id":1,"result":["Fulcrum","1.4"]}
"#;
    let answer = |id: u64, text: &str| (1, format!("{{\"id\":{id},\"result\":\"{text}\"}}\n"));
    let server = FakeElectrum::sessions(vec![
        vec![(1, hello.into()), answer(2, "first")],
        vec![(1, hello.into()), answer(2, "second")],
    ])
    .unwrap();
    let config = backend(server.url(), true);
    let proof = Consent::explicit_trigger(config.request());
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut client = ElectrumClient::connect(config, &gate(Offline::Online), Some(proof), deadline)
        .unwrap()
        .reconnecting(true);
    let mut get =
        |name: &str| client.call("blockchain.transaction.get", Some(&json!([name])), deadline);
    assert_eq!(get("a").unwrap(), json!("first"));
    assert_eq!(get("b").unwrap(), json!("second"));
    let gone = get("c").unwrap_err();
    assert_eq!(
        (gone.code.as_str(), gone.retryable),
        ("network_error", true)
    );
    let asked: Vec<Value> = server
        .requests()
        .iter()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|line| line["method"] == "blockchain.transaction.get")
        .map(|line| line["params"][0].clone())
        .collect();
    assert_eq!(asked.iter().filter(|name| *name == "a").count(), 1);
}

/// The same over HTTP, though never for a request that changes something.
#[test]
fn a_backend_read_survives_a_lost_connection() {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let log = seen.clone();
    let server = FakeService::start(move |request| {
        let mut log = log.lock().unwrap();
        log.push(request.target.clone());
        let first = log
            .iter()
            .filter(|target| **target == request.target)
            .count()
            == 1;
        let mut reply = Reply::json(200, "42");
        reply.interrupted = first;
        reply
    })
    .unwrap();
    let config = backend(&server.origin(), false);
    let proof = Consent::explicit_trigger(config.request());
    let http = HttpClient::new(config, gate(Offline::Online), "test");
    let deadline = Instant::now() + Duration::from_secs(20);
    let height = http.get_text("blocks/tip/height", Some(&proof), deadline);
    assert_eq!(height.unwrap(), "42");
    let posted = http.post_json("graphql", b"{}", Some(&proof), deadline);
    assert_eq!(posted.unwrap_err().code, "network_error");
    assert_eq!(
        *seen.lock().unwrap(),
        ["/blocks/tip/height", "/blocks/tip/height", "/graphql"]
    );
}

#[test]
fn electrum_policy_change_stops_existing_session_and_write() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    let server =
        FakeElectrum::script(vec![(1, "{\"id\":1,\"result\":\"ready\"}\n".into())]).unwrap();
    let config = backend(server.url(), true);
    let proof = Consent::explicit_trigger(config.request());
    let offline = Arc::new(AtomicBool::new(false));
    let current = offline.clone();
    let gate = Gate::new(
        move || {
            if current.load(Ordering::SeqCst) {
                Offline::Offline
            } else {
                Offline::Online
            }
        },
        Ledger::default(),
    );
    let mut client =
        ElectrumClient::connect(config, &gate, Some(proof.clone()), deadline()).unwrap();
    offline.store(true, Ordering::SeqCst);
    assert_eq!(
        client
            .call("server.banner", None, deadline())
            .unwrap_err()
            .code,
        "network_egress_disabled"
    );
    offline.store(false, Ordering::SeqCst);
    proof.revoke();
    assert_eq!(
        client
            .call("server.banner", None, deadline())
            .unwrap_err()
            .code,
        "interaction_required"
    );
    assert_eq!(server.requests().len(), 1);
}
#[test]
fn electrum_protocol_and_rpc_errors_are_typed_and_redacted() {
    for (reply, code) in [
        ("not json\n", "app_error"),
        ("[]\n", "app_error"),
        (
            "{\"id\":1,\"error\":{\"code\":-1,\"message\":\"token=private\"}}\n",
            "electrum_rpc_error",
        ),
    ] {
        let server = FakeElectrum::script(vec![(1, reply.into())]).unwrap();
        let config = backend(server.url(), true);
        let proof = Consent::explicit_trigger(config.request());
        let error =
            ElectrumClient::connect(config, &gate(Offline::Online), Some(proof), deadline())
                .err()
                .unwrap();
        assert_eq!(error.code, code);
        assert!(!error.message.contains("private"));
    }
}
#[test]
fn esplora_headers_paths_json_text_and_auth_match_python() {
    let server =
        FakeProvider::replies(vec![(200, "{\"height\":42}".into()), (200, "42".into())]).unwrap();
    let config = Backend::new(
        &json!({"url":format!("{}/api?key=x",server.base()),"token":"secret"}),
        false,
    )
    .unwrap();
    let proof = Consent::explicit_trigger(config.request());
    let client = HttpClient::new(config, gate(Offline::Online), "fixture");
    assert_eq!(
        client
            .get_json("tx/test", Some(&proof), deadline())
            .unwrap(),
        json!({"height":42})
    );
    assert_eq!(
        client
            .get_text("blocks/tip/height", Some(&proof), deadline())
            .unwrap(),
        "42"
    );
    let requests = server.requests();
    assert!(requests[0].starts_with("GET /api/tx/test?key=x HTTP/1.1\r\n"));
    assert!(requests[0].contains("Authorization: Bearer secret\r\n"));
    assert!(requests[0].contains("User-Agent: kassiber/fixture\r\n"));
    assert!(requests[1].contains("Accept: text/plain\r\n"));
}
#[test]
fn core_cookie_home_uses_the_platform_profile_and_native_separators() {
    let home = kassiber_paths::Context::from_env().unwrap().home;
    let expected = home.join("Core data").join(".cookie");
    let native = std::path::Path::new("~/Core data").join(".cookie");
    assert_eq!(
        detection::cookie_path(native.to_str().unwrap()).unwrap(),
        expected
    );
    assert_eq!(
        detection::cookie_path("~/Core data/.cookie").unwrap(),
        expected
    );
    #[cfg(windows)]
    assert_eq!(
        detection::cookie_path(r"~\Core data\.cookie").unwrap(),
        expected
    );
    assert_eq!(
        detection::cookie_path(expected.to_str().unwrap()).unwrap(),
        expected
    );
}

#[test]
fn core_uses_the_first_cookie_line_and_picks_up_a_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let cookie = dir.path().join(".cookie");
    let server = FakeProvider::replies(vec![(200, json!({"result":42}).to_string()); 2]).unwrap();
    let backend = Backend::new(&json!({"url":server.base(), "cookiefile":cookie}), false).unwrap();
    let proof = Consent::explicit_trigger(backend.request());
    let client = CoreClient::new(backend, gate(Offline::Online), "fixture");
    let call = || client.call("getblockchaininfo", None, None, Some(&proof), deadline());
    for bad in [
        "",
        "not-a-login",
        ":password",
        "__cookie__:",
        "\nuser:second-line",
    ] {
        std::fs::write(&cookie, bad).unwrap();
        assert_eq!(call().unwrap_err().code, "bitcoinrpc_cookie");
    }
    assert!(server.requests().is_empty());
    for (i, token) in ["__cookie__:first:secret", "__cookie__:rotated"]
        .iter()
        .enumerate()
    {
        let next = dir.path().join(".cookie.tmp");
        std::fs::write(&next, format!("{token}\r\nignored:second-line\n")).unwrap();
        std::fs::rename(next, &cookie).unwrap();
        assert_eq!(
            bitcoin_core_cookie_auth(cookie.to_str().unwrap()).unwrap(),
            format!("Basic {}", encode_base64(token.as_bytes()))
        );
        assert_eq!(call().unwrap(), json!(42));
        assert!(server.requests()[i].contains(&format!(
            "Authorization: Basic {}\r\n",
            encode_base64(token.as_bytes())
        )));
    }
    std::fs::remove_file(cookie).unwrap();
    assert!(call().is_err());
    assert_eq!(server.requests().len(), 2);
}

#[test]
fn core_request_shape_wallet_path_and_typed_http_error_mapping() {
    let server = FakeProvider::replies(vec![
        (200,"{\"id\":\"kassiber-getwalletinfo\",\"result\":{\"ok\":true},\"error\":null}".into()),
        (500,"{\"id\":\"kassiber-getblockchaininfo\",\"result\":null,\"error\":{\"code\":-8,\"message\":\"rescan failed token=secret\"}}".into()),
        (500,"{\"id\":\"wrong\",\"error\":{\"code\":-8}}".into()),
        (200,"{\"error\":{\"code\":-8,\"category\":\"rescan failed\"}}".into()),
        (500,"{\"id\":\"kassiber-getblockchaininfo\",\"error\":{\"code\":-8,\"category\":\"rescan failed\"}}".into()),
    ]).unwrap();
    let config = backend(&format!("{}/rpc?x=1", server.base()), false);
    let proof = Consent::explicit_trigger(config.request());
    let client = CoreClient::new(config, gate(Offline::Online), "fixture");
    assert_eq!(
        client
            .call(
                "getwalletinfo",
                None,
                Some("a /ü"),
                Some(&proof),
                deadline()
            )
            .unwrap(),
        json!({"ok":true})
    );
    let request = server.requests()[0].clone();
    assert!(
        request.starts_with("POST /rpc/wallet/a%20%2F%C3%BC?x=1 HTTP/1.1\r\n"),
        "{request}"
    );
    assert!(request.contains("Authorization: Basic dXNlcjpzZWNyZXQ="));
    let payload: Value = serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(
        payload,
        json!({"jsonrpc":"1.0","id":"kassiber-getwalletinfo","method":"getwalletinfo","params":[]})
    );
    let error = client
        .call("getblockchaininfo", None, None, Some(&proof), deadline())
        .unwrap_err();
    assert_eq!(
        error.message,
        "Bitcoin Core RPC getblockchaininfo failed (-8): rescan failed"
    );
    assert_eq!(
        error.details,
        Some(details(
            json!({"rpc_method":"getblockchaininfo","rpc_error_code":-8})
        ))
    );
    assert_eq!(
        client
            .call("getblockchaininfo", None, None, Some(&proof), deadline())
            .unwrap_err()
            .message,
        "Bitcoin Core returned an invalid RPC error response"
    );
    // Python recognizes its sanitized category on a successful HTTP envelope,
    // but an HTTP error cannot assert a category without a matching message.
    for message in [
        "Bitcoin Core RPC getblockchaininfo failed (-8): rescan failed",
        "Bitcoin Core RPC getblockchaininfo failed (-8)",
    ] {
        assert_eq!(
            client
                .call("getblockchaininfo", None, None, Some(&proof), deadline())
                .unwrap_err()
                .message,
            message
        );
    }
}
#[test]
fn retry_status_attempt_limit_and_nonretryable_errors_match_python() {
    for (status, count, code) in [
        (429, 3, "rate_limited"),
        (503, 3, "rate_limited"),
        (404, 1, "app_error"),
    ] {
        let server = FakeProvider::script(vec![(
            status,
            vec![("Retry-After".into(), "0".into())],
            "no".into(),
        )])
        .unwrap();
        let config = backend(server.base(), false);
        let proof = Consent::explicit_trigger(config.request());
        let client = HttpClient::new(config, gate(Offline::Online), "fixture");
        assert_eq!(
            client
                .get_json("blocks", Some(&proof), deadline())
                .unwrap_err()
                .code,
            code
        );
        assert_eq!(server.requests().len(), count);
    }
}
#[test]
fn checked_http_refuses_before_transport_and_rechecks_before_retry() {
    for stop_before_request in [true, false] {
        let server = FakeProvider::script(vec![(
            503,
            vec![("Retry-After".into(), "0".into())],
            "retry".into(),
        )])
        .unwrap();
        let config = backend(server.base(), false);
        let proof = Consent::explicit_trigger(config.request());
        let gate = gate(Offline::Online);
        let client = HttpClient::new(config, gate.clone(), "fixture");
        let check = || {
            if stop_before_request || !server.requests().is_empty() {
                Err(AppError::new("cancelled", "Request ended"))
            } else {
                Ok(())
            }
        };
        assert_eq!(
            client
                .get_json_checked("tx/reference", Some(&proof), deadline(), &check)
                .unwrap_err()
                .code,
            "cancelled"
        );
        assert_eq!(server.requests().len(), usize::from(!stop_before_request));
        if stop_before_request {
            assert!(gate.attempts().records.is_empty());
            assert!(gate.ledger().snapshot(0, 100).records.is_empty());
        }
    }
}
#[test]
fn checked_http_cancellation_interrupts_retry_backoff() {
    let server = FakeProvider::script(vec![(
        503,
        vec![("Retry-After".into(), "10".into())],
        "retry".into(),
    )])
    .unwrap();
    let config = backend(server.base(), false);
    let proof = Consent::explicit_trigger(config.request());
    let client = HttpClient::new(config, gate(Offline::Online), "fixture");
    let started = Instant::now();
    let check = || {
        if started.elapsed() >= Duration::from_millis(150) {
            Err(AppError::new("cancelled", "Request ended during backoff"))
        } else {
            Ok(())
        }
    };
    assert_eq!(
        client
            .get_json_checked(
                "tx/reference",
                Some(&proof),
                Instant::now() + Duration::from_secs(15),
                &check,
            )
            .unwrap_err()
            .code,
        "cancelled"
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(server.requests().len(), 1);
}

#[test]
fn socket_forms_and_proxy_trust_scope_are_inert() {
    assert_eq!(
        config::socket_endpoint("example.com").unwrap(),
        ("example.com".into(), 50002, true)
    );
    assert_eq!(
        config::socket_endpoint("tcp://[::1]").unwrap(),
        ("::1".into(), 50001, false)
    );
    assert!(config::socket_endpoint("tls://example.com").is_err());
    let gate = gate(Offline::Online);
    let a = backend("http://127.0.0.1:1", false);
    let b = backend("http://127.0.0.1:2", false);
    let proof = Consent::explicit_trigger(a.request());
    let client = HttpClient::new(b, gate.clone(), "fixture");
    assert_eq!(
        client.probe(Some(&proof), deadline()).err().unwrap().code,
        "interaction_required"
    );
    let onion = backend("http://fixture.onion", false);
    let proof = Consent::explicit_trigger(onion.request());
    assert_eq!(
        HttpClient::new(onion, gate.clone(), "fixture")
            .probe(Some(&proof), deadline())
            .err()
            .unwrap()
            .code,
        "network_proxy_required"
    );
    assert!(gate.attempts().records.is_empty());
}

#[test]
fn every_probe_requires_exact_action_arguments_and_book_and_refuses_offline() {
    use probes::{ProbeConsent, Probes};
    for kind in probes::KINDS {
        for offline in [Offline::Online, Offline::Offline, Offline::Unavailable] {
            let gate = gate(offline);
            let service = Probes::new(gate.clone(), "fixture");
            let args = json!({"url":"http://127.0.0.1:1","username":"u","password":"p"});
            assert_eq!(
                service
                    .run(kind, &args, "book", None, None)
                    .unwrap_err()
                    .code,
                "interaction_required"
            );
            let grant = ProbeConsent::explicit(kind, &args, "book");
            assert_eq!(
                service
                    .run(kind, &args, "other-book", None, Some(&grant))
                    .unwrap_err()
                    .code,
                "interaction_required"
            );
            assert_eq!(
                service
                    .run(kind, &json!({}), "book", None, Some(&grant))
                    .unwrap_err()
                    .code,
                "interaction_required"
            );
            if offline != Offline::Online
                && *kind != "ui.backends.detect_core"
                // They first read this computer's own settings (`wasabi::tests`).
                && !kind.starts_with("ui.backends.wasabi.")
            {
                let args = match *kind {
                    "ui.backends.electrum.test" => json!({"url":"tcp://127.0.0.1:1"}),
                    "ui.backends.btcpay.test" => {
                        json!({"url":"http://127.0.0.1:1","api_key":"test"})
                    }
                    _ => args,
                };
                let grant = ProbeConsent::explicit(kind, &args, "book");
                let result = service.run(kind, &args, "book", None, Some(&grant));
                match result {
                    Ok(v) => assert!(v["ok"] == false || v["reachable"] == false),
                    Err(e) => assert_eq!(e.code, "network_egress_disabled"),
                }
            }
            assert!(gate.attempts().records.is_empty());
            assert!(gate.ledger().snapshot(0, 2000).records.is_empty());
        }
    }
}

/// With a network, the Electrum test compares the server's genesis block: a server on
/// another chain fails the test, and a server without `genesis_hash` in its features is
/// checked through its height-0 header.
#[test]
fn electrum_probe_checks_the_servers_chain_when_given_a_network() {
    use probes::{ProbeConsent, Probes};
    let service = Probes::new(gate(Offline::Online), "fixture");
    let kind = "ui.backends.electrum.test";
    let testnet3 = genesis::hash("bitcoin", "test").unwrap();
    let mainnet_header = "01000000000000000000000000000000000000000000000000000000000000000000\
                          00003ba3edfd7a7b12b27ac72c3e67768f617fc81bc3888a51323a9fb8aa4b1e5e4a\
                          29ab5f49ffff001d1dac2b7c";
    let run = |replies: Vec<String>, network: &str| {
        let mut script = vec![
            (
                1,
                "{\"id\":1,\"result\":[\"fixture\",\"1.6\"]}\n".to_owned(),
            ),
            (1, "{\"id\":2,\"result\":\"\"}\n".to_owned()),
        ];
        script.extend(replies.into_iter().map(|r| (1, format!("{r}\n"))));
        let server = FakeElectrum::script(script).unwrap();
        let args = json!({"url":server.url(),"chain":"bitcoin","network":network});
        let grant = ProbeConsent::explicit(kind, &args, "book");
        let result = service
            .run(kind, &args, "book", None, Some(&grant))
            .unwrap();
        (result, server.requests().len())
    };
    let features = json!({"id":3,"result":{"genesis_hash":testnet3}}).to_string();
    let (result, requests) = run(vec![features.clone()], "test");
    assert_eq!(result["ok"], true);
    assert_eq!(
        result["logs"].as_array().unwrap().last().unwrap(),
        "Chain check: the server follows Bitcoin testnet3 (test)."
    );
    assert_eq!(requests, 3);
    let (result, _) = run(vec![features], "main");
    assert_eq!(result["ok"], false);
    assert_eq!(
        result["logs"].as_array().unwrap().last().unwrap(),
        "Wrong network: the server follows Bitcoin testnet3, but this backend is for Bitcoin mainnet (main)."
    );
    let (result, requests) = run(
        vec![
            json!({"id":3,"result":{}}).to_string(),
            json!({"id":4,"result":mainnet_header}).to_string(),
            json!({"id":5,"result":{"height":split::HEIGHT - 1}}).to_string(),
        ],
        "main",
    );
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(
        requests, 5,
        "a server below the split has no block to compare"
    );
    // Past the split the genesis block no longer identifies Bitcoin.
    for (header, ok, last) in [
        (
            split::tests::HEADER,
            true,
            "Chain check: the server follows Bitcoin mainnet (main).",
        ),
        (
            mainnet_header,
            false,
            "Wrong network: The server does not follow Bitcoin: its chain split off at block 961632.",
        ),
    ] {
        let (result, requests) = run(
            vec![
                json!({"id":3,"result":{"genesis_hash":genesis::hash("bitcoin", "main")}})
                    .to_string(),
                json!({"id":4,"result":{"height":split::HEIGHT}}).to_string(),
                json!({"id":5,"result":header}).to_string(),
            ],
            "main",
        );
        assert_eq!(result["ok"], ok, "{result}");
        assert_eq!(result["logs"].as_array().unwrap().last().unwrap(), last);
        assert_eq!(requests, 5);
    }
    let (result, requests) = run(vec![], "liquidtestnet");
    assert_eq!(result["ok"], true);
    assert_eq!(requests, 2, "no check without a known genesis");
}

/// Testnet4 is its own chain: a testnet4 server passes the check for a
/// `testnet4` backend, and a testnet3 server fails it (and the other way round),
/// although both use the same address formats.
#[test]
fn electrum_probe_tells_testnet4_from_testnet3() {
    use probes::{ProbeConsent, Probes};
    let service = Probes::new(gate(Offline::Online), "fixture");
    let kind = "ui.backends.electrum.test";
    let testnet3 = genesis::hash("bitcoin", "test").unwrap();
    let testnet4 = genesis::hash("bitcoin", "testnet4").unwrap();
    assert_eq!(
        testnet4,
        "00000000da84f2bafbbc53dee25a72ae507ff4914b867c565be350b0da8bf043"
    );
    let run = |server_genesis: &str, network: &str| {
        let server = FakeElectrum::script(vec![
            (
                1,
                "{\"id\":1,\"result\":[\"fixture\",\"1.6\"]}\n".to_owned(),
            ),
            (1, "{\"id\":2,\"result\":\"\"}\n".to_owned()),
            (
                1,
                format!(
                    "{}\n",
                    json!({"id":3,"result":{"genesis_hash":server_genesis}})
                ),
            ),
        ])
        .unwrap();
        let args = json!({"url":server.url(),"chain":"bitcoin","network":network});
        let grant = ProbeConsent::explicit(kind, &args, "book");
        let result = service
            .run(kind, &args, "book", None, Some(&grant))
            .unwrap();
        let last = result["logs"].as_array().unwrap().last().unwrap().clone();
        (result["ok"].clone(), last)
    };
    assert_eq!(
        run(testnet4, "testnet4"),
        (
            json!(true),
            json!("Chain check: the server follows Bitcoin testnet4 (testnet4).")
        )
    );
    assert_eq!(
        run(testnet3, "testnet4"),
        (
            json!(false),
            json!("Wrong network: the server follows Bitcoin testnet3, but this backend is for Bitcoin testnet4 (testnet4).")
        )
    );
    assert_eq!(
        run(testnet4, "test"),
        (
            json!(false),
            json!("Wrong network: the server follows Bitcoin testnet4, but this backend is for Bitcoin testnet3 (test).")
        )
    );
}

#[test]
fn core_probe_preserves_unknown_pruned_coverage_and_single_snapshot() {
    let server=FakeProvider::replies(vec![
        (200,json!({"result":{"chain":"main","blocks":42,"headers":42,"pruned":true,"pruneheight":10,"initialblockdownload":false}}).to_string()),
        (200,json!({"result":{"version":270000,"connections":8}}).to_string()),
        (200,json!({"result":"prunehash"}).to_string()),
        (200,json!({"result":{"time":1700000000}}).to_string()),
        (200,json!({"result":[]}).to_string()),
        (200,json!({"result":"besthash"}).to_string()),
        (200,json!({"result":{"filter":"00"}}).to_string()),
        (200,json!({"result":{"basic block filter index":{"synced":true,"best_block_height":42}}}).to_string()),
    ]).unwrap();
    let service = probes::Probes::new(gate(Offline::Online), "fixture");
    let args = json!({"url":server.base(),"username":"u","password":"p","birthday":"2023-11-15"});
    let kind = "ui.backends.bitcoinrpc.test";
    let grant = probes::ProbeConsent::explicit(kind, &args, "book");
    let result = service
        .run(kind, &args, "book", None, Some(&grant))
        .unwrap();
    assert_eq!(result["reachable"], true);
    assert_eq!(result["earliest_retained_at"], "2023-11-14T22:13:20Z");
    assert_eq!(result["rescan_start_at"], "2023-11-14T22:00:00Z");
    assert_eq!(result["birthday_covered"], Value::Null);
    assert_eq!(result["rescan_possible"], Value::Null);
    assert_eq!(result["warnings"], json!(["pruned"]));
    assert_eq!(result["indexes"]["blockfilterindex"]["state"], "synced");
    assert_eq!(result["indexes"]["txospenderindex"]["state"], "unavailable");
    assert_eq!(server.requests().len(), 8);
}

#[test]
fn rejected_core_login_has_a_stable_code_and_omits_the_response() {
    let server = FakeProvider::replies(vec![(401, "synthetic private text".into())]).unwrap();
    let backend = Backend::new(
        &json!({"url":server.base(),"username":"u","password":"p"}),
        false,
    )
    .unwrap();
    let proof = Consent::explicit_trigger(backend.request());
    let error = CoreClient::new(backend, gate(Offline::Online), "fixture")
        .call("getblockchaininfo", None, None, Some(&proof), deadline())
        .unwrap_err();
    assert_eq!(error.code, "bitcoinrpc_auth");
    assert!(!error.message.contains("synthetic"));
}

#[test]
fn core_status_compares_the_projected_route_before_egress() {
    let service = probes::Probes::new(gate(Offline::Offline), "fixture");
    let kind = "ui.backends.bitcoinrpc.test";
    let saved = json!({"name":"fixture","kind":"bitcoinrpc","url":"http://MyNode.local:8332/Case",
        "tor_proxy":"alice:synthetic@Proxy.local:9050","username":"u","password":"p"});
    let mut args = json!({"status_backend":"fixture","status_only":true,"expected_scope":{},
        "expected_url":"http://mynode.local:8332/Case","expected_proxy":"redacted@proxy.local:9050"});
    let run = |args: &Value| {
        let grant = probes::ProbeConsent::explicit(kind, args, "book");
        service.run(kind, args, "book", Some(saved.clone()), Some(&grant))
    };
    assert_eq!(
        run(&args).unwrap()["error"]["code"],
        "network_egress_disabled"
    );
    args["expected_url"] = json!("http://mynode.local:8332/case");
    assert_eq!(run(&args).unwrap_err().code, "validation");
    args["expected_url"] = saved["url"].clone();
    args["expected_proxy"] = json!("redacted@another.local:9050");
    assert_eq!(run(&args).unwrap_err().code, "validation");
}

#[test]
fn core_status_rechecks_the_route_and_never_queries_wallets() {
    let server = FakeProvider::replies(vec![
        (200, json!({"result":{"chain":"main","blocks":42,"headers":44,"pruned":true,"pruneheight":10,
            "verificationprogress":0.713,"time":1700000000,"initialblockdownload":false}}).to_string()),
        (200, json!({"result":{"version":310000,"connections":5}}).to_string()),
        (200, json!({"result":{"basic block filter index":{"synced":false,"best_block_height":7},
            "txindex":{"synced":true,"best_block_height":42},"private-extra":{"synced":true}}}).to_string()),
    ]).unwrap();
    let service = probes::Probes::new(gate(Offline::Online), "fixture");
    let kind = "ui.backends.bitcoinrpc.test";
    let args = json!({"status_backend":"fixture","status_only":true,"expected_scope":{},
        "expected_url":server.base(),"expected_proxy":""});
    let saved = json!({"name":"fixture","kind":"bitcoinrpc","url":server.base(),"username":"u","password":"p"});
    let grant = probes::ProbeConsent::explicit(kind, &args, "book");
    for (book, consent) in [("book", None), ("another", Some(&grant))] {
        assert_eq!(
            service
                .run(kind, &args, book, Some(saved.clone()), consent)
                .unwrap_err()
                .code,
            "interaction_required"
        );
    }
    for (key, value) in [
        ("url", json!(server.base())),
        ("config", json!({})),
        ("proxy", json!("")),
        ("credential_ref", json!("other")),
        ("status_only", json!("true")),
        ("status_only", json!(false)),
        ("expected_url", json!("http://127.0.0.1:8332")),
        ("expected_proxy", json!(null)),
        ("backend", json!("fixture")),
        ("status_backend", json!("new")),
    ] {
        let mut changed = args.clone();
        changed[key] = value;
        let consent = probes::ProbeConsent::explicit(kind, &changed, "book");
        assert_eq!(
            service
                .run(kind, &changed, "book", Some(saved.clone()), Some(&consent))
                .unwrap_err()
                .code,
            "validation",
            "{key}"
        );
    }
    let mut proxied = saved.clone();
    proxied["config_json"] = json!(r#"{"proxy":"socks5h://127.0.0.1:9050"}"#);
    for invalid in [None, Some(proxied)] {
        assert_eq!(
            service
                .run(kind, &args, "book", invalid, Some(&grant))
                .unwrap_err()
                .code,
            "validation"
        );
    }
    let offline = probes::Probes::new(gate(Offline::Offline), "fixture");
    let blocked = offline
        .run(kind, &args, "book", Some(saved.clone()), Some(&grant))
        .unwrap();
    assert_eq!(blocked["error"]["code"], "network_egress_disabled");
    assert!(server.requests().is_empty());

    let result = service
        .run(kind, &args, "book", Some(saved), Some(&grant))
        .unwrap();
    assert_eq!(result["status"], "synchronizing");
    assert_eq!(result["tip_ready"], false);
    assert_eq!(result["verification_progress"], 0.713);
    assert_eq!(result["best_block_time"], "2023-11-14T22:13:20Z");
    assert_eq!(result["wallet_rpc"], Value::Null);
    assert_eq!(result["block_filters"], Value::Null);
    assert_eq!(
        result["indexes"]["blockfilterindex"],
        json!({"state":"building","best_block_height":7})
    );
    assert_eq!(result["indexes"]["txindex"]["state"], "synced");
    assert_eq!(result["indexes"]["txospenderindex"]["state"], "disabled");
    assert!(!result.to_string().contains("private-extra"));
    let requests = server.requests();
    assert_eq!(requests.len(), 3);
    for (request, method) in
        requests
            .iter()
            .zip(["getblockchaininfo", "getnetworkinfo", "getindexinfo"])
    {
        assert!(request.contains(method));
    }
}

#[test]
fn core_probe_does_not_confuse_access_errors_or_unavailable_data_with_disabled_indexes() {
    for (status, reply, expected) in [
        (403, json!("private-server-text"), "permission_denied"),
        (
            200,
            json!({"error":{"code":-32601,"message":"private-server-text"}}),
            "unavailable",
        ),
        (200, json!({"result":null}), "unknown"),
        (
            200,
            json!({"result":{"basic block filter index":{"synced":"yes"}}}),
            "unknown",
        ),
        (200, json!({"result":{}}), "disabled"),
    ] {
        let server = FakeProvider::replies(vec![
            (
                200,
                json!({"result":{"chain":"main","blocks":42,"headers":42,"bestblockhash":"tip",
                "verificationprogress":1.02,"time":-1,"initialblockdownload":false}})
                .to_string(),
            ),
            (
                200,
                json!({"result":{"version":310000,"connections":5}}).to_string(),
            ),
            if status == 403 {
                (403, "private-server-text".to_owned())
            } else {
                (200, json!({"result":["private-wallet"]}).to_string())
            },
            (
                200,
                json!({"error":{"code":-1,"message":"private-server-text"}}).to_string(),
            ),
            (status, reply.to_string()),
        ])
        .unwrap();
        let service = probes::Probes::new(gate(Offline::Online), "fixture");
        let args = json!({"url":server.base(),"username":"u","password":"p"});
        let kind = "ui.backends.bitcoinrpc.test";
        let grant = probes::ProbeConsent::explicit(kind, &args, "book");
        let result = service
            .run(kind, &args, "book", None, Some(&grant))
            .unwrap();
        assert_eq!(result["tip_ready"], true);
        assert_eq!(result["verification_progress"], Value::Null);
        assert_eq!(result["best_block_time"], Value::Null);
        assert_eq!(result["indexes"]["blockfilterindex"]["state"], expected);
        assert_eq!(
            result["wallet_rpc"]["state"],
            if status == 403 {
                "permission_denied"
            } else {
                "available"
            }
        );
        assert_eq!(
            result["warnings"]
                .as_array()
                .unwrap()
                .contains(&json!("blockfilterindex_disabled")),
            expected == "disabled"
        );
        assert!(!result.to_string().contains("private-"));
    }
}

#[test]
fn core_ready_requires_explicit_ibd_and_matching_heights_even_if_progress_rounds_up() {
    let mut info = json!({"chain":"main","headers":5,"blocks":5,"verificationprogress":1.0});
    assert!(!core_tip_ready(&info));
    info["initialblockdownload"] = json!(true);
    assert!(!core_tip_ready(&info));
    info["initialblockdownload"] = json!(false);
    assert!(core_tip_ready(&info));
    info["headers"] = json!(4);
    assert!(!core_tip_ready(&info));
    info["headers"] = json!(0);
    info["blocks"] = json!(0);
    assert!(!core_tip_ready(&info));
    info["chain"] = json!("regtest");
    assert!(core_tip_ready(&info));
}

/// A node on the chain that split off in 2026 calls itself `main` and looks
/// synchronized; the connection test must not report it as usable.
#[test]
fn core_probe_refuses_a_node_on_the_other_side_of_the_split() {
    let bitcoin = genesis::bitcoin_header_hash(split::tests::HEADER).unwrap();
    for (hash, reachable) in [(bitcoin.as_str(), true), (split::tests::OTHER, false)] {
        let mut replies = vec![
            (200, json!({"result":{"chain":"main","blocks":980_000,"headers":980_000,"pruned":false,"initialblockdownload":false}}).to_string()),
            (200, json!({"result":hash}).to_string()),
        ];
        if reachable {
            replies.extend([
                (
                    200,
                    json!({"result":{"version":320100,"connections":8}}).to_string(),
                ),
                (200, json!({"result":[]}).to_string()),
                (200, json!({"result":"besthash"}).to_string()),
                (200, json!({"result":{"filter":"00"}}).to_string()),
                (200, json!({"result":{}}).to_string()),
            ]);
        }
        let expected = replies.len();
        let server = FakeProvider::replies(replies).unwrap();
        let service = probes::Probes::new(gate(Offline::Online), "fixture");
        let args = json!({"url":server.base(),"username":"u","password":"p"});
        let kind = "ui.backends.bitcoinrpc.test";
        let grant = probes::ProbeConsent::explicit(kind, &args, "book");
        let result = service
            .run(kind, &args, "book", None, Some(&grant))
            .unwrap();
        assert_eq!(result["reachable"], reachable, "{result}");
        if !reachable {
            assert_eq!(result["error"]["code"], "backend_chain_split");
        }
        assert_eq!(server.requests().len(), expected);
    }
}

#[test]
fn watch_only_methods_and_expired_deadlines_refuse_before_connection() {
    let gate = gate(Offline::Online);
    let config = backend("http://127.0.0.1:1", false);
    let proof = Consent::explicit_trigger(config.request());
    let core = CoreClient::new(config.clone(), gate.clone(), "fixture");
    assert_eq!(
        core.call(
            "sendrawtransaction",
            Some(&json!(["hex"])),
            None,
            Some(&proof),
            deadline()
        )
        .unwrap_err()
        .code,
        "validation"
    );
    let expired = Instant::now() - Duration::from_millis(1);
    assert_eq!(
        core.call("listsinceblock", None, None, Some(&proof), expired)
            .unwrap_err()
            .code,
        "backend_timeout"
    );
    assert_eq!(
        HttpClient::new(config, gate.clone(), "fixture")
            .get_json("tx", Some(&proof), expired)
            .unwrap_err()
            .code,
        "backend_timeout"
    );
    assert!(gate.ledger().snapshot(0, 2000).records.is_empty());
}

#[test]
fn watch_only_wallet_administration_refuses_key_material_before_connection() {
    let gate = gate(Offline::Online);
    let config = backend("http://127.0.0.1:1", false);
    let proof = Consent::explicit_trigger(config.request());
    let core = CoreClient::new(config, gate.clone(), "fixture");
    let xprv = format!("tprv8{}", "Z".repeat(106));
    let wif = format!("K{}", "x".repeat(51));
    let refused = [
        ("createwallet", json!(["w", false])),
        ("createwallet", json!(["w"])),
        (
            "importdescriptors",
            json!([[{"desc": format!("wpkh({xprv}/0/*)")}]]),
        ),
        (
            "importdescriptors",
            json!([[{"desc": "addr(x)"}, {"desc": format!("wpkh({wif})")}]]),
        ),
        ("importdescriptors", json!([[{"range": [0, 1]}]])),
        ("importdescriptors", json!(["wpkh(x)"])),
        ("importmulti", json!([[{"scriptPubKey": {"address": "a"}}]])),
        ("importmulti", json!([[{"watchonly": true, "keys": [wif]}]])),
        (
            "importmulti",
            json!([[{"watchonly": true, "redeemscript": "51"}]]),
        ),
        ("importprivkey", json!([wif])),
    ];
    for (method, params) in refused {
        let error = core
            .call(method, Some(&params), Some("w"), Some(&proof), deadline())
            .unwrap_err();
        assert_eq!(error.code, "validation", "{method} {params}");
    }
    // The watch-only shapes pass the guard and only then meet the deadline.
    let expired = Instant::now() - Duration::from_millis(1);
    let public = format!("tpub8{}", "Z".repeat(106));
    let allowed = [
        ("loadwallet", json!(["w", true])),
        (
            "createwallet",
            json!(["w", true, true, "", false, true, true]),
        ),
        (
            "importdescriptors",
            json!([[{"desc": format!("wpkh({public}/0/*)#abcd"), "range": [0, 9]}]]),
        ),
        (
            "importmulti",
            json!([[{"scriptPubKey": {"address": "a"}, "watchonly": true}], {"rescan": true}]),
        ),
    ];
    for (method, params) in allowed {
        let error = core
            .call(method, Some(&params), Some("w"), Some(&proof), expired)
            .unwrap_err();
        assert_eq!(error.code, "backend_timeout", "{method} {params}");
    }
    assert!(gate.ledger().snapshot(0, 2000).records.is_empty());
}

#[test]
fn probe_invalid_inputs_refuse_before_any_connection() {
    let gate = gate(Offline::Online);
    let service = probes::Probes::new(gate.clone(), "fixture");
    for (kind, args, message) in [
        (
            "ui.backends.http.test",
            json!({"url":3}),
            "url must be a string",
        ),
        (
            "ui.backends.electrum.test",
            json!({"url":"tcp://127.0.0.1:1","proxy":false}),
            "proxy must be a string",
        ),
        (
            "ui.backends.bitcoinrpc.test",
            json!({"url":"http://127.0.0.1:1","config":[]}),
            "config must be an object",
        ),
        (
            "ui.backends.bitcoinrpc.test",
            json!({"url":"http://127.0.0.1:1","config":{"cookiefile":"~/.bitcoin/.cookie"},"proxy":"127.0.0.1:9050"}),
            "Bitcoin Core cookie files require a direct connection",
        ),
        (
            "ui.backends.bitcoinrpc.test",
            json!({"url":"http://127.0.0.1:1","birthday":"bad"}),
            "Invalid occurred_at/date value 'bad'",
        ),
    ] {
        let consent = probes::ProbeConsent::explicit(kind, &args, "book");
        let error = service
            .run(kind, &args, "book", None, Some(&consent))
            .unwrap_err();
        assert_eq!(error.code, "validation");
        assert_eq!(error.message, message);
    }
    assert!(gate.attempts().records.is_empty());
}

#[test]
fn oversized_probe_timeouts_refuse_before_connection() {
    let http = FakeProvider::new("{}").unwrap();
    let electrum = FakeElectrum::script(vec![
        (1, "{\"id\":1,\"result\":\"ready\"}\n".into()),
        (1, "{\"id\":2,\"result\":\"banner\"}\n".into()),
    ])
    .unwrap();
    let gate = gate(Offline::Online);
    let service = probes::Probes::new(gate.clone(), "fixture");
    for (kind, url) in [
        ("ui.backends.http.test", http.base()),
        ("ui.backends.electrum.test", electrum.url()),
    ] {
        let args = json!({"url":url,"timeout":u64::MAX});
        let proof = probes::ProbeConsent::explicit(kind, &args, "book");
        let result = service
            .run(kind, &args, "book", None, Some(&proof))
            .unwrap();
        assert_eq!(result["ok"], false);
    }
    assert!(gate.attempts().records.is_empty());
    assert!(http.requests().is_empty());
    assert!(electrum.requests().is_empty());
}

#[test]
fn core_listsinceblock_has_64_mib_budget_and_invalid_http_error_is_capped() {
    let large = "x".repeat(RESPONSE_LIMIT + 1);
    let server=FakeProvider::replies(vec![
        (200,json!({"result":large}).to_string()),
        (500,json!({"id":"kassiber-getblockchaininfo","result":null,"error":{"code":-1,"message":"x".repeat(65536)}}).to_string()),
    ]).unwrap();
    let config = backend(server.base(), false);
    let proof = Consent::explicit_trigger(config.request());
    let client = CoreClient::new(config, gate(Offline::Online), "fixture");
    assert_eq!(
        client
            .call(
                "listsinceblock",
                None,
                None,
                Some(&proof),
                Instant::now() + Duration::from_secs(10)
            )
            .unwrap()
            .as_str()
            .unwrap()
            .len(),
        RESPONSE_LIMIT + 1
    );
    assert_eq!(
        client
            .call("getblockchaininfo", None, None, Some(&proof), deadline())
            .unwrap_err()
            .message,
        "Bitcoin Core returned an invalid RPC error response"
    );
}

#[test]
fn detect_candidates_ignore_remote_configuration_and_refs_exclude_secrets() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("bitcoin.conf"),
        "rpcconnect=remote.invalid\nrpcuser=user\nrpcpassword=secret\n",
    )
    .unwrap();
    std::fs::write(root.path().join(".cookie"), "user:cookie-secret").unwrap();
    assert!(detection::candidates(root.path()).unwrap().is_empty());
    std::fs::write(
        root.path().join("bitcoin.conf"),
        "[regtest]\nrpcbind=[::1]:38333\nrpcuser=user\nrpcpassword=secret\n",
    )
    .unwrap();
    let candidates = detection::candidates(root.path()).unwrap();
    assert_eq!(candidates.len(), 2); // main cookie, regtest basic
    assert_eq!(candidates[1]["url"], "http://[::1]:38333");
    let reference = detection::credential_ref(&candidates[1]);
    let mut changed = candidates[1].clone();
    changed["password"] = json!("changed");
    assert_eq!(detection::credential_ref(&changed), reference);
    let gate = gate(Offline::Offline);
    for candidate in candidates {
        let config = Backend::new(&candidate, false).unwrap();
        let proof = Consent::explicit_trigger(config.request());
        assert_eq!(
            CoreClient::new(config, gate.clone(), "fixture")
                .call("getblockchaininfo", None, None, Some(&proof), deadline())
                .unwrap_err()
                .code,
            "network_egress_disabled"
        );
    }
    assert!(gate.ledger().snapshot(0, 2000).records.is_empty());
}

#[test]
fn invalid_batch_size_is_refused_before_transport() {
    for size in [json!(0), json!(-1), json!("bad")] {
        assert!(Backend::new(&json!({"url":"tcp://127.0.0.1:1","batch_size":size}), true).is_err());
    }
}

#[test]
fn saved_core_config_url_override_cannot_forward_saved_credentials() {
    let server = FakeProvider::new("{}").unwrap();
    let service = probes::Probes::new(gate(Offline::Online), "fixture");
    let args = json!({"backend":"fixture","config":{"url":server.base()}});
    let saved = json!({"name":"fixture","kind":"bitcoinrpc","url":"http://127.0.0.1:1","username":"saved","password":"private"});
    let kind = "ui.backends.bitcoinrpc.test";
    let grant = probes::ProbeConsent::explicit(kind, &args, "book");
    let result = service
        .run(kind, &args, "book", Some(saved), Some(&grant))
        .unwrap();
    assert_eq!(result["reachable"], false);
    assert!(result["error"]["message"]
        .as_str()
        .unwrap()
        .contains("needs an RPC login"));
    assert!(server.requests().is_empty());
}

#[test]
fn esplora_tip_hash_is_optional_canonical_and_consent_bound() {
    for (status, text, expected) in [
        (
            200,
            format!(" \n{}\t", "AB".repeat(32)),
            Some("ab".repeat(32)),
        ),
        (200, "00".repeat(31), None),
        (200, "gg".repeat(32), None),
        (404, "missing".into(), None),
    ] {
        let server = FakeProvider::replies(vec![(status, text)]).unwrap();
        let backend = backend(server.base(), false);
        let proof = Consent::explicit_trigger(backend.request());
        let http = HttpClient::new(backend, gate(Offline::Online), "test");
        assert_eq!(http.esplora_tip_hash(None, deadline()), None);
        assert!(server.requests().is_empty());
        assert_eq!(http.esplora_tip_hash(Some(&proof), deadline()), expected);
        assert_eq!(server.requests().len(), 1);
        assert!(server.requests()[0].starts_with("GET /blocks/tip/hash "));
    }
}
#[test]
fn backend_error_bodies_withhold_the_credentials_the_request_carried() {
    // A token straddling the 200-character cut, in raw, percent-encoded and
    // JSON-escaped spellings, and the proxy password the route would send.
    let token = "esplora+bearer/T0ken-qqqqqqqqqqqqqqqq";
    let body = format!(
        "{} {token} esplora%2Bbearer%2FT0ken-qqqqqqqqqqqqqqqq esplora+bearer\\/T0ken-qqqqqqqqqqqqqqqq",
        "x".repeat(190)
    );
    for auth in [
        json!({"token": token}),
        json!({"auth_header": format!("Bearer {token}")}),
    ] {
        let server = FakeProvider::script(vec![(401, vec![], body.clone())]).unwrap();
        let mut config = json!({"name": "fixture", "url": server.base()});
        for (key, value) in auth.as_object().unwrap() {
            config[key] = value.clone();
        }
        let backend = Backend::new(&config, false).unwrap();
        let proof = Consent::explicit_trigger(backend.request());
        let client = HttpClient::new(backend, gate(Offline::Online), "fixture");
        let error = client
            .get_json("blocks", Some(&proof), deadline())
            .unwrap_err();
        assert_eq!(
            error.message,
            format!(
                "HTTP 401 from backend for http://<redacted-host>: {} <redacted",
                "x".repeat(190)
            )
        );
        assert_eq!(server.requests().len(), 1);
    }
}
#[test]
fn backend_credential_forms_cover_config_passwords_proxies_and_extra_keys() {
    let backend = Backend::new(
        &json!({"name":"fixture","url":"http://127.0.0.1:1","rpcuser":"rpc","config_json":"{\"rpcpassword\":4242}",
                "tor_proxy":"socks5h://u:proxy%2Fpw@127.0.0.1:9050"}),
        false,
    )
    .unwrap();
    let forms = backend.credential_forms(&["extra-key-1"]);
    let text = "4242 rpc:4242 cnBjOjQyNDI= proxy/pw extra-key-1 rpc";
    assert_eq!(
        kassiber_credentials::withhold(text, &forms),
        "<redacted> <redacted> <redacted> <redacted> <redacted> rpc"
    );
    assert_eq!(
        backend.proxy_url().as_deref(),
        Some("socks5h://u:proxy%2Fpw@127.0.0.1:9050")
    );
}
#[test]
fn electrum_errors_withhold_backend_credentials() {
    let token = "electrum-config-T0ken-77";
    let server = FakeElectrum::script(vec![(
        1,
        format!("{{\"id\":1,\"error\":{{\"code\":1,\"message\":\"no {token}\"}}}}\n"),
    )])
    .unwrap();
    let config = Backend::new(
        &json!({"name":"fixture","url":server.url(),"token":token}),
        true,
    )
    .unwrap();
    let proof = Consent::explicit_trigger(config.request());
    let error = ElectrumClient::connect(config, &gate(Offline::Online), Some(proof), deadline())
        .err()
        .unwrap();
    assert_eq!(
        error.message,
        "Electrum call server.version failed (1): no <redacted>"
    );
}

/// A shared RPC port can make the `test` candidate reach a testnet4 node.
/// Discovery keeps only candidates whose node reports their own network, so
/// the reference a user saves never restores `test` for a testnet4 node.
#[test]
fn detect_drops_candidates_whose_node_follows_another_chain() {
    let node = |chain: &str| {
        vec![
            (200, json!({"result":{"chain":chain,"blocks":1,"headers":1,"pruned":false,"initialblockdownload":false}}).to_string()),
            (200, json!({"result":{"version":280000,"connections":8}}).to_string()),
            (200, json!({"result":[]}).to_string()),
            (200, json!({"result":"besthash"}).to_string()),
            (200, json!({"result":{"filter":"00"}}).to_string()),
            (200, json!({"result":{}}).to_string()),
        ]
    };
    // The `test` candidate is probed first, then `testnet4`; both reach the
    // same testnet4 node.
    let server = FakeProvider::replies([node("testnet4"), node("testnet4")].concat()).unwrap();
    let port = server.base().rsplit(':').next().unwrap().to_owned();
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("bitcoin.conf"),
        format!(
            "rpcuser=user\nrpcpassword=secret\n[main]\nrpcport=1\n[test]\nrpcport={port}\n[testnet4]\nrpcport={port}\n[regtest]\nrpcport=1\n[signet]\nrpcport=1\n"
        ),
    )
    .unwrap();
    let candidates = detection::candidates(root.path()).unwrap();
    let reference = |network: &str| {
        detection::credential_ref(candidates.iter().find(|c| c["network"] == network).unwrap())
    };
    let service = probes::Probes::new(gate(Offline::Online), "fixture");
    let found = service
        .detect(detection::candidates(root.path()).unwrap())
        .unwrap();
    let found = found["candidates"].as_array().unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["chain"], "testnet4");
    assert_eq!(found[0]["credential_ref"], json!(reference("testnet4")));
    assert_ne!(found[0]["credential_ref"], json!(reference("test")));
    assert_eq!(server.requests().len(), 12);
}

/// Notices arrive between answers, split over reads, and beside notices this
/// client did not ask for. Each names its script once and none is lost.
#[test]
fn a_live_connection_reports_every_changed_script_and_only_those() {
    let hash = |n: u8| format!("{n:02x}").repeat(32);
    let notice = |hash: &str| {
        json!({"method":"blockchain.scripthash.subscribe","params":[hash,"x"]}).to_string()
    };
    let late = notice(&hash(3));
    let (head, tail) = late.split_at(40);
    let server = FakeElectrum::script(vec![
        (
            1,
            format!("{}\n", json!({"id":1,"result":["fixture","1.4"]})),
        ),
        (
            2,
            format!(
                "{}\n{}\n{}\n{}\n{head}",
                json!({"id":2,"result":null}),
                notice(&hash(2)),
                json!({"id":3,"result":"s"}),
                json!({"method":"blockchain.headers.subscribe","params":[{"height":42}]}),
            ),
        ),
        (0, format!("{tail}\n")),
        (1, format!("{}\n", json!({"id":4,"result":null}))),
        (0, "not json\n".into()),
    ])
    .unwrap();
    let config = backend(server.url(), true);
    let grant = Consent::narrowly_scoped(config.request());
    let mut client =
        ElectrumClient::connect(config, &gate(Offline::Online), Some(grant), deadline()).unwrap();
    let statuses = client
        .subscribe_scripts(&[hash(1), hash(2)], Duration::from_secs(5), &|| Ok(()))
        .unwrap();
    assert_eq!(statuses, [Value::Null, json!("s")]);
    assert_eq!(client.next_change(deadline()).unwrap(), Some(hash(2)));
    client.ping(Duration::from_secs(5)).unwrap();
    assert_eq!(client.next_change(deadline()).unwrap(), Some(hash(3)));
    assert!(client.next_change(deadline()).is_err());
}

#[test]
fn core_batch_call_packs_read_only_rpcs_preserves_order_and_isolates_item_errors() {
    let calls_seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let seen = calls_seen.clone();
    let server = kassiber_net::test_support::HandledProvider::start(move |request| {
        let payload: Value = serde_json::from_slice(&request.body).unwrap();
        seen.lock().unwrap().push(payload.clone());
        let batch = payload.as_array().expect("JSON-RPC batch array");
        // Reply out of order, with a per-item -5 error on the middle slot.
        let mut replies = Vec::with_capacity(batch.len());
        for (idx, item) in batch.iter().enumerate().rev() {
            let id = item["id"].clone();
            let entry = if idx == 1 {
                json!({"id": id, "result": null, "error": {"code": -5, "message": "Invalid or non-wallet transaction id"}})
            } else {
                json!({"id": id, "result": {"method": item["method"], "slot": idx}, "error": null})
            };
            replies.push(entry);
        }
        (200, Value::Array(replies).to_string())
    })
    .unwrap();
    let config = backend(server.base(), false);
    let proof = Consent::explicit_trigger(config.request());
    let online_gate = gate(Offline::Online);
    let client = CoreClient::new(config.clone(), online_gate.clone(), "fixture");

    // Non-replay-safe or disallowed methods refuse before any transport.
    let refused = client
        .batch_call_checked(
            &[
                ("gettransaction", json!(["aa"])),
                ("importdescriptors", json!([[]])),
            ],
            Some("w"),
            Some(&proof),
            deadline(),
            &|| Ok(()),
        )
        .unwrap_err();
    assert_eq!(refused.code, "validation");
    assert!(calls_seen.lock().unwrap().is_empty());

    // Offline gate refuses before any transport.
    let offline_client = CoreClient::new(config, gate(Offline::Offline), "fixture");
    let offline_err = offline_client
        .batch_call_checked(
            &[
                ("gettransaction", json!(["aa"])),
                ("getblockheader", json!(["bb"])),
            ],
            Some("w"),
            Some(&proof),
            deadline(),
            &|| Ok(()),
        )
        .unwrap_err();
    assert_eq!(offline_err.code, "network_egress_disabled");
    assert!(calls_seen.lock().unwrap().is_empty());

    // Three read-only calls pack into one HTTP POST; out-of-order replies and
    // per-item RPC errors are matched back to their original slots.
    let results = client
        .batch_call_checked(
            &[
                ("gettransaction", json!(["tx0", true, true])),
                ("gettransaction", json!(["tx1", true, true])),
                ("getblockheader", json!(["blk0"])),
            ],
            Some("w"),
            Some(&proof),
            deadline(),
            &|| Ok(()),
        )
        .unwrap();
    assert_eq!(calls_seen.lock().unwrap().len(), 1);
    assert_eq!(results.len(), 3);
    assert_eq!(
        results[0].as_ref().unwrap(),
        &json!({"method": "gettransaction", "slot": 0})
    );
    assert!(results[1].as_ref().unwrap_err().message.contains("(-5)"));
    assert_eq!(
        results[2].as_ref().unwrap(),
        &json!({"method": "getblockheader", "slot": 2})
    );
}

#[test]
fn core_batch_call_bisects_oversized_responses() {
    let seen_sizes = std::sync::Arc::new(std::sync::Mutex::new(Vec::<usize>::new()));
    let seen = seen_sizes.clone();
    let pad = "x".repeat(200);
    let server = kassiber_net::test_support::HandledProvider::start(move |request| {
        let payload: Value = serde_json::from_slice(&request.body).unwrap();
        if let Some(batch) = payload.as_array() {
            seen.lock().unwrap().push(batch.len());
            let replies: Vec<Value> = batch
                .iter()
                .map(|item| {
                    json!({
                        "id": item["id"],
                        "result": {"tx": item["params"][0], "pad": pad},
                        "error": null
                    })
                })
                .collect();
            (200, Value::Array(replies).to_string())
        } else {
            seen.lock().unwrap().push(1);
            (
                200,
                json!({
                    "id": payload["id"],
                    "result": {"tx": payload["params"][0], "pad": pad},
                    "error": null
                })
                .to_string(),
            )
        }
    })
    .unwrap();
    let config = backend(server.base(), false);
    let proof = Consent::explicit_trigger(config.request());
    let client = CoreClient::new(config, gate(Offline::Online), "fixture");

    // Combined 2-item batch body (~500 bytes) exceeds the 300-byte cap and
    // hits `kassiber_net::Error::ResponseTooLarge`; batching must bisect into
    // two singleton calls and return both results in order.
    let results = client
        .batch_call_checked_with_cap(
            &[
                ("gettransaction", json!(["tx0", true, true])),
                ("gettransaction", json!(["tx1", true, true])),
            ],
            Some("w"),
            Some(&proof),
            deadline(),
            300,
            &|| Ok(()),
        )
        .unwrap();
    assert_eq!(*seen_sizes.lock().unwrap(), vec![2, 1, 1]);
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].as_ref().unwrap()["tx"], "tx0");
    assert_eq!(results[1].as_ref().unwrap()["tx"], "tx1");
}

#[test]
fn core_search_reads_each_folder_and_follows_a_moved_datadir() {
    let temp = tempfile::tempdir().unwrap();
    let (first, second, drive) = (
        temp.path().join("first"),
        temp.path().join("second"),
        temp.path().join("drive"),
    );
    for dir in [&first, &second, &drive] {
        std::fs::create_dir(dir).unwrap();
    }
    std::fs::write(first.join(".cookie"), "__cookie__:a").unwrap();
    std::fs::write(drive.join(".cookie"), "__cookie__:b").unwrap();
    std::fs::write(
        second.join("bitcoin.conf"),
        format!("rpcport=8339\ndatadir={}\n", drive.display()),
    )
    .unwrap();
    let found = detection::search_in(&[first.clone(), second.clone()]).unwrap();
    let cookies: Vec<_> = found.iter().map(|c| c["cookiefile"].clone()).collect();
    assert_eq!(
        cookies,
        [json!(first.join(".cookie")), json!(drive.join(".cookie"))]
    );
    // One login configured in both folders is one candidate.
    for dir in [&first, &second] {
        std::fs::write(
            dir.join("bitcoin.conf"),
            "[main]\nrpcuser=u\nrpcpassword=p\n[test]\nrpcconnect=node.example\n",
        )
        .unwrap();
    }
    let dirs = [first, second.clone()];
    let basic = || -> Vec<Value> {
        let mut found = detection::search_in(&dirs).unwrap();
        found.retain(|c| c["auth_source"] == "basic" && c["network"] == "main");
        found
    };
    assert_eq!(basic().len(), 1);
    // An outdated password in one folder must not hide the working one.
    std::fs::write(
        second.join("bitcoin.conf"),
        "[main]\nrpcuser=u\nrpcpassword=current\n",
    )
    .unwrap();
    let both = basic();
    assert_eq!(both.len(), 2);
    assert_eq!(both[1]["password"], "current");
    assert_ne!(
        detection::credential_ref(&both[0]),
        detection::credential_ref(&both[1])
    );
}
