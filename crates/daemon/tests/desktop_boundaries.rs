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
    body[..end]
        .lines()
        .skip(1)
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
fn core_file_hints_are_local_desktop_only() {
    let kind = "ui.backends.core_files";
    assert!(desktop_allowlist().contains(kind));
    assert!(!desktop_allowlist().contains("ui.backends.detect_core"));
    assert!(supported().contains(kind));
    assert!(!desktop_list("AI_RUNTIME_KINDS").contains(kind));
    assert!(kassiber_ai::get_tool(kind).is_none());
    assert!(kassiber_mcp::tools::entry_for(&kassiber_pyjson::PyStr::from(kind)).is_none());
}

#[test]
fn only_the_local_desktop_can_request_a_managed_archive_restart() {
    let kind = "ui.node.enable_txindex";
    assert!(desktop_allowlist().contains(kind));
    assert!(supported().contains(kind));
    assert!(!desktop_list("AI_RUNTIME_KINDS").contains(kind));
    assert!(kassiber_ai::get_tool(kind).is_none());
    assert!(kassiber_mcp::tools::entry_for(&kassiber_pyjson::PyStr::from(kind)).is_none());
}

#[test]
fn desktop_balance_pages_keep_the_existing_agent_trace() {
    let kind = "ui.wallets.checkpoints.activity";
    assert!(desktop_allowlist().contains(kind));
    assert!(supported().contains(kind));
    assert!(!desktop_list("AI_RUNTIME_KINDS").contains(kind));
    assert!(kassiber_ai::get_tool(kind).is_none());
    assert!(kassiber_mcp::tools::entry_for(&kassiber_pyjson::PyStr::from(kind)).is_none());
    assert!(kassiber_ai::get_tool("ui.wallets.balance_trace").is_some());
}

#[test]
fn checked_wallet_sync_uses_the_desktop_stream_and_keeps_agent_consent() {
    let kind = "ui.wallets.sync_checked";
    assert!(desktop_allowlist().contains(kind));
    assert!(supported().contains(kind));
    assert!(desktop_list("STREAMING_DAEMON_KINDS").contains(kind));
    assert!(kassiber_ai::get_tool(kind).is_none());
    assert!(kassiber_ai::get_tool("ui.wallets.sync")
        .unwrap()
        .requires_consent());
}

/// It opens no book and changes nothing, and stays a tool of the local user.
#[test]
fn message_checks_are_only_for_the_local_desktop() {
    let kind = kassiber_wallets::message_proof::KIND;
    assert!(desktop_allowlist().contains(kind));
    assert!(supported().contains(kind));
    assert!(!desktop_list("AI_RUNTIME_KINDS").contains(kind));
    assert!(kassiber_ai::get_tool(kind).is_none());
    assert!(kassiber_mcp::tools::entry_for(&kassiber_pyjson::PyStr::from(kind)).is_none());
}

/// It names addresses, and only a person can sign with a hardware wallet.
#[test]
fn the_wallets_that_can_sign_are_only_for_the_local_desktop() {
    let kind = kassiber_wallets::payment_path::SIGNERS;
    assert!(desktop_allowlist().contains(kind));
    assert!(supported().contains(kind));
    assert!(!desktop_list("AI_RUNTIME_KINDS").contains(kind));
    assert!(kassiber_ai::get_tool(kind).is_none());
    assert!(kassiber_mcp::tools::entry_for(&kassiber_pyjson::PyStr::from(kind)).is_none());
}

#[test]
fn only_a_switch_in_the_local_desktop_starts_live_updates() {
    let kind = "ui.wallets.live_updates";
    assert!(desktop_allowlist().contains(kind));
    assert!(supported().contains(kind));
    assert!(!desktop_list("AI_RUNTIME_KINDS").contains(kind));
    assert!(kassiber_ai::get_tool(kind).is_none());
    assert!(kassiber_mcp::tools::entry_for(&kassiber_pyjson::PyStr::from(kind)).is_none());
}

#[test]
fn original_files_are_only_for_the_local_desktop() {
    for kind in [
        "ui.attachments.import_sources",
        "ui.attachments.preview_original",
        "ui.attachments.export_evidence",
        "ui.attachments.restore_original",
    ] {
        assert!(desktop_allowlist().contains(kind));
        assert!(supported().contains(kind));
        assert!(!desktop_list("AI_RUNTIME_KINDS").contains(kind));
        assert!(kassiber_ai::get_tool(kind).is_none());
        assert!(kassiber_mcp::tools::entry_for(&kassiber_pyjson::PyStr::from(kind)).is_none());
    }
}

#[test]
fn public_wallet_imports_are_only_for_the_local_desktop() {
    let kind = "ui.wallets.read_public_export";
    assert!(desktop_allowlist().contains(kind));
    assert!(supported().contains(kind));
    assert!(!desktop_list("AI_RUNTIME_KINDS").contains(kind));
    assert!(kassiber_ai::get_tool(kind).is_none());
    assert!(kassiber_mcp::tools::entry_for(&kassiber_pyjson::PyStr::from(kind)).is_none());
}

