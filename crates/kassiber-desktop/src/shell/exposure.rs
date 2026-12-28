//! Whose servers the connections are, and what one run by someone else gets to see. Stated from
//! saved settings alone; nothing is contacted.
//!
//! Only facts: no warning, since many do not mind, and no promise either, since a server of the
//! user's own does not say that nobody watches the line to it. The card offers what helps.

use super::connections::exchange;
use super::network::{demo, listed};
use crate::app::App;
use crate::i18n::t;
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
/// Whether an own server would keep the wallets' addresses from someone else.
pub(super) fn exposed(b: &Backend) -> bool {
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

/// Whether an address is this very computer and not another one in the user's network.
fn loopback(url: &str) -> bool {
    let host = model::endpoint_host(url);
    host == "localhost"
        || host == "::1"
        || host.starts_with("127.")
        || host.ends_with(".localhost")
        || url.trim().to_lowercase().starts_with("cln://local")
}

/// One line on whose server `b` is.
pub(super) fn fact(app: &App, b: &Backend) -> String {
    if demo(app) {
        return t("chrome:network.sample.tag");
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
    t(&key(name))
}

/// The settings page that lists a server. Lightning has its own only with developer tools;
/// without them the privacy page lists its servers.
fn page(app: &App, section: &'static str) -> &'static str {
    match section {
        "lightning" if !app.prefs.developer_tools => "privacy",
        section => section,
    }
}
/// Opens a server's own page, where its address, owner and proxy are set.
pub(super) fn open(app: &mut App, section: &'static str, b: &Backend) {
    app.shell.popup = None;
    let page = page(app, section);
    if b.kind.as_deref() == Some("bitcoinrpc") {
        crate::core_status::choose_saved(app, &b.id);
        crate::settings::open_section(app, page);
    } else if b.net_kind == Net::Fx {
        crate::settings::open_section(app, page);
    } else {
        crate::settings::open_server(app, page, b);
    }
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

    /// A press on a server opens that server's own page, in a section that lists it.
    #[test]
    fn a_server_opens_its_own_page() {
        for (tools, page) in [(true, "lightning"), (false, "privacy")] {
            let node = server("https://10.0.0.5:8080", json!({"kind": "lnd"}));
            let mut app = with(json!([node]));
            app.onboarding.identity = Some(Default::default());
            app.locked = false;
            app.prefs.developer_tools = tools;
            let node = list(&app).remove(0);
            open(&mut app, "lightning", &node);
            assert!(app.shell.settings_open && app.settings.backend.open);
            let page = crate::settings::section_for_slug(page).unwrap();
            assert_eq!(app.shell.settings_section, page);
        }
    }

    /// Adding one's own server starts with an empty address, not with a public server.
    #[test]
    fn ones_own_server_is_not_a_public_one() {
        for section in ["bitcoin", "liquid"] {
            let mut app = with(json!([]));
            app.onboarding.identity = Some(Default::default());
            app.locked = false;
            crate::settings::add_own_server(&mut app, section);
            let form = &app.settings.backend;
            assert!(form.open, "{section}");
            assert_eq!(form.source, "custom");
            assert_eq!(form.owner, Some(Owner::Mine));
            assert!(
                form.url.text.is_empty() && form.e_host.text.is_empty(),
                "{section}"
            );
            assert_eq!(crate::settings::subpage::changes(&app), 0);
        }
    }

    /// Only someone else's server that a wallet asks sees its addresses. The user's own, one behind
    /// Tor, one only saved, an exchange account and a price source do not count.
    #[test]
    fn only_a_foreign_server_in_use_is_exposed() {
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
        assert_eq!(list(&app).len(), 7);
        assert!(!list(&app).iter().any(exposed));

        let count = |app: &App| list(app).iter().filter(|b| exposed(b)).count();
        assert_eq!(count(&with(json!([own, remote]))), 1);
        // Someone else's server in the user's own network is still someone else's.
        let theirs = json!({"wallet_refs": ["b/p/w"], "infrastructure_owner": "third_party"});
        let theirs = server("tcp://192.168.1.9:50001", theirs);
        assert_eq!(count(&with(json!([own, theirs]))), 1);
        assert!(app.sent.is_empty(), "{:?}", app.sent);
    }
}
