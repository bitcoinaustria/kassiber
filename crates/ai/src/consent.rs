//! `AiToolConsentState` (`kassiber/daemon.py`): one chat's consent queue and
//! permission mode. The chat worker waits on a call id; `ai.tool_call.consent`
//! records the user's decision. The daemon cancels an active turn on a
//! mode change so a new mode cannot approve an old request.
//! "Allow for this chat" is remembered per tool for the whole chat
//! session, except for the once-only tools, where it is downgraded to "allow
//! once" and never remembered.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// `AI_TOOL_CONSENT_TIMEOUT_SECONDS`.
pub const CONSENT_TIMEOUT: Duration = Duration::from_secs(300);

/// The longest single wait before cancellation is checked again.
const POLL: Duration = Duration::from_millis(250);

/// `AI_TOOL_ONCE_ONLY_CONSENT`: tools whose "allow for this chat" means
/// "allow once".
pub const ONCE_ONLY_CONSENT: [&str; 17] = [
    "ui.chat_files.wallets.apply",
    "ui.chat_files.reference.apply",
    "ui.chain_analysis.acquire.apply",
    "ui.chain_analysis.datasets.import",
    "ui.chain_analysis.datasets.import.start",
    "ui.chain_analysis.sources.authorize",
    "ui.chain_analysis.sources.run",
    "ui.custody.review.apply",
    // Each import and each rollback is its own plan-bound decision.
    "ui.imports.rollback",
    "ui.journals.quarantine.resolve",
    // Changes standing egress policy: one session grant must not keep
    // re-flipping it.
    "ui.maintenance.configure",
    // A receipt, workbook and audit package share a tool name, never a grant.
    "ui.reports.export",
    "ui.review.apply",
    // A grant for notes must never extend to tax or exclusion fields.
    "ui.transactions.metadata.update",
    "ui.transfers.components.apply",
    "ui.wallets.import_attachment.apply",
    "ui.wallets.import_document.apply",
];

/// Whether a session grant for `tool` is never remembered.
pub fn once_only(tool: &str) -> bool {
    ONCE_ONLY_CONSENT.contains(&tool) || explicit_confirmation(tool)
}

/// These two disclosures share the user's decision for one answer.
pub fn book_set_read(tool: &str) -> bool {
    crate::provenance::CROSS_BOOK_TOOLS.contains(&tool)
}

/// These local wallet details require full provider access. Approval and
/// Auto also require a call-bound grant. MCP pins the book by its IDs.
pub const PRIVATE_WALLET_READS: [&str; 3] = [
    "ui.wallets.addresses",
    "ui.transactions.signatures",
    "ui.wallets.signers",
];

pub fn private_wallet_read(tool: &str) -> bool {
    PRIVATE_WALLET_READS.contains(&tool)
}

/// In Approval and Auto these calls cannot inherit a grant, including --yes.
pub fn explicit_confirmation(tool: &str) -> bool {
    tool == "ai.save_analysis"
        || tool == "ai.share_result"
        || tool == "ai.confirm_ranked_edit"
        || tool == "ai.confirm_import"
        || tool == "ai.confirm_document_reader"
        || book_set_read(tool)
        || private_wallet_read(tool)
        || matches!(
            tool,
            "ui.chat_files.wallets.apply"
                | "ui.chat_files.reference.apply"
                // Creation can upgrade the project. Replacement and dissolution
                // can remove memberships without an undo operation.
                | "ui.wallets.groups.save"
                | "ui.wallets.groups.dissolve"
                | "ui.source_funds.evidence.inspect"
                | "ui.source_funds.export"
        )
}

/// Reversibility alone says nothing about accounting consequences. New
/// tools and new metadata fields require review in Auto by default.
pub(crate) fn automatic(tool: &str, args: &kassiber_pyjson::Value) -> bool {
    use kassiber_pyjson::Value;
    match tool {
        "ui.transactions.metadata.update" => matches!(args, Value::Dict(fields)
            if fields.iter().all(|(key, _)| matches!(key,kassiber_pyjson::Key::Str(k) if matches!(k.as_str(),Some("transaction"|"note"|"tags"|"reason"))))),
        // Imports have already passed the plan, warning and interpretation checks.
        "ui.journals.process"
        | "ui.wallets.import_attachment.apply"
        | "ui.saved_views.create"
        | "ui.chain_analysis.cases.save" => true,
        _ => false,
    }
}

