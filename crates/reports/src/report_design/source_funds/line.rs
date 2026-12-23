//! The recorded way as a line with stations. A station is one wallet, each dot
//! in it one entry, and the connections keep their recorded evidence.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
pub struct Station {
    pub name: String,
    pub years: String,
    /// What it passes on. Printed where the line has branches.
    pub amount: String,
    /// Entries in this wallet, in a row or, with `beside`, next to each other.
    pub entries: usize,
    pub inner: &'static str,
    pub beside: bool,
    /// Several stations folded into one.
    pub folded: bool,
    pub column: usize,
    pub lane: usize,
}

#[derive(Clone, Debug)]
pub struct Track {
    pub from: usize,
    pub to: usize,
    pub style: &'static str,
    /// The lanes it keeps to in the columns it only passes.
    pub via: Vec<usize>,
}

/// The last station is always the declared amount.
#[derive(Clone, Debug)]
pub struct Line {
    pub stations: Vec<Station>,
    pub tracks: Vec<Track>,
    pub columns: usize,
    pub lanes: usize,
    pub legend: Vec<(&'static str, &'static str)>,
    pub entry: &'static str,
}

/// One entry of the saved path, with the wallet's whole name: two names that
/// only start alike are two wallets.
pub(super) struct Entry {
    pub wallet: String,
    pub years: Option<(i64, i64)>,
}
pub(super) struct Hop {
    pub from: usize,
    pub to: usize,
    pub style: &'static str,
    pub amount: i128,
}

const LANES: usize = 4;
/// Three or four rows of stations on the page.
const COLUMNS: usize = 16;

fn plain(style: &str) -> bool {
    matches!(style, "wallet" | "confirmed")
}
/// The least a run of connections rests on.
fn weaker(a: &'static str, b: &'static str) -> &'static str {
    ["gap", "confirmed", "shared", "wallet"]
        .into_iter()
        .find(|s| *s == a || *s == b)
        .unwrap_or(a)
}

struct Group {
    station: Station,
    years: Option<(i64, i64)>,
}
struct Path {
    groups: BTreeMap<usize, Group>,
    hops: Vec<Hop>,
    end: usize,
}

