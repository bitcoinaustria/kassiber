//! Shared appearance for Rune Kit fields and editors with custom content.
//! The parent draws the focus ring so a clipped editor or scroll viewport
//! can keep its own hit target and keyboard behaviour.
use crate::theme::Tk;
use rune::{Color, El, Shadow, TextEdit, TextStyle, row};
use rune_kit::{FieldMetrics, Kit, TextAreaMetrics, TextInput};

const FOCUS: f32 = 1.5;

fn radius(tk: &Tk) -> f32 {
    tk.r(0.5625)
}
fn surface(tk: &Tk) -> Color {
    tk.fg.alpha(if tk.dark { 0.064 } else { 0.036 })
}
fn hover(tk: &Tk) -> Color {
    tk.fg.alpha(if tk.dark { 0.036 } else { 0.025 })
}
fn stroke(tk: &Tk) -> Color {
    tk.fg.alpha(if tk.dark { 0.135 } else { 0.16 })
}
fn focus(tk: &Tk) -> Color {
    tk.fg.alpha(if tk.dark { 0.64 } else { 0.58 })
}

/// Native inputs use the kit's built-in focus, validation and disabled states.
pub fn form_kit(tk: &Tk) -> Kit {
    let mut k = tk.kit();
    k.c.bg_base = surface(tk);
    k.c.hover = hover(tk);
    k.c.text_faint = tk.muted_fg;
    k.c.icon_muted = tk.muted_fg;
    k.c.border_focus = focus(tk);
    k.c.danger.fg = tk.destructive;
    k.invalid_text = false;
    k.ty.ui = tk.tsm(400.);
    k.ty.ui_compact = k.ty.ui;
    k.metrics.field = Some(FieldMetrics {
        height: tk.r(2.25),
        large_height: tk.r(2.5),
        padding_x: tk.r(0.75),
        radius: radius(tk),
        focus_width: FOCUS,
        focus_offset: -FOCUS,
    });
    k.metrics.text_area = Some(area(tk, k.ty.ui));
    // An empty layer list falls back to the kit's button shadows.
    k.elevation = k.elevation.with_input(vec![Shadow {
        color: Color::TRANSPARENT,
        ..Default::default()
    }]);
    k
}

pub fn area(tk: &Tk, style: TextStyle) -> TextAreaMetrics {
    TextAreaMetrics {
        style: style.lh(tk.r(1.25)),
        padding: tk.r(0.75),
    }
}

/// Add the same resting edge to kit inputs and custom frames.
pub fn field(tk: &Tk, e: El) -> El {
    e.radius(radius(tk)).border(1., stroke(tk))
}

pub fn focused_frame(tk: &Tk, e: El) -> El {
    e.focus_within_ring(FOCUS, -FOCUS, focus(tk))
}

pub fn frame(tk: &Tk, e: El) -> El {
    focused_frame(tk, field(tk, e).fill(surface(tk)).hover(hover(tk)))
}

/// Editable counterpart to the app search row. Keep the same icon, inset,
/// typography and hover surface while retaining local keyboard handling.
pub(crate) fn search_input(tk: &Tk, input: TextInput) -> El {
    let mut kit = form_kit(tk);
    kit.c.icon_muted = tk.sidebar_muted_fg;
    kit.c.text_faint = tk.sidebar_muted_fg;
    if let Some(metrics) = &mut kit.metrics.field {
        metrics.padding_x = tk.r(0.5);
    }
    let field = input
        .plain()
        .height(tk.r(2.))
        .leading_icon(&crate::icons::SEARCH)
        .leading_icon_size(tk.r(1.))
        .text_style(tk.tsm(500.))
        .build(&kit)
        .radius(tk.r(0.375))
        .hover(tk.row_hover);
    focused_frame(tk, field)
}

/// Match the same search row for custom editors with their own focus and event handlers.
pub(crate) fn search_frame(tk: &Tk) -> El {
    focused_frame(tk, row())
        .h(tk.r(2.))
        .center_y()
        .gap(tk.r(0.5))
        .px(tk.r(0.5))
        .radius(tk.r(0.375))
        .hover(tk.row_hover)
        .child(crate::ui::ic(&crate::icons::SEARCH, tk.r(1.), tk.sidebar_muted_fg).a11y_hidden())
}

/// Kit draws the clear affordance but the caller owns the edit and pagination.
/// Clearing must run the same filter update as typing a new query.
pub fn clearable_search<S: 'static>(
    edit: &TextEdit,
    access: fn(&mut S) -> &mut TextEdit,
    changed: Option<fn(&mut S)>,
) -> TextInput {
    let mut input = TextInput::new(edit).on_edit(access);
    if let Some(update) = changed {
        input = input.on_change(move |s: &mut S, _| update(s));
    }
    if edit.text.is_empty() {
        return input;
    }
    input
        .clear_button()
        .clear_button_label(crate::i18n::t("common:actions.reset"))
        .on_action(move |s: &mut S, _| {
            *access(s) = TextEdit::default();
            if let Some(update) = changed {
                update(s);
            }
        })
}

pub fn editor(tk: &Tk, e: El) -> El {
    frame(tk, e)
        .border_layout()
        .clip_rounded(radius(tk))
        .min_w(0.)
}

/// The popup still owns the trigger's label, expanded state and navigation.
pub fn select(tk: &Tk) -> El {
    frame(tk, row()).px(tk.r(0.75)).gap(tk.r(0.5)).center_y()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_a_search_restarts_pagination_and_removes_the_button() {
        struct Filter {
            query: TextEdit,
            page: usize,
        }
        fn view(s: &Filter, _: &mut rune::Cx<Filter>) -> El {
            let tk = Tk::new(true, 1.);
            let input = clearable_search(
                &s.query,
                |f: &mut Filter| &mut f.query,
                Some(|f: &mut Filter| f.page = 0),
            )
            .label("Filter");
            search_input(&tk, input).key("filter")
        }
        let size = (320., 60.);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "search",
            size,
            || Filter {
                query: TextEdit::new("Wien"),
                page: 5,
            },
            view,
        ))
        .headless_runtime(size, rune::Env::new(true, 1.));
        rt.frame(1. / 60.);
        let (x, y) = rt.find("action").expect("clear button");
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1. / 60.);
        assert!(rt.state.query.text.is_empty());
        assert_eq!(rt.state.page, 0);
        assert!(rt.find("action").is_none());
    }

    #[test]
    fn kit_and_custom_controls_share_scaled_geometry_and_focus() {
        for dark in [false, true] {
            for scale in [0.85, 1., 1.5] {
                let tk = Tk::new(dark, scale);
                let k = form_kit(&tk);
                let m = k.metrics.field.unwrap();
                assert_eq!(m.radius, radius(&tk));
                assert_eq!(m.padding_x, k.metrics.text_area.unwrap().padding);
                assert_eq!(m.height, 36. * scale);
                assert_eq!(m.focus_width, -m.focus_offset);
                assert_eq!(k.c.border_focus, focus(&tk));
                assert_eq!(k.c.danger.fg, tk.destructive);
                assert!(k.c.border_focus.a > stroke(&tk).a);
            }
        }
    }
}
