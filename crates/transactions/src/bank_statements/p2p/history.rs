//! Project the existing append-only review receipts. A metadata revert
//! removes a trade from current totals without rewriting its audit trail.
use super::*;
use crate::documents::value;
use kassiber_envelope::AppError;

pub(super) struct Book {
    pub version: i64,
    pub currency: String,
    pub latest: BTreeMap<String, String>,
    pub active: BTreeMap<String, Value>,
    pub reserved: BTreeSet<String>,
    payments: BTreeSet<(String, String, String)>,
    lines: BTreeSet<String>,
    stale: usize,
}

pub(super) fn observation(tx: &Value) -> Result<String> {
    let facts = dict(
        [
            "id",
            "wallet_id",
            "fingerprint",
            "asset",
            "direction",
            "amount",
            "fee",
            "amount_includes_fee",
            "occurred_at",
            "confirmed_at",
        ]
        .into_iter()
        .map(|k| (k, value(tx, k))),
    );
    Ok(store::content_hash(&[
        "p2p observation",
        &store::sorted_json(&facts)?,
    ]))
}

pub(super) fn retract(id: &str, receipt: &str) -> Value {
    dict([
        ("type", s("p2p_retract")),
        ("transaction_id", s(id)),
        ("receipt_id", s(receipt)),
    ])
}

impl Book {
    pub fn load(conn: &Connection, scope: &Scope<'_>) -> Result<Self> {
        let (version,currency)=conn.query_row(
            "SELECT journal_input_version, upper(fiat_currency) FROM profiles WHERE id=? AND workspace_id=?",
            params![scope.profile_id,scope.workspace_id],
            |r|Ok((r.get(0)?,r.get(1)?)),
        ).map_err(error)?;
        let mut book = Self {
            version,
            currency,
            latest: BTreeMap::new(),
            active: BTreeMap::new(),
            reserved: BTreeSet::new(),
            payments: BTreeSet::new(),
            lines: BTreeSet::new(),
            stale: 0,
        };
        // Read only the chosen economic facts from verified application receipts.
        let records = rows(conn,
            "SELECT r.id AS receipt, j.value AS operation, t.id, t.wallet_id,t.fingerprint,upper(t.asset) AS asset,
                json_extract(r.receipt_json, '$.operations[' || j.key || '].result.history_event_id') AS event,
                t.direction,t.amount,t.fee,t.amount_includes_fee,t.occurred_at,t.confirmed_at,t.excluded,t.raw_json,
                (SELECT fee_attribution FROM chain_observation_provenance WHERE transaction_id=t.id) AS observation_fee_attribution,
                t.kind_override,lower(trim(coalesce(nullif(t.kind_override,''),t.kind,''))) AS kind,
                t.pricing_method,t.fiat_currency,t.fiat_value_exact,
                EXISTS(SELECT 1 FROM custody_component_transaction_memberships m WHERE m.profile_id=r.profile_id AND m.transaction_id=t.id)
                OR EXISTS(SELECT 1 FROM custody_component_legs l JOIN custody_components c ON c.id=l.component_id WHERE l.profile_id=r.profile_id
                    AND c.state='active' AND COALESCE(l.anchor_transaction_id,l.transaction_id)=t.id)
                OR EXISTS(SELECT 1 FROM transaction_pairs p WHERE p.profile_id=r.profile_id AND p.deleted_at IS NULL
                    AND (p.in_transaction_id=t.id OR p.out_transaction_id=t.id))
                OR EXISTS(SELECT 1 FROM direct_swap_payouts p WHERE p.profile_id=r.profile_id
                    AND p.deleted_at IS NULL AND p.out_transaction_id=t.id)
                OR EXISTS(SELECT 1 FROM journal_custody_decisions d WHERE d.profile_id=r.profile_id
                    AND (d.target_transaction_id=t.id OR d.source_transaction_id=t.id)) AS linked
            FROM review_workflow_receipts r JOIN json_each(r.receipt_json,'$.proposed_operations') j
            LEFT JOIN transactions t ON t.id=json_extract(j.value,'$.transaction_id') AND t.profile_id=r.profile_id AND t.workspace_id=r.workspace_id
            WHERE r.profile_id=? AND r.workspace_id=? AND json_extract(j.value,'$.type') IN ('p2p_trade','p2p_retract')
            ORDER BY r.rowid DESC",
            params![scope.profile_id,scope.workspace_id],
        )?;
        for row in records {
            let op = kassiber_pytext::loads(text(&row, "operation"))
                .map_err(|_| invalid("Unreadable P2P receipt"))?;
            let id = text(&op, "transaction_id");
            if book.latest.contains_key(id) {
                continue;
            }
            let receipt = text(&row, "receipt");
            book.latest.insert(id.to_owned(), receipt.to_owned());
            if text(&op, "type") == "p2p_retract" {
                continue;
            }
            let mut trade = value(&op, "trade");
            let estimate = !supplied(&trade, "amount");
            if !estimate && reversed(conn, scope, id, text(&row, "event"))? {
                book.stale += 1;
                continue;
            }
            let live = observation(&row)? == text(&trade, "observation")
                && !kassiber_custody::interpretation::confirmation_has_unsplit_debit(
                    &codec::to_json(&row),
                )
                && get(&row, "excluded") == Some(&0.into())
                && get(&row, "linked") == Some(&0.into());
            let classified = text(&row, "kind_override") == text(&trade, "side");
            let priced = text(&row, "pricing_method") == "p2p_payment";
            let saved = !estimate
                && classified
                && priced
                && text(&row, "fiat_currency") == text(&trade, "currency")
                && Money::parse(text(&row, "fiat_value_exact")).is_some_and(|v| {
                    Some(v) == Money::parse(text(&trade, "amount")).map(Money::abs)
                });
            // Orphaned and partially edited bookings retain their reservation.
            if !estimate {
                book.reserved.insert(id.to_owned());
                book.payments.insert((
                    text(&trade, "booking_date").to_owned(),
                    text(&trade, "currency").to_owned(),
                    text(&trade, "amount").to_owned(),
                ));
                if supplied(&trade, "line_id") {
                    book.lines.insert(text(&trade, "line_id").to_owned());
                }
            }
            let unresolved = matches!(
                (text(&trade, "side"), text(&row, "kind")),
                (_, "" | "unknown")
                    | ("buy", "deposit" | "receive")
                    | ("sell", "send" | "withdrawal")
            );
            if !live || !(saved || estimate && unresolved) {
                book.stale += 1;
                continue;
            }
            if estimate {
                set(&mut trade, "retract_operation", retract(id, receipt));
            }
            set(&mut trade, "transaction_id", s(id));
            set(&mut trade, "platform", value(&op, "platform"));
            book.active.insert(id.to_owned(), trade);
        }
        Ok(book)
    }