/// Additional operations for an unrestricted, active-book Auto turn.
/// The caller checks the live mode, recipient and network policy first.
pub(crate) fn routine_book_action(tool: &str, args: &kassiber_pyjson::Value) -> bool {
    use kassiber_envelope::get;
    use kassiber_pyjson::{Key, Value};
    match tool {
        "ui.transactions.metadata.update" => matches!(args, Value::Dict(fields)
            if fields.iter().all(|(key, _)| matches!(key,Key::Str(k) if matches!(k.as_str(),
                Some("transaction"|"note"|"tags"|"reason"|"kind"|"review_status"|"taxable"|"at_category"|"at_regime"))))),
        "ui.source_funds.evidence.inspect" => true,
        "ui.transfers.bulk_pair" => {
            get(args, "confidence").is_none()
                || get(args, "confidence") == Some(&kassiber_envelope::s("exact"))
        }
        _ => false,
    }
}

/// An explicit maintenance tool call may rebuild stale journals. In
/// if_enabled mode the book rechecks its existing report refresh permission
/// and source classes at execution. Never give the model a forced sync here.
pub(crate) fn follows_refresh_policy(tool: &str, args: &kassiber_pyjson::Value) -> bool {
    use kassiber_pyjson::{Key, Value};
    tool == "ui.maintenance.run"
        && matches!(args, Value::Dict(fields)
        if fields.is_empty() || matches!(fields.as_slice(), [(Key::Str(k), Value::Str(v))]
            if k.is("sync") && (v.is("never") || v.is("if_enabled"))))
}

/// Called only after report_export_target has validated the format and scope.
/// A managed report is a local artifact, not a reversible edit. Leave proof,
/// verification and evidence-bearing exports to a single explicit decision.
/// An omitted workbook verification flag is normalized to false by the AI
/// exporter, even though a desktop workbook defaults to a whole-book appendix.
pub(crate) fn local_report(tool: &str, args: &kassiber_pyjson::Value) -> bool {
    use kassiber_envelope::get;
    use kassiber_pyjson::Value;
    tool == "ui.reports.export"
        && matches!(get(args, "report"), Some(Value::Str(report)) if matches!(report.as_str(),
            Some("summary" | "full" | "annual" | "austrian_e1kv" | "capital_gains" | "wealth" | "exit_tax")))
        && ["proof", "verify"]
            .iter()
            .all(|key| matches!(get(args, key), None | Some(Value::Bool(false))))
}

/// `AI_PERMISSION_MODES`: who approves a consented call. `approval` asks
/// every time; `auto` allows reversible local tools and policy-bound maintenance;
/// `full_access` authorizes every available tool for this turn. An absent mode is `approval`.
pub const PERMISSION_MODES: [&str; 3] = ["approval", "auto", "full_access"];

/// `AI_SESSION_ALLOWS_MAX`: chat sessions whose "allow for this chat" the
/// registry keeps in memory.
pub const SESSION_ALLOWS_MAX: usize = 256;

/// The tools a chat session allowed, shared by its turns, under the names
/// [`remembered`] gives them.
pub type SessionAllows = Arc<Mutex<HashSet<String>>>;

/// The name an "allow for this chat" is kept under. The same tool can stay on
/// this machine in one call and use the network in the next, as an export with
/// a proof does. Allowing the first does not allow the second.
pub fn remembered(tool: &str, egresses: bool) -> String {
    if egresses {
        format!("{tool} (network)")
    } else {
        tool.to_owned()
    }
}

/// `_AI_MODE_DECISIONS`: the decision a mode records instead of a click.
fn mode_decision(mode: &str, reversible: bool, egresses: bool) -> Option<&'static str> {
    match mode {
        "full_access" => Some("mode_full_access"),
        "auto" if reversible && !egresses => Some("mode_auto"),
        _ => None,
    }
}

struct State {
    decisions: HashMap<String, String>,
    pending: HashSet<String>,
    permission_mode: String,
    /// call id → (reversible, egresses), in arrival order, for calls
    /// waiting on a decision.
    pending_risk: Vec<(String, (bool, bool))>,
}

impl State {
    // A recorded choice remains an audit fact even if execution is stopped.
    // Consume it without ever extending a grant to another turn.
    fn cancelled_decision(&mut self, call_id: &str) -> String {
        self.pending.remove(call_id);
        match self.decisions.remove(call_id).as_deref() {
            Some("allow_once" | "allow_session") => "allow_once",
            Some("deny") => "deny",
            _ => "cancelled",
        }
        .to_owned()
    }
}

/// One chat's consent state, with its permission mode.
pub struct ConsentState {
    state: Mutex<State>,
    /// "Allow for this chat": shared with the registry's entry for the chat
    /// session, so it outlives this one answer.
    allow_session: SessionAllows,
    changed: Condvar,
}

impl Default for ConsentState {
    fn default() -> Self {
        Self::new(SessionAllows::default())
    }
}

