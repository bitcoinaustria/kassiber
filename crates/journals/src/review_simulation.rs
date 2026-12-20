use crate::review_workflow::Error;
use crate::JournalState;
use kassiber_custody::codec;
use kassiber_envelope::{dict, get, s, set, AppError};
use kassiber_pyjson::{PyStr, Value};
use kassiber_store::rusqlite::Connection;
use kassiber_transactions::metadata::{self, Command, GroupedUpdate, PricingUpdate};
use kassiber_transfers::review_support::sql;
use kassiber_transfers::review_support::{text, value};
use kassiber_transfers::shared_answers::{self, Answer};
use kassiber_transfers::{review_cases, review_operations, review_support, Scope, Sources};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const COARSE_PRICE_REASON: &str = "pricing_review_required";

#[derive(Clone, Default)]
pub(crate) struct Cases {
    quarantined: BTreeSet<String>,
    /// Held because a coarse price waits for the owner.
    coarse_review: BTreeSet<String>,
    suspense_components: BTreeSet<String>,
    shared: BTreeMap<String, serde_json::Value>,
}

impl Cases {
    pub(crate) fn from_state(state: &JournalState<'_>) -> Self {
        Self {
            shared: state
                .quarantines
                .iter()
                .filter(|row| row.reason == "shared_transaction_residual_unclassified")
                .filter_map(|row| {
                    let question: serde_json::Value =
                        serde_json::from_str(&row.detail_json).ok()?;
                    Some((question["txid"].as_str()?.to_owned(), question))
                })
                .collect(),
            quarantined: state
                .quarantines
                .iter()
                .map(|row| codec::pystr(&row.transaction_id))
                .collect(),
            coarse_review: state
                .quarantines
                .iter()
                .filter(|row| row.reason == COARSE_PRICE_REASON)
                .map(|row| codec::pystr(&row.transaction_id))
                .collect(),
            suspense_components: state.custody_quantity["projection"]["decisions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|row| {
                    row["state"] == "custody_suspense"
                        && row["reason"] == "reviewed_residual_suspense"
                })
                .filter_map(|row| {
                    row["component_id"]
                        .as_str()
                        .filter(|id| !id.is_empty())
                        .map(str::to_owned)
                })
                .collect(),
        }
    }

    fn holds_suspense(&self, pair: &Value) -> bool {
        ["out_transaction_id", "in_transaction_id"]
            .iter()
            .any(|key| self.quarantined.contains(&text(pair, key)))
            && self
                .suspense_components
                .contains(&text(pair, "component_id"))
    }
}

/// The cases a batch starts from, built only when an operation needs them. A
/// plan builds them on its own copy of the book while the operations apply
/// to another; apply has them already.
pub(crate) struct Before<'a> {
    pending: Option<Box<dyn FnOnce() -> Result<Cases, Error> + 'a>>,
    cases: Option<Cases>,
}

impl<'a> Before<'a> {
    pub(crate) fn ready(cases: Cases) -> Self {
        Self {
            pending: None,
            cases: Some(cases),
        }
    }

    pub(crate) fn later(build: impl FnOnce() -> Result<Cases, Error> + 'a) -> Self {
        Self {
            pending: Some(Box::new(build)),
            cases: None,
        }
    }

    fn get(&mut self) -> Result<&Cases, Error> {
        if let Some(build) = self.pending.take() {
            self.cases = Some(build()?);
        }
        Ok(self
            .cases
            .as_ref()
            .expect("the batch's starting cases are built once"))
    }
}

struct Baseline {
    pairs: BTreeMap<PyStr, Value>,
    fingerprints: BTreeMap<PyStr, String>,
}

fn exact_text(row: &Value, key: &str) -> PyStr {
    match get(row, key) {
        Some(Value::Str(raw)) => raw.clone(),
        _ => PyStr::new(),
    }
}

impl Baseline {
    fn read(
        conn: &Connection,
        scope: &Scope<'_>,
        unpaired: &BTreeSet<PyStr>,
    ) -> Result<Self, Error> {
        let pairs: BTreeMap<_, _> = review_cases::current_pairs(conn, scope)?
            .into_iter()
            .map(|pair| (exact_text(&pair, "id"), pair))
            .collect();
        let fingerprints = unpaired
            .iter()
            .filter_map(|id| pairs.get(id).map(|pair| (id, pair)))
            .map(|(id, pair)| Ok((id.clone(), review_cases::pair_fingerprint(conn, pair)?)))
            .collect::<Result<_, AppError>>()?;
        Ok(Self {
            pairs,
            fingerprints,
        })
    }

