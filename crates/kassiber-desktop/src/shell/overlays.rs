//! Shell overlays: the lock screen, toasts, the book-refresh sync card, the route progress
//! line and the docked side panel.

use rune::{Color, El, TextEdit, TextStyle, col, el, row, text};
use rune_kit::TextInput;
use serde_json::Value;

use super::glass;
use crate::app::{App, ToastTone};
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::txdetail::widgets::{field, form_kit};
use crate::ui::button::{self, Size, Variant};
use crate::ui::{ic, motion};

pub(crate) mod sets;

/// The lock screen's state (LockScreen.tsx); reset by every lock and unlock.
pub struct LockUi {
    pub sets: sets::Catalog,
    pub passphrase: TextEdit,
    // The local first step proves nothing. Only the combined submit can
    // unlock. Going back, sleeping or switching books drops this draft.
    pub factor_pass: Option<zeroize::Zeroizing<String>>,
    pub factor_options: bool,
    pub security_key: bool,
    pub key_interrupted: bool,
    pub rotating: bool,
    pub previous: bool,
    pub recovery: bool,
    pub factor: TextEdit,
    pub revealed: bool,
    pub error: Option<String>,
    pub submitting: bool,
    retry_until: f64,
    pub retry_seconds: u64,
    /// Unlock attempts on this screen.
    pub attempt: u32,
    /// A book whose opening asked for its passphrase (`pendingProjectUnlock`): the unlock opens
    /// it with `ui.projects.select`.
    pub pending_project: Option<Value>,
    /// A Touch ID unlock runs (the macOS sheet, then the daemon): `touchIdSubmitting`.
    pub touch_submitting: bool,
    /// "Use Touch ID next time" as the user set it (None: its default).
    pub enroll_touch_id: Option<bool>,
    /// The user chose the passphrase although Touch ID is offered ("Use passphrase instead",
    /// or a key typed while the Touch ID button showed).
    pub use_passphrase: bool,
    /// Caps Lock as the last key typed into the passphrase saw it.
    pub caps_lock: bool,
}

impl Default for LockUi {
    fn default() -> Self {
        let mut passphrase = TextEdit::new("");
        passphrase.focused = true;
        LockUi {
            sets: Default::default(),
            passphrase,
            factor_pass: None,
            factor_options: false,
            security_key: false,
            key_interrupted: false,
            rotating: false,
            previous: false,
            recovery: false,
            factor: TextEdit::new(""),
            revealed: false,
            error: None,
            submitting: false,
            retry_until: 0.0,
            retry_seconds: 0,
            attempt: 0,
            pending_project: None,
            touch_submitting: false,
            enroll_touch_id: None,
            use_passphrase: false,
            caps_lock: false,
        }
    }
}

impl LockUi {
    pub fn set_protection(&mut self, status: &Value) {
        if self.factor_pass.is_some() {
            // A late protection refresh must never reinterpret the draft as
            // a passphrase-only attempt or as a different device choice.
            self.reset_credentials();
        }
        self.security_key = status["security_key"] == true;
        self.rotating = self.security_key && status["security_key_rotating"] == true;
        self.previous = false;
        self.key_interrupted = status["security_key_pending"] == true;
    }

    pub fn interrupted_change(&mut self, change: &str) {
        self.security_key = !matches!(change, "enable" | "disable");
        self.key_interrupted = !self.security_key;
        self.rotating = false;
        self.previous = false;
        self.error = Some(t(match change {
            "enable" => "settings:fido.interruptedEnable",
            "disable" => "settings:fido.interruptedDisable",
            "add" => "settings:fido.interruptedAdd",
            _ => "settings:fido.interruptedRotation",
        }));
    }

    pub fn begin_factor(&mut self) {
        self.factor_pass = Some(zeroize::Zeroizing::new(std::mem::take(
            &mut self.passphrase.text,
        )));
        self.passphrase = TextEdit::new("");
        self.revealed = false;
        self.choose_factor(self.recovery, self.previous);
    }

    fn choose_factor(&mut self, recovery: bool, previous: bool) {
        self.clear_factor();
        self.recovery = recovery;
        self.previous = self.rotating && previous && !recovery;
        self.factor_options = false;
        self.factor.focused = recovery || !cfg!(windows);
        self.error = None;
    }

    pub fn reset_credentials(&mut self) {
        use zeroize::Zeroize;
        self.clear_factor();
        self.factor_pass = None;
        self.factor_options = false;
        self.passphrase.text.zeroize();
        self.passphrase = TextEdit::new("");
        self.passphrase.focused = true;
        self.revealed = false;
        self.previous = false;
        self.recovery = false;
        if self.key_interrupted {
            self.security_key = false;
        }
    }

    fn back(&mut self) {
        if self.factor_options {
            self.choose_factor(self.recovery, self.previous);
        } else {
            self.reset_credentials();
            self.error = None;
        }
    }

    pub fn clear_factor(&mut self) {
        use zeroize::Zeroize;
        self.factor.text.zeroize();
        self.factor = TextEdit::new("");
    }

    // The daemon enforces the delay per database. This local display is reset on set change.
    pub fn wait_before_retry(&mut self, now: f64, seconds: u64) {
        self.retry_until = now + seconds as f64;
        self.retry_seconds = seconds;
    }

    pub fn poll_retry(&mut self, now: f64, tx: &mut rune::Tx) -> bool {
        if self.retry_seconds == 0 {
            return false;
        }
        let remaining = (self.retry_until - now).max(0.0);
        let seconds = remaining.ceil() as u64;
        if seconds > 0 {
            let next_tick = remaining - (seconds - 1) as f64;
            tx.wake_after(std::time::Duration::from_secs_f64(next_tick.max(0.01)));
        }
        std::mem::replace(&mut self.retry_seconds, seconds) != seconds
    }
}

/// The lock wordmark's points per pixel above the card. The sunrise draws the
/// wordmark at the same size where it stood (`crate::art::sunrise_overlay`).
pub const LOCK_MARK_CELL: f32 = 2.5;

