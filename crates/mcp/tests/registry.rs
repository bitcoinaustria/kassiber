//! The MCP grant registry against Python's (`tests/data/registry.json`,
//! `scripts/gen_registry.py`): every exposed tool's classification, the
//! listing and definitions at each grant and access mode, the refusals, the
//! instructions per grant, `call_capability` and client names.

use kassiber_envelope::{dict, get, s};
use kassiber_mcp::tools::{available_tools, mcp_tools, refusal_for, tool_definitions};
use kassiber_pyjson::{Key, Value};

/// The vectors without the Lightning result: it asked the node when they were
/// recorded and reads the synced book now, so every grant may call it
/// (docs/reference/lightning-opsec.md#the-lightning-result). `RUST_ONLY`
/// pins what it is today.
fn vectors() -> Value {
    fn drop(value: &mut Value) {
        const TOOL: &str = "reports_lightning_profitability";
        let named = |v: &Value| *v == s(TOOL) || get(v, "name") == Some(&s(TOOL));
        match value {
            Value::List(rows) => {
                rows.retain(|row| !named(row));
                rows.iter_mut().for_each(drop);
            }
            Value::Dict(fields) => {
                fields.retain(|(key, _)| {
                    !matches!(key, Key::Str(k) if k.as_str().is_some_and(|k| k.starts_with(TOOL)))
                });
                fields.iter_mut().for_each(|(_, value)| drop(value));
            }
            _ => {}
        }
    }
    let mut vectors = kassiber_pytext::loads(include_str!("data/registry.json")).unwrap();
    drop(&mut vectors);
    vectors
}

fn field<'a>(value: &'a Value, key: &str) -> &'a Value {
    get(value, key).unwrap_or_else(|| panic!("missing {key}"))
}

fn list(value: &Value) -> &[Value] {
    match value {
        Value::List(items) => items,
        other => panic!("{other:?}"),
    }
}

/// Rust-only tools (docs/reference/desktop.md#sources-live-sync-and-file-snapshots):
/// Python's registry lacks them, so they are compared to their own
/// classification here and left out of the Python comparison.
const RUST_ONLY: [(&str, &str); 11] = [
    ("ui.reports.plan_sale", "operator"),
    ("ui.profiles.settings", "read"),
    ("ui.sources.coverage", "read"),
    ("ui.sources.attest_coverage", "accounting_decisions"),
    ("ui.reports.wealth_preview", "operator"),
    ("ui.diagnostics.recent_failures", "read"),
    ("ui.journals.quarantine_explain", "read"),
    ("ui.wallets.balance_trace", "read"),
    ("ui.sources.groups", "read"),
    ("ui.reports.key_exposure", "read"),
    ("ui.reports.lightning_profitability", "read"),
];

/// The reproducibility check, also Rust only (`docs/reference/rust-shell.md#rust-only-commands`),
/// is checked on its own in `the_journal_check_is_a_read_for_every_grant`.
const JOURNAL_CHECK: &str = "ui.journals.verify";

/// Network questions for one backend (docs/reference/backends.md#asking-a-backend),
/// also Rust only: it contacts the backend, so only from the operator grant.
const BACKEND_QUERY: &str = "ui.backends.query";

#[test]
fn transaction_confirmations_use_the_existing_local_operator_export() {
    let definitions = tool_definitions("operator", "full");
    let export = definitions
        .iter()
        .find(|d| get(d, "name") == Some(&s("reports_export")))
        .unwrap();
    let fields = field(field(export, "inputSchema"), "properties");
    assert_eq!(
        field(field(fields, "wallets"), "minItems"),
        &Value::Int(1.into())
    );
    for (key, option) in [
        ("report", "transaction_confirmation"),
        ("language", "de-CH"),
        ("amounts", "eur"),
    ] {
        assert!(list(field(field(fields, key), "enum")).contains(&s(option)));
    }
    assert!(get(fields, "file").is_none());
    assert!(tool_definitions("read", "full")
        .iter()
        .all(|d| get(d, "name") != Some(&s("reports_export"))));
}

