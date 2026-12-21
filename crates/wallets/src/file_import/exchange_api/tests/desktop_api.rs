//! The desktop exchange connection (Rust only): the explicit key check over
//! the signed loopback fakes, and the provider wallet a new connection gets.
use super::*;
use kassiber_net::{Ledger, Offline};
use kassiber_store::rusqlite::types::ValueRef;

fn gate(offline: Arc<AtomicBool>) -> Gate {
    Gate::new(
        move || {
            if offline.load(Ordering::SeqCst) {
                Offline::Offline
            } else {
                Offline::Online
            }
        },
        Ledger::default(),
    )
}

/// A fresh book as `loopback::run` prepares it: EUR and a BTC account.
fn book() -> Connection {
    let conn = crate::file_import::tests::fixture();
    conn.execute_batch("UPDATE profiles SET fiat_currency='EUR';
        INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at) VALUES('treasury','ws','p','treasury','Treasury','asset','BTC','fixed');").unwrap();
    conn
}

/// One check on a fresh book; returns its result and every table's rows.
fn check(backend: &Json, consent: bool, offline: bool) -> (Result<Py, AppError>, Vec<String>) {
    let conn = book();
    let before = tables(&conn);
    let result = desktop::probe(
        &conn,
        backend,
        &gate(Arc::new(AtomicBool::new(offline))),
        "test",
        &mut |route| consent.then(|| Consent::explicit_trigger(route.request())),
    );
    // A check writes nothing, whatever it answers.
    assert_eq!(tables(&conn), before);
    (result, before)
}

