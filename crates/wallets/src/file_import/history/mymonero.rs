use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "MyMonero",
    &[&["date", "amount", "status", "tx id", "payment_id"]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    r.check("status", &["confirmed"])?;
    let kind = movements::signed(r.get("amount"));
    let at = r.get("date");
    movements::event(kind, at, r.get("amount"), "XMR", None, r.get("tx id"))
}
