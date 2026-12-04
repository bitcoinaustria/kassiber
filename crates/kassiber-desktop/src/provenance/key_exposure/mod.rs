//! Key exposure (`/key-exposure`): the book's own Bitcoin addresses flagged for address reuse
//! and for public keys already on chain, after [Keyhole](https://github.com/callebtc/keyhole).
//! It renders `ui.reports.key_exposure` (docs/reference/key-exposure.md), a local read of the
//! history wallet sync already stored: nothing here derives addresses or contacts a server. The
//! report is not an assistant tool, so none of it reaches the assistant.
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
    /// When the current read began (`app.clock`).
    pub started: Option<f64>,
    /// The kind the list is narrowed to (a legend entry's press).
    pub filter: Option<Risk>,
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
    /// A row to scroll to on the next poll (the coin map's press).
    pub reveal: Option<String>,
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

/// A coin-map press: opens the address's row in the list (clearing a filter that hides it and
/// drawing enough rows to reach it) and scrolls to it.
pub fn select(app: &mut App, id: &str) {
    let Some(p) = app.provenance.key_exposure.payload.as_ref() else {
        return;
    };
    let s = &app.provenance.key_exposure;
    let (mut filter, mut show_empty) = (s.filter, s.show_empty);
    let mut at = filtered(p, filter, show_empty)
        .iter()
        .position(|a| row_id(a) == id);
    // Out of view: drop the filter first, and show empty rows only when the address is one.
    for empty in [show_empty, true] {
        if at.is_none() {
            (filter, show_empty) = (None, empty);
            at = filtered(p, None, empty)
                .iter()
                .position(|a| row_id(a) == id);
        }
    }
    let Some(at) = at else {
        return;
    };
    let s = st(app);
    s.filter = filter;
    s.show_empty = show_empty;
    s.shown = s.shown.max(PAGE).max((at / PAGE + 1) * PAGE);
    s.open.insert(id.to_owned());
    s.selected = Some(id.to_owned());
    s.reveal = Some(format!("ke-item-{at}"));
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
    let clock = app.clock;
    {
        let s = st(app);
        s.started = Some(clock);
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

/// A legend entry's press: narrows the list to `risk`, or clears the filter when it is on.
pub fn toggle_filter(app: &mut App, risk: Risk) {
    let s = st(app);
    s.filter = if s.filter == Some(risk) {
        None
    } else {
        Some(risk)
    };
    s.shown = 0;
}

/// "Show empty addresses" in the list's heading, and its "Hide".
pub fn toggle_empty(app: &mut App) {
    let s = st(app);
    s.show_empty = !s.show_empty;
    s.shown = 0;
}

/// The Taproot switch: reads the report again with the other counting.
pub fn toggle_taproot(app: &mut App) {
    let s = st(app);
    s.taproot_hidden = !s.taproot_hidden;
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
pub fn filtered(payload: &Value, filter: Option<Risk>, show_empty: bool) -> Vec<&Value> {
    payload
        .get("addresses")
        .and_then(Value::as_array)
        .map(|v| {
            v.iter()
                .filter(|a| {
                    let r = risk(a);
                    filter.map_or(show_empty || r.funded(), |f| r == f)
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
            s.show_empty = false;
            s.shown = 0;
            s.copied = None;
            s.selected = None;
            s.reveal = None;
            if s.retry_at.take().is_some() {
                s.loading = false;
            }
        }
        return false;
    }
    if let Some(k) = st(app).reveal.take() {
        tx.scroll_into_view(k);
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
                    // The switch shows the counting of the report still on screen.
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
            s.payload = Some(r.data.clone()).filter(|v| v.is_object());
        }
    }
}

/// The page has no shortcuts of its own; disclosures toggle with Enter/Space as buttons do.
pub fn on_key(_app: &mut App, _ev: &KeyEvent, _tx: &mut Tx) -> bool {
    false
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

    /// A failure while the page is mounted retries before it shows.
    #[test]
    fn a_failure_retries_before_it_shows() {
        let mut app = crate::app::tests::quiet_app();
        app.route = crate::app::Route(ROUTE.into());
        let (id, ticket) = crate::app::tests::inject_ticket(
            &mut app,
            "ui.reports.key_exposure",
            "provenance.key_exposure.report",
        );
        let s = st(&mut app);
        s.mounted_for = Some("b".into());
        s.ticket = Some(ticket);
        s.loading = true;
        crate::app::tests::refuse_with(&mut app, &id, "database_busy");
        app.pump();
        let s = &app.provenance.key_exposure;
        assert!(s.error.is_none() && s.retry_at.is_some() && s.loading);
    }

    /// The list shows funded addresses unless asked for the empty ones; a filter narrows to one
    /// kind, empty or not. The report's order stays.
    #[test]
    fn the_list_defaults_to_funded_and_the_filter_narrows_to_one_kind() {
        let p = json!({"addresses": [
            {"status": "in_danger", "exposure": "spent", "network": "main", "script_pubkey": "a"},
            {"status": "reused", "exposure": "spent", "network": "main", "script_pubkey": "b"},
            {"status": "in_danger", "exposure": "spent", "network": "main", "script_pubkey": "c"},
            {"status": "clean", "exposure": "hidden", "funded_output_count": 1,
             "network": "main", "script_pubkey": "d"},
        ]});
        let ids = |v: Vec<&Value>| v.into_iter().map(row_id).collect::<Vec<_>>();
        assert_eq!(
            ids(filtered(&p, None, false)),
            ["addr-main:a", "addr-main:c", "addr-main:d"]
        );
        assert_eq!(filtered(&p, None, true).len(), 4);
        assert_eq!(
            ids(filtered(&p, Some(Risk::Revealed), false)),
            ["addr-main:a", "addr-main:c"]
        );
        assert_eq!(
            ids(filtered(&p, Some(Risk::EmptyReused), false)),
            ["addr-main:b"]
        );
        assert!(filtered(&p, Some(Risk::ByType), true).is_empty());
        assert!(filtered(&json!({}), None, true).is_empty());
    }

    #[test]
    fn a_second_press_on_the_same_entry_clears_the_filter() {
        let mut app = crate::app::tests::quiet_app();
        app.provenance.key_exposure.shown = 300;
        toggle_filter(&mut app, Risk::ReusedHidden);
        assert_eq!(app.provenance.key_exposure.filter, Some(Risk::ReusedHidden));
        assert_eq!(app.provenance.key_exposure.shown, 0);
        toggle_filter(&mut app, Risk::Safe);
        assert_eq!(app.provenance.key_exposure.filter, Some(Risk::Safe));
        toggle_filter(&mut app, Risk::Safe);
        assert_eq!(app.provenance.key_exposure.filter, None);
    }

    /// The Taproot switch reads again with the other counting, and the choice outlives a book
    /// change.
    #[test]
    fn the_taproot_switch_reads_again_and_survives_a_book_change() {
        let mut app = crate::app::tests::quiet_app();
        let s = st(&mut app);
        s.filter = Some(Risk::ByType);
        toggle_taproot(&mut app);
        let s = &app.provenance.key_exposure;
        assert!(s.taproot_hidden);
        assert_eq!(s.filter, None);
        assert!(s.ticket.is_some() && s.loading);
        let s = st(&mut app);
        s.filter = Some(Risk::Safe);
        s.reset_for_another_book();
        assert!(s.taproot_hidden && s.filter.is_none() && s.ticket.is_none());
        // The app's own book switch keeps it too.
        app.begin_book_session();
        assert!(app.provenance.key_exposure.taproot_hidden);
    }

    /// A failed re-read leaves the switch on the counting of the report still shown.
    #[test]
    fn a_failed_taproot_read_puts_the_switch_back() {
        let mut app = crate::app::tests::quiet_app();
        app.route = crate::app::Route(ROUTE.into());
        let (id, ticket) = crate::app::tests::inject_ticket(
            &mut app,
            "ui.reports.key_exposure",
            "provenance.key_exposure.report",
        );
        let s = st(&mut app);
        s.payload = Some(json!({"options": {"taproot_exposed": true}}));
        s.taproot_hidden = true;
        s.ticket = Some(ticket);
        s.loading = true;
        crate::app::tests::refuse_with(&mut app, &id, "invalid_args");
        app.pump();
        let s = &app.provenance.key_exposure;
        assert!(s.error.is_some() && !s.loading);
        assert!(!s.taproot_hidden);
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
    fn script_types_and_long_strings_read_short() {
        assert_eq!(script_label("p2wpkh"), "P2WPKH");
        assert_eq!(script_label("p2tr"), "P2TR");
        assert_ne!(script_label("nonstandard"), "NONSTANDARD");
        assert_eq!(middle("bc1qshort", 6, 4), "bc1qshort");
        assert_eq!(
            middle(
                "bcrt1pkj9sfghzt63j2twzzhueda0lsx4jq7cqwv6u0efvjannsjzeug9qxy35q0",
                14,
                10
            ),
            "bcrt1pkj9sfghz…ug9qxy35q0"
        );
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

    /// A press on the map opens the row, draws enough rows to reach it, clears a filter that
    /// hides it, and scrolls to it on the next poll.
    #[test]
    fn a_map_press_opens_and_reveals_the_row() {
        let mut app = crate::app::tests::quiet_app();
        let addresses: Vec<Value> = (0..250)
            .map(|i| {
                json!({"status": if i < 200 { "reused_funded" } else { "clean" },
                       "funded_output_count": 1,
                       "network": "main", "script_pubkey": format!("{i:04}")})
            })
            .collect();
        let s = st(&mut app);
        s.payload = Some(json!({"addresses": addresses}));
        s.filter = Some(Risk::ReusedHidden);
        select(&mut app, "addr-main:0230");
        let s = &app.provenance.key_exposure;
        assert_eq!(s.filter, None);
        // A funded row needs no empty ones shown.
        assert!(!s.show_empty);
        assert_eq!(s.shown, 300);
        assert!(s.open.contains("addr-main:0230"));
        assert_eq!(s.selected.as_deref(), Some("addr-main:0230"));
        assert_eq!(s.reveal.as_deref(), Some("ke-item-230"));
        // A row the filter keeps stays filtered.
        st(&mut app).filter = Some(Risk::ReusedHidden);
        select(&mut app, "addr-main:0005");
        let s = &app.provenance.key_exposure;
        assert_eq!(s.filter, Some(Risk::ReusedHidden));
        assert_eq!(s.reveal.as_deref(), Some("ke-item-5"));
        // An unknown id changes nothing.
        select(&mut app, "addr-main:nope");
        assert_eq!(
            app.provenance.key_exposure.reveal.as_deref(),
            Some("ke-item-5")
        );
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
