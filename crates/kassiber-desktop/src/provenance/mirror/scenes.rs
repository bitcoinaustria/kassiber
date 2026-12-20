//! Headless states of the Privacy Mirror (registered as `provenance-mirror-*` in
//! `provenance::SCENES`). Every scene reads the disposable book's real report first; the
//! states the book cannot produce (loading, failures, an empty book) are set on top of it.

use serde_json::{Value, json};

use crate::app::{App, ThemeMode};
use crate::i18n::Lang;

/// Navigates to the page and waits for the report.
pub fn open(a: &mut App) {
    a.navigate(super::ROUTE);
    super::prime(a);
}

/// The page with disclosures `keys` open.
pub fn with_open(a: &mut App, keys: &[&str]) {
    open(a);
    for k in keys {
        a.provenance.mirror.open.insert((*k).to_owned());
    }
}

pub fn light(a: &mut App) {
    a.prefs.theme = ThemeMode::Light;
    open(a);
}

pub fn german(a: &mut App) {
    a.prefs.lang = Lang::De;
    open(a);
}

fn findings(a: &App) -> &[Value] {
    a.provenance
        .mirror
        .payload
        .as_ref()
        .and_then(|p| p["findings"].as_array())
        .map_or(&[], Vec::as_slice)
}

pub fn attention(a: &mut App) {
    open(a);
    let rows = findings(a);
    if let Some(g) = super::group(rows)
        .iter()
        .find(|g| g.len() > 1 && super::personal(&rows[g[0]]))
    {
        a.provenance.mirror.open.insert(format!("group-{}", g[0]));
    }
}

pub fn chat(a: &mut App) {
    attention(a);
    a.prefs.ai_features = true;
    crate::assistant::open_panel(a);
}

pub fn basis(a: &mut App) {
    open(a);
    a.provenance.mirror.open.insert("context".into());
    let rows = findings(a);
    for g in super::group(rows) {
        let first = g[0];
        if !super::personal(&rows[first])
            && let Some(&i) = g.iter().find(|&&i| {
                ["assumptions", "limitations"]
                    .iter()
                    .any(|k| rows[i][*k].as_array().is_some_and(|v| !v.is_empty()))
            })
        {
            let s = &mut a.provenance.mirror;
            s.open.insert(format!("group-{first}"));
            s.open.insert(format!("basis-{i}"));
            s.pages.insert(
                first,
                g.iter().position(|&n| n == i).unwrap() / super::view::PAGE_SIZE,
            );
            return;
        }
    }
}

/// Synthetic findings with a coverage gap, even on an empty test book.
pub fn partial(a: &mut App) {
    open(a);
    reshape(a, |p| {
        p["summary"] = json!({"status":"findings","finding_count":1,"attention_count":1,
            "owned_output_count":14,"analyzed_transaction_count":30,"local_transaction_count":32,"domain_count":1});
        p["coverage"]["status"] = json!("partial");
        p["coverage"]["missing_nodes"] = json!(2);
        p["coverage"]["examined_transactions"] = json!(30);
        p["coverage"]["available_transactions"] = json!(32);
        p["findings"] = json!([{"id":"sample","code":"script_reuse","relevance":"owned_output",
            "category":"linkage","authority":"observed","severity":"warning","affected_output_count":2}]);
    });
}

/// The first read in flight (`ScreenSkeleton`).
pub fn loading(a: &mut App) {
    open(a);
    let s = &mut a.provenance.mirror;
    s.payload = None;
    s.loading = true;
}

/// The first read failed after its retries (`ScreenNotice` with the daemon's message).
pub fn error(a: &mut App) {
    open(a);
    let s = &mut a.provenance.mirror;
    s.payload = None;
    s.loading = false;
    s.error = Some("Database is busy; try again in a moment.".into());
}

/// A refetch in flight over the shown report (the refresh icon spins).
pub fn refreshing(a: &mut App) {
    open(a);
    a.provenance.mirror.loading = true;
}

/// A refetch failed over the shown report, and the assistant hand-off failed.
pub fn refresh_error(a: &mut App) {
    open(a);
    let s = &mut a.provenance.mirror;
    s.error = Some("Database is busy; try again in a moment.".into());
    s.action_error =
        Some("The chain analysis snapshot changed; run the investigation again.".into());
}

/// A book with no local transactions: the daemon's report for it (no findings, nothing examined).
pub fn empty(a: &mut App) {
    open(a);
    reshape(a, |p| {
        p["summary"] = json!({"status": "unavailable", "finding_count": 0, "attention_count": 0, "owned_output_count": 0, "analyzed_transaction_count": 0, "local_transaction_count": 0, "domain_count": 0});
        p["findings"] = json!([]);
        let c = &mut p["coverage"];
        for k in [
            "examined_transactions",
            "available_transactions",
            "missing_nodes",
            "stale_nodes",
            "conflicting_nodes",
        ] {
            c[k] = json!(0);
        }
        c["status"] = json!("unavailable");
        c["checks"] = json!([]);
        c["truncated"] = json!(false);
        c["stopped_reasons"] = json!([]);
        p["entropy"] = json!({"evaluated": 0, "eligible": 0, "omitted": 0, "results": []});
    });
}

/// Owned outputs examined completely and nothing found (the headline gets its caveat body).
pub fn nothing_found(a: &mut App) {
    open(a);
    reshape(a, |p| {
        p["summary"]["status"] = json!("no_observed_exposure");
        p["summary"]["finding_count"] = json!(0);
        p["summary"]["attention_count"] = json!(0);
        p["findings"] = json!([]);
        let c = &mut p["coverage"];
        c["status"] = json!("complete");
        c["checks"] = json!([]);
        c["stopped_reasons"] = json!([]);
        c["stale_nodes"] = json!(0);
        c["conflicting_nodes"] = json!(0);
        c["missing_nodes"] = json!(0);
        c["truncated"] = json!(false);
        p["entropy"] = json!({});
    });
}

fn reshape(a: &mut App, f: impl FnOnce(&mut Value)) {
    if let Some(p) = a.provenance.mirror.payload.as_mut() {
        p["local_trails"] = json!([]);
        f(p);
    }
}

/// Investigate on the first finding: the workbench opens on that finding's own query.
pub fn drill(a: &mut App) {
    open(a);
    let Some(first) = findings(a).first().cloned() else {
        return;
    };
    super::open_finding(a, &first);
    crate::provenance::chain::prime(a);
}

pub fn script(a: &mut App) {
    open(a);
    if let Some(f) = findings(a)
        .iter()
        .find(|f| f["code"] == "script_reuse")
        .cloned()
    {
        super::open_finding(a, &f);
        crate::provenance::chain::prime(a);
    }
}

/// Exercise the actual Mirror → analysis handoff on books with a visible spend.
pub fn trail(a: &mut App) {
    open(a);
    let Some(p) = a.provenance.mirror.payload.as_ref() else {
        return;
    };
    let raw = &p["local_trails"][0];
    let Some(steps) = raw["steps"].as_array() else {
        return;
    };
    let hint = crate::provenance::trail::handoff(
        p,
        raw,
        steps.len(),
        crate::provenance::trail::Lens::Public,
    );
    super::open_finding(a, &hint);
    crate::provenance::chain::prime(a);
}

/// Only synthetic, session-local owner answers appear in comparison scenes.
pub fn origins(app: &mut App) {
    app.settle(std::time::Duration::from_secs(10));
    open(app);
    super::origins::scene(app);
}

pub fn origins_de(app: &mut App) {
    app.prefs.lang = Lang::De;
    origins(app);
}
