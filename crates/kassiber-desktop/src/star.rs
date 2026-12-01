//! The one-time "star Kassiber on GitHub" hint (owner request; modelled on T3 Code's prompt,
//! without its GitHub calls).
//!
//! - Counted: local calendar days the app was launched on, kept in the desktop preferences file
//!   (`githubStarPrompt`). Only a launch that can remember counts (`persist::restore` with a
//!   preferences file), so tests, scenes and other tooling runs never count or show it.
//! - Shown once, from the [`DAYS`]th day on, after [`IDLE_SECS`] without input while the window
//!   has focus; never on Welcome, while locked, in the demo book, or while offline mode or
//!   `KASSIBER_NO_EGRESS` is on (an unknown offline state counts as offline). Showing it marks
//!   it done: closing, "Don't ask again", or letting it sit never brings it back.
//! - No request: Kassiber cannot tell whether the user already starred the repository and never
//!   asks GitHub. "Star on GitHub" hands the repository page to the system browser
//!   (`txdetail::open_external`), the same way the sidebar's support links open.

use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rune::Tx;
use serde_json::{Value, json};

use crate::app::{App, ToastOptions, ToastTone};
use crate::i18n::t;
use crate::toastopen::{ActionLook, ToastAction};

pub const REPO_URL: &str = "https://github.com/bitcoinaustria/kassiber";
/// The launch day the hint first shows on.
pub const DAYS: u32 = 5;
/// Quiet time before it shows.
pub const IDLE_SECS: f64 = 30.0;
/// The toast's dedupe key.
pub const KEY: &str = "github-star";
const THANKS_KEY: &str = "github-star-thanks";
/// Days stop counting here (the hint only needs to know "enough").
const MAX_DAYS: u32 = 1000;

/// What the preferences file keeps.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prompt {
    /// Distinct local days with a launch.
    pub days: u32,
    /// The last counted day (days since 1970-01-01, local time).
    pub last_day: Option<i64>,
    /// Shown once (or ruled out): never again.
    pub done: bool,
}

impl Prompt {
    /// Tolerant read: anything invalid keeps its default.
    pub fn from_json(v: &Value) -> Prompt {
        Prompt {
            days: v["days"]
                .as_u64()
                .map_or(0, |d| d.min(u64::from(MAX_DAYS)) as u32),
            last_day: v["lastDay"].as_i64().filter(|d| *d >= 0),
            done: v["done"].as_bool() == Some(true),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({"days": self.days, "lastDay": self.last_day, "done": self.done})
    }

    /// A launch on local day `day`: counts once per day.
    pub fn count_launch(&mut self, day: i64) {
        if self.done || self.last_day == Some(day) {
            return;
        }
        self.days = (self.days + 1).min(MAX_DAYS);
        self.last_day = Some(day);
    }

    pub fn due(&self) -> bool {
        !self.done && self.days >= DAYS
    }
}

/// RAM-only state (`app.star`): the saved prompt and this session's quiet clock.
#[derive(Default)]
pub struct State {
    pub prompt: Prompt,
    /// `rune::last_input()` as of the last poll (a newer one restarts the quiet time).
    seen_input: Option<rune::time::Instant>,
    /// App-clock time the current quiet stretch began.
    quiet_since: f64,
}

/// Today's local day number.
pub fn today() -> i64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    (now + crate::localtime::offset_secs(now)).div_euclid(86_400)
}

/// `persist::restore`, for a launch with a preferences file.
pub fn count_launch(app: &mut App) {
    app.star.prompt.count_launch(today());
}

/// Every frame: shows the hint once it is due, allowed and the user has been quiet long enough.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    poll_with(app, tx, rune::last_input(), no_egress_env())
}

/// [`poll`] with the platform's last input and the `KASSIBER_NO_EGRESS` switch passed in.
fn poll_with(
    app: &mut App,
    tx: &mut Tx,
    last: Option<rune::time::Instant>,
    no_egress: bool,
) -> bool {
    if last.is_some() && last != app.star.seen_input {
        app.star.seen_input = last;
        app.star.quiet_since = app.clock;
    }
    if !app.star.prompt.due() || no_egress || !allowed(app) {
        // Quiet time counts only while it could show.
        app.star.quiet_since = app.clock;
        return false;
    }
    let quiet = app.clock - app.star.quiet_since;
    if quiet < IDLE_SECS {
        tx.wake_after(Duration::from_secs_f64((IDLE_SECS - quiet).max(0.05)));
        return false;
    }
    show(app);
    true
}

