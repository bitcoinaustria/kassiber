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
        let today = Day::from_epoch_days(now.div_euclid(86_400));
        let end = interval.index(today, now.rem_euclid(86_400) as u32 / 3600);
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
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Failure {
    Collateral,
    Read,
}

#[derive(Default)]
pub(in crate::wallets::detail) struct History {
    months: Option<Series>,
    days: Option<Series>,
    hours: Option<Series>,
    pending: Option<(Interval, Ticket)>,
    at: i64,
    workspace: bool,
    bitcoin: bool,
    pub(super) failure: Option<Failure>,
    initial: bool,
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
        match range {
            Range::H24 => Interval::Hour,
            Range::D7 | Range::D30 => Interval::Day,
            Range::All
                if self.workspace
                    && self
                        .months
                        .as_ref()
                        .is_some_and(|s| !s.truncated && (1..=3).contains(&s.points.len())) =>
            {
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

    pub(super) fn points(&self, range: Range) -> &[Point] {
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

    pub(super) fn options(&self) -> Vec<Range> {
        let all = self.points(Range::All);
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
            if self.bitcoin
                && self
                    .months
                    .as_ref()
                    .and_then(|s| s.points.first())
                    .is_some_and(|p| (p.date.y, p.date.m) < (first_day.y, first_day.m))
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
    d.history = History {
        at: now_secs() as i64,
        workspace,
        bitcoin,
        initial: (d.history.at == 0 || d.history.interrupted) && d.range == Range::All,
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
    let h = &mut a.wallets.detail.history;
    h.pending = Some((interval, t));
    h.failure = None;
}

pub(super) fn choose(a: &mut App, range: Range) {
    let d = &mut a.wallets.detail;
    d.range = range;
    d.hist_hover = None;
    let h = &mut d.history;
    let want = h.interval(range);
    if h.pending
        .as_ref()
        .is_some_and(|(interval, _)| *interval == want)
    {
        return;
    }
    h.pending = None;
    h.failure = None;
    if h.series(want).is_none() {
        request(a, want);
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
    let current = d.generation == a.book_generation && route_id(a).as_deref() == Some(&d.wallet);
    let d = &mut a.wallets.detail;
    let h = &mut d.history;
    h.pending = None;
    if !current
        || r.kind != KIND
        || r.error.is_some()
        || r.data["filters"]["wallet"] != d.wallet
        || r.data["filters"]["interval"] != interval.name()
    {
        h.failure = Some(
            if current && r.error.is_some() && r.error_detail["code"] == "loan_return_unresolved" {
                Failure::Collateral
            } else {
                Failure::Read
            },
        );
        return;
    }
    let Some(series) = Series::parse(&r.data, interval, h.at, h.bitcoin) else {
        h.failure = Some(Failure::Read);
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
    if d.range != Range::All && !h.options().contains(&d.range) {
        d.range = Range::All;
    }
    d.hist_hover = None;
    let want = h.interval(d.range);
    if h.series(want).is_none() {
        request(a, want);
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
        assert_eq!(hourly["start"], "2026-12-12T14:00:00Z");
        emit(&mut a, "hour", json!([row("2026-12-13T14:00:00Z", 0.125)]));
        assert!(has_history(&a));
        let h = &a.wallets.detail.history;
        assert_eq!(h.options(), vec![Range::All]);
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
        assert_eq!(h.options(), vec![Range::H24, Range::D7, Range::All]);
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
        assert_eq!(d.history.options(), Range::ALL);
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
