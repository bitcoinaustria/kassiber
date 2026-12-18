//! Dashboard tiles and compact facts above a work list share figure measurement,
//! privacy, actions and trends. Compact cards keep room for the rows below.

use crate::gpu::Privacy;
use std::rc::Rc;

use rune::{Color, Cx, El, Icon, TextStyle, col, el, row, text};

use super::frame;
use crate::app::App;
use crate::theme::Tk;
use crate::ui::oneline::{Cut, revealed_sensitive};
use crate::ui::{ic, sensitive};

/// A tile's figure: text (masked by the caller where needed, blurred while amounts are hidden
/// when `sensitive`), or an element built in the row's figure style (a toggle, say).
pub enum Figure {
    Text {
        text: String,
        ink: Option<Color>,
        sensitive: bool,
    },
    /// Built in the row's figure style; `shown` is measured using the same font.
    Custom {
        shown: String,
        build: Box<dyn FnOnce(TextStyle) -> El>,
    },
}

/// A tile's muted line: its text, colour, whether it blurs while amounts are hidden, and where it
/// is cut when too long.
struct Line {
    text: String,
    ink: Option<Color>,
    sensitive: bool,
    cut: Cut,
    /// Parts of the text (amounts) the line never cuts; the prose around them gives way.
    keep: Vec<String>,
}

pub struct Stat {
    key: String,
    glyph: &'static Icon,
    glyph_ink: Option<Color>,
    label: String,
    /// A part of the label its caption never cuts (a tax rate), when it is in the label.
    keep: Option<String>,
    figure: Figure,
    line: Option<Line>,
    spark: Option<(Vec<f64>, Color)>,
    trend_height: Option<f32>,
    fade: f32,
    action: Option<(&'static str, String, crate::app::Handler)>,
    help: Option<String>,
    loading: bool,
}

impl Stat {
    pub fn new(
        key: impl Into<String>,
        glyph: &'static Icon,
        label: impl Into<String>,
        value: impl Into<String>,
    ) -> Stat {
        Stat {
            key: key.into(),
            glyph,
            glyph_ink: None,
            label: label.into(),
            keep: None,
            figure: Figure::Text {
                text: value.into(),
                ink: None,
                sensitive: false,
            },
            line: None,
            spark: None,
            trend_height: None,
            fade: 1.0,
            action: None,
            help: None,
            loading: false,
        }
    }

    /// A tile whose figure is built in the row's figure style; `shown` is the text it shows.
    pub fn custom(
        key: impl Into<String>,
        glyph: &'static Icon,
        label: impl Into<String>,
        shown: &str,
        f: impl FnOnce(TextStyle) -> El + 'static,
    ) -> Stat {
        let mut s = Stat::new(key, glyph, label, "");
        s.figure = Figure::Custom {
            shown: shown.to_owned(),
            build: Box::new(f),
        };
        s
    }

    /// A loading tile: the caption, then skeleton bars.
    pub fn loading(key: impl Into<String>, glyph: &'static Icon, label: impl Into<String>) -> Stat {
        let mut s = Stat::new(key, glyph, label, "");
        s.loading = true;
        s
    }

    /// A larger figure for the primary balance, with its own trend.
    pub fn primary(mut self, app: &App, tk: &Tk, width: f32) -> El {
        let inner = width - 2. * frame::pad(tk);
        self.trend_height = Some(tk.r(3.2));
        let style = figure_style(tk, self.figure_width(tk), inner, 2.25);
        tile(app, tk, self, style, inner, false, Frame::Card).w(width)
    }

    fn figure_width(&self, tk: &Tk) -> f32 {
        let value = match &self.figure {
            Figure::Text { text, .. } => text,
            Figure::Custom { shown, .. } => shown,
        };
        rune::text::measure(value, &[], frame::figure(tk, 1.75), None).0
    }