/// Whether the lock screen leads with the Touch ID button: a passphrase saved for Touch ID
/// can be used, and the user has not switched to typing it (a running Touch ID unlock always
/// shows on the button).
pub fn touch_first(app: &App) -> bool {
    app.lock.touch_submitting || (crate::secrets::can_use(app) && !app.lock.use_passphrase)
}

/// Keys on the lock screen outside the passphrase field: Escape closes the alpha popover, and
/// text typed while the Touch ID button leads switches to the passphrase, starting it with that
/// text.
pub fn on_lock_key(app: &mut App, ev: &rune::KeyEvent, tx: &mut rune::Tx) -> bool {
    if app.lock.sets.open {
        return false;
    }
    // The title bar's alpha popover closes with Escape here too.
    if ev.key == rune::Key::Escape && app.shell.popup.is_some() {
        app.shell.popup = None;
        return true;
    }
    if ev.key == rune::Key::Escape && app.lock.factor_pass.is_some() && !app.lock.submitting {
        app.lock.back();
        return true;
    }
    let rune::Key::Text(s) = &ev.key else {
        return false;
    };
    if ev.is_command_chord()
        || !touch_first(app)
        || app.lock.touch_submitting
        || app.lock.submitting
    {
        return false;
    }
    app.lock.use_passphrase = true;
    app.lock.error = None;
    app.lock.revealed = false;
    app.lock.passphrase = TextEdit::new(s);
    app.lock.passphrase.focused = true;
    // The field's own key preview is not there yet for this first letter.
    app.lock.caps_lock = tx.key_modifier_state().caps_lock();
    true
}

/// Lock Kassiber (`lockApp`): `daemon.lock` closes the database handle, every cached read and
/// screen goes, and the lock screen covers the shell. The title bar, ⌘L, the search palette,
/// the idle timer and "lock when the window closes" all land here.
pub fn lock(app: &mut App) {
    if app.locked {
        return;
    }
    app.lock_session(true);
}

/// The lock screen's submit: the passphrase (or, for a plaintext book, nothing) to the daemon.
/// When the unlock should also save it for Touch ID, the passphrase is kept until it succeeds.
pub fn unlock(app: &mut App) {
    if app.lock.touch_submitting || app.lock.retry_seconds > 0 {
        return;
    }
    crate::secrets::before_passphrase_unlock(app);
    app.submit_unlock();
}

/// "Open other books" (`resetLocalUiSession`): forget this session and go to `/`, where the
/// Welcome screen picks a book; the books themselves are untouched.
pub fn open_other_books(app: &mut App) {
    if app.lock.submitting {
        return;
    }
    crate::onboarding::reset_local_session(app);
}

fn ink2(tk: &Tk) -> Color {
    rune::color::hex(if tk.dark { "#c7c7c9" } else { "#3f3f46" }).expect("hex")
}

