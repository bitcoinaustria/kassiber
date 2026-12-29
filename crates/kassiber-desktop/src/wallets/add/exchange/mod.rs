//! components/kb/exchange/*: `ExchangeApiSetupPanel` (+ exchangeApiModel, ExchangeErrorNotice)
//! for the Add connection dialog, and `ExchangeSyncCard` (+ useExchangeSync) for the wallet
//! detail.
//!
//! Contract with the dialog (`wallets::add`), for sources with `exchange` set and
//! `setupKind === "exchange-api"`:
//! - `reset(app, exchange)` when the setup step opens; `panel` draws it with the dialog's
//!   `label_field` and `footer` (`renderSyncAfterCreate(t("exchange.syncAfter", {provider}))`).
//! - `submit(app, label)`: shows errors and returns the `ui.connections.exchange.create` args
//!   (`credentialArgs(draft.credentials)` + `label`), or the dialog's error line
//!   (`exchange.issue.<issue>`). A key nobody tested yet is tested first (`test_first`).
//!
//! The test (`ui.connections.exchange.test`) contacts the exchange: egress, only from Test
//! connection or Add. Tags `"wallets.exchange.…"`.
//!
//! Contract with the wallet detail (`wallets::detail`), for wallets whose kind is an exchange:
//! `sync_poll` every frame while it is shown (starts the local `ui.connections.exchange.status`
//! read once per wallet), `sync_card` draws `ExchangeSyncCard`, `sync_pending` says whether
//! its "Sync now" (`ui.connections.exchange.sync`, egress, button only) is in flight.

pub mod model;
pub mod refresh;
pub mod upkeep;

use rune::{Cx, El, TextEdit, Tx, col, row, text};
use serde_json::{Value, json};

use super::btcpay::form::{self, input, setup_field, xs};
use super::btcpay::model::Tone;
use crate::app::{App, Reply, Ticket, ToastTone};
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button, button_busy};
use crate::ui::field_error;
use crate::ui::ic;
use crate::wallets::conn::Conn;
use model::{Credentials, ErrorInfo};

/// An unsaved setup's read belongs to one set of inputs. Its id lets the
/// daemon stop paging as soon as the user edits or closes the form.
pub(super) struct SetupRead<T> {
    pub(super) id: String,
    pub(super) ticket: Ticket,
    pub(super) inputs: T,
}

pub(super) fn cancel_setup(app: &mut App, id: &str) {
    // Drop the acknowledgement ticket. A race with the last reply is harmless.
    let args = super::scoped(app, json!({"target_request_id": id}));
    app.send_ticket(
        "ui.connections.exchange.cancel",
        args,
        "wallets.exchange.cancel",
    );
}

/// A manual sync outlives the detail page. Each reply names its own wallet
/// through this ticket, even when a later sync finishes first.
pub(super) struct SyncRequest {
    pub(super) wallet: String,
    label: String,
    exchange: String,
    ticket: Ticket,
}

/// A Test connection result, for the credentials it was run with.
#[derive(Clone, Debug)]
pub struct Outcome {
    pub credentials: Credentials,
    /// `ExchangeTestResult`: (ok, read_only).
    pub result: Option<(bool, Option<bool>)>,
    pub error: Option<ErrorInfo>,
}

#[derive(Default)]
pub struct State {
    pub exchange: String,
    pub api_key: TextEdit,
    pub api_secret: TextEdit,
    pub outcome: Option<Outcome>,
    pub link_error: Option<String>,
    /// Resetting the form drops both the ticket and the submitted credentials.
    test: Option<SetupRead<Credentials>>,
    /// The running test belongs to a press on Add, which goes on when it passes: with this
    /// name, and with this answer to reading the history at once.
    adding: Option<(String, bool)>,
    /// The press on Add ended with a refusal further down the form: show it.
    reveal: bool,
    pub(super) syncs: Vec<SyncRequest>,
    /// The wallet of each status read in flight, oldest first.
    pub statuses: std::collections::VecDeque<String>,
    pub show_errors: bool,
    pub sync: SyncState,
    /// Scene harness: `wallets-detail-exchange-card` mounts `card_scene_view` full-page.
    pub card_scene: bool,
    /// A save refused because the same exchange's CSV wallet holds this label: (id, label) of
    /// that wallet, offered to take the key instead (one hybrid source, no double count).
    pub attach_offer: Option<(String, String)>,
    /// The wallet the next save adds the key to (the offer's button).
    pub attach_wallet: Option<String>,
    /// The title-bar refresh's exchange syncs.
    pub refresh: refresh::RefreshRun,
    /// The exchanges Kassiber reads again by itself.
    pub upkeep: upkeep::State,
}

/// `useExchangeSync` for the wallet on screen.
#[derive(Default)]
pub struct SyncState {
    /// The wallet the status below belongs to (the read starts once per wallet).
    pub wallet: Option<String>,
    pub row: Option<Value>,
    pub status_error: Option<ErrorInfo>,
    pub last_error: Option<ErrorInfo>,
    pub label: String,
    pub exchange: String,
    /// Sync now takes the focus back once the refusal's answer buttons are gone.
    pub focus_sync: bool,
}

fn st(app: &App) -> &State {
    &app.wallets.add.exchange
}

fn stm(app: &mut App) -> &mut State {
    &mut app.wallets.add.exchange
}

/// `EXCHANGE_PROVIDER_NAMES`.
pub fn provider_name(exchange: &str) -> &'static str {
    model::provider_name(exchange)
}

/// The pasted credentials of the open setup.
pub fn current_credentials(app: &App) -> Credentials {
    credentials(st(app))
}

fn credentials(s: &State) -> Credentials {
    Credentials {
        exchange: s.exchange.clone(),
        api_key: s.api_key.text.clone(),
        api_secret: s.api_secret.text.clone(),
    }
}

/// `tested`: the current credentials passed Test connection.
fn tested(s: &State) -> bool {
    let c = credentials(s);
    s.outcome.as_ref().is_some_and(|o| {
        o.result.is_some_and(|r| r.0) && model::same_credentials(&c, Some(&o.credentials))
    })
}

fn stop_test(app: &mut App) {
    // The offer was pressed for the key that was tested.
    (stm(app).adding, stm(app).attach_wallet) = (None, None);
    if let Some(test) = stm(app).test.take() {
        cancel_setup(app, &test.id);
    }
}

fn credentials_changed(app: &mut App) {
    stop_test(app);
    super::submit::dismiss_asset_preview(app);
    let s = &mut app.wallets.add;
    s.asset_ask = None;
    s.asset_error = None;
    s.asset_notice = None;
}

pub fn reset(app: &mut App, exchange: &str) {
    stop_test(app);
    let s = stm(app);
    let sync = std::mem::take(&mut s.sync);
    let syncs = std::mem::take(&mut s.syncs);
    let statuses = std::mem::take(&mut s.statuses);
    // A title-bar run outlives the form (Codex 4660319610).
    let refresh = std::mem::take(&mut s.refresh);
    let upkeep = std::mem::take(&mut s.upkeep);
    app.wallets.add.exchange = State {
        exchange: exchange.to_owned(),
        sync,
        syncs,
        statuses,
        refresh,
        upkeep,
        ..State::default()
    };
}

pub fn submit(app: &mut App, label: &str) -> Result<Value, String> {
    stm(app).show_errors = true;
    let s = st(app);
    let c = credentials(s);
    if let Some(i) = model::credential_issue(&c) {
        return Err(t(&format!("connections:exchange.issue.{i}")));
    }
    let mut args = model::credential_args(&c);
    // Building the request never consumes the target: validation builds it once before the
    // request does. A save (or another choice) clears it (`clear_attach`). The existing wallet
    // keeps its label and asset scope, so the request names neither (Codex 4682769616).
    match st(app).attach_wallet.clone() {
        Some(wallet) => args.insert("wallet".into(), json!(wallet)),
        None => args.insert("label".into(), json!(label)),
    };
    Ok(Value::Object(args))
}

