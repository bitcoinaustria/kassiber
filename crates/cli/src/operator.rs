//! What the operator broker needs from the CLI grammar
//! (`kassiber/operator/service.py` `_parse_argv`).
//!
//! The broker classifies a submitted command line with the same argparse
//! emulation the CLI runs, so admission, the child and a direct run agree on
//! which leaf a command is, which capability it needs, and which book-scope
//! destinations it declares (Python tests `hasattr(parsed, "workspace")`).

use crate::argparse::{parse_args, Context};
use kassiber_envelope::{command_path, dict, s, AppError};
use kassiber_pyjson::{PyStr, Value};
use kassiber_runtime::capabilities::{cli_capability, Capability};
use kassiber_setup::agent_access::{grant_allows, narrower_grant, GRANTS};
use std::path::PathBuf;

/// A classified command line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Classification {
    /// `command_path(args)`: `transactions.list`.
    pub command_path: String,
    pub capability: Capability,
    /// Whether the leaf declares `--workspace`, and its value when given.
    pub workspace: Option<Option<String>>,
    pub profile: Option<Option<String>>,
    /// `bool(getattr(parsed, "install", False))`.
    pub install: bool,
    /// The global project locators, empty strings included.
    pub data_root: Option<String>,
    pub project: Option<String>,
    pub env_file: Option<String>,
}

fn text(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::Str(text)) => Some(text.as_str().unwrap_or_default().to_owned()),
        _ => None,
    }
}

/// `_parse_argv(argv)`. A command line argparse refuses (or answers with
/// help or a version) is `operator_invalid_command`; a leaf without a
/// capability is `operator_unclassified_command`.
pub fn classify(argv: &[String]) -> Result<Classification, AppError> {
    let namespace = parse_args(
        argv,
        Context {
            width: 78,
            version: "",
        },
    )
    .map_err(|_| {
        AppError::new(
            "operator_invalid_command",
            "the broker received invalid command arguments",
        )
    })?;
    let path = command_path(|name| namespace.text(name));
    let Some(mut capability) = cli_capability(&path) else {
        return Err(AppError::new(
            "operator_unclassified_command",
            "the broker received an unclassified command",
        )
        .with_hint("Upgrade Kassiber or classify the command before brokered use.")
        .with_details(kassiber_envelope::dict([(
            "command",
            kassiber_envelope::s(path.as_str()),
        )])));
    };
    if path == "mcp.call" {
        // One command line runs any agent tool (#686): the lease must cover
        // the tool's own class and any grant the call claims (which lets a
        // read refresh journals), not just the `mcp call` entry's baseline.
        capability =
            kassiber_mcp::tools::call_capability(namespace.text("tool"), namespace.text("grant"));
    }
    let scope = |name: &str| {
        namespace
            .has(name)
            .then(|| namespace.text(name).map(str::to_owned))
    };
    Ok(Classification {
        workspace: scope("workspace"),
        profile: scope("profile"),
        install: namespace
            .get("install")
            .is_some_and(kassiber_envelope::truthy),
        data_root: text(namespace.get("data_root")),
        project: text(namespace.get("project")),
        env_file: text(namespace.get("env_file")),
        command_path: path,
        capability,
    })
}

fn agent_access_path(preference_env: &[(String, String)]) -> Result<PathBuf, AppError> {
    if let Some((_, path)) = preference_env
        .iter()
        .find(|(key, _)| key == "KASSIBER_AGENT_ACCESS_FILE")
    {
        return Ok(PathBuf::from(path));
    }
    let context = kassiber_paths::Context::from_env()
        .map_err(|error| AppError::new(error.code, error.message.to_string()))?;
    kassiber_setup::agent_access::preference_path(&context)
}

fn effective_desktop_grant(recorded_grant: &str, lease_capability: Capability) -> &'static str {
    let known = |name: &str| GRANTS.iter().copied().find(|candidate| *candidate == name);
    let leased = known(lease_capability.as_str()).unwrap_or("read");
    let recorded = known(recorded_grant).unwrap_or("read");
    let narrowed = narrower_grant(recorded, leased);
    known(narrowed).unwrap_or("read")
}

