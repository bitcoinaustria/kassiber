//! The `ai.chat` stream reducers of `daemon/stream.ts`, as pure functions: each progress record
//! (`ai.chat.status`, `.delta`, `.tool_call`, `.tool_result`, `.tool_consent_required`) updates the running assistant message. Tool cards are updates keyed by `call_id`: the same call shows
//! up before its approval and again when it starts running. A status label is a loading hint,
//! never reasoning. The daemon splits inline reasoning into ordered `delta.reasoning` records.
//!
//! The reducers also record the order things arrive in (`Msg::flow`): a reasoning round where
//! its first text starts, a run of answer text, a tool call. The work timeline draws from it
//! (`thread::message::work_log`), so text a reply writes before it goes on working stays where
//! it was said, and what the reply is doing now is the last thing in it.

use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

use super::model::{Consent, Flow, Msg, MsgStatus, ThinkingSegment, ToolCall, ToolStatus};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// `makeId`: unique within the app run.
pub fn make_id(prefix: &str) -> String {
    format!("{prefix}-{}", NEXT_ID.fetch_add(1, Ordering::Relaxed))
}

/// `AI_CHAT_NOTICE_PHASES`: status phases that describe the answer rather than progress.
pub const NOTICE_PHASES: [&str; 1] = ["reasoning_effort_unavailable"];

/// `AI_TOOL_ONCE_ONLY_CONSENT`.
const ONCE_ONLY: [&str; 13] = [
    "ui.wallets.addresses",
    "ui.transactions.signatures",
    "ui.wallets.signers",
    "ui.wallets.groups.save",
    "ui.wallets.groups.dissolve",
    "ui.journals.quarantine.resolve",
    "ui.transfers.components.apply",
    "ui.review.apply",
    "ui.wallets.import_attachment.apply",
    "ui.wallets.import_document.apply",
    "ui.imports.rollback",
    "ui.reports.export",
    "ui.source_funds.export",
];

const APPROVALS: [&str; 5] = ["required", "auto", "full_access", "session", "not_needed"];

pub fn book_set_read(name: &str) -> bool {
    matches!(
        name,
        "ui.profiles.snapshot" | "ui.workspace.overview.snapshot"
    )
}

/// `aiChatNotices`: the recognised notices in `v`, once each, in the canonical order.
pub fn notices(v: &Value) -> Vec<String> {
    let Some(list) = v.as_array() else {
        return vec![];
    };
    NOTICE_PHASES
        .iter()
        .filter(|p| list.iter().any(|x| x.as_str() == Some(p)))
        .map(|p| p.to_string())
        .collect()
}

/// `aiChatStatusLabel`.
pub fn status_label(data: &Value) -> String {
    if data["phase"] == "reading_credential" {
        return crate::i18n::t(if cfg!(target_os = "macos") {
            "assistant:message.readingKeychain"
        } else {
            "assistant:message.readingKey"
        });
    }
    if let Some(l) = data["label"]
        .as_str()
        .map(str::trim)
        .filter(|l| !l.is_empty())
    {
        return l.to_owned();
    }
    match data["phase"].as_str() {
        Some("preparing") => "Preparing chat",
        Some("connecting") => "Connecting",
        Some("waiting_for_model") => "Loading model",
        Some("thinking") => "Thinking",
        _ => "Generating",
    }
    .to_owned()
}

/// `beginThinkingSegment`: a fresh pane for the next provider round, unless the current one is
/// still empty and owns no tool calls.
pub fn begin_segment(m: &mut Msg) {
    if let Some(last) = m.thinking_segments.last() {
        let has_tools = m
            .tool_calls
            .iter()
            .any(|c| c.segment_id.as_deref() == Some(last.id.as_str()));
        if last.content.is_empty() && !has_tools {
            return;
        }
    }
    push_segment(m, String::new());
}

fn push_segment(m: &mut Msg, content: String) {
    let id = make_id("seg");
    m.flow.push(Flow::Seg(id.clone()));
    m.thinking_segments.push(ThinkingSegment { id, content });
}

fn active_segment(m: &Msg) -> Option<String> {
    m.thinking_segments.last().map(|s| s.id.clone())
}

