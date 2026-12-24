//! What a tax tool's export adds to a book. The tool lists every account of
//! the taxpayer, so most of it can be in the book from the accounts' own
//! exports. An account is taken whole or not at all: one shared movement, or
//! a wallet of its name, keeps all its rows out. Nothing is merged by guess.
use super::super::{
    csv, database_error, fingerprint, integer_or_zero, lookup, query_fields, reviewed, string,
    Fields, Record,
};
use super::claims::whole_swaps;
use super::{Normal, REVIEW_TAG};
use kassiber_envelope::AppError;
use kassiber_store::rusqlite::Connection;
use std::collections::{BTreeMap, BTreeSet};

/// A day, and two hours for clocks that do not agree, as the comparison of
/// such an export with the book uses.
const WINDOW: i64 = 26 * 3_600_000_000;
/// How far two clocks may disagree on what came first.
const CLOCKS: i64 = 2 * 3_600_000_000;
const DAY: i64 = 24 * 3_600_000_000;

type Slot = (String, String, i64);

struct Movement {
    at: i64,
    asset: String,
    direction: String,
    /// The quantity with and without its fee; exports disagree on it.
    amounts: [i64; 2],
    transfer: bool,
}

impl Movement {
    fn of(fields: &Fields) -> Result<Option<Self>, AppError> {
        let number = |key| integer_or_zero(fields.get(key));
        let (amount, fee) = (number("amount"), number("fee"));
        let direction = string(fields, "direction");
        let amounts = if direction == "outbound" && number("amount_includes_fee") == 0 {
            [amount, amount.saturating_add(fee)]
        } else {
            [amount, amount.saturating_sub(fee)]
        };
        let Some(at) = crate::time::instant(&string(fields, "occurred_at"))? else {
            return Ok(None);
        };
        Ok(Some(Self {
            at,
            asset: string(fields, "asset"),
            direction,
            amounts,
            transfer: matches!(
                string(fields, "kind").as_str(),
                "" | "deposit" | "withdrawal"
            ),
        }))
    }

    fn slot(&self, amount: i64) -> Slot {
        let whole = amount.div_euclid(1000);
        (self.asset.clone(), self.direction.clone(), whole)
    }

    /// To under the eighth decimal, the last one a tax tool writes.
    fn fits(&self, other: &Self) -> bool {
        (self.at - other.at).abs() <= WINDOW
            && self.amounts.iter().any(|a| {
                let mut others = other.amounts.iter();
                *a > 0 && others.any(|b| *b > 0 && (a - b).abs() < 1000)
            })
    }
}

/// Movements by asset, direction and whole satoshis.
#[derive(Default)]
struct Lookup(BTreeMap<Slot, BTreeSet<usize>>);

impl Lookup {
    fn add(&mut self, index: usize, movement: &Movement) {
        for amount in movement.amounts {
            let slot = movement.slot(amount);
            self.0.entry(slot).or_default().insert(index);
        }
    }

    fn near(&self, movement: &Movement, direction: &str) -> BTreeSet<usize> {
        let mut found = BTreeSet::new();
        for amount in movement.amounts {
            let (asset, _, whole) = movement.slot(amount);
            for whole in whole - 1..=whole + 1 {
                let slot = (asset.clone(), direction.to_owned(), whole);
                found.extend(self.0.get(&slot).into_iter().flatten());
            }
        }
        found
    }
}

fn plain(name: &str) -> String {
    let letters = name.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

/// "Kraken" and "Kraken Pro" can be one account. "Bitcoin" and "Bitcoin.de"
/// only share a common word.
fn same_name(a: &str, b: &str) -> bool {
    let start = if a.len() < b.len() { a } else { b };
    a == b && !a.is_empty()
        || start.len() >= 4
            && !matches!(start, "bitcoin" | "wallet" | "crypto")
            && (a.starts_with(b) || b.starts_with(a))
}

/// The exchange an account's or a wallet kind's name stands for, if any.
fn exchange(name: &str) -> Option<&'static str> {
    use kassiber_custody::interpretation::platforms::KINDS;
    let name = plain(name);
    KINDS.iter().copied().find(|kind| same_name(&name, kind))
}

/// Two different exchanges never hold one account, whatever their rows say.
fn apart(a: Option<&str>, b: Option<&str>) -> bool {
    a.is_some() && b.is_some() && a != b
}

fn opposite(direction: &str) -> &'static str {
    if direction == "inbound" {
        "outbound"
    } else {
        "inbound"
    }
}

