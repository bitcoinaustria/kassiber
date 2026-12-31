//! What a tax tool's export adds to a book. The tool lists every account of
//! the taxpayer, so most of it can be in the book from the accounts' own
//! exports. An account is taken whole or not at all: one shared movement, or
//! a wallet of its name, keeps all its rows out. Nothing is merged by guess.
use super::super::history::{HistoryVenue, Reference};
use super::super::{
    csv, database_error, fingerprint, integer_or_zero, lookup, query_fields, reviewed, string,
    table_match, text, Fields, Record,
};
use super::same::{apart, exchange, movement, one_account, opposite, plain, same_name};
use super::same::{Lookup, Movement};
use super::{Normal, OTHER_AMOUNT, REPEATS, REVIEW_TAG};
use kassiber_envelope::AppError;
use kassiber_pydecimal::RowAmounts;
use kassiber_store::rusqlite::Connection;
use std::collections::{BTreeMap, BTreeSet};

/// How far two clocks may disagree on what came first.
const CLOCKS: i64 = 2 * 3_600_000_000;
const DAY: i64 = 24 * 3_600_000_000;

/// A provider's own number, long enough not to be a coincidence.
fn reference(raw: &str) -> Option<String> {
    let id = raw.trim().to_lowercase();
    (id.len() >= 8).then_some(id)
}

/// Kinds of a wallet that are one program's.
const OWN_WALLETS: [&str; 4] = ["ledgerlive", "phoenix", "wasabi", "coinosv3"];

struct Booked {
    id: String,
    wallet: String,
    exchange: Option<&'static str>,
    movement: Movement,
    open: bool,
}

struct Book {
    rows: Vec<Booked>,
    amounts: Lookup,
    instants: BTreeMap<(i64, String, String), Vec<usize>>,
    references: BTreeMap<(String, String, String), Vec<usize>>,
    /// Names of the accounts the book holds, and the wallet of each.
    names: BTreeMap<String, String>,
    /// The wallets' labels: an id made in this plan orders nothing.
    labels: BTreeMap<String, String>,
}

impl Book {
    /// All but the tool's own wallet: its rows are what the tool said before.
    /// A row held for review counts nothing, so it holds no account either;
    /// one the user excluded was in the book and keeps its account out.
    fn load(
        conn: &Connection,
        profile: &str,
        own: &str,
        include_chain: bool,
    ) -> Result<Self, AppError> {
        let mut book = Self {
            rows: Vec::new(),
            amounts: Lookup::default(),
            instants: BTreeMap::new(),
            references: BTreeMap::new(),
            names: BTreeMap::new(),
            labels: BTreeMap::new(),
        };
        let rows = query_fields(
            conn,
            "SELECT t.id,t.external_id,t.occurred_at,t.direction,t.asset,t.amount,t.fee,
                    t.amount_includes_fee,t.kind,t.counterparty,t.excluded,t.fiat_value,
                    t.fiat_value_exact,t.fiat_rate,t.fiat_rate_exact,t.fiat_price_source,
                    t.wallet_id,w.label AS wallet_label,w.kind AS wallet_kind
             FROM transactions t JOIN wallets w ON w.id=t.wallet_id
             WHERE t.profile_id=?1 AND t.wallet_id<>?2 AND (COALESCE(t.excluded,0)=0 OR EXISTS (
                 SELECT 1 FROM transaction_edit_events e
                 JOIN transaction_edit_fields f ON f.event_id=e.id
                 WHERE e.transaction_id=t.id AND f.field='excluded'))
             ORDER BY t.occurred_at,t.rowid",
            (profile, own),
        )?;
        for fields in &rows {
            let wallet = string(fields, "wallet_id");
            let kind = string(fields, "wallet_kind");
            // Direct tax-tool files have their own authoritative chain
            // reconciliation. It needs the observations, including exclusions.
            if !include_chain && matches!(kind.as_str(), "descriptor" | "silent-payment" | "xpub") {
                continue;
            }
            let label = string(fields, "wallet_label");
            let mut names = vec![plain(&label)];
            book.labels.entry(wallet.clone()).or_insert(label);
            let account = string(fields, "counterparty");
            let tool = matches!(kind.as_str(), "cointracking" | "blockpit");
            let exchange = exchange(if tool { &account } else { &kind });
            if tool {
                names.push(plain(&account));
            } else if exchange.is_some() || OWN_WALLETS.contains(&kind.as_str()) {
                // What an import wallet is inside, such as `custom`, names no
                // account.
                names.push(plain(&kind));
            }
            for name in names {
                book.names.entry(name).or_insert_with(|| wallet.clone());
            }
            let Some(movement) = movement(fields)? else {
                continue;
            };
            let index = book.rows.len();
            let (asset, direction) = (&movement.asset, &movement.direction);
            // Midnight is a date without a time.
            if movement.at % DAY != 0 {
                let instant = (movement.at, asset.clone(), direction.clone());
                book.instants.entry(instant).or_default().push(index);
            }
            let external = string(fields, "external_id");
            for part in std::iter::once(external.as_str()).chain(external.split(':')) {
                if let Some(id) = reference(part) {
                    let key = (id, asset.clone(), direction.clone());
                    book.references.entry(key).or_default().push(index);
                }
            }
            book.amounts.add(index, &movement);
            let priced = [
                "fiat_value",
                "fiat_value_exact",
                "fiat_rate",
                "fiat_rate_exact",
            ];
            book.rows.push(Booked {
                id: string(fields, "id"),
                wallet,
                exchange,
                open: integer_or_zero(fields.get("excluded")) == 0
                    && (string(fields, "fiat_price_source") == "rates_cache"
                        || priced.iter().all(|key| string(fields, key).is_empty())),
                movement,
            });
        }
        Ok(book)
    }
}

