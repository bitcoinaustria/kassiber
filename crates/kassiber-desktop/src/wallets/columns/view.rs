//! The page around the file's table: its name, where the rows go, the one import button, and what
//! an import did.

use rune::{El, TextEdit, Tx, col, row, text, text_input};

use super::model::LeftOut;
use super::table::{mount, pill, toggle};
use super::{Menu, Receipt, State, Target, st, stm};
use crate::app::App;
use crate::i18n::{has, t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{self, Size, Variant, button};
use crate::ui::ic;
use crate::ui::kit_menu::{Entry, Item};
use crate::ui::oneline::{Cut, revealed};
use crate::ui::popup::{Kind, trigger};
use crate::ui::table as tb;

const FIELD: &str = "columns-rename-field";

pub(super) fn quiet(tk: &Tk, s: impl Into<String>) -> El {
    text(s.into()).font(tk.tsm(400.)).color(tk.muted_fg)
}

pub(super) fn heading(tk: &Tk, key: &str) -> El {
    text(t(key))
        .font(tk.tsm(500.))
        .color(tk.muted_fg)
        .role("heading")
}

pub(super) fn reason(code: &str) -> String {
    let key = format!("connections:columns.reason.{code}");
    t(if has(&key) {
        &key
    } else {
        "connections:columns.reason.other"
    })
}

pub fn view(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let s = st(app);
    let mut page = col()
        .key("columns-page")
        .w_full()
        .padding(tk.page_pad())
        .gap(tk.section_gap())
        .fill(tk.background)
        .child(header(app, tk, layer));
    if app.prefs.hide_shares() {
        return page.child(quiet(tk, t("connections:columns.hidden")).wrap());
    }
    if let Some(error) = &s.error {
        page = page.child(
            row()
                .key("columns-error")
                .w_full()
                .center_y()
                .gap(tk.r(0.625))
                .role("alert")
                .child(ic(&I::TRIANGLE_ALERT, tk.r(1.), tk.destructive).a11y_hidden())
                .child(
                    text(error.clone())
                        .font(tk.tsm(400.))
                        .color(tk.fg)
                        .wrap()
                        .w(0.)
                        .grow(1.),
                ),
        );
    }
    if let Some((refusal, ..)) = &s.refused {
        page = page.child(crate::wallets::reimport::refusal_view(
            app,
            tk,
            "columns-refusal",
            refusal,
            false,
            s.applying.is_some(),
            super::resolve,
        ));
    }
    if let Some(receipt) = &s.receipt {
        return page.child(result(tk, receipt));
    }
    let Some(a) = &s.answer else {
        if s.error.is_none() {
            page = page.child(
                row()
                    .key("columns-reading")
                    .w_full()
                    .py(tk.r(4.))
                    .justify_center()
                    .role("status")
                    .label(t("connections:columns.reading"))
                    .children(
                        super::slow(app).then(|| crate::ui::loading(tk.r(1.25), tk.muted_fg)),
                    ),
            );
        }
        return page;
    };
    page = page.child(if super::folded(s) {
        remembered(tk)
    } else {
        super::table::view(app, tk, layer, a)
    });
    page.children(super::questions::view(app, tk, layer))
        .child(super::booked::view(app, tk, a))
}

fn header(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let s = st(app);
    let back = button::icon_button(
        tk,
        "columns-back",
        Variant::Ghost,
        tk.r(2.),
        &I::ARROW_LEFT,
        tk.r(1.),
        t("connections:columns.back"),
    )
    .on_press(|a: &mut App| a.navigate("/imports"));
    let title = if app.prefs.hide_shares() || s.name.is_empty() {
        text(t("connections:columns.title"))
    } else {
        revealed(s.name.clone(), Cut::Middle)
    };
    let mut head = row().min_w(0.).center_y().gap(tk.r(0.5)).child(back).child(
        title
            .font(tk.tlg(600.))
            .color(tk.fg)
            .role("heading")
            .min_w(0.)
            .shrink(),
    );
    head = head.children(sheet(tk, layer, s));
    let line = row()
        .key("columns-header")
        .w_full()
        .flex_wrap()
        .center_y()
        .gap(tk.r(0.75))
        .min_h(tk.r(2.))
        .child(head.shrink())
        .child(row().grow(1.));
    let Some(a) = s.answer.as_ref().filter(|_| s.receipt.is_none()) else {
        return line;
    };
    if app.prefs.hide_shares() {
        return line;
    }
    let mut status = vec![];
    if a.counts.waiting() > 0 {
        status.push(tc("connections:columns.open", a.counts.waiting(), &[]));
    }
    if a.counts.skipped > 0 {
        status.push(tc("connections:columns.left", a.counts.skipped, &[]));
    }
    let mut actions = row().center_y().gap(tk.r(0.75)).min_w(0.);
    if !status.is_empty() {
        actions = actions.child(
            quiet(tk, status.join(" · "))
                .key("columns-open")
                .single_line()
                .role("status"),
        );
    }
    let busy = s.applying.is_some();
    let ready = a.counts.ready;
    let label = match (busy, ready) {
        (true, _) => t("connections:columns.importing"),
        (_, 0) => t("connections:columns.importNone"),
        _ => tc("connections:columns.import", ready, &[]),
    };
    // A change on its way keeps the button's look; the press waits for the answer.
    let enabled = a.blocked.is_none() && ready > 0 && !busy;
    let mut go = button::button_busy(
        tk,
        "columns-import",
        Variant::Default,
        Size::Sm,
        busy || super::slow(app),
        None,
        &label,
        enabled,
    );
    if enabled {
        go = go.on_press(super::import);
    }
    line.child(actions.child(wallet(app, tk, layer, s)).child(go))
}

fn sheet(tk: &Tk, layer: &mut Vec<El>, s: &State) -> Option<El> {
    let file = &s.answer.as_ref().filter(|_| s.receipt.is_none())?.file;
    if file.sheets.len() < 2 {
        return None;
    }
    let anchor = "columns-sheet";
    let at = file.sheet.map_or(0, |n| n.saturating_sub(1));
    let now = file.sheets.get(at).cloned().unwrap_or_default();
    let open = s.menu == Some(Menu::Sheet);
    if open {
        let entries = file.sheets.iter().enumerate().map(|(i, name)| {
            Entry::Item(
                Item::new(name.clone())
                    .revealed(Cut::End)
                    .checked(i == at)
                    .on_select(move |a: &mut App| {
                        // Another sheet has its own columns: nothing of the plan carries over.
                        stm(a).settled.clear();
                        super::change(a, serde_json::json!({"sheet": i + 1}));
                    }),
            )
        });
        mount(tk, layer, anchor, entries.collect());
    }
    let label = tr("connections:columns.sheet", &[("sheet", &now)]);
    let b = pill(tk, anchor.into(), None, &now, true).label(label);
    Some(trigger(b, Kind::Menu, open, |a: &mut App| {
        toggle(a, Menu::Sheet)
    }))
}

/// Where the rows go: a new wallet named after the file, or one the book has.
fn wallet(app: &App, tk: &Tk, layer: &mut Vec<El>, s: &State) -> El {
    if let Some(edit) = &s.rename {
        return rename(tk, edit);
    }
    let anchor = "columns-wallet";
    let list = super::wallets(app);
    let target = super::target(app);
    let new = matches!(target, Target::New(_));
    let name = super::new_name(app);
    let named = tr("connections:columns.newNamed", &[("name", &name)]);
    let label = match &target {
        Target::New(_) => named.clone(),
        Target::Wallet(id) => list
            .iter()
            .find(|w| w.0 == *id)
            .map_or_else(|| t("connections:columns.wallet"), |w| w.1.clone()),
    };
    let open = s.menu == Some(Menu::Wallet);
    if open {
        let mut entries = vec![Entry::Item(
            Item::new(if new {
                named
            } else {
                t("connections:columns.newWallet")
            })
            .checked(new)
            .on_select(move |a: &mut App| {
                let s = stm(a);
                s.menu = None;
                if !new {
                    s.target = Some(Target::New(None));
                }
            }),
        )];
        if new {
            entries.push(Entry::Item(
                Item::new(t("connections:columns.rename")).on_select_tx(
                    move |a: &mut App, tx: &mut Tx| {
                        let s = stm(a);
                        s.menu = None;
                        s.rename = Some(TextEdit::new(&name));
                        tx.focus(FIELD, true);
                    },
                ),
            ));
        }
        // Wallets fed by files first: a table seldom belongs to one that syncs by itself.
        for files in [true, false] {
            let group: Vec<Entry> = list
                .iter()
                .filter(|w| w.2 == files)
                .map(|(id, label, _)| {
                    let to = id.clone();
                    Entry::Item(
                        Item::new(label.clone())
                            .revealed(Cut::Middle)
                            .checked(target == Target::Wallet(id.clone()))
                            .on_select(move |a: &mut App| {
                                let s = stm(a);
                                s.menu = None;
                                s.target = Some(Target::Wallet(to.clone()));
                            }),
                    )
                })
                .collect();
            if !group.is_empty() {
                entries.push(Entry::Sep);
                entries.extend(group);
            }
        }
        mount(tk, layer, anchor, entries);
    }
    let aria = tr("connections:columns.into", &[("wallet", &label)]);
    let b = pill(tk, anchor.into(), new.then_some(&I::PLUS), &label, true)
        .max_w(tk.r(16.))
        .label(aria);
    if s.applying.is_some() {
        return b.disabled(true).opacity(0.5);
    }
    trigger(b, Kind::Menu, open, |a: &mut App| toggle(a, Menu::Wallet))
}

fn rename(tk: &Tk, edit: &TextEdit) -> El {
    row()
        .key("columns-rename")
        .h(tk.r(1.75))
        .w(tk.r(14.))
        .center_y()
        .radius(tk.r(0.375))
        .border(1., tk.input)
        .child(
            text_input(edit, tk.txs(500.))
                .key(FIELD)
                .single_line()
                .px(tk.r(0.5))
                .grow(1.)
                .min_w(0.)
                .caret(tk.fg, tk.primary.alpha(0.3))
                .label(t("connections:columns.rename"))
                .on_edit(|a: &mut App| stm(a).rename.get_or_insert_default())
                .on_submit(|a: &mut App, tx: &mut Tx| {
                    super::commit_rename(a);
                    tx.focus("columns-wallet".to_owned(), true);
                })
                .on_focus_change(|a: &mut App, inside: bool, _: &mut Tx| {
                    if !inside {
                        super::commit_rename(a);
                    }
                }),
        )
}

/// The remembered matching, in one line.
fn remembered(tk: &Tk) -> El {
    row()
        .key("columns-remembered")
        .center_y()
        .gap(tk.r(0.625))
        .child(ic(&I::CIRCLE_CHECK, tk.r(1.), tk.muted_fg).a11y_hidden())
        .child(
            text(t("connections:columns.remembered"))
                .font(tk.tsm(400.))
                .color(tk.fg),
        )
        .child(
            button(
                tk,
                "columns-show",
                Variant::Outline,
                Size::Xs,
                None,
                &t("connections:columns.show"),
                true,
            )
            .on_press(|a: &mut App| stm(a).show_table = Some(true)),
        )
}

fn result(tk: &Tk, receipt: &Receipt) -> El {
    let wallet = receipt.label.clone();
    let done = row()
        .key("columns-result")
        .w_full()
        .flex_wrap()
        .center_y()
        .gap(tk.r(0.625))
        .role("status")
        .child(ic(&I::CIRCLE_CHECK, tk.r(1.125), tk.good.text).a11y_hidden())
        .child(
            text(tr(
                "connections:columns.done",
                &[
                    ("wallet", &receipt.label),
                    ("counts", &receipt.counts.text()),
                ],
            ))
            .font(tk.tsm(500.).features("'tnum' 1"))
            .color(tk.fg)
            .wrap()
            .shrink(),
        )
        .child(row().grow(1.))
        .child(
            button::button_trailing(
                tk,
                "columns-transactions",
                Variant::Default,
                Size::Sm,
                None,
                &t("connections:columns.transactions"),
                &I::ARROW_RIGHT,
                true,
            )
            .role("link")
            .on_press(move |a: &mut App| {
                a.navigate(&format!(
                    "/transactions?wallet={}",
                    crate::transactions::encode(&wallet)
                ))
            }),
        );
    let mut out = col()
        .key("columns-done")
        .w_full()
        .gap(tk.r(1.5))
        .child(done);
    if !receipt.left_out.is_empty() {
        out = out.child(left_out(tk, &receipt.left_out));
    }
    out
}

fn left_out(tk: &Tk, rows: &[LeftOut]) -> El {
    let mut list = col().w_full().role("list");
    for (i, r) in rows.iter().enumerate() {
        list = list.child(
            tb::tr(tk, i + 1 == rows.len())
                .key(format!("columns-left-{i}"))
                .min_h(tk.r(2.5))
                .gap(tk.r(1.))
                .role("listitem")
                .child(
                    text(reason(&r.reason))
                        .font(tk.tsm(400.))
                        .color(tk.fg)
                        .wrap()
                        .grow(1.)
                        .w(0.),
                )
                .child(quiet(tk, tc("connections:columns.rows", r.count, &[])).single_line()),
        );
    }
    col()
        .key("columns-left")
        .w_full()
        .gap(tk.r(0.25))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(heading(tk, "connections:columns.leftOut"))
                .child(
                    button(
                        tk,
                        "columns-again",
                        Variant::Link,
                        Size::Xs,
                        None,
                        &t("connections:columns.again"),
                        true,
                    )
                    .on_press(super::again),
                ),
        )
        .child(list)
}
