use super::*;

pub(super) const PROVIDER: Provider = Provider {
    sender_pays: true,
    ..Provider::new(
        "Coinomi",
        &[&[
            "time(iso8601-utc)",
            "transactionid",
            "symbol",
            "value",
            "fees",
            "internaltransfer",
            "accountname",
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    r.check("internaltransfer", &["false", "0", "no"])?;
    let charge = cost(r.get("fees"), r.get("symbol"))?;
    let kind = movements::signed(r.get("value"));
    let at = r.get("time(iso8601-utc)");
    let event = if kind == "withdrawal" {
        Event::new(
            kind,
            at,
            None,
            principal(leg(r.get("value"), r.get("symbol"))?, &charge)?,
            charge,
        )?
        .reference(r.get("transactionid"))
    } else {
        movements::event(
            kind,
            at,
            r.get("value"),
            r.get("symbol"),
            charge,
            r.get("transactionid"),
        )?
    };
    Ok(event.venue(&account_key(r.get("accountname"))?))
}
