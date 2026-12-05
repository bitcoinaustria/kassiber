//! The composer's model picker (ProviderModelPicker.tsx, ModelPickerContent.tsx,
//! ModelPickerSidebar.tsx, ModelListRow.tsx, ComposerModelTraits.tsx, ProviderGlyph.tsx): a
//! quiet trigger in the composer toolbar, a provider rail with Favorites, ranked search across
//! every provider, the model list, the reasoning column, and a footer with speed and the
//! permission mode.
//!
//! Privacy: opening, hovering, searching and switching providers read only what the daemon
//! already has (`ai.providers.list`, and `cached_only` listings of providers that were checked
//! before). **Check models** (discovery, one provider) and acknowledging an off-device provider
//! run only from the user's press, through `checks.rs`.

pub mod brands;
pub mod data;
pub mod strings;
pub mod view;

use std::collections::HashMap;

use rune::{Cx, El, Key, KeyEvent, TextEdit, Tx};
use serde_json::json;

use crate::app::{App, Load, Reply};
use crate::assistant::model::{Provider, RowId};
use crate::theme::Tk;
use data::{ModelRow, Snapshot};

pub use view::provider_glyph;

/// The rail's selection: the Favorites list or one provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum View {
    Favorites,
    Provider(String),
}

impl View {
    pub fn key(&self) -> String {
        match self {
            View::Favorites => "favorites".into(),
            View::Provider(p) => format!("provider:{p}"),
        }
    }
}

/// Where keyboard focus goes next inside the open picker (applied by remounting the target
/// with `autofocus`, keyed by `focus_gen`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Focus {
    #[default]
    Search,
    Effort,
    Rail,
}

#[derive(Default)]
pub struct State {
    /// Which composer's picker is open: `"page"` or `"panel"`.
    pub open: Option<&'static str>,
    /// The rail's view; `None` until resolved (the selection's provider, else the default).
    pub view: Option<View>,
    pub query: TextEdit,
    /// The highlighted row's model key; `None` falls back to the selection, then the first row.
    pub highlight: Option<String>,
    /// The highlight was last moved with the arrow keys (only then ArrowRight picks it).
    pub keyboard_highlight: bool,
    /// List models that cannot run the assistant too.
    pub show_all: bool,
    /// `assistantModelFavorites`, in starring order.
    pub favorites: Vec<(String, String)>,
    /// The footer's permission-mode menu.
    pub perm_open: bool,
    /// Why a pick was refused (an off-device provider needs an acknowledgement this build won't
    /// give).
    pub footer_error: Option<String>,
    pub focus: Focus,
    pub focus_gen: u32,
    /// Cached-only listings by provider (`ai.list_models` with `cached_only`), each with the
    /// endpoint it was read for.
    pub listings: HashMap<String, Snapshot>,
    /// Cached listing reads in flight: each one's ticket (a book reset drops them with their
    /// answers), provider and the endpoint it was sent for.
    pub reads: Vec<(crate::app::Ticket, String, String)>,
    /// The restore reads were sent for this provider list.
    pub restored: bool,
}

/// The providers the picker offers: enabled ones, one row per CLI locator.
pub fn providers(app: &App) -> Vec<Provider> {
    let Some(all) = app.assistant.providers.ready() else {
        return vec![];
    };
    let preferred = app
        .assistant
        .selection
        .as_ref()
        .map(|(p, _)| p.clone())
        .or_else(|| all.iter().find(|p| p.is_default).map(|p| p.name.clone()));
    // Built-ins the user never set up (`set_up: false`, the settings' "N more providers") stay
    // out of the picker; the current selection stays so a chat never loses its model.
    let enabled: Vec<&Provider> = all
        .iter()
        .filter(|p| {
            p.enabled
                && (p.raw["set_up"].as_bool() != Some(false)
                    || preferred.as_deref() == Some(p.name.as_str()))
        })
        .collect();
    data::dedupe(&enabled, preferred.as_deref())
}

/// What the last check of `p` left: the cached listing, or a ready runtime check's models
/// (the newer one wins, as `useRestoreProviderModelChecks` decides).
pub fn snapshot(app: &App, p: &Provider) -> Option<Snapshot> {
    // Results belong to the endpoint that was checked, not to the row's name.
    let listing = app
        .assistant
        .picker
        .listings
        .get(&p.name)
        .filter(|s| s.is_for(&p.base_url))
        .cloned();
    let runtime = app
        .assistant
        .runtime
        .iter()
        .find(|(n, v)| *n == p.name && data::stamped_for(v, &p.base_url))
        .and_then(|(_, v)| {
            let checked = v["checked_at"].as_str()?.to_owned();
            let st = v["providers"].as_array().and_then(|a| a.first());
            let models = st
                .filter(|s| s["state"] == "ready")
                .map(|s| ModelRow::parse_list(&s["models"]))
                .unwrap_or_default();
            Some(Snapshot {
                models,
                stale: v["stale"].as_bool().unwrap_or(false),
                error: v["error"]["message"].as_str().map(str::to_owned),
                checked_at: Some(checked),
                endpoint: Some(p.base_url.clone()),
            })
        });
    match (listing, runtime) {
        (Some(l), Some(r)) => Some(if r.checked_at >= l.checked_at { r } else { l }),
        (l, r) => l.or(r),
    }
}

/// One provider's rows (`groupedRows` + the usability filter).
#[derive(Clone, Debug)]
pub struct Group {
    pub provider: Provider,
    pub models: Vec<ModelRow>,
    /// Models the filter takes out, shown or not.
    pub hidden: usize,
}

pub fn groups(app: &App) -> Vec<Group> {
    let sel = app.assistant.selection.as_ref();
    let favorites = &app.assistant.picker.favorites;
    let cli_default = crate::i18n::t("assistant:modelPicker.cliDefault");
    providers(app)
        .into_iter()
        .map(|p| {
            let queried = snapshot(app, &p).map(|s| s.models).unwrap_or_default();
            let mut models: Vec<ModelRow> = if !queried.is_empty() {
                queried
            } else {
                p.default_model.iter().map(|m| ModelRow::bare(m)).collect()
            };
            let cli = data::is_cli(&p);
            let hide_cli_default =
                cli && p.default_model.as_deref() == Some("default") && !models.is_empty();
            if let Some(d) = &p.default_model
                && !models.iter().any(|m| &m.id == d)
                && !hide_cli_default
            {
                models.insert(0, ModelRow::bare(d));
            }
            if let Some((sp, sm)) = sel
                && *sp == p.name
                && !sm.is_empty()
                && !(cli && sm == "default" && !models.is_empty())
                && !models.iter().any(|m| &m.id == sm)
            {
                models.insert(0, ModelRow::bare(sm));
            }
            if cli {
                for m in &mut models {
                    if m.id == "default" && m.display_name.is_none() {
                        m.display_name = Some(cli_default.clone());
                    }
                }
                return Group {
                    provider: p,
                    models,
                    hidden: 0,
                };
            }
            let kept = |m: &ModelRow| {
                data::runs_assistant(m)
                    || p.default_model.as_deref() == Some(m.id.as_str())
                    || sel.is_some_and(|(sp, sm)| *sp == p.name && *sm == m.id)
                    || favorites
                        .iter()
                        .any(|(fp, fm)| *fp == p.name && *fm == m.id)
            };
            let usable: Vec<ModelRow> = models.iter().filter(|m| kept(m)).cloned().collect();
            let hidden = models.len() - usable.len();
            Group {
                models: if app.assistant.picker.show_all {
                    models
                } else {
                    usable
                },
                provider: p,
                hidden,
            }
        })
        .collect()
}

