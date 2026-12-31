//! Opt-in tooling measurements. Only elapsed time, geometry, and fixed
//! control IDs leave the process. Do not retain text, routes, or book identifiers.
use crate::app::App;
use rune::El;
use std::{cell::RefCell, collections::HashMap, time::Instant};
thread_local! {
    static TRACE:RefCell<Option<Trace>>=const{RefCell::new(None)};
}

struct Trace {
    start: Instant,
    ready: bool,
    last: HashMap<&'static str, [f32; 4]>,
}

pub fn start() {
    if rune::is_headless()
        && rune::extra_args()
            .iter()
            .any(|arg| arg == "--shell-metrics")
    {
        TRACE.set(Some(Trace {
            start: Instant::now(),
            ready: false,
            last: HashMap::new(),
        }));
    }
}

/// CI runs Welcome in a real window on a disposable desktop. Wait for the
/// native frame to acknowledge the zoom request before measuring the chip.
pub fn check_entry(mut bar: El, chrome: rune::ChromeInsets, width: f32) -> El {
    if rune::is_headless()
        || std::env::var("KASSIBER_CHECK_NATIVE_CHROME").as_deref() != Ok("1")
        || std::env::var("KASSIBER_NO_EGRESS").as_deref() != Ok("1")
        || (chrome.height - crate::shell::titlebar::height()).abs() > 0.5
    {
        return bar;
    }
    let Some(chip) = bar
        .children
        .iter_mut()
        .find(|c| c.key.as_deref() == Some("sh-alpha"))
    else {
        return bar;
    };
    // A new key forces a layout callback even if the native frame caught up
    // without changing the app's own rectangle.
    *chip = std::mem::replace(chip, rune::el())
        .key("check-native-chip")
        .chain_on_layout_tx(move |_: &mut App, [x, y, w, h], tx| {
            let left = chrome.leading;
            let right = chrome.trailing;
            let height = chrome.height;
            let controls = if cfg!(windows) {
                right >= 3. * rune::Titlebar::CAPTION_BUTTON_WIDTH - 1.
            } else {
                left > 0.
            };
            if !controls
                || x < left
                || x + w > width - right + 1.
                || y < 0.
                || y + h > height + 1.
                || w <= 0.
                || h <= 0.
                || height < 47.5
            {
                eprintln!(
                    "unexpected window controls: {left} {right} {height}, chip {x} {y} {w} {h}"
                );
                tx.quit();
                return;
            }
            eprintln!("native window verified: left={left} right={right} height={height}");
            tx.quit();
        });
    bar
}

pub fn observe(a: &App, mut root: El) -> El {
    TRACE.with_borrow_mut(|state| {
        if let Some(trace) = state {
            if !trace.ready && (a.locked || crate::onboarding::shows(a) || a.snapshot().is_some()) {
                trace.ready = true;
                eprintln!("shell ready_view_ms={}", trace.start.elapsed().as_millis());
            }
            watch(&mut root);
        }
    });
    root
}

fn watch(node: &mut El) {
    for id in [
        "titlebar",
        "sh-page-title",
        "sh-lock",
        "onb-title",
        "app-main",
        "set-page",
    ] {
        if node.key.as_deref() == Some(id) {
            *node =
                std::mem::replace(node, rune::el()).chain_on_layout_tx(move |_: &mut App, r, _| {
                    TRACE.with_borrow_mut(|s| {
                        if let Some(trace) = s
                            && let Some(old) = trace.last.insert(id, r)
                        {
                            let delta = (old[0] - r[0]).hypot(old[1] - r[1]);
                            if delta > 1. {
                                eprintln!("shell control={id} shift_pt={delta:.1}");
                            }
                        }
                    });
                });
            break;
        }
    }
    for child in &mut node.children {
        watch(child);
    }
}
