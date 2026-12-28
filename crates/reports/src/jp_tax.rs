//! Read the journal and build the JP report model. The tax engine owns the schedule arithmetic.
use super::*;
use crate::layer_reads::exact;
pub use kassiber_tax_core::ledger::figures::jp::*;
use kassiber_tax_countries::calendar::{self, Date};
use std::collections::BTreeSet;

/// The instant (µs) of a stored timestamp, and its Tokyo date.
fn instant(raw: &str, zone: &calendar::Zone) -> Result<(i64, Date)> {
    let dt = kassiber_pytext::iso_datetime(&raw.replace('Z', "+00:00")).ok_or_else(|| {
        AppError::new(
            "internal_error",
            format!(
                "Invalid isoformat string: {}",
                kassiber_pytext::repr_str(raw)
            ),
        )
    })?;
    // Microseconds since 1970-01-01, as the registry's calendar counts.
    let us = dt.utc_us() - kassiber_rates::time::UNIX;
    let date = zone
        .local_date(us)
        .map_err(|error| AppError::new("internal_error", error.to_string()))?;
    Ok((us, date))
}

/// The book's journal: acquisitions, disposals, receipts, and the rows it
/// quarantined, in date order. A `wallet` id limits them to that wallet.
#[allow(clippy::type_complexity)]
pub fn load(
    conn: &Connection,
    profile_id: &str,
    wallet: Option<&str>,
) -> Result<(
    Vec<Acquisition>,
    Vec<Disposal>,
    Vec<Income>,
    Vec<Quarantine>,
)> {
    let zone = calendar::zone(kassiber_tax_countries::TOKYO).expect("Tokyo has a calendar");
    let entries = rows(
        conn,
        "SELECT je.transaction_id,je.occurred_at,je.entry_type,je.asset,je.quantity,\
         je.proceeds,je.proceeds_exact,je.cost_basis,je.cost_basis_exact,\
         je.fiat_value,je.fiat_value_exact,je.calculation_json,je.calculation_compact,\
         COALESCE(w.label,'') AS wallet,\
         COALESCE(NULLIF(t.kind_override,''),t.kind,'') AS kind,\
         COALESCE(t.taxability_override,1)!=0 AS taxable \
         FROM journal_entries je LEFT JOIN wallets w ON w.id=je.wallet_id \
         LEFT JOIN transactions t ON t.id=je.transaction_id \
         WHERE je.profile_id=?1 AND (?2 IS NULL OR je.wallet_id=?2) \
         AND je.entry_type IN ('acquisition','disposal','income','fee','transfer_fee') \
         ORDER BY je.occurred_at,je.created_at,je.id",
        kassiber_store::rusqlite::params![profile_id, wallet],
    )?;
    let (mut acquisitions, mut disposals, mut income) = (Vec::new(), Vec::new(), Vec::new());
    let mut quarantines = Vec::new();
    for entry in &entries {
        let (us, date) = instant(&text(entry, "occurred_at"), &zone)?;
        let transaction_id = text(entry, "transaction_id");
        let asset = text(entry, "asset");
        let quantity = btc(int(entry, "quantity"))?.copy_abs();
        match text(entry, "entry_type").as_str() {
            "acquisition" => acquisitions.push(Acquisition {
                transaction_id,
                asset,
                us,
                date,
                quantity,
                value: exact(entry, "fiat_value")?,
            }),
            // A reviewed non-taxable receipt is no income; its units enter
            // the holding through its acquisition.
            "income" if crate::layer_reads::non_taxable(entry) => {}
            "income" => income.push(Income {
                transaction_id,
                wallet: text(entry, "wallet"),
                asset,
                us,
                date,
                kind: kassiber_pytext::lower(kassiber_pytext::strip(&text(entry, "kind"))),
                quantity,
                value: exact(entry, "proceeds")?,
            }),
            entry_type => {
                if crate::layer_reads::non_taxable(entry) {
                    quarantines.push(Quarantine {
                        transaction_id: transaction_id.clone(),
                        asset: asset.clone(),
                        date,
                        reason: NON_TAXABLE_DISPOSAL.into(),
                    });
                }
                let calculation = crate::gain_explanation::calculation(entry);
                let fact = |key: &str| {
                    calculation
                        .as_ref()
                        .map_or(&Value::Null, |calculation| value(calculation, key))
                };
                disposals.push(Disposal {
                    transaction_id,
                    wallet: text(entry, "wallet"),
                    asset,
                    us,
                    date,
                    quantity,
                    revenue: exact(entry, "proceeds")?,
                    cost: exact(entry, "cost_basis")?,
                    expenses: if truthy(fact("expenses_exact")) {
                        decimal(fact("expenses_exact"))?
                    } else {
                        Decimal::zero()
                    },
                    network_fee: entry_type == "transfer_fee",
                    valuation: truthy(fact("valuation")).then(|| py_str(fact("valuation"))),
                });
            }
        }
    }
    for row in rows(
        conn,
        "SELECT q.transaction_id,q.reason,t.asset,t.occurred_at FROM journal_quarantines q \
         JOIN transactions t ON t.id=q.transaction_id \
         WHERE q.profile_id=?1 AND (?2 IS NULL OR t.wallet_id=?2) ORDER BY t.occurred_at,q.transaction_id",
        kassiber_store::rusqlite::params![profile_id, wallet],
    )? {
        let (_, date) = instant(&text(&row, "occurred_at"), &zone)?;
        quarantines.push(Quarantine {
            transaction_id: text(&row, "transaction_id"),
            asset: text(&row, "asset"),
            date,
            reason: text(&row, "reason"),
        });
    }
    let order = |us: i64, id: &str| (us, id.to_owned());
    acquisitions.sort_by_key(|a| order(a.us, &a.transaction_id));
    disposals.sort_by_key(|d| order(d.us, &d.transaction_id));
    income.sort_by_key(|i| order(i.us, &i.transaction_id));
    Ok((acquisitions, disposals, income, quarantines))
}

