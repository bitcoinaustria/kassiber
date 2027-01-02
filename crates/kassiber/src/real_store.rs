//! The shell adapter. Paths, authentication, migrations and exclusion live in
//! the storage crates; this module projects their results onto R1's transport
//! contract without opening a network client.
mod backends;
mod certificates;
mod coinos;
mod connections;
mod demo;
mod exchange;
mod exchange_read;
mod journals;
mod lightning;
mod onboarding;
mod proof;
mod rates_history;
mod rates_rebuild;
mod replay;
mod reproduce;
mod sources;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use kassiber_envelope::{dict, s, set, AppError};
use kassiber_imports::undo::{history, Undos};
use kassiber_ownership::{OwnerLease, OwnerNamespace};
use kassiber_paths::{Context, ResolveOptions};
use kassiber_pyjson::Value;
use kassiber_runtime::store::*;
use kassiber_secrets::{NativeCredentialReader, UnlockOptions, UnlockSession};
use kassiber_store::rusqlite::{Connection, OptionalExtension};
use kassiber_store::{map_sqlite_error, Book as StoredBook, OpenOptions};
use kassiber_wallets::inbox::trace::Trace;

#[cfg(feature = "test-harness")]
struct FixedSyncSources {
    prefix: String,
    ids: u64,
    now: i64,
}

#[cfg(feature = "test-harness")]
impl kassiber_wallets::publication::wallet::Sources for FixedSyncSources {
    fn id(&mut self) -> String {
        self.ids += 1;
        format!("{}-{:04}", self.prefix, self.ids)
    }
    fn now(&mut self) -> String {
        self.now += 1;
        kassiber_chain::format_unix_time(1_893_456_000 + self.now).unwrap()
    }
}
fn sync_sources() -> (Box<dyn kassiber_wallets::publication::wallet::Sources>, u64) {
    #[cfg(feature = "test-harness")]
    if let Ok(prefix) = std::env::var("KASSIBER_RUST_TEST_SYNC_PREFIX") {
        return (
            Box::new(FixedSyncSources {
                prefix,
                ids: 0,
                now: std::env::var("KASSIBER_RUST_TEST_SYNC_NOW")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0),
            }),
            std::env::var("KASSIBER_RUST_TEST_SYNC_START")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(1_700_000_000),
        );
    }
    (
        Box::new(kassiber_wallets::publication::wallet::SystemSources::default()),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    )
}

#[cfg(feature = "test-harness")]
struct FixedGraphSources {
    prefix: String,
}
#[cfg(feature = "test-harness")]
impl kassiber_wallets::publication::wallet::Sources for FixedGraphSources {
    fn id(&mut self) -> String {
        use std::sync::atomic::{AtomicU64, Ordering};
        static IDS: AtomicU64 = AtomicU64::new(0);
        format!(
            "{}-{:04}",
            self.prefix,
            IDS.fetch_add(1, Ordering::Relaxed) + 1
        )
    }
    fn now(&mut self) -> String {
        "2030-01-01T00:00:01Z".into()
    }
}
fn graph_sources() -> Box<dyn kassiber_wallets::publication::wallet::Sources> {
    #[cfg(feature = "test-harness")]
    if let Ok(prefix) = std::env::var("KASSIBER_RUST_TEST_GRAPH_PREFIX") {
        return Box::new(FixedGraphSources { prefix });
    }
    sync_sources().0
}

#[derive(Default)]
pub struct RealStore {
    auth: Mutex<()>,
    // Keep the demo directory reserved through indexing and desktop adoption.
    demo_writer: Mutex<Option<std::fs::File>>,
}

fn error(error: kassiber_paths::Error) -> AppError {
    let details = kassiber_pytext::loads(&error.details.to_string()).ok();
    AppError {
        code: error.code.to_owned(),
        message: error.message.to_owned(),
        hint: error.hint.map(Box::from),
        details,
        retryable: error.retryable,
        message_codepoints: None,
        sqlite_origin: false,
    }
}

/// The owner rendezvous every process uses (an isolated root in test
/// builds that name one).
pub(crate) fn owner_namespace() -> Result<OwnerNamespace, AppError> {
    namespace()
}

fn namespace() -> Result<OwnerNamespace, AppError> {
    #[cfg(feature = "test-harness")]
    if let Some(root) = std::env::var_os("KASSIBER_RUST_TEST_OWNER_ROOT") {
        return Ok(OwnerNamespace::isolated(root.into()));
    }
    OwnerNamespace::system().map_err(error)
}

fn context() -> Result<Context, AppError> {
    Context::from_env().map_err(error)
}

fn live_offline_state() -> kassiber_net::Offline {
    match kassiber_setup::offline::state_from_env() {
        Some(true) => kassiber_net::Offline::Offline,
        Some(false) => kassiber_net::Offline::Online,
        None => kassiber_net::Offline::Unavailable,
    }
}

/// Whether offline mode (failing closed on an unreadable preference) or
/// `KASSIBER_NO_EGRESS` refuses the graph's automatic wallet-backend lookup.
fn wallet_backend_offline(context: &Context) -> bool {
    let no_egress = context
        .environ
        .get(std::ffi::OsStr::new("KASSIBER_NO_EGRESS"))
        .map(|v| v.to_string_lossy().trim().to_ascii_lowercase())
        .is_some_and(|v| ["1", "true", "yes", "on"].contains(&v.as_str()));
    no_egress
        || kassiber_setup::offline::preference_path(context)
            .map_or(true, |path| kassiber_setup::offline::enabled(&path))
}
fn options(selection: &Selection) -> ResolveOptions {
    ResolveOptions {
        data_root: selection.data_root.as_ref().map(PathBuf::from),
        project: selection.project.clone(),
        env_file: selection.env_file.as_ref().map(PathBuf::from),
    }
}
fn path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
/// The data root `resolve_runtime_paths` selects, without admitting its
/// settings: Python reads none there. Brokered routing and the operator
/// commands call this before anything recovers an interrupted restore, which
/// may have left a partial `settings.json` that recovery puts back. Every
/// later step that reads settings recovers first (`restore::resolve_for_bootstrap`).
fn selected_data_root_in(
    context: &Context,
    selection: &Selection,
) -> Result<PathBuf, kassiber_paths::Error> {
    context
        .resolve_for_recovery(&options(selection))
        .map(|located| located.data_root)
}
fn paths(p: &kassiber_paths::RuntimePaths) -> RuntimePaths {
    RuntimePaths {
        data_root: path(&p.data_root),
        env_file: path(&p.env_file),
        state_root: path(&p.state_root),
        config_root: path(&p.config_root),
        settings_file: path(&p.settings_file),
        exports_root: path(&p.exports_root),
        attachments_root: path(&p.attachments_root),
        database: path(&p.database),
        project_id: p.project_id.clone(),
        project_name: p.project_name.clone(),
        project_root: p.project_root.as_deref().map(path),
    }
}
fn project(p: &kassiber_ownership::CanonicalProject) -> ProjectRef {
    ProjectRef {
        identity: p.identity.clone(),
        public_id: p.public_id.clone(),
        data_root: path(p.database.parent().expect("database parent")),
    }
}
/// `kassiber.projects.now_iso()` for the catalog and layout markers. Only
/// test builds accept a fixed project clock.
fn timestamp() -> Result<String, AppError> {
    #[cfg(feature = "test-harness")]
    if let Ok(value) = std::env::var("KASSIBER_RUST_TEST_PROJECT_TIMESTAMP") {
        return Ok(value);
    }
    Connection::open_in_memory()
        .map_err(map_sqlite_error)
        .map_err(error)?
        .query_row("SELECT strftime('%Y-%m-%dT%H:%M:%SZ','now')", [], |r| {
            r.get(0)
        })
        .map_err(map_sqlite_error)
        .map_err(error)
}
fn setting(conn: &Connection, key: &str) -> Result<Option<String>, AppError> {
    conn.query_row("SELECT value FROM settings WHERE key=?", [key], |r| {
        r.get(0)
    })
    .optional()
    .map_err(map_sqlite_error)
    .map_err(error)
}

struct RealOwner {
    lease: Option<OwnerLease>,
    project: ProjectRef,
}
impl ProjectOwner for RealOwner {
    fn project(&self) -> &ProjectRef {
        &self.project
    }
    fn release(&mut self) -> Result<(), AppError> {
        self.lease.take();
        Ok(())
    }
    fn refresh_after_open(&mut self) -> Result<(), AppError> {
        if let Some(lease) = &mut self.lease {
            lease.bind_created_database(&namespace()?).map_err(error)?;
            self.project = project(lease.project());
        }
        Ok(())
    }
}

/// The book in memory, where a plan runs its imports.
fn private_copy(conn: &Connection) -> Result<Connection, AppError> {
    kassiber_journals::pipeline::memory_snapshot(conn, || {
        Ok(conn.query_row("SELECT lower(hex(randomblob(32)))", [], |row| row.get(0))?)
    })
    .map_err(kassiber_journals::service::application_error)
}

fn record_import(
    lock: &kassiber_store::WriteLock<'_>,
    profile: &str,
    trace: &Trace,
    before: &Connection,
) -> Result<Option<String>, AppError> {
    #[cfg(feature = "test-harness")]
    let sources = journals::Sources;
    #[cfg(not(feature = "test-harness"))]
    let sources = kassiber_transfers::SystemSources;
    kassiber_journals::prebuild::carry_import_facts(lock, profile, trace, &sources)
        .map_err(kassiber_journals::service::application_error)?;
    history::record(lock, profile, trace, before)
}

