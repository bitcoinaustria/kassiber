//! The route progress seam: two rows of square 3 pt cells along the top of the page panel
//! while something the screen waits for is in flight. With a job's share the done cells glow
//! Bitcoin orange and the leading one blinks; without one a comet runs across. The refresh
//! card and the notifications' running job draw the same cells over a faint track.
//!
//! A read shows it only once it has taken [`DELAY`], so quick reads never blink it on. While the
//! book refresh card is open the card's own bar shows the progress instead: one or the other,
//! never both. The cells step on the app clock at [`STEP`] (12 fps, the pixel look's cadence,
//! not a 60 fps slide), and the share follows the job's a few cells a step rather than jumping.
//! Frames are asked for only while the cells step and the window is visible; under Reduce Motion
//! they are still.

use rune::{Color, El, Shape, Tx, canvas, el};

use crate::app::App;
use crate::theme::Tk;

/// A read shorter than this never shows the seam; a job shows it at once.
pub const DELAY: f64 = 0.4;
/// The seam's frame step: 12 fps.
pub const STEP: f64 = 1.0 / 12.0;
/// Rows of cells.
pub const ROWS: usize = 2;
/// A cell's side and the gap between cells: square 3 pt cells a point apart read as cells,
/// the wordmark's grain, not as a line.
const CELL: f32 = 3.0;
const GAP: f32 = 1.0;
const PITCH: f32 = CELL + GAP;
/// One run of the comet across (a whole number of steps, so it loops seamlessly).
const SWEEP: f64 = 1.5;
/// While the window is hidden, how often to look whether it shows again.
const HIDDEN_RECHECK: f64 = 0.25;

/// The seam's state (`app.shell.progress`).
#[derive(Default)]
pub struct Progress {
    /// When the screen started waiting (`app.clock`); None while nothing is in flight.
    since: Option<f64>,
    /// The step the seam last drew; None while it does not show.
    step: Option<u64>,
    /// The share the cells show (0–1): it follows the job's in cell steps rather than jumping
    /// with each progress report; None while the job reports none.
    shown: Option<f32>,
    /// The refresh card's and the notifications' running-job bar widths as last laid out.
    pub card_w: f32,
    pub note_w: f32,
}

fn job_running(app: &App) -> bool {
    app.shell.maint.as_ref().is_some_and(|m| !m.failed)
}

fn wanted(app: &App) -> bool {
    !app.locked && (app.foreground_busy() || job_running(app))
}

/// The book refresh card is open: it shows the progress, the seam and the title bar's running
/// step give way to it.
pub fn card_open(app: &App) -> bool {
    !app.locked
        && app.shell.sync_card_open
        && app
            .shell
            .maint
            .as_ref()
            .is_some_and(|m| m.job == super::maint::Job::BookRefresh)
}

/// Whether the seam shows: never under the refresh card, otherwise for a job at once and for
/// reads once they have waited [`DELAY`].
pub fn shows(app: &App) -> bool {
    active(app) && !card_open(app)
}

/// Whether the cells step: the seam shows, or the card's bar runs.
fn active(app: &App) -> bool {
    (card_open(app) && job_running(app)) || waited(app)
}

fn waited(app: &App) -> bool {
    wanted(app)
        && (job_running(app)
            || app
                .shell
                .progress
                .since
                .is_some_and(|s| app.clock - s >= DELAY - 1e-6))
}

/// Every frame: notes when waiting began and steps the seam; true when a drawn frame changed.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    poll_with(app, tx, crate::shell::wordmark::window_hidden)
}

