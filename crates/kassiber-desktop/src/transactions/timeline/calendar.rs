//! An overview independent of the table cursor. Only compact period counts
//! survive a jump. Wallet previews and the selected event slice are bounded
//! by the viewport, and all three reads share one book and filter snapshot.
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use super::{
    Activity, Index, Scale, Slot, Timeline,
    index::{Column, Goal},
};
use crate::{
    app::{App, Reply, Ticket},
    transactions::{ListState, model::Row},
};
use serde_json::{Value, json};

const SLICE: usize = 128;
const KIND: &str = "ui.transactions.list";

impl Scale {
    fn key(self) -> &'static str {
        match self {
            Self::Year => "year",
            Self::Month => "month",
            Self::Day => "day",
        }
    }
}
impl Slot {
    fn key(self, scale: Scale) -> String {
        match self {
            Self::Unknown => "?".to_owned(),
            Self::Dated(d) => d.iso()[..match scale {
                Scale::Year => 4,
                Scale::Month => 7,
                Scale::Day => 10,
            }]
                .to_owned(),
        }
    }
    fn parse(value: &Value, scale: Scale) -> Option<Self> {
        let key = value.as_str()?;
        if key == "?" {
            return Some(Self::Unknown);
        }
        let date = match scale {
            Scale::Year => format!("{key}-01-01"),
            Scale::Month => format!("{key}-01"),
            Scale::Day => key.to_owned(),
        };
        let result = Self::new(&format!("{date} 12:00"), scale);
        (result.key(scale) == key).then_some(result)
    }
}

struct Bucket {
    slot: Slot,
    count: usize,
    gaps: usize,
    reviews: usize,
    questions: usize,
    matches: usize,
    missing: usize,
}
#[derive(Clone, PartialEq)]
enum Read {
    Overview,
    Window(Range<usize>),
    Slice(Slot, String, usize),
}

struct Page {
    read: Read,
    cursor: Option<String>,
    records: Vec<Value>,
    rows: Vec<Row>,
}

#[derive(Default)]
pub(super) struct Calendar {
    generation: u64,
    /// The list query it belongs to.
    key: String,
    /// Payments that came back, for the daemon to count within the filters.
    detours: Vec<String>,
    snapshot: String,
    buckets: Vec<Bucket>,
    /// Every wallet of the selection, loaded or not. Rows must not come and go.
    wallets: BTreeSet<String>,
    pub total: usize,
    pub ready: bool,
    pub failed: bool,
    pub fallback: bool,
    pending: Option<(Ticket, Page)>,
    continuation: Option<Page>,
    window: Range<usize>,
    cells: Vec<Value>,
    pub previews: Vec<Row>,
    slice: Option<(Slot, String, usize)>,
    events: Vec<Row>,
    next: Vec<[Option<usize>; 5]>,
    pub wanted: Option<usize>,
}

fn number(v: &Value) -> Option<usize> {
    usize::try_from(v.as_u64()?).ok()
}

impl Calendar {
    pub fn event(&self, selection: &(Slot, String), pos: usize) -> Option<&Row> {
        let (slot, name, start) = self.slice.as_ref()?;
        if *slot != selection.0 || *name != selection.1 {
            return None;
        }
        self.events.get(pos.checked_sub(*start)?)
    }

    pub fn next_event(&self, selection: &(Slot, String), pos: usize, goal: Goal) -> Option<usize> {
        self.event(selection, pos)?;
        let offset = self.slice.as_ref()?.2;
        self.next.get(pos - offset)?[goal as usize]
    }

    /// A usable replacement for the calendar on screen.
    fn loaded(&self) -> bool {
        self.ready && (self.buckets.is_empty() || !self.window.is_empty())
    }

