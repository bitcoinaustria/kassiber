//! Shared raw-row markers the exchange-transfer links read
//! (docs/reference/imports.md#transfer-markers). An importer states what its
//! export says; it never decides a link, ownership or a tax fact.
use super::*;
use std::str::FromStr;

/// The Bitcoin address a platform names for a BTC withdrawal, as given.
pub(super) const ADDRESS: &str = "_kassiber_address";
/// The rail of an off-chain movement (`lightning`, `internal`, ...).
pub(super) const RAIL: &str = "normalized_network";

/// Whether `text` is a Bitcoin address of any network (the book's network
/// is checked when the rows are stored, [`scope_addresses`]).
pub(super) fn bitcoin_address(text: &str) -> bool {
    bitcoin::Address::from_str(kassiber_pytext::strip(text)).is_ok()
}

/// Whether `text` names a Lightning destination: a BOLT11 invoice, a
/// `lightning:` URI, an LNURL or a Lightning address (`name@domain.tld`).
pub(super) fn lightning_destination(text: &str) -> bool {
    let text = kassiber_pytext::lower(kassiber_pytext::strip(text));
    if [
        "lightning:",
        "lnurl",
        "lnbc",
        "lntb",
        "lntbs",
        "lnbcrt",
        "lnsb",
    ]
    .iter()
    .any(|prefix| text.starts_with(prefix))
    {
        return true;
    }
    match text.split_once('@') {
        Some((name, domain)) => {
            !name.is_empty()
                && !name.contains(char::is_whitespace)
                && domain.contains('.')
                && !domain.contains(['@', ' '])
                && !domain.starts_with('.')
                && !domain.ends_with('.')
        }
        None => false,
    }
}

/// Whether the time a row's `occurred_at` was read from (it parsed) is a
/// date without a clock: ISO `2025-01-15`, `20250115` or a week date. Any
/// spelling with an hour is longer than ten characters (`20250115T12`).
fn day_only(row: &Json) -> bool {
    ["occurred_at", "timestamp", "date"]
        .iter()
        .map(|key| text(row, key))
        .find(|v| !v.is_empty())
        .is_some_and(|v| kassiber_pytext::strip(&v).chars().count() <= 10)
}

/// Wallet kinds whose rows the exchange-transfer links read: custody's
/// custodial platforms and brokers
/// (`kassiber_custody::interpretation::amount_time::PLATFORM_KINDS`). Rows
/// of other wallets get no markers; the links never read them.
const PLATFORM_KINDS: [&str; 14] = [
    "21bitcoin",
    "binance",
    "bitcoinde",
    "bitfinex",
    "bitpanda",
    "bitstamp",
    "bitvavo",
    "bullbitcoin",
    "coinbase",
    "coinfinity",
    "kraken",
    "pocketbitcoin",
    "river",
    "strike",
];

/// The markers of a file import's rows into `wallet`: [`stamp`], then
/// [`scope_addresses`], for a wallet of a platform kind only.
pub(super) fn apply(
    conn: &Connection,
    profile: &str,
    wallet: &str,
    rows: &[csv::Row],
    records: &mut [Record],
) -> Result<(), AppError> {
    let kind: String = conn
        .query_row("SELECT kind FROM wallets WHERE id=?", [wallet], |r| {
            r.get(0)
        })
        .map_err(database_error)?;
    if !PLATFORM_KINDS.contains(&kind.as_str()) {
        return Ok(());
    }
    stamp(rows, records)?;
    scope_addresses(conn, profile, records)
}

/// The row-data key under which an importer hands its markers to
/// [`stamp`]; it is not stored itself.
pub(super) const ROW_KEY: &str = "_kassiber_markers";

/// An importer's markers for a row, set under [`ROW_KEY`].
pub(super) fn hand(data: &mut Json, key: &str, value: &str) {
    if !data[ROW_KEY].is_object() {
        data[ROW_KEY] = json!({});
    }
    data[ROW_KEY][key] = json!(value);
}

