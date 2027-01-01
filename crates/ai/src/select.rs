//! Per-turn tool exposure (`kassiber/ai/tools.py:3475`–`3667` and
//! `kassiber/ai/prompt.py`'s `build_responses_tools`): capability packs, the
//! keyword rules and the review-checkpoint continuation.

use std::collections::BTreeSet;

use kassiber_envelope::{get, py_str, AppError};
use kassiber_pyjson::{Key, PyStr, Value};

use crate::catalog::{tools, KindClass, ToolEntry};
use crate::pyre::{self, lossy};

/// `TOOL_PROFILE_NAMES`.
pub const TOOL_PROFILE_NAMES: [&str; 3] = ["core", "scoped", "full"];

/// `TOOL_CAPABILITY_NAMES`.
pub const TOOL_CAPABILITY_NAMES: [&str; 12] = [
    "core",
    "review",
    "workspace",
    "transactions",
    "reports",
    "wallets",
    "loans",
    "privacy",
    "source_funds",
    "merchant",
    "transfers",
    "operations",
];

/// `CORE_TOOL_NAMES` (after its union with `REVIEW_TOOL_NAMES`): the default
/// `kassiber chat` profile.
pub const CORE_TOOL_NAMES: [&str; 76] = [
    "read_skill_reference",
    "status",
    "ui.attachments.add_from_chat",
    "ui.attachments.list",
    "ui.audit.changes_since_last_answer",
    "ui.audit.evidence.summary",
    "ui.backends.list",
    "ui.custody.coverage.snapshot",
    "ui.custody.gaps.history",
    "ui.custody.gaps.list",
    "ui.custody.gaps.review_context",
    "ui.custody.lineage.snapshot",
    "ui.custody.review.apply",
    "ui.custody.review.plan",
    "ui.documents.list",
    "ui.imports.list",
    "ui.imports.rollback",
    "ui.imports.rollback.plan",
    "ui.journals.process",
    "ui.journals.quarantine",
    "ui.journals.quarantine.groups",
    "ui.journals.quarantine.resolve",
    "ui.journals.snapshot",
    "ui.journals.transfers.list",
    "ui.maintenance.run",
    "ui.maintenance.settings",
    "ui.next_actions",
    "ui.overview.snapshot",
    "ui.profiles.snapshot",
    "ui.rates.coverage",
    "ui.rates.history.fetch",
    "ui.rates.rebuild",
    "ui.rates.summary",
    "ui.report.blockers",
    "ui.reports.balance_history",
    "ui.reports.balance_sheet",
    "ui.reports.capital_gains",
    "ui.reports.portfolio_summary",
    "ui.reports.summary",
    "ui.reports.tax_summary",
    "ui.review.apply",
    "ui.review.cases",
    "ui.review.plan",
    "ui.review.receipt",
    "ui.review.request_input",
    "ui.review.worklist",
    "ui.transactions.extremes",
    "ui.transactions.graph",
    "ui.transactions.history",
    "ui.transactions.history.revert",
    "ui.transactions.list",
    "ui.transactions.resolve",
    "ui.transactions.review_context",
    "ui.transactions.search",
    "ui.transactions.verify",
    "ui.transfers.components.apply",
    "ui.transfers.components.list",
    "ui.transfers.components.plan",
    "ui.transfers.dismiss",
    "ui.transfers.dismissals.delete",
    "ui.transfers.dismissals.list",
    "ui.transfers.list",
    "ui.transfers.pair",
    "ui.transfers.review_context",
    "ui.transfers.rules.list",
    "ui.transfers.suggest",
    "ui.transfers.unpair",
    "ui.visuals.render",
    "ui.wallets.analyze_file",
    "ui.wallets.identify",
    "ui.wallets.import_attachment.apply",
    "ui.wallets.import_attachment.plan",
    "ui.wallets.list",
    "ui.wallets.request_input",
    "ui.wallets.sync",
    "ui.workspace.health",
];

