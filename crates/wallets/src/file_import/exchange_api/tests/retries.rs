//! A failed page never publishes the pages before it. Retries reuse the
//! page parameters, while signatures and gate checks belong to each attempt.
use super::*;

fn kraken_run(fake: &loopback::Fake) -> loopback::Run {
    run(&backend("kraken", &fake.url), "kraken", "", true, online())
}

#[test]
fn kraken_cursor_survives_http_and_json_limits_on_both_histories() {
    let fake = serve("kraken", |n, _, _| {
        let result = match n {
            0 => json!({"trades":{"T1":{"pair":"XBTEUR"}},"count":0,"cursor":{"next":"xyz+/="}}),
            1 => return (429, "{}".into()),
            2 => {
                return (
                    200,
                    json!({"error":["EAPI:Rate limit exceeded"]}).to_string(),
                )
            }
            3 => json!({"trades":{"T2":{"pair":"XBTEUR","cost":"42","fee":"0.26"}},"count":0}),
            4 => {
                json!({"ledger":{"L1":{"type":"trade","asset":"XBT","amount":"0.001","time":1700000000,"fee":"0","refid":"T2"}},
                "count":null,"cursor":{"next":"ledger &="}})
            }
            5 => {
                return (
                    200,
                    json!({"error":["EService: Throttled: [1]"]}).to_string(),
                )
            }
            6 => {
                json!({"ledger":{"L2":{"type":"earn","subtype":"reward","asset":"XBT","amount":"0.002","time":1700000001,"fee":"0"}},"count":null})
            }
            _ => return (400, "{}".into()),
        };
        (200, json!({"error":[],"result":result}).to_string())
    });
    let outcome = kraken_run(&fake);
    assert_eq!(at(&outcome.result.unwrap(), "imported"), &Py::from(2));
    let seen = fake.seen.lock().unwrap();
    let mut last = 0u64;
    let forms: Vec<_> = seen
        .iter()
        .map(|request| {
            assert!(request.signed);
            let (path, body) = request.target.split_once("?nonce=").unwrap();
            let (nonce, form) = body.split_once('&').unwrap();
            let nonce = nonce.parse::<u64>().unwrap();
            assert!(nonce > last);
            last = nonce;
            (path, form)
        })
        .collect();
    let trades = "/0/private/TradesHistory";
    let ledger = "/0/private/Ledgers";
    let trade_page = (trades, "with_cursor=true&limit=100&cursor=xyz%2B%2F%3D");
    let ledger_page = (ledger, "with_cursor=true&cursor=ledger%20%26%3D");
    assert_eq!(
        forms,
        [
            (trades, "with_cursor=true&limit=100&ofs=0"),
            trade_page,
            trade_page,
            trade_page,
            (ledger, "with_cursor=true&ofs=0"),
            ledger_page,
            ledger_page,
        ]
    );
}

#[test]
fn kraken_rate_limit_exhaustion_preserves_scrubbed_details_and_no_partial_rows() {
    for reason in [
        "EAPI:Rate limit exceeded",
        "EAuth:Too many requests",
        "EService:Throttled",
    ] {
        retry::WAITS.take();
        let fake = serve("kraken", move |n, _, target| {
            if n < 2 {
                return kraken_page(n, target);
            }
            (
                200,
                json!({"error":[format!("{reason} {}", loopback::KEY)]}).to_string(),
            )
        });
        let outcome = kraken_run(&fake);
        let error = outcome.result.unwrap_err();
        assert_eq!(
            (error.code.as_str(), error.retryable),
            ("rate_limited", true)
        );
        assert!(error.hint.is_some());
        assert_eq!(
            at(error.details.as_ref().unwrap(), "kraken_errors"),
            &Py::List(vec![s(format!("{reason} <redacted>"))])
        );
        assert_eq!(
            retry::WAITS.take(),
            [10, 20, 40, 60].map(Duration::from_secs)
        );
        assert_eq!(fake.seen.lock().unwrap().len(), 7);
        assert_eq!(count(&outcome.conn, "SELECT count(*) FROM transactions"), 0);
    }
}

