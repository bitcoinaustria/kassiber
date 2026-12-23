//! Evidence grades (decision 6) and booked partial continuation
//! (decision 8) in the source-of-funds report.

use kassiber_envelope::{dict, s};
use kassiber_pyjson::{BigInt, Value};
use kassiber_reports::source_funds_grades::{
    component_grade, continuation, link_grade, relation_grade, Booked, Grade,
};
use kassiber_store::{rusqlite::Connection, Book};

/// Two exchange payouts (1.5 M and 1.2 M sats) fund one outbound row `r`
/// (2,696,460 sats plus a 3,540 sat fee) into a wallet the book does not
/// have. A reviewed gap bridge carries 2,692,060 sats into the cold wallet's
/// receipt `c`; the 4,400 sat residual is a classified network fee. The
/// cold wallet then deposits `t` (2,689,860 sats plus a 2,200 sat fee).
const GAP_BOOK: &str = r#"
INSERT INTO workspaces(id,label,created_at) VALUES('ws','Main','fixed');
INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,last_processed_at,journal_input_version,last_processed_input_version,last_processed_tx_count,created_at) VALUES('p','ws','Book','EUR','generic','2026-01-01T00:00:00Z',7,7,5,'fixed');
INSERT OR REPLACE INTO settings(key,value) VALUES('context_workspace','ws'),('context_profile','p'),('database_instance_id','0123456789abcdef0123456789abcdef');
INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('main','ws','p','Main','custom','{}','fixed'),('cold','ws','p','Cold','custom','{}','fixed');
INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,fiat_rate,excluded,occurred_at,created_at,kind) VALUES
('pa','ws','p','main','pa','BTC','inbound',1500000000,0,50000,0,'2026-01-01T00:00:00Z','a','deposit'),
('pb','ws','p','main','pb','BTC','inbound',1200000000,0,50000,0,'2026-01-01T00:01:00Z','b','deposit'),
('r','ws','p','main','r','BTC','outbound',2696460000,3540000,50000,0,'2026-01-02T00:00:00Z','c','withdrawal'),
('c','ws','p','cold','c','BTC','inbound',2692060000,0,50000,0,'2026-01-03T00:00:00Z','d','deposit'),
('t','ws','p','cold','t','BTC','outbound',2689860000,2200000,50000,0,'2026-01-04T00:00:00Z','e','withdrawal');
INSERT INTO source_funds_sources(id,workspace_id,profile_id,source_type,label,asset,amount,acquired_at,review_state,created_at,updated_at) VALUES
('sa','ws','p','exchange_withdrawal','Exchange A payout','BTC',1500000000,'2025-12-31T00:00:00Z','reviewed','fixed','fixed'),
('sb','ws','p','exchange_withdrawal','Exchange B payout','BTC',1200000000,'2025-12-31T00:00:00Z','reviewed','fixed','fixed');
INSERT INTO source_funds_links(id,workspace_id,profile_id,from_source_id,from_transaction_id,to_transaction_id,link_type,state,confidence,method,asset,allocation_amount,from_asset,from_allocation_amount,allocation_policy,created_at,updated_at) VALUES
('l-sa','ws','p','sa',NULL,'pa','manual_source','reviewed','strong','manual','BTC',1500000000,'BTC',NULL,'explicit','fixed','fixed'),
('l-sb','ws','p','sb',NULL,'pb','manual_source','reviewed','strong','manual','BTC',1200000000,'BTC',NULL,'explicit','fixed','fixed'),
('l-pa','ws','p',NULL,'pa','r','self_transfer','reviewed','exact','manual','BTC',1498033333,'BTC',1500000000,'explicit','fixed','fixed'),
('l-pb','ws','p',NULL,'pb','r','self_transfer','reviewed','exact','manual','BTC',1198426667,'BTC',1200000000,'explicit','fixed','fixed'),
('l-rc','ws','p',NULL,'r','c','self_transfer','reviewed','exact','custody_component','BTC',2692060000,'BTC',2692060000,'explicit','fixed','fixed'),
('l-ct','ws','p',NULL,'c','t','self_transfer','reviewed','exact','manual','BTC',2689860000,'BTC',2692060000,'explicit','fixed','fixed');
INSERT INTO custody_components(id,lineage_id,workspace_id,profile_id,revision,component_type,state,evidence_kind,evidence_grade,created_at) VALUES('bridge','bridge','ws','p',1,'manual_bridge','active','custody_gap_review','reviewed','fixed');
INSERT INTO journal_custody_decisions(decision_id,workspace_id,profile_id,source_transaction_id,target_transaction_id,source_observation_hash,source_start_msat,source_end_msat,target_observation_hash,target_start_msat,target_end_msat,source_wallet_id,target_wallet_id,source_network,target_network,source_rail,target_rail,source_asset,target_asset,state,basis_state,reason,component_id,occurred_at,target_occurred_at,created_at) VALUES
(printf('%064d',1),'ws','p','r','c',printf('%064d',2),0,2692060000,printf('%064d',3),0,2692060000,'main','cold','regtest','regtest','bitcoin','bitcoin','BTC','BTC','internal_reviewed','eligible','reviewed_custody_component','bridge','2026-01-02T00:00:00Z','2026-01-03T00:00:00Z','fixed');
INSERT INTO journal_quantity_postings(posting_id,workspace_id,profile_id,transaction_id,asset,location_kind,location_id,amount_msat,state,created_at) VALUES
('w','ws','p','r','BTC','wallet','main',-2700000000,'observed','fixed'),
('f','ws','p','r','BTC','fee','network_fee',3540000,'external_confirmed','fixed'),
('residual','ws','p','r','BTC','fee','network_fee',4400000,'external_confirmed','fixed');
"#;

fn open(extra: &str) -> (tempfile::TempDir, Book) {
    let root = tempfile::tempdir().unwrap();
    let book = Book::create(&root.path().join("data"), None).unwrap();
    book.connection().execute_batch(GAP_BOOK).unwrap();
    book.connection().execute_batch(extra).unwrap();
    (root, book)
}

fn report(conn: &Connection, grades: bool) -> serde_json::Value {
    let mut args = dict([("target_transaction", s("t"))]);
    if grades {
        kassiber_envelope::set(&mut args, "evidence_grades", Value::Bool(true));
    }
    let report = kassiber_reports::execute(conn, "reports.source-funds", &args).unwrap();
    kassiber_custody::codec::to_json(&report)
}

fn codes(report: &serde_json::Value, severity: &str) -> Vec<String> {
    report["explain_gates"][format!("{severity}s")]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap().to_owned())
        .collect()
}

fn edge<'a>(report: &'a serde_json::Value, id: &str) -> &'a serde_json::Value {
    report["graph"]["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == id)
        .unwrap()
}

#[test]
fn a_classified_bridge_residual_continues_and_the_bridge_is_a_declared_gap() {
    let (_root, book) = open("");
    let report = report(book.connection(), true);
    assert_eq!(codes(&report, "blocker"), Vec::<String>::new());
    let context = &report["report_context"];
    assert!(context["evidence_checklist"][0]
        .as_str()
        .unwrap()
        .starts_with("Check the original purchase"));
    assert!(!context["deferred"].to_string().contains("CoinJoin"));
    assert_eq!(report["explain_gates"]["exportable"], true);
    let rest = &report["allocations"]["partial_continuations"][0];
    assert_eq!(rest["ref"], "r");
    assert_eq!(rest["continuing_msat"], 2692060000i64);
    assert_eq!(rest["remainder_msat"], 4400000);
    assert_eq!(rest["network_fee_msat"], 4400000);
    assert_eq!(rest["own_wallet_msat"], 0);
    // The whole route difference is booked fees: the row fee, the
    // classified residual and the deposit fee.
    let explanation = &report["allocations"]["route_difference_explanation"];
    assert_eq!(explanation["kind"], "network_fees");
    assert_eq!(explanation["fee_msat"], 10140000);
    assert_eq!(explanation["hop_count"], 2);
    // The bridge rests on the owner's declaration, never on chain proof.
    assert_eq!(
        edge(&report, "l-rc")["evidence_grade"],
        "owner_declared_gap"
    );
    assert_eq!(edge(&report, "l-pa")["evidence_grade"], "owner_confirmed");
    assert_eq!(edge(&report, "l-sa")["evidence_grade"], "declared_source");
    assert_eq!(edge(&report, "l-sa")["source_backing"], "owner_statement");
    let breakdown = &report["evidence_grades"]["breakdown"];
    assert_eq!(breakdown[2]["grade"], "owner_declared_gap");
    assert_eq!(breakdown[2]["amount_msat"], 2689860000i64);
    assert_eq!(breakdown[3]["amount_msat"], 0);
    let narrative = report["narrative"]["paragraphs"].to_string();
    assert!(narrative.contains("100.0 % of the amount crosses a gap you declared"));
    assert!(narrative.contains("under proportional allocation, 55.5556 % of the amount is attributed to Exchange A payout and 44.4444 % to Exchange B payout"));
    let flow = report["simplified_flow"]["edges"].as_array().unwrap();
    assert!(flow
        .iter()
        .any(|e| e["evidence_grade"] == "owner_declared_gap"));
}

#[test]
fn without_the_opt_in_the_report_shape_carries_no_grades() {
    let (_root, book) = open("");
    let report = report(book.connection(), false);
    assert!(report.get("evidence_grades").is_none());
    assert!(edge(&report, "l-rc").get("evidence_grade").is_none());
    assert!(edge(&report, "l-sa").get("source_backing").is_none());
    let flow = report["simplified_flow"]["edges"].as_array().unwrap();
    assert!(flow.iter().all(|e| e.get("evidence_grade").is_none()));
    // Decision 8 is not an opt-in: the booked remainder never blocks.
    assert_eq!(report["explain_gates"]["exportable"], true);
}

#[test]
fn an_unbooked_remainder_still_blocks_as_ambiguous() {
    let (_root, book) = open("DELETE FROM journal_quantity_postings WHERE posting_id='residual';");
    let report = report(book.connection(), true);
    assert!(codes(&report, "blocker").contains(&"ambiguous_allocation".into()));
    assert!(report["allocations"].get("partial_continuations").is_none());
}

