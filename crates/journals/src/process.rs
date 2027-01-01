//! R4-13 orchestration. R4-10 supplies the ordered pre-build implementation.
use crate::{boundary, loader, persistence, prebuild, storage, Refusal};
use kassiber_custody::{
    codec, finalized_projection::RowView, ledger_request, quantity::runtime::QuantityViews,
    snapshot::Snapshot, Stages,
};
use kassiber_store::rusqlite::Connection;
use kassiber_tax_core::ledger::{
    realized::{answer, realized},
    request::LedgerRequest,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

mod ordered;
mod refresh;
pub use refresh::{refresh_native, refresh_native_checked, RefreshOptions};

/// The R4-10 seam is mandatory: no default may silently skip repairs or pricing.
pub trait Prebuild {
    fn resolve(&mut self, conn: &Connection) -> Result<Value, Refusal>;
    fn repair(&mut self, conn: &Connection, profile: &mut Value) -> Result<Repairs, Refusal>;
    fn price(&mut self, conn: &Connection, profile: &Value) -> Result<usize, Refusal>;
}

#[derive(Default)]
pub struct Repairs {
    pub source_overlap_repair: Option<Value>,
    pub source_overlap_warning: Option<Value>,
    pub wallets_joined: Vec<Value>,
    pub counted_once: Option<Value>,
    pub custody_pair_evidence_repairs: usize,
}

struct NativePrebuild<'a, R, S> {
    resolve: R,
    sources: &'a S,
    decimal_context: kassiber_pydecimal::Context,
}

impl<R, S> Prebuild for NativePrebuild<'_, R, S>
where
    R: FnMut(&Connection) -> Result<Value, Refusal>,
    S: kassiber_transfers::Sources,
{
    fn resolve(&mut self, conn: &Connection) -> Result<Value, Refusal> {
        (self.resolve)(conn)
    }

    fn repair(&mut self, conn: &Connection, profile: &mut Value) -> Result<Repairs, Refusal> {
        let repaired = prebuild::repair_journal_inputs(
            conn,
            profile,
            &mut || self.sources.now(conn).map_err(prebuild::app),
            &mut || self.sources.uuid(conn).map_err(prebuild::app),
        )?;
        *profile = repaired.profile;
        Ok(Repairs {
            source_overlap_repair: repaired.source_overlap_repair,
            source_overlap_warning: repaired.source_overlap_warning,
            wallets_joined: repaired.wallets_joined,
            counted_once: repaired.counted_once,
            custody_pair_evidence_repairs: repaired.consolidation.activated,
        })
    }

    fn price(&mut self, conn: &Connection, profile: &Value) -> Result<usize, Refusal> {
        prebuild::refresh_cached_prices(
            conn,
            &prebuild::PricingScope {
                profile_id: profile["id"]
                    .as_str()
                    .ok_or_else(|| Refusal::new("KeyError", "id"))?,
                fiat_currency: profile["fiat_currency"]
                    .as_str()
                    .ok_or_else(|| Refusal::new("KeyError", "fiat_currency"))?,
                decimal_context: self.decimal_context,
            },
        )
    }
}

/// Compose the real ordered R4-10 repairs/pricing with the journal pipeline.
/// The caller resolves scope through the supplied callback under the writer
/// reservation. Production sources supply entropy and sample each lifecycle
/// clock at its reference call point; oracle sources provide exact tapes.
pub fn process_native<'a>(
    conn: &'a Connection,
    resolve: impl FnMut(&Connection) -> Result<Value, Refusal>,
    decimal_context: kassiber_pydecimal::Context,
    sources: &impl kassiber_transfers::Sources,
    progress: &mut impl FnMut(&'static str),
    writes: &mut impl storage::WriteObserver,
) -> Result<Committed<'a>, Refusal> {
    process_with_clocks(
        conn,
        &mut NativePrebuild {
            resolve,
            sources,
            decimal_context,
        },
        &mut || sources.now_precise(conn).map_err(prebuild::app),
        &mut || sources.now(conn).map_err(prebuild::app),
        &mut || sources.uuid(conn).map_err(prebuild::app),
        progress,
        writes,
    )
}

