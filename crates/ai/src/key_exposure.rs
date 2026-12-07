//! `ui_reports_key_exposure`: the assistant's view of the key-exposure report
//! (docs/reference/key-exposure.md#assistant-and-mcp). The report itself names
//! addresses, scripts, outpoints and public keys so the owner can act on them;
//! the assistant gets the summary, the coverage and per-wallet counts and
//! amounts instead. Fields are kept by name, so a field the report gains later
//! stays out until it is added here.
use std::collections::BTreeMap;

use kassiber_envelope::{dict, get, py_str, s};
use kassiber_pyjson::{Key, Value};

use crate::projections::only;

/// The summary fields the assistant sees: counts, msat totals and the script
/// type histogram. No field of the summary names an address.
const SUMMARY_FIELDS: [&str; 17] = [
    "state",
    "address_count",
    "in_danger_count",
    "reused_funded_count",
    "reused_count",
    "clean_count",
    "exposed_key_count",
    "funded_msat",
    "in_danger_msat",
    "reused_funded_msat",
    "in_danger_spent_count",
    "in_danger_spent_msat",
    "in_danger_on_receive_count",
    "in_danger_on_receive_msat",
    "clean_funded_count",
    "clean_funded_msat",
    "script_type_counts",
];

/// The coverage fields: counts and flags only.
const COVERAGE_FIELDS: [&str; 15] = [
    "local_only",
    "egress",
    "transactions",
    "transactions_with_graph",
    "transactions_without_graph",
    "transactions_without_ownership",
    "transactions_retracted",
    "transactions_other_chain",
    "transactions_custodial",
    "transactions_unreadable",
    "inventory_outputs",
    "inventory_unreadable",
    "transactions_replaced",
    "amount_conflicts",
    "complete",
];

/// The statuses an address can have, in the report's order of severity.
const STATUSES: [&str; 4] = ["in_danger", "reused_funded", "reused", "clean"];

/// One wallet's aggregate over the addresses it watches.
#[derive(Default)]
struct Tally {
    label: Option<Value>,
    addresses: i64,
    statuses: BTreeMap<&'static str, i64>,
    script_types: BTreeMap<String, i64>,
    exposed_keys: i64,
    funded: Option<i128>,
    in_danger: Option<i128>,
    reused_funded: Option<i128>,
}

/// Adds an msat string to a running total; an unknown amount (`null`) makes
/// the total unknown, as in the report.
fn add(total: Option<i128>, amount: Option<&Value>) -> Option<i128> {
    let amount = match amount {
        Some(value @ (Value::Str(_) | Value::Int(_))) => py_str(value).parse::<i128>().ok(),
        _ => None,
    };
    Some(total? + amount?)
}

fn msat(total: Option<i128>) -> Value {
    total.map_or(Value::Null, |value| s(value.to_string().as_str()))
}

fn count(value: i64) -> Value {
    Value::from(value)
}

/// The report reduced to what the assistant may see: `options`, `scope`
/// (wallet id and label), `summary`, `coverage`, and per wallet the address
/// counts by status and script type, exposed keys and funded msat. An address
/// two wallets watch counts for both (the page's coin map draws it once, under its first wallet).
pub fn key_exposure_for_ai(payload: &Value) -> Value {
    let mut wallets: BTreeMap<String, Tally> = BTreeMap::new();
    if let Some(Value::List(addresses)) = get(payload, "addresses") {
        for address in addresses {
            let status = get(address, "status").map(py_str).unwrap_or_default();
            let Some(status) = STATUSES.iter().find(|known| **known == status) else {
                continue;
            };
            let kind = get(address, "script_type").map(py_str).unwrap_or_default();
            let exposed = get(address, "exposure").map(py_str).as_deref() != Some("hidden");
            let funded = get(address, "funded_msat");
            let Some(Value::List(owners)) = get(address, "wallets") else {
                continue;
            };
            for owner in owners {
                let id = get(owner, "id").map(py_str).unwrap_or_default();
                let tally = wallets.entry(id).or_insert_with(|| Tally {
                    funded: Some(0),
                    in_danger: Some(0),
                    reused_funded: Some(0),
                    ..Tally::default()
                });
                tally.label = get(owner, "label").cloned();
                tally.addresses += 1;
                *tally.statuses.entry(status).or_default() += 1;
                *tally.script_types.entry(kind.clone()).or_default() += 1;
                tally.exposed_keys += i64::from(exposed);
                tally.funded = add(tally.funded, funded);
                match *status {
                    "in_danger" => tally.in_danger = add(tally.in_danger, funded),
                    "reused_funded" => tally.reused_funded = add(tally.reused_funded, funded),
                    _ => {}
                }
            }
        }
    }
    let wallets = wallets
        .into_iter()
        .map(|(id, tally)| {
            let status = |name: &str| count(tally.statuses.get(name).copied().unwrap_or(0));
            dict([
                ("id", s(id.as_str())),
                ("label", tally.label.clone().unwrap_or(Value::Null)),
                ("address_count", count(tally.addresses)),
                ("in_danger_count", status("in_danger")),
                ("reused_funded_count", status("reused_funded")),
                ("reused_count", status("reused")),
                ("clean_count", status("clean")),
                ("exposed_key_count", count(tally.exposed_keys)),
                ("funded_msat", msat(tally.funded)),
                ("in_danger_msat", msat(tally.in_danger)),
                ("reused_funded_msat", msat(tally.reused_funded)),
                (
                    "script_type_counts",
                    Value::Dict(
                        tally
                            .script_types
                            .iter()
                            .map(|(kind, n)| (Key::from(kind.as_str()), count(*n)))
                            .collect(),
                    ),
                ),
            ])
        })
        .collect();
    let scope_wallet = get(payload, "scope")
        .and_then(|scope| get(scope, "wallet"))
        .map_or(Value::Null, |wallet| match wallet {
            Value::Dict(_) => only(wallet, &["id", "label"]),
            _ => Value::Null,
        });
    let field = |key: &str| get(payload, key).cloned().unwrap_or(Value::Null);
    dict([
        ("schema_version", field("schema_version")),
        ("options", only(&field("options"), &["taproot_exposed"])),
        ("scope", dict([("wallet", scope_wallet)])),
        ("summary", only(&field("summary"), &SUMMARY_FIELDS)),
        ("coverage", only(&field("coverage"), &COVERAGE_FIELDS)),
        ("wallets", Value::List(wallets)),
        (
            "omitted",
            s("Addresses, scripts, outpoints, transaction ids and public keys stay on the Key Exposure page."),
        ),
    ])
}