#[test]
fn a_quarantined_row_or_stale_journal_does_not_continue() {
    let (_root, book) = open(
        "INSERT INTO journal_quarantines(transaction_id,workspace_id,profile_id,reason,created_at) VALUES('r','ws','p','custody_basis_barrier','fixed');",
    );
    assert!(codes(&report(book.connection(), false), "blocker")
        .contains(&"ambiguous_allocation".into()));
    let (_root, book) = open("UPDATE profiles SET journal_input_version=8 WHERE id='p';");
    assert!(codes(&report(book.connection(), false), "blocker")
        .contains(&"ambiguous_allocation".into()));
    // Demand that did not arrive through a verified custody link proves
    // nothing about where the rest of the row went.
    let (_root, book) = open("UPDATE source_funds_links SET method='manual' WHERE id='l-rc';");
    assert!(codes(&report(book.connection(), false), "blocker")
        .contains(&"ambiguous_allocation".into()));
}

#[test]
fn disposals_and_moves_to_other_wallets_are_named_in_the_route_difference() {
    // `r` also pays a 50,000 sat coordinator output (booked disposal) and
    // moves 600,000 sats to a third own wallet, Tx0 style.
    let (_root, book) = open(
        "UPDATE transactions SET amount=3346460000 WHERE id='r';
         UPDATE transactions SET amount=2150000000 WHERE id='pa';
         UPDATE source_funds_sources SET amount=2150000000 WHERE id='sa';
         UPDATE source_funds_links SET allocation_amount=2150000000 WHERE id='l-sa';
         UPDATE source_funds_links SET allocation_amount=2148033333,from_allocation_amount=2150000000 WHERE id='l-pa';
         DELETE FROM journal_quantity_postings WHERE posting_id='residual';
         UPDATE journal_quantity_postings SET amount_msat=-3350000000 WHERE posting_id='w';
         INSERT INTO journal_quantity_postings(posting_id,workspace_id,profile_id,transaction_id,asset,location_kind,location_id,amount_msat,state,created_at) VALUES
           ('residual','ws','p','r','BTC','fee','network_fee',4400000,'external_confirmed','fixed'),
           ('coordinator','ws','p','r','BTC','external','unmatched_out',50000000,'external_presumed','fixed');
         INSERT INTO journal_custody_decisions(decision_id,workspace_id,profile_id,source_transaction_id,target_transaction_id,source_observation_hash,source_start_msat,source_end_msat,target_observation_hash,target_start_msat,target_end_msat,source_wallet_id,target_wallet_id,source_network,target_network,source_rail,target_rail,source_asset,target_asset,state,basis_state,reason,occurred_at,target_occurred_at,created_at) VALUES
           (printf('%064d',4),'ws','p','r','pb',printf('%064d',2),2692060000,3292060000,printf('%064d',5),0,600000000,'main','main','regtest','regtest','bitcoin','bitcoin','BTC','BTC','internal_verified','eligible','ownership_derived','2026-01-02T00:00:00Z','2026-01-03T00:00:00Z','fixed');",
    );
    let report = report(book.connection(), true);
    assert_eq!(codes(&report, "blocker"), Vec::<String>::new());
    let rest = &report["allocations"]["partial_continuations"][0];
    assert_eq!(rest["disposal_msat"], 50000000);
    assert_eq!(rest["own_wallet_msat"], 600000000);
    assert_eq!(rest["network_fee_msat"], 4400000);
    let explanation = &report["allocations"]["route_difference_explanation"];
    assert_eq!(explanation["kind"], "booked_custody");
    assert_eq!(explanation["disposal_msat"], 50000000);
    assert_eq!(explanation["own_wallet_msat"], 600000000);
    let narrative = report["narrative"]["paragraphs"].to_string();
    assert!(narrative.contains("0.00050000 BTC booked as disposals"));
    assert!(narrative.contains("0.00600000 BTC moved to your other wallets"));
}

#[test]
fn grades_fail_closed_to_the_weaker_evidence() {
    assert_eq!(
        component_grade("manual", "native", "manual_bridge"),
        Grade::OwnerDeclaredGap
    );
    assert_eq!(
        component_grade("custody_gap_review", "reviewed", "transfer"),
        Grade::OwnerDeclaredGap
    );
    // `transfers pair` stores a reviewed pair as a `manual_bridge`.
    assert_eq!(
        component_grade("reviewed_custody", "reviewed", "manual_bridge"),
        Grade::OwnerConfirmed
    );
    assert_eq!(
        component_grade("manual_migration_review", "reviewed", "manual_bridge"),
        Grade::OwnerDeclaredGap
    );
    assert_eq!(
        component_grade("reviewed_custody", "reviewed", "transfer"),
        Grade::OwnerConfirmed
    );
    assert_eq!(
        component_grade("import", "imported", "transfer"),
        Grade::OwnerDeclaredGap
    );
    assert_eq!(component_grade("", "", "transfer"), Grade::OwnerDeclaredGap);
    assert_eq!(
        relation_grade("move", "internal_verified", None),
        Grade::Proven
    );
    assert_eq!(
        relation_grade("move", "internal_reviewed", None),
        Grade::OwnerConfirmed
    );
    assert_eq!(
        relation_grade(
            "move",
            "internal_verified",
            Some(("reviewed_custody", "reviewed", "transfer"))
        ),
        Grade::OwnerConfirmed
    );
    assert_eq!(relation_grade("move", "", None), Grade::OwnerDeclaredGap);
    assert_eq!(
        relation_grade("conversion", "", None),
        Grade::OwnerDeclaredGap
    );
    let link = |method: &str, kind: &str| dict([("method", s(method)), ("link_type", s(kind))]);
    assert_eq!(
        link_grade(
            &link("manual", "missing_history"),
            Some("fiat_purchase"),
            None
        ),
        Grade::OwnerDeclaredGap
    );
    assert_eq!(
        link_grade(&link("manual", "manual_source"), Some("unknown"), None),
        Grade::Untraced
    );
    assert_eq!(
        link_grade(&link("utxo_spend", "self_transfer"), None, None),
        Grade::Proven
    );
    assert_eq!(
        link_grade(&link("custody_component", "self_transfer"), None, None),
        Grade::OwnerDeclaredGap
    );
    assert_eq!(
        link_grade(
            &link("custody_component", "self_transfer"),
            None,
            Some(Grade::Proven)
        ),
        Grade::Proven
    );
    assert_eq!(
        link_grade(&link("manual", "coinjoin"), None, None),
        Grade::OwnerConfirmed
    );
    assert_eq!(
        link_grade(&link("manual", "missing_history"), None, None),
        Grade::OwnerDeclaredGap
    );
    assert_eq!(
        link_grade(
            &link("manual", "manual_source"),
            Some("missing_history"),
            None
        ),
        Grade::OwnerDeclaredGap
    );
    assert_eq!(
        link_grade(
            &link("manual", "manual_source"),
            Some("fiat_purchase"),
            None
        ),
        Grade::DeclaredSource
    );
}

#[test]
fn continuation_requires_every_millisatoshi_booked() {
    let n = BigInt::from;
    let booked = Booked {
        wallet: n(-1000),
        fee: n(30),
        external: n(100),
        moves: vec![("next".into(), n(600)), ("other".into(), n(270))],
        ..Booked::default()
    };
    let route = vec!["next".to_owned()];
    let rest = continuation(&n(990), &n(10), &n(990), &n(600), &route, &booked).unwrap();
    assert_eq!(
        (
            rest.remainder,
            rest.network_fee,
            rest.disposal,
            rest.own_wallet
        ),
        (n(390), n(20), n(100), n(270))
    );
    // One unbooked millisatoshi, an uncovered row, a demand beyond the
    // route's moves or an unclassified posting all stay ambiguous.
    let short = Booked {
        external: n(99),
        ..booked.clone()
    };
    assert!(continuation(&n(990), &n(10), &n(990), &n(600), &route, &short).is_none());
    assert!(continuation(&n(990), &n(10), &n(989), &n(600), &route, &booked).is_none());
    assert!(continuation(&n(990), &n(10), &n(990), &n(601), &route, &booked).is_none());
    assert!(continuation(&n(990), &n(10), &n(990), &n(600), &[], &booked).is_none());
    let odd = Booked {
        unclassified: true,
        ..booked.clone()
    };
    assert!(continuation(&n(990), &n(10), &n(990), &n(600), &route, &odd).is_none());
}

