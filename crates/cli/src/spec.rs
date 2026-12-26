//! The shapes of the generated argparse tree (`spec_data.rs`).
//!
//! Each type mirrors the argparse object it was generated from, field for
//! field, so the engine in `argparse.rs` can follow CPython's algorithm.

/// A Python literal: an action's `default` or `const`, or a parser default.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lit {
    /// `argparse.SUPPRESS`: the destination is never set.
    Suppress,
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(&'static str),
    List(&'static [Lit]),
}

/// The argparse action class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
    Store,
    StoreConst,
    StoreTrue,
    StoreFalse,
    Append,
    BooleanOptional,
    Help,
    Version,
    SubParsers,
}

/// `nargs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nargs {
    /// `None`: exactly one value.
    Single,
    /// `0`: a flag.
    Zero,
    /// `'?'`
    Optional,
    /// `'*'`
    ZeroOrMore,
    /// `'+'`
    OneOrMore,
    /// `argparse.PARSER`: a subcommand and everything after it.
    Parser,
}

/// The `type=` callable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueType {
    /// No type: the string itself.
    Str,
    Int,
    Float,
}

/// An action's `help`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Help {
    Suppressed,
    Missing,
    Text(&'static str),
    /// `--tax-country`: Python's text with the registry's countries, so a
    /// country only the Rust backend supports is listed (preview ones
    /// marked).
    TaxCountries,
    /// `--cost-basis-pool-scope`: each country's scopes and default.
    PoolScopes,
    /// `ai providers create --kind`: Python's text with the Rust-only
    /// `cli_proxy` kind.
    AiProviderKind,
    /// `ai providers update --kind`: likewise.
    AiProviderKindChange,
}

impl Help {
    pub fn text(self) -> Option<&'static str> {
        match self {
            Help::Text(text) => Some(text),
            Help::TaxCountries => Some(tax_countries_help()),
            Help::PoolScopes => Some(pool_scopes_help()),
            Help::AiProviderKind => Some(AI_PROVIDER_KIND_HELP),
            Help::AiProviderKindChange => Some(AI_PROVIDER_KIND_CHANGE_HELP),
            _ => None,
        }
    }
}

pub const TOOL_LOOP_HELP: &str = "Maximum tool-loop iterations per turn (1–100, default: 24, or 48 with attachments or selected review or source-of-funds tools).";

/// `ai providers create --kind` (docs/reference/rust-shell.md#cli-proxy-providers):
/// the privacy kinds, and a CLI proxy, which only the Rust backend serves.
pub const AI_PROVIDER_KIND_HELP: &str = "local = on-machine, remote = data leaves the device, tee = encrypted attestation provider, cli_proxy = a CLIProxyAPI server serving your signed-in subscriptions (Rust only; needs --acknowledge, no API format or store choice). Default: local for a loopback URL, else remote (tee and cli_proxy are never inferred; remote still needs --acknowledge)";

/// `ai providers update --kind`.
pub const AI_PROVIDER_KIND_CHANGE_HELP: &str = "Change the privacy kind, or make the provider a cli_proxy (Rust only). Unchanged by default, except that a local provider given a non-loopback --base-url becomes remote; leaving local always needs --acknowledge again";

/// Leaves only the Rust backend serves; Python's grammar lacks them
/// (added by hand).
pub const RUST_ONLY_LEAVES: &[&str] = &[
    "wallets.sync-bitpanda",
    "wallets.import-bisq",
    "wallets.import-relai",
    "wallets.import-traderepublic",
    "wallets.import-coinosv3",
    "wallets.import-binance-history",
    "wallets.sync-bitvavo",
    "wallets.import-bitpanda",
    "wallets.import-bitvavo",
    "wallets.sync-bitstamp",
    "wallets.import-bitstamp",
    "wallets.sync-bitfinex",
    "wallets.import-bitfinex",
    "wallets.sync-bitcoinde",
    "wallets.import-bitcoinde",
    "wallets.sync-coinos",
    "wallets.merchant-evidence",
    "wallets.inbox-preview",
    "wallets.inbox-plan",
    "wallets.inbox-apply",
    "wallets.coverage",
    "wallets.attest-coverage",
    "journals.verify",
    "journals.quarantine.explain",
    "backends.trust-certificate",
    "projects.demo",
    "profiles.settings",
    "profiles.configure",
    "diagnostics.replay-bundle.export",
    "diagnostics.replay-bundle.verify",
];
/// Commands new in the Rust backend with no Python counterpart at all
/// (docs/reference/rust-shell.md#rust-only-commands): dotted leaves, or a
/// group prefix ending in `.`. Their own descriptions extend Python's catalog.
pub const RUST_ONLY_NEW_COMMANDS: &[&str] = &[
    "ext.",
    "node.",
    "documents.import-statement",
    "documents.statement-imports",
    "documents.rollback-statement",
    "source-funds.bank-lines.",
    "reports.wealth",
    "reports.export-wealth-pdf",
    "reports.export-wealth-xlsx",
    "reports.export-wealth-csv",
    "wallets.checkpoints.",
    "wallets.keys",
    "wallets.add-key",
    "wallets.remove-key",
    "wallets.merge",
    "reports.key-exposure",
    "reports.private-origins",
    "backends.query",
];