/// `REVIEW_TOOL_NAMES`: a quarantine investigation's bounded pack.
pub const REVIEW_TOOL_NAMES: [&str; 37] = [
    "ui.attachments.list",
    "ui.audit.evidence.summary",
    "ui.custody.coverage.snapshot",
    "ui.custody.gaps.history",
    "ui.custody.gaps.list",
    "ui.custody.gaps.review_context",
    "ui.custody.lineage.snapshot",
    "ui.custody.review.apply",
    "ui.custody.review.plan",
    "ui.documents.list",
    "ui.journals.process",
    "ui.journals.quarantine",
    "ui.journals.quarantine.groups",
    "ui.journals.quarantine.resolve",
    "ui.journals.snapshot",
    "ui.rates.coverage",
    "ui.report.blockers",
    "ui.review.apply",
    "ui.review.cases",
    "ui.review.plan",
    "ui.review.receipt",
    "ui.review.request_input",
    "ui.review.worklist",
    "ui.transactions.graph",
    "ui.transactions.history",
    "ui.transactions.list",
    "ui.transactions.resolve",
    "ui.transactions.review_context",
    "ui.transactions.verify",
    "ui.transfers.components.apply",
    "ui.transfers.components.list",
    "ui.transfers.components.plan",
    "ui.transfers.list",
    "ui.transfers.pair",
    "ui.transfers.review_context",
    "ui.wallets.identify",
    "ui.wallets.list",
];

/// Rust-only tools in the review pack. Python's frozen `REVIEW_TOOL_NAMES`
/// lacks them, so they are listed here instead of growing that list.
pub const RUST_REVIEW_TOOL_NAMES: [&str; 2] =
    ["ui.journals.quarantine_explain", "ui.wallets.balance_trace"];

/// Rust-only tools the `core` profile also allows. Python's frozen
/// `CORE_TOOL_NAMES` lacks them; the profile's allowlist is their union.
pub const RUST_CORE_TOOL_NAMES: [&str; 11] = [
    "ui.chat_files.artifacts",
    "ui.chat_files.inspect",
    "ui.chat_files.keys",
    "ui.chat_files.match",
    "ui.chat_files.wallets.plan",
    "ui.chat_files.wallets.apply",
    "ui.chat_files.reference.plan",
    "ui.chat_files.reference.apply",
    "ui.diagnostics.recent_failures",
    "ui.journals.quarantine_explain",
    "ui.wallets.balance_trace",
];

/// The `core` profile's allowlist: [`CORE_TOOL_NAMES`] and
/// [`RUST_CORE_TOOL_NAMES`].
pub fn core_profile_names() -> &'static [&'static str] {
    static NAMES: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        CORE_TOOL_NAMES
            .iter()
            .chain(RUST_CORE_TOOL_NAMES.iter())
            .copied()
            .collect()
    })
}

/// `_CORE_TOOL_NAMES`: the tools of the `core` capability pack.
pub const CORE_CAPABILITY_TOOL_NAMES: [&str; 6] = [
    "read_skill_reference",
    "status",
    "ui.next_actions",
    "ui.overview.snapshot",
    "ui.report.blockers",
    "ui.workspace.health",
];

/// `WALLET_IMPORT_TOOL_NAMES`: importing an attached file, its rollback and
/// the connect handoff, wallet work rather than operations.
pub const WALLET_IMPORT_TOOL_NAMES: [&str; 6] = [
    "ui.imports.list",
    "ui.imports.rollback",
    "ui.imports.rollback.plan",
    "ui.wallets.import_attachment.apply",
    "ui.wallets.import_attachment.plan",
    "ui.wallets.request_input",
];

/// `CHAT_DOCUMENT_TOOL_NAMES`: reading an attached photo or PDF on device
/// and importing its rows, offered only with an attached document.
pub const CHAT_DOCUMENT_TOOL_NAMES: [&str; 3] = [
    "ui.wallets.import_document.apply",
    "ui.wallets.import_document.plan",
    "ui.wallets.read_document",
];

