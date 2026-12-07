//! Archiving a wallet (the stored `deprecated` flag): Refresh all and background refresh skip
//! it; its history stays in the books and reports, and it can still be refreshed by hand.
//! The page's More menu archives it after one confirmation and restores it at once. Both are
//! authenticated like every wallet change, since `deprecated` also decides which of two
//! wallets claiming the same coins owns them (docs/reference/daemon.md): on a plaintext book the
//! confirmation itself is the acknowledgement; an encrypted book's dialog asks for the
//! passphrase (and Restore opens it too). An archived wallet's Status card says so instead of
//! asking for a backend or a sync, and warns when it still holds bitcoin.

use rune::{El, TextEdit, text};
use serde_json::{Value, json};

use super::ui;
use crate::app::{App, Reply, Ticket, ToastTone};
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};
use crate::wallets::conn::Conn;

/// The Archive (or, on an encrypted book, Restore) confirmation.
#[derive(Default)]
pub struct ArchiveForm {
    /// Restore instead of archive.
    pub restore: bool,
    /// The database passphrase, on an encrypted book.
    pub passphrase: TextEdit,
    pub error: Option<String>,
    pub pending: bool,
    /// The request this dialog sent: only its answer closes or fails this dialog.
    pub ticket: Option<Ticket>,
}

/// An archive or restore in flight. Kept apart from the dialog, which may close or reopen
/// meanwhile, so its answer still names the wallet it changed.
pub struct InFlight {
    pub ticket: Ticket,
    pub wallet: String,
    pub label: String,
    pub archive: bool,
}

const TAG: &str = "wallets.detail.archive";

fn shown(app: &App) -> Option<Conn> {
    crate::wallets::conn::find(app, &app.wallets.detail.wallet)
}

/// More menu → Archive wallet…: the confirmation. Restore wallet restores at once on a
/// plaintext book; an encrypted book's Restore asks for the passphrase first.
pub fn open(app: &mut App) {
    app.wallets.detail.menu = false;
    let Some(c) = shown(app) else { return };
    let restore = super::actions::is_deprecated(app, &c);
    if restore && !super::encrypted(app) {
        send(app, &c, false, auth(app, ""));
        return;
    }
    app.wallets.detail.archive = Some(ArchiveForm {
        restore,
        ..Default::default()
    });
}

/// The re-authentication every wallet change carries: the passphrase on an encrypted book, the
/// plaintext acknowledgement (given by the confirmation itself) otherwise.
fn auth(app: &App, passphrase: &str) -> Value {
    if super::encrypted(app) {
        json!({"passphrase_secret": passphrase})
    } else {
        json!({"plaintext_change_ack": super::CHANGE_ACK})
    }
}

pub fn close(app: &mut App) {
    app.wallets.detail.archive = None;
}

fn submit(app: &mut App) {
    let Some(c) = shown(app) else { return };
    let Some(f) = app.wallets.detail.archive.as_ref() else {
        return;
    };
    if f.pending {
        return;
    }
    if super::encrypted(app) && f.passphrase.text.is_empty() {
        let msg = t("connections:detail.auth.enterPassphrase");
        if let Some(f) = app.wallets.detail.archive.as_mut() {
            f.error = Some(msg);
        }
        return;
    }
    let archive = !f.restore;
    let auth = auth(app, &f.passphrase.text);
    let ticket = send(app, &c, archive, auth);
    if let Some(f) = app.wallets.detail.archive.as_mut() {
        f.pending = true;
        f.error = None;
        f.ticket = Some(ticket);
    }
}

/// `ui.wallets.update` with `deprecated` alone and its re-authentication, with its own ticket.
fn send(app: &mut App, c: &Conn, archive: bool, auth: Value) -> Ticket {
    let args = json!({
        "wallet": c.id,
        "deprecated": archive,
        "auth_response": auth,
        "expected_scope": app.expected_scope(),
    });
    let ticket = app.send_ticket("ui.wallets.update", args, TAG);
    app.wallets.detail.archives.push(InFlight {
        ticket: ticket.clone(),
        wallet: c.id.clone(),
        label: c.label.clone(),
        archive,
    });
    ticket
}

