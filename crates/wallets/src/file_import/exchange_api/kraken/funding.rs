//! Kraken's funding status (`WithdrawStatus`, `DepositStatus`): the on-chain
//! txid of a BTC deposit or withdrawal, keyed by the `refid` its ledger row
//! shares (docs/reference/imports.md#kraken-api). Read in the same sync the
//! user started, after the ledger, and only when the ledger has such a row.
//! The txid is kept only for an on-chain Bitcoin entry that settled and
//! states exactly the ledger row's amount and fee, so a row Kraken words
//! differently simply stays without one.
use super::*;

/// A form field: name and value.
type Field = (&'static str, &'static str);

/// The two status reads: path, whether it lists deposits, and its form.
const READS: [(&str, bool, &[Field]); 2] = [
    // One unpaged answer: Kraken's most recent withdrawals (up to its
    // default page of 500).
    ("/0/private/WithdrawStatus", false, &[("asset", "XBT")]),
    // Deposits page by cursor (25 a page by default).
    (
        "/0/private/DepositStatus",
        true,
        &[("asset", "XBT"), ("cursor", "true")],
    ),
];

/// One settled on-chain Bitcoin funding entry.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    inbound: bool,
    txid: String,
    amount_msat: i64,
    /// `None` when Kraken states no fee.
    fee_msat: Option<i64>,
}

/// The settled on-chain BTC funding entries by `refid`.
#[derive(Debug, Default)]
pub(in crate::file_import::exchange_api) struct Funding(BTreeMap<String, Vec<Entry>>);

impl Funding {
    /// The txid of the deposit or withdrawal ledger `row` (with its parsed
    /// `amount` and `fee`): its `refid` names exactly one entry of the same
    /// direction, whose amount (and fee, when stated) is the row's own.
    pub(super) fn txid(&self, row: &Py, amount: &PriceNumber, fee: &PriceNumber) -> Option<String> {
        let refid = str_or_none(at(row, "refid"))?;
        let [entry] = self.0.get(&lossy(&refid))?.as_slice() else {
            return None;
        };
        let inbound = at_least_zero(amount).ok()?;
        let (Ok(PriceNumber::Finite(moved)), PriceNumber::Finite(fee)) = (abs(amount.clone()), fee)
        else {
            return None;
        };
        let moved = exact_msat(&moved)?;
        (entry.inbound == inbound
            && entry.amount_msat == moved
            && entry
                .fee_msat
                .is_none_or(|stated| Some(stated) == exact_msat(fee)))
        .then(|| entry.txid.clone())
    }
}

/// Both status reads. Any failure (a key without the permission, an answer
/// Kassiber does not read, more than `MAX_ROWS` entries) fails the whole
/// enrichment, never the sync.
pub(super) fn read(client: &Client<'_>, pages: &mut usize) -> Result<Funding, AppError> {
    let mut funding = Funding::default();
    let mut rows = 0usize;
    for (path, inbound, form) in READS {
        let mut cursor: Option<String> = None;
        loop {
            *pages += 1;
            if *pages > MAX_PAGES {
                return Err(limit());
            }
            let mut fields: Vec<(&str, &str)> = form.to_vec();
            if let Some(next) = cursor.as_deref() {
                fields.retain(|(name, _)| *name != "cursor");
                fields.push(("cursor", next));
            }
            let payload = post(client, path, &fields)?;
            let (entries, next) = page(at(&payload, "result"), inbound)?;
            rows += entries.len();
            if rows > MAX_ROWS {
                return Err(limit());
            }
            for item in entries {
                if let Some((refid, entry)) = onchain(item, inbound) {
                    funding.0.entry(refid).or_default().push(entry);
                }
            }
            match next {
                Some(next) if cursor.as_ref() != Some(&next) => cursor = Some(next),
                _ => break,
            }
        }
    }
    Ok(funding)
}

/// The entries of one answer and the cursor of the next page: an unpaged
/// answer is a list, a paged one `{"deposit": [...], "next_cursor": ...}`.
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
            let next = str_or_none(at(result, "next_cursor"))
                .map(|next| lossy(&next))
                .filter(|next| !next.is_empty() && next != "false");
            Ok((items, next))
        }
        _ => Err(unread()),
    }
}

/// `entry` as a settled on-chain Bitcoin funding entry, with its `refid`.
fn onchain(entry: &Py, inbound: bool) -> Option<(String, Entry)> {
    if !matches!(entry, Py::Dict(_)) {
        return None;
    }
    let folded = |key: &str| str_or_none(at(entry, key)).map(|value| lossy(&lower(&value)));
    let asset = folded("asset")?;
    let on_chain = matches!(asset.as_str(), "xxbt" | "xbt")
        && folded("aclass").is_none_or(|class| class == "currency")
        // Lightning shares the list as `Bitcoin Lightning`.
        && folded("method")? == "bitcoin"
        && folded("network").is_none_or(|network| network == "bitcoin")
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
    let msat = |key: &str| {
        let value = str_or_none(at(entry, key))?;
        exact_msat(&strict_decimal(&lossy(&value), false)?)
    };
    let fee_msat = match at(entry, "fee") {
        Py::Null => None,
        _ => Some(msat("fee")?),
    };
    let refid = lossy(&str_or_none(at(entry, "refid"))?);
    Some((
        refid,
        Entry {
            inbound,
            txid,
            amount_msat: msat("amount")?,
            fee_msat,
        },
    ))
}

/// The sync's `next_step` when the status was not read: what the rows miss
/// and how to get it, never Kraken's own words.
pub(super) fn unread(error: &AppError) -> &'static str {
    if error.code == "auth_error" {
        "Kraken refused the deposit and withdrawal status for this API key, so its BTC deposits and withdrawals carry no on-chain txid and are not linked to your own wallets automatically; allow the key \"Query Funds\" and \"Query Ledger Entries\" and sync again"
    } else {
        "Kassiber could not read Kraken's deposit and withdrawal status, so this sync's BTC deposits and withdrawals carry no on-chain txid and are not linked to your own wallets automatically; sync again later"
    }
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
