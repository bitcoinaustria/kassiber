use super::*;

pub(super) const PROVIDER: Provider = Provider {
    prepare: Some(prepare),
    ..Provider::new(
        "Trezor",
        &[&[
            "date", "time", "tx id", "address", "tx type", "value", "tx total", "balance",
        ]],
        decode,
    )
};

fn prepare(name: &str, table: &mut [Vec<String>]) -> Checked<()> {
    context::asset(
        table,
        name.rsplit_once('_').ok_or("asset")?.1,
        &["BTC", "LTC", "BCH", "DASH", "DOGE", "ZEC", "ETH"],
    )
}

fn decode(r: &Input<'_>) -> Checked<Event> {
    let context = r.get(context::CONTEXT);
    let inbound = match r.key("tx type").as_str() {
        "in" => true,
        "out" => false,
        _ => return Err(KIND),
    };
    let PriceNumber::Finite(signed) = decimal(r.get("tx total"))? else {
        return Err(AMOUNT);
    };
    if signed.is_zero() || signed.is_positive() != inbound {
        return Err(AMOUNT);
    }
    let total = PriceNumber::Finite(signed.copy_abs());
    let raw = unsigned(r.get("value"))?;
    let PriceNumber::Finite(delta) =
        river::arithmetic(&total, &decimal(raw)?, '-').map_err(|_| FEE)?
    else {
        return Err(FEE);
    };
    if delta.is_negative() || inbound && !delta.is_zero() {
        return Err(FEE);
    }
    let charge = fee(&delta.to_fixed_string().map_err(|_| FEE)?, context)?;
    let stamp = format!("{} {}", r.get("date"), r.get("time"));
    legacy::movement(&r.local_time(&stamp)?, inbound, leg(raw, context)?, charge)
        .map(|event| event.reference(r.get("tx id")))
}
