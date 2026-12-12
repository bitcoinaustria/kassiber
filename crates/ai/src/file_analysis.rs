//! `_analyze_attached_file_for_ai` (`kassiber/daemon.py`) and
//! `core.file_analysis.redact_for_egress`: the model never chooses a file,
//! and a provider with restricted agent access sees column names, counts and
//! the column plan only.
//!
//! The analysis says `headers`, but the secret floor
//! (`redact::SENSITIVE_ARGUMENT_KEY_PARTS`) blanks every key containing
//! `header`, which is there for HTTP headers. The model's copy therefore
//! names the same facts `columns` ([`for_model`]), and a column map naming a
//! column the file lacks is answered with the file's own columns
//! ([`name_file_columns`]).

use std::sync::OnceLock;

use fancy_regex::Regex;
use kassiber_envelope::{dict, get, s, AppError};
use kassiber_pyjson::{Key, PyStr, Value};

use crate::executor::Book;
use crate::pyre;
use crate::ToolError;

/// `importers.LEDGER_ASSET_HINT_FIELDS`: what a column is denominated in.
pub const LEDGER_ASSET_HINT_FIELDS: [&str; 4] = [
    "received_header_asset",
    "sent_header_asset",
    "amount_header_asset",
    "fee_header_asset",
];

/// `WITHHELD_HEADER`.
pub const WITHHELD_HEADER: &str = "[withheld]";

/// The analysis keys the secret floor would blank, and the names the model
/// reads them under.
pub const MODEL_KEY_NAMES: [(&str, &str); 3] = [
    ("headers", "columns"),
    ("header_is_preamble", "first_row_is_preamble"),
    ("headers_withheld", "columns_withheld"),
];

/// Where the model reads what each amount column's own name says it holds:
/// the plans' `*_header_asset` hints, keyed by their amount field. They are
/// facts the importer derived, not part of a `column_map` the chat may send
/// ([`reject_chat_asset_hints`]), so they leave the plans the model copies.
pub const MODEL_COLUMN_ASSETS: &str = "column_assets";

/// The analysis step a chat cannot take the way the importer words it: its
/// reason suggests `amount_header_asset`, which [`reject_chat_asset_hints`]
/// refuses. The model reads what it can do instead.
const AMOUNT_UNITS_STEP: &str = "confirm_amount_units";
pub const CHAT_AMOUNT_UNITS_REASON: &str = "Nothing in this file says what the amounts are denominated in, and they are too large to be BTC, so this export is probably in satoshis. Importing as-is would be off by 1e8 with nothing rejected. Ask the user which unit the amounts are in. If the file has a column that names the asset, map it. A unit the file does not state cannot be set from chat: the user sets it in the desktop's import or the CLI.";

/// The importer's step for a title or preamble above the table tells the
/// user to delete lines or re-export. A chat reads the table where it is:
/// the model is told to pass `columns_row`, with the layout's suggestion.
const PREAMBLE_STEP: &str = "strip_preamble";
pub const CHAT_COLUMNS_ROW_STEP: &str = "pass_columns_row";
pub const CHAT_COLUMNS_ROW_REASON: &str = "The row read as column names is a title or preamble: it is narrower than the rows below it, so no mapping can work as read. Do not ask the user to edit the file. Call this tool again with columns_row set to the row that holds the column labels (rows above it are ignored), and with sheet if the table is on another sheet. `tables_guess` lists where the layout heuristics see tables, and `sheet_guess` and `columns_row_guess` name their first suggestion. They are guesses: look at the rows with ui_chat_files_inspect first.";

/// The importer's step for unrecognized columns, when the layout sees a
/// table somewhere else in the file.
const UNRECOGNIZED_STEP: &str = "supply_column_map";
pub const CHAT_SELECT_TABLE_STEP: &str = "select_table";
pub const CHAT_SELECT_TABLE_REASON: &str = "The columns were not recognized where the file was read, and the layout heuristics see a table elsewhere: `tables_guess` lists the tables of every sheet, and `sheet_guess` and `columns_row_guess` name the first suggestion. They are guesses: look with ui_chat_files_inspect, then call this tool again with sheet and columns_row for the table to import. If the file was read in the right place, map its columns with column_map instead.";

/// The importer's last step says to import. A chat first decides the rows
/// the layout does not take for entries.
const IMPORT_STEP: &str = "import";
pub const CHAT_NON_ENTRY_STEP: &str = "decide_non_entry_rows";
pub const CHAT_NON_ENTRY_REASON: &str = "Every entry row normalized, but some rows of the table do not look like entries (subtotals, totals, headings, balances). `non_entry_rows_guess` lists them by row, and they are left out of the counts. Look at them with ui_chat_files_inspect, then pass non_entry_rows: \"skip\" to leave them out, or \"import\" if they are real entries. Decide from the rows: a wrong guess would drop a real row.";

/// The arguments that say where the table is
/// (`kassiber_wallets::file_import::ledger::Table`).
const TABLE_FIELDS: [&str; 4] = ["sheet", "columns_row", "last_row", "non_entry_rows"];

/// Where the layout suggests reading, as a step or a blocker names it.
const GUESS_FIELDS: [(&str, &str); 2] = [
    ("sheet_guess", "sheet"),
    ("columns_row_guess", "columns_row"),
];

/// The plans a chat import result carries.
const MODEL_PLAN_KEYS: [&str; 3] = ["applied_plan", "inferred_plan", "effective_column_plan"];

/// The error code of a `column_map` naming a column the file does not have.
pub const COLUMN_NOT_IN_FILE: &str = "column_not_in_file";

/// The file's columns a [`COLUMN_NOT_IN_FILE`] error lists, and their size
/// together, so the details stay under the executor's bound.
const ERROR_COLUMNS_MAX: usize = 120;

/// `_EGRESS_DROPPED_KEYS`: per-row messages and normalized rows.
const DROPPED_KEYS: [&str; 2] = ["problems", "preview"];
/// `_EGRESS_DROPPED_SOURCE_KEYS`.
const DROPPED_SOURCE_KEYS: [&str; 2] = ["path", "filename"];
/// `_HEADERISH_LONG`.
const HEADERISH_LONG: usize = 64;

fn patterns() -> &'static [Regex; 5] {
    static PATTERNS: OnceLock<[Regex; 5]> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        [
            // `_HEADERISH_NUMBER` is used with `match`: anchored at the start.
            pyre::compile(r"^[+-]?[\d.,\s']*\d[\d.,\s']*$"),
            pyre::compile(r"\d{4}-\d{2}-\d{2}|\d{1,2}[./]\d{1,2}[./]\d{2,4}"),
            pyre::compile(r"[0-9a-fA-F]{32,}"),
            pyre::compile(r"\b[A-Z]{2}\d{2}[A-Z0-9]{10,}\b"),
            pyre::compile(r"[^@\s]+@[^@\s]+\.[A-Za-z]{2,}"),
        ]
    })
}

