//! The assistant's motion while it works: a 5×5 dot loader that shows what it is doing, and
//! dots rising into bars where a figure is being drawn.
//!
//! Everything drawn here is a pure function of the frame clock (`app.clock`) and a little state
//! kept on changes (when a figure started drawing), so no
//! per-frame state is stepped. The poll asks for each display frame while something on screen
//! animates. A hidden window only rechecks visibility. The assistant stays still at
//! rest and under Reduce Motion.

mod dots;

use std::collections::HashMap;

use rune::Tx;

use super::model::{Msg, ToolCall, ToolStatus};
use crate::app::App;
use crate::shell::animation_delay;

pub use dots::{figure, loader};

/// What the assistant is doing, as its loader shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Thinking: dots twinkle on their own, as an idea forms.
    Thinking,
    /// Reading the books (a `ui.*` tool runs): a cursor runs row by row, like eyes down a ledger.
    Reading,
    /// Drawing a figure (`ui.visuals.render` runs): columns rise and fall like bars.
    Drawing,
}

/// The loader for a running tool call.
pub fn kind_of_call(name: &str) -> Kind {
    if name == super::thread::visual::TOOL {
        Kind::Drawing
    } else {
        Kind::Reading
    }
}

fn running(c: &ToolCall) -> bool {
    matches!(c.status, ToolStatus::Running | ToolStatus::Pending)
}

/// What a reply still being written is doing: drawing while a figure renders, reading while
/// another tool runs, otherwise thinking.
pub fn activity(m: &Msg) -> Kind {
    let mut kind = Kind::Thinking;
    for c in m.tool_calls.iter().filter(|c| running(c)) {
        match kind_of_call(&c.name) {
            Kind::Drawing => return Kind::Drawing,
            k => kind = k,
        }
    }
    kind
}

/// The motion's state (in `app.assistant`).
#[derive(Default)]
pub struct State {
    /// When each figure still drawing started (call id → clock).
    figures: HashMap<String, f64>,
    /// Commit the settled pose once when a fold or slide finishes between frames.
    moving: bool,
}

impl State {
    /// When the figure `call_id` started drawing; `now` for one the poll has not seen yet.
    pub fn figure_start(&self, call_id: &str, now: f64) -> f64 {
        self.figures.get(call_id).copied().unwrap_or(now)
    }
}

/// The conversation is on screen: the assistant page, or the panel with the assistant in front.
fn thread_shown(app: &App) -> bool {
    if app.locked || !app.prefs.ai_features {
        return false;
    }
    super::owns(app.route.path()) || super::assistant_in_view(app)
}

/// Reduce Motion as the view last saw it (the wordmark's poll reads the same flag).
pub fn reduced(app: &App) -> bool {
    app.shell.marks.reduced_motion()
}

/// Whether anything on screen animates now.
fn animates(app: &App) -> bool {
    !reduced(app) && thread_shown(app) && super::thread::work::moving(app, app.clock)
}

/// Every frame: notes when the work starts or stops and when figures start drawing, and asks for
/// the next animation frame while something animates. True when a frame should be drawn.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let now = app.clock;
    // Figures start drawing when their call first shows pending.
    let pending: Vec<String> = app
        .assistant
        .messages
        .iter()
        .flat_map(|m| super::thread::visual::pending(&m.tool_calls))
        .map(|(id, _)| id)
        .collect();
    let figures = &mut app.assistant.motion.figures;
    figures.retain(|id, _| pending.contains(id));
    for id in pending {
        figures.entry(id).or_insert(now);
    }
    let moving = animates(app);
    let was_moving = std::mem::replace(&mut app.assistant.motion.moving, moving);
    let Some(wait) = animation_delay(moving, crate::shell::wordmark::window_hidden) else {
        return was_moving;
    };
    tx.wake_after(wait);
    wait.is_zero()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::model::MsgStatus;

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
        rt.state.onboarding.identity = Some(crate::onboarding::model::Identity {
            name: "Test".into(),
            ..Default::default()
        });
        rt.state.locked = false;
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

    fn page(a: &mut App) {
        a.prefs.ai_features = true;
        a.navigate("/assistant");
    }

    /// An idle assistant (a finished conversation on its page) asks for no frames at all.
    #[test]
    fn an_idle_assistant_wakes_no_frames() {
        let mut rt = runtime(|a| {
            page(a);
            crate::assistant::synthetic::load_basics(a);
        });
        // The launch's own reads and entrances settle first.
        commits_over(&mut rt, 3.0);
        assert!(!animates(&rt.state));
        assert_eq!(
            commits_over(&mut rt, 1.0),
            0,
            "an idle assistant draws nothing"
        );
        assert_eq!(
            animation_delay(animates(&rt.state), || false),
            None,
            "and asks for no wake"
        );
    }

    /// Follow the display even if its refresh rate changes while the loader is active.
    #[test]
    fn work_follows_display_frames_then_rests() {
        let mut rt = runtime(|a| {
            page(a);
            crate::assistant::synthetic::load_pending(a);
        });
        // The launch's own reads and entrances settle first.
        commits_over(&mut rt, 2.5);
        for hz in [60.0, 120.0, 144.0] {
            let before = rt.stats.commits;
            for _ in 0..12 {
                rt.frame(1.0 / hz);
            }
            assert_eq!(rt.stats.commits - before, 12, "loader at {hz} Hz");
        }
        rt.update(|a, _| {
            let m = a.assistant.messages.last_mut().unwrap();
            m.status = MsgStatus::Streaming;
            m.content.push_str("Partial answer");
        });
        commits_over(&mut rt, 1.0);
        assert_eq!(commits_over(&mut rt, 0.5), 0, "between text chunks");
        rt.update(|a, _| {
            a.assistant.streaming = false;
            if let Some(m) = a.assistant.messages.last_mut() {
                m.status = MsgStatus::Done;
                m.content = "Done.".into();
            }
        });
        // The timeline folds as the answer lands.
        commits_over(&mut rt, 1.0);
        assert_eq!(commits_over(&mut rt, 1.0), 0, "then nothing");
    }

    /// A hidden window and Reduce Motion stop the frames while the assistant works.
    #[test]
    fn hidden_or_reduced_draws_still() {
        let mut rt = runtime(|a| {
            page(a);
            crate::assistant::synthetic::load_pending(a);
        });
        rt.frame(1.0 / 60.0);
        assert!(
            animation_delay(animates(&rt.state), || false).is_some(),
            "working animates"
        );
        assert_eq!(
            animation_delay(animates(&rt.state), || true),
            Some(std::time::Duration::from_millis(250)),
            "a hidden window only looks again now and then"
        );
        rt.state.shell.marks.set_reduced_for_test(true);
        assert_eq!(
            animation_delay(animates(&rt.state), || false),
            None,
            "reduced motion asks for no frames"
        );
    }
}
