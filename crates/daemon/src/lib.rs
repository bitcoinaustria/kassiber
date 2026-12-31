//! `kassiber daemon`: the JSONL protocol the desktop supervisor speaks.
//!
//! One JSON object per `\n`-terminated stdin line, one compact envelope per
//! stdout line. The first record is `daemon.ready` (no `request_id`) with
//! the kinds this daemon implements; then each request
//! `{request_id, kind, args}` gets terminal records echoing its
//! `request_id`, unsolicited records carry `event: true` and never a
//! `request_id`, and end of input or `daemon.shutdown` ends the process
//! after the book is closed and ownership released. This follows
//! `kassiber/daemon.py`'s `run` loop and `handle_request` for the protocol
//! and the R1 kinds (`status`, `daemon.lock`, `daemon.unlock`,
//! `daemon.shutdown`) and the imports family; every other classified kind answers
//! `not_implemented`, and an unclassified one `unsupported_kind`, as in
//! Python. See docs/reference/rust-shell.md.

mod agent_access;
mod ai_chat;
mod ai_providers;
mod ai_tools;
mod attachments;
mod backends;
mod backup;
mod bank_statements;
mod chain_analysis_reads;
mod chat_uploads;
mod checkpoints;
pub mod control;
mod diagnostics;
mod documents;
mod documents_import;
mod extensions;
mod freshness;
mod imports;
pub mod input;
mod journals;
mod kind_order;
mod live_updates;
mod loans;
pub mod mcp;
mod metadata;
mod onboarding;
pub mod output;
mod rates;
mod reports;
#[cfg(feature = "test-kinds")]
pub use reports::execute as fixture_reports;
mod review;
mod review_context;
mod secrets;
mod settings;
#[cfg(feature = "test-kinds")]
mod test_kinds;
mod transactions;
mod transfers;
mod wallets;
mod worklist;
mod workspace_reads;

use std::io::{Read, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

use kassiber_envelope::redaction::{redact_error_details, redact_secret_text};
use kassiber_envelope::{build_error_envelope, dict, get, s, success, truthy, type_name, AppError};
use kassiber_pyjson::{Key, PyStr, Value};
use kassiber_pytext::{loads, repr_py, strip};
use kassiber_runtime::capabilities::daemon_capability;
use kassiber_runtime::status::daemon_status_payload;
use kassiber_runtime::store::{
    Book, BookContext, BookStore, Bootstrap, FinishRead, OwnerKind, ProjectOwner, RuntimeConfig,
    Secret, Unlock,
};
use kassiber_runtime::BuildInfo;

use crate::control::{BridgeError, SECRET_STORE_CONTROL_RESPONSE_KIND};
use crate::input::{spawn_reader, Chunk, Input, MAX_REQUEST_LINE_CHARS};
use crate::output::{with_request_id, Output, OutputClosed, RequestId};

/// Lifecycle kinds; service families extend `supported_kinds` in Python order.
pub const SUPPORTED_KINDS: &[&str] = &["status", "daemon.lock", "daemon.unlock", "daemon.shutdown"];

/// `_DIRECT_AUTO_JOURNAL_REFRESH_KINDS`: reads that rebuild stale journals first.
/// `ui.transactions.review_context` is in Python's set, but its direct handler
/// returns before the prelude runs, so it is not maintained here either.
const MAINTAINED_READS: &[&str] = &[
    "ui.reports.capital_gains",
    "ui.reports.summary",
    "ui.reports.balance_sheet",
    "ui.reports.portfolio_summary",
    "ui.reports.tax_summary",
    "ui.reports.balance_history",
    "ui.reports.exit_tax_preview",
    "ui.transfers.review_context",
    "ui.report.blockers",
];

/// A request that only reads the book, without the refresh a report may bring.
fn is_plain_read(kind: &str) -> bool {
    kassiber_runtime::capabilities::daemon_capability(kind)
        == Some(kassiber_runtime::capabilities::Capability::Read)
        && !MAINTAINED_READS.contains(&kind)
}

/// The audit package's evidence surface; its PDF/package export stays unported.
const EVIDENCE_SUMMARY: &str = "ui.audit.evidence.summary";
// A distinct kind makes older daemons refuse this read instead of silently
// ignoring an unfamiliar argument and starting report maintenance.
const STORED_BLOCKERS: &str = "ui.report.blockers.snapshot";
/// Seal the open book's replay bundle into the managed exports directory
/// (docs/reference/replay-bundle.md); the desktop confirms and supplies the
/// passphrase.
pub const REPLAY_BUNDLE_EXPORT: &str = "ui.diagnostics.replay_bundle.export";

const UNLOCK_SCOPE: &str = "unlock_database";
const UNLOCK_LABEL: &str = "Enter the SQLCipher database passphrase to unlock Kassiber.";

/// What `kassiber daemon` was started with.
pub struct DaemonConfig {
    pub build: BuildInfo,
    /// `bootstrap_runtime(args, needs_db=False)` for the selected project.
    pub bootstrap: Bootstrap,
}

/// Advertised kinds the Python reference never had. The replays of its
/// recorded sessions drop these from `daemon.ready` before comparing, so a
/// new Rust-only kind is listed here instead of rewriting frozen recordings;
/// every Python kind is still compared.
pub const RUST_ONLY_KINDS: &[&str] = &[
    "ui.projects.rename",
    "ui.profiles.separate_plan",
    "ui.profiles.separate",
    "ui.profiles.delete",
    "ui.extensions.inspect",
    "ui.extensions.run",
    "ui.extensions.preview",
    "ui.extensions.apply",
    "ui.extensions.share",
    "ui.extensions.upgrade",
    "ui.extensions.erase",
    "ui.extensions.recover",
    "ui.node.status",
    "ui.node.location",
    "ui.node.login",
    "ui.node.start",
    "ui.node.enable_txindex",
    "ui.node.stop",
    "ui.loans.review",
    "ui.loans.apply",
    "ui.transfers.pair_options",
    "ui.chain_analysis.follow.plan",
    "ui.chain_analysis.follow.start",
    "ui.backends.core_files",
    "ui.backends.certificate.fetch",
    "ui.backends.certificate.trust",
    "ui.profiles.settings",
    "ui.documents.import_statement",
    "ui.documents.statement_imports",
    "ui.documents.rollback_statement",
    "ui.source_funds.bank_lines.list",
    "ui.source_funds.bank_lines.suggest",
    "ui.source_funds.bank_lines.p2p",
    kassiber_transactions::bank_statements::P2P_STATEMENT,
    "ui.source_funds.bank_lines.accept",
    "ui.source_funds.bank_lines.reject",
    "ui.source_funds.evidence.inspect",
    "ui.diagnostics.replay_bundle.export",
    "ui.wallets.import_preview",
    "ui.wallets.inbox_preview",
    "ui.wallets.inbox_plan",
    "ui.wallets.inbox_apply",
    "ui.wallets.output_descriptor",
    "ui.wallets.read_public_export",
    kassiber_wallets::transaction_bytes::KIND,
    kassiber_wallets::labels::KIND,
    "ui.connections.exchange.preview",
    connections::CANCEL,
    "ui.connections.coinos.key_guide",
    "ui.connections.coinos.test",
    "ui.connections.coinos.discover",
    "ui.connections.coinos.create",
    "ui.sources.coverage",
    "ui.sources.attest_coverage",
    "ui.sources.groups",
    STORED_BLOCKERS,
    "ui.reports.wealth_preview",
    "ui.reports.preview_layout",
    "ui.reports.export_wealth_pdf",
    "ui.reports.export_wealth_xlsx",
    "ui.reports.export_wealth_csv",
    "ui.wallets.groups.activity",
    "ui.wallets.groups.list",
    "ui.wallets.groups.options",
    "ui.wallets.groups.save",
    "ui.wallets.groups.dissolve",
    "ui.transactions.signatures",
    "ui.transactions.signatures.verify",
    "ui.wallets.signers",
    "ui.wallets.signers.rename",
    "ui.wallets.checkpoints.list",
    "ui.wallets.checkpoints.activity",
    "ui.wallets.addresses",
    freshness::product::CHECKED_SYNC,
    "ui.wallets.checkpoints.add",
    "ui.wallets.checkpoints.remove",
    "ui.wallets.checkpoints.import",
    "ui.wallets.checkpoints.export",
    "ui.reports.key_exposure",
    "ui.reports.private_origins",
    "ui.backends.query",
    "ui.backup.checkpoints",
    "ui.backup.checkpoint_remove",
    "ui.secrets.security_key",
    "ui.wallets.checkpoints.check",
    "ui.connections.btcpay.attach",
    "ui.connections.btcpay.detach",
    live_updates::KIND,
    kassiber_wallets::message_proof::KIND,
    kassiber_wallets::payment_path::SIGNERS,
    // Reading the Wasabi on this computer (docs/reference/imports.md).
    "ui.backends.wasabi.find",
    "ui.backends.wasabi.history",
    "ui.backends.wasabi.keys",
    "ui.wallets.keys",
    "ui.wallets.add_key",
    "ui.wallets.remove_key",
    "ui.wallets.merge",
    "ui.rates.history.status",
    rates::HISTORY_FETCH,
];

/// Every kind `daemon.ready` advertises.
pub fn supported_kinds() -> Vec<&'static str> {
    let mut kinds = vec![SUPPORTED_KINDS[0]];
    kinds.extend(diagnostics::KINDS);
    kinds.extend(agent_access::KINDS);
    kinds.extend(services::kinds().filter(|k| offline::KINDS.contains(k)));
    kinds.extend(workspace_reads::OVERVIEW_KINDS);
    kinds.extend(transactions::KINDS);
    kinds.push(transactions::GRAPH_KIND);
    kinds.push(review_context::KIND);
    kinds.extend(
        reports::KINDS
            .iter()
            .copied()
            .filter(|k| k.starts_with("ui.transactions.export_")),
    );
    kinds.push("ui.transactions.ledger_template");
    kinds.extend(metadata::KINDS.iter().copied().filter(|k| {
        [
            "ui.transactions.metadata.update",
            "ui.transactions.history",
            "ui.transactions.history.revert",
            "ui.activity.history",
            "ui.activity.stale",
        ]
        .contains(k)
    }));
    kinds.extend(attachments::KINDS);
    kinds.extend(
        wallets::KINDS
            .iter()
            .copied()
            .filter(|k| ["ui.wallets.list", "ui.wallets.utxos"].contains(k)),
    );
    kinds.push("ui.privacy_hygiene.snapshot");
    kinds.push("ui.wallets.identify");
    kinds.push("ui.wallets.identify_onchain");
    kinds.push("ui.wallets.identify_onchain.cancel");
    kinds.extend(loans::KINDS);
    kinds.extend(services::kinds().filter(|k| {
        backends::KINDS.contains(k)
            && [
                "ui.backends.list",
                "ui.backends.options",
                "ui.backends.public_defaults",
                "ui.backends.core_files",
                "ui.backends.settings.list",
                "ui.backends.create",
                "ui.backends.update",
                "ui.backends.delete",
                "ui.backends.set_default",
                "ui.backends.bitcoinrpc.test",
                "ui.backends.btcpay.test",
                "ui.backends.detect_core",
                "ui.backends.electrum.test",
                "ui.backends.http.test",
                "ui.backends.lightning.test",
                "ui.backends.wasabi.find",
                "ui.backends.wasabi.history",
                "ui.backends.wasabi.keys",
                "ui.backends.query",
                "ui.backends.certificate.fetch",
                "ui.backends.certificate.trust",
            ]
            .contains(k)
    }));
    kinds.extend(reports::KINDS.iter().copied().filter(|k| {
        !k.starts_with("ui.transactions.export_")
            && !matches!(
                *k,
                "ui.reports.cross_check"
                    | "ui.exports.preview"
                    | "ui.privacy_hygiene.snapshot"
                    | "ui.reports.lightning_profitability"
                    | "ui.connections.node.snapshot"
            )
    }));
    kinds.extend(documents::KINDS);
    kinds.extend(bank_statements::kinds());
    kinds.push("ui.journals.process");
    kinds.extend(journals::KINDS);
    kinds.push(REPLAY_BUNDLE_EXPORT);
    kinds.extend(transfers::KINDS);
    kinds.extend(services::kinds().filter(|k| views::KINDS.contains(k)));
    kinds.extend(services::kinds().filter(|k| networks::KINDS.contains(k)));
    kinds.extend(services::kinds().filter(|k| *k == "ui.profiles.snapshot"));
    kinds.push(workspace_reads::ONBOARDING_KIND);
    kinds.extend(services::kinds().filter(|k| {
        profiles::KINDS.contains(k)
            && [
                "ui.profiles.settings",
                "ui.profiles.create",
                "ui.profiles.rename",
                "ui.profiles.update",
                "ui.profiles.switch",
            ]
            .contains(k)
    }));
    kinds.extend(rates::KINDS);
    kinds.push("ui.report.blockers");
    kinds.push(STORED_BLOCKERS);
    kinds.extend(transactions::AUDIT_KINDS);
    kinds.push(EVIDENCE_SUMMARY);
    kinds.push("ui.review.worklist");
    kinds.extend(review::KINDS);
    kinds.extend(&settings::KINDS[..2]);
    kinds.push(settings::RUN_KIND);
    kinds.extend(&settings::KINDS[2..]);
    kinds.push("ui.freshness.run");
    kinds.extend(freshness::product::CONTROL_KINDS);
    kinds.push(workspace_reads::HEALTH_KIND);
    kinds.push("ui.workspace.freshness.run");
    kinds.extend(services::kinds().filter(|k| workspaces::KINDS.contains(k)));
    kinds.extend(services::kinds().filter(|k| {
        profiles::KINDS.contains(k)
            && [
                "ui.profiles.reset_data",
                "ui.profiles.separate_plan",
                "ui.profiles.separate",
                "ui.profiles.delete",
            ]
            .contains(k)
    }));
    kinds.extend(projects::KINDS);
    kinds.extend(backup::KINDS);
    kinds.extend(secrets::KINDS);
    kinds.extend(workspace_reads::ACTION_KINDS);
    kinds.extend(
        wallets::KINDS
            .iter()
            .copied()
            .filter(|k| ["ui.wallets.create"].contains(k)),
    );
    kinds.push("ui.wallets.import_file");
    kinds.push("internal.document_import.stage");
    kinds.push(chat_uploads::KIND);
    kinds.push("ui.wallets.document_import.preview");
    kinds.push("ui.wallets.document_import.import");
    kinds.push("ui.wallets.import_samourai");
    kinds.push("ui.wallets.ledger_preview");
    kinds.push("ui.wallets.import_preview");
    kinds.push("ui.wallets.analyze_file");
    kinds.extend(imports::KINDS);
    kinds.extend(wallets::KINDS.iter().copied().filter(|k| {
        [
            "ui.wallets.preview_descriptor",
            "ui.wallets.read_public_export",
            "ui.wallets.output_descriptor",
        ]
        .contains(k)
    }));
    kinds.push("ui.wallets.detect_script_types");
    kinds.extend(services::kinds().filter(|k| connections::KINDS.contains(k)));
    kinds.extend(services::kinds().filter(|k| sources::KINDS.contains(k)));
    kinds.push("ui.connections.node.snapshot");
    kinds.push("ui.reports.lightning_profitability");
    kinds.extend(metadata::KINDS.iter().copied().filter(|k| {
        [
            "ui.metadata.bip329.preview",
            "ui.metadata.bip329.import",
            "ui.metadata.bip329.export",
        ]
        .contains(k)
    }));
    kinds.push("ui.exports.preview");
    kinds.push("ui.reports.cross_check");
    kinds.extend(wallets::KINDS.iter().copied().filter(|k| {
        [
            "ui.wallets.update",
            "ui.wallets.delete",
            "ui.wallets.keys",
            "ui.wallets.add_key",
            "ui.wallets.remove_key",
            "ui.wallets.merge",
        ]
        .contains(k)
    }));
    kinds.push("ui.wallets.sync");
    kinds.extend_from_slice(&SUPPORTED_KINDS[1..3]);
    kinds.push("wallets.reveal_descriptor");
    kinds.extend(ai_providers::KINDS);
    kinds.extend(ai_chat::KINDS);
    kinds.extend(
        services::kinds()
            .filter(|k| backends::KINDS.contains(k) && ["backends.reveal_token"].contains(k)),
    );
    kinds.push(SUPPORTED_KINDS[3]);
    kinds.extend(chain_analysis_reads::KINDS);
    kinds.extend(chain_analysis_ops::KINDS);
    kinds.extend(chain_analysis_ops::DATASET_KINDS);
    // Rust only: advertised after every kind Python had.
    kinds.extend(kassiber_wallets::account_groups::KINDS);
    kinds.extend(kassiber_wallets::signature_checks::KINDS);
    kinds.extend(checkpoints::KINDS);
    kinds.push("ui.wallets.addresses");
    kinds.push(kassiber_wallets::transaction_bytes::KIND);
    kinds.push(kassiber_wallets::labels::KIND);
    kinds.push(freshness::product::CHECKED_SYNC);
    kinds.push(live_updates::KIND);
    kinds.push(kassiber_wallets::message_proof::KIND);
    kinds.push(kassiber_wallets::payment_path::SIGNERS);
    kinds.extend(extensions::KINDS);
    kinds.extend(kassiber_node::KINDS);
    // Advertise in Python's order; test-only kinds Python lacks stay last.
    kinds.sort_by_key(|kind| {
        kind_order::PYTHON
            .iter()
            .position(|python| python == kind)
            .unwrap_or(usize::MAX)
    });
    #[cfg(feature = "test-kinds")]
    kinds.extend(test_kinds::KINDS);
    kinds
}

