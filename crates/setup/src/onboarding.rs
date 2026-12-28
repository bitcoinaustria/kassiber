//! `ui.onboarding.complete`: a book set, its book and, on a fresh
//! installation, the backend policy in one transaction. On an installation
//! that already holds books the backends, default and policy stay as they
//! are; a custom backend is only added. Choosing bundled presets configures
//! them; it never grants consent to contact them.
use super::*;

const BITCOIN_PRESETS: [&str; 2] = ["mempool", "fulcrum"];
const LIQUID_PRESETS: [&str; 2] = ["liquid", "liquid-blockstream"];
/// The kinds a public server chosen in built-in setup may have.
const PUBLIC_KINDS: [&str; 2] = ["electrum", "esplora"];

/// `_optional_string_arg(args, key)`.
fn optional_string(args: &Value, key: &str) -> Result<Option<String>> {
    match get(args, key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Str(text)) => {
            let stripped = kassiber_pytext::strip_py(text);
            Ok((stripped.code_points().next().is_some()).then(|| py_str(&Value::Str(stripped))))
        }
        Some(_) => Err(AppError::new(
            "validation",
            format!("{key} must be a string"),
        )),
    }
}

fn save_tombstones(conn: &Connection, names: &BTreeSet<String>) -> Result<()> {
    let encoded = kassiber_pyjson::dumps(
        &Value::List(names.iter().map(s).collect()),
        &Default::default(),
    )
    .map_err(|e| AppError::new("internal_error", e.to_string()))?;
    set_setting(conn, "bootstrap_backend_tombstones", &encoded)
}

fn clear_defaults(conn: &Connection, removed: &[&str]) -> Result<()> {
    for key in ["default_backend", "bootstrap_default_backend"] {
        if setting(conn, key)?.is_some_and(|v| removed.contains(&v.as_str())) {
            conn.execute("DELETE FROM settings WHERE key = ?", [key])
                .map_err(sql_error)?;
        }
    }
    Ok(())
}

