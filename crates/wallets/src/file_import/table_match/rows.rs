//! Every row of the table: as it would be booked, or why it stays out.
//!
//! The figures go to [`ledger::record_for`] as text on the ledger's own row
//! shape; this module only decides which cell is which.
use super::*;
use columns::Unit;
use plan::{incoming, NoType, FINAL, TYPES};
use read::Line;
use words::{Label, State};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Status {
    Ready,
    /// A question decides it.
    Open,
    /// Nothing this importer books: another coin, no amount, a void row.
    Skipped,
    Error,
}

pub(super) struct Row {
    pub at: usize,
    pub status: Status,
    pub reason: Option<&'static str>,
    label: String,
    /// The status a question is about.
    status_text: Option<String>,
    date: Option<String>,
    kind: Option<&'static str>,
    direction: Option<&'static str>,
    asset: Option<String>,
    /// The unit the row's coins are written in, `SATS` included.
    unit: Option<String>,
    amount: Option<String>,
    total: Option<String>,
    currency: Option<String>,
    fee: Option<String>,
    fee_asset: Option<String>,
    /// The normalized ledger row of a ready row.
    pub record: Option<Box<(csv::Row, Record)>>,
}

#[derive(Clone, Debug)]
pub(super) struct Question {
    id: String,
    kind: &'static str,
    value: Option<String>,
    column: Option<usize>,
    example: Option<String>,
    count: usize,
    options: Vec<Json>,
    suggestion: Option<Json>,
    /// The ways the coins went in the rows it is about.
    ways: BTreeSet<Option<bool>>,
}
pub(super) fn kind_options() -> Vec<Json> {
    TYPES
        .iter()
        .map(|(kind, _)| json!(kind))
        .chain([json!("skip")])
        .collect()
}

impl Question {
    fn new(kind: &'static str) -> Self {
        Self {
            id: kind.into(),
            kind,
            value: None,
            column: None,
            example: None,
            count: 1,
            options: vec![],
            suggestion: None,
            ways: BTreeSet::new(),
        }
    }
    pub fn to_json(&self) -> Json {
        let mut out = json!({
            "id": self.id,
            "kind": self.kind,
            "count": self.count,
            "options": self.options,
        });
        if let Some(value) = &self.value {
            out["value"] = json!(value);
        }
        if let Some(column) = self.column {
            out["column"] = json!(column);
        }
        if let Some(example) = &self.example {
            out["example"] = json!(example);
        }
        if let Some(suggestion) = &self.suggestion {
            out["suggestion"] = suggestion.clone();
        }
        out
    }
}

impl Row {
    pub fn to_json(&self) -> Json {
        let status = match self.status {
            Status::Ready => "ready",
            Status::Open => "open",
            Status::Skipped => "skipped",
            Status::Error => "error",
        };
        let mut out = json!({"row": self.at, "status": status});
        for (key, value) in [
            ("reason", self.reason),
            ("date", self.date.as_deref()),
            ("type", self.kind),
            ("direction", self.direction),
            ("asset", self.asset.as_deref()),
            ("amount", self.amount.as_deref()),
            ("total", self.total.as_deref()),
            ("currency", self.currency.as_deref()),
            ("fee", self.fee.as_deref()),
            ("fee_asset", self.fee_asset.as_deref()),
        ] {
            if let Some(value) = value {
                out[key] = json!(value);
            }
        }
        out
    }
}

/// Only retain a bounded sample while previewing. Keep totals and unit
/// agreement over *all* rows, including those outside the visible window.
#[derive(Default)]
pub(super) struct Summary {
    counts: BTreeMap<Status, usize>,
    units: [BTreeSet<String>; 3],
}
impl Summary {
    fn observe(&mut self, row: &Row) {
        *self.counts.entry(row.status).or_default() += 1;
        if matches!(row.status, Status::Ready | Status::Open) {
            for (known, value) in
                self.units
                    .iter_mut()
                    .zip([&row.unit, &row.currency, &row.fee_asset])
            {
                if known.len() < 2 {
                    known.extend(value.iter().cloned());
                }
            }
        }
    }
    fn merge(&mut self, other: Self) {
        for (status, n) in other.counts {
            *self.counts.entry(status).or_default() += n;
        }
        for (known, more) in self.units.iter_mut().zip(other.units) {
            known.extend(more);
        }
    }
    pub fn count(&self, status: Status) -> usize {
        self.counts.get(&status).copied().unwrap_or_default()
    }
    pub fn common_unit(&self, field: Field) -> Option<String> {
        let at = match field {
            Field::Amount => 0,
            f if f.money() => 1,
            Field::Fee => 2,
            _ => return None,
        };
        let u = &self.units[at];
        (u.len() == 1).then(|| u.first().cloned())?
    }
}

fn kind(row: &Row) -> (Status, Option<&'static str>, String) {
    let label = if row.reason == Some("label") {
        format!("{:?}{}", row.status_text, ledger::key(&row.label))
    } else {
        String::new()
    };
    (row.status, row.reason, label)
}

/// The first rows, and one of every kind of row that stays out.
pub(super) fn sample(rows: &[Row], limit: usize) -> Vec<&Row> {
    let mut seen = BTreeSet::new();
    // Reserve room for errors before questions, then fill with the
    // earliest rows. Preserve file order in the returned sample.
    let mut selected = BTreeSet::new();
    for errors in [true, false] {
        for (i, row) in rows.iter().enumerate() {
            if selected.len() == limit {
                break;
            }
            if row.status != Status::Ready
                && (row.status == Status::Error) == errors
                && seen.insert(kind(row))
            {
                selected.insert(i);
            }
        }
    }
    for i in 0..rows.len().min(limit) {
        if selected.len() == limit {
            break;
        }
        selected.insert(i);
    }
    selected.into_iter().map(|at| &rows[at]).collect()
}

