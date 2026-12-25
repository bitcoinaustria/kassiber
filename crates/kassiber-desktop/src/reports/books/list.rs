//! Managed database sets and the books in the open set. Workspaces group books inside it.

use rune::{El, col, el, row, text};
use rune_kit::{Placement, TextInput};
use serde_json::json;

use super::kit::{self, badge_secondary, preview_badge};
use super::model::{self, Profile, Workspace};
use super::{dialogs, error_text};
use crate::app::{App, Reply};
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::txdetail::widgets::{Size, Variant, button, form_kit, icon_button, spinner};
use crate::ui::{ic, surface};

/// `openBook`: switch at once and land on its Overview (nothing for the open book, or while a
/// switch runs).
pub fn open_book(app: &mut App, profile_id: &str) {
    let active = app
        .read("ui.profiles.snapshot")
        .and_then(|p| p["activeProfileId"].as_str())
        .unwrap_or_default()
        .to_owned();
    if profile_id == active || app.reports.books.pending_open.is_some() {
        return;
    }
    app.reports.books.switch_error = None;
    if app
        .send(
            "ui.profiles.switch",
            json!({"profile_id": profile_id}),
            "reports.books.switch",
        )
        .is_some()
    {
        app.reports.books.pending_open = Some(profile_id.to_owned());
    }
}

pub fn on_switched(app: &mut App, r: &Reply) {
    let opened = app.reports.books.pending_open.take();
    if r.error.is_none() {
        // Its journals are the shell's to report now (the overview's own signal).
        if let Some(id) = opened {
            app.reports.books.stale.remove(&id);
        }
    }
    if r.error.is_some() {
        app.reports.books.switch_error =
            Some(error_text(r, "onboarding:books.switch.errorGeneric"));
        return;
    }
    // Another book: its Overview (`App::deliver` then starts a new session).
    app.navigate("/overview");
}

/// The page frame (`screenShellClassName`) on the app's spacing scale: the page inset, the
/// section gap between blocks.
pub fn page(tk: &Tk) -> El {
    col()
        .key("books-page")
        .w_full()
        .padding(tk.page_pad())
        .gap(tk.section_gap())
        .fill(tk.background)
}

/// `ScreenSkeleton`: header bars, a metric strip and a list card, in muted blocks.
pub fn skeleton(app: &App, tk: &Tk, metrics: usize, title_w: f32) -> El {
    let bar = |w: f32, h: f32| el().w(w).h(h).radius(tk.r(0.375)).fill(tk.muted);
    let wide = app.shell.window_w >= 1280.0 || app.shell.window_w == 0.0;
    let mut strip = row().w_full();
    for i in 0..metrics {
        strip = strip.child(
            col()
                .grow(1.0)
                .padding(tk.r(1.0))
                .gap(tk.r(0.5))
                .border_sides(
                    [
                        0.0,
                        if i + 1 < metrics && wide { 1.0 } else { 0.0 },
                        0.0,
                        0.0,
                    ],
                    tk.border,
                )
                .child(bar(tk.r(6.0), tk.r(0.75)))
                .child(bar(tk.r(5.0), tk.r(1.5)))
                .child(bar(tk.r(8.0), tk.r(0.75))),
        );
    }
    let mut list = col().w_full();
    for _ in 0..8 {
        list = list.child(
            row()
                .w_full()
                .px(tk.r(1.0))
                .py(tk.r(0.75))
                .gap(tk.r(0.75))
                .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
                .child(
                    col()
                        .grow(1.0)
                        .gap(tk.r(0.5))
                        .child(bar(tk.r(11.0), tk.r(1.0)))
                        .child(bar(tk.r(16.0), tk.r(0.75))),
                )
                .child(
                    col()
                        .items_end()
                        .gap(tk.r(0.5))
                        .child(bar(tk.r(5.0), tk.r(1.0)))
                        .child(bar(tk.r(3.5), tk.r(0.75))),
                ),
        );
    }
    page(tk)
        .busy(true)
        .label(t("common:state.loading"))
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    col()
                        .gap(tk.r(0.5))
                        .child(bar(tk.r(7.0), tk.r(0.75)))
                        .child(bar(title_w, tk.r(1.25))),
                )
                .child(
                    row()
                        .gap(tk.r(0.75))
                        .child(bar(tk.r(6.0), tk.r(2.0)))
                        .child(bar(tk.r(7.0), tk.r(2.0))),
                ),
        )
        .child(
            surface(tk)
                .w_full()
                .clip_rounded(tk.card_radius())
                .child(strip),
        )
        .child(
            surface(tk)
                .w_full()
                .clip_rounded(tk.card_radius())
                .child(
                    col()
                        .w_full()
                        .px(tk.r(1.0))
                        .py(tk.r(0.75))
                        .gap(tk.r(0.5))
                        .child(bar(tk.r(9.0), tk.r(1.0)))
                        .child(bar(tk.r(14.0), tk.r(0.75))),
                )
                .child(list),
        )
}