/// Adds the markers to each stored row's raw object: those its importer
/// handed over ([`ROW_KEY`]) and [`TIME_PRECISION`] `"day"` for a source
/// date without a clock (it books at midnight UTC of that day, and the
/// exchange-transfer links read the day as a whole). A key the raw object
/// already has is kept. Runs after normalization, so the normalized rows
/// stay as the reference produced them.
fn stamp(rows: &[csv::Row], records: &mut [Record]) -> Result<(), AppError> {
    for (row, record) in rows.iter().zip(records.iter_mut()) {
        let mut marks: Vec<(String, String)> = row.data[ROW_KEY]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
            .collect();
        if day_only(&row.data) {
            marks.push((TIME_PRECISION.into(), "day".into()));
        }
        if marks.is_empty() {
            continue;
        }
        let raw_json = string(&record.fields, "raw_json");
        let Ok(Py::Dict(mut items)) = kassiber_pytext::loads(&raw_json) else {
            continue;
        };
        let before = items.len();
        for (key, value) in marks {
            let key = kassiber_pyjson::Key::from(key.as_str());
            if !items.iter().any(|(k, _)| *k == key) {
                items.push((key, Py::Str(value.as_str().into())));
            }
        }
        if items.len() != before {
            let dumped = generic_json::dump(&Py::Dict(items))?;
            record.fields.insert("raw_json".into(), Sql::Text(dumped));
        }
    }
    Ok(())
}

/// The network an address must belong to: the book's bound environment,
/// mainnet when the book has none.
fn book_network(conn: &Connection, profile: &str) -> Result<bitcoin::Network, AppError> {
    let environment: Option<String> = conn
        .query_row(
            "SELECT environment FROM book_network_bindings WHERE profile_id=?",
            [profile],
            |r| r.get(0),
        )
        .optional()
        .map_err(database_error)?;
    Ok(match environment.as_deref() {
        Some("test") => bitcoin::Network::Testnet,
        Some("signet") => bitcoin::Network::Signet,
        Some("regtest") => bitcoin::Network::Regtest,
        _ => bitcoin::Network::Bitcoin,
    })
}

/// Drops an importer's [`ADDRESS`] that is not an address of the book's
/// network: the links compare it with the scripts of owned outputs, and an
/// address of another network says nothing about them.
fn scope_addresses(
    conn: &Connection,
    profile: &str,
    records: &mut [Record],
) -> Result<(), AppError> {
    let mut network = None;
    for record in records {
        let raw_json = string(&record.fields, "raw_json");
        if !raw_json.contains(ADDRESS) {
            continue;
        }
        let Ok(Py::Dict(mut items)) = kassiber_pytext::loads(&raw_json) else {
            continue;
        };
        let Some(at) = items
            .iter()
            .position(|(key, _)| *key == kassiber_pyjson::Key::from(ADDRESS))
        else {
            continue;
        };
        let network = match network {
            Some(network) => network,
            None => *network.insert(book_network(conn, profile)?),
        };
        let valid = match &items[at].1 {
            Py::Str(text) => text.as_str().is_some_and(|text| {
                bitcoin::Address::from_str(kassiber_pytext::strip(text))
                    .is_ok_and(|address| address.is_valid_for_network(network))
            }),
            _ => false,
        };
        if !valid {
            items.remove(at);
            let dumped = generic_json::dump(&Py::Dict(items))?;
            record.fields.insert("raw_json".into(), Sql::Text(dumped));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lightning_destinations_are_not_addresses() {
        for text in [
            "lnbc10u1pjexample",
            "LIGHTNING:lnbc1",
            "lnurl1dp68gurn8ghj7",
            "alice@strike.me",
        ] {
            assert!(lightning_destination(text), "{text}");
            assert!(!bitcoin_address(text), "{text}");
        }
        for text in [
            "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq",
            "alice",
            "$alice",
            "@alice",
            "alice@localhost",
            "",
        ] {
            assert!(!lightning_destination(text), "{text}");
        }
        assert!(bitcoin_address(
            " bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq "
        ));
        assert!(!bitcoin_address(
            "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdx"
        ));
    }
}
