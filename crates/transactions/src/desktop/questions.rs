//! Which unexplained payments look like one move between the owner's wallets.
//! A match only orders the owner's questions. It is never booked, and it needs
//! both payments to have no other counterpart that fits.
use super::*;

const HOUR_US: i64 = 60 * 60 * 1_000_000;
/// How long after the send the arrival may come. A step only looks at payments
/// without any candidate in the steps before, so that equal amounts moved
/// every other day still find their own arrival. 72 hours is also how far the
/// custody engine links exchange movements by amount and time. In the last
/// step next to nothing may be missing, and beyond it two equal amounts are
/// too often a coincidence.
const STEPS_US: [i64; 3] = [24 * HOUR_US, 72 * HOUR_US, 30 * 24 * HOUR_US];
/// Clocks and time zones of imported files differ.
const BEFORE_US: i64 = 2 * HOUR_US;
const FEE_SHARE: i64 = 100; // 1 %
const FEE_FLOOR_MSAT: i64 = 2_500_000;

pub(super) struct Pair {
    pub out: String,
    pub input: String,
    /// Arrived after the usual time: a weaker finding, asked more carefully.
    pub late: bool,
}

struct Payment {
    id: String,
    wallet: String,
    asset: String,
    at: i64,
    amount: i64,
    fee: i64,
}

/// The part of `order` whose key lies in the range.
fn within(order: &[usize], key: impl Fn(usize) -> i64, [from, to]: [i64; 2]) -> &[usize] {
    let start = order.partition_point(|&j| key(j) < from);
    let len = order[start..].partition_point(|&j| key(j) <= to);
    &order[start..start + len]
}

/// Every unambiguous match in the book, whatever the current filter hides: a
/// competing payment outside it still competes.
/// One that the journals already moved or converted is taken and never fits.
pub(super) fn matches(conn: &Connection, scope: &Scope<'_>) -> Result<Vec<Pair>> {
    let found = rows(
        conn,
        &format!(
            "SELECT t.id,t.wallet_id,upper(t.asset) AS asset,t.occurred_at,t.direction,t.amount,t.fee
             {FROM} WHERE t.profile_id=? AND 1 IN ({},{}) AND NOT ({} OR {})",
            sql::QUESTION,
            sql::UNARRIVED,
            sql::TRANSFER,
            sql::SWAP
        ),
        [scope.profile_id],
    )?;
    let epoch = time::instant("1970-01-01").unwrap();
    let (mut out, mut input) = (vec![], vec![]);
    for row in &found {
        // An unknown or placeholder time cannot support a match.
        let Some(at) = time::instant(text(row, "occurred_at"))
            .filter(|at| (at - epoch).unsigned_abs() >= 60_000_000)
        else {
            continue;
        };
        let payment = Payment {
            id: text(row, "id").into(),
            wallet: text(row, "wallet_id").into(),
            asset: text(row, "asset").into(),
            at,
            amount: num(row, "amount"),
            fee: num(row, "fee"),
        };
        if text(row, "direction") == "outbound" {
            out.push(payment);
        } else {
            input.push(payment);
        }
    }
    let dismissed: BTreeSet<(String, String)> = rows(
        conn,
        "SELECT out_transaction_id,in_transaction_id FROM transaction_pair_dismissals
         WHERE profile_id=? AND (expires_at IS NULL OR expires_at>strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
        [scope.profile_id],
    )?
    .iter()
    .map(|row| {
        (
            text(row, "out_transaction_id").into(),
            text(row, "in_transaction_id").into(),
        )
    })
    .collect();
    // Few payments share an amount, many share a month.
    let mut order: Vec<_> = (0..input.len()).collect();
    order.sort_unstable_by_key(|&j| input[j].amount);
    let mut found = vec![];
    let mut sent = vec![0usize; out.len()];
    let mut received = vec![0usize; input.len()];
    for (step, &until) in STEPS_US.iter().enumerate() {
        let late = step == STEPS_US.len() - 1;
        let (open_out, open_in) = (sent.clone(), received.clone());
        let mut partner = vec![0; out.len()];
        for (i, a) in out.iter().enumerate().filter(|(i, _)| open_out[*i] == 0) {
            let share = a.amount / FEE_SHARE;
            let slack = if late {
                share.min(FEE_FLOOR_MSAT)
            } else {
                share.max(FEE_FLOOR_MSAT)
            };
            // The recorded fee is known, so it is not what may be missing.
            let range = [a.amount - slack, a.amount + a.fee.max(0)];
            for &j in within(&order, |j| input[j].amount, range) {
                let b = &input[j];
                if open_in[j] == 0
                    && a.wallet != b.wallet
                    && a.asset == b.asset
                    && (-BEFORE_US..=until).contains(&(b.at - a.at))
                    && (dismissed.is_empty() || !dismissed.contains(&(a.id.clone(), b.id.clone())))
                {
                    sent[i] += 1;
                    received[j] += 1;
                    partner[i] = j;
                }
            }
        }
        for (i, a) in out.iter().enumerate() {
            if open_out[i] == 0 && sent[i] == 1 && received[partner[i]] == 1 {
                found.push(Pair {
                    out: a.id.clone(),
                    input: input[partner[i]].id.clone(),
                    late,
                });
            }
        }
    }
    Ok(found)
}

/// Which of these transactions still ask the owner something: `question`, or
/// `missing` for an exchange payout that arrived nowhere in the book.
pub fn asking(
    conn: &Connection,
    scope: &Scope<'_>,
    ids: &BTreeSet<String>,
) -> Result<BTreeMap<String, &'static str>> {
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let list = Value::List(ids.iter().map(|id| s(id.as_str())).collect());
    let found = rows(
        conn,
        &format!(
            "SELECT t.id,{} AS missing {FROM} WHERE t.profile_id=? AND 1 IN ({},{})
             AND t.id IN (SELECT value FROM json_each(?))",
            sql::UNARRIVED,
            sql::QUESTION,
            sql::UNARRIVED
        ),
        [scope.profile_id, &crate::metadata::json(&list)?],
    )?;
    Ok(found
        .iter()
        .map(|row| {
            let state = if num(row, "missing") == 1 {
                "missing"
            } else {
                "question"
            };
            (text(row, "id").to_owned(), state)
        })
        .collect())
}

