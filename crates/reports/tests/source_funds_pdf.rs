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
                let pdf = String::from_utf8_lossy(&file.bytes);
                assert!(pdf.contains("/Keywords(kassiber, source_funds)"), "{name}");
                assert!(!pdf.contains("/Author"), "{name}");
                assert_eq!(
                    kassiber_envelope::get(&prepared.metadata, "title").unwrap(),
                    &s(document.title.as_str())
                );
                assert!(format!("{document:?}").contains(document.lang.t("sof.summary_scope")));
                assert!(!document.title.contains("Kassiber"));
                assert!(!format!("{document:?}").contains("gate_status"));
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

/// Older snapshots lack route grades. Preserve the reviewed endpoints
/// without drawing a graph that would suggest continuous evidence.
fn check_flow(document: &report_design::Document, report: &serde_json::Value, name: &str) {
    use report_design::Block;
    let blocks: Vec<_> = document.sections.iter().flat_map(|s| &s.blocks).collect();
    // The sources may show how they make up the amount, never as a path.
    assert!(
        !blocks
            .iter()
            .any(|b| matches!(b, Block::Line(_) | Block::Sankey(_))),
        "{name}"
    );
    let rows = blocks.iter().find_map(|b| match b {
        Block::Table(t) if t.id == "route_records" => Some(&t.rows),
        _ => None,
    });
    if report["report_options"]["omit_sections"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|v| v == "flow_links")
    {
        assert!(rows.is_none(), "{name}");
    } else {
        let rows = rows.unwrap();
        assert_eq!(
            rows.len(),
            report["simplified_flow"]["edges"].as_array().unwrap().len(),
            "{name}"
        );
        assert!(
            rows[0][0].display(document.lang).starts_with("S-001"),
            "{name}"
        );
        assert!(
            rows[0][1].display(document.lang).starts_with("T-001"),
            "{name}"
        );
    }
}

fn statement(mut report: serde_json::Value) -> report_design::Document {
    report["report_context"] = serde_json::json!({"tax_country":"generic","fiat_currency":"EUR"});
    let model = serde_json::json!({
        "report": report, "snapshot_hash":"0".repeat(64), "generated_at":"2026-01-02T03:04:05Z"
    });
    report_design::source_funds(&kassiber_pytext::loads(&model.to_string()).unwrap())
}