/// Why a row stays out. Another coin or a void row comes before a failure,
/// a failure before a question.
enum Stop {
    Skip(&'static str),
    Fail(&'static str),
}

/// A quantity of one side: its digits, and the code its figures are in.
/// Bitcoin comes in coins or in sats, whatever the file counts in.
struct Leg {
    text: String,
    code: String,
    /// What the file counts in.
    unit: String,
    negative: bool,
}
impl Leg {
    fn asset(&self) -> &str {
        if self.code == "SATS" {
            "BTC"
        } else {
            &self.code
        }
    }

    fn crypto(&self) -> bool {
        assets::accepts_crypto_ticker(self.asset())
    }
}

struct Reader<'a> {
    header: Option<&'a str>,
    columns: &'a Columns,
    memory: &'a Memory,
    zone: Option<&'a kassiber_pytext::zone::Zone>,
    questions: Questions,
}

pub(super) fn book(
    table: &read::Table,
    columns: &Columns,
    memory: &Memory,
    keep_records: bool,
) -> Result<(Vec<Row>, Vec<Question>, Summary), AppError> {
    let zone = columns
        .given
        .timezone
        .as_deref()
        .map(|name| bisq::load_zone(Some(name)))
        .transpose()?;
    // The page asks again on every change, so a long file is read by several
    // threads; their questions are joined in the file's order.
    let lines: Vec<_> = table.lines(&columns.given).collect();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    let part = lines.len().div_ceil(threads).max(500);
    let parts: Vec<_> = std::thread::scope(|scope| {
        let running: Vec<_> = lines
            .chunks(part)
            .map(|lines| {
                let zone = &zone;
                scope.spawn(move || {
                    let mut reader = Reader {
                        header: table.key.as_deref(),
                        columns,
                        memory,
                        zone: zone.as_ref(),
                        questions: Questions::default(),
                    };
                    let mut rows = Vec::new();
                    let mut summary = Summary::default();
                    let mut seen = BTreeSet::new();
                    let mut errors = BTreeSet::new();
                    for chunk in lines.chunks(1024) {
                        for line in chunk {
                            let mut row = reader.row(line);
                            if !keep_records {
                                summary.observe(&row);
                                let seen = if row.status == Status::Error {
                                    &mut errors
                                } else {
                                    &mut seen
                                };
                                if rows.len() >= MAX_SAMPLE
                                    && (row.status == Status::Ready
                                        || seen.len() >= MAX_SAMPLE
                                        || !seen.insert(kind(&row)))
                                {
                                    continue;
                                }
                                row.record = None;
                            }
                            rows.push(row);
                        }
                    }
                    (rows, reader.questions.ordered, summary)
                })
            })
            .collect();
        running
            .into_iter()
            .map(|part| part.join())
            .collect::<Result<_, _>>()
    })
    .map_err(|_| AppError::new("internal_error", "Could not read the table"))?;
    let mut rows = vec![];
    let mut questions = Questions::default();
    let mut summary = Summary::default();
    for (part, asked, counts) in parts {
        summary.merge(counts);
        rows.extend(part);
        for question in asked {
            questions.add(question);
        }
    }
    let mut questions = questions.ordered;
    for question in &mut questions {
        // A label whose coins always went one way offers only that way.
        let ways: Vec<_> = question.ways.iter().flatten().collect();
        if let (false, [way]) = (question.ways.contains(&None), ways.as_slice()) {
            question.options.retain(|option| {
                option == "skip" || option.as_str().is_some_and(|kind| incoming(kind) == **way)
            });
        }
        if question
            .suggestion
            .as_ref()
            .is_some_and(|likely| !question.options.contains(likely))
        {
            question.suggestion = None;
        }
    }
    let rank = [
        "unit",
        "decimal",
        "date_order",
        "currency",
        "no_type",
        "label",
        "fee_included",
    ];
    questions.sort_by_key(|q| rank.iter().position(|kind| *kind == q.kind));
    Ok((rows, questions, summary))
}

/// Index the questions in both the worker and the final merge. Keep file
/// order for equal priorities and count answers beyond the visible page.
#[derive(Default)]
struct Questions {
    positions: HashMap<String, usize>,
    ordered: Vec<Question>,
}

impl Questions {
    fn add(&mut self, asked: Question) {
        if let Some(&index) = self.positions.get(&asked.id) {
            let known = &mut self.ordered[index];
            known.count += asked.count;
            known.ways.extend(asked.ways);
        } else {
            self.positions.insert(asked.id.clone(), self.ordered.len());
            self.ordered.push(asked);
        }
    }
}

/// Cells that stand for nothing.
fn blank(cell: &str) -> bool {
    matches!(
        cell.to_lowercase().as_str(),
        "" | "-" | "–" | "—" | "n/a" | "na" | "null" | "none" | "nan"
    )
}

impl Reader<'_> {
    fn row(&mut self, line: &Line<'_>) -> Row {
        let mut row = Row {
            at: line.at,
            status: Status::Open,
            reason: None,
            label: String::new(),
            status_text: None,
            date: None,
            kind: None,
            direction: None,
            asset: None,
            unit: None,
            amount: None,
            total: None,
            currency: None,
            fee: None,
            fee_asset: None,
            record: None,
        };
        if let Some(blocked) = self.columns.blocked() {
            row.reason = Some(blocked);
            return row;
        }
        let mut asks = vec![];
        match self.read(line, &mut row, &mut asks) {
            Ok(Some(record)) if asks.is_empty() => {
                row.status = Status::Ready;
                row.reason = None;
                row.record = Some(record);
            }
            // The first question names the reason.
            Ok(_) => {
                for (reason, question) in asks {
                    row.reason = row.reason.or(Some(reason));
                    self.questions.add(question);
                }
            }
            Err(Stop::Skip(reason)) => {
                (row.status, row.reason) = (Status::Skipped, Some(reason));
            }
            Err(Stop::Fail(reason)) => {
                (row.status, row.reason) = (Status::Error, Some(reason));
            }
        }
        row
    }

