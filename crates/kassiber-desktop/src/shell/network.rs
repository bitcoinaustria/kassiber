//! The network status button and "Outbound connections" dropdown (NetworkStatusIndicator.tsx).
//! Mount reads are local (`ui.network.offline`, `ui.backends.settings.list`); general probes run only
//! on “Check connections”. Selected Core nodes refresh through core_status. In the demo book, which
//! has no backend, the dropdown lists `demo_samples` instead: view-only rows, never sent to the
//! daemon, never probed.

use rune::{Color, El, col, row, text};
use rune_kit::Placement;
use serde_json::{Value, json};

use super::{Popup, Probe, mount_popup};
use crate::app::{App, Reply};
use crate::i18n::t;
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button;
use crate::ui::ic;

/// Nothing leaves this device for a backend: offline mode, or `KASSIBER_NO_EGRESS`.
pub(crate) fn offline(app: &App) -> bool {
    offline_mode(app) || environment_blocked(app)
}

/// The user's offline-mode preference, the one the switch shows and writes. It also blocks AI
/// providers and update checks, which `KASSIBER_NO_EGRESS` leaves alone, so it still matters
/// while the environment blocks backends.
fn offline_mode(app: &App) -> bool {
    app.read("ui.network.offline")
        .is_some_and(|v| v["offline"] == true)
}

/// `KASSIBER_NO_EGRESS` blocks wallet and backend connections for this process, whatever the
/// switch says.
fn environment_blocked(app: &App) -> bool {
    app.read("ui.network.offline")
        .is_some_and(|v| v["environment_blocked"] == true)
}

/// The footer note that says why nothing connects, if anything blocks it.
fn offline_note(app: &App) -> Option<&'static str> {
    if offline_mode(app) {
        Some("chrome:network.offlineMode.on")
    } else if environment_blocked(app) {
        Some("chrome:network.offlineMode.environment")
    } else {
        None
    }
}

pub(super) fn demo(app: &App) -> bool {
    app.demo.active.is_some() || app.demo.preview
}

/// The rows the dropdown lists: the book's backends, or in the demo the sample rows.
pub(super) fn listed(app: &App) -> Vec<Value> {
    if demo(app) {
        demo_samples()
    } else {
        backends(app)
    }
}

/// Sample connections shown in the demo book, shaped like `ui.backends.settings.list` entries
/// so the real rows render them. Made-up regtest hosts; nothing ever contacts them.
fn demo_samples() -> Vec<Value> {
    vec![
        json!({"name": "demo-fulcrum", "display_name": "Regtest Fulcrum", "kind": "electrum",
            "chain": "bitcoin", "network": "regtest",
            "url": "tcp://fulcrum.regtest.internal:60401", "has_url": true, "is_default": true}),
        json!({"name": "demo-esplora", "display_name": "Regtest Esplora", "kind": "esplora",
            "chain": "bitcoin", "network": "regtest",
            "url": "http://esplora.regtest.internal:3002/api", "has_url": true}),
        json!({"name": "demo-liquid-esplora", "display_name": "Liquid regtest Esplora",
            "kind": "esplora", "chain": "liquid", "network": "elementsregtest",
            "url": "http://esplora.liquid-regtest.internal:3003/api", "has_url": true}),
    ]
}

fn backends(app: &App) -> Vec<Value> {
    app.read("ui.backends.settings.list")
        .and_then(|v| v["backends"].as_array())
        .cloned()
        .unwrap_or_default()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Offline,
    Nothing,
    Failures,
    Issue,
    Online,
    Unchecked,
    /// The demo book's sample rows: neutral, never online.
    Sample,
}

fn state(app: &App) -> State {
    if offline(app) {
        return State::Offline;
    }
    if demo(app) {
        return State::Sample;
    }
    if backends(app).is_empty() {
        return State::Nothing;
    }
    let probes = &app.shell.probes;
    let failed = probes
        .iter()
        .filter(|(_, p)| matches!(p, Probe::Failed(_)))
        .count();
    let ok = probes.iter().filter(|(_, p)| *p == Probe::Ok).count();
    if failed > 0 && ok == 0 {
        State::Failures
    } else if failed > 0 {
        State::Issue
    } else if ok > 0 {
        State::Online
    } else {
        State::Unchecked
    }
}

