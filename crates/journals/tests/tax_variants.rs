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
    let explain = |year, index| {
        dispatch(&conn,"ui.profiles.settings",&from_json(&json!({"profile_id":"p","compare":{"sale_year":year,"index":index},"expected_input_version":result["input_version"]})).unwrap(),&SystemSources)
    };
    let explanation = to_json(&explain(2024, 0).unwrap());
    assert_eq!(explanation["snapshot_sha256"], result["snapshot_sha256"]);
    let sale = &explanation["sale"];
    assert_eq!(sale["date"], "2024-03-01");
    assert_eq!(sale["wallet_id"], "b");
    assert_eq!(sale["active"]["lots"][0]["wallet_id"], "a");
    assert_eq!(sale["active"]["lots"][0]["date"], "2024-01-01");
    assert_eq!(sale["active"]["gain"], "80000");
    assert_eq!(sale["trial"]["lots"][0]["wallet_id"], "b");
    assert_eq!(sale["trial"]["gain"], "20000");
    assert_eq!(sale["delta"], "-60000");
    assert_eq!(sale["trial"]["remaining"], "20000");
    assert_eq!(to_json(&explain(2023, 0).unwrap())["sale"]["count"], 0);
    assert_eq!(explain(2024, 1).unwrap_err().code, "validation");
    assert_eq!(writes, conn.total_changes());
    let change = &result["variants"][0]["changes"][0];
    let activity_args = from_json(&json!({
        "profile_id":"p", "compare":[chosen], "include_activity":true,
        "expected_input_version":result["input_version"]
    }))
    .unwrap();
    let detailed = to_json(
        &dispatch(
            &conn,
            "ui.profiles.settings",
            &activity_args,
            &SystemSources,
        )
        .unwrap(),
    );
    assert_eq!(
        detailed["variants"][0]["changes"],
        result["variants"][0]["changes"]
    );
    assert_eq!(detailed["variants"][0]["offset"], 0);
    assert!(result.get("activity").is_none());
    let activity = &detailed["activity"];
    let id = change["row"].as_str().unwrap();
    assert_eq!(activity["events"][id]["wallet_id"], "b");
    assert_eq!(activity["events"][id]["date"], "2024-03-01");
    assert_eq!(activity["events"][id]["msat"], BTC);
    assert_eq!(activity["effects"][0][id]["delta"], "-60000");
    for (side, origin) in [("before", "a"), ("after", "b")] {
        let lot = change[side][0]["lots"][0]["lot"].as_str().unwrap();
        assert_eq!(activity["events"][lot]["wallet_id"], origin);
    }
    assert_eq!(writes, conn.total_changes());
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
        dispatch(&conn,"ui.profiles.update",&from_json(&json!({"profile_id":"p","expected_input_version":result["input_version"],"expected_snapshot":result["snapshot_sha256"],"save_variant":chosen,"dry_run":dry,"include_activity":true})).unwrap(),&SystemSources).unwrap()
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
    dispatch(&conn,"ui.profiles.update",&from_json(&json!({"profile_id":"p",
        "expected_input_version":result["input_version"],"expected_snapshot":result["snapshot_sha256"],
        "save_variant":{"name":"Pick","specific":picks}})).unwrap(),&SystemSources).unwrap();
    let changed=dispatch(&conn,"ui.profiles.update",&from_json(&json!({"profile_id":"p","expected_input_version":result["input_version"],"expected_snapshot":"old","save_variant":chosen})).unwrap(),&SystemSources);
    assert_eq!(changed.unwrap_err().code, "stale_input");
    conn.execute(
        "UPDATE transactions SET fiat_value_exact='30000',fiat_rate_exact='30000' WHERE id='low'",
        [],
    )
    .unwrap();
    assert_eq!(revision().unwrap_err().code, "stale_input");
    let compare = |selector: &str| {
        dispatch(
            &conn,
            "ui.profiles.settings",
            &dict([("profile_id", s("p")), ("compare", s(selector))]),
            &SystemSources,
        )
    };
    assert_eq!(compare("saved").unwrap_err().code, "stale_input");
    assert_eq!(compare("saved:3").unwrap_err().code, "stale_input");
    assert_eq!(
        to_json(&compare("saved:1").unwrap()),
        to_json(&read().unwrap())
    );
    assert_eq!(compare("saved:4").unwrap_err().code, "validation");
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
fn desktop_pages_all_changes_across_reference_limits_on_one_snapshot() {
    let conn = open_book();
    for (w, day) in [("a", "01"), ("b", "02")] {
        insert_wallet(&conn, w, w, "bitstamp", json!({}));
        for n in 0..125 {
            let id = format!("buy-{w}-{n}");
            insert_tx(
                &conn,
                &id,
                w,
                &id,
                false,
                &format!("2024-01-{day}T00:{:02}:{:02}Z", n / 60, n % 60),
                "inbound",
                BTC,
                0,
                "buy",
                "{}",
            );
        }
    }
    for n in 0..105 {
        let id = format!("sale-{}", 105 - n);
        insert_tx(
            &conn,
            &id,
            "b",
            &id,
            false,
            &format!("2024-02-01T00:{:02}:{:02}Z", n / 60, n % 60),
            "outbound",
            BTC,
            0,
            "sell",
            "{}",
        );
    }
    conn.execute("UPDATE transactions SET fiat_rate=10000,fiat_value=10000,fiat_rate_exact='10000',fiat_value_exact='10000' WHERE wallet_id='a'",[]).unwrap();
    run_journals(&conn);
    let writes = conn.total_changes();
    let mut args = json!({"profile_id":"p","compare":[{"name":"By wallet","pool":"wallet"}],"include_activity":true});
    let page = |a: &serde_json::Value| {
        dispatch(
            &conn,
            "ui.profiles.settings",
            &from_json(a).unwrap(),
            &SystemSources,
        )
        .map(|v| to_json(&v))
    };
    let first = page(&args).unwrap();
    assert_eq!(first["variants"][0]["changed_count"], 105);
    assert_eq!(
        first["variants"][0]["changes"].as_array().unwrap().len(),
        100
    );
    args["activity_offsets"] = json!([100]);
    assert_eq!(page(&args).unwrap_err().code, "validation");
    args["expected_input_version"] = first["input_version"].clone();
    args["expected_snapshot"] = first["snapshot_sha256"].clone();
    let last = page(&args).unwrap();
    let v = &last["variants"][0];
    assert_eq!(v["offset"], 100);
    assert_eq!(v["delta"], first["variants"][0]["delta"]);
    assert_eq!(v["delta"], "-4200000");
    assert_eq!(v["changes"].as_array().unwrap().len(), 5);
    let id = v["changes"][4]["row"].as_str().unwrap();
    assert_eq!(last["activity"]["events"][id]["clock"], "00:01:44 UTC");
    args["expected_snapshot"] = json!("stale");
    assert_eq!(page(&args).unwrap_err().code, "stale_input");
    assert_eq!(writes, conn.total_changes());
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

#[test]
fn sale_explanations_include_unchanged_sales_and_follow_the_report_calendar() {
    let conn = open_book();
    insert_wallet(&conn, "a", "Cold", "bitstamp", json!({}));
    conn.execute("INSERT INTO settings(key,value) VALUES('tax.calendar.profile.p','{\"tax_year_start\":\"07-01\",\"timezone\":\"Australia/Sydney\"}')",[]).unwrap();
    for (id, at, direction, kind) in [
        ("a1", "2024-01-01T00:00:00Z", "inbound", "buy"),
        ("a2", "2024-02-01T00:00:00Z", "inbound", "buy"),
        ("a3", "2024-06-30T15:00:00Z", "outbound", "sell"),
        ("a4", "2025-01-31T15:00:00Z", "outbound", "withdrawal"),
        ("a5", "2025-02-01T15:00:00Z", "inbound", "buy"),
        ("a6", "2025-02-02T15:00:00Z", "outbound", "sell"),
    ] {
        insert_tx(&conn, id, "a", id, false, at, direction, BTC, 0, kind, "{}");
    }
    conn.execute(
        "UPDATE transactions SET taxability_override=0 WHERE id='a6'",
        [],
    )
    .unwrap();
    run_journals(&conn);
    let read = |index| {
        to_json(
            &dispatch(
                &conn,
                "ui.profiles.settings",
                &from_json(&json!({"profile_id":"p","compare":{"sale_year":2024,"index":index}}))
                    .unwrap(),
                &SystemSources,
            )
            .unwrap(),
        )
    };
    let first = read(0);
    let second = read(1);
    assert_eq!(first["sale"]["count"], 2);
    assert_eq!(first["sale"]["date"], "2024-07-01");
    assert_eq!(first["sale"]["clock"], "01:00:00 Australia/Sydney");
    assert_eq!(second["sale"]["date"], "2025-02-01");
    assert_eq!(first["sale"]["active"], first["sale"]["trial"]);
    assert_eq!(first["sale"]["active"]["lots"][0]["date"], "2024-01-01");
    assert_eq!(second["sale"]["active"]["lots"][0]["date"], "2024-02-01");
    // The sale shown before stays, wherever it stands now. One that is gone gives way.
    let again = |index: usize, row: &serde_json::Value| {
        let args = json!({"profile_id":"p","compare":{"sale_year":2024,"index":index,"row":row}});
        let args = from_json(&args).unwrap();
        to_json(&dispatch(&conn, "ui.profiles.settings", &args, &SystemSources).unwrap())["sale"]
            .clone()
    };
    assert_eq!(again(0, &second["sale"]["row"]), second["sale"]);
    assert_eq!(again(7, &json!("gone")), second["sale"]);
    let stale = from_json(
        &json!({"profile_id":"p","compare":{"sale_year":2024,"index":1},"expected_snapshot":"old"}),
    )
    .unwrap();
    assert_eq!(
        dispatch(&conn, "ui.profiles.settings", &stale, &SystemSources)
            .unwrap_err()
            .code,
        "stale_input"
    );
}

/// `(id, wallet, day, direction, kind, BTC, rate)` rows priced at their rate.
type Priced<'a> = (&'a str, &'a str, &'a str, &'a str, &'a str, &'a str, i64);

fn priced_book(rows: &[Priced<'_>]) -> kassiber_store::rusqlite::Connection {
    let conn = open_book();
    for (id, label) in [("a", "Cold"), ("b", "Hot")] {
        insert_wallet(&conn, id, label, "bitstamp", json!({}));
    }
    for (id, wallet, day, direction, kind, btc, rate) in rows {
        let at = format!("{day}T12:00:00Z");
        insert_tx(
            &conn,
            id,
            wallet,
            id,
            false,
            &at,
            direction,
            msat(btc),
            0,
            kind,
            "{}",
        );
        conn.execute(
            "UPDATE transactions SET fiat_rate=?1,fiat_rate_exact=cast(?1 as text),
             fiat_value=NULL,fiat_value_exact=NULL WHERE id=?2",
            (rate, id),
        )
        .unwrap();
    }
    conn
}

fn plan(
    conn: &kassiber_store::rusqlite::Connection,
    sell: serde_json::Value,
) -> Result<serde_json::Value, kassiber_envelope::AppError> {
    let writes = conn.total_changes();
    let args = dict([("compare", s(json!({ "sell": sell }).to_string()))]);
    let result = dispatch(conn, "profiles.settings", &args, &SystemSources);
    assert_eq!(writes, conn.total_changes());
    result.map(|report| {
        let report = to_json(&report);
        assert_eq!(report["planning_only"], true);
        assert_eq!(report["report_ready"], false);
        report["planned_sale"].clone()
    })
}

/// `(wallet, election, gain, tax in cents, net)` in the order offered.
fn offers(plan: &serde_json::Value) -> Vec<serde_json::Value> {
    let number = |v: &serde_json::Value| v.as_str().map(|n| n.parse::<f64>().unwrap());
    plan["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| {
            json!([
                o["wallet_id"],
                o["election"],
                number(&o["gain"]),
                o["tax_eur_cents"],
                number(&o["net"])
            ])
        })
        .collect()
}

#[test]
fn an_austrian_planned_sale_prices_each_wallet_and_nets_the_years_losses() {
    let conn = priced_book(&[
        ("alt", "a", "2020-01-01", "inbound", "buy", "2", 10000),
        ("neu", "a", "2024-01-01", "inbound", "buy", "1", 50000),
        ("hot", "b", "2024-01-02", "inbound", "buy", "2", 50000),
        // A EUR 10,000 loss earlier in the year of the first plan.
        ("loss", "b", "2026-02-01", "outbound", "sell", "1", 40000),
    ]);
    conn.execute(
        "UPDATE profiles SET tax_country='at',gains_algorithm='MOVING_AVERAGE_AT' WHERE id='p'",
        [],
    )
    .unwrap();
    run_journals_as(&conn, "at", "MOVING_AVERAGE_AT");
    let sale = |at: &str| plan(&conn, json!({"amount":"1","price":"90000","at":at})).unwrap();
    // Next year nothing nets: 27.5 % of 40,000. Altbestand stays free.
    let next = sale("2027-01-15");
    assert_eq!(next["year"], 2027);
    assert_eq!(next["price_source"], "assumed");
    assert_eq!(next["options"][2]["wallet"], "Hot");
    // The book names its next tax year itself.
    let named = sale("next_tax_year");
    let year = named["year"].as_i64().unwrap();
    assert_eq!(named["date"], format!("{year}-01-01"));
    assert!(year >= 2027);
    assert_eq!(
        offers(&next),
        [
            json!(["a", "alt", 80000.0, 0, 90000.0]),
            json!(["a", null, 40000.0, 1100000, 79000.0]),
            json!(["b", null, 40000.0, 1100000, 79000.0]),
        ]
    );
    // This year the loss comes off first: 27.5 % of 30,000.
    let current = sale("2026-12-30");
    assert_eq!(
        current["tax_before"]["special_rate_base_eur_cents"],
        -1000000
    );
    assert_eq!(current["tax_before"]["estimated_tax_eur_cents"], 0);
    assert_eq!(
        offers(&current)[1],
        json!(["a", null, 40000.0, 825000, 81750.0])
    );
    // Hot holds one BTC; Cold covers two only by reaching into Altbestand.
    let two = plan(
        &conn,
        json!({"amount":"2","price":"90000","at":"2027-01-15"}),
    )
    .unwrap();
    assert_eq!(
        offers(&two),
        [
            json!(["a", "alt", 160000.0, 0, 180000.0]),
            json!(["a", null, 120000.0, 1100000, 169000.0]),
        ]
    );
    assert_eq!(two["holdings"][1]["available_msat"], BTC);
    assert_eq!(two["options"][0]["sales"], 1);
    // Two and a half need more than the Altbestand: sold separately, only the
    // last half is taxed instead of the first whole coin.
    let split = plan(
        &conn,
        json!({"amount":"2.5","price":"90000","at":"2027-01-15"}),
    )
    .unwrap();
    assert_eq!(
        offers(&split),
        [
            json!(["a", "alt", 180000.0, 550000, 219500.0]),
            json!(["a", null, 160000.0, 1100000, 214000.0]),
        ]
    );
    assert_eq!(split["options"][0]["sales"], 2);
    // All three coins cost the same either way, so there is nothing to choose.
    let all = plan(
        &conn,
        json!({"amount":"3","price":"90000","at":"2027-01-15"}),
    )
    .unwrap();
    assert_eq!(offers(&all).len(), 1);
    // Without a price the book's latest one applies.
    let latest = plan(
        &conn,
        json!({"amount":"0.5","at":"2027-01-15","wallet":"b"}),
    )
    .unwrap();
    assert_eq!(latest["price"], "40000");
    assert_eq!(latest["price_source"], "latest_booked");
    assert_eq!(offers(&latest), [json!(["b", null, -5000.0, 0, 20000.0])]);
    for bad in [
        json!({"amount":"0","price":"90000"}),
        json!({"amount":"0.000000000001","price":"90000"}),
        json!({"amount":"-1","price":"90000"}),
        json!({"amount":"1","price":"0"}),
        json!({"amount":"1","price":"90000","at":"2026-01-31"}),
        json!({"amount":"1","price":"90000","at":"soon"}),
        json!({"amount":"1","price":"90000","wallet":"nobody"}),
        json!({"amount":"1","price":"90000","fee":"1"}),
    ] {
        assert_eq!(
            plan(&conn, bad.clone()).unwrap_err().code,
            "validation",
            "{bad}"
        );
    }
    // An hour after the loss, stated in another time zone: its text is the
    // smaller one, and the engine orders by text.
    let at = |at| offers(&plan(&conn, json!({"amount":"1","price":"90000","at":at})).unwrap());
    assert_eq!(at("2026-02-01T11:00:00-02:00"), at("2026-02-01T13:00:00Z"));
}

/// Forty wallets with mixed histories: enough for every way of selling.
fn crowded_book(country: &str, method: &str, pool: &str) -> kassiber_store::rusqlite::Connection {
    let conn = open_book();
    for wallet in 0..40 {
        insert_wallet(
            &conn,
            &format!("w{wallet}"),
            &format!("Wallet {wallet}"),
            "bitstamp",
            json!({}),
        );
    }
    // A small fixed generator, so a failure repeats.
    let mut seed = 7u64;
    let mut next = |bound: u64| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % bound
    };
    for n in 0..240u64 {
        let (wallet, year) = (n % 40, 2019 + n / 40);
        let id = format!("t{n:03}");
        let at = format!(
            "{year}-{:02}-{:02}T{:02}:00:00Z",
            1 + next(12),
            1 + next(28),
            next(24)
        );
        let sells = n >= 160 && next(3) == 0;
        let (direction, kind) = if sells {
            ("outbound", "sell")
        } else {
            ("inbound", "buy")
        };
        let amount = if sells {
            BTC / 1000
        } else {
            (1 + next(40)) as i64 * BTC / 100
        };
        // Some wallets hold only old coins, some only new ones.
        if (wallet % 5 == 0 && year > 2020) || (wallet % 5 == 1 && year < 2022) {
            continue;
        }
        insert_tx(
            &conn,
            &id,
            &format!("w{wallet}"),
            &id,
            false,
            &at,
            direction,
            amount,
            0,
            kind,
            "{}",
        );
        conn.execute(
            "UPDATE transactions SET fiat_rate=?1,fiat_rate_exact=cast(?1 as text),
             fiat_value=NULL,fiat_value_exact=NULL WHERE id=?2",
            (10000 + next(60000) as i64, &id),
        )
        .unwrap();
    }
    conn.execute(
        "UPDATE profiles SET tax_country=?1,gains_algorithm=?2,cost_basis_pool_scope=?3 WHERE id='p'",
        [country, method, pool],
    )
    .unwrap();
    run_journals_as(&conn, country, method);
    conn
}