impl Config {
    /// `_onboarding_complete_payload(ctx, args)`. The runtime configuration
    /// changes only when the transaction commits.
    pub fn onboard(
        &mut self,
        conn: &Connection,
        args: &Value,
        sources: &dyn Sources,
    ) -> Result<Value> {
        let Some(workspace_label) = optional_string(args, "workspace_label")? else {
            return Err(AppError::new("validation", "Books set name is required.")
                .with_hint("Enter a books set name."));
        };
        let Some(profile_label) = optional_string(args, "profile_label")? else {
            return Err(AppError::new("validation", "Book name is required.")
                .with_hint("Enter a book name."));
        };
        crate::profile_desktop::check_book_name(&profile_label)?;
        let tax_country = optional_string(args, "tax_country")?
            .unwrap_or_else(|| kassiber_tax_countries::DEFAULT_CODE.into());
        let fiat = optional_string(args, "fiat_currency")?.unwrap_or_else(|| "EUR".into());
        let gains = optional_string(args, "gains_algorithm")?;
        let days = match get(args, "tax_long_term_days") {
            None => kassiber_pyjson::BigInt::from(365),
            Some(raw) => {
                let invalid =
                    || AppError::new("validation", "tax_long_term_days must be an integer");
                match raw {
                    Value::Int(n) => n.clone(),
                    Value::Bool(b) => u8::from(*b).into(),
                    Value::Float(f) if f.is_nan() => return Err(invalid()),
                    // OverflowError escapes Python's (TypeError, ValueError).
                    Value::Float(f) if f.is_infinite() => {
                        return Err(AppError::new(
                            "internal_error",
                            "cannot convert float infinity to integer",
                        ))
                    }
                    Value::Float(f) => {
                        format!("{:.0}", f.trunc()).parse().map_err(|_| invalid())?
                    }
                    Value::Str(text) => {
                        kassiber_pytext::parse_int(text.as_str().unwrap_or_default())
                            .map_err(|_| invalid())?
                    }
                    _ => return Err(invalid()),
                }
            }
        };
        let backend_args = get(args, "backend").filter(|v| **v != Value::Null);
        let requested = optional_string(args, "backend_setup_mode")?;
        let mode = requested.clone().unwrap_or_else(|| {
            if backend_args.is_some() {
                "custom"
            } else {
                "default"
            }
            .into()
        });
        if !["default", "custom", "skip"].contains(&mode.as_str()) {
            return Err(AppError::new(
                "validation",
                "backend_setup_mode must be default, custom, or skip",
            ));
        }
        // Built-in setup may name one public Bitcoin server in place of the
        // bundled pair; offline setup never takes one.
        if requested.is_some()
            && ((mode == "custom" && backend_args.is_none())
                || (mode == "skip" && backend_args.is_some()))
        {
            return Err(AppError::new(
                "validation",
                "Custom backend setup requires one backend; other modes must not include one",
            ));
        }
        let include_liquid = match get(args, "include_liquid_backends") {
            None => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => {
                return Err(AppError::new(
                    "validation",
                    "include_liquid_backends must be a boolean",
                ))
            }
        };
        let (mut name, mut kind, mut url) = (None, None, None);
        if let Some(backend) = backend_args {
            if !matches!(backend, Value::Dict(_)) {
                return Err(AppError::new("validation", "backend must be an object"));
            }
            name = optional_string(backend, "name")?;
            kind = optional_string(backend, "kind")?;
            url = optional_string(backend, "url")?;
            if name.is_some() || kind.is_some() || url.is_some() {
                let (Some(_), Some(k), Some(_)) = (&name, &kind, &url) else {
                    return Err(AppError::new(
                        "validation",
                        "backend requires name, kind, and url",
                    ));
                };
                if !KINDS.contains(&kassiber_pytext::lower(k).as_str()) {
                    let mut kinds = KINDS.to_vec();
                    kinds.sort_unstable();
                    return Err(AppError::new(
                        "validation",
                        format!("Unsupported backend kind '{k}'"),
                    )
                    .with_hint(format!("Choose one of: {}", kinds.join(", "))));
                }
            }
        }
        let complete = name.is_some() && kind.is_some() && url.is_some();
        if mode == "custom" && !complete {
            return Err(AppError::new(
                "validation",
                "Custom backend setup requires name, kind, and url",
            ));
        }
        // The public server a built-in setup chose instead of the bundled pair.
        let chosen = mode == "default" && backend_args.is_some();
        if chosen {
            let backend = backend_args.unwrap();
            let chain = optional_string(backend, "chain")?;
            let public_kind = kind
                .as_deref()
                .is_some_and(|k| PUBLIC_KINDS.contains(&kassiber_pytext::lower(k).as_str()));
            // A built-in name would be recorded as removed with the pair it replaces.
            let builtin_name = name.as_deref().is_some_and(|n| {
                BUILTINS.contains(&kassiber_pytext::lower(kassiber_pytext::strip(n)).as_str())
            });
            if !complete
                || !public_kind
                || builtin_name
                || chain.is_some_and(|c| kassiber_pytext::lower(&c) != "bitcoin")
            {
                return Err(AppError::new(
                    "validation",
                    "Built-in backend setup takes one Bitcoin Electrum or Esplora server",
                )
                .with_hint("Choose a public Bitcoin server, or use custom backend setup."));
            }
        }
        let mut pending = self.clone();
        conn.execute_batch("BEGIN IMMEDIATE").map_err(sql_error)?;
        let staged = (|| -> Result<(bool, Value, Value, Value, Value)> {
            // Read under the write lock: whether this installation already holds books decides
            // whether its backend policy is set here or kept.
            let existing = conn
                .query_row("SELECT 1 FROM workspaces LIMIT 1", [], |_| Ok(()))
                .optional()
                .map_err(sql_error)?
                .is_some();
            // A second books set can share the same managed node. A matching
            // display name alone never authorizes reuse of a saved server.
            let mut reused = None;
            let name_conflict = |n: &str| -> Result<AppError> {
                let conflict = AppError::new("conflict", format!("Backend '{n}' already exists"))
                    .with_hint("Choose a different backend name.");
                if !kind
                    .as_deref()
                    .is_some_and(|k| k.eq_ignore_ascii_case("bitcoinrpc"))
                {
                    return Ok(conflict);
                }
                let mut used = names(conn)?;
                used.extend(tombstones(conn)?);
                used.extend(self.runtime.keys().cloned());
                used.extend(self.env_fields.keys().cloned());
                let suggestion = (2..)
                    .map(|i| format!("{n}-{i}"))
                    .find(|candidate| !used.contains(&kassiber_pytext::lower(candidate)))
                    .unwrap();
                Ok(conflict.with_details(dict([
                    ("field", s("backend_name")),
                    ("suggestion", s(suggestion)),
                ])))
            };
            if let Some(n) = name.as_deref().filter(|_| !(existing && mode == "default")) {
                let lowered = kassiber_pytext::lower(kassiber_pytext::strip(n));
                desktop::check_core_name(self, n, kind.as_deref().unwrap_or_default())?;
                if conn
                    .query_row("SELECT 1 FROM backends WHERE name = ?", [&lowered], |_| {
                        Ok(())
                    })
                    .optional()
                    .map_err(sql_error)?
                    .is_some()
                {
                    if let Some(args) = backend_args.filter(|args| {
                        existing
                            && mode == "custom"
                            && n == "kassiber-core"
                            && get(args, "credential_ref")
                                == Some(&s(crate::core_credentials::MANAGED_REF))
                            && !self.runtime.contains_key(n)
                            && !self.env_fields.contains_key(n)
                    }) {
                        let requested = custom_args(args, &name, &kind, &url)?;
                        let saved = db_backend(conn, n, "Check the local node in Settings.")?;
                        if !tombstones(conn)?.contains(n)
                            && ["kind", "url", "chain", "network"]
                                .iter()
                                .all(|k| get(&saved, k) == get(&requested, k))
                            && get(&saved, "cookiefile")
                                == get(value(&requested, "config"), "cookiefile")
                            && [
                                "tor_proxy",
                                "proxy",
                                "username",
                                "password",
                                "auth_header",
                                "token",
                            ]
                            .iter()
                            .all(|k| !truthy(value(&saved, k)))
                        {
                            reused = Some(output::redact(&saved)?);
                        }
                    }
                    if reused.is_none() {
                        return Err(name_conflict(n)?);
                    }
                }
            }
            let workspace = crate::workspaces::create(conn, &s(workspace_label.as_str()), sources)
                .map_err(|e| {
                    if existing && e.code == "conflict" {
                        AppError::new(
                            "conflict",
                            format!("A books set named '{workspace_label}' already exists."),
                        )
                        .with_hint("Enter a different books set name.")
                        // Which field is taken: backend conflicts share the code.
                        .with_details(dict([("field", s("workspace_label"))]))
                    } else {
                        e
                    }
                })?;
            let mut profile_args = vec![
                ("workspace", get(&workspace, "id").cloned().unwrap()),
                ("label", s(profile_label.as_str())),
                ("fiat_currency", s(fiat.as_str())),
                ("tax_country", s(tax_country.as_str())),
                ("tax_long_term_days", Value::Int(days.clone())),
            ];
            profile_args.push(("gains_algorithm", gains.as_deref().map_or(Value::Null, s)));
            let profile = crate::profiles::create(conn, &dict(profile_args), sources)?;
            if existing {
                // A further books set leaves the installation's backends, default and policy
                // as they are; a custom backend is added beside them.
                let backend = match (reused, backend_args, &name) {
                    (Some(saved), _, _) => saved,
                    // A server chosen in built-in setup is a policy choice, which this
                    // installation keeps; a custom one is added.
                    (None, Some(backend_args), Some(n)) if complete && mode == "custom" => {
                        // A preset, an environment server or a removed one keeps its name:
                        // taking it would change what that name resolves to, or restore it.
                        // Lowered as `create` and the runtime configuration lower names.
                        let lowered = kassiber_pytext::strip(n).to_lowercase();
                        if self.runtime.contains_key(&lowered)
                            || tombstones(conn)?.contains(&lowered)
                        {
                            return Err(name_conflict(n)?);
                        }
                        // Creating a server names it the default of a manual folder without
                        // one; the folder's default, or its absence, stays.
                        let default = setting(conn, "default_backend")?;
                        let created = create(
                            conn,
                            &custom_args(backend_args, &name, &kind, &url)?,
                            sources,
                        )?;
                        match default {
                            Some(v) => set_setting(conn, "default_backend", &v)?,
                            None => {
                                conn.execute(
                                    "DELETE FROM settings WHERE key = ?",
                                    ["default_backend"],
                                )
                                .map_err(sql_error)?;
                            }
                        }
                        output::redact(&created)?
                    }
                    _ => Value::Null,
                };
                pending.merge(conn)?;
                let default = if pending.default_backend.is_empty() {
                    Value::Null
                } else {
                    s(pending.default_backend.as_str())
                };
                return Ok((true, workspace, profile, backend, default));
            }
            // `set_backend_bootstrap_mode(conn, mode)`.
            set_setting(
                conn,
                "backend_bootstrap_mode",
                if mode == "default" {
                    "public"
                } else {
                    "manual"
                },
            )?;
            if mode != "default" {
                let mut removed = tombstones(conn)?;
                removed.extend(BUILTINS.iter().map(|n| (*n).to_owned()));
                save_tombstones(conn, &removed)?;
                conn.execute(
                    "DELETE FROM settings WHERE key IN (?, ?)",
                    ["default_backend", "bootstrap_default_backend"],
                )
                .map_err(sql_error)?;
            } else {
                let restore = |conn: &Connection, names: &[&str]| -> Result<()> {
                    let removed = tombstones(conn)?;
                    if names.iter().any(|n| removed.contains(*n)) {
                        let kept = removed
                            .into_iter()
                            .filter(|n| !names.contains(&n.as_str()))
                            .collect();
                        save_tombstones(conn, &kept)?;
                    }
                    Ok(())
                };
                if chosen {
                    // The chosen server replaces the bundled Bitcoin pair.
                    let mut removed = tombstones(conn)?;
                    removed.extend(BITCOIN_PRESETS.iter().map(|n| (*n).to_owned()));
                    save_tombstones(conn, &removed)?;
                    clear_defaults(conn, &BITCOIN_PRESETS)?;
                } else {
                    restore(conn, &BITCOIN_PRESETS)?;
                }
                if include_liquid {
                    restore(conn, &LIQUID_PRESETS)?;
                } else {
                    // `omit_unused_bootstrap_presets`: keep referenced and
                    // environment-defined presets.
                    let mut omitted = Vec::new();
                    for preset in LIQUID_PRESETS {
                        let referenced = !matches!(wallet_refs(conn, preset)?, Value::List(ref v) if v.is_empty());
                        let environment = pending.dotenv.contains(preset)
                            || pending
                                .env_fields
                                .get(preset)
                                .is_some_and(|f| !f.is_empty());
                        if !referenced && !environment {
                            omitted.push(preset);
                        }
                    }
                    if !omitted.is_empty() {
                        let mut removed = tombstones(conn)?;
                        removed.extend(omitted.iter().map(|n| (*n).to_owned()));
                        save_tombstones(conn, &removed)?;
                        clear_defaults(conn, &omitted)?;
                    }
                    if omitted.contains(&pending.default_backend.as_str()) {
                        pending.default_backend = pending.bootstrap_default().to_owned();
                    }
                }
            }
            let mut backend = Value::Null;
            let default;
            if let (Some(backend_args), true) = (backend_args, complete) {
                let create_args = custom_args(backend_args, &name, &kind, &url)?;
                backend = output::redact(&create(conn, &create_args, sources)?)?;
                pending.merge(conn)?;
                let chosen = set_default(
                    conn,
                    &dict([("name", s(name.clone().unwrap()))]),
                    &mut pending,
                )?;
                default = get(&chosen, "default_backend")
                    .cloned()
                    .unwrap_or(Value::Null);
            } else {
                pending.merge(conn)?;
                default = if pending.default_backend.is_empty() {
                    Value::Null
                } else {
                    s(pending.default_backend.as_str())
                };
            }
            Ok((false, workspace, profile, backend, default))
        })();
        let (existing, workspace, profile, backend, default) = match staged {
            Ok(staged) => {
                conn.execute_batch("COMMIT").map_err(sql_error)?;
                staged
            }
            Err(error) => {
                let _ = conn.execute_batch("ROLLBACK");
                return Err(error);
            }
        };
        *self = pending;
        let profiles = crate::profile_snapshot::snapshot(conn, sources)?;
        Ok(dict([
            (
                "workspace",
                dict([
                    ("id", val(&workspace, "id")),
                    ("name", val(&workspace, "label")),
                ]),
            ),
            (
                "profile",
                dict([
                    ("id", val(&profile, "id")),
                    ("name", val(&profile, "label")),
                ]),
            ),
            (
                "defaults",
                dict([
                    ("fiat_currency", val(&profile, "fiat_currency")),
                    ("tax_country", val(&profile, "tax_country")),
                    (
                        "tax_long_term_days",
                        super::profiles::effective_long_term_days(&profile),
                    ),
                    ("gains_algorithm", val(&profile, "gains_algorithm")),
                ]),
            ),
            ("backend", backend),
            ("default_backend", default),
            ("backend_setup_mode", s(mode.as_str())),
            (
                "include_liquid_backends",
                Value::Bool(mode == "default" && include_liquid && !existing),
            ),
            ("existing_installation", Value::Bool(existing)),
            ("profiles", profiles),
        ]))
    }
}

