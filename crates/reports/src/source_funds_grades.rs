//! Evidence grades and booked partial continuation for the source-of-funds
//! report.
//!
//! A grade says what a reviewed link rests on, separately from its
//! arithmetic `confidence`: chain facts from the owner's own wallets
//! (`proven`), the owner's review of observed transactions
//! (`owner_confirmed`), a gap the owner declared (`owner_declared_gap`), or
//! a declared root source (`declared_source`). Anything this module cannot
//! place falls to the weaker grade. Grades describe provenance only; they
//! never release a tax barrier or establish ownership.

use super::*;
use kassiber_pyjson::BigInt;
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Grade {
    Proven,
    OwnerConfirmed,
    OwnerDeclaredGap,
    /// A root source; it ends a route rather than weakening a hop.
    DeclaredSource,
    Untraced,
}

impl Grade {
    pub fn as_str(self) -> &'static str {
        match self {
            Grade::Proven => "proven",
            Grade::OwnerConfirmed => "owner_confirmed",
            Grade::OwnerDeclaredGap => "owner_declared_gap",
            Grade::DeclaredSource => "declared_source",
            Grade::Untraced => "untraced",
        }
    }

    /// A declaration can support an owner-confirmed route, never upgrade it
    /// to wallet proof or erase an earlier gap.
    pub fn weakest(self, other: Grade) -> Grade {
        match (self, other) {
            (Grade::Untraced, _) | (_, Grade::Untraced) => Grade::Untraced,
            (Grade::DeclaredSource, Grade::OwnerDeclaredGap)
            | (Grade::OwnerDeclaredGap, Grade::DeclaredSource) => Grade::OwnerDeclaredGap,
            (Grade::DeclaredSource, _) | (_, Grade::DeclaredSource) => Grade::OwnerConfirmed,
            (a, b) => a.max(b),
        }
    }
}

/// The grade of an authored custody component, by its recorded evidence.
/// The component type does not decide: a reviewed pair between two observed
/// transactions is stored as a `manual_bridge` too. A gap the owner bridged
/// through the gap review, and any evidence this does not know, is a
/// declared gap.
pub fn component_grade(evidence_kind: &str, evidence_grade: &str, _component_type: &str) -> Grade {
    if evidence_kind == "custody_gap_review" {
        return Grade::OwnerDeclaredGap;
    }
    match (evidence_kind, evidence_grade) {
        // Authored evidence fields cannot establish native verification.
        (
            "reviewed_custody" | "transaction_pair" | "legacy_review_migration" | "migration",
            "reviewed" | "legacy",
        ) => Grade::OwnerConfirmed,
        _ => Grade::OwnerDeclaredGap,
    }
}

/// The grade of one stored custody relation. `decision_state` is the
/// journal decision's state for moves; `component` carries the authored
/// component's evidence kind, evidence grade and type when there is one.
pub fn relation_grade(
    relation_kind: &str,
    decision_state: &str,
    component: Option<(&str, &str, &str)>,
) -> Grade {
    let authored = component.map(|(kind, grade, of)| component_grade(kind, grade, of));
    match (relation_kind, decision_state) {
        ("move", "internal_verified") => authored.unwrap_or(Grade::Proven),
        ("move", "internal_reviewed") => authored.unwrap_or(Grade::OwnerConfirmed),
        ("conversion", _) => authored.unwrap_or(Grade::OwnerDeclaredGap),
        _ => Grade::OwnerDeclaredGap,
    }
}

/// The grade of a reviewed report link. `source_type` is set for a link from
/// a root source; `custody` is the stored custody grade of a
/// `custody_component` link.
pub fn link_grade(link: &Value, source_type: Option<&str>, custody: Option<Grade>) -> Grade {
    if text(link, "link_type") == "missing_history" {
        return Grade::OwnerDeclaredGap;
    }
    if source_type == Some("unknown") {
        return Grade::Untraced;
    }
    if let Some(kind) = source_type {
        return if ["missing_history", "opening_balance_attestation"].contains(&kind) {
            Grade::OwnerDeclaredGap
        } else {
            Grade::DeclaredSource
        };
    }
    match text(link, "method").as_str() {
        "custody_component" => custody.unwrap_or(Grade::OwnerDeclaredGap),
        // Only links the report verified against the wallet's own
        // transactions reach this point.
        "utxo_spend" => Grade::Proven,
        _ => Grade::OwnerConfirmed,
    }
}

/// What backs a root source: a bank statement line, an attached document,
/// or only the owner's statement.
pub fn source_backing(bank_lines: bool, attachments: bool) -> &'static str {
    if bank_lines {
        "bank_statement"
    } else if attachments {
        "document"
    } else {
        "owner_statement"
    }
}