/// One row of a tool's export, as far as the comparison needs it.
struct Line {
    file: usize,
    at: usize,
    movement: Movement,
    id: Option<String>,
    /// It states a price in the book's currency.
    priced: bool,
}

/// The accounts one tool's files of a selection name, with their rows.
pub(super) struct Accounts {
    currency: String,
    lines: BTreeMap<String, Vec<Line>>,
}

/// The accounts of an export the book has, and what they still tell it.
#[derive(Default)]
pub(super) struct Known {
    /// Each with the wallets that hold it, by label.
    accounts: BTreeMap<String, Vec<String>>,
    /// File, row in it and the unpriced payment that row bought.
    prices: Vec<(usize, usize, String)>,
}

impl Accounts {
    pub(super) fn new(conn: &Connection, profile: &str) -> Result<Self, AppError> {
        let currency = conn
            .query_row(
                "SELECT upper(fiat_currency) FROM profiles WHERE id=?1",
                [profile],
                |r| r.get(0),
            )
            .map_err(database_error)?;
        Ok(Self {
            currency,
            lines: BTreeMap::new(),
        })
    }

    pub(super) fn add(&mut self, file: usize, records: &[Normal]) -> Result<(), AppError> {
        for row in records {
            let fields = &row.record.fields;
            if let Some(movement) = movement(fields)? {
                let line = Line {
                    file,
                    at: row.at,
                    movement,
                    id: reference(&string(fields, "pricing_external_ref")),
                    priced: !string(fields, "fiat_value_exact").is_empty()
                        && string(fields, "fiat_currency") == self.currency,
                };
                let account = string(fields, "counterparty");
                self.lines.entry(account).or_default().push(line);
            }
        }
        Ok(())
    }

