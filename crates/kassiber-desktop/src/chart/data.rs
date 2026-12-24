//! The chart's data pipeline, ported from overview-dashboard/model.ts: period windows, sampling,
//! activity events and their flows, treasury points, marker anchoring, the marker view, brush
//! normalization and marker bucketing.

use std::sync::Arc;

use crate::format::{self, Day};
use crate::model::{self, Snapshot, Tx, TxStatus};

pub const DAY_MS: f64 = 86_400_000.0;
pub const MS_PER_YEAR: f64 = 365.2425 * DAY_MS;
/// The shortest window the range navigator and the zoom allow (the web's brush keeps 7/3 days;
/// a week still reads as a range on a multi-year track and shows daily steps).
pub const BRUSH_MIN_WINDOW_MS: f64 = 7.0 * DAY_MS;
/// `Date.UTC(2009, 0, 3, 18, 15, 5)`.
pub const GENESIS_MS: f64 = 1_230_747_305_000.0;
pub const DEFAULT_INCOMING_MIN: f64 = 0.0025;
pub const DEFAULT_OUTGOING_MIN: f64 = 0.0;
pub const SLIDER_MARKS: [f64; 6] = [0.0, 0.0025, 0.01, 0.1, 0.5, 1.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Period {
    Auto,
    D30,
    /// Year to date: 1 January of the current year until now (`lib/period.ts` maps `ytd` to the
    /// current calendar year). An owner request; the web's chart offers no YTD chip.
    Ytd,
    Y1,
    Y4,
    Y10,
    All,
    Year(i32),
}

impl Period {
    pub const RANGES: [Period; 6] = [
        Period::D30,
        Period::Ytd,
        Period::Y1,
        Period::Y4,
        Period::Y10,
        Period::All,
    ];
    /// A language-independent id for element keys and scripts (`30D`, `1Y`, `All`, …).
    pub fn id(self) -> String {
        match self {
            Period::D30 => "30D".into(),
            Period::Ytd => "YTD".into(),
            Period::Y1 => "1Y".into(),
            Period::Y4 => "4Y".into(),
            Period::Y10 => "10Y".into(),
            Period::All => "All".into(),
            Period::Auto => "Auto".into(),
            Period::Year(y) => y.to_string(),
        }
    }
    fn label_key(self) -> Option<&'static str> {
        Some(match self {
            Period::D30 => "30days",
            Period::Ytd => return None,
            Period::Y1 => "1year",
            Period::Y4 => "4years",
            Period::Y10 => "10years",
            Period::All => "all",
            Period::Auto => "auto",
            Period::Year(_) => return None,
        })
    }
    /// The chip text (`overview:period.short.*`).
    pub fn short(self) -> String {
        match (self, self.label_key()) {
            (_, Some(k)) => crate::i18n::t(&format!("overview:period.short.{k}")),
            (Period::Year(y), None) => y.to_string(),
            (Period::Ytd, None) => crate::i18n::t("chrome:range.ytd"),
            _ => String::new(),
        }
    }
    /// The chip's title and name (`overview:period.*`).
    pub fn long(self) -> String {
        match (self, self.label_key()) {
            (_, Some(k)) => crate::i18n::t(&format!("overview:period.{k}")),
            (Period::Year(y), None) => y.to_string(),
            (Period::Ytd, None) => crate::i18n::t("assistant:visual.period.ytd"),
            _ => String::new(),
        }
    }
    pub fn long_range(self) -> bool {
        matches!(self, Period::All | Period::Y4 | Period::Y10)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AFlow {
    Incoming,
    Outgoing,
    Movement,
    Fee,
}

impl AFlow {
    /// `overview:activityFlow.*`: Received, Spent, Movement, Fee.
    pub fn label(self) -> String {
        crate::i18n::t(match self {
            AFlow::Incoming => "overview:activityFlow.incoming",
            AFlow::Outgoing => "overview:activityFlow.outgoing",
            AFlow::Movement => "overview:activityFlow.movement",
            AFlow::Fee => "overview:activityFlow.fee",
        })
    }
    const ORDER: [AFlow; 4] = [
        AFlow::Incoming,
        AFlow::Movement,
        AFlow::Outgoing,
        AFlow::Fee,
    ];
}

/// `activityFlowForTx`.
pub fn flow_for(tx: &Tx) -> AFlow {
    if tx.tx_type == "Fee" {
        return AFlow::Fee;
    }
    match model::flow(tx) {
        model::Flow::Incoming => AFlow::Incoming,
        model::Flow::Outgoing => AFlow::Outgoing,
        model::Flow::Transfer | model::Flow::Swap => AFlow::Movement,
    }
}

/// One activity row (`TreasuryActivityEvent`).
#[derive(Clone, Debug)]
pub struct Event {
    pub t_ms: f64,
    /// Original position in activity_rows, before filtering or time sorting.
    pub seq: usize,
    pub signed: f64,
    pub fee: f64,
    pub post_balance: Option<f64>,
    pub post_basis: Option<f64>,
    pub price: f64,
    pub value_eur: f64,
    pub flow: AFlow,
    pub volume: f64,
}

/// `parseOverviewTxDate`, in ms.
fn tx_time_ms(tx: &Tx) -> Option<f64> {
    let raw = tx
        .occurred_at
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&tx.date);
    // The backend's placeholder for an unconfirmed or untimed transaction is no time to plot.
    if raw.is_empty() || format::is_unknown_time(raw) {
        return None;
    }
    format::parse_ts(raw).map(|s| s * 1000.0)
}

fn activity_rows(s: &Snapshot) -> &[Tx] {
    if s.activity_txs.is_empty() {
        &s.txs
    } else {
        &s.activity_txs
    }
}

/// `activityTxs`. Leave the tooltip strings in the transaction until building the point.
pub fn events(s: &Snapshot) -> Vec<Event> {
    let src = activity_rows(s);
    let rate = s.rate();
    let mut out: Vec<Event> = src
        .iter()
        .enumerate()
        .filter_map(|(seq, tx)| {
            if tx.excluded {
                return None;
            }
            let t_ms = tx_time_ms(tx)?;
            let signed = tx.amount_sat / 1e8;
            let btc = signed.abs();
            let fee = tx.fee_sat.abs() / 1e8;
            let flow = flow_for(tx);
            let paired = tx
                .pair
                .as_ref()
                .map(|p| {
                    btc.max(p.out_amount_sat.abs() / 1e8)
                        .max(p.in_amount_sat.abs() / 1e8)
                })
                .unwrap_or(btc);
            let volume = match flow {
                AFlow::Fee => btc.max(fee),
                AFlow::Movement => paired,
                _ => btc,
            };
            if volume <= 0.0 && fee <= 0.0 {
                return None;
            }
            let value_eur = tx.eur.unwrap_or(0.0).abs();
            let price = if value_eur > 0.0 && btc > 0.0 {
                value_eur / btc
            } else {
                tx.rate.unwrap_or(rate)
            };
            Some(Event {
                t_ms,
                seq,
                signed,
                fee,
                post_balance: tx.balance_btc,
                post_basis: tx.cost_basis_eur,
                price,
                value_eur,
                flow,
                volume,
            })
        })
        .collect();
    out.sort_by(|a, b| a.t_ms.total_cmp(&b.t_ms).then(a.seq.cmp(&b.seq)));
    out
}

/// A day string's midnight (`parseSeriesDate`).
pub fn day_ms(date: &str) -> f64 {
    Day::parse(date)
        .map(|d| d.epoch_days() as f64 * DAY_MS)
        .unwrap_or_else(|| format::now_secs() * 1000.0)
}

fn day_of_ms(ms: f64) -> Day {
    Day::from_epoch_days((ms / DAY_MS).floor() as i64)
}

fn year_of(ms: f64) -> i32 {
    day_of_ms(ms).y
}

/// `treasuryPeriodStart`: calendar arithmetic in UTC, keeping the time of day.
fn period_start(latest_ms: f64, p: Period) -> Option<f64> {
    let d = day_of_ms(latest_ms);
    let tod = latest_ms - d.epoch_days() as f64 * DAY_MS;
    let shifted = |years: i32| {
        (Day {
            y: d.y - years,
            m: d.m,
            d: d.d,
        }
        .epoch_days() as f64)
            * DAY_MS
            + tod
    };
    match p {
        Period::D30 => Some(latest_ms - 30.0 * DAY_MS),
        // From 1 January of the current calendar year (UTC, like the chart's other windows).
        Period::Ytd => Some(
            Day {
                y: year_of(format::now_secs() * 1000.0),
                m: 1,
                d: 1,
            }
            .epoch_days() as f64
                * DAY_MS,
        ),
        Period::Y1 => Some(shifted(1)),
        Period::Y4 => Some(shifted(4)),
        Period::Y10 => Some(shifted(10)),
        _ => None,
    }
}

/// `isTimeInTreasuryPeriod`.
pub fn in_period(t: f64, latest: f64, p: Period) -> bool {
    match p {
        Period::Auto | Period::All => true,
        Period::Year(y) => year_of(t) == y,
        _ => match period_start(latest, p) {
            Some(start) => t >= start && t <= latest,
            None => true,
        },
    }
}

/// `treasuryHistoryBounds`.
pub fn history_bounds(s: &Snapshot, evs: &[Event]) -> (f64, f64) {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for p in &s.portfolio_series {
        if let Some(d) = Day::parse(&p.date) {
            let t = d.epoch_days() as f64 * DAY_MS;
            lo = lo.min(t);
            hi = hi.max(t);
        }
    }
    for e in evs {
        lo = lo.min(e.t_ms);
        hi = hi.max(e.t_ms);
    }
    if !hi.is_finite() {
        let now = format::now_secs() * 1000.0;
        return (now, now);
    }
    (lo, hi)
}

pub fn history_years(lo: f64, hi: f64) -> f64 {
    ((hi - lo) / MS_PER_YEAR).max(0.0)
}

/// `selectablePeriods`.
pub fn selectable(years: f64) -> Vec<Period> {
    let mut v = vec![Period::D30, Period::Ytd, Period::Y1];
    if years >= 4.0 {
        v.push(Period::Y4);
    }
    if years >= 10.0 {
        v.push(Period::Y10);
    }
    v.push(Period::All);
    v
}

fn auto_candidates(years: f64) -> Vec<Period> {
    let mut v = vec![Period::Y1];
    if years >= 4.0 * 0.8 {
        v.push(Period::Y4);
    }
    if years >= 10.0 * 0.8 {
        v.push(Period::Y10);
    }
    v.push(Period::All);
    v
}

/// `treasuryYears`: years with activity, newest first, with counts.
pub fn years(evs: &[Event]) -> Vec<(i32, usize)> {
    let mut m: std::collections::BTreeMap<i32, usize> = Default::default();
    for e in evs {
        *m.entry(year_of(e.t_ms)).or_default() += 1;
    }
    m.into_iter().rev().collect()
}

/// `resolveAutoTimePeriod`.
pub fn resolve(s: &Snapshot, evs: &[Event], p: Period) -> Period {
    if p != Period::Auto {
        return p;
    }
    if evs.is_empty() {
        return Period::Y1;
    }
    let (lo, latest) = history_bounds(s, evs);
    // Each candidate ends at the newest event or later. Checking the third
    // newest meaningful event is enough, even for a book with years of activity.
    let Some(required) = evs
        .iter()
        .rev()
        .filter(|e| e.volume >= 0.00001)
        .take(3)
        .last()
    else {
        return Period::Y1;
    };
    for cand in auto_candidates(history_years(lo, latest)) {
        let start = period_start(latest, cand).unwrap_or(f64::NEG_INFINITY);
        if required.t_ms < start {
            continue;
        }
        let mut values: Vec<f64> = s
            .portfolio_series
            .iter()
            .filter(|p| in_period(day_ms(&p.date), latest, cand))
            .map(|p| p.balance_btc)
            .collect();
        let first = evs.partition_point(|e| e.t_ms < start);
        values.extend(evs[first..].iter().filter_map(|e| e.post_balance));
        if meaningful_range(&values) {
            return cand;
        }
    }
    Period::All
}

fn meaningful_range(v: &[f64]) -> bool {
    if v.len() < 2 {
        return true;
    }
    let min = v.iter().copied().fold(f64::INFINITY, f64::min);
    let max = v.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let latest = v.last().copied().unwrap_or(max).abs();
    max - min >= 0.001f64.max(latest * 0.01)
}

/// Completeness: `basisIncompleteFromMs` (None = complete, -inf = everywhere).
pub fn basis_from_ms(s: &Snapshot) -> Option<f64> {
    let c = &s.fiat.completeness;
    if c.cost_basis_complete {
        return None;
    }
    Some(
        c.earliest_incomplete_at
            .as_deref()
            .and_then(format::parse_ts)
            .map(|t| t * 1000.0)
            .unwrap_or(f64::NEG_INFINITY),
    )
}

fn incomplete_on_day(from: Option<f64>, date: &str) -> bool {
    match from {
        None => false,
        Some(f) if f == f64::NEG_INFINITY => true,
        Some(f) => match Day::parse(date) {
            Some(d) => d.epoch_days() as f64 * DAY_MS + DAY_MS > f,
            None => true,
        },
    }
}

fn incomplete_at(from: Option<f64>, t: f64) -> bool {
    match from {
        None => false,
        Some(f) => !t.is_finite() || t >= f,
    }
}

/// Event-only details of a point.
#[derive(Clone, Debug)]
pub struct Ev {
    pub flow: AFlow,
    pub size: f64,
    pub activity_btc: f64,
    pub signed: f64,
    pub fee: f64,
    pub fiat: f64,
    /// Index into the daily balance line. Intraday markers use the event itself.
    pub daily_anchor: Option<usize>,
    /// The value the dot stands at: the balance, or on the price line in the Price lens.
    pub marker_bal: f64,
    pub event_price: f64,
    pub tx_type: Option<String>,
    pub account: Option<String>,
    pub counter: Option<String>,
    pub tag: Option<String>,
    pub status: Option<TxStatus>,
    pub id: Option<String>,
    pub tx_id: Option<String>,
    pub count: usize,
    /// Pie slices for a mixed dot, computed once when the window changes.
    pub shares: Vec<(AFlow, f64)>,
    /// Share the underlying events with the series, in navigation order.
    pub members: Vec<Arc<Ev>>,
    pub tooltip_rows: Box<[usize]>,
}

impl Ev {
    /// What the dot's size stands for: the largest amount in it that came in or went out. A
    /// move between own wallets or a swap leaves the holdings as they were, so its dot stays
    /// small however much it moved.
    pub fn weight(&self) -> f64 {
        let own = |e: &Ev| match e.flow {
            AFlow::Movement => 0.0,
            _ => e.size,
        };
        if self.members.is_empty() {
            own(self)
        } else {
            self.members.iter().map(|e| own(e)).fold(0.0, f64::max)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BasisCoverage {
    Complete,
    BookedOnly,
    Incomplete,
}

/// `TreasuryChartPoint`.
#[derive(Clone, Debug)]
pub struct Pt {
    pub date: String,
    pub detail: String,
    pub balance: f64,
    pub value_eur: f64,
    pub cost_basis: f64,
    pub unrealized: f64,
    pub coverage: BasisCoverage,
    pub price: f64,
    pub avg_cost: Option<f64>,
    pub l_bal: Option<f64>,
    pub l_val: Option<f64>,
    pub l_price: Option<f64>,
    pub l_avg: Option<f64>,
    pub brush_bal: f64,
    pub sort_ms: f64,
    pub power_days: f64,
    pub ev: Option<Arc<Ev>>,
}

impl Pt {
    pub fn is_event(&self) -> bool {
        self.ev.is_some()
    }
}

pub fn power_days(ms: f64) -> f64 {
    if !ms.is_finite() {
        return 1.0;
    }
    ((ms - GENESIS_MS) / DAY_MS).max(1.0)
}

/// `samplePortfolioPoints`'s cap for one period and density.
pub fn sample_max(p: Period, detailed: bool) -> usize {
    if detailed {
        if p.long_range() { 720 } else { 420 }
    } else if p == Period::D30 {
        90
    } else {
        180
    }
}

/// `samplePortfolioPoints` over the display points in `r`, as indices: the balance points are
/// thinned toward `max`, retaining endpoints, balance and coverage changes, and all
/// activity points (the 30-day view's line stops).
pub fn sample_indices(display: &[Pt], r: Range, max: usize) -> Vec<usize> {
    if display.is_empty() {
        return vec![];
    }
    let end = r.end.min(display.len() - 1);
    let start = r.start.min(end);
    let nbase = display[start..=end]
        .iter()
        .filter(|p| !p.is_event())
        .count();
    if nbase <= max {
        return (start..=end).collect();
    }
    let step = (nbase - 2).div_ceil((max - 2).max(1));
    let mut out = Vec::with_capacity(max + 8);
    let mut ord = 0usize;
    let mut last_daily = None;
    for (i, p) in display.iter().enumerate().take(end + 1).skip(start) {
        let keep = if p.is_event() {
            true
        } else {
            // Keep the actual day of a balance step or the start of a basis gap,
            // even when a single incomplete day precedes the booked close.
            let daily = (p.balance, p.coverage);
            let changed = last_daily.replace(daily).is_some_and(|prev| prev != daily);
            let k = ord == 0 || ord == nbase - 1 || ord.is_multiple_of(step) || changed;
            ord += 1;
            k
        };
        if keep || i == start || i == end {
            out.push(i);
        }
    }
    out
}

/// Intraday line stops and daily marker anchors share one set of event details.
/// The caller indexes these by display column once, independently of the visible window.
pub fn build(s: &Snapshot, evs: &[Event]) -> Arc<Vec<Pt>> {
    let from = basis_from_ms(s);
    let rate = s.rate();
    // Base points.
    let mut series: Vec<&model::PortfolioPoint> = s.portfolio_series.iter().collect();
    series.sort_by(|a, b| a.date.cmp(&b.date));
    let point = |day: Day, balance: f64, value: f64, basis: f64, price: f64| {
        let date = day.iso();
        let incomplete = incomplete_on_day(from, &date);
        let avg = (!incomplete && balance > 0.0 && basis > 0.0).then(|| basis / balance);
        let sort_ms = day.epoch_days() as f64 * DAY_MS + DAY_MS - 1.0;
        Pt {
            date,
            detail: day.long_ui(),
            balance,
            value_eur: value,
            cost_basis: basis,
            unrealized: value - basis,
            coverage: if incomplete {
                BasisCoverage::Incomplete
            } else {
                BasisCoverage::Complete
            },
            price,
            avg_cost: avg,
            l_bal: Some(balance),
            l_val: Some(value),
            l_price: Some(price),
            l_avg: avg,
            brush_bal: balance,
            sort_ms,
            power_days: power_days(sort_ms),
            ev: None,
        }
    };
    let mut base: Vec<Pt> = series
        .iter()
        .map(|p| {
            let day = Day::parse(&p.date).unwrap_or(Day {
                y: 1970,
                m: 1,
                d: 1,
            });
            let price = match p.price_eur {
                Some(v) if v > 0.0 => v,
                _ if p.balance_btc > 0.0 => p.value_eur / p.balance_btc,
                _ => rate,
            };
            point(day, p.balance_btc, p.value_eur, p.cost_basis_eur, price)
        })
        .collect();
    // The series has a point only on days with a daily rate; a transaction on a day without one
    // would move the line (and the navigator) only on the next rate day, after its dot. Such a
    // day gets a point from the activity's running balance (the same book deltas) after the
    // day's last transaction, priced at that transaction's rate.
    // Events are time ordered. Use the final one in each run, without building
    // an ordered map or formatting a date string for every lookup.
    let known: std::collections::HashSet<Day> =
        base.iter().filter_map(|p| Day::parse(&p.date)).collect();
    let mut filled: Vec<Pt> = Vec::new();
    let epoch = |e: &Event| (e.t_ms / DAY_MS).floor() as i64;
    for group in evs.chunk_by(|a, b| epoch(a) == epoch(b)) {
        // An earlier running balance cannot stand in for the close if a
        // later transaction has no reported balance.
        let e = group.last().unwrap();
        let Some(balance) = e.post_balance.filter(|b| b.is_finite()) else {
            continue;
        };
        let days = epoch(e);
        let day = Day::from_epoch_days(days);
        if known.contains(&day) {
            continue;
        }
        let end = days as f64 * DAY_MS + DAY_MS - 1.0;
        let before = base[..base.partition_point(|p| p.sort_ms < end)].last();
        let price = if e.price > 0.0 {
            e.price
        } else {
            before.map(|p| p.price).unwrap_or(rate)
        };
        let basis = e.post_basis.or(before.map(|p| p.cost_basis)).unwrap_or(0.0);
        filled.push(point(day, balance, balance * price, basis, price));
    }
    base.extend(filled);
    base.sort_by(|a, b| a.sort_ms.total_cmp(&b.sort_ms));

    // Only the latest daily close has an independently known booked quantity.
    // Earlier points and transaction markers retain their own coverage boundary.
    let c = &s.fiat.completeness;
    if c.booked_basis_only
        && c.show_basis()
        && !c.market_rate_missing
        && let Some(last) = base.last_mut()
        && let Some(msat) = c.basis_covered_msat
        && last.coverage == BasisCoverage::Incomplete
        && let Some(value) = match &s.fiat.booked_close {
            Some((date, value)) => (date == &last.date).then_some(*value),
            None => (last.price > 0.).then_some(msat / 1e11 * last.price),
        }
    {
        // The daily quote may differ from the latest quote in the overview.
        let booked_btc = msat / 1e11;
        last.cost_basis = s.fiat.eur_cost_basis;
        last.unrealized = value - last.cost_basis;
        last.coverage = BasisCoverage::BookedOnly;
        last.avg_cost =
            (booked_btc > 0. && last.cost_basis > 0.).then(|| last.cost_basis / booked_btc);
        last.l_avg = last.avg_cost;
    }
    let latest_balance = s.latest_balance_btc();
    let mut by_day = std::collections::HashMap::with_capacity(base.len());
    for (i, p) in base.iter().enumerate() {
        if let Some(day) = Day::parse(&p.date) {
            by_day.insert(day, i);
        }
    }
    let nearest = |t: f64| -> Option<usize> {
        // Last base point at or before t, else the first.
        let idx = base.partition_point(|p| p.sort_ms <= t);
        if idx > 0 {
            Some(idx - 1)
        } else if base.is_empty() {
            None
        } else {
            Some(0)
        }
    };
    let mut event_points = Vec::with_capacity(evs.len() + base.len());
    let rows = activity_rows(s);
    for e in evs {
        let tx = &rows[e.seq];
        let eday = day_of_ms(e.t_ms);
        let anchor = nearest(e.t_ms).map(|i| &base[i]);
        let daily_anchor = by_day
            .get(&eday)
            .copied()
            .or_else(|| {
                let i = base.partition_point(|p| p.sort_ms < e.t_ms);
                (i < base.len()).then_some(i)
            })
            .or_else(|| nearest(e.t_ms));
        let marker_anchor = daily_anchor.map(|i| &base[i]);
        let balance = e
            .post_balance
            .or(anchor.map(|a| a.balance))
            .unwrap_or(latest_balance);
        let basis = e
            .post_basis
            .or(anchor.map(|a| a.cost_basis))
            .unwrap_or(s.fiat.eur_cost_basis);
        let value = if balance > 0.0 {
            balance * e.price
        } else {
            anchor.map(|a| a.value_eur).unwrap_or(s.fiat.eur_balance)
        };
        let incomplete = incomplete_at(from, e.t_ms);
        let avg = (!incomplete && balance > 0.0 && basis > 0.0).then(|| basis / balance);
        // The date prefix feeds the crosshair. The source position disambiguates
        // equal timestamps, without allocating a second copy of the transaction ID.
        let (date, detail) = if let Some(&i) = by_day.get(&eday) {
            (
                format!("{}#{}", base[i].date, e.seq),
                base[i].detail.clone(),
            )
        } else {
            (format!("{}#{}", eday.iso(), e.seq), eday.long_ui())
        };
        event_points.push(Pt {
            date,
            detail,
            balance,
            value_eur: value,
            cost_basis: basis,
            unrealized: value - basis,
            coverage: if incomplete {
                BasisCoverage::Incomplete
            } else {
                BasisCoverage::Complete
            },
            price: e.price,
            avg_cost: avg,
            l_bal: Some(balance),
            l_val: Some(value),
            l_price: None,
            l_avg: avg,
            brush_bal: balance,
            sort_ms: e.t_ms + e.seq as f64 / 1000.0,
            power_days: power_days(e.t_ms),
            ev: Some(Arc::new(Ev {
                flow: e.flow,
                size: e.volume.max(e.fee),
                activity_btc: e.volume,
                signed: e.signed,
                fee: e.fee,
                fiat: e.value_eur,
                daily_anchor,
                marker_bal: marker_anchor.map(|a| a.balance).unwrap_or(balance),
                event_price: e.price,
                tx_type: Some(tx.tx_type.clone()),
                account: Some(tx.account.clone()).filter(|v| !v.is_empty()),
                counter: Some(tx.counter.clone()).filter(|v| !v.is_empty()),
                tag: Some(tx.tag.clone()).filter(|v| !v.is_empty()),
                status: Some(model::tx_status(tx)),
                id: Some(
                    tx.explorer_id
                        .as_ref()
                        .filter(|id| !id.is_empty())
                        .unwrap_or(if tx.external_id.is_empty() {
                            &tx.id
                        } else {
                            &tx.external_id
                        })
                        .clone(),
                ),
                tx_id: Some(tx.id.clone()),
                count: 1,
                shares: vec![],
                members: vec![],
                tooltip_rows: Box::default(),
            })),
        });
    }
    // The activity array is usually the larger allocation.
    let mut points = event_points;
    points.extend(base);
    points.sort_by(|a, b| {
        a.sort_ms
            .total_cmp(&b.sort_ms)
            .then_with(|| match (a.is_event(), b.is_event()) {
                (true, false) => std::cmp::Ordering::Less,
                (false, true) => std::cmp::Ordering::Greater,
                _ => a.date.cmp(&b.date),
            })
    });
    Arc::new(points)
}

// ---- Windows ----------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub start: usize,
    pub end: usize,
}

/// The navigator's mini balance line: the whole history in at most `buckets` equal time
/// slices, each the last balance in it (a step series, like the plot's line).
pub fn mini_series(times: &[f64], values: &[f64], buckets: usize) -> Vec<(f64, f64)> {
    let n = times.len().min(values.len());
    if n == 0 {
        return vec![];
    }
    let (t0, t1) = (times[0], times[n - 1]);
    if n <= buckets || t1 <= t0 {
        return (0..n).map(|i| (times[i], values[i])).collect();
    }
    let width = (t1 - t0) / buckets as f64;
    let mut out: Vec<(f64, f64)> = Vec::with_capacity(buckets + 1);
    let mut cur = usize::MAX;
    for i in 0..n {
        let b = (((times[i] - t0) / width) as usize).min(buckets - 1);
        if b != cur {
            out.push((times[i], values[i]));
            cur = b;
        } else if let Some(last) = out.last_mut() {
            last.1 = values[i];
        }
    }
    if out.last().is_some_and(|l| l.0 < t1) {
        out.push((t1, values[n - 1]));
    }
    out
}

/// Index of the time nearest `t` in a sorted list.
pub fn nearest_time(times: &[f64], t: f64) -> usize {
    let i = times.partition_point(|x| *x < t);
    if i == 0 {
        0
    } else if i >= times.len() {
        times.len().saturating_sub(1)
    } else if (times[i] - t).abs() < (t - times[i - 1]).abs() {
        i
    } else {
        i - 1
    }
}

/// A time window on the history, in ms (the moments of `Pt::sort_ms`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Win {
    pub lo: f64,
    pub hi: f64,
}

impl Win {
    pub fn span(&self) -> f64 {
        self.hi - self.lo
    }
    /// The same window, give or take a millisecond.
    pub fn same(&self, o: &Win) -> bool {
        (self.lo - o.lo).abs() < 1.0 && (self.hi - o.hi).abs() < 1.0
    }
}

/// `w` ordered, at least the minimum window long (the whole history when that is shorter),
/// and moved inside `[first, last]` without changing its length.
pub fn clamp_win(w: Win, first: f64, last: f64) -> Win {
    let total = last - first;
    if total <= 0.0 || total.is_nan() {
        return Win {
            lo: first,
            hi: last.max(first),
        };
    }
    let min = BRUSH_MIN_WINDOW_MS.min(total);
    let (mut lo, mut hi) = (w.lo.min(w.hi), w.lo.max(w.hi));
    if hi - lo < min {
        let mid = (lo + hi) / 2.0;
        (lo, hi) = (mid - min / 2.0, mid + min / 2.0);
    }
    let span = (hi - lo).min(total);
    if lo < first {
        (lo, hi) = (first, first + span);
    }
    if hi > last {
        (lo, hi) = (last - span, last);
    }
    Win { lo, hi }
}

/// The window a range chip puts on the history (`getDataForPeriod`'s window): from the
/// period's start (against the last balance day, as the web filters the series) to the end of
/// the history; a calendar year as itself; `All` the whole history.
pub fn chip_win(display: &[Pt], p: Period) -> Win {
    let (Some(first), Some(last)) = (
        display.first().map(|q| q.sort_ms),
        display.last().map(|q| q.sort_ms),
    ) else {
        return Win { lo: 0.0, hi: 0.0 };
    };
    let latest_day = display
        .iter()
        .rev()
        .find(|q| !q.is_event())
        .map(|q| day_ms(&q.date))
        .unwrap_or(last);
    let w = match p {
        Period::All | Period::Auto => Win {
            lo: first,
            hi: last,
        },
        Period::Year(y) => Win {
            lo: Day { y, m: 1, d: 1 }.epoch_days() as f64 * DAY_MS,
            hi: Day {
                y: y + 1,
                m: 1,
                d: 1,
            }
            .epoch_days() as f64
                * DAY_MS
                - 1.0,
        },
        _ => Win {
            lo: period_start(latest_day, p).unwrap_or(first),
            hi: last,
        },
    };
    clamp_win(
        Win {
            lo: w.lo.max(first),
            hi: w.hi.min(last),
        },
        first,
        last,
    )
}

/// The display points a window shows: the last point before it (its balance carries into the
/// window's left edge, as a step line holds its value) and the points inside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub carry: Option<usize>,
    /// `first..end` are inside the window (empty in a stretch without points).
    pub first: usize,
    pub end: usize,
    /// A point follows the window, so the line runs on past its right edge.
    pub more: bool,
}

pub fn window_span(times: &[f64], w: Win) -> Span {
    let first = times.partition_point(|t| *t < w.lo);
    let end = times.partition_point(|t| *t <= w.hi);
    let carry = (first > 0 && (first == end || times[first] > w.lo)).then(|| first - 1);
    Span {
        carry,
        first,
        end,
        more: end < times.len(),
    }
}

// ---- Marker bucketing -----------------------------------------------------------------------

fn dominant(group: &[&Pt]) -> AFlow {
    let mut totals = [0.0f64; 4];
    for p in group {
        if let Some(e) = &p.ev {
            let i = AFlow::ORDER.iter().position(|f| *f == e.flow).unwrap();
            totals[i] += if e.size > 0.0 { e.size } else { e.activity_btc };
        }
    }
    // Ties keep "movement" (strict >), starting from movement at 0.
    let mut winner = (AFlow::Movement, 0.0);
    for f in [
        AFlow::Incoming,
        AFlow::Outgoing,
        AFlow::Movement,
        AFlow::Fee,
    ] {
        let v = totals[AFlow::ORDER.iter().position(|x| *x == f).unwrap()];
        if v > winner.1 {
            winner = (f, v);
        }
    }
    winner.0
}

fn merged(group: &[&Pt]) -> Pt {
    let anchor = group[0];
    let last = group[group.len() - 1];
    let sum = |f: &dyn Fn(&Ev) -> f64| {
        group
            .iter()
            .map(|p| f(p.ev.as_deref().unwrap()))
            .sum::<f64>()
    };
    let mut out = last.clone();
    out.date = anchor.date.clone();
    out.detail = if anchor.detail == last.detail {
        anchor.detail.clone()
    } else {
        format!("{} – {}", anchor.detail, last.detail)
    };
    out.sort_ms = anchor.sort_ms;
    out.power_days = anchor.power_days;
    let a = anchor.ev.as_ref().unwrap();
    let mixed = group.iter().any(|p| p.ev.as_ref().unwrap().flow != a.flow);
    // Rank only the rows a tooltip can display. Keep the members in navigation order.
    let mut members: Vec<Arc<Ev>> = Vec::with_capacity(group.len());
    let limit = super::tooltip::MAX_ROWS;
    let mut top = Vec::with_capacity(limit.min(group.len()));
    for p in group {
        let ev = p.ev.as_ref().unwrap();
        let rank = top.partition_point(|&i: &usize| !members[i].size.total_cmp(&ev.size).is_lt());
        if rank < limit {
            top.truncate(limit - 1);
            top.insert(rank, members.len());
        }
        members.push(Arc::clone(ev));
    }
    out.ev = Some(Arc::new(Ev {
        flow: dominant(group),
        size: group
            .iter()
            .map(|p| {
                p.ev.as_ref()
                    .map(|e| if e.size > 0.0 { e.size } else { e.activity_btc })
                    .unwrap_or(0.0)
            })
            .fold(0.0, f64::max),
        activity_btc: sum(&|e| e.activity_btc),
        signed: sum(&|e| e.signed),
        fee: sum(&|e| e.fee),
        fiat: sum(&|e| e.fiat),
        daily_anchor: a.daily_anchor,
        marker_bal: a.marker_bal,
        event_price: last.ev.as_ref().unwrap().event_price,
        tx_type: None,
        account: None,
        counter: None,
        tag: None,
        status: None,
        id: None,
        tx_id: None,
        count: group.len(),
        shares: if mixed { flow_shares(group) } else { vec![] },
        members,
        tooltip_rows: top.into_boxed_slice(),
    }));
    out
}

/// `bucketActivityMarkers`: merges markers closer than `len / target` columns.
pub fn bucket(markers: &[(usize, &Pt)], display: &[Pt], target: usize, intraday: bool) -> Vec<Pt> {
    let gap = display.len().div_ceil(target.max(1)).max(1);
    let mut remaining = markers;
    let mut out = Vec::new();
    while let Some(&(col, anchor)) = remaining.first() {
        let n = remaining.iter().take_while(|(i, _)| *i - col < gap).count();
        let mut dot = if n == 1 {
            anchor.clone()
        } else {
            merged(&remaining[..n].iter().map(|(_, p)| *p).collect::<Vec<_>>())
        };
        if intraday {
            // The dot sits on this event's running balance, even in a merged group.
            let ev = dot.ev.as_mut().unwrap();
            if ev.marker_bal != anchor.balance {
                Arc::make_mut(ev).marker_bal = anchor.balance;
            }
        } else {
            dot.date.clone_from(&display[col].date);
        }
        out.push(dot);
        remaining = &remaining[n..];
    }
    out
}

/// `activityFlowShares`: slices of a merged dot in a stable order.
fn flow_shares(members: &[&Pt]) -> Vec<(AFlow, f64)> {
    let mut totals = [0.0f64; 4];
    let mut seen = [false; 4];
    for p in members {
        if let Some(e) = &p.ev {
            let i = AFlow::ORDER.iter().position(|f| *f == e.flow).unwrap();
            totals[i] += (if e.size > 0.0 { e.size } else { e.activity_btc }).max(1e-9);
            seen[i] = true;
        }
    }
    let total: f64 = totals.iter().sum();
    if total <= 0.0 {
        return vec![];
    }
    AFlow::ORDER
        .iter()
        .enumerate()
        .filter(|(i, _)| seen[*i])
        .map(|(i, f)| (*f, totals[i] / total))
        .collect()
}

/// `balanceRangeChange` in integer msat: (delta msat, percent).
pub fn range_change(points: &[Pt]) -> Option<(i128, Option<f64>)> {
    if points.len() < 2 {
        return None;
    }
    let msat = |btc: f64| -> Option<i128> { btc.is_finite().then(|| btc_to_msat(btc)) };
    let mut daily = points.iter().filter(|p| !p.is_event());
    let (a, b) = match (daily.next(), daily.next_back()) {
        (Some(a), Some(b)) => (a, b),
        _ => (&points[0], &points[points.len() - 1]),
    };
    let start = msat(a.balance)?;
    let end = msat(b.balance)?;
    let delta = end - start;
    let pct = (start > 0).then(|| delta as f64 / start as f64 * 100.0);
    Some((delta, pct))
}

/// How the price moved between a range's first and last close, and what changed the value of
/// the holdings over it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PriceChange {
    pub from: f64,
    pub to: f64,
    /// Fiat change from the price, and from coins coming in and going out. The two add up to
    /// the change in balance x price.
    pub value: Option<[f64; 2]>,
}

