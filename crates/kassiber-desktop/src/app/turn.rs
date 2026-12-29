//! A change the user makes while a refresh runs waits for its turn.
//!
//! The daemon refuses it before it does anything, so sending it again is safe. The caller's
//! request stays in flight meanwhile: its button keeps showing that it saves.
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

/// The arguments to send again. A second refresh is not a change, and a passphrase or a key is
/// kept no longer than one request needs it.
pub(super) fn kept(kind: &str, args: &Value) -> Option<Value> {
    let refresh = ["sync", "freshness"].iter().any(|word| kind.contains(word));
    let waits = !refresh && !kinds::is_read(kind) && !kinds::is_streaming(kind);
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
        let id = self.again(old, tag, kind, &args, meta);
        if meta.rereads == SAID {
            self.toast(ToastTone::Info, &t("chrome:turn.waits"), None, Some("turn"));
        }
        self.turns.push(Turn {
            id,
            kind: kind.to_owned(),
            args,
            due: self.clock + PAUSE,
        });
        true
    }

    /// Every frame: sends what has waited its pause. A lock or another book dropped its request.
    pub(crate) fn poll_turns(&mut self, tx: &mut Tx) -> bool {
        let pending = &self.pending;
        self.turns.retain(|turn| pending.contains_key(&turn.id));
        if self.root_switch.is_some() {
            return false;
        }
        let clock = self.clock;
        let due: Vec<_> = self
            .turns
            .extract_if(.., |turn| turn.due <= clock)
            .collect();
        for turn in &due {
            self.write(&turn.id, &turn.kind, &turn.args);
        }
        if let Some(next) = self.turns.iter().map(|turn| turn.due).reduce(f64::min) {
            tx.wake_at(next);
        }
        !due.is_empty()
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
