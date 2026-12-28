use super::*;
const COINTRACKING_REQUIRED: &[&str] = &[
    "Type",
    "Buy Amount",
    "Buy Currency",
    "Sell Amount",
    "Sell Currency",
    "Date",
];
pub(super) const COINTRACKING: Platform = Platform {
    name: "CoinTracking",
    normalize_type: std::convert::identity,
    required: COINTRACKING_REQUIRED,
    incoming_asset: &["Buy Currency"],
    incoming_amount: &["Buy Amount"],
    outgoing_asset: &["Sell Currency"],
    outgoing_amount: &["Sell Amount"],
    fee_asset: &["Fee Currency", "Fee Cur."],
    fee_amount: &["Fee", "Fee Amount"],
    date: &["Date"],
    kind: &["Type"],
    counterparty: &["Exchange"],
    txid: &["Tx-ID (optional)", "Tx-ID", "Trade ID"],
    note: [&["Trade-Group"], &["Comment"]],
};

pub(in crate::file_import) const CSV_LAYOUTS: crate::file_import::signatures::Layouts = &[&[
    "type",
    "buy amount",
    "buy currency",
    "sell amount",
    "sell currency",
    "date",
]];
