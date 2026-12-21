//! Filtered local history with a calendar overview and bounded detail reads.
mod board;
mod calendar;
pub(super) use calendar::{poll, reply};
mod index;
mod navigation;
mod overview;
#[cfg(test)]
use navigation::prefetch;

use std::cell::OnceCell;
use std::collections::BTreeSet;

use rune::{El, Tx, col, row, text};

use super::model::Row;
use super::{ListState, TxUi, table};
use crate::app::App;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::{
    self,
    button::{Size, Variant, button},
    reveal::Reveal,
};

use index::{Activity, Index, Scale, Slot};

const GRID: &str = "history-grid";

#[derive(Default)]
pub(super) struct Timeline {
    pub open: bool,
    scale: Scale,
    zoom: i8,
    wheel_delta: f32,
    index: OnceCell<Index>,
    // Calendar and label anchors survive late imports, page overlaps and reordering.
    start: Option<Slot>,
    fraction: f32,
    drag: Option<(Slot, f32, f32)>,
    visible: std::cell::Cell<usize>,
    index_version: u64,
    focus_version: u64,
    selected: Option<(Slot, String)>,
    event_pos: usize,
    calendar: Option<calendar::Calendar>,
    pending_jump: Option<(Slot, bool)>,
    table_filter: Option<(String, Vec<String>)>,
}

pub(super) fn showing_single_row(ui: &TxUi) -> bool {
    ui.timeline
        .table_filter
        .as_ref()
        .is_some_and(|(id, _)| ui.filters.txids == [id.as_str()])
}

pub(super) fn restore_filter(a: &mut App) {
    if let Some((id, previous)) = a.txs.timeline.table_filter.take()
        && a.txs.filters.txids == [id]
    {
        a.txs.filters.txids = previous;
        super::changed(a);
    }
}

impl Timeline {
    fn remote(&self) -> Option<&calendar::Calendar> {
        self.calendar.as_ref().filter(|c| c.ready)
    }

    fn rows<'a>(&'a self, ui: &'a TxUi) -> &'a [Row] {
        self.remote()
            .map_or(ui.rows.as_slice(), |c| c.previews.as_slice())
    }

    fn target(&mut self, slot: Slot, wallet: String, pos: usize, gaps: bool) {
        if wallet.is_empty() && self.remote().is_some() {
            self.jump(slot);
            self.pending_jump = Some((slot, gaps));
        } else {
            self.select(slot, wallet, pos);
        }
    }

    fn next_review(&self, index: &Index, gaps: bool) -> Option<(Slot, String, usize)> {
        if let Some(selection) = &self.selected
            && let Some(next) = self
                .remote()
                .and_then(|c| c.next_event(selection, self.event_pos, gaps))
        {
            return Some((selection.0, selection.1.clone(), next));
        }
        index.next_review(self.selected.as_ref(), self.event_pos, gaps)
    }

    pub fn invalidate(&mut self) {
        self.index.take();
        self.index_version = super::next_version();
    }