/// Local reconciliation of user-staged tables.
pub const CHAT_FILE_TOOL_NAMES: [&str; 8] = [
    "ui.chat_files.artifacts",
    "ui.chat_files.inspect",
    "ui.chat_files.keys",
    "ui.chat_files.match",
    "ui.chat_files.wallets.plan",
    "ui.chat_files.wallets.apply",
    "ui.chat_files.reference.plan",
    "ui.chat_files.reference.apply",
];

/// `CHAT_DOCUMENT_CAPABILITY`: the pack only the chat loop adds.
pub const CHAT_DOCUMENT_CAPABILITY: &str = "chat_documents";

/// Phrases that make a turn a review request.
const REVIEW_PHRASES: [&str; 6] = [
    "quarantine",
    "quarantäne",
    "quarantaene",
    "review cases",
    "review receipt",
    "accounting review",
];

/// Terse continuations that keep the last review checkpoint's pack.
const CONTINUATIONS: [&str; 6] = [
    "continue",
    "please continue",
    "weiter",
    "bitte weiter",
    "fortsetzen",
    "bitte fortsetzen",
];

/// The keyword groups of `select_tool_capabilities`, in Python's order.
const KEYWORD_GROUPS: [(&str, &[&str]); 10] = [
    (
        "workspace",
        &[
            "all books",
            "book set",
            "books set",
            "treasury",
            "across books",
            "workspace overview",
            "alle bücher",
            "alle buecher",
            "buchset",
            "buch-set",
            "über alle bücher",
            "ueber alle buecher",
            "gesamtvermögen",
            "gesamtvermoegen",
        ],
    ),
    (
        "transactions",
        &[
            "transaction",
            "txid",
            "note",
            "tag",
            "metadata",
            "evidence",
            "attachment",
            "quarantine",
            "edit",
        ],
    ),
    (
        "reports",
        &[
            "report",
            "summary",
            "total",
            "journal",
            "tax",
            "gain",
            "balance",
            "portfolio",
            "price",
            "rate",
            "export",
            "steuer",
            "e1kv",
            "exit tax",
            // One future sale (`ui.reports.plan_sale`).
            "sell",
            "verkauf",
            "lightning",
            "routing",
            "profitable",
            "profitability",
            "chart",
            "plot",
            "graph",
            "diagram",
            "visuali",
            "grafik",
            "schaubild",
            // Gains, income and holdings questions that name neither "tax"
            // nor "report".
            "lot-by-lot",
            "per lot",
            "per-lot",
            "tax lot",
            "disposal",
            "cost basis",
            "loss",
            "income",
            "mining",
            "staking",
            "unrealized",
            "unrealised",
            "pnl",
            "holdings",
            "worth",
            "gewinn",
            "verlust",
            "einkünfte",
            "einkuenfte",
            "einkommen",
            "anschaffungskosten",
            "kennzahl",
            "spekulation",
            "bestand",
        ],
    ),
    (
        "wallets",
        &[
            "wallet",
            "backend",
            "sync",
            "source",
            "utxo",
            "connection",
            "csv",
            "xlsx",
            "export",
            "import",
            "spreadsheet",
            "exchange",
            "broker",
            "datei",
            "tabelle",
            "börse",
            "boerse",
            "node",
            "channel",
            // Network questions for a backend (`ui.backends.query`).
            "mempool",
            "fee rate",
            "feerate",
            "fee estimate",
            "sat/vb",
            "block height",
            "blockheight",
            "difficulty",
            "hashrate",
            // Spending estimates (`ui.wallets.spend_cost`) and stuck
            // transactions (`fee_bump`).
            "consolidate",
            "consolidation",
            "stuck",
            "rbf",
            "cpfp",
        ],
    ),
    (
        "loans",
        &[
            "loan",
            "collateral",
            "borrowed",
            "principal",
            "liquidation",
            "darlehen",
            "kredit",
        ],
    ),
    (
        "privacy",
        &[
            "privacy",
            "linkable",
            "egress",
            "outbound",
            "psbt",
            "chain-analysis",
            "chain analysis",
            "chainanalysis",
            "chainanalyse",
            "trace",
            "tracing",
            "entropy",
            "clustering",
            "payjoin",
            // Rust only: the key-exposure check (address reuse, public keys
            // on chain, Q-day preparation).
            "key exposure",
            "key-exposure",
            "exposed key",
            "public key",
            "address reuse",
            "reused address",
            "q-day",
            "qday",
            "quantum",
            "wiederverwend",
            "schlüssel",
        ],
    ),
    (
        "source_funds",
        &[
            "source of funds",
            "source-of-funds",
            "provenance",
            "audit package",
            "proof of funds",
            "mittelherkunft",
            "herkunftsnachweis",
            "herkunft der mittel",
        ],
    ),
    (
        "merchant",
        &[
            "btcpay",
            "invoice",
            "receipt",
            "merchant",
            "commercial",
            "document",
        ],
    ),
    (
        "transfers",
        &[
            "quarantine",
            "quarantäne",
            "quarantaene",
            "transfer",
            "swap",
            "premium",
            "price paid",
            "execution price",
            "spot price",
            "marktpreis",
            "spotpreis",
            "aufpreis",
            "aufschlag",
            "ausführungskurs",
            "payout",
            "boltz",
            "peg",
            "coinjoin",
            "whirlpool",
            "pair",
            "custody",
            "missing wallet",
            "wallet roll",
            "samourai",
            "basis continuity",
            "saved view",
            "saved views",
            "saved filter",
            "gespeicherte ansicht",
        ],
    ),
    (
        "operations",
        &[
            "health",
            "pending",
            "next",
            "ready",
            "stale",
            "maintenance",
            "diagnose",
            "broken",
            "failed",
            "review",
            "worklist",
            "unresolved",
            "to do",
            "todo",
        ],
    ),
];

