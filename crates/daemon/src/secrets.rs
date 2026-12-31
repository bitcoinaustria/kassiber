//! Desktop encryption lifecycle; secret values use the dedicated store seam.
use crate::output::{with_request_id, RequestId};
use crate::{error_envelope, locked_envelope, Daemon, Handled};
use kassiber_envelope::{dict, get, s, success, type_name, AppError};
use kassiber_pyjson::Value;
use kassiber_runtime::store::Secret;

use kassiber_secrets::security_key as key;
use std::time::{Duration, Instant};

pub(super) struct PendingKey {
    plan: key::manager::Plan,
    id: String,
    scope: (String, String),
    current: Secret,
    root: String,
    created: Instant,
}

pub(super) fn protected(daemon: &Daemon) -> bool {
    daemon
        .unlocked_passphrase
        .as_ref()
        .is_some_and(|s| key::protected(s.expose()))
}

pub(super) fn mark_challenge(record: &mut Value, root: &str) {
    if key::configured(root.as_ref()) {
        if let Some(mut data) = get(record, "data").cloned() {
            kassiber_envelope::set(&mut data, "security_key", Value::Bool(true));
            kassiber_envelope::set(record, "data", data);
        }
    }
}

fn field<'a>(args: &'a Value, name: &str) -> Option<&'a str> {
    match get(args, name)? {
        Value::Str(s) => s.as_str().filter(|s| !s.is_empty()),
        _ => None,
    }
}

fn verification(auth: &Value) -> Result<Option<key::Verification<'_>>, AppError> {
    let methods = ["pin_secret", "windows_security", "recovery_secret"];
    if methods
        .iter()
        .filter(|name| get(auth, name).is_some())
        .count()
        > 1
        || ["pin_secret", "recovery_secret"]
            .iter()
            .any(|name| get(auth, name).is_some() && field(auth, name).is_none())
    {
        return Err(missing());
    }
    let pin = field(auth, "pin_secret");
    let system = get(auth, "windows_security");
    #[cfg(windows)]
    if system == Some(&Value::Bool(true)) && get(auth, "pin_secret").is_none() {
        return Ok(Some(key::Verification::windows()));
    }
    if system.is_some() || (cfg!(windows) && pin.is_some()) {
        return Err(missing());
    }
    Ok(pin.map(key::Verification::pin))
}

/// Only offer a pending key after the ordinary password was actually
/// checked. Its presence does not tell us which side of rekey committed.
pub(super) fn offer_pending_key(root: &str, args: &Value) -> Result<(), AppError> {
    if get(args, "auth_response").is_some_and(|auth| {
        get(auth, "windows_security").is_none()
            && field(auth, "pin_secret").is_none()
            && field(auth, "recovery_secret").is_none()
    }) && key::pending(root.as_ref())
    {
        return Err(AppError::new(
            if key::rotating(root.as_ref()) {
                "security_key_rotating"
            } else {
                "security_key_pending"
            },
            "Key change interrupted. Try the security key, recovery code or passphrase.",
        ));
    }
    Ok(())
}

pub(super) fn unlock_key(
    root: &str,
    pass: &str,
    args: &Value,
    cancel: &dyn Fn() -> bool,
) -> Result<Secret, AppError> {
    let auth = get(args, "auth_response").ok_or_else(missing)?;
    let key = match (verification(auth)?, field(auth, "recovery_secret")) {
        (Some(method), None) => key::unlock(
            root.as_ref(),
            pass,
            method.until(cancel),
            get(auth, "previous_registration") == Some(&Value::Bool(true)),
        )?,
        (None, Some(code)) => key::recovery(pass, code)?,
        (None, None) if !key::protected(pass) && key::configured(root.as_ref()) => {
            return Err(AppError::new(
                "security_key_required",
                "Use your security key or recovery code.",
            ))
        }
        (None, None) => return Ok(Secret::new(pass.to_owned())),
        _ => return Err(missing()),
    };
    Ok(Secret::new(key.expose().to_owned()))
}

pub(super) fn reauth(daemon: &Daemon, text: &str) -> Result<Secret, AppError> {
    if let Some(session) = daemon
        .unlocked_passphrase
        .as_ref()
        // A pre-existing passphrase can itself look like a compound credential.
        // Forward an exact match unchanged for the usual database verification.
        .filter(|s| key::protected(s.expose()) && s.expose() != text)
    {
        let key = key::session_key(session.expose(), text)?;
        return Ok(Secret::new(key.expose().to_owned()));
    }
    Ok(Secret::new(text.to_owned()))
}

