//! Wallet family registration. Unsupported wallet operations stay disabled.
use crate::argparse::Namespace;
use kassiber_envelope::AppError;
use kassiber_envelope::{dict, s};
use kassiber_pyjson::Value;
use kassiber_runtime::store::Book;
use kassiber_wallets::{config, descriptors, material, Operation};
use serde_json::{json, Value as Json};
use std::io::{Read, Write};

/// The `INDEX=VALUE` answers of a Smart Import plan, one object per file.
fn inbox_choices(namespace: &Namespace) -> Result<Value, AppError> {
    let mut choices: Vec<(i64, Value)> = Vec::new();
    for key in ["wallet", "label", "timezone", "overlap", "rows", "columns"] {
        let Some(Value::List(answers)) = namespace.get(&format!("inbox_{key}")) else {
            continue;
        };
        for answer in answers {
            let text = kassiber_envelope::py_str(answer);
            let (index, value) = text
                .split_once('=')
                .and_then(|(index, value)| Some((index.trim().parse::<i64>().ok()?, value)))
                .filter(|(index, value)| *index > 0 && !value.trim().is_empty())
                .ok_or_else(|| {
                    AppError::new("validation", format!("--{key} needs INDEX=VALUE"))
                        .with_hint("Use the file number of the plan, for example --wallet 2=new.")
                })?;
            let at = choices.iter().position(|(known, _)| *known == index);
            let at = at.unwrap_or_else(|| {
                choices.push((index, dict([("index", Value::from(index))])));
                choices.len() - 1
            });
            if kassiber_envelope::get(&choices[at].1, key).is_some() {
                return Err(AppError::new(
                    "validation",
                    format!("--{key} is given twice for file {index}"),
                ));
            }
            let value = match key {
                // The matching is in a file of its own.
                "columns" => plan_json(&kassiber_wallets::file_import::ledger::read_map(
                    value.trim(),
                )?)?,
                _ => s(value.trim()),
            };
            kassiber_envelope::set(&mut choices[at].1, key, value);
        }
    }
    Ok(Value::List(
        choices.into_iter().map(|(_, choice)| choice).collect(),
    ))
}