/// A capability selection: `None` advertises the whole catalog.
pub type Capabilities = Option<BTreeSet<&'static str>>;

/// `tool_capabilities(tool)`: the packs that advertise a tool.
pub fn tool_capabilities(tool: &ToolEntry) -> BTreeSet<&'static str> {
    let name = tool.name.as_str();
    if CHAT_DOCUMENT_TOOL_NAMES.contains(&name) {
        return BTreeSet::from([CHAT_DOCUMENT_CAPABILITY]);
    }
    let mut capabilities = BTreeSet::new();
    if REVIEW_TOOL_NAMES.contains(&name) || RUST_REVIEW_TOOL_NAMES.contains(&name) {
        capabilities.insert("review");
    }
    if CORE_CAPABILITY_TOOL_NAMES.contains(&name) {
        capabilities.insert("core");
    }
    if ["ui.profiles.snapshot", "ui.workspace.overview.snapshot"].contains(&name) {
        capabilities.insert("workspace");
    }
    if ["ui.transactions.", "ui.activity.", "ui.attachments."]
        .iter()
        .any(|prefix| name.starts_with(prefix))
    {
        capabilities.insert("transactions");
    }
    if [
        "ui.audit.evidence.summary",
        "ui.review.badges",
        "ui.review.worklist",
    ]
    .contains(&name)
    {
        capabilities.extend(["transactions", "operations"]);
    }
    if name.starts_with("ui.loans.") {
        capabilities.insert("loans");
    }
    if name == "ui.visuals.render" {
        // Charts plot report and transaction reads.
        capabilities.extend(["reports", "transactions"]);
    }
    if name == "ui.profiles.settings"
        || name.starts_with("ui.reports.")
        || name.starts_with("ui.rates.")
        || [
            "ui.report.blockers",
            "ui.audit.changes_since_last_answer",
            "ui.wallets.balance_trace",
        ]
        .contains(&name)
    {
        capabilities.insert("reports");
    }
    if WALLET_IMPORT_TOOL_NAMES.contains(&name) || CHAT_FILE_TOOL_NAMES.contains(&name) {
        // Kept out of `operations` so health questions stay small.
        capabilities.insert("wallets");
    } else if name.starts_with("ui.wallets.")
        || name.starts_with("ui.backends.")
        || name.starts_with("ui.sources.")
        || [
            "ui.maintenance.settings",
            "ui.maintenance.configure",
            "ui.maintenance.run",
            "ui.connections.node.snapshot",
        ]
        .contains(&name)
    {
        capabilities.extend(["wallets", "operations"]);
    }
    if name.contains("privacy")
        || name == "ui.egress.snapshot"
        || name == "ui.reports.key_exposure"
        || name.starts_with("ui.chain_analysis.")
    {
        capabilities.insert("privacy");
    }
    if name.starts_with("ui.source_funds.") {
        capabilities.insert("source_funds");
    }
    if name.starts_with("ui.btcpay.")
        || name.starts_with("ui.documents.")
        || name == "ui.transactions.commercial_context"
    {
        capabilities.insert("merchant");
    }
    if ["ui.transfers.", "ui.saved_views.", "ui.custody."]
        .iter()
        .any(|prefix| name.starts_with(prefix))
        || [
            "ui.journals.transfers.list",
            "ui.wallets.identify",
            "ui.journals.quarantine_explain",
        ]
        .contains(&name)
    {
        capabilities.insert("transfers");
    }
    if name.starts_with("ui.journals.") {
        capabilities.extend(["transactions", "reports"]);
    }
    if capabilities.is_empty() {
        capabilities.insert("core");
    }
    capabilities
}

