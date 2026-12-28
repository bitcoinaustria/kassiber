//! Core diagnostics for explicitly connected nodes, shared by Settings and Connections.
use crate::{
    app::{App, Reply, Ticket},
    i18n::{t, tr},
    theme::Tk,
};
use rune::{El, Tx, col, row, text};
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::Duration};

const TAG: &str = "shell.core_status";
const KIND: &str = "ui.backends.bitcoinrpc.test";

#[derive(PartialEq)]
struct Target {
    scope: Value,
    book: Option<String>,
    url: String,
    proxy: String,
    network: String,
}

pub struct Watch {
    target: Target,
    ticket: Option<Ticket>,
    next: f64,
    result: Option<Result<Value, &'static str>>,
    preview: bool,
}

pub type Watches = BTreeMap<String, Watch>;

fn target(a: &App, id: &str, preview: bool) -> Option<Target> {
    if a.locked
        || a.switching()
        || a.shell.switching_profile.is_some()
        || a.daemon_error.is_some()
        || a.demo.active.is_some()
        || a.demo.preview
        || crate::shell::offline(a)
        || a.read("ui.network.offline")?["offline"] != false
        || id.is_empty()
    {
        return None;
    }
    let scope = a.expected_scope();
    if !["workspace_id", "profile_id"]
        .iter()
        .all(|k| scope[*k].as_str().is_some_and(|s| !s.is_empty()))
    {
        return None;
    }
    let b = a.read("ui.backends.settings.list")?["backends"]
        .as_array()?
        .iter()
        .find(|row| row["name"] == id)?;
    let Selection(k, route) = selection(a, b)?;
    if !preview && a.prefs.core_connections.get(&k) != Some(&route) {
        return None;
    }
    Some(Target {
        scope,
        book: a.shell.book.clone(),
        url: b["url"].as_str().filter(|s| !s.is_empty())?.into(),
        proxy: b["tor_proxy"].as_str().unwrap_or("").into(),
        network: b["network"].as_str().filter(|s| !s.is_empty())?.into(),
    })
}

/// Only a Core connection the user picked on this computer may refresh.
/// The preference contains neither endpoint nor credentials. A route change
/// cannot inherit a grant and the daemon compares the route again before I/O.
pub type Selections = BTreeMap<String, String>;

pub struct Selection(String, String);

fn digest(v: Value) -> String {
    use bitcoin::hashes::{Hash, sha256};
    sha256::Hash::hash(v.to_string().as_bytes()).to_string()
}

fn key(a: &App, id: &str) -> String {
    let root = a.data_root();
    let root = root.as_ref().map(|p| p.as_os_str().as_encoded_bytes());
    digest(json!(["core-status-v1", root, id.trim().to_lowercase()]))
}

pub fn selection(a: &App, b: &Value) -> Option<Selection> {
    selection_with_proxy(a, b, None)
}

pub fn selection_with_proxy(a: &App, b: &Value, preserved: Option<&str>) -> Option<Selection> {
    let id = b["name"].as_str()?.trim();
    if id.is_empty()
        || (id == "kassiber-core" && crate::onboarding::node::attached(a))
        || b["kind"] != "bitcoinrpc"
        || b["chain"] != "bitcoin"
        || a.demo.active.is_some()
        || a.demo.preview
    {
        return None;
    }
    let url = b["url"].as_str()?.trim();
    let network = b["network"].as_str()?.trim();
    if url.is_empty() || network.is_empty() {
        return None;
    }
    let proxy = b["tor_proxy"].as_str().or(preserved).unwrap_or("");
    let (url, proxy) = kassiber_paths::bitcoin_core::status_route(url, proxy)?;
    Some(Selection(key(a, id), digest(json!([url, network, proxy]))))
}

pub fn connected(a: &mut App, picked: Option<Selection>) {
    if let Some(Selection(id, route)) = picked {
        a.prefs.core_connections.insert(id, route);
    }
}

pub fn forget(a: &mut App, id: &str) {
    let k = key(a, id);
    a.prefs.core_connections.remove(&k);
    a.shell.core_watches.remove(id);
}

fn watch(target: Target) -> Watch {
    Watch {
        target,
        ticket: None,
        next: 0.,
        result: None,
        preview: false,
    }
}

pub fn visible(a: &App) -> bool {
    a.shell.popup == Some(crate::shell::Popup::Network)
        || (a.shell.settings_open
            && crate::settings::current(a) == crate::settings::BITCOIN
            && !a.settings.backend.open)
}

