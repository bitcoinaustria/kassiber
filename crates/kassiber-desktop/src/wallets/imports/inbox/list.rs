//! What Smart Import draws: the drop area to start with, then the one list of files with the
//! import action, and the short result.
use std::rc::Rc;

use rune::{Cx, El, TextEdit, Tx, col, row, text, text_input};
use rune_kit::Placement;

use super::batch::{self, Counts, Decision, Entry, LeftOut, Status};
use super::{Item, Need, State, inspect, open_file, pick, source, statement};
use crate::app::App;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::overview::add_connection::{Frame, Source};
use crate::theme::Tk;
use crate::ui::button::{self, Size, Variant, button, button_busy, button_trailing};
use crate::ui::kit_menu::{self, Entry as MenuEntry, Item as MenuItem};
use crate::ui::oneline::{Cut, revealed};
use crate::ui::popup::TriggerExt;
use crate::ui::{hairline, ic};
use crate::wallets::detail::ui::checkbox_box;

/// Rows drawn at first and with each scroll to the end.
pub(super) const PAGE: usize = 60;
const FIELD: &str = "inbox-edit-field";

/// The open menu: a file's destination, or its time zone.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Menu {
    Wallet(usize),
    Zone(usize),
}

/// The one text field a row can turn into.
pub(super) struct Edit {
    pub index: usize,
    pub zone: bool,
    pub text: TextEdit,
}

/// The file's name, or its place in the selection while the core sends none.
pub(super) fn name(item: &Item) -> String {
    item.name.clone().unwrap_or_else(|| {
        tr(
            "connections:inbox.number",
            &[("index", &item.index.to_string())],
        )
    })
}

fn name_of(st: &State, index: usize) -> String {
    st.item(index).map(name).unwrap_or_default()
}

fn muted(tk: &Tk, s: impl Into<String>) -> El {
    text(s.into())
        .font(tk.txs(400.).features("'tnum' 1"))
        .color(tk.muted_fg)
        .wrap()
}

fn counts(c: &Counts) -> String {
    let mut parts = Vec::new();
    if c.imported > 0 {
        parts.push(tc("connections:inbox.new", c.imported, &[]));
    }
    if c.updated > 0 {
        parts.push(tc("connections:inbox.updated", c.updated, &[]));
    }
    if parts.is_empty() {
        t("connections:inbox.nothing")
    } else {
        parts.join(" · ")
    }
}

/// Rows that stay out: the one reason, or the sum of several. Then all of them, for its hover.
fn left_out(rows: &[LeftOut]) -> (Option<String>, String) {
    let reasons = reasons(rows);
    let detail = reasons.join("\n");
    let line = match reasons.len() {
        0 | 1 => reasons.into_iter().next(),
        _ => {
            let sum = rows.iter().map(|r| r.count).sum();
            Some(tc("connections:inbox.leftOther", sum, &[]))
        }
    };
    (line, detail)
}

fn reasons(rows: &[LeftOut]) -> Vec<String> {
    let some = rows.iter().filter(|r| r.count > 0);
    some.map(|r| {
        let key = match r.reason.as_str() {
            "cancelled" => "connections:inbox.leftCancelled",
            "unsupported_asset" => "connections:inbox.leftAsset",
            "fiat_only" => "connections:inbox.leftFiat",
            "zero" => "connections:inbox.leftZero",
            _ => "connections:inbox.leftOther",
        };
        tc(key, r.count, &[])
    })
    .collect()
}

/// Why a file is in the list although it cannot be imported.
fn refusal(st: &State, item: &Item) -> String {
    if item.status == "duplicate"
        && let Some(first) = item.duplicate_of
    {
        return tr("connections:inbox.same", &[("name", &name_of(st, first))]);
    }
    t(match item.reason.as_str() {
        "private_material" | "opaque_backup" => "connections:inbox.private",
        "unsupported_archive" => "connections:inbox.archive",
        "unreadable" | "unsafe_path" => "connections:inbox.unreadable",
        "limit" => "connections:inbox.limit",
        _ if item.format == "document" => "connections:inbox.document",
        _ => "connections:inbox.unknown",
    })
}

/// What stands in the way, where the action alone does not say it.
fn note(st: &State, item: &Item, need: Need, decision: Option<&Decision>) -> Option<String> {
    match need {
        Need::Rows => {
            let row = decision?.detail.row?.to_string();
            Some(tr("connections:inbox.badRow", &[("row", &row)]))
        }
        Need::Review if decision?.detail.reason == "companion" => {
            Some(t("connections:inbox.companion"))
        }
        Need::Setup if item.format == "sparrow_wallet" => Some(t("connections:inbox.sparrow")),
        Need::Overlap | Need::Setup => {
            let cover = item.suggested_source.filter(|i| *i != item.index);
            let cover = cover.or(match item.suggested_sources[..] {
                [one] if one != item.index => Some(one),
                _ => None,
            });
            let other = cover.or(item.overlaps.first().map(|o| o.index));
            let Some(other) = other else {
                return (need == Need::Overlap).then(|| t("connections:inbox.overlapBook"));
            };
            let clash = item
                .overlaps
                .iter()
                .any(|o| o.index == other && o.conflicts > 0);
            let key = if clash {
                "connections:inbox.differs"
            } else if cover.is_some() {
                "connections:inbox.covered"
            } else {
                "connections:inbox.overlaps"
            };
            Some(tr(key, &[("name", &name_of(st, other))]))
        }
        _ => None,
    }
}

