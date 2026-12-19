//! Compact, desktop-only slices of the public, bounded observation. A step
//! represents a specific output and its spender, never a value allocation.
use super::*;

const LIMIT: usize = 12;
const HOPS: usize = 3;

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
        let spends_own = inputs.iter().any(|(_, o)| owned.contains(*o));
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
        candidates.push((path, second, end, spends_own, inputs.len()));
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
    Value::List(
        candidates
            .into_iter()
            .take(LIMIT)
            .map(|(path, second, end, own, inputs)| {
                let leg = |(tx, out): (&str, &str)| {
                    let alternatives: Vec<_> =
                        outputs[tx].iter().copied().filter(|o| *o != out).collect();
                    dict([
                        ("tx", s(tx)),
                        ("out", s(out)),
                        ("amount_msat", field(nodes[out], "amount_msat").clone()),
                        ("others", strings(alternatives.iter().take(3))),
                        ("other_count", count(alternatives.len())),
                    ])
                };
                dict([
                    ("steps", Value::List(path.into_iter().map(leg).collect())),
                    ("second", second.map(leg).unwrap_or(Value::Null)),
                    ("end", s(end)),
                    ("spends_own", Value::Bool(own)),
                    ("known_inputs", count(inputs)),
                ])
            })
            .collect(),
    )
}