pub(super) fn active_set(app: &App) -> Option<&serde_json::Value> {
    let mut entries = app.read("ui.projects.list")?["projects"]
        .as_array()?
        .iter()
        .filter(|p| crate::onboarding::current_project(p, app.daemon.data_root()));
    let set = entries.next()?;
    entries.next().is_none().then_some(set)
}

fn set_heading(app: &App, tk: &Tk, layer: &mut Vec<El>, name: String, editable: bool) -> El {
    let heading = text(name.clone())
        .font(tk.tlg(600.))
        .color(tk.fg)
        .truncate()
        .shrink();
    if !editable {
        return heading.role("heading");
    }
    let key = "books-set-name";
    let action = t("onboarding:books.renameSet.title");
    let open = app.reports.books.popup.as_deref() == Some("set");
    if open {
        let item = kit::menu_item(tk, "books-set-rename", &I::PENCIL, &action)
            .on_press(dialogs::request_rename_set);
        kit::dropdown(
            tk,
            layer,
            key,
            tk.r(14.),
            Placement::BottomStart,
            vec![(item, "books-set-rename".to_owned(), action.clone())],
        );
    }
    row()
        .key(key)
        .role("button")
        .label(format!("{name} · {action}"))
        .help(t("onboarding:books.renameSet.hint"))
        .focusable(true)
        .expanded(open)
        .radius(tk.r(0.375))
        .hover(tk.row_hover)
        .focus_highlight(tk.accent)
        .py(tk.r(0.25))
        .shrink()
        .child(heading)
        .on_secondary_press(|a: &mut App, _: rune::PointerPress, _: &mut rune::Tx| {
            a.reports.books.popup = Some("set".into())
        })
        .on_double_press(|a: &mut App, _: &mut rune::Tx| dialogs::request_rename_set(a))
        .on_press(|a: &mut App, tx: &mut rune::Tx| {
            if tx.by_keys() {
                dialogs::request_rename_set(a);
            }
        })
}

