//! Real CLI, MCP, daemon, consent loop and book. Only the provider is scripted.
use super::*;
use std::os::unix::fs::PermissionsExt;

const RANK: &str =
    r#"{"direction":"outbound","asset":"BTC","kind":"withdrawal","which":"largest","limit":1}"#;
const EDIT:&str="Set the note on my single largest BTC withdrawal to Equipment 42. Do not fetch prices or sync.";

fn fixture() -> (Sandbox, ScriptedProvider, String, String) {
    let sandbox = book();
    let file = sandbox.path("synthetic.csv");
    std::fs::write(&file,"Date,Type,Amount,Asset,Note\n2025-01-03,Deposit,0.12014783,BTC,canary-opening\n2025-02-02,Withdrawal,0.02117324,BTC,canary-hardware\n2025-04-04,Withdrawal,0.00210001,BTC,canary-other\n").unwrap();
    for args in [
        &[
            "wallets",
            "create",
            "--label",
            "canary-wallet",
            "--kind",
            "custom",
        ][..],
        &[
            "wallets",
            "import-ledger",
            "--wallet",
            "canary-wallet",
            "--file",
            file.to_str().unwrap(),
        ],
        &["journals", "process"],
    ] {
        let out = sandbox.machine(args);
        assert_eq!(out.code, 0, "{}", out.text());
    }
    let rows = sandbox
        .machine(&[
            "transactions",
            "list",
            "--asset",
            "BTC",
            "--direction",
            "outbound",
            "--sort",
            "amount",
            "--order",
            "desc",
        ])
        .json();
    let ordered = rows["data"].as_array().unwrap();
    assert_eq!(ordered.len(), 2);
    assert_eq!(ordered[0]["amount_msat"], 2117324000_i64);
    let id = |i: usize| ordered[i]["id"].as_str().unwrap().to_owned();
    (sandbox, ScriptedProvider::new().unwrap(), id(0), id(1))
}

fn start(sandbox: &Sandbox, provider: &ScriptedProvider) -> Live {
    let mut live = Live::start(sandbox);
    let mut t = Transcript::new("ai_chat/boundaries");
    let result=live.send(&mut t,sandbox,json!({"kind":"ai.providers.create","args":{"name":"tool-local","kind":"local","base_url":provider.base_url(),"default_model":"test-model"}}));
    assert_ne!(result["kind"], "error", "{result}");
    live
}

fn request(text: &str, sharing: &str) -> Value {
    json!({"model":"test-model","provider":"tool-local","system_prompt_kind":"kassiber","tools_enabled":true,"persist":false,
           "permission_mode":if sharing=="private" {"auto"} else {"full_access"},"tool_profile":"scoped","sharing":sharing,"messages":[{"role":"user","content":text}]})
}

fn run(
    live: &mut Live,
    id: &str,
    args: Value,
    decisions: &[&str],
) -> (Vec<Value>, BTreeMap<String, Value>) {
    live.write(&json!({"request_id":id,"kind":"ai.chat","args":args}));
    let mut cards = Vec::new();
    let mut results = BTreeMap::new();
    loop {
        let record: Value = serde_json::from_str(&live.read()).unwrap();
        let data = &record["data"];
        match record["kind"].as_str().unwrap() {
            "error" => panic!("{record}"),
            "ai.chat.tool_consent_required" => {
                let decision = decisions
                    .get(cards.len())
                    .unwrap_or_else(|| panic!("unexpected consent {record}"));
                assert_eq!(data["can_allow_session"], false);
                live.write(&json!({"request_id":format!("{id}-{}",cards.len()),"kind":"ai.tool_call.consent",
                    "args":{"target_request_id":id,"call_id":data["call_id"],"decision":decision}}));
                cards.push(data.clone());
            }
            "ai.chat.tool_result" => {
                results.insert(data["call_id"].as_str().unwrap().to_owned(), data.clone());
            }
            "ai.chat" => break,
            _ => {}
        }
    }
    assert_eq!(cards.len(), decisions.len(), "{results:?}");
    (cards, results)
}

fn call(id: &str, name: &str, args: &str) -> Reply {
    responses(vec![function_call(id, name, args)], None)
}

fn auto_book(prompt: &str) -> Value {
    let mut args = request(prompt, "private");
    args["sharing"] = json!("book");
    args["tool_profile"] = json!("full");
    args
}

/// Parse the model's actual input, not the richer local tool_result event.
fn shared_result(body: &[u8], id: &str) -> Value {
    let wire: Value = serde_json::from_slice(body).unwrap();
    let item = wire["input"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["type"] == "function_call_output" && i["call_id"] == id)
        .unwrap_or_else(|| panic!("no result for {id}"));
    serde_json::from_str(item["output"].as_str().unwrap()).unwrap()
}

fn euro_book() -> Sandbox {
    let mut sandbox = Sandbox::book(
        "
        INSERT INTO workspaces(id,label,created_at) VALUES('w','Demo','2025');
        INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,created_at)
            VALUES('p','w','Book','EUR','at','2025');
        INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at)
            VALUES('cold','w','p','Savings','manual','2025');
        INSERT INTO settings(key,value) VALUES('context_workspace','w'),('context_profile','p');
    ",
    );
    sandbox
        .set("KASSIBER_RUST_TEST_AI_TIME", TIME)
        .set("KASSIBER_RUST_TEST_AI_CHECKED_AT", CHECKED_AT)
        .set("KASSIBER_NO_EGRESS", "1");
    sandbox.journal_clock(TIME);
    for (n, amount, rate, price, direction, kind) in [
        (1, 50, 10000, 5000, "inbound", "buy"),
        (2, 10, 20000, 2000, "outbound", "sell"),
        (3, 25, 30000, 7500, "inbound", "buy"),
        (4, 5, 40000, 2000, "outbound", "sell"),
        (5, 8, 50000, 4000, "outbound", "sell"),
        (6, 20, 60000, 12000, "outbound", "sell"),
    ] {
        sandbox.sql(&format!("INSERT INTO transactions(
            id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,confirmed_at,direction,asset,
            amount,fee,kind,fiat_currency,fiat_rate,fiat_rate_exact,fiat_value,fiat_value_exact,
            pricing_source_kind,pricing_quality,note,raw_json,created_at)
            VALUES('tx-{n}','w','p','cold','fp-{n}','2025-0{n}-02T12:15:00Z','2025-0{n}-02T12:35:00Z',
            '{direction}','BTC',{amount}000000000,0,'{kind}','EUR',{rate},'{rate}',{price},'{price}',
            'manual','exact','private-euro-note','{{}}','2025');"));
    }
    let process = sandbox.machine(&["journals", "process"]);
    assert_eq!(process.code, 0, "{}", process.text());
    sandbox
}

