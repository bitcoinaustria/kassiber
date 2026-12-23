//! Whose servers the connections are, and what one run by someone else gets to see. Stated from
//! saved settings alone; nothing is contacted.
//!
//! Only facts, never a promise: that a server is the user's own does not say that nobody
//! watches the line to it. So a server run by someone else is marked, and nothing is marked safe.

use super::connections::exchange;
use super::network::{demo, listed, offline};
use crate::app::App;
use crate::i18n::{t, tc};
use crate::settings::model::{self, Backend, Net, Owner, Posture};

/// What the dropdown lists: the servers, and the price source while live prices are on.
pub(super) fn list(app: &App) -> Vec<Backend> {
    let servers = serde_json::json!({ "backends": listed(app) });
    let maintenance = app.read("ui.maintenance.settings").filter(|_| !demo(app));
    let mut list = model::backends(Some(&servers), maintenance);
    list.retain(|b| b.on);
    list
}

/// Whether wallets ask this server: one names it, or it is the default, which serves the others.
/// An exchange knows its account and a price source an IP address; neither sees a wallet.
fn asked(b: &Backend) -> bool {
    b.net_kind != Net::Fx
        && !exchange(&b.kind.as_deref().unwrap_or("").to_lowercase())
        && (b.is_default || !b.wallet_refs.is_empty())
}
fn exposed(b: &Backend) -> bool {
    asked(b) && posture(b) == Posture::Remote
}
/// The settings' posture, except that a server the user says someone else runs stays theirs in
/// the user's own network too.
fn posture(b: &Backend) -> Posture {
    let posture = model::backend_trust(b).posture;
    let theirs = b.infrastructure_owner == Some(Owner::ThirdParty) && !loopback(&b.url);
    match posture {
        Posture::OnDevice if theirs => match b.proxy {
            Some(Some(_)) => Posture::Shielded,
            _ => Posture::Remote,
        },
        posture => posture,
    }
}

fn key(name: &str) -> String {
    format!("chrome:network.exposure.{name}")
}

/// The title bar's hint while someone else's server sees the wallets' addresses.
pub(super) fn warning(app: &App) -> Option<String> {
    if demo(app) || offline(app) {
        return None;
    }
    let count = list(app).iter().filter(|b| exposed(b)).count();
    (count > 0).then(|| tc(&key("exposed"), count, &[]))
}

/// Whether an address is this very computer and not another one in the user's network.
fn loopback(url: &str) -> bool {
    let host = model::endpoint_host(url);
    host == "localhost"
        || host == "::1"
        || host.starts_with("127.")
        || host.ends_with(".localhost")
        || url.trim().to_lowercase().starts_with("cln://local")
}

/// One line on whose server `b` is, and whether it is worth a warning.
pub(super) fn fact(app: &App, b: &Backend) -> (String, bool) {
    if demo(app) {
        return (t("chrome:network.sample.tag"), false);
    }
    let name = match posture(b) {
        _ if b.net_kind == Net::Fx => "prices",
        _ if exchange(&b.kind.as_deref().unwrap_or("").to_lowercase()) => "account",
        Posture::OnDevice if loopback(&b.url) => "device",
        Posture::OnDevice => "lan",
        Posture::SelfHosted => "own",
        _ if !asked(b) => "unused",
        Posture::Shielded => "shielded",
        Posture::Remote => "foreign",
    };
    (t(&key(name)), exposed(b) && !offline(app))
}

/// Opens the settings of a kind of server. Lightning has its own page only with developer tools;
/// without them the privacy page is the one that lists its servers.
pub(super) fn open(app: &mut App, section: &str) {
    app.shell.popup = None;
    let section = match section {
        "lightning" if !app.prefs.developer_tools => "privacy",
        section => section,
    };
    crate::settings::open_section(app, section);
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

    /// A Lightning server's settings are on a page that lists it, with and without developer tools.
    #[test]
    fn a_lightning_server_opens_a_page_that_lists_it() {
        for (tools, page) in [(true, "lightning"), (false, "privacy")] {
            let mut app = with(json!([]));
            app.onboarding.identity = Some(Default::default());
            app.locked = false;
            app.prefs.developer_tools = tools;
            open(&mut app, "lightning");
            assert!(app.shell.settings_open);
            let page = crate::settings::section_for_slug(page).unwrap();
            assert_eq!(app.shell.settings_section, page);
        }
    }

    /// Only someone else's server that a wallet asks is worth a mark. The user's own, one behind
    /// Tor, one only saved, an exchange account and a price source are not.
    #[test]
    fn only_a_foreign_server_in_use_is_marked() {
        let used = json!({"wallet_refs": ["b/p/w"]});
        let own = server("tcp://192.168.1.5:50001", json!({"is_default": true}));
        let idle = server("ssl://electrum.example:50002", json!({}));
        let tor = server(
            "tcp://abcdefghij.onion:50001",
            json!({"wallet_refs": ["b/p/w"], "tor_proxy": "socks5h://127.0.0.1:9050"}),
        );
        let cln = json!({"kind": "coreln", "wallet_refs": ["b/p/w"]});
        let cln = server("cln://local", cln);
        let kraken = json!({"kind": "kraken", "wallet_refs": ["b/p/w"]});
        let kraken = server("https://api.kraken.com", kraken);
        let mine = json!({"wallet_refs": ["b/p/w"], "infrastructure_owner": "self"});
        let mine = server("ssl://node.example:50002", mine);
        let remote = server("ssl://electrum.example:50002", used);
        let mut app = with(json!([own, idle, tor, cln, kraken, mine]));
        let live = json!({"settings": {"market_rate_provider": "coinbase-exchange",
            "source_classes": {"market_rates": true}}});
        read(&mut app, "ui.maintenance.settings", live);
        assert_eq!(warning(&app), None);
        assert_eq!(list(&app).len(), 7);
        assert!(list(&app).iter().all(|b| !fact(&app, b).1));

        let mut app = with(json!([own, remote]));
        assert!(warning(&app).is_some());
        assert_eq!(list(&app).iter().filter(|b| fact(&app, b).1).count(), 1);
        // Someone else's server in the user's own network is still someone else's.
        let theirs = json!({"wallet_refs": ["b/p/w"], "infrastructure_owner": "third_party"});
        let theirs = server("tcp://192.168.1.9:50001", theirs);
        assert!(warning(&with(json!([own, theirs]))).is_some());
        let network = json!({"offline": true, "environment_blocked": false});
        read(&mut app, "ui.network.offline", network);
        assert_eq!(warning(&app), None);
        assert!(app.sent.is_empty(), "{:?}", app.sent);
    }
}
