//! Desktop exchange API connections (Rust only; docs/reference/exchange-desktop.md).
//!
//! Status and saving a key are local. Testing, previewing and syncing
//! (including the first sync with a preview token) each need explicit
//! consent for exactly that route. `create` stores the backend and wallet rows
//! `backends create` and `wallets sync-<kind>` store, and `sync` runs that
//! very command, so the book holds the CLI's bytes. Every sync, CLI or desktop,
//! leaves its outcome on the wallet (`config_json.exchange_sync`), which
//! `status` reads, so it survives a restart.
use super::exchange_read::{Grant, Source, Step};
use super::*;
use kassiber_envelope::get;
use kassiber_wallets::file_import::assets::Scope;
use kassiber_wallets::file_import::exchange_api::{self, desktop};

pub(super) const COMMANDS: &[&str] = &[
    "ui.connections.exchange.status",
    "ui.connections.exchange.test",
    "ui.connections.exchange.preview",
    "ui.connections.exchange.create",
    "ui.connections.exchange.sync",
];

/// The fields each kind accepts; anything else is refused before any work.
fn allowed(operation: &str) -> &'static [&'static str] {
    match operation {
        "ui.connections.exchange.status" => &["wallet"],
        "ui.connections.exchange.test" => &["backend", "exchange", "api_key", "api_secret", "url"],
        "ui.connections.exchange.preview" => &["exchange", "api_key", "api_secret", "url"],
        "ui.connections.exchange.create" => &[
            "exchange",
            "label",
            "wallet",
            "api_key",
            "api_secret",
            "url",
            "asset_scope",
            "preview_token",
        ],
        _ => &[
            "wallet",
            "changed_rows",
            "changed_rows_digest",
            "unattended",
        ],
    }
}

fn check_fields(operation: &str, args: &Value) -> Result<(), AppError> {
    let Value::Dict(fields) = args else {
        return Ok(());
    };
    let mut unknown: Vec<String> = fields
        .iter()
        .map(|(key, _)| match key {
            kassiber_pyjson::Key::Str(key) => kassiber_envelope::py_str(&Value::Str(key.clone())),
            _ => String::from("<non-string key>"),
        })
        .filter(|key| !allowed(operation).contains(&key.as_str()))
        .collect();
    if unknown.is_empty() {
        return Ok(());
    }
    unknown.sort();
    Err(AppError::new(
        "validation",
        format!("{operation} received unsupported arguments"),
    )
    .with_details(dict([(
        "unsupported",
        Value::List(unknown.into_iter().map(s).collect()),
    )])))
}

/// A stripped, non-empty string argument.
fn text(args: &Value, key: &str) -> Result<Option<String>, AppError> {
    match get(args, key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Str(value)) => Ok(value
            .as_str()
            .map(|v| kassiber_pytext::strip(v).to_owned())
            .filter(|v| !v.is_empty())),
        Some(_) => Err(AppError::new(
            "validation",
            format!("{key} must be a string"),
        )),
    }
}

fn exchange(args: &Value) -> Result<String, AppError> {
    let kind = text(args, "exchange")?
        .map(|kind| kassiber_pytext::lower(&kind))
        .ok_or_else(|| {
            AppError::new("validation", "Choose an exchange")
                .with_hint("One of kraken, coinbase, binance, bitpanda, bitvavo, bitstamp, bitfinex, bitcoinde or coinos.")
        })?;
    if !exchange_api::KINDS.contains(&kind.as_str()) {
        return Err(
            AppError::new("validation", format!("Unsupported exchange '{kind}'"))
                .with_hint("One of kraken, coinbase, binance, bitpanda, bitvavo, bitstamp, bitfinex, bitcoinde or coinos."),
        );
    }
    Ok(kind)
}

/// A pasted key (and secret, which Bitpanda and Coinos do not use).
struct Credentials {
    key: String,
    secret: Option<String>,
}

