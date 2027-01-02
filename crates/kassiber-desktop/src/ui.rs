//! Shared building blocks: the card surface, icon buttons, pills, chips and the privacy blur.

use rune::{Color, El, Icon, LineCap, Shadow, Shape, TextStyle, canvas, col, el, icon, row, text};

use crate::gpu::Privacy;
use crate::theme::{Tk, Tone};

pub mod address;
pub mod button;
pub mod date_picker;
pub mod feedback;
pub mod kit_menu;
mod loading;
pub mod more;
pub mod motion;
pub mod navigator;
pub mod oneline;
pub mod original;
pub mod pairing;
pub mod pixels;
pub mod popup;
pub mod reveal;
pub mod table;

pub use button::{copied, copy_button};
pub use feedback::{destructive_tint, error_box, error_line, field_error, icon_note, tinted_box};
pub use loading::loading;
pub use oneline::Cut;

/// Local search fields share the sidebar search row’s size and focus treatment.
/// Each screen owns its filtering, clear action and keyboard navigation.
pub(crate) fn search_input(tk: &Tk, input: rune_kit::TextInput) -> El {
    let mut kit = tk.kit();
    kit.c.icon_muted = tk.sidebar_muted_fg;
    kit.c.text_faint = tk.sidebar_muted_fg;
    input
        .plain()
        .height(tk.r(2.))
        .leading_icon(&crate::icons::SEARCH)
        .leading_icon_size(tk.r(1.))
        .text_style(tk.tsm(500.))
        .build(&kit)
        .w_full()
        .radius(tk.r(0.375))
        .hover(tk.row_hover)
        .focus_within_ring(1.5, -1.5, tk.sidebar_fg)
}

/// The one card (docs/design.md): the card tone, a continuous corner, a soft lift, and in the
/// light theme a hairline edge. Panels, stat tiles and Overview widgets all start here. A card
/// whose children reach its edges adds `.clip_rounded(tk.card_radius())`.
pub fn surface(tk: &Tk) -> El {
    carded(tk, col())
}

/// `surface` on an element of another shape (a row).
pub fn carded(tk: &Tk, e: El) -> El {
    let (a, b) = if tk.dark { (0.30, 0.22) } else { (0.04, 0.035) };
    // White on near-white needs an edge, and a clipped card loses its shadow to its own clip.
    let edge = if tk.dark {
        Color::TRANSPARENT
    } else {
        tk.border.alpha(tk.border.a * 0.7)
    };
    e.border(1.0, edge)
        .radius(tk.card_radius())
        .continuous_corners()
        .fill(tk.card)
        .box_shadow(Shadow {
            y: 1.0,
            blur: 2.0,
            color: Color::BLACK.alpha(a),
            ..Shadow::default()
        })
        .box_shadow(Shadow {
            y: 8.0,
            blur: 24.0,
            spread: -4.0,
            color: Color::BLACK.alpha(b),
            ..Shadow::default()
        })
}

/// A glyph tinted `color`, `size` points square.
pub fn ic(i: &'static Icon, size: f32, color: Color) -> El {
    icon(i, size).color(color)
}

/// Never give a renderer the original glyphs when hidden. Blur is decorative only:
/// a fixed radius leaves large figures legible and the CPU painter can skip it entirely.
pub fn sensitive(s: impl Into<String>, style: TextStyle, color: Color, hidden: bool) -> El {
    let s = s.into();
    if hidden {
        text(crate::theme::MASK)
            .privacy(!crate::gpu::cpu_safe())
            .font(style)
            .color(color.alpha(color.a * 0.85))
            .label(masked_name(&s))
    } else {
        text(s).font(style).color(color)
    }
}

/// Currency switches need an explicit accessible name, including when nested in a row.
pub fn amount_button(
    amount: String,
    style: TextStyle,
    ink: Color,
    hidden: bool,
    hint: String,
) -> El {
    let label = if hidden {
        hidden_amount()
    } else {
        amount.clone()
    };
    sensitive(amount, style, ink, hidden)
        .role("button")
        .label(label)
        .description(hint.clone())
        .help(hint)
        .focusable(true)
}

