use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "BloFin",
    &[&["asset", "amount", "chain_name", "txid", "time", "state"]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    if r.has("address") {
        return Err(KIND);
    }
    r.check("state", &["success", "completed"])?;
    let kind = "deposit";
    let at = r.get("time");
    movements::event(
        kind,
        at,
        r.get("amount"),
        r.get("asset"),
        None,
        r.get("txid"),
    )
}
