//! Shared defaults for the three Core forms. Drawing a form must never look
//! for files or probe a node. Validation of the actual file belongs to the daemon.
use std::path::{Path, PathBuf};

use crate::{app::App, i18n::t};

pub const FILES: &str = "ui.backends.core_files";

/// Only display the management mode. The saved ID and the editable name stay separate.
pub fn base_name(name: &str) -> &str {
    match name.trim() {
        "" | "bitcoin-core" | "kassiber-core" | "bitcoin core" => "Bitcoin Core",
        other => other,
    }
}

pub fn label(name: &str, managed: bool) -> String {
    crate::i18n::tr(
        if managed {
            "connections:add.core.internalName"
        } else {
            "connections:add.core.externalName"
        },
        &[("name", base_name(name))],
    )
}

/// Wallet options deliberately omit URLs. Only the daemon can mark a managed option.
pub fn option_label(row: &serde_json::Value) -> Option<String> {
    (row["kind"] == "bitcoinrpc").then(|| {
        let name = row["display_name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| row["name"].as_str())
            .unwrap_or_default();
        label(name, row["managed_core"] == true)
    })
}

/// The daemon supplies file metadata, never a connectivity verdict. A cookie
/// path stays editable. Basic credentials remain behind a local reference.
pub fn file_candidates(r: &crate::app::Reply, expected: &str) -> Vec<serde_json::Value> {
    if r.error.is_some() {
        return vec![];
    }
    r.data["candidates"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| {
            v["network"]
                .as_str()
                .is_some_and(|network| matches_network(network, expected))
                && v["url"].as_str().is_some_and(|url| direct(url, false))
                && match v["auth_source"].as_str() {
                    Some("cookiefile") => v["cookiefile"].as_str().is_some_and(valid_cookie_path),
                    Some("basic") => v["credential_ref"]
                        .as_str()
                        .is_some_and(|id| id.starts_with("local-core:")),
                    _ => false,
                }
        })
        .cloned()
        .collect()
}

pub fn file_label(c: &serde_json::Value) -> String {
    c["cookiefile"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| t("connections:add.core.authBasicBitcoinConf"))
}

fn network_defaults(network: &str) -> (u16, &'static str) {
    match network {
        "test" | "testnet" | "testnet3" => (18332, "testnet3"),
        "testnet4" => (48332, "testnet4"),
        "signet" => (38332, "signet"),
        "regtest" => (18443, "regtest"),
        _ => (8332, ""),
    }
}

pub fn default_url(network: &str) -> String {
    format!("http://127.0.0.1:{}", network_defaults(network).0)
}

pub fn matches_network(actual: &str, expected: &str) -> bool {
    let normalize = |name| match name {
        "main" | "mainnet" => Some("main"),
        "test" | "testnet" | "testnet3" => Some("test"),
        "signet" => Some("signet"),
        "testnet4" => Some("testnet4"),
        "regtest" => Some("regtest"),
        _ => None,
    };
    normalize(actual).is_some_and(|network| Some(network) == normalize(expected))
}

pub fn cookie_in(folder: &Path, network: &str) -> PathBuf {
    let (_, subdir) = network_defaults(network);
    if subdir.is_empty() || folder.ends_with(subdir) {
        folder.join(".cookie")
    } else {
        folder.join(subdir).join(".cookie")
    }
}

pub fn default_cookie(network: &str) -> String {
    kassiber_paths::Context::from_env()
        .ok()
        .and_then(|ctx| {
            let dir = ctx.bitcoin_core_dirs().into_iter().next()?;
            // Keep the filename visible on narrow forms. The RPC readers
            // expand ~/ on Unix. Windows uses the actual AppData location.
            #[cfg(unix)]
            let dir = Path::new("~").join(dir.strip_prefix(&ctx.home).ok()?);
            cookie_in(&dir, network).into_os_string().into_string().ok()
        })
        .unwrap_or_default()
}

pub fn valid_cookie_path(value: &str) -> bool {
    let value = value.trim();
    let path = Path::new(value);
    if !path.ends_with(".cookie") {
        return false;
    }
    if let Some(tail) = value
        .strip_prefix("~/")
        .or_else(|| value.strip_prefix("~\\").filter(|_| cfg!(windows)))
    {
        if tail.starts_with(['/', '\\']) {
            return false;
        }
        return kassiber_paths::Context::from_env()
            .and_then(|ctx| ctx.expand_user(path))
            .is_ok_and(|p| kassiber_paths::core_storage::local_path(&p));
    }
    kassiber_paths::core_storage::local_path(path)
}

/// Accept a bare local socket only. Never infer plaintext for a remote host.
pub fn endpoint(value: &str) -> String {
    let value = value.trim();
    if let Some((host, port)) = value.rsplit_once(':')
        && (host.eq_ignore_ascii_case("localhost")
            || host == "[::1]"
            || host
                .parse::<std::net::Ipv4Addr>()
                .is_ok_and(|ip| ip.is_loopback()))
        && port.bytes().all(|b| b.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|p| p > 0)
    {
        return format!("http://{value}");
    }
    value.to_owned()
}

/// The field accepts a data directory as well as a file. No filesystem reads here.
/// The daemon still checks the directory and cookie before using credentials.
pub fn cookie_path(value: &str, network: &str) -> String {
    let value = value.trim();
    let path = Path::new(value);
    if value.is_empty() || path.ends_with(".cookie") || path.extension().is_some() {
        return value.to_owned();
    }
    cookie_in(path, network).to_string_lossy().into_owned()
}

pub fn available_name(app: &App, base: &str) -> String {
    let rows = app
        .read("ui.backends.settings.list")
        .and_then(|v| v["backends"].as_array());
    let Some(rows) = rows else {
        return base.to_owned();
    };
    let names: std::collections::HashSet<_> = rows
        .iter()
        .filter_map(|row| row["name"].as_str())
        .map(str::to_lowercase)
        .collect();
    (1..)
        .map(|i| {
            if i == 1 {
                base.to_owned()
            } else {
                format!("{base}-{i}")
            }
        })
        .find(|name| !names.contains(&name.to_lowercase()))
        .unwrap()
}

pub fn direct(url: &str, proxy: bool) -> bool {
    !proxy && !url.contains(['@', '\\']) && crate::settings::model::is_loopback_http(&endpoint(url))
}

pub fn cookie_user(name: &str) -> bool {
    let name = name.trim();
    name == "__cookie__" || name.starts_with("__cookie__:")
}

const ELECTRUM_HTTP: &str = "Connection failed: Server returned HTTP instead of Electrum JSON";

/// Show only known diagnostic markers. URLs, paths, headers, server banners
/// and arbitrary peer text from the underlying probe never belong in the panel.
pub fn details(log: &str, ok: bool) -> String {
    let mut lines = Vec::new();
    for line in log.lines() {
        let marker = if let Some(status) = line
            .strip_prefix("< HTTP ")
            .and_then(|v| v.split_whitespace().next())
            .and_then(|v| v.parse::<u16>().ok())
            .filter(|v| (100..600).contains(v))
        {
            format!("HTTP {status}")
        } else if line.starts_with("Wrong network: ") {
            "network_mismatch".into()
        } else if line.starts_with("Chain check failed: ") {
            "chain_check_failed".into()
        } else if line.starts_with("Chain check: ") {
            "chain_check_ok".into()
        } else if line == ELECTRUM_HTTP {
            "electrum_http_response".into()
        } else if line.starts_with("Connection failed: ")
            || line.starts_with("< connection failed: ")
        {
            let lower = line.to_lowercase();
            if lower.contains("timed out") || lower.contains("timeout") {
                "timeout".into()
            } else if lower.contains("refused") {
                "connection_refused".into()
            } else if lower.contains("certificate") {
                "certificate_error".into()
            } else if lower.contains("outbound requests are disabled") {
                "network_egress_disabled".into()
            } else {
                "connection_failed".into()
            }
        } else {
            continue;
        };
        if !lines.contains(&marker) {
            lines.push(marker);
        }
    }
    if lines.is_empty() {
        return if ok {
            "connection_ok"
        } else {
            "connection_failed"
        }
        .into();
    }
    lines.join(" · ")
}

pub fn connection_issue(log: &str) -> &'static str {
    use crate::settings::certtrust::{self, Problem};
    match certtrust::problem_from_text(Some(log)) {
        Some(Problem::Changed) => "settings:backendModal.certificateChanged",
        Some(Problem::Untrusted) => "settings:backendModal.certificateUntrusted",
        None if certtrust::expired_from_text(Some(log)) => {
            "settings:backendModal.certificateExpired"
        }
        None if log.contains("Outbound requests are disabled by KASSIBER_NO_EGRESS") => {
            "connections:add.core.disabled"
        }
        None if log.contains("Outbound requests are disabled") => {
            "connections:add.core.testOffline"
        }
        None if log.lines().any(|line| line == ELECTRUM_HTTP) => {
            "settings:backendModal.electrumHttp"
        }
        None if log.contains("TLS certificate or handshake failed") => "connections:add.core.tls",
        None if log.contains("Certificate expired") => "settings:backendModal.certificateExpired",
        None if log.contains("Wrong network: ") => "settings:backendModal.wrongNetwork",
        None if log.contains("Chain check failed: ") => "settings:backendModal.chainUnknown",
        None if log.contains("< HTTP 401 ") || log.contains("< HTTP 403 ") => {
            "connections:add.core.denied"
        }
        None if log.contains("< HTTP ") => "connections:add.core.httpError",
        None => "connections:add.core.unreachable",
    }
}