    /// `own`: the wallet the tool's files go to, if the book has it.
    pub(super) fn known(
        &self,
        conn: &Connection,
        profile: &str,
        own: &str,
        include_chain: bool,
    ) -> Result<Known, AppError> {
        let book = Book::load(conn, profile, own, include_chain)?;
        let mut known = Known::default();
        let mut claims = BTreeMap::<usize, Vec<(usize, usize)>>::new();
        for (account, rows) in &self.lines {
            let mut transfers = Lookup::default();
            for (index, line) in rows.iter().enumerate() {
                if line.movement.transfer {
                    transfers.add(index, &line.movement);
                }
            }
            let mut shared = BTreeSet::new();
            let name = plain(account);
            let platform = exchange(account);
            let one = |i: &usize| !apart(platform, book.rows[*i].exchange);
            let named = book.names.iter().find(|(known, _)| same_name(known, &name));
            shared.extend(named.map(|(_, wallet)| wallet.clone()));
            for line in rows {
                let movement = &line.movement;
                let (asset, direction) = (&movement.asset, &movement.direction);
                // Coins bought here and sent on arrive in another wallet with
                // the amount of the purchase. The export's own withdrawal
                // explains that arrival.
                let own = |movement: &Movement| {
                    let others = transfers.near(movement, opposite(&movement.direction));
                    others.into_iter().any(|i| rows[i].movement.fits(movement))
                };
                // Coins that arrived in a wallet and left it again the same
                // day pass through it. What the export says of the first leg
                // is not the second.
                let passed_on = |i: usize| {
                    let booked = &book.rows[i];
                    let back = book.amounts.near(movement, opposite(direction));
                    booked.movement.transfer
                        && back.into_iter().any(|other| {
                            let other = &book.rows[other];
                            other.wallet == booked.wallet
                                && other.movement.transfer
                                && other.movement.fits(movement)
                        })
                };
                // A shared reference identifies the transaction. A timestamp
                // or an amount alone still has to rule out a transfer leg.
                let same_account = |i: usize| {
                    let booked = &book.rows[i].movement;
                    one(&i)
                        && if movement.transfer {
                            own(movement) || !passed_on(i)
                        } else {
                            !booked.transfer || !own(booked)
                        }
                };
                let same = (line.id.as_ref())
                    .and_then(|id| {
                        let key = (id.clone(), asset.clone(), direction.clone());
                        book.references.get(&key)?.iter().find(|i| one(i))
                    })
                    .or_else(|| {
                        let key = (movement.at, asset.clone(), direction.clone());
                        book.instants.get(&key)?.iter().find(|&&i| same_account(i))
                    });
                let near: Vec<usize> = book
                    .amounts
                    .near(movement, direction)
                    .into_iter()
                    .filter(|&i| movement.fits(&book.rows[i].movement) && same_account(i))
                    .collect();
                if let Some(&i) = same.or(near.first()) {
                    shared.insert(book.rows[i].wallet.clone());
                }
                if let [only] = near[..] {
                    let booked = &book.rows[only];
                    // Only a purchase paid out straight to a wallet, to the
                    // sat, and no earlier than it was made.
                    if !movement.transfer
                        && line.priced
                        && direction == "inbound"
                        && booked.open
                        && booked.movement.transfer
                        && booked.movement.amounts[0] == movement.amounts[0]
                        && booked.movement.at >= movement.at - CLOCKS
                    {
                        claims.entry(only).or_default().push((line.file, line.at));
                    }
                }
            }
            if !shared.is_empty() {
                let mut wallets: Vec<String> = shared.into_iter().collect();
                wallets.sort_by(|a, b| (book.labels[a].cmp(&book.labels[b])).then(a.cmp(b)));
                known.accounts.insert(account.clone(), wallets);
            }
        }
        // Two purchases cannot price one payment.
        for (booked, rows) in claims {
            let id = &book.rows[booked].id;
            if let ([(file, row)], false) = (&rows[..], reviewed(conn, id)?) {
                known.prices.push((*file, *row, id.clone()));
            }
        }
        Ok(known)
    }
}

impl Known {
    /// The rows of one file that stay out, each with a wallet that has its
    /// account, and all the wallets that do.
    pub(super) fn held(&self, records: &[Normal]) -> (BTreeMap<usize, String>, BTreeSet<String>) {
        let mut rows = BTreeMap::new();
        let mut wallets = BTreeSet::new();
        for row in records {
            let account = string(&row.record.fields, "counterparty");
            if let Some(holders) = self.accounts.get(&account) {
                rows.insert(row.at, holders.first().cloned().unwrap_or_default());
                wallets.extend(holders.iter().cloned());
            }
        }
        (rows, wallets)
    }

    /// The payments the rows of one file price, by row.
    pub(super) fn prices(&self, file: usize) -> Vec<(usize, String)> {
        let of = self.prices.iter().filter(|(from, ..)| *from == file);
        of.map(|(_, row, id)| (*row, id.clone())).collect()
    }
}