/// Reasoning text for the current round. Reasoning that resumes after text or a tool call is a
/// round of its own, so the flow stays in the order things arrived; a round opened empty (a
/// status record) starts where its first text does.
pub fn append_thinking(m: &mut Msg, add: &str) {
    if add.is_empty() {
        return;
    }
    let Some(last) = m.thinking_segments.last_mut() else {
        return push_segment(m, add.to_owned());
    };
    let here = Flow::Seg(last.id.clone());
    if m.flow.last() == Some(&here) {
        last.content.push_str(add);
    } else if last.content.is_empty() {
        last.content.push_str(add);
        m.flow.retain(|f| *f != here);
        m.flow.push(here);
    } else {
        push_segment(m, add.to_owned());
    }
}

/// Keep display breaks in the flow. The daemon matches the exact answer bytes on continuation.
pub fn append_text(m: &mut Msg, add: &str) {
    if add.is_empty() {
        return;
    }
    let start = m.content.len();
    m.content.push_str(add);
    if let Some(Flow::Text(_, end)) = m.flow.last_mut()
        && *end == start
    {
        *end = m.content.len();
    } else {
        m.flow.push(Flow::Text(start, m.content.len()));
    }
}

fn tool_result_status(data: &Value) -> ToolStatus {
    if data["ok"].as_bool() == Some(true) {
        return ToolStatus::Done;
    }
    match data["reason"].as_str() {
        Some("tool_not_allowed" | "user_denied" | "consent_timeout" | "cancelled") => {
            ToolStatus::Denied
        }
        _ => ToolStatus::Error,
    }
}

fn upsert(m: &mut Msg, next: ToolCall, keep_approval: bool) {
    match m.tool_calls.iter_mut().find(|c| c.call_id == next.call_id) {
        Some(c) => {
            let approval = if keep_approval && next.approval.is_none() {
                c.approval.clone()
            } else {
                next.approval.clone()
            };
            let (result, reason, preview) =
                (c.result.take(), c.reason.take(), c.review_preview.take());
            *c = next;
            c.approval = approval;
            // `{ ...toolCall, ...nextToolCall }`: what the new record does not name stays.
            if c.result.is_none() {
                c.result = result;
            }
            if c.reason.is_none() {
                c.reason = reason;
            }
            if c.review_preview.is_none() {
                c.review_preview = preview;
            }
        }
        None => {
            m.flow.push(Flow::Call(next.call_id.clone()));
            m.tool_calls.push(next);
        }
    }
}

