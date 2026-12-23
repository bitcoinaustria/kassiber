//! What one future Bitcoin sale would realize and cost in tax, from each
//! wallet that holds enough. Every figure is the filing engine's own run over
//! the finalized rows plus hypothetical sales. Nothing is stored, and the
//! sale starts after the last booked row, so no booked result can change.
//!
//! A book can have hundreds of wallets and years of history, so the engine
//! runs once per different outcome, not once per wallet: under a shared pool
//! wallets that sell the same mix of holdings realize the same amounts, and
//! per-wallet pools do not touch each other, so one run sells from them all.
//! [`Prepared`] keeps the loaded book for the next question.
use super::*;
use crate::JournalState;
use kassiber_custody::ledger_request::timestamp_fields;
use kassiber_rates::time;
use kassiber_reports::{
    tax_estimate::{austrian_indicative_tax, planned_amounts, Realized},
    tax_years::Cut,
};
use kassiber_store::assets::is_bitcoin;
use kassiber_tax_core::{
    ledger::request::{self, DecimalText, Direction, Regime, Row},
    model::PoolScope,
};
use std::sync::OnceLock;

/// `at` for the first day of the book's next tax year.
const NEXT_YEAR: &str = "next_tax_year";
/// No projected row's id starts like this: theirs start with `custody-tax:`.
fn id(wallet: usize, leg: usize) -> String {
    format!("planned-sale:{wallet}:{leg}")
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    sell: Sell,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Sell {
    /// Whole coins as plain decimal text, exact to one msat; when absent, all
    /// that sells tax-free, or everything where the rules know no such part.
    #[serde(default)]
    amount: Option<String>,
    /// One BTC in the book's currency; the book's latest rate when absent.
    #[serde(default)]
    price: Option<String>,
    /// A day (noon UTC), an instant, or [`NEXT_YEAR`]; now when absent.
    #[serde(default)]
    at: Option<String>,
    /// Only this wallet; every wallet that holds Bitcoin when absent.
    #[serde(default)]
    wallet: Option<String>,
}

impl Sell {
    pub(super) fn parse(object: &Value) -> std::result::Result<Self, AppError> {
        serde_json::from_value::<Document>(object.clone())
            .map(|document| document.sell)
            .map_err(|_| {
                AppError::new(
                    "validation",
                    "Expected a planned sale with an optional amount, price, day and wallet.",
                )
                .with_hint(
                    r#"For example {"sell":{"amount":"0.1","price":"90000","at":"2027-01-15"}}."#,
                )
            })
    }

    fn msat(&self) -> Result<Option<u64>> {
        let refuse = || invalid("Give a positive amount in BTC with at most eleven decimals.");
        let Some(text) = self.amount.as_deref().map(str::trim) else {
            return Ok(None);
        };
        let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
        let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
        if whole.is_empty() || !digits(whole) || !digits(fraction) || fraction.len() > 11 {
            return Err(refuse());
        }
        format!("{whole}{fraction:0<11}")
            .parse::<u64>()
            .ok()
            .filter(|msat| (1..=2_100_000_000_000_000_000).contains(msat))
            .map(Some)
            .ok_or_else(refuse)
    }

    /// The sale's instant, as the ledger reads a stored one.
    fn at(&self, now: &str, year_start: &str, cut: Cut<'_>, book: &Prepared) -> Result<Value> {
        let (last, last_text) = (book.last.as_str(), book.last_text.as_str());
        let raw = match self.at.as_deref().map(str::trim) {
            None => now.max(last).to_owned(),
            // A tax year is named for the calendar year of its first day.
            Some(NEXT_YEAR) => {
                let year = cut
                    .year(now)?
                    .ok_or_else(|| invalid("Expected a day such as 2027-01-15."))?;
                format!("{}-{year_start}T12:00:00Z", year + 1)
            }
            Some(day) if day.len() == 10 => format!("{day}T12:00:00Z"),
            Some(instant) => instant.to_owned(),
        };
        let us = time::parse(&raw).ok_or_else(|| invalid("Expected a day such as 2027-01-15."))?;
        // The engine orders rows by their stored text, so the sale is written
        // in UTC and must follow the last row by its text as well.
        let raw = time::format(us).ok_or_else(|| invalid("Expected a day such as 2027-01-15."))?;
        if time::parse(last).is_some_and(|last| us < last) || raw.as_str() < last_text {
            return Err(invalid(format!(
                "Choose a day after the last booked transaction ({}).",
                &last[..last.len().min(10)]
            )));
        }
        let fields = timestamp_fields(&json!(raw));
        if fields["us"].is_null() || fields["year"].as_i64().is_none_or(|year| year > 2100) {
            return Err(invalid("Expected a day such as 2027-01-15."));
        }
        Ok(fields)
    }

    fn price(&self, latest: Option<&Decimal>) -> Result<(Decimal, &'static str)> {
        let given = self.price.as_deref().unwrap_or_default();
        let args = kassiber_envelope::dict([("assumed_btc_price", kassiber_envelope::s(given))]);
        if let Some(price) = kassiber_reports::exit_tax::assumed_price(&args)? {
            return Ok((price, "assumed"));
        }
        latest
            .map(|price| (price.clone(), "latest_booked"))
            .ok_or_else(|| invalid("Give a price for one BTC. The book has none yet."))
    }
}

/// The holdings a sale can draw on. Coins pledged for a loan keep their basis
/// in the wallet but cannot be sold from it.
struct Held {
    wallet: String,
    label: Option<String>,
    asset: String,
    /// What can be sold.
    msat: u64,
    /// What the wallet holds for tax, pledged coins included.
    booked: u64,
}

fn holdings(state: &JournalState<'_>, request: &LedgerRequest) -> Result<Vec<Held>> {
    let labels: BTreeMap<_, _> = request
        .wallets
        .iter()
        .map(|wallet| (wallet.id.as_str(), wallet.label.as_ref()))
        .collect();
    let mut observed = BTreeMap::new();
    for difference in array(&state.quantity_differences) {
        let key = (
            difference["wallet_id"].as_str(),
            difference["asset"].as_str(),
        );
        observed.insert(key, difference["canonical_msat"].as_u64().unwrap_or(0));
    }
    let mut found = Vec::new();
    for (key, holding) in &state.wallet_holdings.pairs {
        let (wallet, asset) = (key[0].as_str(), key[3].as_str());
        let booked = crate::render::msat(&holding.quantity.0)?
            .as_u64()
            .unwrap_or(0);
        let msat = booked.min(*observed.get(&(wallet, asset)).unwrap_or(&u64::MAX));
        let (Some(wallet), Some(asset)) = (wallet, asset) else {
            continue;
        };
        if is_bitcoin(asset) && msat > 0 {
            found.push(Held {
                wallet: wallet.to_owned(),
                label: labels.get(wallet).copied().flatten().cloned(),
                asset: asset.to_owned(),
                msat,
                booked,
            });
        }
    }
    Ok(found)
}

/// The processed book a plan was made for. Any new processing changes it.
#[derive(Clone, PartialEq)]
pub(super) struct Key {
    pub profile: String,
    pub input_version: Value,
    pub processed_at: String,
}

/// A booked result that an Austrian tax year counts.
struct Booked {
    category: String,
    at: String,
    income: bool,
    gain: Decimal,
}

/// A realized entry's row, basis and gain.
type Booking = (String, Decimal, Decimal);

fn bookings(ledger: &LedgerResponse, wanted: impl Fn(&str) -> bool) -> Vec<Booking> {
    ledger
        .entries
        .iter()
        .filter_map(|entry| match entry {
            EntryOut::Realized(d) if wanted(&d.row) => {
                Some((d.row.clone(), d.cost_basis.0.clone(), d.gain_loss.0.clone()))
            }
            _ => None,
        })
        .collect()
}

/// What planning needs of a processed book. The caller may keep it for the
/// next question about the same book; it holds the book's transactions, so
/// it must go when the book closes or locks.
pub struct Prepared {
    pub(super) key: Key,
    pub(super) snapshot: String,
    request: LedgerRequest,
    /// The latest row's time, and the greatest one as text, by which the
    /// engine orders. They differ only between rows with different offsets.
    last: String,
    last_text: String,
    booked: Vec<Booked>,
    /// Every booked result, which a planned sale must leave as it is.
    results: Vec<Booking>,
    held: Vec<Held>,
    price: Option<Decimal>,
    /// Austria: each holding's Alt and Neu, by index; the first plan finds
    /// them. A holding the rules cannot sell is absent.
    regimes: OnceLock<BTreeMap<usize, (u64, u64)>>,
}

impl Prepared {
    pub(super) fn new(
        key: Key,
        snapshot: String,
        request: LedgerRequest,
        baseline: &LedgerResponse,
        state: &JournalState<'_>,
    ) -> Result<Self> {
        let last = request
            .rows
            .iter()
            .max_by_key(|row| time::parse(row.ts.raw()))
            .map(|row| row.ts.raw().to_owned())
            .unwrap_or_default();
        let last_text = request
            .rows
            .iter()
            .map(|row| row.ts.raw())
            .max()
            .unwrap_or_default()
            .to_owned();
        let taxed: BTreeMap<&str, &Row> = request
            .rows
            .iter()
            .filter(|row| !row.taxability_off)
            .map(|row| (row.id.as_str(), row))
            .collect();
        let booked = baseline
            .entries
            .iter()
            .filter_map(|entry| match entry {
                EntryOut::Realized(d)
                    if matches!(d.entry_type, EntryType::Income | EntryType::Disposal) =>
                {
                    Some(Booked {
                        category: d.at_category.clone()?,
                        at: taxed.get(d.row.as_str())?.ts.raw().to_owned(),
                        income: d.entry_type == EntryType::Income,
                        gain: d.gain_loss.0.clone(),
                    })
                }
                _ => None,
            })
            .collect();
        // Bitcoin's own price first, then Liquid Bitcoin's under any of its names.
        let mut names: Vec<&String> = state.latest_rates.as_object().map_or(vec![], |rates| {
            rates.keys().filter(|name| is_bitcoin(name)).collect()
        });
        names.sort_by_key(|name| (name.as_str() != "BTC", name.as_str() != "LBTC"));
        let price = names
            .into_iter()
            .filter_map(|asset| state.latest_rates[asset]["$decimal"].as_str())
            .filter_map(|text| text.parse::<Decimal>().ok())
            .find(Decimal::is_positive);
        Ok(Self {
            key,
            snapshot,
            last,
            last_text,
            booked,
            results: bookings(baseline, |_| true),
            held: holdings(state, &request)?,
            price,
            request,
            regimes: OnceLock::new(),
        })
    }
}

/// What the engine realized for a planned sale.
#[derive(Clone)]
struct Sold {
    alt: u64,
    neu: u64,
    proceeds: Decimal,
    basis: Decimal,
    gain: Decimal,
    /// Each part's category and gain, for the tax estimate.
    taxed: Vec<(String, Decimal)>,
    parts: Vec<Value>,
}

impl Sold {
    fn and(mut self, other: Sold) -> Result<Sold> {
        self.alt += other.alt;
        self.neu += other.neu;
        self.proceeds = self.proceeds.add(&other.proceeds, &Context::RP2)?;
        self.basis = self.basis.add(&other.basis, &Context::RP2)?;
        self.gain = self.gain.add(&other.gain, &Context::RP2)?;
        self.taxed.extend(other.taxed);
        self.parts.extend(other.parts);
        // Altbestand first, however the sale was put together.
        self.parts.sort_by_cached_key(|part| {
            let text = |key: &str| part[key].as_str().map(str::to_owned);
            (text("category"), text("holding"))
        });
        Ok(self)
    }
}

/// One way to sell from one wallet: whose designation it needs, the Alt and
/// Neu it takes, and in how many transactions.
struct Way {
    wallet: usize,
    election: Option<Regime>,
    alt: u64,
    neu: u64,
    sales: usize,
}

/// One transaction of a sale spread over the book's wallets.
#[derive(Clone, PartialEq)]
struct Leg {
    wallet: usize,
    regime: Option<Regime>,
    msat: u64,
}

struct Planner<'a> {
    book: &'a Prepared,
    /// The holdings asked about, by index.
    wallets: Vec<usize>,
    sample: Row,
    msat: u64,
}