pub fn price_change(points: &[Pt]) -> Option<PriceChange> {
    let daily: Vec<&Pt> = points
        .iter()
        .filter(|p| !p.is_event() && p.price.is_finite() && p.price > 0.0)
        .collect();
    let (first, last) = (daily.first()?, daily.last()?);
    if daily.len() < 2 {
        return None;
    }
    let mut value = [0.0; 2];
    for w in daily.windows(2) {
        // Coins held through the day gain or lose with it; coins that arrive or leave count at
        // that day's close.
        value[0] += w[0].balance * (w[1].price - w[0].price);
        value[1] += (w[1].balance - w[0].balance) * w[1].price;
    }
    Some(PriceChange {
        from: first.price,
        to: last.price,
        value: value.iter().all(|v| v.is_finite()).then_some(value),
    })
}

/// The close at display point `i`, or the last one before it: a transaction's own point holds
/// the rate it was booked at, not the market's close.
pub fn close_at(display: &[Pt], i: usize) -> Option<f64> {
    let close = |p: &Pt| p.l_price.filter(|v| v.is_finite() && *v > 0.0);
    let i = i.min(display.len().checked_sub(1)?);
    (display[..=i].iter().rev().find_map(close)).or_else(|| display[i..].iter().find_map(close))
}

/// A labelled close: its display index and price.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extreme {
    pub at: usize,
    pub price: f64,
}

