//! Reconstruct possible sequences of existing events. Nothing here creates a
//! custody edge, estimates a missing quantity or selects inventory lots.
use super::*;
use std::collections::VecDeque;

const DAY: i64 = 86_400_000_000;
const WINDOW: usize = 12;

#[derive(Clone, Copy)]
struct Leg {
    at: i64,
    amount: i64,
    // Observations outside the economic list can compete but never become steps.
    event: Option<usize>,
}

#[derive(Default)]
struct Side {
    all: Vec<Leg>,
    equal: BTreeMap<i64, Vec<Leg>>,
}
impl Side {
    fn push(&mut self, leg: Leg) {
        self.all.push(leg);
        self.equal.entry(leg.amount).or_default().push(leg);
    }
    fn sort(&mut self) {
        self.all.sort_by_key(|l| l.at);
        for legs in self.equal.values_mut() {
            legs.sort_by_key(|l| l.at);
        }
    }
    fn window(&self, leg: Leg, forward: bool, exact: bool) -> &[Leg] {
        let list = if exact {
            self.equal.get(&leg.amount).map_or(&[][..], Vec::as_slice)
        } else {
            &self.all
        };
        let (lo, hi) = if forward {
            (leg.at, leg.at.saturating_add(DAY))
        } else {
            (leg.at.saturating_sub(DAY), leg.at)
        };
        &list[list.partition_point(|l| l.at < lo)..list.partition_point(|l| l.at <= hi)]
    }
}

#[derive(Default)]
struct Node {
    previous: Vec<usize>,
    next: Vec<usize>,
    open_before: Option<&'static str>,
    open_after: Option<&'static str>,
}
impl Node {
    fn open(&self) -> bool {
        self.open_before.is_some() || self.open_after.is_some()
    }

    fn stop(&mut self, forward: bool, reason: &'static str) {
        if forward {
            self.open_after = Some(reason);
        } else {
            self.open_before = Some(reason);
        }
    }
    fn neighbors(&self) -> impl Iterator<Item = usize> + '_ {
        self.previous.iter().chain(&self.next).copied()
    }
}

pub(super) struct Graph(Vec<Node>);

impl Graph {
    pub(super) fn build(events: &[Event], obs: &BTreeMap<String, Observation>) -> Self {
        let mut owners = BTreeMap::new();
        for (i, event) in events.iter().enumerate() {
            let v = &event.body;
            let source = obs.get(field(&v["out"], "transaction_id"));
            let target = obs.get(field(&v["in"], "transaction_id"));
            let eligible = !event.boundary
                && v["partial"] != true
                && v["estimated"] != true
                && source.is_none_or(|o| !o.inbound)
                && target.is_none_or(|o| o.inbound)
                && [source, target].into_iter().flatten().all(|o| {
                    !o.boundary && o.network.is_some() && !o.at.is_empty() && !o.wallet.is_empty()
                })
                && source
                    .zip(target)
                    .is_none_or(|(a, b)| instant(&a.at) <= instant(&b.at));
            for o in [source, target].into_iter().flatten() {
                owners
                    .entry(&o.id)
                    .and_modify(|owner| *owner = None)
                    .or_insert(eligible.then_some(i));
            }
        }
        let mut accounts = BTreeMap::new();
        for o in obs.values() {
            let Some(at) = instant(&o.at) else { continue };
            let (credits, debits) = accounts
                .entry((&o.wallet, &o.asset, &o.rail, &o.network))
                .or_insert_with(|| (Side::default(), Side::default()));
            let side = if o.inbound { credits } else { debits };
            side.push(Leg {
                at,
                amount: o.movement,
                event: owners.get(&o.id).copied().flatten(),
            });
        }
        let mut graph = Self((0..events.len()).map(|_| Node::default()).collect());
        for (credits, debits) in accounts.values_mut() {
            credits.sort();
            debits.sort();
            graph.connect(credits, debits, true);
            graph.connect(debits, credits, false);
        }
        graph
    }