/// A row of the list.
#[derive(Clone, Debug)]
pub struct Item {
    pub key: String,
    pub provider: Provider,
    pub model: ModelRow,
    pub posture: &'static str,
    pub favorite: bool,
}

fn item(app: &App, p: &Provider, m: &ModelRow) -> Item {
    let key = data::model_key(&p.name, &m.id);
    let favorite = app
        .assistant
        .picker
        .favorites
        .iter()
        .any(|(fp, fm)| *fp == p.name && *fm == m.id);
    Item {
        key,
        provider: p.clone(),
        posture: data::model_posture(p, m),
        model: m.clone(),
        favorite,
    }
}

fn group_items(app: &App, g: &Group) -> Vec<Item> {
    let favs = &app.assistant.picker.favorites;
    let is_fav = |m: &ModelRow| {
        favs.iter()
            .any(|(fp, fm)| *fp == g.provider.name && *fm == m.id)
    };
    let mut models = g.models.clone();
    models.sort_by(|a, b| is_fav(b).cmp(&is_fav(a)).then(data::compare_prefix(a, b)));
    let mut items: Vec<Item> = models.iter().map(|m| item(app, &g.provider, m)).collect();
    data::sort_by_posture(&mut items, |i| i.posture);
    items
}

fn favorite_items(app: &App, groups: &[Group]) -> Vec<Item> {
    let mut out = vec![];
    for (fp, fm) in &app.assistant.picker.favorites {
        for g in groups.iter().filter(|g| g.provider.name == *fp) {
            let m = g
                .models
                .iter()
                .find(|m| m.id == *fm)
                .cloned()
                .unwrap_or_else(|| ModelRow::bare(fm));
            out.push(item(app, &g.provider, &m));
        }
    }
    out
}

/// `initialModelPickerView`: Favorites when the current model is starred, else its provider,
/// else the default provider, else the first.
pub fn initial_view(app: &App, groups: &[Group]) -> View {
    let sel = app.assistant.selection.as_ref();
    if let Some((p, m)) = sel
        && app
            .assistant
            .picker
            .favorites
            .iter()
            .any(|(fp, fm)| fp == p && fm == m)
    {
        return View::Favorites;
    }
    let current = sel.and_then(|(p, _)| groups.iter().find(|g| g.provider.name == *p));
    current
        .or_else(|| groups.iter().find(|g| g.provider.is_default))
        .or(groups.first())
        .map(|g| View::Provider(g.provider.name.clone()))
        .unwrap_or(View::Favorites)
}

/// The view in force (a removed provider falls back to the first).
pub fn active_view(app: &App, groups: &[Group]) -> View {
    match &app.assistant.picker.view {
        None => initial_view(app, groups),
        Some(View::Favorites) => View::Favorites,
        Some(View::Provider(p)) if groups.iter().any(|g| g.provider.name == *p) => {
            View::Provider(p.clone())
        }
        Some(_) => groups
            .first()
            .map(|g| View::Provider(g.provider.name.clone()))
            .unwrap_or(View::Favorites),
    }
}

pub fn searching(app: &App) -> bool {
    !app.assistant.picker.query.text.trim().is_empty()
}

/// The rows in view: search results across every provider, the Favorites, or one provider's.
pub fn items(app: &App, groups: &[Group]) -> Vec<Item> {
    if searching(app) {
        let mut all: Vec<Item> = vec![];
        for it in groups
            .iter()
            .flat_map(|g| group_items(app, g))
            .chain(favorite_items(app, groups))
        {
            if !all.iter().any(|a| a.key == it.key) {
                all.push(it);
            }
        }
        data::sort_by_posture(&mut all, |i| i.posture);
        let q = app.assistant.picker.query.text.clone();
        let labelled: Vec<(String, Item)> =
            all.into_iter().map(|i| (i.provider.label(), i)).collect();
        return data::rank(labelled, &q, |(label, it)| data::Searchable {
            id: &it.model.id,
            display_name: it.model.display_name.as_deref(),
            owned_by: it.model.owned_by.as_deref(),
            source_provider: it.model.source_provider.as_deref(),
            provider_name: &it.provider.name,
            provider_display_name: label,
            favorite: it.favorite,
        })
        .into_iter()
        .map(|(_, it)| it)
        .collect();
    }
    match active_view(app, groups) {
        View::Favorites => favorite_items(app, groups),
        View::Provider(p) => groups
            .iter()
            .find(|g| g.provider.name == p)
            .map(|g| group_items(app, g))
            .unwrap_or_default(),
    }
}

/// The highlighted row's index (explicit, else the selection, else the first).
pub fn highlighted(app: &App, items: &[Item]) -> Option<usize> {
    let s = &app.assistant.picker;
    let sel = app
        .assistant
        .selection
        .as_ref()
        .map(|(p, m)| data::model_key(p, m));
    s.highlight
        .as_ref()
        .and_then(|h| items.iter().position(|i| &i.key == h))
        .or_else(|| sel.and_then(|k| items.iter().position(|i| i.key == k)))
        .or(if items.is_empty() { None } else { Some(0) })
}

/// Why the last check of `p` left no fresh listing: the error of a check run here, else the
/// cached listing's (stale or failed). Only ever the outcome of a check the user started.
pub fn provider_warning(app: &App, p: &Provider) -> Option<String> {
    if let Some(e) = crate::assistant::checks::check_error(app, p) {
        return Some(e.clone());
    }
    snapshot(app, p)
        .filter(|s| s.stale || s.error.is_some())
        .map(|s| s.error.unwrap_or_default())
}

/// The selected provider, its listed row, and whether a check listed it.
pub fn selected(app: &App) -> (Option<Provider>, Option<ModelRow>, bool) {
    let Some((sp, sm)) = &app.assistant.selection else {
        return (None, None, false);
    };
    let Some(p) = providers(app).into_iter().find(|p| p.name == *sp) else {
        return (None, None, false);
    };
    let listed = snapshot(app, &p).and_then(|s| s.models.into_iter().find(|m| m.id == *sm));
    let known = listed.is_some();
    (Some(p), listed, known)
}

/// Whether the selected model takes a reasoning effort (`useSupportedReasoningEffort`).
pub fn effort_shown(app: &App) -> bool {
    let (p, m, _) = selected(app);
    data::supports_effort(p.as_ref(), m.as_ref())
}

