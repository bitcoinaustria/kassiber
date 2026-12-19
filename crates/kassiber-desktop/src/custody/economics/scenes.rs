//! Offline design fixtures using the same read projection as the live view.
use super::*;
pub(in crate::custody) fn sample(a: &mut App, expanded: Option<usize>) {
    a.navigate(super::super::route::HOME);
    a.custody.scope = a.expected_scope().to_string();
    a.custody.seen = a.route.0.clone();
    a.custody.generation = a.book_generation;
    let quote = json!({"rate":"100000","source":"kraken-csv","timestamp":"2026-03-16T13:20:00Z","granularity":"minute"});
    let buy = json!({"kind":"buy","occurred_at":"2026-03-16T13:20:22Z","provider":"Coinfinity","asset":"BTC","currency":"EUR",
        "out":{"amount":"10200","asset":"EUR","basis":"payment"},"in":{"asset":"BTC","amount":"0.1"},
        "fees":[{"kind":"fiat","asset":"EUR","amount":"50"}],"market_value":"10000","market_rate":"100000",
        "benchmark":quote,"execution_rate":"101500","effective_rate":"102000","premium_pct":"1.50","effective_premium_pct":"2.00",
        "effective_delta":"200","consideration":"10150","payment":"10200","journal":{"currency":"EUR","cost_basis":"10200"}});
    let sale = json!({"kind":"sell","occurred_at":"2026-03-11T12:05:00Z","provider":"Peach","asset":"BTC","currency":"EUR",
        "out":{"asset":"BTC","amount":"0.02"},"in":{"amount":"1980","asset":"EUR","basis":"payment"},
        "market_value":"2000","market_rate":"100000","effective_rate":"99000","effective_premium_pct":"-1.00","payment":"1980","effective_delta":"-20",
        "journal":{"currency":"EUR","cost_basis":"1630","gain_loss":"350"}});
    let rail = json!({"kind":"swap","occurred_at":"2026-03-08T10:00:00Z","provider":"Boltz","asset":"BTC","currency":"EUR",
        "out":{"asset":"BTC","amount":"0.01","msat":"1000000000","rail":"bitcoin"},"in":{"asset":"BTC","amount":"0.00987","msat":"987000000","rail":"lightning"},
        "fees":[{"kind":"observed","asset":"BTC","amount":"0.00003","msat":"3000000"}],"difference_msat":"10000000","difference":"0.0001"});
    let stable = json!({"kind":"buy","occurred_at":"2026-02-14T09:00:00Z","provider":"Kraken","asset":"USDT","currency":"EUR",
        "out":{"amount":"920","asset":"EUR","basis":"payment"},"in":{"asset":"USDT","amount":"1000"},"payment":"920","effective_rate":"0.92"});
    let swap = json!({"kind":"swap","occurred_at":"2026-02-14T10:00:00Z","provider":"Kraken","asset":"USDT","currency":"EUR",
        "out":{"asset":"USDT","amount":"1000"},"in":{"asset":"BTC","amount":"0.009108"},"effective_rate":"0.000009108",
        "effective_delta":"-9.2","out_market_value":"920","in_market_value":"910.8","effective_premium_pct":"-1.00","possible_previous":stable});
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
        folded: expanded.is_some(),
        data: Some(
            json!({"input_version":1,"total":6,"events":[buy,sale,rail,swap,stable,estimate],"annual":groups}),
        ),
        ..Default::default()
    };
}