pub struct MissingPrebuild;
impl Prebuild for MissingPrebuild {
    fn resolve(&mut self, _: &Connection) -> Result<Value, Refusal> {
        Err(Refusal::new(
            "NotImplementedError",
            "R4-10 journal pre-build is not integrated",
        ))
    }
    fn repair(&mut self, _: &Connection, _: &mut Value) -> Result<Repairs, Refusal> {
        Err(Refusal::new(
            "NotImplementedError",
            "R4-10 journal pre-build is not integrated",
        ))
    }
    fn price(&mut self, _: &Connection, _: &Value) -> Result<usize, Refusal> {
        Err(Refusal::new(
            "NotImplementedError",
            "R4-10 journal pre-build is not integrated",
        ))
    }
}

/// A committed result. The transport publishes and flushes `payload` before
/// consuming this handle; dropping it restores the prior checkpoint setting.
pub struct Committed<'a> {
    pub payload: Value,
    /// The transport value in Python insertion order, prepared before COMMIT.
    pub ordered_payload: kassiber_pyjson::Value,
    checkpoint: storage::DeferredCheckpoint<'a>,
}
impl Committed<'_> {
    pub fn after_reply(self) -> Result<(), Refusal> {
        self.checkpoint.after_reply().map_err(Into::into)
    }
}

struct Transaction<'a>(&'a Connection);
impl Drop for Transaction<'_> {
    fn drop(&mut self) {
        if !self.0.is_autocommit() {
            let _ = self.0.execute_batch("ROLLBACK");
        }
    }
}

pub fn process<'a>(
    conn: &'a Connection,
    prebuild: &mut impl Prebuild,
    clock: &str,
    ids: &mut impl FnMut() -> Result<String, Refusal>,
    progress: &mut impl FnMut(&'static str),
    writes: &mut impl storage::WriteObserver,
) -> Result<Committed<'a>, Refusal> {
    process_with_clocks(
        conn,
        prebuild,
        &mut || Ok(clock.to_owned()),
        &mut || Ok(clock.to_owned()),
        ids,
        progress,
        writes,
    )
}

fn process_with_clocks<'a>(
    conn: &'a Connection,
    prebuild: &mut impl Prebuild,
    build_clock: &mut impl FnMut() -> Result<String, Refusal>,
    now: &mut impl FnMut() -> Result<String, Refusal>,
    ids: &mut impl FnMut() -> Result<String, Refusal>,
    progress: &mut impl FnMut(&'static str),
    writes: &mut impl storage::WriteObserver,
) -> Result<Committed<'a>, Refusal> {
    require_idle(conn)?;
    let checkpoint = storage::DeferredCheckpoint::enter(conn)?;
    build_in_transaction(
        conn,
        prebuild,
        Clocks {
            build_clock,
            now,
            ids,
        },
        progress,
        writes,
        checkpoint,
        true,
    )
}

fn require_idle(conn: &Connection) -> Result<(), Refusal> {
    if !conn.is_autocommit() {
        return Err(Refusal::new(
            "RuntimeError",
            "journal processing requires an idle connection",
        ));
    }
    Ok(())
}

struct Clocks<'a> {
    build_clock: &'a mut dyn FnMut() -> Result<String, Refusal>,
    now: &'a mut dyn FnMut() -> Result<String, Refusal>,
    ids: &'a mut dyn FnMut() -> Result<String, Refusal>,
}

