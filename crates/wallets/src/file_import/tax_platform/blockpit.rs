use super::*;
const BLOCKPIT_REQUIRED: &[&str] = &[
    "Date (UTC)",
    "Integration Name",
    "Label",
    "Outgoing Asset",
    "Outgoing Amount",
    "Incoming Asset",
    "Incoming Amount",
];
pub(super) const BLOCKPIT: Platform = Platform {
    name: "Blockpit",
    normalize_type,
    required: BLOCKPIT_REQUIRED,
    incoming_asset: &["Incoming Asset"],
    incoming_amount: &["Incoming Amount"],
    outgoing_asset: &["Outgoing Asset"],
    outgoing_amount: &["Outgoing Amount"],
    fee_asset: &["Fee Asset", "Fee Asset (optional)"],
    fee_amount: &["Fee Amount", "Fee Amount (optional)"],
    date: &["Date (UTC)", "Date"],
    kind: &["Label"],
    counterparty: &["Integration Name"],
    txid: &["Trx. ID", "Trx. ID (optional)", "Transaction ID"],
    note: [
        &["Comments", "Comment", "Comment (optional)"],
        &["Source Name"],
    ],
};

pub(in crate::file_import) const CSV_LAYOUTS: crate::file_import::signatures::Layouts = &[&[
    "date (utc)",
    "integration name",
    "label",
    "outgoing asset",
    "outgoing amount",
    "incoming asset",
    "incoming amount",
]];

fn normalize_type(key: String) -> String {
    match key.as_str() {
        "trade" | "transfer" => key.as_str(),
        "unlabeled deposit"
        | "unlabeled incoming"
        | "unlabeled (in)"
        | "unlabeled incoming (deposit)"
        | "fehlendes label (ein)"
        | "deposit" => "deposit",
        "non-taxable (in)" | "steuerfrei (ein)" | "gift (incoming)" | "gift (in)"
        | "geschenk (ein)" => "gift / tip",
        "airdrop" => "airdrop",
        "bounty"
        | "cashback"
        | "income"
        | "other income"
        | "sonstiger ertrag"
        | "masternode"
        | "security token income"
        | "security-token-ertrag" => "income",
        "staking" => "staking",
        "interest" | "zinsen" => "interest income",
        "hard fork" | "hardfork" => "fork",
        "mining" => "mining",
        "unlabeled withdrawal"
        | "unlabeled outgoing"
        | "unlabeled (out)"
        | "unlabeled outgoing (withdrawal)"
        | "fehlendes label (aus)"
        | "withdrawal" => "withdrawal",
        "non-taxable (out)" | "steuerfrei (aus)" | "gift (outgoing)" | "gift (out)"
        | "geschenk (aus)" => "gift",
        "payment" | "zahlung" | "fee" | "gebühr" => "spend",
        "lost" | "verloren" => "lost",
        _ => "unsupported",
    }
    .to_owned()
}
