//! Explicit desktop invocations. Private histories use only an explicitly chosen path.
use kassiber_envelope::{get, AppError};
use kassiber_extensions::records;
use kassiber_extensions::{
    sdk::{ui::MODULE_BYTES, Input},
    Extension,
};
use kassiber_pyjson::{Key, Value};
use std::path::Path;

pub const KINDS: &[&str] = &[
    "ui.extensions.inspect",
    "ui.extensions.run",
    "ui.extensions.preview",
    "ui.extensions.apply",
    "ui.extensions.share",
    "ui.extensions.upgrade",
    "ui.extensions.erase",
    "ui.extensions.recover",
];

fn invalid() -> AppError {
    AppError::new("validation", "Invalid extension page request")
}

fn refused(message: &'static str) -> AppError {
    let code = match message {
        kassiber_extensions::journal::DURABILITY_UNCERTAIN => "extension_durability_uncertain",
        _ => "extension_error",
    };
    AppError::new(code, message)
}

pub fn handle(kind: &str, args: Option<&Value>) -> Result<Value, AppError> {
    let Some(args @ Value::Dict(pairs)) = args else {
        return Err(invalid());
    };
    let allowed: &[&str] = match kind {
        "ui.extensions.inspect" => &["module_base64"],
        "ui.extensions.run" => &["module_base64", "sha256", "action", "input_base64"],
        "ui.extensions.preview" => &[
            "history_mode",
            "module_base64",
            "sha256",
            "action",
            "input_base64",
            "state",
            "passphrase_secret",
            "grant",
        ],
        "ui.extensions.apply" => &[
            "history_mode",
            "module_base64",
            "sha256",
            "action",
            "input_base64",
            "state",
            "passphrase_secret",
            "grant",
            "approval",
        ],
        "ui.extensions.share" => &[
            "state",
            "passphrase_secret",
            "destination",
            "record_key",
            "document",
            "confirmation",
            "approval",
        ],
        "ui.extensions.recover" => &["state", "passphrase_secret", "destination", "approval"],
        "ui.extensions.erase" => &["state", "passphrase_secret", "record_key", "approval"],
        "ui.extensions.upgrade" => &[
            "module_base64",
            "sha256",
            "state",
            "passphrase_secret",
            "destination",
            "access",
            "approval",
        ],
        _ => return Err(invalid()),
    };
    if pairs.iter().any(|(key, value)| {
        !matches!(key, Key::Str(k) if k.as_str().is_some_and(|s| allowed.contains(&s)))
            || !matches!(value, Value::Str(s) if s.as_str().is_some())
    }) {
        return Err(invalid());
    }
    let string = |key| match get(args, key) {
        Some(Value::Str(s)) => s.as_str().ok_or_else(invalid),
        _ => Err(invalid()),
    };
    let optional = |key| get(args, key).map(|_| string(key)).transpose();
    let reply = |v: serde_json::Value| {
        let json = v.to_string();
        if json.len() > 512 * 1024 {
            return Err(refused("History review exceeds desktop limits"));
        }
        kassiber_pytext::loads(&json).map_err(|_| invalid())
    };
    let source = || string("state").map(Path::new);
    let destination = || string("destination").map(Path::new);
    let secret = || string("passphrase_secret");
    let approval = optional("approval")?;
    // Keep host-only operations ahead of any module lookup or validation.
    match kind {
        "ui.extensions.share" => {
            return reply(
                records::Share {
                    source: source()?,
                    destination: destination()?,
                    key: string("record_key")?,
                    format: string("document")?,
                    confirmation: optional("confirmation")?.map(Path::new),
                    approval,
                }
                .execute(secret()?)
                .map_err(refused)?,
            )
        }
        "ui.extensions.erase" => {
            return reply(
                records::erase_for_desktop(source()?, string("record_key")?, secret()?, approval)
                    .map_err(refused)?,
            )
        }
        "ui.extensions.recover" => {
            return reply(
                records::export_recovery(source()?, destination()?, secret()?, approval)
                    .map_err(refused)?,
            )
        }
        _ => {}
    }
    let bytes = Input::File(string("module_base64")?.to_owned())
        .bytes()
        .map_err(|_| invalid())?;
    if bytes.len() > MODULE_BYTES {
        return Err(invalid());
    }
    let ext = Extension::validate(&bytes).map_err(refused)?;
    if kind == "ui.extensions.upgrade" {
        if ext.inspect().sha256 != string("sha256")? {
            return Err(invalid());
        }
        return reply(
            records::Upgrade {
                source: source()?,
                destination: destination()?,
                candidate: &ext,
                access: optional("access")?,
                approval,
            }
            .execute(secret()?)
            .map_err(refused)?,
        );
    }
    let payload = if kind == "ui.extensions.inspect" {
        serde_json::to_string(&ext.inspect())
    } else if matches!(kind, "ui.extensions.preview" | "ui.extensions.apply") {
        use kassiber_extensions::{journal::Source, records::Invocation, sdk::ui::FILE_BYTES};
        if ext.inspect().sha256 != string("sha256")? {
            return Err(invalid());
        }
        let data = optional("input_base64")?
            .map(|s| Input::File(s.into()).bytes())
            .transpose()
            .map_err(|_| invalid())?;
        if data.as_ref().is_some_and(|b| b.len() > FILE_BYTES) {
            return Err(invalid());
        }
        let mut reader = data.as_deref().unwrap_or_default();
        let mode = match string("history_mode")? {
            "open" => records::HistoryMode::Open,
            "create" => records::HistoryMode::Create,
            _ => return Err(invalid()),
        };
        let review = Invocation {
            name: string("action")?,
            state: std::path::Path::new(string("state")?),
            input: data.as_ref().map(|_| Source::Stream(&mut reader)),
            grant: optional("grant")?,
            approval: (kind == "ui.extensions.apply")
                .then(|| string("approval"))
                .transpose()?,
        }
        .execute_in(&ext, string("passphrase_secret")?, mode)
        .map_err(refused)?;
        serde_json::to_string(&review)
    } else {
        let input = match get(args, "input_base64") {
            Some(_) => Input::File(string("input_base64")?.to_owned()),
            None => Input::None,
        };
        let result = ext
            .run_page(string("sha256")?, string("action")?, input)
            .map_err(refused)?;
        serde_json::to_string(&result)
    };
    kassiber_pytext::loads(&payload.map_err(|_| invalid())?).map_err(|_| invalid())
}

#[test]
fn published_writes_have_a_distinct_non_retryable_error() {
    let published = refused(kassiber_extensions::journal::DURABILITY_UNCERTAIN);
    assert_eq!(published.code, "extension_durability_uncertain");
    assert!(!published.retryable);
    assert_eq!(
        refused("Cannot save encrypted extension history").code,
        "extension_error"
    );
}