#[test]
fn one_answer_for_all_wallets_is_each_wallets_own_answer() {
    for (country, method, pool) in [
        ("at", "MOVING_AVERAGE_AT", "global"),
        ("generic", "FIFO", "global"),
        ("generic", "HIFO", "wallet"),
    ] {
        let conn = crowded_book(country, method, pool);
        let mut kept = None;
        for amount in ["0.002", "0.31", "0.9"] {
            let mut sale = |wallet: Option<&str>| {
                let sell = json!({"sell":{"amount":amount,"price":"90000","at":"2027-01-15","wallet":wallet}});
                let answer = kassiber_journals::comparison::dispatch_with(
                    &conn,
                    "profiles.settings",
                    &dict([("compare", s(sell.to_string()))]),
                    &SystemSources,
                    &mut kept,
                );
                to_json(&answer.unwrap())["planned_sale"].clone()
            };
            let all = sale(None);
            let options = all["options"].as_array().unwrap();
            let held = all["holdings"].as_array().unwrap();
            assert!(!options.is_empty(), "{country} {pool} {amount}");
            assert_spread(&all);
            for wallet in held.iter().map(|held| held["wallet_id"].as_str().unwrap()) {
                let mine: Vec<_> = options
                    .iter()
                    .filter(|o| o["wallet_id"] == wallet)
                    .collect();
                let own = sale(Some(wallet));
                let own: Vec<_> = own["options"].as_array().unwrap().iter().collect();
                assert_eq!(mine, own, "{country} {pool} {amount} {wallet}");
            }
        }
    }
}

