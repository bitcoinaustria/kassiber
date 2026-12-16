//! Local spending rules, coin collections and transaction notes.
use super::*;
use crate::ui::{button::icon_button, ic};

#[derive(Default)]
pub(in crate::wallets::detail) struct Tools {
    collections: bool,
    tag: TextEdit,
    rules: bool,
    limit: TextEdit,
    editing: Option<String>,
    pub(super) note: TextEdit,
    pub(super) change: TextEdit,
}
pub(super) fn update(a: &mut App, kind: &str, subjects: Value, detail: Value) {
    let d = &a.wallets.detail;
    if d.queue.pending.is_some() || !d.queue.workspace["revision"].is_i64() {
        return;
    }
    queue::send(
        a,
        json!({"action":"organize","wallet":d.wallet,"revision":d.queue.workspace["revision"],"kind":kind,"subjects":subjects,"detail":detail}),
        queue::Action::Organize,
    );
}
pub(super) fn rules(a: &App, tk: &Tk, options: bool) -> Option<El> {
    let q = &a.wallets.detail.queue;
    if !q.workspace["revision"].is_i64() {
        return None;
    }
    let p = &q.workspace["policy"]["send"];
    if !options
        && p["allowlist"] != true
        && !p["limit"].is_u64()
        && !a
            .wallets
            .detail
            .draft
            .as_ref()
            .is_some_and(|f| !f.payment.height.text.trim().is_empty())
    {
        return None;
    }
    let mut title = t("connections:advanced.rules");
    if p["allowlist"] == true {
        title.push_str(" · ✓");
    }
    if let Some(limit) = p["limit"].as_u64() {
        title.push_str(&format!(" · {}", sats(limit)));
    }
    let mut panel = col().w_full().gap(tk.r(0.5)).child(
        compose::disclosure(tk, "wd-rules", &title, "", q.tools.rules).on_press(|a: &mut App| {
            let q = &mut a.wallets.detail.queue;
            let p = &q.workspace["policy"]["send"];
            q.tools.rules = !q.tools.rules;
            if let Some(f) = &mut a.wallets.detail.draft {
                f.clear_restriction = false;
            }
            q.tools.limit = TextEdit::new(
                p["limit"]
                    .as_u64()
                    .map(|n| n.to_string())
                    .unwrap_or_default(),
            );
        }),
    );
    if let Some(f) = &a.wallets.detail.draft
        && (q.tools.rules || !f.payment.height.text.trim().is_empty())
    {
        let label = t("connections:advanced.lock");
        panel = panel.child(ui::helper(tk, &label)).child(
            ui::field_frame(tk, "wd-lock-height")
                .h(tk.r(2.25))
                .center_y()
                .child(
                    rune::text_input(&f.payment.height, tk.tsm(450.))
                        .single_line()
                        .px(tk.r(0.75))
                        .grow(1.)
                        .key("wd-lock-height-input")
                        .label(label)
                        .placeholder(t("connections:advanced.defaultHeight"), tk.muted_fg)
                        .color(tk.fg)
                        .on_edit_opt(|a: &mut App| {
                            Some(&mut a.wallets.detail.draft.as_mut()?.payment.height)
                        }),
                ),
        );
        if !f.payment.height.text.trim().is_empty() {
            panel = panel.child(ui::helper(
                tk,
                &t(if f.payment.lock_height().is_some() {
                    "connections:advanced.heightHelp"
                } else {
                    "connections:advanced.badHeight"
                }),
            ));
        }
    }
    if q.tools.rules {
        let clear = p["allowlist"] == true
            && a.wallets
                .detail
                .draft
                .as_ref()
                .is_some_and(|f| f.clear_restriction);
        let limit = intent::amount(&q.tools.limit.text, false);
        let label = t("connections:advanced.limit");
        panel = panel
            .child(ui::helper(tk, &t("connections:advanced.ruleHelp")))
            .child(ui::input(
                tk,
                "wd-limit",
                &q.tools.limit,
                &label,
                &label,
                |a| &mut a.wallets.detail.queue.tools.limit,
                false,
            ))
            .child(
                row()
                    .flex_wrap()
                    .gap(tk.r(0.5))
                    .children((p["allowlist"] == true).then(|| {
                        button(
                            tk,
                            "wd-clear-restriction",
                            if clear {
                                Variant::Default
                            } else {
                                Variant::Outline
                            },
                            Size::Sm,
                            None,
                            &t("connections:advanced.clearRestriction"),
                            true,
                        )
                        .on_press(move |a: &mut App| {
                            if let Some(f) = &mut a.wallets.detail.draft {
                                f.clear_restriction = !clear;
                            }
                        })
                    }))
                    .child(
                        button(
                            tk,
                            "wd-save-policy",
                            Variant::Outline,
                            Size::Sm,
                            None,
                            &t(if clear {
                                "connections:advanced.confirmRemove"
                            } else {
                                "connections:advanced.save"
                            }),
                            limit.is_some() || q.tools.limit.text.trim().is_empty(),
                        )
                        .on_press(move |a: &mut App| {
                            update(
                                a,
                                "policy",
                                json!(["send"]),
                                if clear {
                                    json!({"limit":limit,"clear_restriction":true})
                                } else {
                                    json!({"limit":limit})
                                },
                            )
                        }),
                    ),
            );
    }
    Some(panel)
}
pub(in crate::wallets::detail) fn unlock(tk: &Tk, key: &str, op: String) -> El {
    icon_button(
        tk,
        format!("wd-unlock-{key}"),
        Variant::Ghost,
        tk.r(2.),
        &I::LOCK,
        tk.r(1.),
        t("connections:advanced.unlock"),
    )
    .on_press(move |a: &mut App| update(a, "coin", json!([op]), json!({"locked":false})))
}
fn selected(a: &mut App, v: Value) {
    let keys = json!(a.wallets.detail.selected.keys().collect::<Vec<_>>());
    update(a, "coin", keys, v);
}
pub(in crate::wallets::detail) fn actions(a: &App, tk: &Tk) -> El {
    let d = &a.wallets.detail;
    let mut line = row().center_y().gap(tk.r(0.4)).flex_wrap();
    if !d.selected.is_empty() {
        line = line.child(
            icon_button(
                tk,
                "wd-lock-coins",
                Variant::Ghost,
                tk.r(2.),
                &I::LOCK,
                tk.r(1.),
                t("connections:advanced.freeze"),
            )
            .on_press(|a: &mut App| selected(a, json!({"locked":true}))),
        );
        if d.selected.len() > 1 {
            line = line.child(
                button(
                    tk,
                    "wd-consolidate",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("connections:advanced.merge"),
                    true,
                )
                .help(t("connections:draft.linkCoins"))
                .on_press(|a: &mut App| {
                    if a.wallets.detail.draft.is_some() || a.wallets.detail.selected.len() < 2 {
                        return;
                    }
                    start_payment(a);
                    own::consolidate(a);
                }),
            );
        }
    }
    line.child(
        icon_button(
            tk,
            "wd-collections",
            Variant::Ghost,
            tk.r(2.),
            &I::TAGS,
            tk.r(1.),
            t("connections:advanced.collections"),
        )
        .on_press(|a: &mut App| {
            let q = &mut a.wallets.detail.queue;
            q.tools.collections = !q.tools.collections;
        }),
    )
}
fn color(tk: &Tk, n: u64) -> rune::Color {
    match n {
        1 => tk.chart_btc,
        2 => ui::h("#28ad92"),
        3 => ui::h("#9575df"),
        4 => ui::h("#558bd6"),
        _ => tk.muted_fg,
    }
}
pub(in crate::wallets::detail) fn marker(a: &App, tk: &Tk, op: &str) -> Option<El> {
    let state = &a.wallets.detail.queue.workspace;
    let tag = state["coin"][op]["tag"]
        .as_str()
        .filter(|s| !s.is_empty())?;
    Some(
        text(tag.to_owned())
            .truncate()
            .font(tk.txs(550.))
            .color(color(
                tk,
                state["collection"][tag]["color"]
                    .as_u64()
                    .unwrap_or_default(),
            )),
    )
}
pub(in crate::wallets::detail) fn panel(a: &App, tk: &Tk) -> Option<El> {
    let d = &a.wallets.detail;
    let q = &d.queue;
    let mut panel = col().w_full().gap(tk.r(0.55)).padding(tk.r(0.8));
    if q.failed {
        panel = panel.child(crate::ui::error_line(tk, t("connections:advanced.failed")));
    }
    if !q.tools.collections {
        return q.failed.then_some(panel);
    }
    let tag = q.tools.tag.text.trim().to_owned();
    let current = &q.workspace["collection"][&tag];
    let locked = current["locked"] == true;
    let shade = current["color"].as_u64().unwrap_or_default();
    let label = t("connections:advanced.tag");
    let mut line = row().center_y().gap(tk.r(0.5)).flex_wrap().child(
        ui::input(
            tk,
            "wd-tag",
            &q.tools.tag,
            &label,
            &label,
            |a| &mut a.wallets.detail.queue.tools.tag,
            false,
        )
        .min_w(tk.r(11.))
        .grow(1.),
    );
    if !d.selected.is_empty() {
        let val = tag.clone();
        line = line.child(
            button(
                tk,
                "wd-set-tag",
                Variant::Outline,
                Size::Sm,
                None,
                &t(if tag.is_empty() {
                    "connections:advanced.untag"
                } else {
                    "connections:advanced.assign"
                }),
                true,
            )
            .on_press(move |a: &mut App| selected(a, json!({"tag":val}))),
        );
    }
    let mut tags = std::collections::BTreeSet::from([String::new()]);
    for obj in q.workspace["coin"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
    {
        if let Some(tag) = obj["tag"].as_str() {
            tags.insert(tag.to_owned());
        }
    }
    tags.extend(
        q.workspace["collection"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.keys())
            .cloned(),
    );
    let mut choices = row().w_full().gap(tk.r(0.45)).flex_wrap();
    for (i, key) in tags
        .into_iter()
        .filter(|s| s.to_lowercase().contains(&tag.to_lowercase()))
        .take(16)
        .enumerate()
    {
        let group = &q.workspace["collection"][&key];
        let name = if key.is_empty() {
            t("connections:advanced.untagged")
        } else {
            key.clone()
        };
        choices = choices.child(
            row()
                .key(format!("wd-tag-{i}"))
                .focusable(true)
                .role("button")
                .label(name.clone())
                .padding(tk.r(0.36))
                .center_y()
                .gap(tk.r(0.35))
                .hover(tk.muted)
                .child(ic(
                    if group["locked"] == true {
                        &I::LOCK
                    } else {
                        &I::TAG
                    },
                    tk.r(0.9),
                    color(tk, group["color"].as_u64().unwrap_or_default()),
                ))
                .child(text(name).font(tk.tsm(450.)).color(tk.fg))
                .on_press(move |a: &mut App| {
                    a.wallets.detail.queue.tools.tag = TextEdit::new(&key)
                }),
        );
    }
    let next = tag.clone();
    line = line
        .child(
            icon_button(
                tk,
                "wd-color",
                Variant::Outline,
                tk.r(2.),
                &I::TAG,
                tk.r(1.),
                t("connections:advanced.color"),
            )
            .on_press(move |a: &mut App| {
                update(
                    a,
                    "collection",
                    json!([next]),
                    json!({"color":(shade+1)%5,"locked":locked}),
                )
            }),
        )
        .child(
            button(
                tk,
                "wd-collection-lock",
                Variant::Outline,
                Size::Sm,
                Some(if locked { &I::LOCK_OPEN } else { &I::LOCK }),
                &t(if locked {
                    "connections:advanced.unfreeze"
                } else {
                    "connections:advanced.auto"
                }),
                true,
            )
            .on_press(move |a: &mut App| {
                update(
                    a,
                    "collection",
                    json!([tag]),
                    json!({"color":shade,"locked":!locked}),
                )
            }),
        );
    Some(
        panel
            .child(choices)
            .child(line)
            .child(ui::helper(tk, &t("connections:advanced.collectionHelp"))),
    )
}

pub(super) fn note(a: &App, tk: &Tk, r: &Value) -> Option<El> {
    let q = &a.wallets.detail.queue;
    if !q.workspace["revision"].is_i64() {
        return None;
    }
    let id = r["proposal_txid"].as_str()?.to_owned();
    let op = format!(
        "{}:{}",
        id,
        r["recipients"].as_array().map_or(1, Vec::len) + usize::from(r["self_spend"].is_object())
    );
    let note = q.workspace["note"][&id]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let change = q.workspace["coin"][&op]["tag"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let edit = q.tools.editing.as_ref() == Some(&id);
    let title = t("connections:advanced.note");
    let mut panel = col().w_full().gap(tk.r(0.5));
    if !note.is_empty() {
        panel = panel.child(ui::helper(tk, &note));
    }
    if !change.is_empty() && r["change"].is_string() {
        panel = panel.child(ui::badge_secondary(tk, &change));
    }
    panel = panel.child(
        button(
            tk,
            "wd-tx-note",
            Variant::Ghost,
            Size::Sm,
            Some(&I::PENCIL),
            &title,
            true,
        )
        .on_press(move |a: &mut App| {
            let tools = &mut a.wallets.detail.queue.tools;
            tools.editing = (!edit).then(|| id.clone());
            tools.note = TextEdit::new(&note);
            tools.change = TextEdit::new(&change);
        }),
    );
    if edit {
        panel = panel.child(ui::input(
            tk,
            "wd-note",
            &q.tools.note,
            &title,
            &title,
            |a| &mut a.wallets.detail.queue.tools.note,
            false,
        ));
        if r["change"].is_string() {
            let tag = t("connections:advanced.changeCollection");
            panel = panel.child(ui::input(
                tk,
                "wd-note-change",
                &q.tools.change,
                &tag,
                &tag,
                |a| &mut a.wallets.detail.queue.tools.change,
                false,
            ));
        }
        panel = panel.child(
            button(
                tk,
                "wd-note-apply",
                Variant::Outline,
                Size::Sm,
                None,
                &t("connections:advanced.save"),
                q.tools.note.text.chars().count() <= 240
                    && q.tools.change.text.chars().count() <= 40,
            )
            .on_press(|a: &mut App| request(a, Action::Note)),
        );
    }
    Some(panel)
}