/// Serves the protocol until end of input or `daemon.shutdown`; returns the
/// exit code (1 when stdout fails).
pub fn serve(
    store: Arc<dyn BookStore>,
    config: DaemonConfig,
    input: Box<dyn Read + Send>,
    output: Box<dyn Write + Send>,
) -> i32 {
    let output = Output::new(output);
    let mut input = Input::new(spawn_reader(input));
    let mut daemon = Daemon::new(store, config, output.clone());
    let kinds = supported_kinds().into_iter().map(s).collect();
    let mut ready = success(
        "daemon.ready",
        dict([
            ("version", s(daemon.build.version)),
            ("supported_kinds", Value::List(kinds)),
        ]),
    );
    secrets::mark_challenge(&mut ready, &daemon.data_root);
    let code = match output.write(&ready) {
        Ok(()) => daemon.run(&mut input),
        Err(OutputClosed) => 1,
    };
    daemon.shutdown_resources();
    code
}

enum CheckedScope {
    Active(BookContext),
    Locked(Value),
}

/// Why handling a request stopped short of a response.
enum Failure {
    App(AppError),
    Unhandled(AppError),
    Closed,
}

impl From<AppError> for Failure {
    fn from(error: AppError) -> Self {
        Failure::App(error)
    }
}

fn report_failure(kind: &str, error: AppError) -> Failure {
    if kind == "ui.privacy_hygiene.snapshot" && error.code == "internal_error" {
        return Failure::Unhandled(error);
    }
    if matches!(
        kind,
        "ui.reports.privacy_hygiene" | "ui.reports.psbt_privacy"
    ) && error.code == "internal_error"
    {
        Failure::Unhandled(error)
    } else {
        Failure::App(error)
    }
}

/// A handler whose Python reference lets a bare exception escape answers
/// `internal_error` without the reference traceback.
fn python_exception(error: AppError) -> Failure {
    if error.code == "internal_error" {
        Failure::Unhandled(error)
    } else {
        Failure::App(error)
    }
}

impl From<BridgeError> for Failure {
    fn from(error: BridgeError) -> Self {
        match error {
            BridgeError::App(error) => Failure::App(error),
            BridgeError::Closed(_) => Failure::Closed,
        }
    }
}

impl From<OutputClosed> for Failure {
    fn from(_: OutputClosed) -> Self {
        Failure::Closed
    }
}

/// A handler's result: the terminal record (or none when it writes its own,
/// as streaming kinds do) and whether to shut down.
type Handled = Result<(Option<Value>, bool), Failure>;

/// `_error_envelope`: redacted message, hint, and details.
pub fn error_envelope(
    code: &str,
    message: &str,
    request_id: &RequestId,
    details: Option<&Value>,
    hint: Option<&str>,
    retryable: bool,
) -> Value {
    let message = redact_secret_text(message);
    let hint = hint.map(redact_secret_text);
    with_request_id(
        build_error_envelope(
            code,
            &message,
            details.map(redact_error_details),
            hint.as_deref(),
            retryable,
            None,
        ),
        request_id,
    )
}

pub(crate) fn app_error_envelope(
    error: &AppError,
    request_id: &RequestId,
    kind: Option<&str>,
) -> Value {
    let code = if error.code.is_empty() {
        "app_error"
    } else {
        &error.code
    };
    let mut envelope = error_envelope(
        code,
        &error.message,
        request_id,
        error.details.as_ref(),
        error.hint.as_deref(),
        error.retryable,
    );
    if let Some(message) = &error.message_codepoints {
        // Python's message keeps lone surrogates; the UTF-8 text escapes them.
        let mut fields = get(&envelope, "error").unwrap().clone();
        kassiber_envelope::set(
            &mut fields,
            "message",
            Value::Str(kassiber_envelope::redaction::redact_secret_py(message)),
        );
        kassiber_envelope::set(&mut envelope, "error", fields);
    }
    if error.code == "internal_error"
        && kind.is_some_and(|kind| {
            kind.starts_with("ui.source_funds.") && reports::KINDS.contains(&kind)
        })
    {
        let mut fields = get(&envelope, "error").unwrap().clone();
        kassiber_envelope::set(&mut fields, "debug", s(""));
        kassiber_envelope::set(&mut envelope, "error", fields);
    }
    envelope
}