fn provider(app: &App, item: &Item) -> Option<String> {
    match item.format.as_str() {
        "bank_csv" | "camt053" => Some(t("connections:inbox.statement")),
        "generic_ledger" => Some(t("connections:inbox.table")),
        "unknown" | "document" => None,
        format => source(app, format).map(|s| s.title()),
    }
}

fn logo(app: &App, cx: &Cx<App>, tk: &Tk, item: &Item) -> El {
    let side = tk.r(2.);
    let known = source(app, &item.format)
        .filter(|_| item.candidate() && !matches!(item.format.as_str(), "generic_ledger"));
    match known {
        Some(src) => tile(app, cx, tk, src, 1.7),
        None => row().size(side, side).center().child(ic(
            if item.statement() {
                &I::FILE_TEXT
            } else {
                &I::FILE_SPREADSHEET
            },
            tk.r(1.25),
            tk.muted_fg,
        )),
    }
    .a11y_hidden()
}

/// A provider's logo, on the plate its artwork needs.
fn tile(app: &App, cx: &Cx<App>, tk: &Tk, src: &'static Source, rem: f32) -> El {
    let side = tk.r(rem + 0.3);
    let art = |rem: f32| crate::wallets::add::picker::art(app, cx, tk, src, tk.r(rem), side, side);
    match src.frame {
        Frame::Fill(plate) => row().size(side, side).center().child(
            row()
                .size(tk.r(rem), tk.r(rem))
                .center()
                .radius(tk.r(0.375))
                .fill(rune::color::hex(plate).unwrap_or(rune::Color::WHITE))
                .child(art(rem - 0.35)),
        ),
        _ => art(rem),
    }
}

/// The provider, the dates and how much is in it.
fn about(app: &App, item: &Item) -> String {
    let mut parts: Vec<String> = provider(app, item).into_iter().collect();
    if let Some(c) = &item.coverage {
        parts.push(c.dates());
    }
    if let Some(rows) = item.rows {
        parts.push(tc("connections:inbox.rows", rows, &[]));
    }
    if let Some(c) = item.coverage.as_ref().filter(|c| c.asset_count > 1) {
        parts.push(tc("connections:inbox.assets", c.asset_count, &[]));
    }
    if let Some(zone) = &app.wallets.imports.inbox.chosen(item).timezone {
        parts.push(zone.clone());
    }
    parts.join(" · ")
}

/// A row's action: a soft pill as wide as its text up to the column, cut inside it.
fn pill(tk: &Tk, key: String, glyph: Option<&'static rune::Icon>, label: &str, menu: bool) -> El {
    let h = tk.r(1.75);
    let mut b = button::sized_surface(tk, row().key(key), Variant::Outline, h)
        .h(h)
        .px(tk.r(0.625))
        .gap(tk.r(0.375))
        .center_y()
        .min_w(0.)
        .shrink()
        .role("button")
        .focusable(true);
    if let Some(glyph) = glyph {
        b = b.child(ic(glyph, tk.r(0.75), tk.muted_fg));
    }
    b = b.child(
        revealed(label.to_owned(), Cut::Middle)
            .font(tk.txs(500.))
            .color(tk.fg)
            .shrink(),
    );
    if menu {
        b = b.child(ic(&I::CHEVRON_DOWN, tk.r(0.75), tk.muted_fg));
    }
    b
}

fn commit(app: &mut App) {
    let Some(edit) = app.wallets.imports.inbox.edit.take() else {
        return;
    };
    let value = edit.text.text.trim().to_owned();
    if edit.zone {
        if !value.is_empty() {
            batch::choose(app, edit.index, |c| c.timezone = Some(value.clone()));
        }
        return;
    }
    let st = &app.wallets.imports.inbox;
    let shown = st
        .planned()
        .iter()
        .any(|e| e.index == edit.index && e.label == value);
    if !shown {
        batch::choose(app, edit.index, |c| {
            c.wallet = Some("new".into());
            c.label = (!value.is_empty()).then(|| value.clone());
        });
    }
}

fn field(tk: &Tk, edit: &Edit) -> El {
    let label = t(if edit.zone {
        "connections:inbox.zone"
    } else {
        "connections:inbox.rename"
    });
    let h = tk.r(1.75);
    row()
        .key("inbox-edit")
        .h(h)
        .w_full()
        .min_w(0.)
        .center_y()
        .radius(tk.r(0.375))
        .border(1., tk.input)
        .child(
            text_input(&edit.text, tk.txs(500.))
                .key(FIELD)
                .single_line()
                .px(tk.r(0.5))
                .grow(1.)
                .min_w(0.)
                .placeholder(
                    if edit.zone {
                        "Europe/Vienna".to_owned()
                    } else {
                        label.clone()
                    },
                    tk.muted_fg,
                )
                .caret(tk.fg, tk.primary.alpha(0.3))
                .label(label)
                .on_edit(|a: &mut App| {
                    let st = &mut a.wallets.imports.inbox;
                    let edit = st.edit.get_or_insert_with(|| Edit {
                        index: 0,
                        zone: false,
                        text: TextEdit::default(),
                    });
                    &mut edit.text
                })
                .on_submit(|a: &mut App, tx: &mut Tx| {
                    let edit = a.wallets.imports.inbox.edit.as_ref();
                    let back = edit.map(|e| (e.index, e.zone));
                    commit(a);
                    // Back to the control the field stood in for.
                    if let Some((index, zone)) = back {
                        let control = if zone { "need" } else { "to" };
                        tx.focus(format!("inbox-{control}-{index}"), true);
                    }
                })
                .on_focus_change(|a: &mut App, inside: bool, _: &mut Tx| {
                    if !inside {
                        commit(a);
                    }
                }),
        )
}

