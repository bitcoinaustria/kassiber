//! The same editor adds existing accounts and starts the public key setup.
//! Changing membership has no effect on a descriptor, PSBT or account name.
use super::*;
use crate::wallets::script::Script;

#[derive(Default)]
pub(super) struct Editor {
    pub anchor: String,
    pub loading: Option<Ticket>,
    pub saving: bool,
    pub confirm: bool,
    pub options: Value,
    pub name: TextEdit,
    pub query: TextEdit,
    pub choices: Vec<Account>,
    pub selected: BTreeSet<String>,
    pub error: Option<String>,
}

impl Editor {
    pub fn load(&mut self, data: &Value) {
        self.loading = None;
        let Ok(choices) = serde_json::from_value::<Vec<Account>>(data["accounts"].clone()) else {
            self.error = Some(key("unsupported"));
            return;
        };
        if data["wallet"] != self.anchor
            || !data["revision"].is_string()
            || !choices
                .iter()
                .any(|a| a.wallet == self.anchor && a.selected)
        {
            self.error = Some(key("changed"));
            return;
        }
        self.options = data.clone();
        self.name = TextEdit::new(data["label"].as_str().unwrap_or_default());
        self.selected = choices
            .iter()
            .filter(|a| a.selected && a.available)
            .map(|a| a.wallet.clone())
            .collect();
        self.choices = choices;
    }
    fn existing(&self) -> bool {
        self.options["group"].is_string()
    }
    fn changed(&self) -> bool {
        self.choices
            .iter()
            .any(|c| c.selected != self.selected.contains(&c.wallet))
    }
    fn valid(&self) -> bool {
        let v = self.name.text.trim();
        !v.is_empty()
            && v.chars().count() <= 40
            && v.chars()
                .all(|c| c.is_alphanumeric() || " .,'’-_/()&".contains(c))
    }
    fn can_add(&self) -> bool {
        self.valid() && !self.changed() && self.selected.len() < 256 && self.loading.is_none()
    }
    fn can_save(&self) -> bool {
        self.valid()
            && (2..=256).contains(&self.selected.len())
            && self.loading.is_none()
            && (self.changed()
                || self.name.text.trim() != self.options["label"].as_str().unwrap_or_default())
    }
    fn toggle(&mut self, wallet: &str) {
        if self.loading.is_some()
            || (!self.existing() && wallet == self.anchor)
            || !self
                .choices
                .iter()
                .any(|c| c.wallet == wallet && c.available)
        {
            return;
        }
        if !self.selected.remove(wallet) {
            self.selected.insert(wallet.to_owned());
        }
        self.error = None;
    }
}

fn save(a: &mut App) {
    let Some(e) = &a.wallets.accounts.editor else {
        return;
    };
    if a.locked
        || a.prefs.hide_sensitive()
        || e.loading.is_some()
        || a.wallets.accounts.generation != Some(a.book_generation)
        || a.wallets.accounts.scope != a.expected_scope()
    {
        return;
    }
    let mut args = json!({"wallet":e.anchor,"revision":e.options["revision"]});
    if e.confirm && e.existing() {
        args["action"] = json!("group_dissolve");
    } else if e.can_save() {
        args["action"] = json!("group_save");
        args["members"] = json!(e.selected);
        args["label"] = json!(e.name.text.trim());
    } else {
        return;
    }
    let ticket = a.send_ticket(pro::CONFIG, args, "wallets.accounts.save");
    if let Some(e) = &mut a.wallets.accounts.editor {
        e.loading = Some(ticket);
        e.error = None;
        e.saving = true;
    }
}

pub(super) fn reply(a: &mut App, tag: &str, r: &Reply) {
    let Some(e) = &mut a.wallets.accounts.editor else {
        return;
    };
    e.loading = None;
    e.saving = false;
    if r.error.is_some() {
        e.confirm = false;
        e.error = Some(key(match r.error_detail["code"].as_str() {
            Some("wallet_accounts_duplicate") => "duplicate",
            Some("wallet_accounts_changed") => "changed",
            _ if tag.ends_with("options") => "unsupported",
            _ => "invalid",
        }));
        return;
    }
    if tag.ends_with("options") {
        e.load(&r.data);
        return;
    }
    let dissolved = r.data["dissolved"] == true;
    a.wallets.accounts = State::default();
    a.refresh_reads();
    if let Some(id) = r.data["group"].as_str() {
        open(a, id);
    } else if dissolved {
        a.navigate("/connections");
    }
    a.toast(
        ToastTone::Success,
        &key(if dissolved { "separated" } else { "saved" }),
        None,
        None,
    );
}

