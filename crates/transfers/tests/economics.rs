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