    fn index<'a>(&'a self, ui: &TxUi) -> &'a Index {
        self.index.get_or_init(|| match self.remote() {
            Some(c) => c.index(self.scale),
            None => Index::build(&ui.rows, &ui.filtered, self.scale),
        })
    }

    // Prepending older rows inside the selected day must not change the
    // transaction a review jump points at. Row indices survive an append.
    pub(super) fn selected_event(&self) -> Option<usize> {
        if self.remote().is_some() {
            return None;
        }
        self.activity()?.rows.get(self.event_pos).copied()
    }

    fn activity(&self) -> Option<&Activity> {
        let (slot, wallet) = self.selected.as_ref()?;
        let index = self.index.get()?;
        let column = index.columns.binary_search_by_key(slot, |c| c.slot).ok()?;
        let lane = index.wallets.binary_search(wallet).ok()?;
        index.columns[column].lanes.get(&lane)
    }

    pub(super) fn restore_event(ui: &mut TxUi, row: usize) {
        let h = &ui.timeline;
        h.index(ui);
        if let Some(activity) = h.activity()
            && let Ok(pos) = activity
                .rows
                .binary_search_by_key(&(&ui.rows[row].date, &ui.rows[row].id), |&i| {
                    (&ui.rows[i].date, &ui.rows[i].id)
                })
        {
            ui.timeline.event_pos = pos;
        }
    }

    fn select(&mut self, slot: Slot, wallet: String, pos: usize) {
        self.jump(slot);
        if let Some(c) = &mut self.calendar {
            c.wanted = None;
        }
        self.focus_version = super::next_version();
        self.selected = Some((slot, wallet));
        self.event_pos = pos;
    }

    fn set_zoom(&mut self, zoom: i8, first: Option<usize>) {
        self.zoom = zoom;
        self.fraction = 0.;
        self.wheel_delta = 0.;
        if let Some(col) = first.and_then(|n| self.index.get()?.columns.get(n)) {
            self.start = Some(col.slot);
        }
    }

    // Board clicks toggle the drilldown. Explicit review jumps always open it.
    fn toggle_cell(&mut self, slot: Slot, wallet: &str, pos: usize) {
        self.pending_jump = None;
        if let Some(c) = &mut self.calendar {
            c.wanted = None;
        }
        if self
            .selected
            .as_ref()
            .is_some_and(|(s, w)| *s == slot && w == wallet)
        {
            self.selected = None;
            self.event_pos = 0;
        } else {
            self.focus_version = super::next_version();
            self.selected = Some((slot, wallet.to_owned()));
            self.event_pos = pos;
        }
    }
}

pub(super) fn toggle(app: &App, tk: &Tk) -> El {
    let open = app.txs.timeline.open;
    let (glyph, name) = if open {
        (&I::LIST, t("transactions:timeline.table"))
    } else {
        (&I::HISTORY, t("transactions:timeline.title"))
    };
    ui::icon_button(tk, "history-toggle", glyph, &name).on_press(|a: &mut App, tx: &mut Tx| {
        let ui = &mut a.txs;
        ui.timeline.open = !ui.timeline.open;
        if !ui.timeline.open {
            ui.timeline.calendar = None;
            ui.timeline.invalidate();
        }
        ui.popup = None;
        ui.visible_end = None;
        tx.scroll_to_instant("app-main", 0.0, 0.0);
    })
}

fn caption(tk: &Tk, label: String) -> El {
    text(label).font(tk.txs(400.0)).color(tk.muted_fg)
}

fn controls(tk: &Tk) -> El {
    row()
        .w_full()
        .min_w(0.)
        .flex_wrap()
        .gap(tk.r(0.5))
        .center_y()
        .justify_between()
}

fn scales(tk: &Tk, selected: Scale) -> El {
    let items = [
        (Scale::Year, "history-year", t("transactions:timeline.year")),
        (
            Scale::Month,
            "history-month",
            t("transactions:timeline.month"),
        ),
        (Scale::Day, "history-day", t("transactions:timeline.day")),
    ]
    .into_iter()
    .map(|(scale, key, label)| {
        ui::segment(tk, key, label, scale == selected).on_press(move |a: &mut App| {
            let h = &mut a.txs.timeline;
            if h.scale != scale {
                *h = Timeline {
                    open: true,
                    scale,
                    zoom: h.zoom,
                    start: h
                        .selected
                        .as_ref()
                        .map(|(slot, _)| *slot)
                        .or(h.start)
                        .map(|s| s.at_scale(scale)),
                    ..Default::default()
                };
            }
        })
    })
    .collect();
    ui::segmented(tk, items)
}

fn capacity(width: f32, label: f32, minimum: f32) -> usize {
    ((width - label) / minimum).clamp(1., 12.) as usize
}

fn min_column(tk: &Tk, zoom: i8) -> f32 {
    tk.r(match zoom {
        -1 => 7.5,
        1 => 15.,
        _ => 10.,
    })
}

