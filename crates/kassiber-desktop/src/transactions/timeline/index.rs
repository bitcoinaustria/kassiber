//! A sparse index of the filtered table, built only while the timeline is in use.
//! One reference per distinct wallet leg, never a second copy of the transaction.
use std::collections::{BTreeMap, BTreeSet};

use super::super::model::{Flow, Row, Status};
use crate::format::{self, Day};
use crate::i18n::t;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Scale {
    Year,
    #[default]
    Month,
    Day,
}

// Undated observations follow the time axis, outside the calendar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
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
    pub review: bool,
    pub flows: [bool; 5],
}

impl Activity {
    fn add(&mut self, i: usize, row: &Row) {
        self.rows.push(i);
        self.review |= row.status == Status::Review;
        // A suggested pairing must not turn an observed receipt into an internal move.
        self.flows[row.flow as usize] = true;
    }

    pub fn kinds(&self) -> impl Iterator<Item = Flow> + '_ {
        Flow::ALL.into_iter().filter(|f| self.flows[*f as usize])
    }
}

pub(super) struct Column {
    pub slot: Slot,
    pub lanes: BTreeMap<usize, Activity>,
}

pub(super) struct Index {
    pub columns: Vec<Column>,
    pub wallets: Vec<String>,
    // Sorted destinations, one per drilldown page containing unresolved items.
    review: Vec<(Slot, usize, usize)>,
}

impl Index {
    pub fn next_review(
        &self,
        selected: Option<&(Slot, String)>,
        event_page: usize,
    ) -> Option<(Slot, String, usize)> {
        let start = selected.map_or(0, |(date, w)| {
            self.review.partition_point(|&(d, lane, p)| {
                (d, &self.wallets[lane], p) <= (*date, w, event_page)
            })
        });
        let &(date, lane, page) = self.review.get(start).or_else(|| self.review.first())?;
        Some((date, self.wallets[lane].clone(), page))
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
        let columns = columns
            .into_iter()
            .map(|(slot, mut lanes)| {
                for (&lane, cell) in &mut lanes {
                    // ui.transactions.list supplies a UTC YYYY-MM-DD HH:MM display cut.
                    cell.rows
                        .sort_unstable_by_key(|&i| (&rows[i].date, &rows[i].id));
                    if cell.review {
                        for (page, chunk) in cell.rows.chunks(super::EVENTS).enumerate() {
                            if chunk.iter().any(|&i| {
                                let row = &rows[i];
                                let [a, b] = row.wallet_legs();
                                row.status == Status::Review
                                    && a.or(b).is_some_and(|w| by_name[w] == lane)
                            }) {
                                review.push((slot, lane, page));
                            }
                        }
                    }
                }
                Column { slot, lanes }
            })
            .collect();
        Self {
            review,
            columns,
            wallets: by_name.keys().map(|s| (*s).to_owned()).collect(),
        }
    }
}
