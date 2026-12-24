//! Bank statements end to end through the CLI and MCP: every assistant and
//! external-agent tool that can carry bank evidence shows it only projected
//! (docs/reference/bank-statements.md#privacy). Synthetic sentinels mark
//! what must never reach a model: a private counterparty, the remittance
//! text, the bank's references and full IBANs.

use std::io::{BufRead, BufReader, Write};
use std::process::Stdio;

use serde_json::{json, Value};

use crate::support::Sandbox;

const BOOK: &str = "INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','2025-01-01T00:00:00Z');
INSERT INTO profiles(id,workspace_id,label,fiat_currency,created_at) VALUES('p','w','Book','EUR','2025-01-01T00:00:00Z');
INSERT INTO settings(key,value) VALUES('context_workspace','w'),('context_profile','p');
INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('kraken','w','p','Kraken','kraken','2025-01-01T00:00:00Z');
INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,occurred_at,kind,fiat_currency,fiat_value_exact,created_at) VALUES
 ('buy1','w','p','kraken','f1','BTC','inbound',2000000000,0,'2025-03-05T10:00:00Z','buy','EUR','1000.00','2025-01-01T00:00:00Z'),
 ('buy2','w','p','kraken','f2','BTC','inbound',10000000000,0,'2025-03-12T10:00:00Z','buy','EUR','500.00','2025-01-01T00:00:00Z');";

const STATEMENT: &str = "Buchungsdatum;Empfänger;IBAN;Verwendungszweck;Bankreferenz;Betrag;Währung
03.03.2025;Sentinel Holder GmbH;AT61 1904 3002 3457 3201;Kraken deposit SENTINEL-REMIT-1;SENTINEL-REF-1;-1.000,00;EUR
10.03.2025;Sentinel Second Person;DE89 3704 0044 0532 0130 00;Kraken top-up SENTINEL-REMIT-2;SENTINEL-REF-2;-500,00;EUR
";

const SENTINELS: &[&str] = &[
    "Sentinel Holder",
    "Sentinel Second",
    "SENTINEL-REMIT",
    "SENTINEL-REF",
    "AT611904300234573201",
    "1904 3002",
    "DE89370400440532013000",
];

fn serve(sandbox: &Sandbox, messages: &[Value]) -> Vec<String> {
    let root = sandbox.root.to_string_lossy().into_owned();
    let mut command = sandbox.command();
    command
        .args([
            "--data-root",
            &root,
            "mcp",
            "serve",
            "--workspace",
            "w",
            "--profile",
            "p",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let stdout = BufReader::new(child.stdout.take().unwrap());
    for message in messages {
        stdin.write_all(message.to_string().as_bytes()).unwrap();
        stdin.write_all(b"\n").unwrap();
    }
    drop(stdin);
    let lines: Vec<String> = stdout.lines().map(Result::unwrap).collect();
    assert!(child.wait().unwrap().success());
    lines
}

fn mcp_ready(sandbox: &mut Sandbox) {
    use std::os::unix::fs::PermissionsExt;
    let runtime = sandbox.path("rt");
    std::fs::create_dir_all(&runtime).unwrap();
    std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700)).unwrap();
    let access = sandbox.path("agents.json");
    std::fs::write(
        &access,
        r#"{"agent_access": "full", "ai_features_enabled": null, "grant": "accounting_decisions", "mcp_enabled": true, "schema_version": 1}"#,
    )
    .unwrap();
    std::fs::set_permissions(&access, std::fs::Permissions::from_mode(0o600)).unwrap();
    sandbox
        .set(
            "KASSIBER_OPERATOR_RUNTIME_DIR",
            runtime.to_string_lossy().into_owned(),
        )
        .set("KASSIBER_OPERATOR_ALLOW_TEST_RUNTIME_DIR", "1")
        .set("KASSIBER_TEST_NO_EGRESS", "strict")
        .set("KASSIBER_RUST_TEST_REPORT_TIME", "2026-03-04T05:06:07Z");
}