#[test]
fn ordinary_auto_followups_use_the_actual_five_ids_and_signed_recorded_euros() {
    let sandbox = euro_book();
    let provider = ScriptedProvider::new().unwrap();
    let mut live = start(&sandbox, &provider);
    let mut args = auto_book("What can you tell me about these wallets?");
    provider.queue(
        "POST",
        "responses",
        vec![
            call("inventory", "ui_wallets_list", "{}"),
            answer("Savings."),
        ],
    );
    run(&mut live, "wallets", args.clone(), &[]);
    let wallets = shared_result(&provider.requests().last().unwrap().body, "inventory");
    assert_eq!(
        wallets["envelope"]["data"]["wallets"][0]["label"],
        "Savings"
    );
    args["messages"].as_array_mut().unwrap().extend([
        json!({"role":"assistant","content":"Savings."}),
        json!({"role":"user","content":"Show me the top 5 movements."}),
    ]);
    provider.queue(
        "POST",
        "responses",
        vec![
            call(
                "top",
                "ui_transactions_extremes",
                r#"{"asset":"BTC","which":"largest","limit":5}"#,
            ),
            answer("Five movements in order."),
        ],
    );
    run(&mut live, "top", args.clone(), &[]);
    let top = shared_result(&provider.requests().last().unwrap().body, "top");
    let rows = top["largest"].as_array().unwrap();
    assert_eq!(rows.len(), 5);
    assert_eq!(top["total"], 6);
    assert!(!top.to_string().contains("private-euro-note"));
    args["messages"].as_array_mut().unwrap().extend([
        json!({"role":"assistant","content":"Five movements in order."}),
        json!({"role":"user","content":"in euro?"}),
    ]);
    // A stateless agent can repeat the ranking using the visible filters.
    // No ID from the previous tool response is replayed with chat history.
    let mut lookups = vec![function_call(
        "fresh",
        "ui_transactions_extremes",
        r#"{"asset":"BTC","which":"largest","limit":5}"#,
    )];
    lookups.extend(rows.iter().enumerate().map(|(i, row)| {
        function_call(
            &format!("price-{i}"),
            "ui_transactions_resolve",
            &json!({"query":row["id"]}).to_string(),
        )
    }));
    provider.queue(
        "POST",
        "responses",
        vec![responses(lookups, None), answer("Five EUR values.")],
    );
    run(&mut live, "eur", args, &[]);
    let requests = provider.requests();
    let body = &requests.last().unwrap().body;
    let fresh = shared_result(body, "fresh");
    assert_eq!(fresh["largest"], top["largest"]);
    for (i, expected) in [5000.0, 7500.0, -12000.0, -2000.0, -4000.0]
        .into_iter()
        .enumerate()
    {
        assert_eq!(fresh["largest"][i]["fiatValue"], expected);
        assert_eq!(fresh["largest"][i]["fiatCurrency"], "EUR");
        assert_eq!(fresh["largest"][i]["account"], "Savings");
        let output = shared_result(body, &format!("price-{i}"));
        let tx = &output["envelope"]["data"]["transaction"];
        assert_eq!(tx["id"], rows[i]["id"]);
        assert_eq!(tx["fiatValue"], expected);
        assert_eq!(tx["fiatCurrency"], "EUR");
        assert!(!output.to_string().contains("private-euro-note"));
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn tied_rankings_keep_each_price_in_auto_and_only_share_the_preview_in_private() {
    let sandbox = euro_book();
    sandbox.sql("UPDATE transactions SET amount=50000000000, fiat_value=15000, fiat_value_exact='15000' WHERE id='tx-3'");
    let provider = ScriptedProvider::new().unwrap();
    let mut live = start(&sandbox, &provider);
    let prompt = "Show my largest BTC deposit.";
    for (id, args, decisions) in [
        ("auto", auto_book(prompt), &[][..]),
        ("private", request(prompt, "private"), &["allow_once"][..]),
    ] {
        provider.queue(
            "POST",
            "responses",
            vec![
                call("tied", "ui_transactions_extremes",
                    r#"{"asset":"BTC","direction":"inbound","which":"largest","limit":1,"display_locally":false}"#),
                answer("Two deposits tie."),
            ],
        );
        let (cards, _) = run(&mut live, id, args, decisions);
        let sent = shared_result(&provider.requests().last().unwrap().body, "tied");
        let choices = sent["tied_choices"].as_array().unwrap();
        assert_eq!(choices.len(), 2);
        assert_eq!(sent["more_tied"], false);
        assert!(!sent.to_string().contains("private-euro-note"));
        for choice in choices {
            assert_eq!(choice["tied"], true);
            assert_eq!(choice["principal"], "0.5");
            if id == "auto" {
                assert_eq!(choice["fiatCurrency"], "EUR");
                assert_eq!(
                    choice["fiatValue"],
                    if choice["id"] == "tx-1" {
                        5000.0
                    } else {
                        15000.0
                    }
                );
            } else {
                assert!(choice.get("fiatValue").is_none());
                assert!(choice.get("account").is_none());
            }
        }
        if id == "private" {
            assert_eq!(cards[0]["name"], "ai.share_result");
            let preview: Value =
                serde_json::from_str(cards[0]["arguments_preview"]["output"].as_str().unwrap())
                    .unwrap();
            assert_eq!(sent, preview);
        }
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn implicit_followup_edits_show_the_current_target_and_recheck_it_under_lock() {
    let sandbox = euro_book();
    let provider = ScriptedProvider::new().unwrap();
    let mut live = start(&sandbox, &provider);
    let ranking = r#"{"asset":"BTC","which":"largest","limit":5}"#;
    provider.queue(
        "POST",
        "responses",
        vec![
            call("top", "ui_transactions_extremes", ranking),
            answer("Five movements."),
        ],
    );
    let mut args = auto_book("Show the top five movements.");
    run(&mut live, "top", args.clone(), &[]);
    let top = shared_result(&provider.requests().last().unwrap().body, "top");
    assert_eq!(top["largest"][1]["id"], "tx-3");
    args["messages"].as_array_mut().unwrap().extend([
        json!({"role":"assistant","content":"Five movements."}),
        json!({"role":"user","content":"Markiere den zweiten mit dem Vermerk Paper."}),
    ]);
    let update = || {
        call(
            "edit",
            "ui_transactions_metadata_update",
            r#"{"transaction":"tx-3","note":"Paper"}"#,
        )
    };
    let change = |amount: i64| {
        sandbox.sql(&format!(
            "UPDATE transactions SET amount={amount} WHERE id='tx-3';
         UPDATE profiles SET journal_input_version=journal_input_version+1;"
        ))
    };
    change(3_000_000_000);
    provider.queue("POST", "responses", vec![update(), answer("Stopped.")]);
    live.write(&json!({"request_id":"stale","kind":"ai.chat","args":args}));
    let mut shown = false;
    let mut refused = false;
    loop {
        let record: Value = serde_json::from_str(&live.read()).unwrap();
        let data = &record["data"];
        match record["kind"].as_str().unwrap() {
            "error" => panic!("{record}"),
            "ai.chat.tool_consent_required" => {
                assert!(!shown);
                shown = true;
                let selected = &data["arguments_preview"]["selected"];
                assert_eq!(selected["id"], "tx-3");
                assert_eq!(selected["principal"], "0.03");
                assert_eq!(selected["account"], "Savings");
                assert_eq!(selected["query"]["txids"], json!(["tx-3"]));
                assert_eq!(data["requires_confirmation"], true);
                assert_eq!(data["can_allow_session"], false);
                change(4_000_000_000);
                live.write(&json!({"request_id":"decision","kind":"ai.tool_call.consent",
                    "args":{"target_request_id":"stale","call_id":data["call_id"],"decision":"allow_once"}}));
            }
            "ai.chat.tool_result" => {
                assert_eq!(data["reason"], "stale_plan", "{data}");
                refused = true;
            }
            "ai.chat" => break,
            _ => {}
        }
    }
    assert!(shown && refused);
    assert!(sandbox
        .query_strings("SELECT id FROM transactions WHERE note='Paper'")
        .is_empty());
    for (i, prompt, decisions) in [
        (0, "I meant the second one.", &["deny"][..]),
        (1, "Use tx-30.", &["deny"][..]),
        (2, "Set the note on tx-3 to Paper.", &[][..]),
    ] {
        provider.queue("POST", "responses", vec![update(), answer("Done.")]);
        args["messages"][2]["content"] = json!(prompt);
        let (_, results) = run(&mut live, &format!("edit-{i}"), args.clone(), decisions);
        assert_eq!(results["edit"]["ok"], decisions.is_empty());
    }
    assert_eq!(
        sandbox.query_strings("SELECT id FROM transactions WHERE note='Paper'"),
        ["tx-3"]
    );
    for sort in ["amount", "fiat-value", "fee"] {
        provider.queue(
            "POST",
            "responses",
            vec![
                call(
                    "rows",
                    "ui_transactions_list",
                    &json!({"sort":sort,"limit":5}).to_string(),
                ),
                update(),
                answer("Done."),
            ],
        );
        let (cards, _) = run(&mut live, sort, auto_book("Mark one of these."), &["deny"]);
        assert_eq!(cards[0]["arguments_preview"]["selected"]["id"], "tx-3");
    }
    args["messages"][2]["content"] = json!("Set the note on the second one.");
    provider.queue(
        "POST",
        "responses",
        vec![
            call(
                "edit",
                "ui_transactions_metadata_update",
                r#"{"transaction":"tx-3","note":"Fresh"}"#,
            ),
            answer("Done."),
        ],
    );
    let (cards, results) = run(&mut live, "fresh", args, &["allow_once"]);
    assert_eq!(
        cards[0]["arguments_preview"]["selected"]["principal"],
        "0.04"
    );
    assert_eq!(results["edit"]["ok"], true);
    assert_eq!(
        sandbox.query_strings("SELECT id FROM transactions WHERE note='Fresh'"),
        ["tx-3"]
    );
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

fn enable_mcp_reads(sandbox: &Sandbox) {
    let access = sandbox.path("agents.json");
    std::fs::write(
        &access,
        r#"{"agent_access":"full","grant":"read","mcp_enabled":true,"schema_version":1}"#,
    )
    .unwrap();
    std::fs::set_permissions(&access, std::fs::Permissions::from_mode(0o600)).unwrap();
}

#[test]
fn tax_read_uses_the_same_blockers_in_chat_and_mcp_and_never_taxes_usd_as_eur() {
    use kassiber_envelope::{dict, get, s};
    use kassiber_pyjson::Value as PyValue;
    let sandbox = euro_book();
    enable_mcp_reads(&sandbox);
    let mcp = || {
        let response = sandbox.machine(&[
            "mcp",
            "call",
            "--workspace",
            "Demo",
            "--profile",
            "Book",
            "--tool",
            "reports_tax_summary",
            "--arguments",
            r#"{"year":2025}"#,
        ]);
        assert_eq!(response.code, 0, "{}", response.text());
        response.json()["data"]["data"].clone()
    };
    let summary = mcp();
    assert_eq!(summary["fiat_currency"], "EUR", "{summary}");
    assert_eq!(
        summary["indicative_tax"]["status"], "indicative",
        "{summary}"
    );
    sandbox.with_book(false, |conn| {
        let failed = dict([("ok", PyValue::Bool(false))]);
        let args = dict([("year", PyValue::from(2025))]);
        let summary = kassiber_journals::tax_summary_for_ai(conn, &args, Some(&failed)).unwrap();
        let estimate = get(&summary, "indicative_tax").unwrap();
        assert_eq!(get(estimate, "status"), Some(&s("withheld")));
        assert_eq!(get(estimate, "estimated_tax_eur_cents"), Some(&PyValue::Null));
        assert!(matches!(get(estimate, "withheld_by"), Some(PyValue::List(ids)) if ids.contains(&s("sync_failed"))));
    });
    sandbox.sql("UPDATE profiles SET fiat_currency='USD' WHERE id='p'");
    let summary = mcp();
    assert_eq!(summary["fiat_currency"], "USD", "{summary}");
    assert!(summary.get("indicative_tax").is_none());
}

#[test]
fn auto_uses_form_amounts_separately_from_a_limited_page_and_checks_tax_blockers() {
    let sandbox = euro_book();
    let provider = ScriptedProvider::new().unwrap();
    let mut live = start(&sandbox, &provider);
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(
                vec![
                    function_call(
                        "gains",
                        "ui_reports_capital_gains",
                        r#"{"tax_year":2025,"limit":1}"#,
                    ),
                    function_call("summary", "ui_reports_tax_summary", "{}"),
                    function_call("early", "ui_reports_tax_summary", r#"{"year":2020}"#),
                ],
                None,
            ),
            answer("Done."),
        ],
    );
    let (_, results) = run(
        &mut live,
        "tax",
        auto_book("What are the 2025 tax figures?"),
        &[],
    );
    let requests = provider.requests();
    let body = &requests.last().unwrap().body;
    let output = shared_result(body, "gains");
    let data = &output["envelope"]["data"];
    let raw = &results["gains"]["envelope"]["data"];
    assert_eq!(data["rows_shown"], 1, "{output}");
    assert_eq!(data["rows_truncated"], true);
    assert_eq!(data["totals"]["rowCount"], 4);
    assert!(!data["breakdown"].as_array().unwrap().is_empty());
    assert!(!output.to_string().contains("transactionIds") && data.get("indicativeTax").is_none());
    let form = |d: &Value| {
        d["kennzahlRows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["code"] == "174")
            .unwrap()["amountEurCents"]
            .as_i64()
            .unwrap()
    };
    assert_eq!(form(data), form(raw));
    assert!(form(data) > 0);
    let summary = shared_result(body, "summary");
    let tax = &summary["envelope"]["data"]["indicative_tax"];
    assert_eq!(tax["tax_year"], 2025, "{summary}");
    assert_eq!(tax["status"], "indicative", "{tax}");
    assert_eq!(tax["special_rate_base_eur_cents"], form(data));
    assert!(tax["estimated_tax_eur_cents"].as_i64().unwrap() > 0);
    let early = shared_result(body, "early");
    let tax = &early["envelope"]["data"]["indicative_tax"];
    assert_eq!(tax["status"], "not_applicable");
    assert!(tax["rate"].is_null() && tax["estimated_tax_eur_cents"].is_null());
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
    sandbox.sql("UPDATE transactions SET fiat_rate=NULL,fiat_rate_exact=NULL,fiat_value=NULL,fiat_value_exact=NULL,pricing_quality='missing' WHERE id='tx-6'");
    assert_eq!(sandbox.machine(&["journals", "process"]).code, 0);
    let mut live = Live::start(&sandbox);
    provider.queue(
        "POST",
        "responses",
        vec![
            call("blocked", "ui_reports_tax_summary", r#"{"year":2025}"#),
            answer("Done."),
        ],
    );
    run(&mut live, "blocked", auto_book("What is my tax?"), &[]);
    let blocked = shared_result(&provider.requests().last().unwrap().body, "blocked");
    let tax = &blocked["envelope"]["data"]["indicative_tax"];
    assert_eq!(tax["status"], "withheld", "{blocked}");
    assert!(!tax["withheld_by"].as_array().unwrap().is_empty());
    assert!(tax["estimated_tax_eur_cents"].is_null());
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn declined_rows_stay_private_across_tools_and_unsent_batches() {
    let (sandbox, provider, big, _) = fixture();
    let mut live = start(&sandbox, &provider);
    for (index, reversed) in [false, true].into_iter().enumerate() {
        let mut batch = vec![
            function_call("coverage", "ui_rates_coverage", "{}"),
            function_call(
                "evidence",
                "ui_transactions_review_context",
                &json!({"transaction":big,"include_graph":true}).to_string(),
            ),
            function_call("rows", "ui_transactions_list", "{}"),
        ];
        if reversed {
            batch.reverse();
        }
        provider.queue(
            "POST",
            "responses",
            vec![
                responses(batch, None),
                responses(
                    vec![
                        function_call("later", "ui_rates_coverage", "{}"),
                        function_call("rank", "ui_transactions_extremes", RANK),
                        function_call("pairs", "ui_reports_summary", "{}"),
                        function_call("tax", "ui_reports_capital_gains", r#"{"tax_year":2025}"#),
                        function_call("count", "ui_transactions_list", r#"{"view":"count"}"#),
                    ],
                    None,
                ),
                call(
                    "edit",
                    "ui_transactions_metadata_update",
                    &json!({"transaction":big,"note":"rejected-edit"}).to_string(),
                ),
                answer("Done."),
            ],
        );
        let (cards, results) = run(
            &mut live,
            &format!("refusal-{index}"),
            auto_book("Review this transaction."),
            &["deny"],
        );
        assert_eq!(
            cards[0]["arguments_preview"]["source"],
            "ui.transactions.review_context"
        );
        let requests = provider.requests();
        let body = &requests.last().unwrap().body;
        for id in [
            "coverage", "evidence", "rows", "later", "rank", "pairs", "tax",
        ] {
            let sent = shared_result(body, id);
            assert_eq!(sent["sharing_declined"], true, "{id}: {sent}");
            assert!(!sent.to_string().contains(&big));
        }
        assert_eq!(shared_result(body, "count")["summary"]["total"], 3);
        assert_eq!(results["edit"]["reason"], "user_denied");
    }
    assert!(sandbox
        .query_strings("SELECT id FROM transactions WHERE note='rejected-edit'")
        .is_empty());
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn searching_private_text_shares_only_a_count_or_the_approved_financial_matches() {
    let (sandbox, provider, big, _) = fixture();
    sandbox.sql(&format!("UPDATE transactions SET note='canary-hardware',description='canary-hardware',counterparty='canary-hardware' WHERE id='{big}'"));
    let mut live = start(&sandbox, &provider);
    for (field, view) in [
        ("note", "summary"),
        ("description", "observations"),
        ("counterparty", "observations"),
        ("any", "observations"),
    ] {
        let args = json!({"display_locally":false,"query":"hardware","query_field":field,"view":view,"sort":"amount","limit":1});
        provider.queue(
            "POST",
            "responses",
            vec![
                call(
                    "count",
                    "ui_transactions_search",
                    &json!({"query":"hardware","query_field":field,"view":"count"}).to_string(),
                ),
                call("details", "ui_transactions_search", &args.to_string()),
                answer("Done."),
            ],
        );
        let (cards, _) = run(
            &mut live,
            field,
            request("Find hardware.", "private"),
            &["allow_once"],
        );
        assert_eq!(
            cards[0]["arguments_preview"]["source"],
            "ui.transactions.search"
        );
        assert_eq!(
            cards[0]["arguments_preview"]["searches"],
            json!([{"query":"hardware","query_field":field}])
        );
        let requests = provider.requests();
        let body = &requests.last().unwrap().body;
        let count = shared_result(body, "count");
        assert_eq!(count["summary"]["total"], 1);
        assert!(!count.to_string().contains(&big));
        let sent = shared_result(body, "details");
        assert_eq!(
            sent,
            serde_json::from_str::<Value>(
                cards[0]["arguments_preview"]["output"].as_str().unwrap()
            )
            .unwrap()
        );
        assert!(!sent.to_string().contains("hardware"));
        assert!(sent.to_string().contains("0.02117324"), "{sent}");
    }
    // Both terms select the same transaction. The card must identify
    // both associations, and a third term needs its own decision.
    let search = |id, term| {
        function_call(
            id,
            "ui_transactions_search",
            &json!({"query":term,"query_field":"note","view":"observations"}).to_string(),
        )
    };
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(
                vec![search("first", "hardware"), search("second", "hard")],
                None,
            ),
            responses(vec![search("repeat", "hard")], None),
            responses(vec![search("another", "ware")], None),
            answer("Done."),
        ],
    );
    let (cards, _) = run(
        &mut live,
        "batch",
        request("Find hardware.", "private"),
        &["allow_once", "deny"],
    );
    assert_eq!(
        cards[0]["arguments_preview"]["source"],
        "ui.transactions.batch"
    );
    assert_eq!(
        cards[0]["arguments_preview"]["searches"],
        json!([{"query":"hardware","query_field":"note"},{"query":"hard","query_field":"note"}])
    );
    assert_eq!(
        cards[1]["arguments_preview"]["searches"][0]["query"],
        "ware"
    );
    let requests = provider.requests();
    let body = &requests.last().unwrap().body;
    for id in ["first", "second", "repeat"] {
        let output = shared_result(body, id).to_string();
        assert!(
            output.contains(&big) && !output.contains("hardware"),
            "{id}: {output}"
        );
    }
    assert_eq!(shared_result(body, "another")["sharing_declined"], true);
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn financial_search_shows_the_exact_priced_matches_and_keeps_private_results_minimal() {
    let sandbox = euro_book();
    let provider = ScriptedProvider::new().unwrap();
    let mut live = start(&sandbox, &provider);
    let prompt = "Find payments with euro in the note.";
    for (id, args) in [
        ("auto", auto_book(prompt)),
        ("private", request(prompt, "private")),
    ] {
        provider.queue(
            "POST",
            "responses",
            vec![
                call("matches", "ui_transactions_search",
                    r#"{"query":"euro","query_field":"note","view":"observations","limit":2,"sort":"amount","order":"desc"}"#),
                answer("Found matching entries."),
            ],
        );
        let decisions = if id == "auto" {
            &[][..]
        } else {
            &["allow_once"][..]
        };
        let (cards, _) = run(&mut live, id, args, decisions);
        let sent = shared_result(&provider.requests().last().unwrap().body, "matches");
        if id == "private" {
            let preview = &cards[0]["arguments_preview"];
            assert_eq!(
                preview["searches"],
                json!([{"query":"euro","query_field":"note"}])
            );
            assert_eq!(
                sent,
                serde_json::from_str::<Value>(preview["output"].as_str().unwrap()).unwrap()
            );
        }
        assert!(!sent.to_string().contains("private-euro-note"));
        assert_eq!(sent["total"], 6);
        assert_eq!(sent["hasMore"], true);
        assert!(sent["nextCursor"].as_str().unwrap().starts_with("page-"));
        let rows = sent["observations"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        for (row, value) in rows.iter().zip([5000., 7500.]) {
            if id == "auto" {
                assert_eq!(row["fiatCurrency"], "EUR");
                assert_eq!(row["fiatValue"], value);
                assert_eq!(row["pricingQuality"], "exact");
            } else {
                assert!(row.get("fiatValue").is_none());
                assert!(row.get("pricingQuality").is_none());
            }
        }
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn export_consent_never_carries_over_to_a_different_artifact() {
    let (sandbox, provider, big, _) = fixture();
    let mut live = start(&sandbox, &provider);
    for mode in ["auto", "approval"] {
        for succeeds in [false, true] {
            let first = if succeeds {
                json!({"report":"full","format":"xlsx","wallet":"canary-wallet","verify":true,"draft":true})
            } else {
                json!({"report":"transaction_confirmation","format":"pdf","transaction":big,"language":"en"})
            };
            provider.queue(
                "POST",
                "responses",
                vec![
                    call("first", "ui_reports_export", &first.to_string()),
                    call(
                        "package",
                        "ui_reports_export",
                        &json!({"report":"audit_package","format":"package","transaction":big})
                            .to_string(),
                    ),
                    call(
                        "funds",
                        "ui_source_funds_export",
                        r#"{"case":"c1","format":"pdf"}"#,
                    ),
                    answer("Done."),
                ],
            );
            let mut args = auto_book("Save the report.");
            args["permission_mode"] = json!(mode);
            if mode == "approval" {
                args["sharing"] = json!("private");
            }
            // Even an old client sending a session grant gets a one-shot approval.
            let (cards, results) = run(
                &mut live,
                &format!("exports-{mode}-{succeeds}"),
                args,
                &["allow_session", "deny", "deny"],
            );
            assert_eq!(results["first"]["ok"], succeeds, "{results:?}");
            if succeeds {
                assert!(cards[0]["summary"]
                    .as_str()
                    .unwrap()
                    .contains("all wallets"));
            } else {
                assert_eq!(
                    results["first"]["reason"],
                    "transaction_confirmation_unavailable"
                );
            }
            assert_eq!(cards[0]["requires_confirmation"], true);
            assert_eq!(cards[1]["requires_confirmation"], true);
            assert_eq!(cards[2]["name"], "ui.source_funds.export");
            assert_eq!(cards[2]["requires_confirmation"], true);
            for id in ["package", "funds"] {
                assert_eq!(results[id]["reason"], "user_denied");
            }
        }
    }
    provider.queue(
        "POST",
        "responses",
        vec![
            call(
                "sheet",
                "ui_reports_export",
                r#"{"report":"full","format":"xlsx","wallet":"canary-wallet","draft":true}"#,
            ),
            call(
                "csv",
                "ui_reports_export",
                r#"{"report":"capital_gains","format":"csv","draft":true}"#,
            ),
            answer("Done."),
        ],
    );
    let (_, results) = run(&mut live, "ordinary-save", auto_book("Save my draft."), &[]);
    assert_eq!(results["sheet"]["ok"], true, "{results:?}");
    assert_eq!(results["csv"]["reason"], "validation");
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn last_model_round_displays_the_calculation_locally() {
    let (sandbox, provider, _, _) = fixture();
    let mut live = start(&sandbox, &provider);
    let job = json!({"input":"none","body":"return 21 * 2;"});
    provider.queue(
        "POST",
        "responses",
        vec![call("calc", "execute_javascript", &job.to_string())],
    );
    let mut args = auto_book("Calculate 21 times 2.");
    args["tool_loop_max_iterations"] = json!(1);
    live.write(&json!({"request_id":"last","kind":"ai.chat","args":args}));
    loop {
        let item: Value = serde_json::from_str(&live.read()).unwrap();
        match item["kind"].as_str().unwrap() {
            "error" | "ai.chat.tool_consent_required" => panic!("{item}"),
            "ai.chat" => {
                assert_eq!(item["data"]["finish_reason"], "stop", "{item}");
                assert_eq!(
                    item["data"]["provenance"]["local_results"][0]["calculation"], "42",
                    "{item}"
                );
                break;
            }
            _ => {}
        }
    }
    assert_eq!(provider.requests().len(), 1);
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn auto_calculation_returns_exact_totals_and_continues_without_a_second_send() {
    let (sandbox, provider, big, small) = fixture();
    let mut live = start(&sandbox, &provider);
    let job = json!({
        "input":"book_reads",
        "reads":[
            {"name":"ui_transactions_list","arguments":{"view":"count","direction":"outbound"}},
            {"name":"ui_transactions_list","arguments":{"view":"summary","direction":"outbound","asset":"BTC"}}
        ],
        "body":"return [reads[0].total, BigInt(reads[1].groups[0].walletDeltaMsat)/1000n]"
    });
    provider.queue(
        "POST",
        "responses",
        vec![
            call("calc", "execute_javascript", &job.to_string()),
            answer("Checked."),
        ],
    );
    run(
        &mut live,
        "compute",
        auto_book("Calculate net withdrawals."),
        &[],
    );
    let requests = provider.requests();
    assert_eq!(requests.len(), 2);
    let output = shared_result(&requests[1].body, "calc");
    assert_eq!(output["result"], r#"["2","-2327325"]"#, "{output}");
    let wire = String::from_utf8_lossy(&requests[1].body);
    for marker in [big.as_str(), small.as_str(), "canary-"] {
        assert!(!wire.contains(marker));
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn private_calculation_combines_book_reads_after_the_last_provider_request() {
    let (sandbox, provider, big, small) = fixture();
    let mut live = start(&sandbox, &provider);
    let job = json!({
        "input":"book_reads",
        "reads":[
            {"name":"ui_wallets_list","arguments":{}},
            {"name":"ui_transactions_list","arguments":{"view":"count","direction":"outbound"}},
            {"name":"ui_transactions_list","arguments":{"view":"summary","direction":"outbound","asset":"BTC"}}
        ],
        "body":"const g=reads[2].groups[0]; return [reads[0].wallets.length, reads[1].total, g.principal, BigInt(g.principalMsat)/1000n, g.walletDeltaMsat, g.feeMsat, g.excluded]"
    });
    provider.queue(
        "POST",
        "responses",
        vec![call("calc", "execute_javascript", &job.to_string())],
    );
    let args = request(
        "Calculate locally using wallet and transaction totals.",
        "private",
    );
    live.write(&json!({"request_id":"compute","kind":"ai.chat","args":args}));
    let mut receipts = 0;
    loop {
        let record: Value = serde_json::from_str(&live.read()).unwrap();
        let data = &record["data"];
        match record["kind"].as_str().unwrap() {
            "error" | "ai.chat.tool_consent_required" => panic!("{record}"),
            "ai.chat.tool_result" => {
                assert_eq!(data["ok"], true);
                assert!(data.get("envelope").is_none());
                receipts += 1;
            }
            "ai.chat" => {
                let result = &data["provenance"]["local_results"][0]["calculation"];
                assert_eq!(
                    result,
                    r#"[1,"2","0.02327325","2327325","-2327325000","0","0"]"#
                );
                break;
            }
            _ => {}
        }
    }
    assert_eq!(receipts, 4); // Three reads and one calculation.
    let requests = provider.requests();
    assert_eq!(requests.len(), 1);
    let wire = String::from_utf8_lossy(&requests[0].body);
    for marker in [
        big.as_str(),
        small.as_str(),
        "canary-",
        "0.02327325",
        "2327325",
    ] {
        assert!(!wire.contains(marker));
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

fn cancel_at_deposit_preview(live: &mut Live, args: Value) {
    live.write(&json!({"request_id":"pending","kind":"ai.chat","args":args}));
    let (mut preview, mut stopped, mut done) = (false, false, false);
    while !stopped || !done {
        let row: Value = serde_json::from_str(&live.read()).unwrap();
        match row["kind"].as_str().unwrap() {
            "ai.chat.tool_consent_required" => {
                assert!(!preview);
                assert_eq!(row["data"]["name"], "ai.share_result");
                assert!(row["data"]["arguments_preview"]
                    .to_string()
                    .contains("0.12014783"));
                preview = true;
                live.write(&json!({"request_id":"stop","kind":"ai.chat.cancel","args":{"target_request_id":"pending"}}));
            }
            "ai.chat.cancel" => {
                assert_eq!(row["data"]["cancelled"], true);
                stopped = true;
            }
            "ai.chat" => {
                assert_eq!(row["data"]["finish_reason"], "cancelled");
                done = true;
            }
            "error" => panic!("{row}"),
            _ => {}
        }
    }
    assert!(preview);
}

/// A saved answer has two audiences. Reopen it through the real CLI so
/// the test cannot accidentally filter the history on the caller's behalf.
#[test]
fn local_results_stay_out_of_reopened_chats_across_cancellation_retry_and_provider_switch() {
    use crate::cli_proxy::{chat_stream, chunk, models};
    let (sandbox, first, big, small) = fixture();
    let second = ScriptedProvider::new().unwrap();
    let mut live = Live::start(&sandbox);
    let mut capture = Transcript::new("unused");
    let mut setup = |kind: &str, args: Value| {
        let reply = live.send(&mut capture, &sandbox, json!({"kind":kind,"args":args}));
        assert_eq!(reply["kind"], kind, "{reply}");
    };
    setup("ui.chat.history.configure", json!({"history":"on"}));
    setup(
        "ai.providers.create",
        json!({"name":"broker","kind":"remote","base_url":"claude-cli://default","acknowledged":true}),
    );
    for (name, proxy) in [("first", &first), ("second", &second)] {
        proxy.queue("GET", "models", vec![models()]);
        setup(
            "ai.providers.create",
            json!({"name":name,"kind":"cli_proxy",
            "base_url":proxy.base_url(),"acknowledged":true}),
        );
        setup("ai.list_models", json!({"provider":name}));
    }

    let job = json!({"input":"book_reads","reads":[
        {"name":"ui_wallets_list","arguments":{}},
        {"name":"ui_transactions_list","arguments":{"view":"summary","asset":"BTC","direction":"outbound"}}
    ],"body":"return reads[0].wallets[0].label + ' / ' + reads[1].groups[0].principalMsat"});
    first.queue(
        "POST",
        "responses",
        vec![
            call("calc", "execute_javascript", &job.to_string()),
            call(
                "share",
                "ui_transactions_list",
                r#"{"display_locally":false,"view":"summary","asset":"BTC","direction":"inbound"}"#,
            ),
            answer("Ordinary text for the next turn."),
        ],
    );
    let prompt = "Calculate withdrawals locally.";
    let mut args = request(prompt, "private");
    args["provider"] = json!("first");
    args["model"] = json!("gpt-6.1-sol");
    args["persist"] = json!(true);
    live.write(&json!({"request_id":"calc","kind":"ai.chat","args":args}));
    let saved = loop {
        let row: Value = serde_json::from_str(&live.read()).unwrap();
        match row["kind"].as_str().unwrap() {
            "ai.chat" => break row["data"].clone(),
            "error" | "ai.chat.tool_consent_required" => panic!("{row}"),
            _ => {}
        }
    };
    let id = saved["session_id"].as_str().unwrap();
    let local = "canary-wallet / 2327325000";
    assert_eq!(
        saved["provenance"]["local_results"][0]["calculation"],
        local
    );
    let history = live.send(
        &mut capture,
        &sandbox,
        json!({"kind":"ui.chat.sessions.get","args":{"session_id":id}}),
    );
    assert_eq!(
        history["data"]["messages"][1]["provenance"]["local_results"][0]["calculation"],
        local
    );

    // Cancel with an actual disclosure preview pending. The next question
    // must not flush that result to the old provider or the new one.
    args["session_id"] = json!(id);
    args["messages"] = json!([{"role":"user","content":prompt},{"role":"assistant","content":""},
        {"role":"user","content":"Check deposits."}]);
    cancel_at_deposit_preview(&mut live, args);
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();

    let resume = |provider, model, question| {
        sandbox.machine(&[
            "chat",
            "--session",
            id,
            "--provider",
            provider,
            "--model",
            model,
            question,
        ])
    };
    let follow = resume("first", "gpt-6.1-sol", "Continue without sharing.");
    assert_eq!(follow.code, 0, "{}", follow.text());
    second.queue(
        "POST",
        "chat/completions",
        vec![
            Reply::json(401, r#"{"error":{"message":"sign in"}}"#),
            chat_stream(&[
                chunk(json!({"role":"assistant","content":"Retried."}), None),
                chunk(json!({}), Some("stop")),
            ]),
        ],
    );
    let retry = || resume("second", "claude-sonnet-5-5", "Recall the previous reply.");
    let failed = retry();
    assert_ne!(failed.code, 0);
    assert_eq!(failed.json()["error"]["code"], "ai_auth_failed");
    let retried = retry();
    assert_eq!(retried.code, 0, "{}", retried.text());

    // This fixture admits only the fake broker installed by book(). Inspect
    // its input too, since a CLI handoff does not go through the HTTP client.
    let broker = resume("broker", "opus", "Now use the CLI.");
    assert_eq!(broker.code, 0, "{}", broker.text());
    let bridge = std::fs::read_to_string(sandbox.path("broker/fake_broker.sh.log")).unwrap();
    assert!(bridge.contains("Now use the CLI.") && bridge.contains("Retried."));
    let markers = [
        &big[..],
        &small,
        "canary-",
        "2327325",
        "0.02327325",
        "0.12014783",
        "12014783000",
        "0.02117324",
        "0.00210001",
        "2117324000",
        "210001000",
    ];
    for marker in markers {
        assert!(
            !bridge.contains(marker),
            "unexpected book data at CLI broker"
        );
    }

    for (provider, path, questions) in [
        (
            &first,
            "/v1/responses",
            &[prompt, "Check deposits.", "Continue without sharing."][..],
        ),
        (
            &second,
            "/v1/chat/completions",
            &["Recall the previous reply."; 2][..],
        ),
    ] {
        let requests = provider.requests();
        assert_eq!(requests.len(), 1 + questions.len());
        for (i, req) in requests.iter().enumerate() {
            let body = std::str::from_utf8(&req.body).unwrap();
            if i == 0 {
                assert_eq!(req.method, "GET");
                assert_eq!(req.path, "/v1/models");
            } else {
                assert_eq!(req.method, "POST");
                assert_eq!(req.path, path);
                assert!(body.contains(questions[i - 1]) && body.contains(prompt));
                if path == "/v1/chat/completions" {
                    assert!(body.contains("Ordinary text for the next turn."));
                }
            }
            for marker in markers {
                assert!(
                    !req.head.contains(marker) && !body.contains(marker),
                    "unexpected book data at {path} request {i}"
                );
            }
        }
    }
}

#[test]
fn auto_imports_a_clean_custom_table_without_prompting() {
    let sandbox = book();
    let provider = ScriptedProvider::new().unwrap();
    let mut live = start(&sandbox, &provider);
    let source = sandbox.path("table.csv");
    std::fs::write(
        &source,
        "MovementUTC,EntryCategory,CoinQuantity,TokenSymbol\n2025-05-01,Deposit,0.01012345,BTC\n",
    )
    .unwrap();
    let staged=live.send(&mut Transcript::new("ai_chat/custom_table"),&sandbox,json!({"kind":"internal.document_import.stage","args":{"source_file":source,"purpose":"chat_attachment"}}));
    let mut args = auto_book("Import the deposits into a new wallet Example.");
    args["attachments"] = json!([{"token":staged["data"]["document_token"],"new":true}]);
    provider.queue("POST","responses",vec![
        call("plan","ui_wallets_import_attachment_plan",r#"{"file":"file-1","new_wallet":{"label":"Example"},"column_map":{"date":"MovementUTC","type":"EntryCategory","amount":"CoinQuantity","asset":"TokenSymbol"}}"#),
        Reply::computed(|body|{
            let plan=shared_result(body,"plan");
            call("apply","ui_wallets_import_attachment_apply",&plan["summary"]["apply_with"].to_string())
        }),
        answer("Done."),
    ]);
    let (_, results) = run(&mut live, "import", args, &[]);
    assert_eq!(
        results["apply"]["envelope"]["data"]["wallet_transaction_count"], 1,
        "{results:?}"
    );
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn private_unrecognized_table_only_shares_approved_column_names() {
    let sandbox = book();
    let provider = ScriptedProvider::new().unwrap();
    let mut live = start(&sandbox, &provider);
    let source = sandbox.path("canary-exchange.csv");
    std::fs::write(&source,"MovementUTC,EntryCategory,CoinQuantity,TokenSymbol,LocalNote\n2025-05-01,Deposit,0.01012345,BTC,canary-cell\n2025-05-02,Withdrawal,0.0007,BTC,canary-extra\n").unwrap();
    let staged = live.send(
        &mut Transcript::new("ai_chat/columns"),
        &sandbox,
        json!({"kind":"internal.document_import.stage","args":{"source_file":source,"purpose":"chat_attachment"}}),
    );
    let token = staged["data"]["document_token"].as_str().unwrap();
    for (id, prompt, decisions) in [
        ("deny", "Check my file.", &["deny"][..]),
        ("summary", "Only counts. No raw data.", &[][..]),
        ("allow", "Check my file.", &["allow_once"][..]),
    ] {
        let mut args = request(prompt, "private");
        if id == "summary" {
            // Explicit private sharing limits Full access in every language.
            args["permission_mode"] = json!("full_access");
        }
        args["analyze_tables"] = json!(true);
        args["attachments"] = json!([{"token":token,"new":true,"label":"canary-label"}]);
        let before = provider.requests().len();
        let mut replies = vec![
            call("check", "ui_wallets_analyze_file", r#"{"file":"file-1"}"#),
            call(
                "again",
                "ui_wallets_analyze_file",
                r#"{"file":"file-1","sample_rows":2}"#,
            ),
        ];
        if id == "allow" {
            replies.push(call("map","ui_wallets_analyze_file",r#"{"file":"file-1","column_map":{"date":"MovementUTC","type":"EntryCategory","amount":"CoinQuantity","asset":"TokenSymbol","note":"LocalNote"}}"#));
        }
        replies.push(answer("Checked."));
        provider.queue("POST", "responses", replies);
        let (cards, results) = run(&mut live, id, args, decisions);
        if let Some(card) = cards.first() {
            assert_eq!(card["name"], "ai.share_result");
            let shown: Value =
                serde_json::from_str(card["arguments_preview"]["output"].as_str().unwrap())
                    .unwrap();
            assert_eq!(
                shown,
                json!({"ok":true,"columns":["MovementUTC","EntryCategory","CoinQuantity","TokenSymbol","LocalNote"]})
            );
        }
        if id == "allow" {
            assert_eq!(results["map"]["envelope"]["data"]["mapped"], 2);
        }
        let requests = provider.requests();
        for (i, request) in requests[before..].iter().enumerate() {
            let wire = String::from_utf8_lossy(&request.body);
            assert_eq!(wire.contains("CoinQuantity"), id == "allow" && i > 0);
            for marker in ["canary-", "0.01012345", "2025-05-02", token] {
                assert!(!wire.contains(marker), "unexpected {marker}");
            }
        }
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
    assert!(sandbox
        .query_strings("SELECT id FROM transactions")
        .is_empty());
}

#[test]
fn private_rank_is_shared_once_confirmed_once_and_verified_without_the_rest_of_the_row() {
    let (sandbox, provider, big, small) = fixture();
    enable_mcp_reads(&sandbox);
    for (name, args, key) in [
        ("transactions_extremes", RANK, "largest"),
        (
            "transactions_search",
            r#"{"query":"hardware","query_field":"description","sort":"amount","limit":1}"#,
            "txs",
        ),
        (
            "transactions_list",
            r#"{"sort":"amount","direction":"outbound","limit":1}"#,
            "txs",
        ),
    ] {
        let mcp = sandbox
            .machine(&[
                "mcp",
                "call",
                "--workspace",
                "Demo",
                "--profile",
                "Main",
                "--tool",
                name,
                "--arguments",
                args,
            ])
            .json();
        let row = &mcp["data"]["data"][key][0];
        assert_eq!(row["id"], big, "{mcp}");
        assert_eq!(row["principal"], "0.02117324");
    }
    let mut live = start(&sandbox, &provider);
    let edit = |id: &str, target: &str| {
        call(
            id,
            "ui_transactions_metadata_update",
            &json!({"transaction":target,"note":"Equipment 42"}).to_string(),
        )
    };
    provider.queue(
        "POST",
        "responses",
        vec![
            call(
                "rank",
                "ui_transactions_extremes",
                &RANK.replace('{', r#"{"display_locally":false,"#),
            ),
            call(
                "again",
                "ui_transactions_extremes",
                &RANK.replace('{', r#"{"display_locally":false,"#),
            ),
            call("more", "load_tools", r#"{"areas":["transactions"]}"#),
            call(
                "verify_id",
                "ui_transactions_resolve",
                &json!({"query":big}).to_string(),
            ),
            edit("wrong", &small),
            edit("save", &big),
            answer("Done."),
        ],
    );
    let (cards, results) = run(
        &mut live,
        "save",
        request(EDIT, "private"),
        &["allow_once", "allow_once"],
    );
    assert_eq!(results["wrong"]["reason"], "rank_required");
    assert_eq!(results["more"]["ok"], true);
    assert_eq!(
        results["verify_id"]["ok"], true,
        "{:?}",
        results["verify_id"]
    );
    assert_eq!(cards[0]["name"], "ai.share_result");
    let output: Value =
        serde_json::from_str(cards[0]["arguments_preview"]["output"].as_str().unwrap()).unwrap();
    assert_eq!(output["observation"]["principal"], "0.02117324");
    assert_eq!(output["observation"]["id"], big);
    assert!(!output.to_string().contains("canary"));
    assert_eq!(cards[1]["name"], "ui.transactions.metadata.update");
    assert_eq!(cards[1]["requires_confirmation"], true);
    let target = &cards[1]["arguments_preview"]["selected"];
    assert_eq!(target["id"], big);
    assert_eq!(target["account"], "canary-wallet");
    assert_eq!(target["tied"], false);
    assert_eq!(
        results["save"]["envelope"]["data"]["verified_fields"],
        json!(["note"])
    );
    let requests = provider.requests();
    assert!(!String::from_utf8_lossy(&requests[0].body).contains(&big));
    for req in &requests {
        let body = String::from_utf8_lossy(&req.body);
        assert!(!body.contains("canary-") && !body.contains("0.12014783"));
    }
    let last = String::from_utf8_lossy(&requests.last().unwrap().body);
    assert!(last.contains("verified_fields") && !last.contains("history_event_id"));
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
    assert_eq!(
        sandbox.query_strings("SELECT id FROM transactions WHERE note='Equipment 42'"),
        [big]
    );
}

#[test]
fn terminal_yes_cannot_approve_sensitive_exports() {
    let (sandbox, provider, big, _) = fixture();
    let mut live = start(&sandbox, &provider);
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
    for (mode, report) in [
        (
            "approval",
            json!({"report":"audit_package","format":"package","transaction":big}),
        ),
        (
            "auto",
            json!({"report":"full","format":"xlsx","verify":true,"draft":true}),
        ),
    ] {
        provider.queue(
            "POST",
            "responses",
            vec![
                call("export", "ui_reports_export", &report.to_string()),
                answer("Skipped."),
            ],
        );
        let out = sandbox.machine(&[
            "chat",
            "--provider",
            "tool-local",
            "--incognito",
            "--yes",
            "--allow-tool",
            "ui.reports.export",
            "--permission-mode",
            mode,
            "Save my report.",
        ]);
        assert_eq!(out.code, 0, "{}", out.text());
        let result = shared_result(&provider.requests().last().unwrap().body, "export");
        assert_eq!(result["reason"], "user_denied", "{result}");
    }
}

#[test]
fn scoped_native_agents_keep_financial_reads_for_short_followups() {
    let sandbox = book();
    let mut live = Live::start(&sandbox);
    let mut transcript = Transcript::new("unused");
    let created = live.send(
        &mut transcript,
        &sandbox,
        json!({"kind":"ai.providers.create","args":{
            "name":"native","kind":"remote","base_url":"claude-cli://default","acknowledged":true,
            "agent_access":"restricted"
        }}),
    );
    assert_eq!(created["kind"], "ai.providers.create", "{created}");
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
    for question in ["wallets?", "top 5 movements", "in euro?", "円では？"] {
        let result = sandbox.machine(&[
            "chat",
            "--provider",
            "native",
            "--model",
            "opus",
            "--permission-mode",
            "auto",
            "--tool-profile",
            "scoped",
            "--incognito",
            question,
        ]);
        assert_eq!(result.code, 0, "{}", result.text());
        let bridge = std::fs::read_to_string(sandbox.path("broker/fake_broker.sh.log")).unwrap();
        let chat = bridge
            .lines()
            .rev()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .find(|line| line["command"] == "chat")
            .unwrap();
        let names = chat["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect::<Vec<_>>();
        for expected in [
            "ui_wallets_list",
            "ui_wallets_groups_list",
            "ui_transactions_list",
            "ui_transactions_extremes",
            "ui_transactions_resolve",
            "ui_rates_summary",
        ] {
            assert_eq!(
                names.iter().filter(|n| **n == expected).count(),
                1,
                "{question} {names:?}"
            );
        }
        for absent in [
            "load_tools",
            "ui_wallets_addresses",
            "ui_wallets_signers",
            "ui_transactions_signatures",
        ] {
            assert!(!names.contains(&absent), "{question} {names:?}");
        }
    }
}

#[test]
fn offline_chat_accepts_local_inference_but_refuses_a_cached_cloud_route_at_the_same_url() {
    let (sandbox, provider, _, _) = fixture();
    let mut live = start(&sandbox, &provider);
    let mut log = Transcript::new("ai_chat/offline");
    let enabled = live.send(
        &mut log,
        &sandbox,
        json!({"kind":"ui.network.offline.set","args":{"enabled":true}}),
    );
    assert_ne!(enabled["kind"], "error", "{enabled}");
    provider.queue("POST", "responses", vec![answer("Local answer.")]);
    for mode in ["approval", "auto", "full_access"] {
        let mut args = request("Is this local?", "private");
        args["permission_mode"] = json!(mode);
        args["expected_provider"] = json!({"name":"tool-local","kind":"local",
            "base_url":provider.base_url(),"model_remote":true});
        live.write(&json!({"request_id":mode,"kind":"ai.chat","args":args}));
        loop {
            let record: Value = serde_json::from_str(&live.read()).unwrap();
            match record["kind"].as_str().unwrap() {
                "error" => {
                    assert!(
                        record.to_string().to_lowercase().contains("offline"),
                        "{record}"
                    );
                    break;
                }
                "ai.chat" | "ai.chat.tool_consent_required" => panic!("{record}"),
                _ => {}
            }
        }
        assert!(provider.requests().is_empty());
    }
    run(&mut live, "local", request("Local check", "private"), &[]);
    assert_eq!(provider.requests().len(), 1);
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn privacy_receipt_uses_the_resolved_model_route() {
    let sandbox = book();
    let provider = ScriptedProvider::new().unwrap();
    let mut live = start(&sandbox, &provider);
    for (i, (model, sharing, cached_remote, remote)) in [
        ("test-model", "full", false, false),
        ("qwen3:cloud", "full", false, true),
        ("vision-cloud:latest", "full", false, true),
        ("untagged", "book", false, true),
        ("untagged", "private", true, true),
        ("test-model", "private", false, false),
    ]
    .into_iter()
    .enumerate()
    {
        let mut args = request("hello", sharing);
        args["permission_mode"] = json!("auto");
        args["model"] = json!(model);
        if cached_remote {
            args["expected_provider"] = json!({"name":"tool-local","kind":"local",
                "base_url":provider.base_url(),"model_remote":true});
        }
        provider.queue("POST", "responses", vec![answer("Hi.")]);
        live.write(&json!({"request_id":format!("receipts-{i}"),"kind":"ai.chat","args":args}));
        loop {
            let record: Value = serde_json::from_str(&live.read()).unwrap();
            match record["kind"].as_str().unwrap() {
                "error" | "ai.chat.tool_consent_required" => panic!("{record}"),
                "ai.chat" => {
                    let receipt = &record["data"]["provenance"]["privacy_receipt"];
                    assert_eq!(receipt["remote_provider"], remote, "{model} {receipt}");
                    assert_eq!(receipt["provider_kind"], "local");
                    break;
                }
                _ => {}
            }
        }
        let requests = provider.requests();
        let body = String::from_utf8_lossy(&requests.last().unwrap().body);
        assert_eq!(
            body.contains("answering through an external provider"),
            remote
        );
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn terminal_yes_is_not_full_access_for_a_ranked_edit() {
    for mode in ["auto", "full_access"] {
        let (sandbox, provider, big, _) = fixture();
        let mut live = start(&sandbox, &provider);
        live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
        live.finish();
        provider.queue(
            "POST",
            "responses",
            vec![
                call("rank", "ui_transactions_extremes", RANK),
                call(
                    "save",
                    "ui_transactions_metadata_update",
                    &json!({"transaction":big,"note":"Equipment 42"}).to_string(),
                ),
                answer("Skipped."),
            ],
        );
        let result = sandbox.machine(&[
            "chat",
            "--provider",
            "tool-local",
            "--incognito",
            "--yes",
            "--permission-mode",
            mode,
            "--allow-tool",
            "ui.transactions.metadata.update",
            EDIT,
        ]);
        assert_eq!(result.code, 0, "{}", result.text());
        let requests = provider.requests();
        assert_eq!(requests.len(), 3);
        assert_eq!(
            String::from_utf8_lossy(&requests[2].body).contains("user_denied"),
            mode == "auto"
        );
        let rows = sandbox.query_strings("SELECT id FROM transactions WHERE note='Equipment 42'");
        if mode == "full_access" {
            assert_eq!(rows, [big]);
        } else {
            assert!(rows.is_empty());
        }
    }
}

#[test]
fn a_model_cannot_make_a_small_payment_largest_by_searching_for_its_id() {
    let (sandbox, provider, _, small) = fixture();
    let mut live = start(&sandbox, &provider);
    provider.queue("POST","responses",vec![
        call("picked","ui_transactions_search",&json!({"query":small,"query_field":"any","direction":"outbound","asset":"BTC","sort":"amount","limit":1}).to_string()),
        call("edit","ui_transactions_metadata_update",&json!({"transaction":small,"note":"Equipment 42"}).to_string()),
        answer("Stopped."),
    ]);
    let (_, results) = run(&mut live, "pick", request(EDIT, "full"), &[]);
    assert_eq!(results["picked"]["envelope"]["data"]["txs"][0]["id"], small);
    assert_eq!(results["edit"]["reason"], "rank_required");
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
    assert!(sandbox
        .query_strings("SELECT id FROM transactions WHERE note='Equipment 42'")
        .is_empty());
}

#[test]
fn a_tie_or_decline_stops_unattended_ranked_edits() {
    let (sandbox, provider, big, _) = fixture();
    let mut live = start(&sandbox, &provider);
    let update = json!({"transaction":big,"note":"Equipment 42"}).to_string();
    let attempt = || {
        vec![
            call("rank", "ui_transactions_extremes", RANK),
            call("edit", "ui_transactions_metadata_update", &update),
            call("retry", "ui_transactions_metadata_update", &update),
            answer("Done."),
        ]
    };
    provider.queue("POST", "responses", attempt());
    let mut args = request(EDIT, "full");
    args["permission_mode"] = json!("auto");
    let (cards, results) = run(&mut live, "denied", args, &["deny"]);
    assert_eq!(cards[0]["name"], "ui.transactions.metadata.update");
    for id in ["edit", "retry"] {
        assert_eq!(results[id]["reason"], "user_denied");
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
    sandbox.sql("UPDATE transactions SET amount=2117324000 WHERE direction='outbound'");
    let mut live = Live::start(&sandbox);
    provider.queue("POST", "responses", attempt());
    let (_, results) = run(&mut live, "tie", request(EDIT, "full"), &[]);
    for id in ["edit", "retry"] {
        assert_eq!(results[id]["reason"], "ambiguous_rank");
    }
    let ranked = &results["rank"]["envelope"]["data"];
    assert_eq!(ranked["largest"].as_array().unwrap().len(), 1);
    assert_eq!(ranked["filters"]["limit"], 1);
    assert_eq!(ranked["tied_choices"].as_array().unwrap().len(), 2);
    assert_eq!(ranked["more_tied"], false);
    // A model may request two rows specifically to look for ties. A
    // narrower retry cannot resolve that tie on the user's behalf.
    provider.queue("POST","responses",vec![
        call("two","ui_transactions_extremes",&RANK.replace("\"limit\":1","\"limit\":2")),
        call("narrow","ui_transactions_extremes",r#"{"direction":"outbound","which":"largest","limit":1,"since":"2025-04-01T00:00:00Z"}"#),
        call("edit","ui_transactions_metadata_update",&update),
        answer("Tied."),
    ]);
    let (_, results) = run(
        &mut live,
        "multi",
        request("修改最大一笔提款的备注。", "full"),
        &[],
    );
    assert_eq!(results["two"]["ok"], true);
    assert_eq!(results["narrow"]["ok"], true);
    assert_eq!(results["edit"]["reason"], "ambiguous_rank");
    let before = provider.requests().len();
    let mut shared = attempt();
    shared[0] = call(
        "rank",
        "ui_transactions_extremes",
        &RANK.replace('{', r#"{"display_locally":false,"#),
    );
    provider.queue("POST", "responses", shared);
    let (cards, results) = run(
        &mut live,
        "private-tie",
        request(EDIT, "private"),
        &["allow_once"],
    );
    assert_eq!(cards[0]["name"], "ai.share_result");
    let preview = cards[0]["arguments_preview"]["output"].as_str().unwrap();
    assert!(preview.contains("2025-02-02") && preview.contains("2025-04-04"));
    assert!(!preview.contains("canary") && !preview.contains("2025-01-03"));
    for req in &provider.requests()[before..] {
        let body = String::from_utf8_lossy(&req.body);
        assert!(!body.contains("canary-") && !body.contains("0.12014783"));
    }
    assert_eq!(results["edit"]["reason"], "ambiguous_rank");
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
    assert!(sandbox
        .query_strings("SELECT id FROM transactions WHERE note='Equipment 42'")
        .is_empty());
}

#[test]
fn separate_date_lookups_do_not_bind_a_batch_edit_to_the_last_row() {
    let (sandbox, provider, big, small) = fixture();
    let mut live = start(&sandbox, &provider);
    let lookup = |id: &str, day: &str| {
        function_call(id,"ui_transactions_list",
        &json!({"view":"observations","direction":"outbound","since":format!("{day}T00:00:00Z"),"until":format!("{day}T23:59:59Z")}).to_string())
    };
    let edit = |call_id: &str, id: &str| {
        function_call(
            call_id,
            "ui_transactions_metadata_update",
            &json!({"transaction":id,"note":"Project Pine"}).to_string(),
        )
    };
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(
                vec![
                    lookup("first", "2025-02-02"),
                    lookup("second", "2025-04-04"),
                ],
                None,
            ),
            responses(vec![edit("write1", &big), edit("write2", &small)], None),
            answer("Done."),
        ],
    );
    let (cards, results) = run(
        &mut live,
        "dates",
        request(
            "Set Project Pine on my February 2 and April 4 withdrawals. Do not edit other rows.",
            "private",
        ),
        &["allow_once"],
    );
    assert_eq!(cards[0]["name"], "ai.share_result");
    for id in ["write1", "write2"] {
        assert_eq!(results[id]["ok"], true);
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
    assert_eq!(
        sandbox
            .query_strings("SELECT id FROM transactions WHERE note='Project Pine'")
            .len(),
        2
    );
}

#[test]
fn a_date_selection_is_bound_to_the_actual_lookup_in_any_language() {
    let (sandbox, provider, big, small) = fixture();
    sandbox.sql("UPDATE transactions SET amount=2117324000 WHERE direction='outbound'");
    let mut live = start(&sandbox, &provider);
    let pick = |id: &str, day: &str| {
        call(
            id,
            "ui_transactions_extremes",
            &json!({
                "which":"largest","limit":1,"display_locally":false,"asset":"BTC","direction":"outbound","kind":"withdrawal",
                "since":format!("{day}T00:00:00Z"),"until":format!("{day}T23:59:59Z")
            })
            .to_string(),
        )
    };
    let edit = |call_id: &str, tx: &str| {
        call(
            call_id,
            "ui_transactions_metadata_update",
            &json!({"transaction":tx,"note":"Equipment 42"}).to_string(),
        )
    };
    let mut args = request("Choose the one on April 4.", "private");
    args["messages"] = json!([
        {"role":"user","content":EDIT},
        {"role":"assistant","content":"The two largest withdrawals tie. Which should I edit?"},
        {"role":"user","content":"Je choisis le 4 avril. Note Equipment 42."}
    ]);
    provider.queue(
        "POST",
        "responses",
        vec![
            pick("right_date", "2025-04-04"),
            edit("wrong", &big),
            edit("save", &small),
            answer("Done."),
        ],
    );
    let (cards, results) = run(&mut live, "pick", args, &["allow_once"; 2]);
    assert_eq!(results["wrong"]["reason"], "rank_required");
    assert_eq!(results["save"]["ok"], true);
    assert_eq!(cards[1]["name"], "ui.transactions.metadata.update");
    assert_eq!(
        cards[1]["arguments_preview"]["selected"]["chosenByDate"],
        true
    );
    assert_eq!(cards[1]["arguments_preview"]["selected"]["id"], small);
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
    assert_eq!(
        sandbox.query_strings("SELECT id FROM transactions WHERE note='Equipment 42'"),
        [small]
    );
}

#[test]
fn a_count_is_never_promoted_to_totals_and_an_explicit_summary_respects_sharing() {
    let (sandbox, provider, big, small) = fixture();
    let mut live = start(&sandbox, &provider);
    for (id, mode, decisions, shared) in [
        ("allow", "auto", &["allow_once"][..], true),
        ("reject", "approval", &["deny"][..], false),
        ("full", "full_access", &[][..], true),
        ("narrow", "full_access", &[][..], false),
    ] {
        let before = provider.requests().len();
        let totals = |id| {
            call(
                id,
                "ui_transactions_list",
                if mode == "auto" {
                    r#"{"display_locally":false,"view":"summary","direction":"outbound","asset":"BTC","limit":1}"#
                } else {
                    r#"{"view":"summary","direction":"outbound","asset":"BTC","limit":1}"#
                },
            )
        };
        provider.queue(
            "POST",
            "responses",
            vec![
                call(
                    "money",
                    "ui_transactions_list",
                    r#"{"view":"count","direction":"outbound","asset":"BTC"}"#,
                ),
                totals("repeat"),
                totals("again"),
                answer("Done."),
            ],
        );
        let mut args = request("Only aggregate totals may be shared. No individual transactions or names. How many BTC withdrawals and what total principal?", "full");
        args["permission_mode"] = json!(mode);
        if id == "narrow" || id == "allow" {
            args["sharing"] = json!("private");
        }
        let (cards, results) = run(&mut live, id, args, decisions);
        if let Some(card) = cards.first() {
            let preview = card["arguments_preview"]["output"].as_str().unwrap();
            assert_eq!(card["name"], "ai.share_result");
            assert!(preview.contains("0.02327325") && !preview.contains("canary"));
        }
        assert_eq!(results["money"]["envelope"]["data"]["total"], 2);
        for (i, req) in provider.requests()[before..].iter().enumerate() {
            let wire = String::from_utf8_lossy(&req.body);
            assert_eq!(wire.contains("0.02327325"), shared && i > 1);
            for marker in [
                &big[..],
                &small,
                "canary-",
                "0.02117324",
                "0.00210001",
                "0.12014783",
                "2025-02-02",
            ] {
                assert!(!wire.contains(marker), "unexpected {marker}");
            }
        }
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn cli_quarantine_counts_do_not_disclose_rows_or_reuse_stale_reasons() {
    let (sandbox, _, big, _) = fixture();
    let counts = || {
        sandbox
            .machine(&["journals", "quarantine", "groups", "--counts-only"])
            .json()
    };
    let current = counts();
    let data = &current["data"];
    assert_eq!(data["counts_current"], true, "{current}");
    assert_eq!(data["count"], 3);
    assert_eq!(
        data["by_reason"],
        json!([{"reason":"missing_spot_price","count":3}])
    );
    for private in [
        big.as_str(),
        "canary",
        "amount",
        "2025-",
        "wallet_id",
        "profile_id",
        "workspace_id",
        "by_root",
    ] {
        assert!(!current.to_string().contains(private));
    }
    sandbox.sql("UPDATE profiles SET journal_input_version=journal_input_version+1");
    let stale = counts();
    assert_eq!(stale["data"]["counts_current"], false);
    assert_eq!(stale["data"]["needs_processing"], true);
    assert!(stale["data"].get("by_reason").is_none());
    assert!(stale["data"].get("count").is_none());
    let bad = sandbox
        .machine(&[
            "journals",
            "quarantine",
            "groups",
            "--counts-only",
            "--group-id",
            "reason:missing_spot_price",
        ])
        .json();
    assert_eq!(bad["error"]["code"], "validation");
}

#[test]
fn cli_count_and_summary_work_before_pagination_without_exposing_rows() {
    let (sandbox, _, big, small) = fixture();
    let cli = |args: &[&str]| {
        sandbox
            .machine(&[&["transactions", "list"][..], args].concat())
            .json()
    };
    let count = cli(&["--view", "count", "--kind", "withdrawal", "--limit", "1"]);
    assert_eq!(count["data"], json!({"view":"count","total":2}));
    let summary = cli(&[
        "--view",
        "summary",
        "--kind",
        "withdrawal",
        "--description",
        "CANARY",
        "--limit",
        "1",
    ]);
    assert_eq!(summary["data"]["total"], 2);
    assert_eq!(summary["data"]["groups"][0]["principal"], "0.02327325");
    for private in [
        big.as_str(),
        small.as_str(),
        "canary",
        "2025-",
        "0.02117324",
    ] {
        assert!(!summary.to_string().contains(private));
    }
    let days = cli(&["--description", "hardware", "--view", "count"]);
    assert_eq!(days["data"]["total"], 1);
    let groups = cli(&[
        "--view",
        "summary",
        "--group-by",
        "month",
        "--kind",
        "withdrawal",
    ]);
    assert_eq!(groups["data"]["groups"].as_array().unwrap().len(), 2);
    assert_eq!(
        cli(&["--view", "count", "--group-by", "wallet"])["error"]["code"],
        "validation"
    );
    assert_eq!(
        cli(&["--view", "count", "--cursor", "stale"])["error"]["code"],
        "validation"
    );
}

#[test]
fn latest_is_a_book_wide_preview_only_in_both_modes() {
    let (sandbox, provider, _, _) = fixture();
    let mut live = start(&sandbox, &provider);
    for mode in ["private", "full"] {
        provider.queue("POST","responses",vec![
            call("latest","ui_imports_rollback_plan",r#"{"batch":"latest"}"#),
            call("delete","ui_imports_rollback",&json!({"batch":"latest","expected_input_version":0,"plan_digest":"0".repeat(64)}).to_string()),
            answer("Preview only.")
        ]);
        let mut ask = request("直近のインポートを取り消すと？", mode);
        // Include the writer so the test exercises selector rejection.
        ask["tool_profile"] = json!("full");
        let (_, results) = run(&mut live, mode, ask, &[]);
        let data = &results["latest"]["envelope"]["data"];
        assert_eq!(data["transactions_to_delete"], 3);
        assert_eq!(results["delete"]["reason"], "validation");
        let requests = provider.requests();
        let body = String::from_utf8_lossy(&requests.last().unwrap().body);
        for hidden in [
            data["batch"]["id"].as_str().unwrap(),
            "canary-wallet",
            "synthetic.csv",
            data["plan_digest"].as_str().unwrap(),
        ] {
            assert!(!body.contains(hidden));
        }
        let wire: Value = serde_json::from_str(&body).unwrap();
        let output = wire["input"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["type"] == "function_call_output" && item["call_id"] == "latest")
            .unwrap();
        let receipt: Value = serde_json::from_str(output["output"].as_str().unwrap()).unwrap();
        assert_eq!(receipt["summary"]["preview_only"], true);
        assert_eq!(receipt["summary"]["transactions_to_delete"], 3);
        assert!(receipt["summary"].get("batch").is_none());
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
    assert_eq!(
        sandbox.query_strings("SELECT id FROM transactions").len(),
        3
    );
}

#[test]
fn latest_import_in_an_empty_book_does_not_invent_a_run() {
    let sandbox = book();
    let provider = ScriptedProvider::new().unwrap();
    let mut live = start(&sandbox, &provider);
    provider.queue(
        "POST",
        "responses",
        vec![
            call(
                "latest",
                "ui_imports_rollback_plan",
                r#"{"batch":"latest"}"#,
            ),
            answer("No imports."),
        ],
    );
    let (_, results) = run(
        &mut live,
        "empty",
        request("Preview latest rollback.", "private"),
        &[],
    );
    assert_eq!(
        results["latest"]["envelope"]["data"],
        json!({"found":false})
    );
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn chat_search_requires_a_field_before_a_note_can_match_a_description() {
    let (sandbox, provider, big, _) = fixture();
    sandbox.sql(&format!(
        "UPDATE transactions SET note='canary-other' WHERE id='{big}'"
    ));
    let mut live = start(&sandbox, &provider);
    for mode in ["private", "full"] {
        provider.queue("POST","responses",vec![
            responses(vec![
                function_call("missing","ui_transactions_search",r#"{"query":"canary-other","view":"count"}"#),
                function_call("specific","ui_transactions_search",r#"{"query":"canary-other","query_field":"description","view":"count"}"#),
                function_call("broad","ui_transactions_search",r#"{"query":"canary-other","query_field":"any","view":"count"}"#)
            ],None),
            answer("Done.")
        ]);
        let (_, results) = run(
            &mut live,
            mode,
            request("Search only the description.", mode),
            &[],
        );
        assert_eq!(results["missing"]["reason"], "validation");
        assert_eq!(results["specific"]["envelope"]["data"]["total"], 1);
        assert_eq!(results["broad"]["envelope"]["data"]["total"], 2);
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn newest_import_can_be_previewed_by_reference_but_never_deleted_or_replayed() {
    let (sandbox, provider, _, _) = fixture();
    let mut live = start(&sandbox, &provider);
    let mut ask = request("Inspect my latest import.", "private");
    ask["tool_profile"] = json!("full");
    provider.queue(
        "POST",
        "responses",
        vec![
            call("runs", "ui_imports_list", r#"{"limit":1}"#),
            Reply::computed(|body| {
                let request: Value = serde_json::from_slice(body).unwrap();
                let output = request["input"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|i| i["call_id"] == "runs" && i["type"] == "function_call_output")
                    .unwrap();
                let data: Value = serde_json::from_str(output["output"].as_str().unwrap()).unwrap();
                let args = &data["summary"]["preview_with"];
                assert!(args["batch"].as_str().unwrap().starts_with("preview-"));
                let mut write = args.clone();
                write["plan_digest"] = json!("0".repeat(64));
                write["expected_input_version"] = json!(0);
                responses(
                    vec![
                        function_call("preview", "ui_imports_rollback_plan", &args.to_string()),
                        function_call("forbidden", "ui_imports_rollback", &write.to_string()),
                    ],
                    None,
                )
            }),
            answer("Previewed."),
        ],
    );
    let (_, results) = run(&mut live, "inspect", ask.clone(), &[]);
    let id = results["runs"]["envelope"]["data"]["batches"][0]["id"]
        .as_str()
        .unwrap();
    assert_eq!(
        results["preview"]["envelope"]["data"]["transactions_to_delete"],
        3
    );
    assert_eq!(results["forbidden"]["reason"], "validation");
    let requests = provider.requests();
    for req in &requests {
        let body = String::from_utf8_lossy(&req.body);
        assert!(
            !body.contains(id)
                && !body.contains("synthetic.csv")
                && !body.contains("canary-wallet")
        );
    }
    let last: Value = serde_json::from_slice(&requests.last().unwrap().body).unwrap();
    let output = |id: &str| -> Value {
        let item = last["input"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["type"] == "function_call_output" && i["call_id"] == id)
            .unwrap();
        serde_json::from_str(item["output"].as_str().unwrap()).unwrap()
    };
    assert_eq!(output("preview")["summary"]["transactions_to_delete"], 3);
    assert_eq!(output("preview")["summary"]["removes_reviewed_work"], true);
    assert!(!output("preview").to_string().contains("plan_digest"));
    let replay = output("runs")["summary"]["preview_with"].to_string();
    provider.queue(
        "POST",
        "responses",
        vec![
            call("expired", "ui_imports_rollback_plan", &replay),
            answer("Expired."),
        ],
    );
    let (_, results) = run(&mut live, "again", ask, &[]);
    assert_eq!(results["expired"]["reason"], "validation");
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
    assert_eq!(
        sandbox.query_strings("SELECT id FROM transactions").len(),
        3
    );
}

#[test]
fn auto_pages_keep_the_ranked_cursor_and_the_timeline_window() {
    let (sandbox, provider, big, small) = fixture();
    let mut live = start(&sandbox, &provider);
    provider.queue(
        "POST",
        "responses",
        vec![
            call(
                "first",
                "ui_transactions_list",
                r#"{"sort":"amount","limit":1,"direction":"outbound"}"#,
            ),
            Reply::computed(|body| {
                let first = shared_result(body, "first");
                let page = &first["envelope"]["data"];
                let cursor = page["nextCursor"].as_str().unwrap();
                assert!(cursor.starts_with("page-"));
                assert_eq!(page["hasMore"], true);
                assert_eq!(page["firstTied"], false);
                call(
                    "next",
                    "ui_transactions_list",
                    &json!({"sort":"amount","limit":1,"direction":"outbound","cursor":cursor})
                        .to_string(),
                )
            }),
            answer("Done."),
        ],
    );
    run(
        &mut live,
        "ordered",
        auto_book("Show the two largest withdrawals."),
        &[],
    );
    let requests = provider.requests();
    let body = &requests.last().unwrap().body;
    for (id, tx) in [("first", &big), ("next", &small)] {
        let result = shared_result(body, id);
        let row = &result["envelope"]["data"]["txs"][0];
        assert_eq!(row["id"], *tx);
        assert_eq!(row["account"], "canary-wallet");
        assert!(row["fiatValue"].is_null());
    }

    for (scale, slot) in [("month", "2025-02"), ("day", "2025-02-02")] {
        provider.queue("POST","responses",vec![
            call("timeline","ui_transactions_list",&json!({"timeline":{"scale":scale}}).to_string()),
            Reply::computed(move |body| {
                let result = shared_result(body,"timeline");
                let timeline = &result["envelope"]["data"];
                assert_eq!(timeline["scale"],scale);
                assert_eq!(timeline["buckets"].as_array().unwrap().len(),3);
                assert_eq!(timeline["buckets"][1]["slot"],slot);
                assert_eq!(timeline["buckets"][1]["count"],1);
                assert!(timeline["snapshot"].as_str().is_some_and(|s| !s.is_empty()));
                let mut args = json!({"timeline":{"scale":scale,"snapshot":timeline["snapshot"],"slots":[slot]}});
                let cells = function_call("cells","ui_transactions_list",&args.to_string());
                args["timeline"]["wallet"] = json!("canary-wallet");
                responses(vec![cells,function_call("events","ui_transactions_list",&args.to_string())],None)
            }),
            answer("Done.")
        ]);
        run(
            &mut live,
            scale,
            auto_book("When were the transactions?"),
            &[],
        );
        let requests = provider.requests();
        let body = &requests.last().unwrap().body;
        for id in ["cells", "events"] {
            let result = shared_result(body, id);
            let page = &result["envelope"]["data"];
            assert_eq!(page[id][0]["slot"], slot, "{result}");
            assert_eq!(page[id][0]["lane"], "canary-wallet");
            assert_eq!(page["txs"][0]["id"], big);
            assert!(!result.to_string().contains("canary-hardware"));
        }
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn private_pagination_uses_a_local_cursor_for_one_tool_and_one_answer() {
    let (sandbox, provider, big, small) = fixture();
    let mut live = start(&sandbox, &provider);
    let args = json!({"view":"observations","direction":"outbound","limit":1});
    provider.queue(
        "POST",
        "responses",
        vec![
            call("first", "ui_transactions_list", &args.to_string()),
            Reply::computed(|body| {
                let input: Value = serde_json::from_slice(body).unwrap();
                let item = input["input"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|i| i["type"] == "function_call_output")
                    .unwrap();
                let page: Value = serde_json::from_str(item["output"].as_str().unwrap()).unwrap();
                let cursor = page["nextCursor"].as_str().unwrap();
                assert!(cursor.starts_with("page-") && cursor.len() < 32);
                let mut next =
                    json!({"view":"observations","direction":"outbound","limit":1,"cursor":cursor});
                let second = function_call("second", "ui_transactions_list", &next.to_string());
                next["query"] = json!("canary");
                next["query_field"] = json!("any");
                let other = function_call("other", "ui_transactions_search", &next.to_string());
                responses(vec![second, other], None)
            }),
            answer("Done."),
        ],
    );
    let ask = request("Read my withdrawals, one row at a time.", "private");
    let (cards, results) = run(
        &mut live,
        "pages",
        ask.clone(),
        &["allow_once", "allow_once"],
    );
    assert_eq!(results["first"]["envelope"]["data"]["txs"][0]["id"], small);
    assert_eq!(results["second"]["envelope"]["data"]["txs"][0]["id"], big);
    assert_eq!(results["other"]["reason"], "validation");
    let raw = results["first"]["envelope"]["data"]["nextCursor"]
        .as_str()
        .unwrap();
    assert!(raw.len() > 50);
    for req in provider.requests() {
        assert!(!String::from_utf8_lossy(&req.body).contains(raw));
    }
    let page: Value =
        serde_json::from_str(cards[0]["arguments_preview"]["output"].as_str().unwrap()).unwrap();
    let mut replay = args;
    replay["cursor"] = page["nextCursor"].clone();
    provider.queue(
        "POST",
        "responses",
        vec![
            call("expired", "ui_transactions_list", &replay.to_string()),
            answer("Done."),
        ],
    );
    let (_, results) = run(&mut live, "replay", ask, &[]);
    assert_eq!(results["expired"]["reason"], "validation");
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn report_receipt_requires_a_follow_up_model_request() {
    let (sandbox, provider, _, _) = fixture();
    let mut live = start(&sandbox, &provider);
    for (id, limit) in [("cutoff", 1), ("sent", 2)] {
        let mut replies = vec![call(
            "prices",
            "ui_report_blockers",
            r#"{"view":"price_count"}"#,
        )];
        if limit == 2 {
            replies.push(answer("Five."));
        }
        provider.queue("POST", "responses", replies);
        let mut args = request("Count missing prices.", "private");
        args["tool_loop_max_iterations"] = json!(limit);
        let start = provider.requests().len();
        live.write(&json!({"request_id":id,"kind":"ai.chat","args":args}));
        loop {
            let item: Value = serde_json::from_str(&live.read()).unwrap();
            match item["kind"].as_str().unwrap() {
                "error" | "ai.chat.tool_consent_required" => panic!("{item}"),
                "ai.chat" => {
                    let receipt = &item["data"]["provenance"]["privacy_receipt"];
                    assert_eq!(
                        receipt.get("report_summary_shared"),
                        (limit == 2).then_some(&Value::Bool(true))
                    );
                    break;
                }
                _ => {}
            }
        }
        let requests = provider.requests();
        assert_eq!(requests.len() - start, limit);
        assert_eq!(
            String::from_utf8_lossy(&requests.last().unwrap().body)
                .contains("Kassiber shared the price count"),
            limit == 2
        );
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn private_readiness_is_advertised_without_a_language_trigger() {
    let (sandbox, provider, big, small) = fixture();
    let mut live = start(&sandbox, &provider);
    provider.queue(
        "POST",
        "responses",
        vec![
            call("ready", "ui_report_blockers", "{}"),
            answer("Pas encore."),
        ],
    );
    run(
        &mut live,
        "ready",
        request("Puis-je déposer ma déclaration ?", "private"),
        &[],
    );
    let requests = provider.requests();
    assert_eq!(requests.len(), 2);
    let first = String::from_utf8_lossy(&requests[0].body);
    assert!(first.contains("Only readiness flags, counts"));
    assert!(!first.contains("quarantine_by_reason"));
    let second = String::from_utf8_lossy(&requests[1].body);
    assert!(second.contains("quarantine_by_reason") && second.contains("missing_spot_price"));
    for marker in [&big[..], &small, "canary-", "2117324000", "0.02117324"] {
        assert!(!second.contains(marker));
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn restricted_loopback_with_full_permission_keeps_inspected_media_and_privileged_tools_private() {
    let sandbox = book();
    let provider = ScriptedProvider::new().unwrap();
    let mut live = Live::start(&sandbox);
    let mut transcript = Transcript::new("ai_chat/restricted_local");
    let created = live.send(&mut transcript, &sandbox, json!({"kind":"ai.providers.create","args":{
        "name":"tool-local","kind":"local","base_url":provider.base_url(),"agent_access":"restricted",
        "default_model":"test-model"
    }}));
    assert_ne!(created["kind"], "error", "{created}");
    let image = sandbox.path("canary-photo.png");
    std::fs::write(&image, b"\x89PNG\r\n\x1a\nsynthetic-image").unwrap();
    let staged = live.send(
        &mut transcript,
        &sandbox,
        json!({"kind":"internal.document_import.stage",
        "args":{"source_file":image,"purpose":"chat_attachment"}}),
    );
    let token = staged["data"]["document_token"].as_str().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![answer("Checked."), answer("Done.")],
    );
    for (id, inspect) in [("inspect", true), ("followup", false)] {
        let mut args = request("Review", "full");
        args.as_object_mut().unwrap().remove("sharing");
        args["tool_profile"] = json!("full");
        args["inspect_files"] = json!(inspect);
        args["attachments"] = json!([{"token":token, "new":inspect}]);
        run(&mut live, id, args, &[]);
    }
    let requests = provider.requests();
    assert_eq!(requests.len(), 2);
    for req in requests {
        let wire = String::from_utf8_lossy(&req.body);
        for marker in [
            "canary-photo",
            "data:image/",
            "input_image",
            "ui_chain_analysis_sources_list",
        ] {
            assert!(!wire.contains(marker), "unexpected {marker}");
        }
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn local_views_are_safe_in_full_access_and_explicit_details_respect_private_mode() {
    let (sandbox, provider, big, small) = fixture();
    let mut live = start(&sandbox, &provider);
    for (id, sharing, decisions) in [
        ("direct", "full", &[][..]),
        ("decline", "private", &["deny"][..]),
        ("restricted", "private", &[][..]),
    ] {
        let start = provider.requests().len();
        provider.queue(
            "POST",
            "responses",
            vec![
                responses(
                    vec![
                        function_call("count", "ui_transactions_list", r#"{"view":"count"}"#),
                        function_call("prices", "ui_report_blockers", r#"{"view":"price_count"}"#),
                        function_call("groups", "ui_journals_quarantine_groups", "{}"),
                        function_call("invalid", "ui_report_blockers", r#"{"view":"incorrect"}"#),
                    ],
                    None,
                ),
                call(
                    "details",
                    "ui_journals_quarantine_groups",
                    r#"{"view":"details"}"#,
                ),
                answer("Done."),
            ],
        );
        let mut args = request("Nur die Anzahl. No individual transactions.", sharing);
        if id == "restricted" {
            args["permission_mode"] = json!("full_access");
        }
        let (cards, results) = run(&mut live, id, args, decisions);
        assert_eq!(results["count"]["envelope"]["data"]["total"], 3);
        assert_eq!(results["invalid"]["reason"], "validation");
        if id == "decline" {
            assert_eq!(cards[0]["name"], "ai.share_result");
        }
        let requests = provider.requests();
        assert_eq!(requests.len(), start + 3);
        for (round, req) in requests[start..].iter().enumerate() {
            let body = String::from_utf8_lossy(&req.body);
            if round < 2 || id != "direct" {
                for marker in [
                    &big[..],
                    &small,
                    "canary-",
                    "0.02117324",
                    "2117324000",
                    "0.12014783",
                    "12014783000",
                ] {
                    assert!(!body.contains(marker), "unexpected {marker}");
                }
            }
            if round == 1 {
                let wire: Value = serde_json::from_slice(&req.body).unwrap();
                let output = |call: &str| -> Value {
                    let item = wire["input"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|i| i["call_id"] == call && i["type"] == "function_call_output")
                        .unwrap();
                    serde_json::from_str(item["output"].as_str().unwrap()).unwrap()
                };
                assert_eq!(
                    output("prices")["summary"],
                    json!({"unpriced_transactions":3,"quarantine_by_reason":[{"reason":"missing_spot_price","count":3}]})
                );
                assert!(output("prices")["readiness_scope"]
                    .as_str()
                    .unwrap()
                    .contains("Unknown"));
                assert_eq!(output("groups")["summary"]["count"], 3);
                assert!(output("prices")["disclosure"]
                    .as_str()
                    .unwrap()
                    .contains("shared the price count"));
                assert!(output("groups")["disclosure"]
                    .as_str()
                    .unwrap()
                    .contains("selected model received"));
            }
            if round == 2 {
                match id {
                    "direct" => assert!(body.contains(&big) || body.contains(&small)),
                    "decline" => assert!(body.contains("sharing_declined")),
                    _ => assert!(body.contains("sharing_restricted")),
                }
            }
        }
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn auto_maintenance_follows_the_book_policy_and_sends_only_a_receipt() {
    for enabled in [false, true] {
        // A regtest source with a mainnet backend fails before transport.
        // The failure distinguishes an enabled attempt from a local rebuild.
        let sandbox = crate::desktop::book_with(crate::desktop::SYNC_BOOK);
        if enabled {
            sandbox.sql(r#"INSERT INTO settings(key,value) VALUES('freshness.policy.profile.p','{"report_read_sync":true,"source_classes":{"onchain_wallet":true}}');"#);
        }
        let provider = ScriptedProvider::new().unwrap();
        let mut live = start(&sandbox, &provider);
        provider.queue(
            "POST",
            "responses",
            vec![
                call("refresh", "ui_maintenance_run", r#"{"sync":"if_enabled"}"#),
                answer("Checked."),
            ],
        );
        let mut args = request("Refresh according to my report settings.", "private");
        args["tool_profile"] = json!("full");
        let (_, results) = run(&mut live, "maintenance", args, &[]);
        assert_eq!(results["refresh"]["ok"], true, "{results:?}");
        let requests = provider.requests();
        let body: Value = serde_json::from_slice(&requests.last().unwrap().body).unwrap();
        let output = body["input"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["type"] == "function_call_output" && r["call_id"] == "refresh")
            .unwrap();
        let receipt: Value = serde_json::from_str(output["output"].as_str().unwrap()).unwrap();
        assert_eq!(receipt["details_withheld"], true);
        let summary = &receipt["summary"];
        if enabled {
            assert_eq!(summary["sync"]["ok"], false, "{summary}");
            assert_eq!(summary["ready"], false);
        } else {
            assert_eq!(summary["sync"], "not_run", "{summary}");
        }
        for field in [
            "freshness",
            "settings",
            "wallet",
            "message",
            "health",
            "error",
        ] {
            assert!(!summary.to_string().contains(field), "{summary}");
        }
        live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
        live.finish();
    }
}

#[test]
fn auto_book_analysis_and_requested_evidence_need_no_prompts() {
    let (sandbox, provider, big, _) = fixture();
    sandbox.sql(&format!("UPDATE transactions SET note='canary-hardware',fiat_value=123.45,fiat_currency='USD',fiat_rate=5830.47,pricing_pair='canary-pair',pricing_method='canary-method',pricing_granularity='canary-grain',kind='canary-kind' WHERE id='{big}'"));
    let mut live = start(&sandbox, &provider);
    let book_request = auto_book;
    for (id, tool, args, expected) in [
        ("wallets", "ui_wallets_list", "{}", "canary-wallet"),
        ("groups", "ui_wallets_groups_list", "{}", "groups"),
        ("summary", "ui_reports_summary", "{}", "active_transactions"),
        (
            "balance",
            "ui_reports_balance_sheet",
            "{}",
            "totals_by_asset",
        ),
        ("overview", "ui_overview_snapshot", "{}", "totalBtc"),
        ("rates", "ui_rates_summary", "{}", "cached_pair_count"),
        (
            "rows",
            "ui_transactions_list",
            r#"{"direction":"outbound","asset":"BTC"}"#,
            &big,
        ),
        (
            "totals",
            "ui_transactions_list",
            r#"{"view":"summary","direction":"outbound","asset":"BTC"}"#,
            "0.02327325",
        ),
        (
            "rank",
            "ui_transactions_extremes",
            r#"{"asset":"BTC","direction":"outbound","which":"largest","limit":1}"#,
            "0.02117324",
        ),
        (
            "review",
            "ui_transactions_review_context",
            &json!({"transaction":big}).to_string(),
            "fiatValue",
        ),
        (
            "top",
            "ui_transactions_extremes",
            r#"{"asset":"BTC","which":"largest","limit":5}"#,
            "0.00210001",
        ),
        (
            "eur",
            "ui_transactions_resolve",
            &json!({"query":big}).to_string(),
            "fiatValue",
        ),
    ] {
        provider.queue(
            "POST",
            "responses",
            vec![call(id, tool, args), answer("Done.")],
        );
        let prompt = if id == "eur" {
            "In euro?"
        } else {
            "Show me the top movements."
        };
        let (_, results) = run(&mut live, id, book_request(prompt), &[]);
        if id == "review" {
            let raw = &results[id]["envelope"]["data"];
            for key in ["evidence", "attachments", "graph", "privacy"] {
                assert_eq!(raw[key]["status"], "not_requested", "{key}: {}", raw[key]);
            }
        }
        let requests = provider.requests();
        let body: Value = serde_json::from_slice(&requests.last().unwrap().body).unwrap();
        let output = body["input"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["type"] == "function_call_output" && r["call_id"] == id)
            .unwrap();
        let sent = output["output"].as_str().unwrap();
        assert!(sent.contains(expected), "{id} {sent}");
        if matches!(id, "eur" | "rank") {
            let result: Value = serde_json::from_str(sent).unwrap();
            let tx = if id == "rank" {
                &result["observation"]
            } else {
                &result["envelope"]["data"]["transaction"]
            };
            assert_eq!(tx["id"], big);
            assert_eq!(tx["fiatCurrency"], "USD");
            assert_eq!(tx["fiatValue"], -123.45);
            assert!(tx.get("eur").is_none(), "{tx}");
        }
        assert!(
            ["hardware", "opening", "method", "grain", "pair", "kind"]
                .iter()
                .all(|label| !sent.contains(&format!("canary-{label}"))),
            "{id}"
        );
    }
    provider.queue(
        "POST",
        "responses",
        vec![
            call(
                "evidence",
                "ui_transactions_review_context",
                &json!({"transaction":big,"include_evidence":true}).to_string(),
            ),
            answer("Done."),
        ],
    );
    run(
        &mut live,
        "details",
        book_request("Review the evidence."),
        &[],
    );
    let sent = shared_result(&provider.requests().last().unwrap().body, "evidence");
    assert!(sent["envelope"]["data"]["evidence"].is_object(), "{sent}");
    assert!(!sent.to_string().contains("canary-hardware"), "{sent}");
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn one_decision_covers_only_the_exact_transaction_outputs_in_this_reply() {
    let (sandbox, provider, big, small) = fixture();
    let mut live = start(&sandbox, &provider);
    for (id, decision) in [("allow", "allow_once"), ("reject", "deny")] {
        let start = provider.requests().len();
        let deposits =
            r#"{"display_locally":false,"view":"summary","direction":"inbound","asset":"BTC"}"#;
        let withdrawals =
            r#"{"display_locally":false,"view":"summary","direction":"outbound","asset":"BTC"}"#;
        provider.queue(
            "POST",
            "responses",
            vec![
                responses(
                    vec![
                        function_call("deposit", "ui_transactions_list", deposits),
                        function_call("help", "read_skill_reference", r#"{"name":"index"}"#),
                        function_call("withdrawal", "ui_transactions_list", withdrawals),
                    ],
                    None,
                ),
                call("again", "ui_transactions_list", withdrawals),
                answer("Done."),
            ],
        );
        let mut args = request("Compare my BTC deposits and withdrawals.", "private");
        if id == "allow" {
            args["desktop_guidance"] = json!(true);
        }
        let (cards, _) = run(&mut live, id, args, &[decision]);
        let preview = &cards[0]["arguments_preview"];
        assert_eq!(preview["source"], "ui.transactions.batch");
        let packet: Value = serde_json::from_str(preview["output"].as_str().unwrap()).unwrap();
        let results = packet["results"].as_array().unwrap();
        assert_eq!(results.len(), 2);
        assert!(results[0].to_string().contains("0.12014783"));
        assert!(results[1].to_string().contains("0.02327325"));
        let requests = provider.requests();
        assert_eq!(requests.len() - start, 3);
        for (i, req) in requests[start..].iter().enumerate() {
            let wire = String::from_utf8_lossy(&req.body);
            if i == 0 {
                assert_eq!(wire.contains("Give terminal commands only"), id == "allow");
                assert_eq!(wire.contains("[Review](/review)"), id == "allow");
            }
            for marker in [&big[..], &small, "canary-", "0.02117324", "0.00210001"] {
                assert!(!wire.contains(marker));
                assert!(!preview.to_string().contains(marker));
            }
            assert_eq!(
                wire.contains("0.02327325"),
                decision == "allow_once" && i > 0
            );
            let body: Value = serde_json::from_slice(&req.body).unwrap();
            let copies: Vec<Value> = body["input"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|v| v["type"] == "function_call_output" && v["call_id"] != "help")
                .map(|v| serde_json::from_str(v["output"].as_str().unwrap()).unwrap())
                .collect();
            assert_eq!(copies.len(), [0, 2, 3][i]);
            for (n, item) in copies.iter().enumerate() {
                if decision == "allow_once" {
                    assert_eq!(item, &results[n.min(1)]);
                } else {
                    assert_eq!(item["sharing_declined"], true);
                }
            }
        }
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn failed_followup_preserves_local_cards_without_disclosing_them() {
    let (sandbox, provider, _, _) = fixture();
    let mut live = start(&sandbox, &provider);
    provider.queue("POST","responses",vec![
        call("rank", "ui_transactions_extremes", r#"{"direction":"outbound","flow":"outgoing","which":"largest","limit":1,"display_locally":true}"#),
        Reply::json(401, r#"{"error":{"message":"provider failed"}}"#),
    ]);
    let mut history = Transcript::new("ai_chat/recovery");
    let configured = live.send(
        &mut history,
        &sandbox,
        json!({"kind":"ui.chat.history.configure","args":{"history":"on"}}),
    );
    assert_ne!(configured["kind"], "error", "{configured}");
    let mut args = request("Show my largest payment", "private");
    args["persist"] = json!(true);
    live.write(&json!({"request_id":"local","kind":"ai.chat","args":args}));
    loop {
        let record: Value = serde_json::from_str(&live.read()).unwrap();
        match record["kind"].as_str().unwrap() {
            "ai.chat" | "ai.chat.tool_consent_required" => panic!("{record}"),
            "error" => {
                let card = &record["data"]["provenance"]["local_results"][0];
                assert_eq!(card["flow"], "outgoing", "{record}");
                assert!(record["data"]["session_id"].is_string(), "{record}");
                assert_eq!(card["largest"][0]["principal"], "0.02117324");
                let saved = live.send(&mut history, &sandbox, json!({"kind":"ui.chat.sessions.get","args":{"session_id":record["data"]["session_id"]}}));
                assert_eq!(
                    &saved["data"]["messages"][1]["provenance"]["local_results"][0], card,
                    "{saved}"
                );
                break;
            }
            _ => {}
        }
    }
    let requests = provider.requests();
    assert_eq!(requests.len(), 2);
    let wire = String::from_utf8_lossy(&requests[1].body);
    assert!(!wire.contains("0.02117324") && !wire.contains("canary-wallet"));
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn tied_rankings_show_wallets_and_sats_only_on_the_local_card() {
    let (sandbox, provider, big, small) = fixture();
    let created = sandbox.machine(&[
        "wallets",
        "create",
        "--label",
        "canary-second",
        "--kind",
        "custom",
    ]);
    assert_eq!(created.code, 0, "{}", created.text());
    sandbox.sql(&format!(
        "UPDATE transactions SET amount=2117324000, occurred_at='2025-02-02T00:00:00Z',
        wallet_id=(SELECT id FROM wallets WHERE label='canary-second') WHERE id='{small}'"
    ));
    let mut live = start(&sandbox, &provider);
    provider.queue(
        "POST",
        "responses",
        vec![
            call("rank", "ui_transactions_extremes", RANK),
            answer("Choose a wallet."),
        ],
    );
    live.write(&json!({"request_id":"local","kind":"ai.chat","args":request("Show my largest withdrawal", "private")}));
    loop {
        let record: Value = serde_json::from_str(&live.read()).unwrap();
        let d = &record["data"];
        match record["kind"].as_str().unwrap() {
            "error" | "ai.chat.tool_consent_required" => panic!("{record}"),
            "ai.chat" => {
                let card = &d["provenance"]["local_results"][0];
                assert_eq!(card["largestTied"], true, "{card}");
                let choices = card["largest"].as_array().unwrap();
                assert_eq!(choices.len(), 2);
                for wallet in ["canary-wallet", "canary-second"] {
                    assert!(choices.iter().any(|row| row["account"] == wallet), "{card}");
                }
                for row in choices {
                    assert_eq!(row["sats"], "2117324");
                    assert_eq!(row["occurredAt"], "2025-02-02T00:00:00Z");
                    assert!(row.get("id").is_none());
                }
                break;
            }
            _ => {}
        }
    }
    let requests = provider.requests();
    assert_eq!(requests.len(), 2);
    for req in requests {
        let wire = String::from_utf8_lossy(&req.body);
        for marker in [
            &big[..],
            &small,
            "canary-",
            "2117324",
            "0.02117324",
            "2025-02-02",
        ] {
            assert!(!wire.contains(marker), "unexpected {marker}");
        }
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn auto_displays_exact_local_figures_and_redeems_a_unique_edit_reference_once() {
    use kassiber_net::test_support::FakeService;
    let (sandbox, _, big, small) = fixture();
    let service = FakeService::start(|req| {
        let body:Value=serde_json::from_slice(&req.body).unwrap();
        let results:Vec<_>=body["input"].as_array().unwrap().iter().filter(|v|v["type"]=="function_call_output").collect();
        match results.len(){
            0=>responses(vec![
                function_call("summary","ui_transactions_list",r#"{"view":"summary","direction":"outbound","asset":"BTC"}"#),
                function_call("rank","ui_transactions_extremes",RANK)
            ],None),
            2|3=>{
                let rank:Value=serde_json::from_str(results[1]["output"].as_str().unwrap()).unwrap();
                let reference=rank["edit_reference"].as_str().unwrap();
                call(if results.len()==2 {"save"}else{"replay"},"ui_transactions_metadata_update",
                    &json!({"transaction":reference,"note":if results.len()==2 {"Equipment 42"}else{"wrong"}}).to_string())
            }
            _=>answer("Saved."),
        }
    }).unwrap();
    let mut live = Live::start(&sandbox);
    let response=live.send(&mut Transcript::new("ai_chat/local"), &sandbox, json!({"kind":"ai.providers.create","args":{"name":"tool-local","kind":"local","base_url":service.base_url(),"default_model":"test-model"}}));
    assert_ne!(response["kind"], "error");
    live.write(&json!({"request_id":"local","kind":"ai.chat","args":request(EDIT,"private")}));
    loop {
        let record: Value = serde_json::from_str(&live.read()).unwrap();
        let d = &record["data"];
        match record["kind"].as_str().unwrap() {
            "error" | "ai.chat.tool_consent_required" => panic!("{record}"),
            "ai.chat.tool_result" if d["call_id"] == "save" => {
                assert_eq!(d["envelope"]["data"]["verified_fields"], json!(["note"]))
            }
            "ai.chat.tool_result" if d["call_id"] == "replay" => {
                assert_eq!(d["reason"], "rank_required")
            }
            "ai.chat" => {
                let cards = &d["provenance"]["local_results"];
                assert_eq!(cards[0]["groups"][0]["principal"], "0.02327325");
                assert_eq!(cards[0]["groups"][0]["fee"], "0");
                assert_eq!(cards[0]["groups"][0]["walletDelta"], "-0.02327325");
                assert_eq!(cards[1]["largest"][0]["sats"], "2117324");
                assert_eq!(cards[1]["largest"][0]["occurredAt"], "2025-02-02T00:00:00Z");
                assert!(!cards.to_string().contains(&big));
                break;
            }
            _ => {}
        }
    }
    let requests = service.requests();
    assert_eq!(requests.len(), 4);
    for req in requests {
        let wire = String::from_utf8_lossy(&req.body);
        for marker in [
            &big[..],
            &small,
            "canary-",
            "0.02327325",
            "0.02117324",
            "2117324",
            "2025-02-02",
        ] {
            assert!(!wire.contains(marker), "unexpected {marker}");
        }
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
    assert_eq!(
        sandbox.query_strings("SELECT id FROM transactions WHERE note='Equipment 42'"),
        [big]
    );
}

#[test]
fn inline_chart_from_a_staged_csv_and_cached_quotes_stays_local() {
    let sandbox = book();
    let rate = sandbox.machine(&[
        "rates",
        "set",
        "BTC-EUR",
        "2025-01-03T11:00:00Z",
        "12345.6789",
    ]);
    assert_eq!(rate.code, 0, "{}", rate.text());
    let file = sandbox.path("series.csv");
    std::fs::write(
        &file,
        "Summary,,\ntime,notes,btc\n2025-01-03T12:15:00+01:00,unused,0.00000000001\n2005-01-01T10:00:00Z,unused,1\n",
    )
    .unwrap();
    let provider = ScriptedProvider::new().unwrap();
    let mut live = start(&sandbox, &provider);
    let mut t = Transcript::new("ai_chat/chart");
    let staged = live.send(&mut t, &sandbox, json!({"kind":"internal.document_import.stage","args":{"source_file":file,"purpose":"chat_attachment"}}));
    let token = staged["data"]["document_token"].as_str().unwrap();
    let job = json!({
        "input":"book_reads","reads":[{"name":"ui_chat_files_inspect","arguments":{"file":"file-1","sheet":1},"ranges":["A2:A4","C2:C4"]}],
        "prices":{"pair":"BTC-EUR","timestamps":"return reads[0].rows.slice(1).map(r=>r[0]);"},
        "chart":{"kind":"line","title":"Converted values","unit":"EUR"},
        "body":"return [['Date','Value'],...reads[0].rows.slice(1).map((r,i)=>[r[0],quotes[i].rate===null?null:decimal.mul(r[1],quotes[i].rate)])]"
    });
    provider.queue(
        "POST",
        "responses",
        vec![call("chart", "execute_javascript", &job.to_string())],
    );
    let mut args = request(
        "Chart this CSV using cached historical BTC-EUR prices locally.",
        "private",
    );
    args["attachments"] = json!([{"token":token,"new":true}]);
    live.write(&json!({"request_id":"chart","kind":"ai.chat","args":args}));
    loop {
        let reply: Value = serde_json::from_str(&live.read()).unwrap();
        match reply["kind"].as_str().unwrap() {
            "error" | "ai.chat.tool_consent_required" => panic!("{reply}"),
            "ai.chat" => {
                let result = &reply["data"]["provenance"]["local_results"][0];
                assert_eq!(result["chart"]["kind"], "line", "{reply}");
                assert_eq!(result["chart"]["table"],"Date\tValue\n2025-01-03T12:15:00+01:00\t0.000000123456789\n2005-01-01T10:00:00Z\t");
                assert!(result.get("report_filename").is_none());
                break;
            }
            _ => {}
        }
    }
    let calls = provider.requests();
    assert_eq!(calls.len(), 1);
    let wire = String::from_utf8_lossy(&calls[0].body);
    assert!(wire.contains("Draw inline"));
    for marker in [
        "12345.6789",
        "0.000000123456789",
        "2025-01-03T12:15:00",
        token,
    ] {
        assert!(!wire.contains(marker));
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

fn staged_calculation(
    sandbox: &Sandbox,
    provider: &ScriptedProvider,
    csv: &str,
    sheet: usize,
    options: Value,
) -> Live {
    let file = sandbox.path("input.csv");
    std::fs::write(&file, csv).unwrap();
    let mut live = start(sandbox, provider);
    let mut t = Transcript::new("ai_chat/staged_calculation");
    let staged = live.send(&mut t, sandbox, json!({"kind":"internal.document_import.stage","args":{"source_file":file,"purpose":"chat_attachment"}}));
    let token = staged["data"]["document_token"].as_str().unwrap();
    let mut job = json!({
        "input":"book_reads","reads":[{"name":"ui_chat_files_inspect","arguments":{"file":"file-1","sheet":sheet}}]
    });
    job.as_object_mut()
        .unwrap()
        .extend(options.as_object().unwrap().clone());
    provider.queue(
        "POST",
        "responses",
        vec![call("calc", "execute_javascript", &job.to_string())],
    );
    let mut args = request(
        "Analyze this spreadsheet locally and save a CSV.",
        "private",
    );
    args["attachments"] = json!([{"token":token,"new":true}]);
    live.write(&json!({"request_id":"calc","kind":"ai.chat","args":args}));
    live
}

#[test]
fn staged_calculation_closes_rejected_reads_without_disclosure() {
    for sheet in [1, 2] {
        let sandbox = book();
        let provider = ScriptedProvider::new().unwrap();
        // Sheet 2 is absent. In sheet 1 both labels would become the same redacted path.
        let mut live = staged_calculation(
            &sandbox,
            &provider,
            "category,amount\nOps / EU / Team,10\nOps / UK / Team,20\n",
            sheet,
            json!({"body":"return reads[0].rows.length;"}),
        );
        let mut read = None;
        let mut closed = false;
        loop {
            let reply: Value = serde_json::from_str(&live.read()).unwrap();
            let data = &reply["data"];
            match reply["kind"].as_str().unwrap() {
                "ai.chat.tool_call" if data["name"] == "ui.chat_files.inspect" => {
                    read = Some(data["call_id"].clone());
                }
                "ai.chat.tool_result" if read.as_ref() == Some(&data["call_id"]) => {
                    assert!(!closed);
                    assert_eq!(*data, json!({"call_id":read,"ok":false}));
                    closed = true;
                }
                "error" => {
                    assert_eq!(reply["error"]["code"], "ai_calculation_sheet");
                    assert!(closed, "sheet {sheet} read left open");
                    break;
                }
                "ai.chat" | "ai.chat.tool_consent_required" => panic!("{reply}"),
                _ => {}
            }
        }
        let calls = provider.requests();
        assert_eq!(calls.len(), 1);
        assert!(!String::from_utf8_lossy(&calls[0].body).contains("Ops /"));
        live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
        live.finish();
    }
}

#[test]
fn staged_calculation_retries_large_row_output_without_duplicate_rows() {
    let sandbox = book();
    let provider = ScriptedProvider::new().unwrap();
    let mut csv = String::from("id\n");
    for i in 0..1000 {
        csv.push_str(&format!("{i}\n"));
    }
    let mut live = staged_calculation(
        &sandbox,
        &provider,
        &csv,
        1,
        json!({
            "document":"csv","row_wise":true,
            "body":"return [['ID','Text'],...reads[0].rows.slice(1).map(r=>[r[0],'x'.repeat(500)])]"
        }),
    );
    let mut approved = false;
    let filename = loop {
        let reply: Value = serde_json::from_str(&live.read()).unwrap();
        let data = &reply["data"];
        match reply["kind"].as_str().unwrap() {
            "error" => panic!("{reply}"),
            "ai.chat.tool_consent_required" => {
                assert!(!approved);
                assert_eq!(data["name"], "ai.save_analysis");
                assert_eq!(data["arguments_preview"]["rows"], 1000);
                approved = true;
                live.write(&json!({"request_id":"allow","kind":"ai.tool_call.consent","args":{"target_request_id":"calc","call_id":data["call_id"],"decision":"allow_once"}}));
            }
            "ai.chat" => {
                break data["provenance"]["local_results"][0]["report_filename"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            }
            _ => {}
        }
    };
    assert!(approved);
    let saved = std::fs::read_to_string(sandbox.path("exports/reports").join(filename)).unwrap();
    let mut lines = saved.lines();
    assert_eq!(lines.next(), Some("ID,Text"));
    let text = "x".repeat(500);
    for i in 0..1000 {
        assert_eq!(lines.next().unwrap(), format!("{i},{text}"));
    }
    assert!(lines.next().is_none());
    assert_eq!(provider.requests().len(), 1);
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn detached_sheet_analysis_uses_cached_quotes_without_import_or_disclosure() {
    let sandbox = book();
    let rate = sandbox.machine(&[
        "rates",
        "set",
        "BTC-EUR",
        "2025-01-03T11:00:00Z",
        "12345.6789",
    ]);
    assert_eq!(rate.code, 0, "{}", rate.text());
    // The first batch fits before adding quotes, but exceeds 256 KiB with
    // them. Preserve even the last decimal place across smaller batches.
    let tail = "7".repeat(304);
    let precise = format!("12345.6789{tail}");
    let rate = sandbox.machine(&["rates", "set", "BTC-EUR", "2025-01-03T11:30:00Z", &precise]);
    assert_eq!(rate.code, 0, "{}", rate.text());
    let file = sandbox.path("observations.csv");
    // Cross several batch boundaries even in the slower debug interpreter.
    let count = if cfg!(debug_assertions) {
        3_207
    } else {
        50_000
    };
    let mut csv = String::from("time,btc,id\n");
    for i in 0..count {
        let minute = if i < 800 { 45 } else { 15 };
        csv.push_str(&format!(
            "2025-01-03T12:{minute}:00+01:00,0.00000000001,{i}\n"
        ));
    }
    std::fs::write(&file, csv).unwrap();
    let provider = ScriptedProvider::new().unwrap();
    let mut live = start(&sandbox, &provider);
    let mut t = Transcript::new("ai_chat/analysis");
    let staged=live.send(&mut t,&sandbox,json!({"kind":"internal.document_import.stage","args":{"source_file":file,"purpose":"chat_attachment"}}));
    let token = staged["data"]["document_token"].as_str().unwrap();
    let job = json!({
        "input":"book_reads","reads":[{"name":"ui_chat_files_inspect","arguments":{"file":"file-1","sheet":1}}],
        "prices":{"pair":"BTC-EUR","timestamps":"return reads[0].rows.slice(1).map(r=>r[0]);"},
        "document":"csv","row_wise":true,
        "body":"return [['EUR','source','time','id'],...reads[0].rows.slice(1).map((r,i)=>[decimal.mul(r[1],quotes[i].rate),quotes[i].source,quotes[i].timestamp,r[2]])]"
    });
    provider.queue(
        "POST",
        "responses",
        vec![call("calc", "execute_javascript", &job.to_string())],
    );
    let mut args = request(
        "Convert the attached spreadsheet using historical BTC-EUR prices locally and save a CSV.",
        "private",
    );
    args["attachments"] = json!([{"token":token,"new":true}]);
    live.write(&json!({"request_id":"prices","kind":"ai.chat","args":args}));
    let mut cards = 0;
    let filename = loop {
        let reply: Value = serde_json::from_str(&live.read()).unwrap();
        let data = &reply["data"];
        match reply["kind"].as_str().unwrap() {
            "error" => panic!("{reply}"),
            "ai.chat.tool_consent_required" => {
                assert_eq!(data["name"], "ai.save_analysis");
                assert_eq!(data["arguments_preview"]["rows"], count);
                cards += 1;
                live.write(&json!({"request_id":"allow","kind":"ai.tool_call.consent","args":{"target_request_id":"prices","call_id":data["call_id"],"decision":"allow_once"}}));
            }
            "ai.chat" => {
                break data["provenance"]["local_results"][0]["report_filename"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            }
            _ => {}
        }
    };
    assert_eq!(cards, 1);
    assert!(filename.starts_with("kassiber-analysis-") && filename.ends_with(".csv"));
    let saved = std::fs::read_to_string(sandbox.path("exports/reports").join(filename)).unwrap();
    assert_eq!(saved.lines().count(), count + 1);
    for (i, line) in saved.lines().skip(1).enumerate() {
        let expected = if i < 800 {
            format!("0.000000123456789{tail},manual,2025-01-03T11:30:00Z,{i}")
        } else {
            format!("0.000000123456789,manual,2025-01-03T11:00:00Z,{i}")
        };
        assert_eq!(line, expected);
    }
    let calls = provider.requests();
    assert_eq!(calls.len(), 1);
    let wire = String::from_utf8_lossy(&calls[0].body);
    for marker in [
        "12345.6789",
        "0.000000123456789",
        "2025-01-03T12:15:00",
        token,
    ] {
        assert!(!wire.contains(marker));
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
    sandbox.with_book(false, |db| {
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM transactions", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            0
        )
    });
}

#[test]
fn auto_classifies_and_runs_exact_matching_without_prompts() {
    let sandbox = euro_book();
    let provider = ScriptedProvider::new().unwrap();
    let mut live = start(&sandbox, &provider);
    provider.queue(
        "POST",
        "responses",
        vec![
            call(
                "classify",
                "ui_transactions_metadata_update",
                r#"{"transaction":"tx-1","kind":"income","reason":"Confirmed payment"}"#,
            ),
            answer("Classified."),
        ],
    );
    let (_, results) = run(
        &mut live,
        "income",
        auto_book("Classify tx-1 as income."),
        &[],
    );
    assert_eq!(results["classify"]["ok"], true, "{results:?}");
    assert_eq!(
        sandbox.query_strings("SELECT kind_override FROM transactions WHERE id='tx-1'"),
        ["income"]
    );
    provider.queue(
        "POST",
        "responses",
        vec![
            call(
                "exact",
                "ui_transfers_bulk_pair",
                r#"{"confidence":"exact"}"#,
            ),
            answer("Matched."),
        ],
    );
    let (_, results) = run(
        &mut live,
        "matches",
        auto_book("Match all exact transfers."),
        &[],
    );
    assert_eq!(results["exact"]["ok"], true, "{results:?}");
    let result = shared_result(&provider.requests().last().unwrap().body, "exact");
    assert_eq!(result["summary"]["count"], 0, "{result}");
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn auto_saves_a_requested_local_calculation_without_prompts() {
    let sandbox = euro_book();
    let provider = ScriptedProvider::new().unwrap();
    let mut live = start(&sandbox, &provider);
    let job = json!({"input":"none","document":"csv","body":"return [['Amount'],['100']];"});
    provider.queue(
        "POST",
        "responses",
        vec![call("save", "execute_javascript", &job.to_string())],
    );
    live.write(&json!({"request_id":"csv","kind":"ai.chat","args":auto_book("Save a CSV with the amount 100.")}));
    loop {
        let reply: Value = serde_json::from_str(&live.read()).unwrap();
        match reply["kind"].as_str().unwrap() {
            "error" | "ai.chat.tool_consent_required" => panic!("{reply}"),
            "ai.chat" => {
                assert!(
                    reply["data"]["provenance"]["local_results"][0]["report_filename"].is_string(),
                    "{reply}"
                );
                break;
            }
            _ => {}
        }
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn auto_prices_sixteen_transactions_in_one_review() {
    for existing in [false, true] {
        let sandbox = euro_book();
        sandbox.sql("DELETE FROM transactions;
    WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<16)
    INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,confirmed_at,direction,asset,amount,fee,kind,fiat_currency,raw_json,created_at)
    SELECT 'item-'||i,'w','p','cold','batch-'||i,printf('2025-01-%02dT12:15:00Z',i),printf('2025-01-%02dT12:35:00Z',i),'inbound','BTC',100000000+i,0,'buy','EUR','{}','2025' FROM seq;
    UPDATE profiles SET journal_input_version=journal_input_version+1;");
        if existing {
            sandbox.sql("UPDATE transactions SET fiat_value=99, fiat_value_exact='99', fiat_rate=99000, fiat_rate_exact='99000',pricing_source_kind='fmv_provider', pricing_quality='provider_sample';");
        }
        let process = sandbox.machine(&["journals", "process"]);
        assert_eq!(process.code, 0, "{}", process.text());
        let provider = ScriptedProvider::new().unwrap();
        let mut live = start(&sandbox, &provider);
        let mut args = auto_book("Apply the agreed prices to all deposits.");
        args["tool_profile"] = json!("scoped");
        provider.queue("POST","responses",vec![
        call("more","load_tools",r#"{"areas":["transactions"]}"#),
        responses(vec![function_call("work","ui_review_worklist","{}"),function_call("cases","ui_review_cases","{}"),function_call("details","ui_review_cases",r#"{"view":"details"}"#),function_call("queue","ui_review_worklist",r#"{"view":"details"}"#),function_call("rows","ui_transactions_list",r#"{"limit":30}"#)],None),
        Reply::computed(move |body|{
            let rows=shared_result(body,"rows");
            let work=shared_result(body,"work");
            let cases=shared_result(body,"cases");
            let page=&cases["summary"];
            assert!(!cases.to_string().contains("item-"));
            assert!(!work.to_string().contains("item-"));
            if !existing {
                assert_eq!(work["summary"]["quarantine"],16,"{work}");
                let detail=shared_result(body,"details");
                assert!(detail["envelope"]["data"]["cases"][0]["transaction_id"].as_str().unwrap().starts_with("item-"));
                assert_eq!(shared_result(body,"queue")["envelope"]["data"]["badges"]["quarantine"],16);
                assert_eq!(page["page_by_reason"][0]["reason"],"missing_spot_price","{page}");
                assert_eq!(page["freshness"]["is_current"],true);
            }
            let ops=rows["envelope"]["data"]["txs"].as_array().unwrap().iter().map(|t|json!({"type":"price_override","transaction_id":t["id"],"fiat_value":"100","reason":"Reviewed invoice"})).collect::<Vec<_>>();
            call("plan","ui_review_plan",&json!({"operations":ops,"expected_input_version":page["input_version"]}).to_string())
        }),
        Reply::computed(|body|{
            let plan=shared_result(body,"plan");
            call("save","ui_review_apply",&plan["apply_with"].to_string())
        }),
        answer("Done.")
    ]);
        let (_, results) = run(&mut live, "batch", args, &[]);
        assert_eq!(results["save"]["ok"], true, "{results:?}");
        let requests = provider.requests();
        let receipt = shared_result(&requests.last().unwrap().body, "save");
        assert_eq!(
            receipt["summary"],
            json!({"status":"verified","operation_count":16})
        );
        assert!(receipt.get("envelope").is_none());
        let tools: Value = serde_json::from_slice(&requests[1].body).unwrap();
        assert!(!tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "ui_journals_quarantine_resolve"));
        live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
        live.finish();
        assert_eq!(sandbox.query_strings("SELECT CAST(count(*) AS TEXT) FROM transactions WHERE fiat_value=100 AND pricing_source_kind='manual_override'"), ["16"]);
    }
}

#[test]
fn private_review_summary_asks_only_for_counts() {
    let sandbox = euro_book();
    let provider = ScriptedProvider::new().unwrap();
    let mut live = start(&sandbox, &provider);
    let mut args = auto_book("Check my review queue.");
    args["sharing"] = json!("private");
    provider.queue(
        "POST",
        "responses",
        vec![
            call("cases", "ui_review_cases", r#"{"view":"summary"}"#),
            answer("Done."),
        ],
    );
    let (cards, _) = run(&mut live, "summary", args, &["allow_once"]);
    assert_eq!(cards[0]["name"], "ai.share_result");
    let requests = provider.requests();
    let result = shared_result(&requests.last().unwrap().body, "cases");
    assert!(result["summary"]["input_version"].is_number(), "{result}");
    assert!(result.get("envelope").is_none());
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn auto_reconciles_attached_rows_and_checks_readiness_without_share_cards() {
    let sandbox = euro_book();
    let file = sandbox.path("payments.csv");
    std::fs::write(&file, "Payment,EUR\npaid,100\ncatchup,400\n").unwrap();
    let provider = ScriptedProvider::new().unwrap();
    let mut live = start(&sandbox, &provider);
    let mut t = Transcript::new("ai_chat/reconciliation");
    let staged = live.send(&mut t, &sandbox, json!({"kind":"internal.document_import.stage","args":{"source_file":file,"purpose":"chat_attachment"}}));
    let token = staged["data"]["document_token"].as_str().unwrap();
    let mut args = auto_book("Check these payments against my book.");
    args["attachments"] = json!([{"token":token,"new":true}]);
    let sheet = r#"{"file":"file-1","sheet":1}"#;
    let job = json!({
        "input":"book_reads","reads":[{"name":"ui_chat_files_inspect","arguments":{"file":"file-1","sheet":1}}],
        "body":"return decimal.add(reads[0].rows[1][1],reads[0].rows[2][1]);"
    });
    provider.queue(
        "POST",
        "responses",
        vec![
            call("sheet", "ui_chat_files_inspect", sheet),
            call("sum", "execute_javascript", &job.to_string()),
            call("ready", "ui_report_blockers", "{}"),
            call("work", "ui_review_worklist", "{}"),
            call("cases", "ui_review_cases", "{}"),
            answer("Done."),
        ],
    );
    run(&mut live, "sheet", args, &[]);
    let requests = provider.requests();
    let body = &requests.last().unwrap().body;
    assert!(shared_result(body, "sheet").to_string().contains("catchup"));
    assert_eq!(shared_result(body, "sum")["result"], "500");
    assert_eq!(shared_result(body, "ready")["ok"], true);
    assert_eq!(shared_result(body, "work")["ok"], true);
    assert_eq!(shared_result(body, "cases")["ok"], true);
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
}

#[test]
fn encrypted_workspace_keeps_only_selected_files_across_daemon_restarts() {
    let pass = "disposable test project files";
    let mut sandbox = Sandbox::encrypted_book(
        pass,
        &DESKTOP.replace("INSERT INTO settings", "INSERT OR REPLACE INTO settings"),
    );
    sandbox.set("KASSIBER_NO_EGRESS", "1");
    let mut transcript = Transcript::new("unused");
    let book = json!({"workspace_id":"w","profile_id":"p"});
    let mut id = Value::Null;
    for first in [true, false] {
        let mut live = Live::start(&sandbox);
        let mut send = |kind: &str, args: Value| {
            live.send(&mut transcript, &sandbox, json!({"kind":kind,"args":args}))
        };
        let unlocked = send(
            "daemon.unlock",
            json!({"auth_response":{"passphrase_secret":pass}}),
        );
        assert_ne!(unlocked["kind"], "error", "{unlocked}");
        let mut workspace = |mut args: Value| {
            args["expected_scope"] = book.clone();
            args["book"] = book.clone();
            send("ui.chat.workspace", args)
        };
        let listed = workspace(json!({"action":"list"}));
        assert_eq!(listed["data"]["encrypted"], true, "{listed}");
        if first {
            assert_eq!(listed["data"]["files"], json!([]));
            for args in [
                json!({"book":{"workspace_id":"w","profile_id":"other"},"action":"list"}),
                json!({"book":book,"action":"keep","token":"/tmp/unknown.csv"}),
                json!({"action":"list"}),
            ] {
                let denied = send("ui.chat.workspace", args);
                assert_eq!(denied["kind"], "error", "{denied}");
            }
            let staged = send(
                "ui.chat.attachments.upload",
                json!({"expected_scope":book,"filename":"payments.csv","offset":0,"total_bytes":8,"chunk_base64":"YSxiCjEsMgo="}),
            );
            let token = &staged["data"]["document_token"];
            assert!(token.is_string(), "{staged}");
            let kept = send(
                "ui.chat.workspace",
                json!({"book":book,"expected_scope":book,"action":"keep","token":token}),
            );
            assert_eq!(kept["data"]["added"], true, "{kept}");
            let list = send("ui.chat.workspace", json!({"book":book,"action":"list"}));
            id = list["data"]["files"][0]["id"].clone();
            assert!(id.is_string());
            assert!(!list.to_string().contains("612C620A"));
        } else {
            assert_eq!(listed["data"]["files"][0]["id"], id);
            let read = workspace(json!({"action":"read","id":id,"offset":0}));
            assert_eq!(read["data"]["hex"], "612C620A312C320A", "{read}");
            assert_eq!(
                workspace(json!({"action":"delete","id":id,"previous":"payments.csv"}))["data"]
                    ["changed"],
                true
            );
            assert_eq!(
                workspace(json!({"action":"list"}))["data"]["files"],
                json!([])
            );
        }
        live.finish();
    }
}

#[test]
fn encrypted_analysis_is_a_working_copy_not_a_plaintext_export() {
    let pass = "disposable analysis project";
    let mut sandbox = Sandbox::encrypted_book(
        pass,
        &DESKTOP.replace("INSERT INTO settings", "INSERT OR REPLACE INTO settings"),
    );
    sandbox.set("KASSIBER_NO_EGRESS", "1");
    let provider = ScriptedProvider::new().unwrap();
    let mut live = Live::start(&sandbox);
    let mut t = Transcript::new("unused");
    live.send(
        &mut t,
        &sandbox,
        json!({"kind":"daemon.unlock","args":{"auth_response":{"passphrase_secret":pass}}}),
    );
    live.send(&mut t,&sandbox,json!({"kind":"ai.providers.create","args":{"name":"tool-local","kind":"local","base_url":provider.base_url(),"default_model":"test-model"}}));
    let job = json!({"input":"none","document":"csv","body":"return [['Amount'],['100']];"});
    provider.queue(
        "POST",
        "responses",
        vec![call("save", "execute_javascript", &job.to_string())],
    );
    live.write(&json!({"request_id":"csv","kind":"ai.chat","args":auto_book("Save a CSV with the amount 100.")}));
    let name = loop {
        let reply: Value = serde_json::from_str(&live.read()).unwrap();
        match reply["kind"].as_str().unwrap() {
            "error" | "ai.chat.tool_consent_required" => panic!("{reply}"),
            "ai.chat" => {
                break reply["data"]["provenance"]["local_results"][0]["report_filename"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{reply}"))
                    .to_owned()
            }
            _ => {}
        }
    };
    let list=live.send(&mut t,&sandbox,json!({"kind":"ui.chat.workspace","args":{"action":"list","book":{"workspace_id":"w","profile_id":"p"}}}));
    let row = &list["data"]["files"][0];
    assert_eq!(
        name,
        format!("kassiber-workspace-{}.csv", row["id"].as_str().unwrap())
    );
    assert!(row["name"].as_str().unwrap().ends_with(".csv"));
    assert!(!sandbox
        .path("data/exports/reports")
        .read_dir()
        .is_ok_and(|mut items| items.next().is_some()));
    live.finish();
}