/// Gives every shown payment of a match what a card needs of the other one.
pub(super) fn attach(
    conn: &Connection,
    scope: &Scope<'_>,
    pairs: &[Pair],
    list: &mut [Value],
) -> Result<()> {
    let shown: BTreeSet<_> = list.iter().map(|row| text(row, "id").to_owned()).collect();
    let mut wanted = BTreeMap::new();
    for Pair { out, input, late } in pairs {
        if shown.contains(out) {
            wanted.insert(input.as_str(), (out.as_str(), *late));
        }
        if shown.contains(input) {
            wanted.insert(out.as_str(), (input.as_str(), *late));
        }
    }
    if wanted.is_empty() {
        return Ok(());
    }
    let terms = vec!["?"; wanted.len()].join(",");
    let found = rows(
        conn,
        &format!("SELECT {COLUMNS} {FROM} WHERE t.profile_id=? AND t.id IN ({terms})"),
        params_from_iter(std::iter::once(scope.profile_id).chain(wanted.keys().copied())),
    )?;
    let sides: BTreeMap<_, _> = found
        .iter()
        .map(|row| {
            let (id, late) = wanted[text(row, "id")];
            let side = dict([
                ("id", val(row, "id")),
                ("account", val(row, "wallet")),
                ("occurredAt", val(row, "occurred_at")),
                ("amountSat", render::sat(num(row, "amount"))),
                ("feeSat", render::sat(num(row, "fee"))),
                ("late", Value::Bool(late)),
            ]);
            (id, side)
        })
        .collect();
    for row in list {
        if let Some(side) = sides.get(text(row, "id")) {
            set(row, "match", side.clone());
        }
    }
    Ok(())
}
