//! Small building blocks shared by the detail panel's sections (Fact, DetailField, InfoHint,
//! dirty dots, select menus, badges and buttons from TransactionDetailSheetParts.tsx).

use rune::{Color, El, Icon, TextStyle, col, el, row, text};
use rune_kit::Placement;

use crate::app::App;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::{Tk, Tone};
use crate::ui::ic;

/// An Info icon whose tooltip explains `label` (`InfoHint`): a 1 rem button (not a tab stop),
/// `Info` at 0.75 rem, 60 % opacity, named "What does "<label>" mean?".
pub fn hint(tk: &Tk, label: &str, body: String) -> El {
    hint_named(
        tk,
        tr("transactions:infoHint.fieldMeaning", &[("label", label)]),
        body,
        tk.muted_fg,
    )
}

/// `InfoHint` with an explicit accessible name and ink colour (`text-current`).
pub fn hint_named(tk: &Tk, name: String, body: String, color: Color) -> El {
    row()
        .size(tk.r(1.0), tk.r(1.0))
        .center()
        .radius(tk.r(0.375))
        .role("button")
        .label(name)
        .help(body)
        .child(ic(&I::INFO, tk.r(0.75), color.alpha(color.a * 0.6)))
}

pub use crate::ui::button::{Size, Variant, button, icon_button};

/// The 6 px amber "Unsaved change" dot.
pub fn dirty_dot(tk: &Tk) -> El {
    el().size(6.0, 6.0)
        .radius(3.0)
        .fill(tk.warn.solid)
        .role("img")
        .label(t("transactions:dirty.unsavedChange"))
        .help(t("transactions:dirty.unsavedChange"))
}

/// Quiet captions for read-only transaction facts.
pub fn label_row(tk: &Tk, label: &str, hint_text: Option<String>, dirty: bool) -> El {
    let mut r = row().h(tk.r(1.0)).gap(tk.r(0.25)).center_y().child(
        text(label.to_owned())
            .font(tk.txs(500.0))
            .color(tk.muted_fg),
    );
    if let Some(h) = hint_text {
        r = r.child(hint(tk, label, h));
    }
    if dirty {
        r = r.child(dirty_dot(tk));
    }
    r
}

/// A `<dt>/<dd>` pair of the compact grids (`Fact`): the label row (hint, dirty dot, copy
/// button) and `mt-0.5` the value.
pub fn fact(tk: &Tk, label: &str, hint_text: Option<String>, dirty: bool, value: El) -> El {
    fact_with(tk, label, hint_text, dirty, None, value)
}

/// `Fact` with a copy button in its label row (`copyValue`).
pub fn fact_with(
    tk: &Tk,
    label: &str,
    hint_text: Option<String>,
    dirty: bool,
    copy: Option<El>,
    value: El,
) -> El {
    let mut lr = label_row(tk, label, hint_text, dirty);
    if let Some(c) = copy {
        lr = lr.child(c);
    }
    col().min_w(0.0).gap(tk.r(0.125)).child(lr).child(value)
}

/// A plain value line (`text-sm font-medium`).
pub fn value(tk: &Tk, s: impl Into<String>) -> El {
    let s = s.into();
    text(s.clone())
        .font(tk.tsm(500.0))
        .color(tk.fg)
        .truncate()
        .help_when_truncated(s)
}

use rune::Shadow;
use rune_kit::{FieldMetrics, Kit, TextAreaMetrics};
const FOCUS: f32 = 1.5;

fn radius(tk: &Tk) -> f32 {
    tk.r(0.5625)
}
fn surface(tk: &Tk) -> Color {
    tk.fg.alpha(if tk.dark { 0.064 } else { 0.036 })
}
fn hover(tk: &Tk) -> Color {
    tk.fg.alpha(if tk.dark { 0.036 } else { 0.025 })
}
fn stroke(tk: &Tk) -> Color {
    tk.fg.alpha(if tk.dark { 0.135 } else { 0.16 })
}
fn focus(tk: &Tk) -> Color {
    tk.fg.alpha(if tk.dark { 0.64 } else { 0.58 })
}

