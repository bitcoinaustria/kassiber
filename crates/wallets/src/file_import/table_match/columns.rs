//! Which column is what, and how its cells read: units, the order of a
//! date, the decimal separator. Suggested from the header and the cells;
//! what neither settles stays open and becomes a question.
use super::*;
use values::{Number, Shape};

/// The coin or currency a column's figures are in.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum Unit {
    /// Every row, whatever a neighbour column says.
    Is(String),
    /// Named by the row (an asset, currency or pair column), else by this.
    Row(Option<String>),
    /// The same coin as the row's amount: a fee without a unit of its own.
    Coins,
    /// The same currency as the row's total: likewise.
    Money,
    /// Received and sent columns can describe a transfer or a trade.
    Sides,
    /// Asked: the choices, and the likely one.
    Open(Vec<String>, Option<String>),
    #[default]
    None,
}

pub(super) struct Column {
    pub field: Field,
    from: &'static str,
    pub words: Vec<String>,
    shape: Shape,
    pub unit: Unit,
    /// How `1.820` reads here, once known.
    pub decimal: Option<char>,
    /// The scores of the fields this column could hold, best first.
    fields: Vec<(Field, i32)>,
}

pub(super) struct Columns {
    pub list: Vec<Column>,
    /// Named candidates that still need a user choice.
    choices: BTreeMap<Field, Vec<usize>>,
    /// The headers as the file writes them.
    pub headers: Vec<String>,
    pub asset_class: Option<usize>,
    /// The user's plan over the remembered one.
    pub given: Plan,
    pub order: Option<Order>,
    /// The orders every date allows, when more than one does.
    pub orders: Vec<Order>,
    pub likely_order: Option<Order>,
    /// The separator the other columns prove, for a question's suggestion.
    pub likely_decimal: Option<char>,
    /// Every date is a midnight: a workbook's way to write a day.
    pub midnight: bool,
    /// Some amounts are negative: the sign says which way the coins went.
    pub signed: bool,
    /// So are some totals: money went the other way than the coins.
    pub signed_total: bool,
    pub status: Vec<usize>,
    pub flags: Vec<(usize, bool)>,
    /// Whether a total in money has the fee in it; `None` asks.
    pub total_has_fee: Option<bool>,
}

fn fits(field: Field, shape: &Shape) -> bool {
    match field {
        Field::Date => shape.mostly(shape.dates) || shape.mostly(shape.epochs),
        Field::Time => shape.mostly(shape.clocks),
        Field::Type => {
            shape.filled > 0
                && shape.numbers + shape.dates + shape.pairs + shape.txids == 0
                && !shape.mostly(shape.codes)
                && shape.labels.len() <= values::MAX_LABELS
        }
        Field::Amount
        | Field::Received
        | Field::Sent
        | Field::Price
        | Field::Total
        | Field::Fee => shape.mostly(shape.numbers),
        Field::Asset | Field::ReceivedAsset | Field::SentAsset | Field::FeeAsset => {
            shape.mostly(shape.codes) && (field != Field::Asset || shape.fiat < shape.codes)
        }
        Field::Currency => shape.mostly(shape.codes) && shape.bitcoin == 0 && shape.fiat > 0,
        Field::Pair => shape.mostly(shape.pairs),
        Field::Txid => shape.mostly(shape.txids),
        Field::Note | Field::Counterparty => {
            shape.filled > 0 && shape.numbers + shape.dates < shape.filled
        }
        Field::Ignore => true,
    }
}

