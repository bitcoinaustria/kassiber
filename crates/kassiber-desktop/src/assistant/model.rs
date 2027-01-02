//! The assistant's data as the web keeps it (`daemon/stream.ts` `AiChatMessage`,
//! `AiChatToolCall`, `AiToolConsentRequest`; `lib/aiCapabilities.ts` provider rows; the saved-chat
//! rows of `ui.chat.sessions.list`).
//!
//! Messages come from a running turn (`chat.rs`), a saved chat (`ui.chat.sessions.get`) or a
//! SYNTHETIC scene (`synthetic.rs`).

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
    System,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MsgStatus {
    Pending,
    Streaming,
    Done,
    Error,
    Cancelled,
}

/// What a sent message shows about its file: never a path or a token.
#[derive(Clone, Debug, Default)]
pub struct AttachmentView {
    pub filename: String,
    pub kind: Option<String>,
    pub size_bytes: Option<u64>,
}

/// `AiChatThinkingSegment`: one provider completion round's reasoning.
#[derive(Clone, Debug, Default)]
pub struct ThinkingSegment {
    pub id: String,
    pub content: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolStatus {
    Pending,
    AwaitingConsent,
    Running,
    Done,
    Denied,
    Error,
}

/// `AiChatToolCall`.
#[derive(Clone, Debug)]
pub struct ToolCall {
    pub call_id: String,
    pub name: String,
    pub arguments: Value,
    /// `read_only` | `mutating` | `unknown`. Kept as the web's message type keeps it; like the
    /// web, nothing renders it (mutation detection reads the observed call, `stream.rs`).
    #[allow(dead_code)]
    pub kind_class: String,
    pub needs_consent: bool,
    pub status: ToolStatus,
    /// `required` | `auto` | `full_access` | `session` | `not_needed`.
    pub approval: Option<String>,
    pub result: Option<Value>,
    pub reason: Option<String>,
    /// Server-revalidated effects (`AiReviewPreview`), kept as the daemon sends it.
    pub review_preview: Option<Value>,
    pub segment_id: Option<String>,
}

/// One thing a reply did, in the order it arrived (`Msg::flow`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Flow {
    /// A reasoning round (`ThinkingSegment::id`).
    Seg(String),
    /// A run of text: a byte range of `Msg::content`.
    Text(usize, usize),
    /// A tool call (`ToolCall::call_id`).
    Call(String),
}

/// `AiChatMessage`.
#[derive(Clone, Debug)]
pub struct Msg {
    pub id: String,
    pub role: Role,
    pub content: String,
    pub thinking_segments: Vec<ThinkingSegment>,
    pub activity_label: Option<String>,
    /// Provider notices by status phase.
    pub notices: Vec<String>,
    pub tool_calls: Vec<ToolCall>,
    pub status: MsgStatus,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub finish_reason: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    /// `AiAnswerProvenance`, kept as the daemon sends it.
    pub provenance: Option<Value>,
    pub attachments: Vec<AttachmentView>,
    /// Parallel to the displayed cards. A saved transcript has no live grants.
    pub previews: Vec<std::sync::Weak<Vec<u8>>>,
    /// The reasoning rounds, text runs, and tool calls in the order they arrived,
    /// as the stream recorded them (`stream.rs`). Empty for a saved chat or a hand-built
    /// message: the work log then falls back to rounds-then-answer
    /// (`thread::message::work_log`).
    pub flow: Vec<Flow>,
}

impl Msg {
    pub fn new(id: impl Into<String>, role: Role, content: impl Into<String>) -> Msg {
        Msg {
            id: id.into(),
            role,
            content: content.into(),
            thinking_segments: vec![],
            activity_label: None,
            notices: vec![],
            tool_calls: vec![],
            status: MsgStatus::Done,
            error_code: None,
            error_message: None,
            finish_reason: None,
            provider: None,
            model: None,
            provenance: None,
            attachments: vec![],
            previews: vec![],
            flow: vec![],
        }
    }
}

/// `AiToolConsentRequest`: an approval the running answer waits on.
#[derive(Clone, Debug)]
pub struct Consent {
    pub call_id: String,
    pub name: String,
    pub summary: String,
    pub arguments_preview: Value,
    pub review_preview: Option<Value>,
    pub reversible: bool,
    pub egresses: bool,
    pub can_allow_session: bool,
}