/// `rates sync --source`: also Kraken's hourly history of any coin
/// (docs/reference/price-history.md).
pub const RATES_SYNC_SOURCE_HELP: &str = "Rate source (coinbase-exchange, mempool, coingecko; kraken: hourly history of every coin in the book; kraken-csv: a downloaded Kraken archive)";

/// Whether a dotted command path is one of [`RUST_ONLY_NEW_COMMANDS`].
pub fn rust_only_new(dotted: &str) -> bool {
    RUST_ONLY_NEW_COMMANDS
        .iter()
        .any(|c| dotted == *c || (c.ends_with('.') && dotted.starts_with(c)))
}

/// `wallets import-ledger --plan`
/// (docs/reference/imports.md#matching-the-columns-of-any-table).
pub const IMPORT_PLAN_HELP: &str = "Match the columns of any table: the plan of wallets analyze-file --plan '{}', with your answers in it. Rows that are still open stay out and are counted. @path reads the JSON from a file.";
/// `wallets analyze-file --plan`.
pub const ANALYZE_PLAN_HELP: &str = "Match the columns of any table and show how every row would be booked. '{}' suggests everything; send the returned plan back with your changes. @path reads the JSON from a file.";

/// `--changed-rows`, a flag only the Rust backend accepts, on these file
/// imports and exchange syncs (docs/reference/imports.md#re-importing-a-newer-export).
pub const CHANGED_ROWS_LEAVES: &[&str] = &[
    "wallets.import-json",
    "wallets.import-csv",
    "wallets.import-btcpay",
    "wallets.import-phoenix",
    "wallets.import-wasabi",
    "wallets.import-river",
    "wallets.import-bull",
    "wallets.import-bullbitcoin",
    "wallets.import-coinfinity",
    "wallets.import-21bitcoin",
    "wallets.import-pocket",
    "wallets.import-pocketbitcoin",
    "wallets.import-relai",
    "wallets.import-traderepublic",
    "wallets.import-strike",
    "wallets.import-bitpanda",
    "wallets.import-bitvavo",
    "wallets.import-bitstamp",
    "wallets.import-bitfinex",
    "wallets.import-bitcoinde",
    "wallets.import-ledger-live",
    "wallets.import-cointracking",
    "wallets.import-blockpit",
    "wallets.import-binance-supplemental",
    "wallets.import-binance-history",
    "wallets.sync-kraken",
    "wallets.sync-coinbase",
    "wallets.sync-binance",
    "wallets.sync-bitpanda",
    "wallets.sync-bitvavo",
    "wallets.sync-bitstamp",
    "wallets.sync-bitfinex",
    "wallets.sync-bitcoinde",
    "wallets.sync-coinos",
    "wallets.import-ledger",
];
/// `--amount-includes-fee`, a flag only the Rust backend accepts, on the
/// generic imports (docs/reference/imports.md#fees-on-sends).
pub const AMOUNT_INCLUDES_FEE_LEAVES: &[&str] = &[
    "wallets.import-json",
    "wallets.import-csv",
    "wallets.import-ledger",
    "wallets.import-document",
];
/// The `--amount-includes-fee` help.
pub const AMOUNT_INCLUDES_FEE_HELP: &str = "Whether a send's amount already includes its fee: true when the amount is the whole debit with the fee in it (as most wallet exports write sends), false when the fee was paid on top. Required when the file has sends with a fee and no amount_includes_fee column; a row's own value wins.";
/// The Rust-only `--evidence-grades` help of `reports source-funds`.
pub const EVIDENCE_GRADES_HELP: &str = "Grade every link by what it rests on (your wallets, your confirmations, a declared gap or a declared source) and add the grade summary to the report.";
/// The Rust-only `--assumed-btc-price` help of `reports exit-tax`
/// (docs/reference/tax.md#exit-tax-what-if-price).
pub const ASSUMED_BTC_PRICE_HELP: &str = "What-if price for one BTC in the book's currency (e.g. 120000): values every BTC and Liquid BTC holding at it instead of the market quote. Preview only; the exports always use market quotes";
pub const WORKBOOK_HELP: &str = "Reconcile a local XLSX, XLSM, CSV or TSV against this book, including watch-only key references. Read-only and offline. Use JSON for the full report.";
pub const WORKBOOK_OFFSET_HELP: &str =
    "Start the workbook match and key lists at this offset (counting from zero).";
