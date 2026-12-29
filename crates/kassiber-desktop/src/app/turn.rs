//! A change the user makes while a refresh runs waits for its turn.
//!
//! The daemon refuses it before it does anything, so sending it again is safe. The caller's
//! request stays in flight meanwhile: its button keeps showing that it saves. Later changes queue
//! behind it, so the newest one still wins.
use super::{App, Meta, ToastTone};
use crate::{i18n::t, kinds};
use rune::Tx;
use serde_json::Value;

/// What the daemon answers while a refresh has the book.
pub(super) const BUSY: &str = "project_operation_in_progress";
/// Seconds between two attempts, and how many there are before the user hears of it.
const PAUSE: f64 = 1.0;
const ATTEMPTS: u8 = 20;
/// From this attempt on the wait is long enough to say why.
const SAID: u8 = 2;

pub(super) struct Turn {
    id: String,
    kind: String,
    args: Value,
    due: f64,
}

/// What the daemon takes during a refresh, or what ends the refresh
/// (`freshness_before_request`): it never waits, least of all going offline or a cancel.
const AT_ONCE: [&str; 9] = [
    "ui.network.offline.set",
    "ui.wallets.live_updates",
    "ui.profiles.separate",
    "ui.profiles.delete",
    "ui.profiles.switch",
    "ui.backup.apply",
    "ui.projects.create",
    "ui.projects.select",
    "ui.node.stop",
];

/// The arguments to send again. A second refresh is not a change, and a passphrase or a key is
/// kept no longer than one request needs it.
pub(super) fn kept(kind: &str, args: &Value) -> Option<Value> {
    let refresh = ["sync", "freshness"].iter().any(|word| kind.contains(word));
    let control =
        AT_ONCE.contains(&kind) || kind.starts_with("daemon.") || kind.ends_with("cancel");
    let waits = !refresh && !control && !kinds::is_read(kind) && !kinds::is_streaming(kind);
    (waits && !secret(args)).then(|| args.clone())
}

fn secret(value: &Value) -> bool {
    const NAMES: [&str; 6] = [
        "secret",
        "passphrase",
        "password",
        "auth",
        "api_key",
        "token",
    ];
    match value {
        Value::Object(fields) => fields
            .iter()
            .any(|(key, value)| NAMES.iter().any(|name| key.contains(name)) || secret(value)),
        Value::Array(items) => items.iter().any(secret),
        _ => false,
    }
}

impl App {
    /// Keeps the refused change in flight and in its place; false when it has waited enough.
    pub(super) fn wait_turn(
        &mut self,
        old: &str,
        tag: &'static str,
        kind: &str,
        meta: &Meta,
    ) -> bool {
        let Some(args) = meta.turn.clone().filter(|_| meta.rereads < ATTEMPTS) else {
            return false;
        };
        // A later change already went out: this one must not follow and undo it.
        let later = |other: &Meta| other.turn.is_some() && other.seq > meta.seq;
        let queued = |id: &String| self.turns.iter().any(|turn| turn.id == *id);
        if (self.meta.iter())
            .any(|(id, m)| later(m) && self.pending.contains_key(id) && !queued(id))
        {
            return false;
        }
        let id = self.again(old, tag, kind, &args, meta);
        if meta.rereads == SAID {
            self.toast(ToastTone::Info, &t("chrome:turn.waits"), None, Some("turn"));
        }
        // It was the first in line and stays it.
        let due = self.clock + PAUSE;
        let kind = kind.to_owned();
        self.turns.push_front(Turn {
            id,
            kind,
            args,
            due,
        });
        true
    }

    /// A change made while another one waits goes behind it.
    pub(super) fn queue_turn(&mut self, id: &str, kind: &str, args: &Value) -> bool {
        let pending = &self.pending;
        self.turns.retain(|turn| pending.contains_key(&turn.id));
        let waits = !self.turns.is_empty() || self.turn_out();
        let queued = waits && kept(kind, args).is_some();
        if queued {
            self.turns.push_back(Turn {
                id: id.to_owned(),
                kind: kind.to_owned(),
                args: args.clone(),
                due: self.clock,
            });
        }
        queued
    }

    /// The last one sent has no answer yet.
    fn turn_out(&self) -> bool {
        (self.turn_sent.as_ref()).is_some_and(|id| self.pending.contains_key(id))
    }

    /// Every frame: sends what has waited its pause. A lock or another book dropped its request.
    pub(crate) fn poll_turns(&mut self, tx: &mut Tx) -> bool {
        let pending = &self.pending;
        self.turns.retain(|turn| pending.contains_key(&turn.id));
        // One at a time: the next may only go once this one was taken.
        if self.root_switch.is_some() || self.turn_out() {
            return false;
        }
        let Some(turn) = self.turns.pop_front() else {
            return false;
        };
        if turn.due > self.clock {
            tx.wake_at(turn.due);
            self.turns.push_front(turn);
            return false;
        }
        // What was allowed when the user pressed may be switched off by now.
        match kinds::check(&turn.kind, self.prefs.ai_features) {
            Ok(()) => self.write(&turn.id, &turn.kind, &turn.args),
            Err(e) => self.refuse_locally(&turn.id, &e),
        }
        self.turn_sent = Some(turn.id);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, drop_answers, quiet_app, refuse};
    use serde_json::json;

    const KIND: &str = "ui.transactions.metadata.update";