// Only the refresh coordinator may join its own pending pairing transaction.
// Public plain processing continues to refuse an ambient caller transaction.
fn build_in_transaction<'a>(
    conn: &'a Connection,
    prebuild: &mut impl Prebuild,
    clocks: Clocks<'_>,
    progress: &mut impl FnMut(&'static str),
    writes: &mut impl storage::WriteObserver,
    checkpoint: storage::DeferredCheckpoint<'a>,
    reserve_writer: bool,
) -> Result<Committed<'a>, Refusal> {
    let Clocks {
        build_clock,
        mut now,
        mut ids,
    } = clocks;
    let cache = storage::RebuildCache::enter(conn)?;
    writes.check()?;
    if reserve_writer {
        progress("writer_wait");
        writes.check()?;
        conn.execute_batch("BEGIN IMMEDIATE")?;
    } else if conn.transaction_state(Some("main"))?
        != kassiber_store::rusqlite::TransactionState::Write
    {
        return Err(Refusal::new(
            "RuntimeError",
            "journal refresh requires its reserved writer",
        ));
    }
    let _transaction = Transaction(conn);
    progress("preparing");
    writes.check()?;
    let mut profile = prebuild.resolve(conn)?;
    crate::book_calendar(conn, &mut profile)?;
    kassiber_custody::journal_support::require_tax_processing(&profile)
        .map_err(|(family, message)| Refusal::new(family, message))?;
    conn.execute_batch("SAVEPOINT journals_process")?;
    progress("repairing");
    writes.check()?;
    let before_inputs = conn.total_changes();
    let repairs = prebuild.repair(conn, &mut profile)?;
    progress("pricing");
    writes.check()?;
    let auto_priced = prebuild.price(conn, &profile)?;
    if conn.total_changes() != before_inputs {
        writes.inputs_changed()?;
    }
    progress("building");
    writes.check()?;
    let clock = build_clock()?;
    let span = crate::timing::span("snapshot_load");
    let loaded = loader::load(conn, codec::from_json(&profile)?, &clock).map_err(load_error)?;
    let snapshot = loaded.into_custody().map_err(load_error)?;
    drop(span);
    let committed = with_ledger(&profile, &snapshot, |state, _, _, operands| {
        writes.inspect(state, operands)?;
        progress("storing");
        writes.check()?;
        let span = crate::timing::span("persistence_commit");
        let stored_at = now()?;
        let stored = persistence::store_ledger_state_with_clock(
            conn, &profile, state, &stored_at, &mut now, &mut ids, writes,
        )?;
        let mut quantity_counts = serde_json::to_value(&stored.quantity_counts)
            .map_err(|error| Refusal::new("ValueError", error.to_string()))?;
        quantity_counts["differences"] = json!(crate::array(&state.quantity_differences).len());
        quantity_counts["blocked"] =
            json!(!crate::array(&state.custody_quantity["issues"]).is_empty());
        quantity_counts["blocked_from"] =
            state.custody_quantity["tax_eligibility"]["blocked_from"].clone();
        let mut payload = json!({
            "profile": profile["label"], "entries_created": state.entries.len(),
            "quarantined": stored.quarantines.len(),
            "transfers_detected": crate::array(state.custody_transfers).len(),
            "cross_asset_pairs": crate::array(state.cross_asset_pairs).len(),
            "auto_priced": auto_priced, "processed_transactions": stored.processed_transactions,
            "processed_at": stored.processed_at,
            "custody_quantity": quantity_counts,
        });
        if crate::truth(&state.direct_swap_payouts) {
            payload["direct_swap_payouts"] = json!(crate::array(&state.direct_swap_payouts).len());
        }
        for (key, value) in [
            ("warnings", state.warnings),
            (
                "custody_component_blockers",
                state.custody_component_blockers,
            ),
        ] {
            if crate::truth(value) {
                payload[key] = value.clone();
            }
        }
        for (key, value) in [
            ("source_overlap_repair", repairs.source_overlap_repair),
            ("source_overlap_warning", repairs.source_overlap_warning),
        ] {
            if let Some(value) = value {
                payload[key] = value;
            }
        }
        if let Some(once) = repairs.counted_once {
            payload["counted_once"] = once;
        }
        if !repairs.wallets_joined.is_empty() {
            payload["wallets_joined"] = json!(repairs.wallets_joined);
        }
        if repairs.custody_pair_evidence_repairs != 0 {
            payload["custody_pair_evidence_repairs"] = json!(repairs.custody_pair_evidence_repairs);
        }
        if stored.filed_report_impacts_resolved != 0 {
            payload["filed_report_impacts_resolved"] = json!(stored.filed_report_impacts_resolved);
        }
        let ordered_payload = ordered::payload(&payload)?;
        writes.check()?;
        let commit = kassiber_custody::timing::span("commit");
        conn.execute_batch("RELEASE journals_process; COMMIT")?;
        drop(commit);
        drop(span);
        progress("complete");
        cache.restore()?;
        Ok(Committed {
            payload,
            ordered_payload,
            checkpoint,
        })
    });
    drop(snapshot);
    committed
}