pub fn execute(
    namespace: &Namespace,
    book: &mut dyn Book,
    stdin: &mut dyn Read,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
    stdin_is_tty: bool,
) -> Result<Value, AppError> {
    if let Some(command @ ("inbox-plan" | "inbox-apply")) = namespace.text("wallets_command") {
        let mut args = dict(
            ["paths", "token", "selected", "confirm"]
                .into_iter()
                .filter_map(|key| namespace.get(key).map(|value| (key, value.clone()))),
        );
        kassiber_envelope::set(&mut args, "choices", inbox_choices(namespace)?);
        let mut result = book.inbox_batch(&args, command == "inbox-apply")?;
        // Only a running daemon remembers what it could take back. Use
        // `imports rollback` for a single run.
        if let Value::Dict(fields) = &mut result {
            fields.retain(|(key, _)| *key != "undo".into());
        }
        return Ok(result);
    }
    if let Some(command @ ("attach-btcpay" | "attach-bullbitcoin-wallet" | "sync-btcpay")) =
        namespace.text("wallets_command")
    {
        return book.service(
            &format!("wallets.{command}"),
            &crate::connections::arguments(namespace),
        );
    }
    if let Some(command @ ("coverage" | "attest-coverage")) = namespace.text("wallets_command") {
        // Source coverage (docs/reference/desktop.md#sources-live-sync-and-file-snapshots).
        let keys: &[&str] = if command == "coverage" {
            &["workspace", "profile", "wallet", "period_end", "check_file"]
        } else {
            &[
                "workspace",
                "profile",
                "wallet",
                "kind",
                "date",
                "note",
                "clear",
            ]
        };
        let args = dict(
            keys.iter()
                .map(|key| (*key, namespace.get(key).cloned().unwrap_or(Value::Null))),
        );
        return book.service(&format!("wallets.{command}"), &args);
    }
    if namespace.text("wallets_command") == Some("merchant-evidence") {
        // Merchant evidence (docs/reference/coinos.md#merchant-invoices).
        let args = dict(
            ["workspace", "profile", "wallet", "transaction", "limit"]
                .map(|key| (key, namespace.get(key).cloned().unwrap_or(Value::Null))),
        );
        return book.service("wallets.merchant-evidence", &args);
    }
    if namespace.text("wallets_command") == Some("checkpoints") {
        // Only the leaf's own arguments; the service refuses anything else.
        let leaf = namespace.text("checkpoints_command").unwrap_or_default();
        let args = dict(
            [
                "workspace",
                "profile",
                "wallet",
                "history",
                "btc",
                "date",
                "asset",
                "note",
                "attachment",
                "id",
                "file",
                "backend",
            ]
            .into_iter()
            .filter_map(|key| namespace.get(key).map(|value| (key, value.clone()))),
        );
        return book.service(&format!("wallets.checkpoints.{leaf}"), &args);
    }
    if namespace.text("wallets_command") == Some("import-samourai") {
        return book.import_samourai(kassiber_wallets::file_import::samourai::Request {
            workspace: namespace.get("workspace").cloned(),
            profile: namespace.get("profile").cloned(),
            label: namespace.text("label").unwrap_or_default().into(),
            account: namespace.text("account").map(str::to_owned),
            backend: namespace.text("backend").map(str::to_owned),
            network: namespace.text("network").map(str::to_owned),
            gap_limit: namespace
                .get("gap_limit")
                .filter(|v| **v != Value::Null)
                .cloned(),
            file: namespace.text("source_set_file").unwrap_or_default().into(),
            source_set: None,
        });
    }
    match namespace.text("wallets_command") {
        Some("reveal-descriptor") => {
            return book.reveal_wallet_secrets(
                namespace.get("workspace"),
                namespace.get("profile"),
                namespace.text("wallet").unwrap_or_default(),
            )
        }
        Some("identify") => {
            return book.identify_wallets_cli(
                namespace.get("workspace"),
                namespace.get("profile"),
                identify_args(namespace),
            )
        }
        _ => {}
    }
    let column_map = if namespace.text("wallets_command") == Some("import-ledger") {
        column_map(namespace)?
    } else {
        None
    };
    let (workspace_id, profile_id) =
        book.resolve_scope(namespace.get("workspace"), namespace.get("profile"))?;
    let wallet = namespace.text("wallet").unwrap_or_default().to_owned();
    if matches!(
        namespace.text("wallets_command"),
        Some("preview-document" | "import-document")
    ) {
        return document(
            namespace,
            book,
            (&profile_id, &wallet),
            stdin,
            stdout,
            stderr,
            stdin_is_tty,
        );
    }
    let operation = match namespace.text("wallets_command").unwrap_or_default() {
        command @ ("sync-kraken" | "sync-coinbase" | "sync-binance" | "sync-bitpanda"
        | "sync-bitvavo" | "sync-bitstamp" | "sync-bitfinex" | "sync-bitcoinde"
        | "sync-coinos") => {
            return book.import_exchange_api(
                &profile_id,
                &wallet,
                namespace.text("backend").unwrap_or_default(),
                command.strip_prefix("sync-").expect("sync command"),
                changed_rows(namespace)?,
            );
        }
        "sync" => {
            return book.wallet_sync(
                &profile_id,
                namespace.text("wallet"),
                namespace.flag("all"),
                namespace.flag("force_full"),
            );
        }
        "import-ledger" => {
            if let Some(mut plan) = table_plan(namespace)? {
                if namespace.text("changed_rows") == Some("import") {
                    return Err(AppError::new(
                        "validation",
                        "--plan never stores a row of the table twice",
                    )
                    .with_hint("Use --changed-rows skip to keep the book's version."));
                }
                plan.state_fee(amount_includes_fee(namespace));
                let file = namespace.text("file").unwrap_or_default();
                return book.import_table(
                    &profile_id,
                    &wallet,
                    kassiber_wallets::file_import::ledger::map_path(file)?,
                    plan,
                    namespace.text("changed_rows") == Some("skip"),
                );
            }
            return book.import_ledger_file(
                kassiber_wallets::file_import::Request {
                    profile_id,
                    wallet,
                    file: namespace.text("file").unwrap_or_default().into(),
                    format: kassiber_wallets::file_import::Format::Ledger,
                    mode: None,
                    companion: None,
                    timezone: None,
                    changed_rows: changed_rows(namespace)?,
                    amount_includes_fee: amount_includes_fee(namespace),
                },
                column_map,
            );
        }
        "import-csv"
        | "import-json"
        | "import-phoenix"
        | "import-coinosv3"
        | "import-river"
        | "import-bull"
        | "import-bullbitcoin"
        | "import-coinfinity"
        | "import-21bitcoin"
        | "import-pocket"
        | "import-pocketbitcoin"
        | "import-relai"
        | "import-traderepublic"
        | "import-strike"
        | "import-bisq"
        | "import-bitpanda"
        | "import-bitvavo"
        | "import-bitstamp"
        | "import-bitfinex"
        | "import-bitcoinde"
        | "import-ledger-live"
        | "import-cointracking"
        | "import-blockpit"
        | "import-binance-supplemental"
        | "import-binance-history"
        | "import-btcpay"
        | "import-wasabi" => {
            return book.import_wallet_file(kassiber_wallets::file_import::Request {
                profile_id,
                wallet,
                mode: namespace.text("mode").map(str::to_owned),
                companion: namespace.text("transactions").map(str::to_owned),
                timezone: namespace.text("timezone").map(str::to_owned),
                changed_rows: changed_rows(namespace)?,
                amount_includes_fee: amount_includes_fee(namespace),
                file: namespace.text("file").unwrap_or_default().into(),
                format: match namespace.text("wallets_command") {
                    Some("import-wasabi") => kassiber_wallets::file_import::Format::Wasabi,
                    Some("import-json") => kassiber_wallets::file_import::Format::Json,
                    Some("import-bull" | "import-bullbitcoin") => {
                        kassiber_wallets::file_import::Format::Bull
                    }
                    Some("import-river") => kassiber_wallets::file_import::Format::River,
                    Some("import-coinfinity") => kassiber_wallets::file_import::Format::Coinfinity,
                    Some("import-21bitcoin") => kassiber_wallets::file_import::Format::TwentyOne,
                    Some("import-relai") => kassiber_wallets::file_import::Format::Relai,
                    Some("import-traderepublic") => {
                        kassiber_wallets::file_import::Format::TradeRepublic
                    }
                    Some("import-strike") => kassiber_wallets::file_import::Format::Strike,
                    Some("import-bisq") => kassiber_wallets::file_import::Format::Bisq,
                    Some("import-bitpanda") => kassiber_wallets::file_import::Format::Bitpanda,
                    Some("import-bitvavo") => kassiber_wallets::file_import::Format::Bitvavo,
                    Some("import-bitstamp") => kassiber_wallets::file_import::Format::Bitstamp,
                    Some("import-bitfinex") => kassiber_wallets::file_import::Format::Bitfinex,
                    Some("import-bitcoinde") => kassiber_wallets::file_import::Format::Bitcoinde,
                    Some("import-cointracking") => {
                        kassiber_wallets::file_import::Format::CoinTracking
                    }
                    Some("import-binance-supplemental") => {
                        kassiber_wallets::file_import::Format::Binance
                    }
                    Some("import-binance-history") => {
                        kassiber_wallets::file_import::Format::BinanceHistory
                    }
                    Some("import-blockpit") => kassiber_wallets::file_import::Format::Blockpit,
                    Some("import-ledger-live") => kassiber_wallets::file_import::Format::LedgerLive,
                    Some("import-pocket" | "import-pocketbitcoin") => {
                        kassiber_wallets::file_import::Format::Pocket
                    }
                    Some("import-phoenix") => kassiber_wallets::file_import::Format::Phoenix,
                    Some("import-coinosv3") => kassiber_wallets::file_import::Format::CoinosV3,
                    Some("import-btcpay") => {
                        if namespace.text("input_format") == Some("json") {
                            kassiber_wallets::file_import::Format::BtcpayJson
                        } else {
                            kassiber_wallets::file_import::Format::BtcpayCsv
                        }
                    }
                    _ => kassiber_wallets::file_import::Format::Csv,
                },
            })
        }
        "list" => Operation::ListWithCompleteness { profile_id },
        "get" => Operation::Get { profile_id, wallet },
        "keys" => Operation::Keys { profile_id, wallet },
        "merge" => Operation::Merge {
            profile_id,
            wallet,
            into: namespace.text("into").unwrap_or_default().into(),
        },
        "add-key" => {
            let text = match secret(namespace, "descriptor", "Descriptor", stdin, stderr)? {
                Some(text) if !text.is_empty() => text,
                _ => match namespace.text("descriptor_file") {
                    Some(path) => read_file(path, true)?,
                    None => {
                        return Err(AppError::new("validation", "A public key is required")
                            .with_hint(
                                "Pass --descriptor-file, --descriptor-stdin or --descriptor-fd.",
                            ))
                    }
                },
            };
            Operation::AddKey {
                profile_id,
                wallet,
                material: text,
                script_type: namespace.text("script_type").map(Into::into),
            }
        }
        "remove-key" => Operation::RemoveKey {
            profile_id,
            wallet,
            key: match (namespace.text("key"), namespace.get("all")) {
                (Some(key), Some(Value::Bool(false)) | None) => Some(key.into()),
                (None, Some(Value::Bool(true))) => None,
                _ => {
                    return Err(AppError::new("validation", "Pass either --key or --all"));
                }
            },
        },
        "delete" => Operation::Delete {
            profile_id,
            wallet,
            cascade: namespace.get("cascade") == Some(&Value::Bool(true)),
        },
        "create" => Operation::Create {
            workspace_id,
            profile_id,
            label: namespace.text("label").unwrap_or_default().into(),
            kind: namespace.text("kind").unwrap_or_default().into(),
            account: namespace.text("account").map(str::to_owned),
            config: cli_config(namespace, false, stdin, stderr)?,
        },
        "update" => Operation::Update {
            profile_id,
            wallet,
            label: namespace.text("label").map(str::to_owned),
            account: namespace.text("account").map(str::to_owned),
            config: cli_config(namespace, true, stdin, stderr)?,
            clear: match namespace.get("clear") {
                Some(Value::List(v)) => v.iter().map(kassiber_envelope::py_str).collect(),
                _ => vec![],
            },
        },
        _ => {
            return book.derive_wallet(kassiber_wallets::Derive {
                profile_id,
                wallet,
                branch: namespace.text("branch").map(str::to_owned),
                start: namespace.get("start").cloned().unwrap_or(Value::from(0)),
                count: namespace.get("count").cloned(),
            })
        }
    };
    book.wallets(operation)
}