#[test]
fn every_tool_that_can_carry_bank_evidence_projects_it() {
    let mut sandbox = Sandbox::book(BOOK);
    mcp_ready(&mut sandbox);
    // The file is named after the account's IBAN: the name is never kept.
    let file = sandbox.path("statement_AT611904300234573201.csv");
    std::fs::write(&file, STATEMENT).unwrap();
    let import = [
        "documents",
        "import-statement",
        "--file",
        file.to_str().unwrap(),
        "--account",
        "AT611904300234573201",
    ];
    let imported = sandbox.machine(&import).json();
    assert_eq!(imported["data"]["lines_new"], 2, "{imported}");
    let names =
        sandbox.query_strings("SELECT coalesce(original_filename,'')||label FROM attachments");
    assert!(!names.concat().contains("1904300234"), "{names:?}");
    let listed = sandbox
        .machine(&["source-funds", "bank-lines", "list", "--direction", "out"])
        .json();
    // Each leaf answers under its own kind, as `commands describe` advertises.
    assert_eq!(listed["kind"], "source-funds.bank-lines.list", "{listed}");
    let first = listed["data"]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["amount"] == "-1000.00")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let accepted = sandbox
        .machine(&[
            "source-funds",
            "bank-lines",
            "accept",
            "--line",
            &first,
            "--transaction",
            "buy1",
        ])
        .json();
    assert_eq!(accepted["data"]["state"], "accepted", "{accepted}");
    assert_eq!(accepted["kind"], "source-funds.bank-lines.accept");
    // The CLI is the user's own terminal: it shows the counterparty and the
    // bank reference, with IBANs masked.
    let report = sandbox
        .machine(&["reports", "source-funds", "--target-transaction", "buy1"])
        .text();
    assert!(
        report.contains("Sentinel Holder GmbH") && report.contains("SENTINEL-REF-1"),
        "{report}"
    );
    assert!(
        report.contains("AT** **** **** **** 3201") && !report.contains("AT611904300234573201"),
        "{report}"
    );

    let meta = json!({"io.modelcontextprotocol/clientCapabilities": {}, "io.modelcontextprotocol/protocolVersion": "2026-07-28"});
    let call = |id: &str, name: &str, arguments: Value| json!({"id": id, "jsonrpc": "2.0", "method": "tools/call", "params": {"_meta": meta, "name": name, "arguments": arguments}});
    let tools = [
        (
            "preview",
            "source_funds_preview",
            json!({"target_transaction": "buy1"}),
        ),
        (
            "context",
            "source_funds_review_context",
            json!({"target_transaction": "buy1"}),
        ),
        ("suggest", "source_funds_bank_lines_suggest", json!({})),
        ("sources", "source_funds_sources_list", json!({})),
        ("links", "source_funds_links_list", json!({})),
        ("attachments", "attachments_list", json!({})),
        ("evidence", "source_funds_evidence_list", json!({})),
        (
            "audit",
            "audit_evidence_summary",
            json!({"transaction": "buy1"}),
        ),
        ("documents", "documents_list", json!({})),
    ];
    let mut messages = vec![
        json!({"id": "init", "jsonrpc": "2.0", "method": "initialize", "params": {"capabilities": {}, "protocolVersion": "2025-06-18"}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    ];
    messages.extend(
        tools
            .iter()
            .map(|(id, name, args)| call(id, name, args.clone())),
    );
    let lines = serve(&sandbox, &messages);
    for (id, name, _) in &tools {
        let answer = lines
            .iter()
            .find(|l| l.contains(&format!("\"id\":\"{id}\"")))
            .unwrap_or_else(|| panic!("{name}: no answer in {lines:?}"));
        assert!(!answer.contains("\"isError\":true"), "{name}: {answer}");
        for sentinel in SENTINELS {
            assert!(
                !answer.contains(sentinel),
                "{name} leaked {sentinel}: {answer}"
            );
        }
        if *id == "preview" || *id == "context" {
            assert!(
                answer.contains("bank_evidence") && answer.contains("AT** **** **** **** 3201"),
                "{name}: {answer}"
            );
        }
        if *id == "suggest" {
            assert!(
                answer.contains("-500.00") && answer.contains("Kraken"),
                "{name}: {answer}"
            );
        }
    }
}

#[path = "bank_statements/history.rs"]
mod history;

const P2P_BOOK: &str = r#"
INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
 VALUES('btc','w','p','PRIVATE-WALLET','custom','{"private":"SENTINEL-CONFIG"}','2025'),
       ('ln','w','p','LN','lnd','{}','2025');
INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,amount_includes_fee,occurred_at,kind,created_at) VALUES
 ('receipt','w','p','btc','fa','BTC','inbound',2000000000,0,0,'2025-03-03T11:00:00Z','deposit','2025'),
 ('decoy','w','p','ln','fb','BTC','inbound',2010000000,0,0,'2025-03-03T11:01:00Z',NULL,'2025'),
 ('typo','w','p','btc','fc','BTC','inbound',200000000,0,0,'2025-03-03T11:02:00Z','deposit','2025'),
 ('hidden','w','p','btc','fd','LBTC','inbound',0,0,0,'2025-03-03T11:03:00Z','deposit','2025'),
 ('sale','w','p','btc','fe','BTC','outbound',2000001000,1000,1,'2025-03-03T11:04:00Z','withdrawal','2025');
INSERT INTO rates_cache(pair,timestamp,rate,rate_exact,source,fetched_at,granularity) VALUES
 ('BTC-EUR','2025-03-03T10:59:00Z',47001,'47000','manual','2025','minute'),
 ('BTC-EUR','2025-03-03T11:59:00Z',60000,'60000','manual','2025','minute');"#;

fn movement<'a>(data: &'a Value, id: &str) -> &'a Value {
    data["movements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["transaction_id"] == id)
        .unwrap()
}