fn label(s: State) -> String {
    t(match s {
        State::Offline => "chrome:network.indicator.offlineMode",
        State::Nothing => "chrome:network.indicator.none",
        State::Failures => "chrome:network.indicator.errors",
        State::Issue => "chrome:network.indicator.warning",
        State::Online => "chrome:network.indicator.online",
        State::Unchecked => "chrome:network.indicator.neutral",
        State::Sample => "chrome:network.indicator.sample",
    })
}

/// The request a backend's probe sends (`connectionProbeRequest`).
fn probe_request(b: &Value) -> (String, Value) {
    let name = b["name"].as_str().unwrap_or_default();
    let url = b["url"].as_str().unwrap_or_default();
    let proxy = b["tor_proxy"].as_str().filter(|p| !p.is_empty());
    // The saved TLS trust, as the settings form's test sends it: a pinned certificate, or
    // explicit trust of a self-signed one. Without it a working TLS backend probes as failed.
    let certificate = b["certificate"]
        .as_str()
        .map(str::trim)
        .filter(|c| !c.is_empty());
    let insecure = b["insecure"].as_bool() == Some(true);
    match b["kind"].as_str().unwrap_or_default() {
        "electrum" => {
            let mut args = json!({"url": url, "proxy": proxy, "timeout": 5,
                "trust_self_signed": insecure});
            if let (false, Some(c)) = (insecure, certificate) {
                args["certificate"] = json!(c);
            }
            ("ui.backends.electrum.test".into(), args)
        }
        "bitcoinrpc" => (
            "ui.backends.bitcoinrpc.test".into(),
            json!({"backend": name, "proxy": proxy, "timeout": 5}),
        ),
        "coreln" | "core-ln" | "lnd" | "nwc" | "lightning" => (
            "ui.backends.lightning.test".into(),
            json!({"backend": name, "timeout": 5}),
        ),
        "btcpay" => (
            "ui.backends.btcpay.test".into(),
            json!({"backend": name, "timeout": 5}),
        ),
        _ => {
            let mut args = json!({"url": url, "proxy": proxy, "timeout": 5, "insecure": insecure});
            if let (false, Some(c)) = (insecure, certificate) {
                args["certificate"] = json!(c);
            }
            ("ui.backends.http.test".into(), args)
        }
    }
}

/// "Check connections": queue every backend and send the first probe. User action only; never
/// in the demo, whose rows are samples.
pub fn check_connections(app: &mut App) {
    if app.shell.probing || offline(app) || demo(app) {
        return;
    }
    app.shell.probes = backends(app)
        .iter()
        .map(|b| {
            (
                b["name"].as_str().unwrap_or_default().to_owned(),
                Probe::Waiting,
            )
        })
        .collect();
    app.shell.probing = true;
    next_probe(app);
}

fn next_probe(app: &mut App) {
    if demo(app) {
        app.shell.probes.clear();
        app.shell.probing = false;
        return;
    }
    let Some(i) = app
        .shell
        .probes
        .iter()
        .position(|(_, p)| *p == Probe::Waiting)
    else {
        app.shell.probing = false;
        return;
    };
    let name = app.shell.probes[i].0.clone();
    let Some(b) = backends(app)
        .into_iter()
        .find(|b| b["name"] == name.as_str())
    else {
        app.shell.probes[i].1 = Probe::Failed(t("chrome:network.checkFailed"));
        return next_probe(app);
    };
    app.shell.probes[i].1 = Probe::Running;
    let (kind, args) = probe_request(&b);
    if app.send(&kind, args, "shell.probe").is_none() {
        app.shell.probes[i].1 = Probe::Failed(t("chrome:network.checkFailed"));
        app.shell.probing = false;
    }
}