#[test]
fn detailed_statement_shares_the_headline_and_groups_short_appendices() {
    use report_design::{Block, Cell, Document, Kpi};
    use serde_json::json;
    fn headline(doc: &Document) -> &[Kpi] {
        let Block::Kpis(items) = &doc.sections[0].blocks[0] else {
            panic!("missing headline")
        };
        items
    }

    let source = json!({"id":"src","node_type":"source","source_type":"fiat_purchase",
        "label":"Original purchase","required_amount_msat":9000,"asset":"BTC"});
    let target = json!({"id":"dst","direction":"inbound","asset":"BTC","wallet":"B",
        "required_amount_msat":9000,"amount_msat":9000,"node_type":"transaction"});
    let mut report = json!({
        "target":target,
        "overview":{"target_date":"2026-03-04T20:30:45Z","target_fiat_currency":"EUR",
            "target_fiat_value":500,"transaction_count":1},
        "graph":{"nodes":[source,target],"edges":[{"from":"src","to":"dst",
            "link_type":"exchange_transfer","method":"journal_acquisition","allocation_amount_msat":9000,"asset":"BTC"}]},
        "flow_levels":[{"level":0,"nodes":[target]},{"level":1,"nodes":[source]}],
        "disclosure_preview":{"excluded":["wallet files","custom exclusion"],"privacy_note":"Custom note"}
    });
    let detail = statement(report.clone());
    let mut minimal = report.clone();
    minimal["report_options"] = json!({"omit_sections":["identifying_details"]});
    let compact = statement(minimal);
    assert_eq!(headline(&detail).len(), 3);
    assert_eq!(headline(&compact).len(), 3);
    for (a, b) in headline(&detail).iter().zip(headline(&compact)) {
        assert_eq!(
            (a.key, &a.label, &a.value, &a.detail),
            (b.key, &b.label, &b.value, &b.detail)
        );
    }
    assert_eq!(
        headline(&detail)[2].value.display(detail.lang),
        "2026-03-04"
    );
    let scope = detail.sections.iter().find(|s| s.id == "scope").unwrap();
    let Block::Facts(facts) = &scope.blocks[0] else {
        panic!()
    };
    assert!(facts
        .iter()
        .any(|f| f.key == "target_date" && f.value.display(detail.lang) == "2026-03-04 20:30 UTC"));
    assert!(facts
        .iter()
        .any(|f| f.key == "transactions" && f.value == Cell::Count(1)));
    assert!(facts
        .iter()
        .any(|f| f.key == "shared" && f.value == Cell::Count(0)));
    assert_eq!(detail.sections.iter().filter(|s| s.landscape).count(), 3);
    let rendered = report_design::rendered_pdf(&detail).unwrap();
    assert!(rendered.off_page.is_empty());
    assert_eq!(rendered.pages.iter().filter(|(w, h)| w > h).count(), 1);

    report["target"]["amount_msat"] = json!(10000);
    report["report_context"] = json!({"tax_country":"at","fiat_currency":"EUR"});
    let model = json!({"report":report,"generated_at":"2026-01-02T03:04:05Z"});
    let partial = report_design::source_funds(&kassiber_pytext::loads(&model.to_string()).unwrap());
    assert!(headline(&partial).iter().all(|i| i.key != "fiat_value"));
    let shown = format!("{partial:?}");
    for key in ["sof.kind.exchange_transfer", "sof.kind.journal_acquisition"] {
        let term = report_design::Lang::De.t(key);
        assert!(shown.contains(term), "{term}");
    }
    // Reminders for the holder stay in the app; the recipient never sees them.
    for reminder in ["custom exclusion", "Custom note"] {
        assert!(!shown.contains(reminder), "{reminder}");
    }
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
        let records = doc
            .sections
            .iter()
            .flat_map(|s| &s.blocks)
            .find_map(|b| match b {
                Block::Table(t) if t.id == "route_records" => Some(t),
                _ => None,
            })
            .unwrap();
        let endpoints: Vec<_> = levels
            .iter()
            .flat_map(|l| l["nodes"].as_array().unwrap())
            .map(|n| n["id"].as_str().unwrap())
            .collect();
        let mut drawn = BTreeSet::new();
        assert_eq!(records.rows.len(), edges.len());
        for (row, edge) in records.rows.iter().zip(&edges) {
            for (cell, key) in row.iter().zip(["from", "to"]) {
                let label = cell.display(doc.lang);
                assert!(!label.contains("private-"));
                let n = label
                    .split_whitespace()
                    .next()
                    .unwrap()
                    .strip_prefix("T-")
                    .unwrap()
                    .parse::<usize>()
                    .unwrap();
                assert_eq!(edge[key], endpoints[n - 1]);
                drawn.insert(endpoints[n - 1].to_owned());
            }
        }
        assert_eq!(drawn, expected);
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
                if t.id == "origin_summary" {
                    assert!(matches!(t.rows[0][1], report_design::Cell::Fiat(_)));
                    assert_eq!(t.rows[0][2].csv(), "EUR");
                }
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
        "−4,104",
        "−50,000",
        "2,445,896",
        "0.001",
        "Gap declared by the owner",
        "750.00 EUR",
    ] {
        assert!(displayed.contains(part), "{part} in {displayed}");
    }
    assert!(!displayed.contains("1,334.85"));
    assert!(!displayed.contains("attested"));
    assert!(!displayed.contains('%'));
    assert!(doc.sections.iter().any(|s| s.id == "coverage" && matches!(&s.blocks[0], Block::Facts(rows) if rows[0].value.display(doc.lang) == "0.001 sats")));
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
    let line = doc
        .sections
        .iter()
        .flat_map(|s| &s.blocks)
        .find_map(|b| match b {
            Block::Line(line) => Some(line),
            _ => None,
        })
        .unwrap();
    let stations = line.stations.iter().map(|s| (s.name.as_str(), s.entries));
    assert_eq!(
        stations.collect::<Vec<_>>(),
        [("Wasabi Wallet", 2), ("Coinbase", 1)]
    );
    assert_eq!(line.stations[1].amount, "0.00000010 BTC");
    assert_eq!(line.tracks.len(), 1);
    assert_eq!(line.tracks[0].style, "gap");
    assert!(line.legend.iter().any(|(style, _)| *style == "gap"));
    // One stop on the line, every connection in the table under it.
    let rows = doc.sections.iter().flat_map(|s| &s.blocks).find_map(|b| {
        let Block::Table(t) = b else { return None };
        (t.id == "journey_legs").then_some(t.rows.len())
    });
    assert_eq!(rows, Some(4));
    let mut executive = report.clone();
    executive["report_options"] = json!({"omit_sections":["flow_links"]});
    let executive = statement(executive);
    let journey = executive
        .sections
        .iter()
        .find(|s| s.id == "journey")
        .unwrap();
    assert!(journey.blocks.iter().any(|b| matches!(b, Block::Line(_))));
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

/// The line of a path: stations, connections and the table behind them.
fn path_line(
    entries: &[(&str, &str, &str)],
    hops: &[(&str, &str, i64, &str)],
) -> (Option<report_design::Line>, usize) {
    use report_design::Block;
    use serde_json::json;
    let mut nodes = vec![
        json!({"id":"buy","kind":"fiat_purchase","asset":"BTC","label":"Purchase","node_type":"source"}),
    ];
    nodes.extend(entries.iter().map(|(id, wallet, year)| {
        json!({"id":id,"kind":"inbound","asset":"BTC","wallet":wallet,"node_type":"transaction",
            "occurred_at":format!("{year}-03-01T00:00:00Z")})
    }));
    let target = json!({"id":"dest","kind":"inbound","direction":"inbound","asset":"BTC","wallet":"Bank","node_type":"transaction"});
    let starts = entries
        .iter()
        .map(|e| e.0)
        .filter(|id| hops.iter().all(|h| h.1 != *id));
    let mut edges: Vec<_> = starts
        .map(|id| ("buy", id, 1000, "declared_source"))
        .collect();
    edges.extend(hops);
    let edges: Vec<_> = edges
        .iter()
        .map(|(from, to, amount, grade)| {
            json!({"from":from,"to":to,"asset":"BTC","amount_msat":amount,
                "link_type":"self_transfer","evidence_grade":grade})
        })
        .collect();
    let doc = statement(json!({
        "target":target,
        "simplified_flow":{"levels":[{"role":"upstream","nodes":nodes},{"role":"target","nodes":[target]}],"edges":edges}
    }));
    assert!(report_design::rendered_pdf(&doc)
        .unwrap()
        .off_page
        .is_empty());
    let blocks = || doc.sections.iter().flat_map(|s| &s.blocks);
    let line = blocks().find_map(|b| match b {
        Block::Line(line) => Some(line.clone()),
        _ => None,
    });
    let rows = blocks().find_map(|b| match b {
        Block::Table(t) if t.id == "journey_legs" => Some(t.rows.len()),
        _ => None,
    });
    (line, rows.unwrap_or(0))
}

