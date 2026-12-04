//! The assistant's one empty state, shared by the page (/assistant), the maximized side panel
//! and the docked side panel: a centred column with the greeting, one muted line, then either
//! "Set up the assistant" (`setup.rs`, while no model is chosen) or the composer in its place,
//! then any recent chats. The page and the maximized panel draw it identically; the docked
//! panel draws the same structure at its own width with a smaller greeting.
//!
//! A deliberate change from the Tauri app (owner feedback): the web's panel put a different
//! empty hint and the chooser at the bottom above a docked composer, and its page used another
//! layout; here all three look the same.

use rune::{Cx, El, col, row, text};

use super::composer::{self, Opts};
use crate::app::App;
use crate::i18n::t;
use crate::theme::Tk;

/// The empty column's width (`max-w-2xl`): the setup and the composer share it.
pub const COLUMN: f32 = 40.0;

/// Where the empty state is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Host {
    /// The Assistant page.
    Page,
    /// The side panel, maximized over the page column: drawn exactly like the page.
    Maximized,
    /// The side panel docked beside the page.
    Docked,
}

impl Host {
    fn composer(self) -> &'static str {
        if self == Host::Page { "page" } else { "panel" }
    }
    fn setup(self) -> super::setup::Host {
        if self == Host::Docked {
            super::setup::Host::Docked
        } else {
            super::setup::Host::Page
        }
    }
}

/// Whether the setup stands in for the composer: AI features on and no model chosen yet.
pub fn needs_setup(app: &App) -> bool {
    app.prefs.ai_features
        && !app
            .assistant
            .selection
            .as_ref()
            .is_some_and(|(_, m)| !m.is_empty())
}

/// The swap between the setup and the composer: a short rise and fade (still under Reduce
/// Motion, which the runtime applies to transitions).
fn swap() -> rune::Transition {
    rune::Transition::offset(0.0, 6.0).combined(rune::Transition::opacity())
}

/// The empty state's group: greeting, line, setup or composer, error and recent chats. The host
/// centres it vertically in its own space.
pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, host: Host, layer: &mut Vec<El>) -> El {
    let a = &app.assistant;
    let docked = host == Host::Docked;
    let setup = needs_setup(app);
    let mut c = col()
        .key(format!("asst-empty-{}", host.composer()))
        .w_full()
        .max_w(tk.r(COLUMN))
        .gap(if docked { tk.r(1.25) } else { tk.r(1.5) })
        .items_center();

    let size = if docked { tk.r(1.25) } else { tk.r(1.875) };
    let line_h = if docked { tk.r(1.75) } else { tk.r(2.25) };
    let heading = text(t("assistant:page.heading"))
        .font(
            rune::TextStyle::new(size, if docked { 500.0 } else { 400.0 })
                .lh(line_h)
                .tracking(-0.025 * size),
        )
        .color(tk.fg)
        .align(rune::Align::Center)
        .wrap()
        .role("heading");
    let line = text(t("assistant:panel.emptyBody"))
        .font(tk.tsm(400.0).lh(tk.r(1.25)))
        .color(tk.muted_fg)
        .align(rune::Align::Center)
        .wrap();
    c = c.child(
        col()
            .w_full()
            .max_w(tk.r(32.0))
            .gap(tk.r(0.5))
            .items_center()
            .child(heading)
            .child(line),
    );

    if setup {
        // No dead composer under it: the setup is the way to start.
        c = c.child(
            col()
                .key(format!("asst-setup-{}", host.composer()))
                .w_full()
                .transition(swap())
                .child(super::setup::view(app, tk, host.setup(), layer)),
        );
    } else {
        let mut box_col = col()
            .key(format!("asst-empty-composer-{}", host.composer()))
            .w_full()
            .transition(swap());
        if let Some(tray) = composer::context_tray(app, tk, true) {
            box_col = box_col.child(tray.mb(tk.r(0.5)));
        }
        box_col = box_col.child(composer::view(
            app,
            cx,
            tk,
            Opts {
                host: host.composer(),
                hero: !docked,
                suggestions: a.selection.as_ref().is_some_and(|(_, m)| !m.is_empty()),
                compact: false,
            },
            layer,
        ));
        c = c.child(box_col);
    }

    if let Some(e) = &a.error {
        c = c.child(
            row()
                .w_full()
                .radius(tk.r(0.375))
                .border(1.0, tk.destructive.alpha(0.3))
                .border_layout()
                .fill(tk.destructive.alpha(0.1))
                .px(tk.r(0.75))
                .py(tk.r(0.5))
                .role("alert")
                .child(
                    text(e.clone())
                        .font(tk.tsm(400.0))
                        .color(tk.destructive)
                        .wrap_anywhere()
                        .shrink(),
                ),
        );
    }
    if !a.recent.is_empty() {
        c = c.child(super::page::recent_chats(app, tk));
    }
    c
}