/// The lock screen inside the page panel, which the shell already draws full width with the
/// sidebar gone, over the dawn light's night side (`crate::art`). The animated wordmark sits
/// above a glass card with the public catalog label, encryption state and a way in. With a
/// passphrase saved for Touch ID that is the Touch ID button ("Use passphrase instead" under
/// it); otherwise the passphrase field and the Unlock button (or "Open books" for a plaintext
/// book). One reserved line carries the refusal or the Caps Lock note, then the Touch ID notes.
/// The ways out sit in the card's tray, the version at the panel's foot; the alpha chip is in
/// the title bar.
pub fn lock_screen(app: &App, tk: &Tk, layer: &mut Vec<El>, panel_h: f32) -> El {
    // Scale the form with larger accessibility text so a long translated
    // action still fits beside Back on compact desktop windows.
    let card_w = tk.r(25.).clamp(400., 480.);
    let form_w = card_w - 80.;
    let required = app.passphrase_required();
    let l = &app.lock;
    let busy = l.submitting || l.touch_submitting;
    let touch = required && touch_first(app);
    let second = l.factor_pass.is_some();
    let compact = (l.security_key || l.recovery || l.key_interrupted) && panel_h < tk.r(46.);
    let field_gap = tk.r(if compact { 0.375 } else { 0.75 });

    let mut form = col()
        .key("sh-lock-form")
        .w(form_w)
        .items_center()
        .gap(field_gap);
    // The way in, the reserved line and the other way in (with Touch ID leading, its way out
    // comes before the line), then the Touch ID notes.
    let blocked = busy || l.retry_seconds > 0;
    form = form.child(if touch {
        touch_button(tk, l.touch_submitting, blocked)
    } else if required && l.factor_options {
        let mut choices = col().w_full().gap(field_gap);
        for (recovery, previous, label) in [
            (false, false, "settings:fido.proposed"),
            (false, true, "settings:fido.previous"),
            (true, false, "settings:fido.useRecovery"),
        ] {
            if recovery == l.recovery && previous == l.previous {
                continue;
            }
            choices = choices.child(
                button::button(
                    tk,
                    format!("sh-lock-method-{recovery}-{previous}"),
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t(label),
                    !busy,
                )
                .w_full()
                .on_press(move |a: &mut App| a.lock.choose_factor(recovery, previous)),
            );
        }
        choices
    } else if required {
        let mut fields = col().w_full().gap(field_gap);
        if !second {
            fields = fields.child(passphrase_field(app, tk, busy));
        } else if cfg!(windows) && !l.recovery {
            fields = fields.child(crate::settings::controls::muted(
                tk,
                t("settings:fido.windowsPrompt"),
            ));
        } else {
            let label = t(if l.recovery {
                "settings:fido.recovery"
            } else {
                "settings:fido.pin"
            });
            let input = TextInput::new(&l.factor)
                .leading_icon(&I::KEY_ROUND)
                .leading_icon_size(tk.r(1.0))
                .label(label.clone())
                .placeholder(label)
                .height(tk.r(2.75))
                .width(None)
                .text_style(tk.tsm(400.0))
                .secure()
                .disabled(busy)
                .on_edit(|a: &mut App| &mut a.lock.factor)
                .on_submit(|a: &mut App, _tx: &mut rune::Tx| unlock(a))
                .build(&form_kit(tk))
                .key("sh-lock-factor");
            fields = fields.child(field(tk, input).w_full());
        }
        let action = if !second && (l.security_key || l.recovery) {
            "common:actions.continue"
        } else {
            "chrome:lock.unlock"
        };
        fields = fields.child(unlock_button(tk, l, &t(action), blocked).on_press(unlock));
        // A missing registration or an interrupted enable/disable can still
        // require a deliberate choice on the passphrase step.
        if !second && (l.key_interrupted || (!l.security_key && (l.recovery || l.error.is_some())))
        {
            let (label, key, recovery) =
                crate::app::next_factor(l.security_key, l.recovery, l.key_interrupted);
            fields = fields.child(
                button::button(
                    tk,
                    "sh-lock-recovery",
                    Variant::Link,
                    Size::Sm,
                    None,
                    &t(label),
                    !busy,
                )
                .on_press(move |a: &mut App| {
                    a.lock.security_key = key;
                    a.lock.recovery = recovery;
                    a.lock.clear_factor();
                    a.lock.error = None;
                }),
            );
        }
        fields
    } else {
        unlock_button(tk, l, &t("chrome:lock.openBooks"), blocked)
            .autofocus()
            .on_press(unlock)
    });
    if !touch && (!second || l.error.is_some() || l.retry_seconds > 0) {
        form = form.child(status_line(app, tk, form_w, touch));
    }
    if touch {
        form = form.child(
            button::button(
                tk,
                "sh-lock-use-passphrase",
                Variant::Link,
                Size::Sm,
                None,
                &t("chrome:lock.usePassphrase"),
                !busy,
            )
            .on_press(|a: &mut App| {
                a.lock.use_passphrase = true;
                a.lock.error = None;
                a.lock.passphrase.focused = true;
            }),
        );
        // Under the way out of Touch ID: nothing appears between the button and that link.
        form = form.child(status_line(app, tk, form_w, touch));
    } else {
        if crate::secrets::can_use(app) {
            // Switched to the passphrase: the way back to Touch ID.
            form = form.child(
                button::button(
                    tk,
                    "sh-lock-use-touch",
                    Variant::Link,
                    Size::Sm,
                    Some(&I::FINGERPRINT),
                    &t("chrome:lock.useTouchIdInstead"),
                    !busy,
                )
                .on_press(|a: &mut App| {
                    // Back to Touch ID: the draft goes and the next one starts masked.
                    a.lock.use_passphrase = false;
                    a.lock.error = None;
                    a.lock.revealed = false;
                    a.lock.passphrase = TextEdit::new("");
                }),
            );
        }
        if !l.security_key && !l.recovery {
            form = touch_id_notes(app, tk, form);
        }
    }

    let word = super::wordmark::animated(
        app,
        super::wordmark::Site::Lock,
        LOCK_MARK_CELL,
        tk.fg,
        false,
    );
    // Where the wordmark stands: the sunrise draws it there once the books open.
    let word = el()
        .on_layout(|s: &mut App, r: [f32; 4]| s.dawn.mark = Some(r))
        .child(word);
    // Keep private workspace and profile names off the lock screen.
    let name = book_name(app);
    let heading = if second {
        t(if l.factor_options {
            "settings:fido.otherOptions"
        } else if l.recovery {
            "settings:fido.codeTitle"
        } else if l.previous {
            "settings:fido.previousTitle"
        } else if l.rotating {
            "settings:fido.newTitle"
        } else {
            "settings:fido.title"
        })
    } else {
        name.unwrap_or_else(|| {
            t(if l.security_key || l.recovery {
                "settings:fido.unlockTitle"
            } else {
                "chrome:lock.title"
            })
        })
    };
    let title = text(heading)
        .font(
            TextStyle::new(tk.r(1.5), 600.0)
                .lh(tk.r(2.0))
                .tracking(-tk.r(1.5) * 0.02),
        )
        .color(tk.fg)
        .role("heading")
        .level(1)
        .wrap_anywhere()
        .max_w(form_w)
        .align(rune::Align::Center);
    let title = if second {
        title
    } else {
        sets::selector(app, tk, layer, title)
    };
    let identity = col()
        .key("sh-lock-identity")
        .w_full()
        .items_center()
        .child(title);
    // The card's tray: the ways out, in a quieter band attached under the form.
    let tray = row()
        .key("sh-lock-tray")
        .w_full()
        .flex_wrap()
        .gaps(tk.r(0.25), tk.r(0.75))
        .center_y()
        .justify_between()
        .px(tk.r(1.25))
        .py(tk.r(0.5))
        .fill(tk.fg.alpha(if tk.dark { 0.03 } else { 0.025 }))
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border.alpha(tk.border.a * 0.7))
        .border_layout();
    let tray = if second {
        let mut tray = tray.child(
            button::button(
                tk,
                "sh-lock-back",
                Variant::Link,
                Size::Sm,
                Some(&I::ARROW_LEFT),
                &t("common:actions.back"),
                !busy,
            )
            .on_press(|a: &mut App| a.lock.back()),
        );
        if !l.factor_options {
            let label = if l.rotating {
                "settings:fido.otherOptions"
            } else if l.recovery {
                "settings:fido.useKey"
            } else {
                "settings:fido.switchCode"
            };
            if l.security_key {
                tray = tray.child(
                    button::button(
                        tk,
                        "sh-lock-options",
                        Variant::Link,
                        Size::Sm,
                        None,
                        &t(label),
                        !busy,
                    )
                    .on_press(|a: &mut App| {
                        let l = &mut a.lock;
                        if l.rotating {
                            l.clear_factor();
                            l.factor_options = true;
                            l.error = None;
                        } else {
                            l.choose_factor(!l.recovery, false);
                        }
                    }),
                );
            }
        }
        tray
    } else {
        let other_label = "chrome:lock.openOtherBooks";
        let other_label = if l.sets.available() {
            "chrome:importRoot.backToSetup"
        } else {
            other_label
        };
        let other = button::button(
            tk,
            "sh-lock-other",
            Variant::Link,
            Size::Sm,
            Some(&I::ARROW_LEFT),
            &t(other_label),
            !l.submitting,
        )
        .on_press(open_other_books);
        let other = if l.submitting {
            other.opacity(0.5)
        } else {
            other
        };
        // The demo book opens from here too (a separate local copy; Leave demo comes back to this
        // lock screen's books).
        let demo = crate::demo::chooser(app, tk, layer, l.submitting, true);
        tray.child(other).child(demo)
    };

    let card = crate::art::glass(
        tk,
        col().key("sh-lock-card").w(card_w).radius(tk.r(1.0)),
        "#101010",
        0.74,
    )
    .clip_rounded(tk.r(1.0))
    .child(
        col()
            .w_full()
            .items_center()
            .px((card_w - form_w) / 2.0)
            .pt(tk.r(if compact { 1. } else { 2. }))
            .pb(tk.r(0.75))
            .gap(tk.r(if compact { 0.75 } else { 1.75 }))
            .child(identity)
            .child(form),
    )
    .child(tray);

    // Centre the pair together and keep the sky quiet behind both elements.
    let content = col()
        .items_center()
        .gap(if compact {
            tk.r(0.75)
        } else {
            tk.r(1.75).clamp(24., 32.)
        })
        .on_layout(|s: &mut App, r: [f32; 4]| s.dawn.content = Some(r))
        .child(word)
        .child(card);
    let mut page = col()
        .key("sh-lock-screen")
        .w_full()
        .h(panel_h)
        .px(tk.r(1.5))
        .items_center()
        .child(el().grow(1.).min_h(tk.r(if compact { 0.5 } else { 1.5 })))
        .child(content)
        .child(el().grow(1.).min_h(tk.r(if compact { 0.5 } else { 1.5 })));
    if let Some(v) = version_label(app) {
        page = page.child(
            text(v)
                .key("sh-lock-version")
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .pb(tk.r(1.0)),
        );
    }
    page
}

