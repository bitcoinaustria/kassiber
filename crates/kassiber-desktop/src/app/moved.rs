//! The book moved under something the user has open.
//!
//! First it is avoided: Kassiber's own syncs wait while the user confirms something
//! ([`App::user_decides`]). What still moves is read again by itself, with the user's input kept
//! ([`Moved`]). Nothing is ever applied without a new press.
use super::App;
use crate::{i18n::t, theme::Tk};
use rune::{El, Tx, text};

/// How long an open step may hold Kassiber's own work back. One left open for the night must not
/// keep the wallets old.
const HOLD: f64 = 900.0;

/// How often an open step was read again by itself, and whether the result the user pressed on
/// was replaced, which the step then says.
#[derive(Clone, Copy, Debug, Default)]
pub struct Moved {
    pub checks: u8,
    pub replaced: bool,
}

impl Moved {
    /// Reads again by itself, a few times. The user still presses for the new result.
    pub fn again(&mut self, pressed: bool) -> bool {
        const CHECKS: u8 = 3;
        self.replaced |= pressed;
        self.checks = self.checks.saturating_add(1);
        self.checks <= CHECKS
    }

    /// The result the user pressed on is gone; the shown one is new and waits for a press.
    pub fn note(&self, tk: &Tk) -> Option<El> {
        self.replaced.then(|| {
            text(t("journals:quarantine.fix.updated"))
                .font(tk.tsm(400.0))
                .color(tk.fg)
                .role("status")
                .wrap()
        })
    }
}

impl App {
    /// Something open waits for the user's yes to a state of the book.
    fn deciding(&self) -> bool {
        let answers = self.route.path() == "/transactions" && self.txs.answering();
        answers
            || self.settings.backup.preview.is_some()
            || self.reports.books.confirming()
            || self.review.rv.fix.is_some()
            || self.review.rv.prop.is_some()
            || self.custody.comps.confirm.is_some()
            || self.custody.payments.confirming()
            || crate::wallets::private_dialog_open(self)
    }

    /// Whether a sync of Kassiber's own has to wait for the user.
    pub(crate) fn user_decides(&mut self, tx: &mut Tx) -> bool {
        if !self.deciding() {
            self.decides_since = None;
            return false;
        }
        let until = *self.decides_since.get_or_insert(self.clock) + HOLD;
        let waits = self.clock < until;
        if waits {
            tx.wake_at(until);
        }
        waits
    }
}
