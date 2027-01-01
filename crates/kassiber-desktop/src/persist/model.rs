//! The persisted preferences as data: the web's `kb.ui` fields the Rune app has, read
//! tolerantly (each field validated on its own; a missing or invalid one keeps its default, as
//! the web store's `merge` does), written deterministically, and the schema migrations.
//!
//! File shape (`schemaVersion` 2):
//! `{"schemaVersion": 2, "ui": {<kb.ui field names>}, "lastRoute": "/connections",
//!   "window": {"x", "y", "width", "height", "maximized"}}`.
//! No secrets, amounts, txids, xpubs, descriptors or paths: book-scoped entries are keyed by a
//! hash of the book's data root, routes keep only their first path segment.
//! `launchBook` (the Welcome gate) is kept without paths: an opened folder is named by its book key,
//! its path lives only in the approved-projects file (`onboarding::projects`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use crate::app::{Currency, DEFAULT_SCALE, Privacy, ThemeMode};
use crate::i18n::Lang;
use crate::overview::holdings_model::HoldingsView;

pub const SCHEMA_VERSION: u64 = 2;
pub(super) const BACKUP_SETTING: &str = "excludeUnencryptedFromBackups";

/// `appLockPolicy`.
#[derive(Clone, Debug, PartialEq)]
pub struct LockPolicy {
    pub auto_lock: bool,
    pub idle_minutes: u32,
    pub require_on_launch: bool,
    pub lock_on_close: bool,
    pub lock_on_sleep: bool,
}

impl Default for LockPolicy {
    fn default() -> Self {
        LockPolicy {
            auto_lock: false,
            idle_minutes: 5,
            require_on_launch: false,
            lock_on_close: false,
            lock_on_sleep: false,
        }
    }
}

/// One remembered column sort (`TableSort`): a key the table offers and a direction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sort {
    pub key: String,
    pub desc: bool,
}

/// `TABLE_SORT_IDS` and the keys each table accepts.
pub const TABLES: [(&str, &[&str]); 3] = [
    (
        "wallets",
        &[
            "label",
            "kind",
            "transactions",
            "coverage",
            "taxFree",
            "balance",
        ],
    ),
    ("review", &["date"]),
    ("transactions", &["date", "amount"]),
];

/// The `kb.ui` fields the Rune app has (see the module docs for what is left out and why).
#[derive(Clone, Debug, PartialEq)]
pub struct UiPrefs {
    pub lang: Option<Lang>,
    pub currency: Currency,
    pub theme: ThemeMode,
    pub privacy: Privacy,
    pub hide_on_unlock: bool,
    pub clear_clipboard: bool,
    pub desktop_notifications: bool,
    /// `hideAmountsWhileScreenShared`, `excludeUnencryptedFromBackups` (Rune additions, osleaks).
    pub hide_on_screen_share: bool,
    pub exclude_unencrypted_backups: bool,
    pub scale: f32,
    /// `explorerSettings.publicFallbacksAllowed` (the user's choice; absent means allowed).
    pub explorer_fallbacks_allowed: bool,
    pub lock: LockPolicy,
    pub ai_features: bool,
    pub developer_tools: bool,
    pub alpha_visible: bool,
    pub settings_section: Option<usize>,
    pub nav_collapsed: bool,
    pub sidebar_width: u16,
    pub hide_in_background: bool,
    pub exclude_capture: bool,
    pub wallet_key_exposure: bool,
    /// Rune only (`walletLiveUpdates`): wallet id → the consent its live updates were switched on
    /// for. Both are opaque.
    pub live_updates: BTreeMap<String, String>,
    /// Machine-local selections. Only hashes of the book/backend and route.
    pub core_connections: BTreeMap<String, String>,
    /// `assistantModelSelection`: (provider row name, model id).
    pub model_selection: Option<(String, String)>,
    /// Rune only (`assistantModelSelection.kind` / `.baseUrl`): the kind and endpoint of the
    /// row the choice was made on, so it holds only on that row (`picker::carry_selection`).
    /// `None` for a choice saved without them.
    pub model_selection_row: Option<(String, String)>,
    pub model_favorites: Vec<(String, String)>,
    pub dock_position: &'static str,
    pub closed_bar: &'static str,
    pub assistant_panel_open: bool,
    pub right_panel_open: bool,
    pub side_panel_width: f32,
    pub permission_mode: &'static str,
    /// Rune only (`externalAgentHost`): the MCP host Settings shows the agent setup for
    /// (`settings::model::AGENT_HOSTS`).
    pub agent_host: &'static str,
    pub tool_profiles: BTreeMap<String, String>,
    /// `assistantChatPermissionModes`: saved chat id → the permission mode it last used.
    pub chat_modes: BTreeMap<String, &'static str>,
    /// Rune only (`chartLens`): what the Overview chart is about, the balance or the price.
    pub chart_lens: crate::chart::Lens,
    /// Rune only (`chartSeries`): the lines and dots switched on in the chart, per lens.
    pub chart_series: [crate::chart::Visible; 2],
    /// `bookChartPeriods`: book key → period key (`auto`, `30days` … `all`, a year).
    pub book_periods: BTreeMap<String, String>,
    /// Local display order only. Each entry hashes the data root and profile ID together.
    pub pinned_books: Arc<BTreeSet<String>>,
    /// Rune only (`walletIcons`): [`wallet_key`] → the picture chosen for the wallet.
    pub wallet_icons: Arc<BTreeMap<String, crate::wallets::icon::Choice>>,
    /// `tableSorts`: table → remembered sort (`None` = deliberately unsorted). Absent tables
    /// keep their own default.
    pub table_sorts: BTreeMap<&'static str, Option<Sort>>,
    /// `holdingsView`: Holdings by Source layout, order, filter and folding; the same for every
    /// book (`normalizeHoldingsView`).
    pub holdings_view: HoldingsView,
    /// Rune only (`overviewLayout`): which Overview widgets show and where; the same for every
    /// book. A stored layout of another version, or an invalid entry, keeps the defaults.
    pub overview_layout: crate::overview::grid::model::Layout,
    /// Rune only: the page to reopen (first path segment).
    pub last_route: Option<String>,
    /// The minimum needed to reopen the last book. None shows Welcome.
    pub launch_book: Option<crate::onboarding::model::LaunchBook>,
    /// `firstSyncDone`: book identity key → its first sync finished.
    pub first_sync_done: BTreeMap<String, bool>,
    /// Rune only (`touchIdAsked`): the books (`book_key`) whose lock screen already offered
    /// Touch ID once (`crate::secrets`). Hashes, so no path is stored.
    pub touch_id_asked: Vec<String>,
    /// Rune only (`touchIdSaved`): the books saved for Touch ID as far as the app knows, so a
    /// credential lost later (a fingerprint change) is offered as a repair.
    pub touch_id_saved: Vec<String>,
    /// Rune only (`githubStarPrompt`): launch days counted for the one-time star hint, and
    /// whether it was shown (`crate::star`).
    pub star_prompt: crate::star::Prompt,
}