/// Sixty wallets in a row fold in the middle, the rest keep their names. The
/// fold carries its weakest evidence and never swallows a declared gap.
#[test]
fn long_path_folds_without_hiding_its_weak_spot() {
    let ids: Vec<_> = (0..60)
        .map(|i| (format!("h{i}"), format!("Wallet {i}")))
        .collect();
    let mut entries: Vec<_> = ids
        .iter()
        .map(|(id, wallet)| (id.as_str(), wallet.as_str(), "2024"))
        .collect();
    let mut hops: Vec<_> = ids
        .windows(2)
        .map(|w| (w[0].0.as_str(), w[1].0.as_str(), 1000, "proven"))
        .collect();
    hops.push(("h59", "dest", 1000, "proven"));
    hops[30].3 = "owner_confirmed";
    let (line, rows) = path_line(&entries, &hops);
    let line = line.unwrap();
    assert_eq!(rows, 61, "the table lists every connection");
    assert!(line.columns <= 16);
    let folded = line.stations.iter().position(|s| s.folded).unwrap();
    let named = line.stations.len() - 2;
    assert_eq!(
        line.stations[folded].name,
        format!("{} more stops", 60 - named)
    );
    for track in &line.tracks {
        let beside = track.from == folded || track.to == folded;
        assert_eq!(track.style, if beside { "confirmed" } else { "wallet" });
    }
    hops[30].3 = "owner_declared_gap";
    let (line, _) = path_line(&entries, &hops);
    let gaps = |line: &report_design::Line| line.tracks.iter().filter(|t| t.style == "gap").count();
    assert_eq!(gaps(&line.unwrap()), 1);
    // One wallet's own entries are a single station, however many.
    for entry in &mut entries {
        entry.1 = "Vault";
    }
    hops[30].3 = "owner_confirmed";
    let line = path_line(&entries, &hops).0.unwrap();
    assert_eq!(line.stations.len(), 2);
    assert_eq!(
        (line.stations[0].entries, line.stations[0].inner),
        (60, "confirmed")
    );
}

/// Names that start alike are two wallets, whatever fits under the station.
#[test]
fn wallets_with_a_common_beginning_stay_apart() {
    let entries = [
        ("a", "Cold storage account Alpha", "2023"),
        ("b", "Cold storage account Beta", "2024"),
    ];
    let hops = [("a", "b", 1000, "proven"), ("b", "dest", 1000, "proven")];
    assert_eq!(path_line(&entries, &hops).0.unwrap().stations.len(), 3);
    let hops = [("a", "dest", 1000, "proven"), ("b", "dest", 1000, "proven")];
    assert_eq!(path_line(&entries, &hops).0.unwrap().stations.len(), 3);
}

/// What only the owner confirmed inside one wallet survives every merge.
#[test]
fn weak_link_inside_a_wallet_survives_folding() {
    let ids: Vec<_> = (0..60)
        .map(|i| (format!("h{i}"), format!("Wallet {}", i / 2)))
        .collect();
    let entries: Vec<_> = ids
        .iter()
        .map(|(id, wallet)| (id.as_str(), wallet.as_str(), "2024"))
        .collect();
    let mut hops: Vec<_> = ids
        .windows(2)
        .map(|w| (w[0].0.as_str(), w[1].0.as_str(), 1000, "proven"))
        .collect();
    hops.push(("h59", "dest", 1000, "proven"));
    hops[30].3 = "owner_confirmed";
    let line = path_line(&entries, &hops).0.unwrap();
    let folded = line.stations.iter().position(|s| s.folded).unwrap();
    let beside = line
        .tracks
        .iter()
        .filter(|t| t.from == folded || t.to == folded);
    assert!(beside.clone().count() == 2 && beside.clone().all(|t| t.style == "confirmed"));
    // The same wallet twice side by side: the one with the weak link stays.
    let entries = [
        ("a1", "Kraken", "2021"),
        ("a2", "Kraken", "2021"),
        ("b1", "Kraken", "2022"),
        ("b2", "Kraken", "2022"),
        ("c", "Vault", "2024"),
    ];
    let hops = [
        ("a1", "a2", 1000, "owner_confirmed"),
        ("a2", "c", 1000, "proven"),
        ("b1", "b2", 1000, "proven"),
        ("b2", "c", 1000, "proven"),
        ("c", "dest", 2000, "proven"),
    ];
    let line = path_line(&entries, &hops).0.unwrap();
    let kraken: Vec<_> = line
        .stations
        .iter()
        .filter(|s| s.name == "Kraken")
        .map(|s| s.inner)
        .collect();
    assert!(
        kraken.len() == 2 && kraken.contains(&"confirmed"),
        "{kraken:?}"
    );
}

