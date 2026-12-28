//! Read the journal and build the IE report model. The tax engine owns the schedule arithmetic.
use super::add as ctx_add;
use super::*;
pub use kassiber_tax_core::ledger::figures::ie::*;

/// Ireland's code for a quarantined receipt or disposal: the code a
/// refused receipt carries (IE-R9), lost or stolen coins whatever the
/// engine held them for (an unpriced loss too, IE-R13); any other
/// quarantine keeps the engine's reason.
pub fn quarantine_code(reason: &str, kind: &str, code: Option<&str>) -> String {
    if let Some(code) = code {
        return code.into();
    }
    if ["lost", "stolen", "theft"].iter().any(|t| kind.contains(t)) {
        return "ie_lost_requires_negligible_value_claim".into();
    }
    reason.into()
}

/// A book's disposals, income, purchases and quarantines, as [`load`] reads them.
pub type Book = (Vec<Disposal>, Vec<Income>, Vec<Purchase>, Vec<Quarantine>);

/// The book's disposals, income, purchases and quarantines, from its journal
/// and its quarantine list. A `wallet` id limits them to that wallet.
pub fn load(conn: &Connection, profile_id: &str, wallet: Option<&str>) -> Result<Book> {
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
    let income_rows: std::collections::HashSet<String> = entries
        .iter()
        .filter(|e| text(e, "entry_type") == "income")
        .map(|e| text(e, "transaction_id"))
        .collect();
    let (mut disposals, mut income, mut purchases) = (Vec::new(), Vec::new(), Vec::new());
    for entry in &entries {
        let us = crate::layer_reads::instant(&text(entry, "occurred_at"))?;
        let transaction_id = text(entry, "transaction_id");
        let asset = text(entry, "asset");
        let kind = kassiber_pytext::lower(kassiber_pytext::strip(&text(entry, "kind")));
        let quantity = btc(int(entry, "quantity"))?.copy_abs();
        if crate::layer_reads::non_taxable(entry) {
            continue;
        }
        match text(entry, "entry_type").as_str() {
            "acquisition" => {
                if !income_rows.contains(&transaction_id) {
                    purchases.push(Purchase { asset, us });
                }
            }
            "income" => income.push(Income {
                transaction_id,
                wallet: text(entry, "wallet"),
                asset,
                kind,
                us,
                quantity,
                value: crate::layer_reads::exact(entry, "proceeds")?,
            }),
            entry_type => {
                let mut lots = Vec::new();
                if let Some(calculation) = crate::gain_explanation::calculation(entry) {
                    if let Value::List(fragments) = value(&calculation, "fragments") {
                        for fragment in fragments {
                            let lot = value(fragment, "lot");
                            if matches!(lot, Value::Null) {
                                continue;
                            }
                            lots.push(Lot {
                                transaction_id: text(lot, "transaction_id"),
                                quantity: btc(int(fragment, "quantity_msat"))?.copy_abs(),
                                cost: decimal(value(fragment, "cost_basis_exact"))?,
                            });
                        }
                    }
                }
                let kind = if matches!(entry_type, "fee" | "transfer_fee") {
                    Kind::NetworkFee
                } else if kind.contains("gift") {
                    Kind::Gift
                } else if kind == "spend" || kind == "payment" {
                    Kind::Spend
                } else if kind == "swap" {
                    Kind::Swap
                } else {
                    Kind::Sale
                };
                disposals.push(Disposal {
                    transaction_id,
                    wallet: text(entry, "wallet"),
                    asset,
                    kind,
                    us,
                    quantity,
                    proceeds: crate::layer_reads::exact(entry, "proceeds")?,
                    cost: crate::layer_reads::exact(entry, "cost_basis")?,
                    disposal_costs: Decimal::zero(),
                    lots,
                });
            }
        }
    }
    let quarantines = crate::layer_reads::quarantines(conn, profile_id, wallet)?
        .into_iter()
        .map(|held| Quarantine {
            code: quarantine_code(&held.reason, &held.kind, held.code.as_deref()),
            transaction_id: held.transaction_id,
        })
        .collect();
    Ok((disposals, income, purchases, quarantines))
}

fn dec(d: &Decimal) -> Value {
    s(d.to_string())
}

