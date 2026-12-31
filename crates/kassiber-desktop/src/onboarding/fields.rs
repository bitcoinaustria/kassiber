//! Setup's building blocks (`fields.tsx`, `frame.tsx`, `network.tsx`, `stepper.tsx`): labelled
//! text and select fields, radio groups, check rows, settings-style groups and rows, the step
//! footer and the step track.

use rune::{Color, El, TextEdit, TextStyle, col, el, row, text};
use rune_kit::Placement;
use rune_kit::TextInput;

use crate::app::App;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::txdetail::widgets::{field, form_kit, frame};
use crate::ui::button::{Size, Variant, button, button_busy, button_trailing};
use crate::ui::oneline::{Cut, revealed};
use crate::ui::{ic, motion};

use super::model::Reach;

/// The web's own neutrals (`--color-ink*`, `--color-line*`, `--color-paper-2`).
pub struct Ink {
    pub ink: Color,
    pub ink2: Color,
    pub ink3: Color,
    pub line: Color,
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
            paper2: h("#171717"),
        }
    } else {
        Ink {
            ink: h("#18181b"),
            ink2: h("#3f3f46"),
            ink3: h("#71717a"),
            line: h("#e4e4e7"),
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

/// Inline validation follows the field's label and keeps sentence case.
fn hint_line(tk: &Tk, key: &str, s: &str) -> El {
    text(s.to_owned())
        .key(format!("{key}-hint"))
        .font(tk.txs(500.0))
        .color(tk.destructive)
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
        self.build_with_action(tk, None)
    }

    pub fn build_with_action(self, tk: &Tk, action: Option<El>) -> El {
        let hint = self
            .hint
            .as_deref()
            .filter(|_| self.touched || !self.edit.text.is_empty());
        let show_hint = hint.is_some();
        let k = form_kit(tk);
        let mut input = TextInput::new(self.edit)
            .label(self.label.clone())
            .placeholder(self.placeholder.clone())
            .height(tk.r(if self.secure { 2.5 } else { 2.25 }))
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
        let mut f = field(tk, input.build(&k).key(self.key.to_owned()));
        if show_hint {
            f = f.border(1., tk.destructive);
        }
        if self.disabled {
            f = f.opacity(0.5);
        }
        // Use the label line for short passphrase errors so the confirmation
        // field and recovery checkbox stay in place when focus moves.
        let mut heading = label(tk, &self.label);
        if let Some(action) = action {
            heading = row()
                .center_y()
                .gap(tk.r(0.25))
                .child(heading)
                .child(action);
        }
        if self.secure {
            heading = row()
                .w_full()
                .center_y()
                .min_h(tk.r(1.))
                .flex_wrap()
                .justify_between()
                .gaps(tk.r(0.25), tk.r(0.5))
                .child(heading);
            if let Some(message) = hint {
                heading = heading.child(hint_line(tk, self.key, message));
            }
        }
        let mut c = col()
            .w_full()
            .min_w(0.0)
            .gap(tk.r(0.5))
            .child(heading)
            .child(f);
        if let Some(message) = hint.filter(|_| !self.secure) {
            c = c.child(hint_line(tk, self.key, message));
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
    // A compact secondary label, also used in the country picker.
    row()
        .ml(tk.r(0.375))
        .px(tk.r(0.5))
        .py(tk.r(0.125))
        .radius(tk.r(0.375))
        .fill(tk.fg.alpha(0.07))
        .child(text(s.to_owned()).font(tk.txs(500.0)).color(tk.fg))
}

/// The width `badge` takes beside its label.
fn badge_w(tk: &Tk, s: &str) -> f32 {
    tk.r(0.375) + 2.0 * tk.r(0.5) + rune::text::measure(s, &[], tk.txs(500.0), None).0
}

/// A label and full-width trigger, with the list in `layer` while open.
#[allow(clippy::too_many_arguments)]
pub fn select(
    app: &App,
    tk: &Tk,
    layer: &mut Vec<El>,
    key: &'static str,
    label_text: &str,
    current: &str,
    options: Vec<Opt>,
    choose: impl Fn(&mut App, &str) + Clone + 'static,
) -> El {
    let trigger = select_trigger(app, tk, layer, key, label_text, current, options, choose);
    col()
        .w_full()
        .min_w(0.0)
        .gap(tk.r(0.5))
        .child(label(tk, label_text))
        .child(trigger)
}

/// A combobox with an accessible name, for use under an existing heading.
#[allow(clippy::too_many_arguments)]
pub fn select_trigger(
    app: &App,
    tk: &Tk,
    layer: &mut Vec<El>,
    key: &'static str,
    label_text: &str,
    current: &str,
    options: Vec<Opt>,
    choose: impl Fn(&mut App, &str) + Clone + 'static,
) -> El {
    let open = app.onboarding.select.as_deref() == Some(key);
    let shown = options.iter().find(|o| o.value == current).cloned();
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
    let trigger = frame(tk, row())
        .key(key.to_owned())
        .w_full()
        .h(tk.r(2.25))
        .px(tk.r(0.75))
        .gap(tk.r(0.5))
        .center_y()
        .justify_between()
        .border_layout()
        .role("combobox")
        .label(label_text.to_owned())
        .a11y_value(value_text)
        .focusable(true)
        .child(value)
        .child(ic(&I::CHEVRON_DOWN, tk.r(0.875), tk.muted_fg));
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
    trigger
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
    let b = crate::settings::controls::checkbox(tk, key, on, label_text, toggle).mt(tk.r(0.125));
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

/// One radio row, with optional settings below the selected choice.
pub struct Choice {
    pub key: &'static str,
    pub active: bool,
    pub title: String,
    pub description: String,
    pub on_press: fn(&mut App),
}

/// Group related choices on one surface. Dividers are inset to the rows.
pub fn choices(tk: &Tk, label: String, rows: impl IntoIterator<Item = El>) -> El {
    let mut list = crate::ui::surface(tk)
        .w_full()
        .padding(tk.r(0.375))
        .role("radiogroup")
        .label(label);
    for (n, item) in rows.into_iter().enumerate() {
        if n > 0 {
            list = list.child(
                row()
                    .w_full()
                    .px(tk.r(0.875))
                    .child(el().w_full().h(1.).fill(tk.fg.alpha(0.08)).a11y_hidden()),
            );
        }
        list = list.child(item);
    }
    list
}

pub fn choice(tk: &Tk, group: &str, c: Choice, children: Vec<El>) -> El {
    let i = ink(tk);
    let selected = tk.primary;
    let mut radio = row()
        .size(tk.r(1.), tk.r(1.))
        .mt(tk.r(0.125))
        .center()
        .radius(tk.r(0.5))
        .border(1., tk.fg.alpha(0.46))
        .a11y_hidden();
    if c.active {
        radio = radio.fill(selected).border(1., selected).child(
            el().key(format!("{}-dot", c.key))
                .transition(motion::arrive())
                .size(tk.r(0.375), tk.r(0.375))
                .radius(tk.r(0.1875))
                .fill(tk.primary_fg),
        );
    }
    let mut head = row()
        .w_full()
        .flex_wrap()
        .gaps(tk.r(0.25), tk.r(0.75))
        .justify_between()
        .center_y()
        .child(
            text(c.title.clone())
                .font(tk.tsm(500.0))
                .color(i.ink)
                .wrap(),
        );
    if c.key == "onb-sync-custom" && !c.active {
        head = head.child(badge(tk, &t("onboarding:connections.recommended")));
    }
    let body = col().grow(1.0).min_w(0.0).child(head).child(
        text(c.description.clone())
            .font(tk.txs(400.0).lh(tk.r(1.125)))
            .color(i.ink3)
            .wrap()
            .mt(tk.r(0.25)),
    );
    let button = row()
        .key(c.key)
        .w_full()
        .px(tk.r(0.875))
        .py(tk.r(0.5))
        .gap(tk.r(0.75))
        .items_start()
        .radius(tk.r(0.875))
        .role("radio")
        .label(c.title)
        .description(c.description)
        .checked(c.active)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .focus_ring(2., -2., tk.ring)
        .hover(tk.row_hover)
        .on_press(c.on_press)
        .child(radio)
        .child(body);
    // The radio reports the new value immediately. Only the soft fill
    // travels, so it never carries the old choice or its fields with it.
    let button = motion::lit(button, group, c.active, tk.fg.alpha(0.055), tk.r(0.875));
    let mut card = col().key(format!("{}-card", c.key)).w_full().child(button);
    if c.active && !children.is_empty() {
        card = card.child(
            col()
                .key(format!("{}-details", c.key))
                .transition(motion::disclose())
                .w_full()
                .gap(tk.r(1.))
                .pl(tk.r(2.625))
                .pr(tk.r(0.875))
                .pt(tk.r(0.25))
                .pb(tk.r(0.75))
                .children(children),
        );
    }
    card
}

/// `OnboardingStepPage`: the title, an optional lead, then the step's content.
pub fn step_page(tk: &Tk, title: &str, lead: Option<String>, content: El) -> El {
    let i = ink(tk);
    let mut head = col().key("onb-title").w_full().items_center().child(
        text(title.to_owned())
            .font(
                TextStyle::new(tk.r(1.75), 600.0)
                    .lh(tk.r(2.25))
                    .tracking(-tk.r(1.75) * 0.025),
            )
            .color(i.ink)
            .align(rune::Align::Center)
            .role("heading")
            .level(1)
            .wrap(),
    );
    if let Some(l) = lead {
        head = head.child(
            text(l)
                .align(rune::Align::Center)
                .font(tk.tsm(400.0).lh(tk.r(1.25)))
                .color(tk.muted_fg)
                .wrap()
                .mt(tk.r(0.5)),
        );
    }
    col().w_full().gap(tk.r(1.25)).child(head).child(content)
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

/// Align actions with the form edges. Reserve a line for changing hints.
pub fn step_actions(
    tk: &Tk,
    ui: &super::Ui,
    enabled: bool,
    text_label: &str,
    note: &str,
    back_label: &str,
    override_action: Option<(El, String)>,
) -> El {
    let busy = ui.submitting;
    let mut actions = row()
        .w_full()
        .px(tk.r(1.))
        .justify_between()
        .gap(tk.r(0.75))
        .center_y();
    let back = button(
        tk,
        "onb-back",
        Variant::Ghost,
        Size::Sm,
        Some(&I::ARROW_LEFT),
        back_label,
        !busy,
    );
    actions = actions.child(if busy {
        back
    } else {
        back.on_press(super::go_back)
    });
    let mut primary = if busy {
        button_busy(
            tk,
            "onb-continue",
            Variant::Default,
            Size::Lg,
            true,
            None,
            text_label,
            enabled,
        )
    } else if ui.creating_plaintext() {
        // This action must be deliberately activated, never the default on Return.
        button(
            tk,
            "onb-create-plaintext",
            Variant::Destructive,
            Size::Lg,
            None,
            text_label,
            enabled,
        )
    } else {
        button_trailing(
            tk,
            "onb-continue",
            Variant::Default,
            Size::Lg,
            None,
            text_label,
            &I::ARROW_RIGHT,
            enabled,
        )
        .default_button()
    };
    if enabled {
        primary = primary.on_press(super::submit);
    }
    let (primary, note) = override_action.unwrap_or_else(|| (primary, note.to_owned()));
    actions = actions.child(primary);
    col()
        .w_full()
        .items_center()
        .gap(tk.r(0.625))
        .py(tk.r(0.5))
        .child(actions)
        .child(
            text(note)
                .font(tk.txs(400.).lh(tk.r(1.125)))
                .color(tk.muted_fg)
                .align(rune::Align::Center)
                .role("status")
                .min_h(tk.r(1.125))
                .wrap(),
        )
}

/// A single moving underline names the current step. Earlier labels are
/// buttons, with a summary of the saved choice on hover and for screen readers.
pub fn progress(tk: &Tk, ui: &super::Ui, width: f32) -> El {
    let compact = width < tk.r(32.);
    let mut track = row()
        .center_y()
        .gap(tk.r(0.375))
        .role("navigation")
        .label(t("onboarding:stepper.ariaLabel"));
    for (n, key) in super::STEPS.iter().enumerate() {
        let active = ui.step == n;
        let done = ui.step > n;
        let jump = done && !ui.submitting;
        let label = t(&format!("onboarding:steps.{key}"));
        let name = match super::model::step_summary(n, &ui.form).filter(|_| done) {
            Some(s) => format!("{label} · {s}"),
            None => label.clone(),
        };
        let mut item = col()
            .key(format!("onb-step-{n}"))
            .items_center()
            .px(tk.r(0.75))
            .radius(tk.r(0.5))
            .role("button")
            .label(name.clone())
            .position_in_set(n + 1, super::STEPS.len())
            .focusable(jump)
            .disabled(!jump)
            .child(
                row().h(tk.r(2.25)).center().child(
                    text(if compact { (n + 1).to_string() } else { label })
                        .font(tk.tsm(if active { 600. } else { 450. }))
                        .color(if active { tk.fg } else { tk.muted_fg }),
                ),
            );
        let line = el().w(tk.r(1.5)).h(2.).radius(1.).a11y_hidden();
        if active {
            item = item.current(rune::Current::Step).child(
                line.key("onb-underline")
                    .fill(crate::art::orange())
                    .matched("onb-current")
                    .matched_in_place()
                    .matched_motion(motion::GLIDE)
                    .animated_changes(),
            );
        } else {
            item = item.child(line);
        }
        if jump {
            item = motion::give(item)
                .help(name)
                .hover(tk.row_hover)
                .cursor(rune::Cursor::Pointer)
                .on_press(move |a: &mut App| super::jump(a, n));
        }
        track = track.child(item);
    }
    track
}

/// The error banner (`role="alert"`, destructive tint).
pub fn error_banner(tk: &Tk, msg: &str) -> El {
    col()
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