    fn confirmed(&self, operation: &Value) -> Result<&Value, Error> {
        let id = exact_text(operation, "pair_id");
        let pair = self
            .pairs
            .get(&id)
            .ok_or_else(|| AppError::new("not_found", "Review pair was not found"))?;
        if self.fingerprints.get(&id).map(|print| s(print.as_str()))
            != get(operation, "expected_fingerprint").cloned()
        {
            return Err(AppError::new(
                "review_case_changed",
                "Review pair changed since it was confirmed; inspect it again",
            )
            .into());
        }
        Ok(pair)
    }
}

fn metadata_operation(
    conn: &Connection,
    scope: &Scope<'_>,
    operation: &Value,
    before: &mut Before<'_>,
    source: &str,
) -> Result<Value, Error> {
    let raw_id = value(operation, "transaction_id");
    let bound_id = review_support::reference_bind(&raw_id, 1)?;
    let tx = sql::rows(
        conn,
        "SELECT * FROM transactions WHERE id=? AND profile_id=?",
        kassiber_store::rusqlite::params![bound_id, scope.profile_id],
    )?
    .into_iter()
    .next()
    .ok_or_else(|| AppError::new("not_found", "Review transaction was not found"))?;
    let id = text(&tx, "id");
    let kind = text(operation, "type");
    let mut update = GroupedUpdate {
        transaction: id.clone(),
        reason: match get(operation, "reason") {
            Some(Value::Str(reason)) => Some(reason.clone()),
            _ => None,
        },
        source: if source == "user" { "gui" } else { source }.into(),
        ..Default::default()
    };
    if kind == "kind_override" {
        if value(&tx, "direction") != s("inbound") {
            return Err(AppError::new(
                "validation",
                "Acquisition review requires an inbound transaction",
            )
            .into());
        }
        if !sql::rows(conn, "SELECT 1 FROM custody_component_legs leg JOIN custody_components component ON component.id=leg.component_id WHERE component.profile_id=? AND component.state='active' AND COALESCE(leg.anchor_transaction_id,leg.transaction_id)=? LIMIT 1", [scope.profile_id, &id])?.is_empty() {
            return Err(AppError::new("acquisition_custody_review_required", "This transaction belongs to an active custody review")
                .with_hint("Reopen or supersede that custody interpretation before classifying the acquisition.").into());
        }
        update.kind = Some(value(operation, "kind"));
    } else {
        if !before.get()?.quarantined.contains(&id) {
            return Err(AppError::new(
                "review_case_changed",
                "Review transaction is not quarantined",
            )
            .into());
        }
        match kind.as_str() {
            "exclude" => update.excluded = Some(Value::Bool(true)),
            "price_override" => {
                // A reviewed price is in the book's currency, which the
                // journals read it in, whatever an unpriced row was imported with.
                let book = sql::rows(
                    conn,
                    "SELECT fiat_currency FROM profiles WHERE id=?",
                    [scope.profile_id],
                )?;
                let pricing = PricingUpdate {
                    fiat_currency: book
                        .first()
                        .map_or(Value::Null, |row| value(row, "fiat_currency")),
                    fiat_rate: value(operation, "fiat_rate"),
                    fiat_value: value(operation, "fiat_value"),
                    source_kind: s("manual_override"),
                    quality: s("exact"),
                    method: s("quarantine_price_override"),
                    ..Default::default()
                };
                if value(&tx, "amount") != Value::Int(0.into())
                    && get(operation, "fiat_value").is_some_and(|v| {
                        kassiber_pydecimal::finite_price(&kassiber_envelope::py_str(v))
                            .is_ok_and(|n| n.is_zero())
                    })
                {
                    return Err(AppError::new(
                        "validation",
                        "Fiat rate must be positive and finite",
                    )
                    .into());
                }
                update.pricing = Some(pricing);
            }
            _ => unreachable!("normalized metadata operation"),
        }
    }
    let updated = metadata::execute(
        conn,
        &kassiber_transactions::Scope {
            workspace_id: scope.workspace_id,
            profile_id: scope.profile_id,
        },
        &Command::Update(Box::new(update)),
    )?;
    Ok(dict([
        ("transaction_id", s(id)),
        ("history_event_id", value(&updated, "history_event_id")),
        ("updated", value(&updated, "updated")),
    ]))
}

