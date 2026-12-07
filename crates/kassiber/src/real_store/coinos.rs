//! The desktop's one Coinos setup (Rust only; docs/reference/coinos.md#desktop-setup).
//!
//! What the user pastes decides the source, deterministically: a read-only
//! token is the coinos.io account sync (`coinos`), a coinos v3 history export
//! the Spending import (`coinosv3`), a Savings key a descriptor wallet. The
//! main token is refused locally. `key_guide` and the file are local; only
//! `test`, a token `discover` and `create` with `sync` contact Coinos, each
//! for one explicit press under a consent minted for exactly that route.
use super::*;
use kassiber_envelope::get;
use kassiber_wallets::coinos_setup::{self as setup, ChainRef};
use kassiber_wallets::file_import::{self, exchange_api::desktop, CoinosV3Plan, Format};

pub(super) const COMMANDS: &[&str] = &[
    "ui.connections.coinos.key_guide",
    "ui.connections.coinos.test",
    "ui.connections.coinos.discover",
    "ui.connections.coinos.create",
];

const DEFAULT_URL: &str = "https://coinos.io/api";
/// The wallet each source gets, and its default label.
const ROLES: [(&str, &str, &str); 3] = [
    ("coinos", "coinos", "Coinos"),
    ("coinosv3", "coinosv3", "coinos v3 Spending"),
    ("savings", "descriptor", "coinos Savings"),
];

