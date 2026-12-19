//! A submitted file write can outlive its screen. Only this small receipt
//! keeps the answer reachable. Never retain the request or the reply here.
use super::*;
use std::path::PathBuf;

pub(crate) const WRITE_TAG: &str = "settings.extensions.write";

pub(crate) struct WriteReceipt {
    root: Option<PathBuf>,
    operation: &'static str,
    path: String,
    outcome: Outcome,
}

enum Outcome {
    Pending(Ticket),
    Success(&'static str),
    Refused,
    Uncertain,
    Unknown,
}

/// Only final confirmations carry an approval. A preview, including an
/// upgrade access decision, must still disappear with its screen.
pub(super) fn submit(app: &mut App, kind: &str, operation: &'static str, args: Value) -> bool {
    if app.settings.extension_write.is_some() {
        return false;
    }
    let ticket = if args["approval"].is_string() {
        let field = match kind {
            "ui.extensions.apply" | "ui.extensions.erase" => "state",
            _ => "destination",
        };
        let Some(path) = args[field].as_str().map(str::to_owned) else {
            return false;
        };
        let ticket = app.send_ticket(kind, args, WRITE_TAG);
        app.settings.extension_write = Some(WriteReceipt {
            root: app.data_root(),
            operation,
            path,
            outcome: Outcome::Pending(ticket.clone()),
        });
        ticket
    } else {
        app.send_ticket(kind, args, TAG)
    };
    app.settings.extensions.ticket = Some(ticket);
    app.settings.extensions.error = None;
    true
}

fn outcome(r: &Reply) -> Outcome {
    if r.error.is_some() {
        return match r.error_detail["code"].as_str() {
            Some("extension_durability_uncertain") => Outcome::Uncertain,
            Some("extension_error" | "validation") => Outcome::Refused,
            _ => Outcome::Unknown,
        };
    }
    match r.kind.as_str() {
        "ui.extensions.apply" if r.data["applied"] == true => {
            Outcome::Success("settings:extensions.saved")
        }
        "ui.extensions.erase" if r.data["erased"] == true => {
            Outcome::Success("settings:extensions.erased")
        }
        "ui.extensions.upgrade" if r.data["created"] == true => {
            Outcome::Success("settings:extensions.written")
        }
        "ui.extensions.share" | "ui.extensions.recover" if r.data["exported"] == true => {
            Outcome::Success("settings:extensions.plaintextSaved")
        }
        _ => Outcome::Unknown,
    }
}

/// Return true only if the original screen can consume the answer itself.
pub(super) fn complete(app: &mut App, r: &Reply, attached: bool) -> bool {
    let Some(receipt) = &app.settings.extension_write else {
        return false;
    };
    if !matches!(&receipt.outcome, Outcome::Pending(t) if t.answers(app)) {
        return false;
    }
    let status = outcome(r);
    if attached && receipt.visible(app) && !matches!(status, Outcome::Unknown) {
        app.settings.extension_write = None;
        return true;
    }
    app.settings.extensions = State::default();
    app.settings.extension_write.as_mut().unwrap().outcome = status;
    false
}

impl WriteReceipt {
    fn visible(&self, app: &App) -> bool {
        active(app) && self.root == app.data_root()
    }

