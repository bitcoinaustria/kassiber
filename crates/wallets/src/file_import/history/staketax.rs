use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "StakeTax",
    &[&[
        "timestamp",
        "tx_type",
        "received_amount",
        "received_currency",
        "sent_amount",
        "sent_currency",
        "fee",
        "fee_currency",
        "wallet_address",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let mut label = r.key("tx_type");
    let pair = paired::Pair::read(
        r,
        (
            "timestamp",
            ["received_amount", "received_currency"],
            ["sent_amount", "sent_currency"],
            ["fee", "fee_currency"],
            "txid",
        ),
    )?;
    if label == "transfer" {
        label = if pair.incoming.is_some() {
            "deposit"
        } else {
            "withdrawal"
        }
        .into();
    }
    pair.event(&label, &account_key(r.get("wallet_address"))?)
}
