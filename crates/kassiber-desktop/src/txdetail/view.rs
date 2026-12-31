//! The panel frame (TransactionDetailSheetFrame.tsx, RightPanel geometry, TransactionDetailSheet
//! body layout): the docked right panel with its resize edge, the sheet mode below 1023 pt, the
//! tab bar, the two-column body at ≥ 72 rem, and the footer.

use rune::{Color, Cx, Drag, El, KeyEvent, Phase, Tx, col, el, row, text};
use serde_json::Value;

use super::draft::{opt_s, s};
use super::widgets::{dirty_dot, kbd, spinner};
use super::{DEFAULT_WIDTH, MAX_WIDTH, MIN_WIDTH, Open, SHEET_BELOW, Tab};
use crate::app::App;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::ic;
use crate::ui::oneline::{Cut, revealed};
use crate::ui::popup::TriggerExt;

pub fn sheet_mode(app: &App) -> bool {
    sheet_at(app.shell.window_w)
}

fn sheet_at(w: f32) -> bool {
    w > 0.0 && w < SHEET_BELOW
}

fn slot_open(app: &App, i: usize) -> Option<&Open> {
    let d = &app.detail;
    if i == d.active_tab {
        d.open.as_deref()
    } else {
        d.tabs.get(i).and_then(|s| s.parked.as_deref())
    }
}

pub(crate) fn slot_label(app: &App, i: usize) -> String {
    slot_open(app, i)
        .map(|o| tab_label(app, o))
        .unwrap_or_default()
}

/// `hostedDetailLabel`: hidden when sensitive, else counterparty (`counter`), else a short id
/// (`txnId || id`, `first8…last4`).
pub(crate) fn tab_label(app: &App, o: &Open) -> String {
    if app.prefs.hide_sensitive() {
        return t("common:field.details");
    }
    let Some(r) = &o.record else {
        return t("common:field.details");
    };
    if let Some(c) = opt_s(r, "counter")
        .map(|c| c.trim().to_owned())
        .filter(|c| !c.is_empty())
    {
        return super::graph::route::arrows(&c);
    }
    let id = opt_s(r, "externalId").unwrap_or_else(|| s(r, "id").to_owned());
    if id.chars().count() > 14 {
        let head: String = id.chars().take(8).collect();
        let tail: String = id
            .chars()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        format!("{head}…{tail}")
    } else {
        id
    }
}

fn clamp(w: f32, window: f32) -> f32 {
    // The page keeps at least 480 pt beside the docked panel.
    let max = if window > 0.0 {
        (window - 480.0).max(MIN_WIDTH)
    } else {
        MAX_WIDTH
    };
    w.clamp(MIN_WIDTH, MAX_WIDTH.min(max)).round()
}

fn resize_handle(tk: &Tk) -> El {
    el().key("txd-resize")
        .w(12.0)
        .h_full()
        .absolute(-6.0, 0.0)
        .role("separator")
        .label(t("assistant:panel.resize"))
        .focusable(true)
        .cursor(rune::Cursor::ResizeColumn)
        .on_drag(|a: &mut App, d: &mut Drag, tx: &mut Tx| match d.phase {
            Phase::Down => a.detail.drag_from = Some((a.detail.width, 0.0)),
            Phase::Move | Phase::Up => {
                tx.instant();
                if let Some((start, _)) = a.detail.drag_from {
                    a.detail.width = clamp(start - d.dx, a.shell.window_w);
                }
                if d.phase == Phase::Up {
                    a.detail.drag_from = None;
                }
            }
        })
        .on_double_press(|a: &mut App, tx: &mut Tx| {
            tx.instant();
            a.detail.width = DEFAULT_WIDTH
        })
        .on_key(|a: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            use rune::Key;
            let w = a.detail.width;
            let next = match ev.key {
                Key::Left => w + 16.0,
                Key::Right => w - 16.0,
                Key::Home => MIN_WIDTH,
                Key::End => MAX_WIDTH,
                Key::Enter => DEFAULT_WIDTH,
                _ => return false,
            };
            tx.instant();
            a.detail.width = clamp(next, a.shell.window_w);
            true
        })
        .child(
            el().w(1.0)
                .h_full()
                .ml(tk.r(0.375))
                .fill(Color::TRANSPARENT)
                .hover(tk.ring),
        )
}

// Keep transaction data out of the drag payload and preview.
struct TabDrag(u64);

// Resolve both ends again at drop. A preview may have been replaced mid-drag.
fn move_tab(a: &mut App, source: u64, target: u64, tx: &mut Tx) {
    let locate = |serial| {
        (0..a.detail.tabs.len()).find(|&i| slot_open(a, i).is_some_and(|o| o.serial == serial))
    };
    let (Some(from), Some(to)) = (locate(source), locate(target)) else {
        return;
    };
    if from == to || a.locked {
        return;
    }
    let d = &mut a.detail;
    let item = d.tabs.remove(from);
    d.tabs.insert(to, item);
    // Only the active slot has no parked record.
    d.active_tab = d
        .tabs
        .iter()
        .position(|tab| tab.parked.is_none())
        .expect("active slot");
    d.tab_hover = None;
    d.tab_menu = None;
    let prefix = if crate::assistant::panel::in_front(a) {
        "asst-dtab"
    } else {
        "txd-tab"
    };
    tx.focus_when_shown(format!("{prefix}-label-{to}"), false);
}

fn close_group(a: &mut App, keep: usize, right: bool, original: &[u64]) {
    a.detail.tab_menu = None;
    let mut skipped = false;
    for i in (0..a.detail.tabs.len()).rev() {
        if i == keep || (right && i < keep) {
            continue;
        }
        let Some(o) = slot_open(a, i) else { continue };
        if original.get(i) != Some(&o.serial)
            || o.unsaved()
            || o.saving()
            || o.busy != super::Busy::default()
            || (i == a.detail.active_tab && a.detail.active_inputs())
        {
            skipped = true;
            continue;
        }
        super::close_tab(a, i);
    }
    if skipped {
        a.toast(
            crate::app::ToastTone::Info,
            &t("assistant:panel.keptOpen"),
            None,
            Some("tabs-kept"),
        );
    }
}

/// One panel tab chip (`PanelTab`): `h-6 max-w-44 rounded-md pr-2 pl-1 text-xs`, filled while
/// in front. Its icon turns into the close mark while the pointer is over the chip; a page's
/// preview reads in italics and a double click keeps it open.
pub(crate) fn panel_tab(
    app: &App,
    tk: &Tk,
    i: usize,
    details_front: bool,
    layer: &mut Vec<El>,
) -> El {
    let prefix = if details_front {
        "txd-tab"
    } else {
        "asst-dtab"
    };
    let anchor = format!("{prefix}-label-{i}");
    let label = slot_label(app, i);
    let active = details_front && i == app.detail.active_tab;
    let preview = !app.detail.tabs.get(i).is_some_and(|s| s.pinned);
    let serial = slot_open(app, i).map(|o| o.serial);
    if let Some(target) = serial
        && app.detail.tab_menu == Some(target)
    {
        tab_menu(app, tk, layer, &anchor, i, target, preview);
    }
    let hover = app.detail.tab_hover == Some(i);
    let close_label = tr("assistant:panel.closeTab", &[("label", &label)]);
    let glyph: &'static rune::Icon = if hover { &I::X } else { &I::RECEIPT };
    let close = row()
        .key(format!("{prefix}-close-{i}"))
        .size(tk.r(1.0), tk.r(1.0))
        .center()
        .radius(tk.r(0.25))
        .hover(tk.muted)
        .role("button")
        .label(close_label.clone())
        .help(close_label)
        .on_press(move |a: &mut App, tx: &mut Tx| close_from_bar(a, i, tx))
        .child(ic(
            glyph,
            tk.r(0.75),
            if active { tk.fg } else { tk.muted_fg },
        ));
    let mut style = tk.txs(400.0);
    if preview {
        style = style.italic();
    }
    let title = if preview {
        Some(format!("{label} · {}", t("assistant:panel.previewHint")))
    } else {
        None
    };
    let mut name = row()
        .key(anchor)
        .h_full()
        .shrink()
        .center_y()
        .radius(tk.r(0.25))
        .role("tab")
        .checked(active)
        .label(label.clone())
        .focusable(true)
        .on_press(move |a: &mut App, tx: &mut Tx| {
            // The outgoing swap route must never linger under the next amount.
            tx.instant();
            if !details_front {
                crate::assistant::set_front(a, crate::assistant::Front::Detail);
            }
            super::activate(a, i);
        })
        .on_double_press(move |a: &mut App, _: &mut Tx| {
            if preview && slot_open(a, i).map(|o| o.serial) == serial {
                super::pin_tab(a, i);
            }
        })
        .on_key(move |a: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            if crate::assistant::panel::step_tab(a, ev, tx) {
                return true;
            }
            if matches!(ev.key, rune::Key::Delete | rune::Key::Backspace) {
                close_from_bar(a, i, tx);
                return true;
            }
            false
        })
        .child(revealed(label, Cut::End).font(style).color(if active {
            tk.fg
        } else {
            tk.muted_fg
        }));
    if let Some(target) = serial
        && app.detail.tabs.len() > 1
    {
        name = name
            .drag_payload(TabDrag(target))
            .drag_preview_label(t("assistant:panel.moveTab"))
            .on_payload_drop_as(move |a: &mut App, source: &TabDrag, _, tx: &mut Tx| {
                move_tab(a, source.0, target, tx)
            });
    }
    if let Some(h) = title {
        name = name.help(h);
    }
    row()
        .key(format!("{prefix}-{i}"))
        .h(tk.r(1.5))
        .max_w(tk.r(11.0))
        // Several tabs share a narrow bar: each gives way, its label cut.
        .shrink()
        .pl(tk.r(0.25))
        .pr(tk.r(0.5))
        .gap(tk.r(0.125))
        .center_y()
        .radius(tk.r(0.375))
        .fill(if active {
            tk.accent
        } else {
            Color::TRANSPARENT
        })
        .hover(if active {
            tk.accent
        } else {
            tk.accent.alpha(0.6)
        })
        .on_hover_change(move |a: &mut App, on: bool, _: &mut Tx| {
            if on {
                a.detail.tab_hover = Some(i);
            } else if a.detail.tab_hover == Some(i) {
                a.detail.tab_hover = None;
            }
        })
        .on_secondary_press(move |a: &mut App, _, tx: &mut Tx| {
            crate::ui::popup::note_open(tx.by_keys());
            a.detail.tab_menu = serial;
        })
        // A middle click closes the tab as its × does (`onAuxClick`), focus untouched.
        .on_middle_press(move |a: &mut App, tx: &mut Tx| close_from_bar(a, i, tx))
        .child(close)
        .child(name)
}

fn close_from_bar(a: &mut App, i: usize, tx: &mut Tx) {
    if i == a.detail.active_tab && a.detail.tabs.len() > 1 {
        tx.instant();
    }
    super::close_tab(a, i);
}