/// Use Rune's password semantics for accessibility (editable, no value or text runs).
/// Keep ordinary caret positions under the opaque mask: a concealed multiline password
/// would replace a pre-existing note on the first keystroke. Rune propagates secure mode
/// into the model but never clears it, so sync both the view and the mutable edit lens.
fn editor_mode(edit: &mut rune::TextEdit, hidden: bool) -> &mut rune::TextEdit {
    if edit.is_secure() != hidden {
        edit.set_secure(hidden);
    }
    edit.set_revealed(hidden);
    edit
}

pub fn editor_view(edit: &rune::TextEdit, hidden: bool) -> std::borrow::Cow<'_, rune::TextEdit> {
    let mut view = std::borrow::Cow::Borrowed(edit);
    if edit.is_secure() != hidden || edit.is_revealed() != hidden {
        editor_mode(view.to_mut(), hidden);
    }
    view
}

pub fn editor_lens<S>(
    hidden: bool,
    access: impl Fn(&mut S) -> &mut rune::TextEdit,
) -> impl Fn(&mut S) -> &mut rune::TextEdit {
    move |state| editor_mode(access(state), hidden)
}

/// Layer opacity hides only the paint, including the caret. Normal opacity at zero
/// disables pointer input. The field itself stays accessible through its secure view.
pub fn private_editor(tk: &Tk, editor: El, edit: &rune::TextEdit, hidden: bool) -> El {
    let inner = if hidden {
        editor.layer_opacity(0.0)
    } else {
        editor
    };
    let mut frame = col()
        .w_full()
        .radius(tk.r(0.375))
        .border(1.0, if edit.focused { tk.ring } else { tk.input })
        // The field paints its own fill: keep it inside the border, or only the corners show.
        .clip_rounded(tk.r(0.375))
        .child(inner);
    if hidden && !edit.text.is_empty() {
        frame = frame.child(
            text("••••••")
                .absolute(tk.r(0.5), tk.r(0.5))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .inert()
                .a11y_hidden(),
        );
    }
    frame
}

#[test]
fn private_editor_accepts_input_behind_a_visible_frame() {
    use rune::{
        AppSpec, Cx, Env, TextEdit,
        rune_a11y::{Action, ActionData},
    };
    use rune_kit::TextArea;

    type State = (TextEdit, bool);
    fn view((edit, hidden): &State, _: &mut Cx<State>) -> El {
        let tk = Tk::new(true, 1.0);
        let area = TextArea::new(&editor_view(edit, *hidden))
            .width(None)
            .label("Note")
            .on_edit(editor_lens(*hidden, |s: &mut State| &mut s.0))
            .build(&tk.kit())
            .key("editor");
        private_editor(&tk, area, edit, *hidden).key("frame")
    }

    let size = (300.0, 120.0);
    let mut rt = rune::App::new(AppSpec::new(
        "editor",
        size,
        || (TextEdit::default(), true),
        view,
    ))
    .headless_runtime(size, Env::new(true, 1.0));
    rt.frame(1.0 / 60.0);
    rt.pointer_down(24.0, 18.0);
    rt.pointer_up(24.0, 18.0);
    rt.paste("private");
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.0.text, "private");
    let tree = rt.accessibility_json().to_string();
    assert!(tree.contains("Note"));
    assert!(!tree.contains("private"));
    let els = rt.elements();
    let by_key = |key| els.iter().find(|e| e.key.as_deref() == Some(key)).unwrap();
    assert_eq!(by_key("editor").layer_opacity, 0.0);
    assert_eq!(by_key("frame").layer_opacity, 1.0);
    assert_eq!(by_key("frame").border_color, Some(Tk::new(true, 1.0).ring));
    assert!(els.iter().any(|e| e.text.as_deref() == Some("••••••")));
    let tree = rt.accessibility_tree();
    let (_, field) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Note") && n.supports_action(Action::SetValue))
        .unwrap();
    assert!(field.supports_action(Action::Focus));
    assert!(field.supports_action(Action::ReplaceSelectedText));
    assert!(field.value().is_none());
    assert!(rt.accessibility_action(
        "input",
        Action::SetValue,
        Some(ActionData::Value("replacement\ntext".into()))
    ));
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.0.text, "replacement\ntext");
    assert!(!rt.accessibility_json().to_string().contains("replacement"));
    rt.state.1 = false;
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(rt.accessibility_json().to_string().contains("replacement"));
    rt.paste("!");
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.0.text, "replacement\ntext!");
    assert!(!rt.state.0.is_secure());
    rt.state.1 = true;
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(!rt.accessibility_json().to_string().contains("replacement"));
    rt.paste("?");
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.0.text, "replacement\ntext!?");
}

