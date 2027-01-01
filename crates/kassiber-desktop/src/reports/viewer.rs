//! Shared paper, navigation and zoom for live layouts and saved exports.
pub(crate) mod document;
pub(crate) mod grid;
pub(crate) mod pane;
pub(crate) mod saved;
pub(crate) mod table;
pub(crate) mod workbook;
use super::ledger::common::tnum;
use crate::app::{App, Reply, Ticket};
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button, icon_button};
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

pub(crate) enum Shortcut {
    Page(u64),
    Zoom(Zoom),
}

impl Shortcut {
    pub fn apply(self, app: &mut App, controls: Controls) {
        match self {
            Self::Page(n) => (controls.request)(app, n),
            Self::Zoom(z) => (controls.zoom)(app, z),
        }
    }
}

pub(crate) struct Viewer {
    page: u64,
    ticket: Option<Ticket>,
    collateral: Option<String>,
    sheets: Vec<Sheet>,
    detail: Option<(u64, Image)>,
    layout: Option<Layout>,
    status_pending: bool,
    // Scroll position in page strides survives zoom, resizing and tab changes.
    top: f32,
    ahead: u64,
    jump: u64,
    fetching: Option<u64>,
    unavailable: std::collections::BTreeSet<u64>,
    // Keep only dimensions after evicting rasters, including landscape tables.
    shapes: std::collections::BTreeMap<u64, f32>,
    awaiting_redraw: bool,
    pub zoom: Zoom,
    displayed_pct: std::cell::Cell<u16>,
}
fn next_jump() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

struct Sheet {
    drawing: Option<std::sync::Arc<[u8]>>,
    image: Image,
    number: u64,
    aspect: f32,
    natural_width: f32,
}
#[derive(Clone, Default)]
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
    pub viewer: fn(&mut App) -> Option<&mut Viewer>,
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

/// Reports place these controls in the document header. Chat and standalone
/// previews have their own header and use a separate strip for the same controls.
pub(crate) struct Paper {
    pub body: El,
    pub toolbar: Option<El>,
}

impl Paper {
    fn stacked(self, tk: &Tk) -> El {
        col()
            .w_full()
            .min_h(0.)
            .children(self.toolbar.map(|tools| {
                pane::bar(tk)
                    .fill(tk.background)
                    .justify_center()
                    .child(tools)
            }))
            .child(self.body)
    }
}

struct Canvas {
    width: f32,
    height: f32,
    pad: f32,
    page_w: f32,
}

