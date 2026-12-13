//! The Rust parser against Python's argparse answers
//! (`tests/data/argparse_cases.txt`, from `scripts/gen_cli_fixtures.py`).

use kassiber_cli::argparse::{parse_args, Context, Stop};
use kassiber_cli::help::{format_help, format_usage};
use kassiber_envelope::{command_path, derive_kind, get};
use kassiber_pyjson::{dumps, Key, Options, PyStr, Value};
use kassiber_pytext::loads;

const VERSION: &str = "Kassiber 0.22.78";

fn text(value: &Value) -> String {
    match value {
        Value::Str(s) => s.as_str().expect("plain text").to_owned(),
        other => panic!("expected text, got {other:?}"),
    }
}

fn number(value: &Value) -> usize {
    match value {
        Value::Int(n) => n.to_string().parse().unwrap(),
        other => panic!("expected a number, got {other:?}"),
    }
}

/// The two flags whose help the Rust tax-country registry writes
/// (`docs/reference/rust-shell.md#tax-countries`): Python's sentences and the
/// Rust ones become one placeholder, whitespace collapsed, so the rest of
/// the help still has to match.
const PYTHON_REGISTRY_HELP: [&str; 2] = [
    "Tax country for the book (CLI profile; currently supported: generic, at)",
    "Country-policy-controlled cost-basis pool scope (currently: global).",
];

fn registry_help(got: String, expected: String) -> (String, String) {
    let collapse = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let collapsed = collapse(&expected);
    if !PYTHON_REGISTRY_HELP
        .iter()
        .any(|sentence| collapsed.contains(sentence))
    {
        return (got, expected);
    }
    let rust = [
        kassiber_cli::spec::tax_countries_help(),
        kassiber_cli::spec::pool_scopes_help(),
    ];
    let mut got = collapse(&got);
    let mut expected = collapsed;
    for (python, rust) in PYTHON_REGISTRY_HELP.iter().zip(rust) {
        expected = expected.replace(python, "<registry help>");
        got = got.replace(&collapse(rust), "<registry help>");
    }
    (got, expected)
}

/// Python's `ai providers create|update --kind` help, which the Rust tree
/// replaces to name the Rust-only `cli_proxy` kind
/// (`docs/reference/rust-shell.md#cli-proxy-providers`).
const PYTHON_KIND_HELP: [&str; 2] = [
    "local = on-machine, remote = data leaves the device, tee = encrypted attestation provider. Default: local for a loopback URL, else remote (tee is never inferred; remote still needs --acknowledge)",
    "Change the privacy kind. Unchanged by default, except that a local provider given a non-loopback --base-url becomes remote; leaving local always needs --acknowledge again",
];

/// Python's answer with `cli_proxy` added to the provider kinds: the
/// choices in usage and errors, and the `--kind` help. The longer text
/// rewraps, so whitespace is collapsed on both sides; everything else
/// must still match.
fn cli_proxy_kind(got: String, expected: String) -> (String, String) {
    if !expected.contains("{local,remote,tee}") && !expected.contains("'local', 'remote', 'tee')") {
        return (got, expected);
    }
    let collapse = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut expected = collapse(&expected)
        .replace("{local,remote,tee}", "{local,remote,tee,cli_proxy}")
        .replace(
            "'local', 'remote', 'tee')",
            "'local', 'remote', 'tee', 'cli_proxy')",
        );
    let rust = [
        kassiber_cli::spec::AI_PROVIDER_KIND_HELP,
        kassiber_cli::spec::AI_PROVIDER_KIND_CHANGE_HELP,
    ];
    for (python, rust) in PYTHON_KIND_HELP.iter().zip(rust) {
        expected = expected.replace(python, rust);
    }
    (collapse(&got), expected)
}

