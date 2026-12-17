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
    if legs.is_empty() || legs.len() > 14 {
        return None;
    }
    // Do not imply all-to-all connectivity at a many-to-many wallet.
    let groups: BTreeSet<_> = group.iter().copied().collect();
    let mut rank = vec![0usize; nodes.len()];
    let mut pending = groups.clone();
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
    while !pending.is_empty() {
        let g = *pending.iter().find(|&&g| {
            legs.iter()
                .filter(|l| group[l.to] == g)
                .all(|l| !pending.contains(&group[l.from]))
        })?;
        pending.remove(&g);
        for l in legs.iter().filter(|l| group[l.from] == g) {
            let next = group[l.to];
            rank[next] = rank[next].max(rank[g] + 1);
        }
    }
    let columns = rank[dest] + 1;
    if !(2..=8).contains(&columns) {
        return None;
    }
    legs.sort_by_key(|l| (rank[group[l.from]], group[l.from], group[l.to]));
    let mut lanes = vec![Vec::new(); columns];
    for &g in &groups {
        lanes[rank[g]].push(g);
    }
    // Give a shorter parallel path its own empty lane through each
    // intervening column. It cannot pass through an unrelated wallet.
    let mut segments = Vec::new();
    for l in &legs {
        let (mut a, b) = (group[l.from], group[l.to]);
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
    if rows > 4 {
        return None;
    }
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
            if g >= nodes.len() {
                continue;
            }
            let style = if g == dest {
                "target"
            } else if source(g) {
                "source"
            } else if legs
                .iter()
                .any(|l| l.style == "shared" && (group[l.from] == g || group[l.to] == g))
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
                name: compact_label(&name(g), 22),
                reference: refs.get(&text(nodes[g], "id"))?.clone(),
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
        page_break: true,
        lead: if legs.len() == 1 {
            String::new()
        } else {
            t("sof.journey_guide").into()
        },
        ..section("journey", t("sof.path.title"), blocks)
    })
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