fn credentials(kind: &str, args: &Value) -> Result<Credentials, AppError> {
    let key = text(args, "api_key")?.ok_or_else(|| {
        AppError::new("validation", "Paste the exchange API key")
            .with_hint("Create a read-only key in your exchange account first.")
    })?;
    let secret = text(args, "api_secret")?;
    if !desktop::key_only(kind) && secret.is_none() {
        return Err(AppError::new(
            "validation",
            "Paste the API secret that belongs to this key",
        )
        .with_hint("The exchange shows the secret once, when the key is created."));
    }
    // Bitpanda and Coinos sign nothing; a stray secret is neither sent nor
    // stored.
    let secret = secret.filter(|_| !desktop::key_only(kind));
    Ok(Credentials { key, secret })
}

/// The `asset_scope` a wallet's config stores, if it stores one.
fn stored_scope(conn: &Connection, wallet_id: &str) -> Result<Option<Scope>, AppError> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT config_json FROM wallets WHERE id=?",
            [wallet_id],
            |r| r.get(0),
        )
        .map_err(|e| error(map_sqlite_error(e)))?;
    let config: serde_json::Value = stored
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(serde_json::Value::Null);
    match config.get(Scope::KEY) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(_) => Scope::of_wallet(conn, wallet_id).map(Some),
    }
}

fn url(kind: &str, args: &Value) -> Result<String, AppError> {
    Ok(text(args, "url")?.unwrap_or_else(|| desktop::default_api_url(kind).to_owned()))
}

/// An initial sync must release the writer while reading the exchange. If
/// another connection committed in that interval, leave the saved connection
/// in place and surface the failed sync instead of undoing somebody's edits.
struct BeforePreviewSave {
    version: i64,
    tombstones: Option<String>,
}

impl BeforePreviewSave {
    fn version(conn: &Connection) -> Result<i64, AppError> {
        conn.query_row("PRAGMA data_version", [], |row| row.get(0))
            .map_err(|e| error(map_sqlite_error(e)))
    }

    fn read(conn: &Connection) -> Result<Self, AppError> {
        Ok(Self {
            version: Self::version(conn)?,
            tombstones: conn
                .query_row(
                    "SELECT value FROM settings WHERE key='bootstrap_backend_tombstones'",
                    [],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|e| error(map_sqlite_error(e)))?,
        })
    }

    fn discard_if_unchanged(
        self,
        conn: &Connection,
        wallet: &str,
        backend: &str,
    ) -> Result<bool, AppError> {
        let lock = kassiber_store::WriteLock::begin(conn, "discard_stale_connection")
            .map_err(|e| error(map_sqlite_error(e)))?;
        if Self::version(conn)? != self.version {
            return Ok(false);
        }
        let removed = conn
            .execute(
                "DELETE FROM wallets WHERE id=? AND json_extract(config_json,'$.backend')=?
                AND NOT EXISTS(SELECT 1 FROM transactions WHERE wallet_id=wallets.id)",
                [wallet, backend],
            )
            .map_err(|e| error(map_sqlite_error(e)))?;
        if removed != 1
            || conn
                .execute("DELETE FROM backends WHERE name=?", [backend])
                .map_err(|e| error(map_sqlite_error(e)))?
                != 1
        {
            return Ok(false);
        }
        // Creating a backend also clears any prior deletion of that name.
        if let Some(tombstones) = self.tombstones {
            conn.execute(
                "UPDATE settings SET value=? WHERE key='bootstrap_backend_tombstones'",
                [tombstones],
            )
            .map_err(|e| error(map_sqlite_error(e)))?;
        }
        lock.commit().map_err(|e| error(map_sqlite_error(e)))?;
        Ok(true)
    }
}

/// CLI requests can name a different profile or create their target by label.
/// The desktop uses an existing wallet in the active profile and can also bind
/// a first sync to the history previewed by its setup dialog.
enum Caller {
    Cli,
    Desktop {
        preview_token: Option<String>,
        /// Kassiber started it, not the user.
        unattended: bool,
    },
}