/// The Rust-only leaves and backend kinds (`spec::RUST_ONLY_LEAVES`,
/// `spec::RUST_ONLY_BACKEND_KINDS`) are extra choices: dropped from the Rust
/// text, whitespace collapsed, the rest of the usage, help or error must
/// still match Python's.
fn rust_only(got: String, expected: String) -> (String, String) {
    let (got, expected) = rust_only_flag(got, expected);
    let names: Vec<&str> = kassiber_cli::spec::RUST_ONLY_LEAVES
        .iter()
        .flat_map(|leaf| leaf.split('.').skip(1))
        .chain(kassiber_cli::spec::RUST_ONLY_BACKEND_KINDS.iter().copied())
        .chain(["identifying_details"]) // reports source-funds --omit-section
        // New commands: their own name under their parent (`bank-lines` for
        // the `source-funds.bank-lines.` group).
        .chain(
            kassiber_cli::spec::RUST_ONLY_NEW_COMMANDS
                .iter()
                .map(|c| c.trim_end_matches('.').rsplit('.').next().unwrap()),
        )
        .collect();
    if !names
        .iter()
        .any(|name| got.contains(name) && !expected.contains(name))
    {
        return (got, expected);
    }
    let collapse = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut got = got;
    // A Rust-only name that is also one of Python's own choices here (`coverage`
    // under `source-funds`) stays.
    for name in names.into_iter().filter(|name| !expected.contains(name)) {
        got = got
            .replace(&format!(",{name},"), ",")
            .replace(&format!(",{name}}}"), "}")
            .replace(&format!(", '{name}'"), "");
    }
    (collapse(&got), collapse(&expected))
}

/// Rust-only flags (`--changed-rows`, `--amount-includes-fee`, `mcp serve
/// --desktop`, `backends create|update --parallel-wallets`, `reports exit-tax
/// --assumed-btc-price`): their usage and
/// help, and the `parallel-wallets` `--clear` choice, are dropped from the Rust
/// text, whitespace collapsed, and the rest must still match Python's.
fn rust_only_flag(got: String, expected: String) -> (String, String) {
    let collapse = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut changed = false;
    let mut out = got;
    if out.contains("--changed-rows") && !expected.contains("--changed-rows") {
        let help = collapse(kassiber_cli::spec::CHANGED_ROWS_HELP);
        out = collapse(&out)
            .replace(&format!(" --changed-rows {{skip,import}} {help}"), "")
            .replace(" [--changed-rows {skip,import}]", "");
        changed = true;
    }
    if out.contains("--amount-includes-fee") && !expected.contains("--amount-includes-fee") {
        let help = collapse(kassiber_cli::spec::AMOUNT_INCLUDES_FEE_HELP);
        out = collapse(&out)
            .replace(&format!(" --amount-includes-fee {{true,false}} {help}"), "")
            .replace(" [--amount-includes-fee {true,false}]", "");
        changed = true;
    }
    if out.contains("--parallel-wallets") && !expected.contains("--parallel-wallets") {
        let help = collapse(kassiber_cli::spec::PARALLEL_WALLETS_HELP);
        out = collapse(&out)
            .replace(&format!(" --parallel-wallets N {help}"), "")
            .replace(" [--parallel-wallets N]", "")
            .replace(",parallel-wallets,", ",");
        changed = true;
    }
    // `reports exit-tax --assumed-btc-price` (docs/reference/tax.md#exit-tax-what-if-price).
    if out.contains("--assumed-btc-price") && !expected.contains("--assumed-btc-price") {
        let help = collapse(kassiber_cli::spec::ASSUMED_BTC_PRICE_HELP);
        out = collapse(&out)
            .replace(
                &format!(" --assumed-btc-price ASSUMED_BTC_PRICE {help}"),
                "",
            )
            .replace(" [--assumed-btc-price ASSUMED_BTC_PRICE]", "");
        changed = true;
    }
    if out.contains("--evidence-grades") && !expected.contains("--evidence-grades") {
        let help = collapse(kassiber_cli::spec::EVIDENCE_GRADES_HELP);
        out = collapse(&out)
            .replace(&format!(" --evidence-grades {help}"), "")
            .replace(" [--evidence-grades]", "");
        changed = true;
    }
    if out.contains("--desktop") && !expected.contains("--desktop") {
        let help = collapse(kassiber_cli::spec::MCP_SERVE_DESKTOP_HELP);
        out = collapse(&out)
            .replace(&format!(" --desktop {help}"), "")
            .replace(" [--desktop]", "");
        changed = true;
    }
    // `transfers pair|update --residual` and the `network_fee` residual
    // classification of `transfers gaps plan|apply`
    // (docs/reference/custody-components.md#a-channel-close-to-your-own-wallet).
    if out.contains("--residual") && !expected.contains("--residual") {
        let help = collapse(kassiber_cli::spec::PAIR_RESIDUAL_HELP);
        out = collapse(&out)
            .replace(&format!(" --residual {{network_fee}} {help}"), "")
            .replace(" [--residual {network_fee}]", "");
        changed = true;
    }
    if out.contains(",network_fee,") && !expected.contains("network_fee") {
        out = collapse(&out).replace(",network_fee,", ",");
        changed = true;
    }
    // `verify-download`'s optional inputs, with the defaults in their help
    // (docs/reference/release-signing.md#user-verification).
    if out.contains("[--manifest MANIFEST]") && !expected.contains("[--manifest MANIFEST]") {
        out = collapse(&out);
        for (flag, python, rust) in kassiber_cli::spec::VERIFY_DOWNLOAD_DEFAULTS {
            let metavar = flag
                .trim_start_matches('-')
                .replace('-', "_")
                .to_uppercase();
            out = out
                .replace(&format!("[{flag} {metavar}]"), &format!("{flag} {metavar}"))
                .replace(&collapse(rust), &collapse(python));
        }
        changed = true;
    }
    if changed {
        (out, collapse(&expected))
    } else {
        (out, expected)
    }
}

