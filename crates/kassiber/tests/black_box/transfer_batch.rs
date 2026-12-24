//! A batch of exact matches: the core names what one press may link, checks it
//! again, links and unlinks all of it in one step, and keeps the assistant out.

use serde_json::{json, Value};

use crate::support::Sandbox;

const PAIRS: usize = 60;

fn book(pairs: usize) -> Sandbox {
    let mut book = Sandbox::book(&format!(
        "INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','2025-01-01');
         INSERT INTO profiles(id,workspace_id,label,fiat_currency,created_at)
           VALUES('p','w','Book','EUR','2025-01-01');
         INSERT INTO settings(key,value) VALUES('context_workspace','w'),('context_profile','p');
         INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
           ('hot','w','p','Hot','descriptor','{{\"network\":\"main\"}}','2025-01-01'),
           ('cold','w','p','Cold','descriptor','{{\"network\":\"main\"}}','2025-01-01');
         WITH RECURSIVE swap(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM swap WHERE i<{pairs}),
           leg(side,direction,wallet) AS (VALUES(0,'outbound','hot'),(1,'inbound','cold'))
         INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id,
             occurred_at,direction,asset,amount,fee,raw_json,created_at)
         SELECT direction||i,'w','p',wallet,direction||i,printf('%064x',2*i+side),
             '2025-03-10T09:00:00Z',direction,'BTC',100000000+i,0,
             json_object('provider','boltz','swap_id','swap-'||i,'flow','chain','network','main',
               'chain','bitcoin','txid',printf('%064x',2*i+side),
               'send_txid',printf('%064x',2*i),'receive_txid',printf('%064x',2*i+1),
               'send_amount_msat',100000000+i,'receive_amount_msat',100000000+i),'2025-03-10'
         FROM swap CROSS JOIN leg;"
    ));
    book.journal_clock("2026-03-04T05:06:07Z");
    book
}

fn ask(book: &Sandbox, kind: &str, args: Value) -> Value {
    let lines = book.daemon(&[json!({"request_id":"ask","kind":kind,"args":args})]);
    serde_json::from_str(&lines[0]).unwrap()
}

/// The pairs one press may link, as the desktop sends them.
fn batch(book: &Sandbox) -> Vec<Value> {
    let suggested = ask(book, "ui.transfers.suggest", json!({"batch":true}));
    suggested["data"]["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["batch_kind"].is_string())
        .map(|c| {
            json!({"type":"pair","exact_match":true,"out_transaction_id":c["out_id"],
                "in_transaction_id":c["in_id"],"pair_kind":c["batch_kind"],
                "policy":"carrying-value","reason":"Exact"})
        })
        .collect()
}

fn plan(book: &Sandbox, operations: &[Value]) -> Value {
    let cases = ask(book, "ui.review.cases", json!({"limit":1}));
    let version = &cases["data"]["input_version"];
    ask(
        book,
        "ui.review.plan",
        json!({"operations":operations,"expected_input_version":version}),
    )
}

#[test]
fn a_batch_links_and_unlinks_in_one_step() {
    let book = book(PAIRS);
    let whole = batch(&book);
    assert_eq!(whole.len(), PAIRS);
    let planned = plan(&book, &whole);
    let artifact = &planned["data"];
    assert_eq!(artifact["operations"].as_array().unwrap().len(), PAIRS);
    let done = ask(
        &book,
        "ui.review.apply",
        json!({"artifact":artifact,"idempotency_key":"once"}),
    );
    let linked: Vec<_> = done["data"]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|op| op["result"]["pair_id"].clone())
        .collect();
    assert_eq!(linked.len(), PAIRS, "{done}");
    assert!(batch(&book).is_empty());

    // All or nothing: one unknown pair keeps every link.
    let left = "SELECT count(*)||'' FROM custody_component_transaction_memberships";
    let mut unknown = linked.clone();
    unknown[PAIRS - 1] = json!("unknown");
    for (ids, code) in [(unknown, "not_found"), (vec![], "validation")] {
        let refused = ask(&book, "ui.transfers.unpair", json!({"pair_ids":ids}));
        assert_eq!(refused["error"]["code"], code, "{refused}");
        assert_eq!(book.query_strings(left), [(2 * PAIRS).to_string()]);
    }
    let undone = ask(&book, "ui.transfers.unpair", json!({"pair_ids":linked}));
    assert_eq!(undone["data"]["deleted"], json!(linked), "{undone}");
    assert_eq!(book.query_strings(left), ["0"]);
    // Unlinked by the owner now, so no later batch or automatic run takes them.
    assert!(batch(&book).is_empty());
}

