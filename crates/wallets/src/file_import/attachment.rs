//! `core/attachment_import.py`: plan and apply a generic-ledger import of a
//! chat's staged file, bound to its plan.
//!
//! A caller that cannot be trusted with a path or with the book (the
//! assistant) proposes a target wallet and a column plan; this answers with
//! the exact effect of importing the staged file that way, and applies it only
//! when the book, the file bytes and the effect still match. The effect is
//! not predicted by a second parser: planning runs the desktop/CLI ledger
//! import (with the wallet's creation when asked) inside a savepoint and rolls
//! it back; applying runs it the same way and commits only when the
//! recomputed digest equals the approved one. The run is an ordinary import
//! batch that `imports rollback` can undo.
//!
//! Only file-backed wallets (`exchange-export`, `file-import`, `manual`) or a
//! new `custom` wallet may be targeted, and anything ambiguous blocks:
//! unrecognized columns, rejected rows, amounts whose unit the file does not
//! state, row kinds taken from the amount sign without the user's
//! confirmation, rows of the table that do not look like entries until the
//! caller says whether to skip or import them, and an import with no new row.
//!
//! The caller may say where the table is (`ledger::Table`: `sheet`,
//! `columns_row`, `last_row`, `non_entry_rows`). The plan carries the
//! selection and what was read under `table`, so its digest binds them: a
//! plan for one sheet cannot be applied to another.
use super::{analysis, ledger, Format, Identity, Request};
use crate::completeness;
use crate::lifecycle::{CreationIdentity, Operation};
use crate::{database_error, resolve};
use kassiber_envelope::{dict, get, py_str, s, truthy, AppError};
use kassiber_pyjson::{Key, Value as Py};
use kassiber_store::rusqlite::{Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;

pub const PLAN_SCHEMA_VERSION: i64 = 1;
pub const SOURCE_FORMAT: &str = "generic_ledger";
pub const NEW_WALLET_KIND: &str = "custom";
pub const MAX_WALLET_LABEL_CHARS: usize = 120;
const SAVEPOINT: &str = "attachment_import_plan";
const PLAN_TOOL: &str = "ui_wallets_import_attachment_plan";
const UNKNOWN_OCCURRED_AT: &str = kassiber_envelope::occurred_at::UNKNOWN;
const INSPECT_TOOL: &str = "ui_chat_files_inspect";
/// Blockers that leave nothing to simulate.
const NO_SIMULATION: [&str; 9] = [
    "attachment_not_tabular",
    "asset_column_unmapped",
    "fee_convention_unconfirmed",
    "header_is_preamble",
    "columns_not_recognized",
    "non_entry_rows_undecided",
    "rows_rejected",
    "target_not_file_wallet",
    "wallet_label_taken",
];

/// A wallet's id and label.
pub type WalletRef = (String, String);

/// One plan or apply request.
pub struct AttachmentImport<'a> {
    pub profile_id: &'a str,
    /// The chat grant's staged file; never a model-supplied path.
    pub source_file: &'a str,
    /// `wallet` or `new_wallet`, `column_map`, `transfers_only_confirmed`,
    /// `amount_includes_fee`, and where the table is (`ledger::Table`).
    pub request: &'a Py,
    /// `plan_digest`, `expected_content_sha256`, `expected_input_version`
    /// from an earlier plan; `None` plans.
    pub expected: Option<&'a Py>,
}

/// Test-harness entropy: the import's ids and clock and the new wallet's.
#[derive(Default)]
pub struct Identities<'a> {
    pub import: Option<&'a Identity>,
    pub wallet: Option<&'a CreationIdentity>,
}

/// `_canonical(value)`: sorted keys, compact separators, ASCII.
pub fn canonical(value: &Py) -> Result<String, AppError> {
    kassiber_pyjson::dumps(
        value,
        &kassiber_pyjson::Options::new()
            .sort_keys(true)
            .separators(",", ":"),
    )
    .map_err(|error| AppError::new("internal_error", error.to_string()))
}

