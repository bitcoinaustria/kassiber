//! Economic commitments over the canonical review build, independent of row IDs.
use crate::review_workflow::Error;
use crate::{JournalEntryRow, JournalState};
use kassiber_custody::codec;
use kassiber_envelope::{dict, get, s, set, AppError};
use kassiber_pydecimal::{Context, Decimal};
use kassiber_pyjson::Value;
use kassiber_store::rusqlite::Connection;
use kassiber_transfers::review_support::sql;
use kassiber_transfers::{review_operations, Scope, Sources};
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, AppError>;

fn json(value: &serde_json::Value) -> Result<Value> {
    codec::from_json(value).map_err(|message| AppError::new("internal_error", message))
}

fn scalar(value: &serde_json::Value) -> Result<Value> {
    Ok(if value.is_null() {
        Value::Null
    } else {
        s(kassiber_envelope::py_str(&json(value)?))
    })
}

fn entry(row: &JournalEntryRow) -> Result<Value> {
    Ok(dict([
        ("transaction_id", scalar(&row.transaction_id)?),
        ("wallet_id", scalar(row.wallet_id)?),
        ("account_id", scalar(row.account_id)?),
        ("occurred_at", scalar(&row.occurred_at)?),
        ("entry_type", s(row.entry_type)),
        ("asset", s(row.asset.as_ref())),
        ("quantity", s(row.quantity.to_string())),
        ("fiat_value", s(row.fiat_value.0.to_string())),
        ("unit_cost", s(row.unit_cost.0.to_string())),
        (
            "cost_basis",
            row.cost_basis
                .as_ref()
                .map(|v| s(v.0.to_string()))
                .unwrap_or(Value::Null),
        ),
        (
            "proceeds",
            row.proceeds
                .as_ref()
                .map(|v| s(v.0.to_string()))
                .unwrap_or(Value::Null),
        ),
        (
            "gain_loss",
            row.gain_loss
                .as_ref()
                .map(|v| s(v.0.to_string()))
                .unwrap_or(Value::Null),
        ),
        (
            "at_category",
            row.at_category.as_deref().map(s).unwrap_or(Value::Null),
        ),
        (
            "at_kennzahl",
            row.at_kennzahl
                .flatten()
                .map(|v| s(v.to_string()))
                .unwrap_or(Value::Null),
        ),
        (
            "capital_gains_type",
            row.capital_gains_type.map(s).unwrap_or(Value::Null),
        ),
    ]))
}

fn sorted(values: impl IntoIterator<Item = Value>) -> Result<Vec<Value>> {
    let mut keyed = values
        .into_iter()
        .map(|value| Ok((review_operations::canonical(&value)?, value)))
        .collect::<Result<Vec<_>>>()?;
    keyed.sort_by(|(a, _), (b, _)| a.cmp(b));
    Ok(keyed.into_iter().map(|(_, value)| value).collect())
}