/// How well a column fits `field`; 0 for not at all. The bool: its header
/// says so.
fn score(
    field: Field,
    mut named: i32,
    words: &[String],
    shape: &Shape,
    unit: Option<&str>,
) -> (i32, bool) {
    if words::asset_class(words) {
        return (0, false);
    }
    // A malformed neighbour must not demote a reported crypto ticker
    // to the quote currency and leave the amount to default to BTC.
    if matches!(words, [w] if matches!(w.as_str(), "currency" | "waehrung" | "ccy"))
        && shape.codes > shape.fiat
        && matches!(field, Field::Asset | Field::Currency)
    {
        return if field == Field::Asset {
            (70, true)
        } else {
            (0, false)
        };
    }
    // Unknown type codes need a label decision even when they look like
    // tickers or numbers. Missing or malformed tickers must not default to BTC.
    let declared = named > 0
        && (field == Field::Type && named > 70
            || field == Field::Pair
            && matches!(words.join(" ").as_str(), "pair" | "market" | "markt")
            || matches!(
                field,
                Field::SentAsset | Field::ReceivedAsset | Field::FeeAsset
            )
            // A plain Currency column can also hold the crypto ticker.
            || field == Field::Currency
                && (named >= 90 || !fits(Field::Asset, shape))
            || field == Field::Asset
                && matches!(
                    words.join(" ").as_str(),
                    "asset" | "ticker" | "symbol" | "coin" | "base currency"
                ));
    // A broken value in a short export must not hide an explicitly
    // named amount column. Each row still has to parse and balance.
    let amount = field == Field::Amount
        && named >= 70
        && shape.filled > 0
        && (shape.numbers > 0
            || matches!(
                words.first().map(String::as_str),
                Some("amount" | "quantity" | "menge" | "betrag")
            ));
    // Both sides of a trade must reach row validation even if all the
    // sampled amounts on one side are malformed or denominated in fiat.
    let side = matches!(field, Field::Received | Field::Sent);
    let monetary = (side || field == Field::Fee || field.money()) && named > 0 && shape.filled > 0;
    let date = field == Field::Date && named >= 90 && shape.dates + shape.epochs > 0;
    if !fits(field, shape) && !declared && !amount && !monetary && !date {
        return (0, false);
    }
    let figure = field.coins() || field.money() || field == Field::Fee;
    if figure && words::quiet(words) {
        return (0, false);
    }
    match unit {
        Some(unit) if field == Field::Amount && values::fiat(unit) => return (0, false),
        Some(unit)
            if field == Field::Amount
                && words.len() == 1
                && assets::accepts_crypto_ticker(unit)
                && words::unit(words).is_some() =>
        {
            named = named.max(65)
        }
        Some(unit) if field.money() && values::bitcoin(unit) => {
            // A price may name the denominator here and the currency elsewhere.
            if field == Field::Total || named == 0 {
                return (0, false);
            }
        }
        Some(unit) if field == Field::Total && values::fiat(unit) => named = named.max(70),
        Some(unit) if field == Field::Amount && values::bitcoin(unit) && named > 0 => named += 10,
        _ => (),
    }
    if field == Field::Type {
        // `Description` is a type only where its texts are ones.
        if named <= 70 && shape.known_labels * 2 < shape.filled {
            named = 0;
        } else if named > 0 && shape.known_labels > 0 {
            named += 10;
        }
    }
    if field == Field::Date && shape.dates == 0 && named == 0 {
        return (0, false);
    }
    if named > 0 {
        return (named, true);
    }
    let seen = match field {
        Field::Pair | Field::Txid => 58,
        Field::Type if shape.known_labels * 2 >= shape.filled => 55,
        Field::Date | Field::Time => 50,
        Field::Asset if shape.bitcoin > 0 => 50,
        Field::Currency if shape.fiat > 0 => 45,
        // Without a header, the figure beside `BTC` is the amount.
        Field::Amount if words.is_empty() && unit.is_some_and(values::bitcoin) => 40,
        _ => 0,
    };
    (seen, false)
}

/// The unit a figure's header names, or the one its ticker column holds
/// throughout (`Amount, Currency, Amount, Currency`).
fn unit_hint(at: usize, words: &[Vec<String>], shapes: &[Shape]) -> Option<String> {
    if let Some(unit) = words::unit(&words[at]) {
        return Some(unit);
    }
    // An unknown count of bitcoin is still bitcoin.
    if words::odd_unit(&words[at]) {
        return Some("BTC".into());
    }
    let codes = |at: usize| shapes.get(at).filter(|s| s.mostly(s.codes));
    // `0.01, BTC, 600`: the ticker belongs to the figure before it.
    let before = || {
        let owned = at >= 2 && shapes[at - 2].mostly(shapes[at - 2].numbers);
        at.checked_sub(1).filter(|_| !owned).and_then(codes)
    };
    let neighbour = codes(at + 1).or_else(before)?;
    if neighbour.fiat == neighbour.codes {
        Some("EUR".into())
    } else {
        (neighbour.bitcoin == neighbour.codes).then(|| "BTC".into())
    }
}

type Ranked = Vec<Vec<(Field, i32, bool)>>;

/// One field per column, the clearest first; fields in `taken` are gone.
fn assign(
    ranked: &Ranked,
    open: &[bool],
    taken: &mut BTreeSet<Field>,
) -> Vec<Option<(Field, bool)>> {
    let mut all: Vec<(i32, usize, Field, bool)> = ranked
        .iter()
        .enumerate()
        .filter(|(at, _)| open[*at])
        .flat_map(|(at, list)| list.iter().map(move |(f, s, n)| (*s, at, *f, *n)))
        .collect();
    all.sort_by_key(|(score, at, field, _)| (std::cmp::Reverse(*score), *at, *field));
    let mut out = vec![None; ranked.len()];
    for (_, at, field, named) in all {
        // One amount, or a received and a sent side, never both.
        let sides = |f: &Field| matches!(f, Field::Received | Field::Sent);
        let clash = match field {
            Field::Amount => taken.iter().any(sides),
            Field::Received | Field::Sent => taken.contains(&Field::Amount),
            _ => false,
        };
        if out[at].is_none() && !clash && taken.insert(field) {
            out[at] = Some((field, named));
        }
    }
    out
}