pub const ECONOMICS_HELP: &str =
    "Compare purchases, sales and swaps with local market prices and show fees and yearly summaries";
pub const ECONOMICS_LIMIT_HELP: &str = "Events per --economics page (1 to 250, default 50)";
pub const ECONOMICS_OFFSET_HELP: &str =
    "Start the --economics page at this zero-based event offset";
pub const ECONOMICS_ANNUAL_INDEX_HELP: &str =
    "Show events for one --economics annual summary by its zero-based index";
/// The `--changed-rows` help.
pub const CHANGED_ROWS_HELP: &str = "For rows that look like a stored row under another id, or under its id with another amount or fee: skip keeps the book's rows, import adds them as new transactions. Without it such an import refuses.";
/// The Rust-only `--parallel-wallets` help of `backends create` and
/// `backends update` (docs/reference/backends.md#parallel-wallet-syncs).
pub const PARALLEL_WALLETS_HELP: &str = "Wallets one sync fetches from this backend's host at once (1-21). Default: 1 for a public Electrum server, 2 for a public Esplora server, 6 for a private host or Bitcoin Core.";
/// `verify-download`'s inputs, optional only in the Rust backend: the built-in
/// release key and the signed manifests beside the download stand in
/// (docs/reference/release-signing.md#user-verification). Python's help, then
/// what the Rust backend uses when the flag is left out.
pub const VERIFY_DOWNLOAD_DEFAULTS: [(&str, &str, &str); 4] = [
    ("--manifest", "Kassiber release manifest", "Kassiber release manifest (default: a signed manifest beside the artifact, then the one the last update check kept)"),
    ("--signature", "Detached OpenSSH signature (.sig) for the manifest", "Detached OpenSSH signature (.sig) for the manifest (default: the manifest path plus .sig)"),
    ("--public-key", "Kassiber release OpenSSH public key (.pub) obtained from a trusted source", "Kassiber release OpenSSH public key (.pub) obtained from a trusted source (default: the release key built into Kassiber; give it with --fingerprint)"),
    ("--fingerprint", "Full SHA256:... release-key fingerprint obtained from an independent trusted source", "Full SHA256:... release-key fingerprint obtained from an independent trusted source (default: the built-in release key's)"),
];
/// The `--desktop` help on `mcp serve`, a flag only the Rust backend accepts
/// (docs/reference/mcp.md#books-and-encrypted-databases).
pub const MCP_SERVE_DESKTOP_HELP: &str = "Forward MCP calls through the running Kassiber desktop app's active agent session (cannot be combined with --data-root, --project, --env-file, --workspace, or --profile)";
/// The `--residual` help on `transfers pair` and `transfers update`, a flag
/// only the Rust backend accepts
/// (docs/reference/custody-components.md#a-channel-close-to-your-own-wallet).
pub const PAIR_RESIDUAL_HELP: &str = "Book the pair's shortfall (the debit beyond the receipt and its observed fee) as network fees you attest, instead of a reviewed suspense; needs --note. Same-asset carrying-value transfer pairs only";
/// Backend kinds only the Rust backend accepts, extra `--kind` choices of
/// `backends create` and `backends update`.
pub const RUST_ONLY_BACKEND_KINDS: &[&str] = &[
    "bitpanda",
    "bitvavo",
    "bitstamp",
    "bitfinex",
    "bitcoinde",
    "coinos",
];

