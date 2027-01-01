//! What the Reports screen reads out of `ui.reports.capital_gains` (components/reports/
//! reportModel.ts) plus the page's readiness and provisional checks (routes/Reports.tsx). Every
//! figure comes from the daemon; this module only picks and labels them, in the UI language
//! (the `reports` namespace).

use serde_json::Value;

use crate::format;
use crate::i18n::{t, tc, tr};

/// The two journal breakdowns. Country forms are separate annual projections.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    At,
    Generic,
}

pub fn region(code: &str) -> Region {
    if code.trim().eq_ignore_ascii_case("AT") {
        Region::At
    } else {
        Region::Generic
    }
}

/// `methodLabel`: the book's gains algorithm as the report used it, never substituted.
pub fn method_label(method: &str) -> String {
    match method.to_lowercase().as_str() {
        "fifo" => t("reports:method.fifo"),
        "lifo" => t("reports:method.lifo"),
        "hifo" => t("reports:method.hifo"),
        "lofo" => t("reports:method.lofo"),
        "moving_average" => t("reports:method.movingAverage"),
        "moving_average_at" => t("reports:method.movingAverageAt"),
        "uk_share_matching"
        | "jp_total_average"
        | "jp_moving_average"
        | "moving_average_fifo_period" => crate::reports::books::model::method_label(method),
        _ if method.is_empty() => "—".into(),
        _ => method.to_uppercase(),
    }
}

/// The method's short name for a stat tile's line ("By FIFO"); the Rules card keeps the long one.
pub fn method_short(method: &str) -> String {
    match method.to_lowercase().as_str() {
        "moving_average" => t("reports:methodShort.movingAverage"),
        "moving_average_at" => t("reports:methodShort.movingAverageAt"),
        _ if method.is_empty() => t("reports:methodShort.notSet"),
        m => tr(
            "reports:methodShort.other",
            &[("method", &m.to_uppercase())],
        ),
    }
}

/// One `breakdown` bucket of the report.
#[derive(Clone, Debug, Default)]
pub struct Bucket {
    pub key: String,
    pub row_count: f64,
    pub transaction_count: usize,
    pub transaction_ids: Vec<String>,
    pub proceeds: f64,
    pub cost: f64,
    pub income: f64,
    pub gain: f64,
}

/// A filing field (`kennzahlRows`).
#[derive(Clone, Debug, Default)]
pub struct Field {
    pub code: String,
    pub label: String,
    pub form: String,
    pub amount: Option<f64>,
    pub amount_cents: Option<i64>,
    pub row_count: f64,
}

/// The parts of `ui.reports.capital_gains` the page reads.
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub year: i32,
    pub available_years: Vec<i32>,
    pub jurisdiction: String,
    pub fiat: String,
    pub method: String,
    pub long_term_days: Option<f64>,
    pub row_count: f64,
    pub proceeds: f64,
    pub cost: f64,
    pub gain: f64,
    pub income: f64,
    pub breakdown: Vec<Bucket>,
    pub fields: Vec<Field>,
    pub country_figures: Value,
    /// Customer payments and refunds of the year, absent without any.
    pub customers: Value,
    pub e1kv_applies: Option<bool>,
    pub tax_rate: Option<String>,
    /// `indicativeTax` present: (estimated cents or None, progressive cents sum, notes).
    pub tax: Option<(Option<f64>, f64, Vec<String>)>,
    pub needs_journals: bool,
    pub quarantines: f64,
    /// `taxYear`: the book's own tax year (first day `MM-DD`, zone) when the core cuts it
    /// itself (docs/reference/tax.md "Tax years"): a start other than 1 January, or a calendar
    /// year in a zone the book chose. None for a book on its country's calendar year.
    pub tax_year: Option<((u32, u32), String)>,
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or("").to_owned()
}

// This reply carries English notes without codes. Translate only an exact
// match, keeping new or changed qualifications visible verbatim.
fn tax_note(note: &str) -> String {
    use crate::i18n::{Lang, t_in};
    [
        "reports:rules.estimate",
        "reports:rules.netting",
        "reports:rules.withholding",
        "reports:rules.option2022",
        "reports:rules.progressive",
    ]
    .into_iter()
    .find(|key| t_in(key, Lang::En) == note)
    .map(t)
    .unwrap_or_else(|| note.to_owned())
}

fn tax_year_start(data: &Value) -> Option<(u32, u32)> {
    let start = data["taxYear"]["taxYearStart"].as_str()?;
    let month = start.get(0..2)?.parse().ok()?;
    let day = start.get(3..5)?.parse().ok()?;
    ((1..=12).contains(&month) && (1..=31).contains(&day)).then_some((month, day))
}

fn year_label(year: i32, start: Option<(u32, u32)>) -> String {
    if start.is_some_and(|date| date != (1, 1)) {
        format!("{year}-{:02}", (year + 1).rem_euclid(100))
    } else {
        year.to_string()
    }
}

/// The title bar needs the same period without parsing the report tables again.
pub(super) fn period_label(data: &Value, year: i32) -> String {
    year_label(year, tax_year_start(data))
}

