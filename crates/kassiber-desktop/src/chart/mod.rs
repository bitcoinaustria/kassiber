//! The BTC activity chart (overview-dashboard/BtcActivityChart.tsx and model.ts).
//!
//! `data` ports the model pipeline, `axes` the scales, `plot` draws, `tooltip` holds the hover
//! cards and the basis-gap popover, `toolbar` the range/scale footer and gear menu, `interact`
//! the zoom / pan / measure gestures and keys, and `expanded` the full-window dialog.
//!
//! The web keeps the period per book in the persisted UI store and mirrors chart settings in
//! the URL; here they live in `ChartUi` for the session.

pub(crate) mod axes;
mod brush;
mod controls;
mod data;
mod expanded;
mod interact;
mod plot;
pub(crate) use plot::over_card;
mod strings;
mod tip_place;
mod toolbar;
mod tooltip;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use rune::{Color, Cx, El, Live, Shape, Tx, canvas, col, el, row, text};

use crate::app::{App, Reply};
use crate::format;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::model::{self, Snapshot};
use crate::theme::Tk;
use crate::ui::{ic, outline_button};

pub(crate) use axes::nice_ticks;
pub use data::{AFlow, Period};
use data::{Pt, Range, Win};
pub use interact::{GestureKind, PlotGesture};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SeriesKey {
    Primary,
    PortfolioValue,
    Events,
    Basis,
    Price,
}

impl SeriesKey {
    const ALL: [SeriesKey; 5] = [
        SeriesKey::Primary,
        SeriesKey::PortfolioValue,
        SeriesKey::Events,
        SeriesKey::Basis,
        SeriesKey::Price,
    ];
    fn id(self) -> &'static str {
        match self {
            SeriesKey::Primary => "balance",
            SeriesKey::PortfolioValue => "value",
            SeriesKey::Events => "activity",
            SeriesKey::Basis => "averageCost",
            SeriesKey::Price => "price",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Visible {
    pub primary: bool,
    pub portfolio_value: bool,
    pub price: bool,
    pub basis: bool,
    pub events: bool,
}

impl Visible {
    /// What a lens starts with. The price has a lens of its own: over the balance it is one
    /// press away in the legend.
    pub fn of(lens: Lens) -> Visible {
        Visible {
            primary: true,
            portfolio_value: false,
            price: lens == Lens::Price,
            basis: true,
            events: true,
        }
    }
    /// The switched-on series, for the `chartSeries` preference.
    pub fn ids(&self) -> Vec<&'static str> {
        SeriesKey::ALL
            .into_iter()
            .filter(|k| self.get(*k))
            .map(SeriesKey::id)
            .collect()
    }
    pub fn from_ids(on: &[&str]) -> Visible {
        let on = |k: SeriesKey| on.contains(&k.id());
        Visible {
            primary: on(SeriesKey::Primary),
            portfolio_value: on(SeriesKey::PortfolioValue),
            price: on(SeriesKey::Price),
            basis: on(SeriesKey::Basis),
            events: on(SeriesKey::Events),
        }
    }
    pub fn get(&self, k: SeriesKey) -> bool {
        match k {
            SeriesKey::Primary => self.primary,
            SeriesKey::PortfolioValue => self.portfolio_value,
            SeriesKey::Price => self.price,
            SeriesKey::Basis => self.basis,
            SeriesKey::Events => self.events,
        }
    }
    fn toggle(&mut self, k: SeriesKey) {
        let v = match k {
            SeriesKey::Primary => &mut self.primary,
            SeriesKey::PortfolioValue => &mut self.portfolio_value,
            SeriesKey::Price => &mut self.price,
            SeriesKey::Basis => &mut self.basis,
            SeriesKey::Events => &mut self.events,
        };
        *v = !*v;
    }
}

/// What the chart is about: the balance with the activity on it, or the BTC price with the
/// book's own receipts and payments on it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Lens {
    #[default]
    Balance,
    Price,
}

impl Lens {
    pub const ALL: [Lens; 2] = [Lens::Balance, Lens::Price];
    /// The `chartLens` preference.
    pub fn id(self) -> &'static str {
        match self {
            Lens::Balance => "balance",
            Lens::Price => "price",
        }
    }
    pub fn from_id(id: &str) -> Option<Lens> {
        Lens::ALL.into_iter().find(|l| l.id() == id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum View {
    Compact = 0,
    Expanded = 1,
}

/// A navigator gesture: which part is held and the window at the press.
#[derive(Clone, Copy, Debug)]
pub struct BrushDrag {
    pub part: BrushPart,
    pub at_press: Win,
}

pub use crate::ui::navigator::Part as BrushPart;

/// Which popover/menu of the chart is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartPopup {
    Gear(View),
    GearIncoming(View),
    GearOutgoing(View),
    Year(View),
    /// The basis-gap popover, from the header note (0) or the region label (1).
    BasisGap(View, u8),
}

/// A plot's cached geometry and the inputs it was built for.
type GeoSlot = Option<((SnapKey, PlotSettings), Rc<Geo>)>;

pub struct ChartUi {
    pub period: Period,
    pub lens: Lens,
    /// The legend's switches, per lens.
    pub vis: [Visible; 2],
    pub active: Option<SeriesKey>,
    pub inc_min: f64,
    pub out_min: f64,
    pub group: bool,
    pub log_y: bool,
    pub log_x: bool,
    pub fit: bool,
    /// The Price lens' own fit: a price has no meaningful zero, so it starts fitted.
    pub price_fit: bool,
    pub show_last: bool,
    /// The visible time window per view; `None` is the range chip's.
    pub brush: [Option<Win>; 2],
    pub drag: [Option<BrushDrag>; 2],
    /// Where (window x) a press on the navigator's dimmed track just brought the window,
    /// until the pointer moves away: the track stays on top there, so a second click pairs
    /// with the first as a double-click instead of landing on the window.
    pub track_press: [Option<f32>; 2],
    pub brush_hover: [bool; 2],
    pub hover: [Option<usize>; 2],
    pub hover_dot: [Option<usize>; 2],
    /// Pointer in plot points while hovering, moved without re-running the view.
    pub tip_pos: Live<[f32; 2]>,
    /// The hover card's offset from the pointer per view, re-placed as the pointer moves.
    pub tip_delta: [Live<[f32; 2]>; 2],
    pub expanded: bool,
    pub popup: Option<ChartPopup>,
    /// A press on the plot that may become a zoom, measure or pan drag.
    pub gesture: [Option<PlotGesture>; 2],
    /// A kept measurement, as two indices into `Geo::display`.
    pub measure: [Option<(usize, usize)>; 2],
    /// The next drag on the plot measures (the gear menu's "Measure").
    pub measure_armed: bool,
    /// Horizontal crosshair line with value labels on the axes.
    pub crosshair: bool,
    /// Pointer y in the plot, for the crosshair.
    pub cross_y: [Option<f32>; 2],
    /// Percent change from the start of the visible range instead of absolute values.
    pub pct: bool,
    /// Left-over wheel travel: horizontal, vertical, pinch.
    pub wheel_acc: [[f32; 3]; 2],
    cache: RefCell<Option<Cache>>,
    geo: RefCell<[GeoSlot; 2]>,
}

impl Default for ChartUi {
    fn default() -> Self {
        ChartUi {
            period: Period::Auto,
            lens: Lens::Balance,
            vis: Lens::ALL.map(Visible::of),
            active: None,
            inc_min: data::DEFAULT_INCOMING_MIN,
            out_min: data::DEFAULT_OUTGOING_MIN,
            group: true,
            log_y: false,
            log_x: false,
            fit: false,
            price_fit: true,
            show_last: true,
            brush: [None; 2],
            drag: [None; 2],
            track_press: [None; 2],
            brush_hover: [false; 2],
            hover: [None; 2],
            hover_dot: [None; 2],
            tip_pos: Live::new([0.0, 0.0]),
            tip_delta: [Live::new([0.0, 0.0]), Live::new([0.0, 0.0])],
            expanded: false,
            popup: None,
            gesture: [None; 2],
            measure: [None; 2],
            measure_armed: false,
            crosshair: true,
            cross_y: [None; 2],
            pct: false,
            wheel_acc: [[0.0; 3]; 2],
            cache: RefCell::new(None),
            geo: RefCell::new([None, None]),
        }
    }
}

impl Visible {
    /// The series a lens draws: the Price lens leaves out the balance and the portfolio value,
    /// and its price line is always on.
    fn through(self, lens: Lens) -> Visible {
        match lens {
            Lens::Balance => self,
            Lens::Price => Visible {
                primary: false,
                portfolio_value: false,
                price: true,
                ..self
            },
        }
    }
}

impl ChartUi {
    pub fn fitted(&self) -> bool {
        match self.lens {
            Lens::Balance => self.fit,
            Lens::Price => self.price_fit,
        }
    }
    pub fn toggle_fit(&mut self) {
        match self.lens {
            Lens::Balance => self.fit = !self.fit,
            Lens::Price => self.price_fit = !self.price_fit,
        }
    }
    pub fn set_lens(&mut self, lens: Lens) {
        self.lens = lens;
        // A legend entry of the other lens can no longer report that the pointer left it.
        self.active = None;
        self.hover_dot = [None; 2];
    }
    pub fn set_period(&mut self, p: Period) {
        self.period = p;
        self.brush = [None; 2];
        self.hover = [None; 2];
        self.hover_dot = [None; 2];
        self.clear_plot_tools();
    }
    pub fn enable_log_time(&mut self, on: bool) {
        self.log_x = on;
        if on && self.period != Period::All {
            self.set_period(Period::All);
        }
    }
    pub fn set_inc_min(&mut self, v: f64) {
        self.inc_min = controls::clamp_min(v);
    }
    pub fn set_out_min(&mut self, v: f64) {
        self.out_min = controls::clamp_min(v);
    }
    pub fn mins_default(&self) -> bool {
        self.inc_min == data::DEFAULT_INCOMING_MIN && self.out_min == data::DEFAULT_OUTGOING_MIN
    }
}

impl PlotSettings {
    fn min_for(&self, flow: AFlow) -> f64 {
        match flow {
            AFlow::Incoming => self.inc_min,
            AFlow::Outgoing | AFlow::Fee => self.out_min,
            AFlow::Movement => self.inc_min.min(self.out_min),
        }
    }
}

type SnapKey = (usize, u64, usize, usize, usize, crate::i18n::Lang);

/// Both timelines index the same events. Range changes only select a slice.
struct Cache {
    key: SnapKey,
    auto: Period,
    intraday: Timeline,
    daily: Timeline,
    years: Vec<(i32, usize)>,
    selectable: Vec<Period>,
}

struct Timeline {
    display: Arc<Vec<Pt>>,
    times: Arc<Vec<f64>>,
    mini: Arc<Vec<(f64, f64)>>,
    /// The navigator's line in the Price lens.
    mini_price: Arc<Vec<(f64, f64)>>,
    has_fiat: bool,
    has_price: bool,
    /// (display column, index into the shared intraday history), in column order.
    activity: Vec<(usize, usize)>,
}

impl Timeline {
    fn new(display: Arc<Vec<Pt>>, mut activity: Vec<(usize, usize)>) -> Self {
        let times: Vec<_> = display.iter().map(|p| p.sort_ms).collect();
        let bal: Vec<_> = display.iter().map(|p| p.brush_bal).collect();
        let mini = data::mini_series(&times, &bal, brush::MINI_BUCKETS);
        let (price_times, prices): (Vec<_>, Vec<_>) = display
            .iter()
            .filter_map(|p| Some((p.sort_ms, p.l_price.filter(|v| v.is_finite() && *v > 0.0)?)))
            .unzip();
        let mini_price = data::mini_series(&price_times, &prices, brush::MINI_BUCKETS);
        let has_fiat = display.iter().any(|p| {
            [p.l_price, p.l_val, p.l_avg]
                .into_iter()
                .flatten()
                .any(|v| v.is_finite() && v > 0.0)
        });
        // Stable for equal anchors, including several transfers on the same day.
        activity.sort_by_key(|&(col, _)| col);
        Self {
            display,
            times: Arc::new(times),
            mini: Arc::new(mini),
            mini_price: Arc::new(mini_price),
            has_fiat,
            has_price: !price_times.is_empty(),
            activity,
        }
    }
}

/// Only the inputs that affect geometry, independent of hover and other live controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PlotSettings {
    view: View,
    lens: Lens,
    period: Period,
    vis: [Visible; 2],
    inc_min: f64,
    out_min: f64,
    group: bool,
    log_y: bool,
    log_x: bool,
    fit: bool,
    pct: bool,
    brush: Option<Win>,
}