/// `backends create`'s args for the custom backend onboarding validated.
fn custom_args(
    backend_args: &Value,
    name: &Option<String>,
    kind: &Option<String>,
    url: &Option<String>,
) -> Result<Value> {
    let mut config = Vec::new();
    if let Some(certificate) = optional_string(backend_args, "certificate")? {
        config.push(("certificate", s(certificate)));
    }
    if let Some(insecure) = get(backend_args, "insecure").filter(|v| **v != Value::Null) {
        config.push(("insecure", Value::Bool(truthy(insecure))));
    }
    let reference = optional_string(backend_args, "credential_ref")?;
    // Missing auth is supported for older desktops. Once the form supplies
    // a login, never silently save incomplete credentials or two modes.
    if ["cookiefile", "username", "password"]
        .iter()
        .any(|k| optional(backend_args, k).is_some())
    {
        let invalid = || {
            AppError::new(
                "validation",
                "Choose a Bitcoin Core cookie file, a username and password, or a detected login.",
            )
        };
        if kind.as_deref() != Some("bitcoinrpc")
            || optional_string(backend_args, "chain")?.as_deref() != Some("bitcoin")
            || reference.is_some()
        {
            return Err(invalid());
        }
        match (
            optional_string(backend_args, "cookiefile")?,
            optional_string(backend_args, "username")?,
            optional_string(backend_args, "password")?,
        ) {
            (Some(path), None, None) => {
                desktop::cookie_policy(
                    "bitcoinrpc",
                    url.as_deref().unwrap_or_default(),
                    backend_args,
                )?;
                config.push(("cookiefile", s(path)));
            }
            (None, Some(username), Some(password)) => {
                config.extend([("username", s(username)), ("password", s(password))]);
            }
            _ => return Err(invalid()),
        }
    }
    let optional = |key: &str| -> Result<Value> {
        Ok(optional_string(backend_args, key)?.map_or(Value::Null, s))
    };
    let mut create_args = dict([
        ("name", s(name.clone().unwrap_or_default())),
        ("kind", s(kind.clone().unwrap_or_default())),
        ("url", s(url.clone().unwrap_or_default())),
        ("chain", optional("chain")?),
        ("network", optional("network")?),
        ("tor_proxy", optional("tor_proxy")?),
        (
            "config",
            if config.is_empty() {
                Value::Null
            } else {
                dict(config)
            },
        ),
        ("notes", optional("notes")?),
    ]);
    if let Some(reference) = reference {
        desktop::bind_detected(&mut create_args, backend_args, &reference)?;
    }
    Ok(create_args)
}

fn val(row: &Value, key: &str) -> Value {
    get(row, key).cloned().unwrap_or(Value::Null)
}
