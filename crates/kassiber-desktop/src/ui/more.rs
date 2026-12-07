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

#[cfg(test)]
mod tests {
    use rune::{ScrollSpec, col};

    use super::*;

    const ROW: f32 = 20.0;
    const ALL: usize = 100;

    fn shown(a: &App) -> usize {
        a.review.tools.limit.min(ALL)
    }

    fn more(a: &mut App) {
        if a.review.tools.limit < ALL {
            a.review.tools.limit += 25;
        }
    }

    fn at_end(a: &mut App) -> &mut bool {
        &mut a.review.tools.at_end
    }

    fn rows(a: &App) -> El {
        let mut list = col().w_full();
        for i in 0..shown(a) {
            list = list.child(el().key(format!("r{i}")).w_full().h(ROW));
        }
        list
    }

    fn start(view: fn(&App, &mut rune::Cx<App>) -> El) -> rune::Runtime<App> {
        fn app() -> App {
            let mut a = crate::app::tests::quiet_app();
            a.review.tools.limit = 25;
            a
        }
        let mut rt = rune::App::new(rune::AppSpec::new("more", (400.0, 800.0), app, view))
            .headless_runtime((400.0, 800.0), rune::Env::new(true, 1.0));
        for _ in 0..6 {
            rt.frame(1.0 / 60.0);
        }
        rt
    }

    /// A list in the page shows more until its end is off screen, without a scroll.
    #[test]
    fn a_page_list_fills_the_window() {
        let rt = start(|a, _| {
            let list = rows(a).child(end("t", shown(a), more));
            col()
                .w_full()
                .h_full()
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(list)
        });
        // 800 pt hold 40 rows: two pages more, and no further.
        assert_eq!(shown(&rt.state), 50);
    }

    /// A list in its own short viewport: its end is inside the window but clipped, so nothing
    /// loads until the viewport is scrolled to its end.
    #[test]
    fn a_list_in_a_viewport_loads_at_its_end_only() {
        let mut rt = start(|a, _| {
            let list = rows(a).child(end_in("t", shown(a), at_end, more));
            let viewport = col()
                .key("vp")
                .w_full()
                .h(200.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(list);
            col().w_full().child(watch(viewport, at_end, more))
        });
        assert_eq!(shown(&rt.state), 25, "the clipped end is not in view");
        for _ in 0..20 {
            rt.wheel(200.0, 100.0, -400.0);
            rt.frame(1.0 / 60.0);
        }
        assert!(shown(&rt.state) > 25, "the viewport's end shows more");
    }
}
