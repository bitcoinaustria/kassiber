//! A consequential action must start on the handle and finish on the far
//! end. Clicking the track, hovering, a cancelled drag or a key alone cannot
//! confirm. Keyboard and assistive users can advance ten steps, then Enter.
use super::*;
use rune::{Drag, Key, KeyEvent, Phase};

#[derive(Default)]
pub(super) struct State {
    progress: f32,
    dragging: bool,
    completed: bool,
    bound: Option<Binding>,
}

impl State {
    fn step(&mut self, delta: i32) {
        if !self.dragging {
            self.progress =
                ((self.progress * 10.).round() + delta.signum() as f32).clamp(0., 10.) / 10.;
        }
    }

    pub(super) fn enter(&mut self) -> bool {
        self.completed = !self.dragging && self.progress == 1.;
        self.completed
    }

    pub(super) fn completed(&self) -> bool {
        self.completed
    }

    fn drag(&mut self, phase: Phase, start: f32, dx: f32, w: f32, h: f32, inside: bool) -> bool {
        let travel = w - h;
        if !inside || travel < h || !dx.is_finite() {
            *self = Self::default();
            return false;
        }
        match phase {
            Phase::Down => {
                self.dragging = (0.0..=h).contains(&start);
                self.progress = 0.;
                self.completed = false;
            }
            Phase::Move if self.dragging => {
                self.progress = (dx / travel).clamp(0., 1.);
            }
            Phase::Up => {
                // Both move and release must reach the end. Reject a release
                // which jumps there without a preceding drag.
                let done = self.dragging && self.progress >= 0.96 && dx >= travel * 0.96;
                self.completed = done;
                self.dragging = false;
                self.progress = 0.;
                return done;
            }
            _ => {}
        }
        false
    }

    #[cfg(test)]
    pub(super) fn idle(&self) -> bool {
        !self.completed && !self.dragging && self.progress == 0.
    }

    #[cfg(test)]
    pub(super) fn advance(&mut self) {
        for _ in 0..10 {
            self.step(1);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Broadcast,
    LargeFee(u64, u64),
    Leave(Leave),
    Remove,
}

#[derive(Clone, PartialEq, Eq)]
struct Binding {
    target: Target,
    wallet: String,
    generation: u64,
    serial: u64,
    commitment: String,
}

impl Binding {
    fn current(a: &App, target: Target) -> Option<Self> {
        let d = &a.wallets.detail;
        if !payment_scope(a) || d.queue.pending.is_some() {
            return None;
        }
        let (serial, commitment) = if target == Target::Remove {
            if !d.queue.removing || d.draft.is_some() {
                return None;
            }
            (d.dialogs, d.queue.saved.as_ref()?["revision"].as_str()?)
        } else if let Target::LargeFee(sat, quote_serial) = target {
            let f = d.draft.as_ref()?;
            if !quote::composing(a)
                || f.quote_serial != quote_serial
                || quote::large_fee(f, &d.wallet) != Some(sat)
            {
                return None;
            }
            (f.serial, "")
        } else {
            let f = d.draft.as_ref()?;
            if f.pending.is_some() || f.usb.is_some() || f.outcome.is_some() || f.receiving {
                return None;
            }
            let r = f.review.as_ref()?;
            match target {
                Target::Broadcast
                    if f.step() == 3
                        && !has_panel(f)
                        && !crate::txdetail::graph::sources::offline(a) =>
                {
                    (f.serial, r["confirmation"].as_str()?)
                }
                Target::Leave(how) if f.leaving == Some(how) => {
                    (f.serial, r["review_id"].as_str()?)
                }
                _ => return None,
            }
        };
        Some(Self {
            target,
            wallet: d.wallet.clone(),
            generation: d.generation,
            serial,
            commitment: commitment.to_owned(),
        })
    }

    fn state<'a>(&self, a: &'a mut App) -> Option<&'a mut State> {
        if Self::current(a, self.target).as_ref() != Some(self) {
            return None;
        }
        let d = &mut a.wallets.detail;
        let s = if self.target == Target::Remove {
            &mut d.queue.slider
        } else {
            &mut d.draft.as_mut()?.slider
        };
        // Rune updates callbacks between events. A fresh callback must
        // never inherit a gesture that began on another proposal.
        if s.bound.as_ref() != Some(self) {
            *s = State {
                bound: Some(self.clone()),
                ..State::default()
            };
        }
        Some(s)
    }