fn current_version(conn: &Connection, scope: &Scope<'_>) -> Result<i64, Error> {
    let row = sql::rows(
        conn,
        "SELECT journal_input_version FROM profiles WHERE id=?",
        [scope.profile_id],
    )?
    .into_iter()
    .next()
    .ok_or_else(|| AppError::new("not_found", "Review profile was not found"))?;
    Ok(review_support::input_version(&row))
}

/// `_msat.msat_to_btc` formatted as Python's `format(..., "f")`: the quotient
/// at the 32-digit context, in fixed notation.
fn btc_text(msat: &Value) -> Result<String, Error> {
    use kassiber_pydecimal::{Context, Decimal, Rounding};
    let arithmetic = |error: kassiber_pydecimal::DecimalError| {
        AppError::new("internal_error", error.to_string())
    };
    let amount: Decimal = kassiber_envelope::py_str(msat)
        .parse()
        .map_err(|_| AppError::new("internal_error", "invalid msat amount"))?;
    let btc = amount
        .div(
            &Decimal::from(100_000_000_000_i64),
            &Context::new(32, Rounding::HalfEven),
        )
        .map_err(arithmetic)?;
    Ok(btc.to_fixed_string().map_err(arithmetic)?)
}

/// Pair creation and candidate dismissal or its undo, over the existing
/// services; custody-gap actions through the gap review.
fn term_operation(
    conn: &Connection,
    scope: &Scope<'_>,
    operation: &Value,
    sources: &dyn Sources,
    source: &str,
) -> Result<Value, Error> {
    let kind = text(operation, "type");
    if kind == "custody_gap" {
        let mut request = dict([
            ("action", value(operation, "action")),
            ("gap_id", value(operation, "gap_id")),
            ("reason", value(operation, "reason")),
            (
                "expected_input_version",
                current_version(conn, scope)?.into(),
            ),
            ("authored_source", s(source)),
        ]);
        if let Some(classification) = get(operation, "classification") {
            set(&mut request, "classification", classification.clone());
        }
        return Ok(kassiber_transfers::execute_with_sources(
            conn,
            scope,
            "transfers.gaps.apply",
            &request,
            sources,
        )?);
    }
    let mut legs = Vec::new();
    for key in ["out_transaction_id", "in_transaction_id"] {
        legs.push(
            sql::rows(
                conn,
                "SELECT * FROM transactions WHERE id=? AND profile_id=?",
                kassiber_store::rusqlite::params![
                    review_support::reference_bind(&value(operation, key), 1)?,
                    scope.profile_id
                ],
            )?
            .into_iter()
            .next(),
        );
    }
    let (Some(out_row), Some(in_row)) = (legs[0].take(), legs[1].take()) else {
        return Err(AppError::new("not_found", "Review transaction was not found").into());
    };
    let ids = Value::List(vec![value(&out_row, "id"), value(&in_row, "id")]);
    let legs = |extra: &[(&str, Value)]| {
        let mut args = dict([
            ("tx_out", value(&out_row, "id")),
            ("tx_in", value(&in_row, "id")),
        ]);
        for (key, item) in extra {
            set(&mut args, key, item.clone());
        }
        args
    };
    match kind.as_str() {
        "undismiss_pair" => {
            let removed = kassiber_transfers::execute_with_sources(
                conn,
                scope,
                "transfers.dismissals.delete",
                &legs(&[]),
                sources,
            )?;
            Ok(dict([
                ("dismissal_id", value(&removed, "deleted")),
                ("transaction_ids", ids),
            ]))
        }
        "dismiss_pair" => {
            let row = kassiber_transfers::execute_with_sources(
                conn,
                scope,
                "transfers.dismiss",
                &legs(&[
                    ("reason", value(operation, "reason")),
                    (
                        "expires_in_days",
                        get(operation, "expires_in_days")
                            .cloned()
                            .unwrap_or(90.into()),
                    ),
                ]),
                sources,
            )?;
            Ok(dict([
                ("dismissal_id", value(&row, "id")),
                ("transaction_ids", ids),
                ("expires_at", value(&row, "expires_at")),
            ]))
        }
        _ => {
            if value(&out_row, "direction") != s("outbound")
                || value(&in_row, "direction") != s("inbound")
            {
                return Err(AppError::new(
                    "validation",
                    "Pair review requires an outbound and an inbound transaction",
                )
                .into());
            }
            let amount = match get(operation, "out_amount_msat") {
                Some(msat) => s(btc_text(msat)?),
                None => Value::Null,
            };
            let pair = kassiber_transfers::execute_with_sources(
                conn,
                scope,
                "transfers.pair",
                &legs(&[
                    (
                        "kind",
                        get(operation, "pair_kind")
                            .cloned()
                            .unwrap_or_else(|| s("manual")),
                    ),
                    ("policy", value(operation, "policy")),
                    ("notes", value(operation, "reason")),
                    ("out_amount", amount),
                    ("residual", value(operation, "residual")),
                    ("authored_source", s(source)),
                ]),
                sources,
            )?;
            Ok(dict([
                ("pair_id", value(&pair, "id")),
                ("transaction_ids", ids),
                ("kind", value(&pair, "kind")),
                ("policy", value(&pair, "policy")),
            ]))
        }
    }
}