    // Look both ways. A split or merge is eligible only when the entire
    // opposite window balances and each child sees just this one parent.
    // No subset search or arbitrary tie-breaks in a busy wallet.
    fn connect(&mut self, here: &Side, there: &Side, forward: bool) {
        for &leg in &here.all {
            let Some(i) = leg.event else { continue };
            let exact = there.window(leg, forward, true);
            let all = there.window(leg, forward, false);
            let candidates = if let [other] = exact {
                if here.window(*other, !forward, true).len() != 1
                    || competing_split(leg, all)
                    || competing_split(*other, here.window(*other, !forward, false))
                {
                    self.0[i].stop(forward, "competing");
                    continue;
                }
                exact
            } else if !exact.is_empty() {
                self.0[i].stop(forward, "competing");
                continue;
            } else if (2..WINDOW).contains(&all.len()) && sum(all) == i128::from(leg.amount) {
                if all
                    .iter()
                    .any(|&child| here.window(child, !forward, false).len() != 1)
                {
                    self.0[i].stop(forward, "competing");
                    continue;
                }
                all
            } else {
                continue;
            };
            if candidates.iter().any(|l| l.event.is_none()) {
                self.0[i].stop(forward, "unavailable");
                continue;
            }
            if candidates
                .iter()
                .any(|l| l.event == Some(i) || l.at == leg.at)
            {
                self.0[i].stop(forward, "unordered");
                continue;
            }
            // A one-to-one connection is inserted from its credit only.
            if !forward && candidates.len() == 1 {
                continue;
            }
            for j in candidates.iter().filter_map(|l| l.event) {
                let (from, to) = if forward { (i, j) } else { (j, i) };
                self.0[from].next.push(to);
                self.0[to].previous.push(from);
            }
        }
    }

    // Group before paging. The newest member stands for the entire component
    // only when we can show every step, including every arm of a split.
    pub(super) fn rows(&self) -> Vec<usize> {
        let mut seen = vec![false; self.0.len()];
        let mut visible = vec![true; self.0.len()];
        let mut members = Vec::new();
        for i in 0..self.0.len() {
            if seen[i] || self.0[i].neighbors().next().is_none() {
                continue;
            }
            members.clear();
            members.push(i);
            seen[i] = true;
            let mut cursor = 0;
            while cursor < members.len() {
                for j in self.0[members[cursor]].neighbors() {
                    if !seen[j] {
                        seen[j] = true;
                        members.push(j);
                    }
                }
                cursor += 1;
            }
            if members.len() <= WINDOW && members.iter().all(|&j| !self.0[j].open()) {
                for &j in &members[1..] {
                    visible[j] = false;
                }
            }
        }
        (0..visible.len()).filter(|&i| visible[i]).collect()
    }

    // The full book determines matches. Only project components touching
    // this page, once each, with a bounded neighborhood for long chains.
    pub(super) fn page(
        &self,
        events: &[Event],
        selected: impl Iterator<Item = usize>,
        grouped: bool,
    ) -> (Vec<Json>, Vec<Json>) {
        let mut routes = Vec::new();
        let mut index = BTreeMap::new();
        let mut page = Vec::new();
        for i in selected {
            let node = &self.0[i];
            let mut v = events[i].body.clone();
            if node.neighbors().next().is_some() {
                if !index.contains_key(&i) {
                    let mut queue = VecDeque::from([i]);
                    let mut members = BTreeSet::new();
                    let mut truncated = false;
                    while let Some(j) = queue.pop_front() {
                        if members.contains(&j) {
                            continue;
                        }
                        if members.len() == WINDOW {
                            truncated = true;
                            break;
                        }
                        members.insert(j);
                        queue.extend(self.0[j].neighbors());
                    }
                    if truncated {
                        index.insert(i, routes.len());
                    } else {
                        for &j in &members {
                            index.insert(j, routes.len());
                        }
                    }
                    routes.push(self.project(events, &members, truncated, grouped));
                }
                v["route_index"] = json!(index[&i]);
                for (key, adj, forward) in [
                    ("possible_previous", &node.previous, false),
                    ("possible_next", &node.next, true),
                ] {
                    if let &[j] = adj.as_slice() {
                        let reverse = if forward {
                            &self.0[j].previous
                        } else {
                            &self.0[j].next
                        };
                        if reverse.len() == 1 {
                            let other = &events[j].body;
                            v[key] = json!({"id":other["id"],"out":other["out"],"in":other["in"],"occurred_at":other["occurred_at"]});
                        }
                    }
                }
            } else if node.open_before.is_some() || node.open_after.is_some() {
                v["route_open"] = json!(node.open_before.or(node.open_after));
            }
            page.push(v);
        }
        (page, routes)
    }