/// A provider's own number, long enough not to be a coincidence.
fn reference(raw: &str) -> Option<String> {
    let id = raw.trim().to_lowercase();
    (id.len() >= 8).then_some(id)
}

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
}

impl Book {
    /// All but the tool's own wallet: its rows are what the tool said before.
    /// A row held for review counts nothing, so it holds no account either;
    /// one the user excluded was in the book and keeps its account out.
    fn load(conn: &Connection, profile: &str, own: &str) -> Result<Self, AppError> {
        let mut book = Self {
            rows: Vec::new(),
            amounts: Lookup::default(),
            instants: BTreeMap::new(),
            references: BTreeMap::new(),
            names: BTreeMap::new(),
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
             ORDER BY t.occurred_at,t.id",
            (profile, own),
        )?;
        for fields in &rows {
            let wallet = string(fields, "wallet_id");
            let kind = string(fields, "wallet_kind");
            let mut names = vec![plain(&string(fields, "wallet_label")), plain(&kind)];
            let account = string(fields, "counterparty");
            let tool = matches!(kind.as_str(), "cointracking" | "blockpit");
            let exchange = exchange(if tool { &account } else { &kind });
            if tool {
                names.push(plain(&account));
            }
            for name in names {
                book.names.entry(name).or_insert_with(|| wallet.clone());
            }
            let Some(movement) = Movement::of(fields)? else {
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
    /// Each with the wallets that hold it.
    accounts: BTreeMap<String, BTreeSet<String>>,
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
            if let Some(movement) = Movement::of(fields)? {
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
    ) -> Result<Known, AppError> {
        let book = Book::load(conn, profile, own)?;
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
                let same = (line.id.as_ref())
                    .and_then(|id| {
                        let key = (id.clone(), asset.clone(), direction.clone());
                        book.references.get(&key)?.iter().find(|i| one(i))
                    })
                    .or_else(|| {
                        let key = (movement.at, asset.clone(), direction.clone());
                        book.instants.get(&key)?.iter().find(|i| one(i))
                    });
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
                let near = book.amounts.near(movement, direction).into_iter();
                let near: Vec<usize> = near
                    .filter(|&i| {
                        let booked = &book.rows[i].movement;
                        one(&i)
                            && movement.fits(booked)
                            && if movement.transfer {
                                own(movement) || !passed_on(i)
                            } else {
                                !booked.transfer || !own(booked)
                            }
                    })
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
                known.accounts.insert(account.clone(), shared);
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

/// The rows of an account's own export or sync that a tax tool told before, by
/// their time and amount: sources disagree on clocks, fees and ids. Each row of
/// the tool answers for one. Returns the row and the tool's wallet.
pub(super) fn told(
    conn: &Connection,
    profile: &str,
    kind: &str,
    records: &[(usize, &Fields)],
) -> Result<BTreeMap<usize, String>, AppError> {
    if tools(conn, profile)?.is_empty() {
        return Ok(BTreeMap::new());
    }
    let rows = query_fields(
        conn,
        "SELECT t.wallet_id,t.occurred_at,t.direction,t.asset,t.amount,t.fee,
                t.amount_includes_fee,t.kind,t.counterparty
         FROM transactions t JOIN wallets w ON w.id=t.wallet_id
         WHERE t.profile_id=?1 AND w.kind IN ('cointracking','blockpit')
           AND COALESCE(t.excluded,0)=0 ORDER BY t.occurred_at,t.id",
        [profile],
    )?;
    // A wallet's own history is no exchange's: coins that only pass through it
    // arrive at the exchange with the same amount.
    let own = exchange(kind).or(Some("wallet"));
    let mut tool = Vec::new();
    let mut amounts = Lookup::default();
    for fields in &rows {
        let account = string(fields, "counterparty");
        if apart(exchange(&account), own) {
            continue;
        }
        if let Some(movement) = Movement::of(fields)? {
            amounts.add(tool.len(), &movement);
            tool.push((movement, string(fields, "wallet_id"), account));
        }
    }
    let mut found = BTreeMap::new();
    if tool.is_empty() {
        return Ok(found);
    }
    let mut open: Vec<(usize, Movement)> = Vec::new();
    for (at, fields) in records {
        if let Some(movement) = Movement::of(fields)? {
            open.push((*at, movement));
        }
    }
    // Coins that arrived in another account of the tool and left it the same
    // day only passed through it, unless they did so here as well.
    let mut here = Lookup::default();
    for (index, (_, movement)) in open.iter().enumerate() {
        here.add(index, movement);
    }
    let passed_on = |movement: &Movement, other: usize| {
        let back = opposite(&movement.direction);
        let returns = |other: &Movement| other.transfer && other.fits(movement);
        movement.transfer
            && tool[other].0.transfer
            && (amounts.near(movement, back).into_iter())
                .any(|i| tool[i].2 == tool[other].2 && returns(&tool[i].0))
            && !(here.near(movement, back).into_iter()).any(|i| returns(&open[i].1))
    };
    // The closest pairs first, so that a repeated amount meets its own row.
    let mut pairs = Vec::new();
    for (index, (_, movement)) in open.iter().enumerate() {
        for other in amounts.near(movement, &movement.direction) {
            let apart = (movement.at - tool[other].0.at).abs();
            if movement.fits(&tool[other].0) && !passed_on(movement, other) {
                pairs.push((apart, index, other));
            }
        }
    }
    pairs.sort_unstable();
    let mut taken = BTreeSet::new();
    for (_, index, other) in pairs {
        let at = open[index].0;
        if !found.contains_key(&at) && taken.insert(other) {
            found.insert(at, tool[other].1.clone());
        }
    }
    Ok(found)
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

/// What a tax tool told of an exchange's API history.
#[derive(Default)]
pub(in crate::file_import) struct Synced {
    /// Rows stored for review.
    pub held: i64,
    /// Rows of whole swaps that stay out.
    pub out: i64,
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
    let fields: Vec<_> = records
        .iter()
        .map(|record| &record.fields)
        .enumerate()
        .collect();
    let mut told = told(conn, profile, kind, &fields)?;
    for at in told.keys().copied().collect::<Vec<_>>() {
        let record = &records[at];
        if lookup(conn, wallet, record, &fingerprint(wallet, record))?.is_some() {
            told.remove(&at);
        }
    }
    if told.is_empty() {
        return Ok(Synced::default());
    }
    let tools = tools(conn, profile)?;
    let mut out = BTreeMap::new();
    let mut held: BTreeSet<usize> = told.keys().copied().collect();
    if !whole_swaps(rows, &fields, &mut out, &mut held, &told) {
        let kinds: BTreeSet<_> = told.values().filter_map(|id| tools.get(id)).collect();
        let tool = kinds.first().map_or("tax tool", |kind| tool_name(kind));
        return Err(AppError::new(
            "tax_tool_swap_differs",
            format!("{tool} has one side of a swap in this history with the other side different"),
        )
        .with_hint("Nothing was stored. Remove the swap from the tax tool's source, or roll back its import, then sync again."));
    }
    for wallet in told.values().collect::<BTreeSet<_>>() {
        stop_reading(conn, wallet)?;
    }
    for at in &held {
        let kind = told.get(at).and_then(|id| tools.get(id));
        records[*at].hold = kind.map(|kind| match kind.as_str() {
            "blockpit" => "blockpit",
            _ => "cointracking",
        });
    }
    let kept = |at: &mut usize| {
        *at += 1;
        !out.contains_key(&(*at - 1))
    };
    let (mut row, mut record) = (0, 0);
    rows.retain(|_| kept(&mut row));
    records.retain(|_| kept(&mut record));
    Ok(Synced {
        held: held.len() as i64,
        out: out.len() as i64,
    })
}

fn tool_name(kind: &str) -> &'static str {
    if kind == "blockpit" {
        "Blockpit"
    } else {
        "CoinTracking"
    }
}

/// The tags of a row a sync holds because a tax tool has it too.
pub(in crate::file_import) fn tool_tags(hold: &str) -> Option<[(String, String); 2]> {
    ["blockpit", "cointracking"].contains(&hold).then(|| {
        [
            (REVIEW_TAG.into(), "Import review".into()),
            (
                format!("{REVIEW_TAG}-{hold}"),
                format!("Also in {}", tool_name(hold)),
            ),
        ]
    })
}

#[test]
fn a_common_word_is_no_account_name() {
    for (a, b, same) in [
        ("Kraken", "kraken", true),
        ("Kraken Pro", "Kraken", true),
        ("Bitcoin.de", "Bitcoin", false),
        ("Ledger", "", false),
        ("BTC", "BTCPay", false),
    ] {
        assert_eq!(same_name(&plain(a), &plain(b)), same, "{a} {b}");
        assert_eq!(same_name(&plain(b), &plain(a)), same, "{b} {a}");
    }
    for (account, kind, differ) in [
        ("Kraken Pro", "bitstamp", true),
        ("Kraken Pro", "kraken", false),
        ("My first account", "kraken", false),
        ("Bitcoin.de", "bitcoinde", false),
    ] {
        assert_eq!(
            apart(exchange(account), exchange(kind)),
            differ,
            "{account}"
        );
    }
}
