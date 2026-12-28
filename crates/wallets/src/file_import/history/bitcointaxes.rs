use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "BitcoinTaxes",
    &[&[
        "date",
        "action",
        "symbol",
        "volume",
        "feecurrency",
        "fee",
        "margin",
        "marginid",
        "txhash",
        "ref",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    r.check("margin", &["", "false", "0"])?;
    if !r.get("marginid").is_empty() {
        return Err(KIND);
    }
    let kind = match r.key("action").as_str() {
        "mining" => "mining",
        "income" => "income",
        "donation" => "donation",
        "spend" => "spend",
        "giftin" => "gift / tip",
        "gift" => "gift",
        "lost" => "lost",
        "stolen" => "stolen",
        _ => return Err(KIND),
    };
    let charge = r.fee("fee", "feecurrency")?;
    let at = r.get("date");
    movements::event(
        kind,
        at,
        r.get("volume"),
        r.get("symbol"),
        charge,
        r.get("txhash"),
    )
}
