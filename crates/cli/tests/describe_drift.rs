//! The Rust tree's catalog against Python's `commands describe`
//! (`tests/fixtures/rust_port/commands_describe.json`).
//!
//! Every leaf of the generated tree must describe exactly as Python
//! describes it, implemented or not, so a leaf ported later starts from the
//! right contract. Catalog metadata is independent of execution support.

use kassiber_cli::describe::{describe, describe_leaf, leaves};
use kassiber_envelope::get;
use kassiber_pyjson::{dumps, Options, Value};

/// Python's catalog with the two flag texts the Rust tax-country registry
/// writes (`docs/reference/rust-shell.md#tax-countries`), the Rust-only
/// `cli_proxy` provider kind on `ai providers create|update --kind`
/// (`docs/reference/rust-shell.md#cli-proxy-providers`), plus each
/// Rust-only leaf described as its Python sibling with the name changed
/// (`docs/reference/rust-shell.md#rust-only-commands`): every other byte
/// must still be Python's.
/// Each Rust-only leaf and the Python leaf it is described like.
const RUST_ONLY_SIBLINGS: &[(&str, &str)] = &[
    ("sync-bitpanda", "sync-binance"),
    ("import-binance-history", "import-river"),
    ("sync-bitvavo", "sync-bitpanda"),
    ("import-bitvavo", "import-strike"),
    ("import-bitpanda", "import-strike"),
    ("sync-bitstamp", "sync-bitvavo"),
    ("import-bitstamp", "import-bitvavo"),
    ("sync-bitfinex", "sync-bitstamp"),
    ("import-bitfinex", "import-bitstamp"),
    ("sync-bitcoinde", "sync-bitfinex"),
    ("import-bitcoinde", "import-bitfinex"),
    ("sync-coinos", "sync-bitcoinde"),
    ("import-relai", "import-coinfinity"),
    ("import-traderepublic", "import-strike"),
];
/// Rust-only leaves with a grammar of their own and the Python leaf they
/// follow: Python has nothing to compare, so they describe themselves.
const RUST_ONLY_OWN: &[(&str, &str)] = &[
    ("import-bisq", "import-strike"),
    ("import-coinosv3", "import-phoenix"),
    ("merchant-evidence", "sync-coinos"),
    ("inbox-preview", "analyze-file"),
    ("inbox-plan", "inbox-preview"),
    ("inbox-apply", "inbox-plan"),
];

/// Rust-only leaves with no Python sibling to be described like, each with
/// the leaf it follows and its reviewed description
/// (docs/reference/backends.md#self-signed-certificates).
const RUST_ONLY_ENTRIES: &[(&str, &str)] = &[(
    "backends.reveal-token",
    r#"{"path":["backends","trust-certificate"],"command":"backends trust-certificate","kind":"backends.trust-certificate","help":"Fetch the TLS certificate a backend's server presents (an explicit network request) and print its SHA-256 fingerprint. Nothing is trusted until you compare that fingerprint with the server and re-run with --fingerprint; the certificate is then pinned for this backend only.","effect":"mutating","capability":"admin","needs_database":true,"supports_cursor":false,"supports_dry_run":false,"scope_flags":[],"may_prompt":false,"arguments":[{"name":"name","flags":[],"positional":true,"required":true,"repeatable":false,"choices":null,"secret_input":false,"help":"Backend name"},{"name":"fingerprint","flags":["--fingerprint"],"positional":false,"required":false,"repeatable":false,"choices":null,"secret_input":false,"help":"The SHA-256 fingerprint you confirmed (colons optional); pins the certificate only if the server still presents it"}]}"#,
)];