fn missing() -> AppError {
    AppError::new(
        "validation",
        "Security key action requires an open encrypted project and complete credentials.",
    )
}

use key::manager::{Change, Inventory, Plan, Step};

const KEY_KIND: &str = "ui.secrets.security_key";
fn expired() -> AppError {
    AppError::new(
        "security_key_expired",
        "Start security key management again.",
    )
}
fn reply(data: Value, id: &RequestId) -> Handled {
    Ok((Some(with_request_id(success(KEY_KIND, data), id)), false))
}

impl PendingKey {
    pub(super) fn remaining(&self) -> Option<Duration> {
        Duration::from_secs(600).checked_sub(self.created.elapsed())
    }

    fn result(&self) -> Value {
        let step = match self.plan.step() {
            Step::Retain(0) => "retain_first",
            Step::Retain(_) => "retain_second",
            Step::Enroll => "enroll",
            Step::Test => "test_new",
            Step::Confirm => "confirm_code",
            Step::Review => "commit",
        };
        let mut data = dict([("plan_secret", s(self.id.as_str())), ("step", s(step))]);
        if let Some(code) = self.plan.recovery_code() {
            kassiber_envelope::set(&mut data, "recovery_secret", s(code));
        }
        data
    }
}

fn verify_current(daemon: &mut Daemon, current: &Secret) -> Result<(), AppError> {
    if !daemon
        .store
        .verify_passphrase(&daemon.data_root, "manage_security_key", current)?
    {
        return Err(AppError::new(
            "local_auth_denied",
            "Passphrase verification failed.",
        ));
    }
    Ok(())
}