    /// Reflects a saved answer until the next read confirms it.
    pub fn answered(
        &mut self,
        id: &str,
        selection: &(Slot, String),
        pos: usize,
        scale: Scale,
        goal: Goal,
    ) {
        // One that came back is both a question and a gap.
        let back = goal != Goal::Match && self.detours.iter().any(|d| d == id);
        let goals = if back {
            vec![Goal::Question, Goal::Missing]
        } else {
            vec![goal]
        };
        for row in self.previews.iter_mut().chain(&mut self.events) {
            if row.id == id {
                row.question = false;
            }
        }
        if let Ok(i) = self
            .buckets
            .binary_search_by_key(&selection.0, |bucket| bucket.slot)
        {
            let b = &mut self.buckets[i];
            for goal in &goals {
                let open = match goal {
                    Goal::Match => &mut b.matches,
                    Goal::Missing => &mut b.missing,
                    _ => &mut b.questions,
                };
                *open = open.saturating_sub(1);
            }
        }
        let slot = selection.0.key(scale);
        for goal in goals {
            let next = self.next_event(selection, pos, goal);
            let first = match goal {
                Goal::Match => "firstMatch",
                Goal::Missing => "firstMissing",
                _ => "firstQuestion",
            };
            for cell in &mut self.cells {
                if cell["slot"] == slot && cell["lane"] == selection.1 && cell[first] == pos {
                    cell[first] = json!(next);
                }
            }
        }
    }

    pub fn index(&self, scale: Scale) -> Index {
        let mut index = Index::default();
        let mut total = 0;
        for b in &self.buckets {
            total += b.count;
            index.gaps += b.gaps;
            index.reviews += b.reviews;
            index.questions += b.questions;
            index.matches += b.matches;
            index.missing += b.missing;
            index.columns.push(Column {
                collateral: Vec::new(),
                slot: b.slot,
                through_events: total,
                through_gaps: index.gaps,
                lanes: BTreeMap::new(),
            });
        }
        index.wallets = self.wallets.iter().cloned().collect();
        let ids = self
            .previews
            .iter()
            .enumerate()
            .map(|(i, r)| (r.id.as_str(), i))
            .collect::<BTreeMap<_, _>>();
        for cell in &self.cells {
            let Some(slot) = Slot::parse(&cell["slot"], scale) else {
                continue;
            };
            let Ok(col) = index.columns.binary_search_by_key(&slot, |c| c.slot) else {
                continue;
            };
            let Ok(lane) = index
                .wallets
                .binary_search_by(|l| l.as_str().cmp(cell["lane"].as_str().unwrap_or_default()))
            else {
                continue;
            };
            let Some(&row) = ids.get(cell["id"].as_str().unwrap_or_default()) else {
                continue;
            };
            let mut activity = Activity {
                total: number(&cell["count"]).unwrap_or(1).max(1),
                review: cell["review"] == 1,
                first_gap: number(&cell["firstGap"]),
                first_question: number(&cell["firstQuestion"]),
                first_match: number(&cell["firstMatch"]),
                first_missing: number(&cell["firstMissing"]),
                ..Default::default()
            };
            activity.rows.push(row);
            index.columns[col].collateral.extend(
                cell["collateral"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned),
            );
            activity.flows[self.previews[row].flow as usize] = true;
            index.columns[col].lanes.insert(lane, activity);
            if let Some(pos) = number(&cell["jumpGap"]) {
                index.gap_targets.push((slot, lane, pos));
            }
            if let Some(pos) = number(&cell["jumpReview"]) {
                index.review.push((slot, lane, pos));
            }
            if let Some(pos) = number(&cell["firstQuestion"]) {
                index.question_targets.push((slot, lane, pos));
            }
            if let Some(pos) = number(&cell["firstMatch"]) {
                index.match_targets.push((slot, lane, pos));
            }
            if let Some(pos) = number(&cell["firstMissing"]) {
                index.missing_targets.push((slot, lane, pos));
            }
        }
        // Unloaded dates are navigable immediately. Resolve the wallet only
        // once its viewport arrives, without disclosing it in the overview.
        for (i, b) in self.buckets.iter().enumerate() {
            if self.window.contains(&i) {
                continue;
            }
            if b.gaps > 0 {
                index.gap_targets.push((b.slot, usize::MAX, 0));
            }
            if b.reviews > 0 {
                index.review.push((b.slot, usize::MAX, 0));
            }
            if b.questions > 0 {
                index.question_targets.push((b.slot, usize::MAX, 0));
            }
            if b.matches > 0 {
                index.match_targets.push((b.slot, usize::MAX, 0));
            }
            if b.missing > 0 {
                index.missing_targets.push((b.slot, usize::MAX, 0));
            }
        }
        index.gap_targets.sort_unstable();
        index.review.sort_unstable();
        index.question_targets.sort_unstable();
        index.match_targets.sort_unstable();
        index.missing_targets.sort_unstable();
        index
    }