/// AT-SPI and UI Automation can focus a protected field even when the native
/// adapter offers no direct value setter. Exercise that path without a click.
#[test]
fn assistive_focus_allows_typing_in_masked_sources_and_notes() {
    use rune::{
        AppSpec, Cx, Env, Key, KeyEvent, TextEdit,
        rune_a11y::{Action, Role},
    };
    use rune_kit::{TextArea, TextInput};

    #[derive(Default)]
    struct State {
        edit: TextEdit,
        multiline: bool,
        hidden: bool,
    }
    fn view(s: &State, _: &mut Cx<State>) -> El {
        let tk = Tk::new(true, 1.0);
        let edit = editor_view(&s.edit, s.hidden);
        let lens = editor_lens(s.hidden, |s: &mut State| &mut s.edit);
        let field = if s.multiline {
            TextArea::new(&edit)
                .label("Note")
                .on_edit(lens)
                .build(&tk.kit())
        } else {
            TextInput::new(&edit)
                .label("Source")
                .on_edit(lens)
                .build(&tk.kit())
        };
        private_editor(&tk, field, &s.edit, s.hidden)
    }

    let size = (400.0, 150.0);
    for multiline in [false, true] {
        let mut rt = rune::App::new(AppSpec::new("editor", size, State::default, view))
            .headless_runtime(size, Env::new(true, 1.0));
        rt.state.multiline = multiline;
        rt.state.hidden = true;
        rt.frame(1.0 / 60.0);
        assert!(rt.accessibility_action("input", Action::Focus, None));
        rt.frame(1.0 / 60.0);
        assert!(rt.state.edit.focused);
        rt.key(KeyEvent {
            key: Key::Text("private".into()),
            mods: Default::default(),
        });
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.edit.text, "private");
        for hidden in [true, false, true] {
            rt.state.hidden = hidden;
            rt.invalidate();
            rt.frame(1.0 / 60.0);
            let tree = rt.accessibility_tree();
            let (_, input) = tree.nodes.iter().find(|(id, _)| *id == tree.focus).unwrap();
            assert_eq!(input.author_id(), Some("input"));
            if hidden {
                assert_eq!(input.role(), Role::PasswordInput);
                assert!(input.value().is_none() && input.children().is_empty());
                assert!(input.supports_action(Action::SetValue));
            }
            assert_eq!(
                rt.accessibility_json().to_string().contains("private"),
                !hidden
            );
        }
    }
}

/// The accessible name of a masked value (Sensitive.tsx): "Hidden share" for a percentage,
/// "Hidden amount" otherwise, never the value or the mask's bullets.
pub fn masked_name(shown: &str) -> String {
    crate::i18n::t(if shown.trim_end().ends_with('%') {
        "common:privacy.hiddenShare"
    } else {
        "common:privacy.hiddenAmount"
    })
}

/// `masked_name` for a value known to be an amount.
pub fn hidden_amount() -> String {
    crate::i18n::t("common:privacy.hiddenAmount")
}

/// The neutral pill (`border-border bg-muted/45 text-foreground`).
pub fn neutral_tone(tk: &Tk) -> Tone {
    Tone {
        bg: tk.muted.alpha(0.45),
        border: tk.border,
        text: tk.fg,
        solid: tk.muted_fg,
    }
}

/// A ghost icon button (`size-8`, muted glyph).
pub fn icon_button(tk: &Tk, key: &str, glyph: &'static Icon, label: &str) -> El {
    button::icon_button(
        tk,
        key,
        button::Variant::Ghost,
        tk.r(2.0),
        glyph,
        tk.r(1.0),
        label.to_owned(),
    )
}

/// A toggle chip: a 1.5 rem pill, the chosen one in the soft button fill with foreground ink,
/// the others muted text that gets the fill under the pointer.
pub fn chip(tk: &Tk, key: &str, label: &str, active: bool) -> El {
    chip_with(
        tk,
        key,
        label,
        active,
        if active {
            button::soft_fill(tk)
        } else {
            Color::TRANSPARENT
        },
    )
}

