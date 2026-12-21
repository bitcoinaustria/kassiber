//! Moving a book is a local database operation. The daemon owns the plan and verifies the copy.
use super::{Dialog, dialogs, kit};
use crate::app::{App, Reply, Ticket, ToastOptions, ToastTone};
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::txdetail::widgets::{Size, Variant, button, field, form_kit};
use crate::ui::ic;
use rune::{El, TextEdit, col, row, text};
use rune_kit::TextInput;
use serde_json::{Value, json};

const PLAINTEXT_MOVE_ACK: &str = "MOVE BOOK";

#[derive(Default)]
pub(super) struct Form {
    scope: Value,
    plan: Value,
    ticket: Option<Ticket>,
    name: TextEdit,
    pass: TextEdit,
    repeat: TextEdit,
    auth: TextEdit,
    review: bool,
    confirmed: bool,
    encrypted: bool,
}

pub(super) fn request(a: &mut App, id: &str) {
    let scope = a.expected_scope();
    if a.locked
        || a.demo.active.is_some()
        || a.onboarding.seed_explicit
        || scope["profile_id"] != id
        || a.reports.books.submitting
    {
        return;
    }
    let ticket = a.send_ticket(
        "ui.profiles.separate_plan",
        json!({"expected_scope":scope}),
        "reports.books.move_plan",
    );
    let b = &mut a.reports.books;
    b.popup = None;
    b.error = None;
    b.dialog = Some(Dialog::Separate);
    b.separate = Form {
        scope,
        ticket: Some(ticket),
        encrypted: a.encrypted,
        ..Default::default()
    };
}

pub(super) fn reply(a: &mut App, tag: &str, r: &Reply) {
    if !a
        .reports
        .books
        .separate
        .ticket
        .as_ref()
        .is_some_and(|ticket| ticket.answers(a))
    {
        return;
    }
    let b = &mut a.reports.books;
    b.separate.ticket = None;
    b.submitting = false;
    if r.error.is_some() {
        let key = match r.error_detail["code"].as_str().unwrap_or_default() {
            "move_chats" => "chats",
            "move_files" => "files",
            "move_config" => "config",
            "move_grants" => "grants",
            "move_interrupted" => "interrupted",
            "project_exists" => "exists",
            "stale_context" => "stale",
            "local_auth_rate_limited" => "retryLater",
            "local_auth_denied" | "auth_required" => "authFailed",
            _ => "failed",
        };
        b.separate.confirmed = false;
        b.error = Some(if key == "retryLater" {
            crate::app::unlock_failure(r)
        } else {
            t(&format!("onboarding:books.move.{key}"))
        });
        if matches!(key, "authFailed" | "retryLater") {
            b.separate.auth = TextEdit::new("");
        } else if key == "exists" {
            b.separate.review = false;
        } else {
            b.separate = Default::default();
        }
    } else if tag == "reports.books.move_plan" {
        b.separate.plan = r.data.clone();
    } else {
        dialogs::close(a);
        let cleanup = r.data["cleanup_required"] == true;
        a.toast_opts(
            if cleanup {
                ToastTone::Warning
            } else {
                ToastTone::Success
            },
            &t("onboarding:books.move.done"),
            cleanup.then(|| t("onboarding:books.move.cleanup")),
            None,
            vec![],
            ToastOptions {
                sticky: cleanup,
                plain_body: true,
                ..Default::default()
            },
        );
    }
}

fn submit(a: &mut App) {
    let b = &a.reports.books;
    let f = &b.separate;
    if b.dialog != Some(Dialog::Separate)
        || b.submitting
        || f.ticket.is_some()
        || !f.plan["revision"].is_string()
        || f.scope != a.expected_scope()
        || f.encrypted != a.encrypted
        || a.locked
    {
        return;
    }
    let name = f.name.text.trim();
    if name.is_empty()
        || f.pass.text.chars().count() < 12
        || f.pass.text.trim().is_empty()
        || f.pass.text != f.repeat.text
    {
        a.reports.books.error = Some(t("onboarding:books.move.invalid"));
        return;
    }
    if !f.review {
        a.reports.books.separate.review = true;
        a.reports.books.error = None;
        return;
    }
    let auth = if f.encrypted && !f.auth.text.is_empty() {
        json!({"passphrase_secret":f.auth.text})
    } else if !f.encrypted && f.confirmed {
        json!({"plaintext_move_ack":PLAINTEXT_MOVE_ACK})
    } else {
        a.reports.books.error = Some(t("onboarding:books.move.authMissing"));
        return;
    };
    let args = json!({"name":name,"revision":f.plan["revision"],"confirm_profile":f.plan["label"],
        "expected_scope":f.scope,"confirm":"MOVE","new_passphrase_secret":f.pass.text,"auth_response":auth});
    let ticket = a.send_ticket("ui.profiles.separate", args, "reports.books.move");
    let b = &mut a.reports.books;
    b.submitting = true;
    b.separate.ticket = Some(ticket);
    b.error = None;
}