#[test]
fn the_backend_question_tool_egresses_from_the_operator_grant() {
    let tool = mcp_tools()
        .iter()
        .find(|tool| tool.entry.name == BACKEND_QUERY)
        .expect("backends_query exposed");
    assert_eq!(tool.name, "backends_query");
    assert_eq!(tool.required.as_str(), "operator");
    assert!(tool.egress && !tool.destructive && tool.idempotent);
}

fn rust_only(entry: &str) -> bool {
    entry == JOURNAL_CHECK
        || entry == BACKEND_QUERY
        || entry.starts_with("ui.wallets.groups.")
        || entry == "ui.wallets.checkpoints.check"
        || entry == "ui.rates.history.fetch"
        || entry == "ui.wallets.spend_cost"
        || kassiber_ai::consent::private_wallet_read(entry)
        || RUST_ONLY.iter().any(|(name, _)| *name == entry)
        || CHECKPOINT_TOOLS.iter().any(|(name, ..)| *name == entry)
        || source_funds_evidence_tool(entry)
}

fn rust_only_names() -> Vec<String> {
    mcp_tools()
        .iter()
        .filter(|tool| rust_only(tool.entry.name.as_str()))
        .map(|tool| tool.name.clone())
        .collect()
}

#[test]
fn rust_only_tools_are_exposed_at_their_grant() {
    for (name, grant, destructive) in [
        ("list", "read", false),
        ("activity", "read", false),
        ("options", "read", false),
        ("save", "operator", true),
        ("dissolve", "operator", true),
    ] {
        let tool = mcp_tools()
            .iter()
            .find(|t| t.name == format!("wallets_groups_{name}"))
            .unwrap();
        assert_eq!(tool.required.as_str(), grant);
        assert!(!tool.egress);
        assert_eq!(tool.destructive, destructive);
        if matches!(name, "options" | "save") {
            let defs = tool_definitions("operator", "full");
            let definition = defs
                .iter()
                .find(|d| field(d, "name") == &s(tool.name.as_str()))
                .unwrap();
            assert_eq!(
                field(field(definition, "annotations"), "destructiveHint"),
                &Value::Bool(destructive)
            );
            let Value::Str(description) = field(definition, "description") else {
                panic!("missing description")
            };
            let description = description.as_str().unwrap();
            assert!(description.contains("only the user can enable groups"));
            assert!(description.contains("activates_group_schema"));
            assert!(description.contains("any book in this project database"));
            assert!(description.contains("older Rust builds"));
        }
        assert_eq!(
            refusal_for(tool, "read", "restricted").is_some(),
            grant != "read"
        );
    }
    for (entry, required) in RUST_ONLY {
        let tool = mcp_tools()
            .iter()
            .find(|tool| tool.entry.name == entry)
            .unwrap_or_else(|| panic!("{entry} not exposed"));
        assert_eq!(tool.required.as_str(), required, "{entry}");
        assert!(
            !tool.egress && !tool.destructive && tool.idempotent,
            "{entry}"
        );
    }
}

/// The balance checkpoint tools (docs/reference/balance-checkpoints.md), Rust
/// only: `(entry, grant, destructive, idempotent)`. The read is listed at every
/// grant, the consented writes from operator up.
const CHECKPOINT_TOOLS: [(&str, &str, bool, bool); 3] = [
    ("ui.wallets.checkpoints.list", "read", false, true),
    ("ui.wallets.checkpoints.add", "operator", false, false),
    ("ui.wallets.checkpoints.remove", "operator", true, true),
];

/// Prices come from Kraken, so an agent needs the operator grant for them.
#[test]
fn the_price_download_egresses_from_the_operator_grant() {
    let tool = mcp_tools()
        .iter()
        .find(|tool| tool.entry.name == "ui.rates.history.fetch")
        .expect("rates_history_fetch exposed");
    assert_eq!(tool.required.as_str(), "operator");
    assert!(tool.egress && !tool.destructive && !tool.idempotent);
}

/// The holdings check asks a backend, so it is an egressing operator tool.
#[test]
fn the_holdings_check_egresses_from_the_operator_grant() {
    let tool = mcp_tools()
        .iter()
        .find(|tool| tool.entry.name == "ui.wallets.checkpoints.check")
        .expect("wallets_checkpoints_check exposed");
    assert_eq!(tool.required.as_str(), "operator");
    assert!(tool.egress && !tool.destructive);
}

