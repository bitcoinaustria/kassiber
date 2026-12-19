//! An alternative to the workbench on the same local transaction pages.
mod board;
mod index;
mod overview;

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

const LANES: usize = 5;
const EVENTS: usize = 4;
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
    lane_page: usize,
    selected: Option<(Slot, String)>,
    event_page: usize,
}

impl Timeline {
    pub fn invalidate(&mut self) {
        self.index.take();
    }

    fn index<'a>(&'a self, ui: &TxUi) -> &'a Index {
        self.index
            .get_or_init(|| Index::build(&ui.rows, &ui.filtered, self.scale))
    }

    fn select(&mut self, slot: Slot, wallet: String) {
        self.start = Some(slot);
        self.selected = Some((slot, wallet));
        self.event_page = 0;
    }

    fn pan(&mut self, first: usize) {
        if let Some(column) = self.index.get().and_then(|i| i.columns.get(first)) {
            self.start = Some(column.slot);
            self.selected = None;
            self.event_page = 0;
            self.lane_page = 0;
        }
    }

    fn set_zoom(&mut self, zoom: i8, first: Option<usize>) {
        self.zoom = zoom;
        self.wheel_delta = 0.;
        if let Some(col) = first.and_then(|n| self.index.get()?.columns.get(n)) {
            self.start = Some(col.slot);
        }
    }

    // Board clicks toggle the drilldown. Explicit review jumps always open it.
    fn toggle_cell(&mut self, slot: Slot, wallet: &str, page: usize, lane_page: usize) {
        self.lane_page = lane_page;
        if self
            .selected
            .as_ref()
            .is_some_and(|(s, w)| *s == slot && w == wallet)
        {
            self.selected = None;
            self.event_page = 0;
        } else {
            self.selected = Some((slot, wallet.to_owned()));
            self.event_page = page;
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

fn pager(
    tk: &Tk,
    key: &'static str,
    page: usize,
    pages: usize,
    label: &str,
    change: impl Fn(&mut Timeline, usize) + Copy + 'static,
) -> El {
    let step = |next: bool| {
        let (suffix, icon, name) = if next {
            ("next", &I::CHEVRON_RIGHT, t("transactions:timeline.next"))
        } else {
            ("prev", &I::CHEVRON_LEFT, t("transactions:timeline.prev"))
        };
        let enabled = if next { page + 1 < pages } else { page > 0 };
        let b = ui::button::icon_button(
            tk,
            format!("history-{key}-{suffix}"),
            Variant::Ghost,
            tk.r(1.75),
            icon,
            tk.r(1.),
            format!("{label} · {name}"),
        );
        if enabled {
            b.on_press(move |a: &mut App| {
                change(&mut a.txs.timeline, if next { page + 1 } else { page - 1 })
            })
        } else {
            b.disabled(true).focusable(false).opacity(0.4)
        }
    };
    row()
        .key(format!("history-pager-{key}"))
        .center_y()
        .gap(tk.r(0.25))
        .child(step(false))
        .child(caption(tk, format!("{label}  {} / {pages}", page + 1)))
        .child(step(true))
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

// A window of active periods. Keep its left date stable as older pages arrive.
fn window_start(h: &Timeline, index: &Index, capacity: usize) -> usize {
    let last = index.columns.len().saturating_sub(capacity);
    let at = |s| index.columns.partition_point(|c| c.slot < s);
    let mut first = h.start.map_or(last, at).min(last);
    if let Some((date, _)) = &h.selected {
        let n = at(*date);
        if index.columns.get(n).is_some_and(|c| c.slot == *date) {
            first = first.clamp((n + 1).saturating_sub(capacity), n);
        }
    }
    first
}

fn interactive_plot(graph: El, board: &board::Board<'_>, width: f32) -> El {
    let first = board.first;
    let count = board.columns.len();
    let last = board.index.columns.len() - count;
    let cell = board.cell_w;
    let label = board.label_w;
    let zoom = board.ui.timeline.zoom;
    let limits = [-1, 0, 1].map(|z| capacity(width, label, min_column(board.tk, z)));
    let graph = graph
        .key("history-plot")
        .on_wheel(move |a: &mut App, e: rune::WheelEvent, _| {
            if e.cancelled || e.touch || e.momentum || e.dy.abs() <= e.dx.abs() {
                return false;
            }
            let h = &mut a.txs.timeline;
            let next = (zoom + e.dy.signum() as i8).clamp(-1, 1);
            let target = limits[(next + 1) as usize];
            if next == zoom || target.min(count + last) == count {
                return false;
            }
            if e.precise {
                if h.wheel_delta.signum() != e.dy.signum() || e.phase == rune::GesturePhase::Began {
                    h.wheel_delta = 0.;
                }
                h.wheel_delta += e.dy;
                if h.wheel_delta.abs() < 48. {
                    return true;
                }
            }
            // Keep the period under the pointer in the same part of the plot.
            let x = ((e.x - label) / cell).clamp(0., count as f32 - 0.001);
            let offset = (x / count as f32 * target as f32) as usize;
            h.set_zoom(next, Some((first + x as usize).saturating_sub(offset)));
            true
        });
    if last == 0 || board.width > width + 0.5 {
        // Leave native horizontal scrolling available for wide amounts.
        return graph;
    }
    graph
        .claims_drag_axis(true)
        .on_drag(move |a: &mut App, d: &mut rune::Drag, _| match d.phase {
            rune::Phase::Down => d.data = first as f32,
            rune::Phase::Move => {
                let target = (d.data - (d.dx / cell).round()).clamp(0., last as f32) as usize;
                if target != first {
                    a.txs.timeline.pan(target);
                }
            }
            rune::Phase::Up => {}
        })
}

pub(super) fn view(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let ui = &app.txs;
    let h = &ui.timeline;
    let hide = app.prefs.hide_sensitive();
    let mut card = col()
        .key("txs-history")
        // A page removed during keyboard navigation would otherwise keep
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
    let ready = !ui.refreshing && ui.list == ListState::Ready && !ui.filtered.is_empty();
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
        card = card.child(chips.w_full());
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
    let count = if ui.has_more {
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
    if ui.has_more {
        let enabled = !ui.loading_more && !app.busy.syncing;
        let mut more = ui::button::button_busy(
            tk,
            "history-more",
            Variant::Outline,
            Size::Xs,
            ui.loading_more,
            None,
            &t("transactions:timeline.load"),
            enabled,
        );
        if enabled {
            more = more.on_press(super::load_more);
        }
        scope = scope.child(more);
    }
    if ui.filtered.is_empty() {
        return card
            .child(scope)
            .child(caption(tk, t("transactions:table.empty")).wrap().w_full());
    }
    let index = h.index(ui);
    let label_w = tk.r(if wide { 8. } else { 7. });
    let min_w = min_column(tk, h.zoom);
    let per_page = capacity(width, label_w, min_w);
    let len = index.columns.len();
    let first = window_start(h, index, per_page);
    let end = (first + per_page).min(len);
    let cols = &index.columns[first..end];
    let active = cols
        .iter()
        .flat_map(|c| c.lanes.keys().copied())
        .collect::<BTreeSet<_>>();
    let lane_pages = active.len().div_ceil(LANES);
    let lane_page = h
        .selected
        .as_ref()
        .and_then(|(_, name)| active.iter().position(|&i| index.wallets[i] == *name))
        .map_or_else(|| h.lane_page.min(lane_pages - 1), |i| i / LANES);
    let mut navigation = controls(tk).child(scope);
    if !wide {
        navigation = navigation.child(board::zoom_controls(tk, h));
    }
    if lane_pages > 1 {
        navigation = navigation.child(pager(
            tk,
            "lanes",
            lane_page,
            lane_pages,
            &t("transactions:timeline.wallets"),
            |h, p| {
                h.lane_page = p;
                h.selected = None;
            },
        ));
    }
    if len > per_page {
        let arrow = |key, icon, name, target| {
            let b = ui::icon_button(
                tk,
                key,
                icon,
                &format!("{} · {}", t("transactions:timeline.periods"), t(name)),
            );
            if first == target {
                b.disabled(true).focusable(false).opacity(0.4)
            } else {
                b.on_press(move |a: &mut App| a.txs.timeline.pan(target))
            }
        };
        card = card.child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.25))
                .child(arrow(
                    "history-time-prev",
                    &I::CHEVRON_LEFT,
                    "transactions:timeline.prev",
                    first.saturating_sub(per_page),
                ))
                .child(overview::strip(
                    tk,
                    h,
                    index,
                    first..end,
                    width - tk.r(4.5),
                    hide,
                ))
                .child(arrow(
                    "history-time-next",
                    &I::CHEVRON_RIGHT,
                    "transactions:timeline.next",
                    end.min(len - per_page),
                )),
        );
    }
    let grid_w = width.max(label_w + min_w * cols.len() as f32);
    let cell_w = (grid_w - label_w) / cols.len() as f32;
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
    let lanes = active
        .into_iter()
        .skip(lane_page * LANES)
        .take(LANES)
        .collect::<Vec<_>>();
    let mut board = board::Board {
        ui,
        tk,
        hide,
        index,
        first,
        lane_page,
        columns: cols,
        lanes: &lanes,
        labels: &labels,
        width: grid_w,
        label_w,
        cell_w,
        node_limit: tk.r(17.),
    };
    board.fit_amounts();
    let (graph, details) = board.render();
    card = card
        .child(ui::table::hscroll(
            GRID,
            t("transactions:timeline.title"),
            board.width,
            interactive_plot(graph, &board, width),
        ))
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
    let pages = activity.rows.len().div_ceil(EVENTS);
    let page = ui.timeline.event_page.min(pages - 1);
    let mut header = controls(tk).child(
        text(heading.to_owned())
            .font(tk.tsm(600.))
            .color(tk.fg)
            .truncate()
            .shrink()
            .help_when_truncated(heading.to_owned()),
    );
    if pages > 1 {
        header = header.child(pager(
            tk,
            "events",
            page,
            pages,
            &t("transactions:table.title"),
            |h, p| h.event_page = p,
        ));
    }
    let mut list = col().w_full().gap(tk.r(0.375)).child(header);
    for (pos, &i) in activity
        .rows
        .iter()
        .enumerate()
        .skip(page * EVENTS)
        .take(EVENTS)
    {
        let r = &ui.rows[i];
        let id = r.id.clone();
        let generation = ui.generation;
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
            if a.txs.generation != generation || !a.txs.filtered.contains(&i) {
                return;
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
            if a.txs.generation == generation
                && a.txs.filtered.contains(&i)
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
                                || a.txs.generation != generation
                                || !a.txs.filtered.contains(&i)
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
        list = list.child(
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
        );
    }
    list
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
            .select(Slot::new("2025-05-04", Scale::Month), "Vault".to_owned());
    }
}