impl BookStore for RealStore {
    fn restore_maintenance(&self, data_root: &str) -> Result<Box<dyn Send>, AppError> {
        Ok(Box::new(
            kassiber_store::restore::maintenance(
                &namespace()?,
                Path::new(data_root),
                Some(kassiber_ownership::OwnerKind::Desktop),
            )
            .map_err(kassiber_backup::service::restore_error)?,
        ))
    }
    fn restore_invalidate(
        &self,
        data_root: &str,
        project_id: Option<&str>,
    ) -> Result<RuntimeConfig, AppError> {
        let namespace = namespace()?;
        let root = Path::new(data_root);
        kassiber_backup::desktop::invalidate_credentials(&namespace, root)?;
        let resolved = context()?
            .resolve_for_bootstrap(&ResolveOptions {
                data_root: Some(root.to_owned()),
                ..Default::default()
            })
            .map_err(error)?;
        let config = backends::Config::load(&resolved.env_file)?;
        if let Some(id) = project_id {
            kassiber_setup::projects::get_project(&context()?, id)?;
        }
        Ok(RuntimeConfig {
            default_backend: Some(config.default_backend),
            env_file: path(&resolved.env_file),
        })
    }
    fn rotate_passphrase(
        &self,
        data_root: &str,
        env_file: &str,
        current: &Secret,
        new: &Secret,
    ) -> Result<Value, AppError> {
        let resolved = context()?
            .resolve_for_bootstrap(&options(&Selection {
                data_root: Some(data_root.into()),
                env_file: Some(env_file.into()),
                project: None,
            }))
            .map_err(error)?;
        let current =
            kassiber_secrets::Passphrase::new(zeroize::Zeroizing::new(current.expose().into()))
                .map_err(error)?;
        let new = kassiber_secrets::Passphrase::new(zeroize::Zeroizing::new(new.expose().into()))
            .map_err(error)?;
        kassiber_secrets::service::rotate(
            &namespace()?,
            &resolved,
            &current,
            &new,
            &NativeCredentialReader,
            Some(kassiber_ownership::OwnerKind::Desktop),
        )
    }
    fn init_encryption(&self, data_root: &str, passphrase: &Secret) -> Result<Value, AppError> {
        let namespace = namespace()?;
        let root = Path::new(data_root);
        let database = kassiber_paths::resolve_database_path(root);
        let present = std::fs::metadata(&database).is_ok_and(|m| m.len() > 0);
        if present {
            let result = kassiber_store::encryption::encrypt_plaintext(
                &namespace,
                root,
                passphrase.expose(),
                Some(kassiber_ownership::OwnerKind::Desktop),
            )
            .map_err(error)?;
            return Ok(dict([
                ("encrypted", Value::Bool(true)),
                ("already_encrypted", Value::Bool(false)),
                ("database", s(path(&result.encrypted_path))),
                ("backup_path", s(path(&result.backup_path))),
                ("integrity_check", s("ok")),
                ("cipher_integrity_check", s("ok")),
                ("credential_marker_clean", Value::Bool(true)),
            ]));
        }
        let _maintenance = kassiber_store::restore::maintenance(
            &namespace,
            root,
            Some(kassiber_ownership::OwnerKind::Desktop),
        )
        .map_err(kassiber_backup::service::restore_error)?;
        kassiber_store::encryption::create_empty_database(&database, passphrase.expose())
            .map_err(error)?;
        Ok(dict([
            ("encrypted", Value::Bool(true)),
            ("already_encrypted", Value::Bool(false)),
            ("database", s(path(&database))),
            ("backup_path", Value::Null),
            ("integrity_check", s("ok")),
            ("cipher_integrity_check", Value::Null),
            ("credential_marker_clean", Value::Bool(true)),
        ]))
    }
    fn forget_cli_unlock(&self, data_root: &str) -> Result<Value, AppError> {
        kassiber_secrets::policy::forget(
            &namespace()?,
            Path::new(data_root),
            &NativeCredentialReader,
            true,
        )
    }
    fn local_service(&self, operation: &str, args: &Value) -> Result<Value, AppError> {
        if operation == "diagnostics.replay-bundle.verify" {
            return replay::verify_bundle(args);
        }
        if operation == "verify-download" {
            let field = |key| match kassiber_envelope::get(args, key) {
                None | Some(Value::Null) => None,
                Some(value) => Some(kassiber_envelope::py_str(value)),
            };
            let artifact = field("artifact").unwrap_or_default();
            let given = ["manifest", "signature", "public_key", "fingerprint"].map(field);
            // Every input named: exactly the original verification.
            if let [Some(manifest), Some(signature), Some(public_key), Some(fingerprint)] = &given {
                return kassiber_release::verify::verify_download(
                    &artifact,
                    manifest,
                    signature,
                    public_key,
                    fingerprint,
                );
            }
            let [manifest, signature, public_key, fingerprint] = &given;
            // The last update check's manifest only stands in for a missing `--manifest`.
            let update_check = match (manifest, context()) {
                (None, Ok(context)) => kassiber_release::update::cached_manifest(&context),
                _ => None,
            };
            let mut verified = kassiber_release::signed::verify_download_auto(
                &artifact,
                kassiber_release::signed::Inputs {
                    manifest: manifest.as_deref(),
                    signature: signature.as_deref(),
                    public_key: public_key.as_deref(),
                    fingerprint: fingerprint.as_deref(),
                    discover_siblings: true,
                    update_check,
                },
            )?;
            // Whether the verified release is newer than this build: the desktop offers
            // Install only then, never a downgrade to an older signed release.
            let running = field("running_version").unwrap_or_default();
            let running = running.strip_prefix('v').unwrap_or(&running);
            let version = kassiber_envelope::get(&verified, "version")
                .map(kassiber_envelope::py_str)
                .unwrap_or_default();
            if let Value::Dict(items) = &mut verified {
                items.push((
                    kassiber_pyjson::Key::Str("newer_than_running".into()),
                    Value::Bool(kassiber_release::update::is_newer(&version, running)),
                ));
            }
            return Ok(verified);
        }
        if let Some(action) = operation.strip_prefix("update.") {
            use kassiber_release::update;
            let context = context()?;
            let version = kassiber_envelope::py_str(
                kassiber_envelope::get(args, "version").unwrap_or(&Value::Null),
            );
            let channel = match kassiber_envelope::get(args, "channel") {
                Some(Value::Str(text)) => text.as_str().map(str::to_owned),
                _ => None,
            };
            let build = update::Build {
                version: &version,
                channel: channel.as_deref(),
            };
            return match action {
                "disable" | "enable" => {
                    update::set_enabled(&context, action == "enable").map(|_| Value::Null)
                }
                "status" => update::preference(&context),
                "check" => update::check(
                    &context,
                    &build,
                    kassiber_envelope::get(args, "once").is_some_and(kassiber_envelope::truthy),
                ),
                _ => Err(not_implemented("update", operation)),
            };
        }
        if operation == "ui.egress.allowlist" {
            // The bootstrap runtime view a locked desktop daemon holds.
            let root = kassiber_envelope::py_str(
                kassiber_envelope::get(args, "data_root").unwrap_or(&Value::Null),
            );
            let config =
                backends::Config::load(Path::new(&self.runtime_config_for(&root)?.env_file))?;
            return egress_inputs(&config, None);
        }
        if operation == "ui.egress.database" {
            let root = kassiber_envelope::py_str(
                kassiber_envelope::get(args, "data_root").unwrap_or(&Value::Null),
            );
            let effective = context()?
                .effective_data_root(Path::new(&root))
                .map_err(error)?;
            return Ok(s(path(&kassiber_paths::resolve_database_path(&effective))));
        }
        if operation.starts_with("secrets.") || operation.starts_with("backup.") {
            let text = |field| {
                kassiber_envelope::get(args, field).and_then(|v| match v {
                    Value::Str(text) => text.as_str().map(str::to_owned),
                    _ => None,
                })
            };
            let resolved = kassiber_store::restore::resolve_for_bootstrap(
                &context()?,
                &namespace()?,
                &options(&Selection {
                    data_root: text("data_root"),
                    project: text("project"),
                    env_file: text("env_file"),
                }),
            )
            .map_err(kassiber_backup::service::restore_error)?;
            return if operation.starts_with("backup.") {
                kassiber_backup::service::execute(
                    &namespace()?,
                    &resolved,
                    operation,
                    args,
                    crate::version::current(),
                )
            } else {
                kassiber_secrets::service::execute(&namespace()?, &resolved, operation, args)
            };
        }
        if operation == "demo.create" {
            let (payload, writer) = demo::create_locked(&context()?, args)?;
            *self.demo_writer.lock().unwrap_or_else(|e| e.into_inner()) = Some(writer);
            return Ok(payload);
        }
        if operation.starts_with("node.") {
            return kassiber_node::cli::execute(operation, args);
        }
        if operation.starts_with("offline.") || operation.starts_with("ui.network.offline") {
            return kassiber_setup::offline::execute(&context()?, operation, args);
        }
        let passphrase = if operation == "projects.create" {
            match kassiber_envelope::get(args, "new_passphrase_fd") {
                Some(Value::Int(fd)) => {
                    let fd = i32::try_from(fd.clone()).map_err(|_| {
                        AppError::new(
                            "invalid_passphrase",
                            "passphrase descriptor must be non-negative",
                        )
                    })?;
                    let secret = kassiber_secrets::read_passphrase_from_fd(fd).map_err(error)?;
                    if secret.expose().chars().count() < 12 {
                        return Err(AppError::new(
                            "invalid_passphrase",
                            "passphrase must be at least 12 characters long",
                        )
                        .with_hint("Pick a long passphrase from a password manager."));
                    }
                    Some(secret)
                }
                _ => None,
            }
        } else {
            None
        };
        let context = context()?;
        let result = kassiber_setup::projects::execute(&context, operation, args)?;
        if let Some(secret) = passphrase {
            let field = |key| {
                kassiber_envelope::get(&result, key)
                    .map(kassiber_envelope::py_str)
                    .expect("project field")
            };
            kassiber_store::encryption::create_empty_database(
                Path::new(&field("database")),
                secret.expose(),
            )
            .map_err(error)?;
            return kassiber_setup::projects::created_encrypted(
                &context,
                &field("id"),
                !kassiber_envelope::get(args, "no_select").is_some_and(kassiber_envelope::truthy),
                &timestamp()?,
            );
        }
        Ok(result)
    }
    fn migrate_default_state_root(&self) -> Result<(), AppError> {
        kassiber_store::state_root::migrate_hidden_home(&context()?)
            .map(|_| ())
            .map_err(error)
    }
    fn bootstrap(&self, selection: &Selection) -> Result<Bootstrap, AppError> {
        let context = context()?;
        if selection.data_root.is_none() && selection.project.is_none() {
            kassiber_store::projects::ensure_default(
                &context,
                None,
                &timestamp()?,
                &mut |_| Ok(()),
            )
            .map_err(error)?;
        }
        let resolved = kassiber_store::restore::resolve_for_bootstrap(
            &context,
            &namespace()?,
            &options(selection),
        )
        .map_err(kassiber_backup::service::restore_error)?;
        kassiber_store::layout::initialize_layout(&resolved).map_err(error)?;
        let config = backends::Config::load(&resolved.env_file)?;
        Ok(Bootstrap {
            paths: paths(&resolved),
            runtime_config: RuntimeConfig {
                default_backend: Some(config.default_backend),
                env_file: path(&resolved.env_file),
            },
            selection_explicit: selection.data_root.is_some() || selection.project.is_some(),
        })
    }
    fn effective_unlock_mode(&self, selection: &Selection) -> Result<UnlockMode, AppError> {
        let context = context()?;
        let resolved = match kassiber_store::restore::resolve_for_bootstrap(
            &context,
            &namespace()?,
            &options(selection),
        ) {
            Ok(p) => p,
            Err(e)
                if selection.data_root.is_none()
                    && selection.project.is_none()
                    && matches!(
                        e.kind,
                        kassiber_paths::ErrorKind::NotInitialized
                            | kassiber_paths::ErrorKind::RequiresPythonMigration
                    ) =>
            {
                kassiber_store::projects::ensure_default(
                    &context,
                    None,
                    &timestamp()?,
                    &mut |_| Ok(()),
                )
                .map_err(error)?;
                kassiber_store::restore::resolve_for_bootstrap(
                    &context,
                    &namespace()?,
                    &options(selection),
                )
                .map_err(kassiber_backup::service::restore_error)?
            }
            Err(e) => return Err(kassiber_backup::service::restore_error(e)),
        };
        let settings = kassiber_paths::load_settings(&resolved.settings_file).map_err(error)?;
        let configured = match settings
            .get("operator_unlock_mode")
            .filter(|v| !v.is_null())
        {
            None => UnlockMode::Manual,
            Some(v) if v == "manual" => UnlockMode::Manual,
            Some(v) if v == "brokered" => UnlockMode::Brokered,
            Some(v) if v == "unattended" => UnlockMode::Unattended,
            Some(other) => {
                let configured = kassiber_pytext::loads(&other.to_string())
                    .map(|value| kassiber_envelope::py_str(&value))
                    .unwrap_or_default();
                return Err(AppError::new(
                    "invalid_operator_unlock_mode",
                    "the configured operator unlock mode is invalid",
                )
                .with_hint("Choose manual, brokered, or unattended with `kassiber operator mode`.")
                .with_details(dict([("configured", s(configured))])));
            }
        };
        if configured != UnlockMode::Manual {
            let current = namespace()?
                .canonical_project(&resolved.data_root)
                .map_err(error)?;
            let bound = settings
                .get("operator_policy_project_identity")
                .and_then(|v| v.as_str())
                == Some(&current.identity)
                && settings
                    .get("operator_policy_database_identity")
                    .and_then(|v| v.as_str())
                    .is_some_and(|v| kassiber_store::valid_hex(v, 32));
            if !bound {
                return Ok(UnlockMode::Manual);
            }
        }
        Ok(configured)
    }
    fn selected_data_root(&self, selection: &Selection) -> Result<String, AppError> {
        // resolve_runtime_paths: the selected catalog project is created on
        // first use, an explicit root need not have a layout yet.
        let context = context()?;
        match selected_data_root_in(&context, selection) {
            Ok(resolved) => Ok(path(&resolved)),
            Err(e)
                if selection.data_root.is_none()
                    && selection.project.is_none()
                    && matches!(
                        e.kind,
                        kassiber_paths::ErrorKind::NotInitialized
                            | kassiber_paths::ErrorKind::RequiresPythonMigration
                    ) =>
            {
                kassiber_store::projects::ensure_default(
                    &context,
                    None,
                    &timestamp()?,
                    &mut |_| Ok(()),
                )
                .map_err(error)?;
                selected_data_root_in(&context, selection)
                    .map(|resolved| path(&resolved))
                    .map_err(error)
            }
            Err(e) => Err(error(e)),
        }
    }
    fn unlock_mode_status(&self, root: &str) -> Result<Value, AppError> {
        kassiber_secrets::modes::unlock_mode_status(&namespace()?, Path::new(root))
    }
    fn operator_touch_id_account(&self, root: &str) -> Result<String, AppError> {
        kassiber_secrets::modes::operator_touch_id_account(&namespace()?, Path::new(root))
    }
    fn database_is_encrypted(&self, root: &str) -> Result<bool, AppError> {
        let db = kassiber_paths::resolve_database_path(Path::new(root));
        Ok(db.is_file()
            && std::fs::metadata(&db)
                .map_err(kassiber_paths::Error::io)
                .map_err(error)?
                .len()
                > 0
            && !kassiber_paths::looks_like_plaintext(&db).map_err(error)?)
    }
    fn canonical_project(&self, root: &str) -> Result<ProjectRef, AppError> {
        namespace()?
            .canonical_project(Path::new(root))
            .map(|p| project(&p))
            .map_err(error)
    }
    fn acquire_ownership(
        &self,
        p: &ProjectRef,
        _: OwnerKind,
        generation: &str,
    ) -> Result<Box<dyn ProjectOwner>, AppError> {
        let ns = namespace()?;
        let canonical = ns
            .canonical_project(Path::new(&p.data_root))
            .map_err(error)?;
        if canonical.identity != p.identity {
            return Err(AppError::new(
                "operator_project_replaced",
                "the project database was replaced",
            ));
        }
        let lease = ns
            .acquire(
                canonical,
                kassiber_ownership::OwnerKind::Desktop,
                generation,
            )
            .map_err(error)?;
        Ok(Box::new(RealOwner {
            lease: Some(lease),
            project: p.clone(),
        }))
    }
    fn open_book(
        &self,
        root: &str,
        unlock: Unlock<'_>,
        config: &mut RuntimeConfig,
    ) -> Result<Box<dyn Book>, AppError> {
        let ns = namespace()?;
        let canonical = ns.canonical_project(Path::new(root)).map_err(error)?;
        if let Unlock::Daemon {
            expected_project_identity,
            ..
        } = &unlock
        {
            if *expected_project_identity != canonical.identity {
                return Err(AppError::new(
                    "operator_project_replaced",
                    "the project database was replaced before opening",
                ));
            }
        }
        let retained_key = std::cell::RefCell::new(None);
        let open = |passphrase: Option<&str>,
                    expected_database_identity: Option<&str>,
                    require_existing_schema| {
            *retained_key.borrow_mut() = passphrase.map(|v| Secret::new(v.to_owned()));
            #[cfg(feature = "test-harness")]
            if let (Ok(identity), Ok(timestamp)) = (
                std::env::var("KASSIBER_RUST_TEST_MIGRATION_IDENTITY"),
                std::env::var("KASSIBER_RUST_TEST_MIGRATION_TIMESTAMP"),
            ) {
                return StoredBook::open_migrating_with_sources(
                    Path::new(root),
                    OpenOptions {
                        passphrase,
                        expected_database_identity,
                        expected_project: Some(&canonical),
                    },
                    require_existing_schema,
                    &identity,
                    &timestamp,
                );
            }
            StoredBook::open_migrating(
                Path::new(root),
                OpenOptions {
                    passphrase,
                    expected_database_identity,
                    expected_project: Some(&canonical),
                },
                require_existing_schema,
            )
        };
        let initialize_version = match &unlock {
            Unlock::Cli {
                initialize_version, ..
            } => *initialize_version,
            _ => None,
        };
        let book = match unlock {
            Unlock::Cli {
                passphrase_fd,
                allow_prompt,
                expected_database_identity,
                initialize_version: _,
            } => {
                let mut session = UnlockSession::default();
                if let Some(fd) = passphrase_fd {
                    session
                        .prime_fd(i32::try_from(fd).map_err(|_| {
                            AppError::new("invalid_passphrase", "invalid passphrase descriptor")
                        })?)
                        .map_err(error)?;
                }
                let result = session.open_in_namespace(
                    Path::new(root),
                    UnlockOptions {
                        non_interactive: !allow_prompt,
                        expected_database_identity,
                    },
                    &NativeCredentialReader,
                    &ns,
                    |pass, id| open(pass, id, false),
                );
                for _ in session.take_notices() {
                    eprintln!("remembered_unlock_stale: stored passphrase did not unlock this database; run `kassiber secrets remember-unlock` to re-enroll.");
                }
                result.map_err(error)?
            }
            Unlock::Daemon {
                passphrase,
                require_existing_schema,
                expected_project_identity: _,
            } => open(
                passphrase.map(Secret::expose),
                None,
                require_existing_schema,
            )
            .map_err(error)?,
        };
        kassiber_store::projects::validate_after_unlock(
            &context()?,
            Path::new(root),
            book.connection(),
            &timestamp()?,
            &mut |_| Ok(()),
        )
        .map_err(error)?;
        let mut backends = backends::Config::load(Path::new(&config.env_file))?;
        if let Some(version) = initialize_version {
            backends.seed(book.connection(), version)?;
        }
        backends.merge(book.connection())?;
        let backend_kinds = backends.kinds();
        config.default_backend = Some(backends.default_backend.clone());
        Ok(Box::new(RealBook {
            lightning_gate: lightning::network_gate(),
            book: Some(book),
            data_root: root.to_owned(),
            rates: kassiber_rates::Providers::system(crate::version::current()),
            db_passphrase: retained_key.into_inner(),
            backends,
            backend_kinds,
            report_read_attempts: Default::default(),
            exchange_syncs: Default::default(),
            connection_reads: Default::default(),
            wasabi_read: None,
            inbox_undos: Undos::default(),
            sale_plan: None,
            opened: OPENED_BOOKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }))
    }
    fn verify_passphrase(
        &self,
        root: &str,
        scope: &str,
        passphrase: &Secret,
    ) -> Result<bool, AppError> {
        let _guard = self
            .auth
            .lock()
            .map_err(|_| AppError::new("internal_error", "authentication state unavailable"))?;
        let state = context()?
            .state_root_for_data(Path::new(root))
            .map_err(error)?
            .join("config/auth_backoff.json");
        let mut saved = kassiber_paths::read_private_json(&state)
            .map_err(error)?
            .unwrap_or_default();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();
        let until = saved
            .get("locked_until")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let wait = (until - now).clamp(0.0, 30.0);
        if wait > 0.0 {
            if until > now + 30.0 {
                saved.insert("locked_until".into(), serde_json::json!(now + wait));
                write_auth(&state, &saved)?;
            }
            return Err(AppError::new(
                "local_auth_rate_limited",
                "too many failed passphrase attempts",
            )
            .retryable(true)
            .with_hint("Wait before trying the passphrase again.")
            .with_details(dict([
                ("scope", s(scope)),
                ("throttle", s("database")),
                (
                    "retry_after_seconds",
                    Value::Int(((wait + 0.999) as i64).max(1).into()),
                ),
            ])));
        }
        let verified = kassiber_store::verify_passphrase(Path::new(root), passphrase.expose())
            .map_err(error)?;
        if verified {
            match std::fs::remove_file(&state) {
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(error(kassiber_paths::Error::io(e))),
            }
        } else {
            let failures = saved
                .get("failures")
                .and_then(|v| v.as_u64())
                .unwrap_or(0)
                .saturating_add(1);
            let delay = if failures < 3 {
                0.0
            } else {
                (5.0 * 2.0_f64.powi((failures - 3).min(3) as i32)).min(30.0)
            };
            saved.insert("failures".into(), serde_json::json!(failures));
            saved.insert(
                "locked_until".into(),
                serde_json::json!(if delay > 0.0 { now + delay } else { 0.0 }),
            );
            write_auth(&state, &saved)?;
        }
        Ok(verified)
    }
    fn resolve_data_root(&self, selection: &Selection) -> Result<String, AppError> {
        // resolve_runtime_paths: an explicit root need not have a layout yet.
        context()?
            .resolve_for_bootstrap(&options(selection))
            .map(|resolved| path(&resolved.data_root))
            .map_err(error)
    }
    fn verify_operator_child_database(
        &self,
        root: &str,
        passphrase: &Secret,
    ) -> Result<(), AppError> {
        let project = namespace()?
            .canonical_project(Path::new(root))
            .map_err(error)?;
        // open_encrypted checks the child's database binding itself.
        kassiber_store::encryption::open_container(&project.database, Some(passphrase.expose()))
            .map(drop)
            .map_err(error)
    }
    fn mark_project_opened(&self, id: &str, root: &str, select: bool) -> Result<(), AppError> {
        kassiber_setup::projects::record_opened(
            &context()?,
            id,
            Path::new(root),
            Some(&timestamp()?),
            select,
        )
        .map(|_| ())
    }
    fn project_catalog(&self, operation: ProjectCatalog<'_>) -> Result<Value, AppError> {
        use kassiber_setup::projects as catalog;
        let context = context()?;
        let entry = match operation {
            ProjectCatalog::List => {
                return Ok(Value::List(
                    catalog::list(&context)?
                        .iter()
                        .map(catalog::payload)
                        .collect(),
                ))
            }
            ProjectCatalog::Get(id) => catalog::get_project(&context, id)?,
            ProjectCatalog::Opened {
                project_id,
                data_root,
                stamp,
                select,
            } => catalog::record_opened(
                &context,
                project_id,
                Path::new(data_root),
                stamp.then(timestamp).transpose()?.as_deref(),
                select,
            )?,
            ProjectCatalog::Rename {
                project_id,
                data_root,
                expected_name,
                name,
            } => catalog::rename(
                &context,
                project_id,
                Path::new(data_root),
                expected_name,
                name,
            )?,
            ProjectCatalog::Select(id) => catalog::set_selected(&context, id, Some(&timestamp()?))?,
        };
        Ok(catalog::payload(&entry))
    }
    fn create_project(
        &self,
        name: &str,
        project_id: Option<&str>,
        select: bool,
        passphrase: Option<&Secret>,
    ) -> Result<Value, AppError> {
        use kassiber_setup::projects as catalog;
        let entry = catalog::create_for_desktop(
            &context()?,
            name,
            project_id,
            select,
            passphrase.map(Secret::expose),
        )?;
        Ok(catalog::payload(&entry))
    }
    fn runtime_config_for(&self, data_root: &str) -> Result<RuntimeConfig, AppError> {
        let resolved = context()?
            .resolve_for_bootstrap(&ResolveOptions {
                data_root: Some(PathBuf::from(data_root)),
                ..Default::default()
            })
            .map_err(error)?;
        let config = backends::Config::load(&resolved.env_file)?;
        Ok(RuntimeConfig {
            default_backend: Some(config.default_backend),
            env_file: path(&resolved.env_file),
        })
    }
    fn runtime_paths(&self, selection: &Selection) -> Result<RuntimePaths, AppError> {
        context()?
            .resolve_for_bootstrap(&options(selection))
            .map(|resolved| paths(&resolved))
            .map_err(error)
    }
    fn catalog_has_projects(&self) -> Result<bool, AppError> {
        let context = context()?;
        let file = context
            .default_state_root()
            .map_err(error)?
            .join("config/projects.json");
        // load_catalog answers an empty catalog for a missing or unreadable file.
        Ok(kassiber_paths::load_catalog(&file, &context)
            .map(|catalog| !catalog.projects.is_empty())
            .unwrap_or(false))
    }
    fn agent_access_path(&self) -> Result<PathBuf, AppError> {
        kassiber_setup::agent_access::preference_path(&context()?)
    }
}
fn write_auth(
    path: &Path,
    saved: &serde_json::Map<String, serde_json::Value>,
) -> Result<(), AppError> {
    kassiber_store::layout::write_private_json(path, &serde_json::Value::Object(saved.clone()))
        .map_err(error)
}

/// Deterministic clock injection exists only in test harness builds.
struct SetupSources;
impl kassiber_setup::Sources for SetupSources {
    fn uuid(&self, conn: &Connection) -> Result<String, AppError> {
        #[cfg(feature = "test-harness")]
        if std::env::var("KASSIBER_RUST_TEST_SETUP_IDS").as_deref() == Ok("sequential") {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(1);
            return Ok(format!(
                "00000000-0000-4000-8000-{:012x}",
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        }
        kassiber_setup::Sources::uuid(&kassiber_setup::SystemSources, conn)
    }
    fn now(&self, conn: &Connection) -> Result<String, AppError> {
        #[cfg(feature = "test-harness")]
        if let Ok(value) = std::env::var("KASSIBER_RUST_TEST_SETUP_TIMESTAMP") {
            return Ok(value);
        }
        kassiber_setup::Sources::now(&kassiber_setup::SystemSources, conn)
    }
}

/// Counts book opens in this process, so a revision token never repeats
/// across a reopen (SQLite's change counters restart with each connection).
static OPENED_BOOKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A random value per process, so a restarted daemon's first open never
/// repeats the previous process's tokens either.
fn process_nonce() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    static NONCE: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *NONCE.get_or_init(|| {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u32(std::process::id());
        hasher.finish()
    })
}

struct RealBook {
    /// This open's number from `OPENED_BOOKS`.
    opened: u64,
    lightning_gate: kassiber_net::Gate,
    rates: kassiber_rates::Providers,
    backend_kinds: std::collections::BTreeMap<String, String>,
    book: Option<StoredBook>,
    data_root: String,
    db_passphrase: Option<Secret>,
    backends: backends::Config,
    /// Report-read refresh attempts of this open book, per profile: when the
    /// last one started and its payload. A reopened book starts empty.
    report_read_attempts: std::collections::HashMap<String, (std::time::Instant, Option<Value>)>,
    /// What the desktop sync card shows of each exchange wallet's last
    /// desktop sync besides the counts stored on the wallet, by wallet id.
    /// Never stored.
    exchange_syncs: std::collections::HashMap<String, Value>,
    connection_reads: std::collections::HashMap<std::thread::ThreadId, exchange_read::Active>,
    /// The last history read from Wasabi, until it is imported, another one
    /// is read or the book closes. Never stored.
    wasabi_read: Option<WasabiRead>,
    /// Quick Undo IDs for this session. Earlier values live in the book.
    inbox_undos: Undos,
    /// The book a planned sale loaded, for the next question about it. It holds
    /// transactions, so it goes when the book closes or locks. Never stored.
    sale_plan: Option<kassiber_journals::comparison::Prepared>,
}

struct WasabiRead {
    id: String,
    profile_id: String,
    bundle: Value,
}

struct NativeJournalReply<'a> {
    result: kassiber_journals::process::Committed<'a>,
    _slot: Option<kassiber_wallets::freshness::planning::Execution>,
}
impl JournalReply for NativeJournalReply<'_> {
    fn payload(&self) -> &Value {
        &self.result.ordered_payload
    }
    fn after_reply(self: Box<Self>) -> Result<(), AppError> {
        self.result
            .after_reply()
            .map_err(kassiber_journals::service::application_error)
    }
}

/// Only test builds accept an injected report clock. UUIDs retain their native
/// source and process oracles declare a one-to-one mapping for generated ids.
struct ReportSources;
#[derive(Default)]
struct AnalysisSources(kassiber_wallets::publication::wallet::SystemSources);
impl kassiber_wallets::publication::wallet::Sources for AnalysisSources {
    fn id(&mut self) -> String {
        #[cfg(feature = "test-harness")]
        if std::env::var("KASSIBER_RUST_TEST_ANALYSIS_IDS").as_deref() == Ok("sequential") {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let offset = std::env::var("KASSIBER_RUST_TEST_ANALYSIS_ID_OFFSET")
                .ok()
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or_default();
            return format!(
                "00000000-0000-4000-8000-{:012x}",
                NEXT.fetch_add(1, Ordering::Relaxed).saturating_add(offset)
            );
        }
        self.0.id()
    }
    fn now(&mut self) -> String {
        #[cfg(feature = "test-harness")]
        if let Ok(stamp) = std::env::var("KASSIBER_RUST_TEST_ANALYSIS_TIME") {
            return stamp;
        }
        self.0.now()
    }
}
/// The background local-evidence pass on its own fenced connection.
struct WatchWorker(kassiber_wallets::analysis_ops::LocalWorker);
impl kassiber_runtime::store::WatchWorker for WatchWorker {
    fn pass(&mut self, cancelled: &dyn Fn() -> bool) -> Result<Vec<String>, AppError> {
        self.0.pass(cancelled)
    }
    fn delivered(&mut self, ids: &[String]) -> Result<(), AppError> {
        self.0.delivered(ids)
    }
}

