//! The desktop's one Coinos setup (docs/reference/coinos.md#desktop-setup):
//! the guide, the on-chain counterparts no owned wallet explains, and the
//! Savings key. Local only: no network, no write.
use crate::database_error;
use crate::file_import::CoinosV3Plan;
use kassiber_envelope::{dict, s, AppError};
use kassiber_pyjson::Value as Py;
use kassiber_store::rusqlite::Connection;
use serde_json::{json, Value as Json};

/// The coinos.io page that shows the read-only token for the server at
/// `api` (its API base, `https://coinos.io/api` by default).
pub fn docs_url(api: &str) -> Result<String, AppError> {
    let base = api.trim().trim_end_matches('/');
    let base = base.strip_suffix("/api").unwrap_or(base);
    let host = base
        .strip_prefix("https://")
        .or_else(|| base.strip_prefix("http://"))
        .unwrap_or_default();
    if host.is_empty() || host.contains(char::is_whitespace) {
        return Err(
            AppError::new("validation", "The Coinos server URL is not a web address")
                .with_hint("Use https://coinos.io/api, or a self-hosted server's API address."),
        );
    }
    Ok(format!("{base}/docs"))
}

/// `ui.connections.coinos.key_guide`: what to paste, and where each part is.
pub fn key_guide(api: &str) -> Result<Py, AppError> {
    let steps = |items: &[&str]| Py::List(items.iter().map(|t| s(*t)).collect());
    Ok(dict([
        ("docs_url", s(docs_url(api)?)),
        (
            "token",
            steps(&[
                "Sign in at coinos.io and open the docs page.",
                "Copy the read-only token (its id ends in -ro).",
                "Never paste the main token: it can spend, and Kassiber refuses it.",
            ]),
        ),
        (
            "export",
            steps(&[
                "In the coinos v3 app open Settings, then Wallet.",
                "Export the history (coinos-history-YYYY-MM-DD.csv).",
            ]),
        ),
        (
            "savings",
            steps(&[
                "coinos v3: open Savings, then Show public key, and copy the zpub.",
                "coinos.io does not show its Savings key: it derives m/84'/0'/0' from the Savings seed words with the account password as the BIP39 passphrase. Restore both in a watch-capable wallet app and copy that account's xpub; never give Kassiber the seed words.",
                "Skip it and Savings stays unbooked until a descriptor wallet observes it.",
            ]),
        ),
    ]))
}

/// One on-chain or Liquid transaction a Coinos row names.
pub struct ChainRef {
    pub txid: String,
    /// `bitcoin` or `liquid`.
    pub network: &'static str,
    pub direction: String,
    pub occurred_at: String,
    /// BTC, as the row states it.
    pub amount: String,
    /// `coinos` or `coinosv3`.
    pub source: &'static str,
}

/// The chain transactions of mapped Coinos API records: a `txid` on chain,
/// a `liquid_txid` on Liquid (their raw_json allowlist).
pub fn api_refs(records: &[Py]) -> Vec<ChainRef> {
    let text = |record: &Py, key: &str| {
        kassiber_envelope::get(record, key)
            .map(kassiber_envelope::py_str)
            .unwrap_or_default()
    };
    records
        .iter()
        .filter_map(|record| {
            let raw: Json = serde_json::from_str(&text(record, "raw_json")).ok()?;
            let (txid, network) = match (raw["txid"].as_str(), raw["liquid_txid"].as_str()) {
                (Some(txid), _) => (txid, "bitcoin"),
                (None, Some(txid)) => (txid, "liquid"),
                _ => return None,
            };
            Some(ChainRef {
                txid: txid.to_owned(),
                network,
                direction: text(record, "direction"),
                occurred_at: text(record, "occurred_at"),
                amount: text(record, "amount"),
                source: "coinos",
            })
        })
        .collect()
}

/// The on-chain rows of a coinos v3 export (boards, offboards, exits).
pub fn file_refs(plan: &CoinosV3Plan) -> Vec<ChainRef> {
    plan.chain
        .iter()
        .map(|[txid, direction, occurred_at, amount]| ChainRef {
            txid: txid.clone(),
            network: "bitcoin",
            direction: direction.clone(),
            occurred_at: occurred_at.clone(),
            amount: amount.clone(),
            source: "coinosv3",
        })
        .collect()
}