    pub fn used(&self, date: &str, currency: &str, amount: &str, id: Option<&str>) -> bool {
        id.is_some_and(|id| self.lines.contains(id))
            || self
                .payments
                .contains(&(date.to_owned(), currency.to_owned(), amount.to_owned()))
    }

    pub fn report(self) -> Result<Value> {
        let mut groups = BTreeMap::<_, Stats>::new();
        let mut trades = Vec::new();
        for trade in self.active.values() {
            let year = text(trade, "booking_date")
                .get(..4)
                .and_then(|v| v.parse::<i64>().ok())
                .ok_or_else(|| invalid("Invalid P2P year"))?;
            let key = (
                year,
                text(trade, "platform"),
                text(trade, "side"),
                text(trade, "currency"),
            );
            groups.entry(key).or_default().add(trade)?;
            trades.push(trade.clone());
        }
        trades.sort_by(|a, b| text(b, "booking_date").cmp(text(a, "booking_date")));
        let mut annual = Vec::new();
        for ((year, platform, side, currency), stats) in groups.into_iter().rev() {
            annual.push(dict([
                ("year", year.into()),
                ("platform", s(platform)),
                ("side", s(side)),
                ("currency", s(currency)),
                ("count", stats.count.into()),
                ("estimate_count", stats.estimates.into()),
                ("priced_count", stats.priced.into()),
                ("average_premium_percent", stats.average()?),
            ]));
        }
        Ok(dict([
            ("input_version", self.version.into()),
            ("trades", Value::List(trades)),
            ("annual", Value::List(annual)),
            ("inactive_count", self.stale.into()),
        ]))
    }
}

