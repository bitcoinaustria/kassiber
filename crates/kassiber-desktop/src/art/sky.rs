//! The first light travels along the horizon once. Between brief meteor
//! passes the sky costs no frames. Later passes reuse the cached field.
use crate::app::App;
use rune::{Color, El, Shape, Tx, canvas};

use super::field::{CELL, Ink};

const ENTRY: f64 = 1.65;
const PERIOD: f64 = 13.0;
const FLIGHT: f64 = 1.15;

#[derive(Clone, Copy, PartialEq)]
enum Site {
    Lock,
    Welcome,
    Setup,
}

fn site(app: &App) -> Option<Site> {
    if super::lock_shows(app) {
        return Some(Site::Lock);
    }
    if !crate::onboarding::shows(app) || app.onboarding.import_selection.is_some() {
        return None;
    }
    #[cfg(feature = "pro")]
    if crate::settings::devices::welcome_open(app) {
        return None;
    }
    Some(if super::setup_step(app).is_some() {
        Site::Setup
    } else {
        Site::Welcome
    })
}

#[derive(Default)]
pub(super) struct Sky {
    mounted: Option<(Site, f64)>,
    pub sweep: Option<f32>,
    meteor: Option<(u32, f32)>,
}

pub(super) fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let now = app.clock;
    let Some(site) = site(app) else {
        app.dawn.sky = Sky::default();
        return false;
    };
    let still = super::reduced(app) || app.dawn.pin.is_some();
    let busy = site == Site::Lock
        && (app.lock.submitting || app.lock.touch_submitting || app.lock.error.is_some());
    let sky = &mut app.dawn.sky;
    let mounted = sky.mounted.get_or_insert((site, now));
    if mounted.0 != site {
        *mounted = (site, now);
    }
    sky.sweep = None;
    sky.meteor = None;
    if still || busy || (site == Site::Setup && app.onboarding.step != 0) {
        return false;
    }
    let elapsed = now - mounted.1;
    if elapsed < ENTRY {
        let t = super::smooth(elapsed / ENTRY);
        sky.sweep = Some(if site == Site::Lock { 1.0 - t } else { t });
    }
    // Leave the form completely still after the first step opens.
    if site != Site::Setup && app.shell.window_w >= 640. && app.shell.window_h >= 350. {
        let pass = (elapsed / PERIOD).floor() as u32;
        let phase = elapsed % PERIOD;
        let delay = if pass == 0 { 0.22 } else { 0. };
        if (delay..delay + FLIGHT).contains(&phase) {
            sky.meteor = Some((pass, ((phase - delay) / FLIGHT) as f32));
        } else if sky.sweep.is_none() {
            tx.wake_at(now + PERIOD - phase);
        }
    }
    sky.sweep.is_some() || sky.meteor.is_some()
}

/// A stepped tail on the same grid as the dither. Keep the whole path
/// outside the centre column occupied by the logo, choices and lock card.
pub(super) fn meteor(app: &App, w: f32, h: f32, ink: Ink) -> Option<El> {
    let (pass, t) = app.dawn.sky.meteor?;
    let room = (w * 0.5 - 224.0).min(390.0);
    if room < 90.0 || h < 300.0 || super::reduced(app) {
        return None;
    }
    let mirror = (pass % 2 == 1) != app.locked;
    let length = room * 0.76;
    let travel = t * length;
    let top = h * [0.12, 0.24, 0.18][pass as usize % 3];
    let x = if mirror { w - room } else { room };
    let color = match ink {
        Ink::Night => rune::color::hex("#ffe8b8").unwrap_or(Color::WHITE),
        Ink::Print => rune::color::hex("#c65d0a").unwrap_or(Color::BLACK),
    };
    let orange = super::orange();
    let mut shape = Shape::new();
    let glow = super::smooth(t as f64 / 0.18) * super::smooth((1.0 - t as f64) / 0.35);
    let tail = (length * 0.45 / CELL).round() as i32;
    for i in 0..tail {
        let offset = travel - i as f32 * CELL;
        if offset < 0.0 {
            break;
        }
        let dx = if mirror { offset } else { -offset };
        let px = ((x + dx) / CELL).round() * CELL;
        let py = ((top + offset * 0.42) / CELL).round() * CELL;
        let fade = (1.0 - i as f32 / tail as f32).powi(2);
        let c = orange.mix(color, fade).alpha(fade * glow);
        let tile = |s: Shape, x, y, c| {
            s.fill(
                vec![[x, y], [x + CELL, y], [x + CELL, y + CELL], [x, y + CELL]],
                c,
            )
        };
        shape = tile(shape, px, py, c);
        if i == 0 {
            for (dx, dy) in [(-1., 0.), (1., 0.), (0., -1.), (0., 1.)] {
                shape = tile(
                    shape,
                    px + dx * CELL,
                    py + dy * CELL,
                    color.alpha(0.55 * glow),
                );
            }
        } else if i % 5 == 2 {
            let drift = if i % 2 == 0 { 2.0 } else { -1.0 };
            shape = tile(
                shape,
                px,
                py + drift * CELL,
                orange.alpha(glow * fade * 0.6),
            );
        }
    }
    Some(canvas(shape).absolute(0., 0.).size(w, h).a11y_hidden())
}