/// Held transactions whose own coarse price waits for the owner. A transfer's
/// other leg held for the same reason has no coarse price of its own to
/// accept; it clears when the priced leg is accepted.
fn coarse_price_cases(
    conn: &Connection,
    scope: &Scope<'_>,
    cases: &Cases,
) -> Result<Vec<String>, Error> {
    let coarse: BTreeSet<String> = sql::rows(
        conn,
        "SELECT id FROM transactions WHERE profile_id=? AND pricing_quality=?",
        [scope.profile_id, "coarse_fallback"],
    )?
    .iter()
    .map(|row| text(row, "id"))
    .collect();
    Ok(cases
        .coarse_review
        .iter()
        .filter(|id| coarse.contains(*id))
        .cloned()
        .collect())
}

fn accept_coarse_prices(
    conn: &Connection,
    scope: &Scope<'_>,
    operation: &mut Value,
    cases: &Cases,
    resolve: bool,
    source: &str,
) -> Result<Value, Error> {
    if resolve && get(operation, "transaction_ids").is_none() {
        let ids = coarse_price_cases(conn, scope, cases)?;
        if ids.is_empty() {
            return Err(AppError::new(
                "review_case_changed",
                "No transaction waits on a coarse price review",
            )
            .into());
        }
        if ids.len() > review_operations::MAX_ACCEPTED_PRICES {
            return Err(AppError::new(
                "validation",
                format!(
                    "More than {} coarse prices wait; name them in batches",
                    review_operations::MAX_ACCEPTED_PRICES
                ),
            )
            .into());
        }
        set(
            operation,
            "transaction_ids",
            Value::List(ids.into_iter().map(s).collect()),
        );
    }
    let Some(Value::List(named)) = get(operation, "transaction_ids").cloned() else {
        return Err(AppError::new(
            "review_artifact_invalid",
            "accept_coarse_prices must name its transactions",
        )
        .into());
    };
    let coarse: BTreeSet<String> = coarse_price_cases(conn, scope, cases)?
        .into_iter()
        .collect();
    let missing: Vec<Value> = named
        .iter()
        .filter(|id| !coarse.contains(&kassiber_envelope::py_str(id)))
        .take(20)
        .cloned()
        .collect();
    if !missing.is_empty() {
        return Err(AppError::new(
            "review_case_changed",
            "A named transaction no longer waits on a coarse price review",
        )
        .with_details(dict([("transaction_ids", Value::List(missing))]))
        .into());
    }
    for id in &named {
        metadata::execute(
            conn,
            &kassiber_transactions::Scope {
                workspace_id: scope.workspace_id,
                profile_id: scope.profile_id,
            },
            &Command::Update(Box::new(GroupedUpdate {
                transaction: kassiber_envelope::py_str(id),
                accept_coarse_price: true,
                reason: match get(operation, "reason") {
                    Some(Value::Str(reason)) => Some(reason.clone()),
                    _ => None,
                },
                source: if source == "user" { "gui" } else { source }.into(),
                ..Default::default()
            })),
        )?;
    }
    Ok(dict([
        ("transaction_ids", Value::List(named.clone())),
        ("accepted", named.len().into()),
    ]))
}

