//! A single transaction's exclusion is a draft change. Its optional reason belongs
//! to the edit event, so it never overwrites a note or changes classification.
use rune::{El, TextEdit, Tx, col, row, text};
use rune_kit::{Placement, TextInput};
use serde_json::{Value, json};

use super::{Open, Select, widgets};
use crate::app::{App, Reply, Ticket, ToastTone};
use crate::i18n::t;
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::{self, ic, popup::TriggerExt};

pub(super) const TAG: &str = "txd.exclusion_reason";
const HISTORY: &str = "ui.transactions.history";

pub(super) enum OlderExclusion {
    Pending { ticket: Ticket, generation: u64 },
    Reason(String),
}

pub(super) fn toggle(o: &mut Open) {
    if !o.saving {
        o.draft.excluded = !o.draft.excluded;
        o.save_error = None;
        o.exclude_reason = TextEdit::new("");
        o.set_select(None);
    }
}

pub fn error_text(reply: &crate::app::Reply) -> Option<String> {
    let err = reply.error.as_ref()?;
    if reply.error_detail["code"] == "conflict"
        && reply.error_detail["details"]["review_id"].is_string()
        && reply.error_detail["details"]["component_id"].is_string()
    {
        Some(t("transactions:sheet.banner.reviewBlocked"))
    } else {
        Some(err.clone())
    }
}

pub fn add_reason(args: &mut Value, edit: &TextEdit) {
    let reason = edit.text.trim();
    if !reason.is_empty() {
        args["reason"] = json!(reason);
    }
}

pub fn reason_input(
    tk: &Tk,
    edit: &TextEdit,
    hide: bool,
    busy: bool,
    key: &'static str,
    access: fn(&mut App) -> &mut TextEdit,
    submit: fn(&mut App),
) -> El {
    let label = t("transactions:sheet.banner.reason");
    let input = TextInput::new(&ui::editor_view(edit, hide))
        .label(label.clone())
        .placeholder(label)
        .width(None)
        .height(tk.r(2.))
        .text_style(tk.tsm(400.))
        .read_only(busy)
        .on_edit(ui::editor_lens(hide, access))
        .on_submit(move |a: &mut App, _: &mut Tx| submit(a))
        .build(&widgets::form_kit(tk))
        .key(key);
    ui::private_editor(tk, input, edit, hide)
}

pub(super) fn editor(app: &App, tk: &Tk, o: &Open) -> El {
    let input = reason_input(
        tk,
        &o.exclude_reason,
        app.prefs.hide_sensitive(),
        o.saving,
        "txd-reason",
        |a| &mut a.detail.open.as_mut().unwrap().exclude_reason,
        super::actions::confirm_edits,
    );
    let suggestions = widgets::icon_button(
        tk,
        "txd-reasons",
        widgets::Variant::Ghost,
        tk.r(2.),
        &I::CHEVRON_DOWN,
        tk.r(1.),
        t("transactions:sheet.banner.suggestions"),
    )
    .disabled(o.saving)
    .select_trigger(o.select == Some(Select::Reason), |a| {
        widgets::toggle_select(a, Select::Reason)
    });
    row()
        .w_full()
        .max_w(tk.r(34.))
        .gap(tk.r(0.25))
        .center_y()
        .child(input.w(0.).min_w(0.).grow(1.))
        .child(suggestions)
}

pub(super) fn status(tk: &Tk, o: &Open) -> El {
    let label = t("transactions:table.row.excluded");
    let serial = o.serial;
    row()
        .key("txd-exclusion")
        .role("button")
        .label(label.clone())
        .expanded(o.select == Some(Select::Exclusion))
        .focusable(true)
        .on_press(move |a: &mut App| toggle_status(a, serial))
        .help(t("transactions:sheet.banner.excluded"))
        .center_y()
        .gap(tk.r(0.25))
        .px(tk.r(0.25))
        .radius(tk.r(0.25))
        .hover(tk.muted)
        .child(ic(&I::BAN, tk.r(0.75), tk.muted_fg))
        .child(text(label).font(tk.txs(500.)).color(tk.muted_fg))
}