/// The wall clock and a fresh, fail-closed read of the offline preference.
struct AnalysisRuntime;
impl kassiber_wallets::analysis_ops::Runtime for AnalysisRuntime {
    fn epoch(&self) -> i64 {
        #[cfg(feature = "test-harness")]
        if let Some(epoch) = std::env::var("KASSIBER_RUST_TEST_ANALYSIS_EPOCH")
            .ok()
            .and_then(|value| value.parse().ok())
        {
            return epoch;
        }
        kassiber_wallets::analysis_ops::SystemRuntime { offline: true }.epoch()
    }
    fn offline(&self) -> bool {
        kassiber_setup::offline::state_from_env().unwrap_or(true)
    }
    /// Re-reads the preference on every route check, failing closed.
    fn gate(&self) -> kassiber_net::Gate {
        use kassiber_net::{Gate, Ledger};
        Gate::new(live_offline_state, Ledger::default())
    }
}
impl kassiber_setup::Sources for ReportSources {
    fn uuid(&self, conn: &Connection) -> kassiber_setup::Result<String> {
        // Rows created at one pinned time sort by id, so wire comparisons
        // need the ids in creation order on both sides.
        #[cfg(feature = "test-harness")]
        if std::env::var("KASSIBER_RUST_TEST_REPORT_IDS").as_deref() == Ok("sequential") {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(1);
            return Ok(format!(
                "00000000-0000-4000-8000-{:012x}",
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        }
        kassiber_setup::SystemSources.uuid(conn)
    }
    fn now(&self, conn: &Connection) -> kassiber_setup::Result<String> {
        #[cfg(feature = "test-harness")]
        if let Ok(stamp) = std::env::var("KASSIBER_RUST_TEST_REPORT_TIME") {
            return Ok(stamp);
        }
        kassiber_setup::SystemSources.now(conn)
    }
    fn pinned_now(&self) -> Option<String> {
        #[cfg(feature = "test-harness")]
        if let Ok(stamp) = std::env::var("KASSIBER_RUST_TEST_REPORT_TIME") {
            return Some(stamp);
        }
        None
    }
}
/// Test builds may pin import identities and clocks for wire comparisons.
fn import_identity() -> Option<kassiber_wallets::file_import::Identity> {
    #[cfg(feature = "test-harness")]
    return std::env::var("KASSIBER_RUST_TEST_IMPORT_IDS")
        .ok()
        .and_then(|ids| {
            Some(kassiber_wallets::file_import::Identity {
                ids: ids.split(',').map(str::to_owned).collect(),
                timestamp: std::env::var("KASSIBER_RUST_TEST_IMPORT_TIME").ok()?,
            })
        });
    #[cfg(not(feature = "test-harness"))]
    None
}

/// `KASSIBER_RUST_TEST_WALLET_ID` and `_TIME`: a created wallet's identity.
fn wallet_identity() -> Option<kassiber_wallets::CreationIdentity> {
    #[cfg(feature = "test-harness")]
    if let (Ok(id), Ok(created_at)) = (
        std::env::var("KASSIBER_RUST_TEST_WALLET_ID"),
        std::env::var("KASSIBER_RUST_TEST_WALLET_TIME"),
    ) {
        return Some(kassiber_wallets::CreationIdentity { id, created_at });
    }
    None
}

impl RealBook {
    fn check_loan_scope(&self, expected: &BookContext) -> Result<(), AppError> {
        let current = self.context()?;
        if current.workspace_id != expected.workspace_id
            || current.profile_id != expected.profile_id
        {
            return Err(AppError::new("stale_context", "The active book changed"));
        }
        Ok(())
    }

    fn report(
        &mut self,
        command: &str,
        args: &Value,
        verification: kassiber_reports::verify_qr::Verification,
    ) -> Result<Value, AppError> {
        let comparison_page = verification != kassiber_reports::verify_qr::Verification::Omit;
        let cli_inspect = command == "source-funds.review-context"
            && kassiber_envelope::get(args, "attachment_id").is_some_and(kassiber_envelope::truthy);
        if cli_inspect || command == kassiber_reports::source_funds_inspect::KIND {
            let paths = context()?
                .resolve(&ResolveOptions {
                    data_root: Some(PathBuf::from(&self.data_root)),
                    ..Default::default()
                })
                .map_err(error)?;
            return kassiber_reports::source_funds_inspect::inspect(
                self.conn()?,
                &paths.attachments_root,
                args,
                cli_inspect,
            );
        }
        if command == kassiber_journals::audit_package::KIND {
            let paths = context()?
                .resolve(&ResolveOptions {
                    data_root: Some(PathBuf::from(&self.data_root)),
                    ..Default::default()
                })
                .map_err(error)?;
            return kassiber_journals::audit_package::execute(
                self.conn()?,
                args,
                &paths.exports_root,
                &paths.attachments_root,
                &ReportSources,
            );
        }
        if matches!(
            command,
            "reports.privacy-mirror" | "ui.reports.privacy_mirror"
        ) {
            return kassiber_reports::privacy_mirror::execute_with_index(
                self.conn()?,
                command,
                args,
                &mut AnalysisSources::default(),
            );
        }
        if command == lightning::SNAPSHOT {
            return lightning::execute(
                self.conn()?,
                &self.backends,
                args,
                self.lightning_gate.clone(),
                crate::version::current(),
            );
        }
        if kassiber_reports::export_request::handles(command) {
            let paths = context()?
                .resolve(&ResolveOptions {
                    data_root: Some(PathBuf::from(&self.data_root)),
                    ..Default::default()
                })
                .map_err(error)?;
            let mut args = args.clone();
            if command == "reports.cross-check" {
                if let Some(raw) = kassiber_envelope::get(&args, "xlsx")
                    .filter(|v| kassiber_envelope::truthy(v))
                    .map(kassiber_envelope::py_str)
                {
                    let path = context()?.expand_user(Path::new(&raw)).map_err(error)?;
                    if let Value::Dict(fields) = &mut args {
                        for (k, v) in fields {
                            if *k == "xlsx".into() {
                                *v = kassiber_envelope::s(path.to_string_lossy().into_owned());
                            }
                        }
                    }
                }
            }
            if !command.starts_with("ui.") {
                let key = if command == "reports.export-austrian-e1kv-csv" {
                    "dir"
                } else {
                    "file"
                };
                let raw = kassiber_envelope::get(&args, key)
                    .map(kassiber_envelope::py_str)
                    .unwrap_or_default();
                let path = context()?.expand_user(Path::new(&raw)).map_err(error)?;
                if let Value::Dict(fields) = &mut args {
                    for (k, v) in fields {
                        if *k == key.into() {
                            *v = kassiber_envelope::s(path.to_string_lossy().into_owned());
                        }
                    }
                }
            }
            let prove = verification == kassiber_reports::verify_qr::Verification::Prove;
            if !prove && proof::is_funds(command) && proof::signs(&args) {
                return Err(AppError::new(
                    "validation",
                    "A wallet's signature is part of a Kassiber Proof. Add --proof.",
                ));
            }
            if prove {
                let root = &paths.exports_root;
                if proof::is_funds(command) {
                    let conn = self.conn()?;
                    return proof::funds(conn, &self.backends, command, &args, root, &|| false);
                }
                return proof::report(self.conn()?, command, &args, root, &|| false);
            }
            if kassiber_reports::source_funds_bundle::COMMANDS.contains(&command) {
                kassiber_envelope::set(&mut args, "_comparison_page", Value::Bool(comparison_page));
                return kassiber_reports::source_funds_bundle::execute(
                    self.conn()?,
                    command,
                    &args,
                    &paths.exports_root,
                    &paths.attachments_root,
                    &ReportSources,
                );
            }
            return kassiber_reports::export_request::execute_with_page(
                verification,
                self.conn()?,
                command,
                &args,
                &paths.exports_root,
                &ReportSources,
            );
        }
        if command == "ui.exports.preview" {
            let conn = self.conn()?;
            return kassiber_reports::export_preview::preview(
                conn,
                args,
                &ReportSources,
                &|profile, refs| {
                    let text = |key| {
                        kassiber_envelope::get(profile, key)
                            .map(kassiber_envelope::py_str)
                            .unwrap_or_default()
                    };
                    let (workspace_id, profile_id) = (text("workspace_id"), text("id"));
                    kassiber_transactions::metadata::bip329_export_records(
                        conn,
                        &kassiber_transactions::Scope {
                            workspace_id: &workspace_id,
                            profile_id: &profile_id,
                        },
                        refs,
                        "all",
                    )
                },
            );
        }
        kassiber_reports::execute_with_sources(self.conn()?, command, args, &ReportSources)
    }

    /// Keeps the responses for the import and answers with their id: a long
    /// history is larger than one daemon request may be.
    fn hold_wasabi_read(&mut self, answer: &mut serde_json::Value) -> Result<(), AppError> {
        let profile_id = self.context()?.profile_id;
        let bundle = answer["bundle"].take();
        answer["same"] =
            kassiber_wallets::file_import::wasabi_same_wallet(self.conn()?, &profile_id, &bundle)?;
        let id: String = self
            .conn()?
            .query_row("SELECT lower(hex(randomblob(16)))", [], |row| row.get(0))
            .map_err(|e| error(map_sqlite_error(e)))?;
        if let Some(answer) = answer.as_object_mut() {
            answer.remove("bundle");
            answer.insert("read".into(), id.clone().into());
        }
        let bundle = kassiber_pytext::loads(&bundle.to_string())
            .map_err(|_| AppError::new("validation", "Wasabi's answer could not be read"))?;
        self.wasabi_read = Some(WasabiRead {
            id,
            profile_id,
            bundle,
        });
        Ok(())
    }
    /// Adds the accounts Wasabi named to the wallet `into`. The reply says how
    /// many were new and contains no key.
    fn store_wasabi_keys(
        &self,
        args: &serde_json::Value,
        answer: &serde_json::Value,
    ) -> Result<serde_json::Value, AppError> {
        let into = args["into"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| AppError::new("validation", "Wallet is required"))?;
        let keys = answer["keys"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|account| {
                let text = |name: &str| account[name].as_str().unwrap_or_default();
                kassiber_wallets::key_material(text("key"), Some(text("script_type")), Some("main"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let stored = self.execute_wallet(kassiber_wallets::Operation::CompleteKeys {
            profile_id: self.context()?.profile_id,
            wallet: into.into(),
            keys,
        })?;
        let added = match kassiber_envelope::get(&stored, "added") {
            Some(Value::Int(n)) => i64::try_from(n.clone()).unwrap_or_default(),
            _ => 0,
        };
        Ok(serde_json::json!({"state": "ready", "added": added}))
    }
    /// `ui.backends.query`: one fixed network question for one Bitcoin
    /// backend (the named one, else the book's default). Reached only for one
    /// explicit registered daemon request (the desktop's action, or a
    /// consented AI or MCP tool call), so the request is granted here; the
    /// gate still refuses it in offline mode and under `KASSIBER_NO_EGRESS`.
    fn backend_query(&mut self, args: &Value) -> Result<Value, AppError> {
        use kassiber_net::{Gate, Ledger};
        use kassiber_wallets::backend_query;
        let args = serde_json::from_str::<serde_json::Value>(
            &kassiber_pyjson::dumps(args, &Default::default())
                .map_err(|_| AppError::new("validation", "Invalid backend question"))?,
        )
        .map_err(|_| AppError::new("validation", "Invalid backend question"))?;
        let question = backend_query::parse(&args)?;
        let name = match args.get("backend") {
            None | Some(serde_json::Value::Null) => "",
            Some(serde_json::Value::String(name)) => name.as_str(),
            Some(_) => return Err(AppError::new("validation", "backend must be a string")),
        };
        let backend = kassiber_wallets::sync::resolve_backend(self.conn()?, &self.backends, name)?;
        let gate = Gate::new(live_offline_state, Ledger::process());
        let value = backend_query::run(
            &backend,
            &question,
            &gate,
            crate::version::current(),
            std::time::Instant::now() + backend_query::BUDGET,
        )?;
        kassiber_pytext::loads(&value.to_string())
            .map_err(|_| AppError::new("internal_error", "Invalid backend answer"))
    }

    /// `wallets checkpoints check` / `ui.wallets.checkpoints.check`: ask one
    /// Bitcoin backend (the named one, else the book's default) which of a
    /// chain-synced wallet's coins are unspent at its tip, and store the total
    /// as a `node` balance checkpoint
    /// (docs/reference/balance-checkpoints.md#checking-against-a-backend).
    /// One explicit request; the gate still refuses it offline and under
    /// `KASSIBER_NO_EGRESS`. No write lock is held while the backend answers.
    fn holdings_check(&mut self, args: &Value, cli: bool) -> Result<Value, AppError> {
        use kassiber_envelope::{get, py_str};
        use kassiber_net::{Gate, Ledger};
        use kassiber_wallets::backend_query::holdings;
        let allowed: &[&str] = if cli {
            &["wallet", "backend", "workspace", "profile"]
        } else {
            &["wallet", "backend", "expected_input_version"]
        };
        if let Value::Dict(fields) = args {
            for (key, value) in fields {
                let key = py_str(&match key {
                    kassiber_pyjson::Key::Str(key) => Value::Str(key.clone()),
                    _ => Value::Null,
                });
                let ignored = cli && matches!(value, Value::Null);
                if !allowed.contains(&key.as_str()) && !ignored {
                    return Err(AppError::new(
                        "validation",
                        "checkpoints check received unsupported arguments",
                    ));
                }
            }
        }
        let text = |key: &str| -> Result<Option<String>, AppError> {
            match get(args, key) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::Str(v)) => Ok(v
                    .as_str()
                    .map(|v| v.trim().to_owned())
                    .filter(|v| !v.is_empty())),
                Some(_) => Err(AppError::new(
                    "validation",
                    format!("{key} must be a string"),
                )),
            }
        };
        let wallet_ref = text("wallet")?
            .ok_or_else(|| AppError::new("validation", "checkpoints check requires wallet"))?;
        let backend_name = text("backend")?.unwrap_or_default();
        let scope = if cli {
            dict(
                ["workspace", "profile"]
                    .map(|key| (key, get(args, key).cloned().unwrap_or(Value::Null))),
            )
        } else {
            dict::<&str>([])
        };
        let conn = self.conn()?;
        let (_, profile) = kassiber_setup::references::scope(conn, &scope)?;
        let profile = py_str(get(&profile, "id").unwrap_or(&Value::Null));
        let wallet = kassiber_wallets::resolve(conn, &profile, &wallet_ref)?;
        let Some(kassiber_workspace::overview::ChainCoins {
            known, networks, ..
        }) = kassiber_workspace::overview::chain_coins(conn, &profile, &wallet.id)?
        else {
            return Err(AppError::new(
                "validation",
                format!("'{}' is not a chain-synced Bitcoin wallet", wallet.label),
            )
            .with_hint("Only wallets synced from a Bitcoin backend (descriptor or addresses) can be checked."));
        };
        let backend = kassiber_wallets::sync::resolve_backend(conn, &self.backends, &backend_name)?;
        let backend_network = backend
            .get("network")
            .and_then(|n| n.as_str())
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if !networks.is_empty()
            && !networks
                .iter()
                .any(|n| n.trim().to_ascii_lowercase() == backend_network)
        {
            return Err(AppError::new(
                "validation",
                format!(
                    "Backend '{}' is on {backend_network}, not the wallet's network",
                    backend.get("name").and_then(|n| n.as_str()).unwrap_or("")
                ),
            )
            .with_hint("Choose a backend on the same Bitcoin network as the wallet."));
        }
        let gate = Gate::new(live_offline_state, Ledger::process());
        let asked_at = kassiber_rates::time::now();
        let observed = holdings::observe(
            &backend,
            &known,
            &gate,
            crate::version::current(),
            std::time::Instant::now() + holdings::BUDGET,
        )?;
        let kind = backend.get("kind").and_then(|k| k.as_str()).unwrap_or("");
        let name = backend.get("name").and_then(|n| n.as_str()).unwrap_or("");
        let mut value = kassiber_workspace::balance_checks::record_check(
            conn,
            &profile,
            args,
            &kassiber_wallets::checkpoints::Check {
                wallet_id: &wallet.id,
                as_of_us: asked_at,
                amount_msat: observed.balance_msat(),
                coverage: observed.coverage,
                backend_kind: kind,
                backend_name: name,
                tip_height: observed.tip_height,
                tip_hash: &observed.tip_hash,
            },
        )?;
        let differences =
            kassiber_pytext::loads(&holdings::differences(&known, &observed).to_string())
                .map_err(|_| AppError::new("internal_error", "Invalid holdings check"))?;
        kassiber_envelope::set(
            &mut value,
            "check",
            dict([
                ("backend", s(name)),
                ("backend_kind", s(kind)),
                ("tip_height", Value::Int(observed.tip_height.into())),
                ("tip_hash", s(observed.tip_hash.as_str())),
                ("coverage", s(observed.coverage)),
                (
                    "coins_asked",
                    Value::Int(
                        (if observed.coverage == "known_outputs" {
                            known.unspent.len()
                        } else {
                            known.scripts.len()
                        } as i64)
                            .into(),
                    ),
                ),
                ("differences", differences),
                ("note", s(kassiber_wallets::backend_query::NOTE)),
            ]),
        );
        Ok(value)
    }

    /// `ui.wallets.spend_cost`: what spending a chain-synced wallet's stored
    /// coins would cost at the given fee rates (docs/reference/ai.md#spending-cost).
    /// Local: it contacts nothing and writes nothing.
    fn spend_cost(&mut self, args: &Value) -> Result<Value, AppError> {
        use kassiber_envelope::{get, py_str};
        let invalid = |m: &str| AppError::new("validation", m.to_owned());
        if let Value::Dict(fields) = args {
            for (key, _) in fields {
                let key = match key {
                    kassiber_pyjson::Key::Str(k) => py_str(&Value::Str(k.clone())),
                    _ => String::new(),
                };
                if !["wallet", "sat_per_vb"].contains(&key.as_str()) {
                    return Err(invalid("spend_cost received unsupported arguments"));
                }
            }
        }
        let wallet_ref = match get(args, "wallet") {
            Some(Value::Str(w)) => w.as_str().unwrap_or_default().trim().to_owned(),
            _ => String::new(),
        };
        if wallet_ref.is_empty() {
            return Err(invalid("spend_cost requires wallet"));
        }
        let number = |v: &Value| match v {
            Value::Int(n) => i64::try_from(n.clone()).ok().map(|n| n as f64),
            Value::Float(f) => Some(*f),
            _ => None,
        };
        let rates: Vec<f64> = match get(args, "sat_per_vb") {
            Some(Value::List(list)) => list.iter().map(number).collect::<Option<_>>(),
            Some(value) => number(value).map(|r| vec![r]),
            None => None,
        }
        .filter(|rates: &Vec<f64>| {
            !rates.is_empty()
                && rates.len() <= kassiber_wallets::spend_cost::MAX_RATES
                && rates
                    .iter()
                    .all(|r| r.is_finite() && *r > 0.0 && *r <= 10_000.0)
        })
        .ok_or_else(|| {
            invalid("sat_per_vb must be a fee rate or a list of up to 6 (0 to 10000 sat/vB)")
        })?;
        let conn = self.conn()?;
        let (_, profile) = kassiber_setup::references::scope(conn, &dict::<&str>([]))?;
        let profile = py_str(get(&profile, "id").unwrap_or(&Value::Null));
        let wallet = kassiber_wallets::resolve(conn, &profile, &wallet_ref)?;
        let Some(coins) = kassiber_workspace::overview::chain_coins(conn, &profile, &wallet.id)?
        else {
            return Err(AppError::new(
                "validation",
                format!("'{}' is not a chain-synced Bitcoin wallet", wallet.label),
            ));
        };
        let mut out = kassiber_wallets::spend_cost::estimate(&coins.coins, &rates);
        out["wallet"] = serde_json::json!(wallet.label);
        kassiber_pytext::loads(&out.to_string())
            .map_err(|_| AppError::new("internal_error", "Invalid spending estimate"))
    }

    /// `ui.reports.plan_sale`: one future sale for the assistant and MCP
    /// (docs/reference/tax-variants.md#planning-a-sale). The desktop's own
    /// read, with wallets named by label as in the other wallet tools.
    fn plan_sale(&mut self, args: &Value) -> Result<Value, AppError> {
        use kassiber_envelope::{get, py_str, set};
        let mut sell = Vec::new();
        for key in ["amount", "price", "at", "wallet"] {
            match get(args, key) {
                None | Some(Value::Null) => {}
                Some(value @ Value::Str(_)) => sell.push((key, value.clone())),
                Some(_) => {
                    return Err(AppError::new(
                        "validation",
                        format!("plan_sale takes {key} as text"),
                    ))
                }
            }
        }
        let mut sell = dict(sell);
        let mut kept = self.sale_plan.take();
        let conn = self.conn()?;
        let (_, profile) = kassiber_setup::references::scope(conn, &dict::<&str>([]))?;
        let profile = py_str(get(&profile, "id").unwrap_or(&Value::Null));
        if let Some(wallet) = get(&sell, "wallet").map(py_str) {
            let wallet = kassiber_wallets::resolve(conn, &profile, wallet.trim())?;
            set(&mut sell, "wallet", Value::from(wallet.id.as_str()));
        }
        let report = kassiber_journals::comparison::dispatch_with(
            conn,
            "ui.profiles.settings",
            &dict([
                ("profile_id", Value::from(profile.as_str())),
                ("compare", dict([("sell", sell)])),
            ]),
            &kassiber_setup::SystemSources,
            &mut kept,
        );
        self.sale_plan = kept;
        let report = report.map_err(|error| match error.code.as_str() {
            "comparison_blocked"
            | "journals_stale"
            | "nothing_to_sell"
            | "booked_result_changes"
            | "validation" => error,
            // An engine refusal can quote a whole transaction.
            _ => AppError::new(
                error.code,
                "This sale cannot be planned on the current book.",
            ),
        })?;
        let mut plan = get(&report, "planned_sale").cloned().unwrap_or(Value::Null);
        // Wallets by name only, as in the other wallet tools.
        let named = |rows: Vec<Value>| -> Vec<Value> {
            rows.into_iter()
                .map(|row| match row {
                    Value::Dict(fields) => Value::Dict(
                        fields
                            .into_iter()
                            .filter(|(field, _)| *field != kassiber_pyjson::Key::from("wallet_id"))
                            .collect(),
                    ),
                    other => other,
                })
                .collect()
        };
        // A model needs the best few of a book with hundreds of wallets.
        const SHOWN: usize = 12;
        for key in ["options", "holdings"] {
            if let Some(Value::List(mut rows)) = get(&plan, key).cloned() {
                if key == "holdings" {
                    let size = |row: &Value| match get(row, "available_msat") {
                        Some(Value::Int(msat)) => u64::try_from(msat.clone()).unwrap_or(0),
                        _ => 0,
                    };
                    rows.sort_by_key(|row| std::cmp::Reverse(size(row)));
                }
                let omitted = rows.len().saturating_sub(SHOWN);
                rows.truncate(SHOWN);
                if omitted > 0 {
                    set(
                        &mut plan,
                        &format!("{key}_omitted"),
                        Value::from(omitted as i64),
                    );
                }
                set(&mut plan, key, Value::List(named(rows)));
            }
        }
        if let Some(mut best) = get(&plan, "best").cloned() {
            if let Some(Value::List(legs)) = get(&best, "legs").cloned() {
                let mut legs = legs;
                let omitted = legs.len().saturating_sub(SHOWN);
                legs.truncate(SHOWN);
                if omitted > 0 {
                    set(&mut best, "legs_omitted", Value::from(omitted as i64));
                }
                set(&mut best, "legs", Value::List(named(legs)));
                set(&mut plan, "best", best);
            }
        }
        set(&mut plan, "planning_only", Value::Bool(true));
        Ok(plan)
    }

    /// Workspace shell reads (`kassiber-workspace`); `None` for other operations.
    fn workspace_read(&self, operation: &str, args: &Value) -> Option<Result<Value, AppError>> {
        use kassiber_envelope::{get, truthy};
        use kassiber_workspace::{overview, readiness};
        if !matches!(
            operation,
            "health"
                | "next-actions"
                | "ui.workspace.health"
                | "ui.next_actions"
                | "ui.review.badges"
                | "ui.overview.snapshot"
                | "ui.workspace.overview.snapshot"
        ) {
            return None;
        }
        Some((|| {
            let conn = self.conn()?;
            match operation {
                "ui.overview.snapshot" => {
                    return overview::overview(conn, &Default::default(), &SetupSources)
                }
                "ui.workspace.overview.snapshot" => {
                    let args = (*args != Value::Null).then_some(args);
                    return overview::workspace_overview(
                        conn,
                        args,
                        &Default::default(),
                        &SetupSources,
                    );
                }
                _ => {}
            }
            let cli = !operation.starts_with("ui.");
            let flag = |key| get(args, key).is_some_and(truthy);
            if cli && flag("workspace") != flag("profile") {
                return Err(AppError::new(
                    "validation",
                    format!("{operation} requires --workspace and --profile together"),
                ));
            }
            let (context, profile) = if cli && flag("workspace") {
                let (workspace, profile) = kassiber_setup::references::scope(conn, args)?;
                let id = |row: &Value| kassiber_envelope::py_str(get(row, "id").unwrap());
                readiness::scope(conn, Some((&id(&workspace), &id(&profile))))?
            } else {
                readiness::scope(conn, None)?
            };
            if operation == "ui.review.badges" {
                return readiness::badges(conn, profile.as_ref());
            }
            let health = readiness::health(conn, &context, profile.as_ref())?;
            if matches!(operation, "health" | "ui.workspace.health") {
                return Ok(health);
            }
            readiness::next_actions(health, || {
                kassiber_journals::report_blockers::rates_coverage(
                    conn,
                    &dict([("limit", Value::Int(1.into()))]),
                )
            })
        })())
    }
    fn execute_wallet(&self, operation: kassiber_wallets::Operation) -> Result<Value, AppError> {
        #[cfg(feature = "test-harness")]
        if let (Ok(id), Ok(created_at)) = (
            std::env::var("KASSIBER_RUST_TEST_WALLET_ID"),
            std::env::var("KASSIBER_RUST_TEST_WALLET_TIME"),
        ) {
            return kassiber_wallets::execute_with_creation_identity(
                self.conn()?,
                operation,
                Some(&kassiber_wallets::CreationIdentity { id, created_at }),
            );
        }
        kassiber_wallets::execute(self.conn()?, operation)
    }
    fn conn(&self) -> Result<&Connection, AppError> {
        self.book
            .as_ref()
            .map(StoredBook::connection)
            .ok_or_else(|| AppError::new("internal_error", "book is closed"))
    }

    /// One confirmed file import and its history are a single
    /// write. Keep previews out of history and release the hook on errors.
    fn file_with_history(
        &mut self,
        profile: &str,
        import: impl FnOnce(&Connection, &Connection) -> Result<Value, AppError>,
    ) -> Result<Value, AppError> {
        let trace = Trace::start(self.conn_mut()?)?;
        let result = (|| {
            let conn = self.conn()?;
            let copy = private_copy(conn)?;
            let lock = kassiber_store::WriteLock::begin(conn, "file_with_history")
                .map_err(kassiber_wallets::database_error)?;
            let result = import(&lock, &copy)?;
            record_import(&lock, profile, &trace, &copy)?;
            lock.commit().map_err(kassiber_wallets::database_error)?;
            Ok(result)
        })();
        Trace::stop(self.conn_mut()?)?;
        result
    }

    fn conn_mut(&mut self) -> Result<&mut Connection, AppError> {
        self.book
            .as_mut()
            .map(StoredBook::connection_mut)
            .ok_or_else(|| AppError::new("internal_error", "book is closed"))
    }

    /// Stored bytes first. Only an explicit `lookup` can ask the wallet's own
    /// Electrum server, and only while the same setting that covers the
    /// graph's wallet-backend lookup allows it. The gate checks both again
    /// for every request.
    fn raw_transaction(&mut self, args: &Value) -> Result<Value, AppError> {
        let invalid = || AppError::new("validation", "Invalid raw transaction request");
        let raw = kassiber_pyjson::dumps(args, &Default::default()).map_err(|_| invalid())?;
        let request: serde_json::Value = serde_json::from_str(&raw).map_err(|_| invalid())?;
        let allowed = || {
            context().is_ok_and(|ctx| {
                !wallet_backend_offline(&ctx)
                    && kassiber_setup::wallet_backend_lookup::enabled_for(&ctx)
            })
        };
        let gate = kassiber_net::Gate::new(
            move || {
                if allowed() {
                    kassiber_net::Offline::Online
                } else {
                    kassiber_net::Offline::Offline
                }
            },
            kassiber_net::Ledger::process(),
        );
        let grant =
            (request.get("lookup").is_some() && allowed()).then_some((&self.backends, &gate));
        let data = kassiber_wallets::transaction_bytes::read(self.conn()?, &request, grant)?;
        kassiber_pytext::loads(&data.to_string()).map_err(|_| invalid())
    }
}

impl Book for RealBook {
    fn refresh_journals(
        &mut self,
        context: &BookContext,
        auto_pair: bool,
        automatic: bool,
        cancel: &kassiber_wallets::scan::Cancellation,
        progress: &mut dyn FnMut(&Value) -> Result<(), AppError>,
    ) -> Result<Box<dyn JournalReply + '_>, AppError> {
        let slot = kassiber_wallets::freshness::planning::Execution::acquire()?;
        let result = journals::explicit(
            self.conn()?,
            context,
            auto_pair,
            automatic,
            cancel,
            progress,
        )?;
        Ok(Box::new(NativeJournalReply {
            result,
            _slot: Some(slot),
        }))
    }
    fn journal_view(&mut self, kind: &str, args: Option<&Value>) -> Result<Value, AppError> {
        self.journal_view_as(kind, args, "gui")
    }
    fn journal_view_as(
        &mut self,
        kind: &str,
        args: Option<&Value>,
        source: &str,
    ) -> Result<Value, AppError> {
        if matches!(kind, "journals.verify" | "ui.journals.verify") {
            #[cfg(feature = "test-harness")]
            let sources = journals::Sources;
            #[cfg(not(feature = "test-harness"))]
            let sources = kassiber_transfers::SystemSources;
            return reproduce::verify_journals(self.conn()?, kind, args, &sources);
        }
        if kind == "ui.journals.quarantine.resolve" {
            let empty = kassiber_envelope::dict::<&str>([]);
            let args = match args {
                None | Some(Value::Null) => &empty,
                Some(value @ Value::Dict(_)) => value,
                Some(other) => {
                    return Err(AppError::new("validation", "daemon args must be an object")
                        .with_details(kassiber_envelope::dict([(
                            "type",
                            kassiber_envelope::s(kassiber_envelope::type_name(other)),
                        )])))
                }
            };
            return journals::quarantine_resolve(
                self.conn()?,
                &|| self.resolve_scope(None, None),
                args,
                source,
            );
        }
        if let Some(result) =
            journals::cli_command(self.conn()?, kind, args.unwrap_or(&Value::Null), &|w, p| {
                self.resolve_scope(w, p)
            })
        {
            // CLI leaves; their arguments come from the parser, never a client.
            return result;
        }
        if kind == "journals.quarantine.groups" {
            // The CLI leaf; its arguments come from the parser, never a client.
            let args = args.expect("parsed CLI arguments");
            return journals::quarantine_groups_command(self.conn()?, args, &|w, p| {
                self.resolve_scope(w, p)
            });
        }
        kassiber_journals::views::execute(self.conn()?, kind, args)
    }
    fn recount_transfer_candidates(
        &mut self,
        workspace: Option<&Value>,
        profile: Option<&Value>,
    ) -> Result<(), AppError> {
        #[cfg(feature = "test-harness")]
        let sources = journals::Sources;
        #[cfg(not(feature = "test-harness"))]
        let sources = kassiber_transfers::SystemSources;
        kassiber_journals::service::recount_transfer_candidates(
            self.conn()?,
            workspace,
            profile,
            &sources,
        )
        .map_err(kassiber_journals::service::application_error)
    }

    fn process_journals(
        &mut self,
        workspace: Option<&Value>,
        profile: Option<&Value>,
        auto_pair: bool,
        progress: &mut dyn FnMut(&'static str),
    ) -> Result<Box<dyn JournalReply + '_>, JournalFailure> {
        let conn = self.conn()?;
        let result = journals::process(conn, workspace, profile, auto_pair, &mut |phase| {
            progress(phase)
        })
        .map_err(|refusal| {
            JournalFailure::from(kassiber_journals::service::application_error(refusal))
        })?;
        Ok(Box::new(NativeJournalReply {
            result,
            _slot: None,
        }))
    }

    fn chain_analysis_reads(
        &mut self,
        workspace: Option<&Value>,
        profile: Option<&Value>,
        operation: &str,
        args: &Value,
        local: &mut kassiber_wallets::analysis_index::reads::Local,
    ) -> Result<Value, AppError> {
        let (workspace, profile) = self.resolve_scope(workspace, profile)?;
        // The index's identity and clock come from the source every index
        // synchronization uses (Python's `projection_store` uuid4 and clock).
        kassiber_wallets::analysis_index::reads::execute_local(
            self.conn()?,
            &workspace,
            &profile,
            operation,
            args,
            &mut AnalysisSources::default(),
            local,
        )
    }

    fn chain_analysis_decode_ai_args(
        &mut self,
        profile: &str,
        args: &Value,
    ) -> Result<Value, AppError> {
        kassiber_wallets::analysis_index::handles::decode_ai_args(self.conn()?, profile, args)
    }

    fn chain_analysis_issue_ai_references(
        &mut self,
        profile: &str,
        values: &[String],
    ) -> Result<Vec<String>, AppError> {
        kassiber_wallets::analysis_index::handles::issue_ai_references(
            self.conn()?,
            profile,
            values,
        )
    }

    fn diagnostics(
        &self,
        args: &Value,
        version: &str,
        error: Option<&AppError>,
    ) -> Result<Value, AppError> {
        let mut args = args.clone();
        if self.db_passphrase.as_ref().is_some_and(|p| !p.is_empty()) {
            kassiber_envelope::set(&mut args, "db_passphrase_fd", Value::Null);
            kassiber_envelope::set(
                &mut args,
                "_db_passphrase_cached",
                kassiber_envelope::s("<present>"),
            );
        }
        let conn = self.conn()?;
        let state = kassiber_diagnostics::state::state(conn, self.backends.diagnostics_summary())?;
        Ok(kassiber_diagnostics::report::collect(
            &args,
            version,
            &kassiber_diagnostics::report::now()?,
            Some(state),
            kassiber_diagnostics::state::checks(Some(conn)),
            error,
        ))
    }

    fn backup_fingerprint(
        &self,
        project: Option<&str>,
    ) -> Result<kassiber_backup::desktop::Fingerprint, AppError> {
        kassiber_backup::desktop::fingerprint(self.conn()?, Path::new(&self.data_root), project)
    }
    fn ai_checkpoint(&self) -> Result<Option<String>, AppError> {
        if !self.book.as_ref().is_some_and(StoredBook::encrypted) {
            return Ok(None);
        }
        let failed = || {
            AppError::new(
                "checkpoint_failed",
                "The change was stopped because an encrypted restore point could not be saved.",
            )
            .with_hint("Check available disk space and permissions in Data & storage.")
        };
        let pass = self.db_passphrase.as_ref().ok_or_else(failed)?;
        kassiber_backup::checkpoint::create(self.conn()?, Path::new(&self.data_root), pass.expose())
            .map(Some)
            .map_err(|_| failed())
    }
    fn checkpoint_counts(&self) -> Result<Value, AppError> {
        kassiber_backup::checkpoint::counts(self.conn()?)
    }
    fn backup_summary(&self) -> Result<Value, AppError> {
        kassiber_backup::desktop::summary(self.conn()?)
    }
    fn backup_export(
        &self,
        output: &Path,
        passphrase: &str,
        version: &str,
    ) -> Result<Value, AppError> {
        let resolved = context()?
            .resolve_for_bootstrap(&ResolveOptions {
                data_root: Some(PathBuf::from(&self.data_root)),
                ..Default::default()
            })
            .map_err(error)?;
        kassiber_backup::desktop::export(
            &resolved,
            output,
            self.db_passphrase.as_ref().map(Secret::expose),
            passphrase,
            version,
        )
    }
    fn close_for_restore(
        &mut self,
        expected: &kassiber_backup::desktop::Fingerprint,
        project: Option<&str>,
    ) -> Result<(), AppError> {
        kassiber_backup::desktop::check_close(
            self.conn()?,
            Path::new(&self.data_root),
            project,
            expected,
        )?;
        self.close()
    }
    /// Detached inputs and publication for terminal local programs only.
    fn calculation_quotes(&self, pair: &str, times: &[String]) -> Result<Value, AppError> {
        let conn = self.conn()?;
        let limit =
            kassiber_setup::book_settings::rate_age_minutes(conn, &self.context()?.profile_id)?;
        kassiber_rates::observations(conn, pair, times, limit)
    }
    fn save_calculation(
        &self,
        version: &str,
        format: &str,
        rows: &[Vec<String>],
    ) -> Result<String, AppError> {
        if self.book.as_ref().is_some_and(StoredBook::encrypted) {
            let (_, profile) = self.resolve_scope(None, None)?;
            let bytes =
                kassiber_reports::analysis::render(format, rows, &kassiber_rates::time::iso_now())?;
            return kassiber_ai::chat::workspace::save_generated(
                self.conn()?,
                &profile,
                format,
                &bytes,
                || {
                    Ok(self.resolve_scope(None, None)?.1 == profile
                        && self.revision()?.as_deref() == Some(version))
                },
            );
        }
        let paths = context()?
            .resolve(&ResolveOptions {
                data_root: Some(PathBuf::from(&self.data_root)),
                ..Default::default()
            })
            .map_err(error)?;
        kassiber_reports::analysis::save(
            &paths.exports_root,
            format,
            rows,
            &kassiber_rates::time::iso_now(),
            || Ok(self.revision()?.as_deref() == Some(version)),
        )
    }
    fn rates(&mut self, command: &str, args: &Value) -> Result<Value, AppError> {
        use kassiber_envelope::{py_str, truthy};
        if command == "ui.rates.rebuild" {
            return self.rates_rebuild(args);
        }
        if command == rates_history::STATUS {
            return self.history_status();
        }
        let source = kassiber_envelope::get(args, "source").map(py_str);
        if command == "sync"
            && source.is_some_and(|v| {
                v == kassiber_rates::history::PROVIDER
                    || v == kassiber_rates::history::approximate::PROVIDER
            })
        {
            // `rates sync` never recalculates; its caller does.
            return self.history_request(args, None, false)?.run(self);
        }
        if command == "ui.rates.coverage" {
            return kassiber_journals::report_blockers::rates_coverage(self.conn()?, args);
        }
        if command.starts_with("ui.") {
            return kassiber_rates::desktop_command(self.conn()?, command, args, &self.rates);
        }
        // A local archive needs no network grant, and knows more pairs than one covers.
        let local = kassiber_envelope::get(args, "source")
            .map(py_str)
            .is_some_and(|source| source.trim().eq_ignore_ascii_case("kraken-csv"));
        let consent = if !local && ["sync", "rebuild"].contains(&command) {
            let source = kassiber_envelope::get(args, "source")
                .map(py_str)
                .unwrap_or_else(|| "coinbase-exchange".into())
                .trim()
                .to_lowercase();
            let pair = kassiber_envelope::get(args, "pair")
                .filter(|v| truthy(v))
                .map(py_str);
            Some(kassiber_rates::FetchConsent::explicit(
                self.conn()?,
                if command == "sync" {
                    kassiber_rates::FetchAction::Sync
                } else {
                    kassiber_rates::FetchAction::Rebuild
                },
                &source,
                pair.as_deref(),
            )?)
        } else {
            None
        };
        kassiber_rates::command(self.conn()?, command, args, &self.rates, consent.as_ref())
    }

    fn current_default_backend(&self) -> Option<String> {
        Some(self.backends.default_backend.clone())
    }
    fn connection_request(
        &mut self,
        kind: &str,
        args: &Value,
        expected: Option<&BookContext>,
    ) -> Result<ConnectionReply, AppError> {
        let step = if exchange::COMMANDS.contains(&kind) {
            self.exchange_request(kind, args, expected)?
        } else if coinos::COMMANDS.contains(&kind) {
            self.coinos_request(kind, args, expected)?
        } else if kind == rates_history::FETCH {
            self.history_request(args, expected, true)?
        } else {
            return self.service(kind, args).map(ConnectionReply::Ready);
        };
        step.start(self)
    }

    fn interrupt_connection(&mut self, id: std::thread::ThreadId, reason: AppError) {
        if let Some(read) = self.connection_reads.get_mut(&id) {
            read.interrupt(reason);
        }
    }

    fn finish_connection(
        &mut self,
        id: std::thread::ThreadId,
        mode: FinishRead,
    ) -> Option<Result<Value, AppError>> {
        self.end_read(id, mode)
    }

    fn service(&mut self, operation: &str, args: &Value) -> Result<Value, AppError> {
        let variant = match operation {
            "profiles.settings" | "ui.profiles.settings" => Some("compare"),
            "profiles.configure" | "ui.profiles.update" => Some("save_variant"),
            _ => None,
        };
        if variant.is_some_and(|key| {
            kassiber_envelope::get(args, key).is_some_and(|v| !matches!(v, Value::Null))
        }) {
            let mut kept = self.sale_plan.take();
            let answer = kassiber_journals::comparison::dispatch_with(
                self.conn()?,
                operation,
                args,
                &SetupSources,
                &mut kept,
            );
            self.sale_plan = kept;
            return answer;
        }
        if kassiber_wallets::account_groups::KINDS.contains(&operation) {
            return kassiber_wallets::account_groups::execute(
                self.conn()?,
                operation,
                args,
                &self.backends,
            );
        }
        if kassiber_wallets::signature_checks::KINDS.contains(&operation) {
            let invalid = || AppError::new("validation", "Invalid signature request");
            let raw = kassiber_pyjson::dumps(args, &Default::default()).map_err(|_| invalid())?;
            let request = serde_json::from_str(&raw).map_err(|_| invalid())?;
            let data =
                kassiber_wallets::signature_checks::execute(self.conn()?, operation, &request)?;
            return kassiber_pytext::loads(&data.to_string()).map_err(|_| invalid());
        }
        if connections::COMMANDS.contains(&operation) {
            return self.connection_service(operation, args);
        }
        if exchange::COMMANDS.contains(&operation) {
            return self.exchange_request(operation, args, None)?.run(self);
        }
        if coinos::COMMANDS.contains(&operation) {
            return self.coinos_request(operation, args, None)?.run(self);
        }
        if sources::COMMANDS.contains(&operation) {
            return self.sources_service(operation, args);
        }
        if let Some(result) = self.workspace_read(operation, args) {
            return result;
        }
        if operation == "ui.wallets.addresses" {
            let invalid = || AppError::new("validation", "Invalid Bitcoin address request");
            let raw = kassiber_pyjson::dumps(args, &Default::default()).map_err(|_| invalid())?;
            let request = serde_json::from_str(&raw).map_err(|_| invalid())?;
            let data = kassiber_wallets::addresses::page(self.conn()?, &request)?;
            return kassiber_pytext::loads(&data.to_string()).map_err(|_| invalid());
        }
        if operation == kassiber_wallets::labels::KIND {
            let invalid = || AppError::new("validation", "Invalid wallet label request");
            let raw = kassiber_pyjson::dumps(args, &Default::default()).map_err(|_| invalid())?;
            let request = serde_json::from_str(&raw).map_err(|_| invalid())?;
            let data = kassiber_wallets::labels::read(self.conn()?, &request)?;
            return kassiber_pytext::loads(&data.to_string()).map_err(|_| invalid());
        }
        // Balance checkpoints (docs/reference/balance-checkpoints.md): the
        // CLI names its scope, the daemon uses the active book. Local only.
        if let Some((leaf, cli)) = operation
            .strip_prefix("wallets.checkpoints.")
            .map(|leaf| (leaf, true))
            .or_else(|| {
                operation
                    .strip_prefix("ui.wallets.checkpoints.")
                    .map(|leaf| (leaf, false))
            })
            // The assistant's balance trace (balance_trace.rs).
            .or_else(|| (operation == "ui.wallets.balance_trace").then_some(("trace", false)))
            .filter(|(leaf, _)| kassiber_workspace::balance_checks::OPERATIONS.contains(leaf))
        {
            let conn = self.conn()?;
            let scope = if cli {
                dict(["workspace", "profile"].map(|key| {
                    (
                        key,
                        kassiber_envelope::get(args, key)
                            .cloned()
                            .unwrap_or(Value::Null),
                    )
                }))
            } else {
                dict::<&str>([])
            };
            let (_, profile) = kassiber_setup::references::scope(conn, &scope)?;
            let profile = kassiber_envelope::py_str(
                kassiber_envelope::get(&profile, "id").unwrap_or(&Value::Null),
            );
            return kassiber_workspace::balance_checks::execute(conn, &profile, leaf, args, cli);
        }
        // Merchant evidence (docs/reference/coinos.md#merchant-invoices):
        // a local read of what syncs stored; evidence only.
        if operation == "wallets.merchant-evidence" {
            let conn = self.conn()?;
            let field = |key: &str| kassiber_envelope::get(args, key).cloned();
            let scope =
                dict(["workspace", "profile"].map(|key| (key, field(key).unwrap_or(Value::Null))));
            let (_, profile) = kassiber_setup::references::scope(conn, &scope)?;
            let profile = kassiber_envelope::py_str(
                kassiber_envelope::get(&profile, "id").unwrap_or(&Value::Null),
            );
            let text = |key: &str| match field(key) {
                Some(value @ Value::Str(_)) => Some(kassiber_envelope::py_str(&value)),
                _ => None,
            };
            let wallet = match text("wallet") {
                Some(reference) => Some(kassiber_wallets::resolve(conn, &profile, &reference)?.id),
                None => None,
            };
            let transaction = match text("transaction") {
                Some(reference) => Some(kassiber_transactions::lookup::row_id(
                    &kassiber_transactions::lookup::resolve_transaction_str(
                        conn, &profile, &reference, None,
                    )?,
                )),
                None => None,
            };
            let limit = match field("limit") {
                Some(Value::Int(n)) => i64::try_from(n).unwrap_or(1000),
                _ => 100,
            };
            return kassiber_transactions::merchant_evidence::list(
                conn,
                &profile,
                kassiber_transactions::merchant_evidence::Filter {
                    wallet_id: wallet.as_deref(),
                    transaction_id: transaction.as_deref(),
                    limit,
                },
            );
        }
        if operation == "ui.secrets.migrate_credentials" {
            // `migrate_dotenv_credentials(conn, env_file)`, then reload and
            // merge the rewritten runtime configuration.
            let env_file = PathBuf::from(kassiber_envelope::py_str(
                kassiber_envelope::get(args, "env_file").unwrap_or(&Value::Null),
            ));
            let conn = self
                .book
                .as_ref()
                .ok_or_else(|| AppError::new("internal_error", "book is closed"))?
                .connection();
            let result = kassiber_secrets::credentials::migrate(conn, &env_file)?;
            let mut config = backends::Config::load(&env_file)?;
            config.merge(conn)?;
            self.backends = config;
            return Ok(result);
        }
        if operation == "ui.egress.allowlist" {
            let conn = self
                .book
                .as_ref()
                .ok_or_else(|| AppError::new("internal_error", "book is closed"))?
                .connection();
            return egress_inputs(&self.backends, Some(conn));
        }
        if operation == "ui.onboarding.complete" {
            let conn = self
                .book
                .as_ref()
                .ok_or_else(|| AppError::new("internal_error", "book is closed"))?
                .connection();
            return self.backends.onboard(conn, args, &SetupSources);
        }
        if operation == "ui.wallets.detect_script_types" {
            return self.detect_script_types(args);
        }
        if operation == "ui.wallets.identify" {
            return self.identify_wallets(args);
        }
        if operation == kassiber_wallets::transaction_bytes::KIND {
            return self.raw_transaction(args);
        }
        if operation == kassiber_wallets::payment_path::SIGNERS {
            return proof::signers(self.conn()?, &self.backends, args);
        }
        if operation == "ui.wallets.output_descriptor" {
            return kassiber_wallets::descriptors::output_descriptor(self.conn()?, args);
        }
        if kassiber_chain::probes::KINDS.contains(&operation) {
            use kassiber_net::{Gate, Ledger};
            let args = serde_json::from_str::<serde_json::Value>(
                &kassiber_pyjson::dumps(args, &Default::default())
                    .map_err(|_| AppError::new("validation", "Invalid probe arguments"))?,
            )
            .map_err(|_| AppError::new("validation", "Invalid probe arguments"))?;
            let book_id = setting(self.conn()?, "database_instance_id")?
                .ok_or_else(|| AppError::new("validation", "Book identity is unavailable"))?;
            // Older daemons only resolve "backend". A status request must leave
            // that and the inline URL absent so they cannot run a full probe.
            let selector =
                if operation == "ui.backends.bitcoinrpc.test" && args["status_only"] == true {
                    "status_backend"
                } else {
                    "backend"
                };
            let saved = args
                .get(selector)
                .and_then(serde_json::Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(|name| self.backends.resolve(self.conn()?, name))
                .transpose()?;
            let gate = Gate::new(live_offline_state, Ledger::process());
            // This branch is reached only for one explicit registered daemon
            // request, after expected_scope and database unlock checks.
            let consent =
                kassiber_chain::probes::ProbeConsent::explicit(operation, &args, &book_id);
            let value = kassiber_chain::probes::Probes::new(gate, crate::version::current()).run(
                operation,
                &args,
                &book_id,
                saved,
                Some(&consent),
            )?;
            let mut value = value;
            if operation == "ui.backends.wasabi.history" {
                self.wasabi_read = None;
                if value["state"] == "ready" {
                    self.hold_wasabi_read(&mut value)?;
                }
            }
            if operation == "ui.backends.wasabi.keys" && value["state"] == "ready" {
                value = self.store_wasabi_keys(&args, &value)?;
            }
            return Ok(kassiber_chain::probes::python_payload(operation, &value));
        }
        if matches!(
            operation,
            "ui.profiles.separate_plan" | "ui.profiles.separate"
        ) {
            return kassiber_setup::projects::separate::execute(
                self.conn()?,
                &context()?,
                Path::new(&self.data_root),
                args,
                operation == "ui.profiles.separate",
            );
        }
        if operation == "ui.profiles.delete" {
            let attachments = context()?
                .state_root_for_data(Path::new(&self.data_root))
                .map_err(error)?
                .join("attachments");
            return kassiber_setup::projects::delete::execute(self.conn()?, args, &attachments);
        }
        if operation == kassiber_runtime::store::BOOK_LABEL {
            return Ok(s(kassiber_setup::projects::delete::target(
                self.conn()?,
                args,
            )?
            .1));
        }
        if operation == "ui.profiles.reset_data" {
            let attachments = context()?
                .state_root_for_data(Path::new(&self.data_root))
                .map_err(error)?
                .join("attachments");
            return kassiber_setup::profile_reset::execute(
                self.conn()?,
                args,
                &attachments,
                &SetupSources,
            );
        }
        if certificates::COMMANDS.contains(&operation) {
            return self.backend_certificate(operation, args);
        }
        if operation == "ui.backends.query" {
            return self.backend_query(args);
        }
        if operation == "ui.wallets.spend_cost" {
            return self.spend_cost(args);
        }
        if operation == "ui.reports.plan_sale" {
            return self.plan_sale(args);
        }
        if matches!(
            operation,
            "wallets.checkpoints.check" | "ui.wallets.checkpoints.check"
        ) {
            return self.holdings_check(args, operation.starts_with("wallets."));
        }
        if operation == "backends.query" {
            // `kassiber backends query`: the same questions from the CLI, an
            // explicit user command. Only the question's own arguments pass.
            let keys = ["question", "backend", "height", "hash", "txid"];
            let picked = kassiber_envelope::dict(keys.iter().filter_map(|key| {
                kassiber_envelope::get(args, key)
                    .filter(|value| !matches!(value, Value::Null))
                    .map(|value| (*key, value.clone()))
            }));
            return self.backend_query(&picked);
        }
        if operation == "ui.backends.lightning.test" {
            // One explicit desktop request for one configured backend.
            return lightning::backend_test(
                self.conn()?,
                &self.backends,
                args,
                self.lightning_gate.clone(),
                crate::version::current(),
            );
        }
        if kassiber_wallets::freshness::settings::KINDS.contains(&operation) {
            return kassiber_wallets::freshness::settings::execute(
                self.conn()?,
                operation,
                args,
                &SetupSources,
            );
        }
        if operation.starts_with("backends.") || operation.starts_with("ui.backends.") {
            let conn = self
                .book
                .as_ref()
                .ok_or_else(|| AppError::new("internal_error", "book is closed"))?
                .connection();
            if matches!(
                operation,
                "backends.update"
                    | "backends.delete"
                    | "backends.set-default"
                    | "backends.clear-default"
            ) {
                self.backends.seed_configuration(conn)?;
                self.backends.merge(conn)?;
            }
            return self.backends.execute(conn, operation, args, &SetupSources);
        }
        if matches!(operation, "networks.split" | "ui.networks.partition_export") {
            use kassiber_envelope::{dict, get, py_str};
            let desktop = operation.starts_with("ui.");
            let scope = if desktop {
                dict::<&str>([])
            } else {
                args.clone()
            };
            let (_, profile) = kassiber_setup::references::scope(self.conn()?, &scope)?;
            let mut payload = args.clone();
            if let Value::Dict(fields) = &mut payload {
                for (from, to) in [
                    ("declare_wallet", "declared_wallet_ids"),
                    ("wallet", "wallet_ids"),
                ] {
                    if let Some(v) = get(args, from) {
                        fields.push((to.into(), v.clone()));
                    }
                }
            }
            let password = if desktop {
                None
            } else {
                match get(args, "backup_passphrase_fd") {
                    Some(Value::Int(fd)) => Some(
                        kassiber_secrets::read_passphrase_from_fd(
                            i32::try_from(fd.clone()).map_err(|_| {
                                AppError::new(
                                    "invalid_passphrase",
                                    "passphrase descriptor must be non-negative",
                                )
                            })?,
                        )
                        .map_err(error)?,
                    ),
                    _ => None,
                }
            };
            let path = get(args, if desktop { "file_path" } else { "file" })
                .filter(|v| !matches!(v, Value::Null))
                .map(py_str)
                .unwrap_or_default();
            let destination = if path.trim().is_empty() {
                std::path::PathBuf::new()
            } else {
                std::path::absolute(context()?.expand_user(Path::new(&path)).map_err(error)?)
                    .map_err(|e| AppError::new("internal_error", e.to_string()))?
            };
            let recipient = get(args, "recipient")
                .filter(|v| !matches!(v, Value::Null))
                .map(py_str);
            let desktop_password = if desktop {
                get(args, "backup_passphrase")
                    .filter(|v| !matches!(v, Value::Null))
                    .map(|v| Secret::new(py_str(v)))
            } else {
                None
            };
            let attachments = context()?
                .state_root_for_data(Path::new(&self.data_root))
                .map_err(error)?
                .join("attachments");
            return kassiber_setup::networks::partition::export(
                self.conn()?,
                &get(&profile, "id").map(py_str).expect("profile id"),
                &payload,
                kassiber_setup::networks::partition::Export {
                    data_root: Path::new(&self.data_root),
                    attachments_root: &attachments,
                    destination: &destination,
                    recipient: recipient.as_deref(),
                    backup_passphrase: password
                        .as_ref()
                        .map(|p| p.expose())
                        .or_else(|| desktop_password.as_ref().map(Secret::expose)),
                    db_passphrase: self.db_passphrase.as_ref().map(Secret::expose),
                },
                &kassiber_setup::SystemSources,
            );
        }
        kassiber_setup::execute(self.conn()?, operation, args, &SetupSources)
    }
    fn documents(
        &mut self,
        workspace: Option<&Value>,
        profile: Option<&Value>,
        command: &kassiber_transactions::documents::Command,
    ) -> Result<Value, AppError> {
        kassiber_transactions::documents::validate_before_scope(command)?;
        let (workspace_id, profile_id) = self.resolve_scope(workspace, profile)?;
        let paths = context()?
            .resolve(&ResolveOptions {
                data_root: Some(PathBuf::from(&self.data_root)),
                ..Default::default()
            })
            .map_err(error)?;
        kassiber_transactions::documents::execute(
            self.conn()?,
            &kassiber_transactions::Scope {
                workspace_id: &workspace_id,
                profile_id: &profile_id,
            },
            &paths.attachments_root,
            command,
        )
    }
    fn bank_statements(
        &mut self,
        workspace: Option<&Value>,
        profile: Option<&Value>,
        command: &kassiber_transactions::bank_statements::Command,
    ) -> Result<Value, AppError> {
        use kassiber_transactions::bank_statements::Command;
        let (workspace_id, profile_id) = self.resolve_scope(workspace, profile)?;
        let paths = context()?
            .resolve(&ResolveOptions {
                data_root: Some(PathBuf::from(&self.data_root)),
                ..Default::default()
            })
            .map_err(error)?;
        let scope = kassiber_transactions::Scope {
            workspace_id: &workspace_id,
            profile_id: &profile_id,
        };
        match command {
            Command::Accept {
                lines,
                transactions,
                suggestion: None,
            } => kassiber_reports::source_funds_bank::accept(
                self.conn()?,
                &scope,
                lines,
                transactions,
                &ReportSources,
            ),
            Command::Accept {
                lines,
                transactions,
                suggestion: Some(suggestion),
            } => kassiber_reports::source_funds_bank::accept_suggestion(
                self.conn()?,
                &scope,
                lines,
                transactions,
                suggestion,
                &ReportSources,
            ),
            other => kassiber_transactions::bank_statements::execute(
                self.conn()?,
                &scope,
                &paths.attachments_root,
                other,
            ),
        }
    }
    fn commercial(
        &mut self,
        workspace: Option<&Value>,
        profile: Option<&Value>,
        command: &kassiber_transactions::commercial::Command,
    ) -> Result<Value, AppError> {
        let (workspace_id, profile_id) = self.resolve_scope(workspace, profile)?;
        kassiber_transactions::commercial::execute(
            self.conn()?,
            &kassiber_transactions::Scope {
                workspace_id: &workspace_id,
                profile_id: &profile_id,
            },
            command,
        )
    }
    fn transaction_desktop(
        &mut self,
        projection: kassiber_transactions::desktop::Projection,
        args: Option<&Value>,
    ) -> Result<Value, AppError> {
        let context = self.context()?;
        kassiber_transactions::desktop::execute(
            self.conn()?,
            &kassiber_transactions::Scope {
                workspace_id: &context.workspace_id,
                profile_id: &context.profile_id,
            },
            projection,
            args,
            &|out_id, in_id| {
                kassiber_transfers::review_reading::reading(
                    self.conn()?,
                    &kassiber_transfers::Scope {
                        workspace_id: &context.workspace_id,
                        profile_id: &context.profile_id,
                    },
                    out_id,
                    in_id,
                )
            },
        )
    }

    fn report_read_sync(&mut self, force: bool) -> Result<Option<Value>, AppError> {
        use kassiber_envelope::{get, set, truthy};
        use kassiber_wallets::freshness::planning::{Plan, Request, Scope};
        use std::time::{Duration, Instant};
        const MIN_INTERVAL: Duration = Duration::from_secs(60);
        let context = self.context()?;
        if context.profile_id.is_empty() {
            return Ok(None);
        }
        let profile = context.profile_id.clone();
        let (mut sources, start_time) = sync_sources();
        let policy = kassiber_wallets::freshness::Queue::new(self.conn()?, sources.as_mut())
            .policy(&profile)?;
        if !force && !get(&policy, "report_read_sync").is_some_and(truthy) {
            return Ok(None);
        }
        let failure = |error: &AppError| {
            dict([
                ("ok", Value::Bool(false)),
                (
                    "reason",
                    s(if error.code.is_empty() {
                        "sync_failed"
                    } else {
                        error.code.as_str()
                    }),
                ),
                (
                    "message",
                    s(kassiber_wallets::freshness::ui::text(&error.message)),
                ),
            ])
        };
        // Without any backend Python runs `_wallets_sync_payload({"all":
        // True}, strict=False)`: no rates, and a journal step only when forced
        // (an explicit trigger).
        let unconfigured = {
            // The book's stored backends and tombstones, as Python's merged
            // runtime configuration sees them.
            // A merge that fails (a stored default naming no backend) is a
            // configuration the backend path reports.
            let mut current = self.backends.clone();
            current.merge(self.conn()?).is_ok()
                && current.default_backend.is_empty()
                && current.names().is_empty()
        };
        let request = Request {
            scope: Scope::ActiveProfile,
            wallet: None,
            rates: unconfigured.then_some(false),
            journals: (!unconfigured || !force).then_some(false),
            force_full: false,
            auto_pair: unconfigured,
            wallets_sync: unconfigured,
        };
        let plan = {
            let backends = &self.backends;
            Plan::new(
                self.conn()?,
                &request,
                crate::version::current(),
                |conn, name| kassiber_wallets::sync::resolve_backend(conn, backends, name),
            )
        };
        // Another refresh holds the execution slot: the automatic attempt
        // answers busy without counting against the rate limit.
        if let Err(error) = &plan {
            if error.code == "project_operation_in_progress" {
                return Ok(Some(failure(error)));
            }
        }
        if !force {
            let now = Instant::now();
            if let Some((last, cached)) = self.report_read_attempts.get(&profile) {
                let elapsed = now.duration_since(*last);
                if elapsed < MIN_INTERVAL {
                    let mut payload = match cached {
                        None => dict([
                            ("ok", Value::Bool(true)),
                            ("status", s("skipped")),
                            ("reason", s("auto_sync_rate_limited")),
                        ]),
                        Some(cached) => {
                            let mut payload = cached.clone();
                            set(&mut payload, "status", s("cached"));
                            set(&mut payload, "reason", s("auto_sync_rate_limited"));
                            payload
                        }
                    };
                    let retry = (MIN_INTERVAL - elapsed).as_secs_f64().trunc() as i64;
                    set(
                        &mut payload,
                        "retry_after_seconds",
                        Value::Int(retry.into()),
                    );
                    return Ok(Some(payload));
                }
            }
            self.report_read_attempts
                .insert(profile.clone(), (now, None));
        }
        let outcome = (|| {
            if unconfigured {
                let plan = plan.map_err(|error| {
                    if error.code == "native_fallback_required" {
                        AppError::new(
                            "not_implemented",
                            "Report-read refresh of these sources is not implemented in the Rust daemon yet",
                        )
                        .with_details(error.details.clone().unwrap_or(Value::Null))
                    } else {
                        error
                    }
                })?;
                let consent = if force {
                    kassiber_wallets::freshness::native::Consent::explicit_trigger(&plan)
                } else {
                    kassiber_wallets::freshness::native::Consent::report_read(&plan)
                };
                let mut payload = self.freshness_execute(
                    plan,
                    &kassiber_wallets::freshness::execution::Options {
                        run: true,
                        limit: None,
                    },
                    Some(&consent),
                    &kassiber_wallets::scan::Cancellation::default(),
                    &mut |_| Ok(()),
                )?;
                // `_run_auto_sync_wallets` recomputes `ok` from the error rows.
                let failed = get(&payload, "ok") == Some(&Value::Bool(false))
                    || kassiber_wallets::freshness::ui::error_rows(
                        get(&payload, "results").unwrap_or(&Value::Null),
                    );
                set(&mut payload, "ok", Value::Bool(!failed));
                return Ok(payload);
            }
            if let Err(error) = &plan {
                if error.code == "native_fallback_required" {
                    let conn = self.conn()?;
                    if let Some(idle) = kassiber_wallets::freshness::planning::report_read_idle(
                        conn,
                        &profile,
                        &policy,
                        force,
                        sources.as_mut(),
                    )? {
                        return Ok(idle);
                    }
                }
            }
            let plan = plan.map_err(|error| {
                if error.code == "native_fallback_required" {
                    AppError::new(
                        "not_implemented",
                        "Report-read refresh of these sources is not implemented in the Rust daemon yet",
                    )
                    .with_details(error.details.clone().unwrap_or(Value::Null))
                } else {
                    error
                }
            })?;
            let consent = if force {
                kassiber_wallets::freshness::native::Consent::explicit_trigger(&plan)
            } else {
                kassiber_wallets::freshness::native::Consent::report_read(&plan)
            };
            let gate = kassiber_net::Gate::new(live_offline_state, kassiber_net::Ledger::default());
            let backends = &self.backends;
            let conn = self
                .book
                .as_mut()
                .ok_or_else(|| AppError::new("internal_error", "book is closed"))?
                .connection_mut();
            plan.execute_report_read(
                conn,
                force,
                sources.as_mut(),
                &gate,
                &consent,
                &kassiber_wallets::scan::Cancellation::default(),
                Instant::now() + Duration::from_secs(900),
                start_time,
                crate::version::current(),
                backends,
                |conn, name| kassiber_wallets::sync::resolve_backend(conn, backends, name),
            )
        })();
        let payload = match outcome {
            Ok(payload) => payload,
            Err(error) if error.code == "not_implemented" || error.code == "internal_error" => {
                return Err(error)
            }
            Err(error) => failure(&error),
        };
        if !force {
            if let Some(entry) = self.report_read_attempts.get_mut(&profile) {
                entry.1 = Some(payload.clone());
            }
        }
        Ok(Some(payload))
    }

    fn auto_process_journals(&mut self) -> Result<Option<Value>, AppError> {
        let context = self.context()?;
        if context.profile_id.is_empty() {
            return Ok(None);
        }
        let conn = self.conn()?;
        // `projection_freshness`: retained journals from another calculation
        // semantics are stale too.
        let stale: bool = conn
            .query_row(
                &format!(
                    "SELECT (SELECT COUNT(*) FROM transactions WHERE profile_id=p.id AND excluded=0) AS active, \
                     COALESCE(p.last_processed_at,'')<>'' AND COALESCE(p.last_processed_tx_count,0)=(SELECT COUNT(*) FROM transactions WHERE profile_id=p.id AND excluded=0) \
                     AND COALESCE(p.last_processed_input_version,0)=COALESCE(p.journal_input_version,0) AND {} AS current FROM profiles p WHERE p.id=?",
                    kassiber_store::semantics::current_sql("p")
                ),
                [&context.profile_id],
                |row| Ok(row.get::<_, i64>(0)? > 0 && !row.get::<_, bool>(1)?),
            )
            .optional()
            .map_err(map_sqlite_error)
            .map_err(error)?
            .unwrap_or(false);
        if !stale {
            return Ok(None);
        }
        let reply = self
            .process_journals(None, None, false, &mut |_| {})
            .map_err(|failure| *failure.error)?;
        let payload = reply.payload().clone();
        reply.after_reply()?;
        Ok(Some(payload))
    }

    fn journal_events(&mut self, transaction: &str, limit: i64) -> Result<Value, AppError> {
        kassiber_journals::journal_events::for_transaction(self.conn()?, transaction, limit)
    }

    fn transaction_direction(&mut self, transaction: &str) -> Result<String, AppError> {
        let direction: Option<Option<String>> = self
            .conn()?
            .query_row(
                "SELECT direction FROM transactions WHERE id = ?",
                [transaction],
                |row| row.get(0),
            )
            .optional()
            .map_err(map_sqlite_error)
            .map_err(error)?;
        Ok(direction.flatten().unwrap_or_default())
    }

    fn transaction_graph(&mut self, args: Option<&Value>) -> Result<Value, AppError> {
        use kassiber_journals::transaction_graph::{
            lookup_mode, LookupMode, Public, WalletBackend,
        };
        // Only an explicit `allowPublicLookup`, or the desktop's automatic
        // `lookup: "wallet_backend"`, reaches a backend; the merged backend
        // view and the gate exist for those requests alone. Malformed flags
        // fall through to the local read, which reports them.
        let mode = lookup_mode(args).unwrap_or(LookupMode::Local);
        if mode == LookupMode::Local {
            return kassiber_journals::transaction_graph::snapshot(self.conn()?, args);
        }
        let mut backends = self.backends.clone();
        backends.merge(self.conn()?)?;
        let gate = lightning::network_gate();
        let resolve = |conn: &Connection, name: &str| {
            kassiber_wallets::sync::resolve_backend(conn, &backends, name)
        };
        // The automatic lookup is refused before any backend is chosen while
        // offline mode or `KASSIBER_NO_EGRESS` is on, or the user turned it off;
        // the gate still checks both again for every request.
        let wallet_backend = match context() {
            _ if mode != LookupMode::WalletBackend => WalletBackend::Disabled,
            Ok(ctx) if wallet_backend_offline(&ctx) => WalletBackend::Offline,
            Ok(ctx) if kassiber_setup::wallet_backend_lookup::enabled_for(&ctx) => {
                WalletBackend::Allowed(&resolve)
            }
            Ok(_) => WalletBackend::Disabled,
            Err(_) => WalletBackend::Offline,
        };
        let public = Public {
            network: kassiber_wallets::freshness::graph::public::Network {
                gate: &gate,
                version: crate::version::current(),
                scoped: mode == LookupMode::WalletBackend,
            },
            runtime: backends.graph_runtime(),
            wallet_backend,
        };
        kassiber_journals::transaction_graph::snapshot_with(self.conn()?, args, Some(&public))
    }

    fn verify_transaction(
        &mut self,
        workspace: Option<&Value>,
        profile: Option<&Value>,
        transaction: &str,
    ) -> Result<Value, AppError> {
        let (_, profile_id) = self.resolve_scope(workspace, profile)?;
        kassiber_journals::transaction_graph::verify(self.conn()?, &profile_id, transaction)
    }

    fn evidence_summary(&mut self, args: &Value) -> Result<Value, AppError> {
        use kassiber_journals::evidence_summary;
        let options = evidence_summary::options(args)?;
        let paths = context()?
            .resolve(&ResolveOptions {
                data_root: Some(PathBuf::from(&self.data_root)),
                ..Default::default()
            })
            .map_err(error)?;
        std::fs::create_dir_all(&paths.attachments_root)
            .map_err(|e| AppError::new("internal_error", e.to_string()))?;
        evidence_summary::summary(self.conn()?, &paths.attachments_root, &options)
    }

    fn tax_summary_for_ai(
        &mut self,
        args: &Value,
        sync: Option<&Value>,
    ) -> Result<Value, AppError> {
        kassiber_journals::tax_summary_for_ai(self.conn()?, args, sync)
    }

    fn report_blockers(&mut self, auto_sync: Option<&Value>) -> Result<Value, AppError> {
        use kassiber_workspace::readiness;
        let conn = self.conn()?;
        let (context, profile) = readiness::scope(conn, None)?;
        let health = readiness::health(conn, &context, profile.as_ref())?;
        let coverage = kassiber_journals::report_blockers::rates_coverage(
            conn,
            &dict([("limit", Value::Int(10.into()))]),
        )?;
        let snapshot = kassiber_journals::report_blockers::snapshot(conn, health, coverage)?;
        let mut snapshot = snapshot;
        if proof::available() {
            kassiber_envelope::set(&mut snapshot, "proof", Value::Bool(true));
        }
        Ok(kassiber_journals::report_blockers::apply_sync_failure(
            snapshot, auto_sync,
        ))
    }

    fn transaction_dashboard(
        &mut self,
        args: &Value,
        candidates: &[Value],
    ) -> Result<Value, AppError> {
        let context = self.context()?;
        let tzpath = kassiber_reports::zone::tzpath(std::env::var("PYTHONTZPATH").ok().as_deref());
        kassiber_transactions::desktop::dashboard(
            self.conn()?,
            &kassiber_transactions::Scope {
                workspace_id: &context.workspace_id,
                profile_id: &context.profile_id,
            },
            args,
            candidates,
            &kassiber_transactions::desktop::Zones {
                display: &|key| kassiber_reports::zone::lookup(key, &tzpath),
                book: &|zone| kassiber_reports::export_range::book_zone(zone, &tzpath),
            },
        )
    }

    fn transactions(
        &mut self,
        workspace: Option<&Value>,
        profile: Option<&Value>,
        options: &kassiber_transactions::listing::Options,
    ) -> Result<Value, AppError> {
        let (workspace_id, profile_id) = self.resolve_scope(workspace, profile)?;
        kassiber_transactions::listing::list(
            self.conn()?,
            &kassiber_transactions::Scope {
                workspace_id: &workspace_id,
                profile_id: &profile_id,
            },
            options,
        )
    }

    fn transfers(&mut self, operation: &str, args: &Value) -> Result<Value, AppError> {
        let (workspace_id, profile_id) = self.resolve_scope(
            kassiber_envelope::get(args, "workspace"),
            kassiber_envelope::get(args, "profile"),
        )?;
        // Test harnesses bind the transfer clock and ids as the Python
        // reference binds `transfer_matching.datetime` and `uuid4`.
        #[cfg(feature = "test-harness")]
        let sources = journals::Sources;
        #[cfg(not(feature = "test-harness"))]
        let sources = kassiber_transfers::SystemSources;
        let scope = kassiber_transfers::Scope {
            workspace_id: &workspace_id,
            profile_id: &profile_id,
        };
        let conn = self.conn()?;
        let result =
            kassiber_transfers::execute_with_sources(conn, &scope, operation, args, &sources)
                .map_err(|error| {
                    if CUSTODY_REVIEW_OPERATIONS.contains(&operation) {
                        kassiber_journals::review_workflow::coded_failure(error)
                    } else {
                        error
                    }
                })?;
        if operation == "transfers.components.plan" {
            // Name the planned components the compiler would refuse.
            return Ok(kassiber_journals::component_preview::with_compile_failures(
                conn, &scope, args, result, &sources,
            ));
        }
        Ok(result)
    }
    fn review(
        &mut self,
        operation: &str,
        args: &Value,
        authored_source: &str,
    ) -> Result<Value, AppError> {
        let (workspace_id, profile_id) = self.resolve_scope(
            kassiber_envelope::get(args, "workspace"),
            kassiber_envelope::get(args, "profile"),
        )?;
        #[cfg(feature = "test-harness")]
        let sources = journals::Sources;
        #[cfg(not(feature = "test-harness"))]
        let sources = kassiber_transfers::SystemSources;
        kassiber_journals::review_workflow::execute(
            self.conn()?,
            &kassiber_transfers::Scope {
                workspace_id: &workspace_id,
                profile_id: &profile_id,
            },
            operation,
            args,
            authored_source,
            &sources,
        )
        .map_err(review_failure)
    }
    fn review_plan_job(
        &mut self,
        args: &Value,
    ) -> Result<Box<dyn kassiber_runtime::store::ReviewPlanJob>, AppError> {
        use kassiber_transfers::Sources as _;
        let (workspace_id, profile_id) = self.resolve_scope(
            kassiber_envelope::get(args, "workspace"),
            kassiber_envelope::get(args, "profile"),
        )?;
        let conn = self.conn()?;
        // The clock is sampled once, here, as `review` samples it; its failure
        // is coded as every other preview failure is.
        let as_of = REVIEW_SOURCES
            .now_precise(conn)
            .map_err(kassiber_journals::review_workflow::coded_failure)?;
        let field = |key| {
            kassiber_envelope::get(args, key)
                .cloned()
                .unwrap_or(Value::Null)
        };
        let job = kassiber_journals::review_workflow::prepare_plan(
            conn,
            &kassiber_transfers::Scope {
                workspace_id: &workspace_id,
                profile_id: &profile_id,
            },
            &field("operations"),
            &field("expected_input_version"),
            &as_of,
        )
        .map_err(review_failure)?;
        Ok(Box::new(ReviewPlan(job)))
    }
    fn proof_export_job(
        &mut self,
        command: &str,
        args: &Value,
    ) -> Result<Option<Box<dyn kassiber_runtime::store::ProofExportJob>>, AppError> {
        use kassiber_reports::verify_qr;
        if verify_qr::verification(command, args)? != verify_qr::Verification::Prove {
            return Ok(None);
        }
        let identity = setting(self.conn()?, "database_instance_id")?.unwrap_or_default();
        Ok(Some(Box::new(proof::Export {
            data_root: self.data_root.clone(),
            passphrase: self
                .db_passphrase
                .as_ref()
                .map(|secret| Secret::new(secret.expose().to_owned())),
            identity,
            backends: self.backends.clone(),
            command: command.to_owned(),
            args: args.clone(),
        })))
    }
    fn metadata(
        &mut self,
        workspace: Option<&Value>,
        profile: Option<&Value>,
        command: &kassiber_transactions::metadata::Command,
    ) -> Result<Value, AppError> {
        let (workspace_id, profile_id) = self.resolve_scope(workspace, profile)?;
        if let kassiber_transactions::metadata::Command::Bip329(
            kassiber_transactions::metadata::Bip329::DesktopExport { wallets, mode },
        ) = command
        {
            let paths = context()?
                .resolve(&ResolveOptions {
                    data_root: Some(PathBuf::from(&self.data_root)),
                    ..Default::default()
                })
                .map_err(error)?;
            return kassiber_transactions::metadata::managed_bip329_export(
                self.conn()?,
                &kassiber_transactions::Scope {
                    workspace_id: &workspace_id,
                    profile_id: &profile_id,
                },
                &paths.exports_root,
                wallets,
                mode,
            );
        }
        kassiber_transactions::metadata::execute(
            self.conn()?,
            &kassiber_transactions::Scope {
                workspace_id: &workspace_id,
                profile_id: &profile_id,
            },
            command,
        )
    }
    fn chain_analysis_watch_worker(
        &mut self,
    ) -> Result<Option<Box<dyn kassiber_runtime::store::WatchWorker>>, AppError> {
        let conn = self.conn()?;
        if !kassiber_wallets::analysis_ops::watch_worker_ready(conn) {
            return Ok(None);
        }
        let identity = setting(conn, "database_instance_id")?.unwrap_or_default();
        let root = self.data_root.clone();
        let passphrase = self.db_passphrase.as_ref().map(|p| p.expose().to_owned());
        let open: kassiber_wallets::analysis_ops::jobs::OpenWorker = Box::new(move || {
            StoredBook::open(
                Path::new(&root),
                OpenOptions {
                    passphrase: passphrase.as_deref(),
                    expected_database_identity: Some(&identity),
                    expected_project: None,
                },
            )
            .map(|book| Box::new(book) as Box<dyn kassiber_wallets::analysis_ops::jobs::WorkerBook>)
            .map_err(error)
        });
        Ok(Some(Box::new(WatchWorker(
            kassiber_wallets::analysis_ops::LocalWorker::new(
                open,
                Box::new(AnalysisSources::default()),
                Box::new(AnalysisRuntime),
            ),
        ))))
    }
    fn live_updates(&mut self) -> Result<kassiber_wallets::live::Offer<'_>, AppError> {
        kassiber_wallets::live::offer(
            self.conn()?,
            &self.backends,
            kassiber_net::Gate::new(live_offline_state, kassiber_net::Ledger::process()),
        )
    }
    fn chain_analysis_datasets(
        &mut self,
        operation: &str,
        args: &Value,
        runtime: &std::sync::Arc<kassiber_wallets::analysis_index::runtime::Runtime>,
    ) -> Result<Value, AppError> {
        use kassiber_wallets::analysis_ops::{jobs, Scope};
        let (workspace_id, profile_id) = self.resolve_scope(None, None)?;
        let scope = Scope {
            workspace_id: &workspace_id,
            profile_id: &profile_id,
        };
        let conn = self.conn()?;
        if operation == "datasets.import" {
            return jobs::import_token(
                conn,
                &scope,
                runtime,
                args,
                &mut AnalysisSources::default(),
            );
        }
        // The worker opens its own connection, fenced to this book's identity.
        let identity = setting(conn, "database_instance_id")?.unwrap_or_default();
        let root = self.data_root.clone();
        let passphrase = self.db_passphrase.as_ref().map(|p| p.expose().to_owned());
        let open: jobs::OpenWorker = Box::new(move || {
            StoredBook::open(
                Path::new(&root),
                OpenOptions {
                    passphrase: passphrase.as_deref(),
                    expected_database_identity: Some(&identity),
                    expected_project: None,
                },
            )
            .map(|book| Box::new(book) as Box<dyn jobs::WorkerBook>)
            .map_err(error)
        });
        if operation == "follow.start" {
            return jobs::follow(
                conn,
                &scope,
                runtime,
                args,
                open,
                Box::new(AnalysisSources::default()),
                Box::new(AnalysisRuntime),
            );
        }
        jobs::start(
            conn,
            &scope,
            runtime,
            operation,
            args,
            open,
            Box::new(AnalysisSources::default()),
        )
    }
    fn chain_analysis_import(
        &mut self,
        workspace: Option<&Value>,
        profile: Option<&Value>,
        args: &Value,
        file: Box<dyn std::io::BufRead + Send>,
    ) -> Result<Value, AppError> {
        let (workspace_id, profile_id) = self.resolve_scope(workspace, profile)?;
        kassiber_wallets::analysis_ops::import_dataset(
            self.conn()?,
            &kassiber_wallets::analysis_ops::Scope {
                workspace_id: &workspace_id,
                profile_id: &profile_id,
            },
            args,
            file,
            &mut AnalysisSources::default(),
        )
    }
    fn chain_analysis_ops(
        &mut self,
        workspace: Option<&Value>,
        profile: Option<&Value>,
        operation: &str,
        args: &Value,
    ) -> Result<Value, AppError> {
        let (workspace_id, profile_id) = self.resolve_scope(workspace, profile)?;
        let conn = self.conn()?;
        let result = kassiber_wallets::analysis_ops::execute_with_sources(
            conn,
            &kassiber_wallets::analysis_ops::Scope {
                workspace_id: &workspace_id,
                profile_id: &profile_id,
            },
            operation,
            args,
            &mut AnalysisSources::default(),
            &mut AnalysisRuntime,
        )?;
        if kassiber_wallets::analysis_ops::is_write(operation) && !conn.is_autocommit() {
            conn.execute_batch("COMMIT")
                .map_err(kassiber_wallets::database_error)?;
        }
        Ok(result)
    }
    fn import_evidence(&mut self, kind: &str, args: &Value) -> Result<Value, AppError> {
        let (_, profile) = self.resolve_scope(None, None)?;
        let result = kassiber_wallets::file_import::evidence::execute(
            self.conn()?,
            &profile,
            kind,
            &kassiber_custody::codec::to_json(args),
        )?;
        kassiber_custody::codec::from_json(&result)
            .map_err(|_| AppError::new("validation", "Could not display this evidence."))
    }
    fn attachments(
        &mut self,
        workspace: Option<&Value>,
        profile: Option<&Value>,
        command: &kassiber_transactions::attachments::Command,
    ) -> Result<Value, AppError> {
        let paths = context()?
            .resolve(&ResolveOptions {
                data_root: Some(PathBuf::from(&self.data_root)),
                ..Default::default()
            })
            .map_err(error)?;
        let scope = if matches!(
            command,
            kassiber_transactions::attachments::Command::Gc { .. }
        ) {
            None
        } else {
            Some(self.resolve_scope(workspace, profile)?)
        };
        let scope = scope
            .as_ref()
            .map(|(workspace_id, profile_id)| kassiber_transactions::Scope {
                workspace_id,
                profile_id,
            });
        kassiber_transactions::attachments::execute(
            self.conn()?,
            scope.as_ref(),
            &paths.attachments_root,
            command,
        )
    }
    fn loan_correction(
        &mut self,
        expected: &BookContext,
        id: &str,
        edits: &Value,
        digest: Option<&str>,
    ) -> Result<Value, AppError> {
        use kassiber_journals::collateral::{apply_correction, review_correction};
        let conn = self.conn()?;
        let verify = || {
            self.check_loan_scope(expected)?;
            Ok(kassiber_transactions::Scope {
                workspace_id: &expected.workspace_id,
                profile_id: &expected.profile_id,
            })
        };
        let Some(digest) = digest else {
            return kassiber_setup::networks::read_snapshot(conn, || {
                review_correction(conn, &verify()?, id, edits)
            });
        };
        let lock = kassiber_store::WriteLock::begin(conn, "loan_correction")
            .map_err(map_sqlite_error)
            .map_err(error)?;
        let applied = apply_correction(&lock, &verify()?, id, edits, digest)?;
        lock.commit().map_err(map_sqlite_error).map_err(error)?;
        Ok(applied)
    }
    fn collateral(
        &mut self,
        id: &str,
        digest: Option<&str>,
        name: Option<&str>,
    ) -> Result<Value, AppError> {
        let (workspace_id, profile_id) = self.resolve_scope(None, None)?;
        kassiber_journals::collateral::execute_named(
            self.conn()?,
            &kassiber_transactions::Scope {
                workspace_id: &workspace_id,
                profile_id: &profile_id,
            },
            id,
            digest,
            name,
        )
    }
    fn loan_overview(&self, expected: &BookContext) -> Result<Value, AppError> {
        let conn = self.conn()?;
        kassiber_setup::networks::read_snapshot(conn, || {
            self.check_loan_scope(expected)?;
            kassiber_transactions::loans::overview(conn, &expected.profile_id)
        })
    }
    fn loans(
        &mut self,
        workspace: Option<&Value>,
        profile: Option<&Value>,
        command: &kassiber_transactions::loans::Command,
    ) -> Result<Value, AppError> {
        let (workspace_id, profile_id) = self.resolve_scope(workspace, profile)?;
        kassiber_transactions::loans::execute(
            self.conn()?,
            &kassiber_transactions::Scope {
                workspace_id: &workspace_id,
                profile_id: &profile_id,
            },
            command,
        )
    }
    fn wallets_snapshot(&self, default_backend: Option<&str>) -> Result<Value, AppError> {
        kassiber_wallets::snapshot(self.conn()?, default_backend, &self.backend_kinds)
    }
    fn wallet_utxos(
        &self,
        args: Option<&Value>,
        default_backend: Option<&str>,
    ) -> Result<Value, AppError> {
        kassiber_wallets::utxos::snapshot(self.conn()?, args, default_backend, &|name| {
            self.backends.configured(name).cloned()
        })
    }
    /// Every report and export of the CLI, the daemon and its AI tools. A
    /// finished export gets its check code here, whichever writer made it.
    fn reports(&mut self, command: &str, args: &Value) -> Result<Value, AppError> {
        use kassiber_reports::verify_qr;
        let verification = verify_qr::verification(command, args)?;
        let mut request = args.clone();
        if let Value::Dict(fields) = &mut request {
            fields.retain(|(key, _)| {
                *key != verify_qr::OPT_OUT.into() && *key != verify_qr::OPT_IN.into()
            });
        }
        let mut result = self.report(command, &request, verification)?;
        verify_qr::attach(self.conn()?, command, args, &mut result);
        Ok(result)
    }
    fn derive_wallet(&mut self, request: kassiber_wallets::Derive) -> Result<Value, AppError> {
        kassiber_wallets::derive_wallet(self.conn()?, request)
    }
    fn document_target(
        &self,
        profile_id: &str,
        wallet: Option<&str>,
    ) -> Result<DocumentTarget, AppError> {
        #[cfg(feature = "test-harness")]
        if let Ok(time) = std::env::var("KASSIBER_RUST_TEST_DOCUMENT_TIME") {
            self.conn()?
                .create_scalar_function(
                    "strftime",
                    -1,
                    kassiber_store::rusqlite::functions::FunctionFlags::SQLITE_UTF8,
                    move |_| Ok(time.clone()),
                )
                .map_err(map_sqlite_error)
                .map_err(error)?;
        }
        #[cfg(feature = "test-harness")]
        if let Ok(ids) = std::env::var("KASSIBER_RUST_TEST_DOCUMENT_ATTACHMENT_IDS") {
            let ids = Mutex::new(
                ids.split(',')
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
                    .into_iter(),
            );
            self.conn()?
                .create_scalar_function(
                    "randomblob",
                    1,
                    kassiber_store::rusqlite::functions::FunctionFlags::SQLITE_UTF8,
                    move |_| {
                        let id = ids
                            .lock()
                            .unwrap()
                            .next()
                            .expect("document attachment entropy")
                            .replace('-', "");
                        Ok((0..32)
                            .step_by(2)
                            .map(|i| u8::from_str_radix(&id[i..i + 2], 16).unwrap())
                            .collect::<Vec<_>>())
                    },
                )
                .map_err(map_sqlite_error)
                .map_err(error)?;
        }
        let fiat_currency = self
            .conn()?
            .query_row(
                "SELECT fiat_currency FROM profiles WHERE id=?",
                [profile_id],
                |r| r.get(0),
            )
            .map_err(map_sqlite_error)
            .map_err(error)?;
        let wallet_id = wallet
            .map(|wallet| kassiber_wallets::resolve(self.conn()?, profile_id, wallet).map(|w| w.id))
            .transpose()?;
        Ok(DocumentTarget {
            fiat_currency,
            wallet_id,
        })
    }
    fn ai_providers(
        &mut self,
        surface: kassiber_runtime::store::AiSurface,
        operation: &str,
        args: Option<&Value>,
        host: &mut dyn kassiber_ai::service::Host,
    ) -> Result<Value, AppError> {
        let conn = self.conn()?;
        match surface {
            kassiber_runtime::store::AiSurface::Daemon => {
                kassiber_ai::service::daemon(conn, host, operation, args)
            }
            kassiber_runtime::store::AiSurface::Cli => {
                kassiber_ai::service::cli(conn, host, operation, args.unwrap_or(&Value::Null))
            }
        }
    }
    fn ai_chat(&mut self, op: kassiber_ai::chat::store::Op<'_>) -> Result<Value, AppError> {
        let conn = self.conn()?;
        let in_profile = |conn: &Connection, profile: &str, reference: &str| {
            kassiber_transactions::desktop::transaction_in_profile(conn, profile, reference)
        };
        let bind = |conn: &Connection, scope: &Value, workspace: &str, profile: &str| {
            kassiber_transactions::desktop::bind_screen_metrics_scope(
                conn, scope, workspace, profile,
            )
        };
        // A gap is the book's when its own gap search finds it; a book the
        // search refuses (mixed networks) has none to name.
        let gap_in_profile = |conn: &Connection, workspace: &str, profile: &str, gap: &str| {
            let found = kassiber_transfers::execute(
                conn,
                &kassiber_transfers::Scope {
                    workspace_id: workspace,
                    profile_id: profile,
                },
                "transfers.gaps.review",
                &kassiber_envelope::dict([("gap_id", Value::Str(gap.into()))]),
            );
            Ok(matches!(
                found.as_ref().ok().and_then(|v| kassiber_envelope::get(v, "gaps")),
                Some(Value::List(gaps)) if !gaps.is_empty()
            ))
        };
        let binding = kassiber_ai::chat::store::ScreenBinding {
            transaction_in_profile: &in_profile,
            custody_gap_in_profile: &gap_in_profile,
            bind_metrics_scope: &bind,
        };
        let mut resolve = || self.resolve_scope(None, None);
        kassiber_ai::chat::store::run(conn, op, &mut resolve, &binding)
    }
    fn unlock_passphrase(&self) -> Option<Secret> {
        self.db_passphrase
            .as_ref()
            .filter(|passphrase| !passphrase.is_empty())
            .map(|passphrase| Secret::new(passphrase.expose().to_owned()))
    }
    fn pin_read_only_scope(&mut self, scope: Option<(&str, &str)>) -> Result<(), AppError> {
        kassiber_store::pinned::pin_read_only_scope(self.conn()?, scope)
            .map_err(map_sqlite_error)
            .map_err(error)
    }
    fn pin_write_scope(&mut self, scope: Option<(&str, &str)>) -> Result<(), AppError> {
        kassiber_store::pinned::pin_write_scope(self.conn()?, scope)
            .map_err(map_sqlite_error)
            .map_err(error)
    }
    fn preview_document(
        &mut self,
        request: kassiber_wallets::file_import::document::DocumentPreview,
    ) -> Result<Value, AppError> {
        use kassiber_wallets::file_import::document::{DocumentConsent, Providers};
        let conn = self.conn()?;
        let consent = DocumentConsent::explicit(conn, &request)?;
        Providers::system().preview(conn, &request, Some(consent))
    }
    fn import_document(&mut self, request: ReviewedDocument<'_>) -> Result<Value, AppError> {
        use kassiber_wallets::file_import::document::{import_draft, ImportDraft};
        #[cfg(feature = "test-harness")]
        let identity = std::env::var("KASSIBER_RUST_TEST_IMPORT_IDS")
            .ok()
            .and_then(|ids| {
                Some(kassiber_wallets::file_import::Identity {
                    ids: ids.split(',').map(str::to_owned).collect(),
                    timestamp: std::env::var("KASSIBER_RUST_TEST_IMPORT_TIME").ok()?,
                })
            });
        #[cfg(not(feature = "test-harness"))]
        let identity = None;
        import_draft(
            self.conn()?,
            ImportDraft {
                source_file: request.source_file,
                data_root: Path::new(&self.data_root),
                profile_id: request.profile_id,
                wallet: request.wallet,
                rows: request.rows,
                include_quarantined: request.include_quarantined,
                selected_row_ids: Some(request.selected_row_ids),
                expected_source_sha256: Some(request.source_sha256),
                confidence_threshold: request.confidence_threshold,
                attach_evidence: true,
                check_evidence_budget: false,
                amount_includes_fee: request.amount_includes_fee,
            },
            identity.as_ref(),
        )
    }
    fn import_wallet_file(
        &mut self,
        request: kassiber_wallets::file_import::Request,
    ) -> Result<Value, AppError> {
        #[cfg(feature = "test-harness")]
        let identity = std::env::var("KASSIBER_RUST_TEST_IMPORT_IDS")
            .ok()
            .and_then(|ids| {
                Some(kassiber_wallets::file_import::Identity {
                    ids: ids.split(',').map(str::to_owned).collect(),
                    timestamp: std::env::var("KASSIBER_RUST_TEST_IMPORT_TIME").ok()?,
                })
            });
        #[cfg(not(feature = "test-harness"))]
        let identity = None;
        self.file_with_history(&request.profile_id.clone(), |conn, _| {
            kassiber_wallets::file_import::execute(conn, request, identity.as_ref())
        })
    }
    fn import_exchange_api(
        &mut self,
        profile: &str,
        wallet: &str,
        backend: &str,
        kind: &str,
        changed_rows: Option<kassiber_wallets::file_import::ChangedRows>,
    ) -> Result<Value, AppError> {
        self.exchange_import(profile, wallet, backend, kind, changed_rows)
    }
    fn import_ledger_file(
        &mut self,
        request: kassiber_wallets::file_import::Request,
        column_map: Option<kassiber_wallets::file_import::ledger::ColumnMap>,
    ) -> Result<Value, AppError> {
        #[cfg(feature = "test-harness")]
        let identity = std::env::var("KASSIBER_RUST_TEST_IMPORT_IDS")
            .ok()
            .and_then(|ids| {
                Some(kassiber_wallets::file_import::Identity {
                    ids: ids.split(',').map(str::to_owned).collect(),
                    timestamp: std::env::var("KASSIBER_RUST_TEST_IMPORT_TIME").ok()?,
                })
            });
        #[cfg(not(feature = "test-harness"))]
        let identity = None;
        self.file_with_history(&request.profile_id.clone(), |conn, _| {
            kassiber_wallets::file_import::execute_with_ledger_map(
                conn,
                request,
                column_map.as_ref(),
                identity.as_ref(),
            )
        })
    }
    fn import_table(
        &mut self,
        profile_id: &str,
        wallet: &str,
        file: std::path::PathBuf,
        plan: kassiber_wallets::file_import::table_match::Plan,
        keep: bool,
    ) -> Result<Value, AppError> {
        self.file_with_history(profile_id, |conn, copy| {
            kassiber_wallets::inbox::batch::import_table(
                conn, copy, profile_id, file, wallet, plan, keep,
            )
        })
    }
    fn table_memory(
        &self,
        profile_id: &str,
    ) -> Result<kassiber_wallets::file_import::table_match::Memory, AppError> {
        kassiber_wallets::file_import::table_match::Memory::of(self.conn()?, profile_id)
    }
    fn import_samourai(
        &mut self,
        request: kassiber_wallets::file_import::samourai::Request,
    ) -> Result<Value, AppError> {
        #[cfg(feature = "test-harness")]
        let identity = std::env::var("KASSIBER_RUST_TEST_IMPORT_IDS")
            .ok()
            .and_then(|ids| {
                Some(kassiber_wallets::file_import::Identity {
                    ids: ids.split(',').map(str::to_owned).collect(),
                    timestamp: std::env::var("KASSIBER_RUST_TEST_IMPORT_TIME").ok()?,
                })
            });
        #[cfg(not(feature = "test-harness"))]
        let identity = None;
        let (_, profile) =
            self.resolve_scope(request.workspace.as_ref(), request.profile.as_ref())?;
        self.file_with_history(&profile, |conn, _| {
            kassiber_wallets::file_import::samourai::execute(conn, request, identity.as_ref())
        })
    }
    fn attachment_import(
        &mut self,
        request: kassiber_wallets::file_import::attachment::AttachmentImport<'_>,
    ) -> Result<Value, AppError> {
        let import = import_identity();
        let wallet = wallet_identity();
        let apply = request.expected.is_some();
        let profile = request.profile_id;
        let run = |conn: &Connection| {
            kassiber_wallets::file_import::attachment::plan_or_apply(
                conn,
                request,
                &kassiber_wallets::file_import::attachment::Identities {
                    import: import.as_ref(),
                    wallet: wallet.as_ref(),
                },
            )
        };
        if apply {
            self.file_with_history(profile, |conn, _| run(conn))
        } else {
            run(self.conn()?)
        }
    }
    fn workbook_match(
        &mut self,
        request: kassiber_wallets::file_import::workbook::matching::Request<'_>,
    ) -> Result<Value, AppError> {
        kassiber_wallets::file_import::workbook::matching::match_file(self.conn()?, &request)
    }
    fn workbook_action(
        &mut self,
        action: kassiber_ai::workbook::Action,
        path: &str,
        args: &Value,
        access: kassiber_wallets::file_import::workbook::Access,
    ) -> Result<Value, AppError> {
        use kassiber_ai::workbook::Action;
        use kassiber_wallets::file_import::workbook::{key_wallets, reference, Book};
        let (workspace_id, profile_id) = self.resolve_scope(None, None)?;
        let book = Book {
            conn: self.conn()?,
            workspace_id: &workspace_id,
            profile_id: &profile_id,
        };
        let args = kassiber_custody::codec::to_json(args);
        let result = match action {
            Action::WalletsPlan => key_wallets::plan(&book, path, &args, access),
            Action::WalletsApply => key_wallets::apply(&book, path, &args, access),
            Action::ReferencePlan => reference::run(&book, path, &args, access, None),
            Action::ReferenceApply => {
                let paths = context()?
                    .resolve(&ResolveOptions {
                        data_root: Some(PathBuf::from(&self.data_root)),
                        ..Default::default()
                    })
                    .map_err(error)?;
                reference::run(&book, path, &args, access, Some(&paths.attachments_root))
            }
        }?;
        kassiber_custody::codec::from_json(&result)
            .map_err(|_| AppError::new("internal_error", "Invalid workbook result"))
    }
    fn document_reader(&mut self, name: &Value) -> Result<Value, AppError> {
        kassiber_wallets::file_import::document::local_reader(self.conn()?, name)
    }
    fn document_chat_import(
        &mut self,
        request: kassiber_wallets::file_import::document_chat::DocumentChatImport<'_>,
    ) -> Result<Value, AppError> {
        let import = import_identity();
        let wallet = wallet_identity();
        kassiber_wallets::file_import::document_chat::plan_or_apply(
            self.conn()?,
            request,
            &kassiber_wallets::file_import::attachment::Identities {
                import: import.as_ref(),
                wallet: wallet.as_ref(),
            },
        )
    }
    fn identify_onchain(
        &mut self,
        args: &Value,
    ) -> Result<kassiber_wallets::identify::onchain::Start, AppError> {
        self.prepare_identify_onchain(args)
    }
    fn reveal_descriptor(
        &self,
        workspace: Option<&Value>,
        profile: Option<&Value>,
        wallet: &str,
    ) -> Result<Value, AppError> {
        let (_, profile_id) = self.resolve_scope(workspace, profile)?;
        kassiber_wallets::descriptor_material(self.conn()?, &profile_id, wallet)
    }
    fn replay_bundle_export(&mut self, args: &Value, version: &str) -> Result<Value, AppError> {
        #[cfg(feature = "test-harness")]
        let sources = journals::Sources;
        #[cfg(not(feature = "test-harness"))]
        let sources = kassiber_transfers::SystemSources;
        replay::export(self.conn()?, &self.data_root, args, version, &sources)
    }
    fn purge_legacy_ledger(&mut self, confirm: bool) -> Result<Value, AppError> {
        let conn = self.conn()?;
        let plan = if confirm {
            kassiber_store::retired::purge_legacy_ledger(conn)
        } else {
            kassiber_store::retired::legacy_ledger_purge_plan(conn)
        }
        .map_err(error)?;
        let mut payload = vec![
            (
                "tables",
                Value::List(
                    plan.tables
                        .into_iter()
                        .map(|(table, rows)| {
                            kassiber_envelope::dict([
                                ("table", kassiber_envelope::s(table)),
                                ("rows", Value::Int(rows.into())),
                            ])
                        })
                        .collect(),
                ),
            ),
            ("table_count", Value::Int(plan.table_count.into())),
            ("trigger_count", Value::Int(plan.trigger_count.into())),
            ("row_count", Value::Int(plan.row_count.into())),
            ("applied", Value::Bool(confirm)),
        ];
        if !confirm {
            payload.push((
                "hint",
                kassiber_envelope::s("Back up the project first (`kassiber backup export`), then re-run with --confirm. The archived ledger data cannot be recovered afterwards."),
            ));
        }
        Ok(kassiber_envelope::dict(payload))
    }
    fn reveal_wallet_secrets(
        &self,
        workspace: Option<&Value>,
        profile: Option<&Value>,
        wallet: &str,
    ) -> Result<Value, AppError> {
        let (_, profile_id) = self.resolve_scope(workspace, profile)?;
        kassiber_wallets::wallet_secrets(self.conn()?, &profile_id, wallet)
    }
    fn identify_wallets_cli(
        &mut self,
        workspace: Option<&Value>,
        profile: Option<&Value>,
        args: kassiber_wallets::identify::CliArgs,
    ) -> Result<Value, AppError> {
        self.identify_cli(workspace, profile, args)
    }
    fn import_journal_step(&mut self, payload: Value, profile_id: &str) -> Result<Value, AppError> {
        self.finish_import(payload, profile_id)
    }
    fn inbox_batch(&mut self, args: &Value, apply: bool) -> Result<Value, AppError> {
        let (_, profile) = self.resolve_scope(None, None)?;
        if !apply {
            let conn = self.conn()?;
            return kassiber_wallets::inbox::batch::execute(
                conn,
                private_copy(conn)?,
                &profile,
                args,
                false,
            );
        }
        let trace = Trace::start(self.conn_mut()?)?;
        let mut id = None;
        let applied = (|| {
            let conn = self.conn()?;
            let copy = private_copy(conn)?;
            kassiber_wallets::inbox::batch::keeping_with(
                conn,
                copy,
                &profile,
                args,
                true,
                |lock, before| {
                    id = record_import(lock, &profile, &trace, before)?;
                    Ok(())
                },
            )
        })();
        Trace::stop(self.conn_mut()?)?;
        let mut result = self.finish_import(applied?.0, &profile)?;
        if let Some(id) = &id {
            self.inbox_undos.remember(id);
        }
        set(&mut result, "undo", id.map_or(Value::Null, s));
        Ok(result)
    }
    fn inbox_undo(&mut self, id: &str) -> Result<Value, AppError> {
        let (_, profile) = self.resolve_scope(None, None)?;
        let mut undos = std::mem::take(&mut self.inbox_undos);
        let result = (self.conn()).and_then(|conn| undos.undo(conn, &profile, id));
        self.inbox_undos = undos;
        self.finish_import(result?, &profile)
    }
    fn desktop_import(
        &mut self,
        import: kassiber_wallets::file_import::DesktopImport,
    ) -> Result<Value, AppError> {
        use kassiber_wallets::file_import::{execute_desktop_file, DesktopImport};
        let profile_id = self.context()?.profile_id;
        let payload = match import {
            DesktopImport::File {
                request,
                column_map,
            } => self.file_with_history(&profile_id, |conn, _| {
                execute_desktop_file(
                    conn,
                    request,
                    column_map.as_ref(),
                    None,
                    import_identity().as_ref(),
                )
            })?,
            DesktopImport::WasabiPayload { request, payload } => {
                self.file_with_history(&profile_id, |conn, _| {
                    execute_desktop_file(
                        conn,
                        request,
                        None,
                        Some(payload),
                        import_identity().as_ref(),
                    )
                })?
            }
            DesktopImport::WasabiRead { request, read } => {
                let held = self
                    .wasabi_read
                    .as_ref()
                    .filter(|held| held.id == read && held.profile_id == profile_id)
                    .ok_or_else(|| {
                        AppError::new(
                            "wasabi_read_expired",
                            "The history read from Wasabi is no longer available",
                        )
                        .with_hint("Choose the wallet again to read its history.")
                    })?;
                let bundle = held.bundle.clone();
                let imported = self.file_with_history(&profile_id, |conn, _| {
                    execute_desktop_file(
                        conn,
                        request,
                        None,
                        Some(bundle),
                        import_identity().as_ref(),
                    )
                })?;
                self.wasabi_read = None;
                imported
            }
            DesktopImport::Samourai(request) => self.import_samourai(request)?,
        };
        self.finish_import(payload, &profile_id)
    }
    fn wallets(&mut self, operation: kassiber_wallets::Operation) -> Result<Value, AppError> {
        self.execute_wallet(operation)
    }
    fn freshness_plan(
        &self,
        request: &kassiber_wallets::freshness::planning::Request,
    ) -> Result<kassiber_wallets::freshness::planning::Plan, AppError> {
        kassiber_wallets::freshness::planning::Plan::new(
            self.conn()?,
            request,
            crate::version::current(),
            |conn, name| kassiber_wallets::sync::resolve_backend(conn, &self.backends, name),
        )
    }
    fn wallet_sync_supported(
        &self,
        profile_id: &str,
        wallet: Option<&str>,
        all: bool,
        force_full: bool,
    ) -> Result<bool, AppError> {
        use kassiber_wallets::sync::{resolve_backend, Request, Sync};
        match Sync::new(
            self.conn()?,
            &Request {
                profile_id,
                wallet,
                all,
                force_full,
                version: crate::version::current(),
            },
            |conn, name| resolve_backend(conn, &self.backends, name),
        ) {
            Ok(_) => Ok(true),
            Err(error) if error.code == "native_fallback_required" => Ok(false),
            Err(error) => Err(error),
        }
    }
    fn freshness_execute(
        &mut self,
        plan: kassiber_wallets::freshness::planning::Plan,
        options: &kassiber_wallets::freshness::execution::Options,
        consent: Option<&kassiber_wallets::freshness::native::Consent>,
        cancel: &kassiber_wallets::scan::Cancellation,
        progress: &mut dyn FnMut(&Value) -> Result<(), AppError>,
    ) -> Result<Value, AppError> {
        use std::time::{Duration, Instant};
        // A direct sync of Core Lightning wallets runs lightning-cli too.
        let gate = lightning::network_gate();
        let backends = &self.backends;
        let conn = self
            .book
            .as_mut()
            .ok_or_else(|| AppError::new("internal_error", "book is closed"))?
            .connection_mut();
        let (mut sources, start_time) = sync_sources();
        let mut journal_handler = journals::Refresh {
            cancel,
            consent,
            context: kassiber_setup::context::snapshot(conn)?,
            deadline: Instant::now() + Duration::from_secs(900),
        };
        plan.execute_native(
            conn,
            options,
            sources.as_mut(),
            progress,
            &gate,
            consent,
            cancel,
            Instant::now() + Duration::from_secs(900),
            start_time,
            crate::version::current(),
            backends,
            |conn, name| kassiber_wallets::sync::resolve_backend(conn, backends, name),
            Some(&mut journal_handler),
        )
    }
    fn freshness_control(&mut self, action: &str, args: &Value) -> Result<Value, AppError> {
        let (mut sources, _) = sync_sources();
        kassiber_wallets::freshness::control(self.conn()?, sources.as_mut(), action, args)
    }
    fn graph_followup(
        &mut self,
        grant: kassiber_wallets::freshness::graph::Grant,
        stop: &kassiber_wallets::scan::Cancellation,
    ) -> Result<Option<Value>, AppError> {
        use kassiber_net::{Gate, Ledger};
        let gate = Gate::new(live_offline_state, Ledger::process());
        let backends = &self.backends;
        let conn = self
            .book
            .as_mut()
            .ok_or_else(|| AppError::new("internal_error", "book is closed"))?
            .connection_mut();
        let mut sources = graph_sources();
        kassiber_wallets::freshness::graph::followup(
            conn,
            grant,
            &gate,
            stop,
            sources.as_mut(),
            crate::version::current(),
            |conn, name| kassiber_wallets::sync::resolve_backend(conn, backends, name),
        )
    }
    fn wallet_sync(
        &mut self,
        profile_id: &str,
        wallet: Option<&str>,
        all: bool,
        force_full: bool,
    ) -> Result<Value, AppError> {
        use kassiber_wallets::{
            scan::Cancellation,
            sync::{resolve_backend, Request, Sync, SyncConsent},
        };
        use std::time::{Duration, Instant};
        // Core Lightning wallets run lightning-cli through the same gate.
        let gate = lightning::network_gate();
        let book_id = setting(self.conn()?, "database_instance_id")?.unwrap_or_default();
        let backends = &self.backends;
        let conn = self
            .book
            .as_mut()
            .ok_or_else(|| AppError::new("internal_error", "book is closed"))?
            .connection_mut();
        let action = Sync::new(
            conn,
            &Request {
                profile_id,
                wallet,
                all,
                force_full,
                version: crate::version::current(),
            },
            |conn, name| resolve_backend(conn, backends, name),
        )?;
        let consent = SyncConsent::explicit_trigger(&action);
        let (mut sources, start_time) = sync_sources();
        let result = action.run(
            conn,
            &gate,
            Some(&consent),
            &Cancellation::default(),
            Instant::now() + Duration::from_secs(900),
            start_time,
            sources.as_mut(),
            |conn, name| resolve_backend(conn, backends, name),
            Some(&kassiber_wallets::sync::btcpay::Context {
                backends,
                gate: &gate,
                version: crate::version::current(),
                book_id: &book_id,
                progress: None,
            }),
        )?;
        Ok(Value::List(result))
    }
    fn import_runs(&mut self, operation: kassiber_imports::Operation) -> Result<Value, AppError> {
        let refresh = match &operation {
            kassiber_imports::Operation::Rollback {
                profile_id, batch, ..
            } if batch.starts_with("whole:") => Some(profile_id.clone()),
            _ => None,
        };
        let result = kassiber_imports::execute(self.conn()?, operation)?;
        if let Some(profile) = refresh {
            self.finish_import(result, &profile)
        } else {
            Ok(result)
        }
    }
    fn is_initialized(&self) -> Result<bool, AppError> {
        if setting(self.conn()?, "app_version")?.is_some_and(|v| !v.is_empty()) {
            return Ok(true);
        }
        self.conn()?
            .query_row("SELECT EXISTS(SELECT 1 FROM workspaces)", [], |r| r.get(0))
            .map_err(map_sqlite_error)
            .map_err(error)
    }
    fn context(&self) -> Result<BookContext, AppError> {
        let conn = self.conn()?;
        let workspace = conn.query_row("SELECT id,label FROM workspaces WHERE id=(SELECT value FROM settings WHERE key='context_workspace')", [], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?))).optional().map_err(map_sqlite_error).map_err(error)?;
        let profile = conn.query_row("SELECT id,label,workspace_id FROM profiles WHERE id=(SELECT value FROM settings WHERE key='context_profile')", [], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?,r.get::<_,String>(2)?))).optional().map_err(map_sqlite_error).map_err(error)?;
        let mut result = BookContext::default();
        if let Some((id, label)) = workspace {
            result.workspace_id = id;
            result.workspace_label = label;
        }
        if let Some((id, label, wid)) = profile {
            if result.workspace_id.is_empty() || result.workspace_id == wid {
                result.profile_id = id;
                result.profile_label = label;
            }
        }
        Ok(result)
    }
    fn revision(&self) -> Result<Option<String>, AppError> {
        let conn = self.conn()?;
        // `data_version` moves when another connection commits; this
        // connection's own writes only show in `total_changes`.
        let data_version: i64 = conn
            .query_row("PRAGMA data_version", [], |row| row.get(0))
            .map_err(map_sqlite_error)
            .map_err(error)?;
        Ok(Some(format!(
            "{:016x}.{}:{data_version}:{}",
            process_nonce(),
            self.opened,
            conn.total_changes()
        )))
    }
    fn status_facts(&self) -> Result<StatusFacts, AppError> {
        // `resolve_runtime_paths` never requires the layout: a project the
        // desktop just created has no settings file yet.
        let p = context()?
            .resolve_for_bootstrap(&ResolveOptions {
                data_root: Some(PathBuf::from(&self.data_root)),
                ..Default::default()
            })
            .map_err(error)?;
        let counts: Vec<i64> = [
            "workspaces",
            "profiles",
            "accounts",
            "wallets",
            "transactions",
            "journal_entries",
            "journal_quarantines",
        ]
        .iter()
        .map(|table| {
            self.conn()?
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
                .map_err(map_sqlite_error)
                .map_err(error)
        })
        .collect::<Result<_, _>>()?;
        Ok(StatusFacts {
            paths: paths(&p),
            database_encrypted: self.book.as_ref().is_some_and(StoredBook::encrypted),
            project_id: p.project_id.clone(),
            project_name: p.project_name.clone(),
            project_root: p.project_root.as_deref().map(path),
            context: self.context()?,
            counts: StatusCounts {
                workspaces: counts[0],
                profiles: counts[1],
                accounts: counts[2],
                wallets: counts[3],
                transactions: counts[4],
                journal_entries: counts[5],
                quarantines: counts[6],
            },
        })
    }
    fn resolve_scope(
        &self,
        workspace: Option<&Value>,
        profile: Option<&Value>,
    ) -> Result<(String, String), AppError> {
        use kassiber_setup::references::{resolve, Entity};
        let w = resolve(self.conn()?, Entity::Workspace, workspace, None)?;
        let wid =
            kassiber_envelope::py_str(kassiber_envelope::get(&w, "id").expect("workspace id"));
        let p = resolve(self.conn()?, Entity::Profile, profile, Some(&wid))?;
        Ok((
            wid,
            kassiber_envelope::py_str(kassiber_envelope::get(&p, "id").expect("profile id")),
        ))
    }
    fn custody_ai_write(
        &mut self,
        audit: &Value,
        write: &mut dyn FnMut(&mut dyn Book) -> Result<Value, AppError>,
    ) -> Result<Value, AppError> {
        #[cfg(feature = "test-harness")]
        let sources = journals::Sources;
        #[cfg(not(feature = "test-harness"))]
        let sources = kassiber_transfers::SystemSources;
        let sql = |conn: &Connection, statement: &str| {
            conn.execute_batch(statement)
                .map_err(map_sqlite_error)
                .map_err(error)
        };
        kassiber_store::begin_write_savepoint(self.conn()?, "custody_ai_assisted_write")
            .map_err(map_sqlite_error)
            .map_err(error)?;
        let written = write(self).and_then(|payload| {
            kassiber_transfers::custody_ai_audit::append(
                self.conn()?,
                audit,
                Some(&payload),
                &sources,
            )?;
            Ok(payload)
        });
        let conn = self.conn()?;
        match written {
            Ok(payload) => {
                sql(conn, "RELEASE SAVEPOINT custody_ai_assisted_write")?;
                Ok(payload)
            }
            Err(failure) => {
                sql(
                    conn,
                    "ROLLBACK TO SAVEPOINT custody_ai_assisted_write; RELEASE SAVEPOINT custody_ai_assisted_write",
                )?;
                let code = if failure.code.is_empty() || failure.code == "internal_error" {
                    "tool_error"
                } else {
                    failure.code.as_str()
                };
                let mut failed = audit.clone();
                kassiber_envelope::set(
                    &mut failed,
                    "execution_status",
                    kassiber_envelope::s("failed"),
                );
                kassiber_envelope::set(&mut failed, "execution_code", kassiber_envelope::s(code));
                kassiber_transfers::custody_ai_audit::append(conn, &failed, None, &sources)?;
                Err(failure)
            }
        }
    }
    fn chain_analysis_dataset_preview(
        &mut self,
        args: &Value,
        runtime: &std::sync::Arc<kassiber_wallets::analysis_index::runtime::Runtime>,
    ) -> Result<Value, AppError> {
        let (_, profile_id) = self.resolve_scope(None, None)?;
        kassiber_wallets::analysis_ops::jobs::remembered_preview(
            self.conn()?,
            &profile_id,
            runtime,
            args,
        )
    }
    fn append_custody_ai_audit(&mut self, audit: &Value) -> Result<Value, AppError> {
        #[cfg(feature = "test-harness")]
        let sources = journals::Sources;
        #[cfg(not(feature = "test-harness"))]
        let sources = kassiber_transfers::SystemSources;
        // Autocommit: the row is committed as it is written.
        kassiber_transfers::custody_ai_audit::append(self.conn()?, audit, None, &sources)
    }
    fn rollback(&mut self) -> Result<(), AppError> {
        if !self.conn()?.is_autocommit() {
            self.conn()?
                .execute_batch("ROLLBACK")
                .map_err(map_sqlite_error)
                .map_err(error)?;
        }
        Ok(())
    }
    fn close(&mut self) -> Result<(), AppError> {
        self.sale_plan = None;
        self.inbox_undos = Undos::default();
        if let Some(book) = self.book.take() {
            if let Err(failure) = book.close() {
                self.book = Some(*failure.resource);
                return Err(error(failure.error));
            }
        }
        self.db_passphrase = None;
        // Addresses derived from the closed book's wallets stay out of a
        // locked or switched daemon's memory.
        kassiber_journals::loader::forget_derivations();
        Ok(())
    }
}