fn request_error_envelope(error: &AppError, request: &Value) -> Value {
    let kind = get(request, "kind").and_then(|kind| match kind {
        Value::Str(kind) => kind.as_str(),
        _ => None,
    });
    app_error_envelope(error, &RequestId::or_null(request), kind)
}

pub(crate) fn unhandled_error_envelope(error: &AppError, request_id: &RequestId) -> Value {
    let mut record = app_error_envelope(error, request_id, None);
    if let Value::Dict(fields) = &mut record {
        if let Some((_, Value::Dict(fields))) =
            fields.iter_mut().find(|(k, _)| *k == "error".into())
        {
            if let Some((_, debug)) = fields.iter_mut().find(|(k, _)| *k == "debug".into()) {
                *debug = s("");
            }
        }
    }
    record
}

/// `_locked_envelope(scope, label, request_id)`.
fn locked_envelope(scope: &str, label: &str, request_id: &RequestId) -> Value {
    with_request_id(
        success(
            "auth_required",
            dict([("scope", s(scope)), ("label", s(label))]),
        ),
        request_id,
    )
}

/// A random-enough token for the ownership generation
/// (`secrets.token_hex(8)` in Python).
fn token_hex8() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u32(std::process::id());
    format!("{:016x}", hasher.finish())
}

/// A connection and owner kept for another close or release attempt.
struct Retired {
    book: Option<Box<dyn Book>>,
    owner: Option<Box<dyn ProjectOwner>>,
}

/// `DaemonContext`, for the R1 kinds.
pub(crate) struct Daemon {
    node: kassiber_node::Supervisor,
    store: Arc<dyn BookStore>,
    build: BuildInfo,
    pub(crate) output: Output,
    data_root: String,
    /// `ctx.runtime_config`: loaded at bootstrap, merged on open.
    runtime_config: RuntimeConfig,
    project_id: Option<String>,
    project_root: Option<String>,
    select_project_on_open: bool,
    freshness_requests: freshness::Requests,
    connection_reads: Vec<connections::Reading>,
    /// The price downloads assistants and agents wait for.
    assistant_prices: Vec<connections::Awaited>,
    assistant_prices_started: u64,
    book: Option<Box<dyn Book>>,
    owner: Option<Box<dyn ProjectOwner>>,
    retired: Vec<Retired>,
    ownership_generation: String,
    /// The passphrase that unlocked the book, for later background opens.
    unlocked_passphrase: Option<Secret>,
    key_registration: Option<secrets::PendingKey>,
    backup_sessions: kassiber_backup::desktop::Sessions,
    /// Chain Analysis receipts and staged sources, cleared at book boundaries.
    analysis: Arc<kassiber_wallets::analysis_index::runtime::Runtime>,
    /// The local-evidence worker (`daemon_chain_analysis_watches`).
    watch_worker: Option<watches::Thread>,
    /// Standing connections of the wallets with live updates switched on.
    live_updates: kassiber_wallets::live::Sessions,
    /// `get_log_ring()`: request lifecycle records, RAM only.
    log_ring: diagnostics::LogRing,
    /// The last `kassiber_ai::failures` record mirrored into `log_ring`.
    failure_cursor: u64,
    /// The last merged runtime backend view, kept after the book closes
    /// as Python keeps `ctx.runtime_config`.
    egress_backends: Option<Value>,
    /// Running "Verify on chain" workers, by request id.
    verifications: Arc<onboarding::Verifications>,
    /// Native-picker document grants (`DocumentImportSessions`).
    document_sessions: documents_import::Sessions,
    /// The broker lease this desktop granted agents for its open book.
    pub(crate) agent_access: agent_access::AgentAccess,
    /// `ctx.ai_discovery_cache`: RAM-only provider and model discovery.
    ai_discovery: Arc<kassiber_ai::discovery::Cache>,
    /// Running chats and the book work their workers queue.
    chats: ai_chat::Chats,
    /// Desktop review previews running on workers.
    previews: review::Previews,
    /// The export with a proof running on a worker, one at a time.
    proofs: review::Previews,
    assistant_proof: Option<review::Awaited>,
}

impl Daemon {
    fn new(store: Arc<dyn BookStore>, config: DaemonConfig, output: Output) -> Self {
        let paths = &config.bootstrap.paths;
        Daemon {
            node: Default::default(),
            store,
            build: config.build,
            output,
            data_root: paths.data_root.clone(),
            runtime_config: config.bootstrap.runtime_config.clone(),
            project_id: paths.project_id.clone(),
            project_root: paths.project_root.clone(),
            select_project_on_open: !config.bootstrap.selection_explicit,
            freshness_requests: Default::default(),
            book: None,
            owner: None,
            retired: Vec::new(),
            ownership_generation: format!("desktop-{}-{}", std::process::id(), token_hex8()),
            unlocked_passphrase: None,
            key_registration: None,
            backup_sessions: Default::default(),
            analysis: Default::default(),
            watch_worker: None,
            live_updates: Default::default(),
            log_ring: Default::default(),
            failure_cursor: kassiber_ai::failures::last_id(),
            egress_backends: None,
            verifications: Default::default(),
            document_sessions: Default::default(),
            agent_access: agent_access::AgentAccess::system(config.build),
            ai_discovery: Default::default(),
            chats: Default::default(),
            previews: Default::default(),
            proofs: Default::default(),
            assistant_proof: None,
            connection_reads: Vec::new(),
            assistant_prices: Vec::new(),
            assistant_prices_started: 0,
        }
    }

    fn write(&self, record: &Value) -> Result<(), OutputClosed> {
        self.output.write(record)
    }

    /// Mirrors this book root's new tool-failure records
    /// (`kassiber_ai::failures`) into the log ring, so the Logs page and
    /// support bundles carry them. Chat workers record on their own thread;
    /// the request loop picks the records up here.
    pub(crate) fn absorb_failures(&mut self) {
        let (records, last) = kassiber_ai::failures::after(self.failure_cursor);
        for record in records
            .iter()
            .filter(|record| record.data_root == self.data_root)
        {
            self.log_ring.append_failure(record);
        }
        self.failure_cursor = last;
    }

    fn run(&mut self, input: &mut Input) -> i32 {
        loop {
            if self.reap_freshness(false).is_err()
                || self.finish_connections(FinishRead::Poll).is_err()
            {
                return 1;
            }
            self.backup_sessions.expire();
            let _ = self.agent_access.expire();
            self.drain_chat_tasks();
            self.absorb_failures();
            let mut timeout = self.backup_sessions.remaining();
            if let Some(pending) = self.key_registration.as_ref() {
                if let Some(wait) = pending.remaining() {
                    timeout = Some(timeout.map_or(wait, |t| t.min(wait)));
                } else {
                    self.key_registration = None;
                }
            }
            // The desktop agent lease's next check, expiry or lock retry.
            let timeout = match self.agent_access.due() {
                Some(due) => {
                    let wait = due.saturating_duration_since(std::time::Instant::now());
                    Some(timeout.map_or(wait, |timeout| timeout.min(wait)))
                }
                None => timeout,
            };
            // A chat worker may wait on the request loop: poll as Python's
            // loop does (`_next_input_line(ctx, timeout=0.05)`).
            let timeout = if self.chats.busy() {
                Some(
                    timeout
                        .unwrap_or(std::time::Duration::from_millis(50))
                        .min(std::time::Duration::from_millis(50)),
                )
            } else {
                timeout
            };
            let timeout = if self.freshness_requests.polling() || !self.connection_reads.is_empty()
            {
                Some(
                    timeout
                        .unwrap_or(std::time::Duration::from_millis(25))
                        .min(std::time::Duration::from_millis(25)),
                )
            } else {
                timeout
            };
            let Some(chunk) = input.next_chunk_timeout(timeout) else {
                continue;
            };
            let line = match chunk {
                Chunk::Eof => {
                    return i32::from(self.finish_connections(FinishRead::Drain).is_err())
                }
                Chunk::Undecodable => {
                    let details = dict([("error", s("request line is not valid UTF-8"))]);
                    let record = error_envelope(
                        "invalid_json",
                        "daemon request line is not valid JSON",
                        &RequestId::Value(Value::Null),
                        Some(&details),
                        None,
                        false,
                    );
                    if self.write(&record).is_err() {
                        return 1;
                    }
                    continue;
                }
                Chunk::Text(line) => line,
            };
            if line.chars().count() > MAX_REQUEST_LINE_CHARS {
                let mut chunk = Chunk::Text(line);
                while !chunk.ends_line() {
                    chunk = input.next_chunk();
                }
                let details = dict([("max_chars", Value::from(MAX_REQUEST_LINE_CHARS))]);
                let record = error_envelope(
                    "request_too_large",
                    "daemon request line is too large",
                    &RequestId::Value(Value::Null),
                    Some(&details),
                    None,
                    false,
                );
                if self.write(&record).is_err() {
                    return 1;
                }
                // Python's loop never sees an end of input it drained here
                // and polls forever; stop instead.
                if chunk == Chunk::Eof {
                    return i32::from(self.finish_connections(FinishRead::Drain).is_err());
                }
                continue;
            }
            let raw = strip(&line);
            if raw.is_empty() {
                continue;
            }
            let request = match loads(raw) {
                Ok(request) => request,
                Err(error) => {
                    let details = dict([("error", s(error.to_string()))]);
                    let record = error_envelope(
                        "invalid_json",
                        "daemon request line is not valid JSON",
                        &RequestId::Value(Value::Null),
                        Some(&details),
                        None,
                        false,
                    );
                    if self.write(&record).is_err() {
                        return 1;
                    }
                    continue;
                }
            };
            if !matches!(request, Value::Dict(_)) {
                let details = dict([("type", s(type_name(&request)))]);
                let record = error_envelope(
                    "validation",
                    "daemon request must be a JSON object",
                    &RequestId::Value(Value::Null),
                    Some(&details),
                    None,
                    false,
                );
                if self.write(&record).is_err() {
                    return 1;
                }
                continue;
            }
            if matches!(get(&request, "kind"), Some(Value::Str(k)) if k.as_str() == Some(SECRET_STORE_CONTROL_RESPONSE_KIND))
            {
                continue;
            }
            // `_REQUEST_LOGGER`: every request except the two snapshots.
            let kind = get(&request, "kind");
            let logged =
                !matches!(kind, Some(Value::Str(k)) if diagnostics::KINDS.iter().any(|d| k.is(d)));
            let rid = diagnostics::request_key(&request);
            let started = std::time::Instant::now();
            if logged {
                self.log_ring.append(
                    "debug",
                    line!(),
                    "request started",
                    vec![("kind", diagnostics::kind_field(kind))],
                    rid.as_deref(),
                );
            }
            let outcome = catch_unwind(AssertUnwindSafe(|| self.handle(&request, input)));
            let failed = |ring: &mut diagnostics::LogRing, level: &str, line, msg: &str, extra| {
                if logged {
                    let mut fields = vec![
                        ("kind", diagnostics::kind_field(kind)),
                        ("duration_ms", diagnostics::duration_field(started)),
                    ];
                    fields.push(extra);
                    ring.append(level, line, msg, fields, rid.as_deref());
                }
            };
            let text = |value: String| dict([("type", s("text")), ("value", s(value))]);
            let (response, shutdown) = match outcome {
                Ok(Ok(handled)) => {
                    // A worker's terminal record carries the actual
                    // duration of the read and its final outcome.
                    if logged
                        && !(handled.0.is_none()
                            && matches!(kind,Some(Value::Str(k)) if k.as_str().is_some_and(connections::can_read)))
                    {
                        let mut fields = vec![
                            ("kind", diagnostics::kind_field(kind)),
                            ("duration_ms", diagnostics::duration_field(started)),
                        ];
                        if let Some(Value::Str(response_kind)) =
                            handled.0.as_ref().and_then(|r| get(r, "kind"))
                        {
                            fields.push((
                                "response_kind",
                                text(kassiber_envelope::py_str(&Value::Str(
                                    response_kind.clone(),
                                ))),
                            ));
                        }
                        self.log_ring.append(
                            "debug",
                            line!(),
                            "request finished",
                            fields,
                            rid.as_deref(),
                        );
                    }
                    handled
                }
                Ok(Err(Failure::Closed)) => return 1,
                Ok(Err(Failure::App(error))) => {
                    self.rollback();
                    let code = if error.code.is_empty() {
                        "app_error".to_owned()
                    } else {
                        error.code.clone()
                    };
                    failed(
                        &mut self.log_ring,
                        "warning",
                        line!(),
                        "request failed",
                        ("error_code", text(code)),
                    );
                    (Some(request_error_envelope(&error, &request)), false)
                }
                Ok(Err(Failure::Unhandled(error))) => {
                    self.rollback();
                    // Native code has no Python traceback; record the
                    // floored error text in its place.
                    failed(
                        &mut self.log_ring,
                        "error",
                        line!(),
                        "request crashed",
                        ("traceback", text(error.message.to_string())),
                    );
                    (
                        Some(unhandled_error_envelope(
                            &error,
                            &RequestId::or_null(&request),
                        )),
                        false,
                    )
                }
                Err(panic) => {
                    self.rollback();
                    let message = panic
                        .downcast_ref::<&str>()
                        .map(|m| (*m).to_owned())
                        .or_else(|| panic.downcast_ref::<String>().cloned())
                        .unwrap_or_else(|| "panic".to_owned());
                    failed(
                        &mut self.log_ring,
                        "error",
                        line!(),
                        "request crashed",
                        ("traceback", text(message.clone())),
                    );
                    // Not eprintln!: a closed stderr must not panic again
                    // outside catch_unwind.
                    let _ = writeln!(
                        std::io::stderr(),
                        "kassiber daemon: request handler panicked: {message}"
                    );
                    let record = error_envelope(
                        "internal_error",
                        &message,
                        &RequestId::or_null(&request),
                        None,
                        None,
                        false,
                    );
                    (Some(record), false)
                }
            };
            self.remember_egress_backends();
            if !matches!(get(&request, "kind"), Some(Value::Str(kind)) if kind.as_str().is_some_and(is_plain_read))
            {
                self.recheck_live_updates();
            }
            if let Some(response) = response {
                if self.write(&response).is_err() {
                    return 1;
                }
            }
            self.start_watch_worker();
            self.drain_chat_tasks();
            self.absorb_failures();
            if shutdown {
                return 0;
            }
        }
    }

