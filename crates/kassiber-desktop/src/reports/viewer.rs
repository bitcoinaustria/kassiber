//! Display only the sealed report layout returned to the current request.
use super::ledger::common::tnum;
use crate::app::{App, Reply, Ticket};
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Variant, icon_button};
use rune::{Color, Cx, El, Image, Shadow, col, el, row, text};
use rune_kit::{ScrollBar, ScrollBarStyle};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Zoom {
    #[default]
    Auto,
    Fit,
    Width,
    Percent(u16),
}

pub(crate) struct Viewer {
    pub(super) page: u64,
    ticket: Option<Ticket>,
    collateral: Option<String>,
    /// The transactions a final preview was refused for.
    pub(super) quarantine: Option<super::report::Quarantine>,
    /// The report to offer as a draft beside them.
    pub(super) draft: Option<super::report::Draft>,
    sheets: Vec<Sheet>,
    detail: Option<(u64, Image)>,
    layout: Option<Layout>,
    status_pending: bool,
    jump: u64,
    awaiting_redraw: bool,
    pub zoom: Zoom,
    displayed_pct: std::cell::Cell<u16>,
}
struct Sheet {
    drawing: std::sync::Arc<[u8]>,
    image: Image,
    number: u64,
    aspect: f32,
    natural_width: f32,
}
#[derive(Clone)]
struct Layout {
    aspect: f32,
    natural_width: f32,
    pages: u64,
    language: &'static str,
    draft: bool,
    provisional: bool,
    period_open: bool,
    incomplete_coverage: bool,
    missing_rates: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct Controls {
    pub close: fn(&mut App),
    pub request: fn(&mut App, u64),
    pub zoom: fn(&mut App, Zoom),
    pub visible: fn(&mut App, u64),
}
pub(crate) fn view_box(svg: &str) -> Option<(f32, f32)> {
    let i = svg.find("viewBox=\"")? + 9;
    let rest = &svg[i..];
    let v: Vec<f32> = rest[..rest.find('"')?]
        .split([' ', ','])
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse().ok())
        .collect();
    (v.len() == 4 && v[2..].iter().all(|x| x.is_finite() && *x > 0.0)).then(|| (v[2], v[3]))
}

fn language_name(code: &str) -> Option<&'static str> {
    Some(match code {
        "de" => "sourceFunds:pdfGerman",
        "en" => "sourceFunds:pdfEnglish",
        "es" => "sourceFunds:pdfSpanish",
        "ja" => "sourceFunds:pdfJapanese",
        _ => return None,
    })
}
pub(crate) struct Chrome {
    pub ready: bool,
    pub name: String,
    pub primary: El,
    pub tools: El,
    pub notice: Option<El>,
}

struct Canvas {
    width: f32,
    height: f32,
    pad: f32,
    page_w: f32,
    mode: Zoom,
}

fn divider(tk: &Tk) -> El {
    el().w(1.).h(tk.r(1.125)).mx(tk.r(0.5)).fill(tk.input)
}

fn page_label(number: u64, pages: u64) -> String {
    tr(
        "reports:print.page",
        &[("page", &number.to_string()), ("pages", &pages.to_string())],
    )
}