pub fn poll(a: &mut App, tx: &mut Tx) -> bool {
    if a.shell.core_watches.is_empty() && (a.prefs.core_connections.is_empty() || !visible(a)) {
        return false;
    }
    let mut watches = std::mem::take(&mut a.shell.core_watches);
    let len = watches.len();
    watches.retain(|id, w| target(a, id, w.preview).as_ref() == Some(&w.target));
    let mut changed = len != watches.len();
    if visible(a)
        && let Some(rows) = a
            .read("ui.backends.settings.list")
            .and_then(|v| v["backends"].as_array())
    {
        for b in rows {
            let Some(id) = b["name"].as_str() else {
                continue;
            };
            if b["kind"] == "bitcoinrpc"
                && !watches.contains_key(id)
                && let Some(t) = target(a, id, false)
            {
                watches.insert(id.into(), watch(t));
                changed = true;
            }
        }
    }
    a.shell.core_watches = watches;
    if !visible(a) || !a.pending.is_empty() || a.shell.probing {
        return changed;
    }
    let Some((id, w)) = a
        .shell
        .core_watches
        .iter()
        .filter(|(_, w)| !w.preview && w.ticket.is_none())
        .min_by(|(_, x), (_, y)| x.next.total_cmp(&y.next))
    else {
        return changed;
    };
    if a.clock < w.next {
        tx.wake_after(Duration::from_secs_f64(w.next - a.clock));
        return changed;
    }
    let id = id.clone();
    let args = json!({"status_only":true,"status_backend":id,"expected_url":w.target.url,
        "expected_proxy":w.target.proxy,"expected_scope":w.target.scope});
    let ticket = a.send_ticket(KIND, args, TAG);
    a.shell.core_watches.get_mut(&id).unwrap().ticket = Some(ticket);
    true
}

pub fn reply(a: &mut App, r: &Reply) {
    let Some((id, w)) = a
        .shell
        .core_watches
        .iter()
        .find(|(_, w)| w.ticket.as_ref().is_some_and(|t| t.answers(a)))
    else {
        return;
    };
    let id = id.clone();
    if target(a, &id, false).as_ref() != Some(&w.target) {
        a.shell.core_watches.remove(&id);
        return;
    }
    let w = a.shell.core_watches.get_mut(&id).unwrap();
    w.ticket = None;
    w.result = Some(if r.error.is_some() || r.data["reachable"] != true {
        Err(crate::core_rpc::test_error(r, "").unwrap_or("onboarding:connections.rpcFailed"))
    } else if !crate::core_rpc::matches_network(
        r.data["network"].as_str().unwrap_or(""),
        &w.target.network,
    ) {
        Err("connections:add.core.wrongNetwork")
    } else {
        Ok(r.data.clone())
    });
    w.next = a.clock
        + if matches!(w.result, Some(Err(_))) {
            60.
        } else {
            20.
        };
}

fn msg(key: &str) -> String {
    t(&format!("connections:add.core.{key}"))
}

fn percent(p: &Value) -> Option<u64> {
    if p["tip_ready"] == true {
        return None;
    }
    p["verification_progress"]
        .as_f64()
        .filter(|n| (0.0..=1.0).contains(n))
        .map(|n| ((n * 100.).round() as u64).min(99))
}

pub fn headline(p: &Value) -> String {
    if p["peers"] == 0 {
        return msg("noPeers");
    }
    if p["tip_ready"] == true {
        return msg("validated");
    }
    if let Some(n) = percent(p) {
        return tr(
            "connections:add.core.verifying",
            &[("percent", &n.to_string())],
        );
    }
    msg(
        if p["ibd"] == true
            || matches!((p["blocks"].as_u64(),p["headers"].as_u64()),(Some(b),Some(h)) if b<h)
        {
            "catchingUp"
        } else {
            "unknownTip"
        },
    )
}

fn small(tk: &Tk, s: String) -> El {
    text(s)
        .font(tk.txs(400.))
        .color(tk.muted_fg)
        .wrap_anywhere()
}