/// Four long branches with wide names take more than a page. The line runs on
/// there instead of losing stations.
#[test]
fn wide_branches_run_on_to_the_next_page() {
    let mut ids = Vec::new();
    for lane in 0..4 {
        for i in 0..13 {
            ids.push((
                format!("p{lane}x{i}"),
                format!("{i}{lane} Wallet mit Namen"),
            ));
        }
    }
    let entries: Vec<_> = ids
        .iter()
        .map(|(id, wallet)| (id.as_str(), wallet.as_str(), "2024"))
        .collect();
    let hops: Vec<_> = ids
        .chunks(13)
        .flat_map(|lane| {
            let ends = lane
                .iter()
                .map(|(id, _)| id.as_str())
                .chain(["dest"])
                .collect::<Vec<_>>();
            ends.windows(2)
                .map(|w| (w[0], w[1], 1000, "proven"))
                .collect::<Vec<_>>()
        })
        .collect();
    // `path_line` checks that nothing leaves the page.
    let line = path_line(&entries, &hops).0.unwrap();
    assert_eq!((line.columns, line.lanes), (14, 4));
}

/// Branches keep their own lane and amount. Entries of one wallet that go the
/// same way share a station, and a wallet that splits stays one stop.
#[test]
fn branched_path_keeps_lanes_apart_and_amounts_exact() {
    let entries = [
        ("a1", "Kraken", "2021"),
        ("a2", "Kraken", "2022"),
        ("b", "Bitpanda", "2023"),
        ("c", "Vault", "2024"),
    ];
    let hops = [
        ("a1", "c", 5000, "proven"),
        ("a2", "c", 1000, "proven"),
        ("b", "c", 3000, "owner_confirmed"),
        ("c", "dest", 9000, "proven"),
    ];
    let line = path_line(&entries, &hops).0.unwrap();
    let stations: Vec<_> = line
        .stations
        .iter()
        .map(|s| {
            (
                s.name.as_str(),
                s.years.as_str(),
                s.entries,
                s.lane,
                s.amount.as_str(),
            )
        })
        .collect();
    assert_eq!(
        stations,
        [
            ("Kraken", "2021 – 2022", 2, 0, "0.00000006 BTC"),
            ("Bitpanda", "2023", 1, 1, "0.00000003 BTC"),
            ("Vault", "2024", 1, 0, "0.00000009 BTC"),
            ("Bank", "", 1, 0, "0.00000009 BTC"),
        ]
    );
    assert!(line.stations[0].beside);
    // Money that reaches the target straight from a source counts there too.
    let mut direct = hops.to_vec();
    direct.push(("buy", "dest", 4000, "declared_source"));
    let direct = path_line(&entries, &direct).0.unwrap();
    assert_eq!(direct.stations[3].amount, "0.00000013 BTC");
    let styles: Vec<_> = line
        .tracks
        .iter()
        .map(|t| (t.from, t.to, t.style))
        .collect();
    assert_eq!(
        styles,
        [(0, 2, "wallet"), (1, 2, "confirmed"), (2, 3, "wallet")]
    );
    // Five wallets side by side are more than a reader can follow.
    let names: Vec<_> = (0..5)
        .map(|i| (format!("w{i}"), format!("Wallet {i}")))
        .collect();
    let mut wide: Vec<_> = names
        .iter()
        .map(|(id, n)| (id.as_str(), n.as_str(), "2021"))
        .collect();
    wide.push(("c", "Vault", "2024"));
    let mut hops: Vec<_> = names
        .iter()
        .map(|(id, _)| (id.as_str(), "c", 1000, "proven"))
        .collect();
    hops.push(("c", "dest", 5000, "proven"));
    assert!(path_line(&wide, &hops).0.is_none());
}

