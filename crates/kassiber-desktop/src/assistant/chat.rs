//! The conversation engine: `AssistantSessionProvider` + `useAiChatStream` on `app.assistant`.
//!
//! A turn is one streaming `ai.chat` request. Its progress records (`ai.chat.status`, `.delta`,
//! `.tool_call`, `.tool_result`, `.tool_consent_required`) update the running assistant message
//! through `stream::apply_record`; the terminal record ends it. Stop sends `ai.chat.cancel` for
//! the running request and drops its late records. Approvals answer with `ai.tool_call.consent`;
//! changing permission stops the running answer and holds its queue.
//!
//! Book binding (docs/reference/ai.md): every turn names the book it was asked in
//! (`expected_scope`); a conversation belongs to the book of its first turn, file or reopened
//! chat, and opening another book starts a fresh one. Queued questions, parked handoffs and pins
//! carry the book they were made in and never run in another.
//!
//! The queue: a question submitted while an answer streams (or the book is loading) waits in
//! `app.assistant.queued`, shown as a row of the queue tray above the composer
//! (`composer::queue_tray`). Each row can be sent now (the running answer stops and this one
//! goes next), edited (back into the composer), removed or moved to the front. ⌘↩ (Ctrl+Enter
//! off macOS) in the composer is Send now for the first row (`composer::send_now_key`); the
//! row's tooltip names it. Stop ends the running answer and the next queued question is sent.
//!
//! Files: the composer holds the files the next message adds (`files`). A submitted message
//! takes the ready ones with it, into the queue or straight into its turn; once a turn carried
//! them they are the chat's (`chat_files`) and every later turn names their tokens again, as
//! the daemon resolves attachments per turn. The chat holds eight in all (`file_count`). The Attachments menu removes any of
//! them (`remove_chat_file`): a removed file's token is not named again.
//!
//! Every AI kind here is sent only from the user's own action (Enter, Send, Approve, Stop, a
//! permission change while an answer runs), and never while AI features are off.

use std::collections::HashMap;

use rune::TextEdit;
use serde_json::{Value, json};

use super::model::{AttachmentView, ChatFile, FileState, Msg, MsgStatus, Role};
use super::stream;
use super::{Focus, PermissionMode};
use crate::app::{App, Reply, ToastTone};
use crate::i18n::{t, tc};

/// The open book's ids (`AssistantBookScope`): workspace, profile.
pub type Book = (String, String);

/// `bookNow().scope`: the open book, once its ids are known.
pub fn book_now(app: &App) -> Option<Book> {
    let p = app.read("ui.profiles.snapshot")?;
    let w = p.get("activeWorkspaceId")?.as_str()?.to_owned();
    let pr = p.get("activeProfileId")?.as_str()?.to_owned();
    Some((w, pr))
}

pub fn scope_json(b: &Book) -> Value {
    json!({"workspace_id": b.0, "profile_id": b.1})
}

/// `sameBook(made, now)`: an unknown open book (ids loading) does not count as another.
fn same_book(made: &Book, now: Option<&Book>) -> bool {
    now.is_none_or(|n| n == made)
}

/// The running turn (`useAiChatStream` refs).
pub struct Turn {
    pub request_id: String,
    pub assistant_id: String,
    pub user_id: String,
    pub observed: HashMap<String, (String, String)>,
    /// `persist === false` (an Incognito turn without a saved chat).
    pub no_persist: bool,
    pub provider: String,
    pub model: String,
    /// A record arrived: the daemon started it.
    pub started: bool,
    /// Cancel requested. Hold the queue until persistence and the terminal reply.
    pub stopping: bool,
    pub prompt: String,
    /// The submitted draft, so a failed dispatch can restore its exact tray.
    pub parked: Option<Parked>,
    /// Tokens this turn showed for the first time.
    pub new_files: Vec<String>,
    /// The files this turn's message brought into the chat: given back to the composer when
    /// the daemon refuses the turn before it starts.
    pub carried: Vec<ChatFile>,
    /// All attachments in the request, including files from earlier turns.
    pub sent_keys: Vec<String>,
    pub evidence: Option<super::evidence::Pending>,
}

/// Keep the same editable tray snapshot from submission through dispatch.
#[derive(Clone)]
pub struct Queued {
    pub id: String,
    /// A recovered draft requires an explicit send, even after reconnecting.
    pub held: bool,
    pub prompt: String,
    pub files: Vec<ChatFile>,
    pub parked: Parked,
}

#[derive(Clone, Debug)]
pub struct Parked {
    /// Draft selections travel with this question only, never screen context.
    pub quotes: Vec<super::quote::Span>,
    pub context: Value,
    pub book: Book,
    pub page_off: bool,
    pub file_check: bool,
    /// Page handoffs share only their own page. Ordinary questions also
    /// capture the tray's item, chart and removals, even when all are empty.
    pub selection: Option<super::tray::Selection>,
}

impl Parked {
    pub fn page(context: Value, book: Book) -> Self {
        Self {
            quotes: vec![],
            context,
            book,
            page_off: false,
            file_check: false,
            selection: None,
        }
    }

    pub fn handoff(&self) -> bool {
        self.selection.is_none()
    }

    // The label for an attachment-only check was generated for the model.
    // Restoring it as typed text would turn a retry into an ordinary chat.
    fn draft_text<'a>(&self, prompt: &'a str) -> &'a str {
        if self.file_check { "" } else { prompt }
    }
}

/// An evidence continuation's own turn.
pub struct EvidenceTurn {
    pub book: Book,
    pub context: Option<Value>,
    pub pending: super::evidence::Pending,
}

/// Requests whose reply the engine needs to match (replies carry no id; the one that just
/// finished is the one no longer pending).
#[derive(Default)]
pub struct InFlight {
    pub consents: Vec<(String, String, String, String)>,
}

/// The one of `ids` whose request is no longer pending: the reply being handled now.
fn take_finished<T>(app: &App, list: &mut Vec<(String, T)>) -> Option<T> {
    let i = list
        .iter()
        .position(|(id, _)| !app.pending.contains_key(id))?;
    Some(list.remove(i).1)
}

// ---- Readiness ---------------------------------------------------------------------------------

/// `effortSeeded`: this book's provider rows (and so the selected provider's stored default)
/// are loaded and the remembered model was checked against them (`picker::carry_selection`).
/// Until then the selection may still name another book's provider, so nothing is sent; a
/// list that failed to load leaves the chat waiting too.
pub fn effort_seeded(app: &App) -> bool {
    matches!(app.assistant.providers, crate::app::Load::Ready(_)) && app.assistant.selection_settled
}

/// Exactly which recipient the user chose when submitting this chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recipient {
    selection: Option<(String, String)>,
    row: Option<super::model::RowId>,
    model_remote: bool,
    private: bool,
    restricted: bool,
}

pub fn restricted(app: &App) -> bool {
    app.assistant.providers.ready().is_some_and(|rows| {
        rows.iter().any(|row| {
            app.assistant
                .selection
                .as_ref()
                .is_some_and(|(name, _)| name == &row.name)
                && row.raw["agent_access"] == "restricted"
        })
    })
}

pub fn private(app: &App) -> bool {
    private_in_mode(app, app.assistant.permission)
}

// Model checks can change the destination without changing the model ID
// or the server URL. Keep a pending send bound to the displayed route.
fn remote_route(app: &App) -> bool {
    use super::picker::{data, selected};
    let (Some(provider), model, _) = selected(app) else {
        return true;
    };
    if provider.kind != "tee"
        && !matches!(data::where_prompts_go(&provider), data::Where::ThisDevice)
    {
        return true;
    }
    model.as_ref().map_or_else(
        || {
            provider.kind == "local"
                && app
                    .assistant
                    .selection
                    .as_ref()
                    .is_some_and(|(_, id)| data::cloud_tagged(id))
        },
        |m| data::model_posture(&provider, m) == "remote",
    )
}

pub(super) fn private_in_mode(app: &App, mode: PermissionMode) -> bool {
    restricted(app)
        || match mode {
            PermissionMode::Approval => true,
            PermissionMode::FullAccess => false,
            PermissionMode::Auto => remote_route(app),
        }
}

pub(super) fn disclosure_hint(app: &App) -> String {
    t(
        if restricted(app) && app.assistant.permission == PermissionMode::FullAccess {
            "assistant:composer.restrictedFullHint"
        } else if restricted(app) {
            "assistant:composer.restrictedHint"
        } else if app.assistant.permission == PermissionMode::Auto && private(app) {
            "assistant:composer.autoBookHint"
        } else if private(app) {
            "assistant:composer.privateHint"
        } else if app.assistant.permission == PermissionMode::Auto {
            "assistant:composer.autoTrusted"
        } else {
            "assistant:composer.fullHint"
        },
    )
}

fn recipient(app: &App) -> Recipient {
    Recipient {
        selection: app.assistant.selection.clone(),
        row: app.assistant.selection_row.clone(),
        model_remote: remote_route(app),
        private: private(app),
        restricted: restricted(app),
    }
}

pub fn review_recipient(app: &App) -> bool {
    let a = &app.assistant;
    let history = !a.messages.is_empty() || !a.chat_files.is_empty() || a.session_id.is_some();
    (history || a.recipient.is_some() && !a.queued.is_empty())
        && a.recipient.as_ref() != Some(&recipient(app))
}

/// Only a deliberate send can open the recipient menu. Recheck the book,
/// conversation, destination and action before releasing that one request.
#[derive(Clone, PartialEq, Eq)]
enum SendAction {
    Edit(String),
    Queued(String),
    Retry(String),
    Continue,
    Evidence(Box<super::evidence::Pending>),
}

#[derive(Clone, PartialEq, Eq)]
pub struct PendingSend {
    action: SendAction,
    book: Book,
    conversation: String,
    to: Recipient,
    permission: PermissionMode,
    revision: u64,
}

impl PendingSend {
    fn new(app: &App, action: SendAction) -> Option<Self> {
        let a = &app.assistant;
        Some(Self {
            action,
            book: book_now(app)?,
            conversation: a.conversation_id.clone(),
            to: recipient(app),
            permission: a.permission,
            revision: a.prompt_revision,
        })
    }

    pub(super) fn includes_files(&self, app: &App) -> bool {
        !app.assistant.chat_files.is_empty()
            || match &self.action {
                SendAction::Evidence(pending) => pending.attachment.is_some(),
                SendAction::Queued(id) => app
                    .assistant
                    .queued
                    .iter()
                    .any(|q| &q.id == id && !q.files.is_empty()),
                _ => false,
            }
    }

    pub(super) fn current(&self, app: &App) -> bool {
        app.prefs.ai_features
            && has_model(app)
            && ready(app)
            && review_recipient(app)
            && !matches!(&self.action, SendAction::Evidence(p) if !p.can_resume(app))
            && Self::new(app, self.action.clone()).as_ref() == Some(self)
    }

    pub(super) fn confirm(&self, app: &mut App) {
        if app.assistant.pending_send.take().as_ref() != Some(self) || !self.current(app) {
            return;
        }
        accept_recipient(app);
        match &self.action {
            SendAction::Continue => keep_going(app),
            SendAction::Evidence(p) => super::evidence::resume(app, p.request.clone(), false),
            SendAction::Retry(id) => retry(app, id),
            SendAction::Queued(id) => send_now(app, id),
            SendAction::Edit(id) => {
                if let Some((editing, text)) = &app.assistant.thread.editing
                    && editing == id
                {
                    let text = text.text.clone();
                    edit(app, id, &text);
                }
            }
        }
    }
}

pub(super) fn review_evidence(app: &mut App, pending: &super::evidence::Pending) -> bool {
    needs_review(app, SendAction::Evidence(Box::new(pending.clone())))
}

fn needs_review(app: &mut App, action: SendAction) -> bool {
    if !review_recipient(app) {
        return false;
    }
    app.assistant.pending_send = PendingSend::new(app, action);
    true
}

fn widening_file_access(app: &App) -> bool {
    !app.assistant.chat_files.is_empty()
        && app.assistant.recipient.as_ref().is_some_and(|prior| {
            prior.private
                && !private(app)
                && prior.selection == app.assistant.selection
                && prior.row == app.assistant.selection_row
        })
}

pub fn accept_recipient(app: &mut App) {
    app.assistant.pending_send = None;
    hold_queue(app);
    app.assistant.recipient = Some(recipient(app));
}

fn has_document(files: &[ChatFile]) -> bool {
    files.iter().any(|f| {
        matches!(
            super::composer::kind_of(&f.view.filename, f.view.kind.as_deref()),
            Some("pdf" | "image")
        )
    })
}

pub fn files_ready(app: &App) -> bool {
    !app.assistant.files.is_empty()
        && app.assistant.files.iter().all(|f| {
            f.state == FileState::Ready
                && matches!(
                    super::composer::kind_of(&f.view.filename, f.view.kind.as_deref()),
                    Some("delimited" | "spreadsheet" | "pdf" | "image")
                )
        })
}

/// `ready`: sends wait for the effort seed and the open book's ids.
pub fn ready(app: &App) -> bool {
    effort_seeded(app) && book_now(app).is_some()
}

/// `sendBlockedReason`.
pub fn send_blocked_reason(app: &App) -> Option<String> {
    if app.assistant.providers_failed() {
        return Some(t("assistant:composer.providerSettingsFailed"));
    }
    if !effort_seeded(app) {
        return Some(t("assistant:composer.loadingProviderSettings"));
    }
    if book_now(app).is_none() {
        return Some(t("assistant:composer.loadingBook"));
    }
    uploading(app).then(|| t("assistant:composer.attachmentUploading"))
}

pub(super) fn uploading(app: &App) -> bool {
    app.assistant
        .files
        .iter()
        .any(|f| f.state == FileState::Uploading)
}

pub fn has_model(app: &App) -> bool {
    app.assistant
        .selection
        .as_ref()
        .is_some_and(|(_, m)| !m.is_empty())
}

/// `canSubmit`.
pub fn can_submit(app: &App) -> bool {
    (!app.assistant.draft.text.trim().is_empty() || files_ready(app))
        && has_model(app)
        && send_blocked_reason(app).is_none()
        && app.prefs.ai_features
}

/// The chat's last answer `id` ran out of rounds before it finished (`finish_reason:
/// "tool_loop_max_iterations"`), and nothing runs or waits to be sent: it offers Keep going.
pub fn paused_at(app: &App, id: &str) -> bool {
    let a = &app.assistant;
    a.messages.last().is_some_and(|m| {
        m.id == id
            && m.role == Role::Assistant
            && m.status == MsgStatus::Done
            && m.finish_reason.as_deref() == Some("tool_loop_max_iterations")
    }) && !a.streaming
        && a.turn.is_none()
        && a.queued.iter().all(|q| q.held)
}

