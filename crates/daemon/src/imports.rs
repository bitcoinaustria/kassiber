//! Desktop/AI import-run kinds. The core owns row selection and rollback.
use kassiber_envelope::{dict, get, s, set, success, truthy, type_name, AppError};
use kassiber_imports::Operation;
use kassiber_pyjson::{Key, Value};
use kassiber_runtime::store::Book;

use crate::output::{with_request_id, RequestId};
use crate::{Daemon, Handled};

pub const KINDS: &[&str] = &[
    "ui.wallets.inbox_preview",
    "ui.wallets.inbox_plan",
    "ui.wallets.inbox_apply",
    "ui.wallets.inbox_undo",
    "ui.imports.list",
    "ui.imports.rollback",
];

/// The desktop kinds that open one local file, and the argument naming it.
const FILE_KINDS: [(&str, &str); 5] = [
    ("ui.wallets.create", "source_file"),
    ("ui.wallets.import_file", "source_file"),
    ("ui.wallets.import_preview", "source_file"),
    ("internal.document_import.stage", "source_file"),
    ("ui.wallets.ledger_preview", "source_bytes_base64"),
];

/// A file of a Smart Import preview named by `inbox` (the preview's `paths`,
/// its `index` and `digest`) instead of a path, so its own setup starts with
/// it. The selection is read again and a changed file is refused. Desktop
/// requests only: the AI and MCP tools never pass through here.
pub(super) fn resolve_inbox(kind: &str, args: Option<Value>) -> Result<Option<Value>, AppError> {
    let Some((_, target)) = FILE_KINDS.iter().find(|(name, _)| *name == kind) else {
        return Ok(args);
    };
    let Some(selection) = args.as_ref().and_then(|args| get(args, "inbox")) else {
        return Ok(args);
    };
    let invalid = || AppError::new("validation", "Name one file by path or from the preview");
    let source = kassiber_wallets::smart_import::reviewed_source(selection)?;
    let Some(Value::Dict(pairs)) = &args else {
        return Err(invalid());
    };
    let given = |name: &str| pairs.iter().any(|(key, _)| *key == Key::from(name));
    if given(target) || given("token") {
        return Err(invalid());
    }
    let mut args: Vec<_> = pairs
        .iter()
        .filter(|(key, _)| *key != Key::from("inbox"))
        .cloned()
        .collect();
    if *target == "source_bytes_base64" {
        let name = source.path.file_name().unwrap_or_default();
        args.push((Key::from(*target), s(source.encoded())));
        args.push((
            Key::from("filename"),
            s(name.to_string_lossy().into_owned()),
        ));
    } else {
        let path = source.path.to_str().ok_or_else(invalid)?;
        args.push((Key::from(*target), s(path)));
    }
    Ok(Some(Value::Dict(args)))
}

pub(super) fn optional_string(args: &Value, key: &str) -> Result<Option<String>, AppError> {
    match get(args, key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Str(text)) => {
            let text = kassiber_pytext::strip_py(text);
            let text = text.as_str().ok_or_else(|| {
                let points = text.code_points().collect::<Vec<_>>();
                let start = points
                    .iter()
                    .position(|p| (0xd800..=0xdfff).contains(p))
                    .expect("surrogate");
                let end = start
                    + points[start..]
                        .iter()
                        .take_while(|p| (0xd800..=0xdfff).contains(*p))
                        .count();
                let description = if end == start + 1 {
                    format!("character '\\u{:04x}' in position {start}", points[start])
                } else {
                    format!("characters in position {start}-{}", end - 1)
                };
                AppError::new(
                    "internal_error",
                    format!("'utf-8' codec can't encode {description}: surrogates not allowed"),
                )
            })?;
            Ok((!text.is_empty()).then(|| text.to_owned()))
        }
        Some(value) => Err(
            AppError::new("validation", format!("{key} must be a string"))
                .with_details(dict([("type", s(type_name(value)))])),
        ),
    }
}

/// `_imports_list_payload(conn, args)`: the active book's import runs,
/// newest first.
pub(crate) fn list(
    book: &mut dyn Book,
    args: &Value,
    include_sources: bool,
) -> Result<Value, AppError> {
    let (_, profile_id) = book.resolve_scope(None, None)?;
    let wallet = optional_string(args, "wallet")?;
    let limit = get(args, "limit").cloned().unwrap_or(Value::Null);
    if get(args, "history") == Some(&Value::Bool(true)) {
        if wallet.is_some() {
            return Err(AppError::new(
                "validation",
                "Whole imports can span wallets. Omit the wallet to list history.",
            ));
        }
        let history = book.import_runs(Operation::History {
            include_sources,
            profile_id,
            limit,
            before: optional_string(args, "before")?,
        })?;
        return Ok(dict([("history", history)]));
    }
    if optional_string(args, "before")?.is_some() {
        return Err(AppError::new(
            "validation",
            "The before cursor requires import history.",
        ));
    }
    let batches = book.import_runs(Operation::List {
        profile_id,
        wallet,
        limit,
    })?;
    Ok(dict([("batches", batches)]))
}

