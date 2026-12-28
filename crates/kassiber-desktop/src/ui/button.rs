//! The app's one button: every area's button helpers draw through these, so heights, corners,
//! fills and the disabled state agree everywhere.
//!
//! The rules (the inventory and the reasons are in `docs/buttons.md`):
//!
//! - Variants: `Default` is the filled primary, at most one per surface (a page header, a dialog,
//!   a flow step); `Outline` is every other action, row actions included; `Ghost` is toolbar and
//!   tertiary actions and icon buttons; `Destructive` is a soft red for removing things; `Link`
//!   is a text action without a box (show more, a reference, clear filters).
//! - Sizes: `Sm` 2 rem everywhere (pages, toolbars, dialog footers), `Xs` 1.75 rem inside rows,
//!   cards and tables, `Lg` 2.5 rem only for the first-run choices.
//! - Corners come from `radius` alone, so every pressable has the same shape.
//! - State colour (amber, emerald, red) goes on an icon, never on a button's fill.

use rune::{Color, El, Icon, row, text};

use crate::app::App;
use crate::theme::Tk;
use crate::ui::{ic, motion};

/// Button variants.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Variant {
    Default,
    Outline,
    Ghost,
    Destructive,
    /// A text action: no box, muted ink that turns to the foreground under the pointer.
    Link,
}

/// Button sizes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    /// 2.5 rem, text-sm, 1 rem glyph: the first-run choices only.
    Lg,
    /// 2 rem, text-sm: the standard size.
    Sm,
    /// 1.75 rem, text-xs, 0.75 rem glyph.
    Xs,
}

/// The corner radius of a button `h` tall: half its height, so every button is a pill and every
/// square icon button a circle. Form fields keep their smaller rounded-rectangle corners, so a
/// field and an action never look alike.
pub fn radius(_tk: &Tk, h: f32) -> f32 {
    h / 2.0
}

/// A button with an optional leading icon and a label.
pub fn button(
    tk: &Tk,
    key: impl Into<String>,
    variant: Variant,
    size: Size,
    glyph: Option<&'static Icon>,
    label: &str,
    enabled: bool,
) -> El {
    button_with(tk, key, variant, size, glyph, None, label, enabled)
}

/// `button` whose leading glyph is a spinner while `busy` (and is marked busy for assistive
/// technology).
#[allow(clippy::too_many_arguments)]
pub fn button_busy(
    tk: &Tk,
    key: impl Into<String>,
    variant: Variant,
    size: Size,
    busy: bool,
    glyph: Option<&'static Icon>,
    label: &str,
    enabled: bool,
) -> El {
    build(
        tk, key, variant, size, glyph, None, None, label, enabled, busy,
    )
}

/// `button` with a glyph after the label as well (a menu chevron, a forward arrow).
#[allow(clippy::too_many_arguments)]
pub fn button_trailing(
    tk: &Tk,
    key: impl Into<String>,
    variant: Variant,
    size: Size,
    glyph: Option<&'static Icon>,
    label: &str,
    trailing: &'static Icon,
    enabled: bool,
) -> El {
    build(
        tk,
        key,
        variant,
        size,
        glyph,
        None,
        Some(trailing),
        label,
        enabled,
        false,
    )
}

/// `button` with an explicit icon size.
#[allow(clippy::too_many_arguments)]
pub fn button_with(
    tk: &Tk,
    key: impl Into<String>,
    variant: Variant,
    size: Size,
    glyph: Option<&'static Icon>,
    glyph_size: Option<f32>,
    label: &str,
    enabled: bool,
) -> El {
    build(
        tk, key, variant, size, glyph, glyph_size, None, label, enabled, false,
    )
}