/// The tax tool wallets of a book, with their kind.
fn tools(conn: &Connection, profile: &str) -> Result<BTreeMap<String, String>, AppError> {
    conn.prepare_cached(
        "SELECT id,kind FROM wallets WHERE profile_id=? AND kind IN ('cointracking','blockpit')",
    )
    .and_then(|mut found| {
        found
            .query_map([profile], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
    })
    .map_err(database_error)
}

/// A stored row that may be the movement of an incoming one.
struct Theirs {
    id: String,
    wallet: String,
    account: String,
    venue: Option<HistoryVenue>,
    history_id: Option<Reference>,
    exchange: Option<&'static str>,
    swap: bool,
    withdrawal: Option<RowAmounts>,
    reference: String,
    movement: Movement,
}

/// Some exports give the total debit and others give the principal. Compare
/// the actual debit and fee, never infer a fee from the difference alone.
fn withdrawal(fields: &Fields) -> Option<RowAmounts> {
    if string(fields, "kind") != "withdrawal" || string(fields, "direction") != "outbound" {
        return None;
    }
    let n = |key| i128::from(integer_or_zero(fields.get(key)));
    let parts = RowAmounts::from_row(
        "outbound",
        n("amount"),
        n("fee"),
        n("amount_includes_fee") != 0,
    );
    (parts.principal > 0 && parts.fee > 0).then_some(parts)
}

fn stored(conn: &Connection, filter: &str, scope: &str) -> Result<Vec<Theirs>, AppError> {
    let rows = query_fields(
        conn,
        &format!(
            "SELECT t.id,t.wallet_id,t.external_id,
                    CASE WHEN t.external_id GLOB 'history_*' THEN t.raw_json END AS raw_json,
                    t.occurred_at,t.direction,t.asset,t.amount,t.fee,t.kind,
                    t.counterparty,t.amount_includes_fee,t.pricing_external_ref,w.kind AS wallet_kind
             FROM transactions t JOIN wallets w ON w.id=t.wallet_id
             WHERE {filter} AND COALESCE(t.excluded,0)=0 ORDER BY t.occurred_at,t.rowid"
        ),
        [scope],
    )?;
    let mut found = Vec::new();
    for fields in &rows {
        if let Some(movement) = movement(fields)? {
            let account = string(fields, "counterparty");
            found.push(Theirs {
                venue: HistoryVenue::of(fields),
                history_id: Reference::of(fields),
                id: string(fields, "id"),
                wallet: string(fields, "wallet_id"),
                exchange: exchange(&string(fields, "wallet_kind")).or_else(|| exchange(&account)),
                account,
                swap: string(fields, "kind") == "swap",
                withdrawal: withdrawal(fields),
                reference: string(fields, "pricing_external_ref"),
                movement,
            });
        }
    }
    Ok(found)
}

/// One incoming row that another source told before.
pub(super) struct Told {
    /// The wallet that has it.
    pub wallet: String,
    /// The stored rows it may repeat, the likeliest first.
    pub repeats: Vec<String>,
    pub reason: &'static str,
    /// One named withdrawal with identical principal and fee at this instant.
    pub same_withdrawal: bool,
    /// The likeliest is a leg of a swap.
    pub swap: bool,
}

/// What the tax tools of a book say of an account's rows.
#[derive(Default)]
pub(super) struct Heard {
    pub rows: BTreeMap<usize, Told>,
    /// The tool wallets that have the account. Reading their saved file whole
    /// again would bring the account's later rows a second time.
    pub tools: BTreeSet<String>,
}

// Bound each comparison before sorting or cloning transaction IDs. A partial
// set would change which rows count and which are held for review.
const MAX_PAIRS: usize = 400_000;
pub(super) const COMPARISON_LIMIT: &str = "import_comparison_limit";

pub(super) fn comparison_limit() -> AppError {
    AppError::new(
        COMPARISON_LIMIT,
        "Too many possible matches with existing transactions",
    )
    .with_hint("Nothing was imported. Try an export covering a shorter period.")
}

type Matches = BTreeMap<usize, (i64, Vec<usize>)>;

/// Matches the closest rows first, so that a repeated amount meets its own
/// row. Each stored row answers for one; what is left over could also be
/// meant. Returns the stored rows of each incoming one, and how far apart.
fn pair_up(
    ours: &[(usize, Movement)],
    theirs: &[Theirs],
    mut alike: impl FnMut(usize, &Movement, usize) -> bool,
) -> Result<Matches, AppError> {
    let mut amounts = Lookup::default();
    for (index, row) in theirs.iter().enumerate() {
        amounts.add(index, &row.movement);
    }
    let mut pairs = Vec::new();
    let mut remaining = MAX_PAIRS;
    for (index, (at, movement)) in ours.iter().enumerate() {
        for other in amounts.near(movement, &movement.direction) {
            remaining = remaining.checked_sub(1).ok_or_else(comparison_limit)?;
            let their = &theirs[other].movement;
            if movement.fits(their) && alike(*at, movement, other) {
                pairs.push(((movement.at - their.at).abs(), index, other));
            }
        }
    }
    pairs.sort_unstable();
    let mut taken = BTreeSet::new();
    let mut found = BTreeMap::<usize, (i64, Vec<usize>)>::new();
    for (apart, index, other) in &pairs {
        let at = ours[*index].0;
        if !found.contains_key(&at) && taken.insert(*other) {
            found.insert(at, (*apart, vec![*other]));
        }
    }
    for (_, index, other) in pairs {
        if let Some((_, repeats)) = found.get_mut(&ours[index].0) {
            if !taken.contains(&other) {
                repeats.push(other);
            }
        }
    }
    Ok(found)
}

#[test]
fn rejected_pairs_spend_the_comparison_budget() {
    let movement = || Movement::new(0, "BTC".into(), "inbound".into(), [1_000_000, 0], "buy");
    let ours = (0..640).map(|i| (i, movement())).collect::<Vec<_>>();
    let theirs = (0..640)
        .map(|_| Theirs {
            id: String::new(),
            wallet: String::new(),
            account: String::new(),
            venue: None,
            history_id: None,
            exchange: None,
            swap: false,
            withdrawal: None,
            reference: String::new(),
            movement: movement(),
        })
        .collect::<Vec<_>>();
    let mut examined = 0;
    let error = pair_up(&ours, &theirs, |_, _, _| {
        examined += 1;
        false
    })
    .unwrap_err();
    assert_eq!(error.code, COMPARISON_LIMIT);
    assert_eq!(examined, MAX_PAIRS);
}

fn movements(records: &[(usize, &Fields)]) -> Result<Vec<(usize, Movement)>, AppError> {
    let mut found = Vec::new();
    for (at, fields) in records {
        found.extend(movement(fields)?.map(|movement| (*at, movement)));
    }
    Ok(found)
}

/// The rows of an export or sync that another source told before: a tax tool,
/// or a table the user matched, which names no source either. `kind`: the
/// exchange or program the rows are from, `None` for such a table. `own`: the
/// wallet they go to.
pub(super) fn told(
    conn: &Connection,
    profile: &str,
    kind: Option<&str>,
    own: &str,
    records: &[(usize, &Fields)],
) -> Result<Heard, AppError> {
    let mut heard = match kind {
        Some(kind) => told_by_tools(conn, profile, kind, records)?,
        None => Heard::default(),
    };
    for (at, told) in told_by_tables(conn, profile, kind, own, records)? {
        heard.tools.insert(told.wallet.clone());
        let known = heard.rows.get(&at);
        if known.is_none_or(|known| known.reason == OTHER_AMOUNT) {
            heard.rows.insert(at, told);
        }
    }
    Ok(heard)
}

/// A table is compared with every row of the book, and any other source with
/// the tables in it, the wallet the rows go to included.
fn told_by_tables(
    conn: &Connection,
    profile: &str,
    kind: Option<&str>,
    own: &str,
    records: &[(usize, &Fields)],
) -> Result<BTreeMap<usize, Told>, AppError> {
    const FROM_TABLES: &str = "t.profile_id=? AND EXISTS (
        SELECT 1 FROM import_batch_transactions bt JOIN import_batches b ON b.id=bt.batch_id
        WHERE bt.transaction_id=t.id AND (b.source_format='generic_ledger' OR b.source_format GLOB 'history_*'))";
    let mut theirs = match kind {
        Some(_) => stored(conn, FROM_TABLES, profile)?,
        None => stored(conn, "t.profile_id=?", profile)?,
    };
    let mut found = BTreeMap::new();
    if theirs.is_empty() {
        return Ok(found);
    }
    let mut ours = Vec::new();
    let mut names = BTreeMap::new();
    let mut histories = BTreeMap::new();
    // The very row of a table that was imported before answers for itself: in
    // its own wallet the import finds it, in another one it is told already,
    // however its columns were read.
    let mut marks = BTreeMap::<String, Vec<(String, String)>>::new();
    let mut movements_by_id = BTreeMap::new();
    if kind.is_none() {
        for row in &theirs {
            movements_by_id.insert(&row.id, &row.movement);
        }
        let wallets: BTreeSet<&String> = theirs.iter().map(|row| &row.wallet).collect();
        for wallet in wallets {
            for (mark, ids) in table_match::same_source_rows(conn, wallet)? {
                let rows = marks.entry(mark).or_default();
                rows.extend(ids.into_iter().map(|id| (wallet.clone(), id)));
            }
        }
        for rows in marks.values_mut() {
            rows.sort_by_key(|(wallet, _)| wallet == own);
        }
    }
    let mut answered = BTreeSet::new();
    for (at, fields) in records {
        let row = table_match::source_key(fields).and_then(|mark| marks.get_mut(&mark)?.pop());
        if let Some((wallet, id)) = row {
            answered.insert(id.clone());
            if wallet != own {
                // A remapping of the same cells may still need review, but a
                // different asset or direction must never displace this row.
                let matches = movements_by_id.get(&id).is_some_and(|prior| {
                    prior.asset == string(fields, "asset")
                        && prior.direction == string(fields, "direction")
                });
                found.insert(
                    *at,
                    Told {
                        wallet,
                        repeats: if matches { vec![id] } else { Vec::new() },
                        reason: if matches { REPEATS } else { OTHER_AMOUNT },
                        same_withdrawal: false,
                        swap: false,
                    },
                );
            }
            continue;
        }
        if let Some(movement) = movement(fields)? {
            let account = string(fields, "counterparty");
            let named = kind.and_then(exchange).or_else(|| exchange(&account));
            if kind.is_none() {
                let venue = HistoryVenue::of(fields);
                let reference = Reference::of(fields);
                if venue.is_some() || reference.is_some() {
                    histories.insert(*at, (reference, venue));
                }
            }
            names.insert(*at, named);
            ours.push((*at, movement));
        }
    }
    theirs.retain(|row| !answered.contains(&row.id));
    let mut back = [Lookup::default(), Lookup::default()];
    for (index, (_, movement)) in ours.iter().enumerate() {
        back[0].add(index, movement);
    }
    for (index, row) in theirs.iter().enumerate() {
        back[1].add(index, &row.movement);
    }
    // Coins bought in an account and sent on, or that pass through a wallet,
    // are told by both ends of the way: the account that also has the other
    // direction explains them, and they are no repeat.
    let passed_here = |movement: &Movement| {
        let others = back[0].near(movement, opposite(&movement.direction));
        (others.into_iter().map(|i| &ours[i].1)).any(|o| o.transfer && o.fits(movement))
    };
    let passed_there = |movement: &Movement, wallet: &str| {
        let others = back[1].near(movement, opposite(&movement.direction));
        (others.into_iter().map(|i| &theirs[i]))
            .any(|o| o.wallet == wallet && o.movement.transfer && o.movement.fits(movement))
    };
    let pairs = pair_up(&ours, &theirs, |at, movement, other| {
        let their = &theirs[other];
        if let Some((id, venue)) = histories.get(&at) {
            if HistoryVenue::distinct(venue.as_ref(), their.venue.as_ref())
                || Reference::distinct(id.as_ref(), their.history_id.as_ref())
            {
                return false;
            }
        }
        match (movement.transfer, their.movement.transfer) {
            (false, false) => !apart(names[&at], their.exchange),
            (false, true) => !passed_here(movement),
            (true, false) => !passed_there(&their.movement, &their.wallet),
            (true, true) => passed_here(movement) == passed_there(&their.movement, &their.wallet),
        }
    })?;
    for (at, (_, repeats)) in pairs {
        found.insert(at, told_by(&theirs, repeats));
    }
    Ok(found)
}