fn input(
    app: &App,
    tk: &Tk,
    key: &'static str,
    label: &str,
    secure: bool,
    edit: fn(&mut Form) -> &mut TextEdit,
    current: &TextEdit,
) -> El {
    let i = TextInput::new(current)
        .label(label.to_owned())
        .height(tk.r(2.25))
        .text_style(tk.tsm(400.))
        .disabled(app.reports.books.submitting);
    let i = match key {
        "move-name" => i.leading_icon(crate::shell::books::folder(true)),
        "move-pass" => i.secure().placeholder(t("onboarding:books.move.minimum")),
        _ if secure => i.secure(),
        _ => i,
    };
    kit::labelled(
        tk,
        label,
        field(
            tk,
            i.on_edit(move |a: &mut App| edit(&mut a.reports.books.separate))
                .build(&form_kit(tk))
                .key(key)
                .w_full(),
        ),
    )
}

fn heading(tk: &Tk, title: &str, plan: &Value) -> El {
    let count = |key: &str| {
        tc(
            &format!("onboarding:books.move.{key}"),
            plan["counts"][key].as_u64().unwrap_or_default() as usize,
            &[],
        )
    };
    let subtitle = ["wallets", "transactions", "attachments"]
        .map(count)
        .join("  ·  ");
    row()
        .w_full()
        .center_y()
        .gap(tk.r(0.875))
        .pr(tk.r(1.75))
        .child(
            row()
                .size(tk.r(2.75), tk.r(2.75))
                .center()
                .radius(tk.r(0.625))
                .fill(tk.chart_btc.alpha(0.11))
                .child(ic(
                    &I::BOOK_OPEN,
                    tk.r(1.375),
                    if tk.dark { tk.chart_btc } else { tk.warn.text },
                )),
        )
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(tk.r(0.25))
                .child(
                    text(title.to_owned())
                        .role("heading")
                        .font(tk.tlg(600.))
                        .color(tk.fg)
                        .wrap_anywhere()
                        .w_full(),
                )
                .child(kit::note(tk, &subtitle)),
        )
}

fn detail(tk: &Tk, icon: &'static rune::Icon, key: &str) -> El {
    row()
        .w_full()
        .items_start()
        .gap(tk.r(0.625))
        .child(ic(icon, tk.r(1.), tk.muted_fg).mt(tk.r(0.125)))
        .child(
            text(t(key))
                .font(tk.tsm(400.))
                .color(tk.muted_fg)
                .wrap()
                .grow(1.)
                .min_w(0.),
        )
}

fn fields(app: &App, tk: &Tk, f: &Form) -> El {
    let pass = input(
        app,
        tk,
        "move-pass",
        &t("onboarding:books.move.pass"),
        true,
        |s| &mut s.pass,
        &f.pass,
    );
    let repeat = input(
        app,
        tk,
        "move-repeat",
        &t("onboarding:books.move.repeat"),
        true,
        |s| &mut s.repeat,
        &f.repeat,
    );
    let both = if app.shell.window_w > 0. && app.shell.window_w < tk.r(32.) {
        col().w_full().gap(tk.r(0.875)).child(pass).child(repeat)
    } else {
        let half = |field| col().w(0.).grow(1.).min_w(0.).child(field);
        row()
            .w_full()
            .gap(tk.r(0.875))
            .child(half(pass))
            .child(half(repeat))
    };
    col()
        .w_full()
        .gap(tk.r(1.125))
        .child(
            col()
                .w_full()
                .gap(tk.r(0.375))
                .child(input(
                    app,
                    tk,
                    "move-name",
                    &t("onboarding:books.move.name"),
                    false,
                    |s| &mut s.name,
                    &f.name,
                ))
                .child(kit::note(tk, &t("onboarding:books.move.public"))),
        )
        .child(both)
        .child(detail(tk, &I::SERVER, "onboarding:books.move.excluded"))
}

