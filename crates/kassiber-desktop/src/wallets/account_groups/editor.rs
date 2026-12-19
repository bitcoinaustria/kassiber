use super::*;

#[derive(Default)]
pub(super) struct Editor {
    group: Option<String>,
    pub loading: Option<Ticket>,
    pub saving: bool,
    pub confirm: bool,
    options: Value,
    name: TextEdit,
    query: TextEdit,
    choices: Vec<Account>,
    selected: BTreeSet<String>,
    error: Option<&'static str>,
}

impl Editor {
    pub(super) fn loading(group: Option<String>, ticket: Ticket) -> Self {
        Self {
            group,
            loading: Some(ticket),
            ..Default::default()
        }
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
        self.name = TextEdit::new(data["label"].as_str().unwrap_or_default());
        self.selected = choices
            .iter()
            .filter(|c| c.selected && c.available)
            .map(|c| c.wallet.clone())
            .collect();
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

fn save(a: &mut App) {
    let state = &a.wallets.account_groups;
    if !state.current(a) {
        return;
    }
    let Some((kind, args)) = state.editor.as_ref().and_then(Editor::request) else {
        return;
    };
    let ticket = a.send_ticket(kind, args, "wallets.groups.save");
    if let Some(e) = &mut a.wallets.account_groups.editor {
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
        e.error = Some(match r.error_detail["code"].as_str() {
            Some("wallet_accounts_duplicate") => "duplicate",
            Some("wallet_accounts_changed" | "stale_context") => "changed",
            _ if tag.ends_with("options") => "unsupported",
            _ => "invalid",
        });
        return;
    }
    if tag.ends_with("options") {
        e.load(&r.data);
        return;
    }
    a.wallets.account_groups = State::default();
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
        .px(tk.r(0.7))
        .gap(tk.r(0.65))
        .radius(tk.r(0.45))
        .child(ui::checkbox_box(tk, selected, c.available))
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
        .gap(tk.r(0.8))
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
    if let Some(error) = e.error {
        body = body.child(crate::ui::error_line(tk, key(error)));
        if error == "changed" {
            let group = e.group.clone();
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
                .on_press(move |a: &mut App| manage(a, group.clone())),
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