pub fn offline_notice(app: &App, tk: &crate::theme::Tk) -> Option<rune::El> {
    use crate::ui::button::{Size, Variant, button};
    if !crate::shell::offline(app) {
        return None;
    }
    let blocked = app
        .read("ui.network.offline")
        .is_some_and(|v| v["environment_blocked"] == true);
    let mut body = rune::col().w_full().gap(tk.r(0.5)).child(
        rune::text(t(if blocked {
            "connections:add.core.disabled"
        } else {
            "connections:add.core.testOffline"
        }))
        .wrap()
        .font(tk.tsm(400.))
        .color(tk.muted_fg),
    );
    if !blocked {
        body = body.child(
            rune::row().child(
                button(
                    tk,
                    "rpc-offline",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("connections:add.core.privacy"),
                    true,
                )
                .on_press(|a: &mut App| {
                    if a.ov.add_open {
                        crate::wallets::add::close(a);
                    }
                    a.navigate("/settings/privacy");
                }),
            ),
        );
    }
    Some(body)
}

fn failure_detail(r: &crate::app::Reply) -> &serde_json::Value {
    if r.error.is_some() {
        &r.error_detail
    } else {
        &r.data["error"]
    }
}

/// Keep only a known certificate diagnosis, never the server's message.
#[derive(Clone, Copy)]
pub enum CertificateFailure {
    Review(crate::settings::certtrust::Problem),
    Expired,
}

