//! SYNTHETIC sample data for scenes. Sending is disabled in this build and the demo book keeps
//! no saved chats, so these fixtures stand in for a conversation, staged files and saved chats
//! to compare the rendering. Nothing here is sent anywhere or written to the book; ids, amounts
//! and labels are invented (regtest-flavoured, BTC only).

use serde_json::{Value, json};

use crate::app::App;
use crate::assistant::chat::Queued;
use crate::assistant::model::{
    AttachmentView, ChatFile, Consent, FileState, Msg, MsgStatus, Role, SessionList, SessionRow,
    ThinkingSegment, ToolCall, ToolStatus,
};

fn call(id: &str, name: &str, status: ToolStatus, args: Value, result: Option<Value>) -> ToolCall {
    ToolCall {
        call_id: id.into(),
        name: name.into(),
        arguments: args,
        kind_class: if name.contains("apply") || name.contains("update") {
            "mutating".into()
        } else {
            "read_only".into()
        },
        needs_consent: false,
        status,
        approval: None,
        result,
        reason: None,
        review_preview: None,
        segment_id: None,
    }
}

fn seg(id: &str, content: &str) -> ThinkingSegment {
    ThinkingSegment {
        id: id.into(),
        content: content.into(),
    }
}

fn assistant(id: &str, content: &str) -> Msg {
    Msg::new(id, Role::Assistant, content)
}

const DIGEST: &str = "3f9a1c0b7e2d4a6f8b1c3e5d7f9a0b2c4d6e8f0a1b3c5d7e9f1a2b4c6d8e0f1a";
const REQUEST: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";

fn effects(q: u64) -> Value {
    json!({"entries_count": 412, "quarantine_count": q, "report_ready": q == 0,
        "quarantines": if q > 0 { json!([{"transaction_id": "tx-2025-0311-kraken", "reason": "missing_price"}]) } else { json!([]) }})
}

fn visual(
    id: &str,
    source: &str,
    measure: &str,
    unit: Value,
    extra: Value,
    data: Value,
) -> ToolCall {
    let mut v = json!({"version": 1, "source": source, "measure": measure, "unit": unit, "fiat_currency": "EUR", "as_of": "2026-11-13T00:00:00Z", "filters": {}});
    if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
        for (k, x) in e {
            o.insert(k.clone(), x.clone());
        }
    }
    let mut d = data;
    d["visual"] = v;
    call(
        id,
        "ui.visuals.render",
        ToolStatus::Done,
        json!({"source": source}),
        Some(json!({"kind": "ui.visuals.render", "data": d})),
    )
}

/// The basic turn: a question with a file, reasoning, routine and notable tool calls, a
/// readiness visual, a markdown answer with in-app links and report facts.
fn basics() -> Vec<Msg> {
    let mut u1 = Msg::new(
        "u1",
        Role::User,
        "Is the book ready for the 2025 report? I attached the Kraken export.",
    );
    u1.attachments = vec![AttachmentView {
        filename: "kraken-ledger-2025.csv".into(),
        kind: Some("delimited".into()),
        size_bytes: Some(48_213),
    }];

    let mut a1 = assistant(
        "a1",
        "## Report readiness for 2025\n\nThe book is **almost ready**. Two things block the report:\n\n1. One Kraken withdrawal has no price (`tx-2025-0311-kraken`).\n2. Journals were processed before the last import.\n\n| Check | Status | Count |\n| --- | --- | ---: |\n| Quarantine | Needs attention | 1 |\n| Prices | Needs attention | 1 |\n| Custody | OK | 0 |\n\nOpen [Review](/review) to check the missing price. Once you’ve verified it, I can reprocess the journals and check [Reports](/reports) again.",
    );
    a1.thinking_segments = vec![
        seg(
            "s1",
            "The user asks about **report readiness**. I should read the blockers, the quarantine and the rate coverage before answering.",
        ),
        seg(
            "s2",
            "One blocker is a missing price. The metadata fix was applied automatically; the backend listing failed, which does not matter for the answer.",
        ),
    ];
    let mut q = call(
        "c1",
        "ui.journals.quarantine",
        ToolStatus::Done,
        json!({"limit": 20}),
        Some(json!({"kind": "ui.journals.quarantine", "data": {"summary": {"count": 1}}})),
    );
    q.segment_id = Some("s1".into());
    let mut rc = call(
        "c2",
        "ui.rates.coverage",
        ToolStatus::Done,
        json!({}),
        Some(
            json!({"kind": "ui.rates.coverage", "data": {"summary": {"missing_price_transactions": 1, "cache_coverable_missing": 0}}}),
        ),
    );
    rc.segment_id = Some("s1".into());
    let mut rb = call(
        "c3",
        "ui.report.blockers",
        ToolStatus::Done,
        json!({"year": 2025}),
        Some(
            json!({"kind": "ui.report.blockers", "data": {"ready": false, "blockers": [{"title": "Missing price"}, {"title": "Journals outdated"}]}}),
        ),
    );
    rb.segment_id = Some("s1".into());
    let mut upd = call(
        "c4",
        "ui.transactions.metadata.update",
        ToolStatus::Done,
        json!({"transaction": "tx-2025-0311-kraken", "note": "Kraken withdrawal to cold storage"}),
        Some(
            json!({"kind": "ui.transactions.metadata.update", "data": {"updated": true, "undo": {"tool": "ui.transactions.metadata.update", "arguments": {"note": null}}, "local_reference": {"route": "/transactions", "transaction": "tx-2025-0311-kraken"}}}),
        ),
    );
    upd.approval = Some("auto".into());
    upd.segment_id = Some("s2".into());
    let mut fail = call("c5", "ui.backends.list", ToolStatus::Error, json!({}), None);
    fail.reason =
        Some("backend_unreachable: the daemon could not read the backend settings".into());
    fail.segment_id = Some("s2".into());
    let mut denied = call(
        "c6",
        "ui.freshness.run",
        ToolStatus::Denied,
        json!({"all": true}),
        None,
    );
    denied.reason = Some("user_denied".into());
    denied.segment_id = Some("s2".into());
    let ready = visual(
        "c7",
        "readiness",
        "count",
        json!({"kind": "count"}),
        json!({"title": "Ready for the 2025 report?"}),
        json!({"summary": {"ready": false, "passed": 4, "total": 6}, "caveats": [{"code": "journals_stale"}], "rows": [
            {"check": "transactions", "status": "ok", "count": 393},
            {"check": "journals", "status": "warning", "detail": "2026-11-02T09:00:00Z", "action": "process_journals"},
            {"check": "quarantine", "status": "blocked", "count": 1, "action": "review_quarantine"},
            {"check": "prices", "status": "warning", "count": 1, "detail": "0", "action": "fill_prices"},
            {"check": "custody", "status": "ok", "count": 0},
            {"check": "review_queue", "status": "ok", "count": 0}
        ]}),
    );
    a1.tool_calls = vec![q, rc, rb, upd, fail, denied, ready];
    a1.provenance = Some(json!({
        "generated_at": "2026-11-14T16:42:00Z",
        "local_results": [{"groups":[
            {"wallet":"Summit","direction":"inbound","count":3,"principal":"0.09560007","fee":"0","walletDelta":"0.09560007","asset":"BTC"},
            {"wallet":"Summit","direction":"outbound","count":2,"principal":"0.05090176","fee":"0.00001234","walletDelta":"-0.0509141","asset":"BTC"}
        ]},{"largest":[{"occurredAt":"2025-02-02T00:00:00Z","direction":"outbound","account":"Summit","principal":"0.02117324","asset":"BTC","sats":"2117324"}]}],
        "tools_used": ["ui.journals.quarantine", "ui.rates.coverage", "ui.report.blockers", "ui.transactions.metadata.update"],
        "active_transactions": 393, "quarantines": 1, "missing_price_transactions": 1,
        "journals_processed_at": "2026-11-02T09:00:00Z",
        "privacy_receipt": {"remote_provider": false, "report_summary_shared": true, "advertised_tool_count": 42, "tools_denied": 1}
    }));
    vec![u1, a1]
}