/// "Kassiber v1.0.0-alpha.6" under the lock (the sidebar's version line, without the update
/// check); None until the daemon said its version.
fn version_label(app: &App) -> Option<String> {
    let v = app.daemon_ready.as_ref()?["version"].as_str()?;
    Some(tr("chrome:shell.version.releaseLabel", &[("version", v)]))
}

/// The full-width primary button that unlocks (or opens a plaintext book), its glyph a spinner
/// while the unlock runs.
fn unlock_button(tk: &Tk, lock: &LockUi, label: &str, busy: bool) -> El {
    let b = if lock.submitting {
        button::button_busy(
            tk,
            "sh-lock-open",
            Variant::Default,
            Size::Lg,
            true,
            None,
            &t(if cfg!(windows) && lock.security_key && !lock.recovery {
                "settings:fido.windowsWait"
            } else if lock.security_key && !lock.recovery {
                "settings:fido.wait"
            } else {
                "chrome:lock.unlocking"
            }),
            // Busy, not greyed out; a second press is ignored (`App::submit_unlock`).
            true,
        )
    } else {
        button::button_trailing(
            tk,
            "sh-lock-open",
            Variant::Default,
            Size::Lg,
            None,
            label,
            &I::ARROW_RIGHT,
            !busy,
        )
    };
    b.w_full().default_button()
}

/// "Unlock with Touch ID": the lock's one way in while a passphrase is saved for it. While the
/// macOS sheet is up it says so, with a spinner; a cancelled sheet leaves it ready again.
fn touch_button(tk: &Tk, waiting: bool, busy: bool) -> El {
    let b = if waiting {
        button::button_busy(
            tk,
            "sh-lock-touch",
            Variant::Default,
            Size::Lg,
            true,
            None,
            &t("chrome:lock.waitingForTouchId"),
            // Busy, not greyed out: nothing to press while the macOS sheet is up.
            true,
        )
    } else {
        button::button(
            tk,
            "sh-lock-touch",
            Variant::Default,
            Size::Lg,
            Some(&I::FINGERPRINT),
            &t("chrome:lock.unlockWithTouchId"),
            !busy,
        )
        .autofocus()
        .on_press(crate::secrets::start_touch_unlock)
    };
    b.w_full().default_button()
}

/// The passphrase field: the lock glyph, the passphrase, and only the reveal toggle inside.
/// Each key it takes notes Caps Lock for the line under the button.
fn passphrase_field(app: &App, tk: &Tk, busy: bool) -> El {
    let l = &app.lock;
    let show = t("common:passphraseReveal.show");
    let reveal = crate::ui::icon_button(
        tk,
        "sh-lock-reveal",
        if l.revealed { &I::EYE_OFF } else { &I::EYE },
        &show,
    )
    .help(t(if l.revealed {
        "common:passphraseReveal.hide"
    } else {
        "common:passphraseReveal.show"
    }))
    .checked(l.revealed)
    .focusable(!busy)
    .disabled(busy)
    .on_press(|a: &mut App| a.lock.revealed = !a.lock.revealed);
    let trailing = row().center_y().pr(tk.r(0.375)).child(reveal);
    let mut k = form_kit(tk);
    k.c.text_faint = tk.muted_fg;
    let mut input = TextInput::new(&l.passphrase)
        .label(t("chrome:lock.passphrase"))
        .placeholder(t("chrome:lock.passphrase"))
        .height(tk.r(2.75))
        .width(None)
        .text_style(tk.tsm(400.0))
        .leading_icon(&I::LOCK_KEYHOLE)
        .leading_icon_size(tk.r(1.0))
        .secure()
        .revealed(l.revealed)
        .invalid(l.error.is_some())
        .disabled(busy)
        .trailing(trailing)
        .on_edit(|a: &mut App| &mut a.lock.passphrase)
        // Typing is a choice of the passphrase: a Touch ID status arriving meanwhile keeps the
        // field (and skips the launch prompt) rather than swap the draft away.
        .on_change(|a: &mut App, _tx: &mut rune::Tx| {
            a.lock.error = None;
            if !a.lock.passphrase.text.is_empty() {
                a.lock.use_passphrase = true;
            }
        })
        .on_submit(|a: &mut App, _tx: &mut rune::Tx| unlock(a))
        .build(&k)
        .key("sh-lock-passphrase");
    if busy {
        input = input.opacity(0.5);
    }
    field(tk, input).w_full().on_key_preview(
        |a: &mut App, _ev: &rune::KeyEvent, tx: &mut rune::Tx| {
            a.lock.caps_lock = tx.key_modifier_state().caps_lock();
            false
        },
    )
}