#[test]
fn balance_checkpoint_tools_are_exposed_at_their_grant() {
    for (entry, required, destructive, idempotent) in CHECKPOINT_TOOLS {
        let tool = mcp_tools()
            .iter()
            .find(|tool| tool.entry.name == entry)
            .unwrap_or_else(|| panic!("{entry} not exposed"));
        assert_eq!(tool.required.as_str(), required, "{entry}");
        assert!(!tool.egress, "{entry}");
        assert_eq!(
            (tool.destructive, tool.idempotent),
            (destructive, idempotent),
            "{entry}"
        );
    }
}

const GRANTS: [&str; 3] = ["read", "operator", "accounting_decisions"];
const ACCESS: [&str; 2] = ["full", "restricted"];

#[test]
fn every_tool_is_classified_as_python_classifies_it() {
    let vectors = vectors();
    let have: Vec<Value> = mcp_tools()
        .iter()
        .filter(|tool| !rust_only(tool.entry.name.as_str()))
        .map(|tool| {
            dict([
                ("name", s(tool.name.as_str())),
                ("entry", s(tool.entry.name.as_str())),
                ("required", s(tool.required.as_str())),
                (
                    "egress",
                    // Rust only: the wallets' servers, for a Kassiber Proof.
                    Value::Bool(tool.egress && tool.entry.name != "ui.source_funds.export"),
                ),
                ("full_access_only", Value::Bool(tool.full_access_only)),
                ("destructive", Value::Bool(tool.destructive)),
                ("idempotent", Value::Bool(tool.idempotent)),
            ])
        })
        .collect();
    assert_eq!(have, list(field(&vectors, "tools")));
}

