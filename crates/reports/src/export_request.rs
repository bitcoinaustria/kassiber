//! Shared export request admission, calendar resolution and managed filenames.
use super::*;
use kassiber_setup::Sources;
use std::path::{Path, PathBuf};

pub fn handles(command: &str) -> bool {
    matches!(
        command,
        "reports.cross-check"
            | "ui.reports.export_cross_check"
            | "reports.export-csv"
            | "reports.export-pdf"
            | "reports.export-summary-pdf"
            | "reports.export-exit-tax-pdf"
            | "reports.export-xlsx"
            | "reports.export-exit-tax-xlsx"
            | "reports.export-wealth-pdf"
            | "reports.export-wealth-xlsx"
            | "reports.export-wealth-csv"
            | "reports.export-commercial-subledger-csv"
            | "reports.export-austrian-e1kv-csv"
            | "reports.export-austrian-e1kv-xlsx"
            | "reports.export-austrian-e1kv-pdf"
            | "reports.export-austrian"
            | "reports.export-source-funds-pdf"
            | "transactions.export"
            | "ui.transactions.export_csv"
            | "ui.transactions.export_xlsx"
            | "ui.transactions.export_platform_csv"
            | "ui.reports.export_xlsx"
            | "ui.reports.export_pdf"
            | "ui.reports.export_summary_pdf"
            | "ui.reports.export_exit_tax_pdf"
            | "reports.export-year-handoff"
            | "ui.reports.export_year_handoff"
            | "ui.reports.export_exit_tax_xlsx"
            | "ui.reports.export_wealth_pdf"
            | "ui.reports.export_wealth_xlsx"
            | "ui.reports.export_wealth_csv"
            | "ui.reports.export_csv"
            | "ui.reports.export_austrian_e1kv_csv"
            | "ui.reports.export_austrian_e1kv_xlsx"
            | "ui.reports.export_austrian_e1kv_pdf"
            | "ui.reports.export_capital_gains_csv"
            | "ui.source_funds.export_pdf"
            | "reports.export-source-funds-bundle"
            | "ui.source_funds.export_bundle"
    )
}
fn validation(message: impl Into<String>) -> AppError {
    AppError::new("validation", message)
}
fn now(conn: &Connection, sources: &dyn Sources) -> Result<(String, i64)> {
    let stamp = sources.now(conn)?;
    let instant = kassiber_rates::time::parse(&stamp)
        .ok_or_else(|| AppError::new("internal_error", "invalid export clock"))?;
    let epoch = kassiber_rates::time::parse("1970-01-01T00:00:00Z").unwrap();
    Ok((stamp, (instant - epoch).div_euclid(1_000_000)))
}
pub(super) fn range(
    conn: &Connection,
    profile: &Value,
    args: &Value,
    sources: &dyn Sources,
) -> Result<Option<export_range::Range>> {
    let tzpath = crate::zone::tzpath(std::env::var("PYTHONTZPATH").ok().as_deref());
    let book = crate::tax_years::book_cut(conn, profile)?;
    export_range::resolve_for_book(
        profile,
        book.as_ref(),
        value(args, "range"),
        value(args, "from"),
        value(args, "to"),
        value(args, "timezone"),
        now(conn, sources)?.1,
        &tzpath,
    )
}
/// `_managed_report_export_path(data_root, stem, suffix)` under `root`, the
/// exports directory, stamped with `stamp`.
pub fn managed(root: &Path, stem: &str, suffix: &str, stamp: &str) -> Result<PathBuf> {
    let root = root.join("reports");
    std::fs::create_dir_all(&root).map_err(|e| export::io_error(e, Some(&root)))?;
    let stamp = stamp
        .get(..19)
        .unwrap_or(stamp)
        .replace(['-', ':'], "")
        .replace('T', "-");
    let base = format!("{stem}-{stamp}");
    let mut candidate = root.join(format!("{base}{suffix}"));
    let mut counter = 2;
    while candidate.exists() {
        candidate = root.join(format!("{base}-{counter}{suffix}"));
        counter += 1;
    }
    Ok(candidate)
}
/// Final export admission: refused while a source's freshness blocks
/// reports, or while a configured Silent Payments wallet's scan is pending
/// or incomplete (it has no freshness failure to show before its first
/// scan, but its holdings are unknown).
pub(super) fn freshness(conn: &Connection, profile: &Value) -> Result<()> {
    let id = text(profile, "id");
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM freshness_source_states WHERE profile_id=? AND blocking_reports=1", [&id], |r| r.get(0)).map_err(sql_error)?;
    if count == 0 {
        let scans = crate::scan_readiness::silent_payment_blockers(conn, &id)?;
        if scans.is_empty() {
            return Ok(());
        }
        return Err(AppError::new(
            "report_freshness_blocked",
            "Final report export is blocked by an incomplete Silent Payments scan",
        )
        .with_hint("Scan the Silent Payments wallet before exporting a final report.")
        .with_details(dict([
            ("source_count", Value::Int(scans.len().into())),
            ("blockers", Value::List(scans)),
        ])));
    }
    let sources = rows(conn,"SELECT source_type,source_label,status,stale_reason,last_error_code FROM freshness_source_states WHERE profile_id=? AND blocking_reports=1 ORDER BY source_type,source_label,source_key LIMIT 20",[&id])?;
    Err(AppError::new(
        "report_freshness_blocked",
        "Final report export is blocked by source freshness failures",
    )
    .with_hint("Refresh or repair the failed source before exporting a final report.")
    .with_details(dict([
        ("source_count", Value::Int(count.into())),
        ("sources", Value::List(sources)),
    ])))
}
pub(super) fn wallet_args(kind: &str, args: &Value) -> Result<Value> {
    let wallets = value(args, "wallets");
    let wallet = value(args, "wallet");
    if !matches!(wallets, Value::Null) {
        if !matches!(wallet, Value::Null) {
            return Err(validation(format!(
                "{kind} takes wallet or wallets, not both"
            )));
        }
        if !matches!(wallets,Value::List(v) if v.iter().all(|v| matches!(v,Value::Str(_)))) {
            return Err(validation(format!(
                "{kind} wallets must be an array of strings"
            )));
        }
        return Ok(wallets.clone());
    }
    if !matches!(wallet, Value::Null | Value::Str(_)) {
        return Err(validation(format!("{kind} wallet must be a string")));
    }
    Ok(if truthy(wallet) {
        Value::List(vec![wallet.clone()])
    } else {
        Value::Null
    })
}
/// `ui.reports.export_summary_pdf` admits only its own arguments: an
/// explicit `start`/`end` range or the book's tax `year`, the wallets and
/// the cover snapshot.
fn summary_args(raw: &Value) -> Result<()> {
    const KIND: &str = "ui.reports.export_summary_pdf";
    if let Value::Dict(fields) = raw {
        let mut unknown: Vec<_> = fields
            .iter()
            .filter_map(|(k, _)| match k {
                kassiber_pyjson::Key::Str(k)
                    if ![
                        "start",
                        "end",
                        "year",
                        "wallets",
                        "include_snapshot",
                        "draft",
                        "privacy_mode",
                    ]
                    .iter()
                    .any(|a| k.as_str() == Some(a)) =>
                {
                    Some(k.clone())
                }
                _ => None,
            })
            .collect();
        unknown.sort();
        if !unknown.is_empty() {
            return Err(
                validation(format!("{KIND} received unsupported arguments")).with_details(dict([
                    (
                        "unsupported",
                        Value::List(unknown.into_iter().map(Value::Str).collect()),
                    ),
                ])),
            );
        }
    }
    match value(raw, "wallets") {
        Value::Null => (),
        Value::List(v) if v.iter().all(|v| matches!(v, Value::Str(_))) => {
            if v.is_empty() {
                return Err(validation(format!(
                    "{KIND} requires at least one selected wallet"
                )));
            }
        }
        _ => {
            return Err(validation(format!(
                "{KIND} wallets must be an array of strings"
            )))
        }
    }
    if !matches!(get(raw, "include_snapshot"), None | Some(Value::Bool(_))) {
        return Err(validation(format!(
            "{KIND} include_snapshot must be a boolean"
        )));
    }
    match value(raw, "year") {
        Value::Null => (),
        Value::Int(year) if (2009..=2100).contains(&i64::try_from(year.clone()).unwrap_or(0)) => {
            if !matches!(value(raw, "start"), Value::Null)
                || !matches!(value(raw, "end"), Value::Null)
            {
                return Err(validation(format!(
                    "{KIND} takes a year or a start/end range, not both"
                )));
            }
        }
        _ => {
            return Err(validation(format!(
                "{KIND} year must be an integer between 2009 and 2100"
            )))
        }
    }
    Ok(())
}