/// Native inputs use the kit's built-in focus, validation and disabled states.
pub fn form_kit(tk: &Tk) -> Kit {
    let mut k = tk.kit();
    k.c.bg_base = surface(tk);
    k.c.hover = hover(tk);
    k.c.text_faint = tk.muted_fg;
    k.c.icon_muted = tk.muted_fg;
    k.c.border_focus = focus(tk);
    k.c.danger.fg = tk.destructive;
    k.invalid_text = false;
    k.ty.ui = tk.tsm(400.);
    k.ty.ui_compact = k.ty.ui;
    k.metrics.field = Some(FieldMetrics {
        height: tk.r(2.25),
        large_height: tk.r(2.5),
        padding_x: tk.r(0.75),
        radius: radius(tk),
        focus_width: FOCUS,
        focus_offset: -FOCUS,
    });
    k.metrics.text_area = Some(area(tk, k.ty.ui));
    // An empty layer list falls back to the kit's button shadows.
    k.elevation = k.elevation.with_input(vec![Shadow {
        color: Color::TRANSPARENT,
        ..Default::default()
    }]);
    k
}

pub fn area(tk: &Tk, style: TextStyle) -> TextAreaMetrics {
    TextAreaMetrics {
        style: style.lh(tk.r(1.25)),
        padding: tk.r(0.75),
    }
}

/// Add the same resting edge to kit inputs and custom frames.
pub fn field(tk: &Tk, e: El) -> El {
    e.radius(radius(tk)).border(1., stroke(tk))
}

pub fn focused_frame(tk: &Tk, e: El) -> El {
    e.focus_within_ring(FOCUS, -FOCUS, focus(tk))
}

pub fn frame(tk: &Tk, e: El) -> El {
    focused_frame(tk, field(tk, e).fill(surface(tk)).hover(hover(tk)))
}

/// Keep the leading edge of each option aligned with its field. Reserve the
/// same trailing space on every row so changing the selection never resizes it.
fn option(tk: &Tk, label: &str, checked: bool) -> El {
    use crate::ui::oneline::{Cut, revealed};
    row()
        .w_full()
        .min_h(tk.r(2.))
        .center_y()
        .pl(tk.r(0.625))
        .pr(tk.r(2.125))
        .role("option")
        .checked(checked)
        .label(label.to_owned())
        .child(
            revealed(label.to_owned(), Cut::of(label))
                .font(tk.tsm(if checked { 500. } else { 400. }))
                .color(tk.fg),
        )
        .children(checked.then(|| {
            row()
                .absolute(0., 0.)
                .w_full()
                .h_full()
                .center_y()
                .justify_end()
                .pr(tk.r(0.625))
                .a11y_hidden()
                .child(ic(&I::CHECK, tk.r(0.9375), tk.fg))
        }))
}

/// A `Label` (`flex items-center gap-2 text-sm leading-none font-medium`; call sites use
/// `gap-1.5`), then the hint and dirty dot.
pub fn field_label(tk: &Tk, label: &str, hint_text: Option<String>, dirty: bool) -> El {
    let mut r = row().gap(tk.r(0.375)).center_y().child(
        text(label.to_owned())
            .font(tk.tsm(500.0).lh(tk.r(0.875)))
            .color(tk.fg),
    );
    if let Some(h) = hint_text {
        r = r.child(hint(tk, label, h));
    }
    if dirty {
        r = r.child(dirty_dot(tk));
    }
    r
}

/// An inset surface (`rounded-md border bg-muted/20 p-3`).
pub fn inset(tk: &Tk) -> El {
    col()
        .w_full()
        .min_w(0.0)
        .padding(tk.r(0.75))
        .gap(tk.r(0.5))
        .radius(tk.r(0.375))
        .border(1.0, tk.border)
        .fill(tk.muted.alpha(0.2))
}

/// A tinted callout box (amber/emerald) with an icon and title.
pub fn callout(
    tk: &Tk,
    tone: &Tone,
    glyph: &'static Icon,
    title: &str,
    body: Option<String>,
) -> El {
    let mut c = col()
        .min_w(0.0)
        .gap(tk.r(0.125))
        .grow(1.0)
        .child(text(title.to_owned()).font(tk.txs(600.0)).color(tone.text));
    if let Some(b) = body {
        c = c.child(
            text(b)
                .font(tk.txs(400.0))
                .color(tk.fg.alpha(0.85))
                .wrap_anywhere(),
        );
    }
    row()
        .w_full()
        .padding(tk.r(0.625))
        .gap(tk.r(0.5))
        .items_start()
        .radius(tk.r(0.375))
        .border(1.0, tone.border)
        .fill(tone.bg)
        .child(ic(glyph, tk.r(1.0), tone.text))
        .child(c)
}

/// An outline badge (`rounded-md border px-1.5 text-2xs`).
pub fn badge(tk: &Tk, label: &str, fg: Color, _bg: Color, _border: Color) -> El {
    crate::ui::tag(tk, fg, None, label)
}

pub fn muted_badge(tk: &Tk, label: &str) -> El {
    badge(tk, label, tk.muted_fg, tk.muted, tk.border)
}