pub fn certificate_failure(r: &crate::app::Reply) -> Option<CertificateFailure> {
    let code = failure_detail(r)["code"].as_str();
    if code == Some("tls_certificate_expired") {
        Some(CertificateFailure::Expired)
    } else {
        crate::settings::certtrust::problem_from_code(code).map(CertificateFailure::Review)
    }
}

/// Only show local messages. A failing RPC server may return arbitrary text.
pub fn test_error(r: &crate::app::Reply, expected: &str) -> Option<&'static str> {
    let d = &r.data;
    if r.error.is_none() && d["reachable"] == true {
        let chain = d["chain"]
            .as_str()
            .or_else(|| d["network"].as_str())
            .unwrap_or_default();
        if !expected.is_empty() && !matches_network(chain, expected) {
            return Some("connections:add.core.wrongNetwork");
        }
        if d["wallet_rpc"]["state"] == "permission_denied" {
            return Some("connections:add.core.walletDenied");
        }
        return (d["wallet_rpc"]["available"] != true)
            .then_some("connections:add.core.walletRpcUnavailable");
    }
    if let Some(cert) = certificate_failure(r) {
        use crate::settings::certtrust::Problem;
        return Some(match cert {
            CertificateFailure::Review(Problem::Untrusted) => {
                "settings:backendModal.certificateUntrusted"
            }
            CertificateFailure::Review(Problem::Changed) => {
                "settings:backendModal.certificateChanged"
            }
            CertificateFailure::Expired => "settings:backendModal.certificateExpired",
        });
    }
    let failure = failure_detail(r);
    let msg = failure["message"]
        .as_str()
        .or(r.error.as_deref())
        .unwrap_or_default();
    Some(match failure["code"].as_str() {
        Some("network_egress_disabled") => "connections:add.core.testOffline",
        Some("backend_chain_split") => "connections:add.core.split",
        Some("auth_error" | "bitcoinrpc_auth") => "connections:add.core.rejected",
        Some("bitcoinrpc_cookie") => "onboarding:connections.cookieFailed",
        _ if msg.starts_with("HTTP 401 ") || msg.starts_with("HTTP 403 ") => {
            "connections:add.core.rejected"
        }
        _ if msg.contains("node's .cookie file") => "connections:add.core.invalidFolder",
        _ if msg.contains("Bitcoin Core cookie file") => "onboarding:connections.cookieFailed",
        _ => "onboarding:connections.rpcFailed",
    })
}

