//! Offline design fixtures using the same read projection as the live view.
use super::*;
pub(in crate::custody) fn sample(a: &mut App, expanded: Option<usize>) {
    a.navigate(super::super::route::HOME);
    a.custody.scope = a.expected_scope().to_string();
    a.custody.seen = a.route.0.clone();
    a.custody.generation = a.book_generation;
    let quote = json!({"rate":"100000","source":"kraken-csv","timestamp":"2026-03-16T13:20:00Z","granularity":"minute"});
    let buy = json!({"kind":"buy","occurred_at":"2026-03-16T13:20:22Z","provider":"Coinfinity","asset":"BTC","currency":"EUR",
        "out":{"amount":"10200","asset":"EUR","basis":"payment"},"in":{"asset":"BTC","amount":"0.1","transaction_id":"buy-receipt"},
        "fees":[{"kind":"fiat","asset":"EUR","amount":"50"}],"market_value":"10000","market_rate":"100000",
        "benchmark":quote,"execution_rate":"101500","effective_rate":"102000","premium_pct":"1.50","effective_premium_pct":"2.00",
        "effective_delta":"200","consideration":"10150","payment":"10200","journal":{"currency":"EUR","cost_basis":"10200"}});
    let sale = json!({"kind":"sell","occurred_at":"2026-03-11T12:05:00Z","provider":"Peach","asset":"BTC","currency":"EUR",
        "out":{"asset":"BTC","amount":"0.02","transaction_id":"sale-send"},"in":{"amount":"1980","asset":"EUR","basis":"payment"},
        "market_value":"2000","market_rate":"100000","effective_rate":"99000","effective_premium_pct":"-1.00","payment":"1980","effective_delta":"-20",
        "journal":{"currency":"EUR","cost_basis":"1630","gain_loss":"350"}});
    let rail = json!({"kind":"swap","occurred_at":"2026-03-08T10:00:00Z","provider":"Boltz","asset":"BTC","currency":"EUR",
        "out":{"asset":"BTC","amount":"0.01","msat":"1000000000","rail":"bitcoin","transaction_id":"send"},"in":{"asset":"BTC","amount":"0.00987","msat":"987000000","rail":"lightning","transaction_id":"receipt"},
        "fees":[{"kind":"observed","asset":"BTC","amount":"0.00003","msat":"3000000"}],"difference_msat":"10000000","difference":"0.0001"});
    let stable = json!({"id":"buy","route_index":0,"next":["swap"],"kind":"buy","occurred_at":"2026-02-14T09:00:00Z","provider":"Kraken","asset":"USDT","currency":"EUR",
        "out":{"amount":"920","asset":"EUR","basis":"payment"},"in":{"asset":"USDT","amount":"1000"},"payment":"920","effective_rate":"0.92"});
    let swap = json!({"id":"swap","route_index":0,"next":[],"kind":"swap","occurred_at":"2026-02-14T10:00:00Z","provider":"Kraken","asset":"USDT","currency":"EUR",
        "out":{"asset":"USDT","amount":"1000"},"in":{"asset":"BTC","amount":"0.009108","msat":"910800000","rail":"bitcoin"},"effective_rate":"0.000009108",
        "effective_delta":"-9.2","out_market_value":"920","in_market_value":"910.8","effective_premium_pct":"-1.00"});
    let estimate = json!({"kind":"buy","occurred_at":"2026-01-16T13:20:22Z","provider":"RoboSats","asset":"BTC","currency":"EUR",
        "estimated":true,"out":{"asset":"EUR","basis":"missing"},"in":{"asset":"BTC","amount":"0.005"},"market_value":"470","market_rate":"94000"});
    let groups = json!([
        {"year":"2026","provider":"Coinfinity","kind":"buy","asset":"BTC","currency":"EUR","count":1,"priced_count":1,"average_premium_percent":"2.00"},
        {"year":"2026","provider":"Peach","kind":"sell","asset":"BTC","currency":"EUR","count":1,"priced_count":1,"average_premium_percent":"-1.00"},
        {"year":"2026","provider":"Kraken","kind":"buy","asset":"USDT","currency":"EUR","count":1,"priced_count":0},
        {"year":"2026","provider":"RoboSats","kind":"buy","asset":"BTC","currency":"EUR","count":1,"priced_count":0}
    ]);
    a.custody.economics = State {
        scope: a.expected_scope(),
        generation: a.book_generation,
        expanded,
        data: Some(
            json!({"input_version":1,"total":5,"routes":[{"status":"possible","grouped":true,"steps":[stable,swap]}],"events":[buy,sale,rail,swap,estimate],"annual":groups}),
        ),
        ..Default::default()
    };
}