/// One chip of a set where one is chosen (a range, a scale): the fill glides to the chip that
/// takes it. `group` names the set, once per window.
pub fn chip_of(tk: &Tk, group: &str, key: &str, label: &str, active: bool) -> El {
    let c = chip_with(tk, key, label, active, Color::TRANSPARENT);
    motion::lit(c, group, active, button::soft_fill(tk), tk.r(0.75))
}

fn chip_with(tk: &Tk, key: &str, label: &str, active: bool, fill: Color) -> El {
    let h = tk.r(1.5);
    motion::give(row())
        .key(key.to_owned())
        .h(h)
        .px(tk.r(0.625))
        .center()
        .radius(h / 2.0)
        .fill(fill)
        .hover(if active {
            Color::TRANSPARENT
        } else {
            button::soft_fill(tk)
        })
        .role("button")
        .checked(active)
        .label(label.to_owned())
        .focusable(true)
        .child(text(label.to_owned()).font(tk.txs(500.0)).color(if active {
            tk.fg
        } else {
            tk.muted_fg
        }))
}

/// Year menu at the end of the range chips in Overview and Transactions.
/// `group` is the range chips' own (`chip_of`).
pub fn year_chip(
    tk: &Tk,
    group: &str,
    key: &str,
    year: Option<i32>,
    selected: bool,
    open: bool,
) -> El {
    let name = year.map_or_else(|| crate::i18n::t("common:period.year"), |y| y.to_string());
    let help = crate::i18n::t("common:period.yearMenuAria");
    let active = selected || open;
    let ink = if active { tk.fg } else { tk.muted_fg };
    let c = chip_of(tk, group, key, &name, selected);
    let c = if open && !selected {
        c.fill(button::soft_fill(tk))
    } else {
        c
    };
    c.checked(selected)
        .pr(tk.r(0.5))
        .gap(tk.r(0.25))
        .label(format!("{name} · {help}"))
        .help(help)
        .child(ic(
            &crate::icons::CHEVRON_DOWN,
            tk.r(0.75),
            ink.alpha(ink.a * 0.7),
        ))
}

/// A removable filter chip: a 1.5 rem soft pill with the filter's label and an X. `name` is the
/// accessible name of the remove action ("Remove filter: Pending"); attach its `on_press`.
pub fn filter_chip(tk: &Tk, key: impl Into<String>, label: &str, name: String) -> El {
    let h = tk.r(1.5);
    row()
        .key(key.into())
        .h(h)
        .pl(tk.r(0.625))
        .pr(tk.r(0.375))
        .gap(tk.r(0.25))
        .center_y()
        .radius(h / 2.0)
        .fill(button::soft_fill(tk))
        .hover(tk.fg.alpha(if tk.dark { 0.06 } else { 0.05 }))
        .hover_group()
        .role("button")
        .label(name.clone())
        .help(name)
        .focusable(true)
        .child(
            text(label.to_owned())
                .font(tk.txs(500.0))
                .color(tk.fg)
                .single_line(),
        )
        .child(
            ic(&crate::icons::X, tk.r(0.75), tk.muted_fg)
                .group_color(tk.fg)
                .a11y_hidden(),
        )
}

/// A primary button (`h-8`).
pub fn primary_button(tk: &Tk, key: &str, glyph: Option<&'static Icon>, label: &str) -> El {
    button::button(
        tk,
        key,
        button::Variant::Default,
        button::Size::Sm,
        glyph,
        label,
        true,
    )
}

/// An outline button (`h-8`).
pub fn outline_button(tk: &Tk, key: &str, glyph: Option<&'static Icon>, label: &str) -> El {
    button::button(
        tk,
        key,
        button::Variant::Outline,
        button::Size::Sm,
        glyph,
        label,
        true,
    )
}

/// A status or kind label: its ink and an optional 0.75 rem glyph, no fill or border (the app
/// draws no pills; a state reads by its color and icon).
pub fn tag(tk: &Tk, ink: Color, glyph: Option<&'static Icon>, label: impl Into<String>) -> El {
    let label = label.into();
    let mut r = row().gap(tk.r(0.25)).center_y().min_w(0.0);
    if let Some(g) = glyph {
        r = r.child(ic(g, tk.r(0.75), ink));
    }
    r.child(
        text(label.clone())
            .font(tk.txs(500.0))
            .color(ink)
            .single_line()
            .truncate()
            .min_w(0.0)
            .help_when_truncated(label),
    )
}

