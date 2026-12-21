//! The exchange syncs after a title-bar refresh (docs/reference/exchange-desktop.md): every
//! exchange API source with a key syncs after the book refresh, one request each, like the wallet
//! page's Sync now (`includeExchangeApis`). Background, startup and menu refreshes never sync an
//! exchange (docs/reference/privacy-and-security.md).

use serde_json::{Value, json};

use super::model::ErrorInfo;
use super::{st, stm};
use crate::app::{App, Reply, ToastTone};
use crate::i18n::{t, tc, tr};

/// One title-bar refresh's exchange syncs (an explicit click or its shortcut; background,
/// startup and menu refreshes never sync exchanges, docs/reference/privacy-and-security.md).
/// They belong to the book the click was made in: every request names it (`expected_scope`),
/// and a book switch or lock drops the rest (the shell orphans their answers).
#[derive(Default)]
pub struct RefreshRun {
    /// The daemon session the click was made in.
    pub session: u64,
    /// Exchange wallets with a key still to sync: (id, label).
    pub queue: std::collections::VecDeque<(String, String)>,
    /// The exchanges' status read that lists the targets is out.
    pub awaiting_status: bool,
    /// Manual syncs overlapping the status read already cover their wallets.
    covered: std::collections::BTreeSet<String>,
    /// The one syncing now: (id, label).
    pub running: Option<(String, String)>,
    /// Any sync of this run finished (the book re-reads at the end).
    pub synced: bool,
}

impl RefreshRun {
    /// Still listing or syncing: its requests can still answer.
    pub fn active(&self) -> bool {
        self.awaiting_status || self.running.is_some() || !self.queue.is_empty()
    }

    pub(super) fn manual_started(&mut self, wallet: &str) {
        if self.awaiting_status {
            self.covered.insert(wallet.to_owned());
        } else {
            self.queue.retain(|(id, _)| id != wallet);
        }
    }
}

/// After a title-bar refresh: every exchange API source with a key, one sync each, like the
/// wallet page's Sync now (a running job, then a result or a failure).
pub fn sync_after_refresh(app: &mut App) {
    // A run still listing or syncing in this session already covers every exchange: another
    // click does not replace it while its requests can still answer (Codex 4660319612).
    let current = &st(app).refresh;
    if current.session == app.session && current.active() {
        return;
    }
    let scope = app.expected_scope();
    stm(app).refresh = RefreshRun {
        session: app.session,
        awaiting_status: true,
        covered: super::manual_wallets(app).map(str::to_owned).collect(),
        ..RefreshRun::default()
    };
    app.send(
        "ui.connections.exchange.status",
        json!({"expected_scope": scope}),
        "wallets.exchange.refresh_status",
    );
}

/// The connection syncing now, for the notification center's running job.
pub fn refresh_running(app: &App) -> Option<&str> {
    st(app)
        .refresh
        .running
        .as_ref()
        .map(|(_, label)| label.as_str())
}

/// The exchange wallets a refresh syncs: a key is stored and the backend is configured.
pub fn refresh_targets(status: &Value) -> Vec<(String, String)> {
    status["connections"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| {
            row["backend_configured"] == true
                && row["has_api_key"] == true
                && row["syncing"] != true
        })
        .filter_map(|row| {
            let id = row["wallet_id"].as_str()?.to_owned();
            let label = row["wallet"].as_str().unwrap_or(&id).to_owned();
            Some((id, label))
        })
        .collect()
}

fn refresh_next(app: &mut App) {
    let next = stm(app).refresh.queue.pop_front();
    match next {
        Some((id, label)) => {
            stm(app).refresh.running = Some((id.clone(), label));
            let scope = app.expected_scope();
            app.send(
                "ui.connections.exchange.sync",
                json!({"wallet": id, "expected_scope": scope}),
                "wallets.exchange.refresh_sync",
            );
        }
        None => {
            let synced = std::mem::take(&mut stm(app).refresh);
            if synced.synced {
                app.refresh_reads();
            }
        }
    }
}

