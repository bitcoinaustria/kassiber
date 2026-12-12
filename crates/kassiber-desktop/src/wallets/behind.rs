//! The `sources.behind` Needs attention condition (useSourcesBehindCondition.ts;
//! docs/reference/desktop.md#sources-live-sync-and-file-snapshots): how many sources do not
//! reach the previous calendar year's end, the period most reports cover. A local read with
//! the shell's reads and each book refresh cycle; no timer, no network. Its action opens
//! Connections filtered to those sources for that period.

use serde_json::json;

use crate::app::{App, Reply};
use crate::i18n::{t, tc};
use crate::wallets::coverage;

/// `previousYearEnd`: the end of the previous calendar year (UTC), the period most reports cover.
pub fn previous_year_end(now_secs: f64) -> String {
    let today = crate::format::Day::from_epoch_days((now_secs / 86_400.0).floor() as i64);
    format!("{}-12-31", today.y - 1)
}

/// The shell's read for the `sources.behind` condition: the previous calendar year (the period
/// most reports cover), with the shell's reads and each book refresh cycle. Local; no timer.
pub fn read_behind(app: &mut App) {
    let period = previous_year_end(crate::format::now_secs());
    app.send(
        "ui.sources.coverage",
        json!({"period_end": period}),
        "wallets.behind",
    );
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    if tag != "wallets.behind" {
        return;
    }
    // Only a successful read decides anything.
    if r.error.is_none()
        && let Some(period) = r.data["period_end"].as_str()
    {
        // Every source that needs action for the period (behind, failed, never imported): the
        // set the Connections action filters to and Reports warns about (Codex 4660319614).
        let shown = coverage::report_shown(app, &r.data);
        let n = shown["summary"]["needs_action"].as_u64().unwrap_or(0);
        app.wallets.behind = Some((period.to_owned(), n));
    }
}

/// The `sources.behind` row: (title, body) for `count` sources behind `period`.
pub fn behind_text(count: usize, period: &str) -> (String, String) {
    (
        tc(
            "chrome:notifications.condition.sourcesBehind.title",
            count,
            &[("period", &coverage::period_label(period))],
        ),
        t("chrome:notifications.condition.sourcesBehind.body"),
    )
}
