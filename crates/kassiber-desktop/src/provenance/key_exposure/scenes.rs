//! Headless states of Key exposure (registered as `key-exposure-*` in `provenance::SCENES`).
//! Every scene reads the disposable book's real report first. A book without addresses gets a
//! small SYNTHETIC report for the scenes that need rows, so the list, the filter and an open
//! row render on any open book; nothing is written.

use serde_json::{Value, json};

use crate::app::{App, ThemeMode};
use crate::i18n::Lang;

/// Navigates to the page and waits for the report.
pub fn open(a: &mut App) {
    a.navigate(super::ROUTE);
    super::prime(a);
}

pub fn light(a: &mut App) {
    a.prefs.theme = ThemeMode::Light;
    with_rows(a);
}

pub fn german(a: &mut App) {
    a.prefs.lang = Lang::De;
    with_rows(a);
}

/// The page over a report with rows: the book's own, or the sample when it has none.
pub fn with_rows(a: &mut App) {
    open(a);
    let empty = a
        .provenance
        .key_exposure
        .payload
        .as_ref()
        .and_then(|p| p.get("addresses"))
        .and_then(Value::as_array)
        .is_none_or(|v| v.is_empty());
    if empty {
        let s = &mut a.provenance.key_exposure;
        let sample = sample(s.taproot_hidden);
        s.payload = Some(sample);
        s.loading = false;
        s.error = None;
    }
}

/// The first read in flight.
pub fn loading(a: &mut App) {
    open(a);
    let s = &mut a.provenance.key_exposure;
    s.payload = None;
    s.loading = true;
}

/// The first read failed after its retries.
pub fn error(a: &mut App) {
    open(a);
    let s = &mut a.provenance.key_exposure;
    s.payload = None;
    s.loading = false;
    s.error = Some("Database is busy; try again in a moment.".into());
}

/// A book without addresses: the daemon's report for it (nothing synced yet).
pub fn empty(a: &mut App) {
    open(a);
    a.provenance.key_exposure.payload = Some(json!({
        "schema_version": 1,
        "summary": {
            "state": "no_addresses", "address_count": 0, "in_danger_count": 0,
            "reused_funded_count": 0, "reused_count": 0, "clean_count": 0,
            "exposed_key_count": 0, "funded_msat": "0", "in_danger_msat": "0",
            "reused_funded_msat": "0", "in_danger_spent_count": 0,
            "in_danger_spent_msat": "0", "in_danger_on_receive_count": 0,
            "in_danger_on_receive_msat": "0", "clean_funded_count": 0,
            "clean_funded_msat": "0", "script_type_counts": {},
        },
        "coverage": {
            "local_only": true, "egress": "none", "transactions": 0,
            "transactions_with_graph": 0, "transactions_without_graph": 0,
            "transactions_without_ownership": 0, "transactions_retracted": 0,
            "transactions_other_chain": 0, "transactions_custodial": 0,
            "transactions_unreadable": 0, "inventory_outputs": 0, "complete": true,
        },
        "addresses": [],
    }));
}

/// The "Reused, key still hidden" legend entry pressed: the list narrowed to that kind.
pub fn filtered(a: &mut App) {
    with_rows(a);
    super::open_list(
        a,
        &mut rune::Tx::default(),
        Some(super::Filter::Kind(super::Risk::ReusedHidden)),
    );
}

/// Count Taproot from the first spend, including in the synthetic example.
pub fn taproot_hidden(a: &mut App) {
    a.provenance.key_exposure.taproot_hidden = true;
    with_rows(a);
}

/// The list with the empty addresses shown too.
pub fn with_empty(a: &mut App) {
    with_rows(a);
    super::open_list(a, &mut rune::Tx::default(), None);
}

/// SYNTHETIC: the same totals distributed across wallets. Splitting each
/// template's outputs preserves exact amounts while exercising the map cap.
pub fn portfolio(a: &mut App) {
    portfolio_scene(a, [20, 10, 10, 25]);
}

pub fn many(a: &mut App) {
    portfolio_scene(a, [20, 10, 10, 1000]);
}