fn tab_menu(
    app: &App,
    tk: &Tk,
    layer: &mut Vec<El>,
    anchor: &str,
    i: usize,
    target: u64,
    preview: bool,
) {
    use crate::ui::kit_menu::{self, Entry, Item};
    // A previous frame can still deliver a press after a switch or preview replacement.
    let current = move |a: &App| {
        a.detail.tab_menu == Some(target) && slot_open(a, i).is_some_and(|o| o.serial == target)
    };
    let mut entries = Vec::new();
    if preview {
        entries.push(Entry::Item(
            Item::new(t("assistant:panel.pin"))
                .icon(&I::PIN)
                .on_select(move |a| {
                    if current(a) {
                        a.detail.tab_menu = None;
                        super::pin_tab(a, i);
                    }
                }),
        ));
    }
    entries.push(Entry::Item(
        Item::new(t("assistant:panel.closeCurrentTab"))
            .icon(&I::X)
            .on_select_tx(move |a, tx| {
                if current(a) {
                    close_from_bar(a, i, tx);
                }
            }),
    ));
    let n = app.detail.tabs.len();
    for (right, key) in [
        (false, "assistant:panel.closeOthers"),
        (true, "assistant:panel.closeRight"),
    ] {
        if n < 2 || (right && i + 1 == n) {
            continue;
        }
        let original: Vec<_> = (0..n)
            .filter_map(|j| slot_open(app, j).map(|o| o.serial))
            .collect();
        entries.push(Entry::Item(Item::new(t(key)).on_select_tx(move |a, tx| {
            if current(a) {
                tx.instant();
                close_group(a, i, right, &original);
            }
        })));
    }
    kit_menu::mount(
        tk,
        layer,
        "txd-tab-context",
        anchor,
        rune_kit::Placement::BottomStart,
        6.,
        tk.r(if n > 1 { 18. } else { 10. }),
        entries,
        std::rc::Rc::new(move |a| {
            if current(a) {
                a.detail.tab_menu = None;
            }
        }),
    );
}

/// Docked detail tabs and the add button on the left, maximize/restore on the right.
fn tab_bar(app: &App, tk: &Tk, o: &Open, layer: &mut Vec<El>) -> El {
    let max = app.detail.maximized;
    let mut tabs = row()
        .gap(tk.r(0.25))
        .center_y()
        .shrink()
        .role("tablist")
        .label(t("assistant:panel.tabs"))
        .children(crate::assistant::panel::detail_bar_tab(app, tk));
    for i in 0..app.detail.tabs.len().max(1) {
        tabs = tabs.child(panel_tab(app, tk, i, true, layer));
    }
    let add = super::widgets::icon_button(
        tk,
        "txd-add-surface",
        super::widgets::Variant::Ghost,
        tk.r(1.75),
        &I::PLUS,
        tk.r(0.875),
        t("assistant:panel.add"),
    )
    .menu_trigger(app.detail.add_open, |a: &mut App| {
        a.detail.add_open = !a.detail.add_open
    });
    if app.detail.add_open {
        add_menu(app, tk, layer);
    }
    let mut left = row().grow(1.0).min_w(0.0).gap(tk.r(0.25)).center_y();
    let focus = super::graph::focus_shown(app);
    if !focus {
        left = left.children(super::header::back_button(tk, o));
    }
    let left = left.child(tabs).child(add);
    let label = if focus {
        super::graph::restore_label()
    } else if max {
        t("assistant:panel.restore")
    } else {
        t("assistant:panel.maximize")
    };
    let right = super::widgets::icon_button(
        tk,
        "txd-maximize",
        super::widgets::Variant::Ghost,
        tk.r(1.75),
        if focus || max {
            &I::MINIMIZE_2
        } else {
            &I::MAXIMIZE_2
        },
        tk.r(0.875),
        label,
    )
    .checked(max)
    .on_press(|a: &mut App, tx: &mut Tx| {
        if super::graph::focus_shown(a) {
            super::graph::collapse(a, tx);
        } else {
            tx.instant();
            a.detail.maximized = !a.detail.maximized;
        }
    });
    row()
        .key("txd-tabbar")
        .w_full()
        .h(tk.r(2.5))
        .px(tk.r(0.5))
        .gap(tk.r(0.25))
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border.alpha(tk.border.a * 0.6))
        .child(left)
        .child(right)
}

/// The menu's Assistant entry, as the assistant panel's own (`surfaces`): AI features on, and
/// not while the assistant page itself shows.
fn assistant_available(app: &App) -> bool {
    app.prefs.ai_features && app.route.path() != "/assistant"
}

/// `AddSurfaceMenu`: the panel's surfaces with their single-key shortcuts.
fn add_menu(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    let dev = app.prefs.developer_tools;
    /// (glyph, label, key, available, action).
    type Item = (
        &'static rune::Icon,
        String,
        &'static str,
        bool,
        fn(&mut App),
    );
    let items: [Item; 5] = [
        (
            &I::SPARKLES,
            t("assistant:panel.title"),
            "A",
            assistant_available(app),
            |a| {
                a.detail.add_open = false;
                crate::assistant::open_about_detail(a);
            },
        ),
        (
            &I::LIST_CHECKS,
            t("assistant:panel.surfaceReview"),
            "Q",
            true,
            |a| {
                a.detail.add_open = false;
                a.navigate("/review");
            },
        ),
        (
            &I::GIT_COMPARE_ARROWS,
            t("assistant:panel.surfaceChanges"),
            "H",
            dev,
            |a| crate::assistant::panel::open_surface(a, 2),
        ),
        (
            &I::SCROLL_TEXT,
            t("assistant:panel.surfaceLogs"),
            "L",
            dev,
            |a| crate::assistant::panel::open_surface(a, 3),
        ),
        (
            &I::RECEIPT,
            t("assistant:panel.surfaceDetails"),
            "D",
            true,
            |a| {
                a.detail.add_open = false;
                let last = a.detail.tabs.len().saturating_sub(1);
                super::activate(a, last);
            },
        ),
    ];
    let mut p =
        crate::ui::popup::Popup::menu("txd-add-surface", |a: &mut App| a.detail.add_open = false)
            .list_key("txd-add-menu");
    for (i, (glyph, label, key, ok, act)) in items.into_iter().enumerate() {
        let mut r = row()
            .w_full()
            .px(tk.r(0.5))
            .py(tk.r(0.375))
            .gap(tk.r(0.5))
            .center_y()
            .radius(tk.r(0.25))
            .role("menuitem")
            .label(label.clone())
            .disabled(!ok)
            .opacity(if ok { 1.0 } else { 0.5 })
            .child(ic(glyph, tk.r(1.0), tk.muted_fg))
            .child(
                revealed(label.clone(), Cut::of(&label))
                    .font(tk.tsm(400.0))
                    .color(tk.fg),
            )
            .child(el().grow(1.0))
            .child(
                text(key.to_owned())
                    .font(tk.txs(400.0).tracking(1.0))
                    .color(tk.muted_fg),
            );
        if ok {
            r = r.hover(tk.accent).focus_highlight(tk.accent).on_press(act);
        } else if i == 0 {
            // The assistant panel's own surface entry: unavailable while its page shows.
            if app.prefs.ai_features {
                r = r.help(t("assistant:panel.assistantUnavailable"));
            }
        } else {
            r = r.help(t("assistant:panel.developerOnly"));
        }
        p.item(r, format!("txd-add-{i}"), label, ok, false);
    }
    // The rows' single-key shortcuts, ahead of typeahead.
    let list = col()
        .min_w(tk.r(12.0))
        .padding(tk.r(0.25))
        .label(t("assistant:panel.add"))
        .on_key(|a: &mut App, ev: &KeyEvent, _: &mut Tx| {
            let rune::Key::Text(s) = &ev.key else {
                return false;
            };
            let target = match s.to_ascii_lowercase().as_str() {
                "a" if assistant_available(a) => Some(0),
                "q" => Some(1),
                "h" if a.prefs.developer_tools => Some(2),
                "l" if a.prefs.developer_tools => Some(3),
                "d" => Some(4),
                _ => None,
            };
            let Some(t) = target else { return false };
            a.detail.add_open = false;
            match t {
                0 => crate::assistant::open_about_detail(a),
                1 => a.navigate("/review"),
                2 => crate::assistant::panel::open_surface(a, 2),
                3 => crate::assistant::panel::open_surface(a, 3),
                _ => {
                    let last = a.detail.tabs.len().saturating_sub(1);
                    super::activate(a, last)
                }
            }
            true
        });
    p.mount(
        tk,
        layer,
        list,
        |l| crate::shell::glass(tk, l),
        rune_kit::Placement::BottomStart,
        6.0,
    );
}

/// The record's tabs (`TabsList: h-9 p-[3px]`): the triggers share the width (`flex-auto`) in a
/// soft pill track, the active one raised like a `ui::segment`. Stays its own control: tabs with
/// a dirty dot and a count that fill the panel's width (`ui::segmented` sizes to its content).
fn tab_strip(cx: &mut Cx<App>, tk: &Tk, o: &Open, linked_count: usize) -> El {
    let d = o.dirty();
    // `flex-auto`: each trigger is its content plus an equal share of the free width.
    let inner = cx.layout_size("txd-tabs").map(|[w, _]| w - 6.0);
    let measure = |font: rune::TextStyle, pad: f32| {
        Tab::ALL.map(|tab| {
            let label_w = rune::text::measure(&tab.label(), &[], font, None).0;
            let extra = if tab == Tab::Linked && linked_count > 0 {
                tk.r(0.375)
                    + rune::text::measure(&linked_count.to_string(), &[], tk.t2xs(400.0), None).0
            } else {
                0.0
            };
            label_w + extra + 2.0 * pad + 2.0
        })
    };
    let mut font = tk.tsm(500.0);
    let mut pad = tk.r(0.5);
    let mut content = measure(font, pad);
    // At higher zoom the German labels can push Linked past the edge of a narrow dock.
    if inner.is_some_and(|w| w < content.iter().sum::<f32>()) {
        font = tk.txs(500.0);
        pad = tk.r(0.25);
        content = measure(font, pad);
    }
    let share = inner.map(|w| ((w - content.iter().sum::<f32>()) / content.len() as f32).max(0.0));
    let mut strip = row()
        .key("txd-tabs")
        .w_full()
        .h(tk.r(2.25))
        .padding(3.0)
        .center_y()
        .radius(tk.r(2.25) / 2.0)
        .fill(crate::ui::button::soft_fill(tk))
        .role("tablist")
        .label(
            Tab::ALL
                .iter()
                .map(|t| t.label())
                .collect::<Vec<_>>()
                .join(" "),
        );
    for tab in Tab::ALL {
        let active = o.tab == tab;
        let idx = Tab::ALL.iter().position(|t| *t == tab).unwrap_or(0);
        let fill = if !active {
            Color::TRANSPARENT
        } else if tk.dark {
            tk.muted
        } else {
            tk.card
        };
        let mut b = row()
            .key(format!("txd-tab-{}", tab.code()))
            .h_full()
            .px(pad)
            .center()
            .gap(tk.r(0.375))
            .radius((tk.r(2.25) - 6.0) / 2.0)
            .fill(fill)
            .role("tab")
            .checked(active)
            .label(tab.label())
            .focusable(true)
            .on_press(move |a: &mut App| {
                if let Some(o) = a.detail.open.as_mut() {
                    o.tab = tab;
                }
            })
            .child(
                text(tab.label())
                    .font(font)
                    .color(if active { tk.fg } else { tk.muted_fg }),
            );
        b = match share {
            Some(sh) => b.w(content[idx] + sh),
            None => b.grow(1.0),
        };
        if active {
            b = b.box_shadow(rune::Shadow {
                y: 1.0,
                blur: 2.0,
                color: Color::BLACK.alpha(if tk.dark { 0.3 } else { 0.08 }),
                ..Default::default()
            });
        } else {
            b = b.hover(tk.fg.alpha(0.05));
        }
        let dirty = match tab {
            Tab::Classify => d.label || d.tags || d.note,
            Tab::Pricing => d.pricing,
            Tab::Tax => d.excluded || d.taxable || d.at,
            _ => false,
        };
        if dirty {
            b = b.child(dirty_dot(tk));
        }
        if tab == Tab::Linked && linked_count > 0 {
            // The count: plain muted figures, no box (`ui::count`).
            b = b.child(crate::ui::count(tk, linked_count, tk.t2xs(400.0)));
        }
        strip = strip.child(b);
    }
    strip
}

