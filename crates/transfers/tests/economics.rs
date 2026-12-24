use kassiber_custody::codec::{from_json, to_json};
use kassiber_store::{rusqlite::Connection, Book};
use kassiber_transfers::{execute, Scope};
use serde_json::{json, Value};

const SCOPE: Scope<'static> = Scope {
    workspace_id: "w",
    profile_id: "p",
};
fn book() -> (tempfile::TempDir, Book) {
    let dir = tempfile::tempdir().unwrap();
    let book = Book::create(dir.path(), None).unwrap();
    book.connection().execute_batch(r#"
    INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','2025-01-01');
    INSERT INTO profiles(id,workspace_id,label,fiat_currency,created_at) VALUES('p','w','Book','EUR','2025-01-01');
    INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES
        ('a','w','p','private label','custom','2025-01-01'),('b','w','p','second','custom','2025-01-01');
    INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,occurred_at,kind,created_at) VALUES
         ('buy','w','p','a','private fingerprint','BTC','inbound',10000000000,0,'2025-02-01T10:00:00Z','buy','2025-02-01'),
         ('send','w','p','a','b','BTC','outbound',997000000,3000000,'2025-02-01T11:00:00Z','withdrawal','2025-02-01'),
         ('recv','w','p','b','c','BTC','inbound',987000000,0,'2025-02-01T11:05:00Z','deposit','2025-02-01');
    UPDATE transactions SET pricing_source_kind='exchange_execution',pricing_provider='Coinfinity',pricing_method='coinfinity_csv',
        fiat_currency='EUR',fiat_value_exact='10200',fiat_rate_exact='102000',
        raw_json='{"Amount EUR":"10150","Total Fee EUR":"50","reference":"private information"}' WHERE id='buy';
    INSERT INTO rates_cache(pair,timestamp,rate,rate_exact,source,fetched_at,granularity) VALUES
        ('BTC-EUR','2025-02-01T09:00:00Z',111,'100000','manual','2025-02-01','hour'),
        ('BTC-EUR','2025-02-01T10:01:00Z',112,'200000','manual','2025-02-01','minute');
    "#).unwrap();
    (dir, book)
}
fn read(c: &Connection, args: Value) -> Value {
    let changes = c.total_changes();
    let out =
        to_json(&execute(c, &SCOPE, "transfers.economics", &from_json(&args).unwrap()).unwrap());
    assert_eq!(changes, c.total_changes());
    assert!(!out.to_string().contains("private"));
    out
}
fn pair(c: &Connection, args: Value) {
    let mut args = args;
    args["tx_out"] = json!("send");
    args["tx_in"] = json!("recv");
    args["kind"] = json!("chain-swap");
    execute(c, &SCOPE, "transfers.pair", &from_json(&args).unwrap()).unwrap();
}
#[test]
fn separates_fill_payment_quote_and_fresh_journal() {
    let (_d, b) = book();
    let c = b.connection();
    let out = read(c, json!({}));
    assert_eq!(out["total"], 1);
    let e = &out["events"][0];
    assert_eq!(e["execution_rate"], "101500");
    assert_eq!(e["payment"], "10200");
    assert_eq!(e["market_value"], "10000");
    assert_eq!(e["premium_pct"], "1.50");
    assert_eq!(e["execution_delta"], "150");
    assert_eq!(e["effective_delta"], "200");
    assert_eq!(e["effective_premium_pct"], "2.00");
    assert_eq!(e["fees"][0]["amount"], "50");
    assert_eq!(out["annual"][0]["priced_count"], 1);
    assert_eq!(out["annual"][0]["average_premium_percent"], "2.00");
    assert!(e["journal"].is_null());
    c.execute_batch("UPDATE profiles SET last_processed_at='2025-02-03',last_processed_tx_count=3,last_processed_input_version=journal_input_version,required_journal_semantics_version=0;
    INSERT INTO journal_entries(id,workspace_id,profile_id,transaction_id,wallet_id,occurred_at,entry_type,asset,quantity,fiat_value_exact,created_at)
    VALUES('entry','w','p','buy','a','2025-02-01','acquisition','BTC',10000000000,'10123.123','2025-02-03');").unwrap();
    c.execute(
        "UPDATE profiles SET journal_semantics_version=?1,required_journal_semantics_version=?1",
        [kassiber_store::semantics::JOURNAL_CALCULATION_SEMANTICS_VERSION],
    )
    .unwrap();
    let updated = read(c, json!({}));
    assert_eq!(updated["journal_current"], true, "{updated}");
    assert_eq!(updated["events"][0]["journal"]["cost_basis"], "10123.123");
    c.execute_batch("UPDATE profiles SET journal_input_version=journal_input_version+1")
        .unwrap();
    assert!(read(c, json!({}))["events"][0]["journal"].is_null());
}
#[test]
fn liquid_trades_use_bitcoin_quotes_without_changing_the_annual_asset() {
    for asset in ["LBTC", "L-BTC"] {
        let (_d, b) = book();
        let c = b.connection();
        c.execute("UPDATE transactions SET asset=? WHERE id='buy'", [asset])
            .unwrap();
        let purchase = read(c, json!({}));
        let event = &purchase["events"][0];
        assert_eq!(event["asset"], asset);
        assert_eq!(event["in"]["asset"], asset);
        assert_eq!(event["in"]["msat"], "10000000000");
        assert_eq!(event["market_value"], "10000");
        assert_eq!(event["premium_pct"], "1.50");
        assert_eq!(event["effective_premium_pct"], "2.00");
        assert_eq!(purchase["annual"][0]["asset"], asset);
        assert_eq!(purchase["annual"][0]["priced_count"], 1);
        assert_eq!(purchase["annual"][0]["average_premium_percent"], "2.00");

        // A sale in USD cannot use the book's EUR quote, a stale quote or a later one.
        c.execute_batch(r#"
            UPDATE transactions SET kind='sell',direction='outbound',fiat_currency='USD',
                pricing_provider='River',pricing_method='river_csv',fiat_value_exact='11880',
                fiat_rate_exact='118800',raw_json='{"Received Currency":"USD","Received Amount":"11940","Fee Currency":"USD","Fee Amount":"60"}'
                WHERE id='buy';
            INSERT INTO rates_cache(pair,timestamp,rate,rate_exact,source,fetched_at) VALUES
                ('BTC-USD','2025-01-31T09:59:59Z',90000,'90000','manual','2025-02-01'),
                ('BTC-USD','2025-02-01T10:00:01Z',130000,'130000','manual','2025-02-01');
        "#).unwrap();
        let unpriced = read(c, json!({}));
        assert!(unpriced["events"][0]["market_value"].is_null());
        assert!(unpriced["events"][0]["effective_premium_pct"].is_null());
        assert_eq!(unpriced["annual"][0]["priced_count"], 0);

        c.execute_batch(
            "INSERT INTO rates_cache(pair,timestamp,rate,rate_exact,source,fetched_at)
            VALUES ('BTC-USD','2025-02-01T10:00:00Z',120000,'120000','manual','2025-02-01')",
        )
        .unwrap();
        let sale = read(c, json!({"annual_index":0}));
        let event = &sale["events"][0];
        assert_eq!(event["kind"], "sell");
        assert_eq!(event["currency"], "USD");
        assert_eq!(event["asset"], asset);
        assert_eq!(event["out"]["asset"], asset);
        assert_eq!(event["out"]["msat"], "10000000000");
        assert_eq!(event["market_value"], "12000");
        assert_eq!(event["premium_pct"], "-0.50");
        assert_eq!(event["effective_premium_pct"], "-1.00");
        assert_eq!(sale["annual"][0]["asset"], asset);
        assert_eq!(sale["annual"][0]["priced_count"], 1);
        assert_eq!(sale["annual"][0]["average_premium_percent"], "-1.00");
    }
}

#[test]
fn liquid_swap_legs_share_bitcoin_quotes_but_stablecoins_require_their_own() {
    for (out, incoming) in [("LBTC", "USDT"), ("USDT", "L-BTC")] {
        let (_d, b) = book();
        let c = b.connection();
        for (id, asset) in [("send", out), ("recv", incoming)] {
            c.execute(
                "UPDATE transactions SET asset=?1, fee=0,
                 raw_json=CASE WHEN ?1='USDT' THEN '{}' ELSE json_object('chain','liquid') END,
                 amount=CASE WHEN ?1='USDT' THEN 1000000000000000 ELSE 5000000000 END
                 WHERE id=?2",
                [asset, id],
            )
            .unwrap();
        }
        pair(c, json!({}));
        let unpriced = read(c, json!({}));
        let swap = &unpriced["events"][0];
        assert!(swap["effective_premium_pct"].is_null());
        let (btc, usdt, premium) = if out == "USDT" {
            ("in_market_value", "out_market_value", "25.00")
        } else {
            ("out_market_value", "in_market_value", "-20.00")
        };
        assert_eq!(swap[btc], "10000");
        assert!(swap[usdt].is_null());
        c.execute_batch(
            "INSERT INTO rates_cache(pair,timestamp,rate,rate_exact,source,fetched_at)
            VALUES ('USDT-EUR','2025-02-01T10:00:00Z',1,'0.8','manual','2025-02-01')",
        )
        .unwrap();
        let priced = read(c, json!({}));
        let swap = &priced["events"][0];
        assert_eq!(swap["out"]["asset"], out);
        assert_eq!(swap["in"]["asset"], incoming);
        assert_eq!(swap[usdt], "8000");
        assert_eq!(swap["effective_premium_pct"], premium);
    }
}

#[test]
fn snapshot_tracks_used_foreign_quotes_across_pages_even_at_the_same_fetch_time() {
    let (_d, b) = book();
    let c = b.connection();
    pair(c, json!({}));
    c.execute_batch(
        "UPDATE transactions SET fiat_currency='USD' WHERE id='buy';
         INSERT INTO rates_cache(pair,timestamp,rate,rate_exact,source,fetched_at)
         VALUES ('BTC-USD','2025-02-01T10:00:00Z',120000,'120000','manual','2025-02-01')",
    )
    .unwrap();
    let first = read(c, json!({"limit":1}));
    assert_eq!(first["events"][0]["transaction_id"], "send");
    let next = || read(c, json!({"offset":1,"limit":1}));
    let second = next();
    assert_eq!(second["snapshot"], first["snapshot"]);
    assert_eq!(second["events"][0]["benchmark"]["rate"], "120000");

    c.execute_batch("UPDATE rates_cache SET rate=1,rate_exact='1' WHERE pair='BTC-EUR'")
        .unwrap();
    assert_eq!(next()["snapshot"], first["snapshot"]);
    c.execute_batch("UPDATE rates_cache SET rate=123456,rate_exact='123456' WHERE pair='BTC-USD'")
        .unwrap();
    let revised = next();
    assert_eq!(revised["events"][0]["benchmark"]["rate"], "123456");
    assert_eq!(revised["input_version"], first["input_version"]);
    assert_ne!(revised["snapshot"], first["snapshot"]);
    for args in [
        json!({"limit":1}),
        json!({"annual_index":0}),
        json!({"group_routes":true}),
    ] {
        assert_eq!(read(c, args)["snapshot"], revised["snapshot"]);
    }
    c.execute_batch("DELETE FROM rates_cache WHERE pair='BTC-USD'")
        .unwrap();
    let missing = next();
    assert!(missing["events"][0]["benchmark"].is_null());
    assert_ne!(missing["snapshot"], revised["snapshot"]);
}

#[test]
fn an_incoming_swap_quote_changes_the_snapshot_even_outside_the_annual_group() {
    let (_d, b) = book();
    let c = b.connection();
    c.execute_batch("UPDATE transactions SET asset='USDT' WHERE id='recv'")
        .unwrap();
    pair(c, json!({}));
    let before = read(c, json!({}));
    assert!(before["events"][0]["in_benchmark"].is_null());
    c.execute_batch(
        "INSERT INTO rates_cache(pair,timestamp,rate,rate_exact,source,fetched_at)
         VALUES ('USDT-EUR','2025-02-01T10:00:00Z',1,'0.8','manual','2025-02-01')",
    )
    .unwrap();
    let after = read(c, json!({}));
    assert_eq!(after["events"][0]["in_benchmark"]["rate"], "0.8");
    assert_ne!(before["snapshot"], after["snapshot"]);
    assert_eq!(
        read(c, json!({"annual_index":0}))["snapshot"],
        after["snapshot"]
    );
}

#[test]
fn unavailable_annual_group_is_distinguishable_from_other_validation_errors() {
    let (_d, b) = book();
    let args = from_json(&json!({"annual_index":1})).unwrap();
    let error = execute(b.connection(), &SCOPE, "transfers.economics", &args).unwrap_err();
    assert_eq!(error.code, "validation");
    assert_eq!(
        to_json(&error.details.unwrap())["unknown_annual_group"],
        true
    );
}

#[test]
fn publication_binds_offsets_and_annual_rows_even_with_identical_inputs_and_graph() {
    let (_d, b) = book();
    let c = b.connection();
    // Current installations also mark the graph dirty on any profile edit.
    // Isolate the publication marker from that incidental invalidation.
    c.execute_batch("DROP TRIGGER chain_index_track_profiles_update")
        .unwrap();
    let pages = || {
        let all = read(c, json!({"limit":1}));
        assert!(all["snapshot"].as_str().is_some_and(|s| !s.is_empty()));
        for args in [
            json!({"offset":1}),
            json!({"group_routes":true}),
            json!({"annual_index":0}),
            json!({"annual_index":0,"offset":1}),
        ] {
            assert_eq!(read(c, args)["snapshot"], all["snapshot"]);
        }
        all
    };
    c.execute_batch(
        "UPDATE profiles SET last_processed_at='2025-02-03T00:00:00.000001Z',
        last_processed_tx_count=3,last_processed_input_version=journal_input_version",
    )
    .unwrap();
    // Publishing the timestamp invalidates the semantics stamp until the
    // writer finishes. Exercise freshness independently of timestamp changes.
    let publish = || {
        c.execute(
        "UPDATE profiles SET journal_semantics_version=?1,required_journal_semantics_version=?1",
        [kassiber_store::semantics::JOURNAL_CALCULATION_SEMANTICS_VERSION],
    ).unwrap()
    };
    let stale = pages();
    publish();
    let current = pages();
    c.execute_batch("UPDATE profiles SET last_processed_at='2025-02-03T00:00:00.000002Z'")
        .unwrap();
    publish();
    let rebuilt = pages();
    assert_eq!(stale["journal_current"], false);
    assert_eq!(current["journal_current"], true);
    assert_eq!(rebuilt["journal_current"], true);
    for other in [stale, rebuilt] {
        assert_eq!(current["input_version"], other["input_version"]);
        assert_eq!(
            current["wallet_search"]["graph_revision"],
            other["wallet_search"]["graph_revision"]
        );
        assert_ne!(current["snapshot"], other["snapshot"]);
    }
}

#[test]
fn stale_and_future_prices_and_unconfirmed_cash_never_imply_fees_or_payments() {
    let (_d, b) = book();
    let c = b.connection();
    c.execute_batch(
        "UPDATE rates_cache SET timestamp='2025-01-31T09:59:59Z' WHERE rate=111;
    UPDATE transactions SET pricing_source_kind='manual_override',pricing_provider='private label'",
    )
    .unwrap();
    let out = read(c, json!({}));
    let e = &out["events"][0];
    assert_eq!(out["total"], 1);
    assert!(
        e["market_value"].is_null()
            && e["payment"].is_null()
            && e["effective_premium_pct"].is_null()
    );
    assert_eq!(out["annual"][0]["priced_count"], 0);
    assert_eq!(e["fees"], json!([]));
}
#[test]
fn layer_difference_and_fee_are_separate_and_group_filter_precedes_paging() {
    let (_d, b) = book();
    let c = b.connection();
    pair(c, json!({}));
    let out = read(c, json!({"limit":1}));
    assert_eq!(out["total"], 2);
    assert_eq!(out["next_offset"], 1);
    let e = &out["events"][0];
    assert_eq!(e["difference_msat"], "10000000", "{e}");
    assert_eq!(e["fees"][0]["amount"], "0.00003");
    assert_eq!(e["out"]["msat"], "1000000000");
    let other = read(c, json!({"annual_index":0,"limit":1}));
    assert_eq!(other["total"], 1);
    assert_eq!(other["events"][0]["kind"], "buy");
    assert!(other["next_offset"].is_null());
    for bad in [
        json!({"limit":0}),
        json!({"limit":251}),
        json!({"offset":-1}),
        json!({"annual_index":1}),
    ] {
        assert!(execute(c, &SCOPE, "transfers.economics", &from_json(&bad).unwrap()).is_err())
    }
}
#[test]
fn reviewed_liquid_aliases_keep_the_full_debit_and_attested_fee() {
    for (out, incoming) in [("LBTC", "L-BTC"), ("L-BTC", "LBTC")] {
        let (_d, b) = book();
        let c = b.connection();
        c.execute("UPDATE profiles SET tax_country='at' WHERE id='p'", [])
            .unwrap();
        c.execute(
            "UPDATE transactions SET asset=CASE id WHEN 'send' THEN ?1 ELSE ?2 END,
             raw_json=json_object('chain','liquid') WHERE id IN ('send','recv')",
            [out, incoming],
        )
        .unwrap();
        let args = json!({"tx_out":"send","tx_in":"recv","policy":"carrying-value",
            "residual":"network_fee","notes":"Verified Liquid network fee"});
        execute(c, &SCOPE, "transfers.pair", &from_json(&args).unwrap()).unwrap();

        let result = read(c, json!({}));
        let event = &result["events"][0];
        assert_eq!(event["partial"], false, "{event}");
        assert_eq!(event["kind"], "transfer");
        assert_eq!(event["out"]["rail"], "liquid");
        assert_eq!(event["in"]["rail"], "liquid");
        assert_eq!(event["out"]["asset"], out);
        assert_eq!(event["in"]["asset"], incoming);
        assert_eq!(event["out"]["msat"], "1000000000");
        assert_eq!(event["in"]["msat"], "987000000");
        assert_eq!(event["principal_msat"], "997000000");
        let fees = event["fees"].as_array().unwrap();
        assert_eq!(fees.len(), 2);
        assert_eq!(fees[0]["kind"], "observed");
        assert_eq!(fees[0]["msat"], "3000000");
        assert_eq!(fees[1]["kind"], "attested");
        assert_eq!(fees[1]["asset"], out);
        assert_eq!(fees[1]["msat"], "10000000");
        assert!(event["difference_msat"].is_null());
        assert!(event["effective_premium_pct"].is_null());
    }
}

#[test]
fn an_ark_wallet_names_its_layer_without_changing_the_match() {
    let (_d, b) = book();
    let c = b.connection();
    pair(c, json!({}));
    let link = |c: &Connection| {
        let out = read(c, json!({}));
        let events = out["events"].as_array().unwrap();
        events
            .iter()
            .find(|e| e["out"]["transaction_id"] == "send")
            .unwrap()
            .clone()
    };
    let plain = link(c);
    assert!(plain["out"]["layer"].is_null());
    for (kind, config) in [
        (
            "custom",
            r#"{"sync_source":"btcpay","payment_method_id":"BTC-ARK"}"#,
        ),
        (
            "custom",
            r#"{"sync_source":"btcpay","payment_method_id":"bark_chain"}"#,
        ),
        ("coinosv3", "{}"),
    ] {
        c.execute(
            "UPDATE wallets SET kind=?1,config_json=?2 WHERE id='a'",
            [kind, config],
        )
        .unwrap();
        let mut ark = link(c);
        assert_eq!(ark["out"]["layer"], "ark", "{config}");
        assert!(ark["in"]["layer"].is_null());
        ark["out"].as_object_mut().unwrap().remove("layer");
        assert_eq!(ark, plain);
    }
    for config in [
        r#"{"sync_source":"btcpay","payment_method_id":"ARKADE"}"#,
        r#"{"payment_method_id":"BTC-ARK"}"#,
    ] {
        c.execute(
            "UPDATE wallets SET kind='custom',config_json=?1 WHERE id='a'",
            [config],
        )
        .unwrap();
        assert!(link(c)["out"]["layer"].is_null(), "{config}");
    }
}
#[test]
fn partial_pair_cannot_take_the_fee_or_unmatched_remainder() {
    let (_d, b) = book();
    let c = b.connection();
    c.execute_batch("UPDATE transactions SET asset='USDT' WHERE id='recv'")
        .unwrap();
    pair(c, json!({"out_amount":"0.00987"}));
    let out = read(c, json!({}));
    let e = &out["events"][0];
    assert_eq!(e["partial"], true, "{e}");
    assert!(e["difference_msat"].is_null());
    assert_eq!(e["fees"], json!([]));
    assert_eq!(e["out"]["msat"], "987000000");
}
#[test]
fn stablecoin_path_is_only_a_candidate_and_requires_independent_prices() {
    let (_d, b) = book();
    let c = b.connection();
    c.execute_batch("UPDATE transactions SET asset='USDT',amount=1000000000000000,fee=0 WHERE id IN ('send','buy');
      UPDATE transactions SET amount=5000000000 WHERE id='recv'").unwrap();
    pair(c, json!({}));
    let out = read(c, json!({}));
    let e = &out["events"][0];
    assert_eq!(e["kind"], "swap");
    assert_eq!(e["possible_previous"]["id"], "trade:buy");
    assert!(
        e["out_market_value"].is_null()
            && e["effective_premium_pct"].is_null()
            && e["difference_msat"].is_null()
    );
    c.execute_batch(
        "INSERT INTO rates_cache(pair,timestamp,rate,rate_exact,source,fetched_at) VALUES
        ('USDT-EUR','2025-02-01T10:00:00Z',1,'0.8','manual','2025-02-01')",
    )
    .unwrap();
    let out = read(c, json!({}));
    assert_eq!(out["events"][0]["out_market_value"], "8000");
    assert_eq!(out["events"][0]["effective_premium_pct"], "25.00");
}

fn multihop(c: &Connection) {
    c.execute_batch("UPDATE transactions SET asset='USDT',amount=1000000000000000,fee=0 WHERE id IN ('send','buy');
      UPDATE transactions SET amount=5100000000 WHERE id='recv';
      INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES ('c','w','p','private label 3','custom','2025-01-01');
      INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,occurred_at,kind,created_at) VALUES
         ('debit','w','p','b','debit','BTC','outbound',5000000000,100000000,'2025-02-02T11:05:00Z','withdrawal','2025-02-01'),
         ('credit','w','p','c','credit','BTC','inbound',5000000000,0,'2025-02-02T11:06:00Z','deposit','2025-02-01');").unwrap();
    pair(c, json!({}));
    let args = json!({"tx_out":"debit","tx_in":"credit","kind":"manual"});
    execute(c, &SCOPE, "transfers.pair", &from_json(&args).unwrap()).unwrap();
}

#[test]
fn grouped_pages_count_routes_once_and_keep_all_the_underlying_evidence() {
    let (_d, b) = book();
    let c = b.connection();
    multihop(c);
    c.execute_batch("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,occurred_at,kind,created_at) VALUES
        ('extra','w','p','a','extra','BTC','inbound',1000000,0,'2024-01-01T11:00:00Z','buy','2024-01-01')").unwrap();
    let all = read(c, json!({}));
    assert_eq!(all["total"], 4);
    let page = read(c, json!({"limit":1,"group_routes":true}));
    assert_eq!(page["total"], 2);
    assert_eq!(page["next_offset"], 1);
    assert_eq!(page["annual"], all["annual"]);
    assert_eq!(page["routes"][0]["grouped"], true);
    let steps = page["routes"][0]["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 3);
    for (step, original) in steps.iter().rev().zip(all["events"].as_array().unwrap()) {
        for key in [
            "id",
            "provider",
            "out",
            "in",
            "fees",
            "effective_rate",
            "effective_delta",
            "journal",
            "benchmark",
        ] {
            assert_eq!(step[key], original[key]);
        }
    }
    let tail = read(c, json!({"limit":1,"offset":1,"group_routes":true}));
    assert_eq!(tail["events"][0]["id"], "trade:extra");
    assert!(tail["next_offset"].is_null());
    for i in 0..all["annual"].as_array().unwrap().len() {
        assert_eq!(
            read(c, json!({"group_routes":true,"annual_index":i})),
            read(c, json!({"annual_index":i}))
        );
    }
}

#[test]
fn route_uses_settlement_and_fee_inclusive_debit_across_filters() {
    let (_d, b) = book();
    let c = b.connection();
    multihop(c);
    let all = read(c, json!({}));
    assert_eq!(all["total"], 3);
    assert_eq!(all["routes"].as_array().unwrap().len(), 1, "{all}");
    let route = &all["routes"][0];
    assert_eq!(route["steps"].as_array().unwrap().len(), 3, "{route}");
    assert_eq!(route["steps"][0]["id"], "trade:buy");
    assert_eq!(route["steps"][2]["fees"][0]["amount"], "0.001");
    assert_eq!(
        route["effective_rate"],
        json!({"amount":"204000","display_amount":"204000.00","asset":"BTC","currency":"EUR"})
    );
    for args in [
        json!({"limit":1}),
        json!({"limit":1,"offset":1}),
        json!({"annual_index":0}),
    ] {
        let page = read(c, args);
        assert_eq!(page["annual"], all["annual"]);
        assert_eq!(page["events"][0]["route_index"], 0);
        assert_eq!(page["routes"], all["routes"]);
    }
    c.execute_batch(
        "UPDATE transactions SET occurred_at='2025-02-02T11:05:00.000001Z' WHERE id='debit'",
    )
    .unwrap();
    let page = read(c, json!({}));
    assert!(page["events"][0]["route_index"].is_null());
    assert_eq!(page["routes"][0]["steps"].as_array().unwrap().len(), 2);
}

#[test]
fn decoys_stop_at_the_ambiguous_hop_even_when_they_are_not_trades() {
    let (_d, b) = book();
    let c = b.connection();
    multihop(c);
    c.execute_batch("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,occurred_at,kind,created_at) VALUES
        ('decoy','w','p','b','private decoy','BTC','outbound',5100000000,0,'2025-02-01T11:08:00Z','withdrawal','2025-02-01');").unwrap();
    let out = read(c, json!({}));
    let route = &out["routes"][0];
    assert_eq!(route["steps"].as_array().unwrap().len(), 2);
    assert_eq!(route["steps"][1]["open_after"], "competing");
    assert_eq!(read(c, json!({"group_routes":true})), out);
    assert!(route["effective_rate"].is_null());
    assert!(!out.to_string().contains("decoy"));
    for change in [
        "occurred_at='2025-02-05T12:00:00Z'",
        "occurred_at='2025-02-01T11:08:00Z',excluded=1",
        "excluded=0,raw_json='{\"network\":\"regtest\"}'",
    ] {
        c.execute_batch(&format!(
            "UPDATE transactions SET {change} WHERE id='decoy'"
        ))
        .unwrap();
        assert_eq!(
            read(c, json!({}))["routes"][0]["steps"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
    }
}

#[test]
fn isolated_exact_splits_and_merges_do_not_allocate_basis_or_choose_between_paths() {
    for merge in [false, true] {
        let (_d, b) = book();
        let c = b.connection();
        c.execute_batch("DELETE FROM transactions WHERE id!='buy';
           INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,occurred_at,kind,created_at) VALUES
           ('x','w','p','a','x','BTC','outbound',6000000000,0,'2025-02-01T11:00:00Z','sell','2025-02-01'),
           ('y','w','p','a','y','BTC','outbound',4000000000,0,'2025-02-01T11:30:00Z','sell','2025-02-01');").unwrap();
        if merge {
            c.execute_batch("UPDATE transactions SET direction='inbound',kind='buy' WHERE id<>'buy';
            UPDATE transactions SET direction='outbound',kind='sell',occurred_at='2025-02-01T12:00:00Z' WHERE id='buy';").unwrap();
        }
        let out = read(c, json!({}));
        let r = &out["routes"][0];
        assert_eq!(r["branched"], true, "{out}");
        let grouped = read(c, json!({"group_routes":true}));
        assert_eq!(grouped["total"], 1);
        assert_eq!(grouped["routes"][0]["steps"].as_array().unwrap().len(), 3);
        assert_eq!(grouped["routes"][0]["branched"], true);
        assert!(grouped["routes"][0]["effective_rate"].is_null());
        assert!(r["effective_rate"].is_null());
        assert_eq!(
            r["steps"][0]["next"].as_array().unwrap().len(),
            if merge { 1 } else { 2 }
        );
        assert!(!out.to_string().contains("possible_previous"));
        c.execute_batch("UPDATE transactions SET amount=amount+1 WHERE id='y'")
            .unwrap();
        assert_eq!(read(c, json!({}))["routes"], json!([]));
        c.execute_batch("UPDATE transactions SET amount=amount-1 WHERE id='y';
            INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,occurred_at,kind,created_at)
            SELECT 'rival','w','p','a','rival','BTC',direction,10000000000,0,occurred_at,kind,created_at FROM transactions WHERE id='x'").unwrap();
        assert_eq!(read(c, json!({}))["routes"], json!([]));
    }
}

#[test]
fn privacy_unordered_or_shared_legs_cannot_bridge_two_trades() {
    for change in [
        "privacy_boundary='coinjoin'",
        "occurred_at='2025-02-01T11:00:00Z'",
        "occurred_at='1970-01-01T00:00:00Z'",
    ] {
        let (_d, b) = book();
        let c = b.connection();
        c.execute_batch(&format!(
            "UPDATE transactions SET amount=1000000000, {change} WHERE id='buy'"
        ))
        .unwrap();
        pair(c, json!({}));
        assert_eq!(read(c, json!({}))["routes"], json!([]));
    }
}

#[test]
fn matching_never_crosses_bisq_returns_repeated_hashes_or_mixed_rails() {
    for change in [
        "UPDATE transactions SET external_id='blocked' WHERE id='buy';
         UPDATE transactions SET external_id='bisq:trade', raw_json='{\"bisq_payout_txid\":\"BLOCKED\"}' WHERE id='recv'",
        "UPDATE transactions SET payment_hash='private hash' WHERE id IN ('buy','recv')",
        "UPDATE transactions SET raw_json='{\"chain\":\"lightning\"}' WHERE id='buy'",
        "UPDATE transactions SET occurred_at='2025-02-01T10:59:00Z' WHERE id='recv'",
    ] {
        let (_d,b) = book();
        let c=b.connection();
        c.execute_batch("UPDATE transactions SET amount=1000000000 WHERE id='buy'").unwrap();
        pair(c,json!({}));
        assert_eq!(read(c,json!({}))["routes"].as_array().unwrap().len(),1);
        c.execute_batch(change).unwrap();
        assert_eq!(read(c,json!({}))["routes"],json!([]),"{change}");
    }
}

fn physical_path(c: &Connection, hops: usize) {
    // tx A pays a previously unseen script. Only the final spend is in a
    // second imported wallet. Intermediate transactions are local references.
    let hashes: Vec<_> = ["a", "b", "c", "d", "e"].map(|v| v.repeat(64)).to_vec();
    for i in 0..=hops {
        let prev = if i == 0 {
            "f".repeat(64)
        } else {
            hashes[i - 1].clone()
        };
        let value = if i == hops { 987000 } else { 997000 - 1000 * i };
        let raw = json!({"txid":hashes[i],"chain":"bitcoin","network":"main",
            "vin":[{"txid":prev,"vout":0}],
            "vout":[{"n":0,"value":value,"scriptpubkey":format!("0014{:040x}",i+1)}]})
        .to_string();
        if i == 0 || i == hops {
            c.execute("UPDATE transactions SET external_id=?1,external_id_kind='txid',raw_json=?2 WHERE id=?3",
                [hashes[i].as_str(),&raw,if i==0{"send"}else{"recv"}]).unwrap();
        } else {
            c.execute("INSERT INTO chain_analysis_observations(profile_id,chain,network,txid,payload_json,source_name,observed_at) VALUES('p','bitcoin','main',?1,?2,'private provider','2025-02-01')",[&hashes[i],&raw]).unwrap();
        }
    }
    c.execute_batch("UPDATE transactions SET occurred_at='2025-08-01T10:00:00Z' WHERE id='recv'")
        .unwrap();
}

#[test]
fn timeline_skips_oversized_books_without_projecting_a_partial_path() {
    let (_d, b) = book();
    let c = b.connection();
    physical_path(c, 2);
    c.execute_batch("WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<11998)
        INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,occurred_at,kind,created_at)
        SELECT 'row'||i,'w','p','a','fp'||i,'BTC','inbound',100,0,'2025-01-01T10:00:00Z','deposit','2025-01-01' FROM seq").unwrap();
    let result = read(c, json!({"timeline_paths":true}));
    assert_eq!(result["limited"], true);
    assert_eq!(result["paths"], json!([]));
}

#[test]
fn local_wallet_search_uses_real_outpoints_over_months_and_stops_at_three_spends() {
    for hops in 1..=4 {
        let (_d, b) = book();
        let c = b.connection();
        physical_path(c, hops);
        let all = read(c, json!({}));
        let compact = read(c, json!({"timeline_paths":true}));
        if hops > 3 {
            assert_eq!(all["wallet_search"]["found"], 0);
            assert_eq!(compact["paths"], json!([]));
            continue;
        }
        assert_eq!(
            compact,
            json!({"input_version":all["input_version"],"limited":false,
            "paths":[{"out_id":"send","in_id":"recv","hops":hops,"competing":false,
                "gap_id":all["events"][0]["gap_id"],"difference_msat":"10000000","asks":"question",
                "out_at":all["events"][0]["occurred_at"],"in_at":"2025-08-01T10:00:00Z"}]})
        );
        assert_eq!(all["wallet_search"]["found"], 1, "{all}");
        let e = &all["events"][0];
        assert_eq!(e["kind"], "wallet_path");
        assert_eq!(e["status"], "possible");
        assert_eq!(e["hops"], hops);
        assert_eq!(e["balances_msat"][0], "997000000");
        assert_eq!(e["balances_msat"][hops], "987000000");
        assert_eq!(e["difference_msat"], "10000000");
        assert!(
            e["fees"].as_array().unwrap().is_empty()
                && e["route_index"].is_null()
                && e["journal"].is_null()
        );
        for hidden in [
            "a".repeat(64),
            "b".repeat(64),
            "00140000".into(),
            "wallet_id".into(),
        ] {
            assert!(!all.to_string().contains(&hidden));
        }
        let group = read(c, json!({"annual_index":0}));
        assert_eq!(group["total"], 1);
        assert_eq!(all["annual"], group["annual"]);
        assert_eq!(all["total"], 2);
    }
}

#[test]
fn local_wallet_search_stops_on_stale_conflicting_or_ambiguous_evidence() {
    for change in [
        "DELETE FROM chain_analysis_observations",
        "UPDATE chain_analysis_observations SET status_json='{\"removed\":true}'",
        "UPDATE chain_analysis_observations SET network='test'",
        "UPDATE chain_analysis_observations SET payload_json=json_set(payload_json,'$.vin[0].vout',1)",
        "UPDATE chain_analysis_observations SET payload_json=json_set(payload_json,'$.vin[0].vout',0.2)",
        "UPDATE chain_analysis_observations SET payload_json=json_set(payload_json,'$.vout[0].value','0.009960001')",
        "UPDATE chain_analysis_observations SET payload_json=json_set(payload_json,'$.vout[0].asset','USDT')",
        "UPDATE chain_analysis_observations SET payload_json=json_set(payload_json,'$.vout[0].role','change')",
        "UPDATE chain_analysis_observations SET payload_json=json_set(payload_json,'$.ownership_graph.payjoin',json('true'))",
        "UPDATE chain_analysis_observations SET payload_json=json_set(payload_json,'$.vin[0].prevout.value',1);
         INSERT INTO transaction_graph_cache SELECT 2,chain,network,txid,json_remove(payload_json,'$.vin[0].prevout'),'now','now' FROM chain_analysis_observations",
        "INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,chain,network,asset,amount,txid,vout,outpoint,confirmation_status,first_seen_at,last_seen_at)
         SELECT 'owned','w','p','a','bitcoin','main','BTC',997000000,external_id,0,external_id||':0','confirmed','then','now' FROM transactions WHERE id='send'",
        "UPDATE chain_analysis_observations SET payload_json=json_set(payload_json,'$.vin[0].prevout.value',1)",
        "UPDATE chain_analysis_observations SET payload_json=json_set(payload_json,'$.vin[1]',json_object('txid',txid,'vout',1))",
        "UPDATE chain_analysis_observations SET payload_json=json_set(payload_json,'$.vout[0].value',1997000)",
        "UPDATE transactions SET privacy_boundary='payjoin' WHERE id='send'",
        "UPDATE transactions SET excluded=1 WHERE id='recv'",
        "UPDATE transactions SET raw_json=json_set(raw_json,'$.observer_owned_scripts',json_array(json_extract(raw_json,'$.vout[0].scriptpubkey'))) WHERE id='send'",
        "INSERT INTO transaction_pair_dismissals(id,workspace_id,profile_id,out_transaction_id,in_transaction_id,created_at) VALUES('dismiss','w','p','send','recv','2025-02-01')",
        "INSERT INTO transaction_graph_cache SELECT 2,chain,network,txid,json_set(payload_json,'$.vout[0].value',995111),'now','now' FROM chain_analysis_observations",
        "INSERT INTO transaction_graph_cache SELECT 2,chain,network,replace(txid,'b','f'),json_set(payload_json,'$.txid',replace(txid,'b','f')),'now','now' FROM chain_analysis_observations",
        "UPDATE transactions SET external_id=(SELECT txid FROM chain_analysis_observations),external_id_kind='txid',raw_json=(SELECT payload_json FROM chain_analysis_observations) WHERE id='buy'",
    ] {
        let (_d,b)=book();
        let c=b.connection();
        physical_path(c,2);
        c.execute_batch(change).unwrap();
        let page=read(c,json!({}));
        assert_eq!(page["wallet_search"]["found"],0,"{change}: {page}");
    }
}

#[test]
fn local_wallet_search_uses_v2_references_and_rechecks_after_removal() {
    let (_d, b) = book();
    let c = b.connection();
    physical_path(c, 2);
    c.execute_batch("INSERT INTO transaction_graph_cache SELECT 2,chain,network,txid,payload_json,'now','now' FROM chain_analysis_observations;
    DELETE FROM chain_analysis_observations").unwrap();
    let before = read(c, json!({"limit":1}));
    assert_eq!(before["wallet_search"]["found"], 1);
    assert_eq!(before["next_offset"], 1);
    assert_eq!(read(c, json!({"offset":1}))["events"][0]["kind"], "buy");
    c.execute_batch("UPDATE transaction_graph_cache SET schema_version=1")
        .unwrap();
    let after = read(c, json!({}));
    assert_ne!(
        before["wallet_search"]["graph_revision"],
        after["wallet_search"]["graph_revision"]
    );
    assert_eq!(after["wallet_search"]["found"], 0);
    assert_eq!(after["total"], 1);
}

#[test]
fn incomplete_conflict_index_withholds_paths_but_preserves_the_trade() {
    let (_d, b) = book();
    let c = b.connection();
    physical_path(c, 2);
    c.execute_batch("WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<12001)
        INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,chain,network,asset,amount,txid,vout,outpoint,confirmation_status,first_seen_at,last_seen_at)
        SELECT 'coin'||i,'w','p','a','bitcoin','main','BTC',2000,printf('%064x',i),0,printf('%064x',i)||':0','confirmed','then','now' FROM seq").unwrap();
    let page = read(c, json!({}));
    assert_eq!(page["wallet_search"]["limited"], true);
    assert_eq!(page["wallet_search"]["found"], 0);
    assert_eq!(page["events"][0]["kind"], "buy");
}

#[test]
fn a_similar_receipt_cannot_replace_the_outpoint_and_dismissal_is_respected() {
    let (_d, b) = book();
    let c = b.connection();
    physical_path(c, 2);
    c.execute_batch("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,occurred_at,kind,created_at)
        VALUES('decoy','w','p','b','f3','BTC','inbound',987000000,0,'2025-08-01T10:01:00Z','deposit','2025-08-01')").unwrap();
    let page = read(c, json!({}));
    assert_eq!(page["wallet_search"]["found"], 1, "{page}");
    let path = &page["events"][0];
    assert_eq!(path["in"]["transaction_id"], "recv");
    assert_eq!(path["competing"], true, "{path}");
    let dismiss = json!({"action":"dismiss","gap_id":path["gap_id"],"expected_input_version":page["input_version"]});
    execute(
        c,
        &SCOPE,
        "transfers.gaps.apply",
        &from_json(&dismiss).unwrap(),
    )
    .unwrap();
    let after = read(c, json!({}));
    assert_eq!(after["wallet_search"]["found"], 0);
    assert_eq!(after["annual"], page["annual"]);
}
