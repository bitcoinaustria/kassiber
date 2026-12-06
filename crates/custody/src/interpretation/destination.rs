//! The Bitcoin address a platform row names for its movement: where a
//! withdrawal paid, or where a deposit came from or was credited. Both
//! automatic exchange rules (exact txid, amount and time) hold a candidate
//! to it: a matched output paying another script is no candidate, so an
//! equal-valued receipt of the owner's never takes over a payment the
//! platform made to someone else's address. A row naming no address is
//! matched as before.
use super::exchange::Output;
use crate::{fields::Fields, graph, python_text::PythonText};
use bitcoin::{address::NetworkUnchecked, Address, Network};
use std::str::FromStr;

/// The importers' shared marker: the address as the platform gave it.
const MARKER: &str = "_kassiber_address";

/// What a platform row says about the address of its movement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Named {
    /// No address the row can be held to.
    Nothing,
    /// The output script of the one address it names on the book's network.
    Script(String),
    /// An address another network's, a marker that is no address, or two
    /// different addresses: no output can agree with it.
    Contradiction,
}

/// Provider columns that name a BTC movement's address when their value is
/// a Bitcoin address (anything else in them, a Lightning invoice or a
/// label, is ignored): `(wallet kind, withdrawal fields, deposit fields)`.
const PROVIDER_FIELDS: [(&str, &[&str], &[&str]); 4] = [
    ("binance", &["address"], &["address"]),
    ("bitvavo", &["address"], &["address"]),
    ("bitcoinde", &["BTC-Adresse"], &["BTC-Adresse"]),
    ("strike", &["Destination"], &[]),
];

/// The book networks an address can belong to, by `event_key.network`.
/// Testnet3, testnet4 and signet share their address prefixes, so a test
/// address is valid for all three; its book network decides.
const NETWORKS: [(&str, Network); 5] = [
    ("main", Network::Bitcoin),
    ("test", Network::Testnet),
    ("testnet4", Network::Testnet4),
    ("signet", Network::Signet),
    ("regtest", Network::Regtest),
];

/// How a replay bundle spells a named address
/// (docs/reference/replay-bundle.md): the networks it is valid for and its
/// output script, pseudonymized like every other script of the bundle, so
/// the veto decides exactly as on the book. Importers never write it.
pub const SCRIPT_REFERENCE: &str = "kassiber-script:";

/// A named value read as an address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    /// The book networks it is valid for (`main`, `test`, `testnet4`,
    /// `signet`, `regtest`).
    pub networks: Vec<&'static str>,
    /// Its output script, lowercase hex.
    pub script: String,
}

/// `value` as an address: stripped, without a `bitcoin:` URI scheme or
/// query, or in the replay bundle's `kassiber-script:` spelling. `None`
/// when it is neither.
pub fn resolve(value: &str) -> Option<Resolved> {
    let value = value.py_strip();
    if let Some(rest) = value.strip_prefix(SCRIPT_REFERENCE) {
        let (networks, script) = rest.split_once(':')?;
        let networks = networks
            .split('+')
            .map(|name| {
                NETWORKS
                    .iter()
                    .find(|(known, _)| *known == name)
                    .map(|(n, _)| *n)
            })
            .collect::<Option<Vec<_>>>()?;
        let hex = !script.is_empty()
            && script.len().is_multiple_of(2)
            && script.bytes().all(|b| b.is_ascii_hexdigit());
        return hex.then(|| Resolved {
            networks,
            script: script.to_ascii_lowercase(),
        });
    }
    let value = match value.get(..8) {
        Some(scheme) if scheme.eq_ignore_ascii_case("bitcoin:") => &value[8..],
        _ => value,
    };
    let value = value.split('?').next().unwrap_or_default();
    let address: Address<NetworkUnchecked> = Address::from_str(value).ok()?;
    let networks: Vec<&'static str> = NETWORKS
        .iter()
        .filter(|(_, network)| address.is_valid_for_network(*network))
        .map(|(name, _)| *name)
        .collect();
    let script = address.assume_checked().script_pubkey().to_hex_string();
    (!networks.is_empty()).then_some(Resolved { networks, script })
}

