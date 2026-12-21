//! components/kb/assets/*: `AssetScopeNotice` (+ importAssets) and `ImportAssetsSummary`, the
//! asset scope part of an exchange card and of a provider import's result
//! (docs/plan/24-crypto-assets.md).
//!
//! The notice names the other crypto assets a `bitcoin` wallet skipped, with **Also track these
//! assets**; says that a `crypto` wallet tracks them, with **Track Bitcoin only**; names the
//! non-crypto holdings no scope imports and the coins of an exchange Kassiber reads only Bitcoin
//! from; and the swaps the import paired. Changing the scope is a wallet change
//! (`ui.wallets.update` with `asset_scope`), so it asks for the passphrase or, in a plaintext
//! book, the typed acknowledgement, like any other wallet edit. Nothing leaves the machine:
//! after storing `crypto` the exchange card runs its own Sync now, and the import result
//! imports the same file again only when this dialog kept the path the user chose.
//!
//! The exchange card, import result and Smart Import selection each keep
//! their own confirmation state. A pending selection never starts an import.

pub mod model;

use rune::{El, TextEdit, col, row, text};
use serde_json::Value;

use crate::app::{App, Reply};
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};
use crate::ui::field_error;
use crate::ui::ic;
use crate::wallets::add::btcpay::form::{self, input, xs};
use model::{ImportAssets, PLAINTEXT_CHANGE_ACK, Rerun, Scope, Shown};

/// Where a notice is mounted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    /// `ExchangeSyncCard` on the wallet detail.
    Card,
    /// The Add connection dialog's import result.
    Import,
    /// The Smart Import target before import.
    Inbox,
}

/// One notice's `useState`s.
#[derive(Default)]
pub struct Notice {
    /// The wallet the state below belongs to.
    pub wallet: String,
    /// The scope the open confirmation would store.
    pub confirming: Option<Scope>,
    pub secret: TextEdit,
    pub error: Option<String>,
    /// `crypto` is stored and the file has to be chosen again.
    pub pick_again: bool,
    /// The `ui.wallets.update` in flight, as it was sent. It outlives the shown confirmation:
    /// opening another wallet's starts that one over but keeps this, and its reply acts only for
    /// the wallet and scope named here.
    pub pending: Option<Submitted>,
    /// The import after it (the import result's same file again) in flight.
    pub reimport_pending: bool,
}

/// A confirmed scope change as sent: what its reply belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Submitted {
    pub wallet: String,
    pub scope: Scope,
    /// Whether the follow-up (Sync now, or the same file again) may run once the scope is
    /// stored; cancelling the confirmation while the update is in flight withdraws it.
    pub follow_up: bool,
}

#[derive(Default)]
pub struct State {
    pub card: Notice,
    pub import: Notice,
    pub inbox: Notice,
}

fn notice(app: &App, s: Surface) -> &Notice {
    match s {
        Surface::Card => &app.wallets.assets.card,
        Surface::Import => &app.wallets.assets.import,
        Surface::Inbox => &app.wallets.assets.inbox,
    }
}

fn notice_mut(app: &mut App, s: Surface) -> &mut Notice {
    match s {
        Surface::Card => &mut app.wallets.assets.card,
        Surface::Import => &mut app.wallets.assets.import,
        Surface::Inbox => &mut app.wallets.assets.inbox,
    }
}

/// The surface's state for `wallet` (a fresh one once the wallet changes).
fn for_wallet<'a>(app: &'a App, s: Surface, wallet: &str) -> Option<&'a Notice> {
    let n = notice(app, s);
    (n.wallet == wallet).then_some(n)
}

/// Starts over (a new import result, another wallet).
pub fn reset(app: &mut App, s: Surface) {
    *notice_mut(app, s) = Notice::default();
}

/// Forget the confirmation and its secret when switching files or closing.
/// Any request already sent keeps its own reply until it returns.
pub fn clear_inbox(app: &mut App) {
    let n = notice_mut(app, Surface::Inbox);
    if let Some(sent) = n.pending.as_mut() {
        sent.follow_up = false;
    }
    *n = Notice {
        pending: n.pending.take(),
        ..Notice::default()
    };
}

