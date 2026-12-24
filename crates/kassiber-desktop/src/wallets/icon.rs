//! A small picture per wallet, chosen by the user and kept on this device. The desktop
//! preferences hold the two list positions under a hash of the book and the wallet, never a
//! name. Without a choice, and while amounts are hidden, the wallet shows its usual logo.
use super::{conn::Conn, detail::ui};
use crate::{
    app::App,
    i18n::t,
    icons as I,
    theme::Tk,
    ui::{
        button::{Size, Variant, button},
        dot, ic,
    },
};
use rune::{Color, El, Icon, col, row, text};
use std::sync::Arc;

/// Stored by position: append only.
const PICTURES: [(&Icon, &str); 8] = [
    (&I::LOCK_KEYHOLE, "vault"),
    (&I::WALLET, "everyday"),
    (&I::TRENDING_UP, "savings"),
    (&I::LANDMARK, "company"),
    (&I::HEART, "donations"),
    (&I::SHIELD_CHECK, "multisig"),
    (&I::HARD_DRIVE, "hardware"),
    (&I::USER, "initials"),
];
const INITIALS: u8 = 7;
/// Stored by position: append only.
const COLORS: [(&str, &str); 6] = [
    ("#f59e0b", "amber"),
    ("#20b997", "mint"),
    ("#60a5fa", "blue"),
    ("#a78bfa", "violet"),
    ("#fb7185", "rose"),
    ("#94a3b8", "slate"),
];

/// The picture and its colour, as positions in the lists above.
pub type Choice = [u8; 2];

pub(crate) fn valid([picture, color]: Choice) -> bool {
    usize::from(picture) < PICTURES.len() && usize::from(color) < COLORS.len()
}

fn key(a: &App, wallet: &str) -> Option<String> {
    Some(crate::persist::model::wallet_key(
        a.shell.book.as_ref()?,
        wallet,
    ))
}

fn chosen(a: &App, wallet: &str) -> Option<Choice> {
    if a.locked || a.prefs.hide_sensitive() || a.prefs.wallet_icons.is_empty() {
        return None;
    }
    a.prefs.wallet_icons.get(&key(a, wallet)?).copied()
}

fn ink(color: u8) -> Color {
    ui::h(COLORS[usize::from(color)].0)
}

fn picture(tk: &Tk, label: &str, [picture, color]: Choice, side: f32) -> El {
    let ink = ink(color);
    let tile = row()
        .size(side, side)
        .radius(side * 0.29)
        .center()
        .fill(ink.alpha(0.16))
        .a11y_hidden();
    if picture != INITIALS {
        return tile.child(ic(PICTURES[usize::from(picture)].0, side * 0.62, ink));
    }
    let initials: String = label
        .split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect();
    let style = rune::TextStyle {
        size: side * 0.41,
        ..tk.tsm(650.)
    };
    tile.child(text(initials).font(style).color(ink))
}

/// The wallet's own picture, if the user chose one.
pub(super) fn badge(a: &App, tk: &Tk, c: &Conn, side: f32) -> Option<El> {
    Some(picture(tk, &c.label, chosen(a, &c.id)?, side))
}

pub(super) fn open(a: &mut App) {
    if !a.locked && !a.prefs.hide_sensitive() {
        let now = chosen(a, &a.wallets.detail.wallet);
        a.wallets.detail.icon = Some(now.unwrap_or_default());
    }
}

fn close(a: &mut App) {
    a.wallets.detail.icon = None;
}

fn save(a: &mut App, choice: Option<Choice>) {
    close(a);
    let Some(key) = key(a, &a.wallets.detail.wallet) else {
        return;
    };
    let icons = Arc::make_mut(&mut a.prefs.wallet_icons);
    match choice {
        Some(choice) => icons.insert(key, choice),
        None => icons.remove(&key),
    };
}

fn choices(tk: &Tk, title: &str, options: impl Iterator<Item = El>) -> El {
    col()
        .w_full()
        .gap(tk.r(0.5))
        .child(ui::label(tk, title))
        .child(
            row()
                .w_full()
                .gap(tk.r(0.375))
                .flex_wrap()
                .role("radiogroup")
                .label(title.to_owned())
                .children(options),
        )
}