// Most pages have the same size. Record the start of each different
// stride so a scrollbar drag can jump across a long report in one frame.
struct Flow {
    // (zero-based page, vertical offset, distance to next page)
    runs: Vec<(u64, f32, f32)>,
}
impl Flow {
    fn new(v: &Viewer, width: f32, pad: f32) -> Self {
        let stride = |aspect: f32| (width / aspect).round().max(1.) + pad;
        let base = stride(v.layout.as_ref().unwrap().aspect);
        let mut runs = vec![(0, 0., base)];
        for (&n, &aspect) in &v.shapes {
            let step = stride(aspect);
            if step == base {
                continue;
            }
            let &(prev, y, _) = runs.last().unwrap();
            let start = y + (n - 1 - prev) as f32 * base;
            runs.push((n - 1, start, step));
            runs.push((n, start + step, base));
        }
        Self { runs }
    }
    fn y(&self, page: f32) -> f32 {
        let i = self.runs.partition_point(|&(n, _, _)| n <= page as u64);
        let (first, y, stride) = self.runs[i - 1];
        y + (page - first as f32) * stride
    }
    fn at(&self, y: f32) -> f32 {
        let i = self.runs.partition_point(|&(_, start, _)| start <= y);
        let (first, start, stride) = self.runs[i - 1];
        first as f32 + (y - start) / stride
    }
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
        drawing: Some(drawing),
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
            jump: next_jump(),
            top: page.saturating_sub(1) as f32,
            ahead: 1,
            fetching: None,
            unavailable: Default::default(),
            shapes: Default::default(),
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
            zoom: self.zoom,
            sheets: Vec::new(),
            detail: None,
            layout: None,
            status_pending: self.status_pending,
            jump: next_jump(),
            top: 0.,
            ahead: 1,
            fetching: None,
            unavailable: Default::default(),
            shapes: Default::default(),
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
            let page = self.fetching.unwrap_or(self.page).min(pages);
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
            next.top = (page - 1) as f32;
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
            for sheet in &sheets {
                next.shapes.insert(sheet.number, sheet.aspect);
            }
            next.sheets = sheets;
            next.awaiting_redraw = next.decoding();
            if self.fetching.is_none() {
                next.refresh_detail();
            }
        }
        Some(next)
    }
    // The service returns either a complete short report or one sheet.
    // Keep only nearby rasters for long documents. A fast scroll can skip
    // many pages without scheduling a reader for every intermediate sheet.
    fn window(&self) -> std::ops::RangeInclusive<u64> {
        let pages = self.pages().unwrap_or(0);
        if pages <= 5 && self.sheets.len() as u64 == pages {
            return 1..=pages;
        }
        self.page.saturating_sub(1).max(1)..=self.page.saturating_add(self.ahead).min(pages)
    }

    pub fn needed(&self) -> Option<u64> {
        if self.ticket.is_some() || !self.ready() || self.decoding() {
            return None;
        }
        self.window()
            .filter(|n| {
                !self.unavailable.contains(n) && !self.sheets.iter().any(|s| s.number == *n)
            })
            .min_by_key(|n| (self.page.abs_diff(*n), *n < self.page))
    }

    pub fn fetch(&mut self, number: u64, ticket: Ticket) {
        self.fetching = Some(number);
        self.ticket = Some(ticket);
    }

    pub fn receive(&mut self, mut other: Self, reply: &Reply) {
        let Some(number) = self.fetching.take() else {
            *self = other;
            return;
        };
        // A retryable flag alone can also mean the book changed or locked.
        // Preserve the current document only for known page-local failures.
        if reply.error.is_some()
            && matches!(
                reply.error_detail["code"].as_str(),
                Some("report_preview_failed" | "database_busy" | "daemon_timeout")
            )
        {
            self.ticket = None;
            self.unavailable.insert(number);
            return;
        }
        if !self
            .layout
            .as_ref()
            .zip(other.layout.as_ref())
            .is_some_and(|(a, b)| {
                a.pages == b.pages
                    && a.language == b.language
                    && a.draft == b.draft
                    && a.provisional == b.provisional
                    && a.period_open == b.period_open
                    && a.incomplete_coverage == b.incomplete_coverage
                    && a.missing_rates == b.missing_rates
            })
        {
            *self = other;
            return;
        }
        self.ticket = None;
        for sheet in other.sheets.drain(..) {
            self.insert(sheet);
        }
    }

    fn insert(&mut self, sheet: Sheet) {
        let range = self.window();
        if !range.contains(&sheet.number) {
            return;
        }
        if self.shapes.insert(sheet.number, sheet.aspect).is_none()
            && let Some(l) = &self.layout
            && (sheet.aspect - l.aspect).abs() > 0.001
        {
            // Re-anchor the top edge when an earlier page changed height.
            self.jump = next_jump();
        }
        self.sheets
            .retain(|s| range.contains(&s.number) && s.number != sheet.number);
        self.sheets.push(sheet);
        self.awaiting_redraw = true;
        self.refresh_detail();
    }

    pub fn step(&self, increase: bool) -> u16 {
        let pct = self.displayed_pct.get();
        if increase {
            pct.saturating_add(25).min(300).max(pct)
        } else {
            pct.saturating_sub(25).max(25).min(pct)
        }
    }
    pub fn shortcut(&self, ev: &rune::KeyEvent) -> Option<Shortcut> {
        if !self.ready() {
            return None;
        }
        let increase = ev.is_command('+') || ev.is_command('=');
        if increase || ev.is_command('-') {
            return Some(Shortcut::Zoom(Zoom::Percent(self.step(increase))));
        }
        if ev.is_command('0') {
            return Some(Shortcut::Zoom(Zoom::Auto));
        }
        let key = &ev.key;
        let last = self.layout.as_ref()?.pages;
        match key {
            rune::Key::Left | rune::Key::PageUp if self.page > 1 => Some(self.page - 1),
            rune::Key::Right | rune::Key::PageDown if self.page < last => Some(self.page + 1),
            rune::Key::Home => Some(1),
            rune::Key::End => Some(last),
            _ => None,
        }
        .filter(|n| *n != self.page)
        .map(Shortcut::Page)
    }
    pub fn select(&mut self, page: u64, jump: bool) {
        if !(1..=self.pages().unwrap_or(0)).contains(&page) {
            return;
        }
        self.page = page;
        if jump {
            self.top = (page - 1) as f32;
            self.jump = next_jump();
        }
        self.refresh_detail();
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
        self.detail = self
            .sheets
            .iter()
            .find(|s| s.number == self.page)
            .and_then(|s| {
                let drawing = s.drawing.clone()?;
                let cache = rune::ImageCache::new(std::sync::Arc::new(|| {}));
                let image = cache.load_scaled(drawing, 3400., 1.);
                Some((s.number, image))
            });
        self.awaiting_redraw |= self.detail.is_some();
    }

    pub fn decoding(&self) -> bool {
        self.sheets.iter().any(|s| !s.image.is_ready())
    }
    /// Blocks until every page image, and the sharper one of the current page, is decoded.
    #[cfg(test)]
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
        self.sheets.iter().any(|s| s.image.is_ready())
            && self.sheets.iter().all(|s| s.image.error().is_none())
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
        } = canvas;
        let layout = self.layout.as_ref().unwrap();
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
        // A small zoom step should use the paper margins first. At higher
        // magnification start by the left column, with both axes draggable.
        let left = ((tray_width - width) / 2.).min(page_w * 0.06);
        let flow = Flow::new(self, page_w, pad);
        let pages = layout.pages;
        let range = self.window();
        let before = flow.y((*range.start() - 1) as f32);
        let total = flow.y(pages as f32);
        let after = total - flow.y(*range.end() as f32);
        let mut tray = col().w(tray_width).shrink_by(0.).pt(before + pad);
        for number in range {
            let stride = flow.y(number as f32) - flow.y((number - 1) as f32);
            let h = stride - pad;
            let sheet = self.sheets.iter().find(|s| s.number == number);
            let mut slot = row()
                .key(format!("print-sheet-{number}"))
                .w_full()
                .h(stride)
                .shrink_by(0.)
                .justify_center();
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
                .role("img")
                .label(page_label(number, pages));
            if let Some(sheet) = sheet.filter(|s| s.image.is_ready()) {
                let image = self
                    .detail
                    .as_ref()
                    .filter(|(n, image)| {
                        *n == number && image.is_ready() && image.error().is_none()
                    })
                    .map_or(&sheet.image, |(_, image)| image);
                paper = paper.pixels(image.pixels());
            } else if self.unavailable.contains(&number) {
                let jump = self.jump;
                let label = tr("reports:print.retryPage", &[("page", &number.to_string())]);
                let key = format!("print-retry-{number}");
                let visible = page_w.min(width);
                let retry = if visible < tk.r(12.) {
                    icon_button(
                        tk,
                        &key,
                        Variant::Outline,
                        tk.r(2.),
                        &I::REFRESH_CW,
                        tk.r(1.),
                        label,
                    )
                } else {
                    button(
                        tk,
                        key,
                        Variant::Outline,
                        Size::Sm,
                        Some(&I::REFRESH_CW),
                        &label,
                        true,
                    )
                };
                let retry = retry.on_press(move |a: &mut App| {
                    if let Some(v) = (controls.viewer)(a).filter(|v| v.jump == jump) {
                        // The normal scoped loader will request the page once.
                        v.unavailable.remove(&number);
                    }
                });
                // Keep Retry in view when jumping to a magnified page.
                paper = paper.role("group").fill(tk.background).child(
                    row()
                        .absolute(left, 0.)
                        .size(visible, h.min((height - pad).max(1.)))
                        .center()
                        .child(retry),
                );
            } else {
                paper = paper
                    .center()
                    .child(crate::ui::loading(tk.r(1.25), Color::BLACK.alpha(0.58)));
            }
            slot = slot.child(paper);
            tray = tray.child(slot);
        }
        let bottom = after
            + if pages > 1 {
                (height - (total - flow.y((pages - 1) as f32)) - pad).max(0.)
            } else {
                0.
            };
        let jump = self.jump;
        let target = flow.y(self.top);
        let reset = format!("print-jump-{jump}-{page_w}-{pad}-{height}");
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
            .on_scroll_offset_state(move |a: &mut App, pos, tx| {
                let Some(v) = (controls.viewer)(a).filter(|v| v.jump == jump) else {
                    return;
                };
                let y = pos.offset[1].clamp(0., pos.max[1].max(0.));
                v.top = flow.at(y);
                let center = flow.at((y + (height - pad) * 0.5).max(0.));
                let number = (1 + center.min(v.top + 0.5).floor() as u64).min(pages);
                let end = flow.at(y + height).ceil() as u64;
                let ahead = end.saturating_sub(number).clamp(1, 8);
                if number == v.page && ahead == v.ahead {
                    tx.live_only();
                } else {
                    v.ahead = ahead;
                    v.select(number, false);
                }
            })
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
        let compact = width < tk.r(22.);
        let side = tk.r(if compact { 1.5 } else { 1.75 });
        let icon = |key: &str, glyph: &'static rune::Icon, caption: &str| {
            icon_button(
                tk,
                key,
                Variant::Ghost,
                side,
                glyph,
                tk.r(0.875),
                t(caption),
            )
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
        let label = if ready {
            page_label(page, pages)
        } else {
            t("reports:print.loading")
        };
        let count = if ready {
            format!("{page} / {pages}")
        } else {
            "– / –".to_owned()
        };
        let bar = row()
            .key("print-tools")
            .center_y()
            .shrink_by(0.)
            .child(nav(
                "print-prev",
                &I::CHEVRON_UP,
                "reports:print.prev",
                page.saturating_sub(1),
            ))
            .child(
                text(count)
                    .key("print-page-number")
                    .label(label)
                    .font(tnum(tk.txs(500.)))
                    .color(tk.fg)
                    .single_line()
                    .px(tk.r(0.25)),
            )
            .child(nav(
                "print-next",
                &I::CHEVRON_DOWN,
                "reports:print.next",
                page + 1,
            ))
            .child(
                el().w(1.)
                    .h(tk.r(1.))
                    .mx(tk.r(0.5))
                    .fill(tk.border)
                    .a11y_hidden(),
            );
        let zoom = |z| move |a: &mut App| (controls.zoom)(a, z);
        let change = |key: &str, glyph: &'static rune::Icon, caption: &str, n: u16| {
            if n == pct {
                disabled(key, glyph, caption)
            } else {
                icon(key, glyph, caption).on_press(zoom(Zoom::Percent(n)))
            }
        };
        let wide = mode == Zoom::Width;
        let action = t(if wide {
            "reports:print.actual"
        } else {
            "reports:print.wide"
        });
        let value = if wide {
            t("reports:print.wide")
        } else {
            format!("{pct}%")
        };
        bar.child(change(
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
                    .w(tk.r(if wide { 4.5 } else { 3.25 }))
                    .h(side)
                    .radius(side / 2.),
                Variant::Ghost,
            )
            .role("button")
            .label(format!("{value} · {action}"))
            .help(action)
            .focusable(true)
            .child(text(value).font(tnum(tk.txs(500.))).color(tk.fg))
            .on_press(zoom(if wide {
                Zoom::Percent(100)
            } else {
                Zoom::Width
            })),
        )
        .child(change(
            "print-plus",
            &I::PLUS,
            "reports:print.zoomIn",
            self.step(true),
        ))
        .child(
            icon("print-fit", &I::FILE, "reports:print.fit")
                .checked(mode == Zoom::Fit)
                .on_press(zoom(Zoom::Fit)),
        )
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
        body.child(
            self.paper(
                tk,
                controls,
                [width, (height - head_h - tk.r(2.5)).max(tk.r(11.5))],
                ready,
            )
            .stacked(tk),
        )
    }

    pub fn pages(&self) -> Option<u64> {
        self.layout.as_ref().map(|layout| layout.pages)
    }

    pub fn embedded(&self, tk: &Tk, controls: Controls, width: f32, height: f32) -> El {
        self.paper(
            tk,
            controls,
            [width, (height - tk.r(2.5)).max(1.)],
            self.ready(),
        )
        .stacked(tk)
    }

    // Fit and percentage zoom follow the selected page. Keep the document
    // layout stable for scrolling and as a fallback for unloaded sheets.
    pub(super) fn page_geometry(&self) -> (f32, f32) {
        if let Some(sheet) = self.sheets.iter().find(|s| s.number == self.page) {
            return (sheet.aspect, sheet.natural_width);
        }
        self.layout
            .as_ref()
            .map_or((210. / 297., 210. * 96. / 25.4), |layout| {
                (layout.aspect, layout.natural_width)
            })
    }

    pub fn paper(
        &self,
        tk: &Tk,
        controls: Controls,
        [width, viewport_h]: [f32; 2],
        ready: bool,
    ) -> Paper {
        let body = col()
            .key("rep-embedded-paper")
            .instant_changes()
            .transition_motion(rune::Anim::INSTANT, rune::Anim::INSTANT)
            .size(width, viewport_h)
            .fill(if tk.dark {
                tk.chrome
            } else {
                tk.fg.alpha(0.065)
            });
        if self.failed() {
            return Paper {
                toolbar: None,
                body: body.padding(tk.page_pad()).gap(tk.section_gap()).child(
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
                    } else {
                        crate::ui::error_box(tk, t("reports:print.failed"))
                    },
                ),
            };
        }

        let (aspect, natural_width) = self.page_geometry();
        let pad = if width < tk.r(54.) {
            tk.r(0.875)
        } else {
            tk.r(1.5)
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
        let canvas = if ready || (self.layout.is_some() && self.decoding()) {
            self.canvas(
                tk,
                controls,
                Canvas {
                    width,
                    height: viewport_h,
                    pad,
                    page_w,
                },
            )
        } else {
            placeholder(tk, viewport_h, width, pad, aspect, page_w)
        };
        Paper {
            toolbar: Some(bar),
            body: body.child(canvas),
        }
    }
}