pub(in crate::custody) fn sample_move(a: &mut App, payout: bool) {
    sample(a, Some(0));
    let data = a.custody.economics.data.as_mut().unwrap();
    let mut event = data["events"][2].clone();
    if payout {
        event["kind"] = json!("payout");
        event["in"] = json!({"asset":"BTC","amount":"0.00987","msat":"987000000"});
    } else {
        event["kind"] = json!("transfer");
        event["provider"] = json!("other");
        event["in"] = json!({"asset":"BTC","amount":"0.00997","msat":"997000000","rail":"bitcoin","transaction_id":"receipt"});
        event["difference"] = Value::Null;
        event["difference_msat"] = Value::Null;
    }
    data["events"] = json!([event]);
    data["total"] = json!(1);
    data["annual"] = json!([]);
    data["routes"] = json!([]);
}

/// Ark: a Bark wallet paying an own on-chain wallet, and moving to Lightning.
pub(in crate::custody) fn sample_ark(a: &mut App, expanded: Option<usize>) {
    sample_move(a, false);
    let p = &mut a.custody.economics;
    p.expanded = expanded;
    let data = p.data.as_mut().unwrap();
    let mut offboard = data["events"][0].clone();
    offboard["out"]["layer"] = json!("ark");
    let mut swap = offboard.clone();
    swap["kind"] = json!("swap");
    swap["in"]["rail"] = json!("lightning");
    data["events"] = json!([offboard, swap]);
    data["total"] = json!(2);
}

pub(in crate::custody) fn sample_comparison(a: &mut App) {
    sample(a, None);
    let p = &mut a.custody.economics;
    p.show_comparison = true;
    p.group = Some(0);
    let data = p.data.as_mut().unwrap();
    p.selected_group = Some(data["annual"][0].clone());
    data["events"].as_array_mut().unwrap().truncate(1);
    data["total"] = json!(1);
}

pub(in crate::custody) fn sample_fees(a: &mut App) {
    sample_move(a, false);
    let data = a.custody.economics.data.as_mut().unwrap();
    let event = &mut data["events"][0];
    event["kind"] = json!("swap");
    event["in"] = json!({"asset":"BTC","amount":"0.00996","msat":"996000000","rail":"lightning","transaction_id":"receipt"});
    event["fees"]
        .as_array_mut()
        .unwrap()
        .push(json!({"asset":"BTC","kind":"provider","amount":"0.00001","msat":"1000000"}));
}

pub(in crate::custody) fn sample_annual_sale(a: &mut App) {
    sample(a, Some(0));
    let p = &mut a.custody.economics;
    let data = p.data.as_mut().unwrap();
    p.group = Some(1);
    p.selected_group = Some(data["annual"][1].clone());
    let buy = json!({"id":"buy","kind":"buy","next":["sale"],"occurred_at":"2026-03-10T10:00:00Z",
        "out":{"amount":"1630","asset":"EUR","basis":"payment"},
        "in":{"transaction_id":"receipt","asset":"BTC","msat":"2000000000"}});
    let mut sale = data["events"][1].clone();
    sale["id"] = json!("sale");
    sale["route_index"] = json!(0);
    sale["out"]["msat"] = json!("2000000000");
    data["routes"] = json!([{"status":"possible","steps":[buy,sale]}]);
    data["events"] = json!([sale]);
    data["total"] = json!(1);
}

pub(in crate::custody) fn sample_route(a: &mut App, split: bool, expanded: bool) {
    sample(a, expanded.then_some(3));
    let data = a.custody.economics.data.as_mut().unwrap();
    let mut buy = data["routes"][0]["steps"][0].clone();
    let mut swap = data["events"][3].clone();
    let mut last = data["events"][2].clone();
    last["id"] = json!("lightning");
    last["route_index"] = json!(0);
    last["occurred_at"] = json!("2026-02-14T10:21:00Z");
    last["out"] = json!({"amount":"0.009108","msat":"910800000","asset":"BTC","rail":"bitcoin"});
    last["in"] = json!({"amount":"0.009","msat":"900000000","asset":"BTC","rail":"lightning"});
    last["difference"] = json!("0.000078");
    last["difference_msat"] = json!("7800000");
    last["next"] = json!([]);
    last["out"]["transaction_id"] = json!("send");
    last["in"]["transaction_id"] = json!("receipt");
    buy["in"]["transaction_id"] = json!("buy");
    swap["out"]["transaction_id"] = json!("swap-out");
    swap["in"]["transaction_id"] = json!("swap-in");
    let steps = if split {
        let sale = json!({"id":"sale","route_index":0,"kind":"sell","occurred_at":"2026-02-14T10:15:00Z","provider":"Peach","asset":"BTC","currency":"EUR",
            "out":{"asset":"BTC","amount":"0.003","msat":"300000000"},"in":{"asset":"EUR","amount":"301","basis":"payment"},
            "payment":"301","market_value":"300","market_rate":"100000","effective_premium_pct":"0.33"});
        last["out"] =
            json!({"amount":"0.006108","msat":"610800000","asset":"BTC","rail":"bitcoin"});
        last["in"] = json!({"amount":"0.006","msat":"600000000","asset":"BTC","rail":"lightning","transaction_id":"receipt"});
        last["out"]["transaction_id"] = json!("send");
        swap["next"] = json!(["sale", "lightning"]);
        vec![buy, swap, sale, last]
    } else {
        buy["fees"] = json!([{"asset":"EUR","kind":"fiat","amount":"2"}]);
        swap["next"] = json!(["lightning"]);
        vec![buy, swap, last]
    };
    let mut path = json!({"status":"possible","grouped":true,"steps":steps,"branched":split,"truncated":false});
    if !split {
        path["effective_rate"] = json!({"amount":"102222.2222222222222","display_amount":"102222.22","currency":"EUR","asset":"BTC"});
    }
    data["routes"] = json!([path]);
    data["events"][3] = steps.last().unwrap().clone();
}

