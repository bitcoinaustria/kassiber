//! The desktop app's boundaries agree with the daemon.
//!
//! The desktop app's request allowlists (`crates/kassiber-desktop/src/kinds.rs`:
//! `ALLOWED_DAEMON_KINDS`, `STREAMING_DAEMON_KINDS`, `AI_RUNTIME_KINDS`) are the
//! desktop boundary: they may name only kinds the daemon supports, and must
//! carry the kinds the desktop's flows depend on. The app's own tests
//! (`src/kinds/tests.rs`) check that every kind it sends is allowed, and
//! `src/wallets/add/meta.rs` checks its connection catalog against the wallet
//! kinds and source formats the daemon accepts.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &str) -> String {
    fs::read_to_string(root().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The quoted kinds of one `pub const NAME: &[&str] = &[ … ];` in the desktop
/// app's `kinds.rs`, line comments dropped.
fn desktop_list(name: &str) -> BTreeSet<String> {
    let text = read("crates/kassiber-desktop/src/kinds.rs");
    let start = text
        .find(&format!("pub const {name}: &[&str] = &["))
        .unwrap_or_else(|| panic!("{name} not found in the desktop kinds.rs"));
    let body = &text[start..];
    let end = body.find("\n];").expect("list end");
    let mut pro_only = false;
    body[..end]
        .lines()
        .skip(1)
        .filter(|line| {
            if line.trim() == "#[cfg(feature = \"pro\")]" {
                pro_only = true;
                return false;
            }
            !std::mem::take(&mut pro_only) || cfg!(feature = "pro")
        })
        .map(|line| line.split("//").next().unwrap_or(""))
        .flat_map(|line| {
            line.split('"')
                .skip(1)
                .step_by(2)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect()
}

fn desktop_allowlist() -> BTreeSet<String> {
    desktop_list("ALLOWED_DAEMON_KINDS")
}

#[test]
fn desktop_stream_and_ai_lists_are_allowed_kinds() {
    let allowed = desktop_allowlist();
    for name in ["STREAMING_DAEMON_KINDS", "AI_RUNTIME_KINDS"] {
        let extra: Vec<String> = desktop_list(name).difference(&allowed).cloned().collect();
        assert!(
            extra.is_empty(),
            "{name} names kinds outside ALLOWED_DAEMON_KINDS: {extra:?}"
        );
    }
}

fn supported() -> BTreeSet<String> {
    kassiber_daemon::supported_kinds()
        .into_iter()
        .map(str::to_owned)
        .collect()
}

#[test]
fn only_the_desktop_can_request_report_layouts() {
    let layout = "ui.reports.preview_layout";
    assert!(desktop_allowlist().contains(layout));
    assert!(supported().contains(layout));
    assert!(!desktop_list("AI_RUNTIME_KINDS").contains(layout));
    assert!(!read("crates/ai/src/data/catalog.json").contains(layout));
    let catalog = read("crates/ai/src/data/catalog.json");
    for kind in ["ui.reports.print_page", "ui.source_funds.print_page"] {
        assert!(!supported().contains(kind));
        assert!(!desktop_allowlist().contains(kind));
        assert!(!catalog.contains(kind));
    }
}

#[test]
fn exchange_setup_reads_and_cancellation_belong_only_to_the_desktop() {
    let allowed = desktop_allowlist();
    let ai = desktop_list("AI_RUNTIME_KINDS");
    let catalog = read("crates/ai/src/data/catalog.json");
    for kind in [
        "ui.connections.exchange.test",
        "ui.connections.exchange.preview",
        "ui.connections.exchange.cancel",
        "ui.connections.exchange.create",
        "ui.connections.exchange.sync",
        "ui.connections.coinos.test",
        "ui.connections.coinos.discover",
        "ui.connections.coinos.create",
    ] {
        assert!(
            allowed.contains(kind) && supported().contains(kind),
            "{kind}"
        );
        assert!(!ai.contains(kind) && !catalog.contains(kind), "{kind}");
    }
}

#[test]
fn document_import_stage_kind_is_privileged() {
    let kind = "internal.document_import.stage";
    assert!(supported().contains(kind));
    assert!(!desktop_allowlist().contains(kind));
}

#[test]
fn asset_scope_toggle_stays_out_of_ai_tools() {
    // docs/plan/24-crypto-assets.md: the desktop sets a wallet's asset scope
    // through `ui.wallets.update`; assistant tools do not touch wallet
    // configuration, so neither that kind nor the setting is an AI tool.
    assert!(desktop_allowlist().contains("ui.wallets.update"));
    let catalog = read("crates/ai/src/data/catalog.json");
    assert!(!catalog.contains("ui.wallets.update"));
    assert!(!catalog.contains("asset_scope"));
}

#[test]
fn extension_pages_are_local_desktop_only() {
    let allowed = desktop_allowlist();
    for kind in [
        "ui.extensions.inspect",
        "ui.extensions.run",
        "ui.extensions.preview",
        "ui.extensions.apply",
        "ui.extensions.share",
        "ui.extensions.upgrade",
        "ui.extensions.erase",
        "ui.extensions.recover",
    ] {
        assert!(allowed.contains(kind));
        assert!(supported().contains(kind));
        assert!(!desktop_list("AI_RUNTIME_KINDS").contains(kind));
        assert!(kassiber_ai::get_tool(kind).is_none());
        assert!(kassiber_mcp::tools::entry_for(&kassiber_pyjson::PyStr::from(kind)).is_none());
    }
}

#[test]
fn draft_is_pro_desktop_only() {
    for kind in [
        "ui.wallets.configuration",
        "ui.wallets.inspection",
        "ui.wallets.watch",
        "ui.wallets.draft",
        "ui.wallets.policy",
        "ui.wallets.signatures",
        "ui.wallets.signers",
        "ui.wallets.broadcast",
        "ui.wallets.peer",
        "ui.books.exchange",
        "ui.onboarding.receive",
    ] {
        let enabled = matches!(
            kind,
            "ui.wallets.inspection" | "ui.wallets.configuration" | "ui.wallets.watch"
        ) || cfg!(feature = "pro");
        assert_eq!(supported().contains(kind), enabled);
        assert_eq!(desktop_allowlist().contains(kind), enabled);
        assert!(!desktop_list("AI_RUNTIME_KINDS").contains(kind));
        assert!(!read("crates/ai/src/data/catalog.json").contains(kind));
        assert!(!read("crates/daemon/src/ai_tools.rs").contains(kind));
    }
}

#[test]
fn the_inbox_accepts_local_paths_only_from_the_native_picker() {
    let catalog = read("crates/ai/src/data/catalog.json");
    for kind in [
        "ui.wallets.inbox_preview",
        "ui.wallets.inbox_select",
        "ui.wallets.inbox_plan",
        "ui.wallets.inbox_apply",
    ] {
        assert!(supported().contains(kind));
        assert!(desktop_allowlist().contains(kind));
        assert!(!desktop_list("AI_RUNTIME_KINDS").contains(kind));
        assert!(!catalog.contains(kind));
        assert!(kassiber_mcp::tools::entry_for(&kassiber_pyjson::PyStr::from(kind)).is_none());
    }
}