/// The Rust-only owner-attested network-fee residual
/// (docs/reference/custody-components.md#a-channel-close-to-your-own-wallet)
/// leaves the Python definitions as they were: a `residual` property on
/// `transfers_pair`, `transfers_update` and `review_plan`'s operations, the
/// `classify_pair_residual` and `channel_close` operations (with its
/// `close_fee_msat`) and the `network_fee` classification. The Rust-only
/// shared transaction questions, answer summaries and graded source-funds
/// recipes are also compared separately from the frozen definitions.
fn frozen_residuals(definition: &mut Value) {
    fn at<'a>(value: &'a mut Value, key: &str) -> Option<&'a mut Value> {
        match value {
            Value::Dict(fields) => fields
                .iter_mut()
                .find(|(k, _)| *k == Key::from(key))
                .map(|(_, v)| v),
            _ => None,
        }
    }
    fn drop_choice(properties: &mut Value, key: &str, choice: &str) {
        if let Some(Value::List(choices)) = at(properties, key).and_then(|p| at(p, "enum")) {
            choices.retain(|v| *v != s(choice));
        }
    }
    let name = match get(definition, "name") {
        Some(Value::Str(name)) => name.as_str().unwrap_or_default().to_owned(),
        _ => return,
    };
    if name == "imports_list" {
        // Whole-import history and its cursor were added after Python froze.
        let Some(Value::Str(description)) = at(definition, "description") else {
            panic!("missing import list description");
        };
        let original = description.as_str().unwrap().strip_suffix(
            " Use history without wallet for whole imports and reversals. Pass the last whole import ID as before for older entries.",
        ).unwrap();
        *description = original.into();
    }
    if name == "read_skill_reference" {
        // The new guide must be discoverable even in tools-only clients.
        let Some(Value::Str(description)) = at(definition, "description") else {
            panic!("missing reference description");
        };
        assert!(description
            .as_str()
            .unwrap()
            .contains("extension-authoring"));
        *description = "Read one compact Kassiber skill reference by allowlisted name when more workflow detail is needed.".into();
    }
    // Customer payments and refunds are newer than the frozen schema
    // (docs/reference/tax.md#customer-payments-and-refunds).
    let newer: &[(&str, &str)] = match name.as_str() {
        "transactions_metadata_update" => &[
            // The shared tool description now covers Auto as well as manual consent.
            ("Update transaction metadata under the active permission mode.", "Update reviewed transaction metadata after explicit consent."),
            ("(customer_payment, income,", "(income,"),
            ("inbound; refund, sell,", "inbound; sell,"),
            (" `customer_payment` is a sale by the owner's business and `refund` pays such a customer back; `refund_of` names the payment a refund pays back, null forgets it.", ""),
        ],
        "transactions_commercial_context" => &[(
            ", with the payments a refund pays back. For an outgoing payment `refund_query` also lists incoming payments it may pay back, the likeliest eight first; an empty text searches all.",
            ".",
        )],
        _ => &[],
    };
    for (now, then) in newer {
        let Some(Value::Str(text)) = at(definition, "description") else {
            panic!("a description");
        };
        let shown = text.as_str().unwrap();
        assert!(shown.contains(now), "{shown}");
        *text = shown.replace(now, then).as_str().into();
    }
    if !newer.is_empty() {
        let properties = at(definition, "inputSchema").and_then(|s| at(s, "properties"));
        let Some(Value::Dict(properties)) = properties else {
            panic!("properties")
        };
        properties.retain(|(k, _)| {
            ["refund_of", "refund_query"]
                .iter()
                .all(|new| *k != Key::from(*new))
        });
    }
    if matches!(name.as_str(), "loans_mark" | "loans_list") {
        let description = at(definition, "description").unwrap();
        assert!(
            matches!(description, Value::Str(text) if text.as_str().unwrap().contains("interest_msat"))
        );
        *description = if name == "loans_mark" {
            s("Mark one transaction as collateral posted/returned or loan principal received/repaid after explicit consent. Direction guards apply and journals become stale.")
        } else {
            s("Read reviewed Bitcoin-backed-loan collateral/principal marks and heuristic open-lock hints. Open locks are reconcile signals, never proof of liquidation.")
        };
    }
    if name == "connections_node_snapshot" {
        // The snapshot no longer states what the node earned: the result
        // does, from the book (docs/reference/lightning-opsec.md).
        let restore = |now: &str, then: &str, value: &mut Value| {
            let Value::Str(text) = value else {
                panic!("a description");
            };
            let text_now = text.as_str().unwrap();
            assert!(text_now.contains(now), "{text_now}");
            *value = s(text_now.replace(now, then));
        };
        restore(
            ", and fee policies. What the node earned is in ui.reports.lightning_profitability, without contacting it.",
            ", fee policies, and routing window summary.",
            at(definition, "description").unwrap(),
        );
        let window = at(definition, "inputSchema")
            .and_then(|schema| at(schema, "properties"))
            .and_then(|properties| at(properties, "window_days"))
            .and_then(|window| at(window, "description"))
            .unwrap();
        restore("Forwards window", "Routing/forwards window", window);
    }
    if name == "source_funds_cases_save" {
        let required = at(definition, "inputSchema")
            .and_then(|schema| at(schema, "required"))
            .unwrap();
        assert_eq!(
            *required,
            Value::List(vec![
                s("target_transaction"),
                s("expected_review_fingerprint")
            ])
        );
        *required = Value::List(vec![s("target_transaction")]);
    }
    if name == "transactions_extremes" {
        let description = at(definition, "description").unwrap();
        assert!(
            matches!(description,Value::Str(t) if t.as_str().unwrap().contains("exact unsigned principal"))
        );
        *description=s("Read exact largest and smallest transactions by amount for the active profile, with sorting applied before the limit.");
    }
    if name == "transactions_search" {
        let description = at(definition, "description").unwrap();
        assert!(
            matches!(description,Value::Str(t) if t.as_str().unwrap().contains("view=summary") && t.as_str().unwrap().contains("omitted query_field"))
        );
        *description=s("Search transactions by id, txid, wallet, note, description, counterparty, kind, or tag with safe bounded filters.");
    }
    if name == "transactions_list" {
        let description = at(definition, "description").unwrap();
        assert!(
            matches!(description, Value::Str(text) if text.as_str().unwrap().contains("UTC period"))
        );
        *description = s("Read a bounded list of recent transactions for the active profile.");
    }
    if name == "transfers_list" {
        let Some(Value::Str(description)) = at(definition, "description") else {
            panic!("missing transfers description");
        };
        *description = description.as_str().unwrap()
            .strip_suffix(" For purchases, sales and swaps compared with market prices and fees, set economics=true.")
            .expect("opt-in economics read").into();
    }
    if name == "reports_export" {
        // Check the newer annual bundle and the scope of workbook
        // verification before comparing the rest of the frozen schema.
        let description = at(definition, "description").unwrap();
        assert!(matches!(description, Value::Str(v) if v.as_str().unwrap().contains("format=all")));
        *description = s("Export a deterministic report or advisor handoff artifact after explicit consent. The AI receives only artifact metadata, never the managed local path.");
        let props = at(definition, "inputSchema")
            .and_then(|v| at(v, "properties"))
            .unwrap();
        for (key, guidance) in [
            ("format", "annual"),
            ("year", "Required for annual"),
            ("verify", "ALL wallets"),
        ] {
            let prop = at(props, key).unwrap();
            assert!(
                matches!(get(prop, "description"), Some(Value::Str(v)) if v.as_str().unwrap().contains(guidance)),
                "{key}"
            );
            if let Value::Dict(fields) = prop {
                fields.retain(|(field, _)| *field != Key::from("description"));
            }
        }
        let formats = at(props, "format").and_then(|v| at(v, "enum")).unwrap();
        assert!(matches!(formats, Value::List(items) if items.contains(&s("all"))));
        drop_choice(props, "format", "all");
        assert!(list(field(field(props, "report"), "enum")).contains(&s("annual")));
        drop_choice(props, "report", "annual");
    }
    let Some(properties) = at(definition, "inputSchema").and_then(|v| at(v, "properties")) else {
        return;
    };
    // Individual observation views and whole-filter summaries postdate the
    // frozen inventory. Check the added contract before comparing the rest.
    if matches!(
        name.as_str(),
        "transactions_list" | "transactions_search" | "transactions_extremes"
    ) {
        assert_eq!(field(field(properties, "kind"), "type"), &s("string"));
        let added: &[&str] = if name == "transactions_extremes" {
            assert_eq!(
                list(field(field(properties, "which"), "enum")),
                &[s("largest"), s("smallest"), s("both")]
            );
            assert_eq!(field(field(properties, "until"), "type"), &s("string"));
            assert!(list(field(field(properties, "flow"), "enum")).contains(&s("payments")));
            &["kind", "which", "until", "flow"]
        } else {
            assert_eq!(
                list(field(field(properties, "view"), "enum")),
                &[s("count"), s("summary"), s("observations")]
            );
            assert_eq!(
                list(field(field(properties, "group_by"), "enum")),
                &[s("wallet"), s("year"), s("month")]
            );
            if name == "transactions_list" {
                drop_choice(properties, "flow", "payments");
                &["kind", "view", "group_by"]
            } else {
                assert_eq!(
                    list(field(field(properties, "query_field"), "enum")),
                    &[s("description"), s("note"), s("counterparty")]
                );
                assert_eq!(field(field(properties, "cursor"), "type"), &s("string"));
                &["kind", "view", "group_by", "query_field", "cursor"]
            }
        };
        if let Value::Dict(fields) = properties {
            fields.retain(|(key, _)| !added.iter().any(|k| *key == Key::from(*k)));
        }
    }
    if name == "wallets_utxos" {
        // The frozen inventory schema predates optional page selection.
        assert_eq!(
            field(field(properties, "inventory_page"), "type"),
            &s("integer")
        );
        if let Value::Dict(fields) = properties {
            fields.retain(|(k, _)| *k != Key::from("inventory_page"));
        }
    }
    if matches!(
        name.as_str(),
        "source_funds_review_context" | "source_funds_cases_save"
    ) {
        assert_eq!(
            field(field(properties, "statement"), "additionalProperties"),
            &Value::Bool(false)
        );
        if let Value::Dict(fields) = properties {
            fields.retain(|(k, _)| *k != Key::from("statement"));
        }
    }
    let properties = if name == "review_plan" {
        match at(properties, "operations")
            .and_then(|v| at(v, "items"))
            .and_then(|v| at(v, "properties"))
        {
            Some(items) => {
                drop_choice(items, "type", "classify_pair_residual");
                drop_choice(items, "type", "channel_close");
                drop_choice(items, "type", "shared_residual_classification");
                drop_choice(items, "type", "undo_shared_residual");
                // Booking a compared bank payment came after Python.
                drop_choice(items, "type", "p2p_trade");
                if let Value::Dict(fields) = items {
                    fields.retain(|(k, _)| {
                        !["close_fee_msat", "txids", "amount_msat", "trade"]
                            .iter()
                            .any(|key| *k == Key::from(*key))
                    });
                }
                drop_choice(items, "classification", "network_fee");
                drop_choice(items, "classification", "service_fee");
                if let Some(description) =
                    at(items, "classification").and_then(|v| at(v, "description"))
                {
                    *description = s("custody_gap classify_residual only.");
                }
                items
            }
            None => return,
        }
    } else {
        properties
    };
    match name.as_str() {
        "loans_mark" => {
            assert!(list(field(field(properties, "as"), "enum")).contains(&s("interest-paid")));
            drop_choice(properties, "as", "interest-paid");
            assert_eq!(
                field(field(properties, "interest_msat"), "type"),
                &s("string")
            );
            if let Value::Dict(fields) = properties {
                fields.retain(|(key, _)| *key != Key::from("interest_msat"));
            }
        }
        "transfers_list" => {
            // Economics is an opt-in page on the existing local read.
            assert_eq!(field(field(properties, "economics"), "type"), &s("boolean"));
            assert_eq!(
                field(field(properties, "limit"), "maximum"),
                &Value::Int(250.into())
            );
            for name in ["offset", "annual_index"] {
                assert_eq!(field(field(properties, name), "type"), &s("integer"));
                assert_eq!(
                    field(field(properties, name), "minimum"),
                    &Value::Int(0.into())
                );
            }
            if let Value::Dict(fields) = properties {
                fields.retain(|(key, _)| {
                    !["economics", "limit", "offset", "annual_index"]
                        .iter()
                        .any(|name| *key == Key::from(*name))
                });
            }
        }
        "imports_list" => {
            assert_eq!(
                field(properties, "history"),
                &dict([("type", s("boolean"))])
            );
            assert_eq!(
                field(properties, "before"),
                &dict([("type", s("string")), ("minLength", Value::Int(1.into()))])
            );
            if let Value::Dict(fields) = properties {
                fields
                    .retain(|(key, _)| *key != Key::from("history") && *key != Key::from("before"));
            }
        }
        "transactions_list" => {
            // The optional timeline and its cursor were added after Python froze.
            // Check the new limits before comparing the ordinary list as before.
            let timeline = field(properties, "timeline");
            assert_eq!(field(timeline, "type"), &s("object"));
            assert_eq!(field(timeline, "additionalProperties"), &Value::Bool(false));
            let fields = field(timeline, "properties");
            assert!(matches!(fields, Value::Dict(items) if items.len() == 5));
            assert_eq!(
                list(field(field(fields, "scale"), "enum")),
                &[s("year"), s("month"), s("day")]
            );
            for key in ["snapshot", "wallet"] {
                assert_eq!(field(field(fields, key), "type"), &s("string"));
            }
            let slots = field(fields, "slots");
            assert_eq!(field(slots, "type"), &s("array"));
            assert_eq!(field(field(slots, "items"), "type"), &s("string"));
            assert_eq!(field(slots, "maxItems"), &Value::Int(20.into()));
            let offset = field(fields, "offset");
            assert_eq!(field(offset, "type"), &s("integer"));
            assert_eq!(field(offset, "minimum"), &Value::Int(0.into()));
            assert_eq!(field(field(properties, "cursor"), "type"), &s("string"));
            let description = at(properties, "limit")
                .and_then(|limit| at(limit, "description"))
                .unwrap();
            assert!(
                matches!(description, Value::Str(text) if text.as_str().unwrap().contains("timeline"))
            );
            *description = s("Maximum number of transactions to return.");
            assert_eq!(
                field(field(properties, "openCollateral"), "type"),
                &s("boolean")
            );
            if let Value::Dict(fields) = properties {
                fields.retain(|(k, _)| {
                    *k != Key::from("timeline")
                        && *k != Key::from("cursor")
                        && *k != Key::from("openCollateral")
                });
            }
        }
        "read_skill_reference" => {
            let Value::List(choices) = field(field(properties, "name"), "enum") else {
                panic!("missing skill reference choices");
            };
            assert!(choices.contains(&s("extension-authoring")));
            drop_choice(properties, "name", "extension-authoring");
        }
        "transfers_pair" | "transfers_update" | "review_plan" => {
            if let Value::Dict(fields) = properties {
                fields.retain(|(k, _)| {
                    *k != Key::from("residual") && *k != Key::from("expected_network_fee_msat")
                });
            }
        }
        // The preview's attested fees, passed back unchanged.
        "review_apply" => {
            if let Some(artifact) = at(properties, "artifact").and_then(|v| at(v, "properties")) {
                for side in ["before", "after"] {
                    if let Some(Value::Dict(fields)) =
                        at(artifact, side).and_then(|v| at(v, "properties"))
                    {
                        fields.retain(|(k, _)| {
                            *k != Key::from("attested_fees")
                                && *k != Key::from("shared_transactions")
                        });
                    }
                }
            }
        }
        "journals_events_list" => {
            let check = field(properties, "price_check");
            assert_eq!(field(check, "type"), &s("object"));
            assert_eq!(field(check, "additionalProperties"), &Value::Bool(false));
            if let Value::Dict(fields) = properties {
                fields.retain(|(key, _)| *key != Key::from("price_check"));
            }
        }
        "custody_review_plan" | "custody_review_apply" => {
            drop_choice(properties, "classification", "network_fee")
        }
        "source_funds_preview" | "source_funds_review_context" | "source_funds_cases_save" => {
            assert_eq!(
                field(field(properties, "evidence_grades"), "type"),
                &s("boolean")
            );
            if let Value::Dict(fields) = properties {
                fields.retain(|(k, _)| *k != Key::from("evidence_grades"));
            }
            // The canonical existing-transaction recipe has null planned fields.
            for name in ["planned_destination", "planned_note"] {
                let ty = at(properties, name).and_then(|v| at(v, "type")).unwrap();
                assert_eq!(*ty, Value::List(vec![s("string"), s("null")]));
                *ty = s("string");
            }
        }
        // The preview's what-if price (docs/reference/tax.md#exit-tax-what-if-price).
        "reports_exit_tax_preview" => {
            if let Value::Dict(fields) = properties {
                fields.retain(|(k, _)| *k != Key::from("assumed_btc_price"));
            }
        }
        // A Kassiber Proof, which may ask the wallets' servers
        // (docs/reference/kassiber-proof.md).
        "source_funds_export" => {
            if let Value::Dict(fields) = properties {
                fields.retain(|(k, _)| *k != Key::from("proof"));
            }
            let hints = at(definition, "annotations").unwrap();
            let open = at(hints, "openWorldHint").unwrap();
            assert_eq!(*open, Value::Bool(true));
            *open = Value::Bool(false);
        }
        _ => (),
    }
}

