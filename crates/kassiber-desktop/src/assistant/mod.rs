//! The Assistant lives in one panel, docked or expanded over the current page.
//!
//! Registered in `main.rs` (view, poll, keys, scenes) and `app.rs` (state, replies, stream
//! records) through the functions below; everything else for this area lives under
//! `src/assistant/`. The conversation engine is `chat.rs` (`ai.chat` streaming, stop, approvals,
//! permission mode, queue, branch/edit, saved chats, book binding).
//!
//! Privacy: mounting reads only what the daemon already has (`ai.providers.list`, cached-only
//! check results, `ui.chat.sessions.*`). Everything that contacts a provider runs only from the
//! user's own action, as in the web: a sent question (`ai.chat`), **Check models**
//! (`ai.list_models` with `refresh`), **Use** on the setup card (`ai.provider_runtime.status`
//! with `refresh`), and an off-device provider's acknowledgement after its confirmation. With
//! AI features off nothing here sends an AI kind; turning them off stops the running answer and
//! drops the conversation, as unmounting the web's session provider does.
//!
//! Web sources: routes/Assistant.tsx, components/ai-02.tsx, components/ai/**,
//! components/ai-elements/**, components/kb/assistant-panel/**.

pub mod chat;
pub mod checks;
pub mod closed;
pub mod composer;
mod context;
pub mod empty;
pub mod evidence;
pub mod model;
pub mod motion;
pub mod page;
pub mod panel;
mod pdf;
mod workspace;
pub(crate) use pdf::previewable;
pub(crate) fn draft_document(
    app: &mut App,
    tx: &mut rune::Tx,
    name: String,
    bytes: std::sync::Arc<Vec<u8>>,
    range: Option<String>,
) {
    if !chat_available(app) || app.prefs.hide_sensitive() || app.switching() {
        return;
    }
    let snapshot = std::sync::Arc::downgrade(&bytes);
    if pdf::attached(app, &snapshot).is_none()
        && !app
            .assistant
            .uploads
            .iter()
            .any(|u| std::sync::Arc::ptr_eq(&u.bytes, &bytes))
        && composer::attach_document(app, name, bytes).is_none()
    {
        return;
    }
    open_panel(app);
    app.detail.maximized = false;
    if let Some(text) = range {
        quote::mark_range(app, snapshot, text);
    }
    app.assistant.draft.focused = true;
    tx.focus("asst-input-panel", true);
}
pub mod picker;
mod quote;
pub mod screen;
pub mod setup;
pub mod stream;
pub mod synthetic;
pub mod thread;
pub mod tray;

use rune::{Cx, El, Key, KeyEvent, TextEdit, Tx};
use serde_json::{Value, json};

use crate::app::{App, Load, Reply};
use crate::theme::Tk;
use model::{ChatFile, Consent, Msg, Provider, RowId, SessionList, SessionRow};

/// `AiPermissionMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionMode {
    Approval,
    Auto,
    FullAccess,
}

impl PermissionMode {
    pub const ALL: [PermissionMode; 3] = [
        PermissionMode::Approval,
        PermissionMode::Auto,
        PermissionMode::FullAccess,
    ];
    pub fn id(self) -> &'static str {
        match self {
            PermissionMode::Approval => "approval",
            PermissionMode::Auto => "auto",
            PermissionMode::FullAccess => "full_access",
        }
    }
}

/// Which overlay of this area is open (one at a time, as Radix menus are).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    /// The Assistant tab's "More actions" (…) menu.
    More,
    /// The same menu with its History submenu open.
    History,
    /// Previously sent attachments available for follow-up questions.
    Files,
    /// The panel's `+` (Open in side panel) menu.
    PanelAdd,
}

/// The panel's own surfaces (`RightPanelSurface` without the review queue, which still opens
/// its page): both are developer-tools surfaces, like their pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Changes,
    Logs,
}

impl Surface {
    pub fn label(self) -> String {
        match self {
            Surface::Changes => crate::i18n::t("assistant:panel.surfaceChanges"),
            Surface::Logs => crate::i18n::t("assistant:panel.surfaceLogs"),
        }
    }
    pub fn icon(self) -> &'static rune::Icon {
        match self {
            Surface::Changes => &crate::icons::GIT_COMPARE_ARROWS,
            Surface::Logs => &crate::icons::SCROLL_TEXT,
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Surface::Changes => "changes",
            Surface::Logs => "logs",
        }
    }
}

/// A tab of the right panel (`RightPanelTab`): the assistant, a surface, or the transaction
/// details `txdetail` keeps (its own tabs live in `app.detail.tabs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Front {
    Files,
    Assistant,
    Surface(Surface),
    Detail,
}

/// What an item is: the `entity_type` the daemon binds it to the open book as and reads for
/// the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Transaction,
    CustodyGap,
}

impl Kind {
    pub fn entity_type(self) -> &'static str {
        match self {
            Kind::Transaction => "transaction",
            Kind::CustodyGap => "custody_gap",
        }
    }
}

/// The item a turn is about (`AssistantFocus` + its book): the one "Ask about this" pinned, or
/// the one open (the transaction in the detail panel, else the custody gap under review). Its
/// typed entity joins the page's context (`tray::build`); the label stays on the local chip and
/// is never sent.
#[derive(Clone, Debug)]
pub struct Focus {
    pub kind: Kind,
    pub id: String,
    /// The label's string key and day, translated when drawn so a language switch after
    /// pinning renames the card too (`Focus::label`). An empty day is a placeholder time,
    /// drawn as "Unconfirmed".
    pub label_key: &'static str,
    pub day: String,
    pub context: Value,
    pub book: chat::Book,
    /// The user asked about it ("Ask about this", the panel's Assistant surface): the daemon
    /// reads its review packet for the model (`read_pinned_entity`). An item that is only open
    /// in the detail panel travels as its typed entity; the model reads it when the question
    /// needs it, so unrelated questions don't pay for the packet.
    pub read: bool,
}

impl Focus {
    /// The item in plain words, by kind and day, in the current language.
    pub fn label(&self) -> String {
        let day = match self.day.as_str() {
            "" => crate::i18n::t("common:state.unconfirmed"),
            d => d.to_owned(),
        };
        crate::i18n::tr(self.label_key, &[("date", &day)])
    }
}

/// This area's UI state (`app.assistant`): the web's `AssistantSessionProvider` state plus the
/// UI store's assistant fields.
pub struct Ui {
    workspace: workspace::State,
    /// A compact chat should not narrow a transaction or report opened beside it.
    panel_width: f32,
    // ---- The conversation (AssistantSessionContextValue) ----
    pub messages: Vec<Msg>,
    pub pending_consents: Vec<Consent>,
    pub error: Option<String>,
    pub streaming: bool,
    /// Questions held while an answer streams (or the book is loading).
    pub queued: Vec<chat::Queued>,
    pub session_id: Option<String>,
    pub conversation_id: String,
    pub incognito: bool,
    pub recipient: Option<chat::Recipient>,
    pub pending_send: Option<chat::PendingSend>,
    pub retry: Option<chat::Turn>,
    /// The composer's files: what the next message adds to the chat.
    pub files: Vec<ChatFile>,
    /// Files a sent message already carried. Every turn names their tokens again (the daemon
    /// resolves attachments per turn); the composer no longer draws them.
    pub chat_files: Vec<ChatFile>,
    /// The queue tray row whose ⋯ menu is open (its queued question's id).
    pub queue_menu: Option<String>,
    pub focus: Option<Focus>,
    /// `assistantModelSelection`: (provider, model). Set it with [`choose`], which records the
    /// row it names.
    pub selection: Option<(String, String)>,
    /// The row the selection was made on (name, kind and endpoint), kept with it in the
    /// preferences: the choice holds only on a row that is still that one
    /// (`picker::carry_selection`). `None` for a choice saved before rows were recorded, or one
    /// naming another provider than the selection.
    pub selection_row: Option<RowId>,
    /// The remembered choice was checked against the open book's rows
    /// (`picker::carry_selection`); false after a launch and every book switch, when it may be
    /// another book's.
    pub selection_settled: bool,
    /// `AssistantThinkingEffort` id (`auto`, `low` … `ultra`).
    pub effort: String,
    pub fast_mode: bool,
    pub permission: PermissionMode,
    /// `useAssistantDraftStore`: the composer text, shared by the page and the panel.
    pub draft: TextEdit,
    /// The page handoff or edited queue entry bound to the draft.
    pub parked: Option<chat::Parked>,
    // ---- The engine (useAiChatStream / AssistantSessionProvider refs) ----
    pub turn: Option<chat::Turn>,
    pub in_flight: chat::InFlight,
    /// The book the conversation belongs to (`conversationBookRef`).
    pub book: Option<chat::Book>,
    /// The next send persists the seeded prefix (an explicit branch or edit).
    pub seed_pending: Option<chat::Seed>,
    /// Tokens a sent message already showed.
    pub shown: std::collections::HashSet<String>,
    /// `assistantChatPermissionModes`: the mode each saved chat last used.
    pub chat_modes: std::collections::HashMap<String, PermissionMode>,
    /// The open item the user removed from the tray, kept out until another opens.
    pub hidden_open: Option<(Kind, String)>,
    /// The Transactions chart selection removed from the tray, kept out until it changes.
    pub hidden_chart: Option<crate::transactions::model::ChartSel>,
    /// Omit page context from the next question (More actions).
    pub page_off: bool,
    /// Bumped by every fresh conversation (`generationRef`) and every submit (`promptRevisionRef`).
    pub generation: u64,
    pub prompt_revision: u64,
    pub turn_generation: u64,
    pub turn_revision: u64,
    /// The reasoning level was picked by the user (else a provider default may replace it).
    pub effort_chosen: bool,
    pub effort_seed_for: Option<(String, Option<chat::Book>)>,
    /// A saved chat being reopened: the book and conversation it was asked from.
    pub resume_book: Option<chat::Book>,
    pub resume_generation: u64,
    /// The conversation generation each saved-chat read in flight was sent with, oldest first:
    /// only the latest click's answer opens a chat (an earlier one has an older generation).
    pub resume_asked: std::collections::VecDeque<u64>,
    pub evidence: evidence::State,
    pub checks: checks::State,
    /// "Set up the assistant" in the panel while no model is chosen (its own copy of
    /// the provider form; nothing is contacted until Test connection or an agent's Use).
    pub setup: crate::settings::aiform::AiForm,
    /// The answer being read aloud (its key) and the system voice process.
    pub speaking: Option<(String, std::process::Child)>,
    // ---- The right panel (useUiStore / useRightPanelStore) ----
    /// `assistantPanelOpen`: the assistant is one of the panel's tabs.
    pub tab_open: bool,
    /// The panel's own surfaces, in the order they were opened (`surfaces`).
    pub surfaces: Vec<Surface>,
    /// The tab in front (`activeTab`); kept while the panel is hidden, so ⌘I and the title-bar
    /// toggle bring the panel back as it was. A tab that is gone falls back to the first one.
    pub front: Front,
    /// Where the front goes back to when the open transaction closes (`returnTo`).
    pub detail_return: Front,
    /// The open transaction revealed a hidden panel (`openedFor`): closing it hides it again.
    pub opened_for: bool,
    /// The transaction the detail panel showed at the last poll (a newly opened one comes to
    /// the front of the panel, as the web's `setActiveTab(detail)` does).
    pub seen_detail: Option<u64>,
    /// The tab chip under the pointer (its icon turns into the close mark).
    pub tab_hover: Option<Front>,
    context: context::Card,
    // ---- Overlays and reads ----
    pub menu: Option<Menu>,
    pub providers: Load<Vec<Provider>>,
    /// Cached-only runtime checks of the coding agents (`ModelSetupCard` status lines), each
    /// stamped with the endpoint it was taken at (`picker::data::stamp`).
    pub runtime: Vec<(String, Value)>,
    /// Cached runtime reads in flight: each one's ticket (a book reset drops them with their
    /// answers), provider and the endpoint it was sent for.
    pub runtime_reads: Vec<(crate::app::Ticket, String, String)>,
    /// The agents' saved checks were read into `runtime` (once per book; a check run before
    /// then fills its own entry and does not stand for the others').
    pub runtime_restored: bool,
    /// The History submenu's list (`limit: 30`).
    pub sessions: Load<SessionList>,
    /// `RecentChats` (`limit: 3`).
    pub recent: Vec<SessionRow>,
    pub resume_error: Option<String>,
    /// Mount reads already sent (providers, recent chats).
    pub mounted: bool,
    pub recent_requested: bool,
    /// A SYNTHETIC scene filled the conversation.
    pub synthetic: bool,
    /// A SYNTHETIC scene plays a turn out on the clock (`synthetic::replay_poll`).
    pub replay: bool,
    /// A file is dragged over the composer (the "Drop to attach" hint).
    pub thread_drop: bool,
    /// The recalled prompt's index among this conversation's user prompts (ArrowUp/Down).
    pub recall: Option<usize>,
    pub next_file: u64,
    /// Files being handed to the daemon, first one in flight.
    pub uploads: Vec<composer::Upload>,
    pub upload_busy: bool,
    /// The upload each chunk in flight was sent for (its key), oldest first. Clearing the chat
    /// empties `uploads` but not this, so an abandoned file's answer is recognized and dropped
    /// instead of landing on the next file.
    pub upload_sent: std::collections::VecDeque<String>,
    pub thread: thread::State,
    pub picker: picker::State,
    /// The loader and figure placeholder while the assistant works.
    pub motion: motion::State,
    // ---- Below the page (AssistantLayout) ----
    /// The closed bar's compact composer is unfolded (focus or the pointer in it).
    pub bar_unfolded: bool,
    pub bar_hover: bool,
    /// Approvals already announced, and the newest approval / failure already acted on.
    pub announced: std::collections::HashSet<String>,
    pub seen_approval: Option<String>,
    pub seen_error: Option<String>,
}

