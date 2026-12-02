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