fn begin(app: &mut App, s: Surface, wallet: &str, next: Scope) {
    let n = notice_mut(app, s);
    if n.wallet != wallet {
        // Another wallet's confirmation starts over; a submitted update keeps its own request.
        *n = Notice {
            wallet: wallet.to_owned(),
            pending: n.pending.take(),
            reimport_pending: n.reimport_pending,
            ..Notice::default()
        };
    }
    n.confirming = Some(next);
    n.secret = TextEdit::default();
    n.error = None;
}

/// Scene harness: the confirmation to track other assets, open for `wallet`.
pub fn scene_confirm(app: &mut App, s: Surface, wallet: &str) {
    begin(app, s, wallet, Scope::Crypto);
}

fn cancel(app: &mut App, s: Surface) {
    let n = notice_mut(app, s);
    n.confirming = None;
    n.secret = TextEdit::default();
    n.error = None;
    let wallet = n.wallet.clone();
    if let Some(sent) = n.pending.as_mut().filter(|p| p.wallet == wallet) {
        sent.follow_up = false;
    }
}

fn confirm(app: &mut App, s: Surface) {
    let encrypted = app.encrypted;
    let n = notice(app, s);
    let Some(next) = n.confirming else { return };
    if s == Surface::Inbox
        && (app.prefs.hide_sensitive()
            || app.locked
            || !app.ov.add_open
            || next != Scope::Crypto
            || crate::wallets::add::inbox_scope_wallet(app) != Some(n.wallet.as_str()))
    {
        return;
    }
    if n.pending.is_some() {
        return;
    }
    if let Some(issue) = model::auth_issue(encrypted, &n.secret.text) {
        let msg = tr(
            &format!("connections:assets.confirm.{issue}"),
            &[("ack", PLAINTEXT_CHANGE_ACK)],
        );
        notice_mut(app, s).error = Some(msg);
        return;
    }
    let args = model::update_args(&n.wallet, next, encrypted, &n.secret.text);
    let tag = match s {
        Surface::Card => "wallets.assets.card.update",
        Surface::Import => "wallets.assets.import.update",
        Surface::Inbox => "wallets.assets.inbox.update",
    };
    if app.send("ui.wallets.update", args, tag).is_some() {
        let n = notice_mut(app, s);
        n.error = None;
        n.pending = Some(Submitted {
            wallet: n.wallet.clone(),
            scope: next,
            follow_up: true,
        });
    }
}

/// The daemon's message for a failed request (`local_auth_denied` in the UI language).
fn failure(r: &Reply, fallback: &str) -> String {
    if r.error_detail["code"].as_str() == Some("local_auth_denied") {
        return t("connections:assets.confirm.errorDenied");
    }
    r.error
        .clone()
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| fallback.to_owned())
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    let (s, step) = match tag {
        "wallets.assets.card.update" => (Surface::Card, "update"),
        "wallets.assets.import.update" => (Surface::Import, "update"),
        "wallets.assets.inbox.update" => (Surface::Inbox, "update"),
        "wallets.assets.import.reimport" => (Surface::Import, "reimport"),
        _ => return,
    };
    if step == "reimport" {
        notice_mut(app, s).reimport_pending = false;
        match &r.error {
            // The scope is stored; only the import after it failed.
            Some(_) => notice_mut(app, s).error = Some(failure(r, "")),
            None => {
                crate::shell::maint::record_journal_step(app, &r.data["journals"]);
                app.wallets.add.last_import = Some(r.data.clone());
            }
        }
        app.refresh_reads();
        return;
    }
    // The reply belongs to the update as it was sent, not to whatever the notice shows now.
    let Some(sent) = notice_mut(app, s).pending.take() else {
        return;
    };
    let shown_here = notice(app, s).wallet == sent.wallet;
    if r.error.is_some() {
        if shown_here {
            notice_mut(app, s).error = Some(failure(r, ""));
        }
        return;
    }
    if shown_here {
        let n = notice_mut(app, s);
        if n.confirming == Some(sent.scope) {
            n.confirming = None;
            n.secret = TextEdit::default();
        }
    }
    app.refresh_reads();
    if !sent.follow_up || !shown_here {
        return;
    }
    let (next, confirmed) = (sent.scope, sent.wallet);
    match s {
        Surface::Inbox => {
            if next == Scope::Crypto
                && crate::wallets::add::inbox_scope_wallet(app) == Some(confirmed.as_str())
                && let Some(file) = app.wallets.add.form.inbox_file.as_mut()
            {
                file.target.scopes.insert(confirmed, Scope::Crypto);
                app.wallets.add.errors.remove("targetWallet");
            }
        }
        Surface::Card => {
            // The follow-up requests belong to the wallet whose scope changed: once the card shows
            // another wallet, nothing is sent for either (its provider was not asked).
            if crate::wallets::add::exchange::shown_wallet(app) != Some(confirmed.as_str()) {
                return;
            }
            crate::wallets::add::exchange::refresh_status(app);
            // Turning other assets on syncs again so the skipped rows arrive; turning them off
            // only affects later syncs.
            if next == Scope::Crypto {
                crate::wallets::add::exchange::run_sync(app);
            }
        }
        Surface::Import => {
            let replay = model::Replay::usable(app.wallets.add.last_import_replay.as_ref())
                .cloned()
                .filter(|r| next == Scope::Crypto && r.wallet == confirmed);
            match replay {
                Some(replay) => {
                    if app
                        .send(
                            "ui.wallets.import_file",
                            replay.args(),
                            "wallets.assets.import.reimport",
                        )
                        .is_some()
                    {
                        notice_mut(app, s).reimport_pending = true;
                    }
                }
                None => {
                    notice_mut(app, s).pick_again = next == Scope::Crypto;
                    // The stored scope, without a second import.
                    if let Some(assets) = app
                        .wallets
                        .add
                        .last_import
                        .as_mut()
                        .and_then(|r| r.get_mut("assets"))
                        .filter(|a| a.is_object())
                    {
                        assets["scope"] = Value::from(next.as_str());
                    }
                }
            }
        }
    }
}

