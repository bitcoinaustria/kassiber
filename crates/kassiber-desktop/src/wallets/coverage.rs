//! Source coverage (lib/sourceCoverage.ts; docs/reference/desktop.md#sources-live-sync-and-file-snapshots):
//! how far each source reaches, whether it is current, and the one action that fixes it. The
//! daemon decides all of it (`ui.sources.coverage`, and each connection's `coverage` in
//! `ui.overview.snapshot`); this module only shapes it for display. Every read is local.

use serde_json::Value;

use crate::i18n::{has, t, tr};

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty())
}

/// `coverageDay`: the `YYYY-MM-DD` of an ISO date or timestamp.
pub fn day(value: Option<&str>) -> Option<String> {
    let v = value?.trim();
    let d = v.get(0..10)?;
    let ok = d.len() == 10
        && d.char_indices().all(|(i, c)| {
            if i == 4 || i == 7 {
                c == '-'
            } else {
                c.is_ascii_digit()
            }
        });
    ok.then(|| d.to_owned())
}

/// `formatCoverageDay`: a day as a medium date in the UI language (`Jun 30, 2026` /
/// `30.06.2026`).
pub fn format_day(value: Option<&str>) -> Option<String> {
    let d = day(value)?;
    let parsed = crate::format::Day::parse(&d)?;
    Some(if crate::i18n::lang().is_german() {
        format!("{}.{}.{}", &d[8..10], &d[5..7], &d[0..4])
    } else {
        parsed.long()
    })
}

/// `periodLabel`: `2025` for a year end, else the formatted day.
pub fn period_label(period_end: &str) -> String {
    if period_end.ends_with("-12-31") && period_end.len() == 10 {
        period_end[..4].to_owned()
    } else {
        format_day(Some(period_end)).unwrap_or_else(|| period_end.to_owned())
    }
}

/// `CoverageTone`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Ok,
    Warning,
    Error,
    Muted,
}

pub fn state(c: &Value) -> &str {
    s(c, "freshness_state").unwrap_or("unknown")
}

pub fn mode(c: &Value) -> &str {
    s(c, "source_mode").unwrap_or("manual")
}

/// `coverageTone`.
pub fn tone(c: &Value) -> Tone {
    match state(c) {
        "current" => Tone::Ok,
        "behind" | "never_imported" => Tone::Warning,
        "sync_failed" => Tone::Error,
        _ => Tone::Muted,
    }
}

/// Whether coverage is read as of the sample's own end: only while the demo book is open
/// (docs/reference/demo.md). The demo is a frozen offline copy with no backend, complete when it
/// was written; measured against today every live source would be "behind" and could never
/// catch up, which is not something the user can or should act on there.
pub fn frozen(app: &crate::app::App) -> bool {
    app.demo.active.is_some()
}

/// One source's coverage as the demo shows it: "behind" (today, or the period's end) reads as
/// current. A failed sync, a source never imported and unknown coverage stay as they are.
pub fn freeze(c: &mut Value) {
    if state(c) == "behind"
        && let Some(o) = c.as_object_mut()
    {
        o.insert("freshness_state".into(), "current".into());
        o.insert("reason".into(), "covered".into());
        o.insert("action".into(), "none".into());
        o.insert("needs_action".into(), false.into());
    }
}

/// A `ui.sources.coverage` report as the demo shows it: every source frozen, the summary
/// recounted from them.
pub fn freeze_report(r: &mut Value) {
    let Some(sources) = r.get_mut("sources").and_then(Value::as_array_mut) else {
        return;
    };
    sources.iter_mut().for_each(freeze);
    let count = |st: &str| sources.iter().filter(|c| state(c) == st).count();
    let (current, behind) = (count("current"), count("behind"));
    let needs = sources.iter().filter(|c| c["needs_action"] == true).count();
    if let Some(summary) = r.get_mut("summary").and_then(Value::as_object_mut) {
        summary.insert("current".into(), current.into());
        summary.insert("behind".into(), behind.into());
        summary.insert("needs_action".into(), needs.into());
    }
}

