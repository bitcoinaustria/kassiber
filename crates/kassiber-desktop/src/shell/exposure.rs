//! Who sees the wallets' queries, as one colour beside the network button and a checklist in its
//! dropdown. Judged from saved settings alone; nothing is contacted.
//!
//! It covers the servers wallets ask: they see addresses. A price source sees only an IP address
//! and that prices are fetched, so the dropdown names it and the colour leaves it out.

use rune::{Color, El, col, row, text};

use crate::app::App;
use crate::i18n::{t, tc, tr};
use crate::settings::model::{self, Backend, Net, Posture};
use crate::theme::Tk;
use crate::ui::dot;

/// The weakest server wallets use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Level {
    /// Offline, or only the user's own servers.
    Own,
    /// Someone else's server, but through Tor or a proxy.
    Shielded,
    /// Someone else's server sees the IP address and the addresses.
    Exposed,
}

fn list(app: &App) -> Vec<Backend> {
    let maintenance = app.read("ui.maintenance.settings");
    model::backends(app.read("ui.backends.settings.list"), maintenance)
}

/// The servers wallets ask: those a wallet names, and the default, which serves the others.
fn asked(app: &App) -> Vec<(Backend, Posture)> {
    let used = |b: &Backend| b.net_kind != Net::Fx && (b.is_default || !b.wallet_refs.is_empty());
    list(app)
        .into_iter()
        .filter(|b| b.on && used(b))
        .map(|b| {
            let posture = model::backend_trust(&b).posture;
            (b, posture)
        })
        .collect()
}

/// `None` in the demo and while no wallet has a server to ask.
pub(super) fn level(app: &App) -> Option<Level> {
    if super::network::demo(app) {
        return None;
    }
    if super::network::offline(app) {
        return Some(Level::Own);
    }
    asked(app)
        .into_iter()
        .map(|(_, posture)| match posture {
            Posture::OnDevice | Posture::SelfHosted => Level::Own,
            Posture::Shielded => Level::Shielded,
            Posture::Remote => Level::Exposed,
        })
        .max_by_key(|level| *level as u8)
}

pub(super) fn tone(tk: &Tk, level: Level) -> Color {
    match level {
        Level::Own => tk.good.text,
        Level::Shielded => tk.muted_fg,
        Level::Exposed => tk.warn.text,
    }
}

fn key(name: &str) -> String {
    format!("chrome:network.exposure.{name}")
}

/// One line for the button's tooltip and the dropdown's heading.
pub(super) fn summary(app: &App, level: Level) -> String {
    let count = |posture: Posture| asked(app).iter().filter(|(_, p)| *p == posture).count();
    match level {
        Level::Own if super::network::offline(app) => t(&key("offline")),
        Level::Own => t(&key("own")),
        Level::Shielded => t(&key("shielded")),
        Level::Exposed => tc(&key("exposed"), count(Posture::Remote), &[]),
    }
}