/// The full report's CSV bundle is a ZIP: a requested path without the
/// `.zip` suffix gets it, as Python's source-of-funds bundle does.
fn csv_bundle_path(command: &str, path: PathBuf) -> PathBuf {
    if matches!(command, "reports.export-csv" | "reports.export-wealth-csv")
        && !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
    {
        path.with_extension("zip")
    } else {
        path
    }
}

/// Paths supplied by the CLI have already been expanded by crates/paths.
/// Managed desktop roots come from that same resolved book, never request args.
pub fn execute(
    conn: &Connection,
    command: &str,
    args: &Value,
    exports_root: &Path,
    sources: &dyn Sources,
) -> Result<Value> {
    if matches!(
        command,
        "reports.cross-check" | "ui.reports.export_cross_check"
    ) {
        return cross_check_request::execute(conn, command, args, exports_root, sources);
    }
    if command == "reports.export-commercial-subledger-csv" {
        return commercial::export(conn, args);
    }
    // A what-if price is the exit-tax preview's alone: a handoff rests on market quotes, so
    // an export that names one is refused before anything is read or written.
    if matches!(
        command,
        "ui.reports.export_exit_tax_pdf" | "ui.reports.export_exit_tax_xlsx"
    ) && !matches!(value(args, "assumed_btc_price"), Value::Null)
    {
        return Err(validation(
            "Exit-tax exports use market prices; assumed_btc_price is for the preview only",
        ));
    }
    export::admitted(conn, || {
        execute_admitted(conn, command, args, exports_root, sources)
    })
}
fn execute_admitted(
    conn: &Connection,
    command: &str,
    raw: &Value,
    exports_root: &Path,
    sources: &dyn Sources,
) -> Result<Value> {
    // `reports export-austrian` is Python's alias of the Austrian PDF.
    let command = if command == "reports.export-austrian" {
        "reports.export-austrian-e1kv-pdf"
    } else {
        command
    };
    let draft = draft_mode(raw);
    let desktop = command.starts_with("ui.");
    let xlsx = command == "ui.reports.export_xlsx"
        || command == "ui.reports.export_austrian_e1kv_xlsx"
        || command == "ui.reports.export_exit_tax_xlsx"
        || command == "ui.reports.export_wealth_xlsx"
        || command == "ui.transactions.export_xlsx"
        || (command == "transactions.export" && text(raw, "export_format") == "xlsx")
        || command == "ui.reports.export_year_handoff";
    if !desktop && command != "transactions.export" {
        // The CLI admits final accounting exports against source freshness
        // before it reads anything else. Draft exports and wealth statements
        // carry their own draft disclosure instead of hard-blocking.
        if !draft
            && matches!(
                command,
                "reports.export-year-handoff"
                    | "reports.export-pdf"
                    | "reports.export-summary-pdf"
                    | "reports.export-exit-tax-pdf"
                    | "reports.export-austrian-e1kv-pdf"
                    | "reports.export-xlsx"
                    | "reports.export-csv"
                    | "reports.export-capital-gains-csv"
                    | "reports.export-austrian-e1kv-csv"
                    | "reports.export-austrian-e1kv-xlsx"
                    | "reports.export-exit-tax-xlsx"
            )
        {
            let (_, profile) = kassiber_setup::references::scope(conn, raw)?;
            freshness(conn, &profile)?;
        }
        let target = csv_bundle_path(
            command,
            PathBuf::from(text(
                raw,
                if command == "reports.export-austrian-e1kv-csv" {
                    "dir"
                } else {
                    "file"
                },
            )),
        );
        return export::export(conn, command, raw, &target, sources);
    }
    if command == "transactions.export" {
        let days = !matches!(value(raw, "from_day"), Value::Null)
            || !matches!(value(raw, "to_day"), Value::Null);
        if !matches!(value(raw, "period"), Value::Null) && days {
            return Err(validation("Use --period or --from/--to, not both"));
        }
    }
    let mut args = raw.clone();
    if desktop {
        replace(&mut args, "workspace", Value::Null);
        replace(&mut args, "profile", Value::Null);
    }
    let profile = if command == "ui.transactions.export_platform_csv" {
        Value::Null
    } else {
        kassiber_setup::references::scope(conn, &args)?.1
    };
    let mut range_label = None;
    if desktop
        && !draft
        && !matches!(
            command,
            "ui.transactions.export_csv"
                | "ui.transactions.export_xlsx"
                | "ui.transactions.export_platform_csv"
                | "ui.source_funds.export_pdf"
                | "ui.reports.export_wealth_pdf"
                | "ui.reports.export_wealth_xlsx"
                | "ui.reports.export_wealth_csv"
        )
    {
        freshness(conn, &profile)?;
    }
    let (native, stem, suffix, scope) = match command {
        "reports.export-csv"
        | "ui.reports.export_csv"
        | "ui.reports.export_xlsx"
        | "ui.reports.export_pdf" => {
            if desktop {
                if get(raw, "year").is_some() || get(raw, "tax_year").is_some() {
                    return Err(validation(format!(
                        "{command} does not support a tax year; use an annual tax export instead"
                    )));
                }
                if !matches!(value(raw, "wallet"), Value::Null | Value::Str(_)) {
                    return Err(validation(format!("{command} wallet must be a string")));
                }
                if command == "ui.reports.export_xlsx"
                    && !matches!(get(raw, "verify"), None | Some(Value::Bool(_)))
                {
                    return Err(validation(format!("{command} verify must be a boolean")));
                }
                if get(raw, "history_limit").is_none() {
                    replace(&mut args, "history_limit", Value::Int(0.into()));
                }
            }
            (
                if xlsx {
                    "reports.export-xlsx"
                } else if command == "ui.reports.export_pdf" {
                    "reports.export-pdf"
                } else {
                    "reports.export-csv"
                },
                "kassiber-report".into(),
                if xlsx {
                    ".xlsx"
                } else if command == "ui.reports.export_pdf" {
                    ".pdf"
                } else {
                    // The full report's CSV is a bundle of tables.
                    ".zip"
                },
                "report",
            )
        }
        "ui.reports.export_summary_pdf" => {
            summary_args(raw)?;
            (
                "reports.export-summary-pdf",
                "kassiber-summary-report".into(),
                ".pdf",
                "summary_report",
            )
        }
        "ui.reports.export_year_handoff" => {
            if let Value::Dict(fields) = raw {
                let mut unknown: Vec<_> = fields
                    .iter()
                    .filter_map(|(k, _)| match k {
                        kassiber_pyjson::Key::Str(k)
                            if !matches!(k.as_str(), Some("year" | "draft" | "privacy_mode")) =>
                        {
                            Some(k.clone())
                        }
                        _ => None,
                    })
                    .collect();
                unknown.sort();
                if !unknown.is_empty() {
                    return Err(validation(
                        "ui.reports.export_year_handoff received unsupported arguments",
                    )
                    .with_details(dict([(
                        "unsupported",
                        Value::List(unknown.into_iter().map(Value::Str).collect()),
                    )])));
                }
            }
            if !matches!(value(raw, "year"), Value::Int(_)) {
                return Err(validation(
                    "ui.reports.export_year_handoff requires an integer year",
                ));
            }
            (
                "reports.export-year-handoff",
                format!("kassiber-year-handoff-{}", py_str(value(raw, "year"))),
                ".xlsx",
                "year_handoff",
            )
        }
        "ui.reports.export_wealth_pdf"
        | "ui.reports.export_wealth_xlsx"
        | "ui.reports.export_wealth_csv" => {
            let preview = execute_with_sources(conn, "reports.wealth", &args, sources)?;
            let as_of = value(&preview, "asOfDate").clone();
            if truthy(value(&preview, "isDraft")) {
                replace(&mut args, "draft", Value::Bool(true));
            }
            replace(&mut args, "as_of", as_of.clone());
            let (native, suffix) = match command {
                "ui.reports.export_wealth_pdf" => ("reports.export-wealth-pdf", ".pdf"),
                "ui.reports.export_wealth_xlsx" => ("reports.export-wealth-xlsx", ".xlsx"),
                _ => ("reports.export-wealth-csv", ".zip"),
            };
            let stem = format!("kassiber-wealth-{}", py_str(&as_of));
            (native, stem, suffix, "wealth")
        }
        "ui.reports.export_exit_tax_xlsx" | "ui.reports.export_exit_tax_pdf" => {
            // A draft export resolves its departure date through the writer's
            // draft-aware model; the strict read would refuse a blocked book.
            let departure = if draft_mode(&args) {
                let model = crate::exit_pdf::model(conn, &args, sources)?;
                value(value(&model, "report"), "departureDate").clone()
            } else {
                let report = execute_with_sources(conn, "reports.exit-tax", &args, sources)?;
                value(&report, "departureDate").clone()
            };
            replace(&mut args, "departure_date", departure.clone());
            let pdf = command == "ui.reports.export_exit_tax_pdf";
            (
                if pdf {
                    "reports.export-exit-tax-pdf"
                } else {
                    "reports.export-exit-tax-xlsx"
                },
                format!("kassiber-exit-tax-{}", py_str(&departure)),
                if pdf { ".pdf" } else { ".xlsx" },
                "exit_tax",
            )
        }
        "ui.source_funds.export_pdf" => {
            if !matches!(value(raw, "case"), Value::Null | Value::Str(_)) {
                return Err(validation(
                    "ui.source_funds.export_pdf case must be a string",
                ));
            }
            (
                "reports.export-source-funds-pdf",
                "kassiber-source-funds".into(),
                ".pdf",
                "source_funds",
            )
        }
        "ui.reports.export_austrian_e1kv_pdf" => (
            "reports.export-austrian-e1kv-pdf",
            format!("kassiber-austrian-e1kv-{}", py_str(value(raw, "year"))),
            ".pdf",
            "austrian_e1kv",
        ),
        "ui.reports.export_austrian_e1kv_xlsx" => (
            "reports.export-austrian-e1kv-xlsx",
            format!("kassiber-austrian-e1kv-{}", py_str(value(raw, "year"))),
            ".xlsx",
            "austrian_e1kv",
        ),
        "reports.export-austrian-e1kv-csv" | "ui.reports.export_austrian_e1kv_csv" => (
            "reports.export-austrian-e1kv-csv",
            format!("kassiber-austrian-e1kv-{}-csv", py_str(value(raw, "year"))),
            "",
            "austrian_e1kv",
        ),
        "ui.reports.export_capital_gains_csv" => {
            if draft {
                return Err(validation(
                    "Capital-gains CSV does not support draft exports; resolve blockers or export a draft PDF/XLSX/wealth statement instead.",
                ));
            }
            let year = value(raw, "year");
            let stem = if matches!(year, Value::Null) {
                "kassiber-capital-gains".into()
            } else {
                format!("kassiber-capital-gains-{}", py_str(year))
            };
            (
                "reports.export-capital-gains-csv",
                stem,
                ".csv",
                "capital_gains",
            )
        }
        "transactions.export"
        | "ui.transactions.export_csv"
        | "ui.transactions.export_xlsx"
        | "ui.transactions.export_platform_csv" => {
            if desktop {
                let mut allowed = vec!["wallet", "wallets", "range", "from", "to", "timezone"];
                if command == "ui.transactions.export_platform_csv" {
                    allowed.push("platform");
                }
                if let Value::Dict(fields) = raw {
                    let mut unknown: Vec<_> = fields
                        .iter()
                        .filter_map(|(k, _)| match k {
                            kassiber_pyjson::Key::Str(k)
                                if !allowed.iter().any(|a| k.as_str() == Some(a)) =>
                            {
                                Some(k.clone())
                            }
                            _ => None,
                        })
                        .collect();
                    unknown.sort();
                    if !unknown.is_empty() {
                        return Err(validation(format!(
                            "{command} received unsupported arguments"
                        ))
                        .with_details(dict([(
                            "unsupported",
                            Value::List(unknown.into_iter().map(Value::Str).collect()),
                        )])));
                    }
                }
                if command == "ui.transactions.export_platform_csv"
                    && !matches!(value(raw, "platform"), Value::Str(_))
                {
                    return Err(validation(format!("{command} requires a platform")));
                }
                replace(&mut args, "wallets", wallet_args(command, raw)?);
                for name in ["range", "from", "to", "timezone"] {
                    let v = value(raw, name);
                    if !matches!(v, Value::Null | Value::Str(_)) {
                        return Err(validation(format!("{command} {name} must be a string")));
                    }
                    if matches!(v,Value::Str(v) if v.as_str().is_some_and(|v| kassiber_pytext::strip(v).is_empty()))
                    {
                        return Err(validation(format!("{command} {name} must not be empty")));
                    }
                }
            } else {
                if !["csv", "xlsx", "cointracking-csv", "blockpit-csv"]
                    .contains(&text(raw, "export_format").as_str())
                {
                    return Err(AppError::new(
                        "not_implemented",
                        "This transaction export format is not implemented in the Rust backend yet",
                    ));
                }
                let period = value(raw, "period");
                let days = !matches!(value(raw, "from_day"), Value::Null)
                    || !matches!(value(raw, "to_day"), Value::Null);
                replace(
                    &mut args,
                    "range",
                    if truthy(period) {
                        s(py_str(period).replace('-', "_"))
                    } else {
                        Value::Null
                    },
                );
                replace(&mut args, "from", value(raw, "from_day").clone());
                replace(&mut args, "to", value(raw, "to_day").clone());
                // Python ignores a timezone alone on the CLI.
                if matches!(period, Value::Null) && !days {
                    replace(&mut args, "timezone", Value::Null);
                }
            }
            let profile = if command == "ui.transactions.export_platform_csv"
                && ["range", "from", "to", "timezone"]
                    .iter()
                    .any(|key| !matches!(value(raw, key), Value::Null))
            {
                kassiber_setup::references::scope(conn, &args)?.1
            } else {
                profile.clone()
            };
            if let Some(range) = range(conn, &profile, &args, sources)? {
                range_label = Some(
                    range
                        .label()
                        .map_err(|e| AppError::new("internal_error", e))?,
                );
                replace(&mut args, "export_range", range.payload()?);
            }
            let platform = if command == "ui.transactions.export_platform_csv" {
                Some(platform_csv::platform(value(raw, "platform"))?)
            } else if command == "transactions.export" {
                match text(raw, "export_format").as_str() {
                    "cointracking-csv" => Some("cointracking"),
                    "blockpit-csv" => Some("blockpit"),
                    _ => None,
                }
            } else {
                None
            };
            if let Some(platform) = platform {
                replace(&mut args, "platform", s(platform));
            }
            let stem = format!(
                "{}{}",
                platform
                    .map(|p| format!("kassiber-{p}"))
                    .unwrap_or_else(|| "kassiber-transactions".into()),
                range_label.map(|l| format!("-{l}")).unwrap_or_default()
            );
            (
                if platform.is_some() {
                    "reports.export-platform-csv"
                } else if xlsx {
                    "reports.export-transactions-xlsx"
                } else {
                    "reports.export-transactions-csv"
                },
                stem,
                if xlsx { ".xlsx" } else { ".csv" },
                "transactions",
            )
        }
        _ => {
            return Err(AppError::new(
                "not_implemented",
                format!("{command} is not implemented in the Rust backend yet"),
            ))
        }
    };
    let privacy = privacy_mode(raw);
    let stem = if privacy && !stem.ends_with("-minimal") {
        format!("{stem}-minimal")
    } else {
        stem
    };
    let stem = if (draft || draft_mode(&args)) && !stem.ends_with("-draft") {
        format!("{stem}-draft")
    } else {
        stem
    };
    let target = if desktop {
        managed(exports_root, &stem, suffix, &now(conn, sources)?.0)?
    } else {
        PathBuf::from(text(
            raw,
            if native == "reports.export-austrian-e1kv-csv" {
                "dir"
            } else {
                "file"
            },
        ))
    };
    let mut result = export::export(conn, native, &args, &target, sources)?;
    if desktop {
        let format = if xlsx {
            "xlsx"
        } else if native.ends_with("-pdf") {
            "pdf"
        } else {
            "csv"
        };
        replace(&mut result, "format", s(format));
        replace(&mut result, "scope", s(scope));
        if scope == "capital_gains" {
            replace(&mut result, "tax_year", value(raw, "year").clone());
        }
        replace(
            &mut result,
            "filename",
            s(target.file_name().unwrap().to_string_lossy().into_owned()),
        );
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixed;
    impl Sources for Fixed {
        fn uuid(&self, _: &Connection) -> Result<String> {
            Ok("00000000-0000-0000-0000-000000000001".into())
        }
        fn now(&self, _: &Connection) -> Result<String> {
            Ok("2026-01-02T03:04:05Z".into())
        }
    }
    #[test]
    fn exit_tax_exports_refuse_an_assumed_price() {
        let root = tempfile::tempdir().unwrap();
        let book = kassiber_store::Book::create(&root.path().join("data"), None).unwrap();
        for kind in [
            "ui.reports.export_exit_tax_pdf",
            "ui.reports.export_exit_tax_xlsx",
        ] {
            let args = kassiber_envelope::dict([("assumed_btc_price", s("150000"))]);
            let err = execute(
                book.connection(),
                kind,
                &args,
                &root.path().join("exports"),
                &Fixed,
            )
            .unwrap_err();
            assert_eq!(err.code, "validation", "{kind}");
            assert!(err.message.contains("assumed_btc_price"), "{kind}");
            assert!(
                !root.path().join("exports").exists(),
                "{kind} wrote nothing"
            );
        }
    }

    #[test]
    fn managed_csv_paths_do_not_overwrite_existing_actions() {
        let root = tempfile::tempdir().unwrap();
        let book = kassiber_store::Book::create(&root.path().join("data"), None).unwrap();
        let conn = book.connection();
        conn.execute_batch(include_str!("../tests/data/book.sql"))
            .unwrap();
        let exports = root.path().join("exports");
        let args = dict::<&str>([]);
        let first = execute(conn, "ui.transactions.export_csv", &args, &exports, &Fixed).unwrap();
        let first_path = PathBuf::from(text(&first, "file"));
        let bytes = std::fs::read(&first_path).unwrap();
        let reserved = exports.join("reports/kassiber-transactions-20260102-030405-2.csv");
        std::fs::create_dir(&reserved).unwrap();
        let second = execute(conn, "ui.transactions.export_csv", &args, &exports, &Fixed).unwrap();
        assert_eq!(
            text(&second, "filename"),
            "kassiber-transactions-20260102-030405-3.csv"
        );
        assert_eq!(std::fs::read(first_path).unwrap(), bytes);
        assert!(reserved.is_dir());
    }
}