/// Whether Keep going can send now (a model chosen, nothing blocking a send).
pub fn can_keep_going(app: &App) -> bool {
    has_model(app) && ready(app) && app.prefs.ai_features
}

/// Keep going: the chat's next message, an ordinary one in the interface's language, so the
/// bubble reads as the user's and the model answers in it. The daemon tells the model what the
/// paused turn already did (`crates/ai/src/chat/resume.rs`).
pub fn keep_going(app: &mut App) {
    let Some(id) = app.assistant.messages.last().map(|m| m.id.clone()) else {
        return;
    };
    if !paused_at(app, &id) || !can_keep_going(app) || needs_review(app, SendAction::Continue) {
        return;
    }
    app.assistant.prompt_revision += 1;
    run_turn(
        app,
        &t("assistant:message.keepGoingPrompt"),
        app.assistant.messages.clone(),
        app.assistant.session_id.clone(),
        None,
        None,
        &[],
    );
}

/// The default permission mode for a new chat (Settings → AI).
pub fn default_mode(app: &App) -> PermissionMode {
    match app.settings.prefs.permission_mode {
        "approval" => PermissionMode::Approval,
        "full_access" => PermissionMode::FullAccess,
        _ => PermissionMode::Auto,
    }
}

// ---- Notices -----------------------------------------------------------------------------------

fn notice_book_switched(app: &mut App, returned: bool, cleared: bool) {
    let body = if returned && cleared {
        "assistant:queue.bookSwitched.bodyBoth"
    } else if cleared {
        "assistant:queue.bookSwitched.bodyCleared"
    } else {
        "assistant:queue.bookSwitched.bodyReturned"
    };
    app.toast(
        ToastTone::Warning,
        &t("assistant:queue.bookSwitched.title"),
        Some(t(body)),
        Some("assistant-book-switched"),
    );
}

fn entries(text: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    for line in text.split('\n') {
        if line.trim().is_empty() {
            if !cur.trim().is_empty() {
                out.push(cur.trim().to_owned());
            }
            cur.clear();
        } else {
            if !cur.is_empty() {
                cur.push('\n');
            }
            cur.push_str(line);
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_owned());
    }
    out
}

/// `draftHoldsPrompt`: the prompt is in the draft as whole entries.
fn draft_holds(draft: &str, prompt: &str) -> bool {
    let have = entries(draft);
    let want = entries(prompt);
    want.is_empty()
        || (0..have.len()).any(|s| {
            want.iter()
                .enumerate()
                .all(|(o, e)| have.get(s + o) == Some(e))
        })
}

/// `returnToDraft`: queued text that can no longer run goes back to the composer, once each.
pub fn return_to_draft(app: &mut App, prompts: &[String]) {
    let current = app.assistant.draft.text.trim().to_owned();
    let missing: Vec<&String> = prompts
        .iter()
        .filter(|p| !draft_holds(&current, p))
        .collect();
    if missing.is_empty() {
        return;
    }
    let mut parts: Vec<String> = vec![];
    if !current.is_empty() {
        parts.push(current);
    }
    parts.extend(missing.into_iter().cloned());
    let quotes = super::quote::snapshot(app);
    replace_draft(app, &parts.join("\n\n"), false);
    super::quote::restore(app, quotes);
}

/// `replaceDraft`: new text in place of the draft (a parked handoff goes with it).
pub fn replace_draft(app: &mut App, text: &str, focus: bool) {
    let mut e = TextEdit::new(text);
    e.focused = focus || app.assistant.draft.focused;
    e.set_caret(text.len());
    app.assistant.draft = e;
    app.assistant.thread.quotes.clear();
    app.assistant.thread.quote_editor = None;
    app.assistant.parked = None;
    app.assistant.recall = None;
}

fn refuse_in_other_book(app: &mut App, prompt: &str, parked: Option<&Parked>) {
    let mut returned = false;
    if let Some(p) = parked.filter(|p| !p.handoff() && !p.file_check) {
        let text = super::quote::message(&p.quotes, prompt, false);
        returned = !text.is_empty();
        return_to_draft(app, &[text]);
    }
    notice_book_switched(app, returned, !returned);
}

/// `refuseBookLoading`: not taken before the open book's ids are known.
pub fn refuse_book_loading(app: &mut App, prompt: Option<&str>) {
    if let Some(p) = prompt {
        return_to_draft(app, &[p.to_owned()]);
    }
    let body = if prompt.is_some() {
        "assistant:queue.bookLoading.bodyReturned"
    } else {
        "assistant:queue.bookLoading.body"
    };
    app.toast(
        ToastTone::Warning,
        &t("assistant:queue.bookLoading.title"),
        Some(t(body)),
        Some("assistant-book-loading"),
    );
}

// ---- Sending -----------------------------------------------------------------------------------

/// The composer's submit (Enter or the send button): the trimmed draft, cleared once taken.
pub fn submit(app: &mut App) {
    if !can_submit(app) {
        return;
    }
    // Send and Enter explicitly target the model selected in this composer.
    // Previously queued items belong to the old destination and stay held.
    if review_recipient(app) {
        accept_recipient(app);
    }
    let text = app.assistant.draft.text.trim().to_owned();
    if send_prompt(app, &text, None) {
        replace_draft(app, "", true);
    }
}

fn has_draft(app: &App) -> bool {
    app.assistant.parked.is_some()
        || !app.assistant.draft.text.trim().is_empty()
        || !app.assistant.files.is_empty()
}

/// `sendPrompt`: sent, queued or parked (true), or refused (false, the text stays).
pub fn send_prompt(app: &mut App, prompt: &str, explicit: Option<Parked>) -> bool {
    let file_check = explicit.is_none() && prompt.trim().is_empty() && files_ready(app);
    let trimmed = if file_check {
        t(if has_document(&app.assistant.files) {
            "assistant:composer.inspectFiles"
        } else {
            "assistant:composer.analyzeTable"
        })
    } else {
        prompt.trim().to_owned()
    };
    if trimmed.is_empty() || !app.prefs.ai_features || (explicit.is_none() && review_recipient(app))
    {
        return false;
    }
    let from_composer = explicit.is_none();
    let model = has_model(app);
    if from_composer && !model {
        return false;
    }
    let now = book_now(app);
    let mut parked = match explicit.or_else(|| app.assistant.parked.take()) {
        Some(p) if same_book(&p.book, now.as_ref()) => p,
        Some(p) => {
            if from_composer && p.handoff() && app.assistant.draft.text.trim() == trimmed {
                replace_draft(app, "", false);
            }
            notice_book_switched(app, !p.handoff(), p.handoff());
            return false;
        }
        None => {
            let Some(book) = now else {
                refuse_book_loading(app, Some(&trimmed));
                return false;
            };
            super::tray::capture(app, book)
        }
    };
    parked.file_check = file_check;
    if from_composer {
        parked.quotes = super::quote::snapshot(app);
    }
    // A page request or chart follow-up must leave a separate draft's tray intact.
    let separate = !from_composer && has_draft(app);
    if !separate {
        if parked.handoff() {
            app.assistant.focus = None;
        } else {
            app.assistant.page_off = false;
        }
    }
    // Page and chart prompts can contain generated book details. Let the
    // user see and edit that text in Private before it becomes a message.
    if !model || (!from_composer && (private(app) || review_recipient(app))) {
        if separate {
            hold(app, trimmed, parked, vec![]);
        } else {
            replace_draft(app, prompt, false);
            app.assistant.parked = Some(parked);
        }
        return true;
    }
    app.assistant.prompt_revision += 1;
    let item = Queued {
        id: stream::make_id("queued"),
        held: false,
        prompt: trimmed,
        files: if from_composer {
            take_files(app)
        } else {
            vec![]
        },
        parked,
    };
    if app.assistant.streaming || !ready(app) {
        if app.assistant.recipient.is_none() {
            app.assistant.recipient = Some(recipient(app));
        }
        app.assistant.queued.push(item);
        return true;
    }
    dispatch(app, item)
}

/// Sends `item` as the next turn. Refused (false), its files go back to the composer.
fn dispatch(app: &mut App, item: Queued) -> bool {
    let base = app.assistant.messages.clone();
    let session = app.assistant.session_id.clone();
    let sent = run_turn(
        app,
        &item.prompt,
        base,
        session,
        None,
        Some(item.parked),
        &item.files,
    );
    if !sent {
        give_back(app, item.files);
    }
    sent
}

// ---- Files -------------------------------------------------------------------------------------

/// The composer's ready files, taken by the message being submitted. One still uploading stays
/// for a later message.
fn take_files(app: &mut App) -> Vec<ChatFile> {
    let (ready, waiting): (Vec<ChatFile>, Vec<ChatFile>) = std::mem::take(&mut app.assistant.files)
        .into_iter()
        .partition(|f| f.state == FileState::Ready);
    app.assistant.files = waiting;
    ready
}

/// Files of a message that was not sent go back to the composer, ahead of what was attached
/// since. A file of another book is dropped, never moved across books; one a turn did carry
/// (a turn that failed after it was posted) stays the chat's.
fn give_back(app: &mut App, files: Vec<ChatFile>) {
    let now = book_now(app);
    let a = &app.assistant;
    let held = |f: &ChatFile| a.files.iter().chain(&a.chat_files).any(|c| c.key == f.key);
    let mut back: Vec<ChatFile> = files
        .into_iter()
        .filter(|f| f.book.as_ref().is_none_or(|b| same_book(b, now.as_ref())))
        .filter(|f| !held(f))
        .collect();
    back.append(&mut app.assistant.files);
    app.assistant.files = back;
}

/// Every file this chat holds: the ones a sent message carried, the queued messages' and the
/// composer's. The daemon takes eight per chat (`composer::MAX_FILES`).
pub fn file_count(app: &App) -> usize {
    let a = &app.assistant;
    let queued: usize = a.queued.iter().map(|q| q.files.len()).sum();
    a.chat_files.len() + queued + a.files.len()
}

/// The chat already holds the staged file `token`: sent, queued, or ready in the composer.
pub fn holds_file(app: &App, token: &str) -> bool {
    let a = &app.assistant;
    let ready = |f: &ChatFile| f.key == token && f.state != FileState::Uploading;
    a.chat_files.iter().any(ready)
        || a.files.iter().any(ready)
        || a.queued.iter().any(|q| q.files.iter().any(ready))
}

/// Remove a sent file from the active attachments for later questions.
/// Later turns no longer name its token, so the daemon no longer offers it to the model; what
/// earlier turns already read of it stays in the conversation.
pub fn remove_chat_file(app: &mut App, key: &str) {
    let a = &mut app.assistant;
    a.chat_files.retain(|f| f.key != key);
    a.shown.remove(key);
    if a.chat_files.is_empty() && a.menu == Some(super::Menu::Files) {
        a.menu = None;
    }
}

// ---- The queue ---------------------------------------------------------------------------------

fn queued_at(app: &App, id: &str) -> Option<usize> {
    app.assistant.queued.iter().position(|q| q.id == id)
}

/// Move to front: the queued question `id` is sent next.
pub fn move_to_front(app: &mut App, id: &str) {
    if let Some(i) = queued_at(app, id) {
        let item = app.assistant.queued.remove(i);
        app.assistant.queued.insert(0, item);
    }
}

/// Send now (Nativ's Steer): the running answer stops as Stop stops it, and the queued question
/// `id` is sent once that turn finishes saving. If the queue is waiting for the book or the
/// provider settings, the question only moves to the front.
pub fn send_now(app: &mut App, id: &str) {
    // Editing another question can park a draft consisting only of files.
    // Even the keyboard shortcut must leave the running answer alone.
    if queued_at(app, id).is_none_or(|i| app.assistant.queued[i].prompt.is_empty()) {
        return;
    }
    if needs_review(app, SendAction::Queued(id.to_owned())) {
        return;
    }
    move_to_front(app, id);
    app.assistant.queued[0].held = false;
    if app.assistant.streaming {
        abort(app);
    }
}

/// Remove: the queued question `id` and its files are dropped.
pub fn remove_queued(app: &mut App, id: &str) {
    app.assistant.queued.retain(|q| q.id != id);
}

/// A separate draft keeps its own files and book. Only Send now or a
/// resubmission from the composer can release it.
fn hold(app: &mut App, prompt: String, parked: Parked, files: Vec<ChatFile>) {
    app.assistant.queued.push(Queued {
        id: stream::make_id("queued"),
        held: true,
        prompt,
        parked,
        files,
    });
}

fn hold_draft(app: &mut App, draft: String, book: Book) {
    if draft.is_empty()
        && !app
            .assistant
            .files
            .iter()
            .any(|f| f.state == FileState::Ready)
    {
        return;
    }
    let mut parked = app
        .assistant
        .parked
        .take()
        .unwrap_or_else(|| super::tray::capture(app, book));
    // This text comes from the composer, including edits after a failed check.
    parked.file_check = false;
    parked.quotes = super::quote::snapshot(app);
    let files = take_files(app);
    hold(app, draft, parked, files);
}

/// Never merge another draft into a page handoff: the latter must be
/// discarded on book switch. Keep distinct tray selections separate too.
pub fn edit_queued(app: &mut App, id: &str) {
    // Upload completions are delivered to the composer that started them.
    if uploading(app) {
        return;
    }
    let Some(i) = queued_at(app, id) else {
        return;
    };
    let draft = app.assistant.draft.text.trim().to_owned();
    let row = &app.assistant.queued[i];
    let separate = !app.assistant.files.is_empty()
        || app.assistant.draft.pills().next().is_some()
        || (!draft.is_empty()
            && (row.held
                || !row.parked.quotes.is_empty()
                || (!row.files.is_empty() && same_book(&row.parked.book, book_now(app).as_ref()))
                || row.parked.handoff()
                || app.assistant.parked.is_some()));
    if separate {
        let Some(book) = book_now(app) else {
            refuse_book_loading(app, None);
            return;
        };
        hold_draft(app, draft.clone(), book);
    }
    let mut item = app.assistant.queued.remove(i);
    let text = if draft.is_empty() || separate {
        item.parked.draft_text(&item.prompt).to_owned()
    } else {
        format!("{}\n\n{draft}", item.prompt)
    };
    replace_draft(app, &text, true);
    super::quote::restore(app, std::mem::take(&mut item.parked.quotes));
    app.assistant.parked = Some(item.parked);
    give_back(app, item.files);
}

