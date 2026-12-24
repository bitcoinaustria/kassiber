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
}

/// Places along the way, counted from the sources. `None` for a cycle.
fn places(hops: &[(usize, usize)], stops: usize) -> Option<Vec<usize>> {
    let mut place = vec![0usize; stops];
    let mut pending: BTreeSet<_> = hops.iter().flat_map(|h| [h.0, h.1]).collect();
    while !pending.is_empty() {
        let g = *pending
            .iter()
            .find(|&&g| hops.iter().all(|h| h.1 != g || !pending.contains(&h.0)))?;
        pending.remove(&g);
        for h in hops.iter().filter(|h| h.0 == g) {
            place[h.1] = place[h.1].max(place[g] + 1);
        }
    }
    Some(place)
}

/// Collapse only directly connected, proven internal movements of one
/// wallet. A common name alone must never join two unrelated branches.
pub(super) fn overview(
    report: &Value,
    refs: &BTreeMap<String, String>,
    lang: Lang,
    sats: bool,
    show_links: bool,
    amount_label: &str,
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
    // Received and sent on within one wallet: drawn as one stop, still listed.
    let mut stays = Vec::new();
    // Every connection between two entries, for the line.
    let mut hops = Vec::new();
    // All that reaches the target, also straight from a source.
    let mut received = 0i128;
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
        if b == dest {
            received = received.checked_add(amount)?;
        }
        if !source(a) {
            hops.push(line::Hop {
                from: a,
                to: b,
                style,
                amount,
            });
        }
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
            stays.push(Leg {
                from: a,
                to: b,
                style,
                edge: e,
            });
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
    let pairs: Vec<_> = legs.iter().map(|l| (group[l.from], group[l.to])).collect();
    let place = places(&pairs, nodes.len())?;
    let mut rows: Vec<_> = legs.iter().chain(&stays).collect();
    rows.sort_by_key(|l| {
        let (from, to) = (group[l.from], group[l.to]);
        (place[from], from, from != to, to, l.from, l.to)
    });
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
    let rows_data = rows.iter().map(|l| {
        vec![
            Cell::Text(endpoint(l.from)),
            Cell::Text(endpoint(l.to)),
            exact_quantity(value(l.edge, "amount_msat"), sats),
            Cell::Text(caption(l.style).into()),
        ]
    });
    let year = |i: usize| text(nodes[i], "occurred_at").get(..4)?.parse::<i64>().ok();
    let entries: Vec<_> = (0..nodes.len())
        .map(|i| line::Entry {
            wallet: name(i),
            years: year(i).map(|y| (y, y)),
        })
        .collect();
    // Money that stays with the holder ends at a wallet; a payment ends outside.
    let end = if text(nodes[dest], "kind") == "inbound" && truthy(value(nodes[dest], "wallet")) {
        compact_label(&name(dest), 22)
    } else {
        amount_label.to_owned()
    };
    let mut way = line::draw(
        &entries,
        hops,
        (dest, end, received),
        |msat| {
            let amount = i64::try_from(msat).map_or(Value::Null, |v| Value::Int(v.into()));
            format!("{} {unit}", exact_quantity(&amount, sats).display(lang))
        },
        |count| lang.tf("sof.more_stops", &[("count", &count.to_string())]),
    )?;
    let styles = way.styles();
    way.entry = t("sof.line_entry");
    way.legend = ["wallet", "shared", "confirmed", "gap"]
        .into_iter()
        .filter(|style| styles.contains(style))
        .map(|style| (style, caption(style)))
        .collect();
    let mut blocks = vec![Block::Line(way)];
    if legs.iter().any(|l| l.style == "gap") {
        blocks.push(Block::Note {
            text: t("sof.gap_band").into(),
            accent: true,
        });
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
