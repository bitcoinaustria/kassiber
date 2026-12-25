//! Setup's building blocks (`fields.tsx`, `frame.tsx`, `network.tsx`, `stepper.tsx`): labelled
//! text and select fields, option cards, check rows, settings-style groups and rows, the step
//! footer and the step track.

use rune::{Color, El, TextEdit, TextStyle, col, el, row, text};
use rune_kit::Placement;
use rune_kit::TextInput;

use crate::app::App;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::txdetail::widgets::{field, form_kit};
use crate::ui::button::{Size, Variant, button, button_busy, button_trailing};
use crate::ui::ic;
use crate::ui::oneline::{Cut, revealed};

use super::model::{Network, Reach};

/// The web's own neutrals (`--color-ink*`, `--color-line*`, `--color-paper-2`).
pub struct Ink {
    pub ink: Color,
    pub ink2: Color,
    pub ink3: Color,
    pub line: Color,
    pub line2: Color,
    pub paper2: Color,
}

pub fn ink(tk: &Tk) -> Ink {
    let h = |s: &str| rune::color::hex(s).expect("hex");
    if tk.dark {
        Ink {
            ink: h("#f4f4f5"),
            ink2: h("#c7c7c9"),
            ink3: h("#a1a1aa"),
            line: h("#2a2a2d"),
            line2: h("#424248"),
            paper2: h("#171717"),
        }
    } else {
        Ink {
            ink: h("#18181b"),
            ink2: h("#3f3f46"),
            ink3: h("#71717a"),
            line: h("#e4e4e7"),
            line2: h("#d4d4d8"),
            paper2: h("#fafafa"),
        }
    }
}

pub type EditFn = fn(&mut App) -> &mut TextEdit;

/// A shadcn `Label` (`text-sm font-medium leading-none`).
pub fn label(tk: &Tk, s: &str) -> El {
    text(s.to_owned())
        .font(tk.tsm(500.0).lh(tk.r(0.875)))
        .color(tk.fg)
}

/// The hint line (`font-mono text-2xs uppercase tracking-[0.08em] text-[var(--kb-accent)]`).
fn hint_line(tk: &Tk, key: &str, s: &str) -> El {
    let style = tk.t2xs(400.0).mono().tracking(tk.r(0.694) * 0.08);
    text(s.to_uppercase())
        .key(format!("{key}-hint"))
        .font(style)
        .color(tk.kb_accent_text)
        .wrap()
        .role("alert")
}

fn description(tk: &Tk, s: &str) -> El {
    text(s.to_owned())
        .font(tk.txs(400.0).lh(tk.r(1.25)))
        .color(ink(tk).ink2)
        .wrap()
}

/// A `TextField`: the label, the input (`h-9 rounded-md border-line`), then the hint once the
/// field was touched or has content, else the description. `revealable` adds the eye button.
pub struct Text<'a> {
    pub key: &'static str,
    pub label: String,
    pub edit: &'a TextEdit,
    pub placeholder: String,
    pub secure: bool,
    pub revealed: bool,
    pub disabled: bool,
    pub hint: Option<String>,
    pub description: Option<String>,
    pub touched: bool,
    pub on_edit: EditFn,
    pub on_change: Option<fn(&mut App)>,
}

