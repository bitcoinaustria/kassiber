//! Which Bitcoin movement may belong to a bank payment? For trades between
//! two people that left no export. The comparison is advisory: it reads the
//! book once, saves nothing and proves neither a trade nor an owner. Only
//! [`book`], inside an approved review, records one.
//!
//! A booked payment has no record of its own. The price it wrote on the
//! transaction is the booking: while that price stands the payment is taken,
//! and once it is undone, replaced or gone the payment is free again.
use super::{fiat, invalid, iso_date, matching, store, Money, Result};
use crate::documents::text;
use crate::local_price::{self, premium, ratio, rounded, units};
use crate::metadata::{self, GroupedUpdate, PricingUpdate};
use crate::sql::{error, rows, Scope};
use kassiber_custody::{codec, components::review, interpretation};
use kassiber_envelope::{dict, get, s, set, AppError};
use kassiber_pydecimal::{Context, Decimal, Rounding};
use kassiber_pyjson::Value;
use kassiber_store::rusqlite::{params, Connection};
use std::collections::{BTreeMap, BTreeSet};

/// `pricing_method` of a price that a booked payment wrote.
pub const BOOKED: &str = "p2p_payment";
/// Payments with a possible trade on one page of a statement: as many as one
/// review books. Payments read for a page that finds fewer.
const MAX_LISTED: usize = 50;
const MAX_READ: usize = 1000;
/// Days between a payment and its trade, unless the request says otherwise.
const DAYS: i64 = 3;
/// Payments one request may name.
const MAX_PAYMENTS: usize = 250;
/// Movements one window may hold before it says nothing useful any more.
const MAX_MOVEMENTS: usize = 200;

/// One bank payment. Negative left the account, so it bought bitcoin.
#[derive(Clone)]
struct Payment {
    amount: Money,
    currency: String,
    booking_date: String,
    line_id: Option<String>,
}

impl Payment {
    fn parse(fields: &Value, line_id: Option<String>) -> Result<Self> {
        let amount = Money::parse(text(fields, "amount"))
            .filter(|amount| !amount.is_zero())
            .ok_or_else(|| invalid("A payment needs a signed decimal amount other than zero"))?;
        Ok(Self {
            amount,
            currency: fiat(text(fields, "currency"), "Payment")?,
            booking_date: day(text(fields, "booking_date"))
                .ok_or_else(|| invalid("A payment needs a booking_date as YYYY-MM-DD"))?,
            line_id,
        })
    }

    fn line(conn: &Connection, scope: &Scope<'_>, id: &str) -> Result<Option<Value>> {
        if !store::tables_present(conn)? {
            return Ok(None);
        }
        let found = rows(
            conn,
            "SELECT amount,currency,booking_date FROM bank_statement_lines
             WHERE profile_id=? AND id=?",
            [scope.profile_id, id],
        )?;
        Ok(found.into_iter().next())
    }

    fn stored(conn: &Connection, scope: &Scope<'_>, id: &str) -> Result<Self> {
        let line = Self::line(conn, scope, id)?
            .ok_or_else(|| AppError::new("not_found", "Bank line not found in this book"))?;
        Self::parse(&line, Some(id.to_owned()))
    }

    fn buys(&self) -> bool {
        self.amount.is_negative()
    }

    /// The same money at about the same time: a mix-up is possible.
    fn resembles(&self, other: &Payment, days: i64) -> bool {
        self.amount == other.amount
            && self.currency == other.currency
            && near(&self.booking_date, &other.booking_date, days)
    }

    fn facts(&self) -> (String, String, String) {
        let day = self.booking_date.clone();
        (day, self.amount.canonical(), self.currency.clone())
    }

    /// Whether both may be one payment. Two stored lines are two payments.
    fn may_be(&self, other: &Payment, days: i64) -> bool {
        match (&self.line_id, &other.line_id) {
            (Some(own), Some(other)) => own == other,
            _ => self.resembles(other, days),
        }
    }

    /// The evidence reference a booking writes beside its price. It names the
    /// whole payment, because the value and the rate can change on their own.
    fn reference(&self) -> String {
        let line = self.line_id.as_ref().map(|line| format!(" line {line}"));
        format!(
            "Bank payment {} {} {}{}",
            self.booking_date,
            self.amount.canonical(),
            self.currency,
            line.unwrap_or_default()
        )
    }

    /// The payment such a reference names. Its line is an identity only while
    /// it is stored: the same file gets new lines after a rollback.
    fn referenced(conn: &Connection, scope: &Scope<'_>, raw: &str) -> Result<Option<Self>> {
        let words: Vec<_> = raw.split(' ').collect();
        let ["Bank", "payment", date, amount, currency, line @ ..] = &words[..] else {
            return Ok(None);
        };
        let Some(amount) = Money::parse(amount) else {
            return Ok(None);
        };
        let line_id = match line {
            ["line", id] if Self::line(conn, scope, id)?.is_some() => Some((*id).to_owned()),
            _ => None,
        };
        Ok(Some(Self {
            amount,
            currency: (*currency).to_owned(),
            booking_date: (*date).to_owned(),
            line_id,
        }))
    }

