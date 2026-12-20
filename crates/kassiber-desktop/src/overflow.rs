//! Long-value scenes (`overflow-*`): the shell, settings, transactions and the detail panel with
//! deliberately long book, wallet, backend, provider, model and description values, to check that
//! one-line text is cut inside its box instead of leaving it. Render them at the default size, at
//! 1100x800 and with `--lang de`. SYNTHETIC: replies are replaced after the real reads landed;
//! nothing is sent and nothing is written.

use std::time::Duration;

use serde_json::{Value, json};

use crate::app::{App, Reply, ToastTone};

const BOOK: &str =
    "Oberhuber-Schwarzenegger Familienholding Privatvermögen 2019–2026 (Nachlass, Teil B)";
const BOOK2: &str =
    "Oberhuber-Schwarzenegger Familienholding Privatvermögen 2019–2026 (Nachlass, Teil C)";
const WORKSPACE: &str =
    "Oberhuber-Schwarzenegger Familienstiftung · Buchsätze Österreich und Deutschland";
const POLICY: &str = "Austria - Moving average (ATM) - EUR - Alt/Neu split with 365 day holding";
const WALLET: &str =
    "Cold storage multisig 2-of-3 (Coldcard + Trezor + BitBox, Tresor Wien Innere Stadt) #2";
const COUNTERPARTY: &str =
    "Dachdeckerei Hinterberger-Wallnöfer GmbH & Co KG, Salzburg-Gnigl (Rechnung 2026-0457-B)";
const NOTE: &str = "Sold part of the Christmas savings to pay the contractor for the roof repair in Salzburg; the invoice is attached and the remainder went back to cold storage.";
const TAG: &str = "roof-repair-salzburg-2026-invoice-0457-B-partial-payment";
const SOURCE: &str = "Cold storage multisig 2-of-3 (Coldcard + Trezor + BitBox) on-chain history";
const BACKEND: &str = "Fulcrum on the basement Raspberry Pi behind Tor (primary, keep this one)";
const BACKEND_ID: &str = "fulcrum-basement-raspberry-pi-behind-tor-primary-keep-this-one-2026";
const URL: &str = "ssl://fulcrumq4x7abcdefghijklmnopqrstuvwxyz234567abcdefghijklmnopq.onion:50002";
const ESPLORA: &str =
    "https://mempool.example-family-office-oberhuber-schwarzenegger.at/api/v1/testnet4/esplora";
const PROVIDER: &str = "Self-hosted vLLM on the office GPU workstation (Wien, 3rd floor rack)";
const MODEL: &str = "hf.co/bartowski/Qwen2.5-Coder-32B-Instruct-GGUF:Q4_K_M-imatrix-experimental";
const ERROR: &str = "network I/O failed: connection to fulcrumq4x7abcdefghijklmnopqrstuvwxyz234567abcdefghijklmnopq.onion:50002 refused by the SOCKS5 proxy at 127.0.0.1:9050";

fn set_read(a: &mut App, kind: &str, data: Value) {
    a.reads.insert(
        kind.into(),
        Reply {
            kind: kind.into(),
            data,
            error: None,
            error_detail: Value::Null,
            elapsed: Duration::ZERO,
        },
    );
}

fn edit_read(a: &mut App, kind: &str, f: impl FnOnce(&mut Value)) {
    if let Some(r) = a.reads.get_mut(kind) {
        f(&mut r.data);
    }
}

fn settle(a: &mut App) {
    a.settle(Duration::from_secs(20));
}