/// The combination raises exactly the amount, from holdings the wallets have,
/// and no single wallet does it for less tax.
fn assert_spread(plan: &serde_json::Value) {
    let best = &plan["best"];
    let legs = best["legs"].as_array().unwrap();
    let sum: u64 = legs.iter().map(|leg| leg["msat"].as_u64().unwrap()).sum();
    assert_eq!(sum, plan["amount_msat"].as_u64().unwrap());
    for held in plan["holdings"].as_array().unwrap() {
        let taken: u64 = legs
            .iter()
            .filter(|leg| leg["wallet_id"] == held["wallet_id"])
            .map(|leg| leg["msat"].as_u64().unwrap())
            .sum();
        assert!(taken <= held["available_msat"].as_u64().unwrap());
    }
    if let Some(tax) = best["tax_eur_cents"].as_i64() {
        for option in plan["options"].as_array().unwrap() {
            assert!(tax <= option["tax_eur_cents"].as_i64().unwrap(), "{option}");
        }
    }
}

#[test]
fn a_sale_spreads_over_wallets_where_that_costs_least() {
    let conn = priced_book(&[
        ("alt-a", "a", "2020-01-01", "inbound", "buy", "2", 10000),
        ("alt-b", "b", "2020-02-01", "inbound", "buy", "1", 10000),
        ("neu-a", "a", "2024-01-01", "inbound", "buy", "1", 50000),
        ("neu-b", "b", "2024-01-02", "inbound", "buy", "2", 50000),
        // A EUR 10,000 gain this year.
        ("gain", "b", "2026-02-01", "outbound", "sell", "1", 60000),
    ]);
    conn.execute(
        "UPDATE profiles SET tax_country='at',gains_algorithm='MOVING_AVERAGE_AT' WHERE id='p'",
        [],
    )
    .unwrap();
    run_journals_as(&conn, "at", "MOVING_AVERAGE_AT");
    let best = |amount: &str, price: &str| {
        let sell = json!({"amount":amount,"price":price,"at":"2026-12-30"});
        let plan = plan(&conn, sell).unwrap();
        assert_spread(&plan);
        let best = &plan["best"];
        let legs: Vec<_> = best["legs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|leg| {
                json!([
                    leg["wallet"],
                    leg["regime"],
                    leg["msat"].as_u64().unwrap() / BTC as u64
                ])
            })
            .collect();
        (
            legs,
            best["tax_eur_cents"].clone(),
            best["tax_next_year_eur_cents"].clone(),
        )
    };
    // One wallet's Altbestand is enough: one sale.
    assert_eq!(
        best("2", "90000"),
        (vec![json!(["Cold", "alt", 2])], json!(0), json!(0))
    );
    // All three coins of Altbestand sell tax-free, though no wallet holds three.
    assert_eq!(
        best("3", "90000"),
        (
            vec![json!(["Cold", "alt", 2]), json!(["Hot", "alt", 1])],
            json!(0),
            json!(0)
        )
    );
    // The fourth is taxed: 27.5 % of 40,000.
    let (legs, tax, later) = best("4", "90000");
    assert_eq!(
        (legs.len(), tax, later),
        (3, json!(1100000), json!(1100000))
    );
    // Under the average cost Neubestand goes first: its loss of 5,000 takes
    // 1,375 off this year's tax, and nothing off next year's.
    assert_eq!(
        best("1", "45000"),
        (vec![json!(["Cold", "neu", 1])], json!(-137500), json!(0))
    );
    let more = plan(&conn, json!({"amount":"6","price":"90000"})).unwrap();
    assert_eq!(more["best"], json!(null));
    // Without an amount the plan sells all of the Altbestand.
    let open = plan(&conn, json!({"price":"90000"})).unwrap();
    let btc = BTC as u64;
    assert_eq!(
        open["stack"],
        json!({"tax_free_msat": 3 * btc, "rest_msat": 2 * btc})
    );
    assert_eq!(open["amount_msat"], json!(3 * btc));
    assert_eq!(open["best"]["tax_eur_cents"], json!(0));
}