    /// The payments whose bookings are in effect, except the one on `without`.
    fn booked(conn: &Connection, scope: &Scope<'_>, without: &str) -> Result<Vec<Self>> {
        // A wallet that exists twice can state one booking on both copies.
        let found = rows(
            conn,
            "SELECT pricing_external_ref AS reference FROM transactions
             WHERE profile_id=? AND pricing_method=? AND id<>?
             GROUP BY coalesce(nullif(external_id,''),id),pricing_external_ref",
            [scope.profile_id, BOOKED, without],
        )?;
        let named = found
            .iter()
            .map(|row| Self::referenced(conn, scope, text(row, "reference")));
        named.filter_map(Result::transpose).collect()
    }

    /// A request names a stored line by its ID alone.
    fn renamed(shown: &Value) -> Value {
        if text(shown, "line_id").is_empty() {
            shown.clone()
        } else {
            dict([("line_id", field(shown, "line_id"))])
        }
    }

    fn to_value(&self) -> Value {
        dict([
            ("amount", s(self.amount.canonical())),
            ("currency", s(self.currency.as_str())),
            ("booking_date", s(self.booking_date.as_str())),
            ("line_id", self.line_id.as_deref().map_or(Value::Null, s)),
        ])
    }
}

fn near(a: &str, b: &str, days: i64) -> bool {
    matching::day_number(a)
        .zip(matching::day_number(b))
        .is_some_and(|(a, b)| (a - b).abs() <= days)
}

/// Days between the booking and the movement, either way.
fn days(args: &Value) -> Result<i64> {
    match get(args, "days") {
        None | Some(Value::Null) => Ok(DAYS),
        Some(Value::Int(n)) if (0.into()..=31.into()).contains(n) => {
            Ok(i64::try_from(n.clone()).expect("bounded days"))
        }
        _ => Err(invalid("days must be a whole number from 0 to 31")),
    }
}

fn day(raw: &str) -> Option<String> {
    let (year, rest) = raw.split_once('-')?;
    let (month, day) = rest.split_once('-')?;
    iso_date(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?).filter(|d| d == raw)
}

/// A payment by its stored line, or by its own facts.
enum Named {
    Line(String),
    Typed(Payment),
}

pub struct Request {
    payments: Vec<Named>,
    days: i64,
}

impl Request {
    pub(super) fn from_args(args: &Value) -> Result<Self> {
        let days = days(args)?;
        let Some(Value::List(items)) = get(args, "payments") else {
            return Err(invalid("Name the payments to compare"));
        };
        if !(1..=MAX_PAYMENTS).contains(&items.len()) {
            return Err(invalid(format!("Name 1 to {MAX_PAYMENTS} payments")));
        }
        let mut lines = BTreeSet::new();
        let payments = items
            .iter()
            .map(|item| {
                let Value::Dict(fields) = item else {
                    return Err(invalid("Each payment must be an object"));
                };
                match text(item, "line_id").trim() {
                    "" => Ok(Named::Typed(Payment::parse(item, None)?)),
                    _ if fields.len() != 1 => Err(invalid(
                        "Name a payment by line_id alone or by its own facts",
                    )),
                    id if !lines.insert(id.to_owned()) => {
                        Err(invalid("Name each bank line only once"))
                    }
                    id => Ok(Named::Line(id.to_owned())),
                }
            })
            .collect::<Result<_>>()?;
        Ok(Self { payments, days })
    }
}

/// A booking in effect, and the stored bank line it uses up.
struct Booked {
    payment: Payment,
    line: Option<String>,
}

/// Which listed payment each booking is: the same stored line, otherwise one
/// payment of the same day, amount and currency. Each counts once, and none
/// of the `taken` ones.
fn used_up(
    booked: &[Booked],
    listed: &[Payment],
    mut taken: BTreeSet<usize>,
) -> Vec<Option<usize>> {
    let same_line = |b: &Booked| {
        let at = || listed.iter().position(|p| p.line_id == b.line);
        b.line.as_ref().and_then(|_| at())
    };
    let mut found: Vec<_> = booked.iter().map(same_line).collect();
    taken.extend(found.iter().flatten());
    for (b, found) in booked.iter().zip(&mut found) {
        if found.is_none() {
            *found = (0..listed.len()).find(|i| {
                let two_lines = b.line.is_some() && listed[*i].line_id.is_some();
                !taken.contains(i) && !two_lines && b.payment.resembles(&listed[*i], 0)
            });
            taken.extend(*found);
        }
    }
    found
}

/// What the whole request shares, read once.
struct Book {
    version: i64,
    currency: String,
    decisions: matching::Decisions,
    /// Lines an accepted decision uses, also when its transaction changed or
    /// left the book since, and lines of booked payments.
    used_lines: BTreeSet<String>,
    booked: Vec<Booked>,
    escrow: BTreeSet<String>,
    prices: local_price::Cache,
}