/// One view's plotted geometry (everything but pixel positions).
pub struct Geo {
    pub resolved: Period,
    /// The lens drawn: Balance while the history has no fiat figure to draw a price from.
    pub lens: Lens,
    /// All plotted points (`plottedData`).
    pub all_len: usize,
    pub last_date: Option<String>,
    /// `chartDisplayData` over the whole history; ranges index it.
    pub display: Arc<Vec<Pt>>,
    pub display_times: Arc<Vec<f64>>,
    pub sampling: Sampling,
    /// The visible time window.
    pub win: Win,
    /// The range chip's window, which Reset zoom returns to.
    pub chip: Win,
    /// The display points the window shows (the carried point before it, then those inside).
    pub range: Range,
    /// The window was moved off the chip's range (zoom, pan, navigator).
    pub zoomed: bool,
    /// The display index of each plot column (the window, sampled; a carried balance at
    /// either edge repeats its point's index).
    pub plot_idx: Vec<usize>,
    /// The navigator's mini balance line over the whole history.
    pub mini: Arc<Vec<(f64, f64)>>,
    /// Lines show percent change from the first visible value.
    pub pct: bool,
    pub plot: Vec<Pt>,
    pub markers: Vec<Pt>,
    pub max_size: f64,
    pub xaxis: axes::XAxis,
    pub btc_axis: axes::YAxis,
    pub price_axis: axes::YAxis,
    pub fiat_axis: bool,
    /// The plot has a single value axis, on its right: the Price lens, and the balance while
    /// none of the fiat lines is on it.
    pub one_axis: bool,
    /// Whether the history has any fiat figure at all. Without a rate every price, value and
    /// basis point is 0, and their lines, tags and axis would draw a made-up 0–1 scale.
    pub has_fiat: bool,
    /// Whether it has a price, which the Price lens needs: a cost basis alone is a fiat figure.
    pub has_price: bool,
    pub btc_tag_domain: Option<(f64, f64)>,
    pub last_bal: Option<f64>,
    pub last_price: Option<f64>,
    pub last_value: Option<f64>,
    pub last_avg: Option<f64>,
    pub basis_trusted: bool,
    pub region: Option<f64>,
    pub counts: Counts,
    pub sums: Sums,
    pub range_change: Option<(i128, Option<f64>)>,
    /// The Price lens: how the price moved over the range, and its highest and lowest close.
    pub price_change: Option<data::PriceChange>,
    pub extremes: Option<[data::Extreme; 2]>,
    /// The average cost lies beyond the fitted price scale, on this side of it.
    pub basis_off: Option<data::Beyond>,
    /// The full window's Price lens: what came in and went out per day, week or month. Together
    /// they are `sums`' received and spent.
    pub flow_step: data::FlowStep,
    pub flows: Vec<data::Flow>,
    pub years: Vec<(i32, usize)>,
    pub selectable: Vec<Period>,
}