fn allowed(operation: &str) -> &'static [&'static str] {
    match operation {
        "ui.connections.coinos.key_guide" => &["url"],
        "ui.connections.coinos.test" => &["token", "url"],
        "ui.connections.coinos.discover" => &["token", "url", "file"],
        _ => &[
            "token",
            "url",
            "file",
            "preview_token",
            "savings_key",
            "labels",
            "sync",
        ],
    }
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

/// What the user gave, recognized before any work.
struct Inputs {
    token: Option<String>,
    url: String,
    file: Option<String>,
}

fn inputs(operation: &str, args: &Value) -> Result<Inputs, AppError> {
    if let Value::Dict(fields) = args {
        let mut unknown: Vec<String> = fields
            .iter()
            .map(|(key, _)| match key {
                kassiber_pyjson::Key::Str(key) => {
                    kassiber_envelope::py_str(&Value::Str(key.clone()))
                }
                _ => String::from("<non-string key>"),
            })
            .filter(|key| !allowed(operation).contains(&key.as_str()))
            .collect();
        if !unknown.is_empty() {
            unknown.sort();
            return Err(AppError::new(
                "validation",
                format!("{operation} received unsupported arguments"),
            )
            .with_details(dict([(
                "unsupported",
                Value::List(unknown.into_iter().map(s).collect()),
            )])));
        }
    }
    let token = text(args, "token")?;
    // The main token can spend: refused here, before any request.
    if let Some(token) = &token {
        desktop::coinos_read_only(token)?;
    }
    let file = text(args, "file")?
        .map(|file| {
            let expanded = match file.strip_prefix("~/") {
                Some(tail) => std::env::var("HOME").map_or(file.clone(), |h| format!("{h}/{tail}")),
                None => file.clone(),
            };
            kassiber_paths::canonicalize(Path::new(&expanded))
                .map(|p| p.to_string_lossy().into_owned())
                .map_err(|_| {
                    AppError::new("not_found", format!("Source file not found: {file}"))
                        .with_hint("Choose the coinos-history CSV the coinos v3 app exported.")
                })
        })
        .transpose()?;
    Ok(Inputs {
        token,
        url: text(args, "url")?.unwrap_or_else(|| DEFAULT_URL.to_owned()),
        file,
    })
}

fn need_source() -> AppError {
    AppError::new(
        "validation",
        "Paste a Coinos read-only token or choose a coinos v3 history export",
    )
    .with_hint("coinos.io: the read-only token from the signed-in docs page. coinos v3: Settings → Wallet → export history.")
}

impl RealBook {
    pub(super) fn coinos_service(
        &mut self,
        operation: &str,
        args: &Value,
    ) -> Result<Value, AppError> {
        let input = inputs(operation, args)?;
        match operation {
            "ui.connections.coinos.key_guide" => setup::key_guide(&input.url),
            "ui.connections.coinos.test" => {
                let token = input.token.ok_or_else(need_source)?;
                self.coinos_check(&token, &input.url)
            }
            "ui.connections.coinos.discover" => self.coinos_discover(input),
            _ => self.coinos_create(input, args),
        }
    }

    fn coinos_scope(&self) -> Result<(String, String), AppError> {
        let (workspace, profile) =
            kassiber_setup::references::scope(self.conn()?, &dict::<&str>([]))?;
        let id = |v: &Value| kassiber_envelope::py_str(get(v, "id").unwrap_or(&Value::Null));
        Ok((id(&workspace), id(&profile)))
    }

    /// The exchange key check: one payment, then the refused `/me`.
    fn coinos_check(&mut self, token: &str, url: &str) -> Result<Value, AppError> {
        self.exchange_service(
            "ui.connections.exchange.test",
            &dict([
                ("exchange", s("coinos")),
                ("api_key", s(token)),
                ("url", s(url)),
            ]),
        )
    }

    /// The whole payment list, read as the sync reads it; nothing written.
    fn coinos_history(
        &mut self,
        token: &str,
        url: &str,
    ) -> Result<(Vec<Value>, Option<Value>), AppError> {
        let backend =
            serde_json::json!({"name": "coinos", "kind": "coinos", "url": url, "token": token});
        let mut minted = None;
        // Only the user's explicit discover press reaches this; the grant
        // ends with the request.
        let result = desktop::history(
            self.conn()?,
            &backend,
            "ui.connections.coinos.discover",
            &self.lightning_gate,
            crate::version::current(),
            &mut |route| {
                let consent = kassiber_net::Consent::explicit_trigger(route.request());
                minted = Some(consent.clone());
                Some(consent)
            },
        );
        if let Some(consent) = minted {
            consent.revoke();
        }
        result
    }

    /// Free default labels for the wallets this setup would create.
    fn coinos_labels(&self, profile: &str) -> Result<Vec<String>, AppError> {
        let conn = self.conn()?;
        let mut picked: Vec<String> = Vec::new();
        for (_, _, base) in ROLES {
            let label = std::iter::once(base.to_owned())
                .chain((2..).map(|n| format!("{base} {n}")))
                .find(|label| {
                    !picked.iter().any(|p| p.eq_ignore_ascii_case(label))
                        && !label_taken(conn, profile, label).unwrap_or(true)
                })
                .expect("a free label");
            picked.push(label);
        }
        Ok(picked)
    }

    fn coinos_discover(&mut self, input: Inputs) -> Result<Value, AppError> {
        if input.token.is_none() && input.file.is_none() {
            return Err(need_source());
        }
        let (_, profile) = self.coinos_scope()?;
        // The local parts first: a file Kassiber cannot read stops the plan
        // before Coinos is asked anything.
        let plan = match &input.file {
            Some(file) => Some(file_import::coinosv3_plan(self.conn()?, &profile, file)?),
            None => None,
        };
        let mut refs: Vec<ChainRef> = plan.as_ref().map(setup::file_refs).unwrap_or_default();
        let mut account = Value::Null;
        if let Some(token) = &input.token {
            self.coinos_check(token, &input.url)?;
            let (records, skipped) = self.coinos_history(token, &input.url)?;
            refs.extend(setup::api_refs(&records));
            account = dict([
                ("read_only", Value::Bool(true)),
                ("rows", Value::from(records.len() as i64)),
                ("skipped", skipped.unwrap_or_else(|| dict::<&str>([]))),
            ]);
        }
        let counterparts = setup::unexplained(self.conn()?, &profile, refs)?;
        let labels = self.coinos_labels(&profile)?;
        let given = [input.token.is_some(), input.file.is_some(), true];
        let wallets = ROLES
            .iter()
            .zip(&labels)
            .zip(given)
            .filter(|(_, given)| *given)
            .map(|(((role, kind, _), label), _)| {
                let mut wallet = vec![
                    ("role", s(*role)),
                    ("kind", s(*kind)),
                    ("label", s(label.as_str())),
                ];
                if *role == "savings" {
                    wallet.push(("optional", Value::Bool(true)));
                }
                dict(wallet)
            })
            .collect();
        let file = match (&plan, &input.file) {
            (Some(plan), Some(path)) => {
                let mut summary = file_summary(plan);
                // The create carries it back and refuses an export that changed since.
                let token = file_import::file_preview_token(&profile, Format::CoinosV3, path)?;
                kassiber_envelope::set(&mut summary, "preview_token", s(token));
                summary
            }
            _ => Value::Null,
        };
        Ok(dict([
            ("account", account),
            ("file", file),
            ("wallets", Value::List(wallets)),
            ("counterparts", setup::counterparts(&counterparts)),
            ("prompts", prompts(plan.as_ref(), &counterparts)),
        ]))
    }

    fn coinos_create(&mut self, input: Inputs, args: &Value) -> Result<Value, AppError> {
        if input.token.is_none() && input.file.is_none() {
            return Err(need_source());
        }
        let (workspace, profile) = self.coinos_scope()?;
        // Everything is checked before the first write, and the export must
        // still be the one Check planned (docs/reference/coinos.md#desktop-setup).
        if let Some(file) = &input.file {
            let token = text(args, "preview_token")?.ok_or_else(|| {
                AppError::new(
                    "validation",
                    "preview_token is required with file: check the export first",
                )
            })?;
            file_import::check_file_preview(&profile, Format::CoinosV3, file, &token)?;
            file_import::coinosv3_plan(self.conn()?, &profile, file)?;
        }
        let savings = text(args, "savings_key")?
            .map(|key| setup::savings_config(self.conn()?, &profile, &key))
            .transpose()?;
        let sync = match get(args, "sync") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err(AppError::new("validation", "sync must be a boolean")),
        };
        let defaults = self.coinos_labels(&profile)?;
        let mut plan: Vec<(&str, &str, String)> = Vec::new();
        let given = [
            input.token.is_some(),
            input.file.is_some(),
            savings.is_some(),
        ];
        for (((role, kind, _), default), given) in ROLES.iter().zip(defaults).zip(given) {
            if !given {
                continue;
            }
            let label = match get(args, "labels").and_then(|labels| get(labels, role)) {
                None | Some(Value::Null) => default,
                Some(Value::Str(label)) => label
                    .as_str()
                    .map(|l| kassiber_pytext::strip(l).to_owned())
                    .filter(|l| !l.is_empty())
                    .ok_or_else(|| {
                        AppError::new("validation", format!("labels.{role} must not be empty"))
                    })?,
                Some(_) => {
                    return Err(AppError::new(
                        "validation",
                        format!("labels.{role} must be a string"),
                    ))
                }
            };
            if plan.iter().any(|(_, _, l)| l.eq_ignore_ascii_case(&label))
                || label_taken(self.conn()?, &profile, &label)?
            {
                return Err(AppError::new(
                    "conflict",
                    format!("A wallet named '{label}' already exists in this book"),
                )
                .with_hint("Choose another name for it.")
                .with_details(dict([("wallet", s(label.as_str())), ("role", s(*role))])));
            }
            plan.push((role, kind, label));
        }
        let backends = self.backends.clone();
        let mut created: Vec<(String, &str, String, &str)> = Vec::new();
        let mut account_wallet = None;
        for (role, kind, label) in &plan {
            let made = match *role {
                "coinos" => self
                    .exchange_service(
                        "ui.connections.exchange.create",
                        &dict([
                            ("exchange", s("coinos")),
                            ("label", s(label.as_str())),
                            ("api_key", s(input.token.as_deref().unwrap_or_default())),
                            ("url", s(input.url.as_str())),
                        ]),
                    )
                    .map(|reply| get(&reply, "wallet").cloned().unwrap_or(Value::Null)),
                _ => {
                    let config = match *role {
                        "savings" => savings.clone().unwrap_or_default(),
                        _ => serde_json::json!({
                            "source_format": "coinosv3_csv",
                            "source_file": input.file.as_deref().unwrap_or_default(),
                        }),
                    };
                    self.wallets(kassiber_wallets::Operation::Create {
                        workspace_id: workspace.clone(),
                        profile_id: profile.clone(),
                        label: label.clone(),
                        kind: (*kind).to_owned(),
                        account: None,
                        config,
                    })
                }
            };
            let made = made.and_then(|wallet| {
                let id = kassiber_envelope::py_str(get(&wallet, "id").unwrap_or(&Value::Null));
                if *role == "coinos" {
                    account_wallet = Some(id.clone());
                }
                created.push((id, *role, label.clone(), *kind));
                injected_failure(role)
            });
            if let Err(error) = made {
                // Leave no part of a setup that did not complete, and answer with
                // the step's own error even when the undo fails too.
                let undone = self.coinos_undo(&created);
                self.backends = backends;
                return Err(match undone {
                    Ok(()) => error,
                    Err(undo) => error.with_hint(format!(
                        "Kassiber could not remove the wallets this setup created ({}); delete them in Connections.",
                        undo.message
                    )),
                });
            }
        }
        let wallets = created
            .iter()
            .map(|(id, role, label, kind)| {
                dict([
                    ("id", s(id.as_str())),
                    ("role", s(*role)),
                    ("label", s(label.as_str())),
                    ("kind", s(*kind)),
                ])
            })
            .collect();
        // The file and Savings wallets import through their own refresh.
        let refresh = created
            .iter()
            .filter(|(_, role, _, _)| *role != "coinos")
            .map(|(_, _, label, _)| s(label.as_str()))
            .collect();
        let mut result = vec![
            ("wallets", Value::List(wallets)),
            ("refresh", Value::List(refresh)),
        ];
        if let (true, Some(wallet)) = (sync, account_wallet) {
            match self.exchange_service(
                "ui.connections.exchange.sync",
                &dict([("wallet", s(wallet))]),
            ) {
                Ok(sync) => result.push(("sync", sync)),
                Err(error) => result.push((
                    "sync_error",
                    get(&error.envelope(None), "error")
                        .cloned()
                        .unwrap_or(Value::Null),
                )),
            }
        }
        Ok(dict(result))
    }

    /// Removes the wallets (and the account's key) of a setup that failed.
    fn coinos_undo(&self, created: &[(String, &str, String, &str)]) -> Result<(), AppError> {
        let conn = self.conn()?;
        for (id, role, _, _) in created {
            if *role == "coinos" {
                let backend: Option<String> = conn
                    .query_row(
                        "SELECT json_extract(config_json,'$.backend') FROM wallets WHERE id=?",
                        [id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(|e| error(map_sqlite_error(e)))?
                    .flatten();
                if let Some(name) = backend {
                    conn.execute("DELETE FROM backends WHERE name=?", [&name])
                        .map_err(|e| error(map_sqlite_error(e)))?;
                }
            }
            conn.execute("DELETE FROM wallets WHERE id=?", [id])
                .map_err(|e| error(map_sqlite_error(e)))?;
        }
        Ok(())
    }
}

/// Test-harness only: fail the setup right after `role`'s wallet is written
/// (`KASSIBER_RUST_TEST_COINOS_FAIL_AFTER`), so a test can run the undo.
#[cfg(feature = "test-harness")]
fn injected_failure(role: &str) -> Result<(), AppError> {
    match std::env::var("KASSIBER_RUST_TEST_COINOS_FAIL_AFTER") {
        Ok(after) if after == role => Err(AppError::new(
            "internal_error",
            format!("injected failure after the {role} wallet"),
        )),
        _ => Ok(()),
    }
}

#[cfg(not(feature = "test-harness"))]
fn injected_failure(_role: &str) -> Result<(), AppError> {
    Ok(())
}

fn label_taken(conn: &Connection, profile: &str, label: &str) -> Result<bool, AppError> {
    conn.query_row(
        "SELECT 1 FROM wallets WHERE profile_id=? AND lower(label)=lower(?) LIMIT 1",
        [profile, label],
        |_| Ok(()),
    )
    .optional()
    .map(|found| found.is_some())
    .map_err(|e| error(map_sqlite_error(e)))
}

fn file_summary(plan: &CoinosV3Plan) -> Value {
    dict([
        ("rows", Value::from(plan.rows)),
        ("held", Value::from(plan.held)),
        ("savings_rows", Value::from(plan.savings)),
        ("skipped", plan.skipped.clone()),
    ])
}

/// What the plan asks of the user, by code; the desktop words each.
fn prompts(plan: Option<&CoinosV3Plan>, counterparts: &[ChainRef]) -> Value {
    let mut prompts = vec![dict([
        ("code", s("savings_key")),
        (
            "message",
            s("Add the Savings public key so Kassiber observes Savings itself, or skip it."),
        ),
    ])];
    if let Some(held) = plan.map(|p| p.held).filter(|n| *n > 0) {
        prompts.push(dict([
            ("code", s("held_rows")),
            (
                "message",
                s(format!(
                    "{held} row(s) the app lists as spent elsewhere are held for review."
                )),
            ),
        ]));
    }
    if !counterparts.is_empty() {
        prompts.push(dict([
            ("code", s("counterparts")),
            ("message", s(format!("{} on-chain or Liquid transaction(s) went to or came from a wallet Kassiber does not track: add it to see both sides.", counterparts.len()))),
        ]));
    }
    Value::List(prompts)
}