pub fn on_probe(app: &mut App, r: &Reply) {
    let running = app
        .shell
        .probes
        .iter()
        .position(|(_, p)| *p == Probe::Running);
    if let Some(i) = running {
        let verdict = match (&r.error, probe_failure(&r.data)) {
            _ if r.kind == "ui.backends.bitcoinrpc.test" => {
                let name = &app.shell.probes[i].0;
                let rows = backends(app);
                let network = rows
                    .iter()
                    .find(|row| row["name"] == name.as_str())
                    .and_then(|row| row["network"].as_str())
                    .unwrap_or("");
                match crate::core_rpc::test_error(r, network) {
                    Some(key) => Probe::Failed(t(key)),
                    None => Probe::Ok,
                }
            }
            (None, None) => Probe::Ok,
            _ if matches!(
                r.kind.as_str(),
                "ui.backends.electrum.test" | "ui.backends.http.test"
            ) =>
            {
                let log = r.data["logs"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("\n");
                Probe::Failed(t(crate::core_rpc::connection_issue(&log)))
            }
            (Some(e), _) => Probe::Failed(e.clone()),
            (None, Some(e)) => Probe::Failed(e.unwrap_or_else(|| t("chrome:network.checkFailed"))),
        };
        app.shell.probes[i].1 = verdict;
    }
    next_probe(app);
}

/// A new list of servers: what a check found stays only for a server that is still there and
/// unchanged. One still waiting for its check keeps its turn, with its new address.
pub(crate) fn servers_read(app: &mut App, data: &Value) {
    let old = backends(app);
    let new = data["backends"].as_array();
    let same = |name: &str| {
        // Everything but how the app shows and uses it: some checks name the server alone.
        let find = |list: &[Value]| {
            let mut b = list.iter().find(|b| b["name"] == name)?.clone();
            for shown in [
                "display_name",
                "is_default",
                "wallet_refs",
                "infrastructure_owner",
            ] {
                b.as_object_mut()?.remove(shown);
            }
            Some(b)
        };
        find(&old).is_some() && new.and_then(|new| find(new)) == find(&old)
    };
    let there = |name: &str| new.is_some_and(|new| new.iter().any(|b| b["name"] == name));
    app.shell
        .probes
        .retain(|(name, probe)| same(name) || (*probe == Probe::Waiting && there(name)));
}

/// Whether a probe's answer reports a failure, and its message: the HTTP, Electrum, BTCPay and
/// Lightning checks answer `ok`, the Bitcoin Core check `reachable` with a nested `error`.
fn probe_failure(data: &Value) -> Option<Option<String>> {
    let ok = data["ok"]
        .as_bool()
        .or_else(|| data["reachable"].as_bool())
        .unwrap_or(true);
    (!ok).then(|| {
        let e = &data["error"];
        e.as_str()
            .or_else(|| e["message"].as_str())
            .map(str::to_owned)
    })
}

pub fn on_offline_set(app: &mut App, r: &Reply) {
    if let Some(e) = &r.error {
        app.toast(
            crate::app::ToastTone::Error,
            &t("chrome:network.offlineMode.failed"),
            Some(e.clone()),
            Some("offline"),
        );
    }
    app.send("ui.network.offline", Value::Null, "app.offline");
}

/// The connection state's ink, for the network button's glyph.
fn tone(tk: &Tk, s: State) -> Color {
    match s {
        State::Failures => tk.alert.text,
        State::Issue => tk.warn.text,
        State::Online => tk.good.text,
        _ => tk.muted_fg,
    }
}

pub fn button(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let s = state(app);
    let tn = tone(tk, s);
    let open = app.shell.popup == Some(Popup::Network);
    let glyph = if matches!(s, State::Offline | State::Nothing) {
        &I::WIFI_OFF
    } else {
        &I::WIFI
    };
    // A ghost icon button; the connection's tone colours only its glyph.
    let h = tk.r(2.0);
    let mut b = button::sized_surface(
        tk,
        row().key("sh-network").size(h, h).center(),
        button::Variant::Ghost,
        h,
    );
    if open {
        b = b.fill(button::soft_fill(tk));
    }
    // The glyph is the connection's state.
    let says = label(s);
    let b = b
        .role("button")
        .label(says.clone())
        .help(says)
        .expanded(open)
        .focusable(true)
        .on_press(|s: &mut App| {
            s.shell.toggle(Popup::Network);
            // Which price source is on, as it may have changed since: a local read.
            if s.shell.popup == Some(Popup::Network) {
                s.send("ui.maintenance.settings", Value::Null, "shell.maintenance");
            }
        })
        .child(ic(glyph, tk.r(1.0), tn));
    if open {
        mount_popup(
            tk,
            layer,
            "sh-network-pop",
            "sh-network",
            Placement::BottomEnd,
            panel(app, tk),
        );
        super::connections::mount(app, tk, layer);
    }
    b
}

fn panel(app: &App, tk: &Tk) -> El {
    let is_offline = offline(app);
    let in_demo = demo(app);
    let width = super::connections::width(app, tk);
    // The switch is the preference: drawing the combined state made it read "off" under
    // KASSIBER_NO_EGRESS, and a press then wrote the preference it already had.
    let online_switch = crate::ui::switch(
        tk,
        "sh-online",
        !offline_mode(app),
        &t("chrome:network.offlineMode.label"),
    )
    // While the daemon switches books (opening or leaving the demo), a write would land in
    // whichever book's preference files come next: wait for the switch.
    // The scenes' preview has no preference files of its own: its switch would write the
    // launch's, so it stays off there.
    .disabled(app.switching() || app.demo.preview)
    .on_press(move |s: &mut App| {
        if s.switching() || s.demo.preview {
            return;
        }
        s.send(
            "ui.network.offline.set",
            json!({"enabled": !offline_mode(s)}),
            "shell.offline_set",
        );
    });
    // A ghost 1.75 rem icon button on the shared surface: its RefreshCw spins while probing,
    // which `button::icon_button` has no busy state for.
    let side = tk.r(1.75);
    let check = button::sized_surface(
        tk,
        row().key("sh-check-connections").size(side, side).center(),
        button::Variant::Ghost,
        side,
    )
    .role("button")
    .label(t("chrome:network.checkConnections"))
    .help(t("chrome:network.checkConnections"))
    .focusable(true)
    .disabled(is_offline || app.shell.probing)
    .opacity(if is_offline { 0.5 } else { 1.0 })
    .on_press(check_connections)
    .child({
        if app.shell.probing {
            crate::ui::loading(tk.r(0.875), tk.muted_fg)
        } else {
            ic(&I::REFRESH_CW, tk.r(0.875), tk.muted_fg)
        }
    });
    // The header: the title, the check button, and the switch at the end. The switch's name is
    // in its label and tooltip. The demo's rows are samples: nothing to check.
    let controls = row()
        .gap(tk.r(0.5))
        .center_y()
        .children((!in_demo).then_some(check))
        .child(online_switch.help(t("chrome:network.offlineMode.label")));
    let header = super::popover_header(
        tk,
        &t("chrome:network.outboundConnections"),
        None,
        Some(controls),
    );
    let list = super::exposure::list(app);
    let pad = super::menu_pad(tk);
    let mut wrap = col().key("sh-net-body").w_full().padding(pad);
    if !in_demo && app.read("ui.backends.settings.list").is_none() {
        wrap = wrap.child(
            row().w_full().px(tk.r(0.625)).py(tk.r(1.0)).child(
                text(t("chrome:network.loading"))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg),
            ),
        );
    } else if list.is_empty() {
        wrap = wrap.child(
            col()
                .w_full()
                .px(tk.r(0.625))
                .py(tk.r(1.0))
                .gap(tk.r(0.75))
                .child(
                    text(t("chrome:network.noneConfigured"))
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg),
                )
                .child(
                    crate::ui::button::button(
                        tk,
                        "sh-add-connection",
                        crate::ui::button::Variant::Outline,
                        crate::ui::button::Size::Sm,
                        Some(&I::PLUS),
                        &t("chrome:network.addConnection"),
                        true,
                    )
                    .on_press(crate::settings::open),
                ),
        );
    } else {
        wrap = wrap.child(super::connections::view(app, tk, list));
    }
    let mut out = col()
        .w(width)
        .role("dialog")
        .label(t("chrome:network.outboundConnections"))
        .child(header)
        .child(wrap);
    let note = |key: &str| {
        row()
            .w_full()
            .px(tk.r(1.0))
            .py(tk.r(0.75))
            .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
            .border_layout()
            .child(
                text(t(key))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg)
                    .wrap()
                    .shrink(),
            )
    };
    // Offline first, so a demo panel still ends with its sample note.
    if let Some(key) = offline_note(app) {
        out = out.child(note(key));
    }
    if in_demo {
        out = out.child(note("chrome:network.sample.note").key("sh-net-sample-note"));
    }
    out
}

