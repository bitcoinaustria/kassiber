//! What the Coins tab says when it has no coins to show, and the one step that changes it. The
//! daemon names the reason (`support.reason`, `freshness.failure`); each has an answer here, so
//! the tab never ends in an error nobody can act on.

use serde_json::Value;

use super::{Read, actions, s};
use crate::app::App;
use crate::i18n::t;
use crate::wallets::conn::Conn;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// Sync this wallet.
    Sync,
    /// The BTCPay server's own page, where its key is replaced.
    Key,
    /// Pick a server that lists coins.
    Server,
    /// The wallet's own form: descriptor, keys, addresses.
    Edit,
}

pub(super) struct Help {
    pub title: String,
    pub body: String,
    pub step: Step,
}

fn help(name: &str, step: Step) -> Help {
    Help {
        title: t(&format!("connections:utxos.help.{name}.title")),
        body: t(&format!("connections:utxos.help.{name}.body")),
        step,
    }
}

fn freshness<'a>(inv: &'a Value, key: &str) -> Option<&'a str> {
    inv.get("freshness").and_then(|x| s(x, key))
}

/// Whether nothing was ever read for this wallet: no count, no comparison.
pub(super) fn never_read(inv: &Value) -> bool {
    freshness(inv, "status") == Some("never_refreshed")
        || freshness(inv, "failure").is_some() && freshness(inv, "last_seen_at").is_none()
}

/// Whether BTCPay lists this wallet's coins.
pub(super) fn from_btcpay(inv: &Value) -> bool {
    inv.get("wallet").and_then(|x| s(x, "sync_mode")) == Some("btcpay")
}

/// The last coin list failed (BTCPay only); what is shown is older than the last sync.
pub(super) fn failed(inv: &Value) -> Option<Help> {
    let (name, step) = match freshness(inv, "failure")? {
        "permission" => ("btcpayPermission", Step::Key),
        "not_served" => ("btcpayNoWallet", Step::Sync),
        "unreadable" => ("btcpayUnreadable", Step::Sync),
        _ => ("btcpayUnreachable", Step::Sync),
    };
    Some(help(name, step))
}

/// The reason there is no list at all, or `None` where an empty list is the answer.
pub(super) fn missing(inv: &Value) -> Option<Help> {
    let support = inv.get("support");
    if support
        .and_then(|x| x.get("supported"))
        .and_then(Value::as_bool)
        != Some(false)
    {
        return failed(inv).or_else(|| {
            (from_btcpay(inv) && never_read(inv)).then(|| help("btcpayNew", Step::Sync))
        });
    }
    let reason = support.and_then(|x| s(x, "reason")).unwrap_or_default();
    Some(match reason {
        "backend_missing" | "backend_kind" => help("server", Step::Server),
        "missing_sp_capability" => help("silentPayments", Step::Server),
        "liquid_descriptor_required" | "missing_blinding_keys" | "descriptor_unavailable" => {
            help("liquid", Step::Edit)
        }
        "no_watch_targets" => help("targets", Step::Edit),
        _ => Help {
            title: t("connections:utxos.unavailableTitle"),
            body: support
                .and_then(|x| s(x, "message"))
                .map(str::to_owned)
                .unwrap_or_else(|| t("connections:utxos.unsupportedFallback")),
            step: Step::Edit,
        },
    })
}

/// Whether the wallet can have coins at all. A file import, an exchange account or a Bark
/// wallet has none to list, so its page offers no Coins tab instead of one that says so.
pub(super) fn offered(app: &App, c: &Conn) -> bool {
    match &app.wallets.detail.utxos {
        Read::Ready(inv) => {
            inv.get("support").and_then(|x| s(x, "reason")) != Some("not_chain_backed")
        }
        Read::Failed(_) => true,
        // The answer is on its way: go by the kind of source, so the tab does not vanish.
        Read::Loading => !matches!(
            super::sync_mode(app, c).as_str(),
            "file_import" | "not_configured"
        ),
    }
}

pub(super) fn take(app: &mut App, step: Step) {
    let Some(c) = actions::conn(app) else { return };
    match step {
        Step::Sync => actions::sync(app, false),
        Step::Edit => actions::open_edit(app),
        Step::Key => {
            let name = app
                .wallets
                .detail
                .utxos
                .ready()
                .and_then(|inv| inv.get("wallet")?.get("backend"))
                .and_then(|b| s(b, "name"))
                .map(str::to_owned);
            let list =
                crate::settings::model::backends(app.read("ui.backends.settings.list"), None);
            match list.iter().find(|b| Some(&b.name) == name.as_ref()) {
                Some(b) => crate::settings::open_server(app, "bitcoin", b),
                None => crate::settings::open_section(app, "bitcoin"),
            }
        }
        Step::Server if actions::live_backends(app, &c).is_empty() => {
            let liquid = super::wallet_chain(app, &c) == "liquid";
            crate::settings::open_section(app, if liquid { "liquid" } else { "bitcoin" });
        }
        Step::Server => {
            actions::open_edit(app);
            app.wallets.detail.select = Some(super::Select::Backend);
        }
    }
}

pub(super) fn label(step: Step) -> String {
    t(match step {
        Step::Sync => "connections:utxos.refresh",
        Step::Key => "connections:utxos.help.key",
        Step::Server => "connections:utxos.help.choose",
        Step::Edit => "connections:utxos.help.edit",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Every reason the daemon gives (`kassiber_wallets::utxos::support`,
    /// `btcpay::coins`) has a text of its own and a step.
    #[test]
    fn every_reason_has_its_own_answer() {
        let source = include_str!("../../../../wallets/src/utxos.rs");
        for reason in [
            "backend_missing",
            "backend_kind",
            "missing_sp_capability",
            "liquid_descriptor_required",
            "missing_blinding_keys",
            "descriptor_unavailable",
            "no_watch_targets",
        ] {
            assert!(source.contains(&format!("\"{reason}\"")), "{reason}");
            let inv = json!({"support": {"supported": false, "reason": reason}});
            let help = missing(&inv).unwrap();
            assert_ne!(
                help.title,
                t("connections:utxos.unavailableTitle"),
                "{reason}"
            );
            assert!(!help.body.contains("utxos."), "{reason}: {}", help.body);
        }
        let btcpay = |freshness: Value| {
            json!({"wallet": {"sync_mode": "btcpay"}, "support": {"supported": true},
                   "freshness": freshness})
        };
        for (failure, step) in [
            ("permission", Step::Key),
            ("not_served", Step::Sync),
            ("unreadable", Step::Sync),
            ("unreachable", Step::Sync),
        ] {
            let help = missing(&btcpay(json!({"status": "stale", "failure": failure}))).unwrap();
            assert_eq!(help.step, step, "{failure}");
        }
        let never = missing(&btcpay(json!({"status": "never_refreshed"}))).unwrap();
        assert_eq!(never.step, Step::Sync);
        assert!(missing(&btcpay(json!({"status": "current"}))).is_none());
    }
}