/// `_header_is_safe_to_disclose(value)`.
pub fn header_is_safe_to_disclose(value: &PyStr) -> bool {
    let text = pyre::lossy(value);
    let text = kassiber_pytext::strip(&text);
    if text.is_empty() {
        return true;
    }
    if text.chars().count() > HEADERISH_LONG {
        return false;
    }
    !patterns()
        .iter()
        .any(|pattern| pattern.is_match(text).unwrap_or(true))
}

fn str_of(value: &Value) -> PyStr {
    match value {
        Value::Str(text) => text.clone(),
        other => PyStr::from(kassiber_envelope::py_str(other)),
    }
}

/// `redact_headers_for_egress(headers, is_preamble=...)`: a row is a header
/// only as a whole; one data-shaped cell withholds every non-blank cell.
pub fn redact_headers_for_egress(headers: &[Value], is_preamble: bool) -> Vec<Value> {
    let cells: Vec<PyStr> = headers.iter().map(str_of).collect();
    if !is_preamble && cells.iter().all(header_is_safe_to_disclose) {
        return cells.into_iter().map(Value::Str).collect();
    }
    cells
        .into_iter()
        .map(|cell| {
            if kassiber_pytext::strip(&pyre::lossy(&cell)).is_empty() {
                Value::Str(cell)
            } else {
                s(WITHHELD_HEADER)
            }
        })
        .collect()
}

fn named(key: &Key, names: &[&str]) -> bool {
    matches!(key, Key::Str(name) if names.iter().any(|candidate| name.is(candidate)))
}

/// `os.path.splitext(filename)[1].lower() or None`.
fn extension(filename: &str) -> Value {
    let suffix = splitext(filename);
    if suffix.is_empty() {
        Value::Null
    } else {
        s(kassiber_pytext::lower(suffix))
    }
}

/// `posixpath.splitext`: the last dot after the last separator, ignoring
/// leading dots of the basename.
fn splitext(path: &str) -> &str {
    let base_start = path.rfind('/').map_or(0, |index| index + 1);
    let base = &path[base_start..];
    let Some(dot) = base.rfind('.') else {
        return "";
    };
    if base[..dot].chars().all(|c| c == '.') {
        return "";
    }
    &base[dot..]
}

fn safe_column(value: &Value, is_preamble: bool) -> Value {
    match value {
        Value::Str(text) if is_preamble || !header_is_safe_to_disclose(text) => s(WITHHELD_HEADER),
        other => other.clone(),
    }
}

/// `redact_for_egress(analysis)`: column names and counts survive; every cell
/// value, the local path and the file name do not.
pub fn redact_for_egress(analysis: &Value) -> Value {
    let Value::Dict(pairs) = analysis else {
        return analysis.clone();
    };
    let mut safe: Vec<(Key, Value)> = pairs
        .iter()
        .filter(|(key, _)| !named(key, &DROPPED_KEYS))
        .cloned()
        .collect();
    let is_preamble = get(analysis, "header_is_preamble").is_some_and(kassiber_envelope::truthy);
    for (key, value) in safe.iter_mut() {
        if *key == Key::from("source") {
            if let Value::Dict(source) = &*value {
                let filename = match get(&Value::Dict(source.clone()), "filename") {
                    Some(name) if kassiber_envelope::truthy(name) => {
                        kassiber_envelope::py_str(name)
                    }
                    _ => String::new(),
                };
                let mut kept: Vec<(Key, Value)> = source
                    .iter()
                    .filter(|(key, _)| !named(key, &DROPPED_SOURCE_KEYS))
                    .cloned()
                    .collect();
                let suffix = extension(&filename);
                match kept
                    .iter_mut()
                    .find(|(key, _)| *key == Key::from("extension"))
                {
                    Some((_, slot)) => *slot = suffix,
                    None => kept.push((Key::from("extension"), suffix)),
                }
                *value = Value::Dict(kept);
            }
        }
    }
    let mut withheld = None;
    for (key, value) in safe.iter_mut() {
        if *key == Key::from("headers") {
            if let Value::List(headers) = &*value {
                let headers = redact_headers_for_egress(headers, is_preamble);
                withheld = Some(
                    headers
                        .iter()
                        .filter(|header| **header == s(WITHHELD_HEADER))
                        .count(),
                );
                *value = Value::List(headers);
            }
        }
    }
    if let Some(count) = withheld {
        put(&mut safe, "headers_withheld", Value::from(count));
    }
    for (key, value) in safe.iter_mut() {
        if named(key, &["inferred_plan", "applied_plan"]) {
            if let Value::Dict(plan) = &*value {
                *value = Value::Dict(
                    plan.iter()
                        .map(|(field, column)| (field.clone(), safe_column(column, is_preamble)))
                        .collect(),
                );
            }
        }
    }
    for (key, value) in safe.iter_mut() {
        if *key == Key::from("detected") {
            if let Value::List(entries) = &*value {
                *value = Value::List(
                    entries
                        .iter()
                        .map(|entry| match entry {
                            Value::Dict(fields) => {
                                let column = match get(entry, "column") {
                                    Some(column) if kassiber_envelope::truthy(column) => {
                                        str_of(column)
                                    }
                                    _ => PyStr::new(),
                                };
                                let shown = if !is_preamble && header_is_safe_to_disclose(&column) {
                                    get(entry, "column").cloned().unwrap_or(Value::Null)
                                } else {
                                    s(WITHHELD_HEADER)
                                };
                                let mut fields = fields.clone();
                                match fields
                                    .iter_mut()
                                    .find(|(key, _)| *key == Key::from("column"))
                                {
                                    Some((_, slot)) => *slot = shown,
                                    None => fields.push((Key::from("column"), shown)),
                                }
                                Value::Dict(fields)
                            }
                            other => other.clone(),
                        })
                        .collect(),
                );
            }
        }
    }
    let mut safe = Value::Dict(safe);
    withhold_sheet_names(&mut safe);
    let Value::Dict(mut safe) = safe else {
        unreachable!("a dict above")
    };
    if let Some(problems) = get(analysis, "problems") {
        let count = match problems {
            Value::List(items) => items.len(),
            Value::Dict(items) => items.len(),
            _ => 0,
        };
        put(&mut safe, "problem_rows", Value::from(count));
    }
    put(&mut safe, "cell_values_withheld", Value::Bool(true));
    Value::Dict(safe)
}