/// A `ui.sources.coverage` answer as this book shows it (frozen in the demo).
pub fn report_shown(app: &crate::app::App, data: &Value) -> Value {
    let mut r = data.clone();
    if frozen(app) {
        freeze_report(&mut r);
    }
    r
}

/// `coverageNeedsAction`.
pub fn needs_action(c: Option<&Value>) -> bool {
    c.is_some_and(|c| c["needs_action"] == true)
}

/// `coverageSortRank`: problems first.
pub fn sort_rank(c: Option<&Value>) -> u8 {
    match c.map(state) {
        Some("sync_failed") => 0,
        Some("behind") => 1,
        Some("never_imported") => 2,
        Some("unknown") => 3,
        Some("current") => 4,
        _ => 5,
    }
}

fn mode_word(c: &Value) -> String {
    let key = format!("connections:coverage.mode.{}", mode(c));
    if has(&key) {
        t(&key)
    } else {
        mode(c).to_owned()
    }
}

/// `coverageSummary`: the Connections list's one line (`Live · synced 2h ago`,
/// `File · through Jun 30, 2026`, `Sync failed`).
pub fn summary(c: &Value, period_end: Option<&str>, now: f64) -> String {
    let m = mode_word(c);
    match state(c) {
        "sync_failed" => return t("connections:coverage.state.syncFailed"),
        "never_imported" => {
            return tr(
                if mode(c) == "live" {
                    "connections:coverage.state.neverSynced"
                } else {
                    "connections:coverage.state.neverImported"
                },
                &[("mode", &m)],
            );
        }
        "behind" => {
            if let Some(p) = period_end {
                // The filter already shows the requested period. Give each
                // row its actual cutoff instead of repeating that period.
                if let Some(through) = format_day(s(c, "covered_through")) {
                    return tr(
                        "connections:coverage.line.coversThrough",
                        &[("mode", &m), ("date", &through)],
                    );
                }
                return tr(
                    "connections:coverage.state.behindFor",
                    &[("period", &period_label(p))],
                );
            }
        }
        _ => {}
    }
    if let Some(a) = c.get("attestation").filter(|a| a.is_object())
        && s(c, "reason") == Some("attested")
    {
        let date = format_day(s(a, "date")).unwrap_or_default();
        return tr(
            if s(a, "kind") == Some("closed_on") {
                "connections:coverage.line.closedOn"
            } else {
                "connections:coverage.line.noActivityAfter"
            },
            &[("mode", &m), ("date", &date)],
        );
    }
    if mode(c) == "manual" {
        return t("connections:coverage.line.manual");
    }
    if matches!(mode(c), "live" | "hybrid")
        && let Some(when) =
            s(&c["live"], "last_sync_at").and_then(|ts| crate::overview::l10n::relative(ts, now))
    {
        return tr(
            "connections:coverage.line.synced",
            &[("mode", &m), ("when", &when)],
        );
    }
    if let Some(through) = format_day(s(c, "covered_through")) {
        return tr(
            "connections:coverage.line.coversThrough",
            &[("mode", &m), ("date", &through)],
        );
    }
    tr("connections:coverage.line.unknown", &[("mode", &m)])
}

/// `parseConnectionsSearch`: `/connections?coverage=needs_action&period=YYYY-MM-DD`; anything
/// else is dropped.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Search {
    pub needs_action: bool,
    pub period: Option<String>,
}

pub fn parse_search(query: &str) -> Search {
    let mut out = Search::default();
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        match k {
            "coverage" if v == "needs_action" => out.needs_action = true,
            "period" if day(Some(v)).as_deref() == Some(v) => out.period = Some(v.to_owned()),
            _ => {}
        }
    }
    out
}

/// The route for a search (`/connections`, `/connections?coverage=needs_action&period=…`).
pub fn search_route(needs_action: bool, period: Option<&str>) -> String {
    match (needs_action, period) {
        (false, _) => "/connections".to_owned(),
        (true, None) => "/connections?coverage=needs_action".to_owned(),
        (true, Some(p)) => format!("/connections?coverage=needs_action&period={p}"),
    }
}
