use super::*;
use kassiber_net::{test_support::FakeProvider, Ledger, Offline};
use serde_json::json;
use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc,
};
use std::time::Duration;

pub(super) fn projected(snapshot: ProfitabilitySnapshot) -> Value {
    dict([
        (
            "channels",
            Value::List(
                snapshot
                    .channels
                    .into_iter()
                    .map(|c| {
                        dict([
                            ("id", Value::Str(c.id)),
                            ("peer_alias", Value::Str(c.peer_alias)),
                            ("capacity_sat", Value::Int(c.capacity_sat)),
                            (
                                "earned_routing_sat",
                                c.earned_routing_sat.map(Value::Int).unwrap_or(Value::Null),
                            ),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "routing",
            snapshot
                .routing
                .map(|r| {
                    dict([
                        ("window_label", Value::from(r.window_label.as_str())),
                        ("routing_revenue_sat", Value::Int(r.routing_revenue_sat)),
                        ("payment_cost_sat", Value::Int(r.payment_cost_sat)),
                        ("rebalance_cost_sat", Value::Int(r.rebalance_cost_sat)),
                        ("onchain_cost_sat", Value::Int(r.onchain_cost_sat)),
                        ("net_profit_sat", Value::Int(r.net_profit_sat)),
                        ("forward_count", Value::Int(r.forward_count.into())),
                        ("payment_count", Value::Int(r.payment_count.into())),
                        ("rebalance_count", Value::Int(r.rebalance_count.into())),
                    ])
                })
                .unwrap_or(Value::Null),
        ),
    ])
}

/// The 581 frozen LND vectors: snapshot, AI snapshot and projection, plus
/// the exact reads each one issues. They run against an in-memory node that
/// answers like the loopback fake (the last reply repeats); one vector also
/// goes through the real HTTP route to pin the bytes on the wire.
#[test]
fn lnd_report_python_vectors_pin_projection_and_exact_requests() {
    let Value::List(cases) =
        kassiber_pytext::loads(include_str!("../../fixtures/python_lightning.json")).unwrap()
    else {
        panic!("fixture cases");
    };
    assert_eq!(cases.len(), 581);
    for case in &cases {
        let replies = vector_replies(case);
        let client = vector_client(case, "http://127.0.0.1:1");
        let mut requests = Vec::new();
        let result = client.snapshot_with(
            Some(&Consent::explicit_trigger(client.request())),
            deadline(),
            || Ok(()),
            |path, body| {
                let method = if body.is_some() { "POST" } else { "GET" };
                let body = body.map_or_else(String::new, |b| b.to_string());
                requests.push(format!("{method} {path} HTTP/1.1\r\n\r\n{body}"));
                decode(replies[(requests.len() - 1).min(replies.len() - 1)].as_bytes())
            },
        );
        check_vector(case, result, &requests);
    }
    // The wire: the successful vector with the most reads, POST bodies and
    // query strings included, through the loopback node.
    let case = cases
        .iter()
        .filter(|case| !truthy(field(case, "error")))
        .max_by_key(|case| match field(case, "calls") {
            Value::List(calls) => calls.len(),
            _ => 0,
        })
        .unwrap();
    let node = FakeProvider::replies(vector_replies(case).into_iter().map(|r| (200, r)).collect())
        .unwrap();
    let client = vector_client(case, node.base());
    let result = client.snapshot_checked(
        Some(&Consent::explicit_trigger(client.request())),
        deadline(),
        || Ok(()),
    );
    check_vector(case, result, &node.requests());
}

fn vector_replies(case: &Value) -> Vec<String> {
    let Value::List(calls) = field(case, "calls") else {
        panic!("fixture calls");
    };
    calls
        .iter()
        .map(|call| kassiber_pyjson::dumps(field(call, "response"), &Default::default()).unwrap())
        .collect()
}

fn vector_client(case: &Value, url: &str) -> LndReportClient {
    let mut a = action();
    a.window_days = u16::try_from(integer(field(case, "window")).unwrap()).unwrap();
    LndReportClient::new(&config(url), gate(), "test", a).unwrap()
}

/// `requests` as raw HTTP (request line, headers, blank line, body).
fn check_vector(case: &Value, result: Result<NodeSnapshot>, requests: &[String]) {
    let name = py_str(field(case, "name"));
    let Value::List(calls) = field(case, "calls") else {
        panic!("fixture calls");
    };
    if truthy(field(case, "error")) {
        // Python exceptions surface as internal errors; an AppError keeps its code.
        let error = py_str(field(case, "error"));
        let code = error.strip_prefix("AppError:").unwrap_or("internal_error");
        assert_eq!(result.unwrap_err().code, code, "{name}");
    } else {
        let snapshot = result.unwrap();
        assert_eq!(
            snapshot.to_dict(),
            field(case, "snapshot").clone(),
            "{name}"
        );
        assert_eq!(
            snapshot.to_ai_dict(),
            field(case, "ai_snapshot").clone(),
            "{name}"
        );
        assert_eq!(
            projected(snapshot.profitability()),
            field(case, "expected").clone(),
            "{name}"
        );
    }
    assert_eq!(requests.len(), calls.len(), "{name}");
    for (request, call) in requests.iter().zip(calls) {
        let mut path = py_str(field(call, "path"));
        if let Value::Dict(params) = field(call, "params") {
            path.push('?');
            path.push_str(
                &params
                    .iter()
                    .map(|(key, value)| {
                        let kassiber_pyjson::Key::Str(key) = key else {
                            panic!("query key");
                        };
                        format!("{}={}", key.as_str().unwrap(), py_str(value))
                    })
                    .collect::<Vec<_>>()
                    .join("&"),
            );
        }
        assert_eq!(
            request.lines().next().unwrap(),
            format!("{} {path} HTTP/1.1", py_str(field(call, "method"))),
            "{name}"
        );
        let body = request.split("\r\n\r\n").nth(1).unwrap();
        if matches!(field(call, "payload"), Value::Null) {
            assert!(body.is_empty(), "{name}");
        } else {
            let parsed = kassiber_pytext::loads(body).unwrap();
            let options = kassiber_pyjson::Options {
                sort_keys: true,
                ..Default::default()
            };
            assert_eq!(
                kassiber_pyjson::dumps(&parsed, &options).unwrap(),
                kassiber_pyjson::dumps(field(call, "payload"), &options).unwrap(),
                "{name}"
            );
        }
    }
}

pub(super) fn action() -> ReportAction {
    ReportAction {
        operation: "reports.lightning-profitability".into(),
        book_id: "disposable-book".into(),
        profile_id: "profile".into(),
        connection_id: "lnd-wallet".into(),
        window_days: 30,
    }
}
// Generous budgets: a loopback `connect()` to the fake node occasionally
// stalls past 2 s on macOS (docs/reference/macos-validation.md, A2).
fn config(url: &str) -> Json {
    json!({"name":"fake-lnd","kind":"lnd","url":url,"token":"ABCD","timeout":30})
}
fn gate() -> Gate {
    Gate::new(|| Offline::Online, Ledger::default())
}
fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(30)
}

#[test]
fn lnd_report_construction_and_refusals_make_no_attempts() {
    let gate = gate();
    let client = LndReportClient::new(
        &config("http://must-not-resolve.invalid"),
        gate.clone(),
        "test",
        action(),
    )
    .unwrap();
    assert!(gate.attempts().records.is_empty());
    assert!(gate.ledger().snapshot(0, 2000).records.is_empty());
    assert_eq!(
        client.fetch(None, deadline()).unwrap_err().code,
        "interaction_required"
    );
    let proof = Consent::explicit_trigger(client.request());
    proof.revoke();
    assert_eq!(
        client.fetch(Some(&proof), deadline()).unwrap_err().code,
        "interaction_required"
    );
    assert!(gate.attempts().records.is_empty());
    assert!(gate.ledger().snapshot(0, 2000).records.is_empty());
}

#[test]
fn lnd_report_consent_binds_book_profile_connection_window_and_credentials() {
    let gate = gate();
    let original = LndReportClient::new(
        &config("http://must-not-resolve.invalid"),
        gate.clone(),
        "test",
        action(),
    )
    .unwrap();
    let consent = Consent::explicit_trigger(original.request());
    let mut changes = Vec::new();
    let mut a = action();
    a.operation = "ui.reports.lightning_profitability".into();
    changes.push((a, config("http://must-not-resolve.invalid")));
    let mut a = action();
    a.book_id = "other".into();
    changes.push((a, config("http://must-not-resolve.invalid")));
    let mut a = action();
    a.profile_id = "other".into();
    changes.push((a, config("http://must-not-resolve.invalid")));
    let mut a = action();
    a.connection_id = "other".into();
    changes.push((a, config("http://must-not-resolve.invalid")));
    let mut a = action();
    a.window_days = 31;
    changes.push((a, config("http://must-not-resolve.invalid")));
    let mut c = config("http://must-not-resolve.invalid");
    c["token"] = json!("ccdd");
    changes.push((action(), c));
    let mut c = config("http://must-not-resolve.invalid");
    c["url"] = json!("http://must-not-resolve.invalid/other");
    changes.push((action(), c));
    for (a, c) in changes {
        let changed = LndReportClient::new(&c, gate.clone(), "test", a).unwrap();
        assert_eq!(
            changed.fetch(Some(&consent), deadline()).unwrap_err().code,
            "interaction_required"
        );
    }
    assert!(gate.attempts().records.is_empty());
    assert!(gate.ledger().snapshot(0, 2000).records.is_empty());
}

#[test]
fn lnd_report_offline_and_unavailable_refuse_before_loopback() {
    let node = FakeProvider::new("{}").unwrap();
    let state = Arc::new(AtomicU8::new(0));
    let current = state.clone();
    let gate = Gate::new(
        move || match current.load(Ordering::SeqCst) {
            0 => Offline::Online,
            1 => Offline::Offline,
            _ => Offline::Unavailable,
        },
        Ledger::default(),
    );
    let client =
        LndReportClient::new(&config(node.base()), gate.clone(), "test", action()).unwrap();
    let consent = Consent::explicit_trigger(client.request());
    for (value, code) in [
        (1, "network_egress_disabled"),
        (2, "network_egress_disabled"),
    ] {
        state.store(value, Ordering::SeqCst);
        assert_eq!(
            client.fetch(Some(&consent), deadline()).unwrap_err().code,
            code
        );
    }
    assert!(node.requests().is_empty());
    assert!(gate.attempts().records.is_empty());
    assert!(gate.ledger().snapshot(0, 2000).records.is_empty());
}

#[test]
fn lnd_checked_report_refuses_between_reads_and_before_return() {
    for stop in [1, 2, 9, 10] {
        let node = FakeProvider::new("{}").unwrap();
        let client = LndReportClient::new(&config(node.base()), gate(), "test", action()).unwrap();
        let consent = Consent::explicit_trigger(client.request());
        let mut checks = 0;
        let result = client.fetch_checked(Some(&consent), deadline(), || {
            checks += 1;
            if checks == stop {
                Err(AppError::new("interaction_required", "scope changed"))
            } else {
                Ok(())
            }
        });
        assert_eq!(result.unwrap_err().code, "interaction_required");
        assert_eq!(node.requests().len(), stop - 1);
    }
}

#[test]
fn lnd_report_acquisition_pins_requests_window_rounding_and_discard_boundary() {
    let now = 2_000_000_000i64;
    let start = now - 30 * 86400;
    let replies = vec![
        json!({"best_header_timestamp":now,"identity_pubkey":"operator-secret"}),
        json!({"confirmed_balance":"5"}),
        json!({"balance":"5"}),
        json!({}),
        json!({"channels":[
            {"chan_id":"1","private":true,"remote_pubkey":"02private","capacity":"9007199254740993","pending_htlcs":[{"payment_preimage":"secret"}]},
            {"chan_id":"2","peer_alias":"Public,\npeer","capacity":"5"}
        ]}),
        json!({"channels":[{"chan_id":"3","private":true,"remote_pubkey":"01closed","capacity":"8"}]}),
        json!({"forwarding_events":[
            {"timestamp":start - 1,"chan_id_out":"1","fee_msat":"999999"},
            {"timestamp":start,"chan_id_out":"1","fee_msat":"1501","failure_source_pubkey":"secret"},
            {"timestamp":now,"chan_id_out":"1","fee_msat":"1501","route":{"hops":["secret"]}},
            {"timestamp":"0","chan_id_out":"2","fee_msat":"-1"},
            {"timestamp":now,"chan_id_out":"2","fee":"2","fee_msat":"0"}
        ],"last_offset_index":"5"}),
        json!({"forwarding_events":[]}),
        json!({"payments":[
            {"payment_index":"1","creation_date":start - 1,"status":"SUCCEEDED","fee_msat":"999999"},
            {"payment_index":"2","creation_date":start,"status":"SUCCEEDED","fee_msat":"1999","payment_preimage":"secret","payment_request":"secret"},
            {"payment_index":"3","creation_time_ns":format!("{now}000000000"),"status":"SUCCESS","fee_msat":"1999","htlcs":[{"route":{"hops":["secret"]}}]},
            {"payment_index":"4","creation_date":now,"status":"COMPLETE","fee_sat":"2"},
            {"payment_index":"5","creation_date":now,"status":"FAILED","fee_sat":"99999"}
        ],"last_index_offset":5}),
        json!({"payments":[]}),
        json!({"invoices":[{"r_preimage":"secret","payment_addr":"secret","route_hints":["secret"]}],"last_index_offset":1}),
        json!({"invoices":[]}),
        json!({"node":{"alias":" Closed alias "}}),
        json!({"node":{"alias":" Private alias "}}),
    ];
    let node =
        FakeProvider::replies(replies.into_iter().map(|v| (200, v.to_string())).collect()).unwrap();
    let gate = gate();
    let client = LndReportClient::new(
        &config(&format!("{}/prefix/", node.base())),
        gate.clone(),
        "test",
        action(),
    )
    .unwrap();
    assert!(node.requests().is_empty());
    let snapshot = client
        .fetch(
            Some(&Consent::explicit_trigger(client.request())),
            deadline(),
        )
        .unwrap();
    let routing = snapshot.routing.as_ref().unwrap();
    assert_eq!(routing.routing_revenue_sat, 5.into());
    assert_eq!(routing.payment_cost_sat, 4.into());
    assert_eq!(routing.net_profit_sat, 1.into());
    assert_eq!(routing.forward_count, 4);
    assert_eq!(routing.payment_count, 3);
    assert_eq!(routing.rebalance_cost_sat, 0.into());
    assert_eq!(routing.rebalance_count, 0);
    assert_eq!(routing.onchain_cost_sat, 0.into());
    assert_eq!(snapshot.channels.len(), 2);
    assert_eq!(
        snapshot.channels[0].peer_alias,
        PyStr::from("Private alias")
    );
    assert_eq!(
        snapshot.channels[0].capacity_sat,
        BigInt::from(9_007_199_254_740_993u64)
    );
    assert_eq!(snapshot.channels[0].earned_routing_sat, Some(2.into()));
    assert_eq!(snapshot.channels[1].earned_routing_sat, Some(1.into()));
    let safe = format!("{snapshot:?}");
    for forbidden in [
        "secret",
        "02private",
        "01closed",
        "payment_preimage",
        "route_hints",
        "macaroon",
    ] {
        assert!(!safe.contains(forbidden), "{forbidden}");
    }
    let requests = node.requests();
    let paths = requests
        .iter()
        .map(|r| r.lines().next().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        paths,
        [
            "GET /prefix/v1/getinfo HTTP/1.1",
            "GET /prefix/v1/balance/blockchain HTTP/1.1",
            "GET /prefix/v1/balance/channels HTTP/1.1",
            "GET /prefix/v1/fees HTTP/1.1",
            "GET /prefix/v1/channels HTTP/1.1",
            "GET /prefix/v1/channels/closed HTTP/1.1",
            "POST /prefix/v1/switch HTTP/1.1",
            "POST /prefix/v1/switch HTTP/1.1",
            "GET /prefix/v1/payments?include_incomplete=true&index_offset=0&max_payments=1000&reversed=false HTTP/1.1",
            "GET /prefix/v1/payments?include_incomplete=true&index_offset=5&max_payments=1000&reversed=false HTTP/1.1",
            "GET /prefix/v1/invoices?index_offset=0&num_max_invoices=1000&reversed=false HTTP/1.1",
            "GET /prefix/v1/invoices?index_offset=1&num_max_invoices=1000&reversed=false HTTP/1.1",
            "GET /prefix/v1/graph/node/01closed HTTP/1.1",
            "GET /prefix/v1/graph/node/02private HTTP/1.1"
        ]
    );
    for request in &requests {
        for (header, expected) in [
            ("grpc-metadata-macaroon", "abcd"),
            ("user-agent", "kassiber/test"),
        ] {
            let actual = request
                .lines()
                .filter_map(|line| line.split_once(':'))
                .find(|(name, _)| name.eq_ignore_ascii_case(header))
                .map(|(_, value)| value.trim());
            assert_eq!(actual, Some(expected));
        }
    }
    let body = requests[6].split("\r\n\r\n").nth(1).unwrap();
    assert_eq!(
        serde_json::from_str::<Json>(body).unwrap(),
        json!({"start_time":start.to_string(),"end_time":now.to_string(),"index_offset":"0","num_max_events":1000})
    );
    let body = requests[7].split("\r\n\r\n").nth(1).unwrap();
    assert_eq!(
        serde_json::from_str::<Json>(body).unwrap(),
        json!({"start_time":start.to_string(),"end_time":now.to_string(),"index_offset":"5","num_max_events":1000})
    );
    let ledger = format!("{:?}", gate.ledger().snapshot(0, 2000));
    assert!(!ledger.contains("abcd"));
    assert!(!ledger.contains("prefix"));
}

#[test]
fn lnd_report_errors_refuse_redirects_shapes_and_raw_secrets() {
    for (status, body, code) in [
        (401, "macaroon=secret", "backend_error"),
        (503, "preimage=secret", "backend_error"),
        (200, "not-json-secret", "backend_error"),
        (200, "[]", "backend_error"),
    ] {
        let node = FakeProvider::replies(vec![(status, body.into())]).unwrap();
        let client = LndReportClient::new(&config(node.base()), gate(), "test", action()).unwrap();
        let error = client
            .fetch(
                Some(&Consent::explicit_trigger(client.request())),
                deadline(),
            )
            .unwrap_err();
        assert_eq!(error.code, code);
        assert!(!format!("{error:?}").contains("secret"));
        assert_eq!(node.requests().len(), 1);
    }
    let destination = FakeProvider::new("{}").unwrap();
    let source = FakeProvider::script(vec![(
        302,
        vec![("Location".into(), destination.base().into())],
        "{}".into(),
    )])
    .unwrap();
    let client = LndReportClient::new(&config(source.base()), gate(), "test", action()).unwrap();
    assert!(client
        .fetch(
            Some(&Consent::explicit_trigger(client.request())),
            deadline()
        )
        .is_err());
    assert_eq!(source.requests().len(), 1);
    assert!(destination.requests().is_empty());
}

#[test]
fn lnd_report_invalid_credentials_and_channel_identifiers_fail_closed() {
    for token in ["", "a", "not-hex", "aa\r\nAuthorization: other"] {
        let mut c = config("http://must-not-resolve.invalid");
        c["token"] = json!(token);
        assert!(LndReportClient::new(&c, gate(), "test", action()).is_err());
    }
    for row in [
        json!({"chan_id":"peer-pubkey"}),
        json!({"chan_id":"1","channel_point":"preimage"}),
    ] {
        let node = FakeProvider::replies(vec![
            (200, "{}".into()),
            (200, "{}".into()),
            (200, "{}".into()),
            (200, "{}".into()),
            (200, json!({"channels":[row]}).to_string()),
        ])
        .unwrap();
        let client = LndReportClient::new(&config(node.base()), gate(), "test", action()).unwrap();
        assert!(client
            .fetch(
                Some(&Consent::explicit_trigger(client.request())),
                deadline()
            )
            .is_err());
        assert_eq!(node.requests().len(), 9);
    }
}

#[test]
fn lnd_report_policy_change_after_final_resource_refuses_optional_aliases_and_projection() {
    for private in [false, true] {
        let mut replies = vec![(200, "{}".into()); 9];
        if private {
            replies[4].1 =
                json!({"channels":[{"chan_id":"1","private":true,"remote_pubkey":"peer"}]})
                    .to_string();
        }
        let node = Arc::new(FakeProvider::replies(replies).unwrap());
        let observed = node.clone();
        let gate = Gate::new(
            move || {
                if observed.requests().len() >= 9 {
                    Offline::Offline
                } else {
                    Offline::Online
                }
            },
            Ledger::default(),
        );
        let client = LndReportClient::new(&config(node.base()), gate, "test", action()).unwrap();
        let result = client.fetch(
            Some(&Consent::explicit_trigger(client.request())),
            deadline(),
        );
        assert_eq!(result.unwrap_err().code, "network_egress_disabled");
        assert_eq!(node.requests().len(), 9);
    }
}

/// LND 0.18 puts its lookup error where a peer's name belongs when the peer
/// is not in its graph; the channel then shows the resolved alias or key.
#[test]
fn lnd_alias_lookup_errors_are_no_peer_name() {
    let error = "unable to lookup peer alias: alias for node not found";
    let row = |private: bool| {
        kassiber_pytext::loads(
            &json!({"chan_id": "7", "peer_alias": error, "remote_pubkey": "02ab", "private": private,
                    "capacity": "5"})
            .to_string(),
        )
        .unwrap()
    };
    let none = BTreeMap::new();
    let known = BTreeMap::from([(PyStr::from("02ab"), PyStr::from("ACINQ"))]);
    let name = |private, aliases: &BTreeMap<PyStr, PyStr>| {
        lnd_channel(
            &row(private),
            false,
            &BTreeMap::new(),
            &BTreeMap::new(),
            aliases,
        )
        .unwrap()
        .peer_alias
    };
    assert_eq!(name(false, &none), "02ab".into());
    assert_eq!(name(true, &none), "private peer".into());
    assert_eq!(name(true, &known), "ACINQ".into());
    let forward = kassiber_pytext::loads(
        &json!({"timestamp": "1800000000", "chan_id_in": "7", "chan_id_out": "8",
                "peer_alias_in": error, "peer_alias_out": "ACINQ"})
        .to_string(),
    )
    .unwrap();
    let forward = lnd_forward(&forward).unwrap();
    assert_eq!(forward.in_peer_alias, "7".into());
    assert_eq!(forward.out_peer_alias, "ACINQ".into());
}

/// LND 0.18's answer after a force close it started: the delayed output is
/// in both balances but came back once. HTLCs are locked on top of it.
#[test]
fn lnd_local_force_close_returns_its_delayed_output_once() {
    let returned = |close_type: &str, settled: &str, locked: &str| {
        let point = "0889027fa33e0877cca18cda59bf3c512345e2307cb78808f3774ab073a6a8cc:0";
        let row = json!({
            "channel_point": point, "chan_id": "168225279115264", "capacity": "1500000",
            "closing_tx_hash": "0bc453116936fbbcb26592101d3988b93c42d1c3afb042899cbddc4ecc96d228",
            "open_initiator": "INITIATOR_LOCAL", "close_type": close_type,
            "settled_balance": settled, "time_locked_balance": locked,
        });
        let row = kassiber_pytext::loads(&row.to_string()).unwrap();
        let records = lnd_channel_records(&[], &[row], &"regtest".into()).unwrap();
        let closed = records
            .iter()
            .find(|r| *field(r, "tag") == Value::from("channel_close"))
            .unwrap();
        integer(field(closed, "amount_msat")).unwrap()
    };
    let sat = |n: u64| BigInt::from(n * 1000);
    assert_eq!(
        returned("LOCAL_FORCE_CLOSE", "1496530", "1496530"),
        sat(1_496_530)
    );
    assert_eq!(
        returned("LOCAL_FORCE_CLOSE", "1496530", "1546530"),
        sat(1_546_530)
    );
    assert_eq!(
        returned("REMOTE_FORCE_CLOSE", "1496530", "50000"),
        sat(1_546_530)
    );
    assert_eq!(
        returned("COOPERATIVE_CLOSE", "1999301", "0"),
        sat(1_999_301)
    );
}

/// The rows `lnd_earning_records` stores as `kind tag channel fee amount`,
/// the values in whole satoshis; `?` marks an unknown fee.
fn earned(records: &[Value]) -> Vec<String> {
    let sat = |row: &Value, key: &str| integer(field(row, key)).unwrap() / 1000u32;
    let mut lines: Vec<_> = records
        .iter()
        .map(|row| {
            let channel = ["channel_id", "account"]
                .iter()
                .find_map(|key| optional_text(field(row, key)))
                .map_or_else(|| "-".to_owned(), |id| py_str(&Value::Str(id)));
            let fee = if *field(row, "status") == Value::from("unknown") {
                "?".to_owned()
            } else {
                sat(row, "fee_msat").to_string()
            };
            format!(
                "{} {} {} {fee} {}",
                py_str(field(row, "record_type")),
                py_str(field(row, "tag")),
                channel.trim_start_matches("0a"),
                sat(row, "amount_msat"),
            )
        })
        .collect();
    lines.sort();
    lines
}

/// An LND 0.18 node's answers after one transaction opened two channels, one
/// of them closed cooperatively, the other by the node's own force close with
/// a later sweep, and one payment it sent to itself. Every cost is the node's
/// own arithmetic: nothing is assumed, and what it cannot say is unknown.
#[test]
fn lnd_channel_costs_come_from_its_wallet_transactions_and_are_never_assumed() {
    let load = |value: Json| match kassiber_pytext::loads(&value.to_string()).unwrap() {
        Value::List(rows) => rows,
        _ => panic!("rows"),
    };
    let id = |fill: &str| fill.repeat(32);
    let (funding, coop, force, sweep) = (id("0a"), id("0b"), id("0c"), id("0d"));
    let outputs = |amounts: &[u64]| {
        amounts
            .iter()
            .enumerate()
            .map(|(i, a)| json!({"output_index": i.to_string(), "amount": a.to_string()}))
            .collect::<Vec<_>>()
    };
    let transactions = load(json!([
        {"tx_hash": funding, "total_fees": "1783", "time_stamp": "1800000000",
         "output_details": outputs(&[1_500_000, 2_000_000])},
        {"tx_hash": coop, "total_fees": "0", "time_stamp": "1800086400",
         "output_details": outputs(&[1_999_301])},
        {"tx_hash": force, "total_fees": "0", "time_stamp": "1800086400",
         "output_details": outputs(&[330, 1_496_530])},
        {"tx_hash": sweep, "total_fees": "0", "time_stamp": "1800172800",
         "output_details": outputs(&[1_489_855]),
         "previous_outpoints": [{"outpoint": format!("{force}:1"), "is_our_output": false}]},
    ]));
    let closed = load(json!([
        {"channel_point": format!("{funding}:0"), "chan_id": "168225279115264", "capacity": "1500000",
         "closing_tx_hash": force, "open_initiator": "INITIATOR_LOCAL", "close_type": "LOCAL_FORCE_CLOSE",
         "settled_balance": "1496530", "time_locked_balance": "1496530",
         "resolutions": [{"resolution_type": "COMMIT", "outcome": "CLAIMED", "amount_sat": "1496530",
                          "sweep_txid": sweep, "outpoint": {"txid_str": force, "output_index": 1}}]},
        {"channel_point": format!("{funding}:1"), "chan_id": "168225279115265", "capacity": "2000000",
         "closing_tx_hash": coop, "open_initiator": "INITIATOR_LOCAL", "close_type": "COOPERATIVE_CLOSE",
         "settled_balance": "1999301", "time_locked_balance": "0"},
    ]));
    let open = load(json!([
        {"channel_point": "remote:0", "chan_id": "139637976793088", "capacity": "5000000",
         "initiator": false, "private": true, "peer_alias": "Their name", "local_balance": "1000",
         "commit_fee": "2811", "pending_htlcs": [{"incoming": false, "amount": "50"}]},
        // It closed between the two reads and is in both answers.
        {"channel_point": format!("{funding}:1"), "chan_id": "168225279115265", "capacity": "2000000",
         "initiator": true, "local_balance": "1999301", "commit_fee": "699"},
    ]));
    let hash = id("ab");
    let part = |channel: &str, fee: &str| {
        json!({"status": "SUCCEEDED", "resolve_time_ns": "1800000000000000000", "route": {
            "total_fees_msat": fee, "total_amt_msat": "75000000",
            "hops": [{"chan_id": channel, "pub_key": "route-secret"},
                     {"chan_id": "9", "pub_key": "route-secret"}]}})
    };
    let mut history = LndWalletHistory {
        network: "regtest".into(),
        payments: load(json!([
            {"payment_hash": hash, "status": "SUCCEEDED", "value_msat": "149000000", "fee_msat": "7000",
             "htlcs": [part("139637976793088", "4000"), part("168225279115265", "3000"),
                       {"status": "FAILED", "route": {"total_fees_msat": "99000"}}]},
            {"payment_hash": id("cd"), "status": "SUCCEEDED", "value_msat": "5000", "fee_msat": "9000",
             "htlcs": [part("139637976793088", "9000")]},
        ])),
        invoices: load(json!([{"r_hash": hash, "state": "SETTLED"}])),
        forwards: load(json!([
            {"timestamp": "1800000000", "chan_id_out": "139637976793088", "fee_msat": "900",
             "amt_out_msat": "1000000"},
            {"timestamp": "1800000001", "chan_id_out": "139637976793088", "fee_msat": "1100",
             "amt_out_msat": "1000000"},
        ])),
    };
    let records = |transactions: Option<&[Value]>, history: &LndWalletHistory| {
        let channels = LndChannels {
            open: &open,
            closed: &closed,
            transactions,
        };
        lnd_earning_records(history, &channels, "2027-02-01T00:00:00Z").unwrap()
    };
    let known = records(Some(&transactions), &history);
    assert_eq!(
        earned(&known),
        [
            // Capacity less the payouts, and the anchor nobody swept.
            "channel_cost close :0 3470 0",
            "channel_cost close :1 699 0",
            // Half each: one transaction paid 1,783 sat for both.
            "channel_cost open :0 891 0",
            "channel_cost open :1 891 0",
            "channel_cost sweep :0 6675 0",
            // Payout and cost together are what each channel held.
            "channel_funds close :0 0 -1500000",
            "channel_funds close :1 0 -2000000",
            "channel_funds open :0 0 1500000",
            "channel_funds open :1 0 2000000",
            "channel_state local :0 0 1500000",
            "channel_state local :1 0 2000000",
            "channel_state remote remote:0 0 5000000",
            // Two fees, one of them under a satoshi, add up before rounding.
            "forward_day  127x1x0 2 2000",
            // The reserve is the opener's; what is in flight is still ours.
            "node_funds  - 0 1050",
            "rebalance_day  127x1x0 4 75000",
            "rebalance_day  153x1x1 3 75000",
        ]
    );
    let stored = kassiber_pyjson::dumps(&Value::List(known), &Default::default()).unwrap();
    for private in ["route-secret", "Their name", hash.as_str()] {
        assert!(!stored.contains(private), "{private}");
    }
    // A macaroon without on-chain reads.
    history.payments.clear();
    let unknown: Vec<_> = earned(&records(None, &history))
        .into_iter()
        .filter(|line| line.starts_with("channel_cost"))
        .collect();
    assert_eq!(
        unknown,
        [
            "channel_cost close :0 ? 0",
            "channel_cost close :1 ? 0",
            "channel_cost open :0 ? 0",
            "channel_cost open :1 ? 0",
            "channel_cost sweep :0 ? 0",
        ]
    );
}
