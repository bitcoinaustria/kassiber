//! One message (ChatMessage.tsx): the user's bubble with its files, inline edit and collapse;
//! the assistant's work log (reasoning, tool calls, approvals), review cards, visuals, answer,
//! report facts, notices, provenance, loader, error and stop notes, and its hover actions.

use rune::{Color, El, Key, KeyEvent, TextEdit, Tx, col, row, text, text_input};
use serde_json::Value;

use super::{approval, md, visual};
use crate::app::App;
use crate::assistant::model::{Flow, Msg, MsgStatus, ToolCall, ToolStatus};
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{self, Size, Variant};
use crate::ui::{Cut, ic, oneline};

/// `bg-message`: the page background mixed 8 % toward white (dark), `#ebebed` (light).
fn message_fill(tk: &Tk) -> Color {
    rune::color::hex(if tk.dark { "#1e1e1e" } else { "#ebebed" }).unwrap_or(tk.muted)
}

/// A message's ghost icon action (1.75 rem), dimmed and inert unless `enabled`.
fn round_action(
    tk: &Tk,
    key: String,
    glyph: &'static rune::Icon,
    label: String,
    enabled: bool,
) -> El {
    let b = button::icon_button(
        tk,
        key,
        Variant::Ghost,
        tk.r(1.75),
        glyph,
        tk.r(0.875),
        label,
    );
    if enabled {
        b
    } else {
        b.focusable(false).disabled(true).opacity(0.5)
    }
}

const COLLAPSE_CHARS: usize = 600;
const COLLAPSE_LINES: usize = 8;

/// `UserMessage`: files, the bubble (`max-w-[80%] rounded-2xl bg-message p-3 text-sm`), and
/// Show full message / Edit under it.
pub fn user(app: &App, tk: &Tk, m: &Msg) -> El {
    let th = &app.assistant.thread;
    let key = format!("asst-msg-{}", m.id);
    let max_w = |w: f32| w * 0.82;
    let width = super::width(app);
    if let Some((id, edit)) = &th.editing
        && id == &m.id
    {
        let can_confirm = !edit.text.trim().is_empty() && !app.assistant.streaming;
        let field = text_input(edit, tk.tsm(400.0))
            .key(format!("{key}-edit"))
            .w_full()
            .min_h(60.0)
            .color(tk.fg)
            .caret(tk.fg, tk.primary.alpha(0.3))
            .label(t("assistant:message.edit"))
            .on_edit(|s: &mut App| &mut s.assistant.thread.editing.as_mut().expect("editing").1)
            // Enter confirms (Shift+Enter breaks the line), regenerating from the edit.
            .on_submit(|s: &mut App, _tx: &mut Tx| confirm_edit(s))
            .on_input_key(|s: &mut App, ev: &KeyEvent, _tx: &mut Tx| {
                if matches!(ev.key, Key::Escape) {
                    s.assistant.thread.editing = None;
                    return true;
                }
                false
            });
        return col().key(key).w_full().items_end().gap(tk.r(0.25)).child(
            col()
                .w_full()
                .max_w(max_w(width))
                .child(
                    row()
                        .w_full()
                        .radius(tk.r(1.0))
                        .fill(message_fill(tk))
                        .border(1.0, tk.input)
                        .border_layout()
                        .px(tk.r(0.75))
                        .py(tk.r(0.5))
                        .child(field),
                )
                .child(
                    row()
                        .w_full()
                        .mt(tk.r(0.25))
                        .gap(tk.r(0.375))
                        .justify_end()
                        .child({
                            let b = round_action(
                                tk,
                                format!("asst-msg-{}-confirm", m.id),
                                &I::CHECK,
                                t("assistant:message.confirmEdit"),
                                can_confirm,
                            );
                            if can_confirm {
                                b.on_press(confirm_edit)
                            } else {
                                b
                            }
                        })
                        .child(
                            round_action(
                                tk,
                                format!("asst-msg-{}-cancel", m.id),
                                &I::X,
                                t("assistant:message.cancelEdit"),
                                true,
                            )
                            .on_press(|s: &mut App| s.assistant.thread.editing = None),
                        ),
                ),
        );
    }
    let can_collapse = m.content.chars().count() > COLLAPSE_CHARS
        || m.content.split('\n').count() > COLLAPSE_LINES;
    let expanded_key = format!("{key}-full");
    let collapsed = can_collapse && !super::is_open(app, &expanded_key, false);
    let mut c = col()
        .key(key.clone())
        .w_full()
        .items_end()
        .gap(tk.r(0.25))
        .hover_group();
    if !m.attachments.is_empty() {
        let mut files = row()
            .max_w(max_w(width))
            .flex_wrap()
            .justify_end()
            .gap(tk.r(0.375));
        for (i, f) in m.attachments.iter().enumerate() {
            files = files.child(crate::assistant::composer::attachment_card(
                app,
                tk,
                f,
                false,
                None,
                m.previews.get(i).cloned(),
            ));
        }
        c = c.child(files);
    }
    let body = text(m.content.clone())
        .key(format!("{key}-body"))
        .font(tk.tsm(400.0))
        .color(tk.fg)
        .wrap_anywhere()
        .selectable(true);
    let mut body = super::super::quote::selectable(body, &m.id);
    let mut bubble = col()
        .max_w(max_w(width))
        .radius(tk.r(1.0))
        .fill(message_fill(tk))
        .padding(tk.r(0.75));
    if collapsed {
        body = body.max_h(tk.r(11.0));
        bubble = bubble.child(
            col()
                .w_full()
                .max_h(tk.r(11.0))
                .clip_rounded(0.0)
                .clip_fade_linear(0.0, 0.0, 0.0, tk.r(1.75))
                .child(body),
        );
    } else {
        bubble = bubble.child(body);
    }
    c = c.child(bubble);
    let can_edit = !m.content.is_empty();
    if can_collapse || can_edit {
        let mut actions = row().gap(tk.r(0.375)).center_y();
        if can_collapse {
            let label = if collapsed {
                t("assistant:message.showFullMessage")
            } else {
                t("assistant:message.showLess")
            };
            let k = expanded_key.clone();
            actions = actions.child(
                button::button(
                    tk,
                    format!("{key}-collapse"),
                    Variant::Link,
                    Size::Xs,
                    None,
                    &label,
                    true,
                )
                .expanded(!collapsed)
                .on_press(move |a: &mut App| super::toggle(a, &k, false)),
            );
        }
        if can_edit {
            let id = m.id.clone();
            let content = m.content.clone();
            actions = actions.child(
                round_action(
                    tk,
                    format!("{key}-edit-btn"),
                    &I::PENCIL,
                    t("assistant:message.edit"),
                    true,
                )
                .group_opacity(0.0, 1.0)
                .on_press(move |a: &mut App| {
                    let mut e = TextEdit::new(&content);
                    e.focused = true;
                    e.set_caret(content.len());
                    a.assistant.thread.editing = Some((id.clone(), e));
                }),
            );
        }
        c = c.child(actions);
    }
    c
}

/// A work-log item (`workLogItems`), in order: a reasoning round, text the reply wrote before
/// it went on working (where it starts in `Msg::content`, and the text), one tool call, or a
/// file a tool brought into the chat.
pub(super) enum Item<'a> {
    Thinking(&'a str, &'a str),
    Text(usize, &'a str),
    Call(&'a ToolCall),
}

/// A reply in the order it arrived: its work, and the answer under it.
pub(super) struct Log<'a> {
    pub items: Vec<Item<'a>>,
    /// The answer: the text the reply ends on. Once the reply has ended on something else (a
    /// last tool call, a stop), its last text, as nothing more will follow it.
    pub answer: Option<&'a str>,
    /// The last thing that arrived is text: the reply is writing its answer, not working.
    pub trailing: bool,
}

/// Live decisions, policy blocks, errors, applied changes and input requests need cards.
/// Finished requests belong in the work history, even after a late approval acknowledgement.
pub(super) fn needs_attention(c: &ToolCall) -> bool {
    // The terminal error describes this step. Avoid a second generic error card.
    if c.name == "execute_javascript" && c.status == ToolStatus::Error {
        return false;
    }
    if crate::assistant::stream::book_set_read(&c.name) && c.status == ToolStatus::Pending {
        return false;
    }
    if c.status == ToolStatus::Denied {
        return !denied_by_user(c) && interruption(c).is_none();
    }
    matches!(c.status, ToolStatus::AwaitingConsent | ToolStatus::Error)
        || (c.status == ToolStatus::Pending && c.needs_consent)
        || matches!(
            c.approval.as_deref(),
            Some("auto" | "full_access" | "session")
        )
        || ([
            "ui.review.request_input",
            "ui.source_funds.request_input",
            "ui.wallets.request_input",
        ]
        .contains(&c.name.as_str())
            && c.status == ToolStatus::Done)
        || super::action::shows_applied(c)
}

