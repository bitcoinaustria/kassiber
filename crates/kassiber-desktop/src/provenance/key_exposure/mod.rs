//! Key exposure (`/key-exposure`): the book's own Bitcoin addresses flagged for address reuse
//! and for public keys already on chain, after [Keyhole](https://github.com/callebtc/keyhole).
//! It renders `ui.reports.key_exposure` (docs/reference/key-exposure.md), a local read of the
//! history wallet sync already stored: nothing here derives addresses or contacts a server. None
//! of what this page shows reaches the assistant; it reads the report's redacted counts through
//! its own tool (`ui_reports_key_exposure`) and sees the page as `/key-exposure`.
//!
//! The read follows Privacy Mirror's (`super::mirror`): it carries the book's `expected_scope`,
//! reads again on every mount and book refresh cycle, retries a failed read before it shows an
//! error, and takes an answer only for the read it holds the ticket of ([`App::send_ticket`]):
//! a newer read, a book change or a reset drops the ticket and with it the older answer.

mod map;
pub mod scenes;
mod view;

use std::collections::HashSet;

use rune::{KeyEvent, Tx};
use serde_json::{Value, json};

use crate::app::{App, Reply};

pub(crate) use map::{ink, risk_label};
pub use view::view;

pub const ROUTE: &str = "/key-exposure";

/// Rows drawn at first and added by each "Show more" (the report lists every address).
pub const PAGE: usize = 100;

#[derive(Default)]
pub struct State {
    /// The book scope the page is mounted for (`None` while away from the route).
    pub mounted_for: Option<String>,
    /// The book scope the cached report and reads belong to (kept while away).
    pub book: Option<String>,
    pub payload: Option<Value>,
    /// The current read is in flight or waiting for its retry.
    pub loading: bool,
    /// The read failed after its retries.
    pub error: Option<String>,
    /// The claim on the answer of the current read; a newer read or a book change replaces or
    /// drops it, and the older answer reaches nobody.
    pub ticket: Option<crate::app::Ticket>,
    /// Failed attempts of the current read, and when the next retry goes out (`app.clock`).
    pub failures: u32,
    pub retry_at: Option<f64>,
    /// The book refresh cycle (`app.book_generation`) the payload belongs to.
    pub seen_generation: u64,
    /// The kind the list is narrowed to (a legend entry's press).
    pub filter: Option<Filter>,
    /// The full list is open in place of the map.
    pub list: bool,
    /// The list also shows empty addresses (by default it lists funded ones only).
    pub show_empty: bool,
    /// Keyhole's "Count Taproot keys as exposed" switched off: the report counts a Taproot key
    /// as public only once its address is spent from. A choice for the session, kept across
    /// pages and books.
    pub taproot_hidden: bool,
    /// Open disclosures: `why`, `addr-<network>:<script>` for an expanded address, and
    /// `key-addr-…` for its public key.
    pub open: HashSet<String>,
    /// Rows drawn (grows by [`PAGE`]); 0 means the first page.
    pub shown: usize,
    /// The copy button showing its check, and until when.
    pub copied: Option<(String, f64)>,
    /// The address picked on the coin map (its row id), outlined there.
    pub selected: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    Exposed,
    Kind(Risk),
}

/// How exposed an address's key is, for the coin map: the four funded kinds (in the bar) and
/// the two empty ones. `Revealed` is fixable by moving the coins; `ByType` (Taproot, bare
/// keys) only by leaving that script type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Risk {
    Revealed,
    ByType,
    ReusedHidden,
    Safe,
    EmptyReused,
    EmptyClean,
}

impl Risk {
    /// The funded kinds, in the bar's order, with the summary fields that total them.
    pub const FUNDED: [(Risk, &'static str); 4] = [
        (Risk::Revealed, "in_danger_spent"),
        (Risk::ByType, "in_danger_on_receive"),
        (Risk::ReusedHidden, "reused_funded"),
        (Risk::Safe, "clean_funded"),
    ];
    #[cfg(test)]
    pub const ALL: [Risk; 6] = [
        Risk::Revealed,
        Risk::ByType,
        Risk::ReusedHidden,
        Risk::Safe,
        Risk::EmptyReused,
        Risk::EmptyClean,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Risk::Revealed => "revealed",
            Risk::ByType => "byType",
            Risk::ReusedHidden => "reusedHidden",
            Risk::Safe => "safe",
            Risk::EmptyReused => "emptyReused",
            Risk::EmptyClean => "emptyClean",
        }
    }