/// The levels the selected model advertises (lowest first), and whether a check listed it.
pub fn effort_options(app: &App) -> (Vec<String>, bool) {
    let (p, m, known) = selected(app);
    let adv = data::advertised_efforts(p.as_ref(), m.as_ref());
    (
        data::KNOWN_EFFORTS
            .iter()
            .filter(|e| adv.iter().any(|a| a == *e))
            .map(|s| s.to_string())
            .collect(),
        known,
    )
}

// ---- Actions -----------------------------------------------------------------------------------

/// Opens the picker over `host`'s composer, the search field focused (or the reasoning levels).
pub fn open(app: &mut App, host: &'static str, to_effort: bool) {
    let g = groups(app);
    let view = if !g.is_empty() {
        Some(initial_view(app, &g))
    } else {
        None
    };
    let s = &mut app.assistant.picker;
    s.open = Some(host);
    s.view = view;
    s.query = TextEdit::new("");
    s.query.focused = true;
    s.highlight = None;
    s.keyboard_highlight = false;
    s.footer_error = None;
    s.perm_open = false;
    s.focus = if to_effort {
        Focus::Effort
    } else {
        Focus::Search
    };
    s.focus_gen += 1;
}

pub fn close(app: &mut App) {
    let s = &mut app.assistant.picker;
    s.open = None;
    s.perm_open = false;
    s.footer_error = None;
}

/// The rail's **+**: Settings → Assistant with the providers not set up yet unfolded, where
/// a built-in is set up and another one added.
pub fn add_provider(app: &mut App) {
    close(app);
    if crate::settings::open_index(app, crate::settings::AI) {
        app.settings.open.insert("set-ai-notsetup".into(), true);
    }
}

pub fn toggle(app: &mut App, host: &'static str) {
    if app.assistant.picker.open == Some(host) {
        close(app);
    } else {
        open(app, host, false);
    }
}

pub fn focus(app: &mut App, f: Focus) {
    app.assistant.picker.focus = f;
    app.assistant.picker.focus_gen += 1;
    app.assistant.picker.query.focused = f == Focus::Search;
}

/// `selectView`: a rail press clears the search and returns focus to it.
pub fn select_view(app: &mut App, v: View) {
    let s = &mut app.assistant.picker;
    s.view = Some(v);
    s.query = TextEdit::new("");
    s.highlight = None;
    focus(app, Focus::Search);
}

/// `selectModel`: an off-device provider needs Kassiber's acknowledgement first (`checks::pick`
/// asks, acknowledges, then commits). A pick moves on to the new model's levels, or closes.
pub fn pick(app: &mut App, provider: &str, model: &str) {
    if !providers(app).iter().any(|p| p.name == provider) {
        return;
    }
    crate::assistant::checks::pick(app, provider, model);
}

/// The pick itself, once the provider may be used: `model` of the row `p`.
pub fn commit_pick(app: &mut App, p: &Provider, model: &str) {
    crate::assistant::choose(app, RowId::of(p), model.to_owned());
    app.assistant.picker.footer_error = None;
    let (opts, _) = effort_options(app);
    if !opts.is_empty() && app.assistant.effort != "auto" && !opts.contains(&app.assistant.effort) {
        app.assistant.effort = "auto".into();
    }
    if app.assistant.picker.open.is_none() {
        return;
    }
    if effort_shown(app) {
        focus(app, Focus::Effort);
    } else {
        close(app);
    }
}

/// `useFastModeSupport(selection).supported`.
pub fn fast_supported(app: &App) -> bool {
    let (p, m, _) = selected(app);
    data::fast_mode(p.as_ref(), m.as_ref()).0
}

pub fn toggle_favorite(app: &mut App, provider: &str, model: &str) {
    let favs = &mut app.assistant.picker.favorites;
    if let Some(i) = favs.iter().position(|(p, m)| p == provider && m == model) {
        favs.remove(i);
    } else {
        favs.push((provider.to_owned(), model.to_owned()));
    }
}

fn move_highlight(app: &mut App, delta: i32) {
    let g = groups(app);
    let items = items(app, &g);
    if items.is_empty() {
        return;
    }
    let n = items.len() as i32;
    let start = highlighted(app, &items)
        .map(|i| i as i32)
        .unwrap_or(if delta > 0 { -1 } else { 0 });
    let next = ((start + delta) % n + n) % n;
    app.assistant.picker.highlight = Some(items[next as usize].key.clone());
    app.assistant.picker.keyboard_highlight = true;
}

fn pick_index(app: &mut App, i: usize) {
    let g = groups(app);
    let items = items(app, &g);
    if let Some(it) = items.get(i) {
        let (p, m) = (it.provider.name.clone(), it.model.id.clone());
        pick(app, &p, &m);
    }
}

fn switch_provider(app: &mut App, step: i32) {
    let g = groups(app);
    let mut rail = vec![View::Favorites];
    rail.extend(g.iter().map(|g| View::Provider(g.provider.name.clone())));
    let cur = rail
        .iter()
        .position(|v| *v == active_view(app, &g))
        .map(|i| i as i32)
        .unwrap_or(-1);
    let n = rail.len() as i32;
    let next = if cur < 0 {
        0
    } else {
        ((cur + step) % n + n) % n
    };
    select_view(app, rail[next as usize].clone());
}

/// Up/Down on the rail: the next view, keeping the focus on the rail (the search clears).
pub fn rail_step(app: &mut App, step: i32) {
    let g = groups(app);
    let mut rail = vec![View::Favorites];
    rail.extend(g.iter().map(|g| View::Provider(g.provider.name.clone())));
    let cur = if searching(app) {
        -1
    } else {
        rail.iter()
            .position(|v| *v == active_view(app, &g))
            .map(|i| i as i32)
            .unwrap_or(-1)
    };
    let n = rail.len() as i32;
    let next = if cur < 0 {
        0
    } else {
        (cur + step).clamp(0, n - 1)
    };
    let s = &mut app.assistant.picker;
    s.view = Some(rail[next as usize].clone());
    s.query = TextEdit::new("");
    s.highlight = None;
    focus(app, Focus::Rail);
}

/// The character a chord carries, however the platform reports it.
fn chord_char(k: &Key) -> Option<char> {
    match k {
        Key::Command(c) => Some(c.to_ascii_lowercase()),
        Key::Text(s) => s.chars().next().map(|c| c.to_ascii_lowercase()),
        _ => None,
    }
}