/// Every leg comes from the current journal build. Neither the original
/// proposal nor an AI-authored artifact supplies ownership or a fee total.
fn shared_operation(
    conn: &Connection,
    scope: &Scope<'_>,
    operation: &Value,
    cases: &Cases,
    sources: &dyn Sources,
) -> Result<Value, Error> {
    let lock =
        kassiber_store::WriteLock::begin(conn, "review_shared_answers").map_err(sql::error)?;
    let Some(Value::List(txids)) = get(operation, "txids") else {
        unreachable!("normalized txids")
    };
    let undo = text(operation, "type") == "undo_shared_residual";
    let mut ids = Vec::new();
    let mut revisions = Vec::new();
    let mut group = None;
    for selected in txids {
        let txid = kassiber_envelope::py_str(selected);
        let record = if undo {
            shared_answers::undo(&lock, scope, &txid, sources)?
        } else {
            let changed = || {
                AppError::new("review_case_changed",
                "The shared transaction no longer has this question. Review the current cases again.")
            };
            let question = cases.shared.get(&txid).ok_or_else(changed)?;
            let key = question["group_key"].as_str().ok_or_else(changed)?;
            if group.replace(key).is_some_and(|prior| prior != key) {
                return Err(AppError::new(
                    "validation",
                    "Batch only shared transactions with the same wallet group",
                )
                .into());
            }
            let outpoints = |name: &str| {
                question[name]
                    .as_array()
                    .ok_or_else(changed)?
                    .iter()
                    .map(|v| v.as_str().map(str::to_owned).ok_or_else(changed))
                    .collect::<Result<Vec<_>, AppError>>()
            };
            let answer = Answer {
                txid: txid.clone(),
                own_inputs: outpoints("own_inputs")?,
                own_outputs: outpoints("own_outputs")?,
                residual_msat: question["residual_msat"].as_i64().ok_or_else(changed)?,
                total_fee_msat: question["total_fee_msat"].as_i64(),
                classification: text(operation, "classification"),
                payment_msat: text(operation, "amount_msat").parse().ok(),
                note: Some(text(operation, "reason")),
            };
            shared_answers::append(&lock, scope, &answer, sources)?
        };
        revisions.push(dict([
            ("txid", s(txid.as_str())),
            (
                "revision",
                record["revision"]
                    .as_i64()
                    .ok_or_else(|| {
                        AppError::new("internal_error", "Invalid shared answer revision")
                    })?
                    .into(),
            ),
        ]));
        for row in sql::rows(
            &lock,
            "SELECT id,external_id FROM transactions WHERE profile_id=?
             AND instr(lower(external_id),?)>0 ORDER BY id",
            [scope.profile_id, txid.as_str()],
        )? {
            if kassiber_pytext::strip(&text(&row, "external_id")).eq_ignore_ascii_case(&txid) {
                ids.push(value(&row, "id"));
            }
        }
    }
    lock.commit().map_err(sql::error)?;
    Ok(dict([
        ("transaction_ids", Value::List(ids)),
        ("revisions", Value::List(revisions)),
    ]))
}

