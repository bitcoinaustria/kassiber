use super::{Ask, Tabs, close, report};
use crate::app::App;
use crate::assistant::panel::icon_xs;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::toastopen::Act;
use crate::ui::{Cut, ic, oneline, popup::Popup};
use rune::{El, Key, KeyEvent, PointerPress, Tx, col, el, row};

fn add_label(tab: &super::Tab) -> String {
    if let Some(name) = tab.doc.member_name() {
        tr("assistant:pdf.addCsv", &[("name", name)])
    } else if tab.doc.grid.as_ref().is_some_and(|grid| !grid.csv) {
        t("assistant:pdf.addWorkbook")
    } else {
        t("assistant:pdf.add")
    }
}

fn tab(tabs: &Tabs, tk: &Tk, i: usize) -> El {
    let name = &tabs.items[i].name;
    let active = i == tabs.current;
    let ink = if active { tk.fg } else { tk.muted_fg };
    let hover = move |a: &mut App, on: bool, _: &mut Tx| {
        let hovered = &mut a.assistant.thread.pdf.hover;
        if on || *hovered == Some(i) {
            *hovered = on.then_some(i);
        }
    };
    let close_label = tr("assistant:pdf.close", &[("name", name)]);
    let close_button = row()
        .key(format!("asst-pdf-close-{i}"))
        .size(tk.r(1.), tk.r(1.))
        .shrink_by(0.)
        .center()
        .radius(tk.r(0.25))
        .hover(tk.muted)
        .role("button")
        .label(close_label.clone())
        .help(close_label)
        .focusable(true)
        .on_focus_change(hover)
        .on_press(move |a: &mut App| close(a, i))
        .child(ic(
            if tabs.hover == Some(i) {
                &I::X
            } else {
                super::icon(name)
            },
            tk.r(0.75),
            ink,
        ));
    let label = row()
        .key(format!("asst-pdf-tab-{i}"))
        .h_full()
        .min_w(0.)
        .grow(1.)
        .center_y()
        .role("tab")
        .focusable(active)
        .label(name.clone())
        .help(name.clone())
        .checked(active)
        .on_press(move |a: &mut App| {
            let tabs = &mut a.assistant.thread.pdf;
            if i < tabs.items.len() {
                tabs.current = i;
            }
        })
        .on_key(move |a: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            let n = a.assistant.thread.pdf.items.len();
            if n == 0 {
                return false;
            }
            let next = match ev.key {
                Key::Left => (i + n - 1) % n,
                Key::Right => (i + 1) % n,
                Key::Home => 0,
                Key::End => n - 1,
                Key::Delete | Key::Backspace => {
                    close(a, i);
                    return true;
                }
                _ => return false,
            };
            a.assistant.thread.pdf.current = next;
            tx.focus(format!("asst-pdf-tab-{next}"), true);
            true
        })
        .child(
            oneline::line(name.strip_prefix("kassiber-").unwrap_or(name), Cut::Middle)
                .font(tk.txs(500.))
                .color(ink)
                .shrink(),
        );
    row()
        .key(format!("asst-pdf-chip-{i}"))
        .w(tk.r(9.))
        .h(tk.r(1.5))
        .shrink_by(0.)
        .pl(tk.r(0.375))
        .pr(tk.r(0.5))
        .gap(tk.r(0.125))
        .center_y()
        .radius(tk.r(0.375))
        .fill(if active {
            tk.accent
        } else {
            rune::Color::TRANSPARENT
        })
        .hover(if active {
            tk.accent
        } else {
            tk.accent.alpha(0.6)
        })
        .on_hover_change(hover)
        .on_middle_press(move |a: &mut App, _: &mut Tx| close(a, i))
        .on_secondary_press(move |a: &mut App, p: PointerPress, tx: &mut Tx| {
            crate::ui::popup::note_open(tx.by_keys());
            a.assistant.thread.pdf.menu = Some((i, [p.x, p.y]));
        })
        .child(close_button)
        .child(label)
}