/// The search field's keys (ModelPickerContent `handleSearchKeyDown` + the picker's shortcuts:
/// ⌘1…9 pick, ⌘D stars, ⌘⇧↑/↓ switch provider).
pub fn search_key(app: &mut App, ev: &KeyEvent) -> bool {
    let m = ev.mods;
    if (m.cmd || m.ctrl) && !m.alt {
        if m.shift && matches!(ev.key, Key::Up | Key::Down) {
            switch_provider(app, if ev.key == Key::Down { 1 } else { -1 });
            return true;
        }
        if m.shift {
            return false;
        }
        match chord_char(&ev.key) {
            Some('d') => {
                let g = groups(app);
                let items = items(app, &g);
                if let Some(it) = highlighted(app, &items).and_then(|i| items.get(i)) {
                    let (p, mm) = (it.provider.name.clone(), it.model.id.clone());
                    toggle_favorite(app, &p, &mm);
                }
                true
            }
            Some(c @ '1'..='9') => {
                pick_index(app, c as usize - '1' as usize);
                true
            }
            _ => false,
        }
    } else if m.alt {
        false
    } else {
        match ev.key {
            Key::Down => move_highlight(app, 1),
            Key::Up => move_highlight(app, -1),
            Key::Enter => {
                let g = groups(app);
                let items = items(app, &g);
                if let Some(i) = highlighted(app, &items) {
                    pick_index(app, i);
                }
            }
            Key::Right
                if !m.shift
                    && effort_shown(app)
                    && app.assistant.picker.query.focus
                        >= app.assistant.picker.query.text.len() =>
            {
                let g = groups(app);
                let items = items(app, &g);
                let sel = app
                    .assistant
                    .selection
                    .as_ref()
                    .map(|(p, mm)| data::model_key(p, mm));
                let s = &app.assistant.picker;
                match highlighted(app, &items).and_then(|i| items.get(i)) {
                    Some(it)
                        if Some(&it.key) != sel.as_ref()
                            && s.keyboard_highlight
                            && s.highlight.is_some() =>
                    {
                        let (p, mm) = (it.provider.name.clone(), it.model.id.clone());
                        pick(app, &p, &mm);
                    }
                    _ => focus(app, Focus::Effort),
                }
            }
            Key::Left if !m.shift && app.assistant.picker.query.text.is_empty() => {
                focus(app, Focus::Rail)
            }
            Key::Tab if m.shift && !searching(app) => focus(app, Focus::Rail),
            _ => return false,
        }
        true
    }
}

/// Which composer a shortcut aims at: the page's on `/assistant`, else the panel's.
fn host_for_shortcut(app: &App) -> Option<&'static str> {
    if crate::assistant::owns(app.route.path()) {
        Some("page")
    } else if crate::assistant::assistant_in_view(app) {
        Some("panel")
    } else {
        None
    }
}

/// Every frame: the local restore reads, the seeded selection, and dropping a level the
/// selected model does not take.
pub fn poll(app: &mut App, _tx: &mut Tx) -> bool {
    let mut changed = false;
    let ready = matches!(app.assistant.providers, Load::Ready(_));
    if !ready {
        app.assistant.picker.restored = false;
        return false;
    }
    if !app.assistant.picker.restored && app.daemon.is_some() {
        app.assistant.picker.restored = true;
        // `useRestoreProviderModelChecks`: display reads of earlier checks, never a probe.
        let checked: Vec<(String, String)> = app
            .assistant
            .providers
            .ready()
            .into_iter()
            .flatten()
            .filter(|p| p.enabled && p.last_checked_at.is_some())
            .map(|p| (p.name.clone(), p.base_url.clone()))
            .collect();
        for (name, url) in checked {
            let ticket = app.send_ticket(
                "ai.list_models",
                json!({"provider": name, "base_url": url, "cached_only": true}),
                "assistant.picker.models",
            );
            app.assistant.picker.reads.push((ticket, name, url));
        }
        changed = true;
    }
    if carry_selection(app) {
        changed = true;
    }
    // A provider checked from Settings while the list loaded takes over a choice the list
    // showed is not this book's (`checks::settings_checked`), if its row is still the one
    // that was checked.
    if let Some((row, m)) = app.assistant.checks.candidate.take()
        && app.assistant.selection.is_none()
        && app
            .assistant
            .providers
            .ready()
            .is_some_and(|all| all.iter().any(|p| p.enabled && row.matches(p)))
    {
        crate::assistant::choose(app, row, m);
        changed = true;
    }
    // Seed a selection from the default provider's saved default model, or the first usable
    // model a previous check listed; a CLI's "default" yields to its first listed model.
    let provs = providers(app);
    // Without a default (cleared, or its row deleted) the book shows its setup instead of
    // choosing some other row for the user.
    let fallback = provs.iter().find(|p| p.is_default).cloned();
    match app.assistant.selection.clone() {
        Some((sp, sm)) if sm == "default" => {
            if let Some(p) = provs.iter().find(|p| p.name == sp && data::is_cli(p))
                && let Some(first) = snapshot(app, p)
                    .and_then(|s| s.models.into_iter().next())
                    .filter(|m| m.id != "default")
            {
                crate::assistant::choose(app, RowId::of(p), first.id);
                changed = true;
            }
        }
        None => {
            if let Some(p) = fallback {
                if let Some(d) = &p.default_model {
                    crate::assistant::choose(app, RowId::of(&p), d.clone());
                    changed = true;
                } else if let Some(m) = snapshot(app, &p).and_then(|s| {
                    if data::is_cli(&p) {
                        s.models.into_iter().next()
                    } else {
                        s.models.into_iter().find(data::runs_assistant)
                    }
                }) {
                    crate::assistant::choose(app, RowId::of(&p), m.id);
                    changed = true;
                }
            }
        }
        _ => {}
    }
    // `useSupportedReasoningEffort`: a model known not to take one drops back to Auto.
    if app.assistant.effort != "auto" {
        let (p, m, known) = selected(app);
        let resolved = app.assistant.selection.is_none()
            || p.is_none()
            || p.as_ref().is_some_and(data::provider_supports_effort)
            || known;
        if resolved && !data::supports_effort(p.as_ref(), m.as_ref()) {
            app.assistant.effort = "auto".into();
            changed = true;
        }
    }
    if app.assistant.picker.open.is_some() && !app.prefs.ai_features {
        close(app);
        changed = true;
    }
    changed
}

