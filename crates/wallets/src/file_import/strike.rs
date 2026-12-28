//! Strike active custodial history retains Lightning identity separately from txids.
use super::exchange::Columns;
use super::river::{abs, arithmetic, nonnegative, number, positive, repr, truth, zero};
use super::*;
const REQUIRED: &[&str] = &[
    "Reference",
    "Date & Time (UTC)",
    "Transaction Type",
    "Amount BTC",
];
fn decimal(value: Option<String>) -> Result<Option<PriceNumber>, AppError> {
    if value
        .as_ref()
        .is_some_and(|s| ["-", "–", "—"].contains(&kassiber_pytext::strip(s)))
    {
        return Ok(None);
    }
    number(value)
}
fn date(value: Option<String>) -> Option<String> {
    let value = value
        .map(|s| kassiber_pytext::strip(&s).to_owned())
        .filter(|s| !s.is_empty())?;
    let bits = value
        .split(|c| kassiber_pytext::is_space(u32::from(c)))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    if bits.len() == 2 {
        return Some(slash_date(bits[0], bits[1]).unwrap_or(value));
    }
    if bits.len() != 4 {
        return Some(value);
    }
    // strptime's month lookup rejects the non-ASCII lookalikes its regex may match.
    let month = bits[0]
        .chars()
        .map(|ch| ch.to_ascii_lowercase())
        .collect::<String>();
    let month = match month.as_str() {
        "jan" | "january" => 1,
        "feb" | "february" => 2,
        "mar" | "march" => 3,
        "apr" | "april" => 4,
        "may" => 5,
        "jun" | "june" => 6,
        "jul" | "july" => 7,
        "aug" | "august" => 8,
        "sep" | "september" => 9,
        "oct" | "october" => 10,
        "nov" | "november" => 11,
        "dec" | "december" => 12,
        _ => return Some(value),
    };
    let clock = bits[3].split(':').collect::<Vec<_>>();
    if bits[2].chars().count() != 4
        || !bits[2]
            .chars()
            .all(|c| kassiber_pytext::decimal_value(u32::from(c)).is_some())
        || clock.len() != 3
    {
        return Some(value);
    }
    // Python's day regex restricts ASCII digits more tightly than its clock regexes.
    let valid = |text: &str, which: usize| {
        let v = text.chars().collect::<Vec<_>>();
        if !(1..=2).contains(&v.len())
            || !v
                .iter()
                .all(|c| kassiber_pytext::decimal_value(u32::from(*c)).is_some())
        {
            return false;
        }
        if v.len() == 1 {
            return which != 0 || ('1'..='9').contains(&v[0]);
        }
        match which {
            0 => {
                ['1', '2'].contains(&v[0])
                    || v[0] == '0' && ('1'..='9').contains(&v[1])
                    || v[0] == '3' && ['0', '1'].contains(&v[1])
            }
            1 => ['0', '1'].contains(&v[0]) || v[0] == '2' && ['0', '1', '2', '3'].contains(&v[1]),
            _ => {
                ['0', '1', '2', '3', '4', '5'].contains(&v[0])
                    || which == 3 && v[0] == '6' && ['0', '1'].contains(&v[1])
            }
        }
    };
    if !valid(bits[1], 0) || !valid(clock[0], 1) || !valid(clock[1], 2) || !valid(clock[2], 3) {
        return Some(value);
    }
    let fields = [bits[2], bits[1], clock[0], clock[1], clock[2]];
    let Some(n) = fields
        .into_iter()
        .map(|s| {
            kassiber_pytext::parse_int(s)
                .ok()
                .and_then(|n| n.to_string().parse::<i64>().ok())
        })
        .collect::<Option<Vec<_>>>()
    else {
        return Some(value);
    };
    let iso = format!(
        "{:04}-{month:02}-{:02}T{:02}:{:02}:{:02}Z",
        n[0], n[1], n[2], n[3], n[4]
    );
    Some(crate::time::timestamp(&iso).unwrap_or(value))
}
/// ASCII digits of one to `max` places as a number.
fn digits(text: &str, max: usize) -> Option<u32> {
    (!text.is_empty() && text.len() <= max && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}
/// The Activity export's `M/D/YYYY H:MM` (seconds optional), month first; a
/// first field above 12 is refused for the whole file by [`month_first`].
fn slash_date(day: &str, clock: &str) -> Option<String> {
    let [month, mday, year] = day.split('/').collect::<Vec<_>>()[..] else {
        return None;
    };
    let (month, mday) = (digits(month, 2)?, digits(mday, 2)?);
    let year = (year.len() == 4).then(|| digits(year, 4)).flatten()?;
    let clock = clock.split(':').collect::<Vec<_>>();
    let (hour, minute) = (digits(clock.first()?, 2)?, digits(clock.get(1)?, 2)?);
    let second = match clock.get(2) {
        Some(s) => digits(s, 2)?,
        None => 0,
    };
    if clock.len() > 3 || !(1..=12).contains(&month) || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let iso = format!("{year:04}-{month:02}-{mday:02}T{hour:02}:{minute:02}:{second:02}Z");
    crate::time::timestamp(&iso).ok()
}
/// Strike writes the Activity export's dates month first; a file whose first
/// date field passes 12 was written day first, which a row whose day is 12 or
/// less could not reveal, so the whole file is refused rather than misdated.
fn month_first(rows: &[csv::Row]) -> Result<(), AppError> {
    for row in rows {
        let Some(value) = Columns::new(row).opt(&["Date & Time (UTC)"]) else {
            continue;
        };
        let Some((month, _)) = kassiber_pytext::strip(&value).split_once('/') else {
            continue;
        };
        if digits(month, 2).is_some_and(|m| m > 12) {
            return Err(AppError::new(
                "validation",
                format!("Strike CSV date '{value}' is not month first"),
            )
            .with_hint(
                "Kassiber reads the Strike Activity export's dates as month/day/year; export it again from Strike without changing the dates",
            ));
        }
    }
    Ok(())
}
fn currency(c: &Columns) -> Option<String> {
    for key in c.keys() {
        let label = kassiber_pytext::strip(key);
        let lower = kassiber_pytext::casefold(label);
        if ["btc price", "amount btc", "fee btc"].contains(&lower.as_str()) {
            continue;
        }
        let crypto = |s: &str| exchange::bitcoin(Some(s)).is_some();
        if label.contains('(')
            && label.contains(')')
            && ["amount", "fee", "cost basis"]
                .iter()
                .any(|p| lower.starts_with(p))
        {
            let candidate = label.rsplit_once('(').unwrap().1.split(')').next().unwrap();
            let value = asset(kassiber_pytext::strip(candidate));
            if !value.is_empty() && !crypto(&value) {
                return Some(value);
            }
        }
        let parts = label
            .split(|ch| kassiber_pytext::is_space(u32::from(ch)))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        if parts.len() >= 2 && ["amount", "fee"].contains(&river::column(parts[0]).as_str()) {
            let value = asset(parts.last().unwrap());
            if !value.is_empty() && !crypto(&value) {
                return Some(value);
            }
        }
    }
    None
}
fn kind(tag: &str, direction: &str) -> String {
    let tag = kassiber_pytext::casefold(kassiber_pytext::strip(tag));
    match tag.as_str() {
        "buy" | "purchase" => "buy".into(),
        "sell" | "sale" => "sell".into(),
        "receive" | "received" => "receive".into(),
        "send" | "sent" => "send".into(),
        "withdraw" | "withdrawal" => "withdrawal".into(),
        "" => direction.into(),
        _ => tag.replace(' ', "_"),
    }
}
pub(super) fn parse(
    rows: Vec<csv::Row>,
    tally: &mut assets::Tally,
) -> Result<Vec<csv::Row>, AppError> {
    exchange::headers(&rows, REQUIRED, "Strike")?;
    month_first(&rows)?;
    let roles = orders(&rows)?;
    let mut out = Vec::new();
    let reference = |row: &csv::Row| Columns::new(row).opt(&["Reference"]);
    let cancelled: std::collections::BTreeSet<_> = rows
        .iter()
        .filter(|row| stage(&Columns::new(row)) == Stage::Cancelled)
        .filter_map(reference)
        .collect();
    for (row, role) in rows.iter().zip(&roles) {
        match role {
            Role::Row => match record(row, None)? {
                Some(record) => out.push(record),
                None => tally.leave("fiat_only", 1),
            },
            Role::Executed(at) => out.extend(record(row, Some(&rows[*at]))?),
            // Read like any other row, so a held row's fees and numbers are
            // refused as a booked one's would be, then left out.
            Role::Held => {
                record(row, None)?;
            }
        }
    }
    let held = rows.iter().zip(&roles);
    for (row, _) in held.filter(|(_, role)| matches!(role, Role::Held)) {
        // An execution is booked with the row that reserved its bitcoin.
        if reference(row).is_some_and(|r| cancelled.contains(&r)) {
            tally.leave("cancelled", 1);
        } else if stage(&Columns::new(row)) != Stage::Executed {
            tally.leave("other", 1);
        }
    }
    Ok(out)
}
/// How a row books once the rows sharing its `Reference` are read together.
enum Role {
    /// On its own, as every row did before target orders.
    Row,
    /// The BTC leg of an executed target order; the row at this index holds
    /// its execution (time, price and the fiat it credited).
    Executed(usize),
    /// Not booked: a cancelled order's reservation and release, an open
    /// order's reservation (the bitcoin is still the owner's), or an
    /// execution its BTC leg carries.
    Held,
}
/// Where a sale row stands in a target order's life, as its `Description`
/// says. Amounts alone never make a row an open, executed or cancelled
/// order.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// No target order named: an instant sale.
    Instant,
    Initiated,
    Executed,
    /// Any description naming a cancellation or expiry.
    Cancelled,
    /// A target or limit order in a stage Kassiber does not know.
    Unknown,
}
fn stage(c: &Columns) -> Stage {
    let text = c
        .opt(&["Description"])
        .map(|d| kassiber_pytext::casefold(kassiber_pytext::strip(&d)))
        .unwrap_or_default();
    if text.contains("cancel") || text.contains("expire") {
        Stage::Cancelled
    } else if text.contains("target order") || text.contains("limit order") {
        if text.starts_with("initiated") {
            Stage::Initiated
        } else if text.starts_with("executed") {
            Stage::Executed
        } else {
            Stage::Unknown
        }
    } else {
        Stage::Instant
    }
}
/// One sale row of a `Reference`: its signed BTC and fiat amounts (each
/// absent when the export leaves it empty, a dash or zero) and its stage.
struct Leg {
    at: usize,
    btc: Option<PriceNumber>,
    cash: Option<PriceNumber>,
    stage: Stage,
}
impl Leg {
    /// Whether the BTC amount leaves the account; a special value reads as
    /// neither direction and is refused by the record.
    fn debits(&self) -> Result<bool, AppError> {
        Ok(match &self.btc {
            Some(n @ PriceNumber::Finite(_)) => !positive(n)?,
            _ => false,
        })
    }
    fn credits(&self) -> Result<bool, AppError> {
        Ok(match &self.btc {
            Some(n @ PriceNumber::Finite(_)) => positive(n)?,
            _ => false,
        })
    }
}
/// Strike's Activity export books a target (limit) sale in two rows under one
/// `Reference`: `Initiated target order` reserves the bitcoin (its BTC amount
/// with the fee in it, no fiat), then `Executed target order` credits the
/// fiat (no BTC) or `Cancelled/expired target order` gives the same bitcoin
/// back. A cancelled pair moves nothing and an open reservation is still the
/// owner's bitcoin, so neither is booked; an executed pair is one sale at the
/// execution. Each stage is read from the row's description, never guessed
/// from its amounts; any other set of sale rows under one reference, and a
/// buy or sale whose bitcoin moves the wrong way, is refused rather than
/// read as something else.
fn orders(rows: &[csv::Row]) -> Result<Vec<Role>, AppError> {
    let mut roles = rows.iter().map(|_| Role::Row).collect::<Vec<_>>();
    let mut groups = std::collections::BTreeMap::<String, Vec<usize>>::new();
    for (at, row) in rows.iter().enumerate() {
        let c = Columns::new(row);
        let tag = c.opt(&["Transaction Type"]).map(|t| kind(&t, ""));
        match (tag.as_deref(), c.opt(&["Reference"])) {
            (Some("sell"), Some(reference)) => groups.entry(reference).or_default().push(at),
            (Some("buy"), Some(reference)) => {
                let (btc, cash) = legs(&c, &currency(&c))?;
                let leg = Leg {
                    at,
                    btc,
                    cash,
                    stage: Stage::Instant,
                };
                if leg.debits()? {
                    return Err(wrong_way(&reference, "buy"));
                }
            }
            _ => {}
        }
    }
    for (reference, members) in groups {
        let mut read = Vec::new();
        for at in &members {
            let c = Columns::new(&rows[*at]);
            let (btc, cash) = legs(&c, &currency(&c))?;
            read.push(Leg {
                at: *at,
                btc,
                cash,
                stage: stage(&c),
            });
        }
        let refused = || {
            AppError::new(
                "validation",
                format!("Strike CSV rows with Reference {reference} are not a sale Kassiber reads"),
            )
            .with_hint("Kassiber reads an instant sale, and a target order that was initiated and then executed or cancelled; export the complete Strike history and import it again")
        };
        // The reservation of a target order: its bitcoin leaves, no fiat.
        let reserves = |leg: &Leg| -> Result<bool, AppError> {
            Ok(leg.stage == Stage::Initiated && leg.cash.is_none() && leg.debits()?)
        };
        match &read[..] {
            [sale] if sale.stage == Stage::Instant && sale.btc.is_some() => {
                if sale.credits()? {
                    return Err(wrong_way(&reference, "sale"));
                }
            }
            // An open order: the reservation stays the owner's bitcoin.
            [open] if reserves(open)? => roles[open.at] = Role::Held,
            [lone] if lone.stage == Stage::Executed => {
                return Err(AppError::new(
                    "validation",
                    format!("Strike CSV executes the target order {reference} without the row that reserved its bitcoin"),
                )
                .with_hint("Export the complete Strike history, not a date range, and import it again"));
            }
            [a, b] => {
                let (reservation, then) = if a.stage == Stage::Initiated {
                    (a, b)
                } else {
                    (b, a)
                };
                if !reserves(reservation)? {
                    return Err(refused());
                }
                let gross = reservation
                    .btc
                    .as_ref()
                    .expect("a reservation debits bitcoin");
                match then {
                    Leg {
                        stage: Stage::Cancelled,
                        btc: Some(back),
                        cash: None,
                        ..
                    } if then.credits()?
                        && !truth(&arithmetic(&abs(gross.clone())?, back, '-')?) =>
                    {
                        roles[reservation.at] = Role::Held;
                        roles[then.at] = Role::Held;
                    }
                    Leg {
                        stage: Stage::Executed,
                        btc: None,
                        cash: Some(credit),
                        ..
                    } if positive(credit)? => {
                        // An executed order's bitcoin fee is the reservation's
                        // (its BTC amount has it in it); one on the execution
                        // row, or one that is not a number, has nowhere to go.
                        if decimal(Columns::new(&rows[then.at]).get(&["Fee BTC"]))?.is_some_and(
                            |fee| !matches!(fee, PriceNumber::Finite(_)) || truth(&fee),
                        ) {
                            return Err(AppError::new(
                                "validation",
                                format!("Strike CSV executes the target order {reference} with a bitcoin fee on the execution"),
                            )
                            .with_hint("Kassiber reads a target order's bitcoin fee from the row that reserved the bitcoin; record this sale by hand or ask for support"));
                        }
                        roles[reservation.at] = Role::Executed(then.at);
                        roles[then.at] = Role::Held;
                    }
                    _ => return Err(refused()),
                }
            }
            _ => return Err(refused()),
        }
    }
    Ok(roles)
}
/// The signed BTC amount and the signed fiat amount of a row, each absent
/// when the export leaves it empty, a dash or zero.
fn legs(
    c: &Columns,
    fiat: &Option<String>,
) -> Result<(Option<PriceNumber>, Option<PriceNumber>), AppError> {
    let btc = decimal(c.get(&["Amount BTC"]))?.filter(truth);
    let cash = fiat_column(c, fiat, "Amount", false)?.filter(truth);
    Ok((btc, cash))
}
/// A buy whose bitcoin leaves the account, or a sale whose bitcoin arrives.
fn wrong_way(reference: &str, what: &str) -> AppError {
    AppError::new(
        "validation",
        format!("Strike CSV {what} {reference} moves bitcoin the wrong way"),
    )
    .with_hint("A Strike buy credits bitcoin and a sale debits it; export the history again from Strike without editing it")
}
/// The `<key> <fiat>` or `<key> (<fiat>)` column of the export's fiat.
fn fiat_column(
    c: &Columns,
    fiat: &Option<String>,
    key: &str,
    parentheses_first: bool,
) -> Result<Option<PriceNumber>, AppError> {
    let Some(fiat) = fiat else { return Ok(None) };
    let plain = format!("{key} {fiat}");
    let parentheses = format!("{key} ({fiat})");
    let names = if parentheses_first {
        [parentheses.as_str(), plain.as_str()]
    } else {
        [plain.as_str(), parentheses.as_str()]
    };
    decimal(c.get(&names))
}
/// How far a fiat figure is from the bitcoin's worth at its price, when it
/// is within the cents Strike rounds its amount, fee and price to; a special
/// value (NaN, infinity) is near nothing and is left to the record's own
/// validation.
fn near(figure: &PriceNumber, worth: &PriceNumber) -> Result<Option<PriceNumber>, AppError> {
    if [figure, worth]
        .iter()
        .any(|n| !matches!(n, PriceNumber::Finite(_)))
    {
        return Ok(None);
    }
    let tolerance = PriceNumber::parse("0.02")?;
    let gap = abs(arithmetic(figure, worth, '-')?)?;
    Ok((!positive(&arithmetic(&gap, &tolerance, '-')?)?).then_some(gap))
}
/// Whether the price shows the fiat column to be the `other` reading (the
/// fee on the other side of it) rather than the `usual` one. Only a reading
/// the price supports better is taken: when both are within Strike's
/// rounding, the nearer one wins, and two equally near readings are refused
/// rather than picked.
fn reads_other(
    worth: &PriceNumber,
    other: &PriceNumber,
    usual: &PriceNumber,
    reference: &str,
) -> Result<bool, AppError> {
    match (near(other, worth)?, near(usual, worth)?) {
        (Some(_), None) => Ok(true),
        (Some(a), Some(b)) => {
            let closer = arithmetic(&b, &a, '-')?;
            if !truth(&closer) {
                return Err(AppError::new(
                    "validation",
                    format!("Strike CSV row {reference} does not show whether its fiat amount includes its fee"),
                )
                .with_hint("Its fiat fee is too small for the price to tell; export the history again from Strike without editing it"));
            }
            positive(&closer)
        }
        (None, None) => Err(AppError::new("validation", format!("Strike CSV row {reference} has a fiat amount that disagrees with BTC Price and fee"))),
        (None, Some(_)) => Ok(false),
    }
}
fn record(row: &csv::Row, execution: Option<&csv::Row>) -> Result<Option<csv::Row>, AppError> {
    let c = Columns::new(row);
    let reference = c.opt(&["Reference"]).ok_or_else(|| {
        AppError::new(
            "app_error",
            "Strike CSV has a BTC-side row without a Reference",
        )
    })?;
    let Some(amount_signed) = decimal(c.get(&["Amount BTC"]))? else {
        return Ok(None);
    };
    if !truth(&amount_signed) {
        return Ok(None);
    }
    let direction = if positive(&amount_signed)? {
        "inbound"
    } else {
        "outbound"
    };
    let amount = abs(amount_signed)?;
    let fee = abs(decimal(c.get(&["Fee BTC"]))?
        .filter(truth)
        .unwrap_or_else(zero))?;
    // Strike's BTC amount is the whole balance change: a send's or a sale's
    // fee is already in it (an executed target order's fiat is the amount
    // less the fee at its price; a cancelled one gives the amount back).
    let includes_fee = direction == "outbound" && truth(&fee);
    let principal = if includes_fee {
        let principal = arithmetic(&amount, &fee, '-')?;
        if !positive(&principal)? && truth(&principal) {
            return Err(AppError::new(
                "validation",
                format!("Strike CSV row {reference} has a fee larger than its BTC amount"),
            ));
        }
        principal
    } else {
        amount.clone()
    };
    // An executed target order's time, price and fiat are its execution's.
    let priced_by = execution.map(Columns::new);
    let p = priced_by.as_ref().unwrap_or(&c);
    let fiat = currency(&c);
    let amount_fiat = fiat_column(p, &fiat, "Amount", false)?;
    let fee_fiat = abs(fiat_column(p, &fiat, "Fee", false)?
        .filter(truth)
        .unwrap_or_else(zero))?;
    let cost_basis = fiat_column(&c, &fiat, "Cost Basis", true)?;
    let mut rate = Some(abs(decimal(p.get(&["BTC Price"]))?
        .filter(truth)
        .unwrap_or_else(zero))?);
    if rate.as_ref().is_some_and(|n| !truth(n)) {
        rate = None
    }
    let tag = c
        .opt(&["Transaction Type"])
        .unwrap_or_else(|| "transaction".into());
    let destination = c.opt(&["Destination"]);
    let description = p.opt(&["Description"]);
    let note = c.opt(&["Note"]);
    let transaction = c.opt(&["Transaction Hash"]);
    let lightning = river::column(&format!(
        "{tag} {}",
        destination.as_deref().unwrap_or_default()
    ))
    .contains("lightning")
        || destination.as_ref().is_some_and(|s| {
            ["lnbc", "lntb", "lnbcrt", "lightning:"]
                .iter()
                .any(|p| river::column(s).starts_with(p))
        })
        // A payment to a Lightning address or LNURL that names a hash: the
        // hash is the payment's, never an on-chain transaction id.
        || (transaction.is_some()
            && destination
                .as_deref()
                .is_some_and(markers::lightning_destination));
    let payment_hash = if lightning {
        transaction.as_deref().and_then(hash)
    } else {
        None
    };
    // What the destination says about the rail when no txid names one: a
    // Bitcoin address is kept for the links to check against the receipt;
    // a Lightning address, LNURL or a Strike username is off chain.
    let address = destination
        .as_deref()
        .filter(|d| direction == "outbound" && markers::bitcoin_address(d));
    let rail = match destination.as_deref() {
        Some(d) if !lightning && transaction.is_none() && !markers::bitcoin_address(d) => {
            if markers::lightning_destination(d) {
                Some("lightning")
            } else if direction == "outbound" {
                Some("internal")
            } else {
                None
            }
        }
        _ => None,
    };
    let external = match (lightning, transaction) {
        (false, Some(hash)) => hash,
        _ => format!("strike:{reference}"),
    };
    let kind = kind(&tag, direction);
    // What the bitcoin was worth at the row's own price, to tell whether the
    // fiat column already has the fiat fee in it.
    let finite = |n: &PriceNumber| matches!(n, PriceNumber::Finite(_));
    if kind == "sell" && !finite(&fee_fiat) {
        return Err(AppError::new(
            "validation",
            format!("Strike CSV sale {reference} has a fiat fee that is not a number"),
        ));
    }
    // A sale whose bitcoin fee came out of the bitcoin sold and whose fiat
    // fee came out of the proceeds could be one fee shown twice or two fees;
    // Strike's samples carry only one, so neither reading is guessed.
    let own_fiat_fee = match execution {
        Some(_) => fiat_column(&c, &fiat, "Fee", false)?.filter(truth),
        None => None,
    };
    if direction == "outbound"
        && kind == "sell"
        && truth(&fee)
        && (truth(&fee_fiat) || own_fiat_fee.is_some())
    {
        return Err(AppError::new(
            "validation",
            format!("Strike CSV sale {reference} has both a bitcoin fee and a fiat fee"),
        )
        .with_hint("Kassiber cannot tell whether they are one fee or two; record the sale by hand or ask for support"));
    }
    let worth = rate
        .as_ref()
        .filter(|rate| finite(rate))
        .map(|rate| arithmetic(&principal, rate, '*'))
        .transpose()?;
    let value = if let Some(value) = amount_fiat {
        let cash = abs(value)?;
        if matches!(kind.as_str(), "buy" | "sell") && !truth(&fee_fiat) {
            if let Some(worth) = &worth {
                if near(&cash, worth)?.is_none() {
                    return Err(AppError::new("validation", format!("Strike CSV row {reference} has a fiat amount that disagrees with BTC Price")));
                }
            }
        }
        // Only finite figures are compared; the record refuses the others.
        let worth = worth
            .as_ref()
            .filter(|_| finite(&cash) && finite(&fee_fiat) && truth(&fee_fiat));
        Some(if direction == "inbound" && kind == "buy" {
            // The cost with the fee in it; the column already has it when
            // the price shows the bitcoin cost the column less the fee.
            let less = arithmetic(&cash, &fee_fiat, '-')?;
            match worth {
                Some(w) if reads_other(w, &less, &cash, &reference)? => cash,
                _ => arithmetic(&cash, &fee_fiat, '+')?,
            }
        } else if direction == "outbound" && kind == "sell" {
            // The proceeds after the fee. Strike credits them (its fiat
            // amount and fee add up to the bitcoin at its price); a column
            // the price shows to be the proceeds before the fee pays it here.
            let more = arithmetic(&cash, &fee_fiat, '+')?;
            match worth {
                Some(w) if reads_other(w, &cash, &more, &reference)? => {
                    nonnegative(arithmetic(&cash, &fee_fiat, '-')?)?
                }
                _ => cash,
            }
        } else {
            cash
        })
    } else if let Some(rate) = &rate {
        Some(arithmetic(&principal, rate, '*')?)
    } else if kind == "buy" {
        cost_basis.map(abs).transpose()?
    } else {
        None
    };
    if rate.is_none() {
        if let Some(value) = value.as_ref() {
            if positive(&principal)? {
                rate = Some(arithmetic(value, &principal, '/')?)
            }
        }
    }
    let priced = rate.is_some() || value.is_some();
    let summary = [Some(tag), description, note]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" - ");
    let mut raw = c.json();
    raw["_strike_lightning"] = json!(lightning);
    if let Some(execution) = &priced_by {
        raw["_strike_execution"] = execution.json();
    }
    let occurred = date(p.get(&["Date & Time (UTC)"]));
    let mut row = csv::Row {
        headers: vec![],
        rest: None,
        original: None,
        data: json!({"txid":external,"occurred_at":occurred,"direction":direction,"asset":"BTC","amount":repr(&amount),"fee":repr(&fee),"fiat_rate":rate.as_ref().map(repr),"fiat_value":value.as_ref().map(repr),"fiat_currency":fiat,"pricing_source_kind":priced.then_some("exchange_execution"),"pricing_provider":priced.then_some("Strike"),"pricing_pair":fiat.as_ref().filter(|_|priced).map(|f|format!("BTC-{f}")),"pricing_timestamp":if priced{occurred}else{None},"pricing_method":priced.then_some("strike_csv"),"pricing_external_ref":priced.then_some(reference),"pricing_quality":priced.then_some("exact"),"kind":kind,"description":summary,"counterparty":"Strike","payment_hash":payment_hash,"payment_hash_source":payment_hash.as_ref().map(|_|"importer"),"raw_json":config::stored_json(&raw)}),
    };
    if includes_fee {
        row.data["amount_includes_fee"] = json!("true");
        row.data[super::FEE_INCLUSIVE_REPAIR] = json!(true);
    }
    // An earlier build stored an executed order's reservation as the sale,
    // at its initiation and as kind `sale`; this row moves it to the
    // execution.
    if priced_by.is_some() {
        row.data[super::REDATE_REPAIR] = json!(true);
    }
    if let Some(address) = address {
        markers::hand(&mut row.data, markers::ADDRESS, address);
    }
    if let Some(rail) = rail {
        markers::hand(&mut row.data, markers::RAIL, rail);
    }
    Ok(Some(row))
}

pub(in crate::file_import) const CSV_LAYOUTS: crate::file_import::signatures::Layouts = &[&[
    "reference",
    "date & time (utc)",
    "transaction type",
    "amount btc",
]];