/// The offer ends with a save, a new choice or another source.
pub fn clear_attach(app: &mut App) {
    stm(app).attach_offer = None;
    stm(app).attach_wallet = None;
}

/// A refused save: the CSV wallet the daemon names (`details.attachable_wallet_id`) can take
/// the key instead.
pub fn on_create_error(app: &mut App, detail: &Value) {
    // The attempt that named a wallet is over; another needs the offer pressed again.
    stm(app).attach_wallet = None;
    let d = &detail["details"];
    stm(app).attach_offer = d["attachable_wallet_id"].as_str().map(|id| {
        (
            id.to_owned(),
            d["attachable_wallet"].as_str().unwrap_or(id).to_owned(),
        )
    });
}

/// The offer under the panel: add the key to the existing CSV wallet.
pub fn attach_offer(app: &App, tk: &Tk, provider: &str) -> Option<El> {
    let (id, label) = st(app).attach_offer.clone()?;
    let (fill, border, ink) = crate::wallets::detail::ui::amber(tk);
    let button_label = tr("connections:coverage.attach.button", &[("wallet", &label)]);
    Some(
        col()
            .key("connection-exchange-attach")
            .w_full()
            .padding(tk.r(0.75))
            .gap(tk.r(0.5))
            .radius(tk.r(0.375))
            .fill(fill)
            .border(1.0, border)
            .border_layout()
            .role("status")
            .child(
                text(tr(
                    "connections:coverage.attach.body",
                    &[("provider", provider), ("wallet", &label)],
                ))
                .font(tk.tsm(400.0))
                .color(ink)
                .wrap()
                .w_full(),
            )
            .child(
                crate::txdetail::widgets::button(
                    tk,
                    "connection-exchange-attach-submit",
                    crate::txdetail::widgets::Variant::Outline,
                    crate::txdetail::widgets::Size::Sm,
                    None,
                    &button_label,
                    true,
                )
                .on_press(move |a: &mut App| {
                    stm(a).attach_wallet = Some(id.clone());
                    crate::wallets::add::submit_setup(a);
                }),
            ),
    )
}

/// Whether adding waits for its own test of the key.
pub(super) fn adding(app: &App) -> bool {
    st(app).adding.is_some()
}

const REFUSAL: &str = "exchange-test-refusal";

/// Brings the reason into view after a press on Add that added nothing.
pub(super) fn reveal(app: &mut App, tx: &mut Tx) -> bool {
    let shown = std::mem::take(&mut stm(app).reveal);
    if shown {
        tx.scroll_into_view(REFUSAL);
    }
    shown
}

/// Add tests a key that was not tested yet, and goes on by itself when the test passes. A key
/// the exchange reports as able to do more than read does not pass.
pub(super) fn test_first(a: &mut App) -> bool {
    if tested(st(a)) {
        return false;
    }
    run_test(a);
    stm(a).adding = st(a).test.is_some().then(|| pressed(a));
    true
}

/// What a press on Add goes on with.
fn pressed(a: &App) -> (String, bool) {
    let form = &a.wallets.add.form;
    (form.label.text.clone(), form.sync_after)
}

fn run_test(a: &mut App) {
    let s = st(a);
    let c = credentials(s);
    if model::credential_issue(&c).is_some() || s.test.is_some() {
        return;
    }
    let (id, ticket) = a.send_independent(
        "ui.connections.exchange.test",
        Value::Object(model::credential_args(&c)),
        "wallets.exchange.test",
    );
    let s = stm(a);
    s.outcome = None;
    s.test = Some(SetupRead {
        id,
        ticket,
        inputs: c,
    });
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    match tag {
        "wallets.exchange.upkeep_status" | "wallets.exchange.upkeep_sync" => {
            upkeep::on_reply(app, tag, r);
        }
        "wallets.exchange.refresh_status" | "wallets.exchange.refresh_sync" => {
            refresh::on_reply(app, tag, r)
        }
        "wallets.exchange.test" => {
            if !st(app)
                .test
                .as_ref()
                .is_some_and(|test| test.ticket.answers(app))
            {
                return;
            }
            let s = stm(app);
            let Some(SetupRead { inputs: sent, .. }) = s.test.take() else {
                return;
            };
            let adding = std::mem::take(&mut s.adding);
            s.outcome = Some(match &r.error {
                None => Outcome {
                    credentials: sent,
                    result: Some((
                        r.data["ok"].as_bool().unwrap_or(false),
                        r.data["read_only"].as_bool(),
                    )),
                    error: None,
                },
                Some(m) => Outcome {
                    credentials: sent,
                    result: None,
                    error: Some(ErrorInfo::from_reply(&r.error_detail, Some(m))),
                },
            });
            let Some(adding) = adding else { return };
            if !tested(st(app)) {
                stm(app).attach_wallet = None;
                stm(app).reveal = true;
            } else if adding == pressed(app) {
                crate::wallets::add::submit_setup(app);
            } else {
                // Changed meanwhile: only another press says that this is meant.
                stm(app).attach_wallet = None;
            }
        }
        "wallets.exchange.status" => {
            let asked = stm(app).statuses.pop_front();
            let s = &mut stm(app).sync;
            // Another wallet's page since: not this page's status.
            if asked.is_none() || asked != s.wallet {
                return;
            }
            match &r.error {
                None => {
                    s.row = r.data["connections"]
                        .as_array()
                        .and_then(|a| a.first())
                        .cloned();
                    s.status_error = None;
                }
                Some(m) => s.status_error = Some(ErrorInfo::from_reply(&r.error_detail, Some(m))),
            }
        }
        "wallets.exchange.sync" => {
            // The wallet this sync was for, whichever wallet's page is open now.
            let Some(index) = st(app)
                .syncs
                .iter()
                .position(|sync| sync.ticket.answers(app))
            else {
                return;
            };
            let SyncRequest {
                wallet,
                label,
                exchange,
                ..
            } = stm(app).syncs.remove(index);
            match &r.error {
                None => {
                    // New rows, rows already in the book, updated rows, and the values it kept
                    // (docs/reference/imports.md#re-importing-a-newer-export).
                    let body = crate::wallets::reimport::toast_body(&label, &r.data);
                    let title = t("chrome:notifications.result.connectionSynced.title");
                    let clock = app.clock;
                    app.shell
                        .note(&title, Some(body.clone()), ToastTone::Success, clock);
                    app.toast(
                        ToastTone::Success,
                        &title,
                        Some(body),
                        Some("exchange-sync"),
                    );
                }
                // Rows that look like rows the book has: nothing failed, the card asks (from the
                // session's last sync); a short note says where.
                Some(_) if crate::wallets::reimport::Refusal::of(&r.error_detail).is_some() => {
                    sync_paused(app, &label);
                }
                Some(m) => {
                    let info = ErrorInfo::from_reply(&r.error_detail, Some(m));
                    let provider = provider_name(&exchange);
                    let msg = error_text(provider, &info);
                    let title = tr(
                        "chrome:notifications.condition.connectionSyncFailed.titleNamed",
                        &[("name", &label)],
                    );
                    let clock = app.clock;
                    app.shell
                        .note(&title, Some(msg.clone()), ToastTone::Error, clock);
                    app.toast(ToastTone::Error, &title, Some(msg), Some("exchange-sync"));
                    if stm(app).sync.wallet.as_deref() == Some(wallet.as_str()) {
                        stm(app).sync.last_error = Some(info);
                    }
                }
            }
            // `status.refetch()`, and the mutation invalidates every read.
            stm(app).statuses.push_back(wallet.clone());
            app.send(
                "ui.connections.exchange.status",
                json!({"wallet": wallet}),
                "wallets.exchange.status",
            );
            app.refresh_reads();
        }
        _ => {}
    }
}

