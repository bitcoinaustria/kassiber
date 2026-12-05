//! `ui.journals.quarantine_explain`: the causal chain behind one quarantined
//! row, for the assistant and `journals quarantine explain`.
//!
//! It reads the stored derived journal state only: the explained quarantine
//! item (`review`), the custody issues that name the row, the authored
//! components and the transfer pair it belongs to, the rows that wait on it,
//! and the book's journal input version. It performs no network I/O and
//! never changes accounting state. Its next steps name existing reviewed
//! workflows (review plans, custody gap reviews, component plans, request
//! input) with the fields they require; it applies nothing.
use kassiber_envelope::{dict, get, py_str, s, AppError};
use kassiber_pyjson::{BigInt, Key, Value as Py};
use kassiber_store::rusqlite::{types::Value as Sql, Connection};

use super::{journal_freshness, parse_detail, review};
use crate::views::{args_object, int_or_zero, int_py, py, query, unknown, Row};

const KIND: &str = "ui.journals.quarantine_explain";
/// Rows waiting on this one that the payload names.
const MAX_DEPENDENTS: usize = 25;
/// Custody issues, components and their legs the payload lists.
const MAX_ISSUES: usize = 20;
const MAX_COMPONENTS: usize = 5;
const MAX_LEGS: usize = 24;
const MAX_ISSUE_TRANSACTIONS: usize = 10;
/// Issue types that mean an authored component did not compile into claims.
const COMPILE_FAILURES: [&str; 2] = [
    "component_claim_compile_failed",
    "custody_component_evidence_drift",
];
/// Issue states whose quantity has no accepted claim.
const UNRESOLVED_STATES: [&str; 3] = ["custody_suspense", "conflicting", "custody_candidate"];

fn text(value: Option<&Py>) -> Option<String> {
    match value {
        Some(Py::Str(text)) => Some(py_str(&Py::Str(text.clone()))).filter(|t| !t.is_empty()),
        _ => None,
    }
}

fn param(text: &str) -> Sql {
    Sql::Text(text.to_owned())
}