/// A segmented control: options side by side in one soft pill track, the chosen one raised.
/// `items` come from `segment`. The track is 1.75 rem tall, the height of an `Xs` button.
///
/// The raised piece lies in the track, under every label, and glides to the option just picked.
/// It takes that option's place from the layout; until the track has been laid out once, the
/// chosen segment draws it itself.
pub fn segmented(tk: &Tk, mut items: Vec<El>) -> El {
    let h = tk.r(1.75);
    let track = row()
        .h(h)
        .padding(SEGMENT_PAD)
        .gap(SEGMENT_PAD)
        .center_y()
        .radius(h / 2.0)
        .fill(button::soft_fill(tk))
        .role("group");
    let widths: Option<Vec<f32>> = items
        .iter()
        .map(|i| rune::memo::layout_size(i.key.as_deref()?).map(|[w, _]| w))
        .collect();
    let on = items.iter().position(|i| i.vis.fill.a > 0.0);
    let Some(on) = on else {
        return track.children(items);
    };
    let Some(widths) = widths else {
        // Rune runs the view again after this first layout. Install the
        // moving piece before the first press, even in a quiet scroll area.
        // Once measured, the track needs no listener while scrolling.
        return track.on_layout_any(|_, _| {}).children(items);
    };
    let track_key = items[0].key.as_deref().unwrap_or_default().to_owned();
    items[on].vis.fill = Color::TRANSPARENT;
    let x = SEGMENT_PAD + widths[..on].iter().map(|w| w + SEGMENT_PAD).sum::<f32>();
    track
        .child(
            raised(
                tk,
                el().key(format!("{track_key}-raised"))
                    .absolute(x, SEGMENT_PAD)
                    .size(widths[on], h - 2.0 * SEGMENT_PAD)
                    .radius(h / 2.0 - SEGMENT_PAD),
            )
            .motion(motion::GLIDE)
            .animated_changes()
            .transition(rune::Transition::none())
            .inert()
            .a11y_hidden(),
        )
        .children(items)
}

/// The space around and between a track's segments.
const SEGMENT_PAD: f32 = 2.0;

/// Lighter than the track in both themes, so its glide can be followed.
fn raised_fill(tk: &Tk) -> Color {
    if tk.dark {
        tk.muted.mix(tk.fg, 0.09)
    } else {
        tk.card
    }
}

/// The chosen segment's raised piece.
fn raised(tk: &Tk, e: El) -> El {
    e.fill(raised_fill(tk)).box_shadow(Shadow {
        y: 1.0,
        blur: 2.0,
        color: Color::BLACK.alpha(if tk.dark { 0.3 } else { 0.08 }),
        ..Shadow::default()
    })
}

/// One option of `segmented` (attach its `on_press`).
pub fn segment(tk: &Tk, key: &str, label: String, on: bool) -> El {
    segment_with_icon(tk, key, label, on, None)
}

/// A leading glyph shares the label's selected and muted colors.
pub fn segment_with_icon(
    tk: &Tk,
    key: &str,
    label: String,
    on: bool,
    glyph: Option<&'static Icon>,
) -> El {
    let h = tk.r(1.75) - 4.0;
    let mut r = motion::give(row())
        .key(key.to_owned())
        .h(h)
        .px(tk.r(0.625))
        .center()
        .radius(h / 2.0)
        .role("button")
        .checked(on)
        .label(label.clone())
        .focusable(true);
    r = if on {
        // `segmented` moves this to the track.
        r.fill(raised_fill(tk))
    } else {
        r.hover(tk.fg.alpha(0.05))
    };
    let ink = if on { tk.fg } else { tk.muted_fg };
    if let Some(glyph) = glyph {
        r = r
            .gap(tk.r(0.375))
            .child(ic(glyph, tk.r(0.875), ink).a11y_hidden());
    }
    r.child(text(label).font(tk.txs(500.0)).color(ink))
}

/// A count beside a heading: plain muted figures, no box.
pub fn count(tk: &Tk, n: usize, style: rune::TextStyle) -> El {
    text(n.to_string())
        .font(style.features("'tnum' 1"))
        .color(tk.muted_fg)
}

/// A 1 px rule.
pub fn hairline(color: Color) -> El {
    el().h(1.0).w_full().fill(color)
}