pub fn cookie_advice(tk: &crate::theme::Tk, change: fn(&mut App)) -> rune::El {
    use crate::ui::button::{Size, Variant, button};
    rune::col()
        .w_full()
        .gap(tk.r(0.5))
        .child(
            rune::text(t("connections:add.core.rotates"))
                .font(tk.tsm(400.))
                .color(tk.muted_fg)
                .wrap(),
        )
        .child(
            rune::row().child(
                button(
                    tk,
                    "core-use-cookie",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("connections:add.core.useCookie"),
                    true,
                )
                .on_press(change),
            ),
        )
}

/// One path field with a single menu for the two native dialog types.
/// Opening the menu or choosing a path never triggers a node search.
pub struct PathPicker {
    pub key: &'static str,
    pub select: fn(&mut App) -> &mut Option<String>,
    pub folder: fn(&mut App, &mut rune::Tx),
    pub file: fn(&mut App, &mut rune::Tx),
}

impl PathPicker {
    pub fn build(
        self,
        tk: &crate::theme::Tk,
        layer: &mut Vec<rune::El>,
        selected: Option<&str>,
        enabled: bool,
    ) -> rune::El {
        use crate::ui::{
            button::{Size, Variant, button},
            kit_menu::{self, Entry, Item},
            popup::TriggerExt,
        };
        let Self {
            key,
            select,
            folder,
            file,
        } = self;
        let trigger = button(
            tk,
            key,
            Variant::Outline,
            Size::Sm,
            Some(&crate::icons::CHEVRON_DOWN),
            &t("connections:add.core.browseCookie"),
            enabled,
        );
        if !enabled {
            return trigger;
        }
        let open = selected == Some(key);
        if open {
            let entries = [
                ("connections:add.core.pickData", folder),
                ("connections:add.core.chooseCookie", file),
            ]
            .into_iter()
            .map(|(label, pick)| {
                Entry::Item(Item::new(t(label)).on_select_tx(move |a, tx| {
                    *select(a) = None;
                    pick(a, tx);
                }))
            })
            .collect();
            kit_menu::mount(
                tk,
                layer,
                key,
                key,
                rune_kit::Placement::BottomEnd,
                tk.r(0.25),
                tk.r(12.),
                entries,
                std::rc::Rc::new(move |a| *select(a) = None),
            );
        }
        trigger.menu_trigger(open, move |a| *select(a) = (!open).then(|| key.to_owned()))
    }
}