    /// One secondary fact beside the primary balance. Mask the caption detail
    /// and value independently, just as on the full tile.
    pub fn compact(self, app: &App, tk: &Tk) -> El {
        let hide = app.prefs.hide_sensitive();
        let mut info = col().min_w(0.).grow(1.).child(
            rune::text(self.label.clone())
                .font(tk.tsm(500.))
                .color(tk.fg)
                .wrap(),
        );
        if let Some(l) = self.line {
            info = info.child(
                sensitive(
                    l.text,
                    tk.txs(400.),
                    l.ink.unwrap_or(tk.muted_fg),
                    hide && l.sensitive,
                )
                .wrap(),
            );
        }
        let style = tk.tbase(600.).features("'tnum' 1");
        let value = match self.figure {
            Figure::Text {
                text,
                ink,
                sensitive: mask,
            } => {
                let v = sensitive(text, style, ink.unwrap_or(tk.fg), hide && mask);
                if mask { v.single_line() } else { v.wrap() }
            }
            Figure::Custom { build, .. } => build(style),
        };
        let r = row()
            .key(self.key)
            .w_full()
            .center_y()
            .gap(tk.r(0.7))
            .px(tk.r(0.6))
            .py(tk.r(0.5))
            .radius(tk.r(0.5))
            .child(ic(
                self.glyph,
                tk.r(1.),
                self.glyph_ink.unwrap_or(tk.muted_fg),
            ))
            .child(info)
            .child(value.max_w(tk.r(10.)));
        match self.action {
            Some((role, label, action)) => r
                .role(role)
                .label(label)
                .focusable(true)
                .hover(tk.accent)
                .on_press(move |a: &mut App| action(a)),
            None => r.role("group").label(self.label),
        }
    }

    /// Keeps `part` of the label whole in a narrow caption: the text before it is cut instead
    /// ("Indikative St… 27,5 %", not "Indikative Steuer · 27,…").
    pub fn keep_whole(mut self, part: impl Into<String>) -> Stat {
        self.keep = Some(part.into());
        self
    }

    /// The figure's colour (a signal: alert, warning, gain).
    pub fn ink(mut self, c: Color) -> Stat {
        if let Figure::Text { ink, .. } = &mut self.figure {
            *ink = Some(c);
        }
        self
    }

    /// The caption glyph's colour (a signal); muted otherwise.
    pub fn glyph_ink(mut self, c: Color) -> Stat {
        self.glyph_ink = Some(c);
        self
    }

    /// The figure is an amount: it blurs while amounts are hidden.
    pub fn sensitive(mut self, on: bool) -> Stat {
        if let Figure::Text { sensitive, .. } = &mut self.figure {
            *sensitive = on;
        }
        self
    }

    pub fn line(self, s: impl Into<String>) -> Stat {
        self.line_with(s, None, false)
    }

    /// The muted line with its own colour and whether it blurs while amounts are hidden.
    pub fn line_with(mut self, s: impl Into<String>, ink: Option<Color>, sensitive: bool) -> Stat {
        self.line = Some(Line {
            text: s.into(),
            ink,
            sensitive,
            cut: Cut::End,
            keep: Vec::new(),
        });
        self
    }

    /// Parts of the muted line that are never cut, such as the amounts in "Includes € 1.234,56
    /// income": wrap the prose around them and show the whole line on hover. Parts not in the line are ignored.
    pub fn line_keep_whole(mut self, parts: Vec<String>) -> Stat {
        if let Some(l) = &mut self.line {
            l.keep = parts;
        }
        self
    }

    /// Where the muted line is cut when too long: [`Cut::Middle`] for a name or host whose end
    /// tells it apart. It cuts at its end otherwise.
    pub fn line_cut(mut self, how: Cut) -> Stat {
        if let Some(l) = &mut self.line {
            l.cut = how;
        }
        self
    }

    /// The stat's trend, oldest first, drawn in `ink` (nothing with fewer than two values).
    pub fn spark(mut self, values: Vec<f64>, ink: Color) -> Stat {
        if values.len() >= 2 {
            self.spark = Some((values, ink));
        }
        self
    }

    /// Dims the figure (a refresh in progress).
    pub fn fade(mut self, f: f32) -> Stat {
        self.fade = f;
        self
    }

    /// A tile that opens another place.
    pub fn link(mut self, aria: impl Into<String>, f: impl Fn(&mut App) + 'static) -> Stat {
        self.action = Some(("link", aria.into(), Rc::new(f)));
        self
    }

    /// A tile that does something in place (a filter).
    pub fn button(mut self, aria: impl Into<String>, f: impl Fn(&mut App) + 'static) -> Stat {
        self.action = Some(("button", aria.into(), Rc::new(f)));
        self
    }

