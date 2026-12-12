#[path = "support/exchange_book.rs"]
mod book;
use book::*;
use kassiber_custody::codec::{from_json, to_json};
use kassiber_envelope::{dict, s};
use kassiber_journals::comparison::dispatch;
use kassiber_setup::SystemSources;
use serde_json::json;

#[test]
fn same_snapshot_comparison_and_immutable_saved_variants() {
    let conn = open_book();
    for (id, label) in [("a", "Cold"), ("b", "Hot")] {
        insert_wallet(&conn, id, label, "bitstamp", json!({}));
    }
    for (id, w, date, direction, kind, rate) in [
        ("low", "a", "2024-01-01", "inbound", "buy", 20000),
        ("high", "b", "2024-02-01", "inbound", "buy", 80000),
        ("sale", "b", "2024-03-01", "outbound", "sell", 100000),
    ] {
        insert_tx(
            &conn,
            id,
            w,
            id,
            false,
            &format!("{date}T00:00:00Z"),
            direction,
            BTC,
            0,
            kind,
            "{}",
        );
        conn.execute("UPDATE transactions SET fiat_rate=?1,fiat_value=?1,fiat_rate_exact=cast(?1 as text),fiat_value_exact=cast(?1 as text) WHERE id=?2",(rate,id)).unwrap();
    }
    let chosen = json!({"name":"own","pool":"wallet"});
    let args = dict([("compare", s(json!([chosen]).to_string()))]);
    let read = || dispatch(&conn, "profiles.settings", &args, &SystemSources);
    assert_eq!(read().unwrap_err().code, "journals_stale");
    run_journals(&conn);
    let writes = conn.total_changes();
    let result = to_json(&read().unwrap());
    assert_eq!(writes, conn.total_changes());
    assert_eq!(result["report_ready"], false);
    assert_eq!(result["row_count"], 3);
    let change = &result["variants"][0]["changes"][0];
    let mut picks = json!({});
    picks[change["row"].as_str().unwrap()] =
        json!([{"lot":change["after"][0]["lots"][0]["lot"],"msat":BTC}]);
    let custom=dict([("compare",s(json!([{"name":"Pick","specific":picks},{"name":"Group","pool":"wallet","groups":[["a","b"]]}]).to_string()))]);
    let selected = to_json(&dispatch(&conn, "profiles.settings", &custom, &SystemSources).unwrap());
    assert_eq!(
        selected["variants"][0]["remaining_basis"],
        result["variants"][0]["remaining_basis"]
    );
    assert_eq!(
        selected["variants"][0]["delta"],
        result["variants"][0]["delta"]
    );
    assert_eq!(
        selected["variants"][1]["realized_gain"],
        result["baseline"]["realized_gain"]
    );
    assert_eq!(result["variants"][0]["changed_count"], 1);
    let delta = result["variants"][0]["delta"]
        .as_str()
        .unwrap()
        .parse::<kassiber_pydecimal::Decimal>()
        .unwrap();
    assert_eq!(delta, kassiber_pydecimal::Decimal::from(-60000));
    let save = |dry| {
        dispatch(&conn,"ui.profiles.update",&from_json(&json!({"profile_id":"p","expected_input_version":result["input_version"],"expected_snapshot":result["snapshot_sha256"],"save_variant":chosen,"dry_run":dry})).unwrap(),&SystemSources).unwrap()
    };
    save(true);
    assert_eq!(writes, conn.total_changes());
    save(false);
    save(false);
    let saved = dispatch(
        &conn,
        "ui.profiles.settings",
        &dict([("profile_id", s("p")), ("compare", s("saved"))]),
        &SystemSources,
    )
    .unwrap();
    assert_eq!(to_json(&saved), result);
    let revision = || {
        dispatch(
            &conn,
            "profiles.settings",
            &dict([("compare", s("revision:1"))]),
            &SystemSources,
        )
    };
    assert_eq!(to_json(&revision().unwrap()), result);
    let changed=dispatch(&conn,"ui.profiles.update",&from_json(&json!({"profile_id":"p","expected_input_version":result["input_version"],"expected_snapshot":"old","save_variant":chosen})).unwrap(),&SystemSources);
    assert_eq!(changed.unwrap_err().code, "stale_input");
    conn.execute(
        "UPDATE transactions SET fiat_value_exact='30000',fiat_rate_exact='30000' WHERE id='low'",
        [],
    )
    .unwrap();
    assert_eq!(revision().unwrap_err().code, "stale_input");
    assert_eq!(
        conn.query_row(
            "SELECT cost_basis_pool_scope FROM profiles WHERE id='p'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "global"
    );
}

#[test]
fn rates_expire_on_exact_instant_and_explicit_prices_survive() {
    let conn = open_book();
    insert_wallet(&conn, "a", "Cold", "bitstamp", json!({}));
    for (id, date) in [
        ("edge", "2024-01-02T00:00:00Z"),
        ("stale", "2024-01-02T00:00:00.000001Z"),
        ("manual", "2024-02-01T00:00:00Z"),
        ("existing", "2024-02-01T00:00:00Z"),
        ("legacy", "2024-02-01T00:00:00Z"),
        ("legacy-text", "2024-01-02T00:00:00Z"),
    ] {
        insert_tx(
            &conn, id, "a", id, false, date, "inbound", BTC, 0, "buy", "{}",
        );
    }
    conn.execute_batch("BEGIN IMMEDIATE;
      UPDATE transactions SET fiat_rate=NULL,fiat_value=NULL,fiat_price_source=NULL,fiat_rate_exact=NULL,fiat_value_exact=NULL WHERE id IN ('edge','stale');
      UPDATE transactions SET fiat_price_source='rates_cache',pricing_timestamp=NULL WHERE id='legacy';
      UPDATE transactions SET fiat_price_source='rates_cache',pricing_timestamp=NULL,amount='1_000',pricing_review_accepted_price='1' WHERE id='legacy-text';
      UPDATE transactions SET fiat_price_source='rates_cache',pricing_timestamp='2024-01-01T00:00:00Z',pricing_quality='exact' WHERE id='existing';
      INSERT INTO rates_cache(pair,timestamp,rate,source,fetched_at) VALUES('BTC-EUR','2024-01-01T01:00:00+01:00',10000,'manual','2024-02-01T00:00:00Z');").unwrap();
    let price = || kassiber_journals::service::auto_price(&conn, "p", "EUR").unwrap();
    let rate = |id: &str| {
        conn.query_row(
            "SELECT CAST(fiat_rate AS INTEGER) FROM transactions WHERE id=?",
            [id],
            |r| r.get::<_, Option<i64>>(0),
        )
        .unwrap()
    };
    assert_eq!(price(), 2);
    let (observed, exact, revoked): (String, String, bool) = conn.query_row(
        "SELECT amount,fiat_value_exact,pricing_review_accepted_price IS NULL FROM transactions WHERE id='legacy-text'", [],
        |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?))
    ).unwrap();
    assert_eq!(observed, "1_000");
    assert_eq!(
        exact.parse::<kassiber_pydecimal::Decimal>().unwrap(),
        "0.0001".parse().unwrap()
    );
    assert!(revoked);
    assert_eq!(rate("edge"), Some(10000));
    assert_eq!(rate("stale"), None);
    assert_eq!(rate("manual"), Some(50000));
    assert_eq!(rate("existing"), None);
    assert_eq!(rate("legacy"), None);
    conn.execute(
        "INSERT INTO settings(key,value) VALUES('tax.rate_age.profile.p','60')",
        [],
    )
    .unwrap();
    assert_eq!(price(), 0);
    assert_eq!(rate("edge"), None);
    conn.execute_batch(
        "INSERT INTO rates_cache(pair,timestamp,rate,source,fetched_at) VALUES
      ('BTC-EUR','2024-01-02T03:00:00+05:00',20000,'manual','2024-02-01T00:00:00Z'),
      ('BTC-EUR','2024-01-01T23:30:00Z',30000,'manual','2024-02-01T00:00:00Z')",
    )
    .unwrap();
    assert_eq!(price(), 3);
    assert_eq!(rate("edge"), Some(30000));
}
