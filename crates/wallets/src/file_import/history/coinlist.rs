use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "CoinList",
    &[&["date", "description", "asset", "amount", "balance"]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let kind = match r.key("description").as_str() {
        "staking" => "staking",
        k => movements::transfer(k),
    };
    let at = r.get("date");
    movements::event(kind, at, r.get("amount"), r.get("asset"), None, r.get(""))
}