/// The custody, fusion, engine and render steps of `journals process` over a
/// loaded snapshot, without storage: `then` receives the journal state the
/// process stores. The replay bundle recomputes through this same path, so
/// its outputs are the ones processing would store.
pub(crate) fn render_loaded<R>(
    profile: &Value,
    snapshot: &Snapshot,
    then: impl FnOnce(&crate::JournalState<'_>) -> Result<R, Refusal>,
) -> Result<R, Refusal> {
    with_ledger(profile, snapshot, |state, _, _, _| then(state))
}

/// The snapshot profile's `[refund, customer payment]` transaction ids.
pub(crate) const REFUNDS: &str = "refund_sales";

/// Names the rows of the payments each refund pays back.
fn name_returns(request: &mut Value, refunds: Option<&Value>) {
    let refunds = refunds.and_then(Value::as_array);
    let (Some(refunds), Some(rows)) = (refunds, request["rows"].as_array_mut()) else {
        return;
    };
    let mut sales = std::collections::HashMap::<&str, Vec<&str>>::new();
    for link in refunds {
        if let (Some(refund), Some(sale)) = (link[0].as_str(), link[1].as_str()) {
            sales.entry(refund).or_default().push(sale);
        }
    }
    let mut paid = std::collections::HashMap::<String, Vec<Value>>::new();
    for row in rows.iter().filter(|row| row["direction"] == "inbound") {
        if let Some(anchor) = row["anchor"].as_str() {
            let ids = paid.entry(anchor.to_owned()).or_default();
            ids.push(row["id"].clone());
        }
    }
    for row in rows.iter_mut().filter(|row| row["direction"] == "outbound") {
        let sales = row["anchor"].as_str().and_then(|id| sales.get(id));
        let ids: Vec<Value> = sales
            .into_iter()
            .flatten()
            .filter_map(|sale| paid.get(*sale))
            .flatten()
            .cloned()
            .collect();
        if !ids.is_empty() {
            row["returns"] = Value::Array(ids);
        }
    }
}

/// Comparisons borrow the exact finalized request used to render the baseline.
pub(crate) fn with_ledger<R>(
    profile: &Value,
    snapshot: &Snapshot,
    then: impl FnOnce(
        &crate::JournalState<'_>,
        Option<&Value>,
        &kassiber_tax_core::ledger::response::LedgerResponse,
        &boundary::RenderOperands<'_>,
    ) -> Result<R, Refusal>,
) -> Result<R, Refusal> {
    let span = crate::timing::span("custody");
    let stages = kassiber_custody::run_loaded(snapshot, true).map_err(custody_error)?;
    drop(span);
    let span = crate::timing::span("render_input");
    let wallets = wallet_refs(snapshot);
    let custody = render_inputs(snapshot, &stages, &wallets)?;
    let refs = wallets
        .iter()
        .map(|w| (w["id"].clone(), w.clone()))
        .collect::<Vec<_>>();
    drop(span);
    let span = crate::timing::span("fusion_engine");
    let request_span = crate::timing::span("fusion_request");
    let mut outcome = ledger_request::build_request_rows(
        profile,
        &custody.projection_rows,
        crate::array(&custody.projection["intra_pairs"]),
        crate::array(&custody.projection["cross_asset_pairs"]),
        &refs,
        "ledger",
    )
    .map_err(fusion_error)?;
    if let ledger_request::Outcome::Request(request) = &mut outcome {
        name_returns(request, snapshot.profile.get(REFUNDS));
    }
    drop(request_span);
    let engine_span = crate::timing::span("engine_boundary");
    let (request, response) = match &outcome {
        ledger_request::Outcome::Empty => (None, boundary::empty_response()),
        ledger_request::Outcome::Request(request) => {
            (Some(request), crate::engine::ledger(request)?)
        }
    };
    drop(engine_span);
    drop(span);
    let render_span = crate::timing::span("render_boundary");
    let operands = custody.operands(snapshot, &stages);
    let state = boundary::build_operands(profile, &operands, &wallets, &response, String::new)?;
    drop(render_span);
    let result = then(&state, request, &response, &operands);
    let span = kassiber_custody::timing::span("drops");
    drop(state);
    drop(response);
    drop(custody);
    drop(stages);
    drop(span);
    result
}

fn load_error(error: loader::Error) -> Refusal {
    match error {
        loader::Error::Reference(error) => error,
        other => Refusal::new("RuntimeError", other.to_string()),
    }
}
fn custody_error(error: kassiber_custody::Refusal) -> Refusal {
    let family = match error.code.as_str() {
        "ValueError" | "TypeError" | "KeyError" | "OverflowError" => error.code.as_str(),
        _ => "AppError",
    };
    let mut refusal = Refusal::new(family, error.message);
    refusal.hint = error.hint;
    refusal.details = error.details;
    if family == "AppError" {
        refusal.code = Some(error.code);
        // Python's only source of this message is `dec()`, which raises it
        // from the decimal module's ConversionSyntax.
        if refusal.message.starts_with("Invalid decimal value: ") {
            let mut cause = Refusal::new(
                "InvalidOperation",
                "[<class 'decimal.ConversionSyntax'>]".to_owned(),
            );
            cause.retryable = None;
            refusal.cause = Some(Box::new(cause));
        }
    }
    refusal
}
fn fusion_error(error: ledger_request::Refusal) -> Refusal {
    let mut refusal = Refusal::new(error.family, error.message);
    refusal.code = error.code.map(str::to_owned);
    refusal.hint = error.hint.map(String::from);
    if let (Some(order), Some(map)) = (error.details_order, error.details.as_object()) {
        refusal.ordered_details = order
            .iter()
            .filter_map(|key| Some((*key, map.get(*key)?)))
            .map(|(key, value)| {
                Ok((
                    kassiber_pyjson::Key::from(key),
                    kassiber_custody::codec::from_json(value)?,
                ))
            })
            .collect::<Result<Vec<_>, String>>()
            .ok()
            .filter(|pairs| pairs.len() == map.len())
            .map(kassiber_pyjson::Value::Dict);
    }
    refusal.details = *error.details;
    refusal.invariant = error.invariant.map(str::to_owned);
    refusal.error_class = error.invariant.map(|_| "RequestError".into());
    refusal
}

fn wallet_refs(snapshot: &Snapshot) -> Vec<Value> {
    snapshot
        .wallets
        .iter()
        .map(|w| {
            Value::Object(
                w.iter()
                    .filter(|(k, _)| {
                        !["config_json", "config_text_mentions_samourai"].contains(&k.as_str())
                    })
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            )
        })
        .collect()
}

/// The custody operands as the JSON adapter's object holds them, except the
/// finalized rows and the quantity observations and postings, which are views
/// of the stages.
struct RenderContext<'s> {
    quantity: Value,
    quantity_views: QuantityViews<'s>,
    projection: Value,
    projection_rows: Vec<RowView<'s>>,
    native_reconciliations: Value,
    roles: Value,
    loan_legs: Vec<Value>,
    transfers: Value,
    ignored: Value,
    accounting: Value,
    warnings: Value,
    rates: Value,
}