impl Book {
    fn load(conn: &Connection, scope: &Scope<'_>) -> Result<Self> {
        let (version, currency) = conn
            .query_row(
                "SELECT journal_input_version,upper(fiat_currency) FROM profiles
                 WHERE id=? AND workspace_id=?",
                [scope.profile_id, scope.workspace_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(error)?;
        let mut booked: Vec<_> = Payment::booked(conn, scope, "")?
            .into_iter()
            .map(|payment| Booked {
                line: payment.line_id.clone(),
                payment,
            })
            .collect();
        let mut used_lines: BTreeSet<_> = booked.iter().filter_map(|b| b.line.clone()).collect();
        if store::tables_present(conn)? {
            for row in rows(
                conn,
                "SELECT line_id FROM bank_statement_line_decisions
                 WHERE profile_id=? AND state='accepted'",
                [scope.profile_id],
            )? {
                used_lines.insert(text(&row, "line_id").to_owned());
            }
            // Bookings of a typed payment, or of a line that was stored anew.
            let loose = booked.iter().filter(|b| b.line.is_none());
            let days: BTreeSet<_> = loose.map(|b| b.payment.booking_date.clone()).collect();
            let mut stored = Vec::new();
            for day in days {
                for line in rows(
                    conn,
                    "SELECT id,amount,currency,booking_date FROM bank_statement_lines
                     WHERE profile_id=? AND booking_date=? ORDER BY id",
                    [scope.profile_id, &day],
                )? {
                    // A line over zero is no payment.
                    stored.extend(Payment::parse(&line, Some(text(&line, "id").to_owned())).ok());
                }
            }
            let taken = (0..stored.len())
                .filter(|i| {
                    stored[*i]
                        .line_id
                        .as_ref()
                        .is_some_and(|l| used_lines.contains(l))
                })
                .collect();
            for (b, at) in used_up(&booked, &stored, taken).into_iter().enumerate() {
                if let Some(at) = at {
                    booked[b].line = stored[at].line_id.clone();
                    used_lines.extend(stored[at].line_id.clone());
                }
            }
        }
        Ok(Self {
            version,
            currency,
            decisions: matching::decisions(conn, scope)?,
            used_lines,
            booked,
            escrow: crate::escrow::bisq_transactions(conn, scope.profile_id)?,
            prices: local_price::Cache::default(),
        })
    }

    fn used(&self, payment: &Payment) -> bool {
        let line = payment.line_id.as_ref();
        line.is_some_and(|line| self.used_lines.contains(line))
    }

    /// The payment belongs elsewhere, or the owner said not to this movement.
    fn refuses(&self, payment: &Payment, movement: &str) -> bool {
        let named = |line: &String| (line.clone(), movement.to_owned());
        let line = payment.line_id.as_ref().map(named);
        self.used(payment) || line.is_some_and(|pair| self.decisions.rejected.contains(&pair))
    }
}

/// Compare on one snapshot, or on the caller's own transaction.
pub(super) fn compare(conn: &Connection, scope: &Scope<'_>, request: &Request) -> Result<Value> {
    read(conn, |conn| answer(conn, scope, request))
}

pub(super) fn statement(conn: &Connection, scope: &Scope<'_>, asked: &Statement) -> Result<Value> {
    read(conn, |conn| asked.answer(conn, scope))
}

fn read(conn: &Connection, answer: impl Fn(&Connection) -> Result<Value>) -> Result<Value> {
    if !conn.is_autocommit() {
        return answer(conn);
    }
    let tx = conn.unchecked_transaction().map_err(error)?;
    let result = answer(&tx);
    kassiber_store::debug_assert_no_write(&tx, true, "bank payment comparison");
    tx.rollback().map_err(error)?;
    result
}

fn answer(conn: &Connection, scope: &Scope<'_>, request: &Request) -> Result<Value> {
    let payments = request
        .payments
        .iter()
        .map(|named| match named {
            Named::Line(id) => Payment::stored(conn, scope, id),
            Named::Typed(payment) => Ok(payment.clone()),
        })
        .collect::<Result<Vec<_>>>()?;
    let mut book = Book::load(conn, scope)?;
    let listed = (0..payments.len())
        .map(|index| row(conn, scope, &mut book, &payments, index, request.days))
        .collect::<Result<_>>()?;
    Ok(dict([
        ("input_version", book.version.into()),
        ("days", request.days.into()),
        ("rows", Value::List(listed)),
    ]))
}

/// One payment of the list, compared with the movements around it.
fn row(
    conn: &Connection,
    scope: &Scope<'_>,
    book: &mut Book,
    payments: &[Payment],
    index: usize,
    days: i64,
) -> Result<Value> {
    let payment = &payments[index];
    let (reason, found) = match movements(conn, scope, book, payment, days)? {
        Ok(found) => (Value::Null, found),
        Err(reason) => (s(reason), Vec::new()),
    };
    let candidates: Vec<_> = found.iter().filter(|m| m.reasons.is_empty()).collect();
    let contested = (0..payments.len()).filter(|i| {
        candidates
            .iter()
            .any(|m| m.could_belong(book, payment, &payments[*i], days))
    });
    let (known, rivals) = rivals(conn, scope, book, payments, index, contested, days)?;
    let alone = |m: &Movement| rivals > 0 || candidates.len() > 1 || m.replaces.is_some();
    Ok(dict([
        ("payment", payment.to_value()),
        ("reason", reason),
        ("rivals", rivals.into()),
        ("candidates", candidates.len().into()),
        (
            "movements",
            // Movements that do not fit explain a single payment. In a
            // longer list they would only hide the ones that do.
            Value::List(
                found
                    .iter()
                    .filter(|m| payments.len() == 1 || m.reasons.is_empty())
                    .map(|m| {
                        let mut shown = m.to_value();
                        if m.reasons.is_empty() {
                            let doubts = (known, candidates.len(), alone(m));
                            set(&mut shown, "operation", operation(payment, days, m, doubts));
                        }
                        shown
                    })
                    .collect(),
            ),
        ),
    ]))
}

/// A whole statement for the desktop: a file the owner picked, which is only
/// read, or the lines saved in this book. It needs no account and imports
/// nothing. The answer names the counterparty, so it is not for the assistant.
pub struct Statement {
    file: Option<String>,
    days: i64,
    offset: usize,
}

impl Statement {
    pub(super) fn from_args(args: &Value) -> Result<Self> {
        Ok(Self {
            file: Some(text(args, "file_path").to_owned()).filter(|file| !file.is_empty()),
            days: days(args)?,
            offset: match get(args, "offset") {
                None | Some(Value::Null) => 0,
                Some(Value::Int(n)) => usize::try_from(n.clone())
                    .map_err(|_| invalid("offset must be a whole number"))?,
                _ => return Err(invalid("offset must be a whole number")),
            },
        })
    }

    /// Every payment with its counterparty, newest first.
    fn payments(&self, conn: &Connection, scope: &Scope<'_>) -> Result<Vec<(Payment, String)>> {
        const TOLD: [&str; 6] = [
            "counterparty_name",
            "counterparty_iban_masked",
            "remittance",
            "value_date",
            "bank_reference",
            "end_to_end_id",
        ];
        let saved = if store::tables_present(conn)? {
            rows(
                conn,
                "SELECT * FROM bank_statement_lines WHERE profile_id=? ORDER BY booking_date DESC,id",
                [scope.profile_id],
            )?
        } else {
            Vec::new()
        };
        let mut known = BTreeMap::<_, Vec<(String, String)>>::new();
        let mut listed = Vec::new();
        for line in &saved {
            let id = text(line, "id").to_owned();
            // A line over zero is no payment.
            let Ok(payment) = Payment::parse(line, Some(id.clone())) else {
                continue;
            };
            let told = TOLD.map(|key| text(line, key).to_owned());
            listed.push((payment.clone(), super::mask_ibans(&told[0])));
            let account = text(line, "account_id").to_owned();
            let same = known.entry((payment.facts(), told)).or_default();
            same.push((account, id));
        }
        let Some(file) = &self.file else {
            return Ok(listed);
        };
        let statement = super::read(&store::read_file(file)?, &super::ParseOptions::default())?;
        let mut listed = Vec::new();
        for line in statement.lines.into_iter().filter(|l| !l.amount.is_zero()) {
            let mut payment = Payment {
                amount: line.amount,
                currency: line.currency,
                booking_date: line.booking_date,
                line_id: None,
            };
            let told = [
                line.counterparty_name,
                line.counterparty_iban.as_deref().map(super::mask_account),
                line.remittance,
                line.value_date,
                line.bank_reference,
                line.end_to_end_id,
            ]
            .map(Option::unwrap_or_default);
            let name = super::mask_ibans(&told[0]);
            // A line imported before keeps its identity, and each only once.
            // Equal lines of two accounts stay open unless the file names one.
            if let Some(same) = known.get_mut(&(payment.facts(), told)) {
                let own = |saved: &str| line.account.as_deref().is_none_or(|a| a == saved);
                let accounts = same.iter().map(|(a, _)| a.clone()).filter(|a| own(a));
                if accounts.collect::<BTreeSet<_>>().len() == 1 {
                    let at = same.iter().position(|(a, _)| own(a));
                    payment.line_id = at.map(|at| same.remove(at).1);
                }
            }
            listed.push((payment, name));
        }
        listed.sort_by(|(a, _), (b, _)| b.booking_date.cmp(&a.booking_date));
        Ok(listed)
    }

    /// The payments that no booking and no accepted purchase uses up.
    fn open(
        &self,
        conn: &Connection,
        scope: &Scope<'_>,
        book: &Book,
    ) -> Result<Vec<(Payment, String)>> {
        let mut listed = self.payments(conn, scope)?;
        let payments: Vec<_> = listed.iter().map(|(payment, _)| payment.clone()).collect();
        let lines = (0..payments.len()).filter(|i| book.used(&payments[*i]));
        let mut used: BTreeSet<_> = lines.collect();
        used.extend(
            used_up(&book.booked, &payments, used.clone())
                .into_iter()
                .flatten(),
        );
        let mut at = 0..;
        listed.retain(|_| at.next().is_some_and(|i| !used.contains(&i)));
        Ok(listed)
    }

    /// The payments from the offset on that a movement fits, up to a page.
    fn answer(&self, conn: &Connection, scope: &Scope<'_>) -> Result<Value> {
        let mut book = Book::load(conn, scope)?;
        let listed = self.open(conn, scope, &book)?;
        let (payments, names): (Vec<_>, Vec<_>) = listed.into_iter().unzip();
        let mut listed = Vec::new();
        let mut skipped = BTreeMap::from([("other_currency", 0), ("too_many_movements", 0)]);
        let mut next = self.offset.min(payments.len());
        let end = payments.len().min(next + MAX_READ);
        while next < end && listed.len() < MAX_LISTED {
            let mut row = row(conn, scope, &mut book, &payments, next, self.days)?;
            if let Some(count) = skipped.get_mut(text(&row, "reason")) {
                *count += 1;
            }
            if get(&row, "candidates") != Some(&0.into()) {
                set(&mut row, "counterparty_name", s(names[next].as_str()));
                listed.push(row);
            }
            next += 1;
        }
        Ok(dict([
            ("input_version", book.version.into()),
            ("total", payments.len().into()),
            (
                "next_offset",
                if next < payments.len() {
                    next.into()
                } else {
                    Value::Null
                },
            ),
            (
                "skipped",
                dict(skipped.into_iter().map(|(why, n)| (why, n.into()))),
            ),
            ("rows", Value::List(listed)),
        ]))
    }
}

/// How many other payments could be meant instead: the ones in this request
/// that want the same movement, and every one that looks the same, whether in
/// this request, already booked or a stored bank line. The first number
/// leaves out what only this request knows.
fn rivals(
    conn: &Connection,
    scope: &Scope<'_>,
    book: &Book,
    payments: &[Payment],
    index: usize,
    contested: impl Iterator<Item = usize>,
    days: i64,
) -> Result<(usize, usize)> {
    let own = &payments[index];
    let mut others = BTreeSet::new();
    for (i, other) in book.booked.iter().enumerate() {
        let itself = own.line_id.is_some() && own.line_id == other.line;
        if !itself && own.may_be(&other.payment, days) {
            others.insert(other.line.clone().unwrap_or(format!("booked {i}")));
        }
    }
    if store::tables_present(conn)? {
        for line in rows(
            conn,
            "SELECT id,amount,currency,booking_date FROM bank_statement_lines
             WHERE profile_id=? AND currency=? AND amount=?",
            params![scope.profile_id, own.currency, own.amount.canonical()],
        )? {
            let id = text(&line, "id");
            let settled = own.line_id.is_some() && book.used_lines.contains(id);
            if own.line_id.as_deref() != Some(id)
                && !settled
                && own.resembles(&Payment::parse(&line, None)?, days)
            {
                others.insert(id.to_owned());
            }
        }
    }
    let known = others.len();
    let alike = (0..payments.len()).filter(|i| own.resembles(&payments[*i], days));
    for i in contested.chain(alike).filter(|i| *i != index) {
        let line = payments[i].line_id.clone();
        others.insert(line.unwrap_or(format!("listed {i}")));
    }
    Ok((known, others.len()))
}

/// A receipt or send in the window, with everything that speaks against it.
struct Movement {
    id: String,
    wallet: String,
    asset: String,
    occurred_at: String,
    /// `occurred_at` as the UTC day the window counts in.
    day: String,
    principal: Option<i64>,
    fee: Option<i64>,
    price: Option<Price>,
    /// The price typed by the owner that a booking would replace.
    replaces: Option<Value>,
    reasons: Vec<&'static str>,
}

impl Movement {
    /// Whether another payment in the list wants this movement of `own` too.
    fn could_belong(&self, book: &Book, own: &Payment, other: &Payment, days: i64) -> bool {
        other.buys() == own.buys()
            && other.currency == own.currency
            && near(&other.booking_date, &self.day, days)
            && !book.refuses(other, &self.id)
            && self
                .price
                .as_ref()
                .zip(self.principal)
                .is_none_or(|(p, n)| {
                    price(other.amount, n, p.market.clone()).is_none_or(|p| !p.extreme)
                })
    }

    fn to_value(&self) -> Value {
        let msat = |n: Option<i64>| n.map_or(Value::Null, |n| s(n.to_string()));
        let price = self.price.as_ref();
        dict([
            ("transaction_id", s(self.id.as_str())),
            ("wallet", s(self.wallet.as_str())),
            ("asset", s(self.asset.as_str())),
            ("occurred_at", s(self.occurred_at.as_str())),
            ("principal_msat", msat(self.principal)),
            ("fee_msat", msat(self.fee)),
            ("rate", price.map_or(Value::Null, |p| s(p.rate.as_str()))),
            (
                "premium_percent",
                price
                    .and_then(|p| p.premium.as_deref())
                    .map_or(Value::Null, s),
            ),
            (
                "market",
                price
                    .and_then(|p| p.market.as_ref())
                    .map_or(Value::Null, |quote| {
                        dict([
                            ("rate", s(quote.rate.to_string())),
                            ("timestamp", s(quote.timestamp.as_str())),
                            ("source", s(quote.source)),
                            ("granularity", s(quote.granularity)),
                        ])
                    }),
            ),
            (
                "reasons",
                Value::List(self.reasons.iter().map(|r| s(*r)).collect()),
            ),
        ])
    }
}

/// `linked`: another record already explains where the coins came from or
/// went. An authored custody component counts while it is active, also when
/// its legs still disagree and no membership or decision exists yet.
const MOVEMENTS: &str = "
SELECT t.id,t.direction,t.amount,t.amount_includes_fee,t.fee,upper(t.asset) AS asset,
    coalesce(nullif(t.confirmed_at,''),t.occurred_at) AS at,
    date(coalesce(nullif(t.confirmed_at,''),t.occurred_at)) AS day,
    t.raw_json,t.external_id,w.label AS wallet,w.kind AS wallet_kind,w.config_json,
    (SELECT fee_attribution FROM chain_observation_provenance WHERE transaction_id=t.id)
        AS observation_fee_attribution,
    lower(trim(coalesce(nullif(t.kind_override,''),t.kind,''))) AS kind,
    t.privacy_boundary,t.pricing_source_kind,t.fiat_currency,t.fiat_value_exact,t.fiat_rate_exact,
    coalesce(t.fiat_value_exact,t.fiat_rate_exact,t.fiat_value,t.fiat_rate) IS NOT NULL AS priced,
    EXISTS(SELECT 1 FROM transaction_pairs p WHERE p.profile_id=t.profile_id
        AND p.deleted_at IS NULL AND (p.in_transaction_id=t.id OR p.out_transaction_id=t.id))
    OR EXISTS(SELECT 1 FROM direct_swap_payouts p WHERE p.profile_id=t.profile_id
        AND p.deleted_at IS NULL AND p.out_transaction_id=t.id)
    OR EXISTS(SELECT 1 FROM custody_component_transaction_memberships m
        WHERE m.profile_id=t.profile_id AND m.transaction_id=t.id)
    OR EXISTS(SELECT 1 FROM custody_component_legs l JOIN custody_components c ON c.id=l.component_id
        WHERE l.profile_id=t.profile_id AND c.state='active'
        AND coalesce(l.anchor_transaction_id,l.transaction_id)=t.id)
    OR EXISTS(SELECT 1 FROM journal_custody_decisions j WHERE j.profile_id=t.profile_id
        AND (j.target_transaction_id=t.id OR j.source_transaction_id=t.id))
    OR EXISTS(SELECT 1 FROM source_funds_links l WHERE l.profile_id=t.profile_id
        AND l.state='reviewed' AND (l.to_transaction_id=t.id OR l.from_transaction_id=t.id))
    OR EXISTS(SELECT 1 FROM commercial_links l WHERE l.profile_id=t.profile_id
        AND l.state='reviewed' AND l.transaction_id=t.id)
    OR EXISTS(SELECT 1 FROM loan_legs l WHERE l.profile_id=t.profile_id
        AND l.transaction_id=t.id AND l.deleted_at IS NULL) AS linked,
    -- Two lookups, so that each uses its own index.
    EXISTS(SELECT 1 FROM transactions u WHERE u.profile_id=t.profile_id AND u.id<>t.id
        AND u.excluded=0 AND u.external_id=t.external_id AND t.external_id<>'')
    OR EXISTS(SELECT 1 FROM transactions u WHERE u.profile_id=t.profile_id AND u.id<>t.id
        AND u.excluded=0 AND u.payment_hash=t.payment_hash AND t.payment_hash<>'') AS repeated
FROM transactions t JOIN wallets w ON w.id=t.wallet_id AND w.profile_id=t.profile_id
WHERE t.profile_id=?1 AND t.workspace_id=?2 AND t.excluded=0 AND t.direction=?3
  AND upper(t.asset) IN ('BTC','LBTC')
  AND date(coalesce(nullif(t.confirmed_at,''),t.occurred_at))
      BETWEEN date(?4,?5) AND date(?4,?6)
ORDER BY at,t.id LIMIT ?7";

/// The movements around one payment, or why none can be compared.
fn movements(
    conn: &Connection,
    scope: &Scope<'_>,
    book: &mut Book,
    payment: &Payment,
    days: i64,
) -> Result<std::result::Result<Vec<Movement>, &'static str>> {
    if book.used(payment) {
        return Ok(Err("payment_used"));
    }
    if payment.currency != book.currency {
        return Ok(Err("other_currency"));
    }
    let found = rows(
        conn,
        MOVEMENTS,
        params![
            scope.profile_id,
            scope.workspace_id,
            if payment.buys() {
                "inbound"
            } else {
                "outbound"
            },
            payment.booking_date,
            format!("-{days} days"),
            format!("+{days} days"),
            (MAX_MOVEMENTS + 1) as i64
        ],
    )?;
    if found.len() > MAX_MOVEMENTS {
        return Ok(Err("too_many_movements"));
    }
    found
        .iter()
        .map(|tx| {
            let id = text(tx, "id");
            let at = text(tx, "at");
            let mut reasons = objections(tx, &book.escrow);
            if book.decisions.accepted_buys.contains(id) {
                reasons.push("linked");
            }
            if book.refuses(payment, id) {
                reasons.push("rejected");
            }
            let (principal, fee) = amounts(tx).unzip();
            if principal.is_none() {
                reasons.push("unknown_amount");
            }
            let quote = book
                .prices
                .sample(conn, text(tx, "asset"), &payment.currency, at)?;
            let price = principal.and_then(|n| price(payment.amount, n, quote));
            if price.as_ref().is_some_and(|p| p.extreme) {
                reasons.push("extreme_price");
            }
            Ok(Movement {
                id: id.to_owned(),
                wallet: text(tx, "wallet").to_owned(),
                asset: text(tx, "asset").to_owned(),
                occurred_at: at.to_owned(),
                day: text(tx, "day").to_owned(),
                principal,
                fee,
                price,
                replaces: typed_price(tx),
                reasons,
            })
        })
        .collect::<Result<_>>()
        .map(Ok)
}

/// Why this movement is no open trade, from its own row.
fn objections(tx: &Value, escrow: &BTreeSet<String>) -> Vec<&'static str> {
    let row = codec::to_json(tx);
    let inbound = text(tx, "direction") == "inbound";
    let (_, _, network) = review::protocol_scope(&row);
    [
        (row["linked"] == 1, "linked"),
        // The same reference or payment hash on two rows: an own transfer, a
        // shared payout or a repeated payment.
        (row["repeated"] == 1, "repeated"),
        // It may still be replaced by another one that pays someone else.
        (interpretation::unconfirmed(&row), "unconfirmed"),
        (!text(tx, "privacy_boundary").is_empty(), "private"),
        (review::is_platform_row(&row), "platform"),
        (
            text(tx, "wallet_kind") == "bisq"
                || escrow.contains(&text(tx, "external_id").to_ascii_lowercase()),
            "escrow",
        ),
        (
            !crate::kinds::unclassified(inbound, text(tx, "kind")),
            "classified",
        ),
        // A cached market quote or a price typed by the owner says nothing
        // about the trade. Any other price came with the record itself.
        (
            row["priced"] == 1
                && !matches!(
                    text(tx, "pricing_source_kind"),
                    "manual_rate_cache" | "fmv_provider" | "manual_override"
                ),
            "priced",
        ),
        (
            !matches!(network.as_deref(), Some("main" | "liquidv1")),
            "network",
        ),
    ]
    .into_iter()
    .filter_map(|(applies, reason)| applies.then_some(reason))
    .collect()
}