/// The highest and lowest close among `points` (display points from index `first` on); none
/// for a flat price.
pub fn price_extremes(points: &[Pt], first: usize) -> Option<[Extreme; 2]> {
    let mut out: Option<[Extreme; 2]> = None;
    for (i, p) in points.iter().enumerate() {
        let Some(price) = p.l_price.filter(|v| v.is_finite() && *v > 0.0) else {
            continue;
        };
        let e = Extreme {
            at: first + i,
            price,
        };
        let [high, low] = out.get_or_insert([e, e]);
        if price > high.price {
            *high = e;
        }
        if price < low.price {
            *low = e;
        }
    }
    out.filter(|[high, low]| high.price > low.price)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Beyond {
    Above,
    Below,
}

/// Which side of the price the average cost lies on, when a scale that held both would leave
/// the price less than two fifths of the plot.
pub fn off_scale(plot: &[Pt]) -> Option<Beyond> {
    let span = |pick: &dyn Fn(&Pt) -> Option<f64>| {
        plot.iter()
            .filter_map(|p| pick(p).filter(|v| v.is_finite()))
            .fold(None, |s: Option<(f64, f64)>, v| {
                Some(s.map_or((v, v), |(lo, hi)| (lo.min(v), hi.max(v))))
            })
    };
    let (price, cost) = (span(&|p| p.l_price)?, span(&|p| p.l_avg)?);
    let both = price.1.max(cost.1) - price.0.min(cost.0);
    if both * 0.4 <= price.1 - price.0 {
        None
    } else if cost.1 < price.0 {
        Some(Beyond::Below)
    } else if cost.0 > price.1 {
        Some(Beyond::Above)
    } else {
        None
    }
}

/// How long one pair of columns under the price stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowStep {
    Day,
    Week,
    Month,
}

