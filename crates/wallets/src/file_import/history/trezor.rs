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
    let (at, kind, amount, charge, id) = {
        let kind = match r.key("tx type").as_str() {
            "in" => "deposit",
            "out" => "withdrawal",
            _ => return Err(KIND),
        };
        let total = river::abs(decimal(r.get("tx total"))?).map_err(|_| AMOUNT)?;
        let raw = unsigned(r.get("value"))?;
        let PriceNumber::Finite(delta) =
            river::arithmetic(&total, &decimal(raw)?, '-').map_err(|_| FEE)?
        else {
            return Err(FEE);
        };
        if delta.is_negative() || kind == "deposit" && !delta.is_zero() {
            return Err(FEE);
        }
        let fee = fee(&delta.to_fixed_string().map_err(|_| FEE)?, context)?;
        let stamp = format!("{} {}", r.get("date"), r.get("time"));
        (
            r.local_time(&stamp)?,
            kind,
            leg(raw, context)?,
            fee,
            "tx id",
        )
    };
    legacy::movement(&at, kind == "deposit", amount, charge).map(|event| event.reference(r.get(id)))
}
