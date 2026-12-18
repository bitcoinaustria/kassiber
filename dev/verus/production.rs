// Appended to the existing book_settings test module by production.sh.
mod histories;
use kassiber_custody::quantity::allocation::allocate_msat_fifo;
use kassiber_tax_core::decimal::Decimal;

#[test]
fn fifo_intersections() {
    // All lists of up to three buckets of size 0..=2, including empty
    // lists, leading/trailing zeroes, partial requests and overdraws.
    let mut cases = vec![vec![]];
    for len in 1..=3 {
        for code in 0..3u32.pow(len) {
            cases.push((0..len).map(|i| code / 3u32.pow(i) % 3).collect());
        }
    }
    let buckets = |ns: &[u32]| {
        Value::Array(
            ns.iter()
                .enumerate()
                .map(|(i, n)| json!([i.to_string(), n]))
                .collect(),
        )
    };
    let residuals = |ns: &[u32], requested: u32| {
        let mut end = 0;
        buckets(
            &ns.iter()
                .map(|&n| {
                    end += n;
                    n.min(end.saturating_sub(requested))
                })
                .collect::<Vec<_>>(),
        )
    };
    for a in &cases {
        for b in &cases {
            for n in 0..=7 {
                let actual = allocate_msat_fifo(&buckets(a), &buckets(b), Some(&json!(n)));
                if n > a.iter().sum::<u32>() || n > b.iter().sum::<u32>() {
                    assert_eq!(
                        actual.unwrap_err().code,
                        "custody_allocation_insufficient_capacity"
                    );
                    continue;
                }
                // Independent oracle. Intersect every pair of absolute
                // intervals with the requested prefix, without cursors.
                let mut cells = vec![];
                for (i, &x) in a.iter().enumerate() {
                    let s: u32 = a[..i].iter().sum();
                    for (j, &y) in b.iter().enumerate() {
                        let t: u32 = b[..j].iter().sum();
                        let lo = s.max(t);
                        let hi = n.min(s + x).min(t + y);
                        if lo < hi {
                            cells.push(json!({"$type":"DeterministicAllocationCell",
                                "source_id":i.to_string(), "sink_id":j.to_string(),
                                "source_start_msat":lo-s, "sink_start_msat":lo-t, "amount_msat":hi-lo}));
                        }
                    }
                }
                let actual = actual.unwrap();
                assert_eq!(actual["cells"], json!(cells));
                assert_eq!(actual["allocated_msat"], n);
                assert_eq!(actual["source_remaining"], residuals(a, n));
                assert_eq!(actual["sink_remaining"], residuals(b, n));
            }
        }
    }
    let huge: Value = serde_json::from_str("340282366920938463463374607431768211456").unwrap();
    let result = allocate_msat_fifo(
        &json!([["a", huge], ["b", 1]]),
        &json!([["c", 1], ["d", huge]]),
        None,
    )
    .unwrap();
    assert_eq!(
        result["cells"][2]["sink_start_msat"].to_string(),
        u128::MAX.to_string()
    );
    assert_eq!(result["cells"][2]["amount_msat"], 1);
    assert_eq!(result["sink_remaining"], json!([["c", 0], ["d", 0]]));
}

fn exact_amount(v: &Value) -> Decimal {
    Decimal::from_canonical(v.as_str().unwrap()).unwrap()
}

#[test]
fn many_wallet_hops_and_final_sale() {
    // A fee is consumed before each principal. Carry the entire remaining
    // lot through 100 moves, then sell every remaining unit exactly once.
    for method in ["fifo", "moving_average"] {
        let mut rows = vec![buy(1, "2024-01-01", "A", "101E0", "303E0")];
        for i in 0..100 {
            let (src, dst) = if i % 2 == 0 { ("A", "B") } else { ("B", "A") };
            rows.push(mv(
                i + 2,
                "2024-02-01",
                src,
                dst,
                &format!("{}E0", 101 - i),
                &format!("{}E0", 100 - i),
                "5E0",
            ));
        }
        rows.push(sell(102, "2024-03-01", "A", "1E0", "7E0"));
        let response = run(generic(), method, "wallet", rows.clone());
        assert_eq!(response["ok"], true, "{response}");
        let gl = response["assets"][0]["gain_losses"].as_array().unwrap();
        assert_eq!(gl.len(), 101);
        for item in gl {
            assert_eq!(item["lot"], 1);
            assert_eq!(exact_amount(&item["crypto_amount"]), Decimal::from(1i64));
            assert_eq!(exact_amount(&item["fiat_cost_basis"]), Decimal::from(3i64));
        }
        rows.push(sell(103, "2024-03-02", "A", "1E-11", "1E0"));
        let refused = run(generic(), method, "wallet", rows);
        assert_eq!(refused["ok"], false, "{refused}");
    }
}

