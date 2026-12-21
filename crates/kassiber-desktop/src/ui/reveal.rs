//! Paint-only emphasis. Rune lights groups on hover and keyboard focus within,
//! and applies the platform motion preference. Never use opacity for privacy.
use rune::{Curve, Easing, El};

pub fn fade() -> Curve {
    Curve::tween(0.14, Easing::EASE_IN_OUT)
}

pub trait Reveal {
    fn reveal_group(self) -> Self;
    /// Use a view-scoped key for related items outside a common row.
    fn reveal_shared(self, key: impl Into<String>) -> Self;
    /// Secondary visuals only. Layout, hit targets and accessibility stay intact.
    fn on_reveal(self) -> Self;
    fn reveal_hint(self) -> Self;
}

fn motion(group: El) -> El {
    group
        .hover_motion(fade(), fade())
        .hover_motion_within(fade(), fade())
}

/// A painted connection follows a remote target. Rune ignores inert
/// groups, so only the drawing is inert. The group has no hit area.
pub fn overlay(key: String, x: f32, y: f32, drawing: El) -> El {
    rune::el()
        .absolute(x, y)
        .size(0., 0.)
        .a11y_hidden()
        .reveal_shared(key)
        .child(drawing.absolute(0., 0.).inert().on_reveal())
}

impl Reveal for El {
    fn reveal_group(self) -> Self {
        motion(self.hover_group())
    }

    fn reveal_shared(self, key: impl Into<String>) -> Self {
        motion(self.hover_group_shared(key.into()))
    }

    fn on_reveal(self) -> Self {
        self.group_opacity(0., 1.)
    }

    fn reveal_hint(self) -> Self {
        self.group_opacity(0.55, 1.)
    }
}

/// Splits a polyline into dashes of `on` / `off` length.
pub fn dashes(pts: &[[f32; 2]], on: f32, off: f32) -> Vec<Vec<[f32; 2]>> {
    let mut out = vec![];
    let mut cur: Vec<[f32; 2]> = vec![];
    let mut drawing = true;
    let mut left = on;
    for w in pts.windows(2) {
        let (mut a, b) = (w[0], w[1]);
        let mut seg = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        while seg > 0.0 {
            let step = seg.min(left);
            let f = step / seg;
            let m = [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f];
            if drawing {
                if cur.is_empty() {
                    cur.push(a);
                }
                cur.push(m);
            }
            seg -= step;
            left -= step;
            a = m;
            if left <= 0.0 {
                if drawing && cur.len() > 1 {
                    out.push(std::mem::take(&mut cur));
                }
                cur.clear();
                drawing = !drawing;
                left = if drawing { on } else { off };
            }
        }
    }
    if drawing && cur.len() > 1 {
        out.push(cur);
    }
    out
}

#[test]
fn reduced_motion_reveals_only_the_related_inert_layer_without_moving_controls() {
    use rune::{Env, Runtime, el, row};
    let mut rt = Runtime::new(
        (),
        |_, _| {
            row()
                .children(["from", "to"].map(|key| {
                    el().key(key).size(60., 40.).reveal_shared(key).child(
                        el().key(format!("{key}-button"))
                            .size(40., 40.)
                            .label(key)
                            .focusable(true)
                            .on_press(|_: &mut ()| {}),
                    )
                }))
                .children(["from", "to"].map(|key| {
                    overlay(
                        key.into(),
                        120.,
                        0.,
                        el().key(format!("{key}-edge"))
                            .size(10., 10.)
                            .fill(rune::Color::WHITE)
                            .group_scale(1.2),
                    )
                }))
        },
        (180., 50.),
        Env::new(true, 1.),
    );
    rt.set_system_reduced_motion(true);
    rt.frame(0.);
    let origin = rt.find("from-button").unwrap();
    let visible = |rt: &Runtime<()>, key: &str| {
        rt.elements()
            .iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap()
            .opacity
            > 0.99
    };
    assert!(!visible(&rt, "from-edge"));
    rt.pointer_move(origin.0, origin.1);
    // Reduced motion still permits a fade but suppresses spatial movement.
    rt.frame(0.2);
    rt.frame(0.2);
    assert!(visible(&rt, "from-edge"));
    assert_eq!(
        rt.elements()
            .iter()
            .find(|e| e.key.as_deref() == Some("from-edge"))
            .unwrap()
            .scale,
        1.
    );
    assert!(!visible(&rt, "to-edge"));
    rt.pointer_leave();
    rt.update(|_, tx| tx.focus("to-button", true));
    rt.frame(0.2);
    rt.frame(0.2);
    assert!(visible(&rt, "to-edge"));
    assert!(!visible(&rt, "from-edge"));
    assert_eq!(rt.find("from-button"), Some(origin));
}