/// The part of a transaction row that does not continue toward the target,
/// split by the booked custody that accounts for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Continuation {
    pub remainder: BigInt,
    pub network_fee: BigInt,
    pub disposal: BigInt,
    pub own_wallet: BigInt,
    pub not_continued: BigInt,
}

/// One row's booked custody, read from the current journal.
#[derive(Clone, Debug, Default)]
pub struct Booked {
    pub quarantined: bool,
    /// Sum of the row's wallet postings (negative for an outflow).
    pub wallet: BigInt,
    pub fee: BigInt,
    pub external: BigInt,
    /// Any posting this rule does not classify.
    pub unclassified: bool,
    /// Custody moves and conversions out of the row: (target row, amount).
    pub moves: Vec<(String, BigInt)>,
}

pub(super) fn booked(conn: &Connection, profile_id: &str, id: &str) -> Result<Booked> {
    let mut booked = Booked {
        quarantined: !rows(
            conn,
            "SELECT 1 FROM journal_quarantines WHERE profile_id=? AND transaction_id=?",
            [profile_id, id],
        )?
        .is_empty(),
        ..Booked::default()
    };
    for posting in rows(
        conn,
        "SELECT location_kind,amount_msat FROM journal_quantity_postings WHERE profile_id=? AND transaction_id=?",
        [profile_id, id],
    )? {
        let quantity = super::source_funds_projection::integer(value(&posting, "amount_msat"))?;
        match text(&posting, "location_kind").as_str() {
            "wallet" => booked.wallet += quantity,
            "fee" if quantity > BigInt::from(0) => booked.fee += quantity,
            "external" if quantity > BigInt::from(0) => booked.external += quantity,
            _ => booked.unclassified = true,
        }
    }
    for relation in rows(
        conn,
        "SELECT in_transaction_id,out_amount FROM journal_custody_projection_relations WHERE profile_id=? AND out_transaction_id=?",
        [profile_id, id],
    )? {
        let quantity = super::source_funds_projection::integer(value(&relation, "out_amount"))?;
        booked
            .moves
            .push((text(&relation, "in_transaction_id"), quantity));
    }
    Ok(booked)
}

/// Decision 8: a row whose reviewed upstream covers all of it, but whose
/// route toward the target continues with only `demand`, is not ambiguous
/// when booked custody accounts for every remaining millisatoshi.
///
/// `route` holds the rows that placed the demand, all through verified
/// custody links. Every posting must be classified, the moves, fees and
/// disposals must add up to the row's full outflow, and the demand must fit
/// inside the moves toward those rows. Anything else stays ambiguous.
pub fn continuation(
    amount: &BigInt,
    row_fee: &BigInt,
    covered: &BigInt,
    demand: &BigInt,
    route: &[String],
    booked: &Booked,
) -> Option<Continuation> {
    let zero = BigInt::from(0);
    if booked.quarantined
        || booked.unclassified
        || route.is_empty()
        || *demand <= zero
        || covered != amount
        || demand >= covered
        || *row_fee < zero
        || booked.fee < *row_fee
    {
        return None;
    }
    let gross = amount + row_fee;
    if booked.wallet != -gross.clone() {
        return None;
    }
    let mut moves = BigInt::from(0);
    let mut route_moves = BigInt::from(0);
    for (target, quantity) in &booked.moves {
        if *quantity <= zero {
            return None;
        }
        moves += quantity;
        if route.contains(target) {
            route_moves += quantity;
        }
    }
    if &moves + &booked.fee + &booked.external != gross || route_moves < *demand {
        return None;
    }
    Some(Continuation {
        remainder: covered - demand,
        network_fee: &booked.fee - row_fee,
        disposal: booked.external.clone(),
        own_wallet: &moves - &route_moves,
        not_continued: route_moves - demand,
    })
}

/// One reviewed report edge for apportionment: `from` is a graph node id
/// (`tx:…` or `source:…`), `to` the child transaction id.
pub struct FlowEdge {
    pub from: String,
    pub to: String,
    pub allocation: BigInt,
    pub grade: Grade,
}

/// Where the target amount ends up: per grade bucket and per root source.
pub struct Apportioned {
    pub grades: BTreeMap<Grade, BigInt>,
    pub untraced: BigInt,
    pub sources: BTreeMap<String, BigInt>,
    /// Subset of OwnerConfirmed for which only the source attribution
    /// depends on the owner. Never counted as additional or proven funds.
    pub owner_at_source: BigInt,
}