fn manage_key(
    daemon: &mut Daemon,
    args: &Value,
    id: &RequestId,
    cancel: &dyn Fn() -> bool,
) -> Handled {
    let action = field(args, "action").ok_or_else(missing)?;
    if action == "cancel" {
        if daemon
            .key_registration
            .as_ref()
            .is_some_and(|p| Some(p.id.as_str()) == field(args, "plan_secret"))
        {
            daemon.key_registration = None;
        }
        return reply(dict::<&str>([]), id);
    }
    if daemon.book.is_none()
        || daemon.unlocked_passphrase.is_none()
        || daemon.chats.busy()
        || !daemon.store.database_is_encrypted(&daemon.data_root)?
    {
        return Err(missing().into());
    }
    let ctx = daemon.book_mut()?.context()?;
    let scope = (ctx.workspace_id, ctx.profile_id);
    let root = daemon.data_root.clone();
    let session = daemon
        .unlocked_passphrase
        .as_ref()
        .ok_or_else(missing)?
        .expose();
    let inventory = Inventory::load(root.as_ref(), session)?;
    let revision = inventory.revision();
    if action == "list" {
        let labels = inventory
            .labels
            .iter()
            .map(|l| {
                dict([
                    ("name_secret", s(l.name.as_str())),
                    ("date", s(l.date.as_str())),
                ])
            })
            .collect();
        return reply(
            dict([
                ("keys_secret", Value::List(labels)),
                ("revision", s(revision)),
            ]),
            id,
        );
    }
    if field(args, "revision") != Some(revision.as_str()) {
        return Err(AppError::new("security_key_changed", "Security key settings changed.").into());
    }
    let slot = || match field(args, "slot") {
        Some("0") => Ok(0),
        Some("1") => Ok(1),
        _ => Err(missing()),
    };
    let auth = get(args, "auth_response").unwrap_or(&Value::Null);
    let method = verification(auth)?.map(|m| m.until(cancel));
    let code = field(auth, "recovery_secret");
    let pass = || field(auth, "passphrase_secret").ok_or_else(missing);
    if action == "rename" {
        inventory.rename(
            root.as_ref(),
            session,
            slot()?,
            field(auth, "name_secret").ok_or_else(missing)?,
        )?;
        daemon.key_registration = None;
        return reply(dict([("renamed", Value::Bool(true))]), id);
    }
    if action == "identify" || action == "test" {
        let required = if action == "test" {
            Some(slot()?)
        } else {
            None
        };
        let (proof, found) = inventory.verify(pass()?, method.ok_or_else(missing)?, required)?;
        verify_current(daemon, &Secret::new(proof.expose().to_owned()))?;
        return reply(dict([("verified", s(found.to_string()))]), id);
    }
    if action == "begin" {
        daemon.key_registration = None;
        let change = match field(args, "change") {
            Some("enable") => Change::Enable,
            Some("add") => Change::Add,
            Some("replace") => Change::Replace(slot()?),
            Some("remove") => Change::Remove(slot()?),
            Some("rotate") => Change::Rotate,
            Some("recover") => Change::Recover,
            Some("disable") => Change::Disable,
            _ => return Err(missing().into()),
        };
        let plan = Plan::begin(inventory, change, session)?;
        let pass = pass()?;
        let current = match (method, code) {
            (None, None) if change == Change::Enable => Secret::new(pass.to_owned()),
            (None, Some(saved)) if plan.accepts_recovery() => {
                Secret::new(key::recovery(pass, saved)?.expose().to_owned())
            }
            (Some(method), None) => Secret::new(plan.verify(pass, method)?.expose().to_owned()),
            _ => return Err(missing().into()),
        };
        verify_current(daemon, &current)?;
        let pending = PendingKey {
            plan,
            current,
            id: crate::documents_import::token_urlsafe(32)?,
            scope,
            root,
            created: Instant::now(),
        };
        let result = pending.result();
        daemon.key_registration = Some(pending);
        return reply(result, id);
    }
    let pending = daemon
        .key_registration
        .as_mut()
        .filter(|p| {
            p.root == root
                && p.scope == scope
                && p.remaining().is_some()
                && Some(p.id.as_str()) == field(args, "plan_secret")
                && p.current.expose() == session
        })
        .ok_or_else(expired)?;
    pending.plan.check(&inventory)?;
    match (pending.plan.step(), action) {
        (Step::Retain(0), "retain_first") | (Step::Retain(1), "retain_second") => {
            pending.plan.retain(method.ok_or_else(missing)?, session)?
        }
        (Step::Enroll, "enroll") => pending.plan.enroll(
            method.ok_or_else(missing)?,
            field(auth, "name_secret").ok_or_else(missing)?,
            &crate::diagnostics::now_iso()[..10],
        )?,
        (Step::Test, "test_new") => pending.plan.test(method.ok_or_else(missing)?)?,
        (Step::Confirm, "confirm_code") => pending.plan.confirm(code.ok_or_else(missing)?)?,
        (Step::Review, "commit") if get(args, "confirm") == Some(&Value::Bool(true)) => {
            let new = if pending.plan.change() == Change::Disable {
                let Some(Value::Str(new)) = get(args, "new_passphrase_secret") else {
                    return Err(missing().into());
                };
                crate::projects::new_passphrase(new)?
            } else {
                Secret::new(pending.plan.next_key(session)?.expose().to_owned())
            };
            let pending = daemon.key_registration.take().ok_or_else(expired)?;
            daemon.ensure_owner()?;
            verify_current(daemon, &pending.current)?;
            daemon.agent_access.end_lease(true)?;
            if pending.remaining().is_none() {
                return Err(expired().into());
            }
            return rotate(
                daemon,
                KEY_KIND,
                id,
                pending.current,
                new,
                Some(pending.plan),
            );
        }
        _ => return Err(missing().into()),
    }
    if pending.remaining().is_none() {
        daemon.key_registration = None;
        return Err(expired().into());
    }
    reply(pending.result(), id)
}

pub const KINDS: &[&str] = &[
    "ui.secrets.init",
    "ui.secrets.change_passphrase",
    "ui.secrets.security_key",
    "ui.secrets.forget_cli_unlock",
];