pub const SIDE_PANEL_DEFAULT_WIDTH: f32 = 600.0;
pub const SIDE_PANEL_MIN_WIDTH: f32 = 480.0;
pub const SIDE_PANEL_MAX_WIDTH: f32 = 1680.0;
const MAX_NAME: usize = 200;
const MAX_URL: usize = 2048;
const MAX_FAVORITES: usize = 200;
const MAX_PROFILES: usize = 200;
/// `ASSISTANT_CHAT_PERMISSION_MODES_LIMIT`.
pub const MAX_CHAT_MODES: usize = 200;
pub const MAX_BOOKS: usize = 64;

impl Default for UiPrefs {
    fn default() -> Self {
        UiPrefs {
            lang: None,
            currency: Currency::Btc,
            theme: ThemeMode::Dark,
            privacy: Privacy::Normal,
            hide_on_unlock: false,
            clear_clipboard: true,
            desktop_notifications: false,
            hide_on_screen_share: true,
            exclude_unencrypted_backups: true,
            scale: DEFAULT_SCALE,
            explorer_fallbacks_allowed: true,
            lock: LockPolicy::default(),
            ai_features: true,
            developer_tools: false,
            alpha_visible: true,
            settings_section: None,
            nav_collapsed: false,
            sidebar_width: crate::shell::sidebar::DEFAULT_WIDTH,
            hide_in_background: false,
            exclude_capture: false,
            wallet_key_exposure: false,
            live_updates: BTreeMap::new(),
            core_connections: BTreeMap::new(),
            model_selection: None,
            model_selection_row: None,
            model_favorites: vec![],
            dock_position: "right",
            closed_bar: "hidden",
            assistant_panel_open: false,
            right_panel_open: false,
            side_panel_width: SIDE_PANEL_DEFAULT_WIDTH,
            permission_mode: "auto",
            agent_host: crate::settings::model::AGENT_HOSTS[0],
            tool_profiles: BTreeMap::new(),
            chat_modes: BTreeMap::new(),
            chart_lens: Default::default(),
            chart_series: crate::chart::Lens::ALL.map(crate::chart::Visible::of),
            book_periods: BTreeMap::new(),
            pinned_books: Default::default(),
            wallet_icons: Default::default(),
            table_sorts: BTreeMap::new(),
            holdings_view: HoldingsView::default(),
            overview_layout: Default::default(),
            last_route: None,
            launch_book: None,
            first_sync_done: BTreeMap::new(),
            touch_id_asked: Default::default(),
            touch_id_saved: Default::default(),
            star_prompt: Default::default(),
        }
    }
}

// ---- Normalizers (the web store's) ----------------------------------------------------------------

/// `normalizeAppScale`: 0.05 steps within 0.8–1.2; anything else is the default.
pub fn normalize_scale(v: &Value) -> Option<f32> {
    let x = v.as_f64().filter(|x| x.is_finite())?;
    let stepped = (x / 0.05).round() * 0.05;
    Some(((stepped.clamp(0.8, 1.2) * 100.0).round() / 100.0) as f32)
}

/// `normalizeSidePanelWidth`.
pub fn normalize_width(v: &Value) -> Option<f32> {
    let x = v.as_f64().filter(|x| x.is_finite())?;
    Some(
        (x as f32)
            .clamp(SIDE_PANEL_MIN_WIDTH, SIDE_PANEL_MAX_WIDTH)
            .round(),
    )
}

/// `normalizePeriodParam` for stored keys: the canonical key, or None.
pub fn normalize_period(s: &str) -> Option<String> {
    let s = s.trim().to_lowercase();
    Some(match s.as_str() {
        "auto" | "automatic" => "auto".into(),
        "30days" | "30d" => "30days".into(),
        "ytd" => "ytd".into(),
        "1year" | "3m" | "6m" | "12m" | "1y" => "1year".into(),
        "4years" | "4y" | "5y" => "4years".into(),
        "10years" | "10y" | "15y" => "10years".into(),
        "all" | "max" => "all".into(),
        y if y.len() == 4 && y.chars().all(|c| c.is_ascii_digit()) => y.to_owned(),
        _ => return None,
    })
}

fn name(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.chars().count() <= MAX_NAME)
        .map(str::to_owned)
}

fn pair(v: &Value) -> Option<(String, String)> {
    Some((name(&v["provider"])?, name(&v["model"])?))
}

/// The row a saved choice names (its kind and endpoint), only beside a valid choice and only
/// whole.
fn selection_row(v: &Value) -> Option<(String, String)> {
    pair(v)?;
    let url = v["baseUrl"]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.chars().count() <= MAX_URL)?;
    Some((name(&v["kind"])?, url.to_owned()))
}

