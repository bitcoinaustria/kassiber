//! Single-use device copy of an encrypted container. No restore authority here.
use super::*;
use kassiber_backup::desktop::sync::{Blocks, Options};
use kassiber_backup::desktop::{device_snapshot, save_received, single_set};
use kassiber_net::peer::{Session, Status, MAX_BOOK_BYTES};
use serde_json::{json, Value as Json};

pub(super) struct Transfer {
    profile: String,
    workspace: String,
    session: Session,
    outgoing: Option<Vec<u8>>,
    blocks: Option<Blocks>,
    update: bool,
    interrupted_until: Option<std::time::Instant>,
    info: Json,
}

fn failed() -> AppError {
    AppError::new(
        "exchange_failed",
        "Check the connection, invitation and active book set",
    )
}
impl RealBook {
    pub(super) fn expire_transfer(&mut self) -> Option<std::time::Duration> {
        let x = self.exchange.as_ref()?;
        let left = x.interrupted_until.map_or_else(
            || x.session.idle_remaining(),
            |until| until.saturating_duration_since(std::time::Instant::now()),
        );
        if left.is_zero() {
            self.exchange = None;
            None
        } else {
            Some(left)
        }
    }
    pub(super) fn take_update(
        &mut self,
        session: &str,
    ) -> Result<kassiber_backup::Import, AppError> {
        let scope = self.context()?;
        let x = self
            .exchange
            .as_mut()
            .filter(|x| {
                x.session.id() == session
                    && x.update
                    && x.workspace == scope.workspace_id
                    && x.profile == scope.profile_id
            })
            .ok_or_else(failed)?;
        if !matches!(x.session.poll(), Status::Received(_)) {
            return Err(failed());
        }
        let blocks = x.blocks.take().ok_or_else(failed)?;
        self.exchange = None;
        let conn = self.conn()?;
        let pass = self
            .db_passphrase
            .as_ref()
            .map(Secret::expose)
            .ok_or_else(failed)?;
        kassiber_setup::networks::read_snapshot(conn, || {
            blocks
                .update(conn, Path::new(&self.data_root), pass)
                .map(|p| p.0)
        })
        .map_err(|_| failed())
    }
    pub(super) fn exchange_books(&mut self, args: &Value) -> Result<Value, AppError> {
        let args: Json = serde_json::from_str(
            &kassiber_pyjson::dumps(args, &Default::default()).map_err(|_| failed())?,
        )
        .map_err(|_| failed())?;
        let data = self.transfer_step(&args)?;
        kassiber_pytext::loads(&data.to_string()).map_err(|_| failed())
    }
    fn transfer_step(&mut self, args: &Json) -> Result<Json, AppError> {
        let field = |name: &str| {
            args[name]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(failed)
        };
        let action = field("action")?;
        let allowed: &[&str] = match action {
            "history" => &["before", "edits", "device", "year"],
            "devices" => &["after", "query"],
            "register" => &["name"],
            "networks" => &[],
            "invite" => &[
                "local",
                "mode",
                "setup",
                "backup_passphrase_secret",
                "options",
            ],
            "join" => &["invitation", "mode", "local", "update", "resume"],
            "poll" | "cancel" | "share" => &["session"],
            "confirm" => &["session", "code"],
            "save" => &["session", "path"],
            _ => return Err(failed()),
        };
        if args
            .as_object()
            .ok_or_else(failed)?
            .keys()
            .any(|k| k != "action" && !allowed.contains(&k.as_str()))
        {
            return Err(failed());
        }
        let scope = self.context()?;
        if self
            .exchange
            .as_ref()
            .is_some_and(|x| x.workspace != scope.workspace_id || x.profile != scope.profile_id)
        {
            self.exchange = None;
        }
        if scope.workspace_id.is_empty() || scope.profile_id.is_empty() {
            return Err(failed());
        }
        let seq = |key: &str| {
            args.get(key)
                .map(|v| v.as_i64().filter(|n| *n > 0).ok_or_else(failed))
                .transpose()
        };
        if action == "devices" {
            let conn = self.conn()?;
            let query = args
                .get("query")
                .map(|v| v.as_str().ok_or_else(failed))
                .transpose()?
                .unwrap_or_default();
            if query.chars().count() > 64 {
                return Err(failed());
            }
            return kassiber_setup::networks::read_snapshot(conn, || {
                kassiber_store::revisions::devices(conn, &scope.profile_id, seq("after")?, query)
                    .map_err(|_| failed())
            });
        }
        if matches!(action, "history" | "register") {
            let conn = self.conn()?;
            if action == "register" {
                kassiber_store::revisions::register(conn, &scope.profile_id, field("name")?)
                    .map_err(|_| {
                        AppError::new(
                            "revision_registration",
                            "Could not register this device for the current book",
                        )
                    })?;
            }
            let before = match args.get("before") {
                Some(n) => n.as_i64().filter(|n| *n > 1).ok_or_else(failed)?,
                None => i64::MAX,
            };
            // Keep verification and the linked edit projections on the same snapshot.
            return kassiber_setup::networks::read_snapshot(conn, || {
                let mut page = kassiber_store::revisions::filtered_page(
                    conn,
                    &scope.profile_id,
                    before,
                    seq("device")?,
                    args.get("year").map(|_| field("year")).transpose()?,
                )
                .map_err(|_| AppError::new("revision_history", "Could not verify book history"))?;
                if args["edits"] == true {
                    for item in page["items"].as_array_mut().into_iter().flatten() {
                        if let Some(id) = item["event"].as_str() {
                            let ev = kassiber_transactions::metadata::revision_event(
                                conn,
                                &scope.profile_id,
                                id,
                            )?;
                            item["edit"] = serde_json::from_str(
                                &kassiber_pyjson::dumps(&ev, &Default::default())
                                    .map_err(|_| failed())?,
                            )
                            .map_err(|_| failed())?;
                        }
                    }
                }
                Ok(page)
            });
        }
        let gate = kassiber_net::Gate::new(live_offline_state, kassiber_net::Ledger::process());
        if matches!(action, "networks" | "invite" | "join") {
            let update = action == "join" && args["update"] == true;
            let partial = self
                .exchange
                .as_ref()
                .filter(|x| {
                    update
                        && x.update
                        && args["resume"] == x.session.id()
                        && x.interrupted_until
                            .is_some_and(|t| t > std::time::Instant::now())
                })
                .and_then(|x| x.blocks.clone());
            if args.get("resume").is_some() && partial.is_none() {
                return Err(failed());
            }
            if partial.is_none() {
                self.exchange = None;
            }
            let mut blocks = None;
            let (label, count) = single_set(self.conn()?, &scope.workspace_id)?;
            let mut info = json!({"label":label,"count":count});
            let mode = match args.get("mode") {
                Some(_) => field("mode")?,
                None => "lan",
            };
            let snapshot = |options| {
                let conn = self.conn()?;
                let targets = kassiber_store::restore::targets(Path::new(&self.data_root))
                    .map_err(|_| failed())?;
                kassiber_setup::networks::read_snapshot(conn, || {
                    Blocks::snapshot(conn, &scope.workspace_id, &targets[4].1, options)
                })
            };
            let (session, outgoing) = if action == "join" {
                if update {
                    if self.db_passphrase.is_none() {
                        return Err(AppError::new(
                            "plaintext_database",
                            "Unlock encrypted book first",
                        ));
                    }
                    blocks = Some(match partial {
                        Some(v) => v,
                        None => snapshot(Options::ALL)?,
                    });
                }
                (
                    Session::book_link(
                        gate,
                        update,
                        mode,
                        args["local"].as_str().unwrap_or_default(),
                        Some(field("invitation")?),
                    )
                    .map_err(|_| failed())?,
                    None,
                )
            } else {
                let networks = Session::networks(&gate).map_err(|e| e.app_error())?;
                if self.db_passphrase.is_none() {
                    return Err(AppError::new(
                        "plaintext_database",
                        "Encrypt the container before sending",
                    ));
                }
                if action == "networks" {
                    info["networks"] = json!(networks);
                    info["state"] = json!("networks");
                    return Ok(info);
                }
                let local = args["local"].as_str().unwrap_or_default();
                if mode == "lan" && !networks.iter().any(|n| n == local) {
                    return Err(failed());
                }
                let setup = args["setup"] == true;
                let outgoing = if setup {
                    let options = match args.get("options") {
                        Some(v) => {
                            Options(v.as_u64().filter(|n| *n <= 15).ok_or_else(failed)? as u8)
                        }
                        None => Options::ALL,
                    };
                    let source = snapshot(options).map_err(|e| {
                        if e.code == "exchange_too_large" {
                            e
                        } else {
                            failed()
                        }
                    })?;
                    info["bytes"] = json!(source.progress()?.0);
                    info["options"] = json!(options.0);
                    blocks = Some(source);
                    None
                } else {
                    if args.get("options").is_some() {
                        return Err(failed());
                    }
                    let paths = context()?
                        .resolve_for_bootstrap(&ResolveOptions {
                            data_root: Some(PathBuf::from(&self.data_root)),
                            ..Default::default()
                        })
                        .map_err(error)?;
                    let bytes = device_snapshot(
                        &paths,
                        &scope.workspace_id,
                        self.db_passphrase.as_ref().map(Secret::expose),
                        field("backup_passphrase_secret")?,
                        env!("CARGO_PKG_VERSION"),
                        MAX_BOOK_BYTES,
                    )
                    .map_err(|e| match e.code.as_str() {
                        "single_set_required"
                        | "backup_passphrase_required"
                        | "exchange_too_large" => e,
                        _ => failed(),
                    })?;
                    info["bytes"] = json!(bytes.len());
                    Some(bytes)
                };
                (
                    Session::book_link(gate, setup, mode, local, None).map_err(|_| failed())?,
                    outgoing,
                )
            };
            info["session"] = json!(session.id());
            self.exchange = Some(Transfer {
                profile: scope.profile_id,
                workspace: scope.workspace_id,
                session,
                outgoing,
                blocks,
                update,
                interrupted_until: None,
                info,
            });
        } else {
            let record = self
                .exchange
                .as_mut()
                .filter(|x| args["session"] == x.session.id())
                .ok_or_else(failed)?;
            match action {
                "cancel" => {
                    self.exchange = None;
                    return Ok(json!({"state":"closed"}));
                }
                "save" if !record.update => {
                    let Status::Received(bytes) = record.session.poll() else {
                        return Err(failed());
                    };
                    save_received(Path::new(&self.data_root), Path::new(field("path")?), bytes)?;
                    self.exchange = None;
                    return Ok(json!({"state":"saved","session":args["session"]}));
                }
                "confirm" if record.update => record
                    .session
                    .receive_blocks(
                        field("code")?,
                        kassiber_daemon::block_sink(record.blocks.clone().ok_or_else(failed)?),
                    )
                    .map_err(|_| failed())?,
                "confirm" => record
                    .session
                    .confirm(field("code")?)
                    .map_err(|_| failed())?,
                "share" => {
                    single_set(self.conn()?, &scope.workspace_id)?;
                    let x = self.exchange.as_mut().ok_or_else(failed)?;
                    if !matches!(x.session.poll(), Status::Ready) {
                        return Err(failed());
                    }
                    if let Some(source) = x.blocks.take() {
                        x.session
                            .share_blocks(kassiber_net::peer::Source {
                                index: source.manifest()?,
                                read: Box::new(move |i| source.block(i).ok()),
                            })
                            .map_err(|_| failed())?;
                    } else {
                        x.session
                            .share(x.outgoing.take().ok_or_else(failed)?)
                            .map_err(|_| failed())?;
                    }
                }
                "poll" => {}
                _ => return Err(failed()),
            }
        }
        let x = self.exchange.as_mut().ok_or_else(failed)?;
        let mut reply = x.info.clone();
        reply["seconds"] = json!(x.session.seconds());
        let status = x.session.poll();
        let mut can_resume = false;
        if x.update {
            let b = x.blocks.as_ref().ok_or_else(failed)?;
            let (total, reused, received) = b.progress()?;
            if matches!(status, Status::Failed) {
                can_resume = b.can_resume()?;
            }
            reply["bytes"] = json!(total);
            reply["completed"] = json!(received + reused);
            reply["reused"] = json!(reused);
            reply["options"] = json!(b.options()?);
        }
        let state = match status {
            Status::Starting => "starting",
            Status::Inviting(ticket) => {
                reply["invitation"] = json!(ticket);
                "inviting"
            }
            Status::Compare(code) => {
                reply["code"] = json!(code);
                "compare"
            }
            Status::Waiting => "waiting",
            Status::Ready => "ready",
            Status::Sending => "sending",
            Status::Sent => "sent",
            Status::Received(_) if x.update => "update_received",
            Status::Failed if can_resume => {
                x.interrupted_until.get_or_insert_with(|| {
                    std::time::Instant::now() + std::time::Duration::from_secs(600)
                });
                "interrupted"
            }
            Status::Received(bytes) => {
                reply["bytes"] = json!(bytes.len());
                "received"
            }
            Status::Failed => {
                self.exchange = None;
                return Err(failed());
            }
        };
        if state == "sent" {
            self.exchange = None;
        }
        reply["state"] = json!(state);
        Ok(reply)
    }
}