/// A filled dot.
pub fn dot(size: f32, color: Color) -> El {
    el().size(size, size).radius(size / 2.0).fill(color)
}

/// The router's not-found page (routes/NotFound.tsx), inside the shell so the nav, the palette
/// and the breadcrumb stay: a compass, the title, the path that led here, and a way back.
pub fn not_found_page(app: &crate::app::App, tk: &Tk) -> El {
    let path = app.route.path().to_owned();
    // `screenShellClassName`, then `flex flex-col items-start gap-2 py-10`.
    col()
        .w_full()
        .padding(tk.page_pad())
        .fill(tk.background)
        .child(
            col()
                .key("not-found")
                .w_full()
                .py(tk.r(2.5))
                .gap(tk.r(0.5))
                .child(ic(&crate::icons::COMPASS, tk.r(1.25), tk.muted_fg).a11y_hidden())
                .child(
                    text(crate::i18n::t("chrome:notFound.title"))
                        .font(tk.tbase(600.0))
                        .color(tk.fg)
                        .role("heading"),
                )
                .child(
                    text(crate::i18n::tr(
                        "chrome:notFound.message",
                        &[("path", &path)],
                    ))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg)
                    .max_w(tk.r(40.0))
                    .wrap(),
                )
                .child(
                    // `Button asChild size="sm" className="mt-2"` around a Link.
                    row().pt(tk.r(0.5)).child(
                        primary_button(
                            tk,
                            "not-found-back",
                            None,
                            &crate::i18n::t("chrome:notFound.backToOverview"),
                        )
                        .role("link")
                        .on_press(|a: &mut crate::app::App| a.navigate("/overview")),
                    ),
                ),
        )
}

#[cfg(feature = "tooling")]
/// Dev page (`/dev/typo`): the same words at the web's sizes and weights, for text-metric
/// comparison against Chromium (parity work). `a-` rows use the app's styles, `b-` rows pin the
/// variable `wght` axis explicitly.
pub fn typo_page(tk: &Tk) -> El {
    const WORDS: [&str; 10] = [
        "Transactions",
        "Activity",
        "Support",
        "Overview",
        "Full Accounting",
        "Ready for reports",
        "Kassiber v0.22.78",
        "Up to date",
        "Spending",
        "BTC price",
    ];
    const SIZES: [f32; 5] = [10.0, 10.8, 12.6, 14.4, 18.0];
    const WEIGHTS: [f32; 4] = [400.0, 500.0, 600.0, 700.0];
    let mut page = col().padding(tk.r(0.5)).gap(0.0);
    for (si, s) in SIZES.iter().enumerate() {
        for (wi, w) in WEIGHTS.iter().enumerate() {
            let mut r = row().gap(tk.r(0.375));
            for (i, word) in WORDS.iter().enumerate() {
                r = r.child(
                    text(*word)
                        .font(TextStyle::new(*s, *w))
                        .color(tk.fg)
                        .key(format!("typo-a-{si}-{wi}-{i}")),
                );
            }
            page = page.child(r);
        }
    }
    let _ = rune::row;
    page
}

/// The one checkbox: a 1 rem box, filled with a check that writes itself when `on`. It only
/// draws; the row around it, or the caller, makes it a control.
pub fn check_box(tk: &Tk, on: bool) -> El {
    let b = row()
        .size(tk.r(1.0), tk.r(1.0))
        .center()
        .radius(tk.r(0.25))
        .border(1.0, if on { tk.primary } else { tk.fg.alpha(0.32) })
        .fill(if on {
            tk.primary
        } else if tk.dark {
            tk.input.alpha(tk.input.a * 0.3)
        } else {
            Color::TRANSPARENT
        })
        .box_shadow(Shadow {
            y: 1.0,
            blur: 2.0,
            color: Color::BLACK.alpha(0.05),
            ..Shadow::default()
        });
    if on {
        b.child(motion::check(tk.r(0.875), tk.primary_fg))
    } else {
        b
    }
}

/// `check_box` as a control of its own, named `label`. Attach its `on_press`.
pub fn checkbox(tk: &Tk, key: impl Into<String>, on: bool, enabled: bool, label: String) -> El {
    let b = check_box(tk, on)
        .key(key.into())
        .role("checkbox")
        .checked(on)
        .label(label)
        .focusable(enabled)
        .disabled(!enabled);
    if enabled {
        motion::give(b)
            .focus_ring(2., 2., tk.ring)
            .cursor(rune::Cursor::Pointer)
    } else {
        b.opacity(0.5)
    }
}