/// A later wallet's success can replace the toast during a refresh. Keep the
/// decision in the notification center as well.
pub(in crate::wallets) fn sync_paused(app: &mut App, label: &str) {
    let title = t("connections:reimport.refusal.syncToastTitle");
    let body = tr(
        "connections:reimport.refusal.syncToastBody",
        &[("label", label)],
    );
    app.shell
        .note(&title, Some(body.clone()), ToastTone::Info, app.clock);
    app.toast(ToastTone::Info, &title, Some(body), Some("exchange-sync"));
}

/// The exchange of wallet `c` (`exchangeApiKind(walletDetail)`): the wallets list's row, which
/// must name a backend (a CSV-imported wallet of an exchange kind is no API connection); the
/// snapshot's kind only when the list has no row for it.
pub fn exchange_of(app: &App, c: &Conn) -> Option<String> {
    let listed = app
        .read("ui.wallets.list")
        .and_then(|d| d["wallets"].as_array())
        .and_then(|a| a.iter().find(|w| w["id"].as_str() == Some(c.id.as_str())));
    match listed {
        Some(w) => model::api_kind(
            w["kind"].as_str().unwrap_or(""),
            w["backend"]["name"].as_str(),
        ),
        None => model::is_kind(&c.kind).then(|| c.kind.trim().to_lowercase()),
    }
}

/// Starts the local status read once per exchange wallet.
pub fn sync_poll(app: &mut App, tx: &mut Tx, c: &Conn) -> bool {
    if std::mem::take(&mut stm(app).sync.focus_sync) {
        tx.focus("exchange-sync-now".to_owned(), true);
    }
    sync_prime(app, c)
}

/// `sync_poll` without a `Tx` (headless scenes).
pub fn sync_prime(app: &mut App, c: &Conn) -> bool {
    let Some(ex) = exchange_of(app, c) else {
        return false;
    };
    if st(app).sync.wallet.as_deref() == Some(c.id.as_str()) {
        return false;
    }
    stm(app).sync = SyncState {
        wallet: Some(c.id.clone()),
        label: c.label.clone(),
        exchange: ex,
        ..SyncState::default()
    };
    stm(app).statuses.push_back(c.id.clone());
    app.send(
        "ui.connections.exchange.status",
        json!({"wallet": c.id}),
        "wallets.exchange.status",
    );
    true
}

/// Sync `c` from its exchange (`ui.connections.exchange.sync`), as its sync card's button does.
pub fn sync_wallet(app: &mut App, c: &Conn) {
    sync_prime(app, c);
    if st(app).sync.wallet.as_deref() == Some(c.id.as_str()) {
        run_sync(app);
    }
}

/// Card, wallet menu and first sync all cover their wallet during a refresh.
fn manual_wallets(app: &App) -> impl Iterator<Item = &str> {
    st(app)
        .syncs
        .iter()
        .map(|sync| sync.wallet.as_str())
        .chain(crate::wallets::bulk::pending_exchange(app))
        .chain(super::submit::syncing_exchanges(app))
}

pub(in crate::wallets) fn manual_started(app: &mut App, wallet: &str) {
    stm(app).refresh.manual_started(wallet);
}

pub(in crate::wallets) fn pending_for(app: &App, wallet: &str) -> bool {
    let refresh = &st(app).refresh;
    manual_wallets(app).any(|id| id == wallet)
        || upkeep::reads(app, wallet)
        || (shown_wallet(app) == Some(wallet)
            && st(app)
                .sync
                .row
                .as_ref()
                .is_some_and(|row| row["syncing"] == true)
            && super::submit::creating_exchange(app))
        || (refresh.session == app.session
            && refresh.running.as_ref().is_some_and(|(id, _)| id == wallet))
}

/// Whether the shown wallet has a sync in flight.
pub fn sync_pending(app: &App) -> bool {
    shown_wallet(app).is_some_and(|wallet| pending_for(app, wallet))
}

/// The wallet the exchange card shows.
pub fn shown_wallet(app: &App) -> Option<&str> {
    st(app).sync.wallet.as_deref()
}

/// A sync can finish while the user is already looking at the saved wallet.
pub(super) fn card_result(app: &mut App, wallet: Option<&str>, error: Option<ErrorInfo>) {
    if wallet.is_some_and(|id| !id.is_empty() && shown_wallet(app) == Some(id)) {
        stm(app).sync.last_error = error;
        refresh_status(app);
    }
}

/// Saving succeeded. Retry or answer the paused import on the saved wallet.
pub(super) fn show_saved_wallet(
    app: &mut App,
    wallet: &str,
    label: String,
    exchange: &str,
    error: Option<ErrorInfo>,
) {
    app.navigate(&format!("/connections/{wallet}"));
    stm(app).sync = SyncState {
        wallet: Some(wallet.to_owned()),
        label,
        exchange: exchange.to_owned(),
        last_error: error,
        focus_sync: true,
        ..SyncState::default()
    };
    refresh_status(app);
}

/// Read the shown wallet's local status again after a sync or scope change.
pub fn refresh_status(app: &mut App) {
    let Some(wallet) = st(app).sync.wallet.clone() else {
        return;
    };
    // The reply handler takes its wallet from this queue, as for `sync_prime`'s request.
    stm(app).statuses.push_back(wallet.clone());
    app.send(
        "ui.connections.exchange.status",
        json!({"wallet": wallet}),
        "wallets.exchange.status",
    );
}

/// Sync now (`state.sync()`), also after the asset scope notice stored `crypto`.
pub fn run_sync(a: &mut App) {
    sync_with(a, None);
}

/// Sync now with the user's answer to rows that look like rows the book has.
pub fn run_sync_answered(
    a: &mut App,
    question: &crate::wallets::reimport::Refusal,
    answer: crate::wallets::reimport::Answer,
) {
    let Some(row) = &st(a).sync.row else { return };
    let current = crate::wallets::reimport::Refusal::of(&row["last_sync"]["error"]);
    if current.as_ref() != Some(question)
        || row["wallet_id"].as_str() != st(a).sync.wallet.as_deref()
    {
        return;
    }
    stm(a).sync.focus_sync = true;
    sync_with(a, Some((question, answer)));
}

fn sync_with(
    a: &mut App,
    answer: Option<(
        &crate::wallets::reimport::Refusal,
        crate::wallets::reimport::Answer,
    )>,
) {
    let s = &st(a).sync;
    let Some(wallet) = s.wallet.clone() else {
        return;
    };
    if sync_pending(a) {
        return;
    }
    let (label, exchange) = (s.label.clone(), s.exchange.clone());
    stm(a).sync.last_error = None;
    let mut args = json!({"wallet": wallet});
    if let Some((question, answer)) = answer {
        args = question.answered(&args, answer);
    }
    let (_, ticket) = a.send_independent(
        "ui.connections.exchange.sync",
        args,
        "wallets.exchange.sync",
    );
    manual_started(a, &wallet);
    stm(a).syncs.push(SyncRequest {
        wallet,
        label,
        exchange,
        ticket,
    });
}

// ---- view ---------------------------------------------------------------------------------

pub(in crate::wallets) fn error_text(provider: &str, e: &ErrorInfo) -> String {
    let (kind, wait) = model::explanation(e);
    let key = format!("connections:exchange.error.{kind}");
    let args = [("provider", provider)];
    match wait {
        Some(seconds) => tc(&key, seconds, &args),
        None => tr(&key, &args),
    }
}