/// The replay bundle's spelling of a resolved address whose script is
/// `script` (already pseudonymized).
pub fn reference(networks: &[&str], script: &str) -> String {
    format!("{SCRIPT_REFERENCE}{}:{script}", networks.join("+"))
}

/// Whether `value` is a Lightning invoice, LNURL or `lightning:` URI.
pub fn invoice(value: &str) -> bool {
    let value = value.py_strip().py_lower();
    [
        "lnbc",
        "lntb",
        "lnbcrt",
        "lntbs",
        "lnsb",
        "lnurl",
        "lightning:",
    ]
    .iter()
    .any(|prefix| value.starts_with(prefix))
}

/// The address the platform row names, held to the book's `network` (the
/// counterpart's `event_key.network`). The shared marker must be an address
/// of that network; a provider column counts only when it holds a Bitcoin
/// address at all.
pub(super) fn named<R: Fields + ?Sized>(row: &R, network_name: &str, withdrawal: bool) -> Named {
    let raw = graph::transfer_object_ref(row.at("raw_json"));
    // A bound wallet's rows name addresses in the bound platform's columns.
    let kind = super::platforms::effective_kind(row);
    let mut given: Vec<(String, bool)> = Vec::new();
    let marker = raw.field(MARKER);
    if let Some(value) = marker.as_str().filter(|v| !v.py_strip().is_empty()) {
        given.push((value.to_owned(), true));
    } else if !marker.is_null() && !marker.as_str().is_some_and(str::is_empty) {
        return Named::Contradiction;
    }
    for (provider, withdrawals, deposits) in PROVIDER_FIELDS {
        if kind != provider {
            continue;
        }
        for key in if withdrawal { withdrawals } else { deposits } {
            if let Some(value) = raw.field(key).as_str() {
                given.push((value.to_owned(), false));
            }
        }
    }
    // River's importer reads its columns in any case (`destination`).
    if kind == "river" {
        let column = if withdrawal { "destination" } else { "source" };
        for value in super::platforms::river_columns(&raw, column) {
            if let Some(value) = value.as_str() {
                given.push((value.to_owned(), false));
            }
        }
    }
    if kind == "coinbase" {
        let side = if withdrawal { "to" } else { "from" };
        if let Some(value) = raw.field(side)["address"].as_str() {
            given.push((value.to_owned(), false));
        }
    }
    let mut script: Option<String> = None;
    for (value, required) in given {
        let Some(resolved) = resolve(&value) else {
            if required {
                return Named::Contradiction;
            }
            continue;
        };
        if !resolved.networks.contains(&network_name) {
            return Named::Contradiction;
        }
        let found = resolved.script;
        match &script {
            Some(seen) if *seen != found => return Named::Contradiction,
            _ => script = Some(found),
        }
    }
    script.map_or(Named::Nothing, Named::Script)
}

/// Whether the named address is among a withdrawal's matched owned
/// outputs. The outputs already add up to exactly the row, so a further
/// owned output (a payout to two of the wallet's addresses) is still all of
/// the row; a row naming an address none of them pays went elsewhere.
pub(super) fn pays(named: &Named, outputs: &[Output]) -> bool {
    match named {
        Named::Nothing => true,
        Named::Script(script) => outputs.iter().any(|o| o.script == *script),
        Named::Contradiction => false,
    }
}