/// The rows of an account's own export or sync that a tax tool told before.
/// Sources disagree on clocks, fees, decimals and ids. A named account
/// prevents a later full-file refresh, but does not prove complete coverage.
fn told_by_tools(
    conn: &Connection,
    profile: &str,
    kind: &str,
    records: &[(usize, &Fields)],
) -> Result<Heard, AppError> {
    if tools(conn, profile)?.is_empty() {
        return Ok(Heard::default());
    }
    let mut found = BTreeMap::new();
    let own = exchange(kind);
    let kinds = "t.profile_id=? AND w.kind IN ('cointracking','blockpit')";
    let mut theirs = stored(conn, kinds, profile)?;
    theirs.retain(|row| one_account(exchange(&row.account), own));
    let ours = movements(records)?;
    let mut back = [Lookup::default(), Lookup::default()];
    for (index, (_, movement)) in ours.iter().enumerate() {
        back[0].add(index, movement);
    }
    for (index, row) in theirs.iter().enumerate() {
        back[1].add(index, &row.movement);
    }
    // Coins that arrived in another account of the tool and left it the same
    // day only passed through it, unless they did so here as well.
    let passed_on = |movement: &Movement, other: usize| {
        let way = opposite(&movement.direction);
        let returns = |other: &Movement| other.transfer && other.fits(movement);
        let account = &theirs[other].account;
        movement.transfer
            && theirs[other].movement.transfer
            && (back[1].near(movement, way).into_iter())
                .any(|i| theirs[i].account == *account && returns(&theirs[i].movement))
            && !(back[0].near(movement, way).into_iter()).any(|i| returns(&ours[i].1))
    };
    let mut candidates = BTreeMap::<usize, usize>::new();
    let mut uses = vec![0; theirs.len()];
    let pairs = pair_up(&ours, &theirs, |at, movement, other| {
        if passed_on(movement, other) {
            return false;
        }
        *candidates.entry(at).or_default() += 1;
        uses[other] += 1;
        true
    })?;
    let fields: BTreeMap<_, _> = records.iter().copied().collect();
    for (at, (apart, repeats)) in pairs {
        let index = repeats[0];
        let row = &theirs[index];
        let mut told = told_by(&theirs, repeats);
        told.same_withdrawal = apart == 0
            && candidates[&at] == 1
            && uses[index] == 1
            && own.is_some()
            && exchange(&row.account) == own
            && row.withdrawal.is_some()
            && row.withdrawal == withdrawal(fields[&at])
            && (row.reference.is_empty() || row.reference == string(fields[&at], "external_id"));
        found.insert(at, told);
    }
    // A real amount conflict at the same instant still needs a decision,
    // including on API syncs, where the file planner's Claims are absent.
    let mut instants = BTreeMap::new();
    let mut tools: BTreeSet<_> = found.values().map(|told| told.wallet.clone()).collect();
    for (index, row) in theirs.iter().enumerate() {
        if own.is_some() && exchange(&row.account) == own {
            tools.insert(row.wallet.clone());
            let m = &row.movement;
            instants
                .entry((m.at, &m.asset, &m.direction))
                .or_insert_with(Vec::new)
                .push(index);
        }
    }
    let mut remaining = MAX_PAIRS;
    for (at, m) in &ours {
        if found.contains_key(at) {
            continue;
        }
        if let Some(indices) = instants.get(&(m.at, &m.asset, &m.direction)) {
            let mut conflicts = Vec::new();
            for &idx in indices {
                remaining = remaining.checked_sub(1).ok_or_else(comparison_limit)?;
                if !m.fits(&theirs[idx].movement) && !passed_on(m, idx) {
                    conflicts.push(idx);
                }
            }
            if !conflicts.is_empty() {
                let mut conflict = told_by(&theirs, conflicts);
                conflict.reason = OTHER_AMOUNT;
                found.insert(*at, conflict);
            }
        }
    }
    Ok(Heard { rows: found, tools })
}