    fn confirm(&self, a: &mut App) {
        if !self.state(a).is_some_and(|s| s.completed) {
            return;
        }
        match self.target {
            Target::Broadcast => request(a, Action::Broadcast),
            Target::LargeFee(_, _) => request(a, Action::Review),
            Target::Leave(Leave::Edit) => edit(a),
            Target::Leave(Leave::Close) => close(a),
            Target::Remove => queue::discard(a),
        }
        if let Some(state) = self.state(a) {
            *state = State::default();
        }
    }
}

pub(super) fn control(a: &App, tk: &Tk, target: Target) -> El {
    let (key, label) = match target {
        Target::Broadcast => ("wd-send", "slideSend"),
        Target::LargeFee(_, _) => ("wd-review-fee", "slideFee"),
        Target::Leave(Leave::Edit) => ("wd-discard", "slideEdit"),
        Target::Leave(Leave::Close) | Target::Remove => ("wd-discard", "slideDiscard"),
    };
    let binding = Binding::current(a, target);
    let status = if target == Target::Remove {
        Some(&a.wallets.detail.queue.slider)
    } else {
        a.wallets.detail.draft.as_ref().map(|f| &f.slider)
    };
    let value = status
        .filter(|s| binding.is_some() && s.bound == binding)
        .map_or(0., |s| s.progress);
    let label = match target {
        Target::LargeFee(sat, _) => {
            crate::i18n::tr("connections:draft.slideFee", &[("fee", &sats(sat))])
        }
        _ => t(&format!("connections:draft.{label}")),
    };
    let caption = if value >= 0.96 {
        t(if status.is_some_and(|s| s.dragging) {
            "connections:draft.release"
        } else {
            "connections:draft.pressEnter"
        })
    } else {
        label.clone()
    };
    let h = tk.r(2.6);
    let w = tk.r(if matches!(target, Target::LargeFee(..)) {
        22.
    } else {
        18.
    });
    let accent = if matches!(target, Target::Broadcast | Target::LargeFee(..)) {
        tk.chart_btc
    } else {
        ui::red_text(tk)
    };
    let thumb = (w - h) * value;
    let mut rail = row()
        .key(key)
        .size(w, h)
        .center()
        .radius(h / 2.)
        .fill(accent.alpha(0.10))
        .border(1., accent.alpha(0.46))
        .clip_rounded(h / 2.)
        .role("slider")
        .label(label)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .range_value(f64::from(value) * 100., 0., 100.)
        .range_step(10.)
        .a11y_value(format!("{:.0}%", value * 100.))
        .help(t("connections:draft.slideHelp"))
        .child(
            rune::el()
                .absolute(0., 0.)
                .size(thumb + h / 2., h)
                .fill(accent.alpha(0.15))
                .inert(),
        )
        .child(text(caption).font(tk.tsm(600.)).color(tk.fg).inert())
        .child(
            row()
                .absolute(thumb + 3., 3.)
                .size(h - 6., h - 6.)
                .radius(h / 2.)
                .center()
                .fill(accent)
                .child(crate::ui::ic(
                    if value >= 0.96 {
                        &I::CHECK
                    } else {
                        &I::ARROW_RIGHT
                    },
                    tk.r(1.25),
                    rune::Color::BLACK,
                ))
                .inert(),
        );
    let Some(b) = binding else {
        return rail.disabled(true).focusable(false).opacity(0.55);
    };
    let (drag, step, lost) = (b.clone(), b.clone(), b.clone());
    rail = rail
        .on_drag(move |a: &mut App, d: &mut Drag, tx: &mut Tx| {
            let Some(s) = drag.state(a) else { return };
            let inside = !d.cancelled()
                && !d.escaped()
                && (-d.h * 0.35..=d.h * 1.35).contains(&d.y)
                && (-d.h * 0.25..=d.w + d.h * 0.35).contains(&d.x);
            if s.drag(d.phase, d.start_x, d.dx, d.w, d.h, inside) {
                drag.confirm(a);
            }
            tx.instant();
        })
        .on_step(move |a: &mut App, delta: i32, tx: &mut Tx| {
            if let Some(s) = step.state(a) {
                s.step(delta);
            }
            tx.instant();
        })
        .on_key(move |a: &mut App, k: &KeyEvent, tx: &mut Tx| {
            let Some(s) = b.state(a) else { return false };
            match k.key {
                Key::Left | Key::Down => s.step(-1),
                Key::Right | Key::Up => s.step(1),
                Key::Enter => {
                    if s.enter() {
                        b.confirm(a);
                    }
                }
                Key::Escape if s.progress > 0. => *s = State::default(),
                _ => return false,
            }
            tx.instant();
            true
        })
        .on_focus_change(move |a: &mut App, focused, _| {
            if !focused && let Some(s) = lost.state(a) {
                *s = State::default();
            }
        });
    rail
}