fn portfolio_scene(a: &mut App, counts: [usize; 4]) {
    open(a);
    let mut p = sample(false);
    let templates = p["addresses"].take();
    let mut rows = vec![];
    for (group, (&index, &count)) in [0usize, 1, 2, 4].iter().zip(&counts).enumerate() {
        let template: &Value = &templates[index];
        for i in 0..count {
            let mut item = template.clone();
            let id = rows.len() + 1;
            let wallet = (i + group) % (group + 2);
            let name = ["Cold Storage", "Treasury", "Spending", "BTCPay", "Savings"][wallet];
            item["wallets"] = json!([{"id":format!("demo-{wallet}"),"label":name}]);
            let prefix = if group == 0 { "bcrt1p" } else { "bcrt1q" };
            item["address"] = json!(format!("{prefix}example{id:04}"));
            if group == 0 {
                item["script_pubkey"] = json!(format!("5120{id:064x}"));
                item["public_key"] = json!(format!("{id:064x}"));
            } else {
                item["script_pubkey"] = json!(format!("0014{id:040x}"));
                if group == 1 {
                    item["public_key"] = json!(format!("02{id:064x}"));
                }
            }
            item["funded_msat"] = json!(
                (template["funded_msat"]
                    .as_str()
                    .unwrap()
                    .parse::<u64>()
                    .unwrap()
                    / count as u64)
                    .to_string()
            );
            let mut received = 0;
            for (j, out) in item["outputs"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .enumerate()
            {
                let msat =
                    out["amount_msat"].as_str().unwrap().parse::<u64>().unwrap() / count as u64;
                received += msat;
                out["amount_msat"] = json!(msat.to_string());
                out["outpoint"] = json!(format!("{id:064x}:{j}"));
            }
            item["received_msat"] = json!(received.to_string());
            rows.push(item);
        }
    }
    rows.push(templates[3].clone());
    let [receipt, spent, reused, clean] = counts;
    p["summary"]["address_count"] = json!(rows.len());
    p["summary"]["in_danger_count"] = json!(spent + receipt);
    p["summary"]["in_danger_spent_count"] = json!(spent);
    p["summary"]["in_danger_on_receive_count"] = json!(receipt);
    p["summary"]["reused_funded_count"] = json!(reused);
    p["summary"]["clean_funded_count"] = json!(clean);
    p["summary"]["clean_count"] = json!(clean);
    p["addresses"] = Value::Array(rows);
    p["coverage"]["complete"] = json!(true);
    p["coverage"]["transactions_without_graph"] = json!(0);
    let s = &mut a.provenance.key_exposure;
    s.payload = Some(p);
    s.taproot_hidden = false;
    s.loading = false;
    s.error = None;
}

/// The optional explanation above the dashboard.
pub fn why(a: &mut App) {
    with_rows(a);
    a.provenance.key_exposure.open.insert("why".into());
}

/// Expanded evidence for the first row with a recorded key.
pub fn expanded(a: &mut App) {
    with_rows(a);
    super::open_list(a, &mut rune::Tx::default(), None);
    let first = a
        .provenance
        .key_exposure
        .payload
        .as_ref()
        .and_then(|p| p.get("addresses"))
        .and_then(Value::as_array)
        .and_then(|v| v.iter().find(|x| x["public_key"].is_string()).cloned());
    if let Some(x) = first {
        let id = super::row_id(&x);
        a.provenance.key_exposure.open.insert(format!("key-{id}"));
        a.provenance.key_exposure.open.insert(id);
    }
}

/// A square opens its evidence over the map.
pub fn picked(a: &mut App) {
    with_rows(a);
    let id = a
        .provenance
        .key_exposure
        .payload
        .as_ref()
        .and_then(|p| p.get("addresses"))
        .and_then(Value::as_array)
        .and_then(|v| {
            v.iter()
                .find(|x| super::risk(x) == super::Risk::Revealed)
                .or_else(|| v.first())
        })
        .map(super::row_id);
    if let Some(id) = id {
        super::select(a, &id);
    }
}

/// SYNTHETIC: one address of each status (regtest, made-up scripts and keys).
pub(super) fn sample(taproot_hidden: bool) -> Value {
    let out = |txid: char, vout: u32, msat: &str, spent: bool, at: &str| {
        json!({
            "outpoint": format!("{}:{vout}", txid.to_string().repeat(64)),
            "amount_msat": msat,
            "spent": spent,
            "spent_by": if spent { json!("e".repeat(64)) } else { Value::Null },
            "occurred_at": at,
        })
    };
    let wallet = json!([{"id": "w-cold", "label": "Cold Storage"}]);
    let addr = |address: &str,
                script: &str,
                kind: &str,
                status: &str,
                exposure: &str,
                key: Option<(&str, &str)>,
                recv: u64,
                spent: u64,
                funded: &str,
                outputs: Vec<Value>| {
        json!({
            "network": "regtest",
            "address": address,
            "script_pubkey": script,
            "script_type": kind,
            "status": status,
            "exposure": exposure,
            "public_key": key.map(|k| k.0),
            "public_key_encoding": key.map(|k| k.1),
            "receive_count": recv,
            "spend_count": spent,
            "funded_output_count": outputs.iter().filter(|o| o["spent"] == false).count(),
            "received_msat": "250000000000",
            "funded_msat": funded,
            "first_seen_at": "2025-02-24T09:23:00Z",
            "last_seen_at": "2026-10-04T10:47:00Z",
            "wallets": wallet,
            "outputs": outputs,
        })
    };
    let taproot_key = "b48b04a2e25ea3252dc215f996f5ff81ab207b007335c7e52c9767384859e20a";
    let p2wpkh_key = "02a1633cafcc01ebfb6d78e39f687a1f0995c62fc95f51ead10a02ee0be551b5dc";
    let mut report = json!({
        "schema_version": 1,
        "options": {"taproot_exposed": !taproot_hidden},
        "summary": {
            "state": "in_danger", "address_count": 5, "in_danger_count": 2,
            "reused_funded_count": 1, "reused_count": 1, "clean_count": 1,
            "exposed_key_count": 3, "funded_msat": "355000000000",
            "in_danger_msat": "300000000000", "reused_funded_msat": "50000000000",
            "in_danger_spent_count": 1, "in_danger_spent_msat": "100000000000",
            "in_danger_on_receive_count": 1, "in_danger_on_receive_msat": "200000000000",
            "clean_funded_count": 1, "clean_funded_msat": "5000000000",
            "script_type_counts": {"p2tr": 1, "p2wpkh": 4},
        },
        "coverage": {
            "local_only": true, "egress": "none", "transactions": 12,
            "transactions_with_graph": 11, "transactions_without_graph": 1,
            "transactions_without_ownership": 0, "transactions_retracted": 0,
            "transactions_other_chain": 0, "transactions_custodial": 0,
            "transactions_unreadable": 0, "inventory_outputs": 4, "complete": false,
        },
        "addresses": [
            addr("bcrt1pkj9sfghzt63j2twzzhueda0lsx4jq7cqwv6u0efvjannsjzeug9qxy35q0",
                 &format!("5120{taproot_key}"), "p2tr", "in_danger", "on_receive",
                 Some((taproot_key, "x_only")), 1, 0, "200000000000",
                 vec![out('a', 0, "200000000000", false, "2025-02-24T09:23:00Z")]),
            addr("bcrt1q6rz28mcfaxtmd6v789l9rrlrusdprr9pz3cppk",
                 "0014d0c4a3ef09e997b6e99e397e518fe3e41a118ca1", "p2wpkh", "in_danger", "spent",
                 Some((p2wpkh_key, "compressed")), 2, 1, "100000000000",
                 vec![out('b', 1, "150000000000", true, "2025-03-01T12:00:00Z"),
                      out('c', 0, "100000000000", false, "2026-10-04T10:47:00Z")]),
            addr("bcrt1qw508d6qejxtdg4y5r3zarvary0c5xw7kygt080",
                 "0014751e76e8199196d454941c45d1b3a323f1433bd6", "p2wpkh", "reused_funded",
                 "hidden", None, 2, 0, "50000000000",
                 vec![out('d', 0, "25000000000", false, "2025-05-10T08:00:00Z"),
                      out('f', 2, "25000000000", false, "2025-06-10T08:00:00Z")]),
            addr("bcrt1qrp33g0q5c5txsp9arysrx4k6zdkfs4nce4xj0gdcccefvpysxf3qzf4jry",
                 "00201863143c14c5166804bd19203356da136c985678cd4d27a1b8c6329604903262", "p2wsh",
                 "reused", "spent", None, 3, 3, "0",
                 vec![out('1', 0, "10000000000", true, "2025-01-02T08:00:00Z"),
                      out('2', 0, "10000000000", true, "2025-01-03T08:00:00Z"),
                      out('3', 0, "10000000000", true, "2025-01-04T08:00:00Z")]),
            addr("bcrt1qxhxu7d6z2e8ypc3pr5u7l6kp0tzlqjfvqkqyw9",
                 "001435cdcf3742564e40e2211d39efeac17ac5f04926", "p2wpkh", "clean", "hidden",
                 None, 1, 0, "5000000000", vec![out('9', 1, "5000000000", false, "2026-01-15T08:00:00Z")]),
        ],
    });
    // The sample's only Taproot address received once and has never been spent from.
    if taproot_hidden {
        let taproot = &mut report["addresses"][0];
        taproot["status"] = json!("clean");
        taproot["exposure"] = json!("hidden");
        taproot["public_key"] = Value::Null;
        taproot["public_key_encoding"] = Value::Null;
        let summary = &mut report["summary"];
        summary["in_danger_count"] = json!(1);
        summary["clean_count"] = json!(2);
        summary["exposed_key_count"] = json!(2);
        summary["in_danger_msat"] = json!("100000000000");
        summary["in_danger_on_receive_count"] = json!(0);
        summary["in_danger_on_receive_msat"] = json!("0");
        summary["clean_funded_count"] = json!(2);
        summary["clean_funded_msat"] = json!("205000000000");
    }
    report
}
