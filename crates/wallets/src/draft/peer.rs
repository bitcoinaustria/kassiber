//! Pro-only exchange bound to the open book. Pairing grants no signature,
//! broadcast, arbitrary byte transfer or background access to the wallet.
use super::*;
use bitcoin::base64::{engine::general_purpose::STANDARD, Engine};
use kassiber_net::{
    peer::{Session, Status},
    Gate,
};

#[derive(Default)]
pub struct State {
    payment: Option<Exchange>,
    queue: Option<Queue>,
    ready: queue::sync::Completions,
}

struct Queue {
    session: Session,
    scope: [u8; 32],
    offer: Option<Value>,
    preview: Option<Value>,
}

struct Exchange {
    wallet: String,
    profile: String,
    workspace: String,
    review: Option<String>,
    session: Session,
}

fn failed() -> AppError {
    AppError::new(
        "peer_unavailable",
        "Check the invitation, local network and session.",
    )
}

pub fn dispatch(conn: &Connection, state: &mut State, args: &Value, gate: &Gate) -> Result<Value> {
    let active = &mut state.payment;
    let action = args["action"].as_str().ok_or_else(failed)?;
    let context = kassiber_setup::context::snapshot(conn)?;
    let profile = py_str(get(&context, "profile_id").ok_or_else(stale)?);
    let workspace = py_str(get(&context, "workspace_id").ok_or_else(stale)?);
    if profile.is_empty() || workspace.is_empty() {
        *active = None;
        return Err(stale());
    }
    if args["purpose"] == "queue" {
        return state.queue_action(conn, gate, &profile, &workspace, action, args);
    }
    let wallet = args["wallet"].as_str().ok_or_else(failed)?;
    if active
        .as_ref()
        .is_some_and(|e| e.profile != profile || e.workspace != workspace)
    {
        *active = None;
    }
    let allowed: &[&str] = match action {
        "networks" => &[],
        "invite" => &["local", "review_id"],
        "join" => &["invitation"],
        "poll" | "cancel" => &["session"],
        "confirm" => &["session", "code"],
        "share" => &["session", "proposal", "previous"],
        _ => return Err(failed()),
    };
    if args
        .as_object()
        .ok_or_else(failed)?
        .keys()
        .any(|k| !matches!(k.as_str(), "wallet" | "action") && !allowed.contains(&k.as_str()))
    {
        return Err(failed());
    }
    if matches!(action, "networks" | "invite" | "join") {
        signers::summary(conn, wallet, false, false)?;
        if action == "networks" {
            return Ok(
                json!({"wallet":wallet,"networks":Session::networks(gate).map_err(|e|e.app_error())?}),
            );
        }
        let (invite, local, review) = if action == "invite" {
            let review = args["review_id"]
                .as_str()
                .filter(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or_else(failed)?;
            (
                None,
                Some(args["local"].as_str().ok_or_else(failed)?),
                Some(review.to_owned()),
            )
        } else {
            (
                Some(
                    args["invitation"]
                        .as_str()
                        .filter(|s| s.len() <= 160)
                        .ok_or_else(failed)?,
                ),
                None,
                None,
            )
        };
        *active = None;
        state.queue = None;
        let session = Session::start(gate.clone(), invite, local).map_err(|_| failed())?;
        *active = Some(Exchange {
            wallet: wallet.to_owned(),
            profile,
            workspace,
            session,
            review,
        });
    } else {
        let ex = active
            .as_mut()
            .filter(|e| {
                e.wallet == wallet && e.profile == profile && args["session"] == e.session.id()
            })
            .ok_or_else(failed)?;
        match action {
            "cancel" => {
                *active = None;
                return Ok(json!({"wallet":wallet,"state":"closed"}));
            }
            "confirm" => ex
                .session
                .confirm(args["code"].as_str().ok_or_else(failed)?)
                .map_err(|_| failed())?,
            "share" => {
                let review = ex.review.as_deref().ok_or_else(failed)?;
                if args["proposal"]["review_id"] != review
                    || args["proposal"]["wallet"] != wallet
                    || !matches!(ex.session.poll(), Status::Ready)
                {
                    return Err(failed());
                }
                // Recheck the live book, reservations, spending rules and
                // signatures. Never take arbitrary wire bytes from the caller.
                let checked = signatures::checked(conn, args, false)?.0;
                if checked["review_id"] != review || checked["wallet"] != wallet {
                    return Err(stale());
                }
                ex.session
                    .share(signatures::wire_bytes(&checked["psbt"])?)
                    .map_err(|_| failed())?;
            }
            "poll" => {}
            _ => return Err(failed()),
        }
    }
    let ex = active.as_mut().ok_or_else(failed)?;
    let mut response =
        json!({"wallet":wallet,"session":ex.session.id(),"seconds":ex.session.seconds()});
    let state = match ex.session.poll() {
        Status::Starting => "starting",
        Status::Inviting(ticket) => {
            response["invitation"] = json!(ticket);
            "inviting"
        }
        Status::Compare(code) => {
            response["code"] = json!(code);
            "compare"
        }
        Status::Waiting => "waiting",
        Status::Ready => "ready",
        Status::Sending => "sending",
        Status::Sent => "sent",
        Status::Received(bytes) => {
            response["psbt"] = json!(STANDARD.encode(bytes));
            "received"
        }
        Status::Failed => {
            *active = None;
            return Err(failed());
        }
    };
    response["state"] = json!(state);
    if matches!(state, "received" | "sent") {
        *active = None;
    }
    Ok(response)
}

impl State {
    fn queue_action(
        &mut self,
        conn: &Connection,
        gate: &Gate,
        profile: &str,
        workspace: &str,
        action: &str,
        args: &Value,
    ) -> Result<Value> {
        use queue::sync;
        let allowed: &[&str] = match action {
            "networks" => &[],
            "invite" => &["local", "mode"],
            "join" => &["local", "mode", "invitation"],
            "poll" | "cancel" => &["session"],
            "confirm" => &["session", "code"],
            "share" | "apply" => &["session", "token"],
            "resume" => &["wallet", "revision"],
            _ => return Err(failed()),
        };
        if args
            .as_object()
            .ok_or_else(failed)?
            .keys()
            .any(|k| !matches!(k.as_str(), "purpose" | "action") && !allowed.contains(&k.as_str()))
        {
            return Err(failed());
        }
        if action == "resume" {
            return self.ready.resume(conn, args);
        }
        let scope = sync::scope(conn, profile, workspace)?;
        if self.queue.as_ref().is_some_and(|q| q.scope != scope) {
            self.queue = None;
        }
        match action {
            "networks" => {
                return Ok(
                    json!({"state":"networks","networks":Session::networks(gate).map_err(|e|e.app_error())?}),
                )
            }
            "invite" | "join" => {
                let invite = if action == "join" {
                    Some(args["invitation"].as_str().ok_or_else(failed)?)
                } else {
                    None
                };
                let mode = args["mode"].as_str().ok_or_else(failed)?;
                let local = args["local"].as_str().ok_or_else(failed)?;
                self.queue = None;
                self.payment = None;
                let session =
                    Session::queue_link(gate.clone(), mode, local, invite).map_err(|_| failed())?;
                self.queue = Some(Queue {
                    session,
                    scope,
                    offer: None,
                    preview: None,
                });
            }
            _ => {
                let q = self
                    .queue
                    .as_mut()
                    .filter(|q| args["session"] == q.session.id())
                    .ok_or_else(failed)?;
                match action {
                    "cancel" => {
                        self.queue = None;
                        return Ok(json!({"session":args["session"],"state":"closed"}));
                    }
                    "confirm" => q
                        .session
                        .confirm(args["code"].as_str().ok_or_else(failed)?)
                        .map_err(|_| failed())?,
                    "share" => {
                        let token = args["token"].as_str().ok_or_else(failed)?;
                        if !matches!(q.session.poll(), Status::Ready)
                            || q.offer.as_ref().is_none_or(|o| o["token"] != token)
                        {
                            return Err(failed());
                        }
                        let (bytes, offer) = sync::offer(conn, profile, workspace)?;
                        if offer["token"] != token {
                            return Err(stale());
                        }
                        q.session
                            .exchange_queue(scope, bytes)
                            .map_err(|_| failed())?;
                    }
                    "apply" => {
                        let token = args["token"].as_str().ok_or_else(failed)?;
                        if q.preview.as_ref().is_none_or(|p| p["token"] != token) {
                            return Err(failed());
                        }
                        let Status::Received(bytes) = q.session.poll() else {
                            return Err(failed());
                        };
                        let (result, ready) =
                            self.ready.reconcile(conn, profile, bytes, Some(token))?;
                        self.ready.extend(ready);
                        self.queue = None;
                        return Ok(
                            json!({"session":args["session"],"state":"applied","ready":self.ready.revisions(),"quorum":result["ready"],"changes":result["changes"]}),
                        );
                    }
                    "poll" => {}
                    _ => return Err(failed()),
                }
            }
        }
        let q = self.queue.as_mut().ok_or_else(failed)?;
        let mut response = json!({"session":q.session.id(),"seconds":q.session.seconds()});
        let phase = match q.session.poll() {
            Status::Starting => "starting",
            Status::Inviting(ticket) => {
                response["invitation"] = json!(ticket);
                "inviting"
            }
            Status::Compare(code) => {
                response["code"] = json!(code);
                "compare"
            }
            Status::Waiting => "waiting",
            Status::Ready => {
                if q.offer.is_none() {
                    q.offer = Some(sync::offer(conn, profile, workspace)?.1)
                }
                response["offer"] = json!(q.offer);
                "ready"
            }
            Status::Sending => "sending",
            Status::Received(bytes) => {
                if q.preview.is_none() {
                    q.preview = Some(self.ready.reconcile(conn, profile, bytes, None)?.0)
                }
                response["preview"] = json!(q.preview);
                "queue_preview"
            }
            Status::Sent | Status::Failed => {
                self.queue = None;
                return Err(failed());
            }
        };
        response["state"] = json!(phase);
        Ok(response)
    }
}