/// The book, its book set and the second book renamed long, everywhere the shell reads them.
fn long_book(a: &mut App) {
    settle(a);
    edit_read(a, "ui.profiles.snapshot", |p| {
        for ws in p["workspaces"].as_array_mut().into_iter().flatten() {
            ws["name"] = json!(WORKSPACE);
            for (i, prof) in ws["profiles"]
                .as_array_mut()
                .into_iter()
                .flatten()
                .enumerate()
            {
                prof["name"] = json!(if i == 0 { BOOK } else { BOOK2 });
                prof["taxPolicy"] = json!(POLICY);
            }
        }
    });
    edit_read(a, "status", |s| {
        s["current_profile"] = json!(BOOK);
        s["current_workspace"] = json!(WORKSPACE);
    });
    if let crate::app::Load::Ready(s) = &mut a.overview
        && let Some(st) = s.status.as_mut()
    {
        st.profile = Some(BOOK.into());
        st.workspace = Some(WORKSPACE.into());
    }
}

/// Three saved backends with long names and endpoints, the second one failing its check.
fn long_backends(a: &mut App) {
    settle(a);
    set_read(
        a,
        "ui.backends.settings.list",
        json!({"backends": [
            {"name": BACKEND_ID, "display_name": BACKEND, "kind": "electrum", "chain": "bitcoin",
             "network": "regtest", "url": URL, "has_url": true, "is_default": true,
             "tor_proxy": "socks5h://127.0.0.1:9050", "infrastructure_owner": "mine",
             "wallet_refs": [{"id": "w1", "label": WALLET}]},
            {"name": "family-office-esplora-mirror-testnet4", "kind": "esplora",
             "chain": "bitcoin", "network": "regtest", "url": ESPLORA, "has_url": true},
            {"name": "liquid-esplora-blockstream-info-public-endpoint-with-a-long-name",
             "kind": "esplora", "chain": "liquid", "network": "elementsregtest",
             "url": "https://blockstream.info/liquidtestnet/api/very/long/path/segment", "has_url": true},
        ], "summary": {"bootstrap_mode": "manual", "count": 3, "default_backend": BACKEND_ID}}),
    );
    a.shell.probes = vec![
        (BACKEND_ID.into(), crate::shell::Probe::Ok),
        (
            "family-office-esplora-mirror-testnet4".into(),
            crate::shell::Probe::Failed(ERROR.into()),
        ),
    ];
}

/// The AI providers renamed long, with a long model id and endpoint.
fn long_providers(a: &mut App) {
    settle(a);
    edit_read(a, "ai.providers.list", |p| {
        for (i, prov) in p["providers"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if i % 2 == 0 {
                prov["display_name"] = json!(PROVIDER);
            }
            prov["default_model"] = json!(MODEL);
            if prov["kind"] == "local" {
                prov["base_url"] =
                    json!("http://gpu-workstation.office.oberhuber-schwarzenegger.lan:11434/v1");
            }
        }
    });
}

/// The freshness snapshot with a long source name and a long failure.
fn long_sources(a: &mut App) {
    set_read(
        a,
        "ui.freshness.status",
        json!({"sources": [
            {"source_key": "w:1", "source_label": SOURCE, "status": "failed", "last_error_message": ERROR},
            {"source_key": "w:2", "source_label": WALLET, "status": "failed", "last_error_message": ERROR},
        ]}),
    );
}

fn settings(a: &mut App, section: usize) {
    a.shell.settings_open = true;
    a.shell.settings_section = section;
    crate::settings::prime(a);
    settle(a);
}

fn transactions(a: &mut App) {
    a.navigate("/transactions");
    crate::transactions::prime(a, false);
    a.txs.invalidate_wallet_labels();
    for (i, r) in a.txs.rows.iter_mut().enumerate().take(12) {
        r.wallet = WALLET.into();
        r.counterparty = COUNTERPARTY.into();
        if i % 2 == 0 {
            r.tags = vec![TAG.into(), r.label.clone()];
        }
        if i % 3 == 0 {
            r.pricing_provider = Some("regtest-demo-synthetic-provider-with-a-long-name".into());
        }
    }
}