pub(super) fn mount(a: &App, tk: &Tk, layer: &mut Vec<El>, c: &Conn) {
    let Some(now) = a.wallets.detail.icon.filter(|_| !a.prefs.hide_sensitive()) else {
        return;
    };
    let title = t("connections:icon.title");
    let option = |name: &str, on: bool, part: usize, value: u8| {
        let label = t(&format!("connections:icon.{name}"));
        row()
            .key(format!("wd-icon-{name}"))
            .size(tk.r(2.5), tk.r(2.5))
            .center()
            .radius(tk.r(0.625))
            .border(1., if on { tk.fg } else { tk.border })
            .hover(tk.accent)
            .role("radio")
            .checked(on)
            .label(label.clone())
            .help(label)
            .focusable(true)
            .focus_ring(2.0, 0.0, tk.ring)
            .on_press(move |a: &mut App| {
                if let Some(choice) = &mut a.wallets.detail.icon {
                    choice[part] = value;
                }
            })
    };
    let pictures = (0u8..).zip(PICTURES).map(|(i, (_, name))| {
        option(name, i == now[0], 0, i).child(picture(tk, &c.label, [i, now[1]], tk.r(2.)))
    });
    let colors = (0u8..)
        .zip(COLORS)
        .map(|(i, (_, name))| option(name, i == now[1], 1, i).child(dot(tk.r(1.25), ink(i))));
    let action = |key: &str, variant, label: String| {
        button(tk, key.to_owned(), variant, Size::Sm, None, &label, true)
    };
    let mut buttons = vec![];
    if chosen(a, &c.id).is_some() {
        buttons.push(
            action("wd-icon-reset", Variant::Ghost, t("connections:icon.reset"))
                .on_press(|a: &mut App| save(a, None)),
        );
    }
    buttons.extend([
        action(
            "wd-icon-cancel",
            Variant::Outline,
            t("common:actions.cancel"),
        )
        .on_press(close),
        action("wd-icon-save", Variant::Default, t("common:actions.save"))
            .on_press(|a: &mut App| save(a, a.wallets.detail.icon)),
    ]);
    let body = col()
        .w_full()
        .gap(tk.r(1.))
        .child(ui::dialog_header(tk, &title, &c.label))
        .child(choices(tk, &t("connections:icon.picture"), pictures))
        .child(choices(tk, &t("connections:icon.color"), colors))
        .child(ui::dialog_footer(tk, buttons).flex_wrap());
    ui::dialog(a, tk, layer, "wd-icon", tk.r(27.), &title, body, close)
}

/// The dialog of a wallet that already has a picture.
pub(super) fn scene(a: &mut App) {
    save(a, Some([2, 1]));
    open(a);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Privacy;

    #[test]
    fn a_picture_belongs_to_one_wallet_of_one_book_and_hides_with_amounts() {
        let mut a = crate::app::tests::quiet_app();
        a.shell.book = Some("root|w|private".into());
        a.wallets.detail.wallet = "savings".into();
        open(&mut a);
        assert_eq!(a.wallets.detail.icon, Some([0, 0]));
        save(&mut a, Some([6, 5]));
        assert_eq!(chosen(&a, "savings"), Some([6, 5]));
        assert_eq!(chosen(&a, "other"), None);
        // Neither the wallet nor the book can be read from what is stored.
        let stored = format!("{:?}", a.prefs.wallet_icons);
        assert!(!stored.contains("savings") && !stored.contains("private"));

        a.prefs.privacy = Privacy::HideAmounts;
        assert_eq!(chosen(&a, "savings"), None);
        open(&mut a);
        assert!(a.wallets.detail.icon.is_none());
        a.prefs.privacy = Privacy::Normal;

        a.shell.book = Some("root|w|business".into());
        assert_eq!(chosen(&a, "savings"), None);
        a.shell.book = Some("root|w|private".into());
        save(&mut a, None);
        assert!(a.prefs.wallet_icons.is_empty());
    }
}
