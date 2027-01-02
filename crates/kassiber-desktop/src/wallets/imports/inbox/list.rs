//! What Smart Import draws: the drop area to start with, then one line that says what happened
//! and the files under it, like the rows on Matches: the source, what it brought and the wallet
//! that went into. A row opens for the rest.
use std::rc::Rc;
use std::sync::Arc;

use rune::{Cx, El, TextEdit, Tx, col, row, text, text_input};
use rune_kit::Placement;

use super::super::sources::entry_of;
use super::batch::{self, Counts, Decision, Entry, Held, LeftOut, Notice, Status};
use super::{Item, Need, Preview, State, inspect, open_file, pick, statement};
use crate::app::App;
use crate::i18n::{has, t, tc, tr};
use crate::icons as I;
use crate::overview::add_connection::{Frame, Source};
use crate::theme::Tk;
use crate::ui::button::{self, Size, Variant, button, button_trailing};
use crate::ui::kit_menu::{self, Entry as MenuEntry, Item as MenuItem};
use crate::ui::oneline::{Cut, revealed};
use crate::ui::popup::TriggerExt;
use crate::ui::{ic, pairing};
use crate::wallets::columns;

/// Rows drawn at first and with each scroll to the end.
pub(super) const PAGE: usize = 60;
const FIELD: &str = "inbox-edit-field";

/// The open menu: a file's destination, or its time zone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Menu {
    Actions,
    Wallet(usize),
    Zone(usize),
}

/// The one text field a row can turn into.
pub(super) struct Edit {
    pub index: usize,
    pub zone: bool,
    pub back: String,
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
        "securities" => "connections:inbox.securities",
        "futures" => "connections:inbox.futures",
        "unreadable" | "unsafe_path" => "connections:inbox.unreadable",
        "limit" => {
            if let Some(maximum) = item.detail.maximum {
                let key = format!("connections:inbox.limits.{}", item.detail.reason);
                if has(&key) {
                    return tc(&key, maximum, &[]);
                }
            }
            "connections:inbox.limit"
        }
        "empty" => "connections:inbox.emptyExport",
        "no_movements" => "connections:inbox.noMovements",
        _ if item.format == "document" => "connections:inbox.document",
        _ => "connections:inbox.unknown",
    })
}

/// What stands in the way, where the action alone does not say it.
fn note(st: &State, item: &Item, need: Need, decision: Option<&Decision>) -> Option<String> {
    match need {
        Need::Wallet => {
            let reason = decision?.detail.reason.as_str();
            Some(t(match reason {
                "archived" => "connections:inbox.archived",
                "several" => "connections:inbox.several",
                "asset_scope" => "connections:inbox.assetScope",
                "unknown_wallet" => "connections:inbox.unavailable",
                "other_account" | "wrong_wallet" => "connections:inbox.otherAccount",
                "limit" => "connections:inbox.incomplete",
                _ => return None,
            }))
        }
        Need::Timezone => Some(t(
            if decision.is_some_and(|d| d.detail.reason == "other_timezone") {
                "connections:inbox.clockAmbiguous"
            } else {
                "connections:inbox.clockMissing"
            },
        )),
        Need::Rows => {
            let detail = decision.map_or(&item.detail, |d| &d.detail);
            if let Some(row) = detail.row {
                return Some(bad_row_text((row, &detail.reason)));
            }
            Some(t(match detail.reason.as_str() {
                "quotes" => "connections:inbox.checkQuotes",
                "several_accounts" => "connections:inbox.separateAccounts",
                "limit" => "connections:inbox.shorterExport",
                "currency" => "connections:inbox.checkCurrency",
                "network" => "connections:inbox.checkNetwork",
                "conflict" | "earlier_import" => "connections:inbox.checkEarlier",
                "nothing_to_import" => "connections:inbox.noReadableRows",
                _ if item.format == "kraken_csv" => "connections:inbox.krakenLedger",
                _ => "connections:inbox.freshExport",
            }))
        }
        Need::Companion if item.format == "bitfinex_csv" => {
            Some(t("connections:inbox.bitfinexReports"))
        }
        Need::Companion if item.format != "bisq_csv" => Some(t("connections:inbox.companion")),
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
        Need::Overlap
            if decision.is_some_and(|d| {
                matches!(
                    d.detail.reason.as_str(),
                    "changed" | "changed_rows" | "reference" | "conflict"
                )
            }) =>
        {
            Some(t("connections:inbox.keepBook"))
        }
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

/// The CSV shares the exchange's name and artwork, never its API setup.
fn source(app: &App, format: &str) -> Option<&'static Source> {
    if format == "kraken_csv" {
        return super::available(app).find(|src| !src.planned && src.id == "kraken");
    }
    super::source(app, format)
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
                        back: String::new(),
                        text: TextEdit::default(),
                    });
                    &mut edit.text
                })
                .on_submit(|a: &mut App, tx: &mut Tx| {
                    let edit = a.wallets.imports.inbox.edit.as_ref();
                    let back = edit.map(|e| e.back.clone());
                    commit(a);
                    // Back to the control the field stood in for.
                    if let Some(back) = back {
                        tx.focus(back, true);
                    }
                })
                .on_focus_change(|a: &mut App, inside: bool, _: &mut Tx| {
                    if !inside {
                        commit(a);
                    }
                }),
        )
}