impl Caller {
    /// A sync the user did not start says nothing of a failure that passes, nor
    /// of its own end: the wallet keeps the result it had.
    fn keeps_quiet(&self, result: &Result<Value, AppError>) -> bool {
        matches!(
            self,
            Self::Desktop {
                unattended: true,
                ..
            }
        ) && (result.as_ref()).is_err_and(|e| {
            e.code == "cancelled" || kassiber_wallets::coverage::exchange_error_passes(&e.code)
        })
    }
}

impl RealBook {
    pub(super) fn exchange_profile(&self) -> Result<String, AppError> {
        Ok(exchange_read::selected_scope(self.conn()?, None)?.1)
    }

    pub(super) fn exchange_request(
        &mut self,
        operation: &str,
        args: &Value,
        expected: Option<&BookContext>,
    ) -> Result<Step, AppError> {
        check_fields(operation, args)?;
        match operation {
            "ui.connections.exchange.status" => self.exchange_status(args).map(Step::Ready),
            "ui.connections.exchange.test" => self.exchange_check(args, false, expected),
            "ui.connections.exchange.preview" => self.exchange_check(args, true, expected),
            "ui.connections.exchange.create" => self.exchange_create(args, expected),
            _ => self.exchange_sync(args, expected),
        }
    }

    /// Every exchange wallet in the active profile, its backend's presence
    /// and its last stored sync. Local reads only.
    fn exchange_status(&mut self, args: &Value) -> Result<Value, AppError> {
        let profile = self.exchange_profile()?;
        let conn = self.conn()?;
        let mut config = self.backends.clone();
        config.merge(conn)?;
        let only = text(args, "wallet")?
            .map(|reference| desktop::sync_target(conn, &profile, &reference))
            .transpose()?;
        let targets = match only {
            Some(target) => vec![target],
            None => desktop::targets(conn, &profile)?,
        };
        let mut rows = vec![];
        for target in targets {
            let resolved = target
                .backend
                .as_deref()
                .filter(|name| config.configured(&name.to_lowercase()).is_some())
                .map(|name| config.resolve(conn, name))
                .transpose()?;
            let present = |keys: &[&str]| {
                resolved.as_ref().is_some_and(|backend| {
                    keys.iter().any(|key| {
                        backend
                            .get(*key)
                            .and_then(serde_json::Value::as_str)
                            .is_some_and(|v| !v.trim().is_empty())
                    })
                })
            };
            let has_key = present(&["token", "api_key", "username"]);
            let has_secret = present(&["auth_header", "api_secret", "password"]);
            let scope = stored_scope(conn, &target.id)?;
            let mut row = vec![
                ("wallet_id", s(target.id.as_str())),
                ("wallet", s(target.label.as_str())),
                ("exchange", s(target.kind.as_str())),
                ("provider", s(desktop::provider_name(&target.kind))),
                ("backend", target.backend.clone().map_or(Value::Null, s)),
                ("backend_configured", Value::Bool(resolved.is_some())),
                ("has_api_key", Value::Bool(has_key)),
                (
                    "has_api_secret",
                    if desktop::key_only(&target.kind) {
                        Value::Null
                    } else {
                        Value::Bool(has_secret)
                    },
                ),
                ("last_sync", self.last_sync(conn, &target.id)?),
            ];
            if has_key && self.reads_by_itself(&target)? {
                row.push(("due", Value::Bool(true)));
            }
            // Only a wallet that stores a scope names it (absent means
            // `bitcoin`), so books that never set one answer as before.
            if let Some(scope) = scope {
                row.push(("asset_scope", s(scope.as_str())));
            }
            // A create with a preview or a Coinos bundle can have saved
            // this wallet before the desktop learns its id.
            if self.reading_wallet(&target.id) {
                row.push(("syncing", Value::Bool(true)));
            }
            rows.push(dict(row));
        }
        Ok(dict([("connections", Value::List(rows))]))
    }