fn edit(app: &mut App, tx: &mut Tx, index: usize, zone: bool, value: &str) {
    let st = &mut app.wallets.imports.inbox;
    st.menu = None;
    st.edit = Some(Edit {
        index,
        zone,
        text: TextEdit::new(value),
    });
    tx.focus(FIELD, true);
}

fn toggle_menu(app: &mut App, menu: Menu) {
    let st = &mut app.wallets.imports.inbox;
    st.menu = (st.menu != Some(menu)).then_some(menu);
}

/// Where a planned file goes: the wallet as a menu, a new one's name beside its pencil.
fn destination(app: &App, tk: &Tk, layer: &mut Vec<El>, item: &Item, entry: &Entry) -> El {
    let st = &app.wallets.imports.inbox;
    let index = item.index;
    if let Some(edit) = st.edit.as_ref().filter(|e| e.index == index) {
        return field(tk, edit);
    }
    if entry.prices() {
        return text(t("connections:inbox.prices"))
            .font(tk.txs(400.))
            .color(tk.muted_fg)
            .truncate();
    }
    let wallets = st.plan.as_ref().and_then(|p| p.wallets.as_deref());
    // A choice shows at once; its plan follows.
    let chosen = st.chosen(item);
    let picked = chosen.wallet.as_deref();
    let known = |id: &str| {
        let w = wallets?.iter().find(|w| w.id == id)?;
        Some(w.label.clone())
    };
    let (new, label) = match picked {
        Some("new") => {
            let shown = entry.new_wallet.then(|| entry.label.clone());
            (true, chosen.label.clone().or(shown))
        }
        Some(id) => (false, known(id)),
        None => (entry.new_wallet, Some(entry.label.clone())),
    };
    let label = label.unwrap_or_else(|| t("connections:inbox.newWallet"));
    let shown = if new && label != t("connections:inbox.newWallet") {
        tr("connections:inbox.newNamed", &[("name", &label)])
    } else {
        label.clone()
    };
    if wallets.is_none() {
        return revealed(shown, Cut::Middle).font(tk.tsm(400.)).color(tk.fg);
    }
    let glyph = new.then_some(&I::PLUS);
    let anchor = format!("inbox-to-{index}");
    let open = st.menu == Some(Menu::Wallet(index));
    let aria = tr(
        "connections:inbox.destination",
        &[("file", &name(item)), ("wallet", &shown)],
    );
    let mut line = row().min_w(0.).w_full().center_y().gap(tk.r(0.125)).child(
        pill(tk, anchor.clone(), glyph, &shown, true)
            .label(aria)
            .menu_trigger(open, move |a: &mut App| toggle_menu(a, Menu::Wallet(index))),
    );
    if new {
        line = line.child(
            button::icon_button(
                tk,
                format!("inbox-rename-{index}"),
                Variant::Ghost,
                tk.r(1.75),
                &I::PENCIL,
                tk.r(0.75),
                t("connections:inbox.rename"),
            )
            .on_press(move |a: &mut App, tx: &mut Tx| edit(a, tx, index, false, &label)),
        );
    }
    if open {
        let current = if new {
            None
        } else {
            picked.or(entry.wallet_id.as_deref())
        };
        wallet_menu(app, tk, layer, item, &anchor, current, new, &[]);
    }
    if st.menu == Some(Menu::Zone(index)) {
        zone_menu(app, tk, layer, item, &anchor);
    }
    line
}

/// The likely wallets, the others, then a new one.
#[allow(clippy::too_many_arguments)]
fn wallet_menu(
    app: &App,
    tk: &Tk,
    layer: &mut Vec<El>,
    item: &Item,
    anchor: &str,
    current: Option<&str>,
    new: bool,
    likely: &[String],
) {
    let st = &app.wallets.imports.inbox;
    let index = item.index;
    let Some(wallets) = st.plan.as_ref().and_then(|p| p.wallets.as_deref()) else {
        return;
    };
    let place = |id: &str| likely.iter().position(|l| l == id);
    let (mut near, far): (Vec<_>, Vec<_>) = wallets
        .iter()
        .partition(|w| w.format_match || place(&w.id).is_some());
    near.sort_by_key(|w| place(&w.id).unwrap_or(usize::MAX));
    let choice = |w: &batch::Wallet| {
        let id = w.id.clone();
        MenuEntry::Item(
            MenuItem::new(w.label.clone())
                .revealed(Cut::Middle)
                .checked(current == Some(w.id.as_str()))
                .on_select(move |a: &mut App| {
                    a.wallets.imports.inbox.menu = None;
                    batch::choose(a, index, |c| {
                        c.wallet = Some(id.clone());
                        c.label = None;
                    });
                }),
        )
    };
    let mut entries: Vec<MenuEntry> = vec![MenuEntry::Item(
        MenuItem::new(t("connections:inbox.newWallet"))
            .checked(new)
            .on_select(move |a: &mut App| {
                a.wallets.imports.inbox.menu = None;
                batch::choose(a, index, |c| c.wallet = Some("new".into()));
            }),
    )];
    for group in [near, far] {
        if !group.is_empty() {
            entries.push(MenuEntry::Sep);
            entries.extend(group.into_iter().map(choice));
        }
    }
    if let Some(zone) = st.chosen(item).timezone {
        entries.push(MenuEntry::Sep);
        entries.push(MenuEntry::Item(
            MenuItem::new(tr("connections:inbox.zoneOf", &[("zone", &zone)])).on_select(
                move |a: &mut App| a.wallets.imports.inbox.menu = Some(Menu::Zone(index)),
            ),
        ));
    }
    mount(tk, layer, anchor, entries);
}