/// Where the hint may appear (an unknown offline state fails closed).
fn allowed(app: &App) -> bool {
    let online = app.read("ui.network.offline").is_some_and(|v| {
        v["offline"].as_bool() == Some(false) && v["environment_blocked"].as_bool() != Some(true)
    });
    online
        && app.onboarding.identity.is_some()
        && !crate::onboarding::shows(app)
        && !app.locked
        && app.demo.active.is_none()
        && app.settings.fx.window_focused != Some(false)
}

fn no_egress_env() -> bool {
    std::env::var("KASSIBER_NO_EGRESS").is_ok_and(|v| !v.trim().is_empty() && v.trim() != "0")
}

/// Marks the hint done and shows it until the user closes it.
pub fn show(app: &mut App) {
    app.star.prompt.done = true;
    let open_label = t("chrome:starPrompt.open");
    let never_label = t("chrome:starPrompt.never");
    let actions = vec![
        ToastAction {
            id: "star-open",
            name: t("chrome:starPrompt.openName"),
            label: open_label,
            run: Rc::new(open_repo),
            look: ActionLook::Primary(Some(&crate::icons::STAR)),
        },
        ToastAction {
            id: "star-never",
            name: never_label.clone(),
            label: never_label,
            run: Rc::new(|s: &mut App| s.toasts.retain(|x| x.key != Some(KEY))),
            look: ActionLook::Link,
        },
    ];
    app.toast_opts(
        ToastTone::Info,
        &t("chrome:starPrompt.title"),
        Some(t("chrome:starPrompt.body")),
        Some(KEY),
        actions,
        ToastOptions {
            glyph: Some((&crate::icons::STAR, |tk| tk.warn.solid)),
            sticky: true,
            plain_body: true,
        },
    );
}

/// "Star on GitHub": the browser opens the repository page; Kassiber sends nothing itself.
fn open_repo(app: &mut App) {
    app.toasts.retain(|x| x.key != Some(KEY));
    if crate::txdetail::open_external(REPO_URL) {
        app.toast(
            ToastTone::Success,
            &t("chrome:starPrompt.thanksTitle"),
            Some(t("chrome:starPrompt.thanksBody")),
            Some(THANKS_KEY),
        );
    } else {
        app.toast(
            ToastTone::Error,
            &t("settings:marketData.openLinkErrorTitle"),
            Some(REPO_URL.to_owned()),
            None,
        );
    }
}

/// SYNTHETIC backdrop for the scenes: the live demo book's Overview when `KASSIBER_DEMO_ROOT` is
/// set (the hint itself never shows in the demo), else whatever the launch book shows.
pub(crate) fn backdrop(a: &mut App) {
    if let Some((_, live)) = crate::demo::SCENES.iter().find(|(n, _)| *n == "demo-live") {
        live(a);
    }
}

