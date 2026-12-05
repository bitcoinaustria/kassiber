//! What the service needs from the rest of Kassiber, as one seam.
//!
//! Python's service imports `canonical_project`, `acquire_project_ownership`,
//! `open_db`, the mode functions, argparse and the path resolver directly,
//! and its tests patch them. Here they come through [`Backend`], which the
//! binary implements over the storage crates and the tests implement with
//! fakes. The runner that launches children is a separate seam
//! ([`Runner`]).

use crate::error::{Error, Result};
use kassiber_ownership::CanonicalProject;
use kassiber_pyjson::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// The only preference-file environment overrides a desktop agent session may
/// carry into brokered MCP workers (used by Demo mode and isolated tests).
pub const ALLOWED_PREFERENCE_ENV_KEYS: [&str; 3] = [
    "KASSIBER_AGENT_ACCESS_FILE",
    "KASSIBER_OFFLINE_PREFERENCE_FILE",
    "KASSIBER_WALLET_BACKEND_LOOKUP_FILE",
];

/// Validate a desktop agent session's preference-file overrides: allowlisted
/// keys only, no duplicates, non-empty absolute paths without NUL bytes.
pub fn validate_preference_env(entries: &[(String, String)]) -> Result<()> {
    let mut seen = HashSet::new();
    for (key, value) in entries {
        if !ALLOWED_PREFERENCE_ENV_KEYS.contains(&key.as_str())
            || !seen.insert(key.as_str())
            || value.is_empty()
            || value.chars().count() > 4096
            || value.contains('\0')
            || !Path::new(value).is_absolute()
        {
            return Err(Error::App(kassiber_envelope::AppError::new(
                "operator_protocol_error",
                "invalid broker preference environment override",
            )));
        }
    }
    Ok(())
}

/// `Capability` (`command_capabilities.py`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Capability {
    Read,
    Operator,
    AccountingDecisions,
    Admin,
}

impl Capability {
    pub fn as_str(self) -> &'static str {
        match self {
            Capability::Read => "read",
            Capability::Operator => "operator",
            Capability::AccountingDecisions => "accounting_decisions",
            Capability::Admin => "admin",
        }
    }

    /// `Capability(value)`.
    pub fn parse(value: &str) -> Option<Capability> {
        Some(match value {
            "read" => Capability::Read,
            "operator" => Capability::Operator,
            "accounting_decisions" => Capability::AccountingDecisions,
            "admin" => Capability::Admin,
            _ => return None,
        })
    }

    fn order(self) -> u8 {
        match self {
            Capability::Read => 1,
            Capability::Operator => 2,
            Capability::AccountingDecisions => 3,
            Capability::Admin => 4,
        }
    }

    /// `capability_allows(granted, required)`: cumulative, and never admin.
    pub fn allows(granted: Capability, required: Capability) -> bool {
        if required == Capability::Admin || granted == Capability::Admin {
            return false;
        }
        granted.order() >= required.order()
    }
}

/// `_parse_argv(argv)`: the command path, its capability, and the parsed
/// destinations admission reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Classified {
    pub command_path: String,
    pub capability: Capability,
    /// `hasattr(parsed, "workspace")` and its value when truthy.
    pub workspace: Option<Option<String>>,
    pub profile: Option<Option<String>>,
    /// `bool(getattr(parsed, "install", False))`.
    pub install: bool,
    /// `getattr(parsed, name, None)`, empty strings included.
    pub data_root: Option<String>,
    pub project: Option<String>,
    pub env_file: Option<String>,
}

/// A held broker ownership lease (`ProjectOwnerLease`).
pub trait Owner: Send {
    /// `add_alias(project)`: also hold this path's locks.
    fn add_alias(&mut self, project: &CanonicalProject) -> Result<()>;
    /// `duplicate_for_child()`: handles one child inherits.
    fn duplicate_for_child(&self) -> Result<Box<dyn ChildOwner>>;
    /// `release()`; a failure leaves the owner held for a retry.
    fn release(&mut self) -> Result<()>;
}

/// `ProjectOwnerChildHandles`.
pub trait ChildOwner: Send {
    /// The descriptor or handle numbers the child inherits.
    fn tokens(&self) -> Vec<kassiber_ipc::process::Inheritable>;
    fn close(self: Box<Self>) -> Result<()>;
}

/// A connection `open_db` returned.
pub trait Database: Send {
    /// `database_instance_id(connection)`; `None` for a connection without
    /// a database (a test double), which Python reads as the first 32
    /// characters of the project identity.
    fn instance_id(&self) -> Result<Option<String>>;
    /// `current_context_snapshot(connection)`: the workspace and profile
    /// ids, each `None` when empty.
    fn context(&self) -> Result<(Option<String>, Option<String>)>;
    /// `close()`; a failure keeps the connection for a retry.
    fn close(&mut self) -> Result<()>;
}

