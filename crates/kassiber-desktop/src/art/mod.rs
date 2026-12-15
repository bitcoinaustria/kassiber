//! The dawn light: the website's orange light field behind the lock screen, the unlock, setup
//! and the start page, and nowhere else (never behind the app's numbers, tables or charts).
//! Orange is light, not fill: the screens' glass (`backdrop_blur`) is what it shines through.
//! Pure decoration: nothing drawn here is book data.
//!
//! - **Lock** (the night side): a dark planet limb low in the frame, a thin bright rim, haze and
//!   a few faint stars, dimmed behind the wordmark and the passphrase field. A refused unlock
//!   dims the light for a moment ([`DIM`]).
//! - **Unlock** (the sunrise): once the books open, the sun breaks over the limb behind the
//!   wordmark for [`RISE`] seconds, then the page fades in ([`FADE`]). Finishing setup plays it
//!   too. Under Reduce Motion it is a crossfade ([`CROSSFADE`]).
//! - **Setup**: the limb lower, behind the card's glass, rising a little with each step.
//! - **Start**: the limb as the website's hero.
//!
//! Everything drawn is a pure function of `app.clock` and the moments things started (an unlock,
//! a refusal, a step change). The poll asks for frames, at most [`FRAME`] apart, only while one
//! of those moves on screen; none while the window is hidden (it looks again every
//! `HIDDEN_RECHECK`) and none for a still frame.

pub mod field;

use rune::{Color, El, Shadow, Tx, el};

use crate::app::App;
use crate::theme::Tk;
pub use field::{Hole, Ink, Light};

/// The frame cadence while the light moves: 30 fps.
pub const FRAME: f64 = 1.0 / 30.0;
/// While the window is hidden, how often to look whether it shows again.
const HIDDEN_RECHECK: f64 = 0.25;
/// The sun breaking over the limb.
pub const RISE: f64 = 0.6;
/// Then the page fading in over the light.
pub const FADE: f64 = 0.4;
/// Under Reduce Motion, the lock's light crossfading into the page.
pub const CROSSFADE: f64 = 0.35;
/// A refused unlock: the light dims, then comes back.
pub const DIM: f64 = 0.9;
/// The setup limb easing to a new step's height.
pub const STEP_EASE: f64 = 0.6;

/// The limb's height on the lock screen and where the sunrise lifts it to.
const LOCK_LIFT: f32 = 0.2;
const SUN_LIFT: f32 = 0.36;
/// The setup limb at its first step, and how much each step raises it.
const SETUP_LIFT: f32 = 0.11;
const SETUP_STEP_LIFT: f32 = 0.012;
/// The start page's limb (the website hero sits at 0.24).
const START_LIFT: f32 = 0.2;

/// The light's state (`app.dawn`).
#[derive(Default)]
pub struct State {
    pub field: field::Field,
    /// When the books opened: the sunrise plays from here.
    sunrise: Option<f64>,
    /// When a refusal showed on the lock screen.
    dim: Option<f64>,
    had_error: bool,
    /// The setup limb's ease: (from, to, start), and the step it eases to.
    ease: Option<(f32, f32, f64)>,
    step: Option<usize>,
    /// The lock screen's wordmark and content, in window points, as they last laid out.
    pub mark: Option<[f32; 4]>,
    pub content: Option<[f32; 4]>,
    /// The start page's wordmark, headline and buttons, in window points.
    pub hero: Option<[f32; 4]>,
    /// Scenes: the elapsed time the sunrise or dim is held at, so a snapshot shows that frame.
    pin: Option<f64>,
    /// Scenes: draw as under Reduce Motion.
    force_reduced: bool,
    /// The clock the last moving frame was drawn at, and whether the last poll saw motion.
    drawn: f64,
    moving: bool,
}

/// Reduce Motion as the view last saw it.
fn reduced(app: &App) -> bool {
    app.shell.marks.reduced_motion() || app.dawn.force_reduced
}

fn ease_out(t: f64) -> f32 {
    let t = t.clamp(0.0, 1.0);
    (1.0 - (1.0 - t).powi(3)) as f32
}

fn smooth(t: f64) -> f32 {
    let t = t.clamp(0.0, 1.0);
    (t * t * (3.0 - 2.0 * t)) as f32
}