pub fn pick_cookie(tx: &mut rune::Tx, selected: impl Fn(&mut App, String) + 'static) {
    tx.open_file(
        rune::FileDialogOptions {
            title: t("connections:add.core.chooseCookie"),
            add_to_recent: false,
            ..Default::default()
        },
        move |app: &mut App, result: rune::FileDialogResult, _: &mut rune::Tx| {
            if let Ok(Some(path)) = result
                && let Some(path) = path.to_str()
            {
                selected(app, path.to_owned());
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn labels_distinguish_management_without_renaming_wallet_servers() {
        use crate::settings::model::{backend_from_row, backend_payload};
        use serde_json::json;
        for (id, port, managed) in [
            ("kassiber-core", 38329, true),
            ("kassiber-core", 8332, false),
            ("bitcoin-core", 8332, false),
        ] {
            let mut row =
                json!({"name":id, "kind":"bitcoinrpc", "url":format!("http://127.0.0.1:{port}")});
            let server = backend_from_row(&row);
            assert_eq!(server.label(), label("Bitcoin Core", managed));
            assert_eq!(server.edit_name(), "Bitcoin Core");
            assert_eq!(backend_payload(&server)["name"], id);
            assert_eq!(backend_payload(&server)["config"]["display_name"], id);
            row.as_object_mut().unwrap().remove("url");
            row["managed_core"] = json!(managed);
            assert_eq!(option_label(&row), Some(server.label()));
            row["display_name"] = json!("Heimserver");
            assert_eq!(option_label(&row), Some(label("Heimserver", managed)));
            row["kind"] = json!("electrum");
            assert_eq!(option_label(&row), None);
            assert_eq!(backend_from_row(&row).label(), "Heimserver");
        }
        assert_ne!(label("Bitcoin Core", true), label("Bitcoin Core", false));
    }

    #[test]
    fn sync_failures_offer_localized_recovery_without_repeating_server_text() {
        for (code, key) in [
            ("bitcoinrpc_cookie", "onboarding:connections.cookieFailed"),
            ("bitcoinrpc_auth", "connections:add.core.rejected"),
            ("network_error", "connections:add.core.unreachable"),
        ] {
            let failure = serde_json::json!({"code":code,"message":"synthetic private text"});
            assert_eq!(crate::shell::maint::sync_problem(&failure), Some(t(key)));
        }
    }

    #[test]
    fn local_probe_errors_never_repeat_server_text() {
        use serde_json::json;
        for (msg, key) in [
            (
                "HTTP 401 from backend for node: secret",
                "connections:add.core.rejected",
            ),
            (
                "Could not read Bitcoin Core cookie file",
                "onboarding:connections.cookieFailed",
            ),
            (
                "Desktop Bitcoin Core cookie-file credentials must point at a node's .cookie file",
                "connections:add.core.invalidFolder",
            ),
            ("secret", "onboarding:connections.rpcFailed"),
        ] {
            let r = crate::scene_reply(json!({"error":{"message":msg}}), None);
            assert_eq!(test_error(&r, "main"), Some(key));
        }
        assert!(cookie_user("__cookie__"));
        assert!(cookie_user("__cookie__:temporary"));
        assert!(!cookie_user("someone"));
    }

    #[test]
    fn a_reachable_node_still_needs_wallet_access() {
        let mut reply = crate::scene_reply(
            serde_json::json!({"reachable":true,"network":"main","wallet_rpc":{"available":false}}),
            None,
        );
        assert_eq!(
            test_error(&reply, ""),
            Some("connections:add.core.walletRpcUnavailable")
        );
        reply.data["wallet_rpc"]["available"] = true.into();
        assert_eq!(test_error(&reply, ""), None);
        assert_eq!(
            test_error(&reply, "signet"),
            Some("connections:add.core.wrongNetwork")
        );
    }
    #[test]
    fn http_on_an_electrum_socket_is_distinct_from_a_tls_error() {
        let log = "Certificate verification: default roots.\nConnection failed: Server returned HTTP instead of Electrum JSON";
        assert_eq!(details(log, false), "electrum_http_response");
        assert_eq!(connection_issue(log), "settings:backendModal.electrumHttp");
    }

    #[test]
    fn probe_details_exclude_server_supplied_strings() {
        let log = "Opening Electrum connection to secret\nServer banner: secret\nConnection failed: timeout secret";
        assert_eq!(details(log, false), "timeout");
        assert_eq!(details("< HTTP 403 secret", false), "HTTP 403");
        assert_eq!(
            connection_issue(
                "Connection failed: Outbound requests are disabled by KASSIBER_NO_EGRESS"
            ),
            "connections:add.core.disabled"
        );
        assert_eq!(
            connection_issue("Connection failed: TLS certificate or handshake failed"),
            "connections:add.core.tls"
        );
        assert_eq!(
            test_error(
                &crate::scene_reply(
                    serde_json::json!({"error":{"code":"backend_chain_split"}}),
                    None
                ),
                "main"
            ),
            Some("connections:add.core.split")
        );
    }

    #[test]
    fn only_unambiguous_local_inputs_are_expanded() {
        for input in ["127.0.0.1:8332", "localhost:8332", "[::1]:8332"] {
            assert_eq!(endpoint(input), format!("http://{input}"));
            assert!(direct(input, false));
            assert!(!direct(input, true));
        }
        for input in [
            "node:8332",
            "localhost:0",
            "localhost:8332@other",
            "localhost:8332/x",
            "10.0.0.1:8332",
            "https://localhost:8332",
        ] {
            assert_eq!(endpoint(input), input);
        }
        let folder = Path::new("Bitcoin");
        assert_eq!(
            Path::new(&cookie_path("Bitcoin", "signet")),
            folder.join("signet").join(".cookie")
        );
        assert_eq!(cookie_path("Bitcoin/.cookie", "main"), "Bitcoin/.cookie");
        assert_eq!(cookie_path("bitcoin.conf", "main"), "bitcoin.conf");
        assert!(!valid_cookie_path(&cookie_path("", "main")));
    }

    #[test]
    fn core_paths_and_ports_follow_the_network() {
        let root = Path::new("Bitcoin");
        for (network, port, subdir) in [
            ("main", 8332, ""),
            ("test", 18332, "testnet3"),
            ("testnet4", 48332, "testnet4"),
            ("signet", 38332, "signet"),
            ("regtest", 18443, "regtest"),
        ] {
            assert_eq!(default_url(network), format!("http://127.0.0.1:{port}"));
            let dir = root.join(subdir);
            assert_eq!(cookie_in(root, network), dir.join(".cookie"));
            assert_eq!(cookie_in(&dir, network), dir.join(".cookie"));
        }
        assert!(matches_network("test", "testnet3"));
        assert!(!matches_network("test", "testnet4"));
        assert!(!matches_network("", "main"));
        assert!(!valid_cookie_path("relative/.cookie"));
        assert!(!valid_cookie_path("~/../.cookie"));
        assert!(valid_cookie_path(&cookie_path("~/Core data", "main")));
        assert_eq!(valid_cookie_path(r"~\Core data\.cookie"), cfg!(windows));
        assert!(!valid_cookie_path(r"~\..\.cookie"));
        assert!(!valid_cookie_path(r"~\\server\Bitcoin\.cookie"));
        assert!(!valid_cookie_path("//server/Bitcoin/.cookie"));
        assert!(valid_cookie_path(&default_cookie("main")));
        assert!(!direct("http://localhost:8332", true));
        assert!(!direct("http://localhost:8332@node.example", false));
    }
}