/// `--plan`: a matching for any table, inline or from an `@file`.
fn table_plan(
    namespace: &Namespace,
) -> Result<Option<kassiber_wallets::file_import::table_match::Plan>, AppError> {
    let raw = kassiber_pytext::strip(namespace.text("plan").unwrap_or_default());
    if raw.is_empty() {
        return Ok(None);
    }
    if namespace.text("column_map").is_some() {
        return Err(AppError::new(
            "validation",
            "Pass either --plan or --column-map",
        ));
    }
    let raw = match raw.strip_prefix('@') {
        Some(file) => kassiber_wallets::file_import::ledger::read_map(file)?,
        None => raw.into(),
    };
    kassiber_wallets::file_import::table_match::Plan::from_python(&plan_json(&raw)?).map(Some)
}

/// A plan's JSON, or the plan in a saved answer of `analyze-file --plan`.
fn plan_json(raw: &str) -> Result<Value, AppError> {
    let value = kassiber_pytext::loads(raw).map_err(|_| {
        AppError::new("validation", "plan must be valid JSON")
            .with_hint("Start from the plan of wallets analyze-file --plan '{}'.")
    })?;
    let plan = kassiber_envelope::get(&value, "data").unwrap_or(&value);
    Ok(kassiber_envelope::get(plan, "plan").unwrap_or(plan).clone())
}

