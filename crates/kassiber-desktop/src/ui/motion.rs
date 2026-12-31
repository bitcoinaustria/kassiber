//! The app's motion, in one place: which springs things move on, and the few moves every screen
//! shares. The rules are in `docs/design.md` (Motion).
//!
//! Everything here hands the renderer a transition or a target and keeps no per-frame state: an
//! idle window asks for no frames, a change made mid-flight carries on from where it is, and under
//! Reduce Motion Rune lands the travel at once and keeps only short fades.
use rune::{
    Anim, AnimExt, Color, Curve, Easing, Edge, El, Icon, LineCap, Shape, Spring, SpringPair,
    TextStyle, Transition, canvas, el,
};
use rune_kit::RollingText;

use crate::theme::Tk;

/// A selection gliding to the option just picked: quick, with a trace of overshoot.
pub const GLIDE: Spring = Spring::new(0.34, 0.14);
/// A small thing landing: a switch's knob, a check, a toast.
pub const LAND: Spring = Spring::new(0.36, 0.24);
/// A line drawing itself across the chart.
pub const TRACE: Spring = Spring::new(0.5, 0.0);
/// How long the tint under a line waits: where the line climbs it covers less ground, and the
/// tint must stay behind it.
pub const TINT_AFTER: f32 = 0.06;
/// How far a control gives under the pointer.
const GIVE: f32 = 0.965;

/// Anything pressable gives a little while it is held and springs back when let go.
pub fn give(e: El) -> El {
    e.press_scale(GIVE)
}

/// Shows at once and leaves at once: for what must not linger, above all an amount being hidden.
fn leaves_at_once(enter: Transition) -> Transition {
    Transition {
        removal: Transition::none().removal,
        springs: SpringPair::new(enter.springs.enter, Spring::NONE),
        ..enter
    }
}

/// An option of `group` with the highlight under its label while it is the chosen one. When
/// another option takes it, the highlight glides there. `fill` must be see-through: it passes
/// over the label it leaves. The options not chosen keep the highlight's slot, or their unkeyed
/// children would change places with every choice and slide about.
pub fn lit(mut option: El, group: &str, on: bool, fill: Color, radius: f32) -> El {
    let slot = if on {
        highlight(group, fill, radius)
    } else {
        el().absolute(0.0, 0.0).size(0.0, 0.0).inert()
    };
    option.children.insert(0, slot);
    option
}

fn highlight(group: &str, fill: Color, radius: f32) -> El {
    el().key(format!("{group}-lit"))
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .radius(radius)
        .fill(fill)
        .matched(group)
        .matched_in_place()
        .matched_motion(GLIDE)
        .transition(leaves_at_once(Transition::opacity()))
        .animated_changes()
        .inert()
        .a11y_hidden()
}

/// How a glyph swaps for another in the same button (copy for its check, refresh for the
/// loader): the old one shrinks away as the new one lands.
pub fn swap() -> Transition {
    Transition::scale(0.55)
        .allow_small_scale()
        .springs(SpringPair::new(LAND, Spring::new(0.18, 0.0)))
}

/// The glyph of the control keyed `of`. When the control shows another one, it swaps; a check
/// writes itself.
pub fn glyph(of: &str, icon: &'static Icon, size: f32, ink: Color) -> El {
    let e = if icon.name == crate::icons::CHECK.name {
        check(size, ink)
    } else {
        crate::ui::ic(icon, size, ink).transition(swap())
    };
    e.key(format!("{of}-{}", icon.name))
}

/// The loader in a glyph's place while its control is busy.
pub fn loader(of: &str, size: f32, ink: Color) -> El {
    crate::ui::loading(size, ink)
        .key(format!("{of}-busy"))
        .transition(swap())
}

/// The chevron of a control that opens a menu or a section: it turns over while that is open.
pub fn turn(chevron: El, open: bool) -> El {
    chevron
        .icon_rotation(if open { std::f32::consts::PI } else { 0.0 })
        .motion(GLIDE)
}

/// A menu's trigger with its chevron turned the way the menu is (`popup::trigger`).
pub fn turned(mut trigger: El, open: bool) -> El {
    for child in &mut trigger.children {
        let down = matches!(
            &child.vis.cold.icon,
            Some((rune::IconSource::Static(i), _)) if i.name == crate::icons::CHEVRON_DOWN.name
        );
        if down {
            *child = turn(std::mem::replace(child, el()), open);
        }
    }
    trigger
}

fn drawn(seconds: f32) -> Transition {
    Transition::draw().springs(SpringPair::new(
        Spring::new(seconds, 0.0),
        Spring::new(0.14, 0.0),
    ))
}

/// The tick of Lucide's check, in its 24-unit box, from the short stroke to the long one.
const TICK: [[f32; 2]; 3] = [[4.0, 12.0], [9.0, 17.0], [20.0, 6.0]];