impl<'a> Text<'a> {
    pub fn new(
        key: &'static str,
        label: String,
        edit: &'a TextEdit,
        placeholder: String,
        on_edit: EditFn,
    ) -> Text<'a> {
        Text {
            key,
            label,
            edit,
            placeholder,
            secure: false,
            revealed: false,
            disabled: false,
            hint: None,
            description: None,
            touched: false,
            on_edit,
            on_change: None,
        }
    }

    pub fn build(self, tk: &Tk) -> El {
        let show_hint = self.hint.is_some() && (self.touched || !self.edit.text.is_empty());
        let mut k = form_kit(tk);
        k.c.text_faint = tk.muted_fg;
        let mut input = TextInput::new(self.edit)
            .label(self.label.clone())
            .placeholder(self.placeholder.clone())
            .height(tk.r(2.25))
            .width(None)
            .text_style(tk.tsm(400.0))
            .disabled(self.disabled)
            .invalid(show_hint)
            .on_edit(self.on_edit);
        if let Some(f) = self.on_change {
            input = input.on_change(move |a: &mut App, _tx: &mut rune::Tx| f(a));
        }
        if self.secure {
            input = input.secure().revealed(self.revealed);
            let key = self.key;
            let show = t("common:passphraseReveal.show");
            let reveal = crate::ui::icon_button(
                tk,
                &format!("{key}-reveal"),
                if self.revealed { &I::EYE_OFF } else { &I::EYE },
                &show,
            )
            .help(t(if self.revealed {
                "common:passphraseReveal.hide"
            } else {
                "common:passphraseReveal.show"
            }))
            .checked(self.revealed)
            .focusable(!self.disabled)
            .disabled(self.disabled)
            .on_press(move |a: &mut App| {
                if !a.onboarding.reveal.remove(key) {
                    a.onboarding.reveal.insert(key);
                }
            });
            input = input.trailing(row().pr(tk.r(0.125)).child(reveal));
        }
        let mut f = field(tk, input.build(&k).key(self.key.to_owned())).border(
            1.0,
            if show_hint {
                tk.destructive
            } else {
                ink(tk).line
            },
        );
        if self.disabled {
            f = f.opacity(0.5);
        }
        let mut c = col()
            .w_full()
            .min_w(0.0)
            .gap(tk.r(0.5))
            .child(label(tk, &self.label))
            .child(f);
        if show_hint {
            c = c.child(hint_line(
                tk,
                self.key,
                self.hint.as_deref().unwrap_or_default(),
            ));
        } else if let Some(d) = self.description.as_deref() {
            c = c.child(description(tk, d));
        }
        c
    }
}

/// One option of a select.
#[derive(Clone)]
pub struct Opt {
    pub value: String,
    pub label: String,
    /// The tax-country preview badge after the label.
    pub badge: Option<String>,
}

pub fn opt(value: impl Into<String>, label: impl Into<String>) -> Opt {
    Opt {
        value: value.into(),
        label: label.into(),
        badge: None,
    }
}

fn badge(tk: &Tk, s: &str) -> El {
    // `Badge variant="outline"` + `ml-1.5`: rounded-md border px-2 py-0.5 text-xs font-medium.
    row()
        .ml(tk.r(0.375))
        .px(tk.r(0.5))
        .py(tk.r(0.125))
        .radius(tk.r(0.375))
        .border(1.0, tk.border)
        .child(text(s.to_owned()).font(tk.txs(500.0)).color(tk.fg))
}

/// The width `badge` takes beside its label.
fn badge_w(tk: &Tk, s: &str) -> f32 {
    tk.r(0.375) + 2.0 * tk.r(0.5) + 2.0 + rune::text::measure(s, &[], tk.txs(500.0), None).0
}

