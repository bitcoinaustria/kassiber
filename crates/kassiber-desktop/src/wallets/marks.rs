//! Device-local wallet artwork. Only the palette indexes and a scoped hash
//! are saved. Initials are derived from the currently visible label.
use super::{conn::Conn, detail::ui};
use crate::{
    app::App,
    i18n::t,
    icons as I,
    theme::Tk,
    ui::{
        button::{Size, Variant, button},
        ic,
    },
};
use bitcoin::hashes::{Hash, sha256};
use rune::{El, Icon, col, row, text};

static SAFE: Icon = Icon {
    name: "kb-safe",
    view: 24.,
    body: r#"<g stroke="currentColor" fill="none" stroke-width="1.8" stroke-linecap="round"><rect x="3" y="3" width="18" height="17" rx="3"/><circle cx="11" cy="11.5" r="3.7"/><path d="M17 8v7M6 20v1m12-1v1M11 8v3l3 2m-3-2-3 2"/></g>"#,
};
static HEART: Icon = Icon {
    name: "kb-heart",
    view: 24.,
    body: r#"<path d="M12 20 4 12C-1 6 7 0 12 6 17 0 25 6 20 12Z" stroke="currentColor" fill="none" stroke-linejoin="round" stroke-width="2"/>"#,
};
static MINE: Icon = Icon {
    name: "kb-pick",
    view: 24.,
    body: r#"<path d="m3 20 12-12M6 4Q19 3 21 18L15 10ZM16 7l3-3" stroke="currentColor" fill="none" stroke-linecap="round" stroke-linejoin="round" stroke-width="2"/>"#,
};
const MARKS: [(&Icon, &str); 9] = [
    (&SAFE, "safe"),
    (&I::WALLET, "daily"),
    (&I::TRENDING_UP, "savings"),
    (&I::LANDMARK, "business"),
    (&HEART, "donations"),
    (&MINE, "mining"),
    (&I::SHIELD_CHECK, "multi"),
    (&I::USER, "initials"),
    (&I::HARD_DRIVE, "hardware"),
];
const COLORS: [(&str, &str); 6] = [
    ("#f59e0b", "amber"),
    ("#20b997", "mint"),
    ("#60a5fa", "blue"),
    ("#a78bfa", "violet"),
    ("#fb7185", "rose"),
    ("#94a3b8", "slate"),
];
pub(super) fn key(a: &App, id: &str, scope: &str) -> Option<String> {
    let book = a.shell.book.as_ref()?;
    Some(
        sha256::Hash::hash(serde_json::json!([book, id, scope]).to_string().as_bytes()).to_string(),
    )
}
#[derive(Clone, Copy, Default)]
struct Choice {
    icon: usize,
    color: usize,
}
pub(super) struct Editor {
    key: String,
    choice: Choice,
}
fn choice(a: &App, key: &str) -> Option<Choice> {
    let [i @ b'1'..=b'9', c @ b'0'..=b'5'] = a.prefs.wallet_options.get(key)?.as_bytes() else {
        return None;
    };
    Some(Choice {
        icon: (i - b'1') as usize,
        color: (c - b'0') as usize,
    })
}
pub(super) fn open(a: &mut App) {
    if let Some(key) = key(a, &a.wallets.detail.wallet, "icon") {
        a.wallets.mark = Some(Editor {
            choice: choice(a, &key).unwrap_or_default(),
            key,
        });
    }
}
fn close(a: &mut App) {
    a.wallets.mark = None
}
fn tile(tk: &Tk, c: &Conn, side: f32, v: Choice) -> El {
    let ink = ui::h(COLORS[v.color].0);
    let mut tile = row()
        .size(side, side)
        .radius(side * 0.29)
        .center()
        .fill(ink.alpha(0.16))
        .a11y_hidden();
    if v.icon == 7 {
        let initials = c
            .label
            .split_whitespace()
            .filter_map(|s| s.chars().next())
            .flat_map(char::to_uppercase)
            .take(2)
            .collect::<String>();
        tile = tile.child(
            text(initials)
                .font(rune::TextStyle {
                    size: side * 0.41,
                    ..tk.tsm(650.)
                })
                .color(ink),
        );
    } else {
        tile = tile.child(ic(MARKS[v.icon].0, side * 0.68, ink))
    }
    tile
}
pub(super) fn badge(a: &App, tk: &Tk, c: &Conn, side: f32) -> Option<El> {
    if a.prefs.hide_sensitive() || a.prefs.wallet_options.is_empty() {
        return None;
    }
    Some(tile(tk, c, side, choice(a, &key(a, &c.id, "icon")?)?))
}
fn save(a: &mut App, reset: bool) {
    let Some(e) = a.wallets.mark.take() else {
        return;
    };
    if a.locked
        || a.prefs.hide_sensitive()
        || key(a, &a.wallets.detail.wallet, "icon").as_ref() != Some(&e.key)
    {
        return;
    }
    if reset {
        a.prefs.wallet_options.remove(&e.key);
    } else {
        a.prefs
            .wallet_options
            .insert(e.key, format!("{}{}", e.choice.icon + 1, e.choice.color));
    }
}
pub(super) fn mount(a: &App, tk: &Tk, layer: &mut Vec<El>, c: &Conn) {
    let Some(e) = &a.wallets.mark else { return };
    if a.prefs.hide_sensitive() || key(a, &c.id, "icon").as_ref() != Some(&e.key) {
        return;
    }
    let v = e.choice;
    let title = t("chrome:marks.title");
    let mut icons = row().w_full().gap(tk.r(0.37)).flex_wrap();
    let mut colors = row().w_full().gap(tk.r(0.5)).flex_wrap();
    let item = |name: &str, on: bool| {
        row()
            .key(format!("mark-{name}"))
            .size(tk.r(2.5), tk.r(2.5))
            .center()
            .radius(tk.r(0.65))
            .role("radio")
            .checked(on)
            .focusable(true)
            .focus_highlight(tk.accent)
            .hover(tk.row_hover)
            .label(t(&format!("chrome:marks.{name}")))
            .help(t(&format!("chrome:marks.{name}")))
            .border(1., if on { tk.fg } else { tk.border })
    };
    for (i, (_, name)) in MARKS.iter().enumerate() {
        icons = icons.child(
            item(name, i == v.icon)
                .child(tile(tk, c, tk.r(2.1), Choice { icon: i, ..v }))
                .on_press(move |a: &mut App| {
                    if let Some(e) = &mut a.wallets.mark {
                        e.choice.icon = i
                    }
                }),
        )
    }
    for (i, (ink, name)) in COLORS.iter().enumerate() {
        colors = colors.child(
            item(name, i == v.color)
                .child(crate::ui::dot(tk.r(1.25), ui::h(ink)))
                .on_press(move |a: &mut App| {
                    if let Some(e) = &mut a.wallets.mark {
                        e.choice.color = i
                    }
                }),
        )
    }
    let footer = row()
        .w_full()
        .gap(tk.r(0.5))
        .flex_wrap()
        .child(
            button(
                tk,
                "mark-reset",
                Variant::Ghost,
                Size::Sm,
                None,
                &t("chrome:marks.reset"),
                true,
            )
            .on_press(|a: &mut App| save(a, true)),
        )
        .child(rune::el().grow(1.))
        .child(
            button(
                tk,
                "mark-save",
                Variant::Default,
                Size::Sm,
                None,
                &t("common:actions.save"),
                true,
            )
            .on_press(|a: &mut App| save(a, false)),
        );
    let body = col()
        .w_full()
        .gap(tk.r(1.))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.75))
                .child(tile(tk, c, tk.r(2.875), v))
                .child(ui::dialog_header(tk, &title, &c.label).grow(1.).min_w(0.)),
        )
        .child(icons)
        .child(colors)
        .child(footer);
    ui::dialog(a, tk, layer, "wd-marks", tk.r(30.), &title, body, close)
}

#[cfg(test)]
#[test]
fn artwork_is_scoped_private_and_resettable() {
    let mut a = crate::app::tests::quiet_app();
    a.locked = false;
    a.prefs.privacy = crate::app::Privacy::Normal;
    a.shell.book = Some("local".into());
    a.wallets.detail.wallet = "business".into();
    open(&mut a);
    a.wallets.mark.as_mut().unwrap().choice = Choice { icon: 8, color: 5 };
    save(&mut a, false);
    let id = key(&a, "business", "icon").unwrap();
    assert_eq!(choice(&a, &id).unwrap().icon, 8);
    assert!(!id.contains("business"));
    a.shell.book = Some("other".into());
    assert!(choice(&a, &key(&a, "business", "icon").unwrap()).is_none());
    a.shell.book = Some("local".into());
    open(&mut a);
    save(&mut a, true);
    assert!(choice(&a, &id).is_none());
}