/// The refs no wallet of `profile` observes: no transaction of a wallet that
/// is not a Coinos import has the txid as its chain identity. A display
/// prompt to add the wallet on the other side; it never grants ownership.
pub fn unexplained(
    conn: &Connection,
    profile: &str,
    refs: Vec<ChainRef>,
) -> Result<Vec<ChainRef>, AppError> {
    let mut wanted: Vec<String> = refs.iter().map(|r| r.txid.to_ascii_lowercase()).collect();
    wanted.sort();
    wanted.dedup();
    let mut owned = std::collections::BTreeSet::new();
    // One query per few hundred txids. Imports may store a txid in its
    // original case, so compare lowercased like every other txid lookup.
    for chunk in wanted.chunks(500) {
        let marks = vec!["?"; chunk.len()].join(",");
        let mut statement = conn
            .prepare(&format!(
                "SELECT DISTINCT lower(t.external_id) FROM transactions t JOIN wallets w ON w.id=t.wallet_id
                 WHERE t.profile_id=? AND lower(t.external_id) IN ({marks})
                 AND lower(trim(w.kind)) NOT IN ('coinos','coinosv3')"
            ))
            .map_err(database_error)?;
        let params = std::iter::once(profile).chain(chunk.iter().map(String::as_str));
        let found = statement
            .query_map(kassiber_store::rusqlite::params_from_iter(params), |r| {
                r.get::<_, String>(0)
            })
            .map_err(database_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(database_error)?;
        owned.extend(found);
    }
    let mut kept: Vec<ChainRef> = Vec::new();
    for item in refs {
        let txid = item.txid.to_ascii_lowercase();
        if !owned.contains(&txid) && !kept.iter().any(|k| k.txid.eq_ignore_ascii_case(&txid)) {
            kept.push(item);
        }
    }
    Ok(kept)
}

/// The counterparts as the plan lists them.
pub fn counterparts(refs: &[ChainRef]) -> Py {
    Py::List(
        refs.iter()
            .map(|r| {
                dict([
                    ("txid", s(r.txid.as_str())),
                    ("network", s(r.network)),
                    ("direction", s(r.direction.as_str())),
                    ("occurred_at", s(r.occurred_at.as_str())),
                    ("amount", s(r.amount.as_str())),
                    ("source", s(r.source)),
                ])
            })
            .collect(),
    )
}

/// The descriptor wallet config for a Savings key in `profile`'s book: a
/// zpub/vpub (BIP84 by its prefix), or an xpub/tpub read as BIP84 because
/// Coinos Savings is `m/84'/0'/0'`. Anything else is refused, and so is a key
/// of another network family than the book's (a mainnet key in a regtest
/// book): checked here, before any wallet is written. The wallet takes the
/// book's network, as the plain descriptor path does.
pub fn savings_config(conn: &Connection, profile: &str, key: &str) -> Result<Json, AppError> {
    let book = crate::network::binding(conn, profile)?.map(|(environment, _)| environment);
    savings_for(key, book.as_deref())
}

fn savings_for(key: &str, book: Option<&str>) -> Result<Json, AppError> {
    let key = key.trim();
    let prefix = key.get(..4).unwrap_or_default();
    let options = match prefix {
        "zpub" | "vpub" => json!({}),
        "xpub" | "tpub" => json!({"script_type": "p2wpkh"}),
        _ => {
            return Err(
                AppError::new("validation", "The Savings key is not a zpub").with_hint(
                    "In the coinos v3 app open Savings → Show public key and copy the zpub.",
                ),
            )
        }
    };
    let material =
        crate::material::normalize(key, &options).map_err(crate::descriptors::Error::into_app)?;
    let key_family = material["network"].as_str().unwrap_or("main");
    let network = match book {
        None => key_family.to_owned(),
        Some(book) => {
            let family = if book == "main" { "main" } else { "test" };
            if family != key_family {
                return Err(AppError::new(
                    "validation",
                    format!("The Savings key is a {key_family}net key, but this book is {book}"),
                )
                .with_hint("Paste the Savings key of the wallet on this book's network (a zpub on mainnet, a vpub on test networks).")
                .with_details(dict([
                    ("configured_network", s(book)),
                    ("key_network", s(key_family)),
                ])));
            }
            book.to_owned()
        }
    };
    let mut config = json!({"chain": "bitcoin", "network": network});
    for field in ["descriptor", "change_descriptor"] {
        if let Some(value) = material.get(field) {
            config[field] = value.clone();
        }
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BIP84's test vector (the "abandon … about" seed), account 0.
    const ZPUB: &str = "zpub6rFR7y4Q2AijBEqTUquhVz398htDFrtymD9xYYfG1m4wAcvPhXNfE3EfH1r1ADqtfSdVCToUG868RvUUkgDKf31mGDtKsAYz2oz2AGutZYs";
    /// The same seed's testnet account 0 (`m/84'/1'/0'`).
    const VPUB: &str = "vpub5Y6cjg78GGuNLsaPhmYsiw4gYX3HoQiRBiSwDaBXKUafCt9bNwWQiitDk5VZ5BVxYnQdwoTyXSs2JHRPAgjAvtbBrf8ZhDYe2jWAqvZVnsc";
    const XPUB: &str = "xpub6CatWdiZiodmUeTDp8LT5or8nmbKNcuyvz7WyksVFkKB4RHwCD3XyuvPEbvqAQY3rAPshWcMLoP2fMFMKHPJ4ZeZXYVUhLv1VMrjPC7PW6V";

    #[test]
    fn the_guide_names_the_servers_own_docs_page() {
        assert_eq!(
            docs_url("https://coinos.io/api").unwrap(),
            "https://coinos.io/docs"
        );
        assert_eq!(
            docs_url("https://pay.example.org/api/").unwrap(),
            "https://pay.example.org/docs"
        );
        assert_eq!(
            docs_url("http://127.0.0.1:23119").unwrap(),
            "http://127.0.0.1:23119/docs"
        );
        for bad in ["", "coinos.io/api", "ftp://coinos.io/api", "https://"] {
            assert_eq!(docs_url(bad).unwrap_err().code, "validation", "{bad}");
        }
        let guide = key_guide("https://coinos.io/api").unwrap();
        assert_eq!(
            kassiber_envelope::get(&guide, "docs_url"),
            Some(&s("https://coinos.io/docs"))
        );
    }

    /// A Savings key becomes the BIP84 descriptor pair; a zpub and the same
    /// account's xpub give the same wallet, anything else is refused.
    #[test]
    fn a_savings_key_is_a_bip84_descriptor_wallet() {
        let config = savings_for(ZPUB, None).unwrap();
        assert_eq!(config["descriptor"], format!("wpkh({XPUB}/0/*)"));
        assert_eq!(config["change_descriptor"], format!("wpkh({XPUB}/1/*)"));
        assert_eq!(config["chain"], "bitcoin");
        assert_eq!(config["network"], "main");
        let from_xpub = savings_for(XPUB, Some("main")).unwrap();
        assert_eq!(from_xpub["descriptor"], config["descriptor"]);
        for bad in ["", "ypub6Ww3ibxVfGzLrAH1PNcjyAWenMTbbAosGNB6VvmSEgytSER9azLDWCxoJwW7Ke7icmizBMXrzBx9979FfaHxHcrArf3zbeJJJUZPf663zsP", "wpkh(xpub/0/*)", "hello"] {
            assert_eq!(savings_for(bad, None).unwrap_err().code, "validation", "{bad}");
        }
    }

    /// The key's network family must be the book's, and the wallet takes the
    /// book's own network (regtest, signet, ...), never the key's family name.
    #[test]
    fn a_savings_key_must_match_the_books_network() {
        for book in ["regtest", "signet", "test", "testnet4"] {
            let error = savings_for(ZPUB, Some(book)).unwrap_err();
            assert_eq!(error.code, "validation", "{book}");
            assert!(error.message.contains(book), "{}", error.message);
            assert_eq!(savings_for(VPUB, Some(book)).unwrap()["network"], book);
        }
        assert_eq!(
            savings_for(VPUB, Some("main")).unwrap_err().code,
            "validation"
        );
        assert_eq!(savings_for(VPUB, None).unwrap()["network"], "test");
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE book_network_bindings(profile_id,environment,chain_instance_id);
             INSERT INTO book_network_bindings VALUES('p','regtest',NULL);",
        )
        .unwrap();
        assert_eq!(
            savings_config(&conn, "p", VPUB).unwrap()["network"],
            "regtest"
        );
        assert_eq!(
            savings_config(&conn, "p", ZPUB).unwrap_err().code,
            "validation"
        );
        assert_eq!(savings_config(&conn, "q", ZPUB).unwrap()["network"], "main");
    }

    /// Only a wallet that is not a Coinos import explains a txid, in any
    /// case it was stored in, and each txid is listed once.
    #[test]
    fn counterparts_are_the_txids_no_owned_wallet_observes() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE wallets(id,profile_id,kind);
             CREATE TABLE transactions(profile_id,wallet_id,external_id);
             INSERT INTO wallets VALUES('savings','p','descriptor'),('v3','p','coinosv3'),('other','q','descriptor');
             INSERT INTO transactions VALUES('p','savings','aa'),('p','v3','bb'),('q','other','cc'),('p','savings','DD');",
        )
        .unwrap();
        let item = |txid: &str| ChainRef {
            txid: txid.into(),
            network: "bitcoin",
            direction: "outbound".into(),
            occurred_at: "2026-01-01T00:00:00Z".into(),
            amount: "0.001".into(),
            source: "coinosv3",
        };
        let kept = unexplained(
            &conn,
            "p",
            vec![item("AA"), item("bb"), item("cc"), item("bb"), item("dd")],
        )
        .unwrap();
        let txids: Vec<&str> = kept.iter().map(|k| k.txid.as_str()).collect();
        assert_eq!(txids, ["bb", "cc"]);
    }

    /// A mapped API record names its chain transaction in raw_json: a txid
    /// on chain, a liquid_txid on Liquid, nothing off chain.
    #[test]
    fn api_records_name_their_chain_transactions() {
        let record = |raw: &str| {
            dict([
                ("direction", s("outbound")),
                ("occurred_at", s("2026-01-02T03:04:05Z")),
                ("amount", s("0.0002")),
                ("raw_json", s(raw)),
            ])
        };
        let refs = api_refs(&[
            record(r#"{"txid": "11", "type": "bitcoin"}"#),
            record(r#"{"liquid_txid": "22", "type": "liquid"}"#),
            record(r#"{"type": "lightning", "normalized_network": "lightning"}"#),
        ]);
        let found: Vec<(&str, &str)> = refs.iter().map(|r| (r.txid.as_str(), r.network)).collect();
        assert_eq!(found, [("11", "bitcoin"), ("22", "liquid")]);
        assert_eq!(refs[0].source, "coinos");
    }
}
