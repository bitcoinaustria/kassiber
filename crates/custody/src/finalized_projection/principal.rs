use super::*;
use crate::evidence::canonical::LegRef;
use std::fmt::Write as _;

/// Construct one principal slice, retaining the raw unit rate when supplied.
pub fn slice_row(
    observation: &Value,
    quantity: &Value,
    rows: &Value,
    side: &str,
    fee: &BigInt,
) -> Result<Value, Error> {
    slice_row_with_rows(LegRef::Json(observation), quantity, rows, side, fee)
        .map(row::FinalizedRow::into_json)
}

/// The slice a principal row covers: a JSON slice object, or an
/// observation's hash and machine-integer bounds.
#[derive(Clone, Copy)]
pub(super) enum Slice<'q> {
    Value(&'q Value),
    Bounds { hash: &'q str, start: i64, end: i64 },
}

impl<'q> From<&'q Value> for Slice<'q> {
    fn from(value: &'q Value) -> Self {
        Self::Value(value)
    }
}

pub(super) fn slice_row_with_rows<'a, 'q>(
    observation: LegRef<'a>,
    quantity: impl Into<Slice<'q>>,
    rows: &'a dyn Rows,
    side: &str,
    fee: &BigInt,
) -> Result<row::FinalizedRow<'a>, Error> {
    let quantity = quantity.into();
    let mut base = base_row_with_rows(observation, rows)?;
    // The stored total prices the principal, or the fee of a fee-only row.
    let (original, stored_fee, includes_fee) = if codec::truth(&base["amount"]) {
        let flag = base.source().at("amount_includes_fee");
        let flag = if flag.is_null() {
            observation.at("amount_includes_fee")
        } else {
            flag
        };
        (&base["amount"], &base["fee"], codec::truth(flag))
    } else {
        (
            &observation["amount_msat"],
            &observation["fee_msat"],
            codec::truth(observation.at("amount_includes_fee")),
        )
    };
    // Python admits the amount before it looks at the price; a machine
    // integer needs no big one for that.
    if original.as_i64().is_none() {
        integer_big(original)?;
    }
    let no_rate = money::empty(&base["fiat_rate"]);
    if codec::total_sets_price(no_rate, &base["pricing_source_kind"]) {
        let value = if money::empty(&base["fiat_value_exact"]) {
            &base["fiat_value"]
        } else {
            &base["fiat_value_exact"]
        };
        if !money::empty(value) {
            let stored_fee = if includes_fee {
                integer_big(stored_fee)?
            } else {
                BigInt::from(0)
            };
            let priced = kassiber_pydecimal::BigRowAmounts::from_row(
                &text(&base["direction"]),
                integer_big(original)?,
                stored_fee,
                includes_fee,
            )
            .priced;
            // Python catches arithmetic/parse failures here, but not base-row admission.
            if let (true, Ok(rate)) = (
                priced > BigInt::from(0),
                money::Money::finite(value).and_then(|v| v.rate(&priced)),
            ) {
                rate.require_finite()?;
                let float = rate.float()?;
                // A stored rate that says the same keeps its spelling.
                if float != base["fiat_rate"] {
                    base.set("fiat_rate", float);
                    base.set("fiat_rate_exact", json!(rate.fixed()?));
                }
            }
        }
    }
    let hash = || match quantity {
        Slice::Value(quantity) => match &quantity["observation_hash"] {
            Value::String(hash) => std::borrow::Cow::Borrowed(hash.as_str()),
            hash => std::borrow::Cow::Owned(string(hash)),
        },
        Slice::Bounds { hash, .. } => std::borrow::Cow::Borrowed(hash),
    };
    let bounds = match quantity {
        Slice::Value(quantity) => quantity["start_msat"]
            .as_i64()
            .zip(quantity["end_msat"].as_i64()),
        Slice::Bounds { start, end, .. } => Some((start, end)),
    }
    .and_then(|(start, end)| end.checked_sub(start).map(|amount| (start, end, amount)));
    if let Some((start, end, amount)) = bounds {
        let hash = hash();
        let mut id = String::with_capacity(hash.len() + side.len() + 54);
        id.push_str("custody-tax:");
        id.push_str(&hash);
        write!(id, ":{start}:{end}:").expect("writing to a String");
        id.push_str(side);
        base.set("id", Value::String(id));
        base.set_int("amount", amount);
        base.set_int("custody_slice_start_msat", start);
        base.set_int("custody_slice_end_msat", end);
    } else {
        let (start, end) = match quantity {
            Slice::Value(quantity) => (
                integer_big(&quantity["start_msat"])?,
                integer_big(&quantity["end_msat"])?,
            ),
            Slice::Bounds { start, end, .. } => (BigInt::from(start), BigInt::from(end)),
        };
        base.set("id", json!(slice_row_id(&hash(), &start, &end, side)));
        base.set("amount", number(&(&end - &start)));
        base.set("custody_slice_start_msat", number(&start));
        base.set("custody_slice_end_msat", number(&end));
    }
    base.set_observed(
        "journal_transaction_id",
        observation,
        "anchor_transaction_id",
    );
    match i64::try_from(fee) {
        Ok(fee) => base.set_int("fee", fee),
        Err(_) => base.set("fee", number(fee)),
    }
    base.set_static("fiat_value", &NULL);
    base.set_static("fiat_value_exact", &NULL);
    base.set_static("custody_finalized_tax_projection", &TRUE);
    base.set_observed("custody_quantity_hash", observation, "quantity_hash");
    Ok(base)
}
