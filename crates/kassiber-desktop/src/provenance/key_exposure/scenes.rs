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
        let mut sample = sample();
        sample["options"]["taproot_exposed"] = json!(!s.taproot_hidden);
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
    super::toggle_filter(a, super::Risk::ReusedHidden);
}

/// The Taproot switch off: the book's report read again with Taproot keys counted as hidden
/// until spent from (the sample, which cannot be re-read, keeps its counting).
pub fn taproot_hidden(a: &mut App) {
    a.provenance.key_exposure.taproot_hidden = true;
    with_rows(a);
}

/// The list with the empty addresses shown too.
pub fn with_empty(a: &mut App) {
    with_rows(a);
    super::toggle_empty(a);
}

/// SYNTHETIC: 900 more funded addresses in one wallet, mixed kinds: the map row stops after
/// its first squares with "+N more".
pub fn many(a: &mut App) {
    with_rows(a);
    let Some(p) = a.provenance.key_exposure.payload.as_mut() else {
        return;
    };
    let Some(list) = p.get_mut("addresses").and_then(Value::as_array_mut) else {
        return;
    };
    let kinds = [
        ("in_danger", "spent"),
        ("clean", "hidden"),
        ("reused_funded", "hidden"),
    ];
    for i in 0..900usize {
        let (status, exposure) = kinds[i % kinds.len()];
        list.push(json!({
            "network": "regtest",
            "address": format!("bcrt1qsynthetic{i:04}"),
            "script_pubkey": format!("0014{i:040}"),
            "script_type": "p2wpkh",
            "status": status,
            "exposure": exposure,
            "receive_count": 1,
            "spend_count": 0,
            "funded_output_count": 1,
            "received_msat": "100000000",
            "funded_msat": format!("{}", 100_000_000 + i),
            "wallets": [{"id": "w-merchant-synthetic", "label": "Busy merchant"}],
            "outputs": [],
        }));
    }
}

/// A short filtered list with "Why this matters" open under it.
pub fn why(a: &mut App) {
    filtered(a);
    a.provenance.key_exposure.open.insert("why".into());
}

/// The first address with a public key open (its key, copy button and outputs), with the
/// "Why this matters" section open at the end of the page.
pub fn expanded(a: &mut App) {
    with_rows(a);
    let first = a
        .provenance
        .key_exposure
        .payload
        .as_ref()
        .and_then(|p| p.get("addresses"))
        .and_then(Value::as_array)
        .and_then(|v| v.iter().find(|x| x["public_key"].is_string()).cloned());
    if let Some(x) = first {
        a.provenance.key_exposure.open.insert(super::row_id(&x));
    }
    a.provenance.key_exposure.open.insert("why".into());
}

/// A square of the coin map pressed: the first address whose key a spend revealed, opened in
/// the list and outlined on the map.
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
fn sample() -> Value {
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
    json!({
        "schema_version": 1,
        "options": {"taproot_exposed": true},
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
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sample is shaped like the daemon's report: its counts match its rows, and every row
    /// has the fields the page reads.
    #[test]
    fn the_sample_report_is_consistent() {
        let p = sample();
        for status in ["in_danger", "reused_funded", "reused", "clean"] {
            let rows = p["addresses"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|a| a["status"] == status)
                .count();
            assert_eq!(
                p["summary"][format!("{status}_count")].as_u64(),
                Some(rows as u64),
                "{status}"
            );
        }
        // The coin map's totals match the rows they split.
        for (risk, field) in super::super::Risk::FUNDED {
            let rows: Vec<&Value> = p["addresses"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|a| super::super::risk(a) == risk)
                .collect();
            let total: i128 = rows
                .iter()
                .map(|a| a["funded_msat"].as_str().unwrap().parse::<i128>().unwrap())
                .sum();
            assert_eq!(
                p["summary"][format!("{field}_count")].as_u64(),
                Some(rows.len() as u64)
            );
            assert_eq!(
                p["summary"][format!("{field}_msat")],
                total.to_string(),
                "{field}"
            );
        }
        for a in p["addresses"].as_array().unwrap() {
            assert!(a["script_pubkey"].is_string() && a["outputs"].is_array());
            assert!(super::super::btc(a.get("funded_msat")).is_some());
        }
    }
}