impl ConsentState {
    /// `AiToolConsentState(allow_session=...)`, in the `approval` mode.
    pub fn new(allow_session: SessionAllows) -> Self {
        ConsentState {
            state: Mutex::new(State {
                decisions: HashMap::new(),
                pending: HashSet::new(),
                permission_mode: "approval".into(),
                pending_risk: Vec::new(),
            }),
            allow_session,
            changed: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn allows(&self) -> MutexGuard<'_, HashSet<String>> {
        self.allow_session
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// The current permission mode.
    pub fn permission_mode(&self) -> String {
        self.lock().permission_mode.clone()
    }

    /// `preapproval(tool_name, reversible=..., egresses=...)`: the decision
    /// a call gets without asking, or `None` to ask.
    pub fn preapproval(
        &self,
        tool: &str,
        reversible: bool,
        egresses: bool,
    ) -> Option<&'static str> {
        let state = self.lock();
        if explicit_confirmation(tool) && state.permission_mode != "full_access" {
            return None;
        }
        if let Some(decision) = mode_decision(&state.permission_mode, reversible, egresses) {
            return Some(decision);
        }
        drop(state);
        self.has_session_allow(tool, egresses)
            .then_some("allow_session")
    }

    /// `set_permission_mode(mode)`: switch modes and return the waiting
    /// calls the new mode releases.
    pub fn set_permission_mode(&self, mode: &str) -> Vec<String> {
        let mut state = self.lock();
        state.permission_mode = mode.to_owned();
        let released = state
            .pending_risk
            .iter()
            .filter(|(call_id, (reversible, egresses))| {
                !state.decisions.contains_key(call_id)
                    && mode_decision(mode, *reversible, *egresses).is_some()
            })
            .map(|(call_id, _)| call_id.clone())
            .collect();
        self.changed.notify_all();
        released
    }

    /// How many calls wait on a decision (for tests).
    #[doc(hidden)]
    pub fn waiting(&self) -> usize {
        self.lock().pending_risk.len()
    }

    /// `expect(call_id)`: register a call before its consent record is
    /// written, so a fast decision is not lost.
    pub fn expect(&self, call_id: &str) {
        self.lock().pending.insert(call_id.to_owned());
    }

    pub(crate) fn cancel_before_card(&self, call_id: &str) -> String {
        self.lock().cancelled_decision(call_id)
    }

    /// `record(call_id, decision)`: `false` when nobody waits on the call.
    pub fn record(&self, call_id: &str, decision: &str) -> bool {
        let mut state = self.lock();
        if !state.pending.contains(call_id) {
            return false;
        }
        state
            .decisions
            .insert(call_id.to_owned(), decision.to_owned());
        self.changed.notify_all();
        true
    }

    /// `notify_cancelled()`: wake waiters so they see the cancel flag.
    pub fn notify_cancelled(&self) {
        let _state = self.lock();
        self.changed.notify_all();
    }

    /// `session_allows`: the tools allowed for the whole chat.
    pub fn session_allows(&self) -> HashSet<String> {
        self.allows().clone()
    }

    /// Whether the chat allowed such a call of `tool`.
    pub fn has_session_allow(&self, tool: &str, egresses: bool) -> bool {
        !once_only(tool) && self.allows().contains(&remembered(tool, egresses))
    }

    /// `wait(call_id=..., tool_name=..., cancel_event=..., timeout=...,
    /// reversible=..., egresses=...)`: the decision, a mode's decision when
    /// the mode switches while the call waits, `"cancelled"`, or
    /// `"consent_timeout"`.
    pub fn wait(
        &self,
        call_id: &str,
        tool: &str,
        cancelled: &AtomicBool,
        timeout: Duration,
        reversible: bool,
        egresses: bool,
    ) -> String {
        let deadline = Instant::now() + timeout;
        let mut state = self.lock();
        if self.has_session_allow(tool, egresses) {
            return "allow_session".to_owned();
        }
        state.pending.insert(call_id.to_owned());
        // Mode switches only release entries in pending_risk.
        if !explicit_confirmation(tool) {
            state
                .pending_risk
                .push((call_id.to_owned(), (reversible, egresses)));
        }
        let outcome = loop {
            if cancelled.load(Ordering::SeqCst) {
                if crate::mutate::CUSTODY_GAP_MUTATING_KINDS.contains(&tool) {
                    break state.cancelled_decision(call_id);
                }
                break "cancelled".to_owned();
            }
            if let Some(decision) = state.decisions.remove(call_id) {
                if decision == "allow_session" {
                    if once_only(tool) {
                        break "allow_once".to_owned();
                    }
                    let mut allows = self.allows();
                    allows.insert(remembered(tool, egresses));
                    // The network is the larger permission.
                    allows.insert(tool.to_owned());
                }
                break decision;
            }
            if state.permission_mode == "full_access" || !explicit_confirmation(tool) {
                if let Some(decision) = mode_decision(&state.permission_mode, reversible, egresses)
                {
                    break decision.to_owned();
                }
            }
            let now = Instant::now();
            if now >= deadline {
                break "consent_timeout".to_owned();
            }
            let wait = POLL.min(deadline - now);
            state = self
                .changed
                .wait_timeout(state, wait)
                .unwrap_or_else(|poison| poison.into_inner())
                .0;
        };
        state.pending.remove(call_id);
        state.pending_risk.retain(|(id, _)| id != call_id);
        state.decisions.remove(call_id);
        outcome
    }
}

#[test]
fn routine_reports_exclude_proofs_verification_and_evidence() {
    let automatic =
        |args| local_report("ui.reports.export", &kassiber_pytext::loads(args).unwrap());
    assert!(automatic(r#"{"report":"full","format":"pdf"}"#));
    for args in [
        r#"{"report":"full","format":"pdf","proof":true}"#,
        r#"{"report":"full","format":"xlsx","verify":true}"#,
        r#"{"report":"audit_package","format":"package"}"#,
        r#"{"report":"transaction_confirmation","format":"pdf"}"#,
        r#"{"report":"unknown"}"#,
    ] {
        assert!(!automatic(args));
    }
}

#[test]
fn sensitive_tools_only_inherit_full_access() {
    for name in [
        "ui.profiles.snapshot",
        "ui.workspace.overview.snapshot",
        "ui.source_funds.evidence.inspect",
        "ui.wallets.addresses",
        "ui.transactions.signatures",
        "ui.wallets.signers",
        "ui.wallets.groups.save",
        "ui.wallets.groups.dissolve",
        "ui.chat_files.wallets.apply",
        "ui.chat_files.reference.apply",
    ] {
        assert!(once_only(name));
        assert!(crate::catalog::get_tool(name).unwrap().requires_consent());
        let state = ConsentState::default();
        state.allows().insert(name.into());
        for mode in PERMISSION_MODES {
            state.set_permission_mode(mode);
            let full = mode == "full_access";
            assert_eq!(
                state.preapproval(name, true, false),
                full.then_some("mode_full_access")
            );
            assert_eq!(
                state.wait(
                    "call",
                    name,
                    &AtomicBool::new(false),
                    Duration::ZERO,
                    true,
                    false
                ),
                if full {
                    "mode_full_access"
                } else {
                    "consent_timeout"
                }
            );
            state.expect("call");
            assert!(state.record("call", "allow_once"));
            assert_eq!(
                state.wait(
                    "call",
                    name,
                    &AtomicBool::new(false),
                    Duration::ZERO,
                    true,
                    false
                ),
                "allow_once"
            );
        }
    }
}

#[cfg(test)]
mod policy_tests {
    use super::*;
    use kassiber_envelope::{dict, s};
    #[test]
    fn auto_book_limits_classification_and_matching() {
        let metadata = "ui.transactions.metadata.update";
        let bulk = "ui.transfers.bulk_pair";
        assert!(routine_book_action(
            metadata,
            &dict([("transaction", s("id")), ("kind", s("income"))])
        ));
        for key in ["excluded", "unknown", "fiat_rate"] {
            assert!(!routine_book_action(
                metadata,
                &dict([("transaction", s("id")), (key, s("x"))])
            ));
        }
        assert!(routine_book_action(bulk, &dict::<&str>([])));
        assert!(routine_book_action(
            bulk,
            &dict([("confidence", s("exact"))])
        ));
        assert!(!routine_book_action(
            bulk,
            &dict([("confidence", s("strong"))])
        ));
        for name in [
            "ui.transfers.pair",
            "ui.transfers.unpair",
            "ui.imports.rollback",
            "ui.maintenance.configure",
            "ui.wallets.sync",
            "ui.wallets.signers",
            "ui.profiles.snapshot",
        ] {
            assert!(!routine_book_action(name, &dict::<&str>([])));
        }
    }

    #[test]
    fn auto_checks_all_fields_and_fails_closed_for_new_effects() {
        let tool = "ui.transactions.metadata.update";
        let simple = dict([("transaction", s("id")), ("note", s("new"))]);
        assert!(automatic(tool, &simple));
        for key in [
            "kind",
            "taxable",
            "excluded",
            "fiat_rate",
            "review_status",
            "future_field",
        ] {
            let mut mixed = simple.clone();
            kassiber_envelope::set(&mut mixed, key, s("new"));
            assert!(!automatic(tool, &mixed));
        }
        for tool in [
            "ui.custody.review.apply",
            "ui.transfers.pair",
            "ui.journals.quarantine.resolve",
            "ui.loans.mark",
        ] {
            assert!(!automatic(tool, &simple));
        }
    }
}