fn pick(v: &Value, options: &[&'static str]) -> Option<&'static str> {
    let s = v.as_str()?;
    options.iter().copied().find(|o| *o == s)
}

// ---- Reading ------------------------------------------------------------------------------------

impl UiPrefs {
    /// Reads a migrated (v1) document: every field validated alone.
    pub fn read(doc: &Value) -> UiPrefs {
        let ui = &doc["ui"];
        // A legacy Private preference capped every chat, even Full access.
        let legacy_private = ui["assistantPrivateSharing"] == true;
        let d = UiPrefs::default();
        let bool_or = |k: &str, def: bool| ui[k].as_bool().unwrap_or(def);
        let lock_v = &ui["appLockPolicy"];
        let lb = |k: &str, def: bool| lock_v[k].as_bool().unwrap_or(def);
        let lock = LockPolicy {
            auto_lock: lb("autoLockWhenIdle", false),
            idle_minutes: lock_v["idleMinutes"]
                .as_u64()
                .filter(|m| (1..=1440).contains(m))
                .map_or(5, |m| m as u32),
            require_on_launch: lb("requirePassphraseOnLaunch", false),
            lock_on_close: lb("lockOnWindowClose", false),
            lock_on_sleep: lb("lockOnSleep", false),
        };
        // `restoredPrivacy`: the mode (or the legacy boolean), raised to "hide amounts" at launch
        // when the user asked amounts to start hidden.
        let hide_on_unlock = ui["hideAmountsOnUnlock"].as_bool() == Some(true);
        let mut privacy = match ui["privacyMode"].as_str() {
            Some("normal") => Privacy::Normal,
            Some("hideAmounts") => Privacy::HideAmounts,
            Some("hideAll") => Privacy::HideAll,
            _ if ui["hideSensitive"].as_bool() == Some(true) => Privacy::HideAmounts,
            _ => d.privacy,
        };
        if hide_on_unlock && privacy == Privacy::Normal {
            privacy = Privacy::HideAmounts;
        }
        let mut favorites: Vec<(String, String)> = Vec::new();
        for f in ui["assistantModelFavorites"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(pair)
        {
            if !favorites.contains(&f) && favorites.len() < MAX_FAVORITES {
                favorites.push(f);
            }
        }
        let tool_profiles = ui["assistantProviderToolProfiles"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(p, _)| !p.is_empty() && p.chars().count() <= MAX_NAME)
            .filter_map(|(p, v)| {
                Some((p.clone(), pick(v, &["full", "scoped", "core"])?.to_owned()))
            })
            .take(MAX_PROFILES)
            .collect();
        let book_periods = ui["bookChartPeriods"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| is_book_key(k))
            .filter_map(|(k, v)| Some((k.clone(), normalize_period(v.as_str()?)?)))
            .take(MAX_BOOKS)
            .collect();
        let mut table_sorts = BTreeMap::new();
        if let Some(sorts) = ui["tableSorts"].as_object() {
            for (table, keys) in TABLES {
                match sorts.get(table) {
                    Some(Value::Null) => {
                        table_sorts.insert(table, None);
                    }
                    Some(s) => {
                        let key = s["key"].as_str().filter(|k| keys.contains(k));
                        let dir = s["direction"]
                            .as_str()
                            .filter(|d| matches!(*d, "asc" | "desc"));
                        if let (Some(key), Some(dir)) = (key, dir) {
                            table_sorts.insert(
                                table,
                                Some(Sort {
                                    key: key.to_owned(),
                                    desc: dir == "desc",
                                }),
                            );
                        }
                    }
                    None => {}
                }
            }
        }
        UiPrefs {
            lang: ui["lang"].as_str().and_then(Lang::parse),
            currency: match ui["currency"].as_str() {
                Some("eur") => Currency::Fiat,
                Some("btc") => Currency::Btc,
                _ => d.currency,
            },
            theme: match ui["theme"].as_str() {
                Some("system") => ThemeMode::System,
                Some("light") => ThemeMode::Light,
                Some("dark") => ThemeMode::Dark,
                _ => d.theme,
            },
            privacy,
            hide_on_unlock,
            clear_clipboard: bool_or("clearClipboard", d.clear_clipboard),
            // Added without a version bump in the web: only an explicit `true` opts in.
            desktop_notifications: ui["desktopNotifications"].as_bool() == Some(true),
            hide_on_screen_share: bool_or("hideAmountsWhileScreenShared", d.hide_on_screen_share),
            exclude_unencrypted_backups: bool_or(BACKUP_SETTING, d.exclude_unencrypted_backups),
            scale: normalize_scale(&ui["appScale"]).unwrap_or(d.scale),
            explorer_fallbacks_allowed: ui["explorerSettings"]["publicFallbacksAllowed"].as_bool()
                != Some(false),
            lock,
            ai_features: bool_or("aiFeaturesEnabled", d.ai_features),
            developer_tools: bool_or("developerToolsEnabled", d.developer_tools),
            alpha_visible: bool_or("preAlphaBannerVisible", d.alpha_visible),
            settings_section: ui["settingsSection"]
                .as_str()
                .and_then(crate::settings::section_for_slug),
            nav_collapsed: ui["navCollapsed"].as_bool() == Some(true),
            sidebar_width: ui["sidebarWidth"]
                .as_u64()
                .and_then(|n| u16::try_from(n).ok())
                .filter(|v| crate::shell::sidebar::WIDTHS.contains(v))
                .unwrap_or(d.sidebar_width),
            hide_in_background: bool_or("hideInBackground", false),
            exclude_capture: bool_or("excludeCaptureWindows", false),
            wallet_key_exposure: ui["walletKeyExposure"].as_bool() == Some(true),
            core_connections: ui["coreConnections"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(id, v)| Some((id, v.as_str()?)))
                .filter(|(k, v)| {
                    [k.as_str(), v]
                        .iter()
                        .all(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                })
                .take(MAX_PROFILES)
                .map(|(k, v)| (k.clone(), v.into()))
                .collect(),
            live_updates: ui["walletLiveUpdates"]
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(id, _)| !id.is_empty() && id.chars().count() <= MAX_NAME)
                .filter_map(|(id, v)| Some((id.clone(), v.as_str()?.to_owned())))
                .filter(|(_, v)| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
                .take(MAX_PROFILES)
                .collect(),
            model_selection: pair(&ui["assistantModelSelection"]),
            model_selection_row: selection_row(&ui["assistantModelSelection"]),
            model_favorites: favorites,
            dock_position: pick(&ui["assistantDockPosition"], &["left", "center", "right"])
                .unwrap_or(d.dock_position),
            closed_bar: pick(
                &ui["assistantClosedBar"],
                &["composer", "launcher", "hidden"],
            )
            .unwrap_or(d.closed_bar),
            agent_host: pick(
                &ui["externalAgentHost"],
                &crate::settings::model::AGENT_HOSTS,
            )
            .unwrap_or(d.agent_host),
            assistant_panel_open: ui["assistantPanelOpen"].as_bool() == Some(true),
            // Saved before the panel held more than the assistant: open exactly when it was.
            right_panel_open: ui["rightPanelOpen"]
                .as_bool()
                .unwrap_or(ui["assistantPanelOpen"].as_bool() == Some(true)),
            side_panel_width: normalize_width(&ui["sidePanelWidth"]).unwrap_or(d.side_panel_width),
            permission_mode: if legacy_private {
                "approval"
            } else {
                pick(
                    &ui["assistantDefaultPermissionMode"],
                    &["approval", "auto", "full_access"],
                )
                .unwrap_or(d.permission_mode)
            },
            tool_profiles,
            chat_modes: ui["assistantChatPermissionModes"]
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(id, _)| !id.is_empty() && id.chars().count() <= MAX_NAME)
                .filter_map(|(id, v)| {
                    Some((
                        id.clone(),
                        if legacy_private {
                            "approval"
                        } else {
                            pick(v, &["approval", "auto", "full_access"])?
                        },
                    ))
                })
                .take(MAX_PROFILES)
                .collect(),
            chart_lens: ui["chartLens"]
                .as_str()
                .and_then(crate::chart::Lens::from_id)
                .unwrap_or_default(),
            chart_series: crate::chart::Lens::ALL.map(|lens| {
                match ui["chartSeries"][lens.id()].as_array() {
                    Some(on) => crate::chart::Visible::from_ids(
                        &on.iter().filter_map(Value::as_str).collect::<Vec<_>>(),
                    ),
                    None => crate::chart::Visible::of(lens),
                }
            }),
            book_periods,
            pinned_books: Arc::new(
                ui["pinnedBooks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter(|k| is_book_key(k))
                    .map(str::to_owned)
                    .collect(),
            ),
            wallet_icons: Arc::new(
                ui["walletIcons"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(k, _)| is_book_key(k))
                    .filter_map(|(k, v)| {
                        let icon = serde_json::from_value(v.clone()).ok()?;
                        crate::wallets::icon::valid(icon).then(|| (k.clone(), icon))
                    })
                    .collect(),
            ),
            table_sorts,
            holdings_view: HoldingsView::from_json(&ui["holdingsView"]),
            overview_layout: crate::overview::grid::model::Layout::from_json(&ui["overviewLayout"]),
            last_route: doc["lastRoute"].as_str().and_then(route_root),
            launch_book: crate::onboarding::model::LaunchBook::from_json(&ui["launchBook"]),
            first_sync_done: ui["firstSyncDone"]
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(k, v)| is_book_key(k) && v.as_bool() == Some(true))
                .map(|(k, _)| (k.clone(), true))
                .take(MAX_BOOKS)
                .collect(),
            touch_id_asked: book_keys(&ui["touchIdAsked"]),
            touch_id_saved: book_keys(&ui["touchIdSaved"]),
            star_prompt: crate::star::Prompt::from_json(&ui["githubStarPrompt"]),
        }
    }

    /// The `ui` object and `lastRoute` this state writes (keys in a fixed order).
    pub fn write(&self, doc: &mut Map<String, Value>) {
        let mut ui = Map::new();
        let s = |v: &str| Value::String(v.to_owned());
        if let Some(lang) = self.lang {
            ui.insert("lang".into(), s(lang.code()));
        }
        ui.insert(
            "currency".into(),
            s(if self.currency == Currency::Fiat {
                "eur"
            } else {
                "btc"
            }),
        );
        ui.insert(
            "theme".into(),
            s(match self.theme {
                ThemeMode::System => "system",
                ThemeMode::Light => "light",
                ThemeMode::Dark => "dark",
            }),
        );
        ui.insert(
            "privacyMode".into(),
            s(match self.privacy {
                Privacy::Normal => "normal",
                Privacy::HideAmounts => "hideAmounts",
                Privacy::HideAll => "hideAll",
            }),
        );
        ui.insert("hideAmountsOnUnlock".into(), self.hide_on_unlock.into());
        ui.insert("clearClipboard".into(), self.clear_clipboard.into());
        ui.insert(
            "desktopNotifications".into(),
            self.desktop_notifications.into(),
        );
        ui.insert(
            "hideAmountsWhileScreenShared".into(),
            self.hide_on_screen_share.into(),
        );
        ui.insert(
            BACKUP_SETTING.into(),
            self.exclude_unencrypted_backups.into(),
        );
        ui.insert(
            "appScale".into(),
            json!((f64::from(self.scale) * 100.0).round() / 100.0),
        );
        ui.insert(
            "explorerSettings".into(),
            json!({"publicFallbacksAllowed": self.explorer_fallbacks_allowed}),
        );
        let l = &self.lock;
        ui.insert(
            "appLockPolicy".into(),
            json!({
                "autoLockWhenIdle": l.auto_lock,
                "idleMinutes": l.idle_minutes,
                "requirePassphraseOnLaunch": l.require_on_launch,
                "lockOnWindowClose": l.lock_on_close,
                "lockOnSleep": l.lock_on_sleep,
            }),
        );
        ui.remove("assistantPrivateSharing");
        ui.insert("aiFeaturesEnabled".into(), self.ai_features.into());
        ui.insert("developerToolsEnabled".into(), self.developer_tools.into());
        ui.insert("preAlphaBannerVisible".into(), self.alpha_visible.into());
        if let Some(section) = self
            .settings_section
            .and_then(|i| crate::settings::SECTIONS.get(i))
        {
            ui.insert("settingsSection".into(), section.slug.into());
        } else {
            ui.remove("settingsSection");
        }
        ui.insert("navCollapsed".into(), self.nav_collapsed.into());
        ui.insert("sidebarWidth".into(), self.sidebar_width.into());
        ui.insert("hideInBackground".into(), self.hide_in_background.into());
        ui.insert("excludeCaptureWindows".into(), self.exclude_capture.into());
        ui.insert("walletKeyExposure".into(), self.wallet_key_exposure.into());
        ui.insert("walletLiveUpdates".into(), json!(self.live_updates));
        ui.insert("coreConnections".into(), json!(self.core_connections));
        ui.insert(
            "assistantModelSelection".into(),
            self.model_selection.as_ref().map_or(Value::Null, |(p, m)| {
                let mut v = json!({"provider": p, "model": m});
                if let Some((kind, url)) = &self.model_selection_row {
                    v["kind"] = json!(kind);
                    v["baseUrl"] = json!(url);
                }
                v
            }),
        );
        ui.insert(
            "assistantModelFavorites".into(),
            Value::Array(
                self.model_favorites
                    .iter()
                    .map(|(p, m)| json!({"provider": p, "model": m}))
                    .collect(),
            ),
        );
        ui.insert("assistantDockPosition".into(), s(self.dock_position));
        ui.insert("assistantClosedBar".into(), s(self.closed_bar));
        ui.insert("externalAgentHost".into(), s(self.agent_host));
        ui.insert(
            "assistantPanelOpen".into(),
            self.assistant_panel_open.into(),
        );
        ui.insert("rightPanelOpen".into(), self.right_panel_open.into());
        ui.insert(
            "sidePanelWidth".into(),
            json!(self.side_panel_width.round() as i64),
        );
        ui.insert(
            "assistantDefaultPermissionMode".into(),
            s(self.permission_mode),
        );
        ui.insert(
            "assistantProviderToolProfiles".into(),
            json!(self.tool_profiles),
        );
        ui.insert(
            "assistantChatPermissionModes".into(),
            json!(self.chat_modes),
        );
        ui.insert("chartLens".into(), json!(self.chart_lens.id()));
        let series: Map<String, Value> = crate::chart::Lens::ALL
            .into_iter()
            .zip(&self.chart_series)
            .map(|(lens, on)| (lens.id().into(), json!(on.ids())))
            .collect();
        ui.insert("chartSeries".into(), Value::Object(series));
        ui.insert("bookChartPeriods".into(), json!(self.book_periods));
        ui.insert("pinnedBooks".into(), json!(&*self.pinned_books));
        ui.insert("walletIcons".into(), json!(&*self.wallet_icons));
        let mut sorts = Map::new();
        for (table, sort) in &self.table_sorts {
            let v = sort.as_ref().map_or(
                Value::Null,
                |s| json!({"key": s.key, "direction": if s.desc { "desc" } else { "asc" }}),
            );
            sorts.insert((*table).to_owned(), v);
        }
        ui.insert("tableSorts".into(), Value::Object(sorts));
        ui.insert(
            "launchBook".into(),
            self.launch_book
                .as_ref()
                .map_or(Value::Null, |i| i.to_json()),
        );
        let synced: BTreeMap<_, _> = self
            .first_sync_done
            .iter()
            .filter(|(k, _)| is_book_key(k))
            .collect();
        ui.insert("firstSyncDone".into(), json!(synced));
        ui.insert("touchIdAsked".into(), json!(self.touch_id_asked));
        ui.insert("touchIdSaved".into(), json!(self.touch_id_saved));
        ui.insert("githubStarPrompt".into(), self.star_prompt.to_json());
        ui.insert("holdingsView".into(), self.holdings_view.to_json());
        ui.insert("overviewLayout".into(), self.overview_layout.to_json());
        doc.insert("ui".into(), Value::Object(ui));
        match &self.last_route {
            Some(r) => doc.insert("lastRoute".into(), s(r)),
            None => doc.remove("lastRoute"),
        };
    }
}

/// A saved list of book keys, oldest first: only well-formed ones, each once, the newest
/// `MAX_BOOKS` kept.
fn book_keys(v: &Value) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for k in v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|k| is_book_key(k))
    {
        keys.retain(|x| x != k);
        keys.push(k.to_owned());
    }
    let excess = keys.len().saturating_sub(MAX_BOOKS);
    keys.drain(..excess);
    keys
}

/// `db#<16 hex>`: the book key the per-book maps use (a hash, so no path is stored).
pub fn is_book_key(k: &str) -> bool {
    k.strip_prefix("db#")
        .is_some_and(|h| h.len() == 16 && h.chars().all(|c| c.is_ascii_hexdigit()))
}

/// The book key of a data root: FNV-1a 64 of its path, as `db#<hex>` (`bookIdentityKey`).
pub fn book_key(data_root: Option<&std::path::Path>) -> String {
    let text = data_root.map(|p| p.to_string_lossy()).unwrap_or_default();
    preference_key(text.as_bytes())
}

pub(super) fn pin_key(root: Option<&Path>, profile: &str) -> String {
    let path = root
        .map(Path::as_os_str)
        .unwrap_or_default()
        .as_encoded_bytes();
    preference_key(path.iter().chain([&0]).chain(profile.as_bytes()))
}

/// A wallet of a book (`Shell::book`), without either's name.
pub fn wallet_key(book: &str, wallet: &str) -> String {
    preference_key(book.as_bytes().iter().chain([&0]).chain(wallet.as_bytes()))
}

fn preference_key<'a>(bytes: impl IntoIterator<Item = &'a u8>) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("db#{h:016x}")
}