/// The thumb keeps an even two-point inset at every scale. The opposite
/// track and thumb tones distinguish on and off in light and dark themes.
pub fn switch(tk: &Tk, key: &str, checked: bool, label: &str) -> El {
    let width = tk.r(2.125);
    let height = tk.r(1.25);
    let inset = tk.r(0.125);
    let thumb = height - 2. * inset;
    let track = if checked {
        tk.primary
    } else {
        tk.fg.alpha(if tk.dark { 0.20 } else { 0.24 })
    };
    let knob = el()
        .size(thumb, thumb)
        .radius(thumb / 2.)
        .fill(if checked { tk.primary_fg } else { Color::WHITE })
        .offset(
            if checked {
                width - thumb - inset
            } else {
                inset
            },
            0.,
        )
        .offset_motion(motion::LAND)
        .box_shadow(Shadow {
            y: 1.,
            blur: 2.,
            color: Color::BLACK.alpha(0.15),
            ..Shadow::default()
        });
    row()
        .key(key.to_owned())
        .size(width, height)
        .center_y()
        .radius(height / 2.)
        .fill(track)
        .focus_ring(2., 2., tk.ring)
        .role("switch")
        .checked(checked)
        .label(label.to_owned())
        .focusable(true)
        .child(knob)
}

#[cfg(feature = "tooling")]
/// Dev page (`/dev/buttons`, scene `buttons`): the shared buttons, icon buttons and selection
/// controls in the light and the dark theme side by side, so a change to the button system is
/// reviewed in one picture.
pub fn button_gallery(app: &crate::app::App) -> El {
    use crate::icons as I;
    use button::{Size, Variant};
    let gap = app.prefs.scale * 8.0;
    let line = |items: Vec<El>| -> El { row().gap(gap).center_y().wrap().children(items) };
    let half = |dark: bool| -> El {
        let tk = Tk::new(dark, app.prefs.scale);
        let t = if dark { "d" } else { "l" };
        let k = |s: &str| format!("gallery-{t}-{s}");
        let heading = |s: &str| -> El {
            text(s.to_owned())
                .font(tk.txs(500.0))
                .color(tk.muted_fg)
                .key(k(&format!("h-{s}")))
        };
        let (sm, xs) = (tk.r(2.0), tk.r(1.75));
        let b = |key: &str, v: Variant, size: Size, glyph: Option<&'static Icon>, label: &str| {
            button::button(&tk, k(key), v, size, glyph, label, true)
        };
        let ib = |key: &str, v: Variant, side: f32, glyph: &'static Icon, label: &str| {
            let g = if side >= sm { tk.r(1.0) } else { tk.r(0.875) };
            button::icon_button(&tk, k(key), v, side, glyph, g, label.to_owned())
        };
        let variants = [
            (Variant::Default, "Primary"),
            (Variant::Outline, "Outline"),
            (Variant::Ghost, "Ghost"),
            (Variant::Destructive, "Delete"),
            (Variant::Link, "Link"),
        ];
        let mut c = col()
            .gap(tk.r(0.625))
            .padding(tk.r(1.25))
            .fill(tk.background)
            .grow(1.0)
            .min_w(0.0);
        for (size, name) in [(Size::Sm, "Sm 2 rem"), (Size::Xs, "Xs 1.75 rem")] {
            c = c.child(heading(name)).child(line(
                variants
                    .iter()
                    .map(|(v, l)| b(&format!("{name}-{l}"), *v, size, None, l))
                    .collect(),
            ));
        }
        c.child(heading("Icon, trailing, busy, disabled"))
            .child(line(vec![
                b(
                    "i1",
                    Variant::Default,
                    Size::Sm,
                    Some(&I::PLUS),
                    "Add wallet",
                ),
                b(
                    "i2",
                    Variant::Outline,
                    Size::Sm,
                    Some(&I::DOWNLOAD),
                    "Export",
                ),
                button::button_busy(
                    &tk,
                    k("i3"),
                    Variant::Outline,
                    Size::Sm,
                    true,
                    Some(&I::REFRESH_CW),
                    "Refreshing",
                    true,
                ),
                button::button(
                    &tk,
                    k("i4"),
                    Variant::Default,
                    Size::Sm,
                    None,
                    "Disabled",
                    false,
                ),
            ]))
            .child(heading("Icon buttons"))
            .child(line(vec![
                ib("ib1", Variant::Ghost, sm, &I::SETTINGS, "Settings"),
                ib("ib2", Variant::Ghost, xs, &I::ELLIPSIS, "More"),
                ib("ib3", Variant::Outline, sm, &I::REFRESH_CW, "Refresh"),
                ib("ib4", Variant::Outline, xs, &I::X, "Close"),
                copy_button(
                    &tk,
                    k("ib5"),
                    Variant::Ghost,
                    xs,
                    "Copy".into(),
                    false,
                    String::new(),
                    |_, _| {},
                ),
                copy_button(
                    &tk,
                    k("ib6"),
                    Variant::Ghost,
                    xs,
                    "Copy".into(),
                    true,
                    String::new(),
                    |_, _| {},
                ),
            ]))
            .child(heading("Selection"))
            .child(line(vec![
                segmented(
                    &tk,
                    vec![
                        segment(&tk, &k("s1"), "Table".into(), true),
                        segment(&tk, &k("s2"), "Graph".into(), false),
                        segment(&tk, &k("s3"), "Flows".into(), false),
                    ],
                ),
                chip(&tk, &k("c1"), "All", true),
                chip(&tk, &k("c2"), "Incoming", false),
                chip(&tk, &k("c3"), "Outgoing", false),
                switch(&tk, &k("sw1"), true, "On"),
                switch(&tk, &k("sw2"), false, "Off"),
            ]))
            .child(heading("Toolbar trigger, filter chips"))
            .child(line(vec![
                button::trigger(
                    &tk,
                    k("t1"),
                    Some(&I::CALENDAR_DAYS),
                    "1 Jul 2025 – 30 Jun 2026",
                    true,
                ),
                button::trigger(&tk, k("t2"), None, "Year", true),
                filter_chip(&tk, k("f1"), "Pending", "Remove filter: Pending".into()),
                filter_chip(&tk, k("f2"), "Incoming", "Remove filter: Incoming".into()),
                b("f3", Variant::Link, Size::Xs, None, "Clear all"),
            ]))
            .child(heading("In context"))
            .child(
                row()
                    .gap(tk.r(0.5))
                    .center_y()
                    .child(
                        text("Wallet export".to_owned())
                            .font(tk.tsm(500.0))
                            .color(tk.fg)
                            .grow(1.0)
                            .key(k("ctx-label")),
                    )
                    .child(b("ctx-1", Variant::Outline, Size::Xs, None, "Setup"))
                    .child(b(
                        "ctx-2",
                        Variant::Default,
                        Size::Sm,
                        Some(&I::PLUS),
                        "Add connection",
                    )),
            )
    };
    row().w_full().child(half(false)).child(half(true))
}

