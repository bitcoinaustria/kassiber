//! Assistant menu, local chat history, recent chats and Markdown export.

use rune::{Align, El, Side, Tx, col, row, text};

use super::Menu;
use super::model::{MsgStatus, Role};
use crate::app::{App, Load};
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::Variant;
use crate::ui::{Cut, ic, oneline};

/// A visible marker in either size, even with the actions menu closed.
pub(super) fn incognito_marker(app: &App, tk: &Tk) -> El {
    let title = [
        t("assistant:page.incognitoActiveTitle"),
        incognito_scope(app).unwrap_or_default(),
        t("assistant:page.incognitoTurnOff"),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" ");
    crate::ui::icon_button(
        tk,
        "asst-incognito-marker",
        &I::EYE_OFF,
        &t("assistant:page.incognito"),
    )
    .help(title)
    .on_press(|s: &mut App| s.assistant.incognito = false)
}

/// `useIncognitoScope`: what the selected provider itself keeps, said next to Incognito.
fn incognito_scope(app: &App) -> Option<String> {
    let (provider, _) = app.assistant.selection.as_ref()?;
    let providers = app.assistant.providers.ready()?;
    let p = providers.iter().find(|p| &p.name == provider)?;
    let key = if p.kind == "local" {
        "local"
    } else if p.base_url.starts_with("copilot-cli://") {
        "copilot"
    } else if p.base_url.starts_with("opencode-cli://") && cfg!(target_os = "windows") {
        "opencodeWindows"
    } else if p.is_cli() {
        "cli"
    } else {
        "remote"
    };
    Some(t(&format!("assistant:page.incognitoScope.{key}")))
}