impl<'s> RenderContext<'s> {
    fn operands<'a>(
        &'a self,
        snapshot: &'a Snapshot,
        stages: &'a Stages,
    ) -> boundary::RenderOperands<'a> {
        boundary::RenderOperands {
            rows: snapshot.rows(),
            owned_index: snapshot.owned_index.as_ref().unwrap_or(&Value::Null),
            loan_legs: &self.loan_legs,
            channel_roles: &self.roles,
            components: crate::array(&stages.components["components"]),
            component_blockers: &stages.components["blockers"],
            native_reconciliations: crate::array(&self.native_reconciliations),
            quantity: &self.quantity,
            direct_payout_records: crate::array(&self.quantity["reviewed_direct_payouts"]),
            transfers: &self.transfers,
            projection: &self.projection,
            ignored: &self.ignored,
            accounting_ignored: &self.accounting,
            warnings: &self.warnings,
            rates: &self.rates,
            projection_rows: Some(&self.projection_rows),
            quantity_views: Some(&self.quantity_views),
        }
    }
}

fn render_inputs<'s>(
    snapshot: &'s Snapshot,
    stages: &'s Stages,
    wallets: &[Value],
) -> Result<RenderContext<'s>, Refusal> {
    let span = kassiber_custody::timing::span("render.quantity");
    let (quantity, quantity_views) = stages.quantity.json_with_views(stage_value)?;
    drop(span);
    let projection = stages
        .finalized_projection
        .as_ref()
        .ok_or_else(|| Refusal::new("RuntimeError", "journal processing requires finalization"))?;
    let span = kassiber_custody::timing::span("render.context");
    let (roles, ignored, accounting) =
        kassiber_custody::interpretation::journal_context(snapshot, stages)?;
    drop(span);
    let refs = Value::Object(
        wallets
            .iter()
            .map(|w| (crate::string(&w["id"]), w.clone()))
            .collect(),
    );
    let transfers = kassiber_custody::quantity::transfers::transfer_rows(
        &quantity_views.observations,
        crate::array(&quantity["projection"]["decisions"]),
        crate::array(&quantity["tax_eligibility"]["eligible_decisions"]),
        &refs,
    )?;
    let native_reconciliations = match &stages.interpretation {
        kassiber_pyjson::Value::Dict(items) => items.iter().find_map(|(key, value)|
            matches!(key, kassiber_pyjson::Key::Str(key) if key.is("native_component_reconciliations"))
                .then_some(value)),
        _ => None,
    };
    let native_reconciliations = native_reconciliations
        .map(stage_value)
        .transpose()?
        .unwrap_or(Value::Null);
    let span = kassiber_custody::timing::span("render.projection");
    let (projection, projection_rows) =
        projection.json_with_views(&snapshot.transactions, stage_value)?;
    drop(span);
    Ok(RenderContext {
        quantity,
        quantity_views,
        projection,
        projection_rows,
        native_reconciliations,
        roles,
        loan_legs: snapshot
            .loan_legs
            .iter()
            .map(|row| Value::Object(row.clone().into_map()))
            .collect(),
        transfers,
        ignored: json!(ignored),
        accounting: json!(accounting),
        warnings: json!(warnings(snapshot, wallets)),
        rates: crate::pipeline::rates(&snapshot.rate_rows)?,
    })
}