/// `applyAiChatStreamRecordToMessage`.
pub fn apply_record(m: &mut Msg, record: &Value, aborted: bool) {
    if aborted {
        return;
    }
    let d = &record["data"];
    match record["kind"].as_str() {
        Some("ai.chat.delta") => {
            let content = d["delta"]["content"].as_str().unwrap_or("");
            let reasoning = d["delta"]["reasoning"].as_str().unwrap_or("");
            if content.is_empty() && reasoning.is_empty() {
                return;
            }
            m.status = MsgStatus::Streaming;
            if content.is_empty() {
                m.activity_label = Some("Thinking".into());
            }
            append_thinking(m, reasoning);
            append_text(m, content);
        }
        Some("ai.chat.status") => {
            let phase = d["phase"].as_str().unwrap_or("");
            if phase == "fast_mode_unavailable" {
                return;
            }
            if NOTICE_PHASES.contains(&phase) {
                if !m.notices.iter().any(|n| n == phase) {
                    m.notices.push(phase.to_owned());
                }
                return;
            }
            if phase == "waiting_for_model" || phase == "thinking" {
                begin_segment(m);
            }
            m.status = MsgStatus::Streaming;
            m.activity_label = Some(status_label(d));
        }
        Some("ai.chat.tool_call") => {
            let (Some(id), Some(name)) = (d["call_id"].as_str(), d["name"].as_str()) else {
                return;
            };
            let needs = d["needs_consent"].as_bool().unwrap_or(false);
            let approval = d["approval"]
                .as_str()
                .filter(|a| APPROVALS.contains(a))
                .map(str::to_owned);
            let call = ToolCall {
                call_id: id.to_owned(),
                name: name.to_owned(),
                arguments: if d["arguments"].is_object() {
                    d["arguments"].clone()
                } else {
                    json!({})
                },
                kind_class: d["kind_class"].as_str().unwrap_or("unknown").to_owned(),
                needs_consent: needs,
                status: if needs {
                    ToolStatus::Pending
                } else {
                    ToolStatus::Running
                },
                approval,
                result: None,
                reason: None,
                review_preview: None,
                segment_id: active_segment(m),
            };
            m.status = MsgStatus::Streaming;
            upsert(m, call, true);
        }
        Some("ai.chat.tool_result") => {
            let Some(id) = d["call_id"].as_str() else {
                return;
            };
            let status = tool_result_status(d);
            let result = if !d["envelope"].is_null() {
                d["envelope"].clone()
            } else if !d["message"].is_null() {
                d["message"].clone()
            } else {
                Value::Null
            };
            let reason = d["reason"].as_str().map(str::to_owned);
            m.status = MsgStatus::Streaming;
            match m.tool_calls.iter_mut().find(|c| c.call_id == id) {
                Some(c) => {
                    c.status = status;
                    c.result = Some(result);
                    c.reason = reason;
                }
                None => {
                    let segment_id = active_segment(m);
                    m.flow.push(Flow::Call(id.to_owned()));
                    m.tool_calls.push(ToolCall {
                        call_id: id.to_owned(),
                        name: "Tool".into(),
                        arguments: json!({}),
                        kind_class: "unknown".into(),
                        needs_consent: false,
                        status,
                        approval: None,
                        result: Some(result),
                        reason,
                        review_preview: None,
                        segment_id,
                    });
                }
            }
        }
        Some("ai.chat.tool_consent_required") => {
            let (Some(id), Some(name)) = (d["call_id"].as_str(), d["name"].as_str()) else {
                return;
            };
            let call = ToolCall {
                call_id: id.to_owned(),
                name: name.to_owned(),
                arguments: if d["arguments_preview"].is_object() {
                    d["arguments_preview"].clone()
                } else {
                    json!({})
                },
                kind_class: "mutating".into(),
                needs_consent: true,
                status: ToolStatus::AwaitingConsent,
                approval: Some("required".into()),
                result: None,
                reason: None,
                review_preview: (!d["review_preview"].is_null())
                    .then(|| d["review_preview"].clone()),
                segment_id: active_segment(m),
            };
            m.status = MsgStatus::Streaming;
            upsert(m, call, false);
        }
        _ => {}
    }
}

/// `buildAiToolConsentRequest`.
pub fn consent_request(d: &Value) -> Option<Consent> {
    let id = d["call_id"].as_str()?;
    let name = d["name"].as_str()?;
    Some(Consent {
        call_id: id.to_owned(),
        name: name.to_owned(),
        summary: d["summary"].as_str().unwrap_or(name).to_owned(),
        arguments_preview: if d["arguments_preview"].is_object() {
            d["arguments_preview"].clone()
        } else {
            json!({})
        },
        review_preview: (!d["review_preview"].is_null()).then(|| d["review_preview"].clone()),
        reversible: d["reversible"].as_bool() == Some(true),
        egresses: d["egresses"].as_bool() == Some(true),
        can_allow_session: name != "ai.share_result"
            && d["can_allow_session"].as_bool() != Some(false)
            && !book_set_read(name)
            && !ONCE_ONLY.contains(&name),
    })
}

/// The call that left its approval with this record: a result, or released to run.
pub fn settled_call(record: &Value) -> Option<&str> {
    let d = &record["data"];
    match record["kind"].as_str() {
        Some("ai.chat.tool_result") => d["call_id"].as_str(),
        Some("ai.chat.tool_call") if d["needs_consent"].as_bool() != Some(true) => {
            d["call_id"].as_str()
        }
        _ => None,
    }
}

/// `applyToolConsentResponseToMessage`.
pub fn apply_consent_response(
    m: &mut Msg,
    call_id: &str,
    decision: &str,
    recorded: bool,
    reason: Option<&str>,
) {
    for c in m.tool_calls.iter_mut().filter(|c| c.call_id == call_id) {
        // The worker can finish before the daemon acknowledges the click.
        // Its final result outranks a late acknowledgement or a late error.
        if matches!(
            c.status,
            ToolStatus::Done | ToolStatus::Denied | ToolStatus::Error
        ) {
            continue;
        }
        c.status = match (recorded, decision) {
            (true, "deny") => ToolStatus::Denied,
            (true, _) => ToolStatus::Running,
            (false, _) => ToolStatus::Error,
        };
        if recorded {
            if decision == "deny" {
                c.reason = Some("user_denied".into());
            }
        } else {
            c.reason = Some(reason.unwrap_or("not_found").to_owned());
        }
    }
}

