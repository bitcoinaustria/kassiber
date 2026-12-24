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
/// Within how long all parts of a split move arrive.
const PARTS_US: i64 = STEPS_US[1];
/// Among more open arrivals than this some always add up by chance.
const PARTS_AMONG: usize = 64;

pub(super) struct Move {
    pub out: String,
    /// What arrived, the first part first. Nearly always one payment.
    pub inputs: Vec<String>,
    /// Sent, but neither arrived nor recorded as the fee.
    pub missing: i64,
    /// Arrived after the usual time: a weaker finding, asked more carefully.
    pub late: bool,
}

struct Payment {
    id: String,
    wallet: String,
    asset: String,
    at: i64,
    /// Without a fee the import counted into it.
    amount: i64,
    fee: i64,
    /// Several single arrivals fit it. It could still have arrived in parts.
    unsure: bool,
}

type Dismissed = BTreeSet<(String, String)>;

fn fits(out: &Payment, input: &Payment, until: i64, dismissed: &Dismissed) -> bool {
    out.wallet != input.wallet
        && out.asset == input.asset
        && (-BEFORE_US..=until).contains(&(input.at - out.at))
        && (dismissed.is_empty() || !dismissed.contains(&(out.id.clone(), input.id.clone())))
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
pub(super) fn matches(conn: &Connection, scope: &Scope<'_>) -> Result<Vec<Move>> {
    let found = rows(
        conn,
        &format!(
            "SELECT t.id,t.wallet_id,upper(t.asset) AS asset,t.occurred_at,t.direction,t.amount,t.fee,t.amount_includes_fee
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
        let fee = num(row, "fee").max(0);
        let principal = kassiber_pydecimal::RowAmounts::from_row(
            text(row, "direction"),
            num(row, "amount"),
            fee,
            num(row, "amount_includes_fee") == 1,
        )
        .principal;
        let payment = Payment {
            id: text(row, "id").into(),
            wallet: text(row, "wallet_id").into(),
            asset: text(row, "asset").into(),
            at,
            amount: principal,
            fee,
            unsure: false,
        };
        if text(row, "direction") == "outbound" {
            out.push(payment);
        } else {
            input.push(payment);
        }
    }
    let dismissed: Dismissed = rows(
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
            let range = [a.amount - slack, a.amount + a.fee];
            for &j in within(&order, |j| input[j].amount, range) {
                if open_in[j] == 0 && fits(a, &input[j], until, &dismissed) {
                    sent[i] += 1;
                    received[j] += 1;
                    partner[i] = j;
                }
            }
        }
        for (i, a) in out.iter().enumerate() {
            if open_out[i] == 0 && sent[i] == 1 && received[partner[i]] == 1 {
                found.push(Move {
                    out: a.id.clone(),
                    inputs: vec![input[partner[i]].id.clone()],
                    missing: (a.amount - input[partner[i]].amount).max(0),
                    late,
                });
            }
        }
    }
    let settled: BTreeSet<_> = found.iter().map(|m| m.out.clone()).collect();
    for (a, &n) in out.iter_mut().zip(&sent) {
        a.unsure = n > 0;
    }
    out.retain(|a| !settled.contains(&a.id));
    input.retain({
        let mut received = received.iter();
        move |_| received.next() == Some(&0)
    });
    found.extend(splits(&out, input, &dismissed));
    Ok(found)
}

/// Moves that arrived in two or three payments, among those nothing fits on
/// its own. Three amounts can add up by chance far more easily than two can be
/// equal, so the parts have to be exactly what was sent, and no other parts of
/// this send and no other send may use any of them.
fn splits(out: &[Payment], mut input: Vec<Payment>, dismissed: &Dismissed) -> Vec<Move> {
    input.sort_unstable_by_key(|b| b.at);
    let by_time: Vec<_> = (0..input.len()).collect();
    let mut claims = vec![0usize; input.len()];
    let mut found = vec![];
    for a in out {
        let near = within(
            &by_time,
            |j| input[j].at,
            [a.at - BEFORE_US, a.at + PARTS_US],
        );
        let mut open: Vec<_> = near
            .iter()
            .copied()
            .filter(|&j| input[j].amount < a.amount && fits(a, &input[j], PARTS_US, dismissed))
            .collect();
        if open.len() > PARTS_AMONG {
            // Not worth telling apart, but they are not free for others either.
            open.iter().for_each(|&j| claims[j] += 1);
            continue;
        }
        open.sort_unstable_by_key(|&j| input[j].amount);
        let (mut sums, mut first) = (0, vec![]);
        let mut sum = |parts: &[usize]| {
            parts.iter().for_each(|&j| claims[j] += 1);
            sums += 1;
            if sums == 1 {
                first = parts.to_vec();
            }
        };
        for (x, &j) in open.iter().enumerate() {
            for (y, &k) in open.iter().enumerate().skip(x + 1) {
                let rest = a.amount - input[j].amount - input[k].amount;
                if rest < 0 {
                    break;
                } else if rest == 0 {
                    sum(&[j, k]);
                } else {
                    for &l in within(&open[y + 1..], |l| input[l].amount, [rest, rest]) {
                        sum(&[j, k, l]);
                    }
                }
            }
        }
        if sums == 1 && !a.unsure {
            // They are sorted by time.
            first.sort_unstable();
            found.push((a, first));
        }
    }
    found
        .into_iter()
        .filter(|(_, parts)| parts.iter().all(|&j| claims[j] == 1))
        .map(|(a, parts)| Move {
            out: a.id.clone(),
            inputs: parts.iter().map(|&j| input[j].id.clone()).collect(),
            missing: 0,
            late: false,
        })
        .collect()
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

/// Gives every shown payment of a match the whole move, whichever side it is.
pub(super) fn attach(
    conn: &Connection,
    scope: &Scope<'_>,
    moves: &[Move],
    list: &mut [Value],
) -> Result<()> {
    let shown: BTreeSet<_> = list.iter().map(|row| text(row, "id").to_owned()).collect();
    let mut of = BTreeMap::new();
    for m in moves {
        if shown.contains(&m.out) || m.inputs.iter().any(|id| shown.contains(id)) {
            of.extend(
                std::iter::once(&m.out)
                    .chain(&m.inputs)
                    .map(|id| (id.as_str(), m)),
            );
        }
    }
    if of.is_empty() {
        return Ok(());
    }
    let terms = vec!["?"; of.len()].join(",");
    let found = rows(
        conn,
        &format!("SELECT {COLUMNS} {FROM} WHERE t.profile_id=? AND t.id IN ({terms})"),
        params_from_iter(std::iter::once(scope.profile_id).chain(of.keys().copied())),
    )?;
    let sides: BTreeMap<_, _> = found
        .iter()
        .map(|row| {
            let side = dict([
                ("id", val(row, "id")),
                ("account", val(row, "wallet")),
                ("occurredAt", val(row, "occurred_at")),
                ("amountSat", render::sat(num(row, "amount"))),
                ("feeSat", render::sat(num(row, "fee"))),
            ]);
            (text(row, "id"), side)
        })
        .collect();
    let side = |id: &String| sides.get(id.as_str()).cloned();
    for row in list {
        let Some(m) = of.get(text(row, "id")) else {
            continue;
        };
        let received: Option<Vec<_>> = m.inputs.iter().map(side).collect();
        if let (Some(sent), Some(received)) = (side(&m.out), received) {
            let whole = dict([
                ("sent", sent),
                ("received", Value::List(received)),
                ("missingSat", render::sat(m.missing)),
                ("late", Value::Bool(m.late)),
            ]);
            set(row, "match", whole);
        }
    }
    Ok(())
}
