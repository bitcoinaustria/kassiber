//! Shared two-leg layout. Callers supply outgoing first, including on sales.
//! Keeping the order in the tree also preserves it for assistive technology.
use super::ic;
use crate::{icons as I, theme::Tk};
use rune::{El, col, row};

#[derive(Clone, Copy)]
pub enum Size {
    Detail,
    List,
}

impl Size {
    pub fn leg(
        self,
        tk: &Tk,
        icon: El,
        name: Option<El>,
        amount: String,
        hidden: bool,
        note: Option<El>,
    ) -> El {
        let (gap, style) = match self {
            Self::Detail => (0.75, tk.txl(600.)),
            Self::List => (0.5, tk.tsm(500.)),
        };
        row().min_w(0.).center_y().gap(tk.r(gap)).child(icon).child(
            col()
                .min_w(0.)
                .shrink()
                .gap(tk.r(0.125))
                .children(name)
                .child(super::sensitive(amount, style.features("'tnum' 1"), tk.fg, hidden).wrap())
                .children(note),
        )
    }

    pub fn flow(self, tk: &Tk, from: El, to: El, horizontal: bool) -> El {
        // Fill only the space left by the amount. Long values take priority.
        let from = if horizontal {
            from.child(
                rune::el()
                    .grow(1.)
                    .h(1.)
                    .fill(tk.muted_fg.alpha(0.35))
                    .group_fill(tk.sky.solid)
                    .a11y_hidden(),
            )
        } else {
            from
        };
        self.slots(tk, from, to, horizontal)
    }

    /// Also used by editors whose legs include their own buttons and borders.
    pub fn slots(self, tk: &Tk, from: El, to: El, horizontal: bool) -> El {
        if !horizontal {
            return col()
                .w_full()
                .gap(tk.r(0.375))
                .child(from)
                .child(
                    ic(&I::ARROW_DOWN, tk.r(1.), tk.muted_fg)
                        .group_color(tk.sky.text)
                        .a11y_hidden(),
                )
                .child(to);
        }
        self.slots_with_minimum(tk, from, to, 0.)
    }

    /// Side by side. A list lays its narrow pairs out itself, with the link between them.
    pub fn slots_with_minimum(self, tk: &Tk, from: El, to: El, minimum: f32) -> El {
        let (gap, arrow) = match self {
            Self::Detail => (1., 1.25),
            Self::List => (0.65, 1.),
        };
        row()
            .w_full()
            .center_y()
            .gap(tk.r(gap))
            .child(from.min_w(minimum).w(0.).grow(1.))
            .child(
                row().center().child(
                    ic(&I::ARROW_RIGHT, tk.r(arrow), tk.muted_fg)
                        .group_color(tk.sky.text)
                        .a11y_hidden(),
                ),
            )
            .child(to.min_w(0.).w(0.).grow(1.))
    }
}

/// Keep the route together when the date and controls need a separate line.
pub fn line(tk: &Tk, meta: El, flow: El, trailing: El, wide: bool) -> El {
    if wide {
        row()
            .w(0.)
            .grow(1.)
            .center_y()
            .gap(tk.r(1.))
            .child(meta)
            .child(flow.min_w(0.).w(0.).grow(1.))
            .child(trailing)
    } else {
        col()
            .w(0.)
            .grow(1.)
            .gap(tk.r(0.5))
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(tk.r(0.5))
                    .flex_wrap()
                    .child(meta)
                    .child(trailing),
            )
            .child(flow)
    }
}
