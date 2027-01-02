//! The page around the file's table: its name, where the rows go and the one import button.

use rune::{El, TextEdit, Tx, col, row, text, text_input};

use super::table::{mount, pill, toggle};
use super::{Menu, State, Target, st, stm};
use crate::app::App;
use crate::i18n::{has, t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{self, Size, Variant, button};
use crate::ui::ic;
use crate::ui::kit_menu::{Entry, Item};
use crate::ui::oneline::{Cut, revealed};
use crate::ui::popup::{Kind, trigger};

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

pub(crate) fn reason(code: &str) -> String {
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
    if s.overlap {
        page = page.child(overlap(tk));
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
    page = page.children(super::edit::view(app, tk));
    if s.plan["repair"].is_string() {
        if s.edit.is_some() {
            return page;
        }
        let key = if a.counts.ready > 0 {
            "connections:columns.rechecked"
        } else {
            "connections:columns.repairHelp"
        };
        return page.child(
            quiet(
                tk,
                tr(
                    key,
                    &[("row", &a.repair_row.unwrap_or_default().to_string())],
                ),
            )
            .wrap(),
        );
    }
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
    if !app.prefs.hide_sensitive()
        && matches!(s.source, Some(super::Source::File(_)))
        && crate::assistant::previewable(&s.name)
        && s.answer.is_some()
        && !super::busy(app)
    {
        head = head.child(
            crate::assistant::panel::icon_xs(
                tk,
                "columns-source-open",
                &I::FILE_TEXT,
                t("common:actions.open"),
            )
            .on_press(|a: &mut App| {
                let state = st(a);
                if a.route.path() == super::ROUTE
                    && state.scope == a.expected_scope()
                    && state.answer.is_some()
                    && !super::busy(a)
                    && let Some(super::Source::File(path)) = &state.source
                {
                    crate::reports::viewer::document::open(a, path.into(), None);
                }
            }),
        );
    }
    if !app.prefs.hide_shares() {
        head = head.children(sheet(tk, layer, s));
    }
    let line = row()
        .key("columns-header")
        .w_full()
        .flex_wrap()
        .center_y()
        .gap(tk.r(0.75))
        .min_h(tk.r(2.))
        .child(head.shrink())
        .child(row().grow(1.));
    let Some(a) = &s.answer else {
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
    if s.overlap {
        // The question has the button.
        if !s.plan["repair"].is_string() || s.target.is_some() {
            actions = actions.child(wallet(app, tk, layer, s));
        }
        return line.child(actions);
    }
    let busy = super::busy(app);
    let ready = a.counts.ready;
    let label = match (busy, ready) {
        (true, _) => t("connections:columns.importing"),
        (_, 0) => t("connections:columns.importNone"),
        _ => tc("connections:columns.import", ready, &[]),
    };
    // A change on its way keeps the button's look; the press waits for the answer.
    let enabled =
        a.blocked.is_none() && ready > 0 && !busy && s.edit.is_none() && s.asked.is_none();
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
    if s.plan["repair"].is_string() && s.target.is_none() && s.menu != Some(Menu::Wallet) {
        line.child(actions.child(go))
    } else {
        line.child(actions.child(wallet(app, tk, layer, s)).child(go))
    }
}

fn sheet(tk: &Tk, layer: &mut Vec<El>, s: &State) -> Option<El> {
    let file = &s.answer.as_ref()?.file;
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

/// Automatic matching unless the user chooses a destination.
fn wallet(app: &App, tk: &Tk, layer: &mut Vec<El>, s: &State) -> El {
    if let Some(edit) = &s.rename {
        return rename(tk, edit);
    }
    let anchor = "columns-wallet";
    let list = super::wallets(app);
    let target = s.target.as_ref();
    let new = matches!(target, Some(Target::New(_)));
    let name = super::new_name(app);
    let named = tr("connections:columns.newNamed", &[("name", &name)]);
    let auto = t("connections:columns.autoWallet");
    let label = match target {
        None => auto.clone(),
        Some(Target::New(_)) => named.clone(),
        Some(Target::Wallet(id)) => list
            .iter()
            .find(|w| w.0 == *id)
            .map_or_else(|| t("connections:columns.wallet"), |w| w.1.clone()),
    };
    let open = s.menu == Some(Menu::Wallet);
    if open {
        let mut entries = vec![
            Entry::Item(
                Item::new(auto)
                    .checked(target.is_none())
                    .on_select(|a: &mut App| {
                        let s = stm(a);
                        s.menu = None;
                        s.overlap = false;
                        s.target = None;
                    }),
            ),
            Entry::Item(
                Item::new(if new {
                    named
                } else {
                    t("connections:columns.newWallet")
                })
                .checked(new)
                .on_select(move |a: &mut App| {
                    let s = stm(a);
                    s.menu = None;
                    s.overlap = false;
                    if !new {
                        s.target = Some(Target::New(None));
                    }
                }),
            ),
        ];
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
                            .checked(target == Some(&Target::Wallet(id.clone())))
                            .on_select(move |a: &mut App| {
                                let s = stm(a);
                                s.menu = None;
                                s.overlap = false;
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
    if super::busy(app) {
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

/// The book has some of these rows, read another way. Nothing is stored before the answer.
fn overlap(tk: &Tk) -> El {
    row()
        .key("columns-overlap")
        .w_full()
        .flex_wrap()
        .center_y()
        .gap(tk.r(0.625))
        .role("alert")
        .child(
            text(t("connections:columns.overlap"))
                .font(tk.tsm(500.))
                .color(tk.fg)
                .wrap()
                .shrink(),
        )
        .child(
            button(
                tk,
                "columns-others",
                Variant::Default,
                Size::Sm,
                None,
                &t("connections:columns.others"),
                true,
            )
            .on_press(|a: &mut App| super::send(a, true)),
        )
}