/// A check that writes itself, as a pen would.
pub fn check(size: f32, ink: Color) -> El {
    let k = size / 24.0;
    let pts = TICK.map(|[x, y]| [x * k, y * k]).to_vec();
    canvas(Shape::new().stroke_with(pts, false, 2.0 * k, LineCap::Round, ink))
        .size(size, size)
        .transition(drawn(0.32))
        .a11y_hidden()
}

/// Lucide's circle-check, the ring closing before the tick is written.
pub fn check_circle(size: f32, ink: Color) -> El {
    let k = size / 24.0;
    let ring = (0..=48)
        .map(|i| {
            let a = (i as f32 / 48.0 - 0.25) * std::f32::consts::TAU;
            [(12.0 + 10.0 * a.cos()) * k, (12.0 + 10.0 * a.sin()) * k]
        })
        .collect::<Vec<_>>();
    let tick = [[9.0, 12.0], [11.0, 14.0], [15.0, 10.0]]
        .map(|[x, y]: [f32; 2]| [x * k, y * k])
        .to_vec();
    canvas(
        Shape::new()
            .stroke_with(ring, false, 2.0 * k, LineCap::Round, ink)
            .stroke_with(tick, false, 2.0 * k, LineCap::Round, ink),
    )
    .size(size, size)
    .transition(drawn(0.7))
    .enter_delay(0.12)
    .a11y_hidden()
}

/// A main figure whose digits roll to their new values: another currency, a new price, a longer
/// range. `width` is the room it has; a figure that does not fit is cut with "…" as before.
/// Hidden, the digits are gone in the same frame (never faded) and the mask lands in their place.
pub fn figure(
    tk: &Tk,
    key: &str,
    value: String,
    style: TextStyle,
    ink: Color,
    hidden: bool,
    width: f32,
) -> El {
    let mut frame = rune::row().min_w(0.0);
    if width.is_finite() {
        frame = frame.max_w(width.max(0.0));
    }
    if hidden {
        return frame.child(
            crate::ui::sensitive(value, style, ink, true)
                .key(format!("{key}-masked"))
                .single_line()
                .transition(leaves_at_once(
                    Transition::scale(0.9).springs(SpringPair::new(LAND, Spring::NONE)),
                )),
        );
    }
    let fits = rune::text::measure(&value, &[], style, None).0 <= width;
    let shown = if fits {
        RollingText::new(format!("{key}-roll"), value)
            .font(style)
            .color(ink)
            .duration(0.55)
            .build(&tk.kit())
    } else {
        rune::text(value)
            .key(format!("{key}-cut"))
            .font(style)
            .color(ink)
            .single_line()
            .truncate()
            .min_w(0.0)
    };
    frame.child(shown.transition(leaves_at_once(Transition::opacity())))
}

/// How long an answer read from the open book usually takes, at most.
const QUICK: f32 = 0.15;

/// Figures a press asks again: they stand for the moment a quick answer takes, so that it lands
/// in their place instead of behind a flash of bars. A slower one finds them gone and the
/// skeleton ([`late`]) there.
pub fn outlast(figures: El) -> El {
    figures
        .transition(Transition::opacity())
        .transition_opacity_motion(
            Anim::INSTANT,
            Curve::tween(0.12, Easing::EASE_OUT).delay(QUICK),
        )
}

/// The skeleton in the place of such figures.
pub fn late(skeleton: El) -> El {
    skeleton.enter_delay(QUICK)
}

/// A chart line tracing itself from the first day to the last.
pub fn trace() -> Transition {
    leaves_at_once(Transition::draw().springs(SpringPair::new(TRACE, TRACE)))
}

/// The tint under that line, uncovered along with it.
pub fn uncover() -> Transition {
    leaves_at_once(
        Transition::reveal(Edge::Leading)
            .combined(Transition::opacity())
            .springs(SpringPair::new(TRACE, TRACE)),
    )
}

/// A dot on that line, landing as the line gets there.
pub fn arrive() -> Transition {
    leaves_at_once(
        Transition::scale(0.5)
            .allow_small_scale()
            .springs(SpringPair::new(LAND, LAND)),
    )
}