/// The books just opened (an unlock, or setup's finish): the sunrise plays into the page.
pub fn begin_sunrise(app: &mut App) {
    app.dawn.sunrise = Some(app.clock);
    app.dawn.dim = None;
}

fn elapsed(app: &App, start: Option<f64>, now: f64) -> Option<f64> {
    start.map(|s| app.dawn.pin.unwrap_or(now - s))
}

/// How long the sunrise (or its crossfade) lasts.
fn sunrise_length(app: &App) -> f64 {
    if reduced(app) { CROSSFADE } else { RISE + FADE }
}

// ---- Where the light shows ----------------------------------------------------------------------

fn lock_shows(app: &App) -> bool {
    app.locked && !crate::onboarding::shows(app) && app.onboarding.import_root_error.is_none()
}

fn sunrise_shows(app: &App) -> bool {
    !app.locked && !crate::onboarding::shows(app) && app.dawn.sunrise.is_some()
}

fn setup_step(app: &App) -> Option<usize> {
    let o = &app.onboarding;
    (crate::onboarding::shows(app)
        && o.flow == crate::onboarding::Flow::Setup
        && o.import_selection.is_none())
    .then_some(o.step)
}

/// Whether anything drawn moves now.
fn animates(app: &App, now: f64) -> bool {
    if app.dawn.pin.is_some() {
        return false;
    }
    let reduced = reduced(app);
    let sunrise = sunrise_shows(app)
        && elapsed(app, app.dawn.sunrise, now).is_some_and(|e| e < sunrise_length(app));
    let dim =
        !reduced && lock_shows(app) && elapsed(app, app.dawn.dim, now).is_some_and(|e| e < DIM);
    let ease = !reduced
        && setup_step(app).is_some()
        && app.dawn.ease.is_some_and(|(_, _, at)| now - at < STEP_EASE);
    sunrise || dim || ease
}

/// Every frame: notes refusals, step changes and the sunrise's end, and asks for the next frame
/// while the light moves. True when a frame should be drawn.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let now = app.clock;
    let mut changed = false;
    // A refusal appearing on the lock screen dims the light.
    let refused = lock_shows(app) && app.lock.error.is_some();
    if refused && !app.dawn.had_error && app.dawn.pin.is_none() {
        app.dawn.dim = Some(now);
    }
    app.dawn.had_error = refused;
    // The setup limb follows the step.
    let step = setup_step(app);
    if step != app.dawn.step {
        if let (Some(_), Some(to)) = (app.dawn.step, step) {
            let at = setup_lift(app, now);
            app.dawn.ease = Some((at, step_lift(to), now));
        } else {
            app.dawn.ease = None;
        }
        app.dawn.step = step;
    }
    // The sunrise ends: its overlay goes.
    if app.dawn.pin.is_none()
        && let Some(e) = elapsed(app, app.dawn.sunrise, now)
        && (e >= sunrise_length(app) || app.locked)
    {
        app.dawn.sunrise = None;
        changed = true;
    }
    let moving = animates(app, now);
    if app.dawn.moving && !moving {
        // The frame that lands.
        changed = true;
    }
    app.dawn.moving = moving;
    if let Some(wait) = next_frame(app, now, crate::shell::wordmark::window_hidden) {
        if wait == 0.0 {
            app.dawn.drawn = now;
            changed = true;
            tx.wake_after(std::time::Duration::from_secs_f64(FRAME));
        } else {
            tx.wake_after(std::time::Duration::from_secs_f64(wait));
        }
    }
    changed
}

/// How long until the next frame: None while nothing moves, `HIDDEN_RECHECK` while the window
/// is hidden, 0 when one is due now. `hidden` is asked only while something moves.
fn next_frame(app: &App, now: f64, hidden: impl FnOnce() -> bool) -> Option<f64> {
    if !animates(app, now) {
        return None;
    }
    if hidden() {
        return Some(HIDDEN_RECHECK);
    }
    let due = app.dawn.drawn + FRAME;
    Some(if now + 1e-4 >= due { 0.0 } else { due - now })
}

// ---- The light at each site ---------------------------------------------------------------------