/// Headless scenes: the hint (English, German) and the thanks after "Star on GitHub" (a tooling
/// run spawns no browser).
pub const SCENES: &[crate::app::Scene] = &[
    ("star-prompt", |a| {
        backdrop(a);
        show(a);
    }),
    ("star-prompt-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        crate::i18n::set_lang(crate::i18n::Lang::De);
        backdrop(a);
        show(a);
    }),
    ("star-opened", |a| {
        backdrop(a);
        show(a);
        let open = a
            .toasts
            .iter()
            .find(|x| x.key == Some(KEY))
            .and_then(|x| x.actions.first())
            .map(|x| x.run.clone());
        if let Some(run) = open {
            run(a);
        }
    }),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_each_local_day_once() {
        let mut p = Prompt::default();
        p.count_launch(20_000);
        p.count_launch(20_000);
        assert_eq!((p.days, p.last_day), (1, Some(20_000)));
        for d in 20_001..20_004 {
            p.count_launch(d);
        }
        assert!(!p.due(), "four days are not enough");
        p.count_launch(20_010);
        assert!(p.due());
        p.done = true;
        p.count_launch(20_011);
        assert!(!p.due() && p.days == 5, "a done hint stops counting");
    }

    #[test]
    fn reads_tolerantly_and_round_trips() {
        let p = Prompt {
            days: 7,
            last_day: Some(20_419),
            done: true,
        };
        assert_eq!(Prompt::from_json(&p.to_json()), p);
        assert_eq!(Prompt::from_json(&Value::Null), Prompt::default());
        let odd = Prompt::from_json(&json!({"days": -3, "lastDay": "x", "done": "yes"}));
        assert_eq!(odd, Prompt::default());
        assert_eq!(
            Prompt::from_json(&json!({"days": 1u64 << 40})).days,
            MAX_DAYS
        );
    }

    /// A signed-in app on Overview, online, with the hint due.
    fn due_app(offline: Option<bool>) -> App {
        let mut app = crate::app::tests::quiet_app();
        app.onboarding.identity = Some(Default::default());
        app.navigate("/overview");
        app.star.prompt.days = DAYS;
        if let Some(offline) = offline {
            app.reads.insert(
                "ui.network.offline".into(),
                crate::app::Reply {
                    kind: "ui.network.offline".into(),
                    data: json!({"offline": offline, "environment_blocked": false}),
                    error: None,
                    error_detail: Value::Null,
                    elapsed: Duration::ZERO,
                },
            );
        }
        app
    }

    fn step(app: &mut App, clock: f64, no_egress: bool) -> bool {
        app.clock = clock;
        poll_with(app, &mut Tx::default(), None, no_egress)
    }

    fn star_toasts(app: &App) -> usize {
        app.toasts.iter().filter(|t| t.key == Some(KEY)).count()
    }

    #[test]
    fn shows_once_after_quiet_time_and_sends_nothing() {
        let mut app = due_app(Some(false));
        // The quiet time starts with the app (clock 0).
        assert!(!step(&mut app, 1.0, false));
        assert!(!step(&mut app, IDLE_SECS - 0.5, false));
        assert_eq!(star_toasts(&app), 0, "not before the quiet time");
        assert!(step(&mut app, IDLE_SECS, false));
        assert_eq!(star_toasts(&app), 1);
        let toast = app.toasts.iter().find(|t| t.key == Some(KEY)).unwrap();
        assert!(toast.until.is_infinite(), "it stays until closed");
        assert_eq!(
            toast.actions.iter().map(|a| a.id).collect::<Vec<_>>(),
            ["star-open", "star-never"]
        );
        assert!(app.star.prompt.done, "showing it is the one time");
        assert!(app.pending.is_empty(), "no daemon request, so no egress");
        // "Don't ask again" closes it; nothing brings it back.
        let never = toast.actions[1].run.clone();
        never(&mut app);
        assert_eq!(star_toasts(&app), 0);
        assert!(!step(&mut app, 500.0, false));
        assert!(!step(&mut app, 1000.0, false));
        assert_eq!(star_toasts(&app), 0);
    }

    #[test]
    fn star_on_github_thanks_and_never_asks_again() {
        let mut app = due_app(Some(false));
        assert!(step(&mut app, IDLE_SECS, false));
        let open = app
            .toasts
            .iter()
            .find(|t| t.key == Some(KEY))
            .unwrap()
            .actions[0]
            .run
            .clone();
        // A test is a tooling run: `open_external` hands nothing to a browser here.
        open(&mut app);
        assert_eq!(star_toasts(&app), 0, "the hint closes");
        assert!(app.toasts.iter().any(|t| t.key == Some(THANKS_KEY)));
        assert!(app.pending.is_empty(), "no daemon request, so no egress");
        assert!(!step(&mut app, 1000.0, false));
        assert_eq!(star_toasts(&app), 0);
    }

    #[test]
    fn input_restarts_the_quiet_time() {
        let mut app = due_app(Some(false));
        step(&mut app, 0.0, false);
        app.clock = IDLE_SECS - 1.0;
        poll_with(
            &mut app,
            &mut Tx::default(),
            Some(rune::time::Instant::now()),
            false,
        );
        assert!(!step(&mut app, IDLE_SECS + 1.0, false));
        assert!(step(&mut app, 2.0 * IDLE_SECS, false));
    }

    #[test]
    fn never_while_offline_unknown_or_elsewhere() {
        // (name, setup, KASSIBER_NO_EGRESS)
        type Case = (&'static str, fn(&mut App), bool);
        let cases: [Case; 6] = [
            ("offline mode", |a| *a = due_app(Some(true)), false),
            ("offline state unknown", |a| *a = due_app(None), false),
            ("KASSIBER_NO_EGRESS", |_| {}, true),
            ("locked", |a| a.locked = true, false),
            (
                "unfocused window",
                |a| a.settings.fx.window_focused = Some(false),
                false,
            ),
            (
                "Welcome",
                |a| {
                    a.onboarding.identity = None;
                    a.navigate("/");
                },
                false,
            ),
        ];
        for (name, setup, no_egress) in cases {
            let mut app = due_app(Some(false));
            setup(&mut app);
            for clock in [0.0, IDLE_SECS * 2.0, IDLE_SECS * 10.0] {
                step(&mut app, clock, no_egress);
            }
            assert_eq!(star_toasts(&app), 0, "{name}");
            assert!(!app.star.prompt.done, "{name}: still due later");
        }
        // Not yet due: nothing either.
        let mut app = due_app(Some(false));
        app.star.prompt.days = DAYS - 1;
        step(&mut app, 0.0, false);
        step(&mut app, IDLE_SECS * 2.0, false);
        assert_eq!(star_toasts(&app), 0);
    }
}