/// When the tracing line has covered `share` (0 to 1) of its length, in seconds. Under Reduce
/// Motion (`still`) the line is there at once, and so is what waits for it.
pub fn reached(share: f32, still: bool) -> f32 {
    if still {
        return 0.0;
    }
    let share = share.clamp(0.0, 0.985);
    let (mut lo, mut hi) = (0.0, TRACE.duration * 2.0);
    for _ in 0..16 {
        let mid = (lo + hi) / 2.0;
        if TRACE.sample(0.0, 0.0, 1.0, mid).0 < share {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    hi
}

/// How much of `line` lies before `x`, as a share of its length.
pub fn share_before(line: &[[f32; 2]], x: f32) -> f32 {
    let (mut before, mut whole) = (0.0f32, 0.0f32);
    for w in line.windows(2) {
        let (dx, dy) = (w[1][0] - w[0][0], w[1][1] - w[0][1]);
        let len = dx.hypot(dy);
        whole += len;
        if w[1][0] <= x {
            before += len;
        } else if w[0][0] < x {
            before += len * (x - w[0][0]) / dx.max(f32::EPSILON);
        }
    }
    if whole > 0.0 { before / whole } else { 0.0 }
}

/// A section unfolding under its header.
pub fn unfold() -> Transition {
    Transition::reveal(Edge::Top)
        .combined(Transition::opacity())
        .springs(SpringPair::new(GLIDE, Spring::new(0.14, 0.0)))
}

/// Reveal newly requested controls, but discard them in the frame that
/// closes their section. The next row can immediately occupy that space.
pub fn disclose() -> Transition {
    leaves_at_once(unfold())
}

/// A toast rising into its corner.
pub fn rise(tk: &Tk) -> Transition {
    Transition::offset(0.0, tk.r(1.0))
        .combined(Transition::scale(0.96))
        .springs(SpringPair::new(LAND, Spring::new(0.2, 0.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_reaches_later_points_later() {
        let line = [[0.0, 10.0], [10.0, 10.0], [10.0, 0.0], [20.0, 0.0]];
        assert_eq!(share_before(&line, 0.0), 0.0);
        assert_eq!(share_before(&line, 20.0), 1.0);
        assert!((share_before(&line, 5.0) - 5.0 / 30.0).abs() < 1e-6);
        assert!(
            reached(0.2, false) < reached(0.5, false) && reached(0.5, false) < reached(0.9, false)
        );
        assert!(reached(1.0, false) < 2.0 * TRACE.duration);
        assert_eq!(
            reached(1.0, true),
            0.0,
            "no dot waits for a line that is there"
        );
    }

    struct State {
        hidden: bool,
        on: usize,
    }

    fn runtime(reduced: bool) -> rune::Runtime<State> {
        fn view(s: &State, _: &mut rune::Cx<State>) -> El {
            let tk = Tk::new(true, 1.0);
            let segment = |i: usize, name: &str| {
                crate::ui::segment(&tk, &format!("s{i}"), name.into(), s.on == i)
                    .on_press(move |s: &mut State| s.on = i)
            };
            rune::col()
                .child(figure(
                    &tk,
                    "total",
                    "\u{20ac} 1.033,86".into(),
                    TextStyle::new(20.0, 600.0),
                    tk.fg,
                    s.hidden,
                    300.0,
                ))
                .child(crate::ui::segmented(
                    &tk,
                    vec![segment(0, "Balance"), segment(1, "Price")],
                ))
        }
        let state = State {
            hidden: false,
            on: 0,
        };
        let mut rt = rune::Runtime::new(state, view, (400.0, 200.0), rune::Env::new(true, 1.0));
        rt.set_system_reduced_motion(reduced);
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        rt
    }

    #[test]
    fn a_hidden_amount_is_gone_in_the_same_frame() {
        let mut rt = runtime(false);
        let digits = |rt: &rune::Runtime<State>| {
            rt.elements()
                .iter()
                .filter(|e| {
                    let digit = |t: &str| t.chars().any(|c| c.is_ascii_digit());
                    e.text.as_deref().is_some_and(digit)
                })
                .count()
        };
        assert!(digits(&rt) > 0);
        rt.update(|s, _| s.hidden = true);
        rt.frame(1.0 / 60.0);
        assert_eq!(digits(&rt), 0, "no digit fades out");
        assert!(!rt.accessibility_json().to_string().contains("1.033"));
    }

    #[test]
    fn the_raised_piece_glides_then_rests_and_lands_at_once_under_reduce_motion() {
        let x = |rt: &rune::Runtime<State>, key: &str| {
            let els = rt.elements();
            let e = els.iter().find(|e| e.key.as_deref() == Some(key)).unwrap();
            e.rect[0]
        };
        for reduced in [false, true] {
            let mut rt = runtime(reduced);
            assert_eq!(x(&rt, "s0-raised"), x(&rt, "s0"));
            rt.click("s1");
            rt.frame(1.0 / 60.0);
            let (at, to) = (x(&rt, "s0-raised"), x(&rt, "s1"));
            assert_eq!((at - to).abs() < 0.01, reduced, "{at} on the way to {to}");
            for _ in 0..120 {
                rt.frame(1.0 / 60.0);
            }
            assert!((x(&rt, "s0-raised") - to).abs() < 0.01);
            let commits = rt.stats.commits;
            rt.frame(1.0);
            assert_eq!(rt.stats.commits, commits, "a resting control draws nothing");
        }
    }
}
