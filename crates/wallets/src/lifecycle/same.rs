//! Which entries of the book are one wallet, and which statement of a
//! transaction counts where they are
//! (docs/reference/chain-observers.md#one-wallet-that-arrived-twice).
use super::*;
use kassiber_store::rusqlite::types::ValueRef;
use std::collections::{BTreeMap, BTreeSet};

/// Why the journal processing leaves a copy out.
pub const COPY_REASON: &str =
    "Auto-resolved: another wallet of this book holds the same transaction, so this copy is not counted.";
/// Why the counted copy got what the owner stated on the other one.
pub const CARRY_REASON: &str =
    "Auto-resolved: stated on this wallet's other entry for the same transaction.";
/// Why row `t` is excluded, by the last word on it.
pub const EXCLUDED_BY: &str = "coalesce((SELECT e.reason FROM transaction_edit_events e \
    CROSS JOIN transaction_edit_fields f ON f.event_id=e.id AND f.field='excluded' \
    WHERE e.transaction_id=t.id ORDER BY e.rowid DESC LIMIT 1),'')";

/// The owner's facts a row can state in its own columns, as `carry` fills them.
const FACTS: [&str; 5] = [
    "kind_override",
    "taxability_override",
    "at_regime_override",
    "at_category_override",
    PRICE,
];
pub const PRICE: &str = "price";
/// A price a file stated. It fills a blank and contradicts nothing.
pub const QUOTE: &str = "quote";
/// What a source calls the movement, where that decides its tax. Like a quote
/// it fills a blank, but two sources that say it apart contradict each other.
pub const KIND: &str = "source_kind";
const TAX_KINDS: [&str; 21] = [
    "airdrop",
    "buy",
    "customer_payment",
    "donation",
    "fee",
    "gift",
    "hard_fork",
    "hardfork",
    "income",
    "interest",
    "lending_interest",
    "lost",
    "mining",
    "mining_reward",
    "refund",
    "routing_income",
    "sell",
    "spend",
    "staking",
    "stolen",
    "wages",
];
/// Puts the kind `?1` a source gave the same transaction on row `?2`.
pub const KIND_SQL: &str =
    "UPDATE transactions SET kind_override=?1 WHERE id=?2 AND coalesce(kind_override,'')=''";
/// Why the counted copy got it. Its own words, for this is no fact of the owner's.
pub const KIND_REASON: &str =
    "Auto-resolved: another source of this wallet calls the same transaction this.";

/// Transaction id and asset; or time, direction, amount and fee (`true`).
pub(super) type Event = (String, String, bool);

#[derive(Clone, PartialEq)]
enum Left {
    Counts,
    /// Left out by an earlier run as a copy of these rows.
    Copy(Vec<String>),
    /// Excluded by the owner, or by another rule.
    Owner,
}
#[derive(Clone)]
pub(super) struct Row {
    pub id: String,
    /// What it changed in the wallet, in msat.
    pub change: i64,
    /// Wasabi states its wallet's whole net change, whichever keys are known.
    pub wasabi: bool,
    /// Time, direction, amount and fee: all a row without an id has.
    plain: String,
    left: Left,
    /// The owner's tax facts: classification, own price, loan mark.
    pub facts: BTreeMap<&'static str, String>,
    /// Whether a source or the owner priced it, not the rate cache.
    pub priced: bool,
    /// The source's own classification, unless the owner gave another.
    pub kind: Option<String>,
    /// Facts it took over from another entry: the value it got, and from which row.
    taken: BTreeMap<String, (String, String)>,
    /// A custody review uses it.
    reviewed: bool,
}
pub(super) struct Member {
    pub wallet: Wallet,
    pub keyed: bool,
    pub archived: bool,
    pub rows: BTreeMap<Event, Vec<Row>>,
    /// Whether `rows` holds every row of the wallet.
    pub whole: bool,
    /// Scripts and outputs its coins and observed transactions show as its own.
    scripts: BTreeSet<String>,
    /// What its keys watch.
    watches: BTreeSet<String>,
}
impl Row {
    /// Whether `other` can stand for this row without losing or bending what
    /// this row's source calls the movement.
    pub fn kind_fits(&self, other: &Row) -> bool {
        let stated = other.facts.get("kind_override");
        // What it took over from a source is still that source's word.
        let taken = other.taken.get(KIND).map(|(kind, _)| kind);
        let known = match stated {
            Some(stated) if Some(stated) == taken => Some(stated),
            Some(_) => return true,
            None => other.kind.as_ref(),
        };
        self.kind.is_none() || known.is_none() || self.kind.as_ref() == known
    }
    /// Whether `other` says nothing yet that this row's source does.
    pub fn kind_new(&self, other: &Row) -> bool {
        self.kind.is_some() && other.kind.is_none() && !other.facts.contains_key("kind_override")
    }
}
impl Member {
    pub fn wasabi(&self) -> bool {
        self.rows.values().flatten().any(|row| row.wasabi)
    }
    fn network(&self) -> String {
        match self.wallet.config["network"].as_str() {
            None | Some("" | "main" | "mainnet") => "main".to_owned(),
            Some(other) => other.to_lowercase(),
        }
    }
}
pub(super) fn moved<'a>(rows: impl IntoIterator<Item = &'a Row>) -> i128 {
    rows.into_iter().map(|row| i128::from(row.change)).sum()
}

