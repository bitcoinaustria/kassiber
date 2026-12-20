//! Compact, desktop-only slices of the public, bounded observation. A step
//! represents a specific output and its spender, never a value allocation.
use super::*;

const LIMIT: usize = 12;
const HOPS: usize = 3;
const EXTRA_INPUTS: usize = 6;
const EXTRA_OUTPUTS: usize = 3;

// The bounded graph may contain just one predecessor of a three-input
// transaction. Only the public transaction feature can give the full counts.
fn cardinalities(analysis: &Value) -> BTreeMap<&str, &Value> {
    let mut result = BTreeMap::new();
    for row in list(field(analysis, "transaction_features")) {
        let features = list(field(field(row, "features"), "features"));
        let mut matches = features.iter().filter(|f| text(f, "code") == "cardinality");
        let Some(feature) = matches.next() else {
            continue;
        };
        if matches.next().is_none() && text(feature, "availability") == "observed" {
            result.insert(text(row, "subject"), field(feature, "value"));
        }
    }
    result
}

pub(super) fn examples(analysis: &Value, owned: &BTreeSet<String>) -> Value {
    let nodes: BTreeMap<_, _> = list(field(analysis, "nodes"))
        .iter()
        .filter(|n| {
            text(n, "chain") == "bitcoin"
                && text(n, "status") == "observed"
                && !text(n, "network").is_empty()
                && !text(n, "id").is_empty()
        })
        .map(|n| (text(n, "id"), n))
        .collect();
    let mut created = BTreeMap::new();
    let mut spent = BTreeMap::new();
    for e in list(field(analysis, "edges")) {
        let (a, b) = (text(e, "source"), text(e, "target"));
        let (Some(left), Some(right)) = (nodes.get(a), nodes.get(b)) else {
            continue;
        };
        if text(e, "status") != "observed"
            || text(e, "evidence_level") != "observed"
            || text(left, "network") != text(right, "network")
        {
            continue;
        }
        let (index, output, tx) = match (text(e, "kind"), text(left, "kind"), text(right, "kind")) {
            ("creates", "transaction", "output") => (&mut created, b, a),
            ("spends", "output", "transaction") => (&mut spent, a, b),
            _ => continue,
        };
        // A disagreement cannot be resolved by iteration order.
        index
            .entry(output)
            .and_modify(|value| {
                if *value != Some(tx) {
                    *value = None
                }
            })
            .or_insert(Some(tx));
    }
    let mut parents: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    // A spend can be observed at the edge of the local graph even if its
    // creator is outside the result. It counts as an input, never as a hop.
    let mut incoming: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (&out, &spender) in &spent {
        let Some(tx) = spender else { continue };
        if created
            .get(out)
            .is_some_and(|c| c.is_none() || *c == Some(tx))
        {
            continue;
        }
        incoming.entry(tx).or_default().push(out);
    }
    let mut outputs: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (&out, &creator) in &created {
        let Some(tx) = creator else { continue };
        outputs.entry(tx).or_default().push(out);
        if let Some(&Some(end)) = spent.get(out) {
            if tx != end {
                parents.entry(end).or_default().push((tx, out))
            }
        }
    }
    // Start at an observed spend relevant to this book. Only the choice of
    // example uses private knowledge. Neither branch gets an owner label.
    let mut candidates = Vec::new();
    for (&end, inputs) in &parents {
        let spends_own = incoming[end].iter().any(|o| owned.contains(*o));
        if !spends_own
            && !outputs
                .get(end)
                .is_some_and(|v| v.iter().any(|o| owned.contains(*o)))
        {
            continue;
        }
        // Prefer a traceable predecessor, not the lexicographically first
        // input of a large consolidation. Pin the second leg after tracing.
        let Some(&first) = inputs
            .iter()
            .filter(|(_, o)| !spends_own || owned.contains(*o))
            .max_by_key(|(tx, _)| parents.contains_key(tx))
        else {
            continue;
        };

        let mut path = vec![first];
        let mut seen = BTreeSet::from([end, first.0]);
        while path.len() < HOPS {
            let Some(previous) = parents.get(path.last().unwrap().0) else {
                break;
            };
            let Some(&leg) = previous
                .iter()
                .filter(|(tx, _)| !seen.contains(tx))
                .max_by_key(|(tx, _)| parents.contains_key(tx))
            else {
                break;
            };
            seen.insert(leg.0);
            path.push(leg);
        }
        let second = inputs.iter().copied().find(|(tx, _)| !seen.contains(tx));
        if path.len() == 1 && second.is_none() {
            continue;
        }
        path.reverse();
        candidates.push((path, second, end, spends_own, incoming[end].len()));
    }
    candidates.sort_by_key(|(path, b, _, own, len)| {
        std::cmp::Reverse((
            *own,
            b.is_some() && path.len() > 1,
            path.len(),
            b.is_some(),
            std::cmp::Reverse(*len),
        ))
    });
    let sizes = cardinalities(analysis);
    let shape = |tx: &str| {
        let Some(&size) = sizes.get(tx) else {
            return Value::Null;
        };
        let inputs = text_number(field(size, "inputs"));
        let created = text_number(field(size, "outputs"));
        if inputs < incoming.get(tx).map_or(1, Vec::len)
            || created < outputs.get(tx).map_or(1, Vec::len)
        {
            return Value::Null;
        }
        dict([("inputs", count(inputs)), ("outputs", count(created))])
    };
    Value::List(
        candidates
            .into_iter()
            .take(LIMIT)
            .map(|(path, second, end, own, inputs)| {
                let leg = |(tx, out): (&str, &str), previous: Option<&str>| {
                    let alternatives = outputs[tx].iter().copied().filter(|o| *o != out);
                    let side_inputs = previous.map_or(&[][..], |_| incoming[tx].as_slice());
                    let extra = side_inputs.iter().copied().filter(|&o| Some(o) != previous);
                    dict([
                        ("tx", s(tx)),
                        ("out", s(out)),
                        ("cardinality", shape(tx)),
                        ("amount_msat", field(nodes[out], "amount_msat").clone()),
                        (
                            "other_input_count",
                            count(side_inputs.len().saturating_sub(1)),
                        ),
                        ("other_inputs", strings(extra.take(EXTRA_INPUTS))),
                        ("others", strings(alternatives.take(EXTRA_OUTPUTS))),
                        ("other_count", count(outputs[tx].len() - 1)),
                    ])
                };
                let highlighted = path.last().unwrap().1;
                let other_inputs = incoming[end]
                    .iter()
                    .copied()
                    .filter(|&out| out != highlighted && second.is_none_or(|(_, b)| b != out))
                    .take(EXTRA_INPUTS);
                let steps = path
                    .iter()
                    .enumerate()
                    .map(|(i, &step)| leg(step, i.checked_sub(1).map(|k| path[k].1)));
                dict([
                    ("steps", Value::List(steps.collect())),
                    (
                        "second",
                        second.map(|step| leg(step, None)).unwrap_or(Value::Null),
                    ),
                    ("end", s(end)),
                    ("end_cardinality", shape(end)),
                    ("other_inputs", strings(other_inputs)),
                    ("spends_own", Value::Bool(own)),
                    ("known_inputs", count(inputs)),
                ])
            })
            .collect(),
    )
}