/// `ExchangeErrorNotice`: the code's meaning, permissions still on, the daemon's message and
/// hint (`role="alert"`, destructive tint).
pub fn error_notice(tk: &Tk, provider: &str, e: &ErrorInfo) -> El {
    let (kind, _) = model::explanation(e);
    let explanation = error_text(provider, e);
    let perms = model::refused_permissions(e);
    let ink = tk.destructive;
    let (fill, border) = crate::ui::destructive_tint(tk);
    let mut c = crate::ui::tinted_box(tk, fill, border)
        .gap(tk.r(0.25))
        .role("alert")
        .child(text(explanation).font(tk.txs(500.0)).color(ink).wrap());
    if !perms.is_empty() {
        c = c.child(xs(
            tk,
            tr(
                "connections:exchange.error.permissions",
                &[("list", &perms.join(", "))],
            ),
            ink,
        ));
    }
    if !matches!(
        kind,
        "needsRust"
            | "rateLimited"
            | "retryAfter"
            | "blocked"
            | "unavailable"
            | "credentialEcho"
            | "sourceChanged"
            | "readBusy"
            | "fullHistory"
            | "coinbaseKey"
            | "krakenSecret"
            | "bitpandaWrite"
            | "bitpandaRead"
            | "clock"
            | "ipDenied"
            | "inactive"
            | "writeAccess"
            | "locked"
    ) {
        if let Some(m) = e.message.as_deref().filter(|m| !m.is_empty()) {
            c = c.child(xs(
                tk,
                tr("connections:exchange.error.serverSaid", &[("message", m)]),
                ink,
            ));
        }
        if let Some(h) = &e.hint {
            c = c.child(xs(tk, h.clone(), ink));
        }
    }
    c
}

/// `<code>` inside the guide's lists.
fn code(tk: &Tk, s: &str) -> El {
    // Bitfinex's permission names can run past half the dialog.
    text(s.to_owned())
        .font(tk.txs(400.0).mono())
        .color(tk.fg)
        .wrap()
}

fn read_status(tk: &Tk, (number, wait): (usize, usize)) -> El {
    let line = tr(
        if wait > 0 {
            "connections:exchange.progress.pause"
        } else {
            "connections:exchange.progress.request"
        },
        &[
            ("number", &number.to_string()),
            ("seconds", &wait.to_string()),
        ],
    );
    xs(tk, line, tk.muted_fg).key("exchange-read-progress")
}

/// A setup progress record lives only as long as that exact input's
/// request. A dismissed job or another wallet must not update this form.
pub(super) fn setup_progress(app: &App, tk: &Tk, checking: Option<&str>) -> Option<El> {
    let id = checking.or_else(|| super::st(app).job.as_ref()?.request_id.as_deref())?;
    Some(read_status(tk, app.exchange_progress(id)?))
}

/// `ExchangeApiSetupPanel`.
pub fn panel(
    app: &App,
    _cx: &mut Cx<App>,
    tk: &Tk,
    _layer: &mut Vec<El>,
    exchange: &str,
    label_field: El,
    footer: El,
) -> El {
    let s = st(app);
    let provider = provider_name(exchange);
    let guide = model::key_guide(exchange);
    let need_secret = model::needs_secret(exchange);
    let creds = Credentials {
        exchange: exchange.to_owned(),
        ..credentials(s)
    };
    let issue = model::credential_issue(&creds);
    let ok_tested = s.outcome.as_ref().is_some_and(|o| {
        o.result.is_some_and(|r| r.0) && model::same_credentials(&creds, Some(&o.credentials))
    });
    let field_err = |f: &str| {
        (s.show_errors && issue == Some(f)).then(|| t(&format!("connections:exchange.issue.{f}")))
    };

    let list = |title: String, items: &'static [&'static str]| -> El {
        let mut ul = col()
            .w_full()
            .mt(tk.r(0.25))
            .role("list")
            .label(title.clone());
        for it in items {
            // A permission name stays verbatim; a locale key is explanatory prose.
            let item = if it.starts_with("connections:") {
                text(t(it)).font(tk.txs(400.0)).color(tk.fg).wrap()
            } else {
                code(tk, it)
            };
            ul = ul.child(form::list_item(tk, "•", item));
        }
        col()
            .min_w(0.0)
            .child(text(title).font(tk.txs(500.0)).color(tk.fg))
            .child(ul)
    };
    let url = guide.key_page_url;
    let guide_key = if model::is_kind(exchange) {
        exchange
    } else {
        "kraken"
    };
    let mut guide_box = col()
        .w_full()
        .px(tk.r(0.75))
        .py(tk.r(0.75))
        .gap(tk.r(0.5))
        .radius(tk.r(0.375))
        .border(1.0, tk.border)
        .border_layout()
        .fill(tk.muted.alpha(0.3))
        .role("region")
        .label(t("connections:exchange.guide.title"))
        .child(
            row()
                .gap(tk.r(0.5))
                .center_y()
                .child(ic(&I::KEY_ROUND, tk.r(1.0), tk.fg))
                .child(
                    text(t("connections:exchange.guide.title"))
                        .font(tk.tsm(500.0))
                        .color(tk.fg)
                        .role("heading"),
                ),
        )
        .child(xs(
            tk,
            t(&format!("connections:exchange.guide.{guide_key}")),
            tk.muted_fg,
        ))
        .child(form::grid2(
            tk.r(0.5),
            vec![
                list(t("connections:exchange.guide.grant"), guide.grant),
                list(t("connections:exchange.guide.deny"), guide.deny),
            ],
        ))
        .child(
            row().child(
                button(
                    tk,
                    "exchange-key-page",
                    Variant::Link,
                    Size::Xs,
                    Some(&I::EXTERNAL_LINK),
                    &tr("connections:exchange.guide.open", &[("provider", provider)]),
                    true,
                )
                .on_press(move |a: &mut App, tx: &mut Tx| {
                    stm(a).link_error = None;
                    if let Err(e) = tx.open_url(url) {
                        stm(a).link_error = Some(format!("{e:?}"));
                    }
                }),
            ),
        );
    if let Some(e) = &s.link_error {
        guide_box = guide_box.child(field_error(tk, e.clone(), false));
    }

    let key_label = t(if exchange == "coinbase" {
        "connections:exchange.field.coinbaseName"
    } else {
        "connections:exchange.field.apiKey"
    });
    let mut out = col()
        .key("exchange-setup")
        .w_full()
        .min_w(0.0)
        .gap(tk.r(1.0))
        .child(
            text(tr("connections:exchange.intro", &[("provider", provider)]))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .wrap(),
        )
        .child(label_field)
        .child(guide_box)
        .child(setup_field(
            tk,
            &key_label,
            input(
                tk,
                "exchange-api-key",
                &s.api_key,
                |a: &mut App| &mut a.wallets.add.exchange.api_key,
                &key_label,
                None,
                true,
                credentials_changed,
            ),
            field_err("api_key"),
            None,
        ));
    if need_secret {
        let lbl = t(model::secret_label_key(exchange));
        out = out.child(setup_field(
            tk,
            &lbl,
            input(
                tk,
                "exchange-api-secret",
                &s.api_secret,
                |a: &mut App| &mut a.wallets.add.exchange.api_secret,
                &lbl,
                None,
                true,
                credentials_changed,
            ),
            field_err("api_secret"),
            None,
        ));
    }
    out = out.child(xs(tk, t("connections:exchange.field.stored"), tk.muted_fg));

    let pending = s.test.is_some();
    let mut test_btn = button_busy(
        tk,
        "exchange-test",
        Variant::Outline,
        Size::Sm,
        pending,
        None,
        &if pending {
            t("connections:exchange.test.pending")
        } else {
            t("connections:exchange.test.button")
        },
        issue.is_none() && !pending,
    );
    if issue.is_none() && !pending {
        test_btn = test_btn.on_press(run_test);
    }
    let mut test = col()
        .w_full()
        .gap(tk.r(0.5))
        .child(xs(
            tk,
            tr(
                "connections:exchange.test.explain",
                &[("provider", provider)],
            ),
            tk.muted_fg,
        ))
        .child(row().child(test_btn));
    if ok_tested && let Some((_, read_only)) = s.outcome.as_ref().and_then(|o| o.result) {
        let ro = read_only == Some(true);
        let tone = if ro { Tone::Good } else { Tone::Warning };
        let (b, f, ink) = form::tone_colors(tk, tone);
        test = test.child(
            row()
                .w_full()
                .px(tk.r(0.75))
                .py(tk.r(0.5))
                .gap(tk.r(0.5))
                .items_start()
                .radius(tk.r(0.375))
                .fill(f)
                .border(1.0, b)
                .border_layout()
                .role("status")
                .child(
                    ic(
                        if ro {
                            &I::SHIELD_CHECK
                        } else {
                            &I::SHIELD_ALERT
                        },
                        tk.r(1.0),
                        ink,
                    )
                    .mt(tk.r(0.125)),
                )
                .child(
                    xs(
                        tk,
                        tr(
                            if ro {
                                "connections:exchange.test.okReadOnly"
                            } else {
                                "connections:exchange.test.okUnknown"
                            },
                            &[("provider", provider)],
                        ),
                        ink,
                    )
                    .grow(1.0)
                    .min_w(0.0),
                ),
        );
    }
    if let Some(o) = &s.outcome
        && let Some(e) = o
            .error
            .as_ref()
            .filter(|_| model::same_credentials(&creds, Some(&o.credentials)))
    {
        test = test.child(
            col()
                .key(REFUSAL)
                .w_full()
                .child(error_notice(tk, provider, e)),
        );
    }
    out.child(test)
        .children(setup_progress(
            app,
            tk,
            s.test.as_ref().map(|test| test.id.as_str()),
        ))
        .child(footer)
}