fn footer(app: &App, tk: &Tk, o: &Open) -> El {
    let dirt = o.dirty();
    let mut left = row()
        .gap(tk.r(0.75))
        .center_y()
        .grow(1.0)
        .min_w(0.0)
        .flex_wrap();
    if dirt.count > 0 && o.save_error.is_none() {
        left = left.child(
            row()
                .gap(tk.r(0.375))
                .center_y()
                .min_w(0.0)
                .shrink()
                .child(el().size(6.0, 6.0).radius(3.0).fill(tk.warn.solid))
                .child(
                    text(if dirt.excluded {
                        let pending = if o.draft.excluded {
                            t("transactions:sheet.banner.excludedPending")
                        } else {
                            t("transactions:sheet.banner.includePending")
                        };
                        if dirt.count == 1 {
                            pending
                        } else {
                            format!("{pending} · {}", super::unsaved_label(dirt.count))
                        }
                    } else {
                        super::unsaved_label(dirt.count)
                    })
                    .font(tk.txs(500.0))
                    .color(tk.warn.text)
                    .truncate(),
                ),
        );
    }
    if let Some(e) = &o.save_error {
        left = left.child(
            text(e.clone())
                .font(tk.txs(400.0))
                .color(tk.destructive)
                .role("alert")
                .min_w(0.)
                .shrink()
                .wrap_anywhere()
                .max_h(tk.r(4.))
                .help(e.clone()),
        );
    }
    let mut buttons = row().gap(tk.r(0.5)).center_y();
    if dirt.count > 0 {
        let mut discard = super::widgets::button(
            tk,
            "txd-discard",
            super::widgets::Variant::Ghost,
            super::widgets::Size::Sm,
            Some(&I::ROTATE_CCW),
            &t("transactions:sheet.footer.discard"),
            !o.saving,
        );
        if !o.saving {
            discard = discard.on_press(super::actions::discard);
        }
        buttons = buttons.child(discard);
    }
    let next = super::actions::has_next(app);
    let label = if o.saving {
        t("transactions:sheet.footer.saving")
    } else if next {
        t("transactions:sheet.footer.saveAndNext")
    } else {
        t("transactions:sheet.footer.save")
    };
    let ok = dirt.count > 0 && !o.saving;
    let mut save = if next && !o.saving {
        crate::ui::button::button_trailing(
            tk,
            "txd-save",
            super::widgets::Variant::Default,
            super::widgets::Size::Sm,
            Some(&I::SAVE),
            &label,
            &I::ARROW_RIGHT,
            ok,
        )
    } else {
        crate::ui::button::button_busy(
            tk,
            "txd-save",
            super::widgets::Variant::Default,
            super::widgets::Size::Sm,
            o.saving,
            Some(&I::SAVE),
            &label,
            ok,
        )
    };
    if ok {
        save = save.on_press(super::actions::confirm_edits);
    }
    let width = if sheet_mode(app) {
        app.shell.window_w - 48.
    } else {
        app.detail.width
    };
    if ok && width >= tk.r(32.) {
        buttons = buttons.child(kbd(
            tk,
            if app.detail.note.focused {
                super::widgets::multiline_hint()
            } else {
                "↵"
            },
        ));
    }
    buttons = buttons.child(save);
    // `SheetFooter border-t p-3 sm:px-6`.
    col()
        .key("txd-footer")
        .w_full()
        .px(tk.r(1.5))
        .py(tk.r(0.75))
        .gap(tk.r(0.5))
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
        .fill(tk.background)
        .children((dirt.excluded && o.draft.excluded).then(|| super::exclusion::editor(app, tk, o)))
        .child(
            row()
                .w_full()
                .gap(tk.r(0.75))
                .center_y()
                .child(left)
                .child(buttons),
        )
}

fn status_body(tk: &Tk, o: &Open) -> El {
    let mut c = col()
        .w_full()
        .grow(1.0)
        .padding(tk.r(1.25))
        .gap(tk.r(0.5))
        .key("txd-status");
    c = c.child(
        text(t("common:field.details"))
            .font(tk.tsm(600.0))
            .color(tk.fg),
    );
    if o.loading {
        c = c.child(
            row()
                .gap(tk.r(0.5))
                .center_y()
                .role("status")
                .label(t("common:state.loading"))
                .child(spinner(tk, tk.r(1.0)))
                .child(
                    text(t("common:state.loading"))
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg),
                ),
        );
    } else {
        c = c.child(
            text(t("common:state.error"))
                .font(tk.txs(500.0))
                .color(tk.destructive)
                .role("alert"),
        );
        if let Some(e) = &o.error {
            c = c.child(
                text(e.clone())
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg)
                    .wrap_anywhere(),
            );
        }
        c = c.child(
            row().child(
                super::widgets::button(
                    tk,
                    "txd-retry",
                    super::widgets::Variant::Outline,
                    super::widgets::Size::Xs,
                    Some(&I::REFRESH_CW),
                    &t("common:actions.retry"),
                    true,
                )
                .on_press(super::retry),
            ),
        );
    }
    c
}

thread_local! {
    static SCROLL_Y: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
}

/// The panel body's scroll offset as last drawn (graph focus gives it back on the way out).
pub fn scroll_y() -> f32 {
    SCROLL_Y.with(|c| c.get())
}

fn dock_width(app: &App, cx: &Cx<App>) -> f32 {
    if app.detail.maximized {
        // The page contents can still overflow their column after resizing.
        // Their parent owns the available width throughout graph expansion.
        cx.layout_size("page-dock-row")
            .map_or(app.detail.width, |[w, _]| w)
    } else {
        clamp(app.detail.width, app.shell.window_w)
    }
}

