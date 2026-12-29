use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Gemini",
    &[&[
        "date",
        "time (utc)",
        "type",
        "symbol",
        "specification",
        "liquidity indicator",
        "trade id",
        "tx hash",
    ]],
    decode,
);

/// An unindexed credit may be any one of the outputs of the same transaction.
/// Keep the whole file in review if its credits mix both forms for one hash.
pub(super) fn mixed_outputs<'a>(input: &Input<'a>, seen: &mut BTreeMap<&'a str, bool>) -> bool {
    let hash = input.get("tx hash");
    if hash.is_empty() || input.key("type") != "credit" {
        return false;
    }
    let indexed = !input.get("deposit tx output").is_empty();
    seen.insert(hash, indexed)
        .is_some_and(|prior| prior != indexed)
}

// Only an explicit unit in a dynamic column can identify a Gemini leg.
// Concatenated market symbols alone are ambiguous.
fn decode(r: &Input<'_>) -> Checked<Event> {
    let mut incoming = None;
    let mut outgoing = None;
    let mut charge = None;
    for (column, &raw) in &r.cells {
        if raw.is_empty() {
            continue;
        }
        if let Some((a, b)) = column.split_once(" amount ") {
            if a != b {
                return Err(AMOUNT);
            }
            if let Some(item) = leg(raw, a)? {
                let target = if raw.starts_with('-') {
                    &mut outgoing
                } else {
                    &mut incoming
                };
                if target.replace(item).is_some() {
                    return Err(AMOUNT);
                }
            }
        } else if let Some((a, b)) = column
            .strip_prefix("fee (")
            .and_then(|c| c.split_once(") "))
        {
            if a != b {
                return Err(FEE);
            }
            if let Some(item) = leg(raw, a)? {
                if charge.replace(item).is_some() {
                    return Err(FEE);
                }
            }
        }
    }
    let symbol = r.get("symbol").to_ascii_uppercase();
    let code = |leg: &Option<Leg>| leg.as_ref().map(|l| l.asset.clone()).unwrap_or_default();
    let kind = match r.key("type").as_str() {
        "credit" if symbol == code(&incoming) => "deposit",
        "debit" if symbol == code(&outgoing) => "withdrawal",
        "buy" if symbol == code(&incoming) + &code(&outgoing) => "trade",
        "sell" if symbol == code(&outgoing) + &code(&incoming) => "trade",
        _ => return Err(KIND),
    };
    let mut at = r.get("date").to_owned();
    if at.len() == 10 {
        at += &format!(" {}", r.get("time (utc)"));
    }
    let event = Event::new(kind, &at, incoming, outgoing, charge)?;
    let hash = r.get("tx hash");
    let output = r.get("deposit tx output");
    if kind == "deposit" && !hash.is_empty() && !output.is_empty() {
        let index = output
            .parse::<u32>()
            .map_err(|_| "invalid deposit output")?;
        return Ok(event.reference(&format!("{hash}:{index}")));
    }
    Ok(event.reference(if kind == "trade" {
        r.get("trade id")
    } else {
        hash
    }))
}