#[test]
fn a_kept_book_answers_the_same_and_only_for_the_state_it_was_loaded_from() {
    let conn = priced_book(&[
        ("low", "a", "2024-01-01", "inbound", "buy", "1", 20000),
        ("high", "b", "2024-02-01", "inbound", "buy", "1", 80000),
    ]);
    run_journals(&conn);
    let mut kept = None;
    let mut ask = |conn: &kassiber_store::rusqlite::Connection, amount: &str| {
        let sell = json!({"sell":{"amount":amount,"price":"100000","at":"2027-01-15"}});
        let args = dict([("compare", s(sell.to_string()))]);
        let answer = kassiber_journals::comparison::dispatch_with(
            conn,
            "profiles.settings",
            &args,
            &SystemSources,
            &mut kept,
        );
        answer.map(|answer| offers(&to_json(&answer)["planned_sale"]))
    };
    let first = ask(&conn, "1").unwrap();
    assert_eq!(first[0], json!(["a", null, 80000.0, null, null]));
    assert_eq!(ask(&conn, "1").unwrap(), first);
    assert_eq!(ask(&conn, "0.5").unwrap()[0][2], 40000.0);
    // An edit is refused until the journals are processed again, then counts.
    conn.execute(
        "UPDATE transactions SET fiat_rate=30000,fiat_rate_exact='30000' WHERE id='low'",
        [],
    )
    .unwrap();
    conn.execute(
        "UPDATE profiles SET journal_input_version=journal_input_version+1 WHERE id='p'",
        [],
    )
    .unwrap();
    assert_eq!(ask(&conn, "1").unwrap_err().code, "journals_stale");
    run_journals(&conn);
    assert_eq!(ask(&conn, "1").unwrap()[0][2], 70000.0);
}