impl Geo {
    /// The navigator shows (and the zoom works) once the history has a few points.
    pub fn navigable(&self) -> bool {
        self.display.len() > 3
    }
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Counts {
    pub visible: usize,
    pub inc_total: usize,
    pub inc_visible: usize,
    pub out_total: usize,
    pub out_visible: usize,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Sums {
    pub received: f64,
    pub spent: f64,
    pub movement: f64,
    pub fee: f64,
}

fn snap_key(s: &Snapshot) -> SnapKey {
    // The language is part of the key: the pipeline bakes tick and detail dates into its points.
    // The snapshot's revision: a refresh that changes values but not counts (a corrected
    // price, reprocessed journals) is a new snapshot at the same address.
    (
        // Only hand-built snapshots lack a revision. Parsed snapshots can
        // move with App after headless startup without losing the prepared plot.
        if s.rev == 0 {
            s as *const Snapshot as usize
        } else {
            0
        },
        s.rev,
        s.portfolio_series.len(),
        s.activity_txs.len(),
        s.txs.len(),
        crate::i18n::lang(),
    )
}

/// Pure data work, also used by the snapshot worker. No Rune objects cross threads.
fn prepare(s: &Snapshot) -> Cache {
    let events = data::events(s);
    let points = data::build(s, &events);
    let mut daily = Vec::with_capacity(points.len() - events.len());
    let mut stops = Vec::with_capacity(events.len());
    let mut anchors = Vec::with_capacity(events.len());
    for (i, p) in points.iter().enumerate() {
        if let Some(ev) = &p.ev {
            stops.push((i, i));
            if let Some(col) = ev.daily_anchor {
                anchors.push((col, i));
            }
        } else {
            daily.push(p.clone());
        }
    }
    let (lo, hi) = data::history_bounds(s, &events);
    Cache {
        key: snap_key(s),
        auto: data::resolve(s, &events, Period::Auto),
        intraday: Timeline::new(points, stops),
        daily: Timeline::new(Arc::new(daily), anchors),
        years: data::years(&events),
        selectable: data::selectable(data::history_years(lo, hi)),
    }
}

pub(crate) struct PreparedChart {
    cache: Cache,
    plots: [Option<(PlotSettings, Geo)>; 2],
}

#[derive(Clone, Copy)]
pub(crate) struct ChartPrepare {
    compact: Option<PlotSettings>,
    expanded: Option<PlotSettings>,
}

impl ChartPrepare {
    pub(crate) fn prepare(self, s: &Snapshot, live: &std::sync::Weak<()>) -> Option<PreparedChart> {
        live.upgrade()?;
        let cache = prepare(s);
        let mut plots: [Option<(PlotSettings, Geo)>; 2] = [None, None];
        if let Some(settings) = self.compact {
            live.upgrade()?;
            let plot = build_geo(&settings, s, &cache);
            plots[View::Compact as usize] = Some((settings, plot));
        }
        if let Some(settings) = self.expanded {
            live.upgrade()?;
            let plot = build_geo(&settings, s, &cache);
            plots[View::Expanded as usize] = Some((settings, plot));
        }
        Some(PreparedChart { cache, plots })
    }
}

#[cfg(test)]
impl PlotSettings {
    pub(crate) fn prepare(self, s: &Snapshot) -> PreparedChart {
        let live = std::sync::Arc::new(());
        let spec = match self.view {
            View::Compact => ChartPrepare {
                compact: Some(self),
                expanded: None,
            },
            View::Expanded => ChartPrepare {
                compact: None,
                expanded: Some(self),
            },
        };
        spec.prepare(s, &std::sync::Arc::downgrade(&live))
            .expect("live token is alive")
    }
}

impl ChartUi {
    pub(crate) fn settings(&self, view: View) -> PlotSettings {
        PlotSettings {
            view,
            lens: self.lens,
            period: self.period,
            vis: self.vis,
            inc_min: self.inc_min,
            out_min: self.out_min,
            group: self.group,
            log_y: self.log_y,
            log_x: self.log_x,
            fit: self.fitted(),
            pct: self.pct,
            brush: self.brush[view as usize],
        }
    }

    pub(crate) fn prepare_spec(&self, compact_visible: bool) -> Option<ChartPrepare> {
        let compact = compact_visible.then(|| self.settings(View::Compact));
        let expanded = self.expanded.then(|| self.settings(View::Expanded));
        (compact.is_some() || expanded.is_some()).then_some(ChartPrepare { compact, expanded })
    }

    #[cfg(test)]
    pub(crate) fn has_prepared_geo(&self, s: &Snapshot, view: View) -> bool {
        let expected = (snap_key(s), self.settings(view));
        self.geo.borrow()[view as usize]
            .as_ref()
            .is_some_and(|(k, _)| *k == expected)
    }

    /// Preserve the worker's revision, language and plot settings for validity checks.
    pub(crate) fn install(
        &mut self,
        snapshot: Option<&Snapshot>,
        prepared: Option<PreparedChart>,
    ) -> impl Send + use<> {
        let old = std::mem::take(self.geo.get_mut())
            .map(|slot| slot.and_then(|(_, g)| Rc::try_unwrap(g).ok()));
        let cache = prepared.map(|PreparedChart { cache, plots }| {
            let snapshot = snapshot.expect("prepared chart has a snapshot");
            debug_assert_eq!(cache.key.1, snapshot.rev);
            let geo_slots = self.geo.get_mut();
            for (settings, plot) in plots.into_iter().flatten() {
                geo_slots[settings.view as usize] = Some(((cache.key, settings), Rc::new(plot)));
            }
            cache
        });
        (std::mem::replace(self.cache.get_mut(), cache), old)
    }
}

fn with_cache<R>(ui: &ChartUi, s: &Snapshot, f: impl FnOnce(&Cache) -> R) -> R {
    let key = snap_key(s);
    let mut c = ui.cache.borrow_mut();
    if c.as_ref().is_none_or(|cache| cache.key != key) {
        *c = Some(prepare(s));
    }
    f(c.as_ref().unwrap())
}

fn geo(ui: &ChartUi, s: &Snapshot, view: View) -> Rc<Geo> {
    let key = (snap_key(s), ui.settings(view));
    if let Some((k, g)) = &ui.geo.borrow()[view as usize]
        && *k == key
    {
        return g.clone();
    }
    let g = Rc::new(with_cache(ui, s, |c| build_geo(&key.1, s, c)));
    ui.geo.borrow_mut()[view as usize] = Some((key, g.clone()));
    g
}

fn build_geo(ui: &PlotSettings, s: &Snapshot, c: &Cache) -> Geo {
    let expanded = ui.view == View::Expanded;
    // Prices exist for every timeline or for none: both are built from the same history.
    let lens = if c.daily.has_price {
        ui.lens
    } else {
        Lens::Balance
    };
    let price_lens = lens == Lens::Price;
    let vis = ui.vis[lens as usize].through(lens);
    let has_fiat = c.daily.has_fiat;
    let one_axis = price_lens || !(has_fiat && (vis.price || vis.basis || vis.portfolio_value));
    let resolved = if ui.period == Period::Auto {
        c.auto
    } else {
        ui.period
    };
    let intraday = resolved == Period::D30;
    let timeline = if intraday { &c.intraday } else { &c.daily };
    let plotted = &c.intraday.display;
    let display = timeline.display.clone();
    let display_times = timeline.times.clone();
    let chip = data::chip_win(&display, resolved);
    let (t_first, t_last) = (
        display_times.first().copied().unwrap_or(0.0),
        display_times.last().copied().unwrap_or(0.0),
    );
    let win = ui
        .brush
        .map(|w| data::clamp_win(w, t_first, t_last))
        .unwrap_or(chip);
    let span = data::window_span(&display_times, win);
    let range = Range {
        start: span.carry.unwrap_or(span.first),
        end: span
            .end
            .saturating_sub(1)
            .max(span.carry.unwrap_or(span.first)),
    };
    // The points inside the window (the carried one before it only feeds the line's start).
    let selected: &[Pt] = &display[span.first..span.end];
    // The full history is already ordered by anchor. A pan only visits
    // events under the selected columns, excluding the carried balance.
    let events = &timeline.activity;
    let first = events.partition_point(|&(col, _)| col < span.first);
    let end = events.partition_point(|&(col, _)| col < span.end);
    let mut counts = Counts::default();
    let mut sums = Sums::default();
    let mut drawable = Vec::new();
    let mut moves = Vec::new();
    for &(col, i) in &events[first..end] {
        let p = &plotted[i];
        let e = p.ev.as_ref().unwrap();
        let visible = vis.events
            && e.flow != AFlow::Fee
            // A move between own wallets or layers was no trade at that price.
            && !(price_lens && e.flow == AFlow::Movement)
            && (if e.size > 0.0 { e.size } else { e.activity_btc }) >= ui.min_for(e.flow);
        match e.flow {
            AFlow::Incoming => {
                sums.received += e.activity_btc;
                counts.inc_total += 1;
                counts.inc_visible += usize::from(visible);
            }
            AFlow::Outgoing | AFlow::Fee => {
                counts.out_total += 1;
                counts.out_visible += usize::from(visible);
                if e.flow == AFlow::Outgoing {
                    sums.spent += e.activity_btc;
                }
            }
            AFlow::Movement => sums.movement += e.activity_btc,
        }
        if expanded && vis.events {
            moves.push((p.sort_ms, e.flow, e.activity_btc));
        }
        if e.fee > 0.0 {
            sums.fee += e.fee;
        } else if e.flow == AFlow::Fee {
            sums.fee += e.activity_btc;
        }
        if visible {
            counts.visible += 1;
            let balance = if intraday { p.balance } else { e.marker_bal };
            if price_lens || !ui.log_y || balance > 0.0 {
                drawable.push((col - span.first, p));
            }
        }
    }
    let sampling = Sampling {
        lens,
        max: data::sample_max(resolved, expanded),
    };
    let (cols, extremes) = sampling.columns(&display, &display_times, win);
    let plot_idx: Vec<usize> = cols.iter().map(|c| c.0).collect();
    let pos = |v: Option<f64>| v.filter(|v| v.is_finite() && *v > 0.0);
    let mut plot: Vec<Pt> = if ui.log_y {
        cols.iter()
            .map(|&(i, at)| {
                let mut p = column_point(&display[i], i, at, &display_times);
                p.l_bal = pos(p.l_bal);
                p.l_val = pos(p.l_val);
                p.l_price = pos(p.l_price);
                p.l_avg = pos(p.l_avg);
                p
            })
            .collect()
    } else {
        cols.iter()
            .map(|&(i, at)| column_point(&display[i], i, at, &display_times))
            .collect()
    };
    let target = if ui.group {
        // Dots merged over weeks would stand at one price for trades at many.
        match (price_lens, expanded) {
            (false, false) => 32,
            (false, true) => 56,
            (true, false) => 60,
            (true, true) => 110,
        }
    } else {
        selected.len()
    };
    let mut markers = data::bucket(&drawable, selected, target, intraday);
    let pct = ui.pct && !ui.log_y;
    if pct {
        rebase_percent(&mut plot, &mut markers);
    }
    if price_lens {
        data::ride_price(&mut markers, &plot, ui.log_y);
    }
    // Axes.
    let mut btc_values: Vec<Option<f64>> = Vec::new();
    if vis.primary {
        btc_values.extend(plot.iter().map(|p| p.l_bal));
    }
    if vis.events && !price_lens {
        btc_values.extend(markers.iter().map(|p| p.ev.as_ref().map(|e| e.marker_bal)));
    }
    let mut price_values: Vec<Option<f64>> = Vec::new();
    if vis.portfolio_value {
        price_values.extend(plot.iter().map(|p| p.l_val));
    }
    // The average cost is read against the price, so it keeps its height under it also while
    // the price line is off. On a scale of its own it would run across the balance.
    if vis.price || vis.basis && !pct {
        price_values.extend(plot.iter().map(|p| p.l_price));
    }
    // A price that barely moved far above the average cost would be a flat line over empty
    // space: the fitted price keeps its scale, and the cost only its tag at the edge.
    let basis_off = (price_lens && ui.fit && !pct && vis.basis)
        .then(|| data::off_scale(&plot))
        .flatten();
    if vis.basis && basis_off.is_none() {
        price_values.extend(plot.iter().map(|p| p.l_avg));
    }
    let (btc_axis, price_axis) = if pct {
        // One percent scale for every line, so their slopes compare.
        let all: Vec<Option<f64>> = btc_values
            .iter()
            .chain(price_values.iter())
            .copied()
            .collect();
        let a = axes::YAxis::percent(&all, if expanded { 6 } else { 5 });
        (a.clone(), a)
    } else {
        (
            axes::YAxis::build(&btc_values, ui.log_y, ui.fit, expanded),
            axes::YAxis::build(&price_values, ui.log_y, ui.fit, expanded),
        )
    };
    let btc_tag_domain = btc_axis.fit.or_else(|| axes::auto_fit_domain(&btc_values));
    let xaxis = match (ui.log_x, axes::power_law_domain(&plot)) {
        (true, Some((lo, hi))) => axes::XAxis::PowerLaw { lo, hi },
        _ => axes::XAxis::Time {
            lo: win.lo,
            hi: win.hi,
        },
    };
    // The change in range runs from the balance at the window's start (the carried one).
    let with_carry: &[Pt] = &display[range.start..span.end.max(range.start + 1).min(display.len())];
    let last = |pick: &dyn Fn(&Pt) -> Option<f64>| {
        plot.iter()
            .rev()
            .find_map(|p| pick(p).filter(|v| v.is_finite()))
    };
    let completeness = &s.fiat.completeness;
    let range_change = data::range_change(with_carry);
    let price_change = price_lens.then(|| data::price_change(selected)).flatten();
    // Inspect the unsampled window. A qualified close does not repair earlier gaps.
    let region = data::basis_from_ms(s).filter(|_| {
        vis.basis
            && with_carry
                .iter()
                .any(|q| q.coverage == data::BasisCoverage::Incomplete)
    });
    let max_size = markers
        .iter()
        .map(|m| m.ev.as_ref().unwrap().weight())
        .fold(0.0, f64::max);
    let (flow_step, flows) = data::flows(&moves, win);
    Geo {
        resolved,
        lens,
        all_len: plotted.len(),
        last_date: plotted.last().map(|p| {
            if !intraday && let Some(i) = p.ev.as_ref().and_then(|e| e.daily_anchor) {
                return display[i].date.clone();
            }
            p.date.clone()
        }),
        zoomed: display.len() > 3 && !win.same(&chip),
        display,
        display_times,
        sampling,
        win,
        chip,
        range,
        plot_idx,
        mini: if price_lens {
            timeline.mini_price.clone()
        } else {
            timeline.mini.clone()
        },
        pct,
        markers,
        max_size,
        xaxis,
        btc_axis,
        price_axis,
        fiat_axis: !pct && !one_axis,
        one_axis,
        has_fiat,
        has_price: c.daily.has_price,
        btc_tag_domain,
        last_bal: last(&|p| p.l_bal),
        last_price: last(&|p| p.l_price),
        last_value: last(&|p| p.l_val),
        last_avg: plot.last().and_then(|p| p.l_avg),
        basis_trusted: completeness.show_basis(),
        region,
        counts,
        sums,
        range_change,
        price_change,
        extremes,
        basis_off,
        flow_step,
        flows,
        plot,
        years: c.years.clone(),
        selectable: c.selectable.clone(),
    }
}

#[test]
fn prepared_plot_survives_a_move_and_expires_on_scene_edits() {
    let mut app = crate::app::tests::quiet_app();
    app.overview = crate::app::Load::Ready(
        Snapshot::parse(&serde_json::json!({
            "portfolioSeries":[{"date":"2026-03-02","balanceBtc":1}],
            "fiat":{"completeness":{"costBasisComplete":true}}
        }))
        .unwrap(),
    );
    let prepared = app
        .chart
        .settings(View::Compact)
        .prepare(app.snapshot().unwrap());
    let original = prepared.plots[View::Compact as usize]
        .as_ref()
        .unwrap()
        .1
        .display
        .clone();
    drop(app.chart.install(app.overview.ready(), Some(prepared)));
    let mut moved = Box::new(app);
    let before = geo(&moved.chart, moved.snapshot().unwrap(), View::Compact);
    assert!(Arc::ptr_eq(&original, &before.display));
    assert!(before.basis_trusted);
    let (_, scene) = crate::SCENES
        .iter()
        .find(|(name, _)| *name == "chart-basis-gap")
        .unwrap();
    scene(&mut moved);
    let after = geo(&moved.chart, moved.snapshot().unwrap(), View::Compact);
    assert!(!after.basis_trusted);
}

#[test]
fn markers_on_days_without_daily_rates_fill_running_balance_and_anchor_cleanly() {
    let s = Snapshot::parse(&serde_json::json!({
        "priceEur": 85_000.0,
        "portfolioSeries": [
            {"date": "2026-03-01", "balanceBtc": 1.0, "valueEur": 80_000.0, "costBasisEur": 50_000.0, "priceEur": 80_000.0},
            {"date": "2026-03-05", "balanceBtc": 3.0, "valueEur": 252_000.0, "costBasisEur": 212_000.0, "priceEur": 84_000.0}
        ],
        "activityTxs": [
            // Day 3 has no daily rate, but the final event reports a balance.
            {"id": "d3-a", "date": "2026-03-03 09:00", "amountSat": 200_000_000, "balanceBtc": 3.0, "rate": 82_000.0, "costBasisEur": 214_000.0},
            // Day 4 ends with an unknown balance. Its earlier zero is not the closing balance.
            {"id": "d4-a", "date": "2026-03-04 12:00", "amountSat": -300_000_000, "balanceBtc": 0.0},
            {"id": "d4-b", "date": "2026-03-04 15:00", "amountSat": 10_000_000}
        ]
    }))
    .unwrap();
    let cache = prepare(&s);
    // Synthetic daily point for 2026-03-03 was synthesized from d3-a's running balance and price.
    let d3_daily = cache
        .daily
        .display
        .iter()
        .position(|p| p.date == "2026-03-03")
        .expect("missing-rate day with running balance gets a synthetic daily point");
    assert_eq!(cache.daily.display[d3_daily].balance, 3.0);
    assert_eq!(cache.daily.display[d3_daily].price, 82_000.0);
    // Both markers anchor to the following daily point (2026-03-05).
    assert!(
        !cache.daily.display.iter().any(|p| p.date == "2026-03-04"),
        "day without running balance must not invent a daily balance point"
    );
    let d5_daily = cache
        .daily
        .display
        .iter()
        .position(|p| p.date == "2026-03-05")
        .unwrap();
    let anchor_for = |tx_id: &str| {
        cache
            .intraday
            .display
            .iter()
            .find_map(|p| {
                p.ev.as_ref()
                    .filter(|ev| ev.tx_id.as_deref() == Some(tx_id))
                    .and_then(|ev| ev.daily_anchor)
            })
            .expect("marker present with daily anchor")
    };
    assert_eq!(anchor_for("d3-a"), d3_daily);
    assert_eq!(anchor_for("d4-a"), d5_daily);
    assert_eq!(anchor_for("d4-b"), d5_daily);

    // Daily mode (All period) keeps all 3 markers visible and anchored cleanly.
    let mut ui = ChartUi {
        period: Period::All,
        group: false,
        log_y: true,
        ..Default::default()
    };
    let daily_geo = geo(&ui, &s, View::Compact);
    assert_eq!(daily_geo.counts.inc_total + daily_geo.counts.out_total, 3);
    assert_eq!(daily_geo.markers.len(), 2);
    // The intraday log scale must omit the zero balance even though the
    // corresponding daily marker has a positive anchor.
    ui.set_period(Period::D30);
    let has_zero_event = |g: &Geo| {
        g.markers
            .iter()
            .any(|m| m.ev.as_ref().and_then(|e| e.tx_id.as_deref()) == Some("d4-a"))
    };
    assert!(!has_zero_event(&geo(&ui, &s, View::Compact)));
    ui.log_y = false;
    assert!(has_zero_event(&geo(&ui, &s, View::Compact)));
}

#[test]
fn daily_and_intraday_share_history_but_anchor_markers_to_their_own_balances() {
    let s = Snapshot::parse(&serde_json::json!({
        "activityTxs":[
            {"id":"a","date":"2026-03-02 10:00","amountSat":300000000,"balanceBtc":3},
            {"id":"b","date":"2026-03-02 11:00","amountSat":-100000000,"balanceBtc":2}
        ]
    }))
    .unwrap();
    let mut ui = ChartUi::default();
    ui.set_period(Period::All);
    let daily = geo(&ui, &s, View::Compact);
    assert_eq!(daily.markers.len(), 1);
    assert_eq!(daily.markers[0].date, "2026-03-02");
    assert_eq!(daily.markers[0].ev.as_ref().unwrap().marker_bal, 2.);
    ui.set_period(Period::D30);
    let stops = geo(&ui, &s, View::Compact);
    assert_eq!(stops.markers.len(), 2);
    assert_eq!(stops.markers[0].ev.as_ref().unwrap().marker_bal, 3.);
    assert_eq!(stops.markers[1].ev.as_ref().unwrap().marker_bal, 2.);
    ui.set_period(Period::All);
    let again = geo(&ui, &s, View::Compact);
    assert!(Arc::ptr_eq(&again.display, &daily.display));
    assert_eq!(again.markers[0].ev.as_ref().unwrap().marker_bal, 2.);
}

#[test]
fn changing_range_updates_the_window_and_preserves_intraday_stops_only_in_thirty_days() {
    let s = Snapshot::parse(&serde_json::json!({
        "portfolioSeries":[{"date":"2023-01-01","balanceBtc":1},{"date":"2026-03-02","balanceBtc":2}],
        "activityTxs":[{"id":"in","date":"2026-03-02 12:00","amountSat":100000000,"balanceBtc":2}]
    })).unwrap();
    let mut ui = ChartUi::default();
    ui.set_period(Period::All);
    let all = geo(&ui, &s, View::Compact);
    ui.set_period(Period::Y1);
    let year = geo(&ui, &s, View::Compact);
    assert!(year.win.lo > all.win.lo);
    assert!(Arc::ptr_eq(&year.display, &all.display));
    ui.set_period(Period::D30);
    assert!(geo(&ui, &s, View::Compact).display.iter().any(Pt::is_event));
    ui.set_period(Period::Auto);
    let auto = geo(&ui, &s, View::Compact);
    assert!(!auto.display.iter().any(Pt::is_event));
    assert_eq!(
        auto.resolved,
        data::resolve(&s, &data::events(&s), Period::Auto)
    );
}

/// How a window becomes the plot's columns. A zoom under a resting pointer asks for the next
/// window's before it is drawn, so both come from here.
#[derive(Clone, Copy, Debug)]
pub struct Sampling {
    lens: Lens,
    max: usize,
}

impl Sampling {
    /// The columns (display index, moment), and the Price lens' highest and lowest close.
    pub(super) fn columns(
        &self,
        display: &[Pt],
        times: &[f64],
        w: Win,
    ) -> (Vec<(usize, f64)>, Option<[data::Extreme; 2]>) {
        if self.lens == Lens::Balance {
            return (plot_columns(display, times, w, self.max), None);
        }
        // Daily closes over a year stay whole: the price turns where the balance only steps.
        let mut cols = plot_columns(display, times, w, self.max.max(420));
        let span = data::window_span(times, w);
        let extremes = data::price_extremes(&display[span.first..span.end], span.first);
        for e in extremes.iter().flatten() {
            // The labelled close is a point of the line, also where the line is thinned.
            if cols.iter().all(|c| c.0 != e.at) {
                let ms = times[e.at];
                cols.insert(cols.partition_point(|c| c.1 < ms), (e.at, ms));
            }
        }
        (cols, extremes)
    }
}

/// The plot's columns for a window: (display index, moment drawn at). The balance before the
/// window starts the line at its left edge, the points inside are sampled to `max`, and where
/// more history follows, the last balance runs on to the right edge (a step line holds its
/// value until the next point).
fn plot_columns(display: &[Pt], times: &[f64], w: Win, max: usize) -> Vec<(usize, f64)> {
    let span = data::window_span(times, w);
    let mut out: Vec<(usize, f64)> = Vec::new();
    if let Some(c) = span.carry {
        out.push((c, w.lo));
    }
    if span.end > span.first {
        out.extend(
            data::sample_indices(
                display,
                Range {
                    start: span.first,
                    end: span.end - 1,
                },
                max,
            )
            .into_iter()
            .map(|i| (i, times[i])),
        );
    }
    if let Some(&(last, at)) = out.last()
        && span.more
        && at < w.hi - 1.0
    {
        out.push((last, w.hi));
    }
    out
}

/// A plot column's point: the display point itself, or a copy standing at a window edge for a
/// carried balance. The copy holds the balance and the basis; price and value are left out
/// (they are not known there).
fn column_point(p: &Pt, i: usize, at: f64, times: &[f64]) -> Pt {
    let mut q = p.clone();
    if (times[i] - at).abs() >= 1.0 {
        q.sort_ms = at;
        q.power_days = data::power_days(at);
        q.l_price = None;
        q.l_val = None;
        q.ev = None;
    }
    q
}

/// Rebases each line to percent change from its first positive visible value (the dots ride
/// the balance line, so they share its base).
fn rebase_percent(plot: &mut [Pt], markers: &mut [Pt]) {
    let base = |pick: &dyn Fn(&Pt) -> Option<f64>| {
        plot.iter()
            .find_map(|p| pick(p).filter(|v| v.is_finite() && *v > 0.0))
    };
    let (b_bal, b_val, b_price, b_avg) = (
        base(&|p| p.l_bal),
        base(&|p| p.l_val),
        base(&|p| p.l_price),
        base(&|p| p.l_avg),
    );
    let to = |v: Option<f64>, b: Option<f64>| match (v, b) {
        (Some(v), Some(b)) if v.is_finite() => Some((v / b - 1.0) * 100.0),
        _ => None,
    };
    for p in plot.iter_mut() {
        p.l_bal = to(p.l_bal, b_bal);
        p.l_val = to(p.l_val, b_val);
        p.l_price = to(p.l_price, b_price);
        p.l_avg = to(p.l_avg, b_avg);
    }
    for m in markers.iter_mut() {
        if let Some(e) = m.ev.as_mut() {
            let e = Arc::make_mut(e);
            e.marker_bal = to(Some(e.marker_bal), b_bal).unwrap_or(f64::NAN);
        }
    }
}

pub fn flow_color(tk: &Tk, f: AFlow) -> Color {
    match f {
        AFlow::Incoming => tk.flow_in,
        AFlow::Outgoing => tk.flow_out,
        AFlow::Movement => tk.flow_move,
        AFlow::Fee => tk.flow_fee,
    }
}

/// `transactionSetHref`: the Transactions screen filtered to a merged dot's events.
pub fn transaction_set_href(app: &App, ids: &[String]) -> String {
    let period = match app.chart.period {
        Period::Auto => String::new(),
        p => format!("period={}&", period_param(p)),
    };
    format!(
        "/transactions?{period}txids={}#transactions-table",
        ids.join(",")
    )
}

fn period_param(p: Period) -> String {
    match p {
        Period::D30 => "30days".into(),
        Period::Ytd => "ytd".into(),
        Period::Y1 => "1year".into(),
        Period::Y4 => "4years".into(),
        Period::Y10 => "10years".into(),
        Period::All => "all".into(),
        Period::Auto => "auto".into(),
        Period::Year(y) => y.to_string(),
    }
}

pub fn on_reply(_app: &mut App, _tag: &str, _r: &Reply) {}

/// Escape closes the innermost chart surface: a menu, a drag in progress, a measurement, the
/// dialog. The full-window chart also takes the plot's zoom and pan keys wherever focus is.
pub fn on_key(app: &mut App, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if !matches!(ev.key, rune::Key::Escape) {
        return app.chart.expanded
            && app.chart.popup.is_none()
            && interact::key(app, View::Expanded, ev, tx);
    }
    let c = &mut app.chart;
    if c.popup.take().is_some() {
        return true;
    }
    if c.gesture.iter().any(|g| g.is_some()) {
        // The drag's own release (cancelled) restores the range.
        return true;
    }
    if c.measure_armed || c.measure.iter().any(|m| m.is_some()) {
        c.measure_armed = false;
        c.measure = [None; 2];
        return true;
    }
    if c.expanded {
        c.expanded = false;
        c.hover[1] = None;
        return true;
    }
    false
}

/// The compact card on the Overview; the expanded dialog mounts into `layer`.
/// `backing` is the opaque colour the compact chart sits on (the Overview card, a page): its lines are
/// composited over it (`plot::over_card`).
pub fn view(
    app: &App,
    cx: &mut Cx<App>,
    tk: &Tk,
    s: &Snapshot,
    backing: Color,
    layer: &mut Vec<El>,
) -> El {
    let has_data = !s.portfolio_series.is_empty()
        || with_cache(&app.chart, s, |c| !c.intraday.activity.is_empty());
    let card = card(app, cx, tk, s, View::Compact, has_data, backing, layer);
    if app.chart.expanded {
        let mut inner: Vec<El> = Vec::new();
        let dialog = expanded::dialog(app, cx, tk, s, has_data, &mut inner);
        layer.push(dialog);
        layer.extend(inner);
    }
    card
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn card(
    app: &App,
    cx: &mut Cx<App>,
    tk: &Tk,
    s: &Snapshot,
    view: View,
    has_data: bool,
    backing: Color,
    layer: &mut Vec<El>,
) -> El {
    let expanded = view == View::Expanded;
    let card = if expanded {
        col()
            .key("btc-activity-x")
            .w_full()
            .h_full()
            .fill(tk.card)
            .px(expanded::PAD_X)
            .pt(expanded::PAD_TOP)
            .pb(expanded::PAD_BOTTOM)
            .gap(expanded::GAP)
    } else {
        // The Overview widget frame (`overview::grid::frame`) draws the card around it.
        col()
            .key("btc-activity")
            .w_full()
            .min_w(0.0)
            .gap(tk.r(0.75))
    };
    // A range change lands at once, as the web's chart does: the header's figures re-wrap and
    // change its height, so eased, the legend and the plot under it slid with every switch.
    // Colours (hover, active chips) keep their springs; the legend opts back in for its fade.
    let mut card = card.instant_changes();
    if !has_data {
        return card
            .child(if expanded {
                expanded::head(app, tk, s, None)
            } else {
                header(app, tk, s, None, false)
            })
            .child(empty(tk, view));
    }
    let g = geo(&app.chart, s, view);
    card = if expanded {
        card.child(expanded::head(app, tk, s, Some(&g)))
    } else {
        card.child(header(app, tk, s, Some(&g), true))
            .child(legend(app, tk, view, g.lens))
    };
    let w_key = if expanded {
        "chart-plot-x"
    } else {
        "chart-plot"
    };
    // The web's block is `h-[420px]` and holds the plot (flex-1), the range navigator and the
    // toolbar (`mt-2` + 1 pt rule + `pt-2` + an 18 pt chip row = 33.4 pt at the 0.9 scale).
    let toolbar_h = tk.r(0.5) + 1.0 + tk.r(0.5) + tk.r(1.25);
    let brush_h = if g.navigable() { brush::H } else { 0.0 };
    let plot_h = if expanded {
        let win = cx
            .layout_size("btc-activity-x")
            .map(|s| s[1])
            .unwrap_or(800.0);
        // The plot takes what the head and the foot leave. They wrap in a narrow window, so
        // measure them; before the first layout, assume their usual height.
        let [head, foot] =
            ["chart-head-x", "chart-foot-x"].map(|k| cx.layout_size(k).map(|s| s[1]));
        let chrome = expanded::PAD_TOP
            + expanded::PAD_BOTTOM
            + expanded::GAP
            + head.unwrap_or(104.0)
            + foot.unwrap_or(76.0);
        (win - chrome - brush_h).max(260.0)
    } else {
        crate::overview::chart_block_h(app, tk) - toolbar_h - brush_h
    };
    let w = cx.layout_size(w_key).map(|s| s[0]).unwrap_or(900.0);
    if g.all_len == 0 {
        return card.child(
            row()
                .key(w_key)
                .w_full()
                .h(plot_h)
                .center()
                .radius(tk.r(0.375))
                .border(1.0, tk.border)
                .border_dash(4.0, 3.0)
                .child(
                    text(crate::i18n::t("overview:balanceChart.noHistory"))
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg),
                ),
        );
    }
    let brush_on = g.navigable();
    let frame = plot::Frame::new(w, plot_h, expanded, g.region.is_some(), brush_on)
        .through(g.one_axis, view);
    let hide = app.prefs.hide_sensitive();
    let cur = s.fiat_currency();
    let ctx = plot::Ctx {
        app,
        tk,
        geo: &g,
        view,
        frame,
        hide,
        vis: plot::drawn_series(app.chart.vis[g.lens as usize], g.has_fiat).through(g.lens),
        active: app.chart.active,
        cur: &cur,
        backing,
    };
    let hover = app.chart.hover[view as usize];
    // The hover card lives in the window layer, beside the pointer: what it needs measured.
    let v = view as usize;
    let tip_env = if app.chart.hover[v].is_some() || app.chart.hover_dot[v].is_some() {
        tooltip::TipEnv {
            card: cx.layout_size(&format!("chart-tip-card-{v}")),
            list_h: cx.layout_size(&format!("chart-tip-list-{v}")).map(|s| s[1]),
            origin: cx.window_layout_with(w_key, |r| [r[0], r[1]]),
            window: cx
                .layout_size("sh-root")
                .filter(|s| s[0] > 0.0 && s[1] > 0.0)
                .unwrap_or([app.shell.window_w, app.shell.window_h]),
        }
    } else {
        tooltip::TipEnv::default()
    };
    let (tip_anchor, tip_card) = match tooltip::tooltip(&ctx, &tip_env) {
        Some(t) => (Some((t.anchor, t.plan)), Some(t.card)),
        None => (None, None),
    };
    let plot_el = plot::plot(&ctx, w_key, hover, tip_anchor);
    if let Some(card) = tip_card {
        layer.push(card);
    }
    if let Some(ChartPopup::BasisGap(v, which)) = app.chart.popup
        && v == view
    {
        tooltip::basis_gap_popover(
            tk,
            s,
            &format!("basis-label-{}-{which}", view as usize),
            layer,
        );
    }
    let mut block = col().w_full().min_w(0.0).child(plot_el);
    if brush_on {
        block = block.child(brush::brush(app, cx, tk, &g, frame, view, backing));
    }
    let toolbar = toolbar::toolbar(app, tk, &g, view, layer);
    let body = if expanded {
        block.child(
            col()
                .key("chart-foot-x")
                .w_full()
                .pt(tk.r(1.0))
                .gap(tk.r(0.25))
                .child(expanded::figures(app, tk, s, &g))
                .child(toolbar),
        )
    } else {
        block.child(toolbar)
    };
    card.child(body)
}

fn empty(tk: &Tk, view: View) -> El {
    // The full-window chart mounts its own copy over the card's: keys stay unique per view
    // (the compact card keeps the script-stable names).
    let sfx = if view == View::Expanded { "-x" } else { "" };
    col()
        .key(format!("chart-empty{sfx}"))
        .w_full()
        .h(388.0)
        .center()
        .gap(tk.r(0.75))
        .radius(tk.r(0.375))
        .border(1.0, tk.border)
        .border_dash(4.0, 3.0)
        .child(ic(&I::CHART_LINE, tk.r(2.0), tk.muted_fg.alpha(0.6)))
        .child(
            text(t("overview:treasury.empty.title"))
                .font(tk.tsm(600.0))
                .color(tk.fg),
        )
        .child(
            text(t("overview:treasury.empty.body"))
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .max_w(tk.r(24.0))
                .align(rune::Align::Center),
        )
        .child(
            row()
                .gap(tk.r(0.5))
                // Inside the card, beside the page's own Add connection: secondary.
                .child(
                    outline_button(
                        tk,
                        &format!("chart-add-connection{sfx}"),
                        Some(&I::PLUS),
                        &t("overview:welcome.addConnection"),
                    )
                    .on_press(|s: &mut App| crate::overview::open_add_connection(s)),
                )
                .child(
                    outline_button(
                        tk,
                        &format!("chart-refresh{sfx}"),
                        Some(&I::REFRESH_CW),
                        &t("overview:welcome.refresh"),
                    )
                    .on_press(|s: &mut App| s.refresh_book(false)),
                ),
        )
}

/// What is wrong with the cost basis, if anything: the figures' readiness, in every header.
fn basis_notices(app: &App, tk: &Tk, s: &Snapshot, view: View, hide: bool) -> Vec<El> {
    let small = tk.txs(400.0);
    let mut out: Vec<El> = Vec::new();
    if s.fiat.completeness.booked_basis_only {
        out.push(
            text(t("overview:widgets.tax.booked"))
                .font(small)
                .color(tk.muted_fg),
        );
    }
    let detail = model::completeness_issue(s).filter(|_| !app.journals_in_hand());
    let detail_text = crate::overview::completeness_text(s);
    if let Some(d) = &detail {
        let (copy, hint) = detail_text.clone().unwrap_or_default();
        let amber = tk.warn.solid;
        if d.href.is_some() {
            let key = format!("basis-label-{}-0", view as usize);
            let amount = s
                .fiat
                .completeness
                .basis_uncovered_msat
                .is_some_and(|m| m > 0.0);
            // A `Variant::Link` text action with the warning's amber on its icon, built on
            // the link surface because the copy can quote an amount the privacy modes blur.
            out.push(
                crate::ui::button::surface(
                    tk,
                    row()
                        .key(key)
                        .gap(tk.r(0.25))
                        .center_y()
                        .role("button")
                        .focusable(true),
                    crate::ui::button::Variant::Link,
                )
                .on_press(move |a: &mut App| a.chart.popup = Some(ChartPopup::BasisGap(view, 0)))
                .child(ic(&I::TRIANGLE_ALERT, tk.r(0.75), amber))
                .child(
                    crate::ui::sensitive(copy.clone(), tk.txs(500.0), tk.muted_fg, hide && amount)
                        .group_color(tk.fg),
                ),
            );
        } else {
            out.push(text(copy).font(tk.txs(600.0)).color(amber).help(hint));
        }
    }
    out
}

/// The Overview card's header. The full window has its own (`expanded::head`).
fn header(app: &App, tk: &Tk, s: &Snapshot, g: Option<&Geo>, has_data: bool) -> El {
    let view = View::Compact;
    let hide = app.prefs.hide_sensitive();
    let as_of = g
        .and_then(|g| g.last_date.as_deref())
        .and_then(format::Day::parse)
        .map(|d| tr("overview:treasury.asOf", &[("date", &d.long_ui())]));
    // On the Overview the name is the tile's caption (`overview::grid::frame::caption`).
    let mut title = row()
        .gap(tk.r(0.375))
        .center_y()
        .min_h(tk.r(1.25))
        .child(crate::ui::ic(&I::CHART_LINE, tk.r(0.875), tk.muted_fg))
        .child(
            text(t("overview:treasury.title"))
                .font(tk.txs(600.0))
                .color(tk.muted_fg)
                .role("heading"),
        );
    if has_data {
        title = title.child(
            text(as_of.unwrap_or_else(|| t("overview:treasury.currentSnapshot")))
                .font(tk.t2xs(400.0))
                .color(tk.muted_fg),
        );
    }
    let mut left = col().min_w(220.0).grow(1.0).child(title);
    if let (true, Some(g)) = (has_data, g) {
        let small = tk.txs(400.0);
        let strong = tk.txs(600.0).features("'tnum' 1");
        let item = |label: &str, value: El| {
            row()
                .gap(tk.r(0.25))
                .center_y()
                .child(text(label.to_owned()).font(small).color(tk.muted_fg))
                .child(value)
        };
        // `{label}{" "}<span class="font-semibold …">{value}</span>`: one text run, so the label
        // and its value wrap and read as one. Hidden amounts keep the value in its own blurred
        // element (a rich-text range can't blur).
        let run = |label: &str, value: String, color: Color| -> El {
            if hide {
                return item(label, crate::ui::sensitive(value, strong, color, true));
            }
            let content = format!("{label} {value}");
            let from = label.len() + 1;
            rune::rich(
                content.clone(),
                vec![
                    rune::Span::new(from, content.len())
                        .weight(600.0)
                        .color(color),
                ],
            )
            .font(small.features("'tnum' 1"))
            .color(tk.muted_fg)
        };
        // The range's figures swap at once with the range, as the web's text does: eased, the
        // row's items slide as each figure changes width.
        let mut sum = row()
            .mt(tk.r(0.375))
            .gap(tk.r(0.625))
            .flex_wrap()
            .center_y()
            .instant_changes();
        sum = match g.lens {
            Lens::Price => price_figures(sum, tk, s, g, &run),
            Lens::Balance => balance_figures(sum, tk, g, hide),
        };
        sum = sum.children(basis_notices(app, tk, s, view, hide));
        left = left.child(sum);
    }
    // Without any rate there is no price to look at.
    let lens = g
        .filter(|g| g.has_price)
        .map(|_| lens_switch(app, tk, view));
    let right = {
        let actions = crate::overview::chart_actions(
            app,
            tk,
            crate::ui::icon_button(
                tk,
                "chart-expand",
                &I::MAXIMIZE_2,
                &t("overview:treasury.expandChart"),
            )
            .on_press(|a: &mut App| {
                a.chart.expanded = true;
            }),
        );
        row()
            .gap(tk.r(0.5))
            .center_y()
            .children(lens)
            .child(actions)
    };
    row()
        .w_full()
        .gap(tk.r(0.5))
        .items_start()
        .justify_between()
        .child(left)
        .child(right)
}

/// The Balance lens' figures: the balance, and how it changed over the range.
fn balance_figures(mut sum: El, tk: &Tk, g: &Geo, hide: bool) -> El {
    let strong = tk.txs(600.0).features("'tnum' 1");
    if let Some(p) = g.display.get(g.range.end) {
        sum = sum.child(crate::ui::sensitive(
            format::btc(p.balance, 8, false),
            strong,
            tk.fg,
            hide,
        ));
    }
    if let Some((v, tone)) = change_label(tk, g)
        && let Some((delta, _)) = g.range_change
    {
        let mut change =
            crate::ui::motion::figure(tk, "chart-change", v, strong, tone, hide, f32::INFINITY)
                .animated_changes();
        if !hide {
            change = change.help(format::signed_msat_sats(delta));
        }
        sum = sum.child(change);
    }
    sum
}

/// `+0.49%` / `−0.49%`.
fn percent(p: f64) -> String {
    let p = format!("{}{:.2}", if p >= 0.0 { "+" } else { "\u{2212}" }, p.abs());
    tr("overview:treasury.rangeChangePercent", &[("percent", &p)])
}

fn change_tone(tk: &Tk, v: f64) -> Color {
    if v > 0.0 {
        tk.good.solid
    } else if v < 0.0 {
        tk.kb_accent
    } else {
        tk.muted_fg
    }
}

/// The balance's change over the range, with its percentage and tone. None for a range that
/// starts at nothing: the change would be the balance again.
fn change_label(tk: &Tk, g: &Geo) -> Option<(String, Color)> {
    let (delta, pct) = g.range_change?;
    let v = format!("{} ({})", format::signed_msat_btc(delta), percent(pct?));
    Some((v, change_tone(tk, delta as f64)))
}

/// The Price lens' figures: the price, how it moved over the range, and what that and the
/// coins received and spent did to the holdings' value.
fn price_figures(
    mut sum: El,
    tk: &Tk,
    s: &Snapshot,
    g: &Geo,
    run: &dyn Fn(&str, String, Color) -> El,
) -> El {
    let Some(p) = &g.price_change else { return sum };
    let cur = s.fiat_currency();
    let tone = |v: f64| {
        if v > 0.0 {
            tk.good.solid
        } else if v < 0.0 {
            tk.kb_accent
        } else {
            tk.fg
        }
    };
    let strong = tk.txs(600.0).features("'tnum' 1");
    let delta = p.to - p.from;
    let pct = delta / p.from * 100.0;
    let pct = tr(
        "overview:treasury.rangeChangePercent",
        &[(
            "percent",
            &format!(
                "{}{:.2}",
                if pct >= 0.0 { "+" } else { "\u{2212}" },
                pct.abs()
            ),
        )],
    );
    // A market price says nothing about the book, so it stays readable with amounts hidden, as
    // in the hover card.
    sum = sum
        .child(text(format::fiat(p.to, &cur)).font(strong).color(tk.fg))
        .child(
            text(format!("{} ({pct})", format::signed_fiat(delta, &cur)))
                .font(strong)
                .color(tone(delta)),
        );
    if let Some([price, coins]) = p.value {
        for (key, v) in [
            ("overview:treasury.valueFromPrice", price),
            ("overview:treasury.valueFromCoins", coins),
        ] {
            sum = sum.child(run(&t(key), format::signed_fiat(v, &cur), tone(v)));
        }
    }
    sum
}

/// Balance or price: which of the two the chart is about.
fn lens_switch(app: &App, tk: &Tk, view: View) -> El {
    let v = view as usize;
    let item = |lens: Lens, key: &str| {
        crate::ui::segment(
            tk,
            &format!("chart-lens-{}-{v}", lens.id()),
            t(key),
            app.chart.lens == lens,
        )
        .on_press(move |a: &mut App| a.chart.set_lens(lens))
    };
    crate::ui::segmented(
        tk,
        vec![
            item(Lens::Balance, "overview:treasury.lens.balance"),
            item(Lens::Price, "overview:treasury.lens.price"),
        ],
    )
    .label(t("overview:treasury.lens.label"))
}

fn legend(app: &App, tk: &Tk, view: View, lens: Lens) -> El {
    // Keys stay script-stable on the compact card (`legend-Price`); the expanded dialog's copy
    // takes a `-x` suffix so keys stay unique while both are mounted.
    let sfx = if view == View::Expanded { "-x" } else { "" };
    let ui = &app.chart;
    let items = [
        (
            SeriesKey::Primary,
            t("overview:treasury.series.bitcoinBalance"),
            tk.chart_btc,
            false,
        ),
        (
            SeriesKey::PortfolioValue,
            t("overview:treasury.series.portfolioValue"),
            tk.chart_value,
            false,
        ),
        (
            SeriesKey::Events,
            t(if lens == Lens::Price {
                "overview:treasury.series.trades"
            } else {
                "overview:treasury.series.activity"
            }),
            tk.flow_in,
            false,
        ),
        (
            SeriesKey::Basis,
            t("overview:treasury.series.avgBasis"),
            tk.chart_basis,
            true,
        ),
        (
            SeriesKey::Price,
            t("overview:treasury.series.btcPrice"),
            tk.chart_price,
            true,
        ),
    ];
    let mut r = row()
        .key(format!("chart-legend{sfx}"))
        .gap(tk.r(0.5))
        .flex_wrap()
        .center_y();
    for (k, label, color, dashed) in items {
        // The Price lens' own line needs no toggle; the balance and the value are not in it.
        if lens == Lens::Price && !matches!(k, SeriesKey::Events | SeriesKey::Basis) {
            continue;
        }
        let on = ui.vis[lens as usize].get(k);
        let swatch: El = if k == SeriesKey::Events {
            let flows = [tk.flow_in, tk.flow_out, tk.flow_move];
            let n = if lens == Lens::Price { 2 } else { 3 };
            row()
                .gap(tk.r(0.125))
                .center_y()
                .children(flows[..n].iter().map(|c| crate::ui::dot(tk.r(0.375), *c)))
        } else if dashed {
            let mut s = Shape::new();
            for d in plot::dashed(&[[0.0, 1.0], [20.0, 1.0]], 3.0, 2.0) {
                s = s.stroke_with(d, false, 1.0, rune::LineCap::Butt, color);
            }
            canvas(s).size(20.0, 2.0)
        } else {
            el().size(20.0, 2.0).radius(1.0).fill(color)
        };
        let mut opacity = if on { 1.0 } else { 0.3 };
        if ui.active.is_some() && ui.active != Some(k) {
            opacity = 0.4;
        }
        // A series toggle: `ui::chip`'s shape and hover, its swatch before the label; on and off
        // read by the opacity, as a legend's do (the swatch is why it is built here).
        let chip_h = tk.r(1.5);
        r = r.child(
            row()
                .key(format!("legend-{k:?}{sfx}"))
                .h(chip_h)
                .gap(tk.r(0.375))
                .px(tk.r(0.625))
                .center_y()
                .radius(chip_h / 2.0)
                .hover(crate::ui::button::soft_fill(tk))
                .opacity(opacity)
                // `transition-[background-color,opacity] duration-200`: only the fade eases; its
                // place lands with the card's.
                .animated_changes()
                .motion(rune::Spring::NONE)
                .opacity_motion(rune::Curve::tween(0.2, rune::Easing::EASE))
                .role("button")
                .checked(on)
                .label(tr(
                    "overview:treasury.seriesToggle",
                    &[
                        (
                            "action",
                            &t(if on {
                                "common:actions.hide"
                            } else {
                                "common:actions.show"
                            }),
                        ),
                        ("label", &label),
                    ],
                ))
                .focusable(true)
                .on_press(move |s: &mut App| s.chart.vis[lens as usize].toggle(k))
                .on_hover_change(move |s: &mut App, h, _tx: &mut Tx| {
                    if h {
                        s.chart.active = Some(k);
                    } else if s.chart.active == Some(k) {
                        s.chart.active = None;
                    }
                })
                .child(swatch)
                .child(text(label).font(tk.txs(400.0)).color(tk.muted_fg)),
        );
    }
    r
}

/// Parity scenes: hover the compact plot at a point in its own coordinates, as a pointer at
/// that spot would (the nearest column; the tooltip follows the point). Uses the 1440 × 900
/// window's plot width.
pub fn scene_hover_at(a: &mut App, x: f32, y: f32) {
    let Some(s) = a.snapshot() else { return };
    let g = geo(&a.chart, s, View::Compact);
    let frame = plot::Frame::new(
        782.0,
        420.0 - (7.2 + 1.0 + 7.2 + 18.0) - brush::H,
        false,
        g.region.is_some(),
        g.navigable(),
    )
    .through(g.one_axis, View::Compact);
    let cols: Vec<f32> = g
        .plot
        .iter()
        .map(|p| g.xaxis.x_pt(p, frame.left as f64, frame.right as f64) as f32)
        .collect();
    let i = cols
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (*a - x).abs().total_cmp(&(*b - x).abs()))
        .map(|(i, _)| i);
    a.chart.hover[0] = i;
    a.chart.tip_pos.set([x, y]);
}

fn scene_all_lines(a: &mut App) {
    a.chart.set_period(Period::Y4);
    let on = &mut a.chart.vis[Lens::Balance as usize];
    (on.price, on.portfolio_value) = (true, true);
}

fn scene_price(a: &mut App, period: Period) {
    a.chart.set_period(period);
    a.chart.set_lens(Lens::Price);
}

/// SYNTHETIC scene state: ungrouped dots, the last transaction's wallet renamed in the scene
/// only to a long unbroken name, and the pointer on that transaction's dot, so its card shows
/// the whole id (none while `hidden`) and the cut name. Uses the 1440 × 900 window's plot.
pub fn scene_hover_event(a: &mut App, hidden: bool) {
    const WALLET: &str = "FamilyFoundationTreasuryMultisigVaultSpendingWallet2024";
    if hidden {
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
    }
    a.chart.group = false;
    let frame = |g: &Geo| {
        plot::Frame::new(
            782.0,
            420.0 - (7.2 + 1.0 + 7.2 + 18.0) - brush::H,
            false,
            g.region.is_some(),
            g.navigable(),
        )
        .through(g.one_axis, View::Compact)
    };
    // The newest dot of a transaction with a long id.
    let Some(s) = a.snapshot() else { return };
    let g = geo(&a.chart, s, View::Compact);
    let Some(target) = g
        .markers
        .iter()
        .rev()
        .filter_map(|m| m.ev.as_ref())
        .find(|e| e.id.as_ref().is_some_and(|id| id.len() > 18))
        .and_then(|e| e.tx_id.clone())
    else {
        return;
    };
    if let crate::app::Load::Ready(s) = &mut a.overview {
        for tx in s.activity_txs.iter_mut().chain(s.txs.iter_mut()) {
            if tx.id == target {
                tx.account = WALLET.into();
            }
        }
        // A new revision, so the chart reads the renamed wallet.
        s.invalidate_derived();
    }
    let Some(s) = a.snapshot() else { return };
    let g = geo(&a.chart, s, View::Compact);
    let Some((i, m)) = g.markers.iter().enumerate().find(|(_, m)| {
        m.ev.as_ref()
            .is_some_and(|e| e.tx_id.as_deref() == Some(target.as_str()))
    }) else {
        return;
    };
    let f = frame(&g);
    let x = g.xaxis.x_pt(m, f.left as f64, f.right as f64) as f32;
    a.chart.hover_dot[0] = Some(i);
    a.chart.tip_pos.set([x, f.top + 40.0]);
}

/// Scene helper: hover either view's plot at a point in its own coordinates, with the
/// crosshair at that height (the 1440 × 900 window's plot sizes).
fn scene_hover_view(a: &mut App, view: View, x: f32, y: f32) {
    let Some(s) = a.snapshot() else { return };
    let g = geo(&a.chart, s, view);
    let frame = match view {
        View::Compact => plot::Frame::new(
            757.2,
            420.0 - (7.2 + 1.0 + 7.2 + 18.0) - brush::H,
            false,
            g.region.is_some(),
            g.navigable(),
        ),
        View::Expanded => plot::Frame::new(1378.0, 610.0, true, g.region.is_some(), g.navigable()),
    }
    .through(g.one_axis, view);
    let cols: Vec<f32> = g
        .plot
        .iter()
        .map(|p| g.xaxis.x_pt(p, frame.left as f64, frame.right as f64) as f32)
        .collect();
    let v = view as usize;
    a.chart.hover[v] = Some(interact::nearest(&cols, x));
    a.chart.cross_y[v] = Some(y.min(frame.bottom));
    a.chart.tip_pos.set([x, y]);
    if view == View::Expanded {}
}

/// SYNTHETIC: a book with no balance history and no activity (the chart's empty state).
fn scene_no_data(a: &mut App) {
    if let crate::app::Load::Ready(s) = &mut a.overview {
        s.portfolio_series.clear();
        s.activity_txs.clear();
        s.txs.clear();
        s.invalidate_derived();
    }
}

/// Scene helper: the window at the given fractions of the range chip's window.
fn scene_win(a: &mut App, view: View, from: f64, to: f64) -> Option<Win> {
    let s = a.snapshot()?;
    let g = geo(&a.chart, s, view);
    let c = g.chip;
    Some(Win {
        lo: c.lo + c.span() * from,
        hi: c.lo + c.span() * to,
    })
}

/// Scene helper: the display points nearest the given fractions of the chip's window.
fn scene_zoom(a: &mut App, view: View, from: f64, to: f64) -> Option<(usize, usize)> {
    let w = scene_win(a, view, from, to)?;
    let s = a.snapshot()?;
    let g = geo(&a.chart, s, view);
    Some((
        data::nearest_time(&g.display_times, w.lo),
        data::nearest_time(&g.display_times, w.hi),
    ))
}

/// The chart's own scenes for the states this module adds (zoom, selection, measure, crosshair,
/// percent scale). The older chart scenes live in `main.rs`.
pub const SCENES: &[crate::app::Scene] = &[
    ("chart-zoomed", |a| {
        a.chart.brush[0] = scene_win(a, View::Compact, 0.45, 0.8)
    }),
    ("chart-selecting", |a| {
        let full = scene_win(a, View::Compact, 0.0, 1.0);
        if let (Some((s, e)), Some(full)) = (scene_zoom(a, View::Compact, 0.3, 0.62), full) {
            a.chart.gesture[0] = Some(PlotGesture {
                kind: GestureKind::Zoom,
                from: s,
                to: e,
                moved: true,
                brush_at_press: None,
                range_at_press: full,
            });
        }
    }),
    ("chart-measure", |a| {
        a.chart.measure[0] = scene_zoom(a, View::Compact, 0.35, 0.85);
    }),
    ("chart-measure-armed", |a| a.chart.measure_armed = true),
    ("chart-crosshair", |a| {
        scene_hover_at(a, 430.0, 150.0);
        a.chart.cross_y[0] = Some(150.0);
    }),
    // The Price lens: the year, all of it, percent, hidden amounts, the hover card on the
    // newest dot, the full window, and light German.
    ("chart-price", |a| scene_price(a, Period::Y1)),
    ("chart-price-all", |a| scene_price(a, Period::All)),
    ("chart-price-30d", |a| scene_price(a, Period::D30)),
    ("chart-price-pct", |a| {
        scene_price(a, Period::Y1);
        a.chart.set_pct(true);
    }),
    ("chart-price-hidden", |a| {
        scene_price(a, Period::Y1);
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
    }),
    ("chart-price-hover", |a| {
        scene_price(a, Period::Y1);
        scene_hover_event(a, false);
    }),
    ("chart-price-expanded", |a| {
        scene_price(a, Period::Y4);
        a.chart.expanded = true;
    }),
    // The full window over a year with a day hovered (its week's columns), and light.
    ("chart-price-expanded-hover", |a| {
        scene_price(a, Period::Y1);
        a.chart.expanded = true;
        scene_hover_view(a, View::Expanded, 878.0, 260.0);
    }),
    ("chart-price-expanded-light", |a| {
        scene_price(a, Period::Y4);
        a.chart.expanded = true;
        a.prefs.theme = crate::app::ThemeMode::Light;
    }),
    ("chart-price-expanded-30d", |a| {
        scene_price(a, Period::D30);
        a.chart.expanded = true;
    }),
    ("chart-expanded-balance", |a| {
        a.chart.set_lens(Lens::Balance);
        a.chart.set_period(Period::Y4);
        a.chart.expanded = true;
    }),
    // The balance with every line on, and with none but its own (one axis).
    ("chart-balance-lines", scene_all_lines),
    ("chart-balance-alone", |a| {
        a.chart.set_period(Period::Y4);
        a.chart.vis[Lens::Balance as usize].basis = false;
    }),
    ("chart-expanded-balance-lines", |a| {
        scene_all_lines(a);
        a.chart.expanded = true;
    }),
    ("chart-balance-pct", |a| {
        a.chart.set_period(Period::Y4);
        a.chart.set_pct(true);
    }),
    ("chart-expanded-balance-hover", |a| {
        a.chart.set_period(Period::Y1);
        a.chart.expanded = true;
        scene_hover_view(a, View::Expanded, 900.0, 380.0);
    }),
    ("chart-expanded-balance-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        a.chart.set_period(Period::Y1);
        a.chart.expanded = true;
    }),
    ("chart-expanded-balance-30d", |a| {
        a.chart.set_period(Period::D30);
        a.chart.expanded = true;
    }),
    ("chart-expanded-balance-de", |a| {
        a.chart.set_period(Period::Y4);
        a.chart.expanded = true;
        a.prefs.lang = crate::i18n::Lang::De;
    }),
    ("chart-expanded-hidden-de", |a| {
        scene_price(a, Period::Y1);
        a.chart.expanded = true;
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
        a.prefs.lang = crate::i18n::Lang::De;
    }),
    ("chart-price-light-de", |a| {
        scene_price(a, Period::Y1);
        a.prefs.theme = crate::app::ThemeMode::Light;
        a.prefs.lang = crate::i18n::Lang::De;
    }),
    ("chart-pct", |a| a.chart.set_pct(true)),
    ("chart-pct-zoomed", |a| {
        a.chart.set_pct(true);
        a.chart.brush[0] = scene_win(a, View::Compact, 0.45, 0.8);
    }),
    // The hover card over the lowest plot rows, where it overlaps the brush.
    ("chart-hover-low", |a| {
        scene_hover_view(a, View::Compact, 300.0, 286.0)
    }),
    ("chart-expanded-hover-low", |a| {
        a.chart.expanded = true;
        scene_hover_view(a, View::Expanded, 640.0, 560.0);
    }),
    // The navigator hovered, and mid-drag on the end limiter after a zoom.
    ("chart-brush-hover", |a| a.chart.brush_hover[0] = true),
    ("chart-brush-drag", |a| {
        if let Some(w) = scene_win(a, View::Compact, 0.3, 0.7) {
            a.chart.brush[0] = Some(w);
            a.chart.drag[0] = Some(BrushDrag {
                part: BrushPart::End,
                at_press: w,
            });
        }
    }),
    // The navigator at the other ranges, and after a manual window (no chip active).
    ("chart-nav-30d", |a| a.chart.set_period(Period::D30)),
    ("chart-nav-ytd", |a| a.chart.set_period(Period::Ytd)),
    ("chart-nav-all", |a| a.chart.set_period(Period::All)),
    ("chart-nav-custom", |a| {
        a.chart.set_period(Period::All);
        a.chart.brush[0] = scene_win(a, View::Compact, 0.35, 0.62);
    }),
    ("chart-nav-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        a.chart.set_period(Period::All);
        a.chart.brush[0] = scene_win(a, View::Compact, 0.35, 0.62);
        a.chart.brush_hover[0] = true;
    }),
    ("chart-nav-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        a.chart.set_period(Period::Y1);
        a.chart.brush_hover[0] = true;
    }),
    ("chart-nav-expanded-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        a.chart.set_period(Period::D30);
        a.chart.expanded = true;
    }),
    ("chart-nav-expanded", |a| {
        a.chart.set_period(Period::Y4);
        a.chart.expanded = true;
    }),
    ("chart-empty", scene_no_data),
    ("chart-expanded-empty", |a| {
        scene_no_data(a);
        a.chart.expanded = true;
    }),
    ("chart-expanded-zoomed", |a| {
        a.chart.expanded = true;
        a.chart.brush[1] = scene_win(a, View::Expanded, 0.45, 0.8);
    }),
];