fn told_by(theirs: &[Theirs], repeats: Vec<usize>) -> Told {
    let first = &theirs[repeats[0]];
    Told {
        wallet: first.wallet.clone(),
        repeats: repeats.iter().map(|&i| theirs[i].id.clone()).collect(),
        reason: REPEATS,
        same_withdrawal: false,
        swap: first.swap,
    }
}

/// The rows of a tax tool's file that its own wallet has at another time of
/// that day, for the same account: the tool was given another clock. A row the
/// file repeats as it was speaks for itself.
pub(super) fn shifted(
    conn: &Connection,
    wallet: &str,
    records: &[(usize, &Fields)],
) -> Result<BTreeMap<usize, Told>, AppError> {
    let theirs = stored(conn, "t.wallet_id=?", wallet)?;
    let accounts: BTreeMap<usize, String> = (records.iter())
        .map(|(at, fields)| (*at, plain(&string(fields, "counterparty"))))
        .collect();
    let names: Vec<String> = theirs.iter().map(|row| plain(&row.account)).collect();
    let pairs = pair_up(&movements(records)?, &theirs, |at, _, other| {
        same_name(&accounts[&at], &names[other])
    })?;
    let moved = pairs.into_iter().filter(|(_, (apart, _))| *apart > 0);
    Ok(moved
        .map(|(at, (_, repeats))| (at, told_by(&theirs, repeats)))
        .collect())
}