#[test]
fn listings_and_definitions_follow_the_grant() {
    let vectors = vectors();
    for grant in GRANTS {
        for access in ACCESS {
            let names: Vec<Value> = available_tools(grant, access)
                .filter(|tool| !rust_only(tool.entry.name.as_str()))
                .map(|tool| s(tool.name.as_str()))
                .collect();
            let key = format!("{grant}/{access}");
            assert_eq!(
                names,
                list(field(field(&vectors, "listings"), &key)),
                "{key}"
            );
        }
    }
    let skipped = rust_only_names();
    let definitions: Vec<Value> = tool_definitions("accounting_decisions", "full")
        .into_iter()
        .filter(|definition| match get(definition, "name") {
            Some(Value::Str(name)) => !skipped.iter().any(|n| Some(n.as_str()) == name.as_str()),
            _ => true,
        })
        .map(|mut definition| {
            // The frozen schema predates wealth, draft, privacy and confirmation options.
            if get(&definition, "name") == Some(&s("reports_export")) {
                if let Value::Dict(ref mut top) = definition {
                    if let Some((_, Value::Dict(schema))) =
                        top.iter_mut().find(|(k, _)| *k == Key::from("inputSchema"))
                    {
                        if let Some((_, Value::Dict(props))) = schema
                            .iter_mut()
                            .find(|(k, _)| *k == Key::from("properties"))
                        {
                            props.retain(|(k, _)| {
                                ![
                                    "wallets",
                                    "as_of",
                                    "include_regime",
                                    "include_valuation",
                                    "include_wallets",
                                    "privacy_mode",
                                    "draft",
                                    "language",
                                    "amounts",
                                    "proof",
                                ]
                                .iter()
                                .any(|name| *k == Key::from(*name))
                            });
                            if let Some((_, Value::Dict(report))) =
                                props.iter_mut().find(|(k, _)| *k == Key::from("report"))
                            {
                                if let Some((_, Value::List(variants))) =
                                    report.iter_mut().find(|(k, _)| *k == Key::from("enum"))
                                {
                                    variants.retain(|v| {
                                        *v != s("wealth") && *v != s("transaction_confirmation")
                                    });
                                }
                            }
                        }
                    }
                }
            }
            frozen_residuals(&mut definition);
            definition
        })
        .collect();
    assert_eq!(definitions, list(field(&vectors, "definitions")));
}