/// The user denied this call's consent.
pub(super) fn denied_by_user(c: &ToolCall) -> bool {
    c.status == ToolStatus::Denied && c.reason.as_deref() == Some("user_denied")
}

pub(super) fn interruption(c: &ToolCall) -> Option<&'static str> {
    match (c.status, c.reason.as_deref()) {
        (ToolStatus::Denied, Some("consent_timeout")) => Some("assistant:work.timedOut"),
        (ToolStatus::Denied, Some("cancelled")) => Some("assistant:work.cancelled"),
        _ => None,
    }
}

/// `chatMessageRounds` + `workLogItems` for what the flow does not name (all of a saved chat
/// or a hand-built message): each round's reasoning, then its calls; calls tagged with no known
/// round go first.
fn rounds<'a>(
    m: &'a Msg,
    seg: impl Fn(&str) -> bool,
    call: impl Fn(&str) -> bool,
) -> Vec<Item<'a>> {
    let segs: Vec<_> = m
        .thinking_segments
        .iter()
        .filter(|s| !s.content.is_empty() && seg(&s.id))
        .collect();
    let calls: Vec<&ToolCall> = m.tool_calls.iter().filter(|c| call(&c.call_id)).collect();
    let known: Vec<&str> = segs.iter().map(|s| s.id.as_str()).collect();
    let untagged = |c: &&&ToolCall| {
        c.segment_id
            .as_deref()
            .is_none_or(|id| !known.contains(&id))
    };
    let mut items = vec![];
    if segs.is_empty() {
        items.extend(calls.iter().map(|c| Item::Call(c)));
    }
    for (i, s) in segs.iter().enumerate() {
        items.push(Item::Thinking(&s.id, &s.content));
        if i == 0 {
            items.extend(calls.iter().filter(untagged).map(|c| Item::Call(c)));
        }
        let own = calls
            .iter()
            .filter(|c| c.segment_id.as_deref() == Some(s.id.as_str()));
        items.extend(own.map(|c| Item::Call(c)));
    }
    items
}

/// The reply as it arrived (`Msg::flow`): reasoning rounds with text, runs of text that are
/// not blank (runs with nothing between them are one) and tool calls. What the flow does not
/// name goes first, in `rounds`' order, and content it recorded no run of is the answer, so a
/// saved chat and a hand-built message read as before.
pub(super) fn work_log(m: &Msg) -> Log<'_> {
    let in_flow = |want: &Flow| m.flow.iter().any(|f| f == want);
    let mut items = rounds(
        m,
        |id| !in_flow(&Flow::Seg(id.to_owned())),
        |id| !in_flow(&Flow::Call(id.to_owned())),
    );
    let mut recorded = false;
    for f in &m.flow {
        match f {
            Flow::Seg(id) => {
                let seg = m.thinking_segments.iter().find(|s| s.id == *id);
                if let Some(s) = seg.filter(|s| !s.content.is_empty()) {
                    items.push(Item::Thinking(&s.id, &s.content));
                }
            }
            Flow::Call(id) => {
                if let Some(c) = m.tool_calls.iter().find(|c| c.call_id == *id) {
                    items.push(Item::Call(c));
                }
            }
            Flow::Text(from, to) => {
                recorded = true;
                let Some(run) = m.content.get(*from..*to).filter(|r| !r.trim().is_empty()) else {
                    continue;
                };
                let previous = items.iter().rposition(|i| matches!(i, Item::Text(..)));
                if let Some(i) = previous
                    && let Item::Text(at, prior) = items[i]
                    && (i + 1 == items.len() || md::inside_fence(prior))
                    && let Some(joined) = m.content.get(at..*to)
                {
                    items.remove(i);
                    items.push(Item::Text(at, joined));
                } else {
                    items.push(Item::Text(*from, run));
                }
            }
        }
    }
    if !recorded && !m.content.trim().is_empty() {
        items.push(Item::Text(0, &m.content));
    }
    let trailing = matches!(items.last(), Some(Item::Text(..)));
    let ended = !matches!(m.status, MsgStatus::Streaming | MsgStatus::Pending);
    let at = if trailing {
        Some(items.len() - 1)
    } else if ended {
        items.iter().rposition(|i| matches!(i, Item::Text(..)))
    } else {
        None
    };
    let answer = at.and_then(|i| match items.remove(i) {
        Item::Text(_, text) => Some(text),
        _ => None,
    });
    Log {
        items,
        answer,
        trailing,
    }
}

/// `splitReviewCheckpoint`: a trailing ```json `{"review_checkpoint": …}` fence is shown as
/// "Continuation details", not prose.
pub fn split_checkpoint(content: &str) -> (&str, Option<&str>) {
    let start = match content.rfind("\n```json") {
        Some(i) => i + 1,
        None if content.starts_with("```json") => 0,
        None => return (content, None),
    };
    if content.len() - start > 16_384 {
        return (content, None);
    }
    let tail = &content[start + 7..];
    let Some(nl) = tail.find('\n') else {
        return (content, None);
    };
    if !tail[..nl].trim().is_empty() {
        return (content, None);
    }
    let rest = &tail[nl + 1..];
    let Some(end) = rest.rfind("\n```") else {
        return (content, None);
    };
    if !rest[end + 4..].trim().is_empty() {
        return (content, None);
    }
    let packet = &rest[..end];
    let ok = serde_json::from_str::<Value>(packet).ok().is_some_and(|v| {
        v.as_object().is_some_and(|o| o.len() == 1)
            && v["review_checkpoint"]
                .as_object()
                .is_some_and(|cp| !cp.is_empty() && cp.iter().all(|(k, f)| checkpoint_field(k, f)))
    });
    if ok {
        (&content[..start], Some(packet))
    } else {
        (content, None)
    }
}

fn checkpoint_field(k: &str, f: &Value) -> bool {
    match k {
        "workspace_id" | "profile_id" => f.as_str().is_some_and(|s| !s.is_empty()),
        "next_cursor" | "unapplied_plan_digest" => f.is_null() || f.is_string(),
        "input_version" => f.as_u64().is_some(),
        "receipt_ids" | "last_page_transaction_ids" => {
            let limit = if k == "receipt_ids" { 32 } else { 100 };
            f.as_array().is_some_and(|a| {
                a.len() <= limit && a.iter().all(|i| i.as_str().is_some_and(|s| !s.is_empty()))
            })
        }
        _ => false,
    }
}