/// Split `whole` over `weights` in exact integers, largest remainder first,
/// ties to the earlier weight.
pub(super) fn largest_remainder(whole: &BigInt, weights: &[BigInt]) -> Vec<BigInt> {
    let total: BigInt = weights.iter().sum();
    let zero = BigInt::from(0);
    if total <= zero {
        return weights.iter().map(|_| zero.clone()).collect();
    }
    let mut parts: Vec<BigInt> = weights.iter().map(|w| whole * w / &total).collect();
    let mut left = whole - parts.iter().sum::<BigInt>();
    let mut order: Vec<(BigInt, usize)> = weights
        .iter()
        .enumerate()
        .map(|(i, w)| (whole * w % &total, i))
        .collect();
    order.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    for (_, i) in order {
        if left <= zero {
            break;
        }
        parts[i] += 1;
        left -= 1;
    }
    parts
}

/// Follow the target amount upstream through the reviewed edges in the
/// report's dependency `order`. Each part takes the weakest grade on its
/// route; a row's amount splits over its incoming edges in proportion to
/// their allocations, and demand no edge covers stays untraced.
pub fn apportion(
    target: &str,
    amount: &BigInt,
    order: &[String],
    demands: &HashMap<String, BigInt>,
    edges: &[FlowEdge],
) -> Apportioned {
    let zero = BigInt::from(0);
    let mut incoming: HashMap<&str, Vec<&FlowEdge>> = HashMap::new();
    for edge in edges {
        incoming.entry(edge.to.as_str()).or_default().push(edge);
    }
    let mut flow: HashMap<String, BTreeMap<Grade, BigInt>> = HashMap::new();
    flow.insert(
        target.to_owned(),
        BTreeMap::from([(Grade::Proven, amount.clone())]),
    );
    let mut result = Apportioned {
        grades: BTreeMap::new(),
        untraced: zero.clone(),
        sources: BTreeMap::new(),
        owner_at_source: zero.clone(),
    };
    for id in order {
        let Some(arriving) = flow.remove(id) else {
            continue;
        };
        let links = incoming.get(id.as_str()).cloned().unwrap_or_default();
        let mut weights: Vec<BigInt> = links.iter().map(|e| e.allocation.clone()).collect();
        let covered: BigInt = weights.iter().sum();
        let demand = demands.get(id).cloned().unwrap_or_else(|| covered.clone());
        weights.push(if demand > covered {
            demand - &covered
        } else {
            zero.clone()
        });
        // Fix the integer column totals once. Rounding each grade against
        // the original weights can assign the same last msat twice.
        let total: BigInt = arriving.values().sum();
        let mut available = largest_remainder(&total, &weights);
        for (grade, quantity) in arriving {
            let parts = largest_remainder(&quantity, &available);
            for (capacity, assigned) in available.iter_mut().zip(&parts) {
                *capacity -= assigned;
            }
            if parts.iter().all(|p| *p == zero) {
                result.untraced += quantity;
                continue;
            }
            for (edge, part) in links.iter().zip(&parts) {
                if *part == zero {
                    continue;
                }
                let next = grade.weakest(edge.grade);
                if next == Grade::Untraced {
                    result.untraced += part;
                    continue;
                }
                if let Some(parent) = edge.from.strip_prefix("tx:") {
                    *flow
                        .entry(parent.to_owned())
                        .or_default()
                        .entry(next)
                        .or_insert_with(|| zero.clone()) += part;
                } else {
                    // Capture the distinction before a declared source
                    // weakens the route. A direct source at the target has
                    // no intervening transfers to describe as documented.
                    if id != target
                        && grade == Grade::Proven
                        && next == Grade::OwnerConfirmed
                        && edge.from.starts_with("source:")
                    {
                        result.owner_at_source += part;
                    }
                    *result
                        .sources
                        .entry(edge.from.clone())
                        .or_insert_with(|| zero.clone()) += part;
                    *result.grades.entry(next).or_insert_with(|| zero.clone()) += part;
                }
            }
            result.untraced += &parts[links.len()];
        }
    }
    // Amounts that reached a row the report never finished (depth, cycles,
    // repeated demand) are not traced.
    for (_, arriving) in flow {
        for (_, quantity) in arriving {
            result.untraced += quantity;
        }
    }
    result
}

fn share(part: &BigInt, whole: &BigInt) -> Result<Value> {
    if *whole <= BigInt::from(0) {
        return Ok(Value::Null);
    }
    let percent = super::source_funds_projection::ratio(part, whole)? * 100.0;
    Ok(Value::Float(
        format!("{percent:.4}").parse().expect("formatted float"),
    ))
}

