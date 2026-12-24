//! Public-key entry is progress only. The daemon checks every key at review.
use super::*;

pub(super) fn number(index: usize) -> String {
    tr("connections:pro.signer", &[("n", &(index + 1).to_string())])
}

fn tab(tk: &Tk, s: &Setup, i: usize, query: &str) -> Option<El> {
    let slot = &s.slots[i];
    let active = s.index == i;
    let entered = !slot.key.text.trim().is_empty();
    let fallback = number(i);
    let name = match slot.name.text.trim() {
        "" => slot.model.map_or(fallback.as_str(), |model| model.label()),
        name => name,
    };
    let fingerprint = slot.fingerprint();
    if !query.is_empty() {
        let matches = match query.parse::<usize>() {
            Ok(n) if query.len() <= 2 => n == i + 1,
            _ => name.to_lowercase().contains(query) || fingerprint.to_lowercase().contains(query),
        };
        if !matches {
            return None;
        }
    }
    let status = if !entered {
        t("connections:walletTask.noKey")
    } else if fingerprint.is_empty() {
        t("connections:pro.entered")
    } else {
        fingerprint.to_owned()
    };
    let label = if name == fallback {
        format!("{name} · {status}")
    } else {
        format!("{fallback} · {name} · {status}")
    };
    let ink = if active { tk.fg } else { tk.muted_fg };
    let mark = slot
        .lifehash(tk, fingerprint, tk.r(1.25))
        .unwrap_or_else(|| {
            ic(
                if entered {
                    &I::KEY_ROUND
                } else {
                    &I::CIRCLE_DASHED
                },
                tk.r(1.),
                ink,
            )
        });
    let content = row()
        .w_full()
        .h(tk.r(2.6))
        .center()
        .gap(tk.r(0.55))
        .px(tk.r(1.))
        .child(mark)
        .child(
            text(name.to_owned())
                .font(tk.tsm(if active { 600. } else { 500. }))
                .color(ink)
                .min_w(0.)
                .shrink()
                .truncate(),
        );
    let item = col()
        .key(format!("pro-slot-{i}"))
        .role("tab")
        .focusable(true)
        .focus_selected(active)
        .checked(active)
        .label(label.clone())
        .help(label)
        .min_w(tk.r(7.5))
        .max_w(tk.r(12.))
        .hover(tk.accent)
        .child(content)
        .child(
            rune::el()
                .w_full()
                .h(2.)
                .fill(if active { tk.fg } else { tk.border }),
        );
    Some(item.on_press(move |a: &mut App, tx: &mut Tx| {
        let s = &mut a.wallets.pro;
        if s.index != i {
            s.select(i);
        }
        s.search = TextEdit::default();
        tx.scroll_into_view(format!("pro-slot-{i}"));
    }))
}

pub(super) fn with_editor(tk: &Tk, s: &Setup, editor: El, roomy: bool) -> El {
    if !s.adding || s.slots.len() == 1 {
        return editor;
    }
    let total = s.slots.len();
    let mut body = col()
        .key("pro-signers")
        .w_full()
        .gap(tk.r(if roomy { 1.5 } else { 1. }));
    if total > 5 {
        let find = t("connections:walletTask.findSigner");
        let input = crate::ui::fields::clearable_search(
            &s.search,
            |a: &mut App| &mut a.wallets.pro.search,
            None,
        )
        .label(find.clone())
        .placeholder(find);
        body = body.child(
            crate::ui::fields::search_input(tk, input)
                .key("pro-find-field")
                .w_full(),
        );
    }
    let query = s.search.text.trim().to_lowercase();
    let mut tabs = row()
        .key("pro-slots")
        .min_w(0.)
        .scroll_x()
        .scroll_x_wheel(true)
        .scroll_edge_fade(tk.r(0.6))
        .role("tablist")
        .focus_group()
        .label(tr(
            "connections:walletTask.keyCount",
            &[
                (
                    "done",
                    &s.slots
                        .iter()
                        .filter(|v| !v.key.text.trim().is_empty())
                        .count()
                        .to_string(),
                ),
                ("total", &total.to_string()),
            ],
        ));
    let mut any = false;
    for i in 0..total {
        if let Some(item) = tab(tk, s, i, &query) {
            tabs = tabs.child(item);
            any = true;
        }
    }
    if !any {
        tabs = tabs.child(ui::helper(tk, &t("connections:walletTask.noSigner")));
    }
    body.child(
        row()
            .w_full()
            .items_end()
            .child(tabs.shrink())
            .child(rune::el().grow(1.).h(2.).fill(tk.border)),
    )
    .child(editor)
}