impl Report {
    pub fn parse(d: &Value) -> Report {
        let tax = d.get("indicativeTax").filter(|t| t.is_object()).map(|t| {
            let est = t["estimatedTaxEurCents"].as_f64();
            let prog: f64 = t["progressiveRateAmountsEurCents"]
                .as_object()
                .map(|m| m.values().map(num).sum())
                .unwrap_or(0.0);
            let notes = t["notes"]
                .as_array()
                .map(|a| a.iter().filter_map(|n| n.as_str().map(tax_note)).collect())
                .unwrap_or_default();
            (est, prog, notes)
        });
        Report {
            tax_year: tax_year_start(d).map(|date| {
                (
                    date,
                    d["taxYear"]["timezone"]
                        .as_str()
                        .unwrap_or("UTC")
                        .to_owned(),
                )
            }),
            year: d["year"].as_i64().unwrap_or(0) as i32,
            available_years: d["availableYears"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|y| y.as_i64().map(|y| y as i32))
                        .collect()
                })
                .unwrap_or_default(),
            jurisdiction: s(&d["jurisdictionCode"]),
            country_figures: d["countryFigures"].clone(),
            customers: d["customers"].clone(),
            fiat: d["fiatCurrency"].as_str().unwrap_or("EUR").to_uppercase(),
            method: s(&d["method"]),
            long_term_days: d["longTermDays"].as_f64(),
            row_count: num(&d["totals"]["rowCount"]),
            proceeds: num(&d["totals"]["proceedsEur"]),
            cost: num(&d["totals"]["costEur"]),
            gain: num(&d["totals"]["gainLossEur"]),
            income: num(&d["totals"]["incomeEur"]),
            breakdown: d["breakdown"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|b| Bucket {
                            key: s(&b["key"]),
                            row_count: num(&b["rowCount"]),
                            transaction_count: b["transactionCount"].as_u64().unwrap_or(0) as usize,
                            transaction_ids: b["transactionIds"]
                                .as_array()
                                .map(|x| {
                                    x.iter()
                                        .filter_map(|i| i.as_str().map(str::to_owned))
                                        .collect()
                                })
                                .unwrap_or_default(),
                            proceeds: num(&b["proceedsEur"]),
                            cost: num(&b["costEur"]),
                            income: num(&b["incomeEur"]),
                            gain: num(&b["gainLossEur"]),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            fields: d["kennzahlRows"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|f| Field {
                            code: f["code"]
                                .as_str()
                                .map(str::to_owned)
                                .unwrap_or_else(|| f["code"].to_string()),
                            label: s(&f["label"]),
                            form: s(&f["form"]),
                            amount: f["amount"].as_f64(),
                            amount_cents: f["amountEurCents"].as_i64(),
                            row_count: num(&f["rowCount"]),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            e1kv_applies: d["e1kvApplies"].as_bool(),
            tax_rate: d["indicativeTax"]["rate"].as_str().map(str::to_owned),
            tax,
            needs_journals: d["status"]["needsJournals"].as_bool().unwrap_or(false),
            quarantines: num(&d["status"]["quarantines"]),
        }
    }

    pub fn region(&self) -> Region {
        region(&self.jurisdiction)
    }

    pub fn by_term(&self) -> bool {
        use crate::reports::books::model::{LongTerm, country};
        !country(&self.jurisdiction).is_some_and(|c| matches!(c.long_term, LongTerm::Never))
    }

    /// The rules row's region: the book's country by its registry name, `Generic` for the
    /// generic book or a code the copy doesn't know.
    pub fn region_name(&self) -> String {
        let code = self.jurisdiction.trim().to_lowercase();
        match crate::reports::books::model::country(&code) {
            Some(c) if c.code != "generic" => crate::reports::books::model::region_label(c.code),
            _ => t("reports:rules.generic"),
        }
    }

    /// Keep the actual method visible even if it differs from the country's default.
    pub fn rules_summary(&self) -> String {
        let method = match self.method.to_ascii_lowercase().as_str() {
            "moving_average_at" => t("reports:rules.altNeuMethod"),
            "moving_average" | "jp_moving_average" => t("onboarding:books.method.MOVING_AVERAGE"),
            "moving_average_fifo_period" => t("reports:rules.fifoPeriod"),
            "uk_share_matching" => t("reports:rules.shareMatching"),
            "jp_total_average" => t("reports:rules.totalAverage"),
            "" => return self.region_name(),
            _ => self.method.to_uppercase(),
        };
        format!("{} · {method}", self.region_name())
    }

    /// The rules rows' holding period: (label, value), None when the report states none. The
    /// registry's kind decides: a country without a long-term rate (the core's `longTermDays`
    /// is then its never sentinel, `i64::MAX`), one that counts to the anniversary of the
    /// acquisition (sent as 365), or the book's own day count.
    pub fn holding_rule(&self) -> Option<(String, String)> {
        use crate::reports::books::model::{self as registry, LongTerm};
        let kind = registry::country(&self.jurisdiction).map(|c| c.long_term);
        let days = self.long_term_days;
        match kind {
            Some(LongTerm::Never) => {
                Some((t("reports:rules.longTerm"), t("reports:rules.noLongTerm")))
            }
            Some(LongTerm::MoreThanOneYear) => Some((
                t("reports:rules.longTerm"),
                t("reports:rules.moreThanOneYear"),
            )),
            _ => match days? {
                // Past any holding period a book can choose: the never sentinel.
                d if d >= LONG_TERM_NEVER_FROM => {
                    Some((t("reports:rules.longTerm"), t("reports:rules.noLongTerm")))
                }
                d => Some((
                    t("reports:rules.longTermAfter"),
                    tc("reports:rules.days", d.max(0.0) as usize, &[]),
                )),
            },
        }
    }

    fn bucket(&self, key: &str) -> Option<&Bucket> {
        self.breakdown.iter().find(|b| b.key == key)
    }

    /// The part of the gain from tax-free Altbestand.
    pub fn tax_free_gain(&self) -> f64 {
        self.bucket("tax_free").map(|b| b.gain).unwrap_or(0.0)
    }

    /// `reportE1kvApplies`.
    pub fn e1kv_applies(&self) -> bool {
        self.region() == Region::At && self.e1kv_applies != Some(false)
    }

    /// `reportUnassignedRows`.
    pub fn unassigned_rows(&self) -> f64 {
        self.bucket("unassigned")
            .map(|b| b.row_count)
            .unwrap_or(0.0)
    }

    /// `reportTaxFieldRows`: the book's filing fields, or the Austrian ones awaiting figures.
    pub fn tax_field_rows(&self) -> Vec<Field> {
        if !self.fields.is_empty() {
            return self.fields.clone();
        }
        if self.region() != Region::At {
            return vec![];
        }
        let e1kv = self.e1kv_applies();
        AUSTRIAN_FIELDS
            .iter()
            .filter(|(_, form, _)| e1kv || *form != "E 1kv")
            .map(|(code, form, _)| Field {
                code: (*code).into(),
                label: field_label(code),
                form: (*form).into(),
                amount: None,
                amount_cents: None,
                row_count: 0.0,
            })
            .collect()
    }

    /// The book's own tax-year start when it isn't 1 January.
    fn offset_start(&self) -> Option<(u32, u32)> {
        self.tax_year
            .as_ref()
            .map(|(start, _)| *start)
            .filter(|start| *start != (1, 1))
    }

    /// A year's name in the picker: `2025`, or `2025-26` for a book whose tax year doesn't
    /// start on 1 January (named by its first day's year).
    pub fn year_label(&self, y: i32) -> String {
        year_label(y, self.offset_start())
    }

    /// The trigger's period: `1 Jan – 31 Dec 2025`, or the book's own year
    /// (`1 Jul 2025 – 30 Jun 2026`).
    pub fn period_of(&self, y: i32) -> String {
        let Some((m, d)) = self.offset_start() else {
            return period(y);
        };
        let first = crate::format::Day { y, m, d };
        let last = crate::format::Day::from_epoch_days(
            crate::format::Day { y: y + 1, m, d }.epoch_days() - 1,
        );
        tr(
            "reports:date.range",
            &[
                ("start", &day_month_year(first)),
                ("end", &day_month_year(last)),
            ],
        )
    }

    /// The rules row's tax year: the book's own (start and zone) when the core sends it, else
    /// the registry's for the country.
    pub fn tax_year_rule(&self) -> String {
        match &self.tax_year {
            Some(((1, 1), zone)) => tr("reports:taxYear.calendar", &[("zone", zone)]),
            Some(((m, d), zone)) => tr(
                "reports:taxYear.starts",
                &[("start", &day_month(*m, *d)), ("zone", zone)],
            ),
            None => describe_tax_year(&self.jurisdiction),
        }
    }

    /// The zone and first day the core cuts the book's years in (`tax_years::Cut`): the book's
    /// own `taxYear` when sent, else the country's calendar year in its registry zone (UTC for
    /// the generic book, whose years are its timestamps' years).
    fn year_cut(&self) -> (String, (u32, u32)) {
        match &self.tax_year {
            Some((start, zone)) => (zone.clone(), *start),
            None => (
                crate::reports::books::model::country(&self.jurisdiction)
                    .map(|c| c.timezone)
                    .unwrap_or("UTC")
                    .to_owned(),
                (1, 1),
            ),
        }
    }

    /// `transactionsHref`: exactly the given transactions, else the book's tax year `year` by
    /// its own bounds in its zone (a fiscal year is not the calendar year the Transactions
    /// period names). The calendar year only when the zone has no calendar here.
    pub fn transactions_href(&self, year: i32, ids: &[String]) -> String {
        if !ids.is_empty() {
            return format!("/transactions?period={year}&txids={}", ids.join("%2C"));
        }
        let (zone, start) = self.year_cut();
        match crate::tax_calendar::tax_year_window(&zone, start, year) {
            Some((since, until)) => format!(
                "/transactions?period=all&since={}&until={}&zone={}",
                encode(&since),
                encode(&until),
                encode(&zone)
            ),
            None => format!("/transactions?period={year}"),
        }
    }

    /// The book's current tax year, the only one a planned sale can still join.
    pub fn current_year(&self) -> i32 {
        self.year_at(crate::format::now_secs())
    }

    /// The tax year of an instant (seconds since 1970) in the zone the core cuts years in: on
    /// New Year's Eve an Austrian book is a year ahead of UTC for an hour.
    fn year_at(&self, secs: f64) -> i32 {
        use crate::format::Day;
        let (zone, start) = self.year_cut();
        let (days, rest) = ((secs / 86_400.0).floor(), secs.rem_euclid(86_400.0) as u32);
        let utc = Day::from_epoch_days(days as i64);
        let (hours, minutes, seconds) = (rest / 3600, rest / 60 % 60, rest % 60);
        let instant = format!("{}T{hours:02}:{minutes:02}:{seconds:02}Z", utc.iso());
        let day = crate::tax_calendar::local_day(&zone, &instant)
            .and_then(|day| Day::parse(&day))
            .unwrap_or(utc);
        crate::reports::books::settings_model::year_containing(start, day)
            .0
            .y
    }

    /// The years the picker lists: the report's, the shown and the current one, newest first.
    pub fn years(&self, effective: i32) -> Vec<i32> {
        let mut v: Vec<i32> = if self.available_years.is_empty() {
            vec![effective]
        } else {
            self.available_years.clone()
        };
        v.extend([effective, self.current_year()]);
        v.sort_by(|a, b| b.cmp(a));
        v.dedup();
        v
    }
}

/// `AUSTRIAN_FIELD_COPY`: (code, form, note key); the label is `reports:field.<code>`.
pub const AUSTRIAN_FIELDS: [(&str, &str, Option<&str>); 4] = [
    ("172", "E 1kv", None),
    ("174", "E 1kv", None),
    ("176", "E 1kv", None),
    ("801", "E 1", Some("reports:field.801Note")),
];

fn field_copy(code: &str) -> Option<&'static (&'static str, &'static str, Option<&'static str>)> {
    AUSTRIAN_FIELDS.iter().find(|f| f.0 == code)
}

/// A known Austrian field's label in the UI language.
fn field_label(code: &str) -> String {
    t(&format!("reports:field.{code}"))
}

/// `longTermDays` at or above this is no day count but the core's `LongTerm::Never`
/// sentinel (`i64::MAX`): a century of holding.
const LONG_TERM_NEVER_FROM: f64 = 36_525.0;

/// First tax year with the crypto Kennzahlen; the core decides, this names it.
pub const E1KV_FIRST_TAX_YEAR: i32 = 2022;

/// `formatTaxRate`: `27.5 %` (de `27,5 %`) from the core's decimal rate string.
pub fn tax_rate(rate: Option<&str>) -> String {
    let Some(v) = rate
        .and_then(|r| r.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
    else {
        return String::new();
    };
    let pct = (v * 100.0 * 100.0).round() / 100.0;
    let mut s = format!("{pct}");
    if s.ends_with(".0") {
        s.truncate(s.len() - 2);
    }
    if matches!(
        crate::i18n::lang(),
        crate::i18n::Lang::De | crate::i18n::Lang::DeDe
    ) {
        s = s.replace('.', ",");
    }
    format!("{s} %")
}

/// `1 Jan` (de `1. Jän.`).
fn day_month(m: u32, d: u32) -> String {
    tr(
        "reports:date.dayMonth",
        &[
            ("day", &d.to_string()),
            ("month", format::short_month_ui(m)),
        ],
    )
}

/// `1 Jan 2025` (de `1. Jän. 2025`).
fn day_month_year(day: format::Day) -> String {
    tr(
        "reports:date.dayMonthYear",
        &[
            ("day", &day.d.to_string()),
            ("month", format::short_month_ui(day.m)),
            ("year", &day.y.to_string()),
        ],
    )
}

/// `formatReportPeriod`: `1 Jan – 31 Dec 2025`.
pub fn period(year: i32) -> String {
    tr(
        "reports:date.range",
        &[
            ("start", &day_month(1, 1)),
            (
                "end",
                &day_month_year(format::Day {
                    y: year,
                    m: 12,
                    d: 31,
                }),
            ),
        ],
    )
}

/// (timezone, tax-year start (month, day)) from the tax country registry
/// (`reports::books::model`'s copy of `crates/tax-countries` `COUNTRIES`).
fn country_zone(code: &str) -> Option<(&'static str, (u32, u32))> {
    let c = crate::reports::books::model::country(code)?;
    let start = c.tax_year_start;
    let m = start.get(0..2)?.parse().ok()?;
    let d = start.get(3..5)?.parse().ok()?;
    Some((c.timezone, (m, d)))
}

/// `describeTaxYear`: a book without its own `taxYear` keeps its country's calendar year.
pub fn describe_tax_year(jurisdiction: &str) -> String {
    let (zone, (m, d)) = country_zone(jurisdiction).unwrap_or(("UTC", (1, 1)));
    if m == 1 && d == 1 {
        tr("reports:taxYear.calendar", &[("zone", zone)])
    } else {
        tr(
            "reports:taxYear.calendarNotApplied",
            &[("zone", zone), ("start", &day_month(m, d))],
        )
    }
}

/// `signedFiat`: `+ € 1.234,56` / `− € 12,00`, unsigned at zero.
pub fn signed_fiat(v: f64, cur: &str) -> String {
    let sign = if v > 0.0 {
        "+ "
    } else if v < 0.0 {
        "\u{2212} "
    } else {
        ""
    };
    format!("{sign}{}", format::fiat(v.abs(), cur))
}

#[derive(Clone, Debug)]
pub struct BreakdownRow {
    pub key: String,
    pub code: Option<String>,
    pub label: String,
    pub note: Option<String>,
    pub form: String,
    pub transaction_count: usize,
    pub href: Option<String>,
    pub exact: bool,
    pub amount: Option<f64>,
    amount_cents: Option<i64>,
    pub attention: bool,
    pub proceeds: f64,
    pub cost: f64,
}

/// What customers paid the business and got back. The last row counts refunds of payments that
/// are not booked as customer payments; they take no revenue back.
pub fn customers(r: &Report, year: i32) -> Vec<BreakdownRow> {
    let row = |key: &str, links: &str, amount: Option<f64>| {
        let ids: Option<Vec<String>> = r.customers[links]["transactionIds"].as_array().map(|ids| {
            ids.iter()
                .filter_map(|id| id.as_str().map(str::to_owned))
                .collect()
        });
        let count = r.customers[links]["count"].as_u64().unwrap_or(0) as usize;
        BreakdownRow {
            key: format!("customers-{key}"),
            code: None,
            label: t(&format!("reports:customers.{key}")),
            note: None,
            form: String::new(),
            transaction_count: count,
            exact: ids.is_some(),
            href: (count > 0).then(|| r.transactions_href(year, &ids.unwrap_or_default())),
            amount,
            amount_cents: None,
            attention: amount.is_none(),
            proceeds: 0.,
            cost: 0.,
        }
    };
    if !r.customers.is_object() {
        return vec![];
    }
    let refunded = r.customers["refundedEur"].as_f64().map(|v| 0. - v);
    [
        row("received", "payments", r.customers["receivedEur"].as_f64()),
        row("refunded", "refunds", refunded),
        row("unbooked", "withoutRevenue", None),
    ]
    .into_iter()
    .filter(|row| row.transaction_count > 0)
    .collect()
}

impl BreakdownRow {
    /// Keep the core's integer form amounts intact in both the summary and the table.
    pub fn display_amount(&self, cur: &str) -> Option<String> {
        if let Some(cents) = self.amount_cents {
            let n = cents.unsigned_abs();
            let sign = if cents < 0 { "-" } else { "" };
            return format::form_amount(&format!("{sign}{}.{:02}", n / 100, n % 100), "EUR");
        }
        self.amount.map(|a| format::fiat(a, cur))
    }
}

#[derive(Clone, Debug)]
pub struct Group {
    pub title: String,
    pub reported: bool,
    pub rows: Vec<BreakdownRow>,
}

fn links(r: &Report, year: i32, b: Option<&Bucket>) -> (usize, Option<String>, bool) {
    let count = b.map(|b| b.transaction_count).unwrap_or(0);
    if count == 0 {
        return (0, None, false);
    }
    let ids = b.map(|b| b.transaction_ids.as_slice()).unwrap_or(&[]);
    (count, Some(r.transactions_href(year, ids)), !ids.is_empty())
}

/// `reportBreakdown`: the Austrian fields with what stays off the return, or a generic book's
/// holding periods and income.
pub fn breakdown(r: &Report) -> Vec<Group> {
    let year = r.year;
    if r.region() != Region::At {
        let mut rows = vec![];
        for (key, label) in [
            (
                "short_term",
                if r.by_term() {
                    "reports:breakdown.row.shortTerm"
                } else {
                    "reports:country.disposals"
                },
            ),
            ("long_term", "reports:breakdown.row.longTerm"),
            ("income", "reports:breakdown.row.income"),
        ] {
            let Some(b) = r.bucket(key).filter(|b| b.row_count != 0.0) else {
                continue;
            };
            let (n, href, exact) = links(r, year, Some(b));
            rows.push(BreakdownRow {
                key: key.into(),
                code: None,
                label: t(label),
                note: None,
                form: String::new(),
                transaction_count: n,
                href,
                exact,
                amount: Some(if key == "income" { b.income } else { b.gain }),
                amount_cents: None,
                attention: false,
                proceeds: b.proceeds,
                cost: b.cost,
            });
        }
        return if rows.is_empty() {
            vec![]
        } else {
            vec![Group {
                title: String::new(),
                reported: true,
                rows,
            }]
        };
    }
    let field_rows: Vec<BreakdownRow> = r
        .tax_field_rows()
        .into_iter()
        .map(|f| {
            let copy = field_copy(&f.code);
            let b = r.bucket(&f.code);
            let (n, href, exact) = links(r, year, b);
            BreakdownRow {
                key: f.code.clone(),
                code: Some(format!("KZ {}", f.code)),
                label: copy.map(|c| field_label(c.0)).unwrap_or(f.label.clone()),
                note: copy.and_then(|c| c.2).map(t),
                form: copy.map(|c| c.1.to_owned()).unwrap_or_else(|| {
                    if f.form.is_empty() {
                        "E 1kv".into()
                    } else {
                        f.form.clone()
                    }
                }),
                transaction_count: n,
                href,
                exact,
                amount: f.amount,
                amount_cents: f.amount_cents,
                attention: false,
                proceeds: b.map(|b| b.proceeds).unwrap_or(0.0),
                cost: b.map(|b| b.cost).unwrap_or(0.0),
            }
        })
        .collect();
    let mut groups = vec![];
    let e1kv: Vec<BreakdownRow> = field_rows
        .iter()
        .filter(|r| r.form == "E 1kv")
        .cloned()
        .collect();
    let e1: Vec<BreakdownRow> = field_rows
        .iter()
        .filter(|r| r.form != "E 1kv")
        .cloned()
        .collect();
    if !e1kv.is_empty() {
        groups.push(Group {
            title: "E 1kv".into(),
            reported: true,
            rows: e1kv,
        });
    }
    if !e1.is_empty() {
        groups.push(Group {
            title: t("reports:breakdown.group.outsideE1kv"),
            reported: true,
            rows: e1,
        });
    }
    let extra: [(&str, &str, &str); 3] = [
        (
            "tax_free",
            "reports:breakdown.row.taxFree",
            "reports:breakdown.row.taxFreeNote",
        ),
        (
            "swaps",
            "reports:breakdown.row.swaps",
            "reports:breakdown.row.swapsNote",
        ),
        (
            "unassigned",
            "reports:breakdown.row.unassigned",
            "reports:breakdown.row.unassignedNote",
        ),
    ];
    let mut off = vec![];
    for (key, label, note) in extra {
        let Some(b) = r.bucket(key).filter(|b| b.row_count != 0.0) else {
            continue;
        };
        let (n, href, exact) = links(r, year, Some(b));
        off.push(BreakdownRow {
            key: key.into(),
            code: None,
            label: t(label),
            note: Some(t(note)),
            form: String::new(),
            transaction_count: n,
            href,
            exact,
            amount: if key == "swaps" { None } else { Some(b.gain) },
            amount_cents: None,
            attention: key == "unassigned",
            proceeds: b.proceeds,
            cost: b.cost,
        });
    }
    if !off.is_empty() {
        groups.push(Group {
            title: t("reports:breakdown.group.notReported"),
            reported: false,
            rows: off,
        });
    }
    groups
}

/// `ReadinessTone`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Good,
    Warning,
    Alert,
    Neutral,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    WalletCards,
    RefreshCw,
    ShieldAlert,
    Loader,
    Alert,
    Check,
}

#[derive(Clone, Debug)]
pub struct Readiness {
    pub title: String,
    pub detail: String,
    pub tone: Tone,
    pub glyph: Glyph,
    pub collateral: Option<String>,
    pub href: Option<&'static str>,
}

/// What the page knows about the book's completeness (`ui.overview.snapshot`'s fiat block).
#[derive(Clone, Debug, Default)]
pub struct Completeness {
    pub cost_basis_complete: bool,
    pub reasons: Vec<String>,
    pub missing_prices: usize,
}

fn n(v: f64) -> usize {
    v.max(0.0) as usize
}

/// One of the core's report blockers (`ui.report.blockers`), in its own words.
#[derive(Clone, Debug, PartialEq)]
pub struct CoreBlocker {
    pub group_count: usize,
    pub transaction_id: Option<String>,
    pub id: String,
    pub title: String,
    pub detail: String,
    /// `severity: blocking` (else review or warning).
    pub blocking: bool,
}

impl CoreBlocker {
    pub fn message(&self) -> String {
        match self.id.as_str() {
            "loan_return_unresolved" if self.group_count > 1 => {
                tc("reports:readiness.collateralGroups", self.group_count, &[])
            }
            "loan_return_unresolved" => t("reports:readiness.loanReturn"),
            "journals_stale" => t("reports:readiness.processLedger.detail"),
            "custody_quantity_unresolved" => t("reports:readiness.custody"),
            "no_active_profile"
            | "no_wallets"
            | "no_transactions"
            | "sync_failed"
            | "custody_component_integrity"
            | "source_overlap"
            | "journal_quarantine"
            | "ownership_transfer_review"
            | "unreviewed_swap_candidates"
            | "missing_prices" => t(&format!("reports:readiness.reasons.{}", self.id)),
            _ if !self.title.is_empty() && !self.detail.is_empty() => {
                format!("{}: {}", self.title, self.detail)
            }
            _ if !self.title.is_empty() || !self.detail.is_empty() => {
                format!("{}{}", self.title, self.detail)
            }
            _ => t("reports:readiness.coreBlocked.detail"),
        }
    }
}

pub fn collateral_target(code: &Value, details: &Value) -> Option<String> {
    (code == "loan_return_unresolved").then_some(())?;
    details["transaction_id"]
        .as_str()
        .filter(|id| !id.trim().is_empty())
        .map(str::to_owned)
}

/// The core's report-readiness verdict (`crates/journals/src/report_blockers.rs` `snapshot`).
#[derive(Clone, Debug, Default, PartialEq)]
pub enum CoreReadiness {
    #[default]
    /// Not answered yet.
    Checking,
    /// The read failed: readiness is unknown, so not ready.
    Unavailable,
    Ready,
    /// `ready: false`, with its blockers (possibly none listed).
    Blocked(Vec<CoreBlocker>),
}

impl CoreReadiness {
    /// The verdict from a `ui.report.blockers` answer: only an explicit `ready: true` with no
    /// blockers is ready.
    pub fn parse(d: &Value) -> CoreReadiness {
        let blockers: Vec<CoreBlocker> = d["blockers"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|b| CoreBlocker {
                        group_count: b["group_count"].as_u64().unwrap_or(1) as usize,
                        transaction_id: collateral_target(&b["id"], b),
                        id: s(&b["id"]),
                        title: s(&b["title"]),
                        detail: s(&b["detail"]),
                        blocking: b["severity"] == "blocking",
                    })
                    .collect()
            })
            .unwrap_or_default();
        if d["ready"] == true && d["blockers"].is_array() && blockers.is_empty() {
            CoreReadiness::Ready
        } else {
            CoreReadiness::Blocked(blockers)
        }
    }
}