fn detail(a: &mut App) {
    crate::txdetail::scene_open(a, "details", |_| true);
    if let Some(o) = a.detail.open.as_mut()
        && let Some(r) = o.record.as_mut()
    {
        r["account"] = json!(WALLET);
        r["counter"] = json!(COUNTERPARTY);
        r["note"] = json!(NOTE);
        r["tag"] = json!(TAG);
        r["pricingProvider"] = json!("regtest-demo-synthetic-provider-with-a-long-name");
        if let Some(p) = r["pair"].as_object_mut() {
            p.insert("inWallet".into(), json!(WALLET));
            p.insert("outWallet".into(), json!(BOOK));
        }
    }
}

pub static SCENES: &[crate::app::Scene] = &[
    ("overflow-books", |a| {
        long_book(a);
        a.shell.toggle(crate::shell::Popup::Books);
    }),
    ("overflow-user-menu", |a| {
        long_book(a);
        a.prefs.nav_collapsed = true;
        a.shell.toggle(crate::shell::Popup::Books);
    }),
    ("overflow-network", |a| {
        long_book(a);
        long_backends(a);
        a.shell.toggle(crate::shell::Popup::Network);
    }),
    ("overflow-notifications", |a| {
        long_book(a);
        long_sources(a);
        a.shell.note(
            &format!("{SOURCE}: refresh failed"),
            Some(ERROR.into()),
            ToastTone::Error,
            0.0,
        );
        a.shell.toggle(crate::shell::Popup::Notifications);
    }),
    ("overflow-toasts", |a| {
        long_book(a);
        a.toast(
            ToastTone::Error,
            &format!("{BACKEND}: {ERROR}"),
            Some(ERROR.into()),
            Some("o1"),
        );
        a.toast(ToastTone::Success, WALLET, Some(NOTE.into()), Some("o2"));
    }),
    ("overflow-sync-card", |a| {
        long_book(a);
        a.busy.syncing = true;
        crate::shell::maint::start_refresh(a, false);
        let p = json!({"data": {"phase": "backend_fetch", "job_id": "j1", "job_index": 2, "job_total": 3, "source_label": SOURCE, "source_type": "onchain_wallet", "processed": 120, "total": 200}});
        crate::shell::maint::on_progress(a, "app.freshness_run", &p);
    }),
    ("overflow-settings-bitcoin", |a| {
        long_book(a);
        settings(a, crate::settings::BITCOIN);
        long_backends(a);
    }),
    ("overflow-settings-backend-edit", |a| {
        long_book(a);
        settings(a, crate::settings::BITCOIN);
        long_backends(a);
        let list = crate::settings::model::backends(a.read("ui.backends.settings.list"), None);
        if let Some(b) = list.into_iter().next() {
            crate::settings::backend::open_edit(a, &b);
        }
    }),
    ("overflow-settings-ai", |a| {
        long_book(a);
        settings(a, crate::settings::AI);
        long_providers(a);
    }),
    ("overflow-settings-book", |a| {
        long_book(a);
        settings(a, crate::settings::BOOK);
        crate::wallets::common::pump_until(a, |a| a.reports.books.form.base.is_some());
        long_book(a);
    }),
    ("overflow-settings-data", |a| {
        long_book(a);
        settings(a, crate::settings::DATA);
        a.settings
            .open
            .insert(crate::settings::data::ADVANCED.into(), true);
        edit_read(a, "status", |s| {
            let root = "/Users/oberhuber-schwarzenegger/Library/Application Support/Kassiber/books/familienholding-privatvermoegen-2019-2026-nachlass-teil-b";
            s["data_root"] = json!(root);
            s["state_root"] = json!(root);
            s["database"] = json!(format!("{root}/kassiber.sqlite3"));
            s["attachments_root"] = json!(format!("{root}/attachments"));
            s["exports_root"] = json!(format!("{root}/exports"));
        });
    }),
    ("overflow-transactions", |a| {
        long_book(a);
        transactions(a);
        a.txs.expanded = true;
    }),
    ("overflow-detail", |a| {
        long_book(a);
        detail(a);
    }),
];