/// The review workflow's clock and ids: the transfer harness's under test.
#[cfg(feature = "test-harness")]
const REVIEW_SOURCES: journals::Sources = journals::Sources;
#[cfg(not(feature = "test-harness"))]
const REVIEW_SOURCES: kassiber_transfers::SystemSources = kassiber_transfers::SystemSources;

fn review_error(error: kassiber_journals::review_workflow::Error) -> AppError {
    match error {
        kassiber_journals::review_workflow::Error::Service(error) => error,
        kassiber_journals::review_workflow::Error::Build(refusal) => {
            kassiber_journals::service::application_error(refusal)
        }
    }
}

/// A review failure as every review entry point returns it: the domain's
/// error, coded when the domain left it uncoded.
fn review_failure(error: kassiber_journals::review_workflow::Error) -> AppError {
    kassiber_journals::review_workflow::coded_failure(review_error(error))
}

/// The custody plan and apply operations whose uncoded failures are coded
/// as review failures (`review_workflow::coded_failure`).
const CUSTODY_REVIEW_OPERATIONS: [&str; 4] = [
    "transfers.components.plan",
    "transfers.components.apply",
    "transfers.gaps.plan",
    "transfers.gaps.apply",
];

/// A desktop review preview: the plan runs on the daemon's worker.
struct ReviewPlan(kassiber_journals::review_workflow::PlanJob);

