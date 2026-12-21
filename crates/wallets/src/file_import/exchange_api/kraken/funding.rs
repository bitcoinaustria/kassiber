//! Kraken's funding status (`WithdrawStatus`, `DepositStatus`): the on-chain
//! txid of a BTC deposit or withdrawal, or that it moved over Lightning,
//! keyed by the `refid` its ledger row shares
//! (docs/reference/imports.md#kraken-api). Read in the same sync the user
//! started, after the ledger, and only when the ledger has such a row. Each
//! direction is read on its own: one Kraken refuses or Kassiber cannot read
//! leaves the other's answer in use.
//! The txid is kept for the one settled on-chain Bitcoin entry that shares
//! the row's `refid` and direction (which endpoint listed it). Amounts are
//! not compared here: custody books the pair only when the row's amount and
//! fee are exactly what the chain shows and holds it for review otherwise,
//! so a row Kraken words differently is held rather than sold and rebought.
//! A row whose `refid` the same endpoint lists as `Bitcoin Lightning` is
//! marked `normalized_network: "lightning"`, so custody never pairs it with
//! an on-chain receipt of the same amount.
use super::*;

/// A form field: name and value.
type Field = (&'static str, &'static str);

/// The two status reads: path, whether it lists deposits, and the form of
/// the first page. Both page by cursor (`true` first, then the cursor the
/// last page named); a later page sends the cursor alone, as Kraken refuses
/// a cursor sent with the first page's filters.
const READS: [(&str, bool, &[Field]); 2] = [
    // 500 a page by default.
    (
        "/0/private/WithdrawStatus",
        false,
        &[("asset", "XBT"), ("cursor", "true")],
    ),
    // 25 a page by default.
    (
        "/0/private/DepositStatus",
        true,
        &[("asset", "XBT"), ("cursor", "true")],
    ),
];

/// How a funding entry moved.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Rail {
    /// A settled on-chain Bitcoin transaction.
    Chain(String),
    /// Kraken's `Bitcoin Lightning` method, whatever its status.
    Lightning,
}

/// One BTC funding entry Kassiber reads.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    /// Listed by `DepositStatus` (`WithdrawStatus`: false).
    inbound: bool,
    rail: Rail,
}

/// What the status says of one ledger row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Proof {
    /// Its on-chain txid.
    Txid(String),
    /// It moved over Lightning, not on chain.
    Lightning,
}

/// The BTC funding entries by `refid`.
#[derive(Debug, Default)]
pub(in crate::file_import::exchange_api) struct Funding(BTreeMap<String, Vec<Entry>>);

impl Funding {
    /// What the status says of a ledger `row` of type `deposit` (`inbound`)
    /// or `withdrawal` whose amount moves the same way. Lightning when the
    /// endpoint of that direction lists its `refid` as a Lightning entry
    /// (one is enough: a row it names never pairs on chain); its txid when
    /// its `refid` names exactly one entry, a settled on-chain one listed
    /// by that endpoint. The entry's amount and fee are not compared;
    /// custody checks the row's own against the chain and holds a pair
    /// that differs.
    pub(super) fn proof(&self, row: &Py, inbound: bool, amount: &PriceNumber) -> Option<Proof> {
        if at_least_zero(amount).ok()? != inbound {
            return None;
        }
        let refid = str_or_none(at(row, "refid"))?;
        let entries = self.0.get(&lossy(&refid))?;
        if entries
            .iter()
            .any(|entry| entry.inbound == inbound && entry.rail == Rail::Lightning)
        {
            return Some(Proof::Lightning);
        }
        match entries.as_slice() {
            [Entry {
                inbound: listed,
                rail: Rail::Chain(txid),
            }] if *listed == inbound => Some(Proof::Txid(txid.clone())),
            _ => None,
        }
    }
}

/// Both status reads, each on its own: the entries of every direction read
/// in full, and the error of each direction that was not (a key without
/// the permission, an answer Kassiber does not read, a cursor that repeats,
/// more than `MAX_ROWS` entries). A failure never fails the sync. A
/// direction read only in part names no txid (its entries are incomplete,
/// so none is known to be the only one of its `refid`) but keeps the
/// Lightning entries it read: those rows never moved on chain whatever the
/// rest says.
pub(super) fn read(
    client: &Session<'_, '_>,
    pages: &mut usize,
) -> (Funding, Vec<(bool, AppError)>) {
    let mut funding = Funding::default();
    let mut failed = vec![];
    for (path, inbound, form) in READS {
        let mut found = vec![];
        let result = direction(client, (path, inbound, form), pages, &mut found);
        if let Err(error) = result {
            found.retain(|(_, entry)| entry.rail == Rail::Lightning);
            failed.push((inbound, error));
        }
        for (refid, entry) in found {
            funding.0.entry(refid).or_default().push(entry);
        }
    }
    (funding, failed)
}