pub(super) fn view(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let ui = &app.txs;
    let h = &ui.timeline;
    let hide = app.prefs.hide_sensitive();
    let mut card = col()
        .key("txs-history")
        // A column removed during keyboard navigation would otherwise keep
        // painting its unmasked labels if privacy changes mid-fade.
        .instant_changes()
        .transition(rune::Transition::none())
        .w_full()
        .min_w(0.)
        .gap(tk.r(0.65))
        .reveal_group();
    if app.prefs.hide_shares() {
        return card.child(
            caption(tk, t("transactions:timeline.hidden"))
                .wrap()
                .w_full(),
        );
    }
    let width = ui::table::viewport_w(GRID).unwrap_or(tk.r(60.));
    let total = h.remote().map_or(ui.filtered.len(), |c| c.total);
    let ready = !ui.refreshing && ui.list == ListState::Ready && total > 0;
    let mut header = controls(tk)
        .key("history-toolbar")
        .role("toolbar")
        .label(t("transactions:timeline.title"))
        .child(scales(tk, h.scale).help(t("transactions:timeline.legend")));
    let wide = width >= tk.r(36.);
    if ready && wide {
        header = header.child(board::zoom_controls(tk, h));
    }
    let mut actions = row().gap(tk.r(0.5)).center_y().flex_wrap();
    if ready {
        actions = actions.child(board::tools(tk, h, h.index(ui), hide));
    }
    if !hide {
        actions = actions.child(table::filters_menu(app, tk, layer));
    }
    card = card.child(header.child(actions));
    if !hide && let Some(chips) = table::chips(app, tk) {
        let mut filters = row().w_full().gap(tk.r(0.5)).center_y().child(chips);
        if ui.filters.active_count() > 1 {
            filters = filters.child(table::clear_filters(tk));
        }
        card = card.child(filters);
    }
    if matches!(ui.list, ListState::Failed(_)) && !ui.refreshing {
        return card.child(
            controls(tk)
                .child(caption(tk, t("transactions:route.unavailable.title")).role("alert"))
                .child(
                    button(
                        tk,
                        "history-retry",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t("common:actions.retry"),
                        true,
                    )
                    .on_press(|a: &mut App| a.txs.list_key.clear()),
                ),
        );
    }
    if ui.refreshing || ui.list != ListState::Ready {
        return card.child(caption(tk, t("transactions:table.virtual.refreshing")));
    }
    if h.calendar.as_ref().is_some_and(|c| c.failed) {
        return card.child(
            controls(tk)
                .child(caption(tk, t("transactions:route.unavailable.title")).role("alert"))
                .child(
                    button(
                        tk,
                        "history-retry-summary",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t("common:actions.retry"),
                        true,
                    )
                    .on_press(|a: &mut App| {
                        a.txs.timeline.calendar = None;
                        a.txs.timeline.invalidate();
                    }),
                ),
        );
    }
    if h.calendar.as_ref().is_some_and(|c| !c.ready && !c.fallback) {
        return card.child(caption(tk, t("transactions:table.virtual.refreshing")).role("status"));
    }
    let count = if h.remote().is_some() {
        tc("transactions:timeline.events", total, &[])
    } else if ui.has_more && ui.loading_more {
        tc(
            "transactions:table.virtual.loadingMoreInline",
            ui.filtered.len(),
            &[],
        )
    } else if ui.has_more {
        tc("transactions:timeline.partial", ui.filtered.len(), &[])
    } else {
        tc("transactions:timeline.events", ui.filtered.len(), &[])
    };
    let mut scope = row()
        .key("history-scope")
        .min_w(0.)
        .flex_wrap()
        .center_y()
        .gap(tk.r(0.5))
        .child(
            caption(tk, format!("{count} · UTC"))
                .role("status")
                .wrap()
                .shrink(),
        );
    if ui.has_more && ui.more_failed && !ui.loading_more {
        scope = scope.child(
            button(
                tk,
                "history-retry-more",
                Variant::Outline,
                Size::Xs,
                None,
                &t("common:actions.retry"),
                true,
            )
            .on_press(super::load_more),
        );
    }
    if total == 0 {
        return if ui.has_more && h.remote().is_none() {
            card.child(scope)
        } else {
            card.child(caption(tk, t("transactions:table.empty")).wrap().w_full())
        };
    }
    let index = h.index(ui);
    let label_w = tk.r(if wide { 8. } else { 7. });
    let min_w = min_column(tk, h.zoom);
    let visible = capacity(width, label_w, min_w).min(index.columns.len());
    h.visible.set(visible);
    let position = h.position(index, visible);
    let first = position.floor() as usize;
    let end = (position.ceil() as usize + visible).min(index.columns.len());
    let cols = &index.columns[first..end];
    let lanes = cols
        .iter()
        .flat_map(|c| c.lanes.keys().copied())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let mut navigation = controls(tk).child(scope);
    if !wide {
        navigation = navigation.child(board::zoom_controls(tk, h));
    }
    if index.columns.len() > visible {
        card = card.child(overview::strip(tk, h, index, first..end, width, hide));
    }
    if lanes.is_empty() {
        return card
            .child(
                col()
                    .key(GRID)
                    .w_full()
                    .min_h(tk.r(15.))
                    .center()
                    .child(caption(tk, t("transactions:table.virtual.refreshing")).role("status")),
            )
            .child(navigation);
    }
    let grid_w = width.max(label_w + min_w);
    let cell_w = (grid_w - label_w) / visible as f32;
    let labels: Vec<_> = cols
        .iter()
        .enumerate()
        .map(|(i, c)| {
            if hide {
                tr(
                    "transactions:timeline.period",
                    &[("n", &(first + i + 1).to_string())],
                )
            } else {
                let label = c.slot.label(h.scale);
                if first + i > 0
                    && c.slot
                        .follows_gap(index.columns[first + i - 1].slot, h.scale)
                {
                    format!("… {label}")
                } else {
                    label
                }
            }
        })
        .collect();
    let mut board = board::Board {
        ui,
        tk,
        hide,
        index,
        first,
        offset: position.fract() * cell_w,
        columns: cols,
        lanes: &lanes,
        labels: &labels,
        width: grid_w,
        label_w,
        cell_w,
        node_limit: tk.r(17.),
    };
    board.fit_amounts();
    board.offset = position.fract() * board.cell_w;
    board.width = board.width.max(label_w + board.cell_w * visible as f32);
    let (graph, details) = board.render();
    card = card
        .child(col().key(GRID).w_full().min_w(0.).child({
            let plot = navigation::interactive_plot(graph, &board, width, visible);
            if board.width > width + 0.5 {
                ui::table::hscroll(
                    "history-wide-amount",
                    t("transactions:timeline.title"),
                    board.width,
                    plot,
                )
            } else {
                plot
            }
        }))
        .child(navigation);
    if let Some(list) = details {
        card = card.child(list.key("history-selection"));
    }
    card
}