#[test]
fn austrian_pool_recomputes_recurring_average() {
    // A's two lots cost 10 for 3 units. B's unrelated purchase must not
    // change the average. Check each 32-digit result without f64 tolerance.
    let mut rows = vec![
        buy(1, "2024-01-01", "A", "1E0", "2E0"),
        buy(2, "2024-01-02", "A", "2E0", "8E0"),
        buy(3, "2024-01-03", "B", "1E0", "500E0"),
        sell(4, "2024-02-01", "A", "2E0", "20E0"),
        sell(5, "2024-03-01", "A", "1E0", "10E0"),
    ];
    for row in &mut rows {
        row["notes"] = json!(format!(
            "at_regime=neu at_pool={}",
            row["exchange"].as_str().unwrap()
        ));
        row["ts"]["vienna_date"] = row["ts"]["date"].clone();
    }
    let response = run(json!({"kind":"at"}), "moving_average_at", "global", rows);
    assert_eq!(response["ok"], true, "{response}");
    let gl = response["assets"][0]["gain_losses"].as_array().unwrap();
    assert_eq!(gl.len(), 3);
    for (item, (lot, digit)) in gl.iter().zip([(1, 3), (2, 4), (2, 3)]) {
        assert_eq!(item["lot"], lot);
        let expected = format!("3.{}{digit}", "3".repeat(30));
        assert_eq!(
            exact_amount(&item["fiat_cost_basis"]),
            expected.parse::<Decimal>().unwrap()
        );
    }
}

#[test]
fn suspended_residual_and_disputed_claims_stay_ineligible() {
    use kassiber_custody::quantity::{project, runtime::tax_eligibility};
    let hash = "a".repeat(64);
    let observation = json!({"quantity_hash":hash, "evidence_detail_hash":"b".repeat(64),
        "transaction_id":"tx", "anchor_transaction_id":"tx", "wallet_id":"w", "profile_id":"p",
        "asset":"BTC", "direction":"outbound", "amount_msat":10, "fee_msat":0,
        "occurred_at":"2025-01-01T00:00:00Z"});
    let canonical = json!({"events":[{"legs":[observation], "observation_aliases":[["tx",hash]],
        "event_key":{"chain":"bitcoin","network":"main","native_namespace":"chain","native_event_id":"e"}}]});
    let claim = |id: &str, state: &str, end: u64| {
        json!({"claim_id":id, "state":state,
        "priority":{"value":10}, "reason":"test",
        "source":{"observation_hash":hash,"start_msat":0,"end_msat":end}})
    };
    let check = |claims: &[Value], issues: &[Value]| {
        let projection = project(std::slice::from_ref(&observation), claims).unwrap();
        tax_eligibility(&canonical, &projection, issues, &json!({})).unwrap()
    };
    let suspended = check(&[claim("hold", "custody_suspense", 3)], &[]);
    assert_eq!(suspended["eligible_decisions"], json!([]));
    assert_eq!(suspended["ineligible_slices"].as_array().unwrap().len(), 2);
    let confirmed = claim("a", "external_confirmed", 10);
    let disputed = check(
        &[confirmed.clone(), claim("b", "external_confirmed", 10)],
        &[],
    );
    assert_eq!(disputed["eligible_decisions"], json!([]));
    assert_eq!(disputed["ineligible_slices"].as_array().unwrap().len(), 1);
    let held = check(
        &[confirmed],
        &[json!({"issue_type":"custody_gap_review_hold","transaction_ids":["tx"]})],
    );
    assert_eq!(held["eligible_decisions"], json!([]));
    assert_eq!(
        check(&[], &[])["eligible_decisions"][0]["state"],
        "external_presumed"
    );
}

