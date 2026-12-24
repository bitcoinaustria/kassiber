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

    fn stored(conn: &Connection, scope: &Scope<'_>, id: &str) -> Result<Self> {
        let found = if store::tables_present(conn)? {
            rows(
                conn,
                "SELECT amount,currency,booking_date FROM bank_statement_lines
                 WHERE profile_id=? AND id=?",
                [scope.profile_id, id],
            )?
        } else {
            Vec::new()
        };
        let line = found
            .first()
            .ok_or_else(|| AppError::new("not_found", "Bank line not found in this book"))?;
        Self::parse(line, Some(id.to_owned()))
    }

    fn buys(&self) -> bool {
        self.amount.is_negative()
    }

    /// The same money at about the same time: a mix-up is possible.
    fn resembles(&self, other: &Payment, days: i64) -> bool {
        self.amount == other.amount
            && self.currency == other.currency
            && matching::day_number(&self.booking_date)
                .zip(matching::day_number(&other.booking_date))
                .is_none_or(|(a, b)| (a - b).abs() <= days)
    }

    /// The evidence reference a booking writes beside its price.
    fn reference(&self) -> String {
        match &self.line_id {
            Some(line) => format!("Bank payment {} line {line}", self.booking_date),
            None => format!("Bank payment {}", self.booking_date),
        }
    }

    /// The payments whose bookings are in effect, read back from their prices.
    fn booked(conn: &Connection, scope: &Scope<'_>) -> Result<Vec<Self>> {
        Ok(rows(
            conn,
            "SELECT direction,fiat_value_exact,upper(fiat_currency) AS currency,
                 pricing_external_ref AS reference
             FROM transactions WHERE profile_id=? AND pricing_method=?",
            [scope.profile_id, BOOKED],
        )?
        .iter()
        .filter_map(|row| {
            let paid = text(row, "fiat_value_exact");
            let sign = if text(row, "direction") == "inbound" {
                "-"
            } else {
                ""
            };
            let mut words = text(row, "reference").split(' ').skip(2);
            Some(Self {
                amount: Money::parse(&format!("{sign}{paid}"))?,
                currency: text(row, "currency").to_owned(),
                // Without a date the payment resembles every equal amount.
                booking_date: words.next().unwrap_or_default().to_owned(),
                line_id: words.nth(1).map(str::to_owned),
            })
        })
        .collect())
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
    /// Days between the booking and the movement, either way.
    days: i64,
}