#[test]
fn p2p_is_a_transient_scoped_comparison_across_cli_daemon_and_mcp() {
    let mut sandbox = Sandbox::book(&format!("{BOOK}{P2P_BOOK}"));
    mcp_ready(&mut sandbox);
    let args = [
        "source-funds",
        "bank-lines",
        "p2p",
        "--amount",
        "-1000",
        "--booking-date",
        "2025-03-03",
        "--currency",
        "EUR",
        "--days",
        "0",
    ];
    let result = sandbox.machine(&args).json();
    assert_eq!(result["kind"], "source-funds.bank-lines.p2p", "{result}");
    let data = &result["data"];
    assert_eq!(data["candidate_count"], 2, "{result}");
    let receipt = movement(data, "receipt");
    assert_eq!(receipt["implied_rate"], "50000.00");
    assert_eq!(receipt["premium_percent"], "6.38");
    assert_eq!(receipt["benchmark"]["source"], "manual");
    assert_eq!(receipt["benchmark"]["quality"], "manual");
    assert_eq!(movement(data, "decoy")["rail"], "lightning");
    assert_eq!(movement(data, "typo")["reasons"], json!(["extreme_price"]));
    assert_eq!(movement(data, "hidden")["principal_msat"], Value::Null);
    assert_eq!(movement(data, "hidden")["candidate"], false);
    let input = json!({"amount":"-1000","booking_date":"2025-03-03","currency":"EUR","days":0});
    let daemon = sandbox.daemon(&[
        json!({"request_id":"compare","kind":"ui.source_funds.bank_lines.p2p","args":input}),
    ]);
    let response: Value = serde_json::from_str(&daemon[0]).unwrap();
    assert_eq!(&response["data"], data, "{daemon:?}");

    let estimate = json!({"estimate":"sell","booking_date":"2025-03-08","currency":"EUR","days":7});
    let result = sandbox
        .machine(&[
            "source-funds",
            "bank-lines",
            "p2p",
            "--estimate",
            "sell",
            "--booking-date",
            "2025-03-08",
            "--currency",
            "EUR",
            "--days",
            "7",
        ])
        .json();
    let daemon = sandbox.daemon(&[
        json!({"request_id":"estimate","kind":"ui.source_funds.bank_lines.p2p","args":estimate}),
    ]);
    let response: Value = serde_json::from_str(&daemon[0]).unwrap();
    assert_eq!(response["data"], result["data"]);
    assert_eq!(response["data"]["candidate_count"], 1, "{result}");
    assert_eq!(response["data"]["payment"], Value::Null);
    let sale = movement(&response["data"], "sale");
    assert_eq!(sale["estimated_market_value"], "940.00");
    assert_eq!(sale["fee_msat"], "1000");
    assert_eq!(sale["premium_percent"], Value::Null);
    assert_eq!(sale["implied_rate"], Value::Null);

    let file = sandbox.path("SENTINEL-FILE.csv");
    std::fs::write(
        &file,
        STATEMENT
            .replace("-500,00", "-1.000,00")
            .replace("10.03.", "03.03."),
    )
    .unwrap();
    let selected = sandbox
        .machine(&[
            "source-funds",
            "bank-lines",
            "p2p",
            "--file",
            file.to_str().unwrap(),
            "--row",
            "2",
            "--days",
            "0",
        ])
        .json();
    assert_eq!(selected["data"]["competing_payments"], 1, "{selected}");
    assert_eq!(selected["data"]["movements"], data["movements"]);
    assert!(!selected.to_string().contains("SENTINEL"));
    assert!(sandbox
        .query_strings("SELECT id FROM attachments")
        .is_empty());
    assert!(sandbox
        .query_strings("SELECT name FROM sqlite_master WHERE name LIKE 'bank_statement%'")
        .is_empty());

    let meta = json!({"io.modelcontextprotocol/clientCapabilities": {}, "io.modelcontextprotocol/protocolVersion": "2026-07-28"});
    let call = |id: &str, arguments: Value| json!({"id":id,"jsonrpc":"2.0","method":"tools/call","params":{"_meta":meta,"name":"source_funds_bank_lines_p2p","arguments":arguments}});
    let answers = serve(
        &sandbox,
        &[
            json!({"id":"init","jsonrpc":"2.0","method":"initialize","params":{"capabilities":{},"protocolVersion":"2025-06-18"}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            call("ok", input),
            call("estimate", estimate),
            call("bad", json!({"file_path":file,"row":2})),
        ],
    );
    assert!(
        answers
            .iter()
            .any(|a| a.contains("estimated_market_value") && a.contains("940.00")),
        "{answers:?}"
    );
    assert!(
        answers
            .iter()
            .any(|a| a.contains("6.38") && a.contains("extreme_price")),
        "{answers:?}"
    );
    assert!(
        answers
            .iter()
            .any(|a| a.contains("\"bad\"")
                && (a.contains("error") || a.contains("\"isError\":true"))),
        "{answers:?}"
    );
    assert!(!answers.concat().contains("SENTINEL"));
    assert!(!answers.concat().contains("PRIVATE-WALLET"));

    sandbox.sql("DELETE FROM rates_cache");
    let mut sale = args;
    sale[4] = "1000";
    let result = sandbox.machine(&sale).json();
    let row = movement(&result["data"], "sale");
    assert_eq!(row["principal_msat"], "2000000000");
    assert_eq!(row["fee_msat"], "1000");
    assert_eq!(row["implied_rate"], "50000.00");
    assert_eq!(row["premium_percent"], Value::Null);
    assert_eq!(row["reasons"], json!(["no_benchmark"]));
}

fn request(book: &Sandbox, kind: &str, args: Value) -> Value {
    let output = book.daemon(&[json!({"request_id":"p2p","kind":kind,"args":args})]);
    serde_json::from_str(&output[0]).unwrap()
}

fn review(book: &Sandbox, version: &Value, operations: Value) -> Value {
    let response = request(
        book,
        "ui.review.plan",
        json!({"operations":operations,"expected_input_version":version,"expected_scope":{"workspace_id":"w","profile_id":"p"}}),
    );
    assert!(response["data"]["digest"].is_string(), "{response}");
    response["data"].clone()
}

fn commit_review(book: &Sandbox, artifact: &Value, key: &str) -> Value {
    request(
        book,
        "ui.review.apply",
        json!({"artifact":artifact,"idempotency_key":key,"expected_scope":{"workspace_id":"w","profile_id":"p"}}),
    )
}

fn p2p_history(book: &Sandbox) -> Value {
    let result = book
        .machine(&["source-funds", "bank-lines", "p2p", "--history"])
        .json();
    assert!(result["data"]["trades"].is_array(), "{result}");
    result["data"].clone()
}

fn matches(book: &Sandbox) -> Value {
    let cli = book.machine(&["transfers", "list", "--economics"]).json();
    let daemon = request(
        book,
        "ui.transfers.list",
        json!({"economics":true,
        "expected_scope":{"workspace_id":"w","profile_id":"p"}}),
    );
    assert!(cli["data"]["events"].is_array(), "{cli}");
    assert_eq!(cli["data"], daemon["data"], "{daemon}");
    for private in [
        "SENTINEL",
        "PRIVATE-WALLET",
        "observation",
        "receipt_id",
        "retract_operation",
        "line_id",
    ] {
        assert!(!cli["data"].to_string().contains(private));
    }
    cli["data"].clone()
}

#[test]
fn p2p_estimate_is_retractable_and_never_a_price_or_a_payment() {
    let book = Sandbox::book(&format!("{BOOK}{P2P_BOOK}"));
    let preview = request(
        &book,
        "ui.source_funds.bank_lines.p2p",
        json!({"estimate":"sell","currency":"EUR","booking_date":"2025-03-03"}),
    );
    let op = &movement(&preview["data"], "sale")["operation"];
    let artifact = review(&book, &preview["data"]["input_version"], json!([op]));
    assert_eq!(artifact["before"], artifact["after"]);
    assert_eq!(p2p_history(&book)["trades"], json!([]));
    let saved = commit_review(&book, &artifact, "estimate");
    assert!(saved["data"]["id"].is_string(), "{saved}");
    let history = p2p_history(&book);
    assert_eq!(
        history["trades"][0]["estimated_market_value"], "940.00",
        "{history}"
    );
    assert!(history["trades"][0]["amount"].is_null());
    assert_eq!(history["annual"][0]["estimate_count"], 1);
    let activity = matches(&book);
    let sale = activity["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["transaction_id"] == "sale")
        .unwrap();
    assert_eq!(sale["estimated"], true);
    assert!(sale["payment"].is_null() && sale["effective_rate"].is_null());
    assert_eq!(sale["market_value"], "940");
    assert_eq!(history["annual"][0]["count"], 0);
    assert_eq!(book.query_strings("SELECT id FROM transactions WHERE id='sale' AND kind_override IS NULL AND fiat_value_exact IS NULL"),["sale"]);
    let undo = review(
        &book,
        &history["input_version"],
        json!([history["trades"][0]["retract_operation"]]),
    );
    assert!(commit_review(&book, &undo, "undo")["data"]["id"].is_string());
    assert_eq!(matches(&book)["total"], 2);
    assert_eq!(p2p_history(&book)["trades"], json!([]));
    assert!(commit_review(&book, &artifact, "stale")["data"]["id"].is_null());
}

#[test]
fn p2p_sale_prices_only_known_principal_and_only_the_current_booking_can_be_undone() {
    let book = Sandbox::book(&format!("{BOOK}{P2P_BOOK}"));
    let compare = || {
        request(
            &book,
            "ui.source_funds.bank_lines.p2p",
            json!({"amount":"1000","currency":"EUR","booking_date":"2025-03-03"}),
        )["data"]
            .clone()
    };
    let book_sale = |key| {
        let data = compare();
        let sale = movement(&data, "sale");
        assert_eq!(sale["principal_msat"], "2000000000");
        assert_eq!(sale["implied_rate"], "50000.00");
        let plan = review(&book, &data["input_version"], json!([sale["operation"]]));
        let saved = commit_review(&book, &plan, key);
        assert_eq!(
            book.query_strings("SELECT fiat_value_exact FROM transactions WHERE id='sale' AND CAST(fiat_rate_exact AS NUMERIC)=50000 AND kind_override='sell'"),
            ["1000.00"],
            "{saved}"
        );
        saved["data"]["operations"][0]["result"]["history_event_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let undo = |event: &str| {
        book.machine(&[
            "metadata",
            "records",
            "history",
            "revert",
            "--transaction",
            "sale",
            "--event",
            event,
        ])
        .json()
    };
    let first = book_sale("folded");
    assert_eq!(undo(&first)["data"]["updated"], true);
    assert_eq!(
        book.query_strings("SELECT id FROM transactions WHERE id='sale' AND amount=2000001000 AND fee=1000 AND amount_includes_fee=1 AND kind='withdrawal' AND kind_override IS NULL AND fiat_rate_exact IS NULL AND fiat_value_exact IS NULL"),
        ["sale"]
    );
    let second = book_sale("same-payment");
    assert_ne!(undo(&first)["data"]["updated"], true);
    assert_eq!(compare()["payment_used"], true);
    assert_eq!(undo(&second)["data"]["updated"], true);
    book.sql("UPDATE transactions SET fee=0 WHERE id='sale'");
    let data = compare();
    assert!(movement(&data, "sale")["operation"].is_null());
    book.sql(
        "UPDATE transactions SET amount=2000000000,fee=1000,amount_includes_fee=0 WHERE id='sale'",
    );
    let separate = book_sale("separate");
    book.sql("UPDATE transactions SET fee=2000 WHERE id='sale'");
    assert_ne!(undo(&separate)["data"]["updated"], true);
    assert_eq!(compare()["payment_used"], true);
    book.sql("UPDATE transactions SET fee=1000 WHERE id='sale'");
    assert_eq!(undo(&separate)["data"]["updated"], true);
    book.sql("UPDATE transactions SET pricing_source_kind='exchange_execution',fiat_value_exact='999' WHERE id='sale'");
    assert!(movement(&compare(), "sale")["operation"].is_null());
    for source in ["'generic_import'", "'wallet_export'", "NULL"] {
        book.sql(&format!(
            "UPDATE transactions SET pricing_source_kind={source} WHERE id='sale'"
        ));
        let data = compare();
        let sale = movement(&data, "sale");
        assert!(sale["operation"].is_null());
        assert!(sale["reasons"]
            .as_array()
            .unwrap()
            .contains(&json!("existing_price")));
    }
}

#[test]
fn p2p_individual_confirmation_binds_the_manual_price_it_replaces() {
    let book = Sandbox::book(&format!("{BOOK}{P2P_BOOK}"));
    let compare = || {
        request(
            &book,
            "ui.source_funds.bank_lines.p2p",
            json!({"amount":"1000","currency":"EUR","booking_date":"2025-03-03"}),
        )["data"]
            .clone()
    };
    let plan = || {
        let data = compare();
        let op = &movement(&data, "sale")["operation"];
        review(&book, &data["input_version"], json!([op]))
    };
    let before = plan();
    book.sql("UPDATE transactions SET pricing_source_kind='manual_override',fiat_value_exact='941.00',fiat_currency='EUR' WHERE id='sale'");
    assert!(commit_review(&book, &before, "new-price")["data"]["id"].is_null());
    let confirmed = plan();
    assert_eq!(
        confirmed["operations"][0]["trade"]["replace_manual_price"]["total"],
        "941.00"
    );
    book.sql("UPDATE transactions SET fiat_value_exact='942.00' WHERE id='sale'");
    assert!(commit_review(&book, &confirmed, "different-price")["data"]["id"].is_null());
    assert_eq!(
        book.query_strings(
            "SELECT fiat_value_exact FROM transactions WHERE id='sale' AND kind_override IS NULL"
        ),
        ["942.00"]
    );
    assert!(commit_review(&book, &plan(), "reviewed-price")["data"]["id"].is_string());
    assert_eq!(
        book.query_strings(
            "SELECT fiat_value_exact FROM transactions WHERE id='sale' AND kind_override='sell'"
        ),
        ["1000.00"]
    );
}

#[test]
fn p2p_batch_books_actual_fiat_once_and_rechecks_evidence() {
    let book = Sandbox::book(&format!("{BOOK}{P2P_BOOK}"));
    let buy = json!({"amount":"-1000","currency":"EUR","booking_date":"2025-03-03"});
    let sell = json!({"amount":"1000","currency":"EUR","booking_date":"2025-03-03"});
    let batch = |payments: Value| {
        book.machine(&[
            "source-funds",
            "bank-lines",
            "p2p",
            "--payments",
            &payments.to_string(),
        ])
        .json()["data"]
            .clone()
    };
    let repeated = batch(json!([buy, sell, sell]));
    assert!(
        repeated["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["status"] == "ambiguous" && r["movement"].is_null()),
        "{repeated}"
    );
    book.sql("UPDATE transactions SET excluded=1 WHERE id='decoy'; UPDATE transactions SET pricing_source_kind='fmv_provider',fiat_value_exact='940',fiat_currency='EUR' WHERE id='receipt'");
    let data = batch(json!([buy, sell]));
    let mut ops = Vec::new();
    for row in data["results"].as_array().unwrap() {
        assert_eq!(row["status"], "unique", "{row}");
        let mut op = row["movement"]["operation"].clone();
        op["platform"] = json!("cash");
        ops.push(op);
    }
    let artifact = review(&book, &data["input_version"], json!(ops));
    for source in ["wallet_export", "generic_import", "manual_override"] {
        book.sql(&format!(
            "UPDATE transactions SET pricing_source_kind='{source}',fiat_value_exact='997.00',fiat_currency='EUR' WHERE id='sale'"
        ));
        assert!(commit_review(&book, &artifact, source)["data"]["id"].is_null());
        assert!(book
            .query_strings("SELECT id FROM transactions WHERE kind_override IS NOT NULL")
            .is_empty());
        assert_eq!(
            book.query_strings("SELECT fiat_value_exact FROM transactions WHERE id='sale'"),
            ["997.00"]
        );
        assert!(p2p_history(&book)["trades"].as_array().unwrap().is_empty());
    }
    book.sql("UPDATE transactions SET pricing_source_kind=NULL,fiat_value_exact=NULL,fiat_currency=NULL WHERE id='sale'");
    book.sql("UPDATE rates_cache SET rate_exact='47001' WHERE rate_exact='47000'");
    assert!(commit_review(&book, &artifact, "changed")["data"]["id"].is_null());
    assert!(book
        .query_strings("SELECT id FROM transactions WHERE kind_override IS NOT NULL")
        .is_empty());
    book.sql("UPDATE rates_cache SET rate_exact='47000' WHERE rate_exact='47001'");
    let saved = commit_review(&book, &artifact, "actual");
    assert!(saved["data"]["id"].is_string(), "{saved}");
    assert_eq!(
        commit_review(&book, &artifact, "actual")["data"],
        saved["data"]
    );
    assert_eq!(book.query_strings("SELECT kind_override || ':' || fiat_value_exact FROM transactions WHERE pricing_method='p2p_payment' ORDER BY id"),["buy:1000.00","sell:1000.00"]);
    let history = p2p_history(&book);
    assert_eq!(history["annual"].as_array().unwrap().len(), 2, "{history}");
    let activity = matches(&book);
    assert_eq!(activity["total"], 4, "{activity}");
    let trades: Vec<_> = activity["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["p2p"] == true)
        .collect();
    assert_eq!(trades.len(), 2);
    assert!(trades
        .iter()
        .all(|v| v["payment"] == "1000" && v["effective_premium_pct"] == "6.38"));
    for group in history["annual"].as_array().unwrap() {
        assert_eq!(group["average_premium_percent"], "6.38");
        assert_eq!(group["platform"], "cash");
    }
    assert_eq!(
        request(&book, "ui.source_funds.bank_lines.p2p", buy.clone())["data"]["payment_used"],
        true
    );
    let event = saved["data"]["operations"][0]["result"]["history_event_id"]
        .as_str()
        .unwrap();
    let partial = book
        .machine(&[
            "metadata",
            "records",
            "history",
            "revert",
            "--transaction",
            "receipt",
            "--event",
            event,
            "--field",
            "pricing_method",
        ])
        .json();
    assert_ne!(partial["data"]["updated"], true);
    assert_eq!(
        request(&book, "ui.source_funds.bank_lines.p2p", buy.clone())["data"]["payment_used"],
        true
    );
    let undo = book
        .machine(&[
            "metadata",
            "records",
            "history",
            "revert",
            "--transaction",
            "receipt",
            "--event",
            event,
        ])
        .json();
    assert_eq!(
        p2p_history(&book)["trades"].as_array().unwrap().len(),
        1,
        "{undo}"
    );
    assert_eq!(
        request(&book, "ui.source_funds.bank_lines.p2p", buy)["data"]["payment_used"],
        false
    );
    let reversal = undo["data"]["history_event_id"].as_str().unwrap();
    let edits = book
        .machine(&[
            "metadata",
            "records",
            "history",
            "list",
            "--transaction",
            "receipt",
        ])
        .json();
    let events = edits["data"]["events"].as_array().unwrap();
    assert!(events
        .iter()
        .any(|e| e["id"] == event && e["revert_scope"] == "whole"));
    assert!(events
        .iter()
        .any(|e| e["id"] == reversal && e["revert_scope"] == "recompare"));
    let restored = book
        .machine(&[
            "metadata",
            "records",
            "history",
            "revert",
            "--transaction",
            "receipt",
            "--event",
            reversal,
        ])
        .json();
    assert_ne!(restored["data"]["updated"], true);
    assert_eq!(p2p_history(&book)["trades"].as_array().unwrap().len(), 1);
}

fn ai_request(book: &Sandbox, name: &str, args: Value, full: bool, consent: bool) -> Value {
    let mut state = json!({"provider_kind":"remote","provider_on_device":false,"scope_workspace_id":"w","scope_profile_id":"p","provider_full_access":full});
    if consent {
        state["consented_call_ids"] = json!(["test"]);
    }
    let result = request(
        book,
        "test.ai_tool",
        json!({"state":state,"call_id":"test","name":name,"arguments":args}),
    );
    serde_json::from_str(
        result["data"]["output"]
            .as_str()
            .unwrap_or_else(|| panic!("{result}")),
    )
    .unwrap()
}

#[test]
fn p2p_selector_expands_only_the_compared_trades_across_a_large_batch() {
    let book = Sandbox::book(&format!("{BOOK}{P2P_BOOK}"));
    book.sql("WITH RECURSIVE n(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM n WHERE i<249)
    INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,amount_includes_fee,occurred_at,kind,created_at)
    SELECT 'tx-'||i,'w','p','btc','bulk-'||i,'BTC','inbound',2000000000,0,0,date('2023-01-01', '+'||i||' days')||'T12:00:00Z','deposit','2023' FROM n;
    INSERT INTO rates_cache(pair,timestamp,rate,rate_exact,source,fetched_at,granularity)
    SELECT 'BTC-EUR',replace(occurred_at,'12:00','11:59'),47000,'47000','manual','2023','minute' FROM transactions WHERE id LIKE 'tx-%';");
    let payments: Vec<_> = book
        .query_strings(
            "SELECT date(occurred_at) FROM transactions WHERE id LIKE 'tx-%' ORDER BY occurred_at",
        )
        .into_iter()
        .map(|day| json!({"amount":"-1000","currency":"EUR","booking_date":day}))
        .collect();
    let result = request(
        &book,
        "ui.source_funds.bank_lines.p2p",
        json!({"days":0,"payments":payments}),
    );
    let data = &result["data"];
    assert_eq!(data["selected_count"], 250);
    let mut selector = json!({"type":"p2p_batch","platform":"peach","days":0,"payments":payments,"expected_fingerprint":data["expected_fingerprint"],"except_transaction_ids":["tx-100"]});
    let args = json!({"operations":[selector],"expected_input_version":data["input_version"]});
    assert_ne!(
        ai_request(&book, "ui_review_plan", args.clone(), false, false)["ok"],
        true
    );
    let plan = ai_request(&book, "ui_review_plan", args, true, false);
    assert_eq!(plan["ok"], true, "{plan}");
    let artifact = plan["envelope"]["data"].clone();
    assert_eq!(artifact["operations"].as_array().unwrap().len(), 249);
    assert!(artifact["operations"]
        .as_array()
        .unwrap()
        .iter()
        .all(|op| op["type"] == "p2p_trade" && op["transaction_id"] != "tx-100"));
    selector["expected_fingerprint"] = json!("changed");
    let stale = request(
        &book,
        "ui.review.plan",
        json!({"operations":[selector],"expected_input_version":data["input_version"]}),
    );
    assert!(stale["data"]["digest"].is_null());
    let apply = json!({"artifact":artifact,"idempotency_key":"large"});
    assert_ne!(
        ai_request(&book, "ui_review_apply", apply.clone(), true, false)["ok"],
        true
    );
    assert!(p2p_history(&book)["trades"].as_array().unwrap().is_empty());
    let saved = ai_request(&book, "ui_review_apply", apply, true, true);
    assert_eq!(saved["ok"], true, "{saved}");
    let history = p2p_history(&book);
    assert_eq!(history["annual"][0]["count"], 249);
    let page = matches(&book);
    assert_eq!(page["total"], 251);
    assert_eq!(page["next_offset"], 50);
    let group = page["annual"]
        .as_array()
        .unwrap()
        .iter()
        .position(|v| v["provider"] == "Peach")
        .unwrap();
    let last = request(
        &book,
        "ui.transfers.list",
        json!({"economics":true,"annual_index":group,"offset":248}),
    );
    assert_eq!(last["data"]["total"], 249);
    assert_eq!(last["data"]["events"].as_array().unwrap().len(), 1);
    assert_eq!(
        last["data"]["annual"][group]["average_premium_percent"],
        "6.38"
    );
    assert_eq!(history["annual"][0]["average_premium_percent"], "6.38");
    assert_eq!(
        book.query_strings(
            "SELECT id FROM transactions WHERE id LIKE 'tx-%' AND kind_override IS NULL"
        ),
        ["tx-100"]
    );
}

#[test]
fn p2p_confirmed_line_is_reserved_and_only_selected_facts_enter_the_receipt() {
    let book = Sandbox::book(&format!("{BOOK}{P2P_BOOK}"));
    let file = book.path("SENTINEL.csv");
    std::fs::write(&file, STATEMENT).unwrap();
    let imported = book
        .machine(&[
            "documents",
            "import-statement",
            "--file",
            file.to_str().unwrap(),
            "--account",
            "AT611904300234573201",
        ])
        .json();
    assert_eq!(imported["data"]["lines_new"], 2);
    let line =
        &book.query_strings("SELECT id FROM bank_statement_lines WHERE amount='-1000.00'")[0];
    let compared = ai_request(
        &book,
        "ui_source_funds_bank_lines_p2p",
        json!({"line_id":line}),
        true,
        false,
    );
    assert_eq!(compared["ok"], true, "{compared}");
    let data = &compared["envelope"]["data"];
    let op = &movement(data, "receipt")["operation"];
    let plan = ai_request(
        &book,
        "ui_review_plan",
        json!({"operations":[op],"expected_input_version":data["input_version"]}),
        true,
        false,
    );
    assert_eq!(plan["ok"], true, "{plan}");
    let artifact = &plan["envelope"]["data"];
    let original = book.query_strings("SELECT id FROM bank_statement_lines WHERE amount='-500.00'");
    book.sql("UPDATE bank_statement_lines SET amount='-999.00' WHERE amount='-1000.00'");
    assert!(commit_review(&book, artifact, "altered")["data"]["id"].is_null());
    book.sql("UPDATE bank_statement_lines SET amount='-1000.00' WHERE amount='-999.00'");
    let saved = commit_review(&book, artifact, "chosen");
    assert_eq!(saved["data"]["status"], "verified", "{saved}");
    let receipt = book
        .query_strings("SELECT receipt_json FROM review_workflow_receipts")
        .join("");
    assert!(receipt.contains(line));
    assert!(!receipt.contains(&original[0]));
    let history = ai_request(
        &book,
        "ui_source_funds_bank_lines_p2p",
        json!({"history":true}),
        true,
        false,
    );
    assert_eq!(
        history["envelope"]["data"]["trades"][0]["line_id"], *line,
        "{history}"
    );
    for data in [receipt, history.to_string(), compared.to_string()] {
        for raw in SENTINELS {
            assert!(!data.contains(raw));
        }
    }
    let reuse = book
        .machine(&[
            "source-funds",
            "bank-lines",
            "accept",
            "--line",
            line,
            "--transaction",
            "buy1",
        ])
        .json();
    assert_ne!(reuse["data"]["state"], "accepted");
}

#[test]
fn p2p_automatic_selection_checks_the_unrounded_premium() {
    let book = Sandbox::book(&format!("{BOOK}{P2P_BOOK}"));
    for (paid, count) in [("1128", 1), ("1128.01", 0), ("752", 1), ("751.99", 0)] {
        let response = request(
            &book,
            "ui.source_funds.bank_lines.p2p",
            json!({"payments":[{"amount":paid,"currency":"EUR","booking_date":"2025-03-03"}]}),
        );
        assert_eq!(response["data"]["selected_count"], count, "{response}");
    }
}

#[test]
fn p2p_bulk_does_not_replace_owner_prices_or_assume_an_overflow_has_no_competitors() {
    let book = Sandbox::book(&format!("{BOOK}{P2P_BOOK}"));
    let sell = json!({"amount":"940","currency":"EUR","booking_date":"2025-03-03"});
    let compare = |items: Value| {
        request(
            &book,
            "ui.source_funds.bank_lines.p2p",
            json!({"payments":items,"days":3}),
        )["data"]
            .clone()
    };
    book.sql("UPDATE transactions SET pricing_source_kind='manual_override',fiat_value_exact='941.00',fiat_currency='EUR' WHERE id='sale'");
    assert_eq!(compare(json!([sell]))["selected_count"], 0);
    book.sql("UPDATE transactions SET pricing_source_kind='fmv_provider' WHERE id='sale';
      WITH RECURSIVE n(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM n WHERE i<200)
      INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,amount_includes_fee,occurred_at,kind,created_at)
      SELECT 'other-'||i,'w','p','btc','bulk-'||i,'BTC','outbound',2000000000,0,0,'2025-03-08T11:00:00Z','withdrawal','2025' FROM n");
    assert_eq!(compare(json!([sell]))["selected_count"], 1);
    let both = compare(json!([sell,{"amount":"950","currency":"EUR","booking_date":"2025-03-06"}]));
    assert_eq!(both["results"][1]["status"], "unavailable");
    assert_eq!(both["results"][0]["status"], "ambiguous");
    assert_eq!(both["selected_count"], 0);
}

#[test]
fn p2p_unsplit_debits_offer_no_sale_booking_or_estimate() {
    for evidence in [
        r#"UPDATE transactions SET raw_json='{"_kassiber_fee_included":true}' WHERE id='sale'"#,
        r#"UPDATE transactions SET raw_json='{"component":{"fee_attribution":"implicit_wallet_delta"}}' WHERE id='sale'"#,
        "INSERT INTO chain_observation_provenance(transaction_id,workspace_id,profile_id,wallet_id,
         authority_version,observer_ids_json,observer_kinds_json,chain,network,application_revision,
         graph_hash,quantity_hash,fee_attribution,observed_at,updated_at)
         VALUES('sale','w','p','btc',1,'[]','[]','bitcoin','main','test','graph','amount','implicit_wallet_delta','fixed','fixed')",
    ] {
        let book = Sandbox::book(&format!("{BOOK}{P2P_BOOK}"));
        book.sql("UPDATE transactions SET amount_includes_fee=0,fee=0 WHERE id='sale'");
        book.sql(evidence);
        let payment = json!({"amount":"1000","currency":"EUR","booking_date":"2025-03-03"});
        let compare = |args| request(&book, "ui.source_funds.bank_lines.p2p", args)["data"].clone();
        for args in [
            payment.clone(),
            json!({"estimate":"sell","currency":"EUR","booking_date":"2025-03-03"}),
        ] {
            let data = compare(args);
            let sale = movement(&data, "sale");
            assert_eq!(sale["candidate"], false);
            assert!(sale["reasons"].as_array().unwrap().contains(&json!("unknown_amount")));
            for field in ["principal_msat","fee_msat","implied_rate","estimated_market_value","operation"] {
                assert!(sale[field].is_null(), "{field}");
            }
        }
        let batch = compare(json!({"payments":[payment]}));
        assert_eq!(batch["selected_count"], 0);
    }
}

#[test]
fn p2p_only_a_checked_reversal_releases_the_payment_and_release_is_final() {
    for reverse in [false, true] {
        let book = Sandbox::book(&format!("{BOOK}{P2P_BOOK}"));
        let compare = || {
            request(
                &book,
                "ui.source_funds.bank_lines.p2p",
                json!({"amount":"1000","currency":"EUR","booking_date":"2025-03-03"}),
            )["data"]
                .clone()
        };
        let data = compare();
        let sale = movement(&data, "sale");
        let plan = review(&book, &data["input_version"], json!([sale["operation"]]));
        let saved = commit_review(&book, &plan, "release");
        let event = &saved["data"]["operations"][0]["result"]["history_event_id"];
        assert!(event.is_string());
        if reverse {
            let undo = request(
                &book,
                "ui.transactions.history.revert",
                json!({
                    "transaction":"sale","event":event,"check_pricing_revision":"complete",
                    "expected_scope":{"workspace_id":"w","profile_id":"p"}
                }),
            );
            assert_eq!(undo["data"]["updated"], true, "{undo}");
        }
        let edit = request(
            &book,
            "ui.transactions.metadata.update",
            json!({
                "transaction":"sale","kind":if reverse {"sell"} else {"spend"},
                "pricing_source_kind":"manual_override","fiat_rate":"60000","fiat_currency":"EUR",
                "expected_scope":{"workspace_id":"w","profile_id":"p"}
            }),
        );
        assert!(edit["data"]["history_event_id"].is_string(), "{edit}");
        assert_eq!(compare()["payment_used"], !reverse);
        assert!(p2p_history(&book)["trades"].as_array().unwrap().is_empty());
    }
}
