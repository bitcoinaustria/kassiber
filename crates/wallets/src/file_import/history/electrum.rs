use super::*;

pub(super) const PROVIDER: Provider = Provider {
    prepare: Some(prepare),
    ..Provider::new(
        "Electrum",
        &[&[
            "transaction_hash",
            "label",
            "confirmations",
            "value",
            "fiat_value",
            "fee",
            "fiat_fee",
            "timestamp",
        ]],
        decode,
    )
};

fn prepare(name: &str, table: &mut [Vec<String>]) -> Checked<()> {
    context::asset(
        table,
        name.rsplit_once('_').ok_or("asset")?.1,
        &["BTC", "LTC", "BCH"],
    )
}

fn decode(r: &Input<'_>) -> Checked<Event> {
    let context = r.get(context::CONTEXT);
    let (at, kind, amount, charge, id) = {
        if r.get("confirmations").parse::<u64>().unwrap_or(0) == 0 {
            return Err(STATUS);
        }
        let raw = r.get("value");
        let debit = raw.starts_with('-');
        let fee = if debit {
            cost(r.get("fee"), context)?
        } else {
            None
        };
        let amount = leg(raw, context)?;
        (
            r.local_time(r.get("timestamp"))?,
            if debit { "withdrawal" } else { "deposit" },
            if debit {
                principal(amount, &fee)?
            } else {
                amount
            },
            fee,
            "transaction_hash",
        )
    };
    legacy::movement(&at, kind == "deposit", amount, charge).map(|event| event.reference(r.get(id)))
}
