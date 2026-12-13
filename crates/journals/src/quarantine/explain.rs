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

use super::{journal_freshness, names_root, parse_detail, review_focus};
use crate::views::{args_object, int_or_zero, int_py, py, query, sql_error, unknown, Row};

const KIND: &str = "ui.journals.quarantine_explain";
/// Rows waiting on this one that the payload names.
const MAX_DEPENDENTS: usize = 25;
/// Custody issues, components and their legs the payload lists.
const MAX_ISSUES: usize = 20;
const MAX_COMPONENTS: usize = 5;
const MAX_LEGS: usize = 24;
const MAX_ISSUE_TRANSACTIONS: usize = 10;
/// Next steps the payload lists.
const MAX_STEPS: usize = 20;
/// Allocations per component, unresolved slices and pairs the payload lists;
/// totals always cover every one.
const MAX_ALLOCATIONS: usize = 50;
const MAX_SLICES: usize = 50;
const MAX_PAIRS: usize = 10;
/// Issue types that mean an authored component did not compile into claims.
const COMPILE_FAILURES: [&str; 2] = [
    "component_claim_compile_failed",
    "custody_component_evidence_drift",
];
/// Issue states whose quantity has no accepted claim. A legacy
/// `custody_candidate` issue stays listed among the issues but is not
/// counted.
const UNRESOLVED_STATES: [&str; 2] = ["custody_suspense", "conflicting"];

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
    match value {
        Sql::Text(raw) => match kassiber_pytext::loads(raw) {
            Ok(Py::List(items)) => items.iter().filter_map(|item| text(Some(item))).collect(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

fn int(value: &Sql) -> Result<BigInt, AppError> {
    int_or_zero(value)
}

/// The row's principal and its signed wallet movement, from the shared
/// boundary arithmetic (`kassiber_custody::components::review::boundary_amounts`).
fn boundary(row: &Row) -> Result<Option<(BigInt, BigInt)>, AppError> {
    let number = |value: &Sql| -> Result<serde_json::Value, AppError> {
        Ok(serde_json::Value::Number(
            int(value)?
                .to_string()
                .parse()
                .map_err(|_| AppError::new("internal_error", "invalid msat amount"))?,
        ))
    };
    let direction = py_str(&py(row.get("direction")));
    let amounts = kassiber_custody::components::review::boundary_amounts(&serde_json::json!({
        "amount": number(row.get("amount"))?,
        "fee": number(row.get("fee"))?,
        "direction": direction,
        "amount_includes_fee": crate::views::truthy(row.get("amount_includes_fee")),
    }))
    .map_err(|error| AppError::new("internal_error", error.to_string()))?;
    let field = |key: &str| -> Result<BigInt, AppError> {
        amounts[key]
            .to_string()
            .parse()
            .map_err(|_| AppError::new("internal_error", "invalid msat amount"))
    };
    let movement = field("wallet_movement_msat")?;
    let principal = field("principal_msat")?;
    // An included fee larger than the amount is an invalid leg the custody
    // reader holds; its amounts stay unknown rather than guessed.
    if principal < BigInt::from(0) {
        return Ok(None);
    }
    // As boundary_amounts reads it: only an outbound row leaves the wallet.
    let outbound = kassiber_pytext::lower(kassiber_pytext::strip(&direction)) == "outbound";
    Ok(Some((
        principal,
        if outbound { -movement } else { movement },
    )))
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
/// revision; superseded revisions are history), with their legs and their
/// authored allocations as stored. The compiler may infer further edges and
/// deducts included fees; what stays unclaimed is the issues' unresolved
/// quantity, not a sum computed here. Returns the listed components and how
/// many more there are.
fn components(
    conn: &Connection,
    profile_id: &str,
    txid: &str,
) -> Result<(Vec<Py>, usize), AppError> {
    // `effective`: the component the book's effective membership names for
    // this row; an authored-active revision that conflicts with another is
    // not effective.
    let headers = query(
        conn,
        "SELECT DISTINCT c.id, c.state, c.component_type, c.conservation_mode, c.revision,
                EXISTS (SELECT 1 FROM custody_component_transaction_memberships m
                        WHERE m.profile_id = c.profile_id AND m.component_id = c.id
                          AND m.transaction_id = ?) AS effective
         FROM custody_component_legs l
         JOIN custody_components c ON c.id = l.component_id
         WHERE l.profile_id = ? AND (l.transaction_id = ? OR l.anchor_transaction_id = ?)
           AND c.state != 'superseded'
         ORDER BY c.state, c.revision DESC, c.id",
        &[param(txid), param(profile_id), param(txid), param(txid)],
    )?;
    let omitted = headers.len().saturating_sub(MAX_COMPONENTS);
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
        let end = |leg_id: &Sql| match leg(leg_id) {
            Some(leg) => dict([
                ("role", py(leg.get("role"))),
                ("transaction_id", py(leg.get("transaction_id"))),
            ]),
            None => Py::Null,
        };
        let allocation_rows: Vec<Py> = allocations
            .iter()
            .take(MAX_ALLOCATIONS)
            .map(|allocation| {
                dict([
                    ("source", end(allocation.get("source_leg_id"))),
                    ("sink", end(allocation.get("sink_leg_id"))),
                    (
                        "source_amount_msat",
                        py(allocation.get("source_amount_msat")),
                    ),
                    ("sink_amount_msat", py(allocation.get("sink_amount_msat"))),
                ])
            })
            .collect();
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
            (
                "effective",
                Py::Bool(crate::views::truthy(header.get("effective"))),
            ),
            ("component_type", py(header.get("component_type"))),
            ("conservation_mode", py(header.get("conservation_mode"))),
            ("revision", py(header.get("revision"))),
            ("legs", Py::List(leg_rows)),
            ("leg_count", Py::Int(legs.len().into())),
            (
                "legs_omitted",
                Py::Int(legs.len().saturating_sub(MAX_LEGS).into()),
            ),
            // Not `authored_*`: the assistant's redaction masks `auth` keys.
            ("allocations", Py::List(allocation_rows)),
            ("allocation_count", Py::Int(allocations.len().into())),
            (
                "allocations_omitted",
                Py::Int(allocations.len().saturating_sub(MAX_ALLOCATIONS).into()),
            ),
        ]));
    }
    Ok((out, omitted))
}