/// One line of the dropdown's list.
pub(super) fn entry(tk: &Tk, key: String) -> El {
    row()
        .key(key)
        .w_full()
        .min_h(tk.r(2.25))
        .px(tk.r(0.625))
        .py(tk.r(0.25))
        .gap(tk.r(0.625))
        .center_y()
        .radius(tk.r(0.625))
        .hover(tk.muted.alpha(0.5))
}

#[cfg(test)]
mod probe_tls_tests {
    use super::*;

    /// A backend's saved TLS trust goes with its health probe, as with the settings test.
    #[test]
    fn probes_carry_the_saved_tls_trust() {
        let (_, http) = probe_request(&json!({"kind": "esplora", "url": "https://e",
            "certificate": "PEM"}));
        assert_eq!(http["certificate"], "PEM");
        assert_eq!(http["insecure"], false);
        let (_, el) = probe_request(&json!({"kind": "electrum", "url": "ssl://e",
            "insecure": true, "certificate": "PEM"}));
        assert_eq!(el["trust_self_signed"], true);
        assert!(el.get("certificate").is_none());
    }

    /// A stopped Bitcoin Core node answers `reachable: false` with a nested error, not `ok`:
    /// the check fails with that message instead of reading as healthy.
    #[test]
    fn a_core_probe_that_cannot_reach_its_node_fails() {
        let down = json!({"reachable": false, "status": "unresponsive",
            "error": {"code": "backend_unreachable", "message": "connection refused"}});
        assert_eq!(
            probe_failure(&down),
            Some(Some("connection refused".into()))
        );
        assert_eq!(
            probe_failure(&json!({"reachable": true, "status": "ok"})),
            None
        );
        assert_eq!(probe_failure(&json!({"ok": false, "url": "u"})), Some(None));
        assert_eq!(probe_failure(&json!({"ok": true})), None);
    }
}

