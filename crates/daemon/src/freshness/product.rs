use kassiber_envelope::{dict, get, s, truthy, type_name, AppError};
use kassiber_pyjson::{Key, Value};
use kassiber_wallets::freshness::{
    execution::Options,
    planning::{Request, Scope},
};

use crate::output::RequestId;

// A distinct kind also makes an older daemon refuse a checked sync, even
// if the desktop saw a newer daemon's handshake before a restart.
pub(crate) const CHECKED_SYNC: &str = "ui.wallets.sync_checked";

pub(crate) const RUN_KINDS: &[&str] = &[
    "ui.journals.process",
    "ui.wallets.sync",
    CHECKED_SYNC,
    "ui.freshness.run",
    "ui.workspace.freshness.run",
];
pub(crate) const CONTROL_KINDS: &[&str] = &[
    "ui.freshness.cancel",
    "ui.freshness.pause",
    "ui.freshness.resume",
];

pub(crate) struct Invocation {
    pub(crate) request: Request,
    pub(crate) options: Options,
}

fn fallback() -> AppError {
    AppError::new(
        "native_fallback_required",
        "Freshness invocation requires the reference implementation",
    )
}

fn valid_id(id: &RequestId) -> bool {
    matches!(id, RequestId::Value(Value::Str(value)) if value.as_str().is_some_and(|v| !v.is_empty()))
}

pub(crate) fn args<'a>(
    kind: &str,
    value: Option<&'a Value>,
    empty: &'a Value,
) -> Result<&'a Value, AppError> {
    match value {
        None | Some(Value::Null) => Ok(empty),
        Some(value @ Value::Dict(_)) => Ok(value),
        Some(value) => Err(AppError::new(
            "validation",
            if kind == "ui.wallets.sync" {
                "ui.wallets.sync args must be an object"
            } else {
                "daemon args must be an object"
            },
        )
        .with_details(dict([("type", s(type_name(value)))]))),
    }
}

fn boolean(args: &Value, key: &str, kind: &str, details: bool) -> Result<Option<bool>, AppError> {
    match get(args, key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(value) => {
            let error = AppError::new("validation", format!("{kind} {key} must be a boolean"));
            Err(if details {
                error.with_details(dict([("type", s(type_name(value)))]))
            } else {
                error
            })
        }
    }
}