#[test]
fn the_price_lens_puts_receipts_and_payments_on_the_price_line() {
    let s = Snapshot::parse(&serde_json::json!({
        "priceEur": 90_000.0,
        "portfolioSeries": [
            {"date": "2026-03-01", "balanceBtc": 1.0, "valueEur": 80_000.0, "costBasisEur": 50_000.0, "priceEur": 80_000.0},
            {"date": "2026-03-02", "balanceBtc": 1.5, "valueEur": 90_000.0, "costBasisEur": 80_000.0, "priceEur": 60_000.0},
            {"date": "2026-03-03", "balanceBtc": 1.5, "valueEur": 150_000.0, "costBasisEur": 80_000.0, "priceEur": 100_000.0},
            {"date": "2026-03-05", "balanceBtc": 1.0, "valueEur": 90_000.0, "costBasisEur": 53_000.0, "priceEur": 90_000.0}
        ],
        "activityTxs": [
            {"id": "buy", "date": "2026-03-02 09:00", "amountSat": 50_000_000, "balanceBtc": 1.5, "rate": 60_000.0, "conf": 1},
            {"id": "move", "date": "2026-03-03 09:00", "type": "Transfer", "internal": true, "amountSat": 0, "balanceBtc": 1.5, "conf": 1,
             "pair": {"type": "transfer", "outAmountSat": 10_000_000, "inAmountSat": 10_000_000}},
            {"id": "sale", "date": "2026-03-05 09:00", "amountSat": -50_000_000, "balanceBtc": 1.0, "rate": 90_000.0, "conf": 1}
        ]
    }))
    .unwrap();
    let mut ui = ChartUi {
        period: Period::All,
        group: false,
        ..Default::default()
    };
    ui.set_lens(Lens::Price);
    let g = geo(&ui, &s, View::Compact);
    let dots: Vec<(String, f64)> = g
        .markers
        .iter()
        .map(|m| {
            let e = m.ev.as_ref().unwrap();
            (e.tx_id.clone().unwrap(), e.marker_bal)
        })
        .collect();
    assert_eq!(
        dots,
        [("buy".to_owned(), 60_000.0), ("sale".to_owned(), 90_000.0)]
    );
    let [high, low] = g.extremes.unwrap();
    assert_eq!((high.price, low.price), (100_000.0, 60_000.0));
    let change = g.price_change.unwrap();
    assert_eq!((change.from, change.to), (80_000.0, 90_000.0));
    // One coin fell 20k, one and a half rose 40k and fell 10k; half a coin came in at 60k and
    // left at 90k. Together: 80k to 90k.
    assert_eq!(change.value, Some([25_000.0, -15_000.0]));
    // Percent rebases the line and its dots together, from the close the header starts at.
    ui.set_pct(true);
    let g = geo(&ui, &s, View::Compact);
    assert_eq!(g.markers[0].ev.as_ref().unwrap().marker_bal, -25.0);
    // A history without any rate has no price line: the balance stays.
    let bare = Snapshot::parse(&serde_json::json!({
        "portfolioSeries": [{"date": "2026-03-01", "balanceBtc": 1.0}, {"date": "2026-03-02", "balanceBtc": 2.0}]
    }))
    .unwrap();
    assert_eq!(geo(&ui, &bare, View::Compact).lens, Lens::Balance);
    // Nor has one that knows only what the coins cost.
    let cost = Snapshot::parse(&serde_json::json!({
        "fiat": {"completeness": {"costBasisComplete": true}},
        "portfolioSeries": [{"date": "2026-03-01", "balanceBtc": 1.0, "costBasisEur": 50_000.0},
            {"date": "2026-03-02", "balanceBtc": 2.0, "costBasisEur": 90_000.0}]
    }))
    .unwrap();
    let g = geo(&ui, &cost, View::Compact);
    assert_eq!(
        (g.lens, g.has_fiat, g.has_price),
        (Lens::Balance, true, false)
    );
}

