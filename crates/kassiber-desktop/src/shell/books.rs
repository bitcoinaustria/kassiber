//! Sidebar book switcher. Books grouped by book set from
//! `ui.profiles.snapshot`, filtered by the search field, switched with `ui.profiles.switch`.
//! Book-set (project) switching uses `ui.projects.select`.

use rune::{Color, El, Key, KeyEvent, Tx, col, el, row, text};
use rune_kit::{Placement, TextInput};
use serde_json::{Value, json};

use super::Popup;
use crate::app::{App, Reply, ToastTone};
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::ic;

/// Put the three most recently opened sets first, then sort by public name.
pub(crate) fn ordered_sets(projects: &[Value]) -> Vec<&Value> {
    let mut sets: Vec<_> = projects.iter().collect();
    sets.sort_by_cached_key(|p| p["name"].as_str().unwrap_or_default().to_lowercase());
    let mut recent: Vec<_> = sets
        .iter()
        .copied()
        .filter(|p| p["last_opened_at"].as_str().is_some_and(|s| !s.is_empty()))
        .collect();
    recent.sort_by_key(|p| std::cmp::Reverse(p["last_opened_at"].as_str()));
    recent.truncate(3);
    sets.retain(|p| !recent.iter().any(|r| std::ptr::eq(*p, *r)));
    recent.extend(sets);
    recent
}

fn other_sets(app: &App) -> Vec<&Value> {
    let Some(sets) = app
        .read("ui.projects.list")
        .and_then(|v| v["projects"].as_array())
    else {
        return vec![];
    };
    let q = app.shell.books_filter.text.trim().to_lowercase();
    ordered_sets(sets)
        .into_iter()
        .filter(|p| {
            !crate::onboarding::current_project(p, app.daemon.data_root())
                && p["id"].is_string()
                && p["name"]
                    .as_str()
                    .is_some_and(|name| name.to_lowercase().contains(&q))
        })
        .collect()
}

/// A lock replaces the bottom right corner of an encrypted folder.
pub(crate) fn folder(encrypted: bool) -> &'static rune::Icon {
    static LOCKED: rune::Icon = rune::Icon {
        name: "kassiber-folder-lock",
        view: 24.,
        body: r##"<path d="M9 20H4a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h4l3 3h9a2 2 0 0 1 2 2v1M15 15v-2a2.5 2.5 0 0 1 5 0v2M14 15h7a1 1 0 0 1 1 1v5H13v-5a1 1 0 0 1 1-1z" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"##,
    };
    if encrypted { &LOCKED } else { &I::FOLDER }
}

#[derive(Clone, Debug)]
pub struct BookRow {
    pub workspace_id: String,
    pub workspace: String,
    pub currency: String,
    pub profile_id: String,
    pub name: String,
    pub wallets: usize,
    pub policy: String,
    pub active: bool,
    pub pinned: bool,
}

pub(crate) fn pin_mark(tk: &Tk) -> El {
    ic(&I::PIN, tk.r(0.75), tk.muted_fg)
        .role("img")
        .label(t("onboarding:books.row.pinned"))
}

pub fn rows(app: &App) -> Vec<BookRow> {
    let Some(p) = app.read("ui.profiles.snapshot") else {
        return vec![];
    };
    let active = p["activeProfileId"].as_str().unwrap_or_default();
    let q = app.shell.books_filter.text.trim().to_lowercase();
    let mut out = Vec::new();
    for ws in p["workspaces"].as_array().into_iter().flatten() {
        let start = out.len();
        let wname = ws["name"].as_str().unwrap_or_default().to_owned();
        for prof in ws["profiles"].as_array().into_iter().flatten() {
            let name = prof["name"].as_str().unwrap_or_default().to_owned();
            if !q.is_empty()
                && !name.to_lowercase().contains(&q)
                && !wname.to_lowercase().contains(&q)
            {
                continue;
            }
            let id = prof["id"].as_str().unwrap_or_default().to_owned();
            out.push(BookRow {
                workspace_id: ws["id"].as_str().unwrap_or_default().to_owned(),
                workspace: wname.clone(),
                currency: ws["currency"].as_str().unwrap_or_default().to_owned(),
                active: id == active,
                pinned: crate::persist::book_pinned(app, &id),
                profile_id: id,
                name,
                wallets: prof["wallets"].as_u64().unwrap_or(0) as usize,
                policy: prof["taxPolicy"].as_str().unwrap_or_default().to_owned(),
            });
        }
        out[start..].sort_by_key(|row| !row.pinned);
    }
    out
}

