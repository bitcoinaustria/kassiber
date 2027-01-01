//! Read the journal and build the ES report model. The tax engine owns the schedule arithmetic.
use super::*;
use crate::layer_reads::exact;
pub use kassiber_tax_core::ledger::figures::es::*;
use kassiber_tax_countries::calendar::{self, Date};

/// The instant (µs) of a stored timestamp, and its date in `zone`.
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

/// An outbound kind that pays for goods or services rather than selling.
const SPEND_TOKENS: [&str; 3] = ["spend", "payment", "purchase"];

/// The book's transmissions, receipts and acquisitions, from its journal,
/// in date order. A `wallet` id limits them to that wallet.
pub fn load(
    conn: &Connection,
    profile_id: &str,
    wallet: Option<&str>,
) -> Result<(Vec<Disposal>, Vec<Income>, Vec<Acquisition>)> {
    let zone = calendar::zone(kassiber_tax_countries::MADRID).expect("Madrid has a calendar");
    let swaps: std::collections::HashSet<String> = rows(
        conn,
        "SELECT out_transaction_id FROM transaction_pairs \
         WHERE profile_id=?1 AND deleted_at IS NULL AND policy='taxable'",
        [profile_id],
    )?
    .iter()
    .map(|row| text(row, "out_transaction_id"))
    .collect();
    let entries = rows(
        conn,
        "SELECT je.transaction_id,je.occurred_at,je.entry_type,je.asset,je.quantity,\
         je.proceeds,je.proceeds_exact,je.cost_basis,je.cost_basis_exact,\
         je.calculation_json,je.calculation_compact,COALESCE(w.label,'') AS wallet,\
         COALESCE(NULLIF(t.kind_override,''),t.kind,'') AS kind,COALESCE(t.taxability_override,1)!=0 AS taxable \
         FROM journal_entries je LEFT JOIN wallets w ON w.id=je.wallet_id \
         LEFT JOIN transactions t ON t.id=je.transaction_id \
         WHERE je.profile_id=?1 AND (?2 IS NULL OR je.wallet_id=?2) \
         AND je.entry_type IN ('acquisition','disposal','income','fee','transfer_fee') \
         ORDER BY je.occurred_at,je.created_at,je.id",
        kassiber_store::rusqlite::params![profile_id, wallet],
    )?;
    let (mut disposals, mut income, mut acquisitions) = (Vec::new(), Vec::new(), Vec::new());
    for entry in &entries {
        let (us, date) = instant(&text(entry, "occurred_at"), &zone)?;
        let transaction_id = text(entry, "transaction_id");
        let asset = text(entry, "asset");
        let quantity = btc(int(entry, "quantity"))?.copy_abs();
        let kind = kassiber_pytext::lower(kassiber_pytext::strip(&text(entry, "kind")));
        if crate::layer_reads::non_taxable(entry) {
            continue;
        }
        match text(entry, "entry_type").as_str() {
            "acquisition" => acquisitions.push(Acquisition {
                transaction_id,
                asset,
                us,
                date,
            }),
            "income" => income.push(Income {
                transaction_id,
                wallet: text(entry, "wallet"),
                asset,
                us,
                date,
                // Match the ledger's receipt kinds before assigning casillas.
                kind: kind.replace(['-', ' '], "_"),
                quantity,
                value: exact(entry, "proceeds")?,
            }),
            entry_type => {
                let calculation = crate::gain_explanation::calculation(entry);
                let fact = |key: &str| {
                    calculation
                        .as_ref()
                        .map_or(&Value::Null, |calculation| value(calculation, key))
                };
                let mut lots = Vec::new();
                // Each fragment stores its share of the entry's expenses.
                let mut expenses = Decimal::zero();
                if let Some(calculation) = &calculation {
                    if let Value::List(fragments) = value(calculation, "fragments") {
                        for fragment in fragments {
                            if truthy(value(fragment, "expenses_exact")) {
                                expenses =
                                    add(&expenses, &decimal(value(fragment, "expenses_exact"))?)?;
                            }
                            let lot = value(fragment, "lot");
                            lots.push(Lot {
                                transaction_id: text(lot, "transaction_id"),
                                quantity: btc(int(fragment, "quantity_msat"))?.copy_abs(),
                                cost: decimal(value(fragment, "cost_basis_exact"))?,
                            });
                        }
                    }
                }
                let kind = if entry_type != "disposal" {
                    Kind::NetworkFee
                } else if kind.contains("gift") {
                    Kind::Gift
                } else if swaps.contains(&transaction_id) {
                    Kind::Swap
                } else if SPEND_TOKENS.iter().any(|token| kind.contains(token)) {
                    Kind::Spend
                } else {
                    Kind::Sale
                };
                disposals.push(Disposal {
                    transaction_id,
                    wallet: text(entry, "wallet"),
                    asset,
                    us,
                    date,
                    kind,
                    quantity,
                    proceeds: exact(entry, "proceeds")?,
                    cost: exact(entry, "cost_basis")?,
                    expenses,
                    computable: !matches!(fact("loss_deductible"), Value::Bool(false)),
                    valuation: truthy(fact("valuation")).then(|| py_str(fact("valuation"))),
                    lots,
                });
            }
        }
    }
    // Entries of one instant are stored in no particular order.
    disposals.sort_by(|a, b| (a.us, &a.transaction_id).cmp(&(b.us, &b.transaction_id)));
    income.sort_by(|a, b| (a.us, &a.transaction_id).cmp(&(b.us, &b.transaction_id)));
    acquisitions.sort_by(|a, b| (a.us, &a.transaction_id).cmp(&(b.us, &b.transaction_id)));
    Ok((disposals, income, acquisitions))
}