/// The wallets that can be one with another. Processing runs this on every
/// book, so a wallet or row it cannot read stays out instead of failing.
pub(super) fn members(conn: &Connection, profile: &str) -> Result<Vec<Member>, AppError> {
    let ids: Vec<String> = conn
        .prepare(
            "SELECT id FROM wallets WHERE profile_id=? AND typeof(label)='text'
             AND (config_json IS NULL OR CASE WHEN typeof(config_json)='text'
               AND json_valid(config_json) THEN json_type(config_json)='object' END)
             ORDER BY created_at,rowid",
        )
        .map_err(database_error)?
        .query_map([profile], |r| r.get(0))
        .map_err(database_error)?
        .collect::<Result<_, _>>()
        .map_err(database_error)?;
    let mut members = vec![];
    for id in ids {
        let wallet = load(conn, profile, &id)?;
        let bitcoin = wallet.config["chain"].is_null() || wallet.config["chain"] == "bitcoin";
        if keys::TAKES_KEYS.contains(&wallet.kind.as_str())
            && bitcoin
            && config::optional_text(wallet.config.get("sync_source")).is_none()
        {
            members.push(Member {
                keyed: !keys::stored(&wallet.config).is_empty(),
                archived: config::boolean(wallet.config.get("deprecated")).unwrap_or(true),
                watches: keys::watched(&wallet.config),
                wallet,
                rows: BTreeMap::new(),
                whole: true,
                scripts: BTreeSet::new(),
            });
        }
    }
    // Wallets that only have keys are told apart by their scripts already.
    let imported = |m: &Member| {
        !m.keyed
            || m.wallet.config["histories"]
                .as_array()
                .is_some_and(|h| !h.is_empty())
    };
    if members.len() < 2 || !members.iter().any(imported) {
        return Ok(vec![]);
    }
    let stated = statements(conn, profile)?;
    for member in &mut members {
        read(conn, member, &stated)?;
    }
    Ok(members)
}