/// A price the owner typed is theirs to replace, one trade at a time.
fn typed_price(tx: &Value) -> Option<Value> {
    (text(tx, "pricing_source_kind") == "manual_override" && get(tx, "priced") == Some(&1.into()))
        .then(|| {
            dict([
                ("currency", field(tx, "fiat_currency")),
                ("value", field(tx, "fiat_value_exact")),
                ("rate", field(tx, "fiat_rate_exact")),
            ])
        })
}

/// The traded amount and the network fee in msat, once both are known. A
/// debit that includes a fee of unknown size has no known amount.
fn amounts(tx: &Value) -> Option<(i64, i64)> {
    let row = codec::to_json(tx);
    if !row["amount"].is_i64()
        || !row["fee"].is_i64()
        || interpretation::confirmation_has_unsplit_debit(&row)
    {
        return None;
    }
    let split = review::boundary_amounts(&row).ok()?;
    let principal = split["principal_msat"].as_i64().filter(|n| *n > 0)?;
    let fee = split["fee_msat"].as_i64().filter(|n| *n >= 0)?;
    Some((principal, fee))
}

struct Price {
    rate: String,
    premium: Option<String>,
    market: Option<local_price::Quote>,
    /// More than five times the market price or less than a fifth of it: a
    /// misplaced decimal point rather than a trade.
    extreme: bool,
}

