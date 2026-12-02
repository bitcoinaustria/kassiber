//! Bitstamp's crypto transactions (`/api/v2/crypto-transactions/`): the
//! chain txid and, for a withdrawal, the destination address of a BTC
//! deposit or withdrawal, which the user transactions never name
//! (docs/reference/bitstamp.md#api-sync). Read in the same sync the user
//! started, after the user transactions, and only when they hold such a
//! row. Bitstamp gives the two lists no shared id, so a ledger row takes an
//! entry's txid only when the two correlate one to one: same direction, a
//! settled Bitcoin entry with a 64-hex txid, the amount rotki pairs them by
//! (a deposit's amount; a withdrawal's amount plus its fee) exactly in msat,
//! and times within rotki's hour. Anything else (no entry, two candidates
//! either way, a pending or reverted deposit) leaves the row as the ledger
//! states it. The ledger id stays the row's identity.
use super::*;

/// Entries per page, Bitstamp's maximum.
const PAGE: usize = 1000;
/// Bitstamp's largest `offset`.
const MAX_OFFSET: usize = 200_000;
/// How far apart a ledger row and its entry may be dated, as rotki pairs
/// them (`BITSTAMP_MATCHING_TOLERANCE`).
const TOLERANCE_SECONDS: i64 = 3600;

/// One settled Bitcoin deposit or withdrawal of the crypto transactions.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    inbound: bool,
    msat: i64,
    /// Unix seconds.
    at: i64,
    txid: String,
    /// A withdrawal's destination, as Bitstamp writes it.
    address: Option<String>,
}

/// Every settled Bitcoin entry of the crypto transactions.
#[derive(Debug, Default)]
pub(super) struct Funding(Vec<Entry>);

/// Whether `events` hold a BTC deposit or withdrawal the crypto
/// transactions could name; only then does a sync read them.
pub(super) fn funded(events: &[Event]) -> bool {
    events.iter().any(|event| movement(event).is_some())
}

/// Every page of the crypto transactions, newest first by `offset`.
pub(super) fn read(client: &Client<'_>) -> Result<Funding, AppError> {
    let mut found = vec![];
    let (mut offset, mut rows) = (0usize, 0usize);
    for _ in 0..MAX_PAGES {
        if offset > MAX_OFFSET {
            return Err(limit());
        }
        let page = read_page(client, &format!("limit={PAGE}&offset={offset}"))?;
        let mut listed = 0usize;
        for (key, inbound) in [("deposits", true), ("withdrawals", false)] {
            let items = match at(&page, key) {
                Py::List(items) => items.as_slice(),
                Py::Null => &[],
                _ => return Err(unread()),
            };
            listed += items.len();
            found.extend(items.iter().filter_map(|item| entry(item, inbound)));
        }
        if let Py::List(ious) = at(&page, "ripple_iou_transactions") {
            listed += ious.len();
        }
        rows += listed;
        if rows > MAX_ROWS {
            return Err(limit());
        }
        if listed < PAGE {
            return Ok(Funding(found));
        }
        offset += listed;
    }
    Err(limit())
}

fn read_page(client: &Client<'_>, body: &str) -> Result<Py, AppError> {
    let page = super::read(client, "/api/v2/crypto-transactions/", body)?;
    match page {
        Py::Dict(_) => Ok(page),
        _ => Err(unread()),
    }
}

fn unread() -> AppError {
    protocol("Bitstamp crypto transactions were not a JSON object of lists")
}

/// `item` as a settled Bitcoin entry: BTC on the `bitcoin` network, a
/// 64-hex txid, a whole-msat positive amount, a Unix time, and for a
/// deposit no review status other than `FINALIZED`.
fn entry(item: &Py, inbound: bool) -> Option<Entry> {
    let field = |key: &str| match at(item, key) {
        Py::Str(text) => text.as_str().map(str::trim).filter(|t| !t.is_empty()),
        _ => None,
    };
    let folded = |key: &str| field(key).map(str::to_ascii_lowercase);
    if folded("currency")? != "btc" || folded("network")? != "bitcoin" {
        return None;
    }
    if inbound && !matches!(at(item, "status"), Py::Null) && folded("status")? != "finalized" {
        return None;
    }
    let txid = folded("txid")?;
    if txid.len() != 64 || !txid.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let msat = match at(item, "amount") {
        Py::Str(text) => text.as_str().and_then(amount),
        Py::Int(n) => amount(&n.to_string()),
        _ => None,
    }
    .filter(|value| value.is_positive())
    .and_then(|value| exact_msat(&value))?;
    let time = match at(item, "datetime") {
        Py::Int(n) => n.to_string().parse().ok()?,
        _ => return None,
    };
    let address = (!inbound)
        .then(|| field("destinationAddress").map(str::to_owned))
        .flatten();
    Some(Entry {
        inbound,
        msat,
        at: time,
        txid,
        address,
    })
}

