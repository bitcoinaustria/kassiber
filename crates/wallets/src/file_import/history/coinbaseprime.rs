use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Coinbase Prime",
    &[&[
        "activity id",
        "final status",
        "activity type",
        "transaction value",
        "transaction currency",
        "last updated time",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    r.check("final status", &["completed"])?;
    let title = r.key("activity title");
    let expense = title
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| matches!(word, "payment" | "adjustment"));
    let kind = match r.key("activity type").as_str() {
        "deposit" if title.contains("refund") => return Err(KIND),
        "deposit" if title.contains("reward") => "staking",
        "withdrawal" if expense => "spend",
        "reward" => "income",
        k => movements::transfer(k),
    };
    let at = r.get("last updated time");
    movements::event(
        kind,
        at,
        r.get("transaction value"),
        r.get("transaction currency"),
        None,
        r.get("activity id"),
    )
}