fn json_list(value: &Sql) -> Vec<String> {
    match parse_detail(value) {
        Py::List(items) => items.iter().filter_map(|item| text(Some(item))).collect(),
        _ => match value {
            Sql::Text(raw) => match kassiber_pytext::loads(raw) {
                Ok(Py::List(items)) => items.iter().filter_map(|item| text(Some(item))).collect(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        },
    }
}

fn int(value: &Sql) -> Result<BigInt, AppError> {
    int_or_zero(value)
}

/// The signed msat effect the row would have on its wallet's balance, as
/// the quantity arbitration posts it (`custody::quantity::delta`).
fn wallet_effect(row: &Row) -> Result<BigInt, AppError> {
    let amount = int(row.get("amount"))?;
    let fee = int(row.get("fee"))?;
    let includes_fee = crate::views::truthy(row.get("amount_includes_fee"));
    Ok(match py_str(&py(row.get("direction"))).as_str() {
        "inbound" => amount,
        _ if includes_fee => -amount,
        _ => -(amount + fee),
    })
}

/// The custody issues that name the row, directly or through the issue ids
/// its quarantine detail carries.
fn issues(
    conn: &Connection,
    profile_id: &str,
    txid: &str,
    detail: &Py,
) -> Result<Vec<Py>, AppError> {
    let mut wanted: Vec<String> = text(get(detail, "issue_id")).into_iter().collect();
    if let Some(Py::List(ids)) = get(detail, "issue_ids") {
        wanted.extend(ids.iter().filter_map(|id| text(Some(id))));
    }
    let rows = query(
        conn,
        "SELECT issue_id, issue_type, state, asset, amount_msat, occurred_at,
                transaction_ids_json, reason, detail_json
         FROM journal_quantity_issues WHERE profile_id = ?
         ORDER BY occurred_at, issue_id",
        &[param(profile_id)],
    )?;
    let mut out = Vec::new();
    for row in rows {
        let id = py_str(&py(row.get("issue_id")));
        let transactions = json_list(row.get("transaction_ids_json"));
        if !wanted.contains(&id) && !transactions.iter().any(|t| t == txid) {
            continue;
        }
        let others = transactions.len().saturating_sub(MAX_ISSUE_TRANSACTIONS);
        let mut fields = vec![
            (Key::from("issue_id"), s(id.as_str())),
            (Key::from("issue_type"), py(row.get("issue_type"))),
            (Key::from("state"), py(row.get("state"))),
            (Key::from("reason"), py(row.get("reason"))),
            (Key::from("asset"), py(row.get("asset"))),
            (Key::from("amount_msat"), py(row.get("amount_msat"))),
            (Key::from("occurred_at"), py(row.get("occurred_at"))),
            (
                Key::from("transaction_ids"),
                Py::List(
                    transactions
                        .iter()
                        .take(MAX_ISSUE_TRANSACTIONS)
                        .map(|t| s(t.as_str()))
                        .collect(),
                ),
            ),
            (Key::from("details"), parse_detail(row.get("detail_json"))),
        ];
        if others > 0 {
            fields.push((Key::from("transaction_ids_omitted"), Py::Int(others.into())));
        }
        out.push(Py::Dict(fields));
    }
    Ok(out)
}

/// The compile failure among the issues, as the component compiler
/// reported it: the component, the rule (the issue reason), the message and
/// the compiler's details.
fn compile_failure(issues: &[Py]) -> Py {
    for issue in issues {
        let kind = text(get(issue, "issue_type")).unwrap_or_default();
        if !COMPILE_FAILURES.contains(&kind.as_str()) {
            continue;
        }
        let details = get(issue, "details").cloned().unwrap_or(Py::Null);
        let field = |key: &str| get(&details, key).cloned().unwrap_or(Py::Null);
        let compiler = field("compiler_details");
        let compiler = if matches!(compiler, Py::Null) {
            // Evidence drift carries its facts at the top level.
            Py::Dict(match &details {
                Py::Dict(pairs) => pairs
                    .iter()
                    .filter(|(key, _)| {
                        *key != Key::from("component_id") && *key != Key::from("message")
                    })
                    .cloned()
                    .collect(),
                _ => Vec::new(),
            })
        } else {
            compiler
        };
        return dict([
            ("issue_type", s(kind.as_str())),
            ("component_id", field("component_id")),
            ("rule", get(issue, "reason").cloned().unwrap_or(Py::Null)),
            ("message", field("message")),
            ("compiler_details", compiler),
        ]);
    }
    Py::Null
}

/// The authored components with a leg on the row (drafts and the effective
/// revision; superseded revisions are history), with their legs and
/// allocations, and the msat the row's legs allocate.
fn components(conn: &Connection, profile_id: &str, txid: &str) -> Result<Vec<Py>, AppError> {
    let headers = query(
        conn,
        "SELECT DISTINCT c.id, c.state, c.component_type, c.conservation_mode, c.revision
         FROM custody_component_legs l
         JOIN custody_components c ON c.id = l.component_id
         WHERE l.profile_id = ? AND (l.transaction_id = ? OR l.anchor_transaction_id = ?)
           AND c.state != 'superseded'
         ORDER BY c.state, c.revision DESC, c.id",
        &[param(profile_id), param(txid), param(txid)],
    )?;
    let mut out = Vec::new();
    for header in headers.into_iter().take(MAX_COMPONENTS) {
        let id = py_str(&py(header.get("id")));
        let legs = query(
            conn,
            "SELECT l.id, l.ordinal, l.role, l.asset, l.amount_msat,
                    COALESCE(l.transaction_id, l.anchor_transaction_id) AS transaction_id,
                    w.label AS wallet
             FROM custody_component_legs l
             LEFT JOIN wallets w ON w.id = l.wallet_id
             WHERE l.component_id = ? ORDER BY l.ordinal",
            &[param(&id)],
        )?;
        let allocations = query(
            conn,
            "SELECT source_leg_id, sink_leg_id, source_amount_msat, sink_amount_msat
             FROM custody_component_allocations WHERE component_id = ? ORDER BY ordinal",
            &[param(&id)],
        )?;
        let leg = |leg_id: &Sql| legs.iter().find(|leg| leg.get("id") == leg_id);
        let on_row = |leg_id: &Sql| {
            leg(leg_id).is_some_and(|leg| py_str(&py(leg.get("transaction_id"))) == txid)
        };
        let mut claimed = BigInt::from(0);
        let mut allocation_rows = Vec::new();
        for allocation in &allocations {
            if on_row(allocation.get("source_leg_id")) {
                claimed += int(allocation.get("source_amount_msat"))?;
            } else if on_row(allocation.get("sink_leg_id")) {
                claimed += int(allocation.get("sink_amount_msat"))?;
            }
            let end = |leg_id: &Sql| match leg(leg_id) {
                Some(leg) => dict([
                    ("role", py(leg.get("role"))),
                    ("transaction_id", py(leg.get("transaction_id"))),
                ]),
                None => Py::Null,
            };
            allocation_rows.push(dict([
                ("source", end(allocation.get("source_leg_id"))),
                ("sink", end(allocation.get("sink_leg_id"))),
                (
                    "source_amount_msat",
                    py(allocation.get("source_amount_msat")),
                ),
                ("sink_amount_msat", py(allocation.get("sink_amount_msat"))),
            ]));
        }
        let leg_rows: Vec<Py> = legs
            .iter()
            .take(MAX_LEGS)
            .map(|leg| {
                dict([
                    ("role", py(leg.get("role"))),
                    ("transaction_id", py(leg.get("transaction_id"))),
                    ("asset", py(leg.get("asset"))),
                    ("amount_msat", py(leg.get("amount_msat"))),
                    ("wallet", py(leg.get("wallet"))),
                ])
            })
            .collect();
        out.push(dict([
            ("component_id", s(id.as_str())),
            ("state", py(header.get("state"))),
            ("component_type", py(header.get("component_type"))),
            ("conservation_mode", py(header.get("conservation_mode"))),
            ("revision", py(header.get("revision"))),
            ("legs", Py::List(leg_rows)),
            (
                "legs_omitted",
                Py::Int(legs.len().saturating_sub(MAX_LEGS).into()),
            ),
            ("allocations", Py::List(allocation_rows)),
            ("allocated_on_this_row_msat", int_py(claimed)),
        ]));
    }
    Ok(out)
}

/// The active transfer pair the row is a leg of, if any.
fn pair(conn: &Connection, profile_id: &str, txid: &str) -> Result<Py, AppError> {
    let row = query(
        conn,
        "SELECT id, out_transaction_id, in_transaction_id, kind, policy, out_amount, component_id
         FROM transaction_pairs
         WHERE profile_id = ? AND deleted_at IS NULL
           AND (out_transaction_id = ? OR in_transaction_id = ?)
         ORDER BY created_at, id LIMIT 1",
        &[param(profile_id), param(txid), param(txid)],
    )?
    .into_iter()
    .next();
    Ok(match row {
        Some(row) => dict([
            ("pair_id", py(row.get("id"))),
            ("out_transaction_id", py(row.get("out_transaction_id"))),
            ("in_transaction_id", py(row.get("in_transaction_id"))),
            ("kind", py(row.get("kind"))),
            ("policy", py(row.get("policy"))),
            ("out_amount_msat", py(row.get("out_amount"))),
            ("component_id", py(row.get("component_id"))),
        ]),
        None => Py::Null,
    })
}

fn step(tool: &str, arguments: Py, required: &[&str], why: &str) -> Py {
    dict([
        ("tool", s(tool)),
        ("arguments", arguments),
        (
            "required",
            Py::List(required.iter().map(|field| s(*field)).collect()),
        ),
        ("why", s(why)),
    ])
}

/// The existing workflows that would resolve the row, in the order to try
/// them. Each names a tool, the arguments already known, the fields the
/// caller must still supply and why it applies. Nothing here is applied.
fn next_steps(
    txid: &str,
    item: &Py,
    root: Option<&str>,
    compile: &Py,
    components: &[Py],
    input_version: &Py,
    stale: bool,
) -> Vec<Py> {
    let case = format!("quarantine:{txid}");
    let version = input_version.clone();
    let mut steps = Vec::new();
    if stale {
        steps.push(step(
            "ui_journals_process",
            dict::<&str>([]),
            &[],
            "The stored journals are not current, so this explanation may be out of date; processing them (with consent) rebuilds the quarantine first.",
        ));
    }
    if let Some(root) = root {
        steps.push(step(
            "ui_journals_quarantine_explain",
            dict([("transaction", s(root))]),
            &[],
            "This row waits on the named root; it clears when the root is resolved. Explain and resolve the root first.",
        ));
        return steps;
    }
    if !matches!(compile, Py::Null) {
        let component = get(compile, "component_id").cloned().unwrap_or(Py::Null);
        steps.push(step(
            "ui_transfers_components_plan",
            dict([
                ("action", s("revise")),
                ("component_id", component),
            ]),
            &["spec", "reason"],
            "The authored component does not compile into quantity claims (see custody.compile_failure.rule). Revise it so its legs and allocations cover the row, preview the plan, then apply it with consent.",
        ));
    }
    let mut seen = Vec::new();
    let actions = match get(item, "actions") {
        Some(Py::List(actions)) => actions.clone(),
        _ => Vec::new(),
    };
    for action in &actions {
        let kind = text(get(action, "kind")).unwrap_or_default();
        if seen.contains(&kind) && kind != "review_custody_gap" {
            continue;
        }
        seen.push(kind.clone());
        let field = |key: &str| get(action, key).cloned().unwrap_or(Py::Null);
        match kind.as_str() {
            "set_price" => steps.push(step(
                "ui_review_plan",
                dict([
                    (
                        "operations",
                        Py::List(vec![dict([
                            ("type", s("price_override")),
                            ("transaction_id", s(txid)),
                        ])]),
                    ),
                    ("expected_input_version", version.clone()),
                ]),
                &["operations[].reason", "operations[].fiat_rate or operations[].fiat_value"],
                "A reviewed price (from the user or a statement) resolves a missing or unaccepted price.",
            )),
            "review_custody_gap" => {
                let gap = field("gap_id");
                steps.push(step(
                    "ui_custody_gaps_review_context",
                    dict([("gap_id", gap.clone())]),
                    &[],
                    "Read the custody gap's sources, returns and residual before deciding.",
                ));
                steps.push(step(
                    "ui_review_plan",
                    dict([
                        (
                            "operations",
                            Py::List(vec![dict([
                                ("type", s("custody_gap")),
                                ("gap_id", gap),
                            ])]),
                        ),
                        ("expected_input_version", version.clone()),
                    ]),
                    &["operations[].action", "operations[].reason"],
                    "A reviewed custody gap decision (create, dismiss, revise, reopen or classify_residual) resolves the unexplained quantity.",
                ));
            }
            "connect_wallet" | "import_history" | "attach_evidence" => steps.push(step(
                "ui_review_request_input",
                dict([
                    ("action", s(kind.as_str())),
                    ("case_ids", Py::List(vec![s(case.as_str())])),
                    ("expected_input_version", version.clone()),
                ]),
                &["explanation"],
                match kind.as_str() {
                    "connect_wallet" => "The other side is in a wallet the book does not have; the user connects it in the desktop.",
                    "import_history" => "The wallet's history is incomplete; the user imports the missing history.",
                    _ => "The user attaches the evidence that shows what happened.",
                },
            )),
            "sync_wallet" => steps.push(step(
                "ui_wallets_sync",
                dict([("wallet", field("wallet_label"))]),
                &[],
                "The wallet's synced history may be missing the counterpart; a sync contacts its backend and needs the user's consent.",
            )),
            "review_pair" | "pair_transfer" | "restore_pairing" => steps.push(step(
                "ui_review_cases",
                dict::<&str>([]),
                &[],
                "Read the case's supported operations and pair evidence; a pair, unpair or restored pairing is planned through ui_review_plan.",
            )),
            "classify" => steps.push(step(
                "ui_review_plan",
                dict([
                    (
                        "operations",
                        Py::List(vec![dict([
                            ("type", s("kind_override")),
                            ("transaction_id", s(txid)),
                        ])]),
                    ),
                    ("expected_input_version", version.clone()),
                ]),
                &["operations[].kind", "operations[].reason"],
                "A reviewed kind says what the inbound row is.",
            )),
            "wait_for_confirmation" => steps.push(step(
                "ui_wallets_sync",
                dict::<&str>([]),
                &[],
                "The transaction is unconfirmed; it resolves once a later sync sees it confirmed.",
            )),
            _ => {}
        }
    }
    let reason = text(get(item, "reason")).unwrap_or_default();
    // As the review case offers it: any price reason takes a reviewed price.
    if reason.contains("price") && !seen.iter().any(|kind| kind == "set_price") {
        steps.push(step(
            "ui_review_plan",
            dict([
                (
                    "operations",
                    Py::List(vec![dict([
                        ("type", s("price_override")),
                        ("transaction_id", s(txid)),
                    ])]),
                ),
                ("expected_input_version", version.clone()),
            ]),
            &["operations[].reason", "operations[].fiat_rate or operations[].fiat_value"],
            "A reviewed price (from the user or a statement) resolves a missing or unaccepted price.",
        ));
    }
    if matches!(compile, Py::Null)
        && reason == "custody_quantity_unresolved"
        && components.is_empty()
    {
        steps.push(step(
            "ui_transfers_components_plan",
            dict([("action", s("create"))]),
            &["components", "reason"],
            "No authored component covers the row: describe where its quantity went (destination legs and allocations), preview, then apply with consent.",
        ));
    }
    steps.push(step(
        "ui_review_cases",
        dict::<&str>([]),
        &[],
        "The case's supported_operations confirm which review operations the book accepts for this row before planning.",
    ));
    steps
}

/// `ui.journals.quarantine_explain`.
pub fn snapshot(conn: &Connection, args: Option<&Py>) -> Result<Py, AppError> {
    let args = args_object(args)?;
    unknown(KIND, &args, &["transaction"])?;
    let reference = args
        .iter()
        .find(|(key, _)| *key == Key::from("transaction"))
        .and_then(|(_, value)| match value {
            Py::Str(text) => Some(kassiber_pytext::strip_py(text)),
            _ => None,
        })
        .filter(|text| text.code_points().next().is_some())
        .ok_or_else(|| AppError::new("validation", format!("{KIND} requires args.transaction")))?;
    let reference = py_str(&Py::Str(reference));
    let scope = crate::views::active(conn)?;
    let Some(profile) = &scope.profile else {
        return Err(AppError::new("no_active_profile", "No active book is open"));
    };
    explain_row(conn, profile, &reference)
}

/// `journals quarantine explain --transaction`: the same explanation for
/// the book the CLI scope resolved.
pub fn explain(conn: &Connection, profile_id: &str, reference: &str) -> Result<Py, AppError> {
    let profile = query(
        conn,
        "SELECT * FROM profiles WHERE id = ?",
        &[param(profile_id)],
    )?
    .into_iter()
    .next()
    .ok_or_else(|| AppError::new("not_found", "Profile was not found"))?;
    explain_row(conn, &profile, reference)
}

fn explain_row(conn: &Connection, profile: &Row, reference: &str) -> Result<Py, AppError> {
    let profile_id = py_str(&py(profile.get("id")));
    let found =
        kassiber_transactions::lookup::resolve_transaction_str(conn, &profile_id, reference, None)?;
    let txid = kassiber_transactions::lookup::row_id(&found);
    let row = query(
        conn,
        "SELECT t.id, t.direction, t.amount, t.fee, t.amount_includes_fee, t.wallet_id,
                q.detail_json
         FROM journal_quarantines q JOIN transactions t ON t.id = q.transaction_id
         WHERE q.profile_id = ? AND q.transaction_id = ?",
        &[param(&profile_id), param(&txid)],
    )?
    .into_iter()
    .next()
    .ok_or_else(|| {
        AppError::new(
            "not_found",
            format!("Transaction '{reference}' has no active quarantine"),
        )
        .with_hint("Only transactions held during journal processing are quarantined; ui_journals_quarantine lists them.")
    })?;
    let (_, page) = review(conn, profile, i64::MAX, &BigInt::from(0), "all")?;
    let item = page
        .iter()
        .find(|item| text(get(item, "transaction_id")).as_deref() == Some(txid.as_str()))
        .cloned()
        .ok_or_else(|| AppError::new("not_found", "The quarantined row was not found"))?;
    let root = get(&item, "root").and_then(|root| text(get(root, "transaction_id")));
    let dependents: Vec<&Py> = page
        .iter()
        .filter(|other| {
            get(other, "root")
                .and_then(|root| text(get(root, "transaction_id")))
                .as_deref()
                == Some(txid.as_str())
        })
        .collect();
    let detail = parse_detail(row.get("detail_json"));
    let issues = issues(conn, &profile_id, &txid, &detail)?;
    let compile = compile_failure(&issues);
    let components = components(conn, &profile_id, &txid)?;
    let pair = pair(conn, &profile_id, &txid)?;
    let mut unresolved_total = BigInt::from(0);
    let unresolved: Vec<Py> = issues
        .iter()
        .filter(|issue| {
            text(get(issue, "state"))
                .is_some_and(|state| UNRESOLVED_STATES.contains(&state.as_str()))
        })
        .map(|issue| {
            if let Some(Py::Int(amount)) = get(issue, "amount_msat") {
                unresolved_total += amount.clone();
            }
            dict([
                (
                    "issue_id",
                    get(issue, "issue_id").cloned().unwrap_or(Py::Null),
                ),
                ("state", get(issue, "state").cloned().unwrap_or(Py::Null)),
                ("reason", get(issue, "reason").cloned().unwrap_or(Py::Null)),
                (
                    "amount_msat",
                    get(issue, "amount_msat").cloned().unwrap_or(Py::Null),
                ),
            ])
        })
        .collect();
    let principal = int(row.get("amount"))?;
    let allocated = components
        .iter()
        .filter(|component| text(get(component, "state")).as_deref() == Some("active"))
        .filter_map(
            |component| match get(component, "allocated_on_this_row_msat") {
                Some(Py::Int(amount)) => Some(amount.clone()),
                _ => None,
            },
        )
        .fold(BigInt::from(0), |sum, amount| sum + amount);
    let input_version = query(
        conn,
        "SELECT journal_input_version FROM profiles WHERE id = ?",
        &[param(&profile_id)],
    )?
    .into_iter()
    .next()
    .map_or(Py::Null, |row| py(row.get("journal_input_version")));
    let field = |key: &str| get(&item, key).cloned().unwrap_or(Py::Null);
    let freshness = journal_freshness(conn, &profile_id)?;
    let stale = get(&freshness, "needs_processing") == Some(&Py::Bool(true));
    let next = next_steps(
        &txid,
        &item,
        root.as_deref(),
        &compile,
        &components,
        &input_version,
        stale,
    );
    let effect = wallet_effect(&row)?;
    Ok(dict([
        ("schema_version", Py::Int(1.into())),
        (
            "transaction",
            dict([
                ("transaction_id", s(txid.as_str())),
                ("external_id", field("external_id")),
                ("wallet", field("wallet")),
                ("direction", field("direction")),
                ("asset", field("asset")),
                ("occurred_at", field("occurred_at")),
                ("amount_msat", field("amount_msat")),
                ("fee_msat", field("fee_msat")),
            ]),
        ),
        (
            "quarantine",
            dict([
                ("reason", field("reason")),
                ("reasons", field("reasons")),
                ("category", field("category")),
                ("is_downstream", field("is_downstream")),
                ("blocks_reports", field("blocks_reports")),
                ("detail", field("detail")),
                ("evidence", field("evidence")),
            ]),
        ),
        (
            "balance_effect",
            dict([
                ("wallet_msat", int_py(effect)),
                ("counted_in_book_balance", Py::Bool(false)),
                (
                    "note",
                    s("A quarantined row gets no quantity posting: its wallet's book balance leaves this amount out until the row is resolved."),
                ),
            ]),
        ),
        ("root", field("root")),
        (
            "dependents",
            dict([
                ("count", Py::Int(dependents.len().into())),
                (
                    "rows",
                    Py::List(
                        dependents
                            .iter()
                            .take(MAX_DEPENDENTS)
                            .map(|other| {
                                let field = |key: &str| get(other, key).cloned().unwrap_or(Py::Null);
                                dict([
                                    ("transaction_id", field("transaction_id")),
                                    ("reason", field("reason")),
                                    ("occurred_at", field("occurred_at")),
                                    ("wallet", field("wallet")),
                                ])
                            })
                            .collect(),
                    ),
                ),
                (
                    "omitted",
                    Py::Int(dependents.len().saturating_sub(MAX_DEPENDENTS).into()),
                ),
            ]),
        ),
        (
            "custody",
            dict([
                ("pair", pair),
                ("components", Py::List(components)),
                (
                    "principal_msat",
                    int_py(principal.clone()),
                ),
                ("allocated_by_active_components_msat", int_py(allocated.clone())),
                (
                    "unallocated_msat",
                    int_py(if allocated > principal {
                        BigInt::from(0)
                    } else {
                        principal - allocated
                    }),
                ),
                (
                    "unresolved",
                    dict([
                        ("total_msat", int_py(unresolved_total)),
                        ("slices", Py::List(unresolved)),
                    ]),
                ),
                ("compile_failure", compile),
                (
                    "issues",
                    Py::List(issues.iter().take(MAX_ISSUES).cloned().collect()),
                ),
                (
                    "issues_omitted",
                    Py::Int(issues.len().saturating_sub(MAX_ISSUES).into()),
                ),
            ]),
        ),
        ("next_steps", Py::List(next)),
        (
            "journals",
            dict([
                ("input_version", input_version),
                ("freshness", freshness),
            ]),
        ),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A book with a Lightning wallet whose channel close to the user's own
    /// on-chain wallet is quarantined: its component does not compile, and a
    /// later row waits on it. Another book holds a row and an issue naming
    /// the same transaction id.
    fn book() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        let creation =
            kassiber_pytext::loads(include_str!("../../../store/fixtures/creation.json")).unwrap();
        let Some(Py::List(statements)) = get(&creation, "statements") else {
            panic!("creation statements")
        };
        for sql in statements {
            conn.execute_batch(&py_str(sql)).unwrap();
        }
        conn.execute_batch(
            r#"
INSERT INTO workspaces(id,label,created_at) VALUES('ws','Main','2025');
INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p','ws','Book','2025'),('q','ws','Other','2025');
INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
 ('ln','ws','p','Breez','custom','{}','2025'),
 ('cold','ws','p','Sparrow','custom','{}','2025'),
 ('qx','ws','q','Elsewhere','custom','{}','2025');
INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id,occurred_at,direction,asset,amount,fee,created_at) VALUES
 ('close','ws','p','ln','close','aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','2025-03-01T00:00:00Z','outbound','BTC',63968000,0,'2025'),
 ('recv','ws','p','cold','recv','aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab','2025-03-01T01:00:00Z','inbound','BTC',63000000,0,'2025'),
 ('later','ws','p','cold','later','cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc','2025-04-01T00:00:00Z','outbound','BTC',1000000,0,'2025'),
 ('qrow','ws','q','qx','qrow','dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd','2025-03-01T00:00:00Z','outbound','BTC',5000,0,'2025');
INSERT INTO journal_quarantines(transaction_id,workspace_id,profile_id,reason,detail_json,created_at) VALUES
 ('close','ws','p','custody_quantity_unresolved','{"blocker_code":"custody_component_claim_compile","required_for":"finalized_custody_tax_projection","issue_id":"iss-compile","resolution":"review the authored component evidence and create or supersede the revision"}','2025'),
 ('later','ws','p','transfer_pair_dependency_blocked','{"required_for":"complete_transfer_component","blocked_by_transaction_ids":["close"]}','2025'),
 ('qrow','ws','q','custody_quantity_unresolved','{"blocker_code":"unclaimed_source_residual","issue_id":"iss-other"}','2025');
INSERT INTO journal_quantity_issues(issue_id,workspace_id,profile_id,issue_type,state,asset,amount_msat,occurred_at,transaction_ids_json,reason,detail_json,created_at) VALUES
 ('iss-compile','ws','p','component_claim_compile_failed','conflicting','BTC',NULL,'2025-03-01T00:00:00Z','["close","recv"]','custody_component_allocation_required','{"component_id":"cmp-1","message":"suspense components require explicit allocations","compiler_details":{"projection_code":"custody_component_allocation_required","component_id":"cmp-1"}}','2025'),
 ('iss-slice','ws','p','unresolved_quantity','custody_suspense','BTC',63968000,'2025-03-01T00:00:00Z','["close"]','unclaimed_source_residual','{"selected_claim_id":null,"contender_claim_ids":[]}','2025'),
 ('iss-other','ws','q','unresolved_quantity','custody_suspense','BTC',5000,'2025-03-01T00:00:00Z','["close","qrow"]','unclaimed_source_residual','{}','2025');
INSERT INTO custody_components(id,lineage_id,workspace_id,profile_id,revision,component_type,state,created_at) VALUES
 ('cmp-1','lin-1','ws','p',1,'channel_close','active','2025');
INSERT INTO custody_component_legs(id,component_id,workspace_id,profile_id,ordinal,role,rail,asset,exposure,conservation_unit,amount_msat,transaction_id,anchor_transaction_id,wallet_id,created_at) VALUES
 ('leg-s','cmp-1','ws','p',0,'source','lightning','BTC','btc','msat',63968000,'close','close','ln','2025'),
 ('leg-d','cmp-1','ws','p',1,'destination','bitcoin','BTC','btc','msat',63000000,'recv','recv','cold','2025');
INSERT INTO settings(key,value) VALUES('context_workspace','ws'),('context_profile','p');
UPDATE profiles SET last_processed_at='2025-06-01T00:00:00Z',
  last_processed_tx_count=(SELECT COUNT(*) FROM transactions t WHERE t.profile_id=profiles.id AND t.excluded=0),
  last_processed_input_version=journal_input_version;
"#,
        )
        .unwrap();
        conn.execute(
            "UPDATE profiles SET journal_semantics_version=?",
            [kassiber_store::semantics::JOURNAL_CALCULATION_SEMANTICS_VERSION],
        )
        .unwrap();
        conn
    }

    fn explain(conn: &Connection, reference: &str) -> Result<Py, AppError> {
        snapshot(conn, Some(&dict([("transaction", s(reference))])))
    }

    fn at<'a>(value: &'a Py, path: &[&str]) -> &'a Py {
        path.iter().fold(value, |value, key| {
            get(value, key).unwrap_or_else(|| panic!("{key} missing in {value:?}"))
        })
    }

    fn json(value: &Py) -> String {
        kassiber_pyjson::dumps(
            value,
            &kassiber_pyjson::Options::new().sort_keys(true).compact(),
        )
        .unwrap()
    }

    #[test]
    fn a_compile_failure_names_its_rule_slices_dependents_and_next_steps() {
        let conn = book();
        let payload = explain(&conn, "close").unwrap();
        assert_eq!(
            at(&payload, &["quarantine", "reason"]),
            &s("custody_quantity_unresolved")
        );
        assert_eq!(
            at(&payload, &["balance_effect", "wallet_msat"]),
            &Py::Int((-63_968_000).into())
        );
        let compile = at(&payload, &["custody", "compile_failure"]);
        assert_eq!(at(compile, &["component_id"]), &s("cmp-1"));
        assert_eq!(
            at(compile, &["rule"]),
            &s("custody_component_allocation_required")
        );
        assert_eq!(
            at(&payload, &["custody", "unresolved", "total_msat"]),
            &Py::Int(63_968_000.into())
        );
        // The component claims nothing on the row: no allocation.
        assert_eq!(
            at(&payload, &["custody", "unallocated_msat"]),
            &Py::Int(63_968_000.into())
        );
        let components = json(at(&payload, &["custody", "components"]));
        assert!(
            components.contains("\"role\":\"destination\""),
            "{components}"
        );
        assert_eq!(at(&payload, &["dependents", "count"]), &Py::Int(1.into()));
        assert!(json(at(&payload, &["dependents", "rows"])).contains("\"later\""));
        let steps = json(at(&payload, &["next_steps"]));
        assert!(
            steps.starts_with("[{\"arguments\":{\"action\":\"revise\",\"component_id\":\"cmp-1\"}"),
            "{steps}"
        );
        assert!(steps.contains("ui_transfers_components_plan"), "{steps}");
        assert_eq!(
            at(&payload, &["journals", "input_version"]),
            &Py::Int(0.into())
        );
        // Another book's issue naming the same id never appears.
        let text = json(&payload);
        assert!(
            !text.contains("iss-other") && !text.contains("qrow"),
            "{text}"
        );
        // Journals no longer current: processing them comes first.
        conn.execute_batch("UPDATE profiles SET journal_input_version = journal_input_version + 1")
            .unwrap();
        let payload = explain(&conn, "close").unwrap();
        let steps = json(at(&payload, &["next_steps"]));
        assert!(
            steps.starts_with(r#"[{"arguments":{},"required":[],"tool":"ui_journals_process""#),
            "{steps}"
        );
    }

    #[test]
    fn a_waiting_row_points_at_its_root_and_unknown_rows_refuse() {
        let conn = book();
        let payload = explain(&conn, "later").unwrap();
        assert_eq!(at(&payload, &["root", "transaction_id"]), &s("close"));
        let steps = at(&payload, &["next_steps"]);
        assert_eq!(
            json(steps),
            json(&Py::List(vec![step(
                "ui_journals_quarantine_explain",
                dict([("transaction", s("close"))]),
                &[],
                "This row waits on the named root; it clears when the root is resolved. Explain and resolve the root first.",
            )]))
        );
        assert_eq!(explain(&conn, "recv").unwrap_err().code, "not_found");
        // Another book's row is not this book's transaction (the shared
        // reference resolver's "not found").
        let error = explain(&conn, "qrow").unwrap_err();
        assert_eq!(error.code, "app_error");
        assert!(error.message.contains("not found"), "{}", error.message);
        assert_eq!(snapshot(&conn, None).unwrap_err().code, "validation");
        assert_eq!(
            snapshot(
                &conn,
                Some(&dict([("transaction", s("close")), ("x", s("y"))]))
            )
            .unwrap_err()
            .code,
            "validation"
        );
    }
}