#[test]
fn a_batch_never_takes_what_the_owner_unlinked_or_what_changed() {
    let book = book(PAIRS);
    let whole = batch(&book);
    let linked = book
        .machine(&[
            "transfers",
            "pair",
            "--tx-out",
            "outbound7",
            "--tx-in",
            "inbound7",
        ])
        .json();
    let id = linked["data"]["id"].as_str().unwrap();
    book.machine(&["transfers", "unpair", "--pair-id", id])
        .json();
    let open = batch(&book);
    assert_eq!(open.len(), PAIRS - 1);
    assert!(open
        .iter()
        .all(|op| op["out_transaction_id"] != "outbound7"));
    // It is still suggested, for the owner to link on its own.
    let all = ask(&book, "ui.transfers.suggest", json!({}));
    let all = all["data"]["candidates"].as_array().unwrap();
    assert_eq!(all.len(), PAIRS);
    assert!(all.iter().all(|c| c.get("batch_kind").is_none()));

    let mut kind = open.clone();
    kind[0]["pair_kind"] = json!("coinjoin");
    let twice = [open[0].clone(), open[0].clone()];
    for changed in [&whole[..], &kind, &twice] {
        let refused = plan(&book, changed);
        assert_eq!(refused["error"]["code"], "review_case_changed", "{refused}");
    }
    // Without the mark the old limit holds.
    let mut plain = open.clone();
    for op in &mut plain {
        op.as_object_mut().unwrap().remove("exact_match");
    }
    assert_eq!(plan(&book, &plain)["error"]["code"], "validation");

    // A rule of the owner that makes the matches taxable takes them out.
    let predicate = r#"{"out_wallet_kind":"descriptor"}"#;
    book.machine(&[
        "transfers",
        "rules",
        "create",
        "--name",
        "Sold",
        "--predicate",
        predicate,
        "--kind",
        "chain-swap",
        "--policy",
        "taxable",
    ])
    .json();
    assert!(batch(&book).is_empty());
}

#[test]
fn one_batch_names_at_most_250_matches() {
    let book = book(251);
    let suggested = ask(&book, "ui.transfers.suggest", json!({"batch":true}));
    let candidates = suggested["data"]["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 251);
    assert_eq!(batch(&book).len(), 250);
}

#[cfg(unix)]
#[test]
fn the_assistant_cannot_plan_or_apply_a_batch() {
    use std::os::unix::fs::PermissionsExt;
    let book = book(PAIRS);
    let one = &batch(&book)[..1];
    let artifact = plan(&book, one)["data"].clone();
    let version = &artifact["base_input_version"];
    let chat = |name: &str, arguments: Value| {
        let lines = book.daemon(&[json!({"request_id":"tool","kind":"test.ai_tool","args":{
            "name":name,"call_id":"tool","arguments":arguments,
            "state":{"scope_workspace_id":"w","scope_profile_id":"p","provider_kind":"local",
                "provider_full_access":true,"consented_call_ids":["tool"],
                "read_maintenance":"disabled","auto_sync_attempted":true}
        }})]);
        lines[0].clone()
    };
    let planned = chat(
        "ui_review_plan",
        json!({"operations":one,"expected_input_version":version}),
    );
    assert!(planned.contains("unsupported fields"), "{planned}");
    // Nor a plan the owner made: one consent never links a whole queue.
    let apply = json!({"artifact":artifact,"idempotency_key":"k"});
    let applied = chat("ui_review_apply", apply.clone());
    assert!(applied.contains("only for the user to apply"), "{applied}");

    let access = book.path("agents.json");
    let grant = json!({"agent_access":"full","grant":"accounting_decisions",
        "mcp_enabled":true,"schema_version":1});
    std::fs::write(&access, grant.to_string()).unwrap();
    std::fs::set_permissions(&access, std::fs::Permissions::from_mode(0o600)).unwrap();
    let arguments = apply.to_string();
    let call = "mcp call --workspace w --profile p --tool review_apply --arguments";
    let mut argv: Vec<_> = call.split(' ').collect();
    argv.push(&arguments);
    let mcp = book.machine(&argv).json().to_string();
    assert!(mcp.contains("only for the user to apply"), "{mcp}");
    assert_eq!(batch(&book).len(), PAIRS);
}
