//! Dedicated wallet pages. The original route stays mounted in state, so
//! closing returns to the same account, coin page or address index.
use crate::{
    app::App,
    i18n::t,
    icons as I,
    theme::Tk,
    ui::{ic, icon_button},
};
use rune::{Cx, El, ScrollSpec, col, el, row, text};

const RAIL: f32 = 14.75;

#[derive(Clone, Copy)]
pub(super) struct Layout {
    rail: bool,
    transaction: bool,
    tree: bool,
    focused: bool,
    width: f32,
    pub split: bool,
    pad: f32,
}

impl Layout {
    pub fn new(a: &App, cx: &Cx<App>, tk: &Tk) -> Self {
        let w = cx.layout_size("sh-root").map_or(a.shell.window_w, |s| s[0]);
        let rail = w >= tk.r(70.);
        let width = w - if rail { tk.r(RAIL) } else { 0. };
        Self {
            rail,
            transaction: false,
            tree: false,
            focused: false,
            width,
            split: width >= tk.r(54.),
            pad: (width * 0.016).clamp(tk.r(1.), tk.r(1.45)),
        }
    }

    #[cfg(feature = "pro")]
    pub fn transaction(a: &App, cx: &Cx<App>, tk: &Tk) -> Self {
        let tree = super::detail::composing(a) && super::tree::visible(a, cx);
        let width = cx.layout_size("sh-root").map_or(a.shell.window_w, |s| s[0])
            - if super::detail::composing(a) {
                tk.r(if tree {
                    super::tree::WIDTH + 3.
                } else if crate::shell::nav_folded(a, cx) {
                    3.
                } else {
                    16.
                })
            } else {
                0.
            };
        Self {
            rail: false,
            transaction: true,
            tree,
            focused: false,
            width,
            split: width >= tk.r(57.),
            pad: (width * 0.027).clamp(tk.r(1.), tk.r(2.4)),
        }
    }

    #[cfg(feature = "pro")]
    pub fn composer(mut self, tk: &Tk) -> Self {
        self.focused = true;
        // Leave room for the amount editor and the full high-fee confirmation.
        self.split = self.width >= tk.r(61.);
        self
    }

    #[cfg(feature = "pro")]
    /// Room for three device tiles, including the labels and panel padding.
    pub fn wide_devices(self, tk: &Tk) -> bool {
        self.width >= tk.r(if self.split { 68. } else { 30. })
    }

    pub fn compact_row(self, tk: &Tk) -> bool {
        !self.split && self.width >= tk.r(35.)
    }

    /// The two halves stay in reading order on a narrow window.
    pub fn columns(self, tk: &Tk, primary: El, secondary: El) -> El {
        if self.split {
            row()
                .w_full()
                .items_start()
                .gap(tk.r(if self.transaction { 2.15 } else { 0.95 }))
                .child(
                    primary
                        .w(0.)
                        .min_w(0.)
                        .grow(if self.transaction { 1.19 } else { 1.32 }),
                )
                .child(secondary.w(0.).min_w(tk.r(20.5)).grow(1.))
        } else {
            col()
                .w_full()
                .gap(tk.r(1.5))
                .child(primary)
                .child(secondary)
        }
    }
}

pub(super) struct Page<'a> {
    pub key: &'static str,
    pub title: String,
    pub wallet: &'a str,
    pub network: &'a str,
    pub steps: &'a [(&'static str, &'static rune::Icon)],
    pub step: usize,
    pub content: El,
    pub actions: Vec<El>,
    pub close: fn(&mut App),
}