/// Build the broker-side MCP tool catalog and instructions for a desktop agent
/// session using this binary's tool definitions and the session's preference
/// file (so Demo mode uses its own `agent-access.json`).
pub fn desktop_mcp_descriptor(
    lease_capability: Capability,
    preference_env: &[(String, String)],
) -> Result<Value, AppError> {
    let status = agent_access_path(preference_env)
        .map(|path| kassiber_setup::agent_access::read(&path))
        .unwrap_or_default();
    let grant = effective_desktop_grant(status.grant, lease_capability);
    let mcp_available = status.mcp_enabled && status.ai_features_enabled != Some(false);
    Ok(dict([
        (
            "instructions",
            s(kassiber_mcp::tools::instructions_for(grant).as_str()),
        ),
        (
            "tools",
            Value::List(kassiber_mcp::tools::tool_definitions(
                grant,
                status.agent_access,
            )),
        ),
        ("grant", s(grant)),
        ("agent_access", s(status.agent_access)),
        ("mcp_available", Value::Bool(mcp_available)),
    ]))
}

/// Validate a forward-only desktop MCP tool call against this broker build's
/// tool catalog, grant, access mode, and lease capability, returning the
/// effective `--grant` value to pass to `kassiber mcp call`.
pub fn validate_desktop_mcp_call(
    tool_name: &str,
    arguments: &Value,
    lease_capability: Capability,
    preference_env: &[(String, String)],
) -> Result<String, AppError> {
    let path = agent_access_path(preference_env)?;
    let status = kassiber_setup::agent_access::require_mcp_access(&path)?;
    let name = PyStr::from(tool_name);
    let Some(tool) = kassiber_mcp::tools::entry_for(&name) else {
        return Err(AppError::new(
            "unknown_tool",
            format!("unknown Kassiber MCP tool: {tool_name}"),
        ));
    };
    if let Some(refusal) = kassiber_mcp::tools::refusal_for(tool, status.grant, status.agent_access)
    {
        return Err(refusal);
    }
    let effective = effective_desktop_grant(status.grant, lease_capability);
    let required = tool.required.as_str();
    if !grant_allows(effective, required) {
        return Err(AppError::new(
            "interaction_required",
            format!("the operator lease does not cover {}", tool.name),
        )
        .with_hint(
            "Ask the user to stop and restart Access to this book in Kassiber (Settings, Assistant, External agents) after updating their grant, then retry.",
        )
        .with_details(dict([
            ("reason", s("operator_capability_insufficient")),
            ("required", s(required)),
            ("leased", s(lease_capability.as_str())),
        ]))
        .retryable(true));
    }
    kassiber_ai::validate::validate_arguments(tool.entry, arguments).map_err(
        |error| match error {
            kassiber_ai::ToolError::App(error) => error,
            kassiber_ai::ToolError::Busy | kassiber_ai::ToolError::Unexpected => {
                AppError::new("tool_error", "The Kassiber tool failed unexpectedly")
            }
        },
    )?;
    Ok(effective.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn leaves_scope_and_locators_are_reported() {
        let parsed = classify(&argv(&[
            "--data-root",
            "/book",
            "--machine",
            "transactions",
            "list",
            "--workspace",
            "w",
        ]))
        .unwrap();
        assert_eq!(parsed.command_path, "transactions.list");
        assert_eq!(parsed.capability, Capability::Read);
        assert_eq!(parsed.workspace, Some(Some("w".into())));
        assert_eq!(parsed.profile, Some(None));
        assert_eq!(parsed.data_root.as_deref(), Some("/book"));
        assert_eq!(parsed.project, None);
        let status = classify(&argv(&["status"])).unwrap();
        assert_eq!((status.workspace, status.profile), (None, None));
        for refused in [
            &["--definitely-invalid"][..],
            &["--help"],
            &["--version"],
            &[],
        ] {
            assert_eq!(
                classify(&argv(refused)).unwrap_err().code,
                "operator_invalid_command",
                "{refused:?}"
            );
        }
        let install = classify(&argv(&["backup", "import", "a.kassiber", "--install"])).unwrap();
        assert!(install.install);
        assert_eq!(install.capability, Capability::Admin);
    }

    #[test]
    fn an_mcp_call_takes_its_tools_class_and_any_claimed_grant() {
        let call = |tool: &str, extra: &[&str]| {
            let mut items = vec!["--machine", "mcp", "call", "--tool", tool];
            items.extend_from_slice(extra);
            classify(&argv(&items)).unwrap().capability
        };
        assert_eq!(call("status", &[]), Capability::Read);
        assert_eq!(call("journals_process", &[]), Capability::Operator);
        assert_eq!(
            call("transactions_metadata_update", &[]),
            Capability::AccountingDecisions
        );
        assert_eq!(
            call("status", &["--grant", "operator"]),
            Capability::Operator
        );
    }

    #[test]
    fn source_funds_bank_lines_leaves_classify_under_their_own_capability() {
        for (leaf, extra, expected) in [
            ("list", &[][..], Capability::Read),
            ("suggest", &[][..], Capability::Read),
            (
                "accept",
                &["--transaction", "t", "--line", "l"][..],
                Capability::AccountingDecisions,
            ),
            (
                "reject",
                &["--transaction", "t", "--line", "l"][..],
                Capability::AccountingDecisions,
            ),
        ] {
            let mut items = vec!["--machine", "source-funds", "bank-lines", leaf];
            items.extend_from_slice(extra);
            let parsed =
                classify(&argv(&items)).unwrap_or_else(|error| panic!("{leaf}: {error:?}"));
            assert_eq!(
                parsed.command_path,
                format!("source-funds.bank-lines.{leaf}")
            );
            assert_eq!(parsed.capability, expected, "{leaf}");
        }
    }

    /// Every nested subcommand destination in the grammar must extend the
    /// command path, or its leaves collapse onto the group (which has no
    /// capability entry, so the broker refuses them and the envelope kind
    /// loses the leaf).
    #[test]
    fn every_subcommand_destination_extends_the_command_path() {
        let known: Vec<&str> = std::iter::once("command")
            .chain(kassiber_envelope::KIND_SUBCOMMAND_ATTRS.iter().copied())
            .chain(
                kassiber_envelope::COMMAND_PATH_ONLY_SUBCOMMAND_ATTRS
                    .iter()
                    .copied(),
            )
            .collect();
        let missing: Vec<&str> = crate::spec::parsers()
            .iter()
            .flat_map(|parser| parser.actions.iter())
            .filter(|action| action.subparsers.is_some())
            .filter_map(|action| action.dest)
            .filter(|dest| !known.contains(dest))
            .collect();
        assert!(missing.is_empty(), "{missing:?}");
    }

    /// Each `wallets checkpoints` leaf reaches the broker under its own path
    /// and capability, not the bare group (which has none).
    #[test]
    fn wallets_checkpoints_leaves_classify_under_their_own_capability() {
        for (leaf, extra, expected) in [
            ("list", &[][..], Capability::Read),
            (
                "add",
                &["--wallet", "w", "--btc", "1", "--date", "2025-01-01"][..],
                Capability::Operator,
            ),
            ("remove", &["--id", "c"][..], Capability::Operator),
            ("import", &["--file", "c.csv"][..], Capability::Operator),
            ("export", &[][..], Capability::Operator),
            ("trace", &["--wallet", "w"][..], Capability::Read),
            ("check", &["--wallet", "w"][..], Capability::Operator),
        ] {
            let mut items = vec!["--machine", "wallets", "checkpoints", leaf];
            items.extend_from_slice(extra);
            let parsed =
                classify(&argv(&items)).unwrap_or_else(|error| panic!("{leaf}: {error:?}"));
            assert_eq!(parsed.command_path, format!("wallets.checkpoints.{leaf}"));
            assert_eq!(parsed.capability, expected, "{leaf}");
        }
    }
}