pub(super) fn bar(app: &App, tk: &Tk, width: f32, compact: bool) -> El {
    let tabs = &app.assistant.thread.pdf;
    let mut bar = super::pane::bar(tk);
    if compact {
        bar = bar.child(
            icon_xs(
                tk,
                "asst-pdf-chat",
                &I::ARROW_LEFT,
                t("assistant:dock.conversation"),
            )
            .on_press(|a: &mut App| a.assistant.thread.pdf.chat = true),
        );
    }
    let count = tabs.items.len();
    let current = tabs.current;
    let list = row()
        .role("tablist")
        .label(t("assistant:pdf.tabs"))
        .gap(tk.r(0.25))
        .center_y()
        .shrink_by(0.)
        .children((0..count).map(|i| tab(tabs, tk, i)));
    bar = bar.child(
        row()
            .key("asst-pdf-strip")
            .w(0.)
            .min_w(0.)
            .grow(1.)
            .center_y()
            .scroll_x()
            .child(list)
            .child(
                el().key(format!("pdf-active-{current}-{count}-{}", width.round()))
                    .absolute(0., 0.)
                    .on_mount(move |_: &mut App, tx| {
                        tx.scroll_into_view_in(
                            "asst-pdf-strip",
                            format!("asst-pdf-chip-{current}"),
                        );
                    }),
            ),
    );
    if width < tk.r(9. + count as f32 * 9.25) && count > 1 {
        for (dir, glyph, dx) in [
            ("left", &I::CHEVRON_LEFT, -1.),
            ("right", &I::CHEVRON_RIGHT, 1.),
        ] {
            let step = dx * tk.r(9.25);
            bar = bar.child(
                icon_xs(
                    tk,
                    &format!("asst-pdf-{dir}"),
                    glyph,
                    t(&format!("assistant:pdf.{dir}")),
                )
                .on_press(move |_: &mut App, tx: &mut Tx| {
                    tx.scroll_by_f64("asst-pdf-strip", Some(step.into()), None)
                }),
            );
        }
    }
    if tabs.items[current].upload.is_none() {
        if tabs.items[current].stored.is_none() {
            let name = tabs.items[current].name.clone();
            let reveal = name.clone();
            bar = bar
                .child(
                    icon_xs(
                        tk,
                        "asst-pdf-reveal",
                        &I::FOLDER_OPEN,
                        crate::toastopen::reveal_label(crate::persist::file::Os::current()),
                    )
                    .on_press(move |a: &mut App| report::action(a, &reveal, Act::Reveal)),
                )
                .child(
                    icon_xs(
                        tk,
                        "asst-pdf-external",
                        &I::EXTERNAL_LINK,
                        t("assistant:pdf.external"),
                    )
                    .on_press(move |a: &mut App| report::action(a, &name, Act::Open)),
                );
        }
        let ask = Ask::new(tabs, current);
        let action = icon_xs(
            tk,
            "asst-pdf-ask",
            &I::MESSAGE_SQUARE_PLUS,
            add_label(&tabs.items[current]),
        );
        bar = bar.child(if let Some(ask) = ask {
            action.on_press(move |a: &mut App, tx: &mut Tx| ask.apply(a, tx))
        } else {
            action.disabled(true).opacity(0.45)
        });
    }
    if !compact {
        bar = bar.child(
            super::pane::maximize(
                tk,
                "asst-pdf-max",
                tabs.split.maximized,
                "assistant:pdf.restore",
            )
            .on_press(|a: &mut App, tx: &mut Tx| {
                tx.instant();
                let tabs = &mut a.assistant.thread.pdf;
                tabs.split.maximized = !tabs.split.maximized;
            }),
        );
    }
    bar
}

pub(in crate::assistant) fn menu(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    let tabs = &app.assistant.thread.pdf;
    let Some((i, [x, y])) = tabs.menu else { return };
    let Some(tab) = tabs.items.get(i) else { return };
    let anchor = "asst-pdf-menu-anchor";
    layer.push(el().key(anchor).absolute(x, y).size(1., 1.));
    let dismiss = |a: &mut App| a.assistant.thread.pdf.menu = None;
    let mut popup = Popup::menu(anchor, dismiss).list_key("asst-pdf-menu");
    if let Some(ask) = Ask::new(tabs, i) {
        let id = "pdf-menu-ask";
        let label = add_label(tab);
        popup.item(
            crate::shell::menu_row(tk, id, Some(&I::MESSAGE_SQUARE_PLUS), &label, None).on_press(
                move |a: &mut App, tx: &mut Tx| {
                    ask.apply(a, tx);
                    dismiss(a);
                },
            ),
            id,
            label,
            true,
            false,
        );
    }
    if tab.upload.is_none() && tab.stored.is_none() {
        for (key, icon, label, act) in [
            (
                "open",
                &I::EXTERNAL_LINK,
                t("assistant:pdf.external"),
                Act::Open,
            ),
            (
                "reveal",
                &I::FOLDER_OPEN,
                crate::toastopen::reveal_label(crate::persist::file::Os::current()),
                Act::Reveal,
            ),
        ] {
            let id = format!("pdf-menu-{key}");
            let name = tab.name.clone();
            popup.item(
                crate::shell::menu_row(tk, &id, Some(icon), &label, None).on_press(
                    move |a: &mut App| {
                        dismiss(a);
                        report::action(a, &name, act);
                    },
                ),
                id,
                label,
                true,
                false,
            );
        }
        popup.add(el().w_full().h(1.).my(tk.r(0.25)).fill(tk.border));
    }
    let n = tabs.items.len();
    for (key, label, enabled) in [
        ("close", "common:actions.close", true),
        ("others", "assistant:pdf.others", n > 1),
        ("after", "assistant:pdf.after", i + 1 < n),
        ("all", "assistant:pdf.all", true),
    ] {
        let id = format!("pdf-menu-{key}");
        let label = t(label);
        popup.item(
            crate::shell::menu_row(tk, &id, None, &label, None)
                .opacity(if enabled { 1. } else { 0.45 })
                .on_press(move |a: &mut App| {
                    dismiss(a);
                    for j in (0..n).rev() {
                        if match key {
                            "close" => i == j,
                            "others" => i != j,
                            "after" => j > i,
                            _ => true,
                        } {
                            close(a, j);
                        }
                    }
                }),
            id,
            label,
            enabled,
            false,
        );
    }
    popup.mount(
        tk,
        layer,
        col()
            .w(tk.r(14.))
            .padding(tk.r(0.25))
            .label(t("assistant:pdf.tabs")),
        |l| crate::shell::glass(tk, l),
        rune_kit::Placement::BottomStart,
        2.,
    );
}
