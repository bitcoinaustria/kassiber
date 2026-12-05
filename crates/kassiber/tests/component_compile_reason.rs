//! A reviewed component the compiler refuses names its rule and amounts on
//! where the owner and the assistant look, through the real binary: an
//! activating component plan and the held rows' evidence. Before, the held
//! rows said only `custody_component_claim_compile`, so neither the owner nor
//! the assistant could tell which rule failed.
//!
//! The shape is a Lightning channel close: the Lightning wallet's CSV row
//! (no txid, fee 0) sends 63,967,000 msat and the on-chain wallet receives
//! 63,608,000 msat nine days later. A component that books the 359,000 msat
//! difference as a plain `fee` leg on the close cannot match the observed fee
//! (0), so it fails to compile. See docs/reference/custody-resolution.md.

use kassiber_store::rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::path::Path;
use std::process::{Command, Stdio};

const SPARROW_TXID: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
const FEE_RULE: &str = "component fee allocation does not match the observed fee";

fn run(root: &Path, args: &[&str]) -> (bool, Value) {
    let output = Command::new(env!("CARGO_BIN_EXE_kassiber"))
        .arg("--data-root")
        .arg(root.join("data"))
        .arg("--machine")
        .args(args)
        .env("KASSIBER_NO_EGRESS", "1")
        .env_remove("KASSIBER_RUST_TEST_FAKE_STORE")
        .env("XDG_DATA_HOME", root.join("xdg-data"))
        .env("XDG_CONFIG_HOME", root.join("xdg-config"))
        .env(
            "KASSIBER_OFFLINE_PREFERENCE_FILE",
            root.join("offline.json"),
        )
        .stdin(Stdio::null())
        .output()
        .expect("the binary runs");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let parsed = serde_json::from_str(&stdout).unwrap_or_else(|_| {
        panic!(
            "{args:?}: {stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        )
    });
    (output.status.success(), parsed)
}

fn cli(root: &Path, args: &[&str]) -> Value {
    let (ok, value) = run(root, args);
    assert!(ok, "{args:?}: {value}");
    value
}

fn version(plan: &Value) -> String {
    match &plan["data"]["input_version"] {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// A book with the channel close and its on-chain receipt.
fn book(root: &Path) {
    cli(root, &["init"]);
    cli(root, &["workspaces", "create", "main"]);
    let profile = cli(
        root,
        &[
            "profiles",
            "create",
            "--workspace",
            "main",
            "--fiat-currency",
            "EUR",
            "--tax-country",
            "generic",
            "--gains-algorithm",
            "FIFO",
            "book",
        ],
    );
    let workspace = profile["data"]["workspace_id"].as_str().unwrap().to_owned();
    let book = profile["data"]["id"].as_str().unwrap().to_owned();
    let db = Connection::open(root.join("data/kassiber.sqlite3")).unwrap();
    for (wallet, label) in [("breez", "Breez"), ("sparrow", "Sparrow")] {
        db.execute(
            "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
             VALUES(?1,?2,?3,?4,'custom','{}','2025-01-01T00:00:00Z')",
            params![wallet, workspace, book, label],
        )
        .unwrap();
    }
    // The Lightning wallet's funding, its CSV-imported close (no txid, no
    // fee) and the on-chain wallet's receipt nine days later.
    for (id, wallet, external, at, direction, amount, kind) in [
        (
            "breez-in",
            "breez",
            Some("breez-receive-1"),
            "2025-06-01T00:00:00Z",
            "inbound",
            70_000_000_i64,
            "buy",
        ),
        (
            "close",
            "breez",
            None,
            "2025-07-06T00:00:00Z",
            "outbound",
            63_967_000,
            "withdrawal",
        ),
        (
            "sparrow-in",
            "sparrow",
            Some(SPARROW_TXID),
            "2025-07-15T00:00:00Z",
            "inbound",
            63_608_000,
            "deposit",
        ),
    ] {
        db.execute(
            "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,confirmed_at,direction,asset,amount,fee,fiat_currency,fiat_rate,fiat_rate_exact,kind,raw_json,created_at)
             VALUES(?1,?2,?3,?4,?5,?1,?6,?6,?7,'BTC',?8,0,'EUR',50000.0,'50000',?9,'{}','2025-01-01T00:00:00Z')",
            params![id, workspace, book, wallet, external, at, direction, amount, kind],
        )
        .unwrap();
    }
}

fn component(root: &Path, fee_notes: Option<&str>) -> String {
    let mut fee = json!({"role": "fee", "transaction": "close", "amount_msat": 359_000});
    if let Some(notes) = fee_notes {
        fee["notes"] = json!(notes);
    }
    let spec = root.join("component.json");
    std::fs::write(
        &spec,
        json!([{"component_type": "manual_bridge", "evidence_kind": "manual_claim",
        "evidence_grade": "reviewed", "notes": "channel close to on-chain",
        "legs": [
            {"role": "source", "transaction": "close", "amount_msat": 63_967_000},
            {"role": "destination", "transaction": format!("{SPARROW_TXID}:Sparrow"),
                "amount_msat": 63_608_000},
            fee
        ]}])
        .to_string(),
    )
    .unwrap();
    spec.to_str().unwrap().to_owned()
}

fn assert_fee_failure(failure: &Value, context: &Value) {
    assert_eq!(failure["message"], FEE_RULE, "{context}");
    assert_eq!(
        failure["code"], "custody_component_claim_compile",
        "{context}"
    );
    assert_eq!(failure["transaction_id"], "close", "{context}");
    assert_eq!(failure["claimed_fee_msat"], 359_000, "{context}");
    assert_eq!(failure["observed_fee_msat"], 0, "{context}");
    assert!(failure["component_id"].is_string(), "{context}");
    // The allowlist: nothing the compiler adds later reaches readers unseen.
    let keys: Vec<_> = failure.as_object().unwrap().keys().cloned().collect();
    for key in &keys {
        assert!(
            [
                "message",
                "code",
                "component_id",
                "transaction_id",
                "claimed_fee_msat",
                "observed_fee_msat"
            ]
            .contains(&key.as_str()),
            "unexpected key {key}: {context}"
        );
    }
}

#[test]
fn an_unmatched_fee_leg_names_the_rule_and_amounts_on_the_plan_and_held_rows() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    book(&root);
    let spec = component(&root, None);

    // The plan already says the component would not compile.
    let plan = cli(
        &root,
        &[
            "transfers",
            "components",
            "plan",
            "--action",
            "create",
            "--file",
            &spec,
        ],
    );
    let failures = plan["data"]["compile_failures"]
        .as_array()
        .unwrap_or_else(|| {
            panic!("the plan names the compile failure: {plan}");
        });
    assert_eq!(failures.len(), 1, "{plan}");
    assert_fee_failure(&failures[0], &plan);
    let component_id = failures[0]["component_id"].as_str().unwrap().to_owned();

    let applied = cli(
        &root,
        &[
            "transfers",
            "components",
            "apply",
            "--action",
            "create",
            "--file",
            &spec,
            "--expected-input-version",
            &version(&plan),
        ],
    );
    assert_eq!(
        applied["data"]["components"][0]["id"], component_id,
        "{applied}"
    );
    cli(&root, &["journals", "process"]);

    // Both held rows say why.
    let listed = cli(&root, &["journals", "quarantined"]);
    for id in ["close", "sparrow-in"] {
        let held = listed["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["transaction_id"] == id)
            .unwrap_or_else(|| panic!("{id} is held: {listed}"));
        assert_eq!(held["reason"], "custody_quantity_unresolved", "{held}");
        assert_eq!(
            held["evidence"]["blocker_code"], "custody_component_claim_compile",
            "{held}"
        );
        assert_fee_failure(&held["evidence"]["compile_failure"], held);
        assert_eq!(
            held["evidence"]["compile_failure"]["component_id"], component_id,
            "{held}"
        );
    }
}

#[test]
fn a_residual_network_fee_leg_plans_without_a_compile_failure() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    book(&root);
    let spec = component(&root, Some("reviewed_residual:network_fee"));
    let plan = cli(
        &root,
        &[
            "transfers",
            "components",
            "plan",
            "--action",
            "create",
            "--file",
            &spec,
        ],
    );
    assert!(plan["data"].get("compile_failures").is_none(), "{plan}");
    // A draft is not compiled, so it is not checked either.
    let draft = cli(
        &root,
        &[
            "transfers",
            "components",
            "plan",
            "--action",
            "create",
            "--draft",
            "--file",
            &component(&root, None),
        ],
    );
    assert!(draft["data"].get("compile_failures").is_none(), "{draft}");
}