// Keep the paper and its margins during a refresh. All marks are fixed
// geometry, independent of the old page, including its text and row count.
fn placeholder(tk: &Tk, height: f32, width: f32, pad: f32, aspect: f32, page_w: f32) -> El {
    let w = if page_w <= width {
        page_w
    } else {
        (width - 2. * pad).max(1.)
    };
    let h = (page_w / aspect).round().min(height - pad);
    let ink = Color::BLACK.alpha(0.58);
    let line = |fraction: f32, weight: f32| {
        el().size(w * fraction, tk.r(weight))
            .radius(tk.r(0.25))
            .fill(Color::BLACK.alpha(0.065))
    };
    let mut page = col()
        .size(w, h)
        .fill(Color::WHITE)
        .border(1., Color::BLACK.alpha(0.08))
        .px(w * 0.085)
        .py((w * 0.08).min(h * 0.1))
        .role("status");
    if h > tk.r(22.) {
        page = page.child(
            col()
                .gap(tk.r(0.875))
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .child(line(0.15, 1.))
                        .child(line(0.28, 1.)),
                )
                .child(line(0.46, 0.5)),
        );
    }
    page = page.child(
        row()
            .w_full()
            .grow(1.)
            .center()
            .gap(tk.r(0.625))
            .child(crate::ui::loading(tk.r(1.25), ink))
            .child(
                text(t("reports:print.loading"))
                    .font(tk.tsm(500.))
                    .color(ink),
            ),
    );
    if h > tk.r(22.) {
        page = page.child(
            col()
                .gap(tk.r(0.875))
                .child(line(0.83, 0.5))
                .child(line(0.72, 0.5))
                .child(line(0.54, 0.5)),
        );
    }
    col().w_full().h(height).pt(pad).items_center().child(page)
}

fn rasterize(cache: &rune::ImageCache, number: u64, svg: &str) -> Option<Sheet> {
    let (w, h) = view_box(svg)?;
    // The icon loader caps the long edge at 1024. Use double resolution for print.
    let drawing = std::sync::Arc::<[u8]>::from(svg.as_bytes());
    let image = cache.load_scaled(drawing.clone(), 2048., 1.);
    Some(Sheet {
        drawing,
        number,
        aspect: w / h,
        natural_width: w * 96. / 72.,
        image,
    })
}

impl Viewer {
    pub fn new(page: u64, ticket: Ticket, zoom: Zoom, previous: Option<(&Self, bool)>) -> Self {
        Self {
            page,
            ticket: Some(ticket),
            collateral: None,
            quarantine: None,
            draft: None,
            zoom,
            status_pending: previous
                .is_none_or(|(p, keep_status)| !keep_status || p.layout.is_none()),
            // Keep chrome stable across display changes, never reuse sheets.
            // Changing valuation can change whether this is a draft.
            layout: previous.and_then(|(p, keep_status)| {
                let mut layout = p.layout.clone()?;
                if !keep_status {
                    layout.draft = false;
                    layout.provisional = false;
                    layout.period_open = false;
                    layout.incomplete_coverage = false;
                    layout.missing_rates = false;
                }
                Some(layout)
            }),
            sheets: Vec::new(),
            detail: None,
            jump: 0,
            awaiting_redraw: false,
            displayed_pct: std::cell::Cell::new(100),
        }
    }

    pub fn page(&self) -> u64 {
        self.page
    }