/// Every visual source, drawn from invented figures.
fn visuals() -> Vec<Msg> {
    let u = Msg::new(
        "u2",
        Role::User,
        "Give me an overview, then my balance, holdings, tax years, cash flow and largest transactions.",
    );
    let mut a = assistant(
        "a2",
        "Here are your books at a glance. Every figure above was drawn by Kassiber from the local book.",
    );
    let fiat = json!({"kind": "fiat", "code": "EUR"});
    let series: Vec<Value> = (0..12).map(|i| json!({"date": format!("2025-{:02}-01", i + 1), "balance_btc": 90.0 + i as f64 * 0.8, "market_value": 3_900_000.0 + (i as f64 * 0.7).sin() * 600_000.0 + i as f64 * 150_000.0, "cost_basis": 2_900_000.0 + i as f64 * 40_000.0})).collect();
    let overview = visual(
        "v1",
        "overview",
        "market_value",
        fiat.clone(),
        json!({}),
        json!({
            "stats": {"portfolio_value": 5_812_000.0, "btc_balance": 98.584, "cost_basis": 3_331_000.0, "unrealized": 2_481_000.0, "realized_ytd": 18_420.5, "btc_price": 58_968.9, "price_at": "2026-11-13T00:00:00Z", "basis_complete": true, "transactions": 393},
            "series": series,
            "wallets": [{"label": "Cold Storage", "balance_btc": 61.2, "share": 0.62}, {"label": "Spending", "balance_btc": 22.4, "share": 0.227}, {"label": null, "other_count": 9, "balance_btc": 14.98, "share": 0.153}]
        }),
    );
    let bal_rows: Vec<Value> = (0..12).map(|i| json!({"period": format!("2025-{:02}-01", i + 1), "asset": "BTC", "quantity": 88.0 + i as f64 * 0.9, "market_value": 3_700_000.0 + i as f64 * 180_000.0, "cost_basis": 2_900_000.0 + i as f64 * 40_000.0})).collect();
    let balance = visual(
        "v2",
        "balance_history",
        "quantity",
        json!({"kind": "asset"}),
        json!({"interval": "month"}),
        json!({"rows": bal_rows}),
    );
    let holdings = visual(
        "v3",
        "portfolio",
        "market_value",
        fiat.clone(),
        json!({"group_by": "wallet"}),
        json!({"rows": [
            {"wallet": "Cold Storage", "asset": "BTC", "quantity": 61.2, "market_value": 3_608_896.0, "cost_basis": 1_980_000.0, "unrealized_pnl": 1_628_896.0},
            {"wallet": "Spending", "asset": "BTC", "quantity": 22.4, "market_value": 1_320_903.0, "cost_basis": 902_000.0, "unrealized_pnl": 418_903.0},
            {"wallet": "Liquid Treasury", "asset": "L-BTC", "quantity": 9.98, "market_value": 588_509.0, "cost_basis": 330_000.0, "unrealized_pnl": 258_509.0},
            {"wallet": "Regtest Lightning", "asset": "BTC", "quantity": 5.0, "market_value": 294_844.0, "cost_basis": null, "unrealized_pnl": null}
        ]}),
    );
    let tax = visual(
        "v4",
        "tax_summary",
        "gain_loss",
        fiat.clone(),
        json!({}),
        json!({
            "rows": [{"year": 2022, "proceeds": 41_000.0, "cost_basis": 52_000.0, "gain_loss": -11_000.0}, {"year": 2023, "proceeds": 88_000.0, "cost_basis": 61_000.0, "gain_loss": 27_000.0}, {"year": 2024, "proceeds": 126_500.0, "cost_basis": 70_200.0, "gain_loss": 56_300.0}, {"year": 2025, "proceeds": 64_900.0, "cost_basis": 46_480.0, "gain_loss": 18_420.0}],
            "details": [{"year": 2025, "asset": "BTC", "transaction_type": "sell", "capital_gains_type": "long", "proceeds": 50_000.0, "cost_basis": 33_000.0, "gain_loss": 17_000.0, "quantity": 0.9}, {"year": 2025, "asset": "BTC", "transaction_type": "spend", "capital_gains_type": "short", "proceeds": 14_900.0, "cost_basis": 13_480.0, "gain_loss": 1_420.0, "quantity": 0.25}]
        }),
    );
    let cf_rows: Vec<Value> = (0..6).map(|i| json!({"period": format!("2025-{:02}-01", i + 7), "bucket": "month", "in_btc": 0.4 + i as f64 * 0.15, "out_btc": 0.2 + (i % 3) as f64 * 0.2, "in_fiat": 24_000.0 + i as f64 * 9_000.0, "out_fiat": 12_000.0 + (i % 3) as f64 * 11_000.0, "in_count": 3 + i, "out_count": 2, "transfer_count": 1, "swap_count": 0, "missing_prices": 0})).collect();
    let flow_stats = |btc: f64, fiat: f64, count: u64| json!({"count": count, "btc": btc, "fiat": fiat, "missing_prices": 0, "largest": null});
    let cash = visual(
        "v5",
        "cash_flow",
        "fiat_value",
        fiat.clone(),
        json!({"period": "6months", "bucket": "month"}),
        json!({"rows": cf_rows, "totals": {"incoming": flow_stats(4.65, 279_000.0, 33), "outgoing": flow_stats(2.4, 138_000.0, 12), "transfers": flow_stats(0.0, 0.0, 6), "swaps": flow_stats(0.0, 0.0, 1), "review": 0, "pending": 1}}),
    );
    let txs = visual(
        "v6",
        "transactions",
        "quantity",
        json!({"kind": "sats"}),
        json!({"sort": "largest"}),
        json!({"summary": {"shown": 3, "total": 393, "in_sat": 1_534_123_000.0, "out_sat": 735_117_800.0}, "rows": [
            {"id": "tx-1", "date": "2025-11-09T16:08:00Z", "direction": "in", "type": "deposit", "asset": "BTC", "amount_sat": 1_234_567_000.0, "fee_sat": 0, "fiat_value": 72_812.0, "wallet": "Cold Storage", "counterparty": "Kraken", "note": "", "status": "completed", "tags": ["exchange"]},
            {"id": "tx-2", "date": "2025-11-09T15:18:00Z", "direction": "out", "type": "withdrawal", "asset": "BTC", "amount_sat": -735_117_800.0, "fee_sat": 1_200, "fiat_value": -43_350.0, "wallet": "Treasury", "counterparty": "", "note": "Treasury rotation", "status": "pending", "tags": []},
            {"id": "tx-3", "date": "2025-10-02T08:00:00Z", "direction": "in", "type": "income", "asset": "BTC", "amount_sat": 299_556_000.0, "fee_sat": 0, "fiat_value": 17_660.0, "wallet": "Spending", "counterparty": "Mining pool", "note": "", "status": "completed", "tags": ["income"]}
        ]}),
    );
    let flow = visual(
        "v7",
        "transaction_flow",
        "quantity",
        json!({"kind": "sats"}),
        json!({}),
        json!({"rows": [
        {"side": "input", "label": "Spending", "label_kind": "wallet", "position": 0, "ownership": "owned", "value_sats": 50_000_000},
        {"side": "input", "label": "input", "label_kind": "generic", "position": 1, "ownership": "unknown", "value_sats": 12_000_000},
        {"side": "output", "label": "output", "label_kind": "generic", "position": 0, "ownership": "external", "value_sats": 40_000_000},
        {"side": "output", "label": "Spending", "label_kind": "wallet", "position": 1, "ownership": "owned", "value_sats": 21_998_500},
        {"side": "fee", "label": "fee", "label_kind": "fee", "position": 0, "ownership": "unknown", "value_sats": 1_500}
    ], "transaction": {"id": "tx-2", "date": "2025-11-09T15:18:00Z", "direction": "out", "type": "withdrawal", "asset": "BTC", "amount_sat": -40_001_500, "fee_sat": 1_500, "fiat_value": -23_588.0, "wallet": "Spending", "counterparty": "Merchant", "note": "", "status": "completed", "tags": []},
       "local_reference": {"route": "/transactions", "transaction": "tx-2"}}),
    );
    let drawing = call(
        "v8",
        "ui.visuals.render",
        ToolStatus::Running,
        json!({"source": "cash_flow"}),
        None,
    );
    a.tool_calls = vec![overview, balance, holdings, tax, cash, txs, flow, drawing];
    vec![u, a]
}