impl kassiber_runtime::store::ReviewPlanJob for ReviewPlan {
    fn run(self: Box<Self>, cancelled: &(dyn Fn() -> bool + Sync)) -> Result<Value, AppError> {
        self.0
            .run(&REVIEW_SOURCES, cancelled)
            .map_err(review_failure)
    }
}

/// `_egress_allowlist(ctx)` inputs: runtime backends as `[name, url,
/// source]` in Python's dict order, and, for an open book, AI providers as
/// `[name, base_url, kind]` (an unreadable table reads as none).
fn egress_inputs(config: &backends::Config, conn: Option<&Connection>) -> Result<Value, AppError> {
    let triple = |(a, b, c): (String, Value, Value)| Value::List(vec![s(a), b, c]);
    let backends = config
        .egress_backends(conn)?
        .into_iter()
        .map(triple)
        .collect();
    let mut result = vec![("backends", Value::List(backends))];
    if let Some(conn) = conn {
        let providers = conn
            .prepare("SELECT name, base_url, kind FROM ai_providers ORDER BY name")
            .and_then(|mut statement| {
                let rows = statement.query_map([], |r| {
                    let text = |i| -> kassiber_store::rusqlite::Result<Value> {
                        Ok(r.get::<_, Option<String>>(i)?.map_or(Value::Null, s))
                    };
                    Ok(Value::List(vec![text(0)?, text(1)?, text(2)?]))
                })?;
                rows.collect::<Result<Vec<_>, _>>()
            })
            .unwrap_or_default();
        result.push(("ai_providers", Value::List(providers)));
    }
    Ok(dict(result))
}