/// The whole payment over the traded amount, without the network fee.
fn price(paid: Money, principal: i64, market: Option<local_price::Quote>) -> Option<Price> {
    let paid: Decimal = paid.abs().canonical().parse().ok()?;
    let rate = ratio(&paid, &units(principal))?;
    let five = Decimal::from(5_i64);
    let times = |a: &Decimal| a.mul(&five, &local_price::ctx()).ok();
    let extreme = market.as_ref().is_some_and(|quote| {
        times(&quote.rate).is_some_and(|high| rate > high)
            || times(&rate).is_some_and(|low| low < quote.rate)
    });
    Some(Price {
        premium: market
            .as_ref()
            .and_then(|quote| premium(&rate, &quote.rate))
            .map(|n| rounded(&n)),
        rate: rounded(&rate),
        market,
        extreme,
    })
}

fn field(value: &Value, key: &str) -> Value {
    get(value, key).cloned().unwrap_or(Value::Null)
}

/// What a review would book, complete enough to be rebuilt and compared.
/// Times stay out: a confirmation may still move them. The doubts are the
/// rivals in the book, the movements that fit, and `alone`: whether the owner
/// has to confirm the trade by itself.
fn operation(
    payment: &Payment,
    days: i64,
    movement: &Movement,
    (rivals, candidates, alone): (usize, usize, bool),
) -> Value {
    let msat = |n: Option<i64>| s(n.unwrap_or_default().to_string());
    dict([
        ("type", s("p2p_trade")),
        ("transaction_id", s(movement.id.as_str())),
        (
            "trade",
            dict([
                ("payment", payment.to_value()),
                ("days", days.into()),
                ("asset", s(movement.asset.as_str())),
                ("principal_msat", msat(movement.principal)),
                ("fee_msat", msat(movement.fee)),
                ("replaces", movement.replaces.clone().unwrap_or(Value::Null)),
                ("rivals", rivals.into()),
                ("candidates", candidates.into()),
                ("alone", Value::Bool(alone)),
            ]),
        ),
    ])
}