fn review(app: &App, tk: &Tk, f: &Form) -> El {
    let source = app
        .read("ui.projects.list")
        .and_then(|v| v["projects"].as_array())
        .and_then(|projects| {
            projects
                .iter()
                .find(|p| crate::onboarding::current_project(p, app.daemon.data_root()))
        })
        .and_then(|p| p["name"].as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| t("onboarding:books.sets.local"));
    let folder = |key: &str, name: &str, encrypted: bool, target: bool| {
        row()
            .w(0.)
            .grow(1.)
            .min_w(0.)
            .center_y()
            .gap(tk.r(0.625))
            .child(ic(
                crate::shell::books::folder(encrypted),
                tk.r(1.375),
                if target && tk.dark {
                    tk.chart_btc
                } else {
                    tk.muted_fg
                },
            ))
            .child(
                col()
                    .min_w(0.)
                    .grow(1.)
                    .gap(tk.r(0.125))
                    .child(kit::note(tk, &t(key)))
                    .child(
                        text(name.to_owned())
                            .font(tk.tbase(500.))
                            .color(tk.fg)
                            .wrap_anywhere()
                            .w_full(),
                    ),
            )
    };
    let route = row()
        .w_full()
        .center_y()
        .gap(tk.r(1.))
        .padding(tk.r(1.))
        .radius(tk.r(0.75))
        .fill(tk.muted.alpha(0.5))
        .child(folder(
            "onboarding:books.move.from",
            &source,
            f.encrypted,
            false,
        ))
        .child(ic(&I::ARROW_RIGHT, tk.r(1.), tk.muted_fg))
        .child(folder(
            "onboarding:books.move.to",
            f.name.text.trim(),
            true,
            true,
        ));
    let mut info = col().w_full().gap(tk.r(0.75)).child(detail(
        tk,
        &I::SHIELD_CHECK,
        "onboarding:books.move.effects",
    ));
    if f.plan["files"].as_u64().unwrap_or_default() > 0 {
        info = info.child(detail(
            tk,
            &I::PAPERCLIP,
            "onboarding:books.move.localFiles",
        ));
    }
    info = info.child(detail(tk, &I::FILE_TEXT, "onboarding:books.move.share"));
    let confirm = if f.encrypted {
        input(
            app,
            tk,
            "move-auth",
            &t("onboarding:books.move.oldPass"),
            true,
            |s| &mut s.auth,
            &f.auth,
        )
    } else {
        let label = t("onboarding:books.move.ack");
        crate::wallets::detail::ui::checkbox_row(
            tk,
            "move-auth",
            f.confirmed,
            !app.reports.books.submitting,
            &label,
            text(label.clone())
                .font(tk.tsm(500.))
                .color(tk.fg)
                .wrap()
                .grow(1.)
                .min_w(0.),
            |a| {
                let f = &mut a.reports.books.separate;
                f.confirmed = !f.confirmed;
            },
        )
    };
    col()
        .w_full()
        .gap(tk.r(1.25))
        .child(route)
        .child(info)
        .child(confirm)
}

fn back(a: &mut App) {
    let b = &mut a.reports.books;
    if b.submitting {
        return;
    }
    if b.separate.review {
        b.separate.review = false;
        b.separate.confirmed = false;
        b.separate.auth = TextEdit::new("");
        b.error = None;
    } else {
        dialogs::close(a);
    }
}