    pub fn help(mut self, s: impl Into<String>) -> Stat {
        self.help = Some(s.into());
        self
    }
}

/// The narrowest a stat tile gets, in rem.
const MIN_TILE: f32 = 12.;

/// Tiles per row for `n` tiles at `width`: all in one row when each keeps `MIN_TILE`, else the
/// fewest even rows.
pub fn per_row(n: usize, width: f32, min: f32, gap: f32) -> usize {
    if n == 0 {
        return 1;
    }
    let fit = (((width + gap) / (min + gap)).floor() as usize).clamp(1, n);
    let rows = n.div_ceil(fit);
    n.div_ceil(rows)
}

/// Fit the measured figure, allowing for rounding and the font's fixed tracking.
fn figure_style(tk: &Tk, measured: f32, inner: f32, max: f32) -> TextStyle {
    let rem = (1.75 * (inner - tk.r(0.25)) / measured.max(1.)).clamp(1., max);
    frame::figure(tk, rem)
}

/// Balance rows without reserving blank tiles. Measure tabular amounts in the
/// actual font so long currencies can move a tile to the next row.
pub fn row_of(app: &App, cx: &Cx<App>, tk: &Tk, key: &str, label: String, stats: Vec<Stat>) -> El {
    layout(app, cx, tk, key, label, stats, Frame::Card)
}

#[derive(Clone, Copy, PartialEq)]
enum Frame {
    Card,
    Strip,
}

/// A short row of cards above a table. Measure the actual amounts
/// before choosing how many can fit alongside one another.
pub fn strip(app: &App, cx: &Cx<App>, tk: &Tk, key: &str, label: String, stats: Vec<Stat>) -> El {
    layout(app, cx, tk, key, label, stats, Frame::Strip)
}

fn layout(
    app: &App,
    cx: &Cx<App>,
    tk: &Tk,
    key: &str,
    label: String,
    stats: Vec<Stat>,
    frame: Frame,
) -> El {
    let compact = frame == Frame::Strip;
    let gap = if compact { tk.r(0.375) } else { tk.card_gap() };
    let width = cx
        .layout_size(key)
        .map(|[w, _]| w)
        .filter(|w| *w > 0.)
        .unwrap_or_else(|| crate::shell::content_width(app, cx, tk));
    let padding = if compact {
        tk.r(1.5)
    } else {
        2. * frame::pad(tk)
    };
    let measured = stats.iter().map(|s| s.figure_width(tk)).fold(0., f32::max);
    let min = if compact {
        tk.r(9.).max(measured / 1.75 + padding + tk.r(0.25))
    } else {
        tk.r(MIN_TILE)
            .max(measured * (1.25 / 1.75) + padding + tk.r(0.25))
    };
    let per = per_row(stats.len(), width, min, gap);
    let inner = |count: usize| ((width + gap) / count as f32 - gap - padding).max(0.);
    let style = figure_style(tk, measured, inner(per), if compact { 1.25 } else { 1.75 });
    let mut grid = col()
        .key(key.to_owned())
        .w_full()
        .gap(gap)
        .role("region")
        .label(label);
    let mut it = stats.into_iter();
    while it.len() > 0 {
        let count = it.len().min(per);
        let any_spark = it.as_slice()[..count].iter().any(|s| s.spark.is_some());
        let mut r = row()
            .key(format!("{key}-row-{}", it.as_slice()[0].key))
            .w_full()
            .gap(gap)
            .items_stretch();
        for s in it.by_ref().take(count) {
            r = r.child(
                tile(app, tk, s, style, inner(count), any_spark, frame)
                    .grow(1.)
                    .w(0.),
            );
        }
        grid = grid.child(r);
    }
    grid
}

/// The spark's height under a figure.
fn spark_h(tk: &Tk) -> f32 {
    tk.r(2.0)
}

/// The caption: the glyph (muted, or in a signal colour) and the stat's name.
fn caption(
    tk: &Tk,
    glyph: &'static Icon,
    ink: Option<Color>,
    label: &str,
    keep: Option<&str>,
) -> El {
    let style = tk.txs(600.0);
    let r = row()
        .w_full()
        .min_w(0.0)
        .h(frame::caption_h(tk))
        .gap(tk.r(0.375))
        .center_y()
        .child(ic(glyph, tk.r(0.875), ink.unwrap_or(tk.muted_fg)).a11y_hidden());
    let split = keep
        .filter(|k| !k.is_empty())
        .and_then(|k| label.rfind(k).map(|at| label.split_at(at)))
        .filter(|(head, _)| !head.trim().is_empty());
    match split {
        // One text run in two parts: the head cuts, the kept part keeps its width.
        Some((head, tail)) => r.child(
            row()
                .min_w(0.0)
                .shrink()
                .gap(tk.r(0.25))
                .center_y()
                .child(
                    text(head.trim_end().to_owned())
                        .font(style)
                        .color(tk.muted_fg)
                        .truncate()
                        .min_w(0.0)
                        .help_when_truncated(label.to_owned()),
                )
                .child(
                    text(tail.trim_start().to_owned())
                        .font(style)
                        .color(tk.muted_fg)
                        .single_line(),
                ),
        ),
        None => r.child(
            text(label.to_owned())
                .font(style)
                .color(tk.muted_fg)
                .truncate()
                .help_when_truncated(label.to_owned())
                .min_w(0.0),
        ),
    }
}

/// One run of a muted line: its text without the spaces around it, whether it is a kept part
/// (never cut), and whether a space came before it.
#[derive(Debug, PartialEq)]
struct Segment {
    text: String,
    whole: bool,
    space_before: bool,
}

/// `text` split around the first occurrence of each of `keep`, in order.
fn line_segments(text: &str, keep: &[String]) -> Vec<Segment> {
    fn push(out: &mut Vec<Segment>, s: &str, whole: bool, space_before: bool) {
        if !s.trim().is_empty() {
            out.push(Segment {
                text: s.trim().to_owned(),
                whole,
                space_before,
            });
        }
    }
    let starts_spaced = |s: &str| s.starts_with(char::is_whitespace);
    let mut out = Vec::new();
    let mut rest = text;
    for k in keep.iter().filter(|k| !k.trim().is_empty()) {
        if let Some(at) = rest.find(k.as_str()) {
            let before = &rest[..at];
            push(&mut out, before, false, starts_spaced(before));
            // The space before a kept part ends the prose before it.
            push(&mut out, k, true, before.ends_with(char::is_whitespace));
            rest = &rest[at + k.len()..];
        }
    }
    push(&mut out, rest, false, starts_spaced(rest));
    out
}

/// Wrap the explanatory text and move each amount as one unit.
fn kept_line(tk: &Tk, whole: &str, segs: &[Segment], ink: Color) -> El {
    let style = tk.txs(400.0);
    let space = tk.r(0.25);
    let mut r = row()
        .w_full()
        .min_w(0.0)
        .center_y()
        .flex_wrap()
        .help(whole.to_owned());
    for (i, s) in segs.iter().enumerate() {
        let t = text(s.text.clone()).font(style).color(ink);
        let t = if s.whole {
            t.single_line()
        } else {
            t.wrap().min_w(0.)
        };
        r = r.child(if i > 0 && s.space_before {
            t.ml(space)
        } else {
            t
        });
    }
    r
}

fn tile(
    app: &App,
    tk: &Tk,
    s: Stat,
    style: TextStyle,
    inner_w: f32,
    room_for_spark: bool,
    frame: Frame,
) -> El {
    let hide = app.prefs.hide_sensitive();
    let (a, b) = if tk.dark { (0.30, 0.22) } else { (0.06, 0.07) };
    let base = col().key(s.key.clone()).min_w(0.);
    let mut c = if frame == Frame::Strip {
        base.px(tk.r(0.75))
            .py(tk.r(0.625))
            .gap(tk.r(0.25))
            .radius(tk.r(0.875))
            .continuous_corners()
            .fill(tk.card)
    } else {
        base.radius(frame::radius(tk))
            .continuous_corners()
            .fill(tk.card)
            .box_shadow(rune::Shadow {
                y: 1.0,
                blur: 2.0,
                color: Color::BLACK.alpha(a),
                ..rune::Shadow::default()
            })
            .box_shadow(rune::Shadow {
                y: 8.0,
                blur: 24.0,
                spread: -4.0,
                color: Color::BLACK.alpha(b),
                ..rune::Shadow::default()
            })
            .px(frame::pad(tk))
            .pt(frame::pad_top(tk))
            .pb(frame::pad_bottom(tk))
            .gap(frame::gap(tk))
    }
    .child(caption(
        tk,
        s.glyph,
        s.glyph_ink,
        &s.label,
        s.keep.as_deref(),
    ));
    if s.loading {
        let bar = |w: f32, h: f32| {
            row()
                .w(w)
                .h(h)
                .radius(tk.r(0.375))
                .fill(tk.muted.alpha(0.7))
        };
        return c
            .busy(true)
            .label(crate::i18n::t("common:state.loading"))
            .child(
                col()
                    .gap(tk.r(0.5))
                    .child(bar(tk.r(6.0), style.size * 1.1))
                    .child(bar(tk.r(8.0), tk.r(0.75))),
            );
    }
    let figure = match s.figure {
        Figure::Text {
            text: t,
            ink,
            sensitive: sens,
        } => sensitive(t, style, ink.unwrap_or(tk.fg), hide && sens)
            .single_line()
            .truncate()
            .min_w(0.0),
        Figure::Custom { build, .. } => build(style),
    };
    let mut body = col()
        .w_full()
        .min_w(0.0)
        .gap(tk.r(0.125))
        .child(figure.opacity(s.fade));
    if let Some(l) = s.line {
        // Shows in full on hover while cut, but never what the blur hides.
        let blurred = hide && l.sensitive;
        let segs = line_segments(&l.text, &l.keep);
        body = body.child(if !blurred && segs.iter().any(|s| s.whole) {
            kept_line(tk, &l.text, &segs, l.ink.unwrap_or(tk.muted_fg))
        } else {
            revealed_sensitive(
                l.text,
                l.cut,
                tk.txs(400.0),
                l.ink.unwrap_or(tk.muted_fg),
                blurred,
            )
            .single_line()
            .min_w(0.0)
        });
    }
    c = c.child(body);
    if let Some((values, ink)) = s.spark {
        // "Hide all" drops the trend (it tells how the figure moved); "Hide amounts" blurs it.
        let h = s.trend_height.unwrap_or_else(|| {
            if frame == Frame::Strip {
                tk.r(1.0)
            } else {
                spark_h(tk)
            }
        });
        let line = if app.prefs.hide_shares() {
            el().w_full().h(h)
        } else {
            frame::spark(&values, inner_w, h, ink)
        };
        let line = line.privacy(hide);
        c = c.child(col().w_full().grow(1.0).min_h(h).justify_end().child(line));
    } else if room_for_spark {
        c = c.child(el().w_full().grow(1.0));
    }
    if let Some(h) = s.help {
        c = c.help(h);
    }
    match s.action {
        Some((role, aria, f)) => c
            .role(role)
            .label(aria)
            .focusable(true)
            .focus_ring(2.0, 2.0, tk.ring)
            .cursor(rune::Cursor::Pointer)
            .hover(tk.card.mix(tk.fg, if tk.dark { 0.045 } else { 0.03 }))
            .press_scale(0.985)
            .on_press(move |a: &mut App| f(a)),
        None => c.role("group").label(s.label),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_figures_and_a_partial_last_row_fit_at_larger_text_sizes() {
        let size = (920., 720.);
        let spec = rune::AppSpec::new(
            "five tiles",
            size,
            crate::app::tests::quiet_app,
            |app: &App, cx| {
                let tk = Tk::new(true, 1.15);
                let stats = (0..5)
                    .map(|i| {
                        Stat::new(
                            format!("tile-{i}"),
                            &crate::icons::WALLET,
                            "Guthaben",
                            format!("€ 1.234.56{i},89"),
                        )
                    })
                    .collect();
                col()
                    .w_full()
                    .child(row_of(app, cx, &tk, "stats", "Wallets".to_owned(), stats))
            },
        );
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        for width in [920., 520., 920.] {
            rt.set_viewport((width, size.1), 1.);
            for _ in 0..4 {
                rt.frame(1. / 60.);
            }
            let els = rt.elements();
            for i in 0..5 {
                let key = format!("tile-{i}");
                let amount = format!("€ 1.234.56{i},89");
                let tile = els
                    .iter()
                    .find(|e| e.key.as_deref() == Some(&key))
                    .unwrap()
                    .rect;
                let figure = els
                    .iter()
                    .find(|e| e.text.as_deref() == Some(&amount))
                    .unwrap()
                    .rect;
                assert!(figure[0] >= tile[0] && figure[0] + figure[2] <= tile[0] + tile[2] + 0.5);
                if i == 4 {
                    assert!((tile[0] + tile[2] - width).abs() < 1.);
                }
            }
        }
    }

    const DETAIL: &str = "0.12345678 BTC taxable · 0.87654321 BTC tax-free since 2024";

    fn narrow_tile(app: &App, _: &mut Cx<App>) -> El {
        let tk = Tk::new(true, 1.0);
        let s = Stat::new("t", &crate::icons::WALLET, "Wallet", "1.00000000")
            .sensitive(true)
            .line_with(DETAIL, None, true);
        col().child(col().w(140.0).min_w(0.0).child(tile(
            app,
            &tk,
            s,
            TextStyle::new(20.0, 600.0),
            100.0,
            false,
            Frame::Card,
        )))
    }

    fn hovers(privacy: crate::app::Privacy) -> Vec<String> {
        let spec = rune::AppSpec::new(
            "tile",
            (600.0, 300.0),
            crate::app::tests::quiet_app,
            narrow_tile,
        );
        let mut rt =
            rune::App::new(spec).headless_runtime((600.0, 300.0), rune::Env::new(true, 1.0));
        rt.state.prefs.privacy = privacy;
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
        crate::ui::oneline::probe::hovers(&rt.elements())
    }

    /// A cut amount line shows in full on hover, but not while amounts are hidden: the hover
    /// would show what the blur hides.
    #[test]
    fn a_hidden_line_is_not_revealed_on_hover() {
        use crate::app::Privacy;
        assert!(hovers(Privacy::Normal).contains(&DETAIL.to_owned()));
        for p in [Privacy::HideAmounts, Privacy::HideAll] {
            assert!(
                hovers(p).iter().all(|h| !h.contains("0.876")),
                "{p:?}: {:?}",
                hovers(p)
            );
        }
    }

    const INCLUDES: &str = "Includes € 1,234.56 income · −€ 567.89 tax-free (Altbestand)";
    const AMOUNTS: [&str; 2] = ["€ 1,234.56", "−€ 567.89"];

    fn gain_tile(app: &App, _: &mut Cx<App>) -> El {
        let tk = Tk::new(true, 1.0);
        let s = Stat::new("t", &crate::icons::TRENDING_UP, "Gain", "€ 9,876.54")
            .line(INCLUDES)
            .line_keep_whole(AMOUNTS.iter().map(|a| (*a).to_owned()).collect());
        col().child(
            col().w(190.0).min_w(0.0).child(
                tile(
                    app,
                    &tk,
                    s,
                    TextStyle::new(20.0, 600.0),
                    150.0,
                    false,
                    Frame::Card,
                )
                .key("tile"),
            ),
        )
    }

    /// In a narrow tile the "Includes …" line wraps its prose and keeps each amount whole and
    /// inside the tile; the whole line shows on hover.
    #[test]
    fn a_narrow_gain_line_keeps_its_amounts_whole() {
        let spec = rune::AppSpec::new(
            "tile",
            (600.0, 300.0),
            crate::app::tests::quiet_app,
            gain_tile,
        );
        let mut rt =
            rune::App::new(spec).headless_runtime((600.0, 300.0), rune::Env::new(true, 1.0));
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
        let els = rt.elements();
        let tile = els
            .iter()
            .find(|e| e.key.as_deref() == Some("tile"))
            .unwrap();
        let right = tile.rect[0] + tile.rect[2];
        let tk = Tk::new(true, 1.0);
        for a in AMOUNTS {
            let e = els
                .iter()
                .find(|e| e.text.as_deref() == Some(a))
                .unwrap_or_else(|| panic!("{a} is its own text"));
            let w = rune::text::measure(a, &[], tk.txs(400.0), None).0;
            assert!(e.rect[2] >= w - 0.5, "{a} stays whole: {:?}", e.rect);
            assert!(e.rect[0] + e.rect[2] <= right + 0.5, "{a}: {:?}", e.rect);
        }
        assert!(
            crate::ui::oneline::probe::hovers(&els).contains(&INCLUDES.to_owned()),
            "the whole line on hover"
        );
    }
}