#[test]
fn an_empty_book_says_so() {
    let conn = priced_book(&[]);
    run_journals(&conn);
    let refused = plan(&conn, json!({"amount":"1","price":"90000"})).unwrap_err();
    assert_eq!(refused.code, "nothing_to_sell");
}

#[test]
fn planned_sale_adds_only_its_own_tax_to_a_year_with_gains() {
    let conn = priced_book(&[
        ("neu", "a", "2024-01-01", "inbound", "buy", "2", 50000),
        ("gain", "a", "2026-02-01", "outbound", "sell", "1", 60000),
    ]);
    conn.execute(
        "UPDATE profiles SET tax_country='at',gains_algorithm='MOVING_AVERAGE_AT' WHERE id='p'",
        [],
    )
    .unwrap();
    run_journals_as(&conn, "at", "MOVING_AVERAGE_AT");
    let sale = json!({"amount":"1","price":"90000","at":"2026-12-30"});
    let planned = plan(&conn, sale).unwrap();
    assert_eq!(planned["tax_before"]["estimated_tax_eur_cents"], 275000);
    assert_eq!(
        offers(&planned),
        [json!(["a", null, 40000.0, 1100000, 79000.0])]
    );
}

#[test]
fn a_pledge_leaves_the_altbestand_to_sell() {
    let conn = priced_book(&[
        ("alt", "a", "2020-01-01", "inbound", "buy", "2", 10000),
        ("neu", "a", "2024-01-01", "inbound", "buy", "1", 50000),
        (
            "pledge",
            "a",
            "2024-06-01",
            "outbound",
            "withdrawal",
            "1",
            60000,
        ),
    ]);
    conn.execute_batch(
        "UPDATE profiles SET tax_country='at',gains_algorithm='MOVING_AVERAGE_AT' WHERE id='p';
         INSERT INTO loan_legs(id,workspace_id,profile_id,transaction_id,loan_id,role,created_at)
         VALUES('l','w','p','pledge','loan','collateral_lock','2026-01-01T00:00:00Z');",
    )
    .unwrap();
    run_journals_as(&conn, "at", "MOVING_AVERAGE_AT");
    // Two of the three coins can go, and both of them as Altbestand.
    let open = plan(&conn, json!({"price":"90000"})).unwrap();
    let btc = BTC as u64;
    assert_eq!(
        open["stack"],
        json!({"tax_free_msat": 2 * btc, "rest_msat": 0})
    );
    assert_eq!(open["best"]["tax_eur_cents"], json!(0));
    assert_eq!(
        offers(&open),
        [
            json!(["a", "alt", 160000.0, 0, 180000.0]),
            json!(["a", null, 120000.0, 1100000, 169000.0]),
        ]
    );
}