/// The effective transfer pairs the row is a leg of (`kassiber_transfers`'
/// current pair reviews, selected through effective component membership),
/// every one of them: a reviewed same-asset link may reuse one side.
fn pairs(conn: &Connection, profile: &Row, txid: &str) -> Result<(Vec<Py>, usize), AppError> {
    let workspace = py_str(&py(profile.get("workspace_id")));
    let profile_id = py_str(&py(profile.get("id")));
    let records = kassiber_transfers::pair_review_records(conn, &workspace, &profile_id)?;
    let mine: Vec<&Py> = records
        .iter()
        .filter(|record| {
            [
                text(get(record, "out_transaction_id")),
                text(get(record, "in_transaction_id")),
            ]
            .iter()
            .any(|id| id.as_deref() == Some(txid))
        })
        .collect();
    let field = |record: &Py, key: &str| get(record, key).cloned().unwrap_or(Py::Null);
    Ok((
        mine.iter()
            .take(MAX_PAIRS)
            .map(|record| {
                dict([
                    ("pair_id", field(record, "id")),
                    ("component_id", field(record, "component_id")),
                    ("out_transaction_id", field(record, "out_transaction_id")),
                    ("in_transaction_id", field(record, "in_transaction_id")),
                    ("kind", field(record, "kind")),
                    ("policy", field(record, "policy")),
                    ("out_amount_msat", field(record, "out_amount_msat")),
                    ("in_amount_msat", field(record, "in_amount_msat")),
                ])
            })
            .collect(),
        mine.len().saturating_sub(MAX_PAIRS),
    ))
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

/// The price step: a reviewed price through the review plan.
fn price_step(txid: &str, version: &Py) -> Py {
    step(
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
        &[
            "operations[].reason",
            "operations[].fiat_rate or operations[].fiat_value",
        ],
        "A reviewed price (from the user or a statement) resolves a missing or unaccepted price.",
    )
}

/// What the next steps read from the explained row.
struct Focus<'a> {
    txid: &'a str,
    item: &'a Py,
    roots: &'a [String],
    compile: &'a Py,
    has_components: bool,
    input_version: &'a Py,
    stale: bool,
}

