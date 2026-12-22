//! The network status button and "Outbound connections" dropdown (NetworkStatusIndicator.tsx).
//! Mount reads are local (`ui.network.offline`, `ui.backends.settings.list`); probes run only
//! when the user presses "Check connections", one backend at a time. In the demo book, which
//! has no backend, the dropdown lists `demo_samples` instead: view-only rows, never sent to the
//! daemon, never probed.

use rune::{Color, El, col, row, text};
use rune_kit::Placement;
use serde_json::{Value, json};

use super::{Popup, Probe, mount_popup};
use crate::app::{App, Reply};
use crate::i18n::{t, tc};
use crate::icons as I;
use crate::settings::model::{Backend, Net};
use crate::theme::Tk;
use crate::ui::button;
use crate::ui::{dot, ic};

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
    if let Some(p) = app
        .shell
        .probes
        .iter_mut()
        .find(|(_, p)| *p == Probe::Running)
    {
        p.1 = match (&r.error, probe_failure(&r.data)) {
            (None, None) => Probe::Ok,
            (Some(e), _) => Probe::Failed(e.clone()),
            (None, Some(e)) => Probe::Failed(e.unwrap_or_else(|| t("chrome:network.checkFailed"))),
        };
    }
    next_probe(app);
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
    // The glyph is the connection's state. The dot only says that someone else's server sees
    // addresses; its absence promises nothing.
    let mut says = label(s);
    let mut mark = None;
    if let Some(warning) = super::exposure::warning(app) {
        says = format!("{says}\n{warning}");
        mark = Some(
            dot(tk.r(0.4375), tk.warn.text)
                .absolute(tk.r(1.25), tk.r(1.1875))
                .a11y_hidden(),
        );
    }
    let b = b
        .role("button")
        .label(says.clone())
        .help(says)
        .expanded(open)
        .focusable(true)
        .on_press(|s: &mut App| {
            s.shell.toggle(Popup::Network);
            // Which price source is on: a local read.
            if s.read("ui.maintenance.settings").is_none() {
                s.send("ui.maintenance.settings", Value::Null, "shell.maintenance");
            }
        })
        .child(ic(glyph, tk.r(1.0), tn))
        .children(mark);
    if open {
        mount_popup(
            tk,
            layer,
            "sh-network-pop",
            "sh-network",
            Placement::BottomEnd,
            panel(app, tk),
        );
    }
    b
}

fn panel(app: &App, tk: &Tk) -> El {
    let is_offline = offline(app);
    let in_demo = demo(app);
    // Before the first layout the window width is unknown (0): take the full width then, as a
    // headless snapshot's single frame does.
    let width = if app.shell.window_w > 0.0 {
        tk.r(25.0).min(app.shell.window_w - tk.rem)
    } else {
        tk.r(25.0)
    };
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
    // The glass header: the title, then a `gap-3` group of the switch (with its `text-xs
    // font-medium` caption after it) and the check button.
    // The demo's rows are samples: nothing to check.
    let mut controls = row().gap(tk.r(0.75)).center_y().child(
        row().gap(tk.r(0.5)).center_y().child(online_switch).child(
            text(t("chrome:network.offlineMode.label"))
                .font(tk.txs(500.0))
                .color(tk.muted_fg),
        ),
    );
    if !in_demo {
        controls = controls.child(check);
    }
    let summary = checked_summary(app);
    let header = super::popover_header(
        tk,
        &t("chrome:network.outboundConnections"),
        summary.as_deref(),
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
        let mut groups = col().w_full().max_h(tk.r(28.0)).scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
        // A few read best as they are; many fold into one line per kind.
        if list.len() <= FEW {
            for b in &list {
                groups = groups.child(server(app, tk, b, true));
            }
        } else {
            for group in groups_of(app, list) {
                groups = groups.child(group.view(app, tk));
            }
        }
        wrap = wrap.child(groups);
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
    out.children(super::exposure::manage(app, tk))
}

/// What the last check found, once there was one: `8 reachable · 1 failed`.
fn checked_summary(app: &App) -> Option<String> {
    let count = |wanted: fn(&Probe) -> bool| {
        let probes = app.shell.probes.iter();
        probes.filter(|(_, probe)| wanted(probe)).count()
    };
    let ok = count(|p| *p == Probe::Ok);
    let failed = count(|p| matches!(p, Probe::Failed(_)));
    let parts: Vec<String> = [("reachable", ok), ("unreachable", failed)]
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .map(|(name, n)| tc(&format!("chrome:network.checked.{name}"), n, &[]))
        .collect();
    (!parts.is_empty() && !offline(app)).then(|| parts.join(" · "))
}

/// The kinds of connection, in the order the dropdown lists them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Bitcoin,
    Liquid,
    Lightning,
    BtcPay,
    Exchange,
    Prices,
}
const KINDS: [Kind; 6] = [
    Kind::Bitcoin,
    Kind::Liquid,
    Kind::Lightning,
    Kind::BtcPay,
    Kind::Exchange,
    Kind::Prices,
];
impl Kind {
    fn of(b: &Backend) -> Self {
        let kind = b.kind.as_deref().unwrap_or("").to_lowercase();
        match b.net_kind {
            _ if exchange(&kind) => Self::Exchange,
            _ if kind == "btcpay" => Self::BtcPay,
            Net::Btc => Self::Bitcoin,
            Net::Liquid => Self::Liquid,
            Net::Ln => Self::Lightning,
            Net::Fx => Self::Prices,
        }
    }
    /// Glyph, fold key, and settings section.
    fn parts(self) -> (&'static rune::Icon, &'static str, &'static str) {
        match self {
            Self::Bitcoin => (&I::BITCOIN, "bitcoin", "bitcoin"),
            Self::Liquid => (&I::DROPLETS, "liquid", "liquid"),
            Self::Lightning => (&I::ZAP, "lightning", "bitcoin"),
            Self::BtcPay => (&I::RECEIPT, "btcpay", "bitcoin"),
            Self::Exchange => (&I::ARROW_LEFT_RIGHT, "exchange", "bitcoin"),
            Self::Prices => (&I::CHART_LINE, "prices", "market"),
        }
    }
}
/// An exchange account's API. It knows the account, not the wallets.
pub(super) fn exchange(kind: &str) -> bool {
    matches!(
        kind,
        "kraken"
            | "coinbase"
            | "binance"
            | "bitpanda"
            | "bitvavo"
            | "bitstamp"
            | "bitfinex"
            | "bitcoinde"
            | "coinos"
    )
}