impl Columns {
    pub fn of(
        table: &read::Table,
        plan: &Plan,
        stored: Option<&Plan>,
        memory: &Memory,
    ) -> Result<Self, AppError> {
        let width = table.headers.len();
        let words: Vec<_> = table.headers.iter().map(|h| words::split(h)).collect();
        let shapes: Vec<_> = (0..width).map(|at| Shape::of(table.column(at))).collect();
        // A paired export names its two sides even when one has only bad
        // amounts or happens to hold fiat throughout the sample.
        let paired = ["buy asset", "buy amount", "sell asset", "sell amount"]
            .iter()
            .all(|header| words.iter().any(|w| w.join(" ") == *header));
        let mut ranked: Ranked = (0..width)
            .map(|at| {
                let unit = unit_hint(at, &words, &shapes);
                let header = words::header(&words[at]);
                let mut list: Vec<_> = FIELDS
                    .iter()
                    .filter(|(f, _)| *f != Field::Ignore)
                    .filter_map(|(f, _)| {
                        if paired
                            && matches!(
                                (*f, words[at].join(" ").as_str()),
                                (Field::Received, "buy amount") | (Field::Sent, "sell amount")
                            )
                        {
                            return Some((*f, 125, true));
                        }
                        let (score, named) =
                            score(*f, header(*f), &words[at], &shapes[at], unit.as_deref());
                        (score > 0).then_some((*f, score, named))
                    })
                    .collect();
                list.sort_by_key(|(_, score, _)| std::cmp::Reverse(*score));
                // A second fee is never a fallback trade total.
                if matches!(list.first(), Some((Field::Fee, _, true))) {
                    list.truncate(1);
                }
                list
            })
            .collect();
        // Both sides of a movement beat a single amount column.
        let side = |f: Field| {
            ranked
                .iter()
                .any(|l| l.iter().any(|(g, s, _)| *g == f && *s > 60))
        };
        if side(Field::Received) && side(Field::Sent) {
            for list in &mut ranked {
                list.retain(|(f, ..)| *f != Field::Amount);
            }
        } else if ranked.iter().flatten().any(|(f, ..)| *f == Field::Amount) {
            for list in &mut ranked {
                list.retain(|(f, ..)| !matches!(f, Field::Received | Field::Sent));
            }
        }
        for index in plan.columns.iter().map(|(index, ..)| *index) {
            if index >= width {
                return Err(refuse(
                    format!("This table has no column {}", index + 1),
                    "Match the columns of this file.",
                ));
            }
        }
        let suggested = assign(&ranked, &vec![true; width], &mut BTreeSet::new());
        let mut fields: Vec<Option<(Field, &'static str, Option<String>)>> = vec![None; width];
        let mut taken = BTreeSet::new();
        for (origin, columns) in [
            ("user", Some(&plan.columns)),
            ("remembered", stored.map(|s| &s.columns)),
        ] {
            for (at, field, unit) in columns.into_iter().flatten() {
                // A previously empty fee can replace or supplement an old one.
                // Re-evaluate the choice whenever a new charge appears.
                if origin == "remembered"
                    && *field == Field::Fee
                    && ranked.iter().enumerate().any(|(i, list)| {
                        matches!(list.first(), Some((Field::Fee, _, true)))
                            && !columns.into_iter().flatten().any(|(index, ..)| *index == i)
                    })
                {
                    continue;
                }
                let free = *field == Field::Ignore || !taken.contains(field);
                if *at < width && fields[*at].is_none() && free {
                    taken.insert(*field);
                    fields[*at] = Some((*field, origin, unit.clone()));
                }
            }
        }
        taken.remove(&Field::Ignore);
        let mut open: Vec<bool> = fields.iter().map(Option::is_none).collect();
        // Column order cannot decide which of two equally well supported
        // quantities or tickers the user meant. Check even on a round trip
        // with both marked "ignore" in the pending plan.
        let mut choices = BTreeMap::new();
        for field in [Field::Amount, Field::Asset, Field::Fee] {
            if taken.contains(&field)
                || field == Field::Amount
                    && (taken.contains(&Field::Sent) || taken.contains(&Field::Received))
                || !suggested.contains(&Some((field, true)))
            {
                continue;
            }
            let candidates: Vec<_> = ranked
                .iter()
                .enumerate()
                .filter_map(|(i, list)| {
                    let &(first, score, named) = list.first()?;
                    (first == field && named && shapes[i].filled > 0).then_some((i, score))
                })
                .collect();
            let Some(best) = candidates.iter().map(|(_, score)| *score).max() else {
                continue;
            };
            let tied: Vec<_> = candidates
                .into_iter()
                // A commission may already be included in the fee. Neither
                // summing nor dropping it is safe, regardless of header score.
                .filter_map(|(i, s)| (field == Field::Fee || s == best).then_some(i))
                .collect();
            if tied.len() > 1 {
                // Do not repurpose the unchosen amount as a price or total.
                for &index in &tied {
                    open[index] = false;
                }
                taken.insert(field);
                choices.insert(field, tied);
            }
        }
        let rest = assign(&ranked, &open, &mut taken);
        let remembered = |at: usize, field: Field| {
            stored.is_some_and(|s| s.columns.iter().any(|(i, f, _)| *i == at && *f == field))
        };
        let given = plan.over(stored);
        let list = words
            .into_iter()
            .zip(shapes)
            .enumerate()
            .map(|(at, (words, shape))| {
                let origin = |found: Option<(Field, bool)>| match found {
                    Some((_, true)) => "header",
                    Some((_, false)) => "values",
                    None => "none",
                };
                let (field, from, unit) = match fields[at].take() {
                    // A plan sent back unchanged keeps where it came from.
                    Some((field, _, unit)) => {
                        // A unit the user left open is still weighed as the
                        // one the book remembers, not suggested afresh.
                        let unit = unit.or_else(|| {
                            stored?
                                .columns
                                .iter()
                                .find(|(i, f, _)| *i == at && *f == field)?
                                .2
                                .clone()
                        });
                        let same = suggested[at].map_or(Field::Ignore, |(f, _)| f) == field;
                        let from = if remembered(at, field) {
                            "remembered"
                        } else if same {
                            origin(suggested[at])
                        } else {
                            "user"
                        };
                        (field, from, unit)
                    }
                    None => (
                        rest[at].map_or(Field::Ignore, |(field, _)| field),
                        origin(rest[at]),
                        None,
                    ),
                };
                Column {
                    field,
                    from,
                    unit: unit.map_or(Unit::None, Unit::Is),
                    decimal: None,
                    fields: ranked[at].iter().map(|(f, s, _)| (*f, *s)).collect(),
                    words,
                    shape,
                }
            })
            .collect::<Vec<_>>();
        // Also a status the user keeps as the note, or one under a name of
        // its own whose every word is one.
        let states = |c: &Column| {
            let known = |text: &String| words::state(text) != words::State::Unknown;
            !c.shape.labels.is_empty() && c.shape.labels.iter().all(known)
        };
        let status = (0..list.len())
            .filter(|at| {
                let c: &Column = &list[*at];
                matches!(c.field, Field::Ignore | Field::Note | Field::Counterparty)
                    && c.shape.dates + c.shape.clocks + c.shape.txids == 0
                    && (words::status_header(&c.words) || c.field == Field::Ignore && states(c))
            })
            .collect();
        let mut columns = Self {
            choices,
            asset_class: list.iter().position(|c| words::asset_class(&c.words)),
            headers: table.headers.clone(),
            given,
            order: None,
            orders: vec![],
            likely_order: None,
            likely_decimal: None,
            midnight: false,
            signed: false,
            signed_total: false,
            status,
            flags: table
                .headers
                .iter()
                .enumerate()
                .filter(|(at, _)| {
                    !matches!(list[*at].field, Field::Date | Field::Time | Field::Txid)
                })
                .filter_map(|(at, name)| settlement::flag(name).map(|expected| (at, expected)))
                .collect(),
            list,
            total_has_fee: None,
        };
        columns.read_dates(table);
        columns.read_decimals(table);
        let from_user = |at: usize| {
            plan.columns
                .iter()
                .any(|(index, _, unit)| *index == at && unit.is_some())
        };
        columns.read_units(table, &from_user, memory);
        if plan.columns.is_empty() && stored.is_none() {
            columns.price_or_total(table);
        }
        columns.read_fees(table, memory);
        Ok(columns)
    }

    pub fn at(&self, field: Field) -> Option<usize> {
        self.list.iter().position(|c| c.field == field)
    }

    pub fn blocked(&self) -> Option<&'static str> {
        if self.choices.contains_key(&Field::Amount) {
            Some("amount_choice")
        } else if self.choices.contains_key(&Field::Asset) {
            Some("asset_choice")
        } else if self.choices.contains_key(&Field::Fee) {
            Some("fee_choice")
        } else if self.at(Field::Date).is_none() {
            Some("date")
        } else if [Field::Amount, Field::Received, Field::Sent]
            .iter()
            .all(|f| self.at(*f).is_none())
        {
            Some("amount")
        } else {
            None
        }
    }