impl Default for Ui {
    fn default() -> Self {
        Ui {
            panel_width: crate::txdetail::MIN_WIDTH,
            messages: vec![],
            pending_consents: vec![],
            error: None,
            streaming: false,
            queued: vec![],
            session_id: None,
            conversation_id: crate::settings::model::uuid_v4(),
            incognito: false,
            recipient: None,
            pending_send: None,
            retry: None,
            workspace: Default::default(),
            files: vec![],
            chat_files: vec![],
            queue_menu: None,
            focus: None,
            selection: None,
            selection_row: None,
            selection_settled: false,
            effort: "auto".into(),
            fast_mode: false,
            // DEFAULT_ASSISTANT_PERMISSION_MODE.
            permission: PermissionMode::Auto,
            draft: TextEdit::new(""),
            parked: None,
            turn: None,
            in_flight: Default::default(),
            book: None,
            seed_pending: None,
            shown: Default::default(),
            chat_modes: Default::default(),
            hidden_open: None,
            hidden_chart: None,
            page_off: false,
            generation: 0,
            prompt_revision: 0,
            turn_generation: 0,
            turn_revision: 0,
            effort_chosen: false,
            effort_seed_for: None,
            resume_book: None,
            resume_generation: 0,
            resume_asked: Default::default(),
            evidence: Default::default(),
            checks: Default::default(),
            setup: Default::default(),
            speaking: None,
            tab_open: false,
            surfaces: vec![],
            front: Front::Assistant,
            detail_return: Front::Assistant,
            opened_for: false,
            seen_detail: None,
            tab_hover: None,
            context: Default::default(),
            menu: None,
            providers: Load::Idle,
            runtime: vec![],
            runtime_reads: Default::default(),
            runtime_restored: false,
            sessions: Load::Idle,
            recent: vec![],
            resume_error: None,
            mounted: false,
            recent_requested: false,
            synthetic: false,
            replay: false,
            thread_drop: false,
            recall: None,
            next_file: 0,
            uploads: vec![],
            upload_busy: false,
            upload_sent: Default::default(),
            thread: Default::default(),
            picker: Default::default(),
            motion: Default::default(),
            bar_unfolded: false,
            bar_hover: false,
            announced: Default::default(),
            seen_approval: None,
            seen_error: None,
        }
    }
}

impl Ui {
    /// `ai.providers.list` failed: sends are not held for a seed that will not come.
    pub fn providers_failed(&self) -> bool {
        matches!(self.providers, Load::Failed(_))
    }
}

/// A navigation target that expands the panel over the current route.
pub fn owns(path: &str) -> bool {
    path == "/assistant"
}

pub fn expanded(app: &App) -> bool {
    assistant_in_view(app) && (app.detail.maximized || pdf::active(app))
}

/// Leave both forms of expansion on navigation. Report tabs only hold
/// previews. Drafts and staged copies belong to the conversation.
pub fn collapse(app: &mut App) {
    app.assistant.thread.pdf = Default::default();
    app.detail.maximized = false;
}

pub fn expand(app: &mut App) {
    if !chat_available(app) {
        return;
    }
    open_panel(app);
    app.detail.add_open = false;
    app.detail.maximized = true;
    app.assistant.draft.focused = true;
}

/// The side panel also hosts transaction details and local shortcuts.
pub fn hosts_panel(app: &App) -> bool {
    !app.locked
}

pub(crate) fn chat_available(app: &App) -> bool {
    hosts_panel(app) && app.prefs.ai_features
}

/// `assistantColumnClaimed`: the expanded Transactions table holds the whole column
/// (useAssistantColumnClaim), so the panel and the closed bar step aside until the user asks
/// for the assistant, a turn fails or a tool waits for approval.
pub fn column_claimed(app: &App) -> bool {
    app.route.path() == "/transactions" && app.txs.expanded
}

/// The page holding the column gives it back (`release` on a reveal request).
fn release_column(app: &mut App) {
    if column_claimed(app) {
        app.txs.expanded = false;
    }
}

/// An expanded Transactions table only admits the detail it opens.
pub fn tabs(app: &App) -> Vec<Front> {
    let mut v = Vec::new();
    let claimed = column_claimed(app);
    if app.prefs.ai_features && app.assistant.tab_open && !claimed {
        v.push(Front::Assistant);
        v.push(Front::Files);
    }
    if app.prefs.developer_tools && !claimed {
        v.extend(app.assistant.surfaces.iter().map(|s| Front::Surface(*s)));
    }
    if app.detail.open.is_some() {
        v.push(Front::Detail);
    }
    v
}

/// The tab in front: the remembered one while it exists, else the first tab.
pub fn front(app: &App) -> Option<Front> {
    pick_front(&tabs(app), app.assistant.front)
}

/// Whether the right panel is on screen.
pub fn panel_shown(app: &App) -> bool {
    app.prefs.right_panel_open
        && hosts_panel(app)
        && (!column_claimed(app) || !tabs(app).is_empty())
}

/// The assistant's conversation is on screen in the panel.
pub fn assistant_in_view(app: &App) -> bool {
    panel_shown(app) && front(app) == Some(Front::Assistant)
}

/// The open transaction's details are on screen (they take keys only then).
pub fn detail_in_view(app: &App) -> bool {
    if !hosts_panel(app) {
        return app.detail.open.is_some();
    }
    panel_shown(app) && front(app) == Some(Front::Detail)
}

/// A surface is one of the panel's tabs (shown or not: tabs keep their state behind others).
pub fn surface_open(app: &App, s: Surface) -> bool {
    hosts_panel(app) && app.prefs.developer_tools && app.assistant.surfaces.contains(&s)
}

/// Brings a tab to the front.
pub fn set_front(app: &mut App, f: Front) {
    app.detail.tab_menu = None;
    if f != Front::Detail {
        app.assistant.opened_for = false;
    }
    app.assistant.front = f;
    if f == Front::Files {
        workspace::refresh(app);
    }
}

/// `openSurface`: adds the surface (once) and brings it to the front of a shown panel.
pub fn open_surface(app: &mut App, s: Surface) {
    if !app.prefs.developer_tools {
        return;
    }
    if !app.assistant.surfaces.contains(&s) {
        app.assistant.surfaces.push(s);
    }
    set_front(app, Front::Surface(s));
    app.prefs.right_panel_open = true;
    app.assistant.menu = None;
    app.detail.add_open = false;
}

/// `closeSurface`: its neighbour comes forward, or the assistant (and from there the first tab).
pub fn close_surface(app: &mut App, s: Surface) {
    let Some(i) = app.assistant.surfaces.iter().position(|x| *x == s) else {
        return;
    };
    app.assistant.surfaces.remove(i);
    if app.assistant.front == Front::Surface(s) {
        let n = app.assistant.surfaces.len();
        app.assistant.front = if n == 0 {
            Front::Assistant
        } else {
            Front::Surface(app.assistant.surfaces[i.min(n - 1)])
        };
    }
}

/// Hides the panel, keeping its tabs (`setRightPanelOpen(false)` also restores a maximized panel).
pub fn hide_panel(app: &mut App) {
    app.assistant.thread.pdf = Default::default();
    app.prefs.right_panel_open = false;
    app.detail.maximized = false;
    app.detail.tab_menu = None;
    app.assistant.menu = None;
    app.detail.add_open = false;
}

/// The shortcut and title bar toggle the entire panel, preserving its tabs.
pub fn toggle_side_panel(app: &mut App, tx: &mut Tx) {
    if !hosts_panel(app) {
        return;
    }
    // Reflow the dock and page together. Sheets keep their entrance animation.
    if app.shell.window_w >= crate::txdetail::SHEET_BELOW {
        tx.instant();
    }
    // While a page holds the column the panel is out of view, so the toggle shows it (the
    // page gives the column back) rather than closing something unseen.
    if app.prefs.ai_features && column_claimed(app) {
        open_panel(app);
        app.assistant.draft.focused = true;
        return;
    }
    if panel_shown(app) {
        hide_panel(app);
    } else if app.prefs.ai_features && tabs(app).is_empty() {
        open_panel(app);
        app.assistant.draft.focused = true;
    } else {
        release_column(app);
        app.assistant.menu = None;
        app.prefs.right_panel_open = true;
        if front(app) == Some(Front::Assistant) {
            app.assistant.draft.focused = true;
        }
    }
}

/// The tab in front among `tabs`: the remembered one while it exists, else the first.
pub fn pick_front(tabs: &[Front], remembered: Front) -> Option<Front> {
    if tabs.contains(&remembered) {
        Some(remembered)
    } else {
        tabs.first().copied()
    }
}

