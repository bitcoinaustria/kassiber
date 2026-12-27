//! Relai's order history. Relai holds no coins: a purchase goes straight to
//! the user's own wallet and a sale comes from it. The export is evidence for
//! the prices of those payments, never a balance of its own.
use super::exchange::{bitcoin, plain, Columns};
use super::river::{abs, arithmetic, nonnegative, positive, repr, zero};
use super::*;

pub(in crate::file_import) const CSV_LAYOUTS: crate::file_import::signatures::Layouts = &[&[
    "transaction type",
    "btc amount",
    "fiat amount (excl. fees)",
    "operation id",
]];

const REQUIRED: &[&str] = &[
    "Date",
    "Transaction Type",
    "BTC Amount",
    "Fiat Amount (excl. fees)",
    "Fiat Currency",
    "Fee",
    "Fee Currency",
    "Operation ID",
];

/// Payouts can follow the order by hours; Pocket's window holds here too.
const TOLERANCE: i64 = 172_800;

pub(super) fn parse(rows: Vec<csv::Row>) -> Result<Vec<csv::Row>, AppError> {
    exchange::headers(&rows, REQUIRED, "Relai")?;
    rows.iter()
        .enumerate()
        .map(|(index, row)| record(row, index + 1))
        .collect()
}

fn record(row: &csv::Row, index: usize) -> Result<csv::Row, AppError> {
    let c = Columns::new(row);
    let refuse = |what: String| {
        AppError::new("validation", format!("Relai row {index} {what}"))
            .with_hint("Export the order history as CSV from Relai and import that file unchanged.")
    };
    let needed = |name: &str| {
        c.opt(&[name])
            .ok_or_else(|| refuse(format!("has no {name}")))
    };
    let amount = |name: &str| -> Result<PriceNumber, AppError> {
        let raw = needed(name)?;
        let number = plain(&raw)
            .ok_or_else(|| refuse(format!("has '{raw}' in {name}, not a plain decimal")))?;
        abs(number)
    };
    let label = needed("Transaction Type")?;
    let (direction, kind) = match kassiber_pytext::lower(&label).as_str() {
        "buy" => ("inbound", "buy"),
        "sell" => ("outbound", "sell"),
        _ => {
            return Err(refuse(format!(
                "has unsupported Transaction Type '{label}'"
            )))
        }
    };
    let fiat = kassiber_pytext::upper(&needed("Fiat Currency")?);
    let btc = amount("BTC Amount")?;
    if !positive(&btc)? {
        return Err(refuse("has no bitcoin amount".into()));
    }
    let gross = amount("Fiat Amount (excl. fees)")?;
    if let Some(raw) = c.opt(&["BTC Price"]) {
        let price = plain(&raw).ok_or_else(|| refuse("has an invalid BTC Price".into()))?;
        if !positive(&price)? || !positive(&gross)? {
            return Err(refuse("has no positive price or amount".into()));
        }
        if !settlement::agrees(&btc, &price, &gross, &fiat)? {
            return Err(refuse(
                "has a fiat amount that disagrees with BTC Price".into(),
            ));
        }
    }
    let fee = match c.opt(&["Fee"]) {
        Some(_) => amount("Fee")?,
        None => zero(),
    };
    if positive(&fee)? {
        let unit = kassiber_pytext::upper(&needed("Fee Currency")?);
        if unit != fiat {
            let what = if bitcoin(Some(&unit)).is_some() {
                "charges its fee in bitcoin".into()
            } else {
                format!("charges its fee in {unit}, not in {fiat}")
            };
            return Err(refuse(what));
        }
    }
    let value = if direction == "inbound" {
        arithmetic(&gross, &fee, '+')?
    } else {
        nonnegative(arithmetic(&gross, &fee, '-')?)?
    };
    // Only the total: journals price from a stored rate first, and the
    // export's `BTC Price` does not hold the fee.
    let occurred = needed("Date")?;
    let reference = needed("Operation ID")?;
    Ok(csv::Row {
        headers: vec![],
        rest: None,
        original: None,
        data: json!({"txid":format!("relai:{reference}"),"occurred_at":occurred,"direction":direction,"asset":"BTC","amount":repr(&btc),"fee":"0","fiat_value":repr(&value),"fiat_currency":fiat,"pricing_source_kind":"exchange_execution","pricing_provider":"Relai","pricing_pair":format!("BTC-{fiat}"),"pricing_timestamp":occurred,"pricing_method":"relai_csv","pricing_external_ref":reference,"pricing_quality":"exact","kind":kind,"description":format!("Relai {kind}"),"counterparty":"Relai","_exchange_evidence_match_by_economics":true,"_exchange_evidence_match_time_tolerance_seconds":TOLERANCE,"raw_json":config::stored_json(&c.json())}),
    })
}