fn dict_keys(value: &Value) -> BTreeSet<&PyStr> {
    match value {
        Value::Dict(pairs) => pairs
            .iter()
            .filter_map(|(key, _)| match key {
                Key::Str(key) => Some(key),
                _ => None,
            })
            .collect(),
        _ => BTreeSet::new(),
    }
}

fn is_nonempty_dict(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::Dict(pairs)) if !pairs.is_empty())
}

/// `json.loads` on a fenced block; `None` where Python raises
/// `ValueError` or `RecursionError`.
fn loads_block(text: &str) -> Option<Value> {
    kassiber_pytext::loads(text).ok()
}

/// `_continues_review_checkpoint(messages, latest)`.
fn continues_review_checkpoint(messages: &[Value], latest: &str) -> bool {
    let trimmed = kassiber_pytext::strip(latest).trim_end_matches(['.', '!', '?']);
    if !CONTINUATIONS.contains(&trimmed) {
        return false;
    }
    let content = messages
        .iter()
        .rev()
        .find(|message| matches!(get(message, "role"), Some(Value::Str(role)) if role.is("assistant")))
        .map(|message| get(message, "content"));
    let Some(Some(Value::Str(content))) = content else {
        return false;
    };
    let content = lossy(content);
    let tail = pyre::tail_chars(&content, 16_384);
    for block in pyre::review_checkpoint_blocks(tail) {
        let Some(payload) = loads_block(&block) else {
            continue;
        };
        let keys = dict_keys(&payload);
        if matches!(payload, Value::Dict(_))
            && keys.len() == 1
            && keys
                .iter()
                .next()
                .is_some_and(|key| key.is("review_checkpoint"))
            && is_nonempty_dict(get(&payload, "review_checkpoint"))
        {
            return true;
        }
    }
    false
}

/// The lower-cased text of the last three user messages with string content.
fn recent_user_messages(messages: &[Value]) -> Vec<String> {
    let all: Vec<String> = messages
        .iter()
        .filter(|message| matches!(get(message, "role"), Some(Value::Str(role)) if role.is("user")))
        .filter_map(|message| match get(message, "content") {
            Some(Value::Str(content)) => Some(kassiber_pytext::lower(&lossy(content))),
            _ => None,
        })
        .collect();
    let start = all.len().saturating_sub(3);
    all[start..].to_vec()
}