/// The remembered model in the book that is open. The choice is one preference for every
/// book, but providers are each book's own rows, so a choice is bound to the row it was made
/// on (`assistant.selection_row`: name, kind and endpoint) and holds only on a row that is
/// still that one:
///
/// - When a book's rows first arrive (after a launch, a book switch or leaving the demo) the
///   choice may be another book's. It stays on this book's row of the same name, kind and
///   endpoint, switched on and acknowledged here (the off-device notice is each book's). A
///   subscription app's choice (`claude-cli://`, `codex-cli://` …, which use this computer's
///   own sign-in) otherwise moves to this book's acknowledged row of the same app. Anything
///   else is not carried: this book's own default model takes over (`poll`), or, without one,
///   its setup shows, rather than naming a provider it does not have.
/// - After that the choice is this book's: it stays while its row is that row and switched on.
///   Switched off, removed, or edited to another kind or endpoint, the default's model takes
///   over; the choice never moves to another row of the same app inside the book.
///
/// A saved choice without a recorded row (saved by a build that did not record it) holds on
/// no row: the names Kassiber gives the apps (the seeded `codex`, Add provider's `codex-cli`)
/// still stand for that app's locator, anything else falls back as above. A choice made in
/// the open book before its rows were read (`assistant::choose_here`) binds to its row then.
///
/// True when the selection changed.
fn carry_selection(app: &mut App) -> bool {
    let Some(all) = app.assistant.providers.ready() else {
        return false;
    };
    let arriving = !app.assistant.selection_settled;
    app.assistant.selection_settled = true;
    let Some((sp, sm)) = app.assistant.selection.clone() else {
        let had_row = app.assistant.selection_row.take().is_some();
        return had_row;
    };
    let row = app.assistant.selection_row.clone().filter(|r| r.name == sp);
    if row.is_none()
        && !arriving
        && let Some(p) = all.iter().find(|p| p.name == sp && p.enabled)
    {
        // A choice made in this book before its rows were read (`assistant::choose_here`).
        app.assistant.selection_row = Some(RowId::of(p));
        return false;
    }
    let acknowledged = |p: &Provider| p.kind == "local" || p.acknowledged_at.is_some();
    let holds = row.as_ref().is_some_and(|r| {
        all.iter()
            .any(|p| r.matches(p) && p.enabled && (!arriving || acknowledged(p)))
    });
    if holds {
        return false;
    }
    // A choice made here on a row this list does not have yet (just saved, or written again)
    // waits for the provider list on its way instead of falling back; a row that is listed
    // but changed or switched off is judged now.
    let list_in_flight = app
        .pending
        .values()
        .any(|(_, kind, _)| kind == "ai.providers.list");
    if !arriving && list_in_flight && !all.iter().any(|p| p.name == sp) {
        return false;
    }
    // Only a choice another book (or an earlier build) made follows its app; one made in this
    // book whose row went falls back to the default.
    let target = if arriving || row.is_none() {
        let runtime = match &row {
            Some(r) => r.runtime(),
            None => known_runtime(&sp),
        };
        runtime.and_then(|rt| {
            let mut apps = all.iter().filter(|p| {
                p.enabled && data::native_runtime(&p.base_url) == Some(rt) && acknowledged(p)
            });
            let same_name = apps.clone().find(|p| p.name == sp);
            same_name.or_else(|| apps.next()).map(RowId::of)
        })
    } else {
        None
    };
    // A rejected choice leaves no trace of the row it named: the default that takes over is
    // judged as itself, and a pick of it stays.
    match target {
        Some(r) => crate::assistant::choose(app, r, sm),
        None => {
            app.assistant.selection = None;
            app.assistant.selection_row = None;
        }
    }
    true
}

/// The subscription app a provider row name stands for when the choice recorded no row: the
/// names Kassiber gives them (the seeded `codex`, Add provider's `codex-cli`).
fn known_runtime(name: &str) -> Option<&'static str> {
    super::setup::AGENTS
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|(_, _, url)| *url)
        .or_else(|| crate::settings::aiform::preset(name).map(|p| p.base_url))
        .and_then(data::native_runtime)
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    if tag != "assistant.picker.models" {
        return;
    }
    // The provider and endpoint this read was sent for (the daemon refuses it for a row that
    // names another).
    let reads = &app.assistant.picker.reads;
    let Some(i) = reads.iter().position(|(t, _, _)| t.answers(app)) else {
        return;
    };
    let (_, name, url) = app.assistant.picker.reads.remove(i);
    if r.error.is_some() {
        return;
    }
    let snap = Snapshot {
        models: ModelRow::parse_list(&r.data["models"]),
        stale: r.data["stale"].as_bool().unwrap_or(false),
        error: r.data["error"]["message"].as_str().map(str::to_owned),
        checked_at: r.data["checked_at"].as_str().map(str::to_owned),
        endpoint: Some(url),
    };
    // An unchecked endpoint contributes nothing.
    if snap.checked_at.is_some() {
        app.assistant.picker.listings.insert(name, snap);
    }
}

/// ⌘⇧M toggles the picker, ⌘⇧K opens it on the reasoning levels (or moves there), Escape
/// closes the innermost of the permission menu and the picker.
pub fn on_key(app: &mut App, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    let s = &app.assistant.picker;
    if matches!(ev.key, Key::Escape) {
        if s.perm_open {
            app.assistant.picker.perm_open = false;
            return true;
        }
        if s.open.is_some() {
            close(app);
            return true;
        }
        return false;
    }
    let m = ev.mods;
    if !(m.cmd || m.ctrl) || !m.shift || m.alt {
        return false;
    }
    let Some(c) = chord_char(&ev.key).filter(|c| *c == 'm' || *c == 'k') else {
        return false;
    };
    // Scoped to the composer: its field has focus, or its picker is open.
    if !(app.assistant.draft.focused || s.open.is_some()) {
        return false;
    }
    let Some(host) = s.open.or_else(|| host_for_shortcut(app)) else {
        return false;
    };
    if c == 'm' {
        toggle(app, host);
    } else if s.open == Some(host) {
        let f = if effort_shown(app) {
            Focus::Effort
        } else {
            Focus::Search
        };
        focus(app, f);
    } else {
        let to_effort = effort_shown(app);
        open(app, host, to_effort);
    }
    true
}

/// The trigger in the composer toolbar.
pub fn trigger(app: &App, tk: &Tk, host: &'static str) -> El {
    view::trigger(app, tk, host)
}

/// The open picker's popover, anchored to `trigger(…, host)`.
pub fn mount(app: &App, cx: &mut Cx<App>, tk: &Tk, host: &'static str, layer: &mut Vec<El>) {
    view::popover(app, cx, tk, host, layer);
}

fn scene(a: &mut App, selection: Option<(&str, &str)>) {
    match selection {
        Some((p, m)) => crate::assistant::choose_here(a, p, m),
        None => a.assistant.selection = None,
    }
    a.navigate("/assistant");
    crate::assistant::prime(a);
    open(a, "page", false);
}

/// SYNTHETIC: what a Check models of Ollama could have left (no provider is contacted): chat
/// models, one routed to Ollama's cloud, one with Fast, and an embedding model the usability
/// filter hides.
fn synthetic_listing(a: &mut App) {
    let row = |id: &str| ModelRow::bare(id);
    let mut cloud = row("gpt-oss:120b-cloud");
    cloud.privacy_posture = Some("remote".into());
    cloud.privacy_reason = Some("Ollama Cloud runs this model on ollama.com".into());
    let mut fast = row("qwen3:4b");
    fast.display_name = Some("Qwen3 4B".into());
    let models = vec![
        row("qwen3.6:35b"),
        row("gpt-oss:20b"),
        row("llama3.3:70b"),
        fast,
        cloud,
        row("nomic-embed-text"),
    ];
    a.assistant.picker.listings.insert(
        "ollama".into(),
        Snapshot {
            models,
            stale: false,
            error: None,
            checked_at: Some("2026-11-16T08:00:00Z".into()),
            endpoint: Some(ollama_url(a)),
        },
    );
}