    fn project(
        &self,
        events: &[Event],
        members: &BTreeSet<usize>,
        truncated: bool,
        grouped: bool,
    ) -> Json {
        // Events are sorted newest first. An edge always advances time.
        let mut steps = Vec::new();
        let mut branched = false;
        let open = members.iter().any(|&j| self.0[j].open());
        let grouped = grouped && !truncated && !open;
        for &i in members.iter().rev() {
            let v = &events[i].body;
            let node = &self.0[i];
            let next: Vec<_> = node
                .next
                .iter()
                .filter(|j| members.contains(j))
                .map(|&j| &events[j].body["id"])
                .collect();
            branched |= node.previous.len() > 1 || node.next.len() > 1;
            if grouped {
                // Preserve the public prices, journal and observations that
                // would otherwise have appeared on the individual rows.
                let mut step = v.clone();
                step["next"] = json!(next);
                steps.push(step);
                continue;
            }
            steps.push(
                json!({"id":v["id"],"kind":v["kind"],"provider":v["provider"],
                "market_value":v["market_value"],"occurred_at":v["occurred_at"],"out":v["out"],"in":v["in"],"fees":v["fees"],
                "next":next,"open_before":node.open_before,"open_after":node.open_after}),
            );
        }
        let mut route =
            json!({"status":"possible","steps":steps,"branched":branched,"truncated":truncated});
        if grouped {
            route["grouped"] = json!(true);
        }
        if !truncated && !branched && !open {
            if let Some(rate) = end_rate(&steps[0]["out"], &steps[steps.len() - 1]["in"]) {
                route["effective_rate"] = rate;
            }
        }
        route
    }
}

fn sum(legs: &[Leg]) -> i128 {
    legs.iter().map(|l| i128::from(l.amount)).sum()
}
fn competing_split(leg: Leg, all: &[Leg]) -> bool {
    // Apply the same whole-window split rule after removing the single
    // equal counter-leg. A valid alternative blocks that direct match.
    (3..=WINDOW).contains(&all.len()) && sum(all) == 2 * i128::from(leg.amount)
}

// Observed fiat payment per unit at the opposite end of a linear route.
// The end balances already include deductions. Do not subtract fees again.
fn end_rate(out: &Json, incoming: &Json) -> Option<Json> {
    let (cash, coin) = if out["basis"] == "payment" {
        (out, incoming)
    } else if incoming["basis"] == "payment" {
        (incoming, out)
    } else {
        return None;
    };
    let n = field(coin, "msat").parse::<i64>().ok()?;
    let rate = prices::ratio(&number(field(cash, "amount"))?, &units(n))?;
    let display = if rate >= Decimal::from(1_i64) {
        prices::rounded(&rate)
    } else {
        fixed(&rate)
    };
    Some(
        json!({"amount":fixed(&rate),"display_amount":display,"currency":cash["asset"],"asset":coin["asset"]}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_windows_always_contain_the_current_step_and_reconstruct_both_ways() {
        let n = 500;
        let events: Vec<_> = (0..n)
            .map(|i| Event::new(json!({"id":i.to_string()})))
            .collect();
        let graph = Graph(
            (0..n)
                .map(|i| Node {
                    previous: (i + 1 < n).then_some(i + 1).into_iter().collect(),
                    next: i.checked_sub(1).into_iter().collect(),
                    ..Node::default()
                })
                .collect(),
        );
        assert_eq!(graph.rows(), (0..n).collect::<Vec<_>>());
        let (page, paths) = graph.page(&events, [0, 250, 499].into_iter(), true);
        assert_eq!(paths.len(), 3);
        for (row, path) in page.iter().zip(&paths) {
            assert_eq!(path["truncated"], true);
            let steps = path["steps"].as_array().unwrap();
            assert_eq!(steps.len(), WINDOW);
            assert!(steps.iter().any(|e| e["id"] == row["id"]));
            assert!(steps.windows(2).all(|p| p[0]["next"][0] == p[1]["id"]));
            assert_eq!(steps.last().unwrap()["next"], json!([]));
        }
    }

    #[test]
    fn dense_distinct_movements_still_match_in_bulk() {
        let mut credits = Side::default();
        let mut debits = Side::default();
        for i in 0..500 {
            let amount = 1000 + i as i64;
            credits.push(Leg {
                at: 1,
                amount,
                event: Some(i),
            });
            debits.push(Leg {
                at: 2,
                amount,
                event: Some(i + 500),
            });
        }
        let mut graph = Graph((0..1000).map(|_| Node::default()).collect());
        graph.connect(&credits, &debits, true);
        graph.connect(&debits, &credits, false);
        for i in 0..500 {
            assert_eq!(graph.0[i].next, [i + 500]);
            assert_eq!(graph.0[i + 500].previous, [i]);
        }
    }

    #[test]
    fn dense_equal_amounts_never_pick_an_arbitrary_path() {
        let mut credits = Side::default();
        let mut debits = Side::default();
        for i in 0..500 {
            credits.push(Leg {
                at: 1,
                amount: i64::MAX,
                event: Some(i),
            });
            debits.push(Leg {
                at: 2,
                amount: i64::MAX,
                event: Some(i + 500),
            });
        }
        let mut graph = Graph((0..1000).map(|_| Node::default()).collect());
        graph.connect(&credits, &debits, true);
        graph.connect(&debits, &credits, false);
        assert!(graph.0.iter().all(|n| n.neighbors().next().is_none()
            && (n.open_before.is_some() || n.open_after.is_some())));
    }
}