fn edit(app: &mut App, tx: &mut Tx, index: usize, zone: bool, value: &str, back: String) {
    let st = &mut app.wallets.imports.inbox;
    st.menu = None;
    st.edit = Some(Edit {
        index,
        zone,
        back,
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
    if let Some(edit) = st.edit.as_ref().filter(|e| e.index == index && !e.zone) {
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
    line
}

fn pencil(app: &App, tk: &Tk, item: &Item, label: String) -> El {
    let index = item.index;
    let back = format!("inbox-rename-{index}");
    button::icon_button(
        tk,
        back.clone(),
        Variant::Ghost,
        tk.r(1.75),
        &I::PENCIL,
        tk.r(0.75),
        Place::of(app, item).rename_label(),
    )
    .on_press(move |a: &mut App, tx: &mut Tx| edit(a, tx, index, false, &label, back.clone()))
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
fn zones(st: &State) -> Vec<String> {
    let mut zones = vec![
        st.local_zone
            .get_or_init(crate::wallets::add::local_time_zone)
            .clone(),
    ];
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
    let st = &app.wallets.imports.inbox;
    let now = st.chosen(item).timezone.or_else(|| match st.status(item) {
        Status::Planned(entry) => entry.timezone.clone(),
        _ => None,
    });
    let mut entries: Vec<MenuEntry> = zones(&app.wallets.imports.inbox)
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
    let back = anchor.to_owned();
    entries.push(MenuEntry::Item(
        MenuItem::new(t("connections:inbox.zoneOther")).on_select_tx(
            move |a: &mut App, tx: &mut Tx| edit(a, tx, index, true, "", back.clone()),
        ),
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
    if need == Need::Companion && item.format == "bitfinex_csv" {
        // The separate Reports importer accepts ZIPs. Dropping another
        // standalone CSV here cannot prove a spot trade.
        return row();
    }
    let chosen = st.chosen(item);
    let label = match need {
        Need::Wallet => match chosen.wallet.as_deref() {
            Some("new") => Place::of(app, item).new_label(),
            Some(id) => {
                let wallets = st.plan.iter().flat_map(|p| p.wallets.iter().flatten());
                let mut named = wallets.filter(|w| w.id == id);
                named
                    .next()
                    .map(|w| w.label.clone())
                    .unwrap_or_else(|| Place::of(app, item).pick_label())
            }
            None => Place::of(app, item).pick_label(),
        },
        Need::Timezone => chosen
            .timezone
            .unwrap_or_else(|| t("connections:inbox.zone")),
        Need::Overlap => t("connections:inbox.take"),
        Need::Columns => t("connections:inbox.columns"),
        Need::Rows if item.can_skip => t("connections:inbox.skipRows"),
        Need::Rows => t("connections:inbox.reread"),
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
            Need::Rows => super::reread(a, a.wallets.imports.inbox.current_selection()),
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
        _ => {}
    }
    let mut actions = row().min_w(0.).flex_wrap().gap(tk.r(0.375));
    if matches!(need, Need::Rows) && item.correctable() {
        let label = t(match decision.map(|d| d.detail.reason.as_str()) {
            Some("amount") => "connections:inbox.correctAmount",
            Some("fee") => "connections:inbox.correctFee",
            Some("price") => "connections:inbox.correctPrice",
            _ => "connections:columns.correct",
        });
        actions = actions.child(
            pill(tk, format!("inbox-correct-{index}"), &label, false)
                .on_press(move |a: &mut App| open_file(a, index)),
        );
        if !skips {
            return actions;
        }
    }
    actions.child(action)
}

/// Keep the reason beside the file and give the answer the remaining space.
fn flow(tk: &Tk, value: (String, bool), to: Option<El>, width: f32) -> El {
    let (value, quiet) = value;
    let from = if quiet {
        muted(tk, value)
    } else {
        strong(tk, value)
    }
    .min_w(0.)
    .shrink();
    let Some(to) = to else {
        return row().w_full().child(from);
    };
    if width < tk.r(18.) {
        return col().w_full().gap(tk.r(0.375)).child(from).child(to);
    }
    row()
        .w_full()
        .center_y()
        .gap(tk.r(0.75))
        .child(from)
        .child(row().grow(1.))
        .child(to)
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
    // Only receipts need room for a second count beside the disclosure.
    let left = (width * 0.2).clamp(tk.r(13.), tk.r(22.));
    let right = if st.asks(item) { tk.r(1.25) } else { tk.r(9.) };
    let available = width - tk.r(1.3) - if wide { left + right + tk.r(2.) } else { 0. };

    let (mut entry, mut asks, mut aside) = (None, false, None);
    let middle = match &status {
        Status::Done(None) => {
            let value = (t("connections:inbox.imported"), true);
            flow(tk, value, None, available)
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
            flow(tk, (value, true), to, available)
        }
        Status::Done(Some(e)) => {
            entry = Some(*e);
            let waiting = e.held;
            aside = if waiting > 0 {
                Some(tc("connections:inbox.held", waiting, &[]))
            } else {
                (e.in_book > 0).then(|| tc("connections:inbox.inBook", e.in_book, &[]))
            };
            let to = place(app, tk, item, e, false);
            let value = (brings(e), false);
            flow(tk, value, Some(to), available)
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
            flow(tk, value, Some(to), available)
        }
        Status::Needs(need, decision) => {
            asks = true;
            let value = note(st, item, *need, *decision).unwrap_or_else(|| rows_in(item));
            let to = decide(app, tk, layer, item, *need, *decision);
            let to = to.opacity(if st.working() { 0.5 } else { 1. });
            flow(tk, (value, true), Some(to), available)
        }
        Status::Waiting => flow(tk, (rows_in(item), true), None, available),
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
    let opened = entry.is_some() && st.opened.as_ref() == Some(&key);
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
    let clock = entry.timezone.as_deref().map(|zone| {
        let label = tr("connections:inbox.zoneOf", &[("zone", zone)]);
        if st.done(item) || st.working() {
            let mut line = col()
                .key(format!("inbox-clock-{index}"))
                .min_w(0.)
                .gap(tk.r(0.25))
                .child(muted(tk, label));
            if st.done(item) && !st.working() && !st.runs.is_empty() && !entry.idle() {
                // Undo is for the whole drop. Never change other files as
                // a side effect of selecting a different time zone.
                line = line.child(muted(tk, t("connections:inbox.undoClock")));
            }
            return line;
        }
        if let Some(edit) = st.edit.as_ref().filter(|e| e.index == index && e.zone) {
            return field(app, tk, item, edit);
        }
        let anchor = format!("inbox-zone-{index}");
        let open = st.menu == Some(Menu::Zone(index));
        if open {
            zone_menu(app, tk, layer, item, &anchor);
        }
        row().child(
            pill(tk, anchor, &label, true)
                .menu_trigger(open, move |a: &mut App| toggle_menu(a, Menu::Zone(index))),
        )
    });
    let table = st.matched(item) && !item.can_repair;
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
        .children(clock)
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
        } else if held.other.is_some() {
            "connections:inbox.keepExisting"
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

/// A clean receipt has one next step. Keep that route available in the
/// menu while a question, retry or review takes precedence.
fn actions(app: &App, tk: &Tk, line: El, layer: &mut Vec<El>, transactions: Option<String>) -> El {
    let st = &app.wallets.imports.inbox;
    if st.working() {
        return line;
    }
    let open = st.menu == Some(Menu::Actions);
    if open {
        let mut entries = Vec::new();
        if let Some(to) = transactions {
            entries.push(MenuEntry::Item(
                MenuItem::new(t("connections:inbox.transactions"))
                    .icon(&I::ARROW_RIGHT)
                    .on_select(move |a| {
                        a.wallets.imports.inbox.menu = None;
                        a.navigate(&to);
                    }),
            ));
        }
        for (label, icon, folder) in [
            ("connections:inbox.add", &I::FILE_UP, false),
            ("connections:inbox.addFolder", &I::FOLDER_OPEN, true),
        ] {
            entries.push(MenuEntry::Item(
                MenuItem::new(t(label))
                    .icon(icon)
                    .on_select_tx(move |a, tx| {
                        a.wallets.imports.inbox.menu = None;
                        pick(a, tx, folder);
                    }),
            ));
        }
        if !st.runs.is_empty() || st.open() {
            entries.push(MenuEntry::Sep);
        }
        if !st.runs.is_empty() {
            entries.push(MenuEntry::Item(
                MenuItem::new(t("connections:inbox.undo"))
                    .icon(&I::ROTATE_CCW)
                    .on_select(|a| {
                        a.wallets.imports.inbox.menu = None;
                        batch::undo(a);
                    }),
            ));
        }
        if st.open() {
            entries.push(MenuEntry::Item(
                MenuItem::new(t("connections:inbox.clear"))
                    .icon(&I::X)
                    .on_select(|a| a.wallets.imports.inbox.clear_files()),
            ));
        }
        kit_menu::mount(
            tk,
            layer,
            "inbox-actions-list",
            "inbox-actions",
            Placement::BottomEnd,
            tk.r(0.25),
            tk.r(14.),
            entries,
            Rc::new(|a| a.wallets.imports.inbox.menu = None),
        );
    }
    line.child(
        button::icon_button(
            tk,
            "inbox-actions",
            Variant::Ghost,
            tk.r(2.),
            &I::ELLIPSIS,
            tk.r(1.),
            t("connections:inbox.moreActions"),
        )
        .menu_trigger(open, |a: &mut App| toggle_menu(a, Menu::Actions)),
    )
}

fn outcome(
    app: &App,
    tk: &Tk,
    layer: &mut Vec<El>,
    summary: &super::summary::Summary,
    receipt: Option<El>,
) -> El {
    let st = &app.wallets.imports.inbox;
    let line = row()
        .key("inbox-done")
        .w_full()
        .center_y()
        .flex_wrap()
        .gap(tk.r(0.625));
    if st.ticket.is_some() || st.picker.is_some() {
        return line.child(status(app, tk)).child(cancel(tk));
    }
    if importing(st) || st.undoing {
        let key = if st.undoing {
            "connections:inbox.undoing"
        } else {
            "connections:inbox.running"
        };
        return line.child(
            row()
                .key("inbox-running")
                .center_y()
                .gap(tk.r(0.625))
                .role("status")
                .child(crate::ui::loading(tk.r(1.), tk.muted_fg).a11y_hidden())
                .child(strong(tk, t(key))),
        );
    }
    let left = if st.planning.is_some() { 0 } else { st.left() };
    let total = st.total();
    let mut description = col()
        .min_w(0.)
        .shrink()
        .gap(tk.r(0.25))
        .role("status")
        .child(
            text(summary.title.clone())
                .font(tk.tlg(600.))
                .color(tk.fg)
                .wrap(),
        );
    if let Some(receipt) = receipt {
        description = description.child(receipt);
    } else if !summary.detail.is_empty() {
        description = description.child(muted(tk, summary.detail.clone()));
    }
    let mut line = line.child(description).child(row().grow(1.));
    let mut transactions = (total.imported > 0 && !st.working()).then(|| transaction_route(st));
    if left > 0 {
        let label = if st.stopped.is_empty() {
            "connections:inbox.import"
        } else {
            "connections:inbox.importAgain"
        };
        line = line.child(
            button(
                tk,
                "inbox-import",
                Variant::Default,
                Size::Sm,
                None,
                &t(label),
                !st.working(),
            )
            .on_press(batch::go),
        );
    } else if summary.questions + summary.failed + summary.held == 0
        && let Some(to) = transactions.take()
    {
        line = line.child(
            button_trailing(
                tk,
                "inbox-transactions",
                Variant::Outline,
                Size::Sm,
                None,
                &t("connections:inbox.transactions"),
                &I::ARROW_RIGHT,
                true,
            )
            .role("link")
            .on_press(move |a: &mut App| a.navigate(&to)),
        );
    }
    actions(app, tk, line, layer, transactions)
}

/// The way to what was imported: the one wallet's transactions, or all.
fn transaction_route(st: &State) -> String {
    let entries = st.results.values().flatten().filter(|e| !e.idle());
    let labels: std::collections::BTreeSet<_> = entries
        .map(|e| (!e.prices()).then_some(e.label.as_str()))
        .collect();
    match labels.first() {
        Some(Some(label)) if labels.len() == 1 => {
            let label = crate::wallets::detail::notices_enc(label);
            format!("/transactions?period=all&wallet={label}")
        }
        _ => "/transactions?period=all".to_owned(),
    }
}

fn more(app: &mut App) {
    let st = &mut app.wallets.imports.inbox;
    if st.shown.max(PAGE) < st.rows().len() {
        st.shown = st.shown.max(PAGE) + PAGE;
    }
}

fn files(app: &App, cx: &Cx<App>, tk: &Tk, layer: &mut Vec<El>, detail: &str) -> (Option<El>, El) {
    let st = &app.wallets.imports.inbox;
    let mut rows = st.rows();
    rows.retain(|i| st.question_from(i).is_none());
    let receipt = |item: &Item| match st.status(item) {
        Status::Done(_) => true,
        Status::Planned(entry) => entry.idle(),
        _ => false,
    };
    let quiet = st
        .preview
        .iter()
        .flat_map(|p| &p.files)
        .filter(|item| !item.candidate() && item.informational())
        .count();
    let completed = rows.iter().filter(|item| receipt(item)).count() + quiet;
    let single = (completed == 1)
        .then(|| rows.iter().copied().find(|item| receipt(item)))
        .flatten();
    let expanded = st.receipts
        || rows
            .iter()
            .any(|item| receipt(item) && st.opened.as_ref() == Some(&item.key()));
    if !expanded {
        rows.retain(|item| !receipt(item));
    }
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
    let disclosure = (completed > 0).then(|| {
        let single_key = single.map(Item::key);
        let mut label = single
            .and_then(|item| provider(app, item))
            .unwrap_or_else(|| tc("connections:inbox.count", completed, &[]));
        if !detail.is_empty() {
            label.push_str(" · ");
            label.push_str(detail);
        }
        let extra = st
            .results
            .values()
            .flatten()
            .flat_map(|e| &e.left_out)
            .map(|r| r.count)
            .sum::<usize>();
        if extra > 0 {
            label.push_str(&format!(
                " · {}",
                tc("connections:inbox.omitted", extra, &[])
            ));
        }
        let chevron = if expanded {
            &I::CHEVRON_UP
        } else {
            &I::CHEVRON_DOWN
        };
        row().child(
            row()
                .key("inbox-receipts")
                .role("button")
                .label(format!(
                    "{label} · {}",
                    tc("connections:inbox.receipts", completed, &[])
                ))
                .expanded(expanded)
                .focusable(true)
                .focus_highlight(tk.accent)
                .hover(tk.row_hover)
                .cursor(rune::Cursor::Pointer)
                .min_w(0.)
                .shrink()
                .min_h(tk.r(1.5))
                .center_y()
                .gap(tk.r(0.25))
                .child(muted(tk, label).min_w(0.).shrink())
                .child(ic(chevron, tk.r(0.875), tk.muted_fg).a11y_hidden())
                .on_press(move |a: &mut App| {
                    let st = &mut a.wallets.imports.inbox;
                    st.receipts = !expanded;
                    if expanded {
                        st.opened = None;
                        st.edit = None;
                        st.menu = None;
                    } else if st.opened.is_none() {
                        st.opened = single_key.clone();
                    }
                }),
        )
    });
    let block = col()
        .w_full()
        .gap(tk.r(0.5))
        .child(
            list.children((shown < rows.len()).then(|| crate::ui::more::end("inbox", shown, more))),
        )
        .children(expanded.then(|| foot(app, tk, true)).flatten());
    (disclosure, block)
}

/// Names shown for one reason before the rest is a number.
const NAMED: usize = 6;

/// Files that are no import, by name, a line for each reason.
fn aside(st: &State, preview: &Preview, quiet: bool) -> (Vec<String>, bool) {
    let mut reasons = std::collections::BTreeMap::<String, Vec<String>>::new();
    for item in preview
        .files
        .iter()
        .filter(|i| !i.candidate() && i.informational() == quiet)
    {
        let names = reasons.entry(refusal(st, item)).or_default();
        names.push(name(item));
    }
    let many = reasons.values().any(|names| names.len() > NAMED);
    let lines = reasons
        .into_iter()
        .map(|(reason, mut names)| {
            let more = names.len().saturating_sub(NAMED);
            if more > 0 && !st.all_named {
                names.truncate(NAMED);
                names.push(tc("connections:inbox.more", more, &[]));
            }
            format!("{} · {reason}", names.join(", "))
        })
        .collect();
    (lines, many)
}

fn foot(app: &App, tk: &Tk, quiet: bool) -> Option<El> {
    let st = &app.wallets.imports.inbox;
    let preview = st.preview.as_ref()?;
    let (lines, many) = aside(st, preview, quiet);
    (!lines.is_empty()).then(|| {
        col()
            .key(if quiet { "inbox-ignored" } else { "inbox-foot" })
            .w_full()
            .px(tk.r(0.625))
            .gap(tk.r(0.25))
            .children(lines.into_iter().map(|line| muted(tk, line)))
            .children((many && !st.all_named).then(|| {
                let label = t("connections:inbox.showAll");
                row().child(
                    button(
                        tk,
                        if quiet {
                            "inbox-ignored-names"
                        } else {
                            "inbox-names"
                        },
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
        let words = notice.key();
        let wallets = match notice {
            Notice::Changed(wallets) | Notice::Gone(wallets) => Some(wallets),
            _ => None,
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
        let action = if let Notice::Edited { transaction, .. } = notice {
            let id = transaction.clone();
            Some(
                button(
                    tk,
                    "inbox-inspect-edit",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("connections:detail.imports.inspectEdit"),
                    true,
                )
                .on_press(move |a: &mut App| crate::txdetail::open(a, &id, "details")),
            )
        } else {
            runs
        };
        out.push(alert(tk, "notice", tk.warn.text, words, action));
    }
    if let Some(failed) = &st.failed {
        let retry = (!failed.paths.is_empty() && !st.working()).then(|| {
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
        let review = button(
            tk,
            "inbox-review-journal",
            Variant::Outline,
            Size::Sm,
            None,
            &t("reports:readiness.openReview"),
            true,
        )
        .role("link")
        .on_press(|a: &mut App| a.navigate("/review"));
        out.push(alert(tk, "journal", tk.warn.text, words, Some(review)));
    }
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

/// The whole page accepts a drop, including the space outside this target.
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
    }
    col()
        .key("inbox-drop")
        .w_full()
        .min_h(tk.r(18.))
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
                .child(actions)
                .children(crate::settings::prices::offline_note(app, tk)),
        )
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
    let mut body = col()
        .key("inbox-body")
        .w_full()
        .gap(tk.r(0.75))
        .children(problems(app, tk));
    if !st.working() && !st.documents.is_empty() {
        let mut docs = row().w_full().flex_wrap().gap(tk.r(0.5));
        for (i, path) in st.documents.iter().enumerate() {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let token = Arc::downgrade(&st.documents);
            docs = docs.child(
                button(
                    tk,
                    format!("inbox-document-{i}"),
                    Variant::Outline,
                    Size::Sm,
                    Some(&I::FILE_TEXT),
                    name,
                    true,
                )
                .on_press(move |a: &mut App| {
                    let state = &a.wallets.imports.inbox;
                    if super::active(a)
                        && !state.working()
                        && state.preview.is_some()
                        && token.ptr_eq(&Arc::downgrade(&state.documents))
                    {
                        crate::reports::viewer::document::open(a, state.documents[i].clone(), None);
                    }
                }),
            );
        }
        body = body.child(docs);
    }
    let summary = st.summary();
    let overflow = review_overflow(app) && !app.review.rv.review_queue_empty(app);
    if st.rows().is_empty() && st.earlier.is_empty() && !overflow {
        let empty = st.preview.as_ref().is_some_and(|p| p.files.is_empty());
        return body
            .children(empty.then(|| muted(tk, t("connections:inbox.empty")).role("status")))
            .children((!empty && st.preview.is_some()).then(|| {
                col()
                    .w_full()
                    .gap(tk.r(0.5))
                    .child(
                        text(summary.title.clone())
                            .font(tk.tlg(600.))
                            .color(tk.fg)
                            .wrap()
                            .role("status"),
                    )
                    .children(foot(app, tk, false))
                    .children(foot(app, tk, true))
            }))
            .child(
                row()
                    .w_full()
                    .justify_center()
                    .pt(tk.r(6.))
                    .child(start(app, tk).max_w(tk.r(40.))),
            );
    }
    statement::dialog(app, tk, layer);
    let held = st.held();
    let show = !held.is_empty() && !importing(st) && !st.undoing;
    let reviewing = show && (st.reviewing || held.len() <= 3);
    let expand = (show && held.len() > 3).then(|| {
        row().child(
            button_trailing(
                tk,
                "inbox-review",
                Variant::Link,
                Size::Sm,
                None,
                &tc("connections:inbox.held", held.len(), &[]),
                if reviewing {
                    &I::CHEVRON_UP
                } else {
                    &I::CHEVRON_DOWN
                },
                true,
            )
            .px(0.)
            .expanded(reviewing)
            .on_press(|a: &mut App| a.wallets.imports.inbox.reviewing ^= true),
        )
    });
    let review = reviewing.then(|| {
        col()
            .key("inbox-reviewing")
            .w_full()
            .px(tk.r(0.625))
            .radius(tk.r(0.65))
            .fill(tk.card)
            .child(held_rows(app, tk, "all", held.into_iter()))
    });
    let mut attention = Vec::new();
    if summary.questions > 0 {
        attention.push(tc("connections:inbox.decide", summary.questions, &[]));
    }
    if summary.held > 0 {
        attention.push(tc("connections:inbox.pending", summary.held, &[]));
    }
    if summary.failed > 0 {
        attention.push(tc("connections:inbox.blocked", summary.failed, &[]));
    }
    let (receipt, rows) = files(app, cx, tk, layer, &summary.detail);
    body.child(outcome(app, tk, layer, &summary, receipt))
        .children((!st.working() && !attention.is_empty()).then(|| {
            let ink = if summary.failed > 0 {
                tk.destructive
            } else {
                tk.warn.text
            };
            row()
                .key("inbox-attention")
                .w_full()
                .center_y()
                .gap(tk.r(0.5))
                .role("status")
                .child(ic(&I::TRIANGLE_ALERT, tk.r(1.), ink).a11y_hidden())
                .child(strong(tk, attention.join(" · ")).min_w(0.).shrink().wrap())
        }))
        .children(expand)
        .children(review)
        .children(overflow.then(|| {
            row().child(
                button(
                    tk,
                    "inbox-overflow",
                    Variant::Link,
                    Size::Sm,
                    None,
                    &t("review:checks.moreImports"),
                    true,
                )
                .role("link")
                .on_press(|a: &mut App| a.navigate(crate::review::REVIEW_QUEUE)),
            )
        }))
        .child(rows)
        .children(foot(app, tk, false))
        .children(crate::settings::prices::import_status(app, tk))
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

/// The first-source page and Wallets & sources accept the same drop.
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

pub(crate) fn review_overflow(app: &App) -> bool {
    let st = &app.wallets.imports.inbox;
    st.earlier_overflow
        || st
            .results
            .values()
            .flatten()
            .any(|e| e.held > e.held_rows.len())
}

/// Review can answer the first three questions on the Smart Import receipt.
/// The full receipt and undo stay on the original page.
pub(crate) fn review_card(app: &App, tk: &Tk) -> Option<El> {
    let st = &app.wallets.imports.inbox;
    if app.route.path() != "/review" || app.locked || app.switching() || st.undoing {
        return None;
    }
    let rows = st.held();
    // The receipt lists at most 50 questions per file. Further rows may
    // already have been answered elsewhere, so link to the live queue.
    let more = review_overflow(app) && !app.review.rv.review_queue_empty(app);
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
    if !rows.is_empty() {
        // Use the receipt's own decisions here too. Keep large drops from
        // pushing every other review question off the first screen.
        card = card.child(held_rows(app, tk, "review", rows.iter().copied().take(3)));
    }
    if rows.len() > 3 {
        card = card.child(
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