fn poll_with(app: &mut App, tx: &mut Tx, hidden: impl FnOnce() -> bool) -> bool {
    let now = app.clock;
    if !wanted(app) {
        app.shell.progress.since = None;
        app.shell.progress.shown = None;
        return app.shell.progress.step.take().is_some();
    }
    let since = *app.shell.progress.since.get_or_insert(now);
    if !active(app) {
        tx.wake_after(secs(since + DELAY - now));
        return false;
    }
    let reduced = app.shell.marks.reduced_motion();
    let target = target(app);
    let p = &mut app.shell.progress;
    if reduced {
        return p.step.replace(0) != Some(0);
    }
    if p.step.is_some() && hidden() {
        tx.wake_after(secs(HIDDEN_RECHECK));
        return false;
    }
    let step = ((now - since) / STEP).floor().max(0.0) as u64;
    tx.wake_after(secs(since + (step + 1) as f64 * STEP - now));
    if p.step.replace(step) == Some(step) {
        return false;
    }
    p.shown = ease(p.shown, target);
    true
}

/// One step of the shown share toward the job's: a third of the gap, at least half a percent;
/// a share going back (a new phase) lands at once.
fn ease(shown: Option<f32>, target: Option<f32>) -> Option<f32> {
    let to = target?;
    let at = shown.unwrap_or(0.0);
    Some(if to <= at {
        to
    } else {
        (at + ((to - at) / 3.0).max(0.005)).min(to)
    })
}

/// The job's share (0–1), None while it reports none.
fn target(app: &App) -> Option<f32> {
    app.shell
        .maint
        .as_ref()
        .filter(|m| m.determinate())
        .map(|m| (m.value.unwrap_or(0.0).clamp(0.0, 100.0) / 100.0) as f32)
}

/// The share the cells draw: the eased one, or the job's own under Reduce Motion.
pub fn shown(app: &App) -> Option<f32> {
    let to = target(app);
    if app.shell.marks.reduced_motion() {
        return to;
    }
    to.and(app.shell.progress.shown).or(to.map(|_| 0.0))
}

/// The cells' step, for marks elsewhere that flicker or blink with them (0 under Reduce
/// Motion). It runs while a job runs or a read has waited.
pub fn step(app: &App) -> u64 {
    if app.shell.marks.reduced_motion() {
        0
    } else {
        app.shell.progress.step.unwrap_or(0)
    }
}

fn secs(s: f64) -> std::time::Duration {
    std::time::Duration::from_secs_f64(s.max(0.0))
}

/// A small integer hash, 0–1, for the running marker's flicker.
fn hash(x: usize, y: usize, s: u64) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x165e_cd31)
        ^ (y as u32).wrapping_mul(0x27d4_eb2f)
        ^ (s as u32).wrapping_mul(0x85eb_ca77);
    h = (h ^ (h >> 13)).wrapping_mul(0x4bf5_8d29);
    ((h ^ (h >> 16)) & 0xffff) as f32 / 65535.0
}

/// The cells' colours: (done, the leading cell, the dimmer orange of a flicker).
fn colors(tk: &Tk) -> (Color, Color, Color) {
    let hex = |h: &str| rune::color::hex(h).expect("hex");
    if tk.dark {
        (hex("#f7931a"), hex("#ffc77a"), hex("#d9700b"))
    } else {
        (hex("#f7931a"), hex("#c25e00"), hex("#f7b45e"))
    }
}

/// The bare track's cells.
fn faint(tk: &Tk) -> Color {
    tk.fg.alpha(tk.fg.a * 0.08)
}

/// One cell's colour on `step`, None where the track shows. With a share the done cells are
/// orange and the leading one blinks bright; without one a comet runs across, its tail fading.
fn cell(
    x: usize,
    cols: usize,
    step: u64,
    pct: Option<f32>,
    reduced: bool,
    tk: &Tk,
) -> Option<Color> {
    let (done, head, ember) = colors(tk);
    let n = cols as f32;
    if let Some(p) = pct {
        let edge = (n * p).round() as usize;
        return if x + 1 == edge {
            Some(if reduced || step.is_multiple_of(2) {
                head
            } else {
                done
            })
        } else if x < edge {
            Some(done)
        } else {
            None
        };
    }
    if reduced {
        // Still: every fourth cell lit.
        return x.is_multiple_of(4).then_some(ember);
    }
    let t = ((step as f64 * STEP) % SWEEP / SWEEP) as f32;
    let len = (n * 0.15).max(8.0);
    let centre = t * (n + len * 2.0) - len;
    let d = centre - x as f32;
    if (0.0..1.0).contains(&d) {
        Some(head)
    } else if d > 0.0 && d < len {
        Some(done.alpha(1.0 - d / len))
    } else {
        None
    }
}