fn dec(d: &Decimal) -> Value {
    s(d.to_string())
}

/// The layer's part of a report model: rows, receipts, years and flags,
/// exact and unformatted.
pub fn model(conn: &Connection, profile: &Value, wallet: Option<&str>) -> Result<Value> {
    let (disposals, income, acquisitions) = load(conn, &text(profile, "id"), wallet)?;
    let years = years(&disposals, &income).map_err(schedule_error)?;
    let flags = flags(&disposals, &income, &acquisitions).map_err(schedule_error)?;
    let mut rows = Vec::new();
    for d in &disposals {
        let row = row(d).map_err(schedule_error)?;
        rows.push(dict([
            ("transaction_id", s(d.transaction_id.as_str())),
            ("wallet", s(d.wallet.as_str())),
            ("asset", s(d.asset.as_str())),
            ("year", Value::Int(d.date.year.into())),
            ("date", s(d.date.iso())),
            ("kind", s(d.kind.code())),
            ("contraprestacion", s(d.kind.contraprestacion())),
            ("quantity", dec(&d.quantity)),
            ("valor_transmision", dec(&row.valor_transmision)),
            ("valor_adquisicion", dec(&row.valor_adquisicion)),
            ("ganancia", dec(&row.ganancia)),
            ("computable", Value::Bool(d.computable)),
        ]));
    }
    let receipts = income
        .iter()
        .map(|i| {
            let (casilla, base) = casilla(&i.kind).unwrap_or(("", ""));
            dict([
                ("transaction_id", s(i.transaction_id.as_str())),
                ("wallet", s(i.wallet.as_str())),
                ("asset", s(i.asset.as_str())),
                ("date", s(i.date.iso())),
                ("kind", s(i.kind.as_str())),
                ("quantity", dec(&i.quantity)),
                ("value", dec(&i.value)),
                ("casilla", s(casilla)),
                ("base", s(base)),
            ])
        })
        .collect();
    let mut year_values = Vec::new();
    for y in &years {
        year_values.push(dict([
            ("year", Value::Int(y.year.into())),
            ("ganancias", dec(&y.ganancias)),
            ("perdidas", dec(&y.perdidas)),
            ("saldo", dec(&y.saldo)),
            ("non_computable_losses", dec(&y.non_computable_losses)),
            ("casilla_0027", dec(&y.casilla_0027)),
            ("rcm_art25_2", dec(&y.rcm_art25_2)),
            ("rcm", dec(&add(&y.casilla_0027, &y.rcm_art25_2)?)),
            ("casilla_0304", dec(&y.casilla_0304)),
            ("rcm_offset_25pct", dec(&y.rcm_offset_25pct)),
            ("prior_losses_applied", dec(&y.prior_losses_applied)),
            ("base", dec(&y.base)),
            (
                "carry_forward",
                Value::List(
                    y.carry_forward
                        .iter()
                        .map(|(origin, amount)| {
                            dict([
                                ("origin", Value::Int((*origin).into())),
                                ("amount", dec(amount)),
                                ("last_year", Value::Int((origin + CARRY_YEARS).into())),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "by_coin",
                Value::List(
                    y.by_coin
                        .iter()
                        .map(|line| {
                            dict([
                                ("asset", s(line.asset.as_str())),
                                ("contraprestacion", s(line.contraprestacion)),
                                ("valor_transmision", dec(&line.valor_transmision)),
                                ("valor_adquisicion", dec(&line.valor_adquisicion)),
                                ("saldo", dec(&line.saldo)),
                            ])
                        })
                        .collect(),
                ),
            ),
        ]));
    }
    Ok(dict([
        ("country", s("es")),
        ("wallet_scoped", Value::Bool(wallet.is_some())),
        ("disposals", Value::List(rows)),
        ("income", Value::List(receipts)),
        ("years", Value::List(year_values)),
        (
            "flags",
            Value::List(
                flags
                    .iter()
                    .map(|flag| dict([("event", s(flag.event.as_str())), ("code", s(flag.code))]))
                    .collect(),
            ),
        ),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receipt_separators_match_the_ledger_in_rows_and_year_totals() {
        let conn = crate::same_time_rate_book();
        conn.execute_batch(
            "UPDATE transactions SET kind_override=' Mining-Reward ' WHERE id='x';
             UPDATE transactions SET kind_override='Lending Interest' WHERE id='y';
             INSERT INTO journal_entries(id,workspace_id,profile_id,transaction_id,wallet_id,
                 occurred_at,entry_type,asset,quantity,proceeds,proceeds_exact,created_at)
             SELECT id,workspace_id,profile_id,id,wallet_id,occurred_at,'income',asset,amount,
                 fiat_rate,fiat_rate_exact,created_at FROM transactions WHERE id IN ('x','y');",
        )
        .unwrap();
        let report = model(&conn, &dict([("id", s("p"))]), None).unwrap();
        let income = artifact_csv::list(value(&report, "income"));
        assert_eq!(text(&income[0], "casilla"), "0304");
        assert_eq!(text(&income[1], "casilla"), "rcm_art25_2");
        let year = &artifact_csv::list(value(&report, "years"))[0];
        assert_eq!(text(year, "casilla_0304"), "10000.00");
        assert_eq!(text(year, "rcm_art25_2"), "20000.00");
    }

    #[test]
    fn a_spanish_entry_is_dated_in_madrid() {
        // es-14: 23:30 UTC on 31 December is 00:30 on 1 January in Madrid,
        // and a summer evening stays on its day.
        let zone = calendar::zone(kassiber_tax_countries::MADRID).unwrap();
        let (us, date) = instant("2025-12-31T23:30:00Z", &zone).unwrap();
        assert_eq!(date.iso(), "2026-01-01");
        assert_eq!(us, 1_767_223_800_000_000);
        let (_, date) = instant("2025-06-30T21:59:59Z", &zone).unwrap();
        assert_eq!(date.iso(), "2025-06-30");
        assert!(instant("bad", &zone).is_err());
    }
}