fn column_map(
    namespace: &Namespace,
) -> Result<Option<kassiber_wallets::file_import::ledger::ColumnMap>, AppError> {
    let raw = kassiber_pytext::strip(namespace.text("column_map").unwrap_or_default());
    if raw.is_empty() {
        return Ok(None);
    }
    let raw = if let Some(file) = raw.strip_prefix('@') {
        kassiber_wallets::file_import::ledger::read_map(file)?
    } else {
        raw.into()
    };
    let value = kassiber_pytext::loads(&raw).map_err(|_| {
        AppError::new("validation", "column map must be valid JSON")
            .with_hint("Example: '{\"date\":\"Ausfuehrung\",\"amount\":\"Stueck\"}'")
    })?;
    if !matches!(value, Value::Dict(_)) {
        return Err(
            AppError::new("validation", "column map must be a JSON object")
                .with_hint(kassiber_wallets::file_import::ledger::column_map_hint()),
        );
    }
    Ok(Some(
        kassiber_wallets::file_import::ledger::ColumnMap::from_python(&value)?,
    ))
}

/// `wallets identify` arguments; an absent repeatable flag is no input.
/// `--changed-rows`: the answer to rows that look like a stored row
/// (docs/reference/imports.md#re-importing-a-newer-export).
/// `--amount-includes-fee true|false`: the file's statement of whether a
/// send's amount includes its fee.
fn amount_includes_fee(namespace: &Namespace) -> Option<bool> {
    namespace
        .text("amount_includes_fee")
        .map(|value| value == "true")
}

fn changed_rows(
    namespace: &Namespace,
) -> Result<Option<kassiber_wallets::file_import::ChangedRows>, AppError> {
    namespace
        .text("changed_rows")
        .map(kassiber_wallets::file_import::ChangedRows::parse)
        .transpose()
}

fn identify_args(namespace: &Namespace) -> kassiber_wallets::identify::CliArgs {
    let list = |name: &str| match namespace.get(name) {
        Some(Value::List(items)) => items.iter().map(kassiber_envelope::py_str).collect(),
        _ => vec![],
    };
    let text = |name: &str| namespace.text(name).map(str::to_owned);
    kassiber_wallets::identify::CliArgs {
        wallets: list("wallet"),
        addresses: list("address"),
        txids: list("txid"),
        candidates: list("candidate"),
        file: text("file"),
        csv: text("csv"),
        workbook: text("workbook"),
        workbook_offset: match namespace.get("workbook_offset") {
            Some(Value::Int(n)) => Some(n.clone()),
            _ => None,
        },
        scan_to_index: match namespace.get("scan_to_index") {
            Some(Value::Int(depth)) => depth.clone(),
            _ => kassiber_wallets::identify::DEFAULT_SCAN_TO_INDEX.into(),
        },
        verify_on_chain: namespace.flag("verify_on_chain"),
        verify_backend: text("verify_backend"),
    }
}

/// `_emit_wallet_identify`: JSON keeps the full report; the other formats
/// get one flat row per result.
pub fn identify_output(format: crate::render::Format, report: Value) -> Value {
    if format == crate::render::Format::Json {
        return report;
    }
    if let Some(summary) = kassiber_envelope::get(&report, "workbook_summary") {
        return summary.clone();
    }
    match kassiber_envelope::get(&report, "results") {
        Some(Value::List(results)) => Value::List(
            results
                .iter()
                .map(kassiber_wallets::identify::flatten_result_row)
                .collect(),
        ),
        _ => Value::List(vec![]),
    }
}

/// `wallets reveal-descriptor --material-only`: only the pasteable material,
/// as text; a wallet without any is refused.
pub fn material_text(namespace: &Namespace, payload: &Value) -> Result<String, AppError> {
    match kassiber_envelope::get(payload, "wallet_material") {
        Some(material) if kassiber_envelope::truthy(material) => {
            Ok(kassiber_envelope::py_str(material))
        }
        _ => Err(AppError::new(
            "validation",
            format!(
                "Wallet '{}' does not have a descriptor configured",
                namespace.text("wallet").unwrap_or_default()
            ),
        )),
    }
}

/// `core_file_analysis.analyze_file(args.file, column_map=..., sample_rows=...)`:
/// local only, no book, no AI call and no network access.
pub fn analyze_file(namespace: &Namespace) -> Result<Value, AppError> {
    use kassiber_wallets::file_import::analysis;
    if let Some(plan) = table_plan(namespace)? {
        return match_table(namespace, &plan, "sample_rows");
    }
    let mapping = column_map(namespace)?;
    let rows = match namespace.get("sample_rows") {
        Some(Value::Int(rows)) if *rows > 0.into() => usize::try_from(rows.clone())
            .unwrap_or(usize::MAX)
            .min(analysis::MAX_SAMPLE_ROWS),
        Some(Value::Int(_)) => 0,
        _ => analysis::DEFAULT_SAMPLE_ROWS,
    };
    analysis::analyze(
        namespace.text("file").unwrap_or_default(),
        mapping.as_ref(),
        rows,
    )
}