/// `buildReportReadiness`.
#[allow(clippy::too_many_arguments)]
pub fn readiness(
    r: &Report,
    row_count: f64,
    year: i32,
    completeness: Option<&Completeness>,
    pending: bool,
    blocking: usize,
    core: &CoreReadiness,
    balance: &[crate::wallets::checks::WalletDiff],
) -> Readiness {
    let ready =
        |title: String, detail: String, tone: Tone, glyph: Glyph, href: Option<&'static str>| {
            Readiness {
                title,
                detail,
                tone,
                glyph,
                collateral: None,
                href,
            }
        };
    if blocking > 0 {
        return ready(
            t("overview:readiness.sourcesBlocking.title"),
            tc("reports:readiness.sourcesBlocking", blocking, &[]),
            Tone::Alert,
            Glyph::WalletCards,
            Some("/connections"),
        );
    }
    let has_filing_rows = r
        .fields
        .iter()
        .any(|f| f.row_count > 0.0 || f.amount.unwrap_or(0.0).abs() > 0.005);
    if r.needs_journals {
        return ready(
            t("reports:readiness.processLedger.title"),
            t("reports:readiness.processLedger.detail"),
            Tone::Warning,
            Glyph::RefreshCw,
            Some("/journals"),
        );
    }
    if r.quarantines > 0.0 {
        return ready(
            t("overview:readiness.reviewQueueOpen.title"),
            tc("reports:readiness.reviewQueue", n(r.quarantines), &[]),
            Tone::Alert,
            Glyph::ShieldAlert,
            Some("/review"),
        );
    }
    if pending {
        return ready(
            t("reports:readiness.checking.title"),
            t("reports:readiness.checking.detail"),
            Tone::Neutral,
            Glyph::Loader,
            None,
        );
    }
    let has = |reason: &str| completeness.is_some_and(|c| c.reasons.iter().any(|x| x == reason));
    if has("custody_unresolved") {
        return ready(
            t("overview:readiness.custodyUnresolved.title"),
            t("reports:readiness.custody"),
            Tone::Alert,
            Glyph::ShieldAlert,
            Some("/journals"),
        );
    }
    if has("missing_prices") {
        let c = completeness.map(|c| c.missing_prices).unwrap_or(0);
        return ready(
            t("overview:readiness.missingPrices.title"),
            tc("reports:readiness.missingPrices", c, &[]),
            Tone::Warning,
            Glyph::Alert,
            Some("/review"),
        );
    }
    if !completeness.is_some_and(|c| c.cost_basis_complete) {
        return ready(
            t("reports:readiness.unknown.title"),
            t("reports:readiness.unknown.detail"),
            Tone::Warning,
            Glyph::Alert,
            Some("/journals"),
        );
    }
    // The core's barrier decides readiness; the checks above are its more specific signals.
    match core {
        CoreReadiness::Ready => {}
        CoreReadiness::Checking => {
            return ready(
                t("reports:readiness.checking.title"),
                t("reports:readiness.checking.detail"),
                Tone::Neutral,
                Glyph::Loader,
                None,
            );
        }
        CoreReadiness::Unavailable => {
            return ready(
                t("reports:readiness.coreUnknown.title"),
                t("reports:readiness.coreUnknown.detail"),
                Tone::Warning,
                Glyph::Alert,
                None,
            );
        }
        CoreReadiness::Blocked(blockers) => {
            let first = blockers
                .iter()
                .find(|b| b.blocking)
                .or_else(|| blockers.first());
            let mut detail = match first {
                Some(b) => b.message(),
                _ => t("reports:readiness.coreBlocked.detail"),
            };
            if blockers.len() > 1 {
                detail.push(' ');
                detail.push_str(&tc(
                    "reports:readiness.coreBlocked.more",
                    blockers.len() - 1,
                    &[],
                ));
            }
            let blocking = blockers.is_empty() || blockers.iter().any(|b| b.blocking);
            // A refresh can fail before the source records a persistent
            // blocker. Review only knows stored facts, so offer repair here.
            let destination = if first.is_some_and(|b| {
                matches!(
                    b.id.as_str(),
                    "sync_failed" | "no_wallets" | "no_transactions"
                )
            }) {
                "/connections"
            } else {
                "/review"
            };
            let mut notice = ready(
                t("reports:readiness.coreBlocked.title"),
                detail,
                if blocking { Tone::Alert } else { Tone::Warning },
                if blocking {
                    Glyph::ShieldAlert
                } else {
                    Glyph::Alert
                },
                Some(destination),
            );
            if let [only] = blockers.as_slice() {
                notice.collateral = only.transaction_id.clone();
            }
            return notice;
        }
    }
    // A source whose reported balance differs from the book may be incomplete
    // (docs/reference/balance-checkpoints.md): a warning, never a correction.
    if let Some((title, detail)) = crate::wallets::checks::readiness_text(balance) {
        return ready(
            title,
            detail,
            Tone::Warning,
            Glyph::Alert,
            Some("/connections"),
        );
    }
    let austrian = r.region() == Region::At;
    let unassigned = r.unassigned_rows();
    if austrian && !r.e1kv_applies() {
        let first = E1KV_FIRST_TAX_YEAR.to_string();
        let mut detail = tr(
            "reports:readiness.noFields.detail",
            &[("first", &first), ("year", &year.to_string())],
        );
        if unassigned > 0.0 {
            detail.push(' ');
            detail.push_str(&tc("reports:readiness.noFields.tail", n(unassigned), &[]));
        }
        return ready(
            t("reports:readiness.noFields.title"),
            detail,
            Tone::Warning,
            Glyph::Alert,
            None,
        );
    }
    if unassigned > 0.0 {
        return ready(
            t("reports:readiness.unassigned.title"),
            tc("reports:readiness.unassigned.detail", n(unassigned), &[]),
            Tone::Warning,
            Glyph::Alert,
            None,
        );
    }
    if row_count == 0.0 && !has_filing_rows {
        return ready(
            t("reports:readiness.noRows.title"),
            tr(
                "reports:readiness.noRows.detail",
                &[("year", &r.year_label(year))],
            ),
            Tone::Neutral,
            Glyph::Alert,
            None,
        );
    }
    ready(
        t("journals:review.nextAction.ready"),
        t("reports:readiness.ready"),
        Tone::Good,
        Glyph::Check,
        None,
    )
}