pub fn view(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let Some(raw) = app.read("ui.profiles.snapshot") else {
        return skeleton(app, tk, 3, tk.r(7.0));
    };
    let p = model::parse(raw);
    let b = &app.reports.books;
    let mut out = page(tk);
    if let Some(e) = &b.switch_error {
        out = out.child(
            row()
                .w_full()
                .px(tk.r(1.0))
                .py(tk.r(0.75))
                .radius(tk.r(0.5))
                .border(1.0, tk.destructive.alpha(0.3))
                .fill(tk.destructive.alpha(0.1))
                .role("alert")
                .child(
                    text(e.clone())
                        .font(tk.tsm(400.0))
                        .color(tk.destructive)
                        .wrap()
                        .w_full(),
                ),
        );
    }
    let managed = !app.onboarding.seed_explicit && app.demo.active.is_none();
    let projects = app
        .read("ui.projects.list")
        .and_then(|v| v["projects"].as_array())
        .filter(|_| managed)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let selected =
        |p: &serde_json::Value| crate::onboarding::current_project(p, app.daemon.data_root());
    let current = managed.then(|| active_set(app)).flatten();
    let name = current
        .and_then(|p| p["name"].as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| t("onboarding:books.sets.local"));
    let needle = b.query.text.trim().to_lowercase();
    let mut content = col()
        .w_full()
        .max_w(tk.r(54.))
        .gap(tk.r(1.))
        .pt(tk.r(0.625));
    let mut top = row().w_full().center_y().gap(tk.r(0.75));
    if p.profile_count() + projects.len().saturating_sub(1) >= 5 || !b.query.text.is_empty() {
        let label = t("onboarding:books.filter.placeholder");
        let mut field = TextInput::new(&b.query)
            .placeholder(label.clone())
            .label(label)
            .leading_icon(&I::SEARCH)
            .height(tk.r(2.125))
            .text_style(tk.tsm(400.));
        if !b.query.text.is_empty() {
            field = field.clear_button();
        }
        let input = field
            .on_edit(|a: &mut App| &mut a.reports.books.query)
            .build(&form_kit(tk))
            .key("books-filter")
            .w_full();
        top = top.child(col().grow(1.).min_w(0.).child(
            crate::txdetail::widgets::field(tk, input).help(t("onboarding:books.searchScope")),
        ));
    } else {
        top = top.child(
            text(t("onboarding:books.sets.title"))
                .font(tk.txl(600.))
                .color(tk.fg)
                .grow(1.)
                .role("heading"),
        );
    }
    if managed {
        top = top.child(
            button(
                tk,
                "books-new-set",
                Variant::Outline,
                Size::Sm,
                Some(&I::FOLDER_PLUS),
                &t("onboarding:books.newBookSet"),
                true,
            )
            .help(t("onboarding:books.sets.hint"))
            .on_press(crate::onboarding::begin_new_set),
        );
    }
    content = content.child(top);
    let query = if name.to_lowercase().contains(&needle) {
        ""
    } else {
        &needle
    };
    let mut groups = col()
        .w_full()
        .pl(tk.r(0.875))
        .gap(tk.r(0.75))
        .border_sides([0., 0., 0., 2.], tk.chart_btc.alpha(0.4));
    let mut matched = query.is_empty();
    for w in &p.workspaces {
        let mut books = model::matching_books(w, query);
        books.sort_by_cached_key(|p| !crate::persist::book_pinned(app, &p.id));
        if books.is_empty() && !query.is_empty() && !w.name.to_lowercase().contains(query) {
            continue;
        }
        matched = true;
        groups = groups.child(workspace_section(
            app,
            tk,
            &p.active_profile,
            w,
            layer,
            p.workspaces.len() > 1,
            &books,
        ));
    }
    if matched {
        let hint = t(if app.encrypted {
            "onboarding:books.sets.encrypted"
        } else {
            "onboarding:books.sets.plain"
        });
        let header = row()
            .w_full()
            .gap(tk.r(0.75))
            .center_y()
            .child(
                row()
                    .size(tk.r(2.5), tk.r(2.5))
                    .center()
                    .radius(tk.r(0.625))
                    .fill(tk.chart_btc.alpha(0.12))
                    .help(hint.clone())
                    .role("img")
                    .label(hint)
                    .child(ic(
                        if app.encrypted {
                            crate::shell::books::folder(true)
                        } else {
                            &I::FOLDER_OPEN
                        },
                        tk.r(1.5),
                        if tk.dark { tk.chart_btc } else { tk.warn.text },
                    )),
            )
            .child(set_heading(app, tk, layer, name, current.is_some()));
        content = content.child(
            surface(tk)
                .w_full()
                .padding(tk.r(1.))
                .gap(tk.r(0.625))
                .child(header)
                .child(groups),
        );
    }
    let mut rest = col().w_full();
    let mut others = false;
    for project in crate::shell::books::ordered_sets(projects)
        .into_iter()
        .filter(|p| !selected(p))
    {
        let (Some(id), Some(label), Some(encrypted)) = (
            project["id"].as_str(),
            project["name"].as_str(),
            project["encrypted"].as_bool(),
        ) else {
            continue;
        };
        if !label.to_lowercase().contains(&needle) {
            continue;
        }
        others = true;
        let id = id.to_owned();
        let state = t(if encrypted {
            "onboarding:import.encrypted"
        } else {
            "onboarding:import.plaintext"
        });
        rest = rest.child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.75))
                .px(tk.r(1.))
                .py(tk.r(1.))
                .border_sides([0., 0., 1., 0.], tk.border)
                .key(format!("books-project-{id}"))
                .role("button")
                .label(format!("{label} · {state}"))
                .help(state)
                .focusable(true)
                .hover(tk.row_hover)
                .focus_highlight(tk.accent)
                .on_press(move |a: &mut App| crate::shell::books::select_project(a, &id))
                .child(ic(
                    crate::shell::books::folder(encrypted),
                    tk.r(1.25),
                    tk.muted_fg,
                ))
                .child(
                    text(label.to_owned())
                        .font(tk.tsm(500.))
                        .color(tk.fg)
                        .grow(1.)
                        .min_w(0.)
                        .truncate(),
                )
                .child(ic(&I::CHEVRON_RIGHT, tk.r(0.875), tk.muted_fg)),
        );
    }
    if others {
        content = content.child(rest);
    }
    if !matched && !others {
        content = content.child(
            text(t("onboarding:books.filter.noMatches"))
                .font(tk.tsm(400.))
                .color(tk.muted_fg)
                .wrap()
                .w_full(),
        );
    }
    if !managed {
        content = content.child(
            text(t("onboarding:books.sets.fixed"))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap()
                .w_full(),
        );
    }
    dialogs::mount(app, tk, &p, layer);
    out.items_center().child(content)
}