/// Stop drops late stream records, so settle any unanswered card here.
/// A tool already released to run might still have committed a change.
pub fn cancel_pending_consents(m: &mut Msg) {
    for call in &mut m.tool_calls {
        if call.status == ToolStatus::AwaitingConsent
            || (call.status == ToolStatus::Pending && call.needs_consent)
        {
            call.status = ToolStatus::Denied;
            call.reason = Some("cancelled".into());
        }
    }
}

/// `completedAiMutationKind`: a mutating call that finished successfully, once.
pub fn completed_mutation(
    observed: &mut std::collections::HashMap<String, (String, String)>,
    record: &Value,
) -> Option<String> {
    let d = &record["data"];
    match record["kind"].as_str() {
        Some("ai.chat.tool_call") => {
            if let (Some(id), Some(name)) = (d["call_id"].as_str(), d["name"].as_str()) {
                observed.insert(
                    id.to_owned(),
                    (
                        name.to_owned(),
                        d["kind_class"].as_str().unwrap_or("unknown").to_owned(),
                    ),
                );
            }
            None
        }
        Some("ai.chat.tool_result") => {
            let id = d["call_id"].as_str()?;
            let seen = observed.remove(id);
            (d["ok"].as_bool() == Some(true))
                .then_some(seen)
                .flatten()
                .filter(|(_, k)| k == "mutating")
                .map(|(n, _)| n)
        }
        _ => None,
    }
}