    /// `ui.connections.exchange.test`: one explicit check of a saved backend
    /// or of a pasted key that is not stored.
    fn exchange_check(
        &self,
        args: &Value,
        preview: bool,
        expected: Option<&BookContext>,
    ) -> Result<Step, AppError> {
        let conn = self.conn()?;
        let saved = text(args, "backend")?;
        let backend = match &saved {
            Some(name) => {
                if ["exchange", "api_key", "api_secret", "url"]
                    .iter()
                    .any(|key| !matches!(get(args, key), None | Some(Value::Null)))
                {
                    return Err(AppError::new(
                        "validation",
                        "Test either a saved exchange backend or a pasted key, not both",
                    ));
                }
                self.exchange_backend(name)?
            }
            None => {
                let kind = exchange(args)?;
                let credentials = credentials(&kind, args)?;
                let mut backend = serde_json::json!({
                    "name": kind,
                    "kind": kind,
                    "url": url(&kind, args)?,
                    "token": credentials.key,
                });
                if let Some(secret) = credentials.secret {
                    backend["auth_header"] = serde_json::json!(secret);
                }
                backend
            }
        };
        let source = Source {
            backend: saved.map(|name| (name, backend.clone())),
            ..Source::setup(self, expected)?
        };
        let request = desktop::Read::new(
            conn,
            backend,
            &self.lightning_gate,
            crate::version::current(),
        )?;
        Ok(Step::read(
            source,
            Grant::default(),
            move |grant| {
                if preview {
                    request.preview(&mut |route| grant.mint(route))
                } else {
                    request.probe(&mut |route| grant.mint(route))
                }
            },
            |_, answer| answer,
        ))
    }