/// Up to this many connections show without folding.
const FEW: usize = 5;

struct Group {
    kind: Kind,
    servers: Vec<Backend>,
    /// A failure never hides in a fold.
    open: bool,
}
fn probe<'a>(app: &'a App, id: &str) -> Option<&'a Probe> {
    let mut probes = app.shell.probes.iter();
    probes.find(|(name, _)| name == id).map(|(_, probe)| probe)
}
fn groups_of(app: &App, list: Vec<Backend>) -> Vec<Group> {
    let mut groups: Vec<Group> = KINDS
        .into_iter()
        .map(|kind| {
            let of = list.iter().filter(|b| Kind::of(b) == kind);
            let servers: Vec<Backend> = of.cloned().collect();
            let failed = servers
                .iter()
                .any(|b| matches!(probe(app, &b.id), Some(Probe::Failed(_))));
            Group {
                kind,
                servers,
                open: failed,
            }
        })
        .filter(|group| !group.servers.is_empty())
        .collect();
    groups.sort_by_key(|group| !group.open);
    groups
}

/// How the last check went. Nothing before one: the row then has no state to show.
fn mark(app: &App, tk: &Tk, probe: Option<&Probe>) -> Option<(Color, String)> {
    if offline(app) || demo(app) {
        return None;
    }
    let (color, name) = match probe? {
        Probe::Ok => (tk.good.text, "healthy"),
        Probe::Failed(_) => (tk.alert.text, "failed"),
        Probe::Waiting | Probe::Running => (tk.muted_fg, "checking"),
    };
    Some((color, t(&format!("chrome:network.health.{name}"))))
}

impl Group {
    fn view(&self, app: &App, tk: &Tk) -> El {
        if let [only] = self.servers.as_slice() {
            return server(app, tk, only, true);
        }
        let (glyph, name, _) = self.kind.parts();
        let key = format!("sh-net-g-{name}");
        let open = crate::settings::is_open(app, &key, self.open);
        let title = t(&format!("chrome:network.kinds.{name}"));
        let names: Vec<&str> = self.servers.iter().map(|b| b.name.as_str()).collect();
        let worst = self
            .servers
            .iter()
            .filter_map(|b| probe(app, &b.id))
            .max_by_key(|p| match p {
                Probe::Ok => 0,
                Probe::Waiting | Probe::Running => 1,
                Probe::Failed(_) => 2,
            });
        // Folded, the line names its servers, unless one of them is worth a warning.
        let foreign = self
            .servers
            .iter()
            .filter(|b| super::exposure::fact(app, b).1);
        let foreign = foreign.count();
        let (caption, ink) = match foreign {
            _ if open => (String::new(), tk.muted_fg),
            0 => (names.join(", "), tk.muted_fg),
            n => (tc("chrome:network.exposure.among", n, &[]), tk.warn.text),
        };
        let mut head = entry(tk, key.clone())
            .min_h(tk.r(2.25))
            .child(ic(glyph, tk.r(1.0), tk.muted_fg))
            .child(
                text(title.clone())
                    .font(tk.tsm(500.0))
                    .color(tk.fg)
                    .single_line(),
            )
            .child(
                text(caption.clone())
                    .font(tk.txs(400.0))
                    .color(ink)
                    .truncate()
                    .w(0.0)
                    .grow(1.0),
            );
        let state = mark(app, tk, worst);
        let mut label = format!("{title}, {}", names.join(", "));
        if let Some((color, state)) = state.filter(|_| !open) {
            label = format!("{label}, {state}");
            head = head.child(dot(tk.r(0.4375), color));
        }
        let head = head
            .child(
                text(crate::format::count(self.servers.len()))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg),
            )
            .child(ic(
                if open {
                    &I::CHEVRON_UP
                } else {
                    &I::CHEVRON_DOWN
                },
                tk.r(0.875),
                tk.muted_fg,
            ))
            .role("button")
            .label(label)
            .expanded(open);
        let first = self.open;
        let head = head
            .focusable(true)
            .on_press(move |a: &mut App| crate::settings::toggle_open(a, &key, first));
        let mut out = col().w_full().child(head);
        if open {
            for b in &self.servers {
                out = out.child(server(app, tk, b, false));
            }
        }
        out
    }
}