    fn rollback(&mut self) {
        if let Some(book) = self.book.as_mut() {
            let _ = book.rollback();
        }
    }

    /// `handle_request(ctx, request, out)`.
    fn handle(&mut self, request: &Value, input: &mut Input) -> Handled {
        let request_id = RequestId::of(request);
        let kind = match get(request, "kind") {
            Some(Value::Str(kind)) if kind.code_points().next().is_some() => kind.clone(),
            _ => {
                let Value::Dict(pairs) = request else {
                    return Ok((None, false));
                };
                // JSON object keys are always strings.
                let mut keys: Vec<PyStr> = pairs
                    .iter()
                    .filter_map(|(key, _)| match key {
                        Key::Str(key) => Some(key.clone()),
                        _ => None,
                    })
                    .collect();
                keys.sort();
                let details = dict([(
                    "keys",
                    Value::List(keys.into_iter().map(Value::Str).collect()),
                )]);
                let record = error_envelope(
                    "validation",
                    "daemon request requires a non-empty string kind",
                    &request_id,
                    Some(&details),
                    None,
                    false,
                );
                return Ok((Some(record), false));
            }
        };
        #[cfg(feature = "test-kinds")]
        if let Some(handled) = test_kinds::handle(self, &kind, request, &request_id, input) {
            return handled;
        }
        let Some(kind_text) = kind.as_str().filter(|k| daemon_capability(k).is_some()) else {
            let details = dict([("kind", Value::Str(kind.clone()))]);
            let record = error_envelope(
                "unsupported_kind",
                &format!(
                    "daemon kind {} is not classified or supported",
                    repr_py(&kind)
                ),
                &request_id,
                Some(&details),
                None,
                false,
            );
            return Ok((Some(record), false));
        };
        let kind_text = kind_text.to_owned();
        if !supported_kinds().contains(&kind_text.as_str()) {
            let details = dict([("kind", s(kind_text.as_str()))]);
            let record = error_envelope(
                "not_implemented",
                &format!(
                    "daemon kind {} is not implemented in the Rust daemon yet",
                    repr_py(&kind)
                ),
                &request_id,
                Some(&details),
                None,
                false,
            );
            return Ok((Some(record), false));
        }
        let mut args = get(request, "args").cloned();
        let mut checked_scope = None;
        let guarded_undo = kind_text == "ui.transactions.history.revert"
            && args.as_ref().is_some_and(|a| {
                get(a, "require_current").is_some() || get(a, "require_current_exclusion").is_some()
            });
        if (guarded_undo
            || kassiber_wallets::signature_checks::KINDS.contains(&kind_text.as_str())
            || matches!(
                kind_text.as_str(),
                "ui.wallets.read_public_export"
                    | "ui.backends.wasabi.keys"
                    | "ui.wallets.add_key"
                    | "ui.secrets.security_key"
                    | "ui.wallets.remove_key"
                    | "ui.wallets.merge"
                    | "ui.wallets.output_descriptor"
                    | "ui.profiles.separate_plan"
                    | "ui.profiles.separate"
                    | "ui.wallets.addresses"
                    | "ui.wallets.inbox_plan"
                    | "ui.wallets.inbox_apply"
                    | "ui.reports.private_origins"
                    | kassiber_wallets::transaction_bytes::KIND
                    | kassiber_wallets::payment_path::SIGNERS
                    | kassiber_wallets::labels::KIND
                    | freshness::product::CHECKED_SYNC
                    | live_updates::KIND
            ))
            && args
                .as_ref()
                .and_then(|a| get(a, "expected_scope"))
                .is_none()
        {
            return Err(AppError::new("validation", "Expected book scope is required").into());
        }
        if matches!(
            kind_text.as_str(),
            "ui.wallets.groups.save" | "ui.wallets.groups.dissolve"
        ) && args
            .as_ref()
            .and_then(|v| get(v, "expected_scope"))
            .is_none()
        {
            return Err(AppError::new(
                "validation",
                "Wallet group edits require the expected book scope",
            )
            .into());
        }
        if let Some(supplied @ Value::Dict(pairs)) = &args {
            if pairs
                .iter()
                .any(|(key, _)| *key == Key::from("expected_scope"))
            {
                match self.resolve_expected_scope(supplied, &request_id)? {
                    CheckedScope::Locked(locked) => return Ok((Some(locked), false)),
                    CheckedScope::Active(scope) => checked_scope = Some(scope),
                }
                // Private reads recheck scope in the observer snapshot. Wallet
                // mutations also need to know that the caller bound its target.
                if !kassiber_wallets::signature_checks::KINDS.contains(&kind_text.as_str())
                    && !matches!(
                        kind_text.as_str(),
                        "ui.wallets.addresses"
                            | "ui.reports.private_origins"
                            | "ui.wallets.update"
                            | "ui.profiles.separate_plan"
                            | "ui.profiles.separate"
                            | "ui.wallets.delete"
                            | "ui.wallets.add_key"
                            | "ui.wallets.remove_key"
                            | "ui.wallets.merge"
                    )
                {
                    args = Some(Value::Dict(
                        pairs
                            .iter()
                            .filter(|(key, _)| *key != Key::from("expected_scope"))
                            .cloned()
                            .collect(),
                    ));
                }
            }
        }
        if kassiber_node::KINDS.contains(&kind_text.as_str()) {
            let payload = self.node.execute(&kind_text, args.as_ref())?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        self.backup_sessions.expire();
        if kind_text == kassiber_wallets::message_proof::KIND {
            // Reads only the three texts, so it needs no open book.
            let args = wallets::json_args(args.as_ref().unwrap_or(&Value::Null))?;
            let payload = kassiber_wallets::message_proof::execute(&args)?;
            let payload = dict([
                (
                    "address",
                    s(payload["address"].as_str().unwrap_or_default()),
                ),
                ("result", s(payload["result"].as_str().unwrap_or_default())),
            ]);
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if extensions::KINDS.contains(&kind_text.as_str()) {
            let payload = extensions::handle(&kind_text, args.as_ref())?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if diagnostics::KINDS.contains(&kind_text.as_str()) {
            let payload = if kind_text == "ui.logs.snapshot" {
                self.absorb_failures();
                diagnostics::logs(&self.log_ring, args.as_ref())?
            } else {
                self.egress_snapshot(args.as_ref())?
            };
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if agent_access::KINDS.contains(&kind_text.as_str()) {
            // A global, non-secret preference answered without opening or
            // unlocking any book. Only an explicit unlock or lock, a
            // pairing, or a refresh while the desktop's own session exists
            // contacts the operator broker.
            let store = Arc::clone(&self.store);
            let data_root = self.data_root.clone();
            let unlock_mode = move || {
                match store.effective_unlock_mode(&kassiber_runtime::store::Selection {
                    data_root: Some(data_root.clone()),
                    ..Default::default()
                }) {
                    Ok(kassiber_runtime::store::UnlockMode::Brokered) => "brokered",
                    Ok(kassiber_runtime::store::UnlockMode::Unattended) => "unattended",
                    _ => "manual",
                }
                .to_owned()
            };
            let scope = if kind_text == "ui.agent_access.unlock" {
                self.book.as_mut().and_then(|book| {
                    let context = book.context().ok()?;
                    (!context.workspace_id.is_empty() && !context.profile_id.is_empty())
                        .then_some((context.workspace_id, context.profile_id))
                })
            } else {
                None
            };
            let preference_env = if kind_text == "ui.agent_access.unlock" {
                agent_access::effective_preference_env()?
            } else {
                Vec::new()
            };
            let desktop = agent_access::Desktop {
                data_root: &self.data_root,
                book_open: self.book.is_some(),
                passphrase: self.unlocked_passphrase.as_ref().map(Secret::expose),
                unlock_mode: &unlock_mode,
                scope,
                preference_env,
            };
            let payload = self
                .agent_access
                .payload(&desktop, &kind_text, args.as_ref())?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        self.freshness_before_request(&kind_text)?;
        if kind_text == live_updates::KIND {
            return live_updates::handle(self, args.as_ref(), &request_id);
        }
        if kind_text == "ui.review.worklist" {
            // Python advertises the worklist but its direct dispatch has no
            // handler: only the AI projection reads it. Keep that refusal,
            // after the same book-open boundary every UI read crosses.
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            let details = dict([("kind", s(kind_text.as_str()))]);
            let record = error_envelope(
                "daemon_unavailable",
                &format!(
                    "daemon kind {} is not wired to real UI data yet",
                    repr_py(&kind)
                ),
                &request_id,
                Some(&details),
                Some("Add a typed daemon handler and wire the kind through the desktop and browser-bridge allowlists."),
                true,
            );
            return Ok((Some(record), false));
        }
        if kind_text == STORED_BLOCKERS {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            let payload = self.book_mut()?.report_blockers(None)?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if MAINTAINED_READS.contains(&kind_text.as_str()) {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            let auto_sync = self.book_mut()?.maintain_for_read()?;
            if kind_text == "ui.report.blockers" {
                // Python's handler ignores its arguments.
                let payload = self.book_mut()?.report_blockers(auto_sync.as_ref())?;
                return Ok((
                    Some(with_request_id(success(&kind_text, payload), &request_id)),
                    false,
                ));
            }
        }
        if freshness::product::RUN_KINDS.contains(&kind_text.as_str())
            || freshness::product::CONTROL_KINDS.contains(&kind_text.as_str())
        {
            return freshness::product::handle(self, &kind_text, args.as_ref(), &request_id);
        }
        if backup::KINDS.contains(&kind_text.as_str()) {
            return backup::handle(self, &kind_text, args.as_ref(), &request_id);
        }
        if projects::KINDS.contains(&kind_text.as_str()) {
            return self.with_prompt_interrupt(input, |daemon, cancel| {
                projects::handle(daemon, &kind_text, args.as_ref(), &request_id, cancel)
            });
        }
        if workspace_reads::handles(&kind_text) {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            let payload =
                workspace_reads::execute(self.book_mut()?.as_mut(), &kind_text, args.as_ref())?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if bank_statements::handles(&kind_text) {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            if kind_text == "ui.documents.import_statement" {
                args = bank_statements::resolve_inbox(args)?;
            }
            let payload =
                bank_statements::execute(self.book_mut()?.as_mut(), &kind_text, args.as_ref())?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if documents::KINDS.contains(&kind_text.as_str()) {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            let payload = documents::execute(self.book_mut()?.as_mut(), &kind_text, args.as_ref())?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if transactions::KINDS.contains(&kind_text.as_str())
            || kind_text == transactions::GRAPH_KIND
            || transactions::AUDIT_KINDS.contains(&kind_text.as_str())
        {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            let payload =
                transactions::execute(self.book_mut()?.as_mut(), &kind_text, args.as_ref())?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if reports::KINDS.contains(&kind_text.as_str()) {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            if let Some(args @ Value::Dict(_)) = args.as_ref() {
                let job = self
                    .proof_job(&kind_text, args)
                    .map_err(|error| report_failure(&kind_text, error))?;
                if let Some(job) = job {
                    self.proofs
                        .start(&kind_text, job, self.output.clone(), request_id.clone())?;
                    return Ok((None, false));
                }
            }
            let payload = reports::execute(self.book_mut()?.as_mut(), &kind_text, args.as_ref())
                .map_err(|error| report_failure(&kind_text, error))?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if chain_analysis_reads::KINDS.contains(&kind_text.as_str()) {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            let runtime = Arc::clone(&self.analysis);
            let payload = chain_analysis_reads::execute(
                self.book_mut()?.as_mut(),
                &runtime,
                &kind_text,
                args.as_ref(),
            )?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if metadata::KINDS.contains(&kind_text.as_str()) {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            let payload = metadata::execute(self.book_mut()?.as_mut(), &kind_text, args.as_ref())?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if chain_analysis_ops::DATASET_KINDS.contains(&kind_text.as_str()) {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            let runtime = Arc::clone(&self.analysis);
            let payload = chain_analysis_ops::execute_datasets(
                self.book_mut()?.as_mut(),
                &runtime,
                &kind_text,
                args.as_ref(),
            )?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if chain_analysis_ops::KINDS.contains(&kind_text.as_str()) {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            let payload =
                chain_analysis_ops::execute(self.book_mut()?.as_mut(), &kind_text, args.as_ref())?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if kind_text == REPLAY_BUNDLE_EXPORT {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            let empty = kassiber_envelope::dict::<&str>([]);
            let args = match args.as_ref() {
                None | Some(Value::Null) => &empty,
                Some(value @ Value::Dict(_)) => value,
                Some(_) => {
                    return Err(AppError::new("validation", "daemon args must be an object").into())
                }
            };
            // The desktop gets a managed file; it cannot name a path or another book.
            for key in ["file", "workspace", "profile"] {
                if kassiber_envelope::get(args, key).is_some() {
                    return Err(AppError::new(
                        "validation",
                        format!("{REPLAY_BUNDLE_EXPORT} does not accept argument {key}"),
                    )
                    .into());
                }
            }
            let version = self.build.version;
            let payload = self.book_mut()?.replay_bundle_export(args, version)?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if journals::KINDS.contains(&kind_text.as_str()) {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            let payload = journals::execute(self.book_mut()?.as_mut(), &kind_text, args.as_ref())?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if review::KINDS.contains(&kind_text.as_str()) {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            let unhandled = |error: AppError| match error.code.as_str() {
                "internal_error" => Failure::Unhandled(error),
                _ => Failure::App(error),
            };
            if let Some(job) =
                review::preview_job(self.book_mut()?.as_mut(), &kind_text, args.as_ref())
                    .map_err(unhandled)?
            {
                // Only the newest desktop preview is shown; one refused as
                // malformed or stale leaves the running one alone.
                self.previews.cancel();
                self.previews.start(
                    &kind_text,
                    Box::new(move |cancelled| job.run(cancelled)),
                    self.output.clone(),
                    request_id.clone(),
                )?;
                return Ok((None, false));
            }
            // A non-AppError reference failure (`internal_error`) is unhandled there too.
            let payload = review::execute(self.book_mut()?.as_mut(), &kind_text, args.as_ref())
                .map_err(|error| match error.code.as_str() {
                    "internal_error" => Failure::Unhandled(error),
                    _ => Failure::App(error),
                })?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if transfers::KINDS.contains(&kind_text.as_str()) {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            let payload = transfers::execute(self.book_mut()?.as_mut(), &kind_text, args.as_ref())?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if loans::KINDS.contains(&kind_text.as_str()) {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            let payload = if matches!(kind_text.as_str(), "ui.loans.review" | "ui.loans.apply")
                && args.as_ref().and_then(|a| get(a, "correction")).is_some()
            {
                let scope = checked_scope.as_ref().ok_or_else(|| {
                    AppError::new("validation", "Expected book scope is required")
                })?;
                loans::correction(
                    self.book_mut()?.as_mut(),
                    &kind_text,
                    args.as_ref().unwrap(),
                    scope,
                )?
            } else if kind_text == "ui.loans.list"
                && args.as_ref().and_then(|a| get(a, "overview")) == Some(&Value::Bool(true))
            {
                let scope = checked_scope.as_ref().ok_or_else(|| {
                    AppError::new("validation", "Expected book scope is required")
                })?;
                self.book_mut()?.loan_overview(scope)?
            } else {
                loans::execute(self.book_mut()?.as_mut(), &kind_text, args.as_ref())?
            };
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if matches!(
            kind_text.as_str(),
            "ui.wallets.addresses"
                | kassiber_wallets::transaction_bytes::KIND
                | kassiber_wallets::payment_path::SIGNERS
                | kassiber_wallets::labels::KIND
        ) || checkpoints::KINDS.contains(&kind_text.as_str())
        {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            let empty = dict::<&str>([]);
            let args = match args.as_ref() {
                None | Some(Value::Null) => &empty,
                Some(value @ Value::Dict(_)) => value,
                Some(value) => {
                    return Err(Failure::App(
                        AppError::new("validation", "daemon args must be an object")
                            .with_details(dict([("type", s(kassiber_envelope::type_name(value)))])),
                    ))
                }
            };
            let payload = self.book_mut()?.as_mut().service(&kind_text, args)?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if attachments::KINDS.contains(&kind_text.as_str()) {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            let payload =
                attachments::execute(self.book_mut()?.as_mut(), &kind_text, args.as_ref())?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if ai_chat::CONTROL_KINDS.contains(&kind_text.as_str()) {
            return ai_chat::control(self, &kind_text, args.as_ref(), &request_id);
        }
        if ai_chat::KINDS.contains(&kind_text.as_str()) {
            return ai_chat::handle(self, &kind_text, args.as_ref(), &request_id, input);
        }
        if ai_providers::KINDS.contains(&kind_text.as_str()) {
            return ai_providers::handle(self, &kind_text, args.as_ref(), &request_id, input);
        }
        if secrets::KINDS.contains(&kind_text.as_str()) {
            return self.with_prompt_interrupt(input, |daemon, cancel| {
                secrets::handle(daemon, &kind_text, args.as_ref(), &request_id, cancel)
            });
        }
        if rates::KINDS.contains(&kind_text.as_str()) {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            if kind_text == rates::HISTORY_FETCH {
                let response = self.connection_request(
                    &kind_text,
                    args.as_ref(),
                    request,
                    checked_scope.as_ref(),
                )?;
                return Ok((response, false));
            }
            let payload = rates::run(self.book_mut()?.as_mut(), &kind_text, args.as_ref())?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if wallets::KINDS.contains(&kind_text.as_str()) {
            return wallets::handle(self, &kind_text, args.as_ref(), &request_id);
        }
        if kind_text == review_context::KIND {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            let payload = review_context::execute(self.book_mut()?.as_mut(), args.as_ref())
                .map_err(python_exception)?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if kind_text == EVIDENCE_SUMMARY {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            let empty = dict::<&str>([]);
            let args = match args.as_ref() {
                None | Some(Value::Null) => &empty,
                Some(v @ Value::Dict(_)) => v,
                Some(v) => {
                    return Err(AppError::new("validation", "daemon args must be an object")
                        .with_details(dict([("type", s(type_name(v)))]))
                        .into())
                }
            };
            let payload = self
                .book_mut()?
                .evidence_summary(args)
                .map_err(python_exception)?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if kind_text == settings::RUN_KIND {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            let payload = settings::run(self.book_mut()?.as_mut(), args.as_ref())
                .map_err(python_exception)?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if settings::KINDS.contains(&kind_text.as_str()) {
            if let Some(locked) = self.open_lazily(&request_id)? {
                return Ok((Some(locked), false));
            }
            let payload = settings::execute(self.book_mut()?.as_mut(), &kind_text, args.as_ref())?;
            return Ok((
                Some(with_request_id(success(&kind_text, payload), &request_id)),
                false,
            ));
        }
        if documents_import::KINDS.contains(&kind_text.as_str()) {
            return documents_import::handle(self, &kind_text, args.as_ref(), &request_id);
        }
        if onboarding::KINDS.contains(&kind_text.as_str()) {
            return onboarding::handle(self, &kind_text, args.as_ref(), &request_id);
        }
        if imports::KINDS.contains(&kind_text.as_str()) {
            return imports::handle(self, &kind_text, args.as_ref(), &request_id);
        }
        match kind_text.as_str() {
            kind if crate::offline::KINDS.contains(&kind) => {
                let payload = crate::offline::execute(self.store.as_ref(), kind, args.as_ref())?;
                if kind == "ui.network.offline.set"
                    && kassiber_setup::offline::state_from_env() != Some(false)
                {
                    self.interrupt_offline_reads();
                    self.end_live_updates();
                    self.node.stop();
                }
                Ok((
                    Some(with_request_id(success(kind, payload), &request_id)),
                    false,
                ))
            }
            "daemon.shutdown" => {
                self.node.stop();
                // Running reads answer before the daemon's last record.
                self.finish_connections(FinishRead::Cancel)?;
                self.previews.stop();
                self.proofs.stop();
                Ok((
                    Some(with_request_id(
                        success("daemon.shutdown", dict::<&str>([])),
                        &request_id,
                    )),
                    true,
                ))
            }
            "daemon.lock" => {
                self.lock()?;
                let mut data = dict([("locked", Value::Bool(true))]);
                if args.as_ref().and_then(|a| get(a, "protection")) == Some(&Value::Bool(true)) {
                    // A change can have committed before a sleep-triggered lock.
                    // Read the active root after closing, never a caller-supplied path.
                    use kassiber_secrets::security_key as key;
                    let root = self.data_root.as_ref();
                    let pending = key::pending(root);
                    let rotating = pending && key::rotating(root);
                    kassiber_envelope::set(
                        &mut data,
                        "security_key",
                        Value::Bool(rotating || key::configured(root)),
                    );
                    kassiber_envelope::set(
                        &mut data,
                        "security_key_rotating",
                        Value::Bool(rotating),
                    );
                    kassiber_envelope::set(
                        &mut data,
                        "security_key_pending",
                        Value::Bool(pending && !rotating),
                    );
                }
                Ok((
                    Some(with_request_id(success("daemon.lock", data), &request_id)),
                    false,
                ))
            }
            "daemon.unlock" => self.with_prompt_interrupt(input, |daemon, cancel| {
                daemon.unlock(args.as_ref(), &request_id, cancel)
            }),
            "status" => {
                if let Some(locked) = self.open_lazily(&request_id)? {
                    return Ok((Some(locked), false));
                }
                let mut payload = self.status_payload()?;
                // Opt-in, so the default payload stays byte-identical.
                if args.as_ref().and_then(|args| get(args, "storage")) == Some(&Value::Bool(true)) {
                    let database = self.book_mut()?.status_facts()?.paths.database;
                    kassiber_envelope::set(
                        &mut payload,
                        "storage",
                        kassiber_runtime::status::storage_payload(database.as_str()),
                    );
                }
                // Opt-in for the same reason: the desktop's refresh cycle
                // compares this token before and after its reads.
                if args.as_ref().and_then(|args| get(args, "revision")) == Some(&Value::Bool(true))
                {
                    let revision = self.book_mut()?.revision()?.map_or(Value::Null, s);
                    kassiber_envelope::set(&mut payload, "revision", revision);
                }
                Ok((
                    Some(with_request_id(success("status", payload), &request_id)),
                    false,
                ))
            }
            _ => {
                if let Some(locked) = self.open_lazily(&request_id)? {
                    return Ok((Some(locked), false));
                }
                if kassiber_setup::sensitive::KINDS.contains(&kind_text.as_str()) {
                    if let Some(response) =
                        self.authorize_sensitive(&kind_text, args.as_ref(), &request_id)?
                    {
                        return Ok((Some(response), false));
                    }
                }
                if matches!(
                    kind_text.as_str(),
                    "ui.profiles.switch"
                        | "ui.profiles.create"
                        | "ui.profiles.reset_data"
                        | "ui.profiles.separate"
                        | "ui.profiles.delete"
                        | "ui.workspace.create"
                        | "ui.workspace.delete"
                        | "ui.onboarding.complete"
                ) {
                    // Desktop agent sessions are bound to one book: confirm
                    // revocation BEFORE changing book/workspace context so a
                    // failed lock never leaves an agent authorized on the old
                    // book after a switch succeeds.
                    self.agent_access.end_lease(true)?;
                    self.finish_connections(FinishRead::Cancel)?;
                    self.end_live_updates();
                }
                if kind_text == connections::CANCEL {
                    let result = self.cancel_setup_read(args.as_ref())?;
                    return Ok((
                        Some(with_request_id(success(&kind_text, result), &request_id)),
                        false,
                    ));
                }
                if connections::can_read(&kind_text) {
                    let response = self.connection_request(
                        &kind_text,
                        args.as_ref(),
                        request,
                        checked_scope.as_ref(),
                    )?;
                    return Ok((response, false));
                }
                let payload =
                    services::execute(self.book_mut()?.as_mut(), &kind_text, args.as_ref())?;
                if matches!(
                    kind_text.as_str(),
                    "ui.profiles.switch" | "ui.profiles.separate" | "ui.profiles.delete"
                ) {
                    self.analysis.clear();
                    // Document grants are bound to the book they were staged in.
                    self.document_sessions.clear();
                }
                Ok((
                    Some(with_request_id(success(&kind_text, payload), &request_id)),
                    false,
                ))
            }
        }
    }

    /// Authorization is an additional round trip on the currently owned book.
    fn authorize_sensitive(
        &mut self,
        kind: &str,
        args: Option<&Value>,
        request_id: &RequestId,
    ) -> Result<Option<Value>, Failure> {
        let empty = dict::<&str>([]);
        let args = match args {
            None | Some(Value::Null) => &empty,
            Some(v @ Value::Dict(_)) => v,
            Some(other)
                if ["backends.reveal_token", "wallets.reveal_descriptor"].contains(&kind) =>
            {
                // The Python reveal handler uses `request.get("args") or {}`
                // rather than the desktop argument coercion helper.
                if !truthy(other) {
                    &empty
                } else {
                    return Err(AppError::new(
                        "internal_error",
                        format!("'{}' object has no attribute 'get'", type_name(other)),
                    )
                    .into());
                }
            }
            Some(other) => {
                return Err(AppError::new("validation", "daemon args must be an object")
                    .with_details(dict([("type", s(type_name(other)))]))
                    .into())
            }
        };
        let context = self.book_mut()?.context()?;
        // A deletion can name a book that is not open; the store says its label.
        let profile_label = if kind == "ui.profiles.delete" {
            self.book_mut()?
                .service(kassiber_runtime::store::BOOK_LABEL, args)?
        } else {
            s(context.profile_label)
        };
        let context = dict([
            ("workspace_label", s(context.workspace_label)),
            ("profile_label", profile_label),
        ]);
        let requirement = kassiber_setup::sensitive::prepare(kind, args, &context)?;
        let auth = get(args, "auth_response");
        if self.store.database_is_encrypted(&self.data_root)? {
            let supplied = auth.and_then(|v| get(v, "passphrase_secret"));
            let Some(Value::Str(passphrase)) =
                supplied.filter(|v| matches!(v, Value::Str(t) if t.code_points().next().is_some()))
            else {
                return Ok(Some(locked_envelope(
                    requirement.scope,
                    &requirement.label,
                    request_id,
                )));
            };
            let verified = if let Some(text) = passphrase.as_str() {
                self.store.verify_passphrase(
                    &self.data_root,
                    requirement.scope,
                    &secrets::reauth(self, text)?,
                )?
            } else {
                false
            };
            if !verified {
                return Ok(Some(error_envelope(
                    "local_auth_denied",
                    "passphrase verification failed",
                    request_id,
                    None,
                    None,
                    true,
                )));
            }
        } else if auth.and_then(|v| get(v, requirement.ack_key)) != Some(&s(requirement.ack_value))
        {
            return Err(AppError::new(
                "validation",
                format!("{} requires plaintext acknowledgement", requirement.scope),
            )
            .with_hint(requirement.ack_hint)
            .into());
        }
        Ok(None)
    }

    fn check_expected_scope(
        &mut self,
        args: Option<&Value>,
        request_id: &RequestId,
    ) -> Result<Option<Value>, Failure> {
        let Some(args) = args else { return Ok(None) };
        match self.resolve_expected_scope(args, request_id)? {
            CheckedScope::Locked(locked) => Ok(Some(locked)),
            CheckedScope::Active(_) => Ok(None),
        }
    }

    /// `args.expected_scope`: refuse a request meant for another book
    /// before any handler runs. Retain the checked ids for connection setup
    /// to recheck after waiting for the writer lock.
    fn resolve_expected_scope(
        &mut self,
        args: &Value,
        request_id: &RequestId,
    ) -> Result<CheckedScope, Failure> {
        let expected = get(args, "expected_scope").cloned().unwrap_or(Value::Null);
        let field = |key: &str| match get(&expected, key) {
            Some(Value::Str(text)) => text.as_str().map(str::to_owned),
            _ => None,
        };
        let well_formed = match &expected {
            Value::Dict(pairs) => {
                let mut keys: Vec<Option<&str>> = pairs
                    .iter()
                    .map(|(key, _)| match key {
                        Key::Str(key) => key.as_str(),
                        _ => None,
                    })
                    .collect();
                keys.sort();
                keys == [Some("profile_id"), Some("workspace_id")]
                    && pairs.iter().all(|(_, value)| match value {
                        Value::Str(text) => kassiber_pytext::strip_py(text)
                            .code_points()
                            .next()
                            .is_some(),
                        _ => false,
                    })
            }
            _ => false,
        };
        if !well_formed {
            return Err(AppError::new("validation", "Expected book scope is malformed").into());
        }
        if self.book.is_none() {
            if let Some(locked) = self.open_lazily(request_id)? {
                return Ok(CheckedScope::Locked(locked));
            }
        }
        let current = self.book_mut()?.context()?;
        let expected_workspace = get(&expected, "workspace_id")
            .cloned()
            .unwrap_or(Value::Null);
        let expected_profile = get(&expected, "profile_id").cloned().unwrap_or(Value::Null);
        if s(current.workspace_id.as_str()) != expected_workspace
            || s(current.profile_id.as_str()) != expected_profile
        {
            return Err(AppError::new(
                "stale_context",
                "The active book changed before the requested input was supplied",
            )
            .retryable(true)
            .with_hint("Return to the original book and restart this input step.")
            .into());
        }
        let stale = || AppError::new("stale_context", "Requested input targets another book");
        if get(args, "workspace").is_some() || get(args, "profile").is_some() {
            let (workspace_id, profile_id) = self
                .book_mut()?
                .resolve_scope(get(args, "workspace"), get(args, "profile"))?;
            if Some(workspace_id) != field("workspace_id")
                || Some(profile_id) != field("profile_id")
            {
                return Err(stale().into());
            }
        }
        for (key, wanted) in [
            ("workspace_id", &expected_workspace),
            ("profile_id", &expected_profile),
        ] {
            if get(args, key).is_some_and(|given| given != wanted) {
                return Err(stale().into());
            }
        }
        Ok(CheckedScope::Active(current))
    }

    fn book_mut(&mut self) -> Result<&mut Box<dyn Book>, AppError> {
        self.book.as_mut().ok_or_else(|| {
            AppError::new(
                "passphrase_required",
                "database is locked; unlock the daemon before accessing your books",
            )
            .with_hint(
                "Enter the SQLCipher database passphrase to unlock the local daemon session.",
            )
        })
    }

    /// Opens a plaintext book on first use; an encrypted one answers
    /// `auth_required`.
    fn open_lazily(&mut self, request_id: &RequestId) -> Result<Option<Value>, Failure> {
        if self.book.is_some() {
            return Ok(None);
        }
        match self.open(None, false) {
            Ok(()) => Ok(None),
            Err(error) if error.code == "passphrase_required" => {
                Ok(Some(self.unlock_challenge(request_id)))
            }
            Err(error) => Err(error.into()),
        }
    }

    /// The database's own challenge, naming the data root the passphrase would open: the
    /// desktop keys its Touch ID item by that book, so it takes the daemon's word for it
    /// rather than inferring the book from its launch or the catalog.
    fn unlock_challenge(&self, request_id: &RequestId) -> Value {
        let mut challenge = with_request_id(
            success(
                "auth_required",
                dict([
                    ("scope", s(UNLOCK_SCOPE)),
                    ("label", s(UNLOCK_LABEL)),
                    ("data_root", s(self.data_root.as_str())),
                ]),
            ),
            request_id,
        );
        secrets::mark_challenge(&mut challenge, &self.data_root);
        challenge
    }

    /// `_ensure_daemon_project_owner(ctx)`.
    fn ensure_owner(&mut self) -> Result<(), AppError> {
        let project = self.store.canonical_project(&self.data_root)?;
        if let Some(owner) = &self.owner {
            if owner.project().identity != project.identity {
                return Err(AppError::new(
                    "project_owner_mismatch",
                    "the desktop daemon owns a different project",
                )
                .with_details(dict([("project", s(project.public_id.as_str()))])));
            }
            return Ok(());
        }
        self.owner = Some(self.store.acquire_ownership(
            &project,
            OwnerKind::Desktop,
            &self.ownership_generation,
        )?);
        Ok(())
    }

    /// `_release_daemon_project_owner(ctx)`.
    fn release_owner(&mut self) -> Result<(), AppError> {
        if let Some(mut owner) = self.owner.take() {
            if let Err(error) = owner.release() {
                self.retired.push(Retired {
                    book: None,
                    owner: Some(owner),
                });
                return Err(error);
            }
        }
        Ok(())
    }

    /// `_retry_retired_project_resources(ctx)`: close, then release.
    fn retry_retired(&mut self) {
        let mut remaining = Vec::new();
        for mut resource in std::mem::take(&mut self.retired) {
            if let Some(book) = resource.book.as_mut() {
                if book.close().is_err() {
                    remaining.push(resource);
                    continue;
                }
                resource.book = None;
            }
            if let Some(owner) = resource.owner.as_mut() {
                if owner.release().is_err() {
                    remaining.push(resource);
                    continue;
                }
                resource.owner = None;
            }
        }
        self.retired = remaining;
    }

    fn remember_passphrase(&mut self, passphrase: Option<&Secret>) {
        if let Some(passphrase) = passphrase {
            self.unlocked_passphrase = Some(Secret::new(passphrase.expose().to_owned()));
        }
    }

    /// `_open_daemon_connection(ctx, passphrase, require_existing_schema)`.
    fn open(
        &mut self,
        passphrase: Option<&Secret>,
        require_existing_schema: bool,
    ) -> Result<(), AppError> {
        self.retry_retired();
        if self.book.is_some() {
            self.ensure_owner()?;
            self.remember_passphrase(passphrase);
            return Ok(());
        }
        let acquired_here = self.owner.is_none();
        self.ensure_owner()?;
        let canonical = self
            .owner
            .as_ref()
            .map(|owner| owner.project().data_root.clone())
            .unwrap_or_else(|| self.data_root.clone());
        let store = Arc::clone(&self.store);
        let opened = store.open_book(
            &canonical,
            Unlock::Daemon {
                passphrase,
                require_existing_schema,
                expected_project_identity: &self
                    .owner
                    .as_ref()
                    .expect("owner acquired")
                    .project()
                    .identity,
            },
            &mut self.runtime_config,
        );
        let book = match opened {
            Ok(book) => book,
            Err(error) => {
                if acquired_here {
                    self.release_owner()?;
                }
                return Err(error);
            }
        };
        self.data_root = canonical;
        self.book = Some(book);
        if let Some(owner) = &mut self.owner {
            if let Err(error) = owner.refresh_after_open() {
                // A failed inode reservation must not leave a cached book
                // accessible on the next request. Preserve close-before-release.
                self.lock()?;
                return Err(error);
            }
        }
        if let Some(project_id) = self.project_id.clone() {
            self.store.mark_project_opened(
                &project_id,
                &self.data_root,
                self.select_project_on_open,
            )?;
        }
        self.remember_passphrase(passphrase);
        Ok(())
    }

    /// `_egress_snapshot_payload(ctx, request)`. Never opens the book.
    fn egress_snapshot(&mut self, args: Option<&Value>) -> Result<Value, AppError> {
        let root = dict([("data_root", s(self.data_root.as_str()))]);
        let inputs = match self.book.as_mut() {
            Some(book) => book.service("ui.egress.allowlist", &dict::<&str>([]))?,
            None => match &self.egress_backends {
                Some(backends) => dict([("backends", backends.clone())]),
                None => self.store.local_service("ui.egress.allowlist", &root)?,
            },
        };
        let list = |key: &str| -> Option<Vec<(String, Value, Value)>> {
            match get(&inputs, key) {
                Some(Value::List(items)) => Some(
                    items
                        .iter()
                        .filter_map(|item| match item {
                            Value::List(v) if v.len() == 3 => {
                                Some((kassiber_envelope::py_str(&v[0]), v[1].clone(), v[2].clone()))
                            }
                            _ => None,
                        })
                        .collect(),
                ),
                _ => None,
            }
        };
        let database = self.store.local_service("ui.egress.database", &root)?;
        diagnostics::egress(
            args,
            std::path::Path::new(&kassiber_envelope::py_str(&database)),
            &diagnostics::EgressInputs {
                backends: list("backends").unwrap_or_default(),
                ai_providers: list("ai_providers"),
            },
        )
    }

    /// Keep the merged backend view a later locked snapshot reports.
    fn remember_egress_backends(&mut self) {
        if let Some(book) = self.book.as_mut() {
            if let Ok(inputs) = book.service("ui.egress.allowlist", &dict::<&str>([])) {
                self.egress_backends = get(&inputs, "backends").cloned();
            }
        }
    }

    /// `_close_current_project_for_switch(ctx)`: stop workers, close the
    /// book, release ownership and forget the passphrase. Staged backup
    /// sessions survive, as in Python.
    fn close_project_for_switch(&mut self) -> Result<(), AppError> {
        // Confirm revoking the old project's desktop agent lease before
        // closing the book or switching projects.
        self.agent_access.end_lease(true)?;
        self.reap_freshness(true)?;
        self.finish_connections(FinishRead::Cancel)?;
        self.previews.stop();
        self.proofs.stop();
        if let Some(mut book) = self.book.take() {
            if let Err(error) = book.close() {
                self.book = Some(book);
                return Err(error);
            }
        }
        self.release_owner()?;
        self.key_registration = None;
        self.unlocked_passphrase = None;
        Ok(())
    }

    /// `daemon.lock`: close the book, release ownership, forget the
    /// passphrase.
    fn lock(&mut self) -> Result<(), AppError> {
        self.end_live_updates();
        // Confirm broker revocation before claiming a locked desktop session;
        // still close the local book and wipe the passphrase even if broker
        // confirmation fails so the local desktop never stays unlocked.
        let lease_result = self.agent_access.end_lease(true);
        self.finish_connections(FinishRead::Cancel)?;
        self.reap_freshness(true)?;
        self.previews.stop();
        self.proofs.stop();
        self.stop_watch_worker(true)?;
        self.analysis.clear();
        if let Some(mut book) = self.book.take() {
            if let Err(error) = book.close() {
                self.book = Some(book);
                return Err(error);
            }
        }
        self.release_owner()?;
        self.key_registration = None;
        self.unlocked_passphrase = None;
        self.backup_sessions.clear();
        self.document_sessions.clear();
        lease_result
    }

    fn with_prompt_interrupt(
        &mut self,
        input: &mut Input,
        run: impl FnOnce(&mut Self, &dyn Fn() -> bool) -> Handled,
    ) -> Handled {
        use input::PromptStop;
        let monitor = std::cell::RefCell::new((input, 0));
        let interrupted = std::cell::Cell::new(None);
        let deadline = self.agent_access.revocation_due();
        let result = run(self, &|| {
            let (input, checked) = &mut *monitor.borrow_mut();
            let stop = input.interrupt_prompt(checked).or_else(|| {
                deadline
                    .filter(|d| *d <= std::time::Instant::now())
                    .map(|_| PromptStop::ResumeLoop)
            });
            interrupted.set(stop);
            stop.is_some()
        });
        if let Some(stop) = interrupted.get() {
            // Revoke before sending any reply or processing other queued work.
            // The original lock request still receives its normal acknowledgement.
            match stop {
                PromptStop::Session => self.lock()?,
                PromptStop::Agent => self.agent_access.end_lease(true)?,
                PromptStop::ResumeLoop => self.agent_access.expire()?,
            }
            return Err(
                AppError::new("interaction_cancelled", "Security key request cancelled.").into(),
            );
        }
        result
    }

    /// `daemon.unlock`.
    fn unlock(
        &mut self,
        args: Option<&Value>,
        request_id: &RequestId,
        cancel: &dyn Fn() -> bool,
    ) -> Handled {
        let args = match args {
            None | Some(Value::Null) => dict::<&str>([]),
            Some(args @ Value::Dict(_)) => args.clone(),
            Some(other) => {
                return Err(AppError::new("validation", "daemon args must be an object")
                    .with_details(dict([("type", s(type_name(other)))]))
                    .into())
            }
        };
        // `_passphrase_from_auth`: a non-empty `auth_response.passphrase_secret`.
        // A passphrase with lone surrogates cannot be encoded for SQLCipher;
        // it is refused like a wrong one.
        let supplied =
            get(&args, "auth_response").and_then(|auth| match get(auth, "passphrase_secret") {
                Some(Value::Str(text)) if text.code_points().next().is_some() => Some(text.clone()),
                _ => None,
            });
        let require_existing_schema = get(&args, "require_existing_project").is_some_and(truthy);
        let denied = || {
            error_envelope(
                "local_auth_denied",
                "passphrase verification failed",
                request_id,
                None,
                None,
                true,
            )
        };
        if self.store.database_is_encrypted(&self.data_root)? {
            let Some(supplied) = supplied else {
                return Ok((Some(self.unlock_challenge(request_id)), false));
            };
            let Some(text) = supplied.as_str() else {
                return Ok((Some(denied()), false));
            };
            let passphrase = secrets::unlock_key(&self.data_root, text, &args, cancel)?;
            if !self
                .store
                .verify_passphrase(&self.data_root, UNLOCK_SCOPE, &passphrase)?
            {
                secrets::offer_pending_key(&self.data_root, &args)?;
                return Ok((Some(denied()), false));
            }
            if self.book.is_none() {
                match self.open(Some(&passphrase), require_existing_schema) {
                    Ok(()) => {}
                    Err(error) if error.code == "unlock_failed" => {
                        return Ok((Some(denied()), false))
                    }
                    Err(error) => return Err(error.into()),
                }
            }
        } else {
            self.open(None, require_existing_schema)?;
        }
        let status = self.status_payload()?;
        let data = dict([("unlocked", Value::Bool(true)), ("status", status)]);
        Ok((
            Some(with_request_id(success("daemon.unlock", data), request_id)),
            false,
        ))
    }

    /// `_status_payload(ctx)`.
    fn status_payload(&mut self) -> Result<Value, AppError> {
        let facts = self.book_mut()?.status_facts()?;
        if let Some(default) = self.book_mut()?.current_default_backend() {
            self.runtime_config.default_backend = Some(default);
        }
        let project = self
            .project_id
            .as_deref()
            .map(|id| (id, self.project_root.as_deref()));
        let mut status =
            daemon_status_payload(self.build.version, &facts, &self.runtime_config, project);
        if secrets::protected(self) {
            kassiber_envelope::set(&mut status, "security_key", Value::Bool(true));
            let root = self.data_root.as_ref();
            let backup = if kassiber_secrets::security_key::rotating(root) {
                kassiber_envelope::set(&mut status, "security_key_rotating", Value::Bool(true));
                self.unlocked_passphrase.as_ref().is_some_and(|session| {
                    kassiber_secrets::security_key::manager::Inventory::load(root, session.expose())
                        .is_ok_and(|keys| keys.labels.len() == 2)
                })
            } else {
                kassiber_secrets::security_key::has_backup(root)
            };
            if backup {
                kassiber_envelope::set(&mut status, "backup_key", Value::Bool(true));
            }
        }
        Ok(status)
    }

    /// The `finally` of Python's `run`: forget the passphrase, close the
    /// book, and release ownership.
    fn shutdown_resources(&mut self) {
        let _ = self.finish_connections(FinishRead::Cancel);
        self.previews.stop();
        self.proofs.stop();
        self.end_live_updates();
        let _ = self.stop_watch_worker(false);
        self.analysis.clear();
        let _ = self.agent_access.end_lease(false);
        self.backup_sessions.clear();
        self.key_registration = None;
        self.unlocked_passphrase = None;
        if self.reap_freshness(true).is_err() {
            return;
        }
        self.retry_retired();
        let book = self.book.take();
        let owner = self.owner.take();
        if book.is_some() || owner.is_some() {
            self.retired.push(Retired { book, owner });
            self.retry_retired();
        }
    }
}

mod accounts;
mod chain_analysis_ops;
mod connections;
mod context;
mod networks;
mod offline;
mod profiles;
mod projects;
mod services;
mod sources;
mod views;
mod watches;
mod workspaces;

#[cfg(test)]
mod source_funds_diagnostic_tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    };

    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<u8>>>);

    impl Write for Capture {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    struct Refusal(Arc<AtomicUsize>);

    impl Book for Refusal {
        fn reports(&mut self, _: &str, _: &Value) -> Result<Value, AppError> {
            Err(AppError::new(
                "internal_error",
                "synthetic refusal api_key=synthetic-diagnostic-secret",
            )
            .with_hint("token=synthetic-diagnostic-secret")
            .with_details(dict([("api_key", s("synthetic-diagnostic-secret"))])))
        }
        fn is_initialized(&self) -> Result<bool, AppError> {
            unreachable!()
        }
        fn context(&self) -> Result<kassiber_runtime::store::BookContext, AppError> {
            unreachable!()
        }
        fn status_facts(&self) -> Result<kassiber_runtime::store::StatusFacts, AppError> {
            unreachable!()
        }
        fn resolve_scope(
            &self,
            _: Option<&Value>,
            _: Option<&Value>,
        ) -> Result<(String, String), AppError> {
            unreachable!()
        }
        fn rollback(&mut self) -> Result<(), AppError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn close(&mut self) -> Result<(), AppError> {
            Ok(())
        }
    }

    #[test]
    fn source_funds_failure_dispatch_redacts_and_rolls_back_before_reply() {
        let store = kassiber_runtime::fake::FakeStore::new(Default::default());
        let bootstrap = store.bootstrap(&Default::default()).unwrap();
        let capture = Capture::default();
        let mut daemon = Daemon::new(
            Arc::new(store),
            DaemonConfig {
                build: BuildInfo {
                    version: "synthetic",
                    channel: None,
                    commit: None,
                },
                bootstrap,
            },
            Output::new(Box::new(capture.clone())),
        );
        let rollbacks = Arc::new(AtomicUsize::new(0));
        daemon.book = Some(Box::new(Refusal(rollbacks.clone())));
        let mut input = Input::new(spawn_reader(Box::new(std::io::Cursor::new(
            b"{\"request_id\":\"exact-id\",\"kind\":\"ui.source_funds.links.attach\",\"args\":{\"link\":\"l-z\",\"attachment_id\":\"a-a\"}}\n".to_vec()
        ))));
        assert_eq!(daemon.run(&mut input), 0);
        assert_eq!(rollbacks.load(Ordering::SeqCst), 1);
        let bytes = capture.0.lock().unwrap().clone();
        assert!(!String::from_utf8(bytes.clone())
            .unwrap()
            .contains("synthetic-diagnostic-secret"));
        let actual = loads(std::str::from_utf8(&bytes).unwrap().trim()).unwrap();
        let error = get(&actual, "error").unwrap();
        assert_eq!(get(&actual, "request_id"), Some(&s("exact-id")));
        assert_eq!(get(error, "code"), Some(&s("internal_error")));
        assert_eq!(get(error, "debug"), Some(&s("")));
        assert_eq!(
            get(error, "message"),
            Some(&s("synthetic refusal api_key=[redacted]"))
        );
    }

    #[test]
    fn source_funds_errors_preserve_non_debug_fields_and_empty_native_debug() {
        let error = AppError::new("internal_error", "synthetic refusal")
            .with_hint("retry locally")
            .with_details(dict([("field", s("allocation_amount"))]));
        for kind in reports::KINDS
            .iter()
            .filter(|kind| kind.starts_with("ui.source_funds."))
        {
            let request = dict([("request_id", s("exact-id")), ("kind", s(*kind))]);
            let mut expected = error.envelope(Some(""));
            kassiber_envelope::set(&mut expected, "request_id", s("exact-id"));
            assert_eq!(request_error_envelope(&error, &request), expected, "{kind}");
        }
    }

    #[test]
    fn source_funds_debug_never_crosses_typed_errors_or_unregistered_kinds() {
        for (kind, code) in [
            ("ui.source_funds.sources.create", "validation"),
            ("ui.source_funds.links.review", "source_funds_link_stale"),
            ("ui.source_funds.links.attach", "not_found"),
            ("ui.source_funds.recipients.create", "database_busy"),
            ("ui.source_funds.unregistered", "internal_error"),
            ("ui.wallets.create", "internal_error"),
            ("ui.reports.tax_summary", "internal_error"),
            ("ui.source_funds.preview", "not_implemented"),
        ] {
            let error = AppError::new(code, "synthetic refusal");
            let request = dict([("request_id", Value::Int(7.into())), ("kind", s(kind))]);
            assert_eq!(
                request_error_envelope(&error, &request),
                app_error_envelope(&error, &RequestId::or_null(&request), None)
            );
        }
    }
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;

    #[test]
    fn privacy_report_daemon_classifies_only_unhandled_failures() {
        for kind in [
            "ui.reports.privacy_hygiene",
            "ui.reports.psbt_privacy",
            "ui.reports.summary",
            "ui.reports.privacy_mirror",
        ] {
            for code in ["internal_error", "validation", "database_busy", "app_error"] {
                let failure = report_failure(kind, AppError::new(code, "failure"));
                assert_eq!(
                    matches!(failure, Failure::Unhandled(_)),
                    matches!(
                        kind,
                        "ui.reports.privacy_hygiene" | "ui.reports.psbt_privacy"
                    ) && code == "internal_error"
                );
            }
        }
    }
}