fn set_meta(w: &Workspace) -> String {
    let mut out = crate::i18n::tc("onboarding:import.bookCount", w.profiles.len(), &[]);
    if !w.created.is_empty() {
        out = format!(
            "{out} · {}",
            tr("onboarding:books.meta.since", &[("date", &w.created)])
        );
    }
    out
}

/// One group inside this database. Keep its overview and management actions available.
fn workspace_heading(
    app: &App,
    tk: &Tk,
    active: &str,
    w: &Workspace,
    layer: &mut Vec<El>,
    grouped: bool,
) -> El {
    let menu_key = format!("books-ws-actions-{}", w.id);
    let ws_id = w.id.clone();
    let actions_label = tr("onboarding:books.workspace.actions", &[("name", &w.name)]);
    let more = icon_button(
        tk,
        menu_key.clone(),
        Variant::Ghost,
        tk.r(2.0),
        &I::ELLIPSIS,
        tk.r(1.0),
        actions_label.clone(),
    );
    let ws_open = app.reports.books.popup.as_deref() == Some(&format!("ws:{}", w.id));
    let more = crate::ui::popup::trigger(
        more,
        crate::ui::popup::Kind::Menu,
        ws_open,
        move |a: &mut App| {
            let k = format!("ws:{ws_id}");
            a.reports.books.popup = if a.reports.books.popup.as_deref() == Some(k.as_str()) {
                None
            } else {
                Some(k)
            };
        },
    );
    if ws_open {
        let bw = w.clone();
        let mut items = vec![(
            kit::menu_item(
                tk,
                "books-ws-rename",
                &I::PENCIL,
                &t("onboarding:books.workspace.rename"),
            )
            .on_press(move |s: &mut App| dialogs::request_rename_workspace(s, &bw)),
            "books-ws-rename".to_owned(),
            t("onboarding:books.workspace.rename"),
        )];
        let group = t("onboarding:books.sets.group");
        items.push((
            kit::menu_item(tk, "books-ws-create", &I::PLUS, &group).on_press(|a: &mut App| {
                a.reports.books.popup = None;
                dialogs::request_create_workspace(a);
            }),
            "books-ws-create".to_owned(),
            group,
        ));
        // Deleting a group retains the typed confirmation in Settings.
        if w.profiles.iter().any(|p| p.id == active) {
            items.push((
                kit::menu_item(
                    tk,
                    "books-ws-delete",
                    &I::TRASH_2,
                    &t("settings:deleteBooks.title"),
                )
                .on_press(|s: &mut App| {
                    s.reports.books.popup = None;
                    if crate::settings::open_index(s, crate::settings::DATA) {
                        crate::settings::dialogs::open_delete_books(s);
                    }
                }),
                "books-ws-delete".to_owned(),
                t("settings:deleteBooks.title"),
            ));
        }
        kit::dropdown(
            tk,
            layer,
            &menu_key,
            tk.r(12.0),
            Placement::BottomEnd,
            items,
        );
    }
    let id = w.id.clone();
    row()
        .hover_group()
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .py(tk.r(0.5))
        .border_sides([0., 0., 1., 0.], tk.border)
        .child(
            row()
                .key(format!("birds-eye-{}", w.id))
                .grow(1.)
                .min_w(0.)
                .role("link")
                .focusable(true)
                .label(format!(
                    "{} · {}",
                    w.name,
                    t("onboarding:books.workspace.overview")
                ))
                .hover_group()
                .center_y()
                .gap(tk.r(0.5))
                .on_press(move |a: &mut App| a.navigate(&format!("/books/{id}/birds-eye")))
                .child(
                    text(if grouped {
                        format!("{} · {}", w.name, set_meta(w))
                    } else {
                        set_meta(w)
                    })
                    .font(tk.tsm(500.))
                    .color(tk.muted_fg)
                    .group_opacity(1., 0.7)
                    .truncate()
                    .shrink(),
                )
                .child(ic(&I::CHEVRON_RIGHT, tk.r(0.875), tk.muted_fg)),
        )
        .child(context_action(more, ws_open))
}