    /// The order of `03/04/2025`: settled by a day past the twelfth, or by
    /// dates that read the same either way; else asked.
    fn read_dates(&mut self, table: &read::Table) {
        let Some(at) = self.at(Field::Date) else {
            return;
        };
        let dates: Vec<_> = table.column(at).filter_map(values::when).collect();
        // A delimited file never synthesizes a clock for a bare day.
        self.midnight =
            table.sheet.is_some() && dates.iter().all(|w| w.clock.as_deref() == Some("00:00:00"));
        let open: Vec<_> = dates.into_iter().filter(values::When::open).collect();
        if open.is_empty() {
            return;
        }
        let days = |order: Order| -> Vec<Option<String>> {
            open.iter().map(|w| w.day(Some(order))).collect()
        };
        let read: Vec<_> = [Order::Dmy, Order::Mdy, Order::Ymd]
            .into_iter()
            .map(|order| (order, days(order)))
            .filter(|(_, days)| days.iter().any(Option::is_some))
            .collect();
        let whole: Vec<_> = read
            .iter()
            .filter(|(_, days)| days.iter().all(Option::is_some))
            .collect();
        let settled = match whole.as_slice() {
            [] => None,
            [first, others @ ..] => others
                .iter()
                .all(|(_, days)| *days == first.1)
                .then_some(first.0),
        };
        self.order = settled.or(self.given.date_order);
        if self.order.is_some() {
            return;
        }
        let choices = if whole.is_empty() {
            read.iter().collect()
        } else {
            whole
        };
        self.orders = choices.iter().map(|(order, _)| *order).collect();
        // Exports are sorted: one order that runs one way is the likely one.
        let sorted: Vec<_> = choices
            .iter()
            .filter(|(_, days)| {
                days.len() > 2 && (days.is_sorted() || days.iter().rev().is_sorted())
            })
            .collect();
        if let [(order, _)] = sorted.as_slice() {
            self.likely_order = Some(*order);
        }
    }

    fn figures(&self) -> Vec<usize> {
        (0..self.list.len())
            .filter(|at| {
                let field = self.list[*at].field;
                field.coins() || field.money() || field == Field::Fee
            })
            .collect()
    }

