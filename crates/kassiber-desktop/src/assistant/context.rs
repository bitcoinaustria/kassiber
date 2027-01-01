//! Local shortcuts for the expanded Assistant tab. Hovering only reads UI state.
use super::{chat, panel, pdf, thread::report};
use crate::app::App;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::{Cut, ic, oneline};
use rune::{El, Tx, col, el, row};

#[derive(Default)]
pub(super) struct Card {
    pub open: bool,
    hover: bool,
    focus: bool,
    deadline: Option<f64>,
}

fn available(a: &App) -> bool {
    super::expanded(a)
        && !a.prefs.hide_sensitive()
        && !a.switching()
        && a.assistant.menu.is_none()
        && a.assistant.thread.pdf.menu.is_none()
        && a.shell.popup.is_none()
        && a.assistant.pending_send.is_none()
}

pub(super) fn dismiss(a: &mut App) {
    a.assistant.context = Card::default();
}

fn schedule(a: &mut App, tx: &mut Tx) {
    if !available(a) {
        dismiss(a);
        return;
    }
    let c = &mut a.assistant.context;
    let show = c.hover || c.focus;
    c.deadline = None;
    if c.open != show {
        let delay = if show { 0.32 } else { 0.18 };
        c.deadline = Some(a.clock + delay);
        tx.wake_after(std::time::Duration::from_secs_f64(delay));
    }
}

pub(super) fn hover(a: &mut App, on: bool, tx: &mut Tx) {
    a.assistant.context.hover = on;
    schedule(a, tx);
}

pub(super) fn focus(a: &mut App, on: bool, tx: &mut Tx) {
    a.assistant.context.focus = on && tx.by_keys();
    schedule(a, tx);
}

pub(super) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    let c = &a.assistant.context;
    if !c.open && c.deadline.is_none() {
        return false;
    }
    if !available(a) {
        dismiss(a);
        return true;
    }
    let Some(until) = c.deadline else {
        return false;
    };
    if until > a.clock {
        tx.wake_after(std::time::Duration::from_secs_f64(until - a.clock));
        return false;
    }
    let c = &mut a.assistant.context;
    c.deadline = None;
    c.open = c.hover || c.focus;
    true
}

pub(super) fn mount(a: &App, tk: &Tk, layer: &mut Vec<El>) {
    if !a.assistant.context.open || !available(a) {
        return;
    }
    let line = |glyph: &'static rune::Icon, name: &str| {
        row()
            .w_full()
            .h(tk.r(2.))
            .center_y()
            .gap(tk.r(0.625))
            .px(tk.r(0.625))
            .radius(tk.r(0.375))
            .child(ic(glyph, tk.r(1.), tk.muted_fg).a11y_hidden())
            .child(
                col().w(0.).min_w(0.).grow(1.).child(
                    oneline::revealed(name, Cut::Middle)
                        .font(tk.tsm(500.))
                        .color(tk.fg),
                ),
            )
    };
    let action = |el: El, key: &str, name: &str| {
        el.key(key.to_owned())
            .label(name.to_owned())
            .role("button")
            .focusable(true)
            .hover(tk.accent)
            .focus_highlight(tk.accent)
            .on_focus_change(focus)
    };
    let mut body = col().w_full().padding(tk.r(0.125)).instant_changes();
    if let Some(status) = a.snapshot().and_then(|s| s.status.as_ref())
        && let Some(book) = status.profile.as_deref().or(status.workspace.as_deref())
    {
        if let Some(set) = status.workspace.as_deref().filter(|s| *s != book) {
            body = body.child(line(&I::FOLDER, set));
        }
        body = body.child(
            action(
                line(&I::BOOK_OPEN, book),
                "asst-context-book",
                &crate::shell::books::switch_label(a),
            )
            .child(ic(&I::CHEVRONS_UP_DOWN, tk.r(0.875), tk.muted_fg))
            .on_press(|a: &mut App, tx: &mut Tx| {
                dismiss(a);
                crate::shell::books::toggle(a, tx);
            }),
        );
    }
    let history = t("assistant:history.trigger");
    body = body.child(
        action(
            line(&I::HISTORY, &history),
            "asst-context-history",
            &history,
        )
        .on_press(|a: &mut App| {
            dismiss(a);
            super::open_history(a);
        }),
    );
    let mut files = col().w_full();
    let mut seen = std::collections::HashSet::new();
    if a.assistant.book.is_some() && a.assistant.book == chat::book_now(a) {
        for (i, name) in a
            .assistant
            .messages
            .iter()
            .rev()
            // A single answer can export several files. The last export
            // should be first just as it is across separate answers.
            .flat_map(|m| report::names(m).collect::<Vec<_>>().into_iter().rev())
            .filter(|n| pdf::previewable(n) && seen.insert(*n))
            .take(8)
            .enumerate()
        {
            let short = name.strip_prefix("kassiber-").unwrap_or(name);
            let mut item = action(
                line(pdf::icon(name), short),
                &format!("asst-context-pdf-{i}"),
                name,
            );
            if let Some(page) = pdf::page(a, name) {
                item = item.child(rune::text(page).font(tk.txs(500.)).color(tk.muted_fg));
            }
            let name = name.to_owned();
            files = files.child(item.on_press(move |a: &mut App| {
                dismiss(a);
                pdf::show(a, &name);
            }));
        }
        for (i, f) in a.assistant.chat_files.iter().enumerate() {
            let id = f.key.clone();
            let label = tr(
                "assistant:composer.chatFiles.removeNamed",
                &[("filename", &f.view.filename)],
            );
            let remove = panel::icon_xs(tk, &format!("asst-context-remove-{i}"), &I::X, label)
                .on_focus_change(focus)
                .on_press(move |a: &mut App| chat::remove_chat_file(a, &id));
            files = files.child(line(&I::PAPERCLIP, &f.view.filename).child(remove));
        }
        if !seen.is_empty() || !a.assistant.chat_files.is_empty() {
            body = body
                .child(el().w_full().h(1.).my(tk.r(0.375)).fill(tk.border))
                .child(
                    col()
                        .w_full()
                        .max_h(tk.r(16.))
                        .scroll(rune::ScrollSpec {
                            stick_bottom: false,
                        })
                        .child(files),
                );
        }
    }
    rune_kit::HoverCard::new("asst-context")
        .anchor_key("asst-tab")
        .open(true)
        .placement(rune_kit::Placement::BottomStart)
        .width(tk.r(19.))
        .gutter(5.)
        .role("group")
        .label(t("assistant:panel.title"))
        .on_hover_tx(hover)
        .on_escape(|a: &mut App, _| dismiss(a))
        .child(body)
        .build_overlay(&tk.kit(), layer);
}