impl Page<'_> {
    fn identity(&self, tk: &Tk) -> El {
        let mut info = col().min_w(0.).shrink().gap(tk.r(0.1));
        if !self.wallet.is_empty() {
            info = info.child(
                text(self.wallet.to_owned())
                    .font(tk.tsm(600.))
                    .color(tk.fg)
                    .wrap_anywhere()
                    .w_full(),
            );
        }
        let network = if self.network.is_empty() {
            "Bitcoin".to_owned()
        } else {
            format!("Bitcoin · {}", self.network)
        };
        row()
            .center_y()
            .gap(tk.r(0.65))
            .min_w(0.)
            .shrink()
            .child(
                row()
                    .center()
                    .size(tk.r(2.1), tk.r(2.1))
                    .radius(tk.r(1.1))
                    .fill(tk.chart_btc)
                    .child(ic(&I::BITCOIN, tk.r(1.28), rune::Color::WHITE)),
            )
            .child(info.child(text(network).font(tk.txs(450.)).color(tk.muted_fg)))
    }

    fn rail(&self, tk: &Tk) -> El {
        let mut rail = col()
            .key("wallet-task-progress")
            .w(tk.r(RAIL))
            .h_full()
            .px(tk.r(0.6))
            .pt(tk.r(0.9))
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(row().w_full().px(tk.r(0.5)).child(self.identity(tk)))
            .child(el().h(tk.r(1.5)));
        for (i, (key, icon)) in self.steps.iter().enumerate() {
            let active = i == self.step;
            let done = i < self.step;
            let ink = if active {
                tk.sidebar_fg
            } else {
                tk.sidebar_muted_fg
            };
            let mut item = row()
                .w_full()
                .min_h(tk.r(2.25))
                .center_y()
                .gap(tk.r(0.65))
                .px(tk.r(0.65))
                .py(tk.r(0.4))
                .mb(tk.r(0.22))
                .radius(tk.r(0.4))
                .fill(if active {
                    tk.row_active
                } else {
                    rune::Color::TRANSPARENT
                })
                .child(ic(icon, tk.r(1.03), ink))
                .child(
                    text(t(key))
                        .font(tk.tsm(if active { 580. } else { 475. }))
                        .color(ink)
                        .wrap()
                        .grow(1.)
                        .w(0.),
                );
            if done {
                item = item.child(ic(&I::CHECK, tk.r(0.96), tk.good.text));
            }
            rail = rail.child(item);
        }
        rail
    }

    fn progress(&self, tk: &Tk, bars: bool) -> El {
        let count = format!("{} / {}", self.step + 1, self.steps.len());
        if !bars {
            return text(count).font(tk.txs(520.).mono()).color(tk.muted_fg);
        }
        let label = format!("{} · {count}", self.title);
        row()
            .key("wallet-task-progress")
            .label(label.clone())
            .help(label)
            .center_y()
            .gap(tk.r(0.3))
            .children((0..self.steps.len()).map(|i| {
                el().w(tk.r(1.65))
                    .h(tk.r(0.24))
                    .radius(tk.r(0.12))
                    .fill(if i <= self.step {
                        tk.chart_btc
                    } else {
                        tk.border
                    })
            }))
    }

    fn header(&self, tk: &Tk, layout: Layout) -> El {
        let inline = layout.transaction && (layout.split || layout.compact_row(tk));
        let mut group = col()
            .w_full()
            .gap(tk.r(if layout.split { 1.1 } else { 0.72 }));
        let mut head = row()
            .w_full()
            .center_y()
            .gap(tk.r(if layout.split { 1.1 } else { 0.75 }));
        if layout.tree {
            group = group.child(
                text(format!("{}  ·  Bitcoin  ·  {}", self.wallet, self.network))
                    .font(tk.txs(500.))
                    .color(tk.muted_fg)
                    .wrap_anywhere(),
            );
        } else if inline {
            head = head
                .child(
                    self.identity(tk)
                        .max_w(tk.r(if layout.split { 16. } else { 10.5 })),
                )
                .child(el().w(1.).h(tk.r(2.)).fill(tk.border));
        } else if !layout.rail {
            group = group.child(
                row()
                    .w_full()
                    .gap(tk.r(0.8))
                    .center_y()
                    .child(self.identity(tk))
                    .child(el().grow(1.))
                    .child(self.progress(tk, false)),
            );
        }
        let size = if layout.transaction && (layout.split || layout.focused) {
            1.45
        } else {
            1.28
        };
        head = head.child(
            text(self.title.clone())
                .role("heading")
                .level(1)
                .font(rune::TextStyle::new(tk.r(size), 630.).lh(tk.r(size + 0.38)))
                .color(tk.fg)
                .wrap()
                .grow(1.)
                .w(0.),
        );
        if inline || layout.tree {
            head = head.child(self.progress(
                tk,
                layout.split || (layout.focused && layout.width >= tk.r(42.)),
            ));
        }
        group = group.child(
            head.child(
                icon_button(tk, "wallet-task-close", &I::X, &t("common:actions.close"))
                    .on_press(self.close),
            ),
        );
        if layout.transaction {
            group = group.child(divider(tk));
        }
        group
    }

    pub fn render(self, tk: &Tk, layout: Layout) -> El {
        self.render_with_preview(tk, layout, None)
    }

    pub fn render_with_preview(self, tk: &Tk, layout: Layout, preview: Option<El>) -> El {
        let mut body = row()
            .key("wallet-workspace")
            .w_full()
            .min_h(0.)
            .grow(1.)
            .pr(tk.r(0.375))
            .pb(tk.r(0.375));
        if layout.rail {
            body = body.child(self.rail(tk));
        } else {
            body = body.pl(tk.r(0.375));
        }
        let header = self.header(tk, layout);
        let section = || {
            col()
                .w_full()
                .max_w(tk.r(if layout.focused && !layout.split {
                    48.
                } else if layout.transaction {
                    83.
                } else {
                    96.
                }))
                .px(layout.pad)
        };
        // The preview stays in view while a long recipient list or coin picker
        // scrolls. A short window can still scroll the preview independently.
        let split_preview = preview.is_some();
        let scroll = if let Some(preview) = preview {
            let pane = |key: String, child: El| {
                col()
                    .key(key)
                    .min_h(0.)
                    .h_full()
                    .min_w(0.)
                    .w(0.)
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(child.w_full().pb(layout.pad))
            };
            section()
                .min_h(0.)
                .grow(1.)
                .pt(layout.pad)
                .child(header)
                .child(
                    row()
                        .w_full()
                        .min_h(0.)
                        .grow(1.)
                        .mt(tk.r(1.4))
                        .gap(tk.r(2.))
                        .child(pane(format!("{}-body", self.key), self.content).grow(1.18))
                        .child(pane("wallet-task-viewport".into(), preview).grow(1.)),
                )
        } else {
            col()
                .key(format!("{}-body", self.key))
                .w_full()
                .min_h(0.)
                .grow(1.)
                .items_center()
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(
                    section()
                        .py(layout.pad)
                        .gap(
                            tk.r(if layout.transaction && (layout.split || layout.focused) {
                                1.55
                            } else {
                                1.05
                            }),
                        )
                        .child(header)
                        .child(self.content),
                )
        };
        let mut page = col()
            .key("app-main")
            .role("main")
            .label(self.title)
            .grow(1.)
            .min_w(0.)
            .h_full()
            .fill(tk.background)
            .border(1., tk.border)
            .border_layout()
            .clip_rounded(tk.r(1.))
            .child(
                col()
                    .key(if split_preview {
                        "wd-columns"
                    } else {
                        "wallet-task-viewport"
                    })
                    .w_full()
                    .min_h(0.)
                    .grow(1.)
                    .items_center()
                    .child(scroll),
            );
        if !self.actions.is_empty() {
            page = page.child(
                col()
                    .key("wallet-task-actions")
                    .w_full()
                    .items_center()
                    .border_sides([1., 0., 0., 0.], tk.border)
                    .child(
                        section().py(tk.r(0.76)).child(
                            row()
                                .w_full()
                                .gap(tk.r(0.55))
                                .center_y()
                                .justify_end()
                                .flex_wrap()
                                .children(self.actions),
                        ),
                    ),
            );
        }
        body.child(page)
    }
}

/// A labelled section inside a page, with no second page title or close control.
pub(super) fn heading(tk: &Tk, label: &str) -> El {
    text(label.to_owned())
        .font(tk.tbase(600.))
        .color(tk.fg)
        .role("heading")
        .level(2)
        .wrap()
        .w_full()
}

pub(super) fn divider(tk: &Tk) -> El {
    el().w_full().h(1.).fill(tk.border)
}