/// The holder's wallets are named only for a way that runs through nothing
/// else, and the summary does not say how many transfers it took.
#[test]
fn source_picture_names_own_wallets_only_for_a_plain_way() {
    use report_design::Block;
    use serde_json::json;
    let node = |id: &str, direction: &str, wallet: &str| json!({"id":id,"node_type":"transaction","direction":direction,"wallet":wallet,"asset":"BTC"});
    let edge = |from: &str, to: &str| json!({"from":from,"to":to,"link_type":"self_transfer","asset":"BTC","evidence_grade":"proven"});
    let report = json!({
        "report_options":{"omit_sections":["identifying_details"]},
        "target":{"id":"d","direction":"inbound","asset":"BTC","required_amount_msat":5000,"amount_msat":5000},
        "overview":{"target_date":"2026-03-04T20:30:45Z"},
        "source_mix":[{"asset":"BTC","source_type":"fiat_purchase","amount_msat":5000,"count":3}],
        "graph":{"nodes":[json!({"id":"s","node_type":"source"}),node("a","inbound","A"),node("b","outbound","A"),node("d","inbound","B")],
            "edges":[edge("s","a"),edge("a","b"),edge("b","d")]},
        "allocations":{"target_amount_msat":5000,"gross_matches_target":true,
            "gross_source_requirement":[{"asset":"BTC","amount_msat":5000}]},
        "disclosure_preview":{"payment_path":{"shared":false,"route":"ordinary","references":[]}}
    });
    let flow = |report: &serde_json::Value| {
        let doc = statement(report.clone());
        doc.sections
            .iter()
            .flat_map(|s| &s.blocks)
            .find_map(|b| match b {
                Block::Flow(flow) => Some(flow.clone()),
                _ => None,
            })
            .unwrap()
    };
    let summary = flow(&report);
    assert_eq!(summary.wallets, Some(("Own wallets".into(), String::new())));
    assert!(!summary.origins[0].detail.contains('3'));
    let mut path = report.clone();
    path["report_options"]["omit_sections"] =
        json!(["identifying_details", "intermediate_details"]);
    let (_, transfers) = flow(&path).wallets.unwrap();
    assert!(
        transfers.starts_with("1 "),
        "received and sent on is no transfer"
    );
    for (field, value) in [
        ("shared_transaction", json!({"id":"x"})),
        ("evidence_grade", json!("owner_declared_gap")),
        // Saved without grades: a declared gap would look like any link.
        ("evidence_grade", json!(null)),
        ("link_type", json!("coinjoin")),
        ("deferred_privacy_hop", json!(true)),
    ] {
        let mut other = report.clone();
        other["graph"]["edges"][2][field] = value;
        assert!(flow(&other).wallets.is_none(), "{field}");
    }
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
    assert_eq!(ids, ["overview", "source_mix", "scope"]);
    // The opening picture: both sources enter in proportion, and the fee
    // leaves beside the declared amount. Every label is an exact figure.
    let Block::Flow(flow) = &doc.sections[1].blocks[0] else {
        panic!()
    };
    let origins: Vec<_> = flow
        .origins
        .iter()
        .map(|o| (o.detail.as_str(), (o.share * 1e4).round()))
        .collect();
    assert_eq!(
        origins,
        [("0.00000008001 BTC", 8001.), ("0.00000001999 BTC", 1999.)]
    );
    assert_eq!(flow.amount, "0.00000009 BTC");
    let (label, share) = flow.deducted.as_ref().unwrap();
    assert!(label.ends_with("0.00000001 BTC"), "{label}");
    assert_eq!((share * 1e4).round(), 1000.);
    // Nothing says these funds passed through the holder's wallets.
    assert!(flow.wallets.is_none());
    let Block::Kpis(items) = &doc.sections[0].blocks[0] else {
        panic!()
    };
    assert_eq!(items[0].label, "Selected portion");
    assert!(items.iter().all(|i| i.key != "fiat_value"));
    let shown = format!("{doc:?}");
    assert!(!shown.contains("1 of 2") && !shown.contains('%'));
    let rendered = report_design::rendered_pdf(&doc).unwrap();
    assert!(rendered.off_page.is_empty());
    assert_eq!(rendered.pages.len(), 1);
    let mut with_disposal = report.clone();
    with_disposal["allocations"]["route_difference_explanation"] = json!({
        "kind":"booked_custody", "disposal":0.00000001,"disposal_msat":1000
    });
    assert!(!shown.contains("recorded as disposals"));
    // Anything beyond a fee also gets its sum and an explanation.
    let deducted = statement(with_disposal);
    assert_eq!(deducted.sections[2].id, "reconciliation");
    let Block::Table(balance) = &deducted.sections[2].blocks[0] else {
        panic!()
    };
    assert_eq!(balance.rows.len(), 3);
    assert_eq!(balance.rows[0][1].display(doc.lang), "0.00000008001");
    assert_eq!(balance.rows[0][1].csv(), "0.00000008001");
    assert_eq!(balance.rows[2][1].csv(), "-0.00000001");
    assert!(matches!(
        balance.rows[0][1],
        report_design::Cell::Fraction { .. }
    ));
    assert_eq!(balance.rows[1][1].display(doc.lang), "0.00000001999");
    assert_eq!(
        balance.total.as_ref().unwrap()[1].display(doc.lang),
        "0.00000009"
    );
    let deducted = format!("{deducted:?}");
    assert!(
        deducted.contains("The 0.00000001 BTC under") && deducted.contains("recorded as disposals")
    );
    for different in [
        json!({"asset":"BTC","amount_msat":9999}),
        json!({"asset":"ETH","amount_msat":10000}),
        json!({"asset":"BTC","amount":0.0000001}),
    ] {
        report["allocations"]["gross_source_requirement"][0] = different;
        let doc = statement(report.clone());
        let sources = doc.sections.iter().find(|s| s.id == "source_mix").unwrap();
        assert!(matches!(sources.blocks[..], [Block::Table(_)]));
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
    assert!(old.contains(report_design::Lang::En.t("sof.compact_owner")));
    assert!(!old.contains("Recorded transfers") && !old.contains("No gap is recorded"));
    report["disclosure_preview"] = json!({"evidence_summary":{
        "breakdown":[{"grade":"owner_at_source","amount_msat":9000,"percent_of_target":100.0}],
        "purchases":2,"bank_linked":2,"allocated_in_full":true
    }});
    let doc = statement(report.clone());
    let shown = format!("{doc:?}");
    assert!(shown.contains(report_design::Lang::En.t("sof.compact_owner_source")));
    assert!(!shown.contains("2 of 2") && !shown.contains('%'));
    assert!(!shown.contains("private-") && !shown.contains("allocation relies"));
    let rendered = report_design::rendered_pdf(&doc).unwrap();
    assert!(rendered.off_page.is_empty());
    assert_eq!(rendered.pages.len(), 1);
    report["explain_gates"]["warnings"] = json!([{"code":"private-warning"}]);
    let flagged = format!("{:?}", statement(report));
    assert!(
        flagged.contains(report_design::Lang::En.t("sof.summary_warning"))
            && !flagged.contains("private-warning")
    );
}

#[test]
fn compact_gap_notice_covers_only_declared_missing_history() {
    use serde_json::json;
    let gap = json!({"code":"missing_history","severity":"warning"});
    let mut report = json!({
        "report_options":{"omit_sections":["identifying_details"]},
        "evidence_grades":{"breakdown":[{"grade":"owner_declared_gap","amount_msat":9000}]},
        "gaps":[gap], "findings":[gap],
        "explain_gates":{"exportable":true,"warnings":[gap],"blockers":[]}
    });
    let output = |v| format!("{:?}", statement(v));
    let shown = output(report.clone());
    assert_eq!(shown.matches("owner declared a gap").count(), 1);
    assert!(!shown.contains(report_design::Lang::En.t("sof.summary_warning")));
    let other = json!([{"code":"private-warning","severity":"warning"}]);
    for field in ["gaps", "findings"] {
        let mut mixed = report.clone();
        mixed[field] = other.clone();
        let shown = output(mixed);
        assert!(
            shown.contains(report_design::Lang::En.t("sof.summary_warning"))
                && !shown.contains("private-warning")
        );
    }
    for field in ["warnings", "blockers"] {
        let mut mixed = report.clone();
        mixed["explain_gates"][field] = other.clone();
        assert!(output(mixed).contains(report_design::Lang::En.t("sof.summary_warning")));
    }
    report["evidence_grades"]["breakdown"][0]["grade"] = json!("untraced");
    let shown = output(report);
    assert!(
        shown.contains(report_design::Lang::En.t("sof.summary_warning"))
            && !shown.contains("owner declared a gap")
    );
}

#[test]
fn price_without_quantity_omits_the_implied_rate_from_both_compact_editions() {
    use report_design::Block;
    use serde_json::json;
    let has_valuation = |report| {
        let doc = statement(report);
        let Block::Kpis(items) = &doc.sections[0].blocks[0] else {
            panic!()
        };
        items.iter().any(|i| i.key == "fiat_value")
    };
    for omit in [
        json!(["identifying_details"]),
        json!(["identifying_details", "intermediate_details"]),
    ] {
        let mut report = json!({
            "report_options":{"omit_sections":omit},
            "target":{"direction":"inbound","asset":"BTC","required_amount_msat":9000,"amount_msat":9000},
            "overview":{"target_date":"2026-03-04","target_fiat_currency":"EUR","target_fiat_value":500},
            "holder_review":{"purchases":[{"share":false,"eur":"123"}]},
            "disclosure_preview":{"statement":{"purchases":[]}}
        });
        assert!(has_valuation(report.clone()));
        let price = json!({"availability":"declared","eur":"450"});
        report["disclosure_preview"]["statement"]["purchases"] = json!([price]);
        assert!(!has_valuation(report.clone()));
        report["disclosure_preview"]["statement"]["purchases"][0]["btc_msat"] = json!(1500000000);
        assert!(has_valuation(report.clone()));
        report["disclosure_preview"]["statement"]["purchases"]
            .as_array_mut()
            .unwrap()
            .push(price);
        assert!(!has_valuation(report));
    }
}

#[test]
fn minimal_purchase_numbers_reveal_only_shared_purchases() {
    use serde_json::json;
    let mut report = json!({
        "report_options":{"omit_sections":["identifying_details"]},
        "holder_review":{},
        "disclosure_preview":{"statement":{
            "purchases":[{"reference":17,"availability":"declared","eur":"450"}],
            "documents":[{"reference":17,"role":"purchase","kind":"email"}]
        }}
    });
    let single = format!("{:?}", statement(report.clone()));
    assert!(single.contains("Amount paid for a single purchase") && !single.contains("Purchase 1"));
    let scope = report_design::Lang::En.t("sof.claim.purchase_scope");
    assert_eq!(single.matches(scope).count(), 1);
    report["holder_review"]["purchases"] = json!([{"reference":37,"eur":"300"}]);
    assert_eq!(single, format!("{:?}", statement(report.clone())));
    let mut with_quantity = report.clone();
    with_quantity["disclosure_preview"]["statement"]["purchases"][0]["btc_msat"] =
        json!(1500000000);
    let priced = format!("{:?}", statement(with_quantity.clone()));
    assert!(priced.contains("only the quantity shown here") && !priced.contains(scope));
    with_quantity["holder_review"] = json!({});
    assert_eq!(priced, format!("{:?}", statement(with_quantity)));
    report["disclosure_preview"]["statement"]["purchases"]
        .as_array_mut()
        .unwrap()
        .push(json!({"reference":3,"availability":"declared","eur":"500"}));
    let multiple = format!("{:?}", statement(report));
    assert!(!multiple.contains(scope));
    assert_eq!(multiple.matches("Purchase 1").count(), 2);
    assert!(
        multiple.contains("Purchase 2")
            && !multiple.contains("Purchase 17")
            && !multiple.contains("Purchase 3")
    );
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
    assert!(shown.contains("owner declared a gap") && !shown.contains('%'));
    assert!(shown.contains("Deposit at a trading platform"));
    assert!(doc.book.is_empty());
    assert_eq!(doc.title, "Source of funds self-declaration");
    assert!(!shown.contains("Minimal disclosure"));
    assert_eq!(doc.sections.last().unwrap().title, "Basis and scope");
    assert!(shown.contains(report_design::Lang::En.t("sof.compact_summary_scope")));
    assert!(!shown.contains("bank entry"));
    let rendered = report_design::rendered_pdf(&doc).unwrap();
    assert!(rendered.off_page.is_empty());
    assert_eq!(rendered.pages.len(), 1);
    let bytes = String::from_utf8_lossy(&rendered.bytes);
    assert!(!bytes.contains("mempool.space"));
    assert!(!bytes.contains("/Author"));
    assert!(bytes.contains("/Keywords(kassiber, source_funds)"));
    assert!(bytes.contains("<pdf:Keywords>kassiber, source_funds</pdf:Keywords>"));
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
fn shared_round_dimensions_are_distinct_from_repeated_wallet_entries() {
    use report_design::Block;
    use serde_json::json;
    let id = "a".repeat(64);
    let remix = "b".repeat(64);
    let mut report = json!({
        "graph":{"nodes":[
            {"id":"premix","node_type":"transaction","external_id":id},
            {"id":"postmix","node_type":"transaction","external_id":id},
            {"id":"hidden","node_type":"transaction","label":id,"external_id":""}
        ]},
        "shared_transactions":[
            {"occurred_at":"2026-12-07T18:00:06Z","txid":id,"network":"regtest","input_count":5,"output_count":5},
            {"occurred_at":"2026-12-07T18:00:56Z","txid":remix,"network":"regtest","input_count":5,"output_count":5}
        ],
        "disclosure_preview":{"txids":[remix,id]}
    });
    let doc = statement(report.clone());
    assert!(doc.sections[0].title.contains("Regtest"));
    let rows = |key| {
        doc.sections
            .iter()
            .flat_map(|s| &s.blocks)
            .find_map(|b| match b {
                Block::Table(t) if t.id == key => Some(
                    t.rows
                        .iter()
                        .map(|r| t.display_row(r, doc.lang))
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            })
            .unwrap()
    };
    let register = rows("disclosed_txids");
    assert_eq!(register[0][0], id);
    assert_eq!(register[0][2], "T-001, T-002");
    assert_eq!(register[1][2], "Shared transaction 2");
    let rounds = rows("shared_txids");
    assert_eq!(
        rounds[0],
        ["2026-12-07 18:00:06 UTC", "T-001, T-002", "5 × 5", &id]
    );
    assert_eq!(rounds[1][0], "2026-12-07 18:00:56 UTC");
    let pdf = report_design::rendered_pdf(&doc).unwrap();
    assert!(pdf.off_page.is_empty());
    assert!(!String::from_utf8_lossy(&pdf.bytes).contains("mempool.space"));
    report["shared_transactions"] = json!([{"txid":id}]);
    let old = statement(report.clone());
    assert!(!format!("{old:?}").contains("Inputs × outputs"));
    report["report_options"] = json!({"omit_sections":["identifying_details"]});
    let compact = statement(report);
    assert!(!format!("{compact:?}").contains(&id));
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
    assert_eq!(rows(&id, vec![explorer("regtest", &custom)]), custom);
    assert_eq!(rows(&id, vec![explorer("unknown", &custom)]), hidden);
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

#[test]
fn payment_path_prints_only_selected_references_and_groups_rounds() {
    use serde_json::json;
    let first = "a".repeat(64);
    let last = "b".repeat(64);
    let round = "c".repeat(64);
    let receipt = "d".repeat(64);
    let mut report = json!({
        "report_options":{"omit_sections":["identifying_details","intermediate_details"]},
        "holder_review":{},"reveal_mode":"labels_only",
        "target":{"direction":"inbound","wallet":"private_wallet","external_id":receipt,
                  "asset":"BTC","required_amount_msat":9000,"amount_msat":9000},
        "graph":{"nodes":[{"node_type":"transaction","external_id":round,"wallet":"private_name"}]},
        "shared_transactions":[{"txid":round,"own_inputs":["private_outpoint"],
            "occurred_at":"2026-03-04T20:30:45Z","input_count":5,"output_count":5}],
        "disclosure_preview":{"target_is_platform":true,"txids":[first,last],
            "payment_path":{"shared":true,"references":[{"role":"before","txid":first},
                {"role":"after","txid":last},{"role":"transfer","txid":round},{"role":"target","txid":receipt}]},
            "statement":{"purchases":[{"reference":1,"eur":"450.01","availability":"unknown"},
                {"reference":2,"eur":"299.99","availability":"unknown"}]},
            "explorer_links":[{"asset":"BTC","chain":"bitcoin","network":"main","txid":first,
                "url":format!("https://mempool.space/tx/{first}")},
                {"asset":"BTC","chain":"bitcoin","network":"main","txid":last,
                "url":format!("https://private_host.example/tx/{last}")}]}
    });
    let doc = statement(report.clone());
    let shown = format!("{doc:?}");
    assert!(shown.contains("Payment path") && shown.contains("Shared transactions"));
    assert!(shown.contains(report_design::Lang::En.t("sof.compact_route_scope")));
    // The basis closes the opening page, before a path on its own page.
    let at = |id: &str| doc.sections.iter().position(|s| s.id == id).unwrap();
    assert!(at("scope") < at("payment_path"));
    assert!(!doc.sections[at("scope")].page_break);
    assert!(doc
        .sections
        .iter()
        .any(|s| s.id == "payment_path" && s.page_break));
    assert!(!shown.contains("Sankey"), "no route in the saved preview");
    assert!(shown.contains("750.00 EUR"));
    assert_eq!(shown.matches("Source of purchase funds").count(), 1);
    for invisible in ["private_", "20:30", "5 × 5", &round, &receipt] {
        assert!(!shown.contains(invisible), "{invisible}");
    }
    assert!(shown.contains(&first) && shown.contains(&last));
    let pdf = report_design::rendered_pdf(&doc).unwrap();
    assert_eq!(pdf.pages.len(), 2);
    assert!(pdf.off_page.is_empty());
    let bytes = String::from_utf8_lossy(&pdf.bytes);
    assert!(bytes.contains(&format!("/URI(https://mempool.space/tx/{first})")));
    assert!(!bytes.contains("private_") && !bytes.contains(&round));
    report["disclosure_preview"]["regtest"] = json!(true);
    let pdf = report_design::rendered_pdf(&statement(report.clone())).unwrap();
    assert!(!String::from_utf8_lossy(&pdf.bytes).contains("mempool.space"));
    report["disclosure_preview"]["txids"] = json!([]);
    let without_ids = format!("{:?}", statement(report.clone()));
    assert!(without_ids.contains("Shared transactions"));
    assert!(!without_ids.contains(&first) && !without_ids.contains(&last));
    report["disclosure_preview"]["payment_path"]["shared"] = json!(false);
    let hidden = format!("{:?}", statement(report));
    assert!(!hidden.contains(&first) && !hidden.contains("Shared transactions"));
}

#[test]
fn one_payment_path_only_scales_bands_when_amounts_are_released() {
    use report_design::Block;
    use serde_json::json;
    let mut report = json!({
        "report_options":{"omit_sections":["identifying_details"],"diagram_detail":"summary"},
        "target":{"direction":"inbound","wallet":"private_wallet","asset":"BTC",
                  "required_amount_msat":9000,"amount_msat":9000},
        "allocations":{"gross_source_requirement":[{"asset":"BTC","amount_msat":13000}]},
        "disclosure_preview":{"payment_path":{"shared":true,"route":"parallel","references":[],
            "amounts":{"shared_msat":8000,"ordinary_msat":2000,"fee_msat":1000}}}
    });
    let overview = statement(report.clone());
    assert!(!format!("{overview:?}").contains("Sankey"));
    report["report_options"]["omit_sections"] =
        json!(["identifying_details", "intermediate_details"]);
    for (detail, share) in [("summary", 0.5), ("detailed", 0.8)] {
        report["report_options"]["diagram_detail"] = json!(detail);
        let doc = statement(report.clone());
        let maps: Vec<_> = doc
            .sections
            .iter()
            .flat_map(|s| &s.blocks)
            .filter_map(|b| match b {
                Block::Sankey(map) => Some(map),
                _ => None,
            })
            .collect();
        let [map] = maps.as_slice() else {
            panic!("expected exactly one payment path")
        };
        assert_eq!((map.columns, map.rows, map.bands.len()), (3, 2, 4));
        assert_eq!(map.schematic, detail == "summary");
        if map.schematic {
            for band in &map.bands {
                assert_eq!(if band.x == 0 { band.start } else { band.end }, 0.5);
            }
        }
        for band in &map.bands {
            assert_eq!(
                band.width,
                if band.style == "shared" {
                    share
                } else {
                    1. - share
                }
            );
        }
        let shown = format!("{doc:?}");
        assert!(!shown.contains("private_wallet"));
        for amount in [
            "0.00000003 BTC",
            "0.00000008 BTC",
            "0.00000002 BTC",
            "0.00000001 BTC",
        ] {
            assert_eq!(shown.contains(amount), detail == "detailed", "{amount}");
        }
        let pdf = report_design::rendered_pdf(&doc).unwrap();
        assert_eq!(pdf.pages.len(), 1);
        assert!(pdf.off_page.is_empty());
    }
    report["gaps"] = json!([{"amount_msat":1000}]);
    assert!(!format!("{:?}", statement(report)).contains("Sankey"));
}