/// The first segment of a route path (`/connections/abc?x` → `/connections`): ids, queries and
/// fragments (which can name transactions) never reach the file.
pub fn route_root(route: &str) -> Option<String> {
    let path = route.split(['?', '#']).next()?;
    let seg = path.strip_prefix('/')?.split('/').next()?;
    (!seg.is_empty() && seg.len() <= 40 && seg.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
        .then(|| format!("/{seg}"))
}

// ---- Migrations ---------------------------------------------------------------------------------

/// What loading made of the file.
#[derive(Debug, Default, PartialEq)]
pub struct Migrated {
    /// The document in the current schema (an object; `{}` when unusable).
    pub doc: Value,
    /// The file is not in the current schema: write the migrated one back.
    pub rewrite: bool,
    /// A newer app wrote it: read what we know, never write over it.
    pub read_only: bool,
}

/// One migration per schema version, from that version to the next (`MIGRATIONS[v]` takes a
/// version-`v` document). Add one and bump `SCHEMA_VERSION` to change the shape.
type Migration = fn(Value, Option<&Path>) -> Value;
const MIGRATIONS: [Migration; SCHEMA_VERSION as usize] = [from_v0, from_v1];

/// v0: a `kb.ui`-shaped object without `schemaVersion` (flat, or zustand's
/// `{"state": {...}, "version": n}` envelope). Applies the web's own legacy merges (the hide
/// boolean → privacy mode, the two old panel widths → one, `overviewChartPeriods` →
/// `bookChartPeriods`) and drops what never belongs on disk (`notifications`, `identity`).
fn from_v0(raw: Value, _: Option<&Path>) -> Value {
    let mut ui = match raw.get("state") {
        Some(Value::Object(s)) => s.clone(),
        _ => raw.as_object().cloned().unwrap_or_default(),
    };
    if !ui.contains_key("privacyMode")
        && ui.get("hideSensitive").and_then(Value::as_bool) == Some(true)
    {
        ui.insert("privacyMode".into(), "hideAmounts".into());
    }
    if !ui.contains_key("sidePanelWidth") {
        let legacy = ["detailPanelWidth", "assistantPanelWidth"]
            .iter()
            .filter_map(|k| ui.get(*k).and_then(Value::as_f64))
            .filter(|x| x.is_finite())
            .reduce(f64::max);
        if let Some(w) = legacy {
            ui.insert("sidePanelWidth".into(), json!(w));
        }
    }
    if !ui.contains_key("bookChartPeriods")
        && let Some(p) = ui.get("overviewChartPeriods").cloned()
    {
        ui.insert("bookChartPeriods".into(), p);
    }
    for gone in [
        "notifications",
        "identity",
        "hideSensitive",
        "detailPanelWidth",
        "assistantPanelWidth",
        "overviewChartPeriods",
        "assistantChatPermissionModes",
        "sourceFundsDrafts",
        "firstSyncDone",
    ] {
        ui.remove(gone);
    }
    let last_route = ui.remove("lastRoute");
    let mut doc = json!({"schemaVersion": 1, "ui": Value::Object(ui)});
    if let Some(r) = last_route {
        doc["lastRoute"] = r;
    }
    doc
}

/// Discard cached identities even if the cached encryption flag is stale.
fn from_v1(mut doc: Value, root: Option<&Path>) -> Value {
    doc["schemaVersion"] = json!(2);
    let Some(ui) = doc["ui"].as_object_mut() else {
        return doc;
    };
    let old = ui.remove("identity").unwrap_or(Value::Null);
    ui.remove("launchBook");
    let label = |k: &str| {
        old[k]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 200)
    };
    let mut synced = ui
        .remove("firstSyncDone")
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    if let (Some(name), Some(workspace)) = (label("name"), label("workspace")) {
        let target = match &old["importedProject"] {
            Value::Null => Some("launch"),
            project => project["bookKey"].as_str().filter(|k| is_book_key(k)),
        };
        if let Some(target) = target {
            ui.insert(
                "launchBook".into(),
                json!({
                    "target": target,
                    "encrypted": old["encrypted"] == true || old["databaseMode"] == "sqlcipher",
                    "customBackend": old["backendSetupMode"] == "custom",
                }),
            );
            // Only the remembered default book can be matched to a legacy name key.
            let profile = label("profile").unwrap_or(name);
            if target == "launch"
                && synced.get(&format!("id:{workspace}/{profile}")) == Some(&Value::Bool(true))
            {
                synced.insert(book_key(root), Value::Bool(true));
            }
        }
    }
    synced.retain(|key, done| is_book_key(key) && *done == true);
    ui.insert("firstSyncDone".into(), Value::Object(synced));
    doc
}