/// Use the same localized area in the timeline and the sharing preview.
pub fn tool_area(name: &str) -> Option<String> {
    let area = name.strip_prefix("ui.")?.split('.').next()?;
    let area = if area == "chat_files" {
        "attachments"
    } else {
        area
    };
    let key = format!("assistant:work.area.{area}");
    crate::i18n::has(&key).then(|| crate::i18n::t(&key))
}

/// Decode a disclosure once per card, including its title and exact payload.
pub struct SharedOutput<'a> {
    pub source: &'a str,
    pub value: Value,
}

impl SharedOutput<'_> {
    pub fn batch(&self) -> Option<&[Value]> {
        let items = self.value["results"].as_array()?;
        (self.source == "ui.transactions.batch"
            && self.value.as_object()?.len() == 1
            && (2..=8).contains(&items.len())
            && items.iter().all(|v| v["ok"] == true))
        .then_some(items)
    }

    /// Never label a disclosure as column names if it contains other data.
    pub fn columns(&self) -> Option<&[Value]> {
        let labels = self.value["columns"].as_array()?;
        (self.source == "ui.wallets.analyze_file"
            && self.value["ok"] == true
            && self.value.as_object()?.len() == 2
            && (2..=120).contains(&labels.len())
            && labels.iter().all(|v| {
                v.as_str()
                    .is_some_and(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
            }))
        .then_some(labels)
    }
}

impl Consent {
    pub fn requires_visible_preview(&self) -> bool {
        matches!(
            self.name.as_str(),
            "ai.share_result" | "ui.wallets.import_attachment.apply"
        ) || self.name == "ui.transactions.metadata.update"
            && self.arguments_preview.get("selected").is_some()
    }

    fn source(&self) -> &str {
        self.arguments_preview["source"]
            .as_str()
            .unwrap_or_default()
    }