/// Keep small receipts and gaps visible. The numeric percentage has four
/// decimal places, but only the exact quantities can establish zero or all.
pub(crate) fn display_share(row: &Value, target: &Value, lang: report_design::Lang) -> String {
    let Some(raw) = get(row, "percent_of_target").filter(|p| !matches!(p, Value::Null)) else {
        return "—".into();
    };
    let Ok(percent) = decimal(raw) else {
        return "—".into();
    };
    let part = value(row, "amount_msat");
    if percent.is_zero() && truthy(part) {
        return format!("<{} %", lang.number(&"0.0001".parse().unwrap(), 4));
    }
    if percent == Decimal::from(100) && part != target {
        return format!(">{} %", lang.number(&"99.9999".parse().unwrap(), 4));
    }
    let mut rendered = lang.number(&percent, 4);
    for _ in 0..3 {
        if !rendered.ends_with('0') {
            break;
        }
        rendered.pop();
    }
    format!("{rendered} %")
}

fn bucket(grade: &str, part: &BigInt, whole: &BigInt) -> Result<Value> {
    Ok(dict([
        ("grade", s(grade)),
        ("amount", super::source_funds_projection::amount(part)?),
        ("amount_msat", Value::Int(part.clone())),
        ("percent_of_target", share(part, whole)?),
    ]))
}

/// Refine the owner-confirmed row for the minimal statement without
/// changing grades, reallocating pooled amounts or exposing route counts.
pub(super) fn compact_evidence(
    result: &Apportioned,
    target: &BigInt,
    nodes: &[Value],
) -> Result<Value> {
    let zero = BigInt::from(0);
    let amount = |grade| result.grades.get(&grade).unwrap_or(&zero);
    let owner = amount(Grade::OwnerConfirmed) - &result.owner_at_source;
    let mut breakdown = Vec::new();
    for (key, part) in [
        ("proven", amount(Grade::Proven)),
        ("owner_at_source", &result.owner_at_source),
        ("owner_confirmed", &owner),
        ("owner_declared_gap", amount(Grade::OwnerDeclaredGap)),
        ("untraced", &result.untraced),
    ] {
        if part > &zero {
            breakdown.push(bucket(key, part, target)?);
        }
    }
    let (purchases, linked) = purchase_counts(nodes);
    let allocated = amount(Grade::Proven) + amount(Grade::OwnerConfirmed);
    Ok(dict([
        ("breakdown", Value::List(breakdown)),
        (
            "allocated_in_full",
            Value::Bool(
                target > &zero
                    && &allocated == target
                    && amount(Grade::OwnerDeclaredGap) == &zero
                    && result.untraced == zero,
            ),
        ),
        ("purchases", Value::Int(purchases.into())),
        ("bank_linked", Value::Int(linked.into())),
    ]))
}

pub(super) fn purchase_counts(nodes: &[Value]) -> (usize, usize) {
    let mut purchases = 0;
    let mut linked = 0;
    for node in nodes {
        if text(node, "node_type") == "source"
            && text(node, "source_type") == "fiat_purchase"
            && get(node, "required_amount_msat").is_none_or(truthy)
        {
            purchases += 1;
            if matches!(value(node, "bank_evidence"), Value::List(lines) if !lines.is_empty()) {
                linked += 1;
            }
        }
    }
    (purchases, linked)
}