#[test]
fn summary_review_binds_the_target_only_exception_and_ignores_broader_overrides() {
    use serde_json::json;
    let (_root, book) = open("UPDATE transactions SET external_id=printf('%064d',rowid);");
    let preview = |mode: &str, choice: &str| {
        let args = json!({"target_transaction":"t","reveal_mode":mode,
            "report_options":{"omit_sections":["identifying_details"],"reveal_overrides":{"t":choice,"pa":"show"}}});
        let args = kassiber_pytext::loads(&args.to_string()).unwrap();
        let response =
            kassiber_reports::execute(book.connection(), "ui.source_funds.review_context", &args)
                .unwrap();
        kassiber_custody::codec::to_json(&response)
    };
    let provider_id = preview("minimal", "show");
    for key in ["txids", "explorer_links"] {
        assert_eq!(provider_id["report"]["disclosure_preview"][key], json!([]));
    }
    book.connection()
        .execute("UPDATE transactions SET external_id_kind='txid'", [])
        .unwrap();
    let limited = preview("full", "show");
    let target = preview("minimal", "show");
    assert!(target["pdf_language"].is_string());
    assert_eq!(
        target["report"]["disclosure_preview"]["txids"],
        preview(" Minimal ", "show")["report"]["disclosure_preview"]["txids"]
    );
    let bad=kassiber_pytext::loads(&json!({"target_transaction":"t","reveal_mode":"unsupported","report_options":{"omit_sections":["identifying_details"]}}).to_string()).unwrap();
    assert!(
        kassiber_reports::execute(book.connection(), "ui.source_funds.review_context", &bad)
            .is_err()
    );
    assert_eq!(limited["report"]["report_options"]["mask_recipient"], true);
    assert_ne!(limited["review_fingerprint"], target["review_fingerprint"]);
    assert_eq!(
        limited["report"]["evidence_grades"]["breakdown"],
        target["report"]["evidence_grades"]["breakdown"]
    );
    // The local attribution labels vary by reveal mode. The amounts must not.
    for (index, amount) in [1_494_366_666, 1_195_493_334].into_iter().enumerate() {
        for context in [&limited, &target] {
            assert_eq!(
                context["report"]["evidence_grades"]["attribution"][index]["amount_msat"],
                amount
            );
        }
    }
    let disclosure = &limited["report"]["disclosure_preview"];
    let evidence = &disclosure["evidence_summary"];
    assert_eq!(evidence["allocated_in_full"], false);
    assert_eq!(
        evidence["breakdown"],
        json!([limited["report"]["evidence_grades"]["breakdown"][2]])
    );
    assert_eq!(
        evidence,
        &target["report"]["disclosure_preview"]["evidence_summary"]
    );
    for key in ["txids", "explorer_links", "attachments", "wallets_named"] {
        assert_eq!(disclosure[key], json!([]));
    }
    assert_eq!(
        target["report"]["disclosure_preview"]["txids"],
        json!([format!("{:064}", 5)])
    );
    assert_eq!(
        preview("minimal", "hide")["report"]["disclosure_preview"]["txids"],
        json!([])
    );
}

#[test]
fn a_case_saved_with_grades_prints_them_in_the_pdf() {
    let (_root, book) = open("");
    for (grades, country) in [(true, "generic"), (true, "ch"), (false, "generic")] {
        book.connection()
            .execute("UPDATE profiles SET tax_country=?", [country])
            .unwrap();
        let mut args = dict([("target_transaction", s("t"))]);
        kassiber_envelope::set(&mut args, "evidence_grades", Value::Bool(grades));
        let report =
            kassiber_reports::execute(book.connection(), "reports.source-funds", &args).unwrap();
        let model = dict([
            ("report", report),
            ("snapshot_hash", s("0".repeat(64))),
            ("generated_at", s("2026-01-05T00:00:00Z")),
        ]);
        let document = kassiber_reports::report_design::source_funds(&model);
        let section = document
            .sections
            .iter()
            .find(|section| section.id == "evidence_grades");
        assert_eq!(section.is_some(), grades, "{country}");
        if let Some(section) = section {
            use kassiber_reports::report_design::Block;
            let tables: Vec<_> = section
                .blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Table(t) => Some(t.id),
                    _ => None,
                })
                .collect();
            assert_eq!(tables, ["evidence_grades", "attribution"], "{country}");
            assert!(section.blocks.iter().any(|b| matches!(b, Block::Chart(_))));
            assert!(document
                .sections
                .iter()
                .flat_map(|s| &s.blocks)
                .any(|b| matches!(b, Block::Sankey(f) if f.bands.iter().any(|l| l.style=="gap"))));
            let links = document
                .sections
                .iter()
                .flat_map(|s| &s.blocks)
                .find_map(|b| match b {
                    Block::Table(t) if t.id == "flow_links" => Some(t),
                    _ => None,
                })
                .unwrap();
            let grade = links.columns.iter().position(|c| c.key == "grade").unwrap();
            assert!(links
                .rows
                .iter()
                .any(|row| row[grade].display(document.lang)
                    == document.lang.t("sof.grade.owner_declared_gap")));
        }
        let (bytes, _) = kassiber_reports::report_design::pdf(&document).unwrap();
        assert!(bytes.starts_with(b"%PDF-"));
    }
}

mod attribution {
    use kassiber_reports::source_funds_grades::{apportion, FlowEdge, Grade};
    use std::collections::HashMap;
    fn edge(from: &str, to: &str, grade: Grade) -> FlowEdge {
        FlowEdge {
            from: from.into(),
            to: to.into(),
            grade,
            allocation: 1.into(),
        }
    }
    #[test]
    fn direct_declaration_is_not_chain_proof() {
        let result = apportion(
            "sale",
            &1.into(),
            &["sale".into()],
            &HashMap::new(),
            &[edge("source:owner", "sale", Grade::DeclaredSource)],
        );
        assert_eq!(
            result
                .grades
                .get(&Grade::Proven)
                .cloned()
                .unwrap_or_default(),
            0.into()
        );
    }
    #[test]
    fn one_msat_each_does_not_exceed_capacity() {
        let result = apportion(
            "sale",
            &2.into(),
            &["sale".into(), "left".into(), "right".into(), "mix".into()],
            &HashMap::new(),
            &[
                edge("tx:left", "sale", Grade::Proven),
                edge("tx:right", "sale", Grade::OwnerConfirmed),
                edge("tx:mix", "left", Grade::Proven),
                edge("tx:mix", "right", Grade::Proven),
                edge("source:a", "mix", Grade::DeclaredSource),
                edge("source:b", "mix", Grade::DeclaredSource),
            ],
        );
        assert_eq!(result.sources["source:a"], 1.into());
    }
}

#[test]
fn exchange_purchase_needs_the_import_and_the_entire_reconciled_pool() {
    // Reuse the two inputs and their exact, fee-inclusive withdrawal. They
    // are now two buys in one account, with no authored provenance links.
    let (_root, book) = open(
        "DELETE FROM source_funds_links;
         UPDATE wallets SET kind='strike' WHERE id='main';
         UPDATE transactions SET kind='buy', pricing_method='strike_csv',
             pricing_source_kind='exchange_execution', fiat_price_source='import',
             pricing_quality='exact', fiat_value_exact='100.00',fiat_value=100,fiat_currency='EUR'
             WHERE id IN ('pa','pb');
         INSERT INTO import_batches(id,workspace_id,profile_id,wallet_id,source_format,imported_at,
             file_sha256,rows_inserted,rows_read)
             VALUES('run','ws','p','main','strike_csv','2026-01-05T00:00:00Z',printf('%064d',42),2,2);
         INSERT INTO import_batch_transactions(batch_id,transaction_id) VALUES('run','pa'),('run','pb');
         INSERT INTO journal_entries(id,workspace_id,profile_id,wallet_id,transaction_id,occurred_at,
             entry_type,asset,quantity,fiat_value,cost_basis,created_at)
             SELECT id,workspace_id,profile_id,wallet_id,id,occurred_at,'acquisition',asset,amount,100,100,created_at
             FROM transactions WHERE id IN ('pa','pb');
         UPDATE journal_custody_decisions SET state='internal_verified',reason='exchange_txid_exact',
             component_id=NULL,source_end_msat=2696460000,target_end_msat=2696460000;",
    );
    let conn = book.connection();
    let roots = || {
        let args = dict([
            ("target_transaction", s("r")),
            ("evidence_grades", Value::Bool(true)),
        ]);
        let model = kassiber_reports::execute(conn, "reports.source-funds", &args).unwrap();
        let model = kassiber_custody::codec::to_json(&model);
        model["graph"]["edges"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|edge| edge["source_backing"] == "exchange_record")
            .count()
    };
    assert_eq!(roots(), 2);
    for change in [
        "DELETE FROM import_batch_transactions WHERE transaction_id='pa'",
        "UPDATE import_batches SET file_sha256=NULL",
        "UPDATE import_batches SET source_format='custom_csv'",
        "UPDATE transactions SET kind_override='buy' WHERE id='pa'",
        "UPDATE transactions SET fiat_value_exact='0' WHERE id='pa'",
        "UPDATE transactions SET fiat_value_exact='-1' WHERE id='pa'",
        "UPDATE transactions SET pricing_quality='estimated' WHERE id='pa'",
        "UPDATE journal_entries SET quantity=quantity-1 WHERE transaction_id='pb'",
        "UPDATE transactions SET fee=fee-1 WHERE id='r'",
        "UPDATE profiles SET journal_input_version=8",
    ] {
        conn.execute_batch("SAVEPOINT change_evidence").unwrap();
        conn.execute_batch(change).unwrap();
        assert_eq!(roots(), 0, "{change}");
        conn.execute_batch("ROLLBACK TO change_evidence; RELEASE change_evidence")
            .unwrap();
    }
}

#[test]
fn adjacent_tsv_cells_support_purchase_review_and_preserve_conflicts() {
    use kassiber_custody::codec::to_json;
    use kassiber_reports::source_funds_inspect;
    use sha2::{Digest, Sha256};

    let (dir, book) = open(
        "UPDATE source_funds_sources SET source_type='fiat_purchase',fiat_currency='EUR',fiat_value=1000 WHERE id='sa';",
    );
    let conn = book.connection();
    for (id, price, extra) in [
        ("matching", "1000.00", ""),
        ("conflicting", "990.00", ""),
        ("ambiguous", "1000.00", "\n455.00\tEUR\t460.00"),
    ] {
        let body = format!("2025-12-31\t{price}\tEUR\t0.015\tBTC{extra}");
        std::fs::write(dir.path().join(id), &body).unwrap();
        let digest = format!("{:x}", Sha256::digest(body));
        conn.execute("INSERT INTO attachments(id,workspace_id,profile_id,transaction_id,attachment_type,label,original_filename,stored_relpath,sha256,created_at) VALUES(?1,'ws','p','pa','file','Receipt','receipt.tsv',?1,?2,'fixed')",[id, &digest]).unwrap();
        let args = dict([("target_transaction", s("t")), ("attachment_id", s(id))]);
        let info = to_json(&source_funds_inspect::inspect(conn, dir.path(), &args, false).unwrap());
        assert_eq!(info["multiple_values"], id == "ambiguous", "{info}");
        if id == "matching" {
            assert_eq!(info["suggested_purchase"], "sa", "{info}");
        } else if id == "ambiguous" {
            assert!(info["suggested_purchase"].is_null(), "{info}");
            assert_eq!(
                info["local_candidates"]["eur"],
                serde_json::json!(["1000.00"])
            );
        } else {
            assert!(info["suggested_purchase"].is_null());
            assert!(info["matches"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["subject"] == "sa" && m["conflicts"] == serde_json::json!(["eur"])));
        }
    }
}