/// Half a swap is a sale or purchase that never happened, and excluded legs
/// cannot be paired. So a swap is never held: it stays out with its fee if the
/// book has one of its legs or a tax tool told both. One that only may be in
/// the book is returned, to be left out by name.
pub(super) fn settle_swaps<T>(
    rows: &[csv::Row],
    records: &[(usize, &Fields)],
    out: &mut BTreeMap<usize, String>,
    held: &mut BTreeMap<usize, T>,
    told: &BTreeMap<usize, Told>,
) -> BTreeSet<usize> {
    let mut swaps = BTreeMap::<String, Vec<usize>>::new();
    // A fee in a third asset is a row of its own, named after its swap.
    let mut stems = BTreeMap::<String, String>::new();
    for (at, fields) in records {
        let reference = text(&rows[*at].data, "swap_ref");
        if reference.is_empty() {
            continue;
        }
        let id = string(fields, "external_id");
        let stem = id.strip_suffix(":in").or(id.strip_suffix(":out"));
        for stem in [stem.unwrap_or(&id), &reference] {
            stems.insert(stem.to_owned(), reference.clone());
        }
        swaps.entry(reference).or_default().push(*at);
    }
    for (at, fields) in records {
        if string(fields, "kind") != "fee" || swaps.is_empty() {
            continue;
        }
        let id = string(fields, "external_id");
        let reference = text(&rows[*at].data, "fee_for_swap");
        let swap = if reference.is_empty() {
            id.rfind(":fee")
                .and_then(|end| stems.get(&id[..end]))
                .map(String::as_str)
        } else {
            Some(reference.as_str())
        };
        if let Some(legs) = swap.and_then(|swap| swaps.get_mut(swap)) {
            legs.push(*at);
        }
    }
    let mut unclear = BTreeSet::new();
    for legs in swaps.into_values() {
        let whole = |at: &usize| {
            told.get(at)
                .filter(|told| told.swap && told.reason == REPEATS)
                .map(|told| &told.wallet)
        };
        // The two assets come first, the fee after them.
        let both: Option<Vec<_>> = legs.iter().take(2).map(whole).collect();
        let holder = (legs.iter().find_map(|at| out.get(at)))
            .or_else(|| both.and_then(|both| both.first().copied()))
            .cloned();
        if holder.is_none() && !legs.iter().any(|at| held.contains_key(at)) {
            continue;
        }
        for at in legs {
            held.remove(&at);
            match &holder {
                Some(holder) => drop(out.entry(at).or_insert_with(|| holder.clone())),
                None => drop(unclear.insert(at)),
            }
        }
    }
    unclear
}