impl Planner<'_> {
    fn row(&self, wallet: usize, leg: usize, msat: u64, election: Option<Regime>) -> Row {
        let held = &self.book.held[wallet];
        Row {
            id: id(wallet, leg),
            anchor: id(wallet, leg),
            wallet_id: held.wallet.clone(),
            asset: held.asset.clone(),
            amount_msat: msat,
            regime_override: election,
            ..self.sample.clone()
        }
    }

    /// The transactions of `way`.
    fn rows(&self, way: &Way) -> Vec<Row> {
        if way.sales == 1 {
            return vec![self.row(way.wallet, 0, self.msat, way.election)];
        }
        // A transaction has one designation, so a sale that needs both
        // holdings is two: all of the Altbestand, then the rest.
        vec![
            self.row(way.wallet, 0, way.alt, Some(Regime::Alt)),
            self.row(way.wallet, 1, way.neu, Some(Regime::Neu)),
        ]
    }

    /// The engine over the book and `rows`: what each sold, by row. A sale
    /// these rules cannot book is left out.
    fn run(&self, rows: Vec<Row>) -> Result<BTreeMap<String, Sold>> {
        let mut request = self.book.request.clone();
        let planned: BTreeSet<String> = rows.iter().map(|row| row.id.clone()).collect();
        request.rows.extend(rows);
        let ledger = kassiber_tax_core::sequential(|| kassiber_tax_core::ledger_typed(&request))
            .map_err(crate::boundary::staged_error)?;
        // Share matching can hand the planned sale a purchase that an earlier
        // sale had; its figures alone would hide that change.
        if ledger.quarantines.iter().any(|q| !planned.contains(&q.row))
            || bookings(&ledger, |row| !planned.contains(row)) != self.book.results
        {
            return Err(AppError::new(
                "booked_result_changes",
                "A sale at this time would change an earlier booked result. Choose a later day.",
            )
            .into());
        }
        let mut sold = BTreeMap::<String, Sold>::new();
        for entry in &ledger.entries {
            let EntryOut::Realized(d) = entry else {
                continue;
            };
            if d.entry_type != EntryType::Disposal || !planned.contains(&d.row) {
                continue;
            }
            let msat = crate::render::msat(&d.quantity.0.copy_abs())?;
            let units = msat.as_u64().unwrap_or(0);
            let category = d.at_category.as_deref();
            let regime = |prefix| {
                if category.is_some_and(|category| category.starts_with(prefix)) {
                    units
                } else {
                    0
                }
            };
            let part = Sold {
                alt: regime("alt_"),
                neu: regime("neu_"),
                proceeds: d.proceeds.0.clone(),
                basis: d.cost_basis.0.clone(),
                gain: d.gain_loss.0.clone(),
                taxed: category
                    .map(|category| (category.to_owned(), d.gain_loss.0.clone()))
                    .into_iter()
                    .collect(),
                parts: vec![json!({
                    "category": category,
                    // Austria's categories already say what the holding period means.
                    "holding": category.is_none().then_some(d.capital_gains_type),
                    "msat": msat,
                    "proceeds": amount(&d.proceeds.0)?, "basis": amount(&d.cost_basis.0)?,
                    "gain": amount(&d.gain_loss.0)?,
                })],
            };
            let part = match sold.remove(&d.row) {
                Some(before) => before.and(part)?,
                None => part,
            };
            sold.insert(d.row.clone(), part);
        }
        for held in &ledger.quarantines {
            sold.remove(&held.row);
        }
        Ok(sold)
    }

    /// Runs each of `sales` on its own copy of the book, a few at a time.
    fn run_each(&self, sales: Vec<Vec<Row>>) -> Result<Vec<Option<Sold>>> {
        let workers = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .min(8);
        let mut found = Vec::new();
        let mut waiting = sales.into_iter();
        loop {
            let chunk: Vec<_> = waiting.by_ref().take(workers).collect();
            if chunk.is_empty() {
                return Ok(found);
            }
            let results = std::thread::scope(|scope| {
                let running: Vec<_> = chunk
                    .into_iter()
                    .map(|rows| scope.spawn(move || self.whole(rows)))
                    .collect();
                running
                    .into_iter()
                    .map(|worker| {
                        worker
                            .join()
                            .unwrap_or_else(|_| Err(invalid("The planned sale failed.")))
                    })
                    .collect::<Vec<_>>()
            });
            for result in results {
                found.push(result?);
            }
        }
    }

    /// One sale of one or more transactions, all booked or `None`.
    fn whole(&self, rows: Vec<Row>) -> Result<Option<Sold>> {
        let legs = rows.len();
        let sold = self.run(rows)?;
        if sold.len() != legs {
            return Ok(None);
        }
        let mut legs = sold.into_values();
        let first = legs.next();
        legs.try_fold(first, |sum, leg| {
            sum.map(|sum: Sold| sum.and(leg)).transpose()
        })
    }

    /// Fills the amount from `parts` (wallet, regime, msat) in their order,
    /// and never takes more from a wallet than it can sell.
    fn fill(&self, parts: impl IntoIterator<Item = Leg>) -> Option<Vec<Leg>> {
        let mut missing = self.msat;
        let mut left = BTreeMap::new();
        let mut legs = Vec::new();
        for part in parts {
            let left = left
                .entry(part.wallet)
                .or_insert(self.book.held[part.wallet].msat);
            let msat = part.msat.min(missing).min(*left);
            if msat > 0 {
                missing -= msat;
                *left -= msat;
                legs.push(Leg { msat, ..part });
            }
        }
        (missing == 0).then_some(legs)
    }

    /// Ways to raise the amount from all wallets together, one of which costs
    /// the least. Alt is free and every Neu unit of an asset costs the same, so
    /// only the order matters: a Neu that sells at a loss before Alt, one that
    /// sells at a gain after it. The largest holdings go first, for few sales.
    fn combinations(&self) -> Result<Vec<Vec<Leg>>> {
        let regimes = self.regimes()?;
        let held = &self.book.held;
        let part = |regime, wallet: usize| {
            let (alt, neu) = regimes.get(&wallet).copied().unwrap_or_default();
            let msat = if regime == Regime::Alt { alt } else { neu };
            Leg {
                wallet,
                regime: Some(regime),
                msat: msat.min(held[wallet].msat),
            }
        };
        let assets: BTreeSet<&str> = held.iter().map(|held| held.asset.as_str()).collect();
        let mut found: Vec<Vec<Leg>> = Vec::new();
        for first in &assets {
            // Whose Neu: `first`'s, or the other assets'.
            let (own, other) = (Some(true), Some(false));
            for order in [[None, own, other], [own, other, None], [own, None, other]] {
                let mut legs: Vec<Leg> = Vec::new();
                for neu in order {
                    let regime = neu.map_or(Regime::Alt, |_| Regime::Neu);
                    let used: BTreeSet<usize> = legs
                        .iter()
                        .filter(|leg| leg.msat > 0)
                        .map(|leg| leg.wallet)
                        .collect();
                    let mut parts: Vec<Leg> = self
                        .wallets
                        .iter()
                        .filter(|&&wallet| {
                            neu.is_none_or(|own| own == (held[wallet].asset == **first))
                        })
                        .map(|&wallet| part(regime, wallet))
                        .collect();
                    parts.sort_by_key(|leg| {
                        (!used.contains(&leg.wallet), std::cmp::Reverse(leg.msat))
                    });
                    legs.extend(parts);
                }
                if let Some(legs) = self.fill(legs) {
                    if !found.contains(&legs) {
                        found.push(legs);
                    }
                }
            }
        }
        Ok(found)
    }

    /// The largest wallets first, where no rule makes one cheaper.
    fn largest(&self) -> Option<Vec<Leg>> {
        let mut wallets = self.wallets.clone();
        wallets.sort_by_key(|&wallet| std::cmp::Reverse(self.book.held[wallet].msat));
        self.fill(wallets.into_iter().map(|wallet| Leg {
            wallet,
            regime: None,
            msat: self.book.held[wallet].msat,
        }))
    }

    fn sell(&self, legs: &[Leg]) -> Vec<Row> {
        legs.iter()
            .enumerate()
            .map(|(at, leg)| self.row(leg.wallet, at, leg.msat, leg.regime))
            .collect()
    }

    fn enough(&self) -> impl Iterator<Item = usize> + '_ {
        let held = &self.book.held;
        let wallets = self.wallets.iter().copied();
        wallets.filter(|&wallet| held[wallet].msat >= self.msat)
    }

    /// What each wallet holds of Alt and Neu: selling everything everywhere
    /// shows it, whatever the day, the price or the amount asked about. Coins
    /// pledged for a loan count, because a pledge designates neither: the
    /// coins left can be sold as either, up to what the wallet holds of it.
    fn regimes(&self) -> Result<&BTreeMap<usize, (u64, u64)>> {
        if let Some(known) = self.book.regimes.get() {
            return Ok(known);
        }
        let held = &self.book.held;
        let everything = (0..held.len())
            .map(|wallet| self.row(wallet, 0, held[wallet].booked, None))
            .collect();
        let mut sold = self.run(everything)?;
        let found = (0..held.len())
            .filter_map(|wallet| {
                let sold = sold.remove(&id(wallet, 0))?;
                Some((wallet, (sold.alt, sold.neu)))
            })
            .collect();
        Ok(self.book.regimes.get_or_init(|| found))
    }

    /// Austria: one shared average, and each wallet's own Alt and Neu. The
    /// result depends only on how much of each a sale takes.
    fn austrian(&self, tax_free_first: bool) -> Result<Vec<(Way, Sold)>> {
        let regimes = self.regimes()?;
        let mut ways = Vec::new();
        for wallet in self.enough() {
            let Some(&(held_alt, held_neu)) = regimes.get(&wallet) else {
                continue;
            };
            let way = |election, alt, sales| Way {
                wallet,
                election,
                alt,
                neu: self.msat - alt,
                sales,
            };
            let most_alt = self.msat.min(held_alt);
            let book = way(
                None,
                if tax_free_first {
                    most_alt
                } else {
                    self.msat - self.msat.min(held_neu)
                },
                1,
            );
            let other = if book.neu > 0 && most_alt == self.msat {
                Some(way(Some(Regime::Alt), most_alt, 1))
            } else if book.neu > 0 && most_alt > book.alt {
                Some(way(Some(Regime::Alt), most_alt, 2))
            } else if book.neu == 0 && held_neu >= self.msat {
                Some(way(Some(Regime::Neu), 0, 1))
            } else {
                None
            };
            ways.push(book);
            ways.extend(other);
        }
        let mix = |way: &Way| (self.book.held[way.wallet].asset.clone(), way.alt, way.neu);
        let mut sales = BTreeMap::new();
        for way in &ways {
            sales.entry(mix(way)).or_insert_with(|| self.rows(way));
        }
        let (mixes, rows): (Vec<_>, Vec<_>) = sales.into_iter().unzip();
        let mut sold = BTreeMap::new();
        for (mix, result) in mixes.into_iter().zip(self.run_each(rows)?) {
            let result = result.ok_or_else(|| invalid("The planned sale was not booked."))?;
            if (result.alt, result.neu) != (mix.1, mix.2) {
                return Err(invalid(
                    "The planned sale took other holdings than expected.",
                ));
            }
            sold.insert(mix, result);
        }
        Ok(ways
            .into_iter()
            .map(|way| {
                let result = sold[&mix(&way)].clone();
                (way, result)
            })
            .collect())
    }

    /// Everywhere else: `shared` lots serve every wallet alike, so one sale per
    /// asset answers for all; otherwise each wallet sells its own lots, and one
    /// run sells from all of them.
    fn plain(&self, shared: bool) -> Result<Vec<(Way, Sold)>> {
        let way = |wallet| Way {
            wallet,
            election: None,
            alt: 0,
            neu: 0,
            sales: 1,
        };
        if !shared {
            let rows = self
                .enough()
                .map(|wallet| self.row(wallet, 0, self.msat, None))
                .collect();
            let mut sold = self.run(rows)?;
            return Ok(self
                .enough()
                .filter_map(|wallet| Some((way(wallet), sold.remove(&id(wallet, 0))?)))
                .collect());
        }
        let mut answers = BTreeMap::<&str, Option<Sold>>::new();
        let mut found = Vec::new();
        for wallet in self.enough() {
            let asset = self.book.held[wallet].asset.as_str();
            if !matches!(answers.get(asset), Some(Some(_))) {
                let row = self.row(wallet, 0, self.msat, None);
                answers.insert(asset, self.whole(vec![row])?);
            }
            if let Some(Some(sold)) = answers.get(asset) {
                found.push((way(wallet), sold.clone()));
            }
        }
        Ok(found)
    }
}