/// `collectDeterministicFacts`: report figures the tools returned, as up to four small cards.
fn facts(m: &Msg) -> Vec<(String, String, Option<String>)> {
    let mut out = vec![];
    let mut seen: Vec<String> = vec![];
    let sat = |v: &Value| {
        format!(
            "{} sat",
            crate::format::count(v.as_f64().unwrap_or(0.0).max(0.0) as usize)
        )
    };
    for c in &m.tool_calls {
        let Some(env) = c.result.as_ref() else {
            continue;
        };
        let Some(kind) = env["kind"].as_str() else {
            continue;
        };
        let d = &env["data"];
        if !d.is_object() || seen.iter().any(|k| k == kind) {
            continue;
        }
        seen.push(kind.to_owned());
        let n = |v: &Value| v.as_f64().unwrap_or(0.0).max(0.0) as usize;
        match kind {
            "ui.report.blockers" => {
                let titles: Vec<&str> = d["blockers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|b| b["title"].as_str())
                    .take(2)
                    .collect();
                let label = if d["ready"].as_bool() == Some(true) {
                    t("assistant:facts.ready")
                } else {
                    tc(
                        "assistant:facts.blockers",
                        d["blockers"].as_array().map_or(0, Vec::len),
                        &[],
                    )
                };
                out.push((
                    t("assistant:facts.reportReadiness"),
                    label,
                    Some(titles.join(", ")).filter(|s| !s.is_empty()),
                ));
            }
            "ui.reports.summary" => {
                let first = d["asset_flow"].get(0);
                out.push((
                    t("assistant:facts.summary"),
                    tc(
                        "assistant:facts.activeTx",
                        n(&d["metrics"]["active_transactions"]),
                        &[],
                    ),
                    first.map(|f| {
                        tr(
                            "assistant:facts.assetFlow",
                            &[
                                (
                                    "asset",
                                    f["asset"].as_str().unwrap_or(&t("assistant:facts.asset")),
                                ),
                                ("inbound", &sat(&f["inbound_amount_sat"])),
                                ("outbound", &sat(&f["outbound_amount_sat"])),
                            ],
                        )
                    }),
                ));
            }
            "ui.reports.balance_sheet" | "ui.reports.portfolio_summary" => {
                let first = d["totals_by_asset"].get(0);
                out.push((
                    t(if kind == "ui.reports.balance_sheet" {
                        "assistant:facts.balanceSheet"
                    } else {
                        "assistant:facts.portfolio"
                    }),
                    tc(
                        "assistant:facts.assetTotals",
                        d["totals_by_asset"].as_array().map_or(0, Vec::len),
                        &[],
                    ),
                    first.map(|f| {
                        tr(
                            "assistant:facts.assetTotalDetail",
                            &[
                                (
                                    "asset",
                                    f["asset"].as_str().unwrap_or(&t("assistant:facts.asset")),
                                ),
                                ("quantity", &sat(&f["quantity_sat"])),
                            ],
                        )
                    }),
                ));
            }
            "ui.reports.tax_summary" => {
                let gl = d["rows"].get(0).and_then(|r| r["gain_loss"].as_f64());
                out.push((
                    t("assistant:facts.taxSummary"),
                    tc("assistant:facts.rows", n(&d["summary"]["row_count"]), &[]),
                    gl.map(|g| {
                        tr(
                            "assistant:facts.gainLoss",
                            &[("value", &visual::number(g, 2, 2))],
                        )
                    }),
                ));
            }
            "ui.rates.coverage" => out.push((
                t("assistant:facts.rateCoverage"),
                tc(
                    "assistant:facts.missingPrices",
                    n(&d["summary"]["missing_price_transactions"]),
                    &[],
                ),
                Some(tc(
                    "assistant:facts.coverableFromCache",
                    n(&d["summary"]["cache_coverable_missing"]),
                    &[],
                )),
            )),
            "ui.audit.changes_since_last_answer" => {
                let label = if d["status"].as_str() == Some("baseline_required") {
                    t("assistant:facts.baselineRequired")
                } else if d["changed"].as_bool() == Some(true) {
                    t("assistant:facts.changedSinceBaseline")
                } else {
                    t("assistant:facts.noChangesSinceBaseline")
                };
                out.push((t("assistant:facts.changeAudit"), label, None));
            }
            "ui.maintenance.run" => out.push((
                t("assistant:facts.maintenance"),
                if d["ready"].as_bool() == Some(true) {
                    t("assistant:facts.reportsReady")
                } else {
                    tc(
                        "assistant:facts.blockers",
                        d["blockers"].as_array().map_or(0, Vec::len),
                        &[],
                    )
                },
                d["sync_mode"]
                    .as_str()
                    .map(|m| tr("assistant:facts.syncMode", &[("mode", m)])),
            )),
            _ => {}
        }
    }
    out.truncate(4);
    out
}

// A flat text convention only. Never interpret guest HTML, Markdown or JSON.
// Substitute names only for a complete match against the local inventory.
fn comparison_rows<'a>(output: &'a str, wallets: &'a [Value]) -> Option<Vec<(&'a str, &'a str)>> {
    let mut rows = Vec::new();
    for line in output.lines() {
        let (key, value) = line.split_once(" | ")?;
        if key.trim().is_empty()
            || value.trim().is_empty()
            || value.contains(" | ")
            || rows.len() == 64
        {
            return None;
        }
        let label = if wallets.is_empty() {
            key
        } else {
            let (alias, name) = wallets.get(rows.len())?.as_str()?.split_once(" = ")?;
            // A reference such as W2-K1 in an answer still needs the legend.
            if key != alias
                || name.trim().is_empty()
                || rows.iter().any(|&(n, _)| n == name)
                || value
                    .as_bytes()
                    .windows(2)
                    .any(|w| w[0] == b'W' && w[1].is_ascii_digit())
            {
                return None;
            }
            name
        };
        rows.push((label, value));
    }
    (if wallets.is_empty() {
        rows.len() >= 2
    } else {
        rows.len() == wallets.len()
    })
    .then_some(rows)
}

// A bounded text layout for a flat list of named numbers and flags. No
// recursive JSON decoding, escapes, markup or wallet lookup. Keep the
// original decimal digits, even for amounts beyond machine precision.
fn numeric_rows(output: &str) -> Option<Vec<(String, String)>> {
    if output.len() > 8192 {
        return None;
    }
    let body = output.trim().strip_prefix('{')?.strip_suffix('}')?;
    let mut rows = Vec::new();
    for field in body.split(',') {
        let (key, value) = field.split_once(':')?;
        let key = key.trim().strip_prefix('"')?.strip_suffix('"')?;
        if key.is_empty()
            || key.len() > 80
            || rows.len() >= 64
            || !key
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b' ')
        {
            return None;
        }
        let mut label = String::new();
        let mut lower = false;
        for ch in key.chars() {
            if ch == '_' || ch == ' ' || (lower && ch.is_ascii_uppercase()) {
                label.push(' ');
            }
            if ch != '_' && ch != ' ' {
                label.push(if label.is_empty() {
                    ch.to_ascii_uppercase()
                } else if lower {
                    ch.to_ascii_lowercase()
                } else {
                    ch
                });
            }
            lower = ch.is_ascii_lowercase();
        }
        let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
        if label.is_empty() || rows.iter().any(|(l, _)| l == &label) {
            return None;
        }
        let value = match value.trim() {
            "true" => t("assistant:action.yes"),
            "false" => t("assistant:action.no"),
            v => {
                let v = if let Some(s) = v.strip_prefix('"') {
                    s.strip_suffix('"')?
                } else {
                    v
                };
                let unsigned = v.strip_prefix('-').unwrap_or(v);
                let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
                let (whole, fraction) = unsigned
                    .split_once('.')
                    .map_or((unsigned, None), |(a, b)| (a, Some(b)));
                if !digits(whole) || fraction.is_some_and(|s| !digits(s)) {
                    return None;
                }
                crate::format::decimal_input(v)
            }
        };
        let value = if (label.ends_with(" sat") || label.ends_with(" sats"))
            && let Some(n) = value
                .strip_prefix('-')
                .unwrap_or(&value)
                .parse::<usize>()
                .ok()
            && n.to_string() == value.strip_prefix('-').unwrap_or(&value)
        {
            let sign = if value.starts_with('-') { "-" } else { "" };
            format!("{sign}{}", crate::format::count(n))
        } else {
            value
        };
        rows.push((label, value));
    }
    Some(rows)
}