fn toggle_status(app: &mut App, serial: u64) {
    let Some(o) = app.detail.open.as_mut() else {
        return;
    };
    if o.serial != serial || !o.draft.excluded {
        return;
    }
    o.set_select((o.select != Some(Select::Exclusion)).then_some(Select::Exclusion));
    if o.select != Some(Select::Exclusion) || !needs_older_event(o) {
        return;
    }
    let Some(id) = o.id() else { return };
    let mut args = json!({"transaction":id,"field":"excluded","limit":1});
    if let Some(scope) = &o.scope {
        args["expected_scope"] = scope.clone();
    }
    let ticket = app.send_ticket(HISTORY, args, TAG);
    if let Some(o) = app.detail.open.as_mut() {
        o.older_exclusion = Some(OlderExclusion::Pending {
            ticket,
            generation: app.book_generation,
        });
    }
}

fn needs_older_event(o: &Open) -> bool {
    o.base.excluded
        && o.history.as_ref().is_none_or(|h| h["has_more"] == true)
        && latest_exclusion(o).is_none()
}

pub(super) fn reply(app: &mut App, r: &Reply) {
    // Parking a tab dismisses its popover and drops its ticket.
    let Some(o) = app.detail.open.as_ref() else {
        return;
    };
    let Some(OlderExclusion::Pending { ticket, generation }) = &o.older_exclusion else {
        return;
    };
    if !ticket.answers(app) {
        return;
    }
    let event = &r.data["events"][0];
    let current = r.error.is_none()
        && r.kind == HISTORY
        && !app.locked
        && *generation == app.book_generation
        && o.scope.as_ref().is_none_or(|s| s == &app.expected_scope())
        && o.select == Some(Select::Exclusion)
        && o.draft.excluded
        && needs_older_event(o)
        && event["transaction_id"].as_str() == o.id()
        && event["fields"].as_array().is_some_and(|fields| {
            fields
                .iter()
                .any(|f| f["field"] == "excluded" && f["after_value"] == true)
        });
    let reason = event["reason"].as_str().filter(|_| current);
    if let Some(o) = app.detail.open.as_mut() {
        o.older_exclusion = reason.map(|s| OlderExclusion::Reason(s.to_owned()));
    }
}

// History is newest first. An exclusion with no reason supersedes any earlier reason.
fn latest_exclusion(o: &Open) -> Option<&Value> {
    o.history.as_ref()?["events"].as_array()?.iter().find(|e| {
        e["fields"]
            .as_array()
            .is_some_and(|fields| fields.iter().any(|f| f["field"] == "excluded"))
    })
}

fn reason(o: &Open) -> Option<&str> {
    if !o.base.excluded {
        return Some(o.exclude_reason.text.trim()).filter(|r| !r.is_empty());
    }
    let text = if let Some(event) = latest_exclusion(o) {
        event["reason"].as_str()?
    } else if let Some(OlderExclusion::Reason(reason)) = &o.older_exclusion
        && o.history.as_ref().is_none_or(|h| h["has_more"] == true)
    {
        reason
    } else {
        return None;
    };
    Some(text).filter(|s| !s.trim().is_empty())
}

