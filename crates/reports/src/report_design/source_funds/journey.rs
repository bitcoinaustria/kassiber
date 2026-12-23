//! A single payment path at the selected disclosure level. Geometry never determines money.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
pub struct Sankey {
    /// Connections without a disclosed weight use lines and point markers.
    pub schematic: bool,
    // All coordinates are in column / row units. One scale for all amounts.
    pub columns: usize,
    pub rows: usize,
    pub nodes: Vec<Stop>,
    pub bands: Vec<Band>,
    pub legend: Vec<(&'static str, &'static str)>,
}

#[derive(Clone, Debug)]
pub struct Stop {
    pub name: String,
    pub reference: String,
    pub style: &'static str,
    pub x: usize,
    pub y: f64,
    pub height: f64,
}

#[derive(Clone, Debug)]
pub struct Band {
    pub style: &'static str,
    pub x: usize,
    pub start: f64,
    pub end: f64,
    pub width: f64,
}

impl Sankey {
    pub(in crate::report_design) fn data(&self) -> Value {
        obj([
            ("t", s("sankey")),
            ("schematic", Value::Bool(self.schematic)),
            ("columns", n(self.columns as f64)),
            ("rows", n(self.rows as f64)),
            (
                "legend",
                Value::List(
                    self.legend
                        .iter()
                        .map(|&(style, label)| obj([("style", s(style)), ("label", s(label))]))
                        .collect(),
                ),
            ),
            (
                "nodes",
                Value::List(
                    self.nodes
                        .iter()
                        .map(|p| {
                            obj([
                                ("name", s(&p.name)),
                                ("reference", s(&p.reference)),
                                ("style", s(p.style)),
                                ("x", n(p.x as f64)),
                                ("y", n(p.y)),
                                ("height", n(p.height)),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "bands",
                Value::List(
                    self.bands
                        .iter()
                        .map(|b| {
                            obj([
                                ("style", s(b.style)),
                                ("x", n(b.x as f64)),
                                ("start", n(b.start)),
                                ("end", n(b.end)),
                                ("width", n(b.width)),
                            ])
                        })
                        .collect(),
                ),
            ),
        ])
    }
}

struct Leg<'a> {
    from: usize,
    to: usize,
    style: &'static str,
    edge: &'a Value,
    amount: i128,
}

/// A connection as drawn, between two stops of the picture.
struct Hop {
    from: usize,
    to: usize,
    style: &'static str,
    amount: i128,
}
/// Stops the picture folds into one. The table still lists each of them.
struct More {
    count: usize,
    sources: bool,
}
struct Picture {
    hops: Vec<Hop>,
    rank: Vec<usize>,
    more: BTreeMap<usize, More>,
}

const COLUMNS: usize = 8;
const ROWS: usize = 4;

/// Columns by the longest way from a source. `None` for a cycle.
fn ranks(hops: &[Hop], stops: usize) -> Option<Vec<usize>> {
    let mut rank = vec![0usize; stops];
    let mut pending: BTreeSet<_> = hops.iter().flat_map(|h| [h.from, h.to]).collect();
    while !pending.is_empty() {
        let g = *pending
            .iter()
            .find(|&&g| hops.iter().all(|h| h.to != g || !pending.contains(&h.from)))?;
        pending.remove(&g);
        for h in hops.iter().filter(|h| h.from == g) {
            rank[h.to] = rank[h.to].max(rank[g] + 1);
        }
    }
    Some(rank)
}

/// The most stops side by side, counting the lanes of paths that pass a column.
fn width(hops: &[Hop], rank: &[usize]) -> usize {
    let mut lanes = vec![0usize; rank.iter().max().map_or(1, |m| m + 1)];
    for g in hops
        .iter()
        .flat_map(|h| [h.from, h.to])
        .collect::<BTreeSet<_>>()
    {
        lanes[rank[g]] += 1;
    }
    for h in hops {
        for lane in &mut lanes[rank[h.from] + 1..rank[h.to]] {
            *lane += 1;
        }
    }
    lanes.into_iter().max().unwrap_or(0)
}

/// Fold what does not fit on the page: first the smaller of many sources that
/// enter at one stop, then the middle of a long run of transfers. Neither
/// joins unrelated branches or hides a declared gap, and a folded run shows
/// its weakest evidence. A path that stays too large has no picture.
fn fit(mut hops: Vec<Hop>, stops: usize, dest: usize) -> Option<Picture> {
    let mut next = stops;
    let mut more = BTreeMap::new();
    let mut rank = ranks(&hops, next)?;
    if width(&hops, &rank) > ROWS {
        for keep in [ROWS - 1, 1] {
            let entries: BTreeSet<_> = hops.iter().map(|h| (h.to, h.style)).collect();
            for (to, style) in entries {
                let mut leaves: Vec<_> = (0..hops.len())
                    .filter(|&i| {
                        let h = &hops[i];
                        (h.to, h.style) == (to, style)
                            && style != "gap"
                            && hops.iter().filter(|o| o.from == h.from).count() == 1
                            && hops.iter().all(|o| o.to != h.from)
                    })
                    .collect();
                if leaves.len() < keep + 2 {
                    continue;
                }
                // The largest keep their names; an earlier fold joins this one.
                leaves.sort_by_key(|&i| {
                    let h = &hops[i];
                    (
                        more.contains_key(&h.from),
                        std::cmp::Reverse(h.amount),
                        h.from,
                    )
                });
                let folded: BTreeSet<_> = leaves.split_off(keep).into_iter().collect();
                let amount = folded
                    .iter()
                    .try_fold(0i128, |sum, &i| sum.checked_add(hops[i].amount))?;
                let count = folded
                    .iter()
                    .map(|&i| more.get(&hops[i].from).map_or(1, |m: &More| m.count))
                    .sum();
                let mut i = 0;
                hops.retain(|_| {
                    i += 1;
                    !folded.contains(&(i - 1))
                });
                hops.push(Hop {
                    from: next,
                    to,
                    style,
                    amount,
                });
                more.insert(
                    next,
                    More {
                        count,
                        sources: true,
                    },
                );
                next += 1;
            }
            rank = ranks(&hops, next)?;
            if width(&hops, &rank) <= ROWS {
                break;
            }
        }
    }
    if rank[dest] >= COLUMNS {
        // A stop inside a run has one way in and one way out, and a shared
        // transaction never folds together with an ordinary transfer.
        let inner = |hops: &[Hop], g: usize| {
            let mut before = hops.iter().filter(|h| h.to == g);
            let mut after = hops.iter().filter(|h| h.from == g);
            match (before.next(), before.next(), after.next(), after.next()) {
                (Some(a), None, Some(b), None) => {
                    let plain = |h: &Hop| matches!(h.style, "wallet" | "confirmed");
                    (plain(a) && plain(b)) || (a.style == "shared" && b.style == "shared")
                }
                _ => false,
            }
        };
        // The first and last stop of a run keep their names while that fits.
        for ends in [1, 0] {
            for first in 0..rank.len() {
                let Some(entry) = hops.iter().position(|h| h.to == first) else {
                    continue;
                };
                if !inner(&hops, first) || inner(&hops, hops[entry].from) {
                    continue;
                }
                // The stop before the run, the run, and the stop after it.
                let mut way = vec![hops[entry].from, first];
                loop {
                    let last = way[way.len() - 1];
                    way.push(hops.iter().find(|h| h.from == last)?.to);
                    if !inner(&hops, way[way.len() - 1]) {
                        break;
                    }
                }
                let kept = 1 + ends;
                if way.len() < 2 * kept + 2 {
                    continue;
                }
                let middle = &way[kept..way.len() - kept];
                let (before, after) = (way[kept - 1], way[way.len() - kept]);
                let touched = |h: &Hop| middle.contains(&h.from) || middle.contains(&h.to);
                let style = hops
                    .iter()
                    .filter(|h| touched(h))
                    .map(|h| h.style)
                    .find(|s| *s == "confirmed")
                    .unwrap_or(hops[entry].style);
                let into = hops.iter().find(|h| h.to == middle[0])?.amount;
                let out = hops
                    .iter()
                    .find(|h| h.from == middle[middle.len() - 1])?
                    .amount;
                let count = middle
                    .iter()
                    .map(|g| more.get(g).map_or(1, |m: &More| m.count))
                    .sum();
                hops.retain(|h| !touched(h));
                for (from, to, amount) in [(before, next, into), (next, after, out)] {
                    hops.push(Hop {
                        from,
                        to,
                        style,
                        amount,
                    });
                }
                more.insert(
                    next,
                    More {
                        count,
                        sources: false,
                    },
                );
                next += 1;
            }
            rank = ranks(&hops, next)?;
            if rank[dest] < COLUMNS {
                break;
            }
        }
    }
    (rank[dest] < COLUMNS && rank[dest] > 0 && width(&hops, &rank) <= ROWS).then_some(Picture {
        hops,
        rank,
        more,
    })
}

/// Collapse only directly connected, proven internal movements of one
/// wallet. A common name alone must never join two unrelated branches.
pub(super) fn overview(
    report: &Value,
    refs: &BTreeMap<String, String>,
    lang: Lang,
    sats: bool,
    show_links: bool,
) -> Option<Section> {
    let flow = value(report, "simplified_flow");
    let target = value(report, "target");
    let asset = text(target, "asset");
    let nodes: Vec<_> = list(flow, "levels")
        .iter()
        .flat_map(|l| list(l, "nodes"))
        .collect();
    let edges = list(flow, "edges");
    if nodes.is_empty()
        || nodes.len() > 256
        || edges.is_empty()
        || edges.len() > 512
        || !list(flow, "deferred_privacy_hops").is_empty()
        || !list(report, "gaps").is_empty()
        || list(value(report, "evidence_grades"), "breakdown")
            .iter()
            .any(|r| text(r, "grade") == "untraced" && truthy(value(r, "amount_msat")))
    {
        return None;
    }
    let mut ids = BTreeMap::new();
    for (i, node) in nodes.iter().enumerate() {
        let id = text(node, "id");
        if !refs.contains_key(&id)
            || ids.insert(id, i).is_some()
            || text(node, "asset") != asset
            || truthy(value(node, "deferred_privacy_hop"))
            || !matches!(text(node, "node_type").as_str(), "source" | "transaction")
            || matches!(
                text(node, "kind").as_str(),
                "missing_history" | "opening_balance_attestation"
            )
        {
            return None;
        }
    }
    let dest = *ids.get(&text(target, "id"))?;
    let graph = value(report, "graph");
    let shared: BTreeSet<_> = list(graph, "edges")
        .iter()
        .filter(|e| truthy(value(e, "shared_transaction")))
        .map(|e| (text(e, "from"), text(e, "to")))
        .collect();
    let source = |i: usize| text(nodes[i], "node_type") == "source";
    let name = |i: usize| text(nodes[i], if source(i) { "label" } else { "wallet" });
    // Keep an entire fan-in or fan-out visible if even one of its
    // allocations is a shared transfer. Collapsing its siblings alone
    // could make a parallel path look like a self-loop.
    let shared_from: BTreeSet<_> = shared.iter().map(|(a, _)| a).collect();
    let shared_to: BTreeSet<_> = shared.iter().map(|(_, b)| b).collect();
    let mut group: Vec<_> = (0..nodes.len()).collect();
    let mut legs = Vec::new();
    for e in edges {
        let pair = (text(e, "from"), text(e, "to"));
        let a = *ids.get(&pair.0)?;
        let b = *ids.get(&pair.1)?;
        let amount = py_str(value(e, "amount_msat")).parse::<i128>().ok()?;
        if a == dest
            || a == b
            || source(b)
            || amount <= 0
            || text(e, "asset") != asset
            || truthy(value(e, "deferred_privacy_hop"))
        {
            return None;
        }
        let style = match text(e, "evidence_grade").as_str() {
            "owner_declared_gap" => "gap",
            "owner_confirmed" => "confirmed",
            "declared_source" if source(a) => "source",
            "proven" if source(a) => "source",
            "proven"
                if shared.contains(&pair)
                    || matches!(text(e, "link_type").as_str(), "coinjoin" | "payjoin") =>
            {
                "shared"
            }
            "proven" => "wallet",
            _ => return None,
        };
        if style == "wallet"
            && !shared_from.contains(&pair.0)
            && !shared_to.contains(&pair.1)
            && b != dest
            && truthy(value(nodes[a], "wallet"))
            && name(a) == name(b)
            && text(nodes[a], "kind") == "inbound"
            && text(nodes[b], "kind") == "outbound"
            && matches!(
                text(e, "link_type").as_str(),
                "self_transfer" | "exchange_transfer"
            )
        {
            let (left, right) = (group[a], group[b]);
            for g in &mut group {
                if *g == right {
                    *g = left;
                }
            }
        } else {
            legs.push(Leg {
                from: a,
                to: b,
                style,
                edge: e,
                amount,
            });
        }
    }
    if legs.is_empty() {
        return None;
    }
    // Do not imply all-to-all connectivity at a many-to-many wallet.
    let groups: BTreeSet<_> = group.iter().copied().collect();
    for &g in &groups {
        let incoming: BTreeSet<_> = legs
            .iter()
            .filter(|l| group[l.to] == g)
            .map(|l| l.to)
            .collect();
        let outgoing: BTreeSet<_> = legs
            .iter()
            .filter(|l| group[l.from] == g)
            .map(|l| l.from)
            .collect();
        if incoming.is_empty() != source(g)
            || outgoing.is_empty() != (g == dest)
            || (incoming.len() > 1 && outgoing.len() > 1)
        {
            return None;
        }
    }
    let hops: Vec<_> = legs
        .iter()
        .map(|l| Hop {
            from: group[l.from],
            to: group[l.to],
            style: l.style,
            amount: l.amount,
        })
        .collect();
    // The table follows the whole path, whatever the picture folds.
    let place = ranks(&hops, nodes.len())?;
    legs.sort_by_key(|l| (place[group[l.from]], group[l.from], group[l.to]));
    let picture = fit(hops, nodes.len(), dest)?;
    let (hops, mut rank) = (picture.hops, picture.rank);
    let known = rank.len();
    let columns = rank[dest] + 1;
    let mut lanes = vec![Vec::new(); columns];
    let drawn: BTreeSet<_> = hops.iter().flat_map(|h| [h.from, h.to]).collect();
    for &g in &drawn {
        lanes[rank[g]].push(g);
    }
    // Give a shorter parallel path its own empty lane through each
    // intervening column. It cannot pass through an unrelated wallet.
    let mut segments = Vec::new();
    for l in &hops {
        let (mut a, b) = (l.from, l.to);
        for (x, lane) in lanes.iter_mut().enumerate().take(rank[b]).skip(rank[a] + 1) {
            let spacer = rank.len();
            rank.push(x);
            lane.push(spacer);
            segments.push((a, spacer, l));
            a = spacer;
        }
        segments.push((a, b, l));
    }
    let rows = lanes.iter().map(Vec::len).max()?;
    let mut received = vec![0_i128; rank.len()];
    let mut sent = received.clone();
    for &(a, b, l) in &segments {
        sent[a] = sent[a].checked_add(l.amount)?;
        received[b] = received[b].checked_add(l.amount)?;
    }
    let max = *received.iter().chain(&sent).max()?;
    let scale = |amount: i128| amount as f64 / max as f64;
    let mut centers = vec![0.; rank.len()];
    let mut stops = Vec::new();
    for (x, lane) in lanes.iter().enumerate() {
        for (i, &g) in lane.iter().enumerate() {
            let y = i as f64 + (rows - lane.len()) as f64 / 2.;
            centers[g] = y;
            if g >= known {
                continue;
            }
            let more = picture.more.get(&g);
            let style = if g == dest {
                "target"
            } else if more.map_or_else(|| source(g), |m| m.sources) {
                "source"
            } else if hops
                .iter()
                .any(|l| l.style == "shared" && (l.from == g || l.to == g))
            {
                "shared"
            } else {
                "wallet"
            };
            stops.push(Stop {
                x,
                y,
                height: scale(received[g].max(sent[g])),
                style,
                name: match more {
                    Some(m) => lang.tf(
                        if m.sources {
                            "sof.more_sources"
                        } else {
                            "sof.more_stops"
                        },
                        &[("count", &m.count.to_string())],
                    ),
                    None => compact_label(&name(g), 22),
                },
                reference: match more {
                    Some(_) => String::new(),
                    None => refs.get(&text(nodes[g], "id"))?.clone(),
                },
            });
        }
    }
    let mut left: Vec<_> = received.iter().map(|&v| -scale(v) / 2.).collect();
    let mut right: Vec<_> = sent.iter().map(|&v| -scale(v) / 2.).collect();
    let mut bands = Vec::new();
    segments.sort_by(|(a, b, _), (c, d, _)| {
        rank[*a]
            .cmp(&rank[*c])
            .then(centers[*a].total_cmp(&centers[*c]))
            .then(centers[*b].total_cmp(&centers[*d]))
    });
    for (a, b, l) in segments {
        let width = scale(l.amount);
        bands.push(Band {
            x: rank[a],
            start: centers[a] + (right[a] + width / 2.) * 0.42,
            end: centers[b] + (left[b] + width / 2.) * 0.42,
            width,
            style: l.style,
        });
        right[a] += width;
        left[b] += width;
    }
    let t = |key: &str| lang.t(key);
    let endpoint = |i: usize| {
        format!(
            "{}  {}",
            refs[&text(nodes[i], "id")],
            compact_label(&name(i), 32)
        )
    };
    let unit = if sats { "sats" } else { &asset };
    let caption = |style: &str| match style {
        "gap" => t("sof.grade.owner_declared_gap"),
        "confirmed" => t("sof.grade.owner_confirmed"),
        "shared" => t("sof.joint"),
        "source" => t("sof.col.source"),
        _ => t("sof.transfer"),
    };
    let legend = ["source", "wallet", "shared", "confirmed", "gap"]
        .into_iter()
        .filter(|&style| legs.iter().any(|l| l.style == style))
        .map(|style| (style, caption(style)))
        .collect();
    let rows_data = legs.iter().map(|l| {
        vec![
            Cell::Text(endpoint(l.from)),
            Cell::Text(endpoint(l.to)),
            exact_quantity(value(l.edge, "amount_msat"), sats),
            Cell::Text(caption(l.style).into()),
        ]
    });
    let mut milestones = Vec::new();
    if legs
        .iter()
        .all(|l| matches!(l.style, "source" | "shared" | "wallet"))
    {
        for &g in lanes
            .iter()
            .flatten()
            .filter(|&&g| g < nodes.len() && !source(g))
        {
            for incoming in [true, false] {
                let branch: Vec<_> = legs
                    .iter()
                    .filter(|l| group[if incoming { l.to } else { l.from }] == g)
                    .collect();
                if !(2..=3).contains(&branch.len()) {
                    continue;
                }
                let mut wallets = BTreeSet::new();
                let parts: Vec<_> = branch
                    .iter()
                    .map(|l| {
                        let wallet = compact_label(&name(if incoming { l.from } else { l.to }), 32);
                        wallets.insert(wallet.clone());
                        let amount =
                            exact_quantity(value(l.edge, "amount_msat"), sats).display(lang);
                        format!("{wallet} ({amount} {unit})")
                    })
                    .collect();
                if wallets.len() != parts.len() {
                    continue;
                }
                let title = lang.tf(
                    if incoming { "sof.merge" } else { "sof.split" },
                    &[("wallet", &compact_label(&name(g), 32))],
                );
                milestones.push(fact("stage", &title, Cell::Text(parts.join("  ·  "))));
            }
        }
    }
    let mut blocks = vec![Block::Sankey(Sankey {
        schematic: false,
        columns,
        rows,
        nodes: stops,
        bands,
        legend,
    })];
    if legs.iter().any(|l| l.style == "gap") {
        blocks.push(Block::Note {
            text: t("sof.gap_band").into(),
            accent: true,
        });
    }
    if !milestones.is_empty()
        && ((!show_links || rows <= 2) && milestones.len() <= 4
            || rows == 3 && milestones.len() <= 3 && legs.len() <= 13)
    {
        blocks.push(Block::Facts(milestones));
    }
    if show_links {
        blocks.push(Block::Table(table(
            "journey_legs",
            String::new(),
            vec![
                col("from", t("sof.col.from"), Kind::Text, 1.35),
                col("to", t("sof.col.to"), Kind::Text, 1.35),
                col(
                    "amount",
                    format!("{} ({unit})", t("col.amount")),
                    Kind::Btc,
                    1.0,
                ),
                col("type", t("col.kind"), Kind::Text, 1.05),
            ],
            rows_data.collect(),
        )));
    }
    Some(Section {
        lead: if legs.len() == 1 {
            String::new()
        } else {
            t("sof.journey_guide").into()
        },
        ..section("journey", t("sof.path.title"), blocks)
    })
}

/// One source category as the summary prints it.
pub(super) struct Origin<'a> {
    pub name: &'a str,
    pub amount: String,
    pub msat: &'a Value,
    pub known: bool,
}

/// The summary's opening picture: each source category flows into the
/// declared amount, with the recorded deductions beside it. It draws only
/// figures the page states in words, and nothing unless they add up.
pub(super) fn origins(
    sources: &[Origin],
    destination: (&str, String, &Value),
    deductions: &str,
    show: impl Fn(u64) -> String,
) -> Option<Block> {
    const MOST: usize = 5;
    let msat = |v: &Value| match v {
        Value::Int(n) => u64::try_from(n.clone()).ok().filter(|v| *v > 0),
        _ => None,
    };
    let amounts = sources
        .iter()
        .map(|source| msat(source.msat))
        .collect::<Option<Vec<_>>>()?;
    let gross = amounts
        .iter()
        .try_fold(0u64, |sum, v| sum.checked_add(*v))?;
    let target = msat(destination.2)?;
    let rest = gross.checked_sub(target)?;
    if sources.is_empty() || sources.len() > MOST {
        return None;
    }
    // One scale: a band as wide as the whole is 0.42 of a row (the template's
    // full band), so stacked bands meet the node they enter edge to edge.
    const BAND: f64 = 0.42;
    let share = |v: u64| v as f64 / gross as f64;
    let rows = if rest > 0 {
        sources.len().max(2)
    } else {
        sources.len()
    };
    let center = (rows - 1) as f64 / 2.;
    let top = center - (sources.len() - 1) as f64 / 2.;
    let mut nodes = Vec::new();
    let mut bands = Vec::new();
    let mut entered = -0.5;
    for (i, (source, amount)) in sources.iter().zip(&amounts).enumerate() {
        let style = if source.known { "source" } else { "gap" };
        let (y, width) = (top + i as f64, share(*amount));
        nodes.push(Stop {
            name: source.name.into(),
            reference: source.amount.clone(),
            style,
            x: 0,
            y,
            height: width,
        });
        bands.push(Band {
            style,
            x: 0,
            start: y,
            end: center + (entered + width / 2.) * BAND,
            width,
        });
        entered += width;
    }
    let mut stop = |name: &str, amount: String, style, x, y, height| {
        nodes.push(Stop {
            name: name.into(),
            reference: amount,
            style,
            x,
            y,
            height,
        });
    };
    if rest == 0 {
        stop(destination.0, destination.1, "target", 1, center, 1.);
    } else {
        // The sources meet, then split into the amount and what was deducted.
        stop("", String::new(), "wallet", 1, center, 1.);
        let mut left = -0.5;
        for (name, amount, style, y, value) in [
            (destination.0, destination.1, "target", center - 0.5, target),
            (deductions, show(rest), "wallet", center + 0.5, rest),
        ] {
            let width = share(value);
            stop(name, amount, style, 2, y, width);
            bands.push(Band {
                style: "wallet",
                x: 1,
                start: center + (left + width / 2.) * BAND,
                end: y,
                width,
            });
            left += width;
        }
    }
    Some(Block::Sankey(Sankey {
        schematic: false,
        columns: if rest == 0 { 2 } else { 3 },
        rows,
        nodes,
        bands,
        legend: vec![],
    }))
}

/// Only the frozen coarse route and already disclosed endpoint totals enter
/// this diagram. No names, graph IDs, topology, or hidden weights are read.
pub(super) fn compact(
    route: &Value,
    origin: (&str, String, &Value),
    destination: (&str, String),
    lang: Lang,
    sats: bool,
    detailed: bool,
) -> Option<Vec<Block>> {
    let kind = text(route, "route");
    let parallel = match kind.as_str() {
        "parallel" => true,
        "ordinary" | "shared" => false,
        _ => return None,
    };
    let t = |key: &str| lang.t(key);
    let amounts = value(route, "amounts");
    let weighted = parallel && detailed && truthy(amounts);
    let mut width = if parallel { 0.5 } else { 1.0 };
    let mut annotation = String::new();
    let unit = if sats { "sats" } else { "BTC" };
    if weighted {
        let amount = |key| {
            py_str(value(amounts, key))
                .parse::<u64>()
                .ok()
                .filter(|v| *v > 0)
        };
        let shared = amount("shared_msat")?;
        let ordinary = amount("ordinary_msat")?;
        let total = shared.checked_add(ordinary)?;
        width = shared as f64 / total as f64;
        if let Value::Int(gross) = origin.2 {
            let prior = u64::try_from(gross.clone()).ok()?.checked_sub(total)?;
            if prior > 0 {
                let amount = exact_quantity(&Value::Int(prior.into()), sats).display(lang);
                annotation = lang.tf("sof.path.prior", &[("amount", &format!("{amount} {unit}"))]);
                annotation.push(' ');
            }
        }
    } else if parallel {
        annotation = t("sof.path.schematic").into();
    }
    let display = |key| {
        if weighted {
            let amount = exact_quantity(value(amounts, key), sats).display(lang);
            format!("{amount} {unit}")
        } else {
            String::new()
        }
    };
    if weighted {
        annotation.push_str(&lang.tf("sof.path.before_fee", &[("fee", &display("fee_msat"))]));
    }
    let center = if parallel { 0.5 } else { 0.0 };
    let mut nodes = vec![
        Stop {
            x: 0,
            y: center,
            height: 1.,
            name: origin.0.into(),
            reference: origin.1,
            style: "source",
        },
        Stop {
            x: 2,
            y: center,
            height: 1.,
            name: destination.0.into(),
            reference: destination.1,
            style: "target",
        },
    ];
    let mut bands = vec![];
    let mut offset = -0.5;
    for row in 0..if parallel { 2 } else { 1 } {
        let (style, label, portion, caption) = if row == 1 {
            (
                "wallet",
                t("sof.path.other"),
                1. - width,
                display("ordinary_msat"),
            )
        } else if kind == "ordinary" {
            ("wallet", t("sof.transfer"), 1., String::new())
        } else {
            ("shared", t("sof.shared"), width, display("shared_msat"))
        };
        let y = row as f64;
        let edge = if weighted {
            center + (offset + portion / 2.) * 0.42
        } else {
            center
        };
        nodes.push(Stop {
            x: 1,
            y,
            height: portion,
            name: label.into(),
            reference: caption,
            style,
        });
        for (x, start, end) in [(0, edge, y), (1, y, edge)] {
            bands.push(Band {
                x,
                start,
                end,
                width: portion,
                style,
            });
        }
        offset += portion;
    }
    let mut blocks = vec![Block::Sankey(Sankey {
        schematic: !weighted,
        columns: 3,
        rows: if parallel { 2 } else { 1 },
        nodes,
        bands,
        legend: vec![],
    })];
    if !annotation.is_empty() {
        blocks.push(note(annotation));
    }
    Some(blocks)
}
