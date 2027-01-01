//! The shared setup, composer and recent chats for both panel sizes.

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
    Maximized,
    /// The side panel docked beside the page.
    Docked,
}

impl Host {
    fn setup(self) -> super::setup::Host {
        if self == Host::Docked {
            super::setup::Host::Docked
        } else {
            super::setup::Host::Maximized
        }
    }
}

/// An unchecked seed still needs setup. A checked default can use the picker even with an empty list.
pub fn needs_setup(app: &App) -> bool {
    let a = &app.assistant;
    let configured = |p: &super::model::Provider| {
        p.enabled
            && p.is_default
            && (p.last_checked_at.is_some()
                || (p.kind != "local" && p.acknowledged_at.is_some())
                || a.picker
                    .listings
                    .get(&p.name)
                    .is_some_and(|s| s.is_for(&p.base_url)))
    };
    app.prefs.ai_features
        && a.selection.as_ref().is_none_or(|(_, m)| m.is_empty())
        && !a
            .providers
            .ready()
            .is_some_and(|ps| ps.iter().any(configured))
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
        .key("asst-empty-panel")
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
    let line = text(super::chat::disclosure_hint(app))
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
                .key("asst-setup-panel")
                .w_full()
                .transition(swap())
                .child(super::setup::view(app, tk, host.setup(), layer)),
        );
    } else {
        let mut box_col = col()
            .key("asst-empty-composer-panel")
            .w_full()
            .transition(swap());
        box_col = box_col.child(composer::view(
            app,
            cx,
            tk,
            Opts {
                host: "panel",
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