/// One line under the button, reserved so a refusal does not jolt the form: the refusal, else
/// (typing the passphrase) the Caps Lock note.
fn status_line(app: &App, tk: &Tk, width: f32, touch: bool) -> El {
    let l = &app.lock;
    let line = row()
        .w_full()
        .min_h(tk.r(1.25))
        .gap(tk.r(0.375))
        .justify_center();
    let (key, role, glyph, color, words) = match &l.error {
        _ if l.retry_seconds > 0 => (
            "sh-lock-retry",
            "status",
            &I::CLOCK,
            tk.warn.solid,
            tr(
                "chrome:lock.retryIn",
                &[("seconds", &l.retry_seconds.to_string())],
            ),
        ),
        Some(e) => (
            "sh-lock-error",
            "alert",
            &I::CIRCLE_ALERT,
            tk.destructive,
            e.clone(),
        ),
        None if !touch && l.caps_lock && !l.passphrase.text.is_empty() => (
            "sh-lock-caps",
            "status",
            &I::CIRCLE_ALERT,
            tk.warn.solid,
            t("chrome:lock.capsLock"),
        ),
        None if l.rotating => (
            "sh-lock-rotation",
            "status",
            &I::CIRCLE_ALERT,
            tk.warn.solid,
            t("settings:fido.interruptedRotation"),
        ),
        None => return line.key("sh-lock-line"),
    };
    line.key(key)
        .role(role)
        .label(words.clone())
        .child(ic(glyph, tk.r(0.875), color).mt(tk.r(0.125)))
        .child(
            text(words)
                .font(tk.txs(400.0).lh(tk.r(1.25)))
                .color(color)
                .wrap_anywhere()
                .max_w(width - tk.r(1.5)),
        )
}

/// Use only public catalog labels, even on a manual lock after setup.
fn book_name(app: &App) -> Option<String> {
    let name = match &app.lock.pending_project {
        Some(p) => p["name"].as_str().map(str::to_owned),
        None => app
            .onboarding
            .identity
            .as_ref()
            .and_then(|i| i.project_alias.clone()),
    }?;
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// `ImportRootRestoreScreen` (LockScreen.tsx): the imported book this launch should open could
/// not be opened. `LockedFrame` with the wordmark, "Opening local books", the error, and "Back to
/// setup" (`resetLocalUiSession`). Opening itself runs before the first frame here, so the web's
/// indeterminate "opening" bar has no frame to show in.
pub fn import_root_screen(app: &App, tk: &Tk, panel_h: f32) -> El {
    const MARK_CELL: f32 = 4.0;
    const MARK_WIDTH: f32 = 80.0 * MARK_CELL;
    let error = app.onboarding.import_root_error.clone().unwrap_or_default();
    let header = col()
        .items_center()
        .gap(tk.r(0.75))
        .child(
            text(t("chrome:importRoot.title"))
                .font(
                    TextStyle::new(tk.r(1.5), 600.0)
                        .lh(tk.r(1.875))
                        .tracking(-tk.r(1.5) * 0.025),
                )
                .color(tk.fg)
                .role("heading")
                .level(1)
                .wrap()
                .align(rune::Align::Center),
        )
        .child(
            text(t("chrome:importRoot.body"))
                .font(tk.tsm(400.0).lh(tk.r(1.4219)))
                .color(ink2(tk))
                .wrap()
                .align(rune::Align::Center),
        );
    // `LockError`: `flex items-start justify-center gap-1.5 text-xs leading-5 text-destructive`.
    let alert = row()
        .key("sh-import-root-error")
        .w(MARK_WIDTH)
        .gap(tk.r(0.375))
        .justify_center()
        .role("alert")
        .label(error.clone())
        .child(ic(&I::CIRCLE_ALERT, tk.r(0.875), tk.destructive).mt(tk.r(0.125)))
        .child(
            text(error)
                .font(tk.txs(400.0).lh(tk.r(1.25)))
                .color(tk.destructive)
                .wrap_anywhere()
                .max_w(MARK_WIDTH - tk.r(1.5)),
        );
    let center = col()
        .key("sh-import-root-center")
        .w_full()
        .max_w(tk.r(28.0))
        .items_center()
        .gap(tk.r(2.5))
        .py(tk.r(3.0))
        .child(super::wordmark::animated(
            app,
            super::wordmark::Site::Lock,
            MARK_CELL,
            tk.fg,
            false,
        ))
        .child(header)
        .child(alert);
    let back = t("chrome:importRoot.backToSetup");
    let footer = button::button(
        tk,
        "sh-import-root-back",
        Variant::Link,
        Size::Sm,
        Some(&I::ARROW_LEFT),
        &back,
        true,
    )
    .autofocus()
    .on_press(crate::onboarding::reset_local_session);
    col()
        .key("sh-import-root-screen")
        .w_full()
        .h(panel_h)
        .px(tk.r(1.5))
        .items_center()
        .child(el().grow(1.0))
        .child(center)
        .child(el().grow(1.0))
        .child(row().w_full().justify_center().pb(tk.r(1.5)).child(footer))
}

/// Below the line under the button: why Touch ID is not on offer when the user turned it on,
/// and "Use Touch ID next time".
fn touch_id_notes(app: &App, tk: &Tk, mut form: El) -> El {
    if let Some(note) = crate::secrets::lock_note(app) {
        form = form.child(
            text(note)
                .font(tk.txs(400.0).lh(tk.r(1.25)))
                .color(ink2(tk))
                .wrap_anywhere()
                .max_w(320.0)
                .align(rune::Align::Center)
                .key("sh-lock-touch-note"),
        );
    }
    if crate::secrets::can_enroll(app) {
        let title = t("chrome:lock.useTouchIdNextTime");
        let on = crate::secrets::enroll_switch(app);
        let switch = crate::ui::switch(tk, "sh-lock-touch-enroll", on, &title)
            .disabled(app.lock.submitting)
            .focusable(!app.lock.submitting);
        let switch = if app.lock.submitting {
            switch.opacity(0.5)
        } else {
            switch.on_press(move |a: &mut App| a.lock.enroll_touch_id = Some(!on))
        };
        // A plain row under the form (the switch, then what it does), not a card of its own.
        form = form.child(
            row()
                .key("sh-lock-touch-enroll-row")
                .w_full()
                .gap(tk.r(0.75))
                .items_start()
                .child(switch)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(tk.r(0.125))
                        .child(text(title).font(tk.tsm(500.0)).color(tk.fg).wrap_anywhere())
                        .child(
                            text(t("chrome:lock.useTouchIdNextTimeBody"))
                                .font(tk.txs(400.0).lh(tk.r(1.125)))
                                .color(ink2(tk))
                                .wrap(),
                        ),
                ),
        );
    }
    form
}