impl FlowStep {
    fn over(w: Win) -> FlowStep {
        match w.span() / DAY_MS {
            d if d <= 62.0 => FlowStep::Day,
            d if d <= 400.0 => FlowStep::Week,
            _ => FlowStep::Month,
        }
    }
    /// The first day of the step `day` is in: weeks start on Monday, as the axis' do.
    fn start(self, day: i64) -> i64 {
        match self {
            FlowStep::Day => day,
            // 1970-01-05 was a Monday.
            FlowStep::Week => day - (day - 4).rem_euclid(7),
            FlowStep::Month => Day {
                d: 1,
                ..Day::from_epoch_days(day)
            }
            .epoch_days(),
        }
    }
    fn next(self, start: i64) -> i64 {
        match self {
            FlowStep::Day => start + 1,
            FlowStep::Week => start + 7,
            FlowStep::Month => self.start(start + 31),
        }
    }
}

/// What came in and went out during one step, in BTC.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flow {
    /// The step's own days, `first..end`; the window may cut it.
    pub first: i64,
    pub end: i64,
    pub received: f64,
    pub sent: f64,
}

/// The receipts and payments (`moves`: moment, flow, BTC) per calendar step of the window, in
/// order and without gaps; none when nothing moved.
pub fn flows(moves: &[(f64, AFlow, f64)], w: Win) -> (FlowStep, Vec<Flow>) {
    let step = FlowStep::over(w);
    let day = |ms: f64| (ms / DAY_MS).floor() as i64;
    let (Some(from), Some(to)) = (
        moves.iter().map(|m| day(m.0)).min(),
        moves.iter().map(|m| day(m.0)).max(),
    ) else {
        return (step, vec![]);
    };
    let mut out = Vec::new();
    let mut first = step.start(day(w.lo).min(from));
    let last = day(w.hi).max(to);
    while first <= last {
        let end = step.next(first);
        out.push(Flow {
            first,
            end,
            received: 0.0,
            sent: 0.0,
        });
        first = end;
    }
    for (ms, flow, btc) in moves {
        let i = out.partition_point(|f| f.end <= day(*ms));
        match flow {
            AFlow::Incoming => out[i].received += btc,
            AFlow::Outgoing => out[i].sent += btc,
            AFlow::Fee | AFlow::Movement => {}
        }
    }
    if out.iter().all(|f| f.received <= 0.0 && f.sent <= 0.0) {
        out.clear();
    }
    (step, out)
}