#[allow(clippy::too_many_arguments)]
fn build(
    tk: &Tk,
    key: impl Into<String>,
    variant: Variant,
    size: Size,
    glyph: Option<&'static Icon>,
    glyph_size: Option<f32>,
    trailing: Option<&'static Icon>,
    label: &str,
    enabled: bool,
    busy: bool,
) -> El {
    let key = key.into();
    // Pills want a little more side room than square corners: the round ends eat into it.
    let (h, px, gap, font, icon) = match size {
        Size::Lg => (
            tk.r(2.5),
            if glyph.is_some() {
                tk.r(1.125)
            } else {
                tk.r(1.5)
            },
            tk.r(0.5),
            tk.tsm(500.0),
            tk.r(1.0),
        ),
        Size::Sm => (
            tk.r(2.0),
            if glyph.is_some() {
                tk.r(0.75)
            } else {
                tk.r(0.875)
            },
            tk.r(0.375),
            tk.tsm(500.0),
            tk.r(0.875),
        ),
        Size::Xs => (
            tk.r(1.75),
            if glyph.is_some() {
                tk.r(0.5)
            } else {
                tk.r(0.625)
            },
            tk.r(0.25),
            tk.txs(500.0),
            tk.r(0.75),
        ),
    };
    let (fg, icon_fg) = inks(tk, variant);
    // A link has no box to pad: its text lines up with the text around it.
    let px = if variant == Variant::Link { 0.0 } else { px };
    let mut b = surface(
        tk,
        row().key(key.as_str()).h(h).px(px).gap(gap).center(),
        variant,
    )
    .radius(radius(tk, h))
    .role("button")
    .label(label.to_owned())
    .focusable(enabled)
    .disabled(!enabled);
    if enabled && variant != Variant::Link {
        b = motion::give(b);
    }
    if !enabled {
        b = b.opacity(0.5);
    }
    let link = variant == Variant::Link;
    let hov = |el: El| if link { link_hover(el, tk) } else { el };
    if busy {
        b = b.busy(true).child(hov(motion::loader(
            &key,
            glyph_size.unwrap_or(icon),
            icon_fg,
        )));
    } else if let Some(g) = glyph {
        b = b.child(hov(motion::glyph(
            &key,
            g,
            glyph_size.unwrap_or(icon),
            icon_fg,
        )));
    }
    b = b.child(hov(text(label.to_owned()).font(font).color(fg)));
    if let Some(g) = trailing {
        b = b.child(hov(ic(g, glyph_size.unwrap_or(icon), icon_fg)));
    }
    b
}

/// What a link's text and icons turn to under the pointer (`surface` makes it a hover group).
fn link_hover(el: El, tk: &Tk) -> El {
    el.group_color(tk.fg)
}

/// A square icon button named `label` (shown as its tooltip). `side` 2.25, 2 or 1.75 rem.
pub fn icon_button(
    tk: &Tk,
    key: impl Into<String>,
    variant: Variant,
    side: f32,
    glyph: &'static Icon,
    glyph_size: f32,
    label: String,
) -> El {
    let key = key.into();
    let (_, ink) = inks(tk, variant);
    motion::give(surface(
        tk,
        row().key(key.as_str()).size(side, side).center(),
        variant,
    ))
    .radius(radius(tk, side))
    .role("button")
    .label(label.clone())
    .help(label)
    .focusable(true)
    .child(motion::glyph(&key, glyph, glyph_size, ink))
}

/// A menu trigger in a toolbar (a period, a year, a view): a secondary `Sm` button whose chevron
/// sits right after the label. Wrap it in `popup::trigger`, which marks it expanded and opens the
/// menu. Inside a form, use the form's select field instead, so it lines up with the inputs.
pub fn trigger(
    tk: &Tk,
    key: impl Into<String>,
    glyph: Option<&'static Icon>,
    label: &str,
    enabled: bool,
) -> El {
    button_trailing(
        tk,
        key,
        Variant::Outline,
        Size::Sm,
        glyph,
        label,
        &crate::icons::CHEVRON_DOWN,
        enabled,
    )
}

/// How long a copy button shows its check, in seconds.
pub const COPIED_SECS: f64 = 1.5;

/// Whether the copy button `key` still shows its check: `mark` is the area's last copy (the
/// button's key and until when).
pub fn copied(mark: &Option<(String, f64)>, key: &str, clock: f64) -> bool {
    mark.as_ref()
        .is_some_and(|(k, until)| k == key && *until > clock)
}

