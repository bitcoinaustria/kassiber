//! Optional context for the desktop's changed entries. Resolve IDs against
//! the entire projection, including the origins of partial lot matches.
use super::*;
use kassiber_rates::time;
use kassiber_reports::tax_years::Cut;
use kassiber_tax_countries::calendar;
use std::collections::HashMap;

pub(super) const WINDOW: usize = 100;

pub(super) fn offsets(args: &Py, activity: bool, count: usize) -> Result<Vec<usize>> {
    let Some(value) = present(args, "activity_offsets") else {
        return Ok(vec![0; count]);
    };
    let offsets: Vec<usize> = serde_json::from_value(codec::to_json(value))
        .map_err(|_| invalid("Expected activity offsets."))?;
    if !activity
        || offsets.len() != count
        || present(args, "expected_snapshot").is_none()
        || present(args, "expected_input_version").is_none()
    {
        return Err(invalid(
            "Select one offset per variant on the same book snapshot.",
        ));
    }
    Ok(offsets)
}

pub(super) fn timeline(request: &LedgerRequest) -> HashMap<&str, i64> {
    request
        .rows
        .iter()
        .map(|r| (r.id.as_str(), time::parse(r.ts.raw()).unwrap_or(i64::MAX)))
        .collect()
}

// Keep the full exact amounts on every leg. A sale can consume thousands
// of purchases, so also bound the fragments sent across the desktop IPC.
pub(super) fn limit_lots(variant: &mut Value) {
    for row in variant["changes"].as_array_mut().into_iter().flatten() {
        for side in ["before", "after"] {
            let mut left = 100;
            for leg in row[side].as_array_mut().into_iter().flatten() {
                if let Some(lots) = leg.get_mut("lots").and_then(Value::as_array_mut) {
                    let truncated = lots.len() > left;
                    lots.truncate(left);
                    left -= lots.len();
                    if truncated {
                        leg["lots_truncated"] = json!(true);
                    }
                }
            }
        }
    }
}

pub(super) fn project(
    request: &LedgerRequest,
    comparisons: &[Value],
    cut: Cut<'_>,
) -> Result<Value> {
    let mut ids = BTreeSet::new();
    let mut effects = Vec::new();
    for variant in comparisons {
        let mut changes = BTreeMap::new();
        for change in array(&variant["changes"]) {
            let Some(id) = change["row"].as_str() else {
                continue;
            };
            ids.insert(id);
            for side in ["before", "after"] {
                ids.extend(
                    array(&change[side])
                        .iter()
                        .flat_map(|d| array(&d["lots"]))
                        .filter_map(|lot| lot["lot"].as_str())
                        .take(100),
                );
            }
            changes.insert(id, effect(change)?);
        }
        effects.push(changes);
    }
    let mut events = BTreeMap::new();
    for row in &request.rows {
        if !ids.contains(row.id.as_str()) {
            continue;
        }
        let raw = row.ts.raw();
        let date = cut.date(raw)?;
        events.insert(
            &row.id,
            json!({
                "date": date, "clock": clock(raw, cut.zone, &date),
                "instant":time::parse(raw), "wallet_id":row.wallet_id, "kind":row.kind,
                "asset":row.asset, "msat":row.amount_msat, "fee_msat":row.fee_msat
            }),
        );
    }
    Ok(json!({"events":events,"effects":effects,"window":WINDOW}))
}

// Never combine a clock in one zone with a calendar date in another.
// Dates without a time and the unknown-time sentinel have no clock.
pub(super) fn clock(raw: &str, zone: Option<&str>, date: &str) -> Option<String> {
    if raw.len() <= 10 || raw == "1970-01-01T00:00:00Z" {
        return None;
    }
    let us = time::parse(raw)?;
    if let Some(name) = zone {
        let offset = calendar::zone(name)?.offset_s(us - time::UNIX).ok()?;
        let local = time::format(us + i64::from(offset) * 1_000_000)?;
        return (local.get(..10)? == date).then(|| format!("{} {name}", &local[11..19]));
    }
    let clock = raw.get(11..)?;
    if raw.get(..10)? != date || !clock.contains(':') {
        return None;
    }
    Some(clock.replace('Z', " UTC"))
}