/// A review plan with its proposal card, evidence and connection requests, a continuation
/// packet, an error, a stopped answer, and an answer waiting on two approvals.
fn approvals() -> (Vec<Msg>, Vec<Consent>) {
    let long = "Please go through every quarantined transaction from March and tell me what is missing.\n\nContext:\n- The Kraken export covers January to June.\n- I moved coins to cold storage twice.\n- Some withdrawals were to my own Liquid wallet.\n- The bank statement for March is attached separately.\n- One deposit came from a friend paying back a loan.\n- I am not sure about the fee on the second rotation.\n- The spending wallet was restored from seed in April.\n- Ignore the test transactions on regtest.";
    let u3 = Msg::new("u3", Role::User, long);
    let artifact = json!({
        "schema_version": 1, "workspace_id": "ws-demo", "profile_id": "pf-full", "base_input_version": 41, "digest": DIGEST,
        "operations": [
            {"type": "price_override", "transaction_id": "tx-2025-0311-kraken", "fiat_rate": "58210.40", "reason": "Kraken's own trade price on that day."},
            {"type": "pair", "out_transaction_id": "tx-2025-0402-out", "in_transaction_id": "tx-2025-0402-in", "pair_kind": "transfer", "reason": "Same amount minus the network fee, 14 minutes apart."}
        ],
        "before": effects(2), "after": effects(1),
        "delta": {"years": [{"year": 2025, "realized_gain_loss": "-1240.50", "income": "0", "estimated_tax_eur_cents": -34114}]}
    });
    let mut after = artifact["after"].clone();
    after["tax"] = json!({"fiat_currency": "EUR", "jurisdiction": "AT", "years": [{"year": 2025, "realized_gain_loss": "17180.00", "income": "0"}]});
    let mut artifact = artifact;
    artifact["after"] = after;
    let mut a3 = assistant(
        "a3",
        "I prepared corrections for two of the March cases. The third needs evidence I can't read from the book.\n\n```json\n{\"review_checkpoint\": {\"workspace_id\": \"ws-demo\", \"profile_id\": \"pf-full\", \"input_version\": 41, \"next_cursor\": null}}\n```",
    );
    let cases = call(
        "r1",
        "ui.review.cases",
        ToolStatus::Done,
        json!({"limit": 10}),
        Some(
            json!({"kind": "ui.review.cases", "data": {"cases": [{}, {}, {}], "next_cursor": null}}),
        ),
    );
    let plan = call(
        "r2",
        "ui.review.plan",
        ToolStatus::Done,
        json!({"operations": 2}),
        Some(json!({"kind": "ui.review.plan", "data": artifact})),
    );
    let evidence = call(
        "r3",
        "ui.review.request_input",
        ToolStatus::Done,
        json!({"action": "import_history"}),
        Some(json!({"kind": "ui.review.request_input", "data": {
            "schema_version": 1, "request_id": REQUEST, "workspace_id": "ws-demo", "profile_id": "pf-full", "input_version": 41, "action": "import_history",
            "explanation": null, "cases": [{"case_id": "quarantine:tx-2025-0320-in", "transaction_id": "tx-2025-0320-in", "reason": "unknown_source"}]
        }})),
    );
    let wallet = call(
        "r4",
        "ui.wallets.request_input",
        ToolStatus::Done,
        json!({"source": "liquid-descriptor"}),
        Some(json!({"kind": "ui.wallets.request_input", "data": {
            "schema_version": 1, "action": "connect_wallet", "desktop_only": true, "request_id": REQUEST, "workspace_id": "ws-demo", "profile_id": "pf-full", "source": "liquid-descriptor", "explanation": null
        }})),
    );
    a3.tool_calls = vec![cases, plan, evidence, wallet];

    let u4 = Msg::new("u4", Role::User, "Check the backends again.");
    let mut a4 = assistant("a4", "");
    a4.status = MsgStatus::Error;
    a4.error_message = Some("The model provider did not answer in time.".into());
    a4.error_code = Some("provider_timeout".into());

    let u5 = Msg::new("u5", Role::User, "Summarize the custody gaps.");
    let mut a5 = assistant("a5", "There are no open custody gaps in the");
    a5.status = MsgStatus::Cancelled;

    let u6 = Msg::new(
        "u6",
        Role::User,
        "Import the attached Kraken file into the exchange connection, then refresh.",
    );
    let mut a6 = assistant("a6", "");
    a6.status = MsgStatus::Streaming;
    a6.thinking_segments = vec![seg(
        "s6",
        "The import plan is ready; it needs the user's approval before anything is written.",
    )];
    let mut imp = call(
        "p1",
        "ui.wallets.import_attachment.apply",
        ToolStatus::AwaitingConsent,
        json!({"attachment": "file-1"}),
        None,
    );
    imp.needs_consent = true;
    imp.segment_id = Some("s6".into());
    let mut sync = call(
        "p2",
        "ui.freshness.run",
        ToolStatus::AwaitingConsent,
        json!({"all": true, "journals": true}),
        None,
    );
    sync.needs_consent = true;
    sync.segment_id = Some("s6".into());
    a6.tool_calls = vec![imp, sync];
    let consents = vec![
        Consent {
            call_id: "p1".into(),
            name: "ui.wallets.import_attachment.apply".into(),
            summary: "Import 42 transactions from kraken-ledger-2025.csv into Kraken".into(),
            arguments_preview: json!({"status": "ready", "plan": {
                "target": {"label": "Kraken", "action": "existing"}, "rows": {"to_import": 42, "already_present": 3, "would_update_existing": 0},
                "date_range": {"first": "2025-01-04", "last": "2025-06-28"},
                "totals": [{"asset": "BTC", "direction": "inbound", "rows": 30, "amount_msat": 412_345_678_000_i64, "fee_msat": 0}, {"asset": "BTC", "direction": "outbound", "rows": 12, "amount_msat": 205_000_000_000_i64, "fee_msat": 12_000_000}],
                "overlap": {"existing_rows_in_date_range": 3, "external_ids_in_other_wallets": 0},
                "warnings": ["rows_already_present", "type_map_decides_tax_kind"], "blockers": []
            }}),
            review_preview: None,
            reversible: true,
            egresses: false,
            can_allow_session: false,
        },
        Consent {
            call_id: "p2".into(),
            name: "ui.freshness.run".into(),
            summary: "Refresh every connection from its configured backend".into(),
            arguments_preview: json!({"all": true, "journals": true}),
            review_preview: None,
            reversible: true,
            egresses: true,
            can_allow_session: true,
        },
    ];
    (vec![u3, a3, u4, a4, u5, a5, u6, a6], consents)
}