/// A sheet's name is text from the file. A restricted provider reads sheets
/// by number, as in the workbook views: `sheet_name` leaves the table that
/// was read (`table`) and the tables the layout found (`tables_guess`), and
/// `sheet_name_withheld` says so.
pub(crate) fn withhold_sheet_names(payload: &mut Value) {
    fn withhold(entry: &mut Value) {
        let Value::Dict(fields) = entry else {
            return;
        };
        let before = fields.len();
        fields.retain(|(key, value)| *key != Key::from("sheet_name") || *value == Value::Null);
        if fields.len() < before {
            fields.push((Key::from("sheet_name_withheld"), Value::Bool(true)));
        }
    }
    let Value::Dict(pairs) = payload else {
        return;
    };
    for (key, value) in pairs.iter_mut() {
        if *key == Key::from("table") {
            withhold(value);
        } else if *key == Key::from("tables_guess") {
            if let Value::List(tables) = value {
                tables.iter_mut().for_each(withhold);
            }
        }
    }
}

/// The analysis step as a chat can take it. The importer words three steps
/// for a person at the CLI or the desktop: the amount unit (its reason
/// suggests a hint the chat refuses), a title above the table (delete the
/// lines) and unrecognized columns (when the layout sees the table
/// elsewhere). And before the last step, importing, a chat decides the rows
/// that are not entries. Every other step is the importer's.
fn chat_step(step: Value, guess: Option<&Value>, undecided: bool) -> Value {
    if get(&step, "reason").is_none() {
        return step;
    }
    let action = get(&step, "action").map(kassiber_envelope::py_str);
    let (action, reason, located) = match action.as_deref() {
        Some(AMOUNT_UNITS_STEP) => (AMOUNT_UNITS_STEP, CHAT_AMOUNT_UNITS_REASON, false),
        Some(PREAMBLE_STEP) => (CHAT_COLUMNS_ROW_STEP, CHAT_COLUMNS_ROW_REASON, true),
        Some(UNRECOGNIZED_STEP) if guess.is_some() => {
            (CHAT_SELECT_TABLE_STEP, CHAT_SELECT_TABLE_REASON, true)
        }
        Some(IMPORT_STEP) if undecided => (CHAT_NON_ENTRY_STEP, CHAT_NON_ENTRY_REASON, false),
        _ => return step,
    };
    let mut step = step;
    kassiber_envelope::set(&mut step, "action", s(action));
    kassiber_envelope::set(&mut step, "reason", s(reason));
    if located {
        for (field, key) in GUESS_FIELDS {
            if let Some(value) = guess.and_then(|guess| get(guess, key)) {
                kassiber_envelope::set(&mut step, field, value.clone());
            }
        }
    }
    step
}

fn put(pairs: &mut Vec<(Key, Value)>, key: &str, value: Value) {
    match pairs.iter_mut().find(|(name, _)| *name == Key::from(key)) {
        Some((_, slot)) => *slot = value,
        None => pairs.push((Key::from(key), value)),
    }
}

/// A column plan without its `*_header_asset` hints, and those hints keyed
/// by their amount field (`amount_header_asset` → `amount`).
fn split_asset_hints(plan: &[(Key, Value)]) -> (Value, Vec<(Key, Value)>) {
    let mut kept = Vec::with_capacity(plan.len());
    let mut hints = Vec::new();
    for (key, value) in plan {
        match LEDGER_ASSET_HINT_FIELDS
            .iter()
            .find(|hint| *key == Key::from(**hint))
        {
            Some(hint) => hints.push((
                Key::from(hint.trim_end_matches("_header_asset")),
                value.clone(),
            )),
            None => kept.push((key.clone(), value.clone())),
        }
    }
    (Value::Dict(kept), hints)
}

/// The model's copy of an analysis or an import plan, after the access
/// projection: the keys the secret floor would blank get the names the model
/// can read ([`MODEL_KEY_NAMES`]), and each column plan loses its
/// `*_header_asset` hints to [`MODEL_COLUMN_ASSETS`], so a plan the model
/// copies into `column_map` is one the chat accepts. An analysis' next step
/// is worded for what a chat can do ([`chat_step`]). Values are untouched:
/// what a restricted provider may not see was withheld before this.
pub fn for_model(payload: Value) -> Value {
    let Value::Dict(pairs) = payload else {
        return payload;
    };
    let mut shown: Vec<(Key, Value)> = Vec::with_capacity(pairs.len() + 1);
    let mut hints: Vec<(&str, Vec<(Key, Value)>)> = Vec::new();
    let found = |name: &str| {
        pairs
            .iter()
            .find(|(key, _)| *key == Key::from(name))
            .map(|(_, value)| value.clone())
    };
    let guess = found("table_guess");
    // Rows that are not entries, and no word from the caller about them.
    let undecided = found("non_entry_rows_guess")
        .is_some_and(|rows| matches!(get(&rows, "decision"), None | Some(Value::Null)));
    for (key, value) in pairs {
        if let Some((_, name)) = MODEL_KEY_NAMES
            .iter()
            .find(|(from, _)| key == Key::from(*from))
        {
            put(&mut shown, name, value);
            continue;
        }
        if key == Key::from("next_step") {
            shown.push((key, chat_step(value, guess.as_ref(), undecided)));
            continue;
        }
        let plan = MODEL_PLAN_KEYS.iter().find(|plan| key == Key::from(**plan));
        match (plan, &value) {
            (Some(plan), Value::Dict(fields)) => {
                let (copied, found) = split_asset_hints(fields);
                if !fields.is_empty() {
                    hints.push((*plan, found));
                }
                shown.push((key, copied));
            }
            _ => shown.push((key, value)),
        }
    }
    // The plan in effect states the assets: the applied one over the inferred.
    let stated = MODEL_PLAN_KEYS.iter().find_map(|plan| {
        hints
            .iter()
            .position(|(name, _)| name == plan)
            .map(|index| hints.swap_remove(index).1)
    });
    if let Some(stated) = stated {
        put(&mut shown, MODEL_COLUMN_ASSETS, Value::Dict(stated));
    }
    Value::Dict(shown)
}