#[test]
fn private_origin_answers_are_not_agent_tools() {
    let kind = "ui.reports.private_origins";
    assert!(desktop_allowlist().contains(kind));
    assert!(supported().contains(kind));
    assert!(!desktop_list("AI_RUNTIME_KINDS").contains(kind));
    assert!(kassiber_ai::get_tool(kind).is_none());
    assert!(!kassiber_mcp::tools::mcp_tools().iter().any(|tool| {
        tool.entry.daemon_kind.as_deref() == Some(kind) || tool.name == "reports_private_origins"
    }));
}

#[test]
fn public_descriptors_are_only_for_the_local_desktop() {
    let kind = "ui.wallets.output_descriptor";
    assert!(desktop_allowlist().contains(kind));
    assert!(supported().contains(kind));
    assert!(!desktop_list("AI_RUNTIME_KINDS").contains(kind));
    assert!(kassiber_ai::get_tool(kind).is_none());
    assert!(kassiber_mcp::tools::entry_for(&kassiber_pyjson::PyStr::from(kind)).is_none());
}

#[test]
fn only_the_local_desktop_names_signers_and_checks_signatures() {
    use kassiber_wallets::signature_checks::{RENAME, VERIFY};
    for kind in [RENAME, VERIFY] {
        assert!(desktop_allowlist().contains(kind), "{kind}");
        assert!(supported().contains(kind), "{kind}");
        assert!(!desktop_list("AI_RUNTIME_KINDS").contains(kind), "{kind}");
        assert!(kassiber_ai::get_tool(kind).is_none(), "{kind}");
        let name = kassiber_pyjson::PyStr::from(kind);
        assert!(kassiber_mcp::tools::entry_for(&name).is_none(), "{kind}");
    }
}

#[test]
fn raw_transaction_bytes_and_address_labels_are_only_for_the_local_desktop() {
    for kind in [
        kassiber_wallets::transaction_bytes::KIND,
        kassiber_wallets::labels::KIND,
    ] {
        assert!(desktop_allowlist().contains(kind));
        assert!(supported().contains(kind));
        assert!(!desktop_list("AI_RUNTIME_KINDS").contains(kind));
        assert!(kassiber_ai::get_tool(kind).is_none());
        assert!(kassiber_mcp::tools::entry_for(&kassiber_pyjson::PyStr::from(kind)).is_none());
    }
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
fn extension_pages_and_book_moves_are_local_desktop_only() {
    let allowed = desktop_allowlist();
    for kind in [
        "ui.projects.rename",
        "ui.profiles.separate_plan",
        "ui.profiles.separate",
        "ui.profiles.delete",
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
fn private_wallet_reads_use_only_the_gated_agent_projection() {
    for (kind, name) in [
        ("ui.wallets.addresses", "wallets_addresses"),
        ("ui.transactions.signatures", "transactions_signatures"),
        ("ui.wallets.signers", "wallets_signers"),
    ] {
        assert!(desktop_allowlist().contains(kind));
        assert!(supported().contains(kind));
        assert!(!desktop_list("AI_RUNTIME_KINDS").contains(kind));
        let tool = kassiber_ai::get_tool(kind).unwrap();
        assert!(tool.requires_consent() && !tool.egresses);
        assert!(kassiber_ai::consent::explicit_confirmation(kind));
        let mcp = kassiber_mcp::tools::entry_for(&name.into()).unwrap();
        assert_eq!(mcp.entry.name, kind);
        assert!(mcp.read_only() && mcp.full_access_only && mcp.requires_book_ids());
        assert!(kassiber_mcp::tools::allows(mcp, "read", "full"));
        assert!(!kassiber_mcp::tools::allows(
            mcp,
            "accounting_decisions",
            "restricted"
        ));
    }
}

#[test]
fn smart_import_paths_stay_out_of_agent_tools() {
    for (kind, name) in [
        ("ui.wallets.inbox_preview", "wallets_inbox_preview"),
        ("ui.wallets.inbox_plan", "wallets_inbox_plan"),
        ("ui.wallets.inbox_apply", "wallets_inbox_apply"),
        ("ui.wallets.inbox_undo", "wallets_inbox_undo"),
        // It names counterparties as well.
        (
            "ui.source_funds.bank_lines.p2p_statement",
            "source_funds_bank_lines_p2p_statement",
        ),
    ] {
        assert!(desktop_allowlist().contains(kind));
        assert!(supported().contains(kind));
        assert!(!desktop_list("AI_RUNTIME_KINDS").contains(kind));
        assert!(kassiber_ai::get_tool(kind).is_none());
        assert!(!kassiber_ai::tools()
            .iter()
            .any(|entry| entry.daemon_kind.as_deref() == Some(kind)));
        assert!(!kassiber_mcp::tools::mcp_tools()
            .iter()
            .any(|tool| tool.name == name || tool.entry.daemon_kind.as_deref() == Some(kind)));
    }
}