fn index_lines(p: &Value, full: bool) -> Vec<String> {
    let mut out = vec![];
    for (field, key) in [
        ("blockfilterindex", "filters"),
        ("txindex", "transactions"),
        ("txospenderindex", "spenders"),
    ] {
        let i = &p["indexes"][field];
        let label = msg(key);
        match i["state"].as_str() {
            Some("building") => {
                let mut line = tr("connections:add.core.building", &[("index", &label)]);
                if let Some(n) = i["best_block_height"].as_u64() {
                    line.push_str(&format!(" · Block {}", crate::format::count(n as usize)));
                }
                out.push(line);
            }
            Some("disabled") if full && field == "blockfilterindex" && p["pruned"] == true => {
                out.push(msg("filtersPruned"));
            }
            Some("permission_denied" | "unavailable" | "unknown")
                if full
                    && field == "blockfilterindex"
                    && p["block_filters"]["available"] != true =>
            {
                out.push(msg("filterUnknown"))
            }
            _ => {}
        }
    }
    if !full {
        return out;
    }
    if p["indexes"]["txindex"]["state"] == "disabled"
        || p["indexes"]["txospenderindex"]["state"] == "disabled"
    {
        let absent = ["txindex", "txospenderindex"]
            .into_iter()
            .filter(|k| p["indexes"][*k]["state"] == "disabled")
            .collect::<Vec<_>>()
            .join(", ");
        out.push(tr(
            "connections:add.core.graphOptional",
            &[("indexes", &absent)],
        ));
    }
    out
}

pub fn scan_wait(p: &Value) -> String {
    if p["peers"] == 0 {
        return msg("noPeers");
    }
    format!("{} · {}", headline(p), msg("waitForCore"))
}

pub fn snapshot_note(p: &Value) -> String {
    let status = if p["peers"] == 0 {
        msg("noPeers")
    } else if let Some(n) = percent(p) {
        tr(
            "connections:add.core.atTest",
            &[("percent", &n.to_string())],
        )
    } else {
        headline(p)
    };
    if p["pruned"] == true {
        format!("{status} {}", pruning(p))
    } else if p["tip_ready"] == false && p["peers"] != 0 {
        format!("{status} {}", msg("finishNow"))
    } else {
        status
    }
}

fn pruning(p: &Value) -> String {
    match p["earliest_retained_at"].as_str().and_then(|d| d.get(..10)) {
        Some(day) => tr(
            "connections:add.core.prunedWarningWithDate",
            &[("retained", day)],
        ),
        None => msg("prunedWarning"),
    }
}

fn suggest_filters(p: &Value) -> bool {
    p["pruned"] == false
        && p["indexes"]["blockfilterindex"]["state"] == "disabled"
        && p["block_filters"]["available"] != true
}

pub fn panel(tk: &Tk, p: &Value, details: bool) -> El {
    let mut c = col().min_w(0.).w_full().gap(tk.r(0.375));
    if let Some(n) = percent(p)
        && p["peers"] != 0
    {
        c = c.child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(
                    text(msg("verification"))
                        .font(tk.tsm(500.))
                        .color(tk.fg)
                        .wrap(),
                )
                .child(
                    text(tr(
                        "connections:add.core.percent",
                        &[("percent", &n.to_string())],
                    ))
                    .font(tk.tbase(600.))
                    .color(tk.fg),
                ),
        );
        c = c.child(
            row()
                .w_full()
                .h(5.)
                .radius(tk.r(0.25))
                .fill(tk.border)
                .child(
                    rune::el()
                        .h(5.)
                        .grow(n as f32)
                        .radius(tk.r(0.25))
                        .fill(tk.good.text),
                )
                .child(rune::el().grow((100 - n) as f32)),
        );
    } else {
        c = c.child(text(headline(p)).font(tk.tsm(500.)).color(tk.fg).wrap());
    }
    let mut facts = vec![];
    if let (Some(b), Some(h)) = (p["blocks"].as_u64(), p["headers"].as_u64()) {
        if b == h && p["tip_ready"] == true {
            facts.push(format!("Block {}", crate::format::count(b as usize)));
        } else {
            facts.push(tr(
                "connections:add.core.blockCount",
                &[
                    ("blocks", &crate::format::count(b as usize)),
                    ("headers", &crate::format::count(h as usize)),
                ],
            ));
        }
    }
    if let Some(n) = p["peers"].as_u64() {
        facts.push(if n == 1 {
            "1 Peer".into()
        } else {
            format!("{n} Peers")
        });
    }
    if !facts.is_empty() {
        c = c.child(small(tk, facts.join(" · ")));
    }
    if p["tip_ready"] == false && p["peers"] != 0 {
        c = c.child(small(tk, msg("waitForCore")));
    }
    if p["pruned"] == true {
        c = c.child(small(tk, pruning(p)));
    }
    for line in index_lines(p, details) {
        c = c.child(small(tk, line));
    }
    if suggest_filters(p) {
        c = c
            .child(
                text(msg("filtersTitle"))
                    .font(tk.tsm(500.))
                    .color(tk.fg)
                    .pt(tk.r(0.375))
                    .wrap(),
            )
            .child(small(tk, msg("filtersOptional")));
    }
    c
}