/// The copy button: a square `variant` icon button `side` tall, `Copy` (named `label`) that
/// turns to an emerald `Check` (named "Copied") while `copied`. Pressing it copies `value` under
/// the clipboard policy and hands `mark` the time the check should go, which the caller stores
/// and reads back as `copied`.
#[allow(clippy::too_many_arguments)]
pub fn copy_button(
    tk: &Tk,
    key: impl Into<String>,
    variant: Variant,
    side: f32,
    label: String,
    copied: bool,
    value: String,
    mark: impl Fn(&mut App, f64) + 'static,
) -> El {
    let key = key.into();
    let glyph_size = if side >= tk.r(2.0) {
        tk.r(0.875)
    } else {
        tk.r(0.75)
    };
    let name = if copied {
        crate::i18n::t("chrome:copyButton.copied")
    } else {
        label
    };
    let (glyph, ink): (&'static Icon, Color) = if copied {
        (&crate::icons::CHECK, emerald(tk))
    } else {
        (&crate::icons::COPY, inks(tk, variant).1)
    };
    motion::give(surface(
        tk,
        row().key(key.as_str()).size(side, side).center(),
        variant,
    ))
    .radius(radius(tk, side))
    .role("button")
    .label(name.clone())
    .help(name)
    .focusable(true)
    .on_press(move |a: &mut App, tx: &mut rune::Tx| {
        crate::osleaks::clipboard::copy(a, tx, value.clone());
        let until = a.clock + COPIED_SECS;
        mark(a, until);
        tx.wake_after(std::time::Duration::from_secs_f64(COPIED_SECS + 0.05));
    })
    .child(motion::glyph(&key, glyph, glyph_size, ink))
}

/// The copied check's ink (`text-emerald-600 dark:text-emerald-400`).
fn emerald(tk: &Tk) -> Color {
    rune::color::hex(if tk.dark { "#34d399" } else { "#059669" }).unwrap_or(tk.fg)
}

/// Label and icon inks of a variant.
fn inks(tk: &Tk, variant: Variant) -> (Color, Color) {
    match variant {
        Variant::Default => (tk.primary_fg, tk.primary_fg),
        Variant::Outline => (tk.fg, tk.fg),
        Variant::Ghost => (tk.fg, tk.muted_fg),
        Variant::Destructive => (tk.destructive, tk.destructive),
        Variant::Link => (tk.muted_fg, tk.muted_fg),
    }
}

/// The secondary (`Outline`) fill: the ink at 8 % (dark) or 5.5 % (light). Shared with the
/// selection controls so a chip or a segment track is the same grey as a secondary button.
pub fn soft_fill(tk: &Tk) -> Color {
    tk.fg.alpha(if tk.dark { 0.08 } else { 0.055 })
}

/// `surface` with the corners of a control `h` tall (`radius`), for a caller-built button.
pub fn sized_surface(tk: &Tk, el: El, variant: Variant, h: f32) -> El {
    surface(tk, el.radius(radius(tk, h)), variant)
}

/// Fill, border and hover of a variant (the corner radius is the caller's: `radius`).
pub fn surface(tk: &Tk, el: El, variant: Variant) -> El {
    match variant {
        Variant::Default => el.fill(tk.primary).hover(tk.primary_fg.alpha(0.1)),
        // Soft: a faint fill of the ink and no border, so a secondary action reads as a button
        // without adding another line to cards and tables that are full of them.
        Variant::Outline => {
            el.fill(soft_fill(tk))
                .hover(tk.fg.alpha(if tk.dark { 0.06 } else { 0.05 }))
        }
        Variant::Ghost => el.hover(if tk.dark {
            tk.accent.alpha(0.5)
        } else {
            tk.accent
        }),
        // Soft red: the red is in the ink and a faint tint of it, no border.
        Variant::Destructive => el
            .fill(tk.destructive.alpha(if tk.dark { 0.16 } else { 0.1 }))
            .hover(tk.destructive.alpha(if tk.dark { 0.12 } else { 0.08 })),
        Variant::Link => el.hover_group(),
    }
}