/// Apply normalized operations in order. With `resolve_acceptance` (planning)
/// an `accept_coarse_prices` that names no transaction is filled in place
/// with the current cases, so the artifact names each one. `before` holds the
/// cases the batch starts from; `rebuild` replaces them once earlier
/// operations changed the book.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply(
    conn: &Connection,
    scope: &Scope<'_>,
    operations: &mut [Value],
    sources: &dyn Sources,
    source: &str,
    resolve_acceptance: bool,
    mut before: Before<'_>,
    mut rebuild: impl FnMut(&Connection) -> Result<Cases, Error>,
) -> Result<Value, Error> {
    if operations
        .first()
        .is_some_and(|op| matches!(text(op, "type").as_str(), "p2p_trade" | "p2p_retract"))
    {
        return Ok(kassiber_transactions::bank_statements::p2p::apply_batch(
            conn,
            &kassiber_transactions::Scope {
                workspace_id: scope.workspace_id,
                profile_id: scope.profile_id,
            },
            operations,
            source,
        )?);
    }
    // Both the isolated preview and the locked apply run the matcher once on
    // their own snapshot. Never expand a selection to newly arrived matches.
    if operations
        .first()
        .is_some_and(|op| get(op, "exact_match").is_some())
    {
        check_exact_pairs(conn, scope, operations, sources)?;
    }
    let mut rebuilt: Option<Cases> = None;
    let unpaired = operations
        .iter()
        .filter(|op| text(op, "type") == "unpair")
        .map(|op| exact_text(op, "pair_id"))
        .collect();
    let mut baseline = Baseline::read(conn, scope, &unpaired)?;
    for operation in operations.iter() {
        if text(operation, "type") == "unpair"
            && baseline
                .pairs
                .contains_key(&exact_text(operation, "pair_id"))
        {
            baseline.confirmed(operation)?;
        }
    }
    let mut changed = false;
    let mut results = Vec::new();
    for (index, operation) in operations.iter_mut().enumerate() {
        let kind = text(operation, "type");
        let result = match kind.as_str() {
            "shared_residual_classification" | "undo_shared_residual" => {
                let cases = if index > 0 {
                    &*rebuilt.insert(rebuild(conn)?)
                } else {
                    before.get()?
                };
                shared_operation(conn, scope, operation, cases, sources)?
            }
            "pair" | "dismiss_pair" | "undismiss_pair" | "custody_gap" => {
                term_operation(conn, scope, operation, sources, source)?
            }
            "accept_coarse_prices" => {
                // Earlier operations can expose or clear coarse-price holds;
                // target expansion and validation use this batch position.
                if index > 0 {
                    rebuilt = Some(rebuild(conn)?);
                }
                let state = match &rebuilt {
                    Some(cases) => cases,
                    None => before.get()?,
                };
                accept_coarse_prices(conn, scope, operation, state, resolve_acceptance, source)?
            }
            "custody_component" => {
                let mut request = value(operation, "request");
                let version = sql::rows(
                    conn,
                    "SELECT journal_input_version FROM profiles WHERE id=?",
                    [scope.profile_id],
                )?
                .remove(0);
                set(
                    &mut request,
                    "expected_input_version",
                    review_support::input_version(&version).into(),
                );
                set(&mut request, "authored_source", s(source));
                kassiber_transfers::execute_with_sources(
                    conn,
                    scope,
                    "transfers.components.apply",
                    &request,
                    sources,
                )?
            }
            "repair_legacy_pair" => {
                let id = exact_text(operation, "pair_id");
                let changed_case = || {
                    AppError::new(
                        "review_case_changed",
                        "Legacy pair changed; inspect it again",
                    )
                };
                let Some(pair) = review_cases::current_pairs(conn, scope)?
                    .into_iter()
                    .find(|pair| exact_text(pair, "id") == id)
                else {
                    return Err(
                        AppError::new("review_case_changed", "Review pair was not found").into(),
                    );
                };
                let guidance =
                    kassiber_transfers::pair_guidance::pair_review_guidance(conn, scope, &pair)?;
                let offered = kassiber_transfers::pair_guidance::repair(&guidance)
                    .map(|repair| value(repair, "preview_operation"));
                if review_cases::pair_fingerprint(conn, &pair)?
                    != text(operation, "expected_fingerprint")
                    || offered != Some(s("repair_legacy_pair"))
                {
                    return Err(changed_case().into());
                }
                let prior = value(&pair, "notes");
                let notes = format!(
                    "{}\nLegacy fee review: {}",
                    if kassiber_envelope::truthy(&prior) {
                        kassiber_envelope::py_str(&prior)
                    } else {
                        String::new()
                    },
                    text(operation, "reason")
                );
                kassiber_transfers::execute_with_sources(
                    conn,
                    scope,
                    "transfers.update",
                    &dict([
                        ("pair_id", Value::Str(id.clone())),
                        ("notes", s(kassiber_pytext::strip(&notes))),
                        ("authored_source", s(source)),
                    ]),
                    sources,
                )?
            }
            "confirm_distinct_import_rows" => {
                // Judged on the held group itself: another reason may head a
                // member's case.
                let review_id = sources.uuid(conn)?;
                let now = sources.now(conn)?;
                let confirmation = kassiber_wallets::import_identity::confirm_distinct(
                    conn,
                    scope.workspace_id,
                    scope.profile_id,
                    &text(operation, "transaction_id"),
                    &text(operation, "expected_fingerprint"),
                    &text(operation, "reason"),
                    source,
                    &review_id,
                    &now,
                )?;
                dict([
                    ("review_id", s(confirmation.review_id)),
                    ("group_fingerprint", s(confirmation.group_fingerprint)),
                    (
                        "transaction_ids",
                        Value::List(confirmation.transaction_ids.into_iter().map(s).collect()),
                    ),
                ])
            }
            "channel_close" => {
                let mut request = dict([
                    ("tx_out", value(operation, "out_transaction_id")),
                    ("tx_in", value(operation, "in_transaction_id")),
                    ("notes", value(operation, "reason")),
                    ("authored_source", s(source)),
                ]);
                if let Some(fee) = get(operation, "close_fee_msat") {
                    set(&mut request, "close_fee_msat", fee.clone());
                }
                let pair = kassiber_transfers::execute_with_sources(
                    conn,
                    scope,
                    "transfers.channel_close",
                    &request,
                    sources,
                )?;
                dict([
                    ("pair_id", value(&pair, "id")),
                    (
                        "transaction_ids",
                        Value::List(vec![
                            value(&pair, "out_transaction_id"),
                            value(&pair, "in_transaction_id"),
                        ]),
                    ),
                    ("network_fee_msat", value(&pair, "network_fee_msat")),
                ])
            }
            "classify_pair_residual" => {
                let id = exact_text(operation, "pair_id");
                let Some(pair) = review_cases::current_pairs(conn, scope)?
                    .into_iter()
                    .find(|pair| exact_text(pair, "id") == id)
                else {
                    return Err(AppError::new("not_found", "Review pair was not found").into());
                };
                if review_cases::pair_fingerprint(conn, &pair)?
                    != text(operation, "expected_fingerprint")
                {
                    return Err(AppError::new(
                        "review_case_changed",
                        "Review pair changed since it was confirmed; inspect it again",
                    )
                    .into());
                }
                // Only a pair that still leaves its own suspense, after the
                // batch's earlier operations: its residual is what the
                // owner classifies.
                let state = if changed {
                    &*rebuilt.insert(rebuild(conn)?)
                } else {
                    match &rebuilt {
                        Some(cases) => cases,
                        None => before.get()?,
                    }
                };
                if !state.holds_suspense(&pair) {
                    return Err(AppError::new(
                        "review_case_changed",
                        "Review pair no longer holds a suspense case; inspect it again",
                    )
                    .into());
                }
                let prior = value(&pair, "notes");
                let notes = format!(
                    "{}\nNetwork fee review: {}",
                    if kassiber_envelope::truthy(&prior) {
                        kassiber_envelope::py_str(&prior)
                    } else {
                        String::new()
                    },
                    text(operation, "reason")
                );
                let revised = kassiber_transfers::execute_with_sources(
                    conn,
                    scope,
                    "transfers.update",
                    &dict([
                        ("pair_id", Value::Str(id.clone())),
                        ("notes", s(kassiber_pytext::strip(&notes))),
                        ("residual", value(operation, "residual")),
                        ("authored_source", s(source)),
                    ]),
                    sources,
                )?;
                dict([
                    ("pair_id", s(id)),
                    ("residual", value(operation, "residual")),
                    ("swap_fee_msat", value(&revised, "swap_fee_msat")),
                    (
                        "transaction_ids",
                        Value::List(vec![
                            s(text(&pair, "out_transaction_id")),
                            s(text(&pair, "in_transaction_id")),
                        ]),
                    ),
                ])
            }
            "unpair" => {
                let id = exact_text(operation, "pair_id");
                if !review_cases::current_pairs(conn, scope)?
                    .iter()
                    .any(|pair| exact_text(pair, "id") == id)
                {
                    return Err(AppError::new("not_found", "Review pair was not found").into());
                }
                if changed {
                    rebuilt = Some(rebuild(conn)?);
                    baseline = Baseline::read(conn, scope, &unpaired)?;
                    changed = false;
                }
                let pair = baseline.confirmed(operation)?;
                let state = match &rebuilt {
                    Some(cases) => cases,
                    None => before.get()?,
                };
                if !state.holds_suspense(pair) {
                    return Err(AppError::new(
                        "review_case_changed",
                        "Review pair no longer holds a suspense case; inspect it again",
                    )
                    .into());
                }
                kassiber_transfers::execute_with_sources(
                    conn,
                    scope,
                    "transfers.unpair",
                    &dict([
                        ("pair_id", Value::Str(id.clone())),
                        ("authored_source", s(source)),
                    ]),
                    sources,
                )?;
                dict([
                    ("pair_id", s(id)),
                    (
                        "transaction_ids",
                        Value::List(vec![
                            s(text(pair, "out_transaction_id")),
                            s(text(pair, "in_transaction_id")),
                        ]),
                    ),
                ])
            }
            _ => metadata_operation(conn, scope, operation, &mut before, source)?,
        };
        results.push(dict([("type", s(kind.as_str())), ("result", result)]));
        if kind != "unpair" {
            changed = true;
        }
    }
    Ok(Value::List(results))
}

