//! Receive-only welcome flow. Never opens, unlocks or replaces a live book.
use kassiber_backup::desktop::{sync::Blocks, SetupCopy};
pub fn block_sink(blocks: Blocks) -> kassiber_net::peer::Sink {
    let store = blocks.clone();
    kassiber_net::peer::Sink {
        plan: Box::new(move |index| blocks.plan(index).ok()),
        accept: Box::new(move |i, data| store.accept(i, data).is_ok()),
    }
}
use kassiber_envelope::{dict, s, AppError};
use kassiber_net::{
    peer::{Session, Status},
    Gate, Ledger, Offline,
};
use kassiber_pyjson::Value;
use serde_json::{json, Value as Json};
use std::{
    path::Path,
    time::{Duration, Instant},
};

fn failed() -> AppError {
    AppError::new("exchange_failed", "Check the invitation and connection")
}
fn offline() -> Offline {
    if !super::enabled(super::RECEIVE) {
        return Offline::Offline;
    }
    match kassiber_setup::offline::state_from_env() {
        Some(true) => Offline::Offline,
        Some(false) => Offline::Online,
        None => Offline::Unavailable,
    }
}
#[derive(Default)]
pub(super) struct Receiver {
    channel: Option<Session>,
    parts: Option<(Blocks, String, Instant)>,
    preview: Option<(String, SetupCopy, Instant)>,
}
impl Receiver {
    pub fn remaining(&mut self) -> Option<Duration> {
        if let Some(channel) = &self.channel {
            let left = channel.idle_remaining();
            if !left.is_zero() {
                return Some(left);
            }
            self.channel = None;
            self.parts = None;
        }
        if let Some((_, _, expiry)) = self.parts.as_ref().filter(|_| self.channel.is_none()) {
            if let Some(t) = expiry.checked_duration_since(Instant::now()) {
                return Some(t);
            }
            self.parts = None;
        }
        if let Some((_, _, expires)) = &self.preview {
            if let Some(time) = expires.checked_duration_since(Instant::now()) {
                return Some(time);
            }
            self.preview = None;
        }
        None
    }
    pub fn handle(&mut self, args: &Value) -> Result<Value, AppError> {
        self.remaining();
        let data: Json = serde_json::from_str(
            &kassiber_pyjson::dumps(args, &Default::default()).map_err(|_| failed())?,
        )
        .map_err(|_| failed())?;
        let field = |k: &str| {
            data[k]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(failed)
        };
        let action = field("action")?;
        let allowed: &[&str] = match action {
            "join" => &["invitation", "mode", "local", "resume"],
            "confirm" => &["session", "code"],
            "poll" | "cancel" => &["session"],
            "install" => &["session", "path", "database_passphrase_secret", "device"],
            _ => return Err(failed()),
        };
        if data
            .as_object()
            .ok_or_else(failed)?
            .keys()
            .any(|k| k != "action" && !allowed.contains(&k.as_str()))
        {
            return Err(failed());
        }
        if action == "join" {
            let parts = match data.get("resume") {
                Some(id) => self
                    .parts
                    .as_ref()
                    .filter(|(_, old, _)| self.channel.is_none() && id == old)
                    .ok_or_else(failed)?
                    .0
                    .clone(),
                None => Blocks::empty()?,
            };
            let channel = Session::book_link(
                Gate::new(offline, Ledger::process()),
                true,
                field("mode")?,
                data["local"].as_str().unwrap_or_default(),
                Some(field("invitation")?),
            )
            .map_err(|e| e.app_error())?;
            self.preview = None;
            self.parts = Some((parts, channel.id().to_owned(), Instant::now()));
            self.channel = Some(channel);
        } else {
            let session = field("session")?;
            if self
                .channel
                .as_ref()
                .map(Session::id)
                .or_else(|| self.parts.as_ref().map(|p| p.1.as_str()))
                .or_else(|| self.preview.as_ref().map(|p| p.0.as_str()))
                != Some(session)
            {
                return Err(failed());
            }
            if action == "cancel" {
                *self = Self::default();
                return Ok(dict([("state", s("closed"))]));
            }
            if action == "install" {
                let (_, copy, _) = self.preview.as_ref().ok_or_else(failed)?;
                let path = copy.install(
                    Path::new(field("path")?),
                    field("database_passphrase_secret")?,
                    data["device"].as_str().filter(|v| !v.is_empty()),
                )?;
                self.preview = None;
                return Ok(dict([
                    ("state", s("installed")),
                    ("session", s(session)),
                    ("path", s(path.to_str().ok_or_else(failed)?)),
                ]));
            }
        }
        let channel = self.channel.as_mut().ok_or_else(failed)?;
        if action == "confirm" {
            channel
                .receive_blocks(
                    field("code")?,
                    block_sink(self.parts.as_ref().ok_or_else(failed)?.0.clone()),
                )
                .map_err(|_| failed())?
        }
        let id = channel.id().to_owned();
        let mut reply = json!({"session":id,"seconds":channel.seconds()});
        let state = match channel.poll() {
            Status::Starting => "starting",
            Status::Compare(code) => {
                reply["code"] = json!(code);
                "compare"
            }
            Status::Waiting => "waiting",
            Status::Sending => {
                let (total, reused, received) =
                    self.parts.as_ref().ok_or_else(failed)?.0.progress()?;
                reply["bytes"] = json!(total);
                reply["completed"] = json!(reused + received);
                "sending"
            }
            Status::Failed => {
                self.channel = None;
                let (blocks, _, expiry) = self.parts.as_mut().ok_or_else(failed)?;
                *expiry = Instant::now() + Duration::from_secs(600);
                if blocks.can_resume()? {
                    return Ok(dict([("state", s("interrupted")), ("session", s(id))]));
                }
                self.parts = None;
                return Err(failed());
            }
            Status::Received(_) => {
                self.channel = None;
                let parts = self.parts.take().ok_or_else(failed)?.0;
                let (_, reused, received) = parts.progress()?;
                let (copy, options) = parts.preview().map_err(|_| {
                    AppError::new("invalid_backup", "Could not verify incoming copy")
                })?;
                let summary = copy.summary.clone();
                self.preview = Some((id.clone(), copy, Instant::now() + Duration::from_secs(600)));
                return Ok(dict([
                    ("state", s("preview")),
                    ("session", s(id)),
                    ("summary", summary),
                    ("options", Value::from(options.0 as i64)),
                    ("reused", Value::from(reused)),
                    ("transferred", Value::from(received)),
                ]));
            }
            _ => {
                self.channel = None;
                return Err(failed());
            }
        };
        reply["state"] = json!(state);
        kassiber_pytext::loads(&reply.to_string()).map_err(|_| failed())
    }
}