/// Every row of every table, as text.
fn tables(conn: &Connection) -> Vec<String> {
    let names: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let mut rows = vec![];
    for name in names {
        let mut statement = conn.prepare(&format!("SELECT * FROM \"{name}\"")).unwrap();
        let width = statement.column_count();
        let mut found: Vec<String> = statement
            .query_map([], |r| {
                Ok((0..width)
                    .map(|i| match r.get_ref(i).unwrap() {
                        ValueRef::Text(text) => String::from_utf8_lossy(text).into_owned(),
                        other => format!("{other:?}"),
                    })
                    .collect::<Vec<_>>()
                    .join("|"))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        found.sort();
        rows.extend(found.into_iter().map(|row| format!("{name}:{row}")));
    }
    rows
}

fn targets(fake: &loopback::Fake) -> Vec<String> {
    fake.seen
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.target.split('?').next().unwrap().to_owned())
        .collect()
}

const BINANCE_READ_ONLY: &str = r#"{"ipRestrict":false,"createTime":1700000000000,"enableReading":true,"enableWithdrawals":false,"enableInternalTransfer":false,"enableMargin":false,"enableFutures":false,"permitsUniversalTransfer":false,"enableVanillaOptions":false,"enableFixApiTrade":false,"enableFixReadOnly":true,"enableSpotAndMarginTrading":false,"enablePortfolioMarginTrading":false}"#;

fn binance(restrictions: &'static str) -> loopback::Fake {
    serve("binance", move |_, _, _| (200, restrictions.to_owned()))
}

#[test]
fn kraken_check_signs_the_first_page_of_both_histories() {
    let fake = serve("kraken", |o, _, t| kraken_page(o, t));
    let (result, _) = check(&backend("kraken", &fake.url), true, false);
    let result = result.unwrap();
    assert_eq!(at(&result, "exchange"), &s("kraken"));
    assert_eq!(at(&result, "ok"), &Py::Bool(true));
    // Kraken does not say what else a key may do.
    assert_eq!(at(&result, "read_only"), &Py::Null);
    let seen = fake.seen.lock().unwrap().clone();
    assert!(seen.iter().all(|r| r.signed), "{seen:?}");
    assert_eq!(
        seen.iter()
            .map(|r| {
                let (path, body) = r.target.split_once('?').unwrap();
                format!("{path} {}", body.rsplit_once('&').unwrap().1)
            })
            .collect::<Vec<_>>(),
        ["/0/private/TradesHistory ofs=0", "/0/private/Ledgers ofs=0"]
    );
}

#[test]
fn kraken_preview_recovers_on_the_throttled_page_without_restarting() {
    let fake = serve("kraken", |n, _, target| {
        if n == 1 {
            return (
                200,
                json!({"error":["EAPI:Rate limit exceeded"]}).to_string(),
            );
        }
        kraken_page(n, target)
    });
    let conn = book();
    let before = tables(&conn);
    let preview = desktop::preview(
        &conn,
        &backend("kraken", &fake.url),
        &gate(online()),
        "test",
        &mut |route| Some(Consent::explicit_trigger(route.request())),
    )
    .unwrap();
    assert!(truthy(at(&preview, "preview_token")));
    assert_eq!(tables(&conn), before);
    let seen = fake.seen.lock().unwrap();
    let requests: Vec<_> = seen
        .iter()
        .map(|r| {
            assert!(r.signed);
            let (path, body) = r.target.split_once('?').unwrap();
            let (nonce, form) = body.split_once('&').unwrap();
            (path, nonce, form)
        })
        .collect();
    assert_eq!(requests.len(), 4);
    assert_eq!(requests[1].0, "/0/private/Ledgers");
    assert_eq!(
        (requests[1].0, requests[1].2),
        (requests[2].0, requests[2].2)
    );
    assert!(requests.windows(2).all(|pair| pair[0].1 < pair[1].1));
}

/// An ETH amount finer than the book can hold rules out crypto. The
/// preview must still be able to offer Bitcoin using the same snapshot,
/// even if record construction (rather than the parser) found the issue.
#[test]
fn exchange_preview_reuses_the_history_for_bitcoin_after_a_precision_refusal() {
    let fine = "0.000000000001";
    let time = "2024-02-01T10:00:00.000Z";
    let coinbase = vec![
        (
            "/v2/accounts",
            json!({"data":[{"id":"eth","currency":{"code":"ETH","type":"crypto"}}],"pagination":{"next_uri":null}}),
        ),
        (
            "/v2/accounts/eth/transactions",
            json!({"data":[{
            "id":"a","type":"receive","created_at":time,"status":"completed",
            "amount":{"amount":fine,"currency":"ETH"}
        }],"pagination":{"next_uri":null}}),
        ),
    ];
    let bitpanda = vec![
        (
            "/v1/api-keys/current",
            json!({"data":{"scopes":["trading","transaction"]}}),
        ),
        (
            "/v1/assets",
            json!({"has_next_page":false, "data":[
                {"id":"b","symbol":"BTC","type":"crypto"},{"id":"e","symbol":"ETH","type":"crypto"}
            ]}),
        ),
        (
            "/v1/currencies",
            json!({"data":[{"id":"eur","symbol":"EUR"}]}),
        ),
        (
            "/v1/operations",
            json!({"has_next_page":false,"data":[{
                "operation_id":"op","operation_type":"DEPOSIT","transactions":[{
                    "transaction_id":"tx","asset_amount":{"asset_id":"e","value":fine},
                    "flow":"INCOMING","credited_at":time,"status":"BOOKED_BALANCE_CHANGED"
                }]
            }]}),
        ),
    ];
    let bitstamp = vec![(
        "/api/v2/user_transactions/",
        json!([{
            "id":1, "type":"0","datetime":"2024-02-01 10:00:00","eth":fine,"fee":"0.00"
        }]),
    )];
    let bitvavo = vec![(
        "/v2/account/history",
        json!({"currentPage":1,"totalPages":1,"items":[{
            "transactionId":"tx","type":"deposit","executedAt":time,"receivedCurrency":"ETH","receivedAmount":fine
        }]}),
    )];
    for (kind, pages) in [
        ("coinbase", coinbase),
        ("bitpanda", bitpanda),
        ("bitstamp", bitstamp),
        ("bitvavo", bitvavo),
    ] {
        let expected = pages.iter().map(|(path, _)| *path).collect::<Vec<_>>();
        let fake = serve(kind, move |_, _, target| {
            let path = target.split('?').next().unwrap();
            match pages.iter().find(|(p, _)| *p == path) {
                Some((_, body)) => (200, body.to_string()),
                None => (404, "{}".to_owned()),
            }
        });
        let conn = book();
        let before = tables(&conn);
        let preview = |consent: bool, offline| {
            desktop::preview(
                &conn,
                &backend(kind, &fake.url),
                &gate(Arc::new(AtomicBool::new(offline))),
                "test",
                &mut |route| consent.then(|| Consent::explicit_trigger(route.request())),
            )
        };
        assert_eq!(
            preview(false, false).unwrap_err().code,
            "interaction_required",
            "{kind}"
        );
        assert_eq!(
            preview(true, true).unwrap_err().code,
            "network_egress_disabled",
            "{kind}"
        );
        assert!(targets(&fake).is_empty(), "{kind}");
        let result = preview(true, false).unwrap_or_else(|e| panic!("{kind}: {e:?}"));
        assert_eq!(
            at(&result, "bitcoin_only"),
            &Py::Bool(true),
            "{kind}: {result:?}"
        );
        assert_eq!(
            at(&result, "choice"),
            &Py::Bool(false),
            "{kind}: {result:?}"
        );
        assert!(truthy(at(&result, "crypto_error")), "{kind}: {result:?}");
        assert!(truthy(at(&result, "preview_token")), "{kind}: {result:?}");
        assert_eq!(targets(&fake), expected, "{kind}");
        assert_eq!(tables(&conn), before);
    }
}

#[test]
fn binance_rebuilds_signed_queries_and_respects_bans_and_clock_errors() {
    let fake = serve("binance", |n, _, _| match n {
        0 => (503, "{}".into()),
        1 => (400, r#"{"code":-1003,"msg":"slow down"}"#.into()),
        _ => (200, BINANCE_READ_ONLY.into()),
    });
    check(&backend("binance", &fake.url), true, false)
        .0
        .unwrap();
    let seen = fake.seen.lock().unwrap();
    assert_eq!(seen.len(), 3);
    assert!(seen.iter().all(|r| r.signed));
    assert!(seen.windows(2).all(|rs| rs[0].target != rs[1].target));
    for (status, code, kind) in [
        (418, -1003, "rate_limited"),
        (400, -1021, "auth_error"),
        (200, -2015, "auth_error"),
    ] {
        let fake = serve("binance", move |_, _, _| {
            (
                status,
                json!({"code":code,"msg":"private reason"}).to_string(),
            )
        });
        let error = check(&backend("binance", &fake.url), true, false)
            .0
            .unwrap_err();
        assert_eq!(error.code, kind);
        assert!(!format!("{error:?}").contains("private reason"));
        assert_eq!(fake.seen.lock().unwrap().len(), 1);
    }
}

#[test]
fn binance_check_accepts_only_read_only_keys() {
    let fake = binance(BINANCE_READ_ONLY);
    let result = check(&backend("binance", &fake.url), true, false)
        .0
        .unwrap();
    assert_eq!(at(&result, "read_only"), &Py::Bool(true));
    let seen = fake.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].signed, "{seen:?}");
    assert_eq!(targets(&fake), ["/sapi/v1/account/apiRestrictions"]);

    for (restrictions, refused) in [
        (
            r#"{"enableReading":true,"enableWithdrawals":true,"enableSpotAndMarginTrading":true}"#,
            vec!["enableSpotAndMarginTrading", "enableWithdrawals"],
        ),
        (
            r#"{"enableReading":true,"permitsUniversalTransfer":true}"#,
            vec!["permitsUniversalTransfer"],
        ),
        // A flag Binance adds later counts as a write until Kassiber knows it.
        (
            r#"{"enableReading":true,"enableSomethingNew":true}"#,
            vec!["enableSomethingNew"],
        ),
    ] {
        let fake = binance(restrictions);
        let error = check(&backend("binance", &fake.url), true, false)
            .0
            .unwrap_err();
        assert_eq!(error.code, "auth_error", "{restrictions}");
        assert_eq!(
            error.details.as_ref().map(|d| at(d, "permissions").clone()),
            Some(Py::List(refused.into_iter().map(s).collect())),
            "{restrictions}"
        );
    }
    for restrictions in [
        r#"{"enableReading":false}"#,
        r#"{"enableReading":"true"}"#,
        r#"{}"#,
    ] {
        let error = check(&backend("binance", &binance(restrictions).url), true, false)
            .0
            .unwrap_err();
        assert_eq!(error.code, "auth_error", "{restrictions}");
        assert!(error.message.contains("cannot read"), "{restrictions}");
    }
    let error = check(&backend("binance", &binance("[]").url), true, false)
        .0
        .unwrap_err();
    assert_eq!(error.code, "protocol_error");
}