fn description(r: &Row, hide: bool) -> String {
    let mut parts = vec![r.flow.label(), r.status.label()];
    if !hide {
        if matches!(Slot::new(&r.date, Scale::Day), Slot::Dated(_)) {
            parts.insert(0, r.date.clone());
        }
        parts.push(r.payment_method.clone());
        parts.push(board::amount(r, None));
        let title = r.title();
        parts.push(if title.trim().is_empty() {
            t("transactions:timeline.unknown")
        } else {
            title
        });
        parts.push(crate::format::compact_id(&r.txn_id));
    }
    parts.retain(|p| !p.is_empty());
    parts.join(" · ")
}

fn events(ui: &TxUi, tk: &Tk, activity: &Activity, heading: &str, hide: bool) -> El {
    let header = controls(tk)
        .child(
            text(heading.to_owned())
                .font(tk.tsm(600.))
                .color(tk.fg)
                .truncate()
                .shrink()
                .help_when_truncated(heading.to_owned()),
        )
        .child(caption(
            tk,
            tc("transactions:timeline.events", activity.total, &[]),
        ));
    let mut list = col().w_full().gap(tk.r(0.375)).child(header);
    if activity.total <= 4 {
        for pos in 0..activity.total {
            list = list.child(event_row(ui, tk, pos, hide));
        }
        return list;
    }
    let pos = ui.timeline.event_pos.min(activity.total - 1);
    // Keep dense intervals usable in a tall window. Measure from the page
    // origin so scrolling the page itself cannot resize the nested list.
    let row_h = tk.r(2.25);
    let list_h = match (
        rune::memo::layout_size("app-main"),
        rune::memo::layout("txs-page"),
        rune::memo::layout("history-event-scroll"),
    ) {
        (Some([_, height]), Some([_, page_y, ..]), Some([_, list_y, ..])) => {
            (height - (list_y - page_y) - tk.page_pad())
                .clamp(4. * row_h, activity.total as f32 * row_h)
        }
        _ => 5. * row_h,
    };
    let tk_row = tk.clone();
    let remote = ui.timeline.remote().is_some();
    let rows = col()
        .key("history-event-rows")
        .w_full()
        .growth(rune::GrowthSpec::default())
        .virtual_rows(
            activity.total,
            row_h,
            move |a: &App, pos| {
                let key = if remote {
                    pos
                } else {
                    a.txs
                        .timeline
                        .activity()
                        .and_then(|a| a.rows.get(pos))
                        .copied()
                        .unwrap_or(pos)
                };
                format!("history-event-{key}").into()
            },
            move |a: &App, pos| event_row(&a.txs, &tk_row, pos, a.prefs.hide_sensitive()),
        )
        .virtual_rows_version((
            ui.generation,
            ui.timeline.index_version,
            &ui.timeline.selected,
        ))
        .virtual_overscan(0.5, 0.25)
        .on_visible_rows(|a: &mut App, r: std::ops::Range<usize>| {
            let h = &mut a.txs.timeline;
            let Some(c) = &mut h.calendar else {
                return false;
            };
            if h.selected.is_none() || r.is_empty() {
                return false;
            }
            let center = r.start + r.len() / 2;
            if c.wanted == Some(center) {
                return false;
            }
            c.wanted = Some(center);
            true
        });
    let target = if remote { pos } else { activity.rows[pos] };
    let focus = ui.timeline.focus_version;
    list.child(
        col()
            .key("history-event-scroll")
            .w_full()
            .h(list_h)
            .role("region")
            .label(heading.to_owned())
            .focusable(true)
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            })
            .child(rows),
    )
    .child(
        rune::el()
            .absolute(0., 0.)
            .size(0., 0.)
            .key(format!("history-focus-{focus}-{target}"))
            .on_mount(move |_: &mut App, tx| {
                tx.scroll_center_in_instant(
                    "history-event-scroll",
                    format!("history-event-{target}"),
                );
            }),
    )
}