/// A `SelectField`: the label, a full-width trigger (`h-9 rounded-md border-line`), the list in
/// `layer` while open, then an optional description.
#[allow(clippy::too_many_arguments)]
pub fn select(
    app: &App,
    tk: &Tk,
    layer: &mut Vec<El>,
    key: &'static str,
    label_text: &str,
    current: &str,
    options: Vec<Opt>,
    desc: Option<String>,
    choose: impl Fn(&mut App, &str) + Clone + 'static,
) -> El {
    let open = app.onboarding.select.as_deref() == Some(key);
    let shown = options.iter().find(|o| o.value == current).cloned();
    let (fill, hover) = if tk.dark {
        (
            tk.input.alpha(tk.input.a * 0.3),
            tk.input.alpha(tk.input.a * 0.5),
        )
    } else {
        (Color::TRANSPARENT, tk.accent)
    };
    let value_text = shown
        .as_ref()
        .map(|o| o.label.clone())
        .unwrap_or_else(|| current.to_owned());
    // The value gives way to the chevron: a long method name cuts instead of pushing the
    // chevron out of the trigger.
    let mut value = row().gap(tk.r(0.5)).center_y().shrink().child(
        revealed(value_text.clone(), Cut::End)
            .font(tk.tsm(400.0))
            .color(tk.fg),
    );
    if let Some(b) = shown.as_ref().and_then(|o| o.badge.as_deref()) {
        value = value.child(badge(tk, b));
    }
    let trigger = row()
        .key(key.to_owned())
        .w_full()
        .h(tk.r(2.25))
        .px(tk.r(0.75))
        .gap(tk.r(0.5))
        .center_y()
        .justify_between()
        .radius(tk.r(0.375))
        .border(1.0, ink(tk).line)
        .border_layout()
        .fill(fill)
        .hover(hover)
        .role("combobox")
        .label(label_text.to_owned())
        .a11y_value(value_text)
        .focusable(true)
        .child(value)
        .child(ic(&I::CHEVRON_DOWN, tk.r(1.0), tk.muted_fg.alpha(0.5)));
    let trigger = crate::ui::popup::trigger(
        trigger,
        crate::ui::popup::Kind::Listbox,
        open,
        move |a: &mut App| {
            a.onboarding.select = if a.onboarding.select.as_deref() == Some(key) {
                None
            } else {
                Some(key.to_owned())
            };
        },
    );
    if open {
        // The room the window leaves the list: Rune keeps an anchored popup 8 pt inside the
        // window, and the glass surface adds a 1 pt border on each side.
        let win_w = if app.shell.window_w > 0.0 {
            app.shell.window_w
        } else {
            1440.0
        };
        let room = win_w - 2.0 * 8.0 - 2.0;
        menu(tk, layer, key, options, current, room, choose);
    }
    let mut c = col()
        .w_full()
        .min_w(0.0)
        .gap(tk.r(0.5))
        .child(label(tk, label_text))
        .child(trigger);
    if let Some(d) = desc {
        c = c.child(description(tk, &d));
    }
    c
}

fn menu(
    tk: &Tk,
    layer: &mut Vec<El>,
    anchor: &str,
    options: Vec<Opt>,
    current: &str,
    room: f32,
    choose: impl Fn(&mut App, &str) + Clone + 'static,
) {
    // Radix `position="item-aligned"`: the chosen option opens over the trigger's value.
    let idx = options.iter().position(|o| o.value == current).unwrap_or(0) as f32;
    let gap = -tk.r(2.25) - tk.r(0.25) - 1.0 - idx * tk.r(2.0) + tk.r(0.125);
    let mut p = crate::ui::popup::Popup::listbox(anchor, |a: &mut App| a.onboarding.select = None);
    let widest = options
        .iter()
        .map(|o| {
            rune::text::measure(&o.label, &[], tk.tsm(400.0), None).0
                + o.badge.as_deref().map_or(0.0, |b| badge_w(tk, b))
                + tk.r(0.5)
                + tk.r(2.0)
                + 2.0 * tk.r(0.25)
                + 1.0
        })
        .fold(0.0, f32::max);
    for o in options {
        let checked = o.value == current;
        let pick = choose.clone();
        let val = o.value.clone();
        let mut name = row().gap(0.0).center_y().grow(1.0).shrink().child(
            revealed(o.label.clone(), Cut::End)
                .font(tk.tsm(400.0))
                .color(tk.fg),
        );
        if let Some(b) = o.badge.as_deref() {
            name = name.child(badge(tk, b));
        }
        let item = row()
            .w_full()
            .min_h(tk.r(2.0))
            .pl(tk.r(0.5))
            .pr(tk.r(2.0))
            .gap(tk.r(0.5))
            .center_y()
            .radius(tk.r(0.25))
            .role("option")
            .checked(checked)
            .label(o.label.clone())
            .hover(tk.accent)
            .focus_highlight(tk.accent)
            .on_press(move |a: &mut App| {
                a.onboarding.select = None;
                pick(a, &val);
            })
            .child(name)
            .child(
                row()
                    .absolute(0.0, 0.0)
                    .w_full()
                    .h(tk.r(2.0))
                    .justify_end()
                    .pr(tk.r(0.5))
                    .center_y()
                    .child(if checked {
                        ic(&I::CHECK, tk.r(1.0), tk.fg)
                    } else {
                        el()
                    }),
            );
        p.item(
            item,
            format!("{anchor}-opt-{}", o.value),
            o.label,
            true,
            checked,
        );
    }
    // The popup's scroller sizes the list to its minimum width, not its widest option: ask
    // for the widest option (label, badge, the check's gutter) so no badge is cut, but no
    // wider than the window leaves it (`room`): a longer option is then cut and revealed on
    // hover instead of running out of the window.
    let list = col()
        .min_w(widest.max(tk.r(12.0)).min(room))
        .max_w(room)
        .padding(tk.r(0.25))
        .label(anchor.to_owned());
    let p = p.max_h(tk.r(24.0));
    p.mount(
        tk,
        layer,
        list,
        |l| crate::shell::glass(tk, col().min_h(0.0).child(l)),
        Placement::BottomStart,
        gap,
    );
}