/// The wallet page's exchange card, when it shows `wallet`: its last error follows this sync and
/// its status is re-read, as after the card's own sync (Codex 4660319617).
pub(in crate::wallets) fn card_follows(app: &mut App, wallet: &str, r: &Reply) {
    let error = r
        .error
        .as_ref()
        .filter(|_| crate::wallets::reimport::Refusal::of(&r.error_detail).is_none())
        .map(|m| ErrorInfo::from_reply(&r.error_detail, Some(m)));
    super::card_result(app, Some(wallet), error);
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    if st(app).refresh.session != app.session {
        return;
    }
    if tag == "wallets.exchange.refresh_status" {
        let run = &mut stm(app).refresh;
        if !std::mem::take(&mut run.awaiting_status) {
            return;
        }
        if r.error.is_none() {
            run.queue = refresh_targets(&r.data)
                .into_iter()
                .filter(|(id, _)| !run.covered.contains(id))
                .collect();
        } else if r.error_detail["code"] != "stale_context" {
            let title = t("connections:exchange.sync.statusFailed");
            app.shell.note(&title, None, ToastTone::Error, app.clock);
            app.toast(ToastTone::Error, &title, None, Some("exchange-sync"));
        }
        return refresh_next(app);
    }
    let Some((wallet, label)) = stm(app).refresh.running.take() else {
        return;
    };
    match &r.error {
        // Another book is open now: the rest of the run is not this book's.
        Some(_) if r.error_detail["code"] == "stale_context" => {
            stm(app).refresh = RefreshRun::default();
            return;
        }
        None => {
            stm(app).refresh.synced = true;
            let imported = r.data["imported"].as_u64().unwrap_or(0) as usize;
            let title = t("chrome:notifications.result.connectionSynced.title");
            let mut body = format!(
                "{label} · {}",
                tc(
                    "chrome:notifications.result.connectionSynced.imported",
                    imported,
                    &[]
                )
            );
            // The account's history was already in another wallet: the sync went there.
            let mut toast = label.clone();
            if let Some(home) = r.data["merged_into"]["wallet"].as_str() {
                let into = tr(
                    "chrome:notifications.result.connectionSynced.mergedInto",
                    &[("wallet", home)],
                );
                body.push_str(" · ");
                body.push_str(&into);
                toast.push_str(" · ");
                toast.push_str(&into);
            }
            let clock = app.clock;
            app.shell
                .note(&title, Some(body), ToastTone::Success, clock);
            app.toast(
                ToastTone::Success,
                &title,
                Some(toast),
                Some("exchange-sync"),
            );
        }
        Some(_) if crate::wallets::reimport::Refusal::of(&r.error_detail).is_some() => {
            stm(app).refresh.synced = true;
            super::sync_paused(app, &label);
        }
        Some(m) => {
            stm(app).refresh.synced = true;
            let info = ErrorInfo::from_reply(&r.error_detail, Some(m));
            let msg = super::error_text(&label, &info);
            let title = tr(
                "chrome:notifications.condition.connectionSyncFailed.titleNamed",
                &[("name", &label)],
            );
            let clock = app.clock;
            app.shell
                .note(&title, Some(msg.clone()), ToastTone::Error, clock);
            app.toast(ToastTone::Error, &title, Some(msg), Some("exchange-sync"));
        }
    }
    card_follows(app, &wallet, r);
    refresh_next(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(data: Value) -> Reply {
        Reply {
            kind: String::new(),
            data,
            error: None,
            error_detail: Value::Null,
            elapsed: std::time::Duration::ZERO,
        }
    }

    #[test]
    fn refresh_reports_a_failed_list_and_continues_past_individual_wallet_errors() {
        let mut app = crate::app::tests::quiet_app();
        let failure = |code| Reply {
            error: Some("sync stopped".into()),
            error_detail: json!({"code":code}),
            ..answer(Value::Null)
        };
        sync_after_refresh(&mut app);
        on_reply(
            &mut app,
            "wallets.exchange.refresh_status",
            &failure("app_error"),
        );
        assert!(!st(&app).refresh.active());
        assert_eq!(app.toasts.last().unwrap().tone, ToastTone::Error);

        sync_after_refresh(&mut app);
        let connections = ["limited", "paused", "remaining"]
            .map(|id| json!({"wallet_id":id,"has_api_key":true,"backend_configured":true}));
        on_reply(
            &mut app,
            "wallets.exchange.refresh_status",
            &answer(json!({"connections":connections})),
        );
        assert_eq!(refresh_running(&app), Some("limited"));
        on_reply(
            &mut app,
            "wallets.exchange.refresh_sync",
            &failure("rate_limited"),
        );
        assert_eq!(refresh_running(&app), Some("paused"));
        stm(&mut app).sync.wallet = Some("paused".into());
        on_reply(
            &mut app,
            "wallets.exchange.refresh_sync",
            &Reply {
                error_detail: json!({"code":"import_changed_rows","details":{"corrected":1,"changed_rows_digest":"a".repeat(43)}}),
                ..failure("import_changed_rows")
            },
        );
        assert_eq!(app.toasts.last().unwrap().tone, ToastTone::Info);
        assert_eq!(st(&app).statuses.back().unwrap(), "paused");
        assert!(st(&app).sync.last_error.is_none());
        assert_eq!(refresh_running(&app), Some("remaining"));
        on_reply(
            &mut app,
            "wallets.exchange.refresh_sync",
            &answer(json!({"imported": 1})),
        );
        assert!(!st(&app).refresh.active());
        assert_eq!(app.toasts.last().unwrap().tone, ToastTone::Success);
    }

    #[test]
    fn manual_and_title_bar_refresh_read_each_wallet_once() {
        let mut app = crate::app::tests::quiet_app();
        let select = |app: &mut App, id: &str| {
            stm(app).sync.wallet = Some(id.to_owned());
            stm(app).sync.label = id.to_owned();
            stm(app).sync.exchange = "kraken".into();
        };
        select(&mut app, "before");
        super::super::run_sync(&mut app);
        sync_after_refresh(&mut app);
        select(&mut app, "during");
        super::super::run_sync(&mut app);
        let connections = ["before", "during", "creating", "running", "queued", "last"].map(
            |id| json!({"wallet_id":id,"wallet":id,"has_api_key":true,"backend_configured":true,"syncing":id == "creating"}),
        );
        on_reply(
            &mut app,
            "wallets.exchange.refresh_status",
            &answer(json!({"connections":connections})),
        );
        assert_eq!(refresh_running(&app), Some("running"));
        select(&mut app, "running");
        assert!(super::super::sync_pending(&app));
        super::super::run_sync(&mut app);
        select(&mut app, "queued");
        super::super::run_sync(&mut app);
        assert_eq!(
            st(&app)
                .syncs
                .iter()
                .map(|sync| sync.wallet.as_str())
                .collect::<Vec<_>>(),
            ["before", "during", "queued"]
        );
        on_reply(
            &mut app,
            "wallets.exchange.refresh_sync",
            &answer(json!({"imported":0})),
        );
        assert_eq!(refresh_running(&app), Some("last"));
        on_reply(
            &mut app,
            "wallets.exchange.refresh_sync",
            &answer(json!({"imported":0})),
        );
        assert!(!st(&app).refresh.active());
    }
}