/// A cell's square at column `x`, row `y`.
fn square(s: Shape, x: usize, y: usize, color: Color) -> Shape {
    let (x0, y0) = (x as f32 * PITCH, y as f32 * PITCH);
    s.fill(
        vec![
            [x0, y0],
            [x0 + CELL, y0],
            [x0 + CELL, y0 + CELL],
            [x0, y0 + CELL],
        ],
        color,
    )
}

/// The cells across `w` points; `track` draws the bare ones faint.
fn seam(w: f32, step: u64, pct: Option<f32>, reduced: bool, tk: &Tk, track: bool) -> Shape {
    let cols = (w / PITCH).ceil().max(1.0) as usize;
    let bare = track.then(|| faint(tk));
    let mut s = Shape::new();
    for x in 0..cols {
        if let Some(c) = cell(x, cols, step, pct, reduced, tk).or(bare) {
            for y in 0..ROWS {
                s = square(s, x, y, c);
            }
        }
    }
    s
}

/// The cells' height.
pub const HEIGHT: f32 = ROWS as f32 * PITCH - GAP;

/// A job's bar (`pct` None: the comet) across `w` points, over its faint track.
pub fn cells(app: &App, tk: &Tk, w: f32, pct: Option<f32>) -> El {
    cells_on(app, tk, w, pct, true)
}

/// A failed job's bar: its share in the destructive colour, still, over the faint track (the
/// whole track when it never reported one).
pub fn failed_cells(tk: &Tk, w: f32, pct: Option<f32>) -> El {
    let cols = (w / PITCH).ceil().max(1.0) as usize;
    let edge = (cols as f32 * pct.unwrap_or(1.0)).round() as usize;
    let mut s = Shape::new();
    for x in 0..cols {
        let c = if x < edge { tk.destructive } else { faint(tk) };
        for y in 0..ROWS {
            s = square(s, x, y, c);
        }
    }
    canvas(s).size(w, HEIGHT).a11y_hidden()
}

fn cells_on(app: &App, tk: &Tk, w: f32, pct: Option<f32>, track: bool) -> El {
    let reduced = app.shell.marks.reduced_motion();
    canvas(seam(w, step(app), pct, reduced, tk, track))
        .size(w, HEIGHT)
        .a11y_hidden()
}

/// A refresh checklist step's marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Done,
    Running,
    Failed,
    Waiting,
}

/// A checklist step's marker as a 3×3 block of the bar's cells: done a steady orange block,
/// running the block flickering (still under Reduce Motion), failed a cell X in the destructive
/// colour, waiting one faint centre cell.
pub fn mark(app: &App, tk: &Tk, mark: Mark) -> El {
    let step = step(app);
    let (done, head, ember) = colors(tk);
    let waiting = tk.muted_fg.alpha(tk.muted_fg.a * 0.4);
    let mut s = Shape::new();
    for y in 0..3 {
        for x in 0..3 {
            let centre = x == 1 && y == 1;
            let color = match mark {
                Mark::Done => Some(done),
                // The centre burns brightest; the rest flicker.
                Mark::Running if centre => Some(head),
                Mark::Running => Some([faint(tk), ember, done][(hash(x, y, step) * 2.99) as usize]),
                Mark::Failed => (centre || (x != 1 && y != 1)).then_some(tk.destructive),
                Mark::Waiting => centre.then_some(waiting),
            };
            if let Some(c) = color {
                s = square(s, x, y, c);
            }
        }
    }
    canvas(s)
        .size(3.0 * PITCH - GAP, 3.0 * PITCH - GAP)
        .a11y_hidden()
}