    /// Save a new wallet or attach its backend to a CSV wallet of the same exchange.
    /// The caller reserves names before checking them and only publishes the
    /// merged configuration once the entire setup (including a bundle) commits.
    pub(super) fn exchange_create_in_lock(
        &self,
        lock: &kassiber_store::WriteLock<'_>,
        profile: &str,
        args: &Value,
    ) -> Result<(Value, backends::Config), AppError> {
        let kind = exchange(args)?;
        let credentials = credentials(&kind, args)?;
        let url = url(&kind, args)?;
        desktop::validate_key(
            &kind,
            &url,
            &credentials.key,
            credentials.secret.as_deref().unwrap_or_default(),
        )?;
        let attach = text(args, "wallet")?;
        if attach.is_some() && text(args, "label")?.is_some() {
            return Err(AppError::new(
                "validation",
                "Name a new connection or attach to an existing wallet, not both",
            ));
        }
        // The scope chosen before the first sync; an existing wallet keeps
        // its own (`ui.wallets.update` changes it).
        let scope = text(args, "asset_scope")?
            .map(|value| Scope::parse(&value))
            .transpose()?;
        if attach.is_some() && scope.is_some() {
            return Err(AppError::new(
                "validation",
                "An attached wallet keeps its asset scope",
            ));
        }
        let label =
            text(args, "label")?.unwrap_or_else(|| desktop::provider_name(&kind).to_owned());
        let conn = lock.conn();
        // The sync imports into any wallet already carrying the label, so a
        // new connection must not share one.
        let taken: Option<(String, String, String, Option<String>)> = conn
            .query_row(
                "SELECT id,lower(trim(kind)),label,config_json FROM wallets WHERE profile_id=? AND lower(label)=lower(?) LIMIT 1",
                [profile, label.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(|e| error(map_sqlite_error(e)))?;
        if let (None, Some((id, existing_kind, existing_label, config))) = (&attach, &taken) {
            let mut details = vec![("wallet", s(label.as_str()))];
            // The same exchange's CSV wallet can take the key instead.
            if *existing_kind == kind && backend_of(config.as_deref()).is_none() {
                desktop::check_api_source(conn, &kind, id)?;
                details.push(("attachable_wallet_id", s(id.as_str())));
                details.push(("attachable_wallet", s(existing_label.as_str())));
            }
            return Err(AppError::new(
                "conflict",
                format!("A wallet named '{label}' already exists in this book"),
            )
            .with_hint(
                "Choose another name, or add the key to the existing wallet so it keeps its CSV history.",
            )
            .with_details(dict(details)));
        }
        let mut merged = self.backends.clone();
        merged.merge(conn)?;
        let names = merged.names();
        let name = std::iter::once(kind.clone())
            .chain((2..).map(|n| format!("{kind}-{n}")))
            .find(|name| !names.contains(name))
            .expect("a free backend name");
        let mut fields = vec![
            ("name", s(name.as_str())),
            ("kind", s(kind.as_str())),
            ("url", s(url.as_str())),
            ("token", s(credentials.key.as_str())),
        ];
        if let Some(secret) = &credentials.secret {
            fields.push(("auth_header", s(secret.as_str())));
        }
        kassiber_setup::backends::create_in_lock(lock, &dict(fields), &SetupSources)?;
        merged.merge(conn)?;
        #[cfg(feature = "test-harness")]
        let identity = std::env::var("KASSIBER_RUST_TEST_WALLET_ID")
            .ok()
            .and_then(|id| {
                Some(kassiber_wallets::file_import::Identity {
                    ids: vec![id],
                    timestamp: std::env::var("KASSIBER_RUST_TEST_WALLET_TIME").ok()?,
                })
            });
        #[cfg(not(feature = "test-harness"))]
        let identity = None;
        let wallet = match &attach {
            Some(reference) => desktop::attach_backend(conn, profile, reference, &kind, &name),
            None => desktop::create_scoped_wallet(
                conn,
                profile,
                &label,
                &kind,
                &name,
                scope,
                identity.as_ref(),
            ),
        }?;
        let backend = merged.details(conn, &name)?;
        let created = dict([
            ("exchange", s(kind.as_str())),
            ("attached", Value::Bool(attach.is_some())),
            (
                "wallet",
                dict([
                    ("id", s(wallet.id.as_str())),
                    ("label", s(wallet.label.as_str())),
                    ("kind", s(kind.as_str())),
                ]),
            ),
            ("backend", backend),
        ]);
        Ok((created, merged))
    }

    /// `ui.connections.exchange.sync`: `wallets sync-<kind> --backend B
    /// --wallet W` for the wallet's own backend, on the user's explicit
    /// request. Its result, or its error, is stored as the wallet's last sync.
    fn exchange_sync(
        &mut self,
        args: &Value,
        expected: Option<&BookContext>,
    ) -> Result<Step, AppError> {
        let reference = text(args, "wallet")?.ok_or_else(|| {
            AppError::new(
                "validation",
                "ui.connections.exchange.sync requires args.wallet",
            )
        })?;
        let changed_rows = kassiber_wallets::file_import::ChangedRows::desktop(args)?;
        let unattended = match get(args, "unattended") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(value)) => *value,
            Some(_) => {
                return Err(AppError::new(
                    "validation",
                    "ui.connections.exchange.sync unattended must be a boolean",
                ))
            }
        };
        let (_, profile) = exchange_read::selected_scope(self.conn()?, expected)?;
        self.exchange_sync_wallet(&profile, &reference, changed_rows, None, unattended)
    }

