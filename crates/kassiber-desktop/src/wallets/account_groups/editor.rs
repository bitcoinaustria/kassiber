use super::*;

#[derive(Default)]
pub(super) struct Editor {
    pub(super) group: Option<String>,
    pub loading: Option<Ticket>,
    pub saving: bool,
    pub confirm: bool,
    options: Value,
    has_draft: bool,
    name: TextEdit,
    query: TextEdit,
    choices: Vec<Account>,
    selected: BTreeSet<String>,
    error: Option<&'static str>,
    moved: crate::app::moved::Moved,
}

impl Editor {
    pub(super) fn loading(group: Option<String>, ticket: Ticket) -> Self {
        Self {
            group,
            loading: Some(ticket),
            ..Default::default()
        }
    }

    /// Keep the user's input, but never let it authorize a write against a
    /// snapshot the user has not seen. An already submitted save owns its ticket.
    pub(super) fn invalidate(&mut self) {
        self.options = Value::Null;
        self.choices.clear();
        self.confirm = false;
        if !self.saving {
            self.loading = None;
            self.error = Some("changed");
        }
    }

    fn warn_compatibility(&self) -> bool {
        self.options["activates_group_schema"]
            .as_bool()
            .unwrap_or(self.group.is_none())
    }

    fn load(&mut self, data: &Value) {
        let Ok(choices) = serde_json::from_value::<Vec<Account>>(data["accounts"].clone()) else {
            self.error = Some("unsupported");
            return;
        };
        if data["group"] != json!(self.group)
            || !data["revision"].is_string()
            || !data["input_version"].is_i64()
        {
            self.error = Some("changed");
            return;
        }
        self.options = data.clone();
        if self.has_draft {
            // A selected account may now be unavailable or in a different
            // group. Show all the updated choices for review, without a filter.
            self.query = TextEdit::default();
            self.selected
                .retain(|id| choices.iter().any(|c| c.available && c.wallet == *id));
        } else {
            self.name = TextEdit::new(data["label"].as_str().unwrap_or_default());
            self.selected = choices
                .iter()
                .filter(|c| c.selected && c.available)
                .map(|c| c.wallet.clone())
                .collect();
            self.has_draft = true;
        }
        self.error = None;
        self.choices = choices;
    }

    fn valid(&self) -> bool {
        let name = self.name.text.trim();
        !name.is_empty()
            && name.chars().count() <= 40
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || " .,'’-_/()&".contains(c))
    }

    fn can_save(&self) -> bool {
        self.loading.is_none()
            && self.options["revision"].is_string()
            && self.valid()
            && (2..=256).contains(&self.selected.len())
            && (self.options["label"] != self.name.text.trim()
                || self
                    .choices
                    .iter()
                    .any(|c| c.selected != self.selected.contains(&c.wallet)))
    }

    fn toggle(&mut self, id: &str) {
        if self.loading.is_some() || !self.choices.iter().any(|c| c.wallet == id && c.available) {
            return;
        }
        if !self.selected.remove(id) {
            self.selected.insert(id.into());
        }
        self.error = None;
    }

    fn request(&self) -> Option<(&'static str, Value)> {
        if self.loading.is_some() || !self.options["revision"].is_string() {
            return None;
        }
        let mut args = json!({"revision":self.options["revision"],"expected_input_version":self.options["input_version"]});
        if self.group.is_some() {
            args["group"] = json!(self.group);
        }
        if self.confirm && self.group.is_some() {
            Some(("ui.wallets.groups.dissolve", args))
        } else if self.can_save() {
            args["label"] = json!(self.name.text.trim());
            args["members"] = json!(self.selected);
            Some(("ui.wallets.groups.save", args))
        } else {
            None
        }
    }
}

pub(super) fn reload(a: &mut App) {
    let state = &a.wallets.account_groups;
    let Some(e) = state.editor.as_ref() else {
        return;
    };
    if !state.current(a) || e.loading.is_some() {
        return;
    }
    let group = e.group.clone();
    let ticket = options(a, group.as_deref());
    if let Some(e) = &mut a.wallets.account_groups.editor {
        e.loading = Some(ticket);
        e.error = None;
    }
}