/// `ExchangeSyncCard` for wallet `c` (nothing when it isn't an exchange wallet).
pub fn sync_card(app: &App, _cx: &mut Cx<App>, tk: &Tk, c: &Conn, disabled: bool) -> El {
    let Some(ex) = exchange_of(app, c) else {
        return col();
    };
    let s = &st(app).sync;
    let provider = provider_name(&ex);
    let mine = s.wallet.as_deref() == Some(c.id.as_str());
    let row_v = if mine { s.row.as_ref() } else { None };
    let status_error = if mine { s.status_error.as_ref() } else { None };
    let needs_rust =
        status_error.is_some_and(|e| model::error_kind(e.code.as_deref()) == "needsRust");
    let last = row_v
        .and_then(|r| r.get("last_sync"))
        .filter(|l| l.is_object());
    let last_err = if mine { s.last_error.clone() } else { None };
    let error = last_err.or_else(|| {
        last.filter(|l| l["status"] == "error")
            .and_then(|l| l.get("error"))
            .filter(|e| e.is_object())
            .map(|e| ErrorInfo::from_reply(e, None))
    });
    let key_stored: Option<bool> = row_v.map(|r| {
        r["backend_configured"].as_bool().unwrap_or(false)
            && r["has_api_key"].as_bool().unwrap_or(false)
    });
    let ok_last = last.filter(|l| l["status"] == "ok");
    let balance = ok_last
        .and_then(|l| l.get("provider_balance"))
        .and_then(balance_text);
    let assets = ok_last.and_then(|l| crate::wallets::assets::model::read(l.get("assets")));
    let scope = row_v
        .and_then(|r| crate::wallets::assets::model::Scope::parse(&r["asset_scope"]))
        .unwrap_or_default();
    let pending = mine && sync_pending(app);
    let enabled = !(disabled || pending || needs_rust || key_stored == Some(false));

    let mut sync_btn = button_busy(
        tk,
        "exchange-sync-now",
        Variant::Outline,
        Size::Sm,
        pending,
        Some(&I::REFRESH_CW),
        &if pending {
            t("connections:exchange.sync.running")
        } else {
            t("connections:exchange.sync.button")
        },
        enabled,
    );
    if enabled {
        sync_btn = sync_btn.on_press(run_sync);
    }
    let title = tr("connections:exchange.sync.title", &[("provider", provider)]);
    let mut about = tr("connections:exchange.sync.body", &[("provider", provider)]);
    if app.prefs.keep_current {
        about = format!("{about} {}", t("connections:exchange.sync.daily"));
    }
    let head = row()
        .w_full()
        .gap(tk.r(0.75))
        .items_start()
        .justify_between()
        .child(
            col()
                .min_w(0.0)
                .grow(1.0)
                .gap(tk.r(0.25))
                .child(
                    row()
                        .gap(tk.r(0.5))
                        .center_y()
                        .child(ic(&I::KEY_ROUND, tk.r(1.0), tk.fg))
                        .child(
                            text(title.clone())
                                .font(tk.tsm(500.0))
                                .color(tk.fg)
                                .role("heading"),
                        ),
                )
                .child(xs(tk, about, tk.muted_fg)),
        )
        .child(sync_btn);
    let mut card = crate::ui::surface(tk)
        .key("exchange-sync-card")
        .w_full()
        .padding(tk.r(1.0))
        .gap(tk.r(0.75))
        .role("region")
        .label(title)
        .child(head);
    if pending && let Some(progress) = app.wallet_progress(&c.id) {
        card = card.child(read_status(tk, progress));
    }

    if let (true, Some(e)) = (needs_rust, status_error) {
        card = card.child(error_notice(tk, provider, e));
    } else {
        let key_text = match key_stored {
            None => "…".to_owned(),
            Some(true) => tr(
                "connections:exchange.sync.keyStored",
                &[(
                    "backend",
                    row_v.and_then(|r| r["backend"].as_str()).unwrap_or(""),
                )],
            ),
            Some(false) => t("connections:exchange.sync.keyMissing"),
        };
        let last_text = match last {
            None => t("connections:exchange.sync.never"),
            Some(l) if l["status"] == "ok" => tr(
                "connections:exchange.sync.ok",
                &[
                    (
                        "time",
                        &super::btcpay::format_medium(l["at"].as_str().unwrap_or("")),
                    ),
                    (
                        "imported",
                        &crate::format::count(l["imported"].as_u64().unwrap_or(0) as usize),
                    ),
                    (
                        "fetched",
                        &crate::format::count(l["fetched"].as_u64().unwrap_or(0) as usize),
                    ),
                ],
            ),
            Some(l) => tr(
                "connections:exchange.sync.failed",
                &[(
                    "time",
                    &super::btcpay::format_medium(l["at"].as_str().unwrap_or("")),
                )],
            ),
        };
        let pair = |dt: String, dd: String| -> El {
            // The value names a backend, whose name is one unbreakable word: it may break
            // anywhere rather than run past the card.
            row()
                .w_full()
                .min_w(0.0)
                .py(tk.r(0.375))
                .gap(tk.r(0.75))
                .justify_between()
                .border_sides([0.0, 0.0, 1.0, 0.0], tk.border.alpha(tk.border.a * 0.6))
                .border_layout()
                .child(text(dt).font(tk.txs(400.0)).color(tk.muted_fg))
                .child(
                    text(dd)
                        .font(tk.txs(500.0))
                        .color(tk.fg)
                        .wrap_anywhere()
                        .shrink()
                        .min_w(0.0),
                )
        };
        card = card.child(form::grid2(
            tk.r(1.5),
            vec![
                pair(t("connections:exchange.sync.key"), key_text),
                pair(t("connections:exchange.sync.lastSync"), last_text),
            ],
        ));
        if let Some(b) = &balance {
            let hide = b.masked && app.prefs.hide_sensitive();
            card = card.child(
                row()
                    .w_full()
                    .py(tk.r(0.375))
                    .gap(tk.r(0.75))
                    .justify_between()
                    .border_sides([0.0, 0.0, 1.0, 0.0], tk.border.alpha(tk.border.a * 0.6))
                    .border_layout()
                    .child(
                        text(tr(
                            "connections:exchange.sync.balance",
                            &[("provider", provider)],
                        ))
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg),
                    )
                    .child(crate::ui::sensitive(
                        b.text.clone(),
                        tk.txs(500.0),
                        tk.fg,
                        hide,
                    )),
            );
        }
    }
    // Binance's API lists no spot trades: say so on every card, so a
    // balance mismatch has its likely reason beside it.
    if let Some(note) = model::card_note(&ex) {
        card = card.child(xs(tk, t(note), tk.muted_fg));
    }
    if balance.as_ref().is_some_and(|b| b.mismatch) {
        card = card.child(xs(
            tk,
            tr(
                "connections:exchange.sync.balanceMismatchNote",
                &[("provider", provider)],
            ),
            form::amber_ink(tk),
        ));
    }
    if let Some(last) = ok_last {
        let (skipped, unsettled) = model::skipped_counts(&last["skipped"]);
        for (key, count) in [
            ("connections:exchange.sync.skipped", skipped),
            ("connections:exchange.sync.unsettled", unsettled),
        ] {
            if count > 0 {
                card = card.child(xs(tk, tc(key, count, &[]), tk.muted_fg));
            }
        }
    }
    if let (Some(r), false) = (row_v, needs_rust)
        && let Some(wallet) = r["wallet_id"].as_str()
        && let Some(notice) = crate::wallets::assets::view(
            app,
            tk,
            crate::wallets::assets::Input {
                surface: crate::wallets::assets::Surface::Card,
                wallet,
                scope,
                assets: assets.as_ref(),
                swap_pairs: ok_last.and_then(|l| l["swap_pairs"].as_u64()),
                rerun: crate::wallets::assets::model::Rerun::Sync,
                disabled: disabled || pending,
            },
        )
    {
        card = card.child(notice);
    }
    if let Some(line) = ok_last.and_then(crate::wallets::reimport::corrections_line) {
        card = card.child(xs(tk, line, tk.muted_fg));
    }
    // The last sync stopped at rows that look like rows the book has: ask instead of failing.
    let refusal = last
        .filter(|l| l["status"] == "error")
        .and_then(|l| crate::wallets::reimport::Refusal::of(&l["error"]));
    if let (Some(r), false) = (refusal, needs_rust) {
        let question = r.clone();
        card = card.child(crate::wallets::reimport::refusal_view(
            app,
            tk,
            "exchange-refusal",
            &r,
            true,
            !enabled,
            move |a, answer| run_sync_answered(a, &question, answer),
        ));
    } else if let (Some(e), false) = (&error, needs_rust) {
        card = card.child(error_notice(tk, provider, e));
    }
    // The last sync's outcome is stored with the book now (no "kept until restart" note).
    card
}