    /// `ui.connections.exchange.create` with `preview_token`: the new
    /// connection and its first sync of exactly the previewed history. A
    /// history that changed since leaves no connection behind
    /// (`import_preview_stale`), so the dialog asks again; another sync
    /// failure keeps the connection, as a separate Sync now would.
    fn exchange_create(
        &mut self,
        args: &Value,
        expected: Option<&BookContext>,
    ) -> Result<Step, AppError> {
        let token = text(args, "preview_token")?;
        if token.is_some() && text(args, "wallet")?.is_some() {
            return Err(AppError::new(
                "validation",
                "preview_token is for a new connection, not an attached wallet",
            ));
        }
        let lock = kassiber_store::WriteLock::begin(self.conn()?, "exchange_create")
            .map_err(|e| error(map_sqlite_error(e)))?;
        let (_, profile) = exchange_read::save_scope(&lock, expected)?;
        let preview = token
            .map(|token| BeforePreviewSave::read(lock.conn()).map(|snapshot| (token, snapshot)))
            .transpose()?;
        let (created, merged) = self.exchange_create_in_lock(&lock, &profile, args)?;
        lock.commit().map_err(|e| error(map_sqlite_error(e)))?;
        let before = std::mem::replace(&mut self.backends, merged);
        let Some((token, snapshot)) = preview else {
            return Ok(Step::Ready(created));
        };
        let field = |path: &[&str]| {
            path.iter()
                .try_fold(&created, |v, k| get(v, k))
                .map(kassiber_envelope::py_str)
                .unwrap_or_default()
        };
        let (wallet, backend) = (field(&["wallet", "id"]), field(&["backend", "name"]));
        let sync = self.exchange_sync_wallet(&profile, &wallet, None, Some(token), false);
        Step::after_save(self, sync, move |book, result, unchanged| match result {
            Ok(sync) => {
                let mut created = created;
                kassiber_envelope::set(&mut created, "sync", sync);
                Ok(created)
            }
            Err(mut error) => {
                if unchanged && error.code == kassiber_wallets::file_import::PREVIEW_STALE {
                    match snapshot.discard_if_unchanged(book.conn()?, &wallet, &backend) {
                        Ok(true) => {
                            book.backends = before;
                            book.exchange_syncs.remove(&wallet);
                            return Err(error);
                        }
                        Ok(false) => {}
                        Err(cleanup) => error = cleanup,
                    }
                }
                let mut created = created;
                kassiber_envelope::set(
                    &mut created,
                    "sync_error",
                    get(&error.envelope(None), "error")
                        .cloned()
                        .unwrap_or(Value::Null),
                );
                Ok(created)
            }
        })
    }

    /// Whether Kassiber may read this exchange without being asked. A server the
    /// environment changes gets the saved key only from the user's own sync.
    fn reads_by_itself(&self, target: &desktop::Target) -> Result<bool, AppError> {
        let changed =
            (target.backend.as_deref()).is_some_and(|name| self.backends.overridden(name));
        Ok(!changed && kassiber_wallets::coverage::exchange_sync_due(self.conn()?, &target.id)?)
    }

    /// One exchange wallet's sync on the user's request. Only the signed
    /// history read leaves the book thread, never the publication.
    pub(super) fn exchange_sync_wallet(
        &mut self,
        profile: &str,
        reference: &str,
        changed_rows: Option<kassiber_wallets::file_import::ChangedRows>,
        preview_token: Option<String>,
        unattended: bool,
    ) -> Result<Step, AppError> {
        let target = desktop::sync_target(self.conn()?, profile, reference)?;
        if unattended && !self.reads_by_itself(&target)? {
            return Err(AppError::new(
                "stale_context",
                "The exchange changed since this sync was planned",
            ));
        }
        let Some(backend) = target.backend.clone() else {
            return Err(AppError::new(
                "config_error",
                format!(
                    "Exchange wallet '{}' names no API key backend",
                    target.label
                ),
            )
            .with_hint("Add the exchange again with a read-only API key."));
        };
        if self.reading_wallet(&target.id) {
            return Err(AppError::new(
                "project_operation_in_progress",
                "This wallet is already syncing",
            )
            .retryable(true));
        }
        self.plan_exchange_sync(
            profile,
            &target.id,
            &backend,
            &target.kind,
            changed_rows,
            Caller::Desktop {
                preview_token,
                unattended,
            },
        )
    }