#[test]
fn refusals_name_what_the_call_needs() {
    let vectors = vectors();
    let Value::Dict(expected) = field(&vectors, "refusals") else {
        panic!()
    };
    let mut seen = 0;
    for tool in mcp_tools()
        .iter()
        .filter(|tool| !rust_only(tool.entry.name.as_str()))
    {
        for grant in GRANTS {
            for access in ACCESS {
                let key = format!("{}/{grant}/{access}", tool.name);
                let want = expected
                    .iter()
                    .find(|(name, _)| *name == Key::from(key.as_str()))
                    .map(|(_, value)| value);
                match (refusal_for(tool, grant, access), want) {
                    (None, None) => {}
                    (Some(error), Some(want)) => {
                        seen += 1;
                        let have = dict([
                            ("code", s(error.code.as_str())),
                            ("message", s(error.message.as_str())),
                            ("hint", error.hint.as_deref().map_or(Value::Null, s)),
                            ("details", error.details.clone().unwrap_or(Value::Null)),
                        ]);
                        assert_eq!(&have, want, "{key}");
                    }
                    (have, want) => panic!("{key}: {have:?} vs {want:?}"),
                }
            }
        }
    }
    assert_eq!(seen, expected.len());
}

/// The bank-statement and evidence inspection tools new in Rust (`kassiber_ai::catalog::RUST_ONLY_TOOLS`),
/// absent from Python's vectors; compared separately below.
fn source_funds_evidence_tool(entry: &str) -> bool {
    (entry.starts_with("ui.source_funds.bank_lines.")
        || entry == "ui.source_funds.evidence.inspect")
        && kassiber_ai::catalog::RUST_ONLY_TOOLS.contains(&entry)
}