#[test]
fn a_dot_between_two_closes_stays_on_the_line_and_is_measured_by_the_market() {
    let s = Snapshot::parse(&serde_json::json!({
        "portfolioSeries": [
            {"date": "2026-03-01", "balanceBtc": 1.0, "valueEur": 20_000.0, "priceEur": 20_000.0},
            {"date": "2026-03-02", "balanceBtc": 1.5, "valueEur": 120_000.0, "priceEur": 80_000.0}
        ],
        // Half way between the closes, booked at a rate of its own.
        "activityTxs": [{"id": "buy", "date": "2026-03-02 12:00", "amountSat": 50_000_000, "balanceBtc": 1.5, "rate": 99_000.0, "conf": 1}]
    }))
    .unwrap();
    let mut ui = ChartUi {
        period: Period::D30,
        lens: Lens::Price,
        ..Default::default()
    };
    let at = |ui: &ChartUi| {
        geo(ui, &s, View::Compact).markers[0]
            .ev
            .as_ref()
            .unwrap()
            .marker_bal
    };
    assert!((at(&ui) - 50_000.0).abs() < 1.0, "{}", at(&ui));
    ui.set_log_y(true);
    assert!((at(&ui) - 40_000.0).abs() < 1.0, "{}", at(&ui));
    let g = geo(&ui, &s, View::Compact);
    let event = g.display.iter().position(Pt::is_event).unwrap();
    assert_eq!(g.display[event].price, 99_000.0);
    assert_eq!(data::close_at(&g.display, event), Some(20_000.0));
}

