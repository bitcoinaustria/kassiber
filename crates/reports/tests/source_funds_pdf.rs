//! The source-of-funds report in the shared design: Python's saved-case
//! model and refusals, the flow diagram and a deterministic rendering.
use kassiber_envelope::{dict, s};
use kassiber_pyjson::Value;
use kassiber_reports::report_design;
use kassiber_store::{rusqlite::Connection, Book};

struct Fixed;
impl kassiber_setup::Sources for Fixed {
    fn now(&self, _: &Connection) -> Result<String, kassiber_envelope::AppError> {
        Ok("2026-01-02T03:04:05Z".into())
    }
    fn uuid(&self, _: &Connection) -> Result<String, kassiber_envelope::AppError> {
        panic!("PDF preparation requested an identity")
    }
}

fn error(e: kassiber_envelope::AppError) -> serde_json::Value {
    let value = dict([(
        "error",
        dict([
            ("code", s(e.code)),
            ("message", s(e.message)),
            ("hint", e.hint.map(s).unwrap_or(Value::Null)),
            ("details", e.details.unwrap_or(Value::Null)),
            ("retryable", Value::Bool(e.retryable)),
        ]),
    )]);
    serde_json::from_str(&kassiber_pyjson::dumps(&value, &Default::default()).unwrap()).unwrap()
}

#[test]
fn source_funds_model_matches_python_and_renders_deterministically() {
    let vectors: serde_json::Value =
        serde_json::from_str(include_str!("data/source_funds_pdf.json")).unwrap();
    let root = tempfile::tempdir().unwrap();
    let book = Book::create(&root.path().join("data"), None).unwrap();
    let conn = book.connection();
    let command = "reports.export-source-funds-pdf";
    let mut rendered = 0;
    for case in vectors["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        conn.execute_batch("SAVEPOINT oracle_fixture").unwrap();
        conn.execute_batch(include_str!("data/book.sql")).unwrap();
        conn.execute_batch(vectors["base_sql"].as_str().unwrap())
            .unwrap();
        conn.execute_batch(case["sql"].as_str().unwrap()).unwrap();
        let args = kassiber_pytext::loads(case["args_json"].as_str().unwrap()).unwrap();
        let expected = &case["expected"];
        match kassiber_reports::artifact_csv::prepare(conn, command, &args, &Fixed) {
            Ok(prepared) => {
                let ok = &expected["ok"];
                assert!(ok.is_object(), "{name}: Python failed with {expected}");
                let model = kassiber_reports::source_funds_pdf::model(conn, &args, &Fixed).unwrap();
                let document = report_design::source_funds(&model);
                let model: serde_json::Value = serde_json::from_str(
                    &kassiber_pyjson::dumps(&model, &Default::default()).unwrap(),
                )
                .unwrap();
                assert_eq!(model, ok["model"], "{name}: report model");
                check_flow(&document, &ok["model"]["report"], name);
                let [file] = prepared.files.as_slice() else {
                    panic!("{name}: one PDF")
                };
                assert!(file.bytes.starts_with(b"%PDF-"), "{name}");
                // Rendering is the same code for every case: prove the bytes
                // repeat once rather than rendering every case twice.
                if rendered == 0 {
                    let again =
                        kassiber_reports::artifact_csv::prepare(conn, command, &args, &Fixed)
                            .unwrap();
                    assert!(
                        again.files[0].bytes == file.bytes,
                        "{name}: PDF bytes repeat"
                    );
                }
                rendered += 1;
            }
            Err(e) => assert_eq!(error(e), *expected, "{name}"),
        }
        conn.execute_batch("ROLLBACK TO oracle_fixture; RELEASE oracle_fixture")
            .unwrap();
    }
    assert!(rendered >= 7, "{rendered}");
}

