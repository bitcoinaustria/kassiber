use super::*;

pub(super) const PROVIDER: Provider = Provider {
    prepare: Some(prepare),
    ..Provider::new(
        "Deribit",
        &[&[
            "id",
            "userseq",
            "date",
            "instrument",
            "type",
            "cash flow",
            "funding",
            "fee charged",
            "change",
            "equity",
        ]],
        decode,
    )
};

fn prepare(name: &str, table: &mut [Vec<String>]) -> Checked<()> {
    let mut pieces = name
        .strip_prefix("transaction_log-")
        .ok_or("asset")?
        .split('-');
    pieces
        .next()
        .filter(|id| !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit()))
        .ok_or("asset")?;
    context::asset(
        table,
        pieces.next().ok_or("asset")?,
        &["BTC", "ETH", "USDC", "USDT"],
    )
}

fn decode(r: &Input<'_>) -> Checked<Event> {
    let context = r.get(context::CONTEXT);
    let (at, kind, amount, charge, id) = {
        let debit = match r.key("type").as_str() {
            "deposit" => false,
            "withdrawal" => true,
            _ => return Err(KIND),
        };
        let raw = r.get("change");
        if debit != raw.starts_with('-') {
            return Err(KIND);
        }
        // Change is already the signed balance delta. Recover the
        // pre-fee flow once for the shared gross-receipt mapper.
        let charge = cost(r.get("fee charged"), context)?;
        let flow = river::arithmetic(
            &decimal(raw)?,
            &decimal(charge.as_ref().map_or("0", |l| l.qty.as_str()))?,
            '+',
        )
        .map_err(|_| FEE)?;
        if river::positive(&flow).map_err(|_| AMOUNT)? == debit
            || !r.get("instrument").is_empty()
            || !r.get("funding").is_empty() && river::truth(&decimal(r.get("funding"))?)
        {
            return Err(AMOUNT);
        }
        // Deposits can leave the derivatives cash-flow column at zero.
        if !r.get("cash flow").is_empty() {
            let reported = decimal(r.get("cash flow"))?;
            if river::truth(&reported)
                && river::truth(&river::arithmetic(&reported, &flow, '-').map_err(|_| AMOUNT)?)
            {
                return Err(AMOUNT);
            }
        }
        (
            date(r.get("date"))?,
            if debit { "withdrawal" } else { "deposit" },
            leg(&river::repr(&flow), context)?,
            charge,
            "id",
        )
    };
    legacy::movement(&at, kind == "deposit", amount, charge).map(|event| event.reference(r.get(id)))
}