pub fn on_reply(app: &mut App, r: &Reply) {
    let Some(at) = app
        .wallets
        .detail
        .archives
        .iter()
        .position(|f| f.ticket.answers(app))
    else {
        return;
    };
    let done = app.wallets.detail.archives.swap_remove(at);
    // Only the dialog that sent this request takes its answer.
    let mine = app
        .wallets
        .detail
        .archive
        .as_ref()
        .and_then(|f| f.ticket.as_ref())
        == Some(&done.ticket);
    if let Some(e) = &r.error {
        let msg = if e.is_empty() {
            t("connections:detail.archive.couldNotChange")
        } else {
            e.clone()
        };
        match app.wallets.detail.archive.as_mut().filter(|_| mine) {
            Some(f) => {
                f.pending = false;
                f.error = Some(msg);
            }
            None => app.toast(ToastTone::Error, &msg, None, None),
        }
        return;
    }
    let (title, body) = if done.archive {
        (
            "connections:detail.archive.doneTitle",
            "connections:detail.archive.doneBody",
        )
    } else {
        (
            "connections:detail.archive.restoredTitle",
            "connections:detail.archive.restoredBody",
        )
    };
    app.toast(
        ToastTone::Success,
        &tr(title, &[("label", &done.label)]),
        Some(t(body)),
        Some("wallet-archive"),
    );
    if mine {
        close(app);
    }
    // The flag changes the wallets list, Overview and Refresh all: every screen reads again.
    if app.wallets.detail.wallet == done.wallet {
        super::reload(app);
    } else {
        app.refresh_reads();
    }
}

/// The confirmation dialog.
pub fn mount(app: &App, tk: &Tk, layer: &mut Vec<El>, c: &Conn) {
    let Some(f) = app.wallets.detail.archive.as_ref() else {
        return;
    };
    let (title, body, confirm_key, glyph) = if f.restore {
        (
            "connections:detail.archive.restoreTitle",
            "connections:detail.archive.restoreBody",
            "connections:detail.archive.restore",
            &I::UNDO_2,
        )
    } else {
        (
            "connections:detail.archive.title",
            "connections:detail.archive.body",
            "connections:detail.archive.confirm",
            &I::FILE_ARCHIVE,
        )
    };
    let title = tr(title, &[("label", &c.label)]);
    let mut items = vec![ui::dialog_header(tk, &title, &t(body))];
    if super::encrypted(app) {
        let name = t("connections:detail.reveal.passphrase");
        items.push(ui::group(
            tk,
            vec![
                ui::label(tk, &name),
                ui::input_submit(
                    tk,
                    "wd-archive-pass",
                    &f.passphrase,
                    &name,
                    "",
                    |a| {
                        &mut a
                            .wallets
                            .detail
                            .archive
                            .get_or_insert_with(Default::default)
                            .passphrase
                    },
                    true,
                    submit,
                ),
            ],
        ));
    }
    if let Some(e) = &f.error {
        items.push(crate::ui::error_line(tk, e));
    }
    let mut confirm = button(
        tk,
        "wd-archive-confirm",
        Variant::Default,
        Size::Sm,
        Some(glyph),
        &t(confirm_key),
        !f.pending,
    )
    .busy(f.pending);
    if !f.pending {
        confirm = confirm.on_press(submit);
    }
    items.push(ui::dialog_footer(
        tk,
        vec![
            button(
                tk,
                "wd-archive-cancel",
                Variant::Outline,
                Size::Sm,
                None,
                &t("common:actions.cancel"),
                true,
            )
            .on_press(close),
            confirm,
        ],
    ));
    ui::dialog(
        app,
        tk,
        layer,
        "wd-archive-dialog",
        tk.r(28.0),
        &title,
        rune::col().w_full().gap(tk.r(1.0)).children(items),
        close,
    );
}