/// Every frame: start the reads the current route needs (local reads only), advance timers.
/// True when anything changed.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    // Welcome has no assistant, even if the last book left the panel or composer open.
    // A read against the default book could trigger an unlock challenge, retiring
    // the session that is preparing a demo. Mount only once the chosen book is ready.
    if crate::onboarding::shows(app) || app.switching() {
        return false;
    }
    workspace::guard(app);
    if app.assistant.workspace.book.is_none()
        && app.daemon_ready.is_some()
        && panel_shown(app)
        && front(app) == Some(Front::Files)
    {
        workspace::refresh(app);
    }
    let mut changed = pdf::poll(app, tx);
    changed |= context::poll(app, tx);
    let visible = assistant_in_view(app);
    // The closed bar's composer sends too, so it reads the providers as the panel does.
    if (panel_shown(app) || closed::bar_mode(app).is_some())
        && app.prefs.ai_features
        && app.daemon.is_some()
        && !app.assistant.mounted
    {
        app.assistant.mounted = true;
        load_providers(app);
        changed = true;
    }
    if visible
        && app.assistant.messages.is_empty()
        && !app.assistant.recent_requested
        && app.daemon.is_some()
    {
        app.assistant.recent_requested = true;
        app.send(
            "ui.chat.sessions.list",
            json!({"limit": 3}),
            "assistant.recent",
        );
        changed = true;
    }
    if !visible || !app.assistant.messages.is_empty() {
        app.assistant.recent_requested = false;
    }
    // A transaction opened since the last frame comes to the panel's front and shows a hidden
    // panel (`showDetail`); closing the last one returns to the tab it came from, and hides the
    // panel again when the transaction was what showed it.
    // Resolving a record in the background must not bring its tab to the front.
    let detail = app.detail.open.as_ref().map(|o| o.serial);
    if detail != app.assistant.seen_detail {
        let was_open = app.assistant.seen_detail.is_some();
        match &detail {
            Some(_) => {
                if !was_open {
                    let back = front(app)
                        .filter(|f| *f != Front::Detail)
                        .unwrap_or(app.assistant.front);
                    app.assistant.detail_return = if back == Front::Detail {
                        Front::Assistant
                    } else {
                        back
                    };
                    app.assistant.opened_for = hosts_panel(app) && !panel_shown(app);
                }
                if hosts_panel(app) {
                    app.prefs.right_panel_open = true;
                }
                app.assistant.front = Front::Detail;
            }
            None => {
                if app.assistant.front == Front::Detail {
                    app.assistant.front = app.assistant.detail_return;
                    if app.assistant.opened_for {
                        hide_panel(app);
                    }
                }
                app.assistant.opened_for = false;
            }
        }
        app.assistant.seen_detail = detail;
        changed = true;
    }
    // Turning developer tools off takes their surfaces with it, as it locks their pages.
    if !app.prefs.developer_tools && !app.assistant.surfaces.is_empty() {
        let open: Vec<Surface> = app.assistant.surfaces.clone();
        for s in open {
            close_surface(app, s);
        }
        changed = true;
    }
    changed |= picker::poll(app, tx);
    changed |= closed::poll(app, tx);
    changed |= thread::action::poll(app);
    changed |= chat::poll(app);
    if app
        .assistant
        .pending_send
        .as_ref()
        .is_some_and(|p| !assistant_in_view(app) || !p.current(app))
    {
        app.assistant.pending_send = None;
        changed = true;
    }
    changed |= synthetic::replay_poll(app);
    changed |= thread::work::poll(app, tx);
    changed |= evidence::poll(app, tx);
    changed |= motion::poll(app, tx);
    if std::mem::take(&mut app.assistant.thread.anchor_new_turn) {
        app.assistant.thread.far = false;
        app.assistant.thread.free = false;
        // The fresh question anchors near the top while its answer streams in below it.
        app.assistant.thread.anchor = app
            .assistant
            .messages
            .iter()
            .rev()
            .find(|m| m.role == model::Role::User)
            .map(|m| m.id.clone());
        app.assistant.thread.anchor_top = f32::NAN;
        app.assistant.thread.content_bottom = f32::NAN;
        tx.scroll_to_bottom("asst-thread-panel");
        changed = true;
    }
    // A settled turn that outgrew the view needs no anchor: the thread just follows its end.
    if app.assistant.thread.anchor.is_some() && !app.assistant.streaming {
        let th = &app.assistant.thread;
        if !th.anchor_top.is_nan()
            && thread::anchor_room(th.view_h, th.anchor_top, th.content_bottom).is_none()
        {
            app.assistant.thread.anchor = None;
            changed = true;
        }
    }
    // The system voice finished reading.
    if let Some((_, child)) = app.assistant.speaking.as_mut()
        && !matches!(child.try_wait(), Ok(None))
    {
        app.assistant.speaking = None;
        changed = true;
    }
    if app.assistant.speaking.is_some() {
        tx.wake_after(std::time::Duration::from_millis(500));
    }
    changed
}

/// The first installed `say` voice for the app's language (`say -v ?` lists "Name  xx_YY  # …"),
/// cached for the session; None leaves the system default voice.
fn voice_for(lang: crate::i18n::Lang) -> Option<String> {
    use std::sync::OnceLock;
    static VOICES: OnceLock<Vec<(String, String)>> = OnceLock::new();
    let voices = VOICES.get_or_init(|| {
        let out = std::process::Command::new("/usr/bin/say")
            .args(["-v", "?"])
            .output()
            .ok();
        let text = out
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        text.lines()
            .filter_map(|l| {
                let head = l.split('#').next()?.trim_end();
                let (name, locale) = head.rsplit_once(char::is_whitespace)?;
                Some((name.trim().to_owned(), locale.trim().to_owned()))
            })
            .collect()
    });
    // Plain reading voices only: the list also holds novelty voices (Bad News, Bells, Zarvox),
    // so only these names are picked; none installed leaves the system default voice.
    let (locale, preferred): (&str, &[&str]) = if lang.is_german() {
        ("de_", &["Anna", "Sandy", "Shelley", "Flo", "Reed", "Eddy"])
    } else {
        (
            "en_",
            &[
                "Samantha", "Daniel", "Karen", "Moira", "Sandy", "Shelley", "Flo", "Reed", "Eddy",
            ],
        )
    };
    preferred.iter().find_map(|want| {
        voices
            .iter()
            .find(|(name, loc)| {
                loc.starts_with(locale) && (name == want || name.starts_with(&format!("{want} (")))
            })
            .map(|(name, _)| name.clone())
    })
}

/// Read aloud / Stop reading one answer with the system voice (local `say`, macOS only).
pub fn toggle_speech(app: &mut App, key: &str, content: &str) {
    let same = app
        .assistant
        .speaking
        .as_ref()
        .is_some_and(|(k, _)| k == key);
    if let Some((_, mut child)) = app.assistant.speaking.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
    if same || content.trim().is_empty() {
        return;
    }
    // Headless tooling (scenes, scripts, the click-through harness) never speaks out loud.
    if crate::persist::file::tooling_run() {
        return;
    }
    use std::io::Write;
    let mut cmd = std::process::Command::new("/usr/bin/say");
    // Read in the app's language: the first installed system voice for it, else the default.
    if let Some(voice) = voice_for(crate::i18n::lang()) {
        cmd.arg("-v").arg(voice);
    }
    let spawned = cmd
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Ok(mut child) = spawned {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(content.as_bytes());
        }
        app.assistant.speaking = Some((key.to_owned(), child));
    }
}

/// A stream's progress record (`app.rs` hands every non-terminal record to the areas).
pub fn on_progress(app: &mut App, tag: &str, envelope: &Value) {
    chat::on_progress(app, tag, envelope);
}

/// `ai.providers.list` (every assistant surface reads it on mount).
/// Makes `model` of the row `row` the chat's model, remembering which row it is: the choice
/// holds only while the open book's row of that name is still this one (same kind and
/// endpoint), and is persisted with it.
pub fn choose(app: &mut App, row: RowId, model: String) {
    let selection = (row.name.clone(), model);
    if app.assistant.selection.as_ref() != Some(&selection)
        || app.assistant.selection_row.as_ref() != Some(&row)
    {
        chat::hold_queue(app);
        app.assistant.fast_mode = false;
    }
    app.assistant.selection = Some(selection);
    app.assistant.selection_row = Some(row);
}

/// A choice made in the open book before its rows are read (the scenes): it binds to that
/// book's enabled row of the name when the rows arrive (`picker::carry_selection`), and is
/// dropped when there is none. Unlike a saved choice it is not judged as another book's.
pub fn choose_here(app: &mut App, name: &str, model: &str) {
    chat::hold_queue(app);
    app.assistant.selection = Some((name.to_owned(), model.to_owned()));
    app.assistant.selection_row = None;
    app.assistant.selection_settled = true;
}

pub fn load_providers(app: &mut App) {
    if !matches!(app.assistant.providers, Load::Ready(_)) {
        app.assistant.providers = Load::Loading;
    }
    app.send("ai.providers.list", Value::Null, "assistant.providers");
}

/// Every daemon reply; act only on this area's own request tags (`"assistant.…"`).
pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    if !tag.starts_with("assistant.") {
        return;
    }
    match tag {
        "assistant.providers" => match &r.error {
            // A refetch that fails keeps the rows this book already listed; a book whose rows
            // never arrived has none, and the chat waits (`chat::ready`).
            Some(_) if matches!(app.assistant.providers, Load::Ready(_)) => {}
            Some(e) => app.assistant.providers = Load::Failed(e.clone()),
            None => {
                let list = Provider::parse_list(&r.data);
                // `ModelSetupCard` / `useAiProviderChecks`: the coding agents' last check, read
                // `cached_only` (a display read; never starts a probe).
                let agents: Vec<(String, String)> = list
                    .iter()
                    .filter(|p| p.is_cli())
                    .map(|p| (p.name.clone(), p.base_url.clone()))
                    .collect();
                app.assistant.providers = Load::Ready(list);
                // Read once per mount; a refetch after a check keeps the check's own result, and
                // an agent checked before this read keeps its newer one.
                let first = !app.assistant.runtime_restored && app.prefs.ai_features;
                app.assistant.runtime_restored |= first;
                let unread: Vec<(String, String)> = agents
                    .into_iter()
                    .filter(|(n, u)| {
                        first
                            && !app
                                .assistant
                                .runtime
                                .iter()
                                .any(|(r, v)| r == n && picker::data::stamped_for(v, u))
                    })
                    .collect();
                for (name, url) in unread {
                    let ticket = app.send_ticket(
                        "ai.provider_runtime.status",
                        json!({"provider": name, "base_url": url, "cached_only": true}),
                        "assistant.runtime",
                    );
                    app.assistant.runtime_reads.push((ticket, name, url));
                }
            }
        },
        "assistant.runtime" => {
            // Kept for the provider and endpoint this read was sent for.
            let reads = &app.assistant.runtime_reads;
            let Some(i) = reads.iter().position(|(t, _, _)| t.answers(app)) else {
                return;
            };
            let (_, name, url) = app.assistant.runtime_reads.remove(i);
            if r.error.is_none() {
                app.assistant.runtime.retain(|(n, _)| *n != name);
                let kept = picker::data::stamp(&r.data, &url);
                app.assistant.runtime.push((name, kept));
            }
        }
        "assistant.recent" if r.error.is_none() => {
            app.assistant.recent = SessionList::parse(&r.data).sessions;
        }
        "assistant.sessions" => {
            app.assistant.sessions = match &r.error {
                Some(e) => Load::Failed(e.clone()),
                None => Load::Ready(SessionList::parse(&r.data)),
            };
        }
        "assistant.session_get" => match &r.error {
            // An earlier click's answer (another chat was asked for since).
            _ if app.assistant.resume_asked.pop_front()
                != Some(app.assistant.resume_generation)
                || app.assistant.resume_generation != app.assistant.generation => {}
            Some(e) => {
                app.assistant.resume_error = Some(e.clone());
                // The submenu opens again to show why.
                app.assistant.menu = Some(Menu::History);
            }
            None => chat::resumed(
                app,
                model::stored_messages(&r.data),
                r.data["id"].as_str().map(str::to_owned),
            ),
        },
        "assistant.workspace" => workspace::reply(app, r),
        "assistant.upload" => composer::on_upload_reply(app, r),
        "assistant.session_delete" => {
            // The list refetches, as the mutation invalidates the query.
            if app.assistant.menu == Some(Menu::History) {
                app.send(
                    "ui.chat.sessions.list",
                    json!({"limit": 30}),
                    "assistant.sessions",
                );
            }
            app.send(
                "ui.chat.sessions.list",
                json!({"limit": 3}),
                "assistant.recent",
            );
        }
        _ => {}
    }
    picker::on_reply(app, tag, r);
    thread::on_reply(app, tag, r);
    chat::on_reply(app, tag, r);
    checks::on_reply(app, tag, r);
    evidence::on_reply(app, tag, r);
}

/// Opens the History submenu: its list reads only while it is open (`enabled: open`).
pub fn open_history(app: &mut App) {
    app.assistant.menu = Some(Menu::History);
    app.assistant.resume_error = None;
    if !matches!(app.assistant.sessions, Load::Ready(_)) {
        app.assistant.sessions = Load::Loading;
    }
    app.send(
        "ui.chat.sessions.list",
        json!({"limit": 30}),
        "assistant.sessions",
    );
}

/// `resumeSession(id)`: a local read of the saved chat, bound to the open book.
pub fn resume(app: &mut App, id: &str) {
    if app.assistant.streaming {
        return;
    }
    // The saved chat belongs to the book open at the click.
    let Some(book) = chat::book_now(app) else {
        chat::refuse_book_loading(app, None);
        return;
    };
    app.assistant.menu = None;
    app.assistant.resume_error = None;
    app.assistant.generation += 1;
    evidence::clear(app);
    app.assistant.resume_generation = app.assistant.generation;
    let args = json!({"session_id": id, "expected_scope": chat::scope_json(&book)});
    app.assistant.resume_book = Some(book);
    app.assistant
        .resume_asked
        .push_back(app.assistant.generation);
    app.send("ui.chat.sessions.get", args, "assistant.session_get");
}

/// `ui.chat.sessions.delete`, then `forgetSession(id)`.
pub fn delete_session(app: &mut App, id: &str) {
    app.send(
        "ui.chat.sessions.delete",
        json!({"session_id": id}),
        "assistant.session_delete",
    );
    if let Load::Ready(l) = &mut app.assistant.sessions {
        l.sessions.retain(|s| s.id != id);
    }
    app.assistant.recent.retain(|s| s.id != id);
    // `forgetSession(id)`.
    if app.assistant.session_id.as_deref() == Some(id) {
        app.assistant.session_id = None;
    }
    app.assistant.chat_modes.remove(id);
}