/// What other tables say about the book's transactions.
struct Stated {
    marks: BTreeMap<String, String>,
    reviews: BTreeSet<String>,
    taken: BTreeMap<String, BTreeMap<String, (String, String)>>,
    copy_of: BTreeMap<String, Vec<String>>,
}
fn statements(conn: &Connection, profile: &str) -> Result<Stated, AppError> {
    let mut marks = BTreeMap::<String, String>::new();
    let sql = if kassiber_store::optional::present(conn, kassiber_store::optional::LOAN_REPAYMENTS)
        .map_err(|e| AppError::new(e.code, e.message))?
    {
        "SELECT l.transaction_id,l.role || coalesce(':' || r.payment_msat || ':' || r.interest_msat,'')
         FROM loan_legs l LEFT JOIN loan_repayments r ON r.leg_id=l.id
            AND r.profile_id=l.profile_id AND r.transaction_id=l.transaction_id
         WHERE l.profile_id=? AND l.deleted_at IS NULL ORDER BY 1,2"
    } else {
        "SELECT transaction_id,role FROM loan_legs WHERE profile_id=? AND deleted_at IS NULL ORDER BY 1,2"
    };
    let rows = conn
        .prepare(sql)
        .map_err(database_error)?
        .query_map([profile], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(database_error)?
        .collect::<Result<Vec<(String, String)>, _>>()
        .map_err(database_error)?;
    for (id, role) in rows {
        let known = marks.entry(id).or_default();
        known.push(' ');
        known.push_str(&role);
    }
    let reviews = conn
        .prepare(
            "SELECT DISTINCT coalesce(leg.anchor_transaction_id,leg.transaction_id)
             FROM custody_component_legs leg JOIN custody_components component
               ON component.id=leg.component_id
             WHERE component.profile_id=? AND component.state='active'
               AND coalesce(leg.anchor_transaction_id,leg.transaction_id) IS NOT NULL",
        )
        .map_err(database_error)?
        .query_map([profile], |r| r.get(0))
        .map_err(database_error)?
        .collect::<Result<_, _>>()
        .map_err(database_error)?;
    let mut taken = BTreeMap::<String, BTreeMap<String, (String, String)>>::new();
    let mut copy_of = BTreeMap::new();
    let edits = conn
        .prepare(&format!(
            "SELECT e.transaction_id,e.reason<>?3,
               CASE WHEN e.reason=?4 THEN '{KIND}' ELSE f.field END,coalesce(f.after_value,''),
               coalesce(f.diff_json,'')
             FROM transaction_edit_events e CROSS JOIN transaction_edit_fields f ON f.event_id=e.id
             WHERE e.profile_id=?1 AND e.reason IN (?2,?3,?4) ORDER BY e.rowid"
        ))
        .map_err(database_error)?
        .query_map([profile, CARRY_REASON, COPY_REASON, KIND_REASON], |r| {
            Ok((
                r.get(0)?,
                r.get::<_, bool>(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get::<_, String>(4)?,
            ))
        })
        .map_err(database_error)?
        .collect::<Result<Vec<(String, bool, String, String, String)>, _>>()
        .map_err(database_error)?;
    for (id, carried, field, value, diff) in edits {
        let diff: Value = serde_json::from_str(&diff).unwrap_or_default();
        let of = diff["copy_of"].as_array().into_iter().flatten();
        let mut of: Vec<String> = of.filter_map(Value::as_str).map(str::to_owned).collect();
        if carried {
            let (field, value) = internal(&field, &value);
            let from = of.pop().unwrap_or_default();
            taken.entry(id).or_default().insert(field, (value, from));
        } else {
            copy_of.insert(id, of);
        }
    }
    Ok(Stated {
        marks,
        reviews,
        taken,
        copy_of,
    })
}

/// The names the transaction history uses for the facts a row can take over,
/// so the owner can read and undo each like an edit of their own.
const EDITS: [(&str, &str); 4] = [
    ("kind_override", "kind"),
    ("taxability_override", "taxable"),
    ("at_regime_override", "at_regime"),
    ("at_category_override", "at_category"),
];
/// A fact as the transaction history states it: field and JSON value.
pub fn edit_of(fact: &str, value: &str) -> (String, String) {
    let field = EDITS.iter().find(|(column, _)| *column == fact);
    let value = match (fact, value) {
        (_, "") if field.is_some() => Value::Null,
        ("taxability_override", value) => json!(value != "0"),
        _ => json!(value),
    };
    (field.map_or(fact, |f| f.1).to_owned(), value.to_string())
}
/// The inverse of [`edit_of`].
fn internal(field: &str, value: &str) -> (String, String) {
    let fact = EDITS
        .iter()
        .find(|(_, name)| *name == field)
        .map_or(field, |f| f.0);
    let value = match serde_json::from_str(value).unwrap_or_default() {
        Value::Bool(yes) => i64::from(yes).to_string(),
        Value::String(text) => text,
        _ => String::new(),
    };
    (fact.to_owned(), value)
}

fn read(conn: &Connection, member: &mut Member, stated: &Stated) -> Result<(), AppError> {
    let wallet = &member.wallet.id;
    let debit = kassiber_pydecimal::wallet_debit_msat_sql("");
    let sql = format!(
        "SELECT id,plain,CASE WHEN named THEN lower(external_id) END,upper(asset),
           CASE WHEN direction='outbound' THEN -{debit} ELSE amount END,
           coalesce(raw_json LIKE '%\"wasabi_gethistory\"%',0),
           CASE WHEN excluded=0 THEN 0 WHEN {EXCLUDED_BY}=?2 THEN 1 ELSE 2 END,
           kind_override,taxability_override,at_regime_override,at_category_override,
           CASE WHEN fiat_price_source='manual'
             THEN coalesce(fiat_rate_exact,fiat_rate,fiat_value_exact,fiat_value) END,
           coalesce(fiat_price_source,'')<>'rates_cache'
             AND coalesce(fiat_rate_exact,fiat_rate,fiat_value_exact,fiat_value) IS NOT NULL,
           CASE WHEN coalesce(kind_override,'')='' AND typeof(kind)='text' THEN kind END
         FROM (SELECT *,occurred_at||' '||direction||' '||amount||' '||coalesce(fee,0) AS plain,
             coalesce(typeof(external_id)='text' AND length(external_id)=64
               AND external_id NOT GLOB '*[^0-9a-fA-F]*',0) AS named
           FROM transactions WHERE wallet_id=?1 AND typeof(asset)='text'
             AND typeof(amount)='integer' AND typeof(coalesce(fee,0))='integer'
             AND typeof(occurred_at)='text' AND typeof(direction)='text') t
         ORDER BY occurred_at,created_at,id"
    );
    let rows = conn
        .prepare_cached(&sql)
        .map_err(database_error)?
        .query_map([wallet.as_str(), COPY_REASON], |r| {
            let id: String = r.get(0)?;
            let plain: String = r.get(1)?;
            let named: Option<String> = r.get(2)?;
            let nameless = named.is_none();
            let event = (named.unwrap_or_else(|| plain.clone()), r.get(3)?, nameless);
            let mut facts = BTreeMap::new();
            for (n, fact) in FACTS.iter().enumerate() {
                let value = match r.get_ref(7 + n)? {
                    ValueRef::Text(text) => String::from_utf8_lossy(text).into_owned(),
                    ValueRef::Integer(n) => n.to_string(),
                    ValueRef::Real(n) => n.to_string(),
                    _ => String::new(),
                };
                // 90000 and 90000.00 are one price.
                let value = match value.trim_end_matches('0') {
                    short if *fact == PRICE && value.contains('.') => {
                        short.trim_end_matches('.').to_owned()
                    }
                    _ => value,
                };
                if !value.is_empty() {
                    facts.insert(*fact, value);
                }
            }
            facts.extend(stated.marks.get(&id).map(|mark| ("loan", mark.clone())));
            Ok((
                event,
                Row {
                    reviewed: stated.reviews.contains(&id),
                    taken: stated.taken.get(&id).cloned().unwrap_or_default(),
                    facts,
                    priced: r.get(12)?,
                    kind: r
                        .get::<_, Option<String>>(13)?
                        .map(|kind| kind.trim().to_lowercase().replace(['-', ' '], "_"))
                        .filter(|kind| TAX_KINDS.contains(&kind.as_str())),
                    change: r.get(4)?,
                    wasabi: r.get(5)?,
                    left: match r.get(6)? {
                        0 => Left::Counts,
                        1 => Left::Copy(stated.copy_of.get(&id).cloned().unwrap_or_default()),
                        _ => Left::Owner,
                    },
                    id,
                    plain,
                },
            ))
        })
        .map_err(database_error)?
        .collect::<Result<Vec<(Event, Row)>, _>>()
        .map_err(database_error)?;
    let all: i64 = conn
        .query_row(
            "SELECT count(*) FROM transactions WHERE wallet_id=?",
            [wallet],
            |r| r.get(0),
        )
        .map_err(database_error)?;
    let whole = usize::try_from(all).is_ok_and(|all| all == rows.len());
    let shown = conn
        .prepare_cached(
            "SELECT cast(script_pubkey AS text),cast(address AS text),
               lower(txid)||':'||vout FROM wallet_utxos WHERE wallet_id=?1
             UNION SELECT cast(owned.value AS text),NULL,NULL FROM transactions t
               JOIN json_each(CASE WHEN typeof(t.raw_json)='text' AND json_valid(t.raw_json)
                 THEN t.raw_json ELSE '{}' END,'$.observer_owned_scripts') owned
               WHERE t.wallet_id=?1",
        )
        .map_err(database_error)?
        .query_map([wallet], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(database_error)?
        .collect::<Result<Vec<(Option<String>, Option<String>, Option<String>)>, _>>()
        .map_err(database_error)?;
    member.whole = whole;
    for (event, row) in rows {
        member.rows.entry(event).or_default().push(row);
    }
    for (script, address, output) in shown {
        member.scripts.extend(output);
        member.scripts.extend(
            script
                .filter(|s| !s.is_empty())
                .map(|s| s.to_lowercase())
                .or_else(|| config::bitcoin_address_script(&address?)),
        );
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Same {
    No,
    /// Only receipts agree. One wallet looks like this, and so do two that are
    /// always paid together.
    Maybe,
    Yes,
}

/// What two entries alone show. A shared script or output proves one wallet.
/// So do two movements with the same net change in half of the shorter history
/// when one of them spends: the other side of a payment between two own
/// wallets has the opposite sign, and two wallets that spend in one
/// transaction do not spend the same. A copy left out by an earlier run names
/// the row it repeats, which keeps a proof that has gone since, such as a coin
/// that was spent.
pub(super) fn same(a: &Member, b: &Member) -> Same {
    if a.network() != b.network() || a.keyed && b.keyed && !a.wasabi() && !b.wasabi() {
        return Same::No;
    }
    if !a.scripts.is_disjoint(&b.scripts) {
        return Same::Yes;
    }
    let mut named = [0, 0];
    for (count, member) in named.iter_mut().zip([a, b]) {
        *count = member.rows.keys().filter(|event| !event.2).count();
    }
    let shorter = named[0].min(named[1]);
    let (mut agreed, mut spends) = (0, false);
    for (event, rows) in a.rows.iter().filter(|(event, _)| !event.2) {
        let Some(others) = b.rows.get(event) else {
            continue;
        };
        // An earlier run left one out as the copy of the other.
        let copy = |rows: &[Row], of: &[Row]| {
            rows.iter().any(|row| match &row.left {
                Left::Copy(ids) => of.iter().any(|row| ids.contains(&row.id)),
                _ => false,
            })
        };
        if copy(rows, others) || copy(others, rows) {
            return Same::Yes;
        }
        if moved(rows) == moved(others) {
            agreed += 1;
            spends |= moved(rows) < 0;
        }
    }
    if agreed < 2 || agreed * 2 < shorter {
        Same::No
    } else if spends {
        Same::Yes
    } else if agreed == shorter && (a.scripts.is_empty() || b.scripts.is_empty()) {
        Same::Maybe
    } else {
        Same::No
    }
}

/// The entries that are one wallet, each group in order of age. Wasabi states
/// one net change for all its accounts, which can be wallets of their own
/// here. Accounts belong to it when their changes in one transaction add up to
/// it exactly, one of them spends there, and it knows all they did before its
/// last transaction. One payout to several wallets adds up as well, so receipts
/// prove nothing here either.
pub(super) fn groups(members: &[Member]) -> Vec<Vec<usize>> {
    let mut group: Vec<usize> = (0..members.len()).collect();
    let join = |a: usize, b: usize, group: &mut Vec<usize>| {
        let (from, into) = (group[a].max(group[b]), group[a].min(group[b]));
        for of in group.iter_mut().filter(|of| **of == from) {
            *of = into;
        }
    };
    for a in 0..members.len() {
        for b in a + 1..members.len() {
            if same(&members[a], &members[b]) == Same::Yes {
                join(a, b, &mut group);
            }
        }
    }
    for (history, member) in members.iter().enumerate() {
        let wasabi = member.rows.values().flatten().filter(|row| row.wasabi);
        let last = wasabi.map(|row| row.plain.as_str()).max().unwrap_or("");
        let known = |account: &Member| {
            let mut rows = account.rows.iter();
            rows.all(|(event, rows)| {
                event.2 || rows[0].plain.as_str() > last || member.rows.contains_key(event)
            })
        };
        for (event, rows) in &member.rows {
            if event.2 || !rows.iter().any(|row| row.wasabi) {
                continue;
            }
            let accounts: Vec<(usize, i128)> = members
                .iter()
                .enumerate()
                .filter(|(n, m)| {
                    *n != history && m.keyed && m.network() == member.network() && known(m)
                })
                .filter_map(|(n, m)| Some((n, moved(m.rows.get(event)?))))
                .collect();
            if accounts.len() < 2 || accounts.len() > 6 {
                continue;
            }
            let mut found = (1u32..1 << accounts.len()).filter(|set| {
                let part: Vec<i128> = accounts
                    .iter()
                    .enumerate()
                    .filter(|(n, _)| set & (1 << n) != 0)
                    .map(|(_, (_, moved))| *moved)
                    .collect();
                part.len() > 1
                    && part.iter().any(|moved| *moved < 0)
                    && part.iter().sum::<i128>() == moved(rows)
            });
            if let (Some(set), None) = (found.next(), found.next()) {
                for (n, (account, _)) in accounts.iter().enumerate() {
                    if set & (1 << n) != 0 {
                        join(history, *account, &mut group);
                    }
                }
            }
        }
    }
    let mut groups = BTreeMap::<usize, Vec<usize>>::new();
    for (n, of) in group.into_iter().enumerate() {
        groups.entry(of).or_default().push(n);
    }
    groups
        .into_values()
        .filter(|group| group.len() > 1)
        .collect()
}

/// Entries that are or may be one wallet, `{wallet_id, wallet, same_as_id,
/// same_as, certain}`: `same_as` is the oldest one.
pub fn duplicate_wallets(conn: &Connection, profile: &str) -> Result<Vec<Value>, AppError> {
    let members = members(conn, profile)?;
    let groups = groups(&members);
    let mut pairs: Vec<(usize, usize, bool)> = groups
        .iter()
        .flat_map(|group| group[1..].iter().map(|n| (group[0], *n, true)))
        .collect();
    for a in 0..members.len() {
        for b in a + 1..members.len() {
            let known = groups.iter().any(|g| g.contains(&a) && g.contains(&b));
            if !known && same(&members[a], &members[b]) == Same::Maybe {
                pairs.push((a, b, false));
            }
        }
    }
    Ok(pairs
        .into_iter()
        .map(|(a, b, certain)| {
            let (first, second) = (&members[a].wallet, &members[b].wallet);
            json!({"wallet_id": second.id, "wallet": second.label, "same_as_id": first.id,
                "same_as": first.label, "certain": certain})
        })
        .collect())
}

/// What the entries of one wallet count.
#[derive(Default)]
pub struct Counted {
    /// Rows that repeat what another entry states, with the rows they repeat.
    pub copies: BTreeMap<String, Vec<String>>,
    /// Facts the counted row takes over from a copy.
    pub carry: Vec<Carry>,
    /// Copies with a tax fact, loan mark or review that the counted row
    /// contradicts or cannot take over.
    pub conflicts: BTreeSet<String>,
    /// The entries of each wallet, by id.
    pub wallets: Vec<BTreeSet<String>>,
}

pub struct Carry {
    pub from: String,
    pub to: String,
    /// A column, [`PRICE`], [`QUOTE`] or [`KIND`].
    pub fact: &'static str,
    /// What the copy says; empty where the owner cleared it.
    pub value: String,
}

/// Who states a transaction: all keyed accounts together, one entry's file,
/// or a second entry with the same key.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    Keys,
    File(usize),
    Again,
}
struct Statement<'a> {
    source: Source,
    rows: Vec<&'a Row>,
}
impl Statement<'_> {
    fn moved(&self) -> i128 {
        moved(self.rows.iter().copied())
    }
    fn wasabi(&self) -> bool {
        self.rows.iter().any(|row| row.wasabi)
    }
    fn reviewed(&self) -> bool {
        let mut rows = self.rows.iter();
        rows.any(|row| row.reviewed || row.facts.contains_key("loan"))
    }
    fn left_out(&self) -> usize {
        let rows = self.rows.iter();
        rows.filter(|row| row.left == Left::Owner).count()
    }
}

/// Decides for every transaction which statement counts.
pub fn counted(conn: &Connection, profile: &str) -> Result<Counted, AppError> {
    let members = members(conn, profile)?;
    let mut counted = Counted::default();
    for group in groups(&members) {
        let group: Vec<&Member> = group.iter().map(|n| &members[*n]).collect();
        counted
            .wallets
            .push(group.iter().map(|m| m.wallet.id.clone()).collect());
        count(&group, &mut counted);
    }
    Ok(counted)
}

fn count(group: &[&Member], counted: &mut Counted) {
    let mut events = BTreeMap::<Event, Vec<(usize, Vec<&Row>)>>::new();
    for (n, member) in group.iter().enumerate() {
        for (event, rows) in &member.rows {
            let of = events.entry(event.clone()).or_default();
            of.push((n, rows.iter().collect()));
        }
    }
    name(&mut events);
    // Of keyed entries that watch one key, the one with most keys speaks.
    let mut keyed: Vec<usize> = (0..group.len()).filter(|n| group[*n].keyed).collect();
    keyed.sort_by_key(|n| std::cmp::Reverse(group[*n].watches.len()));
    let stated: Vec<(bool, Vec<Statement<'_>>)> = events
        .into_iter()
        .map(|((_, _, nameless), of)| (nameless, statements_of(group, &keyed, of)))
        .collect();
    let order = speakers(&stated);
    for (nameless, statements) in stated {
        if statements.len() > 1 {
            choose(&statements, nameless, &order, counted);
        }
    }
}

fn statements_of<'a>(
    group: &[&Member],
    keyed: &[usize],
    of: Vec<(usize, Vec<&'a Row>)>,
) -> Vec<Statement<'a>> {
    let mut statements = vec![];
    let mut keys = vec![];
    let mut spoken = BTreeSet::new();
    let file = |n: &usize, rows: &[&Row]| !group[*n].keyed || rows.iter().any(|row| row.wasabi);
    for n in keyed {
        for (_, rows) in of.iter().filter(|(of, rows)| of == n && !file(n, rows)) {
            if spoken.is_disjoint(&group[*n].watches) {
                spoken.extend(group[*n].watches.iter().cloned());
                keys.extend(rows);
            } else {
                statements.push(Statement {
                    source: Source::Again,
                    rows: rows.clone(),
                });
            }
        }
    }
    if !keys.is_empty() {
        statements.push(Statement {
            source: Source::Keys,
            rows: keys,
        });
    }
    for (n, rows) in of.into_iter().filter(|(n, rows)| file(n, rows)) {
        statements.push(Statement {
            source: Source::File(n),
            rows,
        });
    }
    statements
}

/// Who speaks for the wallet, in order. One entry states all it can: the
/// journals keep lots per entry, so a receipt here and its spend there would
/// not meet. The keys see the chain and speak first, unless they miss an
/// account that Wasabi knows. Then comes the longest history, a reviewed one
/// before others.
fn speakers(stated: &[(bool, Vec<Statement<'_>>)]) -> Vec<Source> {
    let mut files = BTreeMap::<usize, (usize, usize)>::new();
    let (mut events, mut short, mut keys) = (0, None, false);
    for (_, statements) in stated {
        events += 1;
        let seen = statements.iter().find(|s| s.source == Source::Keys);
        keys |= seen.is_some();
        for statement in statements {
            let Source::File(n) = statement.source else {
                continue;
            };
            let of = files.entry(n).or_default();
            of.0 += 1;
            of.1 += usize::from(statement.reviewed());
            if statement.wasabi() && seen.is_some_and(|keys| keys.moved() != statement.moved()) {
                short = short.or(Some(n));
            }
        }
    }
    let reviewed = |source: Source| {
        let mut all = stated.iter().flat_map(|(_, statements)| statements);
        all.any(|s| s.source == source && s.reviewed())
    };
    let mut order: Vec<usize> = files.keys().copied().collect();
    order.sort_by_key(|n| std::cmp::Reverse(files[n]));
    // A history that has everything keeps its reviews in place.
    let whole = order
        .iter()
        .copied()
        .find(|n| files[n].0 == events && files[n].1 > 0 && !reviewed(Source::Keys));
    let first = short.or(whole).map(Source::File);
    let keys = keys.then_some(Source::Keys);
    let mut speakers: Vec<Source> = first.into_iter().chain(keys).collect();
    speakers.extend(
        order
            .into_iter()
            .map(Source::File)
            .filter(|s| Some(*s) != first),
    );
    speakers.push(Source::Again);
    speakers
}

/// Files without transaction ids name a payment only by its time, direction,
/// amount and fee. Where another entry has just that payment with its id, it
/// is the same one.
fn name(events: &mut BTreeMap<Event, Vec<(usize, Vec<&Row>)>>) {
    let mut ids = BTreeMap::<(String, String), Vec<Event>>::new();
    for (event, of) in events.iter().filter(|(event, _)| !event.2) {
        for (_, rows) in of {
            if let [row] = rows.as_slice() {
                let same = ids.entry((row.plain.clone(), event.1.clone())).or_default();
                if !same.contains(event) {
                    same.push(event.clone());
                }
            }
        }
    }
    let nameless: Vec<Event> = events.keys().filter(|event| event.2).cloned().collect();
    for event in nameless {
        let Some(ids) = ids.get(&(event.0.clone(), event.1.clone())) else {
            continue;
        };
        for (n, rows) in events.remove(&event).unwrap_or_default() {
            let mut rows = rows.into_iter();
            for id in ids {
                let of = events.get_mut(id).expect("a named event");
                if of.iter().any(|(m, _)| *m == n) {
                    continue;
                }
                match rows.next() {
                    Some(row) => of.push((n, vec![row])),
                    None => break,
                }
            }
            let rest: Vec<&Row> = rows.collect();
            if !rest.is_empty() {
                events.entry(event.clone()).or_default().push((n, rest));
            }
        }
    }
}

fn choose(statements: &[Statement<'_>], nameless: bool, order: &[Source], counted: &mut Counted) {
    let ids = |statement: &Statement<'_>| -> Vec<String> {
        statement.rows.iter().map(|row| row.id.clone()).collect()
    };
    let mut leave_out = |statement: &Statement<'_>, of: Vec<String>| {
        for row in statement.rows.iter().filter(|r| r.left != Left::Owner) {
            counted.copies.insert(row.id.clone(), of.clone());
        }
    };
    // Excluding one copy means the transaction, not the copy.
    if let Some(gone) = statements.iter().find(|s| s.left_out() == s.rows.len()) {
        for statement in statements {
            leave_out(statement, ids(gone));
        }
        return;
    }
    let most = statements.iter().map(|s| s.rows.len()).max();
    let rank = |s: &Statement<'_>| {
        let speaker = order.iter().position(|source| *source == s.source);
        // Without ids the entry with more equal rows has the payments of all.
        let short = nameless && Some(s.rows.len()) != most;
        (s.left_out() == 0, short, speaker)
    };
    let Some(chosen) = (0..statements.len()).min_by_key(|n| rank(&statements[*n])) else {
        return;
    };
    for (n, statement) in statements.iter().enumerate() {
        if n == chosen {
            continue;
        }
        leave_out(statement, ids(&statements[chosen]));
        let kept = &statements[chosen].rows;
        for row in &statement.rows {
            let one = match kept.as_slice() {
                [kept] if statement.rows.len() == 1 => Some(*kept),
                _ => None,
            };
            if !take_over(row, one, kept, &mut counted.carry) || row.reviewed {
                counted.conflicts.insert(row.id.clone());
            }
        }
    }
}

/// What the owner stated on the copy `row` holds for the counted rows `kept`
/// too, and follows when the owner changes it there. False where the two
/// contradict each other. `one` is the counted row that can take a fact over.
fn take_over(row: &Row, one: Option<&Row>, kept: &[&Row], carry: &mut Vec<Carry>) -> bool {
    let mut agree = true;
    // Only the entry it came from can change it later.
    let taken = |fact: &str| {
        let (value, from) = one?.taken.get(fact)?;
        (*from == row.id).then_some(value)
    };
    let mut put = |kept: &Row, fact: &'static str, value: &str| {
        // Two copies that state it apart contradict each other.
        let mut known = carry.iter().filter(|c| c.to == kept.id && c.fact == fact);
        if let Some(known) = known.next() {
            return known.value == value;
        }
        carry.push(Carry {
            from: row.id.clone(),
            to: kept.id.clone(),
            fact,
            value: value.to_owned(),
        });
        true
    };
    for fact in FACTS {
        let here = row.facts.get(fact).map_or("", String::as_str);
        let there: Vec<&str> = kept
            .iter()
            .map(|kept| kept.facts.get(fact).map_or("", String::as_str))
            .collect();
        if there.iter().all(|known| *known == here) {
            continue;
        }
        match (one, taken(fact)) {
            // Still what it took over: it follows the copy.
            (Some(kept), Some(got)) if there[0] == got => agree &= put(kept, fact, here),
            // The owner's later word on the counted row stands.
            (Some(_), Some(got)) if here == got => {}
            (Some(_), Some(_)) => agree = false,
            _ if here.is_empty() => {}
            (Some(kept), None) if there[0].is_empty() => agree &= put(kept, fact, here),
            _ => agree &= there.contains(&here) && there.iter().all(|k| *k == here || k.is_empty()),
        }
    }
    if let Some(kept) = one.filter(|kept| row.priced && !kept.priced) {
        if !row.facts.contains_key(PRICE) && !kept.taken.contains_key(QUOTE) {
            put(kept, QUOTE, "");
        }
    }
    agree &= match one {
        Some(kept) => {
            row.kind_fits(kept)
                && (!row.kind_new(kept)
                    || kept.taken.contains_key(KIND)
                    || put(kept, KIND, row.kind.as_deref().unwrap_or_default()))
        }
        None => row.kind.is_none() || kept.iter().all(|kept| kept.kind == row.kind),
    };
    let loan = row.facts.get("loan");
    agree && (loan.is_none() || kept.iter().any(|kept| kept.facts.get("loan") == loan))
}

/// Wallets with a copy that does not count. What they add to the book is their
/// book balance: the coins they list are the other wallet's.
pub fn wallets_with_copies(conn: &Connection, profile: &str) -> Result<BTreeSet<String>, AppError> {
    conn.prepare_cached(&format!(
        "SELECT DISTINCT t.wallet_id FROM transactions t
         WHERE t.profile_id=?1 AND t.excluded<>0 AND {EXCLUDED_BY}=?2"
    ))
    .map_err(database_error)?
    .query_map([profile, COPY_REASON], |r| r.get(0))
    .map_err(database_error)?
    .collect::<Result<_, _>>()
    .map_err(database_error)
}