pub(super) fn start(a: &mut App) {
    let Some(e) = &a.wallets.accounts.editor else {
        return;
    };
    if !e.can_add()
        || a.locked
        || a.prefs.hide_sensitive()
        || a.wallets.accounts.scope != a.expected_scope()
        || a.wallets.accounts.generation != Some(a.book_generation)
    {
        return;
    }
    let Some(anchor) = e
        .choices
        .iter()
        .find(|c| c.wallet == e.anchor && c.available)
    else {
        return;
    };
    let parent = pro::Parent {
        wallet: e.anchor.clone(),
        label: e.name.text.trim().to_owned(),
        revision: e.options["revision"].as_str().unwrap_or_default().into(),
        script: match anchor.script.as_str() {
            "pkh" => Script::Pkh,
            "sh-wpkh" => Script::ShWpkh,
            "tr" => Script::Tr,
            "wsh" => Script::Wsh,
            "sh-wsh" => Script::ShWsh,
            "sh" => Script::Sh,
            _ => Script::Wpkh,
        },
        total: anchor
            .total
            .clamp(1, crate::wallets::script::Script::MAX_COSIGNERS),
        required: anchor
            .required
            .clamp(1, crate::wallets::script::Script::MAX_COSIGNERS),
        index: e.options["next_index"]
            .as_u64()
            .and_then(|n| n.try_into().ok()),
    };
    a.wallets.accounts.editor = None;
    pro::from_parent(a, parent);
}

fn close(a: &mut App) {
    super::escape(a);
}

fn row_for(e: &Editor, c: &Account, tk: &Tk) -> El {
    let enabled = c.available && (e.existing() || c.wallet != e.anchor);
    let selected = e.selected.contains(&c.wallet);
    let name = c.name.clone();
    let id = c.wallet.clone();
    let mut item = row()
        .key(format!("accounts-option-{id}"))
        .role("checkbox")
        .label(format!("{name} · {}", c.detail(false)))
        .checked(selected)
        .focusable(enabled)
        .disabled(!enabled)
        .w_full()
        .h(tk.r(3.55))
        .center_y()
        .px(tk.r(0.75))
        .gap(tk.r(0.8))
        .radius(tk.r(0.55));
    if enabled {
        item = item.hover(tk.accent).on_press(move |a: &mut App| {
            if let Some(e) = &mut a.wallets.accounts.editor {
                e.toggle(&id);
            }
        });
    }
    item.child(ui::checkbox_box(tk, selected, enabled))
        .child(
            col()
                .grow(1.)
                .w(0.)
                .gap(tk.r(0.12))
                .child(revealed(name, Cut::Middle).font(tk.tsm(550.)).color(tk.fg))
                .child(
                    revealed(c.detail(false), Cut::End)
                        .font(tk.txs(400.))
                        .color(tk.muted_fg),
                ),
        )
        .children(c.index.map(|i| ui::badge_secondary(tk, &format!("#{i}"))))
}