/// The common changes as native cards: a link and an edit waiting for Apply, and finished
/// changes with and without an Undo the desktop can send (results shaped as the daemon's, with
/// their `undo` hints).
fn actions() -> (Vec<Msg>, Vec<Consent>) {
    let u7 = Msg::new(
        "u7",
        Role::User,
        "Link the Kraken withdrawal to my cold wallet deposit, and note that it went to cold storage.",
    );
    let mut a7 = assistant("a7", "");
    a7.status = MsgStatus::Streaming;
    a7.thinking_segments = vec![seg(
        "s7",
        "One candidate matches: same amount less the network fee, 14 minutes apart.",
    )];
    let pair_args = json!({"tx_out": "tx-2025-0402-out", "tx_in": "tx-2025-0402-in", "kind": "manual", "policy": "carrying-value"});
    let edit_args = json!({"transaction": "tx-2025-0402-out", "note": "Kraken withdrawal to cold storage", "tags": ["cold-storage"], "reason": "The owner said where it went."});
    let mut pair = call(
        "x1",
        "ui.transfers.pair",
        ToolStatus::AwaitingConsent,
        pair_args.clone(),
        None,
    );
    pair.needs_consent = true;
    pair.segment_id = Some("s7".into());
    let mut edit = call(
        "x2",
        "ui.transactions.metadata.update",
        ToolStatus::AwaitingConsent,
        edit_args.clone(),
        None,
    );
    edit.needs_consent = true;
    edit.segment_id = Some("s7".into());
    a7.tool_calls = vec![pair, edit];
    let consents = vec![
        Consent {
            call_id: "x1".into(),
            name: "ui.transfers.pair".into(),
            summary: "Pair transfer legs tx-2025-0402-out -> tx-2025-0402-in".into(),
            arguments_preview: pair_args,
            review_preview: None,
            reversible: true,
            egresses: false,
            can_allow_session: true,
        },
        Consent {
            call_id: "x2".into(),
            name: "ui.transactions.metadata.update".into(),
            summary: "Update transaction metadata tx-2025-0402-out".into(),
            arguments_preview: edit_args,
            review_preview: None,
            reversible: true,
            egresses: false,
            can_allow_session: true,
        },
    ];

    let u8 = Msg::new(
        "u8",
        Role::User,
        "Stop suggesting the March pair, and link the April one.",
    );
    let mut a8 = assistant(
        "a8",
        "Done: the April transfer is linked and the March suggestion is hidden for 30 days.",
    );
    let mut linked = call(
        "y1",
        "ui.transfers.pair",
        ToolStatus::Done,
        json!({"tx_out": "tx-2025-0402-out", "tx_in": "tx-2025-0402-in"}),
        Some(
            json!({"kind": "ui.transfers.pair", "data": {"id": "pair-0402", "undo": {"tool": "ui_transfers_unpair", "arguments": {"pair_id": "pair-0402"}}}}),
        ),
    );
    linked.approval = Some("required".into());
    let mut dismissed = call(
        "y2",
        "ui.transfers.dismiss",
        ToolStatus::Done,
        json!({"tx_out": "tx-2025-0320-out", "tx_in": "tx-2025-0320-in", "expires_in_days": 30, "reason": "Different amounts"}),
        Some(
            json!({"kind": "ui.transfers.dismiss", "data": {"id": "dismissal-0320", "undo": {"tool": "ui_transfers_dismissals_delete", "arguments": {"dismissal_id": "dismissal-0320"}}}}),
        ),
    );
    // Ran under the chat's auto mode: the applied card keeps the mode's badge.
    dismissed.approval = Some("auto".into());
    // A plan-bound inverse: the assistant shows the plan first, so there is no Undo button.
    let mut component = call(
        "y3",
        "ui.transfers.components.apply",
        ToolStatus::Done,
        json!({"action": "create"}),
        Some(
            json!({"kind": "ui.transfers.components.apply", "data": {"component": {"id": "comp-1", "state": "active"}, "undo": {"tool": "ui_transfers_components_plan", "arguments": {"action": "supersede", "component_id": "comp-1"}}}}),
        ),
    );
    component.approval = Some("auto".into());
    a8.tool_calls = vec![linked, dismissed, component];

    // The review decisions: a held transaction resolved (Undo reverts the edit), a custody gap
    // bridged (its inverse is a plan, so no Undo button), and two waiting on approval, the
    // custody one after the plan it applies.
    let u9 = Msg::new(
        "u9",
        Role::User,
        "Price the held Bitpanda buy from the invoice, and keep the Ledger gap as mine.",
    );
    let mut a9 = assistant(
        "a9",
        "Done: the buy is priced and the March gap is bridged.",
    );
    let mut priced = call(
        "z1",
        "ui.journals.quarantine.resolve",
        ToolStatus::Done,
        json!({"transaction": "tx-2025-0115-buy", "action": "price_override", "fiat_value": "1840.00", "reason": "Bitpanda invoice"}),
        Some(json!({"kind": "ui.journals.quarantine.resolve", "data": {
            "transaction_id": "tx-2025-0115-buy", "action": "price_override",
            "resolution": {"resolution": "price-override", "fiat_value_exact": "1840.00", "history_event_id": "h-1"},
            "reprocessed": true, "cleared": true,
            "dependents_cleared": {"count": 2, "transaction_ids": ["a", "b"], "truncated": false},
            "quarantine_delta": {"status": "measured", "newly_quarantined": {"count": 0, "transaction_ids": [], "truncated": false}},
            "undo": {"tool": "ui_transactions_history_revert", "arguments": {"transaction": "tx-2025-0115-buy", "event": "h-1"}}}})),
    );
    priced.approval = Some("required".into());
    let mut bridged = call(
        "z2",
        "ui.custody.review.apply",
        ToolStatus::Done,
        json!({"action": "create", "gap_id": "gap-2025-03", "expected_input_version": 41}),
        Some(json!({"kind": "ui.custody.review.apply", "data": {
            "gap_id": "gap-2025-03", "status": "resolved", "retained_msat": 9_990_000_000_i64,
            "residual_msat": 0, "fee_msat": 10_000_000, "filed_report_impacts": [],
            "undo": {"tool": "ui_custody_review_plan", "arguments": {"action": "reopen", "gap_id": "gap-2025-03"}}}})),
    );
    bridged.approval = Some("required".into());
    a9.tool_calls = vec![priced, bridged];

    let u10 = Msg::new(
        "u10",
        Role::User,
        "Exclude the unpriced test deposit, and the rest of the June gap was a gift.",
    );
    let mut a10 = assistant("a10", "");
    a10.status = MsgStatus::Streaming;
    let exclude_args = json!({"group_id": "root:tx-2025-0611-test", "action": "exclude", "reason": "A test deposit the exchange reversed"});
    let classify_args = json!({"action": "classify_residual", "gap_id": "gap-2025-06", "classification": "external_gift", "expected_input_version": 42, "reason": "Gift to my brother"});
    let plan = call(
        "w1",
        "ui.custody.review.plan",
        ToolStatus::Done,
        json!({"action": "classify_residual", "gap_id": "gap-2025-06", "classification": "external_gift"}),
        Some(json!({"kind": "ui.custody.review.plan", "data": {
            "action": "classify_residual", "gap_id": "gap-2025-06", "input_version": 42,
            "classification": "external_gift", "custody_state": "external_confirmed",
            "residual_msat": 1_500_000_000, "filed_report_impacts": []}})),
    );
    let mut exclude = call(
        "w2",
        "ui.journals.quarantine.resolve",
        ToolStatus::AwaitingConsent,
        exclude_args.clone(),
        None,
    );
    exclude.needs_consent = true;
    let mut classify = call(
        "w3",
        "ui.custody.review.apply",
        ToolStatus::AwaitingConsent,
        classify_args.clone(),
        None,
    );
    classify.needs_consent = true;
    a10.tool_calls = vec![plan, exclude, classify];
    let mut consents = consents;
    consents.extend([
        Consent {
            call_id: "w2".into(),
            name: "ui.journals.quarantine.resolve".into(),
            summary: "Exclude the root of root:tx-2025-0611-test from accounting".into(),
            arguments_preview: exclude_args,
            review_preview: None,
            reversible: true,
            egresses: false,
            can_allow_session: false,
        },
        Consent {
            call_id: "w3".into(),
            name: "ui.custody.review.apply".into(),
            summary: "Apply custody review".into(),
            arguments_preview: classify_args,
            review_preview: None,
            reversible: true,
            egresses: false,
            can_allow_session: false,
        },
    ]);
    (vec![u8, a8, u9, a9, u7, a7, u10, a10], consents)
}

/// The custody gaps the action cards name, as `ui.custody.gaps.review_context` returns them.
fn action_gaps() -> Vec<(&'static str, Value)> {
    vec![
        (
            "gap-2025-03",
            json!({"gap_id": "gap-2025-03", "status": "resolved", "asset": "BTC", "source_wallet_label": "Ledger", "destination_wallet_labels": ["Cold wallet"], "source_total_msat": "10000000000", "source_fee_msat": "10000000", "residual_msat": "0", "started_at": "2025-03-02T10:00:00Z", "ended_at": "2025-03-04T18:30:00Z"}),
        ),
        (
            "gap-2025-06",
            json!({"gap_id": "gap-2025-06", "status": "resolved", "asset": "BTC", "source_wallet_label": "Spending", "destination_wallet_labels": [], "source_total_msat": "4000000000", "source_fee_msat": "2000000", "residual_msat": "1500000000", "started_at": "2025-06-11T08:00:00Z", "ended_at": "2025-06-11T08:00:00Z"}),
        ),
    ]
}

