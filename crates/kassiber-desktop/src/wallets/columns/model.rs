//! What `ui.wallets.table_match` answers, and the edits the page makes to its plan. The daemon
//! reads the file and decides what every row means; nothing here parses a cell.

use serde::Deserialize;
use serde_json::{Map, Value, json};

/// Every field a column can be read as, in the order the menu lists what the daemon did not
/// suggest.
pub(super) const FIELDS: [&str; 19] = [
    "date",
    "time",
    "type",
    "amount",
    "received",
    "sent",
    "total",
    "price",
    "currency",
    "fee",
    "fee_asset",
    "asset",
    "received_asset",
    "sent_asset",
    "pair",
    "txid",
    "counterparty",
    "note",
    "ignore",
];
/// What bitcoin is counted in. The daemon sends amounts in whole coins whatever the file uses.
const COIN: [&str; 8] = [
    "BTC", "SATS", "LBTC", "mBTC", "bits", "kSats", "msat", "1M sats",
];
/// The units most files use, first in a column's menu.
const COMMON: [&str; 2] = ["BTC", "SATS"];

/// The coin a unit counts: Bitcoin on Liquid, or bitcoin.
pub(super) fn coin(unit: &str) -> Option<&'static str> {
    let known = COIN.contains(&unit);
    known.then_some(if unit == "LBTC" { "LBTC" } else { "BTC" })
}
/// Fiat codes the menu offers for a column in money.
const CURRENCIES: usize = 6;