    fn request(&self, h: &Timeline) -> Option<Read> {
        if !self.ready {
            return Some(Read::Overview);
        }
        if self.buckets.is_empty() {
            return None;
        }
        // The columns on screen can still belong to the calendar this one replaces.
        let own;
        let index = if h.retained.is_some() {
            own = self.index(h.scale);
            &own
        } else {
            h.index.get()?
        };
        let visible = h.visible.get().clamp(1, 12).min(index.columns.len());
        let position = h.position(index, visible);
        let first = position.floor() as usize;
        let end = (position.ceil() as usize + visible).min(index.columns.len());
        if self.window.start > first.saturating_sub(1)
            || self.window.end < (end + 1).min(index.columns.len())
        {
            return Some(Read::Window(
                first.saturating_sub(3)..(end + 3).min(index.columns.len()),
            ));
        }
        if h.retained.is_some() {
            return None;
        }
        let selection = h.selected.as_ref()?;
        let activity = h.activity()?;
        let pos = self.wanted.unwrap_or(h.event_pos).min(activity.total - 1);
        // Keep enough rows on both sides to scroll through a fetch.
        if activity.total == 1
            || (self.event(selection, pos.saturating_sub(24)).is_some()
                && self
                    .event(selection, (pos + 24).min(activity.total - 1))
                    .is_some())
        {
            return None;
        }
        let offset = pos
            .saturating_sub(SLICE / 3)
            .min(activity.total.saturating_sub(SLICE));
        Some(Read::Slice(selection.0, selection.1.clone(), offset))
    }

    fn args(&self, base: &str, scale: Scale, page: &Page) -> Option<Value> {
        let mut args: Value = serde_json::from_str(base).ok()?;
        let mut opts = json!({"scale":scale.key()});
        args["limit"] = json!(500);
        match &page.read {
            Read::Overview => {}
            Read::Window(range) => {
                opts["collateral"] = json!(true);
                opts["slots"] = json!(
                    self.buckets
                        .get(range.clone())?
                        .iter()
                        .map(|b| b.slot.key(scale))
                        .collect::<Vec<_>>()
                );
            }
            Read::Slice(slot, name, offset) => {
                opts["slots"] = json!([slot.key(scale)]);
                opts["wallet"] = json!(name);
                opts["offset"] = json!(offset);
                args["limit"] = json!(SLICE);
            }
        }
        if !self.detours.is_empty() {
            opts["detours"] = json!(self.detours);
        }
        if !self.snapshot.is_empty() {
            opts["snapshot"] = json!(self.snapshot);
        }
        if let Some(c) = &page.cursor {
            args["cursor"] = json!(c);
        }
        args["timeline"] = opts;
        Some(args)
    }