/// Bitpanda's documented shapes: one BTC crypto asset, EUR, one operation.
fn bitpanda(key: (u16, &'static str)) -> loopback::Fake {
    serve("bitpanda", move |_, _, target| {
        match target.split('?').next().unwrap() {
            "/v1/api-keys/current" => (key.0, key.1.to_owned()),
            "/v1/currencies" => (
                200,
                r#"{"data":[{"id":"b88b8466-efe3-11eb-b56f-0691764446a7","symbol":"EUR"}]}"#.into(),
            ),
            "/v1/operations" => (
                200,
                r#"{"data":[],"self_cursor":"","next_cursor":null,"has_next_page":false}"#.into(),
            ),
            _ => (404, r#"{"error":{"code":"not_found"}}"#.into()),
        }
    })
}

#[test]
fn bitpanda_check_refuses_trading_keys_then_reads_with_both_scopes() {
    let fake = bitpanda((
        200,
        r#"{"data":{"scopes":["TRADING","TRANSACTION","balance"]}}"#,
    ));
    let result = check(&backend("bitpanda", &fake.url), true, false)
        .0
        .unwrap();
    assert_eq!(at(&result, "read_only"), &Py::Bool(true));
    let seen: Vec<String> = fake
        .seen
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.target.clone())
        .collect();
    assert_eq!(
        seen,
        [
            "/v1/api-keys/current",
            "/v1/currencies",
            "/v1/operations?page_size=1"
        ]
    );
    for key in [
        (
            200,
            r#"{"data":{"scopes":["trading","transaction","trading-write"]}}"#,
        ),
        (401, r#"{"error":{"code":"invalid_api_key"}}"#),
    ] {
        let fake = bitpanda(key);
        let error = check(&backend("bitpanda", &fake.url), true, false)
            .0
            .unwrap_err();
        assert_eq!(error.code, "auth_error");
        assert_eq!(targets(&fake), ["/v1/api-keys/current"]);
    }
}

/// The Coinos check: the local token check, one payment, then `/me`, which
/// the read-only token must be refused; a token that reads it can spend.
#[test]
fn coinos_check_reads_one_payment_and_proves_the_token_cannot_spend() {
    let coinos = |me: u16| {
        serve("coinos", move |_, _, target| match target {
            "/payments?limit=1" => (
                200,
                r#"{"payments":[],"count":0,"incoming":{},"outgoing":{}}"#.into(),
            ),
            "/me" if me == 200 => (200, r#"{"username":"me"}"#.into()),
            _ => (me, "Unauthorized".into()),
        })
    };
    let fake = coinos(401);
    let result = check(&backend("coinos", &fake.url), true, false).0.unwrap();
    assert_eq!(at(&result, "read_only"), &Py::Bool(true));
    let seen: Vec<String> = fake
        .seen
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.target.clone())
        .collect();
    assert_eq!(seen, ["/payments?limit=1", "/me"]);
    assert!(fake.seen.lock().unwrap().iter().all(|r| r.signed));
    let fake = coinos(200);
    let error = check(&backend("coinos", &fake.url), true, false)
        .0
        .unwrap_err();
    assert_eq!(error.code, "auth_error");
    assert!(error.message.contains("can spend"), "{}", error.message);
    // The main token is refused before any request.
    let fake = coinos(401);
    let mut main = backend("coinos", &fake.url);
    main["token"] = json!(loopback::jwt(
        r#"{"id":"5f0c3a2e-8d1b-4c6e-9a7f-2b4d6e8f0a1c"}"#
    ));
    let error = check(&main, true, false).0.unwrap_err();
    assert!(error.message.contains("can spend"), "{}", error.message);
    assert!(fake.seen.lock().unwrap().is_empty());
}

#[test]
fn checks_need_consent_an_open_gate_and_credentials() {
    for kind in [
        "kraken",
        "coinbase",
        "binance",
        "bitpanda",
        "bitvavo",
        "bitstamp",
        "bitfinex",
        "bitcoinde",
        "coinos",
    ] {
        let fake = serve(kind, |_, _, _| (500, "{}".into()));
        let refused = check(&backend(kind, &fake.url), false, false)
            .0
            .unwrap_err();
        assert_eq!(refused.code, "interaction_required", "{kind}");
        let offline = check(&backend(kind, &fake.url), true, true).0.unwrap_err();
        assert_eq!(offline.code, "network_egress_disabled", "{kind}");
        let mut missing = backend(kind, &fake.url);
        missing["token"] = json!(" ");
        let missing = check(&missing, true, false).0.unwrap_err();
        assert_eq!(missing.code, "config_error", "{kind}");
        assert!(fake.seen.lock().unwrap().is_empty(), "{kind}");
    }
    // Only an exchange backend is checked.
    let mut esplora = backend("kraken", "http://127.0.0.1:9");
    esplora["kind"] = json!("esplora");
    assert_eq!(
        check(&esplora, true, false).0.unwrap_err().code,
        "validation"
    );
}

#[test]
fn checks_withhold_an_echoed_key_and_secret() {
    for kind in [
        "kraken",
        "coinbase",
        "binance",
        "bitpanda",
        "bitvavo",
        "bitstamp",
        "bitfinex",
        "bitcoinde",
        "coinos",
    ] {
        let stored = backend(kind, "http://127.0.0.1:9");
        // The secret as the backend stores it (Kraken's is base64; Coinos's
        // is its read-only token). Bitpanda has none: it authenticates with
        // the key alone.
        let secret = stored["auth_header"]
            .as_str()
            .or_else(|| stored["token"].as_str().filter(|_| kind == "coinos"))
            .unwrap_or(loopback::KEY)
            .to_owned();
        let echoed = secret.clone();
        let fake = serve(kind, move |_, _, _| {
            (
                401,
                if kind == "bitvavo" {
                    // Bitvavo's error shape: a code and a message.
                    json!({"errorCode": 309, "error": format!("bad {} {echoed}", loopback::KEY)})
                } else {
                    json!({"error": {"code": format!("bad {} {echoed}", loopback::KEY)}, "msg": loopback::KEY})
                }
                .to_string(),
            )
        });
        let error = check(&backend(kind, &fake.url), true, false).0.unwrap_err();
        let shown = kassiber_pyjson::dumps(&error.envelope(None), &Default::default()).unwrap();
        assert!(!shown.contains(loopback::KEY), "{kind}: {shown}");
        assert!(!shown.contains(&secret), "{kind}: {shown}");
        assert!(!shown.contains("bad "), "{kind}: {shown}");
        assert!(!error.retryable, "{kind}: {shown}");
    }

    // Kraken also returns errors with HTTP 200. Its details keep the
    // reason while withholding the secret, which is never sent on the wire.
    let secret = backend("kraken", "")["auth_header"]
        .as_str()
        .unwrap()
        .to_owned();
    let echoed = secret.clone();
    let fake = serve("kraken", move |_, _, _| {
        (
            200,
            json!({"error":[format!("EAPI:Invalid signature {echoed}")]}).to_string(),
        )
    });
    let error = check(&backend("kraken", &fake.url), true, false)
        .0
        .unwrap_err();
    assert_eq!(error.code, "auth_error");
    assert_eq!(
        at(error.details.as_ref().unwrap(), "kraken_errors"),
        &Py::List(vec![s("EAPI:Invalid signature <redacted>")])
    );
}

#[test]
fn a_new_connection_wallet_is_the_one_the_cli_sync_creates() {
    let identity = Identity {
        ids: vec!["00000000-0000-4000-8000-0000000000aa".into()],
        timestamp: "2026-11-08T12:00:00Z".into(),
    };
    // The CLI: `wallets sync-kraken` creates the Kraken wallet on its first
    // run (its first identity), then imports.
    let fake = serve("kraken", |o, _, t| kraken_page(o, t));
    let cli = book();
    let cli_ids = Identity {
        ids: (0..16)
            .map(|n| format!("00000000-0000-4000-8000-{:012x}", 0xaa + n))
            .collect(),
        timestamp: identity.timestamp.clone(),
    };
    let gate = gate(online());
    execute(
        &cli,
        "p",
        "",
        &backend("kraken", &fake.url),
        "kraken",
        &gate,
        "test",
        &mut |route| Some(Consent::explicit_trigger(route.request())),
        Some(&cli_ids),
    )
    .unwrap();
    // The desktop: the connection creates that wallet, then its sync imports
    // with the identities that follow.
    let desktop_conn = book();
    let wallet = desktop::create_wallet(
        &desktop_conn,
        "p",
        "Kraken",
        "kraken",
        "fixture",
        Some(&identity),
    )
    .unwrap();
    assert_eq!(wallet.id, identity.ids[0]);
    let rest = Identity {
        ids: cli_ids.ids[1..].to_vec(),
        timestamp: identity.timestamp.clone(),
    };
    execute(
        &desktop_conn,
        "p",
        &wallet.id,
        &backend("kraken", &fake.url),
        "kraken",
        &gate,
        "test",
        &mut |route| Some(Consent::explicit_trigger(route.request())),
        Some(&rest),
    )
    .unwrap();
    // Each fixture stamps its own creation time on the migration audits.
    let rows = |conn: &Connection| -> Vec<String> {
        tables(conn)
            .into_iter()
            .filter(|row| !row.starts_with("schema_migration_audits:"))
            .collect()
    };
    let (desktop_rows, cli_rows) = (rows(&desktop_conn), rows(&cli));
    assert!(cli_rows.iter().any(|row| row.starts_with("transactions:")));
    let only = |a: &[String], b: &[String]| -> Vec<String> {
        a.iter().filter(|row| !b.contains(row)).cloned().collect()
    };
    assert_eq!(
        (
            only(&desktop_rows, &cli_rows),
            only(&cli_rows, &desktop_rows)
        ),
        (vec![], vec![])
    );
    assert_eq!(
        count(
            &cli,
            "SELECT count(*) FROM wallets WHERE label='Kraken' AND config_json='{\"backend\": \"fixture\"}'"
        ),
        1
    );
}

#[test]
fn sync_targets_are_the_profiles_exchange_wallets() {
    let conn = book();
    for (kind, label) in [("bitpanda", "Bitpanda"), ("kraken", "Kraken 2")] {
        desktop::create_wallet(&conn, "p", label, kind, &format!("{kind}-b"), None).unwrap();
    }
    // A chain wallet that names a backend is no exchange connection either.
    conn.execute_batch(
        r#"INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
            ('chain-backend','ws','p','Chain','descriptor','{"backend": "kraken-b"}','2025-01-01');"#,
    )
    .unwrap();
    let listed: Vec<_> = desktop::targets(&conn, "p")
        .unwrap()
        .into_iter()
        .map(|t| (t.label, t.kind, t.backend))
        .collect();
    assert_eq!(
        listed,
        [
            (
                "Bitpanda".into(),
                "bitpanda".into(),
                Some("bitpanda-b".into())
            ),
            ("Kraken 2".into(), "kraken".into(), Some("kraken-b".into())),
        ]
    );
    assert!(desktop::targets(&conn, "q").unwrap().is_empty());
    let target = desktop::sync_target(&conn, "p", "kraken 2").unwrap();
    assert_eq!(
        (target.kind.as_str(), target.label.as_str()),
        ("kraken", "Kraken 2")
    );
    // Neither the fixture's custom wallet nor the chain wallet with a
    // backend is an exchange connection.
    for label in ["Source", "Chain"] {
        let error = desktop::sync_target(&conn, "p", label).err().unwrap();
        assert_eq!(error.code, "validation", "{label}");
        assert!(
            error.message.ends_with("is not an exchange API connection"),
            "{}",
            error.message
        );
    }
    assert_eq!(
        desktop::create_wallet(&conn, "p", "X", "esplora", "b", None)
            .err()
            .unwrap()
            .code,
        "validation"
    );
}

/// A wallet of an exchange kind that imports a file (the Bitvavo or Binance
/// CSV, or a Kraken wallet with a source file) is not an API connection
/// until the user attaches a backend to it: its sync stays the file's.
#[test]
fn file_wallets_of_an_exchange_kind_are_api_connections_only_once_attached() {
    let conn = book();
    conn.execute_batch(
        r#"INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
            ('csv-bitvavo','ws','p','Bitvavo','bitvavo','{"source_format": "bitvavo_csv"}','2025-01-01'),
            ('csv-binance','ws','p','Binance','binance','{"source_format": "binance_supplemental_csv"}','2025-01-01'),
            ('file-kraken','ws','p','Kraken file','kraken','{"source_file": "k.csv", "source_format": "csv"}','2025-01-01'),
            ('hybrid-kraken','ws','p','Kraken both','kraken','{"backend": "kraken-b", "source_file": "k.csv", "source_format": "csv"}','2025-01-01'),
            ('custom-backend','ws','p','Custom','custom','{"backend": "kraken-b"}','2025-01-01');"#,
    )
    .unwrap();
    // The configured source decides, for any exchange kind: a backend makes
    // an API connection (beside a file, too); a file alone does not, and a
    // backend on a non-exchange kind does not either.
    let listed: Vec<String> = desktop::targets(&conn, "p")
        .unwrap()
        .into_iter()
        .map(|t| t.label)
        .collect();
    assert_eq!(listed, ["Kraken both"]);
    for label in ["Bitvavo", "Binance", "Kraken file"] {
        let error = desktop::sync_target(&conn, "p", label).err().unwrap();
        assert_eq!(error.code, "validation", "{label}");
        assert!(
            error.message.contains("no exchange API key attached"),
            "{}",
            error.message
        );
    }
    // Attaching keeps the file source and adds the backend.
    let wallet = desktop::attach_backend(&conn, "p", "Bitvavo", "bitvavo", "bitvavo-main").unwrap();
    assert_eq!(wallet.label, "Bitvavo");
    let config: String = conn
        .query_row(
            "SELECT config_json FROM wallets WHERE id='csv-bitvavo'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let config: Json = serde_json::from_str(&config).unwrap();
    assert_eq!(config["backend"], json!("bitvavo-main"));
    assert_eq!(config["source_format"], json!("bitvavo_csv"));
    let target = desktop::sync_target(&conn, "p", "Bitvavo").unwrap();
    assert_eq!(target.backend.as_deref(), Some("bitvavo-main"));
    // Only a wallet of the same exchange, without a backend yet.
    for (wallet, kind, code) in [
        ("Binance", "bitvavo", "validation"),
        ("Bitvavo", "bitvavo", "conflict"),
        ("Source", "bitvavo", "validation"),
    ] {
        let error = desktop::attach_backend(&conn, "p", wallet, kind, "x")
            .err()
            .unwrap();
        assert_eq!(error.code, code, "{wallet}");
    }
}

/// The Coinos setup's discover reads the whole payment list once, as the
/// sync maps it, and writes nothing; the main token, no consent or offline
/// mode make no request (docs/reference/coinos.md#desktop-setup).
#[test]
fn coinos_history_reads_the_list_once_and_never_with_the_main_token() {
    const REGTEST: &str =
        include_str!("../../../../../../docs/exchanges/samples/coinos/payments.json");
    let fake = serve("coinos", |_, _, target| match target {
        "/payments" => (200, REGTEST.into()),
        _ => (404, "{}".into()),
    });
    let read = |backend: &Json, consent: bool, offline: bool| {
        let conn = book();
        let before = tables(&conn);
        let result = desktop::history(
            &conn,
            backend,
            "ui.connections.coinos.discover",
            &gate(Arc::new(AtomicBool::new(offline))),
            "test",
            &mut |route| consent.then(|| Consent::explicit_trigger(route.request())),
        );
        assert_eq!(tables(&conn), before);
        result
    };
    let (records, skipped) = read(&backend("coinos", &fake.url), true, false).unwrap();
    assert_eq!(records.len(), 17);
    assert_eq!(
        skipped.map(|s| kassiber_pyjson::dumps(&s, &Default::default()).unwrap()),
        Some(r#"{"unconfirmed_payments": 0}"#.to_owned())
    );
    let refs = crate::coinos_setup::api_refs(&records);
    let networks: Vec<&str> = refs.iter().map(|r| r.network).collect();
    assert_eq!(networks.iter().filter(|n| **n == "bitcoin").count(), 2);
    assert_eq!(networks.iter().filter(|n| **n == "liquid").count(), 2);
    let seen: Vec<String> = fake
        .seen
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.target.clone())
        .collect();
    assert_eq!(seen, ["/payments"]);
    fake.seen.lock().unwrap().clear();
    let mut main = backend("coinos", &fake.url);
    main["token"] = json!(loopback::jwt(
        r#"{"id":"5f0c3a2e-8d1b-4c6e-9a7f-2b4d6e8f0a1c"}"#
    ));
    assert!(read(&main, true, false)
        .unwrap_err()
        .message
        .contains("can spend"));
    assert!(desktop::coinos_read_only(main["token"].as_str().unwrap()).is_err());
    assert!(desktop::coinos_read_only(&loopback::coinos_token()).is_ok());
    let refused = read(&backend("coinos", &fake.url), false, false).unwrap_err();
    assert_eq!(refused.code, "interaction_required");
    let offline = read(&backend("coinos", &fake.url), true, true).unwrap_err();
    assert_eq!(offline.code, "network_egress_disabled");
    assert!(fake.seen.lock().unwrap().is_empty());
}

/// No exchange key or token leaves in the clear for another machine: plain
/// `http://` to a LAN or internet host, or through a proxy on another machine,
/// is refused by the sync and by the desktop check before any request. This
/// computer and `.onion` through a local proxy stay open. The routes are a
/// classifier table; every exchange's sync and check then refuse one route of
/// each kind and let one local route through. Every call is without consent,
/// so a broken guard fails on the code, never on the wire.
#[test]
fn keys_never_travel_over_plain_http_to_another_machine() {
    use kassiber_net::{plain_http_hop, PlainHttpHop::*};
    let local_tor = "socks5h://127.0.0.1:9050";
    let lan_tor = "socks5h://192.168.1.5:9050";
    for (url, proxy, hop) in [
        ("http://192.168.1.20:3000", None, Some(Target)),
        ("http://Exchange.Example/api", None, Some(Target)),
        ("http://[fd00::1]:8080", None, Some(Target)),
        ("http://192.168.1.20:3000", Some(local_tor), Some(Target)),
        (
            "http://exchangeabcdefghij.onion",
            Some(lan_tor),
            Some(Proxy),
        ),
        ("http://127.0.0.1:9", Some(lan_tor), Some(Proxy)),
        (
            "http://exchangeabcdefghij.onion",
            Some("192.168.1.5:9050"),
            Some(Proxy),
        ),
        ("http://127.0.0.1:9", None, None),
        ("http://[::ffff:127.0.0.1]:9", None, None),
        ("http://localhost:9", None, None),
        ("http://exchangeabcdefghij.onion", Some(local_tor), None),
        (
            "http://exchangeabcdefghij.onion",
            Some("127.0.0.1:9050"),
            None,
        ),
        ("https://192.168.1.20:3000", Some(lan_tor), None),
    ] {
        assert_eq!(plain_http_hop(url, proxy), hop, "{url} {proxy:?}");
    }
    let stored = |kind: &str, url: &str, proxy: Option<&str>| {
        let mut stored = backend(kind, url);
        if let Some(proxy) = proxy {
            stored["tor_proxy"] = json!(proxy);
        }
        stored
    };
    // One book for every call: a refusal writes nothing.
    let conn = book();
    let gate = gate(Arc::default());
    let check = |stored: &Json| desktop::probe(&conn, stored, &gate, "test", &mut |_| None);
    for exchange in contract::registry::EXCHANGES {
        let kind = exchange.kind;
        // The fixture's wallet takes the exchange's kind (`exchange::require_kind`).
        conn.execute("UPDATE wallets SET kind=? WHERE label='Source'", [kind])
            .unwrap();
        let before = tables(&conn);
        for (url, proxy, route) in [
            ("http://192.168.1.20:3000", None, "to another machine"),
            (
                "http://exchangeabcdefghij.onion",
                Some(lan_tor),
                "through a proxy on another machine",
            ),
        ] {
            let stored = stored(kind, url, proxy);
            let sync = loopback::sync(&conn, &stored, kind, "Source", false, Arc::default());
            for error in [sync.unwrap_err(), check(&stored).unwrap_err()] {
                assert_eq!(error.code, "plain_http_refused", "{kind} {url} {proxy:?}");
                assert!(
                    error.message.contains(route),
                    "{kind} {url}: {}",
                    error.message
                );
                // Diagnostics keep the message: it names no host.
                assert!(!error.message.contains("192.168") && !error.message.contains(".onion"));
            }
        }
        // A local route reaches the consent step (and stops there).
        let local = stored(kind, "http://exchangeabcdefghij.onion", Some(local_tor));
        let error = check(&local).unwrap_err();
        assert_eq!(error.code, "interaction_required", "{kind}");
        assert_eq!(tables(&conn), before, "{kind}");
    }
}