#[cfg(test)]
mod tests {
    use super::super::page::tests::{offline, payment};
    use super::*;

    fn confirmed_app() -> App {
        let mut a = payment();
        scene(&mut a, 3);
        let f = a.wallets.detail.draft.as_mut().unwrap();
        f.review.as_mut().unwrap()["psbt"] = json!([1]);
        a
    }

    #[test]
    fn large_fee_review_is_exact_local_and_ends_on_any_change() {
        for case in ["match", "fee", "outpoint", "payee", "rebuild", "hidden"] {
            let mut a = payment();
            scene_fees(&mut a, "batch");
            let f = a.wallets.detail.draft.as_ref().unwrap();
            let sat = quote::large_fee(f, "w").unwrap();
            assert_eq!(sat, 12630);
            let target = Target::LargeFee(sat, f.quote_serial);
            let binding = Binding::current(&a, target).unwrap();
            request(&mut a, Action::Review);
            assert!(a.pending.is_empty());
            binding.state(&mut a).unwrap().advance();
            assert!(binding.state(&mut a).unwrap().enter());
            let f = a.wallets.detail.draft.as_mut().unwrap();
            match case {
                "fee" => f.payment.rate = TextEdit::new("3.1"),
                "outpoint" => {
                    f.selected.pop_last();
                }
                "payee" => f.payment.payees[0].amount = TextEdit::new("777"),
                "rebuild" => f.quote_serial += 1,
                "hidden" => a.prefs.privacy = crate::app::Privacy::HideAll,
                _ => {}
            }
            binding.confirm(&mut a);
            assert_eq!(a.pending.len(), usize::from(case == "match"), "{case}");
            let f = a.wallets.detail.draft.as_ref().unwrap();
            assert_eq!(f.pending_large_fee, (case == "match").then_some(sat));
            assert!(f.review.is_none() && !f.sending);
        }
    }

    #[test]
    fn confirmation_is_bound_to_book_wallet_review_and_offline_state() {
        let mut a = confirmed_app();
        let original = Binding::current(&a, Target::Broadcast).unwrap();
        original.state(&mut a).unwrap().advance();
        a.wallets
            .detail
            .draft
            .as_mut()
            .unwrap()
            .review
            .as_mut()
            .unwrap()["confirmation"] = json!("changed");
        assert!(original.state(&mut a).is_none());
        let next = Binding::current(&a, Target::Broadcast).unwrap();
        assert!(!next.state(&mut a).unwrap().enter());
        next.confirm(&mut a);
        assert!(a.pending.is_empty());
        a.wallets.detail.dialogs += 1;
        a.wallets.detail.draft.as_mut().unwrap().serial += 1;
        assert!(next.state(&mut a).is_none());
        let binding = Binding::current(&a, Target::Broadcast).unwrap();
        binding.state(&mut a).unwrap().advance();
        assert!(binding.state(&mut a).unwrap().enter());
        offline(&mut a);
        binding.confirm(&mut a);
        request(&mut a, Action::Broadcast);
        assert!(a.pending.is_empty());
        assert!(Binding::current(&a, Target::Broadcast).is_none());
        a.reads.remove("ui.network.offline");
        a.book_generation += 1;
        assert!(binding.state(&mut a).is_none());
        a.book_generation -= 1;
        a.route = crate::app::Route("/connections/other".into());
        assert!(binding.state(&mut a).is_none());
    }