/// `--plan` without an import: the answer of `ui.wallets.table_match`, with
/// no book, so without its currency and its remembered matchings.
fn match_table(
    namespace: &Namespace,
    plan: &kassiber_wallets::file_import::table_match::Plan,
    limit: &str,
) -> Result<Value, AppError> {
    use kassiber_wallets::file_import::{ledger, table_match};
    let path = ledger::map_path(namespace.text("file").unwrap_or_default())?;
    if !path.is_file() {
        return Err(AppError::new("not_found", "File not found").with_hint("Check the path."));
    }
    let path = path.to_string_lossy();
    let limit = match namespace.get(limit) {
        Some(Value::Int(rows)) => Some(usize::try_from(rows.clone()).unwrap_or(0)),
        _ => None,
    };
    table_match::answer(&path, plan, limit, &table_match::Memory::default())
}

/// `write_generic_ledger_template(args.file)`: `.csv` by extension, else
/// `.xlsx`. No book is opened.
pub fn ledger_template(namespace: &Namespace) -> Result<Value, AppError> {
    use kassiber_wallets::file_import::ledger::template;
    let file = namespace.text("file").unwrap_or_default();
    template::write(
        std::path::Path::new(file),
        template::format_for(file),
        &kassiber_ai::clock::now_iso(),
    )
}

pub fn preview_ledger(namespace: &Namespace) -> Result<Value, AppError> {
    if let Some(plan) = table_plan(namespace)? {
        return match_table(namespace, &plan, "limit");
    }
    let mapping = column_map(namespace)?;
    let limit = namespace
        .get("limit")
        .filter(|v| **v != Value::Null)
        .map(kassiber_envelope::py_str)
        .map(|s| {
            if s.starts_with('-') {
                0
            } else {
                s.parse::<usize>().unwrap_or(usize::MAX)
            }
        })
        .unwrap_or(200);
    kassiber_wallets::file_import::ledger::preview(
        namespace.text("file").unwrap_or_default(),
        mapping.as_ref(),
        limit,
    )
}

fn document(
    namespace: &Namespace,
    book: &mut dyn Book,
    scope: (&str, &str),
    stdin: &mut dyn Read,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
    stdin_is_tty: bool,
) -> Result<Value, AppError> {
    use kassiber_envelope::get;
    use kassiber_wallets::file_import::document::DocumentPreview;
    let (profile_id, wallet) = scope;
    let importing = namespace.text("wallets_command") == Some("import-document");
    let target = book.document_target(profile_id, importing.then_some(wallet))?;
    let interactive =
        stdin_is_tty && !namespace.flag("non_interactive") && !namespace.flag("machine");
    if importing && !interactive {
        return Err(crate::document_review::required());
    }
    let value = |key| namespace.get(key).cloned().unwrap_or(Value::Null);
    let file = namespace.text("file").unwrap_or_default();
    let draft = book.preview_document(DocumentPreview {
        source_file: file.into(),
        provider_name: namespace.text("provider").map(str::to_owned),
        model: namespace.text("model").map(str::to_owned),
        confidence_threshold: value("confidence_threshold"),
        max_pages: value("max_pages"),
        pages: value("pages"),
        expected_fiat_currency: Some(target.fiat_currency.clone()),
    })?;
    if !importing {
        return Ok(draft);
    }
    let include = namespace.flag("include_quarantined");
    let selected = crate::document_review::select(
        &draft,
        &target.fiat_currency,
        include,
        interactive,
        stdin,
        stdout,
        stderr,
    )?;
    let rows = match get(&draft, "rows") {
        Some(Value::List(rows)) => rows.as_slice(),
        _ => return Err(AppError::new("validation", "Document OCR draft is invalid")),
    };
    let source_sha256 = get(&draft, "source")
        .and_then(|v| get(v, "sha256"))
        .map(kassiber_envelope::py_str)
        .unwrap_or_default();
    book.import_document(kassiber_runtime::store::ReviewedDocument {
        source_file: file,
        profile_id,
        wallet: target.wallet_id.as_deref().unwrap_or(wallet),
        rows,
        selected_row_ids: &selected,
        source_sha256: &source_sha256,
        include_quarantined: include,
        confidence_threshold: &value("confidence_threshold"),
        amount_includes_fee: amount_includes_fee(namespace),
    })
}