/// One connection: its name, whose it is, and how the last check went. `alone` shows its kind,
/// which its group says otherwise.
fn server(app: &App, tk: &Tk, b: &Backend, alone: bool) -> El {
    let (glyph, _, section) = Kind::of(b).parts();
    let probe = probe(app, &b.id);
    let state = mark(app, tk, probe);
    let (fact, warns) = super::exposure::fact(app, b);
    let mut help = format!("{}\n{}", crate::settings::model::protocol_label(b), b.url);
    if let Some(Probe::Failed(error)) = probe {
        help = format!("{help}\n{error}");
    }
    let label = [
        Some(b.name.clone()),
        Some(fact.clone()),
        state.as_ref().map(|(_, state)| state.clone()),
    ];
    let label: Vec<String> = label.into_iter().flatten().collect();
    let mut r = entry(tk, format!("sh-net-row-{}", b.id));
    r = if alone {
        r.child(ic(glyph, tk.r(1.0), tk.muted_fg))
    } else {
        r.pl(tk.r(2.25))
    };
    r = r
        .child(
            col()
                .w(0.0)
                .grow(1.0)
                .gap(tk.r(0.125))
                .child(
                    crate::ui::oneline::revealed(b.name.clone(), crate::ui::oneline::Cut::Middle)
                        .font(tk.tsm(500.0))
                        .color(tk.fg),
                )
                .child(
                    text(fact)
                        .font(tk.txs(400.0))
                        .color(if warns { tk.warn.text } else { tk.muted_fg })
                        .truncate(),
                ),
        )
        .help(help);
    if let Some((color, state)) = state {
        // Only what is not as it should be needs words.
        let words =
            (probe != Some(&Probe::Ok)).then(|| text(state).font(tk.txs(400.0)).color(tk.muted_fg));
        r = r.child(
            row()
                .gap(tk.r(0.375))
                .center_y()
                .children(words)
                .child(dot(tk.r(0.4375), color)),
        );
    }
    // A real row opens its settings; a sample row has none to open.
    if demo(app) {
        return r;
    }
    r.role("button")
        .label(label.join(", "))
        .focusable(true)
        .on_press(move |a: &mut App| super::exposure::open(a, section))
}

/// One line of the dropdown's list.
pub(super) fn entry(tk: &Tk, key: String) -> El {
    row()
        .key(key)
        .w_full()
        .min_h(tk.r(2.875))
        .px(tk.r(0.625))
        .py(tk.r(0.3125))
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
mod group_tests {
    use super::*;
    use crate::app::tests::{answer, inject, quiet_app};

    fn with(servers: &[(&str, &str, &str)]) -> App {
        let mut app = quiet_app();
        let servers: Vec<Value> = servers
            .iter()
            .map(|(name, kind, chain)| {
                json!({"name": name, "kind": kind, "chain": chain, "url": "https://example.org"})
            })
            .collect();
        let id = inject(&mut app, "ui.backends.settings.list", "app.backends");
        let data = json!({ "backends": servers });
        answer(&mut app, &id, "ui.backends.settings.list", data);
        app.pump();
        app
    }

    /// Many connections fold into one line per kind, and the kind with a failure comes first
    /// and open.
    #[test]
    fn many_connections_fold_by_kind_and_a_failure_stays_in_sight() {
        let mut app = with(&[
            ("a", "electrum", "bitcoin"),
            ("b", "esplora", "bitcoin"),
            ("c", "liquid-esplora", "liquid"),
            ("d", "lnd", "bitcoin"),
            ("e", "btcpay", "bitcoin"),
            ("f", "kraken", ""),
            ("g", "bitpanda", ""),
        ]);
        let shape = |app: &App| -> Vec<(&str, usize, bool)> {
            groups_of(app, super::super::exposure::list(app))
                .iter()
                .map(|g| (g.kind.parts().1, g.servers.len(), g.open))
                .collect()
        };
        assert_eq!(
            shape(&app),
            [
                ("bitcoin", 2, false),
                ("liquid", 1, false),
                ("lightning", 1, false),
                ("btcpay", 1, false),
                ("exchange", 2, false),
            ]
        );
        assert_eq!(checked_summary(&app), None);
        app.shell.probes = vec![
            ("a".into(), Probe::Ok),
            ("g".into(), Probe::Failed("no answer".into())),
        ];
        assert_eq!(shape(&app)[0], ("exchange", 2, true));
        assert!(checked_summary(&app).is_some());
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
