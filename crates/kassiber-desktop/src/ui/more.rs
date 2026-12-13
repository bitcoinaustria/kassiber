//! Long lists show more as their end scrolls into view, with no "Show more" button: a marker
//! after the last row (the web's `IntersectionObserver` on a sentinel) asks for the next rows,
//! read already or still with the daemon.
//!
//! `more` shows the next rows when there are any and does nothing otherwise (a page already
//! being read included), so a second report while one is out costs nothing.

use rune::{El, Tx, el};

use crate::app::App;

/// The marker after a list's last row, for a list in the page's scroll: once it is on screen,
/// `more` runs. Keyed by `shown` (the rows the list holds now), so after each page a marker still
/// on screen (a list shorter than the window) is a new element and reports again, until the
/// window is full or the list has nothing more.
pub fn end(key: &str, shown: usize, more: fn(&mut App)) -> El {
    marker(key, shown).on_visible(move |a: &mut App, on: bool, _: &mut Tx| {
        if on {
            more(a);
        }
    })
}

/// [`end`] for a list in its own scroll viewport. On screen in the window is not in view there
/// (the viewport clips it), so this marker asks only while the viewport stands at its end, as
/// [`watch`] keeps it in `at_end`.
pub fn end_in(
    key: &str,
    shown: usize,
    at_end: fn(&mut App) -> &mut bool,
    more: fn(&mut App),
) -> El {
    marker(key, shown).on_visible(move |a: &mut App, on: bool, _: &mut Tx| {
        if on && *at_end(a) {
            more(a);
        }
    })
}

/// The scroll viewport holding an [`end_in`] list: keeps whether it stands at its end in
/// `at_end`, and reaching the end shows more.
pub fn watch(viewport: El, at_end: fn(&mut App) -> &mut bool, more: fn(&mut App)) -> El {
    viewport.on_at_bottom(move |a: &mut App, at: bool| {
        *at_end(a) = at;
        if at {
            more(a);
        }
    })
}

/// One point tall: an element with no height is never on screen.
fn marker(key: &str, shown: usize) -> El {
    el().key(format!("{key}-end-{shown}"))
        .w_full()
        .h(1.0)
        .a11y_hidden()
}