    #[test]
    fn queue_removal_is_bound_to_the_displayed_revision() {
        let mut a = payment();
        close(&mut a);
        let q = &mut a.wallets.detail.queue;
        q.saved = Some(json!({"revision":"before"}));
        q.removing = true;
        let old = Binding::current(&a, Target::Remove).unwrap();
        old.state(&mut a).unwrap().advance();
        a.wallets.detail.queue.saved = Some(json!({"revision":"after"}));
        old.confirm(&mut a);
        let new = Binding::current(&a, Target::Remove).unwrap();
        assert!(!new.state(&mut a).unwrap().enter());
        new.confirm(&mut a);
        assert!(a.pending.is_empty());
        new.state(&mut a).unwrap().advance();
        assert!(new.state(&mut a).unwrap().enter());
        new.confirm(&mut a);
        assert!(a.wallets.detail.queue.pending.is_some());
        new.confirm(&mut a);
        assert_eq!(a.pending.len(), 1);
    }

    fn runtime() -> rune::Runtime<App> {
        fn view(a: &App, _: &mut rune::Cx<App>) -> El {
            col()
                .w_full()
                .h_full()
                .center()
                .child(control(a, &a.tk(), Target::Broadcast))
        }
        let size = (640., 240.);
        let mut rt = rune::App::new(rune::AppSpec::new("slide", size, confirmed_app, view))
            .headless_runtime(size, rune::Env::new(true, 1.));
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        rt
    }

    #[test]
    fn native_pointer_requires_a_deliberate_drag_and_releases_once() {
        let mut rt = runtime();
        let [x, y, w, h] = rt
            .elements()
            .iter()
            .find(|e| e.key.as_deref() == Some("wd-send"))
            .unwrap()
            .rect;
        let left = x + h / 2.;
        let right = x + w - h / 2.;
        let y = y + h / 2.;
        for (start, end) in [(right, right), (x + w * 0.52, right), (left, x + w * 0.86)] {
            rt.pointer_move(start, y);
            rt.pointer_down(start, y);
            rt.pointer_move(end, y);
            rt.frame(1. / 60.);
            rt.pointer_up(end, y);
            rt.frame(1. / 60.);
            assert!(rt.state.pending.is_empty());
        }
        rt.pointer_move(left, y);
        rt.pointer_down(left, y);
        for i in 1..=15 {
            rt.pointer_move(left + (right - left) * i as f32 / 15., y);
            rt.frame(1. / 60.);
        }
        assert!(rt.state.pending.is_empty());
        rt.pointer_up(right, y);
        rt.frame(1. / 60.);
        assert!(rt.state.wallets.detail.draft.as_ref().unwrap().sending);
        assert_eq!(rt.state.pending.len(), 1);
    }

    #[test]
    fn native_keyboard_needs_ten_steps_and_separate_enter() {
        let mut rt = runtime();
        rt.update(|_, tx| tx.focus("wd-send", false));
        rt.frame(1. / 60.);
        for key in std::iter::once(Key::Enter).chain(std::iter::repeat_n(Key::Right, 10)) {
            rt.key(KeyEvent {
                key,
                mods: Default::default(),
            });
            rt.frame(1. / 60.);
            assert!(rt.state.pending.is_empty());
        }
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Default::default(),
        });
        rt.frame(1. / 60.);
        assert_eq!(rt.state.pending.len(), 1);
        assert!(rt.state.wallets.detail.draft.as_ref().unwrap().sending);
    }

    #[test]
    fn track_click_incomplete_backtrack_and_cancel_are_safe() {
        for (start, dx, up, inside, ok) in [
            (240., 0., 0., true, false),
            (120., 200., 200., true, false),
            (20., 150., 200., true, false),
            (20., 200., 150., true, false),
            (20., 200., 200., false, false),
            (20., 200., 200., true, true),
        ] {
            let mut s = State::default();
            assert!(!s.drag(Phase::Down, start, 0., 240., 40., true));
            assert!(!s.drag(Phase::Move, start, dx, 240., 40., true));
            assert!(!s.enter());
            assert_eq!(s.drag(Phase::Up, start, up, 240., 40., inside), ok);
            assert!(!s.drag(Phase::Up, start, up, 240., 40., inside));
        }
    }

    #[test]
    fn keyboard_confirmation_needs_full_travel_and_enter() {
        let mut s = State::default();
        for _ in 0..10 {
            assert!(!s.enter());
            s.step(1);
        }
        assert!(!s.completed());
        s.step(-1);
        assert!(!s.enter());
        s.step(100);
        assert!(s.enter());
    }
}