fn workspace_section(
    app: &App,
    tk: &Tk,
    active: &str,
    w: &Workspace,
    layer: &mut Vec<El>,
    grouped: bool,
    books: &[&Profile],
) -> El {
    let header = workspace_heading(app, tk, active, w, layer, grouped);
    let mut card = col()
        .w_full()
        .role("group")
        .label(w.name.clone())
        .child(header);
    if w.profiles.is_empty() {
        card = card.child(
            row().w_full().px(tk.r(1.25)).py(tk.r(1.0)).child(
                text(t("onboarding:books.workspace.empty"))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg),
            ),
        );
    } else {
        let pending = app.reports.books.pending_open.clone();
        let mut list = col()
            .key(format!("books-list-{}", w.id))
            .w_full()
            .role("list")
            .label(tr("onboarding:books.table.label", &[("name", &w.name)]));
        let n = books.len();
        for (i, p) in books.iter().enumerate() {
            list = list.child(book_row(
                app,
                tk,
                layer,
                p,
                p.id == active,
                pending.as_deref() == Some(p.id.as_str()),
                pending.is_some(),
                w,
                i + 1 == n,
            ));
        }
        card = card.child(list);
    }
    let group = w.clone();
    card.child(
        row().w_full().pt(tk.r(0.375)).child(
            button(
                tk,
                format!("books-new-in-{}", w.id),
                Variant::Ghost,
                Size::Sm,
                Some(&I::PLUS),
                &t("onboarding:books.sets.add"),
                true,
            )
            .on_press(move |s: &mut App| dialogs::request_create_profile(s, &group, None)),
        ),
    )
}

/// Reserve space so a row doesn't shift when the pointer or keyboard focus enters it.
/// Keep the trigger visible while focus is in the popup.
fn context_action(trigger: El, open: bool) -> El {
    let slot = row().child(trigger);
    if open {
        slot
    } else {
        slot.group_opacity(0., 1.)
    }
}

/// What a book needs, in a few words: only when there is something to do (signal, not
/// reassurance). The open book from the shell's overview; another book when a change applied
/// here left its journals waiting.
fn book_status(app: &App, p: &Profile, active: bool) -> Option<(crate::ui::table::Tone, String)> {
    use crate::ui::table::Tone;
    if active {
        let s = app.snapshot()?;
        if s.needs_journals() {
            return Some((Tone::Warning, t("onboarding:books.status.reprocess")));
        }
        let q = s.quarantines().max(0.0) as usize;
        if q > 0 {
            return Some((Tone::Warning, tc("onboarding:books.status.review", q, &[])));
        }
        return None;
    }
    app.reports
        .books
        .stale
        .contains(&p.id)
        .then(|| (Tone::Warning, t("onboarding:books.status.reprocessOnOpen")))
}