#[cfg(test)]
mod demo_tests {
    use super::*;
    use crate::app::tests::{answer, inject, quiet_app};

    /// A saved Electrum backend, as `ui.backends.settings.list` answers in a real book.
    fn with_backend(app: &mut App) {
        let id = inject(app, "ui.backends.settings.list", "app.backends");
        answer(
            app,
            &id,
            "ui.backends.settings.list",
            json!({"backends": [{"name": "home-fulcrum", "kind": "electrum",
                "chain": "bitcoin", "network": "regtest", "url": "tcp://127.0.0.1:60401"}]}),
        );
        app.pump();
        app.sent.clear();
    }

    #[test]
    fn the_demo_lists_sample_rows_in_a_neutral_state() {
        let mut app = quiet_app();
        app.demo.preview = true;
        let rows = listed(&app);
        let shape: Vec<(&str, &str, &str)> = rows
            .iter()
            .map(|b| {
                (
                    b["kind"].as_str().unwrap(),
                    b["chain"].as_str().unwrap(),
                    b["network"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            shape,
            vec![
                ("electrum", "bitcoin", "regtest"),
                ("esplora", "bitcoin", "regtest"),
                ("esplora", "liquid", "elementsregtest"),
            ]
        );
        assert_eq!(
            super::super::exposure::list(&app)
                .iter()
                .map(crate::settings::model::protocol_label)
                .collect::<Vec<_>>(),
            ["Electrum / Fulcrum", "Explorer API", "Explorer API"]
        );
        for b in &rows {
            let url = b["url"].as_str().unwrap();
            assert!(
                url.contains(".regtest.internal:") || url.contains(".liquid-regtest.internal:")
            );
        }
        // Not online, not "nothing connected": the demo's own neutral state.
        assert!(state(&app) == State::Sample);
        assert!(tone(&Tk::new(true, 1.0), State::Sample) == Tk::new(true, 1.0).muted_fg);
        // Building the button and dropdown reads nothing and stores nothing.
        app.shell.popup = Some(Popup::Network);
        let mut layer = Vec::new();
        let _ = button(&app, &Tk::new(true, 1.0), &mut layer);
        assert!(!layer.is_empty(), "the dropdown is mounted");
        assert!(app.read("ui.backends.settings.list").is_none());
        assert!(app.sent.is_empty(), "{:?}", app.sent);
    }

    /// The production condition: an open demo (not the scenes' preview) lists the samples and
    /// probes nothing, and its book comes back after it ends.
    #[test]
    fn an_open_demo_lists_samples_and_probes_nothing() {
        let mut app = quiet_app();
        with_backend(&mut app);
        app.demo.active = Some(crate::demo::Session {
            example: crate::demo::Example::Business,
            data_root: "/d/data".into(),
            state_root: "/d".into(),
            env: Vec::new(),
            providers_lost: false,
        });
        assert!(!app.demo.preview);
        assert_eq!(listed(&app).len(), 3);
        check_connections(&mut app);
        app.pump();
        assert!(app.sent.is_empty(), "{:?}", app.sent);
        app.demo.active = None;
        assert_eq!(listed(&app).len(), 1);
    }

    /// A check's result goes with the server it checked, not with whatever takes its name.
    #[test]
    fn a_changed_or_removed_server_loses_its_check_result() {
        let mut app = quiet_app();
        let list = |app: &mut App, servers: Value| {
            let id = inject(app, "ui.backends.settings.list", "app.backends");
            let data = json!({ "backends": servers });
            answer(app, &id, "ui.backends.settings.list", data);
            app.pump();
        };
        let server = |name: &str, url: &str| json!({"name": name, "kind": "esplora", "url": url});
        let (a, b, c) = (
            server("a", "https://a"),
            server("b", "https://b"),
            server("c", "https://c"),
        );
        list(&mut app, json!([a, b, c]));
        app.shell.probes = ["a", "b", "c"].map(|n| (n.into(), Probe::Ok)).into();
        list(&mut app, json!([a, b, c]));
        assert_eq!(app.shell.probes.len(), 3);
        list(&mut app, json!([a, server("b", "https://other")]));
        assert_eq!(app.shell.probes, [("a".to_owned(), Probe::Ok)]);
        // Also where the check names the server and not its address. A new label changes nothing.
        let node = |url: &str, label: &str| json!({"name": "n", "kind": "lnd", "url": url, "display_name": label});
        list(&mut app, json!([node("https://n", "Node")]));
        app.shell.probes = vec![("n".into(), Probe::Ok)];
        list(&mut app, json!([node("https://n", "My node")]));
        assert_eq!(app.shell.probes.len(), 1);
        list(&mut app, json!([node("https://other", "My node")]));
        assert!(app.shell.probes.is_empty());
        // One that still waits for its turn is checked at its new address, unless it is gone.
        app.shell.probes = vec![("n".into(), Probe::Waiting)];
        list(&mut app, json!([node("https://third", "My node")]));
        assert_eq!(app.shell.probes, [("n".to_owned(), Probe::Waiting)]);
        list(&mut app, json!([]));
        assert!(app.shell.probes.is_empty());
    }

    #[test]
    fn check_connections_sends_nothing_in_the_demo() {
        let mut app = quiet_app();
        // Even a backend list left from the book before the demo is never probed.
        with_backend(&mut app);
        app.demo.preview = true;
        check_connections(&mut app);
        app.pump();
        assert!(app.sent.is_empty(), "{:?}", app.sent);
        assert!(app.shell.probes.is_empty());
        assert!(!app.shell.probing);
        // A probe answer arriving after the switch continues nothing either.
        app.shell.probes = vec![
            ("home-fulcrum".into(), Probe::Running),
            ("x".into(), Probe::Waiting),
        ];
        app.shell.probing = true;
        let ok = Reply {
            kind: "ui.backends.electrum.test".into(),
            data: json!({"ok": true}),
            error: None,
            error_detail: Value::Null,
            elapsed: std::time::Duration::ZERO,
        };
        on_probe(&mut app, &ok);
        assert!(app.sent.is_empty(), "{:?}", app.sent);
        assert!(app.shell.probes.is_empty());
        assert!(!app.shell.probing);
        assert!(state(&app) == State::Sample);
    }
}

#[cfg(test)]
mod offline_switch_tests {
    use super::*;

    fn with_offline(offline: bool, environment_blocked: bool) -> App {
        let mut app = App::new();
        app.reads.insert(
            "ui.network.offline".into(),
            Reply {
                kind: "ui.network.offline".into(),
                data: json!({"offline": offline, "environment_blocked": environment_blocked}),
                error: None,
                error_detail: Value::Null,
                elapsed: std::time::Duration::ZERO,
            },
        );
        app
    }

    /// Under KASSIBER_NO_EGRESS with offline mode off, the switch shows the preference (on) and
    /// the note names the environment; a press turns offline mode on, not "off" again.
    #[test]
    fn the_switch_follows_the_preference_while_the_environment_blocks_backends() {
        let app = with_offline(false, true);
        assert!(offline(&app));
        assert!(!offline_mode(&app));
        assert_eq!(
            offline_note(&app),
            Some("chrome:network.offlineMode.environment")
        );
        let app = with_offline(true, true);
        assert!(offline_mode(&app));
        assert_eq!(offline_note(&app), Some("chrome:network.offlineMode.on"));
        let app = with_offline(false, false);
        assert!(!offline(&app));
        assert_eq!(offline_note(&app), None);
    }
}