/// Every page of one status read, into `found` as they arrive.
fn direction(
    client: &Session<'_, '_>,
    (path, inbound, form): (&str, bool, &[Field]),
    pages: &mut usize,
    found: &mut Vec<(String, Entry)>,
) -> Result<(), AppError> {
    let mut rows = 0usize;
    let mut seen = std::collections::BTreeSet::<String>::new();
    let mut cursor: Option<String> = None;
    loop {
        *pages += 1;
        if *pages > MAX_PAGES {
            return Err(limit());
        }
        let fields: Vec<(&str, &str)> = match cursor.as_deref() {
            Some(next) => vec![("cursor", next)],
            None => form.to_vec(),
        };
        let payload = post(client, path, &fields)?;
        let (entries, next) = page(at(&payload, "result"), inbound)?;
        rows += entries.len();
        if rows > MAX_ROWS {
            return Err(limit());
        }
        found.extend(entries.iter().filter_map(|item| bitcoin(item, inbound)));
        let Some(next) = next else {
            return Ok(());
        };
        // A cursor Kraken names twice would page forever or skip the rest.
        if !seen.insert(next.clone()) {
            return Err(AppError::new(
                "protocol_error",
                "Kraken funding status repeated a page cursor",
            ));
        }
        cursor = Some(next);
    }
}

/// The entries of one answer and the cursor of the next page: an unpaged
/// answer is a list, a paged one `{"deposit": [...], "next_cursor": ...}`
/// (`deposits`; `withdrawals` or `withdrawal`).
fn page(result: &Py, inbound: bool) -> Result<(&[Py], Option<String>), AppError> {
    let unread = || {
        AppError::new(
            "protocol_error",
            "Kraken funding status was not a JSON list of entries",
        )
    };
    match result {
        Py::List(items) => Ok((items, None)),
        Py::Dict(_) => {
            let names: &[&str] = if inbound {
                &["deposit", "deposits"]
            } else {
                &["withdrawals", "withdrawal"]
            };
            let Some(Py::List(items)) = names.iter().find_map(|name| get(result, name)) else {
                return Err(unread());
            };
            // The last page names no cursor (absent, null, false or empty);
            // any other value than a string is an answer Kassiber cannot
            // read, never the end of the list.
            let next = match at(result, "next_cursor") {
                Py::Null | Py::Bool(false) => None,
                Py::Str(next) => {
                    Some(lossy(next)).filter(|next| !next.is_empty() && next != "false")
                }
                _ => return Err(unread()),
            };
            Ok((items, next))
        }
        _ => Err(unread()),
    }
}

/// `entry` as a BTC funding entry Kassiber reads, with its `refid`: a
/// Lightning one whatever its status, or a settled on-chain Bitcoin one
/// with its txid.
fn bitcoin(entry: &Py, inbound: bool) -> Option<(String, Entry)> {
    if !matches!(entry, Py::Dict(_)) {
        return None;
    }
    let folded = |key: &str| str_or_none(at(entry, key)).map(|value| lossy(&lower(&value)));
    let asset = folded("asset")?;
    if !matches!(asset.as_str(), "xxbt" | "xbt")
        || !folded("aclass").is_none_or(|class| class == "currency")
    {
        return None;
    }
    let refid = lossy(&str_or_none(at(entry, "refid"))?);
    let method = folded("method").unwrap_or_default();
    let network = folded("network");
    // Lightning shares the list as `Bitcoin Lightning` (network
    // `Lightning`): never a chain transaction, settled or not.
    if method.contains("lightning")
        || network
            .as_deref()
            .is_some_and(|network| network.contains("lightning"))
    {
        let rail = Rail::Lightning;
        return Some((refid, Entry { inbound, rail }));
    }
    let on_chain = method == "bitcoin"
        && network.is_none_or(|network| network == "bitcoin")
        && matches!(folded("status")?.as_str(), "success" | "settled")
        // A return, a hold or a cancellation is not the payout it names.
        && !truthy(at(entry, "status-prop"))
        // A sweep credits the client's sends under another txid.
        && !truthy(at(entry, "originators"));
    if !on_chain {
        return None;
    }
    let txid = folded("txid")?;
    if txid.len() != 64 || !txid.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let rail = Rail::Chain(txid);
    Some((refid, Entry { inbound, rail }))
}

/// The sync's `next_step` for the status reads that `failed` (by
/// direction): what the rows miss and how to get it, never Kraken's own
/// words. Without the txid a row can still link to your own wallet by
/// amount and time when exactly one receipt fits.
pub(super) fn unread(failed: &[(bool, AppError)]) -> Option<String> {
    let which = match failed {
        [] => return None,
        [(true, _)] => "deposit",
        [(false, _)] => "withdrawal",
        _ => "deposit and withdrawal",
    };
    let rows = match failed {
        [(true, _)] => "deposits",
        [(false, _)] => "withdrawals",
        _ => "deposits and withdrawals",
    };
    let missing = "carry no on-chain txid and are not told apart from Lightning payments; Kassiber links them to your own wallets only when exactly one receipt matches their amount and time";
    Some(
        if failed.iter().all(|(_, error)| error.code == "auth_error") {
            format!(
            "Kraken refused the {which} status for this API key, so its BTC {rows} {missing}; allow the key \"Query funds\" and \"Query ledger entries\" and sync again"
        )
        } else {
            format!(
            "Kassiber could not read Kraken's {which} status, so this sync's BTC {rows} {missing}; sync again later"
        )
        },
    )
}

/// A form value as `application/x-www-form-urlencoded` writes it.
pub(super) fn form_value(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                encoded.push(byte as char)
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}