/// A shadcn checkbox with its label and description (`CheckRow`).
pub fn check_row(
    tk: &Tk,
    key: &'static str,
    on: bool,
    label_text: &str,
    desc: El,
    toggle: fn(&mut App),
) -> El {
    let i = ink(tk);
    let b = row()
        .key(key.to_owned())
        .size(tk.r(1.0), tk.r(1.0))
        .mt(tk.r(0.125))
        .center()
        .radius(tk.r(0.25))
        .border(1.0, if on { tk.primary } else { tk.input })
        .fill(if on {
            tk.primary
        } else if tk.dark {
            tk.input.alpha(tk.input.a * 0.3)
        } else {
            Color::TRANSPARENT
        })
        .role("checkbox")
        .checked(on)
        .label(label_text.to_owned())
        .focusable(true)
        .on_press(move |a: &mut App| toggle(a));
    let b = if on {
        b.child(ic(&I::CHECK, tk.r(0.875), tk.primary_fg))
    } else {
        b
    };
    row().w_full().gap(tk.r(0.75)).items_start().child(b).child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .gap(tk.r(0.25))
            .child(
                text(label_text.to_owned())
                    .font(tk.tsm(500.0).lh(tk.r(1.25)))
                    .color(i.ink)
                    .wrap()
                    .a11y_hidden()
                    .on_press(move |a: &mut App| toggle(a)),
            )
            .child(desc),
    )
}

pub fn check_desc(tk: &Tk, s: &str) -> El {
    text(s.to_owned())
        .font(tk.txs(400.0).lh(tk.r(1.25)))
        .color(ink(tk).ink2)
        .wrap()
}

/// `NetworkStatus`: the reach icon and its label, muted.
pub fn network_status(tk: &Tk, reach: Reach, label_text: &str) -> El {
    let i = ink(tk);
    let glyph = match reach {
        Reach::Internet => &I::EARTH,
        Reach::Device => &I::LAPTOP,
    };
    let c = if reach == Reach::Internet {
        i.ink2
    } else {
        i.ink3
    };
    row()
        .gap(tk.r(0.375))
        .center_y()
        .child(ic(glyph, tk.r(0.875), c))
        .child(text(label_text.to_owned()).font(tk.txs(400.0)).color(c))
}

/// `ChoiceCard`: a radio, an icon, the title with what it reaches, the hosts, the trade-off; the
/// chosen card holds `children`.
pub struct Choice {
    pub key: &'static str,
    pub active: bool,
    pub glyph: Option<&'static rune::Icon>,
    pub title: String,
    pub description: String,
    pub detail: Option<String>,
    pub network: Option<Network>,
    pub warning: bool,
    pub on_press: fn(&mut App),
}

