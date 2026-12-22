//! Which unexplained payments look like one move between the owner's wallets.
//! A match only orders the owner's questions. It is never booked, and it needs
//! both payments to have no other counterpart that fits.
use super::*;

/// The same limits as the desktop's "close match" when linking by hand.
const BEFORE_US: i64 = 60 * 60 * 1_000_000;
const AFTER_US: i64 = 24 * BEFORE_US;
const FEE_SHARE: i64 = 100; // 1 %
const FEE_FLOOR_MSAT: i64 = 2_500_000;

struct Payment {
    id: String,
    wallet: String,
    asset: String,
    at: i64,
    amount: i64,
    fee: i64,
}

fn fits(out: &Payment, input: &Payment) -> bool {
    let gap = input.at - out.at;
    let cost = out.amount + out.fee - input.amount;
    out.wallet != input.wallet
        && out.asset == input.asset
        && (-BEFORE_US..=AFTER_US).contains(&gap)
        && cost >= 0
        && cost <= (out.amount / FEE_SHARE).max(FEE_FLOOR_MSAT)
}

/// Outbound id to inbound id for every unambiguous match in the book, whatever
/// the current filter hides: a competing payment outside it still competes.
/// One that the journals already moved or converted is taken and never fits.
pub(super) fn matches(conn: &Connection, scope: &Scope<'_>) -> Result<Vec<(String, String)>> {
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
    input.sort_unstable_by_key(|p| p.at);
    let mut partner = vec![None; out.len()];
    let mut claims = vec![0usize; input.len()];
    for (i, sent) in out.iter().enumerate() {
        let start = input.partition_point(|p| p.at < sent.at - BEFORE_US);
        let mut fitting = 0;
        for (j, received) in input.iter().enumerate().skip(start) {
            if received.at > sent.at + AFTER_US {
                break;
            }
            if fits(sent, received) && !dismissed.contains(&(sent.id.clone(), received.id.clone()))
            {
                claims[j] += 1;
                fitting += 1;
                partner[i] = Some(j);
            }
        }
        if fitting != 1 {
            partner[i] = None;
        }
    }
    Ok(out
        .into_iter()
        .zip(partner)
        .filter_map(|(sent, j)| {
            let j = j.filter(|&j| claims[j] == 1)?;
            Some((sent.id, input[j].id.clone()))
        })
        .collect())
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
    pairs: &[(String, String)],
    list: &mut [Value],
) -> Result<()> {
    let shown: BTreeSet<_> = list.iter().map(|row| text(row, "id").to_owned()).collect();
    let mut wanted = BTreeMap::new();
    for (out, input) in pairs {
        if shown.contains(out) {
            wanted.insert(input.as_str(), out.as_str());
        }
        if shown.contains(input) {
            wanted.insert(out.as_str(), input.as_str());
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
            let side = dict([
                ("id", val(row, "id")),
                ("account", val(row, "wallet")),
                ("occurredAt", val(row, "occurred_at")),
                ("amountSat", render::sat(num(row, "amount"))),
                ("feeSat", render::sat(num(row, "fee"))),
            ]);
            (wanted[text(row, "id")], side)
        })
        .collect();
    for row in list {
        if let Some(side) = sides.get(text(row, "id")) {
            set(row, "match", side.clone());
        }
    }
    Ok(())
}