/// The year's indicative tax in cents and its statement, or `None` where part
/// of it is taxed at a rate Kassiber does not know.
fn estimate(year: i64, amounts: &[(i64, kassiber_pyjson::BigInt)]) -> Option<(i64, Py)> {
    let estimate = austrian_indicative_tax(year, amounts, &[]);
    let known = matches!(get(&estimate, "progressive_rate_amounts_eur_cents"),
        Some(Py::Dict(rows)) if rows.is_empty());
    let cents = codec::to_json(get(&estimate, "estimated_tax_eur_cents")?).as_i64()?;
    known.then_some((cents, estimate))
}

pub(super) fn options(
    sell: &Sell,
    now: &str,
    settings: &Value,
    cut: Cut<'_>,
    book: &Prepared,
) -> Result<Value> {
    let asked = sell.msat()?;
    let currency = settings["fiat_currency"].as_str().unwrap_or_default();
    let year_start = settings["tax_year_start"].as_str().unwrap_or("01-01");
    let ts = sell.at(now, year_start, cut, book)?;
    let (price, source) = sell.price(book.price.as_ref())?;
    let raw = ts["raw"].as_str().unwrap_or_default().to_owned();
    let year = cut
        .year(&raw)?
        .ok_or_else(|| invalid("Expected a day such as 2027-01-15."))?;
    let wallets: Vec<usize> = (0..book.held.len())
        .filter(|&wallet| {
            let only = sell.wallet.as_ref();
            only.is_none_or(|only| only == &book.held[wallet].wallet)
        })
        .collect();
    if sell.wallet.is_some() && wallets.is_empty() {
        return Err(invalid("This wallet holds no Bitcoin."));
    }
    let mut sample: Row = serde_json::from_value(json!({
        "id": "", "anchor": "", "asset": "BTC", "wallet_id": "",
        "direction": Direction::Outbound, "ts": ts, "cutoff_instant": {"us": ts["us"]},
        "amount_msat": 1, "fee_msat": 0, "rate": null, "value": null,
        "coarse": false, "kind": "sell", "text": null, "regime_override": null,
        "category_override": null, "taxability_off": false, "privacy_hop": false,
        "hold": null, "chain_order": null,
    }))
    .map_err(|_| invalid("The planned sale could not be built."))?;
    sample.rate = Some(DecimalText::Finite(price.clone()));
    let mut planner = Planner {
        book,
        wallets,
        sample,
        msat: 1,
    };
    let policy = &book.request.policy;
    let austria = match &policy.country {
        request::Country::At { disposal_order } => Some(matches!(
            disposal_order,
            Some(request::DisposalOrder::TaxFreeFirst)
        )),
        _ => None,
    };
    // Alt and Neu each at one average is the Austrian default. Under another
    // method the book's own lots decide, and no designation is proposed.
    let average = austria.filter(|_| policy.method == Some(request::Method::MovingAverageAt));
    let everything: u64 = planner.wallets.iter().map(|&w| book.held[w].msat).sum();
    let free: u64 = match average {
        Some(_) => {
            let regimes = planner.regimes()?;
            let alt = |wallet: &usize| {
                let alt = regimes.get(wallet).map_or(0, |(alt, _)| *alt);
                alt.min(book.held[*wallet].msat)
            };
            planner.wallets.iter().map(alt).sum()
        }
        None => 0,
    };
    let msat = asked.unwrap_or(if free > 0 { free } else { everything });
    if msat == 0 {
        return Err(AppError::new("nothing_to_sell", "This book holds no Bitcoin to sell.").into());
    }
    planner.msat = msat;
    let planner = planner;
    let found = match average {
        Some(tax_free_first) => planner.austrian(tax_free_first)?,
        // The United States' pools separate at the start of 2025.
        None => planner.plain(match policy.pool_scope {
            PoolScope::Global => true,
            PoolScope::Wallet => false,
            PoolScope::GlobalThenWallet => year < 2025,
        })?,
    };
    // Austria's Kennzahlen and rate need its euro figures.
    let mut amounts = Vec::new();
    let mut before = None;
    if austria.is_some() && currency.eq_ignore_ascii_case("EUR") {
        let mut realized = Vec::new();
        for row in &book.booked {
            if cut.year(&row.at)? == Some(year) {
                realized.push(Realized {
                    category: &row.category,
                    occurred_at: &row.at,
                    income: row.income,
                    gain: &row.gain,
                });
            }
        }
        amounts = planned_amounts(realized)?;
        before = estimate(year, &amounts);
    }
    // What a sale adds to its year's estimate in cents, and what it would cost
    // one tax year later. Nothing is booked then: the sale follows the last
    // booked row. Its gain is the same, since no purchase lies in between.
    let tax_of = |sold: &Sold| -> Result<Option<(i64, i64)>> {
        let Some((before, _)) = &before else {
            return Ok(None);
        };
        let own = planned_amounts(sold.taxed.iter().map(|(category, gain)| Realized {
            category,
            occurred_at: &raw,
            income: false,
            gain,
        }))?;
        let later = estimate(year + 1, &own);
        let mut with = amounts.clone();
        with.extend(own);
        Ok(estimate(year, &with)
            .zip(later)
            .map(|((after, _), (later, _))| (after - before, later)))
    };
    let priced = |sold: &Sold, option: &mut Value| -> Result<Option<i64>> {
        for (key, value) in [
            ("proceeds", &sold.proceeds),
            ("basis", &sold.basis),
            ("gain", &sold.gain),
        ] {
            option[key] = json!(amount(value)?);
        }
        let tax = tax_of(sold)?;
        option["tax_eur_cents"] = json!(tax.map(|(tax, _)| tax));
        option["tax_next_year_eur_cents"] = json!(tax.map(|(_, later)| later));
        option["net"] = Value::Null;
        if let Some((tax, _)) = tax {
            let paid = Decimal::from(tax).div(&Decimal::from(100), &Context::RP2)?;
            option["net"] = json!(amount(&sold.proceeds.sub(&paid, &Context::RP2)?)?);
        }
        Ok(tax.map(|(tax, _)| tax))
    };
    // The cheapest way to raise the amount from every wallet together.
    let candidates = match average {
        Some(_) => planner.combinations()?,
        None => planner.largest().into_iter().collect(),
    };
    let sales = candidates.iter().map(|legs| planner.sell(legs)).collect();
    let mut spread = Vec::with_capacity(candidates.len());
    for (legs, sold) in candidates.iter().zip(planner.run_each(sales)?) {
        let Some(sold) = sold else { continue };
        let mut plan = json!({ "legs": legs.iter().map(|leg| {
            let held = &book.held[leg.wallet];
            json!({"wallet_id": held.wallet, "wallet": held.label, "asset": held.asset,
                "regime": leg.regime, "msat": leg.msat})
        }).collect::<Vec<_>>() });
        let tax = priced(&sold, &mut plan)?;
        let order = (tax.is_none(), tax, legs.len());
        spread.push((order, plan));
    }
    let best = spread.into_iter().min_by_key(|(order, _)| *order);
    let mut listed = Vec::with_capacity(found.len());
    for (way, sold) in &found {
        let held = &book.held[way.wallet];
        let mut option = json!({
            "wallet_id": held.wallet, "wallet": held.label, "asset": held.asset,
            "election": way.election, "sales": way.sales,
            "parts": sold.parts,
        });
        let tax = priced(sold, &mut option)?;
        // Cheapest first, and the book's own rules before a designation that
        // changes nothing; where no tax is known, the smallest gain first.
        // Equal ways start with the largest wallet.
        let order = (
            tax.is_none(),
            tax,
            way.election.is_some(),
            sold.gain.clone(),
            std::cmp::Reverse(held.msat),
        );
        listed.push((order, option));
    }
    listed.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(json!({
        "amount_msat": msat, "price": amount(&price)?, "price_source": source,
        "at": raw, "date": cut.date(&raw)?, "year": year, "currency": currency,
        "tax_country": austria.map(|_| "at"),
        "tax_before": before.map(|(_, statement)| codec::to_json(&statement)),
        "stack": {"tax_free_msat": free, "rest_msat": everything - free},
        "best": best.map(|(_, plan)| plan),
        "options": listed.into_iter().map(|(_, option)| option).collect::<Vec<_>>(),
        "holdings": planner.wallets.iter()
            .map(|&wallet| &book.held[wallet])
            .map(|held| json!({
                "wallet_id": held.wallet, "wallet": held.label, "asset": held.asset,
                "available_msat": held.msat
            })).collect::<Vec<_>>(),
    }))
}