/// "ETH, SOL and 2 more".
pub fn ticker_text(tickers: &[String]) -> String {
    let (shown, more) = model::shown_tickers(tickers);
    let list = shown.join(", ");
    if more > 0 {
        tc("connections:assets.tickersMore", more, &[("list", &list)])
    } else {
        list
    }
}

fn rows_line(key: &str, s: &model::TickerSummary) -> String {
    tc(
        key,
        s.rows as usize,
        &[
            ("tickers", &ticker_text(&s.tickers)),
            ("rows", &crate::format::count(s.rows as usize)),
        ],
    )
}

/// What the notice is drawn from.
pub struct Input<'a> {
    pub surface: Surface,
    /// The wallet id (or label) `ui.wallets.update` names.
    pub wallet: &'a str,
    /// The wallet's current scope.
    pub scope: Scope,
    /// What the last import or sync left out, when it said.
    pub assets: Option<&'a ImportAssets>,
    pub swap_pairs: Option<u64>,
    pub rerun: Rerun,
    pub disabled: bool,
}

pub fn inbox_view(app: &App, tk: &Tk) -> Option<El> {
    let wallet = crate::wallets::add::inbox_scope_wallet(app)?;
    if app.prefs.hide_sensitive() || crate::wallets::add::history_target(app).is_none() {
        return None;
    }
    view(
        app,
        tk,
        Input {
            surface: Surface::Inbox,
            wallet,
            scope: Scope::Bitcoin,
            assets: None,
            swap_pairs: None,
            rerun: Rerun::Inbox,
            disabled: crate::wallets::add::submitting(app),
        },
    )
}

