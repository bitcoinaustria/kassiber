use super::*;

pub(super) const PROVIDER: Provider = Provider {
    check: Some(check),
    ..Provider::new(
        "BlockFi",
        &[
            &[
                "trade id",
                "date",
                "buy quantity",
                "buy currency",
                "sold quantity",
                "sold currency",
                "type",
            ],
            &[
                "cryptocurrency",
                "amount",
                "transaction type",
                "confirmed at",
            ],
        ],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    if r.has("confirmed at") {
        return movement(r);
    }
    let label = r.key("type");
    if !matches!(label.as_str(), "trade" | "buy" | "sell" | "exchange") {
        return Err(KIND);
    }
    let pair = paired::Pair::read(
        r,
        (
            "date",
            ["buy quantity", "buy currency"],
            ["sold quantity", "sold currency"],
            ["", ""],
            "trade id",
        ),
    )?;
    pair.event(&label, "")
}

fn movement(r: &Input<'_>) -> Checked<Event> {
    let action = r.key("transaction type");
    let kind = match action.as_str() {
        "interest payment" => "interest income",
        "bonus payment" | "referral bonus" => "income",
        k => movements::transfer(k),
    };
    let at = r.get("confirmed at");
    movements::event(
        kind,
        at,
        r.get("amount"),
        r.get("cryptocurrency"),
        None,
        r.get(""),
    )
}

fn check(r: &Input<'_>, event: &Event) -> Checked<()> {
    use validation::*;
    if event.kind != "trade" {
        return Ok(());
    }
    let (incoming, outgoing) = legs(event)?;
    if r.has("rate amount") || r.has("rate currency") {
        match r.get("rate currency") {
            unit if unit == outgoing.asset => execution(incoming, outgoing, r.get("rate amount"))?,
            unit if unit == incoming.asset => execution(outgoing, incoming, r.get("rate amount"))?,
            _ => return Err(AMOUNT),
        }
    }
    Ok(())
}
