//! All numbers come from the same local balance report. For a new wallet a
//! month can collapse the whole history into one point. Refine just the short
//! window, keep the full range and reuse the result when switching ranges.
use super::Range;
use crate::{
    app::{App, Reply, Ticket},
    format::{Day, now_secs},
    wallets::{
        detail::{self, HISTORY_LIMIT},
        route_id,
    },
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(in crate::wallets::detail) const TAG: &str = "wallets.detail.history";
const KIND: &str = "ui.reports.balance_history";
const DAYS: i64 = 93;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Interval {
    Month,
    Day,
    Hour,
}

impl Interval {
    fn name(self) -> &'static str {
        match self {
            Self::Month => "month",
            Self::Day => "day",
            Self::Hour => "hour",
        }
    }
    fn index(self, day: Day, hour: u32) -> i64 {
        match self {
            Self::Month => i64::from(day.y) * 12 + i64::from(day.m) - 1,
            Self::Day => day.epoch_days(),
            Self::Hour => day.epoch_days() * 24 + i64::from(hour),
        }
    }
    fn bucket(self, at: i64) -> i64 {
        self.index(
            Day::from_epoch_days(at.div_euclid(86_400)),
            at.rem_euclid(86_400) as u32 / 3600,
        )
    }
    fn stamp(self, key: i64) -> (Day, u32) {
        match self {
            Self::Month => (
                Day {
                    y: key.div_euclid(12) as i32,
                    m: key.rem_euclid(12) as u32 + 1,
                    d: 1,
                },
                0,
            ),
            Self::Day => (Day::from_epoch_days(key), 0),
            Self::Hour => (
                Day::from_epoch_days(key.div_euclid(24)),
                key.rem_euclid(24) as u32,
            ),
        }
    }
    fn limit(self) -> i64 {
        match self {
            Self::Month => HISTORY_LIMIT as i64,
            Self::Day => DAYS,
            Self::Hour => 25,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Point {
    pub date: Day,
    pub hour: u32,
    pub interval: Interval,
    pub qty: f64,
    pub value: Option<f64>,
}

#[derive(Default)]
struct Series {
    points: Vec<Point>,
    truncated: bool,
    end: i64,
}

fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|v| v.is_finite())
}

impl Series {
    fn parse(data: &Value, interval: Interval, now: i64, btc_only: bool) -> Option<Self> {
        let truncated = data["summary"]["truncated"].as_bool().unwrap_or(false);
        let mut by = BTreeMap::<i64, Point>::new();
        let end = interval.bucket(now);
        let rows = data["rows"].as_array()?;
        if rows.len() > HISTORY_LIMIT {
            return None;
        }
        for r in rows {
            // Short windows can include every asset. Match the BTC filter
            // on Bitcoin wallets and the core's Bitcoin family elsewhere.
            let asset = r["asset"].as_str()?.trim().to_ascii_uppercase();
            if asset != "BTC" && (btc_only || !matches!(asset.as_str(), "LBTC" | "L-BTC")) {
                continue;
            }
            let stamp = r["period_start"].as_str()?;
            let date = Day::parse(stamp)?;
            if date.iso() != stamp.get(..10)? || Day::from_epoch_days(date.epoch_days()) != date {
                return None;
            }
            let hour = if interval == Interval::Hour {
                stamp.get(11..13)?.parse::<u32>().ok().filter(|v| *v < 24)?
            } else {
                0
            };
            let key = interval.index(date, hour);
            if key > end {
                continue;
            }
            let qty = number(&r["quantity"])?;
            let price = number(&r["market_value"]).filter(|v| *v != 0. || qty == 0.);
            let p = by.entry(key).or_insert(Point {
                date,
                hour,
                interval,
                qty: 0.,
                value: Some(0.),
            });
            p.qty += qty;
            if !p.qty.is_finite() {
                return None;
            }
            p.value = p
                .value
                .zip(price)
                .map(|(a, b)| a + b)
                .filter(|v| v.is_finite());
        }
        // The oldest returned bucket can be missing an asset if the cap split it.
        if truncated {
            by.pop_first();
        }
        let Some((&start, _)) = by.first_key_value() else {
            return Some(Self {
                points: Vec::new(),
                truncated,
                end,
            });
        };
        let first = start.max(end - interval.limit() + 1);
        // A report without an asset filter omits zero holdings. Only fill
        // inside its covered range, never extend the series before its start.
        let points = (first..=end)
            .map(|key| {
                by.remove(&key).unwrap_or_else(|| {
                    let (date, hour) = interval.stamp(key);
                    Point {
                        date,
                        hour,
                        interval,
                        qty: 0.,
                        value: Some(0.),
                    }
                })
            })
            .collect();
        Some(Self {
            points,
            truncated: truncated || first > start,
            end,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Failure {
    Collateral,
    Read,
}

// Display only. Neither old points nor their controls establish coverage
// for a fresh read. Each range can retain at most one chart.
struct Previous {
    range: Range,
    points: Vec<Point>,
    options: Vec<Range>,
    failed: bool,
}

#[derive(Default)]
pub(in crate::wallets::detail) struct History {
    // Owns every interval and any previous points retained during a refresh.
    wallet: String,
    previous: Vec<Previous>,
    months: Option<Series>,
    days: Option<Series>,
    hours: Option<Series>,
    pending: Option<(Interval, Ticket)>,
    at: i64,
    workspace: bool,
    bitcoin: bool,
    pub(super) failure: Option<Failure>,
    initial: bool,
    // A range was picked and its read is under way: its line traces when it lands.
    picked: bool,
    interrupted: bool,
}

impl History {
    #[cfg(test)]
    pub(in crate::wallets::detail) fn scene(data: Value) -> Self {
        let at = Day::parse("2026-12-13").unwrap().epoch_days() * 86_400;
        Self {
            months: Series::parse(&data, Interval::Month, at, true),
            workspace: true,
            bitcoin: true,
            at,
            ..Default::default()
        }
    }

    fn series(&self, interval: Interval) -> Option<&Series> {
        match interval {
            Interval::Month => &self.months,
            Interval::Day => &self.days,
            Interval::Hour => &self.hours,
        }
        .as_ref()
    }

    fn interval(&self, range: Range) -> Interval {
        let short = self.workspace
            && self
                .months
                .as_ref()
                .is_some_and(|s| !s.truncated && (1..=3).contains(&s.points.len()));
        match range {
            // A refresh can start with 24h already selected. Re-establish
            // the first funded day before requesting explicit hourly zeroes.
            Range::H24 if short && self.bitcoin && self.days.is_none() => Interval::Day,
            Range::H24 => Interval::Hour,
            Range::D7 | Range::D30 => Interval::Day,
            Range::All if short => {
                if self
                    .days
                    .as_ref()
                    .is_some_and(|s| !s.truncated && s.points.len() <= 1)
                {
                    Interval::Hour
                } else {
                    Interval::Day
                }
            }
            _ => Interval::Month,
        }
    }

    fn previous(&self, range: Range) -> Option<&Previous> {
        self.previous.iter().find(|old| old.range == range)
    }

    fn read_failed(&mut self, interval: Interval) {
        self.failure = Some(Failure::Read);
        // The user can switch between ranges sharing a pending read. A
        // monthly request also gates every refinement until it succeeds.
        let mut previous = std::mem::take(&mut self.previous);
        for old in &mut previous {
            if interval == Interval::Month || self.interval(old.range) == interval {
                old.failed = true;
            }
        }
        self.previous = previous;
    }

    pub(super) fn points(&self, range: Range) -> &[Point] {
        if let Some(old) = self.previous(range) {
            return &old.points;
        }
        self.series_points(range)
    }

    fn series_points(&self, range: Range) -> &[Point] {
        let series = self
            .series(self.interval(range))
            .filter(|s| !s.points.is_empty())
            .or_else(|| {
                (range == Range::All)
                    .then_some(self.days.as_ref())
                    .flatten()
                    .filter(|s| !s.points.is_empty())
            })
            .or_else(|| {
                (range == Range::All)
                    .then_some(self.months.as_ref())
                    .flatten()
            });
        series.map_or(&[], |s| &s.points)
    }

    fn snapshot(&self, range: Range) -> Option<Previous> {
        let points = self.points(range);
        (!points.is_empty() && self.failure != Some(Failure::Collateral)).then(|| Previous {
            range,
            points: points.to_vec(),
            options: self.options(range),
            failed: self.failed(),
        })
    }

    pub(super) fn options(&self, range: Range) -> Vec<Range> {
        if let Some(old) = self.previous(range) {
            return old.options.clone();
        }
        // While monthly coverage is pending, keep the controls usable even
        // on a range with no chart of its own yet.
        if self.months.is_none()
            && let Some(old) = self.previous.last()
        {
            return old.options.clone();
        }
        self.available()
    }

    fn available(&self) -> Vec<Range> {
        let all = self.series_points(Range::All);
        Range::ALL
            .into_iter()
            .filter(|r| match r {
                Range::H24 | Range::D7 | Range::D30 => {
                    self.workspace
                        && all.first().is_some_and(|p| {
                            let now = Day::from_epoch_days(self.at.div_euclid(86_400));
                            let age = now.epoch_days() - p.date.epoch_days();
                            match r {
                                Range::H24 => age >= 1,
                                Range::D7 => age >= 7,
                                _ => age >= 30,
                            }
                        })
                }
                Range::All => true,
                _ => self
                    .months
                    .as_ref()
                    .is_some_and(|s| s.points.len() > r.buckets().unwrap_or(0)),
            })
            .collect()
    }
    pub(super) fn loading(&self) -> bool {
        self.pending.is_some()
    }
    pub(in crate::wallets::detail) fn cancel_pending(&mut self) {
        self.pending = None;
    }
    pub(in crate::wallets::detail) fn failed(&self) -> bool {
        self.failure.is_some()
    }

    // Replies belong to the page that opened the ticket. Keep completed
    // series for back navigation, but never let a cancelled refinement
    // strand the next visit on a skeleton or a single monthly point.
    pub(in crate::wallets::detail) fn leave(mut self) -> Self {
        self.interrupted |= self.pending.take().is_some() || self.failed();
        self
    }

    fn args(&self, id: &str, interval: Interval) -> Value {
        let mut args = json!({"wallet":id,"interval":interval.name(),"limit":HISTORY_LIMIT});
        if interval != Interval::Month {
            let at = self.at;
            let unit = if interval == Interval::Day {
                86_400
            } else {
                3600
            };
            let start = (at.div_euclid(unit) - interval.limit() + 1) * unit;
            args["start"] = json!(utc(start));
            args["end"] = json!(utc(at));
            // Ask for explicit zeroes if the wallet predates the entire
            // window. Avoid adding zeroes before its first booking.
            let first_day = Day::from_epoch_days(start.div_euclid(86_400));
            let earlier_day = interval == Interval::Hour
                && self
                    .days
                    .as_ref()
                    .and_then(|s| s.points.first())
                    .is_some_and(|p| p.date.epoch_days() < first_day.epoch_days());
            if self.bitcoin
                && (earlier_day
                    || self
                        .months
                        .as_ref()
                        .and_then(|s| s.points.first())
                        .is_some_and(|p| (p.date.y, p.date.m) < (first_day.y, first_day.m)))
            {
                args["asset"] = json!("BTC");
            }
        } else if self.bitcoin {
            // Keep a first month that ended with a zero balance.
            args["asset"] = json!("BTC");
        }
        args
    }
}

fn utc(at: i64) -> String {
    let day = Day::from_epoch_days(at.div_euclid(86_400));
    let s = at.rem_euclid(86_400);
    format!(
        "{}T{:02}:{:02}:{:02}Z",
        day.iso(),
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

pub(in crate::wallets::detail) fn load(a: &mut App) {
    let c = detail::current(a);
    let workspace = c.as_ref().is_some_and(detail::overview::active);
    let bitcoin = workspace
        && c.as_ref()
            .is_some_and(|c| detail::wallet_chain(a, c) == "bitcoin");
    let d = &mut a.wallets.detail;
    let old = &d.history;
    let same_wallet = old.wallet == d.wallet;
    let previous = if same_wallet && old.workspace == workspace && old.bitcoin == bitcoin {
        old.snapshot(d.range)
    } else {
        None
    };
    d.history = History {
        wallet: d.wallet.clone(),
        failure: previous.as_ref().and(old.failure),
        previous: previous.into_iter().collect(),
        at: now_secs() as i64,
        workspace,
        bitcoin,
        initial: (!same_wallet || old.at == 0 || old.interrupted) && d.range == Range::All,
        ..Default::default()
    };
    d.hist_hover = None;
    request(a, Interval::Month);
}

pub(in crate::wallets::detail) fn resume(a: &mut App) -> bool {
    if !a.wallets.detail.history.interrupted {
        return false;
    }
    load(a);
    true
}

fn request(a: &mut App, interval: Interval) {
    let d = &a.wallets.detail;
    let args = d.history.args(&d.wallet, interval);
    let t = a.send_ticket(KIND, args, TAG);
    a.wallets.detail.history.pending = Some((interval, t));
}

pub(super) fn choose(a: &mut App, range: Range) {
    choose_at(a, range, now_secs() as i64);
}

fn choose_at(a: &mut App, range: Range, now: i64) {
    let d = &mut a.wallets.detail;
    if d.history.failure == Some(Failure::Collateral) {
        return;
    }
    if d.range != range {
        d.history.failure = d
            .history
            .previous(range)
            .filter(|old| old.failed)
            .map(|_| Failure::Read);
    }
    d.range = range;
    d.hist_hover = None;
    let h = &mut d.history;
    h.initial = false;
    h.picked = true;
    // Let the new monthly reply establish coverage before refining the
    // requested range. Never cancel it in favour of a cached chart.
    if matches!(h.pending, Some((Interval::Month, _))) {
        // A held reply from the previous month cannot establish a balance
        // for the new month. Supersede its ticket instead of filling a gap.
        let changed = Interval::Month.bucket(h.at) != Interval::Month.bucket(now);
        h.at = now;
        if changed {
            request(a, Interval::Month);
        }
        return;
    }
    // A failed monthly refresh leaves only the previous chart. A retry
    // still needs monthly coverage before it can request a shorter range.
    let want = if h.months.is_none() {
        Interval::Month
    } else {
        h.interval(range)
    };
    let same_bucket = want.bucket(h.at) == want.bucket(now);
    let cached_end = h.series(want).map(|s| s.end);
    let current = cached_end == Some(want.bucket(now));
    if cached_end.is_some()
        && !current
        && h.previous(range).is_none()
        && let Some(old) = h.snapshot(range)
    {
        h.previous.push(old);
    }
    h.at = now;
    if h.pending
        .as_ref()
        .is_some_and(|(interval, _)| *interval == want && same_bucket)
    {
        return;
    }
    h.pending = None;
    if !current {
        match want {
            Interval::Hour => h.hours = None,
            Interval::Day => h.days = None,
            Interval::Month => h.months = None,
        }
        request(a, want);
    } else {
        h.previous.retain(|old| old.range != range);
        h.failure = None;
        h.picked = false;
    }
}

pub(in crate::wallets::detail) fn reply(a: &mut App, r: &Reply) {
    let d = &a.wallets.detail;
    let Some((interval, ticket)) = &d.history.pending else {
        return;
    };
    if !ticket.answers(a) {
        return;
    }
    let interval = *interval;
    let current = d.history.wallet == d.wallet
        && d.generation == a.book_generation
        && route_id(a).as_deref() == Some(&d.wallet);
    let d = &mut a.wallets.detail;
    let h = &mut d.history;
    h.pending = None;
    if !current
        || r.kind != KIND
        || r.error.is_some()
        || r.data["filters"]["wallet"] != d.wallet
        || r.data["filters"]["interval"] != interval.name()
    {
        let hold =
            current && r.error.is_some() && r.error_detail["code"] == "loan_return_unresolved";
        if !current || hold {
            h.previous.clear();
        }
        if hold {
            h.failure = Some(Failure::Collateral);
        } else {
            h.read_failed(interval);
        }
        return;
    }
    let Some(series) = Series::parse(&r.data, interval, h.at, h.bitcoin) else {
        h.read_failed(interval);
        return;
    };
    if interval == Interval::Month {
        // The last year can be flat even though an older wallet has a rich history.
        if h.workspace
            && h.initial
            && series.points.len() > 12
            && series
                .points
                .windows(2)
                .rev()
                .take(12)
                .any(|p| p[0].qty != p[1].qty)
        {
            d.range = Range::Y1;
        }
        h.initial = false;
    }
    *match interval {
        Interval::Month => &mut h.months,
        Interval::Day => &mut h.days,
        Interval::Hour => &mut h.hours,
    } = Some(series);
    // A rescan or a more precise first booking can shorten the available history.
    let available = h.available();
    if !available.contains(&d.range) {
        d.range = Range::All;
    }
    // A successful day read replaces both 7- and 30-day charts, but a
    // monthly or hourly reply cannot retire an outstanding daily chart.
    let mut previous = std::mem::take(&mut h.previous);
    let moved = h.picked || !previous.is_empty();
    previous.retain(|old| {
        let needed = h.interval(old.range);
        available.contains(&old.range)
            && h.series(needed)
                .is_none_or(|s| s.end != needed.bucket(h.at))
    });
    h.previous = previous;
    d.hist_hover = None;
    let want = h.interval(d.range);
    if h.series(want).is_none_or(|s| s.end != want.bucket(h.at)) {
        request(a, want);
    } else {
        // A retry can itself require a refinement. Keep the warning until
        // the selected window has a successful result.
        h.failure = None;
        h.picked = false;
        a.figures_moved |= moved;
    }
}

pub(in crate::wallets::detail) fn has_history(a: &App) -> bool {
    let d = &a.wallets.detail;
    d.history.loading() || !d.history.points(d.range).is_empty() || d.range != Range::All
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Route,
        tests::{answer, drop_answers, quiet_app},
    };

    fn new_wallet() -> App {
        let mut a = quiet_app();
        a.route = Route("/connections/w".into());
        a.locked = false;
        a.wallets.detail.wallet = "w".into();
        a.wallets.detail.generation = a.book_generation;
        let kind = "ui.overview.snapshot";
        a.reads.insert(kind.to_owned(),Reply {kind:kind.to_owned(),data:json!({"connections":[
            {"id":"w","label":"Treasury","kind":"descriptor","network":"signet","chain":"bitcoin"}
        ]}),error:None,error_detail:Value::Null,elapsed:Default::default()});
        load(&mut a);
        a.wallets.detail.history.at = Day {
            y: 2026,
            m: 12,
            d: 13,
        }
        .epoch_days()
            * 86_400
            + 14 * 3600
            + 700;
        a
    }

    fn emit(a: &mut App, interval: &str, rows: Value) {
        drop_answers(a);
        let id = a
            .pending
            .iter()
            .find(|(_, (_, kind, _))| kind == KIND)
            .unwrap()
            .0
            .clone();
        let data = json!({"filters":{"wallet":"w","interval":interval},"rows":rows});
        answer(a, &id, KIND, data);
        a.pump();
        assert!(a.read(KIND).is_none());
    }
    fn row(at: &str, qty: f64) -> Value {
        json!({"asset":"BTC","period_start":at,"quantity":qty,"market_value":0})
    }

    fn choose(a: &mut App, range: Range) {
        choose_at(a, range, a.wallets.detail.history.at);
    }

    #[test]
    fn collateral_review_only_replaces_the_chart_for_the_current_wallet() {
        for current in [true, false] {
            let mut a = new_wallet();
            drop_answers(&mut a);
            let id = a
                .pending
                .iter()
                .find(|(_, (_, kind, _))| kind == KIND)
                .unwrap()
                .0
                .clone();
            if !current {
                a.book_generation += 1;
            }
            crate::app::tests::answer_error(
                &mut a,
                &id,
                json!({"code":"loan_return_unresolved","message":"Review collateral","retryable":false}),
            );
            a.pump();
            assert_eq!(
                a.wallets.detail.history.failure == Some(Failure::Collateral),
                current
            );
            assert!(a.wallets.detail.history.points(Range::All).is_empty());
            load(&mut a);
            assert!(!a.wallets.detail.history.failed());
        }
    }

    #[test]
    fn a_daily_collateral_hold_overrides_a_successful_monthly_read() {
        let mut a = new_wallet();
        emit(&mut a, "month", json!([row("2026-12-01", 0.125)]));
        drop_answers(&mut a);
        let id = a.pending.keys().next().unwrap().clone();
        crate::app::tests::answer_error(
            &mut a,
            &id,
            json!({
                "code":"loan_return_unresolved","message":"Review collateral","retryable":false
            }),
        );
        a.pump();
        let h = &a.wallets.detail.history;
        assert!(h.months.is_some() && !h.loading());
        assert!(matches!(h.failure, Some(Failure::Collateral)));
        choose(&mut a, Range::All);
        assert!(matches!(
            a.wallets.detail.history.failure,
            Some(Failure::Collateral)
        ));
        assert!(a.pending.is_empty());
    }

    #[test]
    fn a_page_fills_in_at_once_and_a_picked_range_traces_when_its_read_lands() {
        let mut a = new_wallet();
        emit(&mut a, "month", json!([row("2026-12-01", 0.5)]));
        emit(
            &mut a,
            "day",
            json!([row("2026-12-01", 0.5), row("2026-12-09", 0.4)]),
        );
        assert!(!a.figures_moved, "the page's own first reads");
        choose(&mut a, Range::H24);
        assert!(!a.figures_moved, "nothing to show yet");
        emit(&mut a, "hour", json!([row("2026-12-12T14:00:00Z", 0.4)]));
        assert!(
            std::mem::take(&mut a.figures_moved),
            "the answer to a press"
        );
        // A refresh replaces what is drawn.
        let at = a.wallets.detail.history.at;
        load(&mut a);
        a.wallets.detail.history.at = at;
        emit(&mut a, "month", json!([row("2026-12-01", 0.5)]));
        emit(&mut a, "day", json!([row("2026-12-01", 0.5)]));
        emit(&mut a, "hour", json!([row("2026-12-12T14:00:00Z", 0.3)]));
        assert!(a.figures_moved);
    }

    #[test]
    fn daily_coverage_proves_a_zero_hourly_window_in_the_first_month() {
        let mut a = new_wallet();
        emit(&mut a, "month", json!([row("2026-12-01", 0.)]));
        assert!(a.sent.last().unwrap().1.get("asset").is_none());
        emit(
            &mut a,
            "day",
            json!([row("2026-12-01", 0.5), row("2026-12-09", 0.5)]),
        );
        choose(&mut a, Range::H24);
        assert_eq!(a.sent.last().unwrap().1["asset"], "BTC");
        emit(&mut a, "hour", json!([row("2026-12-12T14:00:00Z", 0.)]));
        let points = a.wallets.detail.history.points(Range::H24);
        assert_eq!(points.len(), 25);
        assert!(points.iter().all(|p| p.qty == 0.));
        let at = a.wallets.detail.history.at;
        load(&mut a);
        a.wallets.detail.history.at = at;
        emit(&mut a, "month", json!([row("2026-12-01", 0.)]));
        assert_eq!(a.sent.last().unwrap().1["interval"], "day");
        emit(&mut a, "day", json!([row("2026-12-01", 0.5)]));
        assert_eq!(a.sent.last().unwrap().1["asset"], "BTC");
        assert_eq!(a.sent.last().unwrap().1["interval"], "hour");
        assert_eq!(a.wallets.detail.history.points(Range::H24).len(), 25);
        emit(&mut a, "hour", json!([row("2026-12-12T14:00:00Z", 0.)]));
        assert_eq!(a.wallets.detail.history.points(Range::H24).len(), 25);
        assert!(a.pending.is_empty());
    }

    #[test]
    fn a_held_month_reply_cannot_add_a_zero_after_the_month_changes() {
        let mut a = new_wallet();
        let old = a.pending.keys().next().unwrap().clone();
        let january = Day::parse("2027-01-01").unwrap().epoch_days() * 86_400;
        choose_at(&mut a, Range::All, january);
        assert_eq!(a.sent.iter().filter(|(k, _)| k == KIND).count(), 2);
        drop_answers(&mut a);
        answer(
            &mut a,
            &old,
            KIND,
            json!({"filters":{"wallet":"w","interval":"month"},
            "rows":[row("2026-12-01", 0.25)]}),
        );
        a.pump();
        assert!(a.wallets.detail.history.months.is_none());
        emit(
            &mut a,
            "month",
            json!([row("2026-09-01", 0.25), row("2027-01-01", 0.5)]),
        );
        assert_eq!(
            a.wallets
                .detail
                .history
                .points(Range::All)
                .last()
                .unwrap()
                .qty,
            0.5
        );
        assert!(a.pending.is_empty());
    }

    #[test]
    fn recent_ranges_reuse_only_the_current_utc_bucket() {
        let mut a = new_wallet();
        let at = a.wallets.detail.history.at;
        emit(&mut a, "month", json!([row("2018-03-01", 0.25)]));
        choose_at(&mut a, Range::H24, at + 3600);
        assert_eq!(a.sent.last().unwrap().1["end"], "2026-12-13T15:11:40Z");
        emit(&mut a, "hour", json!([row("2026-12-13T15:00:00Z", 0.25)]));
        choose_at(&mut a, Range::H24, at + 3700);
        assert!(a.pending.is_empty());
        choose_at(&mut a, Range::D7, at + 3800);
        emit(&mut a, "day", json!([row("2026-12-13", 0.25)]));
        choose_at(&mut a, Range::D30, at + 3900);
        assert!(a.pending.is_empty());
        choose_at(&mut a, Range::H24, at + 86400);
        assert_eq!(a.sent.last().unwrap().1["end"], "2026-12-14T14:11:40Z");
        emit(&mut a, "hour", json!([row("2026-12-14T14:00:00Z", 0.5)]));
        choose_at(&mut a, Range::D7, at + 86400);
        let args = &a.sent.last().unwrap().1;
        assert_eq!(args["interval"], "day");
        assert_eq!(args["end"], "2026-12-14T14:11:40Z");
    }

    #[test]
    fn list_actions_never_relabel_another_wallets_rows_or_history() {
        for edit in [true, false] {
            let mut a = new_wallet();
            emit(&mut a, "month", json!([row("2026-12-01", 0.25)]));
            if edit {
                emit(&mut a, "day", json!([row("2026-12-01", 0.25)]));
            }
            a.wallets.detail.txs = detail::Read::Ready(vec![json!({"id":"private"})]);
            a.wallets.detail.tx_cursor = Some("old".into());
            a.wallets.detail.leave();
            a.route = Route("/connections".into());
            a.reads.get_mut("ui.overview.snapshot").unwrap().data["connections"][0]["id"] =
                json!("b");
            let sent = a.sent.len();
            if edit {
                detail::open_edit(&mut a, "b");
            } else {
                detail::open_remove(&mut a, "b");
            }
            assert!(
                a.sent[sent..]
                    .iter()
                    .all(|(k, _)| k != KIND && k != "ui.transactions.list")
            );
            assert!(a.wallets.detail.history.points(Range::All).is_empty());
            assert!(a.wallets.detail.txs.ready().is_none());
            assert!(a.wallets.detail.tx_cursor.is_none());
            // Even before the shell's list cleanup, the dialog target alone
            // must not count as a mounted wallet page.
            a.route = Route("/connections/b".into());
            let mut tx = rune::Tx::default();
            detail::poll(&mut a, &mut tx);
            detail::poll(&mut a, &mut tx);
            for kind in [KIND, "ui.transactions.list"] {
                assert_eq!(
                    a.sent[sent..]
                        .iter()
                        .filter(|(k, args)| k == kind && args["wallet"] == "b")
                        .count(),
                    1
                );
            }
            assert!(a.wallets.detail.history.points(Range::All).is_empty());
        }
    }

    #[test]
    fn a_refresh_cannot_retain_another_wallet_on_the_same_chain() {
        let mut a = new_wallet();
        emit(&mut a, "month", json!([row("2026-12-01", 0.25)]));
        emit(&mut a, "day", json!([row("2026-12-01", 0.25)]));
        load(&mut a);
        assert!(!a.wallets.detail.history.previous.is_empty());
        a.wallets.detail.wallet = "b".into();
        a.route = Route("/connections/b".into());
        a.reads.get_mut("ui.overview.snapshot").unwrap().data["connections"][0]["id"] = json!("b");
        load(&mut a);
        assert!(a.wallets.detail.history.previous.is_empty());
    }

    #[test]
    fn expired_ranges_keep_their_own_chart_through_failure_and_retry() {
        for (range, interval, stamp, step) in [
            (Range::H24, "hour", "2026-12-13T14:00:00Z", 3600),
            (Range::D7, "day", "2026-12-13", 86_400),
            (Range::D30, "day", "2026-12-13", 86_400),
        ] {
            let mut a = new_wallet();
            emit(&mut a, "month", json!([row("2020-03-01", 1.)]));
            choose(&mut a, range);
            emit(&mut a, interval, json!([row(stamp, 0.25)]));
            let options = a.wallets.detail.history.options(range);
            let next = a.wallets.detail.history.at + step;
            let retained = |a: &App| {
                let h = &a.wallets.detail.history;
                assert_eq!(
                    h.points(range).first().map(|p| p.qty),
                    Some(0.25),
                    "{range:?}"
                );
                assert_eq!(h.options(range), options);
            };
            choose_at(&mut a, range, next);
            retained(&a);
            drop_answers(&mut a);
            let id = a.pending.keys().next().unwrap().clone();
            crate::app::tests::answer_error(
                &mut a,
                &id,
                json!({"code":"failed","message":"Failed","retryable":true}),
            );
            a.pump();
            retained(&a);
            assert!(matches!(
                a.wallets.detail.history.failure,
                Some(Failure::Read)
            ));
            choose_at(&mut a, range, next);
            retained(&a);
            assert!(a.wallets.detail.history.failed());
            assert_eq!(a.sent.last().unwrap().1["interval"], interval);
            emit(&mut a, interval, json!([row(stamp, 0.5)]));
            let h = &a.wallets.detail.history;
            assert_eq!(h.points(range)[0].qty, 0.5);
            assert!(!h.failed() && h.previous.is_empty());
        }
    }

    #[test]
    fn failed_daily_history_survives_other_ranges_until_a_daily_read_succeeds() {
        let mut a = new_wallet();
        emit(&mut a, "month", json!([row("2020-03-01", 1.)]));
        choose(&mut a, Range::D7);
        emit(&mut a, "day", json!([row("2026-12-13", 0.25)]));
        let tomorrow = a.wallets.detail.history.at + 86_400;
        choose_at(&mut a, Range::D7, tomorrow);
        for other in [Range::All, Range::H24] {
            // Switching to 30 days keeps the same pending daily read.
            if other == Range::All {
                choose(&mut a, Range::D30);
                assert_eq!(a.sent.iter().filter(|(k, _)| k == KIND).count(), 3);
            }
            emit(&mut a, "day", json!([{"asset":"BTC","quantity":"bad"}]));
            assert!(a.wallets.detail.history.failed());
            choose(&mut a, other);
            if other == Range::H24 {
                emit(&mut a, "hour", json!([row("2026-12-14T14:00:00Z", 0.75)]));
            }
            let h = &a.wallets.detail.history;
            assert!(!h.failed() && !h.loading());
            assert_eq!(
                h.points(other)[0].qty,
                if other == Range::All { 1. } else { 0.75 }
            );
            choose(&mut a, Range::D7);
            let h = &a.wallets.detail.history;
            assert_eq!(h.points(Range::D7).first().map(|p| p.qty), Some(0.25));
            assert!(h.failed() && h.loading());
            assert_eq!(a.sent.last().unwrap().1["interval"], "day");
        }
        choose(&mut a, Range::D30);
        emit(&mut a, "day", json!([row("2026-12-14", 0.5)]));
        choose(&mut a, Range::D7);
        let h = &a.wallets.detail.history;
        assert_eq!(h.points(Range::D7)[0].qty, 0.5);
        assert!(!h.failed() && !h.loading());
    }

    #[test]
    fn failed_daily_history_survives_a_month_change_or_book_refresh() {
        for book_refresh in [false, true] {
            let mut a = new_wallet();
            emit(&mut a, "month", json!([row("2020-03-01", 1.)]));
            choose(&mut a, Range::D7);
            emit(&mut a, "day", json!([row("2026-12-13", 0.25)]));
            let january = Day::parse("2027-01-01").unwrap().epoch_days() * 86_400;
            let months = json!([row("2020-03-01", 1.)]);
            if book_refresh {
                load(&mut a);
                a.wallets.detail.history.at = january;
                emit(&mut a, "month", months.clone());
            } else {
                choose_at(&mut a, Range::D7, january);
            }
            emit(&mut a, "day", json!([{"asset":"BTC","quantity":"bad"}]));
            choose(&mut a, Range::All);
            assert!(
                a.wallets
                    .detail
                    .history
                    .options(Range::All)
                    .contains(&Range::D7)
            );
            choose(&mut a, Range::D7);
            let stale = |a: &App| {
                let h = &a.wallets.detail.history;
                assert_eq!(h.points(Range::D7).first().map(|p| p.qty), Some(0.25));
                assert!(h.failed() && h.loading());
            };
            stale(&a);
            if !book_refresh {
                emit(&mut a, "month", months);
                stale(&a);
            }
            emit(&mut a, "day", json!([row("2027-01-01", 0.5)]));
            let h = &a.wallets.detail.history;
            assert!(!h.failed() && !h.loading());
            assert_eq!(h.points(Range::D7)[0].qty, 0.5);
        }
    }

    #[test]
    fn a_failed_refinement_stays_visible_through_retry_until_success() {
        let mut a = new_wallet();
        emit(&mut a, "month", json!([row("2026-12-01", 0.25)]));
        emit(&mut a, "day", json!([row("2026-12-01", 0.25)]));
        let tomorrow = a.wallets.detail.history.at + 86_400;
        choose_at(&mut a, Range::All, tomorrow);
        drop_answers(&mut a);
        let id = a.pending.keys().next().unwrap().clone();
        crate::app::tests::answer_error(
            &mut a,
            &id,
            json!({"code":"failed","message":"Failed","retryable":true}),
        );
        a.pump();
        assert!(a.wallets.detail.history.failed());
        assert!(!a.wallets.detail.history.points(Range::All).is_empty());
        choose_at(&mut a, Range::All, tomorrow);
        assert!(a.wallets.detail.history.failed());
        emit(&mut a, "day", json!([row("2026-12-01", 0.5)]));
        assert!(!a.wallets.detail.history.failed());
    }

    #[test]
    fn a_failed_refresh_keeps_the_chart_and_options_until_recovery_or_a_hold() {
        let mut a = new_wallet();
        let at = a.wallets.detail.history.at;
        emit(&mut a, "month", json!([row("2026-12-01", 0.25)]));
        emit(&mut a, "day", json!([row("2026-12-01", 0.25)]));
        choose(&mut a, Range::D7);
        let options = a.wallets.detail.history.options(Range::D7);
        let stale = |a: &App| {
            let h = &a.wallets.detail.history;
            assert!(matches!(h.failure, Some(Failure::Read)));
            assert_eq!(h.points(Range::D7)[0].qty, 0.25);
            assert_eq!(h.options(Range::D7), options);
        };
        let fail = |a: &mut App, code: &str| {
            drop_answers(a);
            let id = a.pending.keys().next().unwrap().clone();
            crate::app::tests::answer_error(
                a,
                &id,
                json!({"code":code,"message":"Failed","retryable":true}),
            );
            a.pump();
        };
        load(&mut a);
        a.wallets.detail.history.at = at;
        fail(&mut a, "failed");
        stale(&a);
        choose(&mut a, Range::D7);
        assert_eq!(a.sent.last().unwrap().1["interval"], "month");
        stale(&a);
        emit(&mut a, "month", json!([row("2026-12-01", 0.5)]));
        emit(&mut a, "day", json!([{"asset":"BTC","quantity":"bad"}]));
        stale(&a);
        load(&mut a);
        a.wallets.detail.history.at = at;
        stale(&a);
        emit(&mut a, "month", json!([row("2026-12-01", 0.5)]));
        stale(&a);
        emit(&mut a, "day", json!([row("2026-12-01", 0.5)]));
        assert!(!a.wallets.detail.history.failed());
        assert_eq!(a.wallets.detail.history.points(Range::D7)[0].qty, 0.5);
        load(&mut a);
        fail(&mut a, "loan_return_unresolved");
        let h = &a.wallets.detail.history;
        assert!(matches!(h.failure, Some(Failure::Collateral)));
        assert!(h.previous.is_empty());
        assert!(h.points(Range::D7).is_empty());
    }

    #[test]
    fn refresh_keeps_the_committed_chart_until_its_replacement_is_ready() {
        let mut a = new_wallet();
        let at = a.wallets.detail.history.at;
        emit(&mut a, "month", json!([row("2026-12-01", 0.25)]));
        emit(&mut a, "day", json!([row("2026-12-01", 0.25)]));
        choose(&mut a, Range::D7);
        let options = a.wallets.detail.history.options(Range::D7);
        a.book_generation += 1;
        a.wallets.detail.generation = a.book_generation;
        load(&mut a);
        a.wallets.detail.history.at = at;
        assert_eq!(a.wallets.detail.history.points(Range::D7)[0].qty, 0.25);
        assert_eq!(a.wallets.detail.history.options(Range::D7), options);
        choose(&mut a, Range::D7);
        assert_eq!(a.pending.len(), 1);
        emit(&mut a, "month", json!([row("2026-12-01", 0.5)]));
        assert_eq!(a.wallets.detail.history.points(Range::D7)[0].qty, 0.25);
        emit(&mut a, "day", json!([row("2026-12-01", 0.5)]));
        assert_eq!(a.wallets.detail.history.points(Range::D7)[0].qty, 0.5);
        assert!(!a.wallets.detail.history.loading());
    }

    #[test]
    fn first_booking_refines_to_hours_without_extending_before_it() {
        let mut a = new_wallet();
        assert_eq!(a.sent.last().unwrap().1["interval"], "month");
        emit(&mut a, "month", json!([row("2026-12-01", 0.125)]));
        let daily = &a.sent.last().unwrap().1;
        assert_eq!(daily["interval"], "day");
        assert_eq!(daily["start"], "2026-09-12T00:00:00Z");
        assert!(daily.get("asset").is_none());
        emit(&mut a, "day", json!([row("2026-12-13", 0.125)]));
        let hourly = &a.sent.last().unwrap().1;
        assert_eq!(hourly["interval"], "hour");
        assert!(hourly.get("asset").is_none());
        assert_eq!(hourly["start"], "2026-12-12T14:00:00Z");
        emit(&mut a, "hour", json!([row("2026-12-13T14:00:00Z", 0.125)]));
        assert!(has_history(&a));
        let h = &a.wallets.detail.history;
        assert_eq!(h.options(Range::All), vec![Range::All]);
        assert_eq!(h.points(Range::All).len(), 1);
        assert_eq!(h.points(Range::All)[0].hour, 14);
        assert_eq!(h.points(Range::All)[0].qty, 0.125);
        assert_eq!(h.points(Range::All)[0].value, None);
        assert!(!h.loading());
        assert!(a.pending.is_empty());
        assert_eq!(a.sent.iter().filter(|(k, _)| k == KIND).count(), 3);
    }

    #[test]
    fn returning_to_the_same_account_retries_an_interrupted_refinement_once() {
        let mut a = new_wallet();
        emit(&mut a, "month", json!([row("2026-12-01", 0.125)]));
        assert!(a.wallets.detail.history.loading());
        a.wallets.detail.leave();
        a.route = Route("/connections".into());
        emit(&mut a, "day", json!([row("2026-12-13", 99.)]));
        assert!(!a.wallets.detail.history.failed());
        assert!(a.wallets.detail.history.days.is_none());
        a.route = Route("/connections/w".into());
        assert!(resume(&mut a));
        assert!(!resume(&mut a));
        assert_eq!(a.sent.last().unwrap().1["interval"], "month");
        emit(&mut a, "month", json!([]));
        assert!(!has_history(&a));
        a.wallets.detail.leave();
        assert!(!resume(&mut a));
    }

    #[test]
    fn a_funded_week_uses_days_across_the_month_boundary() {
        let mut a = new_wallet();
        emit(
            &mut a,
            "month",
            json!([row("2026-11-01", 0.5), row("2026-12-01", 0.1)]),
        );
        emit(
            &mut a,
            "day",
            json!([row("2026-11-30", 0.5), row("2026-12-13", 0.1)]),
        );
        let h = &a.wallets.detail.history;
        let pts = h.points(Range::All);
        assert_eq!(pts.len(), 14);
        assert_eq!(pts[0].interval, Interval::Day);
        assert_eq!(pts[0].qty, 0.5);
        assert_eq!(pts[1].qty, 0.);
        assert_eq!(pts[13].qty, 0.1);
        assert_eq!(
            h.options(Range::All),
            vec![Range::H24, Range::D7, Range::All]
        );
        assert!(a.pending.is_empty());
        choose(&mut a, Range::D7);
        assert!(!a.wallets.detail.history.loading());
        choose(&mut a, Range::H24);
        assert!(a.wallets.detail.history.loading());
        choose(&mut a, Range::All);
        emit(&mut a, "hour", json!([row("2026-12-13T14:00:00Z", 99.)]));
        assert!(a.wallets.detail.history.hours.is_none());
        assert_eq!(a.wallets.detail.history.points(Range::All).len(), 14);
    }

    #[test]
    fn flat_recent_year_starts_with_full_history_and_keeps_manual_ranges() {
        let mut a = new_wallet();
        let mut months = vec![row("2025-11-01", 0.25), row("2025-12-01", 0.125)];
        months.extend((1..=12).map(|m| row(&format!("2026-{m:02}-01"), 0.125)));
        emit(&mut a, "month", json!(months));
        assert_eq!(a.wallets.detail.range, Range::All);
        choose(&mut a, Range::Y1);
        assert_eq!(a.wallets.detail.range, Range::Y1);
    }

    #[test]
    fn a_refresh_that_removes_older_bookings_resets_an_unavailable_range() {
        let mut a = new_wallet();
        emit(&mut a, "month", json!([row("2020-03-01", 0.25)]));
        choose(&mut a, Range::Y3);
        load(&mut a);
        emit(&mut a, "month", json!([]));
        assert_eq!(a.wallets.detail.range, Range::All);
        assert!(!has_history(&a));
        assert!(a.pending.is_empty());
    }

    #[test]
    fn older_wallets_load_once_then_reuse_each_local_window() {
        let mut a = new_wallet();
        emit(
            &mut a,
            "month",
            json!([row("2018-03-01", 0.25), row("2026-12-01", 0.225)]),
        );
        let d = &a.wallets.detail;
        assert_eq!(d.range, Range::Y1);
        assert_eq!(d.history.options(d.range), Range::ALL);
        assert!(a.pending.is_empty());
        choose(&mut a, Range::D30);
        assert_eq!(a.sent.last().unwrap().1["asset"], "BTC");
        emit(&mut a, "day", json!([row("2026-12-13", 0.225)]));
        choose(&mut a, Range::All);
        choose(&mut a, Range::D7);
        assert!(a.pending.is_empty());
        assert_eq!(a.sent.iter().filter(|(k, _)| k == KIND).count(), 2);
    }

    #[test]
    fn reject_other_intervals_and_late_series_after_wallet_or_book_switch() {
        for case in ["interval", "generation", "route", "account"] {
            let mut a = new_wallet();
            let interval = match case {
                "generation" => {
                    a.book_generation += 1;
                    "month"
                }
                "route" => {
                    a.route = Route("/connections/other".into());
                    "month"
                }
                "account" => {
                    a.wallets.detail.wallet = "other".into();
                    "month"
                }
                _ => "day",
            };
            emit(&mut a, interval, json!([row("2026-12-01", 0.75)]));
            let h = &a.wallets.detail.history;
            assert!(h.points(Range::All).is_empty());
            assert!(a.pending.is_empty());
        }
    }

    #[test]
    fn non_bitcoin_holdings_cannot_start_or_price_the_chart() {
        let mut a = new_wallet();
        let other =
            json!({"asset":"ETH","period_start":"2020-01-01","quantity":100,"market_value":20000});
        emit(&mut a, "month", json!([other]));
        assert!(!has_history(&a));
        assert!(a.pending.is_empty());

        let mut a = new_wallet();
        emit(&mut a, "month", json!([other, row("2026-12-01", 0.125)]));
        assert!(a.sent.last().unwrap().1.get("asset").is_none());
        emit(
            &mut a,
            "day",
            json!([
                {"asset":"USDT","period_start":"2026-12-01","quantity":42,"market_value":42},
                {"asset":"BTC","period_start":"2026-12-12","quantity":0.125,"market_value":9000},
                {"asset":"WBTC","period_start":"2026-12-12","quantity":1,"market_value":72000},
                {"asset":"LBTC","period_start":"2026-12-12","quantity":1,"market_value":72000},
                {"asset":"ETH","period_start":"2026-12-13","quantity":10,"market_value":20000}
            ]),
        );
        let pts = a.wallets.detail.history.points(Range::All);
        assert_eq!(pts.len(), 2);
        assert_eq!((pts[0].qty, pts[0].value), (0.125, Some(9000.)));
        assert_eq!((pts[1].qty, pts[1].value), (0., Some(0.)));
    }

    #[test]
    fn truncated_history_omits_split_bucket_and_preserves_unpriced_balances() {
        let at = Day {
            y: 2026,
            m: 12,
            d: 13,
        }
        .epoch_days()
            * 86_400;
        let data = json!({"summary":{"truncated":true},"rows":[
            row("2026-12-11",0.8),row("2026-12-12",0.25),
            {"asset":"LBTC","period_start":"2026-12-12","quantity":0.5,"market_value":1000},
            row("2026-12-13",0.4)
        ]});
        let s = Series::parse(&data, Interval::Day, at, false).unwrap();
        assert!(s.truncated);
        assert_eq!(s.points.len(), 2);
        assert_eq!(s.points[0].qty, 0.75);
        assert_eq!(s.points[0].value, None);
        for bad in [
            row("2026-02-31", 0.1),
            row("2026-00-12", 0.4),
            json!({"period_start":"2026-12-13","asset":"BTC","quantity":"NaN"}),
        ] {
            assert!(Series::parse(&json!({"rows":[bad]}), Interval::Day, at, false).is_none());
        }
    }
}