    /// What `1.820` means, per column: proven by the column's other cells
    /// (`0,5`), by the other columns where the mark cannot be theirs, or
    /// stated by the plan. One proof never decides for another column that
    /// uses the same mark: 0.01 BTC says nothing about 1.820 EUR.
    fn read_decimals(&mut self, table: &read::Table) {
        let mut seen = vec![];
        for at in self.figures() {
            let numbers: Vec<Number> = table
                .lines(&self.given)
                .filter_map(|l| l.number(Some(at)))
                .collect();
            let proofs: BTreeSet<char> = numbers.iter().filter_map(|n| n.proves).collect();
            let marks: BTreeSet<char> = numbers.iter().filter_map(|n| n.ambiguous).collect();
            seen.push((at, proofs, marks));
        }
        let all: BTreeSet<char> = seen
            .iter()
            .flat_map(|(_, proofs, _)| proofs)
            .copied()
            .collect();
        let file = (all.len() == 1).then(|| all.first().copied()).flatten();
        self.likely_decimal = file;
        for (at, proofs, marks) in seen {
            if marks.is_empty() {
                continue;
            }
            let own = (proofs.len() == 1)
                .then(|| proofs.first().copied())
                .flatten();
            self.list[at].decimal = own
                .or(self.given.decimal)
                .or(file.filter(|mark| proofs.is_empty() && !marks.contains(mark)));
        }
    }

    /// An explicit side names its own asset. For a pair, the cash side
    /// carries the quote and the crypto side carries the base.
    pub fn row_asset(&self, line: &read::Line<'_>, field: Field) -> Option<String> {
        let own = match field {
            Field::Received => self.at(Field::ReceivedAsset),
            Field::Sent => self.at(Field::SentAsset),
            _ => None,
        };
        let code = |cell: &str| values::ticker(cell).unwrap_or_else(|| cell.to_uppercase());
        let side = line.get(own);
        if !side.is_empty() {
            return Some(code(side));
        }
        let pair = values::pair(line.get(self.at(Field::Pair)));
        let shared = line.get(self.at(Field::Asset));
        if shared.is_empty() && pair.is_none() {
            return None;
        }
        if matches!(field, Field::Sent | Field::Received) {
            let at = self.at(field)?;
            let stated = line
                .number(Some(at))
                .and_then(|n| n.unit)
                .or_else(|| self.header_unit(at))
                .or_else(|| match &self.list[at].unit {
                    Unit::Is(unit) => Some(unit.clone()),
                    _ => None,
                });
            let cash = match stated {
                Some(unit) => values::fiat(&unit),
                None if pair.is_some() => {
                    let label = line.get(self.at(Field::Type));
                    let kind = self
                        .given
                        .kinds
                        .get(&ledger::key(label))
                        .and_then(|(_, k)| *k)
                        .or_else(|| match words::label(label) {
                            words::Label::Is(kind) => Some(kind),
                            _ => None,
                        });
                    matches!(
                        (field, kind),
                        (Field::Sent, Some("Buy")) | (Field::Received, Some("Sell"))
                    )
                }
                None => false,
            };
            if cash {
                return pair.map(|(_, quote)| quote);
            }
        }
        if !shared.is_empty() {
            return Some(code(shared));
        }
        pair.map(|(base, _)| base)
    }
    /// The currency the row names: its currency column, or the pair's quote.
    pub fn row_currency(&self, line: &read::Line<'_>) -> Option<String> {
        let cell = line.get(self.at(Field::Currency));
        if !cell.is_empty() {
            return Some(values::ticker(cell).unwrap_or_else(|| cell.to_uppercase()));
        }
        values::pair(line.get(self.at(Field::Pair))).map(|(_, quote)| quote)
    }

    fn read_units(
        &mut self,
        table: &read::Table,
        from_user: &dyn Fn(usize) -> bool,
        memory: &Memory,
    ) {
        for field in [Field::Amount, Field::Received, Field::Sent] {
            let Some(at) = self.at(field) else { continue };
            let numbers: Vec<Number> = table
                .lines(&self.given)
                .filter(|line| {
                    self.row_asset(line, field)
                        .is_none_or(|code| values::bitcoin(&code))
                })
                .filter_map(|line| line.number(Some(at)))
                .collect();
            self.signed |= field == Field::Amount
                && table
                    .lines(&self.given)
                    .filter_map(|line| line.number(Some(at)))
                    .any(|n| n.negative() && !n.zero());
            if !from_user(at) {
                self.list[at].unit = self.coin_unit(table, at, field, &numbers);
            }
        }
        if let Some(total) = self.at(Field::Total) {
            self.signed_total = table
                .lines(&self.given)
                .filter_map(|line| line.number(Some(total)))
                .any(|n| n.negative() && !n.zero());
        }
        let named = |columns: &Self, at: usize| {
            words::unit(&columns.list[at].words).filter(|unit| values::fiat(unit))
        };
        let money: Vec<usize> = [Field::Total, Field::Price]
            .iter()
            .filter_map(|f| self.at(*f))
            .collect();
        let shared = money.iter().find_map(|at| match &self.list[*at].unit {
            Unit::Is(unit) => Some(unit.clone()),
            _ => named(self, *at),
        });
        let per_row = table
            .lines(&self.given)
            .any(|line| self.row_currency(&line).is_some());
        for at in money {
            if matches!(self.list[at].unit, Unit::Is(_)) {
                continue;
            }
            let symbols = table
                .lines(&self.given)
                .any(|line| line.number(Some(at)).is_some_and(|n| n.unit.is_some()));
            self.list[at].unit = if let Some(unit) = named(self, at) {
                Unit::Is(unit)
            } else if per_row || symbols {
                Unit::Row(shared.clone())
            } else if let Some(unit) = &shared {
                Unit::Is(unit.clone())
            } else {
                Unit::Open(currencies(memory), memory.currency.clone())
            };
        }
    }