#[test]
fn local_numeric_layout_preserves_tokens_and_refuses_ambiguous_results() {
    let rows = numeric_rows(r#"{"item_count":3,"changeSat":"-90071992547409930000","rate":0.00000000001,"matches":true}"#).unwrap();
    assert_eq!(rows[0].0, "Item count");
    assert_eq!(
        rows[1],
        ("Change sat".into(), "-90071992547409930000".into())
    );
    assert_eq!(rows[2].1, crate::format::decimal_input("0.00000000001"));
    let lang = crate::i18n::lang();
    crate::i18n::set_lang(crate::i18n::Lang::De);
    let decimal = numeric_rows(r#"{"amount_btc":"0.50000000"}"#);
    crate::i18n::set_lang(lang);
    assert_eq!(decimal.unwrap()[0].1, "0,50000000");
    assert_eq!(rows[3].1, t("assistant:action.yes"));
    for s in [
        r#"{"a":1,"a":2}"#,
        r#"{"a_b":1,"aB":2}"#,
        r#"{"fee_sat":1,"fee_sat_":2}"#,
        r#"{"fee_sat":1,"fee__sat":2}"#,
        r#"{"a":{}}"#,
        r#"{"a":[1,2]}"#,
        r#"{"x":"\u202e"}"#,
        r#"{"x":"[label](url)"}"#,
        r#"{"x":"1."}"#,
    ] {
        assert!(numeric_rows(s).is_none());
    }
}

fn calculation_result(app: &App, tk: &Tk, key: String, output: &str, wallets: &[Value]) -> El {
    let local = row()
        .gap(tk.r(0.375))
        .center_y()
        .child(ic(&I::MONITOR, tk.r(0.875), tk.muted_fg).a11y_hidden())
        .child(
            text(t("assistant:facts.localCalculation"))
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap()
                .shrink(),
        );
    let mut body = col().w_full().min_w(0.0).mt(tk.r(0.75)).gap(tk.r(0.75));
    let numeric = if wallets.is_empty() {
        numeric_rows(output)
    } else {
        None
    };
    let rows = numeric
        .as_ref()
        .map(|rows| rows.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect())
        .or_else(|| comparison_rows(output, wallets));
    if let Some(rows) = rows {
        let mut table = col()
            .w_full()
            .min_w(0.0)
            .radius(tk.r(0.5))
            .border(1.0, tk.border)
            .border_layout();
        if !wallets.is_empty() {
            body = body.child(
                text(t("assistant:facts.walletRules"))
                    .font(tk.tbase(500.0))
                    .color(tk.fg)
                    .wrap(),
            );
        }
        for (i, (name, value)) in rows.into_iter().enumerate() {
            let mut line = row()
                .w_full()
                .min_w(0.0)
                .center_y()
                .gap(tk.r(0.75))
                .px(tk.card_pad())
                .py(tk.r(if numeric.is_some() { 0.375 } else { 0.75 }));
            if i > 0 {
                line = line.border_sides([1.0, 0.0, 0.0, 0.0], tk.border);
            }
            if !wallets.is_empty() {
                line = line.child(ic(&I::WALLET, tk.r(1.0), tk.muted_fg).a11y_hidden());
            }
            table = table.child(
                line.child(
                    text(name.to_owned())
                        .font(tk.tsm(500.0))
                        .color(tk.fg)
                        .w(0.0)
                        .min_w(0.0)
                        .grow(1.0)
                        .wrap_anywhere(),
                )
                .child(
                    text(value.to_owned())
                        .font(tk.tsm(400.0).features("'tnum' 1"))
                        .color(tk.fg)
                        .w(0.0)
                        .min_w(0.0)
                        .grow(1.5)
                        .align(rune::Align::End)
                        .wrap_anywhere(),
                ),
            );
        }
        body = body.child(table);
    } else if wallets.is_empty()
        && matches!(
            output.trim().as_bytes(),
            [b'[', .., b']'] | [b'{', .., b'}']
        )
    {
        let open = super::is_open(app, &key, false);
        body = body.child(
            approval::disclosure(
                tk,
                key.clone(),
                &t("assistant:facts.calculationOutput"),
                open,
            )
            .on_press(move |a: &mut App| super::toggle(a, &key, false)),
        );
        if open {
            body = body.child(
                text(output.to_owned())
                    .font(tk.txs(400.).mono())
                    .color(tk.fg)
                    .wrap_anywhere(),
            );
        }
    } else {
        body = body.child(
            text(output.to_owned())
                .font(tk.tbase(400.0))
                .color(tk.fg)
                .wrap_anywhere(),
        );
        if !wallets.is_empty() {
            body = body.child(
                text(
                    wallets
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" · "),
                )
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .wrap_anywhere(),
            );
        }
    }
    body.child(local.help(t(if wallets.is_empty() {
        "assistant:facts.simulationCaution"
    } else {
        "assistant:facts.ruleCaution"
    })))
}

fn local_card_date(value: &str) -> String {
    let Some(day) = crate::format::Day::parse(value) else {
        return value.to_owned();
    };
    let time = value[10..].replace('T', " ").replace('Z', " UTC");
    format!("{}{time}", day.numeric_ui())
}

fn local_card_context(result: &Value) -> String {
    ["wallet", "flow", "query_field", "query", "since", "until"]
        .into_iter()
        .filter_map(|key| {
            let value = result[key].as_str()?;
            Some(match (key, value) {
                ("since" | "until", _) => local_card_date(value),
                ("flow", "incoming") => t("transactions:flow.incoming"),
                ("flow", "outgoing") => t("transactions:flow.outgoing"),
                ("flow", "transfer") => t("transactions:flow.transfer"),
                ("flow", "swap") => t("transactions:flow.swap"),
                ("flow", "layer-transition") => t("transactions:flow.layerTransition"),
                ("flow", "payments") => t("assistant:facts.payments"),
                ("query_field", "description") => t("assistant:visual.table.description"),
                ("query_field", "counterparty") => t("assistant:visual.flow.counterparty"),
                ("query_field", "note") => t("assistant:action.edit.field.note"),
                _ => value.to_owned(),
            })
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

#[test]
fn local_card_filters_distinguish_searches_and_preserve_utc() {
    use crate::i18n::{Lang, lang, set_lang};
    let previous = lang();
    set_lang(Lang::De);
    let mut result = serde_json::json!({"query":"hardware","query_field":"note","flow":"payments","since":"2025-02-02T00:00:00Z"});
    let note = local_card_context(&result);
    result["query_field"] = serde_json::json!("description");
    let description = local_card_context(&result);
    result["flow"] = serde_json::json!("transfer");
    let transfer = local_card_context(&result);
    set_lang(previous);
    assert!(note.contains("02.02.2025 00:00:00 UTC"));
    assert_ne!(note, description);
    assert_ne!(description, transfer);
}

/// Local cards are never interpolated into Markdown or conversation content.
fn local_result(tk: &Tk, result: &Value) -> El {
    let mut card = crate::ui::surface(tk)
        .w_full()
        .mt(tk.r(0.75))
        .padding(tk.card_pad())
        .gap(tk.r(0.5))
        .child(
            text(t("assistant:facts.localPrincipal"))
                .font(tk.tsm(500.0))
                .color(tk.fg),
        );
    let context = local_card_context(result);
    let label = |value: String| {
        text(value)
            .font(tk.txs(400.0))
            .color(tk.muted_fg)
            .wrap_anywhere()
    };
    if !context.is_empty() {
        card = card.child(label(context));
    }
    let mut count = 0;
    for key in ["groups", "largest", "smallest"] {
        let Some(rows) = result[key].as_array() else {
            continue;
        };
        let tied = result[format!("{key}Tied")].as_bool() == Some(true);
        for (index, item) in rows.iter().enumerate() {
            count += 1;
            let mut labels = Vec::new();
            if key != "groups" {
                let side = t(if key == "largest" {
                    "assistant:facts.largest"
                } else {
                    "assistant:facts.smallest"
                });
                labels.push(if tied && index == 0 {
                    format!("{side} · {}", t("assistant:facts.tied"))
                } else {
                    format!("{side} #{}", index + 1)
                });
            }
            for k in [
                "wallet",
                "walletId",
                "account",
                "month",
                "year",
                "occurredAt",
            ] {
                if let Some(v) = item[k].as_str() {
                    labels.push(if k == "occurredAt" {
                        local_card_date(v)
                    } else {
                        v.to_owned()
                    })
                } else if let Some(v) = item[k].as_u64() {
                    labels.push(v.to_string())
                }
            }
            if let Some(n) = item["excluded"].as_u64().filter(|n| *n > 0) {
                labels.push(tr(
                    "assistant:consent.totals.excluded",
                    &[("n", &n.to_string())],
                ))
            }
            if item["timeUnknown"] == true {
                labels.push(t("journals:review.unknownDate"));
            }
            if let Some(direction) = item["direction"].as_str() {
                match direction {
                    "inbound" => labels.push(t("assistant:facts.inbound")),
                    "outbound" => labels.push(t("assistant:facts.outbound")),
                    _ => {}
                }
            }
            if let Some(n) = item["count"].as_u64() {
                labels.push(tc("assistant:facts.rows", n as usize, &[]));
            }
            let mut figures = col()
                .min_w(0.0)
                .items_end()
                .child(super::action::principal(tk, item));
            if let Some(sats) = item["sats"].as_str() {
                figures = figures.child(label(format!(
                    "{} sats",
                    crate::format::decimal_input(sats)
                )));
            }
            card = card.child(
                row()
                    .w_full()
                    .gap(tk.r(0.75))
                    .center_y()
                    .child(label(labels.join(" · ")).grow(1.0).w(0.0).min_w(0.0))
                    .child(figures),
            );
            if let (Some(fee), Some(change), Some(asset)) = (
                item["fee"].as_str(),
                item["walletDelta"].as_str(),
                item["asset"].as_str(),
            ) {
                card = card.child(label(tr(
                    "assistant:consent.totals.feesAndChange",
                    &[
                        (
                            "fee",
                            &format!("{} {asset}", crate::format::decimal_input(fee)),
                        ),
                        (
                            "change",
                            &format!("{} {asset}", crate::format::decimal_input(change)),
                        ),
                    ],
                )));
            }
        }
    }
    if count == 0 {
        card = card.child(label(tc("assistant:facts.rows", 0, &[])));
    }
    if result["more_tied"].as_bool() == Some(true) {
        card = card.child(label(t("assistant:facts.moreTied")));
    }
    card
}

/// `shortTime`: `Nov 14, 04:42 PM` / `14. Nov., 16:42` (UTC).
fn short_time(ts: &str) -> String {
    let Some(d) = crate::format::Day::parse(ts) else {
        return ts.to_owned();
    };
    let hm = ts.get(11..16).unwrap_or("00:00");
    let h: u32 = hm.get(0..2).and_then(|s| s.parse().ok()).unwrap_or(0);
    let mm = hm.get(3..5).unwrap_or("00");
    if crate::i18n::lang().is_german() {
        format!("{}, {h:02}:{mm}", d.month_day_ui())
    } else {
        let (h12, ap) = match h {
            0 => (12, "AM"),
            1..=11 => (h, "AM"),
            12 => (12, "PM"),
            _ => (h - 12, "PM"),
        };
        format!("{}, {h12:02}:{mm}\u{202f}{ap}", d.month_day_ui())
    }
}

/// `provenanceParts`.
fn provenance(m: &Msg) -> Option<String> {
    let p = m.provenance.as_ref()?;
    let kinds: Vec<&str> = m
        .tool_calls
        .iter()
        .filter_map(|c| c.result.as_ref()?.get("kind")?.as_str())
        .collect();
    let n = |v: &Value| v.as_f64().map(|f| f.max(0.0) as usize);
    let mut parts = vec![];
    if let Some(used) = p["tools_used"].as_array().filter(|a| !a.is_empty()) {
        parts.push(tc("assistant:provenance.localTools", used.len(), &[]));
    }
    if !kinds.contains(&"ui.reports.summary")
        && let Some(c) = n(&p["active_transactions"])
    {
        parts.push(tc("assistant:provenance.activeTx", c, &[]));
    }
    if !kinds.contains(&"ui.journals.quarantine")
        && let Some(c) = n(&p["quarantines"])
    {
        parts.push(tc("assistant:provenance.quarantine", c, &[]));
    }
    if !kinds.contains(&"ui.rates.coverage")
        && let Some(c) = n(&p["missing_price_transactions"])
    {
        parts.push(tc("assistant:provenance.missingPrices", c, &[]));
    }
    let at = p["journals_processed_at"].as_str();
    if p["auto_journal_processed"].as_bool() == Some(true) {
        parts.push(match at {
            Some(a) => tr(
                "assistant:provenance.journalsRefreshedAt",
                &[("time", &short_time(a))],
            ),
            None => t("assistant:provenance.journalsRefreshed"),
        });
    } else if let Some(a) = at {
        parts.push(tr(
            "assistant:provenance.journalsAt",
            &[("time", &short_time(a))],
        ));
    }
    if p["auto_sync_attempted"].as_bool() == Some(true) {
        parts.push(t(if p["auto_sync_ok"].as_bool() == Some(false) {
            "assistant:provenance.syncFailed"
        } else {
            "assistant:provenance.syncChecked"
        }));
    }
    let r = &p["privacy_receipt"];
    if r.is_object() {
        // Missing route metadata cannot establish that inference was local.
        if let Some(remote) = r["remote_provider"].as_bool() {
            // Older receipts classified every loopback provider as local.
            let cloud_model = r["provider_kind"] == "local"
                && p["model"]
                    .as_str()
                    .is_some_and(crate::assistant::picker::data::cloud_tagged);
            parts.push(t(if remote || cloud_model {
                "assistant:provenance.remoteProvider"
            } else {
                "assistant:provenance.localProvider"
            }));
        }
        if r["report_summary_shared"].as_bool() == Some(true) {
            parts.push(t("assistant:provenance.reportSummaryShared"));
        }
        if let Some(c) = n(&r["advertised_tool_count"]) {
            parts.push(tc("assistant:provenance.advertisedTools", c, &[]));
        }
        if let Some(c) = n(&r["tools_denied"]).filter(|c| *c > 0) {
            parts.push(tc("assistant:provenance.deniedTools", c, &[]));
        }
        if r["cross_book_data_disclosed"].as_bool() == Some(true) {
            parts.push(t("assistant:provenance.crossBookRead"));
        }
        if let Some(c) = n(&r["egress_records"]).filter(|c| *c > 0) {
            parts.push(tr(
                "assistant:provenance.egressReceipt",
                &[
                    ("records", &c.to_string()),
                    (
                        "bytes",
                        &crate::format::count(n(&r["egress_bytes_out"]).unwrap_or(0)),
                    ),
                ],
            ));
        }
    }
    if let Some(g) = p["generated_at"].as_str() {
        parts.push(tr(
            "assistant:provenance.answeredAt",
            &[("time", &short_time(g))],
        ));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The assistant's message.
/// Read aloud (`speechSynthesis` in the web): the system voice on macOS (`say`, local only).
fn read_aloud(app: &App, tk: &Tk, key: &str, content: &str) -> El {
    if !cfg!(target_os = "macos") {
        return rune::el();
    }
    let speaking = app
        .assistant
        .speaking
        .as_ref()
        .is_some_and(|(k, _)| k == key);
    let label = t(if speaking {
        "assistant:message.stopReading"
    } else {
        "assistant:message.readAloud"
    });
    let (k, text_) = (key.to_owned(), content.to_owned());
    let glyph: &'static rune::Icon = if speaking { &I::SQUARE } else { &I::VOLUME_2 };
    round_action(tk, format!("{key}-speak"), glyph, label, true)
        .on_press(move |a: &mut App| crate::assistant::toggle_speech(a, &k, &text_))
}

/// `confirmEditing`: the edited prompt regenerates the conversation from there.
fn confirm_edit(s: &mut App) {
    let Some((id, e)) = &s.assistant.thread.editing else {
        return;
    };
    // Only a successful rewind closes the editor, including on Enter.
    let (id, text) = (id.clone(), e.text.clone());
    crate::assistant::chat::edit(s, &id, &text);
}

fn failure(app: &App, tk: &Tk, m: &Msg, key: &str) -> El {
    use crate::assistant::{chat, picker};
    let close = format!("{key}-dismiss");
    let details = format!("{key}-details");
    let expanded = super::is_open(app, &details, false);
    if super::is_open(app, &close, false) {
        return button::button(
            tk,
            close.clone(),
            Variant::Ghost,
            Size::Xs,
            Some(&I::INFO),
            &t("assistant:message.chatFailed"),
            true,
        )
        .on_press(move |a: &mut App| super::toggle(a, &close, false));
    }
    let code = m.error_code.as_deref().unwrap_or_default();
    let claude = m.provider.as_deref() == Some("claude")
        || m.error_message
            .as_deref()
            .is_some_and(|s| s.starts_with("Claude "));
    let summary = match code {
        "secret_ref_unavailable" if cfg!(target_os = "macos") => {
            t("assistant:message.keychainUnavailable")
        }
        "secret_ref_unavailable" => t("assistant:message.keyUnavailable"),
        "ai_auth_failed" if claude => t("assistant:message.claudeAuth"),
        "ai_access_denied" => t("assistant:message.accessDenied"),
        "ai_rate_limited" => t("assistant:message.rateLimit"),
        "ai_model_unavailable" => t("assistant:message.modelUnavailable"),
        "ai_context_limit" => t("assistant:message.contextLimit"),
        "ai_calculation" => t("assistant:message.calculationFailed"),
        "ai_calculation_read" => t("assistant:message.calculationRead"),
        "ai_calculation_sheet" => t("assistant:message.calculationSheet"),
        "ai_calculation_dates" => t("assistant:message.calculationDates"),
        "ai_prices" => t("assistant:message.calculationPrices"),
        "ai_calculation_script" => t("assistant:message.calculationScript"),
        "ai_calculation_output" => t("assistant:message.calculationOutput"),
        "ai_calculation_stopped" => t("assistant:message.calculationStopped"),
        "ai_calculation_limit" => t("assistant:message.calculationLimit"),
        "ai_chart" => t("assistant:message.chartFailed"),
        "ai_worker" => t("assistant:message.workerUnavailable"),
        "ai_unavailable" if claude => t("assistant:message.unavailable"),
        "provider_unreachable" => t("assistant:message.unreachable"),
        _ => m
            .error_message
            .clone()
            .unwrap_or_else(|| t("assistant:message.chatFailed")),
    };
    let mut card = col()
        .key(format!("{key}-failure"))
        .w_full()
        .gap(tk.r(0.25))
        .radius(tk.r(0.75))
        .fill(tk.muted.alpha(0.5))
        .padding(tk.r(0.625))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.5))
                .child(
                    text(summary)
                        .font(tk.tsm(400.))
                        .color(tk.fg)
                        .wrap_anywhere()
                        .grow(1.)
                        .shrink()
                        .role("alert"),
                )
                .child(
                    round_action(tk, close.clone(), &I::X, t("common:actions.close"), true)
                        .on_press(move |a: &mut App| super::toggle(a, &close, false)),
                ),
        );
    let mut actions = row().w_full().center_y().flex_wrap().gap(tk.r(0.25));
    if chat::can_retry(app, &m.id) {
        let id = m.id.clone();
        actions = actions.child(
            button::button(
                tk,
                format!("{key}-retry"),
                Variant::Outline,
                Size::Xs,
                Some(&I::REFRESH_CW),
                &t("assistant:message.retry"),
                true,
            )
            .on_press(move |a: &mut App| chat::retry(a, &id)),
        );
    }
    let calculation =
        code.starts_with("ai_calculation") || matches!(code, "ai_chart" | "ai_prices");
    if !calculation
        && app
            .assistant
            .messages
            .last()
            .is_some_and(|last| last.id == m.id)
        && !app.assistant.streaming
    {
        actions = actions.child(
            button::button(
                tk,
                format!("{key}-switch"),
                Variant::Ghost,
                Size::Xs,
                None,
                &t("assistant:message.switchModel"),
                true,
            )
            .on_press(|a: &mut App| picker::open(a, "panel", false)),
        );
    }
    if !code.is_empty()
        && code.len() <= 64
        && code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        actions = actions.child(
            button::button(
                tk,
                details.clone(),
                Variant::Ghost,
                Size::Xs,
                None,
                &t("assistant:message.details"),
                true,
            )
            .expanded(expanded)
            .on_press(move |a: &mut App| super::toggle(a, &details, false)),
        );
        if expanded {
            if calculation {
                card = card.child(
                    text(t("assistant:message.calculationPrivacy"))
                        .font(tk.txs(400.))
                        .color(tk.muted_fg)
                        .wrap_anywhere(),
                );
            }
            if code == "ai_auth_failed" && claude {
                card = card.child(
                    text(t("assistant:message.claudeLogin"))
                        .font(tk.txs(400.))
                        .color(tk.muted_fg)
                        .wrap_anywhere(),
                );
            }
            card = card.child(
                text(code.to_ascii_uppercase())
                    .font(tk.txs(400.).mono())
                    .color(tk.muted_fg)
                    .wrap_anywhere(),
            );
        }
    }
    card.child(actions)
}

pub fn assistant(app: &App, tk: &Tk, m: &Msg, layer: &mut Vec<El>, reports: &[&str]) -> El {
    let key = format!("asst-msg-{}", m.id);
    let streaming = matches!(m.status, MsgStatus::Streaming | MsgStatus::Pending);
    // The reply in the order it arrived: its work (steps and cards), then the answer it ends
    // on. Text it wrote before going on working is a step of the work, not the answer.
    let w = super::work::work(m);
    let answer = w.answer;
    // Working with no step to show it on (nothing yet, or only cards): the loader under the
    // reply says so.
    let loading = super::work::sign(m, &w) == Some(super::work::Sign::Loader);
    let work = super::work::view(app, tk, m, &w, layer);
    let has_work = work.is_some();
    // Tailwind's `sm:` is a viewport query (640 px), not the column's width: the panel's
    // visuals lay out as wide as the page's.
    let wide = app.shell.window_w <= 0.0 || app.shell.window_w >= 640.0;
    let mut c = col()
        .key(key.clone())
        .w_full()
        .min_w(0.0)
        .px(tk.r(0.25))
        .py(2.0)
        .hover_group();
    if let Some(w) = work {
        c = c.child(w);
    }
    // Review plans and receipts, once each.
    let mut seen: Vec<String> = vec![];
    let applied: Vec<String> = m
        .tool_calls
        .iter()
        .filter_map(approval::review_result)
        .filter(|(plan, _)| !plan)
        .filter_map(|(_, r)| r["artifact_digest"].as_str().map(str::to_owned))
        .collect();
    for (plan, v) in m.tool_calls.iter().filter_map(approval::review_result) {
        let id = if plan {
            format!("plan:{}", v["digest"])
        } else {
            format!("receipt:{}", v["id"])
        };
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        c = c.child(if plan {
            approval::proposal_card(
                app,
                tk,
                v,
                v["digest"]
                    .as_str()
                    .is_some_and(|d| applied.iter().any(|a| a == d)),
                wide,
            )
        } else {
            approval::receipt_card(app, tk, v)
        });
    }
    let visuals: Vec<_> = m.tool_calls.iter().filter_map(visual::parse).collect();
    for v in &visuals {
        c = c.child(visual::card(app, tk, v, wide, layer));
    }
    for (id, source) in visual::pending(&m.tool_calls) {
        c = c.child(visual::skeleton(app, tk, &id, source.as_deref()));
    }
    let last_review = m
        .tool_calls
        .iter()
        .rfind(|c| c.name.starts_with("ui.review."));
    let review_pending =
        last_review.filter(|c| matches!(c.status, ToolStatus::Pending | ToolStatus::Running));
    let review_progress = review_pending.map(|r| {
        t(match r.name.as_str() {
            "ui.review.plan" => "assistant:review.progress.plan",
            "ui.review.apply" => "assistant:review.progress.apply",
            _ => "assistant:review.progress.read",
        })
    });
    // Said by the loader instead when that shows.
    if let Some(label) = review_progress.clone().filter(|_| !loading) {
        c = c.child(
            text(label)
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .my(tk.r(0.5))
                .role("status"),
        );
    }
    if let Some(f) =
        last_review.filter(|c| c.name == "ui.review.apply" && c.status == ToolStatus::Error)
    {
        c = c.child(
            row()
                .w_full()
                .my(tk.r(0.75))
                .radius(tk.r(0.375))
                .border(1.0, tk.destructive.alpha(0.3))
                .border_layout()
                .padding(tk.r(0.75))
                .role("status")
                .child(
                    text(format!(
                        "{} {}",
                        t("assistant:review.failed"),
                        f.reason.clone().unwrap_or_default()
                    ))
                    .font(tk.tsm(400.0))
                    .color(tk.destructive)
                    .wrap_anywhere()
                    .shrink(),
                ),
        );
    }
    let results = m
        .provenance
        .as_ref()
        .and_then(|p| p["local_results"].as_array());
    let calculation = results.is_some_and(|rows| rows.iter().any(|r| r["calculation"].is_string()));
    if let Some(results) = results {
        if app.prefs.hide_sensitive() {
            c = c.child(
                text(t("assistant:facts.hidden"))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg),
            );
        } else {
            for (index, result) in results.iter().enumerate() {
                if let Some(name) = result["report_filename"].as_str() {
                    if reports.contains(&name)
                        && !answer.is_some_and(|s| md::links_report(split_checkpoint(s).0, name))
                    {
                        c = c.child(md::report_link(tk, name));
                    }
                } else if result.get("chart").is_some() {
                    if let Some(v) = visual::local_chart(&m.id, index, result) {
                        c = c.child(visual::card(app, tk, &v, wide, layer));
                    } else {
                        c = c.child(
                            text(t("assistant:message.chartFailed"))
                                .font(tk.tsm(400.0))
                                .wrap(),
                        );
                    }
                } else if !result["calculation"].is_string() {
                    c = c.child(local_result(tk, result));
                }
            }
        }
    }
    if let Some(answer) = answer {
        let (prose, packet) = split_checkpoint(answer);
        let body = col()
            .w_full()
            .min_w(0.0)
            .child(md::answer(app, tk, &key, prose, reports, streaming));
        let mut answer = super::super::quote::selectable(body, &m.id);
        if has_work {
            answer = answer.mt(tk.r(0.25));
        }
        if let Some(pk) = packet {
            let dk = format!("{key}-continuation");
            let open = super::is_open(app, &dk, false);
            let dk2 = dk.clone();
            let mut d = col().w_full().mt(tk.r(0.75)).child(
                row().py(tk.r(0.125)).child(
                    approval::disclosure(
                        tk,
                        format!("{dk}-summary"),
                        &t("assistant:review.continuationDetails"),
                        open,
                    )
                    .on_press(move |a: &mut App| super::toggle(a, &dk2, false)),
                ),
            );
            if open {
                d = d.child(
                    super::nested_scroll(col().w_full().max_h(tk.r(12.0)))
                        .radius(tk.r(0.375))
                        .fill(tk.muted)
                        .padding(tk.r(0.75))
                        .child(
                            text(pk.to_owned())
                                .font(tk.txs(400.0).mono())
                                .color(tk.muted_fg)
                                .wrap_anywhere(),
                        ),
                );
            }
            answer = answer.child(d);
        }
        c = c.child(answer);
    }
    // A calculation ends the turn. Show it after the model's introduction,
    // without unrelated summary cards from earlier reads.
    if calculation {
        if !app.prefs.hide_sensitive() {
            for (index, result) in results.into_iter().flatten().enumerate() {
                if let Some(output) = result["calculation"].as_str() {
                    c = c.child(calculation_result(
                        app,
                        tk,
                        format!("{key}-calculation-{index}"),
                        output,
                        result["wallets"].as_array().map_or(&[], Vec::as_slice),
                    ));
                }
            }
        }
    } else if answer.is_some() {
        let f = facts(m);
        if !f.is_empty() {
            let cards: Vec<El> = f
                .into_iter()
                .map(|(source, label, detail)| {
                    let mut card = col()
                        .grow(1.0)
                        .w(0.0)
                        .min_w(0.0)
                        .radius(tk.r(0.375))
                        .border(1.0, tk.border.alpha(tk.border.a * 0.7))
                        .border_layout()
                        .fill(tk.muted.alpha(0.2))
                        .px(tk.r(0.75))
                        .py(tk.r(0.5))
                        .child(
                            text(source.to_uppercase())
                                .font(tk.t2xs(500.0))
                                .color(tk.muted_fg)
                                .truncate(),
                        )
                        .child({
                            // A source named by a file or an id keeps both ends when cut.
                            let cut = Cut::of(&label);
                            oneline::revealed(label, cut)
                                .font(tk.tsm(500.0))
                                .color(tk.fg)
                                .mt(2.0)
                        });
                    if let Some(d) = detail {
                        card = card.child(
                            text(d)
                                .font(tk.txs(400.0))
                                .color(tk.muted_fg)
                                .mt(2.0)
                                .wrap_anywhere(),
                        );
                    }
                    card
                })
                .collect();
            let mut grid = col().w_full().mt(tk.r(0.75)).gap(tk.r(0.5));
            let per = if wide { 2 } else { 1 };
            let mut it = cards.into_iter().peekable();
            while it.peek().is_some() {
                let mut r = row().w_full().gap(tk.r(0.5));
                for _ in 0..per {
                    r = r.child(it.next().unwrap_or_else(|| rune::el().grow(1.0).w(0.0)));
                }
                grid = grid.child(r);
            }
            c = c.child(grid);
        }
    }
    if !m.notices.is_empty() {
        let mut ul = col().w_full().mt(tk.r(0.5)).gap(tk.r(0.25));
        for n in &m.notices {
            let k = format!("assistant:message.notice.{n}");
            ul = ul.child(
                row()
                    .gap(tk.r(0.375))
                    .center_y()
                    .role("status")
                    .child(
                        ic(
                            &I::ZAP,
                            tk.r(0.875),
                            rune::color::hex("#f59e0b").unwrap_or(tk.warn.solid),
                        )
                        .a11y_hidden(),
                    )
                    .child(
                        text(if crate::i18n::has(&k) {
                            t(&k)
                        } else {
                            n.clone()
                        })
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg)
                        .wrap_anywhere()
                        .shrink(),
                    ),
            );
        }
        c = c.child(ul);
    }
    if loading {
        let label = review_progress
            .or_else(|| m.activity_label.clone())
            .unwrap_or_else(|| t("assistant:message.generating"));
        c = c.child(
            row()
                .mt(tk.r(0.25))
                .gap(tk.r(0.5))
                .center_y()
                .role("status")
                // ChatLoader hardcodes this English prefix.
                .label(format!("Assistant status: {label}"))
                .child(crate::assistant::motion::loader(
                    app,
                    tk,
                    crate::assistant::motion::activity(m),
                    tk.r(1.25),
                ))
                .child(text(label).font(tk.txs(400.0)).color(tk.muted_fg)),
        );
    }
    // Keep an empty turn visible, including in restored chats. Never add
    // this local explanation to the conversation sent on the next turn.
    if m.status == MsgStatus::Done
        && m.content.trim().is_empty()
        && !has_work
        && m.tool_calls.is_empty()
        && m.notices.is_empty()
        && m.finish_reason.as_deref() != Some("tool_loop_max_iterations")
        && !m.provenance.as_ref().is_some_and(|p| {
            p["restore_point"].is_string()
                || p["write_actions"].is_array()
                || p["local_results"].as_array().is_some_and(|v| !v.is_empty())
        })
    {
        c = c.child(
            text(t("assistant:message.noAnswer"))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .wrap()
                .role("status"),
        );
    }
    if m.status == MsgStatus::Error {
        c = c.child(failure(app, tk, m, &key));
    }
    if let Some(writes) = m
        .provenance
        .as_ref()
        .and_then(|p| p["write_actions"].as_array())
        .filter(|v| !v.is_empty())
    {
        c = c.child(change_history(app, tk, &key, writes));
    }
    if let Some(point) = m
        .provenance
        .as_ref()
        .and_then(|p| p["restore_point"].as_str())
    {
        let shortcut = |id: &str, label: &str, suffix: &str| {
            let id = id.to_owned();
            button::button(
                tk,
                format!("{key}-restore-{suffix}"),
                Variant::Outline,
                Size::Xs,
                None,
                &t(label),
                true,
            )
            .on_press(move |a: &mut App| crate::settings::data::review_point(a, &id))
        };
        let mut actions = row().flex_wrap().gap(tk.r(0.5)).child(shortcut(
            point,
            "settings:backup.beforeTurn",
            "turn",
        ));
        if app
            .assistant
            .messages
            .iter()
            .rev()
            .find(|msg| {
                msg.provenance
                    .as_ref()
                    .is_some_and(|p| p["restore_point"].is_string())
            })
            .is_some_and(|last| last.id == m.id)
            && let Some(first) = app
                .assistant
                .messages
                .iter()
                .find_map(|msg| msg.provenance.as_ref()?["restore_point"].as_str())
            && first != point
        {
            actions = actions.child(shortcut(first, "settings:backup.beforeChat", "chat"));
        }
        c = c.child(actions);
    }
    if m.status == MsgStatus::Cancelled {
        c = c.child(
            text(t("assistant:message.stoppedByUser"))
                .font(tk.txs(400.0).italic())
                .color(tk.muted_fg)
                .mt(tk.r(0.25)),
        );
    }
    // Out of rounds before it finished: one quiet line, and one way to go on. Only on the chat's
    // last answer while nothing runs; an answer with no text still says why it ended.
    if crate::assistant::chat::paused_at(app, &m.id) {
        let enabled = crate::assistant::chat::can_keep_going(app);
        let mut go = button::button(
            tk,
            format!("{key}-keep-going"),
            Variant::Outline,
            Size::Xs,
            None,
            &t("assistant:message.keepGoing"),
            enabled,
        );
        if enabled {
            go = go.on_press(crate::assistant::chat::keep_going);
        }
        c = c.child(
            col()
                .w_full()
                .mt(tk.r(0.375))
                .gap(tk.r(0.5))
                .child(
                    text(t("assistant:message.paused"))
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg)
                        .wrap()
                        .role("status"),
                )
                .child(row().child(go)),
        );
    }
    if !visuals.is_empty() && !streaming {
        c = c.child(visual::reply_footer(tk, &key, &visuals));
    }
    if streaming {
        return c;
    }
    let receipt = provenance(m);
    if answer.is_none() && receipt.is_none() {
        return c;
    }
    let mut actions = row().mt(tk.r(0.375)).gap(tk.r(0.375)).center_y();
    if let Some(answer) = answer {
        let copy_key = format!("{key}-copy");
        let copied = button::copied(&app.assistant.thread.copied, &copy_key, app.clock);
        let mark_key = copy_key.clone();
        actions = actions.group_opacity(0.0, 1.0).child(button::copy_button(
            tk,
            copy_key,
            Variant::Ghost,
            tk.r(1.75),
            t("assistant:message.copy"),
            copied,
            // What the reply shows as its answer; the notes it wrote while working stay
            // in its work.
            answer.to_owned(),
            move |a: &mut App, until| a.assistant.thread.copied = Some((mark_key.clone(), until)),
        ));
        actions = actions.child(read_aloud(app, tk, &key, answer));
        let id = m.id.clone();
        actions = actions.child(
            round_action(
                tk,
                format!("{key}-branch"),
                &I::SPLIT,
                t("assistant:message.branch"),
                true,
            )
            .on_press(move |a: &mut App| crate::assistant::chat::branch(a, &id)),
        );
    }
    let info = format!("{key}-info");
    let open = super::is_open(app, &info, false);
    if receipt.is_some() {
        actions = actions.child(
            round_action(
                tk,
                info.clone(),
                &I::INFO,
                t("assistant:provenance.details"),
                true,
            )
            .expanded(open)
            .on_press(move |a: &mut App| super::toggle(a, &info, false)),
        );
    }
    c = c.child(actions);
    if open && let Some(details) = receipt {
        c = c.child(
            text(details)
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap_anywhere(),
        );
    }
    c
}