/// The open book's Ollama row's endpoint (the seeded one when the list has none yet).
fn ollama_url(a: &App) -> String {
    a.assistant
        .providers
        .ready()
        .and_then(|l| l.iter().find(|p| p.name == "ollama"))
        .map_or_else(
            || "http://localhost:11434/v1".into(),
            |p| p.base_url.clone(),
        )
}

/// SYNTHETIC: the listing with ids and names longer than the list is wide, one of them chosen.
pub fn scene_overflow(a: &mut App) {
    synthetic_listing(a);
    let long = crate::assistant::synthetic::LONG_MODEL;
    let mut named =
        ModelRow::bare("hf.co/bartowski/Mistral-Small-3.2-24B-Instruct-2506-GGUF:Q6_K_L");
    named.display_name = Some("Mistral Small 3.2 24B Instruct (June 2025, long context)".into());
    if let Some(l) = a.assistant.picker.listings.get_mut("ollama") {
        l.models.insert(0, ModelRow::bare(long));
        l.models.insert(1, named);
    }
    scene(a, Some(("ollama", long)));
}

fn scene_with_models(a: &mut App) {
    synthetic_listing(a);
    scene(a, Some(("ollama", "qwen3.6:35b")));
}

/// The picker open over the page composer, no model chosen.
pub fn scene_open(a: &mut App) {
    scene(a, None)
}
/// Open with ollama · qwen3.6:35b selected (the Tauri capture's state).
pub fn scene_model(a: &mut App) {
    scene(a, Some(("ollama", "qwen3.6:35b")))
}
/// A coding agent that takes reasoning levels: the column beside the list, a level chosen.
pub fn scene_effort(a: &mut App) {
    scene(a, Some(("claude", "default")));
    a.assistant.effort = "high".into();
    focus(a, Focus::Effort);
}
/// The footer's permission-mode menu open.
pub fn scene_permission(a: &mut App) {
    scene(a, Some(("ollama", "qwen3.6:35b")));
    a.assistant.picker.perm_open = true;
}
/// A query ranking across every provider.
pub fn scene_search(a: &mut App) {
    scene(a, Some(("ollama", "qwen3.6:35b")));
    let mut e = TextEdit::new("de");
    e.focused = true;
    e.set_caret(2);
    a.assistant.picker.query = e;
}
/// SYNTHETIC: starred models under Favorites (the favorites store is empty on a fresh book).
pub fn scene_favorites(a: &mut App) {
    a.assistant.picker.favorites = vec![
        ("ollama".into(), "qwen3.6:35b".into()),
        ("claude".into(), "default".into()),
    ];
    scene(a, Some(("ollama", "qwen3.6:35b")));
}
pub fn scene_de(a: &mut App) {
    a.prefs.lang = crate::i18n::Lang::De;
    scene_with_models(a);
}
pub fn scene_light(a: &mut App) {
    a.prefs.theme = crate::app::ThemeMode::Light;
    scene_with_models(a);
}
/// SYNTHETIC: a provider with models (a cached listing; nothing is checked).
pub fn scene_models(a: &mut App) {
    scene_with_models(a);
}
/// SYNTHETIC: the models listing, a row highlighted by the keyboard (its star and ⌘-digit).
pub fn scene_highlight(a: &mut App) {
    scene_with_models(a);
    a.assistant.picker.highlight = Some(data::model_key("ollama", "gpt-oss:20b"));
    a.assistant.picker.keyboard_highlight = true;
}
/// An off-device provider's header: where its prompts go, in words.
pub fn scene_remote(a: &mut App) {
    scene(a, None);
    let remote = providers(a)
        .into_iter()
        .find(|p| data::posture(&p.kind) != "local")
        .map(|p| p.name);
    if let Some(p) = remote {
        a.assistant.picker.view = Some(View::Provider(p));
    }
}
/// SYNTHETIC: Ollama's last check failed (the rail's warning glyph and the header's line).
pub fn scene_warning(a: &mut App) {
    scene(a, None);
    let url = providers(a)
        .into_iter()
        .find(|p| p.name == "ollama")
        .map(|p| p.base_url)
        .unwrap_or_default();
    a.assistant.checks.check_errors.insert(
        "ollama".into(),
        (
            url,
            "Could not reach http://localhost:11434/v1: connection refused.".into(),
        ),
    );
    a.assistant.picker.view = Some(View::Provider("ollama".into()));
}
/// SYNTHETIC: searching across providers with a listing.
pub fn scene_search_models(a: &mut App) {
    scene_with_models(a);
    let mut e = TextEdit::new("gpt");
    e.focused = true;
    e.set_caret(3);
    a.assistant.picker.query = e;
}
/// The picker in the docked side panel's composer (on the Overview), and maximized.
pub fn scene_panel(a: &mut App) {
    synthetic_listing(a);
    crate::assistant::choose_here(a, "ollama", "qwen3.6:35b");
    a.navigate("/overview");
    a.prefs.right_panel_open = true;
    a.assistant.tab_open = true;
    crate::assistant::prime(a);
    open(a, "panel", false);
}
pub fn scene_panel_max(a: &mut App) {
    scene_panel(a);
    a.detail.maximized = true;
}
/// The closed trigger with its traits: a reasoning level, and Full access named in the toolbar.
pub fn scene_trigger_traits(a: &mut App) {
    crate::assistant::choose_here(a, "claude", "default");
    a.assistant.effort = "high".into();
    a.assistant.permission = crate::assistant::PermissionMode::FullAccess;
    a.navigate("/assistant");
    crate::assistant::prime(a);
}

#[cfg(test)]
mod carry_tests {
    use super::*;
    use crate::assistant::model::Provider;
    use serde_json::{Value, json};

    fn provider(name: &str, url: &str, kind: &str, acknowledged: bool, enabled: bool) -> Provider {
        let ack = if acknowledged {
            json!("2026-12-04T00:00:00Z")
        } else {
            Value::Null
        };
        Provider::parse_list(
            &json!({"providers": [{"name": name, "base_url": url, "kind": kind,
            "acknowledged_at": ack, "enabled": enabled}]}),
        )
        .pop()
        .unwrap()
    }

    /// A book whose rows just arrived, with a choice made on its row of that name (or, when it
    /// has none, a choice saved without a row).
    fn app(providers: Vec<Provider>, selection: (&str, &str)) -> App {
        let mut a = crate::app::tests::quiet_app();
        a.assistant.selection_row = providers
            .iter()
            .find(|p| p.name == selection.0)
            .map(RowId::of);
        a.assistant.providers = Load::Ready(providers);
        a.assistant.selection = Some((selection.0.into(), selection.1.into()));
        a
    }