pub(super) fn mount(app: &App, tk: &Tk, o: &Open, layer: &mut Vec<El>) {
    if !o.draft.excluded {
        return;
    }
    if o.select == Some(Select::Reason) && !o.base.excluded {
        let options = ["test", "borrowed", "duplicate", "other"].map(|key| {
            (
                key.to_owned(),
                t(&format!("transactions:sheet.banner.reasons.{key}")),
            )
        });
        widgets::select_menu(tk, layer, "txd-reasons", options.to_vec(), "", |a, key| {
            if let Some(o) = a.detail.open.as_mut()
                && !o.saving
            {
                o.exclude_reason =
                    TextEdit::new(t(&format!("transactions:sheet.banner.reasons.{key}")));
            }
        });
        return;
    }
    if o.select != Some(Select::Exclusion) {
        return;
    }
    let title = t(if o.base.excluded {
        "transactions:sheet.banner.excluded"
    } else {
        "transactions:sheet.banner.excludedPending"
    });
    let mut body = col()
        .key("txd-exclusion-info")
        .role("dialog")
        .label(title.clone())
        .w(tk.r(19.))
        .padding(tk.r(0.875))
        .gap(tk.r(0.5))
        .modal(true, widgets::close_select)
        .focus_return("txd-exclusion")
        .child(text(title).font(tk.tsm(600.)).color(tk.fg).wrap())
        .child(
            text(t("transactions:sheet.banner.excludedHint"))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap(),
        );
    if let Some(reason) = reason(o) {
        body = body.child(
            col()
                .w_full()
                .max_h(tk.r(8.))
                .key("txd-reason-scroll")
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(
                    widgets::sens(tk, reason, tk.tsm(400.), tk.fg, app.prefs.hide_sensitive())
                        .wrap_anywhere(),
                ),
        );
    }
    let serial = o.serial;
    body = body.child(
        widgets::button(
            tk,
            "txd-include",
            widgets::Variant::Outline,
            widgets::Size::Sm,
            Some(&I::ROTATE_CCW),
            &t("transactions:sheet.banner.include"),
            !o.saving,
        )
        .on_press(move |a: &mut App| {
            if let Some(o) = a.detail.open.as_mut()
                && o.serial == serial
                && o.draft.excluded
            {
                toggle(o);
            }
        }),
    );
    layer.push(rune_kit::scrim(
        "txd-exclusion-scrim",
        widgets::close_select,
    ));
    layer.push(crate::shell::anchored(
        tk,
        crate::shell::glass(tk, body),
        "txd-exclusion",
        Placement::BottomStart,
        4.,
    ));
}

/// A local inclusion or history restore can come from another view. Other
/// clients' edits are checked by the daemon while it holds the writer lock.
pub(super) fn invalidate(app: &mut App, r: &crate::app::Reply) {
    let Some((id, _)) = &app.detail.exclusion_undo else {
        return;
    };
    if r.error.is_some() {
        return;
    }
    let record = match r.kind.as_str() {
        "ui.transactions.metadata.update" if r.data["excluded"] == false => &r.data,
        "ui.transactions.history.revert"
            if r.data["updated"] == true
                && r.data["reverted_fields"]
                    .as_array()
                    .is_some_and(|fields| fields.iter().any(|f| f == "excluded")) =>
        {
            &r.data["transaction"]
        }
        _ => return,
    };
    if record["transaction_id"].as_str() == Some(id.as_str()) {
        dismiss(app);
    }
}

fn dismiss(app: &mut App) {
    app.detail.exclusion_undo = None;
    app.toasts.retain(|toast| toast.key != Some("tx-exclude"));
}