/// Form select with a trailing chevron.
pub fn select_trigger(tk: &Tk, key: &str, label: &str, value: &str, enabled: bool) -> El {
    frame(tk, row())
        .px(tk.r(0.75))
        .gap(tk.r(0.5))
        .center_y()
        .key(key.to_owned())
        .h(tk.r(2.25))
        .justify_between()
        .role("combobox")
        .label(label.to_owned())
        .a11y_value(value.to_owned())
        .focusable(enabled)
        .disabled(!enabled)
        .opacity(if enabled { 1.0 } else { 0.5 })
        .child(
            text(value.to_owned())
                .font(tk.tsm(400.0))
                .color(tk.fg)
                .truncate()
                .help_when_truncated(value.to_owned())
                .shrink(),
        )
        .child(ic(&I::CHEVRON_DOWN, tk.r(1.0), tk.muted_fg.alpha(0.5)))
}

/// Mounts a select's option list under its trigger. `choose` gets the picked value.
pub fn select_menu(
    tk: &Tk,
    layer: &mut Vec<El>,
    anchor: &str,
    options: Vec<(String, String)>,
    current: &str,
    choose: impl Fn(&mut App, &str) + Clone + 'static,
) {
    let more = None::<(String, fn(&mut App, &mut rune::Tx))>;
    select_menu_groups(tk, layer, anchor, vec![options], current, more, choose);
}

/// A select's list in groups with a rule between them. `more` is a last row that changes the
/// list instead of picking a value, so it keeps the list open.
pub fn select_menu_groups(
    tk: &Tk,
    layer: &mut Vec<El>,
    anchor: &str,
    groups: Vec<Vec<(String, String)>>,
    current: &str,
    more: Option<(String, impl Fn(&mut App, &mut rune::Tx) + 'static)>,
    choose: impl Fn(&mut App, &str) + Clone + 'static,
) {
    let mut p = crate::ui::popup::Popup::listbox(anchor, close_select);
    let rule = || {
        rune::el()
            .h(1.0)
            .w_full()
            .my(tk.r(0.25))
            .fill(tk.border)
            .a11y_hidden()
    };
    // Grouped lists are short by themselves: show them whole where the window allows it.
    let max_h = if groups.len() > 1 { 30.0 } else { 22.0 };
    let starts: Vec<usize> = groups
        .iter()
        .scan(0, |at, group| {
            let start = *at;
            *at += group.len();
            Some(start)
        })
        .skip(1)
        .collect();
    for (index, (v, label)) in groups.into_iter().flatten().enumerate() {
        if starts.contains(&index) {
            p.add(rule());
        }
        let checked = v == current;
        let pick = choose.clone();
        // The key reaches accessibility tools. Keep transaction IDs in the callback only.
        let key = if anchor == "txd-reuse-source" {
            format!("{anchor}-opt-{index}")
        } else {
            format!("{anchor}-opt-{v}")
        };
        p.item(
            option(tk, &label, checked).on_press(move |a: &mut App, tx: &mut rune::Tx| {
                use super::Select;
                let field = a.detail.open.as_ref().and_then(|o| o.select);
                close_select(a);
                pick(a, &v);
                // After a changed choice, the next Return confirms the draft.
                // Independent dialogs and unchanged values return to their trigger.
                if !checked
                    && matches!(
                        field,
                        Some(
                            Select::Label
                                | Select::Reason
                                | Select::Review
                                | Select::Category
                                | Select::Kind
                                | Select::Pricing
                        )
                    )
                    && a.detail
                        .open
                        .as_ref()
                        .is_some_and(|o| !o.saving && o.dirty().count > 0)
                {
                    let target = if field == Some(Select::Pricing) && v == "manual_override" {
                        "txd-manual-price"
                    } else {
                        "txd-save"
                    };
                    tx.focus(target, tx.by_keys());
                }
            }),
            key,
            label,
            true,
            checked,
        );
    }
    if let Some((label, press)) = more {
        p.add(rule());
        p.item(
            option(tk, &label, false).on_press(press),
            format!("{anchor}-more"),
            label,
            true,
            false,
        );
    }
    let list = col()
        .min_w(tk.r(12.0))
        .padding(crate::shell::menu_pad(tk))
        .label(anchor.to_owned());
    let p = p.max_h(tk.r(max_h));
    p.mount(
        tk,
        layer,
        list,
        |l| crate::shell::glass(tk, col().min_h(0.0).child(l)),
        Placement::BottomStart,
        4.0,
    );
}

pub fn close_select(a: &mut App) {
    if let Some(o) = a.detail.open.as_mut() {
        o.set_select(None);
    }
}

pub fn toggle_select(a: &mut App, s: super::Select) {
    if let Some(o) = a.detail.open.as_mut() {
        o.set_select((o.select != Some(s)).then_some(s));
    }
}

pub(super) fn multiline_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘↵"
    } else {
        "Ctrl+Enter"
    }
}