#[test]
fn managed_mail_funding_split_review_and_selective_export() {
    use kassiber_custody::codec::{from_json, to_json};
    use kassiber_reports::{
        execute, report_design, source_funds_bundle, source_funds_inspect, source_funds_pdf,
    };
    use kassiber_setup::SystemSources;
    use serde_json::json;
    use sha2::{Digest, Sha256};
    let (dir, book) = open(
        "UPDATE profiles SET tax_country='at';UPDATE source_funds_sources SET source_type='fiat_purchase',fiat_currency='EUR',fiat_value=1000 WHERE id='sa';",
    );
    let conn = book.connection();
    let mail=b"From: Private <private@example.test>\r\nDate: Wed, 31 Dec 2025 09:00:00 +0100\r\nSubject: Purchase\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n<p>1000,00=20EUR for 0.015 BTC</p><img src=3D'https://example.invalid/do-not-load'>";
    std::fs::write(dir.path().join("proof.eml"), mail).unwrap();
    conn.execute("INSERT INTO attachments(id,workspace_id,profile_id,transaction_id,attachment_type,label,original_filename,stored_relpath,sha256,created_at) VALUES('mail','ws','p','pa','file','Private label','Secret.eml','proof.eml',?,'fixed')",[format!("{:x}",Sha256::digest(mail))]).unwrap();
    conn.execute_batch("INSERT INTO attachments(id,workspace_id,profile_id,transaction_id,attachment_type,label,source_url,created_at) VALUES('link','ws','p','pa','url','private','https://example.invalid/secret','fixed');").unwrap();
    let inspect = |id: &str| {
        source_funds_inspect::inspect(
            conn,
            dir.path(),
            &dict([("target_transaction", s("t")), ("attachment_id", s(id))]),
            false,
        )
    };
    assert!(inspect("link").is_err());
    let info = to_json(&inspect("mail").unwrap());
    assert_eq!(info["local_candidates"]["eur"], json!(["1000.00"]));
    assert_eq!(info["suggested_purchase"], "sa", "{info}");
    conn.execute_batch("SAVEPOINT duplicate_buy; UPDATE source_funds_sources SET source_type='fiat_purchase',fiat_currency='EUR',fiat_value=1000,amount=1500000000 WHERE id='sb';").unwrap();
    assert!(to_json(&inspect("mail").unwrap())["suggested_purchase"].is_null());
    conn.execute_batch("ROLLBACK TO duplicate_buy; RELEASE duplicate_buy;")
        .unwrap();
    assert!(info["matches"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["subject"] == "sa" && m["reasons"].as_array().unwrap().len() >= 2));
    let mut args = json!({"target_transaction":"t","evidence_grades":true,"report_options":{"omit_sections":["identifying_details"]},
        "statement":{"purchases":[{"source_id":"sa","eur":"1000.00","origins":[{"kind":"savings","from":"salary","eur":"700"},{"kind":"gift","eur":"300"}],"availability":"unavailable","share":true}],
        "documents":[{"attachment_id":"mail","role":"purchase","subject":"sa","release":"summary"}],
        "sale":{"date":"2026-01-05","eur":"2100","share":false}}});
    let review = |a: &serde_json::Value| {
        execute(
            conn,
            "ui.source_funds.review_context",
            &from_json(a).unwrap(),
        )
        .map(|r| to_json(&r))
    };
    let save = |a: &serde_json::Value| {
        execute(conn, "ui.source_funds.cases.save", &from_json(a).unwrap()).map(|r| to_json(&r))
    };
    conn.execute_batch("SAVEPOINT precise_price; UPDATE source_funds_sources SET fiat_value=1000.005 WHERE id='sa'").unwrap();
    assert!(review(&args).is_err());
    let mut rounded = args.clone();
    rounded["statement"]["purchases"][0]["eur"] = json!("1000.01");
    rounded["statement"]["purchases"][0]["origins"][1]["eur"] = json!("300.01");
    assert_eq!(
        review(&rounded).unwrap()["requirements"]["purchases"][0]["eur"],
        "1000.01"
    );
    conn.execute_batch("ROLLBACK TO precise_price; RELEASE precise_price")
        .unwrap();
    let preview = review(&args).unwrap();
    let disclosed = &preview["report"]["disclosure_preview"];
    assert_eq!(disclosed["statement"]["documents"][0]["kind"], "email");
    for secret in [
        "Private",
        "Secret",
        "2100",
        "example.invalid",
        "salary slip",
    ] {
        assert!(!disclosed.to_string().contains(secret));
    }
    let mut price_only = args.clone();
    price_only["statement"]["purchases"][0]["origins"] = json!([]);
    price_only["statement"]["purchases"][0]["availability"] = json!("declared");
    let checked = review(&price_only).unwrap();
    let purchase = &checked["report"]["disclosure_preview"]["statement"]["purchases"][0];
    assert_eq!(purchase["eur"], "1000.00");
    assert_eq!(purchase["origins"], json!([]));
    assert!(purchase.get("btc_msat").is_none());
    assert_eq!(
        checked["requirements"]["purchases"][0]["btc_msat"],
        1500000000
    );
    let mut with_quantity = price_only.clone();
    with_quantity["statement"]["purchases"][0]["share_quantity"] = json!(true);
    let with_amount = review(&with_quantity).unwrap();
    assert_eq!(
        with_amount["report"]["disclosure_preview"]["statement"]["purchases"][0]["btc_msat"],
        1500000000
    );
    assert_ne!(
        checked["review_fingerprint"],
        with_amount["review_fingerprint"]
    );
    for (field, invalid) in [
        ("share", json!(false)),
        ("share_quantity", json!("true")),
        ("btc_msat", json!(1)),
    ] {
        let mut bad = with_quantity.clone();
        bad["statement"]["purchases"][0][field] = invalid;
        assert!(review(&bad).is_err());
    }
    assert!(checked["requirements"]["gaps"]
        .as_array()
        .unwrap()
        .iter()
        .any(|g| g["role"] == "origin" && g["source_id"] == "sa"));
    let mut bad = args.clone();
    bad["statement"]["purchases"][0]["origins"][0]["eur"] = json!("699.99");
    assert!(review(&bad).is_err());
    bad = args.clone();
    bad["statement"]["documents"][0]["attachment_id"] = json!("link");
    assert!(review(&bad).is_err());
    assert!(save(&args).is_err());
    args["expected_review_fingerprint"] = preview["review_fingerprint"].clone();
    args["statement"]["purchases"][0]["share_quantity"] = json!(true);
    assert!(save(&args).is_err());
    args.as_object_mut()
        .unwrap()
        .remove("expected_review_fingerprint");
    args["expected_review_fingerprint"] = review(&args).unwrap()["review_fingerprint"].clone();
    let saved = save(&args).unwrap();
    let case = saved["case"]["id"].as_str().unwrap();
    let options = dict([("case", s(case))]);
    let model = source_funds_pdf::model(conn, &options, &SystemSources).unwrap();
    let doc = report_design::source_funds(&model);
    assert_eq!(doc.title, "Selbstauskunft zur Mittelherkunft");
    let shown = format!("{doc:?}");
    assert!(shown.contains("0,01500000 BTC") && !shown.contains("Gesamtpreis"));
    assert!(shown.contains("Zwischenstationen und Wallet-Namen sind nicht enthalten"));
    assert!(
        shown.contains("Ersparnisse") && shown.contains("Schenkung") && shown.contains("E-Mail")
    );
    assert!(
        !shown.contains("2100")
            && !shown.contains("Secret.eml")
            && !shown.contains("private@example")
    );
    let rendered = report_design::rendered_pdf(&doc).unwrap();
    assert!(rendered.off_page.is_empty());
    assert!(rendered.bytes.starts_with(b"%PDF-"));
    let bundle = |a: &Value| {
        source_funds_bundle::export(
            conn,
            a,
            &dir.path().join("out.zip"),
            dir.path(),
            &SystemSources,
        )
    };
    assert!(bundle(&options).is_err());
    args["statement"]["documents"][0]["release"] = json!("original");
    assert!(save(&args).is_err());
    args.as_object_mut()
        .unwrap()
        .remove("expected_review_fingerprint");
    args["statement"]["previous_case"] = json!(case);
    args["statement"]["sale"]["share"] = json!(true);
    conn.execute_batch(
        "SAVEPOINT revised; UPDATE source_funds_sources SET source_type='income' WHERE id='sa'",
    )
    .unwrap();
    let compare=review(&json!({"target_transaction":"t","evidence_grades":true,"report_options":args["report_options"],"statement":{"previous_case":case}})).unwrap();
    assert_eq!(
        compare["requirements"]["local_reuse"]["purchases"],
        json!([])
    );
    assert_eq!(
        compare["requirements"]["local_reuse"]["documents"],
        json!([])
    );
    conn.execute_batch("ROLLBACK TO revised; RELEASE revised")
        .unwrap();
    let follow = review(&args).unwrap();
    let reusable = &follow["requirements"]["local_reuse"];
    assert_eq!(reusable["documents"][0]["release"], "internal");
    assert_eq!(reusable["purchases"][0]["share"], false);
    assert!(reusable["purchases"][0].get("share_quantity").is_none());
    assert_eq!(
        follow["requirements"]["changes"].as_array().unwrap().len(),
        3
    );
    args["expected_review_fingerprint"] = follow["review_fingerprint"].clone();
    let saved = save(&args).unwrap();
    let options = dict([("case", s(saved["case"]["id"].as_str().unwrap()))]);
    assert!(source_funds_pdf::model(conn, &options, &SystemSources).is_err());
    bundle(&options).unwrap();
    let bytes = std::fs::read(dir.path().join("out.zip")).unwrap();
    let contents = String::from_utf8_lossy(&bytes);
    assert!(contents.contains("Document-01.eml"));
    assert!(!contents.contains("Secret.eml"));
    std::fs::write(dir.path().join("proof.eml"), "changed").unwrap();
    assert!(inspect("mail").is_err());
    assert!(bundle(&options).is_err());
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM transactions", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        5
    );
}

