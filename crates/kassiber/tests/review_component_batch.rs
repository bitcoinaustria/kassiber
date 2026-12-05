//! The assistant's `ui.review.plan` batch that supersedes a custody
//! component and recreates it, through the real binary and the daemon's
//! AI executor (`test.ai_tool`). The AI tool schema requires an `id` on
//! every leg, so a model copying the old component reuses its leg ids. Leg
//! ids are book-wide keys that a superseded revision keeps; reusing one
//! used to reach the insert, fail there as an uncoded `internal_error`, and
//! reach the model as a bare `tool_error`. It is now refused while planning
//! with a coded `conflict` and a hint, and fresh ids plan the same batch.

#![cfg(feature = "test-harness")]

use kassiber_store::rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn command(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kassiber"));
    command
        .arg("--data-root")
        .arg(root.join("data"))
        .arg("--machine")
        .env("HOME", root)
        .env("KASSIBER_NO_EGRESS", "1")
        .env_remove("KASSIBER_RUST_TEST_FAKE_STORE")
        .env("XDG_DATA_HOME", root.join("xdg-data"))
        .env("XDG_CONFIG_HOME", root.join("xdg-config"))
        .env(
            "KASSIBER_OFFLINE_PREFERENCE_FILE",
            root.join("offline.json"),
        );
    command
}

fn cli(root: &Path, args: &[&str]) -> Value {
    let output = command(root)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("the binary runs");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{args:?}: {stdout}{stderr}");
    if stdout.trim().is_empty() {
        return Value::Null;
    }
    serde_json::from_str(&stdout).unwrap()
}

/// The Breez channel close (a CSV row: no txid, no fee) and the Sparrow
/// receipt nine days later, 0.00000359 BTC short.
const CLOSE_MSAT: i64 = 63_967_000;
const RECEIVED_MSAT: i64 = 63_608_000;
const FEE_MSAT: i64 = CLOSE_MSAT - RECEIVED_MSAT;

struct Book {
    _dir: tempfile::TempDir,
    root: PathBuf,
    workspace: String,
    profile: String,
    /// The active component the batch supersedes.
    component: String,
}

/// A component's legs named `ids`; the fee is a reviewed residual, on the
/// Breez wallet or `anchored` to the close row.
fn component(ids: [&str; 3], anchored: bool) -> Value {
    let fee = if anchored {
        json!({"id": ids[2], "role": "fee", "transaction": "breez-close",
            "amount_msat": FEE_MSAT, "notes": "reviewed_residual:network_fee"})
    } else {
        json!({"id": ids[2], "role": "fee", "wallet": "Breez",
            "occurred_at": "2025-07-06T10:00:00Z", "amount_msat": FEE_MSAT,
            "notes": "reviewed_residual:network_fee"})
    };
    json!({"component_type": "manual_bridge", "evidence_kind": "manual_migration_review",
    "evidence_grade": "reviewed", "notes": "Breez channel close to Sparrow",
    "legs": [
        {"id": ids[0], "role": "source", "transaction": "breez-close", "amount_msat": CLOSE_MSAT},
        {"id": ids[1], "role": "destination", "transaction": "sparrow-in", "amount_msat": RECEIVED_MSAT},
        fee,
    ]})
}

fn create(component: Value) -> Value {
    json!({"type": "custody_component",
        "request": {"action": "create", "activate": true, "components": [component]}})
}

impl Book {
    /// An Austrian EUR book with the close, the receipt and an active
    /// manual bridge between them whose legs are `source`, `destination`
    /// and `fee`.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        cli(&root, &["init"]);
        cli(&root, &["workspaces", "create", "main"]);
        let profile = cli(
            &root,
            &[
                "profiles",
                "create",
                "--workspace",
                "main",
                "--fiat-currency",
                "EUR",
                "--tax-country",
                "at",
                "book",
            ],
        );
        let breez = cli(
            &root,
            &["wallets", "create", "--label", "Breez", "--kind", "phoenix"],
        );
        let sparrow = cli(
            &root,
            &[
                "wallets", "create", "--label", "Sparrow", "--kind", "custom",
            ],
        );
        let workspace = profile["data"]["workspace_id"].as_str().unwrap().to_owned();
        let profile = profile["data"]["id"].as_str().unwrap().to_owned();
        let db = Connection::open(root.join("data/kassiber.sqlite3")).unwrap();
        for (id, wallet, external, at, direction, amount, kind) in [
            (
                "breez-buy",
                &breez,
                Some("breez-buy"),
                "2025-01-01T00:00:00Z",
                "inbound",
                70_000_000,
                "buy",
            ),
            (
                "breez-close",
                &breez,
                None,
                "2025-07-06T10:00:00Z",
                "outbound",
                CLOSE_MSAT,
                "withdrawal",
            ),
            (
                "sparrow-in",
                &sparrow,
                Some("a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90"),
                "2025-07-15T10:00:00Z",
                "inbound",
                RECEIVED_MSAT,
                "deposit",
            ),
        ] {
            db.execute(
                "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,confirmed_at,direction,asset,amount,fee,fiat_currency,fiat_rate,fiat_rate_exact,kind,raw_json,created_at)
                 VALUES(?1,?2,?3,?4,?5,?1,?6,?6,?7,'BTC',?8,0,'EUR',100000.0,'100000',?9,'{}','2025-01-01T00:00:00Z')",
                params![id, workspace, profile, wallet["data"]["id"].as_str().unwrap(), external, at, direction, amount, kind],
            )
            .unwrap();
        }
        let mut book = Self {
            _dir: dir,
            root,
            workspace,
            profile,
            component: String::new(),
        };
        let operations = book.root.join("old.json");
        std::fs::write(
            &operations,
            json!([create(component(["source", "destination", "fee"], false))]).to_string(),
        )
        .unwrap();
        let artifact = book.root.join("old-plan.json");
        cli(
            &book.root,
            &[
                "--output",
                artifact.to_str().unwrap(),
                "review",
                "plan",
                "--operations-file",
                operations.to_str().unwrap(),
                "--expected-input-version",
                &book.input_version().to_string(),
            ],
        );
        cli(
            &book.root,
            &[
                "review",
                "apply",
                "--artifact-file",
                artifact.to_str().unwrap(),
                "--idempotency-key",
                "old",
            ],
        );
        book.component = book
            .db()
            .query_row(
                "SELECT id FROM custody_components WHERE state='active'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        book
    }