    pub fn shared_output(&self) -> Option<SharedOutput<'_>> {
        if self.name != "ai.share_result" {
            return None;
        }
        Some(SharedOutput {
            source: self.source(),
            value: serde_json::from_str(self.arguments_preview["output"].as_str()?).ok()?,
        })
    }

    /// Only collapse a refresh whose entire scope fits in its title. A specific
    /// wallet, a forced scan or a new argument needs the full preview.
    pub fn refresh_title(&self) -> Option<&'static str> {
        let args = self.arguments_preview.as_object()?;
        match self.name.as_str() {
            "ui.maintenance.run" if args.keys().all(|key| key == "sync") => {
                match args.get("sync") {
                    None => Some("assistant:consent.refresh.configured"),
                    Some(mode) => match mode.as_str()? {
                        "if_enabled" => Some("assistant:consent.refresh.configured"),
                        "always" => Some("assistant:consent.refresh.sources"),
                        "never" => Some("assistant:consent.refresh.local"),
                        _ => None,
                    },
                }
            }
            "ui.wallets.sync"
                if args.is_empty()
                    || (args.len() == 1 && self.arguments_preview["all"] == true) =>
            {
                Some("assistant:consent.refresh.all")
            }
            "ui.freshness.run"
                if args.len() == 2
                    && self.arguments_preview["all"] == true
                    && self.arguments_preview["journals"] == true =>
            {
                Some("assistant:consent.refresh.all")
            }
            _ => None,
        }
    }

    /// Only fold known export arguments into the short approval. Keep the
    /// wider verification scope in the announcement as well as on the card.
    pub fn verified_workbook(&self) -> Option<(String, String)> {
        use crate::i18n::t;
        let args = &self.arguments_preview;
        if self.name != "ui.reports.export"
            || args["report"] != "full"
            || !matches!(args["format"].as_str(), Some("xlsx" | "all"))
            || args["verify"] != true
            || !args
                .as_object()?
                .iter()
                .all(|(key, value)| match key.as_str() {
                    "report" | "format" | "verify" => true,
                    "wallet" => value.as_str().is_some_and(|s| !s.trim().is_empty()),
                    "draft" | "proof" => value.is_boolean(),
                    "privacy_mode" => value == false,
                    _ => false,
                })
        {
            return None;
        }
        let title = t(if args["format"] == "all" {
            if args["draft"] == true {
                "assistant:composer.saveAllDraft"
            } else {
                "assistant:composer.saveAll"
            }
        } else if args["draft"] == true {
            "assistant:composer.saveVerifiedDraft"
        } else {
            "assistant:composer.saveVerifiedWorkbook"
        });
        let scope = t(if args["proof"] == true {
            "assistant:composer.verificationScopeWithProof"
        } else {
            "assistant:composer.verificationScope"
        });
        Some((title, scope))
    }

    /// Keep the card, notice and screen reader announcement in the same language.
    pub fn display_summary(&self) -> String {
        // Timeline entries need no payload unless their title depends on it.
        match self.source() {
            "ui.wallets.analyze_file" | "ui.transactions.batch" => {
                self.summary_for(self.shared_output().as_ref())
            }
            _ => self.summary_for(None),
        }
    }

    pub fn summary_for(&self, output: Option<&SharedOutput<'_>>) -> String {
        use crate::i18n::{t, tc, tr};
        if let Some(title) = self.refresh_title() {
            return t(title);
        }
        if let Some((title, scope)) = self.verified_workbook() {
            return format!("{title} {scope}");
        }
        match self.name.as_str() {
            "ai.save_analysis" => tc(
                "assistant:composer.saveAnalysis",
                self.arguments_preview["rows"].as_u64().unwrap_or_default() as usize,
                &[(
                    "format",
                    &self.arguments_preview["format"]
                        .as_str()
                        .unwrap_or_default()
                        .to_ascii_uppercase(),
                )],
            ),
            "ui.reports.export"
                if self.arguments_preview["report"] == "annual"
                    && self.arguments_preview["format"] == "all"
                    && let Some(year) = self.arguments_preview["year"].as_i64() =>
            {
                tr(
                    if self.arguments_preview["draft"] == true {
                        "assistant:composer.saveAnnualDraft"
                    } else {
                        "assistant:composer.saveAnnual"
                    },
                    &[("year", &year.to_string())],
                )
            }
            "ui.wallets.import_attachment.apply" => t("assistant:consent.plan.fileTitle"),
            "ai.share_result" => {
                let provider = self.arguments_preview["provider"]
                    .as_str()
                    .unwrap_or_default();
                if output.and_then(SharedOutput::columns).is_some() {
                    return tr("assistant:composer.shareColumns", &[("provider", provider)]);
                }
                let source = self.source();
                if let Some(items) = output.and_then(SharedOutput::batch) {
                    return tr(
                        "assistant:composer.shareBatch",
                        &[("count", &items.len().to_string()), ("provider", provider)],
                    );
                }
                let area = match source {
                    "selected_item" => Some(t("assistant:composer.selectedItem")),
                    _ if source.starts_with("ui.chat_files.") => {
                        Some(t("assistant:work.area.attachments"))
                    }
                    _ => tool_area(source),
                };
                match area {
                    Some(area) => tr(
                        "assistant:composer.shareArea",
                        &[("area", &area), ("provider", provider)],
                    ),
                    None => tr("assistant:composer.shareTitle", &[("provider", provider)]),
                }
            }
            "ui.wallets.addresses" => {
                let args = &self.arguments_preview;
                let (Some(wallet), Some(index), Some(count), Some(provider)) = (
                    args["wallet"].as_str(),
                    args["index"].as_u64(),
                    args["count"].as_u64(),
                    args["provider"].as_str(),
                ) else {
                    return self.summary.clone();
                };
                let branch = match args["branch"].as_u64() {
                    Some(0) => t("connections:explorer.deposit"),
                    Some(1) => t("connections:explorer.change"),
                    _ => return self.summary.clone(),
                };
                tc(
                    "connections:explorer.share",
                    count as usize,
                    &[
                        ("wallet", wallet),
                        ("provider", provider),
                        ("branch", &branch),
                        ("index", &index.to_string()),
                    ],
                )
            }
            "ui.wallets.signers" | "ui.transactions.signatures" => {
                let (field, text) = if self.name == "ui.wallets.signers" {
                    ("wallet", "connections:signers.share")
                } else {
                    ("transaction", "transactions:signatures.share")
                };
                match (
                    self.arguments_preview[field].as_str(),
                    self.arguments_preview["provider"].as_str(),
                ) {
                    (Some(id), Some(provider)) => tr(text, &[(field, id), ("provider", provider)]),
                    _ => self.summary.clone(),
                }
            }
            "ui.wallets.groups.save" if self.arguments_preview.get("group").is_none() => format!(
                "{}. {}",
                t("connections:accountGroups.organize"),
                t("connections:accountGroups.compatibility")
            ),
            "ui.wallets.groups.save" => t("connections:accountGroups.replaceSummary"),
            "ui.wallets.groups.dissolve" => t("connections:accountGroups.dissolveSummary"),
            _ => self.summary.clone(),
        }
    }
}

