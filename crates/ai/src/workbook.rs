//! A chat can read only a file the user staged for this turn.
//! The domain reader projects its results for the provider's access.
use crate::executor::Book;
use crate::ToolError;
use kassiber_envelope::{get, s, set};
use kassiber_pyjson::{Key, Value};
/// Tools available for a staged table.
pub const TOOL_NAMES: [&str; 8] = [
    "ui.chat_files.inspect",
    "ui.chat_files.artifacts",
    "ui.chat_files.keys",
    "ui.chat_files.match",
    "ui.chat_files.wallets.plan",
    "ui.chat_files.wallets.apply",
    "ui.chat_files.reference.plan",
    "ui.chat_files.reference.apply",
];
/// What a tool asks of the reader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// The manifest of every sheet, or a window of one sheet's rows.
    Inspect,
    /// Terminal sandbox only. No catalog name can request this projection.
    Calculation,
    /// The typed transaction ids, addresses, invoices, blocks and links.
    Artifacts,
    /// The watch-only keys the file names against the open book's wallets,
    /// and which of its addresses they derive.
    Keys,
    /// Those artefacts against the open book.
    Match,
}

impl View {
    /// The view a daemon kind names.
    pub fn of(kind: &str) -> Option<Self> {
        match kind {
            "ui.chat_files.inspect" => Some(View::Inspect),
            "ui.chat_files.artifacts" => Some(View::Artifacts),
            "ui.chat_files.keys" => Some(View::Keys),
            "ui.chat_files.match" => Some(View::Match),
            _ => None,
        }
    }

    pub fn tool(self) -> &'static str {
        match self {
            View::Inspect | View::Calculation => TOOL_NAMES[0],
            View::Artifacts => TOOL_NAMES[1],
            View::Keys => TOOL_NAMES[2],
            View::Match => TOOL_NAMES[3],
        }
    }
}

/// One of the four reading tools over the chat file `arguments` name: the reader's
/// view, with the file's id and the user's description of it.
pub fn read_for_ai(
    view: View,
    arguments: &Value,
    state: &Value,
    book: &mut dyn Book,
) -> Result<Value, ToolError> {
    let chat_file = crate::chat::files::ai_chat_file(
        state,
        arguments,
        Some(&crate::chat::files::CHAT_TABLE_KINDS),
    )?;
    let source_file = get(&chat_file, "source_file")
        .map(kassiber_envelope::py_str)
        .unwrap_or_default();
    // The file is the chat's; everything else is the reader's to check.
    let passed = without_file(arguments);
    let mut payload = book.workbook(
        view,
        &source_file,
        &passed,
        crate::executor::full_access(state),
    )?;
    set(
        &mut payload,
        "file_id",
        get(&chat_file, "id").cloned().unwrap_or_else(|| s("")),
    );
    if let Some(label) = crate::chat::files::label(&chat_file) {
        set(&mut payload, "user_description", Value::Str(label));
    }
    Ok(payload)
}

fn without_file(arguments: &Value) -> Value {
    match arguments {
        Value::Dict(fields) => Value::Dict(
            fields
                .iter()
                .filter(|(key, _)| *key != Key::from("file"))
                .cloned()
                .collect(),
        ),
        _ => Value::Dict(Vec::new()),
    }
}

/// Separate from View so no reader can select an apply via its arguments.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    WalletsPlan,
    WalletsApply,
    ReferencePlan,
    ReferenceApply,
}

pub fn action_for_ai(
    action: Action,
    arguments: &Value,
    state: &Value,
    book: &mut dyn Book,
    local_preview: bool,
) -> Result<Value, ToolError> {
    let file = crate::chat::files::ai_chat_file(
        state,
        arguments,
        Some(&crate::chat::files::CHAT_TABLE_KINDS),
    )?;
    let path = get(&file, "source_file")
        .map(kassiber_envelope::py_str)
        .unwrap_or_default();
    let mut passed = without_file(arguments);
    if local_preview {
        if let Value::Dict(fields) = &mut passed {
            fields.retain(|(key, _)| {
                ![
                    "expected_input_version",
                    "expected_content_sha256",
                    "plan_digest",
                ]
                .iter()
                .any(|name| *key == Key::from(*name))
            });
        }
    }
    let mut result = book.workbook_action(
        action,
        &path,
        &passed,
        local_preview || crate::executor::full_access(state),
    )?;
    set(
        &mut result,
        "file_id",
        get(&file, "id").cloned().unwrap_or(Value::Null),
    );
    Ok(result)
}
