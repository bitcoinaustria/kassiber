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
    let (_root, book) = open("INSERT INTO journal_quarantines(transaction_id,workspace_id,profile_id,reason,created_at) VALUES('r','ws','p','custody_basis_barrier','fixed');");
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
    let limited = preview("full", "show");
    let target = preview("minimal", "show");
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
                .any(|b| matches!(b, Block::Flow(f) if f.links.iter().any(|l| l.style=="gap"))));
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