    pub fn funded(self) -> bool {
        !matches!(self, Risk::EmptyReused | Risk::EmptyClean)
    }
}

/// An address's [`Risk`], from its status, exposure and funded outputs.
pub fn risk(a: &Value) -> Risk {
    let get = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or("");
    match get("status") {
        "in_danger" if get("exposure") == "on_receive" => Risk::ByType,
        "in_danger" => Risk::Revealed,
        "reused_funded" => Risk::ReusedHidden,
        "reused" => Risk::EmptyReused,
        _ if a
            .get("funded_output_count")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            > 0 =>
        {
            Risk::Safe
        }
        _ => Risk::EmptyClean,
    }
}

/// A square opens evidence directly, independent of list pagination.
pub fn select(app: &mut App, id: &str) {
    if app.route.path() != ROUTE || app.locked || app.prefs.hide_sensitive() {
        return;
    }
    let s = st(app);
    s.open.remove("proof-key");
    // Every address's evidence has the same copy buttons; a check belongs to the one copied.
    s.copied = None;
    s.selected = Some(id.to_owned());
}

pub fn dismiss(app: &mut App) {
    let s = st(app);
    s.selected = None;
    s.open.remove("proof-key");
    s.open.remove("why");
}

impl State {
    /// Nothing of the old book stays (its read's ticket goes with it, so the answer is
    /// dropped). The Taproot choice is the user's, not the book's.
    pub fn reset_for_another_book(&mut self) {
        *self = State {
            taproot_hidden: self.taproot_hidden,
            ..State::default()
        };
    }
}

fn st(app: &mut App) -> &mut State {
    &mut app.provenance.key_exposure
}

fn scope_key(app: &App) -> String {
    app.expected_scope().to_string()
}

/// Starts a fresh read (a mount, a refresh press, a refresh cycle); an older read still in
/// flight is superseded and its answer dropped.
fn load(app: &mut App) {
    if app.locked {
        return;
    }
    let scope = app.expected_scope();
    dismiss(app);
    {
        let s = st(app);
        s.failures = 0;
        s.retry_at = None;
    }
    send_read(app, scope);
}

fn send_read(app: &mut App, scope: Value) {
    let args = json!({
        "expected_scope": scope,
        "taproot_hidden": app.provenance.key_exposure.taproot_hidden,
    });
    let ticket = app.send_ticket(
        "ui.reports.key_exposure",
        args,
        "provenance.key_exposure.report",
    );
    let s = st(app);
    s.ticket = Some(ticket);
    s.loading = true;
}

/// The refresh button and the error state's retry: disabled while a read is fetching.
fn refresh(app: &mut App) {
    if !app.provenance.key_exposure.loading {
        load(app);
    }
}

pub fn is_open(app: &App, k: &str) -> bool {
    app.provenance.key_exposure.open.contains(k)
}

pub fn toggle(app: &mut App, k: &str) {
    let o = &mut st(app).open;
    if !o.remove(k) {
        o.insert(k.to_owned());
    }
}

/// The full list is built only on request. Escape or **Overview** returns to
/// the map.
fn open_list(app: &mut App, tx: &mut Tx, filter: Option<Filter>) {
    if app.route.path() != ROUTE || app.locked || app.provenance.key_exposure.list {
        return;
    }
    dismiss(app);
    let s = st(app);
    s.filter = filter;
    s.show_empty = filter.is_none();
    s.shown = 0;
    s.open.retain(|key| key.starts_with("ke-wallet-"));
    s.list = true;
    tx.scroll_to_instant("app-main", 0., 0.);
}

fn close_list(app: &mut App, tx: &mut Tx) {
    st(app).list = false;
    tx.scroll_to_instant("app-main", 0., 0.);
}

fn clear_filter(app: &mut App) {
    let s = st(app);
    s.filter = None;
    s.shown = 0;
}