    pub fn response(&self, app: &App, reply: &Reply) -> Option<Self> {
        self.ticket.as_ref().filter(|t| t.answers(app))?;
        let mut next = Self {
            page: self.page,
            ticket: None,
            collateral: reply.error.as_ref().and_then(|_| {
                super::report::model::collateral_target(
                    &reply.error_detail["code"],
                    &reply.error_detail["details"],
                )
            }),
            quarantine: reply
                .error
                .as_ref()
                .and_then(|_| super::report::Quarantine::refused(&reply.error_detail)),
            draft: None,
            zoom: self.zoom,
            sheets: Vec::new(),
            detail: None,
            layout: None,
            status_pending: self.status_pending,
            jump: 0,
            awaiting_redraw: false,
            displayed_pct: std::cell::Cell::new(100),
        };
        let data = &reply.data;
        if reply.error.is_none()
            && reply.kind == "ui.reports.preview_layout"
            && let Some(pages) = data["pages"].as_u64().filter(|n| *n > 0)
            && let Some(language) = data["language"].as_str().and_then(language_name)
            && let Some(items) = data["sheets"].as_array().filter(|items| {
                items.len() == 1 || (items.len() <= 5 && items.len() == pages as usize)
            })
        {
            // Avoid putting private pages in the app-wide icon cache.
            let cache = rune::ImageCache::new(std::sync::Arc::new(|| {}));
            let page = self.page.min(pages);
            let mut sheets = Vec::new();
            for item in items {
                let Some(n) = item["page"].as_u64().filter(|n| (1..=pages).contains(n)) else {
                    return Some(next);
                };
                let Some(sheet) = item["svg"].as_str().and_then(|s| rasterize(&cache, n, s)) else {
                    return Some(next);
                };
                sheets.push(sheet);
            }
            sheets.sort_by_key(|s| s.number);
            if sheets.windows(2).any(|p| p[0].number == p[1].number) {
                return Some(next);
            }
            let Some(sheet) = sheets.iter().find(|s| s.number == page) else {
                return Some(next);
            };
            next.page = page;
            next.layout = Some(Layout {
                aspect: sheet.aspect,
                natural_width: sheet.natural_width,
                pages,
                language,
                draft: data["draft"] == true,
                provisional: data["provisional"] == true,
                period_open: data["period_open"] == true,
                incomplete_coverage: data["incomplete_coverage"] == true,
                missing_rates: data["missing_rates"] == true,
            });
            next.sheets = sheets;
            next.awaiting_redraw = next.decoding();
            next.refresh_detail();
        }
        Some(next)
    }
    pub fn step(&self, increase: bool) -> u16 {
        let pct = self.displayed_pct.get();
        if increase {
            pct.saturating_add(10).min(300).max(pct)
        } else {
            pct.saturating_sub(10).max(25).min(pct)
        }
    }
    pub fn key(&self, key: &rune::Key) -> Option<u64> {
        let last = self.layout.as_ref()?.pages;
        match key {
            rune::Key::Left | rune::Key::PageUp if self.page > 1 => Some(self.page - 1),
            rune::Key::Right | rune::Key::PageDown if self.page < last => Some(self.page + 1),
            rune::Key::Home => Some(1),
            rune::Key::End => Some(last),
            _ => None,
        }
        .filter(|n| *n != self.page)
    }
    pub fn select(&mut self, page: u64, jump: bool) -> bool {
        let Some(sheet) = self.sheets.iter().find(|s| s.number == page) else {
            return false;
        };
        let Some(layout) = &mut self.layout else {
            return false;
        };
        self.page = page;
        layout.aspect = sheet.aspect;
        layout.natural_width = sheet.natural_width;
        if jump {
            self.jump = self.jump.wrapping_add(1);
        }
        self.refresh_detail();
        true
    }

    pub fn set_zoom(&mut self, zoom: Zoom) {
        self.zoom = zoom;
        self.refresh_detail();
    }

    // Above 180% an A4 page exceeds the base image. Sharpen just the
    // current sheet, keeping its base image visible while it renders.
    fn refresh_detail(&mut self) {
        if !matches!(self.zoom, Zoom::Percent(181..)) {
            self.detail = None;
            return;
        }
        if self.detail.as_ref().is_some_and(|(n, _)| *n == self.page) {
            return;
        }
        self.detail = self.sheets.iter().find(|s| s.number == self.page).map(|s| {
            let cache = rune::ImageCache::new(std::sync::Arc::new(|| {}));
            let image = cache.load_scaled(s.drawing.clone(), 3400., 1.);
            (s.number, image)
        });
        self.awaiting_redraw |= self.detail.is_some();
    }

