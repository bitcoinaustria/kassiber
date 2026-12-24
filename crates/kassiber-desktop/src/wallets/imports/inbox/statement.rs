//! A bank statement found in the preview: the account it is from and the same
//! import as the bank statements panel (`provenance::sof::bank`), in a dialog of its own.
use rune::{El, TextEdit, col, row, text};
use serde_json::json;

use super::{State, batch, selection};
use crate::app::{App, Reply, ToastTone};
use crate::i18n::t;
use crate::icons as I;
use crate::provenance::sof::{self, bank, kit};
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button_busy};
use crate::wallets::detail::ui;

const TAG: &str = "wallets.inbox.statement";

pub(super) struct Form {
    pub index: usize,
    pub account: TextEdit,
    error: Option<String>,
}

impl Form {
    pub(super) fn new(index: usize) -> Self {
        Self {
            index,
            account: TextEdit::default(),
            error: None,
        }
    }
}

fn close(app: &mut App) {
    let st = &mut app.wallets.imports.inbox;
    if st.applying.is_none() {
        st.statement = None;
    }
}

pub(super) fn dialog(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    let st = &app.wallets.imports.inbox;
    let Some(form) = &st.statement else { return };
    let Some(item) = st.item(form.index).filter(|_| !app.prefs.hide_sensitive()) else {
        return;
    };
    let title = t("connections:inbox.statement");
    let mut body =
        col()
            .w_full()
            .gap(tk.r(1.))
            .child(ui::dialog_header(tk, &title, &super::list::name(item)));
    // A CSV does not say which account it is from, CAMT.053 does.
    if item.format == "bank_csv" {
        let label = t("sourceFunds:bank.accountLabel");
        body = body.child(kit::field(
            tk,
            &label,
            kit::input(
                tk,
                "inbox-statement-account",
                &form.account,
                &label,
                &t("sourceFunds:bank.accountPlaceholder"),
                |a| {
                    let st = &mut a.wallets.imports.inbox;
                    let form = st.statement.get_or_insert_with(|| Form::new(0));
                    &mut form.account
                },
                tk.r(2.),
            ),
        ));
    }
    body = body.child(ui::helper(tk, &t("connections:inbox.statementNote")));
    if let Some(error) = &form.error {
        body = body.child(
            text(error.clone())
                .font(tk.tsm(400.))
                .color(tk.destructive)
                .role("alert")
                .wrap(),
        );
    }
    let busy = st.applying.is_some();
    let mut import = button_busy(
        tk,
        "inbox-statement-import",
        Variant::Default,
        Size::Sm,
        busy,
        Some(&I::FILE_UP),
        &t("sourceFunds:bank.import"),
        !busy,
    );
    if !busy {
        import = import.on_press(submit);
    }
    body = body.child(row().w_full().justify_end().child(import));
    ui::dialog(
        app,
        tk,
        layer,
        "inbox-statement",
        tk.r(28.),
        &title,
        body,
        close,
    );
}

pub(super) fn submit(app: &mut App) {
    let Some(form) = &app.wallets.imports.inbox.statement else {
        return;
    };
    let account = form.account.text.trim().to_owned();
    let Some(selection) = selection(app, form.index) else {
        return;
    };
    let mut args = json!({"inbox":selection,"expected_scope":app.expected_scope()});
    if !account.is_empty() {
        args["account"] = json!(account);
    }
    let ticket = app.send_ticket(bank::IMPORT, args, TAG);
    let inbox = &mut app.wallets.imports.inbox;
    inbox.applying = Some(ticket);
    if let Some(form) = &mut inbox.statement {
        form.error = None;
    }
}

pub(super) fn reply(app: &mut App, tag: &str, r: &Reply) -> bool {
    if tag != TAG {
        return false;
    }
    let State { applying, .. } = &app.wallets.imports.inbox;
    if !applying.as_ref().is_some_and(|ticket| ticket.answers(app)) {
        return true;
    }
    let inbox = &mut app.wallets.imports.inbox;
    inbox.applying = None;
    if let Some(error) = &r.error {
        match &mut inbox.statement {
            Some(form) => form.error = Some(error.clone()),
            // The page was left: say it where the owner is now.
            None => app.toast(
                ToastTone::Error,
                &t("sourceFunds:bank.title"),
                Some(error.clone()),
                Some("inbox-statement"),
            ),
        }
        return true;
    }
    if let Some(form) = inbox.statement.take()
        && let Some(key) = inbox.item(form.index).map(super::Item::key)
    {
        inbox.complete(key);
    }
    batch::renew(app);
    // The bank statements panel keeps its reads while another page is open.
    sof::invalidate(app);
    app.toast(
        ToastTone::Success,
        &t("sourceFunds:bank.title"),
        Some(bank::import_message(&r.data)),
        Some("inbox-statement"),
    );
    true
}