pub(super) fn handle(
    daemon: &mut Daemon,
    kind: &str,
    args: Option<&Value>,
    request_id: &RequestId,
) -> Handled {
    if let Some(locked) = daemon.open_lazily(request_id)? {
        return Ok((Some(locked), false));
    }
    let empty = dict::<&str>([]);
    let args = match args {
        None | Some(Value::Null) => &empty,
        Some(value @ Value::Dict(_)) => value,
        Some(value) => {
            return Err(AppError::new("validation", "daemon args must be an object")
                .with_details(dict([("type", s(type_name(value)))]))
                .into())
        }
    };
    let book = daemon.book.as_mut().expect("opened book");
    if kind == "ui.wallets.inbox_preview" {
        let payload = kassiber_wallets::smart_import::preview(get(args, "paths"), true)?;
        return Ok((
            Some(with_request_id(success(kind, payload), request_id)),
            false,
        ));
    }
    if matches!(kind, "ui.wallets.inbox_plan" | "ui.wallets.inbox_apply") {
        let apply = kind == "ui.wallets.inbox_apply";
        if get(args, "files").is_none() {
            return Err(AppError::new("validation", "Inspect the selected files first.").into());
        }
        // The session goes on: it remembers how to take the import back.
        let payload = book.inbox_batch(args, apply)?;
        return Ok((
            Some(with_request_id(success(kind, payload), request_id)),
            false,
        ));
    }
    if kind == "ui.wallets.inbox_undo" {
        let id = optional_string(args, "undo")?;
        let known = |key: &Key| *key == Key::from("undo") || *key == Key::from("confirm");
        let fields = matches!(args, Value::Dict(pairs) if pairs.iter().all(|(key, _)| known(key)));
        let (Some(id), Some(Value::Bool(true)), true) = (id, get(args, "confirm"), fields) else {
            return Err(AppError::new(
                "validation",
                "Name the import to undo by its undo id and confirm it.",
            )
            .into());
        };
        let payload = book.inbox_undo(&id)?;
        return Ok((
            Some(with_request_id(success(kind, payload), request_id)),
            false,
        ));
    }
    let payload = if kind == "ui.imports.list" {
        list(book.as_mut(), args, true)?
    } else {
        let (_, profile_id) = book.resolve_scope(None, None)?;
        let batch = optional_string(args, "batch")?.ok_or_else(|| {
            AppError::new("validation", "Import run is required.").with_hint("Enter import run.")
        })?;
        let dry_run = get(args, "dry_run").is_some_and(truthy);
        if dry_run || get(args, "confirm") != Some(&s("DELETE")) {
            let mut plan = book.import_runs(Operation::Plan { profile_id, batch })?;
            if !dry_run {
                return Err(AppError::new(
                    "validation",
                    "ui.imports.rollback requires confirm='DELETE'",
                )
                .with_hint("Show the rollback plan and let the user confirm before deleting.")
                .with_details(dict([(
                    "transactions_to_delete",
                    get(&plan, "transactions_to_delete")
                        .cloned()
                        .unwrap_or(Value::Null),
                )]))
                .into());
            }
            set(&mut plan, "applied", Value::Bool(false));
            plan
        } else {
            let plan_digest = optional_string(args, "plan_digest")?.ok_or_else(|| {
                AppError::new(
                    "validation",
                    "Preview this rollback and supply its plan_digest.",
                )
            })?;
            let mut payload = book.import_runs(Operation::Rollback {
                profile_id,
                batch,
                plan_digest,
            })?;
            set(&mut payload, "applied", Value::Bool(true));
            payload
        }
    };
    // Whole-import Undo refreshes the open book just like inbox Undo.
    // Only the legacy single-run rollback needs to close the daemon.
    let shutdown = get(&payload, "applied") == Some(&Value::Bool(true))
        && get(&payload, "whole_import") != Some(&Value::Bool(true));
    Ok((
        Some(with_request_id(success(kind, payload), request_id)),
        shutdown,
    ))
}