/// The Status card's rows for an archived wallet: what archiving means, with Restore, and an
/// amber row while it still holds bitcoin. Nothing for an active wallet.
pub fn status_rows(app: &App, tk: &Tk, c: &Conn) -> Vec<El> {
    if !super::actions::is_deprecated(app, c) {
        return Vec::new();
    }
    let mut rows = vec![ui::status_row(
        tk,
        "wd-status-archived",
        &I::FILE_ARCHIVE,
        tk.muted_fg,
        text(t("connections:detail.archive.rowTitle"))
            .font(tk.tsm(400.0))
            .color(tk.fg),
        vec![ui::status_detail(
            tk,
            t("connections:detail.archive.rowBody"),
            tk.muted_fg,
        )],
        vec![
            button(
                tk,
                "wd-status-restore",
                Variant::Outline,
                Size::Xs,
                Some(&I::UNDO_2),
                &t("connections:detail.archive.restore"),
                true,
            )
            .on_press(open),
        ],
    )];
    if c.balance > 0.0 {
        let (_, _, ink) = ui::amber(tk);
        let amount = if app.prefs.hide_sensitive() {
            crate::ui::hidden_amount()
        } else {
            super::btc(c.balance, 8, false)
        };
        rows.push(
            ui::status_row(
                tk,
                "wd-status-archived-funds",
                &I::TRIANGLE_ALERT,
                ink,
                text(tr(
                    "connections:detail.archive.holdsTitle",
                    &[("amount", &amount)],
                ))
                .font(tk.tsm(400.0))
                .color(ink)
                .wrap(),
                vec![ui::status_detail(
                    tk,
                    t("connections:detail.archive.holdsBody"),
                    tk.muted_fg,
                )],
                vec![],
            )
            .role("status"),
        );
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn reply(error: Option<&str>) -> Reply {
        Reply {
            kind: "ui.wallets.update".into(),
            data: json!({}),
            error: error.map(str::to_owned),
            error_detail: Value::Null,
            elapsed: Default::default(),
        }
    }

    fn page() -> App {
        let mut app = crate::app::tests::quiet_app();
        let snapshot = Reply {
            kind: "ui.overview.snapshot".into(),
            data: json!({"connections": [{"id": "w1", "label": "Spending", "kind": "address"}]}),
            ..reply(None)
        };
        app.reads.insert("ui.overview.snapshot".into(), snapshot);
        app.wallets.detail.wallet = "w1".into();
        app
    }

    fn sent(app: &mut App, send: fn(&mut App)) -> String {
        let before: Vec<String> = app.pending.keys().cloned().collect();
        send(app);
        app.pending
            .keys()
            .find(|id| !before.contains(id))
            .cloned()
            .expect("a request")
    }

    /// Codex review on #999: an archive answered after its dialog was closed and reopened
    /// neither fails nor closes the reopened dialog; that dialog's own answer does.
    #[test]
    fn an_archive_answer_reaches_only_the_dialog_that_sent_it() {
        let mut app = page();
        open(&mut app);
        let first = sent(&mut app, submit);
        close(&mut app);
        open(&mut app);
        let second = sent(&mut app, submit);
        app.deliver_as(TAG, &first, reply(Some("refused")));
        let f = app
            .wallets
            .detail
            .archive
            .as_ref()
            .expect("the reopened dialog");
        assert!(
            f.pending && f.error.is_none(),
            "the old failure is not this dialog's"
        );
        app.deliver_as(TAG, &second, reply(None));
        assert!(
            app.wallets.detail.archive.is_none(),
            "its own answer closes it"
        );
        assert!(app.wallets.detail.archives.is_empty());
    }

    /// Answers out of order: the reopened dialog's failure lands on it even while the first
    /// request is still outstanding (a queue matched by tag gave it to the first one).
    #[test]
    fn an_out_of_order_answer_still_finds_its_dialog() {
        let mut app = page();
        open(&mut app);
        let first = sent(&mut app, submit);
        close(&mut app);
        open(&mut app);
        let second = sent(&mut app, submit);
        app.deliver_as(TAG, &second, reply(Some("refused")));
        let f = app
            .wallets
            .detail
            .archive
            .as_ref()
            .expect("the reopened dialog");
        assert!(!f.pending, "its own answer ended it");
        assert_eq!(f.error.as_deref(), Some("refused"));
        app.deliver_as(TAG, &first, reply(None));
        assert!(
            app.wallets.detail.archive.is_some(),
            "the first request's success does not close the reopened dialog"
        );
    }

    /// CodeRabbit on #999: leaving the wallet's page keeps the request in flight, so its
    /// answer still shows the toast and refreshes the screens.
    #[test]
    fn an_archive_answer_arrives_after_leaving_the_page() {
        let mut app = page();
        open(&mut app);
        let id = sent(&mut app, submit);
        app.wallets.detail.leave();
        assert!(
            app.wallets.detail.archive.is_none(),
            "the dialog starts over"
        );
        let toasts = app.toasts.len();
        app.deliver_as(TAG, &id, reply(None));
        assert!(
            app.wallets.detail.archives.is_empty(),
            "its answer was taken"
        );
        assert_eq!(app.toasts.len(), toasts + 1, "the success toast shows");
    }

    /// On a plaintext book Restore sends at once, carrying the plaintext acknowledgement the
    /// backend asks of every wallet change; Archive carries it after its confirmation.
    #[test]
    fn a_plaintext_book_acknowledges_archive_and_restore() {
        let mut app = page();
        open(&mut app);
        let archived = sent(&mut app, submit);
        let args = &app.sent_args[&archived];
        assert_eq!(args["deprecated"], true);
        assert_eq!(
            args["auth_response"]["plaintext_change_ack"],
            super::super::CHANGE_ACK
        );
        assert!(args.get("label").is_none());

        let mut app = page();
        // An archived wallet: the page's wallet row says so.
        app.wallets.detail.wallets = super::super::Read::Ready(vec![
            json!({"id": "w1", "label": "Spending", "deprecated": true}),
        ]);
        let id = sent(&mut app, open);
        assert!(
            app.wallets.detail.archive.is_none(),
            "no confirmation to restore"
        );
        let args = &app.sent_args[&id];
        assert_eq!(args["deprecated"], false);
        assert_eq!(
            args["auth_response"]["plaintext_change_ack"],
            super::super::CHANGE_ACK
        );
    }

    /// On an encrypted book Archive and Restore both ask for the passphrase and send it.
    #[test]
    fn an_encrypted_book_asks_for_the_passphrase() {
        let mut app = page();
        app.wallets.detail.encrypted = true;
        app.wallets.detail.wallets = super::super::Read::Ready(vec![
            json!({"id": "w1", "label": "Spending", "deprecated": true}),
        ]);
        let before = app.pending.len();
        open(&mut app);
        let f = app
            .wallets
            .detail
            .archive
            .as_ref()
            .expect("the restore dialog");
        assert!(f.restore);
        assert_eq!(
            app.pending.len(),
            before,
            "nothing sent before the passphrase"
        );
        submit(&mut app);
        assert!(
            app.wallets.detail.archive.as_ref().unwrap().error.is_some(),
            "an empty passphrase is refused"
        );
        app.wallets.detail.archive.as_mut().unwrap().passphrase = TextEdit::new("secret");
        let id = sent(&mut app, submit);
        let args = &app.sent_args[&id];
        assert_eq!(args["deprecated"], false);
        assert_eq!(args["auth_response"]["passphrase_secret"], "secret");
    }
}