/// The card's provider balance line (`ExchangeProviderBalance`, Bitpanda only).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BalanceText {
    pub text: String,
    /// The book and the exchange disagree: the card adds a note.
    pub mismatch: bool,
    /// An amount the privacy mode hides.
    pub masked: bool,
}

/// `provider_balance` as the card states it: unavailable, matches, or both amounts.
pub fn balance_text(b: &Value) -> Option<BalanceText> {
    let amount = |k: &str| {
        format!(
            "₿ {}",
            model::format_msat_as_btc(b[k].as_i64().unwrap_or(0))
        )
    };
    let (text, mismatch) = match b["status"].as_str()? {
        "unavailable" => {
            return Some(BalanceText {
                text: t("connections:exchange.sync.balanceUnavailable"),
                mismatch: false,
                masked: false,
            });
        }
        "matches" => (
            tr(
                "connections:exchange.sync.balanceMatches",
                &[("amount", &amount("provider_msat"))],
            ),
            false,
        ),
        "mismatch" => (
            tr(
                "connections:exchange.sync.balanceMismatch",
                &[
                    ("amount", &amount("provider_msat")),
                    ("book", &amount("book_msat")),
                ],
            ),
            true,
        ),
        _ => return None,
    };
    Some(BalanceText {
        text,
        mismatch,
        masked: true,
    })
}

// ---- scenes -------------------------------------------------------------------------------

/// The catalog source of an exchange's API setup (`binance-api`, `bitvavo-api`, `bitstamp-api`,
/// `bitcoinde-api`, whose CSV import has the plain name; the others share the name).
pub fn source_id(ex: &str) -> &str {
    match ex {
        "binance" => "binance-api",
        "bitvavo" => "bitvavo-api",
        "bitstamp" => "bitstamp-api",
        "bitcoinde" => "bitcoinde-api",
        _ => ex,
    }
}

fn scene_open(a: &mut App, ex: &str) {
    crate::wallets::add::open(a, Some(source_id(ex)));
    crate::wallets::common::settle(a);
    if st(a).exchange != ex {
        reset(a, ex);
    }
}

/// SYNTHETIC: a Test connection outcome as the daemon would report it (nothing is contacted).
fn fake_test(a: &mut App, ok: bool, read_only: Option<bool>, error: Option<ErrorInfo>) {
    let s = stm(a);
    s.api_key = TextEdit::new("synthetic-not-a-key");
    s.api_secret = TextEdit::new("synthetic-not-a-secret");
    s.outcome = Some(Outcome {
        credentials: credentials(s),
        result: ok.then_some((true, read_only)),
        error,
    });
}

/// SYNTHETIC: an exchange wallet for the sync card (the demo book has none): the exchange the
/// card scene set up, Kraken by default.
pub fn synthetic_conn_for(ex: &str) -> Conn {
    let ex = if model::is_kind(ex) { ex } else { "kraken" };
    Conn::parse(&json!({"id": format!("synthetic-{ex}"), "kind": ex,
        "label": provider_name(ex), "status": "idle", "balance": 0}))
}

pub fn synthetic_conn() -> Conn {
    synthetic_conn_for("kraken")
}

/// SYNTHETIC: the sync card's status as the daemon reports a wallet synced this session.
pub fn synthetic_sync(a: &mut App) {
    let c = synthetic_conn();
    a.wallets.add.exchange.sync = SyncState {
        wallet: Some(c.id.clone()),
        label: c.label.clone(),
        exchange: "kraken".into(),
        row: Some(
            json!({"wallet_id": c.id, "wallet": "Kraken", "exchange": "kraken", "provider": "Kraken", "backend": "kraken-api", "backend_configured": true, "has_api_key": true, "has_api_secret": true,
            "last_sync": {"status": "ok", "at": "2026-11-13T12:34:00Z", "imported": 12, "fetched": 40, "skipped": {"fiat_only": 3}}}),
        ),
        ..SyncState::default()
    };
}

/// The `wallets-detail-exchange-card` harness page: the card for the synthetic wallet, as the
/// wallet detail places it (`kb-surface` in the page column).
pub fn card_scene_view(app: &App, cx: &mut Cx<App>, tk: &Tk) -> El {
    col().w_full().padding(tk.r(1.25)).child(sync_card(
        app,
        cx,
        tk,
        &synthetic_conn_for(&st(app).sync.exchange),
        false,
    ))
}

/// SYNTHETIC: an unresolved correction during this session. The two
/// versions exercise both the visible and masked comparison.
fn review_scene(a: &mut App, privacy: crate::app::Privacy) {
    a.navigate("/connections");
    a.wallets.add.exchange.card_scene = true;
    synthetic_sync(a);
    a.prefs.privacy = privacy;
    let last = &mut stm(a).sync.row.as_mut().unwrap()["last_sync"];
    *last = json!({
        "status": "error", "at": "2026-11-13T12:34:00Z",
        "error": {"code":"import_changed_rows", "details":{
            "changed_rows_digest":"a".repeat(43), "corrected":1,
            "rows":[{"kind":"corrected", "occurred_at":"2025-01-02T10:00:00Z", "asset":"BTC",
                "stored_amount":"0.12345678901", "file_amount":"0.12345678902",
                "stored_fee":"0.0001", "file_fee":"0.0002"}]
        }}
    });
}