#[test]
fn rust_only_source_funds_evidence_tools_follow_the_grant() {
    let tools: Vec<_> = mcp_tools()
        .iter()
        .filter(|tool| source_funds_evidence_tool(tool.entry.name.as_str()))
        .collect();
    assert_eq!(tools.len(), 5);
    for tool in &tools {
        let read = tool.entry.name.ends_with(".suggest")
            || tool.entry.name == "ui.source_funds.bank_lines.p2p"
            || tool.entry.name == "ui.source_funds.evidence.inspect";
        assert_eq!(
            tool.required.as_str(),
            if read { "read" } else { "accounting_decisions" },
            "{}",
            tool.name
        );
        assert!(!tool.egress && !tool.destructive);
        assert_eq!(refusal_for(tool, "read", "full").is_some(), !read);
        assert!(refusal_for(tool, "accounting_decisions", "full").is_none());
    }
}

/// The reproducibility check is a read: every grant and access mode lists it,
/// it never egresses and never writes.
#[test]
fn the_journal_check_is_a_read_for_every_grant() {
    let tool = mcp_tools()
        .iter()
        .find(|tool| tool.name.as_str() == "journals_verify")
        .expect("journals_verify");
    assert_eq!(tool.entry.name.as_str(), "ui.journals.verify");
    assert_eq!(tool.required.as_str(), "read");
    assert!(!tool.egress && !tool.destructive && !tool.full_access_only);
    for grant in GRANTS {
        for access in ACCESS {
            assert!(
                available_tools(grant, access).any(|t| t.name.as_str() == "journals_verify"),
                "{grant}/{access}"
            );
        }
    }
}