/// The checklist: what keeps the queries from staying with the user, and where to change it.
pub(super) fn section(app: &App, tk: &Tk) -> Option<El> {
    let level = level(app)?;
    let line = |s: String| {
        text(s)
            .font(tk.txs(400.0))
            .color(tk.muted_fg)
            .wrap()
            .w_full()
    };
    let mut body = col().w(0.0).grow(1.0).gap(tk.r(0.25)).child(
        text(summary(app, level))
            .font(tk.tsm(500.0))
            .color(tk.fg)
            .wrap()
            .w_full(),
    );
    if level != Level::Own {
        for (b, posture) in asked(app) {
            let how = match posture {
                Posture::Remote => "remoteItem",
                Posture::Shielded => "shieldedItem",
                Posture::OnDevice | Posture::SelfHosted => continue,
            };
            body = body.child(line(tr(&key(how), &[("name", &b.name)])));
        }
        body = body.child(line(t(&key("hint"))));
    }
    if !super::network::offline(app) {
        let prices = list(app)
            .into_iter()
            .find(|b| b.net_kind == Net::Fx && b.on)
            .filter(|b| model::backend_trust(b).posture == Posture::Remote);
        if let Some(b) = prices {
            body = body.child(line(tr(&key("prices"), &[("name", &b.name)])));
        }
    }
    let manage = crate::ui::button::button(
        tk,
        "sh-net-exposure-manage",
        crate::ui::button::Variant::Outline,
        crate::ui::button::Size::Xs,
        None,
        &t(&key("manage")),
        true,
    )
    .on_press(|a: &mut App| {
        a.shell.popup = None;
        crate::settings::open_section(a, "privacy");
    });
    Some(
        row()
            .key("sh-net-exposure")
            .w_full()
            .px(tk.r(1.0))
            .py(tk.r(0.75))
            .gap(tk.r(0.75))
            .items_start()
            .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
            .border_layout()
            .child(
                row()
                    .h(tk.r(1.25))
                    .center_y()
                    .child(dot(tk.r(0.625), tone(tk, level))),
            )
            .child(body)
            .child(manage),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Reply;
    use serde_json::{Value, json};

    fn read(app: &mut App, kind: &str, data: Value) {
        let reply = Reply {
            kind: kind.into(),
            data,
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        app.reads.insert(kind.into(), reply);
    }
    fn with(backends: Value) -> App {
        let mut app = crate::app::tests::quiet_app();
        let network = json!({"offline": false, "environment_blocked": false});
        read(&mut app, "ui.network.offline", network);
        read(
            &mut app,
            "ui.backends.settings.list",
            json!({ "backends": backends }),
        );
        app
    }
    fn server(url: &str, more: Value) -> Value {
        let mut b = json!({"name": url, "kind": "electrum", "chain": "bitcoin", "network": "main",
            "url": url, "has_url": true, "is_default": false, "wallet_refs": []});
        for (k, v) in more.as_object().unwrap() {
            b[k] = v.clone();
        }
        b
    }

    /// The weakest server a wallet uses decides. One that is only saved asks nothing.
    #[test]
    fn the_weakest_server_in_use_decides() {
        let used = json!({"wallet_refs": ["b/p/w"]});
        let own = server("tcp://192.168.1.5:50001", json!({"is_default": true}));
        let idle = server("ssl://electrum.example:50002", json!({}));
        let tor = server(
            "tcp://abcdefghij.onion:50001",
            json!({"wallet_refs": ["b/p/w"], "tor_proxy": "socks5h://127.0.0.1:9050"}),
        );
        let remote = server("ssl://electrum.example:50002", used);
        for (servers, expected) in [
            (vec![], None),
            (vec![idle.clone()], None),
            (vec![own.clone(), idle], Some(Level::Own)),
            (vec![own.clone(), tor.clone()], Some(Level::Shielded)),
            (vec![own, tor, remote], Some(Level::Exposed)),
        ] {
            assert_eq!(level(&with(json!(servers))), expected, "{servers:?}");
        }
        let mine = json!({"wallet_refs": ["b/p/w"], "infrastructure_owner": "self"});
        let mine = server("ssl://node.example:50002", mine);
        assert_eq!(level(&with(json!([mine]))), Some(Level::Own));
    }

    #[test]
    fn offline_is_private_whatever_is_saved_and_prices_never_colour() {
        let remote = server("ssl://electrum.example:50002", json!({"is_default": true}));
        let mut app = with(json!([remote]));
        assert_eq!(level(&app), Some(Level::Exposed));
        let network = json!({"offline": true, "environment_blocked": false});
        read(&mut app, "ui.network.offline", network);
        assert_eq!(level(&app), Some(Level::Own));

        let own = server("tcp://127.0.0.1:50001", json!({"is_default": true}));
        let mut app = with(json!([own]));
        let live = json!({"settings": {"market_rate_provider": "coinbase-exchange",
            "source_classes": {"market_rates": true}}});
        read(&mut app, "ui.maintenance.settings", live);
        assert_eq!(level(&app), Some(Level::Own));
        assert!(section(&app, &Tk::new(true, 1.0)).is_some());
        assert!(app.sent.is_empty(), "{:?}", app.sent);
    }
}
