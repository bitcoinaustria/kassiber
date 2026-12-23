//! Plan a sale (`stats: planSale`), optional and off by default: how much of the stack sells
//! tax-free where the book's rules know such a part, else an invitation. It reads the
//! Overview's own split (`taxFreeBalance`) and starts no calculation; a click opens the
//! planner (`crate::reports::plan`).

use rune::{El, col, text};

use super::grid::frame::{self, Slot};
use super::holdings_model as hm;
use super::stats::mask;
use crate::app::App;
use crate::i18n::t;
use crate::model::Snapshot;
use crate::reports::plan;
use crate::theme::Tk;
use crate::ui::sensitive;

pub fn title() -> String {
    t("nav:book.planSale")
}
pub fn description() -> String {
    t("overview:widgets.sale.description")
}

fn figure_h(tk: &Tk) -> f32 {
    frame::figure(tk, 1.75).size * 1.15 + frame::label(tk).size * 1.5
}

/// The content height: the figure and its line, and the bar.
pub fn natural(tk: &Tk) -> f32 {
    figure_h(tk) + tk.r(1.0) + tk.r(0.75)
}

pub fn body(app: &App, tk: &Tk, s: &Snapshot, x: &hm::Extras, slot: &Slot) -> El {
    let hide = app.prefs.hide_sensitive();
    let split = plan::split(app);
    let waiting = x
        .tax_free
        .as_ref()
        .is_some_and(|split| split.status() != "current");
    let (amount, line) = match split {
        Some((free, _)) => (free, t("overview:widgets.sale.taxFree")),
        None if waiting => {
            return frame::empty(
                tk,
                slot.key("sale-waiting"),
                t("overview:widgets.tax.taxFreeNeedsJournals"),
            );
        }
        None => (
            hm::display_balance_btc(s, x).max(0.0),
            t("overview:widgets.sale.hint"),
        ),
    };
    let mut body = col()
        .key(slot.key("sale"))
        .w_full()
        .h_full()
        .min_h(0.0)
        .justify_between()
        .child(
            col()
                .w_full()
                .min_w(0.0)
                .child(
                    sensitive(
                        mask(plan::short_btc(amount), hide),
                        frame::figure(tk, 1.75),
                        tk.fg,
                        hide,
                    )
                    .truncate(),
                )
                .child(text(line).font(frame::label(tk)).color(tk.muted_fg).wrap()),
        );
    if let Some((free, taxed)) = split.filter(|_| !app.prefs.hide_shares()) {
        body = body.child(plan::split_bar(tk, free, taxed, tk.r(0.75)));
    }
    body
}
