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

// Keep the modal, its centering offset and the editor's breakpoints in sync.
pub(super) fn setup_width(tk: &Tk, window: f32) -> f32 {
    (window - tk.r(2.)).clamp(0., tk.r(68.))
}

#[derive(Clone, Copy)]
pub(super) struct Layout {
    embedded: bool,
    rail: bool,
    transaction: bool,
    focused: bool,
    simulation: bool,
    dialog: bool,
    pub width: f32,
    pub split: bool,
    pad: f32,
}

impl Layout {
    pub fn roomy_setup(self, tk: &Tk) -> bool {
        self.width >= tk.r(60.)
    }

    pub fn setup(a: &App, cx: &Cx<App>, tk: &Tk, simulation: bool) -> Self {
        let width = cx.layout_size("sh-root").map_or(a.shell.window_w, |s| s[0]);
        let dialog = super::pro::in_dialog(a);
        let width = setup_width(tk, width);
        Self {
            dialog,
            embedded: false,
            rail: false,
            transaction: false,
            focused: true,
            simulation,
            width,
            split: width >= tk.r(51.),
            pad: tk.r(1.),
        }
    }

    #[cfg(feature = "pro")]
    pub fn transaction(a: &App, cx: &Cx<App>, tk: &Tk) -> Self {
        let embedded = super::detail::navigable(a);

        let width = cx.layout_size("sh-root").map_or(a.shell.window_w, |s| s[0])
            - if embedded {
                crate::shell::sidebar::width(tk, crate::shell::nav_folded(a, cx))
            } else {
                0.
            };
        Self {
            embedded,
            rail: false,
            transaction: true,
            focused: false,
            simulation: false,
            dialog: false,
            width,
            split: width >= tk.r(57.),
            pad: if embedded {
                tk.page_pad()
            } else {
                (width * 0.027).clamp(tk.r(1.), tk.r(2.4))
            },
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
        if !self.transaction && self.width >= tk.r(44.) {
            row()
                .w_full()
                .gap(tk.r(1.))
                .child(primary.w(0.).min_w(0.).grow(1.))
                .child(secondary.w(0.).min_w(0.).grow(1.))
        } else if self.split {
            row()
                .w_full()
                .items_start()
                .gap(tk.r(2.15))
                .child(primary.w(0.).min_w(0.).grow(1.19))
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
    /// The wallet's own views, at the place they have on its other pages.
    pub nav: Option<El>,
    pub wallet: Option<El>,
    pub network: &'a str,
    pub script: Option<String>,
    pub steps: &'a [(&'static str, &'static rune::Icon)],
    pub step: usize,
    pub content: El,
    pub actions: Vec<El>,
    pub close: fn(&mut App),
}

impl Page<'_> {
    fn identity(&mut self, tk: &Tk) -> El {
        let mut info = col().min_w(0.).shrink().gap(tk.r(0.1));
        if let Some(wallet) = self.wallet.take() {
            info = info.child(wallet);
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

    fn rail(&mut self, tk: &Tk) -> El {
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

    fn header(&mut self, tk: &Tk, layout: Layout) -> El {
        if layout.embedded {
            let network = super::common::network_name(Some("bitcoin"), Some(self.network));
            let subtitle = self
                .script
                .take()
                .map_or_else(|| network.clone(), |kind| format!("{kind} · {network}"));
            let mut labels = col().w(0.).grow(1.).items_start();
            if let Some(wallet) = self.wallet.take() {
                labels = labels.child(wallet);
            }
            return row()
                .w_full()
                .center_y()
                .gap(tk.r(0.75))
                .child(
                    labels
                        .child(
                            text(self.title.clone())
                                .role("heading")
                                .level(1)
                                .font(tk.tlg(600.).lh(tk.r(1.4)))
                                .color(tk.fg)
                                .wrap(),
                        )
                        .child(text(subtitle).font(tk.txs(400.)).color(tk.muted_fg).wrap()),
                )
                .children(
                    (!self.steps.is_empty()).then(|| self.progress(tk, layout.width >= tk.r(42.))),
                )
                .child(
                    icon_button(tk, "wallet-task-close", &I::X, &t("common:actions.close"))
                        .on_press(self.close),
                );
        }
        let inline =
            (layout.transaction || layout.focused) && (layout.split || layout.compact_row(tk));
        let mut group = col()
            .w_full()
            .gap(tk.r(if layout.split { 1.1 } else { 0.72 }));
        let mut head = row()
            .w_full()
            .center_y()
            .gap(tk.r(if layout.split { 1.1 } else { 0.75 }));
        if inline {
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
                    .children((!self.steps.is_empty()).then(|| self.progress(tk, false))),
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
        if inline && !self.steps.is_empty() {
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

    fn setup_frame(self, tk: &Tk, layout: Layout) -> El {
        let roomy = layout.roomy_setup(tk);
        let inset = tk.r(if roomy {
            2.5
        } else if layout.split {
            1.6
        } else {
            1.1
        });
        let mut meta = row().center_y().gap(tk.r(0.65)).flex_wrap().child(
            text(super::common::network_name(
                Some("bitcoin"),
                Some(self.network),
            ))
            .font(tk.txs(450.))
            .color(tk.muted_fg),
        );
        if layout.simulation {
            meta = meta.child(
                crate::ui::tag(tk, tk.warn.text, None, t("connections:pro.simulationBadge"))
                    .help(t("connections:pro.simulation")),
            );
        }
        let header = row()
            .w_full()
            .center_y()
            .gap(tk.r(0.85))
            .px(inset)
            .py(tk.r(if roomy { 1.45 } else { 1.15 }))
            .child(
                col()
                    .w(0.)
                    .grow(1.)
                    .gap(tk.r(0.22))
                    .child(
                        text(self.title.clone())
                            .role("heading")
                            .level(1)
                            .font(tk.txl(620.))
                            .color(tk.fg)
                            .wrap(),
                    )
                    .child(meta),
            )
            .children((!self.steps.is_empty()).then(|| self.progress(tk, false)))
            .child(
                icon_button(tk, "wallet-task-close", &I::X, &t("common:actions.close"))
                    .on_press(self.close),
            );
        let mut frame = crate::ui::surface(tk)
            .key("wallet-task-viewport")
            .w_full()
            .max_w(layout.width)
            .min_h(0.)
            .shrink()
            .clip_rounded(tk.r(1.))
            .child(header)
            .child(divider(tk))
            .child(
                col()
                    .key(format!("{}-body", self.key))
                    .w_full()
                    .min_h(0.)
                    .shrink()
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(
                        self.content
                            .px(inset)
                            .py(tk.r(if roomy { 1.85 } else { 1.5 })),
                    ),
            );
        let mut actions = self.actions.into_iter();
        if let Some(back) = actions.next() {
            frame = frame.child(el().grow(1.)).child(divider(tk)).child(
                row()
                    .key("wallet-task-actions")
                    .w_full()
                    .center_y()
                    .flex_wrap()
                    .gap(tk.r(0.55))
                    .px(inset)
                    .py(tk.r(1.))
                    .child(back)
                    .child(el().grow(1.))
                    .children(actions),
            );
        }
        if layout.dialog {
            return frame.label(self.title);
        }
        row()
            .key("wallet-workspace")
            .w_full()
            .min_h(0.)
            .grow(1.)
            .child(
                col()
                    .key("app-main")
                    .role("main")
                    .label(self.title)
                    .w_full()
                    .h_full()
                    .min_h(0.)
                    .center()
                    .padding(tk.r(1.))
                    .fill(tk.background)
                    .child(frame),
            )
    }

    pub fn render_with_preview(mut self, tk: &Tk, layout: Layout, preview: Option<El>) -> El {
        if !layout.transaction && layout.focused {
            return self.setup_frame(tk, layout);
        }
        let mut body = row()
            .key("wallet-workspace")
            .w_full()
            .min_h(0.)
            .grow(1.)
            .pr(tk.r(0.375))
            .pb(tk.r(0.375));
        if layout.rail {
            body = body.child(self.rail(tk));
        } else if !layout.embedded {
            body = body.pl(tk.r(0.375));
        }
        let header = self.header(tk, layout);
        let nav = self.nav.take();
        let top = if nav.is_some() {
            tk.section_gap()
        } else {
            layout.pad
        };
        let section = || {
            if layout.embedded {
                return col().w_full().px(layout.pad);
            }
            col()
                .w_full()
                .max_w(tk.r(if self.steps.is_empty() {
                    64.
                } else if layout.focused && !layout.split {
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
            section().min_h(0.).grow(1.).pt(top).child(header).child(
                row()
                    .w_full()
                    .min_h(0.)
                    .grow(1.)
                    .mt(if layout.embedded {
                        tk.section_gap()
                    } else {
                        tk.r(1.4)
                    })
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
                        .pt(top)
                        .pb(layout.pad)
                        .gap(if layout.embedded {
                            tk.section_gap()
                        } else if layout.transaction && (layout.split || layout.focused) {
                            tk.r(1.55)
                        } else {
                            tk.r(1.05)
                        })
                        .child(header)
                        .child(if layout.embedded {
                            self.content
                                .max_w(tk.r(if self.steps.is_empty() { 64. } else { 83. }))
                        } else {
                            self.content
                        }),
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
            .children(nav.map(|nav| nav.px(layout.pad).pt(layout.pad)))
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
        if !layout.embedded {
            return body.child(page);
        }
        // `Tk::page_pad` follows this row, so the views keep their place when
        // Send or Receive opens.
        body.child(
            row()
                .key("page-dock-row")
                .grow(1.)
                .min_w(0.)
                .h_full()
                .child(page),
        )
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