pub(super) fn mount(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    let b = &app.reports.books;
    let f = &b.separate;
    let ready = f.plan["revision"].is_string();
    let title = if let Some(name) = f.plan["label"].as_str() {
        tr("onboarding:books.move.heading", &[("name", name)])
    } else {
        t("onboarding:books.move.title")
    };
    let mut body = col().w_full().gap(tk.r(1.375));
    if ready {
        body = body.child(heading(tk, &title, &f.plan)).child(if f.review {
            review(app, tk, f)
        } else {
            fields(app, tk, f)
        });
    } else {
        body = body.child(
            text(title.clone())
                .role("heading")
                .font(tk.tlg(600.))
                .color(tk.fg)
                .pr(tk.r(2.))
                .wrap(),
        );
        if f.ticket.is_some() {
            body = body.child(kit::note(tk, &t("onboarding:books.move.loading")));
        }
    }
    if let Some(err) = &b.error {
        body = body.child(kit::error_box(tk, err));
    }
    let mut actions = row()
        .w_full()
        .justify_between()
        .center_y()
        .pt(tk.r(1.))
        .border_sides([1., 0., 0., 0.], tk.border)
        .child(
            button(
                tk,
                "move-cancel",
                Variant::Ghost,
                Size::Sm,
                None,
                &t(if f.review {
                    "common:actions.back"
                } else {
                    "common:actions.cancel"
                }),
                !b.submitting,
            )
            .on_press(back),
        );
    if ready {
        let label = t(if b.submitting {
            "onboarding:books.move.running"
        } else if f.review {
            "onboarding:books.move.submit"
        } else {
            "onboarding:books.move.review"
        });
        let enabled = !b.submitting
            && (!f.review
                || if f.encrypted {
                    !f.auth.text.is_empty()
                } else {
                    f.confirmed
                });
        let next = button(
            tk,
            "move-next",
            Variant::Default,
            Size::Sm,
            None,
            &label,
            enabled,
        );
        actions = actions.child(if enabled { next.on_press(submit) } else { next });
    }
    let key = if !ready {
        "books-move-plan"
    } else if f.review {
        "books-move-review"
    } else {
        "books-move"
    };
    kit::dialog_scroll(
        app,
        tk,
        layer,
        key,
        &title,
        &t("onboarding:books.move.description"),
        tk.r(33.),
        body.child(actions),
        dialogs::close,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, inject, quiet_app};

    fn draft(encrypted: bool) -> App {
        let mut a = quiet_app();
        a.onboarding.identity = Some(Default::default());
        let id = inject(&mut a, "ui.profiles.snapshot", "app.profiles");
        answer(
            &mut a,
            &id,
            "ui.profiles.snapshot",
            json!({"activeProfileId":"p","activeWorkspaceId":"w","workspaces":[{"id":"w","profiles":[{"id":"p"},{"id":"other"}]}]}),
        );
        a.pump();
        a.encrypted = encrypted;
        a.reports.books.dialog = Some(Dialog::Separate);
        a.reports.books.separate = Form {
            scope: a.expected_scope(),
            plan: json!({"label":"One","revision":"reviewed"}),
            name: TextEdit::new("New"),
            pass: TextEdit::new("test new password"),
            repeat: TextEdit::new("test new password"),
            encrypted,
            ..Default::default()
        };
        a
    }

    #[test]
    fn review_is_required_and_back_resets_consent() {
        let mut a = draft(false);
        submit(&mut a);
        assert!(a.reports.books.separate.review);
        submit(&mut a);
        assert!(!a.reports.books.submitting);
        a.reports.books.separate.confirmed = true;
        back(&mut a);
        assert!(!a.reports.books.separate.confirmed);
        submit(&mut a);
        a.reports.books.separate.confirmed = true;
        submit(&mut a);
        assert!(a.sent.iter().any(|(k, args)| k == "ui.profiles.separate"
            && args["auth_response"]["plaintext_move_ack"] == "MOVE BOOK"
            && args["revision"] == "reviewed"));
    }

    #[test]
    fn new_passphrase_never_authorizes_removal_from_the_source() {
        let mut a = draft(true);
        submit(&mut a);
        a.reports.books.separate.confirmed = true;
        submit(&mut a);
        assert!(!a.reports.books.submitting);
        a.reports.books.separate.auth = TextEdit::new("source password");
        submit(&mut a);
        assert!(a.sent.iter().any(|(k, args)| k == "ui.profiles.separate"
            && args["auth_response"]["passphrase_secret"] == "source password"
            && args["new_passphrase_secret"] == "test new password"));
    }
}