fn ink(tk: &Tk) -> Ink {
    if tk.dark { Ink::Night } else { Ink::Print }
}

/// The light dims to `1 - 0.6` right after a refusal and comes back over the rest of `DIM`.
fn lock_gain(app: &App, now: f64) -> f32 {
    if reduced(app) {
        return 1.0;
    }
    match elapsed(app, app.dawn.dim, now) {
        Some(e) if e < DIM => {
            let env = if e < 0.08 {
                (e / 0.08) as f32
            } else {
                1.0 - smooth((e - 0.08) / (DIM - 0.08))
            };
            1.0 - 0.6 * env
        }
        _ => 1.0,
    }
}

/// A rect in window points as a rect in the panel's (`panel` its window rect).
fn local(r: [f32; 4], panel: [f32; 4]) -> [f32; 4] {
    [r[0] - panel[0], r[1] - panel[1], r[2], r[3]]
}

/// The lock screen's night side; the hole sits on the wordmark and the field.
pub fn lock_light(app: &App, tk: &Tk, w: f32, h: f32) -> Light {
    let (cx, cy) = match app.dawn.content {
        Some(c) if app.shell.panel_rect[2] > 0.0 => {
            let c = local(c, app.shell.panel_rect);
            (c[0] + c[2] / 2.0, c[1] + c[3] / 2.0)
        }
        _ => (w / 2.0, h * 0.42),
    };
    Light {
        gain: lock_gain(app, app.clock),
        hole: Some(Hole {
            x: cx,
            y: cy,
            rx: (w * 0.3).max(300.0),
            ry: (h * 0.24).max(170.0),
        }),
        ..Light::night(LOCK_LIFT, ink(tk))
    }
}

fn step_lift(step: usize) -> f32 {
    SETUP_LIFT + SETUP_STEP_LIFT * step as f32
}

/// The setup limb's height now: the step's, or on its way there.
fn setup_lift(app: &App, now: f64) -> f32 {
    let target = step_lift(app.onboarding.step);
    match app.dawn.ease {
        Some((from, to, at)) if !reduced(app) && app.dawn.pin.is_none() => {
            from + (to - from) * ease_out((now - at) / STEP_EASE)
        }
        _ => target,
    }
}

/// Setup's limb, low behind the card's glass: the hole is the card's column.
pub fn setup_light(app: &App, tk: &Tk, w: f32, h: f32) -> Light {
    Light {
        stars: true,
        // Over the brand and the card's upper part; the card's lower edge lets the rim through
        // its glass as a soft band.
        hole: Some(Hole {
            x: w / 2.0,
            y: h * 0.42,
            rx: (w * 0.3).max(320.0),
            ry: h * 0.5,
        }),
        ..Light::night(setup_lift(app, app.clock), ink(tk))
    }
}

/// Welcome's light over its `w × h` page panel (its top-left at `origin` in the window): the
/// start page's hero or setup's limb; None for the opened-folder panel.
pub fn welcome_light(app: &App, tk: &Tk, w: f32, h: f32, origin: [f32; 2]) -> Option<Light> {
    if setup_step(app).is_some() {
        return Some(setup_light(app, tk, w, h));
    }
    let o = &app.onboarding;
    if !crate::onboarding::shows(app) || o.import_selection.is_some() {
        return None;
    }
    // The hole covers the wordmark, headline and buttons, wherever they laid out.
    let hole = match app.dawn.hero {
        Some(r) => Hole {
            x: r[0] - origin[0] + r[2].min(640.0) / 2.0,
            y: r[1] - origin[1] + r[3] / 2.0,
            rx: (r[2].min(640.0) * 0.75).max(320.0),
            ry: (r[3] * 0.8).max(180.0),
        },
        None => Hole {
            x: w / 2.0,
            y: h / 2.0,
            rx: w * 0.3,
            ry: h * 0.24,
        },
    };
    Some(Light {
        hole: Some(hole),
        ..Light::night(START_LIFT, ink(tk))
    })
}