    pub fn header_unit(&self, at: usize) -> Option<String> {
        let words = &self.list[at].words;
        if words::odd_unit(words) {
            return None;
        }
        words::unit(words).or_else(|| {
            // A short, uppercase ticker next to an amount, e.g. Amount (NEAR).
            let raw = self.headers[at].trim();
            let bracketed = raw.ends_with([')', ']']);
            let raw = raw.trim_end_matches([')', ']']);
            let code = raw.rsplit([' ', '(', '[', '_']).next()?;
            if code == raw
                || matches!(
                    code,
                    "NET" | "GROSS" | "TOTAL" | "FEE" | "AMOUNT" | "VALUE" | "IN" | "OUT"
                )
            {
                return None;
            }
            let explicit = bracketed || code.starts_with(|c: char| c.is_ascii_digit());
            let ticker = explicit
                && code.len() <= 20
                && code.bytes().any(|c| c.is_ascii_uppercase())
                && code
                    .bytes()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
            (ticker || values::code_shaped(code)).then(|| code.to_owned())
        })
    }

    /// BTC or sats. A header or an asset column is believed unless its
    /// figures speak against it; a factor of 100 million is never guessed.
    fn coin_unit(&self, table: &read::Table, at: usize, field: Field, numbers: &[Number]) -> Unit {
        let codes: BTreeSet<String> = table
            .lines(&self.given)
            .filter_map(|line| self.row_asset(&line, field))
            .filter(|code| values::bitcoin(code))
            .collect();
        let stated = match &self.list[at].unit {
            Unit::Is(unit) => Some(unit.clone()),
            _ => self.header_unit(at),
        };
        if stated
            .as_deref()
            .is_some_and(|s| values::declared(s).is_none())
        {
            return Unit::Row(None);
        }
        let whole = numbers.iter().all(|n| {
            n.ambiguous.is_none()
                && n.text
                    .split_once('.')
                    .is_none_or(|(_, f)| f.bytes().all(|b| b == b'0'))
        });
        let most = numbers.iter().map(Number::rough).fold(0., f64::max);
        if stated.is_none() && words::odd_unit(&self.list[at].words) {
            return Unit::Open(values::COIN_UNITS.map(String::from).to_vec(), None);
        }
        // A rarer unit is written on purpose.
        let plain = |code: &str| matches!(code, "BTC" | "LBTC" | "SATS");
        if let Some(unit) = stated.as_ref().filter(|unit| !plain(unit)) {
            return Unit::Is(unit.clone());
        }
        let ask = |likely: &str| {
            let mut choices = vec!["BTC".to_owned(), "SATS".to_owned()];
            if codes.contains("LBTC") || stated.as_deref() == Some("LBTC") {
                choices.push("LBTC".into());
            }
            Unit::Open(choices, Some(likely.to_owned()))
        };
        if numbers.iter().all(Number::zero) {
            return stated.map_or(Unit::Row(None), Unit::Is);
        }
        // Whole numbers from 21 up are sats far more often than bitcoins.
        let large = whole && most >= 21.;
        let sats = |unit: Option<&str>| unit == Some("SATS");
        if sats(stated.as_deref())
            || (stated.is_none() && codes.iter().all(|c| c == "SATS") && !codes.is_empty())
        {
            return if most < 1. {
                ask("BTC")
            } else {
                stated.map_or(Unit::Row(None), Unit::Is)
            };
        }
        // Rows that name their unit themselves need no further word.
        if codes.iter().any(|c| values::per_coin(c) != Some("1")) && stated.is_none() {
            return Unit::Row(None);
        }
        let symbols = numbers.iter().all(|n| n.unit.is_some());
        if large && !symbols {
            return ask("SATS");
        }
        if stated.is_some() || !codes.is_empty() || symbols {
            return stated.map_or(Unit::Row(None), Unit::Is);
        }
        if field != Field::Amount && self.row_sides_named() {
            return Unit::Row(None);
        }
        if whole || most >= 1000. {
            ask("BTC")
        } else {
            Unit::Is("BTC".into())
        }
    }
    fn row_sides_named(&self) -> bool {
        self.at(Field::ReceivedAsset).is_some() || self.at(Field::SentAsset).is_some()
    }

    /// A bare "Preis" can denote the amount paid. Only consider that
    /// interpretation for familiar denominations. Never turn a named total
    /// into a rate or override an explicit per-unit heading.
    fn price_or_total(&mut self, table: &read::Table) {
        let (Some(at), None) = (self.at(Field::Price), self.at(Field::Total)) else {
            return;
        };
        let column = &self.list[at];
        if !matches!(&column.unit, Unit::Is(code) if matches!(code.as_str(), "EUR" | "USD" | "GBP" | "CHF"))
            || !column.words.iter().all(|w| {
                matches!(w.as_str(), "preis" | "price")
                    || values::ticker(w).is_some_and(|code| values::fiat(&code))
            })
        {
            return;
        }
        let (Some(amount), Some(date)) = (self.at(Field::Amount), self.at(Field::Date)) else {
            return;
        };
        let scale = match &self.list[amount].unit {
            Unit::Is(unit) if values::bitcoin(unit) => values::share(unit),
            _ => return,
        };
        let price = |figure: f64| (2_000. ..2_000_000.).contains(&figure);
        let (mut as_price, mut as_total, mut rows) = (0, 0, 0);
        for line in table.lines(&self.given).take(400) {
            let recent = values::when(line.get(Some(date)))
                .and_then(|w| w.day(self.order.or(Some(Order::Dmy))))
                .is_some_and(|day| day.as_str() >= "2018");
            let figures = (line.number(Some(amount)), line.number(Some(at)));
            let (Some(coins), Some(money), true) = (figures.0, figures.1, recent) else {
                continue;
            };
            let Some(money) = money.read(self.list[at].decimal) else {
                return;
            };
            let money: f64 = money.trim_start_matches('-').parse().unwrap_or_default();
            if coins.zero() || money == 0. {
                continue;
            }
            rows += 1;
            as_price += usize::from(price(money));
            as_total += usize::from(price(money / (coins.rough() * scale)));
        }
        if rows > 0 && as_price == 0 && as_total == rows {
            self.list[at].field = Field::Total;
            self.list[at].from = "values";
        }
    }

