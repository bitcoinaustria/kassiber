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
/// is checked when the rows are stored, [`apply`]).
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
/// date without a clock: ISO `2025-01-15`, `20250115` (also a JSON
/// integer) or a week date. Any spelling with an hour is longer than ten
/// characters (`20250115T12`).
fn day_only(row: &Json) -> bool {
    ["occurred_at", "timestamp", "date"]
        .iter()
        .filter_map(|key| match row.get(*key)? {
            Json::String(text) => Some(text.clone()),
            Json::Number(number) => Some(number.to_string()),
            _ => None,
        })
        .find(|v| !v.is_empty())
        .is_some_and(|v| kassiber_pytext::strip(&v).chars().count() <= 10)
}

/// Wallet kinds whose rows the exchange-transfer links read: custody's
/// custodial platforms and brokers (`PLATFORM_KINDS` in
/// `crates/custody/src/interpretation/amount_time.rs`, pinned by
/// `tests::platform_kinds_match_custody`). Rows of other wallets get no
/// markers; the links never read them.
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

/// The row-data key under which an importer hands its markers to
/// [`apply`]; it is not stored itself.
pub(super) const ROW_KEY: &str = "_kassiber_markers";
/// A handed movement kind (`deposit`, `withdrawal`) the row takes only if
/// [`MOVEMENT_ADDRESS`] is an address of the book's network; neither is
/// stored.
pub(super) const MOVEMENT: &str = "movement";
pub(super) const MOVEMENT_ADDRESS: &str = "movement_address";

/// An importer's markers for a row, set under [`ROW_KEY`].
pub(super) fn hand(data: &mut Json, key: &str, value: &str) {
    if !data[ROW_KEY].is_object() {
        data[ROW_KEY] = json!({});
    }
    data[ROW_KEY][key] = json!(value);
}

/// The markers of a file import's rows into `wallet`, for a wallet of a
/// platform kind only. Runs under the import's write lock, so the book's
/// network the addresses are checked against cannot change before the rows
/// are stored, and after normalization, so the normalized rows stay as the
/// reference produced them.
///
/// Each row gets the markers its importer handed over ([`ROW_KEY`]): an
/// [`ADDRESS`] only when it is an address of the book's network (mainnet in
/// a book without a network binding), a [`MOVEMENT`] kind only under the
/// same check of its address, and [`TIME_PRECISION`] `"day"` for a source
/// date without a clock (it books at midnight UTC of that day; custody reads
/// the day as a whole once its day-precision rule lands, until then as that
/// instant). A key the raw object already has is kept, and an [`ADDRESS`]
/// already in the raw object (Bitcoin.de) passes the same network check.
pub(super) fn apply(
    lock: &kassiber_store::WriteLock<'_>,
    profile: &str,
    wallet: &str,
    rows: &[csv::Row],
    records: &mut [Record],
) -> Result<(), AppError> {
    let conn: &Connection = lock;
    let kind: String = conn
        .query_row("SELECT kind FROM wallets WHERE id=?", [wallet], |r| {
            r.get(0)
        })
        .map_err(database_error)?;
    if !PLATFORM_KINDS.contains(&kind.as_str()) {
        return Ok(());
    }
    let network = book_network(lock, profile)?;
    let on_network = |text: &str| {
        bitcoin::Address::from_str(kassiber_pytext::strip(text))
            .is_ok_and(|address| address.is_valid_for_network(network))
    };
    for (index, (row, record)) in rows.iter().zip(records.iter_mut()).enumerate() {
        let handed = |key: &str| row.data[ROW_KEY][key].as_str().map(str::to_owned);
        let mut marks: Vec<(&str, String)> = Vec::new();
        if let Some(address) = handed(ADDRESS).filter(|a| on_network(a)) {
            marks.push((ADDRESS, address));
        }
        if let Some(rail) = handed(RAIL) {
            marks.push((RAIL, rail));
        }
        if handed(TIME_PRECISION).is_some() || day_only(&row.data) {
            marks.push((TIME_PRECISION, "day".into()));
        }
        if let (Some(movement), Some(address)) = (handed(MOVEMENT), handed(MOVEMENT_ADDRESS)) {
            if on_network(&address) {
                record.fields.insert("kind".into(), Sql::Text(movement));
            }
        }
        let raw_json = string(&record.fields, "raw_json");
        let Ok(Py::Dict(mut items)) = kassiber_pytext::loads(&raw_json) else {
            // A raw value that is not an object cannot carry the day: the
            // links would read the midnight instant as exact.
            if marks.iter().any(|(key, _)| *key == TIME_PRECISION) {
                return Err(AppError::new(
                    "validation",
                    format!(
                        "Row {} has a date without a time and a raw_json that is not an object",
                        index + 1
                    ),
                )
                .with_hint("Give the row a time of day, or a raw_json object (or none)."));
            }
            continue;
        };
        let before = items.clone();
        let address = kassiber_pyjson::Key::from(ADDRESS);
        // An address the raw object already names (Bitcoin.de) passes the
        // same network check.
        items.retain(|(key, value)| {
            *key != address
                || matches!(value, Py::Str(text) if text.as_str().is_some_and(on_network))
        });
        for (key, value) in marks {
            let key = kassiber_pyjson::Key::from(key);
            if !items.iter().any(|(k, _)| *k == key) {
                items.push((key, Py::Str(value.as_str().into())));
            }
        }
        if items != before {
            let dumped = generic_json::dump(&Py::Dict(items))?;
            record.fields.insert("raw_json".into(), Sql::Text(dumped));
        }
    }
    Ok(())
}

/// The network an address must belong to: the book's bound environment,
/// mainnet when the book has none. Read under the write lock.
fn book_network(
    lock: &kassiber_store::WriteLock<'_>,
    profile: &str,
) -> Result<bitcoin::Network, AppError> {
    let environment: Option<String> = lock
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The marker admission follows custody's amount-and-time platform list.
    #[test]
    fn platform_kinds_match_custody() {
        let source = include_str!("../../../custody/src/interpretation/amount_time.rs");
        let start = source
            .find("const PLATFORM_KINDS")
            .expect("custody's PLATFORM_KINDS");
        let body = &source[start..];
        let list = &body[body.find("= [").unwrap() + 3..body.find("];").unwrap()];
        let custody: Vec<&str> = list
            .split(',')
            .map(|item| item.trim().trim_matches('"'))
            .filter(|item| !item.is_empty())
            .collect();
        assert_eq!(custody, PLATFORM_KINDS);
    }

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