fn takes(field: &str, unit: &str) -> bool {
    match field {
        "amount" | "received" | "sent" => COIN.contains(&unit),
        "total" | "price" => !COIN.contains(&unit),
        "fee" => true,
        _ => false,
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Answer {
    /// Of the file, as Smart Import knows it.
    #[serde(default)]
    pub digest: String,
    pub file: File,
    #[serde(default)]
    pub plan: Value,
    #[serde(default)]
    pub remembered: bool,
    pub columns: Vec<Column>,
    #[serde(default)]
    pub rows: Vec<Raw>,
    #[serde(default)]
    pub booked: Vec<Booked>,
    #[serde(default)]
    pub questions: Vec<Question>,
    pub counts: Counts,
    pub blocked: Option<String>,
    pub repair_row: Option<usize>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct File {
    /// 1-based.
    pub sheet: Option<usize>,
    #[serde(default)]
    pub sheets: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Column {
    pub index: usize,
    #[serde(default)]
    pub header: String,
    #[serde(default)]
    pub candidate: bool,
    pub field: String,
    pub unit: Option<String>,
    #[serde(default)]
    pub fields: Vec<String>,
    #[serde(default)]
    pub units: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Raw {
    pub row: usize,
    #[serde(default)]
    pub cells: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Booked {
    pub row: usize,
    pub status: String,
    pub reason: Option<String>,
    pub date: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub direction: Option<String>,
    pub asset: Option<String>,
    pub amount: Option<String>,
    pub total: Option<String>,
    pub currency: Option<String>,
    pub fee: Option<String>,
    pub fee_asset: Option<String>,
}

impl Booked {
    pub fn ready(&self) -> bool {
        self.status == "ready"
    }
}

/// The answer that rows with this status happened.
const FINAL: &str = "final";
const MEANINGS: [&str; 3] = ["Deposit", "Withdrawal", "Transfer"];

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Question {
    pub id: String,
    pub kind: String,
    pub value: Option<String>,
    /// The column it is about.
    pub column: Option<usize>,
    pub example: Option<String>,
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub options: Vec<Value>,
    pub suggestion: Option<Value>,
}

impl Question {
    /// The question a word in the type column would ask, for changing what it was taken for.
    pub fn word(word: &str) -> Self {
        Question {
            id: format!("word-{word}"),
            kind: "label".into(),
            value: Some(word.to_owned()),
            options: ["Buy", "Sell", "Deposit", "Withdrawal", "skip"]
                .map(Value::from)
                .to_vec(),
            ..Question::default()
        }
    }

    /// What a word mostly means, first: coins came in, went out, or moved between the user's own
    /// wallets. Then the rest. Only what the daemon offers.
    pub fn meanings(&self) -> (Vec<&Value>, Vec<&Value>) {
        let offered = |kind: &&str| self.options.iter().find(|o| o.as_str() == Some(*kind));
        let first: Vec<&Value> = MEANINGS.iter().filter_map(offered).collect();
        let rest = self.options.iter().filter(|o| !first.contains(o));
        let rest = rest.collect();
        (first, rest)
    }

    /// Whether rows with a word in a status column happened.
    pub fn status(word: &str) -> Self {
        Question {
            id: format!("status-{word}"),
            kind: "label".into(),
            value: Some(word.to_owned()),
            options: [FINAL, "skip"].map(Value::from).to_vec(),
            ..Question::default()
        }
    }

    pub fn asks_status(&self) -> bool {
        self.kind == "label" && self.options.iter().any(|o| o == FINAL)
    }

    pub fn is_about(&self, word: &str) -> bool {
        self.kind == "label" && self.value.as_deref() == Some(word)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
pub(super) struct Counts {
    #[serde(default)]
    pub rows: usize,
    #[serde(default)]
    pub ready: usize,
    #[serde(default)]
    pub open: usize,
    #[serde(default)]
    pub skipped: usize,
    #[serde(default)]
    pub error: usize,
}

impl Counts {
    /// Rows that wait for something the user can still settle.
    pub fn waiting(&self) -> usize {
        self.open + self.error
    }
}

/// An earlier import of a table (`ui.imports.list`).
#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Run {
    pub wallet_id: Option<String>,
    #[serde(default)]
    pub source_format: String,
    pub source_filename: Option<String>,
    #[serde(default)]
    pub column_map: Value,
    #[serde(default)]
    pub rolled_back: bool,
}

/// The wallet this table went into last time: the same file, else the same columns. A second
/// wallet for it would count its coins twice.
pub(super) fn known_wallet(runs: &[Run], file: &str, plan: &Value) -> Option<String> {
    let used = |plan: &Value| -> Vec<(Option<u64>, String)> {
        let columns = plan["columns"].as_array().into_iter().flatten();
        let columns = columns.map(|c| {
            let field = c["field"].as_str().unwrap_or("ignore");
            (c["index"].as_u64(), field.to_owned())
        });
        // Also those nobody reads: another table can have the same first ones.
        columns.collect()
    };
    let now = used(plan);
    let ours = |r: &&Run| r.source_format == "generic_ledger" && !r.rolled_back;
    let runs = || runs.iter().filter(ours);
    let same = runs().find(|r| r.source_filename.as_deref() == Some(file));
    let alike = || runs().find(|r| !now.is_empty() && used(&r.column_map["table_match"]) == now);
    same.or_else(alike)?.wallet_id.clone()
}

/// A row in a column's menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Choice {
    pub field: String,
    pub unit: Option<String>,
}

fn planned<'a>(plan: &'a Value, column: &Column) -> Option<&'a Value> {
    let list = plan["columns"].as_array()?;
    let at = |c: &&Value| c["index"].as_u64() == Some(column.index as u64);
    list.get(column.index)
        .filter(at)
        .or_else(|| list.iter().find(at))
}

/// What `column` is read as under `plan`: a change shows before its answer is in. A unit the
/// daemon only took from the rows is not in the plan, but shows.
pub(super) fn shown(plan: &Value, column: &Column) -> Choice {
    let choice = planned(plan, column);
    let field = choice.and_then(|c| c["field"].as_str());
    let field = field.unwrap_or(&column.field);
    let unit = choice.and_then(|c| c["unit"].as_str());
    let read = column.unit.as_deref().filter(|_| field == column.field);
    Choice {
        field: field.to_owned(),
        unit: unit.or(read).map(str::to_owned),
    }
}

/// A column's menu: what fits it best (and leaving it out), then everything else. The units of
/// what it is are rows of their own, so there is no second control; another field takes the unit
/// along where it can, or leaves it to the daemon.
pub(super) fn choices(plan: &Value, column: &Column) -> (Vec<Choice>, Vec<Choice>) {
    let now = shown(plan, column);
    let choice = |field: &str, unit: Option<&str>| Choice {
        field: field.to_owned(),
        unit: unit.map(str::to_owned),
    };
    let unit = now.unit.as_deref();
    let other = |field: &str| choice(field, unit.filter(|u| takes(field, u)));
    // The units of what the column is: BTC and sats at once, the rest further down.
    let fits = |u: &&str| takes(&now.field, u) && Some(*u) != unit;
    let units = column.units.iter().map(String::as_str).filter(fits);
    let (coins, fiat): (Vec<&str>, Vec<&str>) = units.partition(|u| COIN.contains(u));
    let (beside, below): (Vec<&str>, Vec<&str>) =
        coins.into_iter().partition(|u| COMMON.contains(u));
    let below = below.into_iter().chain(fiat.into_iter().take(CURRENCIES));

    let mut near = vec![now.clone()];
    if now.field != "fee" {
        near.extend(beside.iter().map(|u| choice(&now.field, Some(u))));
    }
    let likely = column.fields.iter().filter(|f| **f != now.field);
    near.extend(likely.filter(|f| *f != "ignore").map(|f| other(f)));
    if now.field != "ignore" {
        near.push(choice("ignore", None));
    }
    let mut far: Vec<Choice> = below.map(|u| choice(&now.field, Some(u))).collect();
    if now.field == "fee" {
        far.splice(0..0, beside.iter().map(|u| choice("fee", Some(u))));
    }
    far.extend(FIELDS.iter().map(|f| other(f)));
    far.retain(|c| {
        !near
            .iter()
            .any(|n| n == c || (n.field == c.field && c.unit.is_none()))
    });
    (near, far)
}

/// The plan with one column read as `to`. The list is sent whole, and the column that had the
/// field before lets it go. What the daemon has not settled stays out, so it still asks.
pub(super) fn set_column(plan: &Value, columns: &[Column], index: usize, to: &Choice) -> Value {
    let entry = |index: usize, field: &str, unit: Option<&str>| {
        let mut entry = json!({"index": index, "field": field});
        if let Some(unit) = unit {
            entry["unit"] = json!(unit);
        }
        entry
    };
    let list: Vec<Value> = columns
        .iter()
        .map(|column| {
            if column.index == index {
                return entry(index, &to.field, to.unit.as_deref());
            }
            let field = shown(plan, column).field;
            if field == to.field && field != "ignore" {
                return entry(column.index, "ignore", None);
            }
            let kept = planned(plan, column).cloned();
            kept.unwrap_or_else(|| entry(column.index, &field, None))
        })
        .collect();
    let mut next = with(plan, "columns", json!(list));
    // A replacement for a quantity never carries over to a fee or price.
    if let Some(cells) = next
        .get_mut("corrections")
        .and_then(|m| m.get_mut("cells"))
        .and_then(Value::as_array_mut)
    {
        cells.retain(|cell| {
            let Some(i) = cell["column"].as_u64() else {
                return false;
            };
            let before = columns
                .iter()
                .find(|c| c.index as u64 == i)
                .and_then(|c| planned(plan, c));
            let after = list.iter().find(|c| c["index"] == i);
            before == after
        });
        if cells.is_empty()
            && let Some(map) = next.as_object_mut()
        {
            map.remove("corrections");
        }
    }
    next
}

pub(super) fn with(plan: &Value, key: &str, value: Value) -> Value {
    let mut map = plan.as_object().cloned().unwrap_or_else(Map::new);
    map.insert(key.to_owned(), value);
    Value::Object(map)
}

/// The plan with `q` answered by `option`, one of its options as the daemon sent it.
pub(super) fn answer(plan: &Value, columns: &[Column], q: &Question, option: &Value) -> Value {
    match q.kind.as_str() {
        "label" => {
            let label = q.value.clone().unwrap_or_default();
            let mut kinds = plan["kinds"].as_object().cloned().unwrap_or_default();
            kinds.insert(label, option.clone());
            with(plan, "kinds", Value::Object(kinds))
        }
        "unit" | "currency" => {
            let Some(column) = columns.iter().find(|c| Some(c.index) == q.column) else {
                return plan.clone();
            };
            let to = Choice {
                unit: option.as_str().map(str::to_owned),
                ..shown(plan, column)
            };
            set_column(plan, columns, column.index, &to)
        }
        "fee_included" => with(plan, "amount_includes_fee", json!(yes(option))),
        kind => with(plan, kind, option.clone()),
    }
}

pub(super) fn yes(option: &Value) -> bool {
    match option {
        Value::Bool(b) => *b,
        other => matches!(other.as_str(), Some("true" | "yes" | "included")),
    }
}

/// The answer `plan` holds for `q`, if it has one.
pub(super) fn answered(plan: &Value, q: &Question) -> Option<Value> {
    let found = match q.kind.as_str() {
        "label" => &plan["kinds"][q.value.as_ref()?],
        "fee_included" => {
            let included = plan["amount_includes_fee"].as_bool()?;
            return q.options.iter().find(|o| yes(o) == included).cloned();
        }
        "unit" | "currency" => return None,
        kind => &plan[kind],
    };
    (!found.is_null()).then(|| found.clone())
}

/// Columns nobody needs before they fold into one.
const SPARE: usize = 2;

/// The columns the table leaves out for now: those that are ignored, unless there are few, one of
/// them was just changed, or what the table needs is still to be found among them.
pub(super) fn folded(
    answer: &Answer,
    plan: &Value,
    touched: &std::collections::BTreeSet<usize>,
) -> Vec<usize> {
    let choosing = answer.columns.iter().any(|c| c.candidate);
    // On a provider repair the other fields are read-only context. Keep
    // a few for orientation, even on a very wide export.
    if plan["repair"].is_string() {
        return answer
            .columns
            .iter()
            .filter(|c| c.field == "note")
            .skip(3)
            .map(|c| c.index)
            .collect();
    }
    let spare = |c: &&Column| {
        !c.candidate && shown(plan, c).field == "ignore" && !touched.contains(&c.index)
    };
    let spare = answer.columns.iter().filter(spare).map(|c| c.index);
    let spare: Vec<usize> = spare.collect();
    if (answer.blocked.is_some() && !choosing) || spare.len() <= SPARE {
        return Vec::new();
    }
    spare
}

/// Whether `word`, answered with `to` before, stands for a status and not for a kind of entry.
pub(super) fn is_status(answer: &Answer, plan: &Value, word: &str, to: &Value) -> bool {
    if to == FINAL {
        return true;
    }
    let field = |i: usize| answer.columns.iter().find(|c| c.index == i);
    let typed = |i: usize| field(i).is_some_and(|c| shown(plan, c).field == "type");
    let same = |cell: &str| cell.trim().to_lowercase() == word.trim().to_lowercase();
    let mut cells = answer.rows.iter().flat_map(|r| r.cells.iter().enumerate());
    let found: Vec<usize> = cells
        .by_ref()
        .filter(|(_, cell)| same(cell))
        .map(|(i, _)| i)
        .collect();
    to == "skip" && !found.is_empty() && !found.into_iter().any(typed)
}

/// The part of a booked row a field ends up in, for the highlight under the pointer.
pub(super) fn part(field: &str) -> &'static str {
    match field {
        "date" | "time" => "date",
        "type" => "type",
        "amount" | "received" | "sent" | "asset" | "received_asset" | "sent_asset" | "pair" => {
            "amount"
        }
        "total" | "price" | "currency" => "total",
        "fee" | "fee_asset" => "fee",
        _ => "",
    }
}

/// A new wallet's name: the file's, without its extension, and a number when a wallet has it.
pub(super) fn wallet_name(file: &str, taken: &[String]) -> String {
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem).trim();
    let stem = if stem.is_empty() { file } else { stem };
    let used = |name: &str| taken.iter().any(|t| t.eq_ignore_ascii_case(name));
    let mut name = stem.to_owned();
    let mut n = 2;
    while used(&name) {
        name = format!("{stem} {n}");
        n += 1;
    }
    name
}
