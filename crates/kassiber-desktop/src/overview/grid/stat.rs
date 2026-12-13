//! The stat tile the pages' top strips share with the home screen (an owner request): each stat
//! its own tile in the home screen's look (`frame`: the card tone, soft lift, continuous corner,
//! a glyph-and-name caption), one big figure, one muted line, and a sparkline where the stat has
//! a trend. Tiles sit in a row with the home screen's gutter and wrap into even rows when the
//! page is narrow. A tile that only says "all is well" is left out by its page; the page keeps
//! that information elsewhere.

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
    /// Built in the row's figure style; `chars` is its text's length (for the row's sizing).
    Custom {
        chars: usize,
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
            chars: shown.chars().count(),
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
        let style = frame::figure(tk, if inner >= tk.r(25.) { 2.25 } else { 1.8 });
        tile(app, tk, self, style, inner, false).w(width)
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
                revealed_sensitive(
                    l.text,
                    l.cut,
                    tk.txs(400.),
                    l.ink.unwrap_or(tk.muted_fg),
                    hide && l.sensitive,
                )
                .single_line()
                .min_w(0.),
            );
        }
        let style = tk.tbase(600.).features("'tnum' 1");
        let value = match self.figure {
            Figure::Text {
                text,
                ink,
                sensitive: mask,
            } => sensitive(text, style, ink.unwrap_or(tk.fg), hide && mask).wrap_anywhere(),
            Figure::Custom { build, .. } => build(style),
        };
        let r = row()
            .key(self.key)
            .w_full()
            .grow(1.)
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
    /// income": only the prose around them is cut at its end, and the whole line shows on
    /// hover while it is cut. Parts not in the line are ignored.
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
const MIN_TILE: f32 = 10.5;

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

/// The figure size (rem) for the longest figure in `width`: 1.75 rem where it fits, down to
/// 1.25 rem (tabular digits are about 0.6 em wide).
pub fn figure_rem(chars: usize, inner_w: f32, rem: f32) -> f32 {
    if chars == 0 {
        return 1.75;
    }
    (inner_w / (chars as f32 * 0.6) / rem).clamp(1.25, 1.75)
}