/// `AssetScopeNotice`; `None` when there is nothing to say.
pub fn view(app: &App, tk: &Tk, i: Input) -> Option<El> {
    let st = for_wallet(app, i.surface, i.wallet);
    let shown = Shown::of(i.scope, i.assets, i.swap_pairs);
    let error = st.and_then(|n| n.error.clone());
    let pick_again = st.is_some_and(|n| n.pick_again);
    if i.surface != Surface::Inbox && shown.is_empty(i.scope) && !pick_again && error.is_none() {
        return None;
    }
    let confirming = st.and_then(|n| n.confirming);
    let busy = i.disabled || st.is_some_and(|n| n.pending.is_some() || n.reimport_pending);
    let surface = i.surface;
    let wallet = i.wallet.to_owned();
    let muted = |s: String| xs(tk, s, tk.muted_fg);
    let headline = |s: String| {
        row()
            .gap(tk.r(0.375))
            .center_y()
            .child(ic(&I::COINS, tk.r(0.875), tk.fg))
            .child(text(s).font(tk.txs(500.0)).color(tk.fg).wrap().min_w(0.0))
    };

    let mut c = col()
        .key(match surface {
            Surface::Card => "asset-scope-card",
            Surface::Import => "asset-scope-import",
            Surface::Inbox => "asset-scope-inbox",
        })
        .w_full()
        .min_w(0.0)
        .padding(tk.r(0.75))
        .gap(tk.r(0.5))
        .radius(tk.r(0.375))
        .border(1.0, tk.border.alpha(tk.border.a * 0.6))
        .border_layout()
        .role("group")
        .label(t("connections:assets.track"));
    if surface == Surface::Inbox {
        c = c.child(muted(t("connections:inbox.scopeRequired")));
    } else if shown.offer_tracking {
        c = c.child(
            col()
                .w_full()
                .gap(tk.r(0.25))
                .child(headline(rows_line(
                    "connections:assets.found",
                    &shown.skipped,
                )))
                .child(muted(t("connections:assets.foundBody"))),
        );
    }
    if i.scope == Scope::Crypto {
        c = c.child(headline(t("connections:assets.tracked")));
        if pick_again {
            c = c.child(muted(t("connections:assets.pickAgain")).role("status"));
        }
    }
    if shown.excluded.rows > 0 {
        c = c.child(muted(rows_line(
            "connections:assets.excluded",
            &shown.excluded,
        )));
    }
    if shown.unread.rows > 0 {
        c = c.child(muted(rows_line("connections:assets.unread", &shown.unread)));
    }
    if shown.other_network > 0 {
        c = c.child(muted(tc(
            "connections:assets.otherNetwork",
            shown.other_network as usize,
            &[("rows", &crate::format::count(shown.other_network as usize))],
        )));
    }
    if shown.pairs > 0 {
        c = c.child(muted(tc(
            "connections:assets.swapPairs",
            shown.pairs as usize,
            &[("pairs", &crate::format::count(shown.pairs as usize))],
        )));
    }

    if let Some(next) = confirming {
        let encrypted = app.encrypted;
        let secret = st.map(|n| &n.secret);
        let empty = TextEdit::default();
        let field_label = if encrypted {
            t("connections:assets.confirm.passphrase")
        } else {
            tr(
                "connections:assets.confirm.ack",
                &[("ack", PLAINTEXT_CHANGE_ACK)],
            )
        };
        let (title, body, submit) = match next {
            Scope::Crypto => (
                t("connections:assets.confirm.trackTitle"),
                t(&format!(
                    "connections:assets.confirm.trackBody.{}",
                    i.rerun.key()
                )),
                t(&format!(
                    "connections:assets.confirm.trackButton.{}",
                    i.rerun.key()
                )),
            ),
            Scope::Bitcoin => (
                t("connections:assets.confirm.untrackTitle"),
                t("connections:assets.confirm.untrackBody"),
                t("connections:assets.confirm.untrackButton"),
            ),
        };
        let mut submit_btn = button(
            tk,
            format!("asset-scope-confirm-{}", surface_key(surface)),
            Variant::Outline,
            Size::Sm,
            None,
            &submit,
            !busy,
        );
        if !busy {
            submit_btn = submit_btn.on_press(move |a: &mut App| confirm(a, surface));
        }
        let mut form_box = col()
            .w_full()
            .padding(tk.r(0.625))
            .gap(tk.r(0.5))
            .radius(tk.r(0.375))
            .fill(tk.muted.alpha(0.4))
            .role("group")
            .label(title.clone())
            .child(text(title).font(tk.txs(500.0)).color(tk.fg).wrap())
            .child(muted(body))
            .child(form::setup_field(
                tk,
                &field_label,
                input(
                    tk,
                    &format!("asset-scope-secret-{}", surface_key(surface)),
                    secret.unwrap_or(&empty),
                    move |a: &mut App| &mut notice_mut(a, surface).secret,
                    &field_label,
                    (!encrypted).then_some(PLAINTEXT_CHANGE_ACK),
                    encrypted,
                    |_| {},
                ),
                None,
                None,
            ));
        if let Some(e) = &error {
            form_box = form_box.child(field_error(tk, e.clone(), true));
        }
        form_box = form_box.child(
            row().gap(tk.r(0.5)).child(submit_btn).child(
                button(
                    tk,
                    format!("asset-scope-cancel-{}", surface_key(surface)),
                    Variant::Ghost,
                    Size::Sm,
                    None,
                    &t("connections:assets.confirm.cancel"),
                    true,
                )
                .on_press(move |a: &mut App| cancel(a, surface)),
            ),
        );
        return Some(c.child(form_box));
    }
    if let Some(e) = error {
        c = c.child(field_error(tk, e, true));
    }
    let action = if surface == Surface::Inbox || shown.offer_tracking {
        Some((
            Scope::Crypto,
            Variant::Outline,
            t("connections:assets.track"),
        ))
    } else if i.scope == Scope::Crypto {
        Some((
            Scope::Bitcoin,
            Variant::Ghost,
            t("connections:assets.untrack"),
        ))
    } else {
        None
    };
    if let Some((next, variant, label)) = action {
        let mut b = button(
            tk,
            format!("asset-scope-{}-{}", next.as_str(), surface_key(surface)),
            variant,
            Size::Sm,
            None,
            &label,
            !busy,
        );
        if !busy {
            b = b.on_press(move |a: &mut App| begin(a, surface, &wallet, next));
        }
        c = c.child(row().child(b));
    }
    Some(c)
}