/// The existing workflows that would resolve the row, in the order to try
/// them. Each names a tool, the arguments already known, the fields the
/// caller must still supply and why it applies. Nothing here is applied.
fn next_steps(row: &Focus<'_>) -> Vec<Py> {
    let txid = row.txid;
    let item = row.item;
    let case = format!("quarantine:{txid}");
    let version = row.input_version.clone();
    let mut steps = Vec::new();
    if row.stale {
        steps.push(step(
            "ui_journals_process",
            dict::<&str>([]),
            &[],
            "The stored journals are not current, so this explanation may be out of date; processing them (with consent) rebuilds the quarantine first.",
        ));
    }
    if !row.roots.is_empty() {
        for root in row.roots {
            steps.push(step(
                "ui_journals_quarantine_explain",
                dict([("transaction", s(root.as_str()))]),
                &[],
                "This row waits on the held rows it names; it clears once each of them is resolved. Explain and resolve them first.",
            ));
        }
        return steps;
    }
    if !matches!(row.compile, Py::Null) {
        let component = get(row.compile, "component_id")
            .cloned()
            .unwrap_or(Py::Null);
        steps.push(step(
            "ui_transfers_components_plan",
            dict([
                ("action", s("revise")),
                ("component_id", component),
                // A revision is saved as a draft unless it is activated; the
                // failed revision would stay in effect.
                ("activate", Py::Bool(true)),
            ]),
            &["spec"],
            "The authored component does not compile into quantity claims (see custody.compile_failure.rule). Revise it so its legs and allocations cover the row, preview the plan, then apply it with consent.",
        ));
    }
    let wallet_label = get(item, "wallet").cloned().unwrap_or(Py::Null);
    let inbound = text(get(item, "direction"))
        .is_some_and(|direction| kassiber_pytext::lower(&direction) == "inbound");
    let mut priced = false;
    // One sync per wallet, whichever actions ask for it.
    let mut synced: Vec<String> = Vec::new();
    let mut seen: Vec<(String, String)> = Vec::new();
    let actions = match get(item, "actions") {
        Some(Py::List(actions)) => actions.clone(),
        _ => Vec::new(),
    };
    for action in &actions {
        let kind = text(get(action, "kind")).unwrap_or_default();
        // One step per action and target: two missing wallets are two syncs.
        let target = ["wallet_id", "gap_id", "pair_id"]
            .iter()
            .find_map(|key| get(action, key).map(py_str))
            .unwrap_or_default();
        if seen.contains(&(kind.clone(), target.clone())) {
            continue;
        }
        seen.push((kind.clone(), target));
        let field = |key: &str| get(action, key).cloned().unwrap_or(Py::Null);
        match kind.as_str() {
            "classify_shared_residual" => {
                if let Some(txid) = get(item, "detail").and_then(|d| text(get(d, "txid"))) {
                    let operation = dict([
                        ("type", s("shared_residual_classification")),
                        ("txids", Py::List(vec![s(txid)])),
                    ]);
                    steps.push(step(
                        "ui_review_plan",
                        dict([
                            ("operations", Py::List(vec![operation])),
                            ("expected_input_version", version.clone()),
                        ]),
                        &["operations[].classification", "operations[].reason"],
                        "Ask the owner what the difference covered. For external_payment or service_fee, give the amount paid as an exact amount_msat string. The rest is the mining fee. A suggested network_fee always needs confirmation. An external_loss resolves custody but leaves a non_sale_disposal_kind tax hold for separate review.",
                    ));
                }
            }
            "set_price" if !priced => {
                priced = true;
                steps.push(price_step(txid, &version));
            }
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
                    &[
                        "operations[].action",
                        "operations[].reason",
                        "operations[].classification (for classify_residual)",
                    ],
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
                &[],
                match kind.as_str() {
                    "connect_wallet" => "The other side is in a wallet the book does not have; the user connects it in the desktop (an explanation is optional).",
                    "import_history" => "The wallet's history is incomplete; the user imports the missing history (an explanation is optional).",
                    _ => "The user attaches the evidence that shows what happened (an explanation is optional).",
                },
            )),
            "sync_wallet" => {
                let wallet = field("wallet_label");
                if !synced.contains(&py_str(&wallet)) {
                    synced.push(py_str(&wallet));
                    steps.push(step(
                        "ui_wallets_sync",
                        dict([("wallet", wallet)]),
                        &[],
                        "The wallet's synced history may be missing the counterpart; a sync contacts its backend and needs the user's consent.",
                    ));
                }
            }
            "review_pair" | "pair_transfer" | "restore_pairing" => steps.push(step(
                "ui_review_cases",
                dict::<&str>([]),
                &[],
                "Read the case's supported operations and pair evidence; a pair, unpair or restored pairing is planned through ui_review_plan.",
            )),
            // A kind override describes inbound rows only.
            "classify" if inbound => steps.push(step(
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
            "wait_for_confirmation" if !synced.contains(&py_str(&wallet_label)) => {
                synced.push(py_str(&wallet_label));
                steps.push(step(
                    "ui_wallets_sync",
                    dict([("wallet", wallet_label.clone())]),
                    &[],
                    "The transaction is unconfirmed; it resolves once a later sync of its wallet sees it confirmed.",
                ));
            }
            _ => {}
        }
    }
    let reason = text(get(item, "reason")).unwrap_or_default();
    // As the review case offers it: any price reason takes a reviewed price.
    if reason.contains("price") && !priced {
        steps.push(price_step(txid, &version));
    }
    if matches!(row.compile, Py::Null)
        && reason == "custody_quantity_unresolved"
        && !row.has_components
    {
        steps.push(step(
            "ui_transfers_components_plan",
            dict([("action", s("create"))]),
            &["components"],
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
    // One read snapshot: the explanation, the issues, the postings and the
    // input version a later plan binds to all come from the same book state.
    let _read = if conn.is_autocommit() {
        Some(conn.unchecked_transaction().map_err(sql_error)?)
    } else {
        None
    };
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
        .with_hint("Only transactions held during journal processing are quarantined; ui_journals_quarantine lists them. A row only a plan's after-effects hold is not quarantined yet.")
    })?;
    // The row and the rows waiting on it, without explaining every other
    // held row of the book.
    let page = review_focus(conn, profile, &txid)?;
    let item = page
        .iter()
        .find(|item| text(get(item, "transaction_id")).as_deref() == Some(txid.as_str()))
        .cloned()
        .ok_or_else(|| AppError::new("not_found", "The quarantined row was not found"))?;
    let detail = parse_detail(row.get("detail_json"));
    // Every held row this one waits on: the earliest root the quarantine
    // review names, and every other held row its detail names.
    let mut roots: Vec<String> = get(&item, "root")
        .and_then(|root| text(get(root, "transaction_id")))
        .into_iter()
        .collect();
    let held: std::collections::BTreeSet<String> = query(
        conn,
        "SELECT transaction_id FROM journal_quarantines WHERE profile_id = ?",
        &[param(&profile_id)],
    )?
    .iter()
    .map(|row| py_str(&py(row.get("transaction_id"))))
    .collect();
    if get(&item, "is_downstream") == Some(&Py::Bool(true)) {
        for key in ["root_transaction_ids", "blocked_by_transaction_ids"] {
            if let Some(Py::List(ids)) = get(&detail, key) {
                for id in ids.iter().filter_map(|id| text(Some(id))) {
                    if id != txid && held.contains(&id) && !roots.contains(&id) {
                        roots.push(id);
                    }
                }
            }
        }
    }
    let dependents: Vec<&Py> = page
        .iter()
        .filter(|other| {
            text(get(other, "transaction_id")).as_deref() != Some(txid.as_str())
                && (get(other, "root")
                    .and_then(|root| text(get(root, "transaction_id")))
                    .as_deref()
                    == Some(txid.as_str())
                    || get(other, "detail").is_some_and(|detail| names_root(detail, &txid)))
        })
        .collect();
    let issues = issues(conn, &profile_id, &txid, &detail)?;
    let compile = compile_failure(&issues);
    let (components, components_omitted) = components(conn, &profile_id, &txid)?;
    let (pairs, pairs_omitted) = pairs(conn, profile, &txid)?;
    let mut unresolved_total = BigInt::from(0);
    let unresolved: Vec<&Py> = issues
        .iter()
        .filter(|issue| {
            text(get(issue, "state"))
                .is_some_and(|state| UNRESOLVED_STATES.contains(&state.as_str()))
        })
        .collect();
    for issue in &unresolved {
        if let Some(Py::Int(amount)) = get(issue, "amount_msat") {
            unresolved_total += amount.clone();
        }
    }
    let slices: Vec<Py> = unresolved
        .iter()
        .take(MAX_SLICES)
        .map(|issue| {
            let field = |key: &str| get(issue, key).cloned().unwrap_or(Py::Null);
            dict([
                ("issue_id", field("issue_id")),
                ("state", field("state")),
                ("reason", field("reason")),
                ("amount_msat", field("amount_msat")),
            ])
        })
        .collect();
    let amounts = boundary(&row)?;
    // What the book actually posted for this row to its own wallet and
    // asset: a price or tax hold can still carry a wallet posting; a
    // custody hold carries none. Another wallet's posting anchored on the
    // same row (a channel close's synthetic leg) is not this wallet's.
    let posted = query(
        conn,
        "SELECT COALESCE(SUM(p.amount_msat), 0) AS posted
         FROM journal_quantity_postings p JOIN transactions t ON t.id = p.transaction_id
         WHERE p.profile_id = ? AND p.transaction_id = ? AND p.location_kind = 'wallet'
           AND p.location_id = t.wallet_id AND p.asset = t.asset",
        &[param(&profile_id), param(&txid)],
    )?
    .into_iter()
    .next()
    .map_or(Ok(BigInt::from(0)), |row| int(row.get("posted")))?;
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
    let next = next_steps(&Focus {
        txid: &txid,
        item: &item,
        roots: &roots,
        compile: &compile,
        has_components: !components.is_empty(),
        input_version: &input_version,
        stale,
    });
    let counted = posted != BigInt::from(0);
    let (principal, effect, left_out) = match amounts {
        Some((principal, effect)) => {
            let left_out = effect.clone() - posted.clone();
            (int_py(principal), int_py(effect), int_py(left_out))
        }
        None => (Py::Null, Py::Null, Py::Null),
    };
    let steps_omitted = next.len().saturating_sub(MAX_STEPS);
    let next: Vec<Py> = next.into_iter().take(MAX_STEPS).collect();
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
                ("wallet_msat", effect.clone()),
                ("posted_msat", int_py(posted)),
                ("left_out_msat", left_out),
                ("counted_in_book_balance", Py::Bool(counted)),
                ("amounts_invalid", Py::Bool(matches!(effect, Py::Null))),
                (
                    "note",
                    s(if matches!(effect, Py::Null) {
                        "The row's included fee exceeds its amount: an invalid leg the custody reader holds. Its movement is unknown, not computed."
                    } else if counted {
                        "The book posted this row to its wallet despite the hold (a price or tax hold keeps the quantity); left_out_msat is what its balance still lacks."
                    } else {
                        "The book posted nothing for this row: its wallet's book balance leaves wallet_msat out until the row is resolved."
                    }),
                ),
            ]),
        ),
        ("root", field("root")),
        (
            "roots",
            Py::List(roots.iter().map(|root| s(root.as_str())).collect()),
        ),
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
                                let field =
                                    |key: &str| get(other, key).cloned().unwrap_or(Py::Null);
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
                ("pairs", Py::List(pairs)),
                ("pairs_omitted", Py::Int(pairs_omitted.into())),
                ("components", Py::List(components)),
                ("components_omitted", Py::Int(components_omitted.into())),
                ("principal_msat", principal),
                (
                    "unresolved",
                    dict([
                        ("total_msat", int_py(unresolved_total)),
                        ("slice_count", Py::Int(unresolved.len().into())),
                        ("slices", Py::List(slices)),
                        (
                            "slices_omitted",
                            Py::Int(unresolved.len().saturating_sub(MAX_SLICES).into()),
                        ),
                    ]),
                ),
                ("compile_failure", compile),
                (
                    "issues",
                    Py::List(issues.iter().take(MAX_ISSUES).cloned().collect()),
                ),
                ("issue_count", Py::Int(issues.len().into())),
                (
                    "issues_omitted",
                    Py::Int(issues.len().saturating_sub(MAX_ISSUES).into()),
                ),
            ]),
        ),
        ("next_steps", Py::List(next)),
        ("next_steps_omitted", Py::Int(steps_omitted.into())),
        (
            "journals",
            dict([("input_version", input_version), ("freshness", freshness)]),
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
 ('iss-other','ws','q','unresolved_quantity','custody_suspense','BTC',5000,'2025-03-01T00:00:00Z','["close","qrow"]','unclaimed_source_residual','{}','2025'),
 ('iss-candidate','ws','p','unresolved_quantity','custody_candidate','BTC',777,'2025-03-01T00:00:00Z','["close"]','legacy_candidate','{}','2025');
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
        assert_eq!(
            at(&payload, &["custody", "principal_msat"]),
            &Py::Int(63_968_000.into())
        );
        // A custody hold posts nothing to the wallet.
        assert_eq!(
            at(&payload, &["balance_effect", "counted_in_book_balance"]),
            &Py::Bool(false)
        );
        assert_eq!(
            at(&payload, &["balance_effect", "left_out_msat"]),
            &Py::Int((-63_968_000).into())
        );
        // A legacy candidate issue is listed but not counted.
        assert!(json(at(&payload, &["custody", "issues"])).contains("iss-candidate"));
        assert_eq!(
            at(&payload, &["custody", "unresolved", "slice_count"]),
            &Py::Int(2.into())
        );
        let components = json(at(&payload, &["custody", "components"]));
        assert!(components.contains("\"allocations\":[]"), "{components}");
        assert!(!components.contains("auth"), "{components}");
        assert!(
            components.contains("\"role\":\"destination\""),
            "{components}"
        );
        assert_eq!(at(&payload, &["dependents", "count"]), &Py::Int(1.into()));
        assert!(json(at(&payload, &["dependents", "rows"])).contains("\"later\""));
        let steps = json(at(&payload, &["next_steps"]));
        assert!(
            steps.starts_with(r#"[{"arguments":{"action":"revise","activate":true,"component_id":"cmp-1"},"required":["spec"]"#),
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
    fn a_price_hold_reports_its_posting_and_the_shared_principal() {
        let conn = book();
        conn.execute_batch(
            "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,fee,amount_includes_fee,created_at)
               VALUES('unpriced','ws','p','cold','unpriced','2025-05-01T00:00:00Z','outbound','BTC',1000,10,1,'2025');
             INSERT INTO journal_quarantines(transaction_id,workspace_id,profile_id,reason,detail_json,created_at)
               VALUES('unpriced','ws','p','missing_spot_price','{}','2025');
             INSERT INTO journal_quantity_postings(posting_id,workspace_id,profile_id,transaction_id,occurred_at,asset,location_kind,location_id,amount_msat,state,created_at)
               VALUES('observed:unpriced','ws','p','unpriced','2025-05-01T00:00:00Z','BTC','wallet','cold',-1000,'booked','2025');",
        )
        .unwrap();
        let payload = explain(&conn, "unpriced").unwrap();
        // The amount includes the fee: 990 msat principal, a 1,000 msat debit.
        assert_eq!(
            at(&payload, &["custody", "principal_msat"]),
            &Py::Int(990.into())
        );
        assert_eq!(
            at(&payload, &["balance_effect", "wallet_msat"]),
            &Py::Int((-1000).into())
        );
        assert_eq!(
            at(&payload, &["balance_effect", "counted_in_book_balance"]),
            &Py::Bool(true)
        );
        assert_eq!(
            at(&payload, &["balance_effect", "left_out_msat"]),
            &Py::Int(0.into())
        );
        // One price step, though both the action and the reason ask for it.
        let steps = json(at(&payload, &["next_steps"]));
        assert_eq!(steps.matches("price_override").count(), 1, "{steps}");
    }

    #[test]
    fn every_root_is_named_and_invalid_amounts_stay_unknown() {
        let conn = book();
        conn.execute_batch(
            "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,fee,amount_includes_fee,created_at) VALUES
               ('second','ws','p','cold','second','2025-03-20T00:00:00Z','outbound','BTC',100,150,1,'2025'),
               ('both','ws','p','cold','both','2025-05-01T00:00:00Z','outbound','BTC',1000,0,0,'2025');
             INSERT INTO journal_quarantines(transaction_id,workspace_id,profile_id,reason,detail_json,created_at) VALUES
               ('second','ws','p','missing_spot_price','{}','2025'),
               ('both','ws','p','transfer_pair_dependency_blocked','{\"blocked_by_transaction_ids\":[\"close\",\"second\"]}','2025');
             -- Another wallet's posting anchored on 'second' is not its own.
             INSERT INTO journal_quantity_postings(posting_id,workspace_id,profile_id,transaction_id,occurred_at,asset,location_kind,location_id,amount_msat,state,created_at)
               VALUES('decision:x','ws','p','second','2025-03-20T00:00:00Z','BTC','wallet','ln',-77,'booked','2025');",
        )
        .unwrap();
        let payload = explain(&conn, "both").unwrap();
        assert_eq!(
            at(&payload, &["roots"]),
            &Py::List(vec![s("close"), s("second")])
        );
        let steps = json(at(&payload, &["next_steps"]));
        assert_eq!(
            steps.matches("ui_journals_quarantine_explain").count(),
            2,
            "{steps}"
        );
        // The later root lists the row among its dependents too.
        let second = explain(&conn, "second").unwrap();
        assert!(json(at(&second, &["dependents", "rows"])).contains("\"both\""));
        // An included fee larger than the amount: amounts unknown.
        assert_eq!(
            at(&second, &["balance_effect", "amounts_invalid"]),
            &Py::Bool(true)
        );
        assert_eq!(at(&second, &["custody", "principal_msat"]), &Py::Null);
        assert_eq!(
            at(&second, &["balance_effect", "posted_msat"]),
            &Py::Int(0.into())
        );
    }

    #[test]
    fn components_beyond_the_bound_are_counted() {
        let conn = book();
        for n in 2..=7 {
            conn.execute_batch(&format!(
                "INSERT INTO custody_components(id,lineage_id,workspace_id,profile_id,revision,component_type,state,created_at)
                   VALUES('cmp-{n}','lin-{n}','ws','p',1,'channel_close','draft','2025');
                 INSERT INTO custody_component_legs(id,component_id,workspace_id,profile_id,ordinal,role,rail,asset,exposure,conservation_unit,amount_msat,transaction_id,anchor_transaction_id,wallet_id,created_at)
                   VALUES('leg-{n}','cmp-{n}','ws','p',0,'source','lightning','BTC','btc','msat',1,'close','close','ln','2025');"
            ))
            .unwrap();
        }
        let payload = explain(&conn, "close").unwrap();
        let Py::List(listed) = at(&payload, &["custody", "components"]) else {
            panic!()
        };
        assert_eq!(listed.len(), MAX_COMPONENTS);
        assert_eq!(
            at(&payload, &["custody", "components_omitted"]),
            &Py::Int(2.into())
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
                "This row waits on the held rows it names; it clears once each of them is resolved. Explain and resolve them first.",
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