fn json_value(value: &Value) -> Result<Json, AppError> {
    serde_json::from_str(
        &kassiber_pyjson::dumps(value, &Default::default())
            .map_err(|_| AppError::new("validation", "Invalid wallet configuration"))?,
    )
    .map_err(|_| AppError::new("validation", "Invalid wallet configuration"))
}
fn read_file(path: &str, expand: bool) -> Result<String, AppError> {
    let expanded = if expand {
        if let Some(tail) = path.strip_prefix("~/") {
            std::env::var("HOME")
                .map(|h| format!("{h}/{tail}"))
                .unwrap_or_else(|_| path.into())
        } else {
            path.into()
        }
    } else {
        path.into()
    };
    std::fs::read_to_string(&expanded).map_err(|e| {
        let reason = match e.kind() {
            std::io::ErrorKind::NotFound => "No such file or directory",
            std::io::ErrorKind::PermissionDenied => "Permission denied",
            _ => "Could not read file",
        };
        AppError::new(
            "internal_error",
            format!(
                "[Errno {}] {reason}: {}",
                e.raw_os_error().unwrap_or(5),
                kassiber_pytext::repr_str(&expanded)
            ),
        )
    })
}
fn parse_json(raw: &str) -> Result<Json, AppError> {
    let value =
        kassiber_pytext::loads(raw).map_err(|e| AppError::new("internal_error", e.to_string()))?;
    json_value(&value)
}
fn secret(
    n: &Namespace,
    name: &str,
    label: &str,
    stdin: &mut dyn Read,
    stderr: &mut dyn Write,
) -> Result<Option<String>, AppError> {
    if let Some(value) = n.get(&format!("{name}_fd")).filter(|v| **v != Value::Null) {
        let fd = kassiber_envelope::py_str(value)
            .parse::<i32>()
            .map_err(|_| {
                AppError::new(
                    "invalid_passphrase",
                    "passphrase descriptor must be non-negative",
                )
            })?;
        let passphrase = kassiber_secrets::read_passphrase_from_fd(fd)
            .map_err(|e| AppError::new("invalid_passphrase", e.message))?;
        return Ok(Some(passphrase.expose().into()));
    }
    if n.get(&format!("{name}_stdin")) == Some(&Value::Bool(true)) {
        let mut text = String::new();
        stdin
            .read_to_string(&mut text)
            .map_err(|_| AppError::new("invalid_secret_input", "Could not read secret input"))?;
        if text.ends_with('\n') {
            text.pop();
        }
        if text.ends_with('\r') {
            text.pop();
        }
        if text.is_empty() {
            return Err(AppError::new(
                "invalid_secret_input",
                format!("{label} value read from stdin is empty"),
            ));
        }
        if text.contains('\0') {
            return Err(AppError::new(
                "invalid_secret_input",
                format!("{label} value contains NUL bytes"),
            ));
        }
        return Ok(Some(text));
    }
    if let Some(value) = n.text(name).filter(|s| !s.is_empty()) {
        let dashed = name.replace('_', "-");
        let _=writeln!(stderr,"warning: --{dashed} <value> exposes secrets in shell history; prefer --{dashed}-stdin or --{dashed}-fd FD.");
        return Ok(Some(value.into()));
    }
    Ok(None)
}
fn cli_config(
    n: &Namespace,
    update: bool,
    stdin: &mut dyn Read,
    stderr: &mut dyn Write,
) -> Result<Json, AppError> {
    let mut c = json!({});
    if !update {
        let active = ["descriptor", "change_descriptor", "sp_descriptor"]
            .into_iter()
            .filter(|name| n.get(&format!("{name}_stdin")) == Some(&Value::Bool(true)))
            .collect::<Vec<_>>();
        if active.len() > 1 {
            return Err(AppError::new(
                "invalid_secret_input",
                "only one --*-stdin option may be used per invocation",
            )
            .with_hint("Use --<name>-fd FD for additional secret inputs.")
            .with_details(dict([(
                "conflicting",
                Value::List(active.into_iter().map(s).collect()),
            )])));
        }
        for (name, label) in [
            ("descriptor", "Descriptor"),
            ("change_descriptor", "Change descriptor"),
            ("sp_descriptor", "Silent Payments descriptor"),
        ] {
            let text = secret(n, name, label, stdin, stderr)?;
            let text = match text {
                Some(s) if !s.is_empty() => Some(s),
                _ => n
                    .text(&format!("{name}_file"))
                    .map(|p| read_file(p, true))
                    .transpose()?,
            };
            if let Some(text) = text {
                let text = kassiber_pytext::strip(&text);
                if text.is_empty() && n.text(&format!("{name}_file")).is_some() {
                    return Err(AppError::new(
                        "app_error",
                        format!(
                            "{label} file '{}' is empty",
                            n.text(&format!("{name}_file")).unwrap_or_default()
                        ),
                    ));
                }
                if !text.is_empty() {
                    c[name] = json!(text);
                }
            }
        }
    }
    let secret_fields = c.clone();
    c = json!({});
    for raw in [
        n.text("config").map(str::to_owned),
        n.text("config_file")
            .map(|p| read_file(p, false))
            .transpose()?,
    ]
    .into_iter()
    .flatten()
    {
        let value = parse_json(&raw)?;
        let obj = value
            .as_object()
            .ok_or_else(|| AppError::new("validation", "Wallet config must be an object"))?;
        c.as_object_mut().unwrap().extend(obj.clone());
    }
    c.as_object_mut()
        .unwrap()
        .extend(secret_fields.as_object().unwrap().clone());
    if let Some(backend) = n.text("backend").filter(|s| !s.is_empty()) {
        c["backend"] = json!(kassiber_pytext::strip(backend).to_lowercase());
    }
    if !update {
        if let Some(text) = secret_fields.get("descriptor").and_then(Json::as_str) {
            let mut options = c.clone();
            for key in ["network", "chain"] {
                if let Some(value) = n.text(key).filter(|v| !v.is_empty()) {
                    options[key] = json!(value);
                }
            }
            if let Some(v) =
                material::bsms_for(text, &options).map_err(descriptors::Error::into_app)?
            {
                c["descriptor"] = v["descriptor"].clone();
                if c.get("change_descriptor").is_none() {
                    if let Some(change) = v.get("change_descriptor") {
                        c["change_descriptor"] = change.clone();
                    }
                }
                c["descriptor_source"] = json!("bsms");
                c["synthesize_change"] = json!(false);
            }
        }
        if let Some(types) = n.get("script_type").filter(|v| **v != Value::Null) {
            let types = json_value(types)?;
            if types.as_array().is_some_and(|v| !v.is_empty()) {
                let descriptor=secret_fields.get("descriptor").and_then(Json::as_str).ok_or_else(||AppError::new("validation","--script-type requires a bare xpub via --descriptor/--descriptor-file/--descriptor-stdin"))?;
                let m = material::normalize(descriptor, &json!({"script_types":types}))
                    .map_err(descriptors::Error::into_app)?;
                if m.get("xpub").is_some() {
                    c.as_object_mut().unwrap().remove("descriptor");
                    c.as_object_mut().unwrap().remove("change_descriptor");
                    c["xpub"] = m["xpub"].clone();
                    c["script_types"] = m["script_types"].clone();
                }
            }
        }
        let mut addresses = config::addresses(c.get("addresses"))?;
        if let Some(value) = n.get("address").filter(|v| **v != Value::Null) {
            addresses.extend(config::addresses(Some(&json_value(value)?))?);
        }
        if !addresses.is_empty() {
            c["addresses"] = json!(config::addresses(Some(&json!(addresses)))?);
        }
    }
    for key in [
        "chain",
        "network",
        "birthday",
        "policy_asset",
        "source_file",
        "source_format",
        "sp_scan_mode",
        "sp_scan_start_height",
        "sp_scan_start_date",
    ] {
        if let Some(value) = n.get(key).filter(|v| **v != Value::Null && **v != s("")) {
            c[key] = json_value(value)?;
        }
    }
    if let Some(gap) = n.get("gap_limit").filter(|v| **v != Value::Null) {
        let gap = json_value(gap)?;
        let value = gap.as_i64().unwrap_or(i64::MAX);
        if !(1..=5000).contains(&value) {
            return Err(AppError::new(
                if update { "validation" } else { "app_error" },
                if value <= 0 {
                    "Descriptor gap limit must be positive"
                } else {
                    "Descriptor gap limit must be 5000 or lower"
                },
            ));
        }
        c["gap_limit"] = gap;
    }
    for key in [
        "sp_full_history",
        "sp_acknowledge_full_history_warning",
        "sp_acknowledge_server_warning",
    ] {
        if n.get(key) == Some(&Value::Bool(true)) {
            c[key] = json!(true);
        }
    }
    if let Some(asset) = n.text("policy_asset").filter(|s| !s.is_empty()) {
        c["policy_asset"] = json!(config::asset_code(asset));
    }
    if let Some(file) = n.text("source_file") {
        c["source_file"] = json!(std::path::absolute(file)
            .map_err(|_| AppError::new("internal_error", "Could not resolve source file"))?
            .to_string_lossy());
    }
    if let Some(store) = n.text("store_id") {
        let store = kassiber_pytext::strip(store);
        if store.is_empty() {
            return Err(AppError::new(
                "validation",
                "BTCPay store id cannot be empty",
            ));
        }
        c["store_id"] = json!(store);
        c["sync_source"] = json!("btcpay");
    }
    if let Some(method) = n.text("payment_method_id") {
        c["payment_method_id"] = json!(config::payment_method(method)?);
        c["sync_source"] = json!("btcpay");
    }
    if !update {
        if n.text("store_id").is_some() || n.text("payment_method_id").is_some() {
            let method = c
                .get("payment_method_id")
                .and_then(Json::as_str)
                .unwrap_or("BTC-CHAIN")
                .to_owned();
            let method = method.as_str();
            if method == "BTC-ARK" {
                bark_source(n, &mut c)?;
            } else if !["BTC-CHAIN", "LBTC-CHAIN"].contains(&method) {
                let hint = if method.ends_with("-LN") || method.ends_with("-LNURL") {
                    "Lightning payments cannot be imported as wallet history. Keep this method as invoice provenance and add the Lightning node or wallet that receives the payments as its own connection."
                } else {
                    "Use an on-chain method such as BTC-CHAIN or LBTC-CHAIN, or keep this method as invoice provenance only."
                };
                return Err(AppError::new("validation", format!("BTCPay payment method '{method}' is not available through wallet-history sync")).with_hint(hint));
            }
            c["payment_method_id"] = json!(method);
        }
        if let Some(routes) = c.get("btcpay_provenance") {
            c["btcpay_provenance"] = config::provenance(routes)?;
        }
    }
    Ok(c)
}