pub(crate) fn parse(kind: &str, args: &Value, id: &RequestId) -> Result<Invocation, AppError> {
    if kind == "ui.journals.process" {
        // Only `auto_pair` may be turned off: the Review screen recalculates
        // after the owner's own decisions and must not pair anything else.
        let mut auto_pair = true;
        if let Value::Dict(pairs) = args {
            let mut unknown = pairs
                .iter()
                .filter_map(|(key, _)| match key {
                    Key::Str(value) if !value.is("auto_pair") && !value.is("automatic") => {
                        Some(value.clone())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            let flag = get(args, "auto_pair");
            if let Some(automatic) = get(args, "automatic") {
                if automatic != &Value::Bool(true) || flag != Some(&Value::Bool(false)) {
                    return Err(AppError::new(
                        "validation",
                        "Automatic journal processing requires automatic=true and auto_pair=false",
                    ));
                }
            }
            if !unknown.is_empty() || flag.is_some_and(|flag| !matches!(flag, Value::Bool(_))) {
                unknown.sort();
                return Err(AppError::new(
                    "validation",
                    "ui.journals.process accepts only a boolean auto_pair",
                )
                .with_details(dict([(
                    "unknown",
                    Value::List(unknown.into_iter().map(Value::Str).collect()),
                )])));
            }
            auto_pair = !matches!(flag, Some(Value::Bool(false)));
        }
        if !valid_id(id) {
            return Err(fallback());
        }
        return Ok(Invocation {
            request: Request {
                scope: Scope::ActiveProfile,
                wallet: None,
                rates: Some(false),
                journals: Some(true),
                force_full: false,
                auto_pair,
                wallets_sync: false,
            },
            options: Options {
                run: true,
                limit: None,
            },
        });
    }
    let wallets = matches!(kind, "ui.wallets.sync" | CHECKED_SYNC);
    let workspace = kind == "ui.workspace.freshness.run";
    if !wallets {
        let allowed: &[&str] = if workspace {
            &["workspace_id", "rates", "journals", "run", "limit"]
        } else {
            &[
                "wallet",
                "all",
                "rates",
                "journals",
                "auto_pair",
                "run",
                "limit",
                "force_full",
            ]
        };
        let Value::Dict(pairs) = args else {
            return Err(fallback());
        };
        let mut unknown = pairs
            .iter()
            .filter_map(|(key, _)| match key {
                Key::Str(key) if !allowed.iter().any(|allowed| key.as_str() == Some(allowed)) => {
                    Some(key.clone())
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        unknown.sort();
        if !unknown.is_empty() {
            return Err(AppError::new(
                "validation",
                format!("{kind} received unsupported arguments"),
            )
            .with_details(dict([(
                "unknown",
                Value::List(unknown.into_iter().map(Value::Str).collect()),
            )])));
        }
    }
    let scope = if workspace {
        let Some(Value::Str(value)) = get(args, "workspace_id") else {
            return Err(AppError::new(
                "validation",
                "ui.workspace.freshness.run requires args.workspace_id",
            ));
        };
        if kassiber_pytext::strip_py(value)
            .code_points()
            .next()
            .is_none()
        {
            return Err(AppError::new(
                "validation",
                "ui.workspace.freshness.run requires args.workspace_id",
            ));
        }
        Scope::Workspace(value.as_str().ok_or_else(fallback)?.to_owned())
    } else {
        Scope::ActiveProfile
    };
    let wallet = if workspace {
        None
    } else {
        match get(args, "wallet") {
            None | Some(Value::Null) => None,
            Some(Value::Str(value))
                if kassiber_pytext::strip_py(value)
                    .code_points()
                    .next()
                    .is_some() =>
            {
                Some(kassiber_pytext::strip(value.as_str().ok_or_else(fallback)?).to_owned())
            }
            Some(value) => {
                let error = AppError::new(
                    "validation",
                    format!("{kind} wallet must be a non-empty string"),
                );
                return Err(if wallets {
                    error.with_details(dict([("type", s(type_name(value)))]))
                } else {
                    error
                });
            }
        }
    };
    let all = if wallets {
        boolean(args, "all", kind, true)?.unwrap_or(wallet.is_none())
    } else {
        get(args, "all").map_or(wallet.is_none(), truthy)
    };
    if wallets && all && wallet.is_some() {
        return Err(AppError::new(
            "validation",
            "ui.wallets.sync wallet and all are mutually exclusive",
        ));
    }
    if !workspace && !wallets {
        boolean(args, "auto_pair", kind, false)?;
    }
    let force_full = if workspace {
        false
    } else {
        boolean(args, "force_full", kind, wallets)?.unwrap_or(false)
    };
    if kind == CHECKED_SYNC {
        if wallet.is_none() || get(args, "expected_wallet_id").is_none() {
            return Err(AppError::new(
                "validation",
                "Checked sync requires a wallet and its expected ID",
            ));
        }
        if boolean(args, "process_journals", kind, true)?.is_none() {
            return Err(AppError::new(
                "validation",
                "Checked sync requires an explicit journal choice",
            ));
        }
    } else if wallets {
        boolean(args, "process_journals", kind, true)?;
    }
    if !valid_id(id) {
        return Err(fallback());
    }
    if !workspace && !all && wallet.is_none() {
        return Err(fallback());
    }
    let limit = if wallets {
        None
    } else {
        match get(args, "limit").filter(|value| truthy(value)) {
            None => None,
            Some(Value::Int(value)) => Some(i64::try_from(value.clone()).map_err(|_| fallback())?),
            Some(Value::Bool(value)) => Some(i64::from(*value)),
            Some(_) => return Err(fallback()),
        }
    };
    Ok(Invocation {
        request: Request {
            scope,
            wallet: if all { None } else { wallet },
            rates: if wallets {
                Some(false)
            } else {
                get(args, "rates")
                    .filter(|v| !matches!(v, Value::Null))
                    .map(truthy)
            },
            journals: get(
                args,
                if wallets {
                    "process_journals"
                } else {
                    "journals"
                },
            )
            .filter(|v| !matches!(v, Value::Null))
            .map(truthy),
            force_full,
            auto_pair: wallets || get(args, "auto_pair").is_some_and(truthy),
            wallets_sync: wallets,
        },
        options: Options {
            run: wallets || get(args, "run").is_none_or(truthy),
            limit,
        },
    })
}

#[cfg(feature = "test-kinds")]
pub(crate) fn supported(
    daemon: &mut crate::Daemon,
    kind: &str,
    raw_args: Option<&Value>,
    id: &RequestId,
) -> Result<bool, AppError> {
    if daemon.freshness_requests.running() {
        return Err(super::busy());
    }
    if !valid_id(id) {
        return Ok(false);
    }
    let mut selected_args = raw_args.cloned();
    if let Some(Value::Dict(pairs)) = selected_args.as_mut() {
        pairs.retain(|(key, _)| *key != Key::from("expected_scope"));
    }
    let empty = dict::<&str>([]);
    let parsed = args(kind, selected_args.as_ref(), &empty).and_then(|args| parse(kind, args, id));
    if parsed
        .as_ref()
        .is_err_and(|error| error.code == "native_fallback_required")
    {
        return Ok(false);
    }
    if daemon.book.is_none() {
        return Ok(false);
    }
    // Desktop processing resolves an incomplete context like Python's plain
    // fallback and needs no source plan, so every open book is native.
    if kind == "ui.journals.process" {
        return Ok(true);
    }
    if kind != "ui.workspace.freshness.run" {
        let context = daemon.book_mut()?.context()?;
        if context.workspace_id.is_empty() || context.profile_id.is_empty() {
            return Ok(false);
        }
    }
    if let Some(value) = raw_args.filter(|value| get(value, "expected_scope").is_some()) {
        if !matches!(daemon.check_expected_scope(Some(value), id), Ok(None)) {
            return Ok(true);
        }
    }
    let invocation = match parsed {
        Ok(invocation) => invocation,
        Err(error) => return Ok(error.code != "native_fallback_required"),
    };
    match daemon.book_mut()?.freshness_plan(&invocation.request) {
        Ok(plan) => {
            if invocation.request.wallets_sync && !plan.supports_wallets_sync() {
                return Ok(false);
            }
            Ok(true)
        }
        Err(_) => Ok(false),
    }
}

pub(crate) fn handle(
    daemon: &mut crate::Daemon,
    kind: &str,
    raw_args: Option<&Value>,
    id: &RequestId,
) -> crate::Handled {
    if let Some(locked) = daemon.open_lazily(id)? {
        return Ok((Some(locked), false));
    }
    let mut selected_args = raw_args.cloned();
    if let Some(value) = selected_args
        .as_mut()
        .filter(|value| get(value, "expected_scope").is_some())
    {
        if let Some(locked) = daemon.check_expected_scope(Some(value), id)? {
            return Ok((Some(locked), false));
        }
        if let Value::Dict(pairs) = value {
            pairs.retain(|(key, _)| *key != Key::from("expected_scope"));
        }
    }
    let raw_args = selected_args.as_ref();
    let empty = dict::<&str>([]);
    let args = if kind == "ui.journals.process" {
        match raw_args {
            None | Some(Value::Null) => &empty,
            Some(value @ Value::Dict(_)) => value,
            Some(value) => {
                return Err(AppError::new(
                    "validation",
                    "ui.journals.process accepts only a boolean auto_pair",
                )
                .with_details(dict([("type", s(type_name(value)))]))
                .into())
            }
        }
    } else {
        args(kind, raw_args, &empty)?
    };
    if CONTROL_KINDS.contains(&kind) {
        if kind == "ui.freshness.cancel"
            && get(args, "target_request_id").is_some_and(|v| !matches!(v, Value::Null))
        {
            daemon.reap_freshness(false)?;
            let mut value = daemon.freshness_requests.control(args, false)?;
            let has_job_id = get(args, "job_id").is_some_and(|v| match v {
                Value::Str(text) => text
                    .as_str()
                    .is_some_and(|s| !kassiber_pytext::strip(s).is_empty()),
                _ => false,
            });
            if has_job_id {
                if let Ok(job_value) = daemon.book_mut()?.freshness_control("cancel", args) {
                    if let Value::Dict(pairs) = &mut value {
                        pairs.push((Key::from("job"), job_value));
                    }
                }
            }
            return Ok((
                Some(crate::output::with_request_id(
                    kassiber_envelope::success(kind, value),
                    id,
                )),
                false,
            ));
        }
        let value = daemon
            .book_mut()?
            .freshness_control(kind.rsplit('.').next().unwrap_or(""), args)?;
        return Ok((
            Some(crate::output::with_request_id(
                kassiber_envelope::success(kind, value),
                id,
            )),
            false,
        ));
    }
    let invocation = parse(kind, args, id)?;
    if invocation.request.wallets_sync {
        let context = daemon.book_mut()?.context()?;
        if context.workspace_id.is_empty() || context.profile_id.is_empty() {
            return Ok((
                Some(crate::output::with_request_id(
                    kassiber_envelope::success(kind, dict([("results", Value::List(vec![]))])),
                    id,
                )),
                false,
            ));
        }
    }
    // Forward only the wallet identity check and the Pro watch binding, never
    // test-only worker controls.
    let wallet_guard;
    let execution_args = match kind {
        "ui.journals.process" => args,
        "ui.wallets.sync" | CHECKED_SYNC => {
            // Only the daemon's own wallet watch binds an automatic refresh.
            let keys: &[&str] = if kind == CHECKED_SYNC {
                &["expected_wallet_id"]
            } else {
                &["expected_wallet_id", "watch_binding"]
            };
            wallet_guard = dict(
                keys.iter()
                    .filter_map(|key| Some((*key, get(args, key)?.clone()))),
            );
            &wallet_guard
        }
        _ => &empty,
    };
    daemon.start_freshness(
        kind,
        id,
        &invocation.request,
        invocation.options,
        execution_args,
    )?;
    Ok((None, false))
}