// Keep income separate from disposal results. Mixed rows still show every
// leg in the detail view, without claiming their sum is a gain.
fn effect(change: &Value) -> Result<Value> {
    let mut income = None;
    let mut sums = [Decimal::zero(), Decimal::zero()];
    for (side, sum) in ["before", "after"].into_iter().zip(&mut sums) {
        let legs = array(&change[side]);
        let adjusted = legs.iter().any(|d| d["kind"] == "adjusted_disposal");
        for leg in legs {
            if adjusted && leg["kind"] == "disposal" {
                continue;
            }
            let receipt = leg["kind"] == "income";
            if *income.get_or_insert(receipt) != receipt {
                return Ok(Value::Null);
            }
            let n = leg["gain"]
                .as_str()
                .ok_or_else(|| invalid("Missing result."))?
                .parse::<Decimal>()?;
            *sum = sum.add(&n, &Context::RP2)?;
        }
    }
    Ok(
        json!({"income":income, "before":amount(&sums[0])?, "after":amount(&sums[1])?,
        "delta":amount(&sums[1].sub(&sums[0], &Context::RP2)?)?}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limits_fragments_across_legs_without_changing_their_totals() {
        let lots = vec![json!({"lot":"a","quantity":"1","basis":"1"}); 75];
        let mut v = json!({"changes":[{"before":[{"lots":lots,"gain":"10"},{"lots":lots,"gain":"30"}],
            "after":[{"lots":lots,"gain":"50"}]}]});
        let total = effect(&v["changes"][0]).unwrap();
        limit_lots(&mut v);
        let row = &v["changes"][0];
        assert_eq!(effect(row).unwrap(), total);
        assert_eq!(array(&row["before"][1]["lots"]).len(), 25);
        assert_eq!(row["before"][1]["lots_truncated"], true);
        assert_eq!(array(&row["after"][0]["lots"]).len(), 75);
    }

    #[test]
    fn adjusted_gain_replaces_the_sum_without_losing_any_matches() {
        let legs = vec![
            json!({"kind":"disposal","asset":"BTC","gain":"-3","lots":[{"lot":"a"}]}),
            json!({"kind":"disposal","asset":"BTC","gain":"-2","lots":[{"lot":"b"}]}),
        ];
        let mut figures = Figures {
            gain: Decimal::from(-5),
            income: Decimal::zero(),
            remaining: Decimal::zero(),
            years: BTreeMap::from([(2024, Decimal::from(-5))]),
            rows: BTreeMap::from([("sale".into(), legs.clone())]),
        };
        figures
            .adjust(&scenarios::Adjustment {
                row: "sale".into(),
                year: 2024,
                gain_delta: Decimal::from(5),
                gain: Decimal::zero(),
                basis: Decimal::from(20),
                replacements: vec!["new".into()],
            })
            .unwrap();
        assert_eq!(&figures.rows["sale"][..2], &legs);
        let change = json!({"before":legs,"after":figures.rows["sale"]});
        assert_eq!(effect(&change).unwrap()["delta"], "5");
    }

    #[test]
    fn sums_split_disposals_exactly_and_keeps_income_separate() {
        let d =
            json!({"before":[{"gain":"5.01"},{"gain":"-0.01"}],"after":[{"gain":"5.00000000001"}]});
        assert_eq!(effect(&d).unwrap()["delta"], "0.00000000001");
        let d = json!({"before":[{"gain":"10","kind":"income"}],"after":null});
        assert_eq!(effect(&d).unwrap()["delta"], "-10");
        assert_eq!(effect(&d).unwrap()["income"], true);
        let d = json!({"before":[{"gain":"10","kind":"income"},{"gain":"-2","kind":"fee"}]});
        assert!(effect(&d).unwrap().is_null());
    }

    #[test]
    fn clock_follows_the_book_across_midnight_and_never_invents_a_time() {
        let s = "2024-06-30T15:00:00Z";
        assert_eq!(
            clock(s, Some("Australia/Sydney"), "2024-07-01").as_deref(),
            Some("01:00:00 Australia/Sydney")
        );
        assert_eq!(
            clock(s, None, "2024-06-30").as_deref(),
            Some("15:00:00 UTC")
        );
        assert!(clock("2024-06-30", None, "2024-06-30").is_none());
    }
}