/// Commit all economic rows before bounding the presentation to 100 rows.
pub fn economic(state: &JournalState<'_>) -> Result<Value> {
    let entries = sorted(
        state
            .entries
            .iter()
            .map(entry)
            .collect::<Result<Vec<_>>>()?,
    )?;
    let quarantines = state
        .quarantines
        .iter()
        .map(|row| {
            Ok((
                kassiber_envelope::py_str(&json(&row.transaction_id)?),
                row.reason.clone(),
            ))
        })
        .collect::<Result<BTreeSet<_>>>()?;
    let holdings = sorted(
        state
            .wallet_holdings
            .pairs
            .iter()
            .map(|(key, holding)| {
                Ok(dict([
                    ("wallet_id", json(&key[0])?),
                    ("asset", json(&key[3])?),
                    ("quantity", s(holding.quantity.0.to_string())),
                    ("cost_basis", s(holding.cost_basis.0.to_string())),
                ]))
            })
            .collect::<Result<Vec<_>>>()?,
    )?;
    let blocked = codec::truth(state.custody_component_blockers)
        || codec::truth(&state.custody_quantity["issues"]);
    // serde_json serializes nonfinite f64 values as null. Python's economic
    // commitment refuses them instead; check before crossing that boundary.
    for row in &state.tax_summary {
        for number in [row.quantity, row.proceeds, row.cost_basis, row.gain_loss] {
            if !number.is_finite() {
                return Err(AppError::new(
                    "validation",
                    "Review data must contain finite JSON values",
                ));
            }
        }
    }
    let summary = serde_json::to_value(&state.tax_summary)
        .map_err(|error| AppError::new("internal_error", error.to_string()))?;
    let payload = dict([
        ("entries", Value::List(entries.clone())),
        (
            "quarantines",
            Value::List(
                quarantines
                    .iter()
                    .map(|(tx, reason)| Value::List(vec![s(tx.as_str()), s(reason.as_str())]))
                    .collect(),
            ),
        ),
        ("holdings", Value::List(holdings.clone())),
        ("tax_summary", json(&summary)?),
        ("blocked", Value::Bool(blocked)),
    ]);
    Ok(dict([
        ("entries_count", entries.len().into()),
        ("quarantine_count", quarantines.len().into()),
        (
            "quarantines",
            Value::List(
                quarantines
                    .iter()
                    .take(100)
                    .map(|(tx, reason)| {
                        dict([
                            ("transaction_id", s(tx.as_str())),
                            ("reason", s(reason.as_str())),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "wallet_holdings",
            Value::List(holdings.into_iter().take(100).collect()),
        ),
        (
            "report_ready",
            Value::Bool(quarantines.is_empty() && !blocked),
        ),
        ("journal_digest", s(review_operations::digest(&payload)?)),
    ]))
}

fn decimal_text(value: &Decimal) -> Result<Value> {
    let text = value
        .to_fixed_string()
        .map_err(|error| AppError::new("internal_error", error.to_string()))?;
    Ok(s(if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }))
}

fn acquisition(state: &JournalState<'_>, conn: &Connection, scope: &Scope<'_>) -> Result<Value> {
    // Policy and identity come from this connection, including pending caller edits.
    let current = sql::rows(
        conn,
        "SELECT * FROM profiles WHERE id=?",
        [scope.profile_id],
    )?
    .into_iter()
    .next()
    .ok_or_else(|| AppError::new("not_found", "Profile was not found"))?;
    // Historical review commitments omit the country default, including migrated NULLs.
    let default_order = get(&current, "tax_country")
        .map(kassiber_envelope::py_str)
        .and_then(|code| kassiber_tax_countries::lookup(&code))
        .and_then(|country| country.disposal_orders.first().copied());
    let binds_order = get(&current, "disposal_order").is_some_and(|value| {
        *value != Value::Null && Some(kassiber_envelope::py_str(value).as_str()) != default_order
    });
    let Value::Dict(fields) = current else {
        unreachable!("profile row")
    };
    let policy = Value::Dict(fields.into_iter().filter(|(key, _)| {
        matches!(key, kassiber_pyjson::Key::Str(key) if key.as_str().is_some_and(|key| {
            key.starts_with("tax_") || (key == "disposal_order" && binds_order) || ["gains_algorithm", "fiat_currency", "cost_basis_pool_scope",
                "require_coarse_review", "bitcoin_rail_carrying_value"].contains(&key)
        }))
    }).collect());
    let identity = sql::rows(
        conn,
        "SELECT value FROM settings WHERE key='database_instance_id'",
        [],
    )?
    .into_iter()
    .next()
    .map(|row| get(&row, "value").cloned().unwrap_or(Value::Null))
    .unwrap_or(Value::Null);
    if !matches!(&identity, Value::Str(id) if id.as_str().is_some_and(|id| kassiber_store::valid_hex(id, 32)))
    {
        return Err(AppError::new(
            "invalid_project_database",
            "database instance identity is missing or invalid",
        ));
    }
    let mut totals = BTreeMap::<String, [Decimal; 5]>::new();
    for entry in &state.entries {
        let row = totals
            .entry(entry.asset.to_string())
            .or_insert_with(|| std::array::from_fn(|_| Decimal::zero()));
        let mut add = |index: usize, number: &Decimal| -> Result<()> {
            row[index] = row[index]
                .add(number, &Context::RP2)
                .map_err(|error| AppError::new("internal_error", error.to_string()))?;
            Ok(())
        };
        match entry.entry_type {
            "acquisition" => add(0, &entry.fiat_value.0)?,
            "income" => add(1, &entry.fiat_value.0)?,
            "disposal" | "fee" | "transfer_fee" => {
                for (index, number) in [
                    (2, &entry.cost_basis),
                    (3, &entry.proceeds),
                    (4, &entry.gain_loss),
                ] {
                    add(
                        index,
                        number
                            .as_ref()
                            .map(|number| &number.0)
                            .unwrap_or(&Decimal::zero()),
                    )?;
                }
            }
            _ => (),
        }
    }
    let totals = totals
        .into_iter()
        .map(|(asset, totals)| {
            Ok(dict([
                ("asset", s(asset)),
                ("acquisition_basis", decimal_text(&totals[0])?),
                ("income", decimal_text(&totals[1])?),
                ("disposal_basis", decimal_text(&totals[2])?),
                ("proceeds", decimal_text(&totals[3])?),
                ("gain_loss", decimal_text(&totals[4])?),
            ]))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(dict([
        (
            "acquisition_context",
            dict([
                ("database_instance_id", identity),
                ("profile_policy", policy),
            ]),
        ),
        ("accounting_totals", Value::List(totals)),
    ]))
}

/// `_pair_terms`: the pair's current reviewed legs and allocations, in msat.
fn pair_terms(pairs: &[Value], components: &[serde_json::Value], pair_id: &str) -> Result<Value> {
    let empty = || {
        dict([
            ("pair_id", s(pair_id)),
            ("legs", Value::List(vec![])),
            ("allocations", Value::List(vec![])),
        ])
    };
    let Some(pair) = pairs
        .iter()
        .find(|pair| get(pair, "id") == Some(&s(pair_id)))
    else {
        return Ok(empty());
    };
    let component_id =
        kassiber_envelope::py_str(&get(pair, "component_id").cloned().unwrap_or(Value::Null));
    let Some(component) = components
        .iter()
        .find(|c| c["id"].as_str() == Some(component_id.as_str()))
    else {
        return Ok(empty());
    };
    let integer = |value: &serde_json::Value| -> Result<Value> {
        value
            .as_i64()
            .map(|n| Value::Int(n.into()))
            .ok_or_else(|| AppError::new("internal_error", "invalid msat amount"))
    };
    let legs = component["legs"].as_array().cloned().unwrap_or_default();
    let role = |id: &serde_json::Value| -> Result<Value> {
        legs.iter()
            .find(|leg| leg["id"] == *id)
            .map_or(Ok(Value::Null), |leg| json(&leg["role"]))
    };
    let mut leg_rows = Vec::new();
    for leg in &legs {
        leg_rows.push(dict([
            ("role", json(&leg["role"])?),
            ("transaction_id", json(&leg["transaction_id"])?),
            ("asset", json(&leg["asset"])?),
            ("amount_msat", integer(&leg["amount_msat"])?),
        ]));
    }
    let mut allocation_rows = Vec::new();
    for row in component["allocations"]
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        allocation_rows.push(dict([
            ("source", role(&row["source_leg_id"])?),
            ("sink", role(&row["sink_leg_id"])?),
            ("source_amount_msat", integer(&row["source_amount_msat"])?),
            ("sink_amount_msat", integer(&row["sink_amount_msat"])?),
        ]));
    }
    Ok(dict([
        ("pair_id", s(pair_id)),
        ("legs", Value::List(leg_rows)),
        ("allocations", Value::List(allocation_rows)),
    ]))
}

/// The network fees an owner attests in this batch, as the book holds them:
/// one entry per operation that books one (`pair` with `residual`,
/// `classify_pair_residual`, `channel_close`), keyed by its index in the
/// batch and its legs, never by a pair id a plan and its apply draw apart.
/// The consent preview shows each exact amount; apply recomputes it.
fn attested_fees(conn: &Connection, scope: &Scope<'_>, operations: &Value) -> Result<Vec<Value>> {
    let Value::List(ops) = operations else {
        return Ok(vec![]);
    };
    let attests = |op: &Value| match get(op, "type") {
        Some(Value::Str(kind)) => {
            kind.is("channel_close")
                || kind.is("classify_pair_residual")
                || (kind.is("pair") && get(op, "residual").is_some())
                || (kind.is("custody_gap") && get(op, "classification") == Some(&s("network_fee")))
        }
        _ => false,
    };
    if !ops.iter().any(attests) {
        return Ok(vec![]);
    }
    let pairs = kassiber_transfers::review_cases::current_pairs(conn, scope)?;
    let text = |v: Option<&Value>| v.map(kassiber_envelope::py_str).unwrap_or_default();
    let mut out = Vec::new();
    for (index, op) in ops.iter().enumerate() {
        if !attests(op) {
            continue;
        }
        if get(op, "type") == Some(&s("custody_gap")) {
            // The fee leg guided gap review wrote for this gap, as the book holds it.
            let gap = text(get(op, "gap_id"));
            let (asset, fee): (Option<String>, Option<i64>) = conn
                .query_row(
                    "SELECT MIN(leg.asset), SUM(leg.amount_msat) FROM custody_component_legs leg
                     JOIN custody_components c ON c.id=leg.component_id
                     WHERE c.profile_id=? AND c.state='active' AND leg.role='fee'
                       AND leg.notes='reviewed_residual:network_fee' AND leg.location_ref=?",
                    kassiber_store::rusqlite::params![
                        scope.profile_id,
                        format!("network-fee:{gap}")
                    ],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .map_err(|e| AppError::new("internal_error", e.to_string()))?;
            out.push(dict([
                ("operation", Value::Int(index.into())),
                ("gap_id", s(gap.as_str())),
                ("asset", asset.map_or(Value::Null, |a| s(a.as_str()))),
                (
                    "network_fee_msat",
                    fee.map_or(Value::Null, |f| Value::Int(f.into())),
                ),
            ]));
            continue;
        }
        let pair = if get(op, "type") == Some(&s("classify_pair_residual")) {
            let id = text(get(op, "pair_id"));
            pairs.iter().find(|p| text(get(p, "id")) == id)
        } else {
            let (o, i) = (
                text(get(op, "out_transaction_id")),
                text(get(op, "in_transaction_id")),
            );
            pairs.iter().find(|p| {
                text(get(p, "out_transaction_id")) == o && text(get(p, "in_transaction_id")) == i
            })
        };
        let Some(pair) = pair else { continue };
        let fee = if text(get(pair, "swap_fee_kind")) == "owner_attested_network_fee" {
            get(pair, "swap_fee_msat").cloned().unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        out.push(dict([
            ("operation", Value::Int(index.into())),
            (
                "out_transaction_id",
                get(pair, "out_transaction_id")
                    .cloned()
                    .unwrap_or(Value::Null),
            ),
            (
                "in_transaction_id",
                get(pair, "in_transaction_id")
                    .cloned()
                    .unwrap_or(Value::Null),
            ),
            (
                "asset",
                get(pair, "out_asset").cloned().unwrap_or(Value::Null),
            ),
            ("network_fee_msat", fee),
        ]));
    }
    Ok(out)
}

/// Commit each named question to the artifact, including its owned outpoints
/// via a digest. The review card can show exact terms without disclosing
/// outpoints or accepting amounts from the proposed operation as facts.
fn shared_terms(
    state: &JournalState<'_>,
    conn: &Connection,
    scope: &Scope<'_>,
    operations: &Value,
) -> Result<Vec<Value>> {
    let Value::List(ops) = operations else {
        return Ok(Vec::new());
    };
    let mut ids = BTreeSet::new();
    for op in ops {
        if matches!(
            get(op, "type"),
            Some(Value::Str(kind)) if kind.is("shared_residual_classification") || kind.is("undo_shared_residual")
        ) {
            if let Some(Value::List(txids)) = get(op, "txids") {
                ids.extend(txids.iter().map(kassiber_envelope::py_str));
            }
        }
    }
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut terms = BTreeMap::new();
    for row in &state.quarantines {
        if row.reason != "shared_transaction_residual_unclassified" {
            continue;
        }
        let detail = kassiber_pytext::loads(&row.detail_json)
            .map_err(|_| AppError::new("internal_error", "Invalid shared transaction question"))?;
        let Some(Value::Str(id)) = get(&detail, "txid") else {
            continue;
        };
        let Some(id) = id.as_str().filter(|id| ids.contains(*id)) else {
            continue;
        };
        let mut question = dict(
            [
                "txid",
                "own_in_msat",
                "own_out_msat",
                "residual_msat",
                "total_fee_msat",
            ]
            .map(|key| (key, get(&detail, key).cloned().unwrap_or(Value::Null))),
        );
        set(
            &mut question,
            "evidence_digest",
            s(review_operations::digest(&detail)?),
        );
        terms.insert(id.to_owned(), question);
    }
    for record in kassiber_transfers::shared_answers::active(conn, scope.profile_id)? {
        let Some(txid) = record["txid"].as_str().filter(|id| ids.contains(*id)) else {
            continue;
        };
        let row = terms
            .entry(txid.to_owned())
            .or_insert_with(|| dict([("txid", s(txid))]));
        let answer = json(&record)?;
        let mut fields = dict(
            [
                "revision",
                "classification",
                "payment_msat",
                "residual_msat",
            ]
            .map(|key| (key, get(&answer, key).cloned().unwrap_or(Value::Null))),
        );
        let fee = kassiber_custody::interpretation::shared_transaction::validate_split(
            record["classification"].as_str().unwrap_or_default(),
            i128::from(record["residual_msat"].as_i64().unwrap_or_default()),
            record["payment_msat"].as_i64().map(i128::from),
            None,
        );
        if let Ok(fee) = fee {
            set(&mut fields, "network_fee_msat", Value::Int(fee.into()));
        }
        let outpoints = dict(
            ["own_inputs_json", "own_outputs_json"]
                .map(|key| (key, get(&answer, key).cloned().unwrap_or(Value::Null))),
        );
        set(
            &mut fields,
            "evidence_digest",
            s(review_operations::digest(&outpoints)?),
        );
        set(row, "answer", fields);
    }
    Ok(terms.into_values().collect())
}

/// Include live policy-bound acquisition totals only when the batch classifies
/// an inbound. Everything a plan commits to except the per-year tax figures,
/// which need the state stored (see [`effects`]).
pub fn effects_without_tax(
    state: &JournalState<'_>,
    conn: &Connection,
    scope: &Scope<'_>,
    operations: &Value,
) -> Result<Value> {
    let mut effects = if matches!(operations, Value::List(ops) if ops.iter().any(|op| get(op, "type") == Some(&s("kind_override"))))
    {
        acquisition(state, conn, scope)?
    } else {
        dict([] as [(&str, Value); 0])
    };
    let mut pair_ids: BTreeSet<String> = BTreeSet::new();
    if let Value::List(ops) = operations {
        for op in ops {
            if get(op, "type") == Some(&s("repair_legacy_pair")) {
                if let Some(id @ Value::Str(_)) = get(op, "pair_id") {
                    pair_ids.insert(kassiber_envelope::py_str(id));
                }
            }
        }
    }
    let attested = attested_fees(conn, scope, operations)?;
    let shared = shared_terms(state, conn, scope, operations)?;
    if !shared.is_empty() {
        set(&mut effects, "shared_transactions", Value::List(shared));
    }
    if !attested.is_empty() {
        set(&mut effects, "attested_fees", Value::List(attested));
    }
    if !pair_ids.is_empty() {
        // A legacy repair revises authored amounts: show them, not a digest.
        let pairs = kassiber_transfers::review_cases::current_pairs(conn, scope)?;
        let components = kassiber_transfers::authored_active_components(conn, scope)?;
        let mut listed = Vec::new();
        for pair_id in pair_ids {
            listed.push(pair_terms(&pairs, &components, &pair_id)?);
        }
        set(&mut effects, "legacy_pairs", Value::List(listed));
    }
    let Value::Dict(fields) = economic(state)? else {
        unreachable!("economic effects")
    };
    for (key, value) in fields {
        let kassiber_pyjson::Key::Str(key) = key else {
            unreachable!("effect key")
        };
        set(&mut effects, key.as_str().expect("ASCII effect key"), value);
    }
    Ok(effects)
}

/// `_effects`: [`effects_without_tax`] and the state's per-year tax figures.
pub fn effects(
    state: &JournalState<'_>,
    conn: &Connection,
    scope: &Scope<'_>,
    operations: &Value,
    sources: &dyn Sources,
) -> std::result::Result<Value, Error> {
    let mut effects = effects_without_tax(state, conn, scope, operations)?;
    let tax = crate::review_tax::tax_effects(conn, scope, state, sources)?;
    set(&mut effects, "tax", tax);
    Ok(effects)
}