#[test]
fn a_loss_goes_before_altbestand_and_a_gain_after_it() {
    let conn = priced_book(&[
        ("alt", "a", "2020-01-01", "inbound", "buy", "1", 10000),
        ("cheap", "a", "2024-01-01", "inbound", "buy", "1", 50000),
        ("dear", "b", "2024-01-02", "inbound", "buy", "2", 100000),
        // A EUR 10,000 gain this year.
        ("gain", "b", "2026-02-01", "outbound", "sell", "1", 110000),
    ]);
    conn.execute_batch(
        "UPDATE transactions SET asset='LBTC' WHERE wallet_id='b';
         UPDATE profiles SET tax_country='at',gains_algorithm='MOVING_AVERAGE_AT' WHERE id='p';",
    )
    .unwrap();
    run_journals_as(&conn, "at", "MOVING_AVERAGE_AT");
    let sell = json!({"amount":"1.5","price":"90000","at":"2026-12-30"});
    let best = plan(&conn, sell).unwrap()["best"].clone();
    // One L-BTC at a loss of 10,000, then half a coin of Altbestand.
    assert_eq!(best["tax_eur_cents"], json!(-275000), "{best}");
    let regimes: Vec<_> = best["legs"].as_array().unwrap().iter().collect();
    assert_eq!(regimes.len(), 2);
    assert_eq!(regimes[1]["regime"], "alt");
}

