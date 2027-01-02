use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Uphold",
    &[&[
        "date",
        "id",
        "type",
        "status",
        "destination amount",
        "destination currency",
        "origin amount",
        "origin currency",
        "fee amount",
        "fee currency",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let mut label = r.key("type");
    r.check("status", &["completed"])?;
    match label.as_str() {
        "in" | "deposit" => label = "deposit".into(),
        "out" | "withdrawal" => label = "withdrawal".into(),
        "transfer" if r.get("origin currency") != r.get("destination currency") => {
            label = "trade".into()
        }
        _ => return Err(KIND),
    }
    let pair = paired::Pair::read(
        r,
        (
            "date",
            ["destination amount", "destination currency"],
            ["origin amount", "origin currency"],
            ["fee amount", "fee currency"],
            "id",
        ),
    )?;
    if let ("deposit" | "withdrawal", Some(a), Some(b)) =
        (label.as_str(), &pair.incoming, &pair.outgoing)
    {
        if a.asset != b.asset || pair.charge.is_some() {
            return Err(AMOUNT);
        }
        validation::equal(&decimal(&a.qty)?, &decimal(&b.qty)?)?;
        return legacy::movement(pair.at, label == "deposit", pair.incoming, None)
            .map(|e| e.reference(pair.id));
    }
    pair.event(&label, "")
}
