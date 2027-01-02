use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Gate.io",
    &[&[
        "no",
        "time",
        "action_desc",
        "action_data",
        "type",
        "change_amount",
        "amount",
        "total",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let kind = match r.key("action_desc").as_str() {
        "deposit" | "deposits" => "deposit",
        "withdrawals" | "withdraw" => "withdrawal",
        "airdrop" | "airdrop bonus" => "airdrop",
        "hodl interest" | "interest income" => "interest",
        _ => return Err(KIND),
    };
    let event = statements::movement(
        kind,
        r.get("time"),
        r.get("change_amount"),
        r.get("type"),
        None,
    )?;
    Ok(event.reference(r.get("no")))
}
