//! Read the journal and build the GB report model. The tax engine owns the schedule arithmetic.
use super::*;
pub use kassiber_tax_core::ledger::figures::gb::*;
use kassiber_tax_countries::calendar::Date;
use std::collections::BTreeMap;

/// A purchase within 30 days after the latest disposal can change the matching.
pub(crate) fn provisional(year: &Value, generated: &str) -> bool {
    let date = |raw: &str| raw.get(..10).and_then(Date::parse);
    date(generated)
        .zip(date(&text(year, "last_disposal")))
        .is_some_and(|(today, last)| today.to_days() - last.to_days() <= 30)
}

/// The United Kingdom's code for a transaction the engine held
/// (GB-FAILCLOSED): a gift or donation without its recipient class, a
/// receipt it does not book (an unclassified airdrop, a hard fork,
/// unlabelled income), a disposal larger than the holdings; any other hold
/// keeps the engine's reason.
pub fn quarantine_code(reason: &str, kind: &str, code: Option<&str>) -> String {
    if let Some(code) = code {
        return code.into();
    }
    if reason == "non_sale_disposal_kind" && ["gift", "donat"].iter().any(|t| kind.contains(t)) {
        return "gift_recipient_classification_required".into();
    }
    match reason {
        "insufficient_lots" => "insufficient_holdings".into(),
        other => other.into(),
    }
}

/// What the layer reads from the journal.
pub struct Loaded {
    pub disposals: Vec<Disposal>,
    pub acquisitions: Vec<Acquisition>,
    pub income: Vec<Income>,
    pub refusals: Vec<Refusal>,
}

/// The book's disposals, acquisitions, income and refusals, from its
/// journal and quarantines. Matching is the book's (one pool across every
/// wallet), so a `wallet` id limits only what is listed: the computations
/// stay the book's.
pub fn load(conn: &Connection, profile_id: &str) -> Result<Loaded> {
    let entries = rows(
        conn,
        "SELECT je.transaction_id,je.occurred_at,je.entry_type,je.asset,je.quantity,\
         je.fiat_value,je.fiat_value_exact,je.proceeds,je.proceeds_exact,je.cost_basis,je.cost_basis_exact,\
         je.gain_loss,je.gain_loss_exact,je.calculation_json,je.calculation_compact,\
         COALESCE(w.label,'') AS wallet,COALESCE(NULLIF(t.kind_override,''),t.kind,'') AS kind,\
         COALESCE(t.taxability_override,1)!=0 AS taxable \
         FROM journal_entries je LEFT JOIN wallets w ON w.id=je.wallet_id \
         LEFT JOIN transactions t ON t.id=je.transaction_id \
         WHERE je.profile_id=?1 \
         AND je.entry_type IN ('acquisition','disposal','income','fee','transfer_fee') \
         ORDER BY je.occurred_at,je.created_at,je.id",
        kassiber_store::rusqlite::params![profile_id],
    )?;
    let mut loaded = Loaded {
        disposals: Vec::new(),
        acquisitions: Vec::new(),
        income: Vec::new(),
        refusals: Vec::new(),
    };
    for entry in &entries {
        let date = london_date(crate::layer_reads::instant(&text(entry, "occurred_at"))?)
            .map_err(schedule_error)?;
        let transaction_id = text(entry, "transaction_id");
        let asset = text(entry, "asset");
        let quantity = btc(int(entry, "quantity"))?.copy_abs();
        let exact = |key: &str| crate::layer_reads::exact(entry, key);
        match text(entry, "entry_type").as_str() {
            "acquisition" => loaded.acquisitions.push(Acquisition {
                asset,
                date,
                quantity,
                cost: exact("fiat_value")?,
            }),
            // A reviewed non-taxable receipt is no income; its coins
            // still enter the pool through its acquisition.
            "income" if crate::layer_reads::non_taxable(entry) => {}
            "income" => loaded.income.push(Income {
                transaction_id,
                wallet: text(entry, "wallet"),
                asset,
                kind: kassiber_pytext::lower(kassiber_pytext::strip(&text(entry, "kind"))),
                date,
                quantity,
                value: exact("proceeds")?,
            }),
            entry_type => {
                let mut pieces = Vec::new();
                if let Some(calculation) = crate::gain_explanation::calculation(entry) {
                    if let Value::List(fragments) = value(&calculation, "fragments") {
                        for fragment in fragments {
                            let lot = value(fragment, "lot");
                            if matches!(lot, Value::Null) {
                                continue;
                            }
                            pieces.push(Piece {
                                acquired: london_date(crate::layer_reads::instant(&text(
                                    lot,
                                    "occurred_at",
                                ))?)
                                .map_err(schedule_error)?,
                                quantity: btc(int(fragment, "quantity_msat"))?.copy_abs(),
                                cost: decimal(value(fragment, "cost_basis_exact"))?,
                            });
                        }
                    }
                }
                let proceeds = exact("proceeds")?;
                let cost = exact("cost_basis")?;
                // The entry's gain already deducts its expenses.
                let expenses =
                    expenses_of(&proceeds, &cost, &exact("gain_loss")?).map_err(schedule_error)?;
                loaded.disposals.push(Disposal {
                    event: if entry_type == "transfer_fee" {
                        format!("{transaction_id}:fee")
                    } else {
                        transaction_id
                    },
                    wallet: text(entry, "wallet"),
                    asset,
                    date,
                    quantity,
                    proceeds,
                    cost,
                    expenses,
                    incidental: Decimal::zero(),
                    pieces,
                    taxable: !crate::layer_reads::non_taxable(entry),
                });
            }
        }
    }
    loaded.refusals = crate::layer_reads::quarantines(conn, profile_id, None)?
        .into_iter()
        .map(|held| Refusal {
            code: quarantine_code(&held.reason, &held.kind, held.code.as_deref()),
            transaction_id: held.transaction_id,
        })
        .collect();
    // The same-day rule makes a day's disposals of a token one disposal, so
    // a sale reviewed as not taxable cannot share its day with a taxable one.
    let mut days: BTreeMap<(&str, Date), (bool, bool)> = BTreeMap::new();
    for disposal in &loaded.disposals {
        let day = days
            .entry((disposal.asset.as_str(), disposal.date))
            .or_default();
        if disposal.taxable {
            day.0 = true;
        } else {
            day.1 = true;
        }
    }
    let mut mixed = Vec::new();
    for disposal in &loaded.disposals {
        if !disposal.taxable && days[&(disposal.asset.as_str(), disposal.date)] == (true, true) {
            mixed.push(Refusal {
                code: "non_taxable_same_day_disposal".into(),
                transaction_id: disposal.event.clone(),
            });
        }
    }
    loaded.refusals.extend(mixed);
    Ok(loaded)
}

