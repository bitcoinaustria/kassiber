//! CLI transport only. The extension host owns validation and execution.
use crate::argparse::Namespace;
use kassiber_envelope::{dict, get, s, AppError};
use kassiber_extensions::{
    registry,
    sdk::{Input, Observation, Scope},
};
use kassiber_pyjson::Value;
use kassiber_runtime::store::Book;
use kassiber_transactions::listing::Options;
use std::path::Path;

pub fn direct(command: &str) -> bool {
    command.starts_with("ext.") && !crate::describe::needs_database(command)
}

fn error(message: &'static str) -> AppError {
    AppError::new("extension_error", message)
}

fn argument<'a>(ns: &'a Namespace, key: &str) -> Result<&'a str, AppError> {
    ns.text(key)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| error("Expected a non-empty extension argument"))
}

macro_rules! payload {
    ($value:expr) => {{
        let text = serde_json::to_string(&$value).map_err(|_| error("Cannot serialize preview"))?;
        kassiber_pytext::loads(&text).map_err(|_| error("Cannot encode preview"))
    }};
}

pub fn execute(
    command: &str,
    ns: &Namespace,
    stdin: &mut dyn std::io::Read,
) -> Result<Value, AppError> {
    let dir = || argument(ns, "directory").map(Path::new);
    let file = || argument(ns, "file").map(Path::new);
    let pin = || argument(ns, "sha256");
    match command {
        "ext.prompt" => {
            use kassiber_ai::authoring::{prompt, MAX_REQUEST_BYTES};
            use std::io::Read;
            let mut buffer = String::new();
            let mut request = argument(ns, "request")?;
            if request == "-" {
                stdin
                    .take(MAX_REQUEST_BYTES as u64 + 1)
                    .read_to_string(&mut buffer)
                    .map_err(|_| error("Expected a UTF-8 extension request"))?;
                request = &buffer;
            }
            Ok(dict([("prompt", s(prompt(request).map_err(error)?))]))
        }
        "ext.new" => {
            registry::scaffold(dir()?, Path::new(argument(ns, "sdk")?)).map_err(error)?;
            Ok(dict([("created", Value::Bool(true))]))
        }
        "ext.list" => Ok(dict([(
            "installed",
            Value::List(
                registry::list(dir()?)
                    .map_err(error)?
                    .iter()
                    .map(|p| s(p.as_str()))
                    .collect(),
            ),
        )])),
        "ext.uninstall" => {
            registry::uninstall(dir()?, pin()?).map_err(error)?;
            Ok(dict([("removed", s(pin()?))]))
        }
        "ext.validate" => payload!(registry::inspect(file()?).map_err(error)?.inspect()),
        "ext.install" => payload!(registry::install(dir()?, file()?, pin()?)
            .map_err(error)?
            .inspect()),
        "ext.preview" | "ext.apply" | "ext.recover" | "ext.share" | "ext.upgrade" | "ext.erase" => {
            use kassiber_extensions::records::{self, Invocation, Share, Upgrade};
            let Some(Value::Int(fd)) = ns.get("passphrase_fd") else {
                return Err(error("Expected --passphrase-fd"));
            };
            let fd =
                i32::try_from(fd.clone()).map_err(|_| error("Invalid passphrase descriptor"))?;
            use kassiber_extensions::journal::Source;
            if ns.text("input") == Some("-") && fd == 0 {
                return Err(error("Use a separate descriptor for the passphrase"));
            }
            // Borrow stdin. Adopting fd 0 would close it before the worker
            // launch and allow its private pipe to reuse that descriptor.
            let secret = match fd {
                0 => kassiber_secrets::read_passphrase(&mut *stdin),
                3.. => kassiber_secrets::read_passphrase_from_fd(fd),
                _ => return Err(error("Use stdin or a dedicated passphrase descriptor")),
            }
            .map_err(kassiber_secrets::service::storage_error)?;
            let state = Path::new(argument(ns, "state")?);
            let destination = || argument(ns, "destination").map(Path::new);
            if command == "ext.erase" {
                return payload!(records::erase(
                    state,
                    argument(ns, "record_key")?,
                    secret.expose(),
                    ns.text("approval")
                )
                .map_err(error)?);
            }
            if command == "ext.recover" {
                return payload!(records::recover(state, secret.expose()).map_err(error)?);
            }
            if command == "ext.share" {
                return payload!(Share {
                    source: state,
                    destination: destination()?,
                    key: argument(ns, "record_key")?,
                    format: argument(ns, "document")?,
                    confirmation: ns.text("confirm_terms").map(Path::new),
                    approval: ns.text("approval")
                }
                .execute(secret.expose())
                .map_err(error)?);
            }
            let extension = registry::load(dir()?, pin()?).map_err(error)?;
            if command == "ext.upgrade" {
                return payload!(Upgrade {
                    source: state,
                    destination: destination()?,
                    candidate: &extension,
                    access: ns.text("access"),
                    approval: ns.text("approval")
                }
                .execute(secret.expose())
                .map_err(error)?);
            }
            let input = match ns.text("input") {
                Some("-") => Some(Source::Stream(stdin)),
                Some(path) => Some(Source::File(Path::new(path))),
                None => None,
            };
            let approval = (command == "ext.apply")
                .then(|| argument(ns, "approval"))
                .transpose()?;
            let grant = ns.text("grant");
            if extension.inspect().manifest.records.is_some() {
                if ns.flag("allow_artifact") {
                    return Err(error("Typed records cannot return arbitrary artifacts"));
                }
                return payload!(Invocation {
                    name: argument(ns, "action")?,
                    state,
                    input,
                    grant,
                    approval
                }
                .execute(&extension, secret.expose())
                .map_err(error)?);
            }
            if grant.is_some() {
                return Err(error("Legacy journals do not support partial grants"));
            }
            payload!(kassiber_extensions::journal::execute(
                &extension,
                argument(ns, "action")?,
                Path::new(argument(ns, "state")?),
                input,
                secret.expose(),
                approval,
                ns.flag("allow_artifact"),
            )
            .map_err(error)?)
        }
        "ext.run" | "ext.test" => {
            let extension = if command == "ext.test" {
                registry::inspect(file()?)
            } else {
                registry::load(dir()?, pin()?)
            }
            .map_err(error)?;
            let name = argument(ns, "action")?;
            let input = match ns.text("input") {
                None => Input::None,
                Some(path) => {
                    extension.action(name, Scope::File).map_err(error)?;
                    registry::input(Path::new(path)).map_err(error)?
                }
            };
            let preview = if ns.supplied("draft_source_sha256") {
                let source = ns.text("draft_source_sha256").unwrap_or_default();
                extension.run_with_draft_source(name, input, source)
            } else {
                extension.run(name, input)
            };
            payload!(preview.map_err(error)?)
        }
        _ => Err(error("Unknown extension command")),
    }
}