/// FirstSyncCard's header: the working K (an X once the refresh failed) in a `size-10
/// rounded-lg` primary-tinted tile, beside the `text-sm` title and the `text-xs` body (an
/// alert when it carries the failure).
fn sync_card_header(
    app: &App,
    tk: &Tk,
    failed: bool,
    title: String,
    body: String,
    alert: bool,
) -> El {
    let (tint, icon) = if failed {
        (tk.destructive, super::progress::cell_x(tk.destructive))
    } else {
        (
            tk.primary,
            super::wordmark::working_mark(app, 2.0, tk.primary),
        )
    };
    let tile = row()
        .w(tk.r(2.5))
        .h(tk.r(2.5))
        .center()
        .radius(tk.r(0.5))
        .fill(tint.alpha(tint.a * 0.1))
        .child(icon)
        .a11y_hidden();
    let mut body_el = text(body.clone())
        .font(tk.txs(400.0).lh(tk.r(0.75) * 1.625))
        .color(tk.muted_fg)
        .wrap_anywhere();
    if alert {
        body_el = body_el.role("alert").label(body);
    }
    let words = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(tk.r(0.125))
        .child(
            text(title)
                .font(tk.tsm(600.0))
                .color(tk.fg)
                .role("heading")
                .level(2),
        )
        .child(body_el);
    row()
        .w_full()
        .gap(tk.r(0.75))
        .items_start()
        .child(tile)
        .child(words)
}

/// `splitSyncProgressLabel`: "Wallet: Phase · 200 addresses probed" → the phase part and the
/// numeric detail after the last " · " (only when it has a digit).
pub(crate) fn split_progress_label(label: &str) -> (String, Option<String>) {
    match label.rfind(" · ") {
        Some(i) => {
            let detail = label[i + " · ".len()..].trim();
            if detail.is_empty() || !detail.chars().any(|c| c.is_ascii_digit()) {
                (label.to_owned(), None)
            } else {
                (label[..i].trim().to_owned(), Some(detail.to_owned()))
            }
        }
        None => (label.to_owned(), None),
    }
}