/// A keyboard hint chip.
pub fn kbd(tk: &Tk, k: &str) -> El {
    // `rounded-md border bg-muted px-1` in the surrounding `text-xs` (kbd is monospace).
    row()
        .px(tk.r(0.25))
        .radius(tk.r(0.375))
        .border(1.0, tk.border)
        .fill(tk.muted)
        .child(
            text(k.to_owned())
                .font(tk.txs(400.0).mono())
                .color(tk.muted_fg),
        )
}

/// Text that the privacy modes blur.
pub fn sens(tk: &Tk, s: impl Into<String>, style: TextStyle, color: Color, hidden: bool) -> El {
    let _ = tk;
    crate::ui::sensitive(s, style, color, hidden)
}

/// A spinning loader glyph.
pub fn spinner(tk: &Tk, size: f32) -> El {
    crate::ui::loading(size, tk.muted_fg)
}

/// `LedgerRow`: `grid min-h-10 grid-cols-[minmax(140px,0.9fr)_minmax(0,1.1fr)] items-center gap-3
/// border-b px-3 py-2` (none on the last row), muted rows `bg-muted/50`; the label `text-xs
/// text-muted-foreground` with its hint, the value `text-sm font-medium text-right tabular-nums`.
pub fn ledger_row(
    tk: &Tk,
    label: &str,
    hint_text: Option<String>,
    value: El,
    muted: bool,
    last: bool,
) -> El {
    let mut l = row()
        .gap(tk.r(0.375))
        .center_y()
        .grow(0.9)
        .min_w(140.0)
        .child(
            text(label.to_owned())
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .truncate()
                .help_when_truncated(label.to_owned()),
        );
    if let Some(h) = hint_text {
        l = l.child(hint(tk, label, h));
    }
    row()
        .w_full()
        .min_h(tk.r(2.5))
        .px(tk.r(0.75))
        .py(tk.r(0.5))
        .gap(tk.r(0.75))
        .center_y()
        .fill(if muted {
            tk.muted.alpha(0.5)
        } else {
            Color::TRANSPARENT
        })
        .border_sides([0.0, 0.0, if last { 0.0 } else { 1.0 }, 0.0], tk.border)
        .child(l)
        .child(row().grow(1.1).min_w(0.0).justify_end().child(value))
}

/// A ledger value (`text-sm font-medium tabular-nums`).
pub fn ledger_value(tk: &Tk, s: impl Into<String>, hidden: bool) -> El {
    let s = s.into();
    let e = sens(
        tk,
        s.clone(),
        tk.tsm(500.0).features("'tnum' 1"),
        tk.fg,
        hidden,
    )
    .truncate();
    if hidden { e } else { e.help_when_truncated(s) }
}

/// A ledger table's header strip (`border-b bg-muted px-3 py-1.5`; `gap-1.5 text-2xs
/// font-semibold uppercase tracking-wide text-muted-foreground`, a 0.75 rem icon).
pub fn ledger_header(
    tk: &Tk,
    glyph: &'static Icon,
    title: &str,
    extra: Option<El>,
    action: Option<El>,
) -> El {
    let mut left = row()
        .gap(tk.r(0.375))
        .center_y()
        .child(ic(glyph, tk.r(0.75), tk.muted_fg))
        .child(text(title.to_owned()).font(tk.tsm(500.0)).color(tk.fg));
    if let Some(e) = extra {
        left = left.child(e);
    }
    let mut r = row()
        .w_full()
        .px(tk.r(0.75))
        .py(tk.r(0.375))
        .gap(tk.r(0.5))
        .center_y()
        .justify_between()
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        .child(left);
    if let Some(a) = action {
        r = r.child(a);
    }
    r
}

/// `overflow-hidden rounded-md border`.
pub fn ledger_table(tk: &Tk) -> El {
    col()
        .w_full()
        .radius(tk.r(0.375))
        .border(1.0, tk.border)
        .clip_rounded(tk.r(0.375))
}

/// An outline badge in `text-2xs` (`Badge variant="outline" rounded-md text-2xs`). In a ledger
/// header it inherits the header's `uppercase`; callers pass the label uppercased there.
pub fn outline_badge_2xs(tk: &Tk, label: &str) -> El {
    crate::ui::tag(tk, tk.muted_fg, None, label)
}