// Rune can remount a virtual row without running the surrounding view.
fn selected_row(ui: &TxUi, pos: usize) -> Option<&Row> {
    let h = &ui.timeline;
    let activity = h.activity()?;
    if let Some(c) = h.remote() {
        if let Some(row) = c.event(h.selected.as_ref()?, pos) {
            return Some(row);
        }
        if pos == activity.first_gap.unwrap_or(0) {
            return c.previews.get(*activity.rows.first()?);
        }
        return None;
    }
    ui.rows.get(*activity.rows.get(pos)?)
}

fn event_row(ui: &TxUi, tk: &Tk, pos: usize, hide: bool) -> El {
    let mut list = col().w_full().py(tk.r(0.19)).gap(tk.r(0.375));
    let Some(r) = selected_row(ui, pos) else {
        return list.h(tk.r(2.25)).justify_center().child(
            row()
                .w(tk.r(12.))
                .h(tk.r(0.5))
                .radius(tk.r(0.25))
                .fill(tk.muted),
        );
    };
    if !hide && r.status == super::model::Status::Review && ui.timeline.event_pos == pos {
        list = list.fill(tk.row_active).radius(tk.r(0.375));
    }
    let id = r.id.clone();
    let generation = ui.generation;
    let index_version = ui.timeline.index_version;
    let valid = move |a: &App| {
        a.txs.generation == generation
            && a.txs.timeline.index_version == index_version
            && a.txs.timeline.open
            && !a.txs.expanded
            && !a.txs.refreshing
            && !a.locked
            && !a.switching()
            && a.route.path() == "/transactions"
            && !a.prefs.hide_shares()
    };
    let label = description(r, hide);
    let action = t("transactions:timeline.show");
    let reveal = button(
        tk,
        format!("history-show-{pos}"),
        Variant::Outline,
        Size::Xs,
        None,
        &action,
        true,
    )
    .label(format!("{action} · {} · {label}", pos + 1))
    .on_press(move |a: &mut App, tx: &mut Tx| {
        if !valid(a) || selected_row(&a.txs, pos).is_none_or(|r| r.id != id) {
            return;
        }
        if !a.txs.row_ids.contains(&id) {
            let previous = std::mem::replace(&mut a.txs.filters.txids, vec![id.clone()]);
            a.txs.timeline.table_filter = Some((id.clone(), previous));
            super::changed(a);
        }
        a.txs.expanded = true;
        a.txs.highlighted.insert(id.clone());
        a.txs.highlight_until = a.clock + 6.;
        tx.scroll_to_instant("app-main", 0., 0.);
        tx.scroll_center_in_instant("txs-scroll", id.clone());
    });
    let action = t("transactions:table.row.classify");
    let id = r.id.clone();
    let classify = ui::button::icon_button(
        tk,
        format!("history-classify-{pos}"),
        Variant::Outline,
        tk.r(1.75),
        &I::PENCIL,
        tk.r(0.875),
        format!("{action} · {} · {label}", pos + 1),
    )
    .on_press(move |a: &mut App| {
        if valid(a)
            && selected_row(&a.txs, pos).is_some_and(|r| r.id == id)
            && !a.prefs.hide_sensitive()
        {
            super::open_detail(a, &id, "classify");
        }
    });
    let mut actions = row().gap(tk.r(0.25)).child(reveal);
    if !hide {
        actions = actions.child(classify);
    }
    if !hide && let Some(category) = index::gap(r) {
        let reason = r.quarantine_reason.as_deref().unwrap_or_default();
        let cause = crate::review::model::cause_copy_with_root(
            reason,
            category,
            &serde_json::Value::Null,
            Some(&r.wallet),
            Some(&r.asset),
            None,
        );
        let connect = reason == "ownership_transfer_destination_missing_ref";
        let action = t(if connect {
            "journals:quarantine.cta.connectWallet"
        } else {
            "journals:quarantine.cta.importHistory"
        });
        let name = format!("{action} · {} · {label}", cause.title);
        let id = r.id.clone();
        list = list.child(
            controls(tk)
                .key(format!("history-gap-{pos}"))
                .px(tk.r(0.6))
                .py(tk.r(0.35))
                .radius(tk.r(0.45))
                .fill(tk.warn.bg)
                .child(
                    row()
                        .min_w(0.)
                        .center_y()
                        .gap(tk.r(0.4))
                        .shrink()
                        .child(ui::ic(&I::LINK_2_OFF, tk.r(1.), tk.warn.text))
                        .child(
                            text(cause.title)
                                .font(tk.tsm(600.))
                                .color(tk.warn.text)
                                .wrap()
                                .shrink()
                                .help(cause.provide),
                        ),
                )
                .child(
                    button(
                        tk,
                        format!("history-recover-{pos}"),
                        Variant::Outline,
                        Size::Xs,
                        Some(if connect { &I::WALLET } else { &I::FILE_INPUT }),
                        &action,
                        true,
                    )
                    .label(name)
                    .on_press(move |a: &mut App| {
                        if a.route.path() != "/transactions"
                            || a.locked
                            || a.switching()
                            || a.prefs.hide_sensitive()
                            || a.ov.add_open
                            || crate::wallets::add::submitting(a)
                            || !valid(a)
                            || selected_row(&a.txs, pos).is_none_or(|r| r.id != id)
                            || !a.txs.timeline.open
                            || a.txs.expanded
                            || a.txs.list != ListState::Ready
                            || a.txs.refreshing
                        {
                            return;
                        }
                        // The list carries display labels, never an authoritative wallet ID.
                        // Leave the target unselected, even when the name looks unique.
                        if connect {
                            crate::wallets::add::open(a, Some("descriptor"));
                            a.wallets.add.form.sync_after = false;
                        } else {
                            crate::wallets::add::open_history(a, None);
                        }
                    }),
                ),
        );
    }
    list.child(
        row()
            .w_full()
            .min_w(0.)
            .center_y()
            .gap(tk.r(0.5))
            .child(super::flow_tile(tk, r.flow))
            .child(
                text(label.clone())
                    .font(tk.txs(500.))
                    .color(tk.fg)
                    .grow(1.)
                    .min_w(0.)
                    .truncate()
                    .help_when_truncated(label),
            )
            .child(actions),
    )
}

