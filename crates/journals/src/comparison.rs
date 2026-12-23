//! Replay several policies over one immutable finalized projection. This
//! service cannot publish a report or replace the active book's journals.
use crate::{array, boundary::joins, loader, process, scalar, service, Refusal};
use kassiber_custody::codec;
use kassiber_envelope::{get, py_str, AppError};
use kassiber_pydecimal::{Context, Decimal};
use kassiber_pyjson::Value as Py;
use kassiber_setup::{book_settings, Sources};
use kassiber_store::rusqlite::Connection;
use kassiber_tax_core::{
    ledger::{
        request::LedgerRequest,
        response::{EntryOut, LedgerResponse},
    },
    manifest::EntryType,
    scenarios::{self, Variant},
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

mod activity;
mod plan;
mod sale;
pub use plan::Prepared;

type Result<T> = std::result::Result<T, Refusal>;
fn invalid(message: impl Into<String>) -> Refusal {
    AppError::new("validation", message.into()).into()
}
fn present<'a>(args: &'a Py, key: &str) -> Option<&'a Py> {
    get(args, key).filter(|x| !matches!(x, Py::Null))
}

pub fn dispatch(
    conn: &Connection,
    operation: &str,
    args: &Py,
    sources: &dyn Sources,
) -> std::result::Result<Py, AppError> {
    dispatch_with(conn, operation, args, sources, &mut None)
}

/// [`dispatch`], keeping the book a planned sale loaded in `kept`: the next
/// question about the unchanged book skips the load.
pub fn dispatch_with(
    conn: &Connection,
    operation: &str,
    args: &Py,
    sources: &dyn Sources,
    kept: &mut Option<Prepared>,
) -> std::result::Result<Py, AppError> {
    let save = match operation {
        "profiles.configure" | "ui.profiles.update" => true,
        "profiles.settings" | "ui.profiles.settings" => false,
        _ => return Err(AppError::new("validation", "Unknown profile operation.")),
    };
    if operation.starts_with("ui.")
        && (present(args, "profile_id").is_none()
            || save
                && (present(args, "expected_input_version").is_none()
                    || present(args, "expected_snapshot").is_none()))
    {
        return Err(AppError::new(
            "validation",
            "Select a book and compare the current inputs before saving.",
        ));
    }
    if !save {
        let detail = Detail::of(operation, args)?;
        return read_comparison(conn, args, sources, detail, kept)
            .map_err(service::application_error);
    }
    let run = || -> Result<Py> {
        let tx = kassiber_store::write_transaction(conn)?;
        let result = compare(&tx, args, sources, true, None, &mut None)?;
        let result = codec::from_json(&result)?;
        tx.commit()?;
        Ok(result)
    };
    run().map_err(service::application_error)
}

/// A read about one sale instead of a list of variants.
enum Detail {
    /// How a booked sale was calculated.
    Booked(sale::Selection),
    /// What a sale would cost that has not happened.
    Planned(plan::Sell),
}

impl Detail {
    fn of(operation: &str, args: &Py) -> std::result::Result<Option<Self>, AppError> {
        let object = match present(args, "compare") {
            Some(raw @ Py::Str(_)) => serde_json::from_str(&py_str(raw)).unwrap_or(Value::Null),
            Some(raw) => codec::to_json(raw),
            None => Value::Null,
        };
        if object.get("sell").is_some() {
            return plan::Sell::parse(&object).map(|sell| Some(Self::Planned(sell)));
        }
        if operation != "ui.profiles.settings" || !object.is_object() {
            return Ok(None);
        }
        serde_json::from_value(object)
            .map(|selection| Some(Self::Booked(selection)))
            .map_err(|_| AppError::new("validation", "Expected a sale year and index."))
    }
}