/// The More actions menu (`align="end" min-w-52`).
pub(super) fn more_menu(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    let a = &app.assistant;
    let mut pp = crate::ui::popup::Popup::menu("asst-more", |s: &mut App| s.assistant.menu = None)
        .list_key("asst-more-menu");
    let mut list = col()
        .w(tk.r(13.0))
        .padding(tk.r(0.25))
        .label(t("assistant:page.moreActions"));
    if a.session_id.is_none() {
        let title = [
            t("assistant:page.incognitoTitle"),
            incognito_scope(app).unwrap_or_default(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
        let mut item = crate::shell::menu_row(
            tk,
            "asst-menu-incognito",
            Some(&I::EYE_OFF),
            &t("assistant:page.incognito"),
            None,
        )
        .role("menuitemcheckbox")
        .checked(a.incognito)
        .help(title)
        // Keeps the menu open so the toggle state is visible.
        .on_press(|s: &mut App| s.assistant.incognito = !s.assistant.incognito);
        if a.incognito {
            item = item.child(ic(&I::CHECK, tk.r(1.0), tk.primary));
        }
        list = list.child(pp.prepare(
            item,
            "asst-menu-incognito",
            t("assistant:page.incognito"),
            true,
            false,
        ));
    }
    if !super::chat::private(app)
        && let Some((page, on)) = super::tray::page_option(app)
    {
        let key = "asst-menu-page";
        let label = tr("assistant:composer.sharePage", &[("page", page)]);
        let mut item = crate::shell::menu_row(tk, key, Some(&I::LAYOUT_DASHBOARD), &label, None)
            .role("menuitemcheckbox")
            .checked(on)
            .on_press(super::tray::toggle_page);
        if on {
            item = item.child(ic(&I::CHECK, tk.r(1.0), tk.primary));
        }
        list = list.child(pp.prepare(item, key, label, true, false));
    }
    let files_open = a.menu == Some(Menu::Files) && !a.chat_files.is_empty();
    if !a.chat_files.is_empty() {
        let key = "asst-menu-files";
        let title = t("assistant:composer.chatFiles.title");
        let mut row = crate::shell::menu_row(tk, key, Some(&I::PAPERCLIP), &title, None).child(ic(
            &I::CHEVRON_RIGHT,
            tk.r(1.0),
            tk.muted_fg,
        ));
        if files_open {
            row = row.fill(tk.accent);
        }
        let trigger =
            crate::ui::popup::sub_trigger(row, files_open, "asst-sent-file-0", |s: &mut App| {
                s.assistant.menu = Some(Menu::Files);
            });
        list = list.child(pp.prepare(trigger, key, title, true, false));
    }
    let history_open = a.menu == Some(Menu::History);
    let hist_l = t("assistant:history.trigger");
    let mut hist =
        crate::shell::menu_row(tk, "asst-menu-history", Some(&I::HISTORY), &hist_l, None)
            .child(ic(&I::CHEVRON_RIGHT, tk.r(1.0), tk.muted_fg));
    if history_open {
        hist = hist.fill(tk.accent);
    }
    // `DropdownMenuSub`: hover, a press, ArrowRight or Enter open it.
    let hist =
        crate::ui::popup::sub_trigger(hist, history_open, "asst-history-open-0", |s: &mut App| {
            if s.assistant.menu != Some(Menu::History) {
                super::open_history(s);
            }
        });
    list = list.child(pp.prepare(hist, "asst-menu-history", hist_l, true, false));
    if !a.messages.is_empty() {
        let export = t("assistant:page.exportChat");
        let item = crate::shell::menu_row(tk, "asst-export", Some(&I::DOWNLOAD), &export, None)
            .on_press(|s: &mut App, tx: &mut Tx| {
                s.assistant.menu = None;
                export_chat(s, tx, false);
            });
        list = list.child(pp.prepare(item, "asst-export", export, true, false));
        if !app.prefs.hide_sensitive() {
            let label = t("assistant:page.exportTrace");
            let item = crate::shell::menu_row(tk, "asst-trace", Some(&I::DOWNLOAD), &label, None)
                .on_press(|s: &mut App, tx: &mut Tx| {
                    s.assistant.menu = None;
                    export_chat(s, tx, true);
                });
            list = list.child(pp.prepare(item, "asst-trace", label, true, false));
        }
        let l = t("assistant:page.clearChat");
        list = list.child(crate::shell::menu_sep(tk)).child(pp.prepare(
            destructive_item(tk, "asst-menu-clear", &l).on_press(super::reset),
            "asst-menu-clear",
            l,
            true,
            false,
        ));
    }
    layer.push(rune_kit::scrim(
        "asst-more-scrim".to_owned(),
        |s: &mut App| s.assistant.menu = None,
    ));
    let (list, keys) = pp.finish_custom(list);
    let surface = keys
        .attach_to_list(crate::shell::glass(tk, list))
        .modal(true, |s: &mut App| s.assistant.menu = None)
        .focus_return("asst-more");
    layer.push(crate::shell::anchored(
        tk,
        surface,
        "asst-more",
        rune_kit::Placement::BottomEnd,
        4.0,
    ));
    if history_open {
        history_submenu(app, tk, layer);
    } else if files_open {
        files_submenu(app, tk, layer);
    }
}

fn files_submenu(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    let mut popup = crate::ui::popup::Popup::sub(
        crate::ui::popup::Kind::Menu,
        "asst-more",
        "asst-menu-files",
        |s: &mut App| s.assistant.menu = None,
        |s: &mut App| s.assistant.menu = Some(Menu::More),
    );
    let mut rows = col().w_full();
    for (i, file) in app.assistant.chat_files.iter().enumerate() {
        let label = tr(
            "assistant:composer.chatFiles.removeNamed",
            &[("filename", &file.view.filename)],
        );
        let id = file.key.clone();
        let row = super::composer::chat_file_row(tk, &file.view, label)
            .on_press(move |s: &mut App| super::chat::remove_chat_file(s, &id));
        rows = rows.child(popup.prepare(
            row,
            format!("asst-sent-file-{i}"),
            file.view.filename.clone(),
            true,
            false,
        ));
    }
    let list = col()
        .w(tk.r(20.))
        .padding(tk.r(0.25))
        .label(t("assistant:composer.chatFiles.title"))
        .child(
            col()
                .w_full()
                .max_h(tk.r(22.))
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(rows),
        );
    let (list, keys) = popup.finish_custom(list);
    layer.push(
        keys.attach_to_list(crate::shell::glass(tk, list))
            .anchored("asst-menu-files", Side::Left, Align::Start, 4.)
            .transition(crate::shell::popover_enter(tk, Side::Left, Align::Start)),
    );
}

/// `DropdownMenuItem variant="destructive"`.
pub fn destructive_item(tk: &Tk, key: &str, label: &str) -> El {
    row()
        .key(key.to_owned())
        .w_full()
        .px(tk.r(0.5))
        .py(tk.r(0.375))
        .gap(tk.r(0.5))
        .center_y()
        .radius(tk.r(0.25))
        .hover(tk.destructive.alpha(if tk.dark { 0.2 } else { 0.1 }))
        .focus_highlight(tk.destructive.alpha(if tk.dark { 0.2 } else { 0.1 }))
        .role("menuitem")
        .label(label.to_owned())
        .focusable(true)
        .child(ic(&I::TRASH_2, tk.r(1.0), tk.destructive))
        .child(
            text(label.to_owned())
                .font(tk.tsm(400.0))
                .color(tk.destructive)
                .wrap_anywhere()
                .shrink(),
        )
}

/// `ChatHistoryPanel`'s submenu (`max-h-96 w-80`): saved chats with resume and delete.
fn history_submenu(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    let a = &app.assistant;
    let mut pp = crate::ui::popup::Popup::sub(
        crate::ui::popup::Kind::Menu,
        "asst-more",
        "asst-menu-history",
        |s: &mut App| s.assistant.menu = None,
        |s: &mut App| s.assistant.menu = Some(Menu::More),
    )
    .list_key("asst-history-menu");
    let mut list = col()
        .w(tk.r(20.0))
        .padding(tk.r(0.25))
        .label(t("assistant:history.savedChats"));
    list = list
        .child(crate::shell::menu_label(
            tk,
            &t("assistant:history.savedChats"),
        ))
        .child(crate::shell::menu_sep(tk));
    // A column, so the note wraps at the menu's width (a row lets it run its full length).
    let note = |s: String| {
        col()
            .w_full()
            .px(tk.r(0.5))
            .py(tk.r(0.75))
            .child(text(s).font(tk.tsm(400.0)).color(tk.muted_fg).wrap())
    };
    match &a.sessions {
        Load::Loading | Load::Idle => list = list.child(note(t("assistant:history.loading"))),
        Load::Failed(_) => list = list.child(note(t("assistant:history.disabled"))),
        Load::Ready(l) if l.sessions.is_empty() => {
            list = list.child(note(if l.history_enabled {
                t("assistant:history.empty")
            } else {
                t("assistant:history.disabled")
            }))
        }
        Load::Ready(l) => {
            let mut rows = col().w_full();
            for (i, s) in l.sessions.iter().enumerate() {
                let current = a.session_id.as_deref() == Some(s.id.as_str());
                let title = if current {
                    format!("{} {}", s.title, t("assistant:history.current"))
                } else {
                    s.title.clone()
                };
                let meta = tr(
                    "assistant:history.entryMeta",
                    &[
                        ("date", &medium_datetime(&s.updated_at)),
                        (
                            "messages",
                            &tc(
                                "assistant:history.messageCount",
                                s.message_count as usize,
                                &[],
                            ),
                        ),
                    ],
                );
                let id = s.id.clone();
                let del = s.id.clone();
                let resume_l = title.clone();
                let resume = col()
                    .grow(1.0)
                    .min_w(0.0)
                    .role("menuitem")
                    .label(title.clone())
                    .focusable(!a.streaming)
                    .disabled(a.streaming)
                    .opacity(if a.streaming { 0.5 } else { 1.0 })
                    .on_press(move |s: &mut App| super::resume(s, &id))
                    .child(
                        oneline::revealed(title, Cut::End)
                            .font(tk.tsm(500.0))
                            .color(tk.fg),
                    )
                    .child(
                        oneline::line(meta, Cut::End)
                            .font(tk.txs(400.0))
                            .color(tk.muted_fg),
                    );
                let resume = pp.prepare(
                    resume,
                    format!("asst-history-open-{i}"),
                    resume_l,
                    !a.streaming,
                    current,
                );
                let trash = crate::ui::button::icon_button(
                    tk,
                    format!("asst-history-del-{i}"),
                    Variant::Ghost,
                    tk.r(1.75),
                    &I::TRASH_2,
                    tk.r(0.875),
                    tr("assistant:history.deleteChat", &[("title", &s.title)]),
                )
                .on_press(move |s: &mut App| super::delete_session(s, &del));
                rows = rows.child(
                    row()
                        .key(format!("asst-history-row-{i}"))
                        .w_full()
                        .gap(tk.r(0.5))
                        .px(tk.r(0.5))
                        .py(tk.r(0.375))
                        .radius(tk.r(0.25))
                        .hover(tk.accent)
                        .child(resume)
                        .child(trash),
                );
            }
            list = list.child(
                col()
                    .w_full()
                    .max_h(tk.r(24.0) - tk.r(3.0))
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(rows),
            );
        }
    }
    if let Some(e) = &a.resume_error {
        list = list.child(
            row().w_full().px(tk.r(0.5)).py(tk.r(0.5)).child(
                text(e.clone())
                    .font(tk.txs(400.0))
                    .color(tk.destructive)
                    .wrap_anywhere()
                    .shrink(),
            ),
        );
    }
    let (list, keys) = pp.finish_custom(list);
    // Non-modal beside the modal More menu (Radix's sub content), so the parent stays live.
    let surface = keys.attach_to_list(crate::shell::glass(tk, list));
    layer.push(
        surface
            .anchored("asst-menu-history", Side::Left, Align::Start, 4.0)
            .transition(crate::shell::popover_enter(tk, Side::Left, Align::Start)),
    );
}

/// `toLocaleString({dateStyle: "medium", timeStyle: "short"})`: `Nov 14, 2026, 4:42 PM` /
/// `14.11.2026, 16:42` (UTC; this app has no time zone database).
pub fn medium_datetime(ts: &str) -> String {
    let Some(day) = crate::format::Day::parse(ts) else {
        return ts.to_owned();
    };
    let hm = ts.get(11..16).unwrap_or("00:00");
    let (h, m) = (
        hm.get(0..2)
            .and_then(|h| h.parse::<u32>().ok())
            .unwrap_or(0),
        hm.get(3..5).unwrap_or("00"),
    );
    if crate::i18n::lang().is_german() {
        format!("{:02}.{:02}.{}, {h:02}:{m}", day.d, day.m, day.y)
    } else {
        let (h12, ap) = match h {
            0 => (12, "AM"),
            1..=11 => (h, "AM"),
            12 => (12, "PM"),
            _ => (h - 12, "PM"),
        };
        format!("{}, {h12}:{m}\u{202f}{ap}", day.long_ui())
    }
}

/// `RecentChats`: the three most recent saved chats, one click from continuing.
pub fn recent_chats(app: &App, tk: &Tk) -> El {
    let a = &app.assistant;
    let mut list = col().w_full();
    for (i, s) in a.recent.iter().enumerate() {
        let id = s.id.clone();
        let date = crate::format::Day::parse(&s.updated_at)
            .map(|d| d.month_day_ui())
            .unwrap_or_else(|| s.updated_at.clone());
        list = list.child(
            row()
                .key(format!("asst-recent-{i}"))
                .w_full()
                .gap(tk.r(0.625))
                .center_y()
                .radius(tk.r(0.5))
                .px(tk.r(0.75))
                .py(tk.r(0.5))
                .hover(tk.muted)
                .role("button")
                .label(s.title.clone())
                .focusable(!a.streaming)
                .disabled(a.streaming)
                .on_press(move |s: &mut App| super::resume(s, &id))
                .child(ic(&I::HISTORY, tk.r(0.875), tk.muted_fg))
                .child(
                    oneline::revealed(s.title.clone(), Cut::End)
                        .font(tk.tsm(400.0))
                        .color(tk.fg)
                        .grow(1.0),
                )
                .child(text(date).font(tk.txs(400.0)).color(tk.muted_fg)),
        );
    }
    col()
        .w_full()
        .max_w(tk.r(28.0))
        .child(
            row().w_full().mb(tk.r(0.375)).px(tk.r(0.75)).child(
                text(t("assistant:page.recentChats"))
                    .font(tk.txs(500.0))
                    .color(tk.muted_fg),
            ),
        )
        .child(list)
}

/// `saveChatExport`: the transcript as Markdown, to a file the user names. Local only.
fn export_chat(app: &mut App, tx: &mut Tx, trace: bool) {
    if app.assistant.messages.is_empty() || (trace && (app.locked || app.prefs.hide_sensitive())) {
        return;
    }
    let now = crate::format::now_secs();
    let day = crate::format::Day::from_epoch_days((now / 86_400.0).floor() as i64);
    let secs = now.rem_euclid(86_400.0) as u64;
    let iso = format!(
        "{}T{:02}:{:02}:{:02}.{:03}Z",
        day.iso(),
        secs / 3600,
        secs / 60 % 60,
        secs % 60,
        ((now.fract()) * 1000.0) as u64
    );
    let (contents, ext, label) = if trace {
        (trace_jsonl(app), "jsonl", "JSON Lines")
    } else {
        (export_markdown(app, &iso), "md", "Markdown")
    };
    let options = rune::FileDialogOptions {
        title: t(if trace {
            "assistant:page.exportTrace"
        } else {
            "assistant:page.exportChat"
        }),
        file_name: Some(format!("kassiber-chat-{}.{ext}", day.iso())),
        ..Default::default()
    }
    .filter(label, &[ext]);
    tx.save_file(options, move |_a: &mut App, result, _tx| {
        if let Ok(Some(path)) = result {
            // `toastopen`: owner request over the web (which confirms nothing): "File saved"
            // with Open / Show in Finder once the transcript is written.
            if std::fs::write(&path, &contents).is_ok() {
                crate::toastopen::file_saved(_a, &path, "chat-export");
            }
        }
    });
}

// Export the same bounded records the UI received, never staging grants,
// local file paths, reasoning segments or the transport envelopes.
fn trace_jsonl(app: &App) -> String {
    use serde_json::json;
    let mut out = String::new();
    for (index, m) in app.assistant.messages.iter().enumerate() {
        let decisions = app.assistant.thread.decided.get(&m.id);
        let calls = m
            .tool_calls
            .iter()
            .map(|c| {
                let decision = decisions.and_then(|d| d.get(&c.call_id));
                json!({"call_id":c.call_id,"name":c.name,"kind":c.kind_class,
                "status":format!("{:?}",c.status).to_lowercase(),"arguments":c.arguments,
                "result":c.result,"reason":c.reason,"approval":c.approval,
                "needs_consent":c.needs_consent || decision.is_some(),
                "user_choice":decision.map(|d|&d.decision),
                "review_preview":c.review_preview,"egresses":decision.map(|d|d.consent.egresses)})
            })
            .collect::<Vec<_>>();
        let timeline = m
            .flow
            .iter()
            .filter_map(|f| match f {
                super::model::Flow::Text(start, end) => Some(json!({"text_bytes":[start,end]})),
                super::model::Flow::Call(id) => Some(json!({"call_id":id})),
                super::model::Flow::Seg(_) => None,
            })
            .collect::<Vec<_>>();
        let row = json!({"timeline":timeline,"schema_version":1,"index":index,"role":format!("{:?}",m.role).to_lowercase(),
            "content":m.content,"status":format!("{:?}",m.status).to_lowercase(),
            "provider":m.provider,"model":m.model,"tool_calls":calls,"finish_reason":m.finish_reason,
            "error_code":m.error_code,"error_message":m.error_message,"provenance":m.provenance});
        out.push_str(&row.to_string());
        out.push('\n');
    }
    out
}

/// `buildChatExportMarkdown`.
pub fn export_markdown(app: &App, iso: &str) -> String {
    let json = |v: &serde_json::Value| {
        let s = v.to_string();
        if s.chars().count() > 4000 {
            format!("{}...<truncated>", s.chars().take(4000).collect::<String>())
        } else {
            s
        }
    };
    let transcript: Vec<String> = app
        .assistant
        .messages
        .iter()
        .map(|m| {
            let status = match m.status {
                MsgStatus::Done => String::new(),
                MsgStatus::Pending => " (pending)".into(),
                MsgStatus::Streaming => " (streaming)".into(),
                MsgStatus::Error => " (error)".into(),
                MsgStatus::Cancelled => " (cancelled)".into(),
            };
            let header = format!(
                "## {}{status}",
                if m.role == Role::User {
                    "You"
                } else {
                    "Kassiber"
                }
            );
            let body = if !m.content.is_empty() {
                m.content.clone()
            } else if let Some(e) = &m.error_message {
                e.clone()
            } else if m.status == MsgStatus::Cancelled {
                "Stopped by user.".into()
            } else {
                String::new()
            };
            let mut tools = String::new();
            if !m.tool_calls.is_empty() {
                let mut lines = vec![String::new(), "Tools:".into()];
                for c in &m.tool_calls {
                    let st = format!("{:?}", c.status).to_lowercase();
                    lines.push(format!(
                        "- {}: {}",
                        c.name,
                        if st == "awaitingconsent" {
                            "awaiting_consent".into()
                        } else {
                            st
                        }
                    ));
                    if let Some(policy) = &c.approval {
                        lines.push(format!("  Approval: {policy}"));
                    }
                    if let Some(choice) = app
                        .assistant
                        .thread
                        .decided
                        .get(&m.id)
                        .and_then(|d| d.get(&c.call_id))
                    {
                        lines.push(format!("  User choice: {}", choice.decision));
                    }
                    if c.arguments.as_object().is_some_and(|o| !o.is_empty()) {
                        lines.push(format!("  Arguments: {}", json(&c.arguments)));
                    }
                    if let Some(r) = c.result.as_ref().filter(|r| !r.is_null()) {
                        lines.push(format!("  Result: {}", json(r)));
                    }
                    if let Some(r) = &c.reason {
                        lines.push(format!("  Reason: {r}"));
                    }
                }
                tools = lines.join("\n");
            }
            let prov = m
                .provenance
                .as_ref()
                .map(|p| ["".to_owned(), "Provenance:".into(), json(p)].join("\n"))
                .unwrap_or_default();
            format!("{header}\n\n{body}{tools}{prov}")
        })
        .collect();
    format!(
        "# Kassiber chat export\n\nExported: {iso}\n\n{}\n",
        transcript.join("\n\n---\n\n")
    )
}

#[test]
fn trace_keeps_calculation_order_and_consent_without_reasoning() {
    use super::{chat, model::Msg, stream};
    use serde_json::json;
    let mut a = chat::tests::ready_app();
    a.assistant.synthetic = true;
    let mut m = Msg::new("one", Role::Assistant, "");
    stream::append_thinking(&mut m, "private reasoning");
    stream::append_text(&mut m, "Checking");
    let body = "1+".repeat(2500) + "2";
    let consent = json!({"name":"ui.review.apply","call_id":"approve","arguments_preview":{},"can_allow_session":false});
    for record in [
        json!({"kind":"ai.chat.tool_call","data":{"name":"execute_javascript","call_id":"arith","arguments":{"body":body},"approval":"not_needed"}}),
        json!({"kind":"ai.chat.tool_result","data":{"call_id":"arith","ok":true,"message":"2502"}}),
        json!({"kind":"ai.chat.tool_consent_required","data":consent}),
    ] {
        stream::apply_record(&mut m, &record, false)
    }
    a.assistant.messages = vec![m];
    a.assistant
        .pending_consents
        .push(stream::consent_request(&consent).unwrap());
    chat::send_consent(&mut a, "approve", "deny");
    let data = trace_jsonl(&a);
    assert!(!data.contains("private reasoning"));
    let row: serde_json::Value = serde_json::from_str(&data).unwrap();
    assert_eq!(row["tool_calls"][0]["arguments"]["body"], body);
    assert_eq!(row["tool_calls"][0]["result"], "2502");
    assert_eq!(row["tool_calls"][1]["user_choice"], "deny");
    assert_eq!(row["timeline"][1]["call_id"], "arith");
    assert!(export_markdown(&a, "now").contains("User choice: deny"));
}