pub fn report(book: &mut dyn Book, ns: &Namespace) -> Result<Value, AppError> {
    let extension = registry::load(
        Path::new(argument(ns, "directory")?),
        argument(ns, "sha256")?,
    )
    .map_err(error)?;
    let name = argument(ns, "action")?;
    let grant = extension
        .authorize_wallet(name, argument(ns, "fields")?, ns.flag("allow_artifact"))
        .map_err(error)?;
    for key in ["workspace", "profile", "wallet"] {
        argument(ns, key)?;
    }
    let page = book.transactions(
        ns.get("workspace"),
        ns.get("profile"),
        &Options {
            wallet: Some(argument(ns, "wallet")?.into()),
            limit: Some(1000),
            start: ns.text("start").map(str::to_owned),
            end: ns.text("end").map(str::to_owned),
            order: Some("asc".into()),
            ..Options::default()
        },
    )?;
    if get(&page, "has_more") != Some(&Value::Bool(false)) {
        return Err(error(
            "More than 1000 observations, narrow --start and --end",
        ));
    }
    let Some(Value::List(rows)) = get(&page, "records") else {
        return Err(error("Missing wallet data"));
    };
    let observations = rows.iter().map(project).collect::<Result<Vec<_>, _>>()?;
    payload!(grant.run(observations).map_err(error)?)
}

fn project(row: &Value) -> Result<Observation, AppError> {
    let invalid = || error("Unsupported wallet observation");
    let text = |key| match get(row, key) {
        Some(Value::Str(v)) => v.as_str().map(str::to_owned).ok_or_else(invalid),
        _ => Err(invalid()),
    };
    let integer = |key| match get(row, key) {
        Some(Value::Int(v)) => Ok(v.to_string()),
        _ => Err(invalid()),
    };
    let Some(Value::Bool(excluded)) = get(row, "excluded") else {
        return Err(invalid());
    };
    Ok(Observation {
        occurred_at: Some(text("occurred_at")?),
        asset: Some(text("asset")?),
        direction: Some(text("direction")?),
        amount_msat: Some(integer("amount_msat")?),
        fee_msat: Some(integer("fee_msat")?),
        excluded: Some(*excluded),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wallet_fields_are_an_exact_allowlist() {
        let row = kassiber_pytext::loads(
            r#"{
            "occurred_at":"2026-03-01T10:00:00Z","asset":"BTC","direction":"inbound",
            "amount_msat":9007199254740993,"amount":90071.99,"fee_msat":7,"excluded":true,
            "external_id":"private","note":"private","wallet":"private","raw_json":"private",
            "tags":["private"],"pricing_external_ref":"private","description":"private"
        }"#,
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(project(&row).unwrap()).unwrap(),
            serde_json::json!({
                "occurred_at":"2026-03-01T10:00:00Z","asset":"BTC","direction":"inbound",
                "amount_msat":"9007199254740993","fee_msat":"7","excluded":true
            })
        );
    }
    #[test]
    fn only_a_wallet_report_uses_a_book_and_no_extension_is_an_agent_tool() {
        let leaves = crate::describe::leaves()
            .into_iter()
            .map(|l| l.dotted())
            .filter(|name| name.starts_with("ext."))
            .collect::<Vec<_>>();
        assert!(leaves.iter().any(|name| name == "ext.run"));
        assert!(leaves.iter().any(|name| name == "ext.report"));
        for name in leaves {
            assert_eq!(direct(&name), name != "ext.report");
            assert!(kassiber_ai::get_tool(&name).is_none());
            assert!(
                kassiber_mcp::tools::entry_for(&kassiber_pyjson::PyStr::from(name.as_str()))
                    .is_none()
            );
            assert!(kassiber_runtime::capabilities::daemon_capability(&name).is_none());
        }
    }
}