#[test]
fn payment_path_deduplicates_hashes_and_withholds_every_alias_of_shared_transactions() {
    use serde_json::json;
    let (_root, book) = open(
        "
        UPDATE transactions SET external_id_kind='txid',external_id=printf('%064d',rowid);
        UPDATE transactions SET external_id=lower(hex(zeroblob(32))) WHERE id IN ('pa','pb');
        UPDATE transactions SET external_id=printf('%064d',3) WHERE id='c';
        UPDATE transactions SET privacy_boundary='collaborative' WHERE id='r';",
    );
    let review = |mode: &str, overrides: serde_json::Value| {
        let args = json!({"target_transaction":"t","reveal_mode":mode,
            "report_options":{"omit_sections":["identifying_details","intermediate_details"],
                "reveal_overrides":overrides}});
        let args = kassiber_pytext::loads(&args.to_string()).unwrap();
        let response =
            kassiber_reports::execute(book.connection(), "ui.source_funds.review_context", &args)
                .unwrap();
        kassiber_custody::codec::to_json(&response)
    };
    let default = review("full", json!({}));
    assert_eq!(default["report"]["disclosure_preview"]["txids"], json!([]));
    let selected = review(
        "labels_only",
        json!({"pa":"show","pb":"show","t":"show","r":"show","c":"show"}),
    );
    assert_ne!(
        default["review_fingerprint"],
        selected["review_fingerprint"]
    );
    let report = &selected["report"];
    let preview = &report["disclosure_preview"];
    assert_eq!(preview["txids"], json!(["0".repeat(64)]));
    assert_eq!(report["path_candidates"].as_array().unwrap().len(), 1);
    assert_eq!(preview["payment_path"]["references"][0]["role"], "transfer");
    assert!(!preview.to_string().contains(&format!("{:064}", 3)));
    assert_eq!(preview["wallets_named"], json!([]));
    assert_eq!(preview["attachments"], json!([]));
    let hidden = review("minimal", json!({"pa":"hide","pb":"show","c":"show"}));
    assert_eq!(
        hidden["report"]["disclosure_preview"]["txids"],
        json!([format!("{:064}", 5)])
    );
    book.connection()
        .execute_batch("UPDATE transactions SET external_id=printf('%064d',3) WHERE id='t';")
        .unwrap();
    let target = review("minimal", json!({"t":"show","c":"show"}));
    assert_eq!(target["report"]["disclosure_preview"]["txids"], json!([]));
    assert_eq!(target["report"]["reveal_mode"], "labels_only");
    let args = json!({"target_transaction":"t","report_options":{"omit_sections":["intermediate_details"]}});
    assert!(kassiber_reports::execute(
        book.connection(),
        "ui.source_funds.review_context",
        &kassiber_pytext::loads(&args.to_string()).unwrap()
    )
    .is_err());
}

