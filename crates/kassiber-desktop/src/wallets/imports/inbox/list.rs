//! What Smart Import draws: the drop area to start with, then one line that says what happened
//! and the files under it, like the rows on Matches: the source, what it brought and the wallet
//! that went into. A row opens for the rest.
use std::rc::Rc;

use rune::{Cx, El, TextEdit, Tx, col, row, text, text_input};
use rune_kit::Placement;

use super::super::sources::entry_of;
use super::batch::{self, Counts, Decision, Entry, Held, LeftOut, Notice, Status};
use super::{Item, Need, Preview, State, inspect, open_file, pick, source, statement};
use crate::app::App;
use crate::i18n::{has, t, tc, tr};
use crate::icons as I;
use crate::overview::add_connection::{Frame, Source};
use crate::theme::Tk;
use crate::ui::button::{self, Size, Variant, button, button_trailing};
use crate::ui::kit_menu::{self, Entry as MenuEntry, Item as MenuItem};
use crate::ui::oneline::{Cut, revealed};
use crate::ui::pixels::Strip;
use crate::ui::popup::TriggerExt;
use crate::ui::{ic, pairing, table::text_width};
use crate::wallets::columns;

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

fn strong(tk: &Tk, s: impl Into<String>) -> El {
    text(s.into())
        .font(tk.tsm(500.).features("'tnum' 1"))
        .color(tk.fg)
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

/// Rows that stay out, a line for each reason.
fn reasons(rows: &[LeftOut], table: bool) -> Vec<String> {
    let some = rows.iter().filter(|r| r.count > 0);
    some.map(|r| {
        if table {
            // In the words of its column page.
            let n = tc("connections:columns.rows", r.count, &[]);
            return format!("{} · {n}", columns::reason(&r.reason));
        }
        let key = match r.reason.as_str() {
            "cancelled" => "connections:inbox.leftCancelled",
            "unsupported_asset" => "connections:inbox.leftAsset",
            "fiat_only" => "connections:inbox.leftFiat",
            "zero" => "connections:inbox.leftZero",
            "unreadable" => "connections:inbox.leftUnreadable",
            "unclear_swap" => "connections:inbox.leftSwap",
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
        // Bisq names its exports by what they hold.
        Need::Companion => {
            let named = name(item).to_lowercase();
            Some(t(if named.contains("trade") {
                "connections:inbox.addTransactions"
            } else if named.contains("transaction") {
                "connections:inbox.addTrades"
            } else {
                "connections:inbox.addOther"
            }))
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

fn bad_row(decision: Option<&Decision>) -> Option<(usize, &str)> {
    let detail = &decision?.detail;
    Some((detail.row?, detail.reason.as_str()))
}

/// Which row of a file cannot be read, and why.
fn bad_row_text((at, reason): (usize, &str)) -> String {
    let key = format!("connections:inbox.badRowWhy.{reason}");
    let why = t(if has(&key) {
        &key
    } else {
        "connections:inbox.badRowWhy.other"
    });
    let at = at.to_string();
    tr(
        "connections:inbox.badRowDetail",
        &[("row", &at), ("why", &why)],
    )
}

fn provider(app: &App, item: &Item) -> Option<String> {
    match item.format.as_str() {
        "bank_csv" | "camt053" => Some(t("connections:inbox.statement")),
        "generic_ledger" | "unknown" | "document" => None,
        format => source(app, format).map(|s| entry_of(s).title()),
    }
}

/// What a file goes into. An exchange account or a tax tool is no wallet.
#[derive(Clone, Copy)]
enum Place {
    Wallet,
    Account,
    Source,
}

impl Place {
    fn of(app: &App, item: &Item) -> Self {
        match source(app, &item.format).map(|s| s.category) {
            Some("exchanges" | "merchant") => Self::Account,
            Some("files") => Self::Source,
            _ => Self::Wallet,
        }
    }

    /// Its own words for `wallet`, `account` and `source`.
    fn word(self, [wallet, account, source]: [&str; 3]) -> String {
        t(match self {
            Self::Wallet => wallet,
            Self::Account => account,
            Self::Source => source,
        })
    }

    fn new_label(self) -> String {
        self.word([
            "connections:inbox.newWallet",
            "connections:inbox.newAccount",
            "connections:inbox.newSource",
        ])
    }

    fn pick_label(self) -> String {
        self.word([
            "connections:inbox.pickWallet",
            "connections:inbox.pickAccount",
            "connections:inbox.pickSource",
        ])
    }

    fn rename_label(self) -> String {
        self.word([
            "connections:inbox.rename",
            "connections:inbox.renameAccount",
            "connections:inbox.renameSource",
        ])
    }

    fn icon(self) -> &'static rune::Icon {
        match self {
            Self::Wallet => &I::WALLET,
            Self::Account => &I::LANDMARK,
            Self::Source => &I::FILE_SPREADSHEET,
        }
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

/// A row's action: a soft pill as wide as its text up to the column, cut inside it.
fn pill(tk: &Tk, key: String, label: &str, menu: bool) -> El {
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
    if value.is_empty() {
        return;
    }
    if edit.zone {
        return batch::choose(app, edit.index, |c| c.timezone = Some(value.clone()));
    }
    let st = &app.wallets.imports.inbox;
    if st.item(edit.index).is_some_and(|i| st.done(i)) {
        return batch::rename(app, edit.index, &value);
    }
    let shown = st
        .planned()
        .iter()
        .any(|e| e.index == edit.index && e.label == value);
    if !shown {
        batch::choose(app, edit.index, |c| {
            c.wallet = Some("new".into());
            c.label = Some(value.clone());
        });
    }
}

fn field(app: &App, tk: &Tk, item: &Item, edit: &Edit) -> El {
    let label = if edit.zone {
        t("connections:inbox.zone")
    } else {
        Place::of(app, item).rename_label()
    };
    let h = tk.r(1.75);
    row()
        .key("inbox-edit")
        .h(h)
        .w_full()
        .max_w(tk.r(20.))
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

/// Where a file goes once it is imported again: the wallet as a menu, a new one's name beside
/// its pencil.
fn destination(app: &App, tk: &Tk, layer: &mut Vec<El>, item: &Item, entry: &Entry) -> El {
    let st = &app.wallets.imports.inbox;
    let index = item.index;
    if let Some(edit) = st.edit.as_ref().filter(|e| e.index == index) {
        return field(app, tk, item, edit);
    }
    let (new, label) = target(app, item, entry);
    if st.plan.as_ref().is_none_or(|p| p.wallets.is_none()) {
        return strong(tk, label);
    }
    let anchor = format!("inbox-to-{index}");
    let open = st.menu == Some(Menu::Wallet(index));
    let aria = tr(
        "connections:inbox.destination",
        &[("file", &name(item)), ("wallet", &label)],
    );
    let mut line = row().min_w(0.).center_y().gap(tk.r(0.125)).child(
        pill(tk, anchor.clone(), &label, true)
            .label(aria)
            .menu_trigger(open, move |a: &mut App| toggle_menu(a, Menu::Wallet(index))),
    );
    if new {
        line = line.child(pencil(app, tk, item, label));
    }
    if open {
        let chosen = st.chosen(item).wallet;
        let current = chosen.as_deref().or(entry.wallet_id.as_deref());
        wallet_menu(
            app,
            tk,
            layer,
            item,
            &anchor,
            current.filter(|_| !new),
            new,
            &[],
        );
    }
    if st.menu == Some(Menu::Zone(index)) {
        zone_menu(app, tk, layer, item, &anchor);
    }
    line
}

fn pencil(app: &App, tk: &Tk, item: &Item, label: String) -> El {
    let index = item.index;
    button::icon_button(
        tk,
        format!("inbox-rename-{index}"),
        Variant::Ghost,
        tk.r(1.75),
        &I::PENCIL,
        tk.r(0.75),
        Place::of(app, item).rename_label(),
    )
    .on_press(move |a: &mut App, tx: &mut Tx| edit(a, tx, index, false, &label))
}

/// Whether a planned file's wallet is new, and its name. A choice shows at once; its plan follows.
fn target(app: &App, item: &Item, entry: &Entry) -> (bool, String) {
    let st = &app.wallets.imports.inbox;
    let chosen = st.chosen(item);
    let (new, label) = match chosen.wallet.as_deref() {
        Some("new") => {
            let shown = entry.new_wallet.then(|| entry.label.clone());
            (true, chosen.label.or(shown))
        }
        Some(id) => {
            let mut wallets = st.plan.iter().flat_map(|p| p.wallets.iter().flatten());
            (false, wallets.find(|w| w.id == id).map(|w| w.label.clone()))
        }
        None => (entry.new_wallet, Some(entry.label.clone())),
    };
    (
        new,
        label.unwrap_or_else(|| Place::of(app, item).new_label()),
    )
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
        MenuItem::new(Place::of(app, item).new_label())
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
        return field(app, tk, item, edit);
    }
    let chosen = st.chosen(item);
    let label = match need {
        Need::Wallet => match chosen.wallet.as_deref() {
            Some("new") => Place::of(app, item).new_label(),
            Some(id) => {
                let wallets = st.plan.iter().flat_map(|p| p.wallets.iter().flatten());
                let mut named = wallets.filter(|w| w.id == id);
                named.next().map(|w| w.label.clone()).unwrap_or_default()
            }
            None => Place::of(app, item).pick_label(),
        },
        Need::Timezone => chosen
            .timezone
            .unwrap_or_else(|| t("connections:inbox.zone")),
        Need::Overlap => t("connections:inbox.take"),
        Need::Columns => t("connections:inbox.columns"),
        Need::Rows if item.can_skip => t("connections:inbox.skipRows"),
        Need::Rows => t("connections:inbox.again"),
        Need::Companion => t("connections:inbox.addFile"),
        Need::Review => t("connections:inbox.review"),
        Need::Setup => t("connections:inbox.setup"),
    };
    let menu = match need {
        Need::Wallet => Some(Menu::Wallet(index)),
        Need::Timezone => Some(Menu::Zone(index)),
        _ => None,
    };
    let anchor = format!("inbox-need-{index}");
    let action =
        pill(tk, anchor.clone(), &label, menu.is_some()).label(format!("{label} · {}", name(item)));
    let skips = item.can_skip;
    let action = match menu {
        Some(menu) => action.menu_trigger(st.menu == Some(menu), move |a: &mut App| {
            toggle_menu(a, menu)
        }),
        None => action.on_press(move |a: &mut App, tx: &mut Tx| match need {
            Need::Overlap => batch::choose(a, index, |c| c.overlap = true),
            Need::Rows if skips => batch::choose(a, index, |c| c.skip_rows = true),
            Need::Rows => super::retry(a),
            Need::Companion => pick(a, tx, false),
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
    row().min_w(0.).child(action)
}

/// How what a file brought and its wallet are joined.
#[derive(Clone, Copy, PartialEq)]
enum Link {
    /// Imported.
    Solid,
    /// Not settled yet: it waits for an answer, the import or the user.
    Dashed,
    /// Nothing went anywhere.
    None,
}

/// `value` runs along a strip into `to`, as on Matches.
fn flow(tk: &Tk, value: (String, bool), to: Option<El>, link: Link, width: f32) -> El {
    let (value, quiet) = value;
    let style = tk.tsm(if quiet { 400. } else { 500. });
    let sent = text_width(&value, style.features("'tnum' 1"));
    let from = if quiet {
        text(value).font(style).color(tk.muted_fg).wrap()
    } else {
        strong(tk, value)
    }
    .min_w(0.)
    .shrink();
    let Some(to) = to else {
        return row().w_full().child(from);
    };
    let slot = (width - tk.r(2.3)) / 2.;
    let length = slot - sent - tk.r(1.);
    // Wider dots, not more of them, on a very wide page.
    let pitch = (length / 201.).clamp(tk.r(0.1875), tk.r(0.25));
    let strip = |columns: i32, vertical| Strip {
        colors: [tk.sky.solid, tk.chart_btc],
        pitch,
        columns,
        dense: true,
        vertical,
        reverse: false,
        clear: None,
        dashed: link == Link::Dashed,
        frame: None,
    };
    if width < tk.r(22.) {
        let joint = (link != Link::None).then(|| {
            row()
                .a11y_hidden()
                .child(strip(7, true).view(tk))
                .pl(tk.r(0.25))
        });
        return col()
            .w_full()
            .gap(tk.r(0.375))
            .child(from)
            .children(joint)
            .child(row().w_full().child(to));
    }
    let columns = Strip::columns(length, pitch, 1, 201);
    let joint = row()
        .w(0.)
        .grow(1.)
        .center()
        .clip_x()
        .a11y_hidden()
        .children((columns >= 7 && link != Link::None).then(|| strip(columns, false).view(tk)));
    let from = row().center_y().gap(tk.r(0.5)).child(from).child(joint);
    if link == Link::None {
        // The same slots without an arrow: nothing moved.
        return row()
            .w_full()
            .center_y()
            .gap(tk.r(2.3))
            .child(from.w(0.).grow(1.))
            .child(to.min_w(0.).w(0.).grow(1.));
    }
    pairing::Size::List.slots_with_minimum(tk, from, to, tk.r(8.))
}

fn destined(tk: &Tk, place: Place, label: String, new: bool, quiet: bool) -> El {
    let side = tk.r(1.25);
    row()
        .min_w(0.)
        .center_y()
        .gap(tk.r(0.5))
        .child(
            row()
                .size(side, side)
                .center()
                .radius(side / 2.)
                .fill(tk.muted)
                .a11y_hidden()
                .child(ic(place.icon(), tk.r(0.75), tk.muted_fg)),
        )
        .child(
            col()
                .min_w(0.)
                .shrink()
                .gap(tk.r(0.125))
                .child(
                    revealed(label, Cut::Middle)
                        .font(tk.tsm(500.))
                        .color(if quiet { tk.muted_fg } else { tk.fg }),
                )
                .children(new.then(|| muted(tk, place.new_label()))),
        )
}

/// Where an entry's rows are: a wallet, or the transactions that only got their prices.
fn place(app: &App, tk: &Tk, item: &Item, entry: &Entry, quiet: bool) -> El {
    if entry.prices() {
        return destined(
            tk,
            Place::Wallet,
            t("connections:inbox.prices"),
            false,
            quiet,
        );
    }
    let (new, label) = if app.wallets.imports.inbox.done(item) {
        (entry.new_wallet, entry.label.clone())
    } else {
        target(app, item, entry)
    };
    destined(tk, Place::of(app, item), label, new, quiet)
}

/// What an entry brought, or brings.
fn brings(entry: &Entry) -> String {
    if entry.prices() {
        tc("connections:inbox.pricesAdded", entry.counts.updated, &[])
    } else if entry.counts.imported + entry.counts.updated == 0 && entry.held > 0 {
        tc("connections:inbox.held", entry.held, &[])
    } else {
        counts(&entry.counts)
    }
}

fn rows_in(item: &Item) -> String {
    item.rows
        .map(|n| tc("connections:inbox.rows", n, &[]))
        .unwrap_or_default()
}

fn file_row(app: &App, cx: &Cx<App>, tk: &Tk, layer: &mut Vec<El>, item: &Item, width: f32) -> El {
    let st = &app.wallets.imports.inbox;
    let index = item.index;
    let key = item.key();
    let status = st.status(item);
    let named = name(item);
    let title = provider(app, item).unwrap_or_else(|| named.clone());
    let wide = width >= tk.r(43.);
    // On a wide page the source takes some of the room the strip does not need.
    let left = (width * 0.2).clamp(tk.r(13.), tk.r(22.));
    let right = tk.r(if width >= tk.r(56.) { 13. } else { 9. });
    let available = width - tk.r(1.3) - if wide { left + right + tk.r(2.) } else { 0. };

    let (mut entry, mut asks, mut aside, mut bad) = (None, false, None, None);
    let middle = match &status {
        Status::Done(None) => {
            let value = (t("connections:inbox.imported"), true);
            flow(tk, value, None, Link::None, available)
        }
        Status::Done(Some(e)) | Status::Planned(e) if e.idle() => {
            entry = Some(*e);
            let value = if e.in_book > 0 {
                tc("connections:inbox.inBook", e.in_book, &[])
            } else if e.counts.skipped > 0 {
                t("connections:inbox.known")
            } else {
                t("connections:inbox.nothing")
            };
            // A wallet nothing went into was never made.
            let to = (!e.new_wallet && !e.prices()).then(|| place(app, tk, item, e, true));
            flow(tk, (value, true), to, Link::None, available)
        }
        Status::Done(Some(e)) => {
            entry = Some(*e);
            let waiting = e.held_rows.len();
            aside = if waiting > 0 {
                Some(tc("connections:inbox.held", waiting, &[]))
            } else {
                (e.in_book > 0).then(|| tc("connections:inbox.inBook", e.in_book, &[]))
            };
            let to = place(app, tk, item, e, false);
            let value = (brings(e), false);
            flow(tk, value, Some(to), Link::Solid, available)
        }
        Status::Planned(e) => {
            entry = Some(*e);
            let value = if importing(st) {
                (brings(e), false)
            } else {
                let undone = st.undone.contains(&key);
                let words = if undone {
                    "connections:inbox.undone"
                } else {
                    "connections:inbox.stopped"
                };
                (t(words), true)
            };
            let to = place(app, tk, item, e, !importing(st));
            flow(tk, value, Some(to), Link::Dashed, available)
        }
        Status::Needs(Need::Timezone, _) if st.zone_from(item).is_some() => {
            asks = true;
            let first = st.zone_from(item).map(name).unwrap_or_default();
            let with = tr("connections:inbox.with", &[("name", &first)]);
            let value = (rows_in(item), true);
            flow(tk, value, Some(muted(tk, with)), Link::Dashed, available)
        }
        Status::Needs(need, decision) => {
            asks = true;
            bad = bad_row(*decision).filter(|_| *need == Need::Rows);
            let value = note(st, item, *need, *decision).unwrap_or_else(|| rows_in(item));
            let to = decide(app, tk, layer, item, *need, *decision);
            let to = to.opacity(if st.working() { 0.5 } else { 1. });
            flow(tk, (value, true), Some(to), Link::Dashed, available)
        }
        Status::Waiting => flow(tk, (rows_in(item), true), None, Link::None, available),
    };
    // Which file asks matters more than its dates.
    let dates = item.coverage.as_ref().map(super::Coverage::dates);
    let under = dates
        .filter(|_| !asks)
        .or_else(|| (title != named).then(|| named.clone()));
    let source = row()
        .min_w(0.)
        .center_y()
        .gap(tk.r(0.625))
        .child(logo(app, cx, tk, item))
        .child(
            col()
                .min_w(0.)
                .shrink()
                .gap(tk.r(0.125))
                .child(
                    revealed(title.clone(), Cut::Middle)
                        .font(tk.tsm(500.))
                        .color(tk.fg),
                )
                .children(under.map(|s| {
                    revealed(s, Cut::Middle)
                        .font(tk.txs(400.).features("'tnum' 1"))
                        .color(tk.muted_fg)
                })),
        );
    let opened = (entry.is_some() || bad.is_some()) && st.opened.as_ref() == Some(&key);
    let mut end = row()
        .center_y()
        .justify_end()
        .gap(tk.r(0.625))
        .children(aside.map(|s| {
            // One line, however little room there is.
            revealed(s, Cut::End)
                .font(tk.txs(400.).features("'tnum' 1"))
                .color(tk.muted_fg)
                .shrink()
        }));
    if entry.is_some() {
        let glyph = if opened {
            &I::CHEVRON_UP
        } else {
            &I::CHEVRON_DOWN
        };
        end = end.child(ic(glyph, tk.r(1.), tk.muted_fg).a11y_hidden());
    } else if bad.is_some() {
        // The row has a button of its own, so only the chevron opens it.
        let key = key.clone();
        let glyph = if opened {
            &I::CHEVRON_UP
        } else {
            &I::CHEVRON_DOWN
        };
        let label = format!("{} · {named}", t("connections:inbox.why"));
        end = end.child(
            button::icon_button(
                tk,
                format!("inbox-why-{index}"),
                Variant::Ghost,
                tk.r(1.25),
                glyph,
                tk.r(1.),
                label,
            )
            .expanded(opened)
            .on_press(move |a: &mut App| toggle_row(a, &key)),
        );
    }
    let body = pairing::line(
        tk,
        if wide {
            source.w(left)
        } else {
            source.shrink()
        },
        middle,
        if wide { end.w(right) } else { end },
        wide,
    );
    let mut head = row()
        .key(format!("inbox-file-{index}"))
        .w_full()
        .min_h(tk.r(3.5))
        .center_y()
        .px(tk.r(0.625))
        .py(tk.r(0.625))
        .child(body);
    if entry.is_some() {
        head = head
            .role("button")
            .label(format!("{title} · {named}"))
            .focusable(true)
            .expanded(opened)
            .hover(tk.row_hover)
            .focus_highlight(tk.accent)
            .cursor(rune::Cursor::Pointer)
            .on_press(move |a: &mut App| toggle_row(a, &key));
    }
    let mut line = col()
        .key(format!("inbox-row-{index}"))
        .w_full()
        .role("listitem")
        .child(head);
    if let Some(entry) = entry.filter(|_| opened) {
        line = line
            .fill(tk.card)
            .radius(tk.r(0.65))
            .child(details(app, tk, layer, item, entry, wide));
    }
    if let Some(bad) = bad.filter(|_| opened) {
        let why = strong(tk, bad_row_text(bad)).pl(tk.r(3.275));
        let why = why.pr(tk.r(0.625)).pb(tk.r(0.875));
        line = line.fill(tk.card).radius(tk.r(0.65)).child(why);
    }
    line
}

fn toggle_row(app: &mut App, key: &str) {
    let st = &mut app.wallets.imports.inbox;
    st.menu = None;
    st.edit = None;
    st.opened = (st.opened.as_deref() != Some(key)).then(|| key.to_owned());
}

/// What an opened row adds: the file and what of it was not new, left out or stays linked.
fn details(app: &App, tk: &Tk, layer: &mut Vec<El>, item: &Item, entry: &Entry, wide: bool) -> El {
    let st = &app.wallets.imports.inbox;
    let index = item.index;
    let fact = |label: &str, value: El| {
        let label = muted(tk, t(&format!("connections:inbox.fact.{label}")));
        let cell = if wide {
            col().min_w(0.).shrink().gap(tk.r(0.125))
        } else {
            row().w_full().center_y().justify_between().gap(tk.r(1.))
        };
        cell.child(label)
            .child(row().min_h(tk.r(1.75)).min_w(0.).center_y().child(value))
    };
    let to = match Place::of(app, item) {
        Place::Wallet => "wallet",
        Place::Account => "account",
        Place::Source => "source",
    };
    let number = |n: usize| strong(tk, crate::wallets::detail::count(n as f64));
    let mut facts = vec![fact(
        "file",
        revealed(name(item), Cut::Middle)
            .font(tk.tsm(500.))
            .color(tk.fg),
    )];
    facts.extend(item.rows.map(|n| fact("rows", number(n))));
    // Those in another wallet have a line of their own.
    let known = entry.counts.skipped.saturating_sub(entry.in_book);
    if known > 0 {
        facts.push(fact("known", number(known)));
    }
    if entry.in_book > 0 {
        let wallets = entry.in_book_wallets.join(", ");
        let n = crate::wallets::detail::count(entry.in_book as f64);
        let all = if wallets.is_empty() {
            n
        } else {
            format!("{n} · {wallets}")
        };
        let value = revealed(all, Cut::Middle).font(tk.tsm(500.)).color(tk.fg);
        facts.push(fact("inBook", value));
    }
    // The rest beyond the rows listed here is in the review queue of the transactions.
    let beyond = entry.held.saturating_sub(entry.held_rows.len());
    if beyond > 0 {
        let value = if st.done(item) && !entry.held_rows.is_empty() {
            let n = crate::wallets::detail::count(beyond as f64);
            let label = tc("connections:inbox.held", beyond, &[]);
            review(tk, format!("inbox-held-{index}"), &n, &entry.label).label(label)
        } else {
            number(beyond)
        };
        facts.push(fact("review", value));
    }
    if !entry.prices() && !st.done(item) && !st.working() {
        facts.push(fact(to, destination(app, tk, layer, item, entry)));
    } else if entry.new_wallet && entry.wallet_id.is_some() && !st.working() {
        let editing = st.edit.as_ref().filter(|e| e.index == index);
        facts.push(fact(
            to,
            match editing {
                Some(edit) => field(app, tk, item, edit).w(tk.r(14.)),
                None => row()
                    .min_w(0.)
                    .center_y()
                    .gap(tk.r(0.25))
                    .child(
                        revealed(entry.label.clone(), Cut::Middle)
                            .font(tk.tsm(500.))
                            .color(tk.fg)
                            .shrink(),
                    )
                    .child(pencil(app, tk, item, entry.label.clone())),
            },
        ));
    }
    let table = st.matched(item);
    let mut notes = reasons(&entry.left_out, table);
    let settle = table && !st.working() && (!notes.is_empty() || !st.done(item));
    if entry.save_sync_path {
        notes.push(t("connections:inbox.kept"));
    }
    if entry.sync_stopped {
        notes.push(t("connections:inbox.syncStopped"));
    }
    let layout = if wide {
        row().gap(tk.r(2.25))
    } else {
        col().gap(tk.r(0.125))
    };
    col()
        .key(format!("inbox-details-{index}"))
        .w_full()
        // Under the name, past the logo.
        .pl(tk.r(3.275))
        .pr(tk.r(0.625))
        .pb(tk.r(0.875))
        .gap(tk.r(0.625))
        .child(layout.w_full().children(facts))
        .children((!notes.is_empty()).then(|| {
            col()
                .gap(tk.r(0.25))
                .children(notes.into_iter().map(|n| muted(tk, n)))
        }))
        .children(settle.then(|| {
            row().child(
                button(
                    tk,
                    format!("inbox-columns-{index}"),
                    Variant::Outline,
                    Size::Xs,
                    None,
                    &t("connections:columns.again"),
                    true,
                )
                .on_press(move |a: &mut App| open_file(a, index)),
            )
        }))
        .children((!entry.held_rows.is_empty()).then(|| {
            let rows = entry
                .held_rows
                .iter()
                .map(|row| (row, entry.label.as_str()));
            held_rows(app, tk, "file", rows)
        }))
}

/// An amount as the file or the book has it, in its own coin.
fn coins(amount: &serde_json::Value, asset: &str) -> String {
    let amount = match amount {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Null => String::new(),
        number => number.to_string(),
    };
    let amount = amount.trim_start_matches(['-', '+']);
    let short = match amount.split_once('.') {
        Some(_) => amount.trim_end_matches('0').trim_end_matches('.'),
        None => amount,
    };
    let asset = crate::wallets::columns::unit_label(asset);
    format!(
        "{} {asset}",
        crate::review::model::format_exact_decimal(short)
    )
}

fn day(date: &str) -> String {
    use crate::format::Day;
    let day = date.get(..10).and_then(Day::parse);
    day.map_or_else(|| date.to_owned(), Day::numeric_ui)
}

/// Why a row waits, in one sentence.
fn held_why(row: &Held) -> String {
    let words = |key: String| {
        t(if has(&key) {
            &key
        } else {
            "connections:inbox.heldWhy.other"
        })
    };
    let Some(other) = &row.other else {
        return words(format!("connections:inbox.heldWhy.{}", row.reason));
    };
    let key = if row.reason == "other_amount" {
        "connections:inbox.heldAmount"
    } else {
        "connections:inbox.heldLike"
    };
    tr(
        key,
        &[
            ("label", &other.label),
            ("date", &day(&other.date)),
            ("amount", &coins(&other.amount, &other.asset)),
        ],
    )
}

/// Rows held for review, one question each: leave it out, or count it.
fn held_rows<'a>(
    app: &App,
    tk: &Tk,
    place: &str,
    rows: impl Iterator<Item = (&'a Held, &'a str)>,
) -> El {
    let st = &app.wallets.imports.inbox;
    let mut list = col()
        .key(format!("inbox-review-{place}"))
        .w_full()
        .role("list")
        .label(t("connections:inbox.fact.review"));
    for (n, (row, label)) in rows.enumerate() {
        if n > 0 {
            let line = rune::el().h(1.).w_full().fill(tk.fg.alpha(0.055));
            list = list.child(line.a11y_hidden());
        }
        list = list.child(held_row(st, tk, place, row, label));
    }
    list
}

fn signed_amount(held: &Held) -> String {
    let sign = match held.direction.as_str() {
        "outbound" | "out" | "outgoing" => "− ",
        _ => "+ ",
    };
    format!("{sign}{}", coins(&held.amount, &held.asset))
}

fn held_row(st: &State, tk: &Tk, place: &str, held: &Held, label: &str) -> El {
    let id = &held.transaction_id;
    let amount = signed_amount(held);
    let date = day(&held.date);
    let said = format!("{date} · {amount} · {label}");
    let idle = !st.working() && !st.answering.iter().any(|a| a.row == *id);
    let answer = |counts: bool| {
        let words = t(if counts && held.other.is_some() {
            "connections:inbox.bothReal"
        } else if counts {
            "connections:inbox.countIt"
        } else {
            "connections:inbox.leaveOut"
        });
        let (key, variant) = if counts {
            ("count", Variant::Ghost)
        } else {
            ("leave", Variant::Outline)
        };
        let row = id.clone();
        let key = format!("inbox-{key}-{place}-{id}");
        button(tk, key, variant, Size::Xs, None, &words, idle)
            .label(format!("{words} · {said}"))
            .on_press(move |a: &mut App| batch::settle(a, &row, counts))
    };
    let small = |s: String| {
        text(s)
            .font(tk.tsm(400.).features("'tnum' 1"))
            .color(tk.muted_fg)
    };
    row()
        .key(format!("inbox-held-{place}-{id}"))
        .w_full()
        .min_h(tk.r(3.25))
        .py(tk.r(0.5))
        .flex_wrap()
        .center_y()
        .gap(tk.r(0.75))
        .role("listitem")
        .child(
            col()
                .min_w(0.)
                .shrink()
                .gap(tk.r(0.125))
                .child(
                    row()
                        .flex_wrap()
                        .center_y()
                        .gap(tk.r(0.625))
                        .child(small(date))
                        .child(strong(tk, amount))
                        .child(small(label.to_owned())),
                )
                .child(muted(tk, held_why(held))),
        )
        .child(row().key("gap").grow(1.))
        .child(
            row()
                .key("answers")
                .center_y()
                .gap(tk.r(0.375))
                .child(answer(false))
                .child(answer(true)),
        )
}

/// The review queue of `wallet`'s transactions.
pub(super) fn review_route(wallet: &str) -> String {
    let wallet = crate::wallets::detail::notices_enc(wallet);
    format!("/transactions?period=all&quick=review_queue&wallet={wallet}#transactions-table")
}

fn review(tk: &Tk, key: String, label: &str, wallet: &str) -> El {
    let to = review_route(wallet);
    button_trailing(
        tk,
        key,
        Variant::Link,
        Size::Sm,
        None,
        label,
        &I::ARROW_RIGHT,
        true,
    )
    .role("link")
    .px(0.)
    .on_press(move |a: &mut App| a.navigate(&to))
}

/// From the user's go to its result, statements aside: those have their own dialog.
fn importing(st: &State) -> bool {
    st.go.is_some() || (st.applying.is_some() && !st.undoing && st.statement.is_none())
}

/// What happened, and the one thing to do about it: take it back, or import what is left.
fn summary(app: &App, tk: &Tk) -> El {
    let st = &app.wallets.imports.inbox;
    let line = row()
        .key("inbox-summary")
        .w_full()
        .min_h(tk.r(2.5))
        .px(tk.r(0.625))
        .flex_wrap()
        .center_y()
        .gap(tk.r(0.75));
    let title = |s: String| {
        text(s)
            .font(tk.tbase(600.).features("'tnum' 1"))
            .color(tk.fg)
            .wrap()
    };
    let running = if importing(st) {
        Some("connections:inbox.running")
    } else {
        st.undoing.then_some("connections:inbox.undoing")
    };
    if let Some(key) = running {
        return line.child(
            row()
                .key("inbox-running")
                .center_y()
                .gap(tk.r(0.625))
                .role("status")
                .child(crate::ui::loading(tk.r(1.), tk.muted_fg).a11y_hidden())
                .child(title(t(key))),
        );
    }
    let left = if st.planning.is_some() { 0 } else { st.left() };
    let asked = st.questions();
    let imported = st.results.values().flatten().next().is_some();
    let undone = left > 0 && st.all_undone();
    let waiting = tc(
        if undone {
            "connections:inbox.undoneFiles"
        } else {
            "connections:inbox.left"
        },
        left,
        &[],
    );
    let total = st.total();
    let mut words = Vec::new();
    if imported && total.imported + total.updated > 0 {
        words.push(counts(&total));
    } else if left > 0 && !imported {
        words.push(if undone {
            t("connections:inbox.undone")
        } else {
            waiting.clone()
        });
    } else if imported {
        words.push(t("connections:inbox.known"));
    }
    if asked > 0 {
        words.push(tc("connections:inbox.decide", asked, &[]));
    }
    if words.is_empty() {
        words.push(tc("connections:inbox.count", st.rows().len(), &[]));
    }
    let held = st.held().len();
    let line = line.child(
        row()
            .key("inbox-done")
            .center_y()
            .flex_wrap()
            .gap(tk.r(0.75))
            .child(title(words.join(" · ")).role("status"))
            .children((imported && left > 0).then(|| muted(tk, waiting).key("inbox-left")))
            .children((held > 0).then(|| {
                let open = st.reviewing;
                button_trailing(
                    tk,
                    "inbox-review",
                    Variant::Link,
                    Size::Sm,
                    None,
                    &tc("connections:inbox.held", held, &[]),
                    if open {
                        &I::CHEVRON_UP
                    } else {
                        &I::CHEVRON_DOWN
                    },
                    true,
                )
                .px(0.)
                .expanded(open)
                .on_press(|a: &mut App| a.wallets.imports.inbox.reviewing ^= true)
            })),
    );
    let mut actions = row().key("inbox-actions").center_y().gap(tk.r(0.75));
    let idle = !st.working();
    if imported && idle {
        actions = actions.child(
            button(
                tk,
                "inbox-open-review",
                Variant::Link,
                Size::Sm,
                Some(&I::LIST_CHECKS),
                &t("reports:readiness.openReview"),
                true,
            )
            .role("link")
            .on_press(|a: &mut App| a.navigate("/review")),
        );
    }
    if imported && total.imported > 0 {
        actions = actions.child(transactions(st, tk));
    }
    if !st.runs.is_empty() {
        actions = actions.child(
            button(
                tk,
                "inbox-undo",
                Variant::Outline,
                Size::Sm,
                Some(&I::ROTATE_CCW),
                &t("connections:inbox.undo"),
                idle,
            )
            .on_press(batch::undo),
        );
    }
    if left > 0 {
        let label = if st.stopped.is_empty() {
            "connections:inbox.import"
        } else {
            "connections:inbox.importAgain"
        };
        actions = actions.child(
            button(
                tk,
                "inbox-import",
                Variant::Default,
                Size::Sm,
                None,
                &t(label),
                idle,
            )
            .on_press(batch::go),
        );
    }
    line.child(row().key("inbox-gap").grow(1.)).child(actions)
}

/// The way to what was imported: the one wallet's transactions, or all.
fn transactions(st: &State, tk: &Tk) -> El {
    let entries = st.results.values().flatten().filter(|e| !e.idle());
    let labels: std::collections::BTreeSet<_> = entries
        .map(|e| (!e.prices()).then_some(e.label.as_str()))
        .collect();
    let to = match labels.first() {
        Some(Some(label)) if labels.len() == 1 => {
            let label = crate::wallets::detail::notices_enc(label);
            format!("/transactions?wallet={label}")
        }
        _ => "/transactions".to_owned(),
    };
    button(
        tk,
        "inbox-transactions",
        Variant::Link,
        Size::Sm,
        None,
        &t("connections:inbox.transactions"),
        true,
    )
    .role("link")
    .on_press(move |a: &mut App| a.navigate(&to))
}

fn more(app: &mut App) {
    let st = &mut app.wallets.imports.inbox;
    if st.shown.max(PAGE) < st.rows().len() {
        st.shown = st.shown.max(PAGE) + PAGE;
    }
}

fn files(app: &App, cx: &Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    let st = &app.wallets.imports.inbox;
    let rows = st.rows();
    let width = cx.layout_size("inbox-rows").map_or(tk.r(60.), |[w, _]| w);
    let shown = rows.len().min(st.shown.max(PAGE));
    let mut list = col()
        .key("inbox-rows")
        .w_full()
        .role("list")
        .label(t("connections:inbox.title"));
    for (n, item) in rows.iter().take(shown).enumerate() {
        if n > 0 && st.asks(rows[n - 1]) && !st.asks(item) {
            // What asks stands apart from what is done.
            list = list.child(rune::el().h(tk.r(1.25)).a11y_hidden());
        } else if n > 0 {
            let line = rune::el().h(1.).w_full().fill(tk.fg.alpha(0.055));
            list = list.child(line.a11y_hidden());
        }
        list = list.child(file_row(app, cx, tk, layer, item, width));
    }
    list.children((shown < rows.len()).then(|| crate::ui::more::end("inbox", shown, more)))
}

/// Names shown for one reason before the rest is a number.
const NAMED: usize = 6;

/// Files that are no import, by name, a line for each reason.
fn aside(st: &State, preview: &Preview) -> Vec<String> {
    let mut reasons = std::collections::BTreeMap::<String, Vec<String>>::new();
    for item in preview.files.iter().filter(|i| !i.candidate()) {
        let names = reasons.entry(refusal(st, item)).or_default();
        names.push(name(item));
    }
    reasons
        .into_iter()
        .map(|(reason, mut names)| {
            let more = names.len().saturating_sub(NAMED);
            if more > 0 && !st.all_named {
                names.truncate(NAMED);
                names.push(tc("connections:inbox.more", more, &[]));
            }
            format!("{} · {reason}", names.join(", "))
        })
        .collect()
}

fn foot(app: &App, tk: &Tk) -> Option<El> {
    let st = &app.wallets.imports.inbox;
    let preview = st.preview.as_ref()?;
    let lines = aside(st, preview);
    let mut out = preview.files.iter().filter(|i| !i.candidate());
    let many = out.nth(NAMED).is_some();
    (!lines.is_empty()).then(|| {
        col()
            .key("inbox-foot")
            .w_full()
            .px(tk.r(0.625))
            .gap(tk.r(0.25))
            .children(lines.into_iter().map(|line| muted(tk, line)))
            .children((many && !st.all_named).then(|| {
                let label = t("connections:inbox.showAll");
                row().child(
                    button(
                        tk,
                        "inbox-names",
                        Variant::Link,
                        Size::Xs,
                        None,
                        &label,
                        true,
                    )
                    .px(0.)
                    .on_press(|a: &mut App| a.wallets.imports.inbox.all_named = true),
                )
            }))
    })
}

/// A line about something that went wrong, with the one way on.
fn alert(tk: &Tk, key: &str, ink: rune::Color, words: &str, action: Option<El>) -> El {
    row()
        .key(format!("inbox-{key}"))
        .w_full()
        .px(tk.r(0.625))
        .center_y()
        .gap(tk.r(0.625))
        .role("alert")
        .child(ic(&I::TRIANGLE_ALERT, tk.r(1.), ink).a11y_hidden())
        .child(
            text(t(words))
                .font(tk.tsm(400.))
                .color(tk.fg)
                .wrap()
                .min_w(0.)
                .shrink(),
        )
        .children(action)
}

fn problems(app: &App, tk: &Tk) -> Vec<El> {
    let st = &app.wallets.imports.inbox;
    let mut out = Vec::new();
    if let Some(notice) = &st.notice {
        let (words, wallets) = match notice {
            Notice::Refused => ("connections:inbox.refused", None),
            Notice::Lost => ("connections:inbox.lost", None),
            Notice::Changed(wallets) => ("connections:inbox.undoChanged", Some(wallets)),
            Notice::Gone(wallets) => ("connections:inbox.undoGone", Some(wallets)),
        };
        let runs = wallets.map(|wallets| {
            let to = match wallets.first() {
                Some(one) if wallets.len() == 1 => format!("/connections/{one}"),
                _ => "/connections".to_owned(),
            };
            button(
                tk,
                "inbox-runs",
                Variant::Outline,
                Size::Sm,
                None,
                &t("connections:inbox.runs"),
                true,
            )
            .role("link")
            .on_press(move |a: &mut App| a.navigate(&to))
        });
        out.push(alert(tk, "notice", tk.warn.text, words, runs));
    }
    if st.failed {
        let retry = (!st.paths.is_empty() && !st.working()).then(|| {
            button(
                tk,
                "inbox-again",
                Variant::Outline,
                Size::Sm,
                None,
                &t("connections:inbox.again"),
                true,
            )
            .on_press(super::retry)
        });
        let words = "connections:inbox.error";
        out.push(alert(tk, "problem", tk.destructive, words, retry));
    }
    if st.preview.as_ref().is_some_and(|p| p.truncated) {
        let words = "connections:inbox.truncated";
        out.push(alert(tk, "truncated", tk.warn.text, words, None));
    }
    if st.behind {
        let words = "connections:inbox.journal";
        out.push(alert(tk, "journal", tk.warn.text, words, None));
    }
    out
}

/// The page's own actions once there is a list: more files, or start over.
pub(in crate::wallets::imports) fn actions(app: &App, tk: &Tk) -> Vec<El> {
    let st = &app.wallets.imports.inbox;
    if st.rows().is_empty() || app.prefs.hide_sensitive() {
        return vec![];
    }
    if st.ticket.is_some() || st.picker.is_some() {
        return vec![status(app, tk), cancel(tk)];
    }
    if st.working() {
        return vec![];
    }
    let mut out = vec![];
    if st.open() {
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
            .on_press(|a: &mut App| a.wallets.imports.inbox = State::default()),
        );
    }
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
    let key = if st.ticket.is_some() {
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

/// The start of the page, above the sources.
fn start(app: &App, tk: &Tk) -> El {
    let st = &app.wallets.imports.inbox;
    let words = col()
        .items_center()
        .gap(tk.r(0.375))
        .child(
            text(t("connections:inbox.drop"))
                .font(tk.tlg(600.))
                .color(tk.fg)
                .role("heading")
                .align(rune::Align::Center)
                .wrap(),
        )
        .child(
            text(t("connections:inbox.formats"))
                .font(tk.tsm(400.))
                .color(tk.muted_fg)
                .align(rune::Align::Center)
                .wrap(),
        );
    let mut actions = row().center_y().flex_wrap().justify_center().gap(tk.r(0.5));
    if st.working() {
        actions = actions
            .min_h(tk.r(2.))
            .child(status(app, tk))
            .child(cancel(tk));
    } else {
        for (folder, key, variant, glyph, label) in [
            (
                false,
                "inbox-files",
                Variant::Default,
                &I::FILE_UP,
                "connections:inbox.files",
            ),
            (
                true,
                "inbox-folder",
                Variant::Outline,
                &I::FOLDER_OPEN,
                "connections:inbox.folder",
            ),
        ] {
            actions = actions.child(
                button(tk, key, variant, Size::Sm, Some(glyph), &t(label), true)
                    .on_press(move |a: &mut App, tx: &mut Tx| pick(a, tx, folder)),
            );
        }
        actions = actions.child(
            button(
                tk,
                "inbox-table",
                Variant::Outline,
                Size::Sm,
                Some(&I::FILE_SPREADSHEET),
                &t("connections:catalog.sources.generic-ledger.title"),
                true,
            )
            .on_press(|a: &mut App, tx: &mut Tx| super::pick_table(a, tx, None)),
        );
    }
    col()
        .key("inbox-drop")
        .w_full()
        .center()
        .padding(tk.r(2.))
        .radius(tk.r(0.75))
        .border(1., if st.hover { tk.ring } else { tk.border })
        .border_dash(4., 4.)
        .fill(if st.hover {
            tk.accent.alpha(0.6)
        } else {
            rune::Color::TRANSPARENT
        })
        .child(
            col()
                .items_center()
                .gap(tk.r(1.25))
                .max_w(tk.r(40.))
                .child(words)
                .child(actions),
        )
}

/// Whether files are being worked on or shown: then the page is theirs alone.
pub(in crate::wallets::imports) fn listing(app: &App) -> bool {
    let st = &app.wallets.imports.inbox;
    !app.prefs.hide_sensitive() && (st.ticket.is_some() || !st.rows().is_empty())
}

/// The page under its header.
pub(in crate::wallets::imports) fn view(
    app: &App,
    cx: &Cx<App>,
    tk: &Tk,
    layer: &mut Vec<El>,
) -> El {
    let st = &app.wallets.imports.inbox;
    if app.prefs.hide_sensitive() {
        return muted(tk, t("connections:inbox.hidden"));
    }
    let body = col()
        .key("inbox-body")
        .w_full()
        .gap(tk.r(0.75))
        .children(problems(app, tk));
    if st.rows().is_empty() {
        let empty = st.preview.as_ref().is_some_and(|p| p.files.is_empty());
        return body
            .children(empty.then(|| muted(tk, t("connections:inbox.empty")).role("status")))
            .children(foot(app, tk))
            .child(start(app, tk));
    }
    statement::dialog(app, tk, layer);
    let held = st.held();
    let reviewing = st.reviewing && !held.is_empty() && !importing(st) && !st.undoing;
    let review = reviewing.then(|| {
        col()
            .key("inbox-reviewing")
            .w_full()
            .px(tk.r(0.625))
            .radius(tk.r(0.65))
            .fill(tk.card)
            .child(held_rows(app, tk, "all", held.into_iter()))
    });
    body.child(summary(app, tk))
        .children(review)
        .child(files(app, cx, tk, layer))
        .children(foot(app, tk))
}

/// Files dropped anywhere on the page are imported.
pub(in crate::wallets::imports) fn dropping(app: &App, tk: &Tk, page: El) -> El {
    let st = &app.wallets.imports.inbox;
    if st.working() || !super::active(app) {
        return page;
    }
    // The drop area shows it itself.
    let over = st.hover && !st.rows().is_empty();
    drop_target(tk, page, over)
}

/// Files dropped on Wallets & sources go the same way, on the Smart Import page.
pub(crate) fn dropping_on_list(app: &App, tk: &Tk, page: El) -> El {
    let st = &app.wallets.imports.inbox;
    if st.working() || !super::free(app) {
        return page;
    }
    drop_target(tk, page, st.hover)
}

pub(super) fn dropped(app: &mut App, paths: &[std::path::PathBuf]) {
    app.wallets.imports.inbox.hover = false;
    if super::free(app) {
        app.navigate("/imports");
        inspect(app, paths);
    }
}

fn drop_target(tk: &Tk, page: El, over: bool) -> El {
    let page = page
        .on_drop_files(|a: &mut App, paths: &[std::path::PathBuf], _: &mut Tx| {
            dropped(a, paths);
        })
        .on_drop_hover(|a: &mut App, hover: bool, _: &mut Tx| {
            a.wallets.imports.inbox.hover = hover && super::free(a);
        });
    if !over {
        return page;
    }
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
}

/// The receipt is owned by Smart Import. Review can show its first question,
/// but only the original page handles decisions and the undo for this drop.
pub(crate) fn review_card(app: &App, tk: &Tk) -> Option<El> {
    let st = &app.wallets.imports.inbox;
    if app.route.path() != "/review" || app.locked || app.switching() || st.undoing {
        return None;
    }
    let rows = st.held();
    // The receipt lists at most 50 questions per file. Further rows may
    // already have been answered elsewhere, so link to the live queue.
    let more = st
        .rows()
        .iter()
        .filter_map(|i| st.results.get(&i.key())?.as_ref())
        .any(|e| e.held > e.held_rows.len());
    if rows.is_empty() && !more {
        return None;
    }
    let hidden = app.prefs.hide_sensitive();
    let title = if rows.is_empty() {
        t("review:checks.importOverflow")
    } else {
        tc("review:checks.imports", rows.len(), &[])
    };
    let mut card = crate::ui::surface(tk)
        .key("rv-import-questions")
        .w_full()
        .padding(tk.card_pad())
        .gap(tk.r(0.5))
        .child(
            text(title)
                .role("heading")
                .level(2)
                .font(tk.tbase(600.))
                .color(tk.fg)
                .wrap(),
        );
    if hidden {
        return Some(card);
    }
    if let Some(&(first, wallet)) = rows.first() {
        let detail = format!(
            "{} · {} · {}",
            wallet,
            day(&first.date),
            signed_amount(first)
        );
        card = card
            .child(strong(tk, detail).wrap())
            .child(muted(tk, held_why(first)).wrap())
            .child(
                row().child(
                    button_trailing(
                        tk,
                        "rv-open-import",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t("review:checks.openImport"),
                        &I::ARROW_RIGHT,
                        true,
                    )
                    .role("link")
                    .on_press(open_review),
                ),
            );
    }
    if more {
        card = card.child(
            row().child(
                button_trailing(
                    tk,
                    "rv-import-overflow",
                    Variant::Link,
                    Size::Sm,
                    None,
                    &t("review:checks.moreImports"),
                    &I::ARROW_RIGHT,
                    true,
                )
                .px(0.)
                .role("link")
                .on_press(|a: &mut App| a.navigate(crate::review::REVIEW_QUEUE)),
            ),
        );
    }
    Some(card)
}

pub(super) fn open_review(app: &mut App) {
    if app.route.path() == "/review"
        && super::free(app)
        && !app.wallets.imports.inbox.held().is_empty()
    {
        app.wallets.imports.inbox.reviewing = true;
        app.navigate("/imports");
    }
}