/// A progress ring, `d` across: the track, the arc from twelve o'clock (`None`: no arc, the
/// proportion hidden).
pub(crate) fn progress_ring(tk: &Tk, d: f32, progress: Option<f64>, ink: Color) -> El {
    let w = (d * 0.11).clamp(2.0, 9.0);
    let r = (d - w) / 2.0;
    let c = d / 2.0;
    let arc = |from: f32, to: f32| -> Vec<[f32; 2]> {
        let n = ((to - from).abs() / std::f32::consts::TAU * 96.0)
            .ceil()
            .max(2.0) as usize;
        (0..=n)
            .map(|i| from + (to - from) * i as f32 / n as f32)
            .map(|a| [c + r * a.cos(), c + r * a.sin()])
            .collect()
    };
    let top = -std::f32::consts::FRAC_PI_2;
    let mut shape = Shape::new().stroke_with(
        arc(top, top + std::f32::consts::TAU),
        true,
        w,
        LineCap::Round,
        tk.fg.alpha(if tk.dark { 0.12 } else { 0.09 }),
    );
    if let Some(p) = progress.filter(|p| *p > 0.0) {
        shape = shape.stroke_with(
            arc(top, top + std::f32::consts::TAU * p.min(1.0) as f32),
            false,
            w,
            LineCap::Round,
            ink,
        );
    }
    canvas(shape).size(d, d).inert().a11y_hidden()
}