fn surface_key(s: Surface) -> &'static str {
    match s {
        Surface::Card => "card",
        Surface::Import => "import",
        Surface::Inbox => "inbox",
    }
}

/// `ImportAssetsSummary`: the notice under an import result, for the wallet it imported into.
/// Whether an import result asks for the asset choice (the `bitcoin` scope skipped crypto rows
/// the user can track): its summary stays open so the choice can be made.
pub fn actionable(result: &Value) -> bool {
    model::read(result.get("assets"))
        .is_some_and(|a| a.scope == Scope::Bitcoin && !a.skipped.is_empty())
}

pub fn import_view(app: &App, tk: &Tk, result: &Value) -> Option<El> {
    let parsed = model::read(result.get("assets"));
    let pairs = result.get("swap_pairs").and_then(Value::as_u64);
    let replay = app.wallets.add.last_import_replay.as_ref();
    // An import sent to the wallet holding the exchange account asks about that wallet's assets.
    let merged = result["merged_into"]["wallet"].as_str().map(str::to_owned);
    let wallet = merged
        .or_else(|| replay.map(|r| r.wallet.clone()))
        .or_else(|| {
            result
                .get("wallet")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .filter(|w| !w.is_empty())?;
    if parsed.is_none() && pairs.unwrap_or(0) == 0 {
        return None;
    }
    view(
        app,
        tk,
        Input {
            surface: Surface::Import,
            wallet: &wallet,
            scope: parsed.as_ref().map(|a| a.scope).unwrap_or_default(),
            assets: parsed.as_ref(),
            swap_pairs: pairs,
            rerun: if model::Replay::usable(replay).is_some() {
                Rerun::Import
            } else {
                Rerun::PickFile
            },
            disabled: false,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn reply(data: Value, error: Option<&str>, code: Option<&str>) -> Reply {
        Reply {
            kind: "ui.wallets.update".into(),
            data,
            error: error.map(str::to_owned),
            error_detail: code.map_or(Value::Null, |c| json!({"code": c})),
            elapsed: std::time::Duration::ZERO,
        }
    }

    fn sent(app: &App, kind: &str) -> usize {
        app.pending.values().filter(|(_, k, _)| k == kind).count()
    }

    #[test]
    fn expanding_a_smart_import_destination_requires_confirmation_and_keeps_the_file_bound() {
        use crate::wallets::add::{self, InboxFile, InboxTarget};
        for closed in [false, true] {
            let mut app = crate::app::tests::quiet_app();
            app.encrypted = false;
            app.locked = false;
            add::open_history_on(&mut app, "a".into(), add::meta::source("cointracking"));
            let mut list = reply(
                json!({"wallets":[{"id":"a","label":"A","kind":"cointracking"}]}),
                None,
                None,
            );
            list.kind = "ui.wallets.list".into();
            app.reads.insert(list.kind.clone(), list);
            app.wallets.add.form.source_file = TextEdit::new("/synthetic.csv");
            app.wallets.add.form.inbox_file = Some(InboxFile {
                index: 1,
                crypto_history: true,
                token: "bound".into(),
                target: InboxTarget {
                    review: false,
                    scopes: [("a".into(), Scope::Bitcoin)].into(),
                },
            });
            add::submit_setup(&mut app);
            assert_eq!(sent(&app, "ui.wallets.import_file"), 0);
            begin(&mut app, Surface::Inbox, "a", Scope::Crypto);
            confirm(&mut app, Surface::Inbox);
            assert_eq!(sent(&app, "ui.wallets.update"), 0);
            app.wallets.assets.inbox.secret = TextEdit::new(PLAINTEXT_CHANGE_ACK);
            confirm(&mut app, Surface::Inbox);
            assert_eq!(sent(&app, "ui.wallets.update"), 1);
            let (_, args) = app
                .sent
                .iter()
                .find(|(k, _)| k == "ui.wallets.update")
                .unwrap();
            assert_eq!(args["wallet"], "a");
            assert_eq!(args["asset_scope"], "crypto");
            if closed {
                add::close(&mut app);
                assert!(app.wallets.assets.inbox.secret.text.is_empty());
            }
            on_reply(
                &mut app,
                "wallets.assets.inbox.update",
                &reply(json!({}), None, None),
            );
            assert_eq!(sent(&app, "ui.wallets.import_file"), 0);
            assert_eq!(sent(&app, "ui.connections.exchange.sync"), 0);
            assert_eq!(sent(&app, "ui.wallets.create"), 0);
            if closed {
                assert!(app.wallets.add.form.inbox_file.is_none());
                continue;
            }
            assert_eq!(add::inbox_scope_wallet(&app), None);
            add::submit_setup(&mut app);
            let (_, args) = app
                .sent
                .iter()
                .find(|(k, _)| k == "ui.wallets.import_file")
                .unwrap();
            assert_eq!(args["preview_token"], "bound");
            assert_eq!(args["wallet"], "a");
        }
    }

    /// Tracking other assets confirmed for wallet A syncs A, and nothing once the card shows
    /// wallet B: B's provider is never contacted for A's choice.
    #[test]
    fn a_confirmed_scope_change_syncs_only_its_own_wallet() {
        for (shown, syncs) in [("a", 1), ("b", 0)] {
            let mut app = crate::app::tests::quiet_app();
            app.wallets.add.exchange.sync.wallet = Some(shown.into());
            app.wallets.assets.card = Notice {
                wallet: "a".into(),
                confirming: Some(Scope::Crypto),
                pending: Some(Submitted {
                    wallet: "a".into(),
                    scope: Scope::Crypto,
                    follow_up: true,
                }),
                ..Notice::default()
            };
            on_reply(
                &mut app,
                "wallets.assets.card.update",
                &reply(json!({}), None, None),
            );
            assert_eq!(sent(&app, "ui.connections.exchange.sync"), syncs, "{shown}");
            assert_eq!(
                sent(&app, "ui.connections.exchange.status"),
                syncs,
                "{shown}"
            );
        }
    }

    /// With A's scope update in flight, the card moves to B and B's confirmation opens without
    /// being submitted. A's reply acts for A only: it neither syncs B (B never consented) nor
    /// closes B's confirmation, and B's cannot be sent while A's is in flight.
    #[test]
    fn a_reply_acts_for_its_own_wallet_after_another_confirmation_opens() {
        let mut app = crate::app::tests::quiet_app();
        app.encrypted = true;
        app.wallets.add.exchange.sync.wallet = Some("a".into());
        begin(&mut app, Surface::Card, "a", Scope::Crypto);
        app.wallets.assets.card.secret = TextEdit::new("pw");
        confirm(&mut app, Surface::Card);
        assert_eq!(sent(&app, "ui.wallets.update"), 1);
        app.wallets.add.exchange.sync.wallet = Some("b".into());
        begin(&mut app, Surface::Card, "b", Scope::Crypto);
        app.wallets.assets.card.secret = TextEdit::new("pw");
        confirm(&mut app, Surface::Card);
        assert_eq!(sent(&app, "ui.wallets.update"), 1);
        on_reply(
            &mut app,
            "wallets.assets.card.update",
            &reply(json!({}), None, None),
        );
        assert_eq!(sent(&app, "ui.connections.exchange.sync"), 0);
        assert_eq!(sent(&app, "ui.connections.exchange.status"), 0);
        let n = &app.wallets.assets.card;
        assert_eq!(
            (n.wallet.as_str(), n.confirming),
            ("b", Some(Scope::Crypto))
        );
        assert_eq!(n.pending, None);
    }
}