pub fn choice(tk: &Tk, c: Choice, children: Vec<El>) -> El {
    let i = ink(tk);
    let accent = tk.kb_accent;
    let border = if c.active {
        if c.warning {
            accent.alpha(0.7)
        } else {
            tk.fg.alpha(0.4)
        }
    } else {
        tk.border.alpha(tk.border.a * 0.7)
    };
    let radio_fill = if c.active {
        if c.warning { accent } else { tk.primary }
    } else {
        Color::TRANSPARENT
    };
    let mut radio = row()
        .size(tk.r(1.0), tk.r(1.0))
        .mt(tk.r(0.125))
        .center()
        .radius(tk.r(0.5))
        .a11y_hidden();
    radio = if c.active {
        radio.fill(radio_fill).border(1.0, radio_fill)
    } else {
        radio.border(1.0, i.line2)
    };
    if c.active {
        radio = radio.child(
            el().size(tk.r(0.375), tk.r(0.375))
                .radius(tk.r(0.1875))
                .fill(if tk.dark {
                    rune::color::hex("#101010").expect("hex")
                } else {
                    Color::WHITE
                }),
        );
    }
    let mut head = row()
        .w_full()
        .flex_wrap()
        .gaps(tk.r(0.25), tk.r(0.75))
        .justify_between()
        .center_y()
        .child(text(c.title.clone()).font(tk.tsm(500.0)).color(i.ink));
    if c.key == "onb-sync-custom" && !c.active {
        head = head.child(badge(tk, &t("onboarding:connections.recommended")));
    }
    if let Some(n) = &c.network {
        head = head.child(network_status(tk, n.reach, &n.label));
    }
    let mut body = col().grow(1.0).min_w(0.0).child(head).child(
        text(c.description.clone())
            .font(tk.txs(400.0).lh(tk.r(1.125)))
            .color(i.ink3)
            .wrap()
            .mt(tk.r(0.25)),
    );
    if let Some(n) = &c.network {
        if !n.hosts.is_empty() {
            let mut hosts = col().mt(tk.r(0.375)).gap(tk.r(0.125));
            for (h, l) in &n.hosts {
                let mut r = row().w_full().gap(tk.r(1.0)).child(
                    // A host is one unbreakable token (a 63-character DNS label fits in
                    // one): it breaks anywhere rather than run past its 15 rem box.
                    text(h.clone())
                        .font(tk.t2xs(400.0).mono().lh(tk.r(1.25)))
                        .color(i.ink2)
                        .w(tk.r(15.0))
                        .wrap_anywhere(),
                );
                if let Some(l) = l {
                    r = r.child(
                        text(l.clone())
                            .font(tk.t2xs(400.0).lh(tk.r(1.25)))
                            .color(i.ink3),
                    );
                }
                hosts = hosts.child(r);
            }
            body = body.child(hosts);
        } else if let Some(p) = &n.pending {
            body = body.child(
                text(p.clone())
                    .font(tk.txs(400.0).italic())
                    .color(i.ink3)
                    .mt(tk.r(0.375)),
            );
        }
    }
    if let Some(d) = &c.detail {
        body = body.child(
            text(d.clone())
                .font(tk.txs(400.0).lh(tk.r(1.125)))
                .color(if c.active { i.ink2 } else { i.ink3 })
                .wrap()
                .mt(tk.r(0.375)),
        );
    }
    let mut button = row()
        .key(c.key.to_owned())
        .w_full()
        .px(tk.r(0.875))
        .py(tk.r(0.75))
        .gap(tk.r(0.75))
        .items_start()
        .radius(tk.r(0.75))
        .role("radio")
        .label(c.title.clone())
        .checked(c.active)
        .focusable(true)
        .on_press(c.on_press)
        .child(radio);
    if let Some(g) = c.glyph {
        button =
            button.child(ic(g, tk.r(1.0), if c.active { i.ink } else { i.ink3 }).mt(tk.r(0.125)));
    }
    button = button.child(body);
    let mut card = col()
        .key(format!("{}-card", c.key))
        .w_full()
        .radius(tk.r(0.75))
        .border(1.0, border)
        .border_layout()
        .fill(if c.active { tk.card } else { tk.background });
    if !c.active {
        card = card.hover(tk.fg.alpha(if tk.dark { 0.04 } else { 0.03 }));
    }
    card = card.child(button);
    if c.active && !children.is_empty() {
        let pl = if c.glyph.is_some() {
            tk.r(3.75)
        } else {
            tk.r(2.25)
        };
        let mut inner = col()
            .w_full()
            .gap(tk.r(1.0))
            .pl(pl)
            .pr(tk.r(0.875))
            .py(tk.r(1.0))
            .border_sides([1.0, 0.0, 0.0, 0.0], tk.border.alpha(tk.border.a * 0.6))
            .border_layout();
        for ch in children {
            inner = inner.child(ch);
        }
        card = card.child(inner);
    }
    card
}