/// The sync card while a book refresh runs or after it failed (FirstSyncCard.tsx), over the
/// page panel only: header, the status line with its percentage, the bar, the phase checklist,
/// and "Continue in background" (or "Close" once it failed).
/// `at`: the page panel's rect when the card goes to the window's overlay layer.
pub fn sync_card(app: &App, tk: &Tk, at: Option<[f32; 4]>) -> El {
    use super::maint::{MILESTONES, active_milestone, phase_label};
    let Some(m) = app.shell.maint.as_ref() else {
        return el();
    };
    let failed = m.failed;
    // A book's very first sync says so (`isFirstSync`); the title is always the progress's own.
    let first = crate::onboarding::is_first_sync(app);
    let body = if failed {
        if m.body.is_empty() {
            t("chrome:firstSync.bodyFailed")
        } else {
            m.body.clone()
        }
    } else {
        t(if first {
            "chrome:firstSync.body"
        } else {
            "chrome:firstSync.bodyRefresh"
        })
    };
    let determinate = m.determinate();
    let value = m.value.unwrap_or(0.0).clamp(0.0, 100.0);
    let status = if m.label.trim().is_empty() {
        if m.body.is_empty() {
            t("chrome:firstSync.preparing")
        } else {
            m.body.clone()
        }
    } else {
        m.label.trim().to_owned()
    };
    let (main, detail) = split_progress_label(&status);
    let amount = if determinate {
        format!("{}%", value.round())
    } else {
        t("chrome:firstSync.working")
    };
    // Only the concise status line is a live region: "<label> — <pct>%".
    let status_row = row()
        .key("sh-sync-status")
        .w_full()
        .h(14.0)
        .gap(tk.r(0.75))
        .center_y()
        .justify_between()
        .role("status")
        .label(format!("{status} — {amount}"))
        .child(
            text(main)
                .font(tk.txs(500.0))
                .color(tk.primary)
                .truncate()
                .grow(1.0)
                .min_w(0.0)
                .help(status.clone()),
        )
        .child(
            row()
                .gap(tk.r(0.5))
                .center_y()
                .children(detail.map(|d| {
                    text(d)
                        .font(tk.txs(500.0).features("'tnum' 1"))
                        .color(tk.muted_fg)
                        .truncate()
                        .max_w(tk.r(14.0))
                }))
                .child(
                    text(amount)
                        .font(tk.txs(500.0).features("'tnum' 1"))
                        .color(tk.muted_fg),
                ),
        );
    // The progress cells over their faint track, as the route seam draws them; a failed refresh
    // fills its share in the destructive colour, still.
    let h = super::progress::HEIGHT;
    let mut bar = el()
        .key("sh-sync-bar")
        .w_full()
        .h(h)
        .clip_rounded(0.0)
        .on_layout(|a: &mut App, r: [f32; 4]| a.shell.progress.card_w = r[2])
        .a11y_hidden();
    let w = app.shell.progress.card_w;
    if failed && w > 0.0 {
        let pct = determinate.then_some(value as f32 / 100.0);
        bar = bar.child(super::progress::failed_cells(tk, w, pct).key("sh-sync-fill"));
    } else if w > 0.0 {
        let pct = super::progress::shown(app);
        bar = bar.child(super::progress::cells(app, tk, w, pct).key("sh-sync-fill"));
    }
    let progress = col()
        .w_full()
        .pt(tk.r(1.0))
        .gap(tk.r(0.375))
        .child(status_row)
        .child(bar);
    // The checklist: done phases struck through, the active one spinning, a failed one an X.
    let active = active_milestone(value / 100.0, determinate);
    let failed_index = if failed {
        MILESTONES
            .iter()
            .position(|p| Some(*p) == m.phase.as_deref().map(super::maint::milestone_phase))
            .unwrap_or(active.min(MILESTONES.len() - 1))
    } else {
        usize::MAX
    };
    let mut list = col()
        .key("sh-sync-milestones")
        .w_full()
        .pt(tk.r(1.0))
        .gap(tk.r(0.5))
        .role("list");
    for (i, phase) in MILESTONES.iter().enumerate() {
        let done = determinate && i < if failed { failed_index } else { active };
        let this_failed = failed && i == failed_index;
        let is_active = !failed && i == active;
        use super::progress::Mark;
        let dot = row()
            .size(tk.r(1.0), tk.r(1.0))
            .center()
            .a11y_hidden()
            .child(super::progress::mark(
                app,
                tk,
                if this_failed {
                    Mark::Failed
                } else if done {
                    Mark::Done
                } else if is_active {
                    Mark::Running
                } else {
                    Mark::Waiting
                },
            ));
        let (style, color) = if this_failed {
            (tk.txs(500.0), tk.destructive)
        } else if done {
            (tk.txs(400.0), tk.muted_fg)
        } else if is_active {
            (tk.txs(500.0), tk.fg)
        } else {
            (tk.txs(400.0), tk.muted_fg.alpha(tk.muted_fg.a * 0.7))
        };
        let mut label = text(phase_label(phase)).font(style).color(color).truncate();
        if done {
            let n = phase_label(phase).len();
            label = label.strike(0, n, Some(tk.muted_fg.alpha(tk.muted_fg.a * 0.4)));
        }
        list = list.child(
            row()
                .key(format!("sh-sync-m{i}"))
                .w_full()
                .gap(tk.r(0.625))
                .center_y()
                .role("listitem")
                .child(dot)
                .child(label),
        );
    }
    let close_label = t(if failed {
        "chrome:firstSync.closeFailure"
    } else {
        "chrome:firstSync.continueInBackground"
    });
    let close = button::button(
        tk,
        "sh-sync-close",
        Variant::Outline,
        Size::Sm,
        None,
        &close_label,
        true,
    )
    .on_press(|s: &mut App| {
        // A failure's card goes for good; a running one only steps back to the line.
        if s.shell.maint.as_ref().is_some_and(|m| m.failed) {
            super::maint::clear(s, super::maint::Job::BookRefresh);
        } else {
            s.shell.sync_card_open = false;
        }
    });
    let footer = col()
        .w_full()
        .mt(tk.r(1.25))
        .pt(tk.r(1.0))
        .gap(tk.r(0.625))
        .items_center()
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border.alpha(tk.border.a * 0.6))
        .border_layout()
        .child(
            text(t(if failed {
                "chrome:firstSync.failedHint"
            } else {
                "chrome:firstSync.keepUsing"
            }))
            .font(tk.txs(400.0).lh(tk.r(0.75) * 1.375))
            .color(tk.muted_fg)
            .wrap()
            .align(rune::Align::Center),
        )
        .child(close);
    // FirstSyncCard's `kb-glass-dialog` surface (the shared dialog glass).
    let card = super::glass_surface(
        tk,
        col()
            .key("sh-sync-card")
            .w_full()
            .max_w(tk.r(42.0))
            .padding(tk.r(1.25))
            .role("dialog")
            .label(m.title.clone())
            .child(sync_card_header(
                app,
                tk,
                failed,
                m.title.clone(),
                body,
                failed && !m.body.is_empty(),
            ))
            .child(progress)
            .child(list)
            .child(footer),
    );
    // The wash and the card fade in side by side under a wrapper that lands at once, so the
    // card's blur sees the page from the first frame (see `super::layer_root`).
    let frame = col().key("sh-sync-layer");
    let frame = match at {
        Some([x, y, w, h]) => frame.absolute(x, y).size(w, h).clip_rounded(tk.r(1.0)),
        None => frame.absolute(0.0, 0.0).w_full().h_full(),
    };
    super::layer_root(
        frame
            .items_center()
            .pt(tk.r(4.0))
            .px(tk.r(1.0))
            .child(
                el().key("sh-sync-wash")
                    .absolute(0.0, 0.0)
                    .w_full()
                    .h_full()
                    .fill(tk.glass_backdrop)
                    .a11y_hidden(),
            )
            .child(card),
    )
}

// The daemon prepares the file and its check code in one request. A preview
// has a separate kind. Derive progress from outstanding writes so errors,
// book changes and slow exports all follow the actual lifetime of a write.
fn preparing_export(app: &App) -> bool {
    !app.detail.confirmation_codes.is_empty()
        || app
            .pending
            .values()
            .any(|(_, kind, _)| crate::kinds::is_export(kind))
}