fn body(
    app: &App,
    cx: &mut Cx<App>,
    tk: &Tk,
    o: &Open,
    r: &Value,
    layer: &mut Vec<El>,
    dock_width: Option<f32>,
) -> (El, Option<El>) {
    let mut loan_actions = None;
    // Loan transactions are counted together under their loan in the Linked tab.
    let linked_count = usize::from(r["pair"].is_object());
    // The tab panel's width as laid out last frame.
    let w = cx
        .layout_size(&format!("txd-tabpanel-{}", o.tab.code()))
        .map(|[w, _]| w)
        .unwrap_or(0.0);
    let tab_body: El = match o.tab {
        Tab::Details => super::tabs::details(app, tk, o, r, w),
        Tab::Classify => super::tabs::classify(app, tk, o, r, layer, &mut loan_actions),
        Tab::Pricing => super::tabs::pricing(app, tk, o, r, layer),
        Tab::Tax => super::tax::tax(app, tk, o, r, layer),
        Tab::Linked => super::linked::linked(app, tk, o, r),
    };
    let tabs = tab_strip(cx, tk, o, linked_count);
    let form = col()
        .w_full()
        .min_w(0.)
        .key(format!("txd-tabpanel-{}", o.tab.code()))
        .role("tabpanel")
        .label(o.tab.label())
        .child(tab_body);
    let rail = col()
        .w_full()
        .min_w(0.0)
        .gap(tk.r(0.75))
        .child(super::rail::attachments(app, tk, o))
        .child(super::rail::history(app, tk, o));
    let mut left = col().w_full().min_w(0.0).gap(tk.r(1.0));
    if let Some(b) = super::header::banner(app, tk, o, r) {
        left = left.child(b);
    }
    if let Some(sp) = super::dialogs::split_card(app, tk, o, r, layer) {
        left = left.child(sp);
    }
    let mut section = super::graph::section(app, cx, tk, r, layer);
    let graph = section
        .graph
        .map(|g| col().key("txd-graph-area").w_full().child(g));
    // Two columns once the detail container is at least 72 rem wide:
    // `grid-cols-[minmax(0,1fr)_minmax(400px,460px)]` (CSS px; the right column takes its 460).
    // Choose columns from this frame's dock width, less its left border. Using the
    // previous scroll width briefly sizes the graph and tabs for the wrong layout.
    let width = match dock_width {
        Some(w) => w - 1.0,
        None => cx.layout_size("txd-scroll").map_or(0.0, |[w, _]| w),
    };
    let wide = width >= tk.r(72.0);
    let grid = if wide {
        row()
            .w_full()
            .gap(tk.r(1.0))
            .items_start()
            .child(left.children(graph).grow(1.0).min_w(0.0))
            .child(
                col()
                    .w(460.)
                    .gap(tk.r(1.))
                    .child(tabs)
                    .child(form)
                    .child(rail),
            )
    } else {
        // Keep navigation above even a long list of inputs. Put the active editor
        // first while retaining the graph and its rows below it.
        let stack = left.child(tabs);
        if o.tab == Tab::Details {
            stack.children(graph).child(form).child(rail)
        } else {
            stack.child(form).child(rail).children(graph)
        }
    };
    // `p-4 sm:p-6`: the breakpoint is the window's (640 px), not the panel's.
    let pad = if app.shell.window_w <= 0.0 || app.shell.window_w >= 640.0 {
        tk.r(1.5)
    } else {
        tk.r(1.0)
    };
    let mut content = col().w_full();
    if dock_width.is_some() {
        // Hosted: the header scrolls away with the body.
        content = content.child(super::header::header(
            app,
            tk,
            o,
            r,
            false,
            section.swap.take(),
            wide,
        ));
    }
    // Keep the swap scrollable on small sheets with a fixed amount header.
    content = content.child(
        col()
            .w_full()
            .px(pad)
            .py(tk.r(1.))
            .gap(tk.r(1.))
            .children(section.swap)
            .child(grid),
    );
    let scroll = col()
        .key("txd-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(|at: rune::ScrollPos| SCROLL_Y.with(|c| c.set(at.offset[1])))
        .child(content);
    (scroll, loan_actions)
}

/// The docked panel (or None while closed / shown as a sheet).
pub fn dock(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> Option<El> {
    let o = app.detail.open.as_deref()?;
    // The window width as laid out (the shell's stored width lags the first frame).
    let sheet = sheet_at(
        cx.layout_size("sh-root")
            .map(|[w, _]| w)
            .unwrap_or(app.shell.window_w),
    );
    let width = (!sheet).then(|| dock_width(app, cx));
    // The body mounts listboxes while it builds. Insert the sheet below them.
    let panel_layer = layer.len();
    let mut panel = col()
        .key("txd-panel")
        .on_key_preview(crate::assistant::panel::cycle_key)
        .role("complementary")
        .label(t("assistant:panel.surfaceDetails"))
        .h_full()
        .min_h(0.0)
        .fill(tk.background);
    if !sheet {
        panel = panel.child(tab_bar(app, tk, o, layer));
    }
    match &o.record {
        None => panel = panel.child(status_body(tk, o)),
        // Graph focus: the graph takes the whole body (no header, tabs or footer).
        Some(r) if super::graph::focus_shown(app) => {
            panel = panel.child(super::graph::focus_view(
                app,
                cx,
                tk,
                r,
                Some(tab_label(app, o)),
            ))
        }
        Some(r) => {
            if sheet {
                panel = panel.child(super::header::header(app, tk, o, r, true, None, false));
            }
            let (scroll, loan_actions) = body(app, cx, tk, o, r, layer, width);
            panel = panel.child(scroll);
            if let Some(actions) = loan_actions {
                panel = panel.child(
                    row()
                        .key("txd-loan-footer")
                        .w_full()
                        .px(tk.r(1.))
                        .py(tk.r(0.75))
                        .border_sides([1., 0., 0., 0.], tk.border)
                        .child(el().grow(1.))
                        .child(actions.min_w(0.).shrink()),
                );
            }
            if o.dirty().count > 0 || o.saving || o.save_error.is_some() {
                panel = panel.child(footer(app, tk, o));
            }
        }
    }
    let Some(w) = width else {
        layer.insert(
            panel_layer,
            crate::shell::sheet_backdrop(tk, "txd-sheet-scrim")
                .on_press(super::close)
                .role("none"),
        );
        layer.insert(
            panel_layer + 1,
            row()
                .key("txd-sheet-layer")
                .pin(
                    Some(0.0),
                    Some(crate::shell::window_top_inset()),
                    Some(0.0),
                    Some(0.0),
                )
                .pl(tk.r(3.0))
                .justify_end()
                .child(
                    panel
                        .w_full()
                        .max_w(1120.0)
                        .border_sides([0.0, 0.0, 0.0, 1.0], tk.border)
                        .box_shadow(rune::Shadow {
                            x: -8.0,
                            blur: 40.0,
                            color: Color::BLACK.alpha(0.35),
                            ..Default::default()
                        })
                        .modal_tx(true, |a: &mut App, tx: &mut Tx| {
                            if super::graph::focus_shown(a) {
                                super::graph::collapse(a, tx);
                            } else {
                                super::close(a);
                            }
                        }),
                ),
        );
        // Nested dialogs must sit above the sheet and its backdrop.
        super::dialogs::mount(app, tk, o, layer);
        return None;
    };
    // `border-l`: a CSS border, so the panel's content starts after it.
    super::dialogs::mount(app, tk, o, layer);
    let outer = row()
        .key("txd-dock")
        .w(w)
        .min_w(w)
        .h_full()
        .min_h(0.0)
        .border_sides([0.0, 0.0, 0.0, 1.0], tk.border)
        .border_layout();
    Some(
        outer
            .child(resize_handle(tk))
            .child(panel.grow(1.0).min_w(0.0)),
    )
}

/// The page column is hidden while the panel is maximized (the shell leaves it out, so its texts
/// and controls leave the accessibility tree as the web's do).
pub fn page_hidden(app: &App) -> bool {
    app.detail.open.is_some() && app.detail.maximized && !sheet_mode(app)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Key;

    fn editor_window() -> rune::Runtime<App> {
        let size = (1280., 900.);
        let mut spec =
            rune::AppSpec::new("editor", size, crate::app::tests::quiet_app, |app, cx| {
                let mut layer = vec![];
                let panel = dock(app, cx, &app.tk(), &mut layer).unwrap();
                rune_kit::root(row().w_full().h_full().child(panel), layer)
            });
        spec.on_key = Some(crate::txdetail::on_key);
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.state.shell.window_w = size.0;
        rt.state.shell.window_h = size.1;
        let mut open = Open::new("row", Tab::Classify, vec![]);
        open.record = Some(serde_json::json!({"id":"row"}));
        open.draft.label = "Income".into();
        rt.state.detail.open = Some(Box::new(open));
        rt.frame(1. / 60.);
        rt
    }

    fn enter(rt: &mut rune::Runtime<App>, mods: rune::Mods) {
        rt.key(KeyEvent {
            key: Key::Enter,
            mods,
        });
        rt.frame(1. / 60.);
    }

    #[test]
    fn search_keeps_recommendations_and_ambiguous_names_with_the_right_loan() {
        use crate::app::tests::{answer, inject_ticket};
        use crate::txdetail::loan;
        use serde_json::json;
        let mut rt = editor_window();
        rt.update(|a, _| {
            a.onboarding.identity = Some(Default::default());
            a.navigate("/transactions");
            let mut o = Open::new("row", Tab::Classify, vec![]);
            o.record = Some(json!({"id":"row","type":"Receive","asset":"BTC","amountSat":1000}));
            o.loading = false;
            o.generation = Some(a.book_generation);
            o.scope = Some(a.expected_scope());
            a.detail.open = Some(Box::new(o));
            a.detail.loans_generation = a.book_generation;
            a.detail.loans = Some(vec![json!({"transaction_id":"first","role":"collateral_lock","asset":"BTC"})]);
            loan::choose(a, loan::COLLATERAL);
            let mut choices: Vec<_> = (0..8).map(|i| json!({
                "name":"Firefish","source":format!("source-{i}"),"date":"2025-03-02",
                "plan_digest":format!("token-{i}"),"before_msat":"20000000000","after_msat":"19999000000"
            })).collect();
            choices[0]["match"] = json!("path");
            choices[0]["name"] = json!("Other");
            let (id, ticket) = inject_ticket(a, "ui.loans.review", "txd.collateral");
            a.detail.open.as_mut().unwrap().collateral.ticket = Some(ticket);
            answer(a,&id,"ui.loans.review",json!({"transaction":"row","send":false,"amount_msat":"1000000","choices":choices}));
            a.pump();
        });
        rt.frame(1. / 60.);
        assert!(rt.find("txd-loan-search").is_none());
        rt.click("txd-loan-select");
        rt.frame(1. / 60.);
        let reason = t("transactions:collateral.path");
        assert!(rt.accessibility_json().to_string().contains(&reason));
        rt.click("txd-loan-search");
        rt.paste("Firefish");
        rt.frame(1. / 60.);
        assert!(!rt.accessibility_json().to_string().contains(&reason));
        assert!(rt.find("txd-move-existing-0").is_none());
        rt.click("txd-move-existing-1");
        rt.frame(1. / 60.);
        let tree = rt.accessibility_json().to_string();
        assert!(tree.contains("Firefish · source-1"));
        assert!(!tree.contains("source-2"));
        assert!(rt.find("txd-loan-footer").is_some());
        rt.click("txd-collateral-back");
        rt.frame(1. / 60.);
        assert!(rt.find("txd-move-existing-0").is_none());
        assert!(rt.find("txd-loan-footer").is_none());
    }

    #[test]
    fn long_history_keeps_the_current_payment_and_filters_without_changing_the_target() {
        use crate::app::tests::{answer, drop_answers};
        use crate::txdetail::collateral;
        use serde_json::json;
        let mut rt = editor_window();
        let mut history: Vec<_>=(0..19).map(|i|json!({"transaction":format!("old-{i}"),"kind":"topup","amount_msat":"100","date":"2025-01-01"})).collect();
        history.push(
            json!({"transaction":"row","kind":"topup","amount_msat":"100","date":"2025-04-04"}),
        );
        let reply = |rt: &mut rune::Runtime<App>, data| {
            rt.update(|a, _| {
                let id = a
                    .pending
                    .iter()
                    .find(|(_, (tag, _, _))| *tag == "txd.collateral")
                    .unwrap()
                    .0
                    .clone();
                drop_answers(a);
                answer(a, &id, "ui.loans.review", data);
                a.pump();
            });
            rt.frame(1. / 60.);
        };
        rt.update(|a, _| {
            a.onboarding.identity = Some(Default::default());
            a.navigate("/transactions");
            let mut o = Open::new("row", Tab::Classify, vec![]);
            o.record = Some(json!({"id":"row","type":"Send","asset":"BTC","amountSat":-1000}));
            o.loading = false;
            o.generation = Some(a.book_generation);
            o.scope = Some(a.expected_scope());
            a.detail.open = Some(Box::new(o));
            a.detail.loans_generation = a.book_generation;
            a.detail.loans = Some(vec![
                json!({"transaction_id":"row","role":"collateral_lock","asset":"BTC"}),
            ]);
            assert!(collateral::poll(a));
        });
        reply(
            &mut rt,
            json!({"transaction":"row","send":true,"history":history,"can_correct":true,
            "changes":[{"action":"rename","plan_digest":"rename"},{"action":"remove","plan_digest":"remove"}]}),
        );
        assert!(rt.find("txd-loan-select").is_some());
        assert!(rt.find("txd-loan-leg-row").is_none());
        assert!(rt.find("txd-loan-actions").is_none());
        assert!(rt.find("txd-loan-leg-old-0").is_none());
        let click = |rt: &mut rune::Runtime<App>, key: &str| {
            rt.click(key);
            rt.frame(1. / 60.);
        };
        click(&mut rt, "txd-loan-history");
        assert!(rt.find("txd-loan-leg-old-0").is_some());
        click(&mut rt, "txd-loan-select");
        let groups:Vec<_>=(0..100).map(|i|json!({"source":format!("pledge-{i}"),"name":format!("Loan {i}"),"date":"2025-01-03","remaining_msat":"5000000"})).collect();
        reply(
            &mut rt,
            json!({"transaction":"row","history":history,"correction":{},"destinations":groups}),
        );
        assert!(rt.find("txd-payment-0").is_none());
        assert!(rt.find("txd-loan-footer").is_none());
        assert!(rt.find("txd-move-remove").is_none());
        click(&mut rt, "txd-loan-search");
        rt.paste("lOaN 98");
        rt.frame(1. / 60.);
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Default::default(),
        });
        rt.frame(1. / 60.);
        assert!(rt.find("txd-loan-search").is_none());
        assert!(rt.find("txd-loan-footer").is_none());
        click(&mut rt, "txd-loan-select");
        reply(
            &mut rt,
            json!({"transaction":"row","history":history,"correction":{},"destinations":groups}),
        );
        assert!(rt.find("txd-move-existing-0").is_some());
        click(&mut rt, "txd-loan-search");
        rt.paste("lOaN 98");
        rt.frame(1. / 60.);
        assert!(rt.find("txd-move-existing-0").is_none());
        click(&mut rt, "txd-move-existing-98");
        let edits = json!({"row":{"existing":"pledge-98"}});
        assert_eq!(rt.state.sent.last().unwrap().1["correction"], edits);
        reply(
            &mut rt,
            json!({"transaction":"row","history":history,"correction":edits,"destinations":groups,
            "effects":[{"original":true,"short":{"transaction":"old-17","date":"2025-01-01","msat":"100"}}]}),
        );
        let (_, y) = rt.find("txd-correction-cancel").unwrap();
        assert!(y > 0. && y < rt.state.shell.window_h);
        assert!(rt.find("txd-payment-17").is_some());
        assert!(rt.find("txd-payment-0").is_none());
        click(&mut rt, "txd-correction-cancel");
        assert!(rt.find("txd-loan-footer").is_none());
        assert!(
            !rt.state
                .sent
                .iter()
                .any(|(kind, _)| kind == "ui.loans.apply")
        );
    }

    #[test]
    fn dependent_return_and_pledge_share_one_confirmed_correction() {
        use crate::app::tests::answer;
        use crate::txdetail::collateral;
        use serde_json::json;
        let mut rt = editor_window();
        rt.update(|a, tx| {
            tx.instant();
            a.onboarding.identity = Some(Default::default());
            a.navigate("/transactions");
            let mut o = Open::new("row", Tab::Classify, vec![]);
            o.record = Some(json!({"id":"row","type":"Send","asset":"BTC","amountSat":-1000}));
            o.loading = false;
            o.generation = Some(a.book_generation);
            o.scope = Some(a.expected_scope());
            a.detail.open = Some(Box::new(o));
            a.detail.loans_generation = a.book_generation;
            a.detail.loans = Some(vec![json!({"transaction_id":"row","role":"collateral_lock","asset":"BTC"})]);
            assert!(collateral::poll(a));
            let id = a.pending.iter().find(|(_, (tag,_,_))| *tag=="txd.collateral").unwrap().0.clone();
            crate::app::tests::drop_answers(a);
            answer(a,&id,"ui.loans.review",json!({
                "transaction":"row","send":true,"remaining_msat":"0","review":false,
                "can_correct":true,"dependent_returns":true,"changes":[{"action":"rename","plan_digest":"rename"}],
                "history":[{"transaction":"row","kind":"initial","date":"2025-03-02","amount_msat":"1000000"},
                           {"transaction":"back","kind":"return","date":"2025-04-04","amount_msat":"1000000"}]
            }));
            a.pump();
        });
        rt.frame(1. / 60.);
        assert!(
            rt.find("txd-loan-returned").is_some(),
            "{}",
            rt.accessibility_json()
        );
        assert!(rt.find("txd-loan-remove").is_none());
        assert!(rt.find("txd-loan-leg-back").is_none());
        rt.click("txd-loan-history");
        rt.frame(1. / 60.);
        assert!(rt.find("txd-loan-leg-back").is_some());
        let reason = t("transactions:collateral.dependent");
        assert!(!rt.accessibility_json().to_string().contains(&reason));
        let reply = |rt: &mut rune::Runtime<App>, edits: serde_json::Value, token: Option<&str>| {
            rt.update(|a,_|{
                let id = a.pending.iter().find(|(_, (tag,_,_))| *tag=="txd.collateral").unwrap().0.clone();
                assert_eq!(a.sent.last().unwrap().1["correction"],edits);
                crate::app::tests::drop_answers(a);
                answer(a,&id,"ui.loans.review",json!({
                    "transaction":"row","correction":edits,"plan_digest":token,
                    "history":[{"transaction":"row","kind":"initial","date":"2025-03-02","amount_msat":"1000000"},
                           {"transaction":"back","kind":"return","date":"2025-04-04","amount_msat":"1000000"}],
                    "destinations":[],"effects":[{"original":true,"remaining_msat":"0","after_msat":"0",
                    "short":if !edits["row"].is_null() && edits["back"].is_null() {json!({"transaction":"back","date":"2025-04-04","msat":"1000000"})} else {serde_json::Value::Null}}]
                }));
                a.pump();
            });
            rt.frame(1. / 60.);
        };
        let click = |rt: &mut rune::Runtime<App>, key: &str| {
            rt.click(key);
            rt.frame(1. / 60.);
        };
        // Changing the label also previews any dependent returns. Cancelling restores both fields.
        click(&mut rt, "txd-label");
        click(&mut rt, "txd-label-opt-Unlabeled");
        rt.update(|a,_| {
            let id = a.pending.iter().find(|(_, (tag,_,_))| *tag=="txd.collateral").unwrap().0.clone();
            crate::app::tests::drop_answers(a);
            answer(a,&id,"ui.loans.review",json!({
                "transaction":"row","send":true,"remaining_msat":"0","review":false,
                "can_correct":true,"dependent_returns":true,"changes":[{"action":"rename","plan_digest":"rename"}],
                "history":[{"transaction":"row","kind":"initial"},{"transaction":"back","kind":"return"}]
            }));
            a.pump();
        });
        reply(&mut rt, json!({"row":"remove"}), None);
        assert!(rt.find("txd-payment-1").is_some());
        assert!(rt.find("txd-loan-select").is_none());
        click(&mut rt, "txd-correction-cancel");
        assert_eq!(rt.state.detail.open.as_ref().unwrap().loan_pick, None);
        click(&mut rt, "txd-loan-select");
        reply(&mut rt, json!({}), None);
        click(&mut rt, "txd-move-new");
        reply(&mut rt, json!({"row":"new"}), None);
        click(&mut rt, "txd-correction-save");
        click(&mut rt, "txd-correction-cancel");
        assert!(rt.find("txd-loan-returned").is_some());
        click(&mut rt, "txd-loan-select");
        reply(&mut rt, json!({}), None);
        click(&mut rt, "txd-move-new");
        reply(&mut rt, json!({"row":"new"}), None);
        click(&mut rt, "txd-payment-1");
        click(&mut rt, "txd-move-new");
        let edits = json!({"row":"new","back":"new"});
        reply(&mut rt, edits.clone(), Some("joint"));
        assert!(
            !rt.state
                .sent
                .iter()
                .any(|(method, _)| method == "ui.loans.apply")
        );
        click(&mut rt, "txd-correction-save");
        let writes = rt
            .state
            .sent
            .iter()
            .filter(|(method, _)| method == "ui.loans.apply")
            .collect::<Vec<_>>();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].1["correction"], edits);
        assert_eq!(writes[0].1["plan_digest"], "joint");
        assert_eq!(writes[0].1["expected_scope"], rt.state.expected_scope());
    }

    #[test]
    fn classify_keeps_new_collateral_and_top_up_distinct() {
        use crate::app::tests::{answer, inject_ticket};
        use crate::txdetail::loan;
        use serde_json::json;

        let mut rt = editor_window();
        rt.update(|a, tx| {
            tx.instant();
            a.onboarding.identity = Some(Default::default());
            a.navigate("/transactions");
            let mut o = Open::new("row", Tab::Classify, vec![]);
            o.record = Some(json!({"id":"row","type":"Send","asset":"BTC","amountSat":-1000}));
            o.loading = false;
            o.generation = Some(a.book_generation);
            o.scope = Some(a.expected_scope());
            a.detail.open = Some(Box::new(o));
            a.detail.loans_generation = a.book_generation;
            a.detail.loans = Some(vec![
                json!({"transaction_id":"first","role":"collateral_lock",
                "description":"First loan"}),
            ]);
            loan::choose(a, loan::COLLATERAL);
            let (id, ticket) = inject_ticket(a, "ui.loans.review", "txd.collateral");
            a.detail.open.as_mut().unwrap().collateral.ticket = Some(ticket);
            answer(
                a,
                &id,
                "ui.loans.review",
                json!({
                    "transaction":"row","send":true,"amount_msat":"1000000","choices":[
                        {"plan_digest":"new","after_msat":"1000000"},
                        {"plan_digest":"add","source":"first","date":"2025-03-02",
                         "before_msat":"2000001","after_msat":"3000001"}
                    ]
                }),
            );
            a.pump();
        });
        rt.frame(1. / 60.);
        assert!(rt.find("txd-move-new").is_none());
        rt.click("txd-loan-select");
        rt.frame(1. / 60.);
        assert!(rt.find("txd-move-new").is_some());
        assert!(rt.find("txd-loan-search").is_none());
        rt.click("txd-move-existing-1");
        rt.frame(1. / 60.);
        let tree = rt.accessibility_json().to_string();
        assert!(tree.contains(&t("transactions:collateral.confirmTopup")));
        assert!(tree.contains("First loan") && tree.contains("₿0.00003000001"));
        rt.click("txd-loan-select");
        rt.frame(1. / 60.);
        rt.click("txd-move-new");
        rt.frame(1. / 60.);
        let tree = rt.accessibility_json().to_string();
        assert!(tree.contains(&t("transactions:collateral.confirmNew")));
        assert!(!tree.contains("First loan"));
        assert!(
            !rt.state
                .sent
                .iter()
                .any(|(kind, _)| kind == "ui.loans.apply")
        );
        rt.click("txd-collateral-apply");
        let writes: Vec<_> = rt
            .state
            .sent
            .iter()
            .filter(|(kind, _)| kind == "ui.loans.apply")
            .collect();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].1["plan_digest"], "new");
    }

    #[test]
    fn enter_confirms_a_dirty_record_once_and_respects_the_note_editor() {
        let mut rt = editor_window();
        enter(&mut rt, rune::Mods::NONE);
        enter(&mut rt, rune::Mods::NONE);
        assert_eq!(rt.state.sent.len(), 1);
        assert_eq!(rt.state.sent[0].0, "ui.transactions.metadata.update");
        let mut rt = editor_window();
        rt.click("txd-note");
        enter(&mut rt, rune::Mods::NONE);
        assert!(rt.state.sent.is_empty());
        assert_eq!(rt.state.detail.note.text, "\n");
        enter(
            &mut rt,
            rune::Mods {
                cmd: true,
                ..Default::default()
            },
        );
        assert_eq!(rt.state.sent.len(), 1);
        assert_eq!(rt.state.sent[0].0, "ui.transactions.metadata.update");
    }

    #[test]
    fn exclusion_is_optional_private_and_part_of_the_same_save() {
        let mut rt = editor_window();
        rt.key(KeyEvent {
            key: Key::Text("e".into()),
            mods: rune::Mods::NONE,
        });
        rt.frame(1. / 60.);
        assert!(rt.find("txd-exclusion").is_some());
        assert!(rt.find("txd-banner-excluded").is_none());
        rt.click("txd-reason");
        rt.key(KeyEvent {
            key: Key::Text("  Multisig-Test  ".into()),
            mods: rune::Mods::NONE,
        });
        rt.frame(1. / 60.);
        rt.click("txd-exclusion");
        rt.frame(1. / 60.);
        assert!(rt.find("txd-include").is_some());
        assert!(
            rt.accessibility_json()
                .to_string()
                .contains("Multisig-Test")
        );
        rt.update(|a, _| a.prefs.privacy = crate::app::Privacy::HideAmounts);
        rt.frame(1. / 60.);
        assert!(
            !rt.accessibility_json()
                .to_string()
                .contains("Multisig-Test")
        );
        rt.click("txd-include");
        rt.frame(1. / 60.);
        assert!(rt.find("txd-reason").is_none());
        assert!(
            rt.state
                .detail
                .open
                .as_ref()
                .unwrap()
                .exclude_reason
                .text
                .is_empty()
        );
        enter(&mut rt, rune::Mods::NONE);
        assert!(rt.state.sent[0].1.get("reason").is_none());
        assert!(rt.state.sent[0].1.get("excluded").is_none());

        let mut rt = editor_window();
        rt.key(KeyEvent {
            key: Key::Text("e".into()),
            mods: rune::Mods::NONE,
        });
        rt.frame(1. / 60.);
        rt.click("txd-reason");
        rt.key(KeyEvent {
            key: Key::Text("  Multisig-Test  ".into()),
            mods: rune::Mods::NONE,
        });
        enter(&mut rt, rune::Mods::NONE);
        assert_eq!(rt.state.sent.len(), 1);
        let args = &rt.state.sent[0].1;
        assert_eq!(args["reason"], "Multisig-Test");
        assert_eq!(args["excluded"], true);
        assert!(args.get("note").is_none());
        assert!(args["tags"].is_array());
    }

    #[test]
    fn return_after_changing_a_label_confirms_instead_of_reopening_the_list() {
        let mut rt = editor_window();
        rt.click("txd-label");
        rt.frame(1. / 60.);
        // Showing every label keeps the list open.
        rt.click("txd-label-more");
        rt.frame(1. / 60.);
        rt.click("txd-label-opt-Review");
        rt.frame(1. / 60.);
        assert!(rt.state.sent.is_empty());
        enter(&mut rt, rune::Mods::NONE);
        assert_eq!(rt.state.sent.len(), 1);
        assert_eq!(rt.state.sent[0].0, "ui.transactions.metadata.update");
    }

    #[test]
    fn link_dialog_owns_return_even_with_a_dirty_record_underneath() {
        let mut rt = editor_window();
        rt.update(|a, tx| {
            tx.instant();
            let o = a.detail.open.as_mut().unwrap();
            o.links_open = true;
        });
        rt.frame(1. / 60.);
        rt.click("txd-links-input");
        rt.key(KeyEvent {
            key: Key::Text("https://example.test/receipt".into()),
            mods: rune::Mods::NONE,
        });
        enter(&mut rt, rune::Mods::NONE);
        assert!(rt.state.sent.is_empty());
        assert!(
            rt.state
                .detail
                .open
                .as_ref()
                .unwrap()
                .link_urls
                .text
                .contains('\n')
        );
        enter(
            &mut rt,
            rune::Mods {
                ctrl: true,
                ..Default::default()
            },
        );
        assert_eq!(rt.state.sent.len(), 1);
        assert_eq!(rt.state.sent[0].0, "ui.attachments.add");
    }

    fn detail_window() -> rune::Runtime<App> {
        detail_window_at((1750., 1100.))
    }

    fn detail_window_at(size: (f32, f32)) -> rune::Runtime<App> {
        let mut spec =
            rune::AppSpec::new("detail", size, crate::app::tests::quiet_app, |app, cx| {
                let mut layer = vec![];
                let panel = dock(app, cx, &app.tk(), &mut layer);
                // During expansion the page contents can still have their pre-resize width.
                let main = col().key("app-main").w_full().min_w(if app.graph.expanded {
                    850.
                } else {
                    0.
                });
                let page = row()
                    .key("page-dock-row")
                    .w_full()
                    .h_full()
                    .child(col().grow(1.).w(0.).min_w(0.).child(main))
                    .children(panel);
                rune_kit::root(page, layer)
            });
        spec.on_key = Some(crate::txdetail::on_key);
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.state.shell.window_w = size.0;
        rt.state.prefs.scale = 1.1;
        rt.state.prefs.ai_features = false;
        let mut open = Open::new("row", Tab::Details, vec![]);
        open.record = Some(serde_json::json!({"id":"row","chain":"bitcoin"}));
        rt.state.detail.open = Some(Box::new(open));
        rt.state.detail.tabs.push(crate::txdetail::TabSlot {
            parked: None,
            pinned: false,
        });
        rt.frame(1. / 60.);
        rt
    }

    fn context_menu(rt: &mut rune::Runtime<App>, key: &str) {
        rt.frame(1. / 60.);
        let (x, y) = rt.find(key).unwrap();
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(1. / 60.);
        assert!(rt.find("txd-tab-context-menu").is_some());
    }

    #[test]
    fn reorder_and_bulk_close_preserve_active_and_parked_drafts() {
        use crate::txdetail::{activate, open, pin};
        let mut rt = detail_window();
        rt.update(|a, tx| {
            a.detail.open.as_mut().unwrap().draft.label = "unsaved".into();
            pin(a);
            open(a, "keep", "details");
            pin(a);
            open(a, "clean", "details");
            let keys: Vec<_> = (0..3).map(|i| slot_open(a, i).unwrap().serial).collect();
            move_tab(a, keys[0], keys[2], tx);
            assert_eq!(a.detail.active_tab, 1);
            assert_eq!(slot_open(a, 1).unwrap().serial, keys[2]);
            assert_eq!(slot_open(a, 2).unwrap().draft.label, "unsaved");
            activate(a, 0);
        });
        context_menu(&mut rt, "txd-tab-label-0");
        rt.click_by_role("menuitem", &t("assistant:panel.closeRight"));
        assert_eq!(rt.state.detail.tabs.len(), 2);
        assert_eq!(slot_open(&rt.state, 1).unwrap().draft.label, "unsaved");
        assert_eq!(rt.state.detail.active_tab, 0);
        rt.update(|a, _| activate(a, 1));
        context_menu(&mut rt, "txd-tab-label-0");
        rt.click_by_role("menuitem", &t("assistant:panel.closeOthers"));
        assert_eq!(rt.state.detail.tabs.len(), 2);
        assert_eq!(
            rt.state.detail.open.as_ref().unwrap().draft.label,
            "unsaved"
        );
    }

    #[test]
    fn bulk_close_keeps_refund_writes_and_loan_edits_in_the_exit_guard() {
        use crate::txdetail::{loan::Loan, open, pin};
        let mut rt = detail_window();
        rt.update(|a, _| {
            pin(a);
            open(a, "refund", "details");
            a.detail.open.as_mut().unwrap().refund.busy = true;
            pin(a);
            open(a, "loan", "details");
            a.detail.open.as_mut().unwrap().loan_pick = Some(Loan::Borrowed);
            let serials: Vec<_> = (0..3).map(|i| slot_open(a, i).unwrap().serial).collect();
            close_group(a, 0, false, &serials);
            assert_eq!(a.detail.tabs.len(), 3);
            assert!(a.detail.saving());
            assert!(a.detail.unsaved());
        });
    }

    #[test]
    fn control_tab_and_arrow_keys_visit_each_transaction() {
        let mut rt = detail_window();
        rt.update(|a, tx| {
            crate::txdetail::pin(a);
            crate::txdetail::open(a, "second", "details");
            tx.focus("txd-tab-label-1", true);
        });
        rt.frame(0.02);
        for (key, ctrl, shift, expected) in [
            (rune::Key::Tab, true, false, 0),
            (rune::Key::Tab, true, true, 1),
            (rune::Key::Left, false, false, 0),
        ] {
            rt.key(KeyEvent {
                key,
                mods: rune::Mods {
                    ctrl,
                    shift,
                    ..Default::default()
                },
            });
            rt.frame(0.02);
            assert_eq!(rt.state.detail.active_tab, expected);
        }
    }

    #[test]
    fn tab_menu_pins_a_parked_preview_without_switching_or_replacing_it() {
        use crate::txdetail::{activate, open, pin};
        for lang in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
            crate::i18n::set_lang(lang);
            let mut rt = detail_window();
            rt.update(|a, tx| {
                tx.instant();
                pin(a);
                open(a, "preview", "details");
                activate(a, 0);
            });
            context_menu(&mut rt, "txd-tab-label-1");
            rt.click_by_role("menuitem", &t("assistant:panel.pin"));
            assert_eq!(rt.state.detail.active_tab, 0);
            assert!(rt.state.detail.tab_menu.is_none());
            rt.update(|a, tx| {
                tx.instant();
                open(a, "next", "details");
            });
            assert_eq!(rt.state.detail.tabs.len(), 3);
            assert_eq!(slot_open(&rt.state, 1).unwrap().query, "preview");
            context_menu(&mut rt, "txd-tab-label-0");
            rt.click_by_role("menuitem", &t("assistant:panel.closeCurrentTab"));
            assert_eq!(rt.state.detail.active_tab, 1);
            assert_eq!(rt.state.detail.open.as_ref().unwrap().query, "next");
            assert_eq!(slot_open(&rt.state, 0).unwrap().query, "preview");
        }
    }

    #[test]
    fn keyboard_pin_does_not_save_or_close_the_dirty_detail() {
        let mut rt = detail_window();
        rt.update(|a, tx| {
            a.detail.open.as_mut().unwrap().draft.label = "Income".into();
            tx.focus("txd-tab-label-0", true);
        });
        rt.frame(1. / 60.);
        let sent = rt.state.sent.len();
        let menu_key = || KeyEvent {
            key: rune::Key::Function(10),
            mods: rune::Mods {
                shift: true,
                ..Default::default()
            },
        };
        rt.key(menu_key());
        rt.frame(1. / 60.);
        assert!(rt.find("txd-tab-context-menu").is_some());
        rt.key(KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::NONE,
        });
        rt.frame(1. / 60.);
        assert!(rt.find("txd-tab-context-menu").is_none());
        assert!(!rt.state.detail.tabs[0].pinned);
        rt.key(menu_key());
        rt.frame(1. / 60.);
        assert!(rt.find("txd-tab-context-menu").is_some());
        rt.key(KeyEvent {
            key: rune::Key::Enter,
            mods: rune::Mods::NONE,
        });
        rt.frame(1. / 60.);
        assert!(rt.state.detail.tabs[0].pinned);
        assert_eq!(rt.state.detail.open.as_ref().unwrap().draft.label, "Income");
        assert_eq!(rt.state.sent.len(), sent);
    }

    #[test]
    fn switching_or_replacing_a_preview_dismisses_its_menu() {
        use crate::txdetail::{activate, open, pin};
        let mut rt = detail_window();
        rt.update(|a, tx| {
            tx.instant();
            pin(a);
            open(a, "preview", "details");
        });
        context_menu(&mut rt, "txd-tab-label-1");
        rt.update(|a, _| activate(a, 0));
        rt.frame(1. / 60.);
        assert!(rt.find("txd-tab-context-menu").is_none());
        context_menu(&mut rt, "txd-tab-label-1");
        rt.update(|a, _| open(a, "replacement", "details"));
        rt.frame(1. / 60.);
        assert!(rt.find("txd-tab-context-menu").is_none());
        assert!(!rt.state.detail.tabs[1].pinned);
    }

    #[test]
    fn double_click_keeps_the_preview_and_middle_click_closes_only_that_tab() {
        let mut rt = detail_window();
        rt.click("txd-tab-label-0");
        rt.click("txd-tab-label-0");
        assert!(rt.state.detail.tabs[0].pinned);
        rt.update(|a, tx| {
            tx.instant();
            crate::txdetail::open(a, "next", "details");
        });
        rt.frame(1. / 60.);
        let (x, y) = rt.find("txd-tab-label-0").unwrap();
        rt.button_down(x, y, rune::PointerButton::Middle);
        rt.button_up(x, y, rune::PointerButton::Middle);
        rt.frame(1. / 60.);
        assert_eq!(rt.state.detail.tabs.len(), 1);
        assert_eq!(rt.state.detail.open.as_ref().unwrap().query, "next");
    }

    fn right_edge(rt: &rune::Runtime<App>, key: &str) -> f32 {
        let rect = rt
            .elements()
            .iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"))
            .rect;
        rect[0] + rect[2]
    }

    #[test]
    fn headline_and_toggle_follow_the_booked_asset_and_preserve_fractional_sats() {
        use crate::app::{Currency, Load, Privacy};
        let mut rt = detail_window();
        rt.state.overview = Load::Ready(crate::model::Snapshot {
            price_eur: 110.,
            ..Default::default()
        });
        for (code, unit, quoted) in [
            ("BTC", "BTC", true),
            ("LBTC", "L-BTC", true),
            ("USDT", "USDT", false),
        ] {
            rt.update(|a, _| {
                a.prefs.currency = Currency::Btc;
                a.prefs.privacy = Privacy::Normal;
                a.detail.open.as_mut().unwrap().record = Some(serde_json::json!({
                    "id":"row","asset":code,"amountSat":-123456789.001,
                    "rate":100,"eur":123.46,"fiatCurrency":"EUR"
                }));
            });
            rt.frame(1. / 60.);
            let amount = format!("1.23456789001 {unit}");
            assert!(rt.accessibility_json().to_string().contains(&amount));
            assert_eq!(rt.find("txd-value-now").is_some(), quoted);
            assert_eq!(rt.find("txd-rate-change").is_some(), quoted);
            rt.click("txd-amount-main");
            rt.frame(1. / 60.);
            assert!(rt.state.prefs.currency == Currency::Fiat);
            let tree = rt.accessibility_json().to_string();
            assert!(tree.contains(&amount));
            if code != "BTC" {
                assert!(tree.contains(&tr(
                    "transactions:detailHeader.showAsset",
                    &[("asset", unit)]
                )));
                assert!(!tree.contains(&t("chrome:currencyToggleText.showBitcoin")));
            }
            for mode in [Privacy::HideAmounts, Privacy::HideAll] {
                rt.update(|a, _| a.prefs.privacy = mode);
                rt.frame(1. / 60.);
                let tree = rt.accessibility_json().to_string();
                assert!(!tree.contains("1.23456789001"));
                assert!(!tree.contains(&crate::format::fiat(123.46, "EUR")));
                assert!(!tree.contains(&crate::format::fiat(110. * 1.23456789001, "EUR")));
                assert!(rt.find("txd-rate-change").is_none());
            }
        }
    }

    #[test]
    fn narrow_sheet_keeps_price_and_exclusion_choices_interactive() {
        let mut rt = detail_window_at((800., 840.));
        rt.click("txd-tab-pricing");
        rt.frame(1. / 60.);
        rt.click("txd-price-source");
        rt.frame(1. / 60.);
        // Rune can lift an anchored list for a direct click even when the
        // sheet follows it. Its dismiss target must also be above the sheet.
        let elements = rt.elements();
        let position = |key: &str| {
            elements
                .iter()
                .position(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key}"))
        };
        assert!(position("txd-sheet-layer") < position("txd-price-source-scrim"));
        assert!(position("txd-price-source-scrim") < position("txd-price-source-menu"));
        rt.click("txd-price-source-opt-manual_override");
        rt.frame(1. / 60.);
        let o = rt.state.detail.open.as_ref().unwrap();
        assert_eq!(
            o.draft.pricing_source_kind.as_deref(),
            Some("manual_override")
        );
        assert!(o.select.is_none());
        assert!(rt.find("txd-manual-price").is_some());
        rt.update(|a, _| super::super::exclusion::toggle(a.detail.open.as_mut().unwrap()));
        rt.frame(1. / 60.);
        rt.click("txd-reasons");
        rt.frame(1. / 60.);
        rt.click("txd-reasons-opt-duplicate");
        rt.frame(1. / 60.);
        let o = rt.state.detail.open.as_ref().unwrap();
        assert_eq!(
            o.exclude_reason.text,
            t("transactions:sheet.banner.reasons.duplicate")
        );
        assert!(o.select.is_none());
    }

    #[test]
    fn stacked_legs_keep_their_own_height_before_the_next_list_and_totals() {
        use crate::txdetail::graph::{self, Entry, Payload};
        for (inputs, outputs) in [(34, 1), (1, 34)] {
            let mut rt = detail_window_at((1160., 900.));
            let nodes = |count: usize| {
                (0..count)
                    .map(|i| serde_json::json!({"id":i.to_string(),"valueState":"missing"}))
                    .collect::<Vec<_>>()
            };
            let payload = Payload::parse(&serde_json::json!({
                "supportLevel":"partial", "inputs":nodes(inputs), "outputs":nodes(outputs)
            }))
            .unwrap();
            rt.update(move |app, tx| {
                tx.instant();
                app.prefs.scale = 1.;
                app.detail.maximized = true;
                graph::scene_local(app, "row", Entry::Ready(std::rc::Rc::new(payload)));
            });
            rt.frame(1. / 60.);
            let elements = rt.elements();
            let rect = |key: &str| {
                elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap()
                    .target
            };
            for (viewport, next) in [
                ("graph-legs-0-0", "graph-col-0-1"),
                ("graph-legs-0-1", "graph-totals"),
            ] {
                let [_, y, _, height] = rect(viewport);
                assert!(
                    y + height <= rect(next)[1] + 1.,
                    "{viewport} overlaps {next}"
                );
            }
        }
    }

    #[test]
    fn swap_selector_only_changes_the_graph_and_keeps_both_choices() {
        use crate::txdetail::graph::{self, Entry, Payload};
        fn check_summary(rt: &rune::Runtime<App>, wide: bool) {
            let elements = rt.elements();
            let bounds = |key: &str| {
                elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("missing {key}"))
                    .target
            };
            let [x, y, w, h] = bounds("graph-route");
            let [hx, hy, hw, hh] = bounds("txd-header");
            assert!(x >= hx && y >= hy && x + w <= hx + hw + 1. && y + h <= hy + hh + 1.);
            assert!(y + h <= bounds("graph-card")[1]);
            let [ax, ay, aw, ah] = bounds("txd-amount");
            let [dx, dy, dw, dh] = bounds("txd-timestamp");
            let [ix, iy, iw, ih] = bounds("txd-chain-actions");
            assert!(iy >= dy + dh && (ix + iw - dx - dw).abs() <= 1.);
            assert!(bounds("graph-investigate")[0] >= ix);
            if wide {
                assert!(x >= ax + aw);
                assert!(x + w <= ix);
            } else {
                assert!(y >= ay + ah);
                assert!(iy + ih <= y);
                assert!(ax + aw <= ix || ay + ah <= iy);
            }
            assert!(elements.iter().any(|e| {
                e.key.as_deref() == Some("graph-wallet")
                    && e.text
                        .as_deref()
                        .is_some_and(|s| s.contains("Liquid Operations"))
            }));
        }
        let mut rt = detail_window();
        let payload = Payload::parse(&serde_json::json!({
            "supportLevel": "partial",
            "transaction": {"externalId": "ab".repeat(32), "chain":"liquid", "network":"regtest"},
            "inputs": [{"id":"in-0","valueState":"missing"}],
            "outputs": [{"id":"out-0","valueState":"missing"}],
            "swapRoute": {
                "routeKind": "swap", "currentLeg": "in",
                "out": {"id":"other","wallet":{"label":"Spending"},"asset":"BTC","amountBtc":0.035},
                "in": {"id":"row","wallet":{"label":"Liquid Operations"},"asset":"LBTC","amountBtc":0.0341}
            }
        })).unwrap();
        assert!(payload.drawable() && payload.swap_route.is_some());
        rt.update(move |app, tx| {
            tx.instant();
            graph::scene_local(app, "row", Entry::Ready(std::rc::Rc::new(payload)));
            graph::scene_local(app, "other", Entry::Loading);
        });
        rt.frame(1. / 60.);
        assert!(graph::shown(&rt.state, "row").own);
        check_summary(&rt, false);
        assert!(rt.find("graph-route-in").is_some());
        assert!(rt.find("graph-row-0-input:in-0").is_some());
        assert!(rt.find("graph-row-0-output:out-0").is_some());
        assert!(graph::swap_frame(&rt.state, "row").is_none());
        rt.click("graph-route-in");
        rt.frame(1. / 60.);
        assert!(graph::swap_frame(&rt.state, "row").is_none());
        let bridge_bounds = |rt: &rune::Runtime<App>| {
            rt.elements()
                .iter()
                .find(|e| e.key.as_deref() == Some("graph-swap-bridge"))
                .unwrap()
                .target
        };
        let bridge = bridge_bounds(&rt);
        assert!(bridge[2] >= 60.);
        rt.click("graph-route-out");
        rt.frame(1. / 60.);
        assert!(graph::swap_frame(&rt.state, "row").is_some());
        rt.update(|a, tx| {
            a.clock += 0.25;
            graph::poll(a, tx);
        });
        rt.frame(1. / 60.);
        assert_eq!(
            graph::swap_frame(&rt.state, "row"),
            Some((graph::LegKey::Out, 12))
        );
        assert!(graph::swap_frame(&rt.state, "other").is_none());
        assert_eq!(bridge_bounds(&rt), bridge);
        rt.update(|a, tx| {
            a.clock += 0.25;
            graph::poll(a, tx);
        });
        rt.frame(1. / 60.);
        assert!(graph::swap_frame(&rt.state, "row").is_none());
        rt.state.shell.marks.set_reduced_for_test(true);
        assert!(!graph::shown(&rt.state, "row").own);
        assert_eq!(rt.state.detail.open.as_ref().unwrap().id(), Some("row"));
        rt.click("graph-route-in");
        rt.frame(1. / 60.);
        assert!(graph::shown(&rt.state, "row").own);
        assert!(graph::swap_frame(&rt.state, "row").is_none());
        rt.click("txd-tab-classify");
        rt.frame(1. / 60.);
        assert!(rt.find("txd-label").is_some());
        assert!(rt.find("graph-row-0-output:out-0").is_some());
        rt.update(|a, tx| {
            tx.instant();
            a.detail.maximized = true;
        });
        rt.frame(1. / 60.);
        check_summary(&rt, true);
        rt.update(|a, _| a.prefs.privacy = crate::app::Privacy::HideAll);
        rt.frame(1. / 60.);
        assert!(rt.find("graph-wallet").is_none());
        assert!(
            !rt.accessibility_json()
                .to_string()
                .contains("Liquid Operations")
        );
    }

    #[test]
    fn manual_pricing_masks_the_amount_rate_and_total() {
        let mut rt = detail_window();
        rt.update(|a, _| {
            a.detail.open.as_mut().unwrap().record.as_mut().unwrap()["amountSat"] =
                serde_json::json!(12345678);
            crate::txdetail::tabs::set_manual_exact(a);
            a.detail.price = rune::TextEdit::new("71234.56");
            a.detail.value = rune::TextEdit::new("8794.39");
        });
        rt.frame(1. / 60.);
        let visible = rt.accessibility_json().to_string();
        assert!(visible.contains("0.12345678 BTC"));
        for mode in [
            crate::app::Privacy::HideAmounts,
            crate::app::Privacy::HideAll,
        ] {
            rt.update(|a, _| a.prefs.privacy = mode);
            rt.frame(1. / 60.);
            let hidden = rt.accessibility_json().to_string();
            for value in ["0.12345678", "71234.56", "8794.39"] {
                assert!(!hidden.contains(value), "{value}");
            }
        }
    }

    /// The panel shows what a typed figure comes to and sends only what was typed: rounded to
    /// cents, the shown price of 650 for 0.03 BTC would book 650.0001.
    #[test]
    fn a_typed_sale_figure_shows_the_other_one_and_is_sent_alone() {
        use crate::txdetail::draft::{self, Figure};
        let mut rt = detail_window();
        rt.update(|a, _| {
            let o = a.detail.open.as_mut().unwrap();
            o.record = Some(
                serde_json::json!({"id": "row", "chain": "bitcoin", "type": "Sell",
                "amountSat": -3010000, "pricedAmountSat": 3000000}),
            );
            crate::txdetail::tabs::set_manual_exact(a);
        });
        for (figure, typed, shown, sent) in [
            (Figure::Value, "650", "21666.67", ["", "650"]),
            (Figure::Price, "70000,6", "2100.02", ["70000.6", ""]),
        ] {
            rt.update(|a, _| {
                match figure {
                    Figure::Price => a.detail.price = rune::TextEdit::new(typed),
                    Figure::Value => a.detail.value = rune::TextEdit::new(typed),
                }
                crate::txdetail::tabs::on_figure(a, figure);
            });
            rt.frame(1. / 60.);
            let visible = rt.accessibility_json().to_string();
            for text in [typed, shown, "without the network fee: 0.03000000 BTC"] {
                assert!(visible.contains(text), "{text}");
            }
            let o = rt.state.detail.open.as_ref().unwrap();
            let args = draft::save_args("row", &o.draft, &o.base, &[], Default::default());
            let figures = ["fiat_rate", "fiat_value"].map(|k| args[k].as_str().unwrap_or(""));
            assert_eq!(figures, sent);
            // The next read replaces both figures together.
            let read = draft::rebase(&o.draft, &o.base, &o.draft);
            assert_eq!(read.typed_figure, None);
        }
    }

    #[test]
    fn manual_price_fields_stay_in_their_columns() {
        let mut rt = detail_window();
        rt.update(|a, tx| {
            tx.instant();
            a.detail.maximized = true;
            crate::txdetail::tabs::set_manual_exact(a);
        });
        rt.frame(1. / 60.);
        let mut end = 0.;
        let right = right_edge(&rt, "txd-manual");
        for key in [
            "txd-manual-currency",
            "txd-manual-price",
            "txd-manual-value",
        ] {
            let rect = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap()
                .target;
            assert!(
                rect[0] >= end && rect[2] > 0.,
                "{key} overlaps the previous field"
            );
            end = rect[0] + rect[2];
            assert!(end <= right + 1., "{key} overflows the panel");
        }
    }

    #[test]
    fn discarding_an_edit_clears_the_error_and_hides_the_save_bar() {
        let mut rt = detail_window();
        assert!(rt.find("txd-footer").is_none());
        let o = rt.state.detail.open.as_mut().unwrap();
        o.draft.label = "Income".into();
        o.save_error = Some("failed".into());
        rt.frame(1. / 60.);
        rt.click("txd-discard");
        rt.frame(1. / 60.);
        assert!(rt.find("txd-footer").is_none());
    }

    #[test]
    fn leaving_the_graph_restores_the_original_panel_size() {
        use crate::txdetail::graph;
        for maximized in [false, true] {
            let mut rt = detail_window();
            rt.state.detail.maximized = maximized;
            graph::scene_expand(&mut rt.state);
            rt.frame(1. / 60.);
            rt.click("txd-maximize");
            rt.update(|a, tx| {
                graph::poll(a, tx);
            });
            assert!(!graph::focus_shown(&rt.state));
            assert_eq!(rt.state.detail.maximized, maximized);
        }
    }

    #[test]
    fn linked_never_offers_to_take_bitcoin_collateral_and_hides_loan_details() {
        use serde_json::json;
        let mut rt = editor_window();
        rt.update(|a,tx|{
            tx.instant();
            a.onboarding.identity=Some(Default::default());
            a.navigate("/transactions");
            let mut o=Open::new("row",Tab::Linked,vec![]);
            o.record=Some(json!({"id":"row","asset":"BTC","amountSat":-1000}));
            o.loading=false;
            o.generation=Some(a.book_generation);
            o.scope=Some(a.expected_scope());
            a.detail.open=Some(Box::new(o));
            a.detail.loans_generation=a.book_generation;
            a.detail.loans=Some(vec![
                json!({"transaction_id":"row","role":"collateral_lock","asset":"BTC","loan_id":"private-id"}),
                json!({"transaction_id":"top","role":"collateral_lock","asset":"BTC","loan_id":"private-id","description":"Private pledge"}),
                json!({"transaction_id":"other","role":"collateral_release","asset":"BTC"}),
            ]);
        });
        rt.frame(1. / 60.);
        assert!(rt.find("txd-loan-link-other").is_none());
        assert!(
            rt.accessibility_json()
                .to_string()
                .contains("Private pledge")
        );
        rt.update(|a, _| a.prefs.privacy = crate::app::Privacy::HideAmounts);
        rt.frame(1. / 60.);
        let tree = rt.accessibility_json().to_string();
        assert!(!tree.contains("Private pledge") && !tree.contains("private-id"));
        rt.update(|a, _| {
            a.prefs.privacy = crate::app::Privacy::Normal;
            a.detail.open.as_mut().unwrap().record.as_mut().unwrap()["asset"] = json!("LBTC");
            for mark in a.detail.loans.as_mut().unwrap() {
                mark["asset"] = json!("LBTC");
            }
        });
        rt.frame(1. / 60.);
        assert!(rt.find("txd-loan-link-other").is_some());
    }

    #[test]
    fn linked_loan_fits_the_narrow_german_dock_at_increased_zoom() {
        use crate::i18n::{Lang, set_lang};
        use serde_json::json;
        let mut rt = detail_window_at((1024., 768.));
        set_lang(Lang::De);
        rt.update(|a, tx| {
            tx.instant();
            a.prefs.lang = Lang::De;
            a.prefs.scale = 1.2;
            a.onboarding.identity = Some(Default::default());
            a.navigate("/transactions");
            a.detail.width = MIN_WIDTH;
            a.detail.open.as_mut().unwrap().tab = Tab::Linked;
            a.detail.loans_generation = a.book_generation;
            a.detail.loans = Some(
                ["row", "topup"]
                    .map(|id| {
                        json!({
                            "transaction_id":id, "role":"collateral_lock", "loan_id":"same-loan"
                        })
                    })
                    .to_vec(),
            );
        });
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        assert!(right_edge(&rt, "txd-tab-linked") <= right_edge(&rt, "txd-tabs"));
        assert!(rt.find("txd-open-pairing").is_none());
        assert!(
            rt.accessibility_json()
                .to_string()
                .contains(&crate::i18n::tc("transactions:linked.loanLegs", 2, &[]))
        );
        set_lang(Lang::En);
    }

    #[test]
    fn maximizing_details_fits_all_tabs_on_the_first_frame() {
        let mut rt = detail_window();
        rt.click("txd-maximize");
        assert!(rt.state.detail.maximized);
        assert!(right_edge(&rt, "txd-tab-linked") <= right_edge(&rt, "txd-tabs"));
    }

    #[test]
    fn expanded_graph_stays_inside_the_page_after_widening_the_dock() {
        let mut rt = detail_window();
        rt.update(|app, tx| {
            tx.instant();
            app.detail.width = 1100.;
        });
        rt.frame(1. / 60.);
        rt.update(crate::txdetail::graph::expand);
        rt.frame(1. / 60.);
        rt.update(|app, tx| {
            crate::txdetail::graph::poll(app, tx);
        });
        rt.frame(1. / 60.);
        assert!(rt.state.detail.maximized);
        assert!(crate::txdetail::graph::focus_shown(&rt.state));
        // The spring is still moving. Test its destination rather than an intermediate frame.
        let target = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("graph-focus"))
            .unwrap()
            .target;
        let page = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("page-dock-row"))
            .unwrap()
            .target;
        // Allow the dock's one-pixel border.
        assert!((target[0] - page[0]).abs() <= 1.);
        assert!((target[0] + target[2] - page[0] - page[2]).abs() <= 1.);
    }
}
