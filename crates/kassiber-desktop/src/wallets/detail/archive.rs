//! Archiving a wallet (the stored `deprecated` flag): Refresh all and background refresh skip
//! it; its history stays in the books and reports, and it can still be refreshed by hand.
//! The page's More menu archives it after one confirmation and restores it at once.
//! An archived wallet's Status card says so instead of
//! asking for a backend or a sync, and warns when it still holds bitcoin.

use rune::{El, text};
use serde_json::json;

use super::ui;
use crate::app::{App, Reply, Ticket, ToastTone};
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};
use crate::wallets::conn::Conn;

/// The archive confirmation.
#[derive(Default)]
pub struct ArchiveForm {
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

/// Confirm archiving. Restoring is immediate.
pub fn open(app: &mut App) {
    app.wallets.detail.menu = false;
    let Some(c) = shown(app) else { return };
    if super::actions::is_deprecated(app, &c) {
        send(app, &c, false);
        return;
    }
    app.wallets.detail.archive = Some(ArchiveForm::default());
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
    let ticket = send(app, &c, true);
    if let Some(f) = app.wallets.detail.archive.as_mut() {
        f.pending = true;
        f.error = None;
        f.ticket = Some(ticket);
    }
}

/// `ui.wallets.update` with `deprecated` alone, with its own ticket.
fn send(app: &mut App, c: &Conn, archive: bool) -> Ticket {
    let args = json!({
        "wallet": c.id,
        "deprecated": archive,
        "expected_wallet_id": c.id,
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
    let title = tr("connections:detail.archive.title", &[("label", &c.label)]);
    let mut items = vec![ui::dialog_header(
        tk,
        &title,
        &t("connections:detail.archive.body"),
    )];
    if let Some(e) = &f.error {
        items.push(crate::ui::error_line(tk, e));
    }
    let mut confirm = button(
        tk,
        "wd-archive-confirm",
        Variant::Default,
        Size::Sm,
        Some(&I::FILE_ARCHIVE),
        &t("connections:detail.archive.confirm"),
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

/// The title bar's flag beside an archived wallet's name. It only informs.
pub(crate) fn flag(app: &App, tk: &Tk, narrow: bool) -> Option<El> {
    if !super::super::tree::allowed(app) || super::super::focused(app) {
        return None;
    }
    let c = super::current(app)?;
    if c.is_backend() || !super::actions::is_deprecated(app, &c) {
        return None;
    }
    let label = t("connections:detail.archive.rowTitle");
    let status = if c.balance > 0. {
        t("connections:workspace.archivedWithFunds")
    } else {
        label.clone()
    };
    let help = format!("{status} · {}", t("connections:detail.archive.rowBody"));
    Some(
        rune::row()
            .key("wd-archive-flag")
            .ml(tk.r(0.55))
            .center_y()
            .gap(tk.r(0.28))
            .role("status")
            .label(help.clone())
            .help(help)
            .child(crate::ui::ic(&I::FILE_ARCHIVE, tk.r(0.9), tk.muted_fg).a11y_hidden())
            .children((!narrow).then(|| text(label).font(tk.txs(450.)).color(tk.muted_fg))),
    )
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

    #[test]
    fn archive_and_restore_bind_the_selected_source() {
        let mut app = page();
        open(&mut app);
        let archived = sent(&mut app, submit);
        let args = &app.sent_args[&archived];
        assert_eq!(args["deprecated"], true);
        assert_eq!(args["expected_wallet_id"], "w1");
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
        assert_eq!(args["expected_wallet_id"], "w1");
    }

    #[test]
    fn an_encrypted_book_restores_without_an_extra_prompt() {
        let mut app = page();
        app.wallets.detail.encrypted = true;
        app.wallets.detail.wallets = super::super::Read::Ready(vec![
            json!({"id": "w1", "label": "Spending", "deprecated": true}),
        ]);
        let id = sent(&mut app, open);
        let args = &app.sent_args[&id];
        assert_eq!(args["deprecated"], false);
        assert!(args.get("auth_response").is_none());
    }
}