fn python_catalog() -> Value {
    fn field<'a>(value: &'a mut Value, name: &str) -> &'a mut Value {
        let Value::Dict(items) = value else {
            panic!("{name}: not an object")
        };
        let key = kassiber_pyjson::Key::Str(name.into());
        &mut items.iter_mut().find(|(k, _)| *k == key).expect(name).1
    }
    let mut catalog = registry_catalog();
    let data = field(&mut catalog, "data");
    let Value::List(commands) = field(data, "commands") else {
        panic!("commands")
    };
    for (leaf, sibling) in RUST_ONLY_SIBLINGS {
        let at = commands
            .iter()
            .position(|c| compact(c).contains(&format!("\"wallets.{sibling}\"")))
            .expect("sibling");
        let text = compact(&commands[at]).replace(sibling, leaf);
        commands.insert(at + 1, kassiber_pytext::loads(&text).unwrap());
    }
    for (leaf, sibling) in RUST_ONLY_OWN {
        let at = commands
            .iter()
            .position(|c| compact(c).contains(&format!("\"wallets.{sibling}\"")))
            .expect("sibling");
        let own = leaves()
            .into_iter()
            .find(|l| l.dotted() == format!("wallets.{leaf}"))
            .expect("rust-only leaf");
        commands.insert(at + 1, describe_leaf(&own));
    }
    // Rust-only leaves with no Python sibling, pinned in-tree as they
    // describe (docs/reference/desktop.md#sources-live-sync-and-file-snapshots),
    // after `wallets.sync-bitpanda` in grammar order.
    let Value::List(pinned) =
        kassiber_pytext::loads(include_str!("data/rust_only_describe.json")).unwrap()
    else {
        panic!("rust_only_describe.json")
    };
    let at = commands
        .iter()
        .position(|c| compact(c).contains("\"wallets.sync-bitpanda\""))
        .expect("sync-bitpanda");
    for (offset, entry) in pinned.into_iter().enumerate() {
        commands.insert(at + 1 + offset, entry);
    }
    for (after, entry) in RUST_ONLY_ENTRIES {
        let at = commands
            .iter()
            .position(|c| compact(c).contains(&format!("\"kind\":\"{after}\"")))
            .expect("preceding leaf");
        commands.insert(at + 1, kassiber_pytext::loads(entry).unwrap());
    }
    // Every export leaf can leave out its check code
    // (docs/reference/report-design.md#check-codes).
    for command in commands.iter_mut() {
        let proof = matches!(get(command,"kind"),Some(Value::Str(k)) if k.is("reports.export-pdf") || k.is("reports.export-csv") || k.is("reports.export-xlsx") || k.is("reports.export-source-funds-pdf") || k.is("reports.export-austrian-e1kv-pdf") || k.is("reports.export-austrian"));
        let export = matches!(get(command, "kind"), Some(Value::Str(kind)) if kind.is("transactions.export")
            || kind.is("reports.cross-check")
            || kind.as_str().is_some_and(|k| k.starts_with("reports.export-")));
        if export {
            let Value::List(arguments) = field(command, "arguments") else {
                panic!("arguments")
            };
            arguments.push(
                kassiber_pytext::loads(
                    r#"{"name":"no_verify_qr","flags":["--no-verify-qr"],"positional":false,"required":false,"repeatable":false,"choices":null,"secret_input":false,"help":"Do not save the QR check code beside the exported file or folder"}"#,
                )
                .unwrap(),
            );
            if proof {
                let funds = get(command, "kind")
                    == Some(&kassiber_envelope::s("reports.export-source-funds-pdf"));
                let Value::List(arguments) = field(command, "arguments") else {
                    panic!("arguments")
                };
                arguments.push(kassiber_pytext::loads(r#"{"name":"proof","flags":["--proof"],"positional":false,"required":false,"repeatable":false,"choices":null,"secret_input":false,"help":"Add a Kassiber Proof made on this computer: the result can be checked without seeing what it is based on"}"#).unwrap());
                if funds {
                    for option in [
                        r#"{"name":"signed_on","flags":["--signed-on"],"positional":false,"required":false,"repeatable":false,"choices":null,"secret_input":false,"help":"With --proof, also show that all coins were in own wallets before the day the tax rules ask about. YYYY-MM-DD, the day the wallets sign. Without --signature, names the address and the message for each wallet"}"#,
                        r#"{"name":"signatures","flags":["--signature"],"positional":false,"required":false,"repeatable":true,"choices":null,"secret_input":false,"help":"A wallet's signature as WALLET_ID=SIGNATURE, in the format Standard (Electrum); repeat for each wallet"}"#,
                    ] {
                        arguments.push(kassiber_pytext::loads(option).unwrap());
                    }
                }
            }
        }
    }
    for command in commands.iter_mut() {
        if get(command, "kind") == Some(&kassiber_envelope::s("reports.cross-check")) {
            let Value::List(arguments) = field(command, "arguments") else {
                panic!("arguments")
            };
            arguments.push(kassiber_pytext::loads(
                r#"{"name":"include_other_assets","flags":["--include-other-assets"],"positional":false,"required":false,"repeatable":false,"choices":null,"secret_input":false,"help":"Also compare other crypto assets, with swaps and separate fees as their own rows"}"#,
            ).unwrap());
        }
        let flags: &[(&str, &str)] = match get(command, "kind") {
            Some(Value::Str(kind)) if kind.is("imports.list") => &[
                ("history", "List whole file imports and reversals in this book"),
                ("before", "With --history, list imports before this whole import ID"),
            ],
            Some(Value::Str(kind)) if kind.is("loans.mark") => &[
                ("interest_msat", "Interest included in a principal-repaid BTC payment, in whole msat excluding its network fee"),
            ],
            Some(Value::Str(kind)) if kind.is("wallets.identify") => &[
                ("workbook", kassiber_cli::spec::WORKBOOK_HELP),
                ("workbook_offset", kassiber_cli::spec::WORKBOOK_OFFSET_HELP),
            ],
            Some(Value::Str(kind)) if kind.is("transfers.list") => &[
                ("economics", kassiber_cli::spec::ECONOMICS_HELP),
                ("limit", kassiber_cli::spec::ECONOMICS_LIMIT_HELP),
                ("offset", kassiber_cli::spec::ECONOMICS_OFFSET_HELP),
                (
                    "annual_index",
                    kassiber_cli::spec::ECONOMICS_ANNUAL_INDEX_HELP,
                ),
            ],
            _ => continue,
        };
        for (name, help) in flags {
            let Value::List(arguments) = field(command, "arguments") else {
                panic!("arguments")
            };
            arguments.push(kassiber_pytext::loads(&format!(
                r#"{{"name":"{name}","flags":["--{}"],"positional":false,"required":false,"repeatable":false,"choices":null,"secret_input":false,"help":"{help}"}}"#,
                name.replace('_', "-")
            )).unwrap());
        }
    }
    // `--changed-rows` is a Rust-only flag, the last argument of each leaf
    // that takes it (docs/reference/imports.md#re-importing-a-newer-export).
    let flag = kassiber_pytext::loads(&format!(
        r#"{{"name":"changed_rows","flags":["--changed-rows"],"positional":false,"required":false,"repeatable":false,"choices":["skip","import"],"secret_input":false,"help":{}}}"#,
        dumps(&Value::Str(kassiber_cli::spec::CHANGED_ROWS_HELP.into()), &Options::new()).unwrap()
    ))
    .unwrap();
    for command in commands.iter_mut() {
        let Some(Value::Str(kind)) = get(command, "kind").cloned() else {
            continue;
        };
        if !kassiber_cli::spec::CHANGED_ROWS_LEAVES.contains(&kind.as_str().unwrap()) {
            continue;
        }
        let Value::List(arguments) = field(command, "arguments") else {
            panic!("arguments")
        };
        arguments.push(flag.clone());
    }
    // `update --once` follows `--status`, described as it is but with no help
    // (hidden from usage, which recorded sessions pin;
    // docs/reference/privacy-and-security.md#update-checks), and
    // `verify-download`'s inputs are optional, their help naming the default
    // (docs/reference/release-signing.md#user-verification).
    for command in commands.iter_mut() {
        let kind = match get(command, "kind") {
            Some(Value::Str(kind)) => kind.as_str().unwrap().to_owned(),
            _ => continue,
        };
        let Value::List(arguments) = field(command, "arguments") else {
            panic!("arguments")
        };
        if matches!(
            kind.as_str(),
            "reports.export-austrian-e1kv-pdf" | "reports.export-austrian"
        ) {
            // Rust only: current holdings on request.
            arguments.push(kassiber_pytext::loads(r#"{"name":"include_snapshot","flags":["--include-snapshot"],"positional":false,"required":false,"repeatable":false,"choices":null,"secret_input":false,"help":"Add current holdings to the PDF"}"#).unwrap());
        } else if kind == "update" {
            let status = compact(arguments.last().expect("--status"));
            let once = status
                .replace("\"status\"", "\"once\"")
                .replace("\"--status\"", "\"--once\"")
                .replace(
                    "\"Show the persisted update-check permission without contacting GitHub\"",
                    "null",
                );
            arguments.push(kassiber_pytext::loads(&once).unwrap());
        } else if kind == "verify-download" {
            for argument in arguments.iter_mut() {
                let text = compact(argument);
                for (flag, python, rust) in kassiber_cli::spec::VERIFY_DOWNLOAD_DEFAULTS {
                    if text.contains(&format!("\"flags\":[\"{flag}\"]")) {
                        let relaxed = text
                            .replace("\"required\":true", "\"required\":false")
                            .replace(python, rust);
                        *argument = kassiber_pytext::loads(&relaxed).unwrap();
                    }
                }
            }
        }
    }
    // So is `--amount-includes-fee`, after it on the generic imports
    // (docs/reference/imports.md#fees-on-sends).
    let fee_flag = kassiber_pytext::loads(&format!(
        r#"{{"name":"amount_includes_fee","flags":["--amount-includes-fee"],"positional":false,"required":false,"repeatable":false,"choices":["true","false"],"secret_input":false,"help":{}}}"#,
        dumps(&Value::Str(kassiber_cli::spec::AMOUNT_INCLUDES_FEE_HELP.into()), &Options::new()).unwrap()
    ))
    .unwrap();
    for command in commands.iter_mut() {
        let Some(Value::Str(kind)) = get(command, "kind").cloned() else {
            continue;
        };
        if !kassiber_cli::spec::AMOUNT_INCLUDES_FEE_LEAVES.contains(&kind.as_str().unwrap()) {
            continue;
        }
        let Value::List(arguments) = field(command, "arguments") else {
            panic!("arguments")
        };
        arguments.push(fee_flag.clone());
    }
    // `--plan` comes last where any table can be matched
    // (docs/reference/imports.md#matching-the-columns-of-any-table).
    for (leaf, help) in [
        (
            "wallets.import-ledger",
            kassiber_cli::spec::IMPORT_PLAN_HELP,
        ),
        (
            "wallets.analyze-file",
            kassiber_cli::spec::ANALYZE_PLAN_HELP,
        ),
    ] {
        for command in commands.iter_mut() {
            if get(command, "kind") == Some(&Value::Str(leaf.into())) {
                let Value::List(arguments) = field(command, "arguments") else {
                    panic!("arguments")
                };
                arguments.push(
                    kassiber_pytext::loads(&format!(
                        r#"{{"name":"plan","flags":["--plan"],"positional":false,"required":false,"repeatable":false,"choices":null,"secret_input":false,"help":{}}}"#,
                        dumps(&Value::Str(help.into()), &Options::new()).unwrap()
                    ))
                    .unwrap(),
                );
            }
        }
    }
    for command in commands.iter_mut() {
        if get(command, "kind") == Some(&Value::Str("imports.rollback".into())) {
            let Value::List(arguments) = field(command, "arguments") else {
                panic!("arguments")
            };
            let batch = arguments
                .iter_mut()
                .find(|arg| get(arg, "name") == Some(&kassiber_envelope::s("batch")))
                .unwrap();
            *field(batch, "help") = kassiber_envelope::s(
                "Run ID from `imports list` or whole import ID from `imports list --history`",
            );
            arguments.push(kassiber_pytext::loads(r#"{"name":"plan_digest","flags":["--plan-digest"],"positional":false,"required":false,"repeatable":false,"choices":null,"secret_input":false,"help":"Use the plan_digest from the reviewed rollback preview with --confirm"}"#).unwrap());
        }
        if matches!(get(command, "kind"), Some(Value::Str(kind)) if matches!(kind.as_str(), Some("profiles.create" | "profiles.set")))
        {
            let Value::List(arguments) = field(command, "arguments") else {
                panic!("arguments")
            };
            arguments.push(kassiber_pytext::loads(r#"{"name":"disposal_order","flags":["--disposal-order"],"positional":false,"required":false,"repeatable":false,"choices":null,"secret_input":false,"help":"Which holdings to dispose of first when the country allows an election"}"#).unwrap());
        }
        if matches!(get(command, "kind"), Some(Value::Str(kind)) if kind.as_str() == Some("mcp.serve"))
        {
            let Value::List(arguments) = field(command, "arguments") else {
                panic!("arguments")
            };
            arguments.push(
                kassiber_pytext::loads(&format!(
                    r#"{{"name":"desktop","flags":["--desktop"],"positional":false,"required":false,"repeatable":false,"choices":null,"secret_input":false,"help":{}}}"#,
                    dumps(
                        &Value::Str(kassiber_cli::spec::MCP_SERVE_DESKTOP_HELP.into()),
                        &Options::new()
                    )
                    .unwrap()
                ))
                .unwrap(),
            );
        }
    }
    // `transfers pair|update --residual` (last argument) and the
    // `network_fee` classification of `transfers gaps plan|apply`, sorted
    // among Python's (docs/reference/custody-components.md#a-channel-close-to-your-own-wallet).
    let residual = kassiber_pytext::loads(&format!(
        r#"{{"name":"residual","flags":["--residual"],"positional":false,"required":false,"repeatable":false,"choices":["network_fee"],"secret_input":false,"help":{}}}"#,
        dumps(&Value::Str(kassiber_cli::spec::PAIR_RESIDUAL_HELP.into()), &Options::new()).unwrap()
    ))
    .unwrap();
    for command in commands.iter_mut() {
        let Some(Value::Str(kind)) = get(command, "kind").cloned() else {
            continue;
        };
        let kind = kind.as_str().unwrap().to_owned();
        if matches!(kind.as_str(), "transfers.pair" | "transfers.update") {
            let Value::List(arguments) = field(command, "arguments") else {
                panic!("arguments")
            };
            arguments.push(residual.clone());
        }
        if matches!(
            kind.as_str(),
            "transfers.gaps.plan" | "transfers.gaps.apply"
        ) {
            let Value::List(arguments) = field(command, "arguments") else {
                panic!("arguments")
            };
            for argument in arguments.iter_mut() {
                if get(argument, "name") != Some(&Value::Str("classification".into())) {
                    continue;
                }
                let Value::List(choices) = field(argument, "choices") else {
                    panic!("classification choices")
                };
                choices.push(Value::Str("network_fee".into()));
                choices.sort_by_key(compact);
            }
        }
    }
    // Customer payments and refunds are Rust-only transaction kinds, and
    // `--refund-of` a Rust-only flag before `--reason`
    // (docs/reference/tax.md#customer-payments-and-refunds).
    for command in commands.iter_mut() {
        if !compact(command).contains("\"metadata.records.kind.set\"") {
            continue;
        }
        let Value::List(arguments) = field(command, "arguments") else {
            panic!("arguments")
        };
        for argument in arguments.iter_mut() {
            if get(argument, "name") == Some(&Value::Str("kind".into())) {
                let Value::List(choices) = field(argument, "choices") else {
                    panic!("kind choices")
                };
                choices.extend(["customer_payment", "refund"].map(|kind| Value::Str(kind.into())));
                choices.sort_by_key(compact);
            }
        }
        let refund = kassiber_pytext::loads(
            r#"{"name":"refund_of","flags":["--refund-of"],"positional":false,"required":false,"repeatable":false,"choices":null,"secret_input":false,"help":"with --kind refund: the incoming payment it pays back"}"#,
        )
        .unwrap();
        arguments.insert(arguments.len() - 1, refund);
    }
    // The Rust-only backend kinds are extra, sorted `--kind` choices.
    for command in commands.iter_mut() {
        let Some(Value::List(arguments)) = get(command, "arguments").cloned() else {
            continue;
        };
        if !compact(command).contains("\"backends.create\"")
            && !compact(command).contains("\"backends.update\"")
        {
            continue;
        }
        let mut arguments = arguments;
        for argument in arguments.iter_mut() {
            if get(argument, "name") != Some(&Value::Str("kind".into())) {
                continue;
            }
            let Value::List(choices) = field(argument, "choices") else {
                panic!("kind choices")
            };
            for kind in kassiber_cli::spec::RUST_ONLY_BACKEND_KINDS {
                choices.push(Value::Str((*kind).into()));
            }
            choices.sort_by_key(compact);
        }
        *field(command, "arguments") = Value::List(arguments);
    }
    // `--parallel-wallets` is a Rust-only flag, the last argument of
    // `backends create` and `backends update`, and a `--clear` choice of the
    // latter (docs/reference/backends.md#parallel-wallet-syncs).
    let parallel = kassiber_pytext::loads(&format!(
        r#"{{"name":"parallel_wallets","flags":["--parallel-wallets"],"positional":false,"required":false,"repeatable":false,"choices":null,"secret_input":false,"help":{}}}"#,
        dumps(&Value::Str(kassiber_cli::spec::PARALLEL_WALLETS_HELP.into()), &Options::new()).unwrap()
    ))
    .unwrap();
    for command in commands.iter_mut() {
        let Some(Value::Str(kind)) = get(command, "kind").cloned() else {
            continue;
        };
        if !["backends.create", "backends.update"].contains(&kind.as_str().unwrap()) {
            continue;
        }
        let Value::List(arguments) = field(command, "arguments") else {
            panic!("arguments")
        };
        for argument in arguments.iter_mut() {
            if get(argument, "name") != Some(&Value::Str("clear".into())) {
                continue;
            }
            let Value::List(choices) = field(argument, "choices") else {
                panic!("clear choices")
            };
            choices.push(Value::Str("parallel-wallets".into()));
            choices.sort_by_key(compact);
        }
        arguments.push(parallel.clone());
    }
    // `--assumed-btc-price` is a Rust-only flag, the last argument of
    // `reports exit-tax` (docs/reference/tax.md#exit-tax-what-if-price).
    let assumed = kassiber_pytext::loads(&format!(
        r#"{{"name":"assumed_btc_price","flags":["--assumed-btc-price"],"positional":false,"required":false,"repeatable":false,"choices":null,"secret_input":false,"help":{}}}"#,
        dumps(&Value::Str(kassiber_cli::spec::ASSUMED_BTC_PRICE_HELP.into()), &Options::new()).unwrap()
    ))
    .unwrap();
    for command in commands.iter_mut() {
        if get(command, "kind") != Some(&Value::Str("reports.exit-tax".into())) {
            continue;
        }
        let Value::List(arguments) = field(command, "arguments") else {
            panic!("arguments")
        };
        arguments.push(assumed.clone());
    }
    // The CLI can now use the same local transaction aggregates as chat.
    for command in commands.iter_mut() {
        if get(command, "kind") == Some(&Value::Str("journals.quarantine.groups".into())) {
            let Value::List(arguments) = field(command, "arguments") else {
                panic!("arguments")
            };
            arguments.push(kassiber_pytext::loads(r#"{"name":"counts_only","flags":["--counts-only"],"positional":false,"required":false,"repeatable":false,"choices":null,"secret_input":false,"help":"Show freshness and counts by known reason without amounts or individual records"}"#).unwrap());
        }
        if get(command, "kind") == Some(&Value::Str("transactions.list".into())) {
            let Value::List(arguments) = field(command, "arguments") else {
                panic!("arguments")
            };
            let Value::List(added) = kassiber_pytext::loads(r#"[
                {"name":"view","flags":["--view"],"positional":false,"required":false,"repeatable":false,"choices":["count","summary"],"secret_input":false,"help":"Count or total all matching observations without returning records"},
                {"name":"group_by","flags":["--group-by"],"positional":false,"required":false,"repeatable":false,"choices":["wallet","year","month"],"secret_input":false,"help":"Split a summary by wallet or UTC period"},
                {"name":"kind","flags":["--kind"],"positional":false,"required":false,"repeatable":false,"choices":null,"secret_input":false,"help":"Exact observed kind, such as withdrawal or deposit"},
                {"name":"description","flags":["--description"],"positional":false,"required":false,"repeatable":false,"choices":null,"secret_input":false,"help":"Match all literal words in the stored description only"}
            ]"#).unwrap() else { unreachable!() };
            arguments.extend(added);
        }
    }
    // The Rust-only graded report option follows the archived arguments.
    let grades = kassiber_pytext::loads(&format!(
        r#"{{"name":"evidence_grades","flags":["--evidence-grades"],"positional":false,"required":false,"repeatable":false,"choices":null,"secret_input":false,"help":{}}}"#,
        dumps(&Value::Str(kassiber_cli::spec::EVIDENCE_GRADES_HELP.into()), &Options::new()).unwrap()
    ))
    .unwrap();
    for command in commands.iter_mut() {
        if get(command, "kind") == Some(&Value::Str("reports.source-funds".into())) {
            let Value::List(arguments) = field(command, "arguments") else {
                panic!("arguments")
            };
            let omit = arguments
                .iter_mut()
                .find(|arg| get(arg, "name") == Some(&Value::Str("omit_section".into())))
                .unwrap();
            let Value::List(choices) = field(omit, "choices") else {
                panic!("omission choices")
            };
            choices.push(Value::Str("identifying_details".into()));
            choices.push(Value::Str("intermediate_details".into()));
            arguments.push(grades.clone());
            arguments.push(kassiber_pytext::loads(r#"{"name":"recipe_file","flags":["--recipe-file"],"positional":false,"required":false,"repeatable":false,"choices":null,"secret_input":false,"help":"Reviewed JSON recipe for --save-case"}"#).unwrap());
            arguments.push(kassiber_pytext::loads(r#"{"name":"expected_review_fingerprint","flags":["--expected-review-fingerprint"],"positional":false,"required":false,"repeatable":false,"choices":null,"secret_input":false,"help":"Require the exact review-context fingerprint when saving a recipe"}"#).unwrap());
        }
        if get(command, "kind") == Some(&Value::Str("source-funds.review-context".into())) {
            let Value::List(arguments) = field(command, "arguments") else {
                panic!("arguments")
            };
            arguments.push(kassiber_pytext::loads(r#"{"name":"attachment_id","flags":["--inspect-attachment"],"positional":false,"required":false,"repeatable":false,"choices":null,"secret_input":false,"help":"Locally inspect a managed evidence file for this target"}"#).unwrap());
        }
    }
    // Rust-only leaves without a Python sibling are described by their own
    // reviewed entry (`data/rust_only_describe.jsonl`), placed after the last
    // Python leaf of their command group, where the grammar appends them.
    for line in include_str!("data/rust_only_describe.jsonl").lines() {
        // Their registry flag texts are written as Python's and replaced as
        // the Python catalog's are.
        let line = line
            .replace(
                "Tax country for the book (CLI profile; currently supported: generic, at)",
                kassiber_cli::spec::tax_countries_help(),
            )
            .replace(
                "Country-policy-controlled cost-basis pool scope (currently: global).",
                kassiber_cli::spec::pool_scopes_help(),
            );
        let entry = kassiber_pytext::loads(&line).unwrap();
        let Some(Value::List(path)) = get(&entry, "path").cloned() else {
            panic!("rust-only path")
        };
        let at = commands
            .iter()
            .rposition(
                |c| matches!(get(c, "path"), Some(Value::List(p)) if p.first() == path.first()),
            )
            .expect("command group");
        commands.insert(at + 1, entry);
    }
    // Commands new in Rust describe themselves, in the Rust tree's order.
    let mut python_entries = std::mem::take(commands).into_iter();
    let mut added_new = 0;
    for leaf in leaves() {
        if kassiber_cli::spec::rust_only_new(&leaf.dotted()) {
            commands.push(describe_leaf(&leaf));
            added_new += 1;
        } else {
            commands.push(python_entries.next().expect("python entry"));
        }
    }
    commands.extend(python_entries);
    let added = kassiber_cli::spec::RUST_ONLY_LEAVES.len() + added_new;
    let Value::Int(count) = field(data, "count") else {
        panic!("count")
    };
    *count += kassiber_pyjson::BigInt::from(added);
    catalog
}

fn registry_catalog() -> Value {
    let kind_choices = "\"choices\": [\n              \"local\",\n              \"remote\",\n              \"tee\"\n            ],";
    let text = include_str!("../../../tests/fixtures/rust_port/commands_describe.json");
    assert_eq!(
        text.matches(kind_choices).count(),
        2,
        "the provider kind choices"
    );
    // The book environment gained `testnet4` (docs/reference/book-networks.md#testnet3-and-testnet4);
    // chain-analysis `--network` choices stay as Python listed them.
    let environment_choices = "\"name\": \"environment\",\n            \"flags\": [\n              \"--environment\"\n            ],\n            \"positional\": false,\n            \"required\": true,\n            \"repeatable\": false,\n            \"choices\": [\n              \"main\",\n              \"test\",\n              \"signet\",";
    assert_eq!(
        text.matches(environment_choices).count(),
        4,
        "the book environment choices"
    );
    // The Lightning result reads the synced book over whole days instead of
    // asking the node for a window (docs/reference/lightning-opsec.md#the-lightning-result).
    let window = |flag: &str, help: &str| {
        let name = flag.trim_start_matches('-').replace('-', "_");
        format!("\"name\": \"{name}\",\n            \"flags\": [\n              \"{flag}\"\n            ],\n            \"positional\": false,\n            \"required\": false,\n            \"repeatable\": false,\n            \"choices\": null,\n            \"secret_input\": false,\n            \"help\": \"{help}\"")
    };
    let days = window(
        "--window-days",
        "Routing window in days (1-365, default 30).",
    );
    assert_eq!(text.matches(&days).count(), 2, "the Lightning window");
    let range = [
        window(
            "--start",
            "First UTC day to include, YYYY-MM-DD (default: the node's first record)",
        ),
        window(
            "--end",
            "Last UTC day to include, YYYY-MM-DD (default: the last sync)",
        ),
    ]
    .join("}, {");
    let text = text
        // `rates sync` comes before `rates rebuild`, which has the same text.
        .replacen(
            "Rate source (coinbase-exchange, mempool, kraken-csv, coingecko)",
            kassiber_cli::spec::RATES_SYNC_SOURCE_HELP,
            1,
        )
        .replace(&days, &range)
        // The handoff follows the active book's tax year in every country.
        .replace("to XLSX for EA / Jahresabschluss work.", "to XLSX for year-end bookkeeping.")
        .replace("Mark a transaction as a loan non-event", "Mark loan collateral, principal or interest")
        .replace("\"principal-repaid\"", "\"principal-repaid\", \"interest-paid\"")
        .replace("outbound BTC principal repayment", "outbound BTC repayment, optionally including interest; 'interest-paid' = interest only")
        .replace("Maximum tool-loop iterations per turn (default: 16 for review, 8 otherwise).", kassiber_cli::spec::TOOL_LOOP_HELP)
        .replace(
            "Tax country for the book (CLI profile; currently supported: generic, at)",
            kassiber_cli::spec::tax_countries_help(),
        )
        .replace(
            "Country-policy-controlled cost-basis pool scope (currently: global).",
            kassiber_cli::spec::pool_scopes_help(),
        )
        .replace(
            kind_choices,
            "\"choices\": [\"local\", \"remote\", \"tee\", \"cli_proxy\"],",
        )
        .replace(
            environment_choices,
            &environment_choices.replace("\"test\",", "\"test\", \"testnet4\","),
        )
        .replace(
            "local = on-machine, remote = data leaves the device, tee = encrypted attestation provider. Default: local for a loopback URL, else remote (tee is never inferred; remote still needs --acknowledge)",
            kassiber_cli::spec::AI_PROVIDER_KIND_HELP,
        )
        .replace(
            "Change the privacy kind. Unchanged by default, except that a local provider given a non-loopback --base-url becomes remote; leaving local always needs --acknowledge again",
            kassiber_cli::spec::AI_PROVIDER_KIND_CHANGE_HELP,
        );
    kassiber_pytext::loads(&text).unwrap()
}

fn compact(value: &Value) -> String {
    dumps(value, &Options::new().compact()).unwrap()
}

#[test]
fn every_prefix_selects_the_python_entries_in_order() {
    let catalog = python_catalog();
    let data = get(&catalog, "data").unwrap();
    let Some(Value::List(python)) = get(data, "commands") else {
        panic!("no commands")
    };
    for leaf in leaves() {
        for length in 1..=leaf.path.len() {
            let query: Vec<String> = leaf.path[..length].iter().map(|p| (*p).into()).collect();
            let expected: Vec<Value> = python
                .iter()
                .filter(|entry| {
                    let Some(Value::List(path)) = get(entry, "path") else {
                        panic!("no path")
                    };
                    path.len() >= query.len()
                        && path
                            .iter()
                            .zip(&query)
                            .all(|(a, b)| *a == kassiber_envelope::s(b.as_str()))
                })
                .cloned()
                .collect();
            let actual = describe(&query).unwrap();
            assert_eq!(
                get(&actual, "commands"),
                Some(&Value::List(expected)),
                "{query:?}"
            );
        }
    }
}