impl Path {
    fn inbound(&self, g: usize) -> impl Iterator<Item = &Hop> {
        self.hops.iter().filter(move |h| h.to == g)
    }
    fn outbound(&self, g: usize) -> impl Iterator<Item = &Hop> {
        self.hops.iter().filter(move |h| h.from == g)
    }
    /// Put `gone` into `kept`, joining connections that then coincide.
    fn join(&mut self, kept: usize, gone: usize) {
        let Some(old) = self.groups.remove(&gone) else {
            return;
        };
        if let Some(group) = self.groups.get_mut(&kept) {
            group.station.entries += old.station.entries;
            group.station.inner = weaker(group.station.inner, old.station.inner);
            group.years = match (group.years, old.years) {
                (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.max(b.1))),
                (a, b) => a.or(b),
            };
        }
        let mut hops: Vec<Hop> = Vec::new();
        for mut h in std::mem::take(&mut self.hops) {
            for end in [&mut h.from, &mut h.to] {
                if *end == gone {
                    *end = kept;
                }
            }
            if h.from == h.to {
                continue;
            }
            match hops.iter_mut().find(|o| (o.from, o.to) == (h.from, h.to)) {
                Some(same) => {
                    same.style = weaker(same.style, h.style);
                    same.amount += h.amount;
                }
                None => hops.push(h),
            }
        }
        self.hops = hops;
    }

    /// One wallet's consecutive entries are one station.
    fn join_stays(&mut self) -> bool {
        let next = self.hops.iter().find_map(|h| {
            (h.to != self.end
                && plain(h.style)
                && self.groups[&h.from].station.name == self.groups[&h.to].station.name
                && !self.groups[&h.from].station.beside
                && !self.groups[&h.to].station.beside
                && self.outbound(h.from).count() == 1
                && self.inbound(h.to).count() == 1)
                .then_some((h.from, h.to, h.style))
        });
        let Some((kept, gone, style)) = next else {
            return false;
        };
        if let Some(group) = self.groups.get_mut(&kept) {
            group.station.inner = weaker(group.station.inner, style);
        }
        self.join(kept, gone);
        true
    }

    /// Entries of one wallet that go to the same place in the same way are one
    /// station too. The table keeps them apart.
    fn join_siblings(&mut self) -> bool {
        let mut seen: BTreeMap<_, usize> = BTreeMap::new();
        let twins = self.groups.keys().find_map(|&g| {
            let mut out = self.outbound(g);
            let (Some(only), None) = (out.next(), out.next()) else {
                return None;
            };
            if g == self.end || only.style == "gap" {
                return None;
            }
            // Side by side there is no line that could show a weaker link inside.
            if self.groups[&g].station.inner != "wallet" {
                return None;
            }
            let key = (&self.groups[&g].station.name, only.to, only.style);
            seen.insert(key, g).map(|first| (first, g))
        });
        let Some((kept, gone)) = twins else {
            return false;
        };
        self.join(kept, gone);
        if let Some(group) = self.groups.get_mut(&kept) {
            group.station.beside = true;
        }
        true
    }

    /// Columns counted back from the end. `None` for a cycle.
    fn distance(&self) -> Option<BTreeMap<usize, usize>> {
        let mut distance = BTreeMap::new();
        while distance.len() < self.groups.len() {
            let (g, d) = self.groups.keys().find_map(|&g| {
                if distance.contains_key(&g) {
                    return None;
                }
                let next = self
                    .outbound(g)
                    .map(|h| distance.get(&h.to).map(|d: &usize| d + 1))
                    .collect::<Option<Vec<_>>>()?;
                Some((g, next.into_iter().max().unwrap_or(0)))
            })?;
            distance.insert(g, d);
        }
        Some(distance)
    }

    /// Fold the middle of long runs until the page has room. A run has one way
    /// in and out of every station; it never crosses a declared gap or mixes
    /// shared transactions with ordinary transfers.
    fn fold(&mut self, more: impl Fn(usize) -> String) -> Option<()> {
        for keep in [4, 2, 1] {
            let columns = |p: &Self| p.distance().map(|d| d.values().max().map_or(0, |m| m + 1));
            if columns(self)? <= COLUMNS {
                return Some(());
            }
            let inside = |p: &Self, g: usize| {
                let mut ways = p.inbound(g).chain(p.outbound(g));
                match (ways.next(), ways.next(), ways.next()) {
                    (Some(a), Some(b), None) => {
                        let inner = p.groups[&g].station.inner;
                        a.to == b.from
                            && (plain(a.style) && plain(b.style)
                                || a.style == "shared" && b.style == "shared" && inner == "wallet")
                    }
                    _ => false,
                }
            };
            for first in self.groups.keys().copied().collect::<Vec<_>>() {
                if !self.groups.contains_key(&first)
                    || !inside(self, first)
                    || self.inbound(first).any(|h| inside(self, h.from))
                {
                    continue;
                }
                let mut run = vec![first];
                while let Some(to) = self.outbound(run[run.len() - 1]).next().map(|h| h.to) {
                    if !inside(self, to) {
                        break;
                    }
                    run.push(to);
                }
                if run.len() < 2 * keep + 2 {
                    continue;
                }
                let middle = &run[keep..run.len() - keep];
                let style = middle
                    .iter()
                    .flat_map(|&g| self.inbound(g).chain(self.outbound(g)))
                    .map(|h| h.style)
                    .chain(middle.iter().map(|g| self.groups[g].station.inner))
                    .reduce(weaker)?;
                let count = middle
                    .iter()
                    .map(|g| {
                        let station = &self.groups[g].station;
                        if station.folded {
                            station.column
                        } else {
                            1
                        }
                    })
                    .sum();
                let kept = middle[0];
                for &gone in &middle[1..] {
                    self.join(kept, gone);
                }
                for h in &mut self.hops {
                    if h.from == kept || h.to == kept {
                        h.style = style;
                    }
                }
                let station = &mut self.groups.get_mut(&kept)?.station;
                station.name = more(count);
                station.folded = true;
                // Holds the count until the columns are set.
                station.column = count;
            }
        }
        (self.distance()?.values().max()? < &COLUMNS).then_some(())
    }
}

