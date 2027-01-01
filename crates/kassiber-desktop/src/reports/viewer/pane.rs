//! Document controls shared by chat attachments and live report previews.
use crate::{
    app::App,
    i18n::t,
    icons as I,
    theme::Tk,
    ui::button::{Variant, icon_button},
};
use rune::{Drag, El, Key, KeyEvent, Phase, Tx, el, row};

#[derive(Default)]
pub(crate) struct Split {
    pub ratio: Option<f32>,
    drag: f32,
    pub maximized: bool,
}

pub(crate) struct Divider {
    pub left: f32,
    pub min: f32,
    pub max: f32,
    pub width: f32,
    pub initial: f32,
}

impl Divider {
    pub fn handle(
        self,
        tk: &Tk,
        key: &'static str,
        label: &'static str,
        state: fn(&mut App) -> &mut Split,
    ) -> El {
        let Self {
            left,
            min,
            max,
            width,
            initial,
        } = self;
        let step = tk.r(1.5);
        el().key(key)
            .absolute(left - tk.r(0.375), 0.)
            .w(tk.r(0.75))
            .h_full()
            .role("separator")
            .focusable(true)
            .label(t(label))
            .cursor(rune::Cursor::ResizeColumn)
            .on_drag(move |a: &mut App, d: &mut Drag, tx: &mut Tx| {
                let tabs = state(a);
                match d.phase {
                    Phase::Down => tabs.drag = left,
                    Phase::Move | Phase::Up => {
                        tx.instant();
                        tabs.ratio = Some((tabs.drag + d.dx).clamp(min, max) / width);
                    }
                }
            })
            .on_double_press(move |a: &mut App, tx: &mut Tx| {
                tx.instant();
                state(a).ratio = None;
            })
            .on_key(move |a: &mut App, ev: &KeyEvent, tx: &mut Tx| {
                let next = match ev.key {
                    Key::Left => left - step,
                    Key::Right => left + step,
                    Key::Home => min,
                    Key::End => max,
                    Key::Enter => initial,
                    _ => return false,
                };
                tx.instant();
                state(a).ratio = Some(next.clamp(min, max) / width);
                true
            })
            .child(
                el().w(1.)
                    .h_full()
                    .ml(tk.r(0.375))
                    .fill(tk.border)
                    .hover(tk.ring),
            )
    }
}

pub(crate) fn bar(tk: &Tk) -> El {
    row()
        .w_full()
        .h(tk.r(2.5))
        .shrink_by(0.)
        .center_y()
        .px(tk.r(0.5))
        .gap(tk.r(0.25))
        .border_sides([0., 0., 1., 0.], tk.border)
}

pub(crate) fn maximize(tk: &Tk, key: &'static str, maximized: bool, restore: &str) -> El {
    let (glyph, label) = if maximized {
        (&I::MINIMIZE_2, restore)
    } else {
        (&I::MAXIMIZE_2, "assistant:pdf.maximize")
    };
    icon_button(
        tk,
        key,
        Variant::Ghost,
        tk.r(1.75),
        glyph,
        tk.r(0.875),
        t(label),
    )
}