/// `verify-download`'s four inputs are optional in Rust
/// (`spec::VERIFY_DOWNLOAD_DEFAULTS`): Python's "required" refusal for parser
/// 9 without them. `Some(None)`: Rust parses the line; `Some(Some(message))`:
/// Rust refuses it with that message; `None`: not such a refusal.
fn optional_verify_inputs(error: &Value) -> Option<Option<String>> {
    const PREFIX: &str = "the following arguments are required: ";
    if number(get(error, "parser")?) != 9 {
        return None;
    }
    let names = text(get(error, "message")?)
        .strip_prefix(PREFIX)?
        .to_owned();
    let flags: Vec<&str> = kassiber_cli::spec::VERIFY_DOWNLOAD_DEFAULTS
        .iter()
        .map(|(flag, _, _)| *flag)
        .collect();
    let rest: Vec<&str> = names.split(", ").filter(|n| !flags.contains(n)).collect();
    Some((!rest.is_empty()).then(|| format!("{PREFIX}{}", rest.join(", "))))
}

/// `--cost-basis-pool-scope` has no parser default in Rust (the country
/// decides it); Python's is `global`.
fn registry_default(argv: &[String], got: &str, expected: String) -> String {
    // Longer wallet histories need more assembly passes and a deeper
    // report. Only change the archived defaults, never explicit limits.
    if !argv.iter().any(|a| a.starts_with("--max")) {
        if argv.windows(2).any(|w| w == ["reports", "source-funds"]) {
            return expected.replace(r#""max_depth":8,"#, r#""max_depth":32,"#);
        }
        if argv.windows(2).any(|w| w == ["source-funds", "assemble"]) {
            return expected.replace(r#""max_passes":8,"#, r#""max_passes":16,"#);
        }
    }
    let creates = argv
        .windows(2)
        .any(|w| w[0] == "profiles" && w[1] == "create");
    let explicit = argv.iter().any(|arg| arg.starts_with("--cost"));
    if creates && !explicit && got.contains("\"cost_basis_pool_scope\":null") {
        expected.replace(
            "\"cost_basis_pool_scope\":\"global\"",
            "\"cost_basis_pool_scope\":null",
        )
    } else {
        expected
    }
}

#[test]
fn matches_python_argparse() {
    let mut counts = std::collections::BTreeMap::new();
    let mut failures = Vec::new();
    let write = std::env::var("KASSIBER_GOLDEN_WRITE").as_deref() == Ok("1");
    assert!(
        !(write && std::env::var_os("CI").is_some()),
        "golden writes refused under CI"
    );
    let mut lines = Vec::new();
    for (number_, line) in include_str!("data/argparse_cases.txt").lines().enumerate() {
        let failures_before = failures.len();
        let mut replacement: Option<(String, String)> = None;
        let case = loads(line).unwrap();
        let op = text(get(&case, "op").unwrap());
        *counts.entry(op.clone()).or_insert(0usize) += 1;
        let at = format!("line {}", number_ + 1);
        match op.as_str() {
            "usage" => {
                let raw = format_usage(
                    number(get(&case, "parser").unwrap()),
                    number(get(&case, "width").unwrap()),
                );
                let expected_text = text(get(&case, "text").unwrap());
                let (got, expected) = cli_proxy_kind(raw.clone(), expected_text.clone());
                let (got, expected) = rust_only(got, expected);
                if got != expected {
                    if write {
                        replacement = Some((expected_text, raw));
                    }
                    failures.push(format!("{at}: usage\n got: {got:?}\nwant: {expected:?}"));
                }
            }
            "help" => {
                let raw = format_help(
                    number(get(&case, "parser").unwrap()),
                    number(get(&case, "width").unwrap()),
                );
                let expected_text = text(get(&case, "text").unwrap());
                let (got, expected) = registry_help(raw.clone(), expected_text.clone());
                let (got, expected) = cli_proxy_kind(got, expected);
                let (got, expected) = rust_only(got, expected);
                if got != expected {
                    if write {
                        replacement = Some((expected_text, raw));
                    }
                    failures.push(format!("{at}: help\n got: {got:?}\nwant: {expected:?}"));
                }
            }
            "kind" => {
                let Some(Value::Dict(dests)) = get(&case, "dests") else {
                    panic!("{at}: dests");
                };
                let dests: Vec<(String, String)> = dests
                    .iter()
                    .map(|(k, v)| match k {
                        Key::Str(k) => (k.as_str().unwrap().to_owned(), text(v)),
                        other => panic!("{other:?}"),
                    })
                    .collect();
                let attr = |name: &str| {
                    dests
                        .iter()
                        .find(|(k, _)| k == name)
                        .map(|(_, v)| v.as_str())
                };
                assert_eq!(
                    derive_kind(attr, None),
                    text(get(&case, "kind").unwrap()),
                    "{at}"
                );
                assert_eq!(
                    command_path(attr),
                    text(get(&case, "command_path").unwrap()),
                    "{at}"
                );
            }
            "parse" => {
                let Some(Value::List(argv)) = get(&case, "argv") else {
                    panic!("{at}: argv");
                };
                let argv: Vec<String> = argv.iter().map(text).collect();
                let width = get(&case, "width").map_or(78, number);
                let out = get(&case, "out").unwrap();
                let got = parse_args(
                    &argv,
                    Context {
                        width,
                        version: VERSION,
                    },
                );
                let relaxed = get(out, "error").and_then(optional_verify_inputs);
                let matched = if let Some(rest) = relaxed {
                    match (&got, rest) {
                        (Ok(namespace), None) => {
                            namespace.get("command").map(text).as_deref() == Some("verify-download")
                        }
                        (Err(Stop::Error { parser: 9, message }), Some(expected)) => {
                            *message == expected
                        }
                        // With nothing left to require, the leftovers after `--`
                        // are what the main parser refuses, as Python would.
                        (Err(Stop::Error { parser: 0, message }), None) => {
                            message.starts_with("unrecognized arguments: ")
                        }
                        _ => false,
                    }
                } else {
                    match (&got, get(out, "ok"), get(out, "error"), get(out, "exit")) {
                        (Ok(namespace), Some(ok), _, _) => {
                            let dict = Value::Dict(
                                namespace
                                    .items()
                                    .iter()
                                    .map(|(k, v)| (Key::Str(PyStr::from(k.as_str())), v.clone()))
                                    .collect(),
                            );
                            let got =
                                dumps(&dict, &Options::new().compact().sort_keys(true)).unwrap();
                            // The Rust-only `--changed-rows`, `--parallel-wallets`,
                            // `--amount-includes-fee` and `--assumed-btc-price`
                            // default to null, and `mcp serve --desktop` to false.
                            let mut got = got;
                            for dest in [
                                "changed_rows",
                                "parallel_wallets",
                                "amount_includes_fee",
                                "assumed_btc_price",
                            ] {
                                if !text(ok).contains(dest) {
                                    got = got.replace(&format!("\"{dest}\":null,"), "");
                                }
                            }
                            let got = got.replace(r#""evidence_grades":false,"#, "");
                            let got = if text(ok).contains("\"desktop\"") {
                                got
                            } else {
                                got.replace("\"desktop\":false,", "")
                            };
                            // `transfers pair|update --residual` defaults to null.
                            let got = if text(ok).contains("\"residual\"") {
                                got
                            } else {
                                got.replace(",\"residual\":null", "")
                                    .replace("\"residual\":null,", "")
                            };
                            // `update --once` defaults to false.
                            let got = if text(ok).contains("\"once\"") {
                                got
                            } else {
                                got.replace("\"once\":false,", "")
                            };
                            if write && got != registry_default(&argv, &got, text(ok)) {
                                replacement = Some((text(ok), got.clone()));
                            }
                            got == registry_default(&argv, &got, text(ok))
                        }
                        (Err(Stop::Error { parser, message }), _, Some(error), _) => {
                            let expected_text = text(get(error, "message").unwrap());
                            let (got, expected) =
                                cli_proxy_kind(message.clone(), expected_text.clone());
                            let (got, expected) = rust_only(got, expected);
                            let same_parser = *parser == number(get(error, "parser").unwrap());
                            // A reviewed choice change rewrites the message only.
                            if write && same_parser && got != expected {
                                replacement = Some((expected_text, message.clone()));
                            }
                            same_parser && got == expected
                        }
                        (Err(Stop::Exit { stdout }), _, _, Some(exit)) => {
                            let (stdout, expected) = cli_proxy_kind(stdout.clone(), text(exit));
                            let (stdout, expected) = rust_only(stdout, expected);
                            stdout == expected
                        }
                        _ => false,
                    }
                };
                if !matched {
                    failures.push(format!("{at}: {argv:?}\n got: {got:?}\nwant: {out:?}"));
                }
            }
            other => panic!("unknown op {other}"),
        }
        if write {
            if let Some((old, new)) = replacement {
                let encode = |v: &str| {
                    dumps(&Value::Str(PyStr::from(v)), &Options::new().compact()).unwrap()
                };
                let old = encode(&old);
                assert_eq!(line.matches(&old).count(), 1);
                lines.push(line.replacen(&old, &encode(&new), 1));
            } else {
                assert_eq!(
                    failures_before,
                    failures.len(),
                    "unsupported golden difference at {at}"
                );
                lines.push(line.to_owned());
            }
        }
    }
    if write {
        std::fs::write(
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/argparse_cases.txt"),
            lines.join("\n") + "\n",
        )
        .unwrap();
    }
    if !write && !failures.is_empty() {
        let shown: Vec<&String> = failures.iter().take(8).collect();
        panic!(
            "{} mismatches; first:\n{}",
            failures.len(),
            shown
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join("\n\n")
        );
    }
    for (op, minimum) in [
        ("usage", 1000),
        ("help", 370),
        ("kind", 300),
        ("parse", 5000),
    ] {
        assert!(
            counts.get(op).copied().unwrap_or(0) >= minimum,
            "too few {op}"
        );
    }
}