/// `None` where the way has no single end, turns back or needs more lanes than
/// a reader can follow.
pub(super) fn draw(
    entries: &[Entry],
    hops: Vec<Hop>,
    end: (usize, String),
    amount: impl Fn(i128) -> String,
    more: impl Fn(usize) -> String,
) -> Option<Line> {
    let used: BTreeSet<_> = hops.iter().flat_map(|h| [h.from, h.to]).collect();
    if hops.is_empty() || !used.contains(&end.0) {
        return None;
    }
    let mut path = Path {
        groups: used
            .iter()
            .map(|&g| {
                let station = Station {
                    name: entries[g].wallet.clone(),
                    years: String::new(),
                    amount: String::new(),
                    entries: 1,
                    inner: "wallet",
                    beside: false,
                    folded: false,
                    column: 0,
                    lane: 0,
                };
                let years = entries[g].years;
                (g, Group { station, years })
            })
            .collect(),
        hops,
        end: end.0,
    };
    // A cycle would never settle into columns.
    path.distance()?;
    while path.join_stays() || path.join_siblings() {}
    path.fold(more)?;
    let distance = path.distance()?;
    if used
        .iter()
        .any(|g| *g != end.0 && path.groups.contains_key(g) && path.outbound(*g).count() == 0)
    {
        return None;
    }
    let columns = distance.values().max()? + 1;
    let column = |g: usize| columns - 1 - distance[&g];

    // From the end backwards each stop keeps the lane it leads to, the larger
    // amount first, so the main way stays straight.
    let mut lane: BTreeMap<usize, usize> = BTreeMap::from([(end.0, 0)]);
    let mut tracks: Vec<Track> = Vec::new();
    let mut taken = vec![BTreeSet::new(); columns];
    taken[columns - 1].insert(0);
    let free = |taken: &mut Vec<BTreeSet<usize>>, column: usize, wanted: usize| {
        let lane = (wanted..)
            .find(|l| !taken[column].contains(l))
            .unwrap_or(wanted);
        taken[column].insert(lane);
        lane
    };
    for at in (0..columns).rev() {
        let mut here: Vec<_> = path
            .groups
            .keys()
            .copied()
            .filter(|&g| column(g) == at)
            .collect();
        let main = |g: usize| {
            path.outbound(g)
                .max_by_key(|h| (h.amount, std::cmp::Reverse(h.to)))
                .map(|h| (h.to, h.amount))
        };
        here.sort_by_key(|&g| {
            let (to, amount) = main(g).unwrap_or((g, 0));
            (lane.get(&to).copied(), std::cmp::Reverse(amount), g)
        });
        for g in here {
            if g != end.0 {
                let wanted = main(g).and_then(|(to, _)| lane.get(&to).copied())?;
                let own = free(&mut taken, at, wanted);
                lane.insert(g, own);
            }
            // Ways that pass earlier columns need their own lane there.
            let mut inbound: Vec<_> = path.inbound(g).collect();
            inbound.sort_by_key(|h| (std::cmp::Reverse(h.amount), h.from));
            for h in inbound {
                let mut via: Vec<_> = (column(h.from) + 1..at)
                    .rev()
                    .map(|c| free(&mut taken, c, lane[&g]))
                    .collect();
                via.reverse();
                tracks.push(Track {
                    from: h.from,
                    to: g,
                    style: h.style,
                    via,
                });
            }
        }
    }
    let lanes = taken.iter().flatten().max()? + 1;
    if lanes > LANES {
        return None;
    }
    let passed: BTreeMap<usize, i128> = path
        .groups
        .keys()
        .map(|&g| (g, path.outbound(g).map(|h| h.amount).sum()))
        .collect();
    let mut order: Vec<usize> = path.groups.keys().copied().collect();
    order.sort_by_key(|g| (column(*g), lane[g]));
    let place: BTreeMap<_, _> = order.iter().enumerate().map(|(i, g)| (*g, i)).collect();
    let mut stations = Vec::new();
    for g in &order {
        let group = path.groups.remove(g)?;
        let mut station = group.station;
        station.name = compact_label(&station.name, 22);
        if *g == end.0 {
            station.name = end.1.clone();
            station.amount = amount(
                path.hops
                    .iter()
                    .filter(|h| h.to == *g)
                    .map(|h| h.amount)
                    .sum(),
            );
        } else if lanes > 1 {
            station.amount = amount(passed[g]);
        }
        station.years = match group.years {
            Some((a, b)) if a == b => a.to_string(),
            Some((a, b)) => format!("{a} – {b}"),
            None => String::new(),
        };
        station.column = columns - 1 - distance[g];
        station.lane = lane[g];
        stations.push(station);
    }
    for track in &mut tracks {
        track.from = place[&track.from];
        track.to = place[&track.to];
    }
    tracks.sort_by_key(|t| (t.from, t.to));
    Some(Line {
        stations,
        tracks,
        columns,
        lanes,
        legend: Vec::new(),
        entry: "",
    })
}

impl Line {
    pub(super) fn styles(&self) -> BTreeSet<&'static str> {
        let inner = self
            .stations
            .iter()
            .filter(|s| s.entries > 1 && !s.beside && !s.folded)
            .map(|s| s.inner);
        self.tracks.iter().map(|t| t.style).chain(inner).collect()
    }

    pub(in crate::report_design) fn data(&self) -> Value {
        let count = |v: usize| n(v as f64);
        obj([
            ("t", s("line")),
            ("columns", count(self.columns)),
            ("lanes", count(self.lanes)),
            ("entry", s(self.entry)),
            (
                "stations",
                Value::List(
                    self.stations
                        .iter()
                        .map(|p| {
                            obj([
                                ("name", s(&p.name)),
                                ("years", s(&p.years)),
                                ("amount", s(&p.amount)),
                                ("entries", count(p.entries)),
                                ("inner", s(p.inner)),
                                ("beside", Value::Bool(p.beside)),
                                ("folded", Value::Bool(p.folded)),
                                ("column", count(p.column)),
                                ("lane", count(p.lane)),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "tracks",
                Value::List(
                    self.tracks
                        .iter()
                        .map(|t| {
                            obj([
                                ("from", count(t.from)),
                                ("to", count(t.to)),
                                ("style", s(t.style)),
                                (
                                    "via",
                                    Value::List(t.via.iter().map(|l| count(*l)).collect()),
                                ),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "legend",
                Value::List(
                    self.legend
                        .iter()
                        .map(|&(style, label)| obj([("style", s(style)), ("label", s(label))]))
                        .collect(),
                ),
            ),
        ])
    }
}
