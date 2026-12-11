//! A chat can read only a file the user staged for this turn.
//! The domain reader projects its results for the provider's access.
use crate::executor::Book;
use crate::ToolError;
use kassiber_envelope::{get, s, set};
use kassiber_pyjson::{Key, Value};
/// The four readers, in the order a model uses them.
pub const TOOL_NAMES: [&str; 4] = [
    "ui.chat_files.inspect",
    "ui.chat_files.artifacts",
    "ui.chat_files.keys",
    "ui.chat_files.match",
];
/// What a tool asks of the reader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// The manifest of every sheet, or a window of one sheet's rows.
    Inspect,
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
            View::Inspect => TOOL_NAMES[0],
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
