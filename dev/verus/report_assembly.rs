use super::{body, insert, section, source};

// Erase diagnostic payloads only. Leave return, Err, ? and branch order
// in the assembled code. New statements or changed lookups require review.
fn diagnostics(mut code: String) -> String {
    while let Some(start) = code.find("Err(AppError::new(") {
        let rest = &code[start..];
        let end = rest.find(");\n").map_or(rest.len(), |i| i + 1);
        let error = &rest[..end];
        assert!(
            error.ends_with(')') && !error.contains("Ok(") && !error.contains('?'),
            "review report diagnostic"
        );
        code.replace_range(start..start + error.len(), "Err(())");
    }
    code
}

pub(super) fn build() -> String {
    let mut proof = include_str!("reports.rs").to_owned();
    let reports = source("crates/reports/src/lib.rs");
    let strict = body(
        &reports,
        "fn require_context(conn: &Connection, profile: &Value, austrian: bool) -> Result<()>",
    );
    // Replace only the exact lookups. A new return between the display
    // detail and the refusal must survive assembly.
    let detail = r#"let blocked_from = issues
            .iter()
            .map(|i| value(i, "blocks_from"))
            .find(|v| truthy(v))
            .cloned()
            .unwrap_or(Value::Null);"#;
    let query = r#"conn
        .query_row(
            "SELECT COUNT(*) FROM transactions WHERE profile_id=? AND excluded=0",
            [&id],
            |r| r.get(0),
        )
        .map_err(sql_error)?"#;
    let code = strict
        .replace("let id = text(profile, \"id\");", "")
        .replace(
            "kassiber_setup::networks::require_accounting(conn, &id)?",
            "check(c.network_ok)?",
        )
        .replace(
            "let country = kassiber_pytext::strip(&text(profile, \"tax_country\")).to_lowercase();",
            "",
        )
        .replace("country::known(&country)", "c.known")
        .replace("self::austrian::validate(profile)?", "check(c.austria_ok)?")
        .replace("components::blockers(conn, profile)?", "c.components")
        .replace("quantity_issues(conn, &id)?", "c.issues")
        .replace("blockers.is_empty()", "(blockers == 0)")
        .replace("issues.is_empty()", "(issues == 0)")
        .replace(detail, "")
        .replace(
            "kassiber_transactions::loans::first_unresolved(conn, &id)?",
            "c.collateral",
        )
        .replace(query, "c.active")
        .replace("semantics_current(profile)", "c.semantics")
        .replace(
            "truthy(value(profile, \"last_processed_at\"))",
            "c.processed",
        )
        .replace("int(profile, \"last_processed_tx_count\")", "c.previous")
        .replace("int(profile, \"journal_input_version\")", "c.inputs")
        .replace(
            "int(profile, \"last_processed_input_version\")",
            "c.processed_inputs",
        );
    insert(&mut proof, "strict", &diagnostics(code));
    let admit = section(
        &reports,
        "    draft: bool,\n) -> Result<Vec<String>> {\n",
        "\n}\n",
    );
    insert(
        &mut proof,
        "admit",
        &admit
            .replace(
                "wealth::draft_admission_reasons(conn, profile, austrian)",
                "check(draft_ok)",
            )
            .replace(
                "require_context(conn, profile, austrian)",
                "require_context(c, austrian)",
            )
            .replace("Ok(Vec::new())", "Ok(())"),
    );
    let export = source("crates/reports/src/export_request.rs");
    let fresh = body(
        &export,
        "pub(super) fn freshness(conn: &Connection, profile: &Value) -> Result<()>",
    );
    let fresh = fresh.strip_prefix("    let id = text(profile, \"id\");\n    let count: i64 = conn.query_row(\"SELECT COUNT(*) FROM freshness_source_states WHERE profile_id=? AND blocking_reports=1\", [&id], |r| r.get(0)).map_err(sql_error)?;\n").expect("review freshness source count");
    let sources = section(fresh, "    let sources = ", ";\n");
    insert(
        &mut proof,
        "freshness",
        &diagnostics(
            fresh
                .replace(
                    "let scans = crate::scan_readiness::silent_payment_blockers(conn, &id)?;",
                    "",
                )
                .replace("scans.is_empty()", "(scans == 0)")
                .replace(&format!("let sources = {sources};"), ""),
        ),
    );
    let snapshot = source("crates/journals/src/report_blockers.rs");
    insert(
        &mut proof,
        "ready",
        section(&snapshot, "(\"ready\", Value::Bool(", ")),"),
    );
    let handoff = source("crates/reports/src/year_handoff.rs");
    let gate = section(
        &handoff,
        "    for row in candidates {\n        if period.position",
        " {\n            blocking.push(row);",
    );
    insert(
        &mut proof,
        "period",
        &gate.replace("(&text(&row, \"occurred_at\"))?", "position"),
    );
    // The final reports of a year share the handoff's rule. The summary
    // alone reaches on to the end of the year's last month.
    let held = section(&export, "            (Some(year), None) => year.position", ",\n");
    insert(&mut proof, "held", &held.replace("(&at)?", "position"));
    proof
}