    /// The fee's unit, and whether a total in money has it in it.
    fn read_fees(&mut self, table: &read::Table, memory: &Memory) {
        let Some(at) = self.at(Field::Fee) else {
            return;
        };
        let money = self.at(Field::Total).or(self.at(Field::Price));
        let amount = self.at(Field::Amount);
        // Fee, coins and money of each row with a fee, for telling readings
        // apart; nothing here is booked.
        let figure = |line: &read::Line<'_>, at: Option<usize>| -> Option<f64> {
            let number = line.number(at)?;
            let text = number.read(self.list[at?].decimal)?;
            text.trim_start_matches('-')
                .parse::<f64>()
                .ok()
                .filter(|n| *n > 0.)
        };
        let scale = amount.map_or(1., |at| match &self.list[at].unit {
            Unit::Is(unit) => values::share(unit),
            _ => 1.,
        });
        let rows: Vec<_> = table
            .lines(&self.given)
            .filter_map(|line| {
                let coins = figure(&line, amount).map(|n| n * scale);
                let price = figure(&line, self.at(Field::Price));
                let total = figure(&line, self.at(Field::Total));
                Some((figure(&line, Some(at))?, coins, price, total))
            })
            .collect();
        if self.list[at].unit == Unit::None {
            let named = self.header_unit(at);
            let symbols = table
                .lines(&self.given)
                .any(|line| line.number(Some(at)).is_some_and(|n| n.unit.is_some()));
            let share = |part: f64, whole: f64| (1e-5..0.2).contains(&(part / whole));
            let mut fee_money = !rows.is_empty();
            let mut fee_coins = !rows.is_empty();
            for (fee, coins, price, total) in &rows {
                let total = total.or(price.zip(*coins).map(|(p, c)| p * c));
                fee_money &= total.is_some_and(|total| share(*fee, total));
                fee_coins &= coins.is_some_and(|coins| share(*fee * scale, coins));
            }
            self.list[at].unit = if named
                .as_deref()
                .is_some_and(|s| values::declared(s).is_none())
            {
                Unit::Row(None)
            } else if named.is_none() && words::odd_unit(&self.list[at].words) {
                Unit::Open(values::COIN_UNITS.map(String::from).to_vec(), None)
            } else if self.at(Field::FeeAsset).is_some() {
                Unit::Row(named)
            } else if let Some(unit) = named {
                Unit::Is(unit)
            } else if symbols {
                Unit::Row(None)
            } else if amount.is_none() {
                Unit::Sides
            } else if money.is_none() {
                Unit::Coins
            } else if rows.is_empty() {
                Unit::Money
            } else {
                let currency = match money.map(|at| &self.list[at].unit) {
                    Some(Unit::Is(unit)) => Some(unit.clone()),
                    _ => table
                        .lines(&self.given)
                        .find_map(|line| self.row_currency(&line)),
                };
                let currency = currency.or(memory.currency.clone());
                let mut options = BTreeSet::new();
                for line in table.lines(&self.given) {
                    let unit = line
                        .number(amount)
                        .and_then(|n| n.unit)
                        .or_else(|| self.row_asset(&line, Field::Amount))
                        .or_else(|| match &self.list[amount?].unit {
                            Unit::Is(code) => Some(code.clone()),
                            _ => None,
                        });
                    if let Some(code) = unit.filter(|code| assets::accepts_crypto_ticker(code)) {
                        options.insert(code);
                    }
                }
                if options.is_empty() || options.contains("BTC") {
                    options.extend(["BTC".into(), "SATS".into()]);
                }
                // A fixed charge may be arbitrarily small relative to the trade.
                // Ratios can suggest a unit, never settle it.
                let likely = match (fee_money, fee_coins) {
                    (true, false) => currency.clone(),
                    (false, true) => amount.and_then(|at| match &self.list[at].unit {
                        Unit::Is(code) => Some(code.clone()),
                        _ => None,
                    }),
                    _ => None,
                };
                options.extend(likely.iter().filter(|code| !values::fiat(code)).cloned());
                Unit::Open(currency.into_iter().chain(options).collect(), likely)
            };
        }
        // 0.01 BTC at 60 000 is 600: a total of 600 leaves a fee of 1.20
        // out, one of 601.20 or 598.80 has it in it.
        let (mut without, mut with) = (0, 0);
        for (fee, coins, price, total) in &rows {
            if let (Some(coins), Some(price), Some(total)) = (coins, price, total) {
                let off = (coins * price - total).abs();
                if *fee < 0.04 {
                    continue;
                }
                without += usize::from(off < fee / 4.);
                with += usize::from((off - fee).abs() < fee / 4.);
            }
        }
        self.total_has_fee = match (without, with) {
            (1.., 0) => Some(false),
            (0, 1..) => Some(true),
            _ => self.given.amount_includes_fee.or_else(|| {
                let total = &self.list[self.at(Field::Total)?].words;
                words::fee_in_total(total)
            }),
        };
        if self.at(Field::Total).is_none() {
            // A total worked out from the price never has it.
            self.total_has_fee = Some(false);
        }
    }

    /// The plan the answer carries: every column, and only what is settled.
    pub fn plan(&self, table: &read::Table) -> Plan {
        let mut plan = self.given.clone();
        plan.sheet = table.sheet;
        plan.header_row = Some(table.header_row);
        plan.columns = self
            .list
            .iter()
            .enumerate()
            .map(|(at, column)| {
                let unit = match &column.unit {
                    Unit::Is(unit) => Some(unit.clone()),
                    _ => None,
                };
                (at, column.field, unit)
            })
            .collect();
        plan
    }
    /// What the book remembers: [`Self::plan`] without the columns that were
    /// empty this time (a fee column that fills up later must be seen), with
    /// the order of dates this file proved.
    #[cfg(test)]
    pub fn settled(&self, table: &read::Table) -> Plan {
        let mut plan = self.plan(table);
        plan.sheet = None;
        plan.header_row = None;
        plan.columns
            .retain(|(at, ..)| self.list[*at].shape.filled > 0);
        plan.date_order = self.order.or(plan.date_order);
        plan
    }
    /// Whether this is still the remembered matching.
    pub fn follows(&self, stored: &Plan) -> bool {
        stored.columns.iter().all(|(at, field, unit)| {
            self.list.get(*at).is_some_and(|c| {
                c.field == *field
                    && match (unit, &c.unit) {
                        (Some(a), Unit::Is(b)) => a == b,
                        _ => true,
                    }
            })
        }) && stored
            .kinds
            .iter()
            .all(|(label, kind)| self.given.kinds.get(label).is_some_and(|k| k.1 == kind.1))
            && stored.statuses.iter().all(|(label, status)| {
                self.given
                    .statuses
                    .get(label)
                    .is_some_and(|s| s.1 == status.1)
            })
    }

    pub fn to_json(&self, table: &read::Table, summary: &rows::Summary, memory: &Memory) -> Json {
        self.list
            .iter()
            .enumerate()
            .map(|(at, column)| {
                let mut fields: Vec<&str> = vec![column.field.as_str()];
                let numeric = column.shape.mostly(column.shape.numbers);
                let more: &[Field] = if numeric {
                    &[
                        Field::Amount,
                        Field::Total,
                        Field::Price,
                        Field::Fee,
                        Field::Received,
                        Field::Sent,
                    ]
                } else if column.shape.mostly(column.shape.dates) {
                    &[Field::Date]
                } else if column.shape.mostly(column.shape.codes) {
                    &[
                        Field::Asset,
                        Field::Currency,
                        Field::FeeAsset,
                        Field::ReceivedAsset,
                        Field::SentAsset,
                    ]
                } else {
                    &[Field::Type, Field::Note, Field::Counterparty, Field::Txid]
                };
                for field in column
                    .fields
                    .iter()
                    .map(|(f, _)| *f)
                    .chain(more.iter().copied())
                    .chain([Field::Ignore])
                {
                    if !fields.contains(&field.as_str()) {
                        fields.push(field.as_str());
                    }
                }
                let unit = match &column.unit {
                    Unit::Is(unit) => Some(unit.clone()),
                    Unit::Open(..) | Unit::None => None,
                    _ => summary.common_unit(column.field),
                };
                let mut choices: Vec<String> = match column.field {
                    f if f.coins() => ["BTC", "SATS", "LBTC"].map(String::from).to_vec(),
                    f if f.money() => currencies(memory),
                    Field::Fee => ["BTC", "SATS", "LBTC"]
                        .map(String::from)
                        .into_iter()
                        .chain(currencies(memory))
                        .collect(),
                    _ => vec![],
                };
                if matches!(&column.unit, Unit::Open(open, _) if open.len() == values::COIN_UNITS.len()) {
                    choices.retain(|c| !values::bitcoin(c));
                    choices.splice(0..0, values::COIN_UNITS.map(String::from));
                }
                if let Some(unit) = &unit {
                    choices.retain(|c| c != unit);
                    choices.insert(0, unit.clone());
                }
                let mut out = json!({
                    "index": at,
                    "header": table.headers[at],
                    "field": column.field.as_str(),
                    "from": column.from,
                    "fields": fields,
                    "units": choices,
                });
                if self.choices.values().any(|indices| indices.contains(&at)) {
                    out["candidate"] = json!(true);
                }
                if let Some(unit) = unit {
                    out["unit"] = json!(unit);
                }
                out
            })
            .collect()
    }
}

/// The fiat currencies a figure can be in, the book's and the common first.
pub(super) fn currencies(memory: &Memory) -> Vec<String> {
    let mut list: Vec<String> = memory.currency.iter().cloned().collect();
    for code in ["EUR", "USD", "CHF", "GBP"]
        .iter()
        .chain(tax_platform::FIAT)
    {
        if !list.iter().any(|c| c == code) {
            list.push((*code).to_owned());
        }
    }
    list
}
