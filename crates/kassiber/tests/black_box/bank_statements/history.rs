//! The same local activity through the CLI, desktop daemon, Assistant and MCP.
use super::*;

fn request(book: &Sandbox, kind: &str, args: Value) -> Value {
    let output = book.daemon(&[json!({"request_id":"history","kind":kind,"args":args})]);
    serde_json::from_str(&output[0]).unwrap()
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
fn economics_route_is_the_same_local_lead_through_cli_daemon_ai_and_mcp() {
    let mut book = Sandbox::book(BOOK);
    mcp_ready(&mut book);
    book.sql("UPDATE wallets SET label='PRIVATE-WALLET';
      INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,occurred_at,kind,raw_json,created_at) VALUES
      ('sale1','w','p','kraken','s1','BTC','outbound',1200000000,0,'2025-03-05T11:00:00Z','sell','{\"label\":\"SENTINEL\"}','2025-01-01'),
      ('sale2','w','p','kraken','s2','BTC','outbound',800000000,0,'2025-03-05T12:00:00Z','sell','{}','2025-01-01');");
    let page = matches(&book);
    assert_eq!(
        page["routes"][0]["steps"][0]["next"],
        json!(["trade:sale1", "trade:sale2"])
    );
    let args = json!({"economics":true});
    let ai = ai_request(&book, "ui_transfers_list", args.clone(), true, false);
    assert_eq!(ai["envelope"]["data"]["routes"], page["routes"], "{ai}");
    let snapshot = page["snapshot"].as_str().unwrap();
    assert!(!snapshot.is_empty());
    assert_eq!(ai["envelope"]["data"]["snapshot"], snapshot);
    let annual = book
        .machine(&[
            "transfers",
            "list",
            "--economics",
            "--annual-index",
            "0",
            "--limit",
            "1",
        ])
        .json();
    assert_eq!(annual["data"]["snapshot"], snapshot);
    let meta = json!({"io.modelcontextprotocol/clientCapabilities": {}, "io.modelcontextprotocol/protocolVersion": "2026-07-28"});
    let answers = serve(
        &book,
        &[
            json!({"id":"init","jsonrpc":"2.0","method":"initialize","params":{"capabilities":{},"protocolVersion":"2025-06-18"}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"id":"flow","jsonrpc":"2.0","method":"tools/call","params":{"_meta":meta,"name":"transfers_list","arguments":args}}),
        ],
    );
    assert!(
        answers.iter().any(|a| a.contains("branched")
            && a.contains(snapshot)
            && a.contains("trade:sale2")
            && a.contains("trade:buy1")),
        "{answers:?}"
    );
    for private in ["PRIVATE-WALLET", "SENTINEL"] {
        assert!(!ai.to_string().contains(private));
        assert!(answers.iter().all(|a| !a.contains(private)));
    }
}

#[test]
fn economics_missing_wallet_is_a_redacted_local_lead_on_all_surfaces() {
    let mut book = Sandbox::book(BOOK);
    mcp_ready(&mut book);
    let (a, b, c) = ("a".repeat(64), "b".repeat(64), "c".repeat(64));
    let payload = |hash: &str, prev: &str, sats: u32| {
        json!({
            "txid":hash,"network":"main","chain":"bitcoin","label":"SENTINEL",
            "vin":[{"txid":prev,"vout":0}],
            "vout":[{"n":0,"value":sats,"scriptpubkey":format!("0014{sats:040x}")}]
        })
    };
    let send = payload(&a, &"f".repeat(64), 997000);
    let middle = payload(&b, &a, 996000);
    let recv = payload(&c, &b, 987000);
    book.sql(&format!("INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES
        ('left','w','p','PRIVATE-WALLET-1','custom','2025-01-01'),('right','w','p','PRIVATE-WALLET-2','custom','2025-01-01');
        INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,occurred_at,kind,external_id,external_id_kind,raw_json,created_at) VALUES
        ('from-left','w','p','left','s','BTC','outbound',997000000,0,'2025-04-01T10:00:00Z','withdrawal','{a}','txid','{send}','2025-04-01'),
        ('to-right','w','p','right','r','BTC','inbound',987000000,0,'2025-10-01T10:00:00Z','deposit','{c}','txid','{recv}','2025-10-01');
        INSERT INTO chain_analysis_observations(profile_id,chain,network,txid,payload_json,source_name,observed_at) VALUES
        ('p','bitcoin','main','{b}','{middle}','SENTINEL','2025-06-01');"));
    let page = matches(&book);
    assert_eq!(page["wallet_search"]["found"], 1, "{page}");
    let path = &page["events"][0];
    assert_eq!(path["kind"], "wallet_path");
    assert_eq!(
        path["balances_msat"],
        json!(["997000000", "996000000", "987000000"])
    );
    let args = json!({"economics":true});
    let ai = ai_request(&book, "ui_transfers_list", args.clone(), true, false);
    assert_eq!(&ai["envelope"]["data"]["events"][0], path, "{ai}");
    let meta = json!({"io.modelcontextprotocol/clientCapabilities": {}, "io.modelcontextprotocol/protocolVersion": "2026-07-28"});
    let answers = serve(
        &book,
        &[
            json!({"id":"init","jsonrpc":"2.0","method":"initialize","params":{"capabilities":{},"protocolVersion":"2025-06-18"}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"id":"path","jsonrpc":"2.0","method":"tools/call","params":{"_meta":meta,"name":"transfers_list","arguments":args}}),
        ],
    );
    assert!(
        answers.iter().any(|answer| answer.contains("wallet_path")
            && answer.contains("996000000")
            && answer.contains("possible")),
        "{answers:?}"
    );
    for private in [
        a.as_str(),
        b.as_str(),
        c.as_str(),
        "001400000000",
        "SENTINEL",
        "PRIVATE-WALLET",
    ] {
        assert!(!page.to_string().contains(private));
        assert!(!ai.to_string().contains(private));
        assert!(answers.iter().all(|a| !a.contains(private)));
    }
}

#[test]
fn timeline_pages_are_scoped_redacted_and_local() {
    let mut book = Sandbox::book(BOOK);
    mcp_ready(&mut book);
    book.sql(
        r#"UPDATE wallets SET config_json='{"descriptor":"SENTINEL-CONFIG"}';
                UPDATE transactions SET raw_json='{"payload":"SENTINEL-RAW"}';"#,
    );
    let list = |args: Value| request(&book, "ui.transactions.list", args)["data"].clone();
    let ai = |args| ai_request(&book, "ui_transactions_list", args, false, false);
    let args = json!({"timeline":{"scale":"year"}});
    let overview = list(args.clone());
    assert_eq!(overview["buckets"][0]["count"], 2, "{overview}");
    assert_eq!(overview["txs"], json!([]));
    assert_eq!(ai(args)["envelope"]["data"]["buckets"], overview["buckets"]);
    let args =
        json!({"timeline":{"scale":"year","slots":["2025"],"snapshot":overview["snapshot"]}});
    let cells = list(args.clone());
    assert_eq!(cells["cells"][0]["count"], 2, "{cells}");
    let result = ai(args);
    assert_eq!(
        result["envelope"]["data"]["cells"], cells["cells"],
        "{result}"
    );
    assert_eq!(
        result["envelope"]["data"]["txs"].as_array().unwrap().len(),
        1
    );
    assert!(!result.to_string().contains("SENTINEL"));
    let meta = json!({"io.modelcontextprotocol/clientCapabilities": {}, "io.modelcontextprotocol/protocolVersion": "2026-07-28"});
    let answers = serve(
        &book,
        &[
            json!({"id":"init","jsonrpc":"2.0","method":"initialize","params":{"capabilities":{},"protocolVersion":"2025-06-18"}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"id":"history","jsonrpc":"2.0","method":"tools/call","params":{"_meta":meta,"name":"transactions_list","arguments":{"timeline":{"scale":"year","slots":["2025"],"wallet":"Kraken","snapshot":overview["snapshot"]}}}}),
        ],
    );
    assert!(
        answers
            .iter()
            .any(|a| a.contains("events") && a.contains("buy1") && a.contains("buy2")),
        "{answers:?}"
    );
    assert!(answers.iter().all(|a| !a.contains("SENTINEL")));
}