pub(in crate::wallets) fn mount(a: &App, tk: &Tk, layer: &mut Vec<El>) {
    let Some(e) = &a.wallets.accounts.editor else {
        return;
    };
    if a.locked
        || a.prefs.hide_sensitive()
        || a.wallets.accounts.generation != Some(a.book_generation)
        || a.wallets.accounts.scope != a.expected_scope()
    {
        return;
    }
    let title = key(if e.confirm {
        "dissolve"
    } else if e.existing() {
        "manage"
    } else {
        "organize"
    });
    let mut body = col()
        .w_full()
        .gap(tk.r(0.95))
        .child(super::super::signer_view::heading(tk, &title));
    if e.loading.is_some() {
        body = body.child(ui::helper(tk, &t("connections:draft.pending")));
    } else if e.confirm {
        body = body
            .child(ui::helper(
                tk,
                &tr(
                    "connections:accounts.confirm",
                    &[("name", e.options["label"].as_str().unwrap_or_default())],
                ),
            ))
            .child(ui::dialog_footer(
                tk,
                vec![
                    button(
                        tk,
                        "accounts-cancel",
                        Variant::Ghost,
                        Size::Sm,
                        None,
                        &t("common:actions.cancel"),
                        true,
                    )
                    .on_press(close),
                    button(
                        tk,
                        "accounts-confirm",
                        Variant::Destructive,
                        Size::Sm,
                        None,
                        &title,
                        true,
                    )
                    .on_press(save),
                ],
            ));
    } else if !e.choices.is_empty() {
        let label = key("walletName");
        body = body.child(ui::group(
            tk,
            vec![
                ui::label(tk, &label),
                ui::input(
                    tk,
                    "accounts-label",
                    &e.name,
                    &label,
                    "",
                    |a| &mut a.wallets.accounts.editor.get_or_insert_default().name,
                    false,
                ),
            ],
        ));
        if !e.valid() && !e.name.text.is_empty() {
            body = body.child(ui::helper(tk, &key("nameHint")));
        }
        if e.choices.len() > 6 {
            let placeholder = key("search");
            let input = crate::ui::fields::clearable_search(
                &e.query,
                |a: &mut App| &mut a.wallets.accounts.editor.get_or_insert_default().query,
                None,
            )
            .label(placeholder.clone())
            .placeholder(placeholder);
            body = body.child(
                crate::ui::fields::search_input(tk, input)
                    .key("accounts-search-field")
                    .w_full(),
            );
        }
        let query = e.query.text.trim().to_lowercase();
        let rows: Vec<_> = e
            .choices
            .iter()
            .filter(|c| {
                query.is_empty()
                    || format!("{} {}", c.name, c.detail(false))
                        .to_lowercase()
                        .contains(&query)
            })
            .collect();
        let mut list = col()
            .w_full()
            .key("accounts-options")
            .h(tk.r(3.55) * rows.len().clamp(1, 5) as f32)
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            });
        if rows.is_empty() {
            list = list.child(ui::helper(tk, &t("connections:workspace.noMatches")));
        }
        for c in rows {
            list = list.child(row_for(e, c, tk));
        }
        let mut choices = ui::card(tk).child(list);
        if e.can_add() {
            choices = choices.child(
                row()
                    .w_full()
                    .center_y()
                    .border_sides([1., 0., 0., 0.], tk.border)
                    .px(tk.r(0.35))
                    .py(tk.r(0.35))
                    .child(
                        button(
                            tk,
                            "accounts-new",
                            Variant::Ghost,
                            Size::Sm,
                            Some(&I::PLUS),
                            &key("add"),
                            true,
                        )
                        .on_press(start),
                    ),
            );
        }
        body = body.child(choices).child(ui::helper(
            tk,
            &key(if e.selected.len() == 1 && e.existing() {
                "minimum"
            } else {
                "help"
            }),
        ));
        let mut footer = row().w_full().center_y().gap(tk.r(0.6));
        if e.existing() {
            footer = footer.child(
                button(
                    tk,
                    "accounts-split",
                    Variant::Ghost,
                    Size::Sm,
                    None,
                    &key("dissolve"),
                    true,
                )
                .on_press(|a: &mut App| {
                    if let Some(e) = &mut a.wallets.accounts.editor {
                        e.confirm = true;
                    }
                }),
            );
        }
        footer = footer.child(rune::el().grow(1.));
        if e.existing() || e.selected.len() > 1 {
            let mut submit = button(
                tk,
                "accounts-save",
                Variant::Default,
                Size::Sm,
                None,
                &t("common:actions.save"),
                e.can_save(),
            );
            if e.can_save() {
                submit = submit.on_press(save);
            }
            footer = footer.child(submit);
        }
        body = body.child(footer);
    }
    if let Some(error) = &e.error {
        body = body.child(crate::ui::error_line(tk, error));
        if *error == key("changed") {
            let anchor = e.anchor.clone();
            body = body.child(
                button(
                    tk,
                    "accounts-reload",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &key("reload"),
                    true,
                )
                .on_press(move |a: &mut App| manage(a, &anchor)),
            );
        }
    }
    ui::dialog(
        a,
        tk,
        layer,
        "accounts-editor",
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
    fn the_first_account_stays_and_only_unchanged_membership_can_start_setup() {
        let mut e = Editor {
            anchor: "w".into(),
            ..Default::default()
        };
        let mut opts = json!({"wallet":"w","label":"Treasury","revision":"rev","accounts":[
            {"wallet":"w","name":"First","available":true,"selected":true},
            {"wallet":"b","name":"Second","available":true},
            {"wallet":"c","name":"Third","available":false}]});
        e.load(&opts);
        e.toggle("w");
        e.toggle("c");
        assert!(e.selected.contains("w") && !e.selected.contains("c"));
        assert!(e.can_add() && !e.can_save());
        e.toggle("b");
        assert!(!e.can_add() && e.can_save());
        e.name = TextEdit::new("   ");
        assert!(!e.can_save());
        opts["group"] = json!("group");
        opts["accounts"][1]["selected"] = json!(true);
        opts["accounts"][2]["selected"] = json!(true);
        e.load(&opts);
        assert!(e.changed() && e.can_save() && !e.can_add());
        e.toggle("w");
        assert!(!e.can_save());
    }
}