/// The transactions the action cards name, as `ui.transactions.resolve` returns them.
fn action_legs() -> Vec<(&'static str, Value)> {
    vec![
        (
            "tx-2025-0402-out",
            json!({"id": "tx-2025-0402-out", "date": "2025-04-02 09:14", "account": "Kraken", "asset": "BTC", "amountSat": -25_000_000, "feeSat": 0, "note": "", "tags": []}),
        ),
        (
            "tx-2025-0402-in",
            json!({"id": "tx-2025-0402-in", "date": "2025-04-02 09:28", "account": "Cold wallet", "asset": "BTC", "amountSat": 24_998_590, "feeSat": 0}),
        ),
        (
            "tx-2025-0320-out",
            json!({"id": "tx-2025-0320-out", "date": "2025-03-20 17:02", "account": "Spending", "asset": "BTC", "amountSat": -1_200_000}),
        ),
        (
            "tx-2025-0320-in",
            json!({"id": "tx-2025-0320-in", "date": "2025-03-20 17:40", "account": "Cold wallet", "asset": "BTC", "amountSat": 950_000}),
        ),
        (
            "tx-2025-0115-buy",
            json!({"id": "tx-2025-0115-buy", "date": "2025-01-15 12:05", "account": "Bitpanda", "asset": "BTC", "amountSat": 2_000_000}),
        ),
        (
            "tx-2025-0611-test",
            json!({"id": "tx-2025-0611-test", "date": "2025-06-11 08:00", "account": "Kraken", "asset": "BTC", "amountSat": 3_000_000, "quarantineReason": "missing_spot_price"}),
        ),
    ]
}

pub fn load_actions(a: &mut App) {
    let (m, c) = actions();
    a.assistant.messages = m;
    a.assistant.pending_consents = c;
    a.assistant.streaming = true;
    a.assistant.synthetic = true;
    let book = super::chat::book_now(a);
    let st = &mut a.assistant.thread.actions;
    st.legs_book = book;
    for (id, tx) in action_legs() {
        st.legs.insert(
            id.into(),
            super::thread::action::Leg {
                loading: false,
                failed: false,
                tx: Some(tx),
            },
        );
    }
    for (id, gap) in action_gaps() {
        st.gaps.insert(
            id.into(),
            super::thread::action::Leg {
                loading: false,
                failed: false,
                tx: Some(gap),
            },
        );
    }
}

/// Binds the fixtures' book-scoped packets to the open book, so they read as this book's.
fn bind_scope(a: &mut App) {
    let scope = a.expected_scope();
    for m in &mut a.assistant.messages {
        for c in &mut m.tool_calls {
            if let Some(d) = c.result.as_mut().and_then(|r| r.get_mut("data"))
                && d.get("workspace_id").is_some()
                && scope["workspace_id"].is_string()
            {
                d["workspace_id"] = scope["workspace_id"].clone();
                d["profile_id"] = scope["profile_id"].clone();
            }
        }
    }
}

/// Fills the conversation with a sample covering every message part.
pub fn load(a: &mut App) {
    let (approvals, consents) = approvals();
    let mut messages = basics();
    messages.extend(visuals());
    messages.extend(approvals);
    let s = &mut a.assistant;
    s.messages = messages;
    s.pending_consents = consents;
    s.streaming = true;
    s.synthetic = true;
    bind_scope(a);
}

/// Only the first turn: reasoning, tool calls, a readiness visual and a markdown answer.
pub fn load_basics(a: &mut App) {
    a.assistant.messages = basics();
    a.assistant.synthetic = true;
}

pub fn load_checklist(a: &mut App) {
    let reply = concat!(
        "### Export checklist\n\n",
        "- [ ] **Check coverage.** Import any missing statements.\n",
        "- [ ] **Review exceptions.** Check pending entries in [Transactions](/transactions) and open [Review](/review).\n",
        "- [x] **Journals and prices.** All imported transactions are priced.\n",
        "- [ ] **Verify and export.** Open [Reports](/reports) and select the tax year."
    );
    a.assistant.messages = vec![
        Msg::new("request", Role::User, "Prepare a tax export checklist."),
        assistant("checklist", reply),
    ];
    a.assistant.synthetic = true;
}

pub fn load_report(a: &mut App) {
    let name = "kassiber-wealth-2026-12-31-minimal-20270102-120000.pdf";
    let mut m = assistant("report", &format!("**Holdings PDF** · `{name}`"));
    m.provenance = Some(json!({"local_results":[{"report_filename":name}]}));
    a.assistant.messages = vec![
        Msg::new(
            "request",
            Role::User,
            "Export my holdings without wallet identifiers.",
        ),
        m,
        Msg::new("follow", Role::User, "Which file should I keep?"),
        assistant("file", &format!("Keep {name} with your estate records.")),
    ];
    a.assistant.book = super::chat::book_now(a);
    a.assistant.synthetic = true;
}

pub fn load_chart(a: &mut App, kind: &str) {
    let user = Msg::new(
        "uc",
        Role::User,
        "Compare the two strategies in my CSV by month.",
    );
    let mut reply = assistant("ac", "");
    reply.provenance = Some(json!({"local_results":[{"chart":{
        "kind":kind, "title":"Monthly returns", "unit":"EUR",
        "table":"Month\tRecurring buys\tLump sum\nJan\t210\t160\nFeb\t390\t220\nMar\t-180\t-430\nApr\t110\t280\nMay\t250\t\nJun\t450\t260\nJul\t380\t190\nAug\t600\t420"
    }}]}));
    a.assistant.messages = vec![user, reply];
    a.assistant.synthetic = true;
}

pub fn load_dense_chart(a: &mut App) {
    use std::fmt::Write;
    let mut table = String::from("Day\tA\tB");
    for i in 1..=2400 {
        let phase = i as f64 / 80.;
        let first = if i == 417 {
            98
        } else {
            (phase.sin() * 45.) as i32
        };
        write!(table, "\n{i}\t{first}\t").unwrap();
        if !(900..1000).contains(&i) {
            write!(table, "{}", (phase.cos() * 30.) as i32).unwrap();
        }
    }
    let user = Msg::new("uc", Role::User, "Compare both strategies over 2,400 days.");
    let mut reply = assistant("ac", "");
    reply.provenance = Some(json!({"local_results":[{"chart":{
        "kind":"line", "title":"Daily returns", "unit":"EUR", "table":table
    }}]}));
    a.assistant.messages = vec![user, reply];
    a.assistant.synthetic = true;
}

