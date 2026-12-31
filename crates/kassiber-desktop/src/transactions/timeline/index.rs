//! A sparse index of the filtered table, built only while the timeline is in use.
//! One reference per distinct wallet leg, never a second copy of the transaction.
use std::collections::{BTreeMap, BTreeSet};

use super::super::model::{Flow, Row, Status};
use crate::format::{self, Day};
use crate::i18n::t;
use serde_json::Value;

/// Only journal reasons that Review can identify from the row alone.
/// A date jump, absent counterparty or unresolved price proves no history gap.
pub(super) fn gap(row: &Row) -> Option<&'static str> {
    if row.status != Status::Review || row.excluded {
        return None;
    }
    let reason = row.quarantine_reason.as_deref()?;
    let category = crate::review::model::category_for_reason(reason, &Value::Null, &Value::Null);
    match category {
        "missing_wallet_history" | "missing_acquisition_history" => Some(category),
        _ => None,
    }
}

/// What a jump along the time axis looks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Goal {
    Gap,
    Review,
    Question,
    Match,
    Missing,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Scale {
    Year,
    #[default]
    Month,
    Day,
}

// Undated observations follow the time axis, outside the calendar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Slot {
    Dated(Day),
    Unknown,
}

impl Slot {
    pub fn new(date: &str, scale: Scale) -> Self {
        let Some(day) = Day::parse(date) else {
            return Self::Unknown;
        };
        if format::is_unknown_time(date)
            || day.d == 0
            || Day::from_epoch_days(day.epoch_days()) != day
        {
            return Self::Unknown;
        }
        Self::Dated(day).at_scale(scale)
    }

    pub fn at_scale(self, scale: Scale) -> Self {
        let Self::Dated(mut day) = self else {
            return self;
        };
        if scale != Scale::Day {
            day.d = 1;
        }
        if scale == Scale::Year {
            day.m = 1;
        }
        Self::Dated(day)
    }

    pub fn label(self, scale: Scale) -> String {
        match self {
            Self::Unknown => t("transactions:timeline.undated"),
            Self::Dated(day) => match scale {
                Scale::Year => day.y.to_string(),
                Scale::Month => format!("{} {}", format::short_month_ui(day.m), day.y),
                Scale::Day => day.long_ui(),
            },
        }
    }

    pub fn follows_gap(self, prev: Self, scale: Scale) -> bool {
        let ordinal = |d: Day| match scale {
            Scale::Year => i64::from(d.y),
            Scale::Month => i64::from(d.y) * 12 + i64::from(d.m),
            Scale::Day => d.epoch_days(),
        };
        matches!((prev, self), (Self::Dated(a), Self::Dated(b)) if ordinal(b) - ordinal(a) > 1)
    }
}

#[derive(Default)]
pub(super) struct Activity {
    pub rows: Vec<usize>,
    pub total: usize,
    pub review: bool,
    pub first_gap: Option<usize>,
    pub first_question: Option<usize>,
    pub first_match: Option<usize>,
    pub first_missing: Option<usize>,
    pub flows: [bool; 5],
}

impl Activity {
    fn add(&mut self, i: usize, row: &Row) {
        self.rows.push(i);
        self.total += 1;
        self.review |= row.status == Status::Review;
        // A suggested pairing must not turn an observed receipt into an internal move.
        self.flows[row.flow as usize] = true;
    }

    /// The event that stands for the period: what is missing comes first.
    pub fn shown(&self) -> usize {
        self.first_gap.or(self.first_missing).unwrap_or(0)
    }

    pub fn kinds(&self) -> impl Iterator<Item = Flow> + '_ {
        Flow::ALL.into_iter().filter(|f| self.flows[*f as usize])
    }
}

pub(super) struct Column {
    /// Filtered loan ids beyond the single representative per remote cell.
    pub collateral: Vec<String>,
    pub slot: Slot,
    pub lanes: BTreeMap<usize, Activity>,
    // Paired events occur once in counts and jump targets even across wallet lanes.
    pub through_events: usize,
    pub through_gaps: usize,
}

#[derive(Default)]
pub(super) struct Index {
    pub columns: Vec<Column>,
    pub wallets: Vec<String>,
    // Sorted destinations, one per unresolved transaction.
    pub review: Vec<(Slot, usize, usize)>,
    pub gap_targets: Vec<(Slot, usize, usize)>,
    pub question_targets: Vec<(Slot, usize, usize)>,
    pub match_targets: Vec<(Slot, usize, usize)>,
    pub missing_targets: Vec<(Slot, usize, usize)>,
    pub gaps: usize,
    pub reviews: usize,
    pub questions: usize,
    pub matches: usize,
    pub missing: usize,
}