/// `OnboardingStepPage`: the title, an optional lead, then the step's content.
pub fn step_page(tk: &Tk, title: &str, lead: Option<String>, content: El) -> El {
    let i = ink(tk);
    let mut head = col().w_full().child(
        text(title.to_owned())
            .font(
                TextStyle::new(tk.r(1.75), 600.0)
                    .lh(tk.r(2.25))
                    .tracking(-tk.r(1.75) * 0.025),
            )
            .color(i.ink)
            .role("heading")
            .level(1)
            .wrap(),
    );
    if let Some(l) = lead {
        head = head.child(
            text(l)
                .font(tk.tsm(400.0).lh(tk.r(1.421_875)))
                .color(i.ink2)
                .wrap()
                .mt(tk.r(0.625)),
        );
    }
    col().w_full().gap(tk.r(1.5)).child(head).child(content)
}

/// A section without a box: its heading on the step's left edge, then the content.
pub fn open_section(tk: &Tk, title: &str, content: El) -> El {
    col()
        .w_full()
        .gap(tk.r(0.75))
        .mt(tk.r(0.5))
        .child(
            text(title.to_owned())
                .font(tk.tsm(600.0))
                .color(ink(tk).ink)
                .role("heading")
                .level(2),
        )
        .child(content)
}

/// `OnboardingRow`: title, description and status left, the control right.
pub fn srow(
    tk: &Tk,
    title: El,
    desc: Option<El>,
    status: Option<El>,
    control: Option<El>,
    disabled: bool,
) -> El {
    let mut left = col().grow(1.0).min_w(0.0).gap(tk.r(0.25)).child(title);
    if let Some(d) = desc {
        left = left.child(d.max_w(tk.r(36.0)));
    }
    if let Some(s) = status {
        left = left.child(s.pt(tk.r(0.125)));
    }
    let mut r = row()
        .w_full()
        .px(tk.r(1.0))
        .py(tk.r(0.75))
        .gap(tk.r(2.0))
        .center_y()
        .child(left);
    if let Some(c) = control {
        r = r.child(row().gap(tk.r(0.5)).center_y().justify_end().child(c));
    }
    if disabled { r.opacity(0.6) } else { r }
}

pub fn row_title(tk: &Tk, s: &str) -> El {
    text(s.to_owned())
        .font(tk.tsm(500.0))
        .color(ink(tk).ink)
        .role("heading")
        .level(3)
}