pub fn load_calculation(a: &mut App) {
    let user = Msg::new(
        "uc",
        Role::User,
        "Do the deposits add up to the amount in my sheet?",
    );
    let mut reply = assistant(
        "ac",
        "I’ll compare the incoming payments with the sheet total.",
    );
    reply.provenance = Some(json!({
        "local_results":[{"calculation": r#"{"payment_count":3,"deposits_sat":"14500","expected_sat":"14500","totals_match":true}"#}]
    }));
    a.assistant.messages = vec![user, reply];
    a.assistant.synthetic = true;
}

pub fn load_code(a: &mut App) {
    let user = Msg::new(
        "uc",
        Role::User,
        "How many key slots can each wallet lose before quorum fails?",
    );
    let mut reply = assistant("ac", "");
    reply.provenance = Some(json!({
        "local_results":[{"wallets":["W1 = Summit","W2 = Reserve","W3 = Archive"],
            "calculation": "W1 | Can lose one key\nW2 | Needs every key\nW3 | Signing rule unknown"}]
    }));
    a.assistant.messages = vec![user, reply];
    a.assistant.synthetic = true;
}

/// A cash flow over nine years of quarters: more bars than a side panel has room to label.
pub fn load_long_cash_flow(a: &mut App) {
    let u = Msg::new("u9", Role::User, "Show my cash flow since I started.");
    let mut m = assistant("a9", "Here is every quarter since your first transaction.");
    let rows: Vec<Value> = (0..38)
        .map(|i| {
            let wave = (i as f64 * 0.9).sin().abs();
            json!({"period": format!("{}-{:02}-01", 2017 + (i + 2) / 4, ((i + 2) % 4) * 3 + 1), "bucket": "quarter", "in_btc": 0.08 + wave * 1.6 + if i == 6 { 5.0 } else { 0.0 }, "out_btc": 0.05 + (i as f64 * 0.4).cos().abs() * 0.9, "in_fiat": 9_000.0 + wave * 40_000.0, "out_fiat": 5_000.0 + i as f64 * 300.0, "in_count": 4 + i % 9, "out_count": 3 + i % 7, "transfer_count": i % 4, "swap_count": 0, "missing_prices": 0})
        })
        .collect();
    let stats = |btc: f64, fiat: f64, count: u64| json!({"count": count, "btc": btc, "fiat": fiat, "missing_prices": 0, "largest": null});
    m.tool_calls = vec![visual(
        "v9",
        "cash_flow",
        "quantity",
        json!({"kind": "fiat", "code": "EUR"}),
        json!({"period": "all", "bucket": "quarter"}),
        json!({"rows": rows, "totals": {"incoming": stats(30.9, 459_046.77, 441), "outgoing": stats(17.6, 244_604.19, 779), "transfers": stats(0.0, 0.0, 99), "swaps": stats(0.0, 0.0, 4), "review": 0, "pending": 0}}),
    )];
    a.assistant.messages = vec![u, m];
    a.assistant.synthetic = true;
}

pub fn load_books(a: &mut App) {
    let name = "ui.profiles.snapshot";
    let mut m = assistant("books-request", "");
    m.status = MsgStatus::Streaming;
    let mut c = call("books", name, ToolStatus::AwaitingConsent, json!({}), None);
    c.needs_consent = true;
    m.tool_calls.push(c);
    a.assistant.messages = vec![Msg::new("ask-books", Role::User, "Compare these books."), m];
    a.assistant.pending_consents = vec![Consent {
        call_id: "books".into(),
        name: name.into(),
        summary: "Include all books?".into(),
        arguments_preview: json!({}),
        review_preview: None,
        reversible: false,
        egresses: false,
        can_allow_session: false,
    }];
    a.assistant.streaming = true;
    a.assistant.synthetic = true;
    a.assistant.book = super::chat::book_now(a);
}

/// Only the visuals turn: every visual source.
pub fn load_visuals(a: &mut App) {
    a.assistant.messages = visuals();
    a.assistant.synthetic = true;
}

/// Only the review, request, error, stopped and approval turns.
pub fn load_approvals(a: &mut App) {
    let (m, c) = approvals();
    a.assistant.messages = m;
    a.assistant.pending_consents = c;
    a.assistant.streaming = true;
    a.assistant.synthetic = true;
    bind_scope(a);
}

/// A question just sent: the answer is preparing (the loader), the Stop button shows.
pub fn load_pending(a: &mut App) {
    let u = Msg::new("lu1", Role::User, "Which transfers still need a match?");
    let mut ans = assistant("la1", "");
    ans.status = MsgStatus::Pending;
    ans.activity_label = Some("Preparing chat".into());
    a.assistant.messages = vec![u, ans];
    a.assistant.streaming = true;
    a.assistant.synthetic = true;
}

/// A question being answered while a tool reads the books: a finished thought, then the reading
/// step live under it.
pub fn load_reading(a: &mut App) {
    load_pending(a);
    if let Some(m) = a.assistant.messages.last_mut() {
        m.status = MsgStatus::Streaming;
        m.activity_label = Some("Reading transactions".into());
        m.thinking_segments = vec![seg(
            "lr0",
            "I should list March's outbound transfers first, then look for an inbound leg for each.",
        )];
        let mut c = call(
            "lr1",
            "ui.transactions.list",
            ToolStatus::Running,
            json!({"limit": 50}),
            None,
        );
        c.segment_id = Some("lr0".into());
        m.tool_calls = vec![c];
    }
    super::thread::work::seed(
        a,
        "la1",
        &[("think:lr0", 4.6, Some(1.4)), ("call:lr1", 1.4, None)],
        (4.6, None),
    );
}

/// Reasoning long enough to scroll its peek.
const THINKING: &str = "The user wants the transfers that still need a match. I should list the unmatched outbound transfers first, then look for an inbound leg within a day whose amount is the same less a network fee.\n\nThe Kraken withdrawal of 0.25 BTC on 11 March has no inbound leg yet. Cold storage shows a deposit of 0.2499 BTC two hours later, which reads like the same move with a 10,000 sat fee.\n\nThe April peg-in to the Liquid wallet needs a second look: the amounts differ by more than a fee, so it may be a partial peg. I will check the wallet list before answering.";

/// A question being thought about: the live thinking step peeks at its reasoning.
pub fn load_thinking(a: &mut App) {
    load_pending(a);
    if let Some(m) = a.assistant.messages.last_mut() {
        m.status = MsgStatus::Streaming;
        m.activity_label = Some("Thinking".into());
        m.thinking_segments = vec![seg("lt1", THINKING)];
    }
    super::thread::work::seed(a, "la1", &[("think:lt1", 4.2, None)], (4.2, None));
}

/// A finished turn whose work folds into "Worked for 12s": two reasoning rounds and three reads.
pub fn load_worked(a: &mut App) {
    let u = Msg::new("wu1", Role::User, "Which transfers still need a match?");
    let mut ans = assistant(
        "wa1",
        "Two transfers still need a match:\n\n1. The **0.25 BTC** withdrawal from Kraken on 11 March. Cold storage received 0.2499 BTC two hours later, so it is most likely the same move less a 10,000 sat fee.\n2. The **0.1 BTC** peg-in to the Liquid wallet on 2 April. The amounts differ by more than a fee, so check whether part of it stayed on-chain.\n\nPair the first one on the Transfers page; the second needs the peg-in's claim transaction.",
    );
    ans.thinking_segments = vec![
        seg(
            "w1",
            "The user wants the transfers that still need a match. I should read the transfer journal and search March's withdrawals.",
        ),
        seg(
            "w2",
            "One Kraken withdrawal has a likely inbound leg in cold storage. The Liquid peg-in differs by more than a fee; the wallet list tells me which wallets could hold the rest.",
        ),
    ];
    let mut c1 = call(
        "wc1",
        "ui.journals.transfers.list",
        ToolStatus::Done,
        json!({"status": "unmatched"}),
        Some(
            json!({"kind": "ui.journals.transfers.list", "data": {"summary": {"journal_transfer_entries": 14, "manual_pairs": 2}}}),
        ),
    );
    c1.segment_id = Some("w1".into());
    let mut c2 = call(
        "wc2",
        "ui.transactions.search",
        ToolStatus::Done,
        json!({"query": "withdrawal", "from": "2025-03-01", "to": "2025-04-30"}),
        Some(
            json!({"kind": "ui.transactions.search", "data": {"txs": [{"id": "tx-2025-0311-kraken"}, {"id": "tx-2025-0402-peg"}]}}),
        ),
    );
    c2.segment_id = Some("w1".into());
    let mut c3 = call(
        "wc3",
        "ui.wallets.list",
        ToolStatus::Done,
        json!({}),
        Some(
            json!({"kind": "ui.wallets.list", "data": {"wallets": [{"label": "Cold storage"}, {"label": "Kraken"}, {"label": "Liquid"}]}}),
        ),
    );
    c3.segment_id = Some("w2".into());
    ans.tool_calls = vec![c1, c2, c3];
    a.assistant.messages = vec![u, ans];
    a.assistant.synthetic = true;
    super::thread::work::seed(
        a,
        "wa1",
        &[
            ("think:w1", 12.9, Some(9.7)),
            ("call:wc1", 9.7, Some(8.6)),
            ("call:wc2", 8.6, Some(7.3)),
            ("think:w2", 7.3, Some(3.4)),
            ("call:wc3", 3.4, Some(3.0)),
        ],
        (12.9, Some(0.6)),
    );
}

/// When the replayed turn's parts happen, in seconds on the app clock.
const REPLAY_THINK: (f64, f64) = (0.4, 4.0);
const REPLAY_READ: (f64, f64) = (4.2, 5.4);
const REPLAY_WALLETS: (f64, f64) = (5.6, 6.3);
const REPLAY_THINK2: (f64, f64) = (7.0, 8.4);
const REPLAY_ANSWER: (f64, f64) = (8.8, 10.4);
const REPLAY_ANSWER_TEXT: &str = "Two transfers still need a match: the **0.25 BTC** Kraken withdrawal on 11 March, most likely the 0.2499 BTC that reached cold storage two hours later, and the **0.1 BTC** peg-in to the Liquid wallet on 2 April, whose amounts differ by more than a fee.";

/// The first `share` of `s`, cut at a character.
fn revealed(s: &str, (from, to): (f64, f64), t: f64) -> &str {
    let share = ((t - from) / (to - from)).clamp(0.0, 1.0);
    let n = (s.chars().count() as f64 * share).round() as usize;
    s.char_indices().nth(n).map_or(s, |(i, _)| &s[..i])
}

/// The replayed turn at clock `t`.
fn replay_at(t: f64) -> (Vec<Msg>, bool) {
    let u = Msg::new("ru1", Role::User, "Which transfers still need a match?");
    let mut ans = assistant("ra1", revealed(REPLAY_ANSWER_TEXT, REPLAY_ANSWER, t));
    let done = t >= REPLAY_ANSWER.1;
    ans.status = if done {
        MsgStatus::Done
    } else {
        MsgStatus::Streaming
    };
    ans.thinking_segments = vec![
        seg("rs1", revealed(THINKING, REPLAY_THINK, t)),
        seg(
            "rs2",
            revealed(
                "The Kraken withdrawal has a likely inbound leg in cold storage; the peg-in needs the claim transaction. That is enough to answer.",
                REPLAY_THINK2,
                t,
            ),
        ),
    ];
    let status = |(from, to): (f64, f64)| {
        if t < from {
            None
        } else if t < to {
            Some(ToolStatus::Running)
        } else {
            Some(ToolStatus::Done)
        }
    };
    for (id, name, span, result) in [
        (
            "rc1",
            "ui.transactions.search",
            REPLAY_READ,
            json!({"kind": "ui.transactions.search", "data": {"txs": [{"id": "tx-2025-0311-kraken"}, {"id": "tx-2025-0402-peg"}]}}),
        ),
        (
            "rc2",
            "ui.wallets.list",
            REPLAY_WALLETS,
            json!({"kind": "ui.wallets.list", "data": {"wallets": [{"label": "Cold storage"}, {"label": "Kraken"}, {"label": "Liquid"}]}}),
        ),
    ] {
        if let Some(st) = status(span) {
            let mut c = call(
                id,
                name,
                st,
                json!({}),
                (st == ToolStatus::Done).then_some(result),
            );
            c.segment_id = Some("rs1".into());
            ans.tool_calls.push(c);
        }
    }
    (vec![u, ans], !done)
}

/// A turn that plays itself out on the clock (`assistant-thread-replay`).
pub fn load_replay(a: &mut App) {
    a.assistant.replay = true;
    a.assistant.synthetic = true;
    replay_poll(a);
}

/// Every frame while a replay plays: the turn as it stands at this clock.
pub fn replay_poll(a: &mut App) -> bool {
    if !a.assistant.replay {
        return false;
    }
    let (messages, streaming) = replay_at(a.clock);
    let sig = |m: &[Msg]| {
        m.iter()
            .map(|m| {
                format!(
                    "{}:{:?}:{}:{:?}",
                    m.content.len(),
                    m.status,
                    m.thinking_segments
                        .iter()
                        .map(|s| s.content.len().to_string())
                        .collect::<Vec<_>>()
                        .join(","),
                    m.tool_calls.iter().map(|c| c.status).collect::<Vec<_>>()
                )
            })
            .collect::<Vec<_>>()
            .join("|")
    };
    if sig(&messages) == sig(&a.assistant.messages) && streaming == a.assistant.streaming {
        return false;
    }
    a.assistant.messages = messages;
    a.assistant.streaming = streaming;
    if !streaming {
        a.assistant.replay = false;
    }
    true
}

/// A turn waiting on a consent in the middle of its work: the timeline, then the request.
pub fn load_consent(a: &mut App) {
    let u = Msg::new("cu1", Role::User, "Are my balances up to date?");
    let mut ans = assistant("ca1", "");
    ans.status = MsgStatus::Streaming;
    ans.thinking_segments = vec![seg(
        "cs1",
        "The last sync is from yesterday. Refreshing the connections needs the network, so I have to ask first.",
    )];
    let mut c1 = call(
        "cc1",
        "ui.wallets.list",
        ToolStatus::Done,
        json!({}),
        Some(
            json!({"kind": "ui.wallets.list", "data": {"wallets": [{"label": "Cold storage"}, {"label": "Kraken"}]}}),
        ),
    );
    c1.segment_id = Some("cs1".into());
    let mut c2 = call(
        "cc2",
        "ui.freshness.run",
        ToolStatus::AwaitingConsent,
        json!({"all": true, "journals": true}),
        None,
    );
    c2.needs_consent = true;
    c2.approval = Some("required".into());
    c2.segment_id = Some("cs1".into());
    ans.tool_calls = vec![c1, c2];
    a.assistant.messages = vec![u, ans];
    a.assistant.pending_consents = vec![Consent {
        call_id: "cc2".into(),
        name: "ui.freshness.run".into(),
        summary: "Refresh every connection from its configured backend".into(),
        arguments_preview: json!({"all": true, "journals": true}),
        review_preview: None,
        reversible: true,
        egresses: true,
        can_allow_session: true,
    }];
    a.assistant.streaming = true;
    a.assistant.synthetic = true;
    super::thread::work::seed(
        a,
        "ca1",
        &[("think:cs1", 5.3, Some(2.2)), ("call:cc1", 2.2, Some(1.5))],
        (5.3, None),
    );
}

/// A question being answered while a figure is drawn (the drawing loader and placeholder).
pub fn load_drawing(a: &mut App) {
    load_pending(a);
    if let Some(m) = a.assistant.messages.last_mut() {
        m.status = MsgStatus::Streaming;
        m.activity_label = Some("Drawing cash flow".into());
        m.tool_calls = vec![call(
            "ld1",
            "ui.visuals.render",
            ToolStatus::Running,
            json!({"source": "cash_flow"}),
            None,
        )];
    }
    super::thread::work::seed(a, "la1", &[("call:ld1", 2.1, None)], (2.1, None));
}

/// An answer streaming in (reasoning open, text arriving) with one question queued behind it.
pub fn load_streaming(a: &mut App) {
    let u = Msg::new("lu1", Role::User, "Which transfers still need a match?");
    let mut ans = assistant(
        "la1",
        "Two transfers still need a match. The first is the **0.25 BTC** withdrawal from Kraken on",
    );
    ans.status = MsgStatus::Streaming;
    ans.activity_label = Some("Generating".into());
    ans.thinking_segments = vec![seg(
        "ls1",
        "The pairing candidates list two unmatched outbound transfers; I should name both.",
    )];
    ans.tool_calls = vec![call(
        "lc1",
        "ui.transfers.candidates",
        ToolStatus::Done,
        json!({"limit": 20}),
        Some(json!({"kind": "ui.transfers.candidates", "data": {"candidates": []}})),
    )];
    ans.tool_calls[0].segment_id = Some("ls1".into());
    a.assistant.messages = vec![u, ans];
    a.assistant.streaming = true;
    a.assistant.synthetic = true;
    super::thread::work::seed(
        a,
        "la1",
        &[("think:ls1", 6.0, Some(2.2)), ("call:lc1", 2.2, Some(1.6))],
        (6.0, Some(1.2)),
    );
    if let Some(book) = super::chat::book_now(a) {
        a.assistant.queued = vec![queued("lq1", "And which swaps?", vec![], book)];
    }
}

fn queued(id: &str, prompt: &str, files: Vec<ChatFile>, book: super::chat::Book) -> Queued {
    Queued {
        id: id.into(),
        held: false,
        prompt: prompt.into(),
        files,
        parked: super::chat::Parked::page(super::screen::context_for("/overview", ""), book),
    }
}

/// The queue tray: an answer streaming with `n` questions waiting behind it (three fit, more
/// scroll). The second is long enough to cut at two lines and carries a file.
pub fn load_queue(a: &mut App, n: usize) {
    load_streaming(a);
    // The default scene book has no ids yet; the rows only need a book to belong to.
    let book = super::chat::book_now(a).unwrap_or_else(|| ("synthetic".into(), "book".into()));
    let ledger = ChatFile {
        workbook: None,
        key: "file-q1".into(),
        view: AttachmentView {
            filename: "kraken-ledger-2025.csv".into(),
            kind: Some("delimited".into()),
            size_bytes: Some(48_213),
        },
        state: FileState::Ready,
        book: Some(book.clone()),
    };
    let rows: [(&str, Vec<ChatFile>); 5] = [
        ("And which swaps?", vec![]),
        (
            "Here is the Kraken ledger for March. Does every withdrawal in it have a matching deposit in cold storage, and which of them are still missing a price before I can export the year?",
            vec![ledger],
        ),
        ("Then prepare the 2025 tax export.", vec![]),
        ("Which wallets have not synced this week?", vec![]),
        ("Show my cash flow for the last six months.", vec![]),
    ];
    a.assistant.queued = rows
        .into_iter()
        .take(n)
        .enumerate()
        .map(|(i, (prompt, files))| queued(&format!("sq{i}"), prompt, files, book.clone()))
        .collect();
}

/// A reply that narrates between its calls, built from the stream's own records so its flow is
/// the recorded one: a sentence, a read, reasoning, another sentence, a read that fails (its
/// card stays where it happened), then the reasoning it is in now, live at the bottom. `done`:
/// the same turn after its answer, the steps folded under the summary and the card left out.
pub fn load_interleaved(a: &mut App, done: bool) {
    let u = Msg::new(
        "iu1",
        Role::User,
        "Are my March transfers matched and priced?",
    );
    let mut ans = assistant("ia1", "");
    ans.status = MsgStatus::Pending;
    let text = |t: &str| json!({"kind": "ai.chat.delta", "data": {"delta": {"content": t}}});
    let think = |t: &str| json!({"kind": "ai.chat.delta", "data": {"delta": {"reasoning": t}}});
    let waiting = || json!({"kind": "ai.chat.status", "data": {"phase": "waiting_for_model"}});
    let called = |id: &str, name: &str| json!({"kind": "ai.chat.tool_call", "data": {"call_id": id, "name": name, "arguments": {}, "kind_class": "read_only"}});
    let mut records = vec![
        text("I'll look at the transfers first, then at their prices."),
        called("ic1", "ui.journals.transfers.list"),
        json!({"kind": "ai.chat.tool_result", "data": {"call_id": "ic1", "ok": true, "envelope": {"kind": "ui.journals.transfers.list", "data": {"summary": {"journal_transfer_entries": 14, "manual_pairs": 2}}}}}),
        waiting(),
        think(
            "Fourteen transfer entries, two paired by hand. Two outbound transfers in March have no inbound leg yet: the Kraken withdrawal and the Liquid peg-in.",
        ),
        text("Two transfers are still unmatched. Checking whether they are priced."),
        called("ic2", "ui.rates.coverage"),
        json!({"kind": "ai.chat.tool_result", "data": {"call_id": "ic2", "ok": false, "reason": "rate_cache_unavailable", "message": "The rate cache has no EUR prices for March 2025."}}),
        waiting(),
        think(
            "The coverage read failed, so I cannot say which of the two is priced. I can still name both transfers and say what is missing.",
        ),
    ];
    if done {
        records.push(text(
            "Two March transfers still need a match: the **0.25 BTC** Kraken withdrawal on 11 March and the **0.1 BTC** peg-in on 2 April. I could not check their prices: the rate cache has no EUR prices for March 2025.",
        ));
    }
    for r in &records {
        super::stream::apply_record(&mut ans, r, false);
    }
    if done {
        ans.status = MsgStatus::Done;
    }
    let segs: Vec<String> = ans
        .thinking_segments
        .iter()
        .filter(|s| !s.content.is_empty())
        .map(|s| format!("think:{}", s.id))
        .collect();
    a.assistant.messages = vec![u, ans];
    a.assistant.streaming = !done;
    a.assistant.synthetic = true;
    let end = done.then_some(1.1);
    let mut steps = vec![("call:ic1", 10.8, Some(9.9))];
    if let [first, second] = segs.as_slice() {
        steps.push((first.as_str(), 9.6, Some(6.2)));
        steps.push((second.as_str(), 3.7, end));
    }
    super::thread::work::seed(a, "ia1", &steps, (11.4, end));
}

/// Files staged in the composer for the next message: a ready CSV, an uploading PDF and a
/// ready image.
pub fn files() -> Vec<ChatFile> {
    vec![
        ChatFile {
            workbook: None,
            key: "file-1".into(),
            view: AttachmentView {
                filename: "kraken-ledger-2025.csv".into(),
                kind: Some("delimited".into()),
                size_bytes: Some(48_213),
            },
            state: FileState::Ready,
            book: None,
        },
        ChatFile {
            workbook: None,
            key: "file-2".into(),
            view: AttachmentView {
                filename: "bank-statement-march.pdf".into(),
                kind: Some("pdf".into()),
                size_bytes: Some(1_204_000),
            },
            state: FileState::Uploading,
            book: None,
        },
        ChatFile {
            workbook: None,
            key: "file-3".into(),
            view: AttachmentView {
                filename: "receipt.png".into(),
                kind: Some("image".into()),
                size_bytes: Some(212_400),
            },
            state: FileState::Sent,
            book: None,
        },
    ]
}

/// A 70-character report name, the kind a PDF export gets: long enough that every surface that
/// shows a file name has to cut it.
pub const LONG_PDF: &str =
    "kassiber-report-austria-2025-full-accounting-export-2026-12-04-111434.pdf";

/// A failure that names a long path without a space to break at.
pub const LONG_ERROR: &str = "Could not read the attachment: /private/var/folders/xy/kassiber-staging-0f3a9c1e2d4b6a7f/kassiber-report-austria-2025-full-accounting-export-2026-12-04-111434.pdf (permission denied).";

/// A model id longer than the picker trigger is wide.
pub const LONG_MODEL: &str = "hf.co/unsloth/Qwen3.6-35B-A3B-Instruct-2507-GGUF:UD-Q4_K_XL-extended";

/// Files staged in the composer whose names are longer than the card: the long report, a CSV
/// with no extension break, and one name without spaces or separators.
pub fn long_files() -> Vec<ChatFile> {
    let file = |key: &str, name: &str, kind: &str, size: u64, state: FileState| ChatFile {
        workbook: None,
        key: key.into(),
        view: AttachmentView {
            filename: name.into(),
            kind: Some(kind.into()),
            size_bytes: Some(size),
        },
        state,
        book: None,
    };
    vec![
        file("file-l1", LONG_PDF, "pdf", 2_481_220, FileState::Ready),
        file(
            "file-l2",
            "Bitpanda Trade History Kontoauszug Jänner bis Dezember 2025 (alle Konten).csv",
            "delimited",
            96_400,
            FileState::Uploading,
        ),
        file(
            "file-l3",
            "bc1qxy2kgdygjrsqtzq2n0yrf2493p83kkfjhx0wlh-utxo-snapshot.xlsx",
            "spreadsheet",
            31_020,
            FileState::Sent,
        ),
    ]
}

/// A sent question carrying the long report, then a short answer.
pub fn load_long(a: &mut App) {
    let mut u = Msg::new(
        "ou1",
        Role::User,
        "Here is the report I exported. Does it match the book?",
    );
    u.attachments = vec![
        AttachmentView {
            filename: LONG_PDF.into(),
            kind: Some("pdf".into()),
            size_bytes: Some(2_481_220),
        },
        AttachmentView {
            filename: "receipt.png".into(),
            kind: Some("image".into()),
            size_bytes: Some(212_400),
        },
    ];
    let ans = assistant(
        "oa1",
        "The report's totals match the book for 2025.\n\n`tx-2025-0311-kraken-withdrawal-8f3a9c1e2d4b6a7f0e1d2c3b4a5f6e7d8c9b0a1f2e3d4c5b6a7f8e9d0c1b2a3f4e5d6c7b8a9f0e1d2c3b4a5f6e7d8c9b0` is the only withdrawal still without a price.",
    );
    a.assistant.messages = vec![u, ans];
    a.assistant.synthetic = true;
}

/// Saved chats for the History submenu and the quick-resume list.
pub fn sessions() -> SessionList {
    let row = |id: &str, title: &str, at: &str, n: u64| SessionRow {
        id: id.into(),
        title: title.into(),
        updated_at: at.into(),
        message_count: n,
    };
    SessionList {
        sessions: vec![
            row(
                "synthetic-1",
                "Unmatched transfers in March",
                "2026-11-14T16:42:00Z",
                6,
            ),
            row(
                "synthetic-2",
                "Prepare the 2025 tax export",
                "2026-11-12T09:05:00Z",
                12,
            ),
            row(
                "synthetic-3",
                "Why is the cold storage balance off?",
                "2026-11-03T18:20:00Z",
                4,
            ),
            row(
                "synthetic-4",
                "Reprocess journals after the Kraken import",
                "2026-10-28T11:11:00Z",
                9,
            ),
        ],
        history_enabled: true,
    }
}