fn current<'a>(a: &'a App, id: &str) -> Option<&'a Watch> {
    let w = a.shell.core_watches.get(id)?;
    (target(a, id, w.preview).as_ref() == Some(&w.target)).then_some(w)
}

fn waiting_for_sync(a: &App, w: &Watch) -> bool {
    !w.preview
        && w.ticket.is_none()
        && a.clock >= w.next
        && a.pending.values().any(|(_, kind, _)| {
            matches!(kind.as_str(), "ui.wallets.sync" | "ui.wallets.sync_checked")
        })
}

pub fn status(a: &App, tk: &Tk, id: &str) -> Option<El> {
    let w = current(a, id)?;
    Some(if waiting_for_sync(a, w) {
        small(tk, msg("afterSync"))
    } else {
        result(tk, w)
    })
}

/// A short state on the connection itself, before the details open.
pub fn summary(a: &App, id: &str) -> Option<String> {
    if id == "kassiber-core" && crate::onboarding::node::attached(a) && !crate::shell::offline(a) {
        return Some(crate::onboarding::node::status(&a.onboarding.node));
    }
    let w = current(a, id)?;
    if waiting_for_sync(a, w) {
        return Some(msg("afterSync"));
    }
    Some(match &w.result {
        Some(Ok(p)) => headline(p),
        Some(Err(_)) => msg("testFailed"),
        None => msg("checking"),
    })
}

fn result(tk: &Tk, w: &Watch) -> El {
    match &w.result {
        Some(Ok(p)) => panel(tk, p, false),
        Some(Err(key)) => small(tk, t(key)).color(tk.warn.text),
        None => small(tk, msg("checking")),
    }
}

pub fn sample(ready: bool) -> Value {
    let blocks = if ready { 945321 } else { 828024 };
    json!({"reachable":true,"network":"main","tip_ready":ready,"ibd":!ready,"blocks":blocks,"headers":945321,
      "peers":10,"pruned":false,"verification_progress":if ready{1.0}else{0.72},
      "indexes":{"blockfilterindex":{"state":if ready{"synced"}else{"building"},"best_block_height":802371},
      "txindex":{"state":"disabled"},"txospenderindex":{"state":"unavailable"}}})
}

fn scene(a: &mut App, rows: Value) {
    for (kind, data) in [
        (
            "ui.network.offline",
            json!({"offline":false,"environment_blocked":false}),
        ),
        (
            "ui.profiles.snapshot",
            json!({"activeWorkspaceId":"scene","activeProfileId":"scene"}),
        ),
        ("ui.backends.settings.list", json!({"backends":rows})),
    ] {
        a.reads.insert(kind.into(), crate::scene_reply(data, None));
    }
}

pub fn choose_saved(a: &mut App, id: &str) {
    let picked = a
        .read("ui.backends.settings.list")
        .and_then(|v| v["backends"].as_array())
        .and_then(|rows| rows.iter().find(|b| b["name"] == id))
        .and_then(|b| selection(a, b));
    connected(a, picked);
}

pub fn preview(a: &mut App, ready: bool) {
    scene(
        a,
        json!([{"name":"Heimserver","display_name":"Bitcoin Core","kind":"bitcoinrpc","network":"main","chain":"bitcoin","is_default":true,
        "url":"http://127.0.0.1:8332","has_cookiefile":true}]),
    );
    if let Some(t) = target(a, "Heimserver", true) {
        a.shell.core_watches.insert("Heimserver".into(), watch(t));
    }
    if let Some(w) = a.shell.core_watches.get_mut("Heimserver") {
        // Render-only fixtures never schedule network reads.
        w.preview = true;
        w.result = Some(Ok(sample(ready)));
    }
}