/// Puts the dots on the drawn price line: each takes the line's value at its own moment, so it
/// touches the line where the line is thinned or a day has no close.
/// Between two closes it runs as the line does: straight on the axis, `log` or not.
pub fn ride_price(markers: &mut [Pt], plot: &[Pt], log: bool) {
    let line: Vec<(f64, f64)> = plot
        .iter()
        .filter_map(|p| Some((p.sort_ms, p.l_price.filter(|v| v.is_finite())?)))
        .collect();
    for m in markers {
        let t = marker_ms(m);
        let i = line.partition_point(|p| p.0 < t);
        let v = match (i.checked_sub(1).map(|i| line[i]), line.get(i).copied()) {
            (Some(a), Some(b)) => {
                let s = (t - a.0) / (b.0 - a.0).max(1.0);
                if log {
                    a.1 * (b.1 / a.1).powf(s)
                } else {
                    a.1 + (b.1 - a.1) * s
                }
            }
            (Some(p), None) | (None, Some(p)) => p.1,
            (None, None) => f64::NAN,
        };
        if let Some(e) = m.ev.as_mut() {
            Arc::make_mut(e).marker_bal = v;
        }
    }
}

/// The moment a dot stands at: the end of its anchor day, or its own in the 30-day view.
pub fn marker_ms(m: &Pt) -> f64 {
    match Day::parse(&m.date).filter(|_| m.date.len() == 10) {
        Some(d) => d.epoch_days() as f64 * DAY_MS + DAY_MS - 1.0,
        None => m.sort_ms,
    }
}

