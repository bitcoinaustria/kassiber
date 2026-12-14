//! Compact exports never publish the investigation graph. Determine which
//! ordinary transfers can be cited locally, then freeze only selected hashes.
use super::*;
use std::collections::{HashMap, HashSet};

fn hash(row: &Value) -> String {
    text(row, "external_id").trim().to_ascii_lowercase()
}

pub(super) fn withheld(
    inputs: &source_funds_report::Inputs<'_>,
    options: &Value,
) -> HashSet<String> {
    let history = &inputs.history;
    let decisions = value(options, "reveal_overrides");
    let mut hidden: HashSet<_> = history.resolved.rounds.keys().cloned().collect();
    // A receiving wallet may have no privacy marker even though another
    // wallet recorded the very same transaction as collaborative.
    for row in &inputs.active {
        let id = text(row, "id");
        if history.shared_rows.contains(&id)
            || truthy(value(row, "privacy_boundary"))
            || text(decisions, &id) == "hide"
        {
            hidden.insert(hash(row));
        }
    }
    hidden
}

pub(super) fn eligible(row: &Value, hidden: &HashSet<String>) -> bool {
    let raw = text(row, "external_id");
    text(row, "external_id_kind") == "txid"
        && raw.len() == 64
        && raw.bytes().all(|b| b.is_ascii_hexdigit())
        && !hidden.contains(&hash(row))
}

pub(super) fn project(
    conn: &Connection,
    inputs: &source_funds_report::Inputs<'_>,
    report: &mut Value,
    preview: &mut Value,
    target: &Value,
    hidden: &HashSet<String>,
) -> Result<()> {
    let graph = value(report, "graph");
    let ids: HashSet<_> = artifact_csv::list(value(graph, "nodes"))
        .iter()
        .filter(|n| text(n, "node_type") == "transaction")
        .map(|n| text(n, "transaction_id"))
        .collect();
    let rows: Vec<_> = inputs
        .active
        .iter()
        .filter(|r| ids.contains(&text(r, "id")))
        .collect();
    let hashes: HashMap<_, _> = rows
        .iter()
        .map(|r| (format!("tx:{}", text(r, "id")), hash(r)))
        .collect();
    let mut before = HashSet::new();
    let mut after = HashSet::new();
    for edge in artifact_csv::list(value(graph, "edges")) {
        if text(edge, "method") != "utxo_spend" {
            continue;
        }
        let (Some(from), Some(to)) = (
            hashes.get(&text(edge, "from")),
            hashes.get(&text(edge, "to")),
        ) else {
            continue;
        };
        if inputs.history.resolved.rounds.contains_key(to) {
            before.insert(from);
        }
        if inputs.history.resolved.rounds.contains_key(from) {
            after.insert(to);
        }
    }

    let decisions = value(value(report, "report_options"), "reveal_overrides");
    let regtest = truthy(value(preview, "regtest"));
    // Prefer the spend over an arbitrary change output for the local picker.
    let spends: HashMap<_, _> = rows
        .iter()
        .filter(|r| eligible(r, hidden) && text(r, "direction") == "outbound")
        .map(|r| (hash(r), *r))
        .collect();
    let mut seen = HashSet::from([hash(target)]);
    let mut candidates = Vec::new();
    let mut refs = Vec::new();
    let mut txids = Vec::new();
    let mut links = Vec::new();
    // One choice per hash. A selection on any eligible row on this path
    // suffices. The destination has its own switch, even for wallet aliases.
    let selected: HashSet<_> = rows
        .iter()
        .filter(|r| eligible(r, hidden) && text(decisions, &text(r, "id")) == "show")
        .map(|r| hash(r))
        .collect();
    for row in rows {
        if !eligible(row, hidden) {
            continue;
        }
        let id = hash(row);
        if !seen.insert(id.clone()) {
            continue;
        }
        let row = spends.get(&id).copied().unwrap_or(row);
        let role = match (before.contains(&id), after.contains(&id)) {
            (true, false) => "before",
            (false, true) => "after",
            _ => "transfer",
        };
        candidates.push(dict([
            ("transaction_id", value(row, "id").clone()),
            ("role", s(role)),
        ]));
        if !selected.contains(&id) {
            continue;
        }
        if !regtest {
            if let Some(link) = source_funds_explorers::link(conn, &id, row)?
                .filter(|v| source_funds_explorers::summary_url(v, &id).is_some())
            {
                links.push(link);
            }
        }
        refs.push(dict([("txid", s(id.as_str())), ("role", s(role))]));
        txids.push(s(id));
    }
    for id in artifact_csv::list(value(preview, "txids")) {
        refs.push(dict([("txid", id.clone()), ("role", s("target"))]));
        txids.push(id.clone());
    }
    if !regtest {
        links.extend_from_slice(artifact_csv::list(value(preview, "explorer_links")));
    }
    let mut path = dict([
        ("references", Value::List(refs)),
        (
            "shared",
            Value::Bool(truthy(value(report, "shared_transactions"))),
        ),
    ]);
    if let Some((route, amounts)) = summary(report, value(preview, "evidence_summary")) {
        replace(
            &mut path,
            "route",
            s(match route {
                Route::Ordinary => "ordinary",
                Route::Shared => "shared",
                Route::Both => "parallel",
            }),
        );
        if let Some(amounts) = amounts {
            replace(report, "path_amounts_available", Value::Bool(true));
            if text(value(report, "report_options"), "diagram_detail") == "detailed" {
                replace(&mut path, "amounts", amounts);
            }
        }
    }
    replace(report, "path_candidates", Value::List(candidates));
    replace(preview, "payment_path", path);
    replace(preview, "txids", Value::List(txids));
    replace(preview, "explorer_links", Value::List(links));
    Ok(())
}