#[test]
fn the_columns_under_the_line_add_up_to_the_received_and_spent_figures() {
    let day = |i: i64| format::Day::from_epoch_days(20_000 + i).iso();
    let series: Vec<_> = (0..800)
        .map(|i| serde_json::json!({"date": day(i), "balanceBtc": 1.0, "valueEur": 50_000.0, "priceEur": 50_000.0}))
        .collect();
    let txs: Vec<_> = (0..800)
        .step_by(9)
        .map(|i| {
            let sat = if i % 2 == 0 { 30_000_000 } else { -10_000_000 };
            serde_json::json!({"id": format!("t{i}"), "date": format!("{} 09:00", day(i)), "amountSat": sat, "balanceBtc": 1.0, "conf": 1})
        })
        .collect();
    let s = Snapshot::parse(&serde_json::json!({"portfolioSeries": series, "activityTxs": txs}))
        .unwrap();
    let mut ui = ChartUi {
        lens: Lens::Price,
        ..Default::default()
    };
    for (period, step) in [
        (Period::D30, data::FlowStep::Day),
        (Period::Y1, data::FlowStep::Week),
        (Period::All, data::FlowStep::Month),
    ] {
        ui.set_period(period);
        let g = geo(&ui, &s, View::Expanded);
        assert_eq!(g.flow_step, step);
        assert!(g.flows.windows(2).all(|w| w[0].end == w[1].first));
        let total = |pick: fn(&data::Flow) -> f64| g.flows.iter().map(pick).sum::<f64>();
        assert!(g.sums.received > 0.0 && g.sums.spent > 0.0);
        assert!((total(|f| f.received) - g.sums.received).abs() < 1e-9);
        assert!((total(|f| f.sent) - g.sums.spent).abs() < 1e-9);
    }
    // They belong to the dots' legend entry, and to the full window.
    assert!(geo(&ui, &s, View::Compact).flows.is_empty());
    // The balance has the same ones.
    let price = geo(&ui, &s, View::Expanded).flows.len();
    ui.set_lens(Lens::Balance);
    assert_eq!(geo(&ui, &s, View::Expanded).flows.len(), price);
    ui.set_lens(Lens::Price);
    ui.vis[Lens::Price as usize].events = false;
    assert!(geo(&ui, &s, View::Expanded).flows.is_empty());
}