    fn accept(&mut self, mut page: Page, data: &Value, scale: Scale) -> Option<()> {
        let snapshot = data["snapshot"].as_str()?;
        if snapshot.is_empty()
            || (!self.snapshot.is_empty() && snapshot != self.snapshot)
            || data["scale"] != scale.key()
        {
            return None;
        }
        self.snapshot = snapshot.to_owned();
        let field = match page.read {
            Read::Overview => "buckets",
            Read::Window(_) => "cells",
            Read::Slice(..) => "events",
        };
        page.records.extend_from_slice(data[field].as_array()?);
        page.rows
            .extend(data["txs"].as_array()?.iter().map(Row::parse));
        if data["hasMore"] == true && !matches!(page.read, Read::Slice(..)) {
            let next = data["nextCursor"].as_str()?;
            if next.is_empty() || Some(next) == page.cursor.as_deref() {
                return None;
            }
            page.cursor = Some(next.to_owned());
            self.continuation = Some(page);
            return Some(());
        }
        match page.read {
            Read::Overview => {
                let mut buckets = vec![];
                let mut total = 0usize;
                for item in page.records {
                    let slot = Slot::parse(&item["slot"], scale)?;
                    let count = number(&item["count"])?;
                    let gaps = number(&item["gaps"])?;
                    let reviews = number(&item["reviews"])?;
                    let questions = number(&item["questions"]).unwrap_or(0);
                    let matches = number(&item["matches"]).unwrap_or(0);
                    let missing = number(&item["missing"]).unwrap_or(0);
                    if count == 0
                        || gaps > reviews
                        || reviews > count
                        || questions + matches > count
                        || missing > count
                        || buckets.last().is_some_and(|b: &Bucket| b.slot >= slot)
                    {
                        return None;
                    }
                    total = total.checked_add(count)?;
                    buckets.push(Bucket {
                        slot,
                        count,
                        gaps,
                        reviews,
                        questions,
                        matches,
                        missing,
                    });
                }
                self.buckets = buckets;
                self.wallets = data["wallets"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|w| Some(w.as_str()?.to_owned()))
                    .collect();
                self.total = total;
                self.ready = true;
            }
            Read::Window(range) => {
                self.cells = page.records;
                let lanes = self.cells.iter().filter_map(|c| c["lane"].as_str());
                self.wallets.extend(lanes.map(str::to_owned));
                self.previews = page.rows;
                self.window = range;
            }
            Read::Slice(slot, name, start) => {
                let mut rows = page
                    .rows
                    .into_iter()
                    .map(|r| (r.id.clone(), r))
                    .collect::<BTreeMap<_, _>>();
                let mut events = vec![];
                let mut next = vec![];
                for item in page.records {
                    if number(&item["pos"])? != start + events.len()
                        || item["lane"] != name
                        || Slot::parse(&item["slot"], scale)? != slot
                    {
                        return None;
                    }
                    events.push(rows.remove(item["id"].as_str()?)?);
                    next.push(
                        [
                            "nextGap",
                            "nextReview",
                            "nextQuestion",
                            "nextMatch",
                            "nextMissing",
                        ]
                        .map(|name| number(&item[name])),
                    );
                }
                if events.is_empty() {
                    return None;
                }
                self.events = events;
                self.next = next;
                self.slice = Some((slot, name, start));
            }
        }
        Some(())
    }
}

/// Sets the calendar aside. A re-read of the same query keeps the old one on
/// screen until its replacement can show the same dates.
fn retire(h: &mut Timeline, same: Option<&str>) {
    let old = h.calendar.take();
    if same.is_none() && h.retained.take().is_some() || old.is_some() {
        h.invalidate();
    }
    if let Some(old) = old
        && old.loaded()
        && same == Some(old.key.as_str())
        && h.retained.is_none()
    {
        h.retained = Some(old);
    }
}