/// `terminalAiChatStatus`.
pub fn terminal_status(finish_reason: Option<&str>, aborted: bool) -> MsgStatus {
    if aborted || finish_reason == Some("cancelled") {
        MsgStatus::Cancelled
    } else if finish_reason == Some("error") {
        MsgStatus::Error
    } else {
        MsgStatus::Done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::model::Role;

    fn rec(kind: &str, data: Value) -> Value {
        json!({"kind": kind, "data": data, "request_id": "r"})
    }

    fn fresh() -> Msg {
        let mut m = Msg::new("a", Role::Assistant, "");
        m.status = MsgStatus::Pending;
        m
    }

    #[test]
    fn deltas_split_content_and_reasoning() {
        let mut m = fresh();
        apply_record(
            &mut m,
            &rec(
                "ai.chat.status",
                json!({"phase": "waiting_for_model", "label": "Thinking"}),
            ),
            false,
        );
        apply_record(
            &mut m,
            &rec(
                "ai.chat.delta",
                json!({"delta": {"reasoning": "Let me see."}}),
            ),
            false,
        );
        apply_record(
            &mut m,
            &rec(
                "ai.chat.delta",
                json!({"delta": {"reasoning": "more", "content": "Answer"}}),
            ),
            false,
        );
        assert_eq!(m.content, "Answer");
        assert_eq!(m.thinking_segments.len(), 1);
        assert_eq!(m.thinking_segments[0].content, "Let me see.more");
        assert_eq!(m.status, MsgStatus::Streaming);
        // In the order it arrived: the round's reasoning, then the text.
        let seg = m.thinking_segments[0].id.clone();
        assert_eq!(m.flow, vec![Flow::Seg(seg), Flow::Text(0, 6)]);
    }

    fn text(t: &str) -> Value {
        rec("ai.chat.delta", json!({"delta": {"content": t}}))
    }

    fn reasoning(t: &str) -> Value {
        rec("ai.chat.delta", json!({"delta": {"reasoning": t}}))
    }

    fn call(id: &str) -> Value {
        rec(
            "ai.chat.tool_call",
            json!({"call_id": id, "name": "ui.overview.snapshot", "kind_class": "read_only"}),
        )
    }

    /// Text after a call starts a separate run. Later records for that call leave it in place.
    #[test]
    fn the_flow_records_text_runs_and_calls_in_order() {
        let mut m = fresh();
        for r in [text("Let me "), text("check."), call("c1")] {
            apply_record(&mut m, &r, false);
        }
        apply_record(
            &mut m,
            &rec("ai.chat.tool_result", json!({"call_id": "c1", "ok": true})),
            false,
        );
        for r in [text("Two"), text(" transfers.")] {
            apply_record(&mut m, &r, false);
        }
        assert_eq!(m.content, "Let me check.Two transfers.");
        assert_eq!(
            m.flow,
            vec![
                Flow::Text(0, 13),
                Flow::Call("c1".into()),
                Flow::Text(13, 27)
            ]
        );
        assert_eq!(&m.content[13..27], "Two transfers.");
        // Preserve the provider's own newline.
        let mut m = fresh();
        for r in [text("One.\n"), call("c1"), text("Two.")] {
            apply_record(&mut m, &r, false);
        }
        assert_eq!(m.content, "One.\nTwo.");
        // A result for a call the stream never announced is recorded where it arrived.
        apply_record(
            &mut m,
            &rec("ai.chat.tool_result", json!({"call_id": "c9", "ok": true})),
            false,
        );
        assert_eq!(m.flow.last(), Some(&Flow::Call("c9".into())));
    }

    /// Reasoning stays in the order it arrived: what resumes after text or a call is a round of
    /// its own, and a round a status record opened empty starts where its first text does.
    #[test]
    fn reasoning_keeps_its_place_in_the_flow() {
        let mut m = fresh();
        let status = rec("ai.chat.status", json!({"phase": "waiting_for_model"}));
        for r in [
            status.clone(),
            text("First."),
            reasoning("Hm."),
            reasoning(" More."),
        ] {
            apply_record(&mut m, &r, false);
        }
        // The round opened before the text, but its reasoning came after it.
        assert_eq!(m.thinking_segments.len(), 1);
        let s1 = m.thinking_segments[0].id.clone();
        assert_eq!(m.thinking_segments[0].content, "Hm. More.");
        assert_eq!(m.flow, vec![Flow::Text(0, 6), Flow::Seg(s1.clone())]);
        // Reasoning after a call, with no status record between: a new round.
        for r in [call("c1"), reasoning("Next.")] {
            apply_record(&mut m, &r, false);
        }
        assert_eq!(m.thinking_segments.len(), 2);
        let s2 = m.thinking_segments[1].id.clone();
        assert_eq!(m.thinking_segments[1].content, "Next.");
        assert_eq!(
            m.flow,
            vec![
                Flow::Text(0, 6),
                Flow::Seg(s1),
                Flow::Call("c1".into()),
                Flow::Seg(s2)
            ]
        );
    }

    #[test]
    fn a_status_label_is_a_hint_never_reasoning() {
        let mut m = fresh();
        apply_record(
            &mut m,
            &rec("ai.chat.status", json!({"phase": "connecting"})),
            false,
        );
        assert_eq!(m.activity_label.as_deref(), Some("Connecting"));
        assert!(m.thinking_segments.iter().all(|s| s.content.is_empty()));
        apply_record(
            &mut m,
            &rec("ai.chat.status", json!({"phase": "fast_mode_unavailable"})),
            false,
        );
        assert!(m.notices.is_empty());
        assert_eq!(
            notices(&json!([
                "fast_mode_unavailable",
                "reasoning_effort_unavailable"
            ])),
            ["reasoning_effort_unavailable"]
        );
        assert_eq!(m.activity_label.as_deref(), Some("Connecting"));
    }

    #[test]
    fn a_consent_gated_call_is_one_card_keyed_by_call_id() {
        let mut m = fresh();
        let call = json!({"call_id": "c1", "name": "ui.transactions.metadata.update", "arguments": {"note": "x"}, "kind_class": "mutating", "needs_consent": true, "approval": "required"});
        apply_record(&mut m, &rec("ai.chat.tool_call", call.clone()), false);
        assert_eq!(m.tool_calls[0].status, ToolStatus::Pending);
        apply_record(
            &mut m,
            &rec(
                "ai.chat.tool_consent_required",
                json!({"call_id": "c1", "name": "ui.transactions.metadata.update", "arguments_preview": {"note": "x"}}),
            ),
            false,
        );
        assert_eq!(m.tool_calls[0].status, ToolStatus::AwaitingConsent);
        let mut running = call;
        running["needs_consent"] = json!(false);
        running.as_object_mut().unwrap().remove("approval");
        apply_record(&mut m, &rec("ai.chat.tool_call", running), false);
        assert_eq!(m.tool_calls.len(), 1);
        assert_eq!(m.tool_calls[0].status, ToolStatus::Running);
        // An older daemon's record without `approval` keeps what the earlier one said.
        assert_eq!(m.tool_calls[0].approval.as_deref(), Some("required"));
        apply_record(
            &mut m,
            &rec(
                "ai.chat.tool_result",
                json!({"call_id": "c1", "ok": true, "envelope": {"kind": "k"}}),
            ),
            false,
        );
        assert_eq!(m.tool_calls[0].status, ToolStatus::Done);
        assert_eq!(m.tool_calls.len(), 1);
    }

    #[test]
    fn aborted_records_are_ignored() {
        let mut m = fresh();
        apply_record(
            &mut m,
            &rec("ai.chat.delta", json!({"delta": {"content": "late"}})),
            true,
        );
        assert!(m.content.is_empty());
    }

    #[test]
    fn account_group_approvals_describe_the_selected_change_in_both_languages() {
        use crate::i18n::{Lang, lang, set_lang, t};
        let previous = lang();
        let mut card = consent_request(&json!({
            "call_id": "group", "name": "ui.wallets.groups.save", "arguments_preview": {}
        }))
        .unwrap();
        for locale in [Lang::De, Lang::En] {
            set_lang(locale);
            card.name = "ui.wallets.groups.save".into();
            card.arguments_preview = json!({});
            let warning = card.display_summary();
            assert!(warning.contains("Rust") && warning.contains("Python"));
            card.arguments_preview = json!({"group":"g"});
            assert_eq!(
                card.display_summary(),
                t("connections:accountGroups.replaceSummary")
            );
            card.name = "ui.wallets.groups.dissolve".into();
            assert_eq!(
                card.display_summary(),
                t("connections:accountGroups.dissolveSummary")
            );
        }
        set_lang(previous);
    }

    #[test]
    fn address_approval_identifies_the_range_and_recipient_in_both_languages() {
        use crate::i18n::{Lang, lang, set_lang, t};
        let previous = lang();
        for locale in [Lang::De, Lang::En] {
            set_lang(locale);
            for (branch, count, label) in [
                (0, 1, "connections:explorer.deposit"),
                (1, 12, "connections:explorer.change"),
            ] {
                let card = consent_request(&json!({
                    "call_id": "addresses", "name": "ui.wallets.addresses",
                    "arguments_preview": {"wallet": "cold", "branch": branch, "index": 87, "count": count, "provider": "Cloud-7"},
                    "can_allow_session": true
                }))
                .unwrap();
                assert!(!card.can_allow_session);
                let summary = card.display_summary();
                assert!(summary.contains("cold") && summary.contains(&t(label)));
                assert!(summary.contains("87") && summary.contains(&count.to_string()));
                assert!(summary.contains("Cloud-7"));
            }
        }
        set_lang(previous);
    }

    #[test]
    fn signer_approval_names_the_target_and_recipient_in_both_languages() {
        use crate::i18n::{Lang, lang, set_lang};
        let previous = lang();
        for locale in [Lang::De, Lang::En] {
            set_lang(locale);
            for (name, field) in [
                ("ui.transactions.signatures", "transaction"),
                ("ui.wallets.signers", "wallet"),
            ] {
                let card = consent_request(&json!({
                    "call_id": "signers", "name": name, "summary": "raw",
                    "arguments_preview": {field: "target-7", "provider": "Cloud-7", "local_calculation": true, "label": "W1 = Reserve"}, "egresses": false, "can_allow_session": true
                }))
                .unwrap();
                assert!(!card.can_allow_session);
                let summary = card.display_summary();
                assert!(summary.contains("target-7"), "{summary}");
                assert!(summary.contains("Cloud-7"), "{summary}");
            }
        }
        set_lang(previous);
    }

    #[test]
    fn consent_requests_respect_once_only_tools() {
        for name in [
            "ai.share_result",
            "ui.profiles.snapshot",
            "ui.workspace.overview.snapshot",
            "ui.wallets.groups.save",
            "ui.wallets.groups.dissolve",
        ] {
            let card = consent_request(
                &json!({"call_id": "books", "name": name, "can_allow_session": true}),
            )
            .unwrap();
            assert!(!card.can_allow_session);
        }
        let r = consent_request(&json!({"call_id": "c", "name": "ui.review.apply"})).unwrap();
        assert!(!r.can_allow_session);
        assert!(!r.reversible && !r.egresses);
        assert_eq!(r.summary, "ui.review.apply");
        let s = consent_request(
            &json!({"call_id": "c", "name": "ui.saved_views.create", "reversible": true}),
        )
        .unwrap();
        assert!(s.can_allow_session && s.reversible);
    }
}