/// `select_tool_capabilities(messages, screen_context)`.
pub fn select_tool_capabilities(
    messages: Option<&[Value]>,
    screen_context: Option<&Value>,
) -> Capabilities {
    let messages = messages?;
    let recent = recent_user_messages(messages);
    let latest = recent.last().cloned().unwrap_or_default();
    // "What can you do?" no longer advertises every schema: the system
    // prompt's area index answers it, and `load_tools` reaches any area.
    let mut selected = BTreeSet::from(["core"]);
    let context_field = |key: &str| screen_context.and_then(|context| get(context, key));
    let route = match context_field("route") {
        Some(route) if kassiber_envelope::truthy(route) => kassiber_pytext::lower(&py_str(route)),
        _ => String::new(),
    };
    if let Some(Value::List(requested)) = context_field("capabilities") {
        for item in requested {
            let item = py_str(item);
            if let Some(&name) = TOOL_CAPABILITY_NAMES.iter().find(|name| **name == item) {
                selected.insert(name);
            }
        }
    }
    let haystack = format!("{route} {}", recent.join(" "));
    if route == "/review"
        || continues_review_checkpoint(messages, &latest)
        || REVIEW_PHRASES.iter().any(|word| haystack.contains(word))
    {
        // Evidence, wallet and report words within a repair request should
        // not expand it into every administrative/export capability.
        selected.insert("review");
        return Some(selected);
    }
    for (capability, keywords) in KEYWORD_GROUPS {
        if keywords.iter().any(|keyword| haystack.contains(keyword)) {
            selected.insert(capability);
        }
    }
    // A receipt needs both the exact payment lookup and the gated PDF export.
    if [
        "transaction confirmation",
        "payment confirmation",
        "payment receipt",
        "transaction receipt",
        "transaktionsbestätigung",
        "transaktionsbestaetigung",
        "zahlungsbestätigung",
        "zahlungsbestaetigung",
        "zahlungsbeleg",
    ]
    .iter()
    .any(|phrase| haystack.contains(phrase))
    {
        selected.extend(["transactions", "reports"]);
    }
    if selected.contains("transfers") {
        selected.insert("transactions");
    }
    if route == "/books" {
        selected.insert("wallets");
    }
    Some(selected)
}

/// `responses_tool_definitions(include_mutating=..., capabilities=...,
/// allowed_names=...)`.
pub fn responses_tool_definitions(
    include_mutating: bool,
    capabilities: &Capabilities,
    allowed_names: Option<&[&str]>,
) -> Vec<&'static ToolEntry> {
    tools()
        .iter()
        .filter(|tool| include_mutating || tool.kind_class == KindClass::ReadOnly)
        .filter(|tool| allowed_names.is_none_or(|names| names.contains(&tool.name.as_str())))
        .filter(|tool| {
            capabilities
                .as_ref()
                .is_none_or(|selected| !tool_capabilities(tool).is_disjoint(selected))
        })
        .collect()
}

/// `build_responses_tools(messages, screen_context=..., profile=...)`.
pub fn build_responses_tools(
    messages: Option<&[Value]>,
    screen_context: Option<&Value>,
    profile: Option<&str>,
) -> Result<Vec<&'static ToolEntry>, AppError> {
    if profile.is_some_and(|profile| !TOOL_PROFILE_NAMES.contains(&profile)) {
        return Err(AppError::new("validation", "unknown AI tool profile"));
    }
    let empty: [Value; 0] = [];
    let selected_messages = if profile == Some("core") && messages.is_none() {
        Some(&empty[..])
    } else {
        messages
    };
    let capabilities = if profile == Some("full") {
        None
    } else {
        select_tool_capabilities(selected_messages, screen_context)
    };
    let allowed = (profile == Some("core")).then_some(core_profile_names());
    Ok(responses_tool_definitions(true, &capabilities, allowed))
}

/// `build_area_tools(areas, profile=...)`: the schemas of explicitly
/// requested areas, under the same profile limits.
pub fn build_area_tools(areas: &[&str], profile: Option<&str>) -> Vec<&'static ToolEntry> {
    let selected: BTreeSet<&'static str> = TOOL_CAPABILITY_NAMES
        .iter()
        .copied()
        .filter(|name| areas.contains(name))
        .collect();
    let allowed = (profile == Some("core")).then_some(core_profile_names());
    responses_tool_definitions(true, &Some(selected), allowed)
}

