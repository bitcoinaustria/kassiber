//! One year's country figures for the book-wide gains read. Keep this projection
//! small: the source models also contain wallet names, transaction IDs and lots.
//! Only the country layer decides amounts, limits, form years and refusals.

use super::*;
use crate::{country::Rules, de_tax, us_tax};

pub(super) fn project(
    conn: &Connection,
    profile: &Value,
    year: i64,
    current: bool,
    needs_journals: bool,
    sources: &dyn kassiber_setup::Sources,
) -> Option<Value> {
    let code = text(profile, "tax_country").to_lowercase();
    let layer = report_design::countries::layer(&code)?;
    let country = country::entry(&code)?;
    let state = |status| dict([("status", s(status))]);
    if !current {
        return Some(state(if needs_journals { "stale" } else { "empty" }));
    }
    let read = || -> Result<Option<Value>> {
        let id = text(profile, "id");
        match country.rules {
            // Avoid materialising holdings and individual form rows for these summaries.
            Rules::Germany => {
                let (sales, receipts) = de_tax::load(conn, &id, country.timezone, None)?;
                de_tax::years(&sales, &receipts)?
                    .iter()
                    .find(|y| i64::from(y.year) == year)
                    .map(germany)
                    .transpose()
            }
            Rules::UnitedStates => {
                let (sales, receipts, fees) = us_tax::load(conn, &id, None)?;
                us_tax::years(&sales, &receipts, &fees)?
                    .iter()
                    .find(|y| y.year == year)
                    .map(united_states)
                    .transpose()
            }
            rules => {
                let data = (layer.collect)(conn, profile, None)?;
                let generated = if rules == Rules::UnitedKingdom {
                    sources.now(conn)?
                } else {
                    String::new()
                };
                annual(&data, rules, year, &generated)
            }
        }
    };
    // A refused form (e.g. a Swiss professional trader) must not prevent
    // opening the journal breakdown or fixing the book's settings.
    Some(match read() {
        Ok(Some(figures)) => figures,
        Ok(None) => state("empty"),
        Err(_) => state("unavailable"),
    })
}

fn money(amount: &Decimal) -> Result<Value> {
    Ok(s(amount
        .to_fixed_places(2, Rounding::HalfEven)
        .map_err(arithmetic)?))
}

fn germany(y: &de_tax::Year) -> Result<Value> {
    let limit = |v: &Option<de_tax::Verdict>| -> Result<Value> {
        Ok(dict([
            (
                "limit",
                v.as_ref().map_or(Ok(Value::Null), |v| money(&v.limit))?,
            ),
            ("result", s(de_tax::result_name(v.as_ref()))),
            (
                "amount",
                v.as_ref().map_or(Ok(Value::Null), |v| money(&v.amount))?,
            ),
        ]))
    };
    Ok(dict([
        ("status", s("ok")),
        ("net_gain", money(&y.taxable[3])?),
        ("p23", limit(&y.p23)?),
        ("outside", money(&y.outside)?),
        ("p22_3", money(&y.p22_3)?),
        ("p22_3_verdict", limit(&y.p22_3_verdict)?),
        ("mining", money(&y.mining)?),
    ]))
}

fn united_states(y: &us_tax::Year) -> Result<Value> {
    let boxes = y.boxes();
    Ok(dict([
        ("status", s("ok")),
        ("short_box", boxes.map_or(Value::Null, |b| s(b.0))),
        ("long_box", boxes.map_or(Value::Null, |b| s(b.1))),
        ("short_gain", money(&y.short[2])?),
        ("long_gain", money(&y.long[2])?),
        ("ordinary_income", money(&y.income)?),
        ("fee_cost", money(&y.fee_cost)?),
    ]))
}

fn annual(data: &Value, rules: Rules, year: i64, generated: &str) -> Result<Option<Value>> {
    let rows = |key| artifact_csv::list(value(data, key));
    let unavailable = || Ok(Some(dict([("status", s("unavailable"))])));
    if rows("refusals")
        .iter()
        .any(|r| rules == Rules::UnitedKingdom || int(r, "year") == year)
    {
        return unavailable();
    }
    let Some(y) = rows("years").iter().find(|r| int(r, "year") == year) else {
        return Ok(None);
    };
    let fields: &[&str] = match rules {
        Rules::Switzerland => &["wealth_total", "income_total", "realized_gain"],
        Rules::Ireland if text(y, "status") == "supported" => {
            &["line_14", "line_18", "line_19", "line_23", "case_iv_income"]
        }
        Rules::UnitedKingdom => &[
            "net_gains",
            "annual_exempt_amount",
            "gains_above_aea",
            "misc_income",
        ],
        Rules::Spain => &["saldo", "rcm", "casilla_0304", "base"],
        Rules::Japan => &[
            "return_revenue",
            "income_receipts_rounded",
            "total",
            "return_income",
        ],
        _ => return unavailable(),
    };
    let mut figures = dict([("status", s("ok"))]);
    if rules == Rules::UnitedKingdom && gb_tax::provisional(y, generated) {
        replace(&mut figures, "provisional", Value::Bool(true));
    }
    for &key in fields {
        let amount = match value(y, key) {
            Value::Null => Value::Null,
            raw => {
                let n = decimal(raw)?;
                if rules == Rules::Ireland && key.starts_with("line_") {
                    // CG1 lines drop the cents, just as on the exported form.
                    s(n.to_fixed_places(0, Rounding::Down).map_err(arithmetic)?)
                } else if rules == Rules::Japan {
                    s(n.to_fixed_places(0, Rounding::HalfEven)
                        .map_err(arithmetic)?)
                } else {
                    money(&n)?
                }
            }
        };
        replace(&mut figures, key, amount);
    }
    Ok(Some(figures))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annual_projection_only_picks_the_selected_year_and_allowed_amounts() {
        let data = kassiber_pytext::loads(
            r#"{
            "years":[{"year":2024,"line_14":"98765.00"},
                     {"year":2025,"status":"supported","line_14":"12.99","wealth_total":null,
                      "last_disposal":"2025-12-01","misc_income":"4.567","venues":"private",
                      "saldo":"-5.50","return_income":"22"}]
        }"#,
        )
        .unwrap();
        let read = |rules| annual(&data, rules, 2025, "2025-12-31").unwrap().unwrap();
        let ie = read(Rules::Ireland);
        assert_eq!(text(&ie, "line_14"), "12");
        assert!(get(&ie, "venues").is_none());
        let gb = read(Rules::UnitedKingdom);
        assert_eq!(text(&gb, "misc_income"), "4.57");
        assert!(truthy(value(&gb, "provisional")));
        assert!(matches!(
            value(&read(Rules::Switzerland), "wealth_total"),
            Value::Null
        ));
        assert_eq!(text(&read(Rules::Spain), "saldo"), "-5.50");
        assert_eq!(text(&read(Rules::Japan), "return_income"), "22");
        assert!(annual(&data, Rules::Ireland, 2023, "").unwrap().is_none());
    }

    #[test]
    fn refused_years_never_supply_form_amounts() {
        let data = kassiber_pytext::loads(
            r#"{
            "years":[{"year":2025,"status":"unknown","return_income":"80"}],
            "refusals":[{"year":2025}]
        }"#,
        )
        .unwrap();
        for rules in [Rules::Japan, Rules::Ireland, Rules::UnitedKingdom] {
            let figures = annual(&data, rules, 2025, "").unwrap().unwrap();
            assert_eq!(figures, dict([("status", s("unavailable"))]));
        }
    }
}
