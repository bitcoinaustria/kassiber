use super::*;

pub(super) const PROVIDER: Provider = Provider {
    owns_status: |_| true,
    ..Provider::new(
        "Bittylicious",
        &[&[
            "reference",
            "direction",
            "status",
            "coin",
            "coinamount",
            "fiatcurrency",
            "fiatcurrencyamount",
            "endedtime",
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    r.check("status", &["received"])?;
    unsigned(r.get("coinamount"))?;
    unsigned(r.get("fiatcurrencyamount"))?;
    trades::trade(
        &r.key("direction"),
        r.get("endedtime"),
        r.leg("coinamount", "coin")?,
        r.leg("fiatcurrencyamount", "fiatcurrency")?,
        None,
    )
    .map(|e| e.reference(r.get("reference")))
}
