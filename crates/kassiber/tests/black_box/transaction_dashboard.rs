//! `ui.transactions.dashboard`. Replaces the kill-holding tests of
//! `tests/test_rust_transaction_dashboard.py`. Every request names its
//! `until`, so no bucket depends on the day the test runs.

use serde_json::json;

use crate::desktop::{self, compare, some, ACTIVITY, DECADE};
use crate::support::Transcript;

const KIND: &str = "ui.transactions.dashboard";

#[test]
fn test_years_index_and_bucket_sizes_match_wire_bytes() {
    let sandbox = desktop::book();
    sandbox.sql(&format!("{ACTIVITY}{DECADE}"));
    let mut t = Transcript::new("transaction_dashboard/years_index_and_bucket_sizes");
    let until = "2025-06-30T23:59:59Z";
    let mut args = Vec::new();
    for timezone in [
        "UTC",
        "Europe/Vienna",
        "America/New_York",
        "Pacific/Kiritimati",
    ] {
        args.push(json!({"period": "all", "timezone": timezone, "until": until}));
        args.push(
            json!({"period": "all", "timezone": timezone, "wallet": "exchange",
            "until": until}),
        );
        args.push(
            json!({"period": "all", "timezone": timezone, "resolveAuto": true,
            "until": until}),
        );
    }
    for period in [
        "4years", "4y", "4 Year", "5years", "10y", "15years", "30days", "3months", "ytd", "1year",
    ] {
        args.push(json!({"period": period, "since": "2016-01-01T00:00:00Z", "until": until}));
    }
    for until in [
        "2014-01-01T00:00:00Z",
        "2017-06-01T00:00:00Z",
        "2025-04-30T00:00:00Z",
    ] {
        args.push(json!({"period": "all", "until": until, "resolveAuto": true}));
    }
    let responses = compare(&mut t, &sandbox, KIND, &some(args));
    let first = &responses[0]["data"];
    assert_eq!(first["bucketSize"], "year");
    let years: Vec<i64> = first["history"]["years"]
        .as_array()
        .unwrap()
        .iter()
        .map(|y| y["year"].as_i64().unwrap())
        .collect();
    assert_eq!(years.last(), Some(&2012));
    assert!(!years.contains(&1970));
    t.finish();
}