#[test]
fn a_move_between_own_wallets_never_makes_the_largest_dot() {
    let s = Snapshot::parse(&serde_json::json!({
        "fiat": {"completeness": {"costBasisComplete": true}},
        "portfolioSeries": [
            {"date": "2026-03-01", "balanceBtc": 5.0, "valueEur": 400_000.0, "costBasisEur": 100_000.0, "priceEur": 80_000.0},
            {"date": "2026-03-02", "balanceBtc": 5.1, "valueEur": 408_000.0, "costBasisEur": 108_000.0, "priceEur": 80_000.0},
            {"date": "2026-03-03", "balanceBtc": 5.1, "valueEur": 408_000.0, "costBasisEur": 108_000.0, "priceEur": 80_000.0}
        ],
        "activityTxs": [
            {"id": "buy", "date": "2026-03-02 09:00", "amountSat": 10_000_000, "balanceBtc": 5.1, "rate": 80_000.0, "conf": 1},
            {"id": "move", "date": "2026-03-03 09:00", "type": "Transfer", "internal": true, "amountSat": 0, "balanceBtc": 5.1, "conf": 1,
             "pair": {"type": "transfer", "outAmountSat": 500_000_000, "inAmountSat": 500_000_000}}
        ]
    }))
    .unwrap();
    let mut ui = ChartUi {
        period: Period::All,
        group: false,
        ..Default::default()
    };
    let g = geo(&ui, &s, View::Compact);
    let weights: Vec<f64> = g
        .markers
        .iter()
        .map(|m| m.ev.as_ref().unwrap().weight())
        .collect();
    assert_eq!((weights, g.max_size), (vec![0.1, 0.0], 0.1));
    // The average cost keeps its height under the price whether or not the price is drawn.
    let balance = Lens::Balance as usize;
    assert!(!ui.vis[balance].price && ui.vis[balance].basis && !g.one_axis);
    let hi = g.price_axis.hi;
    assert!(hi >= 80_000.0);
    ui.vis[balance].price = true;
    assert_eq!(geo(&ui, &s, View::Compact).price_axis.hi, hi);
    // Without any fiat line the balance has the plot, and one axis, to itself.
    (ui.vis[balance].price, ui.vis[balance].basis) = (false, false);
    assert!(geo(&ui, &s, View::Compact).one_axis);
    // The Price view has switches of its own.
    ui.set_lens(Lens::Price);
    assert!(geo(&ui, &s, View::Compact).last_avg.is_some());
    assert!(ui.vis[Lens::Price as usize].basis);
}