/// Brings any file's JSON to the current schema.
pub fn migrate(root: Option<&Path>, raw: Option<Value>) -> Migrated {
    let Some(raw) = raw.filter(Value::is_object) else {
        return Migrated {
            doc: json!({}),
            rewrite: false,
            read_only: false,
        };
    };
    // `!(v >= n)` style: a missing or non-numeric version is the oldest.
    let version = raw
        .get("schemaVersion")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if version > SCHEMA_VERSION {
        return Migrated {
            doc: raw,
            rewrite: false,
            read_only: true,
        };
    }
    let mut doc = raw;
    for step in &MIGRATIONS[version as usize..] {
        doc = step(doc, root);
    }
    if !doc["ui"].is_object() {
        doc["ui"] = json!({});
    }
    Migrated {
        doc,
        rewrite: version < SCHEMA_VERSION,
        read_only: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(p: &UiPrefs) -> UiPrefs {
        let mut doc = Map::new();
        doc.insert("schemaVersion".into(), json!(SCHEMA_VERSION));
        p.write(&mut doc);
        UiPrefs::read(&Value::Object(doc))
    }

    #[test]
    fn legacy_private_caps_saved_chats_and_the_default() {
        let p = UiPrefs::read(
            &json!({"ui":{"assistantPrivateSharing":true,"assistantDefaultPermissionMode":"full_access","assistantChatPermissionModes":{"saved":"full_access"}}}),
        );
        assert_eq!(p.permission_mode, "approval");
        assert_eq!(p.chat_modes["saved"], "approval");
        assert_eq!(roundtrip(&p).permission_mode, "approval");
    }

    #[test]
    fn every_field_round_trips() {
        let mut p = UiPrefs {
            lang: Some(Lang::De),
            currency: Currency::Fiat,
            theme: ThemeMode::Light,
            privacy: Privacy::HideAll,
            hide_on_unlock: true,
            clear_clipboard: false,
            desktop_notifications: true,
            hide_on_screen_share: false,
            exclude_unencrypted_backups: false,
            scale: 1.15,
            explorer_fallbacks_allowed: false,
            lock: LockPolicy {
                auto_lock: true,
                idle_minutes: 15,
                require_on_launch: true,
                lock_on_close: true,
                lock_on_sleep: true,
            },
            ai_features: false,
            developer_tools: true,
            alpha_visible: false,
            settings_section: Some(crate::settings::SECURITY),
            nav_collapsed: true,
            sidebar_width: 310,
            hide_in_background: true,
            exclude_capture: true,
            wallet_key_exposure: true,
            live_updates: [("wallet-1".to_owned(), "a1".repeat(32))].into(),
            core_connections: [("aa".repeat(32), "bc".repeat(32))].into(),
            model_selection: Some(("ollama".into(), "qwen3.6:35b".into())),
            model_selection_row: Some(("local".into(), "http://localhost:11434/v1".into())),
            model_favorites: vec![("claude".into(), "default".into())],
            dock_position: "center",
            closed_bar: "launcher",
            assistant_panel_open: true,
            right_panel_open: true,
            side_panel_width: 720.0,
            permission_mode: "approval",
            agent_host: "vscode",
            tool_profiles: [("ollama".to_owned(), "core".to_owned())].into(),
            chat_modes: [("chat-1".to_owned(), "full_access")].into(),
            chart_lens: crate::chart::Lens::Price,
            chart_series: [
                crate::chart::Visible {
                    price: true,
                    events: false,
                    ..crate::chart::Visible::of(crate::chart::Lens::Balance)
                },
                crate::chart::Visible {
                    basis: false,
                    ..crate::chart::Visible::of(crate::chart::Lens::Price)
                },
            ],
            book_periods: [(
                book_key(Some(std::path::Path::new("/b"))),
                "2024".to_owned(),
            )]
            .into(),
            table_sorts: BTreeMap::new(),
            holdings_view: HoldingsView {
                layout: crate::overview::holdings_model::Layout::Trend,
                sort: crate::overview::holdings_model::Sort::Name,
                empty: crate::overview::holdings_model::Empty::Show,
                rails: vec![crate::overview::holdings_model::Group::Liquid],
                limit: 0,
            },
            overview_layout: {
                use crate::overview::grid::model::{Layout, Size, WidgetId};
                let mut l = Layout::default();
                l.add(WidgetId::Assets, Size::Small);
                l.remove(WidgetId::Stats);
                l.set_size(WidgetId::Chart, Size::Large);
                l.move_to(WidgetId::TaxYear, 0);
                l
            },
            last_route: Some("/connections".into()),
            launch_book: Some(
                crate::onboarding::model::Identity {
                    name: "Private".into(),
                    workspace: "My Books".into(),
                    profile: "Private".into(),
                    country: "AT".into(),
                    encrypted: true,
                    imported: Some(book_key(Some(std::path::Path::new("/b")))),
                    ..Default::default()
                }
                .launch_book(),
            ),
            first_sync_done: [(book_key(None), true)].into(),
            pinned_books: Arc::new([pin_key(Some(Path::new("/b")), "private-id")].into()),
            wallet_icons: Arc::new([(wallet_key("/b|w|p", "private-id"), [6, 5])].into()),
            touch_id_asked: [book_key(Some(std::path::Path::new("/books/a/data")))].into(),
            touch_id_saved: [book_key(Some(std::path::Path::new("/books/b/data")))].into(),
            star_prompt: crate::star::Prompt {
                days: 6,
                last_day: Some(20_419),
                done: true,
            },
        };
        p.table_sorts.insert(
            "wallets",
            Some(Sort {
                key: "balance".into(),
                desc: true,
            }),
        );
        p.table_sorts.insert("transactions", None);
        p.table_sorts.insert(
            "review",
            Some(Sort {
                key: "date".into(),
                desc: false,
            }),
        );
        assert_eq!(roundtrip(&p), p);
    }

    #[test]
    fn pins_are_private_and_scoped_to_the_data_root_and_book() {
        let root = Some(Path::new("/private-set"));
        let key = pin_key(root, "profile-id");
        assert_ne!(key, pin_key(Some(Path::new("/other")), "profile-id"));
        assert_ne!(key, pin_key(root, "another-id"));
        let prefs = UiPrefs::read(&json!({"ui": {"pinnedBooks": [
            key, key, "/private-set", "profile-id", null
        ]}}));
        let mut doc = Map::new();
        prefs.write(&mut doc);
        assert_eq!(doc["ui"]["pinnedBooks"], json!([key]));
        assert_eq!(roundtrip(&prefs), prefs);
    }

    /// A position outside the lists would have no picture to draw.
    #[test]
    fn a_wallet_icon_is_read_only_with_a_private_key_and_a_known_picture() {
        let key = wallet_key("/private-set|w|p", "savings");
        let icons = json!({&key: [6, 5], "savings": [0, 0], (wallet_key("b", "x")): [7, 0],
            (wallet_key("b", "y")): [0, 6], (wallet_key("b", "z")): "vault"});
        let prefs = UiPrefs::read(&json!({"ui": {"walletIcons": icons}}));
        assert_eq!(*prefs.wallet_icons, [(key, [6, 5])].into());
    }

    /// The model choice's row (kind and endpoint) is read only whole and only beside a valid
    /// choice; a choice saved without one (an earlier build) keeps its name and model.
    #[test]
    fn the_choice_s_row_is_read_only_whole() {
        let read = |sel: Value| {
            let p =
                UiPrefs::read(&json!({"schemaVersion": 1, "ui": {"assistantModelSelection": sel}}));
            (p.model_selection, p.model_selection_row)
        };
        let pair = Some(("work".to_owned(), "m".to_owned()));
        assert_eq!(
            read(json!({"provider": "work", "model": "m"})),
            (pair.clone(), None)
        );
        assert_eq!(
            read(json!({"provider": "work", "model": "m", "kind": "remote",
                "baseUrl": "https://a.example/v1"})),
            (
                pair.clone(),
                Some(("remote".to_owned(), "https://a.example/v1".to_owned()))
            )
        );
        assert_eq!(
            read(json!({"provider": "work", "model": "m", "kind": "remote"})),
            (pair, None)
        );
        assert_eq!(
            read(json!({"provider": "", "model": "m", "kind": "remote", "baseUrl": "https://a"})),
            (None, None)
        );
    }

    #[test]
    fn invalid_fields_fall_back_alone() {
        let doc = json!({"schemaVersion": 1, "ui": {
            "theme": "purple", "lang": "fr", "currency": 3, "appScale": 7, "privacyMode": "everything",
            "clearClipboard": "yes", "desktopNotifications": "true", "navCollapsed": 1,
            "sidePanelWidth": 99999, "assistantDockPosition": "top", "assistantClosedBar": null, "externalAgentHost": "zed",
            "assistantDefaultPermissionMode": "root", "assistantModelSelection": {"provider": "", "model": "m"},
            "assistantModelFavorites": [{"provider": "a", "model": "b"}, {"provider": "a", "model": "b"}, 5, {"provider": "x"}],
            "assistantProviderToolProfiles": {"a": "full", "b": "everything", "": "core"},
            "appLockPolicy": {"autoLockWhenIdle": true, "idleMinutes": 0},
            "bookChartPeriods": {"db#0123456789abcdef": "1y", "db#0123456789abcde0": "forever", "/home/me": "all"},
            "tableSorts": {"wallets": {"key": "bogus", "direction": "asc"}, "transactions": {"key": "amount", "direction": "desc"}, "other": null},
            "developerToolsEnabled": true,
            "chartSeries": {"balance": "price", "price": ["price", "bogus", 4]},
            "holdingsView": {"layout": "grouped", "sort": "activity", "rails": [], "limit": 3, "empty": "hide"},
            "overviewLayout": {"version": 2, "tiles": [{"id": "flows", "size": "large"}, {"id": "chart", "size": "small"}, {"id": "ticker", "size": "medium"}, {"id": "flows", "size": "medium"}, 7]},
            "unknownField": {"deep": [1, 2, 3]},
        }, "lastRoute": "/transactions?tx=abc", "window": "nope"});
        let p = UiPrefs::read(&doc);
        let d = UiPrefs::default();
        assert_eq!(
            (p.theme, p.lang, p.currency, p.privacy),
            (d.theme, d.lang, d.currency, d.privacy)
        );
        assert_eq!(
            p.scale, 1.2,
            "out-of-range scales clamp, as normalizeAppScale does"
        );
        assert!(p.clear_clipboard && !p.desktop_notifications && !p.nav_collapsed);
        assert!(!p.wallet_key_exposure);
        assert_eq!(p.side_panel_width, SIDE_PANEL_MAX_WIDTH);
        assert_eq!(
            (
                p.dock_position,
                p.closed_bar,
                p.permission_mode,
                p.agent_host
            ),
            ("right", "hidden", "auto", "claude_code")
        );
        assert_eq!(p.model_selection, None);
        assert_eq!(p.model_favorites, vec![("a".to_owned(), "b".to_owned())]);
        assert_eq!(
            p.tool_profiles,
            [("a".to_owned(), "full".to_owned())].into()
        );
        assert_eq!(
            p.lock,
            LockPolicy {
                auto_lock: true,
                ..LockPolicy::default()
            }
        );
        assert_eq!(
            p.book_periods,
            [("db#0123456789abcdef".to_owned(), "1year".to_owned())].into()
        );
        // A chart view's unreadable switches are its default ones; unknown names switch nothing.
        assert_eq!(p.chart_series[0], d.chart_series[0]);
        assert_eq!(p.chart_series[1].ids(), ["price"]);
        assert_eq!(p.table_sorts.len(), 1);
        assert_eq!(
            p.table_sorts["transactions"],
            Some(Sort {
                key: "amount".into(),
                desc: true
            })
        );
        assert!(p.developer_tools);
        // Each holdings field alone: a dropped layout, an emptied rail filter and an unknown
        // limit take their defaults; the valid sort and empty mode stay.
        let hv = &p.holdings_view;
        assert_eq!(
            (hv.layout, hv.sort, hv.empty, hv.limit),
            (
                d.holdings_view.layout,
                crate::overview::holdings_model::Sort::Activity,
                crate::overview::holdings_model::Empty::Hide,
                8
            )
        );
        assert_eq!(hv.rails, d.holdings_view.rails);
        // The overview layout tile by tile: the valid one stays, a size the widget does not
        // come in becomes its default, unknown widgets and repeats are dropped.
        {
            use crate::overview::grid::model::{Size, WidgetId};
            let l = &p.overview_layout;
            assert_eq!(l.len(), 2);
            assert_eq!(l.size_of(WidgetId::Flows), Some(Size::Large));
            assert_eq!(
                l.size_of(WidgetId::Chart),
                Some(WidgetId::Chart.default_size())
            );
        }
        // The free grid's document (version 1) keeps what was shown, in reading order.
        {
            use crate::overview::grid::model::WidgetId;
            let old = json!({"ui": {"overviewLayout": {"version": 1, "widgets": [
                {"id": "flows", "x": 0, "y": 60, "w": 12, "h": 8, "visible": true},
                {"id": "stats", "x": 0, "y": 0, "w": 12, "h": 4, "visible": false},
                {"id": "recent", "x": 0, "y": 10, "w": 4, "h": 20, "visible": true}]}}});
            let l = UiPrefs::read(&old).overview_layout;
            assert!(!l.contains(WidgetId::Stats));
            assert!(l.index_of(WidgetId::Recent) < l.index_of(WidgetId::Flows));
        }
        assert_eq!(
            UiPrefs::read(&json!({"ui": {"overviewLayout": "grid"}})).overview_layout,
            d.overview_layout
        );
        assert_eq!(p.last_route.as_deref(), Some("/transactions"));
    }

    #[test]
    fn hide_on_unlock_raises_privacy_at_launch() {
        let p =
            UiPrefs::read(&json!({"ui": {"privacyMode": "normal", "hideAmountsOnUnlock": true}}));
        assert_eq!(p.privacy, Privacy::HideAmounts);
        let p =
            UiPrefs::read(&json!({"ui": {"privacyMode": "hideAll", "hideAmountsOnUnlock": true}}));
        assert_eq!(p.privacy, Privacy::HideAll);
    }

    #[test]
    fn migrates_a_kb_ui_blob() {
        // The web store's localStorage envelope, from before privacy modes and one panel width.
        let raw = json!({"state": {
            "theme": "light", "hideSensitive": true, "detailPanelWidth": 700, "assistantPanelWidth": 520,
            "overviewChartPeriods": {"db#0123456789abcdef": "all"},
            "notifications": [{"title": "Sync failed", "body": "secret-ish"}],
            "identity": {"name": "My Books", "importedProject": {"dataRoot": "/Users/me/x"}},
        }, "version": 2});
        let m = migrate(None, Some(raw));
        assert!(m.rewrite && !m.read_only);
        assert_eq!(m.doc["schemaVersion"], SCHEMA_VERSION);
        assert!(
            m.doc["ui"].get("notifications").is_none() && m.doc["ui"].get("identity").is_none()
        );
        let p = UiPrefs::read(&m.doc);
        assert_eq!(
            (p.theme, p.privacy, p.side_panel_width),
            (ThemeMode::Light, Privacy::HideAmounts, 700.0)
        );
        assert_eq!(p.book_periods["db#0123456789abcdef"], "all");
    }

    #[test]
    fn legacy_sync_marker_follows_only_the_launch_root_and_invalid_imports_reopen_nothing() {
        let root = Some(Path::new("/example/data"));
        let mut old = json!({"schemaVersion":1, "ui":{
            "identity":{"name":"Personal","workspace":"Group","profile":"Book"},
            "firstSyncDone":{"id:Group/Book":true,"id:Other/Old":true}
        }});
        for launch in [None, root] {
            let prefs = UiPrefs::read(&migrate(launch, Some(old.clone())).doc);
            let id = prefs.launch_book.unwrap().resume();
            assert!(id.imported.is_none());
            assert_eq!(prefs.first_sync_done, [(book_key(launch), true)].into());
        }
        old["ui"]["identity"]["importedProject"] = json!({"dataRoot":"/invalid"});
        let prefs = UiPrefs::read(&migrate(root, Some(old)).doc);
        assert!(prefs.launch_book.is_none() && prefs.first_sync_done.is_empty());
    }

    #[test]
    fn current_files_load_without_rewrite_and_newer_ones_stay_untouched() {
        let m = migrate(
            None,
            Some(json!({"schemaVersion": SCHEMA_VERSION, "ui": {"theme": "light"}})),
        );
        assert!(!m.rewrite && !m.read_only);
        assert_eq!(UiPrefs::read(&m.doc).theme, ThemeMode::Light);
        let m = migrate(
            None,
            Some(json!({"schemaVersion": 99, "ui": {"theme": "light", "newThing": 1}})),
        );
        assert!(m.read_only && !m.rewrite);
        assert_eq!(UiPrefs::read(&m.doc).theme, ThemeMode::Light);
        // Not an object, or a broken `ui`: defaults.
        assert_eq!(migrate(None, Some(json!([1, 2]))).doc, json!({}));
        assert_eq!(
            UiPrefs::read(&migrate(None, Some(json!({"schemaVersion": 1, "ui": 5}))).doc),
            UiPrefs::default()
        );
    }

    #[test]
    fn written_files_hold_no_paths_or_ids() {
        let mut p = UiPrefs::default();
        p.book_periods.insert(
            book_key(Some(std::path::Path::new("/Users/me/secret-book"))),
            "all".into(),
        );
        p.last_route = route_root("/connections/0f6c-wallet-id");
        let mut doc = Map::new();
        p.write(&mut doc);
        let text = serde_json::to_string(&doc).unwrap();
        assert!(
            !text.contains("secret-book")
                && !text.contains("wallet-id")
                && !text.contains("/Users")
        );
    }
}