pub fn switch_to(app: &mut App, profile_id: &str, active: bool) {
    if active {
        app.shell.popup = None;
        return;
    }
    app.shell.books_error = None;
    app.shell.switching_profile = Some(profile_id.to_owned());
    app.send(
        "ui.profiles.switch",
        json!({"profile_id": profile_id}),
        "shell.switch_profile",
    );
}

pub fn on_switched(app: &mut App, r: &Reply) {
    app.shell.switching_profile = None;
    if r.error.is_some() {
        app.shell.books_error = Some(t("chrome:bookSwitcher.switchError"));
        return;
    }
    // Another book: `App::deliver` starts a new session once every screen heard the answer.
    app.shell.popup = None;
}

/// Switches the book set (project container). The project list comes from the account's
/// default state root, so this can open a real book: only ever from an explicit pick.
pub fn select_project(app: &mut App, id: &str) {
    app.shell.popup = None;
    // Another book set is never opened by the demo's daemon: the demo ends first.
    if app.demo.active.is_some() {
        crate::demo::leave_then(app, crate::demo::Then::SelectProject(id.to_owned()));
        return;
    }
    app.send(
        "ui.projects.select",
        json!({"project_id": id}),
        "shell.select_project",
    );
}

pub fn on_project_selected(app: &mut App, r: &Reply) {
    match &r.error {
        Some(e) => app.toast(
            ToastTone::Error,
            &t("chrome:projects.switchFailedTitle"),
            Some(format!("{} {e}", t("chrome:projects.switchFailedBody"))),
            Some("project"),
        ),
        None => {
            app.begin_book_session();
            app.navigate("/overview");
        }
    }
}

fn book_label(app: &App) -> String {
    app.snapshot()
        .and_then(|s| s.book_label())
        .unwrap_or_else(|| t("chrome:shell.booksFallback"))
}

fn initials(name: &str) -> String {
    let s: String = name
        .split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(2)
        .collect();
    s.to_uppercase()
}

fn on_list_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    // Escape closes the popover (the field would otherwise keep it), focus back on the switcher.
    if ev.key == Key::Escape {
        s.shell.popup = None;
        return true;
    }
    if !matches!(
        ev.key,
        Key::Up | Key::Down | Key::Home | Key::End | Key::Enter
    ) {
        return false;
    }
    let books = rows(s);
    let sets: Vec<_> = other_sets(s)
        .into_iter()
        .map(|p| p["id"].as_str().unwrap().to_owned())
        .collect();
    let n = books.len() + sets.len();
    if n == 0 {
        return false;
    }
    match ev.key {
        Key::Down => s.shell.books_sel = (s.shell.books_sel + 1) % n,
        Key::Up => s.shell.books_sel = (s.shell.books_sel + n - 1) % n,
        Key::Home => s.shell.books_sel = 0,
        Key::End => s.shell.books_sel = n - 1,
        Key::Enter => {
            let i = s.shell.books_sel.min(n - 1);
            if i >= books.len() {
                select_project(s, &sets[i - books.len()]);
                return true;
            }
            let b = &books[i];
            switch_to(s, &b.profile_id, b.active);
            return true;
        }
        _ => return false,
    }
    if let Some(b) = books.get(s.shell.books_sel) {
        tx.scroll_into_view(format!("sh-book-{}", b.profile_id));
    } else {
        tx.scroll_into_view(format!(
            "sh-project-{}",
            sets[s.shell.books_sel - books.len()]
        ));
    }
    true
}

pub(super) fn switch_label(app: &App) -> String {
    let book = book_label(app);
    let spoken = if app.demo.active.is_some() {
        format!("{book}, {}", t("chrome:demo.region"))
    } else {
        book
    };
    tr("chrome:shell.switchBooksLabel", &[("book", &spoken)])
}

pub(crate) fn toggle(s: &mut App, tx: &mut Tx) {
    if s.read("ui.profiles.snapshot").is_none() {
        s.send("ui.profiles.snapshot", Value::Null, "app.profiles");
    }
    s.shell.toggle(Popup::Books);
    if s.shell.popup == Some(Popup::Books) {
        tx.focus("sh-books-input", tx.by_keys());
    }
}