fn mount(tk: &Tk, layer: &mut Vec<El>, anchor: &str, entries: Vec<MenuEntry>) {
    kit_menu::mount(
        tk,
        layer,
        &format!("{anchor}-list"),
        anchor,
        Placement::BottomStart,
        tk.r(0.25),
        tk.r(14.),
        entries,
        Rc::new(|a: &mut App| a.wallets.imports.inbox.menu = None),
    );
}

/// This computer's zone first: the export most likely comes from it.
fn zones() -> Vec<String> {
    let mut zones = vec![crate::wallets::add::local_time_zone()];
    zones.extend(
        [
            "Europe/Vienna",
            "Europe/Berlin",
            "Europe/Zurich",
            "Europe/London",
            "UTC",
            "America/New_York",
            "America/Chicago",
            "America/Los_Angeles",
            "America/Sao_Paulo",
            "Asia/Dubai",
            "Asia/Kolkata",
            "Asia/Singapore",
            "Asia/Tokyo",
            "Australia/Sydney",
        ]
        .map(str::to_owned),
    );
    let mut seen = std::collections::BTreeSet::new();
    zones.retain(|z| !z.is_empty() && seen.insert(z.clone()));
    zones
}

fn zone_menu(app: &App, tk: &Tk, layer: &mut Vec<El>, item: &Item, anchor: &str) {
    let index = item.index;
    let now = app.wallets.imports.inbox.chosen(item).timezone;
    let mut entries: Vec<MenuEntry> = zones()
        .into_iter()
        .map(|zone| {
            MenuEntry::Item(
                MenuItem::new(zone.clone())
                    .checked(now.as_deref() == Some(zone.as_str()))
                    .on_select(move |a: &mut App| {
                        a.wallets.imports.inbox.menu = None;
                        batch::choose(a, index, |c| c.timezone = Some(zone.clone()));
                    }),
            )
        })
        .collect();
    entries.push(MenuEntry::Sep);
    entries.push(MenuEntry::Item(
        MenuItem::new(t("connections:inbox.zoneOther"))
            .on_select_tx(move |a: &mut App, tx: &mut Tx| edit(a, tx, index, true, "")),
    ));
    mount(tk, layer, anchor, entries);
}

/// The one control of a file that still needs the user.
fn decide(
    app: &App,
    tk: &Tk,
    layer: &mut Vec<El>,
    item: &Item,
    need: Need,
    decision: Option<&Decision>,
) -> El {
    let st = &app.wallets.imports.inbox;
    let index = item.index;
    if let Some(edit) = st.edit.as_ref().filter(|e| e.index == index) {
        return field(tk, edit);
    }
    let chosen = st.chosen(item);
    let label = match need {
        Need::Wallet => match chosen.wallet.as_deref() {
            Some("new") => t("connections:inbox.newWallet"),
            Some(id) => {
                let wallets = st.plan.iter().flat_map(|p| p.wallets.iter().flatten());
                let mut named = wallets.filter(|w| w.id == id);
                named.next().map(|w| w.label.clone()).unwrap_or_default()
            }
            None => t("connections:inbox.pickWallet"),
        },
        Need::Timezone => chosen
            .timezone
            .unwrap_or_else(|| t("connections:inbox.zone")),
        Need::Overlap => t("connections:inbox.take"),
        Need::Columns => t("connections:inbox.columns"),
        Need::Rows => t("connections:inbox.again"),
        Need::Review => t("connections:inbox.review"),
        Need::Setup => t("connections:inbox.setup"),
    };
    let menu = match need {
        Need::Wallet => Some(Menu::Wallet(index)),
        Need::Timezone => Some(Menu::Zone(index)),
        _ => None,
    };
    let anchor = format!("inbox-need-{index}");
    let action = pill(tk, anchor.clone(), None, &label, menu.is_some())
        .label(format!("{label} · {}", name(item)));
    let action = match menu {
        Some(menu) => action.menu_trigger(st.menu == Some(menu), move |a: &mut App| {
            toggle_menu(a, menu)
        }),
        None => action.on_press(move |a: &mut App| match need {
            Need::Overlap => batch::choose(a, index, |c| c.overlap = true),
            Need::Rows => super::again(a),
            _ => open_file(a, index),
        }),
    };
    match st.menu.filter(|m| Some(*m) == menu) {
        Some(Menu::Wallet(_)) => {
            let likely = decision.map_or(&[][..], |d| &d.wallets);
            wallet_menu(app, tk, layer, item, &anchor, None, false, likely);
        }
        Some(Menu::Zone(_)) => zone_menu(app, tk, layer, item, &anchor),
        None => {}
    }
    row().min_w(0.).w_full().child(action)
}

/// The widths the list lays its rows out with.
#[derive(Clone, Copy)]
struct Columns {
    /// Destination and effect under the name instead of beside it.
    stacked: bool,
    to: f32,
    effect: f32,
}

impl Columns {
    fn new(tk: &Tk, width: f32) -> Self {
        Self {
            stacked: width < tk.r(46.),
            to: (width * 0.28).max(tk.r(13.)),
            effect: (width * 0.22).max(tk.r(14.)),
        }
    }
}