/// Strip stale context and files even while the new book's model is loading.
/// Only submitted questions advance automatically.
fn send_next(app: &mut App) -> bool {
    if app.assistant.streaming || app.assistant.queued.is_empty() {
        return false;
    }
    let Some(now) = book_now(app) else {
        return false;
    };
    let stale: Vec<_> = app
        .assistant
        .queued
        .extract_if(.., |q| q.parked.book != now)
        .collect();
    if stale.is_empty() {
        if review_recipient(app) {
            hold_queue(app);
            return false;
        }
        if !effort_seeded(app) || !has_model(app) {
            return false;
        }
        let Some(i) = app.assistant.queued.iter().position(|q| !q.held) else {
            return false;
        };
        let next = app.assistant.queued.remove(i);
        dispatch(app, next);
        return true;
    }
    // Their files were staged for the other book: dropped with them.
    let own: Vec<String> = stale
        .iter()
        .filter(|q| !q.parked.handoff() && !q.parked.file_check && !q.prompt.is_empty())
        .map(|q| super::quote::message(&q.parked.quotes, &q.prompt, false))
        .filter(|text| !text.is_empty())
        .collect();
    return_to_draft(app, &own);
    let generated = stale.iter().any(|q| q.parked.handoff());
    if !own.is_empty() || generated {
        notice_book_switched(app, !own.is_empty(), generated);
    }
    true
}

/// The pin to send now: none once the open book is another.
fn live_pin(app: &App, pin: Option<&Focus>) -> Option<Focus> {
    let now = book_now(app);
    pin.filter(|p| same_book(&p.book, now.as_ref())).cloned()
}

/// A turn's screen context: a page request's or evidence continuation's own (`page`), else what
/// the tray showed when the question was asked (`asked`: the page with the item's entity).
/// `item` says whether that item is still of the open book (`None`: no item). The flag says the
/// item is this turn's context; the daemon reads it for the model (`read_pinned_entity`) only
/// then, and only for an item the user asked about (`Focus::read`). An item of another book is
/// dropped, never sent.
pub(super) fn turn_context(page: Option<Value>, asked: Value, item: Option<bool>) -> (Value, bool) {
    match (page, item) {
        (Some(page), _) => (page, false),
        (None, Some(true)) => (asked, true),
        (None, Some(false)) => {
            let mut c = asked;
            if let Some(m) = c.as_object_mut() {
                m.remove("entity_type");
                m.remove("entity_id");
            }
            (c, false)
        }
        (None, None) => (asked, false),
    }
}

/// `runTurn`: one chat turn against an explicit conversation base and saved chat.
pub fn run_turn(
    app: &mut App,
    prompt: &str,
    base: Vec<Msg>,
    session: Option<String>,
    evidence: Option<EvidenceTurn>,
    asked: Option<Parked>,
    files: &[ChatFile],
) -> bool {
    if !app.prefs.ai_features || app.assistant.streaming || review_recipient(app) {
        return false;
    }
    let Some((provider, model)) = app
        .assistant
        .selection
        .clone()
        .filter(|(_, m)| !m.is_empty())
    else {
        return false;
    };
    let generated = asked.as_ref().is_none_or(Parked::handoff);
    let turn_book = match (&evidence, &asked) {
        (Some(e), _) => Some(e.book.clone()),
        (None, Some(a)) => Some(a.book.clone()),
        (None, None) => book_now(app),
    };
    let Some(turn_book) = turn_book else {
        refuse_book_loading(app, (!generated).then_some(prompt));
        return false;
    };
    let base: Vec<Msg> = base
        .into_iter()
        .filter(|m| m.role != Role::System)
        .collect();
    // What this message brings into the chat: its own files (`files`), and for an evidence
    // continuation the file it is about, when that still waits in the composer.
    let evidence_file = evidence.as_ref().and_then(|e| e.pending.attachment.clone());
    let mut adds: Vec<ChatFile> = files
        .iter()
        .filter(|f| f.state == FileState::Ready)
        .cloned()
        .collect();
    if let Some(tok) = &evidence_file {
        let waiting = app.assistant.files.iter();
        adds.extend(
            waiting
                .filter(|f| f.key == *tok && f.state == FileState::Ready)
                .cloned(),
        );
    }
    adds.retain(|f| !app.assistant.chat_files.iter().any(|c| c.key == f.key));
    // Every turn names the chat's files again, then the ones this message adds.
    let mut sent: Vec<(String, AttachmentView, Option<Book>)> = app
        .assistant
        .chat_files
        .iter()
        .chain(&adds)
        .map(|f| (f.key.clone(), f.view.clone(), f.book.clone()))
        .collect();
    if let Some(tok) = evidence_file
        && !sent.iter().any(|(k, _, _)| *k == tok)
    {
        sent.push((tok, AttachmentView::default(), Some(turn_book.clone())));
    }
    let bound = app.assistant.book.clone();
    let carried = !base.is_empty() || session.is_some() || !sent.is_empty();
    let now = book_now(app);
    if !same_book(&turn_book, now.as_ref())
        || (carried && bound.as_ref() != Some(&turn_book))
        || sent
            .iter()
            .any(|(_, _, b)| b.as_ref().is_some_and(|b| *b != turn_book))
    {
        refuse_in_other_book(app, prompt, asked.as_ref());
        return false;
    }
    if bound.is_none() {
        app.assistant.book = Some(turn_book.clone());
    }
    app.assistant.resume_book = None;
    app.assistant.turn_revision = app.assistant.prompt_revision;
    app.assistant.turn_generation = app.assistant.generation;
    let mut messages: Vec<Value> = base
        .iter()
        .map(|m| json!({"role": role_str(m.role), "content": m.content}))
        .collect();
    let mut quotes = asked.as_ref().map_or_else(Vec::new, |p| p.quotes.clone());
    if !super::quote::resolve_ranges(&mut quotes, app.assistant.chat_files.iter().chain(&adds)) {
        // A direct Send still has the original marks in the composer. Only
        // recover the plain text when dispatching a question no longer there.
        if app.assistant.draft.text.trim() != prompt {
            return_to_draft(app, &[super::quote::message(&quotes, prompt, false)]);
        }
        app.toast(
            ToastTone::Warning,
            &t("assistant:pdf.expiredRange"),
            None,
            None,
        );
        return false;
    }
    let message = super::quote::message(&quotes, prompt, true);
    messages.push(json!({"role": "user", "content": message}));
    let seed = app
        .assistant
        .seed_pending
        .as_ref()
        .filter(|_| session.is_none());
    let seed_notices: Vec<Value> = if let Some(seed) = seed {
        base.iter()
            .take(seed.count)
            .enumerate()
            .filter(|(_, m)| m.role == Role::Assistant && !m.notices.is_empty())
            .map(|(i, m)| json!({"index": i, "notices": m.notices}))
            .collect()
    } else {
        vec![]
    };
    let new_files: Vec<(String, AttachmentView)> = sent
        .iter()
        .filter(|(k, _, _)| !app.assistant.shown.contains(k))
        .map(|(k, v, _)| (k.clone(), v.clone()))
        .collect();
    for (k, _) in &new_files {
        app.assistant.shown.insert(k.clone());
    }
    // A file a sent message carried is the chat's from here on: its bubble shows it, and the
    // composer keeps only what the next message adds.
    app.assistant
        .files
        .retain(|f| !adds.iter().any(|c| c.key == f.key));
    app.assistant.chat_files.extend(adds.iter().cloned());
    let effort = app.assistant.effort.clone();
    let fast = app.assistant.fast_mode && super::picker::fast_supported(app);
    let options = if effort == "auto" && !fast {
        Value::Null
    } else {
        let mut o = serde_json::Map::new();
        if effort != "auto" {
            o.insert("reasoning_effort".into(), json!(effort));
        }
        if fast {
            o.insert("fast_mode".into(), json!(true));
        }
        Value::Object(o)
    };
    let tool_profile = app
        .settings
        .prefs
        .tool_profiles
        .get(&provider)
        .cloned()
        .unwrap_or_else(|| {
            let cli = app
                .assistant
                .selection_row
                .as_ref()
                .is_some_and(|row| super::model::is_cli_locator(&row.base_url));
            super::model::default_tool_profile(cli).into()
        });
    // Keep going leaves the draft and its tray alone.
    let (asked_ctx, asked_item) = match &asked {
        Some(p) => {
            let shared = super::tray::snapshot(p);
            (shared.screen, shared.item)
        }
        None if evidence.is_some() => {
            let shared = super::tray::build(app);
            app.assistant.page_off = false;
            (shared.screen, shared.item)
        }
        None => (Value::Null, None),
    };
    let item_live = asked_item
        .as_ref()
        .map(|p| live_pin(app, Some(p)).is_some());
    let page_ctx = evidence
        .as_ref()
        .and_then(|e| e.context.clone())
        .or_else(|| {
            asked
                .as_ref()
                .filter(|p| p.handoff())
                .map(|_| asked_ctx.clone())
        });
    let asked_read = asked_item.as_ref().is_some_and(|p| p.read);
    let (screen, is_context) = turn_context(page_ctx, asked_ctx, item_live);
    let file_check = asked.as_ref().is_some_and(|p| p.file_check);
    let read_pin = is_context && asked_read && !file_check;
    let private = private(app);
    let screen = if file_check || (private && !read_pin) {
        Value::Null
    } else {
        screen
    };
    let no_persist = app.assistant.incognito && session.is_none();
    let mut args = json!({
        "provider": provider,
        "model": model,
        "messages": messages,
        "tools_enabled": true,
        "tool_profile": tool_profile,
        "system_prompt_kind": "kassiber",
        "desktop_guidance": true,
        "expected_scope": scope_json(&turn_book),
        "permission_mode": app.assistant.permission.id(),
        "persist": if no_persist { json!(false) } else { json!("auto") },
        "screen_context": screen,
    });
    // A cached model route can be more restrictive than its provider.
    if private && app.assistant.permission == PermissionMode::Auto {
        args["sharing"] = json!(if restricted(app) { "private" } else { "book" });
    }
    if let Some(row) = &app.assistant.selection_row {
        args["expected_provider"] = json!({"name":row.name,"kind":row.kind,"base_url":row.base_url,
                "agent_access": if restricted(app) {"restricted"} else {"full"}});
        // A model's cached route can also narrow a local provider in
        // Approval, Full access or restricted mode, independently of sharing.
        if row.kind == "local" && remote_route(app) {
            args["expected_provider"]["model_remote"] = json!(true);
        }
    }
    if file_check {
        args[if has_document(files) {
            "inspect_files"
        } else {
            "analyze_tables"
        }] = json!(true);
    }
    // Only Keep going sends without a composer snapshot or evidence request.
    if asked.is_none()
        && evidence.is_none()
        && base
            .last()
            .is_some_and(|m| m.finish_reason.as_deref() == Some("tool_loop_max_iterations"))
    {
        args["resume_work"] = json!(true);
    }
    if read_pin {
        args["read_pinned_entity"] = json!(true);
    }
    if !options.is_null() {
        args["options"] = options;
    }
    if let Some(s) = &session {
        args["session_id"] = json!(s);
    } else {
        args["conversation_id"] = json!(app.assistant.conversation_id);
    }
    if let Some(seed) = seed {
        args["seed_history"] = json!(true);
        args["seed_count"] = json!(seed.count.min(base.len()));
        if let Some(source) = &seed.source {
            args["seed_session_id"] = json!(source);
        }
        if !seed_notices.is_empty() {
            args["seed_notices"] = json!(seed_notices);
        }
    }
    if !sent.is_empty() {
        // Tokens only, never a path; `new` marks the files this message first sends.
        let list: Vec<Value> = sent
            .iter()
            .map(|(k, _, _)| {
                if new_files.iter().any(|(n, _)| n == k) {
                    json!({"token": k, "new": true})
                } else {
                    json!({"token": k})
                }
            })
            .collect();
        args["attachments"] = json!(list);
    }
    // `send`: the user's message and the pending answer, then the stream.
    // Both table analysis and document inspection keep the original file private.
    // Review widening the chat before a later turn can include that file.
    let mut sent_to = recipient(app);
    sent_to.private |= file_check;
    app.assistant.recipient = Some(sent_to);
    let user_id = stream::make_id("user");
    let assistant_id = stream::make_id("answer");
    let mut user = Msg::new(user_id.clone(), Role::User, message);
    if evidence.is_none() {
        user.attachments = new_files.iter().map(|(_, v)| v.clone()).collect();
        user.previews = new_files
            .iter()
            .map(|(key, _)| {
                app.assistant
                    .chat_files
                    .iter()
                    .find(|f| f.key == *key)
                    .and_then(|f| f.workbook.as_ref())
                    .map(|w| std::sync::Arc::downgrade(&w.0))
                    .unwrap_or_default()
            })
            .collect();
    }
    let mut answer = Msg::new(assistant_id.clone(), Role::Assistant, "");
    answer.status = MsgStatus::Pending;
    answer.activity_label = Some(t("assistant:message.preparingChat"));
    let a = &mut app.assistant;
    a.error = None;
    a.retry = None;
    a.pending_consents.clear();
    a.announced.clear();
    a.seen_approval = None;
    a.thread.consent_menu = None;
    a.messages.push(user);
    a.messages.push(answer);
    a.synthetic = false;
    let Some(request_id) = app.send("ai.chat", args, "assistant.chat") else {
        // No daemon: the turn ends at once with the transport's error.
        fail_answer(
            app,
            &assistant_id,
            "stream_failed",
            &t("assistant:message.chatFailed"),
        );
        return false;
    };
    app.assistant.streaming = true;
    app.assistant.turn = Some(Turn {
        request_id,
        assistant_id,
        user_id,
        observed: HashMap::new(),
        no_persist,
        provider,
        model,
        started: false,
        stopping: false,
        prompt: prompt.to_owned(),
        parked: asked,
        new_files: new_files.into_iter().map(|(k, _)| k).collect(),
        carried: adds,
        sent_keys: sent.into_iter().map(|(key, _, _)| key).collect(),
        evidence: evidence.map(|e| e.pending),
    });
    app.assistant.thread.anchor_new_turn = true;
    true
}

fn role_str(r: Role) -> &'static str {
    match r {
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::System => "system",
    }
}

fn answer_mut<'a>(app: &'a mut App, id: &str) -> Option<&'a mut Msg> {
    app.assistant.messages.iter_mut().find(|m| m.id == id)
}

fn fail_answer(app: &mut App, id: &str, code: &str, message: &str) {
    hold_queue(app);
    app.assistant.error = Some(message.to_owned());
    if let Some(m) = answer_mut(app, id) {
        m.status = MsgStatus::Error;
        m.error_code = Some(code.to_owned());
        m.error_message = Some(message.to_owned());
    }
}

/// A retry is an explicit send of the failed turn, never the current draft.
/// Removing a file invalidates the retry rather than reattaching it.
pub fn can_retry(app: &App, id: &str) -> bool {
    let a = &app.assistant;
    let Some(turn) = &a.retry else { return false };
    let [.., user, answer] = a.messages.as_slice() else {
        return false;
    };
    a.turn.is_none()
        && !a.streaming
        && app.prefs.ai_features
        && ready(app)
        && has_model(app)
        && turn.assistant_id == id
        && answer.id == id
        && user.id == turn.user_id
        && answer.status == MsgStatus::Error
        && a.thread.editing.is_none()
        && turn.parked.as_ref().is_some_and(|p| {
            Some(&p.book) == a.book.as_ref() && Some(p.book.clone()) == book_now(app)
        })
        && turn
            .sent_keys
            .iter()
            .eq(a.chat_files.iter().map(|file| &file.key))
}