pub(super) fn mount(app: &App, tk: &Tk, layer: &mut Vec<El>, folded: bool) {
    super::mount_popup_at(
        tk,
        layer,
        "sh-books",
        "sh-book-crumb",
        if folded {
            Placement::RightStart
        } else {
            Placement::TopStart
        },
        popover(app, tk),
        false,
        6.,
    );
}

fn popover(app: &App, tk: &Tk) -> El {
    let input = TextInput::new(&app.shell.books_filter)
        .placeholder(t("chrome:bookSwitcher.searchPlaceholder"))
        .label(t("chrome:bookSwitcher.title"))
        .on_edit(|s: &mut App| &mut s.shell.books_filter)
        .on_change(|s: &mut App, tx: &mut Tx| {
            s.shell.books_sel = 0;
            tx.scroll_to_instant("sh-books-list", 0., 0.);
        })
        .on_key(on_list_key);
    let input = crate::ui::search_input(tk, input).key("sh-books-input");
    let list = rows(app);
    let sets = other_sets(app);
    let cursor = app
        .shell
        .books_sel
        .min((list.len() + sets.len()).saturating_sub(1));
    let mut body = col()
        .key("sh-books-list")
        .w_full()
        .max_h((super::window_h(app) - tk.r(17.)).clamp(tk.r(5.), tk.r(20.)))
        .padding(super::menu_pad(tk))
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
    if app.read("ui.profiles.snapshot").is_none() {
        body = body.child(note(tk, &t("chrome:bookSwitcher.loading")));
    } else if list.is_empty() && sets.is_empty() {
        body = body.child(note(
            tk,
            &t(if app.shell.books_filter.text.is_empty() {
                "chrome:bookSwitcher.empty"
            } else {
                "chrome:bookSwitcher.noMatches"
            }),
        ));
    }
    let mut last_ws = String::new();
    for (i, b) in list.iter().enumerate() {
        if b.workspace_id != last_ws {
            last_ws = b.workspace_id.clone();
            let ws = b.workspace_id.clone();
            body = body.child(
                // `flex h-7 items-center gap-2 pr-1 pl-2 text-xs font-medium text-muted-foreground`
                row()
                    .key(format!("sh-ws-{}", b.workspace_id))
                    .w_full()
                    .h(tk.r(1.75))
                    .pl(tk.r(0.5))
                    .pr(tk.r(0.25))
                    .gap(tk.r(0.5))
                    .center_y()
                    .child(
                        text(b.workspace.clone())
                            .font(tk.txs(500.0))
                            .color(tk.muted_fg)
                            .truncate_middle(),
                    )
                    .child(
                        text(b.currency.clone())
                            .font(tk.txs(500.0))
                            .color(tk.muted_fg.alpha(0.7))
                            .grow(1.0),
                    )
                    .child(
                        row()
                            .key(format!("sh-ws-eye-{}", b.workspace_id))
                            .size(tk.r(1.5), tk.r(1.5))
                            .center()
                            .radius(tk.r(0.25))
                            .hover(tk.accent)
                            .role("link")
                            .label(t("chrome:bookSwitcher.bookSetOverview"))
                            .help(t("chrome:bookSwitcher.bookSetOverview"))
                            .on_press(move |s: &mut App| {
                                s.shell.popup = None;
                                s.navigate(&format!("/books/{ws}/birds-eye"));
                            })
                            .child(ic(&I::EYE, tk.r(0.875), tk.muted_fg)),
                    ),
            );
        }
        let selected = i == cursor;
        let pending = app.shell.switching_profile.as_deref() == Some(b.profile_id.as_str());
        let (id, active) = (b.profile_id.clone(), b.active);
        let wallets = tc("chrome:bookSwitcher.wallets", b.wallets, &[]);
        // `flex items-center gap-2.5 rounded-sm px-2 py-1.5 text-sm`; the option's name is its
        // text content (initials, name, detail), as the web has no aria-label on it.
        let detail = format!("{wallets} · {}", b.policy);
        let mut r = row()
            .key(format!("sh-book-{}", b.profile_id))
            .w_full()
            .px(tk.r(0.5))
            .py(tk.r(0.375))
            .gap(tk.r(0.625))
            .center_y()
            .radius(tk.r(0.25))
            .fill(if selected {
                tk.accent
            } else {
                Color::TRANSPARENT
            })
            .role("option")
            .checked(active)
            .label(format!("{} {} {detail}", initials(&b.name), b.name))
            .on_press(move |s: &mut App| switch_to(s, &id, active))
            .on_hover(move |s: &mut App| s.shell.books_sel = i)
            .child(
                row()
                    .size(tk.r(1.75), tk.r(1.75))
                    .center()
                    .radius(tk.r(0.375))
                    .fill(if active { tk.primary } else { tk.muted })
                    .child(
                        text(initials(&b.name))
                            .font(tk.txs(500.0))
                            .color(if active { tk.primary_fg } else { tk.muted_fg }),
                    ),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(
                        text(b.name.clone())
                            .font(tk.tsm(500.0))
                            .color(tk.fg)
                            .truncate_middle(),
                    )
                    .child(
                        text(detail)
                            .font(tk.txs(400.0))
                            .color(tk.muted_fg)
                            .truncate(),
                    ),
            );
        if b.pinned {
            r = r.child(pin_mark(tk));
        }
        if pending {
            r = r.child(crate::ui::loading(tk.r(1.0), tk.muted_fg));
        } else if active {
            r = r.child(ic(&I::CHECK, tk.r(1.0), tk.fg));
        }
        body = body.child(r);
    }
    // Profiles belong to the open book set. Keep switching sets available
    // from the same surface, including when a set has no profiles.
    if !sets.is_empty() {
        body = body
            .child(super::menu_sep(tk))
            .child(note(tk, &t("chrome:projects.menuLabel")));
        for (i, p) in sets.iter().enumerate() {
            let i = i + list.len();
            let id = p["id"].as_str().unwrap().to_owned();
            let item = super::menu_row_spaced(
                tk,
                format!("sh-project-{id}"),
                folder(p["encrypted"] == true),
                p["name"].as_str().unwrap(),
                None,
            )
            .role("button")
            .focusable(true)
            .fill(if i == cursor {
                tk.accent
            } else {
                Color::TRANSPARENT
            })
            .on_hover(move |s: &mut App| s.shell.books_sel = i)
            .on_press(move |s: &mut App| select_project(s, &id));
            body = body.child(item);
        }
    }
    let mut out = col()
        .w(tk.r(20.0))
        .role("dialog")
        .label(t("chrome:bookSwitcher.title"))
        .child(col().w_full().padding(super::menu_pad(tk)).child(input))
        .child(el().h(1.0).w_full().fill(tk.border))
        .child(body);
    if let Some(e) = &app.shell.books_error {
        out = out.child(
            row().w_full().px(tk.r(0.75)).py(tk.r(0.375)).child(
                text(e.clone())
                    .font(tk.txs(400.0))
                    .color(tk.alert.text)
                    .wrap_anywhere(),
            ),
        );
    }
    // `border-t p-1`, then the link row `gap-2 rounded-sm px-2 py-1.5 text-sm`.
    out.child(el().h(1.0).w_full().fill(tk.border)).child(
        col()
            .w_full()
            .padding(super::menu_pad(tk))
            .children(crate::demo::switcher_rows(app, tk))
            .child(
                row()
                    .key("sh-books-manage")
                    .w_full()
                    .px(tk.r(0.5))
                    .py(tk.r(0.375))
                    .gap(tk.r(0.5))
                    .center_y()
                    .radius(tk.r(0.25))
                    .hover(tk.accent)
                    .role("link")
                    .label(t("chrome:bookSwitcher.manageBooks"))
                    .on_press(|s: &mut App| {
                        s.shell.popup = None;
                        s.navigate("/books");
                    })
                    .child(ic(&I::SETTINGS_2, tk.r(1.0), tk.muted_fg))
                    .child(
                        text(t("chrome:bookSwitcher.manageBooks"))
                            .font(tk.tsm(400.0))
                            .color(tk.fg),
                    ),
            ),
    )
}

fn note(tk: &Tk, s: &str) -> El {
    row()
        .w_full()
        .px(tk.r(0.5))
        .py(tk.r(1.0))
        .justify_center()
        .child(text(s.to_owned()).font(tk.tsm(400.0)).color(tk.muted_fg))
}