/// The diagram draws Python's visible levels: the same columns, and every
/// edge whose ends are drawn.
fn check_flow(document: &report_design::Document, report: &serde_json::Value, name: &str) {
    let flow = document
        .sections
        .iter()
        .flat_map(|s| &s.blocks)
        .find_map(|b| match b {
            report_design::Block::Flow(f) => Some(f.clone()),
            _ => None,
        });
    let levels = report["simplified_flow"]["levels"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let Some(flow) = flow else {
        assert!(levels.is_empty(), "{name}: no diagram");
        return;
    };
    let detailed = report["report_options"]["diagram_detail"] == "detailed";
    let max_levels = if detailed { 16 } else { 6 };
    assert_eq!(
        flow.columns.len(),
        levels.len().min(max_levels),
        "{name}: columns"
    );
    assert_eq!(
        flow.links.len(),
        report["simplified_flow"]["edges"]
            .as_array()
            .map_or(0, |e| e.len()),
        "{name}: links"
    );
}

fn statement(mut report: serde_json::Value) -> report_design::Document {
    report["report_context"] = serde_json::json!({"tax_country":"generic","fiat_currency":"EUR"});
    let model = serde_json::json!({
        "report": report, "snapshot_hash":"0".repeat(64), "generated_at":"2026-01-02T03:04:05Z"
    });
    report_design::source_funds(&kassiber_pytext::loads(&model.to_string()).unwrap())
}

#[test]
fn long_and_wide_paths_retain_every_node_and_only_the_reviewed_connections() {
    use report_design::Block;
    use serde_json::json;
    use std::collections::BTreeSet;
    let mut levels = Vec::new();
    let mut edges = Vec::new();
    let mut expected = BTreeSet::new();
    for i in 0..20 {
        let mut nodes = Vec::new();
        for j in 0..if i == 0 { 12 } else { 1 } {
            let id = format!("private-{i}-{j}");
            expected.insert(id.clone());
            nodes.push(json!({"id":id,"kind":"inbound","wallet":"Vault","amount":0.001,"asset":"BTC","node_type":"transaction"}));
            if i < 19 {
                edges.push(
                    json!({"from":id,"to":format!("private-{}-0",i+1),"link_type":"self_transfer"}),
                );
            }
        }
        levels.push(json!({"role":if i==19 {"target"} else {"upstream"},"nodes":nodes}));
    }
    for detail in ["summary", "detailed"] {
        let doc = statement(json!({
            "target":{"asset":"BTC"},"report_options":{"diagram_detail":detail},
            "simplified_flow":{"levels":levels,"edges":edges}
        }));
        let mut drawn = BTreeSet::new();
        let mut connections = 0;
        for block in doc
            .sections
            .iter()
            .find(|s| s.id == "flow")
            .unwrap()
            .blocks
            .iter()
        {
            match block {
                Block::Flow(f) => {
                    assert!(f.columns.len() <= if detail == "summary" { 4 } else { 3 });
                    for c in &f.columns {
                        assert!(c.nodes.len() <= 5);
                        for n in &c.nodes {
                            assert!(!n.label.contains("private-"));
                            assert!(n.label.starts_with("T-"));
                            drawn.insert(n.id.clone());
                        }
                    }
                    for l in &f.links {
                        assert!(edges.iter().any(|e| e["from"] == l.from && e["to"] == l.to));
                        connections += 1;
                    }
                }
                Block::Table(t) if t.id == "continuations" => connections += t.rows.len(),
                _ => {}
            }
        }
        assert_eq!(drawn, expected);
        assert_eq!(connections, edges.len());
        assert!(report_design::pdf(&doc).unwrap().1 > 1);
    }
}

#[test]
fn statement_separates_purchase_evidence_from_route_amounts_and_preserves_units() {
    use report_design::Block;
    use serde_json::json;
    let source = json!({"id":"src","node_type":"source","source_type":"fiat_purchase","label":"A purchase",
        "data_provenance":"platform_export","asset":"BTC","amount":0.025,"amount_msat":2500000000_i64,
        "fiat_value":750,"fiat_currency":"EUR"});
    let mut report = json!({
        "target":{"asset":"BTC","required_amount":0.02445896,"required_amount_msat":2445896000_i64},
        "graph":{"nodes":[source],"edges":[{"from":"src","to":"dest","source_backing":"exchange_record","evidence_grade":"declared_source"}]},
        "flow_levels":[{"level":1,"fiat_value_total":1334.85,"nodes":[source]}],
        "allocations":{"gross_source_requirement":[{"asset":"BTC","amount":0.025}],
            "route_difference_explanation":{"kind":"booked_custody","fee":0.00004104,"disposal":0.0005}},
        "evidence_grades":{"breakdown":[{"grade":"owner_declared_gap","amount_msat":1,"percent_of_target":0.0}]},
        "report_options":{"amount_precision":"sats","omit_sections":["graph_nodes","flow_links"]},
        "narrative":{"generated_by":"local_rule_summary","paragraphs":["Export is currently clear under the current review gates."]}
    });
    let doc = statement(report.clone());
    let mut displayed = String::new();
    for b in doc.sections.iter().flat_map(|s| &s.blocks) {
        match b {
            Block::Table(t) => {
                assert!(!matches!(
                    t.id,
                    "levels" | "graded_links" | "graph_nodes" | "flow_links"
                ));
                for r in t.rows.iter().chain(t.total.iter()) {
                    displayed.push_str(&t.display_row(r, doc.lang).join(" "));
                }
            }
            Block::Note { text, .. } => assert!(!text.contains("review gates")),
            _ => {}
        }
    }
    for part in [
        "Exchange record",
        "− 4,104",
        "− 50,000",
        "2,445,896",
        "0.001",
        "Gap declared by the owner",
        "750.00 EUR",
    ] {
        assert!(displayed.contains(part), "{part} in {displayed}");
    }
    assert!(!displayed.contains("1,334.85"));
    assert!(!displayed.contains("attested"));
    report["allocations"]["gross_source_requirement"] =
        json!([{"asset":"BTC","amount":0.01},{"asset":"ETH","amount":2}]);
    let doc = statement(report);
    let reconciliation = doc
        .sections
        .iter()
        .find(|s| s.id == "reconciliation")
        .unwrap();
    assert!(
        matches!(&reconciliation.blocks[..],[Block::Note{text,..}] if text=="0.01000000 BTC, 2.00000000 ETH")
    );
}

#[test]
fn wallet_overview_uses_the_disclosed_amounts_and_preserves_a_declared_gap() {
    use report_design::Block;
    use serde_json::json;
    let node = |id: &str, kind: &str, wallet: &str| {
        json!({
            "id":id,"kind":kind,"asset":"BTC","wallet":wallet,"label":wallet,
            "node_type":if kind=="fiat_purchase" {"source"} else {"transaction"}
        })
    };
    let edge = |from: &str, to: &str, amount: i64, grade: &str| {
        json!({
            "from":from,"to":to,"asset":"BTC","amount_msat":amount,
            "link_type":"self_transfer","evidence_grade":grade
        })
    };
    let target = node("dest", "inbound", "Coinbase");
    let mut report = json!({
        "target":target,
        "simplified_flow":{"levels":[
            {"role":"source","nodes":[node("one","fiat_purchase","A"),node("two","fiat_purchase","B")]},
            {"role":"upstream","nodes":[node("in","inbound","Wasabi Wallet")]},
            {"role":"upstream","nodes":[node("out","outbound","Wasabi Wallet")]},
            {"role":"target","nodes":[target]}],
            "edges":[edge("one","in",6000,"declared_source"),edge("two","in",4000,"declared_source"),
                edge("in","out",10000,"proven"),edge("out","dest",10000,"owner_declared_gap")]}
    });
    let doc = statement(report.clone());
    let map = doc
        .sections
        .iter()
        .flat_map(|s| &s.blocks)
        .find_map(|b| match b {
            Block::Sankey(map) => Some(map),
            _ => None,
        })
        .unwrap();
    assert_eq!((map.columns, map.nodes.len(), map.bands.len()), (3, 4, 3));
    assert_eq!(
        map.bands.iter().map(|b| b.width).collect::<Vec<_>>(),
        [0.6, 0.4, 1.0]
    );
    assert_eq!(map.bands[2].style, "gap");
    assert_eq!(
        map.legend,
        [("source", "Source"), ("gap", "Gap declared by the owner")]
    );
    let mut executive = report.clone();
    executive["report_options"] = json!({"omit_sections":["flow_links"]});
    let executive = statement(executive);
    let journey = executive
        .sections
        .iter()
        .find(|s| s.id == "journey")
        .unwrap();
    assert!(journey.blocks.iter().any(|b| matches!(b, Block::Sankey(_))));
    assert!(!journey.blocks.iter().any(|b| matches!(b, Block::Table(_))));
    assert!(report_design::rendered_pdf(&doc)
        .unwrap()
        .off_page
        .is_empty());

    let has_map = |r| statement(r).sections.iter().any(|s| s.id == "journey");
    let mut mixed = report.clone();
    mixed["simplified_flow"]["edges"][0]["asset"] = json!("ETH");
    assert!(!has_map(mixed));
    let mut cycle = report.clone();
    cycle["simplified_flow"]["edges"]
        .as_array_mut()
        .unwrap()
        .push(edge("dest", "in", 5, "proven"));
    assert!(!has_map(cycle));
    report["simplified_flow"]["edges"][2]["deferred_privacy_hop"] = json!(true);
    assert!(!has_map(report));
}

#[test]
fn compact_balance_only_combines_exact_same_asset_categories() {
    use report_design::Block;
    use serde_json::json;
    let mut report = json!({
        "report_options":{"omit_sections":["identifying_details"]},
        "target":{"direction":"inbound","asset":"BTC","required_amount_msat":9000,"amount_msat":10000},
        "overview":{"target_date":"2026-03-04T20:30:45Z","target_fiat_currency":"EUR","target_fiat_value":500},
        "source_mix":[
            {"asset":"BTC","source_type":"fiat_purchase","amount_msat":8001},
            {"asset":"BTC","source_type":"income","amount_msat":1999}
        ],
        "graph":{"nodes":[
            {"node_type":"source","source_type":"fiat_purchase","bank_evidence":[{"id":"private"}]},
            {"node_type":"source","source_type":"fiat_purchase"}
        ]},
        "allocations":{"target_amount_msat":9000,
            "gross_source_requirement":[{"asset":"BTC","amount_msat":10000}],
            "route_difference_explanation":{"kind":"network_fees","fee":0.00000001,"fee_msat":1000}},
        "evidence_grades":{"breakdown":[{"grade":"owner_confirmed","amount_msat":9000,"percent_of_target":100.0}]}
    });
    let doc = statement(report.clone());
    let ids = doc.sections.iter().map(|s| s.id).collect::<Vec<_>>();
    assert_eq!(
        ids,
        ["overview", "reconciliation", "coverage", "payment", "scope"]
    );
    let Block::Kpis(items) = &doc.sections[0].blocks[0] else {
        panic!()
    };
    assert_eq!(items[0].label, "Selected portion");
    assert!(items.iter().all(|i| i.key != "fiat_value"));
    let Block::Table(balance) = &doc.sections[1].blocks[0] else {
        panic!()
    };
    assert_eq!(balance.rows.len(), 3);
    assert_eq!(balance.rows[0][1].display(doc.lang), "0.00000008001");
    assert_eq!(balance.rows[1][1].display(doc.lang), "0.00000001999");
    assert_eq!(
        balance.total.as_ref().unwrap()[1].display(doc.lang),
        "0.00000009"
    );
    let Block::Facts(bank) = &doc.sections[3].blocks[0] else {
        panic!()
    };
    assert_eq!(bank[0].value.display(doc.lang), "1 of 2");
    assert!(bank[0].accent);
    let rendered = report_design::rendered_pdf(&doc).unwrap();
    assert!(rendered.off_page.is_empty());
    assert_eq!(rendered.pages.len(), 1);
    for different in [
        json!({"asset":"BTC","amount_msat":9999}),
        json!({"asset":"ETH","amount_msat":10000}),
        json!({"asset":"BTC","amount":0.0000001}),
    ] {
        report["allocations"]["gross_source_requirement"][0] = different;
        let doc = statement(report.clone());
        assert!(doc.sections.iter().any(|s| s.id == "source_mix"));
        assert!(doc.sections.iter().any(|s| s.id == "reconciliation"));
    }
}

#[test]
fn compact_statement_only_describes_recorded_transfers_from_a_frozen_breakdown() {
    use serde_json::json;
    let mut report = json!({
        "report_options":{"omit_sections":["identifying_details"]},
        "target":{"direction":"inbound","asset":"BTC","required_amount_msat":9000,"amount_msat":9000},
        "overview":{"target_date":"2026-03-04T20:30:45Z"},
        "explain_gates":{"exportable":true,"warnings":[],"blockers":[]},
        "graph":{"nodes":[
            {"node_type":"source","source_type":"fiat_purchase","bank_evidence":[{"id":"private-a"}]},
            {"node_type":"source","source_type":"fiat_purchase","bank_evidence":[{"id":"private-b"}]}
        ]},
        "allocations":{"target_amount_msat":9000},
        "evidence_grades":{"breakdown":[{"grade":"owner_confirmed","amount_msat":9000,"percent_of_target":100.0}]}
    });
    let old = format!("{:?}", statement(report.clone()));
    assert!(old.contains("Includes an allocation confirmed by the owner"));
    assert!(!old.contains("Recorded transfers") && !old.contains("No gap is recorded"));
    report["disclosure_preview"] = json!({"evidence_summary":{
        "breakdown":[{"grade":"owner_at_source","amount_msat":9000,"percent_of_target":100.0}],
        "purchases":2,"bank_linked":2,"allocated_in_full":true
    }});
    let doc = statement(report.clone());
    let shown = format!("{doc:?}");
    assert!(shown.contains("Recorded transfers, source attributed by the owner"));
    assert!(shown.contains("No gap is recorded") && shown.contains("2 of 2"));
    assert!(!shown.contains("private-") && !shown.contains("Includes an allocation"));
    let rendered = report_design::rendered_pdf(&doc).unwrap();
    assert!(rendered.off_page.is_empty());
    assert_eq!(rendered.pages.len(), 1);
    report["explain_gates"]["warnings"] = json!([{"code":"private-warning"}]);
    let flagged = format!("{:?}", statement(report));
    assert!(!flagged.contains("No gap is recorded") && !flagged.contains("private-warning"));
}

#[test]
fn private_statement_only_contains_aggregates_and_the_explicit_target_id() {
    use serde_json::json;
    let id = "a".repeat(64);
    let url = format!("https://mempool.space/tx/{id}");
    let mut report = json!({
        "workspace":"private_book", "profile":"private_profile",
        "report_options":{"omit_sections":["identifying_details"]},
        "target":{"direction":"inbound","wallet":"private_destination","required_amount_msat":8000,
            "amount_msat":10000,"asset":"BTC","external_id":id},
        "overview":{"target_date":"2026-03-04T20:30:45Z","target_fiat_value":999999,"target_fiat_currency":"EUR"},
        "graph":{"nodes":[{"id":"s1","node_type":"source","source_type":"fiat_purchase","asset":"BTC",
            "label":"private_source","bank_evidence":[{"bank_name":"private_bank"}]}]},
        "source_mix":[{"source_type":"fiat_purchase","asset":"BTC","amount_msat":8000}],
        "narrative":{"paragraphs":["private_note"]},
        "disclosure_preview":{"target_is_platform":true,"txids":[id],"explorer_links":[
            {"asset":"BTC","chain":"bitcoin","network":"main","txid":id,"url":url}
        ],"attachments":[{"label":"private_filename"}]},
        "allocations":{"target_amount_msat":8000},
        "evidence_grades":{"breakdown":[{"grade":"owner_declared_gap","amount_msat":8000,"percent_of_target":100.0}]}
    });
    let doc = statement(report.clone());
    let shown = format!("{doc:?}");
    for hidden in ["private_", "999999", "20:30", &id] {
        assert!(!shown.contains(hidden), "{hidden}");
    }
    assert!(shown.contains("Gap declared by the owner"));
    assert!(shown.contains("Deposit at a trading platform"));
    assert!(doc.book.is_empty() && doc.kicker.is_empty());
    assert!(!shown.contains("Minimal disclosure"));
    assert_eq!(doc.sections.last().unwrap().title, "Basis and scope");
    assert!(shown.contains("Individual supporting documents are not attached"));
    assert!(shown.contains("does not independently verify ownership"));
    let rendered = report_design::rendered_pdf(&doc).unwrap();
    assert!(rendered.off_page.is_empty());
    assert_eq!(rendered.pages.len(), 1);
    let bytes = String::from_utf8_lossy(&rendered.bytes);
    assert!(!bytes.contains("mempool.space"));
    assert_eq!(
        bytes
            .matches("/URI(https://github.com/bitcoinaustria/kassiber)")
            .count(),
        1
    );
    report["reveal_mode"] = json!("minimal");
    let linked = report_design::rendered_pdf(&statement(report.clone())).unwrap();
    assert_eq!(linked.pages.len(), 1);
    assert!(linked.off_page.is_empty());
    assert!(String::from_utf8_lossy(&linked.bytes).contains(&format!("/URI({url})")));
    report["disclosure_preview"]["explorer_links"][0]["url"] =
        json!(format!("https://private_host.example/my-node/tx/{id}"));
    let custom = statement(report.clone());
    let shown = format!("{custom:?}");
    assert!(shown.contains(&id));
    assert!(!shown.contains("private_host") && !shown.contains("mempool.space"));
    assert!(report_design::rendered_pdf(&custom)
        .unwrap()
        .off_page
        .is_empty());
    report["purpose"] = json!({"type":"planned_exchange_sale"});
    assert!(!format!("{:?}", statement(report.clone())).contains(&id));
    report["purpose"] = json!({"type":"existing_transaction"});
    report["disclosure_preview"]["txids"] = json!([]);
    assert!(!format!("{:?}", statement(report)).contains(&id));
}

#[test]
fn explorer_targets_are_bound_to_disclosed_ids_and_the_saved_network() {
    use report_design::Block;
    use serde_json::json;
    let id = "a".repeat(64);
    let public = format!("https://mempool.space/tx/{id}");
    let other = "b".repeat(64);
    let explorer = |network: &str, url: &str| json!({"txid":id,"network":network,"chain":"bitcoin","asset":"BTC","url":url});
    let rows = |txid: &str, links: Vec<serde_json::Value>| {
        let doc = statement(json!({"disclosure_preview":{"txids":[txid],"explorer_links":links}}));
        doc.sections
            .iter()
            .flat_map(|s| &s.blocks)
            .find_map(|b| match b {
                Block::Table(t) if t.id == "disclosed_txids" => {
                    Some(t.rows[0][1].display(doc.lang))
                }
                _ => None,
            })
            .unwrap()
    };
    let hidden = rows(&id, vec![]);
    // The pinned PDF writer emits link annotations as uncompressed dictionaries.
    // Assert the action, not just a URL printed in the disclosure table.
    let render = |disclosed: &str| {
        let doc = statement(json!({
            "disclosure_preview":{"txids":[disclosed],"explorer_links":[explorer("main", &public)]},
            "flow_levels":[{"level":1,"nodes":[{"id":"dest","node_type":"transaction",
                "direction":"inbound","wallet":"Example","external_id":disclosed}]}]
        }));
        let bytes = report_design::pdf(&doc).unwrap().0;
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let linked = render(&id);
    assert!(linked.contains(&format!("/URI({public})")));
    assert!(linked.contains("/Subtype/Link") && linked.contains("/Dest"));
    let masked = render(&other);
    assert!(masked.contains("/URI(https://github.com/bitcoinaustria/kassiber)"));
    assert!(!masked.contains("mempool.space"));
    assert_eq!(rows(&id, vec![explorer("main", &public)]), public);
    let signet = format!("https://mempool.space/signet/tx/{id}");
    assert_eq!(rows(&id, vec![explorer("signet", &signet)]), signet);
    let custom = format!("https://explorer.example/path/tx/{id}");
    assert_eq!(rows(&id, vec![explorer("main", &custom)]), custom);
    assert_eq!(rows(&other, vec![explorer("main", &public)]), hidden);
    assert_eq!(
        rows(
            &id,
            vec![explorer("main", &public), explorer("main", &custom)]
        ),
        hidden
    );
    let mut wrong_asset = explorer("main", &public);
    wrong_asset["asset"] = json!("ETH");
    for invalid in [
        wrong_asset,
        explorer("signet", &public),
        explorer("regtest", &public),
        explorer("main", &signet),
        explorer("main", &format!("https://mempool.space/tx/{other}")),
        explorer("main", &format!("file:///tx/{id}")),
        explorer("main", &format!("https://user:pass@example.org/tx/{id}")),
        explorer("main", &format!("https://host.invalid/tx/{id}?query")),
        explorer("main", &format!("https://host.invalid/../tx/{id}")),
    ] {
        assert_eq!(rows(&id, vec![invalid]), hidden);
    }
}