/// Kassiber's storage, policy and argv grammar, as the broker uses them.
pub trait Backend: Send + Sync {
    fn canonical_project(&self, data_root: &str) -> Result<CanonicalProject>;
    /// `acquire_project_ownership(project, owner_kind="broker", generation)`.
    fn acquire_owner(&self, project: &CanonicalProject, generation: &str)
        -> Result<Box<dyn Owner>>;
    /// `open_db(data_root, passphrase=..., require_existing_schema=True,
    /// expected_database_identity=...)`.
    fn open_database(
        &self,
        data_root: &str,
        passphrase: &str,
        expected_database_identity: Option<&str>,
    ) -> Result<Box<dyn Database>>;
    /// Open an existing plaintext database without a passphrase, failing closed
    /// on encrypted databases (used only by desktop plaintext agent sessions).
    fn open_plaintext_database(
        &self,
        data_root: &str,
        expected_database_identity: Option<&str>,
    ) -> Result<Box<dyn Database>> {
        let _ = (data_root, expected_database_identity);
        Err(Error::App(kassiber_envelope::AppError::new(
            "passphrase_required",
            "database is encrypted and requires a passphrase",
        )))
    }
    /// Verify that `peer_pid` is the live desktop process holding exclusive
    /// desktop ownership of `project` before opening a passphrase-free
    /// `desktop_plaintext` agent session.
    fn verify_desktop_owner(&self, project: &CanonicalProject, peer_pid: u32) -> Result<()> {
        let _ = (project, peer_pid);
        Ok(())
    }
    /// Advertise the MCP instructions and tool definitions for a desktop agent
    /// session using this broker build's tool catalog.
    fn desktop_mcp_descriptor(
        &self,
        lease_capability: Capability,
        preference_env: &[(String, String)],
    ) -> Result<Value> {
        let _ = (lease_capability, preference_env);
        Err(Error::App(kassiber_envelope::AppError::new(
            "operator_desktop_mcp_unsupported",
            "this broker backend does not support desktop MCP descriptors",
        )))
    }
    /// Validate a desktop MCP tool call against this broker build's tool
    /// catalog, grant and access settings, returning the effective grant to
    /// pass to `mcp call`.
    fn validate_desktop_mcp_call(
        &self,
        tool: &str,
        arguments: &Value,
        lease_capability: Capability,
        preference_env: &[(String, String)],
    ) -> Result<String> {
        let _ = (tool, arguments, lease_capability, preference_env);
        Err(Error::App(kassiber_envelope::AppError::new(
            "operator_desktop_mcp_unsupported",
            "this broker backend does not support desktop MCP calls",
        )))
    }
    /// `resolve_config_root(data_root) / "auth_backoff.json"`.
    fn auth_backoff_path(&self, data_root: &str) -> Result<Option<PathBuf>>;
    /// `effective_unlock_mode(data_root)`.
    fn effective_unlock_mode(&self, data_root: &str) -> Result<String>;
    /// `set_unlock_mode(data_root, mode, database_identity=...,
    /// expected_project_identity=...)`.
    fn set_unlock_mode(
        &self,
        data_root: &str,
        mode: &str,
        database_identity: Option<&str>,
        expected_project_identity: Option<&str>,
    ) -> Result<String>;
    /// `bind_project_policy(data_root, database_identity,
    /// expected_project_identity=...)`.
    fn bind_project_policy(
        &self,
        data_root: &str,
        database_identity: &str,
        expected_project_identity: Option<&str>,
    ) -> Result<()>;
    /// `_parse_argv(argv)` with the broker's secret labels already
    /// normalized away by the caller.
    fn classify(&self, argv: &[String]) -> Result<Classified>;
    /// `resolve_runtime_paths(data_root, env_file, project).data_root`.
    fn resolve_data_root(
        &self,
        data_root: Option<&str>,
        env_file: Option<&str>,
        project: Option<&str>,
    ) -> Result<String>;
}

/// A dispatched operation as the runner sees it.
pub struct Dispatch {
    pub id: String,
    pub project_identity: String,
    pub database_identity: String,
    pub data_root: String,
    pub argv: Vec<String>,
    pub command_path: String,
    pub capability: Capability,
    /// The command-specific secrets in admission order.
    pub secret_arguments: Vec<(String, zeroize::Zeroizing<Vec<u8>>)>,
    pub working_directory: Option<String>,
    pub no_egress: bool,
    pub owner_tokens: Vec<kassiber_ipc::process::Inheritable>,
    /// Allowlisted preference-file overrides carried from a desktop agent lease.
    pub preference_env: Vec<(String, String)>,
}

/// `OperationResult`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OperationResult {
    pub exit_code: i64,
    pub stdout: String,
    pub stderr: String,
}

impl OperationResult {
    pub fn new(exit_code: i64, stdout: impl Into<String>, stderr: impl Into<String>) -> Self {
        OperationResult {
            exit_code,
            stdout: stdout.into(),
            stderr: stderr.into(),
        }
    }
}

/// Runs one dispatched operation with the lease passphrase (or without one for
/// a plaintext desktop agent session).
pub trait Runner: Send + Sync {
    fn run(&self, dispatch: &Dispatch, passphrase: &[u8]) -> Result<OperationResult>;

    fn run_without_passphrase(&self, dispatch: &Dispatch) -> Result<OperationResult> {
        let _ = dispatch;
        Err(Error::Value(
            "this runner does not support plaintext operations".into(),
        ))
    }
}

impl<F> Runner for F
where
    F: Fn(&Dispatch, &[u8]) -> Result<OperationResult> + Send + Sync,
{
    fn run(&self, dispatch: &Dispatch, passphrase: &[u8]) -> Result<OperationResult> {
        self(dispatch, passphrase)
    }
}