fn read_comparison(
    conn: &Connection,
    args: &Py,
    sources: &dyn Sources,
    detail: Option<Detail>,
    kept: &mut Option<Prepared>,
) -> Result<Py> {
    let tx = conn.unchecked_transaction()?;
    let result = compare(&tx, args, sources, false, detail, kept);
    kassiber_store::debug_assert_no_write(&tx, true, "tax comparison");
    tx.rollback()?;
    Ok(codec::from_json(&result?)?)
}

fn input_bound(rule: &Variant) -> bool {
    !rule.specific.is_empty() || !rule.portfolio_values.is_empty()
}

fn compare(
    conn: &Connection,
    args: &Py,
    sources: &dyn Sources,
    save: bool,
    detail: Option<Detail>,
    kept: &mut Option<Prepared>,
) -> Result<Value> {
    let (_, row) = book_settings::select_book(conn, args)?;
    let settings = book_settings::settings(conn, &row)?;
    let policy = codec::to_json(&book_settings::policy_snapshot(&settings));
    let settings = codec::to_json(&settings);
    let id = settings["profile_id"]
        .as_str()
        .ok_or_else(|| invalid("Book required."))?;
    if let Some(version) = present(args, "expected_input_version") {
        if codec::to_json(version) != settings["journal_input_version"] {
            return Err(AppError::new(
                "stale_input",
                "Book inputs changed. Review the comparison again.",
            )
            .into());
        }
    }
    let dry = match present(args, "dry_run") {
        None => false,
        Some(Py::Bool(v)) => *v,
        _ => return Err(invalid("Expected a boolean dry_run.")),
    };
    if save
        && book_settings::CHANGE_KEYS
            .iter()
            .any(|k| present(args, k).is_some())
    {
        return Err(invalid(
            "Save a variant separately from any change to the active policy.",
        ));
    }
    let key = if save { "save_variant" } else { "compare" };
    let raw = present(args, key).ok_or_else(|| invalid("Missing comparison."))?;
    let raw = if matches!(raw, Py::Str(_)) {
        py_str(raw)
    } else {
        scalar::encode(raw).map_err(|_| invalid("Invalid comparison."))?
    };
    if raw.len() > 65536 {
        return Err(invalid("Comparison exceeds 64 KiB."));
    }
    let mut saved = if settings["variants"].is_null() {
        vec![]
    } else {
        settings["variants"]
            .as_array()
            .cloned()
            .ok_or_else(|| invalid("Invalid stored variants."))?
    };
    let raw_saved = raw == "saved";
    let mut revision_check = None;
    let variants: Vec<Variant> = if detail.is_some() {
        vec![]
    } else if save {
        vec![serde_json::from_str(&raw)
            .map_err(|_| invalid("Expected one variant object with a name and supported rules."))?]
    } else if let Some(rev) = raw
        .strip_prefix("revision:")
        .or_else(|| raw.strip_prefix("saved:"))
    {
        let n = rev
            .parse::<u64>()
            .map_err(|_| invalid("Expected a revision number."))?;
        let stored = saved
            .iter()
            .find(|v| v["revision"] == n && v["policy"] == policy)
            .ok_or_else(|| invalid("Revision unavailable for this book policy."))?;
        let variant: Variant = serde_json::from_value(stored["rules"].clone())
            .map_err(|_| invalid("Invalid stored variant."))?;
        // A replay always checks the historical result. Reapplying one rule
        // uses the same input restrictions as comparing all saved rules.
        if raw.starts_with("revision:") || input_bound(&variant) {
            revision_check = Some(stored.clone());
        }
        vec![variant]
    } else if raw == "saved" {
        let mut latest = BTreeMap::new();
        for v in &saved {
            if v["policy"] == policy {
                let variant: Variant = serde_json::from_value(v["rules"].clone())
                    .map_err(|_| invalid("Invalid stored variant."))?;
                latest.insert(variant.name.clone(), variant);
            }
        }
        latest.into_values().collect()
    } else {
        serde_json::from_str(&raw)
            .map_err(|_| invalid("Expected an array of named variants with supported tax rules."))?
    };
    let names: BTreeSet<_> = variants.iter().map(|v| v.name.trim()).collect();
    if (variants.is_empty() && detail.is_none())
        || variants.len() > 12
        || names.len() != variants.len()
    {
        return Err(invalid(
            "Choose 1 to 12 uniquely named variants for the current book policy.",
        ));
    }
    let current:bool=conn.query_row(&format!("SELECT coalesce(last_processed_at,'')<>'' AND last_processed_input_version=journal_input_version
        AND last_processed_tx_count=(SELECT count(*) FROM transactions WHERE profile_id=p.id AND excluded=0)
        AND {} FROM profiles p WHERE id=?",kassiber_store::semantics::current_sql("p")),[id],|r|r.get(0))?;
    if !current {
        return Err(AppError::new(
            "journals_stale",
            "Process current journal inputs before comparing tax variants.",
        )
        .into());
    }
    let mut profile = loader::convert(row.clone()).map_err(|e| invalid(e.to_string()))?;
    crate::book_calendar(conn, &mut profile)?;
    let at = get(&row, "last_processed_at")
        .map(py_str)
        .ok_or_else(|| invalid("Process journals first."))?;
    let activity = matches!(present(args, "include_activity"), Some(Py::Bool(true)));
    let offsets = activity::offsets(args, activity, variants.len())?;
    let cut = (detail.is_some() || activity)
        .then(|| kassiber_reports::tax_years::Cut::of(conn, &row))
        .transpose()?;
    let key = plan::Key {
        profile: id.to_owned(),
        input_version: settings["journal_input_version"].clone(),
        processed_at: at.clone(),
    };
    if let (Some(Detail::Planned(sell)), Some(cut)) = (&detail, cut) {
        if let Some(book) = kept.as_ref().filter(|book| book.key == key) {
            return planned(conn, args, sources, sell, &settings, cut, book);
        }
        // Another book, or this one before a change.
        *kept = None;
    }
    let snapshot = loader::load_read_snapshot(conn, row, &at)
        .and_then(|s| s.into_custody())
        .map_err(|e| invalid(e.to_string()))?;
    let mut save_digest = None;
    let mut result = process::with_ledger(&profile, &snapshot, |state, raw, baseline, c| {
        if !state.quarantines.is_empty()
            || !array(&state.custody_quantity["issues"]).is_empty()
            || !array(state.custody_component_blockers).is_empty()
            || !joins::explained(c, &state.quantity_differences)?
            // The marks explain a return that is short, too. The reports
            // refuse it, because the missing part may be a sale.
            || kassiber_transactions::loans::needs_review(conn, id)?
        {
            return Err(AppError::new(
                "comparison_blocked",
                "Resolve open custody, balance or valuation issues before comparing.",
            )
            .into());
        }
        if raw.is_none() && matches!(detail, Some(Detail::Planned(_))) {
            return Err(
                AppError::new("nothing_to_sell", "This book holds no Bitcoin to sell.").into(),
            );
        }
        let raw = raw.ok_or_else(|| invalid("No finalized tax rows."))?;
        let snapshot_hash = crate::evidence_summary::sha256_hex(&raw.to_string());
        if present(args, "expected_snapshot").is_some_and(|x| py_str(x) != snapshot_hash) {
            return Err(AppError::new(
                "stale_input",
                "The journal snapshot changed. Compare again.",
            )
            .into());
        }
        let request: LedgerRequest =
            serde_json::from_value(raw.clone()).map_err(|_| invalid("Invalid ledger input."))?;
        if let (Some(detail), Some(cut)) = (detail, cut) {
            return match detail {
                Detail::Booked(selection) => {
                    let detail = sale::explain(selection, cut, &request, baseline)?;
                    Ok(
                        json!({"profile_id":id,"input_version":settings["journal_input_version"],"snapshot_sha256":snapshot_hash,"planning_only":true,"report_ready":false,"sale":detail}),
                    )
                }
                Detail::Planned(sell) => {
                    let book = Prepared::new(key, snapshot_hash, request, baseline, state)?;
                    let book = kept.insert(book);
                    planned(conn, args, sources, &sell, &settings, cut, book)
                }
            };
        }
        let original = Figures::new(baseline)?;
        // Local references for group and lot elections. No notes, source
        // configuration, addresses or raw transaction payloads.
        let references = request
            .rows
            .iter()
            .take(250)
            .map(|row| {
                json!({
                    "row":row.id,"wallet_id":row.wallet_id,"asset":row.asset,
                    "at":row.ts.raw(),"direction":row.direction,"kind":row.kind,
                    "msat":row.amount_msat,"fee_msat":row.fee_msat
                })
            })
            .collect::<Vec<_>>();
        let mut comparisons = vec![];
        let timeline = activity.then(|| activity::timeline(&request));
        for variant in &variants {
            let pinned = revision_check.as_ref().or_else(|| {
                if raw_saved && input_bound(variant) {
                    saved
                        .iter()
                        .rev()
                        .find(|v| v["policy"] == policy && v["rules"]["name"] == variant.name)
                } else {
                    None
                }
            });
            if pinned.is_some_and(|v| {
                v["snapshot_sha256"] != snapshot_hash
                    || v["engine_version"] != baseline.engine_version
                    || v["input_version"] != settings["journal_input_version"]
            }) {
                return Err(AppError::new(
                    "stale_input",
                    "This revision is tied to a different snapshot. Review its original inputs.",
                )
                .into());
            }
            let alternative =
                kassiber_tax_core::sequential(|| scenarios::replay(&request, variant))
                    .map_err(|e| invalid(e.inner.message))?;
            if !alternative.ledger.quarantines.is_empty() {
                return Err(AppError::new(
                    "scenario_blocked",
                    "These rules leave transactions unresolved. The book itself is complete.",
                )
                .into());
            }
            let mut figures = Figures::new(&alternative.ledger)?;
            for adjustment in &alternative.adjustments {
                figures.adjust(adjustment)?;
            }
            let (mut difference, mut changed) = figures.difference(&original, variant)?;
            if !activity || save || pinned.is_some() {
                difference["changes"] = figures.window(&original, &changed, 0);
            }
            // Revisions always hash the canonical ID-ordered result, independently
            // of the page and the order in which the desktop browses it.
            if save || pinned.is_some() {
                let digest = crate::evidence_summary::sha256_hex(&difference.to_string());
                if pinned.is_some_and(|v| v["result_sha256"] != digest) {
                    return Err(AppError::new(
                        "comparison_drift",
                        "The stored calculation no longer reproduces.",
                    )
                    .into());
                }
                if save {
                    save_digest = Some(digest);
                }
            }
            if let Some(times) = &timeline {
                let offset = offsets[comparisons.len()];
                if offset > 0 && offset >= changed.len() {
                    return Err(invalid("Activity page unavailable."));
                }
                changed.sort_by_cached_key(|id| times.get(id).copied().unwrap_or(i64::MAX));
                difference["changes"] = figures.window(&original, &changed, offset);
                difference["offset"] = json!(offset);
                activity::limit_lots(&mut difference);
            }
            comparisons.push(difference);
        }
        let mut report = json!({"profile_id":id,"input_version":settings["journal_input_version"],"as_of":at,
            "row_references":references,"row_count":request.rows.len(),
            "snapshot_sha256":snapshot_hash,"planning_only":true,"report_ready":false,"policy":policy,"baseline":original.summary()?,
            "engine_version":baseline.engine_version});
        // Presentation metadata stays outside the pinned variant digest.
        if let Some(cut) = cut {
            report["activity"] = activity::project(&request, &comparisons, cut)?;
        }
        report["variants"] = Value::Array(comparisons);
        Ok(report)
    })?;
    if save {
        let rule = &variants[0];
        let revision = saved.len() + 1;
        let names: BTreeSet<_> = saved
            .iter()
            .filter(|v| v["policy"] == policy)
            .filter_map(|v| v["rules"]["name"].as_str())
            .chain(std::iter::once(rule.name.as_str()))
            .collect();
        if names.len() > 12 {
            return Err(invalid("At most twelve named variants per policy."));
        }
        result["revision"] = json!(revision);
        result["dry_run"] = json!(dry);
        if !dry {
            saved.push(json!({"revision":revision,"recorded_at":sources.now(conn)?,"input_version":settings["journal_input_version"],
                "policy":policy,"rules":rule,"engine_version":result["engine_version"],
                "snapshot_sha256":result["snapshot_sha256"],"result_sha256":save_digest.ok_or_else(||invalid("Missing comparison digest."))?,
                "baseline":result["baseline"],"summary":{ "realized_gain":result["variants"][0]["realized_gain"],"remaining_basis":result["variants"][0]["remaining_basis"],"income":result["variants"][0]["income"],"years":result["variants"][0]["years"]}}));
            let encoded = Value::Array(saved).to_string();
            if encoded.len() > 4 * 1024 * 1024 {
                return Err(invalid("Stored scenarios exceed 4 MiB."));
            }
            conn.execute("INSERT INTO settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
              [format!("tax.variants.profile.{id}"),encoded])?;
        }
    }
    Ok(result)
}

/// The answer to a planned sale on the loaded `book`.
fn planned(
    conn: &Connection,
    args: &Py,
    sources: &dyn Sources,
    sell: &plan::Sell,
    settings: &Value,
    cut: kassiber_reports::tax_years::Cut<'_>,
    book: &Prepared,
) -> Result<Value> {
    if present(args, "expected_snapshot").is_some_and(|x| py_str(x) != book.snapshot) {
        return Err(AppError::new(
            "stale_input",
            "The journal snapshot changed. Compare again.",
        )
        .into());
    }
    let options = plan::options(sell, &sources.now(conn)?, settings, cut, book)?;
    Ok(
        json!({"profile_id":settings["profile_id"],"input_version":settings["journal_input_version"],"snapshot_sha256":book.snapshot,"planning_only":true,"report_ready":false,"planned_sale":options}),
    )
}

struct Figures {
    gain: Decimal,
    income: Decimal,
    remaining: Decimal,
    years: BTreeMap<i32, Decimal>,
    rows: BTreeMap<String, Vec<Value>>,
}

fn amount(n: &Decimal) -> Result<String> {
    Ok(n.to_fixed_string()?)
}
impl Figures {
    fn new(response: &LedgerResponse) -> Result<Self> {
        let mut years = BTreeMap::new();
        let mut gain = Decimal::zero();
        let mut income = Decimal::zero();
        let mut remaining = Decimal::zero();
        for row in &response.tax_summary {
            if !matches!(
                row.transaction_type,
                "sell" | "gift" | "donate" | "fee" | "move" | "lost"
            ) {
                continue;
            }
            let year = years.entry(row.year).or_insert_with(Decimal::zero);
            *year = year.add(&row.gain_loss.0, &Context::RP2)?;
            gain = gain.add(&row.gain_loss.0, &Context::RP2)?;
        }
        for h in &response.holdings {
            remaining = remaining.add(&h.cost_basis.0, &Context::RP2)?;
        }
        let mut rows = BTreeMap::<String, Vec<Value>>::new();
        for e in &response.entries {
            if let EntryOut::Realized(d) = e {
                if d.entry_type == EntryType::Income {
                    income = income.add(&d.gain_loss.0, &Context::RP2)?;
                }
                let lots = d.fragments.iter().map(|f| {
                        Ok(json!({"lot":f.lot.as_ref().map(|l|&l.row),
                            "quantity":amount(&f.crypto_amount.0)?,"basis":amount(&f.cost_basis.0)?}))
                    }).collect::<Result<Vec<_>>>()?;
                rows.entry(d.row.clone()).or_default().push(json!({"kind":d.entry_type.as_str(),"asset":d.asset,
                    "gain":amount(&d.gain_loss.0)?,"basis":amount(&d.cost_basis.0)?,"proceeds":amount(&d.proceeds.0)?,"expenses":d.expenses.as_ref().map(|v|amount(&v.0)).transpose()?,
                    "loss_deductible":d.loss_deductible,"holding":d.capital_gains_type,"category":d.at_category,"lots":lots}));
            }
        }
        Ok(Self {
            gain,
            income,
            remaining,
            years,
            rows,
        })
    }
    fn adjust(&mut self, a: &scenarios::Adjustment) -> Result<()> {
        if a.gain_delta.is_zero() && a.replacements.is_empty() {
            return Ok(());
        }
        self.gain = self.gain.add(&a.gain_delta, &Context::RP2)?;
        self.remaining = self.remaining.add(&a.gain_delta, &Context::RP2)?;
        let year = self.years.entry(a.year).or_insert_with(Decimal::zero);
        *year = year.add(&a.gain_delta, &Context::RP2)?;
        let rows = self
            .rows
            .get_mut(&a.row)
            .ok_or_else(|| invalid("Missing disposal for adjusted basis."))?;
        // The adjustment is for the entire sale. Keep each original match
        // and its holding period, including sales split across several legs.
        let asset = rows
            .iter()
            .find(|r| r["kind"] == "disposal")
            .ok_or_else(|| invalid("Missing disposal for adjusted basis."))?["asset"]
            .clone();
        rows.push(json!({"kind":"adjusted_disposal","asset":asset,"gain":amount(&a.gain)?,"basis":amount(&a.basis)?,"replacements":a.replacements}));
        Ok(())
    }
    fn summary(&self) -> Result<Value> {
        let years = self
            .years
            .iter()
            .map(|(year, n)| Ok((year.to_string(), amount(n)?)))
            .collect::<Result<BTreeMap<_, _>>>()?;
        Ok(
            json!({"realized_gain":amount(&self.gain)?,"income":amount(&self.income)?,"remaining_basis":amount(&self.remaining)?,"years":years}),
        )
    }
    fn window(&self, base: &Self, ids: &[&str], offset: usize) -> Value {
        Value::Array(
            ids.iter()
                .skip(offset)
                .take(activity::WINDOW)
                .map(|&id| json!({"row":id,"before":base.rows.get(id),"after":self.rows.get(id)}))
                .collect(),
        )
    }

    fn difference<'a>(&'a self, base: &'a Self, rules: &Variant) -> Result<(Value, Vec<&'a str>)> {
        let mut result = self.summary()?;
        let mut years = BTreeMap::new();
        let zero = Decimal::zero();
        for y in self.years.keys().chain(base.years.keys()) {
            years.insert(
                y.to_string(),
                amount(
                    &self
                        .years
                        .get(y)
                        .unwrap_or(&zero)
                        .sub(base.years.get(y).unwrap_or(&zero), &Context::RP2)?,
                )?,
            );
        }
        let ids = self
            .rows
            .keys()
            .chain(base.rows.keys())
            .collect::<BTreeSet<_>>();
        let mut changed = Vec::new();
        for id in ids {
            let (before, after) = (base.rows.get(id), self.rows.get(id));
            if before != after {
                changed.push(id.as_str());
            }
        }
        result["rules"] = json!(rules);
        result["delta"] = json!(amount(&self.gain.sub(&base.gain, &Context::RP2)?)?);
        result["year_deltas"] = json!(years);
        result["changed_count"] = json!(changed.len());
        result["truncated"] = json!(changed.len() > activity::WINDOW);
        Ok((result, changed))
    }
}