pub fn preview_filters(a: &mut App) {
    preview(a, true);
    if let Some(Ok(p)) = a
        .shell
        .core_watches
        .get_mut("Heimserver")
        .and_then(|w| w.result.as_mut())
    {
        p["indexes"]["blockfilterindex"]["state"] = json!("disabled");
    }
}

pub fn preview_index(a: &mut App, state: &str) {
    scene(
        a,
        json!([{"name":"kassiber-core","kind":"bitcoinrpc","network":"main","chain":"bitcoin","is_default":true,
        "url":"http://127.0.0.1:38329","has_cookiefile":true}]),
    );
    let n = &mut a.onboarding.node;
    n.settings = true;
    n.next = a.clock + 3600.;
    n.status = json!({"stage":"synced","percent":100,"installed":true,"background":false,"pruned":false,
       "txindex":state,"txindex_min_gb":100,"txindex_offer":"scene","tor_only":true,"available_gb":186,"tor_installed":true,"login_available":true});
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, drop_answers, quiet_app};

    fn app() -> App {
        let mut a = quiet_app();
        a.route.0 = "/overview".into();
        scene(
            &mut a,
            json!([{"name":"mine","kind":"bitcoinrpc","network":"main","chain":"bitcoin","url":"http://127.0.0.1:8332"}]),
        );
        a
    }

    #[test]
    fn a_connection_grant_matches_the_redacted_settings_route() {
        let a = app();
        let mut row = json!({"name":"mine","kind":"bitcoinrpc","chain":"bitcoin","network":"main",
            "url":"http://MyNode.local:8332/Case","tor_proxy":"user:synthetic@Proxy.local:9050"});
        let original = selection(&a, &row).unwrap();
        row["url"] = json!("http://mynode.local:8332/Case");
        row["tor_proxy"] = json!("redacted@proxy.local:9050");
        assert_eq!(original.1, selection(&a, &row).unwrap().1);
        row["url"] = json!("http://mynode.local:8332/case");
        assert_ne!(original.1, selection(&a, &row).unwrap().1);
        row["url"] = json!("http://mynode.local:8332/Case?token=hidden");
        assert!(selection(&a, &row).is_none());
    }

    #[test]
    fn only_a_chosen_core_refreshes_in_connections_and_settings() {
        let mut a = app();
        let mut tx = Tx::default();
        assert!(!poll(&mut a, &mut tx));
        assert!(a.pending.is_empty());
        a.shell.popup = Some(crate::shell::Popup::Network);
        assert!(!poll(&mut a, &mut tx)); // a saved or restored server alone never connects
        choose_saved(&mut a, "mine");
        a.shell.popup = None;
        assert!(!poll(&mut a, &mut tx));
        a.shell.popup = Some(crate::shell::Popup::Network);
        assert!(poll(&mut a, &mut tx));
        let id = a
            .pending
            .iter()
            .find(|(_, (_, kind, _))| kind == KIND)
            .unwrap()
            .0
            .clone();
        // The quiet test transport has no daemon. Supply its replies below.
        a.daemon_error = None;
        assert!(!poll(&mut a, &mut tx));
        drop_answers(&mut a);
        forget(&mut a, "mine");
        choose_saved(&mut a, "mine");
        answer(&mut a, &id, KIND, sample(true));
        a.pump();
        assert!(a.shell.core_watches.is_empty());
        assert!(poll(&mut a, &mut tx));
        drop_answers(&mut a);
        let id = a
            .pending
            .iter()
            .find(|(_, (_, kind, _))| kind == KIND)
            .unwrap()
            .0
            .clone();
        a.daemon_error = None;
        answer(&mut a, &id, KIND, sample(false));
        a.pump();
        assert!(matches!(a.shell.core_watches["mine"].result, Some(Ok(_))));
        assert!(!poll(&mut a, &mut tx));
        a.book_generation += 1; // A regular book refresh preserves consent.
        a.pending.insert(
            "sync".into(),
            (
                "wallet",
                "ui.wallets.sync_checked".into(),
                std::time::Instant::now(),
            ),
        );
        assert_ne!(summary(&a, "mine"), Some(msg("afterSync")));
        a.clock += 21.;
        assert!(!poll(&mut a, &mut tx));
        assert_eq!(summary(&a, "mine"), Some(msg("afterSync")));
        a.pending.remove("sync");
        assert!(poll(&mut a, &mut tx));
    }

    #[test]
    fn a_changed_route_or_consent_boundary_cancels_the_watch() {
        for change in 0..8 {
            let mut a = app();
            choose_saved(&mut a, "mine");
            a.shell.popup = Some(crate::shell::Popup::Network);
            a.shell.probing = true;
            poll(&mut a, &mut Tx::default());
            assert_eq!(a.shell.core_watches.len(), 1);
            match change {
                0 => a.shell.book = Some("other".into()),
                1 => a.locked = true,
                2 => a.reads.get_mut("ui.network.offline").unwrap().data["offline"] = json!(true),
                3 => {
                    a.reads.get_mut("ui.network.offline").unwrap().data["environment_blocked"] =
                        json!(true)
                }
                4 => {
                    a.reads.get_mut("ui.backends.settings.list").unwrap().data["backends"][0]["url"] =
                        json!("http://other")
                }
                5 => {
                    a.reads.get_mut("ui.backends.settings.list").unwrap().data["backends"][0]["tor_proxy"] =
                        json!("127.0.0.1:9050")
                }
                6 => a.demo.preview = true,
                _ => {
                    a.reads.get_mut("ui.profiles.snapshot").unwrap().data["activeProfileId"] =
                        json!("other")
                }
            }
            a.shell.popup = None;
            poll(&mut a, &mut Tx::default());
            assert!(a.shell.core_watches.is_empty());
            assert!(a.pending.is_empty());
            if matches!(change, 4 | 5) {
                a.shell.popup = Some(crate::shell::Popup::Network);
                a.shell.probing = false;
                assert!(!poll(&mut a, &mut Tx::default()));
                assert!(a.pending.is_empty());
            }
        }
    }

    #[test]
    fn bitcoin_settings_refreshes_only_the_chosen_node_outside_the_editor() {
        let mut a = app();
        a.shell.settings_open = true;
        a.shell.settings_section = crate::settings::BITCOIN;
        a.settings.backend.open = true;
        choose_saved(&mut a, "mine");
        let mut tx = Tx::default();
        assert!(!poll(&mut a, &mut tx));
        a.settings.backend.open = false;
        assert!(poll(&mut a, &mut tx));
        let (kind, args) = a.sent.last().unwrap();
        assert_eq!(kind, KIND);
        assert_eq!(args["status_backend"], "mine");
        assert_eq!(args["expected_url"], "http://127.0.0.1:8332");
        assert_eq!(args["status_only"], true);
        // A daemon predating status reads must find no full-probe target.
        for key in ["backend", "url", "credential_ref", "config"] {
            assert!(args.get(key).is_none());
        }
    }

    #[test]
    fn previews_never_grant_a_connection_or_poll() {
        let mut a = app();
        a.shell.popup = Some(crate::shell::Popup::Network);
        preview(&mut a, false);
        assert!(a.prefs.core_connections.is_empty());
        assert!(summary(&a, "Heimserver").unwrap().contains("72"));
        assert!(!poll(&mut a, &mut Tx::default()));
        assert!(a.pending.is_empty());
    }

    #[test]
    fn only_a_confirmed_missing_filter_on_an_archive_gets_setup_advice() {
        let mut p = sample(true);
        for state in [
            "synced",
            "building",
            "unavailable",
            "permission_denied",
            "unknown",
        ] {
            p["indexes"]["blockfilterindex"]["state"] = json!(state);
            assert!(!suggest_filters(&p));
        }
        p["indexes"]["blockfilterindex"]["state"] = json!("disabled");
        assert!(suggest_filters(&p));
        p["pruned"] = json!(true);
        assert!(!suggest_filters(&p));
        p["pruned"] = Value::Null;
        assert!(!suggest_filters(&p));
    }

    #[test]
    fn progress_only_describes_a_measured_stage() {
        assert_eq!(percent(&json!({"blocks":700,"headers":800})), None);
        assert_eq!(
            percent(&json!({"tip_ready":false,"verification_progress":1.})),
            Some(99)
        );
        assert_eq!(percent(&sample(true)), None);
        let mut p =
            json!({"observer":"bitcoin_core_rpc","phase":"backend_fetch","status":"scanning"});
        let progress = crate::shell::maint::active_sync(&p, 0.);
        assert!(progress.indeterminate);
        assert!(progress.label.contains(&msg("scanning")));
        p["status"] = json!("history");
        assert!(crate::shell::maint::progress_label(&p).contains(&msg("history")));
    }
}