#[cfg(test)]
mod project_clock_tests {
    /// `now_iso()` writes whole seconds with a `Z` suffix into the catalog and
    /// migration markers, never SQLite's fractional `+00:00` spelling.
    #[test]
    fn project_clock_matches_python_now_iso() {
        if std::env::var_os("KASSIBER_RUST_TEST_PROJECT_TIMESTAMP").is_some() {
            return;
        }
        let stamp = super::timestamp().unwrap();
        let bytes = stamp.as_bytes();
        assert_eq!(bytes.len(), 20, "{stamp}");
        for (index, byte) in bytes.iter().enumerate() {
            let expected = match index {
                4 | 7 => Some(b'-'),
                10 => Some(b'T'),
                13 | 16 => Some(b':'),
                19 => Some(b'Z'),
                _ => None,
            };
            match expected {
                Some(expected) => assert_eq!(*byte, expected, "{stamp}"),
                None => assert!(byte.is_ascii_digit(), "{stamp}"),
            }
        }
    }
}

#[cfg(test)]
mod selected_data_root_tests {
    use super::*;

    /// A restore interrupted after installing a partial `settings.json` must
    /// not stop the ordinary restart that recovers it: selecting the book
    /// reads no settings, as Python's `_selected_data_root` does.
    #[test]
    fn selecting_a_book_does_not_admit_its_settings() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("book/data");
        std::fs::create_dir_all(root.path().join("book/config")).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(
            root.path().join("book/config/settings.json"),
            "invalid partial incoming settings",
        )
        .unwrap();
        let mut context = Context::from_env().unwrap();
        context.home = root.path().join("home");
        context.environ.clear();
        let selection = Selection {
            data_root: Some(path(&data)),
            ..Default::default()
        };
        assert!(context.resolve_for_bootstrap(&options(&selection)).is_err());
        let selected = selected_data_root_in(&context, &selection).unwrap();
        // Compare locations, not spellings: macOS's temporary directory is
        // reached through the `/var` -> `/private/var` symlink.
        assert_eq!(
            kassiber_paths::canonicalize_allow_missing(&selected).unwrap(),
            kassiber_paths::canonicalize_allow_missing(&data).unwrap()
        );
    }
}