/// `reportFiguresProvisional`.
pub fn provisional(r: &Report, completeness: Option<&Completeness>, pending: bool) -> bool {
    r.needs_journals
        || r.country_figures["provisional"] == true
        || r.quarantines > 0.0
        || r.unassigned_rows() > 0.0
        || (!pending && !completeness.is_some_and(|c| c.cost_basis_complete))
}

/// `reportYearFromSearch`: `?year=` when it is a plausible integer year.
pub fn year_from_route(route: &str) -> Option<i32> {
    let q = route.split_once('?').map(|(_, q)| q)?;
    q.split('#')
        .next()?
        .split('&')
        .find_map(|p| p.strip_prefix("year="))
        .and_then(|v| v.trim().parse::<i32>().ok())
        .filter(|y| (1900..=9999).contains(y))
}

/// The `result` param of `/reports?result=<json>` (a capital-gain explanation reference).
pub fn result_param(route: &str) -> Option<String> {
    let q = route.split_once('?').map(|(_, q)| q)?;
    let raw = q
        .split('#')
        .next()?
        .split('&')
        .find_map(|p| p.strip_prefix("result="))?;
    Some(decode(raw))
}

pub fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => match u8::from_str_radix(&s[i + 1..i + 3], 16) {
                Ok(v) => {
                    out.push(v);
                    i += 2;
                }
                Err(_) => out.push(b'%'),
            },
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `encodeURIComponent`.
pub fn encode(s: &str) -> String {
    s.bytes()
        .map(|c| match c {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => (c as char).to_string(),
            _ => format!("%{c:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_current_year_follows_the_books_zone() {
        // 31 December 2026, 23:30 UTC.
        let secs = 1_798_759_800.0;
        let at = Report::parse(&serde_json::json!({"jurisdictionCode": "AT"}));
        let generic = Report::parse(&serde_json::json!({"jurisdictionCode": "GENERIC"}));
        assert_eq!((at.year_at(secs), generic.year_at(secs)), (2027, 2026));
        assert_eq!(at.year_at(secs - 7200.0), 2026);
    }

    #[test]
    fn rule_summary_uses_the_books_actual_method_and_localizes_country_methods() {
        let mut r = Report::parse(&json!({"jurisdictionCode":"AT", "method":"fifo"}));
        assert_eq!(r.rules_summary(), "Austria · FIFO");
        r.method = "moving_average_at".into();
        assert_eq!(r.rules_summary(), "Austria · FIFO and moving average");
        for (code, method) in [
            ("JP", "jp_total_average"),
            ("JP", "jp_moving_average"),
            ("GB", "uk_share_matching"),
            ("DE", "moving_average_fifo_period"),
        ] {
            let r = Report::parse(&json!({"jurisdictionCode":code, "method":method}));
            assert!(r.rules_summary().starts_with(&r.region_name()));
            assert!(!r.rules_summary().contains('_'));
            assert!(!method_label(method).contains('_'));
        }
    }

    #[test]
    fn estimate_notes_follow_the_ui_language_and_keep_unknown_caveats() {
        use crate::i18n::{Lang, lang, set_lang};
        let before = lang();
        set_lang(Lang::De);
        let report = Report::parse(&json!({"indicativeTax":{"notes":[
            "Indicative only, not tax advice; a Steuerberater confirms the figure.",
            "A new qualification."
        ]}}));
        set_lang(before);
        let (_, _, notes) = report.tax.unwrap();
        assert!(notes[0].contains("Steuerberatung"));
        assert_eq!(notes[1], "A new qualification.");
    }

    fn generic() -> Report {
        Report::parse(&json!({
            "jurisdictionCode": "GENERIC", "fiatCurrency": "EUR", "longTermDays": 365, "year": 2025,
            "availableYears": [2025, 2024], "method": "fifo",
            "totals": {"rowCount": 2, "costEur": 10.0, "proceedsEur": 30.0, "incomeEur": 0.0, "gainLossEur": 20.0},
            "breakdown": [{"key": "long_term", "rowCount": 2, "transactionCount": 2, "transactionIds": ["a", "b"], "gainLossEur": 20.0, "proceedsEur": 30.0, "costEur": 10.0}],
            "kennzahlRows": [], "e1kvApplies": false, "indicativeTax": null, "status": {"needsJournals": false, "quarantines": 0}
        }))
    }

    fn complete() -> Completeness {
        Completeness {
            cost_basis_complete: true,
            reasons: vec![],
            missing_prices: 0,
        }
    }

    #[test]
    fn austrian_fields_await_figures() {
        let mut r = generic();
        r.jurisdiction = "AT".into();
        r.e1kv_applies = Some(true);
        let g = breakdown(&r);
        assert_eq!(g[0].title, "E 1kv");
        assert_eq!(g[0].rows.len(), 3);
        assert_eq!(g[1].title, "E 1 · outside the E 1kv");
        assert_eq!(g[1].rows[0].code.as_deref(), Some("KZ 801"));
        r.e1kv_applies = Some(false);
        assert_eq!(breakdown(&r).len(), 1);
    }

    #[test]
    fn readiness_order() {
        let r = generic();
        let c = complete();
        crate::i18n::set_lang(crate::i18n::Lang::De);
        assert_eq!(
            readiness(
                &r,
                2.0,
                2025,
                Some(&c),
                false,
                0,
                &CoreReadiness::Ready,
                &[]
            )
            .title,
            "Bereit für Berichte"
        );
        crate::i18n::set_lang(crate::i18n::Lang::En);
        assert_eq!(
            readiness(
                &r,
                2.0,
                2025,
                Some(&c),
                false,
                0,
                &CoreReadiness::Ready,
                &[]
            )
            .title,
            "Ready for reports"
        );
        assert_eq!(
            readiness(
                &r,
                2.0,
                2025,
                Some(&c),
                false,
                1,
                &CoreReadiness::Ready,
                &[]
            )
            .title,
            "Sources block reports"
        );
        assert_eq!(
            readiness(&r, 2.0, 2025, None, true, 0, &CoreReadiness::Ready, &[]).title,
            "Checking completeness"
        );
        assert_eq!(
            readiness(&r, 2.0, 2025, None, false, 0, &CoreReadiness::Ready, &[]).title,
            "Completeness unknown"
        );
        let missing = Completeness {
            cost_basis_complete: false,
            reasons: vec!["missing_prices".into()],
            missing_prices: 1,
        };
        assert_eq!(
            readiness(
                &r,
                2.0,
                2025,
                Some(&missing),
                false,
                0,
                &CoreReadiness::Ready,
                &[]
            )
            .detail,
            "1 transaction has no price; figures are provisional."
        );
        let mut q = generic();
        q.quarantines = 3.0;
        assert_eq!(
            readiness(
                &q,
                2.0,
                2025,
                Some(&c),
                false,
                0,
                &CoreReadiness::Ready,
                &[]
            )
            .detail,
            "3 quarantined items should be resolved before filing."
        );
        assert!(provisional(&q, Some(&c), false));
        assert!(!provisional(&r, Some(&c), false));
        assert!(!provisional(&r, None, true));
        // A differing reported balance warns after completeness, before the rows' notices.
        let diff = |pending| crate::wallets::checks::WalletDiff {
            wallet_id: "w1".into(),
            wallet: "Kraken".into(),
            pending,
        };
        let differs = readiness(
            &r,
            2.0,
            2025,
            Some(&c),
            false,
            0,
            &CoreReadiness::Ready,
            &[diff(false)],
        );
        assert_eq!(differs.title, "Reported balance differs");
        assert_eq!(differs.tone, Tone::Warning);
        assert_eq!(differs.href, Some("/connections"));
        assert_eq!(
            readiness(
                &r,
                2.0,
                2025,
                Some(&c),
                false,
                0,
                &CoreReadiness::Ready,
                &[diff(true)]
            )
            .title,
            "Balance check waits for a sync"
        );
        assert_eq!(
            readiness(
                &q,
                2.0,
                2025,
                Some(&c),
                false,
                0,
                &CoreReadiness::Ready,
                &[diff(false)]
            )
            .detail,
            "3 quarantined items should be resolved before filing."
        );
    }

    #[test]
    fn missing_sources_link_to_wallets() {
        for id in ["no_wallets", "no_transactions"] {
            let core = CoreReadiness::parse(
                &json!({"ready":false,"blockers":[{"id":id,"severity":"blocking"}]}),
            );
            let got = readiness(
                &generic(),
                2.,
                2025,
                Some(&complete()),
                false,
                0,
                &core,
                &[],
            );
            assert_eq!(got.href, Some("/connections"));
        }
    }

    #[test]
    fn a_refresh_failure_opens_connections_even_without_stored_source_errors() {
        let core = CoreReadiness::parse(&json!({"ready":false, "blockers":[
            {"id":"sync_failed","severity":"blocking"}
        ]}));
        let got = readiness(
            &generic(),
            2.0,
            2025,
            Some(&complete()),
            false,
            0,
            &core,
            &[],
        );
        assert_eq!(got.detail, t("reports:readiness.reasons.sync_failed"));
        assert_eq!(got.href, Some("/connections"));
        assert_eq!(got.tone, Tone::Alert);
    }

    #[test]
    fn collateral_hold_uses_the_desktop_message() {
        let core = CoreReadiness::parse(&json!({"ready":false, "blockers":[
            {"id":"loan_return_unresolved","severity":"blocking","title":"daemon title","detail":"daemon detail","transaction_id":"back"}
        ]}));
        let CoreReadiness::Blocked(items) = &core else {
            panic!()
        };
        assert_eq!(items[0].transaction_id.as_deref(), Some("back"));
        assert_eq!(
            collateral_target(&json!("sync_failed"), &json!({"transaction_id":"back"})),
            None
        );
        assert_ne!(
            CoreReadiness::parse(&json!({"ready":true})),
            CoreReadiness::Ready
        );
        let got = readiness(
            &generic(),
            2.0,
            2025,
            Some(&complete()),
            false,
            0,
            &core,
            &[],
        );
        assert_eq!(got.tone, Tone::Alert);
        assert_eq!(got.detail, t("reports:readiness.loanReturn"));
        assert_eq!(got.collateral.as_deref(), Some("back"));
    }

    /// The core's `ready: false` wins over clean local checks, and its blocker shows; only an
    /// explicit ready is ready.
    #[test]
    fn the_core_barrier_decides_readiness() {
        let r = generic();
        let c = complete();
        let core = CoreReadiness::parse(&json!({
            "ready": false,
            "blockers": [
                {"id": "silent_payment_scan_pending:w", "severity": "blocking",
                 "title": "Silent Payments scan pending",
                 "detail": "SP has not completed its configured BIP352 scan range yet."},
                {"id": "missing_prices", "severity": "review", "title": "Missing transaction prices", "detail": "1"}
            ]
        }));
        let got = readiness(&r, 2.0, 2025, Some(&c), false, 0, &core, &[]);
        assert_ne!(got.title, "Ready for reports");
        assert_eq!(got.tone, Tone::Alert);
        assert_eq!(
            got.detail,
            "Silent Payments scan pending: SP has not completed its configured BIP352 scan range \
             yet. 1 more blocker."
        );
        assert_eq!(
            CoreReadiness::parse(&json!({"ready": true, "blockers": []})),
            CoreReadiness::Ready
        );
        assert!(matches!(
            CoreReadiness::parse(&json!({})),
            CoreReadiness::Blocked(_)
        ));
        for core in [CoreReadiness::Checking, CoreReadiness::Unavailable] {
            assert_ne!(
                readiness(&r, 2.0, 2025, Some(&c), false, 0, &core, &[]).title,
                "Ready for reports"
            );
        }
    }
}