#[test]
fn kraken_observes_server_time_and_stops_before_an_unbounded_wait() {
    retry::WAITS.take();
    let fake = serve("kraken", |n, _, target| {
        if n == 0 {
            // A server-directed pause can exceed the HTTP retry cap but
            // still fits comfortably inside the history action's budget.
            let when = now().unwrap().as_secs() + 180;
            return (
                200,
                json!({"error":[format!("EService: Throttled: [{when}]")]}).to_string(),
            );
        }
        kraken_page(n, target)
    });
    kraken_run(&fake).result.unwrap();
    let waits = retry::WAITS.take();
    assert!((178..=181).contains(&waits[0].as_secs()), "{waits:?}");
    assert!(waits[1] > Duration::from_secs(5) && waits[1] <= Duration::from_millis(6200));

    let fake = serve("kraken", |_, _, _| {
        (
            200,
            json!({"error":["EService:Throttled: 18446744073709551615"]}).to_string(),
        )
    });
    let error = kraken_run(&fake).result.unwrap_err();
    assert_eq!(
        (error.code.as_str(), error.retryable),
        ("rate_limited", true)
    );
    assert_ne!(
        at(error.details.as_ref().unwrap(), "retry_after_seconds"),
        &Py::Null
    );
    assert!(retry::WAITS.take().is_empty());
    assert_eq!(fake.seen.lock().unwrap().len(), 1);
}

#[test]
fn kraken_retries_temporary_service_failures_without_retrying_invalid_requests() {
    retry::WAITS.take();
    let fake = serve("kraken", |n, _, _| {
        let reason = [
            "EGeneral:Internal error",
            "EService:Unavailable",
            "EService:Deadline elapsed",
        ][n.min(2)];
        (200, json!({"error":[reason]}).to_string())
    });
    let error = kraken_run(&fake).result.unwrap_err();
    assert_eq!(
        (error.code.as_str(), error.retryable),
        ("upstream_error", true)
    );
    assert_eq!(retry::WAITS.take(), [1, 2].map(Duration::from_secs));
    assert_eq!(fake.seen.lock().unwrap().len(), 3);

    let invalid = serve("kraken", |_, _, _| {
        (
            200,
            json!({"error":["EAPI:Rate limit exceeded", "EGeneral:Invalid arguments"]}).to_string(),
        )
    });
    let error = kraken_run(&invalid).result.unwrap_err();
    assert_eq!(
        (error.code.as_str(), error.retryable),
        ("protocol_error", false)
    );
    assert_eq!(invalid.seen.lock().unwrap().len(), 1);
    assert!(retry::WAITS.take().is_empty());
}

#[test]
fn kraken_does_not_retry_a_refused_key_or_a_revoked_action() {
    for reason in [
        "EGeneral:Permission denied",
        "EAPI:Invalid nonce",
        "EAPI:Invalid key",
        "EGeneral:Temporary lockout",
    ] {
        let fake = serve("kraken", move |_, _, _| {
            (
                200,
                json!({"error":["EAPI:Rate limit exceeded", reason]}).to_string(),
            )
        });
        let error = kraken_run(&fake).result.unwrap_err();
        assert_eq!(
            (error.code.as_str(), error.retryable),
            ("auth_error", false)
        );
        assert_eq!(fake.seen.lock().unwrap().len(), 1);
    }
    let offline = online();
    let stop = offline.clone();
    let fake = serve("kraken", move |_, _, _| {
        stop.store(true, Ordering::SeqCst);
        (
            200,
            json!({"error":["EAPI:Rate limit exceeded"]}).to_string(),
        )
    });
    let outcome = run(&backend("kraken", &fake.url), "kraken", "", true, offline);
    assert_eq!(outcome.result.unwrap_err().code, "network_egress_disabled");
    assert_eq!(fake.seen.lock().unwrap().len(), 1);
    assert_eq!(count(&outcome.conn, "SELECT count(*) FROM transactions"), 0);
}