/// Whether a deposit's send agrees with the named address: one of the
/// outputs it paid the platform, or one of the scripts it spent.
pub(super) fn deposit_agrees(named: &Named, paid: &[Output], spent: &[String]) -> bool {
    match named {
        Named::Nothing => true,
        Named::Script(script) => {
            paid.iter().any(|o| o.script == *script) || spent.iter().any(|s| s == script)
        }
        Named::Contradiction => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    const MAIN: &str = "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq";
    const MAIN_SCRIPT: &str = "0014e8df018c7e326cc253faac7e46cdc51e68542c42";

    fn row(kind: &str, raw: Value) -> Value {
        json!({"wallet_kind": kind, "raw_json": raw.to_string()})
    }

    #[test]
    fn the_marker_and_provider_columns_name_a_script() {
        let script = Named::Script(MAIN_SCRIPT.to_owned());
        let marker = row("kraken", json!({MARKER: MAIN}));
        assert_eq!(named(&marker, "main", true), script);
        let uri = row(
            "kraken",
            json!({MARKER: format!("bitcoin:{MAIN}?amount=1")}),
        );
        assert_eq!(named(&uri, "main", true), script);
        let binance = row("binance", json!({"address": MAIN}));
        assert_eq!(named(&binance, "main", false), script);
        // River's destination counts for a withdrawal, its source for a
        // deposit.
        let river = row("river", json!({"Destination": MAIN}));
        assert_eq!(named(&river, "main", true), script);
        assert_eq!(named(&river, "main", false), Named::Nothing);
        // In any case its importer accepts.
        let river = row("river", json!({"destination": MAIN}));
        assert_eq!(named(&river, "main", true), script);
        let river = row("river", json!({" SOURCE ": MAIN}));
        assert_eq!(named(&river, "main", false), script);
        // A replay bundle's spelling decides alike.
        let resolved = resolve(MAIN).unwrap();
        assert_eq!(resolved.networks, vec!["main"]);
        let bundle = row(
            "kraken",
            json!({MARKER: reference(&resolved.networks, MAIN_SCRIPT)}),
        );
        assert_eq!(named(&bundle, "main", true), script);
        assert_eq!(named(&bundle, "regtest", true), Named::Contradiction);
        let coinbase = row("coinbase", json!({"to": {"address": MAIN}}));
        assert_eq!(named(&coinbase, "main", true), script);
        // Agreeing fields are one address.
        let both = row("binance", json!({"address": MAIN, MARKER: MAIN}));
        assert_eq!(named(&both, "main", true), script);
    }

    /// Test addresses share their prefixes across testnet3, testnet4 and
    /// signet: the address keeps all three, and only the book's network
    /// decides. A mainnet book still refuses it.
    #[test]
    fn a_test_address_stays_ambiguous_between_test_networks() {
        let p2wpkh = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
        let resolved = resolve(p2wpkh).unwrap();
        assert_eq!(resolved.networks, vec!["test", "testnet4", "signet"]);
        let marker = row("kraken", json!({MARKER: p2wpkh}));
        let script = Named::Script(resolved.script.clone());
        for network in ["test", "testnet4", "signet"] {
            assert_eq!(named(&marker, network, true), script, "{network}");
        }
        assert_eq!(named(&marker, "main", true), Named::Contradiction);
    }

    #[test]
    fn anything_else_names_nothing_or_contradicts() {
        // A provider column without an address is ignored.
        for raw in [
            json!({"Destination": "lnbc1500n1pfakeinvoice"}),
            json!({"Destination": "Cold storage"}),
            json!({}),
        ] {
            assert_eq!(
                named(&row("strike", raw.clone()), "main", true),
                Named::Nothing
            );
        }
        // The column of another platform kind is not read.
        let other = row("bitstamp", json!({"address": MAIN}));
        assert_eq!(named(&other, "main", true), Named::Nothing);
        // A marker that is no address, an address of another network, and
        // two different addresses contradict every output.
        let testnet = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
        for (kind, raw, network) in [
            ("kraken", json!({MARKER: "not an address"}), "main"),
            ("kraken", json!({MARKER: 42}), "main"),
            ("kraken", json!({MARKER: MAIN}), "regtest"),
            ("binance", json!({"address": testnet}), "main"),
            ("binance", json!({"address": MAIN, MARKER: testnet}), "test"),
        ] {
            assert_eq!(
                named(&row(kind, raw.clone()), network, true),
                Named::Contradiction,
                "{raw}"
            );
        }
    }
}