    fn at(&self, field: Field) -> Option<usize> {
        self.columns.at(field)
    }

    /// The figure of a cell, spelled for the normalizer: `None` for a blank
    /// one, a question where `1.820` reads both ways.
    fn figure(
        &self,
        line: &Line<'_>,
        field: Field,
        reason: &'static str,
        asks: &mut Vec<(&'static str, Question)>,
    ) -> Result<Option<(values::Number, String)>, Stop> {
        let at = self.at(field);
        let cell = line.get(at);
        if blank(cell) {
            return Ok(None);
        }
        let number = line.number(at).ok_or(Stop::Fail(reason))?;
        let text = match number.read(at.and_then(|at| self.columns.list[at].decimal)) {
            Some(text) => text,
            None => {
                // Money rarely has three decimals, coins often do.
                let likely = match number.ambiguous {
                    Some(mark) if !field.coins() => Some(if mark == '.' { ',' } else { '.' }),
                    mark => self.columns.likely_decimal.or(mark),
                };
                asks.push((
                    reason,
                    Question {
                        example: Some(cell.to_owned()),
                        column: at,
                        options: vec![json!(","), json!(".")],
                        suggestion: likely.map(|c| json!(c.to_string())),
                        ..Question::new("decimal")
                    },
                ));
                String::new()
            }
        };
        let text = text.trim_start_matches('-').to_owned();
        Ok(Some((number, text)))
    }

    fn unit_question(
        &self,
        line: &Line<'_>,
        at: usize,
        open: &(Vec<String>, Option<String>),
    ) -> Question {
        Question {
            id: format!("unit:{at}"),
            column: Some(at),
            example: Some(line.get(Some(at)).to_owned()),
            options: open.0.iter().map(|unit| json!(unit)).collect(),
            suggestion: open.1.as_ref().map(|unit| json!(unit)),
            ..Question::new("unit")
        }
    }

    /// One side's coins (or money, on the other side of a trade).
    fn leg(
        &self,
        line: &Line<'_>,
        field: Field,
        asks: &mut Vec<(&'static str, Question)>,
    ) -> Result<Option<Leg>, Stop> {
        let Some(at) = self.at(field) else {
            return Ok(None);
        };
        let named = self.columns.row_asset(line, field);
        let Some((number, text)) = self.figure(line, field, "amount", asks)? else {
            return Ok(None);
        };
        if number.zero() {
            return Ok(None);
        }
        let negative = number.negative();
        let column = &self.columns.list[at].unit;
        let stated = match column {
            Unit::Is(code) => Some(code),
            _ => None,
        };
        if named.is_none()
            && number.unit.is_none()
            && self.at(Field::Asset).is_some()
            && !stated.is_some_and(|s| values::fiat(s))
        {
            return Err(Stop::Fail("asset"));
        }
        let header = self.columns.header_unit(at);
        check_units(
            [
                named.as_ref(),
                number.unit.as_ref(),
                stated,
                header.as_ref(),
            ],
            "asset",
        )?;
        if let Some(at) = self.at(Field::Pair) {
            let (base, quote) = values::pair(line.get(Some(at))).ok_or(Stop::Fail("asset"))?;
            if !values::fiat(&quote) {
                return Err(Stop::Skip("unsupported_asset"));
            }
            if field == Field::Amount && named.as_ref() != Some(&base) {
                return Err(Stop::Fail("asset"));
            }
        }
        // The row's own word counts for what the coin is; for how it is
        // counted the cell's comes first, then a counting unit of the row,
        // then the column's.
        let liquid = named.as_deref() == Some("LBTC");
        let counted = |code: &String| values::per_coin(code).is_none_or(|per| per != "1");
        let unit = match (&number.unit, &self.columns.list[at].unit, named) {
            (Some(unit), ..) => unit.clone(),
            (_, _, Some(code)) if counted(&code) => code,
            (_, Unit::Is(unit), _) => unit.clone(),
            (_, Unit::Open(options, likely), _) => {
                let open = (options.clone(), likely.clone());
                asks.push((
                    "amount",
                    Question {
                        value: Some(line_header(self.columns, at)),
                        ..self.unit_question(line, at, &open)
                    },
                ));
                "BTC".into()
            }
            (_, _, Some(code)) => code,
            (_, Unit::Row(Some(unit)), None) => unit.clone(),
            _ => return Err(Stop::Fail("asset")),
        };
        if !values::bitcoin(&unit) {
            if !values::fiat(&unit) {
                if !assets::accepts_crypto_ticker(&unit) {
                    return Err(Stop::Fail("asset"));
                }
                check_quantity(&text, &unit, "amount")?;
            }
            return Ok(Some(Leg {
                text,
                code: unit.clone(),
                unit,
                negative,
            }));
        }
        let code = if liquid || unit == "LBTC" {
            "LBTC"
        } else {
            "BTC"
        };
        let (text, code) = in_coins(text, &unit, code).ok_or(Stop::Fail("amount"))?;
        Ok(Some(Leg {
            text,
            code,
            unit,
            negative,
        }))
    }

    fn date(
        &self,
        line: &Line<'_>,
        asks: &mut Vec<(&'static str, Question)>,
    ) -> Result<String, Stop> {
        let cell = line.get(self.at(Field::Date));
        let Some(when) = values::when(cell) else {
            return values::epoch(cell).ok_or(Stop::Fail("date"));
        };
        let order = self.columns.order;
        let Some(day) = when.day(order) else {
            if !when.open() || order.is_some() {
                return Err(Stop::Fail("date"));
            }
            asks.push((
                "date",
                Question {
                    example: Some(cell.to_owned()),
                    column: self.at(Field::Date),
                    options: self
                        .columns
                        .orders
                        .iter()
                        .map(|o| json!(o.as_str()))
                        .collect(),
                    suggestion: self.columns.likely_order.map(|o| json!(o.as_str())),
                    ..Question::new("date_order")
                },
            ));
            return Ok(String::new());
        };
        let own = when.clock.as_ref().filter(|_| !self.columns.midnight);
        let clock = match own {
            Some(clock) => Some(clock.clone()),
            None => match line.get(self.at(Field::Time)) {
                "" => None,
                cell => Some(values::clock(cell).ok_or(Stop::Fail("date"))?),
            },
        };
        let Some(clock) = clock else {
            return Ok(day);
        };
        let offset = clock.len() > 8 && clock[8..].contains(['+', '-']);
        let Some(zone) = self.zone.filter(|_| !offset) else {
            return Ok(format!("{day}T{clock}"));
        };
        // A clock the change to or from summer time shows twice counts once,
        // as the first; one it skips is read with the offset before it.
        let local = crate::time::instant(&format!("{day}T{clock}"))
            .ok()
            .flatten()
            .ok_or(Stop::Fail("date"))?;
        let unix = crate::time::instant("1970-01-01T00:00:00").ok().flatten();
        let seconds = (local - unix.unwrap_or_default()).div_euclid(1_000_000);
        let offset = zone
            .local_offset_fold(seconds, false)
            .ok_or(Stop::Fail("date"))?;
        let sign = if offset < 0 { '-' } else { '+' };
        let offset = offset.abs();
        Ok(format!(
            "{day}T{clock}{sign}{:02}:{:02}",
            offset / 3600,
            offset / 60 % 60
        ))
    }

    /// The ledger Type of a row, or a question. `way` is the direction the
    /// amounts show, `cash` whether money stood on the other side.
    fn kind(
        &self,
        label: &str,
        way: Option<bool>,
        cash: bool,
        both: bool,
        asks: &mut Vec<(&'static str, Question)>,
    ) -> Result<Option<&'static str>, Stop> {
        let by_way = |way: bool, trade: bool| match (trade, way) {
            (true, true) => "Buy",
            (true, false) => "Sell",
            (false, true) => "Deposit",
            (false, false) => "Withdrawal",
        };
        let given = &self.columns.given;
        if self.at(Field::Type).is_none() {
            // Coins on one side and money on the other are a trade; coins
            // alone came or went.
            if both {
                return Ok(way.map(|way| by_way(way, cash)));
            }
            return Ok(match (given.no_type, way) {
                (Some(NoType::Is(kind)), _) => Some(kind),
                (Some(NoType::Sign), Some(way)) => Some(by_way(way, cash)),
                _ => {
                    let mut options: Vec<Json> = ["Buy", "Sell", "Deposit", "Withdrawal"]
                        .iter()
                        .map(|kind| json!(kind))
                        .collect();
                    if self.columns.signed {
                        options.insert(0, json!("sign"));
                    }
                    asks.push((
                        "label",
                        Question {
                            options,
                            suggestion: self.columns.signed.then(|| json!("sign")),
                            ..Question::new("no_type")
                        },
                    ));
                    None
                }
            });
        }
        let key = ledger::key(label);
        if let Some((_, kind)) = given.kinds.get(&key) {
            return kind.map(Some).ok_or(Stop::Skip("label"));
        }
        let mut likely = None;
        let found = match (words::label(label), way) {
            (Label::Is(kind), _) => Some(kind),
            (Label::Transfer, Some(way)) => Some(by_way(way, false)),
            (Label::Trade, Some(way)) if cash => Some(by_way(way, true)),
            (Label::Gift, Some(true)) => Some("Gift received"),
            (Label::Gift, Some(false)) => Some("Gift sent"),
            (Label::Maybe(kind), _) => {
                likely = Some(json!(kind));
                None
            }
            // No label, but both sides say what happened.
            (_, Some(way)) if label.is_empty() && both => Some(by_way(way, cash)),
            _ => None,
        };
        if found.is_none() {
            asks.push((
                "label",
                Question {
                    id: format!("label:{key}"),
                    value: Some(label.to_owned()),
                    column: self.at(Field::Type),
                    options: kind_options(),
                    suggestion: likely,
                    ways: BTreeSet::from([way]),
                    ..Question::new("label")
                },
            ));
        }
        Ok(found)
    }

    fn money_cell(
        &self,
        line: &Line<'_>,
        field: Field,
        asks: &mut Vec<(&'static str, Question)>,
    ) -> Result<Option<(String, String)>, Stop> {
        let open = asks.len();
        let Some((number, text)) = self.figure(line, field, "amount", asks)? else {
            return Ok(None);
        };
        if field == Field::Price && number.negative() {
            return Err(Stop::Fail("amount"));
        }
        // An empty value is often written as 0: no price, not a price of 0.
        if number.zero() {
            return Ok(None);
        }
        let at = self.at(field).expect("a figure has a column");
        let named = self.columns.row_currency(line);
        let header = self
            .columns
            .header_unit(at)
            .filter(|unit| values::fiat(unit));
        let pair = values::pair(line.get(self.at(Field::Pair))).map(|(_, quote)| quote);
        let code = match (&number.unit, &self.columns.list[at].unit) {
            (Some(unit), Unit::Is(stated)) if unit != stated => return Err(Stop::Fail("currency")),
            (Some(unit), _) => unit.clone(),
            (_, Unit::Is(unit)) => unit.clone(),
            (_, Unit::Row(fallback)) => named
                .clone()
                .or(fallback.clone())
                .ok_or(Stop::Fail("currency"))?,
            (_, Unit::Open(options, likely)) => {
                asks.push((
                    "currency",
                    Question {
                        id: format!("currency:{at}"),
                        kind: "currency",
                        value: Some(line_header(self.columns, at)),
                        ..self.unit_question(line, at, &(options.clone(), likely.clone()))
                    },
                ));
                return Ok(None);
            }
            _ => return Err(Stop::Fail("currency")),
        };
        if [named, header, pair]
            .into_iter()
            .flatten()
            .any(|unit| unit != code)
        {
            return Err(Stop::Fail("currency"));
        }
        if !values::fiat(&code) {
            // BTC against another coin.
            return Err(Stop::Skip("unsupported_asset"));
        }
        if asks.len() > open {
            return Ok(None);
        }
        Ok(Some((text, code)))
    }

    /// The quantity in the unit used by the printed price, e.g. mBTC.
    fn priced_units(
        &self,
        leg: &Leg,
        included_fee: Option<&(String, String)>,
    ) -> Result<String, Stop> {
        let at = self.at(Field::Price).ok_or(Stop::Fail("amount"))?;
        let words = &self.columns.list[at].words;
        if words::odd_unit(words) {
            return Err(Stop::Fail("amount"));
        }
        let mut denominator = None;
        for code in words
            .iter()
            .filter_map(|w| values::ticker(w))
            .filter(|code| !values::fiat(code))
        {
            let per = values::per_coin(&code).unwrap_or("1");
            if denominator.replace(per).is_some_and(|other| other != per)
                || per == "1" && code != leg.asset()
                || per != "1" && !values::bitcoin(leg.asset())
            {
                return Err(Stop::Fail("amount"));
            }
        }
        let mut amount = coins(&leg.text, &leg.code).ok_or(Stop::Fail("amount"))?;
        if let Some((fee, code)) = included_fee {
            let charge = coins(fee, code).ok_or(Stop::Fail("fee"))?;
            let parts = kassiber_pydecimal::RowAmounts::from_row(
                "outbound",
                btc_to_msat(&amount).map_err(|_| Stop::Fail("amount"))?,
                btc_to_msat(&charge).map_err(|_| Stop::Fail("fee"))?,
                true,
            );
            amount = msat_to_btc(parts.priced);
        }
        multiply(&amount, denominator.unwrap_or("1")).ok_or(Stop::Fail("amount"))
    }

    /// What was paid or received, its currency and whether the price supplied it.
    #[allow(clippy::type_complexity)]
    fn money(
        &self,
        line: &Line<'_>,
        leg: &Leg,
        asks: &mut Vec<(&'static str, Question)>,
    ) -> Result<Option<(String, String, bool)>, Stop> {
        let open = asks.len();
        if let Some((total, code)) = self.money_cell(line, Field::Total, asks)? {
            return Ok(Some((total, code, false)));
        }
        if asks.len() != open || leg.text.is_empty() {
            return Ok(None);
        }
        let Some((price, code)) = self.money_cell(line, Field::Price, asks)? else {
            return Ok(None);
        };
        // The normalizer applies a supplied rate to the principal itself.
        let total = multiply(&price, &self.priced_units(leg, None)?).ok_or(Stop::Fail("amount"))?;
        Ok(Some((total, code, true)))
    }

    fn read(
        &self,
        line: &Line<'_>,
        row: &mut Row,
        asks: &mut Vec<(&'static str, Question)>,
    ) -> Result<Option<Box<(csv::Row, Record)>>, Stop> {
        let first = line.cells.iter().find(|c| !c.is_empty());
        let date_cell = line.get(self.at(Field::Date));
        if values::when(date_cell).is_none()
            && first.is_some_and(|c| words::sum_line(c))
            && values::epoch(date_cell).is_none()
        {
            return Err(Stop::Skip("other"));
        }
        if let Some(at) = self.columns.asset_class {
            if !matches!(
                line.get(Some(at)).to_ascii_uppercase().as_str(),
                "CRYPTO" | "CRYPTOCURRENCY" | "KRYPTO"
            ) {
                return Err(Stop::Skip("unsupported_asset"));
            }
        }
        for &(at, expected) in &self.columns.flags {
            if !settlement::flag_ok(expected, line.get(Some(at))) {
                return Err(Stop::Skip("other"));
            }
        }
        let mut unknown = None;
        for &at in &self.columns.status {
            let status = line.get(Some(at));
            match words::state(status) {
                State::Final => (),
                State::Not => return Err(Stop::Skip("other")),
                State::Unknown => match self.columns.given.statuses.get(&ledger::key(status)) {
                    Some((_, true)) => (),
                    Some((_, false)) => return Err(Stop::Skip("label")),
                    None => unknown = Some((at, status)),
                },
            }
        }
        row.label = line.get(self.at(Field::Type)).to_owned();
        let sided = self.at(Field::Amount).is_none();
        let (leg, other, way) = if sided {
            let received = self.leg(line, Field::Received, asks)?;
            let sent = self.leg(line, Field::Sent, asks)?;
            match (received, sent) {
                (None, None) => return Err(Stop::Skip("zero")),
                (Some(a), Some(b)) if a.crypto() && b.crypto() => {
                    return Err(if a.asset() == b.asset() {
                        Stop::Fail("other")
                    } else {
                        Stop::Skip("unsupported_asset")
                    })
                }
                (Some(a), other) if a.crypto() => (a, other, Some(true)),
                (other, Some(b)) if b.crypto() => (b, other, Some(false)),
                _ => return Err(Stop::Skip("unsupported_asset")),
            }
        } else {
            let cell = line.get(self.at(Field::Amount));
            let Some(leg) = self.leg(line, Field::Amount, asks)? else {
                return Err(if blank(cell) {
                    Stop::Fail("amount")
                } else {
                    Stop::Skip("zero")
                });
            };
            if !leg.crypto() {
                return Err(Stop::Skip("unsupported_asset"));
            }
            let sign_plan =
                self.at(Field::Type).is_none() && self.columns.given.no_type == Some(NoType::Sign);
            let way = (self.columns.signed || sign_plan).then_some(!leg.negative);
            (leg, None, way)
        };
        if other.as_ref().is_some_and(|o| !values::fiat(&o.code)) {
            return Err(Stop::Skip("unsupported_asset"));
        }
        if sided {
            if let Some((base, quote)) = values::pair(line.get(self.at(Field::Pair))) {
                if leg.asset() != base {
                    return Err(Stop::Fail("asset"));
                }
                if other.as_ref().is_some_and(|cash| cash.code != quote) {
                    return Err(Stop::Fail("currency"));
                }
            }
        }
        if let Some((at, status)) = unknown {
            row.status_text = Some(ledger::key(status));
            asks.push((
                "label",
                Question {
                    id: format!("status:{}", ledger::key(status)),
                    value: Some(status.to_owned()),
                    column: Some(at),
                    options: vec![json!(FINAL), json!("skip")],
                    ways: BTreeSet::from([None]),
                    ..Question::new("label")
                },
            ));
        }
        // Shown even while a question holds the row back.
        row.unit = Some(leg.unit.clone());
        row.asset = Some(leg.asset().into());
        if !leg.text.is_empty() && !asks.iter().any(|(_, q)| q.kind == "unit") {
            row.amount = coins(&leg.text, &leg.code);
        }
        let date = self.date(line, asks)?;
        row.date = (!date.is_empty()).then(|| match date.len() {
            10 => date.clone(),
            _ if date.ends_with('Z') => date.clone(),
            _ => crate::time::timestamp(&date).unwrap_or_else(|_| date.clone()),
        });

        let both = sided
            && (other.is_some()
                || self.at(Field::Received).is_some() && self.at(Field::Sent).is_some());
        let from_side = other.is_some();
        let money = match other {
            Some(other) => {
                if self
                    .columns
                    .row_currency(line)
                    .is_some_and(|code| code != other.code)
                {
                    return Err(Stop::Fail("currency"));
                }
                Some((other.text, other.code, false))
            }
            None => self.money(line, &leg, asks)?,
        };
        // A valued transfer is no trade: money counts as the other side of
        // coins only where the file shows it moving the other way.
        let opposite = from_side
            || self.columns.signed_total
                && line.number(self.at(Field::Total)).is_some_and(|total| {
                    !total.zero() && way.is_some_and(|way| way == total.negative())
                });
        let label = row.label.clone();
        let traded = match words::label(&label) {
            Label::Trade if self.at(Field::Type).is_some() => money.is_some(),
            _ => opposite,
        };
        let kind = self.kind(&label, way, traded, both, asks)?;
        row.kind = kind;
        row.direction =
            kind.map(incoming)
                .or(way)
                .map(|inbound| if inbound { "inbound" } else { "outbound" });
        if let Some((total, currency, _)) = &money {
            row.currency = Some(currency.clone());
            row.total = plain(total);
            if self
                .memory
                .currency
                .as_ref()
                .is_some_and(|book| book != currency)
            {
                return Err(Stop::Fail("currency"));
            }
        }
        let fee = self.fee(line, &leg, money.as_ref().map(|(_, code, _)| code), asks)?;
        if let Some((text, code)) = &fee {
            row.fee = if values::bitcoin(code) {
                coins(text, code)
            } else {
                plain(text)
            };
            row.fee_asset = Some(if code == "SATS" {
                "BTC".into()
            } else {
                code.clone()
            });
        }
        let Some(kind) = kind else {
            return Ok(None);
        };
        let inbound = incoming(kind);
        if way.is_some_and(|way| way != inbound) {
            return Err(Stop::Fail("no_direction"));
        }
        let trade = matches!(kind, "Buy" | "Sell");
        let mut out = json!({"Date": date, "Type": kind});
        let (side, opposing) = if inbound {
            ("Received", "Sent")
        } else {
            ("Sent", "Received")
        };
        out[format!("{side} Asset")] = json!(leg.code);
        out[format!("{side} Amount")] = json!(leg.text);
        let mut cash = money.clone();
        if let Some((text, code)) = &fee {
            let mut charge = text.as_str();
            if !values::fiat(code) {
                if inbound {
                    // The file may already show the net quantity received.
                    match self.columns.given.amount_includes_fee {
                        Some(true) => charge = "0",
                        Some(false) if !less(text, code, &leg) => return Err(Stop::Fail("fee")),
                        Some(false) => (),
                        None => asks.push(("fee", fee_question(self.at(Field::Fee)))),
                    }
                } else {
                    match self.columns.given.amount_includes_fee {
                        Some(included) => {
                            if included && !less(text, code, &leg) {
                                return Err(Stop::Fail("fee"));
                            }
                            out["amount_includes_fee"] = json!(included.to_string());
                        }
                        None => asks.push(("fee", fee_question(self.at(Field::Fee)))),
                    }
                }
            } else {
                let Some((total, currency, from_price)) = &mut cash else {
                    if asks.is_empty() {
                        return Err(Stop::Fail("fee"));
                    }
                    return Ok(None);
                };
                if !trade || currency != code {
                    return Err(Stop::Fail("fee"));
                }
                let included = if from_side {
                    self.columns.given.amount_includes_fee
                } else if *from_price {
                    Some(false)
                } else {
                    self.columns.total_has_fee
                };
                match included {
                    // The normalizer adds a buyer's fee and takes off a
                    // seller's; give it the price before either.
                    Some(true) if !text.is_empty() && !total.is_empty() => {
                        *total = without_fee(total, text, inbound).ok_or(Stop::Fail("fee"))?;
                    }
                    Some(_) => (),
                    None => asks.push(("fee", fee_question(self.at(Field::Fee)))),
                }
            }
            out["Fee Amount"] = json!(charge);
            out["Fee Asset"] = json!(code);
        }
        if let Some((total, currency, from_price)) = cash {
            if let (true, Some((original, ..))) = (from_side, &money) {
                if line.number(self.at(Field::Total)).is_some_and(|n| n.zero()) {
                    return Err(Stop::Fail("amount"));
                }
                if let Some((reported, code)) = self.money_cell(line, Field::Total, asks)? {
                    if code != currency {
                        return Err(Stop::Fail("currency"));
                    }
                    // A second total can repeat the cash leg or state the
                    // principal before an explicitly included fiat fee.
                    if asks.is_empty() {
                        let value = |s: &str| dec(s).map_err(|_| Stop::Fail("amount"));
                        let reported = value(&reported)?;
                        if reported != value(&total)? && reported != value(original)? {
                            return Err(Stop::Fail("amount"));
                        }
                    }
                }
            }
            if trade {
                // Both figures must describe the same execution. Cash is
                // gross here, even if the file stated a net settlement.
                if !from_price && asks.is_empty() {
                    if let Some((price, code)) = self.money_cell(line, Field::Price, asks)? {
                        if code != currency {
                            return Err(Stop::Fail("currency"));
                        }
                        let n = |s: &str| parse(s).ok_or(Stop::Fail("amount"));
                        let included = fee.as_ref().filter(|(_, code)| {
                            !inbound
                                && !values::fiat(code)
                                && self.columns.given.amount_includes_fee == Some(true)
                        });
                        if !settlement::agrees(
                            &n(&self.priced_units(&leg, included)?)?,
                            &n(&price)?,
                            &n(&total)?,
                            &currency,
                        )
                        .map_err(|_| Stop::Fail("amount"))?
                        {
                            return Err(Stop::Fail("amount"));
                        }
                    }
                }
                out[format!("{opposing} Asset")] = json!(currency);
                out[format!("{opposing} Amount")] = json!(total);
            } else {
                out["Fiat Value"] = json!(total);
            }
            if from_price {
                out[ledger::RATE_GIVEN] = json!(true);
            }
        }
        if !asks.is_empty() {
            return Ok(None);
        }
        for (field, name) in [
            (Field::Txid, "Tx-ID"),
            (Field::Note, "Note"),
            (Field::Counterparty, "Counterparty"),
        ] {
            let cell = line.get(self.at(field));
            if !cell.is_empty() {
                out[name] = json!(cell);
            }
        }
        out[SOURCE_ROW] = json!(book::source_row(self.header, line.cells));
        let input = csv::Row {
            headers: out.as_object().expect("a row").keys().cloned().collect(),
            data: out,
            rest: None,
            original: None,
        };
        let record = ledger::record_for(input, line.at, Some(leg.asset()))
            .map_err(|error| Stop::Fail(reason(&error)))?;
        // What the import does next, so that no row can fail the whole file.
        let normalized = normalize(&record).map_err(|error| Stop::Fail(reason(&error)))?;
        row.amount = record.data["amount"].as_str().and_then(plain);
        // The source cells retain the original cash figure. Show the
        // actual booked value here, including any fee adjustment.
        row.total = match normalized.fields.get("fiat_value_exact") {
            Some(Sql::Text(value)) => Some(value.clone()),
            _ => None,
        };
        Ok(Some(Box::new((record, normalized))))
    }

    /// The row's fee and its unit; `None` for no fee.
    fn fee(
        &self,
        line: &Line<'_>,
        leg: &Leg,
        currency: Option<&String>,
        asks: &mut Vec<(&'static str, Question)>,
    ) -> Result<Option<(String, String)>, Stop> {
        let Some((number, text)) = self.figure(line, Field::Fee, "fee", asks)? else {
            return Ok(None);
        };
        if number.zero() {
            return Ok(None);
        }
        let at = self.at(Field::Fee).expect("a figure has a column");
        let cell = line.get(self.at(Field::FeeAsset));
        let named = if cell.is_empty() {
            None
        } else {
            Some(values::declared(cell).ok_or(Stop::Fail("fee"))?)
        };
        let stated = match &self.columns.list[at].unit {
            Unit::Is(code) | Unit::Row(Some(code)) => Some(code),
            _ => None,
        };
        let header = self.columns.header_unit(at);
        check_units(
            [
                named.as_ref(),
                number.unit.as_ref(),
                stated,
                header.as_ref(),
            ],
            "fee",
        )?;
        let mut ask_unit = |options, likely| {
            asks.push((
                "fee",
                Question {
                    value: Some(line_header(self.columns, at)),
                    ..self.unit_question(line, at, &(options, likely))
                },
            ));
            Ok(None)
        };
        let code = match (&number.unit, &self.columns.list[at].unit) {
            (Some(unit), _) | (_, Unit::Is(unit)) => unit.clone(),
            (_, Unit::Row(_)) if named.is_some() => named.ok_or(Stop::Fail("fee"))?,
            (_, Unit::Row(Some(unit))) => unit.clone(),
            (_, Unit::Coins) => leg.unit.clone(),
            // A cash leg can be present without a Total or Price column.
            (_, Unit::Sides) => match currency {
                Some(cash) => return ask_unit(vec![cash.clone(), leg.unit.clone()], None),
                None => leg.unit.clone(),
            },
            (_, Unit::Open(options, likely)) => return ask_unit(options.clone(), likely.clone()),
            (_, Unit::Row(None)) => return Err(Stop::Fail("fee")),
            // The trade's currency; a fee in money needs one.
            _ => match currency {
                Some(code) => code.clone(),
                None if asks.is_empty() => return Err(Stop::Fail("fee")),
                None => return Ok(None),
            },
        };
        if values::bitcoin(&code) {
            if !values::bitcoin(leg.asset())
                || (code == "LBTC") != (leg.asset() == "LBTC")
                    && values::per_coin(&code) == Some("1")
            {
                return Err(Stop::Fail("fee"));
            }
            return in_coins(text, &code, leg.asset())
                .map(Some)
                .ok_or(Stop::Fail("fee"));
        }
        if !values::fiat(&code) {
            if code != leg.asset() {
                return Err(Stop::Fail("fee"));
            }
            check_quantity(&text, &code, "fee")?;
        }
        Ok(Some((text, code)))
    }
}

/// A Bitcoin denomination can refine BTC, but an amount or fee cannot
/// change its ticker between the column, the asset cell and the number.
fn check_units(codes: [Option<&String>; 4], reason: &'static str) -> Result<(), Stop> {
    let mut asset = None;
    let mut denomination = None;
    for code in codes.into_iter().flatten() {
        if let Some(per) = values::per_coin(code).filter(|&per| per != "1") {
            if denomination.replace(per).is_some_and(|other| other != per) {
                return Err(Stop::Fail(reason));
            }
        } else if asset.replace(code).is_some_and(|other| other != code) {
            return Err(Stop::Fail(reason));
        }
    }
    if denomination.is_some() && asset.is_some_and(|code| !values::bitcoin(code)) {
        return Err(Stop::Fail(reason));
    }
    Ok(())
}

/// Check before ledger arithmetic can shorten the original digits.
fn check_quantity(text: &str, code: &str, field: &'static str) -> Result<(), Stop> {
    if text.is_empty() {
        return Ok(());
    }
    let Some(PriceNumber::Finite(amount)) = parse(text) else {
        return Err(Stop::Fail(field));
    };
    assets::exact_units(code, field, &amount).map_err(|_| Stop::Fail(field))?;
    Ok(())
}

fn line_header(columns: &Columns, at: usize) -> String {
    columns.headers[at].clone()
}

fn fee_question(column: Option<usize>) -> Question {
    Question {
        column,
        options: vec![json!(false), json!(true)],
        ..Question::new("fee_included")
    }
}

fn parse(text: &str) -> Option<PriceNumber> {
    PriceNumber::parse(text).ok()
}
fn plain(text: &str) -> Option<String> {
    parse(text).map(|n| ledger::fixed(&n))
}
/// A quantity counted in `unit` as the ledger takes it: coins and sats as
/// they are, any other unit in coins. `None` for one finer than a
/// millisatoshi, which the book cannot hold.
fn in_coins(text: String, unit: &str, coin: &str) -> Option<(String, String)> {
    // Still open: a question holds the row back.
    if text.is_empty() {
        return Some((text, coin.to_owned()));
    }
    // A denomination is a power of ten. Reject sub-msat digits in the
    // original fixed-point cell before decimal division can round them away.
    let per = values::per_coin(unit)?;
    let precision = text
        .split_once('.')
        .map_or(0, |(_, f)| f.trim_end_matches('0').len());
    if precision + (per.len() - 1) > 11 {
        return None;
    }
    let whole = arithmetic(&parse(&text)?, &parse(per)?, '/').ok()?;
    let PriceNumber::Finite(quantity) = &whole else {
        return None;
    };
    assets::exact_units("BTC", "amount", quantity).ok()?;
    if values::per_coin(unit) == Some("1") {
        return Some((text, coin.to_owned()));
    }
    if unit == "SATS" && coin == "BTC" {
        return Some((text, unit.to_owned()));
    }
    Some((ledger::fixed(&whole), coin.to_owned()))
}
/// A quantity in whole coins.
fn coins(text: &str, code: &str) -> Option<String> {
    ledger::btc(parse(text)?, code)
        .ok()
        .map(|n| ledger::fixed(&n))
}
fn multiply(a: &str, b: &str) -> Option<String> {
    arithmetic(&parse(a)?, &parse(b)?, '*')
        .ok()
        .map(|n| ledger::fixed(&n))
}
/// Whether a fee is less than the coins it was taken from.
fn less(fee: &str, code: &str, leg: &Leg) -> bool {
    let rest = || {
        let amount = parse(&coins(&leg.text, &leg.code)?)?;
        let rest = arithmetic(&amount, &parse(&coins(fee, code)?)?, '-').ok()?;
        positive(&rest).ok()
    };
    rest() == Some(true)
}
/// A total with its fee in it, as the price before the fee.
fn without_fee(total: &str, fee: &str, buying: bool) -> Option<String> {
    let rest = arithmetic(&parse(total)?, &parse(fee)?, if buying { '-' } else { '+' }).ok()?;
    (truth(&rest) && positive(&rest).ok()?).then(|| ledger::fixed(&rest))
}
fn reason(error: &AppError) -> &'static str {
    let says = |text: &str| error.message.contains(text);
    if says("Date") {
        "date"
    } else if says("fee") || says("Fee") {
        "fee"
    } else if says("currency") {
        "currency"
    } else if says("not a number") || says("unit") {
        "amount"
    } else {
        "other"
    }
}