/// `OnboardingStepActions`: the network note left, Back and the primary action right.
pub fn step_actions(
    tk: &Tk,
    busy: bool,
    enabled: bool,
    text_label: &str,
    note: &str,
    back_label: &str,
    override_action: Option<(El, String)>,
) -> El {
    let i = ink(tk);
    let mut right = row().gap(tk.r(0.5)).center_y().justify_end();
    let back = button(
        tk,
        "onb-back",
        Variant::Ghost,
        Size::Sm,
        Some(&I::ARROW_LEFT),
        back_label,
        !busy,
    );
    right = right.child(if busy {
        back
    } else {
        back.on_press(super::go_back)
    });
    let mut primary = if busy {
        button_busy(
            tk,
            "onb-continue",
            Variant::Default,
            Size::Sm,
            true,
            None,
            text_label,
            enabled,
        )
    } else {
        button_trailing(
            tk,
            "onb-continue",
            Variant::Default,
            Size::Sm,
            None,
            text_label,
            &I::ARROW_RIGHT,
            enabled,
        )
    }
    .default_button();
    if enabled {
        primary = primary.on_press(super::submit);
    }
    let (primary, note) = override_action.unwrap_or_else(|| (primary, note.to_owned()));
    right = right.child(primary);
    row()
        .w_full()
        .py(tk.r(0.875))
        .gap(tk.r(1.5))
        .center_y()
        .justify_between()
        .child(
            // What still blocks Continue, or what Continue does: read out when it changes.
            text(note.to_owned())
                .font(tk.tsm(400.0).lh(tk.r(1.25)))
                .color(i.ink2)
                .role("status")
                .wrap()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(right)
}

/// The steps setup shows, with their 1-based position: the assistant step is left out when
/// setup works offline.
fn shown_steps(ui: &super::Ui, count: usize) -> Vec<(usize, usize)> {
    let offline = ui.form.backend_mode == Some(super::model::BackendMode::Skip);
    (0..count)
        .filter(|&n| !(offline && n == 2))
        .enumerate()
        .map(|(i, n)| (n, i + 1))
        .collect()
}

/// A step's marker: a soft orange disc with a check once done, solid orange with its number
/// while current, a grey disc with its number after.
fn step_node(tk: &Tk, position: usize, done: bool, active: bool) -> El {
    let i = ink(tk);
    let orange = crate::art::orange();
    let d = tk.r(1.5);
    let node = row().size(d, d).center().radius(d / 2.0).a11y_hidden();
    if done {
        // Done: a soft orange disc with an orange check (a deeper orange on light).
        let check = if tk.dark {
            orange
        } else {
            rune::color::hex("#b45309").expect("hex")
        };
        node.fill(orange.alpha(if tk.dark { 0.2 } else { 0.18 }))
            .child(ic(&I::CHECK, tk.r(0.875), check))
    } else if active {
        // Current: the one solid mark on the rail.
        node.fill(orange).child(
            text(position.to_string())
                .font(tk.txs(600.0))
                .color(rune::color::hex("#111111").expect("hex")),
        )
    } else {
        node.fill(tk.fg.alpha(0.06))
            .child(text(position.to_string()).font(tk.txs(500.0)).color(i.ink3))
    }
}

/// Setup's progress down the panel's left (wide windows): the steps down a line, each done one with
/// what was chosen under its name, so the rail reads as the setup so far. Done steps jump back.
pub fn rail(tk: &Tk, labels: &[String], summaries: &[Option<String>], ui: &super::Ui) -> El {
    let i = ink(tk);
    let shown = shown_steps(ui, labels.len());
    let total = shown.len();
    let mut list = col()
        .w_full()
        .role("navigation")
        .label(t("onboarding:stepper.ariaLabel"));
    for (k, &(n, position)) in shown.iter().enumerate() {
        let last = k + 1 == total;
        let done = n < ui.step;
        let active = n == ui.step;
        let can_jump = done && !ui.submitting;
        let summary = summaries[n].clone().filter(|_| done);
        let name = match &summary {
            Some(s) => format!("{}: {s}", labels[n]),
            None => labels[n].clone(),
        };
        // The line under the marker runs to the next one; it is lit up to the current step.
        let mut spine = col()
            .items_center()
            .child(step_node(tk, position, done, active));
        if !last {
            spine = spine.child(
                el().w(1.0)
                    .grow(1.0)
                    .min_h(tk.r(0.75))
                    .my(tk.r(0.25))
                    .fill(if done {
                        crate::art::orange().alpha(0.5)
                    } else {
                        tk.border
                    })
                    .a11y_hidden(),
            );
        }
        let mut words = col()
            .grow(1.0)
            .min_w(0.0)
            .gap(tk.r(0.125))
            // Room for the summary line on every step, so finishing one moves nothing.
            .min_h(if last { 0.0 } else { tk.r(2.625) })
            .pb(if last { 0.0 } else { tk.r(0.75) })
            .child(
                text(labels[n].clone())
                    .font(
                        tk.tsm(if active {
                            600.0
                        } else if done {
                            500.0
                        } else {
                            400.0
                        })
                        .lh(tk.r(1.5)),
                    )
                    .color(if done || active { i.ink } else { i.ink3 })
                    .wrap_anywhere(),
            );
        if let Some(s) = summary {
            // One line, cut at its end: a long name must not push the steps down (the whole
            // summary is in the step's accessible name).
            words = words.child(
                crate::ui::oneline::line(s, crate::ui::oneline::Cut::End)
                    .font(tk.txs(400.0).lh(tk.r(1.0)))
                    .color(i.ink3),
            );
        }
        let mut b = row()
            .key(format!("onb-step-{n}"))
            .w_full()
            .items_stretch()
            .gap(tk.r(0.75))
            .px(tk.r(0.5))
            .pt(tk.r(0.375))
            .radius(tk.r(0.5))
            .role("button")
            .label(name)
            .position_in_set(position, total)
            .focusable(can_jump)
            .disabled(!can_jump)
            .child(spine)
            .child(words);
        if active {
            b = b.current(rune::Current::Step);
        }
        if can_jump {
            b = b
                .hover(tk.fg.alpha(if tk.dark { 0.06 } else { 0.05 }))
                .on_press(move |a: &mut App| super::jump(a, n));
        }
        list = list.child(b);
    }
    list
}

/// Setup's progress over the step where the window is too narrow for the rail: one thin
/// segment per step across the column (done ones jump back), and "Step 3 of 5 · AI" under it.
pub fn strip(tk: &Tk, labels: &[String], summaries: &[Option<String>], ui: &super::Ui) -> El {
    let i = ink(tk);
    let shown = shown_steps(ui, labels.len());
    let total = shown.len();
    let mut segments = row()
        .w_full()
        .gap(tk.r(0.25))
        .role("navigation")
        .label(t("onboarding:stepper.ariaLabel"));
    let mut current = (1, labels[ui.step.min(labels.len() - 1)].clone());
    for &(n, position) in &shown {
        let done = n < ui.step;
        let active = n == ui.step;
        if active {
            current = (position, labels[n].clone());
        }
        let can_jump = done && !ui.submitting;
        let name = match (&summaries[n], done) {
            (Some(s), true) => format!("{}: {s}", labels[n]),
            _ => labels[n].clone(),
        };
        let bar = el()
            .w_full()
            .h(tk.r(0.1875))
            .radius(tk.r(0.09375))
            .fill(if active {
                crate::art::orange()
            } else if done {
                tk.fg.alpha(0.55)
            } else {
                tk.border
            })
            .a11y_hidden();
        // A 28 pt hit area around the thin bar.
        let mut seg = col()
            .key(format!("onb-step-{n}"))
            .grow(1.0)
            .min_w(0.0)
            .py(tk.r(0.78125))
            .radius(tk.r(0.25))
            .role("button")
            .label(name)
            .position_in_set(position, total)
            .focusable(can_jump)
            .disabled(!can_jump)
            .child(bar);
        if active {
            seg = seg.current(rune::Current::Step);
        }
        if can_jump {
            seg = seg
                .hover(tk.fg.alpha(if tk.dark { 0.06 } else { 0.05 }))
                .on_press(move |a: &mut App| super::jump(a, n));
        }
        segments = segments.child(seg);
    }
    let words = format!(
        "{} · {}",
        tr(
            "onboarding:stepper.position",
            &[
                ("current", &current.0.to_string()),
                ("total", &total.to_string()),
            ],
        ),
        current.1
    );
    col()
        .w_full()
        .child(segments)
        .child(text(words).font(tk.txs(500.0)).color(i.ink3).role("status"))
}

/// The error banner (`role="alert"`, destructive tint).
pub fn error_banner(tk: &Tk, msg: &str) -> El {
    row()
        .w_full()
        .px(tk.r(1.0))
        .py(tk.r(0.75))
        .radius(tk.r(0.75))
        .border(1.0, tk.destructive.alpha(0.3))
        .fill(tk.destructive.alpha(0.1))
        .role("alert")
        .label(msg.to_owned())
        .child(
            text(msg.to_owned())
                .font(tk.tsm(400.0))
                .color(tk.destructive)
                .wrap(),
        )
}

/// A small icon + text note in `text-ink-3` (`crate::ui::icon_note`).
pub fn note(tk: &Tk, glyph: &'static rune::Icon, s: &str) -> El {
    let c = ink(tk).ink3;
    crate::ui::icon_note(tk, glyph, c, c, s)
}

/// `t("network.label", …)` for a reach and moment.
pub fn reach_label(reach: Reach, when: &str) -> String {
    tr(
        "onboarding:network.label",
        &[
            (
                "reach",
                &t(&format!("onboarding:network.reach.{}", reach.id())),
            ),
            ("when", &t(&format!("onboarding:network.when.{when}"))),
        ],
    )
}