pub fn retry(app: &mut App, id: &str) {
    if !can_retry(app, id) || needs_review(app, SendAction::Retry(id.to_owned())) {
        return;
    }
    let a = &mut app.assistant;
    let Some(turn) = a.retry.take() else { return };
    let failed = a.messages.split_off(a.messages.len() - 2);
    for key in &turn.new_files {
        a.shown.remove(key);
    }
    let session = a.session_id.clone();
    let base = a.messages.clone();
    let prior_len = base.len();
    if run_turn(
        app,
        &turn.prompt,
        base,
        session,
        None,
        turn.parked.clone(),
        &turn.carried,
    ) {
        // The files were already in chat_files, so run_turn didn't need to
        // move them there again. Retain their role for another retry.
        if let Some(active) = &mut app.assistant.turn {
            active.carried = turn.carried;
        }
    } else if app.assistant.messages.len() == prior_len {
        app.assistant.messages.extend(failed);
        app.assistant.shown.extend(turn.new_files.iter().cloned());
        app.assistant.retry = Some(turn);
    }
}

// ---- The stream --------------------------------------------------------------------------------

/// A progress record of a running request (`onRecord`).
pub fn on_progress(app: &mut App, tag: &str, envelope: &Value) {
    if tag != "assistant.chat" {
        return;
    }
    let rid = envelope["request_id"].as_str().unwrap_or("");
    let Some(turn) = app.assistant.turn.as_mut().filter(|t| t.request_id == rid) else {
        return;
    };
    turn.started = true;
    let stopping = turn.stopping;
    if let Some(kind) = stream::completed_mutation(&mut turn.observed, envelope) {
        on_mutation(app, &kind);
    }
    if stopping {
        return;
    }
    if envelope["kind"].as_str() == Some("ai.chat.tool_consent_required")
        && let Some(req) = stream::consent_request(&envelope["data"])
    {
        let list = &mut app.assistant.pending_consents;
        list.retain(|c| c.call_id != req.call_id);
        list.push(req);
    }
    if let Some(id) = stream::settled_call(envelope) {
        app.assistant.pending_consents.retain(|c| c.call_id != id);
    }
    let Some(turn) = app.assistant.turn.as_mut() else {
        return;
    };
    let id = turn.assistant_id.clone();
    if let Some(m) = answer_mut(app, &id) {
        stream::apply_record(m, envelope, false);
    }
}

/// `invalidateDaemonQueriesForMutation`: a change the assistant made shows on every screen.
fn on_mutation(app: &mut App, _kind: &str) {
    // The change cards' "current" values are reads of the book as it was: read them again.
    super::thread::action::invalidate_legs(app);
    app.refresh_reads();
}