pub(in crate::custody) fn sample_open(a: &mut App) {
    sample(a, Some(0));
    let data = a.custody.economics.data.as_mut().unwrap();
    let mut swap = data["routes"][0]["steps"][1].clone();
    swap["next"] = json!([]);
    swap["open_after"] = json!("competing");
    let buy = data["routes"][0]["steps"][0].clone();
    data["routes"] = json!([{"status":"possible","steps":[buy,swap]}]);
    data["events"] = json!([swap, buy]);
    data["total"] = json!(2);
}

pub(in crate::custody) fn sample_missing(a: &mut App) {
    sample(a, Some(0));
    let data = a.custody.economics.data.as_mut().unwrap();
    let path = json!({"id":"path:cg_sample","gap_id":"cg_sample","kind":"wallet_path","status":"possible",
        "occurred_at":"2026-03-19T13:20:22Z","received_at":"2026-09-11T08:02:09Z","asset":"BTC",
        "out":{"amount":"0.00997","msat":"997000000","asset":"BTC","rail":"bitcoin","transaction_id":"send"},
        "in":{"amount":"0.00987","msat":"987000000","asset":"BTC","rail":"bitcoin","transaction_id":"receive"},
        "hops":3,"balances_msat":["997000000","996000000","995000000","987000000"],
        "difference_msat":"10000000","competing":false,"fees":[]});
    let events = data["events"].as_array_mut().unwrap();
    events.insert(0, path);
    data["total"] = json!(events.len());
    data["wallet_search"] = json!({"found":1,"limited":false,"max_hops":3});
}

/// Two ordinary payments and one that another payment could be meant by.
pub(super) fn statement() -> Value {
    let trade = |id: &str,
                 name: &str,
                 day: &str,
                 paid: &str,
                 asset: &str,
                 msat: &str,
                 premium: &str,
                 rivals: u64| {
        let payment = json!({"amount":paid,"currency":"EUR","booking_date":day,"line_id":null});
        let sold = !paid.starts_with('-');
        let fee = if sold { "200000" } else { "0" };
        let replaces = if rivals > 0 {
            json!({"currency":"EUR","value":"490","rate":null})
        } else {
            Value::Null
        };
        json!({"payment":payment,"counterparty_name":name,"reason":null,"rivals":rivals,"candidates":1,"movements":[{
            "transaction_id":id,"wallet":"Savings","asset":asset,"occurred_at":"2026-03-02T18:00:00Z","reasons":[],
            "principal_msat":msat,"fee_msat":fee,"premium_percent":premium,"operation":{"type":"p2p_trade","transaction_id":id,
                "trade":{"payment":payment,"days":3,"asset":asset,"principal_msat":msat,"fee_msat":fee,"replaces":replaces,"alone":rivals>0}}}]})
    };
    json!({"input_version":7,"total":1240,"next_offset":1000,"skipped":{"other_currency":2,"too_many_movements":1},"rows":[
        trade("one","Alice Example","2026-03-03","-1020","BTC","1000000000","2.00",0),
        trade("two","Bob Example","2026-03-04","985","BTC","1000000000","-1.50",0),
        trade("three","","2026-03-03","-500","LBTC","500000000","0.00",1),
    ]})
}

/// The payments page with a listed statement, its approval, or nothing yet.
pub(in crate::custody) fn sample_payments(a: &mut App, step: &str) {
    a.navigate(super::super::route::PAYMENTS);
    let scope = a.expected_scope().to_string();
    let (route, generation) = (a.route.0.clone(), a.book_generation);
    (a.custody.scope, a.custody.seen, a.custody.generation) = (scope, route, generation);
    payments::sample(a, step);
}