/// Sorted, whole transfers with no alternative leg. A plan selector and
/// the locked recheck use exactly the same eligibility test.
pub(crate) fn exact_pairs(
    conn: &Connection,
    scope: &Scope<'_>,
    sources: &dyn Sources,
) -> Result<BTreeSet<(PyStr, PyStr, PyStr)>, Error> {
    let report = kassiber_transfers::execute_with_sources(
        conn,
        scope,
        "transfers.suggest",
        &dict::<&str>([]),
        sources,
    )?;
    let Some(Value::List(candidates)) = get(&report, "candidates") else {
        return Err(
            AppError::new("review_case_changed", "Transfer suggestions unavailable").into(),
        );
    };
    let mut exact = BTreeSet::new();
    for c in candidates {
        let rule = get(c, "rule_match");
        let term = |key, fallback| rule.and_then(|r| get(r, key)).or_else(|| get(c, fallback));
        if get(c, "confidence") == Some(&s("exact"))
            && get(c, "conflict_size") == Some(&1.into())
            && get(c, "method") != Some(&s("ownership_graph"))
            && term("policy", "default_policy") == Some(&s("carrying-value"))
        {
            let Some(Value::Str(kind)) = term("kind", "default_kind") else {
                continue;
            };
            exact.insert((
                exact_text(c, "out_id"),
                exact_text(c, "in_id"),
                kind.clone(),
            ));
        }
    }
    Ok(exact)
}