    pub(super) fn view(&self, app: &App, tk: &Tk) -> El {
        let mut g = group();
        if self.visible(app) {
            let message = match self.outcome {
                Outcome::Pending(_) => "settings:extensions.writePending",
                Outcome::Success(key) => key,
                Outcome::Refused => "settings:extensions.writeRefused",
                Outcome::Uncertain => "settings:extensions.checkWrittenFile",
                Outcome::Unknown => "settings:extensions.writeUnknown",
            };
            g = g
                .row(para(tk, t(self.operation), tk.fg))
                .row(para(tk, &self.path, tk.fg))
                .row(para(tk, t(message), amber_soft(tk)));
        } else {
            g = g.row(para(tk, t("settings:extensions.otherBook"), amber_soft(tk)));
        }
        if !matches!(self.outcome, Outcome::Pending(_)) {
            let dismiss = button(
                tk,
                "ext-dismiss-write",
                Variant::Outline,
                Size::Sm,
                None,
                &t("settings:extensions.dismissWrite"),
                true,
            )
            .on_press(dismiss);
            g = g.row(srow(
                app,
                tk,
                t("settings:extensions.writeStatus"),
                None,
                vec![dismiss],
            ));
        }
        g.build(app, tk)
    }
}

fn dismiss(app: &mut App) {
    if active(app)
        && app
            .settings
            .extension_write
            .as_ref()
            .is_some_and(|w| !matches!(w.outcome, Outcome::Pending(_)))
    {
        app.settings.extension_write = None;
    }
}

#[cfg(test)]
pub(in crate::settings) fn receipt_scene(a: &mut App) {
    crate::settings::open_scene(a, crate::settings::EXTENSIONS);
    a.settings.extension_write = Some(WriteReceipt {
        root: a.data_root(),
        operation: "settings:extensions.recover",
        path: "demo-recovery.json".into(),
        outcome: Outcome::Success("settings:extensions.plaintextSaved"),
    });
}

#[cfg(test)]
pub(super) fn pending_id(app: &mut App, kind: &str) -> String {
    // Replace the quiet transport's synthetic error, keeping the real ticket.
    crate::app::tests::drop_answers(app);
    app.pending
        .iter()
        .find(|(_, (_, k, _))| k == kind)
        .unwrap()
        .0
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Privacy,
        tests::{answer, answer_error, quiet_app},
    };
    use crate::settings::{EXTENSIONS, close, open_index};

    fn recovery() -> (App, String) {
        let mut a = quiet_app();
        a.onboarding.identity = Some(Default::default());
        a.prefs.privacy = Privacy::Normal;
        assert!(open_index(&mut a, EXTENSIONS));
        assert!(submit(
            &mut a,
            "ui.extensions.recover",
            "settings:extensions.recover",
            json!({"state":"history.age","passphrase_secret":"temporary","destination":"private.json","approval":"accepted"})
        ));
        let id = pending_id(&mut a, "ui.extensions.recover");
        (a, id)
    }

    #[test]
    fn closing_and_reopening_before_a_reply_cannot_repeat_an_export() {
        let (mut a, id) = recovery();
        close(&mut a);
        assert!(open_index(&mut a, EXTENSIONS));
        dismiss(&mut a);
        assert!(!submit(
            &mut a,
            "ui.extensions.recover",
            "settings:extensions.recover",
            json!({"destination":"again.json","approval":"second"})
        ));
        answer(
            &mut a,
            &id,
            "ui.extensions.recover",
            json!({"exported":true, "ignored":"private"}),
        );
        a.pump();
        let receipt = a.settings.extension_write.as_ref().unwrap();
        assert_eq!(receipt.path, "private.json");
        assert!(matches!(
            receipt.outcome,
            Outcome::Success("settings:extensions.plaintextSaved")
        ));
        assert!(a.settings.extensions.history.review.is_none());
        assert!(a.read("ui.extensions.recover").is_none());
        dismiss(&mut a);
        assert!(a.settings.extension_write.is_none());
    }

    #[test]
    fn write_outcome_survives_lock_without_revealing_or_restoring_the_session() {
        let (mut a, id) = recovery();
        a.lock_session(false);
        answer_error(
            &mut a,
            &id,
            json!({"code":"extension_durability_uncertain","message":"check file"}),
        );
        a.pump();
        let receipt = a.settings.extension_write.as_ref().unwrap();
        assert!(!receipt.visible(&a));
        assert!(matches!(receipt.outcome, Outcome::Uncertain));
        a.locked = false;
        a.reset_book_state();
        assert!(open_index(&mut a, EXTENSIONS));
        let receipt = a.settings.extension_write.as_ref().unwrap();
        assert!(receipt.visible(&a));
        assert!(a.settings.extensions.ticket.is_none());
        a.prefs.privacy = Privacy::HideAmounts;
        assert!(!a.settings.extension_write.as_ref().unwrap().visible(&a));
        dismiss(&mut a);
        a.prefs.privacy = Privacy::Normal;
        a.settings.extension_write.as_mut().unwrap().root = Some("different-book".into());
        assert!(!a.settings.extension_write.as_ref().unwrap().visible(&a));
    }

    #[test]
    fn lost_daemon_reply_is_not_a_refusal_or_success() {
        let (mut a, id) = recovery();
        answer_error(
            &mut a,
            &id,
            json!({"code":"daemon_exited","message":"interrupted"}),
        );
        a.pump();
        assert!(matches!(
            a.settings.extension_write.as_ref().unwrap().outcome,
            Outcome::Unknown
        ));
    }
}