impl Index {
    // Prefix totals keep overview rendering bounded by its visible bars.
    pub fn counts(&self, range: std::ops::Range<usize>) -> (usize, usize) {
        let last = &self.columns[range.end - 1];
        match range.start.checked_sub(1) {
            None => (last.through_events, last.through_gaps),
            Some(before) => {
                let prev = &self.columns[before];
                (
                    last.through_events - prev.through_events,
                    last.through_gaps - prev.through_gaps,
                )
            }
        }
    }

    pub fn has_other_reviews(&self) -> bool {
        self.reviews > self.gaps
    }

    pub fn targets(&self, goal: Goal) -> &[(Slot, usize, usize)] {
        match goal {
            Goal::Gap => &self.gap_targets,
            Goal::Review => &self.review,
            Goal::Question => &self.question_targets,
            Goal::Match => &self.match_targets,
            Goal::Missing => &self.missing_targets,
        }
    }

    pub fn next_review(
        &self,
        selected: Option<&(Slot, String)>,
        event_pos: usize,
        goal: Goal,
    ) -> Option<(Slot, String, usize)> {
        let targets = self.targets(goal);
        let start = selected.map_or(0, |(date, w)| {
            targets.partition_point(|&(d, lane, p)| {
                (d, self.wallets.get(lane), p) <= (*date, Some(w), event_pos)
            })
        });
        let &(date, lane, pos) = targets.get(start).or_else(|| targets.first())?;
        Some((
            date,
            self.wallets.get(lane).cloned().unwrap_or_default(),
            pos,
        ))
    }

    pub fn build(rows: &[Row], filtered: &[usize], scale: Scale) -> Self {
        let mut columns = BTreeMap::<Slot, BTreeMap<usize, Activity>>::new();
        let names = filtered
            .iter()
            .flat_map(|&i| rows[i].wallet_legs())
            .flatten()
            .collect::<BTreeSet<_>>();
        let by_name: BTreeMap<_, _> = names
            .into_iter()
            .enumerate()
            .map(|(i, name)| (name, i))
            .collect();
        for &i in filtered {
            let r = &rows[i];
            let column = columns.entry(Slot::new(&r.date, scale)).or_default();
            let [from, to] = r.wallet_legs();
            for name in [from, to.filter(|_| to != from)].into_iter().flatten() {
                column.entry(by_name[name]).or_default().add(i, r);
            }
        }
        let mut review = Vec::new();
        let mut gap_targets = Vec::new();
        let mut question_targets = Vec::new();
        let mut match_targets = Vec::new();
        let mut missing_targets = Vec::new();
        let mut gaps = 0;
        let mut events = 0;
        let columns = columns
            .into_iter()
            .map(|(slot, mut lanes)| {
                for (&lane, cell) in &mut lanes {
                    cell.rows
                        .sort_unstable_by_key(|&i| (&rows[i].timeline_at, &rows[i].id));
                    for (pos, &i) in cell.rows.iter().enumerate() {
                        let row = &rows[i];
                        let is_gap = gap(row).is_some();
                        if is_gap {
                            cell.first_gap.get_or_insert(pos);
                        }
                        // A match is one question, asked where the payment left.
                        let (asks, matched) = (
                            row.question && row.matched.is_none() && !row.missing,
                            row.question && row.matched.is_some() && row.amount_sat < 0.,
                        );
                        let missing = row.question && row.missing && row.matched.is_none();
                        if missing {
                            cell.first_missing.get_or_insert(pos);
                        }
                        if asks {
                            cell.first_question.get_or_insert(pos);
                        }
                        if matched {
                            cell.first_match.get_or_insert(pos);
                        }
                        let [a, b] = row.wallet_legs();
                        if a.or(b).is_none_or(|w| by_name[w] != lane) {
                            continue;
                        }
                        events += 1;
                        let destination = (slot, lane, pos);
                        if row.status == Status::Review {
                            review.push(destination);
                        }
                        if is_gap {
                            gaps += 1;
                            gap_targets.push(destination);
                        }
                        if asks {
                            question_targets.push(destination);
                        }
                        if matched {
                            match_targets.push(destination);
                        }
                        if missing {
                            missing_targets.push(destination);
                        }
                    }
                }
                Column {
                    collateral: Vec::new(),
                    slot,
                    lanes,
                    through_events: events,
                    through_gaps: gaps,
                }
            })
            .collect();
        Self {
            reviews: review.len(),
            review,
            gaps,
            gap_targets,
            questions: question_targets.len(),
            question_targets,
            matches: match_targets.len(),
            match_targets,
            missing: missing_targets.len(),
            missing_targets,
            columns,
            wallets: by_name.keys().map(|s| (*s).to_owned()).collect(),
        }
    }
}