/// Keep the same bounded allocation as the upload. Never format its contents.
#[derive(Clone)]
pub struct Workbook(pub std::sync::Arc<Vec<u8>>);

impl std::fmt::Debug for Workbook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Workbook")
    }
}

/// A file of this chat as the composer shows it.
#[derive(Clone, Debug)]
pub struct ChatFile {
    pub workbook: Option<Workbook>,
    pub key: String,
    pub view: AttachmentView,
    /// `uploading` | `ready` | `sent`.
    pub state: FileState,
    /// The book it was chosen in (`StagedAttachment.book`).
    pub book: Option<super::chat::Book>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileState {
    Uploading,
    Ready,
    Sent,
}

/// A row of `ui.chat.sessions.list`.
#[derive(Clone, Debug)]
pub struct SessionRow {
    pub id: String,
    pub title: String,
    pub updated_at: String,
    pub message_count: u64,
}

/// `ui.chat.sessions.list` data.
#[derive(Clone, Debug, Default)]
pub struct SessionList {
    pub sessions: Vec<SessionRow>,
    pub history_enabled: bool,
}

impl SessionList {
    pub fn parse(v: &Value) -> SessionList {
        let sessions = v["sessions"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|s| SessionRow {
                        id: s["id"].as_str().unwrap_or_default().to_owned(),
                        title: s["title"].as_str().unwrap_or_default().to_owned(),
                        updated_at: s["updated_at"].as_str().unwrap_or_default().to_owned(),
                        message_count: s["message_count"].as_u64().unwrap_or(0),
                    })
                    .collect()
            })
            .unwrap_or_default();
        SessionList {
            sessions,
            history_enabled: v["history_enabled"].as_bool().unwrap_or(false),
        }
    }
}

/// A row of `ai.providers.list` (`AiProviderRow`). `raw` keeps every field for the picker.
#[derive(Clone, Debug)]
pub struct Provider {
    pub name: String,
    pub display_name: Option<String>,
    pub base_url: String,
    pub default_model: Option<String>,
    /// `local` | `remote` | `tee`.
    pub kind: String,
    pub acknowledged_at: Option<String>,
    pub enabled: bool,
    pub supports_reasoning_effort: bool,
    pub is_default: bool,
    pub last_checked_at: Option<String>,
    pub raw: Value,
}

impl Provider {
    pub fn parse_list(v: &Value) -> Vec<Provider> {
        v["providers"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|p| Provider {
                        name: p["name"].as_str().unwrap_or_default().to_owned(),
                        display_name: p["display_name"].as_str().map(str::to_owned),
                        base_url: p["base_url"].as_str().unwrap_or_default().to_owned(),
                        default_model: p["default_model"].as_str().map(str::to_owned),
                        kind: p["kind"].as_str().unwrap_or("local").to_owned(),
                        acknowledged_at: p["acknowledged_at"].as_str().map(str::to_owned),
                        enabled: p["enabled"].as_bool().unwrap_or(true),
                        supports_reasoning_effort: p["supports_reasoning_effort"]
                            .as_bool()
                            .unwrap_or(false),
                        is_default: p["is_default"].as_bool().unwrap_or(false),
                        last_checked_at: p["last_checked_at"].as_str().map(str::to_owned),
                        raw: p.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `providerDisplayName`.
    pub fn label(&self) -> String {
        self.display_name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| self.name.clone())
    }

    /// `isNativeAiProviderLocator`: a coding-agent CLI (`claude-cli://`, `codex-cli://` …).
    pub fn is_cli(&self) -> bool {
        is_cli_locator(&self.base_url)
    }
}

/// The provider row a model choice was made on, or a check was started for: its name, its
/// kind (`local` / `remote` / `tee`) and its endpoint (a base URL, or a subscription app's
/// `*-cli://` locator). A choice or a check's result holds only on a row that is still this
/// one; a row of the same name that runs something else, or at another endpoint, is another.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowId {
    pub name: String,
    pub kind: String,
    pub base_url: String,
}

impl RowId {
    pub fn of(p: &Provider) -> RowId {
        RowId {
            name: p.name.clone(),
            kind: p.kind.clone(),
            base_url: p.base_url.clone(),
        }
    }

