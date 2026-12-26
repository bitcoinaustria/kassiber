//! Trade Republic's transaction export: one file for cash, securities and
//! crypto. Only its Bitcoin rows are read, as an active custodial ledger.
//! A Bitcoin row of a type not listed here stops the import.
use super::exchange::{plain, Columns};
use super::river::{abs, arithmetic, nonnegative, positive, repr, zero};
use super::*;

const REQUIRED: &[&str] = &[
    "datetime",
    "account_type",
    "category",
    "type",
    "asset_class",
    "symbol",
    "shares",
    "price",
    "amount",
    "fee",
    "tax",
    "currency",
    "transaction_id",
];

pub(super) fn load(file: &str) -> Result<Vec<csv::Row>, AppError> {
    parse(rows(&csv::read_text(file)?)?)
}

/// The export came with commas and, for a while, with semicolons.
pub(super) fn delimiter(text: &str) -> char {
    let header = text.lines().next().unwrap_or_default();
    if header.contains(';') {
        ';'
    } else {
        ','
    }
}

pub(super) fn rows(text: &str) -> Result<Vec<csv::Row>, AppError> {
    csv::rows_delimited(text, delimiter(text))
}

pub(super) fn parse(rows: Vec<csv::Row>) -> Result<Vec<csv::Row>, AppError> {
    exchange::headers(&rows, REQUIRED, "Trade Republic")?;
    let mut account = None;
    let mut out = Vec::new();
    // The heading is line 1.
    for (row, line) in rows.iter().zip(2..) {
        let c = Columns::new(row);
        if row.rest.is_some() {
            return Err(refuse(line, "has more fields than the heading".into()));
        }
        let class = kassiber_pytext::upper(&c.opt(&["asset_class"]).unwrap_or_default());
        let symbol = kassiber_pytext::upper(&c.opt(&["symbol"]).unwrap_or_default());
        if class != "CRYPTO" || symbol != "BTC" {
            continue;
        }
        // A child's account belongs to another taxpayer.
        let holder = c.opt(&["account_type"]).unwrap_or_default();
        if *account.get_or_insert_with(|| holder.clone()) != holder {
            return Err(refuse(
                line,
                "belongs to another account than the rows before it".into(),
            ));
        }
        out.push(record(&c, line)?);
    }
    Ok(out)
}

fn refuse(line: usize, what: String) -> AppError {
    AppError::new("validation", format!("Trade Republic line {line} {what}"))
        .with_hint("Export the transactions as CSV in the Trade Republic app and import that file unchanged. Nothing was imported.")
}