/// The layer's part of a report model: rows, flags, income, quarantines and
/// years, exact and unformatted.
pub fn model(conn: &Connection, profile: &Value, wallet: Option<&str>) -> Result<Value> {
    let (disposals, income, purchases, quarantines) = load(conn, &text(profile, "id"), wallet)?;
    let (rows, flags) = place(&disposals, &purchases).map_err(schedule_error)?;
    let years = years(&rows, &income, &Settings::default()).map_err(schedule_error)?;
    let row = |r: &Row| {
        let d = &r.disposal;
        dict([
            ("transaction_id", s(d.transaction_id.as_str())),
            ("wallet", s(d.wallet.as_str())),
            ("asset", s(d.asset.as_str())),
            ("kind", s(d.kind.code())),
            ("date", s(r.date.iso())),
            ("period", s(if r.later { "later" } else { "initial" })),
            (
                "rate",
                match &r.rate {
                    Ok(rate) => dec(rate),
                    Err(_) => Value::Null,
                },
            ),
            ("quantity", dec(&d.quantity)),
            ("consideration", dec(&r.consideration)),
            ("allowable_cost", dec(&r.allowable_cost)),
            ("gain", dec(&r.gain)),
        ])
    };
    let mut year_values = Vec::new();
    for y in &years {
        let mut lines = Vec::new();
        for (later, rate, amount) in &y.rate_lines {
            lines.push(dict([
                ("line", s(if *later { "25" } else { "24" })),
                ("rate", dec(rate)),
                ("amount", dec(amount)),
            ]));
        }
        year_values.push(dict([
            ("year", Value::Int(y.year.into())),
            (
                "status",
                s(match &y.status {
                    Status::Supported => "supported",
                    Status::Unknown => "unknown",
                    Status::Refused(code) => code,
                }),
            ),
            ("disposals", Value::Int(y.disposals.into())),
            ("consideration", dec(&y.consideration)),
            ("line_10", dec(&y.line_10)),
            ("line_11", dec(&y.line_11)),
            ("line_14", dec(&y.line_14)),
            ("line_17", dec(&y.line_17)),
            ("line_18", dec(&y.line_18)),
            ("line_19", dec(&y.line_19)),
            ("line_21", dec(&y.line_21)),
            ("line_22", dec(&y.line_22)),
            ("line_23", dec(&ctx_add(&y.line_21, &y.line_22)?)),
            ("rate_lines", Value::List(lines)),
            ("tax_total", dec(&y.tax_total)),
            ("payment_initial", dec(&y.payment_initial)),
            ("payment_later", dec(&y.payment_later)),
            ("overpaid_initial", dec(&y.overpaid_initial)),
            ("case_iv_income", dec(&y.case_iv_income)),
            ("exemption", y.exemption.as_ref().map_or(Value::Null, dec)),
        ]));
    }
    Ok(dict([
        ("country", s("ie")),
        ("wallet_scoped", Value::Bool(wallet.is_some())),
        ("rows", Value::List(rows.iter().map(row).collect())),
        (
            "flags",
            Value::List(
                flags
                    .iter()
                    .map(|f| {
                        dict([
                            ("transaction_id", s(f.transaction_id.as_str())),
                            ("code", s(f.code)),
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
                        Ok(dict([
                            ("transaction_id", s(i.transaction_id.as_str())),
                            ("wallet", s(i.wallet.as_str())),
                            ("asset", s(i.asset.as_str())),
                            ("date", s(dublin_date(i.us).map_err(schedule_error)?.iso())),
                            ("kind", s(i.kind.as_str())),
                            ("quantity", dec(&i.quantity)),
                            ("value", dec(&i.value)),
                        ]))
                    })
                    .collect::<Result<Vec<_>>>()?,
            ),
        ),
        (
            "quarantines",
            Value::List(
                quarantines
                    .iter()
                    .map(|q| {
                        dict([
                            ("transaction_id", s(q.transaction_id.as_str())),
                            ("code", s(q.code.as_str())),
                        ])
                    })
                    .collect(),
            ),
        ),
        ("years", Value::List(year_values)),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    #[test]
    fn quarantines_take_irelands_codes() {
        let code = |reason, kind, code| quarantine_code(reason, kind, code);
        assert_eq!(
            code(
                "acquisition_valuation_unsupported",
                "airdrop",
                Some("ie_airdrop_requires_review")
            ),
            "ie_airdrop_requires_review"
        );
        assert_eq!(
            code("non_sale_disposal_kind", "lost", None),
            "ie_lost_requires_negligible_value_claim"
        );
        // ie-17: an unpriced loss is held for its price first.
        assert_eq!(
            code("missing_spot_price", "stolen", None),
            "ie_lost_requires_negligible_value_claim"
        );
        assert_eq!(
            code("non_sale_disposal_kind", "donation", None),
            "non_sale_disposal_kind"
        );
        assert_eq!(code("insufficient_lots", "sell", None), "insufficient_lots");
    }

    #[test]
    fn cents_round_half_up_and_rate_lines_name_their_period() {
        // ie-10: 0.825 is 0.83.
        assert_eq!(money(&d("0.825")).unwrap(), "0.83");
        assert_eq!(rate_line(false, &d("0.33")).unwrap(), "line_24_at_33pct");
        assert_eq!(rate_line(true, &d("0.31")).unwrap(), "line_25_at_31pct");
    }
}
