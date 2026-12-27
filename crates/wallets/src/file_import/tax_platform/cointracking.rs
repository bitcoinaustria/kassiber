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

/// CoinTracking's transaction export names all three currency columns
/// "Cur.". Each follows the amount it belongs to, and gets the name its
/// import template and the reader use.
pub(in crate::file_import) fn normalize_header(header: &mut [String]) -> bool {
    let is = |cell: &String, name: &str| river::column(cell) == name;
    let columns = ["buy", "sell", "fee"].map(|name| {
        let at = header.iter().position(|cell| is(cell, name))?;
        (header.get(at + 1))
            .is_some_and(|cell| is(cell, "cur."))
            .then_some(at)
    });
    let currencies = header.iter().filter(|cell| is(cell, "cur.")).count();
    let [Some(buy), Some(sell), Some(fee)] = columns else {
        return false;
    };
    if currencies != 3 || !header.iter().any(|cell| is(cell, "type")) {
        return false;
    }
    for (at, amount, currency) in [
        (buy, "Buy Amount", "Buy Currency"),
        (sell, "Sell Amount", "Sell Currency"),
        (fee, "Fee", "Fee Currency"),
    ] {
        header[at] = amount.into();
        header[at + 1] = currency.into();
    }
    if let Some(group) = header.iter_mut().find(|cell| is(cell, "group")) {
        *group = "Trade-Group".into();
    }
    true
}