    pub(super) fn exchange_import(
        &mut self,
        profile: &str,
        wallet: &str,
        backend: &str,
        kind: &str,
        changed_rows: Option<kassiber_wallets::file_import::ChangedRows>,
    ) -> Result<Value, AppError> {
        self.plan_exchange_sync(profile, wallet, backend, kind, changed_rows, Caller::Cli)?
            .run(self)
    }

    fn plan_exchange_sync(
        &mut self,
        profile: &str,
        wallet: &str,
        backend: &str,
        kind: &str,
        changed_rows: Option<kassiber_wallets::file_import::ChangedRows>,
        caller: Caller,
    ) -> Result<Step, AppError> {
        let grant = Grant::default();
        let identity = Self::import_identity();
        let desktop = matches!(caller, Caller::Desktop { .. });
        let mut resolved = None;
        let prepared = (|| {
            let config = self.exchange_backend(backend)?;
            let read = exchange_api::plan(
                self.conn()?,
                profile,
                wallet,
                &config,
                kind,
                &self.lightning_gate,
                crate::version::current(),
                &mut |route| match &caller {
                    Caller::Cli => Some(kassiber_net::Consent::explicit_trigger(route.request())),
                    Caller::Desktop { .. } => grant.mint(route),
                },
                identity.as_ref(),
                &mut resolved,
            )?;
            let source = Source {
                profile: desktop.then(|| profile.to_owned()),
                backend: Some((backend.to_owned(), config)),
                wallet: if desktop {
                    Some((wallet.to_owned(), Scope::of_wallet(self.conn()?, wallet)?))
                } else {
                    None
                },
            };
            Ok::<_, AppError>((source, read))
        })();
        let (source, read) = match prepared {
            Ok(plan) => plan,
            Err(error) => {
                let result = Err(error);
                if caller.keeps_quiet(&result) {
                    return result.map(Step::Ready);
                }
                self.record_exchange_sync(profile, wallet, resolved, &result)?;
                return if desktop {
                    self.exchange_outcome(wallet, result).map(Step::Ready)
                } else {
                    result.map(Step::Ready)
                };
            }
        };
        let check = source.clone();
        let caller = std::sync::Arc::new(caller);
        let asked = caller.clone();
        let profile = profile.to_owned();
        let wallet = wallet.to_owned();
        let access = backend.to_owned();
        Ok(Step::read(
            source,
            grant,
            move |_| {
                let token = match &*asked {
                    Caller::Cli => None,
                    Caller::Desktop { preview_token, .. } => preview_token.as_deref(),
                };
                read.fetch(token)
            },
            move |book, history| {
                // Publication and the card's receipt are one commit. A failed
                // receipt cannot leave rows behind or report the wrong source.
                let conn = book.conn()?;
                let lock = kassiber_store::WriteLock::begin(conn, "exchange_sync_outcome")
                    .map_err(|e| error(map_sqlite_error(e)))?;
                if !check.current(book).unwrap_or(false) {
                    return Err(exchange_api::source_changed());
                }
                let result = history.and_then(|history| {
                    exchange_api::publish(
                        conn,
                        history,
                        identity.as_ref(),
                        changed_rows,
                        &mut resolved,
                    )
                });
                if result
                    .as_ref()
                    .is_err_and(|e| e.code == "exchange_source_changed")
                    || caller.keeps_quiet(&result)
                {
                    return result;
                }
                book.record_exchange_sync(&profile, &wallet, resolved, &result)?;
                if result.is_ok() {
                    kassiber_wallets::synced_over(book.conn()?, &wallet, &access)?;
                }
                lock.commit().map_err(|e| error(map_sqlite_error(e)))?;
                if desktop {
                    book.exchange_outcome(&wallet, result)
                } else {
                    result
                }
            },
        ))
    }