/// `forgetSession()` after Settings → Chat history → Delete all: the open chat is no longer a
/// saved one, and no saved chat keeps a remembered permission mode.
pub fn forget_all_sessions(app: &mut App) {
    app.assistant.session_id = None;
    app.assistant.chat_modes.clear();
    app.assistant.recent.clear();
    if let Load::Ready(l) = &mut app.assistant.sessions {
        l.sessions.clear();
    }
}

/// `reset()` (Clear chat): an empty, unbound conversation; a running answer is cancelled.
pub fn reset(app: &mut App) {
    chat::clear_chat(app);
}

/// `openAssistantPanel`: the assistant tab, in front, in a shown panel.
pub fn open_panel(app: &mut App) {
    if !chat_available(app) {
        return;
    }
    release_column(app);
    app.assistant.tab_open = true;
    set_front(app, Front::Assistant);
    app.prefs.right_panel_open = true;
    app.assistant.menu = None;
}

/// "Ask about this" (`useAskAssistantAbout`): pin the transaction as typed context, prefill the
/// question (which never contains its identity) and open the panel. A draft, not a send: the
/// user reviews the question and the model before anything leaves the device.
pub fn ask_about(app: &mut App, tx_id: &str, date: Option<&str>, quarantine: bool) {
    if !pin_transaction(app, tx_id, date, quarantine) {
        return;
    }
    let prompt_key = if quarantine {
        "assistant:panel.askAboutQuarantinePrompt"
    } else {
        "assistant:panel.askAboutTransactionPrompt"
    };
    chat::replace_draft(app, &crate::i18n::t(prompt_key), true);
    open_panel(app);
}

/// Pin a transaction as the typed context of the following turns (the composer's "About"
/// chip); the daemon reads its review packet for the model while the pin is live. Its identity
/// travels only as the typed entity, never in prompt text. False when the id is not a safe
/// entity id or the open book's ids are not known yet (a notice says so).
pub fn pin_transaction(app: &mut App, tx_id: &str, date: Option<&str>, quarantine: bool) -> bool {
    if screen::item_context(tx_id, quarantine).is_none() {
        return false;
    }
    pin(app, |book| transaction_focus(tx_id, date, quarantine, book))
}

/// Pin an item `make` builds for the open book, as `pin_transaction` does.
fn pin(app: &mut App, make: impl FnOnce(chat::Book) -> Option<Focus>) -> bool {
    // `captureBook()`: not taken before the open book's ids are known.
    let Some(book) = chat::book_now(app) else {
        chat::refuse_book_loading(app, None);
        return false;
    };
    let Some(focus) = make(book) else {
        return false;
    };
    app.assistant.focus = Some(focus);
    true
}

/// "Ask about this" on a custody gap under review: pin it, prefill the question and open the
/// panel, as `ask_about` does for a transaction.
pub fn ask_about_gap(app: &mut App, gap_id: &str, started: Option<&str>) {
    if screen::gap_context(gap_id).is_none() || !pin(app, |book| gap_focus(gap_id, started, book)) {
        return;
    }
    let prompt = crate::i18n::t("assistant:panel.askAboutGapPrompt");
    chat::replace_draft(app, &prompt, true);
    open_panel(app);
}

/// The chip's day: the first ten characters of a date, empty for a placeholder time (worded
/// when drawn, `Focus::label`), or a dash.
fn day(date: Option<&str>) -> String {
    match date {
        Some(d) if crate::format::is_unknown_time(d) => String::new(),
        Some(d) if !d.is_empty() => d.chars().take(10).collect(),
        _ => "—".into(),
    }
}

/// A transaction as the item of a turn: its typed context, its date label (the chip's words,
/// never its id) and the book it belongs to. None for an unsafe id.
pub fn transaction_focus(
    tx_id: &str,
    date: Option<&str>,
    quarantine: bool,
    book: chat::Book,
) -> Option<Focus> {
    let context = screen::item_context(tx_id, quarantine)?;
    let label_key = if quarantine {
        "assistant:panel.focusQuarantine"
    } else {
        "assistant:panel.focusTransaction"
    };
    Some(Focus {
        kind: Kind::Transaction,
        id: context["entity_id"].as_str()?.to_owned(),
        label_key,
        day: day(date),
        context,
        book,
        read: true,
    })
}

/// A custody gap as the item of a turn, labelled by the day it started (never its id or its
/// wallets). None for an unsafe id.
pub fn gap_focus(gap_id: &str, started: Option<&str>, book: chat::Book) -> Option<Focus> {
    let context = screen::gap_context(gap_id)?;
    Some(Focus {
        kind: Kind::CustodyGap,
        id: context["entity_id"].as_str()?.to_owned(),
        label_key: "assistant:panel.focusGap",
        day: day(started),
        context,
        book,
        read: true,
    })
}

/// The transaction panel's "Assistant" surface: the transaction on screen becomes the pinned
/// context (the user's draft stays as it is), then the panel opens as its own launcher opens it
/// (panel::open_surface). With no record loaded it only opens the panel.
pub fn open_about_detail(app: &mut App) {
    if !chat_available(app) {
        return;
    }
    let record = app.detail.open.as_ref().and_then(|o| o.record.clone());
    if let Some(r) = record {
        use crate::txdetail::draft::{opt_s, s};
        // As the record's own "Ask about this" button pins it (`header::record_actions`).
        let (id, date, held) = (
            s(&r, "id").to_owned(),
            opt_s(&r, "date"),
            opt_s(&r, "quarantineReason").is_some(),
        );
        if !id.is_empty() {
            pin_transaction(app, &id, date.as_deref(), held);
        }
    }
    panel::open_surface(app, 0);
}

/// A page's own request to the assistant (`handOffToAssistant`: the quarantine fix, and any
/// page that hands over a prompt). It captures the page and the open book at the user's action,
/// opens the panel, and sends at once when a model is chosen (queued while an answer streams);
/// without a model it waits in the composer, without the pin, until it is sent or replaced.
pub fn hand_off(app: &mut App, prompt: &str) {
    let captured = capture(app);
    hand_off_captured(app, prompt, captured);
}

/// The page and book at the user's action, for a handoff whose prompt arrives later (a daemon
/// projection): the prompt goes out under what was on screen when the user asked, never under
/// a page opened meanwhile. None while no book is open.
pub fn capture(app: &App) -> Option<chat::Parked> {
    Some(chat::Parked::page(
        screen::current(app),
        chat::book_now(app)?,
    ))
}

/// `hand_off` with the page and book captured at the user's action.
pub fn hand_off_captured(app: &mut App, prompt: &str, captured: Option<chat::Parked>) {
    let Some(parked) = captured else {
        chat::refuse_book_loading(app, None);
        return;
    };
    open_panel(app);
    if prompt.trim().is_empty() {
        return;
    }
    chat::send_prompt(app, prompt, Some(parked));
}

/// The quarantine fix's prompt (`review.seedPrompt`), naming the causes that need the user.
pub fn fix_quarantine(app: &mut App, attention_count: usize) {
    let prompt = crate::i18n::tr(
        "assistant:review.seedPrompt",
        &[("count", &attention_count.to_string())],
    );
    hand_off(app, &prompt);
}

/// Key presses before the shell sees them; true when handled.
pub fn on_key(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if matches!(ev.key, Key::Escape) && app.assistant.pending_send.take().is_some() {
        return true;
    }
    if matches!(ev.key, Key::Escape) && checks::on_escape(app) {
        return true;
    }
    if picker::on_key(app, ev, tx) || thread::on_key(app, ev, tx) {
        return true;
    }
    if matches!(ev.key, Key::Escape) && app.assistant.queue_menu.take().is_some() {
        return true;
    }
    if app.assistant.menu.is_some() && matches!(ev.key, Key::Escape) {
        app.assistant.menu = None;
        return true;
    }
    if matches!(ev.key, Key::Escape) && app.assistant.context.open {
        context::dismiss(app);
        return true;
    }
    if matches!(ev.key, Key::Escape) && assistant_in_view(app) && pdf::active(app) {
        if app.assistant.thread.pdf.menu.take().is_none() {
            pdf::close_current(app);
        }
        return true;
    }
    // ⌘I / Ctrl+I shows and hides the whole side panel in its last state.
    if ev.is_command('i') && !ev.mods.shift && !ev.mods.alt && hosts_panel(app) {
        toggle_side_panel(app, tx);
        return true;
    }
    false
}

/// Headless runs: load what the current route needs before the first frame (block on the
/// daemon, as `transactions::prime` does). Called by the `route` scene after navigating.
pub fn prime(app: &mut App) {
    let mut tx = Tx::default();
    poll(app, &mut tx);
    settle(app);
}