/// Whether a price's reference was written by a booking.
pub(crate) fn names_payment(reference: &Value) -> bool {
    kassiber_envelope::py_str(reference).starts_with("Bank payment ")
}

/// An undo may bring a booked price back, unless its payment is booked for
/// another transaction by now.
pub(crate) fn can_return(
    conn: &kassiber_store::WriteLock<'_>,
    scope: &Scope<'_>,
    transaction: &str,
    reference: &str,
) -> Result<()> {
    let Some(payment) = Payment::referenced(conn, scope, reference)? else {
        return Ok(());
    };
    let booked = Payment::booked(conn, scope, transaction)?;
    if booked.iter().any(|other| payment.may_be(other, DAYS)) {
        return Err(AppError::new(
            "conflict",
            "The bank payment behind this price may be booked for another transaction by now",
        )
        .with_hint("Compare the payment again to book it here."));
    }
    Ok(())
}

/// Record one compared payment as the purchase or sale it paid for, through
/// the ordinary price edit. Runs inside a review, whose preview and apply both
/// rebuild the operation from the book as it is then. Undo is the ordinary
/// undo of that edit.
pub fn book(
    conn: &Connection,
    scope: &Scope<'_>,
    operation: &Value,
    source: &str,
    several: bool,
) -> Result<Value> {
    let trade = field(operation, "trade");
    let named = field(&trade, "payment");
    let request = Request::from_args(&dict([
        ("payments", Value::List(vec![Payment::renamed(&named)])),
        ("days", field(&trade, "days")),
    ]))?;
    let compared = answer(conn, scope, &request)?;
    let Value::List(found) = field(&compared, "rows") else {
        unreachable!("one row per payment")
    };
    let movements = field(&found[0], "movements");
    let id = text(operation, "transaction_id");
    let movement = match &movements {
        Value::List(items) => items.iter().find(|m| text(m, "transaction_id") == id),
        _ => None,
    };
    let changed = || {
        let why = movement.map_or_else(|| field(&found[0], "reason"), |m| field(m, "reasons"));
        AppError::new(
            "review_case_changed",
            "The payment and this transaction no longer fit as shown",
        )
        .with_hint("Compare the payment again.")
        .with_details(dict([("transaction_id", s(id)), ("reasons", why)]))
    };
    let mut expected = movement
        .and_then(|m| get(m, "operation"))
        .cloned()
        .ok_or_else(changed)?;
    let alone = get(&trade, "alone") == Some(&Value::Bool(true));
    if alone {
        // A longer list can know of a rival that this payment alone cannot.
        let mut trade = field(&expected, "trade");
        set(&mut trade, "alone", Value::Bool(true));
        set(&mut expected, "trade", trade);
    }
    if store::sorted_json(&expected)? != store::sorted_json(operation)? {
        return Err(changed());
    }
    if alone && several {
        return Err(AppError::new(
            "validation",
            "Another payment, another movement or an earlier price speaks against this trade",
        )
        .with_hint("Review this trade by itself.")
        .with_details(dict([("transaction_id", s(id))])));
    }
    let line = Some(text(&named, "line_id")).filter(|line| !line.is_empty());
    let payment = Payment::parse(&named, line.map(str::to_owned))?;
    let principal: i64 = text(&trade, "principal_msat")
        .parse()
        .map_err(|_| changed())?;
    let total = payment.amount.abs().canonical();
    // Both sides are stated, because a debit can include the network fee and
    // the price belongs to the amount without it.
    let rate = total
        .parse::<Decimal>()
        .and_then(|paid| paid.div(&units(principal), &Context::new(32, Rounding::HalfEven)))
        .and_then(|rate| rate.to_fixed_string())
        .map_err(|_| invalid("The price is outside the supported range"))?;
    let saved = metadata::execute(
        conn,
        scope,
        &metadata::Command::Update(Box::new(GroupedUpdate {
            transaction: id.to_owned(),
            source: if source == "user" { "gui" } else { source }.into(),
            reason: Some("Booked from a bank payment".into()),
            kind: Some(s(if payment.buys() { "buy" } else { "sell" })),
            pricing: Some(PricingUpdate {
                fiat_currency: s(payment.currency.as_str()),
                fiat_rate: s(rate),
                fiat_value: s(total),
                source_kind: s("manual_override"),
                quality: s("exact"),
                method: s(BOOKED),
                external_ref: s(payment.reference()),
            }),
            ..Default::default()
        })),
    )?;
    Ok(dict([
        ("transaction_id", s(id)),
        ("history_event_id", field(&saved, "history_event_id")),
        ("updated", field(&saved, "updated")),
    ]))
}