#[test]
fn an_old_review_including_change_needs_a_deliberate_source_amount_edit() {
    use kassiber_custody::evidence;
    use kassiber_store::rusqlite::params;
    use serde_json::json;
    let (_root, book) = open(
        r#"
        UPDATE wallets SET kind='address',config_json='{"chain":"bitcoin","network":"main"}' WHERE id='cold';
        UPDATE source_funds_links SET allocation_amount=2600000000, method='utxo_spend' WHERE id='l-ct';
    "#,
    );
    let conn = book.connection();
    let own = "00141111111111111111111111111111111111111111";
    let other = "00142222222222222222222222222222222222222222";
    let parent = "1".repeat(64);
    for (id, txid, direction, amount, fee, vin, vout) in [
        (
            "c",
            parent.clone(),
            "inbound",
            2_692_060_000i64,
            0,
            json!([{"txid":"f".repeat(64),"vout":0}]),
            json!([{"scriptpubkey":own,"value":2_692_060}]),
        ),
        (
            "t",
            "2".repeat(64),
            "outbound",
            2_600_000_000,
            2_200_000,
            json!([{"txid":parent,"vout":0,"prevout":{"scriptpubkey":own,"value":2_692_060}}]),
            json!([{"scriptpubkey":other,"value":2_600_000},{"scriptpubkey":own,"value":89_860}]),
        ),
    ] {
        let raw =
            json!({"txid":txid,"vin":vin,"vout":vout,"observer_owned_scripts":[own]}).to_string();
        let row = json!({"wallet_id":"cold","direction":direction,"amount":amount,"amount_includes_fee":false,"fee":fee,"asset":"BTC","external_id":txid,"raw_json":raw});
        conn.execute("UPDATE transactions SET external_id=?, external_id_kind='txid',raw_json=?,amount=?,amount_includes_fee=0 WHERE id=?",params![txid,raw,amount,id]).unwrap();
        conn.execute(r#"INSERT INTO chain_observation_provenance(transaction_id,workspace_id,profile_id,wallet_id,authority_version,observer_ids_json,observer_kinds_json,chain,network,application_revision,graph_hash,quantity_hash,fee_attribution,observed_at,updated_at) VALUES(?,'ws','p','cold',1,'["obs-1"]','["bitcoinrpc"]','bitcoin','main','test-rev',?,?,'exact','fixed','fixed')"#,params![id,evidence::graph_hash(&row["raw_json"]).unwrap().0,evidence::observed_hash(&row).unwrap().0]).unwrap();
    }
    let before = report(conn, true);
    let finding = &before["explain_gates"]["blockers"][0];
    assert_eq!(finding["code"], "stale_structural_lineage", "{finding}");
    assert_eq!(finding["ref"], "l-ct");
    assert_eq!(
        finding["next_step"]["action"], "open_link_review",
        "{finding}"
    );
    assert_eq!(
        finding["suggested_from_allocation_amount_msat"],
        2_602_200_000i64
    );
    let review = dict([
        ("link", s("l-ct")),
        ("state", s("reviewed")),
        ("from_allocation_amount", s("0.026022")),
        (
            "expected_allocation_amount_msat",
            Value::Int(2_600_000_000i64.into()),
        ),
        (
            "expected_from_allocation_amount_msat",
            Value::Int(2_692_060_000i64.into()),
        ),
    ]);
    conn.execute(
        "UPDATE source_funds_links SET from_allocation_amount=2692059000 WHERE id='l-ct'",
        [],
    )
    .unwrap();
    assert!(report(conn, true)["explain_gates"]["blockers"][0]
        .get("suggested_from_allocation_amount_msat")
        .is_none());
    assert_eq!(
        kassiber_reports::execute(conn, "source-funds.links.review", &review)
            .unwrap_err()
            .code,
        "source_funds_link_stale"
    );
    conn.execute(
        "UPDATE source_funds_links SET from_allocation_amount=2692060000 WHERE id='l-ct'",
        [],
    )
    .unwrap();
    kassiber_reports::execute(conn, "source-funds.links.review", &review).unwrap();
    let after = report(conn, true);
    assert_eq!(
        after["explain_gates"]["exportable"], true,
        "{}",
        after["explain_gates"]
    );
}

#[test]
fn reviewed_recipe_refuses_conflicting_flags_and_renders_inside_the_save() {
    use kassiber_custody::codec::{from_json, to_json};
    use serde_json::json;
    let (dir, book) = open("");
    let conn = book.connection();
    let recipe = json!({"report_options":{
        "omit_sections":["flow_links","graph_nodes","identifying_details"],
        "reveal_overrides":{"a":"hide","b":"hide"}
    },"evidence_grades":true});
    let path = dir.path().join("recipe.json");
    std::fs::write(&path, recipe.to_string()).unwrap();
    let mut preview = recipe.clone();
    preview["target_transaction"] = json!("t");
    let context = to_json(
        &kassiber_reports::execute(
            conn,
            "ui.source_funds.review_context",
            &from_json(&preview).unwrap(),
        )
        .unwrap(),
    );
    let base = json!({"recipe_file":path,"target_transaction":"t","expected_review_fingerprint":context["review_fingerprint"],"save_case":true});
    let save = |v: &serde_json::Value| {
        kassiber_reports::execute(conn, "reports.source-funds", &from_json(v).unwrap())
    };
    let count = || {
        conn.query_row("SELECT count(*) FROM source_funds_cases", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap()
    };
    let initial = count();
    for (key, v) in [
        ("target_amount", json!("0.001")),
        ("mask_recipient", json!(true)),
        ("reveal_mode", json!("full")),
        (
            "omit_section",
            json!(["graph_nodes", "identifying_details"]),
        ),
        ("reveal_override", json!(["b=hide"])),
        ("reveal_override", json!(["b=show", "a=hide", "b=hide"])),
    ] {
        let mut conflict = base.clone();
        conflict[key] = v;
        assert!(save(&conflict).is_err());
        assert_eq!(count(), initial);
    }
    for format in ["table", "plain"] {
        let mut args = base.clone();
        args["format"] = json!(format);
        args["omit_section"] = json!([
            "graph_nodes",
            "flow_links",
            "identifying_details",
            "flow_links"
        ]);
        args["reveal_override"] = json!(["b=hide", "a=hide"]);
        assert!(matches!(save(&args).unwrap(), Value::Str(_)));
    }
    assert_eq!(count(), initial + 2);
}

#[test]
fn preview_layout_requires_the_current_review_fingerprint() {
    use serde_json::json;
    let (_root, book) = open("");
    let conn = book.connection();
    let call = |kind: &str, args: &serde_json::Value| {
        kassiber_reports::execute(
            conn,
            kind,
            &kassiber_pytext::loads(&args.to_string()).unwrap(),
        )
        .map(|r| kassiber_custody::codec::to_json(&r))
    };
    let review = json!({"target_transaction":"t","evidence_grades":true,"report_options":{"omit_sections":["identifying_details"]}});
    let checked = call("ui.source_funds.review_context", &review).unwrap();
    let mut request = json!({"report":"source_funds","options":{"review":review,"fingerprint":checked["review_fingerprint"]},"page":1});
    let kind = "ui.reports.preview_layout";
    let result = call(kind, &request).unwrap();
    assert!(result["sheets"][0]["svg"]
        .as_str()
        .unwrap()
        .starts_with("<svg"));
    request["options"]["fingerprint"] = json!("0".repeat(64));
    assert_eq!(
        call(kind, &request).unwrap_err().code,
        "source_funds_review_stale"
    );
}

fn coverage(conn: &Connection, cap: i64) -> serde_json::Value {
    let args = dict([("max_transactions", Value::Int(cap.into()))]);
    let result = kassiber_reports::execute(conn, "ui.source_funds.coverage", &args).unwrap();
    kassiber_custody::codec::to_json(&result)["totals"]["buckets"].clone()
}

#[test]
fn hashless_lnurl_ledger_receipt_requires_the_exact_settled_payment() {
    let (_root, book) = open(
        r#"
        DELETE FROM source_funds_links;
        DELETE FROM journal_custody_decisions;
        UPDATE wallets SET config_json='{"sync_source":"btcpay","source_mode":"payments","payment_method_id":"BTC-LNURL","backend":"shop","store_id":"store"}' WHERE id='main';
        UPDATE transactions SET confirmed_at=occurred_at,external_id='btcpay:store:invoice:sale:payment:pay',
            raw_json='{"source":"btcpay_payment_ledger","payment_method_id":"BTC-LNURL","record_type":"payment","invoice_id":"sale","store_id":"store","stable_key":"btcpay:store:invoice:sale:payment:pay"}'
            WHERE id='pa';
        INSERT INTO journal_entries(id,workspace_id,profile_id,wallet_id,transaction_id,occurred_at,entry_type,asset,quantity,created_at)
            SELECT id,'ws','p','main',id,occurred_at,'acquisition',asset,amount,created_at FROM transactions WHERE id='pa';
        INSERT INTO btcpay_provenance_records(id,workspace_id,profile_id,backend_name,store_id,record_type,stable_key,
            invoice_id,order_id,status,raw_json,created_at,updated_at)
            VALUES('inv','ws','p','shop','store','invoice','btcpay:store:invoice:sale',
                'sale','webshop-1','Settled','{"payments":[{"id":"pay"}]}','fixed','fixed');
        INSERT INTO btcpay_provenance_records(id,workspace_id,profile_id,backend_name,store_id,record_type,stable_key,
            invoice_id,order_id,status,raw_json,created_at,updated_at,payment_method_id,payment_id,amount,asset)
            SELECT 'pay','ws','p','shop','store','payment',external_id,
                'sale','webshop-1','Settled','{"id":"pay"}','fixed','fixed','BTC-LNURL','pay',amount,'BTC'
                FROM transactions WHERE id='pa';
    "#,
    );
    let conn = book.connection();
    let buckets = coverage(conn, 1);
    assert_eq!(buckets["fully_traced"]["tx_count"], 1, "{buckets}");
    assert_eq!(buckets["not_classified"]["tx_count"], 2);
    for change in [
        "UPDATE transactions SET payment_hash='bad' WHERE id='pa'",
        "UPDATE transactions SET raw_json=json_set(raw_json,'$.invoice_id','wrong') WHERE id='pa'",
        "UPDATE transactions SET raw_json=json_set(raw_json,'$.record_type','payout') WHERE id='pa'",
        "UPDATE btcpay_provenance_records SET payment_hash=printf('%064d',1) WHERE id='pay'",
        "UPDATE profiles SET journal_input_version=8",
        "INSERT INTO source_funds_links(id,workspace_id,profile_id,from_source_id,to_transaction_id,link_type,state,confidence,method,asset,allocation_amount,allocation_policy,created_at,updated_at) VALUES('no','ws','p','sa','pa','manual_source','rejected','strong','manual','BTC',1500000000,'explicit','fixed','fixed')",
    ] {
        conn.execute_batch("SAVEPOINT change_evidence").unwrap();
        conn.execute_batch(change).unwrap();
        assert_eq!(coverage(conn,1)["untraced"]["tx_count"],1,"{change}");
        conn.execute_batch("ROLLBACK TO change_evidence; RELEASE change_evidence").unwrap();
    }
}

#[test]
fn btcpay_orders_fund_one_payment_only_with_current_unambiguous_history() {
    // Two Lightning orders with separate incoming fees fund one supplier payment.
    // The fee entries deliberately sort before their receipts.
    let (_root, book) = open(
        r#"
        DELETE FROM source_funds_links;
        DELETE FROM journal_custody_decisions;
        DELETE FROM journal_quantity_postings;
        UPDATE profiles SET last_processed_tx_count=7;
        UPDATE wallets SET config_json='{"sync_source":"btcpay","payment_method_id":"BTC-ARK","backend":"shop","store_id":"store"}' WHERE id='main';
        UPDATE transactions SET confirmed_at=occurred_at;
        UPDATE transactions SET payment_hash=printf('%064d',rowid), payment_hash_source='btcpay_bark',
            external_id='btcpay:store:invoice:inv-'||id||':payment:'||printf('%064d',rowid),
            description='BTCPay payment · private-'||id,
            raw_json=json_object('source','btcpay_bark_wallet','part','principal','kind','lightning-receive',
                'store_id','store','bark_row_id',id,'fee_msat',1000,'amount_msat',amount-1000,
                '_kassiber_bark_sync',json('true'),'bark_payment_hash',printf('%064d',rowid))
            WHERE id IN ('pa','pb');
        INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,
            fiat_rate,excluded,occurred_at,confirmed_at,created_at,kind,external_id,raw_json)
            SELECT 'fee-'||id,workspace_id,profile_id,wallet_id,'fee-'||id,'BTC','outbound',0,1000,50000,0,
                occurred_at,confirmed_at,'0','fee','btcpay-bark:store:'||id||':fee',
                json_set(json_remove(raw_json,'$._kassiber_bark_sync'),'$.part','fee')
            FROM transactions WHERE id IN ('pa','pb');
        UPDATE transactions SET fee=3538000,external_id='btcpay-bark:store:send',
            raw_json='{"source":"btcpay_bark_wallet","part":"principal","kind":"send-onchain","store_id":"store","bark_row_id":"send","_kassiber_provenance":{"import_source":"btcpay-bark"}}'
            WHERE id='r';
        INSERT INTO btcpay_provenance_records(id,workspace_id,profile_id,backend_name,store_id,record_type,stable_key,
            invoice_id,order_id,status,raw_json,created_at,updated_at)
            SELECT 'inv-'||id,'ws','p','shop','store','invoice','btcpay:store:invoice:inv-'||id,
                'inv-'||id,'private-'||id,'Settled',json_object('payments',json_array(json_object('id',payment_hash))),'fixed','fixed'
                FROM transactions WHERE id IN ('pa','pb');
        INSERT INTO btcpay_provenance_records(id,workspace_id,profile_id,backend_name,store_id,record_type,stable_key,
            invoice_id,order_id,status,raw_json,created_at,updated_at,payment_method_id,payment_id,payment_hash,amount,asset)
            SELECT 'pay-'||id,'ws','p','shop','store','payment',external_id,
                'inv-'||id,'private-'||id,'Settled',json_object('id',payment_hash),'fixed','fixed','BTC-LN',payment_hash,payment_hash,amount,'BTC'
                FROM transactions WHERE id IN ('pa','pb');
        INSERT INTO journal_entries(id,workspace_id,profile_id,wallet_id,transaction_id,occurred_at,entry_type,asset,quantity,created_at)
            SELECT id,'ws','p','main',id,occurred_at,'acquisition',asset,amount,created_at FROM transactions WHERE id IN ('pa','pb');
        INSERT INTO journal_quantity_postings(posting_id,workspace_id,profile_id,transaction_id,asset,location_kind,location_id,amount_msat,state,created_at)
            SELECT 'wallet-'||id,'ws','p',id,'BTC','wallet','main',-amount-fee,'observed','fixed' FROM transactions WHERE wallet_id='main' AND direction='outbound'
            UNION ALL SELECT 'fee-'||id,'ws','p',id,'BTC','fee','network_fee',fee,'external_confirmed','fixed' FROM transactions WHERE wallet_id='main' AND direction='outbound'
            UNION ALL SELECT 'external','ws','p','r','BTC','external','supplier',amount,'external_confirmed','fixed' FROM transactions WHERE id='r';
    "#,
    );
    let conn = book.connection();
    let preview = |mode: &str, options: serde_json::Value| {
        let args=kassiber_pytext::loads(&serde_json::json!({"target_transaction":"r","reveal_mode":mode,"evidence_grades":true,"report_options":options}).to_string()).unwrap();
        let data =
            kassiber_reports::execute(conn, "ui.source_funds.review_context", &args).unwrap();
        kassiber_custody::codec::to_json(&data)
    };
    let summary = || preview("labels_only", serde_json::json!({}));
    let original = summary();
    let report = &original["report"];
    assert_eq!(coverage(conn, 3)["fully_traced"]["tx_count"], 2);
    assert_eq!(report["target"]["data_provenance"], "platform_export");
    assert_eq!(report["explain_gates"]["exportable"], true, "{report}");
    assert_eq!(
        report["allocations"]["gross_source_requirement"][0]["amount_msat"],
        2699998000_i64
    );
    assert_eq!(
        report["graph"]["edges"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["source_backing"] == "btcpay_record"
                && e["evidence_grade"] == "declared_source")
            .count(),
        2
    );
    assert!(!report.to_string().contains("private-"));
    assert_eq!(original["btcpay_receipts"].as_array().unwrap().len(), 2);
    let confirmed_read = r#"INSERT INTO freshness_source_states(profile_id,source_key,source_type,source_label,
        last_success_at,updated_at,checkpoint_json) VALUES('p','onchain_wallet:main','onchain_wallet','Bark','2026-01-03T00:00:00Z','fixed',
            '{"backend":{"kind":"btcpay","name":"shop"},"store_id":"store","payment_method_id":"BTC-ARK",
              "btcpay_pages":{"0":{"rows":2,"stable_ids":["charge","send"]}}}');"#;
    // Both reserved adapter stamps survive reorgs. Neither can overrule
    // a pending or absent send in a tied or newer successful wallet read.
    for lightning in [false, true] {
        conn.execute_batch("SAVEPOINT stamped").unwrap();
        if lightning {
            conn.execute_batch(
                "UPDATE transactions SET raw_json=json_set(
                json_remove(raw_json,'$._kassiber_provenance'),'$.kind','lightning-send',
                '$._kassiber_bark_sync',json('true')) WHERE id='r'",
            )
            .unwrap();
        }
        conn.execute_batch(confirmed_read).unwrap();
        conn.execute_batch("INSERT INTO freshness_source_states(profile_id,source_key,source_type,source_label,
            last_success_at,updated_at,checkpoint_json) SELECT profile_id,'btcpay_wallet:main','btcpay_wallet',source_label,
            '2026-01-03T01:00:00+01:00',updated_at,checkpoint_json FROM freshness_source_states
            WHERE source_key='onchain_wallet:main'").unwrap();
        assert_eq!(summary()["report"]["explain_gates"]["exportable"], true);
        conn.execute_batch(
            "UPDATE freshness_source_states SET checkpoint_json=json_set(checkpoint_json,
            '$.btcpay_pages.0.pending_ids',json_array('send')) WHERE source_type='btcpay_wallet'",
        )
        .unwrap();
        assert_eq!(summary()["report"]["explain_gates"]["exportable"], false);
        conn.execute_batch("UPDATE freshness_source_states SET last_success_at='2026-01-04T00:00:00Z',
            checkpoint_json=json_set(checkpoint_json,'$.btcpay_pages',json('{}')) WHERE source_type='btcpay_wallet'").unwrap();
        assert_eq!(summary()["report"]["explain_gates"]["exportable"], false);
        conn.execute_batch("ROLLBACK TO stamped; RELEASE stamped")
            .unwrap();
    }
    // A native Ark send has no Lightning or chain marker. It must match
    // the original import fingerprint and this wallet's synced movement.
    conn.execute_batch(r#"SAVEPOINT ark_send;
        UPDATE transactions SET fingerprint='0a2bb0d8e4b71ed1dbe2d21598e7a8a4d50f278968a60be514cf31c392d5cfb2',
            raw_json=json_set(json_remove(raw_json,'$._kassiber_provenance'),'$.kind','ark-send',
                '$.amount_msat',-amount-fee,'$.fee_msat',fee) WHERE id='r';"#).unwrap();
    assert_eq!(summary()["report"]["explain_gates"]["exportable"], false);
    conn.execute_batch(confirmed_read).unwrap();
    assert_eq!(summary()["report"]["explain_gates"]["exportable"], true);
    // A native refresh can be the first history read or supersede a
    // conversion. An older copy must never restore a now-pending send.
    conn.execute_batch("SAVEPOINT native;
        UPDATE freshness_source_states SET source_key='btcpay_wallet:main', source_type='btcpay_wallet';").unwrap();
    assert_eq!(summary()["report"]["explain_gates"]["exportable"], true);
    conn.execute_batch("INSERT INTO freshness_source_states(profile_id,source_key,source_type,source_label,
        last_success_at,updated_at,checkpoint_json) SELECT profile_id,'onchain_wallet:main','onchain_wallet',source_label,
        '2026-01-02T00:00:00Z',updated_at,json_set(checkpoint_json,'$.btcpay_pages.0.pending_ids',json_array('send'))
        FROM freshness_source_states WHERE source_key='btcpay_wallet:main'").unwrap();
    assert_eq!(summary()["report"]["explain_gates"]["exportable"], true);
    for instant in ["2026-01-03T01:00:00+01:00", "2026-01-04T00:00:00Z"] {
        conn.execute("UPDATE freshness_source_states SET last_success_at=? WHERE source_type='onchain_wallet'", [instant]).unwrap();
        assert_eq!(summary()["report"]["explain_gates"]["exportable"], false);
    }
    conn.execute_batch("ROLLBACK TO native; RELEASE native")
        .unwrap();
    for change in [
        "UPDATE transactions SET fingerprint='wrong' WHERE id='r'",
        "UPDATE transactions SET confirmed_at=NULL WHERE id='r'",
        "UPDATE transactions SET raw_json=json_set(raw_json,'$.fee_msat',1) WHERE id='r'",
        "UPDATE freshness_source_states SET checkpoint_json=json_set(checkpoint_json,'$.backend.name','elsewhere')",
        "UPDATE freshness_source_states SET checkpoint_json=json_set(checkpoint_json,'$.btcpay_pages.0.stable_ids[1]','other')",
        "UPDATE freshness_source_states SET checkpoint_json=json_set(checkpoint_json,'$.btcpay_pages.0.stable_ids[0]','send')",
        "UPDATE freshness_source_states SET checkpoint_json=json_set(checkpoint_json,'$.btcpay_pages.0.pending_ids',json_array('send'))",
    ] {
        conn.execute_batch("SAVEPOINT change_send").unwrap();
        conn.execute_batch(change).unwrap();
        assert_eq!(summary()["report"]["explain_gates"]["exportable"],false,"{change}");
        conn.execute_batch("ROLLBACK TO change_send; RELEASE change_send").unwrap();
    }
    // Standalone maintenance fees consume the available balance, without
    // creating an acquisition or shifting the fee onto the next receipt.
    conn.execute_batch(r#"
        UPDATE profiles SET last_processed_tx_count=8;
        INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,
            fiat_rate,excluded,occurred_at,confirmed_at,created_at,kind,external_id,raw_json) VALUES
            ('charge','ws','p','main','09aeb91e1d6aa9bed0155214f940ad31fa5f5e4671c36b44ca5750e069ed5325',
             'BTC','outbound',0,1000,50000,0,'2026-01-01T00:00:30Z','2026-01-01T00:00:30Z','d','fee',
             'btcpay-bark:store:charge','{"source":"btcpay_bark_wallet","part":"principal","kind":"refresh",
               "store_id":"store","bark_row_id":"charge","amount_msat":-1000,"fee_msat":1000}');
        INSERT INTO journal_quantity_postings(posting_id,workspace_id,profile_id,transaction_id,asset,location_kind,location_id,amount_msat,state,created_at) VALUES
            ('wallet-charge','ws','p','charge','BTC','wallet','main',-1000,'observed','fixed'),
            ('fee-charge','ws','p','charge','BTC','fee','network_fee',1000,'external_confirmed','fixed');"#).unwrap();
    assert_eq!(summary()["report"]["explain_gates"]["exportable"], false);
    conn.execute_batch("UPDATE transactions SET fee=3537000, fingerprint='ee00065e486cdf238f9bfdd0af17bb6f3ebcf9eb0fd991f8da03ed503f5ad49a',
            raw_json=json_set(raw_json,'$.kind','exit','$.fee_msat',3537000,'$.amount_msat',-2699997000) WHERE id='r';
        UPDATE journal_quantity_postings SET amount_msat=-2699997000 WHERE posting_id='wallet-r';
        UPDATE journal_quantity_postings SET amount_msat=3537000 WHERE posting_id='fee-r';").unwrap();
    assert_eq!(summary()["report"]["explain_gates"]["exportable"], true);
    conn.execute_batch("ROLLBACK TO ark_send; RELEASE ark_send")
        .unwrap();
    let detailed = preview(
        "standard",
        serde_json::json!({"reveal_overrides":{"pa":"hide"}}),
    );
    assert!(!detailed["report"].to_string().contains("private-pa"));
    assert!(!detailed["report"]
        .to_string()
        .contains("btcpay:store:invoice:"));
    assert_eq!(
        detailed["report"]["disclosure_preview"]["btcpay_receipts"][0]["order_id"],
        "private-pb"
    );
    let model = dict([
        (
            "report",
            kassiber_pytext::loads(&detailed["report"].to_string()).unwrap(),
        ),
        ("snapshot_hash", s("0".repeat(64))),
        ("generated_at", s("2026-01-05T00:00:00Z")),
    ]);
    let document = kassiber_reports::report_design::source_funds(&model);
    let cells = document
        .sections
        .iter()
        .flat_map(|s| &s.blocks)
        .filter_map(|block| match block {
            kassiber_reports::report_design::Block::Table(t) if t.id == "graph_nodes" => Some(t),
            _ => None,
        })
        .flat_map(|table| table.rows.iter().flatten())
        .map(|cell| cell.display(document.lang))
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        cells.contains("private-pb") && cells.contains("inv-pb"),
        "{cells}"
    );
    assert!(!cells.contains("private-pa") && !cells.contains("inv-pa"));
    let omitted = preview("full", serde_json::json!({"omit_sections":["graph_nodes"]}));
    assert!(!omitted["report"].to_string().contains("private-"));
    conn.execute(
        "UPDATE btcpay_provenance_records SET order_id='edited' WHERE invoice_id='inv-pa'",
        [],
    )
    .unwrap();
    assert_ne!(
        original["review_fingerprint"],
        summary()["review_fingerprint"]
    );
    // The same spend can instead go to a verified exchange deposit. Its
    // receiving side must not acquire a second origin or bypass quarantine.
    conn.execute_batch("SAVEPOINT deposit;
        DELETE FROM journal_quantity_postings WHERE posting_id='external';
        UPDATE transactions SET amount=2696460000 WHERE id='c';
        UPDATE wallets SET kind='kraken' WHERE id='cold';
        INSERT INTO journal_custody_decisions(decision_id,workspace_id,profile_id,source_transaction_id,target_transaction_id,
          source_observation_hash,source_start_msat,source_end_msat,target_observation_hash,target_start_msat,target_end_msat,
          source_wallet_id,target_wallet_id,source_network,target_network,source_rail,target_rail,source_asset,target_asset,
          state,basis_state,reason,occurred_at,target_occurred_at,created_at)
        VALUES(printf('%064d',1),'ws','p','r','c',printf('%064d',2),0,2696460000,printf('%064d',3),0,2696460000,
          'main','cold','regtest','regtest','bitcoin','bitcoin','BTC','BTC','internal_verified','eligible','exchange_txid_exact',
          '2026-01-02T00:00:00Z','2026-01-03T00:00:00Z','fixed');").unwrap();
    let deposit = || {
        let args = dict([
            ("target_transaction", s("c")),
            ("evidence_grades", Value::Bool(true)),
        ]);
        kassiber_custody::codec::to_json(
            &kassiber_reports::execute(conn, "reports.source-funds", &args).unwrap(),
        )
    };
    let transfer = deposit();
    assert_eq!(transfer["explain_gates"]["exportable"], true, "{transfer}");
    assert_eq!(coverage(conn, 3)["fully_traced"]["tx_count"], 3);
    assert_eq!(transfer["overview"]["root_source_count"], 2);
    conn.execute_batch(
        "INSERT INTO journal_quarantines(transaction_id,workspace_id,profile_id,reason,created_at)
        VALUES('c','ws','p','custody_basis_barrier','fixed')",
    )
    .unwrap();
    assert_eq!(deposit()["explain_gates"]["exportable"], false);
    conn.execute_batch("ROLLBACK TO deposit; RELEASE deposit")
        .unwrap();
    // Both excluded and file-imported rows break continuity from the
    // earliest uncertain observation, including the instant of the spend.
    for change in [
        "UPDATE transactions SET excluded=1 WHERE id='t'; UPDATE profiles SET last_processed_tx_count=6;",
        "INSERT INTO import_batches(id,workspace_id,profile_id,wallet_id,source_format,imported_at,rows_inserted,rows_read)
             VALUES('run','ws','p','main','custom_csv','2026-01-05T00:00:00Z',1,1);
         INSERT INTO import_batch_transactions(batch_id,transaction_id) VALUES('run','t');",
    ] {
        conn.execute_batch("SAVEPOINT boundary; UPDATE transactions SET wallet_id='main' WHERE id='t'").unwrap();
        conn.execute_batch(change).unwrap();
        assert_eq!(summary()["report"]["explain_gates"]["exportable"],true,"{change}");
        conn.execute_batch("UPDATE transactions SET occurred_at='2026-01-02T01:00:00+01:00' WHERE id='t'").unwrap();
        assert_eq!(summary()["report"]["explain_gates"]["exportable"],false,"{change}");
        conn.execute_batch("ROLLBACK TO boundary; RELEASE boundary").unwrap();
    }
    // A partial spend can use the only prior receipt. A second receipt at
    // the same instant as the spend makes that choice ambiguous, even if
    // its database row was created later.
    conn.execute_batch(
        "SAVEPOINT tied_receipt;
         UPDATE transactions SET amount=1000000000 WHERE id='r';
         UPDATE journal_quantity_postings SET amount_msat=-1003538000 WHERE posting_id='wallet-r';
         UPDATE journal_quantity_postings SET amount_msat=1000000000 WHERE posting_id='external';
         UPDATE transactions SET occurred_at='2026-01-03T00:00:00Z',confirmed_at='2026-01-03T00:00:00Z',
            created_at='z' WHERE id IN ('pb','fee-pb');
         UPDATE journal_entries SET occurred_at='2026-01-03T00:00:00Z' WHERE transaction_id='pb';",
    )
    .unwrap();
    assert_eq!(summary()["report"]["explain_gates"]["exportable"], true);
    conn.execute_batch(
        "UPDATE transactions SET occurred_at='2026-01-02T00:00:00Z',confirmed_at='2026-01-02T00:00:00Z'
            WHERE id IN ('pb','fee-pb');
         UPDATE journal_entries SET occurred_at='2026-01-02T00:00:00Z' WHERE transaction_id='pb';",
    )
    .unwrap();
    assert_eq!(summary()["report"]["explain_gates"]["exportable"], false);
    conn.execute_batch("ROLLBACK TO tied_receipt; RELEASE tied_receipt")
        .unwrap();
    for change in [
        "UPDATE profiles SET journal_input_version=8",
        "UPDATE btcpay_provenance_records SET raw_json='{\"payments\":[]}' WHERE id='inv-pa'",
        "UPDATE btcpay_provenance_records SET status='Invalid' WHERE id='inv-pa'",
        "UPDATE btcpay_provenance_records SET backend_name='another' WHERE id='pay-pa'",
        "UPDATE btcpay_provenance_records SET amount=amount+1 WHERE id='pay-pa'",
        "UPDATE transactions SET raw_json=json_remove(raw_json,'$._kassiber_bark_sync') WHERE id='pa'",
        "UPDATE transactions SET payment_hash=(SELECT payment_hash FROM transactions WHERE id='pa') WHERE id='c'",
        "UPDATE transactions SET fee=fee+1 WHERE id='fee-pb'",
        "UPDATE transactions SET amount=amount-1 WHERE id='r'; UPDATE journal_quantity_postings SET amount_msat=amount_msat+1 WHERE posting_id='wallet-r'; UPDATE journal_quantity_postings SET amount_msat=amount_msat-1 WHERE posting_id='external'",
        "UPDATE journal_entries SET quantity=quantity-1 WHERE transaction_id='pa'",
        "INSERT INTO journal_quarantines(transaction_id,workspace_id,profile_id,reason,created_at) VALUES('pa','ws','p','custody_basis_barrier','fixed')",
        "INSERT INTO commercial_links(id,workspace_id,profile_id,btcpay_record_id,transaction_id,link_type,state,created_at,updated_at) VALUES('reject','ws','p','pay-pa','pa','btcpay_payment_transaction','rejected','fixed','fixed')",
        "INSERT INTO source_funds_links(id,workspace_id,profile_id,from_source_id,to_transaction_id,link_type,state,confidence,method,asset,allocation_amount,allocation_policy,created_at,updated_at) VALUES('no','ws','p','sa','pa','manual_source','rejected','strong','manual','BTC',1500000000,'explicit','fixed','fixed')",
    ]{
        conn.execute_batch("SAVEPOINT change_evidence").unwrap();
        conn.execute_batch(change).unwrap();
        assert_eq!(summary()["report"]["explain_gates"]["exportable"],false,"{change}");
        conn.execute_batch("ROLLBACK TO change_evidence; RELEASE change_evidence").unwrap();
    }
}

#[test]
fn btcpay_enriches_a_mapped_descriptor_only_while_the_observation_is_current() {
    use kassiber_custody::evidence;
    use kassiber_store::rusqlite::params;
    use serde_json::json;
    let (_root, book) = open(
        r#"
        DELETE FROM source_funds_links WHERE to_transaction_id='c';
        DELETE FROM journal_custody_decisions;
        UPDATE wallets SET kind='descriptor',config_json='{"chain":"bitcoin","network":"main",
            "btcpay_provenance":[{"backend":"shop","store_id":"store","payment_method_id":"BTC-CHAIN"}]}' WHERE id='cold';
        INSERT INTO journal_entries(id,workspace_id,profile_id,wallet_id,transaction_id,occurred_at,entry_type,asset,quantity,created_at)
            SELECT id,'ws','p','cold',id,occurred_at,'acquisition',asset,amount,created_at FROM transactions WHERE id='c';
        INSERT INTO btcpay_provenance_records(id,workspace_id,profile_id,backend_name,store_id,record_type,stable_key,
            invoice_id,order_id,status,raw_json,created_at,updated_at)
            VALUES('inv','ws','p','shop','store','invoice','btcpay:store:invoice:sale',
                'sale','webshop-1','Settled','{"payments":[{"id":"pay"}]}','fixed','fixed');
        INSERT INTO btcpay_provenance_records(id,workspace_id,profile_id,backend_name,store_id,record_type,stable_key,
            invoice_id,order_id,status,raw_json,created_at,updated_at,payment_method_id,payment_id,txid,amount,asset)
            SELECT 'pay','ws','p','shop','store','payment','btcpay:store:invoice:sale:payment:pay',
                'sale','webshop-1','Settled','{"id":"pay"}','fixed','fixed','BTC-CHAIN','pay',printf('%064d',123),amount,'BTC'
                FROM transactions WHERE id='c';
    "#,
    );
    let conn = book.connection();
    let txid = format!("{:064}", 123);
    let own = "00141111111111111111111111111111111111111111";
    let raw = json!({"txid":txid,"vin":[{"txid":"f".repeat(64),"vout":0}],
        "vout":[{"scriptpubkey":own,"value":2_692_060}],"observer_owned_scripts":[own]})
    .to_string();
    let row = json!({"wallet_id":"cold","direction":"inbound","amount":2_692_060_000_i64,
        "amount_includes_fee":false,"fee":0,"asset":"BTC","external_id":txid,"raw_json":raw});
    conn.execute("UPDATE transactions SET external_id=?, external_id_kind='txid',raw_json=?,confirmed_at=occurred_at WHERE id='c'",params![txid,raw]).unwrap();
    let linked = || {
        report(conn, true)["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["btcpay_reference"]["order_id"] == "webshop-1")
    };
    assert!(!linked());
    conn.execute(r#"INSERT INTO chain_observation_provenance(transaction_id,workspace_id,profile_id,wallet_id,
        authority_version,observer_ids_json,observer_kinds_json,chain,network,application_revision,graph_hash,
        quantity_hash,fee_attribution,observed_at,updated_at) VALUES('c','ws','p','cold',1,'["observer"]',
        '["bitcoinrpc"]','bitcoin','main','test-rev',?,?,'exact','fixed','fixed')"#,
        params![evidence::graph_hash(&row["raw_json"]).unwrap().0,evidence::observed_hash(&row).unwrap().0]).unwrap();
    assert!(linked());
    assert_eq!(
        report(conn, true)["target"]["data_provenance"],
        "chain_sync"
    );
    conn.execute(
        "UPDATE chain_observation_provenance SET graph_hash=printf('%064d',0)",
        [],
    )
    .unwrap();
    assert!(!linked());
}