/// The shortest decimal of a JSON number, parsed exactly into msat (as the web's
/// `decimalBtcToMsat(String(abs))`).
fn btc_to_msat(btc: f64) -> i128 {
    let s = format!("{}", btc.abs());
    let (int, frac) = s.split_once('.').unwrap_or((&s, ""));
    let mut frac = frac.to_owned();
    frac.truncate(11);
    while frac.len() < 11 {
        frac.push('0');
    }
    let v = int.parse::<i128>().unwrap_or(0) * 100_000_000_000 + frac.parse::<i128>().unwrap_or(0);
    if btc < 0.0 { -v } else { v }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_close_can_use_the_current_booked_quantity() {
        let s=Snapshot::parse(&serde_json::json!({
          "fiat":{"eurCostBasis":100,"eurBalance":105,"eurUnrealized":40,"completeness":{
              "state":"incomplete","bookedBasisOnly":true,"costBasisComplete":false,
              "quarantineCount":1,"basisCoveredMsat":100000000000_i64,
              "reasons":["quarantines"],"earliestIncompleteAt":"2026-03-04T12:00:00Z"}},
          "portfolioSeries":[{"date":"2026-03-04","balanceBtc":0.75,"valueEur":80,"costBasisEur":100},
                             {"date":"2026-03-05","balanceBtc":0.75,"valueEur":90,"costBasisEur":100}]
        })).unwrap();
        let points = build(&s, &[]);
        assert_eq!(points[0].coverage, BasisCoverage::Incomplete);
        assert!(points[0].avg_cost.is_none());
        assert_eq!(points[1].coverage, BasisCoverage::BookedOnly);
        assert_eq!(points[1].price, 120.);
        assert_eq!(points[1].avg_cost, Some(100.));
        assert_eq!(points[1].unrealized, 20.);
        assert_eq!(points[1].value_eur, 90.);
        let g = super::super::geo(&Default::default(), &s, super::super::View::Compact);
        assert!(g.region.is_some());
        let mut single = s;
        single.portfolio_series.remove(0);
        let g = super::super::geo(&Default::default(), &single, super::super::View::Compact);
        assert!(g.region.is_none());
    }

    #[test]
    fn pending_amounts_do_not_reweight_the_booked_close_of_a_book_set() {
        use crate::reports::books::birds_eye::chart_snapshot;
        let mut rollup = serde_json::json!({
            "status":{"needsJournals":false,"transactionCount":1,"quarantines":1},
            "books":[
                {"fiat":{"completeness":{"basisCoveredMsat":100000000000_i64}},
                 "portfolioSeries":[{"date":"2026-03-05","priceEur":200}]},
                {"fiat":{"completeness":{"basisCoveredMsat":100000000000_i64}},
                 "portfolioSeries":[{"date":"2026-03-04","priceEur":100}]}
            ],
            "fiat":{"eurCostBasis":200,"completeness":{
                "state":"incomplete","bookedBasisOnly":true,"costBasisComplete":false,
                "quarantineCount":1,"basisCoveredMsat":200000000000_i64,
                "reasons":["quarantines"],"earliestIncompleteAt":"2026-03-05T12:00:00Z"}},
            "portfolioSeries":[{"date":"2026-03-05","balanceBtc":1.5,"valueEur":200,"priceEur":200./1.5}]
        });
        let close = |d: &serde_json::Value| {
            build(&Snapshot::parse(&chart_snapshot(d)).unwrap(), &[])
                .last()
                .unwrap()
                .clone()
        };
        let p = close(&rollup);
        assert_eq!(p.coverage, BasisCoverage::BookedOnly);
        assert_eq!(p.unrealized, 100.);
        assert_eq!(p.value_eur, 200.);
        rollup["portfolioSeries"][0]["priceEur"] = serde_json::json!(150.);
        rollup["portfolioSeries"][0]["balanceBtc"] = serde_json::json!(2.);
        rollup["portfolioSeries"][0]["valueEur"] = serde_json::json!(300.);
        assert_eq!(close(&rollup).unrealized, 100.);
        rollup["books"][0]["portfolioSeries"][0]["priceEur"] = serde_json::Value::Null;
        assert_eq!(close(&rollup).coverage, BasisCoverage::Incomplete);
    }

    #[test]
    fn grouped_dots_keep_event_order_and_original_balances_after_rebasing() {
        let s = Snapshot::parse(&serde_json::json!({
            "activityTxs":[
                {"id":"out","counter":"Shop","date":"2026-03-02 12:00","amountSat":-100000000,"balanceBtc":2},
                {"id":"in","counter":"Client","date":"2026-03-02 10:00","amountSat":300000000,"balanceBtc":3}
            ]
        }))
        .unwrap();
        let series = build(&s, &events(&s));
        let display: Vec<_> = series.iter().filter(|p| !p.is_event()).cloned().collect();
        let events: Vec<_> = series.iter().filter(|p| p.is_event()).collect();
        let grouped = bucket(&[(0, events[0]), (0, events[1])], &display, 1, false);
        let dot = grouped[0].ev.as_ref().unwrap();
        let ids: Vec<_> = dot
            .members
            .iter()
            .filter_map(|m| m.tx_id.as_deref())
            .collect();
        assert_eq!(ids, ["in", "out"]);
        let mut many = vec![events[1]; 10];
        many.push(events[0]);
        let ranked = merged(&many);
        assert_eq!(
            &*ranked.ev.unwrap().tooltip_rows,
            &[10, 0, 1, 2, 3, 4, 5, 6]
        );
        assert_eq!(dot.members[0].counter.as_deref(), Some("Client"));
        assert_eq!(dot.members[1].counter.as_deref(), Some("Shop"));
        assert_eq!(
            dot.shares,
            [(AFlow::Incoming, 0.75), (AFlow::Outgoing, 0.25)]
        );
        let mut single = bucket(&[(0, events[0])], &display, 1, false);
        super::super::rebase_percent(&mut display.clone(), &mut single);
        assert_eq!(single[0].ev.as_ref().unwrap().marker_bal, 0.0);
        assert_eq!(events[0].ev.as_ref().unwrap().marker_bal, 2.0);
    }

    #[test]
    fn msat_is_exact() {
        assert_eq!(btc_to_msat(98.58445804), 9_858_445_804_000);
        assert_eq!(btc_to_msat(-0.00000001), -1000);
    }

    #[test]
    fn an_unconfirmed_transaction_gets_no_1970_event() {
        let s: Snapshot = serde_json::from_value(serde_json::json!({
            "activityTxs": [
                {"id": "u", "date": "1970-01-01 00:00", "occurredAt": "1970-01-01T00:00:00Z",
                 "type": "Withdrawal", "amountSat": -30_000_000.0, "conf": 0},
                {"id": "c", "date": "2026-09-15 12:20", "occurredAt": "2026-09-15T12:20:00Z",
                 "type": "Withdrawal", "amountSat": -1_000_000.0, "conf": 1},
            ],
        }))
        .unwrap();
        let ids: Vec<String> = events(&s)
            .into_iter()
            .map(|e| activity_rows(&s)[e.seq].id.clone())
            .collect();
        assert_eq!(ids, vec!["c".to_owned()]);
    }

    #[test]
    fn a_transaction_on_a_day_without_a_rate_moves_the_line_that_day() {
        // The series skips 2026-09-15 (no daily rate); the spend on it must still step the
        // balance there, not on the next rate day, and its dot must sit on the stepped line.
        let s: Snapshot = serde_json::from_value(serde_json::json!({
            "portfolioSeries": [
                {"date": "2026-09-01", "balanceBtc": 1.23, "valueEur": 80000.0, "costBasisEur": 50000.0, "priceEur": 65040.0},
                {"date": "2026-09-28", "balanceBtc": 0.165, "valueEur": 11000.0, "costBasisEur": 6000.0, "priceEur": 66667.0},
            ],
            "activityTxs": [
                {"id": "a", "date": "2026-09-15", "occurredAt": "2026-09-15T12:20:00Z", "type": "Withdrawal",
                 "amountSat": -106_500_000.0, "eur": 71_000.0, "balanceBtc": 0.165, "costBasisEur": 6000.0},
            ],
        }))
        .unwrap();
        let evs = events(&s);
        let series = build(&s, &evs);
        let line: Vec<(&str, f64)> = series
            .iter()
            .filter(|p| !p.is_event())
            .map(|p| (p.date.as_str(), p.balance))
            .collect();
        assert_eq!(
            line,
            vec![
                ("2026-09-01", 1.23),
                ("2026-09-15", 0.165),
                ("2026-09-28", 0.165)
            ]
        );
        let dot = series.iter().find(|p| p.is_event()).unwrap();
        assert_eq!(
            line[dot.ev.as_ref().unwrap().daily_anchor.unwrap()].0,
            "2026-09-15"
        );
        assert_eq!(dot.ev.as_ref().unwrap().marker_bal, 0.165);
        // Priced at the transaction's own rate.
        let filled = series
            .iter()
            .find(|p| !p.is_event() && p.date == "2026-09-15");
        assert!((filled.unwrap().price - 71_000.0 / 1.065).abs() < 1e-6);
    }

    #[test]
    fn thinning_keeps_balance_changes_and_one_day_basis_gaps() {
        // 400 daily points, the balance changing on day 202 (a day the regular stride
        // would skip): the step stays on its own day.
        let mut pts: Vec<Pt> = (0..400)
            .map(|d| {
                let b = if d < 202 { 1.0 } else { 0.5 };
                Pt {
                    date: String::new(),
                    detail: String::new(),
                    balance: b,
                    value_eur: 0.0,
                    cost_basis: 0.0,
                    unrealized: 0.0,
                    coverage: BasisCoverage::Complete,
                    price: 0.0,
                    avg_cost: None,
                    l_bal: Some(b),
                    l_val: None,
                    l_price: None,
                    l_avg: None,
                    brush_bal: b,
                    sort_ms: d as f64 * DAY_MS,
                    power_days: 1.0,
                    ev: None,
                }
            })
            .collect();
        let kept = sample_indices(&pts, Range { start: 0, end: 399 }, 180);
        assert!(kept.contains(&202));
        assert!(kept.len() < 200, "flat stretches are still thinned");
        pts[179].coverage = BasisCoverage::Incomplete;
        pts[180].coverage = BasisCoverage::BookedOnly;
        let kept = sample_indices(&pts, Range { start: 0, end: 180 }, 180);
        assert!(kept.ends_with(&[179, 180]));
    }
}
