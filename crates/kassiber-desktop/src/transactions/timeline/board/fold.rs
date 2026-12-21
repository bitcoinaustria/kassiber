//! Fold a span of wallet lanes around one stationary endpoint. Drawing and
//! hit-testing use the same positions, including during the return animation.
use super::{Cell, Link};
use crate::app::App;
use rune::{El, Tx};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    link: Link,
    here: Cell,
    first: usize,
}

#[derive(Default)]
pub(in crate::transactions) struct Fold {
    hover: Option<Target>,
    crossing: bool,
    focus: Option<Target>,
    active: Option<Target>,
    progress: f32,
    last: f64,
}

pub(super) fn watch(node: El, link: Link, here: Cell, first: usize) -> El {
    let target = Target { link, here, first };
    node.hover_delays(Duration::from_millis(135), Duration::from_millis(180))
        .on_hover_change(move |a: &mut App, inside, tx: &mut Tx| {
            let fold = &mut a.txs.timeline.fold;
            if inside {
                fold.hover = Some(target);
            } else if fold.hover == Some(target) {
                fold.hover = None;
            }
            fold.start(tx);
        })
        .on_focus_change(move |a: &mut App, inside, tx: &mut Tx| {
            let fold = &mut a.txs.timeline.fold;
            if inside && tx.focus_visible() {
                fold.focus = Some(target);
            } else if fold.focus == Some(target) {
                fold.focus = None;
            }
            fold.start(tx);
        })
}

impl Fold {
    // The gap has no button or action. Only a pointer that has already
    // opened this route can keep it open while following the arrow.
    pub(super) fn bridge(node: El, link: Link) -> El {
        node.hover_delays(Duration::ZERO, Duration::from_millis(160))
            .on_hover_change(move |a: &mut App, inside, tx: &mut Tx| {
                let fold = &mut a.txs.timeline.fold;
                if fold.active.is_some_and(|t| t.link == link) {
                    fold.crossing = inside;
                    fold.start(tx);
                }
            })
    }

    fn start(&mut self, tx: &mut Tx) {
        self.last = tx.clock();
        tx.wake_after(Duration::ZERO);
    }

    pub(in crate::transactions) fn clear(&mut self) -> bool {
        let changed = self.active.is_some();
        *self = Self::default();
        changed
    }

    pub(in crate::transactions) fn poll(&mut self, tx: &mut Tx, reduced: bool) -> bool {
        if !tx.focus_visible() {
            self.focus = None;
        }
        let crossing = self.active.filter(|_| self.crossing);
        let wanted = self.focus.or(self.hover).or(crossing);
        let Some(active) = self.active.or(wanted) else {
            return false;
        };
        // Moving onto the other end of the same arrow keeps the original
        // anchor. Changing routes always restores the old lanes first.
        let closing = wanted.is_some_and(|t| t.link == active.link && t.first == active.first);
        let goal = if closing { 1. } else { 0. };
        if closing && self.progress == goal {
            return false;
        }
        let dt = (tx.clock() - self.last).max(0.) as f32;
        self.last = tx.clock();
        self.progress = if reduced {
            goal
        } else if closing {
            (self.progress + dt / 0.235).min(1.)
        } else {
            (self.progress - dt / 0.18).max(0.)
        };
        if !closing {
            self.crossing = false;
        }
        self.active = if !closing && self.progress == 0. {
            wanted
        } else {
            Some(active)
        };
        if self.progress != goal || (!closing && self.active.is_some()) {
            tx.wake_after(Duration::ZERO);
        }
        true
    }

    pub(super) fn layout(
        &self,
        board: &super::Board<'_>,
        links: &std::collections::BTreeMap<Cell, Link>,
    ) -> Layout {
        let Some(t) = self.active.filter(|t| {
            !board.hide && t.first == board.first && links.get(&t.here) == Some(&t.link)
        }) else {
            return Layout::default();
        };
        let other = t.link.other(t.here);
        let anchor = board.lanes.binary_search(&t.here.lane).unwrap();
        let peer = board.lanes.binary_search(&other.lane).unwrap();
        let p = self.progress;
        Layout {
            low: anchor.min(peer),
            high: anchor.max(peer),
            anchor_below: anchor > peer,
            amount: p * p * (3. - 2. * p),
            link: Some(t.link),
        }
    }
}

#[derive(Default)]
pub(super) struct Layout {
    low: usize,
    high: usize,
    anchor_below: bool,
    pub(super) amount: f32,
    pub(super) link: Option<Link>,
}

impl Layout {
    pub(super) fn compression(&self) -> f32 {
        if self.high > self.low + 1 {
            self.amount
        } else {
            0.
        }
    }

    // All coordinates are in lane pitches. Boundaries within the fold
    // converge to a single separator. Outside rows translate as a block.
    pub(super) fn boundary(&self, n: usize) -> f32 {
        let start = self.low + 1;
        let end = self.high.max(start);
        let at = n.clamp(start, end);
        let anchor = if self.anchor_below { end } else { start };
        n as f32 + (anchor as f32 - at as f32) * self.amount
    }
    pub(super) fn opacity(&self, i: usize) -> f32 {
        if self.low < i && i < self.high {
            (1. - self.amount * 2.5).max(0.)
        } else {
            1.
        }
    }
}