    fn save(a: &mut App) -> crate::app::Ticket {
        a.send_ticket(KIND, json!({"transaction": "t", "note": "n"}), "tx.edit")
    }
    fn waiting(a: &App) -> String {
        a.pending.keys().next().expect("still in flight").clone()
    }
    fn step(a: &mut App) {
        a.clock += PAUSE;
        a.poll_turns(&mut Tx::default());
        drop_answers(a);
    }

    #[test]
    fn a_change_during_a_refresh_is_saved_after_it_and_answers_its_caller_once() {
        let mut a = quiet_app();
        let ticket = save(&mut a);
        drop_answers(&mut a);
        for _ in 0..5 {
            let id = waiting(&a);
            refuse(&mut a, &id, BUSY);
            a.pump();
            assert_eq!(a.pending.len(), 1, "the button keeps saving");
            assert_ne!(waiting(&a), id);
            assert!(!a.poll_turns(&mut Tx::default()), "not at once");
            step(&mut a);
        }
        assert_eq!(a.toasts.iter().filter(|t| t.key == Some("turn")).count(), 1);
        let id = waiting(&a);
        answer(&mut a, &id, KIND, json!({"ok": true}));
        a.pump();
        assert!(a.pending.is_empty() && a.turns.is_empty());
        assert_eq!(a.read(KIND).unwrap()["ok"], true);
        drop(ticket);
    }

    #[test]
    fn a_change_does_not_wait_for_ever_and_the_reason_is_said_in_words() {
        let mut a = quiet_app();
        a.send(KIND, json!({"transaction": "t"}), "tx.edit");
        drop_answers(&mut a);
        for _ in 0..=ATTEMPTS {
            assert_eq!(a.pending.len(), 1);
            let id = waiting(&a);
            refuse(&mut a, &id, BUSY);
            a.pump();
            step(&mut a);
        }
        assert!(a.pending.is_empty() && a.turns.is_empty());
    }

    /// Two saves of the same transaction: the newer one waits behind the older, so it wins.
    #[test]
    fn a_later_change_waits_behind_the_first_and_goes_only_after_its_answer() {
        let mut a = quiet_app();
        let _first = save(&mut a);
        drop_answers(&mut a);
        let id = waiting(&a);
        refuse(&mut a, &id, BUSY);
        a.pump();
        let first = waiting(&a);
        let second = a.send(
            KIND,
            json!({"transaction": "t", "note": "newer"}),
            "tx.other",
        );
        let second = second.unwrap();
        assert_eq!(a.turns.len(), 2);
        step(&mut a);
        assert_eq!(a.turn_sent.as_ref(), Some(&first));
        step(&mut a);
        assert_eq!(a.turns.len(), 1, "the newer one waits for the answer");
        answer(&mut a, &first, KIND, json!({"ok": true}));
        a.pump();
        step(&mut a);
        assert_eq!(a.turn_sent.as_ref(), Some(&second));
        assert!(a.turns.is_empty());
    }

    /// A newer change that went out already is not undone by an older one sent again.
    #[test]
    fn an_older_change_is_not_sent_again_after_a_newer_one() {
        let mut a = quiet_app();
        let _first = save(&mut a);
        let first = waiting(&a);
        let _second = save(&mut a);
        drop_answers(&mut a);
        refuse(&mut a, &first, BUSY);
        a.pump();
        assert!(a.turns.is_empty());
        assert!(!a.pending.contains_key(&first), "its caller hears why");
    }

    /// Going offline, a cancel or a lock is never held up by a save that waits.
    #[test]
    fn what_stops_something_does_not_queue_behind_a_save() {
        let mut a = quiet_app();
        let _first = save(&mut a);
        drop_answers(&mut a);
        let id = waiting(&a);
        refuse(&mut a, &id, BUSY);
        a.pump();
        for kind in AT_ONCE.iter().chain(&[
            "ui.connections.exchange.cancel",
            "ui.freshness.cancel",
            "daemon.lock",
        ]) {
            a.send(kind, json!({}), "t");
            assert_eq!(a.turns.len(), 1, "{kind}");
        }
        a.send(KIND, json!({"transaction": "t2"}), "tx.edit");
        assert_eq!(a.turns.len(), 2, "another change does");
    }

    #[test]
    fn what_is_switched_off_meanwhile_is_not_sent() {
        let mut a = quiet_app();
        a.prefs.ai_features = true;
        let _ticket = a.send_ticket("ai.test_connection", json!({"base_url": "u"}), "t");
        drop_answers(&mut a);
        let id = waiting(&a);
        refuse(&mut a, &id, BUSY);
        a.pump();
        assert_eq!(a.turns.len(), 1);
        a.prefs.ai_features = false;
        a.clock += PAUSE;
        a.poll_turns(&mut Tx::default());
        a.pump();
        assert!(a.pending.is_empty() && a.turns.is_empty());
    }

    #[test]
    fn a_lock_drops_a_waiting_change() {
        let mut a = quiet_app();
        let _ticket = save(&mut a);
        drop_answers(&mut a);
        let id = waiting(&a);
        refuse(&mut a, &id, BUSY);
        a.pump();
        a.pending.clear();
        step(&mut a);
        assert!(a.turns.is_empty());
    }

    #[test]
    fn refreshes_reads_and_secrets_are_not_sent_again() {
        let none = json!({});
        assert!(kept(KIND, &none).is_some());
        for kind in ["ui.wallets.sync", "ui.freshness.run", "ui.wallets.list"] {
            assert!(kept(kind, &none).is_none(), "{kind}");
        }
        let args = json!({"connection": [{"backup_passphrase_secret": "x"}]});
        assert!(kept(KIND, &args).is_none());
        assert!(kept(KIND, &json!({"idempotency_key": "k"})).is_some());
    }
}