pub(in crate::transactions) fn poll(app: &mut App) -> bool {
    let ui = &mut app.txs;
    let h = &mut ui.timeline;
    if !ui.has_more
        || h.calendar
            .as_ref()
            .is_some_and(|c| c.generation != ui.generation || c.detours != h.detours())
    {
        retire(h, ui.has_more.then_some(ui.list_key.as_str()));
    }
    if !h.open
        || ui.expanded
        || !ui.has_more
        || ui.refreshing
        || ui.loading_more
        || ui.list != ListState::Ready
        || ui.list_key.is_empty()
        || !ui.queue.is_empty()
        || app.locked
        || app.switching()
        || app.busy.syncing
        || app.prefs.hide_shares()
        || crate::txdetail::view::page_hidden(app)
        || app.route.path() != "/transactions"
    {
        return false;
    }
    if app
        .txs
        .timeline
        .retained
        .as_ref()
        .is_some_and(|c| c.key != app.txs.list_key)
    {
        retire(&mut app.txs.timeline, None);
    }
    let ui = &app.txs;
    let h = &ui.timeline;
    // A composite wallet breakdown or two chart constraints can require
    // extra client-side filtering. Never advertise broader SQL totals.
    let f = &ui.filters;
    let local_filter = ui.filtered.len() != ui.rows.len()
        || f.breakdown.as_ref().is_some_and(|b| !b.network && !b.leg)
        || f.chart.as_ref().is_some_and(|c| {
            (c.segment.is_some() && f.flow.is_some())
                || (c.external && c.segment.is_none() && f.quick.is_some())
        });
    if local_filter || h.calendar.as_ref().is_some_and(|c| c.fallback) {
        if local_filter {
            retire(&mut app.txs.timeline, None);
        }
        return super::navigation::prefetch(app);
    }
    if h.calendar
        .as_ref()
        .is_some_and(|c| c.pending.is_some() || c.failed)
    {
        return false;
    }
    if h.remote().is_some() {
        h.index(ui);
    }
    let ui = &mut app.txs;
    let h = &mut ui.timeline;
    let read = h
        .calendar
        .as_ref()
        .map_or(Some(Read::Overview), |c| c.request(h));
    let detours = h.detours().to_vec();
    let c = h.calendar.get_or_insert_with(|| Calendar {
        generation: ui.generation,
        key: ui.list_key.clone(),
        detours,
        ..Default::default()
    });
    let Some(page) = c.continuation.take().or_else(|| {
        read.map(|read| Page {
            read,
            cursor: None,
            records: vec![],
            rows: vec![],
        })
    }) else {
        return false;
    };
    let Some(args) = c.args(&ui.list_key, h.scale, &page) else {
        c.failed = true;
        return true;
    };
    let ticket = app.send_ticket(KIND, args, "txs.timeline");
    app.txs.timeline.calendar.as_mut().unwrap().pending = Some((ticket, page));
    true
}

pub(in crate::transactions) fn reply(app: &mut App, r: &Reply) {
    let h = &app.txs.timeline;
    if !h.calendar.as_ref().is_some_and(|c| {
        c.generation == app.txs.generation
            && c.pending.as_ref().is_some_and(|(t, _)| t.answers(app))
    }) {
        return;
    }
    let h = &mut app.txs.timeline;
    let c = h.calendar.as_mut().unwrap();
    let (_, page) = c.pending.take().unwrap();
    let slice = matches!(page.read, Read::Slice(..));
    if r.error_detail["code"] == "stale_timeline" {
        let key = c.key.clone();
        retire(h, Some(&key));
        app.txs.list_key.clear();
        return;
    }
    if r.error.is_some() || c.accept(page, &r.data, h.scale).is_none() {
        if !c.ready && r.error_detail["code"] == "validation" {
            c.fallback = true;
        } else {
            c.failed = true;
        }
        h.retained = None;
        h.invalidate();
        return;
    }
    if c.loaded() {
        h.retained = None;
    }
    if slice || c.continuation.is_some() {
        return;
    }
    h.invalidate();
    if h.retained.is_none()
        && let Some((date, goal)) = h.pending_jump
    {
        let index = app.txs.timeline.index(&app.txs);
        if let Some(&(_, lane, pos)) = index
            .targets(goal)
            .iter()
            .find(|(slot, lane, _)| *slot == date && *lane < index.wallets.len())
        {
            let wallet = index.wallets[lane].clone();
            app.txs.timeline.select(date, wallet, pos);
        }
    }
}
