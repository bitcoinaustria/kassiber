//! Public-key entry is progress only. The daemon checks every key at review.
use super::*;

const VISIBLE: usize = 5;

pub(super) fn number(index: usize) -> String {
    tr("connections:pro.signer", &[("n", &(index + 1).to_string())])
}

fn entry(tk: &Tk, s: &Setup, i: usize, query: &str, wide: bool) -> Option<El> {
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
    let mut item = row()
        .key(format!("pro-slot-{i}"))
        .role("tab")
        .focusable(true)
        .focus_selected(active)
        .checked(active)
        .label(label.clone())
        .w_full()
        .center_y()
        .gap(tk.r(0.65))
        .px(tk.r(0.7))
        .h(tk.r(if wide { 3.1 } else { 2.2 }))
        .radius(tk.r(0.5))
        .hover(tk.accent);
    if active {
        item = item.fill(tk.row_active);
    }
    let name = text(name.to_owned())
        .font(tk.tsm(if active { 600. } else { 480. }))
        .color(tk.fg)
        .help_when_truncated(label)
        .truncate();
    let status = text(status)
        .font(tk.txs(400.))
        .color(tk.muted_fg)
        .truncate();
    let identity = if wide {
        col().gap(tk.r(0.1)).child(name).child(status)
    } else {
        row()
            .center_y()
            .gap(tk.r(0.5))
            .child(name.grow(1.).w(0.))
            .child(status.shrink())
    };
    Some(
        item.child(slot.lifehash(fingerprint, tk.r(1.35)).unwrap_or_else(|| {
            ic(
                if entered {
                    &I::KEY_ROUND
                } else {
                    &I::CIRCLE_DASHED
                },
                tk.r(0.95),
                if entered { tk.muted_fg } else { ink },
            )
        }))
        .child(identity.grow(1.).w(0.))
        .children(active.then(|| ic(&I::CHEVRON_RIGHT, tk.r(0.9), ink)))
        .on_press(move |a: &mut App, tx: &mut Tx| {
            let s = &mut a.wallets.pro;
            if s.index != i {
                s.select(i);
            }
            s.search = TextEdit::default();
            tx.scroll_into_view(format!("pro-slot-{i}"));
        }),
    )
}

fn list(tk: &Tk, s: &Setup, wide: bool) -> El {
    let total = s.slots.len();
    let count = s
        .slots
        .iter()
        .filter(|v| !v.key.text.trim().is_empty())
        .count();
    let title = t("connections:pro.keys");
    let progress = tr(
        "connections:walletTask.keyCount",
        &[("done", &count.to_string()), ("total", &total.to_string())],
    );
    let mut body = col().key("pro-roster").w_full().gap(tk.r(0.55)).child(
        row()
            .w_full()
            .center_y()
            .justify_between()
            .child(text(title.clone()).font(tk.tsm(600.)).color(tk.fg))
            .child(text(progress).font(tk.txs(500.)).color(tk.muted_fg)),
    );
    if total > VISIBLE {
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
    let mut rows = col()
        .key("pro-slots")
        .w_full()
        .min_h(0.)
        .max_h(tk.r(if wide { 3.1 * VISIBLE as f32 } else { 2.2 * 3. }))
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .role("tablist")
        .focus_group()
        .label(title);
    let mut any = false;
    for i in 0..total {
        if let Some(item) = entry(tk, s, i, &query, wide) {
            rows = rows.child(item);
            any = true;
        }
    }
    if !any {
        rows = rows.child(ui::helper(tk, &t("connections:walletTask.noSigner")));
    }
    body.child(rows)
}

pub(super) fn with_editor(tk: &Tk, s: &Setup, layout: workspace::Layout, editor: El) -> El {
    if !s.adding || s.slots.len() == 1 {
        return editor;
    }
    let roster = list(tk, s, layout.split);
    if layout.split {
        row()
            .key("pro-signers")
            .w_full()
            .items_start()
            .gap(tk.r(1.4))
            .child(roster.w(tk.r(14.5)))
            .child(editor.w(0.).grow(1.))
    } else {
        col()
            .key("pro-signers")
            .w_full()
            .gap(tk.r(1.))
            .child(roster)
            .child(editor)
    }
}