fn dec(d: &Decimal) -> Value {
    s(d.to_string())
}

/// The layer's part of a report model.
pub fn model(conn: &Connection, profile: &Value, wallet: Option<&str>) -> Result<Value> {
    let method = Method::of(&text(profile, "gains_algorithm"));
    let (acquisitions, disposals, income, quarantines) = load(conn, &text(profile, "id"), wallet)?;
    let (years, refusals) =
        years(method, &acquisitions, &disposals, &income, &quarantines).map_err(schedule_error)?;
    let flags = flags(&years, &disposals, &quarantines);
    // The venues of each year: the wallets its disposals and receipts name.
    let venues = |year: i32| -> String {
        let names: BTreeSet<&str> = disposals
            .iter()
            .filter(|d| d.date.year == year)
            .map(|d| d.wallet.as_str())
            .chain(
                income
                    .iter()
                    .filter(|i| i.date.year == year)
                    .map(|i| i.wallet.as_str()),
            )
            .collect();
        names.into_iter().collect::<Vec<_>>().join(", ")
    };
    let mut year_values = Vec::new();
    for y in &years {
        let sheets = y
            .sheets
            .iter()
            .map(|sheet| {
                dict([
                    ("asset", s(sheet.asset.as_str())),
                    ("opening_qty", dec(&sheet.opening_qty)),
                    ("opening_value", dec(&sheet.opening_value)),
                    ("acquired_qty", dec(&sheet.acquired_qty)),
                    ("acquired_value", dec(&sheet.acquired_value)),
                    ("unit_cost", dec(&sheet.unit_cost)),
                    ("disposed_qty", dec(&sheet.disposed_qty)),
                    ("cost_of_disposals", dec(&sheet.cost_of_disposals)),
                    ("closing_qty", dec(&sheet.closing_qty)),
                    ("closing_value", dec(&sheet.closing_value)),
                    ("revenue", dec(&sheet.revenue)),
                    ("other_expenses", dec(&sheet.other_expenses)),
                    ("revenue_rounded", dec(&sheet.revenue_rounded)),
                    ("expenses_rounded", dec(&sheet.expenses_rounded)),
                    ("income", dec(&sheet.income)),
                ])
            })
            .collect();
        let return_income = match &y.total {
            Some(total) if total.is_negative() => Value::Str(Decimal::zero().to_string().into()),
            Some(total) => dec(total),
            None => Value::Null,
        };
        year_values.push(dict([
            ("year", Value::Int(y.year.into())),
            ("sheets", Value::List(sheets)),
            (
                "return_revenue",
                dec(&y.return_revenue().map_err(schedule_error)?),
            ),
            ("income_receipts_rounded", dec(&y.income_receipts_rounded)),
            ("total", y.total.as_ref().map_or(Value::Null, dec)),
            ("return_income", return_income),
            ("venues", s(venues(y.year))),
        ]));
    }
    Ok(dict([
        ("country", s("jp")),
        ("method", s(method.code())),
        ("wallet_scoped", Value::Bool(wallet.is_some())),
        ("years", Value::List(year_values)),
        (
            "disposals",
            Value::List(
                disposals
                    .iter()
                    .map(|d| {
                        dict([
                            ("transaction_id", s(d.transaction_id.as_str())),
                            ("wallet", s(d.wallet.as_str())),
                            ("asset", s(d.asset.as_str())),
                            ("year", Value::Int(d.date.year.into())),
                            ("date", s(d.date.iso())),
                            ("quantity", dec(&d.quantity)),
                            ("revenue", dec(&d.revenue)),
                            ("cost", dec(&d.cost)),
                            ("expenses", dec(&d.expenses)),
                            ("valuation", s(d.valuation.as_deref().unwrap_or(""))),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "income",
            Value::List(
                income
                    .iter()
                    .map(|i| {
                        dict([
                            ("transaction_id", s(i.transaction_id.as_str())),
                            ("wallet", s(i.wallet.as_str())),
                            ("asset", s(i.asset.as_str())),
                            ("date", s(i.date.iso())),
                            ("kind", s(i.kind.as_str())),
                            ("quantity", dec(&i.quantity)),
                            ("value", dec(&i.value)),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "flags",
            Value::List(
                flags
                    .iter()
                    .map(|flag| dict([("event", s(flag.event.as_str())), ("code", s(flag.code))]))
                    .collect(),
            ),
        ),
        (
            "refusals",
            Value::List(
                refusals
                    .iter()
                    .map(|r| dict([("year", Value::Int(r.year.into())), ("reason", s(r.reason))]))
                    .collect(),
            ),
        ),
    ]))
}
