//! A loan is a separate row, never a wallet transfer. Only the filtered
//! calendar determines which payments belong in the visible columns.
use super::{App, Board, Column, El, I, TxUi, el, row, t, tc, text, ui};
use crate::transactions::loans::{self, Kind};
use std::collections::{BTreeMap, BTreeSet};

// Group -> column -> chronological positions. A movement spanning two
// wallet lanes still has only one position in its pledge.
type Tracks = BTreeMap<usize, BTreeMap<usize, BTreeSet<usize>>>;

fn tracks(ui: &TxUi, columns: &[Column]) -> Tracks {
    let mut tracks = Tracks::new();
    let remote = ui.timeline.remote().is_some();
    for (col, column) in columns.iter().enumerate() {
        let mut add = |id: &str| {
            if let Some(&(group, leg)) = ui.loans.positions.get(id) {
                tracks
                    .entry(group)
                    .or_default()
                    .entry(col)
                    .or_default()
                    .insert(leg);
            }
        };
        if remote {
            for id in &column.collateral {
                add(id);
            }
        } else {
            for activity in column.lanes.values() {
                for &i in &activity.rows {
                    add(&ui.rows[i].id);
                }
            }
        }
    }
    tracks
}

impl Board<'_> {
    pub(super) fn loan_rows(&self) -> Option<(El, f32)> {
        if !self.show_loans || self.ui.loans.positions.is_empty() {
            return None;
        }
        let tracks = tracks(self.ui, self.columns);
        if tracks.is_empty() {
            return None;
        }
        let tk = self.tk;
        let height = tk.r(2.5);
        let limit = tracks.len().min(4) as f32 * height;
        let mut rows = rune::col()
            .key("history-loans")
            .w_full()
            .h(limit)
            .role("region")
            .label(t("transactions:loans.title"));
        if tracks.len() > 4 {
            rows = rows.focusable(true).scroll(rune::ScrollSpec {
                stick_bottom: false,
            });
        }
        let w = self.card_w();
        let x = |col| self.card_x(col);
        for (i, cells) in tracks {
            let group = &self.ui.loans.groups[i];
            let name = group.label();
            let header = row()
                .w(self.label_w)
                .px(tk.r(0.625))
                .center_y()
                .gap(tk.r(0.375))
                .child(ui::ic(&I::COINS, tk.r(0.875), tk.muted_fg))
                .child(
                    text(name.clone())
                        .font(tk.txs(500.))
                        .color(tk.fg)
                        .shrink()
                        .min_w(0.)
                        .truncate_middle()
                        .help_when_truncated(name.clone()),
                );
            let mut strip = el()
                .size(self.width - self.label_w, height)
                .clip_rounded(0.);
            if let Some((&first, &last)) = cells
                .keys()
                .next()
                .zip(cells.keys().next_back())
                .filter(|(a, b)| a != b)
            {
                strip = strip.child(
                    el().absolute(x(first) + w / 2., height / 2.)
                        .size(x(last) - x(first), 1.)
                        .fill(tk.muted_fg.alpha(0.55))
                        .inert(),
                );
            }
            for (col, legs) in cells {
                let leg = &group.history[*legs.first().unwrap()];
                let id = leg.transaction.clone();
                let (title, ink) = if legs.len() > 1 {
                    (tc("transactions:loans.count", legs.len(), &[]), tk.sky.text)
                } else {
                    (
                        leg.kind.label(),
                        if leg.kind == Kind::Return {
                            tk.good.text
                        } else {
                            tk.warn.text
                        },
                    )
                };
                let help = format!("{name} · {} · {title}", self.labels[col]);
                let generation = self.ui.generation;
                let version = self.ui.timeline.index_version;
                let snapshot = self.ui.loans.version;
                let h = tk.r(1.75);
                strip = strip.child(
                    row()
                        .key(format!("history-loan-{i}-{}", self.first + col))
                        .absolute(x(col), (height - h) / 2.)
                        .size(w, h)
                        .center()
                        .px(tk.r(0.25))
                        .radius(tk.r(0.375))
                        .fill(tk.card.mix(ink, 0.10))
                        .hover(ink.alpha(0.12))
                        .focus_highlight(ink.alpha(0.18))
                        .role("button")
                        .cursor(rune::Cursor::Pointer)
                        .focusable(true)
                        .label(help.clone())
                        .help(help)
                        .child(
                            text(title)
                                .font(self.value_font())
                                .color(ink)
                                .min_w(0.)
                                .shrink()
                                .truncate(),
                        )
                        .on_press(move |a: &mut App| {
                            if a.route.path() == "/transactions"
                                && a.txs.timeline.open
                                && !a.txs.expanded
                                && !a.txs.refreshing
                                && a.txs.generation == generation
                                && a.txs.timeline.index_version == version
                                && a.txs.loans.version == snapshot
                            {
                                loans::open_payment(a, &id, &legs);
                            }
                        }),
                );
            }
            rows = rows.child(
                row()
                    .key(format!("history-pledge-{}-{i}", self.ui.loans.version))
                    .w_full()
                    .h(height)
                    .center_y()
                    .child(header)
                    .child(strip),
            );
        }
        Some((
            rune::col()
                .w_full()
                .child(ui::hairline(tk.border))
                .child(rows),
            limit,
        ))
    }
}