/// Glass over the light: `base` tinted at `tint` (dark; light mode is white at least 0.72) over
/// a 20 pt backdrop blur, with a hairline, a top highlight and a soft drop shadow. The caller
/// gives the shape (size, radius).
pub fn glass(tk: &Tk, e: El, base: &str, tint: f32) -> El {
    let hex = |s: &str| rune::color::hex(s).expect("hex");
    if tk.dark {
        e.fill(hex(base).alpha(tint))
            .backdrop_blur(20.0)
            .border(1.0, Color::WHITE.alpha(0.10))
            .border_layout()
            .box_shadow(Shadow {
                y: 1.0,
                color: Color::WHITE.alpha(0.08),
                inset: true,
                ..Shadow::default()
            })
            .box_shadow(Shadow {
                y: 20.0,
                blur: 60.0,
                color: Color::BLACK.alpha(0.45),
                ..Shadow::default()
            })
    } else {
        e.fill(Color::WHITE.alpha(tint.max(0.72)))
            .backdrop_blur(20.0)
            .border(1.0, Color::BLACK.alpha(0.08))
            .border_layout()
            .box_shadow(Shadow {
                y: 12.0,
                blur: 40.0,
                color: Color::BLACK.alpha(0.08),
                ..Shadow::default()
            })
    }
}

/// The light behind a site: the field pinned over its container, `w × h` points.
pub fn backdrop(app: &App, w: f32, h: f32, light: &Light) -> El {
    app.dawn.field.el(w, h, light)
}

/// The lock screen's page panel, `w × h` points inside its border: the window below the title
/// bar, inset by the shell's gutter.
pub fn lock_panel_size(app: &App, tk: &Tk) -> (f32, f32) {
    let g = tk.r(0.375);
    (
        (app.shell.window_w - 2.0 * g - 2.0).max(1.0),
        (app.shell.window_h - TITLEBAR - g - 2.0).max(1.0),
    )
}

/// The shell's title bar row.
const TITLEBAR: f32 = 40.0;

/// The sunrise while it plays, in the window's overlay layer exactly where the lock's page panel
/// stood (so it covers the sidebar too): the light, and the lock's wordmark where it was; then
/// the app fades in. None once it ended.
pub fn sunrise_overlay(app: &App, tk: &Tk) -> Option<El> {
    if !sunrise_shows(app) {
        return None;
    }
    let e = elapsed(app, app.dawn.sunrise, app.clock)?;
    let (w, h) = lock_panel_size(app, tk);
    let g = tk.r(0.375);
    let origin = [g + 1.0, TITLEBAR + 1.0];
    let (light, opacity) = if reduced(app) {
        (
            Light::night(LOCK_LIFT, ink(tk)),
            1.0 - smooth(e / CROSSFADE),
        )
    } else {
        let k = ease_out(e / RISE);
        (
            Light {
                lift: LOCK_LIFT + (SUN_LIFT - LOCK_LIFT) * k,
                bloom: k,
                ..Light::night(LOCK_LIFT, ink(tk))
            },
            1.0 - smooth((e - RISE) / FADE),
        )
    };
    if opacity <= 0.0 {
        return None;
    }
    const MARK_CELL: f32 = 4.0;
    let mark_w = crate::shell::wordmark::BASE_COLUMNS as f32 * MARK_CELL;
    let mark_h = crate::shell::wordmark::ROWS as f32 * MARK_CELL;
    let (mx, my) = match app.dawn.mark {
        Some(m) => (m[0] - origin[0], m[1] - origin[1]),
        None => ((w - mark_w) / 2.0, h * 0.42 - mark_h),
    };
    let sun_x = ((mx + mark_w / 2.0) / w).clamp(0.2, 0.8);
    let light = Light { sun_x, ..light };
    Some(
        el().key("dawn-sunrise")
            .pin(Some(g), Some(TITLEBAR), Some(g), Some(g))
            .radius(tk.r(1.0))
            .fill(tk.background)
            .border(1.0, tk.border.alpha(tk.border.a * 0.7))
            .border_layout()
            .clip_rounded(tk.r(1.0))
            .opacity(opacity)
            .a11y_hidden()
            .child(backdrop(app, w, h, &light))
            .child(
                el().absolute(mx, my)
                    .child(crate::shell::wordmark::wordmark(MARK_CELL, tk.fg, false)),
            ),
    )
}