pub(super) fn handle(
    daemon: &mut Daemon,
    kind: &str,
    args: Option<&Value>,
    request_id: &RequestId,
    cancel: &dyn Fn() -> bool,
) -> Handled {
    if kind == "ui.secrets.forget_cli_unlock" {
        let result = daemon.store.forget_cli_unlock(&daemon.data_root)?;
        return Ok((
            Some(with_request_id(success(kind, result), request_id)),
            false,
        ));
    }
    if kind == "ui.secrets.init" {
        return init(daemon, args, request_id);
    }
    let empty = dict::<&str>([]);
    let args = match args {
        None | Some(Value::Null) => &empty,
        Some(value @ Value::Dict(_)) => value,
        Some(value) => {
            return Err(AppError::new("validation", "daemon args must be an object")
                .with_details(dict([("type", s(type_name(value)))]))
                .into())
        }
    };
    if kind == "ui.secrets.security_key" {
        return manage_key(daemon, args, request_id, cancel);
    }
    let current = get(args, "auth_response")
        .and_then(|auth| get(auth, "passphrase_secret"))
        .and_then(|v| match v {
            Value::Str(text) if text.code_points().next().is_some() => Some(text),
            _ => None,
        });
    let Some(current) = current else {
        return Ok((
            Some(locked_envelope(
                "change_database_passphrase",
                "Enter the current SQLCipher database passphrase.",
                request_id,
            )),
            false,
        ));
    };
    let new = get(args, "new_passphrase_secret")
        .and_then(|v| match v {
            Value::Str(text) if text.code_points().next().is_some() => Some(text),
            _ => None,
        })
        .ok_or_else(|| {
            AppError::new(
                "validation",
                "ui.secrets.change_passphrase requires a new passphrase",
            )
            .with_hint("Ask the user to enter and confirm a new database passphrase.")
        })?;
    if new.code_points().count() < 12 {
        return Err(AppError::new(
            "invalid_passphrase",
            "database passphrase must be at least 12 characters long",
        )
        .with_hint("Pick a long passphrase from a password manager.")
        .into());
    }
    if !daemon.store.database_is_encrypted(&daemon.data_root)? {
        return Err(AppError::new(
            "plaintext_database",
            "database is plaintext; initialize SQLCipher before changing passphrase",
        )
        .into());
    }
    let denied = || {
        error_envelope(
            "local_auth_denied",
            "passphrase verification failed",
            request_id,
            None,
            None,
            true,
        )
    };
    let Some(current) = current.as_str() else {
        return Ok((Some(denied()), false));
    };
    let current = reauth(daemon, current)?;
    if !daemon
        .store
        .verify_passphrase(&daemon.data_root, "change_database_passphrase", &current)?
    {
        return Ok((Some(denied()), false));
    }
    // Rotation ends the agents' lease before anything changes.
    let _ = daemon.agent_access.end_lease(false);
    let new = new
        .as_str()
        .ok_or_else(|| AppError::new("invalid_passphrase", "passphrase is not valid UTF-8"))?;
    let new = reauth(daemon, new)?;
    rotate(daemon, kind, request_id, current, new, None)
}

fn rotate(
    daemon: &mut Daemon,
    kind: &str,
    request_id: &RequestId,
    current: Secret,
    new: Secret,
    plan: Option<Plan>,
) -> Handled {
    let acquired = daemon.owner.is_none();
    daemon.ensure_owner()?;
    daemon.reap_freshness(true)?;
    // Authentication and owner validation precede connection retirement. A
    // failed close preserves the connection and its lease for a later retry.
    daemon.stop_watch_worker(true)?;
    daemon.finish_connections(kassiber_runtime::store::FinishRead::Cancel)?;
    daemon.previews.stop();
    if let Some(mut book) = daemon.book.take() {
        if let Err(error) = book.close() {
            daemon.book = Some(book);
            return Err(error.into());
        }
    }
    let _ = daemon.agent_access.end_lease(false);
    daemon.unlocked_passphrase = None;
    daemon.key_registration = None;
    daemon.backup_sessions.clear();
    let key_change = plan.is_some();
    let result = if let Some(plan) = plan {
        plan.commit(daemon.data_root.as_ref(), current.expose(), new.expose())
            .map(|()| dict([("security_key", Value::Bool(key::protected(new.expose())))]))
    } else {
        daemon.store.rotate_passphrase(
            &daemon.data_root,
            &daemon.runtime_config.env_file,
            &current,
            &new,
        )
    };
    let result = result.and_then(|result| {
        if key_change {
            daemon.lock()?;
        } else {
            daemon.open(Some(&new), false)?;
        }
        Ok(result)
    });
    let result = match result {
        Ok(result) => result,
        Err(error) => {
            if acquired && daemon.book.is_none() {
                daemon.release_owner()?;
            }
            if key_change && key::rotating(daemon.data_root.as_ref()) {
                return Err(error
                    .with_details(dict([("security_key_rotating", Value::Bool(true))]))
                    .into());
            }
            return Err(error.into());
        }
    };
    Ok((
        Some(with_request_id(success(kind, result), request_id)),
        false,
    ))
}

