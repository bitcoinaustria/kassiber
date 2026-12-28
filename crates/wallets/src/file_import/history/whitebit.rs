use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "WhiteBIT",
    &[&[
        "id",
        "currency",
        "address",
        "hash",
        "amount",
        "fee",
        "status",
        "created at",
        "updated at",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    r.check("status", &["success"])?;
    let charge = cost(r.get("fee"), r.get("currency"))?;
    let kind = "deposit";
    let raw = r.get("updated at");
    let at = match raw.split_once("UTC") {
        Some((day, clock)) if !clock.trim().is_empty() => {
            format!("{}T{}Z", day.trim_end(), clock.trim_start())
        }
        _ => raw.to_owned(),
    };
    movements::event(
        kind,
        &at,
        r.get("amount"),
        r.get("currency"),
        charge,
        r.get("id"),
    )
}