/// Only classify a branch when every upstream allocation agrees. In
/// particular we never apportion a later spend of an already merged wallet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Route {
    Ordinary,
    Shared,
    Both,
}

fn units(row: &Value, key: &str) -> Option<i128> {
    let Value::Int(n) = value(row, key) else {
        return None;
    };
    i128::try_from(n.clone()).ok().filter(|v| *v >= 0)
}

/// Follow the reviewed DAG once. The result contains no row identities.
/// A missing parent, cycle, asset switch or unresolved evidence precludes
/// a continuous diagram. Neither the PDF nor desktop infers paths itself.
fn summary(report: &Value, evidence: &Value) -> Option<(Route, Option<Value>)> {
    use std::collections::VecDeque;
    let graph = value(report, "graph");
    let target = value(report, "target");
    let end = text(target, "id");
    let asset = text(target, "asset");
    let [gross] = artifact_csv::list(value(
        value(report, "allocations"),
        "gross_source_requirement",
    )) else {
        return None;
    };
    if value(evidence, "allocated_in_full") != &Value::Bool(true)
        || asset != "BTC"
        || text(gross, "asset") != asset
        || units(gross, "amount_msat")? == 0
        || end.is_empty()
        || truthy(value(report, "gaps"))
        || truthy(value(
            value(report, "simplified_flow"),
            "deferred_privacy_hops",
        ))
        || !truthy(value(value(report, "explain_gates"), "exportable"))
    {
        return None;
    }
    let mut nodes = HashMap::new();
    let mut pending = HashMap::new();
    let mut outgoing = HashMap::<String, Vec<&Value>>::new();
    let mut incoming = HashMap::<String, Vec<&Value>>::new();
    for node in artifact_csv::list(value(graph, "nodes")) {
        let id = text(node, "id");
        if id.is_empty()
            || !matches!(text(node, "node_type").as_str(), "source" | "transaction")
            || text(node, "asset") != asset
            || nodes.insert(id.clone(), node).is_some()
        {
            return None;
        }
        pending.insert(id, 0usize);
    }
    let destination = *nodes.get(&end)?;
    if text(destination, "node_type") != "transaction"
        || units(destination, "required_amount_msat")? != units(target, "required_amount_msat")?
    {
        return None;
    }
    for e in artifact_csv::list(value(graph, "edges")) {
        let from = text(e, "from");
        let to = text(e, "to");
        if !matches!(
            text(e, "evidence_grade").as_str(),
            "proven" | "declared_source" | "owner_confirmed"
        ) || text(e, "asset") != asset
            || text(e, "from_asset") != asset
            || units(e, "allocation_amount_msat")? == 0
            || !nodes.contains_key(&from)
            || from == end
        {
            return None;
        }
        *pending.get_mut(&to)? += 1;
        outgoing.entry(from).or_default().push(e);
        incoming.entry(to).or_default().push(e);
    }
    let mut ready = VecDeque::new();
    for (id, node) in &nodes {
        if (pending[id] == 0) != (text(node, "node_type") == "source")
            || (id != &end && !outgoing.contains_key(id))
        {
            return None;
        }
        if pending[id] == 0 {
            ready.push_back(id.clone());
        }
    }
    let mut routes = HashMap::new();
    let via = |edge: &Value, route| {
        if truthy(value(edge, "shared_transaction"))
            || matches!(text(edge, "link_type").as_str(), "coinjoin" | "payjoin")
        {
            Route::Shared
        } else {
            route
        }
    };
    while let Some(id) = ready.pop_front() {
        let route = if truthy(value(nodes[&id], "shared_transaction")) {
            Route::Shared
        } else {
            *routes.entry(id.clone()).or_insert(Route::Ordinary)
        };
        routes.insert(id.clone(), route);
        for edge in outgoing.get(&id).into_iter().flatten() {
            let child = text(edge, "to");
            let next = via(edge, route);
            let current = routes.entry(child.clone()).or_insert(next);
            if *current != next {
                *current = Route::Both;
            }
            let n = pending.get_mut(&child)?;
            *n -= 1;
            if *n == 0 {
                ready.push_back(child);
            }
        }
    }
    if pending.values().any(|&n| n != 0) {
        return None;
    }
    let route = *routes.get(&end)?;
    if route == Route::Ordinary && truthy(value(report, "shared_transactions")) {
        return None;
    }
    if route != Route::Both {
        return Some((route, None));
    }
    // Amounts are for the inputs to one final spend, before its fee. No
    // proportional reconstruction, no intermediate values from a remix.
    let amounts = (|| {
        let total = units(target, "required_amount_msat")?;
        if total != units(target, "amount_msat")? {
            return None;
        }
        let mut spend = end;
        let mut parents = incoming.get(&spend)?;
        if let [receipt] = parents.as_slice() {
            if text(receipt, "link_type") != "self_transfer"
                || text(receipt, "evidence_grade") != "proven"
                || text(destination, "direction") != "inbound"
                || units(receipt, "allocation_amount_msat")? != total
                || units(receipt, "from_allocation_amount_msat")? != total
            {
                return None;
            }
            spend = text(receipt, "from");
            parents = incoming.get(&spend)?;
        }
        let row = nodes[&spend];
        if text(row, "direction") != "outbound"
            || units(row, "amount_msat")? != total
            || outgoing.get(&spend).is_some_and(|v| v.len() != 1)
        {
            return None;
        }
        let fee = units(row, "fee_msat")?;
        let (mut shared, mut ordinary, mut allocated) = (0i128, 0i128, 0i128);
        for edge in parents {
            if text(edge, "method") != "utxo_spend" || text(edge, "evidence_grade") != "proven" {
                return None;
            }
            let amount = units(edge, "from_allocation_amount_msat")?;
            if amount == 0 {
                return None;
            }
            allocated = allocated.checked_add(units(edge, "allocation_amount_msat")?)?;
            let slot = match via(edge, routes[&text(edge, "from")]) {
                Route::Shared => &mut shared,
                Route::Ordinary => &mut ordinary,
                Route::Both => return None,
            };
            *slot = slot.checked_add(amount)?;
        }
        if shared == 0
            || ordinary == 0
            || allocated != total
            || shared.checked_add(ordinary)? != total.checked_add(fee)?
        {
            return None;
        }
        Some(dict([
            ("shared_msat", Value::Int(shared.into())),
            ("ordinary_msat", Value::Int(ordinary.into())),
            ("fee_msat", Value::Int(fee.into())),
        ]))
    })();
    Some((route, amounts))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value as Json};

    fn edge(from: &str, to: &str, input: u64, allocated: u64) -> Json {
        json!({"from":from,"to":to,"asset":"BTC","from_asset":"BTC",
            "link_type":"self_transfer","method":"utxo_spend","evidence_grade":"proven",
            "from_allocation_amount_msat":input,"allocation_amount_msat":allocated})
    }

    fn parallel() -> Json {
        let target = json!({"id":"receipt","node_type":"transaction","direction":"inbound",
            "asset":"BTC","amount_msat":9000,"required_amount_msat":9000});
        json!({
            "target":target, "explain_gates":{"exportable":true},
            "allocations":{"gross_source_requirement":[{"asset":"BTC","amount_msat":10000}]},
            "graph":{"nodes":[
                {"id":"a","node_type":"source","asset":"BTC"},
                {"id":"b","node_type":"source","asset":"BTC"},
                {"id":"mix","node_type":"transaction","asset":"BTC","shared_transaction":true},
                {"id":"spend","node_type":"transaction","asset":"BTC","direction":"outbound",
                 "amount_msat":9000,"required_amount_msat":9000,"fee_msat":1000},target
            ],"edges":[edge("spend","receipt",9000,9000),edge("mix","spend",8000,7200),
                       edge("b","spend",2000,1800),edge("a","mix",8000,8000)]}
        })
    }

    fn project_route(report: &Json) -> Option<(Route, Option<Value>)> {
        let report = kassiber_pytext::loads(&report.to_string()).unwrap();
        summary(&report, &dict([("allocated_in_full", Value::Bool(true))]))
    }

    #[test]
    fn only_a_reconciled_final_spend_can_release_its_inputs() {
        let mut r = parallel();
        let amounts = project_route(&r).unwrap().1.unwrap();
        assert_eq!(units(&amounts, "shared_msat"), Some(8000));
        assert_eq!(units(&amounts, "ordinary_msat"), Some(2000));
        assert_eq!(units(&amounts, "fee_msat"), Some(1000));
        for (path, replacement) in [
            ("/graph/edges/1/from_allocation_amount_msat", json!(8001)),
            ("/graph/edges/1/allocation_amount_msat", json!(7201)),
            ("/graph/edges/0/evidence_grade", json!("owner_confirmed")),
            ("/graph/edges/2/method", json!("custody_component")),
            ("/target/amount_msat", json!(10000)),
        ] {
            let mut changed = r.clone();
            *changed.pointer_mut(path).unwrap() = replacement;
            assert_eq!(project_route(&changed), Some((Route::Both, None)), "{path}");
        }
        r["graph"]["nodes"].as_array_mut().unwrap().pop();
        r["graph"]["edges"].as_array_mut().unwrap().remove(0);
        r["target"] = r["graph"]["nodes"][3].clone();
        assert_eq!(project_route(&r), Some((Route::Both, Some(amounts))));
    }

    #[test]
    fn compact_routes_do_not_reconstruct_an_earlier_merge_or_cross_missing_history() {
        let mut r = parallel();
        r["graph"]["nodes"][2]["shared_transaction"] = json!(false);
        assert_eq!(project_route(&r), Some((Route::Ordinary, None)));
        r["graph"]["edges"][3]["link_type"] = json!("coinjoin");
        r["graph"]["edges"][2]["shared_transaction"] = json!(true);
        assert_eq!(project_route(&r), Some((Route::Shared, None)));
        r["graph"]["edges"][2]["shared_transaction"] = json!(false);
        for index in [1, 2] {
            r["graph"]["edges"][index]["to"] = json!("merged");
        }
        r["graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"merged","node_type":"transaction","asset":"BTC"}));
        r["graph"]["edges"]
            .as_array_mut()
            .unwrap()
            .push(edge("merged", "spend", 10000, 9000));
        assert_eq!(project_route(&r), Some((Route::Both, None)));
        let report = kassiber_pytext::loads(&r.to_string()).unwrap();
        assert_eq!(
            summary(&report, &dict([("allocated_in_full", Value::Bool(false))])),
            None
        );
        for (path, replacement) in [
            ("/graph/edges/3/from", json!("missing")),
            ("/graph/edges/1/from_asset", json!("ETH")),
            ("/graph/edges/2/evidence_grade", json!("owner_declared_gap")),
            ("/graph/nodes/3/id", json!("mix")),
            ("/explain_gates/exportable", json!(false)),
        ] {
            let mut changed = r.clone();
            *changed.pointer_mut(path).unwrap() = replacement;
            assert_eq!(project_route(&changed), None, "{path}");
        }
        r["graph"]["edges"]
            .as_array_mut()
            .unwrap()
            .push(edge("spend", "mix", 1, 1));
        assert_eq!(project_route(&r), None);
    }
}