/// Only suggest a pack that really advertises this tool to this recipient.
pub(crate) fn load_hint(tool: &ToolEntry, profile: &str, full: bool) -> Option<String> {
    if tool.name == "ui.journals.quarantine.resolve" {
        return Some("Load review if needed. Batch all reviewed prices in one ui_review_plan, then call ui_review_apply once with apply_with.".into());
    }
    let pack = tool_capabilities(tool).into_iter().find(|pack| {
        TOOL_CAPABILITY_NAMES.contains(pack)
            && strip_on_device_only(build_area_tools(&[pack], Some(profile)), full)
                .iter()
                .any(|entry| entry.name == tool.name)
    })?;
    Some(format!("If needed, request the {pack} area with load_tools. Check the returned tools before trying again."))
}

#[cfg(test)]
#[test]
fn discovery_hints_require_a_loadable_tool() {
    let offered = crate::catalog::get_tool("ui.transactions.list").unwrap();
    assert!(load_hint(offered, "scoped", true).is_some());
    let attachment = crate::catalog::get_tool("ui.wallets.read_document").unwrap();
    assert!(load_hint(attachment, "scoped", true).is_none());
}

/// Ordinary book navigation should not depend on terms in the prompt.
pub(crate) const FINANCIAL_READS: [&str; 7] = [
    "ui.wallets.list",
    "ui.wallets.groups.list",
    "ui.transactions.list",
    "ui.transactions.search",
    "ui.transactions.extremes",
    "ui.transactions.resolve",
    "ui.rates.summary",
];

/// Common tools for scoped HTTP chat. The model loads other areas as
/// needed, regardless of the question's language or wording.
pub(crate) fn focused_start(table: bool) -> Vec<&'static ToolEntry> {
    let mut names = vec![
        "ui.imports.list",
        "ui.imports.rollback.plan",
        "read_skill_reference",
        "ui.transactions.metadata.update",
        "ui.transactions.history",
        "ui.transactions.review_context",
        "ui.transfers.review_context",
        "ui.transfers.suggest",
        "ui.transfers.list",
        "ui.transfers.pair",
        "ui.report.blockers",
        "ui.journals.quarantine.groups",
        "ui.journals.quarantine_explain",
        "ui.review.worklist",
        "ui.workspace.health",
        "ui.visuals.render",
    ];
    names.extend(FINANCIAL_READS);
    if table {
        names.extend([
            "ui.wallets.analyze_file",
            "ui.wallets.import_attachment.plan",
            "ui.wallets.import_attachment.apply",
            "ui.wallets.request_input",
        ]);
    }
    responses_tool_definitions(true, &None, Some(&names))
}

/// Full agent access is required. The historical name also covers providers
/// explicitly granted full access and full-access MCP sessions.
pub const ON_DEVICE_WIRE_NAMES: [&str; 9] = [
    "ui_wallets_addresses",
    "ui_transactions_signatures",
    "ui_wallets_signers",
    "ui_chain_analysis_acquire_plan",
    "ui_chain_analysis_acquire_apply",
    "ui_chain_analysis_datasets_preview",
    "ui_chain_analysis_datasets_import",
    "ui_chain_analysis_datasets_preview_start",
    "ui_chain_analysis_datasets_import_start",
];

/// The recurring-source tools also require full agent access.
pub const ON_DEVICE_WIRE_PREFIX: &str = "ui_chain_analysis_sources_";

/// Whether a provider-visible name requires full agent access.
pub fn on_device_only(wire_name: &str) -> bool {
    wire_name.starts_with(ON_DEVICE_WIRE_PREFIX) || ON_DEVICE_WIRE_NAMES.contains(&wire_name)
}

/// Omit full-access tools for restricted providers.
pub fn strip_on_device_only(
    tools: Vec<&'static ToolEntry>,
    on_device: bool,
) -> Vec<&'static ToolEntry> {
    if on_device {
        return tools;
    }
    tools
        .into_iter()
        .filter(|tool| !on_device_only(tool.provider_name()))
        .collect()
}