/// The file's column names for a restricted provider, by the rule its
/// analysis follows: a fresh analysis without a column map says whether the
/// first row is a preamble, and [`redact_for_egress`] withholds from it.
/// Everything is withheld when the file cannot be analyzed.
fn disclosed_columns(
    headers: &[Value],
    book: &mut dyn Book,
    source_file: &str,
    arguments: &Value,
) -> Vec<Value> {
    // The same table the failed call read: its row of labels, not the
    // file's first row.
    let mut plain = vec![("sample_rows", Value::from(0))];
    for field in TABLE_FIELDS {
        if let Some(value) = get(arguments, field) {
            plain.push((field, value.clone()));
        }
    }
    let plain = dict(plain);
    let analyzed = book
        .analyze_file(source_file, &plain)
        .map(|analysis| redact_for_egress(&analysis));
    match analyzed.as_ref().map(|analysis| get(analysis, "headers")) {
        Ok(Some(Value::List(columns))) => columns.clone(),
        _ => redact_headers_for_egress(headers, true),
    }
}

/// A `column_map` naming a column the file does not have, as the model reads
/// it. The importer's refusal carries the file's columns in `details`, which
/// the model's copy of a `validation` error drops; the model would guess the
/// next name. Under its own code ([`COLUMN_NOT_IN_FILE`], whose details the
/// executor passes on) the error lists the columns to copy from, withheld
/// for a restricted provider exactly as its analysis withholds them. Any
/// other error is returned as it came. The hint names no column: a failure
/// record keeps hints, never these details.
pub(crate) fn name_file_columns(
    error: ToolError,
    state: &Value,
    book: &mut dyn Book,
    source_file: &str,
    arguments: &Value,
) -> ToolError {
    let ToolError::App(error) = error else {
        return error;
    };
    let headers = match error.details.as_ref().map(|details| {
        (
            get(details, "headers"),
            get(details, "field"),
            get(details, "column"),
        )
    }) {
        Some((Some(Value::List(headers)), Some(_), Some(_))) if error.code == "validation" => {
            headers.clone()
        }
        _ => return ToolError::App(error),
    };
    let details = error.details.as_ref().expect("matched above");
    let columns = if crate::executor::full_access(state) {
        headers
            .iter()
            .map(|header| Value::Str(str_of(header)))
            .collect()
    } else {
        disclosed_columns(&headers, book, source_file, arguments)
    };
    let withheld = columns
        .iter()
        .filter(|column| **column == s(WITHHELD_HEADER))
        .count();
    let details_for = |n: usize| {
        let mut shown = vec![
            (
                "field",
                get(details, "field").cloned().unwrap_or(Value::Null),
            ),
            (
                "column",
                get(details, "column").cloned().unwrap_or(Value::Null),
            ),
            ("columns", Value::List(columns[..n].to_vec())),
        ];
        if withheld > 0 {
            shown.push(("columns_withheld", Value::from(withheld)));
        }
        if n < columns.len() {
            shown.push(("columns_truncated", Value::Bool(true)));
        }
        dict(shown)
    };
    // Size the actual model copy, including JSON escapes and truncation metadata.
    let mut high = columns.len().min(ERROR_COLUMNS_MAX);
    if crate::executor::bounded_details(details_for(high)).is_none() {
        let mut low = 0;
        while low < high {
            let mid = (low + high).div_ceil(2);
            if crate::executor::bounded_details(details_for(mid)).is_some() {
                low = mid;
            } else {
                high = mid - 1;
            }
        }
    }
    let hint = if withheld > 0 {
        "This file's first row is withheld from this provider: it is not a row of column names, or holds values. Do not guess a name; ask the user what the columns are called."
    } else {
        "`details.columns` lists this file's columns. Copy one exactly as written there (same spelling, case, spaces and punctuation); do not translate, shorten or guess a name. If no column holds this value, leave the field out or ask the user."
    };
    ToolError::App(
        AppError::new(COLUMN_NOT_IN_FILE, error.message.clone())
            .with_hint(hint)
            .with_details(details_for(high)),
    )
}

/// `_column_map_arg(args)`: an explicit generic-ledger column plan, shaped
/// against the file's real headers later by the importer.
pub(crate) fn column_map_arg(arguments: &Value) -> Result<Option<&Value>, ToolError> {
    match get(arguments, "column_map") {
        None | Some(Value::Null) => Ok(None),
        Some(map @ Value::Dict(_)) => Ok(Some(map)),
        Some(_) => Err(AppError::new("validation", "column_map must be an object")
            .with_hint("Map ledger fields to this file's column names.")
            .into()),
    }
}

/// `_reject_chat_asset_hints(column_map)`: the model may name columns, not
/// declare what a column is denominated in.
pub(crate) fn reject_chat_asset_hints(column_map: Option<&Value>) -> Result<(), ToolError> {
    let Some(Value::Dict(fields)) = column_map else {
        return Ok(());
    };
    let mut smuggled: Vec<&'static str> = LEDGER_ASSET_HINT_FIELDS
        .iter()
        .copied()
        .filter(|hint| fields.iter().any(|(key, _)| *key == Key::from(*hint)))
        .collect();
    smuggled.sort_unstable();
    if smuggled.is_empty() {
        return Ok(());
    }
    Err(AppError::new("validation", "Asset hints cannot be set from chat")
        .with_hint("Map the columns only. If a numeric column does not say which asset it holds, ask the user which rail it is instead of declaring one.")
        .with_details(dict([(
            "rejected_fields",
            Value::List(smuggled.into_iter().map(s).collect()),
        )]))
        .into())
}

