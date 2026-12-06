//! Inline feedback every area shares: error lines, tinted boxes and icon notes, so a failure or
//! an attention line reads the same on every screen.

use rune::{Color, El, Icon, col, row, text};

use crate::theme::Tk;
use crate::ui::ic;

/// An error line under a form or a section (`text-sm text-destructive`, `role="alert"`).
pub fn error_line(tk: &Tk, s: impl Into<String>) -> El {
    text(s.into())
        .font(tk.tsm(400.0))
        .color(tk.destructive)
        .wrap()
        .w_full()
        .role("alert")
}

/// A field's error under its control (`text-xs text-destructive`). `alert` announces it; a
/// field whose control already names the error passes false.
pub fn field_error(tk: &Tk, s: impl Into<String>, alert: bool) -> El {
    let e = text(s.into())
        .font(tk.txs(400.0))
        .color(tk.destructive)
        .wrap();
    if alert { e.role("alert") } else { e }
}

/// A box in a tint (`rounded-md border px-3 py-2`): `fill` and a 1 px `border`. Children and
/// any gap are the caller's.
pub fn tinted_box(tk: &Tk, fill: Color, border: Color) -> El {
    col()
        .w_full()
        .min_w(0.0)
        .px(tk.r(0.75))
        .py(tk.r(0.5))
        .radius(tk.r(0.375))
        .fill(fill)
        .border(1.0, border)
        .border_layout()
}

/// The destructive tint (`bg-destructive/10 border-destructive/40`): (fill, border).
pub fn destructive_tint(tk: &Tk) -> (Color, Color) {
    (tk.destructive.alpha(0.1), tk.destructive.alpha(0.4))
}

/// A failure in a destructive box (`role="alert"`, `text-sm`).
pub fn error_box(tk: &Tk, s: impl Into<String>) -> El {
    let (fill, border) = destructive_tint(tk);
    tinted_box(tk, fill, border).role("alert").child(
        text(s.into())
            .font(tk.tsm(400.0))
            .color(tk.destructive)
            .wrap()
            .w_full(),
    )
}

/// A 0.875 rem glyph beside a wrapping `text-xs` sentence (`flex items-start gap-2`), the glyph
/// on the first line's centre.
pub fn icon_note(
    tk: &Tk,
    glyph: &'static Icon,
    glyph_ink: Color,
    ink: Color,
    s: impl Into<String>,
) -> El {
    row()
        .w_full()
        .gap(tk.r(0.5))
        .items_start()
        .child(ic(glyph, tk.r(0.875), glyph_ink).mt(tk.r(0.125)))
        .child(
            text(s.into())
                .font(tk.txs(400.0).lh(tk.r(1.125)))
                .color(ink)
                .wrap()
                .grow(1.0)
                .min_w(0.0),
        )
}

/// The "nothing needs you" state every screen shares: a check in a soft emerald circle, a
/// heading and a muted line, centred in at least `min_h` of free space without a card around
/// it, with an optional quiet action (a "Check again") under the text.
pub fn all_clear(
    tk: &Tk,
    key: &str,
    title: String,
    body: String,
    action: Option<El>,
    min_h: f32,
) -> El {
    let ok = crate::review::kit::tw(if tk.dark {
        "emerald-400"
    } else {
        "emerald-600"
    });
    let mut inner = col()
        .w_full()
        .max_w(tk.r(32.0))
        .items_center()
        .gap(tk.r(0.5))
        .child(
            row()
                .size(tk.r(3.0), tk.r(3.0))
                .radius(tk.r(1.5))
                .center()
                .fill(ok.alpha(0.12))
                .mb(tk.r(0.5))
                .child(ic(&crate::icons::CIRCLE_CHECK, tk.r(1.5), ok)),
        )
        .child(
            text(title)
                .font(tk.tbase(600.0))
                .color(tk.fg)
                .align(rune::Align::Center)
                .role("heading")
                .level(2),
        )
        .child(
            text(body)
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .wrap()
                .align(rune::Align::Center),
        );
    if let Some(a) = action {
        inner = inner.child(row().mt(tk.r(0.5)).child(a));
    }
    col()
        .key(key.to_owned())
        .w_full()
        .min_h(min_h)
        .center()
        .role("status")
        .child(inner)
}

/// The free height of the page area under the title bar, for a centred [`all_clear`]; `above`
/// is what the page draws over it.
pub fn free_height(app: &crate::app::App, tk: &Tk, above: f32) -> f32 {
    let win_h = if app.shell.window_h > 0.0 {
        app.shell.window_h
    } else {
        900.0
    };
    (win_h - crate::shell::window_top_inset() - 2.0 * tk.page_pad() - tk.r(4.0) - above)
        .max(tk.r(16.0))
}