    /// The app the selection's row runs on (none unless the row names the selection).
    fn runtime(a: &App) -> Option<&'static str> {
        let row = a.assistant.selection_row.as_ref()?;
        let (sp, _) = a.assistant.selection.as_ref()?;
        if row.name == *sp { row.runtime() } else { None }
    }

    fn sel(a: &App) -> Option<(&str, &str)> {
        a.assistant
            .selection
            .as_ref()
            .map(|(p, m)| (p.as_str(), m.as_str()))
    }

    /// Another book's Codex (Add provider's `codex-cli`) is this book's acknowledged `codex`.
    #[test]
    fn a_subscription_choice_follows_into_the_same_app_acknowledged_here() {
        let mut a = app(
            vec![
                provider("ollama", "http://localhost:11434/v1", "local", false, true),
                provider("codex", "codex-cli://default", "remote", true, true),
            ],
            ("codex-cli", "gpt-6.2-sol"),
        );
        assert!(carry_selection(&mut a));
        assert_eq!(sel(&a), Some(("codex", "gpt-6.2-sol")));
        assert_eq!(runtime(&a), Some("codex"));
    }

    /// The off-device notice is each book's: an unacknowledged row does not take the choice,
    /// and a provider this book does not have (an API key, a server) is not carried at all.
    #[test]
    fn a_choice_this_book_cannot_use_leaves_the_book_without_a_model() {
        let rows = || {
            vec![
                provider("ollama", "http://localhost:11434/v1", "local", false, true),
                provider("codex", "codex-cli://default", "remote", false, true),
            ]
        };
        let mut a = app(rows(), ("codex-cli", "gpt-6.2-sol"));
        assert!(carry_selection(&mut a));
        assert_eq!(sel(&a), None);
        let mut a = app(rows(), ("openrouter", "some/model"));
        assert!(carry_selection(&mut a));
        assert_eq!(sel(&a), None);
    }

    #[test]
    fn a_choice_whose_row_is_here_stays_unless_it_is_switched_off() {
        let mut a = app(
            vec![provider(
                "codex-cli",
                "codex-cli://default",
                "remote",
                true,
                true,
            )],
            ("codex-cli", "gpt-6.2-sol"),
        );
        assert!(!carry_selection(&mut a));
        assert_eq!(sel(&a), Some(("codex-cli", "gpt-6.2-sol")));
        let mut a = app(
            vec![provider(
                "codex-cli",
                "codex-cli://default",
                "remote",
                true,
                false,
            )],
            ("codex-cli", "gpt-6.2-sol"),
        );
        assert!(carry_selection(&mut a));
        assert_eq!(sel(&a), None);
    }

    /// A custom-named subscription choice (`work-codex`) keeps which app it runs on across a
    /// book switch, so it can follow into that app's row in the next book.
    #[test]
    fn a_book_switch_keeps_the_choice_s_app() {
        let mut a = app(
            vec![provider(
                "work-codex",
                "codex-cli://default",
                "remote",
                true,
                true,
            )],
            ("work-codex", "gpt-6.2-sol"),
        );
        assert!(!carry_selection(&mut a));
        assert_eq!(runtime(&a), Some("codex"));
        a.reset_book_state();
        assert_eq!(runtime(&a), Some("codex"));
        a.assistant.providers = Load::Ready(vec![provider(
            "codex",
            "codex-cli://default",
            "remote",
            true,
            true,
        )]);
        assert!(carry_selection(&mut a));
        assert_eq!(sel(&a), Some(("codex", "gpt-6.2-sol")));
    }

    /// A choice resolved on Codex under a custom name (`work`) does not land on the next
    /// book's server that is also called `work`: it goes to that book's Codex.
    #[test]
    fn a_subscription_choice_never_lands_on_a_server_by_name() {
        let mut a = app(
            vec![provider(
                "work",
                "codex-cli://default",
                "remote",
                true,
                true,
            )],
            ("work", "gpt-6.2-sol"),
        );
        assert!(!carry_selection(&mut a));
        a.reset_book_state();
        a.assistant.providers = Load::Ready(vec![
            provider("work", "https://llm.example.net/v1", "remote", true, true),
            provider("codex", "codex-cli://default", "remote", true, true),
        ]);
        assert!(carry_selection(&mut a));
        assert_eq!(sel(&a), Some(("codex", "gpt-6.2-sol")));
        assert_eq!(runtime(&a), Some("codex"));
        // Without this book's Codex it has no model rather than the server's.
        a.reset_book_state();
        a.assistant.selection = Some(("work".into(), "gpt-6.2-sol".into()));
        a.assistant.selection_row = Some(RowId {
            name: "work".into(),
            kind: "remote".into(),
            base_url: "codex-cli://default".into(),
        });
        a.assistant.providers = Load::Ready(vec![provider(
            "work",
            "https://llm.example.net/v1",
            "remote",
            true,
            true,
        )]);
        assert!(carry_selection(&mut a));
        assert_eq!(sel(&a), None);
    }

    /// A server that happens to carry a subscription app's name (`codex-cli` pointed at an
    /// HTTP endpoint) was resolved as a server: in a book without it, its model does not move
    /// to that book's Codex.
    #[test]
    fn a_server_named_like_an_app_stays_a_server() {
        let mut a = app(
            vec![provider(
                "codex-cli",
                "https://llm.example.net/v1",
                "remote",
                true,
                true,
            )],
            ("codex-cli", "server-model"),
        );
        assert!(!carry_selection(&mut a));
        a.reset_book_state();
        a.assistant.providers = Load::Ready(vec![provider(
            "codex",
            "codex-cli://default",
            "remote",
            true,
            true,
        )]);
        assert!(carry_selection(&mut a));
        assert_eq!(sel(&a), None);
        // Saved without a row (an earlier build), the name Kassiber gives the app still stands
        // for it; a row recorded for another name does not count.
        let mut a = app(
            vec![provider(
                "codex",
                "codex-cli://default",
                "remote",
                true,
                true,
            )],
            ("codex-cli", "gpt-6.2-sol"),
        );
        a.assistant.selection_row = Some(RowId {
            name: "ollama".into(),
            kind: "local".into(),
            base_url: "http://localhost:11434/v1".into(),
        });
        assert!(carry_selection(&mut a));
        assert_eq!(sel(&a), Some(("codex", "gpt-6.2-sol")));
    }
    /// A same-named row of the same app that this book never acknowledged does not take the
    /// choice: chat would refuse it.
    #[test]
    fn a_same_named_app_unacknowledged_here_does_not_take_the_choice() {
        let mut a = app(
            vec![provider(
                "codex",
                "codex-cli://default",
                "remote",
                true,
                true,
            )],
            ("codex", "gpt-6.2-sol"),
        );
        assert!(!carry_selection(&mut a));
        a.reset_book_state();
        a.assistant.providers = Load::Ready(vec![provider(
            "codex",
            "codex-cli://default",
            "remote",
            false,
            true,
        )]);
        assert!(carry_selection(&mut a));
        assert_eq!(sel(&a), None);
        assert_eq!(a.assistant.selection_row, None);
    }

    /// A server's choice (`work` over HTTP) does not land on the next book's Codex row that is
    /// also called `work`.
    #[test]
    fn a_server_choice_never_lands_on_an_app_by_name() {
        let mut a = app(
            vec![provider(
                "work",
                "https://llm.example.net/v1",
                "remote",
                true,
                true,
            )],
            ("work", "server-model"),
        );
        assert!(!carry_selection(&mut a));
        a.reset_book_state();
        a.assistant.providers = Load::Ready(vec![provider(
            "work",
            "codex-cli://default",
            "remote",
            true,
            true,
        )]);
        assert!(carry_selection(&mut a));
        assert_eq!(sel(&a), None);
    }

    fn row(name: &str, url: &str, default: bool, model: Option<&str>) -> Provider {
        Provider::parse_list(&json!({"providers": [{"name": name, "base_url": url,
            "kind": "remote", "acknowledged_at": "2026-12-04T00:00:00Z", "enabled": true,
            "is_default": default, "default_model": model}]}))
        .pop()
        .unwrap()
    }

    fn poll_once(a: &mut App) -> bool {
        poll(a, &mut rune::Tx::default())
    }

    /// A rejected choice whose name the next book's default shares (a Codex `work`, then a
    /// server `work`): the default takes over once and stays, and a pick of another of its
    /// models survives the next poll.
    #[test]
    fn the_default_that_replaces_a_rejected_choice_stays_and_so_does_a_pick() {
        let mut a = app(
            vec![provider(
                "work",
                "codex-cli://default",
                "remote",
                true,
                true,
            )],
            ("work", "gpt-6.2-sol"),
        );
        assert!(!carry_selection(&mut a));
        a.reset_book_state();
        a.assistant.providers = Load::Ready(vec![row(
            "work",
            "https://llm.example.net/v1",
            true,
            Some("m1"),
        )]);
        assert!(poll_once(&mut a));
        assert_eq!(sel(&a), Some(("work", "m1")));
        assert!(!poll_once(&mut a), "the next idle poll changes nothing");
        assert_eq!(sel(&a), Some(("work", "m1")));
        let work = providers(&a)
            .into_iter()
            .find(|p| p.name == "work")
            .unwrap();
        commit_pick(&mut a, &work, "m2");
        assert!(!poll_once(&mut a));
        assert_eq!(sel(&a), Some(("work", "m2")));
    }

    /// Removing the selected subscription alias inside the book hands the chat to the book's
    /// default, not to another acknowledged row of the same app.
    #[test]
    fn removing_the_selected_alias_falls_back_to_the_default() {
        let ollama = || {
            let mut p = row("ollama", "http://localhost:11434/v1", true, Some("llama"));
            p.kind = "local".into();
            p
        };
        let mut a = app(
            vec![
                ollama(),
                row("work-codex", "codex-cli://default", false, None),
                row("codex", "codex-cli://default", false, None),
            ],
            ("work-codex", "gpt-6.2-sol"),
        );
        poll_once(&mut a);
        assert_eq!(sel(&a), Some(("work-codex", "gpt-6.2-sol")));
        a.assistant.providers = Load::Ready(vec![
            ollama(),
            row("codex", "codex-cli://default", false, None),
        ]);
        assert!(poll_once(&mut a));
        assert_eq!(sel(&a), Some(("ollama", "llama")));
    }

    /// A provider just saved and chosen (Add provider) is not in the list yet: its choice waits
    /// for the provider list on its way instead of falling back to the default, and holds once
    /// the list shows the row. Without a list on its way the choice falls back.
    #[test]
    fn a_choice_on_a_row_still_being_listed_waits_for_the_list() {
        let default = || row("default", "https://d.example/v1", true, Some("d1"));
        let new = row("new", "https://n.example/v1", false, None);
        let mut a = app(vec![default()], ("default", "d1"));
        poll_once(&mut a);
        crate::assistant::choose(&mut a, RowId::of(&new), "n1".into());
        let id = crate::app::tests::inject(&mut a, "ai.providers.list", "assistant.providers");
        poll_once(&mut a);
        assert_eq!(sel(&a), Some(("new", "n1")));
        a.pending.remove(&id);
        a.assistant.providers = Load::Ready(vec![default(), new.clone()]);
        poll_once(&mut a);
        assert_eq!(sel(&a), Some(("new", "n1")));
        a.assistant.providers = Load::Ready(vec![default()]);
        poll_once(&mut a);
        assert_eq!(sel(&a), Some(("default", "d1")));
    }

    /// A choice holds on its row as it was chosen: the row edited to another endpoint is
    /// another row, and the default takes over (its models belong to the old endpoint).
    #[test]
    fn a_row_edited_to_another_endpoint_does_not_keep_the_choice() {
        let mut a = app(
            vec![
                row("default", "https://d.example/v1", true, Some("d1")),
                row("work", "https://a.example/v1", false, None),
            ],
            ("work", "a-model"),
        );
        poll_once(&mut a);
        assert_eq!(sel(&a), Some(("work", "a-model")));
        a.assistant.providers = Load::Ready(vec![
            row("default", "https://d.example/v1", true, Some("d1")),
            row("work", "https://b.example/v1", false, None),
        ]);
        assert!(poll_once(&mut a));
        assert_eq!(sel(&a), Some(("default", "d1")));
    }

    /// The cached listing reads restored from the book answer the provider and endpoint each
    /// was sent for, by ticket: two reads of one provider at two endpoints are not confused,
    /// and an answer after a book reset reaches nobody.
    #[test]
    fn restored_listings_belong_to_the_read_that_asked() {
        use crate::app::tests::{answer, inject_ticket};
        let mut a = crate::app::tests::quiet_app();
        let (first, t1) = inject_ticket(&mut a, "ai.list_models", "assistant.picker.models");
        let (second, t2) = inject_ticket(&mut a, "ai.list_models", "assistant.picker.models");
        a.assistant.picker.reads = vec![
            (t1, "work".into(), "https://a.example/v1".into()),
            (t2, "work".into(), "https://b.example/v1".into()),
        ];
        let listing = |id: &str| json!({"provider": "work", "models": [{"id": id}], "checked_at": "2026-12-01T00:00:00Z"});
        answer(&mut a, &first, "ai.list_models", listing("a-model"));
        a.pump();
        let got = &a.assistant.picker.listings["work"];
        assert!(got.is_for("https://a.example/v1"));
        assert_eq!(got.models[0].id, "a-model");
        a.reset_book_state();
        answer(&mut a, &second, "ai.list_models", listing("b-model"));
        a.pump();
        assert!(a.assistant.picker.listings.is_empty());
    }

    /// With this book's default cleared, a rejected choice leaves the book without a model (its
    /// setup shows) rather than taking some other row's.
    #[test]
    fn without_a_default_the_book_shows_its_setup() {
        let mut a = app(
            vec![row(
                "other",
                "https://llm.example.net/v1",
                false,
                Some("m1"),
            )],
            ("openrouter", "some/model"),
        );
        poll_once(&mut a);
        assert_eq!(sel(&a), None);
        assert!(!poll_once(&mut a));
        assert_eq!(sel(&a), None);
    }
}