/// Pumps the daemon until this area's reads answered (headless scenes only).
pub fn settle(app: &mut App) {
    for _ in 0..1000 {
        app.pump();
        if !app
            .pending
            .values()
            .any(|(tag, _, _)| tag.starts_with("assistant."))
        {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn scene_page(a: &mut App) {
    a.navigate("/assistant");
    prime(a);
}

fn scene_model(a: &mut App) {
    choose_here(a, "ollama", "qwen3.6:35b");
}

fn scene_surface(a: &mut App, s: Surface) {
    a.prefs.developer_tools = true;
    scene_panel(a);
    open_surface(a, s);
    crate::reports::diag::prime_surfaces(a);
}

fn scene_bar(a: &mut App, mode: &'static str, position: &'static str, working: bool) {
    a.settings.prefs.closed_bar = mode;
    a.settings.prefs.dock_position = position;
    a.prefs.right_panel_open = false;
    scene_model(a);
    a.navigate("/overview");
    prime(a);
    if working {
        synthetic::load_streaming(a);
        let mut tx = Tx::default();
        poll(a, &mut tx);
        hide_panel(a);
    }
}

/// The finished turn's timeline opened, with one read opened to its card.
fn worked_open(a: &mut App) {
    for k in ["asst-work-wa1", "asst-step-call-wa1-wc1-open"] {
        a.assistant.thread.toggles.insert(k.into(), true);
    }
    synthetic::load_worked(a);
}

fn expired_consent(a: &mut App) {
    synthetic::load_consent(a);
    a.assistant.pending_consents.clear();
    stream::apply_record(
        &mut a.assistant.messages[1],
        &json!({"kind":"ai.chat.tool_result","data":{"call_id":"cc2","ok":false,"reason":"consent_timeout"}}),
        false,
    );
}

/// SYNTHETIC: every name the assistant shows made too long for its box: staged and sent files,
/// the model id, and an item pinned with a long label. `panel`: in the side panel over the
/// Transactions page at docked width instead of expanded.
fn scene_overflow(a: &mut App, panel: bool) {
    choose_here(a, "ollama", synthetic::LONG_MODEL);
    a.navigate("/transactions");
    crate::transactions::prime(a, false);
    let first = a
        .snapshot()
        .and_then(|s| s.txs.first())
        .map(|t| (t.id.clone(), t.date.clone()));
    if let Some((id, date)) = first {
        pin_transaction(a, &id, Some(&date), false);
    }
    if let Some(f) = a.assistant.focus.as_mut() {
        // The label is drawn from its day (`Focus::label`): lengthen that.
        f.day = format!(
            "{} · Kraken withdrawal to cold storage multisig vault (2-of-3)",
            f.day
        );
    }
    if panel {
        scene_panel(a);
    } else {
        scene_page(a);
    }
    synthetic::load_long(a);
    a.assistant.files = synthetic::long_files();
}

fn scene_panel(a: &mut App) {
    a.prefs.right_panel_open = true;
    a.assistant.tab_open = true;
    prime(a);
}

fn scene_tool_consent(a: &mut App, prompt: &str, name: &str) {
    scene_model(a);
    scene_panel(a);
    a.assistant.permission = PermissionMode::Approval;
    synthetic::load_consent(a);
    a.assistant.messages[0].content = prompt.into();
    let response = &mut a.assistant.messages[1];
    response.thinking_segments[0].content = "Checking the local book.".into();
    let call = &mut response.tool_calls[0];
    call.name = name.into();
    call.result = Some(json!({"kind":name,"data":{}}));
}

fn scene_share(a: &mut App, prompt: &str, source: &str, output: Value) {
    scene_tool_consent(a, prompt, source);
    let card = &mut a.assistant.pending_consents[0];
    card.name = "ai.share_result".into();
    card.egresses = true;
    card.reversible = false;
    card.can_allow_session = false;
    card.arguments_preview = json!({"provider":"Example","model":"Local model","source":source,"output":output.to_string()});
    let call = &mut a.assistant.messages[1].tool_calls[1];
    call.name = card.name.clone();
    call.arguments = card.arguments_preview.clone();
}

fn scene_searches(a: &mut App, searches: Value) {
    let card = &mut a.assistant.pending_consents[0];
    card.arguments_preview["searches"] = searches;
    a.assistant.messages[1].tool_calls[1].arguments = card.arguments_preview.clone();
}

/// The expanded Assistant with one way of the setup opened, and a preset chosen.
fn setup_way(a: &mut App, route: &'static str, preset: Option<&str>) {
    use crate::settings::aiform::{self as af, Slot};
    scene_page(a);
    match preset {
        Some(p) => af::scene_pick(a, Slot::Assistant, route, p),
        None => af::choose_route(a, Slot::Assistant, route),
    }
}

/// SYNTHETIC: the answer of a Test connection for the values shown.
fn setup_tested(a: &mut App) {
    use crate::settings::aiform::{self as af, Slot, TestRun};
    let f = af::form_mut(a, Slot::Assistant);
    f.test = TestRun {
        state: "ok",
        target: af::test_fingerprint(f),
        listing: af::listing_fingerprint(f),
        data: json!({
            "model_count": 3,
            "models": [{"id": "qwen3.6:35b"}, {"id": "gpt-oss:20b"}, {"id": "llama3.3:70b"}],
            "probe": {"status": "ok", "model": "qwen3.6:35b", "api_format": "responses"},
            "api_format": "auto",
            "detected_api_format": "responses",
            "tools_accepted": true,
        }),
        message: String::new(),
    };
}

/// SYNTHETIC: the first agent's check running, the second installed but signed out, the third
/// not installed.
fn setup_agent_states(a: &mut App) {
    let agents: Vec<(String, String)> = a
        .assistant
        .providers
        .ready()
        .into_iter()
        .flatten()
        .filter(|p| p.is_cli())
        .map(|p| (p.name.clone(), p.base_url.clone()))
        .collect();
    let state = |s: &str, msg: &str, url: &str| {
        picker::data::stamp(
            &json!({"providers": [{"state": s, "message": msg}], "checked_at": "2026-12-03T10:00:00Z"}),
            url,
        )
    };
    if let Some((n, _)) = agents.iter().find(|(n, _)| n == "claude") {
        a.assistant.checks.runtime_pending.insert(n.clone());
    }
    if let Some((n, u)) = agents.iter().find(|(n, _)| n == "codex") {
        a.assistant.runtime.retain(|(r, _)| r != n);
        a.assistant.runtime.push((
            n.clone(),
            state("authentication_required", "Run `codex login`.", u),
        ));
    }
    if let Some((n, u)) = agents.iter().find(|(n, _)| n == "copilot") {
        a.assistant.runtime.retain(|(r, _)| r != n);
        a.assistant
            .runtime
            .push((n.clone(), state("missing_executable", "", u)));
    }
}

/// SYNTHETIC: offline mode on, as the daemon would report it.
fn setup_offline(a: &mut App) {
    a.reads.insert(
        "ui.network.offline".into(),
        crate::app::Reply {
            kind: "ui.network.offline".into(),
            data: json!({"offline": true, "environment_blocked": false}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        },
    );
}

/// Named states for `--scene` (headless snapshots and the parity harness); prefix names with
/// `assistant-`. Scenes marked SYNTHETIC inject sample data: sending is disabled, so the demo
/// book has no saved chats, and these show every message part for comparison.
pub const SCENES: &[crate::app::Scene] = &[
    ("assistant-page", scene_page),
    ("assistant-more-menu", |a| {
        scene_page(a);
        a.assistant.menu = Some(Menu::More);
    }),
    ("assistant-chat-menu", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_basics(a);
        a.assistant.menu = Some(Menu::More);
    }),
    ("assistant-context", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_report(a);
        let mut f = synthetic::files().remove(0);
        f.state = model::FileState::Sent;
        a.assistant.chat_files.push(f);
        a.assistant.context.open = true;
    }),
    ("assistant-sent-files", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_basics(a);
        a.assistant.chat_files = synthetic::files();
        for file in &mut a.assistant.chat_files {
            file.state = model::FileState::Sent;
        }
        a.assistant.menu = Some(Menu::Files);
    }),
    ("assistant-history", |a| {
        scene_page(a);
        open_history(a);
        settle(a);
    }),
    ("assistant-model", |a| {
        scene_model(a);
        scene_page(a);
    }),
    ("assistant-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        scene_page(a);
    }),
    ("assistant-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_page(a);
    }),
    ("assistant-typed", |a| {
        scene_model(a);
        scene_page(a);
        let mut e = TextEdit::new("Which transfers still need a match?");
        e.focused = true;
        a.assistant.draft = e;
    }),
    // SYNTHETIC: staged files in the composer (no file picker runs headless).
    ("assistant-attachments", |a| {
        scene_model(a);
        scene_page(a);
        a.assistant.files = synthetic::files();
    }),
    // SYNTHETIC: long names everywhere a name is shown (a 70-character report in the composer
    // and in a sent message, a long model id, a long pinned item): each cuts inside its box.
    ("assistant-overflow", |a| scene_overflow(a, false)),
    ("assistant-overflow-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_overflow(a, false);
    }),
    ("assistant-panel-overflow", |a| scene_overflow(a, true)),
    ("assistant-panel-overflow-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_overflow(a, true);
    }),
    // SYNTHETIC: a failure whose message carries a long unbroken path: it wraps in its box.
    ("assistant-overflow-error", |a| {
        scene_model(a);
        scene_page(a);
        a.assistant.error = Some(synthetic::LONG_ERROR.into());
    }),
    ("assistant-panel-overflow-error", |a| {
        scene_model(a);
        scene_panel(a);
        a.assistant.error = Some(synthetic::LONG_ERROR.into());
    }),
    ("assistant-panel", scene_panel),
    ("assistant-panel-model", |a| {
        scene_model(a);
        scene_panel(a);
    }),
    ("assistant-panel-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        scene_panel(a);
    }),
    ("assistant-panel-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_panel(a);
    }),
    // Maximized: the same empty state as the page (one shared column).
    ("assistant-panel-max", |a| {
        scene_panel(a);
        a.detail.maximized = true;
    }),
    ("assistant-panel-max-model", |a| {
        scene_model(a);
        scene_panel(a);
        a.detail.maximized = true;
    }),
    ("assistant-panel-max-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        scene_panel(a);
        a.detail.maximized = true;
    }),
    ("assistant-panel-max-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_panel(a);
        a.detail.maximized = true;
    }),
    ("assistant-panel-launcher", |a| {
        a.prefs.right_panel_open = true;
        a.assistant.tab_open = false;
        prime(a);
    }),
    ("assistant-panel-transactions", |a| {
        a.navigate("/transactions");
        crate::transactions::prime(a, false);
        scene_model(a);
        scene_panel(a);
    }),
    // The next question leaves the page out.
    ("assistant-panel-transactions-page-off", |a| {
        a.navigate("/transactions");
        crate::transactions::prime(a, false);
        scene_model(a);
        scene_panel(a);
        a.assistant.page_off = true;
        a.assistant.menu = Some(Menu::More);
    }),
    // The panel's own surfaces (developer tools on, as their pages need).
    ("assistant-panel-logs", |a| scene_surface(a, Surface::Logs)),
    ("assistant-panel-logs-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        scene_surface(a, Surface::Logs);
    }),
    ("assistant-panel-logs-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_surface(a, Surface::Logs);
    }),
    ("assistant-panel-logs-errors", |a| {
        scene_surface(a, Surface::Logs);
        a.reports.diag.tail.level = crate::reports::diag::tail::Level::Error;
    }),
    ("assistant-panel-changes", |a| {
        scene_surface(a, Surface::Changes)
    }),
    ("assistant-panel-changes-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        scene_surface(a, Surface::Changes);
    }),
    ("assistant-panel-changes-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_surface(a, Surface::Changes);
    }),
    // SYNTHETIC: the demo book has no edit history; three sample edits, the first unfolded.
    ("assistant-panel-changes-sample", |a| {
        scene_surface(a, Surface::Changes);
        crate::reports::diag::changes::inject_sample(a);
    }),
    ("assistant-panel-changes-sample-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        scene_surface(a, Surface::Changes);
        crate::reports::diag::changes::inject_sample(a);
    }),
    // All tabs at once: assistant, both surfaces and a transaction, the Logs tab in front.
    ("assistant-panel-tabs", |a| {
        a.navigate("/transactions");
        crate::transactions::prime(a, false);
        let first = a
            .snapshot()
            .and_then(|s| s.txs.first())
            .map(|t| t.id.clone());
        if let Some(id) = first {
            crate::txdetail::open(a, &id, "details");
            crate::txdetail::settle(a);
        }
        scene_panel(a);
        a.prefs.developer_tools = true;
        let mut tx = Tx::default();
        poll(a, &mut tx);
        open_surface(a, Surface::Changes);
        open_surface(a, Surface::Logs);
        crate::reports::diag::prime_surfaces(a);
    }),
    // The same, the transaction in front (its own tab bar lists the other tabs).
    ("assistant-panel-tabs-detail", |a| {
        a.navigate("/transactions");
        crate::transactions::prime(a, false);
        let first = a
            .snapshot()
            .and_then(|s| s.txs.first())
            .map(|t| t.id.clone());
        scene_panel(a);
        a.prefs.developer_tools = true;
        open_surface(a, Surface::Logs);
        if let Some(id) = first {
            crate::txdetail::open(a, &id, "details");
            crate::txdetail::settle(a);
        }
        let mut tx = Tx::default();
        poll(a, &mut tx);
        crate::reports::diag::prime_surfaces(a);
    }),
    // A panel without tabs on a page with developer tools: the launcher offers every surface.
    ("assistant-panel-launcher-dev", |a| {
        a.prefs.developer_tools = true;
        a.prefs.right_panel_open = true;
        a.assistant.tab_open = false;
        prime(a);
    }),
    ("assistant-panel-add", |a| {
        scene_panel(a);
        a.assistant.menu = Some(Menu::PanelAdd);
    }),
    // "Ask about this" on the first transaction, as the detail header's button does.
    ("assistant-ask-about", |a| {
        a.navigate("/transactions");
        crate::transactions::prime(a, false);
        scene_model(a);
        let first = a
            .snapshot()
            .and_then(|s| s.txs.first())
            .map(|t| (t.id.clone(), t.date.clone()));
        if let Some((id, date)) = first {
            ask_about(a, &id, Some(&date), false);
        }
        prime(a);
    }),
    // SYNTHETIC conversations: every message part type.
    ("assistant-thread", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load(a);
    }),
    ("assistant-calculation", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_calculation(a);
    }),
    ("assistant-code", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_code(a);
    }),
    ("assistant-thread-basics", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_basics(a);
    }),
    ("assistant-checklist", |a| {
        scene_model(a);
        scene_panel(a);
        synthetic::load_checklist(a);
    }),
    ("assistant-tables", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_report(a);
        for name in [
            "kassiber-austrian-e1kv-2025.xlsx",
            "kassiber-transactions-2025.csv",
            "kassiber-report-2026.zip",
            "kassiber-austrian-e1kv-2025-csv-20261231",
        ] {
            let mut reply = model::Msg::new(name, model::Role::Assistant, format!("`{name}`"));
            reply.provenance = Some(json!({"local_results":[{"report_filename":name}]}));
            a.assistant.messages.push(reply);
        }
        a.assistant.context.open = true;
    }),
    ("assistant-report", |a| {
        scene_model(a);
        scene_panel(a);
        synthetic::load_report(a);
    }),
    ("assistant-reports", |a| {
        scene_model(a);
        scene_panel(a);
        synthetic::load_report(a);
        let other = "kassiber-tax-2026.pdf";
        let mut reply = model::Msg::new(
            "second",
            model::Role::Assistant,
            format!("**Tax PDF** · `{other}`"),
        );
        reply.provenance = Some(json!({"local_results":[{"report_filename":other}]}));
        a.assistant.messages.push(reply);
    }),
    ("assistant-quotes", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_basics(a);
        quote::sample(a, "One Kraken withdrawal has no price", "Which withdrawal?");
        quote::sample(a, "Journals were processed before the last import.", "");
        a.assistant.draft.insert("What do I do next?");
    }),
    ("assistant-panel-quotes", |a| {
        scene_model(a);
        scene_panel(a);
        synthetic::load_basics(a);
        quote::sample(a, "One Kraken withdrawal has no price", "Which withdrawal?");
        quote::sample(a, "Journals were processed before the last import.", "");
        a.assistant.draft.insert("What do I do next?");
    }),
    ("assistant-thread-open", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_basics(a);
        for k in [
            "asst-work-a1",
            "asst-step-call-a1-c1-open",
            "asst-tool-a1-c5",
            "asst-tool-a1-c4",
            "asst-visual-c7-table",
        ] {
            a.assistant.thread.toggles.insert(k.into(), true);
        }
    }),
    // A long cash flow in the side panel: period labels thin out, bar values give way to the
    // tooltip instead of truncating.
    ("assistant-panel-cash-flow-long", |a| {
        scene_model(a);
        scene_panel(a);
        synthetic::load_long_cash_flow(a);
    }),
    ("assistant-thread-cash-flow-long", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_long_cash_flow(a);
    }),
    ("assistant-panel-books", |a| {
        scene_model(a);
        scene_panel(a);
        synthetic::load_books(a);
    }),
    ("assistant-chart", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_chart(a, "line");
    }),
    ("assistant-chart-dense", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_dense_chart(a);
    }),
    ("assistant-panel-chart", |a| {
        scene_model(a);
        scene_panel(a);
        synthetic::load_chart(a, "bar");
    }),
    ("assistant-thread-visuals", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_visuals(a);
    }),
    // A short finished answer with two figures (the website's screenshot): the overview and the
    // cash flow, nothing still drawing.
    ("assistant-thread-showcase", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_visuals(a);
        for m in &mut a.assistant.messages {
            if m.role == model::Role::User {
                m.content = "Give me an overview and my cash flow for the last six months.".into();
            }
            m.tool_calls
                .retain(|c| c.call_id == "v1" || c.call_id == "v5");
            if m.role == model::Role::Assistant {
                m.content = "Your books at a glance, then the last six months of cash flow. Kassiber drew both figures from the local book.".into();
            }
        }
    }),
    // The first figure's More menu open: table, CSV and the page it came from.
    ("assistant-thread-visuals-menu", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_visuals(a);
        a.assistant.thread.visual_menu = Some("v1".into());
    }),
    ("assistant-thread-approvals", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_approvals(a);
    }),
    // SYNTHETIC: the common changes as native cards (Apply waiting, Undo after).
    ("assistant-thread-actions", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_actions(a);
    }),
    ("assistant-picker", picker::scene_open),
    ("assistant-picker-model", picker::scene_model),
    ("assistant-picker-effort", picker::scene_effort),
    ("assistant-picker-permission", picker::scene_permission),
    ("assistant-picker-auto-book", |a| {
        picker::scene_effort(a);
        a.assistant.permission = PermissionMode::Auto;
        a.assistant.picker.perm_open = Some("panel");
    }),
    ("assistant-picker-search", picker::scene_search),
    // SYNTHETIC: the favorites store is empty on a fresh book.
    ("assistant-picker-favorites", picker::scene_favorites),
    ("assistant-picker-de", picker::scene_de),
    ("assistant-picker-light", picker::scene_light),
    ("assistant-picker-trigger", picker::scene_trigger_traits),
    // SYNTHETIC (a cached Ollama listing; nothing is checked): the overhauled picker's states.
    ("assistant-picker-models", picker::scene_models),
    ("assistant-picker-standard", |a| {
        scene_page(a);
        picker::scene_speed(a, false);
    }),
    ("assistant-picker-fast", |a| {
        scene_page(a);
        picker::scene_speed(a, true);
    }),
    ("assistant-picker-highlight", picker::scene_highlight),
    (
        "assistant-picker-search-models",
        picker::scene_search_models,
    ),
    ("assistant-picker-remote", picker::scene_remote),
    ("assistant-picker-warning", picker::scene_warning),
    ("assistant-picker-overflow", picker::scene_overflow),
    ("assistant-picker-overflow-panel", |a| {
        picker::scene_overflow(a);
        a.navigate("/overview");
        scene_panel(a);
        picker::open(a, "panel", false);
    }),
    ("assistant-picker-panel", picker::scene_panel),
    ("assistant-picker-panel-max", picker::scene_panel_max),
    ("assistant-thread-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        scene_model(a);
        scene_page(a);
        synthetic::load(a);
    }),
    ("assistant-thread-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_model(a);
        scene_page(a);
        synthetic::load(a);
    }),
    ("assistant-thread-panel", |a| {
        scene_model(a);
        scene_panel(a);
        synthetic::load(a);
    }),
    // SYNTHETIC: an empty reply in a maximized chat, then a wider disclosure.
    ("assistant-panel-max-sharing", |a| {
        choose_here(a, "claude", "opus");
        scene_panel(a);
        // Bind the selection to the freshly loaded row before recording who
        // received the first turn, just as a manual send does.
        picker::poll(a, &mut Tx::default());
        let mut opus = picker::data::ModelRow::bare("opus");
        opus.display_name = Some("Claude Opus".into());
        opus.supports_reasoning_effort = Some(true);
        a.assistant.picker.listings.insert(
            "claude".into(),
            picker::data::Snapshot {
                models: vec![opus],
                endpoint: Some("claude-cli://default".into()),
                ..Default::default()
            },
        );
        a.assistant.effort = "medium".into();
        a.assistant.effort_chosen = true;
        a.detail.maximized = true;
        a.assistant.messages = vec![
            Msg::new("q", model::Role::User, "Hello?"),
            Msg::new("a", model::Role::Assistant, ""),
        ];
        a.assistant.permission = PermissionMode::Auto;
        chat::accept_recipient(a);
        chat::set_permission_mode(a, PermissionMode::FullAccess);
    }),
    // SYNTHETIC: a restored Auto conversation ready for a single Send.
    ("assistant-reopened-auto", |a| {
        choose_here(a, "claude", "opus");
        scene_page(a);
        picker::poll(a, &mut Tx::default());
        a.assistant.messages = vec![
            Msg::new("q", model::Role::User, "Show my wallet balances."),
            Msg::new(
                "a",
                model::Role::Assistant,
                "The balances are based on the last sync.",
            ),
        ];
        a.assistant.permission = PermissionMode::Auto;
        chat::replace_draft(a, "What were the five largest movements?", false);
    }),
    // A short question typed with a model chosen: the send button is live.
    ("assistant-typed-send", |a| {
        scene_model(a);
        scene_page(a);
        let mut e = TextEdit::new("Hi");
        e.focused = true;
        a.assistant.draft = e;
    }),
    // Live against a loopback stub provider named `stub` (test tooling registers it on a
    // disposable book; on any other book the selection names a provider that is not there).
    ("assistant-live-stub", |a| {
        scene_page(a);
        choose_here(a, "stub", "stub-model");
    }),
    ("assistant-live-stub-approval", |a| {
        scene_page(a);
        choose_here(a, "stub", "stub-model");
        a.assistant.permission = PermissionMode::Approval;
    }),
    ("assistant-live-stub-bar", |a| {
        scene_bar(a, "composer", "center", false);
        choose_here(a, "stub", "stub-model");
        a.assistant.permission = PermissionMode::Approval;
    }),
    ("assistant-live-stub-panel", |a| {
        a.navigate("/transactions");
        crate::transactions::prime(a, false);
        scene_panel(a);
        choose_here(a, "stub", "stub-model");
        a.assistant.permission = PermissionMode::Approval;
    }),
    // Live: the page with the Approval permission mode (scripted runs against a local stub).
    ("assistant-live-approval", |a| {
        scene_page(a);
        a.assistant.permission = PermissionMode::Approval;
    }),
    // SYNTHETIC: a question just sent (loader, Stop), and an answer streaming with one queued.
    ("assistant-thread-pending", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_pending(a);
    }),
    ("assistant-panel-credential", |a| {
        scene_model(a);
        scene_panel(a);
        synthetic::load_pending(a);
        if let Some(m) = a.assistant.messages.last_mut() {
            stream::apply_record(
                m,
                &serde_json::json!({
                    "kind": "ai.chat.status",
                    "data": {"phase": "reading_credential", "label": "Reading provider key"}
                }),
                false,
            );
        }
    }),
    // SYNTHETIC: the loader while a tool reads the books, and while a figure is drawn.
    ("assistant-thread-reading", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_reading(a);
    }),
    ("assistant-thread-drawing", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_drawing(a);
    }),
    // SYNTHETIC: the work timeline. Live, the thinking step peeks at its reasoning.
    ("assistant-thread-thinking", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_thinking(a);
    }),
    ("assistant-panel-thinking", |a| {
        scene_model(a);
        scene_panel(a);
        synthetic::load_thinking(a);
    }),
    // A turn that plays itself out on the clock: reasoning streams into the peek, two reads
    // slide in, more reasoning, then the answer folds the timeline (for videos of the motion).
    ("assistant-thread-replay", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_replay(a);
    }),
    // A consent in the middle of the work: the steps so far, then the request as a card.
    ("assistant-thread-consent", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_consent(a);
    }),
    ("assistant-thread-consent-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        scene_model(a);
        scene_page(a);
        synthetic::load_consent(a);
    }),
    ("assistant-thread-consent-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_model(a);
        scene_page(a);
        synthetic::load_consent(a);
    }),
    ("assistant-thread-verified-export", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_consent(a);
        a.assistant.messages[0].content = "Save a verified Excel report for Summit.".into();
        let response = &mut a.assistant.messages[1];
        response.thinking_segments.clear();
        let card = &mut a.assistant.pending_consents[0];
        card.name = "ui.reports.export".into();
        card.egresses = false;
        card.reversible = false;
        card.can_allow_session = false;
        card.arguments_preview =
            json!({"report":"full","format":"xlsx","wallet":"Summit","verify":true});
        let call = &mut response.tool_calls[1];
        call.name = card.name.clone();
        call.arguments = card.arguments_preview.clone();
    }),
    ("assistant-thread-analysis", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_consent(a);
        a.assistant.messages[0].content =
            "Convert this spreadsheet to EUR and save the result in Excel.".into();
        let response = &mut a.assistant.messages[1];
        response.thinking_segments.clear();
        let card = &mut a.assistant.pending_consents[0];
        card.name = "ai.save_analysis".into();
        card.egresses = false;
        card.reversible = false;
        card.can_allow_session = false;
        card.arguments_preview = json!({"format":"xlsx","rows":500});
        response.tool_calls[0].name = "ui.chat_files.inspect".into();
        let call = &mut response.tool_calls[1];
        call.name = card.name.clone();
        call.arguments = card.arguments_preview.clone();
    }),
    ("assistant-thread-signers", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_consent(a);
        a.assistant.messages[0].content = "Who signed the payments?".into();
        let response = &mut a.assistant.messages[1];
        response.thinking_segments.clear();
        let card = &mut a.assistant.pending_consents[0];
        card.name = "ui.wallets.signers".into();
        card.egresses = false;
        card.can_allow_session = false;
        card.arguments_preview = json!({"provider":"Example AI","wallet":"Reserve"});
        let call = &mut response.tool_calls[1];
        call.name = card.name.clone();
        call.arguments = card.arguments_preview.clone();
    }),
    ("assistant-thread-local-errors", |a| {
        scene_model(a);
        scene_page(a);
        a.assistant.synthetic = true;
        for (code, prompt) in [
            ("ai_calculation_script", "Compare monthly totals."),
            ("ai_calculation_sheet", "Check my spreadsheet."),
            ("ai_worker", "Check my wallets."),
        ] {
            let mut answer = model::Msg::new(code, model::Role::Assistant, "");
            if code == "ai_calculation_script" {
                for (id, name, ok) in [
                    ("read", "ui.transactions.list", true),
                    ("calc", "execute_javascript", false),
                ] {
                    stream::apply_record(
                        &mut answer,
                        &json!({"kind":"ai.chat.tool_call", "data":{"call_id":id, "name":name, "kind_class":"read_only"}}),
                        false,
                    );
                    stream::apply_record(
                        &mut answer,
                        &json!({"kind":"ai.chat.tool_result", "data":{"call_id":id, "ok":ok}}),
                        false,
                    );
                }
                a.assistant
                    .thread
                    .toggles
                    .insert(format!("asst-work-{code}"), true);
            }
            answer.status = model::MsgStatus::Error;
            answer.error_code = Some(code.into());
            answer.error_message = Some(code.into());
            a.assistant.messages.push(model::Msg::new(
                format!("q-{code}"),
                model::Role::User,
                prompt,
            ));
            a.assistant.messages.push(answer);
        }
    }),
    ("assistant-panel-private", |a| {
        scene_share(
            a,
            "Which wallets are in this book?",
            "ui.wallets.list",
            json!({"wallets":[{"label":"Cold storage"},{"label":"Exchange"}]}),
        );
    }),
    ("assistant-panel-columns-share", |a| {
        scene_share(
            a,
            "Check the attached table.",
            "ui.wallets.analyze_file",
            json!({"ok":true,"columns":["MovementUTC","EntryCategory","CoinQuantity","TokenSymbol","LocalNote"]}),
        );
    }),
    ("assistant-panel-mapped-import", |a| {
        scene_tool_consent(
            a,
            "Import both entries into Summit. The fee is on top.",
            "ui.wallets.analyze_file",
        );
        let card = &mut a.assistant.pending_consents[0];
        card.name = "ui.wallets.import_attachment.apply".into();
        card.reversible = true;
        card.egresses = false;
        card.can_allow_session = false;
        card.arguments_preview = json!({"status":"ready","kind":card.name,"plan":{
            "attachment":{"filename":"spring.csv"},
            "target":{"action":"existing","label":"Summit"},
            "rows":{"to_import":2,"already_present":0,"would_update_existing":0},
            "date_range":{"first":"2025-05-01","last":"2025-05-02"},
            "amount_includes_fee":false,
            "column_map":{"date":"MovementUTC","type":"EntryCategory","asset":"TokenSymbol","amount":"CoinQuantity","fee":"Cost"},
            "unused_column_numbers":[6],
            "totals":[
                {"direction":"inbound","rows":1,"asset":"BTC","amount_msat":12000,"fee_msat":0},
                {"direction":"outbound","rows":1,"asset":"BTC","amount_msat":70000000,"fee_msat":1532000}
            ]
        }});
        let call = &mut a.assistant.messages[1].tool_calls[1];
        call.name = card.name.clone();
        call.arguments = card.arguments_preview.clone();
    }),
    ("assistant-panel-entry-share", |a| {
        scene_share(
            a,
            "Which payments match these invoices?",
            "ui.transactions.search",
            json!({"ok":true,"total":2,"hasMore":false,"observations":[
                {"id":"entry-1","account":"Summit","direction":"outbound","asset":"BTC","principal":"0.00302311","occurredAt":"2025-01-04T00:00:00Z","kind":"withdrawal","feeMsat":0,"fiatCurrency":"EUR","fiatValue":-283.41,"pricingSourceKind":"manual","pricingQuality":"exact"},
                {"id":"entry-2","account":"Summit","direction":"outbound","asset":"BTC","principal":"0.00210001","occurredAt":"2025-04-04T00:00:00Z","kind":"withdrawal","feeMsat":0}
            ]}),
        );
        scene_searches(a, json!([{"query":"invoice","query_field":"note"}]));
    }),
    ("assistant-panel-many-share", |a| {
        let results: Vec<_> = (0..8)
            .map(|i| {
                let rows: Vec<_> = (1..=12).map(|day| json!({
                "id":format!("entry-{i}-{day}"), "account":if i%2==0 {"Summit"} else {"Ridge"},
                "direction":"outbound","asset":"BTC","principal":format!("0.00{i}{day:02}311"),
                "occurredAt":format!("2025-{:02}-{day:02}T00:00:00Z",i+1),
                "kind":"withdrawal","feeMsat":0
            })).collect();
                json!({"ok":true,"total":12,"hasMore":false,"observations":rows})
            })
            .collect();
        scene_share(
            a,
            "Compare my withdrawals across these eight months.",
            "ui.transactions.batch",
            json!({"results":results}),
        );
    }),
    ("assistant-panel-batch-share", |a| {
        scene_share(
            a,
            "Compare deposits from Ridge and withdrawals for equipment.",
            "ui.transactions.batch",
            json!({"results":[
                {"ok":true,"total":3,"individual_legs":true,"includes_excluded":true,"groups":[{"count":3,"asset":"BTC","direction":"inbound","principal":"0.12014783","fee":"0","walletDelta":"0.12014783"}]},
                {"ok":true,"total":5,"individual_legs":true,"includes_excluded":true,"groups":[{"count":5,"asset":"BTC","direction":"outbound","principal":"0.07719812","fee":"0.00000123","walletDelta":"-0.07719935"}]}
            ]}),
        );
        scene_searches(
            a,
            json!([
                {"query":"Ridge","query_field":"counterparty"},
                {"query":"equipment","query_field":"note"}
            ]),
        );
    }),
    ("assistant-panel-totals-share", |a| {
        scene_share(
            a,
            "How much BTC did I withdraw? Only share totals.",
            "ui.transactions.list",
            json!({"ok":true,"total":5,"individual_legs":true,"includes_excluded":true,
                "groups":[{"count":5,"asset":"BTC","direction":"outbound","principal":"0.07719812","fee":"0.00000123","walletDelta":"-0.07719935"}]}),
        );
    }),
    ("assistant-panel-ranked-share", |a| {
        scene_share(
            a,
            "Set the note on my largest BTC withdrawal to Equipment 42.",
            "ui.transactions.extremes",
            json!({"ok":true,"observation":{"id":"a4537420-bc25-4792-a811-f96266335a91","direction":"outbound","asset":"BTC","principal":"0.02117324","occurredAt":"2025-02-02T00:00:00Z","kind":"withdrawal","rank":"largest","tied":false}}),
        );
    }),
    ("assistant-panel-ranking-page", |a| {
        scene_share(
            a,
            "When was my second largest BTC withdrawal?",
            "ui.transactions.extremes",
            json!({"ok":true,"total":3,"largestTied":false,"largest":[
                {"id":"a4537420-bc25-4792-a811-f96266335a91","direction":"outbound","asset":"BTC","principal":"0.02117324","occurredAt":"2025-02-02T00:00:00Z","kind":"withdrawal"},
                {"id":"a31b81c6-643f-4019-a1f9-c53f10928ba3","direction":"outbound","asset":"BTC","principal":"0.00302311","occurredAt":"2025-01-04T00:00:00Z","kind":"withdrawal"}
            ]}),
        );
    }),
    ("assistant-panel-tied-share", |a| {
        let choice = |id: &str, at: &str| json!({"id":id,"direction":"outbound","asset":"BTC","principal":"0.02117324","occurredAt":at,"kind":"withdrawal","rank":"largest","tied":true});
        let output = json!({"ok":true, "more_tied":false, "tied_choices":[
            choice("a4537420-bc25-4792-a811-f96266335a91","2025-02-02T00:00:00Z"),
            choice("a31b81c6-643f-4019-a1f9-c53f10928ba3","2025-05-14T00:00:00Z")
        ]});
        scene_share(
            a,
            "Set a note on my largest withdrawal. If tied, let me choose.",
            "ui.transactions.extremes",
            output,
        );
    }),
    ("assistant-panel-ranked-edit", |a| {
        scene_tool_consent(
            a,
            "Set the note on my largest BTC withdrawal to Equipment 42.",
            "ui.transactions.extremes",
        );
        let card = &mut a.assistant.pending_consents[0];
        card.name = "ui.transactions.metadata.update".into();
        card.egresses = false;
        card.reversible = true;
        card.can_allow_session = false;
        card.arguments_preview = json!({"transaction":"a4537420-bc25-4792-a811-f96266335a91","note":"Equipment 42","selected":
            {"id":"a4537420-bc25-4792-a811-f96266335a91","account":"Summit","direction":"outbound","asset":"BTC","principal":"0.02117324","occurredAt":"2025-02-02T00:00:00Z","query":{"order":"desc","asset":"BTC","kind":"withdrawal"},"tied":false,"inputVersion":2}});
        let call = &mut a.assistant.messages[1].tool_calls[1];
        call.name = card.name.clone();
        call.arguments = card.arguments_preview.clone();
    }),
    ("assistant-panel-chosen-edit", |a| {
        scene_tool_consent(
            a,
            "Choose May 14 and save the note.",
            "ui.transactions.list",
        );
        let card = &mut a.assistant.pending_consents[0];
        card.name = "ui.transactions.metadata.update".into();
        card.egresses = false;
        card.reversible = true;
        card.can_allow_session = false;
        card.arguments_preview = json!({"transaction":"a31b81c6-643f-4019-a1f9-c53f10928ba3","note":"Equipment 42","selected":
            {"id":"a31b81c6-643f-4019-a1f9-c53f10928ba3","account":"Summit","direction":"outbound","asset":"BTC","principal":"0.02117324",
             "occurredAt":"2025-05-14T00:00:00Z","chosenByDate":true,"tied":false,"inputVersion":2,
             "query":{"order":"desc","asset":"BTC","kind":"withdrawal","since":"2025-05-14T00:00:00Z","until":"2025-05-14T23:59:59Z"}}});
        let call = &mut a.assistant.messages[1].tool_calls[1];
        call.name = card.name.clone();
        call.arguments = card.arguments_preview.clone();
    }),
    ("assistant-panel-recipient", |a| {
        scene_model(a);
        scene_panel(a);
        synthetic::load_worked(a);
    }),
    ("assistant-panel-consent", |a| {
        scene_model(a);
        scene_panel(a);
        synthetic::load_consent(a);
    }),
    // The same request answered: the card has left and the timeline notes the decision.
    ("assistant-thread-consent-allowed", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_consent(a);
        chat::send_consent(a, "cc2", "allow_once");
    }),
    ("assistant-thread-consent-denied", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_consent(a);
        chat::send_consent(a, "cc2", "deny");
    }),
    ("assistant-thread-consent-timeout", |a| {
        scene_model(a);
        scene_page(a);
        expired_consent(a);
    }),
    ("assistant-panel-consent-timeout", |a| {
        scene_model(a);
        scene_panel(a);
        expired_consent(a);
        a.assistant.messages[1].status = model::MsgStatus::Done;
        a.assistant.streaming = false;
    }),
    ("assistant-thread-consent-timeout-open", |a| {
        scene_model(a);
        scene_page(a);
        expired_consent(a);
        a.assistant
            .thread
            .toggles
            .insert("asst-step-call-ca1-cc2-open".into(), true);
    }),
    ("assistant-thread-consent-denied-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_model(a);
        scene_page(a);
        synthetic::load_consent(a);
        chat::send_consent(a, "cc2", "deny");
    }),
    // A finished turn: its work folded into "Worked for 12s", and opened again.
    ("assistant-thread-worked", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_worked(a);
    }),
    ("assistant-thread-worked-open", |a| {
        scene_model(a);
        scene_page(a);
        worked_open(a);
    }),
    ("assistant-thread-worked-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_model(a);
        scene_page(a);
        synthetic::load_worked(a);
    }),
    ("assistant-thread-worked-open-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_model(a);
        scene_page(a);
        worked_open(a);
    }),
    ("assistant-thread-worked-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        scene_model(a);
        scene_page(a);
        synthetic::load_worked(a);
    }),
    ("assistant-thread-worked-open-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        scene_model(a);
        scene_page(a);
        worked_open(a);
    }),
    ("assistant-panel-worked-open", |a| {
        scene_model(a);
        scene_panel(a);
        worked_open(a);
    }),
    ("assistant-thread-streaming", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_streaming(a);
        let mut e = TextEdit::new("And the Liquid peg?");
        e.focused = true;
        a.assistant.draft = e;
    }),
    ("assistant-thread-streaming-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        scene_model(a);
        scene_page(a);
        synthetic::load_streaming(a);
    }),
    ("assistant-thread-streaming-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_model(a);
        scene_page(a);
        synthetic::load_streaming(a);
    }),
    ("assistant-panel-streaming", |a| {
        scene_model(a);
        scene_panel(a);
        synthetic::load_streaming(a);
    }),
    ("assistant-panel-pending", |a| {
        scene_model(a);
        scene_panel(a);
        synthetic::load_pending(a);
    }),
    // SYNTHETIC: the queue tray above the composer. Three questions wait behind a streaming
    // answer, the second cut at two lines and carrying a file; five scroll inside the tray.
    ("assistant-thread-queue", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_queue(a, 3);
    }),
    ("assistant-thread-queue-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        scene_model(a);
        scene_page(a);
        synthetic::load_queue(a, 3);
    }),
    ("assistant-thread-queue-long", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_queue(a, 5);
    }),
    ("assistant-panel-queue", |a| {
        scene_model(a);
        scene_panel(a);
        synthetic::load_queue(a, 3);
    }),
    // The ⋯ menu of the second row (Move to front).
    ("assistant-thread-queue-menu", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_queue(a, 3);
        a.assistant.queue_menu = Some("sq1".into());
    }),
    // SYNTHETIC: a reply that narrates between its calls, in the order it arrived: a sentence,
    // a read, reasoning, another sentence, a failed read's card where it happened, and the
    // live step last. Then the same turn finished: the steps fold, the card and answer stay.
    ("assistant-thread-interleaved", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_interleaved(a, false);
    }),
    ("assistant-thread-interleaved-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        scene_model(a);
        scene_page(a);
        synthetic::load_interleaved(a, false);
    }),
    ("assistant-panel-interleaved", |a| {
        scene_model(a);
        scene_panel(a);
        synthetic::load_interleaved(a, false);
    }),
    ("assistant-thread-interleaved-done", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_interleaved(a, true);
    }),
    ("assistant-thread-interleaved-done-open", |a| {
        scene_model(a);
        scene_page(a);
        a.assistant
            .thread
            .toggles
            .insert("asst-work-ia1".into(), true);
        synthetic::load_interleaved(a, true);
    }),
    ("assistant-thread-files", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load(a);
        a.assistant.files = synthetic::files();
    }),
    // SYNTHETIC: one failure, with the same message in both state fields.
    ("assistant-thread-error", |a| {
        choose_here(a, "claude", "opus");
        scene_page(a);
        synthetic::load_pending(a);
        a.assistant.streaming = false;
        if let Some(m) = a.assistant.messages.last_mut() {
            m.status = model::MsgStatus::Error;
            m.error_code = Some("ai_auth_failed".into());
            m.provider = Some("claude".into());
            m.error_message = Some("Claude Code could not authenticate.".into());
        }
        a.assistant.error = Some("Claude Code could not authenticate.".into());
        if let Some(book) = chat::book_now(a) {
            a.assistant.book = Some(book.clone());
            a.assistant.retry = Some(chat::Turn {
                request_id: "synthetic".into(),
                assistant_id: "la1".into(),
                user_id: "lu1".into(),
                observed: Default::default(),
                no_persist: true,
                provider: "claude".into(),
                model: "opus".into(),
                started: true,
                stopping: false,
                prompt: a.assistant.messages[0].content.clone(),
                parked: Some(tray::capture(a, book)),
                new_files: vec![],
                carried: vec![],
                sent_keys: vec![],
                evidence: None,
            });
        }
    }),
    ("assistant-panel-error", |a| {
        scene_model(a);
        scene_panel(a);
        synthetic::load_pending(a);
        a.assistant.streaming = false;
        if let Some(m) = a.assistant.messages.last_mut() {
            m.status = model::MsgStatus::Error;
            m.error_code = Some("provider_unreachable".into());
            m.error_message = Some("Could not reach the model provider.".into());
        }
        a.assistant.error = Some("Could not reach the model provider.".into());
    }),
    // The off-device confirmation a pick of an unacknowledged provider asks first (shown only).
    ("assistant-confirm-remote", |a| {
        scene_page(a);
        if let Some(p) = a.assistant.providers.ready().and_then(|l| {
            l.iter()
                .find(|p| p.kind != "local" && p.acknowledged_at.is_none())
                .cloned()
        }) {
            a.assistant.checks.confirm = Some((
                crate::settings::controls::Ask::tr(
                    "assistant:modelPicker.remoteConfirm",
                    &[("provider", &p.label())],
                ),
                checks::After::Pick(p.name.clone(), "default".into(), p.base_url.clone()),
            ));
        }
    }),
    ("assistant-confirm-remote-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        // Worded as a press would word it: in the language the app is drawn in.
        crate::i18n::set_lang(a.prefs.lang);
        scene_page(a);
        if let Some(p) = a.assistant.providers.ready().and_then(|l| {
            l.iter()
                .find(|p| p.kind != "local" && p.acknowledged_at.is_none())
                .cloned()
        }) {
            a.assistant.checks.confirm = Some((
                crate::settings::controls::Ask::tr(
                    "assistant:modelPicker.remoteConfirm",
                    &[("provider", &p.label())],
                ),
                checks::After::Pick(p.name.clone(), "default".into(), p.base_url.clone()),
            ));
        }
    }),
    // "Set up the assistant" with one way opened in place (nothing is contacted).
    ("assistant-setup-local", |a| {
        setup_way(a, "local", Some("ollama"))
    }),
    ("assistant-setup-local-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        setup_way(a, "local", Some("ollama"));
    }),
    ("assistant-setup-local-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        setup_way(a, "local", Some("ollama"));
    }),
    ("assistant-setup-local-other", |a| {
        setup_way(a, "local", Some("openai-compatible"))
    }),
    // SYNTHETIC: Test connection answered with three models (no probe is started).
    ("assistant-setup-proxy-tested", |a| {
        use crate::settings::aiform::{self as af, Slot};
        setup_way(a, "app", Some("cli-proxy"));
        let f = af::form_mut(a, Slot::Assistant);
        f.base_url = rune::TextEdit::new("http://localhost:8317/v1");
        f.remote_ack = true;
        f.test = af::TestRun {
            state: "no_model",
            target: af::test_fingerprint(f),
            listing: af::listing_fingerprint(f),
            data: json!({"model_count": 24, "models": (0..24).map(|id| json!({"id":format!("alias-{id}")})).collect::<Vec<_>>()}),
            ..Default::default()
        };
    }),
    ("assistant-setup-local-tested", |a| {
        setup_way(a, "local", Some("ollama"));
        setup_tested(a);
    }),
    ("assistant-setup-local-tested-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        setup_way(a, "local", Some("ollama"));
        setup_tested(a);
    }),
    ("assistant-setup-local-tested-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        setup_way(a, "local", Some("ollama"));
        setup_tested(a);
    }),
    ("assistant-setup-subscription", |a| {
        setup_way(a, "app", None)
    }),
    ("assistant-setup-subscription-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        setup_way(a, "app", None);
    }),
    // SYNTHETIC: an agent's check running, and earlier checks that found one installed but
    // signed out and one not installed (no probe is started).
    ("assistant-setup-checking", |a| {
        setup_way(a, "app", None);
        setup_agent_states(a);
    }),
    ("assistant-setup-api", |a| {
        setup_way(a, "api", Some("openai"))
    }),
    ("assistant-setup-api-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        setup_way(a, "api", Some("openai"));
    }),
    // Maple chosen from the subscriptions: the same preset, its fields under that way.
    ("assistant-setup-subscription-maple", |a| {
        setup_way(a, "app", None);
        let slot = crate::settings::aiform::Slot::Assistant;
        crate::settings::aiform::apply_preset(
            a,
            slot,
            crate::settings::aiform::preset("maple").unwrap(),
        );
        crate::settings::aiform::form_mut(a, slot).route = Some("app");
    }),
    // Maple's Local API: a key-required TEE provider on a loopback address.
    ("assistant-setup-maple", |a| {
        setup_way(a, "api", Some("maple"))
    }),
    ("assistant-setup-maple-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        setup_way(a, "api", Some("maple"));
    }),
    // SYNTHETIC: offline mode on (the daemon's answer, injected): the remote ways are blocked.
    ("assistant-setup-offline", |a| {
        scene_page(a);
        setup_offline(a);
    }),
    ("assistant-panel-setup-local", |a| {
        scene_panel(a);
        crate::settings::aiform::scene_pick(
            a,
            crate::settings::aiform::Slot::Assistant,
            "local",
            "ollama",
        );
    }),
    ("assistant-panel-setup-subscription", |a| {
        scene_panel(a);
        crate::settings::aiform::choose_route(a, crate::settings::aiform::Slot::Assistant, "app");
        setup_agent_states(a);
    }),
    // SYNTHETIC: Check models running for the open provider (no probe is started).
    ("assistant-picker-checking", |a| {
        picker::scene_open(a);
        if let Some(picker::View::Provider(p)) = a.assistant.picker.view.clone() {
            a.assistant.checks.checking.insert(p);
        }
    }),
    // SYNTHETIC: an approval row's More menu.
    ("assistant-approval-more", |a| {
        scene_model(a);
        scene_page(a);
        synthetic::load_approvals(a);
        a.assistant.thread.consent_menu = Some("p2".into());
    }),
    // SYNTHETIC: saved chats in the History submenu (history is off on the demo book).
    ("assistant-history-list", |a| {
        scene_page(a);
        open_history(a);
        settle(a);
        a.assistant.sessions = Load::Ready(synthetic::sessions());
    }),
    // The closed bar under a page (Settings → Appearance), the panel hidden.
    ("assistant-bar-composer", |a| {
        scene_bar(a, "composer", "right", false)
    }),
    ("assistant-bar-composer-center", |a| {
        scene_bar(a, "composer", "center", false)
    }),
    ("assistant-bar-composer-left-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        scene_bar(a, "composer", "left", false);
    }),
    ("assistant-bar-launcher", |a| {
        scene_bar(a, "launcher", "right", false)
    }),
    ("assistant-bar-launcher-center", |a| {
        scene_bar(a, "launcher", "center", false)
    }),
    ("assistant-bar-launcher-left-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_bar(a, "launcher", "left", false);
    }),
    // SYNTHETIC: a conversation streaming behind the closed bar (the Working button).
    ("assistant-bar-working", |a| {
        scene_bar(a, "launcher", "right", true)
    }),
    // SYNTHETIC: an approval waiting while the panel is closed: the notice under the page.
    ("assistant-approval-notice", |a| {
        scene_bar(a, "hidden", "right", false);
        scene_model(a);
        synthetic::load_approvals(a);
        let mut tx = Tx::default();
        poll(a, &mut tx);
        hide_panel(a);
    }),
    ("assistant-approval-notice-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_bar(a, "hidden", "right", false);
        scene_model(a);
        synthetic::load_approvals(a);
        let mut tx = Tx::default();
        poll(a, &mut tx);
        hide_panel(a);
    }),
    // SYNTHETIC: the quick-resume list under the empty page.
    ("assistant-files", |a| {
        scene_page(a);
        synthetic::load_report(a);
        workspace::scene(a);
    }),
    ("assistant-files-history", |a| {
        scene_page(a);
        workspace::scene_history(a);
    }),
    ("assistant-recent", |a| {
        scene_model(a);
        scene_page(a);
        a.assistant.recent = synthetic::sessions().sessions.into_iter().take(3).collect();
    }),
];