fn record(c: &Columns, line: usize) -> Result<csv::Row, AppError> {
    let needed = |name: &str| {
        c.opt(&[name])
            .ok_or_else(|| refuse(line, format!("has no {name}")))
    };
    let signed = |name: &str| -> Result<PriceNumber, AppError> {
        let raw = needed(name)?;
        plain(&raw)
            .ok_or_else(|| refuse(line, format!("has '{raw}' in {name}, not a plain decimal")))
    };
    let optional = |name: &str| -> Result<PriceNumber, AppError> {
        c.opt(&[name]).map_or_else(|| Ok(zero()), |_| signed(name))
    };
    let category = kassiber_pytext::upper(&needed("category")?);
    let label = kassiber_pytext::upper(&needed("type")?);
    let (direction, kind) = match (category.as_str(), label.as_str()) {
        ("TRADING", "BUY") => ("inbound", "buy"),
        ("TRADING", "SELL") => ("outbound", "sell"),
        ("DELIVERY", "FREE_RECEIPT") => ("inbound", "deposit"),
        ("DELIVERY", "FREE_DELIVERY") => ("outbound", "withdrawal"),
        _ => {
            return Err(refuse(
                line,
                format!("moves bitcoin with the unsupported type '{category} {label}'"),
            ))
        }
    };
    let shares = signed("shares")?;
    let btc = abs(shares.clone())?;
    if !positive(&btc)? {
        return Err(refuse(line, "has no bitcoin amount".into()));
    }
    // Sales and sends are negative. Another sign is another meaning.
    if positive(&shares)? != (direction == "inbound") {
        return Err(refuse(
            line,
            format!("has shares whose sign does not fit '{label}'"),
        ));
    }
    let fee = optional("fee")?;
    if positive(&fee)? {
        return Err(refuse(line, "has a fee that pays the account".into()));
    }
    let fee = abs(fee)?;
    let tax = optional("tax")?;
    let (value, currency) = if matches!(kind, "buy" | "sell") {
        let currency = kassiber_pytext::upper(&needed("currency")?);
        let price = signed("price")?;
        if !positive(&price)? {
            return Err(refuse(line, "has no positive price".into()));
        }
        // A purchase takes cash from the account, a sale adds it.
        let cash = signed("amount")?;
        let gross = abs(cash.clone())?;
        if positive(&gross)? && positive(&cash)? != (kind == "sell") {
            return Err(refuse(
                line,
                format!("has an amount whose sign does not fit '{label}'"),
            ));
        }
        check_gross(line, &btc, &price, &gross)?;
        let value = if kind == "buy" {
            if positive(&abs(tax)?)? {
                return Err(refuse(line, "charges a tax on a purchase".into()));
            }
            arithmetic(&gross, &fee, '+')?
        } else {
            // A tax withheld is paid from the proceeds, it does not lower them.
            nonnegative(arithmetic(&gross, &fee, '-')?)?
        };
        // Only the total: journals price from a stored rate first, and the
        // export's `price` does not hold the fee.
        (Some(value), Some(currency))
    } else {
        (None, None)
    };
    let source = value.as_ref().map(|_| "exchange_execution");
    let id = needed("transaction_id")?;
    let occurred = needed("datetime")?;
    let description = match c.opt(&["description"]) {
        Some(note) => format!("Trade Republic {kind} - {note}"),
        None => format!("Trade Republic {kind}"),
    };
    // Older bookings carry the day at midnight sharp, not the time.
    let clock = occurred.split_once('T').map(|(_, clock)| clock);
    let day_only = clock.is_none_or(|clock| {
        clock
            .bytes()
            .all(|b| matches!(b, b'0' | b':' | b'.' | b'Z'))
    });
    let mut row = csv::Row {
        headers: vec![],
        rest: None,
        original: None,
        data: json!({"txid":format!("traderepublic:{id}"),"occurred_at":occurred,"direction":direction,"asset":"BTC","amount":repr(&btc),"fee":"0","fiat_value":value.as_ref().map(repr),"fiat_currency":currency,"pricing_source_kind":source,"pricing_provider":"Trade Republic","pricing_pair":currency.as_ref().map(|c| format!("BTC-{c}")),"pricing_method":source.map(|_| "traderepublic_csv"),"pricing_external_ref":id,"pricing_quality":source.map(|_| "exact"),"kind":kind,"description":description,"counterparty":"Trade Republic","raw_json":config::stored_json(&c.json())}),
    };
    if day_only {
        markers::hand(&mut row.data, TIME_PRECISION, "day");
    }
    Ok(row)
}

/// `amount` is shares times price, with the fee beside it. A revision that
/// put the fee inside would shift every cost basis, so the row must add up to
/// the cent. A price shown with two decimals adds up to half a cent per bitcoin.
fn check_gross(
    line: usize,
    btc: &PriceNumber,
    price: &PriceNumber,
    gross: &PriceNumber,
) -> Result<(), AppError> {
    let number = |text: &str| PriceNumber::import_price(text, "price");
    let expected = arithmetic(btc, price, '*')?;
    let slack = arithmetic(
        &number("0.01")?,
        &arithmetic(btc, &number("0.005")?, '*')?,
        '+',
    )?;
    let off = abs(arithmetic(&expected, gross, '-')?)?;
    if positive(&arithmetic(&off, &slack, '-')?)? {
        return Err(refuse(
            line,
            "has an amount that is not shares times price".into(),
        ));
    }
    Ok(())
}
