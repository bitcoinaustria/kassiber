//! A one-hop view of the same bounded result as the map and table. Each
//! connector represents one returned edge, never an allocation across a tx.
mod view;
pub(super) use view::{pager, view};

use super::model::{AResult, Query, Sel};
use super::st;
use crate::app::App;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};

const PER_SIDE: usize = 3;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Position {
    node: usize,
    pages: [usize; 2],
}

#[derive(Clone, Copy)]
struct Link {
    edge: usize,
    other: usize,
}

#[derive(Default)]
pub(super) struct Flow {
    pub active: bool,
    index: HashMap<String, usize>,
    links: Vec<[Vec<Link>; 2]>,
    current: Position,
    start: usize,
    history: VecDeque<Position>,
    finding: Option<String>,
    candidates: std::collections::HashSet<usize>,
    members: Vec<usize>,
    example: bool,
}

impl Flow {
    pub fn new(r: &AResult, hint: Option<&Value>) -> Self {
        let index: HashMap<_, _> = r
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id.clone(), i))
            .collect();
        let mut links = vec![[vec![], vec![]]; r.nodes.len()];
        for (edge, e) in r.edges.iter().enumerate() {
            if let (Some(&from), Some(&to)) = (index.get(&e.source), index.get(&e.target)) {
                links[from][1].push(Link { edge, other: to });
                links[to][0].push(Link { edge, other: from });
            }
        }
        let hint = hint.filter(|f| {
            let inv = &f["investigation"];
            !r.snapshot_id.is_empty()
                && inv["snapshot_id"] == r.snapshot_id
                && Query::from_json(&inv["query"]).key() == r.query.key()
        });
        let sources: std::collections::HashSet<_> = hint
            .and_then(|f| f["source_ids"].as_array())
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        // Hypotheses connect outputs, not the transaction that anchors
        // the finding. Mark only endpoints of the actual returned evidence.
        let mut candidates = std::collections::HashSet::new();
        for e in &r.edges {
            if e.kind == "hypothesis" && sources.contains(e.id.as_str()) {
                if let Some(&node) = index.get(&e.target) {
                    candidates.insert(node);
                }
                if hint.is_some_and(|f| f["code"] == "common_input_control")
                    && let Some(&node) = index.get(&e.source)
                {
                    candidates.insert(node);
                }
            }
        }
        for side in links.iter_mut().flatten() {
            side.sort_by_key(|l| {
                let edge = &r.edges[l.edge];
                (
                    !sources.contains(edge.id.as_str()),
                    !candidates.contains(&l.other),
                    matches!(edge.kind.as_str(), "hypothesis" | "custody"),
                )
            });
        }
        let subject = r.subject_node_id().and_then(|id| index.get(&id).copied());
        // A script can identify multiple outputs. The exact finding, never
        // similarity of labels or amounts, establishes its returned members.
        let mut members = vec![];
        if let Some(f) = hint
            && let Some(id) = f["id"].as_str().filter(|id| !id.is_empty())
            && let Some(row) = r
                .list("findings")
                .iter()
                .chain(r.list("patterns"))
                .find(|x| x["id"] == id)
            && let Some(nodes) = row["node_ids"].as_array()
        {
            members = nodes
                .iter()
                .filter_map(|n| index.get(n.as_str()?).copied())
                .collect();
            members.sort_unstable();
            members.dedup();
        }
        // A wider trace can return more outputs than the original report,
        // changing its group id. Only use the core's exact in-result matches.
        if r.query
            .subject
            .as_deref()
            .is_some_and(|s| s.starts_with("script:"))
            && !r.list("script_match_ids").is_empty()
        {
            members = r
                .list("script_match_ids")
                .iter()
                .filter_map(|id| index.get(id.as_str()?).copied())
                .collect();
            members.sort_unstable();
            members.dedup();
        }
        let target = subject.or_else(|| members.first().copied());
        let start = target.unwrap_or_else(|| {
            // An unfiltered overview opens on a connected example. Prefer
            // transactions with both sides visible and few enough links to fit.
            (0..links.len())
                .max_by_key(|&i| {
                    let sides = &links[i];
                    let count = sides[0].len() + sides[1].len();
                    (
                        count > 0,
                        sides.iter().all(|l| !l.is_empty()),
                        r.nodes[i].kind == "transaction",
                        sides.iter().all(|l| l.len() <= PER_SIDE),
                        count,
                        std::cmp::Reverse(i),
                    )
                })
                .unwrap_or_default()
        });
        let example = target.is_none();
        let overview = r.query.mode == "overview" && r.query.subject.is_none();
        let active = !r.nodes.is_empty()
            && r.query.mode != "path"
            && (target.is_some()
                || (overview && !r.edges.is_empty() && r.nodes.len() > 12 && hint.is_none()));
        Self {
            active,
            candidates,
            index,
            links,
            start,
            current: Position {
                node: start,
                ..Default::default()
            },
            members,
            example,
            finding: hint
                .filter(|_| !example)
                .and_then(|f| f["code"].as_str())
                .map(str::to_owned),
            ..Default::default()
        }
    }

    pub fn shows(&self, r: &AResult, kind: &str) -> bool {
        self.visible(0).iter().chain(self.visible(1)).any(|l| {
            let category = match r.edges[l.edge].kind.as_str() {
                "hypothesis" => "hypothesis",
                "custody" => "custody",
                _ => "physical",
            };
            category == kind
        })
    }

    pub fn focus(&self, r: &AResult) -> Option<Sel> {
        r.nodes
            .get(self.current.node)
            .filter(|_| self.available() && (!self.example || self.current.node != self.start))
            .map(|n| Sel::node(n.id.clone()))
    }

    pub fn available(&self) -> bool {
        !self.links.is_empty()
    }

    /// An entry from the validated trail is a new starting point. The
    /// overview's automatic example was never visited by the user.
    pub fn start_at(&mut self, id: &str) {
        if let Some(&node) = self.index.get(id) {
            self.start = node;
            self.current = Position {
                node,
                ..Default::default()
            };
            self.example = false;
            self.history.clear();
        }
    }

    pub fn follow_id(&mut self, id: &str) {
        if let Some(&node) = self.index.get(id) {
            self.follow(node);
        }
    }

    fn follow(&mut self, node: usize) {
        if self.current.node == node || node >= self.links.len() {
            return;
        }
        if self.history.len() >= 64 {
            self.history.pop_front();
        }
        self.history.push_back(self.current);
        self.current = Position {
            node,
            ..Default::default()
        };
    }

    fn visible(&self, side: usize) -> &[Link] {
        let links = &self.links[self.current.node][side];
        let first = self.current.pages[side] * PER_SIDE;
        &links[first.min(links.len())..(first + PER_SIDE).min(links.len())]
    }
}

fn navigate(app: &mut App, change: impl FnOnce(&mut Flow)) {
    let s = st(app);
    change(&mut s.flow);
    let Some(node) = s
        .result
        .as_ref()
        .and_then(|r| r.nodes.get(s.flow.current.node))
    else {
        return;
    };
    let sel = Sel::node(node.id.clone());
    if s.sel.is_some() {
        super::select(app, sel);
    } else {
        super::graph::on_select(app, &sel);
    }
}

#[cfg(test)]
mod tests;