/// Width the docked panel takes from the window beyond what `txdetail::docked_width` counts
/// (the shell adds both for the nav's auto-fold rule): the panel's one width while this module
/// draws it, less the details' own count whenever the details are not what is on screen.
pub fn docked_width(app: &App) -> f32 {
    if !hosts_panel(app) {
        return 0.0;
    }
    let details = crate::txdetail::docked_width(app);
    let window = app.shell.window_w;
    let sheet = window > 0.0 && window < crate::txdetail::SHEET_BELOW;
    if !panel_shown(app) {
        return -details;
    }
    match front(app) {
        Some(Front::Detail) => 0.0,
        _ if app.detail.maximized || sheet => -details,
        _ => panel::width(app, window) - details,
    }
}

/// The panel docked inside the page frame, beside the page. This module decides what the dock
/// slot holds: its own tabs (assistant, surfaces, launcher), the open transaction's details
/// (drawn by `txdetail`), or nothing while the panel is hidden. The shell asks `txdetail` only
/// when this returns `None`, so a hidden panel or another tab in front claims the slot with an
/// empty element to keep the open details out of view.
pub fn dock(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> Option<El> {
    if !hosts_panel(app) {
        return None;
    }
    let claim = || {
        app.detail
            .open
            .is_some()
            .then(|| rune::el().key("asst-dock-claim").size(0.0, 0.0))
    };
    if !panel_shown(app) {
        return claim();
    }
    if front(app) == Some(Front::Detail) {
        return Some(
            crate::txdetail::dock(app, cx, tk, layer)
                .unwrap_or_else(|| rune::el().key("asst-dock-claim").size(0.0, 0.0)),
        );
    }
    panel::view(app, cx, tk, layer).or_else(claim)
}