/// "Tax year from 1 July" (and its zone when that isn't the country's), only for a book whose
/// tax year isn't its country's default.
fn calendar_note(app: &App, p: &Profile) -> Option<String> {
    let s = app.reports.books.cache.get(&p.id)?;
    if s.calendar_is_default {
        return None;
    }
    let mut out = tr(
        "onboarding:books.table.taxYearFrom",
        &[("start", &model::start_label(&s.tax_year_start))],
    );
    if s.timezone != s.timezone_default {
        out = format!("{out} · {}", s.timezone);
    }
    Some(out)
}

/// One book: who it is ("Austria · EUR · Moving average (Austrian) · 13 wallets"), what it
/// needs (only when something waits), and its "⋯". A primary click opens another book.
/// A secondary click opens the same actions as "⋯", including on the current book.
#[allow(clippy::too_many_arguments)]
fn book_row(
    app: &App,
    tk: &Tk,
    layer: &mut Vec<El>,
    p: &Profile,
    active: bool,
    pending: bool,
    locked: bool,
    w: &Workspace,
    last: bool,
) -> El {
    let (tile_bg, tile_fg) = if active {
        (
            tk.chart_btc.alpha(0.12),
            if tk.dark { tk.chart_btc } else { tk.fg },
        )
    } else {
        (tk.muted, tk.muted_fg)
    };
    let mut name_line = row().min_w(0.0).gap(tk.r(0.5)).center_y().child(
        text(p.name.clone())
            .font(tk.tsm(500.0))
            .color(tk.fg)
            .truncate()
            .shrink(),
    );
    if crate::persist::book_pinned(app, &p.id) {
        name_line = name_line.child(crate::shell::books::pin_mark(tk));
    }
    if active {
        name_line = name_line.child(badge_secondary(
            tk,
            &t("onboarding:books.profileCard.currentLabel"),
            None,
        ));
    }
    if p.preview {
        name_line = name_line.child(preview_badge(tk));
    }
    let mut facts = vec![model::region_label(p.country())];
    if !p.fiat_currency.is_empty() {
        facts.push(p.fiat_currency.clone());
    }
    if let Some(m) = p.gains_algorithm.as_deref() {
        facts.push(model::method_label(m));
    }
    // The pool scope only where it isn't the whole book (the common case says nothing).
    if let Some(scope) = p.pool_scope.as_deref().filter(|s| *s != "global") {
        facts.push(model::pool_scope_label(scope));
    }
    if let Some(n) = calendar_note(app, p) {
        facts.push(n);
    }
    if let Ok(count) = p.wallets.trim().parse::<usize>() {
        facts.push(tc("chrome:bookSwitcher.wallets", count, &[]));
    }
    let who = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(tk.r(0.125))
        .child(name_line)
        .child(
            text(facts.join(" · "))
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .truncate(),
        );
    let lead = row()
        .size(tk.r(2.25), tk.r(2.25))
        .center()
        .radius(tk.r(0.5))
        .fill(tile_bg)
        .a11y_hidden()
        .child(
            text(model::initials(&p.name))
                .font(tk.txs(600.0))
                .color(tile_fg),
        );
    let mut r = row()
        .key(format!("books-row-{}", p.id))
        .hover_group()
        .w_full()
        .px(tk.r(0.625))
        .py(tk.r(0.75))
        .gap(tk.r(0.75))
        .center_y()
        .role("listitem")
        .child(lead)
        .child(who);
    if !last {
        r = r.border_sides([0.0, 0.0, 1.0, 0.0], tk.border);
    }
    if let Some((tone, label)) = book_status(app, p, active) {
        r = r.child(crate::ui::table::chip(tk, tone, None, label).role("status"));
    }
    if pending {
        r = r.child(spinner(tk, tk.r(0.875)));
    }
    if active {
        r = r.fill(tk.muted.alpha(0.4));
    } else {
        let id = p.id.clone();
        r = r
            .role("button")
            .label(tr(
                "onboarding:books.profileCard.switchTo",
                &[("name", &p.name)],
            ))
            .focusable(!locked)
            .disabled(locked)
            .hover(tk.muted.alpha(0.4))
            .focus_highlight(tk.accent)
            .on_press(move |a: &mut App| open_book(a, &id));
    }
    let pop = format!("book:{}", p.id);
    if !locked {
        let target = pop.clone();
        r = r.on_secondary_press(
            move |a: &mut App, pos: rune::PointerPress, tx: &mut rune::Tx| {
                crate::ui::popup::note_open(tx.by_keys());
                a.reports.books.book_menu_at = Some((pos.x, pos.y));
                a.reports.books.popup = Some(target.clone());
            },
        );
    }
    r.child(row_menu(app, tk, layer, p, w, pop))
}