    /// A row of `ai.providers.list` as Settings keeps it (read as [`Provider::parse_list`]
    /// does).
    pub fn of_value(p: &Value) -> RowId {
        RowId {
            name: p["name"].as_str().unwrap_or_default().to_owned(),
            kind: p["kind"].as_str().unwrap_or("local").to_owned(),
            base_url: p["base_url"].as_str().unwrap_or_default().to_owned(),
        }
    }

    /// Whether `p` is this row: the same name, kind and endpoint.
    pub fn matches(&self, p: &Provider) -> bool {
        self.name == p.name
            && self.kind == p.kind
            && super::picker::data::same_endpoint(&self.base_url, &p.base_url)
    }

    /// The subscription app the row runs on (`picker::data::native_runtime`), if it is one.
    pub fn runtime(&self) -> Option<&'static str> {
        super::picker::data::native_runtime(&self.base_url)
    }
}

/// HTTP providers can pick up additional schemas during an answer.
/// A CLI provider receives its entire catalog when the process starts.
pub fn default_tool_profile(cli: bool) -> &'static str {
    if cli { "full" } else { "scoped" }
}

pub fn is_cli_locator(url: &str) -> bool {
    [
        "claude-cli://",
        "codex-cli://",
        "copilot-cli://",
        "opencode-cli://",
    ]
    .iter()
    .any(|p| url.starts_with(p))
}

pub fn recovery(prov: &Value) -> Option<Value> {
    let id = prov["restore_point"].as_str()?;
    Some(serde_json::json!({"restore_point":id,"write_actions":prov["write_actions"]}))
}

/// Only local UI metadata. The provider receives role and content.
pub fn local_provenance(prov: &Value) -> Option<Value> {
    let mut local = recovery(prov);
    for field in ["write_actions", "local_results", "privacy_receipt"] {
        if let Some(value) = prov.get(field) {
            local.get_or_insert_with(|| serde_json::json!({}))[field] = value.clone();
        }
    }
    local
}

/// Parses a saved chat (`ui.chat.sessions.get` → `messages`) into the thread's messages, as
/// `storedChatEntries` + `loadConversation` do: user and assistant turns with their content (and
/// notices); tool rounds are not stored.
pub fn stored_messages(v: &Value) -> Vec<Msg> {
    let mut out = vec![];
    for (i, m) in v["messages"].as_array().into_iter().flatten().enumerate() {
        let role = match m["role"].as_str() {
            Some("user") => Role::User,
            Some("assistant") => Role::Assistant,
            _ => continue,
        };
        let content = m["content"].as_str().unwrap_or_default();
        let finish = m["finish_reason"].as_str();
        let prov = &m["provenance"];
        let has_action = role == Role::Assistant
            && (finish == Some("tool_loop_max_iterations")
                || prov["restore_point"].is_string()
                || prov["write_actions"].is_array()
                || prov["local_results"].is_array());
        if content.is_empty() && !has_action {
            continue;
        }
        let mut msg = Msg::new(format!("stored-{i}"), role, content);
        if role == Role::Assistant {
            msg.finish_reason = finish.map(str::to_owned);
            msg.status = super::stream::terminal_status(finish, false);
            msg.provenance = local_provenance(prov);
            msg.notices = super::stream::notices(&prov["notices"]);
        } else {
            msg.attachments = prov["attachments"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|a| {
                    let filename = a["filename"].as_str().filter(|f| !f.is_empty())?.to_owned();
                    Some(AttachmentView {
                        filename,
                        kind: a["kind"].as_str().map(str::to_owned),
                        size_bytes: a["size_bytes"].as_u64(),
                    })
                })
                .collect();
        }
        out.push(msg);
    }
    out
}
