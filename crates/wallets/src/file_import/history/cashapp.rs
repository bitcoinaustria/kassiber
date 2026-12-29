use super::*;

pub(super) const PROVIDER: Provider = Provider {
    check: Some(check),
    ..Provider::new(
        "Cash App",
        &[&[
            "date",
            "transaction id",
            "transaction type",
            "currency",
            "amount",
            "fee",
            "net amount",
            "asset type",
            "asset amount",
            "status",
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    let at = r.get("date");
    let unit = r.get("currency");
    r.check("status", &["complete", "completed", "successful"])?;
    r.check("asset type", &["btc"])?;
    r.check("currency", &["usd"])?;
    let stamp = if let Some(date) = at.strip_suffix(" EST") {
        format!("{date}-05:00")
    } else if let Some(date) = at.strip_suffix(" EDT") {
        format!("{date}-04:00")
    } else {
        at.to_owned()
    };
    let event = match r.key("transaction type").as_str() {
        "bitcoin buy" | "bitcoin sell" => {
            let side = if r.key("transaction type") == "bitcoin buy" {
                unsigned(r.get("asset amount"))?;
                "buy"
            } else {
                "sell"
            };
            let net_amount = trades::money(r.get("net amount"), unit)?;
            let amount = trades::money(r.get("amount"), unit)?;
            let fee = trades::money(unsigned(r.get("fee")).map_err(|_| FEE)?, unit)?;
            let check = river::arithmetic(
                &decimal(amount)?,
                &decimal(fee)?,
                if side == "buy" { '+' } else { '-' },
            )
            .map_err(|_| FEE)?;
            if river::truth(
                &river::arithmetic(&check, &decimal(net_amount)?, '-').map_err(|_| FEE)?,
            ) {
                return Err(FEE);
            }
            trades::trade(
                side,
                &stamp,
                r.leg("asset amount", "asset type")?,
                leg(amount, unit)?,
                cost(fee, unit)?,
            )?
        }
        "bitcoin boost" => {
            statements::movement("income", &stamp, r.get("asset amount"), "BTC", None)?
        }
        _ => return Err(KIND),
    };
    Ok(event.reference(r.get("transaction id")))
}

fn check(r: &Input<'_>, event: &Event) -> Checked<()> {
    use validation::*;
    if event.kind != "trade" {
        return Ok(());
    }
    let (incoming, outgoing) = legs(event)?;
    if r.has("asset price") {
        let price = trades::money(unsigned(r.get("asset price"))?, "USD")?;
        if incoming.asset == "BTC" {
            execution(incoming, outgoing, price)?
        } else {
            execution(outgoing, incoming, price)?
        }
    }
    Ok(())
}