/// `ui.secrets.init`: encrypt this project's book with a new passphrase, or
/// unlock it when it is already encrypted. Credentials never reach a log.
fn init(daemon: &mut Daemon, args: Option<&Value>, request_id: &RequestId) -> Handled {
    let args = match args {
        None | Some(Value::Null) => dict::<&str>([]),
        Some(value @ Value::Dict(_)) => value.clone(),
        Some(value) => {
            return Err(AppError::new("validation", "daemon args must be an object")
                .with_details(dict([("type", s(type_name(value)))]))
                .into())
        }
    };
    let Some(supplied) = crate::projects::passphrase(&args).cloned() else {
        return Ok((
            Some(locked_envelope(
                "init_database_encryption",
                "Choose a SQLCipher database passphrase.",
                request_id,
            )),
            false,
        ));
    };
    let secret = crate::projects::new_passphrase(&supplied)?;
    let database = kassiber_paths::resolve_database_path(std::path::Path::new(&daemon.data_root));
    let result = if daemon.store.database_is_encrypted(&daemon.data_root)? {
        if !daemon.store.verify_passphrase(
            &daemon.data_root,
            "init_database_encryption",
            &secret,
        )? {
            return Ok((
                Some(error_envelope(
                    "local_auth_denied",
                    "passphrase verification failed",
                    request_id,
                    None,
                    None,
                    true,
                )),
                false,
            ));
        }
        daemon.open(Some(&secret), false)?;
        dict([
            ("encrypted", Value::Bool(true)),
            ("already_encrypted", Value::Bool(true)),
            ("database", s(database.to_string_lossy().as_ref())),
        ])
    } else {
        daemon.ensure_owner()?;
        // Revoke this desktop's own plaintext agent lease BEFORE acquiring
        // exclusive maintenance (which needs the broker ownership lock that
        // the active lease holds). An independent terminal lease is untouched
        // and still causes `restore_maintenance` to fail closed.
        daemon.agent_access.end_lease(true)?;
        // Exclusive maintenance precedes retiring the open connection.
        let maintenance = daemon.store.restore_maintenance(&daemon.data_root)?;
        daemon.reap_freshness(true)?;
        daemon.finish_connections(kassiber_runtime::store::FinishRead::Cancel)?;
        daemon.previews.stop();
        if let Some(mut book) = daemon.book.take() {
            if let Err(error) = book.close() {
                daemon.book = Some(book);
                return Err(error.into());
            }
            daemon.unlocked_passphrase = None;
        }
        drop(maintenance);
        let mut result = daemon.store.init_encryption(&daemon.data_root, &secret)?;
        daemon.release_owner()?;
        daemon.open(Some(&secret), false)?;
        if get(&args, "migrate_credentials") != Some(&Value::Bool(false)) {
            let env_file = daemon.runtime_config.env_file.clone();
            let credentials = daemon.book_mut()?.service(
                "ui.secrets.migrate_credentials",
                &dict([("env_file", s(env_file.as_str()))]),
            )?;
            kassiber_envelope::set(&mut result, "credentials", credentials);
            daemon.runtime_config = daemon.store.runtime_config_for(&daemon.data_root)?;
        }
        result
    };
    Ok((
        Some(with_request_id(
            success("ui.secrets.init", result),
            request_id,
        )),
        false,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{output::Output, DaemonConfig};
    use kassiber_runtime::{
        fake::{FakeConfig, FakeStore},
        store::{
            Book, BookStore, Bootstrap, OwnerKind, ProjectOwner, ProjectRef, RuntimeConfig,
            Selection, Unlock, UnlockMode,
        },
        BuildInfo,
    };
    use std::sync::Arc;

    #[test]
    fn native_verification_requires_explicit_platform_consent() {
        assert!(verification(&dict::<&str>([])).unwrap().is_none());
        for value in [Value::Bool(false), s("true"), Value::Null] {
            assert!(verification(&dict([("windows_security", value)])).is_err());
        }
        let consent = dict([("windows_security", Value::Bool(true))]);
        assert_eq!(verification(&consent).is_ok(), cfg!(windows));
        let mixed = dict([
            ("windows_security", Value::Bool(true)),
            ("pin_secret", s("1234")),
        ]);
        assert!(verification(&mixed).is_err());
        for value in [s("code"), s(""), Value::Null] {
            for other in [
                ("pin_secret", s("1234")),
                ("windows_security", Value::Bool(true)),
            ] {
                assert!(verification(&dict([other, ("recovery_secret", value.clone())])).is_err());
            }
        }
        for name in ["pin_secret", "recovery_secret"] {
            assert!(verification(&dict([(name, s(""))])).is_err());
            assert!(verification(&dict([(name, Value::Bool(true))])).is_err());
        }
        assert_eq!(
            verification(&dict([("pin_secret", s("1234"))])).is_ok(),
            !cfg!(windows)
        );
    }

    #[test]
    fn backup_requires_fresh_both_factor_authentication_before_device_access() {
        let manage_key = |daemon: &mut Daemon, args: &Value, id: &RequestId| {
            super::manage_key(daemon, args, id, &|| false)
        };
        let tmp = tempfile::tempdir().unwrap();
        let saved = format!("KSK1-{}", "a".repeat(64));
        let current = format!("{saved}:test passphrase");
        let fake = FakeStore::new(FakeConfig {
            data_root: tmp.path().to_str().unwrap().into(),
            encrypted: true,
            passphrase: Some(current.clone()),
            ..Default::default()
        });
        let bootstrap = fake.bootstrap(&Selection::default()).unwrap();
        let mut daemon = Daemon::new(
            Arc::new(fake.clone()),
            DaemonConfig {
                build: BuildInfo {
                    version: "test",
                    channel: None,
                    commit: None,
                },
                bootstrap,
            },
            Output::new(Box::new(std::io::sink())),
        );
        daemon
            .open(Some(&Secret::new(current.clone())), false)
            .unwrap();
        assert_eq!(reauth(&daemon, &current).unwrap().expose(), current);
        assert_eq!(
            reauth(&daemon, "test passphrase").unwrap().expose(),
            current
        );
        let wrong = format!("KSK1-{}", "b".repeat(64));
        let root = daemon.data_root.clone();
        let file = std::path::Path::new(&root).join("config/settings.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file,serde_json::json!({"schema_version":1,"fido2_v1":{"credential":vec![4;96],"salt":vec![5;32]}}).to_string()).unwrap();
        let revision = Inventory::load(
            root.as_ref(),
            daemon.unlocked_passphrase.as_ref().unwrap().expose(),
        )
        .unwrap()
        .revision();
        let request = |action: &str, pass: &str, code: &str, token: &str| {
            // Only begin presents the recovery code. A placeholder on later
            // steps would fail factor validation before the plan is checked.
            let auth = if action == "begin" {
                dict([("passphrase_secret", s(pass)), ("recovery_secret", s(code))])
            } else {
                dict::<&str>([])
            };
            dict([
                ("action", s(action)),
                ("change", s("add")),
                ("revision", s(revision.as_str())),
                ("plan_secret", s(token)),
                ("confirm", Value::Bool(true)),
                ("auth_response", auth),
            ])
        };
        for (pass, code, expected) in [
            ("test passphrase", "", "validation"),
            ("test passphrase", wrong.as_str(), "local_auth_denied"),
            ("wrong", saved.as_str(), "local_auth_denied"),
        ] {
            let res = manage_key(
                &mut daemon,
                &request("begin", pass, code, ""),
                &RequestId::Missing,
            );
            assert!(
                matches!(res,Err(crate::Failure::App(ref e)) if e.code==expected),
                "{expected}"
            );
            assert!(daemon.key_registration.is_none());
        }
        let begin = request("begin", "test passphrase", &saved, "");
        assert!(manage_key(&mut daemon, &begin, &RequestId::Missing).is_ok());
        let token = daemon.key_registration.as_ref().unwrap().id.clone();
        for (action, id) in [
            ("enroll", "wrong"),
            ("commit", &*token),
            ("confirm_code", &*token),
        ] {
            assert!(manage_key(
                &mut daemon,
                &request(action, "", "", id),
                &RequestId::Missing
            )
            .is_err());
        }
        assert!(manage_key(
            &mut daemon,
            &request("cancel", "", "", &token),
            &RequestId::Missing
        )
        .is_ok());
        assert!(daemon.key_registration.is_none());
        assert!(manage_key(&mut daemon, &begin, &RequestId::Missing).is_ok());
        let pending = daemon.key_registration.as_mut().unwrap();
        pending.created -= Duration::from_secs(601);
        let expired = request("enroll", "", "", &pending.id);
        assert!(
            matches!(manage_key(&mut daemon,&expired,&RequestId::Missing),Err(crate::Failure::App(ref e)) if e.code=="security_key_expired")
        );
        assert_eq!(
            fake.events()
                .iter()
                .filter(|s| s.starts_with("verify manage_security_key"))
                .count(),
            4
        );
    }

    #[test]
    fn interrupted_key_change_offers_hardware_only_after_a_password_only_refusal() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let args = |extra| {
            let mut auth = dict([("passphrase_secret", s("test password"))]);
            if let Some(field) = extra {
                kassiber_envelope::set(&mut auth, field, s("test factor"));
            }
            dict([("auth_response", auth)])
        };
        assert!(offer_pending_key(root, &args(None)).is_ok());
        std::fs::create_dir(dir.path().join("config")).unwrap();
        std::fs::write(
            dir.path().join("config/settings.json"),
            r#"{"schema_version":1,"fido2_transition":{}}"#,
        )
        .unwrap();
        assert_eq!(
            offer_pending_key(root, &args(None)).unwrap_err().code,
            "security_key_pending"
        );
        for field in ["pin_secret", "recovery_secret"] {
            assert!(offer_pending_key(root, &args(Some(field))).is_ok());
        }
    }

    struct ReopenFailure(FakeStore);
    impl BookStore for ReopenFailure {
        fn migrate_default_state_root(&self) -> Result<(), AppError> {
            self.0.migrate_default_state_root()
        }
        fn bootstrap(&self, selection: &Selection) -> Result<Bootstrap, AppError> {
            self.0.bootstrap(selection)
        }
        fn effective_unlock_mode(&self, selection: &Selection) -> Result<UnlockMode, AppError> {
            self.0.effective_unlock_mode(selection)
        }
        fn database_is_encrypted(&self, root: &str) -> Result<bool, AppError> {
            self.0.database_is_encrypted(root)
        }
        fn canonical_project(&self, root: &str) -> Result<ProjectRef, AppError> {
            self.0.canonical_project(root)
        }
        fn acquire_ownership(
            &self,
            project: &ProjectRef,
            kind: OwnerKind,
            generation: &str,
        ) -> Result<Box<dyn ProjectOwner>, AppError> {
            self.0.acquire_ownership(project, kind, generation)
        }
        fn open_book(
            &self,
            _: &str,
            _: Unlock<'_>,
            _: &mut RuntimeConfig,
        ) -> Result<Box<dyn Book>, AppError> {
            Err(AppError::new("storage_io_error", "injected reopen failure"))
        }
        fn verify_passphrase(
            &self,
            root: &str,
            scope: &str,
            secret: &Secret,
        ) -> Result<bool, AppError> {
            self.0.verify_passphrase(root, scope, secret)
        }
        fn mark_project_opened(&self, id: &str, root: &str, select: bool) -> Result<(), AppError> {
            self.0.mark_project_opened(id, root, select)
        }
        fn rotate_passphrase(
            &self,
            _: &str,
            _: &str,
            _: &Secret,
            _: &Secret,
        ) -> Result<Value, AppError> {
            Ok(dict::<&str>([]))
        }
    }

    #[test]
    fn failed_rotation_reopen_releases_only_a_newly_acquired_owner() {
        for already_owned in [false, true] {
            let fake = FakeStore::new(FakeConfig {
                encrypted: true,
                passphrase: Some("synthetic current".into()),
                ..Default::default()
            });
            let bootstrap = fake.bootstrap(&Selection::default()).unwrap();
            let mut daemon = Daemon::new(
                Arc::new(ReopenFailure(fake.clone())),
                DaemonConfig {
                    build: BuildInfo {
                        version: "test",
                        channel: None,
                        commit: None,
                    },
                    bootstrap,
                },
                Output::new(Box::new(std::io::sink())),
            );
            if already_owned {
                daemon.ensure_owner().unwrap();
            }
            let args = dict([
                (
                    "auth_response",
                    dict([("passphrase_secret", s("synthetic current"))]),
                ),
                ("new_passphrase_secret", s("synthetic replacement")),
            ]);
            let result = handle(
                &mut daemon,
                "ui.secrets.change_passphrase",
                Some(&args),
                &RequestId::Missing,
                &|| false,
            );
            assert!(
                matches!(result, Err(crate::Failure::App(error)) if error.message == "injected reopen failure")
            );
            assert!(daemon.book.is_none());
            assert_eq!(daemon.owner.is_some(), already_owned);
            assert_eq!(
                fake.events().iter().any(|event| event == "release fake"),
                !already_owned
            );
        }
    }
}