// ---- Shared marks -------------------------------------------------------------------------------

/// Bitcoin orange, for marks (the alpha chip, the assistant's loader), never a surface fill.
pub fn orange() -> Color {
    rune::color::hex("#f7931a").expect("hex")
}

/// mulberry32, a small seeded generator for decorative layouts.
pub fn rng(seed: u32) -> impl FnMut() -> f64 {
    let mut state = seed;
    move || {
        state = state.wrapping_add(0x6d2b_79f5);
        let mut t = state;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
}

// ---- Scenes -------------------------------------------------------------------------------------

/// The lock screen without a book behind it: an identity stands in, so the shell (not
/// onboarding) draws, and the lock covers its page panel.
fn locked(a: &mut App) {
    a.onboarding.identity = Some(crate::onboarding::model::Identity {
        name: "Satoshi".into(),
        workspace: "My Books".into(),
        encrypted: true,
        ..Default::default()
    });
    a.encrypted = true;
    a.locked = true;
}

/// The books opened `at` seconds ago: the sunrise held at that frame (SYNTHETIC: no unlock is
/// sent; the demo book is open behind it).
fn unlocked_at(a: &mut App, at: f64) {
    a.onboarding.identity = Some(crate::onboarding::model::Identity {
        name: "Satoshi".into(),
        workspace: "My Books".into(),
        ..Default::default()
    });
    a.dawn.sunrise = Some(0.0);
    a.dawn.pin = Some(at);
}

pub static SCENES: &[crate::app::Scene] = &[
    ("art-lock", locked),
    ("art-lock-attempt", |a| {
        locked(a);
        a.lock.attempt = 1;
        a.lock.submitting = true;
    }),
    // A refused passphrase: the error line under the field.
    ("art-lock-error", |a| {
        locked(a);
        a.lock.attempt = 1;
        a.lock.error = Some(crate::i18n::t("chrome:lock.passphraseFailed"));
    }),
    // The same refusal at the darkest of its dim.
    ("art-lock-error-dim", |a| {
        locked(a);
        a.lock.attempt = 1;
        a.lock.error = Some(crate::i18n::t("chrome:lock.passphraseFailed"));
        a.dawn.dim = Some(0.0);
        a.dawn.had_error = true;
        a.dawn.pin = Some(0.08);
    }),
    ("art-lock-reduced", |a| {
        locked(a);
        a.dawn.force_reduced = true;
    }),
    // The sunrise half way up, at its height, and the page fading in.
    ("art-unlock-rise", |a| unlocked_at(a, 0.3)),
    ("art-unlock-sun", |a| unlocked_at(a, RISE)),
    ("art-unlock-fade", |a| unlocked_at(a, RISE + FADE * 0.5)),
    // Under Reduce Motion: the night side crossfading into the page.
    ("art-unlock-reduced", |a| {
        unlocked_at(a, CROSSFADE * 0.5);
        a.dawn.force_reduced = true;
    }),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime(scene: fn(&mut App)) -> rune::Runtime<App> {
        let app = rune::App::new(rune::AppSpec::<App> {
            fonts: crate::FONTS,
            families: (crate::sans_stack(), crate::MONO),
            setup: Some(crate::setup),
            poll: Some(crate::poll),
            on_key: Some(crate::on_key),
            ..rune::AppSpec::new("Kassiber", (1440.0, 900.0), App::new, crate::view)
        });
        let mut rt = app.headless_runtime((1440.0, 900.0), rune::Env::new(true, 1.0));
        crate::wallets::common::pump_until(&mut rt.state, |a| a.pending.is_empty());
        scene(&mut rt.state);
        rt
    }

    fn commits_over(rt: &mut rune::Runtime<App>, seconds: f64) -> u64 {
        let before = rt.stats.commits;
        for _ in 0..(seconds * 60.0).round() as usize {
            rt.frame(1.0 / 60.0);
        }
        rt.stats.commits - before
    }

    fn renders(rt: &rune::Runtime<App>) -> u64 {
        rt.state.dawn.field.stats().0
    }

    /// The lock's night side is a still frame: once it settles it draws and asks for nothing.
    #[test]
    fn a_still_lock_wakes_no_frames() {
        let mut rt = runtime(locked);
        commits_over(&mut rt, 3.0);
        assert!(renders(&rt) > 0, "the light shows");
        let drawn = renders(&rt);
        assert_eq!(commits_over(&mut rt, 1.0), 0, "a still lock draws nothing");
        assert_eq!(renders(&rt), drawn, "and renders no light");
        let now = rt.state.clock;
        assert_eq!(next_frame(&rt.state, now, || false), None);
    }

    /// The sunrise draws at most `FRAME` apart for its length, then the overlay goes and the
    /// frames stop.
    #[test]
    fn the_sunrise_plays_capped_then_rests() {
        let mut rt = runtime(|a| {
            a.onboarding.identity = Some(crate::onboarding::model::Identity {
                name: "Test".into(),
                ..Default::default()
            });
            a.locked = false;
        });
        commits_over(&mut rt, 3.0);
        rt.update(|a, _| begin_sunrise(a));
        let before = renders(&rt);
        let n = commits_over(&mut rt, RISE);
        assert!((12..=24).contains(&n), "about 30 frames a second, got {n}");
        assert!(renders(&rt) - before >= 12, "each frame a new light");
        commits_over(&mut rt, FADE + 0.2);
        assert!(rt.state.dawn.sunrise.is_none(), "the sunrise ended");
        assert!(rt.find("dawn-sunrise").is_none(), "its overlay is gone");
        assert_eq!(commits_over(&mut rt, 1.0), 0, "then nothing");
    }

    /// A refusal dims the light briefly; then the lock rests again.
    #[test]
    fn a_refusal_dims_then_rests() {
        let mut rt = runtime(locked);
        commits_over(&mut rt, 3.0);
        rt.update(|a, _| a.lock.error = Some("no".into()));
        rt.frame(1.0 / 60.0);
        assert!(rt.state.dawn.dim.is_some(), "the refusal dims the light");
        let n = commits_over(&mut rt, DIM);
        assert!(n > 10, "the dim eases back, got {n}");
        commits_over(&mut rt, 0.2);
        assert_eq!(commits_over(&mut rt, 1.0), 0, "then nothing");
    }

    /// Under Reduce Motion the lock dims nothing and the unlock is a short crossfade; a hidden
    /// window only looks again now and then.
    #[test]
    fn reduced_or_hidden_draws_less() {
        let mut rt = runtime(locked);
        commits_over(&mut rt, 3.0);
        rt.state.shell.marks.set_reduced_for_test(true);
        rt.state.dawn.dim = Some(rt.state.clock);
        let now = rt.state.clock;
        assert_eq!(next_frame(&rt.state, now, || false), None, "no dim");
        rt.state.shell.marks.set_reduced_for_test(false);
        assert_eq!(
            next_frame(&rt.state, now, || true),
            Some(HIDDEN_RECHECK),
            "hidden: only a look now and then"
        );
        rt.state.dawn.dim = None;
        rt.state.locked = false;
        rt.state.shell.marks.set_reduced_for_test(true);
        begin_sunrise(&mut rt.state);
        assert!(sunrise_length(&rt.state) < RISE);
        let e = rt.state.clock;
        assert!(animates(&rt.state, e), "the crossfade plays");
        assert!(!animates(&rt.state, e + CROSSFADE + 0.01), "and ends");
    }

    /// The setup limb rises a little with each step and eases there; the start page is still.
    #[test]
    fn setup_rises_per_step() {
        let mut rt = runtime(|a| {
            crate::onboarding::reset_local_session(a);
            crate::onboarding::begin_setup(a);
        });
        commits_over(&mut rt, 3.0);
        let now = rt.state.clock;
        assert_eq!(next_frame(&rt.state, now, || false), None, "a step at rest");
        let low = setup_lift(&rt.state, now);
        rt.update(|a, _| crate::onboarding::jump(a, 2));
        let n = commits_over(&mut rt, STEP_EASE);
        assert!(n > 8, "the limb eases up, got {n}");
        commits_over(&mut rt, 0.2);
        assert!(setup_lift(&rt.state, rt.state.clock) > low);
        assert_eq!(commits_over(&mut rt, 1.0), 0, "then nothing");
    }
}