/// The `--cost-basis-pool-scope` help: each country's scopes, its default
/// when it has a choice.
pub fn pool_scopes_help() -> &'static str {
    static TEXT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TEXT.get_or_init(|| {
        let countries: Vec<String> = kassiber_tax_countries::COUNTRIES
            .iter()
            .map(|country| match country.pool_scopes {
                [only] => format!("{}: {only}", country.code),
                scopes => format!(
                    "{}: {}, default {}",
                    country.code,
                    scopes.join(" or "),
                    country.default_pool_scope
                ),
            })
            .collect();
        format!(
            "Country-policy-controlled cost-basis pool scope ({}).",
            countries.join("; ")
        )
    })
}

/// The `--tax-country` help over the registry's countries, in picker order.
pub fn tax_countries_help() -> &'static str {
    static TEXT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TEXT.get_or_init(|| {
        let countries: Vec<String> = kassiber_tax_countries::COUNTRIES
            .iter()
            .map(|country| {
                if country.preview {
                    format!("{} (preview)", country.code)
                } else {
                    country.code.to_owned()
                }
            })
            .collect();
        format!(
            "Tax country for the book (CLI profile; currently supported: {})",
            countries.join(", ")
        )
    })
}

/// The help pseudo-action argparse records for `add_parser(name, help=...)`.
#[derive(Debug)]
pub struct ChoiceHelp {
    pub dest: &'static str,
    pub metavar: &'static str,
    pub help: Help,
}

/// A subparsers action's choices: names (aliases included) in map order,
/// each with its parser's index in `PARSERS`.
#[derive(Debug)]
pub struct SubParsers {
    pub names: &'static [(&'static str, u16)],
    pub choice_help: &'static [ChoiceHelp],
}

/// One `add_argument` (or `add_subparsers`) action.
#[derive(Debug)]
pub struct Action {
    pub kind: ActionKind,
    pub option_strings: &'static [&'static str],
    /// `None` is `argparse.SUPPRESS`.
    pub dest: Option<&'static str>,
    pub nargs: Nargs,
    pub constant: Lit,
    pub default: Lit,
    pub value_type: ValueType,
    pub required: bool,
    pub help: Help,
    pub metavar: Option<&'static str>,
    pub choices: Option<&'static [&'static str]>,
    pub subparsers: Option<&'static SubParsers>,
}

impl Action {
    pub fn is_positional(&self) -> bool {
        self.option_strings.is_empty()
    }
}

/// A mutually exclusive group, as indices into the parser's actions.
#[derive(Debug)]
pub struct Mutex {
    pub required: bool,
    pub actions: &'static [usize],
}

/// A help section (argparse's action groups).
#[derive(Debug)]
pub struct Section {
    pub title: &'static str,
    pub description: Option<&'static str>,
    pub actions: &'static [usize],
}

/// One `ArgumentParser`.
#[derive(Debug)]
pub struct Parser {
    pub prog: &'static str,
    pub description: Option<&'static str>,
    pub actions: &'static [Action],
    /// `_option_string_actions` in insertion order: option string and
    /// action index.
    pub options: &'static [(&'static str, usize)],
    pub mutex_groups: &'static [Mutex],
    pub sections: &'static [Section],
    /// `set_defaults(...)`.
    pub defaults: &'static [(&'static str, Lit)],
}

impl Parser {
    pub fn option(&self, text: &str) -> Option<usize> {
        self.options
            .iter()
            .find(|(option, _)| *option == text)
            .map(|&(_, index)| index)
    }

    /// The subparsers action, if this parser has subcommands.
    pub fn subparsers(&self) -> Option<&'static SubParsers> {
        self.actions.iter().find_map(|action| action.subparsers)
    }
}

/// The generated tree; index 0 is the `kassiber` parser.
pub fn parsers() -> &'static [Parser] {
    &crate::spec_data::PARSERS
}

/// A parser's index in [`parsers`].
pub type ParserId = usize;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_lists_only_options_it_has() {
        for parser in parsers() {
            let last = parser.actions.len();
            let listed = parser.sections.iter().flat_map(|section| section.actions);
            let named = parser.options.iter().map(|(_, index)| index);
            for index in listed.chain(named) {
                assert!(*index < last, "{} {index}", parser.prog);
            }
        }
    }
}