pub fn toasts(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    // The region stays mounted while unlocked, as Radix's toast viewport does, so each glass toast
    // is itself what enters and leaves: its own fade carries its blur both ways.
    if app.locked {
        return;
    }
    let mut stack = col()
        .key("sh-toasts")
        .w(tk.r(20.0))
        .gap(tk.r(0.5))
        .role("region")
        .label(t("chrome:feedback.label"));
    let dismiss = t("chrome:feedback.dismiss");
    for toast in &app.toasts {
        let (glyph, color) = match (toast.glyph, toast.tone) {
            (Some((icon, color)), _) => (icon, color(tk)),
            (None, ToastTone::Error) => (&I::CIRCLE_ALERT, tk.alert.solid),
            (None, ToastTone::Warning) => (&I::TRIANGLE_ALERT, tk.warn.solid),
            (None, ToastTone::Success) => (&I::CIRCLE_CHECK, tk.good.solid),
            (None, ToastTone::Info) => (&I::INFO, tk.muted_fg),
        };
        let id = toast.id;
        // An error interrupts a screen reader; the other tones wait their turn.
        let live = if toast.tone == ToastTone::Error {
            "alert"
        } else {
            "status"
        };
        let mut texts = col().grow(1.0).min_w(0.0).gap(tk.r(0.125)).child(
            text(toast.title.clone())
                .font(tk.tsm(500.0))
                .color(tk.fg)
                .wrap_anywhere(),
        );
        if let Some(b) = toast.shown_body(&app.prefs) {
            texts = texts.child(
                text(b)
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg)
                    .wrap_anywhere(),
            );
        }
        // `toastopen`: text actions on one line under the body. The announcement (the status
        // region) stays the title and body alone; the actions follow it.
        let acted = !toast.actions.is_empty();
        if acted {
            let links =
                crate::toastopen::links(tk, &toast.actions, |a| crate::toastopen::toast_key(a, id));
            // A filled button gets more room above it than a line of text links.
            let gap = if toast.actions.iter().any(|a| a.look.is_button()) {
                tk.r(0.75)
            } else {
                tk.r(0.375)
            };
            texts = col()
                .grow(1.0)
                .min_w(0.0)
                .gap(gap)
                .child(texts.w_full().role(live))
                .child(links);
        }
        let mut r = row()
            .key(format!("sh-toast{id}"))
            .w_full()
            .padding(tk.r(0.75))
            .gap(tk.r(0.5))
            .items_start()
            .child(if glyph.name == I::CIRCLE_CHECK.name {
                motion::check_circle(tk.r(1.0), color)
            } else {
                ic(glyph, tk.r(1.0), color)
            })
            .child(texts);
        if !acted {
            r = r.role(live);
        } else {
            r = r.on_hover_change(move |s: &mut App, inside: bool, _tx: &mut rune::Tx| {
                if let Some(t) = s.toasts.iter_mut().find(|t| t.id == id) {
                    t.hovered = inside;
                }
            });
        }
        if toast.repeat > 1 {
            r = r.child(
                row()
                    .px(tk.r(0.25))
                    .radius(tk.r(0.25))
                    .fill(tk.muted)
                    .child(
                        text(format!("×{}", toast.repeat))
                            .font(tk.txs(500.0))
                            .color(tk.muted_fg),
                    ),
            );
        }
        r = r.child(
            button::icon_button(
                tk,
                format!("sh-toast-x-{id}"),
                Variant::Ghost,
                tk.r(1.75),
                &I::X,
                tk.r(0.875),
                dismiss.clone(),
            )
            // Pulled into the corner so the 1.75 rem button does not grow a one-line toast.
            .my(-tk.r(0.25))
            .mr(-tk.r(0.25))
            .on_press(move |s: &mut App| s.toasts.retain(|x| x.id != id)),
        );
        stack = stack.child(glass(tk, r).transition(motion::rise(tk)));
    }
    if let Some(proof) = super::proof::card(app, tk) {
        stack = stack.child(glass(tk, proof));
    } else if preparing_export(app) {
        let progress = row()
            .key("sh-export-progress")
            .w_full()
            .padding(tk.r(0.75))
            .gap(tk.r(0.5))
            .center_y()
            .role("status")
            .child(crate::ui::loading(tk.r(1.0), tk.muted_fg))
            .child(
                text(t("chrome:notifications.feedback.preparingExport"))
                    .grow(1.)
                    .min_w(0.)
                    .font(tk.tsm(500.))
                    .color(tk.fg)
                    .wrap(),
            );
        stack = stack.child(glass(tk, progress));
    }
    // The transfers page's note (its undo) keeps its own state on the page and joins the stack.
    if let Some(card) = crate::custody::page::toast_card(app, tk) {
        stack = stack.child(glass(tk, card));
    }
    layer.push(stack.pin(None, None, Some(tk.r(1.0)), Some(tk.r(1.0))));
}

#[cfg(test)]
mod lock_tests {
    use super::*;
    use crate::app::tests::{answer, drop_answers, inject, quiet_app};
    use serde_json::json;

    #[test]
    fn lock_uses_catalog_alias_and_switcher_reloads_private_labels_only_after_unlock() {
        let mut app = quiet_app();
        app.daemon.launch.data_root = Some("chosen".into());
        app.onboarding.identity = Some(crate::onboarding::model::Identity {
            workspace: "Private workspace".into(),
            profile: "Private book".into(),
            encrypted: true,
            ..Default::default()
        });
        assert!(book_name(&app).is_none());
        let id = inject(&mut app, "ui.projects.list", "app.projects");
        answer(
            &mut app,
            &id,
            "ui.projects.list",
            json!({"projects":[
                {"name":"Other", "data_root":"other", "selected":true},
                {"name":"Blue", "data_root":"chosen"}
            ]}),
        );
        app.pump();
        app.lock_session(false);
        assert_eq!(book_name(&app).as_deref(), Some("Blue"));
        assert!(
            app.onboarding
                .identity
                .as_ref()
                .unwrap()
                .workspace
                .is_empty()
        );
        assert!(crate::shell::books::rows(&app).is_empty());
        app.lock.pending_project = Some(json!({"name":"Other"}));
        assert_eq!(book_name(&app).as_deref(), Some("Other"));
        app.lock.pending_project = None;
        let unlock = inject(&mut app, "daemon.unlock", "app.unlock");
        answer(
            &mut app,
            &unlock,
            "daemon.unlock",
            json!({"status":{"database_encrypted":true}}),
        );
        app.pump();
        drop_answers(&mut app);
        assert!(!app.locked);
        let id = app
            .pending
            .iter()
            .find(|(_, (tag, _, _))| *tag == "app.profiles")
            .unwrap()
            .0
            .clone();
        answer(
            &mut app,
            &id,
            "ui.profiles.snapshot",
            json!({
                "activeProfileId":"p", "activeWorkspaceId":"w",
                "workspaces":[{"id":"w","name":"Real group","profiles":[
                    {"id":"p","name":"Real book"},{"id":"q","name":"Second"}
                ]}]
            }),
        );
        app.pump();
        let rows = crate::shell::books::rows(&app);
        assert_eq!(rows.len(), 2);
        assert!(rows[0].active);
        assert_eq!(rows[0].workspace, "Real group");
        assert_eq!(rows[1].name, "Second");
        app.lock_session(false);
        assert!(crate::shell::books::rows(&app).is_empty());
    }
}