/// The stats as a row of tiles under `key`; `label` names the group. The row measures itself
/// (one frame behind, as the home screen does).
pub fn row_of(app: &App, cx: &Cx<App>, tk: &Tk, key: &str, label: String, stats: Vec<Stat>) -> El {
    let gap = tk.card_gap();
    let width = cx.layout_size(key).map(|[w, _]| w).unwrap_or_else(|| {
        let win = if app.shell.window_w > 0.0 {
            app.shell.window_w
        } else {
            1440.0
        };
        (win - tk.r(18.0)).max(tk.r(30.0))
    });
    let n = stats.len();
    let per = per_row(n, width, tk.r(MIN_TILE), gap);
    let tile_w = (width - (per as f32 - 1.0) * gap) / per as f32;
    let chars = stats
        .iter()
        .filter_map(|s| match &s.figure {
            _ if s.loading => None,
            Figure::Text { text, .. } => Some(text.chars().count()),
            Figure::Custom { chars, .. } => Some(*chars),
        })
        .max()
        .unwrap_or(10)
        .max(4);
    let style = frame::figure(
        tk,
        figure_rem(chars, tile_w - 2.0 * frame::pad(tk), tk.r(1.0)),
    );
    let any_spark = stats.iter().any(|s| s.spark.is_some());
    let mut grid = col()
        .key(key.to_owned())
        .w_full()
        .gap(gap)
        .role("region")
        .label(label);
    let mut it = stats.into_iter().peekable();
    while it.peek().is_some() {
        let mut r = row().w_full().gap(gap).items_stretch();
        for _ in 0..per {
            r = match it.next() {
                Some(s) => r.child(
                    tile(app, tk, s, style, tile_w - 2.0 * frame::pad(tk), any_spark)
                        .grow(1.0)
                        .w(0.0),
                ),
                None => r.child(el().grow(1.0).w(0.0)),
            };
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

/// A muted line whose kept parts stay whole: the prose between them is cut at its end, and
/// each cut run shows the whole line on hover.
fn kept_line(tk: &Tk, whole: &str, segs: &[Segment], ink: Color) -> El {
    let style = tk.txs(400.0);
    let space = tk.r(0.25);
    let mut r = row().w_full().min_w(0.0).center_y();
    for (i, s) in segs.iter().enumerate() {
        let t = text(s.text.clone()).font(style).color(ink);
        let t = if s.whole {
            t.single_line()
        } else {
            t.truncate().shrink().help_when_truncated(whole.to_owned())
        };
        r = r.child(if i > 0 && s.space_before {
            t.ml(space)
        } else {
            t
        });
    }
    r
}

fn tile(app: &App, tk: &Tk, s: Stat, style: TextStyle, inner_w: f32, room_for_spark: bool) -> El {
    let hide = app.prefs.hide_sensitive();
    let (a, b) = if tk.dark { (0.30, 0.22) } else { (0.06, 0.07) };
    let mut c = col()
        .key(s.key.clone())
        .min_w(0.0)
        .radius(frame::radius(tk))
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
        let h = s.trend_height.unwrap_or_else(|| spark_h(tk));
        let line = if app.prefs.hide_shares() {
            el().w_full().h(h)
        } else {
            frame::spark(&values, inner_w, h, ink)
        };
        let line = if hide { line.blur(3.5) } else { line };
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

    /// A line splits around its kept amounts, which keep the spaces that set them apart.
    #[test]
    fn a_line_splits_around_its_amounts() {
        let keep = vec!["€ 1.234,56".to_owned(), "−€ 567,89".to_owned()];
        let segs = line_segments(
            "Enthält € 1.234,56 Einkünfte · −€ 567,89 steuerfrei (Altbestand)",
            &keep,
        );
        let got: Vec<_> = segs
            .iter()
            .map(|s| (s.text.as_str(), s.whole, s.space_before))
            .collect();
        assert_eq!(
            got,
            [
                ("Enthält", false, false),
                ("€ 1.234,56", true, true),
                ("Einkünfte ·", false, true),
                ("−€ 567,89", true, true),
                ("steuerfrei (Altbestand)", false, true),
            ]
        );
        // An amount the line does not hold is ignored; nothing is kept.
        let segs = line_segments("Realised in the period", &keep);
        assert!(segs.iter().all(|s| !s.whole), "{segs:?}");
    }

    const INCLUDES: &str = "Includes € 1,234.56 income · −€ 567.89 tax-free (Altbestand)";
    const AMOUNTS: [&str; 2] = ["€ 1,234.56", "−€ 567.89"];

    fn gain_tile(app: &App, _: &mut Cx<App>) -> El {
        let tk = Tk::new(true, 1.0);
        let s = Stat::new("t", &crate::icons::TRENDING_UP, "Gain", "€ 9,876.54")
            .line(INCLUDES)
            .line_keep_whole(AMOUNTS.iter().map(|a| (*a).to_owned()).collect());
        col().child(
            col()
                .w(190.0)
                .min_w(0.0)
                .child(tile(app, &tk, s, TextStyle::new(20.0, 600.0), 150.0, false).key("tile")),
        )
    }

    /// In a narrow tile the "Includes …" line cuts its prose and keeps each amount whole and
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

    #[test]
    fn tiles_wrap_into_even_rows() {
        let (min, gap) = (200.0, 12.0);
        assert_eq!(per_row(6, 1300.0, min, gap), 6);
        assert_eq!(
            per_row(6, 1100.0, min, gap),
            3,
            "five fit, so two rows of three"
        );
        assert_eq!(per_row(4, 1100.0, min, gap), 4);
        assert_eq!(
            per_row(4, 700.0, min, gap),
            2,
            "three fit, so two rows of two"
        );
        assert_eq!(per_row(5, 700.0, min, gap), 3);
        assert_eq!(per_row(3, 100.0, min, gap), 1);
        assert_eq!(per_row(0, 900.0, min, gap), 1);
    }

    #[test]
    fn figures_shrink_to_fit_the_longest() {
        assert_eq!(figure_rem(4, 400.0, 16.0), 1.75);
        assert!((figure_rem(12, 160.0, 16.0) - 160.0 / 7.2 / 16.0).abs() < 1e-4);
        assert_eq!(figure_rem(40, 100.0, 16.0), 1.25);
    }
}