fn row_menu(
    app: &App,
    tk: &Tk,
    layer: &mut Vec<El>,
    p: &Profile,
    w: &Workspace,
    pop: String,
) -> El {
    let menu_key = format!("books-row-actions-{}", p.id);
    let is_open = app.reports.books.popup.as_deref() == Some(pop.as_str());
    let label = tr("onboarding:books.row.actions", &[("name", &p.name)]);
    let more = icon_button(
        tk,
        menu_key.clone(),
        Variant::Ghost,
        tk.r(1.75),
        &I::ELLIPSIS,
        tk.r(0.875),
        label.clone(),
    );
    let more = crate::ui::popup::trigger(
        more,
        crate::ui::popup::Kind::Menu,
        is_open,
        move |a: &mut App| {
            a.reports.books.book_menu_at = None;
            a.reports.books.popup = if a.reports.books.popup.as_deref() == Some(pop.as_str()) {
                None
            } else {
                Some(pop.clone())
            };
        },
    );
    if is_open {
        let (ws1, p1, ws2, p2) = (w.clone(), p.clone(), w.clone(), p.clone());
        let pinned = crate::persist::book_pinned(app, &p.id);
        let pin_label = t(if pinned {
            "onboarding:books.row.unpin"
        } else {
            "onboarding:books.row.pin"
        });
        let pin_key = format!("books-row-pin-{}", p.id);
        let pin_id = p.id.clone();
        let rename_label = t("onboarding:books.row.rename");
        let rename_key = format!("books-row-rename-{}", p.id);
        let rename_id = p.id.clone();
        let settings_label = t("onboarding:books.row.settings");
        let copy_label = t("onboarding:books.row.copy");
        let mut items = vec![
            (
                kit::menu_item(tk, &pin_key, &I::PIN, &pin_label).on_press(move |a: &mut App| {
                    kit::close_popup(a);
                    crate::persist::set_book_pinned(a, &pin_id, !pinned);
                }),
                pin_key,
                pin_label,
            ),
            (
                kit::menu_item(tk, &rename_key, &I::PENCIL, &rename_label)
                    .on_press(move |a: &mut App| dialogs::request_rename_book(a, &rename_id)),
                rename_key,
                rename_label,
            ),
            (
                kit::menu_item(
                    tk,
                    &format!("books-row-settings-{}", p.id),
                    &I::SETTINGS_2,
                    &settings_label,
                )
                .on_press(move |s: &mut App| dialogs::request_book_settings(s, &ws1, &p1)),
                format!("books-row-settings-{}", p.id),
                settings_label,
            ),
            (
                kit::menu_item(
                    tk,
                    &format!("books-row-copy-{}", p.id),
                    &I::COPY,
                    &copy_label,
                )
                .on_press(move |s: &mut App| dialogs::request_create_profile(s, &ws2, Some(&p2))),
                format!("books-row-copy-{}", p.id),
                copy_label,
            ),
        ];
        if !app.onboarding.seed_explicit
            && app.demo.active.is_none()
            && let Some(data) = app.read("ui.profiles.snapshot")
            && data["activeProfileId"] == p.id
            && model::parse(data).profile_count() > 1
        {
            let label = t("onboarding:books.move.action");
            let id = p.id.clone();
            items.push((
                kit::menu_item(tk, "books-row-move", &I::FOLDER_PLUS, &label)
                    .on_press(move |a: &mut App| super::separate::request(a, &id)),
                "books-row-move".to_owned(),
                label,
            ));
        }
        if !app.onboarding.seed_explicit
            && app.demo.active.is_none()
            && let Some(data) = app.read("ui.profiles.snapshot")
            && model::parse(data).profile_count() > 1
        {
            let label = t("onboarding:books.delete.action");
            let key = format!("books-row-delete-{}", p.id);
            let (id, name) = (p.id.clone(), p.name.clone());
            items.push((
                kit::menu_item(tk, &key, &I::TRASH_2, &label)
                    .on_press(move |a: &mut App| super::delete::request(a, &id, &name)),
                key,
                label,
            ));
        }
        let (anchor, placement) = if let Some((x, y)) = app.reports.books.book_menu_at {
            let key = "books-row-context";
            layer.push(el().key(key).absolute(x, y).size(1., 1.).label(label));
            (key, Placement::BottomStart)
        } else {
            (menu_key.as_str(), Placement::BottomEnd)
        };
        kit::dropdown(tk, layer, anchor, tk.r(17.0), placement, items);
    }
    context_action(more, is_open)
}

