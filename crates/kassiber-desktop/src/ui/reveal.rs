//! Paint-only emphasis. Rune lights groups on hover and keyboard focus within,
//! and applies the platform motion preference. Never use opacity for privacy.
use rune::{Curve, Easing, El};

pub fn fade() -> Curve {
    Curve::tween(0.14, Easing::EASE_IN_OUT)
}

pub trait Reveal {
    fn reveal_group(self) -> Self;
    /// Secondary visuals only. Layout, hit targets and accessibility stay intact.
    fn on_reveal(self) -> Self;
    fn reveal_hint(self) -> Self;
}

fn motion(group: El) -> El {
    group
        .hover_motion(fade(), fade())
        .hover_motion_within(fade(), fade())
}

impl Reveal for El {
    fn reveal_group(self) -> Self {
        motion(self.hover_group())
    }

    fn on_reveal(self) -> Self {
        self.group_opacity(0., 1.)
    }

    fn reveal_hint(self) -> Self {
        self.group_opacity(0.55, 1.)
    }
}