/// A BTCPay Bark wallet (`BTC-ARK`, plugin 0.10 or later) with the checks
/// `btcpay setup` makes for its wallet source that need no server: a
/// `custom` wallet (custody links only those Bark rows), on Bitcoin, on the
/// network the user names. Setup takes the server's network and refuses one
/// a shared test prefix leaves open; here nothing is detected, so the
/// network must be named. The sync then checks that the plugin serves the
/// wallet and that the store's Ark addresses fit the book's network.
fn bark_source(n: &Namespace, c: &mut Json) -> Result<(), AppError> {
    let kind = n
        .text("kind")
        .map(|k| kassiber_pytext::strip(k).to_lowercase());
    if kind.as_deref().is_some_and(|k| k != "custom") {
        return Err(AppError::new(
            "validation",
            "A BTCPay Bark wallet (BTC-ARK) must be a custom wallet",
        )
        .with_hint("Create it with --kind custom, or let `btcpay setup` create it."));
    }
    if c.get("chain")
        .and_then(Json::as_str)
        .is_some_and(|chain| chain != "bitcoin")
    {
        return Err(AppError::new(
            "validation",
            "A BTCPay Bark wallet (BTC-ARK) holds bitcoin; --chain must be bitcoin",
        ));
    }
    if c.get("network")
        .and_then(Json::as_str)
        .is_none_or(|network| network.trim().is_empty())
    {
        return Err(AppError::new(
            "validation",
            "A BTCPay Bark wallet (BTC-ARK) needs its Bitcoin network",
        )
        .with_hint("No Bark field names the network. Pass --network (main, testnet4, signet, regtest), or let `btcpay setup` take the server's."));
    }
    c["chain"] = json!("bitcoin");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn inputs(fields: &[(&str, Value)]) -> Namespace {
        let mut n = Namespace::default();
        for (key, value) in fields {
            n.set(key, value.clone());
        }
        n
    }
    fn descriptor() -> String {
        let vectors: Json = serde_json::from_str(include_str!(
            "../../wallets/tests/vectors/python_descriptors.json"
        ))
        .unwrap();
        vectors["configs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["name"] == "kind-descriptor")
            .unwrap()["config"]["descriptor"]
            .as_str()
            .unwrap()
            .into()
    }
    #[test]
    fn cli_config_ports_public_xpub_sets_bsms_and_safe_stdin() {
        let descriptor = descriptor();
        let key = descriptor.strip_prefix("wpkh(").unwrap();
        let xpub = key.rsplit(']').next().unwrap().split('/').next().unwrap();
        let n = inputs(&[
            ("descriptor", s(xpub)),
            ("script_type", Value::List(vec![s("p2wpkh"), s("p2tr")])),
        ]);
        let c = cli_config(&n, false, &mut &b""[..], &mut Vec::new()).unwrap();
        assert_eq!(c["xpub"], xpub);
        assert_eq!(c["script_types"], json!(["p2tr", "p2wpkh"]));
        assert!(c.get("descriptor").is_none());
        let plan = descriptors::load(&json!({"descriptor":descriptor}))
            .map_err(descriptors::Error::into_app)
            .unwrap()
            .unwrap();
        let address = plan
            .derive(Some(0), 0, 1)
            .map_err(descriptors::Error::into_app)
            .unwrap()[0]["address"]
            .as_str()
            .unwrap()
            .to_owned();
        let bsms = format!(
            "BSMS 1.0\n{}\n/0/*,/1/*\n{address}",
            descriptor.replace("/0/*", "/**")
        );
        let n = inputs(&[("descriptor_stdin", Value::Bool(true))]);
        let c = cli_config(&n, false, &mut bsms.as_bytes(), &mut Vec::new()).unwrap();
        assert_eq!(c["descriptor"], descriptor);
        assert_eq!(c["change_descriptor"], descriptor.replace("/0/*", "/1/*"));
        assert_eq!(c["descriptor_source"], "bsms");
        assert!(cli_config(
            &n,
            false,
            &mut format!("{bsms}x").as_bytes(),
            &mut Vec::new()
        )
        .is_err());
        assert_eq!(c["synthesize_change"], false);
        let n = inputs(&[("descriptor", s(descriptor.as_str()))]);
        assert_eq!(
            cli_config(&n, false, &mut &b""[..], &mut Vec::new()).unwrap()["descriptor"],
            descriptor
        );
        let n = inputs(&[("script_type", Value::List(vec![s("p2wpkh")]))]);
        assert_eq!(
            cli_config(&n, false, &mut &b""[..], &mut Vec::new())
                .unwrap_err()
                .code,
            "validation"
        );
    }
    #[test]
    fn cli_config_creates_a_bark_wallet_source_with_setups_checks() {
        let bark = |extra: &[(&str, Value)]| {
            let mut fields = vec![
                ("store_id", s("shop")),
                ("payment_method_id", s("btc-ark")),
                ("kind", s("custom")),
                ("network", s("regtest")),
            ];
            for (key, value) in extra {
                fields.retain(|(k, _)| k != key);
                fields.push((key, value.clone()));
            }
            cli_config(&inputs(&fields), false, &mut &b""[..], &mut Vec::new())
        };
        let c = bark(&[]).unwrap();
        assert_eq!(c["payment_method_id"], "BTC-ARK");
        assert_eq!(c["sync_source"], "btcpay");
        assert_eq!(c["chain"], "bitcoin");
        assert_eq!(c["network"], "regtest");
        for refused in [
            bark(&[("kind", s("descriptor"))]),
            bark(&[("chain", s("liquid"))]),
            bark(&[("network", s(""))]),
        ] {
            assert_eq!(refused.unwrap_err().code, "validation");
        }
        let n = inputs(&[
            ("store_id", s("shop")),
            ("payment_method_id", s("btc-ark")),
            ("kind", s("custom")),
        ]);
        assert_eq!(
            cli_config(&n, false, &mut &b""[..], &mut Vec::new())
                .unwrap_err()
                .code,
            "validation"
        );
    }
}
