use super::{insert, section, source, unique};

fn states(code: &str) -> String {
    let mut code = code.to_owned();
    for (name, variant) in [
        ("internal_verified", "Verified"),
        ("internal_reviewed", "Reviewed"),
        ("external_confirmed", "Confirmed"),
        ("external_presumed", "Presumed"),
        ("custody_suspense", "Suspense"),
        ("conflicting", "Conflict"),
    ] {
        code = code
            .replace(&format!("s.is(\"{name}\")"), &format!("state == {variant}"))
            .replace(&format!("\"{name}\""), variant);
    }
    code
}

pub(super) fn build() -> String {
    let mut proof = include_str!("eligibility.rs").to_owned();
    let arbitration = source("crates/custody/src/quantity/arbitration.rs");
    let residual = section(&arbitration,
        "if contenders.is_empty() {\n                result.push(Decision::new(\n                    source,\n",
        ",\n");
    insert(&mut proof, "residual", &states(residual));
    let conflict = section(
        &arbitration,
        "                .filter(|c| c.priority == priority)\n                .collect();\n",
        "            let winner = winners[0];",
    );
    let (guard, state) = unique(
        conflict,
        "let mut decision =\n                    Decision::new(source, ",
    );
    let (state, _) = unique(state, ", \"equal_priority_source_overlap\");");
    unique(
        conflict,
        "result.push(decision);\n                continue;",
    );
    insert(
        &mut proof,
        "winner",
        &format!(
            "{}return {}; }}",
            guard.replace("winners.len()", "count"),
            states(state)
        ),
    );
    let runtime = source("crates/custody/src/quantity/runtime.rs");
    let fast = section(
        &runtime,
        "if matches!(state, Py::Str(s) if ",
        ")\n        {\n            eligible.push(decision.clone());",
    );
    insert(&mut proof, "unblocked", &states(fast));
    let guards = section(
        &runtime,
        "    for d in &projection.decisions {\n        if !matches!(",
        "        eligible.push((*d).clone());",
    );
    let code = format!("if !matches!({guards}")
        .replace("d[\"state\"].as_str()", "Some(state)")
        .replace("let hash = text(&d[\"source\"][\"observation_hash\"]);", "")
        .replace("direct.contains(&hash)", "direct")
        .replace("let p = pools.get(&hash).ok_or(\"KeyError\")?;", "")
        .replace("barriers.get(p)", "barrier")
        .replace("let o = orders.get(&hash).ok_or(\"KeyError\")?;", "")
        .replace("[0]", ".0")
        .replace("continue;", "return false;");
    insert(&mut proof, "eligible", &states(&code));

    let projection = source("crates/custody/src/finalized_projection/composition.rs");
    let decision = section(
        &projection,
        "            Some(observation(&observations, d.at(\"target\"))?)\n        };\n",
        "        if internal(*d) {",
    );
    // Only the quarantine detail is outside the admission proof. Require
    // review if the finalization branch starts doing anything else.
    let note = r#"if finalize {
                // Standalone events keep their own valuation cause. A reviewed
                // payout supplies its price; internal moves need none.
                let standalone = matches!(
                    d.at("state").as_str(),
                    Some("external_confirmed" | "external_presumed")
                ) && payouts
                    .get(&*string_ref(&source["anchor_transaction_id"]))
                    .is_none();
                quarantines.basis(source, standalone)?;
            }"#;
    unique(decision, note);
    let decision = decision
        .replace(note, "")
        .replace(
            "blocked.contains(&*string_ref(&source[\"anchor_transaction_id\"]))",
            "source_blocked",
        )
        .replace(
            "target.is_some_and(|t| blocked.contains(&*string_ref(&t[\"anchor_transaction_id\"])))",
            "target_blocked",
        )
        .replace("eligible.contains(&source_key(*d)?)", "eligible")
        .replace("continue;", "return false;");
    insert(&mut proof, "project", &decision);
    let external = section(
        &projection,
        "        if !matches!(\n            d.at(\"state\").as_str(),",
        "        if d.at(\"destination_kind\") == \"fee\" {",
    );
    insert(
        &mut proof,
        "external",
        &states(&format!("if !matches!(Some(state),{external}"))
            .replace("continue;", "return false;"),
    );
    let receipt = section(
        &projection,
        "        let anchor = string(&o[\"anchor_transaction_id\"]);\n",
        "        let mut targets = targets_by_observation",
    );
    insert(
        &mut proof,
        "receipt",
        &receipt
            .replace("non_events.contains(&anchor)", "non_event")
            .replace("held(o, v, &order)", "held")
            .replace("barrier_receipts.push(o[\"quantity_hash\"].clone());", "")
            .replace("blocked.contains(&anchor)", "blocked")
            .replace("blocked_anchors.contains(&anchor)", "anchor_issue")
            .replace("continue;", "return false;"),
    );
    let fee = section(&projection, "    let mut fee_only = Vec::new();\n    for o in v.observations.iter().copied() {\n        if ", "\n        {\n            fee_only.push(");
    insert(
        &mut proof,
        "fee_only",
        &fee.replace("o[\"direction\"] == \"outbound\"", "outbound")
            .replace("Msat::of(&o[\"fee_msat\"])? > Msat::Small(0)", "positive")
            .replace(
                "hashes.contains(&*string_ref(&o[\"quantity_hash\"]))",
                "projected",
            )
            .replace(
                "blocked.contains(&*string_ref(&o[\"anchor_transaction_id\"]))",
                "blocked",
            )
            .replace(
                "non_events.contains(&*string_ref(&o[\"anchor_transaction_id\"]))",
                "non_event",
            )
            .replace("held(o, v, &order)", "held"),
    );

    let normalize = source("tax-engine/core/src/ledger/normalize.rs");
    let pair = section(
        &normalize,
        "        for pair in &part.pairs {\n",
        "            moves.push(pair);",
    );
    insert(
        &mut proof,
        "pair",
        &pair
            .replace("rows[pair.out].hold", "out")
            .replace("rows[pair.inbound].hold", "inbound")
            .replace("continue;", "return false;"),
    );
    let dispatch = section(
        unique(&normalize, "        let mut handled = HashSet::new();\n").1,
        "        for &index in active {\n",
        "\n        }\n        self.block_groups();",
    );
    insert(
        &mut proof,
        "dispatch",
        &dispatch
            .replace("self.rows[index].hold", "hold")
            .replace(
                "self.hold(index, hold);\n                continue;",
                "return Action::Quarantine;",
            )
            .replace("let Some(&pair) = self.move_by_row.get(&index)", "paired")
            .replace("handled.insert(pair.index)", "first")
            .replace("self.transfer(pair)?;", "return Action::Transfer;")
            .replace("continue;", "return Action::AlreadyHandled;")
            .replace("self.event(index)?;", "Action::Event"),
    );
    proof
}