#[test]
fn a_thinned_price_line_keeps_its_high_and_low() {
    let series: Vec<_> = (0..3_000)
        .map(|i| {
            let price = match i {
                1_234 => 120_000.0,
                2_345 => 9_000.0,
                _ => 50_000.0 + (i % 7) as f64,
            };
            serde_json::json!({"date": format::Day::from_epoch_days(17_000 + i).iso(), "balanceBtc": 1.0, "valueEur": price, "priceEur": price})
        })
        .collect();
    let s = Snapshot::parse(&serde_json::json!({"portfolioSeries": series})).unwrap();
    let ui = ChartUi {
        period: Period::All,
        lens: Lens::Price,
        ..Default::default()
    };
    let g = geo(&ui, &s, View::Compact);
    assert!(g.plot.len() < 600, "{}", g.plot.len());
    for (e, price) in g.extremes.unwrap().into_iter().zip([120_000.0, 9_000.0]) {
        assert_eq!(e.price, price);
        let col = g.plot_idx.iter().position(|i| *i == e.at).unwrap();
        assert_eq!(g.plot[col].l_price, Some(price));
    }
    assert!(g.plot.windows(2).all(|w| w[0].sort_ms <= w[1].sort_ms));
    // A zoom finds the hovered column among the same ones.
    let (cols, _) = g.sampling.columns(&g.display, &g.display_times, g.win);
    assert!(cols.iter().map(|c| c.0).eq(g.plot_idx.iter().copied()));
}

#[test]
fn a_distant_average_cost_does_not_flatten_the_fitted_price() {
    let book = |cost: f64| {
        let series: Vec<_> = (1..=9)
            .map(|d| {
                serde_json::json!({"date": format!("2026-03-0{d}"), "balanceBtc": 1.0, "valueEur": 80_000.0,
                    "costBasisEur": cost, "priceEur": 80_000.0 + 500.0 * d as f64})
            })
            .collect();
        Snapshot::parse(&serde_json::json!({
            "portfolioSeries": series,
            "fiat": {"completeness": {"costBasisComplete": true}}
        }))
        .unwrap()
    };
    let mut ui = ChartUi {
        period: Period::All,
        lens: Lens::Price,
        ..Default::default()
    };
    let g = geo(&ui, &book(20_000.0), View::Compact);
    assert_eq!(g.basis_off, Some(data::Beyond::Below));
    assert!(g.price_axis.lo > 70_000.0);
    let g = geo(&ui, &book(200_000.0), View::Compact);
    assert_eq!(g.basis_off, Some(data::Beyond::Above));
    assert_eq!(geo(&ui, &book(79_000.0), View::Compact).basis_off, None);
    ui.toggle_fit();
    assert_eq!(geo(&ui, &book(20_000.0), View::Compact).basis_off, None);
}