fn file_row(app: &App, cx: &Cx<App>, tk: &Tk, layer: &mut Vec<El>, item: &Item, c: Columns) -> El {
    let st = &app.wallets.imports.inbox;
    let hidden = app.prefs.hide_sensitive();
    let index = item.index;
    let status = st.status(item);
    let out = matches!(status, Status::Out);
    let named = name(item);
    let title = if hidden {
        // A file name can say whose it is; the provider alone does not.
        match provider(app, item) {
            Some(provider) => text(provider).font(tk.tsm(540.)).color(tk.fg).truncate(),
            None => crate::ui::sensitive(named.clone(), tk.tsm(540.), tk.fg, true).truncate(),
        }
    } else {
        revealed(named.clone(), Cut::Middle)
            .font(tk.tsm(if out { 400. } else { 540. }))
            .color(if out { tk.muted_fg } else { tk.fg })
    };
    let mut words = col().w(0.).grow(1.).min_w(0.).gap(tk.r(0.19)).child(title);
    let about = about(app, item);
    if !hidden && !about.is_empty() {
        words = words.child(muted(tk, about));
    }
    // What the file adds, and what of it does not come along.
    let (mut main, mut small, mut detail) = (None, Vec::new(), String::new());
    let (mut to, mut check) = (None, None);
    match &status {
        _ if hidden => {}
        Status::Planned(entry) => {
            main = Some(counts(&entry.counts));
            if entry.counts.skipped > 0 {
                small.push(tc("connections:inbox.skipped", entry.counts.skipped, &[]));
            }
            if entry.held > 0 {
                small.push(tc("connections:inbox.held", entry.held, &[]));
            }
            let (left, all) = left_out(&entry.left_out);
            small.extend(left);
            detail = all;
            let mut others = entry.export_group.iter().filter(|i| **i != index);
            match (others.next(), others.count()) {
                (Some(one), 0) => small.push(tr(
                    "connections:inbox.linked",
                    &[("name", &name_of(st, *one))],
                )),
                (Some(_), more) => {
                    small.push(tc("connections:inbox.linkedMore", more + 1, &[]));
                }
                _ => {}
            }
            check = Some(st.selected().iter().any(|e| e.index == index));
            to = Some(destination(app, tk, layer, item, entry));
        }
        Status::Needs(need, decision) => {
            to = Some(decide(app, tk, layer, item, *need, *decision));
            small.extend(note(st, item, *need, *decision));
        }
        Status::Waiting => {}
        Status::Out => small.push(refusal(st, item)),
    }
    let loading = !hidden
        && (matches!(status, Status::Waiting)
            || (st.planning.is_some() && st.changed.as_deref() == Some(&item.key())));
    // An import runs: nothing in the list changes until its answer.
    let to = to.map(|to| to.opacity(if st.applying.is_some() { 0.5 } else { 1. }));
    let ink = if check == Some(false) {
        tk.muted_fg
    } else {
        tk.fg
    };
    let mut effect = col().min_w(0.).gap(tk.r(0.19));
    if !c.stacked {
        effect = effect.items_end();
    }
    if loading {
        effect = effect.child(
            crate::ui::loading(tk.r(1.), tk.muted_fg)
                .role("status")
                .label(t("connections:inbox.planning")),
        );
    } else {
        if let Some(main) = &main {
            effect = effect.child(
                text(main.clone())
                    .font(tk.tsm(500.).features("'tnum' 1"))
                    .color(ink)
                    .wrap(),
            );
        }
        if !small.is_empty() {
            let mut line = muted(tk, small.join(" · "));
            if detail.contains('\n') {
                line = line.help(detail);
            }
            let aside = !c.stacked || to.is_some();
            effect = effect.child(if aside {
                line.align(rune::Align::End)
            } else {
                line
            });
        }
    }
    let mark = match check {
        Some(on) => checkbox_box(tk, on, st.applying.is_none()),
        None => row().size(tk.r(1.), tk.r(1.)),
    };
    // The file itself is the checkbox: a press anywhere on it ticks it.
    let mut file = row()
        .key(format!("inbox-file-{index}"))
        .min_w(0.)
        .gap(tk.r(0.75))
        .center_y()
        .child(mark.a11y_hidden())
        .child(logo(app, cx, tk, item).opacity(if out { 0.6 } else { 1. }))
        .child(words);
    if let Some(on) = check {
        file = file
            .role("checkbox")
            .checked(on)
            .label(format!("{named} · {}", main.unwrap_or_default()))
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .on_press(move |a: &mut App| batch::toggle(a, Some(index)));
    }
    let line = if c.stacked {
        let mut under = row()
            .w_full()
            .min_w(0.)
            .gap(tk.r(0.75))
            .center_y()
            .pl(tk.r(4.5));
        let some = to.is_some();
        if let Some(to) = to {
            under = under.child(to.w(0.).grow(1.).shrink());
        }
        under = under.child(if some {
            effect.items_end().max_w(tk.r(14.)).shrink()
        } else {
            effect.grow(1.)
        });
        col()
            .gap(tk.r(0.5))
            .child(file.w_full())
            .children((!hidden).then_some(under))
    } else {
        row()
            .center_y()
            .gap(tk.r(1.))
            .child(file.w(0.).grow(1.))
            .child(
                row()
                    .w(c.to)
                    .min_w(0.)
                    .children(to.map(|to| to.min_w(0.).shrink())),
            )
            .child(effect.w(c.effect))
    };
    line.key(format!("inbox-row-{index}"))
        .w_full()
        .min_h(tk.r(3.75))
        .justify_center()
        .px(tk.r(1.))
        .py(tk.r(0.625))
        .role("listitem")
}