impl RealBook {
    /// Persist only the outcome's counts or error class. An unresolved
    /// command can still name an existing wallet by label.
    fn record_exchange_sync(
        &self,
        profile: &str,
        wallet: &str,
        resolved: Option<String>,
        result: &Result<Value, AppError>,
    ) -> Result<(), AppError> {
        // A run that failed before it had a wallet has nothing to record, nor
        // has one refused for the wallet's kind: that wallet belongs to
        // another provider and keeps its own last sync result.
        let conn = self.conn()?;
        if result
            .as_ref()
            .is_err_and(|e| e.code == kassiber_wallets::file_import::WALLET_KIND_MISMATCH)
        {
            return Ok(());
        }
        let target = match resolved {
            Some(id) => Some(id),
            None if !wallet.trim().is_empty() => kassiber_wallets::resolve(conn, profile, wallet)
                .ok()
                .map(|found| found.id),
            None => None,
        };
        if let Some(target) = target {
            let at = kassiber_setup::Sources::now(&SetupSources, conn)?;
            let outcome = match result {
                Ok(payload) => {
                    let mut record = vec![("status", s("ok"))];
                    for key in ["imported", "updated", "fetched", "skipped"] {
                        if let Some(value) = kassiber_envelope::get(payload, key) {
                            record.push((key, value.clone()));
                        }
                    }
                    dict(record)
                }
                // Only the error's code reaches the recorder, which keeps its class.
                Err(error) => dict([
                    ("status", s("error")),
                    (
                        "error",
                        kassiber_envelope::get(&error.envelope(None), "error")
                            .cloned()
                            .unwrap_or(Value::Null),
                    ),
                ]),
            };
            kassiber_wallets::coverage::record_exchange_sync(conn, &target, &at, &outcome)?;
        }
        Ok(())
    }

    fn import_identity() -> Option<kassiber_wallets::file_import::Identity> {
        use kassiber_wallets::file_import::Identity;
        #[cfg(feature = "test-harness")]
        let identity = std::env::var("KASSIBER_RUST_TEST_IMPORT_IDS")
            .ok()
            .and_then(|ids| {
                Some(Identity {
                    ids: ids.split(',').map(str::to_owned).collect(),
                    timestamp: std::env::var("KASSIBER_RUST_TEST_IMPORT_TIME").ok()?,
                })
            });
        #[cfg(not(feature = "test-harness"))]
        let identity: Option<Identity> = None;
        identity
    }
}