pub const SCENES: &[crate::app::Scene] = &[
    ("wallets-add-exchange-kraken", |a| scene_open(a, "kraken")),
    ("wallets-add-exchange-coinbase", |a| {
        scene_open(a, "coinbase")
    }),
    ("wallets-add-exchange-binance", |a| scene_open(a, "binance")),
    ("wallets-add-exchange-bitpanda", |a| {
        scene_open(a, "bitpanda")
    }),
    // Submitted with nothing pasted: the key error.
    ("wallets-add-exchange-kraken-errors", |a| {
        scene_open(a, "kraken");
        stm(a).show_errors = true;
    }),
    // SYNTHETIC: a passing test that confirms the key is read-only.
    ("wallets-add-exchange-binance-ok", |a| {
        scene_open(a, "binance");
        fake_test(a, true, Some(true), None);
    }),
    // SYNTHETIC: a refused key with the permissions it still holds.
    ("wallets-add-exchange-binance-refused", |a| {
        scene_open(a, "binance");
        let e = ErrorInfo {
            code: Some("validation".into()),
            message: Some("API key has trading permissions".into()),
            hint: Some("Edit the key's restrictions in Binance.".into()),
            details: Some(json!({"permissions": ["enableSpotAndMarginTrading"]})),
        };
        fake_test(a, false, None, Some(e));
    }),
    ("wallets-add-exchange-kraken-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_open(a, "kraken");
        fake_test(a, true, None, None);
    }),
    ("wallets-add-exchange-kraken-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        scene_open(a, "kraken");
    }),
    // SYNTHETIC: `ExchangeSyncCard` for a Kraken wallet synced this session (the demo book has
    // no exchange wallet); the harness mounts it full-page.
    ("wallets-detail-exchange-card", |a| {
        a.navigate("/connections");
        a.wallets.add.exchange.card_scene = true;
        synthetic_sync(a);
    }),
    ("wallets-detail-exchange-card-review", |a| {
        review_scene(a, crate::app::Privacy::Normal)
    }),
    ("wallets-detail-exchange-card-review-masked", |a| {
        review_scene(a, crate::app::Privacy::HideAmounts)
    }),
    ("wallets-add-exchange-bitvavo", |a| scene_open(a, "bitvavo")),
    ("wallets-add-exchange-bitstamp", |a| {
        scene_open(a, "bitstamp")
    }),
    ("wallets-add-exchange-bitfinex", |a| {
        scene_open(a, "bitfinex")
    }),
    ("wallets-add-exchange-bitcoinde", |a| {
        scene_open(a, "bitcoinde")
    }),
    // SYNTHETIC: a Bitpanda wallet whose last sync skipped other crypto assets and whose BTC
    // balance differs from the book's: the balance row, its note and the asset scope offer.
    ("wallets-detail-exchange-card-assets", |a| {
        a.navigate("/connections");
        a.wallets.add.exchange.card_scene = true;
        synthetic_assets_sync(a, "bitcoin");
    }),
    // SYNTHETIC: the same card with the confirmation open (a plaintext book's typed
    // acknowledgement), in German.
    ("wallets-detail-exchange-card-assets-confirm-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        a.navigate("/connections");
        a.wallets.add.exchange.card_scene = true;
        synthetic_assets_sync(a, "bitcoin");
        let wallet = synthetic_conn_for("bitpanda").id;
        crate::wallets::assets::scene_confirm(a, crate::wallets::assets::Surface::Card, &wallet);
    }),
    // SYNTHETIC: a wallet that tracks other crypto assets, with paired swaps and holdings no
    // scope imports.
    ("wallets-detail-exchange-card-crypto", |a| {
        a.navigate("/connections");
        a.wallets.add.exchange.card_scene = true;
        synthetic_assets_sync(a, "crypto");
    }),
];

/// SYNTHETIC: a Bitpanda wallet's status as the daemon reports it after a sync this session
/// that left assets out under scope `scope` (nothing is read from or written to the book).
fn synthetic_assets_sync(a: &mut App, scope: &str) {
    let c = synthetic_conn_for("bitpanda");
    let assets = if scope == "crypto" {
        json!({"scope": "crypto", "excluded": {"AAPL": 2, "XAU": 1}})
    } else {
        json!({"scope": "bitcoin", "skipped": {"ETH": 30, "SOL": 9, "BEST": 3}, "excluded": {"AAPL": 2}})
    };
    let mut row = json!({"wallet_id": c.id, "wallet": "Bitpanda", "exchange": "bitpanda", "provider": "Bitpanda", "backend": "bitpanda-api", "backend_configured": true, "has_api_key": true, "has_api_secret": null,
        "last_sync": {"status": "ok", "at": "2026-11-13T12:34:00Z", "imported": 12, "fetched": 54, "skipped": {},
            "provider_balance": {"status": "mismatch", "asset": "BTC", "provider_msat": 12_345_678_000_i64, "book_msat": 12_300_000_000_i64, "difference_msat": 45_678_000_i64},
            "assets": assets, "swap_pairs": if scope == "crypto" { 4 } else { 0 }}});
    if scope == "crypto" {
        row["asset_scope"] = json!("crypto");
    }
    a.wallets.add.exchange.sync = SyncState {
        wallet: Some(c.id.clone()),
        label: c.label.clone(),
        exchange: "bitpanda".into(),
        row: Some(row),
        ..SyncState::default()
    };
}

#[cfg(test)]
mod test_reply_tests {
    use super::*;
    use crate::app::tests::{answer, answer_error, drop_answers, quiet_app};

    fn request(app: &App, tag: &str, value: &str) -> String {
        app.pending
            .iter()
            .find(|(id, (t, _, _))| {
                let args = &app.sent_args[*id];
                *t == tag && (args["api_key"] == value || args["wallet"] == value)
            })
            .unwrap()
            .0
            .clone()
    }

    /// One press on Add tests the key and adds it; a refused key adds nothing.
    #[test]
    fn adding_tests_the_key_first() {
        const TEST: &str = "ui.connections.exchange.test";
        const CREATE: &str = "ui.connections.exchange.create";
        for (reply, added) in [
            (Ok(json!({"ok": true, "read_only": true})), 1),
            (Ok(json!({"ok": true, "read_only": null})), 1),
            (Ok(json!({"ok": false})), 0),
            (Err("auth_error"), 0),
        ] {
            let mut app = quiet_app();
            crate::wallets::add::open(&mut app, Some(source_id("binance")));
            crate::wallets::add::poll(&mut app, &mut Tx::default());
            let s = stm(&mut app);
            s.api_key.text = "synth etic\n".into();
            s.api_secret.text = "synthetic".into();
            let count = |app: &App, kind: &str| app.sent.iter().filter(|(k, _)| k == kind).count();
            crate::wallets::add::submit_setup(&mut app);
            assert!(adding(&app));
            crate::wallets::add::submit_setup(&mut app);
            assert_eq!((count(&app, TEST), count(&app, CREATE)), (1, 0));
            let id = request(&app, "wallets.exchange.test", "synthetic");
            drop_answers(&mut app);
            match reply {
                Ok(data) => answer(&mut app, &id, TEST, data),
                Err(code) => answer_error(&mut app, &id, json!({"code": code, "message": "No"})),
            }
            app.pump();
            assert!(!adding(&app));
            // The reason is brought into view, once.
            let tx = &mut Tx::default();
            assert_eq!(
                (reveal(&mut app, tx), reveal(&mut app, tx)),
                (added == 0, false)
            );
            assert_eq!(count(&app, CREATE), added);
        }
    }

    /// The test answers for what was pressed: a refused key leaves no wallet behind that the next
    /// press would add to, and a changed form is not saved half-way.
    #[test]
    fn a_press_on_add_goes_on_only_with_what_was_pressed() {
        const TEST: &str = "ui.connections.exchange.test";
        for (ok, renamed) in [(false, false), (true, true), (true, false)] {
            let mut app = quiet_app();
            crate::wallets::add::open(&mut app, Some(source_id("binance")));
            crate::wallets::add::poll(&mut app, &mut Tx::default());
            let s = stm(&mut app);
            s.api_key.text = "synthetic".into();
            s.api_secret.text = "synthetic".into();
            s.attach_wallet = Some("old".into());
            crate::wallets::add::submit_setup(&mut app);
            let id = request(&app, "wallets.exchange.test", "synthetic");
            if renamed {
                app.wallets.add.form.label = rune::TextEdit::new("Half a na");
            }
            drop_answers(&mut app);
            answer(&mut app, &id, TEST, json!({"ok": ok, "read_only": true}));
            app.pump();
            let sent = |kind: &&(String, Value)| kind.0 == "ui.connections.exchange.create";
            let created = app.sent.iter().find(sent).map(|(_, args)| &args["wallet"]);
            let goes_on = ok && !renamed;
            assert_eq!(created, goes_on.then_some(&json!("old")));
            assert!(goes_on || st(&app).attach_wallet.is_none());
        }
    }