    fn exchange_outcome(
        &mut self,
        wallet: &str,
        result: Result<Value, AppError>,
    ) -> Result<Value, AppError> {
        // `exchange_import` stores the outcome's counts on the wallet; what
        // the card shows besides them stays in this open book's memory, for
        // that stored sync only (`last_sync`). A sync whose key moved to the
        // wallet holding the account stored them there.
        let synced = result
            .as_ref()
            .ok()
            .and_then(|payload| get(payload, "merged_into"))
            .filter(|merged| get(merged, "key_moved").is_some_and(kassiber_envelope::truthy))
            .and_then(|merged| get(merged, "wallet_id"))
            .and_then(|id| match id {
                Value::Str(id) => id.as_str().map(str::to_owned),
                _ => None,
            })
            .unwrap_or_else(|| wallet.to_owned());
        let at = stored_sync(self.conn()?, &synced)?
            .and_then(|record| get(&record, "at").cloned())
            .unwrap_or(Value::Null);
        let mut extras = vec![("at", at)];
        match &result {
            Ok(payload) => {
                for key in CARD_EXTRAS {
                    if let Some(value) = get(payload, key) {
                        extras.push((key, value.clone()));
                    }
                }
            }
            Err(error) => extras.push(("error", kept_error(error))),
        }
        self.exchange_syncs.insert(synced, dict(extras));
        result
    }
}

/// What the desktop sync card shows of a sync besides its stored counts.
const CARD_EXTRAS: [&str; 5] = [
    "provider_balance",
    "assets",
    "swap_pairs",
    "corrections_ignored",
    "changed_rows",
];

impl RealBook {
    /// The wallet's stored last sync, with the card's extras when this open
    /// book ran that very sync (the same `at`).
    fn last_sync(&self, conn: &Connection, wallet: &str) -> Result<Value, AppError> {
        let Some(mut record) = stored_sync(conn, wallet)? else {
            return Ok(Value::Null);
        };
        if let Some(extras) = self.exchange_syncs.get(wallet) {
            merge_extras(&mut record, extras);
        }
        Ok(record)
    }
}

/// What this open book keeps of a failed sync for its card. The stored
/// record keeps only the error's class; the card's answer to a changed-rows
/// refusal (Skip / Import as new) needs its code and counts. Provider text
/// is not kept.
fn kept_error(error: &AppError) -> Value {
    let mut kept = vec![("code", s(error.code.as_str()))];
    if let Some(details) = get(&error.envelope(None), "error")
        .and_then(|e| get(e, "details"))
        .filter(|_| error.code == "import_changed_rows")
    {
        kept.push(("details", details.clone()));
    }
    dict(kept)
}

/// The card's extras over the stored record, when they belong to that very
/// sync (the same `at`).
fn merge_extras(record: &mut Value, extras: &Value) {
    if get(extras, "at").is_none() || get(extras, "at") != get(record, "at") {
        return;
    }
    for key in CARD_EXTRAS {
        if let Some(value) = get(extras, key) {
            kassiber_envelope::set(record, key, value.clone());
        }
    }
    if let (Some(kept), Some(mut error)) = (get(extras, "error"), get(record, "error").cloned()) {
        for key in ["code", "details"] {
            if let Some(value) = get(kept, key) {
                kassiber_envelope::set(&mut error, key, value.clone());
            }
        }
        kassiber_envelope::set(record, "error", error);
    }
}

/// The persisted last sync of an exchange wallet (`None` before the first).
fn stored_sync(conn: &Connection, wallet: &str) -> Result<Option<Value>, AppError> {
    let config: Option<String> = conn
        .query_row(
            "SELECT config_json FROM wallets WHERE id=?",
            [wallet],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| error(map_sqlite_error(e)))?
        .flatten();
    Ok(kassiber_wallets::coverage::exchange_sync_record(
        config.as_deref(),
    ))
}

fn backend_of(config: Option<&str>) -> Option<String> {
    let config: serde_json::Value = serde_json::from_str(config?).ok()?;
    config
        .get("backend")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}