/// The list's head, held in view: every file at once, the total and the import.
fn head(app: &App, tk: &Tk, count: usize, narrow: bool) -> El {
    let st = &app.wallets.imports.inbox;
    let hidden = app.prefs.hide_sensitive();
    let (planned, selected) = (st.planned(), st.selected());
    let mut bar = row()
        .key("inbox-head")
        .w_full()
        .min_h(tk.r(3.25))
        .px(tk.r(1.))
        .py(tk.r(0.625))
        .gap(tk.r(0.875))
        .center_y()
        .fill(tk.card)
        .border_sides([0., 0., 1., 0.], tk.border)
        .border_layout()
        .sticky_top(0.);
    if !hidden && !planned.is_empty() {
        let all = selected.len() == planned.len();
        bar = bar.child(
            row()
                .key("inbox-all")
                .role("checkbox")
                .checked(all)
                .label(t("connections:inbox.all"))
                .focusable(true)
                .cursor(rune::Cursor::Pointer)
                .on_press(|a: &mut App| batch::toggle(a, None))
                .child(checkbox_box(tk, all, st.applying.is_none())),
        );
    }
    bar = bar
        .child(
            text(tc("connections:inbox.count", count, &[]))
                .font(tk.tbase(600.).lh(tk.r(1.25)))
                .color(tk.fg)
                .role("heading"),
        )
        .children(undecided(st).filter(|_| !hidden).map(|open| {
            let label = tc("connections:inbox.decide", open, &[]);
            crate::ui::chip(tk, "inbox-undecided", &label, st.undecided).on_press(|a: &mut App| {
                let st = &mut a.wallets.imports.inbox;
                st.undecided = !st.undecided;
            })
        }))
        .child(row().grow(1.));
    if hidden {
        return bar.child(muted(tk, t("connections:inbox.hiddenPlan")));
    }
    if planned.is_empty() {
        return bar;
    }
    let mut totals = Counts::default();
    for e in &selected {
        totals.imported += e.counts.imported;
        totals.updated += e.counts.updated;
    }
    let kept = selected.iter().filter(|e| e.save_sync_path).count();
    if !selected.is_empty() {
        let mut total = col().min_w(0.).shrink().items_end().child(
            text(counts(&totals))
                .font(tk.tsm(500.).features("'tnum' 1"))
                .color(tk.fg),
        );
        if kept > 0 && !narrow {
            total = total.child(muted(tk, tc("connections:inbox.kept", kept, &[])));
        }
        bar = bar.child(total);
    }
    let running = st.applying.is_some();
    let ready = !running
        && !selected.is_empty()
        && st.planning.is_none()
        && st.plan.as_ref().is_some_and(batch::Plan::current);
    let label = if running {
        t("connections:inbox.running")
    } else {
        tc("connections:inbox.confirm", selected.len(), &[])
    };
    let mut import = button_busy(
        tk,
        "inbox-import",
        Variant::Default,
        Size::Sm,
        running,
        None,
        &label,
        ready,
    );
    if ready {
        import = import.on_press(batch::apply);
    }
    bar.child(import)
}

fn waits(st: &State, item: &Item) -> bool {
    matches!(st.status(item), Status::Needs(need, _) if need != Need::Overlap)
}

/// How many files wait for the user, in a list too long to see them at a glance.
fn undecided(st: &State) -> Option<usize> {
    let rows = st.rows();
    let open = rows.iter().filter(|i| waits(st, i)).count();
    (rows.len() > 12 && open > 0 && open < rows.len()).then_some(open)
}

fn more(app: &mut App) {
    let st = &mut app.wallets.imports.inbox;
    if st.shown.max(PAGE) < st.rows().len() {
        st.shown = st.shown.max(PAGE) + PAGE;
    }
}

fn files(app: &App, cx: &Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    let st = &app.wallets.imports.inbox;
    let mut rows = st.rows();
    let count = rows.len();
    if st.undecided && !app.prefs.hide_sensitive() && undecided(st).is_some() {
        rows.retain(|i| waits(st, i));
    }
    let width = cx.layout_size("inbox-list").map_or(tk.r(60.), |[w, _]| w);
    let columns = Columns::new(tk, width);
    let shown = rows.len().min(st.shown.max(PAGE));
    let mut list = col()
        .key("inbox-rows")
        .w_full()
        .role("list")
        .label(t("connections:inbox.title"));
    for (n, item) in rows.iter().take(shown).enumerate() {
        if n > 0 {
            list = list.child(hairline(tk.border));
        }
        list = list.child(file_row(app, cx, tk, layer, item, columns));
    }
    crate::ui::surface(tk)
        .key("inbox-list")
        .w_full()
        .min_w(0.)
        .clip_rounded(tk.r(0.75))
        .child(head(app, tk, count, columns.stacked))
        .child(list)
        .children((shown < rows.len()).then(|| crate::ui::more::end("inbox", shown, more)))
}