    #[test]
    fn reopening_a_form_does_not_wait_for_or_accept_the_last_keys_answer() {
        let mut app = quiet_app();
        for key in ["earlier", "current"] {
            reset(&mut app, "kraken");
            let s = stm(&mut app);
            s.api_key.text = key.into();
            s.api_secret.text = "synthetic".into();
            run_test(&mut app);
        }
        let old = request(&app, "wallets.exchange.test", "earlier");
        let new = request(&app, "wallets.exchange.test", "current");
        assert!(
            app.sent
                .iter()
                .any(|(kind, args)| kind == "ui.connections.exchange.cancel"
                    && args["target_request_id"] == old
                    && args.get("api_key").is_none())
        );
        drop_answers(&mut app);
        answer(
            &mut app,
            &new,
            "ui.connections.exchange.test",
            json!({"ok":true}),
        );
        app.pump();
        assert!(tested(st(&app)));
        assert!(st(&app).test.is_none());
        assert!(app.read("ui.connections.exchange.test").is_none());
        answer_error(
            &mut app,
            &old,
            json!({"code":"auth_error","message":"old key"}),
        );
        app.pump();
        assert!(tested(st(&app)));
    }

    #[test]
    fn a_faster_wallet_gets_its_own_sync_result_while_the_first_is_still_waiting() {
        let mut app = quiet_app();
        for wallet in ["slow", "fast"] {
            let s = &mut stm(&mut app).sync;
            s.wallet = Some(wallet.into());
            s.label = wallet.into();
            s.exchange = "kraken".into();
            run_sync(&mut app);
        }
        let first = request(&app, "wallets.exchange.sync", "slow");
        let second = request(&app, "wallets.exchange.sync", "fast");
        drop_answers(&mut app);
        answer(
            &mut app,
            &first,
            "ui.connections.exchange.sync.progress",
            json!({"requests":8,"wait_seconds":12}),
        );
        answer(
            &mut app,
            &second,
            "ui.connections.exchange.sync.progress",
            json!({"requests":2,"wait_seconds":0}),
        );
        app.pump();
        assert_eq!(app.wallet_progress("slow"), Some((8, 12)));
        assert_eq!(app.exchange_progress(&second), Some((2, 0)));
        assert_eq!(app.wallet_progress("fast"), Some((2, 0)));
        assert_eq!(st(&app).syncs.len(), 2);
        answer_error(
            &mut app,
            &second,
            json!({"code":"rate_limited","message":"busy"}),
        );
        app.pump();
        assert!(!sync_pending(&app));
        assert_eq!(app.wallet_progress("fast"), None);
        assert_eq!(app.wallet_progress("slow"), Some((8, 12)));
        assert_eq!(st(&app).syncs.len(), 1);
        assert_eq!(st(&app).syncs[0].wallet, "slow");
        assert_eq!(st(&app).statuses.back().unwrap(), "fast");
        let detail = |app: &App| st(app).sync.last_error.as_ref().unwrap().code.clone();
        assert_eq!(detail(&app).as_deref(), Some("rate_limited"));
        drop_answers(&mut app);
        answer_error(
            &mut app,
            &first,
            json!({"code":"auth_error","message":"earlier"}),
        );
        app.pump();
        assert!(st(&app).syncs.is_empty());
        assert_eq!(app.wallet_progress("slow"), None);
        assert_eq!(st(&app).statuses.back().unwrap(), "slow");
        assert_eq!(detail(&app).as_deref(), Some("rate_limited"));
    }

    /// Codex 4682769616: "Add key to …" with Sync after sends the key for the existing wallet
    /// alone. The daemon refuses a new label, a preview token or an asset scope beside the
    /// wallet it attaches to, so the dialog asks nothing and syncs that wallet after the save.
    #[test]
    fn adding_a_key_to_an_existing_wallet_asks_nothing_and_sends_no_new_wallet_fields() {
        let mut app = crate::app::tests::quiet_app();
        crate::wallets::add::select_source_for_setup(&mut app, "kraken");
        app.wallets.add.form.label = rune::TextEdit::new("Kraken");
        app.wallets.add.form.sync_after = true;
        let s = stm(&mut app);
        s.api_key.text = "K".into();
        s.api_secret.text = "S".into();
        let c = credentials(st(&app));
        stm(&mut app).outcome = Some(Outcome {
            credentials: c,
            result: Some((true, Some(true))),
            error: None,
        });
        stm(&mut app).attach_wallet = Some("csv-wallet".into());
        crate::wallets::add::submit_setup(&mut app);
        let job = app.wallets.add.job.as_ref().expect("the save");
        let (kind, args) = job.sent.clone().expect("a request");
        assert_eq!(kind, "ui.connections.exchange.create");
        assert_eq!(args["wallet"], "csv-wallet");
        for field in ["label", "preview_token", "asset_scope"] {
            assert!(args.get(field).is_none(), "{field} is not sent");
        }
    }

    /// Codex 4660315083: "Add key to …" submits through validation, which builds the request
    /// once before the real build. The attachment target survives that first build, so the
    /// request sent names the wallet; only a save or another choice clears it.
    #[test]
    fn the_attachment_target_survives_validation() {
        let mut app = crate::app::tests::quiet_app();
        reset(&mut app, "kraken");
        let s = stm(&mut app);
        s.api_key.text = "K".into();
        s.api_secret.text = "S".into();
        let c = credentials(st(&app));
        stm(&mut app).outcome = Some(Outcome {
            credentials: c,
            result: Some((true, Some(true))),
            error: None,
        });
        stm(&mut app).attach_wallet = Some("csv-wallet".into());
        let validated = submit(&mut app, "Kraken").unwrap();
        let sent = submit(&mut app, "Kraken").unwrap();
        assert_eq!(validated["wallet"], json!("csv-wallet"));
        assert_eq!(sent["wallet"], json!("csv-wallet"));
        // The daemon refuses a label beside the wallet it attaches to.
        assert!(sent.get("label").is_none());
        // A refused save ends the attempt; a save or another choice clears it too.
        on_create_error(&mut app, &json!({"details": {}}));
        assert!(submit(&mut app, "Kraken").unwrap().get("wallet").is_none());
        stm(&mut app).attach_wallet = Some("csv-wallet".into());
        clear_attach(&mut app);
        assert!(submit(&mut app, "Kraken").unwrap().get("wallet").is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_balance_line_states_both_amounts_only_on_a_mismatch() {
        let m = balance_text(&json!({"status": "mismatch", "provider_msat": 150_000_000_000_i64, "book_msat": 1_000}))
            .unwrap();
        assert!(m.mismatch && m.masked);
        assert!(
            m.text.contains("₿ 1.50000000") && m.text.contains("₿ 0.00000001"),
            "{}",
            m.text
        );
        let ok = balance_text(&json!({"status": "matches", "provider_msat": 1})).unwrap();
        assert!(!ok.mismatch && ok.masked && ok.text.contains("₿ 0.00000000001"));
        let none = balance_text(&json!({"status": "unavailable", "reason": "ambiguous"})).unwrap();
        assert!(!none.mismatch && !none.masked);
        assert_eq!(balance_text(&json!({"status": "other"})), None);
        assert_eq!(balance_text(&json!({})), None);
    }

    #[test]
    fn every_exchange_opens_its_api_setup() {
        assert_eq!(source_id("bitvavo"), "bitvavo-api");
        assert_eq!(source_id("bitfinex"), "bitfinex");
        assert_eq!(source_id("kraken"), "kraken");
        for k in model::KINDS {
            assert_eq!(
                crate::wallets::add::meta::meta(source_id(k)).exchange,
                Some(k),
                "{k}"
            );
        }
    }
}