    pub fn decoding(&self) -> bool {
        self.sheets.iter().any(|s| !s.image.is_ready())
    }
    /// Blocks until every page image, and the sharper one of the current page, is decoded.
    #[cfg(all(test, feature = "tooling"))]
    pub fn wait_decoded(&self) {
        for image in self
            .sheets
            .iter()
            .map(|s| &s.image)
            .chain(self.detail.iter().map(|(_, image)| image))
        {
            image.wait().unwrap();
        }
    }
    pub fn failed(&self) -> bool {
        self.ticket.is_none() && !self.decoding() && !self.ready()
    }
    pub fn ready(&self) -> bool {
        !self.sheets.is_empty()
            && self
                .sheets
                .iter()
                .all(|s| s.image.is_ready() && s.image.error().is_none())
    }
    pub fn opening(&self, ready: bool) -> bool {
        self.status_pending && !ready
    }
    pub fn draft(&self) -> bool {
        self.layout.as_ref().is_some_and(|s| s.draft)
    }
    pub fn missing_rates(&self) -> bool {
        self.layout.as_ref().is_some_and(|s| s.missing_rates)
    }
    pub fn provisional_reason(&self) -> Option<&'static str> {
        let l = self.layout.as_ref()?;
        match (l.period_open, l.incomplete_coverage) {
            (true, true) => Some("reports:print.periodAndCoverage"),
            (true, false) => Some("reports:print.periodOpen"),
            (false, true) => Some("reports:print.wealthCoverage"),
            _ => None,
        }
    }
    fn provisional(&self) -> bool {
        self.layout.as_ref().is_some_and(|s| s.provisional)
    }
    pub fn poll(&mut self, tx: &mut rune::Tx) -> bool {
        if !self.awaiting_redraw {
            return false;
        }
        if self.decoding()
            || self
                .detail
                .as_ref()
                .is_some_and(|(_, image)| !image.is_ready())
        {
            tx.wake_after(std::time::Duration::from_millis(32));
            return false;
        }
        self.awaiting_redraw = false;
        true
    }
    fn canvas(&self, tk: &Tk, controls: Controls, canvas: Canvas) -> El {
        let Canvas {
            width,
            height,
            pad,
            page_w,
            mode,
        } = canvas;
        let layout = self.layout.as_ref().unwrap();
        let continuous = self.sheets.len() > 1 && mode != Zoom::Fit;
        // Clip enlarged paper inside the same margins as fit-to-width.
        // Leave the scroll tracks outside that clip, clear of the page.
        let scrollbar = ScrollBarStyle::neutral(tk.dark)
            .always_visible()
            .thumb(tk.fg.alpha(0.42));
        // Actual size may use the margins before requiring horizontal scrolling.
        let overflow = page_w > width;
        let inset = if overflow { pad } else { 0. };
        let gutter = if overflow { scrollbar.strip() } else { 0. };
        let width = width - 2. * inset;
        let height = height - gutter;
        let tray_width = width.max(page_w);
        let mut tray = col().w(tray_width).shrink_by(0.).gap(pad).pt(pad);
        let mut offset = 0.;
        let mut target = 0.;
        let mut last_height = 0.;
        let mut visible = 0;
        for sheet in &self.sheets {
            let number = sheet.number;
            if !continuous && number != self.page {
                continue;
            }
            if number == self.page {
                target = offset;
            }
            let h = (page_w / sheet.aspect).round();
            last_height = h;
            visible += 1;
            let image = self
                .detail
                .as_ref()
                .filter(|(n, image)| *n == number && image.is_ready() && image.error().is_none())
                .map_or(&sheet.image, |(_, image)| image);
            let mut paper = el()
                .size(page_w, h)
                .shrink_by(0.)
                .fill(Color::WHITE)
                .box_shadow(Shadow {
                    y: 5.,
                    blur: 18.,
                    color: Color::BLACK.alpha(if tk.dark { 0.4 } else { 0.15 }),
                    ..Default::default()
                })
                .border(1., Color::BLACK.alpha(0.08))
                .pixels(image.pixels())
                .role("img")
                .label(page_label(number, layout.pages));
            if continuous {
                // A page becomes current when it crosses the centre of the viewport.
                let margin = 1. - height * 0.5;
                let spec = rune::IntersectionSpec::new()
                    .root("print-paper")
                    .root_margin([margin, 0., margin, 0.]);
                paper = paper.on_intersection(spec, move |a: &mut App, entry, _| {
                    if entry.is_intersecting {
                        (controls.visible)(a, number);
                    }
                });
            }
            tray = tray.child(row().w_full().justify_center().shrink_by(0.).child(paper));
            offset += h + pad;
        }
        let bottom = if mode == Zoom::Fit {
            0.
        } else if visible > 1 {
            tk.r(4.5).max(height - last_height - pad)
        } else {
            tk.r(4.5)
        };
        let reset = format!("print-jump-{}-{}-{page_w}", self.jump, mode == Zoom::Fit);
        // A small zoom step should use the paper margins first. At higher
        // magnification start by the left column, with both axes draggable.
        let left = ((tray_width - width) / 2.).min(page_w * 0.06);
        let scrollbar = if overflow {
            scrollbar.gutter()
        } else {
            scrollbar.inside()
        };
        let viewport = col()
            .key("print-paper")
            .w_full()
            .h(height)
            .scroll_xy()
            .child(tray.pb(bottom))
            .child(
                el().key(reset)
                    .absolute(0., 0.)
                    .on_mount(move |_: &mut App, tx| {
                        tx.scroll_to_instant("print-paper", left, target);
                    }),
            )
            .scroll_bars_xy_styled(scrollbar, scrollbar);
        col().w_full().px(inset).pb(gutter).child(viewport)
    }

    fn toolbar(&self, tk: &Tk, controls: Controls, mode: Zoom, pct: u16, width: f32) -> El {
        let compact = width < tk.r(38.0);
        let side = if compact { tk.r(1.75) } else { tk.r(2.0) };
        let icon = |key: &str, glyph: &'static rune::Icon, caption: &str| {
            icon_button(tk, key, Variant::Ghost, side, glyph, tk.r(1.0), t(caption))
        };
        let disabled = |key: &str, glyph: &'static rune::Icon, caption: &str| {
            row()
                .key(key.to_owned())
                .size(side, side)
                .center()
                .role("button")
                .label(t(caption))
                .disabled(true)
                .opacity(0.35)
                .child(crate::ui::ic(glyph, tk.r(1.), tk.fg))
        };
        let page = self.page;
        let pages = self.layout.as_ref().map_or(0, |layout| layout.pages);
        let ready = self.ready();
        let nav = |key: &str, glyph: &'static rune::Icon, caption: &str, n: u64| {
            if !ready || !(1..=pages).contains(&n) || n == page {
                disabled(key, glyph, caption)
            } else {
                icon(key, glyph, caption).on_press(move |a: &mut App| (controls.request)(a, n))
            }
        };
        let mut bar = row()
            .center_y()
            .gap(tk.r(0.125))
            .padding(tk.r(0.25))
            .radius(tk.r(2.0))
            .fill(tk.card)
            .border(1.0, tk.input)
            .border_layout()
            .box_shadow(Shadow {
                y: 4.,
                blur: 14.,
                color: Color::BLACK.alpha(if tk.dark { 0.32 } else { 0.09 }),
                ..Default::default()
            });
        let ends = pages > 5 && width > tk.r(45.);
        if ends {
            bar = bar.child(nav("print-first", &I::ARROW_LEFT, "reports:print.first", 1));
        }
        bar = bar.child(nav(
            "print-prev",
            &I::CHEVRON_LEFT,
            "reports:print.prev",
            page - 1,
        ));
        let (label, current, total) = if ready {
            (page_label(page, pages), page.to_string(), pages.to_string())
        } else {
            (t("reports:print.loading"), "–".into(), "–".into())
        };
        bar = bar.child(
            row()
                .center()
                .min_w(tk.r(3.0))
                .px(tk.r(0.375))
                .gap(tk.r(0.375))
                .label(label)
                .child(text(current).font(tnum(tk.tsm(600.))).color(tk.fg))
                .child(text("/").font(tk.tsm(400.)).color(tk.muted_fg))
                .child(text(total).font(tnum(tk.tsm(400.))).color(tk.muted_fg)),
        );
        bar = bar.child(nav(
            "print-next",
            &I::CHEVRON_RIGHT,
            "reports:print.next",
            page + 1,
        ));
        if ends {
            bar = bar.child(nav(
                "print-last",
                &I::ARROW_RIGHT,
                "reports:print.last",
                pages,
            ));
        }
        let zoom = |z| move |a: &mut App| (controls.zoom)(a, z);
        let change = |key: &str, glyph: &'static rune::Icon, caption: &str, n: u16| {
            if n == pct {
                disabled(key, glyph, caption)
            } else {
                icon(key, glyph, caption).on_press(zoom(Zoom::Percent(n)))
            }
        };
        let reset = t("reports:print.actual");
        bar = bar
            .child(divider(tk))
            .child(change(
                "print-minus",
                &I::MINUS,
                "reports:print.zoomOut",
                self.step(false),
            ))
            .child(
                crate::ui::button::surface(
                    tk,
                    row()
                        .key("print-actual")
                        .center()
                        .w(tk.r(3.5))
                        .h(side)
                        .radius(side / 2.),
                    Variant::Ghost,
                )
                .role("button")
                .label(format!("{pct} % · {reset}"))
                .help(reset)
                .focusable(true)
                .child(
                    text(format!("{pct} %"))
                        .font(tnum(tk.tsm(500.0)))
                        .color(tk.fg),
                )
                .on_press(zoom(Zoom::Percent(100))),
            )
            .child(change(
                "print-plus",
                &I::PLUS,
                "reports:print.zoomIn",
                self.step(true),
            ))
            .child(divider(tk));
        for (key, glyph, label, z) in [
            ("print-fit", &I::FILE, "reports:print.fit", Zoom::Fit),
            (
                "print-width",
                &I::ARROW_LEFT_RIGHT,
                "reports:print.wide",
                Zoom::Width,
            ),
        ] {
            let b = icon(key, glyph, label).checked(mode == z).on_press(zoom(z));
            bar = bar.child(if mode == z { b.fill(tk.row_active) } else { b });
        }
        bar
    }

    pub fn view(&self, app: &App, cx: &Cx<App>, tk: &Tk, controls: Controls, chrome: Chrome) -> El {
        let [width, height] = cx
            .layout_size("app-main")
            .filter(|[w, h]| *w > 0. && *h > 0.)
            .unwrap_or_else(|| {
                [
                    super::ledger::common::page_w(app, cx, tk) + 2. * tk.page_pad(),
                    cx.layout_size("sh-root").map_or(900., |[_, h]| h) - 48.,
                ]
            });
        let Chrome {
            ready,
            name,
            primary,
            tools,
            notice,
        } = chrome;
        let primary = if ready {
            primary
        } else {
            primary.disabled(true).opacity(0.5)
        };
        let opening = self.opening(ready);
        // A language differing from the UI is material to the recipient.
        let language = self
            .layout
            .as_ref()
            .filter(|l| language_name(crate::i18n::lang().base().code()) != Some(l.language))
            .map(|l| tr("reports:print.byCountry", &[("language", &t(l.language))]));
        let mut title = col().w(0.).grow(1.).min_w(0.).child(
            text(name.clone())
                .help_when_truncated(name)
                .font(tk.tbase(600.))
                .color(tk.fg)
                .single_line()
                .truncate()
                .role("heading")
                .level(1),
        );
        if let Some(label) = language {
            title = title.child(text(label).font(tk.txs(500.)).color(tk.muted_fg));
        }
        if let Some(note) = notice {
            title = title.child(note);
        } else if !opening && self.provisional() && !self.draft() {
            title = title.child(
                text(t("reports:metrics.provisional"))
                    .font(tk.txs(500.))
                    .color(tk.muted_fg),
            );
        }
        let heading_h = tk.r(3.25);
        let heading = row()
            .w_full()
            .min_w(0.)
            .center_y()
            .gap(tk.r(0.5))
            .px(tk.page_pad())
            .min_h(heading_h)
            .child(
                icon_button(
                    tk,
                    "print-close",
                    Variant::Ghost,
                    tk.r(2.),
                    &I::ARROW_LEFT,
                    tk.r(1.125),
                    t("reports:print.back"),
                )
                .on_press(controls.close),
            )
            .child(title)
            .child(tools)
            .child(primary);
        let mut top = col()
            .key("print-heading")
            .w_full()
            .fill(tk.background)
            .border_sides([0., 0., 1., 0.], tk.border)
            .border_layout()
            .child(heading.py(tk.r(0.375)));
        let estimated = heading_h + 1.;
        let head_h = cx
            .layout_size("print-heading")
            .map_or(estimated, |[_, h]| h);
        // Keep the space for a previous notice, never its stale message.
        if !self.ready() && !self.failed() {
            top = top.min_h(head_h);
        }
        let bg = if tk.dark {
            tk.chrome
        } else {
            tk.fg.alpha(0.065)
        };
        // Rune normally fades removed children out. A withdrawn disclosure
        // must be gone on the first frame, even when the viewer itself exits.
        let body = col()
            .key("print-viewer")
            .instant_changes()
            .transition_motion(rune::Anim::INSTANT, rune::Anim::INSTANT)
            .w_full()
            .min_w(0.)
            .fill(bg)
            .child(top);
        self.paper(
            tk,
            controls,
            body,
            width,
            (height - head_h).max(tk.r(14.)),
            ready,
        )
    }

    pub fn pages(&self) -> Option<u64> {
        self.layout.as_ref().map(|layout| layout.pages)
    }

    pub fn embedded(&self, tk: &Tk, controls: Controls, width: f32, height: f32) -> El {
        let body = col()
            .key("rep-embedded-paper")
            .instant_changes()
            .transition_motion(rune::Anim::INSTANT, rune::Anim::INSTANT)
            .size(width, height)
            .fill(if tk.dark {
                tk.chrome
            } else {
                tk.fg.alpha(0.065)
            });
        self.paper(tk, controls, body, width, height, self.ready())
    }

    fn paper(
        &self,
        tk: &Tk,
        controls: Controls,
        body: El,
        width: f32,
        space: f32,
        ready: bool,
    ) -> El {
        if self.failed() {
            return body.padding(tk.page_pad()).gap(tk.section_gap()).child(
                if let Some(id) = &self.collateral {
                    use super::report::blockers::{Action, notice};
                    notice(
                        tk,
                        "print-collateral",
                        &t("reports:readiness.coreBlocked.title"),
                        &t("reports:readiness.loanReturn"),
                        Some(Action::Collateral(id.clone())),
                        None,
                    )
                } else if let Some(q) = &self.quarantine {
                    super::report::files::quarantine_notice(tk, q, self.draft, false, false)
                } else {
                    crate::ui::error_box(tk, t("reports:print.failed"))
                },
            );
        }

        // The report template starts on portrait A4. Use only its paper
        // geometry until the service returns the actual page dimensions.
        let (aspect, natural_width) = self
            .layout
            .as_ref()
            .map_or((210. / 297., 210. * 96. / 25.4), |layout| {
                (layout.aspect, layout.natural_width)
            });
        let pad = if width < tk.r(54.) {
            tk.r(0.875)
        } else {
            tk.r(1.5)
        };
        // Float over the scrollable paper. Fit mode reserves the toolbar's
        // footprint so the entire sheet can be read without scrolling.
        let dock = tk.r(3.875);
        let viewport_h = if self.zoom == Zoom::Fit {
            space - dock
        } else {
            space
        };
        let available = (width - 2. * pad).max(1.);
        let fit = (viewport_h - pad - tk.r(0.25)).max(1.);
        let mode = match self.zoom {
            Zoom::Auto if available < natural_width => Zoom::Width,
            Zoom::Auto => Zoom::Percent(100),
            z => z,
        };
        let page_w = match mode {
            Zoom::Fit | Zoom::Auto => available.min(fit * aspect),
            Zoom::Width => available,
            Zoom::Percent(n) => natural_width * f32::from(n) / 100.,
        }
        .floor();
        let pct = (page_w / natural_width * 100.).round() as u16;
        self.displayed_pct.set(pct);
        let bar = self.toolbar(tk, controls, mode, pct, width);
        let canvas = if ready {
            self.canvas(
                tk,
                controls,
                Canvas {
                    width,
                    height: viewport_h,
                    pad,
                    page_w,
                    mode,
                },
            )
        } else {
            placeholder(tk, viewport_h, width, pad, aspect, page_w)
        };
        let toolbar = row()
            .absolute(0., space - dock)
            .w_full()
            .center()
            .child(bar);
        body.child(col().w_full().h(space).child(canvas).child(toolbar))
    }
}