    fn db(&self) -> Connection {
        Connection::open(self.root.join("data/kassiber.sqlite3")).unwrap()
    }

    fn input_version(&self) -> i64 {
        self.db()
            .query_row("SELECT journal_input_version FROM profiles", [], |row| {
                row.get(0)
            })
            .unwrap()
    }

    /// Variant E: supersede the active component and create `replacement`
    /// in one `ui.review.plan`, as a full-access assistant calls it. The
    /// model-visible tool result.
    fn plan_variant_e(&self, replacement: Value) -> Value {
        self.plan(json!([
            {"type": "custody_component", "request": {"action": "supersede",
                "component_id": self.component, "reason": "Replace with the corrected bridge"}},
            create(replacement),
        ]))
    }

    /// `operations` through `ui.review.plan`, as a full-access assistant
    /// calls it. The model-visible tool result.
    fn plan(&self, operations: Value) -> Value {
        let state = json!({"provider_kind": "local", "provider_on_device": true,
            "scope_workspace_id": self.workspace, "scope_profile_id": self.profile,
            "consented_call_ids": ["call_plan"]});
        let request = json!({"request_id": "plan", "kind": "test.ai_tool", "args": {
            "name": "ui_review_plan", "call_id": "call_plan", "state": state,
            "arguments": {"operations": operations,
                "expected_input_version": self.input_version()}}});
        let mut child = command(&self.root)
            .arg("daemon")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the daemon starts");
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        assert!(line.contains("\"daemon.ready\""), "{line}");
        writeln!(stdin, "{request}").unwrap();
        line.clear();
        stdout.read_line(&mut line).unwrap();
        writeln!(
            stdin,
            "{}",
            json!({"request_id": "stop", "kind": "daemon.shutdown"})
        )
        .unwrap();
        drop(stdin);
        child.wait().unwrap();
        let record: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(record["kind"], "test.ai_tool", "{record}");
        serde_json::from_str(record["data"]["output"].as_str().unwrap()).unwrap()
    }
}

fn assert_coded_leg_conflict(result: &Value) {
    assert_eq!(result["ok"], false, "{result}");
    assert_ne!(result["reason"], "tool_error", "{result}");
    assert_eq!(result["reason"], "conflict", "{result}");
    assert_eq!(
        result["message"], "Custody component leg id 'source' is already used",
        "{result}"
    );
    assert!(
        result["hint"]
            .as_str()
            .is_some_and(|hint| hint.contains("fresh leg ids")),
        "{result}"
    );
}

#[test]
fn superseding_and_recreating_with_the_old_leg_ids_refuses_coded() {
    let book = Book::new();
    let before = book.input_version();
    // Unanchored fee leg on the Breez wallet.
    assert_coded_leg_conflict(
        &book.plan_variant_e(component(["source", "destination", "fee"], false)),
    );
    // Fee leg anchored to the close row.
    assert_coded_leg_conflict(
        &book.plan_variant_e(component(["source", "destination", "fee"], true)),
    );
    // A plan writes nothing.
    assert_eq!(book.input_version(), before);
}

#[test]
fn superseding_and_recreating_with_fresh_leg_ids_plans() {
    let book = Book::new();
    for anchored in [false, true] {
        let result = book.plan_variant_e(component(["close", "receipt", "close-fee"], anchored));
        assert_eq!(result["ok"], true, "anchored={anchored}: {result}");
        let operations = &result["envelope"]["data"]["operations"];
        assert_eq!(operations.as_array().map(Vec::len), Some(2), "{result}");
    }
}

/// The bug class: whatever uncoded failure a review operation meets (here a
/// refusing trigger stands in for a constraint the plan's checks did not
/// anticipate) reaches the assistant coded, with a hint, never as a bare
/// `tool_error`, and the CLI coded the same way.
#[test]
fn an_unanticipated_review_failure_reaches_the_assistant_coded() {
    let book = Book::new();
    book.db()
        .execute_batch("UPDATE transactions SET fee='none' WHERE id='breez-close'")
        .unwrap();
    let result = book.plan(json!([{"type": "custody_component", "request": {
        "action": "revise", "component_id": book.component, "activate": true,
        "reason": "Corrected bridge",
        "spec": component(["close", "receipt", "close-fee"], true)}}]));
    assert_eq!(result["ok"], false, "{result}");
    assert_eq!(result["reason"], "review_operation_failed", "{result}");
    assert!(
        result["hint"]
            .as_str()
            .is_some_and(|hint| hint.contains("Plan each operation on its own")),
        "{result}"
    );

    let operations = book.root.join("refused.json");
    std::fs::write(
        &operations,
        json!([create(component(["close", "receipt", "close-fee"], true))]).to_string(),
    )
    .unwrap();
    let output = command(&book.root)
        .args([
            "review",
            "plan",
            "--operations-file",
            operations.to_str().unwrap(),
            "--expected-input-version",
            &book.input_version().to_string(),
        ])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(!output.status.success(), "{envelope}");
    assert_eq!(
        envelope["error"]["code"], "review_operation_failed",
        "{envelope}"
    );
}