#[test]
fn kraken_refuses_broken_continuations_and_malformed_rows() {
    for (first, next) in [
        (
            json!({"trades":{"T":{}},"count":2}),
            json!({"trades":{},"count":2}),
        ),
        (
            json!({"trades":{"T":{}},"count":2}),
            json!({"trades":{"T":{}},"count":2}),
        ),
        (
            json!({"trades":{"T":{}},"count":3}),
            json!({"trades":{"U":{}}}),
        ),
        (
            json!({"trades":{"T":{}},"count":3}),
            json!({"trades":{"U":{}},"count":2}),
        ),
        (
            json!({"trades":{"T":{}},"cursor":{"next":"x"}}),
            json!({"trades":{"U":{}},"cursor":{"next":"x"}}),
        ),
        (
            json!({"trades":{"T":{}},"cursor":{"next":"x"}}),
            json!({"trades":{}}),
        ),
        (
            json!({"trades":{"T":{}},"cursor":{"next":false}}),
            Json::Null,
        ),
        (
            json!({"trades":{"T":{}},"count":"not a number"}),
            Json::Null,
        ),
        (json!({"trades":{"T":null}}), Json::Null),
    ] {
        let fake = serve("kraken", move |n, _, _| {
            let result = if n == 0 { &first } else { &next };
            (200, json!({"error":[],"result":result}).to_string())
        });
        let outcome = kraken_run(&fake);
        assert_eq!(outcome.result.unwrap_err().code, "protocol_error");
        assert!(fake.seen.lock().unwrap().len() <= 2);
        assert_eq!(count(&outcome.conn, "SELECT count(*) FROM transactions"), 0);
    }
}

#[test]
fn kraken_offset_counts_on_full_pages_are_markers_until_the_last_page() {
    let fake = serve("kraken", |n, _, _| {
        let result = match n {
            0 => {
                let trades: serde_json::Map<String, Json> = (0..50)
                    .map(|i| (format!("T{i}"), json!({"pair":"XBTEUR"})))
                    .collect();
                json!({"trades":trades,"count":150000})
            }
            1 => json!({"trades":{},"count":50}),
            _ => json!({"ledger":{},"count":null}),
        };
        (200, json!({"error":[],"result":result}).to_string())
    });
    kraken_run(&fake).result.unwrap();
    let seen = fake.seen.lock().unwrap();
    assert_eq!(seen.len(), 3);
    assert!(seen[1].target.ends_with("ofs=50"));
}

#[test]
fn coinos_retries_a_gateway_failure_on_the_same_read_only_route() {
    let fake = serve("coinos", |n, _, target| match (n, target) {
        (0, "/payments") => (502, "private diagnostic".into()),
        (1, "/payments") => (200, r#"{"payments":[],"count":0}"#.into()),
        (_, "/invoices") => (200, "[]".into()),
        _ => (403, "{}".into()),
    });
    let outcome = run(&backend("coinos", &fake.url), "coinos", "", true, online());
    outcome.result.unwrap();
    let seen = fake.seen.lock().unwrap();
    assert_eq!(seen[0].target, seen[1].target);
    assert!(seen.iter().all(|r| r.signed));
}

#[test]
fn kraken_cursor_checks_positive_totals_even_when_another_page_omits_them() {
    for (first, last, complete) in [
        (Json::Null, json!(3), false),
        (json!(3), Json::Null, false),
        (json!(3), json!(2), false),
        (json!(1), json!(2), false),
        (json!("bad"), json!(2), false),
        (json!(2), json!(0), true),
        (Json::Null, json!("2"), true),
    ] {
        let fake = serve("kraken", move |n, _, _| {
            let result = match n {
                0 => json!({"trades":{},"count":0}),
                1 => {
                    json!({"ledger":{"L1":{"type":"earn","subtype":"reward","asset":"XBT","amount":"0.001","time":1700000000,"fee":"0"}},"count":first,"cursor":{"next":"x"}})
                }
                2 => {
                    json!({"ledger":{"L2":{"type":"earn","subtype":"reward","asset":"XBT","amount":"0.002","time":1700000001,"fee":"0"}},"count":last})
                }
                _ => return (400, "{}".into()),
            };
            (200, json!({"error":[],"result":result}).to_string())
        });
        let outcome = kraken_run(&fake);
        if complete {
            outcome.result.unwrap();
            assert_eq!(count(&outcome.conn, "SELECT count(*) FROM transactions"), 2);
        } else {
            assert_eq!(outcome.result.unwrap_err().code, "protocol_error");
            assert_eq!(count(&outcome.conn, "SELECT count(*) FROM transactions"), 0);
        }
    }
}