/// The terminal `ai.chat` record.
fn on_chat_reply(app: &mut App, r: &Reply) {
    let Some(turn) = app.assistant.turn.as_ref() else {
        return;
    };
    // Another request's late terminal (a stopped turn): this turn is still pending.
    if app.pending.contains_key(&turn.request_id) {
        return;
    }
    let turn = app.assistant.turn.take().expect("turn");
    app.assistant.streaming = false;
    app.assistant.pending_consents.clear();
    if let Some(e) = &r.error {
        let code = r.error_detail["code"]
            .as_str()
            .unwrap_or("unknown_error")
            .to_owned();
        let unsent = r.error_detail["dispatch_failed"] == true;
        if !turn.started && (code == "stale_context" || unsent) {
            // Nothing ran: drop the turn it never had.
            app.assistant
                .messages
                .retain(|m| m.id != turn.user_id && m.id != turn.assistant_id);
            for k in &turn.new_files {
                app.assistant.shown.remove(k);
            }
            // Its files were never sent: back to the composer, for the message that will be.
            app.assistant
                .chat_files
                .retain(|f| !turn.carried.iter().any(|c| c.key == f.key));
            if let Some(mut parked) = turn.parked {
                if !same_book(&parked.book, book_now(app).as_ref()) || (!unsent && parked.handoff())
                {
                    refuse_in_other_book(app, &turn.prompt, Some(&parked));
                    return;
                }
                if has_draft(app) {
                    hold(app, turn.prompt, parked, turn.carried);
                } else {
                    replace_draft(app, parked.draft_text(&turn.prompt), false);
                    super::quote::restore(app, std::mem::take(&mut parked.quotes));
                    app.assistant.parked = Some(parked);
                    give_back(app, turn.carried);
                }
            } else {
                give_back(app, turn.carried);
            }
            if let Some(pending) = turn.evidence {
                pending.restore_unsent(app);
            }
            if unsent {
                app.assistant.error = Some(t("assistant:message.chatFailed"));
            } else {
                notice_book_switched(app, true, false);
            }
            return;
        }
        if let Some(recovery) = super::model::local_provenance(&r.data["provenance"]) {
            if !turn.no_persist
                && let Some(id) = r.data["session_id"].as_str()
            {
                app.assistant.session_id = Some(id.to_owned());
                app.assistant.seed_pending = None;
            }
            if let Some(m) = answer_mut(app, &turn.assistant_id) {
                m.provenance = Some(recovery);
                m.finish_reason = Some("error".into());
            }
        } else if code == "not_found" {
            app.assistant.session_id = None;
        }
        fail_answer(app, &turn.assistant_id, &code, e);
        // Keep only an ordinary, unanswered turn. An interrupted tool may
        // already have committed a change even if no text arrived.
        if !turn.stopping
            && turn.parked.is_some()
            && turn.observed.is_empty()
            && app.assistant.messages.last().is_some_and(|m| {
                m.id == turn.assistant_id
                    && m.content.trim().is_empty()
                    && m.tool_calls.is_empty()
                    && m.provenance.is_none()
            })
        {
            if let Some(m) = answer_mut(app, &turn.assistant_id) {
                m.provider = Some(turn.provider.clone());
                m.model = Some(turn.model.clone());
            }
            app.assistant.retry = Some(turn);
        }
        return;
    }
    let d = &r.data;
    let finish = d["finish_reason"].as_str().map(str::to_owned);
    // History off skips this exchange but the saved conversation still
    // owns the continuation note.
    if !turn.no_persist
        && let Some(id) = d["session_id"].as_str()
    {
        app.assistant.session_id = Some(id.to_owned());
        app.assistant.seed_pending = None;
    }
    if let Some(m) = answer_mut(app, &turn.assistant_id) {
        m.status = stream::terminal_status(finish.as_deref(), turn.stopping);
        if m.status == MsgStatus::Cancelled {
            stream::cancel_pending_consents(m);
        }
        m.finish_reason = finish;
        m.provider = Some(
            d["provider"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or(turn.provider),
        );
        m.model = Some(d["model"].as_str().map(str::to_owned).unwrap_or(turn.model));
        m.provenance = (!d["provenance"].is_null()).then(|| d["provenance"].clone());
        for n in stream::notices(&d["provenance"]["notices"]) {
            if !m.notices.contains(&n) {
                m.notices.push(n);
            }
        }
    }
    // Files whose staging grant ended: the turn went on without them.
    let expired: Vec<String> = d["expired_attachments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    if !expired.is_empty() {
        let names: Vec<String> = app
            .assistant
            .chat_files
            .iter()
            .filter(|f| expired.contains(&f.key))
            .map(|f| f.view.filename.clone())
            .collect();
        let a = &mut app.assistant;
        a.chat_files.retain(|f| !expired.contains(&f.key));
        a.files.retain(|f| !expired.contains(&f.key));
        for q in a.queued.iter_mut() {
            q.files.retain(|f| !expired.contains(&f.key));
        }
        a.queued
            .retain(|q| !q.prompt.is_empty() || !q.files.is_empty() || !q.parked.quotes.is_empty());
        let n = expired.len();
        app.toast(
            ToastTone::Warning,
            &tc("assistant:composer.attachmentExpired.title", n, &[]),
            Some(tc(
                "assistant:composer.attachmentExpired.body",
                n,
                &[("filenames", &names.join(", "))],
            )),
            Some("assistant-attachment-expired"),
        );
    }
}

/// `cancelActiveRequest`: `ai.chat.cancel` for the running request; late records are dropped.
fn cancel_active(app: &mut App) {
    let Some(turn) = app.assistant.turn.as_mut().filter(|t| !t.stopping) else {
        return;
    };
    turn.stopping = true;
    let request_id = turn.request_id.clone();
    let id = turn.assistant_id.clone();
    if let Some(m) = answer_mut(app, &id) {
        m.status = MsgStatus::Cancelled;
        stream::cancel_pending_consents(m);
    }
    let _ = app.send(
        "ai.chat.cancel",
        json!({"target_request_id": request_id}),
        "assistant.cancel",
    );
}

/// Stop (`abort`): the running answer ends here, marked stopped by the user.
pub fn abort(app: &mut App) {
    app.assistant.draft.focused = true;
    cancel_active(app);
    app.assistant.pending_consents.clear();
}

/// `reset()` of the stream: the running turn is cancelled and detached; an empty conversation.
fn reset_stream(app: &mut App) {
    super::quote::clear(app);
    cancel_active(app);
    app.assistant.turn = None;
    let a = &mut app.assistant;
    a.recipient = None;
    a.pending_send = None;
    a.messages.clear();
    a.streaming = false;
    a.error = None;
    a.retry = None;
    a.pending_consents.clear();
    a.session_id = None;
    a.conversation_id = crate::settings::model::uuid_v4();
    a.synthetic = false;
    // A fresh thread, keeping the column widths already laid out.
    a.thread = super::thread::State {
        width: a.thread.width,
        ..Default::default()
    };
}

/// `loadConversation`: the thread shows `messages`, bound to `session`.
pub fn load_messages(app: &mut App, messages: Vec<Msg>, session: Option<String>) {
    if app.assistant.turn.is_some() {
        return;
    }
    super::quote::clear(app);
    let a = &mut app.assistant;
    a.messages = messages;
    a.streaming = false;
    a.error = None;
    a.retry = None;
    a.pending_consents.clear();
    a.session_id = session;
    a.conversation_id = crate::settings::model::uuid_v4();
    a.synthetic = false;
    // A fresh thread, keeping the column widths already laid out.
    a.thread = super::thread::State {
        width: a.thread.width,
        ..Default::default()
    };
}

fn clear_evidence(app: &mut App) {
    app.assistant.generation += 1;
    super::evidence::clear(app);
}

/// `startFreshConversation`: the Incognito choice stays; the mode returns to the default.
pub fn start_fresh(app: &mut App) {
    clear_evidence(app);
    app.assistant.seed_pending = None;
    app.assistant.files.clear();
    app.assistant.chat_files.clear();
    if app.assistant.menu == Some(super::Menu::Files) {
        app.assistant.menu = None;
    }
    app.assistant.uploads.clear();
    app.assistant.upload_busy = false;
    app.assistant.shown.clear();
    reset_stream(app);
    app.assistant.permission = default_mode(app);
    app.assistant.book = None;
    app.assistant.recent_requested = false;
}

/// `clearChat` (Clear chat, New chat).
pub fn clear_chat(app: &mut App) {
    app.assistant.queue_menu = None;
    app.assistant.menu = None;
    app.assistant.queued.clear();
    app.assistant.focus = None;
    app.assistant.page_off = false;
    start_fresh(app);
}

// ---- Approvals and the permission mode ---------------------------------------------------------

/// `sendConsent`: answered once; the row leaves at once.
pub fn send_consent(app: &mut App, call_id: &str, decision: &str) {
    if !app.prefs.ai_features {
        return;
    }
    let pending = &mut app.assistant.pending_consents;
    let Some(index) = pending.iter().position(|c| c.call_id == call_id) else {
        return;
    };
    if decision == "allow_session" && !pending[index].can_allow_session {
        return;
    }
    if decision != "deny" && app.prefs.hide_sensitive() && pending[index].requires_visible_preview()
    {
        return;
    }
    let answer_id = if let Some(turn) = &app.assistant.turn {
        turn.assistant_id.clone()
    } else if app.assistant.synthetic {
        let messages = &app.assistant.messages;
        messages
            .iter()
            .rev()
            .find(|m| m.tool_calls.iter().any(|c| c.call_id == call_id))
            .or_else(|| messages.last())
            .map(|m| m.id.clone())
            .unwrap_or_default()
    } else {
        return;
    };
    let d = super::thread::work::Decided {
        decision: decision.to_owned(),
        consent: pending.remove(index),
        allowed: decision != "deny",
        at: app.clock,
    };
    app.assistant
        .thread
        .decided
        .entry(answer_id.clone())
        .or_default()
        .insert(call_id.to_owned(), d);
    if pending.is_empty() {
        app.assistant.draft.focused = true;
    }
    let Some(target) = app.assistant.turn.as_ref().map(|t| t.request_id.clone()) else {
        // A synthetic scene has no running request. Update only its own answer.
        if let Some(m) = answer_mut(app, &answer_id) {
            stream::apply_consent_response(m, call_id, decision, true, None);
        }
        return;
    };
    let args = json!({"target_request_id": target, "call_id": call_id, "decision": decision});
    if let Some(id) = app.send("ai.tool_call.consent", args, "assistant.consent") {
        app.assistant.in_flight.consents.push((
            id,
            call_id.to_owned(),
            decision.to_owned(),
            target,
        ));
    }
}

fn on_consent_reply(app: &mut App, r: &Reply) {
    let mut list: Vec<(String, (String, String, String))> = app
        .assistant
        .in_flight
        .consents
        .drain(..)
        .map(|(id, c, d, t)| (id, (c, d, t)))
        .collect();
    let found = take_finished(app, &mut list);
    app.assistant.in_flight.consents = list
        .into_iter()
        .map(|(id, (c, d, t))| (id, c, d, t))
        .collect();
    let Some((call_id, decision, target)) = found else {
        return;
    };
    // Answered for a turn that has since ended or been left.
    let Some(turn) = app
        .assistant
        .turn
        .as_ref()
        .filter(|t| t.request_id == target)
    else {
        return;
    };
    let aid = turn.assistant_id.clone();
    if let Some(e) = &r.error {
        let code = r.error_detail["code"]
            .as_str()
            .unwrap_or("consent_failed")
            .to_owned();
        app.assistant.error = Some(e.clone());
        if let Some(m) = answer_mut(app, &aid) {
            stream::apply_consent_response(m, &call_id, &decision, false, Some(&code));
        }
        return;
    }
    if r.data["recorded"].as_bool() == Some(false) {
        let reason = r.data["reason"].as_str().unwrap_or("not_found").to_owned();
        app.assistant.error = Some(format!("Could not record tool consent: {reason}"));
        if let Some(m) = answer_mut(app, &aid) {
            stream::apply_consent_response(m, &call_id, &decision, false, Some(&reason));
        }
        return;
    }
    if let Some(m) = answer_mut(app, &aid) {
        stream::apply_consent_response(m, &call_id, &decision, true, None);
    }
}

/// Each answer has a fixed permission and recipient. A new mode cannot
/// release a waiting call or send queued questions with a wider grant.
pub fn set_permission_mode(app: &mut App, mode: PermissionMode) {
    if mode == app.assistant.permission {
        return;
    }
    // Text already goes to this recipient in every mode. A deliberate mode
    // change must not accept a different model, a restored chat or a pending
    // file disclosure on the user's behalf.
    let same_recipient = app.assistant.recipient.as_ref() == Some(&recipient(app));
    hold_queue(app);
    if app.assistant.streaming {
        abort(app);
    }
    app.assistant.permission = mode;
    if same_recipient && !widening_file_access(app) {
        app.assistant.recipient = Some(recipient(app));
    }
}

// ---- Branch and edit ---------------------------------------------------------------------------

pub struct Seed {
    source: Option<String>,
    // A later saved retry must not seed intervening Incognito turns.
    count: usize,
}

/// Keep local recovery links even when a write produced no answer text.
fn kept(messages: &[Msg]) -> Vec<Msg> {
    messages
        .iter()
        .filter(|m| matches!(m.role, Role::User | Role::Assistant))
        .filter_map(|m| {
            let mut n = Msg::new(stream::make_id("msg"), m.role, m.content.clone());
            n.notices = m.notices.clone();
            if m.role == Role::Assistant {
                n.provenance = m
                    .provenance
                    .as_ref()
                    .and_then(super::model::local_provenance);
                if n.provenance.is_some() && m.status == MsgStatus::Error {
                    n.status = MsgStatus::Error;
                    n.finish_reason = Some("error".into());
                }
            }
            // Match history::next_visible so a cancelled, receipt-only
            // reply cannot shift the remaining saved branch out of sync.
            let has_action = n.provenance.as_ref().is_some_and(|p| {
                p.get("restore_point").is_some()
                    || p["write_actions"].is_array()
                    || p.get("local_results").is_some()
            });
            (!n.content.is_empty() || has_action).then_some(n)
        })
        .collect()
}

pub(super) fn hold_queue(app: &mut App) {
    for row in &mut app.assistant.queued {
        row.held = true;
    }
}

fn prepare_branch(app: &mut App, count: usize) {
    clear_evidence(app);
    hold_queue(app);
    let a = &mut app.assistant;
    if let Some(seed) = &mut a.seed_pending {
        seed.count = seed.count.min(count);
    } else {
        a.seed_pending = Some(Seed {
            source: a.session_id.clone(),
            count,
        });
    }
}

/// `branchFromMessage`: a fresh, unsaved conversation up to and including `id`.
pub fn branch(app: &mut App, id: &str) {
    if app.assistant.streaming {
        return;
    }
    let Some(i) = app.assistant.messages.iter().position(|m| m.id == id) else {
        return;
    };
    let entries = kept(&app.assistant.messages[..=i]);
    if entries.is_empty() {
        return;
    }
    prepare_branch(app, entries.len());
    load_messages(app, entries, None);
}

/// `editUserMessage(id, text)`: rewind to just before the prompt and regenerate from the edit,
/// as a new unsaved chat (the original stays in History).
pub fn edit(app: &mut App, id: &str, next: &str) {
    // Rewinding the first message removes the very history that requires
    // recipient review. Keep the edit and the thread intact until accepted.
    if app.assistant.streaming
        || !app.prefs.ai_features
        || needs_review(app, SendAction::Edit(id.to_owned()))
    {
        return;
    }
    let Some(i) = app.assistant.messages.iter().position(|m| m.id == id) else {
        return;
    };
    if app.assistant.messages[i].role != Role::User {
        return;
    }
    let trimmed = next.trim().to_owned();
    if trimmed.is_empty() || !has_model(app) {
        return;
    }
    let Some(book) = book_now(app) else {
        refuse_book_loading(app, Some(&trimmed));
        return;
    };
    let parked = super::tray::capture(app, book);
    // Editing a posted message does not submit the composer's draft.
    if !has_draft(app) {
        app.assistant.page_off = false;
    }
    let prior = kept(&app.assistant.messages[..i]);
    prepare_branch(app, prior.len());
    app.assistant.thread.editing = None;
    load_messages(app, prior, None);
    let item = Queued {
        id: stream::make_id("queued"),
        held: false,
        prompt: trimmed,
        files: vec![],
        parked,
    };
    if !ready(app) {
        app.assistant.queued.insert(0, item);
    } else {
        dispatch(app, item);
    }
}

// ---- Saved chats -------------------------------------------------------------------------------

pub fn resumed(app: &mut App, messages: Vec<Msg>, id: Option<String>) {
    // Another book opened (or the chat was cleared) meanwhile.
    let now = book_now(app);
    let Some(book) = app.assistant.resume_book.take() else {
        return;
    };
    if app.assistant.turn.is_some()
        || app.assistant.streaming
        || app.assistant.generation != app.assistant.resume_generation
        || !same_book(&book, now.as_ref())
    {
        return;
    }
    hold_queue(app);
    hold_draft(
        app,
        app.assistant.draft.text.trim().to_owned(),
        book.clone(),
    );
    let a = &mut app.assistant;
    a.page_off = false;
    a.incognito = false;
    a.chat_files.clear();
    if a.menu == Some(super::Menu::Files) {
        a.menu = None;
    }
    a.queue_menu = None;
    a.uploads.clear();
    a.upload_busy = false;
    a.files.clear();
    a.shown.clear();
    a.focus = None;
    a.seed_pending = None;
    replace_draft(app, "", false);
    let mode = id
        .as_ref()
        .and_then(|i| app.assistant.chat_modes.get(i).copied())
        .unwrap_or_else(|| default_mode(app));
    app.assistant.permission = mode;
    app.assistant.recipient = None;
    load_messages(app, messages, id);
    app.assistant.book = Some(book);
}

// ---- Every frame -------------------------------------------------------------------------------

/// The provider's effort default seeds the session when it is selected; a level the user picked
/// stays theirs (`useProviderDefaultEffort`, without per-model nearest-level fitting).
fn seed_effort(app: &mut App) -> bool {
    let Some((provider, _)) = app.assistant.selection.clone() else {
        return false;
    };
    let book = book_now(app);
    let key = (provider.clone(), book);
    if app.assistant.effort_seed_for.as_ref() == Some(&key) {
        return false;
    }
    let Some(list) = app.assistant.providers.ready() else {
        return false;
    };
    let default = list.iter().find(|p| p.name == provider).and_then(|p| {
        p.raw["default_reasoning_effort"]
            .as_str()
            .map(str::to_owned)
    });
    let book_changed = app
        .assistant
        .effort_seed_for
        .as_ref()
        .is_some_and(|(_, b)| *b != key.1);
    if book_changed {
        app.assistant.effort_chosen = false;
    }
    if !app.assistant.effort_chosen || app.assistant.effort == "auto" {
        app.assistant.effort = default.unwrap_or_else(|| "auto".into());
        app.assistant.effort_chosen = false;
    }
    app.assistant.effort_seed_for = Some(key);
    true
}

/// Queue, book binding, the kill switch and the remembered screen. True when anything changed.
pub fn poll(app: &mut App) -> bool {
    let mut changed = false;
    // AI features off unmounts the session: the running answer stops and the chat is gone.
    if !app.prefs.ai_features {
        if app.assistant.turn.is_some()
            || !app.assistant.messages.is_empty()
            || !app.assistant.queued.is_empty()
            || !app.assistant.files.is_empty()
        {
            app.assistant.queued.clear();
            app.assistant.focus = None;
            app.assistant.incognito = false;
            start_fresh(app);
            changed = true;
        }
        return changed;
    }
    if let Some(id) = app.assistant.session_id.clone() {
        let mode = app.assistant.permission;
        if app.assistant.chat_modes.get(&id) != Some(&mode) {
            app.assistant.chat_modes.insert(id, mode);
        }
    }
    changed |= seed_effort(app);
    changed |= super::tray::poll(app);
    let now = book_now(app);
    // A conversation belongs to the book it started in.
    if let (Some(bound), Some(n)) = (app.assistant.book.clone(), now.as_ref())
        && bound != *n
    {
        let had_file = file_count(app) > 0;
        start_fresh(app);
        if had_file {
            app.toast(
                ToastTone::Warning,
                &t("assistant:queue.bookSwitched.title"),
                Some(t("assistant:queue.bookSwitched.bodyAttachment")),
                Some("assistant-book-switched-attachment"),
            );
        }
        changed = true;
    }
    if let Some(n) = now.as_ref() {
        if app.assistant.focus.as_ref().is_some_and(|f| f.book != *n) {
            app.assistant.focus = None;
            changed = true;
        }
        if let Some(p) = app.assistant.parked.take_if(|p| p.book != *n) {
            if p.handoff() {
                replace_draft(app, "", false);
            }
            notice_book_switched(app, !p.handoff(), p.handoff());
            changed = true;
        }
    }
    // The queue sends its next question once the answer ended and the book is ready.
    changed |= send_next(app);
    // The files list goes with its last file.
    if app.assistant.menu == Some(super::Menu::Files) && app.assistant.chat_files.is_empty() {
        app.assistant.menu = None;
        changed = true;
    }
    // A row's menu goes with its row.
    if let Some(id) = &app.assistant.queue_menu
        && queued_at(app, id).is_none()
    {
        app.assistant.queue_menu = None;
        changed = true;
    }
    changed
}

/// This module's replies.
pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    match tag {
        "assistant.chat" => on_chat_reply(app, r),
        "assistant.consent" => on_consent_reply(app, r),
        _ => {}
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn only_an_item_that_is_the_turns_context_is_read() {
        let page = json!({"route": "/review"});
        let asked = json!({"route": "/overview", "entity_type": "transaction", "entity_id": "t"});
        assert_eq!(
            turn_context(None, asked.clone(), Some(true)),
            (asked.clone(), true)
        );
        // A page request or evidence continuation brings its own context: no pinned read.
        assert_eq!(
            turn_context(Some(page.clone()), asked.clone(), Some(true)),
            (page, false)
        );
        // An item of another book is not sent.
        assert_eq!(
            turn_context(None, asked.clone(), Some(false)),
            (json!({"route": "/overview"}), false)
        );
        let plain = json!({"route": "/overview"});
        assert_eq!(turn_context(None, plain.clone(), None), (plain, false));
    }

    fn book() -> Book {
        ("w".to_owned(), "p".to_owned())
    }

    /// An app that can send: the book's ids known, a model chosen in it, AI features on.
    pub(in crate::assistant) fn ready_app() -> App {
        let mut app = crate::app::tests::quiet_app();
        app.reads.insert(
            "ui.profiles.snapshot".into(),
            Reply {
                kind: "ui.profiles.snapshot".into(),
                data: json!({"activeWorkspaceId": "w", "activeProfileId": "p"}),
                error: None,
                error_detail: Value::Null,
                elapsed: std::time::Duration::ZERO,
            },
        );
        app.prefs.ai_features = true;
        app.route = crate::app::Route("/reports".into());
        let stub = crate::assistant::model::Provider::parse_list(&json!({"providers": [
            {"name": "stub", "base_url": "http://localhost:9/v1", "kind": "local"}]}));
        let row = crate::assistant::model::RowId::of(&stub[0]);
        app.assistant.providers = crate::app::Load::Ready(stub);
        crate::assistant::choose(&mut app, row, "stub-model".into());
        app.assistant.selection_settled = true;
        assert!(ready(&app) && has_model(&app));
        app
    }

    /// A staged file of the open book, as an upload leaves it in the composer.
    fn file(app: &mut App, key: &str, state: FileState) -> ChatFile {
        app.assistant.book = Some(book());
        ChatFile {
            workbook: None,
            key: key.into(),
            view: AttachmentView {
                filename: format!("{key}.csv"),
                kind: Some("delimited".into()),
                size_bytes: Some(3),
            },
            state,
            book: Some(book()),
        }
    }

    fn keys(files: &[ChatFile]) -> Vec<&str> {
        files.iter().map(|f| f.key.as_str()).collect()
    }

    /// The running turn's request and answer ids, with the quiet app's own transport answers
    /// dropped so the test answers the request itself.
    fn running(app: &mut App) -> (String, String) {
        crate::app::tests::drop_answers(app);
        let t = app.assistant.turn.as_ref().expect("a turn runs");
        (t.request_id.clone(), t.assistant_id.clone())
    }

    fn answer<'a>(app: &'a App, id: &str) -> &'a Msg {
        let found = app.assistant.messages.iter().find(|m| m.id == id);
        found.expect("the answer")
    }

    fn chats(app: &App) -> Vec<&Value> {
        let sent = app.sent.iter().filter(|(k, _)| k == "ai.chat");
        sent.map(|(_, a)| a).collect()
    }

    #[test]
    fn expired_workbook_range_leaves_the_original_draft_intact() {
        let mut app = ready_app();
        super::super::quote::mark_range(&mut app, std::sync::Weak::new(), "A1:A3".into());
        app.assistant.draft.insert("Check total");
        let before = app.assistant.draft.text.clone();
        for _ in 0..2 {
            submit(&mut app);
            assert_eq!(app.assistant.draft.text, before);
            assert_eq!(app.assistant.draft.pills().count(), 1);
            assert!(chats(&app).is_empty());
        }
    }

    #[test]
    fn quotes_belong_to_one_question_across_queue_edit_and_retry() {
        let mut app = ready_app();
        assert!(send_prompt(&mut app, "First?", None));
        let (r, _) = running(&mut app);
        super::super::quote::sample(&mut app, "Öl\n\n€12", "Why?");
        super::super::quote::sample(&mut app, "Two", "");
        app.assistant.draft.insert("Check?");
        submit(&mut app);
        assert!(app.assistant.thread.quotes.is_empty());
        let id = app.assistant.queued[0].id.clone();
        edit_queued(&mut app, &id);
        assert_eq!(app.assistant.draft.text, "Why? Two Check?");
        assert_eq!(app.assistant.draft.pills().count(), 2);
        submit(&mut app);
        super::super::quote::sample(&mut app, "For later", "");
        crate::app::tests::answer(&mut app, &r, "ai.chat", json!({"finish_reason":"stop"}));
        app.pump();
        poll(&mut app);
        let expected = "> Öl\n> \n> €12\n\nWhy?\n\n> Two\n\nCheck?";
        assert_eq!(chats(&app)[1]["messages"][2]["content"], expected);
        let (r, id) = running(&mut app);
        crate::app::tests::answer_error(
            &mut app,
            &r,
            json!({"code":"ai_auth_failed","message":"Failed"}),
        );
        app.pump();
        retry(&mut app, &id);
        assert_eq!(chats(&app)[2]["messages"][2]["content"], expected);
        assert_eq!(app.assistant.draft.text.trim(), "For later");
        clear_chat(&mut app);
        assert!(app.assistant.draft.text.is_empty());
        assert!(app.assistant.thread.quotes.is_empty());
    }

    #[test]
    fn failed_dispatch_after_book_switch_drops_quote_previews_too() {
        let mut app = ready_app();
        super::super::quote::sample(&mut app, "Old book", "");
        app.assistant.draft.insert("Explain");
        submit(&mut app);
        let (r, _) = running(&mut app);
        app.reads.get_mut("ui.profiles.snapshot").unwrap().data["activeProfileId"] =
            json!("different");
        crate::app::tests::answer_error(
            &mut app,
            &r,
            json!({"code": "stale_context", "message": "The active book changed"}),
        );
        app.pump();
        assert_eq!(app.assistant.draft.text, "Explain");
        assert!(app.assistant.thread.quotes.is_empty());
    }

    #[test]
    fn quotes_never_return_with_a_stale_books_queued_text() {
        let mut app = ready_app();
        assert!(send_prompt(&mut app, "First?", None));
        super::super::quote::sample(&mut app, "Old book", "");
        app.assistant.draft.insert("Explain");
        submit(&mut app);
        super::super::quote::sample(&mut app, "Another selection", "");
        app.reads.get_mut("ui.profiles.snapshot").unwrap().data["activeProfileId"] =
            json!("different");
        poll(&mut app);
        assert_eq!(app.assistant.draft.text, "Explain");
        assert!(app.assistant.thread.quotes.is_empty());
        assert!(app.assistant.queued.is_empty());
        assert_eq!(chats(&app).len(), 1);
    }

    fn delta(request: &str, text: &str) -> Value {
        json!({"kind": "ai.chat.delta", "request_id": request, "data": {"delta": {"content": text}}})
    }

    /// Send now waits for the stopped turn's session before starting the selected row.
    #[test]
    fn send_now_stops_the_answer_and_its_late_records_miss_the_new_turn() {
        let mut app = ready_app();
        assert!(send_prompt(&mut app, "First?", None));
        let (r1, a1) = running(&mut app);
        assert!(send_prompt(&mut app, "Second?", None));
        assert!(send_prompt(&mut app, "Third?", None));
        assert_eq!(app.assistant.queued.len(), 2, "both wait behind the answer");
        on_progress(&mut app, "assistant.chat", &delta(&r1, "One"));
        let third = app.assistant.queued[1].id.clone();

        send_now(&mut app, &third);
        assert_eq!(chats(&app).len(), 1);
        on_progress(&mut app, "assistant.chat", &delta(&r1, " late"));
        assert_eq!(answer(&app, &a1).content, "One");
        poll(&mut app);
        assert_eq!(chats(&app).len(), 1);
        crate::app::tests::answer(
            &mut app,
            &r1,
            "ai.chat",
            json!({"finish_reason":"cancelled", "session_id":"old"}),
        );
        app.pump();
        poll(&mut app);
        let (r3, a3) = running(&mut app);
        assert_ne!(r3, r1);
        assert_eq!(chats(&app)[1]["session_id"], "old");
        assert!(
            app.sent
                .iter()
                .any(|(k, a)| k == "ai.chat.cancel" && a["target_request_id"] == r1)
        );
        assert_eq!(answer(&app, &a1).status, MsgStatus::Cancelled);
        assert_eq!(chats(&app).len(), 2);
        assert_eq!(
            chats(&app)[1]["messages"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()["content"],
            "Third?"
        );
        let waiting: Vec<&str> = app
            .assistant
            .queued
            .iter()
            .map(|q| q.prompt.as_str())
            .collect();
        assert_eq!(waiting, ["Second?"]);

        on_progress(&mut app, "assistant.chat", &delta(&r1, " late"));
        assert_eq!(answer(&app, &a3).content, "");
        // The new turn's own records and terminal land on it.
        on_progress(&mut app, "assistant.chat", &delta(&r3, "Three."));
        crate::app::tests::answer(&mut app, &r3, "ai.chat", json!({"finish_reason": "stop"}));
        app.pump();
        assert_eq!(answer(&app, &a3).content, "Three.");
        assert_eq!(answer(&app, &a3).status, MsgStatus::Done);
        assert!(!app.assistant.streaming);
        // The queue goes on with what was ahead of it.
        assert!(poll(&mut app));
        assert_eq!(chats(&app).len(), 3);
        assert!(app.assistant.queued.is_empty());
    }

    /// Stop ends the running answer and the next queued question is sent. Send now with
    /// nothing streaming (the queue waits for the provider settings) only reorders.
    #[test]
    fn stop_sends_the_next_and_send_now_reorders_a_waiting_queue() {
        let mut app = ready_app();
        assert!(send_prompt(&mut app, "First?", None));
        let (r1, a1) = running(&mut app);
        assert!(send_prompt(&mut app, "Second?", None));
        abort(&mut app);
        assert_eq!(answer(&app, &a1).status, MsgStatus::Cancelled);
        crate::app::tests::answer(
            &mut app,
            &r1,
            "ai.chat",
            json!({"finish_reason":"cancelled"}),
        );
        app.pump();
        assert!(poll(&mut app));
        assert_eq!(chats(&app).len(), 2, "the next question went out");
        assert!(app.assistant.queued.is_empty());

        let mut app = ready_app();
        app.assistant.selection_settled = false;
        assert!(send_prompt(&mut app, "One", None));
        assert!(send_prompt(&mut app, "Two", None));
        let two = app.assistant.queued[1].id.clone();
        send_now(&mut app, &two);
        let order: Vec<&str> = app
            .assistant
            .queued
            .iter()
            .map(|q| q.prompt.as_str())
            .collect();
        assert_eq!(order, ["Two", "One"]);
        assert!(
            chats(&app).is_empty(),
            "nothing is sent before the book is ready"
        );
        let one = app.assistant.queued[1].id.clone();
        move_to_front(&mut app, &one);
        assert_eq!(app.assistant.queued[0].prompt, "One");
    }

    #[test]
    fn changing_the_selected_model_holds_a_queued_question() {
        let mut app = ready_app();
        assert!(send_prompt(&mut app, "First?", None));
        assert!(send_prompt(&mut app, "Second?", None));
        let row = app.assistant.selection_row.clone().unwrap();
        crate::assistant::choose(&mut app, row, "another-model".into());
        abort(&mut app);
        assert!(app.assistant.queued[0].held);
        assert!(!send_next(&mut app));
        assert_eq!(chats(&app).len(), 1);
    }

    /// A queued question owns the files it was submitted with: one still uploading, or attached
    /// later, belongs to a later message. Edit waits for uploads and keeps the drafts
    /// separate. Remove drops the question with its files. All of them count
    /// toward the chat's eight.
    #[test]
    fn a_queued_question_owns_its_files() {
        let mut app = ready_app();
        app.assistant.streaming = true;
        let (a, up) = (
            file(&mut app, "doc-a", FileState::Ready),
            file(&mut app, "up-1", FileState::Uploading),
        );
        app.assistant.files = vec![a, up];
        assert!(send_prompt(&mut app, "With a file", None));
        assert_eq!(keys(&app.assistant.queued[0].files), ["doc-a"]);
        assert_eq!(
            keys(&app.assistant.files),
            ["up-1"],
            "the upload waits for a later message"
        );
        let b = file(&mut app, "doc-b", FileState::Ready);
        app.assistant.files.push(b);
        assert!(send_prompt(&mut app, "Second", None));
        assert_eq!(keys(&app.assistant.queued[1].files), ["doc-b"]);
        assert_eq!(file_count(&app), 3);
        assert!(holds_file(&app, "doc-a") && !holds_file(&app, "up-1"));

        app.assistant.draft = TextEdit::new("typing");
        let first = app.assistant.queued[0].id.clone();
        edit_queued(&mut app, &first);
        assert_eq!(app.assistant.draft.text, "typing");
        assert_eq!(app.assistant.queued.len(), 2);
        app.assistant.files[0].state = FileState::Ready;
        edit_queued(&mut app, &first);
        assert_eq!(app.assistant.draft.text, "With a file");
        assert!(app.assistant.draft.focused);
        assert_eq!(keys(&app.assistant.files), ["doc-a"]);
        let held = &app.assistant.queued[1];
        assert!(held.held);
        assert_eq!(held.prompt, "typing");
        assert_eq!(keys(&held.files), ["up-1"]);

        let second = app.assistant.queued[0].id.clone();
        remove_queued(&mut app, &second);
        assert_eq!(app.assistant.queued.len(), 1);
        assert_eq!(file_count(&app), 2, "its file went with it");
    }

    #[test]
    fn a_page_request_leaves_the_drafts_transaction_pinned() {
        let mut app = ready_app();
        let model = app.assistant.selection.take();
        crate::assistant::ask_about(&mut app, "tx-1", None, false);
        crate::assistant::hand_off(&mut app, "Fix this");
        assert!(app.assistant.queued[0].held);
        app.assistant.selection = model;
        submit(&mut app);
        let sent = chats(&app)[0];
        assert_eq!(sent["screen_context"]["entity_id"], "tx-1");
        assert_eq!(sent["read_pinned_entity"], true);
        assert_eq!(sent["desktop_guidance"], true);
    }

    /// A queued page request keeps its original page through editing.
    #[test]
    fn an_edited_page_request_keeps_its_page() {
        let mut app = ready_app();
        app.assistant.streaming = true;
        let handoff = Parked::page(super::super::screen::context_for("/journals", ""), book());
        app.assistant.files = vec![file(&mut app, "draft", FileState::Ready)];
        assert!(send_prompt(&mut app, "Why is this held?", Some(handoff)));
        assert!(app.assistant.queued[0].files.is_empty());
        assert_eq!(keys(&app.assistant.files), ["draft"]);
        app.assistant.files.clear();
        let id = app.assistant.queued[0].id.clone();
        edit_queued(&mut app, &id);
        assert!(app.assistant.queued.is_empty());
        assert_eq!(app.assistant.draft.text, "Why is this held?");
        let parked = app.assistant.parked.as_ref().expect("parked again");
        assert_eq!(parked.context["route"], "/journals");
        assert!(send_prompt(&mut app, "Why is this held?", None));
        let q = &app.assistant.queued[0];
        assert_eq!(
            (q.parked.context["route"].as_str(), q.parked.handoff()),
            (Some("/journals"), true)
        );
        // A separate draft must survive both a failed dispatch and a book switch.
        let id = q.id.clone();
        replace_draft(&mut app, "My draft", false);
        edit_queued(&mut app, &id);
        app.assistant.draft = TextEdit::new("My edited page question");
        app.assistant.streaming = false;
        submit(&mut app);
        app.pump();
        assert_eq!(app.assistant.draft.text, "My edited page question");
        assert_eq!(super::super::tray::build(&app).screen["route"], "/journals");
        assert!(app.assistant.queued[0].held);
        assert!(!send_next(&mut app));
        app.reads.get_mut("ui.profiles.snapshot").unwrap().data["activeProfileId"] = json!("next");
        poll(&mut app);
        assert_eq!(app.assistant.draft.text, "My draft");
        assert!(app.assistant.parked.is_none());
        assert!(app.assistant.queued.is_empty());
    }

    #[test]
    fn uncached_cloud_selection_minimizes_the_first_request() {
        let mut app = ready_app();
        app.assistant.selection.as_mut().unwrap().1 = "qwen3:cloud".into();
        assert!(private(&app));
        app.assistant.draft = TextEdit::new("What changed?");
        submit(&mut app);
        assert_eq!(chats(&app)[0]["sharing"], "book");
        assert!(chats(&app)[0]["screen_context"].is_null());
    }

    #[test]
    fn retry_requires_files_from_earlier_messages_too() {
        let mut app = ready_app();
        app.assistant.chat_files = vec![file(&mut app, "earlier", FileState::Ready)];
        accept_recipient(&mut app);
        assert!(send_prompt(&mut app, "Describe it", None));
        let (rid, id) = running(&mut app);
        crate::app::tests::answer_error(
            &mut app,
            &rid,
            json!({"code":"ai_auth_failed", "message":"Sign in"}),
        );
        app.pump();
        assert!(can_retry(&app, &id));
        remove_chat_file(&mut app, "earlier");
        assert!(!can_retry(&app, &id));
        retry(&mut app, &id);
        assert_eq!(chats(&app).len(), 1);
    }

    #[test]
    fn retry_after_switching_models_keeps_the_local_calculation_on_the_card() {
        let mut app = ready_app();
        assert!(send_prompt(&mut app, "Compare signing rules.", None));
        let (rid, card) = running(&mut app);
        let local = json!({"calculation":"W1 | canary-result","wallets":["W1 = canary-vault"]});
        crate::app::tests::answer(
            &mut app,
            &rid,
            "ai.chat",
            json!({"finish_reason":"stop","session_id":"saved","provenance":{"local_results":[local]}}),
        );
        app.pump();
        replace_draft(&mut app, "Explain that.", false);
        submit(&mut app);
        let (rid, failed) = running(&mut app);
        crate::app::tests::answer_error(
            &mut app,
            &rid,
            json!({"code":"ai_auth_failed","message":"Sign in"}),
        );
        app.pump();
        app.assistant.selection.as_mut().unwrap().1 = "another-model".to_owned();
        retry(&mut app, &failed);
        assert_eq!(chats(&app).len(), 2);
        app.assistant
            .pending_send
            .clone()
            .unwrap()
            .confirm(&mut app);
        let sent = chats(&app);
        assert_eq!(sent.len(), 3);
        assert_eq!(sent[2]["model"], "another-model");
        for args in &sent[1..] {
            assert_eq!(args["session_id"], "saved");
            assert_eq!(args["messages"][0]["content"], "Compare signing rules.");
            assert_eq!(args["messages"][2]["content"], "Explain that.");
            assert!(!args.to_string().contains("canary-"));
        }
        let shown = answer(&app, &card).provenance.as_ref().unwrap();
        assert_eq!(shown["local_results"][0], local);
    }

    #[test]
    fn retry_reuses_the_original_turn_once_and_holds_follow_ups() {
        let mut app = ready_app();
        set_permission_mode(&mut app, PermissionMode::Approval);
        let f = file(&mut app, "ledger", FileState::Ready);
        app.assistant.files.push(f);
        submit(&mut app);
        let (rid, id) = running(&mut app);
        assert!(send_prompt(&mut app, "later", None));
        replace_draft(&mut app, "new draft", false);
        crate::app::tests::answer_error(
            &mut app,
            &rid,
            json!({"code":"ai_auth_failed","message":"Sign in"}),
        );
        app.pump();
        assert!(app.assistant.queued[0].held);
        assert!(!send_next(&mut app));
        assert!(can_retry(&app, &id));
        app.assistant.selection.as_mut().unwrap().1 = "another-model".to_owned();
        retry(&mut app, &id);
        assert_eq!(chats(&app).len(), 1);
        let pending = app.assistant.pending_send.clone().unwrap();
        pending.confirm(&mut app);
        retry(&mut app, &id);
        let requests = chats(&app);
        assert_eq!(requests.len(), 2);
        for key in [
            "messages",
            "attachments",
            "analyze_tables",
            "expected_scope",
        ] {
            assert_eq!(requests[0][key], requests[1][key], "{key}");
        }
        assert_eq!(requests[1]["analyze_tables"], true);
        assert_eq!(app.assistant.draft.text, "new draft");
        assert_eq!(app.assistant.messages.len(), 2);
        let (rid, id) = running(&mut app);
        crate::app::tests::answer_error(
            &mut app,
            &rid,
            json!({"code":"ai_rate_limited","message":"Wait"}),
        );
        app.pump();
        remove_chat_file(&mut app, "ledger");
        assert!(!can_retry(&app, &id));
    }

    #[test]
    fn retry_never_replays_a_partial_answer_or_another_book() {
        for piece in ["Partial", "   ", ""] {
            let mut app = ready_app();
            assert!(send_prompt(&mut app, "Hello", None));
            let (rid, id) = running(&mut app);
            if !piece.is_empty() {
                on_progress(&mut app, "assistant.chat", &delta(&rid, piece));
            }
            crate::app::tests::answer_error(
                &mut app,
                &rid,
                json!({"code":"ai_unavailable","message":"Offline"}),
            );
            app.pump();
            assert_eq!(can_retry(&app, &id), piece.trim().is_empty());
            app.assistant.book = Some(("other".into(), "book".into()));
            retry(&mut app, &id);
            assert_eq!(chats(&app).len(), 1);
        }
    }

    #[test]
    fn a_mode_change_alone_does_not_interrupt_a_text_chat() {
        let mut app = ready_app();
        app.assistant.selection.as_mut().unwrap().1 = "qwen3:cloud".into();
        app.assistant.permission = PermissionMode::Auto;
        assert!(send_prompt(&mut app, "Hello?", None));
        let (id, _) = running(&mut app);
        crate::app::tests::answer(&mut app, &id, "ai.chat", json!({"finish_reason":"stop"}));
        app.pump();
        set_permission_mode(&mut app, PermissionMode::FullAccess);
        assert_eq!(send_blocked_reason(&app), None);
        assert_eq!(chats(&app).len(), 1);
        assert!(send_prompt(&mut app, "Continue", None));
        assert_eq!(chats(&app)[1]["permission_mode"], "full_access");
        assert_eq!(chats(&app)[1]["messages"][0]["content"], "Hello?");
    }

    #[test]
    fn explicit_submit_targets_the_current_model_once_and_holds_older_questions() {
        let mut app = ready_app();
        app.assistant.book = book_now(&app);
        app.assistant
            .messages
            .push(Msg::new("q", Role::User, "Previous"));
        accept_recipient(&mut app);
        app.assistant.streaming = true;
        assert!(send_prompt(&mut app, "For the old model", None));
        app.assistant.streaming = false;
        app.assistant.selection.as_mut().unwrap().1 = "another-model".to_owned();
        replace_draft(&mut app, "Follow up", false);
        assert!(chats(&app).is_empty());
        submit(&mut app);
        submit(&mut app);
        assert!(app.assistant.pending_send.is_none());
        assert_eq!(chats(&app).len(), 1);
        assert_eq!(chats(&app)[0]["model"], "another-model");
        assert_eq!(chats(&app)[0]["messages"][1]["content"], "Follow up");
        assert!(app.assistant.queued[0].held);
    }

    #[test]
    fn changing_mode_never_accepts_new_recipients_or_shares_earlier_files() {
        let mut app = ready_app();
        app.assistant.permission = PermissionMode::Approval;
        app.assistant
            .messages
            .push(Msg::new("q", Role::User, "Hello?"));
        app.assistant.chat_files = vec![file(&mut app, "statement", FileState::Ready)];
        accept_recipient(&mut app);
        set_permission_mode(&mut app, PermissionMode::FullAccess);
        assert!(review_recipient(&app) && widening_file_access(&app));
        set_permission_mode(&mut app, PermissionMode::Approval);
        assert!(!review_recipient(&app));
        remove_chat_file(&mut app, "statement");
        app.assistant.selection.as_mut().unwrap().1 = "another-model".into();
        set_permission_mode(&mut app, PermissionMode::FullAccess);
        assert!(review_recipient(&app) && !widening_file_access(&app));
        assert!(chats(&app).is_empty());
    }

    #[test]
    fn permission_change_cancels_and_holds_queued_work() {
        let mut app = ready_app();
        assert!(!private(&app));
        assert!(send_prompt(&mut app, "First", None));
        assert!(send_prompt(&mut app, "Queued", None));
        set_permission_mode(&mut app, PermissionMode::Approval);
        assert!(private(&app));
        assert!(app.assistant.turn.as_ref().unwrap().stopping);
        assert!(app.assistant.queued[0].held);
        assert!(!review_recipient(&app));
        assert_eq!(chats(&app).len(), 1);
    }

    #[test]
    fn private_handoff_stays_a_draft_until_send() {
        let mut app = ready_app();
        set_permission_mode(&mut app, PermissionMode::Approval);
        let parked = Parked::page(json!({"route":"/reports"}), book());
        assert!(send_prompt(
            &mut app,
            "Generated from this book",
            Some(parked)
        ));
        assert!(chats(&app).is_empty());
        assert_eq!(app.assistant.draft.text, "Generated from this book");
        submit(&mut app);
        assert!(chats(&app)[0]["screen_context"].is_null());
        assert_eq!(chats(&app)[0]["permission_mode"], "approval");
    }

    #[test]
    fn bare_statement_and_mixed_file_sends_stay_in_inspection() {
        let mut app = ready_app();
        set_permission_mode(&mut app, PermissionMode::FullAccess);
        let mut pdf = file(&mut app, "statement", FileState::Ready);
        pdf.view.kind = Some("pdf".into());
        pdf.view.filename = "statement.pdf".into();
        app.assistant.files = vec![pdf, file(&mut app, "ledger", FileState::Ready)];
        assert!(can_submit(&app));
        assert!(chats(&app).is_empty());
        submit(&mut app);
        let args = chats(&app)[0];
        assert_eq!(args["inspect_files"], true);
        assert!(args.get("analyze_tables").is_none());
        assert_eq!(args["attachments"].as_array().unwrap().len(), 2);
        assert!(args["screen_context"].is_null());
        assert!(review_recipient(&app));
        accept_recipient(&mut app);
        assert!(!review_recipient(&app));
    }

    #[test]
    fn retrying_or_editing_an_unsent_file_check_does_not_add_typed_text() {
        for queued in [false, true] {
            let mut app = ready_app();
            set_permission_mode(&mut app, PermissionMode::FullAccess);
            let mut pdf = file(&mut app, "statement", FileState::Ready);
            pdf.view.kind = Some("pdf".into());
            pdf.view.filename = "statement.pdf".into();
            app.assistant.files = vec![pdf];
            app.assistant.streaming = queued;
            submit(&mut app);
            if queued {
                app.assistant.streaming = false;
                let id = app.assistant.queued[0].id.clone();
                edit_queued(&mut app, &id);
            } else {
                // The quiet app's daemon refuses dispatch before the first record.
                app.pump();
            }
            assert!(app.assistant.draft.text.is_empty());
            assert_eq!(keys(&app.assistant.files), ["statement"]);
            let before = chats(&app).len();
            submit(&mut app);
            let retry = chats(&app)[before];
            assert_eq!(retry["inspect_files"], true);
            assert!(retry["screen_context"].is_null());
        }
    }

    #[test]
    fn full_access_table_follow_up_needs_only_one_explicit_send() {
        let mut app = ready_app();
        set_permission_mode(&mut app, PermissionMode::FullAccess);
        app.assistant.files = vec![file(&mut app, "ledger", FileState::Ready)];
        submit(&mut app);
        let (id, _) = running(&mut app);
        crate::app::tests::answer(&mut app, &id, "ai.chat", json!({"finish_reason":"stop"}));
        app.pump();
        assert!(review_recipient(&app) && widening_file_access(&app));
        replace_draft(&mut app, "Explain that", false);
        submit(&mut app);
        assert!(app.assistant.pending_send.is_none());
        assert_eq!(chats(&app)[1]["attachments"][0]["token"], "ledger");
        assert_eq!(chats(&app).len(), 2);
    }

    #[test]
    fn bare_table_send_and_recipient_changes_are_explicit() {
        let mut app = ready_app();
        set_permission_mode(&mut app, PermissionMode::Approval);
        app.assistant.files = vec![file(&mut app, "sensitive", FileState::Ready)];
        assert!(can_submit(&app));
        assert!(chats(&app).is_empty());
        submit(&mut app);
        let args = chats(&app)[0];
        assert_eq!(args["permission_mode"], "approval");
        assert_eq!(args["analyze_tables"], true);
        assert!(args["screen_context"].is_null());
        let (id, _) = running(&mut app);
        assert!(send_prompt(&mut app, "Queued", None));
        app.assistant.selection.as_mut().unwrap().1 = "another-model".to_owned();
        crate::app::tests::answer(&mut app, &id, "ai.chat", json!({"finish_reason":"stop"}));
        app.pump();
        assert!(review_recipient(&app));
        assert!(!send_next(&mut app));
        assert_eq!(chats(&app).len(), 1);
        accept_recipient(&mut app);
        assert!(app.assistant.queued[0].held);
        assert!(!send_next(&mut app));
        assert!(send_prompt(&mut app, "Now continue", None));
        assert_eq!(chats(&app)[1]["model"], "another-model");
    }

    #[test]
    fn editing_history_holds_waiting_questions_with_their_own_files() {
        let mut app = ready_app();
        accept_recipient(&mut app);
        app.assistant.selection_settled = false;
        app.assistant
            .messages
            .push(Msg::new("earlier", Role::User, "Previous"));
        app.assistant.files = vec![file(&mut app, "later", FileState::Ready)];
        assert!(send_prompt(&mut app, "Waiting", None));
        edit(&mut app, "earlier", "Revised");
        app.assistant.selection_settled = true;
        assert!(send_next(&mut app));
        assert!(chats(&app)[0].get("attachments").is_none());
        let row = &app.assistant.queued[0];
        assert!(row.held);
        assert_eq!(keys(&row.files), ["later"]);
    }

    #[test]
    fn failed_dispatch_leaves_another_edit_and_its_files_alone() {
        let mut app = ready_app();
        app.assistant.files = vec![file(&mut app, "a", FileState::Ready)];
        assert!(send_prompt(&mut app, "First", None));
        app.assistant.page_off = true;
        app.assistant.files = vec![file(&mut app, "b", FileState::Ready)];
        assert!(send_prompt(&mut app, "Second", None));
        let id = app.assistant.queued[0].id.clone();
        edit_queued(&mut app, &id);
        app.pump();
        assert_eq!(app.assistant.draft.text, "Second");
        assert!(super::super::tray::build(&app).screen.is_null());
        assert_eq!(keys(&app.assistant.files), ["b"]);
        let first = &app.assistant.queued[0];
        assert!(first.held);
        assert_eq!(keys(&first.files), ["a"]);
        let id = first.id.clone();
        assert!(!send_next(&mut app));
        send_now(&mut app, &id);
        assert!(send_next(&mut app));
        assert_eq!(
            chats(&app)[1]["attachments"],
            json!([{"token":"a","new":true}])
        );
        assert_eq!(keys(&app.assistant.files), ["b"]);
    }

    /// The composer holds what the next message adds. A sent file leaves it for the chat's own
    /// list: the message shows it, later turns name its token again without `new`, and the
    /// daemon's expiry removes it from the chat.
    #[test]
    fn sent_files_leave_the_composer_and_stay_with_the_chat() {
        let mut app = ready_app();
        let a = file(&mut app, "doc-a", FileState::Ready);
        app.assistant.files = vec![a];
        app.assistant.resume_book = Some(book());
        assert!(send_prompt(&mut app, "Read this", None));
        let (r1, _) = running(&mut app);
        resumed(&mut app, Vec::new(), Some("old".into()));
        assert!(app.assistant.files.is_empty(), "the composer is clear");
        assert_eq!(keys(&app.assistant.chat_files), ["doc-a"]);
        assert_eq!(
            chats(&app)[0]["attachments"],
            json!([{"token": "doc-a", "new": true}])
        );
        let shown = &app.assistant.messages[0].attachments;
        assert_eq!(shown.len(), 1, "the message shows its file");
        crate::app::tests::answer(&mut app, &r1, "ai.chat", json!({"finish_reason": "stop"}));
        app.pump();

        // A question without a file still names the chat's.
        assert!(send_prompt(&mut app, "And the totals?", None));
        let (r2, _) = running(&mut app);
        assert_eq!(chats(&app)[1]["attachments"], json!([{"token": "doc-a"}]));
        assert!(app.assistant.messages[2].attachments.is_empty());
        crate::app::tests::answer(&mut app, &r2, "ai.chat", json!({"finish_reason": "stop"}));
        app.pump();

        let b = file(&mut app, "doc-b", FileState::Ready);
        app.assistant.files = vec![b];
        assert!(send_prompt(&mut app, "And this one", None));
        let (r3, _) = running(&mut app);
        assert_eq!(
            chats(&app)[2]["attachments"],
            json!([{"token": "doc-a"}, {"token": "doc-b", "new": true}])
        );
        assert_eq!(file_count(&app), 2);
        crate::app::tests::answer(
            &mut app,
            &r3,
            "ai.chat",
            json!({"finish_reason": "stop", "expired_attachments": ["doc-a"]}),
        );
        app.pump();
        assert_eq!(keys(&app.assistant.chat_files), ["doc-b"]);
        let expired = app
            .toasts
            .iter()
            .find(|t| t.key == Some("assistant-attachment-expired"));
        assert!(
            expired.is_some_and(|t| t.body.as_deref().is_some_and(|b| b.contains("doc-a.csv")))
        );

        // A new chat holds none of them.
        clear_chat(&mut app);
        assert_eq!(file_count(&app), 0);
        assert!(app.assistant.shown.is_empty());
    }

    #[test]
    fn keep_going_preserves_streamed_text_and_displays_the_flushed_tail() {
        let mut app = ready_app();
        app.assistant.book = Some(book());
        accept_recipient(&mut app);
        app.assistant.session_id = Some("saved".into());
        assert!(send_prompt(&mut app, "Check", None));
        let (rid, id) = running(&mut app);
        for record in [
            delta(&rid, "Prüfe."),
            json!({"kind": "ai.chat.tool_call", "request_id": rid,
                "data": {"call_id": "c1", "name": "ui.overview.snapshot", "kind_class": "read_only"}}),
            json!({"kind": "ai.chat.tool_result", "request_id": rid,
                "data": {"call_id": "c1", "ok": true}}),
            delta(&rid, "a <"),
        ] {
            on_progress(&mut app, "assistant.chat", &record);
        }
        crate::app::tests::answer(
            &mut app,
            &rid,
            "ai.chat",
            json!({"finish_reason": "tool_loop_max_iterations"}),
        );
        app.pump();
        let work = crate::assistant::thread::work::work(answer(&app, &id));
        assert_eq!(work.answer, Some("a <"));
        keep_going(&mut app);
        assert_eq!(chats(&app)[1]["session_id"], "saved");
        assert_eq!(chats(&app)[1]["messages"][1]["content"], "Prüfe.a <");
    }

    /// An answer that ran out of rounds offers Keep going while it is the chat's last and nothing
    /// runs: one ordinary message in the interface's language, sent with the chat's history,
    /// the empty answer included, so the daemon can match the paused turn.
    #[test]
    fn a_paused_answer_offers_keep_going_once() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let mut app = ready_app();
        assert!(send_prompt(&mut app, "Import the file", None));
        let (r1, a1) = running(&mut app);
        // Not while it runs.
        assert!(!paused_at(&app, &a1));
        crate::app::tests::answer(
            &mut app,
            &r1,
            "ai.chat",
            json!({"finish_reason": "tool_loop_max_iterations"}),
        );
        app.pump();
        assert_eq!(answer(&app, &a1).status, MsgStatus::Done);
        assert!(answer(&app, &a1).content.is_empty());
        app.assistant.files = vec![
            file(&mut app, "private", FileState::Ready),
            file(&mut app, "upload", FileState::Uploading),
        ];
        app.assistant.draft = TextEdit::new("Later");
        app.assistant.parked = Some(Parked::page(json!({"route":"/journals"}), book()));
        assert!(paused_at(&app, &a1) && can_keep_going(&app));
        keep_going(&mut app);
        let (_, a2) = running(&mut app);
        assert_eq!(chats(&app)[1]["resume_work"], true);
        assert!(chats(&app)[1].get("attachments").is_none());
        assert_eq!(chats(&app)[1]["screen_context"], Value::Null);
        assert_eq!(
            chats(&app)[0]["conversation_id"],
            chats(&app)[1]["conversation_id"]
        );
        assert_eq!(keys(&app.assistant.files), ["private", "upload"]);
        assert_eq!(app.assistant.draft.text, "Later");
        assert_eq!(super::super::tray::build(&app).screen["route"], "/journals");
        let sent = chats(&app)[1]["messages"].clone();
        assert_eq!(
            sent,
            json!([
                {"role": "user", "content": "Import the file"},
                {"role": "assistant", "content": ""},
                {"role": "user", "content": "Keep going: finish the task."}
            ])
        );
        // Once it is no longer the last answer, or something runs, it offers nothing.
        assert!(!paused_at(&app, &a1) && !paused_at(&app, &a2));
        keep_going(&mut app);
        assert_eq!(chats(&app).len(), 2);
    }

    #[test]
    fn only_keep_going_opts_in_to_the_private_continuation_note() {
        for explicit in [false, true] {
            let mut app = ready_app();
            set_permission_mode(&mut app, PermissionMode::Approval);
            assert!(send_prompt(&mut app, "Check", None));
            let (request, _) = running(&mut app);
            crate::app::tests::answer(
                &mut app,
                &request,
                "ai.chat",
                json!({"finish_reason": "tool_loop_max_iterations"}),
            );
            app.pump();
            if explicit {
                keep_going(&mut app);
            } else {
                assert!(send_prompt(
                    &mut app,
                    &t("assistant:message.keepGoingPrompt"),
                    None
                ));
            }
            assert_eq!(chats(&app)[1]["resume_work"] == true, explicit);
        }
    }

    #[test]
    fn branching_skips_receipt_only_replies_but_keeps_receipts_with_cards_and_text() {
        let mut empty = Msg::new("cancelled", Role::Assistant, "");
        empty.provenance = Some(json!({"privacy_receipt":{"local":true}}));
        let mut text = Msg::new("answer", Role::Assistant, "Ready");
        text.provenance = empty.provenance.clone();
        let mut card = Msg::new("card", Role::Assistant, "");
        card.provenance =
            Some(json!({"privacy_receipt":{"local":true},"local_results":[{"wallet":"local"}]}));
        let entries = kept(&[empty, text, card]);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].content, "Ready");
        assert!(entries[1].provenance.as_ref().unwrap()["local_results"].is_array());
        for entry in entries {
            assert_eq!(entry.provenance.unwrap()["privacy_receipt"]["local"], true);
        }
    }

    #[test]
    fn stored_change_without_a_snapshot_survives_a_branch() {
        let entries = super::super::model::stored_messages(&json!({"messages":[
            {"role":"assistant","content":"","finish_reason":"error","provenance":{"write_actions":[{"tool":"ui.journals.process"}]}}
        ]}));
        let copy = kept(&entries);
        let receipt = copy[0].provenance.as_ref().unwrap();
        assert_eq!(receipt["write_actions"][0]["tool"], "ui.journals.process");
        assert!(receipt.get("restore_point").is_none());
    }

    #[test]
    fn stored_error_can_show_local_results_without_a_write() {
        let entries = super::super::model::stored_messages(&json!({"messages":[
            {"role":"assistant","content":"","finish_reason":"error","provenance":{"local_results":[{"wallet":"local"}]}}
        ]}));
        let entries = kept(&entries);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].status, MsgStatus::Error);
        assert_eq!(
            entries[0].provenance.as_ref().unwrap()["local_results"][0]["wallet"],
            "local"
        );
    }

    #[test]
    fn branching_keeps_local_recovery_out_of_provider_messages() {
        let mut app = ready_app();
        let entries = super::super::model::stored_messages(&json!({"messages":[
            {"role":"user","content":"Change it"},
            {"role":"assistant","content":"","finish_reason":"error","provenance":{"restore_point":"local-point","write_actions":[{"tool":"edit"}],"local_results":[{"wallet":"canary-local"}],"notices":["fast_mode_unavailable"]}}
        ]}));
        app.assistant.resume_book = Some(book());
        app.assistant.resume_generation = app.assistant.generation;
        resumed(&mut app, entries, Some("original".into()));
        branch(&mut app, "stored-1");
        let copy = &app.assistant.messages[1];
        assert_eq!(copy.status, MsgStatus::Error);
        assert_eq!(
            copy.provenance.as_ref().unwrap()["restore_point"],
            "local-point"
        );
        assert_eq!(
            copy.provenance.as_ref().unwrap()["local_results"][0]["wallet"],
            "canary-local"
        );
        assert!(copy.notices.is_empty());
        let id = copy.id.clone();
        branch(&mut app, &id);
        assert!(!send_prompt(&mut app, "Continue", None));
        accept_recipient(&mut app);
        assert!(send_prompt(&mut app, "Continue", None));
        let args = chats(&app)[0];
        assert_eq!(args["seed_session_id"], "original");
        assert_eq!(
            args["messages"][1],
            json!({"role":"assistant","content":""})
        );
        assert!(!args.to_string().contains("local-point"));
        for (finish, session, incognito) in [
            ("cancelled", None, true),
            ("stop", None, false),
            ("stop", Some("saved"), false),
        ] {
            let (request, _) = running(&mut app);
            crate::app::tests::answer(
                &mut app,
                &request,
                "ai.chat",
                json!({"finish_reason":finish, "session_id":session}),
            );
            app.pump();
            app.assistant.incognito = incognito;
            assert!(send_prompt(&mut app, "Again", None));
            let args = *chats(&app).last().unwrap();
            if session.is_some() {
                assert_eq!(args["session_id"], "saved");
                assert!(args.get("seed_history").is_none());
            } else {
                assert_eq!(args["seed_session_id"], "original");
                assert_eq!(args["seed_count"], 2);
            }
        }
    }

    #[test]
    fn reopening_a_paused_chat_restores_keep_going() {
        let mut app = ready_app();
        for text in ["", "Part one"] {
            let entries = crate::assistant::model::stored_messages(&json!({"messages":[
                {"role":"user","content":"Check"},
                {"role":"assistant","content":text,"finish_reason":"tool_loop_max_iterations"}
            ]}));
            load_messages(&mut app, entries, Some("saved".into()));
            assert!(paused_at(&app, "stored-1"));
        }
    }

    #[test]
    fn opening_history_holds_unsent_work_and_drops_sent_files() {
        let mut app = ready_app();
        app.assistant.selection_settled = false;
        accept_recipient(&mut app);
        app.assistant.chat_files = vec![file(&mut app, "sent", FileState::Ready)];
        app.assistant.files = vec![file(&mut app, "queued", FileState::Ready)];
        assert!(send_prompt(&mut app, "Waiting", None));
        app.assistant.page_off = true;
        app.assistant.files = vec![file(&mut app, "draft", FileState::Ready)];
        app.assistant.resume_book = Some(book());
        app.assistant.resume_generation = app.assistant.generation;
        resumed(&mut app, vec![], Some("saved".into()));
        app.assistant.selection_settled = true;
        assert!(!send_next(&mut app));
        assert!(app.assistant.chat_files.is_empty() && app.assistant.files.is_empty());
        assert_eq!(keys(&app.assistant.queued[0].files), ["queued"]);
        let draft = app.assistant.queued[1].id.clone();
        edit_queued(&mut app, &draft);
        assert_eq!(keys(&app.assistant.files), ["draft"]);
        assert!(super::super::tray::build(&app).screen.is_null());
    }

    /// Opening a saved chat stops unfinished uploads. Late replies cannot revive them.
    #[test]
    fn a_resumed_chat_stops_the_composers_uploads() {
        let mut app = ready_app();
        let up = file(&mut app, "upload-1", FileState::Uploading);
        app.assistant.files = vec![up];
        app.assistant.uploads = vec![crate::assistant::composer::Upload {
            key: "upload-1".into(),
            bytes: vec![0; 8].into(),
            offset: 0,
            upload_id: None,
            book: book(),
        }];
        app.assistant.upload_busy = true;
        app.assistant.upload_sent.push_back("upload-1".into());
        app.assistant.resume_book = Some(book());
        app.assistant.resume_generation = app.assistant.generation;
        resumed(&mut app, vec![], Some("chat-1".into()));
        assert!(app.assistant.files.is_empty() && app.assistant.uploads.is_empty());
        assert!(app.assistant.queued.is_empty());
        assert!(!app.assistant.upload_busy);
        // The chunk that was out is answered into nothing.
        let before = app.sent.len();
        crate::assistant::composer::on_upload_reply(
            &mut app,
            &Reply {
                kind: "ui.chat.attachments.upload".into(),
                data: json!({"complete": true, "document_token": "tok-1"}),
                error: None,
                error_detail: Value::Null,
                elapsed: std::time::Duration::ZERO,
            },
        );
        assert_eq!(app.sent.len(), before, "no further chunk");
        assert_eq!(file_count(&app), 0);
    }

    /// A file staged since dispatch is a separate draft, even before typing.
    #[test]
    fn a_refused_turn_gives_its_files_back() {
        let mut app = ready_app();
        let a = file(&mut app, "doc-a", FileState::Ready);
        app.assistant.files = vec![a];
        assert!(send_prompt(&mut app, "Read this", None));
        let (r1, _) = running(&mut app);
        let later = file(&mut app, "doc-b", FileState::Ready);
        app.assistant.files.push(later);
        crate::app::tests::answer_error(
            &mut app,
            &r1,
            json!({"code": "stale_context", "message": "The active book changed"}),
        );
        app.pump();
        assert!(
            app.assistant.messages.is_empty(),
            "the turn it never had is gone"
        );
        assert_eq!(keys(&app.assistant.files), ["doc-b"]);
        assert!(app.assistant.chat_files.is_empty() && app.assistant.shown.is_empty());
        let refused = app.assistant.queued[0].id.clone();
        edit_queued(&mut app, &refused);
        assert_eq!(app.assistant.draft.text, "Read this");
        assert_eq!(keys(&app.assistant.files), ["doc-a"]);
        let files = app.assistant.queued[0].id.clone();
        send_now(&mut app, &files);
        assert!(!send_next(&mut app));

        // The test supervisor has no daemon. Let the actual dispatch failure arrive.
        submit(&mut app);
        assert_eq!(
            chats(&app)[1]["attachments"],
            json!([{"token":"doc-a","new":true}])
        );
        app.pump();
        assert!(app.assistant.error.is_some());
        assert!(app.assistant.messages.is_empty() && app.assistant.chat_files.is_empty());
        assert_eq!(keys(&app.assistant.files), ["doc-a"]);
        assert_eq!(app.assistant.draft.text, "Read this");
        edit_queued(&mut app, &files);
        assert!(app.assistant.draft.text.is_empty());
        assert_eq!(keys(&app.assistant.files), ["doc-b"]);
        assert_eq!(keys(&app.assistant.queued[0].files), ["doc-a"]);
    }

    /// Questions of another book go back to the draft; their files, staged for that book, are
    /// dropped and never reach this book's composer.
    #[test]
    fn another_books_queued_files_are_dropped() {
        let mut app = ready_app();
        app.assistant.streaming = true;
        let mut other = file(&mut app, "doc-x", FileState::Ready);
        other.book = Some(("w".into(), "other".into()));
        app.assistant.book = None;
        assert!(send_prompt(&mut app, "Mine", None));
        app.assistant.queued[0].parked.book = ("w".into(), "other".into());
        app.assistant.queued[0].files = vec![other.clone()];
        app.assistant.streaming = false;
        assert!(poll(&mut app));
        assert!(app.assistant.queued.is_empty());
        assert_eq!(app.assistant.draft.text, "Mine");
        assert_eq!(file_count(&app), 0);
        // Edit on such a row drops them too.
        app.assistant.streaming = true;
        assert!(send_prompt(&mut app, "Again", None));
        app.assistant.queued[0].files = vec![other];
        app.assistant.queued[0].parked.book = ("w".into(), "other".into());
        let id = app.assistant.queued[0].id.clone();
        edit_queued(&mut app, &id);
        assert!(app.assistant.files.is_empty());
        assert!(poll(&mut app));
        assert!(app.assistant.parked.is_none());
        assert_eq!(app.assistant.draft.text, "Again\n\nMine");
    }

    #[test]
    fn an_unknown_open_book_is_not_another() {
        let b = ("w".to_owned(), "p".to_owned());
        assert!(same_book(&b, None));
        assert!(same_book(&b, Some(&b)));
        assert!(!same_book(&b, Some(&("w".to_owned(), "q".to_owned()))));
    }
}
