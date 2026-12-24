//! A bank statement found in the preview: the account it is from and the same
//! import as the bank statements panel (`provenance::sof::bank`).
use rune::{El, TextEdit, col, row, text};
use serde_json::json;

use super::{State, completed, selection};
use crate::app::{App, Reply, ToastTone};
use crate::i18n::t;
use crate::icons as I;
use crate::provenance::sof::{self, bank, kit};
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};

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

    /// `needs_account`: a CSV does not say which account it is from, CAMT.053 does.
    pub(super) fn view(&self, tk: &Tk, needs_account: bool) -> El {
        let note = |s: String| text(s).font(tk.txs(400.)).color(tk.muted_fg).wrap();
        let mut form = col().w_full().max_w(tk.r(28.)).gap(tk.r(0.5));
        if needs_account {
            let label = t("sourceFunds:bank.accountLabel");
            form = form
                .child(kit::field(
                    tk,
                    &label,
                    kit::input(
                        tk,
                        "inbox-statement-account",
                        &self.account,
                        &label,
                        &t("sourceFunds:bank.accountPlaceholder"),
                        |a| {
                            let inbox = &mut a.wallets.imports.inbox;
                            &mut inbox.statement.as_mut().expect("statement form").account
                        },
                        tk.r(2.),
                    ),
                ))
                .child(note(t("sourceFunds:bank.accountHelp")));
        }
        form = form.child(note(t("connections:inbox.statementNote")));
        if let Some(error) = &self.error {
            form = form.child(
                text(error.clone())
                    .font(tk.tsm(400.))
                    .color(tk.destructive)
                    .role("alert")
                    .wrap(),
            );
        }
        form.child(
            row().child(
                button(
                    tk,
                    "inbox-statement-import",
                    Variant::Default,
                    Size::Sm,
                    Some(&I::FILE_UP),
                    &t("sourceFunds:bank.import"),
                    true,
                )
                .on_press(submit),
            ),
        )
    }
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
    if let Some(form) = inbox.statement.take() {
        completed(app, form.index);
    }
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