// Only a checked whole-booking undo releases this receipt. A grouped edit
// can change the same fields, and a later trade can reuse the same kind.
fn reversed(conn: &Connection, scope: &Scope<'_>, id: &str, event: &str) -> Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM transaction_edit_events booking
         JOIN transaction_edit_events undo ON undo.transaction_id=booking.transaction_id
            AND undo.profile_id=booking.profile_id AND undo.workspace_id=booking.workspace_id
            AND undo.journal_input_version>=booking.journal_input_version_after
         JOIN transaction_edit_fields method ON method.event_id=undo.id AND method.field='pricing_method'
         JOIN transaction_edit_fields kind ON kind.event_id=undo.id AND kind.field='kind'
         WHERE booking.id=? AND booking.transaction_id=? AND booking.workspace_id=? AND booking.profile_id=?
            AND method.before_value=json_quote('p2p_payment')
            AND json_extract(method.diff_json, '$.reversed_p2p_booking')=booking.id)",
        params![event, id, scope.workspace_id, scope.profile_id],
        |row| row.get(0),
    ).map_err(error)
}

// Shares reservations with the separate exact bank-evidence matcher.
pub(crate) fn reserve_lines(
    conn: &Connection,
    scope: &Scope<'_>,
    out: &mut matching::Decisions,
) -> Result<()> {
    let book = Book::load(conn, scope)?;
    if book.payments.is_empty() {
        return Ok(());
    }
    out.accepted_buys.extend(book.reserved.iter().cloned());
    out.accepted_lines.extend(book.lines.iter().cloned());
    for line in rows(conn,"SELECT id,booking_date,amount,currency FROM bank_statement_lines WHERE profile_id=? AND workspace_id=?",params![scope.profile_id,scope.workspace_id])?{
        if book.used(text(&line,"booking_date"),text(&line,"currency"),text(&line,"amount"),None){
            out.accepted_lines.insert(text(&line,"id").to_owned());
        }
    }
    Ok(())
}

#[derive(Default)]
struct Stats {
    count: usize,
    estimates: usize,
    priced: usize,
    sum: Option<Decimal>,
}
fn arithmetic(_: kassiber_pydecimal::DecimalError) -> AppError {
    invalid("Premium outside supported range")
}
impl Stats {
    fn add(&mut self, trade: &Value) -> Result<()> {
        let Some(paid) = Money::parse(text(trade, "amount")) else {
            self.estimates += 1;
            return Ok(());
        };
        self.count += 1;
        let quote = value(trade, "benchmark");
        if quote == Value::Null {
            return Ok(());
        }
        // Aggregate unrounded individual premiums, rounding once per group.
        let principal = text(trade, "principal_msat")
            .parse::<i64>()
            .map_err(|_| invalid("Invalid P2P principal"))?;
        let rate =
            finite_price(text(&quote, "rate")).map_err(|_| invalid("Invalid P2P benchmark"))?;
        let ctx = Context::new(128, Rounding::HalfEven);
        let premium = super::implied_rate(paid, principal)?
            .div(&rate, &ctx)
            .and_then(|v| v.sub(&Decimal::from(1_i64), &ctx))
            .map_err(arithmetic)?;
        self.sum = Some(
            self.sum
                .take()
                .unwrap_or_else(Decimal::zero)
                .add(&premium, &ctx)
                .map_err(arithmetic)?,
        );
        self.priced += 1;
        Ok(())
    }
    fn average(&self) -> Result<Value> {
        let Some(sum) = &self.sum else {
            return Ok(Value::Null);
        };
        let ctx = Context::new(128, Rounding::HalfEven);
        sum.mul(&Decimal::from(100_i64), &ctx)
            .and_then(|v| v.div(&Decimal::from(self.priced as i64), &ctx))
            .and_then(|v| v.to_fixed_places(2, Rounding::HalfEven))
            .map(s)
            .map_err(arithmetic)
    }
}
