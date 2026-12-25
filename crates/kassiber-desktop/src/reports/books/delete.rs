//! Delete one book of the open set, with everything in it. The dialog names the book; the daemon
//! checks that name against the book's id, and an encrypted set's passphrase, before it removes
//! anything (`ui.profiles.delete`).
use super::{Dialog, dialogs, kit};
use crate::app::{App, Reply, ToastTone};
use crate::i18n::{t, tr};
use crate::theme::Tk;
use crate::txdetail::widgets::{Size, Variant, button, field, form_kit};
use rune::{El, TextEdit, Tx, col, row};
use rune_kit::TextInput;
use serde_json::json;

pub(super) fn request(a: &mut App, id: &str, label: &str) {
    if a.locked || a.demo.active.is_some() || a.reports.books.submitting {
        return;
    }
    let b = &mut a.reports.books;
    b.popup = None;
    b.error = None;
    b.delete_pass = TextEdit::new("");
    b.dialog = Some(Dialog::DeleteBook {
        id: id.to_owned(),
        label: label.to_owned(),
    });
}

fn ready(a: &App) -> bool {
    let b = &a.reports.books;
    !b.submitting && (!a.encrypted || !b.delete_pass.text.is_empty())
}

pub(super) fn submit(a: &mut App, id: &str, label: &str) {
    if !ready(a) {
        return;
    }
    let auth = if a.encrypted {
        json!({"passphrase_secret": a.reports.books.delete_pass.text})
    } else {
        json!({"plaintext_delete_ack": "DELETE LOCAL DATA"})
    };
    a.reports.books.error = None;
    let ticket = a.send_ticket(
        "ui.profiles.delete",
        json!({"profile_id": id, "confirm": "DELETE", "confirm_profile": label, "auth_response": auth}),
        "reports.books.delete",
    );
    a.reports.books.submitting = true;
    a.reports.books.delete_ticket = Some(ticket);
}

pub(super) fn reply(a: &mut App, r: &Reply) {
    let books = &a.reports.books;
    if !books.delete_ticket.as_ref().is_some_and(|t| t.answers(a)) {
        return;
    }
    a.reports.books.delete_ticket = None;
    let b = &mut a.reports.books;
    b.submitting = false;
    b.delete_pass = TextEdit::new("");
    if r.error.is_some() {
        b.error = Some(match r.error_detail["code"].as_str().unwrap_or_default() {
            "local_auth_denied" | "auth_required" => t("onboarding:books.delete.authFailed"),
            "local_auth_rate_limited" => crate::app::unlock_failure(r),
            "last_book" => t("onboarding:books.delete.last"),
            _ => t("onboarding:books.delete.failed"),
        });
        return;
    }
    let left = r.data["files_left"].as_u64().unwrap_or(0) > 0;
    dialogs::close(a);
    a.toast(
        if left {
            ToastTone::Warning
        } else {
            ToastTone::Success
        },
        &t("onboarding:books.delete.done"),
        left.then(|| t("onboarding:books.delete.filesLeft")),
        Some("books-delete"),
    );
    // Deleting the open book opened another one: `App::on_reply` starts that session.
    if r.data["activeChanged"] != true {
        a.refresh_reads();
    }
}

pub(super) fn mount(app: &App, tk: &Tk, label: &str, layer: &mut Vec<El>) {
    let b = &app.reports.books;
    let title = tr("onboarding:books.delete.heading", &[("name", label)]);
    let desc = t("onboarding:books.delete.description");
    let mut body = col()
        .w_full()
        .gap(tk.r(1.0))
        .child(kit::dialog_header(tk, &title, &desc));
    if app.encrypted {
        let name = t("onboarding:books.delete.passLabel");
        let input = TextInput::new(&b.delete_pass)
            .label(name.clone())
            .height(tk.r(2.25))
            .text_style(tk.tsm(400.0))
            .disabled(b.submitting)
            .secure()
            .on_edit(|a: &mut App| &mut a.reports.books.delete_pass)
            .on_change(|a: &mut App, _: &mut Tx| a.reports.books.error = None)
            .on_submit(|a: &mut App, _: &mut Tx| dialogs::submit(a))
            .build(&form_kit(tk))
            .key("books-delete-pass")
            .w_full();
        body = body.child(kit::labelled(tk, &name, field(tk, input)));
    }
    if let Some(e) = &b.error {
        body = body.child(kit::error_box(tk, e));
    }
    let enabled = ready(app);
    let delete = button(
        tk,
        "books-delete-submit",
        Variant::Destructive,
        Size::Sm,
        None,
        &t(if b.submitting {
            "onboarding:books.delete.running"
        } else {
            "onboarding:books.delete.submit"
        }),
        enabled,
    );
    body = body.child(
        row()
            .w_full()
            .gap(tk.r(0.5))
            .justify_end()
            .child(
                button(
                    tk,
                    "books-delete-cancel",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("common:actions.cancel"),
                    !b.submitting,
                )
                .on_press(|a: &mut App| {
                    if !a.reports.books.submitting {
                        dialogs::close(a);
                    }
                }),
            )
            .child(if enabled {
                delete.on_press(dialogs::submit)
            } else {
                delete
            }),
    );
    kit::dialog(
        app,
        tk,
        layer,
        "books-delete",
        &title,
        &desc,
        body,
        dialogs::close,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::quiet_app;

    #[test]
    fn one_confirmation_deletes_the_named_book_and_an_encrypted_set_asks_its_passphrase() {
        let mut a = quiet_app();
        let sent = |a: &App| {
            a.sent
                .iter()
                .filter(|(kind, _)| kind == "ui.profiles.delete")
                .count()
        };
        a.encrypted = true;
        request(&mut a, "b", "Shop");
        dialogs::submit(&mut a);
        assert_eq!(sent(&a), 0, "no passphrase yet");
        dialogs::close(&mut a);

        a.encrypted = false;
        request(&mut a, "b", "Shop");
        assert_eq!(sent(&a), 0, "opening the dialog deletes nothing");
        dialogs::submit(&mut a);
        dialogs::submit(&mut a);
        assert_eq!(sent(&a), 1, "one request at a time");
        let args = &a.sent.last().unwrap().1;
        assert_eq!(args["profile_id"], "b");
        assert_eq!(args["confirm_profile"], "Shop");
    }
}