/// Stops these wallets, if a tax tool's, from reading their saved file again:
/// it would bring the told rows whole.
pub(super) fn stop_reading(conn: &Connection, wallet: &str) -> Result<(), AppError> {
    conn.execute(
        "UPDATE wallets SET config_json=json_remove(config_json,'$.source_file','$.source_format')
         WHERE id=? AND kind IN ('cointracking','blockpit') AND json_valid(config_json)
           AND COALESCE(json_extract(config_json,'$.source_file'),'')<>''",
        [wallet],
    )
    .map_err(database_error)?;
    Ok(())
}

/// What a tax tool told of an exchange's API history, in rows.
#[derive(Default)]
pub(in crate::file_import) struct Synced {
    /// Stored for review.
    pub held: i64,
    /// Swaps and exact withdrawals the tool has, which stay out.
    pub out: i64,
    /// Swaps that may be in it, left out.
    pub unclear: i64,
}

/// The same rule for an exchange's API sync into `wallet`. Rows the wallet has
/// already are left alone, whatever the user said of them.
pub(in crate::file_import) fn settle_sync(
    conn: &Connection,
    profile: &str,
    wallet: &str,
    kind: &str,
    rows: &mut Vec<csv::Row>,
    records: &mut Vec<Record>,
) -> Result<Synced, AppError> {
    let fields: Vec<_> = (records.iter().map(|record| &record.fields))
        .enumerate()
        .collect();
    let Heard {
        rows: mut told,
        tools: speaking,
    } = told(conn, profile, Some(kind), wallet, &fields)?;
    if speaking.is_empty() {
        return Ok(Synced::default());
    }
    let mut news = false;
    for (at, record) in records.iter().enumerate() {
        if lookup(conn, wallet, record, &fingerprint(wallet, record))?.is_some() {
            told.remove(&at);
        } else {
            news = true;
        }
    }
    if news {
        for tool in &speaking {
            stop_reading(conn, tool)?;
        }
    }
    if told.is_empty() {
        return Ok(Synced::default());
    }
    let mut out = BTreeMap::new();
    told.retain(|&at, row| {
        if row.same_withdrawal {
            out.insert(at, row.wallet.clone());
        }
        !row.same_withdrawal
    });
    let mut held: BTreeMap<usize, ()> = told.keys().map(|at| (*at, ())).collect();
    let unclear = settle_swaps(rows, &fields, &mut out, &mut held, &told);
    let tools = tools(conn, profile)?;
    for at in held.keys() {
        let told = told.remove(at).expect("a told row");
        records[*at].hold = Some(match tools.get(&told.wallet).map(String::as_str) {
            Some("blockpit") => "blockpit",
            Some(_) => "cointracking",
            None => TABLE,
        });
        // The tool tag replaces the reason on sync. Only real repeat links
        // can authorize setting aside another row when this one is included.
        records[*at].repeats = if told.reason == REPEATS {
            told.repeats
        } else {
            Vec::new()
        };
    }
    let kept = |at: &mut usize| {
        *at += 1;
        !out.contains_key(&(*at - 1)) && !unclear.contains(&(*at - 1))
    };
    let (mut row, mut record) = (0, 0);
    rows.retain(|_| kept(&mut row));
    records.retain(|_| kept(&mut record));
    Ok(Synced {
        held: held.len() as i64,
        out: out.len() as i64,
        unclear: unclear.len() as i64,
    })
}

/// Why a sync holds a row that a matched table has too.
const TABLE: &str = "table";

fn tool_name(kind: &str) -> &'static str {
    match kind {
        "blockpit" => "Blockpit",
        TABLE => "an imported table",
        _ => "CoinTracking",
    }
}

/// The tags of a row a sync holds because a tax tool has it too.
pub(in crate::file_import) fn tool_tags(hold: &str) -> Option<[(String, String); 2]> {
    ["blockpit", "cointracking", TABLE]
        .contains(&hold)
        .then(|| {
            [
                (REVIEW_TAG.into(), "Import review".into()),
                (
                    format!("{REVIEW_TAG}-{hold}"),
                    format!("Also in {}", tool_name(hold)),
                ),
            ]
        })
}