/// `_digest(value)`: SHA-256 of the canonical JSON, lowercase hex.
pub fn digest(value: &Py) -> Result<String, AppError> {
    Ok(Sha256::digest(canonical(value)?.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// `input_version(conn, profile_id)`.
pub fn input_version(conn: &Connection, profile_id: &str) -> Result<i64, AppError> {
    let version: Option<Option<i64>> = conn
        .query_row(
            "SELECT journal_input_version FROM profiles WHERE id = ?",
            [profile_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(database_error)?;
    Ok(version.flatten().unwrap_or(0))
}

/// `_blocker(code, message, **remediation)`.
pub fn blocker(code: &str, message: &str, remediation: Vec<(&str, Py)>) -> Py {
    let mut fields = vec![("code", s(code)), ("message", s(message))];
    if !remediation.is_empty() {
        fields.push(("remediation", dict(remediation)));
    }
    dict(fields)
}

fn validation(message: impl Into<String>) -> AppError {
    AppError::new("validation", message)
}

/// The target `_normalize_target` admits.
pub enum Target {
    Existing(String),
    Create {
        label: String,
        account: Option<String>,
    },
}

fn present(value: Option<&Py>) -> Option<&Py> {
    value.filter(|value| **value != Py::Null)
}

/// `_normalize_target(request)`.
pub fn normalize_target(request: &Py) -> Result<Target, AppError> {
    let wallet = present(get(request, "wallet"));
    let new_wallet = present(get(request, "new_wallet"));
    if wallet.is_none() == new_wallet.is_none() {
        return Err(
            validation("Name exactly one target: an existing wallet or a new wallet")
                .with_hint("Pass `wallet` (id or label) or `new_wallet` with a label."),
        );
    }
    if let Some(wallet) = wallet {
        return match wallet {
            Py::Str(_) if !kassiber_pytext::strip(&py_str(wallet)).is_empty() => Ok(
                Target::Existing(kassiber_pytext::strip(&py_str(wallet)).to_owned()),
            ),
            _ => Err(validation("wallet must be a non-empty string")),
        };
    }
    let new_wallet = new_wallet.expect("one target");
    if !matches!(new_wallet, Py::Dict(_)) {
        return Err(validation("new_wallet must be an object"));
    }
    let label = match get(new_wallet, "label") {
        Some(label @ Py::Str(_)) => {
            let text = py_str(label);
            let stripped = kassiber_pytext::strip(&text).to_owned();
            let length = stripped.chars().count();
            (1..=MAX_WALLET_LABEL_CHARS)
                .contains(&length)
                .then_some(stripped)
        }
        _ => None,
    };
    let Some(label) = label else {
        return Err(validation(format!(
            "new_wallet.label must be 1 to {MAX_WALLET_LABEL_CHARS} characters"
        )));
    };
    let account = match present(get(new_wallet, "account")) {
        None => None,
        Some(account @ Py::Str(_)) if !kassiber_pytext::strip(&py_str(account)).is_empty() => {
            Some(kassiber_pytext::strip(&py_str(account)).to_owned())
        }
        Some(_) => return Err(validation("new_wallet.account must be a non-empty string")),
    };
    Ok(Target::Create { label, account })
}

/// `_analysis_blockers(analysis, transfers_only_confirmed=...)`.
fn analysis_blockers(
    analysis: &Py,
    transfers_only_confirmed: bool,
    fee_stated: bool,
) -> (Vec<Py>, Vec<Py>) {
    let mut blockers = Vec::new();
    let mut warnings = Vec::new();
    let flag = |key: &str| get(analysis, key).is_some_and(truthy);
    if get(analysis, "route") != Some(&s("generic_ledger")) {
        blockers.push(blocker(
            "attachment_not_tabular",
            "Photos and PDFs are read by the on-device document importer, not this tool.",
            vec![
                ("action", s("document_import")),
                ("desktop_only", Py::Bool(true)),
            ],
        ));
        return (blockers, warnings);
    }
    // Where the layout suggests the table is; row and sheet numbers only.
    let guess = get(analysis, "table_guess");
    let guessed = |key: &str| guess.and_then(|guess| get(guess, key)).map(py_str);
    let suggestion = match (guessed("sheet"), guessed("columns_row")) {
        (Some(sheet), Some(row)) => format!(
            " The layout suggests row {row} of sheet {sheet}; that is a guess, so look at the rows with {INSPECT_TOOL} first."
        ),
        _ => format!(" Look at the rows with {INSPECT_TOOL} to find it."),
    };
    let located = |mut remediation: Vec<(&'static str, Py)>| {
        for (field, key) in [
            ("sheet_guess", "sheet"),
            ("columns_row_guess", "columns_row"),
        ] {
            if let Some(value) = guess.and_then(|guess| get(guess, key)) {
                remediation.push((field, value.clone()));
            }
        }
        remediation
    };
    if flag("header_is_preamble") {
        blockers.push(blocker(
            "header_is_preamble",
            &format!(
                "The row read as column names is a title or preamble, not the column labels. Pass columns_row with the row that holds the labels; rows above it are ignored.{suggestion}"
            ),
            located(vec![
                ("action", s("pass_columns_row")),
                ("field", s("columns_row")),
                ("tool", s(INSPECT_TOOL)),
            ]),
        ));
    } else if flag("asset_column_unmapped") {
        blockers.push(blocker(
            "asset_column_unmapped",
            "An amount would default to BTC despite a possible unit column. Map the asset column and check again.",
            vec![
                ("action", s("map_asset_column")),
                ("tool", s("ui_wallets_analyze_file")),
            ],
        ));
    } else if !flag("confident") {
        match guess {
            // Nothing else in the file looks like the table: map the columns.
            None => blockers.push(blocker(
                "columns_not_recognized",
                "The columns were not recognized. Map them with column_map first.",
                vec![
                    ("action", s("supply_column_map")),
                    ("tool", s("ui_wallets_analyze_file")),
                ],
            )),
            Some(_) => blockers.push(blocker(
                "columns_not_recognized",
                &format!(
                    "The columns were not recognized where the file was read. Pass sheet and columns_row for the table to import, or map these columns with column_map.{suggestion}"
                ),
                located(vec![
                    ("action", s("select_table")),
                    ("tool", s(INSPECT_TOOL)),
                ]),
            )),
        }
    }
    if let Some(found) = get(analysis, "non_entry_rows_guess") {
        let named = match get(found, "classes") {
            Some(Py::List(classes)) => classes
                .iter()
                .map(|class| {
                    let rows: Vec<String> = match get(class, "rows") {
                        Some(Py::List(rows)) => rows.iter().map(py_str).collect(),
                        _ => vec![],
                    };
                    let more = if get(class, "rows_truncated").is_some_and(truthy) {
                        ", ..."
                    } else {
                        ""
                    };
                    format!(
                        "{}: row{} {}{more}",
                        get(class, "class").map(py_str).unwrap_or_default(),
                        if rows.len() == 1 { "" } else { "s" },
                        rows.join(", ")
                    )
                })
                .collect::<Vec<_>>()
                .join("; "),
            _ => String::new(),
        };
        let count = get(found, "count").map(py_str).unwrap_or_default();
        match get(found, "decision") {
            Some(Py::Str(decision)) if decision.is("skip") => {
                warnings.push(s("non_entry_rows_skipped"));
            }
            Some(Py::Str(_)) => warnings.push(s("non_entry_rows_imported")),
            _ => blockers.push(blocker(
                "non_entry_rows_undecided",
                &format!(
                    "{count} row(s) of the table do not look like entries ({named}). Look at them with {INSPECT_TOOL}, then set non_entry_rows to \"skip\" to leave them out, or to \"import\" if they are real entries (map their Type with column_map.type_map)."
                ),
                vec![
                    ("action", s("decide_non_entry_rows")),
                    ("field", s("non_entry_rows")),
                    ("tool", s(INSPECT_TOOL)),
                ],
            )),
        }
    }
    let errors = match get(analysis, "errors") {
        Some(Py::Int(count)) => count.to_string(),
        _ => "0".into(),
    };
    if errors != "0" {
        blockers.push(blocker(
            "rows_rejected",
            &format!("{errors} row(s) would be rejected; the import stops at the first one."),
            vec![
                ("action", s("fix_mapping")),
                ("tool", s("ui_wallets_analyze_file")),
            ],
        ));
    }
    if flag("amount_units_unconfirmed") {
        blockers.push(blocker(
            "amount_units_unconfirmed",
            "The file does not state the amount unit and the amounts are too large to be BTC. The user must set the unit in the desktop or CLI import.",
            vec![
                ("action", s("confirm_amount_units")),
                ("desktop_only", Py::Bool(true)),
            ],
        ));
    }
    if flag("fee_column_unmapped") {
        blockers.push(blocker(
            "fee_column_unmapped",
            "The column plan leaves out the file's fee column, so every fee would be dropped. Map it as fee.",
            vec![
                ("action", s("fix_mapping")),
                ("tool", s("ui_wallets_analyze_file")),
            ],
        ));
    }
    if flag("fee_convention_needed") && !fee_stated {
        blockers.push(blocker(
            "fee_convention_unconfirmed",
            "Some sends carry a fee and the file does not say whether their amounts include it. Ask the user, then set amount_includes_fee to true (the amount is the whole debit, fee included) or false (the fee was paid on top).",
            vec![
                ("action", s("confirm_fee_convention")),
                ("field", s("amount_includes_fee")),
            ],
        ));
    }
    if flag("row_kinds_from_amount_sign") {
        if transfers_only_confirmed {
            warnings.push(s("transfers_only_confirmed"));
        } else {
            blockers.push(blocker(
                "row_kinds_from_amount_sign",
                "No Type or direction column: every row would be a plain deposit or withdrawal. Map the Type column, or set transfers_only_confirmed after the user confirms the export is transfers only.",
                vec![
                    ("action", s("map_row_kinds")),
                    ("tool", s("ui_wallets_analyze_file")),
                ],
            ));
        }
    }
    (blockers, warnings)
}

/// `completeness_class(kind, config)` of a wallet row.
fn wallet_class(conn: &Connection, wallet_id: &str) -> Result<Py, AppError> {
    let described = describe_one(conn, None, wallet_id)?;
    Ok(described.map_or(s("untracked"), |(klass, _)| klass))
}

fn describe_one(
    conn: &Connection,
    profile_id: Option<&str>,
    wallet_id: &str,
) -> Result<Option<(Py, Py)>, AppError> {
    let row: Option<(String, Py, Py)> = conn
        .query_row(
            "SELECT id, kind, config_json, profile_id FROM wallets WHERE id = ?",
            [wallet_id],
            |row| {
                let text = |index| -> kassiber_store::rusqlite::Result<Py> {
                    Ok(row.get::<_, Option<String>>(index)?.map_or(Py::Null, s))
                };
                Ok((row.get::<_, String>(3)?, text(1)?, text(2)?))
            },
        )
        .optional()
        .map_err(database_error)?;
    let Some((owner, kind, config_json)) = row else {
        return Ok(None);
    };
    let described = completeness::describe(
        conn,
        profile_id.unwrap_or(&owner),
        &[completeness::Wallet {
            id: wallet_id.to_owned(),
            kind,
            config_json,
        }],
    )?;
    Ok(described.get(wallet_id).cloned())
}

/// `completeness_class(kind, {"source_format": source_format})` of a new
/// wallet.
pub fn new_wallet_class(source_format: &str) -> &'static str {
    completeness::class_of(NEW_WALLET_KIND, source_format)
}

/// The target as the plan describes it, its blockers, and the existing
/// wallet's id and label (`_resolve_target`). `plan_tool` names the tool the
/// target blockers send the model back to.
pub fn resolve_target(
    conn: &Connection,
    profile_id: &str,
    target: &Target,
    plan_tool: &str,
    source_format: &str,
) -> Result<(Py, Vec<Py>, Option<WalletRef>), AppError> {
    match target {
        Target::Existing(reference) => {
            let wallet = resolve(conn, profile_id, reference)?;
            let klass = wallet_class(conn, &wallet.id)?;
            let kind: Option<String> = conn
                .query_row("SELECT kind FROM wallets WHERE id = ?", [&wallet.id], |r| {
                    r.get(0)
                })
                .map_err(database_error)?;
            let described = dict([
                ("action", s("use_existing")),
                ("wallet_id", s(wallet.id.as_str())),
                ("label", s(wallet.label.as_str())),
                ("kind", kind.map_or(Py::Null, s)),
                ("completeness_class", klass.clone()),
            ]);
            let mut blockers = Vec::new();
            let klass = py_str(&klass);
            if !completeness::FILE_IMPORT_TARGET_CLASSES.contains(&klass.as_str()) {
                blockers.push(blocker(
                    "target_not_file_wallet",
                    &format!(
                        "'{}' is a {klass} wallet; its history comes from its own source. Import the file into a file or exchange wallet instead.",
                        wallet.label
                    ),
                    vec![("action", s("choose_file_wallet")), ("tool", s(plan_tool))],
                ));
            }
            Ok((described, blockers, Some((wallet.id, wallet.label))))
        }
        Target::Create { label, account } => {
            let described = dict([
                ("action", s("create")),
                ("wallet_id", Py::Null),
                ("label", s(label.as_str())),
                ("kind", s(NEW_WALLET_KIND)),
                ("account", account.as_deref().map_or(Py::Null, s)),
                ("completeness_class", s(new_wallet_class(source_format))),
            ]);
            let taken = conn
                .query_row(
                    "SELECT 1 FROM wallets WHERE profile_id = ? AND label = ?",
                    [profile_id, label.as_str()],
                    |_| Ok(()),
                )
                .optional()
                .map_err(database_error)?
                .is_some();
            let mut blockers = Vec::new();
            if taken {
                blockers.push(blocker(
                    "wallet_label_taken",
                    &format!(
                        "A wallet named '{label}' already exists; target it or pick another label."
                    ),
                    vec![("action", s("choose_target")), ("tool", s(plan_tool))],
                ));
            }
            Ok((described, blockers, None))
        }
    }
}

/// `create_wallet(conn, None, None, label, "custom", account_ref=...,
/// config={"source_format": ...}, commit=False)`: the new wallet's id and
/// label, inside the caller's savepoint.
pub fn create_target_wallet(
    conn: &Connection,
    profile_id: &str,
    target: &Target,
    source_format: &str,
    identity: Option<&CreationIdentity>,
) -> Result<WalletRef, AppError> {
    let Target::Create { label, account } = target else {
        unreachable!("only a new wallet is created");
    };
    let workspace_id: String = conn
        .query_row(
            "SELECT workspace_id FROM profiles WHERE id = ?",
            [profile_id],
            |r| r.get(0),
        )
        .map_err(database_error)?;
    let created = crate::lifecycle::execute_with_creation_identity(
        conn,
        Operation::Create {
            workspace_id,
            profile_id: profile_id.to_owned(),
            label: label.clone(),
            kind: NEW_WALLET_KIND.into(),
            account: account.clone(),
            config: serde_json::json!({ "source_format": source_format }),
        },
        identity,
    )?;
    let text = |key| get(&created, key).map(py_str).unwrap_or_default();
    Ok((text("id"), text("label")))
}

/// `_batch_effects(conn, profile_id, wallet_id, batch_id)`.
pub fn batch_effects(
    conn: &Connection,
    profile_id: &str,
    wallet_id: &str,
    batch_id: Option<&str>,
) -> Result<Vec<(&'static str, Py)>, AppError> {
    let Some(batch) = batch_id.filter(|batch| !batch.is_empty()) else {
        return Ok(vec![
            (
                "date_range",
                dict([
                    ("first", Py::Null),
                    ("last", Py::Null),
                    ("undated", Py::from(0)),
                ]),
            ),
            ("totals", Py::List(vec![])),
            (
                "overlap",
                dict([
                    ("existing_rows_in_date_range", Py::from(0)),
                    ("external_ids_in_other_wallets", Py::from(0)),
                ]),
            ),
        ]);
    };
    let rows = "SELECT t.* FROM transactions t JOIN import_batch_transactions b \
                ON b.transaction_id = t.id WHERE b.batch_id = ?";
    let (first, last): (Option<String>, Option<String>) = conn
        .query_row(
            &format!(
                "SELECT MIN(occurred_at) AS first, MAX(occurred_at) AS last FROM ({rows}) WHERE occurred_at != ?"
            ),
            [batch, UNKNOWN_OCCURRED_AT],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(database_error)?;
    let count =
        |sql: &str, params: &[&dyn kassiber_store::rusqlite::ToSql]| -> Result<i64, AppError> {
            conn.query_row(sql, params, |r| r.get(0))
                .map_err(database_error)
        };
    let undated = count(
        &format!("SELECT COUNT(*) AS n FROM ({rows}) WHERE occurred_at = ?"),
        &[&batch, &UNKNOWN_OCCURRED_AT],
    )?;
    let mut statement = conn
        .prepare(&format!(
            "SELECT asset, direction, COUNT(*) AS n, SUM(amount) AS amount, SUM(fee) AS fee \
             FROM ({rows}) GROUP BY asset, direction ORDER BY asset, direction"
        ))
        .map_err(database_error)?;
    let totals = statement
        .query_map([batch], |r| {
            Ok(dict([
                ("asset", r.get::<_, Option<String>>(0)?.map_or(Py::Null, s)),
                (
                    "direction",
                    r.get::<_, Option<String>>(1)?.map_or(Py::Null, s),
                ),
                ("rows", Py::from(r.get::<_, i64>(2)?)),
                (
                    "amount_msat",
                    Py::from(r.get::<_, Option<i64>>(3)?.unwrap_or(0)),
                ),
                (
                    "fee_msat",
                    Py::from(r.get::<_, Option<i64>>(4)?.unwrap_or(0)),
                ),
            ]))
        })
        .map_err(database_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(database_error)?;
    let in_range = match (&first, &last) {
        (Some(first), Some(last)) => count(
            "SELECT COUNT(*) AS n FROM transactions \
             WHERE profile_id = ? AND wallet_id = ? AND excluded = 0 \
               AND occurred_at BETWEEN ? AND ? \
               AND id NOT IN (SELECT transaction_id FROM import_batch_transactions WHERE batch_id = ?)",
            &[&profile_id, &wallet_id, first, last, &batch],
        )?,
        _ => 0,
    };
    let elsewhere = count(
        &format!(
            "SELECT COUNT(DISTINCT mine.external_id) AS n FROM ({rows}) mine \
             JOIN transactions other \
               ON other.profile_id = ? AND other.external_id = mine.external_id \
              AND other.wallet_id != mine.wallet_id \
             WHERE mine.external_id IS NOT NULL AND mine.external_id != ''"
        ),
        &[&batch, &profile_id],
    )?;
    let text = |value: &Option<String>| value.as_deref().map_or(Py::Null, s);
    Ok(vec![
        (
            "date_range",
            dict([
                ("first", text(&first)),
                ("last", text(&last)),
                ("undated", Py::from(undated)),
            ]),
        ),
        ("totals", Py::List(totals)),
        (
            "overlap",
            dict([
                ("existing_rows_in_date_range", Py::from(in_range)),
                ("external_ids_in_other_wallets", Py::from(elsewhere)),
            ]),
        ),
    ])
}

/// `_file_snapshot(source_file)`: one read of the staged file's bytes,
/// hashed and kept immutable in memory under its own basename.
pub(super) struct FileSnapshot {
    pub(super) path: std::path::PathBuf,
    pub(super) sha256: String,
    size: usize,
    _upload: Option<kassiber_paths::upload::Upload>,
}

pub(super) fn snapshot(source_file: &str) -> Result<FileSnapshot, AppError> {
    let limit = analysis::MAX_ANALYZE_BYTES;
    if let Some(bytes) = kassiber_paths::upload::bytes(source_file) {
        if bytes.len() as u64 > limit {
            return Err(validation("The attached file is too large to import"));
        }
        return Ok(FileSnapshot {
            path: source_file.into(),
            size: bytes.len(),
            sha256: super::sha256_hex(&bytes),
            _upload: None,
        });
    }
    let mut payload = Vec::new();
    std::fs::File::open(source_file)
        .and_then(|file| file.take(limit + 1).read_to_end(&mut payload))
        .map_err(|_| {
            AppError::new(
                "ai_attachment_missing",
                "The attached file can no longer be read",
            )
            .with_hint("Ask the user to attach the file again.")
        })?;
    if payload.len() as u64 > limit {
        return Err(validation("The attached file is too large to import")
            .with_details(dict([("max_bytes", Py::from(limit as i64))])));
    }
    let size = payload.len();
    let sha256 = super::sha256_hex(&payload);
    let name = basename(source_file);
    let held = super::document::files::memory_snapshot(
        if name.is_empty() { "import.csv" } else { name },
        payload,
    )?;
    Ok(FileSnapshot {
        path: held.key().into(),
        sha256,
        size,
        _upload: Some(held),
    })
}

/// Check exactly the bytes used by the downstream reader or attachment store.
/// A second read of the picked path could see a replacement file.
pub fn with_checked_table<T>(
    source: &str,
    action: impl FnOnce(&str) -> Result<T, AppError>,
) -> Result<T, AppError> {
    if !matches!(analysis::file_kind(source), "spreadsheet" | "delimited") {
        return action(source);
    }
    let file = snapshot(source)?;
    let path = file.path.to_string_lossy();
    reject_wallet_material(&path)?;
    action(&path)
}

/// [`with_checked_table`] for the column matcher, whose tables stay on this
/// device: a column of row types is no recovery phrase
/// (`keys::repeated_labels`). Everything else is screened as there.
pub(super) fn with_matched_table<T>(
    source: &str,
    action: impl FnOnce(&str) -> Result<T, AppError>,
) -> Result<T, AppError> {
    checked_snapshot(&snapshot(source)?, action)
}

pub(super) fn checked_snapshot<T>(
    file: &FileSnapshot,
    action: impl FnOnce(&str) -> Result<T, AppError>,
) -> Result<T, AppError> {
    use super::workbook::{keys, Artifacts, Workbook};
    let path = file.path.to_string_lossy();
    if let Err(refusal) = reject_wallet_material(&path) {
        let named = keys::masked(basename(&path)) != basename(&path);
        if refusal.code != "workbook_contains_wallet_material" || named {
            return Err(refusal);
        }
        let mut workbook = Workbook::read(&path)?;
        for sheet in &mut workbook.sheets {
            for (row, column) in keys::repeated_labels(sheet) {
                if let Some(cell) = sheet.rows.get_mut(&row).and_then(|r| r.get_mut(&column)) {
                    cell.text.clear();
                }
            }
        }
        if Artifacts::extract(&workbook).contains_wallet_material(&workbook) {
            return Err(refusal);
        }
    }
    action(&path)
}

fn reject_wallet_material(path: &str) -> Result<(), AppError> {
    use super::workbook::{Artifacts, Workbook};
    let sensitive = if analysis::file_kind(path) == "delimited" {
        super::workbook::keys::sensitive_delimited(path)?
    } else {
        let workbook = Workbook::read(path)?;
        if workbook
            .sheets
            .iter()
            .any(|sheet| sheet.has_private_link_cells())
        {
            return Err(AppError::new("workbook_private_link_cells",
                "Cells used to assemble private hyperlinks require workbook inspection instead of raw ledger analysis or copying."));
        }
        Artifacts::extract(&workbook).contains_wallet_material(&workbook)
    };
    if super::workbook::keys::masked(basename(path)) != basename(path) || sensitive {
        return Err(AppError::new(
            "workbook_contains_wallet_material",
            "This file appears to contain wallet keys or recovery words. Use workbook inspection instead of ledger analysis, import or attachment copying.",
        ).with_hint("Use the local workbook reader and matcher. Never paste recovery words or private keys into chat."));
    }
    Ok(())
}

/// `os.path.basename(path)`.
pub fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn replan_details(extra: Vec<(&str, Py)>, tool: &str) -> Py {
    let mut fields = extra;
    fields.push((
        "remediation",
        dict([
            ("action", s("replan")),
            ("tool", s(tool)),
            ("target", dict::<&str>([])),
            ("desktop_only", Py::Bool(false)),
        ]),
    ));
    dict(fields)
}

/// `import_plan_stale` for a book that moved since the plan.
pub fn book_changed(expected: &Py, version: i64, tool: &str) -> AppError {
    AppError::new(
        "import_plan_stale",
        "The book changed since the import was planned",
    )
    .with_hint("Plan the import again against the current book.")
    .with_details(replan_details(
        vec![
            (
                "expected_input_version",
                get(expected, "expected_input_version")
                    .cloned()
                    .unwrap_or(Py::Null),
            ),
            ("current_input_version", Py::from(version)),
        ],
        tool,
    ))
}

/// `import_plan_blocked` and the digest refusal an apply raises.
pub fn apply_refusal(plan: &Py, plan_digest: &str, expected: &Py, tool: &str) -> Option<AppError> {
    if matches!(get(plan, "blockers"), Some(Py::List(blockers)) if !blockers.is_empty()) {
        return Some(
            AppError::new("import_plan_blocked", "This import is blocked").with_details(dict([(
                "blockers",
                get(plan, "blockers").cloned().unwrap_or(Py::Null),
            )])),
        );
    }
    if get(expected, "plan_digest") != Some(&s(plan_digest)) {
        return Some(
            AppError::new(
                "import_plan_stale",
                "The import no longer matches the approved plan",
            )
            .with_hint("Plan the import again and ask for consent again.")
            .with_details(replan_details(vec![], tool)),
        );
    }
    None
}

fn int(value: Option<&Py>) -> i64 {
    match value {
        Some(Py::Int(number)) => i64::try_from(number.clone()).unwrap_or(0),
        Some(Py::Bool(flag)) => i64::from(*flag),
        _ => 0,
    }
}

fn list_len(value: Option<&Py>) -> usize {
    match value {
        Some(Py::List(items)) => items.len(),
        _ => 0,
    }
}

/// `plan_or_apply(conn, profile, source_file=..., request=..., expected=...)`.
pub fn plan_or_apply(
    conn: &Connection,
    request: AttachmentImport<'_>,
    identities: &Identities<'_>,
) -> Result<Py, AppError> {
    let AttachmentImport {
        profile_id,
        source_file,
        request,
        expected,
    } = request;
    let target = normalize_target(request)?;
    let column_map = match get(request, "column_map") {
        None | Some(Py::Null) => None,
        Some(map @ Py::Dict(_)) => Some(map.clone()),
        Some(_) => return Err(validation("column_map must be an object")),
    };
    let transfers_only_confirmed =
        get(request, "transfers_only_confirmed") == Some(&Py::Bool(true));
    // The user's answer to whether the file's send amounts include their fee.
    let amount_includes_fee = match get(request, "amount_includes_fee") {
        None | Some(Py::Null) => None,
        Some(Py::Bool(stated)) => Some(*stated),
        Some(_) => {
            return Err(validation(
                "amount_includes_fee must be true, false or null",
            ))
        }
    };
    let version = input_version(conn, profile_id)?;
    let file = snapshot(source_file)?;
    if let Some(expected) = expected {
        if get(expected, "expected_content_sha256") != Some(&s(file.sha256.as_str())) {
            return Err(AppError::new(
                "attachment_changed",
                "The attached file changed since the import was planned",
            )
            .with_hint("Plan the import again from the current file and ask for consent again.")
            .with_details(replan_details(vec![], PLAN_TOOL)));
        }
        if !crate::file_import::attachment::same_int(
            get(expected, "expected_input_version"),
            version,
        ) {
            return Err(book_changed(expected, version, PLAN_TOOL));
        }
    }
    let mapping = column_map
        .as_ref()
        .map(ledger::ColumnMap::from_python)
        .transpose()?;
    let table = ledger::Table::from_python(request)?;
    let shown = file.path.to_string_lossy().into_owned();
    reject_wallet_material(&shown)?;
    let analysis = analysis::analyze_table(&shown, mapping.as_ref(), 0, &table)?;
    // A provider can supply a file-wide convention even when there is no
    // send to which it applies. Don't stamp that choice on fee-free records.
    // Normalize before both the simulation and the bound apply so the plan
    // describes exactly what will be stored. Per-row statements still win.
    let amount_includes_fee = amount_includes_fee
        .filter(|_| get(&analysis, "fee_convention_needed") != Some(&Py::Bool(false)));
    let (mut blockers, mut warnings) = analysis_blockers(
        &analysis,
        transfers_only_confirmed,
        amount_includes_fee.is_some(),
    );
    let (described, target_blockers, existing) =
        resolve_target(conn, profile_id, &target, PLAN_TOOL, SOURCE_FORMAT)?;
    blockers.extend(target_blockers);
    if column_map
        .as_ref()
        .and_then(|map| get(map, "type_map"))
        .is_some_and(truthy)
    {
        warnings.push(s("type_map_decides_tax_kind"));
    }
    let mut rows = vec![
        ("in_file", Py::from(int(get(&analysis, "rows_read")))),
        ("to_import", Py::from(0)),
        ("already_present", Py::from(0)),
        ("would_update_existing", Py::from(0)),
    ];
    let mut effects = batch_effects(conn, profile_id, "", None)?;
    let mut wallet_after = Py::Null;
    let simulate = !blockers.iter().any(|blocker| {
        get(blocker, "code").is_some_and(|code| NO_SIMULATION.iter().any(|name| *code == s(*name)))
    });
    let workspace_id: String = conn
        .query_row(
            "SELECT workspace_id FROM profiles WHERE id = ?",
            [profile_id],
            |r| r.get(0),
        )
        .map_err(database_error)?;
    kassiber_store::begin_write_savepoint(conn, SAVEPOINT).map_err(database_error)?;
    let mut apply_now = false;
    let mut wallet_total = Py::Null;
    let planned = (|| -> Result<(Py, String, Py, Option<WalletRef>), AppError> {
        // Checked again under the write reservation: another writer may have
        // changed the book since the check above.
        if let Some(expected) = expected {
            let now = input_version(conn, profile_id)?;
            if now != version {
                return Err(book_changed(expected, now, PLAN_TOOL));
            }
        }
        let mut outcome = Py::Null;
        let mut wallet = existing.clone();
        if simulate {
            let run = (|| -> Result<Py, AppError> {
                if wallet.is_none() {
                    wallet = Some(create_target_wallet(
                        conn,
                        profile_id,
                        &target,
                        SOURCE_FORMAT,
                        identities.wallet,
                    )?);
                }
                let (wallet_id, _) = wallet.as_ref().expect("target wallet");
                super::run(
                    conn,
                    Request {
                        profile_id: profile_id.to_owned(),
                        wallet: wallet_id.clone(),
                        file: shown.clone(),
                        format: Format::Ledger,
                        mode: None,
                        companion: None,
                        timezone: None,
                        changed_rows: None,
                        amount_includes_fee,
                    },
                    mapping.as_ref(),
                    &table,
                    super::Input::Attachment,
                    identities.import,
                )
            })();
            match run {
                Ok(result) => outcome = result,
                // A non-`AppError` failure escapes Python's `except AppError`.
                Err(error) if error.code == "internal_error" => return Err(error),
                Err(error) => {
                    let code = if error.code.is_empty() {
                        "import_failed".to_owned()
                    } else {
                        error.code.clone()
                    };
                    blockers.push(blocker(&code, &error.message, vec![]));
                }
            }
        }
        if truthy(&outcome) {
            let updated = list_len(get(&outcome, "updated_records"));
            let to_import = int(get(&outcome, "imported"));
            let already_present = int(get(&outcome, "unchanged"));
            rows[1].1 = Py::from(to_import);
            rows[2].1 = Py::from(already_present);
            rows[3].1 = Py::from(updated as i64);
            let (wallet_id, _) = wallet.as_ref().expect("simulated wallet");
            let batch = get(&outcome, "import_batch_id").map(py_str);
            effects = batch_effects(conn, profile_id, wallet_id, batch.as_deref())?;
            let (klass, bounds) =
                describe_one(conn, Some(profile_id), wallet_id)?.expect("simulated wallet row");
            let scan_warnings = get(&bounds, "warnings").cloned();
            wallet_after = dict([("completeness_class", klass), ("scan_bounds", bounds)]);
            if updated > 0 {
                // The importer re-prices a row it already holds from the
                // file's own execution price. A rollback deletes only rows the
                // run created, so this part would stay; say so.
                warnings.push(s("updates_existing_rows_not_rolled_back"));
            }
            if to_import == 0 {
                // Without a new row there is no import run to roll back, so
                // an enrichment-only import stays a local decision.
                blockers.push(blocker(
                    "nothing_to_import",
                    "No new rows: every row is already in this wallet.",
                    vec![
                        (
                            "action",
                            s(if updated > 0 {
                                "import_locally"
                            } else {
                                "none"
                            }),
                        ),
                        ("desktop_only", Py::Bool(updated > 0)),
                    ],
                ));
            }
            if already_present > 0 {
                warnings.push(s("rows_already_present"));
            }
            let overlap = &effects[2].1;
            if int(get(overlap, "existing_rows_in_date_range")) != 0 {
                warnings.push(s("overlaps_existing_history"));
            }
            if int(get(overlap, "external_ids_in_other_wallets")) != 0 {
                warnings.push(s("external_ids_in_other_wallets"));
            }
            if matches!(scan_warnings, Some(Py::List(items)) if items.contains(&s("history_starts_after_first_funding")))
            {
                warnings.push(s("history_starts_after_first_funding"));
            }
        }
        let applied_plan = get(&analysis, "applied_plan").filter(|plan| truthy(plan));
        let mut plan = vec![
            ("schema_version", Py::from(PLAN_SCHEMA_VERSION)),
            ("workspace_id", s(workspace_id.as_str())),
            ("profile_id", s(profile_id)),
            ("input_version", Py::from(version)),
            (
                "attachment",
                dict([
                    ("content_sha256", s(file.sha256.as_str())),
                    ("size_bytes", Py::from(file.size as i64)),
                    (
                        "kind",
                        get(&analysis, "source")
                            .and_then(|source| get(source, "kind"))
                            .cloned()
                            .unwrap_or(Py::Null),
                    ),
                    ("filename", s(basename(source_file))),
                ]),
            ),
            ("source_format", s(SOURCE_FORMAT)),
            ("column_map", column_map.clone().unwrap_or(Py::Null)),
            (
                "effective_column_plan",
                applied_plan
                    .or_else(|| get(&analysis, "inferred_plan"))
                    .cloned()
                    .unwrap_or(Py::Null),
            ),
            (
                "transfers_only_confirmed",
                Py::Bool(transfers_only_confirmed),
            ),
            (
                "amount_includes_fee",
                amount_includes_fee.map_or(Py::Null, Py::Bool),
            ),
            ("target", described.clone()),
            ("rows", dict(rows.clone())),
        ];
        // Where the table was read and which of its rows are not entries:
        // present only when selected or found, and bound into the digest.
        for (key, from) in [
            ("table", "table"),
            ("non_entry_rows", "non_entry_rows_guess"),
        ] {
            if let Some(value) = get(&analysis, from) {
                plan.push((key, value.clone()));
            }
        }
        // Values the book keeps over the file's, bound into the plan's
        // digest; counted by field, without the values themselves.
        if let Some(kept) = corrections_projection(get(&outcome, "corrections_ignored")) {
            plan.push(("corrections_ignored", kept));
        }
        plan.extend(effects.iter().cloned());
        let ready = blockers.is_empty();
        // The analyzer reports omissions while mapping. A blocked plan has
        // its own remediation. Only a ready plan needs the review warning.
        if ready {
            if let Some(unused) = get(&analysis, "unused_column_numbers") {
                plan.push(("unused_column_numbers", unused.clone()));
            }
        }
        plan.extend([
            ("wallet_after", wallet_after.clone()),
            ("warnings", Py::List(warnings.clone())),
            ("blockers", Py::List(blockers.clone())),
            ("ready", Py::Bool(ready)),
        ]);
        let plan = dict(plan);
        let plan_digest = digest(&plan)?;
        if let Some(expected) = expected {
            if let Some(refusal) = apply_refusal(&plan, &plan_digest, expected, PLAN_TOOL) {
                return Err(refusal);
            }
            // Count the actual target before releasing the write reservation.
            // Never estimate this from a preview, a page length or a chart.
            let (id, _) = wallet.as_ref().expect("ready wallet");
            wallet_total = Py::from(
                conn.query_row(
                    "SELECT COUNT(*) FROM transactions WHERE profile_id=? AND wallet_id=?",
                    [profile_id, id],
                    |row| row.get::<_, i64>(0),
                )
                .map_err(database_error)?,
            );
            apply_now = true;
        }
        Ok((plan, plan_digest, outcome, wallet))
    })();
    if apply_now && planned.is_ok() {
        conn.execute_batch(&format!("RELEASE SAVEPOINT {SAVEPOINT}"))
            .map_err(database_error)?;
    } else {
        conn.execute_batch(&format!(
            "ROLLBACK TO SAVEPOINT {SAVEPOINT}; RELEASE SAVEPOINT {SAVEPOINT}"
        ))
        .map_err(database_error)?;
    }
    let (plan, plan_digest, outcome, wallet) = planned?;
    if !apply_now {
        let mut payload = match plan {
            Py::Dict(pairs) => pairs,
            _ => unreachable!("plan is a dict"),
        };
        payload.push((Key::from("plan_digest"), s(plan_digest.as_str())));
        payload.push((
            Key::from("apply_with"),
            dict([
                ("plan_digest", s(plan_digest.as_str())),
                ("expected_content_sha256", s(file.sha256.as_str())),
                ("expected_input_version", Py::from(version)),
            ]),
        ));
        return Ok(Py::Dict(payload));
    }
    let (wallet_id, wallet_label) = wallet.expect("applied wallet");
    let batch = get(&outcome, "import_batch_id")
        .cloned()
        .unwrap_or(Py::Null);
    let mut result = vec![
        ("applied", Py::Bool(true)),
        ("wallet_transaction_count", wallet_total),
        ("plan_digest", s(plan_digest)),
        ("import_batch_id", batch.clone()),
        (
            "wallet",
            dict([
                ("id", s(wallet_id)),
                ("label", s(wallet_label)),
                ("created", Py::Bool(matches!(target, Target::Create { .. }))),
            ]),
        ),
        ("rows", get(&plan, "rows").cloned().unwrap_or(Py::Null)),
    ];
    if let Some(kept) = get(&plan, "corrections_ignored") {
        result.push(("corrections_ignored", kept.clone()));
    }
    result.extend(effects);
    result.extend([
        (
            "warnings",
            get(&plan, "warnings").cloned().unwrap_or(Py::Null),
        ),
        (
            "journals_invalidated",
            Py::Bool(get(&outcome, "journal_invalidated").is_some_and(truthy)),
        ),
        (
            "rollback",
            dict([("batch", batch), ("tool", s("ui_imports_rollback_plan"))]),
        ),
    ]);
    Ok(dict(result))
}

/// At most this many kept rows are named in a plan.
const KEPT_SHOWN: usize = 20;

/// `corrections_ignored` as an assistant plan carries it: the count, the
/// count per field and the first stored transaction ids, never the stored or
/// file values (they are cell values the assistant may not see).
fn corrections_projection(items: Option<&Py>) -> Option<Py> {
    let Some(Py::List(items)) = items else {
        return None;
    };
    if items.is_empty() {
        return None;
    }
    let mut fields: BTreeMap<String, i64> = BTreeMap::new();
    let mut ids: Vec<Py> = Vec::new();
    for item in items {
        *fields
            .entry(get(item, "field").map(py_str).unwrap_or_default())
            .or_default() += 1;
        let id = get(item, "transaction_id").cloned().unwrap_or(Py::Null);
        if ids.len() < KEPT_SHOWN && !ids.contains(&id) {
            ids.push(id);
        }
    }
    Some(dict([
        ("count", Py::from(items.len() as i64)),
        (
            "fields",
            dict(
                fields
                    .iter()
                    .map(|(k, n)| (k.as_str(), Py::from(*n)))
                    .collect::<Vec<_>>(),
            ),
        ),
        ("transaction_ids", Py::List(ids)),
    ]))
}

/// `expected.get(key) != version` for an integer version: Python compares a
/// JSON `7`, `7.0` or `True` (for 1) equal to it.
pub fn same_int(value: Option<&Py>, version: i64) -> bool {
    match value {
        Some(Py::Int(number)) => i64::try_from(number.clone()).ok() == Some(version),
        Some(Py::Bool(flag)) => i64::from(*flag) == version,
        Some(Py::Float(number)) => *number == version as f64,
        _ => false,
    }
}

#[cfg(test)]
mod corrections_tests {
    use super::*;

    #[test]
    fn a_plan_names_kept_values_by_field_without_the_values() {
        assert_eq!(corrections_projection(None), None);
        assert_eq!(corrections_projection(Some(&Py::List(vec![]))), None);
        let item = |id: &str, field: &str| {
            dict([
                ("transaction_id", s(id)),
                ("external_id", s("secret-ref")),
                ("field", s(field)),
                ("stored", s("0.1")),
                ("file", s("0.2")),
            ])
        };
        let mut items: Vec<Py> = (0..30).map(|n| item(&format!("t{n}"), "fee")).collect();
        items.push(item("t0", "amount"));
        let kept = corrections_projection(Some(&Py::List(items))).unwrap();
        let text = kassiber_pyjson::dumps(&kept, &kassiber_pyjson::Options::new().sort_keys(true))
            .unwrap();
        assert!(text.starts_with(r#"{"count": 31, "fields": {"amount": 1, "fee": 30}, "transaction_ids": ["t0", "t1""#), "{text}");
        for leaked in ["secret-ref", "0.1", "0.2"] {
            assert!(!text.contains(leaked), "{text}");
        }
        assert!(
            matches!(get(&kept, "transaction_ids"), Some(Py::List(ids)) if ids.len() == KEPT_SHOWN)
        );
    }
}