fn check_exact_pairs(
    conn: &Connection,
    scope: &Scope<'_>,
    operations: &[Value],
    sources: &dyn Sources,
) -> Result<(), Error> {
    let mut exact = exact_pairs(conn, scope, sources)?;
    for op in operations {
        if !exact.remove(&(
            exact_text(op, "out_transaction_id"),
            exact_text(op, "in_transaction_id"),
            exact_text(op, "pair_kind"),
        )) {
            return Err(AppError::new("review_case_changed", "An exact transfer match changed. Refresh the suggestions and review the selection again.").into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intervening_metadata_requires_refreshed_canonical_suspense_decisions() {
        let fixture =
            kassiber_pytext::loads(include_str!("../../transfers/tests/review_cases.json"))
                .unwrap();
        let plans = kassiber_pytext::loads(include_str!("../../transfers/tests/review_plans.json"))
            .unwrap();
        let list = |value| match value {
            Value::List(rows) => rows,
            _ => panic!("fixture list"),
        };
        let scenario = list(value(&fixture, "scenarios"))
            .into_iter()
            .find(|row| text(row, "name") == "pair")
            .unwrap();
        let plan = list(plans)
            .into_iter()
            .find(|row| text(row, "name") == "refresh-after-metadata")
            .unwrap();
        let scope = Scope {
            workspace_id: "w",
            profile_id: "p",
        };
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys=OFF; PRAGMA temp_store=MEMORY")
            .unwrap();
        for statements in [
            value(&fixture, "schema"),
            value(&scenario, "sql"),
            value(&fixture, "objects"),
        ] {
            for statement in list(statements) {
                conn.execute_batch(&kassiber_envelope::py_str(&statement))
                    .unwrap();
            }
        }
        conn.execute_batch("PRAGMA foreign_keys=ON").unwrap();
        let _transaction = conn.unchecked_transaction().unwrap();
        let profile = sql::rows(&conn, "SELECT * FROM profiles WHERE id='p'", [])
            .unwrap()
            .remove(0);
        let cases =
            crate::pipeline::load_review_state(&conn, profile, "2026-10-31T12:00:00Z", |state| {
                Cases::from_state(&state)
            })
            .unwrap();
        let mut operations = list(value(&plan, "operations"));
        let mut builds = 0;
        let error = apply(
            &conn,
            &scope,
            &mut operations,
            &kassiber_transfers::SystemSources,
            "user",
            false,
            Before::ready(cases),
            |_| {
                builds += 1;
                Ok(Cases::default())
            },
        )
        .unwrap_err();
        assert_eq!(builds, 1);
        assert!(
            matches!(error, Error::Service(error) if error.code == "review_case_changed" && error.message == "Review pair no longer holds a suspense case; inspect it again")
        );
    }
}