/// Bind Undo to this book, event and field, even when the save included other edits.
pub fn notify(app: &mut App, data: &Value) {
    use crate::toastopen::ToastAction;
    let (Some(id), Some(event)) = (
        data["transaction_id"].as_str(),
        data["history_event_id"].as_str(),
    ) else {
        return;
    };
    if data["excluded"] != true {
        return;
    }
    let scope = app.expected_scope();
    let target = (id.to_owned(), event.to_owned());
    app.detail.exclusion_undo = Some(target.clone());
    let args = json!({"transaction":id,"event":event,"field":"excluded","expected_scope":scope,
        "require_current_exclusion":true,
        "reason":t("transactions:sheet.banner.include")});
    let action = ToastAction {
        id: "undo-exclusion",
        label: t("transactions:sheet.banner.undo"),
        name: t("transactions:sheet.banner.include"),
        look: Default::default(),
        run: std::rc::Rc::new(move |a| {
            if a.detail.exclusion_undo.as_ref() != Some(&target) {
                return;
            }
            dismiss(a);
            if !a.locked && a.expected_scope() == scope {
                a.send(
                    "ui.transactions.history.revert",
                    args.clone(),
                    "txs.undo_exclude",
                );
            }
        }),
    };
    app.toast_with(
        ToastTone::Info,
        &t("transactions:notification.transactionExcluded.title"),
        None,
        Some("tx-exclude"),
        vec![action],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, answer_error, drop_answers, quiet_app};
    use crate::txdetail::{activate, close, load_record, open, pin, reload};

    fn show_excluded(a: &mut App, id: &str) {
        open(a, id, "details");
        let o = a.detail.open.as_mut().unwrap();
        o.loading = false;
        o.record = Some(json!({"id":id,"excluded":true}));
        o.base.excluded = true;
        o.draft.excluded = true;
        o.history = Some(json!({"events":[],"has_more":true}));
        drop_answers(a);
    }

    fn request(a: &mut App) -> String {
        let before = a.pending.keys().cloned().collect::<Vec<_>>();
        let serial = a.detail.open.as_ref().unwrap().serial;
        toggle_status(a, serial);
        drop_answers(a);
        assert!(!a.detail.targets.contains_key(TAG));
        a.pending
            .iter()
            .find(|(id, (tag, kind, _))| *tag == TAG && kind == HISTORY && !before.contains(id))
            .unwrap()
            .0
            .clone()
    }

    fn history(id: &str, text: &str) -> Value {
        json!({"events":[{"transaction_id":id,"reason":text,"fields":[{"field":"excluded","after_value":true}]}]})
    }

    #[test]
    fn reopening_the_popover_accepts_only_the_current_answer_in_either_order() {
        for reversed in [false, true] {
            let mut a = quiet_app();
            show_excluded(&mut a, "row");
            let first = request(&mut a);
            widgets::close_select(&mut a);
            let second = request(&mut a);
            if reversed {
                answer(&mut a, &second, HISTORY, history("row", "current"));
                a.pump();
            }
            answer(&mut a, &first, HISTORY, history("row", "obsolete"));
            a.pump();
            if !reversed {
                assert!(a.read(HISTORY).is_none());
                answer(&mut a, &second, HISTORY, history("row", "current"));
                a.pump();
            }
            assert_eq!(reason(a.detail.open.as_ref().unwrap()), Some("current"));
            widgets::close_select(&mut a);
            let third = request(&mut a);
            answer_error(
                &mut a,
                &third,
                json!({"code":"internal","message":"failed"}),
            );
            a.pump();
            let o = a.detail.open.as_ref().unwrap();
            assert!(o.older_exclusion.is_none());
            assert_eq!(reason(o), None);
        }
    }

    #[test]
    fn dismissal_replacement_and_reload_drop_the_reason_ticket() {
        for case in [
            "dismiss", "replace", "reopen", "reset", "row", "reload", "book",
        ] {
            let mut a = quiet_app();
            show_excluded(&mut a, "row");
            let first = request(&mut a);
            let serial = a.detail.open.as_ref().unwrap().serial;
            match case {
                "dismiss" => widgets::close_select(&mut a),
                "replace" => widgets::toggle_select(&mut a, Select::Pricing),
                "reopen" => {
                    close(&mut a);
                    show_excluded(&mut a, "row");
                }
                "reset" | "row" => {
                    let id = if case == "row" { "other" } else { "row" };
                    load_record(&mut a, serial, json!({"id":id,"excluded":true}), false);
                }
                "reload" => reload(&mut a),
                "book" => {
                    a.reset_book_state();
                    show_excluded(&mut a, "row");
                }
                _ => unreachable!(),
            }
            drop_answers(&mut a);
            answer(&mut a, &first, HISTORY, history("row", "obsolete"));
            a.pump();
            assert!(a.read(HISTORY).is_none(), "{case}");
            assert_eq!(reason(a.detail.open.as_ref().unwrap()), None, "{case}");
        }
    }

    #[test]
    fn parking_dismisses_the_reason_even_when_the_next_tab_shows_the_same_row() {
        let mut a = quiet_app();
        show_excluded(&mut a, "row");
        pin(&mut a);
        let old = request(&mut a);
        show_excluded(&mut a, "row");
        let current = request(&mut a);
        answer(&mut a, &old, HISTORY, history("row", "parked"));
        a.pump();
        assert!(a.read(HISTORY).is_none());
        answer(&mut a, &current, HISTORY, history("row", "current"));
        a.pump();
        assert_eq!(reason(a.detail.open.as_ref().unwrap()), Some("current"));
        activate(&mut a, 0);
        assert_eq!(reason(a.detail.open.as_ref().unwrap()), None);
    }

    #[test]
    fn the_reason_requires_the_panels_ticket_row_and_generation() {
        for case in ["ticket", "row", "included", "generation", "history"] {
            let mut a = quiet_app();
            show_excluded(&mut a, "row");
            let id = request(&mut a);
            let mut event = history("row", "fallback");
            match case {
                "ticket" => {
                    let (other, _ticket) = crate::app::tests::inject_ticket(&mut a, HISTORY, TAG);
                    a.deliver_as(
                        TAG,
                        &other,
                        Reply {
                            kind: HISTORY.into(),
                            data: history("row", "other"),
                            error: None,
                            error_detail: Value::Null,
                            elapsed: Default::default(),
                        },
                    );
                    assert_eq!(reason(a.detail.open.as_ref().unwrap()), None);
                }
                "row" => event = history("other", "wrong row"),
                "included" => event["events"][0]["fields"][0]["after_value"] = json!(false),
                "generation" => a.book_generation += 1,
                "history" => {
                    a.detail.open.as_mut().unwrap().history = Some(history("row", "newer"))
                }
                _ => unreachable!(),
            }
            answer(&mut a, &id, HISTORY, event);
            a.pump();
            let expected = match case {
                "ticket" => Some("fallback"),
                "history" => Some("newer"),
                _ => None,
            };
            assert_eq!(reason(a.detail.open.as_ref().unwrap()), expected, "{case}");
        }
    }

    #[test]
    fn an_empty_reason_never_reuses_an_earlier_one() {
        let mut o = Open::new("row", super::super::Tab::Tax, vec![]);
        o.base.excluded = true;
        o.history = Some(json!({"events":[
            {"fields":[{"field":"note"}],"reason":"note"},
            {"fields":[{"field":"excluded"}],"reason":""},
            {"fields":[{"field":"excluded"}],"reason":"old"}
        ]}));
        assert_eq!(reason(&o), None);
        o.history.as_mut().unwrap()["events"][1]["reason"] = json!("Test");
        assert_eq!(reason(&o), Some("Test"));
        let mut args = json!({"excluded":true});
        add_reason(&mut args, &TextEdit::new("  "));
        assert!(args.get("reason").is_none());
    }
    #[test]
    fn undo_refreshes_only_the_original_transaction() {
        let mut a = crate::app::tests::quiet_app();
        let mut panel = Open::new("one", super::super::Tab::Details, vec![]);
        panel.record = Some(json!({"id":"one","excluded":true}));
        a.detail.open = Some(Box::new(panel));
        for id in ["other", "one"] {
            let reply = crate::app::Reply {
                kind: "ui.transactions.history.revert".into(),
                data: json!({"transaction":{"transaction_id":id,"excluded":false}}),
                error: None,
                error_detail: Value::Null,
                elapsed: Default::default(),
            };
            crate::transactions::on_reply(&mut a, "txs.undo_exclude", &reply);
            assert_eq!(a.sent.iter().any(|(kind,args)|kind=="ui.transactions.resolve" && args["query"]=="one"),id=="one");
        }
    }

    #[test]
    fn undo_only_reverts_the_exclusion_of_the_saved_event() {
        let mut a = crate::app::tests::quiet_app();
        notify(
            &mut a,
            &json!({"transaction_id":"original","excluded":true,"history_event_id":"event"}),
        );
        let undo = a.toasts.last().unwrap().actions[0].run.clone();
        undo(&mut a);
        let (kind, args) = a.sent.last().unwrap();
        assert_eq!(kind, "ui.transactions.history.revert");
        assert_eq!(args["transaction"], "original");
        assert_eq!(args["field"], "excluded");
        assert_eq!(args["require_current_exclusion"], true);
        assert_eq!(args["event"], "event");
        assert_eq!(args["expected_scope"], a.expected_scope());
        assert!(a.toasts.is_empty());
    }

    #[test]
    fn a_replaced_undo_cannot_dismiss_or_revert_the_new_exclusion() {
        let mut a = crate::app::tests::quiet_app();
        let excluded =
            |event: &str| json!({"transaction_id":"row","excluded":true,"history_event_id":event});
        notify(&mut a, &excluded("first"));
        let old = a.toasts.last().unwrap().actions[0].run.clone();
        for id in ["other", "row"] {
            let reply = crate::app::Reply {
                kind: "ui.transactions.metadata.update".into(),
                data: json!({"transaction_id":id,"excluded":false}),
                error: None,
                error_detail: Value::Null,
                elapsed: Default::default(),
            };
            super::super::on_reply(&mut a, "txd.save", &reply);
            assert_eq!(a.toasts.is_empty(), id == "row");
        }
        notify(&mut a, &excluded("third"));
        old(&mut a);
        assert!(a.sent.is_empty());
        let current = a.toasts.last().unwrap().actions[0].run.clone();
        current(&mut a);
        assert_eq!(a.sent.last().unwrap().1["event"], "third");
    }

    #[test]
    fn undo_does_not_follow_the_user_into_another_book() {
        let mut a = crate::app::tests::quiet_app();
        let profile = |id: &str| crate::app::Reply {
            kind: "ui.profiles.snapshot".into(),
            data: json!({"activeWorkspaceId":"workspace","activeProfileId":id}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        a.reads
            .insert("ui.profiles.snapshot".into(), profile("one"));
        notify(
            &mut a,
            &json!({"transaction_id":"row","excluded":true,"history_event_id":"edit"}),
        );
        let undo = a.toasts.last().unwrap().actions[0].run.clone();
        a.reads
            .insert("ui.profiles.snapshot".into(), profile("two"));
        undo(&mut a);
        assert!(a.sent.is_empty());
        assert!(a.toasts.is_empty());
    }

    #[test]
    fn an_undo_conflict_leaves_a_later_notification_actionable() {
        let mut a = crate::app::tests::quiet_app();
        notify(
            &mut a,
            &json!({"transaction_id":"row","excluded":true,"history_event_id":"latest"}),
        );
        let reply = crate::app::Reply {
            kind: "ui.transactions.history.revert".into(),
            data: Value::Null,
            error: Some("conflict".into()),
            error_detail: json!({"code":"conflict"}),
            elapsed: Default::default(),
        };
        crate::transactions::on_reply(&mut a, "txs.undo_exclude", &reply);
        super::super::on_reply(&mut a, "txs.undo_exclude", &reply);
        assert_eq!(
            a.toasts.last().unwrap().body,
            Some(t(
                "transactions:notification.editRevertFailed.exclusionChanged"
            ))
        );
        let undo = a.toasts[0].actions[0].run.clone();
        undo(&mut a);
        let (kind, args) = a.sent.last().unwrap();
        assert_eq!(kind, "ui.transactions.history.revert");
        assert_eq!(args["event"], "latest");
    }
}
