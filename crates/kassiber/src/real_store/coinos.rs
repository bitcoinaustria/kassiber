//! The desktop's one Coinos setup (Rust only; docs/reference/coinos.md#desktop-setup).
//!
//! What the user pastes decides the source, deterministically: a read-only
//! token is the coinos.io account sync (`coinos`), a coinos v3 history export
//! the Spending import (`coinosv3`), a Savings key a descriptor wallet. The
//! main token is refused locally. `key_guide` and the file are local; only
//! `test`, a token `discover` and `create` with `sync` contact Coinos, each
//! for one explicit press under a consent minted for exactly that route.
use super::exchange_read::{Grant, Source, Step};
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
    pub(super) fn coinos_request(
        &mut self,
        operation: &str,
        args: &Value,
        expected: Option<&BookContext>,
    ) -> Result<Step, AppError> {
        let input = inputs(operation, args)?;
        match operation {
            "ui.connections.coinos.key_guide" => setup::key_guide(&input.url).map(Step::Ready),
            "ui.connections.coinos.test" => {
                let token = input.token.ok_or_else(need_source)?;
                let read = self.coinos_reader(&token, &input.url)?;
                Ok(Step::read(
                    Source::setup(self, expected)?,
                    Grant::default(),
                    move |grant| read.probe(&mut |route| grant.mint(route)),
                    |_, answer| answer,
                ))
            }
            "ui.connections.coinos.discover" => self.coinos_discover(input, expected),
            _ => self.coinos_create(input, args, expected),
        }
    }

    fn coinos_reader(&self, token: &str, url: &str) -> Result<desktop::Read, AppError> {
        let backend =
            serde_json::json!({"name": "coinos", "kind": "coinos", "url": url, "token": token});
        desktop::Read::new(
            self.conn()?,
            backend,
            &self.lightning_gate,
            crate::version::current(),
        )
    }

    /// Free default labels for the wallets this setup would create.
    fn coinos_labels(&self, profile: &str) -> Result<Vec<String>, AppError> {
        let conn = self.conn()?;
        let mut picked: Vec<String> = Vec::new();
        for (_, _, base) in ROLES {
            for label in
                std::iter::once(base.to_owned()).chain((2..).map(|n| format!("{base} {n}")))
            {
                if !picked.iter().any(|p| p.eq_ignore_ascii_case(&label))
                    && !label_taken(conn, profile, &label)?
                {
                    picked.push(label);
                    break;
                }
            }
        }
        Ok(picked)
    }

    fn coinos_discover(
        &mut self,
        input: Inputs,
        expected: Option<&BookContext>,
    ) -> Result<Step, AppError> {
        if input.token.is_none() && input.file.is_none() {
            return Err(need_source());
        }
        let (_, profile) = exchange_read::selected_scope(self.conn()?, expected)?;
        // The local parts first: a file Kassiber cannot read stops the plan
        // before Coinos is asked anything.
        let file = match input.file.as_deref() {
            Some(path) => {
                let token = file_import::file_preview_token(&profile, Format::CoinosV3, path)?;
                let plan = file_import::coinosv3_plan(self.conn()?, &profile, path)?;
                Some((plan, token))
            }
            None => None,
        };
        let Some(token) = input.token else {
            return self
                .coinos_choices(&profile, input.file, file, None)
                .map(Step::Ready);
        };
        let read = self.coinos_reader(&token, &input.url)?;
        let source = Source {
            profile: Some(profile.clone()),
            ..Source::default()
        };
        Ok(Step::read(
            source,
            Grant::default(),
            move |grant| {
                read.probe(&mut |route| grant.mint(route))?;
                read.history("ui.connections.coinos.discover", &mut |route| {
                    grant.mint(route)
                })
            },
            move |book, records| book.coinos_choices(&profile, input.file, file, Some(records?)),
        ))
    }

    fn coinos_choices(
        &self,
        profile: &str,
        path: Option<String>,
        file: Option<(CoinosV3Plan, String)>,
        history: Option<(Vec<Value>, Option<Value>)>,
    ) -> Result<Value, AppError> {
        let plan = file.as_ref().map(|(plan, _)| plan);
        let mut refs: Vec<ChainRef> = plan.map(setup::file_refs).unwrap_or_default();
        let given = [history.is_some(), path.is_some(), true];
        let mut account = Value::Null;
        if let Some((records, skipped)) = history {
            refs.extend(setup::api_refs(&records));
            account = dict([
                ("read_only", Value::Bool(true)),
                ("rows", Value::from(records.len() as i64)),
                ("skipped", skipped.unwrap_or_else(|| dict::<&str>([]))),
            ]);
        }
        let counterparts = setup::unexplained(self.conn()?, profile, refs)?;
        let labels = self.coinos_labels(profile)?;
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
        let file = match (&file, &path) {
            (Some((plan, token)), Some(path)) => {
                file_import::check_file_preview(profile, Format::CoinosV3, path, token)?;
                let mut summary = file_summary(plan);
                kassiber_envelope::set(&mut summary, "preview_token", s(token.as_str()));
                summary
            }
            _ => Value::Null,
        };
        Ok(dict([
            ("account", account),
            ("file", file),
            ("wallets", Value::List(wallets)),
            ("counterparts", setup::counterparts(&counterparts)),
            ("prompts", prompts(plan, &counterparts)),
        ]))
    }

    fn coinos_create(
        &mut self,
        input: Inputs,
        args: &Value,
        expected: Option<&BookContext>,
    ) -> Result<Step, AppError> {
        if input.token.is_none() && input.file.is_none() {
            return Err(need_source());
        }
        // One local transaction covers name and network checks, keys, hidden
        // bootstrap backends and every wallet. No network read holds the lock.
        let lock = kassiber_store::WriteLock::begin(self.conn()?, "coinos_setup")
            .map_err(|e| error(map_sqlite_error(e)))?;
        let (workspace, profile) = exchange_read::save_scope(&lock, expected)?;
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
                || label_taken(lock.conn(), &profile, &label)?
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
        let mut merged = None;
        let mut created = Vec::new();
        let mut account_wallet = None;
        for (role, kind, label) in &plan {
            let wallet = if *role == "coinos" {
                let (reply, config) = self.exchange_create_in_lock(
                    &lock,
                    &profile,
                    &dict([
                        ("exchange", s("coinos")),
                        ("label", s(label.as_str())),
                        ("api_key", s(input.token.as_deref().unwrap_or_default())),
                        ("url", s(input.url.as_str())),
                    ]),
                )?;
                merged = Some(config);
                get(&reply, "wallet").cloned().unwrap_or(Value::Null)
            } else {
                let config = match *role {
                    "savings" => savings.clone().unwrap_or_default(),
                    _ => serde_json::json!({
                        "source_format": "coinosv3_csv",
                        "source_file": input.file.as_deref().unwrap_or_default(),
                    }),
                };
                self.execute_wallet(kassiber_wallets::Operation::Create {
                    workspace_id: workspace.clone(),
                    profile_id: profile.clone(),
                    label: label.clone(),
                    kind: (*kind).to_owned(),
                    account: None,
                    config,
                })?
            };
            let id = kassiber_envelope::py_str(get(&wallet, "id").unwrap_or(&Value::Null));
            if *role == "coinos" {
                account_wallet = Some(id.clone());
            }
            created.push((id, *role, label.clone(), *kind));
            injected_failure(role)?;
        }
        lock.commit().map_err(|e| error(map_sqlite_error(e)))?;
        if let Some(config) = merged {
            self.backends = config;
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
            let step = self.exchange_sync_wallet(&profile, &wallet, None, None, false);
            return Step::after_save(self, step, move |_, answer, _| {
                match answer {
                    Ok(sync) => result.push(("sync", sync)),
                    Err(error) => result.push((
                        "sync_error",
                        get(&error.envelope(None), "error")
                            .cloned()
                            .unwrap_or(Value::Null),
                    )),
                }
                Ok(dict(result))
            });
        }
        Ok(Step::Ready(dict(result)))
    }
}

/// Test-harness only: fail the setup right after `role`'s wallet is written
/// (`KASSIBER_RUST_TEST_COINOS_FAIL_AFTER`), so a test can check the rollback.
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
