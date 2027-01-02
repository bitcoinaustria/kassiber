//! The R6-5 privacy fences and the executor's gates, over a fake book that
//! counts every database visit.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use kassiber_ai::consent::{once_only, ConsentState};
use kassiber_ai::executor::{
    execute_read_only, is_advertised, model_output, Book, JobReply, JobStep, Maintenance,
    ParsedCall, ReadHost, Runtime,
};
use kassiber_ai::mutate::{execute_mutating, record_nonexecuted_custody_call, CustodyAudit};
use kassiber_ai::previews::consent_request;
use kassiber_ai::select::{build_responses_tools, on_device_only, strip_on_device_only};
use kassiber_ai::{get_tool, tools, KindClass, ToolError};
use kassiber_envelope::{dict, get, s};
use kassiber_pyjson::Value;

#[test]
fn interest_in_a_loan_payment_is_visible_before_consent() {
    let tool = get_tool("ui.loans.mark").unwrap();
    let args = dict([
        ("txid", s("payment")),
        ("as", s("principal-repaid")),
        ("interest_msat", s("49001")),
    ]);
    kassiber_ai::validate::validate_arguments(tool, &args).unwrap();
    let summary = kassiber_ai::summary::summarize_tool_call(tool, &args).unwrap();
    assert!(summary.as_str().unwrap().contains("49001 msat of interest"));
    let invalid = dict([
        ("txid", s("payment")),
        ("as", s("principal-repaid")),
        ("interest_msat", Value::Float(1.5)),
    ]);
    assert!(kassiber_ai::validate::validate_arguments(tool, &invalid).is_err());
}

/// A book on a fake request loop: records each visit and answers reads.
struct FakeBook {
    visits: usize,
    reads: Vec<String>,
    read_args: Vec<Value>,
    writes: Vec<String>,
    written: Vec<Value>,
    audits: Vec<Value>,
    auto_sync: Option<Value>,
    blockers: Option<Value>,
    previewed: Option<Result<Value, String>>,
    in_scope: bool,
    context: (Value, Value),
    payload: Option<Value>,
    maintained: Option<Value>,
}

impl Book for FakeBook {
    fn database_in_scope(&mut self, _data_root: &str) -> Result<bool, ToolError> {
        Ok(self.in_scope)
    }
    fn context(&mut self) -> Result<(Value, Value), ToolError> {
        Ok(self.context.clone())
    }
    fn maintain_for_read(&mut self, _sync_attempted: bool) -> Result<Maintenance, ToolError> {
        Ok(Maintenance {
            auto_sync: self.auto_sync.clone(),
            journals: self.maintained.clone(),
        })
    }
    fn active_profile(&mut self) -> Result<String, ToolError> {
        Ok(self.profile())
    }
    fn read(
        &mut self,
        kind: &str,
        arguments: &Value,
        source: &'static str,
    ) -> Result<Value, ToolError> {
        self.reads.push(format!("{kind}:{source}"));
        self.read_args.push(arguments.clone());
        Ok(self
            .payload
            .clone()
            .unwrap_or_else(|| dict([("value", s("ok"))])))
    }
    fn mutate(
        &mut self,
        kind: &str,
        arguments: &Value,
        source: &'static str,
    ) -> Result<Value, ToolError> {
        self.writes.push(format!("{kind}:{source}"));
        self.written.push(arguments.clone());
        Ok(self
            .payload
            .clone()
            .unwrap_or_else(|| dict([("value", s("ok"))])))
    }
    /// Answers when it is asked for the second time, as a worker does.
    fn proof_export(&mut self, kind: &str, step: JobStep<'_>) -> Result<JobReply, ToolError> {
        match step {
            JobStep::Start(arguments) => {
                self.writes.push(format!("{kind}:worker"));
                self.written.push(arguments.clone());
                Ok(JobReply::Running(7))
            }
            JobStep::Ask(id) => {
                assert_eq!(id, 7);
                Ok(JobReply::Ready(dict([("path", s("report.pdf"))])))
            }
            JobStep::Stop(_) => unreachable!("nobody stopped this chat"),
        }
    }
    fn custody_assisted_write(
        &mut self,
        kind: &str,
        arguments: &Value,
        audit: &Value,
    ) -> Result<Value, ToolError> {
        self.audits.push(audit.clone());
        self.mutate(kind, arguments, "ai_tool")
    }
    fn append_custody_audit(&mut self, audit: &Value) -> Result<Value, ToolError> {
        self.audits.push(audit.clone());
        Ok(Value::Null)
    }
    fn decode_analysis_references(
        &mut self,
        _profile: &str,
        arguments: &Value,
    ) -> Result<Value, ToolError> {
        Ok(arguments.clone())
    }
    fn report_blockers(&mut self, auto_sync: Option<&Value>) -> Result<Value, ToolError> {
        self.reads.push("ui.report.blockers".into());
        if let Some(snapshot) = &self.blockers {
            return Ok(snapshot.clone());
        }
        Ok(dict([("ready", Value::Bool(auto_sync.is_none()))]))
    }
    fn dataset_preview(&mut self, _arguments: &Value) -> Result<Value, ToolError> {
        self.reads.push("dataset.preview".into());
        match self.previewed.clone() {
            Some(Ok(preview)) => Ok(preview),
            Some(Err(code)) => Err(kassiber_envelope::AppError::new(code, "preview").into()),
            None => Err(kassiber_envelope::AppError::new(
                "chain_analysis_preview_required",
                "preview",
            )
            .into()),
        }
    }
    fn review(
        &mut self,
        kind: &str,
        arguments: &Value,
        _full_access: bool,
    ) -> Result<Value, ToolError> {
        // Review kinds are `ai_tool`-authored reads and writes.
        if kind == "ui.review.apply" {
            return self.mutate(kind, arguments, "ai_tool");
        }
        self.read(kind, arguments, "ai_tool")
    }
    fn review_consent_preview(
        &mut self,
        _arguments: &Value,
        _full_access: bool,
    ) -> Result<Value, ToolError> {
        self.reads.push("review.preview".into());
        Ok(dict([("status", s("ready"))]))
    }
    fn profile_fiat_currency(&mut self) -> Result<String, ToolError> {
        Ok("EUR".into())
    }
}

impl FakeBook {
    fn profile(&self) -> String {
        "p1".to_owned()
    }
}

impl ReadHost for FakeBook {
    fn on_request_loop(
        &mut self,
        work: &mut dyn FnMut(&mut dyn Book) -> Result<Value, ToolError>,
    ) -> Result<Value, ToolError> {
        self.visits += 1;
        work(self)
    }
}

fn book() -> FakeBook {
    FakeBook {
        visits: 0,
        reads: Vec::new(),
        read_args: Vec::new(),
        writes: Vec::new(),
        written: Vec::new(),
        audits: Vec::new(),
        auto_sync: None,
        blockers: None,
        previewed: None,
        in_scope: true,
        context: (s("w1"), s("p1")),
        payload: None,
        maintained: None,
    }
}

fn run(
    book: &mut FakeBook,
    state: &mut Value,
    name: &str,
    arguments: Value,
    planned: bool,
) -> Value {
    let call = ParsedCall::new("call_1", name, arguments);
    let mut runtime = Runtime {
        data_root: "/data",
        state,
    };
    execute_read_only(&call, &mut runtime, book, planned)
}

fn reason(result: &Value) -> Option<String> {
    match get(result, "reason") {
        Some(Value::Str(reason)) => Some(reason.as_str().unwrap().to_owned()),
        _ => None,
    }
}

fn empty() -> Value {
    Value::Dict(Vec::new())
}

#[test]
fn only_tools_advertised_this_turn_run() {
    let mut fake = book();
    let mut state = dict([("advertised_tools", Value::List(vec![s("status")]))]);
    let denied = run(&mut fake, &mut state, "ui_rates_summary", empty(), false);
    assert_eq!(reason(&denied).as_deref(), Some("tool_not_advertised"));
    assert_eq!(fake.visits, 0);
    // The planner's own reads are checked against the advertised list by
    // the auto-read runner, not here.
    let planned = run(&mut fake, &mut state, "ui.rates.summary", empty(), true);
    assert_eq!(get(&planned, "ok"), Some(&Value::Bool(true)));
    let advertised = run(&mut fake, &mut state, "status", empty(), false);
    assert_eq!(get(&advertised, "ok"), Some(&Value::Bool(true)));
    assert_eq!(fake.visits, 2);
    // Without a list, direct callers keep the catalog allowlist.
    assert!(is_advertised(get_tool("status").unwrap(), &empty()));
}

