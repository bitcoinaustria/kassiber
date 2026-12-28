use super::*;

pub(super) const PROVIDER: Provider = Provider {
    prepare: Some(prepare),
    owns_status: |_| true,
    ..Provider::new(
        "ChangeTip",
        &[&[
            "on",
            "from",
            "to",
            "when",
            "amount in satoshi",
            "mbtc",
            "status",
            "message",
        ]],
        decode,
    )
};

fn prepare(name: &str, table: &mut [Vec<String>]) -> Checked<()> {
    let key = name
        .strip_prefix("changetip_user=")
        .filter(|name| !name.trim().is_empty())
        .ok_or("columns")?;
    context::account(table, key)
}

fn decode(r: &Input<'_>) -> Checked<Event> {
    let context = r.get(context::CONTEXT);
    let (at, kind, amount, charge, id) = {
        r.check("status", &["delivered"])?;
        let sats = r
            .get("amount in satoshi")
            .parse::<u64>()
            .map_err(|_| AMOUNT)?;
        let amount = format!("{}.{:08}", sats / 100_000_000, sats % 100_000_000);
        if !r.get("mbtc").is_empty() {
            let check = river::arithmetic(&decimal(&amount)?, &decimal("1000")?, '*')
                .map_err(|_| AMOUNT)?;
            if river::truth(
                &river::arithmetic(&check, &decimal(r.get("mbtc"))?, '-').map_err(|_| AMOUNT)?,
            ) {
                return Err(AMOUNT);
            }
        }
        let kind = context::direction(context)?;
        (date(r.get("when"))?, kind, leg(&amount, "BTC")?, None, "")
    };
    legacy::movement(&at, kind == "deposit", amount, charge).map(|event| event.reference(r.get(id)))
}