#[cfg(test)]
mod tests;

// SYNTHETIC. Sparse years, a dense Lightning month, paired wallet moves and
// two independently reported journal gaps. Only the local list is replaced.
pub(super) fn scene(app: &mut App, focused: bool) {
    use serde_json::json;
    app.navigate("/transactions?period=all");
    super::prime(app, false);
    let mut rows = vec![];
    for year in 2016..=2024 {
        for month in 1..=year % 4 + 1 {
            rows.push(json!({"id":format!("old-{year}-{month}"),"account":"Vault","amountSat":900000,"asset":"BTC","date":format!("{year}-{month:02}-11 13:15"),"conf":1}));
        }
    }
    for day in 1..=300 {
        rows.push(json!({"id":format!("ln-{day}"), "account":"Phoenix", "amountSat":-11200,"counter":"Coffee", "asset":"BTC", "paymentMethod":"Lightning","date":format!("2025-03-{:02} 09:20",day%28+1),"conf":1}));
    }
    rows.extend([
        json!({"id":"missing-basis","account":"Vault","amountSat":-11000000,"asset":"BTC","date":"2021-02-02 12:00","queueStatus":"review","quarantineReason":"insufficient_lots"}),
        json!({"id":"buy","account":"Bitstamp","amountSat":5500000,"asset":"BTC","date":"2025-01-11 13:10","counter":"BTC / EUR","paymentMethod":"Exchange","conf":1}),
        json!({"id":"send","account":"Bitstamp -> Vault","type":"Transfer","asset":"BTC","date":"2025-02-12 08:15","pair":{"type":"transfer","outWallet":"Bitstamp","inWallet":"Vault","outAmountSat":5001000,"inAmountSat":5000000,"outAsset":"BTC","inAsset":"BTC"},"conf":1}),
        json!({"id":"topup","account":"Vault -> Phoenix","type":"Transfer","asset":"BTC","date":"2025-04-04 15:10","pair":{"type":"transfer","outWallet":"Vault","inWallet":"Phoenix","outAmountSat":300100,"inAmountSat":300000,"outAsset":"BTC","inAsset":"BTC"},"conf":1}),
        json!({"id":"missing-source","account":"Vault","amountSat":1730000,"asset":"BTC","date":"2025-05-04 07:33","queueStatus":"review","quarantineReason":"ownership_transfer_source_missing","conf":1}),
        json!({"id":"sale","account":"Bitstamp","amountSat":-500000,"asset":"BTC","date":"2025-06-07 17:20","counter":"BTC / EUR","paymentMethod":"Exchange","conf":1}),
        json!({"id":"lunch","account":"Phoenix","amountSat":-15400,"asset":"BTC","date":"2025-06-12 14:15","counter":"Café","paymentMethod":"Lightning","conf":1}),
    ]);
    let fiat = super::fiat_mode(app);
    let ui = &mut app.txs;
    ui.rows = rows.iter().map(Row::parse).collect();
    ui.row_ids = ui.rows.iter().map(|r| r.id.clone()).collect();
    ui.total = rows.len();
    ui.list = ListState::Ready;
    ui.next_cursor = None;
    ui.has_more = false;
    ui.invalidate_wallet_labels();
    ui.refilter(fiat);
    ui.timeline.open = true;
    ui.timeline.zoom = -1;
    if focused {
        ui.timeline
            .select(Slot::new("2025-05-04", Scale::Month), "Vault".to_owned(), 0);
    }
}
