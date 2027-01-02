//! The Rust capability tables against Python's registries
//! (`tests/data/capabilities.json`, from `scripts/gen_capabilities.py`).

use kassiber_envelope::get;
use kassiber_pyjson::{Key, Value};
use kassiber_runtime::capabilities::{
    cli_capabilities, cli_capability, daemon_capabilities, daemon_capability, Capability,
};

fn table(document: &Value, name: &str) -> Vec<(String, String)> {
    let Some(Value::Dict(pairs)) = get(document, name) else {
        panic!("missing {name}");
    };
    pairs
        .iter()
        .map(|(key, value)| match (key, value) {
            (Key::Str(k), Value::Str(v)) => (
                k.as_str().unwrap().to_owned(),
                v.as_str().unwrap().to_owned(),
            ),
            other => panic!("{other:?}"),
        })
        .collect()
}

fn check(
    expected: Vec<(String, String)>,
    actual: Vec<(&str, Capability)>,
    lookup: fn(&str) -> Option<Capability>,
) {
    assert_eq!(expected.len(), actual.len());
    for (path, capability) in expected {
        assert_eq!(
            lookup(&path).map(Capability::as_str),
            Some(capability.as_str()),
            "{path}"
        );
    }
}

#[test]
fn tables_match_python() {
    let document = kassiber_pytext::loads(include_str!("data/capabilities.json")).unwrap();
    // Rust-only commands (docs/reference/rust-shell.md#rust-only-commands)
    // carry their siblings' capability; Python has no entry for them.
    let rust_only = [
        ("node.status", "offline.status"),
        ("node.start", "offline.on"),
        ("node.stop", "offline.on"),
        ("node.sign-in", "offline.on"),
        ("ext.new", "wallets.ledger-template"),
        ("ext.install", "wallets.ledger-template"),
        ("ext.uninstall", "imports.rollback"),
        ("ext.validate", "commands.describe"),
        ("ext.prompt", "commands.describe"),
        ("ext.test", "commands.describe"),
        ("ext.list", "commands.describe"),
        ("ext.run", "commands.describe"),
        ("ext.preview", "commands.describe"),
        ("ext.apply", "wallets.ledger-template"),
        ("ext.recover", "commands.describe"),
        ("ext.share", "wallets.ledger-template"),
        ("ext.upgrade", "wallets.ledger-template"),
        ("ext.erase", "imports.rollback"),
        ("ext.report", "transactions.list"),
        ("wallets.inbox-preview", "wallets.analyze-file"),
        ("wallets.inbox-plan", "wallets.list"),
        ("wallets.inbox-apply", "wallets.import-bitstamp"),
        ("wallets.sync-bitpanda", "wallets.sync-binance"),
        ("wallets.import-bisq", "wallets.import-strike"),
        ("wallets.import-coinosv3", "wallets.import-phoenix"),
        ("wallets.import-relai", "wallets.import-coinfinity"),
        ("wallets.import-traderepublic", "wallets.import-strike"),
        ("wallets.import-binance-history", "wallets.import-river"),
        ("wallets.sync-bitvavo", "wallets.sync-binance"),
        ("wallets.import-bitpanda", "wallets.import-strike"),
        ("wallets.import-bitvavo", "wallets.import-strike"),
        ("wallets.sync-bitstamp", "wallets.sync-binance"),
        ("wallets.import-bitstamp", "wallets.import-strike"),
        ("wallets.sync-bitfinex", "wallets.sync-binance"),
        ("wallets.import-bitfinex", "wallets.import-strike"),
        ("wallets.sync-bitcoinde", "wallets.sync-binance"),
        ("wallets.import-bitcoinde", "wallets.import-strike"),
        ("wallets.sync-coinos", "wallets.sync-binance"),
        // Merchant evidence (docs/reference/coinos.md#merchant-invoices).
        ("wallets.merchant-evidence", "btcpay.provenance.list"),
        // Source coverage (docs/reference/desktop.md#sources-live-sync-and-file-snapshots).
        ("wallets.coverage", "wallets.list"),
        ("wallets.attest-coverage", "loans.mark"),
        ("wallets.keys", "wallets.list"),
        ("wallets.add-key", "wallets.update"),
        ("wallets.remove-key", "wallets.update"),
        ("wallets.merge", "wallets.update"),
        ("journals.verify", "journals.list"),
        // One quarantined row's explanation, a read like `quarantine show`.
        ("journals.quarantine.explain", "journals.quarantine.show"),
        // Pinning a certificate is a trust decision, admin like revealing a token.
        ("backends.trust-certificate", "backends.reveal-token"),
        // One fixed network question to one backend: operator, like a sync.
        ("backends.query", "wallets.sync"),
        // A disposable demo book outside the catalog: admin like creating a project.
        ("projects.demo", "projects.create"),
        // Book settings (docs/reference/tax.md#book-settings): a read beside
        // profiles get, a change as profiles set (an accounting decision).
        ("profiles.settings", "profiles.get"),
        ("profiles.configure", "profiles.set"),
        // Bank statements (docs/reference/bank-statements.md).
        ("documents.import-statement", "documents.import-report"),
        ("documents.statement-imports", "documents.list"),
        ("documents.rollback-statement", "imports.rollback"),
        ("source-funds.bank-lines.list", "source-funds.links.list"),
        ("source-funds.bank-lines.p2p", "source-funds.links.list"),
        ("source-funds.bank-lines.suggest", "source-funds.links.list"),
        (
            "source-funds.bank-lines.accept",
            "source-funds.links.review",
        ),
        (
            "source-funds.bank-lines.reject",
            "source-funds.links.review",
        ),
        ("diagnostics.replay-bundle.verify", "journals.list"),
        ("diagnostics.replay-bundle.export", "diagnostics.collect"),
        ("reports.wealth", "reports.exit-tax"),
        ("reports.export-wealth-pdf", "reports.export-exit-tax-pdf"),
        ("reports.export-wealth-xlsx", "reports.export-exit-tax-xlsx"),
        ("reports.export-wealth-csv", "reports.export-csv"),
        // Address reuse and key exposure: a local read beside the mirror.
        ("reports.key-exposure", "reports.privacy-mirror"),
        ("reports.private-origins", "reports.privacy-mirror"),
        // Balance checkpoints (docs/reference/balance-checkpoints.md): listing is a
        // read beside the wallets list; the writes and the export are operator.
        ("wallets.checkpoints.list", "wallets.list"),
        ("wallets.checkpoints.add", "attachments.add"),
        ("wallets.checkpoints.remove", "attachments.remove"),
        ("wallets.checkpoints.import", "attachments.add"),
        ("wallets.checkpoints.export", "transactions.export"),
        // The balance walk beside the checkpoints, a read like their list.
        ("wallets.checkpoints.trace", "wallets.list"),
        // Asking a backend about the wallet's coins: operator, like a sync.
        ("wallets.checkpoints.check", "wallets.sync"),
    ];
    for (leaf, sibling) in rust_only {
        assert_eq!(cli_capability(leaf), cli_capability(sibling), "{leaf}");
    }
    check(
        table(&document, "cli"),
        cli_capabilities()
            .filter(|(path, _)| !rust_only.iter().any(|(leaf, _)| leaf == path))
            .collect(),
        cli_capability,
    );
    // The desktop's exchange connection kinds are Rust only too
    // (docs/reference/exchange-desktop.md): the BTCPay connection kinds'
    // capabilities, a read for the status and operator for the rest. So is
    // the Transfers screen's pair-options read.
    let rust_only_kinds = [
        ("ui.chat.workspace", "ui.chat.history.configure"),
        // Reading a saved source stays local. Saving or restoring a file is an operator action.
        ("ui.attachments.import_sources", "ui.attachments.list"),
        ("ui.attachments.preview_original", "ui.attachments.open"),
        ("ui.attachments.export_evidence", "ui.attachments.copy"),
        ("ui.attachments.restore_original", "ui.attachments.add"),
        ("ui.extensions.inspect", "ui.wallets.ledger_preview"),
        ("ui.extensions.run", "ui.wallets.ledger_preview"),
        ("ui.extensions.preview", "ui.wallets.ledger_preview"),
        ("ui.extensions.apply", "ui.attachments.add"),
        ("ui.extensions.share", "ui.attachments.add"),
        ("ui.extensions.upgrade", "ui.attachments.add"),
        ("ui.extensions.erase", "ui.imports.rollback"),
        ("ui.extensions.recover", "ui.backup.export"),
        // Node status reads cached state. Location, startup and session controls
        // require the same operator permission as changing offline mode.
        ("ui.node.status", "ui.network.offline"),
        ("ui.node.location", "ui.network.offline.set"),
        ("ui.node.login", "ui.network.offline.set"),
        ("ui.node.start", "ui.network.offline.set"),
        ("ui.node.enable_txindex", "ui.network.offline.set"),
        ("ui.node.stop", "ui.network.offline.set"),
        (
            "ui.connections.exchange.status",
            "ui.connections.btcpay.key_guide",
        ),
        ("ui.connections.exchange.test", "ui.connections.btcpay.test"),
        // The asset preview before a new connection is a test-like read.
        (
            "ui.connections.exchange.preview",
            "ui.connections.btcpay.test",
        ),
        // Only a live desktop test, discovery or preview can be cancelled.
        (
            "ui.connections.exchange.cancel",
            "ui.wallets.identify_onchain.cancel",
        ),
        // The asset preview of a provider file before its wallet exists.
        ("ui.wallets.import_preview", "ui.wallets.ledger_preview"),
        ("ui.wallets.table_match", "ui.wallets.ledger_preview"),
        ("ui.wallets.read_public_export", "wallets.reveal_descriptor"),
        ("ui.wallets.output_descriptor", "wallets.reveal_descriptor"),
        // A desktop-only read that can ask the wallet's own server.
        ("ui.transactions.raw", "wallets.reveal_descriptor"),
        // The user's private names for addresses, for the desktop only.
        ("ui.wallets.labels", "wallets.reveal_descriptor"),
        ("ui.wallets.sync_checked", "ui.wallets.sync"),
        (
            "ui.connections.exchange.create",
            "ui.connections.btcpay.create",
        ),
        ("ui.connections.exchange.sync", "ui.connections.btcpay.test"),
        // The one Coinos setup mirrors BTCPay's.
        (
            "ui.connections.coinos.key_guide",
            "ui.connections.btcpay.key_guide",
        ),
        ("ui.connections.coinos.test", "ui.connections.btcpay.test"),
        (
            "ui.connections.coinos.discover",
            "ui.connections.btcpay.discover",
        ),
        (
            "ui.connections.coinos.create",
            "ui.connections.btcpay.create",
        ),
        // Price history (docs/reference/price-history.md).
        ("ui.rates.history.status", "ui.rates.coverage"),
        ("ui.rates.history.fetch", "ui.rates.kraken_csv.import"),
        ("ui.wallets.inbox_preview", "ui.wallets.ledger_preview"),
        ("ui.wallets.inbox_plan", "ui.wallets.ledger_preview"),
        (
            "ui.source_funds.bank_lines.p2p_statement",
            "ui.wallets.ledger_preview",
        ),
        ("ui.wallets.inbox_apply", "ui.wallets.import_file"),
        ("ui.wallets.inbox_undo", "ui.wallets.import_file"),
        ("ui.sources.coverage", "ui.wallets.list"),
        ("ui.sources.groups", "ui.wallets.list"),
        ("ui.report.blockers.snapshot", "ui.journals.snapshot"),
        // Linking an existing wallet to a BTCPay store: operator, like its setup.
        (
            "ui.connections.btcpay.attach",
            "ui.connections.btcpay.create",
        ),
        (
            "ui.connections.btcpay.detach",
            "ui.connections.btcpay.create",
        ),
        ("ui.sources.attest_coverage", "ui.loans.mark"),
        ("ui.loans.review", "ui.loans.list"),
        ("ui.loans.apply", "ui.loans.mark"),
        ("ui.journals.verify", "ui.journals.snapshot"),
        // Backend certificate trust (docs/reference/backends.md#self-signed-certificates):
        // fetching is an explicit connection test, trusting is admin.
        // Reading the Wasabi on this computer, like finding its Bitcoin Core.
        ("ui.backends.core_files", "ui.backends.public_defaults"),
        ("ui.backends.wasabi.find", "ui.backends.detect_core"),
        ("ui.backends.wasabi.keys", "ui.wallets.update"),
        ("ui.wallets.keys", "ui.wallets.list"),
        ("ui.wallets.add_key", "ui.wallets.update"),
        ("ui.wallets.remove_key", "ui.wallets.update"),
        ("ui.wallets.merge", "ui.wallets.update"),
        ("ui.backends.wasabi.history", "ui.backends.detect_core"),
        ("ui.backends.certificate.fetch", "ui.backends.electrum.test"),
        ("ui.backends.certificate.trust", "ui.backends.delete"),
        // Which ways two transactions may be linked: a read beside the pair list.
        ("ui.transfers.pair_options", "ui.transfers.list"),
        (
            "ui.chain_analysis.follow.plan",
            "ui.chain_analysis.acquire.plan",
        ),
        (
            "ui.chain_analysis.follow.start",
            "ui.chain_analysis.acquire.apply",
        ),
        // Any book's settings and choices: a read beside the books snapshot.
        ("ui.profiles.settings", "ui.profiles.snapshot"),
        ("ui.projects.rename", "ui.projects.create"),
        ("ui.profiles.separate_plan", "ui.profiles.reset_data"),
        ("ui.profiles.separate", "ui.profiles.reset_data"),
        ("ui.profiles.delete", "ui.profiles.reset_data"),
        (
            "ui.documents.import_statement",
            "ui.documents.import_report",
        ),
        ("ui.documents.statement_imports", "ui.documents.list"),
        (
            "ui.source_funds.evidence.inspect",
            "ui.source_funds.evidence.list",
        ),
        ("ui.documents.rollback_statement", "ui.imports.rollback"),
        (
            "ui.source_funds.bank_lines.list",
            "ui.source_funds.links.list",
        ),
        (
            "ui.source_funds.bank_lines.p2p",
            "ui.source_funds.links.list",
        ),
        (
            "ui.source_funds.bank_lines.suggest",
            "ui.source_funds.links.list",
        ),
        (
            "ui.source_funds.bank_lines.accept",
            "ui.source_funds.links.review",
        ),
        (
            "ui.source_funds.bank_lines.reject",
            "ui.source_funds.links.review",
        ),
        (
            "ui.diagnostics.replay_bundle.export",
            "ui.transactions.export_csv",
        ),
        ("ui.reports.preview_layout", "ui.reports.wealth_preview"),
        ("ui.reports.wealth_preview", "ui.reports.exit_tax_preview"),
        (
            "ui.reports.export_wealth_pdf",
            "ui.reports.export_exit_tax_pdf",
        ),
        (
            "ui.reports.export_wealth_xlsx",
            "ui.reports.export_exit_tax_xlsx",
        ),
        ("ui.reports.export_wealth_csv", "ui.reports.export_csv"),
        ("ui.reports.key_exposure", "ui.reports.privacy_mirror"),
        ("ui.reports.private_origins", "ui.reports.privacy_mirror"),
        // A backend's network answers: an explicit probe like a connection test.
        ("ui.backends.query", "ui.backends.electrum.test"),
        // Project-wide recovery requires the same authority as backup preview and apply.
        ("ui.backup.checkpoints", "ui.backup.preview"),
        ("ui.backup.checkpoint_remove", "ui.backup.apply"),
        ("ui.wallets.groups.activity", "ui.wallets.list"),
        ("ui.wallets.groups.list", "ui.wallets.list"),
        ("ui.wallets.groups.options", "ui.wallets.list"),
        ("ui.wallets.groups.save", "ui.attachments.add"),
        ("ui.wallets.groups.dissolve", "ui.attachments.add"),
        // Agents read checks and names; checking and naming stay in the desktop.
        ("ui.transactions.signatures", "ui.wallets.addresses"),
        (
            "ui.transactions.signatures.verify",
            "wallets.reveal_descriptor",
        ),
        ("ui.wallets.signers", "ui.wallets.addresses"),
        ("ui.wallets.signers.rename", "wallets.reveal_descriptor"),
        // A standing connection starts only from a switch in the desktop.
        ("ui.wallets.live_updates", "wallets.reveal_descriptor"),
        ("ui.wallets.verify_message", "wallets.reveal_descriptor"),
        ("ui.source_funds.signers", "wallets.reveal_descriptor"),
        ("ui.wallets.checkpoints.list", "ui.wallets.list"),
        (
            "ui.wallets.checkpoints.activity",
            "ui.wallets.checkpoints.list",
        ),
        ("ui.wallets.addresses", "ui.wallets.utxos"),
        ("ui.wallets.checkpoints.add", "ui.attachments.add"),
        ("ui.wallets.checkpoints.remove", "ui.attachments.remove"),
        ("ui.wallets.checkpoints.import", "ui.attachments.add"),
        (
            "ui.wallets.checkpoints.export",
            "ui.transactions.export_csv",
        ),
        // Asking a backend about a wallet's coins: operator, like a sync.
        ("ui.wallets.checkpoints.check", "ui.wallets.sync"),
    ];
    for (kind, sibling) in rust_only_kinds {
        assert!(daemon_capability(kind).is_some(), "{kind}");
        assert_eq!(
            daemon_capability(kind),
            daemon_capability(sibling),
            "{kind}"
        );
    }
    check(
        table(&document, "daemon"),
        daemon_capabilities()
            .filter(|(kind, _)| {
                !rust_only_kinds
                    .iter()
                    .any(|(rust_only, _)| rust_only == kind)
            })
            .collect(),
        daemon_capability,
    );
    assert_eq!(cli_capability("status"), Some(Capability::Read));
    assert_eq!(daemon_capability("daemon.unlock"), Some(Capability::Admin));
    assert_eq!(daemon_capability("cancel"), None);
}