fn names(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::List(items)) => items
            .iter()
            .map(|item| match item {
                Value::Str(text) => text.as_str().unwrap().to_owned(),
                other => panic!("{other:?}"),
            })
            .collect(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn load_tools_adds_requested_areas_only_when_offered() {
    let mut fake = book();
    let areas = |areas: &[&str]| {
        dict([(
            "areas",
            Value::List(areas.iter().map(|area| s(*area)).collect()),
        )])
    };
    // A broker turn (or `full`) never enables loading.
    let mut state = dict([("advertised_tools", Value::List(vec![s("load_tools")]))]);
    let denied = run(
        &mut fake,
        &mut state,
        "load_tools",
        areas(&["loans"]),
        false,
    );
    assert_eq!(reason(&denied).as_deref(), Some("tool_not_advertised"));
    let enabled = |profile: &str, on_device: bool| {
        dict([
            ("advertised_tools", Value::List(vec![s("load_tools")])),
            ("load_tools_enabled", Value::Bool(true)),
            ("tool_profile", s(profile)),
            ("provider_on_device", Value::Bool(on_device)),
        ])
    };
    let mut state = enabled("scoped", false);
    let loaded = run(
        &mut fake,
        &mut state,
        "load_tools",
        areas(&["loans", "loans"]),
        false,
    );
    let data = get(get(&loaded, "envelope").unwrap(), "data").unwrap();
    assert_eq!(names(get(data, "areas")), ["loans"]);
    let added = names(get(data, "added_tools"));
    let loans: Vec<&str> = tools()
        .iter()
        .filter(|tool| tool.name.starts_with("ui.loans."))
        .map(|tool| tool.provider_name())
        .collect();
    assert_eq!(added, loans);
    assert_eq!(get(data, "already_offered"), Some(&Value::from(0)));
    let mut advertised = vec!["load_tools".to_owned()];
    advertised.extend(added.iter().cloned());
    assert_eq!(names(get(&state, "advertised_tools")), advertised);
    assert!(
        matches!(get(&state, "pending_tool_definitions"), Some(Value::List(pending)) if pending.len() == loans.len())
    );
    // Loading again adds nothing new.
    let again = run(
        &mut fake,
        &mut state,
        "load_tools",
        areas(&["loans"]),
        false,
    );
    let data = get(get(&again, "envelope").unwrap(), "data").unwrap();
    assert!(names(get(data, "added_tools")).is_empty());
    assert_eq!(
        get(data, "already_offered"),
        Some(&Value::from(loans.len()))
    );
    // Without a staged table, file tools are neither added nor already offered.
    let loaded = run(
        &mut fake,
        &mut state,
        "load_tools",
        areas(&["wallets"]),
        false,
    );
    let data = get(get(&loaded, "envelope").unwrap(), "data").unwrap();
    assert_eq!(get(data, "already_offered"), Some(&Value::from(0)));
    assert!(!names(get(data, "added_tools"))
        .iter()
        .any(|name| name.starts_with("ui_chat_files_")));
    // A restricted provider never gets the on-device-only tools.
    for on_device in [false, true] {
        let mut state = enabled("scoped", on_device);
        let loaded = run(
            &mut fake,
            &mut state,
            "load_tools",
            areas(&["privacy"]),
            false,
        );
        let data = get(get(&loaded, "envelope").unwrap(), "data").unwrap();
        let added = names(get(data, "added_tools"));
        assert_eq!(added.iter().any(|name| on_device_only(name)), on_device);
    }
    // The `core` profile keeps its own limit.
    let mut state = enabled("core", true);
    let loaded = run(
        &mut fake,
        &mut state,
        "load_tools",
        areas(&["loans"]),
        false,
    );
    let data = get(get(&loaded, "envelope").unwrap(), "data").unwrap();
    assert!(names(get(data, "added_tools")).is_empty());
    assert_eq!(fake.visits, 0);
}

#[test]
fn mutating_and_unknown_tools_never_reach_the_read_executor() {
    let mut fake = book();
    let mut state = empty();
    for name in [
        "ui.wallets.sync",
        "ui.review.apply",
        "nonexistent",
        "",
        "ui_transfers_pair",
    ] {
        let result = run(&mut fake, &mut state, name, empty(), false);
        assert_eq!(
            reason(&result).as_deref(),
            Some("tool_not_allowed"),
            "{name}"
        );
    }
    assert_eq!(fake.visits, 0);
}

/// Names and check results only: no fingerprint, policy, revision or signed
/// version leaves the desktop, not even one a later build adds.
#[test]
fn signature_reads_share_names_without_key_material_after_the_same_gates() {
    use kassiber_envelope::set;
    let key = dict([
        ("number", Value::from(2)),
        ("fingerprint", s("private-fingerprint")),
        ("name", s("Alice")),
        ("named_later", Value::Bool(true)),
        ("future_field", s("private-key")),
    ]);
    let check = |row: bool| {
        let mut check = dict([
            ("source", s("witness")),
            ("txid", s("private-txid")),
            ("wtxid", s("private-wtxid")),
            ("time", s("2026-12-22T10:00:00Z")),
            ("keys", Value::List(vec![key.clone()])),
        ]);
        if row {
            set(&mut check, "row", s("t1"));
            set(&mut check, "count", Value::from(3));
        }
        check
    };
    let payload = |list: &str, row: bool| {
        dict([
            ("supported", Value::Bool(true)),
            ("wallet", s("w")),
            ("policy", s("private-policy")),
            ("required", Value::from(2)),
            ("total", Value::from(3)),
            ("first_save", Value::Bool(false)),
            ("revision", s("private-revision")),
            ("stored", s("private-stored")),
            ("versions", Value::Bool(true)),
            ("unchecked", Value::Bool(false)),
            ("next", Value::from(7)),
            (list, Value::List(vec![check(row)])),
        ])
    };
    let mut signers = payload("payments", true);
    set(&mut signers, "signers", Value::List(vec![key.clone()]));
    let scope = dict([("workspace_id", s("w1")), ("profile_id", s("p1"))]);
    let mut payment = payload("checks", false);
    set(&mut payment, "row", s("t1"));

    for (name, args, sent, payload, expected) in [
        (
            "ui.transactions.signatures",
            dict([("transaction", s("t1")), ("through", Value::from(9))]),
            dict([
                ("through", Value::from(9)),
                ("expected_scope", scope.clone()),
                ("row", s("t1")),
            ]),
            payment,
            r#""data":{"checks":[{"keys":[{"name":"Alice","named_later":true,"number":2}],"source":"witness","time":"2026-12-22T10:00:00Z"}],"next":7,"required":2,"supported":true,"total":3,"transaction":"t1","unchecked":false,"versions":true,"wallet":"w"}"#,
        ),
        (
            "ui.wallets.signers",
            dict([("wallet", s("w"))]),
            dict([("wallet", s("w")), ("expected_scope", scope.clone())]),
            signers,
            r#""data":{"next":7,"payments":[{"count":3,"keys":[{"name":"Alice","named_later":true,"number":2}],"source":"witness","time":"2026-12-22T10:00:00Z","transaction":"t1"}],"required":2,"signers":[{"name":"Alice","number":2}],"supported":true,"total":3,"unchecked":false,"versions":true,"wallet":"w"}"#,
        ),
    ] {
        let wire = name.replace('.', "_");
        let mut fake = book();
        let mut state = dict([("consented_call_ids", Value::List(vec![]))]);
        let denied = run(&mut fake, &mut state, &wire, args.clone(), true);
        assert_eq!(reason(&denied).as_deref(), Some("agent_access_restricted"));
        set(&mut state, "provider_full_access", Value::Bool(true));
        let denied = run(&mut fake, &mut state, &wire, args.clone(), false);
        assert_eq!(reason(&denied).as_deref(), Some("consent_required"));
        set(
            &mut state,
            "consented_call_ids",
            Value::List(vec![s("call_1")]),
        );
        for field in ["row", "expected_scope", "policy", "names"] {
            let mut bad = args.clone();
            set(&mut bad, field, s("t1"));
            let denied = run(&mut fake, &mut state, &wire, bad, false);
            assert_eq!(reason(&denied).as_deref(), Some("validation"), "{field}");
        }
        assert_eq!(fake.visits, 0);
        let unbound = run(&mut fake, &mut state, &wire, args.clone(), false);
        assert_eq!(reason(&unbound).as_deref(), Some("stale_context"));
        set(&mut state, "scope_workspace_id", s("w1"));
        set(&mut state, "scope_profile_id", s("p2"));
        let switched = run(&mut fake, &mut state, &wire, args.clone(), false);
        assert_eq!(reason(&switched).as_deref(), Some("stale_context"));
        assert!(fake.reads.is_empty());
        set(&mut state, "scope_profile_id", s("p1"));

        fake.payload = Some(payload);
        let output = model_output(&run(&mut fake, &mut state, &wire, args.clone(), false));
        assert_eq!(fake.reads, [format!("{name}:gui")]);
        assert_eq!(fake.read_args[0], sent);
        assert!(output.contains(expected), "{output}");
        assert!(!output.contains("private-"), "{output}");

        // Another book's row or an uncovered wallet looks the same.
        fake.payload = Some(dict([
            ("supported", Value::Bool(false)),
            ("wallet", s("private-wallet")),
        ]));
        let output = model_output(&run(&mut fake, &mut state, &wire, args, false));
        assert!(output.contains(r#""supported":false"#), "{output}");
        assert!(!output.contains("private-"), "{output}");
    }
}

#[test]
fn address_disclosure_needs_full_access_a_frozen_book_and_this_calls_consent() {
    use kassiber_envelope::set;
    let name = "ui_wallets_addresses";
    let args = dict([
        ("wallet", s("w")),
        ("branch", Value::from(1)),
        ("index", Value::from(7)),
        ("count", Value::from(1)),
    ]);
    let mut fake = book();
    let mut state = dict([("consented_call_ids", Value::List(vec![s("call_1")]))]);
    for planned in [false, true] {
        let denied = run(&mut fake, &mut state, name, args.clone(), planned);
        assert_eq!(reason(&denied).as_deref(), Some("agent_access_restricted"));
    }
    set(&mut state, "provider_full_access", Value::Bool(true));
    set(
        &mut state,
        "consented_call_ids",
        Value::List(vec![s("other")]),
    );
    let denied = run(&mut fake, &mut state, name, args.clone(), false);
    assert_eq!(reason(&denied).as_deref(), Some("consent_required"));
    set(
        &mut state,
        "consented_call_ids",
        Value::List(vec![s("call_1")]),
    );
    for (field, value) in [
        ("export", Value::Bool(true)),
        ("expected_scope", empty()),
        ("path", s("file.csv")),
        ("count", Value::from(21)),
        ("count", Value::from(0)),
        ("branch", Value::from(2)),
        ("index", Value::from(2147483648_i64)),
    ] {
        let mut bad = args.clone();
        set(&mut bad, field, value);
        let denied = run(&mut fake, &mut state, name, bad, false);
        assert_eq!(reason(&denied).as_deref(), Some("validation"), "{field}");
    }
    assert_eq!(fake.visits, 0);
    let unbound = run(&mut fake, &mut state, name, args.clone(), false);
    assert_eq!(reason(&unbound).as_deref(), Some("stale_context"));
    set(&mut state, "scope_workspace_id", s("w1"));
    set(&mut state, "scope_profile_id", s("p2"));
    let switched = run(&mut fake, &mut state, name, args.clone(), false);
    assert_eq!(reason(&switched).as_deref(), Some("stale_context"));
    assert!(fake.reads.is_empty());

    set(&mut state, "scope_profile_id", s("p1"));
    let row = dict([
        ("address", s("synthetic-address")),
        ("index", Value::from(7)),
        ("outputs", Value::from(3)),
        ("coins", Value::from(1)),
        ("balance_sat", Value::from(123)),
        ("future_field", s("private-row")),
    ]);
    fake.payload = Some(dict([
        ("wallet", s("w")),
        ("network", s("bitcoin")),
        ("branch", Value::from(1)),
        ("start", Value::from(7)),
        ("tip", Value::from(900000)),
        ("epoch", Value::from(42)),
        ("future_field", s("private-page")),
        ("rows", Value::List(vec![row])),
    ]));
    let result = run(&mut fake, &mut state, name, args, false);
    assert_eq!(fake.reads, ["ui.wallets.addresses:gui"]);
    assert_eq!(get(&fake.read_args[0], "export"), Some(&Value::Bool(false)));
    let output = model_output(&result);
    assert!(output.contains("synthetic-address"), "{output}");
    assert!(output.contains(r#""balance_msat":123000"#));
    assert!(
        !output.contains("private-")
            && !output.contains("epoch")
            && !output.contains("balance_sat")
    );
}

#[test]
fn evidence_inspection_needs_consent_for_this_call() {
    let name = "ui.source_funds.evidence.inspect";
    let args = || dict([("target_transaction", s("t")), ("attachment_id", s("a"))]);
    let mut fake = book();
    for mut state in [
        empty(),
        dict([("consented_call_ids", Value::List(vec![s("call_2")]))]),
    ] {
        let result = run(&mut fake, &mut state, name, args(), false);
        assert_eq!(reason(&result).as_deref(), Some("consent_required"));
        assert_eq!(fake.visits, 0);
    }
    let mut state = dict([("consented_call_ids", Value::List(vec![s("call_1")]))]);
    let _ = run(&mut fake, &mut state, name, args(), false);
    assert_eq!(fake.visits, 1);
}

#[test]
fn egressing_reads_need_a_consent_bound_to_the_call() {
    let arguments = || dict([("connection", s("node"))]);
    {
        let name = "ui.connections.node.snapshot";
        let mut fake = book();
        let mut state = empty();
        let result = run(&mut fake, &mut state, name, arguments(), false);
        assert_eq!(
            reason(&result).as_deref(),
            Some("consent_required"),
            "{name}"
        );
        // A consent for another call does not authorize this one.
        let mut other = dict([("consented_call_ids", Value::List(vec![s("call_2")]))]);
        let result = run(&mut fake, &mut other, name, arguments(), false);
        assert_eq!(
            reason(&result).as_deref(),
            Some("consent_required"),
            "{name}"
        );
        assert_eq!(fake.visits, 0, "{name}");
        // Bound consent reaches the tool over its native route.
        let mut bound = dict([("consented_call_ids", Value::List(vec![s("call_1")]))]);
        let peer_row = || {
            dict([
                ("id", s("chan-id-secret")),
                ("shortChannelId", s("800000x1x0")),
                ("fundingOutpoint", s("outpoint-secret")),
                ("peerAlias", s("peer")),
                ("peerPubkey", s("03peerkey")),
                ("capacitySat", Value::from(5)),
            ])
        };
        fake.payload = Some(dict([
            ("alias", s("my-node")),
            ("pubkey", s("02operatorkey")),
            (
                "connection",
                dict([
                    ("label", s("Node")),
                    ("kind", s("lnd")),
                    ("id", s("conn-id-secret")),
                ]),
            ),
            ("channels", Value::List(vec![peer_row()])),
            ("closedChannels", Value::List(vec![peer_row()])),
            (
                "forwards",
                Value::List(vec![dict([
                    ("id", s("fwd-id-secret")),
                    ("inPeerAlias", s("peer")),
                    ("inShortChannelId", s("800000x1x0")),
                    ("outPeerAlias", s("peer")),
                    ("outShortChannelId", s("800000x1x0")),
                    ("feeMsat", Value::from(7)),
                ])]),
            ),
        ]));
        let result = run(&mut fake, &mut bound, name, arguments(), false);
        assert_eq!(fake.visits, 1, "{name}");
        let output = model_output(&result);
        // `snapshot_to_dict_for_ai`: operational figures and the
        // operator's own label, never a pubkey, peer or channel id.
        for kept in [
            "my-node",
            "\"capacitySat\":5",
            "\"feeMsat\":7",
            "\"label\":\"Node\"",
            "\"pubkey\":null",
        ] {
            assert!(output.contains(kept), "{kept}: {output}");
        }
        for dropped in [
            "02operatorkey",
            "03peerkey",
            "peer\"",
            "800000x1x0",
            "secret",
        ] {
            assert!(!output.contains(dropped), "{dropped}: {output}");
        }
    }
}

#[test]
fn mirror_tools_always_request_the_report_without_desktop_paths() {
    for full_access in [false, true] {
        let mut fake = book();
        let mut state = dict([("provider_full_access", Value::Bool(full_access))]);
        let result = run(
            &mut fake,
            &mut state,
            "ui.reports.privacy_mirror",
            empty(),
            false,
        );
        assert_eq!(get(&result, "ok"), Some(&Value::Bool(true)));
        assert_eq!(fake.reads, ["reports.privacy-mirror:gui"]);
    }
}

#[test]
fn custody_reads_need_full_agent_access() {
    let mut fake = book();
    // A restricted off-device provider, then full access, then on device.
    for (field, allowed) in [
        ("provider_full_access_absent", false),
        ("provider_full_access", true),
        ("provider_on_device", true),
    ] {
        let mut state = dict([("provider_kind", s("remote")), (field, Value::Bool(true))]);
        let result = run(
            &mut fake,
            &mut state,
            "ui.custody.gaps.list",
            empty(),
            false,
        );
        assert_eq!(
            reason(&result).as_deref() == Some("agent_access_restricted"),
            !allowed,
            "{field}"
        );
        if !allowed {
            let remediation = get(&result, "remediation").unwrap();
            assert_eq!(
                get(remediation, "action"),
                Some(&s("enable_full_agent_access"))
            );
            assert_eq!(get(remediation, "desktop_only"), Some(&Value::Bool(true)));
        }
    }
    assert_eq!(
        fake.reads,
        [
            "ui.custody.gaps.list:ai_tool",
            "ui.custody.gaps.list:ai_tool"
        ]
    );
}

#[test]
fn a_restricted_local_provider_cannot_read_custody() {
    let mut fake = book();
    let mut state = dict([
        ("provider_kind", s("local")),
        ("provider_on_device", Value::Bool(true)),
        ("provider_full_access", Value::Bool(false)),
    ]);
    let result = run(
        &mut fake,
        &mut state,
        "ui.custody.gaps.list",
        empty(),
        false,
    );
    assert_eq!(reason(&result).as_deref(), Some("agent_access_restricted"));
    assert!(fake.reads.is_empty());
}

#[test]
fn on_device_only_tools_are_never_offered_to_other_providers() {
    let all = build_responses_tools(None, None, Some("full")).unwrap();
    let remote = strip_on_device_only(all.clone(), false);
    assert!(remote
        .iter()
        .all(|tool| !on_device_only(tool.provider_name())));
    let stripped: Vec<&str> = all
        .iter()
        .filter(|tool| on_device_only(tool.provider_name()))
        .map(|tool| tool.name.as_str())
        .collect();
    assert_eq!(stripped.len(), 14);
    for name in kassiber_ai::consent::PRIVATE_WALLET_READS {
        assert!(stripped.contains(&name), "{name}");
    }
    assert_eq!(strip_on_device_only(all.clone(), true).len(), all.len());
    // The executor refuses them too: after the scope check, as Python does,
    // and before any analysis read or reference.
    let mut fake = book();
    let mut state = dict([("provider_on_device", Value::Bool(false))]);
    let acquire = dict([
        ("backend", s("core")),
        ("subject", s("x")),
        ("chain", s("bitcoin")),
        ("network", s("main")),
        ("direction", s("backward")),
    ]);
    for (name, arguments) in [
        (
            "ui.chain_analysis.sources.list",
            dict([("limit", Value::from(1))]),
        ),
        ("ui.chain_analysis.acquire.plan", acquire),
    ] {
        let result = run(&mut fake, &mut state, name, arguments, true);
        assert_eq!(
            reason(&result).as_deref(),
            Some("agent_access_restricted"),
            "{name}: {result:?}"
        );
        assert_eq!(
            get(&result, "hint"),
            Some(&s("Set the provider's agent access to full in Settings → Assistant, or use the desktop workflow.")),
        );
        assert_eq!(
            get(get(&result, "remediation").unwrap(), "action"),
            Some(&s("enable_full_agent_access"))
        );
    }
    assert!(fake.reads.is_empty());
}

#[test]
fn no_shell_filesystem_secret_or_configuration_tool_exists() {
    const FORBIDDEN: [&str; 14] = [
        "shell",
        "exec",
        "dispatch",
        "filesystem",
        "cli",
        "descriptor",
        "xpub",
        "secret",
        "passphrase",
        "reveal",
        "keychain",
        "providers",
        "unlock",
        "settings.",
    ];
    for tool in tools() {
        let kind = tool.daemon_kind.as_deref().unwrap_or("");
        for word in FORBIDDEN {
            assert!(
                !tool.name.contains(word) && !kind.contains(word),
                "{} names {word}",
                tool.name
            );
        }
        assert!(
            kind.is_empty() || kind == "status" || kind.starts_with("ui."),
            "{kind}"
        );
        for prefix in ["ui.backends.", "ui.wallets."] {
            if kind.starts_with(prefix) {
                assert!(
                    [
                        "ui.backends.list",
                        // Fixed network questions; the answer carries the
                        // backend's name and kind, never its URL or credentials.
                        "ui.backends.query",
                        "ui.wallets.list",
                        "ui.wallets.utxos",
                        "ui.wallets.addresses",
                        // Saved checks and names, never a fingerprint.
                        "ui.wallets.signers",
                        "ui.wallets.identify",
                        "ui.wallets.analyze_file",
                        "ui.wallets.sync",
                        // Rows from an attached file or document into a file
                        // wallet (kind custom): no descriptor, backend or key.
                        "ui.wallets.import_attachment.plan",
                        "ui.wallets.import_attachment.apply",
                        "ui.wallets.import_document.plan",
                        "ui.wallets.import_document.apply",
                        "ui.wallets.read_document",
                        // A desktop handoff card naming a source kind; the
                        // user enters the source in the wizard.
                        "ui.wallets.request_input",
                        // Local account metadata, balances and observed activity only.
                        "ui.wallets.groups.activity",
                        "ui.wallets.groups.list",
                        "ui.wallets.groups.options",
                        "ui.wallets.groups.save",
                        "ui.wallets.groups.dissolve",
                        // Balance checkpoints: compared figures, never a
                        // source's configuration (docs/reference/ai.md#balance-checkpoints).
                        "ui.wallets.checkpoints.list",
                        "ui.wallets.checkpoints.add",
                        "ui.wallets.checkpoints.remove",
                        // Coins checked against a backend: outpoints and
                        // amounts, never scripts, addresses or a URL.
                        "ui.wallets.checkpoints.check",
                        // Coin counts and fees by script type; no scripts.
                        "ui.wallets.spend_cost",
                        // The balance walk: counted and left-out msat per
                        // row, never a source's configuration.
                        "ui.wallets.balance_trace"
                    ]
                    .contains(&kind),
                    "{kind} configures sources"
                );
            }
        }
    }
}

#[test]
fn results_are_redacted_before_they_leave_the_executor() {
    let mut fake = book();
    fake.payload = Some(dict([
        (
            "note",
            s("see https://private.example/x?token=a and /Users/alice/tax/file.pdf"),
        ),
        ("api_token", s("sk-abcdef123456")),
        ("debug", s("Traceback")),
        ("descriptor", s("wpkh(xpub...)")),
    ]));
    let mut state = empty();
    let result = run(&mut fake, &mut state, "ui.rates.summary", empty(), false);
    let output = model_output(&result);
    for private in [
        "private.example",
        "/Users/alice",
        "sk-abcdef",
        "Traceback",
        "xpub",
    ] {
        assert!(!output.contains(private), "{private} in {output}");
    }
    // Since the 5h/5i floor the URL's span runs to the end of the line and
    // takes the path with it, as redact_ai_tool_result does ("see <redacted-url>").
    assert!(output.contains("<redacted-url>"));
}

#[test]
fn economics_is_a_scoped_local_read_with_bounded_events() {
    for query in [
        "Wie hoch war mein Aufpreis zum Marktpreis?",
        "What premium did I pay?",
    ] {
        let messages = [dict([("role", s("user")), ("content", s(query))])];
        let offered = build_responses_tools(Some(&messages), None, Some("core")).unwrap();
        assert!(offered.iter().any(|tool| tool.name == "ui.transfers.list"));
    }
    let mut fake = book();
    let mut state = empty();
    let name = "ui_transfers_list";
    let args = dict([
        ("economics", Value::Bool(true)),
        ("limit", 25.into()),
        ("offset", 50.into()),
        ("annual_index", 0.into()),
    ]);
    fake.payload = Some(dict([
        (
            "events",
            Value::List(vec![dict([("effective_rate", s("49567.12345678"))])]),
        ),
        ("input_version", 17.into()),
    ]));
    fake.maintained = Some(dict([("processed", Value::Bool(true))]));
    let result = run(&mut fake, &mut state, name, args.clone(), false);
    assert_eq!(get(&result, "ok"), Some(&Value::Bool(true)), "{result:?}");
    assert_eq!(fake.reads, ["ui.transfers.list:ai_tool"]);
    assert_eq!(fake.read_args.as_slice(), std::slice::from_ref(&args));
    assert!(fake.writes.is_empty());
    assert!(get(&result, "auto_journal_process").is_none());
    assert!(model_output(&result).contains("49567.12345678"));
    for (field, value) in [
        ("economics", s("true")),
        ("timeline_paths", Value::Bool(true)),
        ("group_routes", Value::Bool(true)),
        ("limit", 251.into()),
        ("limit", 0.into()),
        ("offset", Value::Int((-1).into())),
        ("annual_index", Value::Int((-1).into())),
        ("profile", s("other")),
        ("priced", Value::Bool(true)),
        ("include_unlinked", Value::Bool(true)),
    ] {
        let mut invalid = args.clone();
        kassiber_envelope::set(&mut invalid, field, value);
        let result = run(&mut fake, &mut state, name, invalid, false);
        assert_eq!(get(&result, "ok"), Some(&Value::Bool(false)), "{result:?}");
    }
    assert_eq!(fake.visits, 1);
}

#[test]
fn cash_flow_visuals_read_the_dashboard_between_exact_bounds() {
    // The Transactions dashboard refuses a bounded period without both
    // `since` and `until`; `all` reads unbounded.
    for (period, bounded) in [
        ("1year", true),
        ("30days", true),
        ("ytd", true),
        ("all", false),
    ] {
        let mut fake = book();
        let mut state = empty();
        let result = run(
            &mut fake,
            &mut state,
            "ui_visuals_render",
            dict([("source", s("cash_flow")), ("period", s(period))]),
            false,
        );
        assert_eq!(get(&result, "ok"), Some(&Value::Bool(true)), "{result:?}");
        let index = fake
            .reads
            .iter()
            .position(|r| r.starts_with("ui.transactions.dashboard:"))
            .expect("the dashboard read");
        let args = &fake.read_args[index];
        assert_eq!(get(args, "period"), Some(&s(period)));
        let bound = |key| match get(args, key) {
            Some(Value::Str(text)) => Some(format!("{text:?}")),
            _ => None,
        };
        let (since, until) = (bound("since"), bound("until"));
        assert_eq!(since.is_some(), bounded, "{period}: {args:?}");
        assert_eq!(until.is_some(), bounded, "{period}: {args:?}");
        if let (Some(since), Some(until)) = (since, until) {
            assert!(since < until, "{period}: {since} .. {until}");
        }
    }
}

#[test]
fn size_rankings_read_payments_not_own_wallet_transfers() {
    // A transfer between the book's own wallets shows only its fee but sorts
    // by the whole amount moved; "largest outgoing" must not rank those.
    for direction in [Some("outbound"), Some("inbound"), None] {
        for sort in ["largest", "smallest"] {
            let mut fake = book();
            fake.payload = Some(dict([
                ("txs", Value::List(Vec::new())),
                ("total", Value::from(7)),
            ]));
            let mut arguments = vec![("source", s("transactions")), ("sort", s(sort))];
            if let Some(direction) = direction {
                arguments.push(("direction", s(direction)));
            }
            let mut state = empty();
            let result = run(
                &mut fake,
                &mut state,
                "ui_visuals_render",
                dict(arguments),
                false,
            );
            assert_eq!(get(&result, "ok"), Some(&Value::Bool(true)), "{result:?}");
            let read: Vec<Value> = fake
                .reads
                .iter()
                .zip(&fake.read_args)
                .filter(|(kind, _)| kind.starts_with("ui.transactions.list:"))
                .map(|(_, args)| args.clone())
                .collect();
            assert_eq!(read.len(), 1, "{sort} {direction:?}: {read:?}");
            let args = &read[0];
            assert_eq!(get(args, "view"), Some(&s("observations")));
            assert_eq!(get(args, "flow"), Some(&s("payments")));
            assert_eq!(
                get(args, "direction").filter(|v| **v != Value::Null),
                direction.map(s).as_ref()
            );
            assert_eq!(
                get(args, "order"),
                Some(&s(if sort == "largest" { "desc" } else { "asc" }))
            );
        }
    }
}

#[test]
fn stale_journal_figures_never_reach_the_model() {
    // #681: an AI read of unprocessed journals gets an explicit state and
    // `null` figures, never zeros that read as "nothing booked".
    let mut fake = book();
    fake.payload = Some(dict([
        (
            "status",
            dict([
                ("needsJournals", Value::Bool(true)),
                ("lastProcessedAt", Value::Null),
            ]),
        ),
        ("recent", Value::List(vec![s("entry")])),
    ]));
    let mut state = empty();
    let result = run(
        &mut fake,
        &mut state,
        "ui.journals.snapshot",
        empty(),
        false,
    );
    let data = get(get(&result, "envelope").unwrap(), "data").unwrap();
    assert_eq!(get(data, "status"), Some(&s("unavailable")));
    assert_eq!(get(data, "reason"), Some(&s("journals_never_processed")));
    assert_eq!(get(data, "recent"), Some(&Value::Null));
}

#[test]
fn scoped_reads_check_the_frozen_project_and_book() {
    let mut fake = book();
    fake.in_scope = false;
    let mut state = empty();
    let result = run(&mut fake, &mut state, "ui.rates.summary", empty(), false);
    assert_eq!(reason(&result).as_deref(), Some("stale_context"));
    let mut fake = book();
    let mut state = dict([
        ("scope_workspace_id", s("w1")),
        ("scope_profile_id", s("p2")),
    ]);
    let result = run(&mut fake, &mut state, "ui.rates.summary", empty(), false);
    assert_eq!(reason(&result).as_deref(), Some("stale_context"));
    assert!(fake.reads.is_empty());
    let mut state = dict([
        ("scope_workspace_id", s("w1")),
        ("scope_profile_id", s("p1")),
    ]);
    let result = run(&mut fake, &mut state, "ui.rates.summary", empty(), false);
    assert_eq!(get(&result, "ok"), Some(&Value::Bool(true)));
}

#[test]
fn book_set_reads_refuse_missing_or_changed_scope_even_after_consent() {
    use kassiber_envelope::set;

    for (name, args) in [
        ("ui.profiles.snapshot", empty()),
        (
            "ui.workspace.overview.snapshot",
            dict([("workspace_id", s("w1"))]),
        ),
    ] {
        let mut fake = book();
        let mut state = consented();
        set(&mut state, "scope_workspace_id", s("w1"));
        let result = run(&mut fake, &mut state, name, args.clone(), false);
        assert_eq!(reason(&result).as_deref(), Some("validation"));
        set(&mut state, "cross_book_read_allowed", Value::Bool(true));
        let result = run(&mut fake, &mut state, name, args.clone(), false);
        assert_eq!(reason(&result).as_deref(), Some("stale_context"));
        set(&mut state, "scope_profile_id", s("p2"));
        let result = run(&mut fake, &mut state, name, args, false);
        assert_eq!(reason(&result).as_deref(), Some("stale_context"));
        assert!(fake.reads.is_empty());
    }
}

#[test]
fn refresh_reads_report_journal_processing_unless_disabled() {
    let mut fake = book();
    fake.maintained = Some(dict([("processed_transactions", Value::from(2))]));
    let mut state = empty();
    let result = run(&mut fake, &mut state, "ui.reports.summary", empty(), false);
    assert!(get(&result, "auto_journal_process").is_some());
    assert!(get(&state, "auto_journal_process").is_some());
    let mut state = dict([("read_maintenance", s("disabled"))]);
    let result = run(&mut fake, &mut state, "ui.reports.summary", empty(), false);
    assert!(get(&result, "auto_journal_process").is_none());
    let result = run(&mut fake, &mut empty(), "ui.rates.summary", empty(), false);
    assert!(get(&result, "auto_journal_process").is_none());
    // A model calls by wire name and refreshes the same (09912e4c0).
    let result = run(
        &mut fake,
        &mut empty(),
        "ui_reports_summary",
        empty(),
        false,
    );
    assert!(get(&result, "auto_journal_process").is_some());
}

#[test]
fn once_only_grants_are_never_remembered() {
    let state = Arc::new(ConsentState::default());
    let cancelled = AtomicBool::new(false);
    for (tool, remembered) in [
        ("ui.review.apply", false),
        ("ui.maintenance.configure", false),
        ("ui.source_funds.evidence.inspect", false),
        ("ui.wallets.sync", true),
    ] {
        assert_eq!(once_only(tool), !remembered);
        let waiter = {
            let state = Arc::clone(&state);
            let tool = tool.to_owned();
            std::thread::spawn(move || {
                state.wait(
                    "c1",
                    &tool,
                    &AtomicBool::new(false),
                    Duration::from_secs(5),
                    false,
                    false,
                )
            })
        };
        while !state.record("c1", "allow_session") {
            std::thread::sleep(Duration::from_millis(1));
        }
        let decision = waiter.join().unwrap();
        assert_eq!(
            decision,
            if remembered {
                "allow_session"
            } else {
                "allow_once"
            }
        );
        assert_eq!(state.has_session_allow(tool, false), remembered, "{tool}");
        // The same tool with a network request asks again.
        assert!(!state.has_session_allow(tool, true), "{tool}");
        let again = state.wait(
            "c2",
            tool,
            &cancelled,
            Duration::from_millis(30),
            false,
            false,
        );
        assert_eq!(
            again,
            if remembered {
                "allow_session"
            } else {
                "consent_timeout"
            },
            "{tool}"
        );
    }
}

#[test]
fn permission_modes_approve_without_asking_or_release_waiting_calls() {
    use kassiber_ai::consent::SessionAllows;
    let allows = SessionAllows::default();
    let state = Arc::new(ConsentState::new(Arc::clone(&allows)));
    assert_eq!(state.permission_mode(), "approval");
    // `approval` asks for everything.
    assert_eq!(state.preapproval("ui.transfers.pair", true, false), None);
    // `auto` approves a reversible tool that stays on this machine only.
    state.set_permission_mode("auto");
    assert_eq!(
        state.preapproval("ui.transfers.pair", true, false),
        Some("mode_auto")
    );
    assert_eq!(state.preapproval("ui.wallets.sync", true, true), None);
    assert_eq!(
        state.preapproval("ui.transfers.rules.apply", false, false),
        None
    );
    // `full_access` approves everything, once-only and network tools too.
    state.set_permission_mode("full_access");
    assert_eq!(
        state.preapproval("ui.review.apply", false, true),
        Some("mode_full_access")
    );
    // A mode switch releases the waiting calls it approves, in order.
    state.set_permission_mode("approval");
    let spawn = |call: &'static str, reversible: bool, egresses: bool| {
        let state = Arc::clone(&state);
        std::thread::spawn(move || {
            state.wait(
                call,
                "ui.transfers.pair",
                &AtomicBool::new(false),
                Duration::from_secs(5),
                reversible,
                egresses,
            )
        })
    };
    let reversible = spawn("c-rev", true, false);
    let network = spawn("c-net", true, true);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while state.waiting() < 2 {
        assert!(
            std::time::Instant::now() < deadline,
            "waiters never registered"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let released = state.set_permission_mode("auto");
    assert_eq!(released, ["c-rev"]);
    assert_eq!(reversible.join().unwrap(), "mode_auto");
    let released = state.set_permission_mode("full_access");
    assert_eq!(released, ["c-net"]);
    assert_eq!(network.join().unwrap(), "mode_full_access");
    // "Allow for this chat" lives in the shared session set.
    state.set_permission_mode("approval");
    allows.lock().unwrap().insert("ui.transfers.pair".into());
    assert_eq!(
        state.preapproval("ui.transfers.pair", false, false),
        Some("allow_session")
    );
    assert_eq!(state.preapproval("ui.transfers.pair", false, true), None);
    allows.lock().unwrap().insert("ui.review.apply".into());
    assert_eq!(state.preapproval("ui.review.apply", false, false), None);
}

#[test]
fn consent_waits_end_on_decision_cancel_or_timeout() {
    let state = ConsentState::default();
    assert!(!state.record("unknown", "allow_once"), "nobody waits on it");
    state.expect("early");
    assert!(
        state.record("early", "deny"),
        "an expected call takes a decision before the wait"
    );
    assert_eq!(
        state.wait(
            "early",
            "ui.wallets.sync",
            &AtomicBool::new(false),
            Duration::from_secs(1),
            false,
            false
        ),
        "deny"
    );
    assert_eq!(
        state.wait(
            "x",
            "ui.wallets.sync",
            &AtomicBool::new(true),
            Duration::from_secs(1),
            false,
            false
        ),
        "cancelled"
    );
    let started = std::time::Instant::now();
    assert_eq!(
        state.wait(
            "y",
            "ui.wallets.sync",
            &AtomicBool::new(false),
            Duration::from_millis(40),
            false,
            false
        ),
        "consent_timeout"
    );
    assert!(started.elapsed() >= Duration::from_millis(40));
    // A finished wait forgets its call: a late decision is refused.
    assert!(!state.record("y", "allow_once"));
    assert_eq!(
        kassiber_ai::consent::CONSENT_TIMEOUT,
        Duration::from_secs(300)
    );
}

#[test]
fn auto_reads_never_run_egressing_tools() {
    use kassiber_ai::executor::run_auto_reads;
    use kassiber_ai::planner::AutoRead;
    let mut fake = book();
    let mut state = dict([(
        "advertised_tools",
        Value::List(vec![s("ui_connections_node_snapshot"), s("status")]),
    )]);
    let planned = [
        AutoRead {
            name: "ui.connections.node.snapshot",
            arguments: dict([("connection", s("node"))]),
        },
        AutoRead {
            name: "status",
            arguments: empty(),
        },
    ];
    let mut records = Vec::new();
    let mut runtime = Runtime {
        data_root: "/data",
        state: &mut state,
    };
    let context = run_auto_reads(
        &planned,
        &mut runtime,
        &mut fake,
        &mut |record| records.push(record),
        &|| false,
    );
    // The status record, then one call and one result: only `status` ran.
    assert_eq!(records.len(), 3);
    assert_eq!(fake.visits, 1);
    assert!(context.is_some());
    for record in &records {
        let text = format!("{record:?}");
        assert!(!text.contains("node.snapshot"), "{text}");
    }
}

fn write(
    book: &mut FakeBook,
    state: &mut Value,
    name: &str,
    arguments: Value,
    audit: Option<&CustodyAudit>,
) -> Value {
    let call = ParsedCall::new("call_1", name, arguments);
    let mut runtime = Runtime {
        data_root: "/data",
        state,
    };
    execute_mutating(&call, &mut runtime, book, audit)
}

fn consented() -> Value {
    dict([("consented_call_ids", Value::List(vec![s("call_1")]))])
}

fn audit() -> CustodyAudit {
    CustodyAudit {
        provider_kind: "local".into(),
        model: "m".into(),
        consent_decision: "allow_once".into(),
        consent_requested_at: "2026-01-01T00:00:00Z".into(),
        consent_decided_at: "2026-01-01T00:00:01Z".into(),
    }
}

#[test]
fn mutating_tools_run_only_with_a_consent_bound_to_the_call() {
    for tool in tools()
        .iter()
        .filter(|tool| tool.kind_class == KindClass::Mutating)
    {
        let mut fake = book();
        let name = tool.name.as_str();
        // No consent, or a consent for another call: nothing runs.
        for mut state in [
            empty(),
            dict([("consented_call_ids", Value::List(vec![s("call_2")]))]),
            dict([("consented_call_ids", s("call_1"))]),
        ] {
            if name == "ui.custody.review.apply" {
                kassiber_envelope::set(&mut state, "provider_full_access", Value::Bool(true));
            }
            let result = write(&mut fake, &mut state, name, empty(), Some(&audit()));
            assert_eq!(
                reason(&result).as_deref(),
                Some("consent_required"),
                "{name}"
            );
        }
        assert_eq!(
            (fake.visits, fake.writes.len(), fake.audits.len()),
            (0, 0, 0),
            "{name}"
        );
    }
}

#[test]
fn a_chat_file_kept_as_evidence_never_names_the_file_to_a_restricted_provider() {
    let stored = || {
        dict([
            ("id", s("att-1")),
            ("original_filename", s("statement_max.mustermann.pdf")),
            ("filename", s("statement_max.mustermann.pdf")),
            ("label", s("statement_max.mustermann.pdf")),
            ("display_label", s("statement_max.mustermann.pdf")),
        ])
    };
    let chat_files = Value::List(vec![dict([
        ("id", s("file-1")),
        ("source_file", s("/chat/statement_max.mustermann.pdf")),
        ("filename", s("statement_max.mustermann.pdf")),
        ("kind", s("pdf")),
    ])]);
    for full_access in [false, true] {
        let mut fake = book();
        fake.payload = Some(stored());
        let mut state = consented();
        kassiber_envelope::set(&mut state, "chat_files", chat_files.clone());
        kassiber_envelope::set(&mut state, "provider_full_access", Value::Bool(full_access));
        let result = write(
            &mut fake,
            &mut state,
            "ui.attachments.add_from_chat",
            dict([("transaction", s("tx-1")), ("file", s("file-1"))]),
            None,
        );
        assert_eq!(fake.writes, ["ui.attachments.add:ai_tool"]);
        // The managed copy is made from the grant's file, named by it.
        assert_eq!(
            get(&fake.written[0], "file"),
            Some(&s("/chat/statement_max.mustermann.pdf"))
        );
        let text = format!("{result:?}");
        assert_eq!(text.contains("mustermann"), full_access, "{text}");
    }
}

#[test]
fn history_restore_keeps_the_desktop_undo_guards_out_of_ai_arguments() {
    let entry = get_tool("ui.transactions.history.revert").unwrap();
    let args = dict([
        ("transaction", s("tx")),
        ("event", s("edit")),
        ("field", s("excluded")),
    ]);
    kassiber_ai::validate::validate_arguments(entry, &args).unwrap();
    for guard in ["require_current_exclusion", "require_current"] {
        let mut args = args.clone();
        kassiber_envelope::set(&mut args, guard, Value::Bool(true));
        assert!(kassiber_ai::validate::validate_arguments(entry, &args).is_err());
    }
}

#[test]
fn mutating_tools_run_only_when_advertised_this_turn() {
    let mut fake = book();
    let mut state = consented();
    kassiber_envelope::set(
        &mut state,
        "advertised_tools",
        Value::List(vec![s("ui_transactions_metadata_update")]),
    );
    let arguments = || dict([("transaction", s("a")), ("note", s("n"))]);
    let denied = write(
        &mut fake,
        &mut state,
        "ui_transactions_history_revert",
        dict([("transaction", s("a")), ("event", s("e"))]),
        None,
    );
    assert_eq!(reason(&denied).as_deref(), Some("tool_not_advertised"));
    assert_eq!(fake.visits, 0);
    let allowed = write(
        &mut fake,
        &mut state,
        "ui_transactions_metadata_update",
        arguments(),
        None,
    );
    assert_eq!(get(&allowed, "ok"), Some(&Value::Bool(true)), "{allowed:?}");
    // Edits are authored by the assistant, whatever the model asked for.
    assert_eq!(fake.writes, vec!["ui.transactions.metadata.update:ai_tool"]);
    assert_eq!(get(&fake.written[0], "source"), Some(&s("ai_tool")));
}

#[test]
fn scoped_receipt_requests_offer_lookup_and_export_but_no_raw_preview() {
    for request in [
        "Create a payment receipt",
        "Bitte eine Transaktionsbestätigung",
    ] {
        let messages = [dict([("role", s("user")), ("content", s(request))])];
        let selected = build_responses_tools(Some(&messages), None, Some("scoped")).unwrap();
        let offered = |name| selected.iter().any(|entry| entry.name == name);
        assert!(offered("ui.transactions.resolve"));
        assert!(offered("ui.reports.export"));
        assert!(!offered("ui.reports.preview_layout"));
    }
}

#[test]
fn confirmation_export_requires_scope_and_only_projects_pdf_metadata() {
    use kassiber_envelope::set;

    let mut fake = book();
    let mut state = consented();
    let args = dict([
        ("report", s("transaction_confirmation")),
        ("format", s("pdf")),
        ("transaction", s("tx-id")),
        ("language", s("de-CH")),
    ]);
    let tool = "ui.reports.export";
    let missing = write(&mut fake, &mut state, tool, args.clone(), None);
    assert_eq!(reason(&missing).as_deref(), Some("stale_context"));
    set(&mut state, "scope_workspace_id", s("w1"));
    set(&mut state, "scope_profile_id", s("p1"));
    for (field, invalid) in [
        ("transaction", s(" tx-id")),
        ("format", s("xlsx")),
        ("language", s("fr")),
        ("amounts", s("usd")),
        ("privacy_mode", Value::Bool(true)),
        ("draft", Value::Bool(true)),
        ("workspace_id", s("w2")),
        ("transactions", Value::List(vec![s("tx-id")])),
        ("report", s("full")),
    ] {
        let mut bad = args.clone();
        set(&mut bad, field, invalid);
        let denied = write(&mut fake, &mut state, tool, bad, None);
        assert_eq!(reason(&denied).as_deref(), Some("validation"), "{denied:?}");
    }
    assert!(fake.writes.is_empty());
    fake.payload = Some(dict([
        ("file", s("/private/receipt.pdf")),
        ("pdf_hex", s("secret")),
        ("sheets", Value::List(vec![s("secret")])),
        ("bytes", Value::Int(123.into())),
        ("pages", Value::Int(1.into())),
    ]));
    let result = write(&mut fake, &mut state, tool, args, None);
    assert_eq!(
        fake.writes,
        ["ui.reports.export_transaction_confirmation_pdf:gui"]
    );
    assert_eq!(
        fake.written,
        [dict([
            ("transaction_id", s("tx-id")),
            ("language", s("de-CH")),
            ("amounts", s("original")),
            ("workspace_id", s("w1")),
            ("profile_id", s("p1")),
        ])]
    );
    let data = get(get(&result, "envelope").unwrap(), "data").unwrap();
    assert_eq!(get(data, "bytes"), Some(&Value::Int(123.into())));
    for key in ["file", "pdf_hex", "sheets"] {
        assert!(get(data, key).is_none());
    }
}

#[test]
fn a_proof_is_forwarded_only_where_one_exists_and_says_when_it_asks_servers() {
    let mut fake = book();
    let mut state = consented();
    let load = |raw: &str| kassiber_pytext::loads(raw).unwrap();
    for (tool, raw) in [
        (
            "ui.reports.export",
            r#"{"report":"wealth","format":"pdf","proof":true}"#,
        ),
        (
            "ui.source_funds.export",
            r#"{"case":"c1","format":"bundle","proof":true}"#,
        ),
    ] {
        let refused = write(&mut fake, &mut state, tool, load(raw), None);
        assert_eq!(reason(&refused).as_deref(), Some("validation"), "{raw}");
    }
    assert!(fake.writes.is_empty());
    let report = load(r#"{"report":"full","format":"csv","proof":true}"#);
    let funds = load(r#"{"case":"c1","format":"pdf","proof":true}"#);
    write(
        &mut fake,
        &mut state,
        "ui.reports.export",
        report.clone(),
        None,
    );
    write(
        &mut fake,
        &mut state,
        "ui.source_funds.export",
        funds.clone(),
        None,
    );
    assert_eq!(
        fake.writes,
        [
            "ui.reports.export_csv:worker",
            "ui.source_funds.export_pdf:worker"
        ]
    );
    for written in &fake.written {
        assert_eq!(get(written, "proof"), Some(&Value::Bool(true)));
    }
    let entry = |name| kassiber_ai::get_tool(name).unwrap();
    assert!(!entry("ui.reports.export").egresses_with(&report));
    assert!(entry("ui.source_funds.export").egresses_with(&funds));
    let plain = load(r#"{"case":"c1","format":"pdf"}"#);
    assert!(!entry("ui.source_funds.export").egresses_with(&plain));
}

#[test]
fn report_exports_never_silently_drop_wallet_filters() {
    let mut fake = book();
    let mut state = consented();
    let tool = "ui.reports.export";
    for raw in [
        r#"{"report":"summary","format":"pdf","wallet":"a","wallets":["b"]}"#,
        r#"{"report":"wealth","format":"csv","wallets":[]}"#,
        r#"{"report":"wealth","format":"pdf","wallets":["a"," "]}"#,
        r#"{"report":"full","format":"csv","wallet":""}"#,
        r#"{"report":"full","format":"pdf","wallets":["a","b"]}"#,
        r#"{"report":"austrian_e1kv","year":2025,"format":"xlsx","wallets":["a"]}"#,
        r#"{"report":"austrian_e1kv","year":2025,"format":"pdf","wallet":"a"}"#,
        r#"{"report":"austrian_e1kv","year":2025,"format":"all","wallet":"a"}"#,
        r#"{"report":"austrian_e1kv","year":2025,"format":"all","proof":true}"#,
        r#"{"report":"austrian_e1kv","year":2025,"format":"all","as_of":"2025-01-01"}"#,
        r#"{"report":"austrian_e1kv","format":"all"}"#,
        r#"{"report":"full","format":"all","year":2024}"#,
        r#"{"report":"full","format":"all","proof":true}"#,
        r#"{"report":"full","format":"all","verify":true,"privacy_mode":true}"#,
        r#"{"report":"annual","format":"all"}"#,
        r#"{"report":"annual","format":"pdf","year":2024,"wallet":"a"}"#,
        r#"{"report":"annual","format":"all","year":2024,"proof":true}"#,
        r#"{"report":"full","format":"xlsx","year":2025}"#,
        r#"{"report":"capital_gains","format":"csv","wallet":"a"}"#,
        r#"{"report":"capital_gains","format":"csv","draft":true}"#,
        r#"{"report":"full","format":"pdf","transaction":"tx1"}"#,
        r#"{"report":"summary","format":"pdf","year":2024,"wallet":"w","verify":true}"#,
        r#"{"report":"audit_package","format":"package","privacy_mode":true}"#,
        r#"{"report":"full","format":"csv","as_of":"2025-01-02"}"#,
        r#"{"report":"full","format":"xlsx","verify":true,"privacy_mode":true}"#,
        r#"{"report":"audit_package","format":"package","wallet":"a"}"#,
    ] {
        let args = kassiber_pytext::loads(raw).unwrap();
        let result = write(&mut fake, &mut state, tool, args, None);
        assert_eq!(
            reason(&result).as_deref(),
            Some("validation"),
            "{raw}: {result:?}"
        );
    }
    assert!(fake.writes.is_empty());
    for format in ["all", "xlsx"] {
        for (flag, expected) in [(None, false), (Some(false), false), (Some(true), true)] {
            let mut args = dict([
                ("report", s("full")),
                ("format", s(format)),
                ("wallet", s("cold")),
            ]);
            if let Some(flag) = flag {
                kassiber_envelope::set(&mut args, "verify", Value::Bool(flag));
            }
            let result = write(&mut fake, &mut state, tool, args, None);
            assert_eq!(get(&result, "ok"), Some(&Value::Bool(true)), "{result:?}");
            let written = fake.written.pop().unwrap();
            assert_eq!(get(&written, "wallet"), Some(&s("cold")));
            assert_eq!(get(&written, "verify"), Some(&Value::Bool(expected)));
        }
    }
    for report in ["summary", "wealth"] {
        let wallets = Value::List(vec![s("cold"), s("savings")]);
        let args = dict([
            ("report", s(report)),
            ("format", s("pdf")),
            ("wallets", wallets.clone()),
        ]);
        let result = write(&mut fake, &mut state, tool, args, None);
        assert_eq!(get(&result, "ok"), Some(&Value::Bool(true)), "{result:?}");
        assert_eq!(fake.written.pop(), Some(dict([("wallets", wallets)])));
    }
}

#[test]
fn mutating_tools_check_the_frozen_project_and_book() {
    let mut fake = book();
    fake.in_scope = false;
    let mut state = consented();
    let result = write(
        &mut fake,
        &mut state,
        "ui.loans.unmark",
        dict([("txid", s("a"))]),
        None,
    );
    assert_eq!(reason(&result).as_deref(), Some("stale_context"));
    let mut fake = book();
    let mut state = consented();
    kassiber_envelope::set(&mut state, "scope_workspace_id", s("w1"));
    kassiber_envelope::set(&mut state, "scope_profile_id", s("other"));
    let result = write(
        &mut fake,
        &mut state,
        "ui.loans.unmark",
        dict([("txid", s("a"))]),
        None,
    );
    assert_eq!(reason(&result).as_deref(), Some("stale_context"));
    assert!(fake.writes.is_empty());
}

#[test]
fn pdf_and_audit_package_exports_run_under_their_own_kinds() {
    let mut fake = book();
    let mut state = consented();
    // The commercial evidence review reaches its desktop route.
    let result = write(
        &mut fake,
        &mut state,
        "ui.btcpay.provenance.review",
        dict([("link", s("l")), ("state", s("suggested"))]),
        None,
    );
    assert_eq!(get(&result, "ok"), Some(&Value::Bool(true)), "{result:?}");
    assert_eq!(fake.writes, ["ui.btcpay.provenance.review:gui"]);
    fake.writes.clear();
    fake.written.clear();
    // Every export target runs, saved locally, under its own kind.
    for (arguments, kind) in [
        (
            dict([("report", s("full")), ("format", s("csv"))]),
            "ui.reports.export_csv",
        ),
        (
            dict([("report", s("full")), ("format", s("pdf"))]),
            "ui.reports.export_pdf",
        ),
        (
            dict([
                ("report", s("audit_package")),
                ("format", s("package")),
                ("transaction", s("a")),
            ]),
            "ui.reports.export_audit_package",
        ),
        (
            dict([
                ("report", s("exit_tax")),
                ("format", s("pdf")),
                ("departure_date", s("2025-06-30")),
                ("destination", s("eu_eea")),
            ]),
            "ui.reports.export_exit_tax_pdf",
        ),
        (
            dict([
                ("report", s("wealth")),
                ("format", s("pdf")),
                ("as_of", s("2025-12-31")),
                ("privacy_mode", Value::Bool(true)),
                ("draft", Value::Bool(true)),
            ]),
            "ui.reports.export_wealth_pdf",
        ),
    ] {
        let priced_pdf = matches!(
            kind,
            "ui.reports.export_wealth_pdf" | "ui.reports.export_exit_tax_pdf"
        );
        fake.payload = priced_pdf.then(|| dict([("missing_rates", Value::Bool(true))]));
        let result = write(&mut fake, &mut state, "ui.reports.export", arguments, None);
        fake.payload = None;
        let envelope = get(&result, "envelope").unwrap_or_else(|| panic!("{result:?}"));
        assert_eq!(get(envelope, "kind"), Some(&s(kind)));
        let data = get(envelope, "data").unwrap();
        assert_eq!(get(data, "artifact_kind"), Some(&s(kind)));
        assert_eq!(get(data, "saved_locally"), Some(&Value::Bool(true)));
        if priced_pdf {
            assert_eq!(get(data, "missing_rates"), Some(&Value::Bool(true)));
        }
    }
    for (format, kind) in [
        ("pdf", "ui.source_funds.export_pdf"),
        ("bundle", "ui.source_funds.export_bundle"),
    ] {
        let result = write(
            &mut fake,
            &mut state,
            "ui.source_funds.export",
            dict([("case", s(" c ")), ("format", s(format))]),
            None,
        );
        let envelope = get(&result, "envelope").unwrap_or_else(|| panic!("{result:?}"));
        assert_eq!(get(envelope, "kind"), Some(&s(kind)));
    }
    assert_eq!(
        fake.writes,
        vec![
            "ui.reports.export_csv:gui",
            "ui.reports.export_pdf:gui",
            "ui.reports.export_audit_package:gui",
            "ui.reports.export_exit_tax_pdf:gui",
            "ui.reports.export_wealth_pdf:gui",
            "ui.source_funds.export_pdf:gui",
            "ui.source_funds.export_bundle:gui",
        ]
    );
    // The package receives its scope field; a case reference is stripped.
    assert_eq!(fake.written[2], dict([("transaction", s("a"))]));
    assert_eq!(
        fake.written[4],
        dict([
            ("as_of", s("2025-12-31")),
            ("privacy_mode", Value::Bool(true)),
            ("draft", Value::Bool(true)),
        ])
    );
    assert_eq!(fake.written[5], dict([("case", s("c"))]));
}

#[test]
fn dataset_imports_are_bound_to_the_completed_preview() {
    let mut fake = book();
    let mut state = consented();
    kassiber_envelope::set(&mut state, "provider_on_device", Value::Bool(true));
    let manifest = || {
        dict([
            ("dataset_key", s("k")),
            ("name", s("n")),
            ("version", s("1")),
            ("chain", s("bitcoin")),
            ("network", s("main")),
            ("source", s("s")),
            ("license", s("l")),
            ("attribution_method", s("a")),
            ("visibility", s("public")),
        ])
    };
    let arguments = || {
        dict([
            ("source_token", s("t")),
            ("manifest", manifest()),
            ("expected_sha256", s("a".repeat(64))),
        ])
    };
    let refused = write(
        &mut fake,
        &mut state,
        "ui.chain_analysis.datasets.import",
        arguments(),
        None,
    );
    assert_eq!(
        reason(&refused).as_deref(),
        Some("chain_analysis_preview_required")
    );
    assert!(fake
        .reads
        .iter()
        .all(|read| !read.starts_with("ui.chain_analysis.datasets.import")));
    fake.previewed = Some(Ok(dict([("sha256", s("a".repeat(64)))])));
    write(
        &mut fake,
        &mut state,
        "ui.chain_analysis.datasets.import",
        arguments(),
        None,
    );
    assert!(
        fake.reads
            .contains(&"ui.chain_analysis.datasets.import:gui".to_string()),
        "{:?}",
        fake.reads
    );
}

#[test]
fn failed_refresh_attaches_only_the_sync_blocker_to_other_tools() {
    let mut fake = book();
    fake.auto_sync = Some(dict([("ok", Value::Bool(false))]));
    let snapshot = dict([
        ("ready", Value::Bool(false)),
        (
            "blockers",
            Value::List(vec![
                dict([
                    ("id", s("loan_return_unresolved")),
                    ("group_count", 3.into()),
                    ("transaction_id", s("collateral-row")),
                ]),
                dict([
                    ("id", s("sync_failed")),
                    ("severity", s("blocking")),
                    ("sources", Value::List(vec![s("source-row")])),
                ]),
            ]),
        ),
        ("health", dict([("label", s("book-label"))])),
    ]);
    fake.blockers = Some(snapshot.clone());
    let result = run(&mut fake, &mut empty(), "ui.rates.coverage", empty(), true);
    let attachment = get(&result, "auto_report_blockers").unwrap();
    assert_eq!(
        get(attachment, "data"),
        Some(&dict([
            ("ready", Value::Bool(false)),
            (
                "blockers",
                Value::List(vec![dict([
                    ("id", s("sync_failed")),
                    ("severity", s("blocking")),
                ])])
            ),
        ]))
    );

    let direct = run(
        &mut fake,
        &mut empty(),
        "ui.report.blockers",
        empty(),
        false,
    );
    assert_eq!(
        get(get(&direct, "envelope").unwrap(), "data"),
        Some(&snapshot)
    );
    assert!(get(&direct, "auto_report_blockers").is_none());
}

#[test]
fn automatic_readiness_keeps_the_warning_and_reserves_collateral_details_for_direct_calls() {
    let mut fake = book();
    let snapshot = dict([
        ("ready", Value::Bool(false)),
        (
            "blockers",
            Value::List(vec![dict([
                ("id", s("loan_return_unresolved")),
                ("daemon_kind", s("ui.loans.list")),
                ("transaction_id", s("collateral-row")),
                ("group_count", 3.into()),
            ])]),
        ),
    ]);
    fake.blockers = Some(snapshot.clone());
    let mut state = dict([(
        "advertised_tools",
        Value::List(vec![s("ui_report_blockers")]),
    )]);
    let mut records = Vec::new();
    let context = kassiber_ai::executor::run_auto_reads(
        &[kassiber_ai::planner::AutoRead {
            name: "ui.report.blockers",
            arguments: empty(),
        }],
        &mut Runtime {
            data_root: "/data",
            state: &mut state,
        },
        &mut fake,
        &mut |record| records.push(record),
        &|| false,
    )
    .unwrap();
    for output in [context, model_output(&Value::List(records))] {
        assert!(output.contains("loan_return_unresolved"));
        assert!(output.contains("ui.loans.list"));
        assert!(!output.contains("group_count"));
        assert!(!output.contains("transaction_id"));
        assert!(!output.contains("collateral-row"));
    }
    let direct = run(&mut fake, &mut state, "ui_report_blockers", empty(), false);
    assert_eq!(
        get(get(&direct, "envelope").unwrap(), "data"),
        Some(&snapshot)
    );
}

#[test]
fn composite_reads_report_the_refresh_they_ran() {
    let failed = dict([("ok", Value::Bool(false)), ("reason", s("sync_failed"))]);
    for (auto_sync, contacted) in [(None, false), (Some(failed.clone()), true)] {
        let mut fake = book();
        fake.auto_sync = auto_sync.clone();
        fake.payload = Some(dict([(
            "safety",
            dict([
                ("local_only_reads", Value::Bool(true)),
                ("network_contacted", Value::Bool(false)),
            ]),
        )]));
        let mut state = empty();
        let result = run(
            &mut fake,
            &mut state,
            "ui.transactions.review_context",
            dict([("transaction", s("a"))]),
            true,
        );
        let safety = get(
            get(get(&result, "envelope").unwrap(), "data").unwrap(),
            "safety",
        )
        .unwrap();
        assert_eq!(
            get(safety, "network_contacted"),
            Some(&Value::Bool(contacted))
        );
        assert_eq!(
            get(safety, "network_contact_reason"),
            Some(&if contacted {
                s("opt_in_freshness_sync")
            } else {
                Value::Null
            })
        );
        // A failed refresh also answers the readiness it blocks.
        assert_eq!(
            get(&result, "auto_report_blockers").is_some(),
            contacted,
            "{result:?}"
        );
        assert_eq!(
            get(&state, "auto_sync_attempted"),
            auto_sync.as_ref().map(|_| &Value::Bool(true))
        );
    }
}

#[test]
fn the_executors_never_cross_kind_classes() {
    let mut fake = book();
    let mut state = consented();
    for name in ["ui.rates.summary", "status", "nonexistent", ""] {
        let result = write(&mut fake, &mut state, name, empty(), None);
        assert_eq!(
            reason(&result).as_deref(),
            Some("tool_not_allowed"),
            "{name}"
        );
    }
    assert_eq!(fake.visits, 0);
}

#[test]
fn custody_writes_need_full_agent_access_and_are_audited() {
    let arguments = || {
        dict([
            ("action", s("reopen")),
            ("gap_id", s("gap-1")),
            ("expected_input_version", Value::from(0)),
        ])
    };
    let mut fake = book();
    let mut remote = consented();
    kassiber_envelope::set(&mut remote, "provider_kind", s("remote"));
    let denied = write(
        &mut fake,
        &mut remote,
        "ui.custody.review.apply",
        arguments(),
        Some(&audit()),
    );
    assert_eq!(reason(&denied).as_deref(), Some("agent_access_restricted"));
    assert_eq!(fake.visits, 0);
    // A provider with full access, without the consent audit context or
    // the frozen book scope, is refused before any write.
    let mut local = consented();
    kassiber_envelope::set(&mut local, "provider_kind", s("remote"));
    kassiber_envelope::set(&mut local, "provider_full_access", Value::Bool(true));
    let missing = write(
        &mut fake,
        &mut local,
        "ui.custody.review.apply",
        arguments(),
        None,
    );
    assert_eq!(
        reason(&missing).as_deref(),
        Some("custody_ai_audit_required")
    );
    let unscoped = write(
        &mut fake,
        &mut local,
        "ui.custody.review.apply",
        arguments(),
        Some(&audit()),
    );
    assert_eq!(reason(&unscoped).as_deref(), Some("stale_context"));
    assert!(fake.writes.is_empty() && fake.audits.is_empty());
    kassiber_envelope::set(&mut local, "scope_workspace_id", s("w1"));
    kassiber_envelope::set(&mut local, "scope_profile_id", s("p1"));
    let applied = write(
        &mut fake,
        &mut local,
        "ui.custody.review.apply",
        arguments(),
        Some(&audit()),
    );
    assert_eq!(get(&applied, "ok"), Some(&Value::Bool(true)), "{applied:?}");
    assert_eq!(fake.writes, vec!["ui.custody.review.apply:ai_tool"]);
    let expected = dict([
        ("workspace_id", s("w1")),
        ("profile_id", s("p1")),
        ("tool_name", s("ui.custody.review.apply")),
        ("daemon_kind", s("ui.custody.review.apply")),
        ("call_id", s("call_1")),
        ("provider_kind", s("local")),
        ("model", s("m")),
        ("model_proposal", arguments()),
        ("final_proposal", arguments()),
        ("consent_decision", s("allow_once")),
        ("consent_requested_at", s("2026-01-01T00:00:00Z")),
        ("consent_decided_at", s("2026-01-01T00:00:01Z")),
        ("execution_status", s("executed")),
        ("execution_code", Value::Null),
    ]);
    assert_eq!(fake.audits, vec![expected]);
}

#[test]
fn cancelled_dispatch_only_audits_the_approved_custody_proposal() {
    struct Cancelled(FakeBook);
    impl ReadHost for Cancelled {
        fn on_request_loop(
            &mut self,
            _: &mut dyn FnMut(&mut dyn Book) -> Result<Value, ToolError>,
        ) -> Result<Value, ToolError> {
            Err(kassiber_ai::transport::errors::cancelled().into())
        }
        fn on_cleanup(
            &mut self,
            work: &mut dyn FnMut(&mut dyn Book) -> Result<Value, ToolError>,
        ) -> Result<Value, ToolError> {
            work(&mut self.0)
        }
    }

    let mut host = Cancelled(book());
    let mut state = consented();
    kassiber_envelope::set(&mut state, "provider_full_access", Value::Bool(true));
    kassiber_envelope::set(&mut state, "scope_workspace_id", s("w1"));
    kassiber_envelope::set(&mut state, "scope_profile_id", s("p1"));
    let mut runtime = Runtime {
        data_root: "/data",
        state: &mut state,
    };
    let call = ParsedCall::new(
        "call_1",
        "ui.custody.review.apply",
        dict([
            ("action", s("reopen")),
            ("gap_id", s("gap-1")),
            ("expected_input_version", Value::from(0)),
        ]),
    );
    let result = execute_mutating(&call, &mut runtime, &mut host, Some(&audit()));
    assert_eq!(get(&result, "ok"), Some(&Value::Bool(false)));
    assert!(host.0.writes.is_empty());
    assert_eq!(host.0.audits.len(), 1);
    let record = &host.0.audits[0];
    assert_eq!(get(record, "consent_decision"), Some(&s("allow_once")));
    assert_eq!(get(record, "execution_status"), Some(&s("cancelled")));
    assert_eq!(
        get(record, "execution_code"),
        Some(&s("cancelled_after_consent"))
    );
}

#[test]
fn denied_custody_proposals_are_audited_without_running() {
    let mut fake = book();
    let mut state = dict([
        ("scope_workspace_id", s("w1")),
        ("scope_profile_id", s("p1")),
    ]);
    let call = ParsedCall::new(
        "call_9",
        "ui_custody_review_apply",
        dict([("gap_id", s("g"))]),
    );
    let mut runtime = Runtime {
        data_root: "/data",
        state: &mut state,
    };
    record_nonexecuted_custody_call(
        &call,
        &mut runtime,
        &mut fake,
        &audit(),
        "denied",
        "user_denied",
    )
    .unwrap();
    assert!(fake.writes.is_empty());
    assert_eq!(fake.audits.len(), 1);
    assert_eq!(get(&fake.audits[0], "execution_status"), Some(&s("denied")));
    assert_eq!(
        get(&fake.audits[0], "execution_code"),
        Some(&s("user_denied"))
    );
    // Other tools are never audited as custody decisions.
    let other = ParsedCall::new("call_9", "ui_transfers_pair", empty());
    let mut runtime = Runtime {
        data_root: "/data",
        state: &mut state,
    };
    record_nonexecuted_custody_call(
        &other,
        &mut runtime,
        &mut fake,
        &audit(),
        "denied",
        "user_denied",
    )
    .unwrap();
    assert_eq!(fake.audits.len(), 1);
}

#[test]
fn mutating_results_are_redacted_before_they_leave_the_executor() {
    let mut fake = book();
    fake.payload = Some(dict([
        (
            "note",
            s("see https://private.example/x and /Users/alice/file.pdf"),
        ),
        ("api_token", s("sk-abcdef123456")),
    ]));
    let mut state = consented();
    let result = write(
        &mut fake,
        &mut state,
        "ui.transactions.metadata.update",
        dict([("transaction", s("a"))]),
        None,
    );
    // The value itself, not the model bytes (which redact once more).
    let output = kassiber_ai::planner::model_json(&result);
    for private in ["private.example", "/Users/alice", "sk-abcdef"] {
        assert!(!output.contains(private), "{private} in {output}");
    }
}

#[test]
fn reversible_writes_name_the_call_that_takes_them_back() {
    let mut fake = book();
    fake.payload = Some(dict([("id", s(" pair-9 "))]));
    let mut state = consented();
    let pair = dict([("tx_out", s("a")), ("tx_in", s("b"))]);
    let result = write(&mut fake, &mut state, "ui.transfers.pair", pair, None);
    let data = get(get(&result, "envelope").unwrap(), "data").unwrap();
    assert_eq!(
        get(data, "undo"),
        Some(&dict([
            ("tool", s("ui_transfers_unpair")),
            ("arguments", dict([("pair_id", s("pair-9"))])),
        ]))
    );
    // A tool that is not reversible gets no hint, whatever its result.
    let mut state = consented();
    let saved = write(
        &mut fake,
        &mut state,
        "ui.saved_views.delete",
        dict([("view_id", s("v"))]),
        None,
    );
    let data = get(get(&saved, "envelope").unwrap(), "data").unwrap();
    assert_eq!(get(data, "undo"), None);
}

#[test]
fn group_creation_consent_explains_the_database_upgrade_before_writing() {
    let mut fake = book();
    let mut state = empty();
    let mut runtime = Runtime {
        data_root: "/data",
        state: &mut state,
    };
    let entry = get_tool("ui.wallets.groups.save").unwrap();
    let mut args = dict([
        ("label", s("Family")),
        ("members", Value::List(vec![s("one"), s("two")])),
        ("revision", s("reviewed")),
        ("expected_input_version", 1.into()),
    ]);
    for creating in [true, false] {
        if !creating {
            kassiber_envelope::set(&mut args, "group", s("existing"));
        }
        let call = ParsedCall::new("call_1", "ui.wallets.groups.save", args.clone());
        let card = consent_request(entry, &call, &mut runtime, &mut fake).unwrap();
        let summary = get(&card, "summary").unwrap();
        let summary = kassiber_envelope::py_str(summary);
        assert_eq!(
            summary.contains("any book in this project database"),
            creating
        );
        assert_eq!(summary.contains("even after ungrouping"), creating);
        assert_eq!(summary.contains("older Rust builds"), creating);
    }
    assert!(fake.writes.is_empty() && fake.reads.is_empty());
}

#[test]
fn consent_previews_never_write() {
    let mut fake = book();
    let mut state = dict([("provider_on_device", Value::Bool(false))]);
    for (name, arguments) in [
        (
            "ui.review.apply",
            dict([("artifact", empty()), ("idempotency_key", s("k"))]),
        ),
        ("ui.chain_analysis.acquire.apply", dict([("plan", empty())])),
        (
            "ui.chain_analysis.datasets.import",
            dict([("manifest", empty())]),
        ),
        (
            "ui.transfers.pair",
            dict([("tx_out", s("a")), ("tx_in", s("b"))]),
        ),
    ] {
        let entry = get_tool(name).unwrap();
        let call = ParsedCall::new("call_1", name, arguments);
        let mut runtime = Runtime {
            data_root: "/data",
            state: &mut state,
        };
        let card = consent_request(entry, &call, &mut runtime, &mut fake).unwrap();
        assert_eq!(get(&card, "call_id"), Some(&s("call_1")), "{name}");
        if name.starts_with("ui.chain_analysis.") {
            // Other providers never see a recomputed acquisition or dataset.
            assert_eq!(
                get(&card, "arguments_preview"),
                Some(&dict([
                    ("status", s("blocked")),
                    ("code", s("agent_access_restricted"))
                ])),
                "{name}"
            );
        }
    }
    assert!(fake.writes.is_empty() && fake.audits.is_empty());
    assert_eq!(fake.reads, vec!["review.preview"]);
}

#[test]
fn an_attested_network_fee_runs_only_at_the_amount_the_call_states() {
    for (name, mut arguments) in [
        (
            "ui.transfers.pair",
            dict([
                ("tx_out", s("close")),
                ("tx_in", s("sweep")),
                ("policy", s("carrying-value")),
                ("residual", s("network_fee")),
                ("notes", s("Channel close fees")),
            ]),
        ),
        (
            "ui.transfers.update",
            dict([
                ("pair_id", s("pair-1")),
                ("residual", s("network_fee")),
                ("notes", s("Channel close fees")),
            ]),
        ),
    ] {
        let mut fake = book();
        let result = write(&mut fake, &mut consented(), name, arguments.clone(), None);
        assert!(
            format!("{result:?}").contains("pair_residual_fee_unstated"),
            "{name}: {result:?}"
        );
        assert!(fake.writes.is_empty(), "{name}");
        kassiber_envelope::set(
            &mut arguments,
            "expected_network_fee_msat",
            Value::Int(359_000.into()),
        );
        let mut fake = book();
        write(&mut fake, &mut consented(), name, arguments, None);
        assert_eq!(fake.writes.len(), 1, "{name}");
    }
}

#[test]
fn purchase_quantity_permission_is_boolean_and_the_amount_is_not_an_agent_input() {
    use kassiber_ai::validate::validate_arguments;
    for (name, wrapper) in [
        ("ui.source_funds.review_context", false),
        ("ui.source_funds.request_input", true),
        ("ui.source_funds.cases.save", false),
    ] {
        let tool = get_tool(name).unwrap();
        for (extra, valid) in [
            (r#""share_quantity":true"#, true),
            (r#""share_quantity":"true""#, false),
            (r#""btc_msat":1500000000"#, false),
        ] {
            let statement = kassiber_pytext::loads(&format!(r#"{{"purchases":[{{"source_id":"src","eur":"450","availability":"declared","share":true,{extra}}}]}}"#)).unwrap();
            let mut args = dict([("target_transaction", s("target"))]);
            if wrapper {
                kassiber_envelope::set(&mut args, "action", s("attach_evidence"));
                kassiber_envelope::set(&mut args, "recipe", dict([("statement", statement)]));
            } else {
                kassiber_envelope::set(&mut args, "statement", statement);
            }
            if name != "ui.source_funds.review_context" {
                kassiber_envelope::set(&mut args, "expected_review_fingerprint", s("a".repeat(64)));
            }
            let checked = validate_arguments(tool, &args);
            assert_eq!(checked.is_ok(), valid, "{name} {extra}: {checked:?}");
        }
    }
}

#[test]
fn graded_source_funds_recipe_survives_review_handoff_and_consented_save() {
    use kassiber_ai::validate::validate_arguments;
    use kassiber_envelope::set;

    let recipe = kassiber_pytext::loads(
        r#"{
        "target_amount": "0.001", "report_purpose": "existing_transaction",
        "planned_destination": null, "planned_note": null, "recipient": null,
        "reveal_mode": "minimal", "max_depth": 8, "evidence_grades": true,
        "report_options": {"diagram_detail": "summary", "amount_precision": "btc",
            "mask_recipient": false, "omit_sections": [], "reveal_overrides": {}}
    }"#,
    )
    .unwrap();
    let report = kassiber_pytext::loads(r#"{
        "evidence_grades": {"breakdown": [{"grade":"owner_confirmed","amount_msat":100000000}]},
        "shared_transactions":[{"txid":"private", "own_outputs":["private:2"], "acquisition_msat":500000,
            "input_count":5,"output_count":5,"network":"regtest",
            "classification":"income","evidence_grade":"proven","classification_grade":"owner_confirmed"}],
        "simplified_flow":{"shared_transactions":[{"txid":"private", "own_inputs":["private:1"],
            "acquisition_msat":500000, "future_field":"private:3"}]},
        "disclosure_preview":{"own_outpoints":["private:1"],"txids":["private","ordinary"],
            "evidence_summary":{"breakdown":[{"grade":"owner_at_source","amount_msat":100000000}],
                "purchases":2,"bank_linked":1}},
        "diagrams":{"flow_svg":"<svg>private:2</svg>"},
        "btcpay_receipts":[{"invoice_id":"merchant-invoice-34"}],
        "graph":{"nodes":[{"label":"private","external_id":"private","btcpay_reference":{"order_id":"merchant-order-56"}},
                {"shared_transaction":true,"external_id":"private-secondary","label":"private-secondary"}],
            "edges":[{"shared_transaction":true, "evidence_grade":"owner_confirmed",
            "peer_outpoints":["private:0"], "vin":[{"txid":"private"}], "own_inputs":["private:1"]}]}
    }"#).unwrap();
    let assert_redacted = |raw: &str| {
        for value in [
            "private",
            "merchant-invoice-34",
            "merchant-order-56",
            "btcpay_receipts",
            "btcpay_reference",
        ] {
            assert!(!raw.contains(value), "unexpected {value}");
        }
    };
    let fingerprint = s("a".repeat(64));
    let mut fake = book();
    fake.payload = Some(dict([
        ("recipe", recipe.clone()),
        ("report", report),
        ("review_fingerprint", fingerprint.clone()),
    ]));
    let mut args = recipe.clone();
    set(&mut args, "target_transaction", s("target"));
    let request = dict([
        ("target_transaction", s("target")),
        ("recipe", recipe.clone()),
        ("action", s("attach_evidence")),
        ("expected_review_fingerprint", fingerprint.clone()),
    ]);
    for (name, arguments) in [
        ("ui.source_funds.preview", args.clone()),
        ("ui.source_funds.review_context", args.clone()),
        ("ui.source_funds.request_input", request),
    ] {
        validate_arguments(get_tool(name).unwrap(), &arguments).unwrap();
        let result = run(&mut fake, &mut empty(), name, arguments.clone(), false);
        assert_eq!(fake.read_args.last(), Some(&arguments), "{result:?}");
        let data = get(get(&result, "envelope").unwrap(), "data").unwrap();
        assert_eq!(get(data, "recipe"), Some(&recipe));
        let raw = kassiber_pyjson::dumps(data, &kassiber_pyjson::Options::new()).unwrap();
        assert!(raw.contains("owner_confirmed") && raw.contains("shared_transaction"));
        assert!(raw.contains("owner_at_source") && raw.contains("bank_linked"));
        assert_eq!(raw.matches("acquisition_msat").count(), 2);
        assert!(raw.contains("classification_grade") && raw.contains("ordinary"));
        assert!(
            !raw.contains("input_count")
                && !raw.contains("output_count")
                && !raw.contains("regtest")
        );
        assert_redacted(&raw);
    }

    let save = "ui.source_funds.cases.save";
    assert!(validate_arguments(get_tool(save).unwrap(), &args).is_err());
    write(&mut fake, &mut consented(), save, args.clone(), None);
    assert!(fake.writes.is_empty());
    set(&mut args, "expected_review_fingerprint", fingerprint);
    validate_arguments(get_tool(save).unwrap(), &args).unwrap();
    let result = write(&mut fake, &mut consented(), save, args.clone(), None);
    assert_eq!(fake.written, vec![args.clone()], "{result:?}");
    assert_redacted(&format!("{result:?}"));
    set(&mut args, "evidence_grades", s("true"));
    assert!(validate_arguments(get_tool(save).unwrap(), &args).is_err());
}

#[test]
fn shared_transaction_review_uses_the_full_access_batch_gate() {
    let plan = get_tool("ui.review.plan").unwrap();
    let apply = get_tool("ui.review.apply").unwrap();
    assert!(once_only("ui.review.apply"));
    for (kind, fields) in [
        (
            "shared_residual_classification",
            r#","classification":"service_fee","amount_msat":"1500000""#,
        ),
        ("undo_shared_residual", ""),
    ] {
        let args=kassiber_pytext::loads(&format!(r#"{{"expected_input_version":3,"operations":[{{"type":"{kind}","txids":["{}"],"reason":"Owner confirmed"{fields}}}]}}"#,"a".repeat(64))).unwrap();
        kassiber_ai::validate::validate_arguments(plan, &args).unwrap();
        let ops = get(&args, "operations");
        assert!(kassiber_ai::review::validate_operations(ops, true, None).is_ok());
        assert!(kassiber_ai::review::validate_operations(ops, false, None).is_err());
        let properties = get(&apply.parameters, "properties").unwrap();
        let artifact = get(get(properties, "artifact").unwrap(), "properties").unwrap();
        for when in ["before", "after"] {
            let effects = get(get(artifact, when).unwrap(), "properties").unwrap();
            assert!(get(effects, "shared_transactions").is_some());
        }
    }
}

/// The Lightning result is a book read: no consent for a network call, and
/// the model sees the node's totals, never a channel or its peer.
#[test]
fn the_lightning_result_is_a_local_read_without_channels() {
    let mut fake = book();
    fake.payload = Some(dict([
        ("connection", dict([("id", s("conn-id-secret"))])),
        ("syncedAt", s("2026-12-23T10:00:00Z")),
        ("period", Value::Null),
        ("summary", dict([("resultMsat", Value::from(-5_200))])),
        ("now", dict([("sendMsat", Value::from(31_000))])),
        ("series", dict([("step", s("month"))])),
        (
            "channels",
            Value::List(vec![dict([
                ("peer", s("peer-secret")),
                ("shortChannelId", s("800000x1x0")),
            ])]),
        ),
        ("unattributed", dict([("resultMsat", Value::from(77))])),
    ]));
    let arguments = dict([("connection", s("node"))]);
    let name = "ui.reports.lightning_profitability";
    let result = run(&mut fake, &mut empty(), name, arguments, false);
    assert_eq!(fake.visits, 1);
    let output = model_output(&result);
    for kept in ["-5200", "syncedAt", "31000", "month"] {
        assert!(output.contains(kept), "{kept}: {output}");
    }
    for dropped in ["secret", "800000x1x0", "77", "channels"] {
        assert!(!output.contains(dropped), "{dropped}: {output}");
    }
}
