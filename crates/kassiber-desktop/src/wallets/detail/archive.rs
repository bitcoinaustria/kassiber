//! Archiving a wallet (the stored `deprecated` flag): Refresh all and background refresh skip
//! it; its history stays in the books and reports, and it can still be refreshed by hand.
//! The page's More menu archives it after one confirmation and restores it at once; neither
//! needs re-authentication (docs/reference/daemon.md). An archived wallet's Status card says
//! so instead of asking for a backend or a sync, and warns when it still holds bitcoin.

use rune::{El, text};
use serde_json::json;

use super::ui;
use crate::app::{App, Reply, ToastTone};
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};
use crate::wallets::conn::Conn;

/// The Archive confirmation.
#[derive(Default)]
pub struct ArchiveForm {
    /// Which opening of the dialog this is (`State::dialogs`).
    pub serial: u64,
    pub error: Option<String>,
    pub pending: bool,
}

const TAG: &str = "wallets.detail.archive";

fn shown(app: &App) -> Option<Conn> {
    crate::wallets::conn::find(app, &app.wallets.detail.wallet)
}

/// More menu → Archive wallet…: the confirmation; Restore wallet restores at once.
pub fn open(app: &mut App) {
    app.wallets.detail.menu = false;
    let Some(c) = shown(app) else { return };
    if super::actions::is_deprecated(app, &c) {
        send(app, &c, false, 0);
        return;
    }
    let d = &mut app.wallets.detail;
    d.dialogs += 1;
    d.archive = Some(ArchiveForm {
        serial: d.dialogs,
        ..Default::default()
    });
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
    let serial = f.serial;
    if send(app, &c, true, serial)
        && let Some(f) = app.wallets.detail.archive.as_mut()
    {
        f.pending = true;
        f.error = None;
    }
}

/// `ui.wallets.update` with `deprecated` alone (no re-authentication); `serial` is the dialog
/// opening it came from (0 for a restore, which has none).
fn send(app: &mut App, c: &Conn, archive: bool, serial: u64) -> bool {
    let args = json!({
        "wallet": c.id,
        "deprecated": archive,
        "expected_scope": app.expected_scope(),
    });
    if app.send("ui.wallets.update", args, TAG).is_none() {
        return false;
    }
    let next = if archive { "archive" } else { "restore" };
    super::actions::asked(app, TAG, c, next.to_owned(), serial);
    true
}

pub fn on_reply(app: &mut App, r: &Reply) {
    let Some(asked) = super::actions::take_asked(app, TAG) else {
        return;
    };
    let archive = asked.next_label == "archive";
    let mine = app.wallets.detail.wallet == asked.wallet
        && app
            .wallets
            .detail
            .archive
            .as_ref()
            .is_some_and(|f| f.serial == asked.serial);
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
    let (title, body) = if archive {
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
        &tr(title, &[("label", &asked.label)]),
        Some(t(body)),
        Some("wallet-archive"),
    );
    if mine {
        close(app);
    }
    // The flag changes the wallets list, Overview and Refresh all: every screen reads again.
    if app.wallets.detail.wallet == asked.wallet {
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