#[test]
fn a_loan_does_not_block_comparisons_and_pledged_coins_cannot_be_planned() {
    let conn = priced_book(&[
        ("buy", "a", "2024-01-01", "inbound", "buy", "3", 20000),
        (
            "pledge",
            "a",
            "2024-06-01",
            "outbound",
            "withdrawal",
            "2",
            30000,
        ),
        (
            "borrowed",
            "b",
            "2024-06-02",
            "inbound",
            "deposit",
            "1",
            30000,
        ),
    ]);
    for (id, role) in [
        ("pledge", "collateral_lock"),
        ("borrowed", "loan_principal_received"),
    ] {
        conn.execute(
            "INSERT INTO loan_legs(id,workspace_id,profile_id,transaction_id,loan_id,role,created_at)
             VALUES(?1,'w','p',?1,'loan',?2,'2026-01-01T00:00:00Z')",
            [id, role],
        )
        .unwrap();
    }
    run_journals(&conn);
    let args = dict([("compare", s(r#"[{"name":"own","pool":"wallet"}]"#))]);
    let compared = to_json(&dispatch(&conn, "profiles.settings", &args, &SystemSources).unwrap());
    assert_eq!(compared["variants"][0]["changed_count"], 0);
    // Cold still owns three coins for tax, but two are with the lender. Hot
    // holds one borrowed coin that has no basis to sell.
    let one = plan(&conn, json!({"amount":"1","price":"50000"})).unwrap();
    assert_eq!(
        one["holdings"],
        json!([{"wallet_id":"a","wallet":"Cold","asset":"BTC","available_msat":BTC}])
    );
    // No Austrian estimate for a generic book: the gain, and no tax figure.
    assert_eq!(offers(&one), [json!(["a", null, 30000.0, null, null])]);
    let more = plan(&conn, json!({"amount":"1.5","price":"50000"})).unwrap();
    assert_eq!(more["options"], json!([]));
}

#[test]
fn an_austrian_book_under_fifo_plans_with_its_own_lots() {
    let conn = priced_book(&[
        ("alt", "a", "2020-01-01", "inbound", "buy", "1", 10000),
        ("neu", "a", "2024-01-01", "inbound", "buy", "1", 50000),
    ]);
    conn.execute(
        "UPDATE profiles SET tax_country='at',gains_algorithm='FIFO' WHERE id='p'",
        [],
    )
    .unwrap();
    run_journals_as(&conn, "at", "FIFO");
    let sale = |amount: &str| {
        let sell = json!({"amount":amount,"price":"90000","at":"2027-01-15"});
        plan(&conn, sell).unwrap()
    };
    // The oldest coin goes first: Altbestand, then Neubestand at 27.5 % of 40,000.
    assert_eq!(
        offers(&sale("1")),
        [json!(["a", null, 80000.0, 0, 90000.0])]
    );
    let both = sale("2");
    assert_eq!(
        offers(&both),
        [json!(["a", null, 120000.0, 1100000, 169000.0])]
    );
    assert_eq!(both["best"]["tax_eur_cents"], json!(1100000));
    assert_eq!(both["best"]["legs"][0]["regime"], json!(null));
}

#[test]
fn a_sale_that_would_change_a_booked_result_is_refused() {
    // The purchase of 23 December is matched to the sale of 15 December; a
    // sale on its own day would take it.
    let conn = priced_book(&[
        ("first", "a", "2026-12-01", "inbound", "buy", "2", 10000),
        ("sold", "a", "2026-12-15", "outbound", "sell", "1", 20000),
        ("back", "a", "2026-12-23", "inbound", "buy", "1", 50000),
    ]);
    conn.execute_batch(
        "UPDATE transactions SET fiat_currency='GBP';
         UPDATE profiles SET tax_country='gb',fiat_currency='GBP',
             gains_algorithm='UK_SHARE_MATCHING' WHERE id='p';",
    )
    .unwrap();
    run_journals_as(&conn, "gb", "UK_SHARE_MATCHING");
    let sale = |at: &str| plan(&conn, json!({"amount":"1","price":"60000","at":at}));
    assert_eq!(
        sale("2026-12-23T18:00:00Z").unwrap_err().code,
        "booked_result_changes"
    );
    assert_eq!(offers(&sale("2026-12-24").unwrap()).len(), 1);
}

#[test]
fn the_booked_price_counts_under_every_bitcoin_name() {
    let conn = priced_book(&[("buy", "a", "2024-01-01", "inbound", "buy", "1", 50000)]);
    conn.execute("UPDATE transactions SET asset='L-BTC'", [])
        .unwrap();
    run_journals(&conn);
    let plan = plan(&conn, json!({"amount":"1"})).unwrap();
    assert_eq!(plan["price_source"], "latest_booked");
}