impl Request {
    pub(super) fn from_args(args: &Value) -> Result<Self> {
        let days = match get(args, "days") {
            None | Some(Value::Null) => 3,
            Some(Value::Int(n)) if (0.into()..=31.into()).contains(n) => {
                i64::try_from(n.clone()).expect("bounded days")
            }
            _ => return Err(invalid("days must be a whole number from 0 to 31")),
        };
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

/// What the whole request shares, read once.
struct Book {
    version: i64,
    currency: String,
    decisions: matching::Decisions,
    /// Lines an accepted decision uses, also when its transaction changed or
    /// left the book since, and lines of booked payments.
    used_lines: BTreeSet<String>,
    booked: Vec<Payment>,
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
        let booked = Payment::booked(conn, scope)?;
        let mut used_lines: BTreeSet<_> = booked.iter().filter_map(|p| p.line_id.clone()).collect();
        if store::tables_present(conn)? {
            for row in rows(
                conn,
                "SELECT line_id FROM bank_statement_line_decisions
                 WHERE profile_id=? AND state='accepted'",
                [scope.profile_id],
            )? {
                used_lines.insert(text(&row, "line_id").to_owned());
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
}

/// Compare on one snapshot, or on the caller's own transaction.
pub(super) fn compare(conn: &Connection, scope: &Scope<'_>, request: &Request) -> Result<Value> {
    if !conn.is_autocommit() {
        return answer(conn, scope, request);
    }
    let tx = conn.unchecked_transaction().map_err(error)?;
    let result = answer(&tx, scope, request);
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
    let mut compared = Vec::new();
    // Which of these payments each movement could belong to.
    let mut fits = BTreeMap::<String, Vec<usize>>::new();
    for (index, payment) in payments.iter().enumerate() {
        let found = movements(conn, scope, &mut book, payment, request.days)?;
        if let Ok(found) = &found {
            for movement in found.iter().filter(|m| m.reasons.is_empty()) {
                fits.entry(movement.id.clone()).or_default().push(index);
            }
        }
        compared.push(found);
    }
    let alone = payments.len() == 1;
    let mut listed = Vec::new();
    for (index, (payment, found)) in payments.iter().zip(compared).enumerate() {
        let (reason, found) = match found {
            Ok(found) => (Value::Null, found),
            Err(reason) => (s(reason), Vec::new()),
        };
        let candidates = found.iter().filter(|m| m.reasons.is_empty());
        let contested = candidates.clone().flat_map(|m| fits[&m.id].iter().copied());
        let open = candidates.clone().count();
        let rivals = rivals(
            conn,
            scope,
            &book,
            &payments,
            index,
            contested,
            request.days,
        )?;
        listed.push(dict([
            ("payment", payment.to_value()),
            ("reason", reason),
            ("rivals", rivals.into()),
            ("candidates", open.into()),
            (
                "movements",
                // Movements that do not fit explain a single payment. In a
                // longer list they would only hide the ones that do.
                Value::List(
                    found
                        .iter()
                        .filter(|m| alone || m.reasons.is_empty())
                        .map(|m| {
                            let mut shown = m.to_value();
                            if m.reasons.is_empty() {
                                let alone = rivals > 0 || open > 1 || m.replaces.is_some();
                                let operation = operation(payment, request.days, m, alone);
                                set(&mut shown, "operation", operation);
                            }
                            shown
                        })
                        .collect(),
                ),
            ),
        ]));
    }
    Ok(dict([
        ("input_version", book.version.into()),
        ("days", request.days.into()),
        ("rows", Value::List(listed)),
    ]))
}

/// How many other payments could be meant instead: the ones in this request
/// that want the same movement, and every one that looks the same, whether in
/// this request, already booked or a stored bank line. Two different bank
/// lines are two payments, so a booked line is no rival of another line.
fn rivals(
    conn: &Connection,
    scope: &Scope<'_>,
    book: &Book,
    payments: &[Payment],
    index: usize,
    contested: impl Iterator<Item = usize>,
    days: i64,
) -> Result<usize> {
    let own = &payments[index];
    let mut others = BTreeSet::new();
    let alike = (0..payments.len()).filter(|i| own.resembles(&payments[*i], days));
    for i in contested.chain(alike).filter(|i| *i != index) {
        let line = payments[i].line_id.clone();
        others.insert(line.unwrap_or(format!("listed {i}")));
    }
    for (i, other) in book.booked.iter().enumerate() {
        let settled = own.line_id.is_some() && other.line_id.is_some();
        if !settled && own.resembles(other, days) {
            others.insert(other.line_id.clone().unwrap_or(format!("booked {i}")));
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
    Ok(others.len())
}

/// A receipt or send in the window, with everything that speaks against it.
struct Movement {
    id: String,
    wallet: String,
    asset: String,
    occurred_at: String,
    principal: Option<i64>,
    fee: Option<i64>,
    price: Option<Price>,
    /// The price typed by the owner that a booking would replace.
    replaces: Option<Value>,
    reasons: Vec<&'static str>,
}

impl Movement {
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
    let line = payment.line_id.as_deref();
    if line.is_some_and(|id| book.used_lines.contains(id)) {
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
            if line.is_some_and(|l| {
                book.decisions
                    .rejected
                    .contains(&(l.to_owned(), id.to_owned()))
            }) {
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
/// Times stay out: a confirmation may still move them. `alone` marks a trade
/// that the owner has to confirm by itself.
fn operation(payment: &Payment, days: i64, movement: &Movement, alone: bool) -> Value {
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
                ("alone", Value::Bool(alone)),
            ]),
        ),
    ])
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
