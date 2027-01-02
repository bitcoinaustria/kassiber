use super::*;

pub(super) const PROVIDER: Provider = Provider {
    check: Some(check),
    ..Provider::new(
        "Kinesis",
        &[&[
            "datetime",
            "transactions_id",
            "transaction_type",
            "currency_pair",
            "amount",
            "amount_currency",
            "total",
            "trade_price_currency",
            "fee",
            "fee_currency",
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    let event = trades::trade(
        &r.key("transaction_type"),
        r.get("datetime"),
        leg(
            &trades::ungroup(unsigned(r.get("amount"))?)?,
            r.get("amount_currency"),
        )?,
        leg(
            &trades::ungroup(unsigned(r.get("total"))?)?,
            r.get("trade_price_currency"),
        )?,
        fee(&trades::ungroup(r.get("fee"))?, r.get("fee_currency"))?,
    )?;
    Ok(event.reference(r.get("transactions_id")))
}

fn check(r: &Input<'_>, event: &Event) -> Checked<()> {
    use validation::*;
    if event.kind != "trade" {
        return Ok(());
    }
    let side = r.key("transaction_type");
    let (base, quote) = oriented(event, &side)?;
    if r.get("currency_pair") != format!("{}/{}", base.asset, quote.asset) {
        return Err(AMOUNT);
    }
    let price = "trade_price";
    if r.has(price) {
        execution(base, quote, &trades::ungroup(r.get(price))?)?;
    }
    Ok(())
}
