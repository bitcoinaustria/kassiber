//! Shared presentation for wallet derivation pages and the Key Exposure report.
//! Each caller owns its data, disclosure, copy permissions and row action.
use crate::{
    i18n::t,
    icons as I,
    theme::Tk,
    ui::{ic, reveal::Reveal, sensitive},
};
use rune::{Color, El, col, row, text};

pub fn toolbar(
    tk: &Tk,
    expanded: bool,
    icon: El,
    title: String,
    count: String,
    label: String,
) -> El {
    row()
        .w_full()
        .px(if expanded { 0. } else { tk.card_pad() })
        .pt(if expanded { 0. } else { tk.r(0.5) })
        .pb(tk.r(0.5))
        .flex_wrap()
        .gap(tk.r(0.5))
        .center_y()
        .child(
            row()
                .gap(tk.r(0.375))
                .center_y()
                .role("heading")
                .level(2)
                .label(label)
                .child(icon.a11y_hidden())
                .child(text(title).font(tk.txs(600.)).color(tk.fg))
                .child(
                    text(count)
                        .font(tk.txs(500.).features("'tnum' 1"))
                        .color(tk.muted_fg),
                ),
        )
}

pub fn line(tk: &Tk, summary: El, copy: Option<El>) -> El {
    row()
        .reveal_group()
        .w_full()
        .pr(tk.r(0.75))
        .gap(tk.r(0.25))
        .center_y()
        .child(summary)
        .children(copy.map(El::reveal_hint))
}

pub fn wide(tk: &Tk, width: f32) -> bool {
    width >= tk.r(45.)
}

pub struct Row {
    pub index: Option<String>,
    pub address: El,
    pub meta: Option<String>,
    pub marker: El,
    pub status: String,
    pub amount: El,
    /// None for copy-only rows, false for a closed row or a dialog.
    pub disclosure: Option<bool>,
}

impl Row {
    pub fn view(self, tk: &Tk, wide: bool) -> El {
        self.with_column(tk, wide, None, |el| el)
    }

    /// The extra column has its own action. Keep it outside the address
    /// button so opening evidence can never start wallet inspection.
    pub fn with_column(
        self,
        tk: &Tk,
        wide: bool,
        column: Option<El>,
        action: impl FnOnce(El) -> El,
    ) -> El {
        let status = row()
            .center_y()
            .min_w(0.)
            .gap(tk.r(0.5))
            .child(self.marker.a11y_hidden())
            .child(
                text(self.status)
                    .font(tk.txs(400.))
                    .color(tk.fg)
                    .wrap()
                    .min_w(0.),
            );
        let (below, beside) = if wide {
            (
                None,
                Some(status.w(tk.r(if column.is_some() {
                    7.
                } else if self.index.is_some() {
                    10.
                } else {
                    13.
                }))),
            )
        } else {
            (Some(status), None)
        };
        let mut content = row()
            .grow(1.)
            .min_w(0.)
            .pl(tk.card_pad())
            .pr(tk.r(0.5))
            .py(tk.r(0.625))
            .gap(tk.r(if wide { 0.75 } else { 0.5 }))
            .center_y();
        if let Some(index) = self.index {
            content = content.child(
                text(index)
                    .font(tk.txs(500.).mono())
                    .color(tk.muted_fg)
                    .group_color(tk.sky.text)
                    .min_w(tk.r(if wide { 3. } else { 1.75 }))
                    .single_line(),
            );
        }
        let mut identity = col()
            .grow(1.)
            .w(0.)
            .min_w(0.)
            .gap(tk.r(0.125))
            .child(self.address)
            .children(below);
        if let Some(meta) = self.meta {
            identity = identity.child(
                text(meta)
                    .font(tk.txs(400.))
                    .color(tk.muted_fg)
                    .wrap_anywhere()
                    .min_w(0.),
            );
        }
        content = content.child(identity).children(beside);
        let amount = row()
            .w(tk.r(9.))
            .min_w(tk.r(6.))
            .justify_end()
            .child(self.amount);
        let mut trailing = None;
        if let Some(extra) = column {
            trailing = Some((extra, amount));
        } else {
            content = content.child(amount);
        }
        if let Some(open) = self.disclosure {
            content = content
                .role("button")
                .focusable(true)
                .hover(tk.muted.alpha(0.35))
                .cursor(rune::Cursor::Pointer)
                .focus_highlight(tk.muted.alpha(0.35))
                .children(trailing.is_none().then(|| {
                    ic(
                        if open {
                            &I::CHEVRON_DOWN
                        } else {
                            &I::CHEVRON_RIGHT
                        },
                        tk.r(1.),
                        tk.muted_fg,
                    )
                    .group_color(tk.sky.text)
                    .reveal_hint()
                    .a11y_hidden()
                }));
        }
        let content = action(content);
        if let Some((extra, amount)) = trailing {
            row()
                .grow(1.)
                .min_w(0.)
                .center_y()
                .gap(tk.r(0.5))
                .pr(tk.r(0.5))
                .child(content)
                .child(extra)
                .child(amount)
        } else {
            content
        }
    }
}

pub fn compact(tk: &Tk, addr: &str, ink: Color, hide: bool) -> El {
    address_text(
        super::short(addr),
        tk.tsm(500.).mono(),
        ink,
        hide,
        Some(super::grouped(addr)),
    )
}

/// An address (or another chain identifier: outpoint, script, key) as text: a blurred mask
/// named "Hidden address" while amounts and addresses are hidden (Settings → Privacy), else
/// with the whole value on hover when `full` is given.
pub fn address_text(
    shown: String,
    style: rune::TextStyle,
    ink: Color,
    hide: bool,
    full: Option<String>,
) -> El {
    if hide {
        // The masked text replaces the address: nothing of it reaches the screen or the
        // accessibility tree.
        let mask: String = shown
            .chars()
            .map(|c| if c == '…' { c } else { '•' })
            .collect();
        return sensitive(mask, style, ink, true)
            .label(t("common:privacy.hiddenAddress"))
            .single_line()
            .truncate()
            .min_w(0.0);
    }
    let el = text(shown)
        .font(style)
        .color(ink)
        .single_line()
        .truncate()
        .min_w(0.0);
    match full {
        Some(f) => el.help(f),
        None => el,
    }
}