/// "Show empty addresses" in the list's heading, and its "Hide".
pub fn toggle_empty(app: &mut App) {
    let s = st(app);
    s.show_empty = !s.show_empty;
    s.shown = 0;
}

/// Only a changed choice needs a fresh report. Re-selecting the active rule
/// must leave the current address and filters alone.
fn set_taproot_hidden(app: &mut App, hidden: bool) {
    let state = &app.provenance.key_exposure;
    if app.locked || state.loading || state.taproot_hidden == hidden {
        return;
    }
    let s = st(app);
    s.taproot_hidden = hidden;
    s.filter = None;
    s.selected = None;
    load(app);
}

/// The identity of an address row: one per network and locking script, as the report groups.
pub fn row_id(a: &Value) -> String {
    format!(
        "addr-{}:{}",
        a.get("network").and_then(Value::as_str).unwrap_or(""),
        a.get("script_pubkey").and_then(Value::as_str).unwrap_or("")
    )
}

/// The addresses of `payload` of kind `filter`; without one the funded addresses, and the
/// empty ones too with `show_empty`. In the report's order.
pub fn filtered(payload: &Value, filter: Option<Filter>, show_empty: bool) -> Vec<&Value> {
    payload
        .get("addresses")
        .and_then(Value::as_array)
        .map(|v| {
            v.iter()
                .filter(|a| {
                    let r = risk(a);
                    match filter {
                        Some(Filter::Exposed) => matches!(r, Risk::Revealed | Risk::ByType),
                        Some(Filter::Kind(kind)) => r == kind,
                        None => show_empty || r.funded(),
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The script type's display name: the standard's own abbreviation (`P2WPKH`).
pub fn script_label(code: &str) -> String {
    match code {
        c if c.starts_with("p2") && c.chars().all(|c| c.is_ascii_alphanumeric()) => {
            c.to_ascii_uppercase()
        }
        _ => crate::i18n::t("keyExposure:scriptOther"),
    }
}

/// An integer msat string as BTC (`₿0.00600000`), or None when absent or not an integer.
pub fn btc(msat: Option<&Value>) -> Option<String> {
    let s = msat?.as_str()?;
    let n: i128 = s.parse().ok()?;
    Some(crate::custody::model::msat_btc(n))
}

/// A long string shortened in the middle (`bc1qxy2k…x0wlh`), whole when it already fits.
pub fn middle(s: &str, head: usize, tail: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= head + tail + 1 {
        return s.to_owned();
    }
    let h: String = chars[..head].iter().collect();
    let t: String = chars[chars.len() - tail..].iter().collect();
    format!("{h}…{t}")
}

/// Mounts on arrival, on a book change, and re-reads on every book refresh cycle; fires a
/// pending retry.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    if app.route.path() != ROUTE {
        if app.provenance.key_exposure.mounted_for.is_some() {
            // Leaving keeps the cached report, but a return reads again; the page's own state
            // (disclosures, the filter, a pending retry) goes with it.
            let s = st(app);
            s.mounted_for = None;
            s.open.clear();
            s.filter = None;
            s.list = false;
            s.show_empty = false;
            s.shown = 0;
            s.copied = None;
            s.selected = None;
            if s.retry_at.take().is_some() {
                s.loading = false;
            }
        }
        return false;
    }
    if (app.locked || app.prefs.hide_sensitive()) && st(app).selected.is_some() {
        dismiss(app);
        return true;
    }
    if app.read("ui.profiles.snapshot").is_none() {
        return false;
    }
    let scope = scope_key(app);
    let generation = app.book_generation;
    let s = &app.provenance.key_exposure;
    if s.mounted_for.as_deref() != Some(scope.as_str()) {
        let same_book = s.book.as_deref() == Some(scope.as_str());
        let s = st(app);
        if !same_book {
            // Another book: nothing of the old one stays, and its reads still in flight are
            // dropped when they answer.
            s.reset_for_another_book();
        }
        let reuse =
            same_book && s.loading && s.retry_at.is_none() && s.seen_generation == generation;
        s.mounted_for = Some(scope.clone());
        s.book = Some(scope);
        s.seen_generation = generation;
        if !reuse {
            // A read of this book already in flight is shared.
            load(app);
        }
        return true;
    }
    if s.seen_generation != generation {
        // A book refresh cycle (a sync, a journal run, a write): re-read, keeping the report up.
        st(app).seen_generation = generation;
        load(app);
        return true;
    }
    if let Some(at) = s.retry_at {
        if app.clock >= at {
            st(app).retry_at = None;
            let scope = app.expected_scope();
            send_read(app, scope);
            return true;
        }
        tx.wake_after(std::time::Duration::from_secs_f64(
            (at - app.clock).max(0.05),
        ));
    }
    false
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    if tag != "provenance.key_exposure.report" {
        return;
    }
    let current = app
        .provenance
        .key_exposure
        .ticket
        .as_ref()
        .is_some_and(|t| t.answers(app));
    if !current {
        return;
    }
    if app.route.path() == ROUTE
        && r.error.is_none()
        && r.data["summary"]["address_count"].as_u64().unwrap_or(0) == 0
    {
        st(app).list = false;
    }
    let clock = app.clock;
    let s = st(app);
    s.ticket = None;
    match &r.error {
        Some(e) => {
            s.failures += 1;
            match crate::provenance::mirror::retry_delay(s.failures, &r.error_detail) {
                Some(delay) if s.mounted_for.is_some() => s.retry_at = Some(clock + delay),
                _ => {
                    s.loading = false;
                    s.failures = 0;
                    s.error = Some(e.clone());
                    // Keep the choice consistent with the report still on screen.
                    if let Some(p) = &s.payload {
                        s.taproot_hidden = p["options"]["taproot_exposed"] == false;
                    }
                }
            }
        }
        None => {
            s.loading = false;
            s.failures = 0;
            s.error = None;
            s.selected = None;
            s.payload = Some(r.data.clone()).filter(|v| v.is_object());
        }
    }
}

/// The page has no shortcuts of its own; disclosures toggle with Enter/Space as buttons do.
pub fn on_key(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    // An open dialog or menu takes Escape first.
    if ev.key != rune::Key::Escape
        || app.route.path() != ROUTE
        || app.locked
        || !app.provenance.key_exposure.list
        || app.shell.popup.is_some()
        || is_open(app, "why")
    {
        return false;
    }
    close_list(app, tx);
    true
}

/// Headless runs: mount and wait for the report (up to 30 s).
pub fn prime(app: &mut App) {
    let mut tx = Tx::default();
    poll(app, &mut tx);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        app.pump();
        let busy = app
            .pending
            .values()
            .any(|(tag, _, _)| tag.starts_with("provenance.key_exposure."));
        if !busy || std::time::Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taproot_choice_only_reloads_on_change_and_recovers_after_failure() {
        let size = (1120., 820.);
        let spec = rune::AppSpec::new(
            "Key exposure",
            size,
            crate::app::tests::quiet_app,
            |app: &App, cx| view(app, cx, &app.tk(), &mut vec![]),
        );
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.update(|a, _| {
            a.route = crate::app::Route(ROUTE.into());
            st(a).payload = Some(scenes::sample(false));
            st(a).filter = Some(Filter::Kind(Risk::ByType));
        });
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        rt.click("ke-taproot-receive");
        assert_eq!(st(&mut rt.state).filter, Some(Filter::Kind(Risk::ByType)));
        assert!(rt.state.pending.is_empty());
        rt.click("ke-taproot-spend");
        let a = &mut rt.state;
        assert!(st(a).taproot_hidden && st(a).loading);
        assert!(st(a).filter.is_none());
        assert_eq!(a.pending.len(), 1);
        let id = a.pending.keys().next().unwrap().clone();
        set_taproot_hidden(a, false);
        assert!(st(a).taproot_hidden && a.pending.len() == 1);
        crate::app::tests::drop_answers(a);
        crate::app::tests::refuse(a, &id, "scope_changed");
        a.pump();
        assert!(!st(a).taproot_hidden && !st(a).loading);
        assert!(st(a).error.is_some());
        assert!(st(a).payload.is_some());
    }

    #[test]
    fn dashboard_opens_evidence_or_a_focused_list_without_rereading() {
        let size = (1120., 820.);
        let spec = rune::AppSpec::new(
            "Key exposure",
            size,
            crate::app::tests::quiet_app,
            |app: &App, cx| {
                let mut layer = vec![];
                let page = view(app, cx, &app.tk(), &mut layer);
                rune::col().w_full().child(page).children(layer)
            },
        );
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.update(|a, _| {
            a.route = crate::app::Route(ROUTE.into());
            a.prefs.privacy = crate::app::Privacy::Normal;
            st(a).payload = Some(scenes::sample(false));
        });
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        assert!(rt.find("ke-list").is_none() && rt.find("ke-share").is_some());
        assert!(rt.find("ke-headline").is_none());
        assert!(rt.find("ke-signals").is_some());
        assert!(rt.find("ke-why-summary").is_some() && rt.find("ke-refresh").is_some());
        rt.update(|a, _| {
            st(a).payload.as_mut().unwrap()["coverage"] = serde_json::json!({"complete":true})
        });
        rt.frame(1. / 60.);
        assert!(rt.find("ke-signals").is_none());
        rt.click("ke-cell-0-0");
        rt.frame(1. / 60.);
        assert!(rt.find("ke-proof").is_some() && rt.find("ke-list").is_none());
        rt.click("ke-copy-out-0-0");
        assert!(st(&mut rt.state).copied.is_some());
        rt.update(|a, _| dismiss(a));
        rt.frame(1. / 60.);
        // The next address does not show the last one's copy check.
        rt.click("ke-cell-0-1");
        assert!(st(&mut rt.state).selected.is_some() && st(&mut rt.state).copied.is_none());
        rt.update(|a, _| dismiss(a));
        rt.frame(1. / 60.);
        rt.click("ke-open-list");
        rt.frame(1. / 60.);
        assert!(rt.find("ke-map").is_none() && rt.find("ke-list").is_some());
        assert!(rt.find("ke-row-1").is_some() && rt.find("ke-row-2").is_none());
        rt.click("ke-clear-filter");
        rt.frame(1. / 60.);
        assert!(rt.find("ke-row-3").is_some() && rt.find("ke-row-4").is_none());
        rt.click("ke-empty-toggle");
        rt.frame(1. / 60.);
        assert!(rt.find("ke-row-4").is_some());
        let escape = rune::KeyEvent {
            key: rune::Key::Escape,
            mods: Default::default(),
        };
        // A dialog over the list closes first.
        rt.update(|a, _| toggle(a, "why"));
        assert!(!on_key(&mut rt.state, &escape, &mut Tx::default()));
        rt.update(|a, _| dismiss(a));
        assert!(on_key(&mut rt.state, &escape, &mut Tx::default()));
        rt.frame(1. / 60.);
        assert!(rt.find("ke-list").is_none() && rt.find("ke-map").is_some());
        rt.click("ke-legend-reusedHidden");
        rt.frame(1. / 60.);
        rt.click("ke-expand");
        rt.frame(1. / 60.);
        assert!(rt.find("ke-list").is_none() && rt.find("ke-map").is_some());
        rt.click("ke-legend-reusedHidden");
        rt.frame(1. / 60.);
        assert!(rt.find("ke-row-0").is_some() && rt.find("ke-row-1").is_none());
        assert_eq!(
            rt.state.provenance.key_exposure.filter,
            Some(Filter::Kind(Risk::ReusedHidden))
        );
        assert!(rt.state.pending.is_empty());
    }

    #[test]
    fn privacy_and_missing_amounts_hide_shares() {
        let size = (1120., 820.);
        let spec = rune::AppSpec::new(
            "Key exposure",
            size,
            crate::app::tests::quiet_app,
            |app: &App, cx| view(app, cx, &app.tk(), &mut vec![]),
        );
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.update(|a, _| {
            a.route = crate::app::Route(ROUTE.into());
            a.prefs.privacy = crate::app::Privacy::HideAll;
            st(a).payload = Some(scenes::sample(false));
            select(a, "private");
            assert!(st(a).selected.is_none());
        });
        rt.frame(1. / 60.);
        assert!(rt.find("ke-share").is_none() && rt.find("ke-map-bar").is_none());
        rt.update(|a, _| {
            a.prefs.privacy = crate::app::Privacy::Normal;
            let summary = &mut st(a).payload.as_mut().unwrap()["summary"];
            summary["funded_msat"] = Value::Null;
            summary["clean_funded_msat"] = Value::Null;
        });
        rt.frame(1. / 60.);
        assert!(rt.find("ke-share").is_none() && rt.find("ke-map-bar").is_none());
    }

    #[test]
    fn amounts_are_exact_msat_strings() {
        assert_eq!(
            btc(Some(&json!("1073582577000"))).as_deref(),
            Some("₿10.73582577")
        );
        assert_eq!(btc(Some(&json!("1"))).as_deref(), Some("₿0.00000000001"));
        assert_eq!(btc(Some(&json!("0"))).as_deref(), Some("₿0.00000000"));
        // Null (an output without a known amount), a number or junk never becomes a figure.
        assert_eq!(btc(Some(&Value::Null)), None);
        assert_eq!(btc(Some(&json!(5))), None);
        assert_eq!(btc(Some(&json!("1.5"))), None);
        assert_eq!(btc(None), None);
    }

    #[test]
    fn risk_separates_a_revealing_spend_from_the_script_type() {
        let a = |status: &str, exposure: &str, funded: u64| json!({"status": status, "exposure": exposure, "funded_output_count": funded});
        assert_eq!(risk(&a("in_danger", "spent", 1)), Risk::Revealed);
        assert_eq!(risk(&a("in_danger", "on_receive", 1)), Risk::ByType);
        assert_eq!(risk(&a("reused_funded", "hidden", 2)), Risk::ReusedHidden);
        assert_eq!(risk(&a("reused", "spent", 0)), Risk::EmptyReused);
        assert_eq!(risk(&a("clean", "hidden", 1)), Risk::Safe);
        assert_eq!(risk(&a("clean", "spent", 0)), Risk::EmptyClean);
        // Every kind the map draws has both languages.
        for r in Risk::ALL {
            let key = format!("keyExposure:map.risk.{}", r.code());
            assert_ne!(crate::i18n::t(&key), key, "{key} is missing");
        }
    }

    /// An answer for an older read (a refresh superseded it) or another book never replaces
    /// what the page shows; only the held ticket's answer counts.
    #[test]
    fn stale_answers_are_dropped() {
        let mut app = crate::app::tests::quiet_app();
        app.route = crate::app::Route(ROUTE.into());
        let kind = "ui.reports.key_exposure";
        let tag = "provenance.key_exposure.report";
        let (old, _superseded) = crate::app::tests::inject_ticket(&mut app, kind, tag);
        let (new, ticket) = crate::app::tests::inject_ticket(&mut app, kind, tag);
        let s = st(&mut app);
        s.mounted_for = Some("b".into());
        s.ticket = Some(ticket);
        s.loading = true;
        crate::app::tests::answer(&mut app, &old, kind, json!({"old": true}));
        app.pump();
        assert!(app.provenance.key_exposure.payload.is_none());
        // A book change drops the ticket: the newer answer reaches nobody either.
        let (other, ticket) = crate::app::tests::inject_ticket(&mut app, kind, tag);
        st(&mut app).ticket = Some(ticket);
        st(&mut app).reset_for_another_book();
        crate::app::tests::answer(&mut app, &other, kind, json!({"other_book": true}));
        app.pump();
        assert!(app.provenance.key_exposure.payload.is_none());
        // The superseded read answers too (the daemon answers every request); nobody takes it.
        crate::app::tests::answer(&mut app, &new, kind, json!({"superseded": true}));
        app.pump();
        assert!(app.provenance.key_exposure.payload.is_none());
        let (current, ticket) = crate::app::tests::inject_ticket(&mut app, kind, tag);
        st(&mut app).ticket = Some(ticket);
        st(&mut app).loading = true;
        crate::app::tests::answer(&mut app, &current, kind, json!({"summary": {}}));
        app.pump();
        let s = &app.provenance.key_exposure;
        assert!(s.payload.is_some() && !s.loading && s.error.is_none());
    }
}