/// `_analyze_attached_file_for_ai(runtime, arguments)`.
pub fn analyze_attached_file(
    arguments: &Value,
    state: &Value,
    book: &mut dyn Book,
) -> Result<Value, ToolError> {
    // The file by the id the turn's note gave it (#693); never a path.
    let chat_file = crate::chat::files::ai_chat_file(
        state,
        arguments,
        Some(&crate::chat::files::CHAT_TABLE_KINDS),
    )?;
    let source_file = get(&chat_file, "source_file")
        .map(kassiber_envelope::py_str)
        .unwrap_or_default();
    reject_chat_asset_hints(column_map_arg(arguments)?)?;
    let mut analysis = match book.analyze_file(&source_file, arguments) {
        Ok(analysis) => analysis,
        Err(error) => {
            return Err(name_file_columns(
                error,
                state,
                book,
                &source_file,
                arguments,
            ))
        }
    };
    if let Some(label) = crate::chat::files::label(&chat_file) {
        kassiber_envelope::set(&mut analysis, "user_description", Value::Str(label));
    }
    if !crate::executor::full_access(state) {
        return Ok(for_model(redact_for_egress(&analysis)));
    }
    // The local path is never useful to the model and is an exfiltration hint.
    let source = match get(&analysis, "source") {
        Some(Value::Dict(fields)) => Value::Dict(
            fields
                .iter()
                .filter(|(key, _)| *key != Key::from("path"))
                .cloned()
                .collect(),
        ),
        // `analysis.get("source", {}).items()`.
        None => Value::Dict(Vec::new()),
        Some(_) => return Err(ToolError::Unexpected),
    };
    kassiber_envelope::set(&mut analysis, "source", source);
    Ok(for_model(analysis))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::executor::{denial_for, model_copy, Maintenance};
    use crate::redact::floor_blanked_keys;

    /// What `kassiber wallets analyze-file` answers for a small German
    /// export (run against the real analyzer; the daemon's tests do that on
    /// every run).
    const ANALYSIS: &str = r#"{"source": {"path": "/staged/export.csv", "filename": "export.csv", "kind": "delimited", "size_bytes": 112, "delimiter": ","}, "route": "generic_ledger", "supported": true, "template": false, "headers": ["Datum", "Typ", "Betrag (BTC)", "Gebuehr", "Notiz", "Auth Code"], "inferred_plan": {"date": "Datum", "type": "Typ", "direction": null, "received": null, "sent": null, "amount": null, "received_asset": null, "sent_asset": null, "asset": null, "fee": "Gebuehr", "fee_asset": null, "fiat_currency": null, "fiat_value": null, "fiat_rate": null, "note": "Notiz", "txid": null, "counterparty": null, "payment_hash": null, "payment_hash_source": null, "swap_refund_funding_txid": null, "swap_refund_funding_vout": null, "received_header_asset": null, "sent_header_asset": null, "amount_header_asset": null, "fee_header_asset": null}, "inferred_confident": false, "detected": [{"column": "Datum", "field": "date"}, {"column": "Typ", "field": "type"}], "applied_plan": {"type_map": {"kauf": "Buy"}, "date": "Datum", "type": "Typ", "amount": "Betrag (BTC)", "fee": "Gebuehr", "received_header_asset": null, "sent_header_asset": null, "amount_header_asset": "BTC", "fee_header_asset": null}, "confident": true, "rows_read": 2, "mapped": 2, "errors": 0, "problems": [], "preview": [{"occurred_at": "2025-01-02", "direction": "inbound", "asset": "BTC", "amount": "0.01", "fee": "0.0001", "kind": "buy", "fiat_currency": null, "fiat_value": null, "description": "a"}], "truncated": false, "row_kinds_from_amount_sign": false, "amount_units_unconfirmed": false, "sends_with_fee": 0, "fee_convention_needed": false, "fee_column_unmapped": false, "header_is_preamble": false, "next_step": {"action": "import", "reason": "Every row normalized."}}"#;

    fn analysis() -> Value {
        kassiber_pytext::loads(ANALYSIS).unwrap()
    }

    /// A book that analyzes like the importer: a mapped column the file
    /// lacks is its `validation` error with the headers in `details`.
    struct Analyzer {
        analysis: Value,
        calls: usize,
    }

    impl Analyzer {
        fn new(analysis: Value) -> Self {
            Analyzer { analysis, calls: 0 }
        }
    }

    impl Book for Analyzer {
        fn database_in_scope(&mut self, _: &str) -> Result<bool, ToolError> {
            Ok(true)
        }
        fn context(&mut self) -> Result<(Value, Value), ToolError> {
            Ok((s("w"), s("p")))
        }
        fn maintain_for_read(&mut self, _: bool) -> Result<Maintenance, ToolError> {
            unreachable!()
        }
        fn read(&mut self, _: &str, _: &Value, _: &'static str) -> Result<Value, ToolError> {
            unreachable!()
        }
        fn analyze_file(&mut self, source: &str, arguments: &Value) -> Result<Value, ToolError> {
            assert_eq!(source, "/staged/export.csv");
            self.calls += 1;
            let headers = get(&self.analysis, "headers").cloned().unwrap();
            let Value::List(known) = &headers else {
                unreachable!()
            };
            if let Some(Value::Dict(map)) = get(arguments, "column_map") {
                for (field, column) in map {
                    if matches!(column, Value::Str(_)) && !known.contains(column) {
                        let Key::Str(field) = field else {
                            unreachable!()
                        };
                        return Err(AppError::new(
                            "validation",
                            format!(
                                "column_map.{} names a column that is not in this file",
                                pyre::lossy(field)
                            ),
                        )
                        .with_hint("Use one of the file's own header values.")
                        .with_details(dict([
                            ("field", Value::Str(field.clone())),
                            ("column", column.clone()),
                            ("headers", headers),
                        ]))
                        .into());
                    }
                }
            }
            Ok(self.analysis.clone())
        }
    }

    fn state(full_access: bool) -> Value {
        dict([
            ("provider_full_access", Value::Bool(full_access)),
            (
                "chat_files",
                Value::List(vec![dict([
                    ("id", s("file-1")),
                    ("source_file", s("/staged/export.csv")),
                    ("filename", s("export.csv")),
                    ("kind", s("delimited")),
                ])]),
            ),
        ])
    }

    /// The result as the read executor wraps it, in the model's bytes.
    fn models_copy(payload: Value) -> Value {
        let result = dict([
            ("ok", Value::Bool(true)),
            (
                "envelope",
                kassiber_envelope::success("ui.wallets.analyze_file", payload),
            ),
        ]);
        let copy = model_copy(&result);
        assert!(!copy.contains("<redacted>"), "{copy}");
        let copy = kassiber_pytext::loads(&copy).unwrap();
        get(get(&copy, "envelope").unwrap(), "data")
            .unwrap()
            .clone()
    }

    /// The bug: the analysis reached the model with `headers`,
    /// `header_is_preamble` and the plans' `*_header_asset` keys blanked by
    /// the secret floor, in every access mode.
    #[test]
    fn the_models_copy_names_the_files_columns() {
        // What the floor does to the importer's own keys.
        let blanked = floor_blanked_keys(&analysis());
        assert!(blanked.contains(&"headers".to_owned()), "{blanked:?}");
        assert!(blanked.contains(&"header_is_preamble".to_owned()));
        assert!(blanked.contains(&"inferred_plan.amount_header_asset".to_owned()));
        for full_access in [true, false] {
            let mut book = Analyzer::new(analysis());
            let payload = analyze_attached_file(
                &dict([("file", s("file-1"))]),
                &state(full_access),
                &mut book,
            )
            .unwrap();
            assert_eq!(floor_blanked_keys(&payload), Vec::<String>::new());
            let shown = models_copy(payload);
            assert_eq!(
                get(&shown, "columns"),
                Some(
                    &kassiber_pytext::loads(
                        r#"["Datum", "Typ", "Betrag (BTC)", "Gebuehr", "Notiz", "Auth Code"]"#
                    )
                    .unwrap()
                ),
                "full_access={full_access}"
            );
            assert_eq!(
                get(&shown, "first_row_is_preamble"),
                Some(&Value::Bool(false))
            );
            // What the amount column's own name states, outside the plans.
            assert_eq!(
                get(&shown, MODEL_COLUMN_ASSETS),
                Some(
                    &kassiber_pytext::loads(
                        r#"{"amount": "BTC", "fee": null, "received": null, "sent": null}"#
                    )
                    .unwrap()
                )
            );
            for old in ["headers", "header_is_preamble", "headers_withheld"] {
                assert_eq!(get(&shown, old), None, "{old}");
            }
            assert_eq!(get(&shown, "source").and_then(|s| get(s, "path")), None);
            assert_eq!(
                get(&shown, "columns_withheld"),
                (!full_access).then_some(&Value::from(0))
            );
        }
    }

    /// A plan the model copies from the result into `column_map` is one the
    /// chat accepts: no asset hint rides along.
    #[test]
    fn a_plan_the_model_echoes_is_accepted() {
        let mut book = Analyzer::new(analysis());
        let payload = analyze_attached_file(&dict::<&str>([]), &state(true), &mut book).unwrap();
        let shown = models_copy(payload);
        for plan in ["inferred_plan", "applied_plan"] {
            let echoed = dict([("column_map", get(&shown, plan).unwrap().clone())]);
            reject_chat_asset_hints(column_map_arg(&echoed).unwrap()).unwrap();
            analyze_attached_file(&echoed, &state(true), &mut book)
                .unwrap_or_else(|error| panic!("{plan}: {error:?}"));
        }
        // The plan as the importer wrote it is refused: that is why the
        // hints leave it.
        let raw = dict([(
            "column_map",
            get(&analysis(), "inferred_plan").unwrap().clone(),
        )]);
        assert!(reject_chat_asset_hints(column_map_arg(&raw).unwrap()).is_err());
    }

    /// A restricted provider keeps today's withholding under the new names.
    #[test]
    fn a_restricted_provider_reads_withheld_columns_under_the_new_names() {
        let mut preamble = analysis();
        kassiber_envelope::set(&mut preamble, "header_is_preamble", Value::Bool(true));
        let mut book = Analyzer::new(preamble);
        let payload = analyze_attached_file(&dict::<&str>([]), &state(false), &mut book).unwrap();
        let shown = models_copy(payload);
        assert_eq!(
            get(&shown, "columns"),
            Some(&Value::List(vec![s(WITHHELD_HEADER); 6]))
        );
        assert_eq!(get(&shown, "columns_withheld"), Some(&Value::from(6)));
        assert_eq!(
            get(&shown, "first_row_is_preamble"),
            Some(&Value::Bool(true))
        );
        assert_eq!(
            get(&shown, "cell_values_withheld"),
            Some(&Value::Bool(true))
        );
        assert_eq!(get(&shown, "preview"), None);
        // A data-shaped first row withholds every cell, as before.
        let mut data = analysis();
        kassiber_envelope::set(
            &mut data,
            "headers",
            Value::List(vec![s("2025-01-02"), s("Max Mustermann")]),
        );
        let mut book = Analyzer::new(data);
        let payload = analyze_attached_file(&dict::<&str>([]), &state(false), &mut book).unwrap();
        let text = format!("{payload:?}");
        assert!(!text.contains("Mustermann") && !text.contains("2025-01-02"));
        assert_eq!(get(&payload, "columns_withheld"), Some(&Value::from(2)));
    }

    fn wrong_column() -> Value {
        dict([(
            "column_map",
            dict([("date", s("Datum")), ("amount", s("Betrag"))]),
        )])
    }

    /// The bug: six guessed column maps, each answered `validation` without
    /// the file's columns. The model's copy of the error now lists them.
    #[test]
    fn a_column_the_file_lacks_is_answered_with_the_files_columns() {
        let mut book = Analyzer::new(analysis());
        let error = analyze_attached_file(&wrong_column(), &state(true), &mut book).unwrap_err();
        let denial = denial_for(error, Some("ui.wallets.analyze_file"));
        let copy = kassiber_pytext::loads(&model_copy(&denial)).unwrap();
        assert_eq!(get(&copy, "reason"), Some(&s(COLUMN_NOT_IN_FILE)));
        assert_eq!(
            get(&copy, "message"),
            Some(&s(
                "column_map.amount names a column that is not in this file"
            ))
        );
        let details = get(&copy, "details").expect("the columns reach the model");
        assert_eq!(
            get(details, "columns"),
            get(&analysis(), "headers"),
            "{copy:?}"
        );
        assert_eq!(get(details, "field"), Some(&s("amount")));
        assert_eq!(get(details, "column"), Some(&s("Betrag")));
        assert_eq!(floor_blanked_keys(&denial), Vec::<String>::new());
        // The hint tells the model to copy a name, and names none: failure
        // records keep hints.
        let hint = kassiber_envelope::py_str(get(&copy, "hint").unwrap());
        assert!(hint.contains("Copy one exactly"), "{hint}");
        assert!(
            !hint.contains("Betrag") && !hint.contains("Datum"),
            "{hint}"
        );
        // One analysis ran: a full-access provider's columns are the error's.
        assert_eq!(book.calls, 1);
    }

    #[test]
    fn a_restricted_provider_gets_the_columns_its_analysis_would_show() {
        // A real header row is disclosed, as in the analysis.
        let mut book = Analyzer::new(analysis());
        let error = analyze_attached_file(&wrong_column(), &state(false), &mut book).unwrap_err();
        let ToolError::App(error) = error else {
            panic!()
        };
        assert_eq!(error.code, COLUMN_NOT_IN_FILE);
        let details = error.details.as_ref().unwrap();
        assert_eq!(get(details, "columns"), get(&analysis(), "headers"));
        assert_eq!(get(details, "columns_withheld"), None);
        // A preamble row is withheld, and the model is told to ask.
        let mut preamble = analysis();
        kassiber_envelope::set(&mut preamble, "header_is_preamble", Value::Bool(true));
        let mut book = Analyzer::new(preamble);
        let error = analyze_attached_file(&wrong_column(), &state(false), &mut book).unwrap_err();
        let ToolError::App(error) = error else {
            panic!()
        };
        let details = error.details.as_ref().unwrap();
        assert_eq!(
            get(details, "columns"),
            Some(&Value::List(vec![s(WITHHELD_HEADER); 6]))
        );
        assert_eq!(get(details, "columns_withheld"), Some(&Value::from(6)));
        assert!(error.hint.as_deref().unwrap().contains("ask the user"));
        assert!(!format!("{error:?}").contains("Datum"));
    }

    #[test]
    fn other_errors_pass_unchanged_and_long_column_lists_are_cut() {
        let mut book = Analyzer::new(analysis());
        let plain = ToolError::App(
            AppError::new(
                "validation",
                "column_map maps one column to two different fields",
            )
            .with_details(dict([("column", s("Datum"))])),
        );
        let ToolError::App(kept) =
            name_file_columns(plain, &state(true), &mut book, "/x", &Value::Null)
        else {
            panic!()
        };
        assert_eq!(kept.code, "validation");
        assert!(matches!(
            name_file_columns(ToolError::Busy, &state(true), &mut book, "/x", &Value::Null),
            ToolError::Busy
        ));
        // A very wide file: the list stays under the executor's details bound.
        let wide: Vec<Value> = (0..300).map(|n| s(format!("Column {n}"))).collect();
        let error = ToolError::App(AppError::new("validation", "m").with_details(dict([
            ("field", s("amount")),
            ("column", s("Qty")),
            ("headers", Value::List(wide)),
        ])));
        let denial = denial_for(
            name_file_columns(error, &state(true), &mut book, "/x", &Value::Null),
            None,
        );
        let details = get(&denial, "details").expect("under the bound");
        let Some(Value::List(listed)) = get(details, "columns") else {
            panic!()
        };
        assert_eq!(listed.len(), ERROR_COLUMNS_MAX);
        let headers = (0..40)
            .map(|i| s(format!("{i}{}", "ä".repeat(60))))
            .collect();
        let error = AppError::new("validation", "m").with_details(dict([
            ("field", s("amount")),
            ("column", s("Qty")),
            ("headers", Value::List(headers)),
        ]));
        let denial = denial_for(
            name_file_columns(
                ToolError::App(error),
                &state(true),
                &mut book,
                "/x",
                &Value::Null,
            ),
            None,
        );
        let details = get(&denial, "details").unwrap();
        assert!(
            matches!(get(details, "columns"), Some(Value::List(names)) if (1..40).contains(&names.len()))
        );
        assert_eq!(get(details, "columns_truncated"), Some(&Value::Bool(true)));
    }

    /// The names this module gives the model, and the ones it copies
    /// through, must not be names the secret floor blanks.
    #[test]
    fn model_facing_names_pass_the_secret_floor() {
        use crate::redact::argument_key_is_sensitive;
        let mut names: Vec<&str> = MODEL_KEY_NAMES.iter().map(|(_, to)| *to).collect();
        names.extend([
            MODEL_COLUMN_ASSETS,
            "columns_truncated",
            "cell_values_withheld",
            "problem_rows",
            "user_description",
            // Where the table is, and what the layout says about it.
            "sheet",
            "columns_row",
            "last_row",
            "non_entry_rows",
            "table",
            "selected",
            "sheet_name",
            "sheet_name_withheld",
            "non_entry_rows_guess",
            "decision",
            "classes",
            "tables_guess",
            "tables_truncated",
            "table_guess",
            "ledger_columns",
            "data_rows",
            "range",
            "basis",
        ]);
        names.extend(GUESS_FIELDS.iter().map(|(field, _)| *field));
        names.extend(MODEL_PLAN_KEYS);
        for name in names {
            assert!(
                !argument_key_is_sensitive(&PyStr::from(name)),
                "{name} would reach the model as <redacted>"
            );
        }
        // And the names they replace are blanked, which is why they exist.
        for (from, _) in MODEL_KEY_NAMES {
            assert!(argument_key_is_sensitive(&PyStr::from(from)), "{from}");
        }
        for hint in LEDGER_ASSET_HINT_FIELDS {
            assert!(argument_key_is_sensitive(&PyStr::from(hint)), "{hint}");
        }
    }

    #[test]
    fn a_result_without_plans_keeps_its_shape() {
        let document = dict([
            ("route", s("document_import")),
            ("supported", Value::Bool(true)),
        ]);
        assert_eq!(for_model(document.clone()), document);
        assert_eq!(for_model(Value::Null), Value::Null);
        // An empty applied plan is not the plan in effect.
        let shown = for_model(dict([
            (
                "inferred_plan",
                dict([("amount", s("Qty")), ("amount_header_asset", s("BTC"))]),
            ),
            ("applied_plan", Value::Dict(Vec::new())),
        ]));
        assert_eq!(
            get(&shown, MODEL_COLUMN_ASSETS),
            Some(&dict([("amount", s("BTC"))]))
        );
        assert_eq!(
            get(&shown, "inferred_plan"),
            Some(&dict([("amount", s("Qty"))]))
        );
    }

    /// The analysis of a workbook whose table is elsewhere, as the importer
    /// writes it for a chat (`analysis::analyze_table`).
    fn layout(action: &str, extra: &str) -> Value {
        kassiber_pytext::loads(&format!(
            r#"{{"header_is_preamble": false, "headers": ["Datum", "Typ"],
            "next_step": {{"action": "{action}", "reason": "The importer's own words."}},
            "tables_guess": [{{"sheet": 2, "sheet_name": "Buchungen Mustermann", "range": "A3:D8",
                "columns_row": 3, "data_rows": 3, "ledger_columns": true}}]{extra}}}"#
        ))
        .unwrap()
    }

    /// A title above the table and a table on another sheet are not dead
    /// ends in chat: the step tells the model which argument to pass and
    /// carries the layout's suggestion, marked as a guess.
    #[test]
    fn a_table_elsewhere_in_the_file_is_a_step_the_chat_can_take() {
        let guess = r#", "table_guess": {"sheet": 2, "columns_row": 3, "basis": "ledger_columns"}"#;
        let step = |analysis: Value| get(&for_model(analysis), "next_step").unwrap().clone();
        let text = |step: &Value, key: &str| kassiber_envelope::py_str(get(step, key).unwrap());
        let titled = step(layout(PREAMBLE_STEP, guess));
        assert_eq!(text(&titled, "action"), CHAT_COLUMNS_ROW_STEP);
        assert_eq!(text(&titled, "reason"), CHAT_COLUMNS_ROW_REASON);
        assert_eq!(get(&titled, "sheet_guess"), Some(&Value::from(2)));
        assert_eq!(get(&titled, "columns_row_guess"), Some(&Value::from(3)));
        for dead_end in ["Delete", "re-export", "remove"] {
            assert!(!CHAT_COLUMNS_ROW_REASON.contains(dead_end), "{dead_end}");
        }
        assert!(CHAT_COLUMNS_ROW_REASON.contains("Do not ask the user to edit the file"));
        assert!(CHAT_COLUMNS_ROW_REASON.contains("They are guesses"));
        // Without a suggestion the step still names the argument.
        let bare = step(layout(PREAMBLE_STEP, ""));
        assert_eq!(text(&bare, "action"), CHAT_COLUMNS_ROW_STEP);
        assert_eq!(get(&bare, "columns_row_guess"), None);
        // Unrecognized columns: another table only when the layout sees one.
        let elsewhere = step(layout(UNRECOGNIZED_STEP, guess));
        assert_eq!(text(&elsewhere, "action"), CHAT_SELECT_TABLE_STEP);
        assert_eq!(text(&elsewhere, "reason"), CHAT_SELECT_TABLE_REASON);
        assert_eq!(get(&elsewhere, "sheet_guess"), Some(&Value::from(2)));
        let here = step(layout(UNRECOGNIZED_STEP, ""));
        assert_eq!(text(&here, "action"), UNRECOGNIZED_STEP);
        assert_eq!(text(&here, "reason"), "The importer's own words.");
        // Importing waits for the rows that are not entries, until decided.
        let rows = |decision: &str| {
            format!(
                r#", "non_entry_rows_guess": {{"count": 1, "decision": {decision}, "classes": [{{"class": "total", "count": 1, "rows": [8]}}]}}"#
            )
        };
        let waiting = step(layout(IMPORT_STEP, &rows("null")));
        assert_eq!(text(&waiting, "action"), CHAT_NON_ENTRY_STEP);
        assert_eq!(text(&waiting, "reason"), CHAT_NON_ENTRY_REASON);
        for decided in [r#""skip""#, r#""import""#] {
            let decided = step(layout(IMPORT_STEP, &rows(decided)));
            assert_eq!(text(&decided, "action"), IMPORT_STEP);
        }
        // A step that is not the last keeps its place before that decision.
        let earlier = step(layout("fix_rows", &rows("null")));
        assert_eq!(text(&earlier, "action"), "fix_rows");
        // Nothing here is a key the secret floor blanks.
        for analysis in [
            layout(PREAMBLE_STEP, guess),
            layout(IMPORT_STEP, &rows("null")),
        ] {
            assert_eq!(
                floor_blanked_keys(&for_model(analysis)),
                Vec::<String>::new()
            );
        }
    }

    /// A sheet's name is text from the file: a restricted provider reads
    /// the sheet's number, the range and the counts, and that the name was
    /// withheld. A full-access provider reads the name.
    #[test]
    fn a_restricted_provider_reads_sheets_by_number() {
        let table = r#", "table": {"sheet": 2, "sheet_name": "Buchungen Mustermann", "columns_row": 3, "last_row": 8,
            "selected": {"sheet": 2, "columns_row": 3, "last_row": null, "non_entry_rows": "skip"}},
            "non_entry_rows_guess": {"count": 1, "decision": "skip", "classes": [{"class": "total", "count": 1, "rows": [8]}]}"#;
        let analysis = layout(IMPORT_STEP, table);
        let restricted = for_model(redact_for_egress(&analysis));
        assert!(!format!("{restricted:?}").contains("Mustermann"));
        assert_eq!(
            get(&restricted, "table"),
            Some(
                &kassiber_pytext::loads(
                    r#"{"sheet": 2, "columns_row": 3, "last_row": 8,
                    "selected": {"sheet": 2, "columns_row": 3, "last_row": null, "non_entry_rows": "skip"},
                    "sheet_name_withheld": true}"#
                )
                .unwrap()
            )
        );
        assert_eq!(
            get(&restricted, "tables_guess"),
            Some(
                &kassiber_pytext::loads(
                    r#"[{"sheet": 2, "range": "A3:D8", "columns_row": 3, "data_rows": 3,
                    "ledger_columns": true, "sheet_name_withheld": true}]"#
                )
                .unwrap()
            )
        );
        // Row numbers and classes are structure, and stay.
        assert_eq!(
            get(&restricted, "non_entry_rows_guess"),
            get(&analysis, "non_entry_rows_guess")
        );
        assert_eq!(floor_blanked_keys(&restricted), Vec::<String>::new());
        let full = for_model(analysis.clone());
        assert_eq!(get(&full, "table"), get(&analysis, "table"));
        assert_eq!(get(&full, "tables_guess"), get(&analysis, "tables_guess"));
        // A delimited file's sheet has no name: nothing is marked withheld.
        let mut unnamed = kassiber_pytext::loads(
            r#"{"table": {"sheet": 1, "sheet_name": null, "columns_row": 3}}"#,
        )
        .unwrap();
        let before = unnamed.clone();
        withhold_sheet_names(&mut unnamed);
        assert_eq!(unnamed, before);
    }

    /// The importer's wording of this step names a hint the chat refuses;
    /// the model is told what it can do, and every other step is untouched.
    #[test]
    fn the_amount_units_step_does_not_suggest_a_hint_the_chat_refuses() {
        let step = |action: &str, reason: &str| {
            dict([(
                "next_step",
                dict([("action", s(action)), ("reason", s(reason))]),
            )])
        };
        let importer = "Ask the user which rail it is, then map an asset column or pass amount_header_asset with --column-map.";
        let shown = for_model(step(AMOUNT_UNITS_STEP, importer));
        let reason =
            kassiber_envelope::py_str(get(get(&shown, "next_step").unwrap(), "reason").unwrap());
        assert_eq!(reason, CHAT_AMOUNT_UNITS_REASON);
        assert!(!reason.contains("header_asset") && !reason.contains("--column-map"));
        assert!(reason.contains("Ask the user which unit"));
        assert_eq!(
            get(get(&shown, "next_step").unwrap(), "action"),
            Some(&s(AMOUNT_UNITS_STEP))
        );
        let other = step("import", "Every row normalized.");
        assert_eq!(for_model(other.clone()), other);
    }

    #[test]
    fn splitext_matches_posixpath() {
        for (path, suffix) in [
            ("export.CSV", ".CSV"),
            (".hidden", ""),
            ("..csv", ""),
            ("a.b.tsv", ".tsv"),
            ("dir.d/file", ""),
            ("noext", ""),
            ("", ""),
        ] {
            assert_eq!(splitext(path), suffix, "{path}");
        }
    }
}