fn stage_value(value: &kassiber_pyjson::Value) -> Result<Value, Refusal> {
    use kassiber_pyjson::{Key, Value as Py};
    Ok(match value {
        Py::Null => Value::Null,
        Py::Bool(v) => json!(v),
        Py::Int(v) => serde_json::from_str(&v.to_string())
            .map_err(|e| Refusal::new("ValueError", e.to_string()))?,
        Py::Float(v) if v.is_infinite() => serde_json::from_str(if v.is_sign_negative() {
            "-1e999"
        } else {
            "1e999"
        })
        .expect("infinite scalar transport"),
        Py::Float(v) if v.is_nan() => {
            return Err(Refusal::new(
                "NotImplementedError",
                "R4-11 NaN stage transport is not integrated",
            ))
        }
        Py::Float(v) => json!(v),
        Py::Decimal(v) => json!({"$decimal":v.to_string()}),
        Py::Bytes(_) => codec::to_json(value),
        Py::Str(v) => json!(v.as_str().ok_or_else(|| Refusal::new(
            "NotImplementedError",
            "R4-11 surrogate stage transport is not integrated"
        ))?),
        Py::List(v) => Value::Array(v.iter().map(stage_value).collect::<Result<_, _>>()?),
        Py::Dict(v) => Value::Object(
            v.iter()
                .map(|(key, value)| {
                    let Key::Str(key) = key else {
                        return Err(Refusal::new(
                            "NotImplementedError",
                            "R4-11 non-string stage keys are not integrated",
                        ));
                    };
                    let key = key.as_str().ok_or_else(|| {
                        Refusal::new(
                            "NotImplementedError",
                            "R4-11 surrogate stage transport is not integrated",
                        )
                    })?;
                    Ok((key.to_owned(), stage_value(value)?))
                })
                .collect::<Result<_, Refusal>>()?,
        ),
    })
}

