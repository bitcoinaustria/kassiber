//! Plain-text release notes share the offer's lifetime and never start a job.
use super::view::{github, note};
use super::{Change, Dialog, Section};
use crate::app::App;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::outline_button;
use rune::{El, col, row, text};
use rune_kit::{ScrollBar, ScrollBarStyle};

pub(super) fn read_changes(app: &mut App, open: bool) {
    if let Some(Dialog::Available {
        reading, changelog, ..
    }) = &mut app.native.update.dialog
    {
        *reading = open && !changelog.is_empty();
    }
}

fn heading(section: Section) -> String {
    t(match section {
        Section::Breaking => "chrome:shell.changes.breaking",
        Section::Added => "chrome:shell.changes.added",
        Section::Fixed => "chrome:shell.changes.fixed",
        Section::Other => "chrome:shell.changes.other",
    })
}

fn bullet(tk: &Tk, line: &str) -> El {
    // Kassiber entries often start with a short topic, e.g. “Wallets: …”.
    let spans = line
        .split_once(": ")
        .filter(|(topic, _)| topic.len() <= 32)
        .map(|(topic, _)| rune::Span::new(0, topic.len() + 1).weight(600.0))
        .into_iter()
        .collect();
    row()
        .w_full()
        .gap(tk.r(0.5))
        .child(
            text("•")
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .a11y_hidden(),
        )
        .child(
            rune::rich(line.to_owned(), spans)
                .font(tk.tsm(400.0))
                .color(tk.fg)
                .wrap_anywhere()
                .grow(1.0)
                .min_w(0.0),
        )
}

pub(super) fn render(
    app: &App,
    tk: &Tk,
    card: El,
    latest: &str,
    url: &str,
    items: &[Change],
) -> El {
    let title = tr("chrome:shell.changes.title", &[("version", latest)]);
    let long = items.len() > 7 || items.iter().map(|item| item.text.len()).sum::<usize>() > 900;
    let mut list = col().w_full().gap(tk.r(1.25)).pr(tk.r(0.75));
    // Keep compatibility warnings first, even if a release lists features first.
    for section in [
        Section::Breaking,
        Section::Added,
        Section::Fixed,
        Section::Other,
    ] {
        let group = items.iter().filter(|item| item.section == section);
        let count = group.clone().count();
        if count == 0 {
            continue;
        }
        let mut label = heading(section);
        if long {
            label = format!("{label} · {count}");
        }
        list = list.child(
            col()
                .w_full()
                .gap(tk.r(0.625))
                .child(text(label).font(tk.tsm(600.0)).color(tk.fg))
                .children(group.map(|item| bullet(tk, &item.text))),
        );
    }
    // Keep the title and the way back in view even on a short, zoomed window.
    let height = (crate::shell::window_h(app) - tk.r(14.0)).clamp(tk.r(6.0), tk.r(26.0));
    let body = col()
        .key("update-notes-list")
        .w_full()
        .max_h(height)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(list)
        .scroll_bar_styled(
            ScrollBarStyle::neutral(tk.dark)
                .always_visible()
                .inside()
                .thumb(tk.fg.alpha(0.35)),
        );
    card.w(tk.r(if long { 36.0 } else { 30.0 }))
        .role("dialog")
        .label(title.clone())
        .child(
            col()
                .key("update-notes-header")
                .w_full()
                .gap(tk.r(0.375))
                .child(
                    text(title)
                        .font(tk.tlg(600.0))
                        .color(tk.fg)
                        .wrap_anywhere()
                        .w_full(),
                )
                .child(note(tk, t("chrome:shell.changes.source"))),
        )
        .child(body)
        .child(
            row()
                .key("update-notes-actions")
                .w_full()
                .center_y()
                .child(github(tk, url))
                .child(row().grow(1.0))
                .child(
                    outline_button(
                        tk,
                        "update-notes-back",
                        Some(&I::ARROW_LEFT),
                        &t("chrome:shell.changes.back"),
                    )
                    .autofocus()
                    .on_press(|a: &mut App| read_changes(a, false)),
                ),
        )
}