/// What an import did, and the way to it.
fn transactions(tk: &Tk, receipt: &batch::Receipt, variant: Variant) -> El {
    let to = receipt.wallet.as_deref().map_or_else(
        || "/transactions".to_owned(),
        |label| {
            let label = crate::wallets::detail::notices_enc(label);
            format!("/transactions?wallet={label}")
        },
    );
    button_trailing(
        tk,
        "inbox-transactions",
        variant,
        Size::Sm,
        None,
        &t("connections:inbox.transactions"),
        &I::ARROW_RIGHT,
        true,
    )
    .role("link")
    .on_press(move |a: &mut App| a.navigate(&to))
}

fn imported(receipt: &batch::Receipt) -> String {
    let counts = counts(&receipt.counts);
    tr("connections:inbox.done", &[("counts", &counts)])
}

fn result(app: &App, tk: &Tk) -> Option<El> {
    let receipt = app.wallets.imports.inbox.receipt.as_ref()?;
    if app.prefs.hide_sensitive() {
        return None;
    }
    let mut words = col().min_w(0.).grow(1.).w(0.).gap(tk.r(0.19)).child(
        text(imported(receipt))
            .font(tk.tsm(500.).features("'tnum' 1"))
            .color(tk.fg)
            .wrap(),
    );
    if receipt.held > 0 {
        words = words.child(muted(tk, tc("connections:inbox.held", receipt.held, &[])));
    }
    if receipt.warning {
        words = words.child(
            text(t("connections:inbox.journal"))
                .font(tk.txs(400.))
                .color(tk.warn.text)
                .wrap(),
        );
    }
    Some(
        row()
            .key("inbox-result")
            .w_full()
            .center_y()
            .gap(tk.r(0.625))
            .role("status")
            .child(ic(&I::CIRCLE_CHECK, tk.r(1.125), tk.good.text).a11y_hidden())
            .child(words)
            // The list below has the primary.
            .child(transactions(tk, receipt, Variant::Outline)),
    )
}

fn problem(app: &App, tk: &Tk) -> Option<El> {
    let st = &app.wallets.imports.inbox;
    let partly = st.preview.as_ref().is_some_and(|p| p.truncated);
    if !st.failed && !partly {
        return None;
    }
    let (key, ink) = if st.failed {
        ("connections:inbox.error", tk.destructive)
    } else {
        ("connections:inbox.truncated", tk.warn.text)
    };
    let mut line = row()
        .key("inbox-problem")
        .w_full()
        .center_y()
        .gap(tk.r(0.625))
        .role("alert")
        .child(ic(&I::TRIANGLE_ALERT, tk.r(1.), ink).a11y_hidden())
        .child(
            text(t(key))
                .font(tk.tsm(400.))
                .color(tk.fg)
                .wrap()
                .w(0.)
                .grow(1.),
        );
    if st.failed && !st.paths.is_empty() && !st.busy() {
        line = line.child(
            button(
                tk,
                "inbox-again",
                Variant::Outline,
                Size::Sm,
                None,
                &t("connections:inbox.again"),
                true,
            )
            .on_press(super::again),
        );
    }
    Some(line)
}

/// The page's own actions once there is a list: more files, or start over.
pub(in crate::wallets::imports) fn actions(app: &App, tk: &Tk) -> Vec<El> {
    let st = &app.wallets.imports.inbox;
    if st.rows().is_empty() || st.applying.is_some() {
        return vec![];
    }
    let mut out = vec![];
    if st.busy() {
        out.push(status(app, tk));
        out.push(cancel(tk));
        return out;
    }
    out.push(
        button(
            tk,
            "inbox-clear",
            Variant::Ghost,
            Size::Sm,
            None,
            &t("connections:inbox.clear"),
            true,
        )
        .on_press(|a: &mut App| a.wallets.imports.inbox.clear()),
    );
    out.push(
        button::icon_button(
            tk,
            "inbox-folder",
            Variant::Outline,
            tk.r(2.),
            &I::FOLDER_OPEN,
            tk.r(0.875),
            t("connections:inbox.addFolder"),
        )
        .on_press(|a: &mut App, tx: &mut Tx| pick(a, tx, true)),
    );
    out.push(
        button(
            tk,
            "inbox-files",
            Variant::Outline,
            Size::Sm,
            Some(&I::PLUS),
            &t("connections:inbox.add"),
            true,
        )
        .on_press(|a: &mut App, tx: &mut Tx| pick(a, tx, false)),
    );
    out
}

fn cancel(tk: &Tk) -> El {
    button(
        tk,
        "inbox-cancel",
        Variant::Ghost,
        Size::Sm,
        None,
        &t("common:actions.cancel"),
        true,
    )
    .on_press(|a: &mut App| {
        super::dismiss(a);
    })
}

fn status(app: &App, tk: &Tk) -> El {
    let st = &app.wallets.imports.inbox;
    let key = if st.applying.is_some() {
        "connections:inbox.running"
    } else if st.ticket.is_some() {
        "connections:inbox.busy"
    } else {
        "connections:inbox.choosing"
    };
    row()
        .center_y()
        .gap(tk.r(0.5))
        .role("status")
        .child(crate::ui::loading(tk.r(1.), tk.muted_fg).a11y_hidden())
        .child(text(t(key)).font(tk.tsm(400.)).color(tk.muted_fg))
}

/// A few sources whose files work, in place of a list of names.
fn logos(app: &App, cx: &Cx<App>, tk: &Tk) -> El {
    const SHOWN: [&str; 6] = [
        "bitstamp_csv",
        "bitvavo_csv",
        "cointracking_csv",
        "blockpit_csv",
        "ledgerlive_csv",
        "bisq_csv",
    ];
    row().center_y().gap(tk.r(0.75)).a11y_hidden().children(
        SHOWN
            .iter()
            .filter_map(|f| Some(tile(app, cx, tk, source(app, f)?, 1.7))),
    )
}