fn warnings(snapshot: &Snapshot, wallets: &[Value]) -> Vec<Value> {
    let mut labels = BTreeMap::<String, Vec<String>>::new();
    for w in wallets {
        if crate::truth(&w["label"]) {
            labels
                .entry(crate::string(&w["label"]))
                .or_default()
                .push(crate::string(&w["id"]));
        }
    }
    let mut warnings = Vec::new();
    for (label, mut ids) in labels {
        if ids.len() < 2 {
            continue;
        }
        ids.sort();
        warnings.push(json!({"code":"duplicate_wallet_label", "label":label,"wallet_ids":ids,
            "message":format!("{} wallets share the label '{}'. Reports key holdings by wallet label, so their balances merge and a derived self-transfer can be attributed to the wrong wallet. Rename them to be unique.", ids.len(),label)}));
    }
    warnings.extend(
        snapshot
            .ownership_warnings
            .iter()
            .map(|m| json!({"code":"ownership_index","message":m})),
    );
    warnings
}

/// What a proof of the book's calculation starts from.
#[derive(PartialEq)]
pub struct Calculation {
    /// Exact finalized private operands. Never include them in a reply.
    pub ledger: Vec<u8>,
    /// Private rendering input for the full PDF only. The persisted
    /// wallet totals have already lost precision to SQLite REAL.
    pub wallet_basis: Option<kassiber_reports::ProofBasis>,
    /// What the proof will show of them: the country's rules, the method and
    /// the yearly totals.
    pub totals: Value,
}

/// The caller holds a read snapshot. `year` asks for that year's tax form
/// instead of every year's totals.
pub fn proof_request(
    conn: &Connection,
    profile: kassiber_pyjson::Value,
    as_of: &str,
    year: Option<i32>,
    display: Option<&kassiber_tax_core::ledger::figures::Display>,
) -> Result<Calculation, Refusal> {
    let snapshot = loader::load_read_snapshot(conn, profile, as_of)
        .map_err(load_error)?
        .into_custody()
        .map_err(load_error)?;
    let profile = serde_json::to_value(&snapshot.profile)
        .map_err(|_| Refusal::new("AppError", "invalid profile"))?;
    with_ledger(&profile, &snapshot, |state, request, response, _| {
        if !state.quarantines.is_empty() || !response.quarantines.is_empty() {
            return Err(Refusal::new(
                "AppError",
                "calculation requires a ledger without quarantine",
            ));
        }
        let request = request.ok_or_else(|| Refusal::new("AppError", "no ledger"))?;
        use serde::Deserialize;
        let typed = LedgerRequest::deserialize(request)
            .map_err(|_| Refusal::new("AppError", "invalid ledger"))?;
        let refused = || Refusal::new("AppError", "no totals");
        let years = realized(&typed, response).map_err(|_| refused())?;
        let years = answer(&typed, years, year).map_err(|_| refused())?;
        if years.as_array().is_none_or(Vec::is_empty) {
            return Err(Refusal::new("AppError", "nothing was realized"));
        }
        let mut totals = json!({
            "engine": response.engine_version,
            "policy": typed.policy.country,
            "method": typed.policy.method,
            "pool_scope": typed.policy.pool_scope,
            "years": years,
        });
        let mut wallet_basis = None;
        if let Some(display) = display {
            use bitcoin_hashes::{sha256, Hash};
            let mut rows = kassiber_tax_core::ledger::figures::calculate(&typed, response, display)
                .map_err(|_| refused())?;
            let bytes = rows.encode().map_err(|_| refused())?;
            totals["figures"] = json!(sha256::Hash::hash(&bytes).to_byte_array());
            let mut basis = BTreeMap::new();
            for (key, holding) in &state.wallet_holdings.pairs {
                let [Value::String(wallet), _, _, Value::String(asset)] = key.as_slice() else {
                    return Err(refused());
                };
                if basis
                    .insert(
                        (wallet.clone(), asset.clone()),
                        holding.cost_basis.0.clone(),
                    )
                    .is_some()
                {
                    return Err(refused());
                }
            }
            wallet_basis = Some(basis);
        }
        let ledger =
            kassiber_tax_core::ledger::advice::encode(typed, display).map_err(|_| refused())?;
        Ok(Calculation {
            ledger,
            totals,
            wallet_basis,
        })
    })
}
