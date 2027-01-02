use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Nault",
    &[&["account", "type", "amount", "hash", "height", "time"]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let ty = r.key("type");
    let kind = movements::transfer(&ty);
    let at = &movements::timestamp(r.get("time"), date)?;
    movements::event(kind, at, r.get("amount"), "XNO", None, r.get("hash"))
}