fn save(a: &mut App) {
    let state = &a.wallets.account_groups;
    if a.wallets.group_write.is_some() || !state.current(a) || !state.editor_on_route(a) {
        return;
    }
    let Some((kind, args)) = state.editor.as_ref().and_then(Editor::request) else {
        return;
    };
    let ticket = a.send_ticket(kind, args, "wallets.groups.save");
    if let Some(e) = &mut a.wallets.account_groups.editor {
        a.wallets.group_write = Some(Submitted {
            ticket: ticket.clone(),
            scope: a.wallets.account_groups.scope.clone(),
            group: e.group.clone(),
        });
        e.loading = Some(ticket);
        e.error = None;
        e.saving = true;
    }
}

pub(super) fn reply(a: &mut App, tag: &str, r: &Reply) {
    let Some(e) = &mut a.wallets.account_groups.editor else {
        return;
    };
    e.loading = None;
    e.saving = false;
    if r.error.is_some() {
        e.confirm = false;
        if e.options.is_null() && tag.ends_with("save")
            || matches!(
                r.error_detail["code"].as_str(),
                Some("wallet_accounts_changed" | "stale_context")
            )
        {
            e.invalidate();
            if e.moved.again(tag.ends_with("save")) {
                reload(a);
            }
            return;
        }
        e.error = Some(match r.error_detail["code"].as_str() {
            Some("wallet_accounts_duplicate") => "duplicate",
            _ if tag.ends_with("options") => "unsupported",
            _ => "invalid",
        });
        return;
    }
    e.load(&r.data);
}

pub(super) fn write_reply(a: &mut App, r: &Reply) {
    if !a
        .wallets
        .group_write
        .as_ref()
        .is_some_and(|w| w.ticket.answers(a))
    {
        return;
    }
    let Some(write) = a.wallets.group_write.take() else {
        return;
    };
    let state = &a.wallets.account_groups;
    let attached = state.editor.as_ref().and_then(|e| e.loading.as_ref()) == Some(&write.ticket);
    if a.locked
        || a.prefs.hide_sensitive()
        || super::super::detail::switching_book(a)
        || write.scope != a.expected_scope()
    {
        if state.scope == write.scope {
            a.wallets.account_groups = State::default();
        }
        return;
    }
    if r.error.is_some() && attached && state.editor_on_route(a) {
        reply(a, "wallets.groups.save", r);
        return;
    }
    // A detached write owns no draft. Discard pre-write reads (including
    // any pending list) even if the daemon could not confirm the outcome.
    a.wallets.account_groups = State::default();
    a.wallets.list.invalidate_accounts();
    if r.error.is_some() {
        a.toast(ToastTone::Error, &key("writeUnconfirmed"), None, None);
        return;
    }
    if r.data["dissolved"] == true && write.group.is_some() && route(a) == write.group.as_deref() {
        a.navigate("/connections");
    }
    a.refresh_reads();
    a.toast(
        ToastTone::Success,
        &key(if r.data["dissolved"] == true {
            "separated"
        } else {
            "saved"
        }),
        None,
        None,
    );
}

fn close(a: &mut App) {
    escape(a);
}

fn row_for(e: &Editor, c: &Account, tk: &Tk) -> El {
    let selected = e.selected.contains(&c.wallet);
    let id = c.wallet.clone();
    let mut line = row()
        .w_full()
        .key(format!("group-option-{id}"))
        .role("checkbox")
        .label(c.name.clone())
        .checked(selected)
        .focusable(c.available)
        .disabled(!c.available)
        .h(tk.r(2.6))
        .center_y()
        .px(tk.r(0.75))
        .gap(tk.r(0.625))
        .radius(tk.r(0.5))
        .child(crate::ui::check_box(tk, selected).opacity(if c.available { 1.0 } else { 0.5 }))
        .child(
            revealed(c.name.clone(), Cut::Middle)
                .font(tk.tsm(500.))
                .color(tk.fg)
                .grow(1.)
                .w(0.),
        );
    if c.available {
        line = line.hover(tk.accent).on_press(move |a: &mut App| {
            if let Some(e) = &mut a.wallets.account_groups.editor {
                e.toggle(&id);
            }
        });
    } else {
        line = line.child(ui::badge_secondary(tk, &key("unavailable")));
    }
    line
}