/// A failed job's X in 4 pt cells (20 pt, an icon's size), for the refresh card's header.
pub fn cell_x(color: rune::Color) -> El {
    const C: f32 = 4.0;
    let mut s = Shape::new();
    for y in 0..5 {
        for x in 0..5 {
            if x == y || x + y == 4 {
                let (x0, y0) = (x as f32 * C, y as f32 * C);
                s = s.fill(
                    vec![[x0, y0], [x0 + C, y0], [x0 + C, y0 + C], [x0, y0 + C]],
                    color,
                );
            }
        }
    }
    canvas(s).size(5.0 * C, 5.0 * C).a11y_hidden()
}

/// `RouteTopProgressLine` in cells over the top of the page panel (no track), with an
/// off-screen live region for a job's label.
pub fn view(app: &App, tk: &Tk) -> El {
    let maint = app.shell.maint.as_ref().filter(|m| !m.failed);
    let pct = shown(app);
    let h = HEIGHT;
    let w = app.shell.panel_rect[2];
    let mut line = el()
        .key("sh-progress")
        .absolute(0.0, 0.0)
        .w_full()
        .h(h)
        .clip_rounded(0.0);
    if w > 0.0 {
        line = line.child(cells_on(app, tk, w, pct, false).key("sh-progress-fill"));
    }
    if let Some(m) = maint {
        line = line.child(el().size(1.0, 1.0).role("status").label(m.route_label()));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tk() -> Tk {
        Tk::new(true, 1.0)
    }

    /// The comet runs: its cells sit elsewhere a few steps later, and one run loops.
    #[test]
    fn the_comet_moves_with_the_step() {
        let tk = tk();
        let at = |step| seam(900.0, step, None, false, &tk, false);
        assert_ne!(at(4), at(8));
        assert_eq!(
            at(4),
            at(4 + (SWEEP / STEP).round() as u64),
            "one run loops"
        );
    }

    /// A share lights its cells and no more; the track shows the rest.
    #[test]
    fn a_share_lights_its_cells() {
        let tk = tk();
        let lit = |pct: f32| {
            (0..200)
                .filter(|&x| cell(x, 200, 3, Some(pct), true, &tk).is_some())
                .count()
        };
        assert_eq!(lit(0.25), 50);
        assert_eq!(lit(0.75), 150);
        assert_eq!(lit(0.0), 0);
    }

    /// The shown share follows the job's in steps, and lands at once when it goes back.
    #[test]
    fn the_share_eases_toward_the_job() {
        let mut at = None;
        for _ in 0..3 {
            at = ease(at, Some(0.6));
        }
        let a = at.unwrap();
        assert!(a > 0.3 && a < 0.6, "on its way, got {a}");
        for _ in 0..40 {
            at = ease(at, Some(0.6));
        }
        assert_eq!(at, Some(0.6), "arrives");
        assert_eq!(ease(at, Some(0.1)), Some(0.1), "a new phase lands at once");
        assert_eq!(ease(at, None), None);
    }

    /// Under Reduce Motion the cells are still.
    #[test]
    fn reduced_motion_is_still() {
        let tk = tk();
        let a = seam(600.0, 0, None, true, &tk, false);
        assert_eq!(a, seam(600.0, 9, None, true, &tk, false));
        assert_ne!(a, Shape::new(), "the line is drawn");
    }

    fn runtime() -> rune::Runtime<App> {
        let app = rune::App::new(rune::AppSpec::<App> {
            fonts: crate::FONTS,
            families: (crate::sans_stack(), crate::MONO),
            setup: Some(crate::setup),
            poll: Some(crate::poll),
            on_key: Some(crate::on_key),
            ..rune::AppSpec::new("Kassiber", (1440.0, 900.0), App::new, crate::view)
        });
        let mut rt = app.headless_runtime((1440.0, 900.0), rune::Env::new(true, 1.0));
        crate::wallets::common::pump_until(&mut rt.state, |a| a.pending.is_empty());
        rt.state.onboarding.identity = Some(crate::onboarding::model::Identity {
            name: "Test".into(),
            ..Default::default()
        });
        rt.state.navigate("/overview");
        crate::wallets::common::pump_until(&mut rt.state, |a| a.pending.is_empty());
        rt.state.pending.clear();
        // The nav's wordmark reveal plays out first, so the counts below are the seam's.
        frames(&mut rt, 2.5);
        rt
    }

    /// Runs `seconds` of 60 Hz frames; the commits they made.
    fn frames(rt: &mut rune::Runtime<App>, seconds: f64) -> u64 {
        let before = rt.stats.commits;
        for _ in 0..(seconds * 60.0).round() as usize {
            rt.frame(1.0 / 60.0);
        }
        rt.stats.commits - before
    }

    fn read(rt: &mut rune::Runtime<App>) -> String {
        let mut id = String::new();
        rt.update(|a, _| id = crate::app::tests::inject(a, "ui.overview.snapshot", "test"));
        id
    }

    fn finish(rt: &mut rune::Runtime<App>, id: &str) {
        let id = id.to_owned();
        rt.update(move |a, _| a.pending.remove(&id).map(|_| ()).unwrap_or(()));
    }

    /// A read answered within the delay never shows the seam.
    #[test]
    fn a_quick_read_never_shows() {
        let mut rt = runtime();
        let id = read(&mut rt);
        frames(&mut rt, DELAY - 0.1);
        assert!(!shows(&rt.state), "not yet");
        finish(&mut rt, &id);
        frames(&mut rt, 1.0);
        assert!(!shows(&rt.state));
        assert_eq!(rt.state.shell.progress.step, None, "never drawn");
    }

    /// A slow read shows the seam after the delay; it steps at 12 fps, not every frame, and once
    /// the read lands nothing asks for frames.
    #[test]
    fn a_slow_read_steps_at_twelve_fps_then_rests() {
        let mut rt = runtime();
        let id = read(&mut rt);
        frames(&mut rt, DELAY + 0.05);
        assert!(shows(&rt.state));
        let n = frames(&mut rt, 1.0);
        assert!((10..=14).contains(&n), "about 12 commits a second, got {n}");
        finish(&mut rt, &id);
        frames(&mut rt, 0.1);
        assert!(!shows(&rt.state));
        assert_eq!(frames(&mut rt, 1.0), 0, "at rest it costs nothing");
    }

    /// Under Reduce Motion the seam shows still: no frames while it waits.
    #[test]
    fn reduced_motion_asks_for_no_frames() {
        let mut rt = runtime();
        rt.set_system_reduced_motion(true);
        let _id = read(&mut rt);
        frames(&mut rt, DELAY + 0.1);
        assert!(shows(&rt.state));
        assert_eq!(frames(&mut rt, 1.0), 0);
    }

    /// While the refresh card is open its bar shows the progress: the seam stays away, yet the
    /// cells keep stepping for the card. Closing it brings the seam back.
    #[test]
    fn the_refresh_card_and_the_seam_are_either_or() {
        let mut rt = runtime();
        rt.update(|a, _| {
            a.busy.syncing = true;
            crate::shell::maint::start_refresh(a, false);
            a.shell.sync_card_open = true;
        });
        frames(&mut rt, 0.5);
        assert!(card_open(&rt.state));
        assert!(!shows(&rt.state), "no seam under the card");
        let before = rt.state.shell.progress.step;
        frames(&mut rt, 0.5);
        assert_ne!(
            rt.state.shell.progress.step, before,
            "the card's cells step"
        );
        rt.update(|a, _| a.shell.sync_card_open = false);
        frames(&mut rt, 0.1);
        assert!(shows(&rt.state), "closed, the seam carries the job");
    }
}