#[test]
fn revising_a_transfer_changes_the_later_sales_basis() {
    use kassiber_custody::{finalized_projection, ledger_request, quantity};
    const BTC: u64 = 100_000_000_000;
    let profile = json!({"id":"p","label":"Owner","tax_country":"generic","fiat_currency":"EUR",
        "gains_algorithm":"FIFO","cost_basis_pool_scope":"wallet","tax_long_term_days":365});
    let wallets = ["A", "B"].map(|id| (json!(id), json!({"id":id,"label":id})));
    let mut rows = json!({});
    let mut observations = vec![];
    let mut events = vec![];
    for (i, (id, wallet, direction, price)) in [
        ("buy", "A", "inbound", 100),
        ("send", "A", "outbound", 200),
        ("receive", "B", "inbound", 200),
        ("sale", "B", "outbound", 300),
    ]
    .into_iter()
    .enumerate()
    {
        let hash = format!("{i:064x}");
        let date = format!("2025-01-0{}T12:00:00Z", i + 1);
        let key = json!({"chain":"bitcoin","network":"main","native_namespace":"source","native_event_id":id});
        let leg = json!({"transaction_id":id,"anchor_transaction_id":id,"wallet_id":wallet,
            "profile_id":"p","asset":"BTC","direction":direction,"amount_msat":BTC,"fee_msat":0,
            "occurred_at":date,"quantity_hash":hash,"evidence_detail_hash":"b".repeat(64),"event_key":key});
        events.push(json!({"event_key":key,"observation_aliases":[[id,hash]],"legs":[leg]}));
        observations.push(leg);
        rows[id] = json!({"id":id,"wallet_id":wallet,"wallet_label":wallet,"asset":"BTC","amount":BTC,"fee":0,
            "direction":direction,"occurred_at":date,"fiat_rate_exact":price.to_string(),"fiat_currency":"EUR",
            "kind":if direction=="inbound" {"buy"} else {"sell"}});
    }
    let canonical = json!({"events":events});
    let slice = |i: usize| json!({"observation_hash":observations[i]["quantity_hash"],"start_msat":0,"end_msat":BTC});
    let reviewed = json!({"claim_id":"move","state":"internal_reviewed","reason":"reviewed",
        "priority":{"value":10},"source":slice(1),"target":slice(2)});
    let rebuild = |claims: &[Value]| {
        let projection = quantity::project(&observations, claims).unwrap();
        let eligibility =
            quantity::runtime::tax_eligibility(&canonical, &projection, &[], &rows).unwrap();
        let eligible: Vec<_> = eligibility["eligible_decisions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| &d["source"])
            .collect();
        let result = finalized_projection::primitive(&json!({"op":"finalize","profile":profile,
            "rows":rows,"observations":observations,"events":events,"decisions":projection["decisions"],
            "eligible":eligible,"pool_barriers":[],"payouts":[]}));
        let finalized = &result["expected"];
        assert!(finalized.is_object(), "{result}");
        let ledger_request::Outcome::Request(request) =
            ledger_request::build_request(&profile, finalized, &wallets, "ledger").unwrap()
        else {
            panic!("no finalized rows")
        };
        let report: Value = serde_json::from_str(&kassiber_tax_core::ledger(
            &ledger_request::request_json(&request),
        ))
        .unwrap();
        assert_eq!(report["ok"], true, "{report}");
        assert_eq!(report["quarantines"], json!([]));
        report["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["entry_type"] == "disposal")
            .map(|e| (exact_amount(&e["proceeds"]), exact_amount(&e["cost_basis"])))
            .collect::<Vec<_>>()
    };
    // Two unrelated transactions realize the first sale and start B at
    // 200. Review carries the original 100 instead. Undo must recompute.
    let separate = rebuild(&[]);
    let purchase = Decimal::from(100i64);
    let transfer = Decimal::from(200i64);
    let sale = Decimal::from(300i64);
    assert_eq!(
        separate,
        [
            (transfer.clone(), purchase.clone()),
            (sale.clone(), transfer)
        ]
    );
    assert_eq!(rebuild(&[reviewed]), [(sale, purchase)]);
    assert_eq!(rebuild(&[]), separate);
}