pub(super) fn mount(a: &App, tk: &Tk, layer: &mut Vec<El>) {
    if !a.wallets.account_groups.editor_on_route(a) {
        return;
    }
    let Some(e) = &a.wallets.account_groups.editor else {
        return;
    };
    let title = key(if e.confirm {
        "dissolve"
    } else if e.group.is_some() {
        "manage"
    } else {
        "organize"
    });
    let desc = if e.confirm {
        tr(
            "connections:accountGroups.confirm",
            &[("name", e.options["label"].as_str().unwrap_or_default())],
        )
    } else {
        key("help")
    };
    let mut body = col()
        .w_full()
        .gap(tk.r(0.75))
        .child(ui::dialog_header(tk, &title, &desc));
    if e.loading.is_some() {
        body = body.child(ui::skeleton(tk, None, tk.r(3.)));
    } else if e.confirm {
        body = body.child(ui::dialog_footer(
            tk,
            vec![
                button(
                    tk,
                    "group-cancel",
                    Variant::Ghost,
                    Size::Sm,
                    None,
                    &t("common:actions.cancel"),
                    true,
                )
                .on_press(close),
                button(
                    tk,
                    "group-confirm",
                    Variant::Destructive,
                    Size::Sm,
                    None,
                    &title,
                    true,
                )
                .on_press(save),
            ],
        ));
    } else if e.options.is_object() {
        let label = key("walletName");
        body = body.child(ui::group(
            tk,
            vec![
                ui::label(tk, &label),
                ui::input(
                    tk,
                    "group-name",
                    &e.name,
                    &label,
                    "",
                    |a| &mut a.wallets.account_groups.editor.get_or_insert_default().name,
                    false,
                ),
            ],
        ));
        if !e.valid() && !e.name.text.is_empty() {
            body = body.child(ui::helper(tk, &key("nameHint")));
        }
        if e.choices.len() > 6 {
            let placeholder = key("search");
            body = body.child(ui::input(
                tk,
                "group-search",
                &e.query,
                &placeholder,
                &placeholder,
                |a| {
                    &mut a
                        .wallets
                        .account_groups
                        .editor
                        .get_or_insert_default()
                        .query
                },
                false,
            ));
        }
        let query = e.query.text.trim().to_lowercase();
        let rows: Vec<_> = e
            .choices
            .iter()
            .filter(|c| c.name.to_lowercase().contains(&query))
            .collect();
        let mut list = col()
            .w_full()
            .key("group-options")
            .h(tk.r(2.6) * rows.len().clamp(1, 6) as f32)
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            });
        if rows.is_empty() {
            list = list.child(ui::helper(
                tk,
                &key(if e.choices.is_empty() {
                    "unsupported"
                } else {
                    "noMatches"
                }),
            ));
        }
        for c in rows {
            list = list.child(row_for(e, c, tk));
        }
        body = body.child(ui::card(tk).child(list));
        if e.choices.iter().any(|c| !c.available) {
            body = body.child(ui::helper(tk, &key("removed")));
        }
        if e.selected.len() < 2 {
            body = body.child(ui::helper(tk, &key("minimum")));
        }
        if e.warn_compatibility() {
            body = body.child(
                text(key("compatibility"))
                    .color(tk.warn.text)
                    .font(tk.tsm(400.))
                    .wrap()
                    .w_full(),
            );
        }
        let mut footer = row().w_full().center_y().gap(tk.r(0.5));
        if e.group.is_some() {
            footer = footer.child(
                button(
                    tk,
                    "group-split",
                    Variant::Ghost,
                    Size::Sm,
                    None,
                    &key("dissolve"),
                    true,
                )
                .on_press(|a: &mut App| {
                    if let Some(e) = &mut a.wallets.account_groups.editor {
                        e.confirm = true;
                    }
                }),
            );
        }
        let mut submit = button(
            tk,
            "group-save",
            Variant::Default,
            Size::Sm,
            None,
            &t("common:actions.save"),
            e.can_save(),
        );
        if e.can_save() {
            submit = submit.on_press(save);
        }
        body = body.child(footer.child(rune::el().grow(1.)).child(submit));
    }
    if e.loading.is_none() {
        body = body.children(e.moved.note(tk));
    }
    if let Some(error) = e.error {
        body = body.child(crate::ui::error_line(tk, key(error)));
        if error == "changed" || error == "unsupported" {
            body = body.child(
                button(
                    tk,
                    "group-reload",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &key("reload"),
                    true,
                )
                .on_press(reload),
            );
        }
    }
    ui::dialog(
        a,
        tk,
        layer,
        "account-group-editor",
        tk.r(32.),
        &title,
        body,
        close,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Privacy, Route,
        tests::{answer, answer_error, drop_answers, inject_ticket, quiet_app},
    };

    fn editing() -> App {
        let mut a = quiet_app();
        a.onboarding.identity = Some(Default::default());
        a.back.push(Route("/connections".into()));
        a.route = Route("/connections?accounts=g".into());
        a.prefs.privacy = Privacy::Normal;
        a.reads.insert(
            "ui.profiles.snapshot".into(),
            crate::scene_reply(json!({"activeProfileId":"p","activeWorkspaceId":"w"}), None),
        );
        a.reads.insert(
            "ui.overview.snapshot".into(),
            crate::scene_reply(json!({}), None),
        );
        let mut e = Editor {
            group: Some("g".into()),
            ..Default::default()
        };
        e.load(
            &json!({"group":"g","revision":"orig","input_version":1,"label":"Family","accounts":[
                {"wallet":"a","name":"First","available":true,"selected":true},
                {"wallet":"b","name":"Second","available":true,"selected":true},
                {"wallet":"c","name":"Third","available":true}
            ]}),
        );
        e.name = TextEdit::new("Draft");
        e.toggle("b");
        e.toggle("c");
        assert!(e.can_save());
        a.wallets.account_groups = State {
            generation: Some(a.book_generation),
            scope: a.expected_scope(),
            editor: Some(e),
            ..Default::default()
        };
        a
    }

    #[test]
    fn a_refresh_keeps_the_draft_but_requires_review_of_current_options() {
        let mut a = editing();
        a.wallets.account_groups.editor.as_mut().unwrap().confirm = true;
        a.book_generation += 1;
        assert!(poll(&mut a));
        let e = a.wallets.account_groups.editor.as_ref().unwrap();
        assert_eq!(e.name.text, "Draft");
        assert!(!e.confirm);
        assert!(e.request().is_none());
        save(&mut a);
        // The current options are read without a press; saving them needs one.
        let asked: Vec<_> = a.sent.iter().map(|(kind, _)| kind.as_str()).collect();
        assert_eq!(
            asked,
            ["ui.wallets.groups.list", "ui.wallets.groups.options"]
        );
        let (id, ticket) = inject_ticket(
            &mut a,
            "ui.wallets.groups.options",
            "wallets.groups.options",
        );
        a.wallets.account_groups.editor.as_mut().unwrap().loading = Some(ticket);
        a.deliver_as(
            "wallets.groups.options",
            &id,
            crate::scene_reply(
                json!({"group":"g","revision":"new","input_version":2,"label":"Family","accounts":[
                    {"wallet":"a","name":"First","available":true,"selected":true},
                    {"wallet":"b","name":"Second","available":true,"selected":true},
                    {"wallet":"c","name":"Third","available":true}
                ]}),
                None,
            ),
        );
        let e = a.wallets.account_groups.editor.as_mut().unwrap();
        let (kind, args) = e.request().unwrap();
        assert_eq!(kind, "ui.wallets.groups.save");
        assert_eq!(args["label"], "Draft");
        assert_eq!(args["members"], json!(["a", "c"]));
        assert_eq!(args["revision"], "new");
        assert_eq!(args["expected_input_version"], 2);
        e.invalidate();
        e.load(
            &json!({"group":"g","revision":"next","input_version":3,"label":"Family","accounts":[
                {"wallet":"a","name":"First","available":true,"selected":true},
                {"wallet":"b","name":"Second","available":true,"selected":true}
            ]}),
        );
        assert_eq!(e.selected, BTreeSet::from(["a".to_owned()]));
        assert!(!e.can_save());
    }

    fn submit(a: &mut App, dissolve: bool) -> String {
        a.wallets.account_groups.editor.as_mut().unwrap().confirm = dissolve;
        a.sent.clear();
        save(a);
        save(a);
        assert_eq!(a.sent.len(), 1);
        let kind = if dissolve {
            "ui.wallets.groups.dissolve"
        } else {
            "ui.wallets.groups.save"
        };
        assert_eq!(a.sent[0].0, kind);
        assert_eq!(a.sent[0].1["expected_scope"], a.expected_scope());
        drop_answers(a);
        a.pending
            .iter()
            .find(|(_, (_, k, _))| k == kind)
            .unwrap()
            .0
            .clone()
    }

    #[test]
    fn a_refresh_preserves_the_submitted_write_ticket_until_it_answers() {
        let mut a = editing();
        let id = submit(&mut a, false);
        a.book_generation += 1;
        assert!(poll(&mut a));
        drop_answers(&mut a);
        answer_error(&mut a, &id, json!({"code":"validation","message":"Failed"}));
        a.pump();
        let e = a.wallets.account_groups.editor.as_ref().unwrap();
        assert!(!e.saving && e.loading.is_some());
        assert_eq!(e.name.text, "Draft");
        assert!(e.error.is_none() && e.request().is_none());
        assert_eq!(a.sent.last().unwrap().0, "ui.wallets.groups.options");
    }

    #[test]
    fn a_rejected_save_keeps_the_current_draft_editable() {
        let mut a = editing();
        let id = submit(&mut a, false);
        answer_error(
            &mut a,
            &id,
            json!({"code":"wallet_accounts_duplicate","message":"Failed"}),
        );
        a.pump();
        let e = a.wallets.account_groups.editor.as_ref().unwrap();
        assert_eq!(e.name.text, "Draft");
        assert_eq!(e.error, Some("duplicate"));
        assert!(!e.saving && e.can_save());
        assert!(a.wallets.group_write.is_none() && a.toasts.is_empty());
    }

    #[test]
    fn back_detaches_the_draft_but_the_result_reconciles_membership_once() {
        for failed in [false, true] {
            let mut a = editing();
            let id = submit(&mut a, false);
            a.go_back();
            poll(&mut a);
            assert_eq!(a.route.0, "/connections");
            assert!(!a.wallets.account_groups.editing());
            manage(&mut a, None);
            assert_eq!(a.sent.len(), 1, "cannot start another edit while saving");
            if failed {
                answer_error(&mut a, &id, json!({"code":"validation","message":"Failed"}));
            } else {
                answer(&mut a, &id, "ui.wallets.groups.save", json!({"group":"g"}));
            }
            a.pump();
            assert!(a.wallets.group_write.is_none());
            assert_eq!(a.toasts.len(), 1);
            assert_eq!(
                a.toasts[0].tone,
                if failed {
                    ToastTone::Error
                } else {
                    ToastTone::Success
                }
            );
            assert_eq!(a.sent.iter().any(|(k, _)| k == "status"), !failed);
            assert!(poll(&mut a));
            let list = "ui.wallets.groups.list";
            let read = a
                .pending
                .iter()
                .find(|(_, (_, k, _))| k == list)
                .unwrap()
                .0
                .clone();
            drop_answers(&mut a);
            answer(&mut a, &id, "ui.wallets.groups.save", json!({"group":"g"}));
            answer(
                &mut a,
                &read,
                list,
                json!({"groups":[{
                    "group":"g","label":if failed {"Family"} else {"Draft"},
                    "accounts":[],"stale":true,"overlap":false
                }]}),
            );
            a.pump();
            assert_eq!(groups(&a)[0].label, if failed { "Family" } else { "Draft" });
            assert_eq!(a.toasts.len(), 1);
            assert_eq!(a.toasts[0].repeat, 1);
        }
    }

    #[test]
    fn dissolve_leaves_only_the_group_that_was_removed() {
        for target in [
            "/connections?accounts=g",
            "/connections?accounts=other",
            "/transactions",
        ] {
            let mut a = editing();
            let id = submit(&mut a, true);
            if a.route.0 != target {
                a.go_back();
                poll(&mut a);
                a.navigate(target);
                poll(&mut a);
            }
            answer(
                &mut a,
                &id,
                "ui.wallets.groups.dissolve",
                json!({"dissolved":true}),
            );
            a.pump();
            assert_eq!(
                a.route.0,
                if target.ends_with("=g") {
                    "/connections"
                } else {
                    target
                }
            );
            assert_eq!(a.toasts.last().unwrap().tone, ToastTone::Success);
            assert!(!a.wallets.account_groups.editing());
            assert!(a.sent.iter().any(|(k, _)| k == "status"));
        }
    }

    #[test]
    fn detached_results_stay_with_the_original_ticket_and_visible_book() {
        for case in [
            "ticket",
            "workspace",
            "profile",
            "session",
            "switching",
            "locked",
            "hidden",
        ] {
            let mut a = editing();
            let id = submit(&mut a, true);
            a.go_back();
            poll(&mut a);
            // Even a superseded ticket with another live holder will be
            // delivered by App. It must not consume the replacement.
            let _retained =
                (case == "ticket").then(|| a.wallets.group_write.as_ref().unwrap().ticket.clone());
            match case {
                "ticket" => {
                    let (_, replacement) =
                        inject_ticket(&mut a, "ui.wallets.groups.save", "wallets.groups.save");
                    a.wallets.group_write.as_mut().unwrap().ticket = replacement;
                }
                "workspace" => {
                    a.reads.get_mut("ui.profiles.snapshot").unwrap().data["activeWorkspaceId"] =
                        json!("elsewhere")
                }
                "profile" => {
                    a.reads.get_mut("ui.profiles.snapshot").unwrap().data["activeProfileId"] =
                        json!("elsewhere")
                }
                "session" => a.begin_book_session(),
                "switching" => {
                    crate::app::tests::inject(&mut a, "ui.profiles.switch", "switch");
                }
                "locked" => a.locked = true,
                "hidden" => a.prefs.privacy = Privacy::HideAmounts,
                _ => unreachable!(),
            }
            drop_answers(&mut a);
            a.sent.clear();
            answer(
                &mut a,
                &id,
                "ui.wallets.groups.dissolve",
                json!({"dissolved":true}),
            );
            a.pump();
            assert!(a.toasts.is_empty() && a.sent.is_empty(), "{case}");
            assert_eq!(a.wallets.group_write.is_some(), case == "ticket");
            assert!(a.read("ui.wallets.groups.dissolve").is_none());
        }
    }

    #[test]
    fn drafts_never_cross_a_book_change_mask_or_navigation() {
        for case in ["book", "profile", "masked", "locked", "left"] {
            let mut a = editing();
            a.book_generation += 1;
            match case {
                "book" => a.wallets.account_groups.scope["workspace_id"] = json!("other"),
                "profile" => a.wallets.account_groups.scope["profile_id"] = json!("other"),
                "masked" => a.prefs.privacy = Privacy::HideAmounts,
                "locked" => a.locked = true,
                _ => a.route = Route("/transactions".into()),
            }
            assert!(poll(&mut a));
            assert!(a.wallets.account_groups.editor.is_none(), "{case}");
        }
    }

    #[test]
    fn new_groups_warn_before_activating_the_schema_even_with_older_options() {
        let mut e = Editor::default();
        e.load(&json!({"group":null,"revision":"r","input_version":1,"accounts":[]}));
        assert!(e.warn_compatibility());
        e.options["activates_group_schema"] = json!(true);
        assert!(e.warn_compatibility());
        e.options["activates_group_schema"] = json!(false);
        assert!(!e.warn_compatibility());
    }

    #[test]
    fn edit_uses_reviewed_membership_and_version_and_confirms_dissolution_separately() {
        let mut e = Editor {
            group: Some("g".into()),
            ..Default::default()
        };
        e.load(
            &json!({"group":"g","revision":"rev","input_version":12,"label":"Family","accounts":[
                {"wallet":"a","name":"First","available":true,"selected":true},
                {"wallet":"b","name":"Second","available":false,"selected":true},
                {"wallet":"c","name":"Third","available":true}
            ]}),
        );
        e.toggle("b");
        assert!(e.request().is_none());
        e.toggle("c");
        let (kind, args) = e.request().unwrap();
        assert_eq!(kind, "ui.wallets.groups.save");
        assert_eq!(args["members"], json!(["a", "c"]));
        assert_eq!(args["expected_input_version"], 12);
        assert_eq!(args["revision"], "rev");
        e.confirm = true;
        let (kind, args) = e.request().unwrap();
        assert_eq!(kind, "ui.wallets.groups.dissolve");
        assert_eq!(args["group"], "g");
        assert!(args.get("members").is_none());
    }
}