fn dec(d: &Decimal) -> Value {
    s(d.to_string())
}
fn opt(d: &Option<Decimal>) -> Value {
    d.as_ref().map_or(Value::Null, dec)
}

/// The layer's part of a report model, exact and unformatted. A book with
/// a refusal shows the refusals and withholds every figure.
pub fn model(conn: &Connection, profile: &Value, wallet: Option<&str>) -> Result<Value> {
    let loaded = load(conn, &text(profile, "id"))?;
    let refusals = Value::List(
        loaded
            .refusals
            .iter()
            .map(|r| {
                dict([
                    ("transaction_id", s(r.transaction_id.as_str())),
                    ("code", s(r.code.as_str())),
                ])
            })
            .collect(),
    );
    let mut model = dict([
        ("country", s("gb")),
        ("wallet_scoped", Value::Bool(wallet.is_some())),
        ("refusals", refusals),
    ]);
    if !loaded.refusals.is_empty() {
        return Ok(model);
    }
    let (computations, history) =
        computations(&loaded.disposals, &loaded.acquisitions).map_err(schedule_error)?;
    let years = years(&computations, &loaded.income, &history).map_err(schedule_error)?;
    let pool_value = |p: &Pool| {
        dict([
            ("asset", s(p.asset.as_str())),
            ("quantity", dec(&p.quantity)),
            ("cost", dec(&p.cost)),
        ])
    };
    // A reviewed non-taxable sale moved the pool; it is no computation of
    // the year.
    let computation_values = computations
        .iter()
        .filter(|c| c.taxable)
        .map(|c| {
            let matches = c
                .matches
                .iter()
                .map(|m| {
                    dict([
                        ("rule", s(m.rule.code())),
                        ("acquired", m.acquired.map_or(Value::Null, |d| s(d.iso()))),
                        ("quantity", dec(&m.quantity)),
                        ("cost", dec(&m.cost)),
                        (
                            "pool_quantity_before",
                            m.pool_before.as_ref().map_or(Value::Null, |p| dec(&p.0)),
                        ),
                        (
                            "pool_cost_before",
                            m.pool_before.as_ref().map_or(Value::Null, |p| dec(&p.1)),
                        ),
                    ])
                })
                .collect();
            dict([
                ("asset", s(c.asset.as_str())),
                ("date", s(c.date.iso())),
                ("tax_year", s(tax_year(c.date).1)),
                (
                    "events",
                    Value::List(c.events.iter().map(|e| s(e.as_str())).collect()),
                ),
                (
                    "wallets",
                    Value::List(c.wallets.iter().map(|w| s(w.as_str())).collect()),
                ),
                ("quantity", dec(&c.quantity)),
                ("proceeds", dec(&c.proceeds)),
                ("allowable_costs", dec(&c.allowable_costs)),
                ("incidental", dec(&c.incidental)),
                ("gain", dec(&c.gain)),
                ("matches", Value::List(matches)),
            ])
        })
        .collect();
    let mut year_values = Vec::new();
    for y in &years {
        let (over_threshold, over_aea, loss) = y.report_required();
        let flag = |b: Option<bool>| b.map_or(Value::Null, Value::Bool);
        year_values.push(dict([
            ("year", Value::Int(y.year.into())),
            ("label", s(y.label())),
            ("crypto_boxes", Value::Bool(y.crypto_boxes())),
            ("disposals", Value::Int(y.disposals.into())),
            ("proceeds", dec(&y.proceeds)),
            ("allowable_costs", dec(&y.allowable_costs)),
            ("gains", dec(&y.gains)),
            ("losses", dec(&y.losses)),
            ("net_gains", dec(&y.net_gains)),
            ("annual_exempt_amount", opt(&y.annual_exempt_amount)),
            (
                "gains_above_aea",
                opt(&y.gains_above_aea().map_err(schedule_error)?),
            ),
            ("loss_available", dec(&y.loss_available())),
            ("proceeds_threshold", opt(&y.proceeds_threshold)),
            ("proceeds_over_threshold", flag(over_threshold)),
            ("gains_over_aea", flag(over_aea)),
            ("loss_to_claim", Value::Bool(loss)),
            ("misc_income", dec(&y.misc_income)),
            (
                "split_date",
                y.split.as_ref().map_or(Value::Null, |(d, _)| s(d.iso())),
            ),
            (
                "split",
                y.split.as_ref().map_or(Value::Null, |(_, f)| {
                    Value::List(f.iter().map(dec).collect())
                }),
            ),
            (
                "last_disposal",
                y.last_disposal.map_or(Value::Null, |d| s(d.iso())),
            ),
            (
                "pools",
                Value::List(y.pools.iter().map(pool_value).collect()),
            ),
        ]));
    }
    replace(&mut model, "computations", Value::List(computation_values));
    replace(
        &mut model,
        "income",
        Value::List(
            loaded
                .income
                .iter()
                .map(|i| {
                    dict([
                        ("transaction_id", s(i.transaction_id.as_str())),
                        ("wallet", s(i.wallet.as_str())),
                        ("asset", s(i.asset.as_str())),
                        ("date", s(i.date.iso())),
                        ("tax_year", s(tax_year(i.date).1)),
                        ("kind", s(i.kind.as_str())),
                        ("quantity", dec(&i.quantity)),
                        ("value", dec(&i.value)),
                    ])
                })
                .collect(),
        ),
    );
    replace(&mut model, "years", Value::List(year_values));
    replace(
        &mut model,
        "pools",
        Value::List(final_pools(&history).iter().map(pool_value).collect()),
    );
    Ok(model)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holds_take_the_united_kingdoms_codes() {
        let code = |reason, kind, code| quarantine_code(reason, kind, code);
        assert_eq!(
            code("non_sale_disposal_kind", "gift", None),
            "gift_recipient_classification_required"
        );
        assert_eq!(
            code("non_sale_disposal_kind", "donation", None),
            "gift_recipient_classification_required"
        );
        // A refused receipt carries the country's code.
        assert_eq!(
            code(
                "acquisition_valuation_unsupported",
                "airdrop",
                Some("airdrop_classification_required")
            ),
            "airdrop_classification_required"
        );
        assert_eq!(
            code("insufficient_lots", "sell", None),
            "insufficient_holdings"
        );
        assert_eq!(
            code("non_sale_disposal_kind", "lost", None),
            "non_sale_disposal_kind"
        );
    }

    #[test]
    fn boxes_drop_the_pence() {
        let d = |t: &str| t.parse::<Decimal>().unwrap();
        assert_eq!(pounds(&d("1536.67")).unwrap(), "1536");
        // gb-05: the pool's 50,000 comes back as 49,999.999…; still 67,500.
        assert_eq!(
            pounds(&d("67499.99999999999999999999999")).unwrap(),
            "67500"
        );
        assert_eq!(money(&d("-0.0000000000001")).unwrap(), "0.00");
        assert_eq!(
            expenses_of(&d("642"), &d("562.5000000000000000000000001"), &d("79.5")).unwrap(),
            Decimal::zero()
        );
        assert_eq!(money(&d("0.125")).unwrap(), "0.12");
        assert_eq!(tax_year(Date::parse("2025-04-05").unwrap()).1, "2024-25");
    }
}