/// The start of the page: the drop area is all there is.
fn start(app: &App, cx: &Cx<App>, tk: &Tk) -> El {
    let st = &app.wallets.imports.inbox;
    // Nothing left to import: what the last one did stands here until more files come.
    let receipt = st.receipt.as_ref().filter(|_| !app.prefs.hide_sensitive());
    let (title, line, ink) = match receipt {
        Some(r) => (
            imported(r),
            r.warning.then(|| t("connections:inbox.journal")),
            tk.warn.text,
        ),
        None => (
            t("connections:inbox.drop"),
            Some(t("connections:inbox.formats")),
            tk.muted_fg,
        ),
    };
    let mut inner = col()
        .items_center()
        .gap(tk.r(1.25))
        .max_w(tk.r(34.))
        .child(match receipt {
            Some(_) => ic(&I::CIRCLE_CHECK, tk.r(2.), tk.good.text).a11y_hidden(),
            None => logos(app, cx, tk),
        })
        .child(
            col()
                .items_center()
                .gap(tk.r(0.375))
                .child(
                    text(title)
                        .font(tk.tlg(600.).features("'tnum' 1"))
                        .color(tk.fg)
                        .role("heading")
                        .align(rune::Align::Center)
                        .wrap(),
                )
                .children(line.map(|line| {
                    text(line)
                        .font(tk.tsm(400.))
                        .color(ink)
                        .align(rune::Align::Center)
                        .wrap()
                })),
        );
    let mut actions = row().center_y().flex_wrap().justify_center().gap(tk.r(0.5));
    if st.busy() {
        actions = actions.min_h(tk.r(2.)).child(status(app, tk));
        if st.applying.is_none() {
            actions = actions.child(cancel(tk));
        }
    } else if let Some(receipt) = receipt {
        actions = actions
            .child(transactions(tk, receipt, Variant::Default))
            .child(
                button(
                    tk,
                    "inbox-files",
                    Variant::Outline,
                    Size::Sm,
                    Some(&I::PLUS),
                    &t("connections:inbox.add"),
                    true,
                )
                .on_press(|a: &mut App, tx: &mut Tx| pick(a, tx, false)),
            );
    } else {
        for (folder, variant, glyph, label) in [
            (
                false,
                Variant::Default,
                &I::FILE_UP,
                "connections:inbox.files",
            ),
            (
                true,
                Variant::Outline,
                &I::FOLDER_OPEN,
                "connections:inbox.folder",
            ),
        ] {
            let key = if folder {
                "inbox-folder"
            } else {
                "inbox-files"
            };
            actions = actions.child(
                button(tk, key, variant, Size::Sm, Some(glyph), &t(label), true)
                    .on_press(move |a: &mut App, tx: &mut Tx| pick(a, tx, folder)),
            );
        }
    }
    inner = inner.child(actions);
    col()
        .key("inbox-drop")
        .w_full()
        .grow(1.)
        .center()
        .padding(tk.r(1.5))
        .radius(tk.r(0.75))
        .border(1., if st.hover { tk.ring } else { tk.border })
        .border_dash(4., 4.)
        .fill(if st.hover {
            tk.accent.alpha(0.6)
        } else {
            rune::Color::TRANSPARENT
        })
        .child(inner)
}

/// The page under its header.
pub(in crate::wallets::imports) fn view(
    app: &App,
    cx: &Cx<App>,
    tk: &Tk,
    layer: &mut Vec<El>,
) -> El {
    let st = &app.wallets.imports.inbox;
    if app.prefs.hide_shares() {
        return muted(tk, t("connections:inbox.hidden"));
    }
    let mut body = col().key("inbox-body").w_full().grow(1.).gap(tk.r(1.));
    body = body.children(problem(app, tk));
    if st.rows().is_empty() {
        if st.preview.as_ref().is_some_and(|p| p.files.is_empty()) {
            body = body.child(muted(tk, t("connections:inbox.empty")).role("status"));
        }
        return body.child(start(app, cx, tk));
    }
    statement::dialog(app, tk, layer);
    body.children(result(app, tk))
        .child(files(app, cx, tk, layer))
}

/// Files dropped anywhere on the page join the list.
pub(in crate::wallets::imports) fn dropping(app: &App, tk: &Tk, page: El) -> El {
    let st = &app.wallets.imports.inbox;
    if st.busy() || !super::active(app) {
        return page;
    }
    let page = page
        .on_drop_files(|a: &mut App, paths: &[std::path::PathBuf], _: &mut Tx| {
            a.wallets.imports.inbox.hover = false;
            inspect(a, paths);
        })
        .on_drop_hover(|a: &mut App, hover: bool, _: &mut Tx| {
            a.wallets.imports.inbox.hover = hover && super::active(a);
        });
    if st.hover && !st.rows().is_empty() {
        page.child(
            col()
                .absolute(0., 0.)
                .w_full()
                .h_full()
                .padding(tk.r(0.375))
                .child(
                    col()
                        .w_full()
                        .grow(1.)
                        .radius(tk.r(0.75))
                        .border(1.5, tk.ring)
                        .border_dash(5., 4.)
                        .fill(tk.accent.alpha(0.25)),
                )
                .a11y_hidden(),
        )
    } else {
        page
    }
}