#[cfg(all(test, feature = "tooling"))]
#[test]
fn right_click_targets_the_book_without_switching() {
    use crate::app::tests::{answer, inject, quiet_app};

    let size = (1100., 800.);
    let mut spec = rune::AppSpec::new("books", size, quiet_app, |app, _| {
        let mut layer = vec![];
        let body = view(app, &app.tk(), &mut layer);
        rune_kit::root(body, layer)
    });
    spec.on_key = Some(super::on_key);
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    rt.update(|a, _| {
        let id = inject(a, "ui.profiles.snapshot", "app.profiles");
        answer(
            a,
            &id,
            "ui.profiles.snapshot",
            json!({
                "activeProfileId":"a", "activeWorkspaceId":"w",
                "workspaces":[{"id":"w","name":"Group","profiles":[
                    {"id":"a","name":"Current"}, {"id":"b","name":"Other"}
                ]}]
            }),
        );
        a.pump();
    });
    for (book, can_move) in [("b", false), ("a", true)] {
        rt.frame(0.25);
        let (x, y) = rt.find(&format!("books-row-{book}")).unwrap();
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(1. / 60.);
        rt.frame(0.25);
        assert!(rt.state.reports.books.pending_open.is_none());
        assert!(rt.find(&format!("books-row-settings-{book}")).is_some());
        assert!(rt.find(&format!("books-row-copy-{book}")).is_some());
        assert!(rt.find(&format!("books-row-pin-{book}")).is_some());
        assert!(rt.find(&format!("books-row-rename-{book}")).is_some());
        assert_eq!(rt.find("books-row-move").is_some(), can_move);
        rt.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: Default::default(),
        });
        rt.frame(1. / 60.);
        assert!(rt.state.reports.books.popup.is_none());
    }
    let choose = |rt: &mut rune::Runtime<App>, key: &str| {
        rt.frame(0.25);
        let (x, y) = rt.find("books-row-b").unwrap();
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(1. / 60.);
        rt.frame(0.25);
        let (x, y) = rt.find(key).unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.25);
    };
    for pinned in [true, false] {
        choose(&mut rt, "books-row-pin-b");
        let current = rt.find("books-row-a").unwrap().1;
        let other = rt.find("books-row-b").unwrap().1;
        assert_eq!(other < current, pinned);
        let rows = crate::shell::books::rows(&rt.state);
        assert_eq!(rows[0].profile_id == "b", pinned);
        assert!(rt.state.reports.books.pending_open.is_none());
    }
    choose(&mut rt, "books-row-rename-b");
    let app = &mut rt.state;
    assert_eq!(app.reports.books.name.text, "Other");
    app.sent.clear();
    app.reports.books.name.text = "  ".into();
    dialogs::submit(app);
    assert!(app.reports.books.error.is_some() && app.sent.is_empty());
    app.reports.books.name.text = "  Renamed  ".into();
    dialogs::submit(app);
    assert_eq!(
        app.sent,
        [(
            "ui.profiles.rename".into(),
            json!({"profile_id":"b","label":"Renamed"})
        )]
    );
}