/// The report's `evidence_grades` block: the target amount per weakest
/// route grade, and per root source under proportional attribution.
pub fn summary(result: &Apportioned, target: &BigInt, nodes: &[Value]) -> Result<Value> {
    let zero = BigInt::from(0);
    let mut breakdown = Vec::new();
    for grade in [
        Grade::Proven,
        Grade::OwnerConfirmed,
        Grade::OwnerDeclaredGap,
    ] {
        let part = result.grades.get(&grade).unwrap_or(&zero);
        breakdown.push(bucket(grade.as_str(), part, target)?);
    }
    breakdown.push(bucket("untraced", &result.untraced, target)?);
    let mut sources: Vec<_> = result.sources.iter().collect();
    sources.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let attribution = sources
        .into_iter()
        .map(|(id, part)| {
            let node = nodes.iter().find(|n| text(n, "id") == *id);
            let field = |key: &str| node.map(|n| value(n, key).clone()).unwrap_or(Value::Null);
            Ok(dict([
                ("source", s(id.as_str())),
                ("label", field("label")),
                ("source_type", field("source_type")),
                ("amount", super::source_funds_projection::amount(part)?),
                ("amount_msat", Value::Int(part.clone())),
                ("percent_of_target", share(part, target)?),
            ]))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(dict([
        ("basis", s("Each part of the target amount takes the weakest grade on its route; pooled amounts are attributed in proportion to the reviewed allocations.")),
        ("breakdown", Value::List(breakdown)),
        ("attribution", Value::List(attribution)),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(v: i64) -> BigInt {
        BigInt::from(v)
    }

    #[test]
    fn compact_rows_partition_the_amount_without_promoting_owner_or_gap_evidence() {
        let edge = |from: &str, to: &str, grade, amount| FlowEdge {
            from: from.into(),
            to: to.into(),
            grade,
            allocation: n(amount),
        };
        let edges = [
            edge("tx:pool", "t", Grade::Proven, 7),
            edge("tx:pool", "t", Grade::OwnerConfirmed, 3),
            edge("tx:pool", "t", Grade::OwnerDeclaredGap, 1),
            edge("source:direct", "t", Grade::DeclaredSource, 2),
            edge("source:unknown", "t", Grade::Untraced, 1),
            edge("source:record", "t", Grade::Proven, 4),
            edge("source:pool", "pool", Grade::DeclaredSource, 11),
        ];
        let apportioned = apportion(
            "t",
            &n(18),
            &["t".into(), "pool".into()],
            &HashMap::new(),
            &edges,
        );
        assert_eq!(apportioned.grades[&Grade::OwnerConfirmed], n(12));
        let projected = compact_evidence(&apportioned, &n(18), &[]).unwrap();
        let Value::List(rows) = value(&projected, "breakdown") else {
            panic!("missing evidence rows")
        };
        assert_eq!(rows.len(), 5);
        for (row, (grade, amount)) in rows.iter().zip([
            ("proven", 4),
            ("owner_at_source", 7),
            ("owner_confirmed", 5),
            ("owner_declared_gap", 1),
            ("untraced", 1),
        ]) {
            assert_eq!(text(row, "grade"), grade);
            assert_eq!(value(row, "amount_msat"), &Value::Int(n(amount)));
        }
        assert_eq!(value(&projected, "allocated_in_full"), &Value::Bool(false));
    }

    #[test]
    fn two_bank_entries_for_one_purchase_count_once_and_do_not_upgrade_a_declaration() {
        let mut nodes = [dict([
            ("node_type", s("source")),
            ("source_type", s("fiat_purchase")),
            (
                "bank_evidence",
                Value::List(vec![s("private-a"), s("private-b")]),
            ),
        ])];
        let edges = [FlowEdge {
            from: "source:direct".into(),
            to: "t".into(),
            grade: Grade::DeclaredSource,
            allocation: n(1),
        }];
        let result = apportion("t", &n(1), &["t".into()], &HashMap::new(), &edges);
        let summary = compact_evidence(&result, &n(1), &nodes).unwrap();
        assert_eq!(value(&summary, "purchases"), &Value::Int(n(1)));
        assert_eq!(value(&summary, "bank_linked"), &Value::Int(n(1)));
        let Value::List(rows) = value(&summary, "breakdown") else {
            panic!("missing evidence rows")
        };
        assert_eq!(text(&rows[0], "grade"), "owner_confirmed");
        assert_eq!(value(&summary, "allocated_in_full"), &Value::Bool(true));
        assert!(!format!("{summary:?}").contains("private"));
        replace(&mut nodes[0], "required_amount_msat", Value::Int(n(0)));
        assert_eq!(purchase_counts(&nodes), (0, 0));
    }

    #[test]
    fn small_receipts_and_gaps_are_never_reported_as_zero_or_full_coverage() {
        let display = |part, total, lang| {
            let row = bucket("owner_confirmed", &n(part), &n(total)).unwrap();
            display_share(&row, &Value::Int(n(total)), lang)
        };
        use report_design::Lang::{De, En};
        assert_eq!(display(499600, 2498500000, En), "0.02 %");
        assert_eq!(display(2498000400, 2498500000, De), "99,98 %");
        assert_eq!(display(1, 1000000000, En), "<0.0001 %");
        assert_eq!(display(999999999, 1000000000, De), ">99,9999 %");
        assert_eq!(display(0, 100, En), "0.0 %");
        assert_eq!(display(100, 100, En), "100.0 %");
    }

    #[test]
    fn largest_remainder_conserves_and_breaks_ties_in_order() {
        assert_eq!(
            largest_remainder(&n(10), &[n(1), n(1), n(1)]),
            vec![n(4), n(3), n(3)]
        );
        assert_eq!(largest_remainder(&n(7), &[n(0), n(0)]), vec![n(0), n(0)]);
    }
}