/// A BTC deposit or withdrawal of the user transactions, as its crypto
/// transaction would state it. Moves between Bitstamp accounts (types 14
/// and 35) never touch the chain.
#[derive(Clone, Copy, Debug)]
struct Movement {
    inbound: bool,
    /// The amount the crypto transaction states: a deposit's amount, a
    /// withdrawal's amount plus its fee.
    msat: i64,
    /// Unix seconds.
    time: i64,
}

fn movement(event: &Event) -> Option<Movement> {
    let inbound = match event.code? {
        0 => true,
        1 => false,
        _ => return None,
    };
    let [leg] = event.legs.as_slice() else {
        return None;
    };
    if leg.currency != "BTC" || leg.amount.is_positive() != inbound {
        return None;
    }
    let principal = exact_msat(&leg.amount.copy_abs())?;
    let fee = exact_msat(event.fee.as_ref()?)?;
    let msat = match inbound {
        true if fee == 0 => principal,
        true => return None,
        false => principal.checked_add(fee)?,
    };
    let time = event
        .occurred_us
        .div_euclid(1_000_000)
        .checked_sub(719_162 * 86_400)?;
    Some(Movement {
        inbound,
        msat,
        time,
    })
}

/// The positions of `items` (sorted by time) dated within the hour around
/// `time`. The bounds saturate, so no provider value overflows into the
/// window.
fn around<T>(items: &[(i64, T)], time: i64) -> &[(i64, T)] {
    let earliest = time.saturating_sub(TOLERANCE_SECONDS);
    let latest = time.saturating_add(TOLERANCE_SECONDS);
    let from = items.partition_point(|(at, _)| *at < earliest);
    let to = items.partition_point(|(at, _)| *at <= latest);
    &items[from..to.max(from)]
}

/// `(time, position)` pairs by direction and amount, each sorted by time:
/// two records can fit only within one such bucket.
type Buckets = BTreeMap<(bool, i64), Vec<(i64, usize)>>;

/// The bucket of `side` for one direction and amount (empty when none).
fn bucket(side: &Buckets, inbound: bool, msat: i64) -> &[(i64, usize)] {
    side.get(&(inbound, msat)).map_or(&[], Vec::as_slice)
}

fn buckets(items: impl Iterator<Item = (usize, bool, i64, i64)>) -> Buckets {
    let mut buckets = Buckets::new();
    for (position, inbound, msat, time) in items {
        buckets
            .entry((inbound, msat))
            .or_default()
            .push((time, position));
    }
    for bucket in buckets.values_mut() {
        bucket.sort_unstable();
    }
    buckets
}

impl Funding {
    /// Gives each BTC deposit or withdrawal of `events` that correlates one
    /// to one with an entry that entry's txid (`raw.txid`) and a
    /// withdrawal its destination (`raw._kassiber_address`). Both sides are
    /// indexed by direction and amount and searched by time, so a large
    /// history costs `O(n log n)`, never a scan of one side per row.
    pub(super) fn enrich(&self, events: &mut [Event]) {
        let movements: Vec<Option<Movement>> = events.iter().map(movement).collect();
        let entries = buckets(
            self.0
                .iter()
                .enumerate()
                .map(|(i, entry)| (i, entry.inbound, entry.msat, entry.at)),
        );
        let rows = buckets(
            movements
                .iter()
                .enumerate()
                .filter_map(|(i, movement)| movement.map(|m| (i, m.inbound, m.msat, m.time))),
        );
        for (event, movement) in events.iter_mut().zip(&movements) {
            let Some(movement) = *movement else { continue };
            let candidates = bucket(&entries, movement.inbound, movement.msat);
            let [(_, index)] = *around(candidates, movement.time) else {
                continue;
            };
            let entry = &self.0[index];
            // The entry must fit no other ledger row either.
            let rivals = bucket(&rows, entry.inbound, entry.msat);
            if around(rivals, entry.at).len() != 1 {
                continue;
            }
            let mut learned = vec![("txid", s(entry.txid.as_str()))];
            if let Some(address) = &entry.address {
                learned.push(("_kassiber_address", s(address.as_str())));
            }
            event.raw = merged(&[], &event.raw, &learned);
        }
    }
}

/// The sync's `next_step` when the crypto transactions were not read: what
/// the rows miss and how to get it, never Bitstamp's own words.
pub(super) fn unread_note(error: &AppError) -> String {
    let missing = "carry no on-chain txid; Kassiber links them to your own wallets only when exactly one receipt matches their amount and time";
    if error.code == "auth_error" {
        format!("Bitstamp refused its crypto transactions for this API key (Bitstamp lists them for the main account only), so its BTC deposits and withdrawals {missing}; sync with a key of the main account with \"User transactions\" allowed")
    } else {
        format!("Kassiber could not read Bitstamp's crypto transactions, so this sync's BTC deposits and withdrawals {missing}; sync again later")
    }
}