/// Saved chat history can navigate to a particular edit. Only the transaction
/// panel reads its current state and offers a confirmed field or event revert.
fn change_history(app: &App, tk: &Tk, key: &str, writes: &[Value]) -> El {
    let toggle = format!("{key}-edits");
    let open = super::is_open(app, &toggle, false);
    let mut list = col().w_full().gap(tk.r(0.375)).child(
        button::button(
            tk,
            toggle.clone(),
            Variant::Ghost,
            Size::Xs,
            Some(if open {
                &I::CHEVRON_DOWN
            } else {
                &I::CHEVRON_RIGHT
            }),
            &tc("settings:backup.writeCalls", writes.len(), &[]),
            true,
        )
        .on_press(move |a: &mut App| super::toggle(a, &toggle, false)),
    );
    if open {
        for (i, write) in writes.iter().enumerate() {
            let Some(name) = write["tool"].as_str() else {
                continue;
            };
            let area = match name {
                "ui.chat_files.wallets.apply" => "wallets",
                "ui.chat_files.reference.apply" => "attachments",
                _ => name
                    .strip_prefix("ui.")
                    .and_then(|rest| rest.split('.').next())
                    .unwrap_or(""),
            };
            let area_key = format!("assistant:work.area.{area}");
            let label = if crate::i18n::has(&area_key) {
                t(&area_key)
            } else {
                name.to_owned()
            };
            let mut line = row().w_full().center_y().gap(tk.r(0.375)).child(
                text(format!("{}. {label}", i + 1))
                    .font(tk.txs(500.0))
                    .color(tk.muted_fg)
                    .help(name.to_owned()),
            );
            if let (Some(tx), Some(event)) =
                (write["transaction"].as_str(), write["event"].as_str())
            {
                let (tx, event) = (tx.to_owned(), event.to_owned());
                line = line.child(
                    button::button(
                        tk,
                        format!("{key}-history-{i}"),
                        Variant::Outline,
                        Size::Xs,
                        Some(&I::HISTORY),
                        &t("settings:backup.reviewEdit"),
                        true,
                    )
                    .on_press(move |a: &mut App| {
                        super::open_transaction(a, &tx);
                        if let Some(detail) = a.detail.open.as_mut().filter(|o| o.query == tx) {
                            detail.history_open = true;
                            detail.history_focus = Some(event.clone());
                            detail.expanded = vec![event.clone()];
                        }
                    }),
                );
            }
            list = list.child(line);
        }
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receipts_do_not_call_old_cloud_tags_or_unknown_destinations_local() {
        let mut m = Msg::new("a", crate::assistant::model::Role::Assistant, "Reply");
        for id in ["example:cloud", "example-cloud:latest"] {
            m.provenance = Some(
                serde_json::json!({"model":id, "privacy_receipt":{"provider_kind":"local", "remote_provider":false}}),
            );
            let label = provenance(&m).unwrap();
            assert!(label.contains(&t("assistant:provenance.remoteProvider")));
            assert!(!label.contains(&t("assistant:provenance.localProvider")));
        }
        m.provenance = Some(serde_json::json!({"privacy_receipt":{"provider_kind":"local"}}));
        assert!(
            !provenance(&m)
                .unwrap_or_default()
                .contains(&t("assistant:provenance.localProvider"))
        );
    }

    #[test]
    fn calculation_rows_only_resolve_complete_unambiguous_wallet_labels() {
        let wallets = [Value::from("W1 = Summit"), Value::from("W2 = Reserve")];
        assert_eq!(
            comparison_rows("W1 | One spare\nW2 | Unknown", &wallets).unwrap(),
            [("Summit", "One spare"), ("Reserve", "Unknown")]
        );
        for output in [
            "W1 | One spare",
            "W2 | One spare\nW1 | Unknown",
            "W1 | One\nW1 | Unknown",
            "W1 | One\nW2 | Two | Three",
            "W1 | Depends on W2-K1\nW2 | One",
            "W1 can lose a key.",
        ] {
            assert!(comparison_rows(output, &wallets).is_none());
        }
        assert!(
            comparison_rows(
                "W1 | One\nW2 | Two",
                &[Value::from("W1 = Same"), Value::from("W2 = Same")]
            )
            .is_none()
        );
        assert_eq!(
            comparison_rows("Jan | 1.001\nFeb | -1.009", &[]).unwrap()[1],
            ("Feb", "-1.009")
        );
    }

    #[test]
    fn edit_waits_for_recipient_review_before_rewinding() {
        use crate::assistant::{chat, model::Role};
        for id in ["first", "later"] {
            let mut app = chat::tests::ready_app();
            app.assistant.book = chat::book_now(&app);
            app.assistant.messages = vec![
                Msg::new("first", Role::User, "First"),
                Msg::new("answer", Role::Assistant, "Reply"),
                Msg::new("later", Role::User, "Later"),
            ];
            chat::accept_recipient(&mut app);
            app.assistant.selection.as_mut().unwrap().1 = "another-model".to_owned();
            app.assistant.thread.editing = Some((id.into(), TextEdit::new("Revised")));
            confirm_edit(&mut app);
            assert_eq!(app.assistant.messages.len(), 3);
            assert_eq!(
                app.assistant.thread.editing.as_ref().unwrap().1.text,
                "Revised"
            );
            assert!(app.assistant.turn.is_none());
            chat::accept_recipient(&mut app);
            confirm_edit(&mut app);
            assert_eq!(app.assistant.turn.as_ref().unwrap().prompt, "Revised");
            assert!(app.assistant.thread.editing.is_none());
        }
    }

    #[test]
    fn a_paused_turn_without_text_can_open_its_privacy_receipt() {
        fn view(app: &App, _: &mut rune::Cx<App>) -> El {
            let mut msg = Msg::new("paused", crate::assistant::model::Role::Assistant, "");
            msg.finish_reason = Some("tool_loop_max_iterations".into());
            msg.provenance = Some(serde_json::json!({"privacy_receipt":{
                "remote_provider":true,"tools_denied":2,"cross_book_data_disclosed":true
            }}));
            assistant(app, &app.tk(), &msg, &mut vec![], &[])
        }
        let size = (580.0, 260.0);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "receipt",
            size,
            crate::app::tests::quiet_app,
            view,
        ))
        .headless_runtime(size, rune::Env::new(true, 1.0));
        rt.frame(0.);
        assert!(rt.find("asst-msg-paused-copy").is_none());
        assert!(rt.find("asst-msg-paused-speak").is_none());
        assert!(rt.find("asst-msg-paused-info").is_some());
        rt.click("asst-msg-paused-info");
        rt.frame(0.);
        let disclosure = t("assistant:provenance.crossBookRead");
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref().is_some_and(|s| s.contains(&disclosure)))
        );
        let blank = Msg::new("restored", crate::assistant::model::Role::Assistant, " \n");
        assert!(work_log(&blank).answer.is_none());
    }

    #[test]
    fn checkpoints_split_only_when_valid() {
        let ok = "Done.\n```json\n{\"review_checkpoint\": {\"workspace_id\": \"w\", \"input_version\": 3}}\n```\n";
        assert_eq!(
            split_checkpoint(ok),
            (
                "Done.\n",
                Some("{\"review_checkpoint\": {\"workspace_id\": \"w\", \"input_version\": 3}}")
            )
        );
        let other = "Done.\n```json\n{\"foo\": 1}\n```";
        assert_eq!(split_checkpoint(other), (other, None));
        assert_eq!(split_checkpoint("plain"), ("plain", None));
    }
}
